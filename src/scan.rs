//! Reads the world into the map: which chunks to read from what the client holds, and how a column of blocks
//! becomes a map column (the same for a chunk the client holds and one read from a saved world, `save.rs`).

use std::collections::{HashMap, HashSet};

use meridian_core::color::{self, CLEAR, Rgba};
use meridian_core::{Column, MapStore};
use mod_api::{BlockState, ChunkDeltaCursor, ClientHost, Heightmap, LevelRef, SurfaceColumn};

use crate::cave;
use crate::palette::{Kind, Palette};

/// Chunks read per client tick.
const PER_TICK: usize = 4;
/// Chunks around the player read again now and then, to pick up what was built or broken.
const RESCAN_RADIUS: i32 = 4;
const RESCAN_EVERY: u64 = 40;

/// Tints for chunks read from a save, where the game holds no world to tint by. The game tints a block by the biome
/// round it, so a block in a biome takes the tint the game gives it at a place of that biome the client holds (a
/// place is kept per biome as chunks are read). For a biome with no such place, the colour comes from the biome
/// whose climate (temperature and rainfall, what the game's colour maps are read by) is nearest, marked as a guess.
#[derive(Default)]
pub struct Tints {
    seen: HashMap<(u16, BlockState, i32), u32>,
    /// For each block and tint index, the biomes its tint is known in.
    by_block: HashMap<(BlockState, i32), Vec<(u16, u32)>>,
    /// A position of each biome in a chunk the client held when it was read.
    places: HashMap<u16, [i32; 3]>,
    climates: HashMap<u16, Option<(f32, f32)>>,
    /// Counts the biomes that got a place, so guesses can be made again.
    pub places_version: u64,
}

impl Tints {
    pub fn learn(&mut self, biome: u16, state: BlockState, tint: i32, color: u32) {
        if let std::collections::hash_map::Entry::Vacant(e) = self.seen.entry((biome, state, tint)) {
            e.insert(color);
            self.by_block.entry((state, tint)).or_default().push((biome, color));
        }
    }

    pub fn place(&mut self, biome: u16, pos: [i32; 3]) {
        if self.places.insert(biome, pos).is_none() {
            self.places_version += 1;
        }
    }

    fn climate(&mut self, host: &dyn ClientHost, level: LevelRef, names: &MapStore, biome: u16) -> Option<(f32, f32)> {
        *self.climates.entry(biome).or_insert_with(|| {
            level.biome_properties(host, names.biome_name(biome)).map(|p| (p.temperature, p.downfall))
        })
    }

    /// The tint of a face of `state` with tint index `tint` in `biome`, and whether it is a guess.
    pub fn of(
        &mut self,
        host: &dyn ClientHost,
        level: Option<LevelRef>,
        names: &MapStore,
        biome: u16,
        state: BlockState,
        tint: i32,
    ) -> Option<(u32, bool)> {
        if let Some(&c) = self.seen.get(&(biome, state, tint)) {
            return Some((c, false));
        }
        let level = level?;
        if let Some(&pos) = self.places.get(&biome) {
            // the place must still be held, or the game answers for no biome at all
            if level.block_state(host, pos).is_some()
                && let Some(c) = host.block_tint_color(state, tint, pos)
            {
                self.learn(biome, state, tint, c);
                return Some((c, false));
            }
            self.places.remove(&biome);
        }
        let (t, d) = self.climate(host, level, names, biome)?;
        let known = self.by_block.get(&(state, tint))?.clone();
        let mut best: Option<(f32, u32)> = None;
        for (other, c) in known {
            let Some((ot, od)) = self.climate(host, level, names, other) else { continue };
            let gap = (ot - t).powi(2) + (od - d).powi(2);
            if best.is_none_or(|(g, _)| gap < g) {
                best = Some((gap, c));
            }
        }
        best.map(|(_, c)| (c, true))
    }
}

/// One column as it was read, before it is coloured.
pub struct Raw {
    /// The highest block that is not air, and the first free Y above it.
    pub top: (i32, BlockState),
    /// The highest block that stops a walker (`MOTION_BLOCKING`): the ground under plants and thin snow.
    pub ground: (i32, BlockState),
    /// Under a sea: the floor (`OCEAN_FLOOR`) and the block just above it (seagrass, kelp, or water).
    pub floor: Option<(i32, BlockState)>,
    pub on_floor: Option<BlockState>,
    pub biome: u16,
}

/// Where a column's blocks and tints come from.
pub trait Source {
    /// The block at a Y of this column, to look under glass, known to the palette.
    fn below(&mut self, palette: &mut Palette, y: i32) -> Option<BlockState>;
    /// The tint of a face of `state` with tint index `tint` at `pos`.
    fn tint(&mut self, state: BlockState, tint: i32, pos: [i32; 3], biome: u16) -> Option<u32>;
}

/// A sea's column: water over its floor.
pub fn is_sea(palette: &Palette, top: BlockState) -> bool {
    palette.look(top).is_some_and(|l| l.kind == Kind::Water || l.wet)
}

/// Turns a column into a map column.
///
/// A column is read from the top: the highest block that is not air (a flower, snow, a leaf, the water's surface).
/// Grass too thin to matter and blocks with no colour of their own are looked through to what is under them. Over a
/// sea the column shows the floor, or what grows on it (seagrass, kelp), under the water's colour. The relief is read
/// from the ground under plants and snow, so a flower or a thin layer of snow draws no step.
pub fn column(
    palette: &mut Palette,
    raw: &Raw,
    (x, z): (i32, i32),
    water_state: Option<BlockState>,
    src: &mut dyn Source,
) -> Column {
    let Some(top_look) = palette.look(raw.top.1) else { return Column::UNKNOWN };
    let surface = (raw.top.0 - 1) as i16;
    let biome = raw.biome;
    let tinted = |src: &mut dyn Source, state: BlockState, pos: [i32; 3], palette: &Palette| -> Rgba {
        let Some(look) = palette.look(state) else { return CLEAR };
        if look.tint < 0 {
            return look.color;
        }
        match src.tint(state, look.tint, pos, biome) {
            Some(t) => color::multiply(look.color, color::from_rgb24(t)),
            None => look.color,
        }
    };
    if top_look.kind == Kind::Water || top_look.wet {
        let Some((floor_h, floor)) = raw.floor else { return Column::UNKNOWN };
        let depth = (raw.top.0 - floor_h).clamp(0, 255) as u8;
        let grows = raw.on_floor.filter(|&s| palette.look(s).is_some_and(|l| l.kind == Kind::Solid));
        let color = match grows {
            Some(plant) => tinted(src, plant, [x, floor_h, z], palette),
            None => tinted(src, floor, [x, floor_h - 1, z], palette),
        };
        let tint_of = if top_look.kind == Kind::Water { Some(raw.top.1) } else { water_state };
        let tint = tint_of.and_then(|w| src.tint(w, 0, [x, raw.top.0 - 1, z], biome));
        let water = color::multiply(palette.water(), tint.map_or(color::pack(255, 255, 255, 255), color::from_rgb24));
        return Column { height: floor_h as i16, color, water, depth, glow: false, top: surface, biome };
    }
    // what is seen: the top block, else the ground's (under thin grass), else further down (under glass)
    let (ground_h, ground) = raw.ground;
    let mut seen = (raw.top.1, raw.top.0 - 1, top_look);
    if top_look.kind == Kind::Hidden {
        if let Some(l) = palette.look(ground) {
            seen = (ground, ground_h - 1, l);
        }
        // at most 24 blocks further down: the bound is fixed before the walk, which moves `seen`
        let (mut y, bottom) = (seen.1, seen.1.saturating_sub(24));
        while seen.2.kind == Kind::Hidden && y > bottom {
            y -= 1;
            let Some(s) = src.below(palette, y) else { break };
            if let Some(l) = palette.look(s) {
                seen = (s, y, l);
            }
        }
    }
    let (state, y, look) = seen;
    let ground_look = palette.look(ground);
    let height = ground_h - i32::from(ground_look.is_some_and(|l| l.thin));
    let mut color = if look.kind == Kind::Hidden {
        CLEAR
    } else if look.glow {
        look.color
    } else {
        tinted(src, state, [x, y, z], palette)
    };
    // a thin cover with holes (fallen leaves, petals) over the ground: the ground shows between
    if look.cover < 250 && y >= ground_h && ground_look.is_some_and(|g| g.kind == Kind::Solid) {
        let under = tinted(src, ground, [x, ground_h - 1, z], palette);
        color = color::mix(under, color, look.cover as f32 / 255.0);
    }
    Column { height: height as i16, color, water: CLEAR, depth: 0, glow: look.glow, top: surface, biome }
}

#[derive(Default)]
pub struct Scanner {
    cursor: Option<ChunkDeltaCursor>,
    pending: Vec<(i32, i32)>,
    queued: HashSet<(i32, i32)>,
    last_read: HashMap<(i32, i32), u64>,
    tick: u64,
    /// The game's state for each block name a chunk's sections use.
    ids: HashMap<String, Option<BlockState>>,
}

impl Scanner {
    /// Forget what was queued (the player changed dimension).
    pub fn reset(&mut self) {
        *self = Scanner::default();
    }

    /// Whether the chunks around the player have all been read once: the biomes there are known, so a save's
    /// chunks can be tinted by them.
    pub fn settled(&self) -> bool {
        self.tick > 20 && self.pending.is_empty()
    }

    /// Whether this chunk was read from the client this session: what the client holds is newer than a save.
    pub fn has_read(&self, chunk: (i32, i32)) -> bool {
        self.last_read.contains_key(&chunk)
    }

    fn enqueue(&mut self, chunk: (i32, i32)) {
        if self.queued.insert(chunk) {
            self.pending.push(chunk);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        host: &mut dyn ClientHost,
        stores: &mut HashMap<String, MapStore>,
        palette: &mut Palette,
        tints: &mut Tints,
        dimension: &str,
        // the store the chunks go to, and the band's top Y when the map is a slice of a place with a roof
        key: &str,
        slice: Option<i32>,
        player: (f64, f64, f32),
    ) -> u32 {
        if dimension.is_empty() {
            return 0;
        }
        let Some(level) = host.level(dimension) else { return 0 };
        self.tick += 1;
        let (pcx, pcz) = ((player.0.floor() as i32) >> 4, (player.1.floor() as i32) >> 4);

        if let Some(deltas) = host.level_chunk_deltas(level, self.cursor) {
            self.cursor = Some(deltas.cursor);
            for change in &deltas.changes {
                if change.loaded {
                    self.enqueue((change.pos[0], change.pos[1]));
                }
            }
        }
        if self.tick.is_multiple_of(RESCAN_EVERY) {
            for dz in -RESCAN_RADIUS..=RESCAN_RADIUS {
                for dx in -RESCAN_RADIUS..=RESCAN_RADIUS {
                    self.enqueue((pcx + dx, pcz + dz));
                }
            }
        }

        let store = stores.entry(key.to_owned()).or_default();
        let mut read = 0;
        for _ in 0..PER_TICK {
            // the nearest first
            let Some(i) = (0..self.pending.len()).min_by_key(|&i| {
                let (cx, cz) = self.pending[i];
                (cx - pcx).pow(2) + (cz - pcz).pow(2)
            }) else {
                break;
            };
            let chunk = self.pending.swap_remove(i);
            self.queued.remove(&chunk);
            let columns = match slice {
                Some(top) => cave::read_slice(host, palette, store, tints, &mut self.ids, level, chunk, top),
                None => read_chunk(host, palette, store, tints, level, chunk),
            };
            if let Some(columns) = columns {
                store.set_chunk(chunk.0, chunk.1, &columns);
                self.last_read.insert(chunk, self.tick);
                read += 1;
            }
        }
        read
    }
}

/// The client's world as a column's source: blocks and tints as the game holds them, each tint remembered for
/// chunks read from a save.
pub struct Live<'a> {
    pub host: &'a dyn ClientHost,
    pub level: LevelRef,
    pub tints: &'a mut Tints,
    pub x: i32,
    pub z: i32,
    /// The column lies amid its own biome, away from the chunk's edge: the game's tint here is the biome's own,
    /// not blended with a neighbour's (or with no biome, past the loaded world), so it can stand for the biome.
    pub pure: bool,
}

impl Source for Live<'_> {
    fn below(&mut self, palette: &mut Palette, y: i32) -> Option<BlockState> {
        let s = self.level.block_state(self.host, [self.x, y, self.z])?;
        palette.resolve(self.host, [s]);
        Some(s)
    }

    fn tint(&mut self, state: BlockState, tint: i32, pos: [i32; 3], biome: u16) -> Option<u32> {
        let c = self.host.block_tint_color(state, tint, pos)?;
        if self.pure {
            self.tints.learn(biome, state, tint, c);
            self.tints.place(biome, pos);
        }
        Some(c)
    }
}

/// One chunk's 256 columns from what the client holds, or `None` when it does not hold it.
fn read_chunk(
    host: &dyn ClientHost,
    palette: &mut Palette,
    store: &mut MapStore,
    tints: &mut Tints,
    level: LevelRef,
    (cx, cz): (i32, i32),
) -> Option<Vec<Column>> {
    let columns: Vec<(i32, i32)> = (0..256).map(|i| (cx * 16 + i % 16, cz * 16 + i / 16)).collect();
    let read = |map: Heightmap| -> Option<Vec<SurfaceColumn>> {
        let got = host.client_surface_columns(&columns, map).ok()?;
        got.into_iter().collect()
    };
    let tops = read(Heightmap::WorldSurface)?;
    let grounds = read(Heightmap::MotionBlocking)?;
    palette.resolve(host, tops.iter().chain(&grounds).map(|c| c.block));
    let floors = if tops.iter().any(|c| is_sea(palette, c.block)) { Some(read(Heightmap::OceanFloor)?) } else { None };
    // what grows on each sea floor: the block just above it
    let mut on_floor: Vec<Option<BlockState>> = vec![None; 256];
    if let Some(f) = &floors {
        for i in (0..256).filter(|&i| is_sea(palette, tops[i].block)) {
            let (x, z) = columns[i];
            on_floor[i] = level.block_state(host, [x, f[i].height, z]);
        }
        palette.resolve(host, f.iter().map(|c| c.block).chain(on_floor.iter().flatten().copied()));
    }
    let water_state = host.block_state_id("minecraft:water");
    // columns amid their own biome: every column within PURE of them is of it, all inside the chunk
    const PURE: i32 = 3;
    let pure = |i: usize| -> bool {
        let (lx, lz) = ((i % 16) as i32, (i / 16) as i32);
        (PURE..16 - PURE).contains(&lx)
            && (PURE..16 - PURE).contains(&lz)
            && (-PURE..=PURE)
                .all(|dz| (-PURE..=PURE).all(|dx| tops[((lz + dz) * 16 + lx + dx) as usize].biome == tops[i].biome))
    };
    let mut out = Vec::with_capacity(256);
    for i in 0..256 {
        let (x, z) = columns[i];
        let raw = Raw {
            top: (tops[i].height, tops[i].block),
            ground: (grounds[i].height, grounds[i].block),
            floor: floors.as_ref().map(|f| (f[i].height, f[i].block)),
            on_floor: on_floor[i],
            biome: store.biome(&tops[i].biome),
        };
        let mut src = Live { host, level, tints, x, z, pure: pure(i) };
        out.push(column(palette, &raw, (x, z), water_state, &mut src));
    }
    Some(out)
}

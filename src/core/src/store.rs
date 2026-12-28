//! The map's memory: one tile per chunk, holding what was read from the world (its `Column`s) and the picture made
//! from it: the lit colours and their mip levels, so a zoomed-out map reads fewer, larger pixels.

use crate::color::{self, CLEAR, Rgba};
use crate::light::Light;
use std::collections::{HashMap, HashSet};

/// A chunk's side in blocks.
pub const CHUNK: i32 = 16;
const AREA: usize = (CHUNK * CHUNK) as usize;
/// Pixel levels of a tile: 16x16, 8x8, 4x4, 2x2, 1x1 (one pixel is `2^level` blocks).
pub const LEVELS: usize = 5;
/// No tile at this place.
pub const NONE: u32 = u32::MAX;

/// What the world gave for one block column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Column {
    /// The height the relief is read from: one above the ground's top block (plants, snow and carpets on it left
    /// out), and under water one above the sea floor.
    pub height: i16,
    /// The colour of what is seen on top, before light: the top block's texture tinted by its biome (grass, a
    /// flower, snow, the weed on a sea floor). Alpha 0: nothing known (not loaded, or a void column).
    pub color: Rgba,
    /// Water over it: the water's colour, tinted by its biome, with how opaque it is in alpha. Clear when dry.
    pub water: Rgba,
    /// How deep that water is, in blocks.
    pub depth: u8,
    /// It gives light of its own (lava, a light block): drawn at its colour, unlit.
    pub glow: bool,
    /// The Y of the topmost block (the water's surface over a sea), for what the cursor shows.
    pub top: i16,
    /// Its biome, as an index of [`MapStore::biome_name`].
    pub biome: u16,
}

impl Column {
    pub const UNKNOWN: Column =
        Column { height: 0, color: CLEAR, water: CLEAR, depth: 0, glow: false, top: 0, biome: 0 };

    pub fn known(&self) -> bool {
        color::alpha(self.color) != 0
    }

    pub fn wet(&self) -> bool {
        color::alpha(self.water) != 0
    }
}

pub struct Chunk {
    pos: (i32, i32),
    cols: [Column; AREA],
    /// `mips[l]` is `(16 >> l)` squared pixels, row by row from the north-west corner.
    mips: [Vec<Rgba>; LEVELS],
}

impl Chunk {
    fn empty(pos: (i32, i32)) -> Chunk {
        Chunk {
            pos,
            cols: [Column::UNKNOWN; AREA],
            mips: std::array::from_fn(|l| vec![CLEAR; (AREA >> (2 * l)).max(1)]),
        }
    }

    pub fn pos(&self) -> (i32, i32) {
        self.pos
    }

    pub fn column(&self, x: usize, z: usize) -> Column {
        self.cols[z * 16 + x]
    }

    /// The tile's pixels at `level`.
    pub fn pixels(&self, level: usize) -> &[Rgba] {
        &self.mips[level.min(LEVELS - 1)]
    }
}

pub struct MapStore {
    slab: Vec<Chunk>,
    index: HashMap<(i32, i32), u32>,
    light: Light,
    version: u64,
    /// Chunks whose pictures changed since the last [`MapStore::take_changed`].
    changed: Vec<(i32, i32)>,
    changed_set: HashSet<(i32, i32)>,
    biomes: Vec<String>,
    biome_index: HashMap<String, u16>,
    /// Chunks that changed since the last [`MapStore::take_dirty`]: what is not yet kept on disk.
    dirty: Vec<(i32, i32)>,
    dirty_set: HashSet<(i32, i32)>,
}

impl Default for MapStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MapStore {
    pub fn new() -> MapStore {
        MapStore {
            slab: Vec::new(),
            index: HashMap::new(),
            light: Light::default(),
            version: 0,
            changed: Vec::new(),
            changed_set: HashSet::new(),
            biomes: vec![String::new()],
            biome_index: HashMap::new(),
            dirty: Vec::new(),
            dirty_set: HashSet::new(),
        }
    }

    /// Changes whenever any picture changes: a renderer that drew at this version has nothing new to draw.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn len(&self) -> usize {
        self.slab.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slab.is_empty()
    }

    pub fn slot(&self, cx: i32, cz: i32) -> u32 {
        self.index.get(&(cx, cz)).copied().unwrap_or(NONE)
    }

    pub fn tile(&self, slot: u32) -> &Chunk {
        &self.slab[slot as usize]
    }

    pub fn chunk(&self, cx: i32, cz: i32) -> Option<&Chunk> {
        self.index.get(&(cx, cz)).map(|&s| &self.slab[s as usize])
    }

    /// The index of biome `name` (`minecraft:plains`), adding it when new; 0 is "unknown".
    pub fn biome(&mut self, name: &str) -> u16 {
        if let Some(&i) = self.biome_index.get(name) {
            return i;
        }
        let i = self.biomes.len().min(u16::MAX as usize) as u16;
        self.biomes.push(name.to_owned());
        self.biome_index.insert(name.to_owned(), i);
        i
    }

    /// Every biome name given a number so far, by number (0 is the empty name).
    pub fn biome_names(&self) -> &[String] {
        &self.biomes
    }

    pub fn biome_name(&self, index: u16) -> &str {
        self.biomes.get(index as usize).map_or("", String::as_str)
    }

    pub fn set_light(&mut self, light: Light) {
        self.light = light;
        for s in 0..self.slab.len() as u32 {
            self.reshade(s);
        }
        self.version += 1;
    }

    /// The column at a block position, if its tile is known there.
    pub fn column(&self, x: i32, z: i32) -> Option<Column> {
        let c = self.chunk(x.div_euclid(CHUNK), z.div_euclid(CHUNK))?;
        let col = c.column(x.rem_euclid(CHUNK) as usize, z.rem_euclid(CHUNK) as usize);
        col.known().then_some(col)
    }

    /// The chunks whose pictures changed since the last call, each once.
    pub fn take_changed(&mut self) -> Vec<(i32, i32)> {
        self.changed_set.clear();
        std::mem::take(&mut self.changed)
    }

    /// Stores a chunk's 256 columns (row by row from its north-west corner) and redraws it and the tiles its edge
    /// lights: the one to the south and the one to the east.
    pub fn set_chunk(&mut self, cx: i32, cz: i32, cols: &[Column]) {
        if self.put(cx, cz, cols) && self.dirty_set.insert((cx, cz)) {
            self.dirty.push((cx, cz));
        }
    }

    /// Like [`MapStore::set_chunk`] for a chunk that comes from the disk: it is not marked as changed, so it is
    /// not written back. Does nothing where the world already gave the chunk.
    pub fn load_chunk(&mut self, cx: i32, cz: i32, cols: &[Column]) {
        if !self.index.contains_key(&(cx, cz)) {
            self.put(cx, cz, cols);
        }
    }

    /// The chunks that changed since the last call, each once, with their columns.
    pub fn take_dirty(&mut self) -> Vec<(i32, i32)> {
        self.dirty_set.clear();
        std::mem::take(&mut self.dirty)
    }

    /// The 256 columns of a chunk, row by row from its north-west corner.
    pub fn columns(&self, cx: i32, cz: i32) -> Option<&[Column]> {
        self.chunk(cx, cz).map(|c| &c.cols[..])
    }

    fn put(&mut self, cx: i32, cz: i32, cols: &[Column]) -> bool {
        assert_eq!(cols.len(), AREA, "a chunk has 256 columns");
        let slot = match self.index.get(&(cx, cz)) {
            Some(&s) => s,
            None => {
                self.slab.push(Chunk::empty((cx, cz)));
                let s = (self.slab.len() - 1) as u32;
                self.index.insert((cx, cz), s);
                s
            }
        };
        if self.slab[slot as usize].cols[..] == *cols {
            return false;
        }
        self.slab[slot as usize].cols.copy_from_slice(cols);
        self.reshade(slot);
        for (dx, dz) in [(0, 1), (1, 0)] {
            if let Some(&n) = self.index.get(&(cx + dx, cz + dz)) {
                self.reshade(n);
            }
        }
        self.version += 1;
        true
    }

    fn reshade(&mut self, slot: u32) {
        let (cx, cz) = self.slab[slot as usize].pos;
        let light = self.light;
        // the tiles to the north and the west, whose edge columns this one's edge is lit against
        let north = self.index.get(&(cx, cz - 1)).copied();
        let west = self.index.get(&(cx - 1, cz)).copied();
        let at = |x: i32, z: i32| -> Option<Column> {
            let s = match (x < 0, z < 0) {
                (false, false) => slot,
                (true, false) => west?,
                (false, true) => north?,
                (true, true) => return None,
            };
            let col = self.slab[s as usize].cols[(z.rem_euclid(CHUNK) * CHUNK + x.rem_euclid(CHUNK)) as usize];
            col.known().then_some(col)
        };
        let mut level0 = vec![CLEAR; AREA];
        for z in 0..CHUNK {
            for x in 0..CHUNK {
                let col = self.slab[slot as usize].cols[(z * CHUNK + x) as usize];
                if !col.known() {
                    continue;
                }
                let h = col.height as i32;
                // a step to a neighbour of the same kind: land against a sea floor is a shore, not a cliff
                let rise =
                    |nx: i32, nz: i32| at(nx, nz).filter(|n| n.wet() == col.wet()).map_or(0, |n| h - n.height as i32);
                let ground = if col.glow {
                    color::opaque(col.color)
                } else {
                    light.ground(color::opaque(col.color), h, rise(x, z - 1), rise(x - 1, z))
                };
                level0[(z * CHUNK + x) as usize] =
                    if col.wet() { light.water(ground, col.water, col.depth) } else { ground };
            }
        }
        let chunk = &mut self.slab[slot as usize];
        let before = std::mem::replace(&mut chunk.mips[0], level0);
        if before == chunk.mips[0] {
            return;
        }
        for l in 1..LEVELS {
            let side = (CHUNK as usize) >> l;
            let prev = (CHUNK as usize) >> (l - 1);
            let mut out = vec![CLEAR; side * side];
            for z in 0..side {
                for x in 0..side {
                    let at = |dx: usize, dz: usize| chunk.mips[l - 1][(z * 2 + dz) * prev + x * 2 + dx];
                    out[z * side + x] = color::average4([at(0, 0), at(1, 0), at(0, 1), at(1, 1)]);
                }
            }
            chunk.mips[l] = out;
        }
        if self.changed_set.insert((cx, cz)) {
            self.changed.push((cx, cz));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::pack;

    fn land(h: i16, c: Rgba) -> Column {
        Column { height: h, color: c, ..Column::UNKNOWN }
    }

    fn flat(h: i16, c: Rgba) -> Vec<Column> {
        vec![land(h, c); AREA]
    }

    fn red(s: &MapStore, cx: i32, cz: i32, x: usize, z: usize) -> u8 {
        color::rgb(s.chunk(cx, cz).unwrap().pixels(0)[z * 16 + x])[0]
    }

    #[test]
    fn flat_ground_is_lit_evenly() {
        let mut s = MapStore::new();
        s.set_chunk(0, 0, &flat(70, pack(100, 150, 50, 255)));
        let px = s.chunk(0, 0).unwrap().pixels(0);
        assert!(px.iter().all(|&p| p == px[0]));
        assert!(color::rgb(px[0])[0] >= 100, "lit about at its colour");
    }

    #[test]
    fn a_slope_facing_the_light_is_brighter_than_one_facing_away() {
        let c = pack(100, 100, 100, 255);
        // height rises to the south: each column is higher than the one north of it
        let rising: Vec<Column> = (0..AREA).map(|i| land(70 + (i / 16) as i16, c)).collect();
        let falling: Vec<Column> = (0..AREA).map(|i| land(90 - (i / 16) as i16, c)).collect();
        let (mut a, mut b) = (MapStore::new(), MapStore::new());
        a.set_chunk(0, 0, &rising);
        b.set_chunk(0, 0, &falling);
        assert!(
            red(&a, 0, 0, 8, 8) > 110 && red(&b, 0, 0, 8, 8) < 70,
            "{} {}",
            red(&a, 0, 0, 8, 8),
            red(&b, 0, 0, 8, 8)
        );
    }

    #[test]
    fn only_what_the_world_gave_is_marked_for_the_disk() {
        let cols = vec![land(70, pack(100, 100, 100, 255)); AREA];
        let mut s = MapStore::new();
        s.set_chunk(0, 0, &cols);
        s.set_chunk(0, 0, &cols);
        s.load_chunk(1, 0, &cols);
        assert_eq!(s.take_dirty(), vec![(0, 0)], "once, and not the one read from disk");
        assert!(s.take_dirty().is_empty());
        assert!(s.chunk(1, 0).is_some(), "but it is on the map");
        assert_eq!(s.columns(1, 0).map(<[Column]>::len), Some(AREA));
    }

    #[test]
    fn the_disk_does_not_overwrite_what_the_world_gave() {
        let (old, new) = (pack(10, 10, 10, 255), pack(200, 200, 200, 255));
        let mut s = MapStore::new();
        s.set_chunk(0, 0, &vec![land(70, new); AREA]);
        s.load_chunk(0, 0, &vec![land(70, old); AREA]);
        assert_eq!(s.column(3, 3).unwrap().color, new);
    }

    #[test]
    fn one_step_draws_one_line() {
        // a terrace: the northern half one block higher. Only the first row south of the step is in the shade.
        let c = pack(100, 100, 100, 255);
        let cols: Vec<Column> = (0..AREA).map(|i| land(if i / 16 < 8 { 71 } else { 70 }, c)).collect();
        let mut s = MapStore::new();
        s.set_chunk(0, 0, &cols);
        let (above, line, below) = (red(&s, 0, 0, 5, 7), red(&s, 0, 0, 5, 8), red(&s, 0, 0, 5, 9));
        assert_eq!(above, below);
        assert!(line < above * 2 / 3, "{line} {above}");
    }

    #[test]
    fn a_sea_floor_shows_through_water_more_faintly_than_land() {
        let c = pack(100, 100, 100, 255);
        let water = pack(40, 80, 160, 180);
        let ramp = |wet: bool| -> Vec<Column> {
            (0..AREA)
                .map(|i| Column {
                    water: if wet { water } else { CLEAR },
                    depth: if wet { 3 } else { 0 },
                    ..land(50 + (i / 16) as i16, c)
                })
                .collect()
        };
        let (mut dry, mut sea) = (MapStore::new(), MapStore::new());
        dry.set_chunk(0, 0, &ramp(false));
        sea.set_chunk(0, 0, &ramp(true));
        let flat_sea: Vec<Column> = (0..AREA).map(|_| Column { water, depth: 3, ..land(50, c) }).collect();
        let mut calm = MapStore::new();
        calm.set_chunk(0, 0, &flat_sea);
        let (d, s, f) = (red(&dry, 0, 0, 8, 8) as i32, red(&sea, 0, 0, 8, 8) as i32, red(&calm, 0, 0, 8, 8) as i32);
        assert!(s != f, "the floor's slope still shows");
        assert!((s - f).abs() < (d - 100).abs(), "but less than on land: {s} {f} {d}");
    }

    #[test]
    fn land_next_to_a_sea_floor_is_not_a_cliff() {
        let c = pack(100, 100, 100, 255);
        let cols: Vec<Column> = (0..AREA)
            .map(|i| {
                if i / 16 < 8 {
                    land(70, c)
                } else {
                    Column { water: pack(40, 80, 160, 180), depth: 20, ..land(50, c) }
                }
            })
            .collect();
        let mut s = MapStore::new();
        s.set_chunk(0, 0, &cols);
        // the first row of sea south of the shore is lit as the open sea is
        assert_eq!(red(&s, 0, 0, 5, 8), red(&s, 0, 0, 5, 12));
    }

    #[test]
    fn a_new_neighbour_relights_the_edge_row_it_faces() {
        let c = pack(100, 100, 100, 255);
        let mut s = MapStore::new();
        s.set_chunk(0, 1, &flat(70, c)); // south chunk first: nothing north of it yet
        let before = red(&s, 0, 1, 0, 0);
        s.set_chunk(0, 0, &flat(71, c)); // the north chunk is higher: the south chunk's first row is in its shade
        assert!(red(&s, 0, 1, 0, 0) < before);
        assert_eq!(red(&s, 0, 1, 0, 1), before);
        assert!(s.take_changed().contains(&(0, 1)));
        assert!(s.take_changed().is_empty());
    }

    #[test]
    fn mips_average_and_top_level_is_one_pixel() {
        let mut s = MapStore::new();
        s.set_chunk(-3, 7, &flat(70, pack(10, 20, 30, 255)));
        let t = s.chunk(-3, 7).unwrap();
        assert_eq!(t.pixels(1).len(), 64);
        assert_eq!(t.pixels(4), &[t.pixels(0)[0]]);
    }

    #[test]
    fn same_data_does_not_change_the_version() {
        let mut s = MapStore::new();
        let cols = flat(64, pack(1, 2, 3, 255));
        s.set_chunk(0, 0, &cols);
        let v = s.version();
        s.set_chunk(0, 0, &cols);
        assert_eq!(s.version(), v);
    }

    #[test]
    fn column_lookup_uses_floor_for_negative_positions() {
        let mut s = MapStore::new();
        s.set_chunk(-1, -1, &flat(64, pack(9, 9, 9, 255)));
        assert!(s.column(-1, -1).is_some());
        assert!(s.column(0, -1).is_none());
    }

    #[test]
    fn biomes_are_kept_by_index() {
        let mut s = MapStore::new();
        let p = s.biome("minecraft:plains");
        assert_eq!(s.biome("minecraft:plains"), p);
        assert_ne!(s.biome("minecraft:ocean"), p);
        assert_eq!(s.biome_name(p), "minecraft:plains");
        assert_eq!(s.biome_name(0), "");
    }
}

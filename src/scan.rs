//! Reads the world the client holds into the map: which chunks to read, and how a column becomes a colour.

use std::collections::{HashMap, HashSet};

use meridian_core::color::{self, Rgba};
use meridian_core::{Column, MapStore};
use mod_api::{BlockState, ChunkDeltaCursor, ClientHost, Heightmap, SurfaceColumn};

use crate::palette::Palette;

/// Chunks read per client tick.
const PER_TICK: usize = 4;
/// Chunks around the player read again now and then, to pick up what was built or broken.
const RESCAN_RADIUS: i32 = 4;
const RESCAN_EVERY: u64 = 40;

#[derive(Default)]
pub struct Scanner {
    cursor: Option<ChunkDeltaCursor>,
    pending: Vec<(i32, i32)>,
    queued: HashSet<(i32, i32)>,
    last_read: HashMap<(i32, i32), u64>,
    tick: u64,
}

impl Scanner {
    /// Forget what was queued (the player changed dimension).
    pub fn reset(&mut self) {
        *self = Scanner::default();
    }

    fn enqueue(&mut self, chunk: (i32, i32)) {
        if self.queued.insert(chunk) {
            self.pending.push(chunk);
        }
    }

    pub fn tick(
        &mut self,
        host: &mut dyn ClientHost,
        stores: &mut HashMap<String, MapStore>,
        palette: &mut Palette,
        dimension: &str,
        player: (f64, f64, f32),
    ) {
        if dimension.is_empty() {
            return;
        }
        let Some(level) = host.level(dimension) else { return };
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

        let store = stores.entry(dimension.to_owned()).or_default();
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
            if let Some(columns) = read_chunk(host, palette, chunk) {
                store.set_chunk(chunk.0, chunk.1, &columns);
                self.last_read.insert(chunk, self.tick);
            }
        }
    }
}

/// One chunk's 256 columns, or `None` when the client does not hold it.
fn read_chunk(host: &dyn ClientHost, palette: &mut Palette, (cx, cz): (i32, i32)) -> Option<Vec<Column>> {
    let columns: Vec<(i32, i32)> = (0..256).map(|i| (cx * 16 + i % 16, cz * 16 + i / 16)).collect();
    let tops = host.client_surface_columns(&columns, Heightmap::MotionBlocking).ok()?;
    if tops.iter().any(Option::is_none) {
        return None;
    }
    let tops: Vec<SurfaceColumn> = tops.into_iter().flatten().collect();
    palette.resolve(host, tops.iter().map(|c| c.block));
    let wet = tops.iter().any(|c| palette.face(c.block).is_some_and(|f| f.water));
    let floors: Option<Vec<SurfaceColumn>> = if wet {
        let f = host.client_surface_columns(&columns, Heightmap::OceanFloor).ok()?;
        let f: Vec<SurfaceColumn> = f.into_iter().flatten().collect();
        (f.len() == 256).then_some(f)
    } else {
        None
    };
    if let Some(f) = &floors {
        palette.resolve(host, f.iter().map(|c| c.block));
    }
    let mut out = Vec::with_capacity(256);
    for (i, top) in tops.iter().enumerate() {
        let (x, z) = columns[i];
        let Some(face) = palette.face(top.block) else {
            out.push(Column::UNKNOWN);
            continue;
        };
        let top_color = tinted(host, top.block, face.tint_index, [x, top.height - 1, z], face.color);
        if face.water {
            let floor = floors.as_ref().map(|f| &f[i]);
            let floor_color = floor
                .and_then(|f| {
                    palette.face(f.block).map(|ff| tinted(host, f.block, ff.tint_index, [x, f.height - 1, z], ff.color))
                })
                .unwrap_or(color::pack(40, 40, 50, 255));
            let depth = floor.map_or(8, |f| (top.height - f.height).max(0));
            // the game tints water by the biomes around it, as it does when it draws the block
            let water = host
                .block_tint_color(top.block, 0, [x, top.height - 1, z])
                .map_or(color::from_rgb24(crate::palette::DEFAULT_WATER), color::from_rgb24);
            // the relief shows the sea floor; the colour is the water laid over it
            let floor_height = floor.map_or(top.height - depth, |f| f.height);
            out.push(Column { height: floor_height as i16, color: color::sea(floor_color, water, depth), water: true });
        } else {
            out.push(Column { height: top.height as i16, color: top_color, water: false });
        }
    }
    Some(out)
}

fn tinted(host: &dyn ClientHost, state: BlockState, tint_index: i32, pos: [i32; 3], base: Rgba) -> Rgba {
    if tint_index < 0 {
        return base;
    }
    match host.block_tint_color(state, tint_index, pos) {
        Some(t) => color::multiply(base, color::from_rgb24(t)),
        None => base,
    }
}

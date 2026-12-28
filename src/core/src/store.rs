//! The map's memory: one tile per chunk, each holding what was read from the world (`Column`s) and the picture made
//! from it (the shaded colours and their mip levels, so a zoomed-out map reads fewer, larger pixels).

use crate::color::{self, CLEAR, Rgba};
use std::collections::HashMap;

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
    /// The first free Y above the surface (the height map's value).
    pub height: i16,
    /// The colour the column shows before shading: its top block's texture, tinted by its biome, with water laid
    /// over what lies under it. Alpha 0: nothing known (not loaded, or a void column).
    pub color: Rgba,
    /// Water on top: it is drawn flat, the relief under it is not shaded.
    pub water: bool,
}

impl Column {
    pub const UNKNOWN: Column = Column { height: 0, color: CLEAR, water: false };
}

/// How strongly the relief shows. Light comes from the upper left, so a slope that faces north or west is brighter.
#[derive(Clone, Copy, Debug)]
pub struct Shading {
    pub north: f32,
    pub west: f32,
    pub min: f32,
    pub max: f32,
}

impl Default for Shading {
    fn default() -> Self {
        Shading { north: 0.085, west: 0.04, min: 0.55, max: 1.4 }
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
    shading: Shading,
    version: u64,
}

impl Default for MapStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MapStore {
    pub fn new() -> MapStore {
        MapStore { slab: Vec::new(), index: HashMap::new(), shading: Shading::default(), version: 0 }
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

    pub fn set_shading(&mut self, shading: Shading) {
        self.shading = shading;
        let slots: Vec<u32> = (0..self.slab.len() as u32).collect();
        for s in slots {
            self.reshade(s);
        }
        self.version += 1;
    }

    /// The column at a block position, if its tile is known there.
    pub fn column(&self, x: i32, z: i32) -> Option<Column> {
        let c = self.chunk(x.div_euclid(CHUNK), z.div_euclid(CHUNK))?;
        let col = c.column(x.rem_euclid(CHUNK) as usize, z.rem_euclid(CHUNK) as usize);
        (color::alpha(col.color) != 0).then_some(col)
    }

    /// Stores a chunk's 256 columns (row by row from its north-west corner) and redraws it and the two tiles its
    /// edge shades: the one to the south and the one to the east.
    pub fn set_chunk(&mut self, cx: i32, cz: i32, cols: &[Column]) {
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
            return;
        }
        self.slab[slot as usize].cols.copy_from_slice(cols);
        self.reshade(slot);
        for (dx, dz) in [(0, 1), (1, 0)] {
            if let Some(&n) = self.index.get(&(cx + dx, cz + dz)) {
                self.reshade(n);
            }
        }
        self.version += 1;
    }

    /// The height at block `(x, z)` of tile `(cx, cz)`'s neighbour space: another tile's when the position is outside
    /// this one, `None` where nothing is known.
    fn neighbour_height(&self, cx: i32, cz: i32, x: i32, z: i32) -> Option<i16> {
        let (tx, lx) = (cx + x.div_euclid(CHUNK), x.rem_euclid(CHUNK));
        let (tz, lz) = (cz + z.div_euclid(CHUNK), z.rem_euclid(CHUNK));
        let c = &self.slab[*self.index.get(&(tx, tz))? as usize];
        let col = c.cols[(lz * CHUNK + lx) as usize];
        (color::alpha(col.color) != 0 && !col.water).then_some(col.height)
    }

    fn reshade(&mut self, slot: u32) {
        let (cx, cz) = self.slab[slot as usize].pos;
        let sh = self.shading;
        let mut level0 = vec![CLEAR; AREA];
        for z in 0..CHUNK {
            for x in 0..CHUNK {
                let col = self.slab[slot as usize].cols[(z * CHUNK + x) as usize];
                if color::alpha(col.color) == 0 {
                    continue;
                }
                let k = if col.water {
                    1.0
                } else {
                    let h = col.height as i32;
                    let dn = self.neighbour_height(cx, cz, x, z - 1).map_or(0, |n| h - n as i32).clamp(-4, 4);
                    let dw = self.neighbour_height(cx, cz, x - 1, z).map_or(0, |n| h - n as i32).clamp(-4, 4);
                    (1.0 + sh.north * dn as f32 + sh.west * dw as f32).clamp(sh.min, sh.max)
                };
                level0[(z * CHUNK + x) as usize] = color::scale(col.color, k);
            }
        }
        let chunk = &mut self.slab[slot as usize];
        chunk.mips[0] = level0;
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::pack;

    fn flat(h: i16, c: Rgba) -> Vec<Column> {
        vec![Column { height: h, color: c, water: false }; AREA]
    }

    #[test]
    fn flat_ground_keeps_its_colour() {
        let mut s = MapStore::new();
        let c = pack(100, 150, 50, 255);
        s.set_chunk(0, 0, &flat(64, c));
        assert_eq!(s.chunk(0, 0).unwrap().pixels(0)[5 * 16 + 5], c);
    }

    #[test]
    fn a_slope_facing_the_light_is_brighter_than_one_facing_away() {
        let c = pack(100, 100, 100, 255);
        // height rises to the south: each column is higher than the one north of it
        let rising: Vec<Column> =
            (0..AREA).map(|i| Column { height: 60 + (i / 16) as i16, color: c, water: false }).collect();
        let falling: Vec<Column> =
            (0..AREA).map(|i| Column { height: 80 - (i / 16) as i16, color: c, water: false }).collect();
        let (mut a, mut b) = (MapStore::new(), MapStore::new());
        a.set_chunk(0, 0, &rising);
        b.set_chunk(0, 0, &falling);
        let lum = |s: &MapStore| color::rgb(s.chunk(0, 0).unwrap().pixels(0)[8 * 16 + 8])[0];
        assert!(lum(&a) > 100 && lum(&b) < 100, "{} {}", lum(&a), lum(&b));
    }

    #[test]
    fn water_is_flat_whatever_its_depth() {
        let w = pack(40, 60, 200, 255);
        let cols: Vec<Column> =
            (0..AREA).map(|i| Column { height: 40 + (i / 16) as i16 * 3, color: w, water: true }).collect();
        let mut s = MapStore::new();
        s.set_chunk(0, 0, &cols);
        assert!(s.chunk(0, 0).unwrap().pixels(0).iter().all(|&p| p == w));
    }

    #[test]
    fn a_new_neighbour_reshades_the_edge_row_it_lights() {
        let c = pack(100, 100, 100, 255);
        let mut s = MapStore::new();
        s.set_chunk(0, 1, &flat(70, c)); // south chunk first: nothing north of it yet
        let before = s.chunk(0, 1).unwrap().pixels(0)[0];
        assert_eq!(before, c);
        s.set_chunk(0, 0, &flat(60, c)); // the north chunk is lower, so the south chunk's first row faces north
        assert!(color::rgb(s.chunk(0, 1).unwrap().pixels(0)[0])[0] > 100);
    }

    #[test]
    fn mips_average_and_top_level_is_one_pixel() {
        let mut s = MapStore::new();
        s.set_chunk(-3, 7, &flat(64, pack(10, 20, 30, 255)));
        let t = s.chunk(-3, 7).unwrap();
        assert_eq!(t.pixels(1).len(), 64);
        assert_eq!(t.pixels(4), &[pack(10, 20, 30, 255)]);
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
}

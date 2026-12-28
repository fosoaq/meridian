//! The big map is drawn the way a picture is zoomed: its pixels are made once, into square tiles of `TILE` texels,
//! and the game's renderer stretches them to the screen. Zooming moves no block: each stays where it was and only
//! grows or shrinks. A tile of level 0 holds a block in each texel; level `l` holds the mean of `2^l` x `2^l`
//! blocks, for a map zoomed out so far that a block is under a pixel (a texel never draws smaller than a pixel,
//! so nothing flickers when the map moves). This module is the arithmetic of it: which tiles a view needs, at
//! which level, and their texels.

use crate::color::{CLEAR, Rgba};
use crate::store::{CHUNK, LEVELS, MapStore};

/// Texels along a tile's side.
pub const TILE: usize = 256;
/// The coarsest level: a texel is a whole chunk.
pub const MAX_LEVEL: usize = LEVELS - 1;

/// A tile: its level and its place among that level's tiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    pub level: u8,
    pub x: i32,
    pub z: i32,
}

/// Blocks along a tile's side at `level`.
pub const fn span(level: usize) -> i32 {
    (TILE as i32) << level
}

/// Chunks along a tile's side at `level`.
pub const fn chunks_across(level: usize) -> i32 {
    span(level) / CHUNK
}

/// Texels a chunk takes along a side at `level`.
pub const fn chunk_texels(level: usize) -> usize {
    (CHUNK as usize) >> level
}

/// The level whose texels are the smallest that still cover a whole screen pixel at `pixels_per_block`
/// (physical pixels).
pub fn level_for(pixels_per_block: f64) -> usize {
    if pixels_per_block >= 1.0 || pixels_per_block <= 0.0 {
        return 0;
    }
    ((1.0 / pixels_per_block).log2().ceil().max(0.0) as usize).min(MAX_LEVEL)
}

impl TileKey {
    /// The tile of `level` that holds chunk `(cx, cz)`, and where in it (in texels) the chunk starts.
    pub fn of_chunk(level: usize, cx: i32, cz: i32) -> (TileKey, [u32; 2]) {
        let n = chunks_across(level);
        let key = TileKey { level: level as u8, x: cx.div_euclid(n), z: cz.div_euclid(n) };
        let t = chunk_texels(level) as u32;
        (key, [cx.rem_euclid(n) as u32 * t, cz.rem_euclid(n) as u32 * t])
    }

    /// The tile holding block `(x, z)` at `level`.
    pub fn of_block(level: usize, x: i32, z: i32) -> TileKey {
        TileKey { level: level as u8, x: x.div_euclid(span(level)), z: z.div_euclid(span(level)) }
    }

    /// Its north-west corner in blocks.
    pub fn origin(&self) -> (i32, i32) {
        let s = span(self.level as usize);
        (self.x * s, self.z * s)
    }

    /// The tile of a coarser level that holds this one, and the part of it (`[x, y, w, h]` in its texels) that
    /// covers this one: what to draw while this tile is not ready yet.
    pub fn parent(&self, level: usize) -> Option<(TileKey, [f32; 4])> {
        let up = level.checked_sub(self.level as usize).filter(|&d| d > 0)?;
        let n = 1 << up;
        let key = TileKey { level: level as u8, x: self.x.div_euclid(n), z: self.z.div_euclid(n) };
        let part = TILE as f32 / n as f32;
        let (ox, oz) = (self.x.rem_euclid(n) as f32 * part, self.z.rem_euclid(n) as f32 * part);
        Some((key, [ox, oz, part, part]))
    }

    /// Its texels, `TILE * TILE` row by row from the north-west corner: clear where nothing is known.
    pub fn texels(&self, store: &MapStore, out: &mut Vec<Rgba>) {
        out.clear();
        out.resize(TILE * TILE, CLEAR);
        let level = self.level as usize;
        let (n, t) = (chunks_across(level), chunk_texels(level));
        let (cx0, cz0) = (self.x * n, self.z * n);
        for dz in 0..n {
            for dx in 0..n {
                let Some(chunk) = store.chunk(cx0 + dx, cz0 + dz) else { continue };
                let px = chunk.pixels(level);
                for row in 0..t {
                    let at = (dz as usize * t + row) * TILE + dx as usize * t;
                    out[at..at + t].copy_from_slice(&px[row * t..row * t + t]);
                }
            }
        }
    }
}

/// The tiles of `level` a view needs: the world rectangle `[x0, z0, x1, z1]` (blocks) it shows.
pub fn covering(level: usize, [x0, z0, x1, z1]: [f64; 4]) -> impl Iterator<Item = TileKey> {
    let s = span(level) as f64;
    let (tx0, tx1) = ((x0 / s).floor() as i32, (x1 / s).floor() as i32);
    let (tz0, tz1) = ((z0 / s).floor() as i32, (z1 / s).floor() as i32);
    (tz0..=tz1).flat_map(move |z| (tx0..=tx1).map(move |x| TileKey { level: level as u8, x, z }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::pack;
    use crate::store::Column;

    #[test]
    fn a_texel_covers_at_least_a_pixel() {
        assert_eq!(level_for(4.0), 0);
        assert_eq!(level_for(1.0), 0);
        assert_eq!(level_for(0.99), 1);
        assert_eq!(level_for(0.5), 1);
        assert_eq!(level_for(0.3), 2);
        assert_eq!(level_for(1.0 / 64.0), MAX_LEVEL);
        for ppb in [0.9, 0.6, 0.26, 0.13, 0.07] {
            let l = level_for(ppb);
            assert!(ppb * (1u32 << l) as f64 >= 1.0, "{ppb}");
            assert!(ppb * (1u32 << l) as f64 / 2.0 < 1.0, "the finest such level, {ppb}");
        }
    }

    #[test]
    fn chunks_land_in_the_right_tile_on_both_sides_of_zero() {
        assert_eq!(TileKey::of_chunk(0, 0, 0), (TileKey { level: 0, x: 0, z: 0 }, [0, 0]));
        assert_eq!(TileKey::of_chunk(0, -1, 17), (TileKey { level: 0, x: -1, z: 1 }, [240, 16]));
        // level 2: a tile is 64 chunks across and a chunk is 4 texels
        assert_eq!(TileKey::of_chunk(2, -65, 3), (TileKey { level: 2, x: -2, z: 0 }, [252, 12]));
        assert_eq!(TileKey::of_block(1, -1, 511), TileKey { level: 1, x: -1, z: 0 });
    }

    #[test]
    fn a_coarser_tile_stands_in_for_the_finer_ones_it_covers() {
        let t = TileKey { level: 0, x: -1, z: 3 };
        let (p, part) = t.parent(2).unwrap();
        assert_eq!(p, TileKey { level: 2, x: -1, z: 0 });
        assert_eq!(part, [192.0, 192.0, 64.0, 64.0]);
        assert!(t.parent(0).is_none());
    }

    #[test]
    fn a_tile_holds_its_chunks_pixels_and_nothing_else() {
        let mut s = MapStore::new();
        let cols = vec![Column { height: 70, color: pack(100, 100, 100, 255), ..Column::UNKNOWN }; 256];
        s.set_chunk(-1, 0, &cols);
        let mut out = Vec::new();
        TileKey { level: 0, x: -1, z: 0 }.texels(&s, &mut out);
        let want = s.chunk(-1, 0).unwrap().pixels(0)[0];
        assert_eq!(out[15 * TILE + 240], want);
        assert_eq!(out[15 * TILE + 239], CLEAR);
        assert_eq!(out[16 * TILE + 240], CLEAR);
        // at the coarsest level the same chunk is one texel
        TileKey::of_chunk(MAX_LEVEL, -1, 0).0.texels(&s, &mut out);
        assert_eq!(out.iter().filter(|&&p| p != CLEAR).count(), 1);
    }

    #[test]
    fn covering_lists_every_tile_a_rectangle_touches() {
        let tiles: Vec<_> = covering(0, [-10.0, 0.0, 300.0, 10.0]).collect();
        assert_eq!(tiles.len(), 3);
        assert_eq!(tiles[0], TileKey { level: 0, x: -1, z: 0 });
    }
}

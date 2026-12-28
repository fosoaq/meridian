//! The big map's tiles on the GPU: one dynamic texture per tile (see `meridian_core::tiles`), made when a view first
//! needs it, kept in step with the map as chunks are read again (only the changed chunk's texels are sent), and
//! freed when unused for long.

use std::collections::HashMap;

use meridian_core::MapStore;
use meridian_core::color::Rgba;
use meridian_core::tiles::{MAX_LEVEL, TILE, TileKey, chunk_texels};
use mod_api::{ClientHost, Identifier};

/// Tiles kept on the GPU at most (256 KiB each): about a 4096-block square of level 0 and the coarser levels over it.
const KEEP: usize = 320;

#[derive(Default)]
pub struct TileCache {
    /// Resident tiles and the frame each was last drawn in.
    resident: HashMap<TileKey, u64>,
    frame: u64,
    /// Bumped when the cache is emptied, so a texture freed this frame and one made again never share a name.
    generation: u32,
    texels: Vec<Rgba>,
}

/// The RGBA8 bytes the game's texture upload takes.
pub fn bytes(px: &[Rgba]) -> Vec<u8> {
    px.iter().flat_map(|p| p.to_le_bytes()).collect()
}

impl TileCache {
    /// The texture's name of a tile, as `DrawContext::sprite` takes it.
    pub fn name(&self, key: TileKey) -> String {
        format!("meridian:tile/{}/{}/{}/{}", self.generation, key.level, key.x, key.z)
    }

    pub fn is_resident(&self, key: TileKey) -> bool {
        self.resident.contains_key(&key)
    }

    pub fn is_empty(&self) -> bool {
        self.resident.is_empty()
    }

    /// Sends the texels of chunks the store redrew to the resident tiles that show them.
    pub fn update(&mut self, host: &mut dyn ClientHost, store: &MapStore, changed: &[(i32, i32)]) {
        if self.resident.is_empty() {
            return;
        }
        for &(cx, cz) in changed {
            let Some(chunk) = store.chunk(cx, cz) else { continue };
            for level in 0..=MAX_LEVEL {
                let (key, origin) = TileKey::of_chunk(level, cx, cz);
                if !self.resident.contains_key(&key) {
                    continue;
                }
                let t = chunk_texels(level) as u32;
                let Ok(id) = Identifier::parse(&self.name(key)) else { continue };
                let _ = host.update_dynamic_texture_region(&id, origin, [t, t], &bytes(chunk.pixels(level)));
            }
        }
    }

    /// Makes the tiles in `needed` (nearest first) resident, at most `budget` new ones this frame, and marks them
    /// drawn. Answers how many it made.
    pub fn prepare(&mut self, host: &mut dyn ClientHost, store: &MapStore, needed: &[TileKey], budget: usize) -> usize {
        self.frame += 1;
        let mut made = 0;
        for &key in needed {
            if let Some(used) = self.resident.get_mut(&key) {
                *used = self.frame;
                continue;
            }
            if made == budget {
                continue;
            }
            key.texels(store, &mut self.texels);
            let Ok(id) = Identifier::parse(&self.name(key)) else { continue };
            if host.create_dynamic_texture(&id, TILE as u32, TILE as u32, &bytes(&self.texels)).is_ok() {
                self.resident.insert(key, self.frame);
                made += 1;
            }
        }
        self.evict(host);
        made
    }

    /// Keeps a coarse tile resident (it stands in while the fine ones are made) without counting as drawn.
    pub fn touch(&mut self, key: TileKey) {
        if let Some(used) = self.resident.get_mut(&key) {
            *used = self.frame;
        }
    }

    fn evict(&mut self, host: &mut dyn ClientHost) {
        if self.resident.len() <= KEEP {
            return;
        }
        let mut by_age: Vec<(u64, TileKey)> = self.resident.iter().map(|(k, &u)| (u, *k)).collect();
        by_age.sort();
        for (used, key) in by_age.into_iter().take(self.resident.len() - KEEP) {
            if used == self.frame {
                break;
            }
            if let Ok(id) = Identifier::parse(&self.name(key)) {
                let _ = host.free_dynamic_texture(&id);
            }
            self.resident.remove(&key);
        }
    }

    /// Frees every tile (another dimension, or the world was left).
    pub fn clear(&mut self, host: &mut dyn ClientHost) {
        for key in self.resident.keys().copied().collect::<Vec<_>>() {
            if let Ok(id) = Identifier::parse(&self.name(key)) {
                let _ = host.free_dynamic_texture(&id);
            }
        }
        self.resident.clear();
        self.generation = self.generation.wrapping_add(1);
    }
}

/// What tiles stand for a tile that is not resident yet: the nearest coarser one that is, and its part.
pub fn stand_in(cache: &TileCache, key: TileKey) -> Option<(TileKey, [f32; 4])> {
    (key.level as usize + 1..=MAX_LEVEL).filter_map(|l| key.parent(l)).find(|(p, _)| cache.is_resident(*p))
}

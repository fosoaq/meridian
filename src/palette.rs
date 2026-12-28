//! What a block looks like on the map: the mean colour of its top texture (the player's own resource pack
//! included), multiplied by the tint the game gives it where it stands (grass, leaves), and water laid over the
//! floor by its depth. Block textures are read once per block state and kept until the resources reload.

use std::collections::HashMap;

use meridian_core::color::{self, Rgba};
use mod_api::{BlockState, ClientHost, SpriteRef};

/// The colour of vanilla water with no biome to tint it.
pub const DEFAULT_WATER: u32 = WATER;

/// Blocks that have no model to read (fluids) or no visible top: a plain colour.
const FALLBACK: Rgba = color::pack(0x8f, 0x8f, 0x8f, 255);
const LAVA: Rgba = color::pack(0xd0, 0x5c, 0x14, 255);
/// The colour of vanilla water with no biome to tint it.
const WATER: u32 = 0x3f76e4;

#[derive(Clone, Copy, Debug)]
pub struct Face {
    pub color: Rgba,
    /// The model's tint index for the top face, -1 for none.
    pub tint_index: i32,
    pub water: bool,
}

#[derive(Default)]
pub struct Palette {
    faces: HashMap<BlockState, Face>,
    resources: u64,
}

impl Palette {
    pub fn face(&self, state: BlockState) -> Option<Face> {
        self.faces.get(&state).copied()
    }

    /// Reads the faces of every state in `states` that is not known yet, all in one call: the game decompresses its
    /// texture arrays for each call to `sprite_pixels`, so a tick asks once.
    pub fn resolve(&mut self, host: &dyn ClientHost, states: impl IntoIterator<Item = BlockState>) {
        let version = host.block_sprites_version();
        if version != self.resources {
            self.faces.clear();
            self.resources = version;
        }
        let mut missing: Vec<BlockState> = states.into_iter().filter(|s| !self.faces.contains_key(s)).collect();
        missing.sort_by_key(|s| format!("{s:?}"));
        missing.dedup();
        if missing.is_empty() {
            return;
        }
        let models = host.block_sprites(&missing);
        let mut wanted: Vec<(usize, SpriteRef, i32)> = Vec::new();
        for (i, state) in missing.iter().enumerate() {
            let name = host.block_state_string(*state).unwrap_or_default();
            let bare = name.split('[').next().unwrap_or("");
            if bare == "minecraft:water" || bare == "minecraft:bubble_column" {
                self.faces.insert(*state, Face { color: color::from_rgb24(WATER), tint_index: -1, water: true });
                continue;
            }
            if bare == "minecraft:lava" {
                self.faces.insert(*state, Face { color: LAVA, tint_index: -1, water: false });
                continue;
            }
            // the top face of the model, else what breaking it scatters (a flower's whole picture)
            let top = models
                .get(i)
                .and_then(Option::as_ref)
                .and_then(|m| m.sides[1].first().map(|f| (f.sprite, f.tint_index)).or(m.particle.map(|p| (p, -1))));
            match top {
                Some((sprite, tint)) => wanted.push((i, sprite, tint)),
                None => {
                    self.faces.insert(*state, Face { color: FALLBACK, tint_index: -1, water: false });
                }
            }
        }
        let sprites: Vec<SpriteRef> = wanted.iter().map(|w| w.1).collect();
        let pixels = if sprites.is_empty() { Ok(Vec::new()) } else { host.sprite_pixels(&sprites) };
        let pixels = pixels.unwrap_or_default();
        for (k, (i, _, tint)) in wanted.iter().enumerate() {
            let c = pixels.get(k).and_then(|p| p.as_deref()).and_then(color::average_texture).unwrap_or(FALLBACK);
            self.faces.insert(missing[*i], Face { color: c, tint_index: *tint, water: false });
        }
    }
}

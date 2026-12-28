//! What a block looks like on the map and how the map treats it. Its colour is the mean of its top texture (the
//! player's own resource pack included; a model with no top, such as a flower, gives its whole picture), later
//! multiplied by the tint the game gives it where it stands (grass, leaves, water). Some blocks are looked through:
//! those with no map colour of their own (air, glass, torches) and grass too thin to matter; water lies over what is
//! under it. Blocks are read once per state and kept until the resources reload.

use std::collections::HashMap;

use meridian_core::color::{self, Rgba};
use mod_api::{BlockState, ClientHost, HostBlockStates, SpriteRef};

/// What a block with no texture to read shows.
const FALLBACK: Rgba = color::pack(0x8f, 0x8f, 0x8f, 255);
/// Water and lava when their textures can't be read; water's alpha is how much of the floor it hides.
const WATER: Rgba = color::pack(0xb0, 0xb0, 0xb0, 0xb4);
const LAVA: Rgba = color::pack(0xd4, 0x5a, 0x12, 255);

/// Blocks the map looks through although they have a map colour: grass too thin to hide the ground it grows on.
const SEE_THROUGH: [&str; 7] = [
    "minecraft:short_grass",
    "minecraft:tall_grass",
    "minecraft:fern",
    "minecraft:large_fern",
    "minecraft:short_dry_grass",
    "minecraft:tall_dry_grass",
    "minecraft:bush",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Seen from above: grass, stone, leaves, a flower, snow.
    Solid,
    /// Looked through to what is under it.
    Hidden,
    /// Water: lies over the floor.
    Water,
}

#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// The texture's mean colour, its mean opacity in alpha.
    pub color: Rgba,
    /// The model's tint index for that texture, -1 for none.
    pub tint: i32,
    pub kind: Kind,
    /// It stands in water (kelp, seagrass, anything waterlogged): the column is a sea.
    pub wet: bool,
    /// It gives light (lava, glowstone): drawn at its own colour, unlit.
    pub glow: bool,
    /// Lower than a block (carpets): the relief takes the ground under it.
    pub thin: bool,
    /// How much of its top it covers, 0 to 255: leaves fallen on grass show the grass between them. A flower, drawn
    /// from its whole picture, counts as covering all of its pixel.
    pub cover: u8,
}

#[derive(Default)]
pub struct Palette {
    looks: HashMap<BlockState, Look>,
    resources: u64,
    water: Option<Rgba>,
    lava: Option<Rgba>,
}

impl Palette {
    pub fn look(&self, state: BlockState) -> Option<Look> {
        self.looks.get(&state).copied()
    }

    /// Water's colour before its biome tints it, with its opacity in alpha.
    pub fn water(&self) -> Rgba {
        self.water.unwrap_or(WATER)
    }

    /// Reads every state in `states` that is not known yet, all in one call: the game decompresses its texture arrays
    /// for each call to `sprite_pixels`, so a tick asks once.
    pub fn resolve(&mut self, host: &dyn ClientHost, states: impl IntoIterator<Item = BlockState>) {
        let version = host.block_sprites_version();
        if version != self.resources {
            self.looks.clear();
            self.resources = version;
            self.water = None;
            self.lava = None;
        }
        let mut missing: Vec<BlockState> = states.into_iter().filter(|s| !self.looks.contains_key(s)).collect();
        missing.sort_by_key(|s| format!("{s:?}"));
        missing.dedup();
        let fluids = self.water.is_none();
        if missing.is_empty() && !fluids {
            return;
        }
        let models = host.block_sprites(&missing);
        let mut wanted: Vec<SpriteRef> = Vec::new();
        // per missing state: its look so far and which of `wanted` holds its texture
        let mut pending: Vec<(BlockState, Look, Option<usize>)> = Vec::new();
        for (i, &state) in missing.iter().enumerate() {
            let full = host.block_state_string(state).unwrap_or_default();
            let name = full.split('[').next().unwrap_or("");
            let wet = matches!(
                name,
                "minecraft:kelp"
                    | "minecraft:kelp_plant"
                    | "minecraft:seagrass"
                    | "minecraft:tall_seagrass"
                    | "minecraft:bubble_column"
            ) || full.contains("waterlogged=true");
            let glow = host.block_states().light_emission(state).unwrap_or(0) >= 10;
            let colourless = host.block_states().map_color(state) == Some(0);
            let kind = match name {
                "minecraft:water" | "minecraft:bubble_column" => Kind::Water,
                _ if colourless || SEE_THROUGH.contains(&name) => Kind::Hidden,
                _ => Kind::Solid,
            };
            let thin = name.ends_with("_carpet");
            let mut look = Look { color: FALLBACK, tint: -1, kind, wet, glow, thin, cover: 255 };
            if name == "minecraft:lava" {
                look.glow = true;
                pending.push((state, look, Some(usize::MAX)));
                continue;
            }
            if kind != Kind::Solid {
                pending.push((state, look, None));
                continue;
            }
            // the largest face on top, else the model's whole picture (a flower's), tinted as its first tint
            let model = models.get(i).and_then(Option::as_ref);
            let top = model.and_then(|m| {
                m.sides[1]
                    .iter()
                    .max_by(|a, b| {
                        let area = |r: [f32; 4]| (r[2] - r[0]).abs() * (r[3] - r[1]).abs();
                        area(a.rect).total_cmp(&area(b.rect))
                    })
                    .map(|f| (f.sprite, f.tint_index))
            });
            let source =
                top.map(|(s, t)| (s, t, true)).or_else(|| model.and_then(|m| m.particle).map(|p| (p, 0, false)));
            match source {
                Some((sprite, tint, face)) => {
                    look.tint = tint;
                    // a face's holes show what is under it; a flower's picture is all flower
                    look.cover = if face { 0 } else { 255 };
                    wanted.push(sprite);
                    pending.push((state, look, Some(wanted.len() - 1)));
                }
                None => pending.push((state, look, None)),
            }
        }
        // water's and lava's own textures: their blocks have no model to read them from
        let fluid_sprites = if fluids {
            host.texture_sprites(&["minecraft:block/water_still", "minecraft:block/lava_still"])
        } else {
            Vec::new()
        };
        let fluid_at = wanted.len();
        for s in fluid_sprites.iter() {
            wanted.push(s.unwrap_or(SpriteRef { array: u32::MAX, layer: u32::MAX, animated: false, cutout: false }));
        }
        let pixels = if wanted.is_empty() { Ok(Vec::new()) } else { host.sprite_pixels(&wanted) };
        let pixels = pixels.unwrap_or_default();
        let mean = |k: usize| pixels.get(k).and_then(|p| p.as_deref()).and_then(color::average_texture);
        if fluids {
            self.water = Some(mean(fluid_at).unwrap_or(WATER));
            self.lava = Some(mean(fluid_at + 1).map_or(LAVA, color::opaque));
        }
        for (state, mut look, at) in pending {
            match at {
                Some(usize::MAX) => look.color = self.lava.unwrap_or(LAVA),
                Some(k) => {
                    look.color = mean(k).map_or(FALLBACK, color::opaque);
                    if look.cover == 0 {
                        look.cover = pixels.get(k).and_then(|p| p.as_deref()).map_or(255, color::coverage);
                    }
                }
                None => {}
            }
            self.looks.insert(state, look);
        }
    }
}

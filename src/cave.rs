//! The map of a place with a roof, read from the blocks the client holds (`meridian_core::slice` says how a column
//! is read): the sections of a chunk give every block at once, so a whole chunk costs no more than a surface one.

use std::collections::HashMap;

use meridian_core::slice::{self, Cls, FALL, THROUGH_ROCK};
use meridian_core::{Column, MapStore};
use mod_api::{BlockState, ClientHost, LevelRef};

use crate::palette::{Kind, Palette};
use crate::scan::{self, Live, Raw, Tints};

/// The state a block name stands for in this game, asked once.
pub fn state_id(
    host: &dyn ClientHost,
    ids: &mut HashMap<String, Option<BlockState>>,
    name: &str,
) -> Option<BlockState> {
    if let Some(&s) = ids.get(name) {
        return s;
    }
    let s = host.block_state_id(name);
    ids.insert(name.to_owned(), s);
    s
}

/// One chunk's 256 columns for the band whose top is `top`, or `None` when the client does not hold the chunk.
pub fn read_slice(
    host: &dyn ClientHost,
    palette: &mut Palette,
    store: &mut MapStore,
    tints: &mut Tints,
    ids: &mut HashMap<String, Option<BlockState>>,
    level: LevelRef,
    (cx, cz): (i32, i32),
    top: i32,
) -> Option<Vec<Column>> {
    let sections = host.chunk(level, [cx, cz])?.sections(host)?;
    let states: Vec<Vec<Option<BlockState>>> = sections
        .iter()
        .map(|s| {
            s.block_palette
                .iter()
                .map(|n| state_id(host, ids, n).or_else(|| state_id(host, ids, n.split('[').next().unwrap_or(n))))
                .collect()
        })
        .collect();
    palette.resolve(host, states.iter().flatten().flatten().copied());
    let classes: Vec<Vec<Cls>> = sections
        .iter()
        .zip(&states)
        .map(|(sec, p)| {
            sec.block_palette
                .iter()
                .zip(p)
                .map(|(name, s)| match s.and_then(|s| palette.look(s)) {
                    // a block the game has no state for: air is air, anything else stops the walk
                    None if name.ends_with("air") => Cls::Air,
                    None => Cls::Rock,
                    Some(l) if l.kind == Kind::Water || l.wet => Cls::Water,
                    Some(l) if l.kind == Kind::Hidden => Cls::Air,
                    Some(_) => Cls::Rock,
                })
                .collect()
        })
        .collect();
    let lowest = sections.iter().map(|s| s.y).min()?;
    let section_at = |y: i32| -> Option<usize> {
        let want = y.div_euclid(16);
        sections.iter().position(|s| s.y == want)
    };
    // the palette index of the block at (x, y, z) of the chunk, with its section
    let index = |x: usize, y: i32, z: usize| -> Option<(usize, usize)> {
        let s = section_at(y)?;
        let i = ((y.rem_euclid(16) as usize) << 8) | (z << 4) | x;
        Some((s, *sections[s].blocks.get(i)? as usize))
    };
    let class = |x: usize, y: i32, z: usize| -> Cls {
        match index(x, y, z) {
            Some((s, p)) => classes[s].get(p).copied().unwrap_or(Cls::Rock),
            // under the lowest section is the world's floor; a missing section above it is empty
            None if y < lowest * 16 => Cls::Rock,
            None => Cls::Air,
        }
    };
    let state = |x: usize, y: i32, z: usize| -> Option<BlockState> {
        let (s, p) = index(x, y, z)?;
        *states[s].get(p)?
    };
    let water_state = host.block_state_id("minecraft:water");
    let mut out = Vec::with_capacity(256);
    for i in 0..256 {
        let (x, z) = (i % 16, i / 16);
        let Some(found) = slice::find(top, THROUGH_ROCK, FALL, |y| class(x, y, z)) else {
            out.push(Column::UNKNOWN);
            continue;
        };
        let (Some(top_state), Some(ground_state)) = (state(x, found.top, z), state(x, found.ground, z)) else {
            out.push(Column::UNKNOWN);
            continue;
        };
        let biome = sections
            .get(section_at(found.top)?)
            .and_then(|s| {
                let cell = (((found.top.rem_euclid(16) >> 2) as usize) << 4) | ((z >> 2) << 2) | (x >> 2);
                s.biome_palette.get(*s.biomes.get(cell)? as usize)
            })
            .map_or("", String::as_str);
        let raw = Raw {
            top: (found.top + 1, top_state),
            ground: (found.ground + 1, ground_state),
            floor: found.floor.and_then(|f| Some((f + 1, state(x, f, z)?))),
            on_floor: found.floor.and_then(|f| state(x, f + 1, z)),
            biome: store.biome(biome),
        };
        let pos = (cx * 16 + x as i32, cz * 16 + z as i32);
        let mut src = Live { host, level, tints, x: pos.0, z: pos.1, pure: false };
        out.push(scan::column(palette, &raw, pos, water_state, &mut src));
    }
    Some(out)
}

/// Whether a roof (`slice::is_roof`) lies anywhere over the block `pos`, read from the sections of its chunk; `None`
/// when the client does not hold them.
pub fn roofed(host: &dyn ClientHost, level: LevelRef, pos: [i32; 3]) -> Option<bool> {
    let sections = host.chunk(level, [pos[0].div_euclid(16), pos[2].div_euclid(16)])?.sections(host)?;
    let (x, z) = (pos[0].rem_euclid(16) as usize, pos[2].rem_euclid(16) as usize);
    for sec in sections.iter().filter(|s| s.y * 16 + 15 > pos[1]) {
        if sec.blocks.len() < 4096 {
            continue;
        }
        let roof: Vec<bool> = sec.block_palette.iter().map(|n| slice::is_roof(n)).collect();
        let first = (pos[1] + 1 - sec.y * 16).max(0) as usize;
        for y in first..16 {
            let block = sec.blocks[(y << 8) | (z << 4) | x] as usize;
            if roof.get(block).copied().unwrap_or(false) {
                return Some(true);
            }
        }
    }
    Some(false)
}

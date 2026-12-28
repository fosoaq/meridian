//! A world's saved chunks, as its region files (`r.X.Z.mca`) hold them, and what the map reads from one: the blocks
//! of each section, the height maps and the biomes. A single player's map reads its own world from these, so
//! everything ever explored shows, not only the chunks the game keeps loaded around the player.

use crate::inflate::zlib;
use crate::nbt::{self, Tag};

/// Chunks along a region's side.
pub const REGION: usize = 32;
/// A chunk bigger than this uncompressed is damaged (a real one is some hundreds of kilobytes at most).
const MAX_CHUNK: usize = 16 << 20;

/// The heights a saved chunk keeps (`Heightmap.Types`), as [`SavedChunk::height`] takes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Height {
    WorldSurface,
    MotionBlocking,
    OceanFloor,
}

const HEIGHT_KEYS: [&str; 3] = ["WORLD_SURFACE", "MOTION_BLOCKING", "OCEAN_FLOOR"];

/// The compressed record of chunk `(x, z)` (0 to 31) in region file `data`: its compression and bytes. None for a
/// chunk not saved, or one kept in a file of its own (too big for the region).
pub fn record(data: &[u8], x: usize, z: usize) -> Option<(u8, &[u8])> {
    let i = (x + z * REGION) * 4;
    let loc = data.get(i..i + 4)?;
    let offset = u32::from_be_bytes([0, loc[0], loc[1], loc[2]]) as usize * 4096;
    let sectors = loc[3] as usize;
    if offset < 8192 || sectors == 0 {
        return None;
    }
    let head = data.get(offset..offset + 5)?;
    let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if len == 0 || len > sectors * 4096 || head[4] & 0x80 != 0 {
        return None;
    }
    Some((head[4], data.get(offset + 5..offset + 4 + len)?))
}

/// A record's tree: zlib (the game's default) or uncompressed. None for other compressions and damaged data.
pub fn chunk_tree(kind: u8, body: &[u8]) -> Option<Tag> {
    let raw = match kind {
        2 => zlib(body, MAX_CHUNK).ok()?,
        3 => body.to_vec(),
        _ => return None,
    };
    nbt::read(&raw)
}

/// Values packed into longs, each in `bits` bits, none spanning two longs (the game's layout since 1.16).
fn unpack(data: &[i64], bits: u32, index: usize) -> Option<u32> {
    if bits == 0 {
        return Some(0);
    }
    let per = (64 / bits) as usize;
    let word = *data.get(index / per)? as u64;
    Some(((word >> ((index % per) as u32 * bits)) & ((1u64 << bits) - 1)) as u32)
}

fn bits_for(len: usize) -> u32 {
    usize::BITS - len.saturating_sub(1).leading_zeros()
}

/// A palette entry as the game names a state: `minecraft:oak_leaves[distance=1,persistent=false,...]`, its
/// properties in name order. A state at its defaults may be saved as its name alone (wrapped in a compound under an
/// empty key, when the list also holds compounds), the others as `{id, properties}` (older worlds: `{Name,
/// Properties}`).
fn state_name(entry: &Tag) -> Option<String> {
    if let Some(s) = entry.as_str().or_else(|| entry.get("").and_then(Tag::as_str)) {
        return Some(s.to_owned());
    }
    // `Name` and `Properties` before 26.1, `id` and `properties` after
    let mut name = entry.get("Name").or_else(|| entry.get("id"))?.as_str()?.to_owned();
    if let Some(props) = entry.get("Properties").or_else(|| entry.get("properties")) {
        let mut p: Vec<(&str, &str)> =
            props.entries().iter().filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))).collect();
        if !p.is_empty() {
            p.sort();
            let body: Vec<String> = p.iter().map(|(k, v)| format!("{k}={v}")).collect();
            name = format!("{name}[{}]", body.join(","));
        }
    }
    Some(name)
}

struct Section {
    blocks: Vec<String>,
    block_data: Vec<i64>,
    block_bits: u32,
    biomes: Vec<String>,
    biome_data: Vec<i64>,
    biome_bits: u32,
}

/// What the map reads of one saved chunk.
pub struct SavedChunk {
    pub x: i32,
    pub z: i32,
    min_section: i32,
    sections: Vec<Option<Section>>,
    heights: [Option<Vec<i32>>; 3],
}

impl SavedChunk {
    /// A fully generated chunk's data; None for one still being generated or a tree that is not a chunk.
    pub fn from_tree(root: &Tag) -> Option<SavedChunk> {
        let status = root.get("Status").and_then(Tag::as_str)?;
        if status != "minecraft:full" && status != "full" {
            return None;
        }
        let x = root.get("xPos")?.as_int()? as i32;
        let z = root.get("zPos")?.as_int()? as i32;
        let min_section = root.get("yPos").and_then(Tag::as_int).unwrap_or(-4) as i32;
        let mut sections: Vec<Option<Section>> = Vec::new();
        for s in root.get("sections").and_then(Tag::as_list).unwrap_or(&[]) {
            let Some(y) = s.get("Y").and_then(Tag::as_int) else { continue };
            let i = (y as i32 - min_section) as usize;
            if i >= 64 {
                continue;
            }
            let states = s.get("block_states");
            let blocks: Vec<String> = states
                .and_then(|b| b.get("palette"))
                .and_then(Tag::as_list)
                .map(|p| p.iter().filter_map(state_name).collect())
                .unwrap_or_default();
            let biomes_tag = s.get("biomes");
            let biomes: Vec<String> = biomes_tag
                .and_then(|b| b.get("palette"))
                .and_then(Tag::as_list)
                .map(|p| p.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            let section = Section {
                block_bits: if blocks.len() > 1 { bits_for(blocks.len()).max(4) } else { 0 },
                block_data: states.and_then(|b| b.get("data")).and_then(Tag::as_longs).unwrap_or(&[]).to_vec(),
                blocks,
                biome_bits: bits_for(biomes.len()),
                biome_data: biomes_tag.and_then(|b| b.get("data")).and_then(Tag::as_longs).unwrap_or(&[]).to_vec(),
                biomes,
            };
            if sections.len() <= i {
                sections.resize_with(i + 1, || None);
            }
            sections[i] = Some(section);
        }
        let maps = root.get("Heightmaps");
        let heights = HEIGHT_KEYS.map(|k| {
            let data = maps?.get(k)?.as_longs()?;
            // the entry width follows from the array's length: 256 entries, none spanning two longs
            let bits = (1..=32u32).find(|&b| 256usize.div_ceil((64 / b) as usize) == data.len())?;
            (0..256).map(|i| unpack(data, bits, i).map(|v| v as i32 + min_section * 16)).collect::<Option<Vec<i32>>>()
        });
        Some(SavedChunk { x, z, min_section, sections, heights })
    }

    /// The first free Y above column `(x, z)` (0 to 15) by `map`.
    pub fn height(&self, map: Height, x: usize, z: usize) -> Option<i32> {
        self.heights[map as usize].as_ref().map(|h| h[z * 16 + x])
    }

    fn section(&self, y: i32) -> Option<&Section> {
        let i = (y.div_euclid(16) - self.min_section) as usize;
        self.sections.get(i)?.as_ref()
    }

    /// The state at `(x, y, z)` (x and z 0 to 15), as the game names it; air where no section is saved.
    pub fn block(&self, x: usize, y: i32, z: usize) -> &str {
        let Some(s) = self.section(y) else { return "minecraft:air" };
        let index = (y.rem_euclid(16) as usize) * 256 + z * 16 + x;
        let at = unpack(&s.block_data, s.block_bits, index).unwrap_or(0) as usize;
        s.blocks.get(at).map_or("minecraft:air", String::as_str)
    }

    /// The biome at `(x, y, z)`.
    pub fn biome(&self, x: usize, y: i32, z: usize) -> Option<&str> {
        let s = self.section(y)?;
        let index = ((y.rem_euclid(16) as usize) >> 2) * 16 + (z >> 2) * 4 + (x >> 2);
        let at = unpack(&s.biome_data, s.biome_bits, index).unwrap_or(0) as usize;
        s.biomes.get(at).map(String::as_str)
    }
}

/// Which region holds a chunk, and its place in it.
pub fn region_of(cx: i32, cz: i32) -> ((i32, i32), (usize, usize)) {
    let r = REGION as i32;
    ((cx.div_euclid(r), cz.div_euclid(r)), (cx.rem_euclid(r) as usize, cz.rem_euclid(r) as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nbt::tests::Writer;

    /// Packs values the game's way.
    fn pack(values: &[u32], bits: u32) -> Vec<i64> {
        let per = (64 / bits) as usize;
        let mut out = vec![0i64; values.len().div_ceil(per)];
        for (i, &v) in values.iter().enumerate() {
            out[i / per] |= (v as i64) << ((i % per) as u32 * bits);
        }
        out
    }

    fn chunk() -> Vec<u8> {
        let mut w = Writer::default();
        w.begin("");
        w.int("xPos", -2);
        w.int("zPos", 5);
        w.int("yPos", -4);
        w.string("Status", "minecraft:full");
        // section Y = 4 (blocks 64 to 79): stone below y 66, grass at 66, air above; a flower at (3, 67, 2)
        w.compounds("sections", 1, |w, _| {
            w.byte("Y", 4);
            w.begin("block_states");
            w.compounds("palette", 4, |w, i| match i {
                // the way 1.21.5 and later save a state with no properties among compounds
                0 => w.string("", "minecraft:air"),
                1 => w.string("Name", "minecraft:stone"),
                2 => {
                    w.string("id", "minecraft:grass_block");
                    w.begin("properties");
                    w.string("snowy", "false");
                    w.end();
                }
                _ => w.string("Name", "minecraft:dandelion"),
            });
            let ids: Vec<u32> = (0..4096)
                .map(|i| {
                    let (y, z, x) = (i / 256, (i / 16) % 16, i % 16);
                    match y {
                        0 | 1 => 1,
                        2 => 2,
                        3 if (x, z) == (3, 2) => 3,
                        _ => 0,
                    }
                })
                .collect();
            w.longs("data", &pack(&ids, 4));
            w.end();
            w.begin("biomes");
            w.strings("palette", &["minecraft:plains"]);
            w.end();
        });
        w.begin("Heightmaps");
        // the stored value is the height above the bottom of the world (y -64)
        let ws: Vec<u32> = (0..256).map(|i| if i == 2 * 16 + 3 { 68 + 64 } else { 67 + 64 }).collect();
        w.longs("WORLD_SURFACE", &pack(&ws, 9));
        w.longs("MOTION_BLOCKING", &pack(&[67 + 64; 256], 9));
        w.end();
        w.end();
        w.0
    }

    #[test]
    fn reads_blocks_heights_and_biomes_of_a_saved_chunk() {
        let tree = nbt::read(&chunk()).unwrap();
        let c = SavedChunk::from_tree(&tree).unwrap();
        assert_eq!((c.x, c.z), (-2, 5));
        assert_eq!(c.height(Height::WorldSurface, 3, 2), Some(68));
        assert_eq!(c.height(Height::WorldSurface, 0, 0), Some(67));
        assert_eq!(c.height(Height::MotionBlocking, 3, 2), Some(67));
        assert_eq!(c.height(Height::OceanFloor, 0, 0), None);
        assert_eq!(c.block(3, 67, 2), "minecraft:dandelion");
        assert_eq!(c.block(0, 66, 0), "minecraft:grass_block[snowy=false]");
        assert_eq!(c.block(0, 64, 0), "minecraft:stone");
        assert_eq!(c.block(0, 200, 0), "minecraft:air", "no section saved there");
        assert_eq!(c.biome(9, 66, 9), Some("minecraft:plains"));
    }

    #[test]
    fn a_chunk_still_being_generated_is_skipped() {
        let mut w = Writer::default();
        w.begin("");
        w.int("xPos", 0);
        w.int("zPos", 0);
        w.string("Status", "minecraft:features");
        w.end();
        assert!(SavedChunk::from_tree(&nbt::read(&w.0).unwrap()).is_none());
    }

    #[test]
    fn finds_records_in_a_region_file() {
        // a region with one uncompressed chunk record in sector 2, for chunk (1, 0)
        let body = chunk();
        let mut region = vec![0u8; 8192];
        region[4..8].copy_from_slice(&[0, 0, 2, 1 + (body.len() / 4096) as u8]);
        region.extend(((body.len() + 1) as u32).to_be_bytes());
        region.push(3);
        region.extend(&body);
        region.resize(region.len().div_ceil(4096) * 4096, 0);
        assert!(record(&region, 0, 0).is_none());
        let (kind, data) = record(&region, 1, 0).unwrap();
        let tree = chunk_tree(kind, data).unwrap();
        assert_eq!(SavedChunk::from_tree(&tree).unwrap().x, -2);
    }

    #[test]
    fn regions_split_on_both_sides_of_zero() {
        assert_eq!(region_of(-1, 32), ((-1, 1), (31, 0)));
        assert_eq!(region_of(33, -33), ((1, -2), (1, 31)));
    }
}

#[cfg(test)]
mod real {
    use super::*;

    /// Reads every chunk of a real world's region folder: `MERIDIAN_REGIONS=<folder> cargo test -- --ignored`.
    #[test]
    #[ignore = "needs a world: MERIDIAN_REGIONS=<world>/dimensions/minecraft/overworld/region"]
    fn reads_a_real_world() {
        let dir = std::env::var("MERIDIAN_REGIONS").expect("MERIDIAN_REGIONS");
        let (mut full, mut other, mut flowers) = (0, 0, 0);
        let t = std::time::Instant::now();
        for entry in std::fs::read_dir(dir).unwrap() {
            let data = std::fs::read(entry.unwrap().path()).unwrap();
            for z in 0..REGION {
                for x in 0..REGION {
                    let Some((kind, body)) = record(&data, x, z) else { continue };
                    let tree = chunk_tree(kind, body).expect("a readable record");
                    match SavedChunk::from_tree(&tree) {
                        Some(c) => {
                            full += 1;
                            let h = c.height(Height::WorldSurface, 8, 8).expect("a world surface height");
                            if c.block(8, h - 1, 8).contains("dandelion") {
                                flowers += 1;
                            }
                            if c.block(8, h - 1, 8) == "minecraft:air" {
                                let col: Vec<String> =
                                    (h - 4..h + 3).map(|y| format!("{y}:{}", c.block(8, y, 8))).collect();
                                panic!("chunk {} {} surface {h} air: {col:?}", c.x, c.z);
                            }
                        }
                        None => other += 1,
                    }
                }
            }
        }
        println!("{full} full chunks, {other} others, {flowers} dandelions in {:?}", t.elapsed());
        assert!(full > 0);
    }
}

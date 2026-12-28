//! What the map keeps on disk: one file per region of 32 x 32 chunks, holding each chunk's columns. A file has its own
//! table of biome names (the store's biome numbers belong to one session only), and columns are run-length coded,
//! since a sea or a plain repeats the same column for a long way.
//!
//! Layout, little endian: the magic `MRDN` and a version byte; the biome count (u16) and each name (u8 length, UTF-8);
//! the chunk count (u16) and each chunk: x and z (i32 each), then runs until 256 columns are covered, each a count
//! minus one (u8) and a column of 16 bytes (height i16, colour u32, water u32, depth u8, glow u8, top i16, biome u16).

use crate::store::{CHUNK, Column};
use std::collections::BTreeMap;

/// A region's side in chunks.
pub const REGION: i32 = 32;
const MAGIC: &[u8; 4] = b"MRDN";
const VERSION: u8 = 1;
const AREA: usize = (CHUNK * CHUNK) as usize;
const COLUMN_BYTES: usize = 16;

/// The region a chunk is in, and the file's name for it.
pub fn region_of(cx: i32, cz: i32) -> (i32, i32) {
    (cx.div_euclid(REGION), cz.div_euclid(REGION))
}

pub fn file_name(rx: i32, rz: i32) -> String {
    format!("r.{rx}.{rz}.mrd")
}

/// A region as it is kept: biome names and, for each chunk (by chunk position), its columns with biomes numbered by
/// this region's table.
#[derive(Default, Debug, PartialEq)]
pub struct Region {
    pub biomes: Vec<String>,
    pub chunks: BTreeMap<(i32, i32), Vec<Column>>,
}

impl Region {
    fn biome(&mut self, name: &str) -> u16 {
        if let Some(i) = self.biomes.iter().position(|b| b == name) {
            return i as u16;
        }
        self.biomes.push(name.to_owned());
        (self.biomes.len() - 1).min(u16::MAX as usize) as u16
    }

    /// Puts a chunk in the region. `name` gives the name of a biome number of the columns as they come.
    pub fn put<'a>(&mut self, cx: i32, cz: i32, cols: &[Column], name: impl Fn(u16) -> &'a str) {
        let cols = cols
            .iter()
            .map(|c| Column { biome: if c.biome == 0 { 0 } else { self.biome(name(c.biome)) + 1 }, ..*c })
            .collect();
        self.chunks.insert((cx, cz), cols);
    }

    /// The name of a biome number of this region's columns (0 is "unknown", the rest count from 1).
    pub fn biome_name(&self, number: u16) -> &str {
        number.checked_sub(1).and_then(|i| self.biomes.get(i as usize)).map_or("", String::as_str)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.chunks.len() * 400);
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        out.extend_from_slice(&(self.biomes.len() as u16).to_le_bytes());
        for name in &self.biomes {
            let b = name.as_bytes();
            out.push(b.len().min(255) as u8);
            out.extend_from_slice(&b[..b.len().min(255)]);
        }
        out.extend_from_slice(&(self.chunks.len() as u16).to_le_bytes());
        for (&(cx, cz), cols) in &self.chunks {
            out.extend_from_slice(&cx.to_le_bytes());
            out.extend_from_slice(&cz.to_le_bytes());
            let mut i = 0;
            while i < AREA {
                let mut run = 1;
                while i + run < AREA && run < 256 && cols[i + run] == cols[i] {
                    run += 1;
                }
                out.push((run - 1) as u8);
                let c = &cols[i];
                out.extend_from_slice(&c.height.to_le_bytes());
                out.extend_from_slice(&c.color.to_le_bytes());
                out.extend_from_slice(&c.water.to_le_bytes());
                out.push(c.depth);
                out.push(u8::from(c.glow));
                out.extend_from_slice(&c.top.to_le_bytes());
                out.extend_from_slice(&c.biome.to_le_bytes());
                i += run;
            }
        }
        out
    }

    /// Reads a region; `None` for anything that is not a complete file of this version.
    pub fn decode(bytes: &[u8]) -> Option<Region> {
        let mut r = Reader(bytes);
        if r.take(4)? != MAGIC || r.take(1)?[0] != VERSION {
            return None;
        }
        let mut region = Region::default();
        for _ in 0..r.u16()? {
            let len = r.take(1)?[0] as usize;
            region.biomes.push(String::from_utf8(r.take(len)?.to_vec()).ok()?);
        }
        for _ in 0..r.u16()? {
            let (cx, cz) = (r.i32()?, r.i32()?);
            let mut cols = Vec::with_capacity(AREA);
            while cols.len() < AREA {
                let run = r.take(1)?[0] as usize + 1;
                let body = r.take(COLUMN_BYTES)?;
                let col = Column {
                    height: i16::from_le_bytes([body[0], body[1]]),
                    color: u32::from_le_bytes(body[2..6].try_into().ok()?),
                    water: u32::from_le_bytes(body[6..10].try_into().ok()?),
                    depth: body[10],
                    glow: body[11] != 0,
                    top: i16::from_le_bytes([body[12], body[13]]),
                    biome: u16::from_le_bytes([body[14], body[15]]),
                };
                if cols.len() + run > AREA || usize::from(col.biome) > region.biomes.len() {
                    return None;
                }
                cols.extend(std::iter::repeat_n(col, run));
            }
            region.chunks.insert((cx, cz), cols);
        }
        r.0.is_empty().then_some(region)
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::pack;

    fn column(n: i16) -> Column {
        Column {
            height: 60 + n,
            color: pack(10, 20, 30, 255),
            water: pack(0, 0, 200, 120),
            depth: 3,
            glow: n % 2 == 0,
            top: 61 + n,
            biome: 1,
        }
    }

    fn names(i: u16) -> &'static str {
        ["", "minecraft:plains", "minecraft:desert"][i as usize]
    }

    #[test]
    fn a_region_round_trips() {
        let mut region = Region::default();
        let flat = vec![column(0); AREA];
        let mixed: Vec<Column> =
            (0..AREA).map(|i| Column { biome: 1 + (i % 2) as u16, ..column((i % 5) as i16) }).collect();
        region.put(-3, 40, &flat, names);
        region.put(7, -1, &mixed, names);
        let bytes = region.encode();
        let back = Region::decode(&bytes).expect("decodes");
        assert_eq!(back, region);
        assert_eq!(back.biome_name(back.chunks[&(7, -1)][1].biome), "minecraft:desert");
    }

    #[test]
    fn a_flat_chunk_is_small() {
        let mut region = Region::default();
        region.put(0, 0, &vec![column(0); AREA], names);
        assert!(region.encode().len() < 120);
    }

    #[test]
    fn unknown_columns_stay_unknown() {
        let mut region = Region::default();
        let mut cols = vec![Column::UNKNOWN; AREA];
        cols[5] = column(1);
        region.put(1, 1, &cols, names);
        let back = Region::decode(&region.encode()).unwrap();
        assert_eq!(back.chunks[&(1, 1)], cols);
        assert_eq!(back.biome_name(0), "");
    }

    #[test]
    fn damaged_files_are_refused() {
        let mut region = Region::default();
        region.put(0, 0, &vec![column(0); AREA], names);
        let bytes = region.encode();
        assert!(Region::decode(&bytes[..bytes.len() - 1]).is_none());
        assert!(Region::decode(b"nope").is_none());
        let mut wrong = bytes.clone();
        wrong[4] = 9;
        assert!(Region::decode(&wrong).is_none());
        let mut extra = bytes;
        extra.push(0);
        assert!(Region::decode(&extra).is_none());
    }

    #[test]
    fn regions_cut_at_negative_chunks() {
        assert_eq!(region_of(0, 31), (0, 0));
        assert_eq!(region_of(-1, 32), (-1, 1));
        assert_eq!(file_name(-1, 1), "r.-1.1.mrd");
    }
}

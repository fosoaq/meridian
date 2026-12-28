//! zlib and raw DEFLATE decompression (RFC 1950 and 1951), enough to read the chunks of a world's region files:
//! stored, fixed and dynamic Huffman blocks. Decoding is table-driven per code length, as the RFC's canonical codes
//! allow, so it needs no tables built from the data beyond the counts of each length.

#[derive(Debug, PartialEq, Eq)]
pub enum InflateError {
    /// The data ended before its last block did.
    Truncated,
    /// Not data this decoder reads: a bad header, block type, code or distance.
    Corrupt,
    /// The output would pass the limit the caller set.
    TooBig,
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
    bits: u32,
}

impl Bits<'_> {
    fn need(&mut self, n: u32) -> Result<(), InflateError> {
        while self.bits < n {
            let byte = *self.data.get(self.pos).ok_or(InflateError::Truncated)?;
            self.pos += 1;
            self.bit |= (byte as u32) << self.bits;
            self.bits += 8;
        }
        Ok(())
    }

    fn take(&mut self, n: u32) -> Result<u32, InflateError> {
        if n == 0 {
            return Ok(0);
        }
        self.need(n)?;
        let v = self.bit & ((1u32 << n) - 1);
        self.bit >>= n;
        self.bits -= n;
        Ok(v)
    }

    fn align(&mut self) {
        self.bit = 0;
        self.bits = 0;
    }
}

/// A canonical Huffman code: how many codes of each length, and the symbols in code order.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Huffman, InflateError> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        let mut offs = [0u16; 16];
        for l in 1..16 {
            offs[l] = offs[l - 1] + counts[l - 1];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offs[l as usize] as usize] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits) -> Result<u16, InflateError> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= bits.take(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return self.symbols.get((index + (code - first)) as usize).copied().ok_or(InflateError::Corrupt);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(InflateError::Corrupt)
    }
}

const LEN_BASE: [u16; 29] =
    [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] =
    [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

fn codes(bits: &mut Bits, out: &mut Vec<u8>, lit: &Huffman, dist: &Huffman, limit: usize) -> Result<(), InflateError> {
    loop {
        let sym = lit.decode(bits)?;
        match sym {
            0..=255 => {
                if out.len() >= limit {
                    return Err(InflateError::TooBig);
                }
                out.push(sym as u8);
            }
            256 => return Ok(()),
            _ => {
                let i = (sym - 257) as usize;
                if i >= 29 {
                    return Err(InflateError::Corrupt);
                }
                let len = LEN_BASE[i] as usize + bits.take(LEN_EXTRA[i] as u32)? as usize;
                let d = dist.decode(bits)? as usize;
                if d >= 30 {
                    return Err(InflateError::Corrupt);
                }
                let back = DIST_BASE[d] as usize + bits.take(DIST_EXTRA[d] as u32)? as usize;
                if back > out.len() {
                    return Err(InflateError::Corrupt);
                }
                if out.len() + len > limit {
                    return Err(InflateError::TooBig);
                }
                let start = out.len() - back;
                for k in 0..len {
                    let b = out[start + k];
                    out.push(b);
                }
            }
        }
    }
}

/// Raw DEFLATE data, at most `limit` bytes out.
pub fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, InflateError> {
    let mut bits = Bits { data, pos: 0, bit: 0, bits: 0 };
    let mut out = Vec::with_capacity(data.len() * 4);
    loop {
        let last = bits.take(1)?;
        match bits.take(2)? {
            0 => {
                bits.align();
                let p = bits.pos;
                let header = data.get(p..p + 4).ok_or(InflateError::Truncated)?;
                let len = u16::from_le_bytes([header[0], header[1]]) as usize;
                let nlen = u16::from_le_bytes([header[2], header[3]]) as usize;
                if len != !nlen & 0xffff {
                    return Err(InflateError::Corrupt);
                }
                let body = data.get(p + 4..p + 4 + len).ok_or(InflateError::Truncated)?;
                if out.len() + len > limit {
                    return Err(InflateError::TooBig);
                }
                out.extend_from_slice(body);
                bits.pos = p + 4 + len;
            }
            1 => {
                let mut lengths = [0u8; 288];
                lengths[..144].fill(8);
                lengths[144..256].fill(9);
                lengths[256..280].fill(7);
                lengths[280..].fill(8);
                let lit = Huffman::new(&lengths)?;
                let dist = Huffman::new(&[5u8; 30])?;
                codes(&mut bits, &mut out, &lit, &dist, limit)?;
            }
            2 => {
                let nlen = bits.take(5)? as usize + 257;
                let ndist = bits.take(5)? as usize + 1;
                let ncode = bits.take(4)? as usize + 4;
                if nlen > 286 || ndist > 30 {
                    return Err(InflateError::Corrupt);
                }
                const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                let mut cl = [0u8; 19];
                for &o in ORDER.iter().take(ncode) {
                    cl[o] = bits.take(3)? as u8;
                }
                let lencode = Huffman::new(&cl)?;
                let mut lengths = vec![0u8; nlen + ndist];
                let mut i = 0;
                while i < nlen + ndist {
                    let sym = lencode.decode(&mut bits)?;
                    let (value, repeat) = match sym {
                        0..=15 => (sym as u8, 1),
                        16 => {
                            let prev = *lengths.get(i.wrapping_sub(1)).ok_or(InflateError::Corrupt)?;
                            (prev, 3 + bits.take(2)? as usize)
                        }
                        17 => (0, 3 + bits.take(3)? as usize),
                        18 => (0, 11 + bits.take(7)? as usize),
                        _ => return Err(InflateError::Corrupt),
                    };
                    if i + repeat > lengths.len() {
                        return Err(InflateError::Corrupt);
                    }
                    lengths[i..i + repeat].fill(value);
                    i += repeat;
                }
                let lit = Huffman::new(&lengths[..nlen])?;
                let dist = Huffman::new(&lengths[nlen..])?;
                codes(&mut bits, &mut out, &lit, &dist, limit)?;
            }
            _ => return Err(InflateError::Corrupt),
        }
        if last == 1 {
            return Ok(out);
        }
    }
}

/// zlib data (a two-byte header around DEFLATE), at most `limit` bytes out. The checksum is not checked.
pub fn zlib(data: &[u8], limit: usize) -> Result<Vec<u8>, InflateError> {
    let [cmf, flg] = data.get(..2).ok_or(InflateError::Truncated)?.try_into().map_err(|_| InflateError::Truncated)?;
    if cmf & 0x0f != 8 || !((cmf as u16) << 8 | flg as u16).is_multiple_of(31) || flg & 0x20 != 0 {
        return Err(InflateError::Corrupt);
    }
    inflate(&data[2..], limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    // made with Python's zlib.compress at level 9: a short text (one fixed-Huffman block with matches) and a longer
    // one of random map words (a dynamic-Huffman block)
    const FIXED: [u8; 22] = [
        0x78, 0xda, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x27, 0x75, 0x14, 0x72, 0x13, 0x0b, 0x14, 0x01,
        0xa1, 0xa9, 0x0a, 0x5c,
    ];

    #[test]
    fn reads_fixed_huffman_with_back_references() {
        let out = zlib(&FIXED, 1 << 20).unwrap();
        assert_eq!(out, b"hello hello hello hello, map!");
    }

    #[test]
    fn reads_dynamic_huffman() {
        let out = zlib(include_bytes!("testdata/words.zlib"), 1 << 20).unwrap();
        assert_eq!(out, include_bytes!("testdata/words.txt"));
    }

    #[test]
    fn reads_stored_blocks() {
        // a stored block: header bits (last, type 0), aligned, len, !len, bytes
        let data = [0x01, 0x03, 0x00, 0xfc, 0xff, b'a', b'b', b'c'];
        assert_eq!(inflate(&data, 100).unwrap(), b"abc");
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        assert_eq!(zlib(&[0x78], 10), Err(InflateError::Truncated));
        assert_eq!(zlib(&[0x00, 0x00, 0x00], 10), Err(InflateError::Corrupt));
        assert_eq!(zlib(&FIXED, 5), Err(InflateError::TooBig));
    }
}

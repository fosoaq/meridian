//! A reader of NBT, the game's binary tree format, as its saved chunks hold it (big-endian, a named compound at the
//! root). Only reading; the depth and the sizes are bounded, so damaged data is refused rather than trusted.

#[derive(Clone, Debug, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bytes(Vec<i8>),
    String(String),
    List(Vec<Tag>),
    Compound(Vec<(String, Tag)>),
    Ints(Vec<i32>),
    Longs(Vec<i64>),
}

impl Tag {
    /// A compound's entry by name.
    pub fn get(&self, name: &str) -> Option<&Tag> {
        match self {
            Tag::Compound(entries) => entries.iter().find(|(k, _)| k == name).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        if let Tag::String(s) = self { Some(s) } else { None }
    }

    pub fn as_list(&self) -> Option<&[Tag]> {
        if let Tag::List(l) = self { Some(l) } else { None }
    }

    pub fn as_longs(&self) -> Option<&[i64]> {
        if let Tag::Longs(l) = self { Some(l) } else { None }
    }

    /// A whole number of any width.
    pub fn as_int(&self) -> Option<i64> {
        match *self {
            Tag::Byte(v) => Some(v as i64),
            Tag::Short(v) => Some(v as i64),
            Tag::Int(v) => Some(v as i64),
            Tag::Long(v) => Some(v),
            _ => None,
        }
    }

    pub fn entries(&self) -> &[(String, Tag)] {
        if let Tag::Compound(e) = self { e } else { &[] }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    /// Tags still allowed in this tree: an element costs little to write and more to hold, so damaged data could
    /// otherwise grow a small input into a huge tree.
    budget: usize,
}

const MAX_DEPTH: usize = 64;
/// More elements than this in one array or list is not a chunk.
const MAX_LEN: usize = 1 << 22;
/// More tags than this in one tree is not a chunk (a real one holds some thousands).
const MAX_TAGS: usize = 1 << 18;

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.data.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(s)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }

    fn be<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.bytes(N)?.try_into().ok()
    }

    fn len(&mut self) -> Option<usize> {
        let n = i32::from_be_bytes(self.be()?);
        (0..=MAX_LEN as i32).contains(&n).then_some(n as usize)
    }

    fn string(&mut self) -> Option<String> {
        let n = u16::from_be_bytes(self.be()?) as usize;
        // modified UTF-8 differs from UTF-8 only in characters no block or biome name has
        Some(String::from_utf8_lossy(self.bytes(n)?).into_owned())
    }

    fn payload(&mut self, kind: u8, depth: usize) -> Option<Tag> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.budget = self.budget.checked_sub(1)?;
        Some(match kind {
            1 => Tag::Byte(self.u8()? as i8),
            2 => Tag::Short(i16::from_be_bytes(self.be()?)),
            3 => Tag::Int(i32::from_be_bytes(self.be()?)),
            4 => Tag::Long(i64::from_be_bytes(self.be()?)),
            5 => Tag::Float(f32::from_be_bytes(self.be()?)),
            6 => Tag::Double(f64::from_be_bytes(self.be()?)),
            7 => {
                let n = self.len()?;
                Tag::Bytes(self.bytes(n)?.iter().map(|&b| b as i8).collect())
            }
            8 => Tag::String(self.string()?),
            9 => {
                let item = self.u8()?;
                let n = self.len()?;
                let mut items = Vec::with_capacity(n.min(1024));
                for _ in 0..n {
                    items.push(self.payload(item, depth + 1)?);
                }
                Tag::List(items)
            }
            10 => {
                let mut entries = Vec::new();
                loop {
                    let k = self.u8()?;
                    if k == 0 {
                        break;
                    }
                    let name = self.string()?;
                    entries.push((name, self.payload(k, depth + 1)?));
                }
                Tag::Compound(entries)
            }
            11 => {
                let n = self.len()?;
                let raw = self.bytes(n.checked_mul(4)?)?;
                Tag::Ints(raw.as_chunks::<4>().0.iter().map(|c| i32::from_be_bytes(*c)).collect())
            }
            12 => {
                let n = self.len()?;
                let raw = self.bytes(n.checked_mul(8)?)?;
                Tag::Longs(raw.as_chunks::<8>().0.iter().map(|c| i64::from_be_bytes(*c)).collect())
            }
            _ => return None,
        })
    }
}

/// The root of a saved tree: a named compound (its name is dropped).
pub fn read(data: &[u8]) -> Option<Tag> {
    let mut r = Reader { data, pos: 0, budget: MAX_TAGS };
    let kind = r.u8()?;
    if kind != 10 {
        return None;
    }
    r.string()?;
    r.payload(10, 0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tiny writer, to make test data the way the game saves it.
    #[derive(Default)]
    pub struct Writer(pub Vec<u8>);

    impl Writer {
        fn name(&mut self, kind: u8, name: &str) {
            self.0.push(kind);
            self.0.extend((name.len() as u16).to_be_bytes());
            self.0.extend(name.as_bytes());
        }
        pub fn begin(&mut self, name: &str) {
            self.name(10, name);
        }
        pub fn end(&mut self) {
            self.0.push(0);
        }
        pub fn int(&mut self, name: &str, v: i32) {
            self.name(3, name);
            self.0.extend(v.to_be_bytes());
        }
        pub fn byte(&mut self, name: &str, v: i8) {
            self.name(1, name);
            self.0.push(v as u8);
        }
        pub fn string(&mut self, name: &str, v: &str) {
            self.name(8, name);
            self.0.extend((v.len() as u16).to_be_bytes());
            self.0.extend(v.as_bytes());
        }
        pub fn longs(&mut self, name: &str, v: &[i64]) {
            self.name(12, name);
            self.0.extend((v.len() as i32).to_be_bytes());
            for x in v {
                self.0.extend(x.to_be_bytes());
            }
        }
        /// A list of compounds: `item` writes each one's entries.
        pub fn compounds(&mut self, name: &str, n: usize, mut item: impl FnMut(&mut Self, usize)) {
            self.name(9, name);
            self.0.push(10);
            self.0.extend((n as i32).to_be_bytes());
            for i in 0..n {
                item(self, i);
                self.0.push(0);
            }
        }
        pub fn strings(&mut self, name: &str, v: &[&str]) {
            self.name(9, name);
            self.0.push(8);
            self.0.extend((v.len() as i32).to_be_bytes());
            for s in v {
                self.0.extend((s.len() as u16).to_be_bytes());
                self.0.extend(s.as_bytes());
            }
        }
    }

    #[test]
    fn reads_what_the_writer_wrote() {
        let mut w = Writer::default();
        w.begin("");
        w.int("xPos", -3);
        w.string("Status", "minecraft:full");
        w.longs("data", &[1, -2]);
        w.compounds("sections", 2, |w, i| w.byte("Y", i as i8 - 4));
        w.end();
        let t = read(&w.0).unwrap();
        assert_eq!(t.get("xPos").and_then(Tag::as_int), Some(-3));
        assert_eq!(t.get("Status").and_then(Tag::as_str), Some("minecraft:full"));
        assert_eq!(t.get("data").and_then(Tag::as_longs), Some(&[1i64, -2][..]));
        let s = t.get("sections").and_then(Tag::as_list).unwrap();
        assert_eq!(s[1].get("Y").and_then(Tag::as_int), Some(-3));
    }

    #[test]
    fn refuses_cut_or_strange_data() {
        assert!(read(&[]).is_none());
        assert!(read(&[3, 0, 0, 0, 0, 0, 1]).is_none(), "a root that is not a compound");
        assert!(read(&[10, 0, 0, 3, 0, 1, b'x', 0]).is_none(), "cut in the middle of an int");
        // a list claiming more elements than any chunk has
        assert!(read(&[10, 0, 0, 9, 0, 1, b'l', 1, 0x7f, 0xff, 0xff, 0xff, 0]).is_none());
        // a long list of empty compounds: one byte each to write, far more to hold
        let mut many = vec![10, 0, 0, 9, 0, 1, b'l', 10];
        many.extend(((MAX_TAGS + 10) as i32).to_be_bytes());
        many.extend(std::iter::repeat_n(0u8, MAX_TAGS + 10));
        many.push(0);
        assert!(read(&many).is_none());
    }
}

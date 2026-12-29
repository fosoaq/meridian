//! A server's map kept on disk, so it is there the next time the player joins: `meridian/maps/<server>/<dimension>/`
//! in the game's folder, one file per region of 32 x 32 chunks (`meridian_core::persist`). One thread reads and
//! writes the files; the game's tick only hands it work and takes decoded chunks, a few at a time. A single
//! player's world is not kept here: its save is read instead (`save.rs`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use meridian_core::persist::{self, Region};
use meridian_core::{CHUNK, Column, MapStore};

/// How often what changed is written.
const FLUSH_EVERY: Duration = Duration::from_secs(30);

enum Job {
    Read { dim: String, rx: i32, rz: i32 },
    Write { dim: String, chunks: Vec<(i32, i32, Vec<Column>)>, biomes: Vec<String> },
}

struct Loaded {
    dim: String,
    region: Region,
}

/// A region read from disk whose chunks are being put in the map.
struct Arriving {
    dim: String,
    region: Region,
    /// Its chunks, nearest to the player first, not yet in the map.
    order: VecDeque<(i32, i32)>,
}

pub struct Disk {
    jobs: Sender<Job>,
    loaded: Receiver<Loaded>,
    arriving: VecDeque<Arriving>,
    asked: HashSet<(String, i32, i32)>,
    last_flush: Instant,
}

/// A name safe as a folder's: letters, digits, `.`, `-` and `_`, the rest an underscore.
pub(crate) fn folder(name: &str) -> String {
    let s: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    s.trim_start_matches('.').to_owned()
}

impl Disk {
    /// The disk store of the world `key` names (`server:<address>`), none for a single player's world.
    pub fn open(key: &str) -> Option<Disk> {
        let server = folder(key.strip_prefix("server:")?);
        if server.is_empty() {
            return None;
        }
        let root = std::env::current_dir().ok()?.join("meridian").join("maps").join(server);
        let (jobs, rx) = channel();
        let (tx, loaded) = channel();
        std::thread::Builder::new().name("meridian-disk".into()).spawn(move || work(root, rx, tx)).ok()?;
        Some(Disk { jobs, loaded, arriving: VecDeque::new(), asked: HashSet::new(), last_flush: Instant::now() })
    }

    /// Asks for the regions within `radius` chunks of chunk `(cx, cz)` that were not asked for yet.
    pub fn want(&mut self, dim: &str, cx: i32, cz: i32, radius: i32) {
        let ((x0, z0), (x1, z1)) =
            (persist::region_of(cx - radius, cz - radius), persist::region_of(cx + radius, cz + radius));
        for rz in z0..=z1 {
            for rx in x0..=x1 {
                if self.asked.insert((dim.to_owned(), rx, rz)) {
                    let _ = self.jobs.send(Job::Read { dim: dim.to_owned(), rx, rz });
                }
            }
        }
    }

    /// Puts up to `limit` chunks read from disk in the maps, those near chunk `centre` first. Returns how many.
    pub fn pump(&mut self, stores: &mut HashMap<String, MapStore>, centre: (i32, i32), limit: usize) -> usize {
        while let Ok(l) = self.loaded.try_recv() {
            let mut order: Vec<(i32, i32)> = l.region.chunks.keys().copied().collect();
            order.sort_by_key(|&(x, z)| i64::from(x - centre.0).pow(2) + i64::from(z - centre.1).pow(2));
            self.arriving.push_back(Arriving { dim: l.dim, region: l.region, order: order.into() });
        }
        let mut done = 0;
        while done < limit {
            let Some(front) = self.arriving.front_mut() else { break };
            let Some((cx, cz)) = front.order.pop_front() else {
                self.arriving.pop_front();
                continue;
            };
            let store = stores.entry(front.dim.clone()).or_default();
            if store.chunk(cx, cz).is_some() {
                continue;
            }
            let region = &front.region;
            let cols: Vec<Column> = region.chunks[&(cx, cz)]
                .iter()
                .map(|c| Column { biome: if c.biome == 0 { 0 } else { store.biome(region.biome_name(c.biome)) }, ..*c })
                .collect();
            store.load_chunk(cx, cz, &cols);
            done += 1;
        }
        done
    }

    /// Hands the thread what changed since the last time: now when `force`, else every [`FLUSH_EVERY`].
    pub fn flush(&mut self, stores: &mut HashMap<String, MapStore>, force: bool) {
        if !force && self.last_flush.elapsed() < FLUSH_EVERY {
            return;
        }
        self.last_flush = Instant::now();
        for (dim, store) in stores.iter_mut() {
            let chunks: Vec<_> = store
                .take_dirty()
                .into_iter()
                .filter_map(|(cx, cz)| Some((cx, cz, store.columns(cx, cz)?.to_vec())))
                .collect();
            if !chunks.is_empty() {
                let _ = self.jobs.send(Job::Write { dim: dim.clone(), chunks, biomes: store.biome_names().to_vec() });
            }
        }
    }
}

/// What a world not kept on disk does with what changed: forgets it, so it does not pile up.
pub fn forget_changes(stores: &mut HashMap<String, MapStore>) {
    for store in stores.values_mut() {
        store.take_dirty();
    }
}

fn region_path(root: &Path, dim: &str, rx: i32, rz: i32) -> PathBuf {
    root.join(folder(dim)).join(persist::file_name(rx, rz))
}

fn work(root: PathBuf, jobs: Receiver<Job>, loaded: Sender<Loaded>) {
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Read { dim, rx, rz } => {
                let region = std::fs::read(region_path(&root, &dim, rx, rz)).ok().and_then(|b| Region::decode(&b));
                if let Some(region) = region
                    && loaded.send(Loaded { dim, region }).is_err()
                {
                    return;
                }
            }
            Job::Write { dim, chunks, biomes } => {
                let mut by_region: HashMap<(i32, i32), Vec<(i32, i32, Vec<Column>)>> = HashMap::new();
                for c in chunks {
                    by_region.entry(persist::region_of(c.0, c.1)).or_default().push(c);
                }
                for ((rx, rz), chunks) in by_region {
                    let path = region_path(&root, &dim, rx, rz);
                    let mut region = std::fs::read(&path).ok().and_then(|b| Region::decode(&b)).unwrap_or_default();
                    for (cx, cz, cols) in chunks {
                        region.put(cx, cz, &cols, |i| biomes.get(i as usize).map_or("", String::as_str));
                    }
                    let _ = write_atomically(&path, &region.encode());
                }
            }
        }
    }
}

pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension("tmp");
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, path)
}

/// Chunks around a map position a view of `half` blocks each way reaches, capped: the regions asked for.
pub fn reach(half_blocks: f64) -> i32 {
    ((half_blocks / f64::from(CHUNK)).ceil() as i32 + 1).clamp(2, 128)
}

//! A single player's map reads its own world's saves: every chunk ever generated shows, not only those the game
//! keeps loaded around the player. A thread reads the region files of the player's dimension, nearest first, and
//! decodes their chunks; each tick a few of them become map columns, by the same rules as a chunk the client holds.
//! The game gives no tint where it holds no world, so grass and leaves take the tint the same block had in the same
//! biome where the client held it (`Tints`), else the game's own answer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use meridian_core::anvil::{self, Height, REGION, SavedChunk};
use meridian_core::{Column, MapStore};
use mod_api::{BlockState, ClientHost, LevelRef};
use std::collections::HashSet;
use std::time::Instant;

use crate::palette::Palette;
use crate::scan::{self, Raw, Source, Tints};

/// Decoded chunks waiting for the client tick, at most.
const QUEUE: usize = 32;
/// How far from the player (in chunks) a save is read: 64 is 1024 blocks each way. The map keeps every chunk in
/// memory (about 5 KiB each) until it learns to keep far ones on disk.
const RADIUS: i32 = 64;

pub struct SaveImport {
    dir: PathBuf,
    rx: Receiver<SavedChunk>,
    stop: Arc<AtomicBool>,
    /// The game's state for each state name a save uses.
    ids: HashMap<String, Option<BlockState>>,
    finished: bool,
    started: Instant,
    /// Chunks drawn with a guessed tint, and the biome places known when this pass started: a later pass reads
    /// them again when more biomes are known.
    guessed: HashSet<(i32, i32)>,
    redo: HashSet<(i32, i32)>,
    places_version: u64,
    centre: (i32, i32),
}

impl Drop for SaveImport {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The folder of a dimension's region files in a world's folder: 26.1's layout, else the older one.
pub fn region_dir(world: &Path, dimension: &str) -> Option<PathBuf> {
    let (ns, path) = dimension.split_once(':')?;
    let modern = world.join("dimensions").join(ns).join(path).join("region");
    if modern.is_dir() {
        return Some(modern);
    }
    let legacy = match dimension {
        "minecraft:overworld" => world.join("region"),
        "minecraft:the_nether" => world.join("DIM-1").join("region"),
        "minecraft:the_end" => world.join("DIM1").join("region"),
        _ => return None,
    };
    legacy.is_dir().then_some(legacy)
}

/// The world this window plays, when it plays its own (single player): its folder.
pub fn own_world(host: &dyn ClientHost) -> Option<PathBuf> {
    let server = host.client_session().client_server()?;
    if !server.integrated_local {
        return None;
    }
    let world = std::env::current_dir().ok()?.join("saves").join(server.save_folder?);
    world.is_dir().then_some(world)
}

fn read_regions(dir: PathBuf, centre: (i32, i32), tx: SyncSender<SavedChunk>, stop: Arc<AtomicBool>) {
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    let mut regions: Vec<(i32, i32, PathBuf)> = entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            let name = path.file_name()?.to_str()?;
            let mut parts = name.strip_prefix("r.")?.strip_suffix(".mca")?.split('.');
            let (x, z) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            Some((x, z, path))
        })
        .collect();
    let d2 = |x: i32, z: i32| (x - centre.0).pow(2) as i64 + (z - centre.1).pow(2) as i64;
    let r = REGION as i32;
    let near = |x: i32, z: i32| (x - centre.0).abs() <= RADIUS && (z - centre.1).abs() <= RADIUS;
    // a region (32 chunks a side) that reaches into the square of RADIUS round the player
    let overlaps = |r0: i32, c: i32| r0 <= c + RADIUS && r0 + r - 1 >= c - RADIUS;
    regions.retain(|&(x, z, _)| overlaps(x * r, centre.0) && overlaps(z * r, centre.1));
    regions.sort_by_key(|&(x, z, _)| d2(x * r + r / 2, z * r + r / 2));
    for (rx, rz, path) in regions {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let Ok(data) = std::fs::read(&path) else { continue };
        let mut slots: Vec<(usize, usize)> = (0..REGION * REGION)
            .map(|i| (i % REGION, i / REGION))
            .filter(|&(x, z)| near(rx * r + x as i32, rz * r + z as i32))
            .collect();
        slots.sort_by_key(|&(x, z)| d2(rx * r + x as i32, rz * r + z as i32));
        for (x, z) in slots {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let Some((kind, body)) = anvil::record(&data, x, z) else { continue };
            let Some(chunk) = anvil::chunk_tree(kind, body).as_ref().and_then(SavedChunk::from_tree) else { continue };
            if tx.send(chunk).is_err() {
                return;
            }
        }
    }
}

/// A saved chunk as a column's source.
struct Saved<'a> {
    chunk: &'a SavedChunk,
    ids: &'a mut HashMap<String, Option<BlockState>>,
    host: &'a dyn ClientHost,
    level: Option<LevelRef>,
    names: &'a MapStore,
    water: Option<BlockState>,
    tints: &'a mut Tints,
    x: usize,
    z: usize,
    /// A tint had to be guessed: the chunk is read again once its biome is known.
    guessed: bool,
}

fn id(host: &dyn ClientHost, ids: &mut HashMap<String, Option<BlockState>>, name: &str) -> Option<BlockState> {
    if let Some(&s) = ids.get(name) {
        return s;
    }
    let s = host.block_state_id(name);
    ids.insert(name.to_owned(), s);
    s
}

impl Source for Saved<'_> {
    fn below(&mut self, palette: &mut Palette, y: i32) -> Option<BlockState> {
        let s = id(self.host, self.ids, self.chunk.block(self.x, y, self.z))?;
        palette.resolve(self.host, [s]);
        Some(s)
    }

    fn tint(&mut self, state: BlockState, tint: i32, pos: [i32; 3], biome: u16) -> Option<u32> {
        // water's colour is the biome's own, known for every biome
        if Some(state) == self.water
            && let Some(level) = self.level
            && let Some(fx) = level.biome_effects(self.host, self.names.biome_name(biome))
        {
            return Some(fx.water);
        }
        match self.tints.of(self.host, self.level, self.names, biome, state, tint) {
            Some((c, guess)) => {
                self.guessed |= guess;
                Some(c)
            }
            None => {
                self.guessed = true;
                self.host.block_tint_color(state, tint, pos)
            }
        }
    }
}

impl SaveImport {
    /// Starts reading the region files in `dir`, those nearest chunk `centre` first.
    pub fn start(dir: PathBuf, centre: (i32, i32), places_version: u64) -> SaveImport {
        let (rx, stop, finished) = Self::spawn(&dir, centre);
        SaveImport {
            dir,
            rx,
            stop,
            ids: HashMap::new(),
            finished,
            started: Instant::now(),
            guessed: HashSet::new(),
            redo: HashSet::new(),
            places_version,
            centre,
        }
    }

    fn spawn(dir: &Path, centre: (i32, i32)) -> (Receiver<SavedChunk>, Arc<AtomicBool>, bool) {
        let (tx, rx) = sync_channel(QUEUE);
        let stop = Arc::new(AtomicBool::new(false));
        let (d, s) = (dir.to_path_buf(), stop.clone());
        let thread =
            std::thread::Builder::new().name("meridian-save".into()).spawn(move || read_regions(d, centre, tx, s));
        (rx, stop, thread.is_err())
    }

    /// Once a pass is over, reads the save again for the chunks whose tints were guessed, if biomes became known
    /// since (at most every half minute).
    pub fn maybe_again(&mut self, places_version: u64) {
        if !self.finished
            || self.guessed.is_empty()
            || places_version == self.places_version
            || self.started.elapsed().as_secs() < 30
        {
            return;
        }
        self.stop.store(true, Ordering::Relaxed);
        let (rx, stop, finished) = Self::spawn(&self.dir, self.centre);
        (self.rx, self.stop, self.finished) = (rx, stop, finished);
        self.redo = std::mem::take(&mut self.guessed);
        self.places_version = places_version;
        self.started = Instant::now();
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Turns up to `budget` decoded chunks into map columns, leaving out those `skip` names (read from the client:
    /// newer than the save). Answers how many it stored.
    #[allow(clippy::too_many_arguments)]
    pub fn pump(
        &mut self,
        host: &dyn ClientHost,
        level: Option<LevelRef>,
        palette: &mut Palette,
        store: &mut MapStore,
        tints: &mut Tints,
        skip: impl Fn((i32, i32)) -> bool,
        budget: usize,
    ) -> u32 {
        let mut stored = 0;
        for _ in 0..budget {
            let chunk = match self.rx.try_recv() {
                Ok(c) => c,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.finished = true;
                    break;
                }
            };
            let at = (chunk.x, chunk.z);
            let again = self.redo.remove(&at);
            if skip(at) || (store.chunk(chunk.x, chunk.z).is_some() && !again) {
                continue;
            }
            if let Some((cols, guessed)) = self.columns(host, level, palette, store, tints, &chunk) {
                store.set_chunk(chunk.x, chunk.z, &cols);
                if guessed {
                    self.guessed.insert(at);
                }
                stored += 1;
            }
        }
        stored
    }

    pub fn finished(&self) -> bool {
        self.finished
    }

    /// A saved chunk's map columns, and whether any tint in it was guessed.
    fn columns(
        &mut self,
        host: &dyn ClientHost,
        level: Option<LevelRef>,
        palette: &mut Palette,
        store: &mut MapStore,
        tints: &mut Tints,
        chunk: &SavedChunk,
    ) -> Option<(Vec<Column>, bool)> {
        let mut raws = Vec::with_capacity(256);
        for i in 0..256 {
            let (x, z) = (i % 16, i / 16);
            let ws = chunk.height(Height::WorldSurface, x, z)?;
            let mb = chunk.height(Height::MotionBlocking, x, z).unwrap_or(ws);
            let of = chunk.height(Height::OceanFloor, x, z);
            let top = id(host, &mut self.ids, chunk.block(x, ws - 1, z));
            let ground = id(host, &mut self.ids, chunk.block(x, mb - 1, z));
            let floor = of.and_then(|h| Some((h, id(host, &mut self.ids, chunk.block(x, h - 1, z))?)));
            let on_floor = of.and_then(|h| id(host, &mut self.ids, chunk.block(x, h, z)));
            let biome = store.biome(chunk.biome(x, ws - 1, z).unwrap_or(""));
            raws.push((ws, mb, top, ground, floor, on_floor, biome));
        }
        palette.resolve(
            host,
            raws.iter().flat_map(|r| [r.2, r.3, r.4.map(|f| f.1), r.5]).flatten().collect::<Vec<BlockState>>(),
        );
        let water_state = host.block_state_id("minecraft:water");
        let mut out = Vec::with_capacity(256);
        let mut guessed = false;
        for (i, &(ws, mb, top, ground, floor, on_floor, biome)) in raws.iter().enumerate() {
            let (Some(top), Some(ground)) = (top, ground) else {
                out.push(Column::UNKNOWN);
                continue;
            };
            let (x, z) = (i % 16, i / 16);
            let raw = Raw { top: (ws, top), ground: (mb, ground), floor, on_floor, biome };
            let pos = (chunk.x * 16 + x as i32, chunk.z * 16 + z as i32);
            let mut src = Saved {
                chunk,
                ids: &mut self.ids,
                host,
                level,
                names: store,
                water: water_state,
                tints,
                x,
                z,
                guessed: false,
            };
            out.push(scan::column(palette, &raw, pos, water_state, &mut src));
            guessed |= src.guessed;
        }
        Some((out, guessed))
    }
}

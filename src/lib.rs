//! Meridian: a minimap and a world map for Horizon, written from scratch.
//!
//! The game side is thin: it reads columns of the world the client holds and hands them to `meridian-core`, which
//! lights them into pictures. The big map is drawn from tiles the GPU stretches (made once, never redrawn to zoom);
//! the minimap, which turns with the player, is drawn on the CPU into one texture. Arrows are triangles, drawn at
//! the screen's own resolution.

mod cave;
mod disk;
mod layer;
mod palette;
mod perf;
mod save;
mod scan;
mod tiles;

use std::sync::Mutex;
use std::time::Instant;

use meridian_core::tiles::{self as grid, TILE, TileKey};
use meridian_core::{Camera, MapStore, Options, Pointer, Shape, View, color, mini_side, render};
use mod_api::{
    ClientHost, ClientTickPostEvent, DrawContext, Flow, GuiRenderPostEvent, GuiVertex, Hooks, Identifier,
    KeyRegistration, RenderFramePostEvent, ScreenKeyPressedPreEvent, ScreenMouseButtonPressedPreEvent,
    ScreenMouseButtonReleasedPreEvent, ScreenMouseDraggedPreEvent, ScreenMouseScrolledPreEvent, ScreenRenderPostEvent,
};

use crate::tiles::{TileCache, stand_in};

pub(crate) const ID: &str = "meridian";
const KEY_MAP: &str = "map";
const KEY_ZOOM_IN: &str = "zoom_in";
const KEY_ZOOM_OUT: &str = "zoom_out";
const MINI_TEX: &str = "meridian:minimap";
/// The longest side asked of a texture: every GPU the game runs on takes this.
const MAX_SIDE: usize = 4096;
/// Chunks of a single player's save turned into map columns per tick, at most.
const SAVED_PER_TICK: usize = 8;
/// Chunks read back from the disk put in the map per tick, at most.
const DISK_PER_TICK: usize = 32;
/// How far round the player (in chunks) the saved map of a server is read at once.
const DISK_RADIUS: i32 = 40;
/// New map tiles made in one frame at most: the rest come over the next frames, a coarser tile standing in.
const TILES_PER_FRAME: usize = 6;
/// How far inside its edges a texture is sampled, in texels. Its addressing repeats: an edge that falls exactly on a
/// pixel's centre can read a hair past the texture and wrap to the far side, a one-pixel line of the far edge's
/// colours (or a dark seam) flickering in at some zooms.
const EDGE: f32 = 1.0 / 32.0;

/// The part `[x, y, w, h]` of a texture, a hair inside its edges.
fn inside([x, y, w, h]: [f32; 4]) -> [f32; 4] {
    [x + EDGE, y + EDGE, w - 2.0 * EDGE, h - 2.0 * EDGE]
}
/// The zoom the map opens at the first time, in GUI pixels per block.
const MAP_ZOOM: f64 = 2.0;

/// Pixels per block of the minimap, by zoom step.
const MINI_SCALES: [f64; 6] = [0.5, 1.0, 2.0, 3.0, 4.0, 6.0];

/// The map's background, where nothing is known.
const UNKNOWN: u32 = 0xFF0C0D10;
const ARROW_FILL: u32 = 0xFFF2F2F2;
const ARROW_EDGE: u32 = 0xFF1B1C20;
const ARROW_SHADOW: u32 = 0x70000000;

mod setting {
    pub const ROTATE: &str = "rotate";
    pub const CIRCLE: &str = "circle";
    pub const SIZE: &str = "size";
    pub const SMOOTH: &str = "smooth";
}

/// One dynamic texture: made on the first upload, updated after, resized when its picture changes size.
#[derive(Default)]
struct Texture {
    made: bool,
    size: (usize, usize),
}

impl Texture {
    fn upload(&mut self, host: &mut dyn ClientHost, name: &str, w: usize, h: usize, pixels: &[u32]) {
        let Ok(id) = Identifier::parse(name) else { return };
        let bytes = tiles::bytes(pixels);
        let done = if self.made {
            host.update_dynamic_texture(&id, w as u32, h as u32, &bytes)
        } else {
            host.create_dynamic_texture(&id, w as u32, h as u32, &bytes)
        };
        match done {
            Ok(()) => {
                self.made = true;
                self.size = (w, h);
            }
            Err(e) => eprintln!("meridian: texture {name} not uploaded: {e:?}"),
        }
    }
}

/// What the minimap was drawn from, so an unchanged one is not drawn again.
#[derive(Clone, Copy, PartialEq, Default)]
struct Drawn {
    version: u64,
    x: i64,
    z: i64,
    scale: i64,
    heading: i64,
    size: usize,
    flags: u32,
    valid: bool,
}

struct State {
    stores: std::collections::HashMap<String, MapStore>,
    scanner: scan::Scanner,
    palette: palette::Palette,
    /// The tints the game gave blocks where the client held the world, for chunks read from a save.
    tints: scan::Tints,
    /// A single player's own world, read from its save, and the dimension it is read for.
    save: Option<save::SaveImport>,
    save_dimension: String,
    /// A server's map kept on disk.
    disk: Option<disk::Disk>,
    dimension: String,
    /// The name the map shown is kept under (`layer::key`): the dimension, or a slice of it.
    key: String,
    layers: layer::Layers,
    /// The band's top Y when the map is a slice, and the player's eye.
    band: Option<i32>,
    eye: [f64; 3],
    /// When each slice of a dimension was last shown, to drop the oldest.
    shown: std::collections::HashMap<String, u64>,
    ticks: u64,
    /// The camera's position and yaw this frame.
    player: (f64, f64, f32),
    in_world: bool,
    mini_step: usize,
    mini: Texture,
    mini_drawn: Drawn,
    tiles: TileCache,
    camera: Camera,
    /// The zoom the map had when it was last closed, so it opens as it was left.
    map_zoom: f64,
    map_open: bool,
    map_size: (f32, f32),
    mouse: (f32, f32),
    last_frame: Instant,
    dragging: bool,
    close: bool,
    /// The size of the game's GUI in GUI pixels, as the last HUD frame saw it.
    gui_size: (f32, f32),
    perf: Option<perf::Perf>,
    /// Which world the map is of (`world_key`): another one starts from nothing.
    world: String,
}

impl Default for State {
    fn default() -> Self {
        State {
            stores: Default::default(),
            scanner: scan::Scanner::default(),
            palette: palette::Palette::default(),
            tints: scan::Tints::default(),
            save: None,
            save_dimension: String::new(),
            disk: None,
            dimension: String::new(),
            key: String::new(),
            layers: layer::Layers::default(),
            band: None,
            eye: [0.0; 3],
            shown: Default::default(),
            ticks: 0,
            player: (0.0, 0.0, 0.0),
            in_world: false,
            mini_step: 2,
            mini: Texture::default(),
            mini_drawn: Drawn::default(),
            tiles: TileCache::default(),
            camera: Camera::new(0.0, 0.0, MAP_ZOOM),
            map_zoom: MAP_ZOOM,
            map_open: false,
            map_size: (854.0, 480.0),
            mouse: (0.0, 0.0),
            last_frame: Instant::now(),
            dragging: false,
            close: false,
            gui_size: (854.0, 480.0),
            perf: perf::Perf::from_env(),
            world: String::new(),
        }
    }
}

impl State {
    /// Drops the slices of the dimension shown longest ago, keeping the few latest and the one now shown.
    fn forget_old_slices(&mut self, keep: &str) {
        const KEPT: usize = 6;
        let prefix = format!("{}@", self.dimension);
        let mut slices: Vec<(u64, String)> = self
            .stores
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .map(|k| (self.shown.get(k).copied().unwrap_or(0), k.clone()))
            .collect();
        if slices.len() <= KEPT {
            return;
        }
        slices.sort();
        let drop = slices.len() - KEPT;
        if let Some(disk) = &mut self.disk {
            disk.flush(&mut self.stores, true);
        }
        for (_, k) in slices.into_iter().filter(|(_, k)| k != keep).take(drop) {
            self.stores.remove(&k);
            self.shown.remove(&k);
        }
    }

    /// Drops everything the map knows of the world it showed: another world (or none) is open now.
    fn forget_world(&mut self, host: &mut dyn ClientHost) {
        if let Some(mut disk) = self.disk.take() {
            disk.flush(&mut self.stores, true);
        }
        self.stores.clear();
        self.scanner.reset();
        self.tints = scan::Tints::default();
        self.save = None;
        self.save_dimension.clear();
        self.dimension.clear();
        self.key.clear();
        self.layers.reset();
        self.band = None;
        self.shown.clear();
        self.mini_drawn = Drawn::default();
        self.map_open = false;
        if !self.tiles.is_empty() {
            self.tiles.clear(host);
        }
        self.world.clear();
    }
}

/// The world this window shows, as a name: a single player's save folder, else the server's address.
fn world_key(host: &dyn ClientHost) -> String {
    match host.client_session().client_server() {
        Some(s) if s.integrated_local => format!("local:{}", s.save_folder.unwrap_or_default()),
        Some(s) => format!("server:{}", s.address.or(s.name).unwrap_or_default()),
        None => String::new(),
    }
}

#[derive(Default)]
pub struct Meridian {
    state: Mutex<State>,
}

fn quantise(v: f64) -> i64 {
    (v * 64.0).round() as i64
}

fn gui_scale(host: &dyn ClientHost) -> usize {
    host.gui_scale().unwrap_or(2).max(1) as usize
}

/// The big map as a frame shows it: the level its tiles are read at and where the world lies on the screen.
struct MapFrame {
    level: usize,
    /// GUI pixels per block.
    scale: f64,
    /// The world position at the middle of the screen.
    x: f64,
    z: f64,
    w: f64,
    h: f64,
}

impl MapFrame {
    fn new(cam: &Camera, (w, h): (f32, f32), gui: usize) -> MapFrame {
        let level = grid::level_for(cam.scale * gui as f64);
        MapFrame { level, scale: cam.scale, x: cam.x, z: cam.z, w: w as f64, h: h as f64 }
    }

    /// The tiles it needs, nearest the middle first.
    fn needed(&self) -> Vec<TileKey> {
        let (hw, hh) = (self.w / 2.0 / self.scale, self.h / 2.0 / self.scale);
        let rect = [self.x - hw, self.z - hh, self.x + hw, self.z + hh];
        let mut keys: Vec<TileKey> = grid::covering(self.level, rect).collect();
        let span = grid::span(self.level) as f64;
        keys.sort_by(|a, b| {
            let d = |k: &TileKey| {
                let (ox, oz) = k.origin();
                ((ox as f64 + span / 2.0 - self.x).powi(2) + (oz as f64 + span / 2.0 - self.z).powi(2)) as i64
            };
            d(a).cmp(&d(b))
        });
        keys
    }

    /// Where a world position lies on the screen, in GUI pixels.
    fn to_screen(&self, wx: f64, wz: f64) -> (f64, f64) {
        ((wx - self.x) * self.scale + self.w / 2.0, (wz - self.z) * self.scale + self.h / 2.0)
    }

    /// The screen rectangle `[x, y, w, h]` a tile covers.
    fn rect(&self, key: TileKey) -> [f32; 4] {
        let (ox, oz) = key.origin();
        let span = grid::span(key.level as usize) as f64;
        // both corners from the world grid, so neighbouring tiles meet on the same pixel edge
        let (x0, y0) = self.to_screen(ox as f64, oz as f64);
        let (x1, y1) = self.to_screen(ox as f64 + span, oz as f64 + span);
        [x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32]
    }
}

/// The player's arrow: a soft shadow, a dark border and a light fill.
fn draw_pointer(draw: &mut dyn DrawContext, p: Pointer) {
    let tri = |t: [[f32; 2]; 3], argb: u32| t.map(|pos| GuiVertex { pos, argb });
    let shadow = Pointer { x: p.x + p.size * 0.12, y: p.y + p.size * 0.18, ..p };
    let mut tris = Vec::with_capacity(6);
    tris.extend(shadow.border(p.size * 0.18).map(|t| tri(t, ARROW_SHADOW)));
    tris.extend(p.border(p.size * 0.16).map(|t| tri(t, ARROW_EDGE)));
    tris.extend(p.fill().map(|t| tri(t, ARROW_FILL)));
    draw.triangles(&tris);
}

/// A round badge: a filled sixteen-sided polygon.
fn disc(draw: &mut dyn DrawContext, x: f32, y: f32, r: f32, argb: u32) {
    let at = |i: usize| {
        let a = i as f32 * std::f32::consts::TAU / 16.0;
        GuiVertex { pos: [x + r * a.cos(), y + r * a.sin()], argb }
    };
    let centre = GuiVertex { pos: [x, y], argb };
    let tris: Vec<[GuiVertex; 3]> = (0..16).map(|i| [centre, at(i), at(i + 1)]).collect();
    draw.triangles(&tris);
}

/// The map's line under the screen: the block under the cursor, its biome, and the zoom.
fn status_line(host: &dyn ClientHost, st: &State, frame: &MapFrame) -> String {
    let (wx, wz) = (
        frame.x + (st.mouse.0 as f64 - frame.w / 2.0) / frame.scale,
        frame.z + (st.mouse.1 as f64 - frame.h / 2.0) / frame.scale,
    );
    let (bx, bz) = (wx.floor() as i32, wz.floor() as i32);
    let mut line = match st.stores.get(&st.key).and_then(|s| s.column(bx, bz).map(|c| (s, c))) {
        Some((store, col)) => {
            let biome = store.biome_name(col.biome);
            let name =
                host.translate(&format!("biome.{}", biome.replace(':', "."))).unwrap_or_else(|| biome.to_owned());
            format!("{bx}, {}, {bz}    {name}", col.top)
        }
        None => format!("{bx}, {bz}"),
    };
    line.push_str(&format!("    {}", zoom_label(frame.scale)));
    line
}

#[mod_api::horizon_mod]
impl Hooks for Meridian {
    fn register(&self, registrar: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let settings = [
            mod_api::SettingSpec::toggle(setting::ROTATE, "meridian.settings.rotate", true),
            mod_api::SettingSpec::toggle(setting::CIRCLE, "meridian.settings.circle", false),
            mod_api::SettingSpec::toggle(setting::SMOOTH, "meridian.settings.smooth", true),
            mod_api::SettingSpec::choice(
                setting::SIZE,
                "meridian.settings.size",
                [
                    "meridian.settings.size.small",
                    "meridian.settings.size.medium",
                    "meridian.settings.size.large",
                    "meridian.settings.size.huge",
                ],
                1,
            ),
        ];
        for setting in settings {
            let _ = registrar.register_setting(setting);
        }
        for (id, key, label) in [
            (KEY_MAP, "key.keyboard.m", "meridian.key.map"),
            (KEY_ZOOM_IN, "key.keyboard.equal", "meridian.key.zoom_in"),
            (KEY_ZOOM_OUT, "key.keyboard.minus", "meridian.key.zoom_out"),
        ] {
            registrar
                .register_key_mapping(KeyRegistration::new(id, key).label(label).category("meridian.key.category"));
        }
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        let mut st = self.state.lock().unwrap();
        st.in_world = host.local_player().is_some();
        if !st.in_world {
            if !st.world.is_empty() || !st.stores.is_empty() {
                st.forget_world(host);
            }
            return;
        }
        // another world without passing the title screen (a server sending the player on): start again
        let world = world_key(host);
        if st.world != world {
            st.forget_world(host);
            st.disk = disk::Disk::open(&world);
            st.world = world;
        }
        if st.close {
            st.close = false;
            host.mod_screen_close(ID);
        }
        if host.consume_click(ID, KEY_MAP) {
            if host.mod_screen() == Some(ID) {
                host.mod_screen_close(ID);
            } else if host.playing() && host.mod_screen_open(ID) {
                let (x, z, _) = st.player;
                st.camera = Camera::new(x, z, st.map_zoom);
            }
        }
        let mut zoom = 0i32;
        while host.consume_click(ID, KEY_ZOOM_IN) {
            zoom += 1;
        }
        while host.consume_click(ID, KEY_ZOOM_OUT) {
            zoom -= 1;
        }
        if zoom != 0 {
            st.mini_step = (st.mini_step as i32 + zoom).clamp(0, MINI_SCALES.len() as i32 - 1) as usize;
        }
        let open = host.mod_screen() == Some(ID);
        if st.map_open && !open {
            st.map_zoom = st.camera.target_scale();
        }
        st.map_open = open;
        let started = Instant::now();
        let st = &mut *st;
        st.ticks += 1;
        if !st.dimension.is_empty() {
            let band = st.layers.choose(host, &st.dimension, st.eye);
            let key = layer::key(&st.dimension, band);
            if key != st.key {
                st.band = band;
                st.key = key.clone();
                st.scanner.reset();
                st.mini_drawn = Drawn::default();
                if !st.tiles.is_empty() {
                    st.tiles.clear(host);
                }
                st.forget_old_slices(&key);
            }
            let ticks = st.ticks;
            st.shown.insert(key, ticks);
        }
        let State { stores, scanner, palette, tints, save, save_dimension, dimension, key, band, player, .. } =
            &mut *st;
        let mut read = scanner.tick(host, stores, palette, tints, dimension, key, *band, *player);
        let here = ((player.0.floor() as i32) >> 4, (player.1.floor() as i32) >> 4);
        // a single player's own world: what its save holds, nearest first, a few chunks a tick
        // a slice has no counterpart in a save yet: only the surface is read from one
        if band.is_none() && !dimension.is_empty() && *save_dimension != *dimension && scanner.settled() {
            *save_dimension = dimension.clone();
            let centre = ((player.0.floor() as i32) >> 4, (player.1.floor() as i32) >> 4);
            *save = save::own_world(host)
                .and_then(|w| save::region_dir(&w, dimension))
                .map(|dir| save::SaveImport::start(dir, centre, tints.places_version));
        }
        if let Some(import) = save.as_mut().filter(|_| band.is_none()) {
            import.maybe_again(tints.places_version);
            if !import.finished() {
                let store = stores.entry(dimension.clone()).or_default();
                let level = host.level(dimension);
                read += import.pump(host, level, palette, store, tints, |c| scanner.has_read(c), SAVED_PER_TICK);
            }
        }
        let st = &mut *st;
        if let Some(disk) = &mut st.disk {
            if !st.key.is_empty() {
                disk.want(&st.key, here.0, here.1, DISK_RADIUS);
                if st.map_open {
                    // what the open map shows, however far it was dragged
                    let v = st.camera.view();
                    let half = f64::from(st.map_size.0.max(st.map_size.1)) / (2.0 * v.scale);
                    disk.want(&st.key, (v.x.floor() as i32) >> 4, (v.z.floor() as i32) >> 4, disk::reach(half));
                }
            }
            read += disk.pump(&mut st.stores, here, DISK_PER_TICK) as u32;
            disk.flush(&mut st.stores, false);
        } else {
            disk::forget_changes(&mut st.stores);
        }
        if let Some(p) = &mut st.perf
            && read > 0
        {
            p.add(perf::Part::Scan, started.elapsed(), read);
        }
    }

    fn render_frame_post(&self, host: &mut dyn ClientHost, _: &mut RenderFramePostEvent) {
        let Ok(mut st) = self.state.try_lock() else { return };
        if !st.in_world {
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(st.last_frame).as_secs_f64().min(0.1);
        st.last_frame = now;
        if let Some(cam) = host.camera() {
            st.player = (cam.position[0], cam.position[2], cam.yaw);
            st.eye = cam.position;
            if st.dimension != cam.dimension {
                st.dimension = cam.dimension.clone();
                st.scanner.reset();
                st.tiles.clear(host);
            }
        }
        let gui = gui_scale(host);
        let (x, z, yaw) = st.player;

        // the minimap: always drawn, turns with the player when Rotate is on
        let rotate = host.setting_bool(setting::ROTATE).unwrap_or(true);
        let circle = host.setting_bool(setting::CIRCLE).unwrap_or(false);
        let smooth = host.setting_bool(setting::SMOOTH).unwrap_or(true);
        let side = mini_side(host.setting_choice(setting::SIZE).unwrap_or(1), gui, st.gui_size, MAX_SIDE);
        let px = (side * gui).min(MAX_SIDE);
        let scale = MINI_SCALES[st.mini_step] * gui as f64;
        let view = if rotate { View::facing(x, z, scale, yaw as f64) } else { View::north_up(x, z, scale) };
        let sig = Drawn {
            version: st.stores.get(&st.key).map_or(0, MapStore::version),
            x: quantise(x),
            z: quantise(z),
            scale: quantise(scale),
            heading: if rotate { quantise(yaw as f64) } else { 0 },
            size: px,
            flags: rotate as u32 | (circle as u32) << 1 | (smooth as u32) << 2,
            valid: true,
        };
        if sig != st.mini_drawn || !st.mini.made {
            let started = Instant::now();
            let opts = Options {
                shape: if circle { Shape::Circle } else { Shape::Square },
                unknown: color::pack(0, 0, 0, 90),
                // a turning map samples each pixel four times, so block edges don't crawl as it turns
                supersample: smooth && rotate,
            };
            let mut pixels = vec![0u32; px * px];
            if let Some(store) = st.stores.get(&st.key) {
                render(store, &view, px, px, &opts, &mut pixels);
            }
            let State { mini, .. } = &mut *st;
            mini.upload(host, MINI_TEX, px, px, &pixels);
            st.mini_drawn = sig;
            if let Some(p) = &mut st.perf {
                p.add(perf::Part::Minimap, started.elapsed(), 1);
            }
        }

        // the big map's tiles: what the map redrew goes to the tiles that show it, then the view's tiles are made
        let State { stores, key, tiles, camera, map_open, map_size, perf, .. } = &mut *st;
        let Some(store) = stores.get_mut(key.as_str()) else { return };
        let changed = store.take_changed();
        tiles.update(host, store, &changed);
        if *map_open {
            camera.tick(dt, (x, z), (map_size.0 as f64, map_size.1 as f64));
            let frame = MapFrame::new(camera, *map_size, gui);
            let needed = frame.needed();
            let started = Instant::now();
            let made = tiles.prepare(host, store, &needed, TILES_PER_FRAME);
            if let Some(p) = perf
                && made > 0
            {
                p.add(perf::Part::Tile, started.elapsed(), made as u32);
            }
            for key in &needed {
                if !tiles.is_resident(*key)
                    && let Some((parent, _)) = stand_in(tiles, *key)
                {
                    tiles.touch(parent);
                }
            }
        }
    }

    fn gui_render_post(&self, host: &dyn ClientHost, event: &mut GuiRenderPostEvent<'_>) {
        let Ok(mut st) = self.state.try_lock() else { return };
        let [gw, gh] = event.batch.size();
        st.gui_size = (gw, gh);
        if !st.in_world || !st.mini.made || event.gui_hidden || host.mod_screen().is_some() {
            return;
        }
        let gui = gui_scale(host);
        let side = mini_side(host.setting_choice(setting::SIZE).unwrap_or(1), gui, st.gui_size, MAX_SIDE) as f32;
        let rotate = host.setting_bool(setting::ROTATE).unwrap_or(true);
        let circle = host.setting_bool(setting::CIRCLE).unwrap_or(false);
        let (x, y) = (gw - side - 6.0, 6.0);
        let (tw, th) = st.mini.size;
        if !circle {
            event.batch.fill([x - 1.0, y - 1.0, side + 2.0, side + 2.0], 0xB0000000);
        }
        event.batch.sprite(MINI_TEX, inside([0.0, 0.0, tw as f32, th as f32]), [x, y, side, side], None);
        let (cx, cy) = (x + side / 2.0, y + side / 2.0);
        let yaw = st.player.2;
        let angle = if rotate { 0.0 } else { (yaw + 180.0).to_radians() };
        draw_pointer(&mut *event.batch, Pointer { x: cx, y: cy, angle, size: 4.5 });
        if rotate {
            // north on the turning map: an N on its rim
            let a = (yaw + 180.0).to_radians();
            let (dx, dy) = (-a.sin(), -a.cos());
            let reach = side / 2.0 - 5.0;
            let k = if circle { reach } else { reach / dx.abs().max(dy.abs()) };
            let (nx, ny) = (cx + dx * k, cy + dy * k);
            disc(&mut *event.batch, nx, ny, 5.0, 0xB0101114);
            let w = event.batch.text_width("N");
            event.batch.text("N", [nx - w / 2.0 + 0.5, ny - 3.5], 0xFFFFFFFF, false);
        }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if host.mod_screen() != Some(ID) {
            return;
        }
        let Ok(mut st) = self.state.try_lock() else { return };
        let [w, h] = event.draw.size();
        st.map_size = (w, h);
        st.mouse = (event.screen.mouse[0], event.screen.mouse[1]);
        let frame = MapFrame::new(&st.camera, (w, h), gui_scale(host));
        event.draw.fill([0.0, 0.0, w, h], UNKNOWN);
        let full = inside([0.0, 0.0, TILE as f32, TILE as f32]);
        for key in frame.needed() {
            if st.tiles.is_resident(key) {
                event.draw.sprite(&st.tiles.name(key), full, frame.rect(key), None);
            } else if let Some((parent, part)) = stand_in(&st.tiles, key) {
                event.draw.sprite(&st.tiles.name(parent), inside(part), frame.rect(key), None);
            }
        }
        let (px, pz, yaw) = st.player;
        let (ax, ay) = frame.to_screen(px, pz);
        let angle = (yaw + 180.0).to_radians();
        draw_pointer(&mut *event.draw, Pointer { x: ax as f32, y: ay as f32, angle, size: 5.5 });
        let line = status_line(host, &st, &frame);
        event.draw.fill([0.0, h - 14.0, w, 14.0], 0x90000000);
        event.draw.text(&line, [6.0, h - 12.0], 0xFFE8E8E8, true);
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(ID) {
            return Flow::Continue;
        }
        if let Ok(mut st) = self.state.try_lock()
            && event.button == 0
        {
            st.dragging = true;
        }
        Flow::Cancel
    }

    fn screen_mouse_button_released_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonReleasedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(ID) {
            return Flow::Continue;
        }
        if let Ok(mut st) = self.state.try_lock()
            && event.button == 0
        {
            st.dragging = false;
            st.camera.release();
        }
        Flow::Cancel
    }

    fn screen_mouse_dragged_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseDraggedPreEvent<'_>) -> Flow {
        if host.mod_screen() != Some(ID) {
            return Flow::Continue;
        }
        if let Ok(mut st) = self.state.try_lock()
            && st.dragging
        {
            let dt = st.last_frame.elapsed().as_secs_f64().max(1.0 / 240.0);
            st.camera.drag(event.delta[0] as f64, event.delta[1] as f64, dt);
        }
        Flow::Cancel
    }

    fn screen_mouse_scrolled_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseScrolledPreEvent<'_>) -> Flow {
        if host.mod_screen() != Some(ID) {
            return Flow::Continue;
        }
        if let Ok(mut st) = self.state.try_lock() {
            let notches = event.scroll[1];
            let (w, h) = st.map_size;
            let (mx, my) = (event.screen.mouse[0] as f64, event.screen.mouse[1] as f64);
            st.camera.zoom(notches, mx, my, w as f64, h as f64);
        }
        Flow::Cancel
    }

    fn screen_key_pressed_pre(&self, host: &dyn ClientHost, event: &mut ScreenKeyPressedPreEvent<'_>) -> Flow {
        if host.mod_screen() != Some(ID) {
            return Flow::Continue;
        }
        // Escape closes the map as it closes any screen: the game handles it
        if event.key == "key.keyboard.escape" {
            return Flow::Continue;
        }
        let Ok(mut st) = self.state.try_lock() else { return Flow::Cancel };
        let pan = 24.0 / st.camera.scale.max(0.01);
        match event.key {
            "key.keyboard.left" | "key.keyboard.a" => st.camera.pan_blocks(-pan, 0.0),
            "key.keyboard.right" | "key.keyboard.d" => st.camera.pan_blocks(pan, 0.0),
            "key.keyboard.up" | "key.keyboard.w" => st.camera.pan_blocks(0.0, -pan),
            "key.keyboard.down" | "key.keyboard.s" => st.camera.pan_blocks(0.0, pan),
            "key.keyboard.equal" | "key.keyboard.kp.add" => {
                let (w, h) = st.map_size;
                st.camera.zoom(2.0, w as f64 / 2.0, h as f64 / 2.0, w as f64, h as f64);
            }
            "key.keyboard.minus" | "key.keyboard.kp.subtract" => {
                let (w, h) = st.map_size;
                st.camera.zoom(-2.0, w as f64 / 2.0, h as f64 / 2.0, w as f64, h as f64);
            }
            "key.keyboard.space" | "key.keyboard.home" | "key.keyboard.c" => st.camera.recentre(),
            "key.keyboard.m" => st.close = true,
            _ => {}
        }
        Flow::Cancel
    }
}

fn zoom_label(scale: f64) -> String {
    let text = if scale >= 1.0 { format!("{scale:.1}") } else { format!("{scale:.2}") };
    format!("{}x", text.trim_end_matches('0').trim_end_matches('.'))
}

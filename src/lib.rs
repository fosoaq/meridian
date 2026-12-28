//! Meridian: a minimap and a world map for Horizon, written from scratch.
//!
//! The game side is thin: it reads columns of the world the client holds, hands them to `meridian-core`, and
//! uploads the pixels the core draws as two dynamic textures (the minimap and the big map).

mod palette;
mod scan;

use std::sync::Mutex;
use std::time::Instant;

use meridian_core::{Arrow, Camera, MapStore, Options, Shape, View, color, draw_arrow, map_layout, mini_side, render};
use mod_api::{
    ClientHost, ClientTickPostEvent, Flow, GuiRenderPostEvent, Hooks, Identifier, KeyRegistration,
    RenderFramePostEvent, ScreenKeyPressedPreEvent, ScreenMouseButtonPressedPreEvent,
    ScreenMouseButtonReleasedPreEvent, ScreenMouseDraggedPreEvent, ScreenMouseScrolledPreEvent, ScreenRenderPostEvent,
};

pub(crate) const ID: &str = "meridian";
const KEY_MAP: &str = "map";
const KEY_ZOOM_IN: &str = "zoom_in";
const KEY_ZOOM_OUT: &str = "zoom_out";
const MINI_TEX: &str = "meridian:minimap";
/// The longest side the game allows a dynamic texture.
const MAX_SIDE: usize = 1024;
/// What a mod's dynamic textures may hold in all (4 MiB of RGBA), in texels, with a margin.
const TEXEL_BUDGET: usize = 1_000_000;

/// Pixels per block of the minimap, by zoom step.
const MINI_SCALES: [f64; 6] = [0.5, 1.0, 2.0, 3.0, 4.0, 6.0];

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
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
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

/// What a picture was drawn from, so an unchanged one is not drawn again.
#[derive(Clone, Copy, PartialEq, Default)]
struct Drawn {
    version: u64,
    x: i64,
    z: i64,
    scale: i64,
    heading: i64,
    size: (usize, usize),
    flags: u32,
    valid: bool,
}

struct State {
    stores: std::collections::HashMap<String, MapStore>,
    scanner: scan::Scanner,
    palette: palette::Palette,
    dimension: String,
    /// The camera's position and yaw this frame.
    player: (f64, f64, f32),
    in_world: bool,
    mini_step: usize,
    mini: Texture,
    mini_drawn: Drawn,
    /// The big map's picture, cut into vertical strips: one texture each.
    map: Vec<Texture>,
    /// Each strip's first texel column and width.
    map_strips: Vec<(usize, usize)>,
    /// The picture's size in texels.
    map_picture: (usize, usize),
    map_drawn: Drawn,
    /// The size of the game's GUI in GUI pixels, as the last HUD frame saw it.
    gui_size: (f32, f32),
    camera: Camera,
    map_open: bool,
    map_size: (f32, f32),
    mouse: (f32, f32),
    last_frame: Instant,
    dragging: bool,
    close: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            stores: Default::default(),
            scanner: scan::Scanner::default(),
            palette: palette::Palette::default(),
            dimension: String::new(),
            player: (0.0, 0.0, 0.0),
            in_world: false,
            mini_step: 2,
            mini: Texture::default(),
            mini_drawn: Drawn::default(),
            map: Vec::new(),
            map_strips: Vec::new(),
            map_picture: (0, 0),
            gui_size: (854.0, 480.0),
            map_drawn: Drawn::default(),
            camera: Camera::new(0.0, 0.0),
            map_open: false,
            map_size: (854.0, 480.0),
            mouse: (0.0, 0.0),
            last_frame: Instant::now(),
            dragging: false,
            close: false,
        }
    }
}

#[derive(Default)]
pub struct Meridian {
    state: Mutex<State>,
}

fn quantise(v: f64) -> i64 {
    (v * 64.0).round() as i64
}

#[mod_api::horizon_mod]
impl Hooks for Meridian {
    fn register(&self, registrar: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let settings = [
            mod_api::SettingSpec::toggle(setting::ROTATE, "meridian.settings.rotate", true),
            mod_api::SettingSpec::toggle(setting::CIRCLE, "meridian.settings.circle", false),
            mod_api::SettingSpec::toggle(setting::SMOOTH, "meridian.settings.smooth", false),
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
            st.map_open = false;
            return;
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
                st.camera = Camera::new(x, z);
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
        st.map_open = host.mod_screen() == Some(ID);
        let State { stores, scanner, palette, dimension, player, .. } = &mut *st;
        scanner.tick(host, stores, palette, dimension, *player);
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
            if st.dimension != cam.dimension {
                st.dimension = cam.dimension.clone();
                st.scanner.reset();
            }
        }
        let gui = host.gui_scale().unwrap_or(2).max(1) as usize;
        let rotate = host.setting_bool(setting::ROTATE).unwrap_or(true);
        let circle = host.setting_bool(setting::CIRCLE).unwrap_or(false);
        let smooth = host.setting_bool(setting::SMOOTH).unwrap_or(false);
        let side = mini_side(host.setting_choice(setting::SIZE).unwrap_or(1), gui, st.gui_size, MAX_SIDE);
        let px = (side * gui).min(MAX_SIDE);
        let (x, z, yaw) = st.player;

        // the minimap: always drawn, turns with the player when Rotate is on
        let scale = MINI_SCALES[st.mini_step] * gui as f64;
        let view = if rotate { View::facing(x, z, scale, yaw as f64) } else { View::north_up(x, z, scale) };
        let flags = rotate as u32 | (circle as u32) << 1 | (smooth as u32) << 2;
        let sig = Drawn {
            version: st.stores.get(&st.dimension).map_or(0, MapStore::version),
            x: quantise(x),
            z: quantise(z),
            scale: quantise(scale),
            heading: if rotate { quantise(yaw as f64) } else { 0 },
            size: (px, px),
            flags,
            valid: true,
        };
        if sig != st.mini_drawn || !st.mini.made {
            let opts = Options {
                shape: if circle { Shape::Circle } else { Shape::Square },
                unknown: color::pack(0, 0, 0, 90),
                supersample: smooth,
            };
            let mut pixels = vec![0u32; px * px];
            if let Some(store) = st.stores.get(&st.dimension) {
                render(store, &view, px, px, &opts, &mut pixels);
            }
            // the player's mark in the middle: an arrow that points where the map's up is (the heading), or at the
            // yaw when the map keeps north up
            let angle = if rotate { 0.0 } else { (yaw as f64 + 180.0).to_radians() };
            let c = px as f64 / 2.0;
            draw_arrow(
                &mut pixels,
                px,
                px,
                &Arrow {
                    x: c,
                    y: c,
                    angle,
                    size: 3.0 * gui as f64,
                    fill: color::pack(255, 255, 255, 255),
                    edge: color::pack(0, 0, 0, 255),
                },
            );
            let State { mini, .. } = &mut *st;
            mini.upload(host, MINI_TEX, px, px, &pixels);
            st.mini_drawn = sig;
        }

        // the big map, only while its screen is open
        if st.map_open {
            let (sw, sh) = st.map_size;
            // what the minimap's texture takes of the budget stays; the map gets the rest
            let room = TEXEL_BUDGET.saturating_sub(px * px);
            let (texel, (tw, th), strips) = map_layout(sw, sh, gui, room, MAX_SIDE);
            let (size_w, size_h) = (sw as f64, sh as f64);
            let player = (x, z);
            let moved = st.camera.tick(dt, player, (size_w, size_h));
            let cam = st.camera;
            // the camera keeps its scale in GUI pixels per block: the texture has `gui / texel` texels per GUI pixel
            let tscale = cam.scale * gui as f64 / texel as f64;
            let view = View::north_up(cam.x, cam.z, tscale);
            let sig = Drawn {
                version: st.stores.get(&st.dimension).map_or(0, MapStore::version),
                x: quantise(cam.x),
                z: quantise(cam.z),
                scale: quantise(tscale),
                heading: quantise(yaw as f64),
                size: (tw, th),
                flags: 0,
                valid: true,
            };
            let _ = moved;
            if sig != st.map_drawn || st.map.is_empty() {
                let opts = Options { unknown: color::pack(14, 14, 18, 255), ..Options::default() };
                let mut pixels = vec![0u32; tw * th];
                if let Some(store) = st.stores.get(&st.dimension) {
                    render(store, &view, tw, th, &opts, &mut pixels);
                }
                let (ax, ay) = view.to_screen(x, z, tw as f64, th as f64);
                draw_arrow(
                    &mut pixels,
                    tw,
                    th,
                    &Arrow {
                        x: ax,
                        y: ay,
                        angle: (yaw as f64 + 180.0).to_radians(),
                        size: 4.0 * gui as f64 / texel as f64 + 2.0,
                        fill: color::pack(255, 255, 255, 255),
                        edge: color::pack(0, 0, 0, 255),
                    },
                );
                let State { map, .. } = &mut *st;
                map.resize_with(strips.len(), Texture::default);
                for (i, &(x0, w)) in strips.iter().enumerate() {
                    let strip: Vec<u32> =
                        (0..th).flat_map(|y| pixels[y * tw + x0..y * tw + x0 + w].iter().copied()).collect();
                    map[i].upload(host, &format!("meridian:map{i}"), w, th, &strip);
                }
                st.map_strips = strips;
                st.map_picture = (tw, th);
                st.map_drawn = sig;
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
        let gui = host.gui_scale().unwrap_or(2).max(1) as usize;
        let side = mini_side(host.setting_choice(setting::SIZE).unwrap_or(1), gui, st.gui_size, MAX_SIDE) as f32;
        let (x, y) = (gw - side - 6.0, 6.0);
        let (tw, th) = st.mini.size;
        event.batch.fill([x - 1.0, y - 1.0, side + 2.0, side + 2.0], 0xB0000000);
        event.batch.sprite(MINI_TEX, [0.0, 0.0, tw as f32, th as f32], [x, y, side, side], None);
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if host.mod_screen() != Some(ID) {
            return;
        }
        let Ok(mut st) = self.state.try_lock() else { return };
        let [w, h] = event.draw.size();
        st.map_size = (w, h);
        st.mouse = (event.screen.mouse[0], event.screen.mouse[1]);
        let (tw, th) = st.map_picture;
        if !st.map.is_empty() && st.map.iter().all(|t| t.made) {
            // the strips side by side, stretched to the screen
            let kx = w / tw.max(1) as f32;
            for (i, &(x0, sw)) in st.map_strips.iter().enumerate() {
                let name = format!("meridian:map{i}");
                event.draw.sprite(
                    &name,
                    [0.0, 0.0, sw as f32, th as f32],
                    [x0 as f32 * kx, 0.0, sw as f32 * kx, h],
                    None,
                );
            }
        } else {
            event.draw.fill([0.0, 0.0, w, h], 0xFF0E0E12);
        }
        // coordinates under the cursor, the player's position and the zoom
        let cam = st.camera;
        let (wx, wz) = cam.view().to_world(st.mouse.0 as f64, st.mouse.1 as f64, w as f64, h as f64);
        let (px, pz, _) = st.player;
        let line = format!(
            "{}, {}    you {}, {}    {}",
            wx.floor() as i64,
            wz.floor() as i64,
            px.floor() as i64,
            pz.floor() as i64,
            zoom_label(cam.target_scale())
        );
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

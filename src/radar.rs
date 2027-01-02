//! The radar on the maps: the players and mobs round the player. They are read once a tick and drawn between where
//! they were and where they are, so they glide; a player is its face, a mob a dot, both faded by height.

use std::time::Instant;

use meridian_core::radar::{self, Filter, Kind};
use mod_api::{ClientHost, DrawContext, GuiDraw};

use crate::{disc, markers};

/// The whole of a level's height, and far past what a server tracks to a client across.
const REACH: [f64; 3] = [1024.0, 4096.0, 1024.0];
const EDGE: u32 = 0x15161A;
const HOSTILE: u32 = 0xF2503F;
const FRIENDLY: u32 = 0x6FD65A;
const TICK: f64 = 0.05;

struct Blip {
    kind: Kind,
    previous: [f64; 3],
    now: [f64; 3],
    /// A player's profile, for its face, and its name.
    uuid: Option<u128>,
    name: String,
}

#[derive(Default)]
pub struct Radar {
    /// In the order to draw them.
    blips: Vec<Blip>,
    read_at: Option<Instant>,
}

/// A mark as a map draws it this frame.
pub struct Mark<'a> {
    pub kind: Kind,
    pub at: [f64; 3],
    /// How opaque, by its height above or below the player.
    pub alpha: u32,
    pub uuid: Option<u128>,
    pub name: &'a str,
}

impl Radar {
    pub fn clear(&mut self) {
        self.blips.clear();
        self.read_at = None;
    }

    /// Reads the entities the client holds round `centre`, once a tick.
    pub fn read(&mut self, host: &dyn ClientHost, dimension: &str, filter: Filter, centre: [f64; 3]) {
        self.clear();
        if !filter.any() {
            return;
        }
        let Some(level) = host.level(dimension) else { return };
        let min = std::array::from_fn(|i| centre[i] - REACH[i]);
        let max = std::array::from_fn(|i| centre[i] + REACH[i]);
        let Some(entities) = level.entities_in(host, min, max) else { return };
        let own = host.local_player().map(|p| p.entity().id());
        let mut found = Vec::new();
        for entity in entities {
            if Some(entity.id()) == own || entity.is_alive(host) == Some(false) {
                continue;
            }
            let Some(key) = entity.kind(host) else { continue };
            let id = key.id(host);
            let enemy = host.entity_type_is_enemy(&id);
            // asked of the type: on a client only the player itself is a living entity to `host.living`
            let living = host.entity_type_default_attribute(&id, "minecraft:max_health").is_some();
            let Some(kind) = radar::classify(&id, enemy, living) else { continue };
            if !filter.wants(kind) {
                continue;
            }
            let Some(now) = entity.position(host) else { continue };
            let previous = entity.previous_position(host).unwrap_or(now);
            found.push((kind, now, previous, entity));
        }
        let list: Vec<(Kind, [f64; 3])> = found.iter().map(|f| (f.0, f.1)).collect();
        for i in radar::select(&list, centre) {
            let (kind, now, previous, entity) = found[i];
            let (uuid, name) = match kind {
                Kind::Player => (entity.known_uuid(host), entity.name(host).unwrap_or_default()),
                _ => (None, String::new()),
            };
            self.blips.push(Blip { kind, previous, now, uuid, name });
        }
        self.read_at = Some(Instant::now());
    }

    /// The marks of this frame, seen from the player's height `eye`.
    pub fn marks(&self, eye: f64) -> impl Iterator<Item = Mark<'_>> {
        let partial = self.read_at.map_or(1.0, |t| t.elapsed().as_secs_f64() / TICK);
        self.blips.iter().map(move |b| {
            let at = radar::between(b.previous, b.now, partial);
            // from the feet: the eye is 1.62 above the player's own
            Mark { kind: b.kind, at, alpha: radar::alpha(at[1] - (eye - 1.62)), uuid: b.uuid, name: &b.name }
        })
    }
}

/// Draws one mark at `(x, y)`: a player's face `face` GUI pixels across, or a mob's dot of radius `dot`.
pub fn draw(draw: &mut dyn DrawContext, mark: &Mark<'_>, (x, y): (f32, f32), face: i32, dot: f32) {
    let tint = |rgb: u32| (mark.alpha << 24) | rgb;
    match (mark.kind, mark.uuid) {
        (Kind::Player, Some(uuid)) => {
            let (x, y) = (x.round() as i32 - face / 2, y.round() as i32 - face / 2);
            draw.fill([x as f32 - 1.0, y as f32 - 1.0, face as f32 + 2.0, face as f32 + 2.0], tint(EDGE));
            let face = GuiDraw::PlayerFace { uuid, x, y, size: face, hat: true, flip: false, color: tint(0xFFFFFF) };
            let _ = draw.gui_paint(&[face]);
        }
        (kind, _) => {
            let colour = match kind {
                Kind::Hostile => HOSTILE,
                Kind::Friendly => FRIENDLY,
                Kind::Player => 0xFFFFFF,
            };
            disc(draw, x, y, dot + 0.9, tint(EDGE));
            disc(draw, x, y, dot, tint(colour));
        }
    }
}

/// A player's name under its face.
pub fn name(draw: &mut dyn DrawContext, mark: &Mark<'_>, (x, y): (f32, f32), face: i32) {
    if mark.kind == Kind::Player && !mark.name.is_empty() {
        markers::tag(draw, mark.name, x, y + face as f32 / 2.0 + 3.0, (mark.alpha << 24) | 0xFFFFFF);
    }
}

//! Which layer of the world the map shows: the surface, or a slice of the place the player is in. A place with a
//! bedrock ceiling (the Nether) is always a slice; elsewhere the map turns to a slice once the player has been
//! without sight of the sky for a second, and back once the sky has been in sight for a second.

use std::collections::HashMap;

use meridian_core::slice::{band_holds, band_top};
use mod_api::ClientHost;

/// Ticks the sky must be out of sight, or in it, before the layer changes.
const SETTLE: u32 = 20;

#[derive(Default)]
pub struct Layers {
    /// By dimension: whether it has a ceiling, and whether the sky lights it.
    facts: HashMap<String, (bool, bool)>,
    dimension: String,
    dark: u32,
    light: u32,
    underground: bool,
    band: Option<i32>,
}

impl Layers {
    pub fn reset(&mut self) {
        *self = Layers { facts: std::mem::take(&mut self.facts), ..Layers::default() };
    }

    /// The top Y of the band to show for a player whose eye is at `eye`, or `None` for the surface.
    pub fn choose(&mut self, host: &dyn ClientHost, dimension: &str, eye: [f64; 3]) -> Option<i32> {
        if self.dimension != dimension {
            self.reset();
            self.dimension = dimension.to_owned();
        }
        let &mut (ceiling, sky) = self.facts.entry(dimension.to_owned()).or_insert_with(|| {
            let kind = host.level(dimension).and_then(|l| l.dimension_type(host));
            kind.map_or((false, true), |k| (k.has_ceiling, k.has_skylight))
        });
        let head = eye[1].floor() as i32;
        let want = if ceiling {
            true
        } else if sky {
            let at = [eye[0].floor() as i32, head, eye[2].floor() as i32];
            let seen = host.level(dimension).and_then(|l| l.can_see_sky(host, at)).unwrap_or(true);
            if seen {
                (self.light, self.dark) = (self.light + 1, 0);
            } else {
                (self.dark, self.light) = (self.dark + 1, 0);
            }
            if self.dark >= SETTLE {
                self.underground = true;
            } else if self.light >= SETTLE {
                self.underground = false;
            }
            self.underground
        } else {
            false
        };
        self.band = match (want, self.band) {
            (false, _) => None,
            (true, Some(top)) if band_holds(top, head) => Some(top),
            (true, _) => Some(band_top(head)),
        };
        self.band
    }
}

/// The name a layer's map is kept under: the dimension, and for a slice its band.
pub fn key(dimension: &str, band: Option<i32>) -> String {
    match band {
        Some(top) => format!("{dimension}@{top}"),
        None => dimension.to_owned(),
    }
}

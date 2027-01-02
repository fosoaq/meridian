//! Which layer of the world the map shows: the surface, or a slice of the place the player is in. A place with a
//! bedrock ceiling (the Nether) is always a slice; elsewhere the map turns to a slice once the player has been
//! under a roof (rock, planks: not leaves, not water) for a second, and back once it has been out from under it for a
//! second.

use std::collections::HashMap;

use meridian_core::slice::{Settle, band_holds, band_top};
use mod_api::ClientHost;

use crate::cave;

/// Ticks a player must be under a roof, or out from under it, before the layer changes.
const SETTLE: u32 = 20;

#[derive(Default)]
pub struct Layers {
    /// By dimension: whether it has a ceiling, and whether the sky lights it.
    facts: HashMap<String, (bool, bool)>,
    dimension: String,
    settle: Settle,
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
            let level = host.level(dimension);
            let seen = level.and_then(|l| l.can_see_sky(host, at)).unwrap_or(true);
            // the sky out of sight is not enough: a tree's leaves hide it too. Underground is a roof that shuts
            // the place in, and what is unknown changes nothing
            let covered = if seen { Some(false) } else { level.and_then(|l| cave::roofed(host, l, at)) };
            match covered {
                Some(covered) => self.settle.step(covered, SETTLE),
                None => self.settle.is_under(),
            }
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

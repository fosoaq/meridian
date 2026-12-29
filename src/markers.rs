//! How waypoints look: round badges on the maps, a name tag and a faint beam in the world. A waypoint from the
//! other dimension, shown across the portal, is a ring instead of a full badge.

use meridian_core::waypoint::Waypoint;
use mod_api::{ClientHost, DrawContext, GuiVertex};

use crate::disc;

const EDGE: u32 = 0xFF15161A;

/// A badge at `(x, y)` of radius `r`: the colour, edged dark, with the waypoint's first letter when it is big enough
/// to read. A waypoint across the portal is a ring: the colour only round its edge.
pub fn badge(draw: &mut dyn DrawContext, (x, y): (f32, f32), r: f32, mark: &Waypoint, foreign: bool, alpha: u32) {
    let tint = |argb: u32| (alpha << 24) | (argb & 0xFFFFFF);
    disc(draw, x, y, r + 1.3, tint(EDGE));
    disc(draw, x, y, r, tint(mark.argb()));
    if foreign {
        disc(draw, x, y, r * 0.58, tint(EDGE));
    }
    if r >= 5.5 {
        let letter = mark.initial().to_string();
        let w = draw.text_width(&letter);
        let tone = if foreign { mark.argb() } else { 0xFF15161A };
        draw.text(&letter, [x - w / 2.0 + 0.5, y - 3.5], (alpha << 24) | (tone & 0xFFFFFF), false);
    }
}

/// `text` centred on `x`, its top at `y`, on a dark backing.
pub fn tag(draw: &mut dyn DrawContext, text: &str, x: f32, y: f32, argb: u32) {
    let w = draw.text_width(text);
    draw.fill([x - w / 2.0 - 2.0, y - 1.0, w + 4.0, 10.0], 0x80000000);
    draw.text(text, [x - w / 2.0, y], argb, true);
}

/// A beam up from a waypoint at `at`, drawn as stacked slivers that fade with height. It follows the view's
/// projection, so it leans as a vertical line in the world does.
pub fn beam(host: &dyn ClientHost, draw: &mut dyn DrawContext, at: [f64; 3], argb: u32, strength: u32) {
    const HEIGHTS: [f64; 8] = [0.0, 6.0, 14.0, 26.0, 44.0, 70.0, 110.0, 170.0];
    let [gw, gh] = draw.size();
    let points: Vec<Option<[f32; 2]>> = HEIGHTS
        .iter()
        .map(|h| host.project([at[0], at[1] + h, at[2]]).map(|p| [(p[0] + 1.0) / 2.0 * gw, (1.0 - p[1]) / 2.0 * gh]))
        .collect();
    let half = 1.4;
    for (i, pair) in points.windows(2).enumerate() {
        let (Some(a), Some(b)) = (pair[0], pair[1]) else { continue };
        let alpha = (strength * (HEIGHTS.len() - 1 - i) as u32 / HEIGHTS.len() as u32).max(6);
        let argb = (alpha << 24) | (argb & 0xFFFFFF);
        let v = |pos: [f32; 2]| GuiVertex { pos, argb };
        let (a0, a1, b1, b0) =
            (v([a[0] - half, a[1]]), v([a[0] + half, a[1]]), v([b[0] + half, b[1]]), v([b[0] - half, b[1]]));
        // wound the way the game's own triangles are (clockwise on the screen), whichever way the beam leans
        let wound = |t: [GuiVertex; 3]| {
            let (p, q, r) = (t[0].pos, t[1].pos, t[2].pos);
            let turn = (q[0] - p[0]) * (r[1] - q[1]) - (q[1] - p[1]) * (r[0] - q[0]);
            if turn >= 0.0 { t } else { [t[0], t[2], t[1]] }
        };
        draw.triangles(&[wound([a0, a1, b1]), wound([a0, b1, b0])]);
    }
}

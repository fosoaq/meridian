//! Colours are `u32` with the bytes R, G, B, A in memory order (little endian), so a slice of them is
//! already the RGBA8 the game's texture upload takes.

pub type Rgba = u32;

pub const CLEAR: Rgba = 0;

pub const fn pack(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) | ((a as u32) << 24)
}

pub const fn rgb(c: Rgba) -> [u8; 3] {
    [c as u8, (c >> 8) as u8, (c >> 16) as u8]
}

pub const fn alpha(c: Rgba) -> u8 {
    (c >> 24) as u8
}

/// `0xRRGGBB` (what the game's tint colours are) to an opaque colour.
pub const fn from_rgb24(c: u32) -> Rgba {
    pack((c >> 16) as u8, (c >> 8) as u8, c as u8, 255)
}

/// Multiplies the colour channels by `k` (clamped), keeps alpha.
pub fn scale(c: Rgba, k: f32) -> Rgba {
    let [r, g, b] = rgb(c);
    let f = |v: u8| (v as f32 * k).clamp(0.0, 255.0) as u8;
    pack(f(r), f(g), f(b), alpha(c))
}

/// Channel-wise multiplication of two colours (a tint over a texture colour), as 8-bit fractions.
pub fn multiply(c: Rgba, tint: Rgba) -> Rgba {
    let [r, g, b] = rgb(c);
    let [tr, tg, tb] = rgb(tint);
    let m = |a: u8, b: u8| ((a as u32 * b as u32 + 127) / 255) as u8;
    pack(m(r, tr), m(g, tg), m(b, tb), alpha(c))
}

/// `a` towards `b` by `t` in 0..=1, alpha taken from `a`.
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let [ar, ag, ab] = rgb(a);
    let [br, bg, bb] = rgb(b);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t + 0.5) as u8;
    pack(l(ar, br), l(ag, bg), l(ab, bb), alpha(a))
}

/// The mean of up to four colours that are not clear, weighted equally; clear when none is opaque.
pub fn average4(cs: [Rgba; 4]) -> Rgba {
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for c in cs {
        if alpha(c) != 0 {
            let [cr, cg, cb] = rgb(c);
            r += cr as u32;
            g += cg as u32;
            b += cb as u32;
            n += 1;
        }
    }
    match (r.checked_div(n), g.checked_div(n), b.checked_div(n)) {
        (Some(r), Some(g), Some(b)) => pack(r as u8, g as u8, b as u8, 255),
        _ => CLEAR,
    }
}

/// The mean colour of an RGBA8 texture's visible pixels (a block's top face), with the mean opacity of those pixels
/// in alpha: holes (leaves, glass, a flower's background) do not count, and a texture that is all holes gives `None`.
/// Water's texture is see-through all over, so its alpha says how much of the floor shows through it.
pub fn average_texture(rgba: &[u8]) -> Option<Rgba> {
    let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for px in rgba.as_chunks::<4>().0 {
        if px[3] > 10 {
            r += px[0] as u64;
            g += px[1] as u64;
            b += px[2] as u64;
            a += px[3] as u64;
            n += 1;
        }
    }
    let mean = |v: u64| v.checked_div(n).map(|m| m as u8);
    Some(pack(mean(r)?, mean(g)?, mean(b)?, mean(a)?))
}

/// How much of a texture is not a hole, 0 to 255: a carpet of leaves covers part of the ground it lies on.
pub fn coverage(rgba: &[u8]) -> u8 {
    let px = rgba.as_chunks::<4>().0;
    let solid = px.iter().filter(|p| p[3] > 10).count();
    (solid * 255).checked_div(px.len()).unwrap_or(0) as u8
}

/// The same colour, opaque.
pub const fn opaque(c: Rgba) -> Rgba {
    c | 0xff00_0000
}

/// Channels times their own factors (light of a colour other than white), clamped; alpha kept.
pub fn scale3(c: Rgba, k: [f32; 3]) -> Rgba {
    let [r, g, b] = rgb(c);
    let f = |v: u8, k: f32| (v as f32 * k + 0.5).clamp(0.0, 255.0) as u8;
    pack(f(r, k[0]), f(g, k[1]), f(b, k[2]), alpha(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_is_rgba_memory_order() {
        assert_eq!(pack(1, 2, 3, 4).to_le_bytes(), [1, 2, 3, 4]);
    }

    #[test]
    fn average_ignores_holes() {
        // two opaque pixels (red, blue) and one hole: the hole's colour must not pull the mean
        let px = [200, 0, 0, 255, 0, 0, 100, 255, 255, 255, 255, 0];
        assert_eq!(average_texture(&px), Some(pack(100, 0, 50, 255)));
        assert_eq!(average_texture(&[9, 9, 9, 0]), None);
        assert_eq!(coverage(&px), 170);
        // a see-through texture keeps how see-through it is
        assert_eq!(average_texture(&[100, 100, 100, 180, 50, 50, 50, 160]), Some(pack(75, 75, 75, 170)));
    }

    #[test]
    fn average4_skips_clear_and_handles_none() {
        assert_eq!(average4([CLEAR; 4]), CLEAR);
        let a = pack(100, 100, 100, 255);
        let b = pack(200, 100, 0, 255);
        assert_eq!(average4([a, b, CLEAR, CLEAR]), pack(150, 100, 50, 255));
    }

    #[test]
    fn multiply_by_white_is_identity_and_mix_ends() {
        let c = pack(10, 120, 250, 255);
        assert_eq!(multiply(c, from_rgb24(0xFFFFFF)), c);
        assert_eq!(mix(c, pack(0, 0, 0, 255), 0.0), c);
        assert_eq!(mix(c, pack(0, 0, 0, 255), 1.0), pack(0, 0, 0, 255));
    }
}

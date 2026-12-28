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

/// What the sea looks like from above: the water's own colour (the game's biome tint of it) laid over the floor
/// `depth` blocks down. Shallows are clear, so the sand or the weeds under them show; the deeper, the more of the
/// water's colour and the darker it gets, down to a deep navy. Most of the vanilla tint's brightness is taken off, or
/// every ocean would look like a swimming pool.
pub fn sea(floor: Rgba, water: Rgba, depth: i32) -> Rgba {
    let d = depth.max(0) as f32;
    let cover = 0.4 + 0.56 * (1.0 - (-d / 6.0).exp());
    let tint = scale(water, 0.72);
    let seen = mix(scale(floor, 0.85), tint, cover);
    scale(seen, 1.0 - 0.5 * (1.0 - (-d / 22.0).exp()))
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

/// The mean colour of an RGBA8 texture's visible pixels (a block's top face): clear pixels (holes in leaves,
/// glass) do not count, and a texture that is all holes gives `None`.
pub fn average_texture(rgba: &[u8]) -> Option<Rgba> {
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for px in rgba.as_chunks::<4>().0 {
        if px[3] >= 32 {
            r += px[0] as u64;
            g += px[1] as u64;
            b += px[2] as u64;
            n += 1;
        }
    }
    Some(pack(r.checked_div(n)? as u8, g.checked_div(n)? as u8, b.checked_div(n)? as u8, 255))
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

    #[test]
    fn the_sea_darkens_with_depth_and_clear_shallows_show_the_floor() {
        let (sand, water) = (pack(220, 205, 160, 255), pack(69, 173, 242, 255));
        let lum = |c: Rgba| rgb(c).iter().map(|&v| v as u32).sum::<u32>();
        let (a, b, c) = (sea(sand, water, 1), sea(sand, water, 8), sea(sand, water, 40));
        assert!(lum(a) > lum(b) && lum(b) > lum(c), "deeper is darker");
        assert!(rgb(a)[0] > rgb(a)[2] / 2, "a block deep still shows the sand's warmth");
        assert!(rgb(c)[2] > rgb(c)[0] * 2, "the deep is blue");
    }
}

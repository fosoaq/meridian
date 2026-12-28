//! Draws the map into a block of pixels: any scale, any heading, square or round. This is what the game uploads
//! as a texture, so it only touches `Rgba` slices.

use crate::color::{self, CLEAR, Rgba};
use crate::store::{CHUNK, MapStore, NONE};
use crate::view::{Shape, View};

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub shape: Shape,
    /// Colour of places the map knows nothing about (its alpha is the "undiscovered opacity").
    pub unknown: Rgba,
    /// Four samples per pixel: smoother edges when the map turns or zooms out, four times the work.
    pub supersample: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { shape: Shape::Square, unknown: CLEAR, supersample: false }
    }
}

/// The tiles a picture can touch, in one dense grid, so a pixel finds its tile by index and not by hash.
struct Window {
    min_cx: i32,
    min_cz: i32,
    width: i32,
    height: i32,
    slots: Vec<u32>,
}

impl Window {
    fn around(store: &MapStore, view: &View, w: usize, h: usize) -> Window {
        let (mut min_x, mut min_z, mut max_x, mut max_z) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for (px, py) in [(0.0, 0.0), (w as f64, 0.0), (0.0, h as f64), (w as f64, h as f64)] {
            let (x, z) = view.to_world(px, py, w as f64, h as f64);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_z = min_z.min(z);
            max_z = max_z.max(z);
        }
        let c = CHUNK as f64;
        let (min_cx, max_cx) = ((min_x / c).floor() as i32 - 1, (max_x / c).floor() as i32 + 1);
        let (min_cz, max_cz) = ((min_z / c).floor() as i32 - 1, (max_z / c).floor() as i32 + 1);
        let (width, height) = (max_cx - min_cx + 1, max_cz - min_cz + 1);
        let mut slots = vec![NONE; (width as usize) * (height as usize)];
        for cz in min_cz..=max_cz {
            for cx in min_cx..=max_cx {
                slots[((cz - min_cz) * width + (cx - min_cx)) as usize] = store.slot(cx, cz);
            }
        }
        Window { min_cx, min_cz, width, height, slots }
    }

    #[inline]
    fn slot(&self, cx: i32, cz: i32) -> u32 {
        let (x, z) = (cx - self.min_cx, cz - self.min_cz);
        if x < 0 || z < 0 || x >= self.width || z >= self.height {
            NONE
        } else {
            self.slots[(z * self.width + x) as usize]
        }
    }
}

/// Zoomed out past this many blocks per pixel the picture is filtered; up to it, every block is a crisp square.
const FILTER_FROM: f64 = 1.0;
/// Over this many more blocks per pixel the filter is fully on (the two looks are blended in between, no pop).
const FILTER_RAMP: f64 = 0.25;

/// The mean colour of the square of `bpp` x `bpp` blocks around `(wx, wz)`, as a box filter over the tile level whose
/// pixels are the closest to that size without being larger: every block under the pixel counts by the share of it
/// that lies inside, so a feature keeps its place and its contrast at any zoom, and nothing shimmers. Unknown
/// pixels weigh nothing, so they never darken the edge of the known map; their share becomes transparency.
fn box_sample(store: &MapStore, window: &Window, bpp: f64, wx: f64, wz: f64, unknown: Rgba) -> Rgba {
    let top = crate::store::LEVELS - 1;
    let level = (bpp.max(1.0).log2().floor() as usize).min(top);
    let size = (1u32 << level) as f64;
    let side = (CHUNK as usize) >> level;
    let half = bpp / 2.0;
    let (u0, u1) = ((wx - half) / size, (wx + half) / size);
    let (v0, v1) = ((wz - half) / size, (wz + half) / size);
    let mut acc = [0.0f64; 4];
    for j in v0.floor() as i32..v1.ceil() as i32 {
        let wj = (v1.min(j as f64 + 1.0) - v0.max(j as f64)).max(0.0);
        for i in u0.floor() as i32..u1.ceil() as i32 {
            let w = wj * (u1.min(i as f64 + 1.0) - u0.max(i as f64)).max(0.0);
            let slot = window.slot(i.div_euclid(side as i32), j.div_euclid(side as i32));
            if slot == NONE || w <= 0.0 {
                continue;
            }
            let c = store.tile(slot).pixels(level)
                [j.rem_euclid(side as i32) as usize * side + i.rem_euclid(side as i32) as usize];
            let a = color::alpha(c) as f64;
            if a == 0.0 {
                continue;
            }
            let [r, g, b] = color::rgb(c);
            let w = w * a;
            acc[0] += r as f64 * w;
            acc[1] += g as f64 * w;
            acc[2] += b as f64 * w;
            acc[3] += w;
        }
    }
    let area = (u1 - u0) * (v1 - v0);
    let alpha = acc[3] / area;
    if alpha < 0.5 {
        return unknown;
    }
    let to = |v: f64| (v / acc[3]).round().clamp(0.0, 255.0) as u8;
    color::pack(to(acc[0]), to(acc[1]), to(acc[2]), alpha.round().min(255.0) as u8)
}

/// Draws `store` as `view` sees it into `out` (`w * h` pixels, row by row from the top left).
pub fn render(store: &MapStore, view: &View, w: usize, h: usize, opts: &Options, out: &mut [Rgba]) {
    assert_eq!(out.len(), w * h);
    if w == 0 || h == 0 {
        return;
    }
    let window = Window::around(store, view, w, h);
    let level = view.level();
    let side = (CHUNK as usize) >> level;
    let (row_step, col_step) = view.steps();
    // zoomed out, a pixel covers several blocks: nearest sampling would pick one of them and shimmer, so average
    // what it covers instead; zoomed in, every block stays a crisp square
    let bpp = 1.0 / view.scale;
    let smooth = bpp > FILTER_FROM;
    if !smooth
        && opts.shape == Shape::Square
        && !opts.supersample
        && row_step.1.abs() < 1e-12
        && col_step.0.abs() < 1e-12
    {
        render_axis_aligned(store, view, &window, level, w, h, opts, out);
        return;
    }
    let (wf, hf) = (w as f64, h as f64);
    let (cx0, cy0) = (wf / 2.0, hf / 2.0);
    let radius = wf.min(hf) / 2.0;
    let offsets: &[(f64, f64)] =
        if opts.supersample { &[(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] } else { &[(0.5, 0.5)] };

    let near = |wx: f64, wz: f64| -> Rgba {
        let (ix, iz) = (wx.floor() as i32, wz.floor() as i32);
        let (cx, cz) = (ix.div_euclid(CHUNK), iz.div_euclid(CHUNK));
        let slot = window.slot(cx, cz);
        if slot == NONE {
            return opts.unknown;
        }
        let (lx, lz) = ((ix.rem_euclid(CHUNK) as usize) >> level, (iz.rem_euclid(CHUNK) as usize) >> level);
        let c = store.tile(slot).pixels(level)[lz * side + lx];
        if color::alpha(c) == 0 { opts.unknown } else { c }
    };
    let sample = |wx: f64, wz: f64| -> Rgba {
        if !smooth {
            return near(wx, wz);
        }
        let filtered = box_sample(store, &window, bpp, wx, wz, opts.unknown);
        let t = ((bpp - FILTER_FROM) / FILTER_RAMP) as f32;
        if t >= 1.0 { filtered } else { color::mix(near(wx, wz), filtered, t) }
    };

    for py in 0..h {
        for px in 0..w {
            let mut edge = 1.0f32;
            if opts.shape == Shape::Circle {
                let d = ((px as f64 + 0.5 - cx0).powi(2) + (py as f64 + 0.5 - cy0).powi(2)).sqrt();
                if d > radius + 0.5 {
                    out[py * w + px] = CLEAR;
                    continue;
                }
                edge = ((radius + 0.5 - d) as f32).clamp(0.0, 1.0);
            }
            let (wx0, wz0) = view.to_world(px as f64, py as f64, wf, hf);
            let mut acc = [0u32; 4];
            for &(ox, oy) in offsets {
                let c = sample(wx0 + ox * row_step.0 + oy * col_step.0, wz0 + ox * row_step.1 + oy * col_step.1);
                let a = color::alpha(c) as u32;
                // premultiplied accumulation so clear samples don't darken the edge of the known map
                let [r, g, b] = color::rgb(c);
                acc[0] += r as u32 * a;
                acc[1] += g as u32 * a;
                acc[2] += b as u32 * a;
                acc[3] += a;
            }
            let n = offsets.len() as u32;
            let mut px_out = match (acc[0].checked_div(acc[3]), acc[1].checked_div(acc[3]), acc[2].checked_div(acc[3]))
            {
                (Some(r), Some(g), Some(b)) => color::pack(r as u8, g as u8, b as u8, (acc[3] / n) as u8),
                _ => CLEAR,
            };
            if edge < 1.0 {
                px_out = color::pack(
                    color::rgb(px_out)[0],
                    color::rgb(px_out)[1],
                    color::rgb(px_out)[2],
                    (color::alpha(px_out) as f32 * edge) as u8,
                );
            }
            out[py * w + px] = px_out;
        }
    }
}

/// The picture when up is north or south: every column of pixels lies on one block column and every row on one block
/// row, so the blocks, tiles and pixel indexes are worked out once per column and per row, not per pixel.
#[allow(clippy::too_many_arguments)]
fn render_axis_aligned(
    store: &MapStore,
    view: &View,
    window: &Window,
    level: usize,
    w: usize,
    h: usize,
    opts: &Options,
    out: &mut [Rgba],
) {
    let side = (CHUNK as usize) >> level;
    let (wf, hf) = (w as f64, h as f64);
    // per picture column: the tile column inside the window and the pixel column inside the tile
    let cols: Vec<(i32, usize)> = (0..w)
        .map(|px| {
            let ix = view.to_world(px as f64 + 0.5, 0.5, wf, hf).0.floor() as i32;
            (ix.div_euclid(CHUNK) - window.min_cx, (ix.rem_euclid(CHUNK) as usize) >> level)
        })
        .collect();
    for py in 0..h {
        let iz = view.to_world(0.5, py as f64 + 0.5, wf, hf).1.floor() as i32;
        let (cz, lz) = (iz.div_euclid(CHUNK) - window.min_cz, (iz.rem_euclid(CHUNK) as usize) >> level);
        let row = &mut out[py * w..(py + 1) * w];
        if cz < 0 || cz >= window.height {
            row.fill(opts.unknown);
            continue;
        }
        let slots = &window.slots[(cz * window.width) as usize..((cz + 1) * window.width) as usize];
        let mut last: (i32, u32) = (i32::MIN, NONE);
        for (px, &(cx, lx)) in cols.iter().enumerate() {
            if cx != last.0 {
                last = (cx, if cx < 0 || cx >= window.width { NONE } else { slots[cx as usize] });
            }
            row[px] = if last.1 == NONE {
                opts.unknown
            } else {
                let c = store.tile(last.1).pixels(level)[lz * side + lx];
                if color::alpha(c) == 0 { opts.unknown } else { c }
            };
        }
    }
}

/// An arrow (a filled triangle) pointing along `angle` (radians; 0 is up, clockwise), its tip `size` pixels from
/// `(x, y)`.
#[derive(Clone, Copy, Debug)]
pub struct Arrow {
    pub x: f64,
    pub y: f64,
    pub angle: f64,
    pub size: f64,
    pub fill: Rgba,
    pub edge: Rgba,
}

/// Draws `arrow` over what is in `out` (`w * h` pixels); nothing leaves the picture.
pub fn draw_arrow(out: &mut [Rgba], w: usize, h: usize, arrow: &Arrow) {
    let Arrow { x, y, angle, size, fill, edge } = *arrow;
    let (s, c) = angle.sin_cos();
    let rot = |px: f64, py: f64| (x + px * c - py * s, y + px * s + py * c);
    let tip = rot(0.0, -size);
    let left = rot(-size * 0.7, size * 0.8);
    let notch = rot(0.0, size * 0.4);
    let right = rot(size * 0.7, size * 0.8);
    let tri = [tip, left, notch, right];
    let (min_x, max_x) = (x - size * 1.5, x + size * 1.5);
    let (min_y, max_y) = (y - size * 1.5, y + size * 1.5);
    let inside = |px: f64, py: f64, shrink: f64| -> bool {
        // even-odd test against the four-point arrow, grown or shrunk about its centre
        let cx = (tip.0 + left.0 + right.0) / 3.0;
        let cy = (tip.1 + left.1 + right.1) / 3.0;
        let pts: Vec<(f64, f64)> = tri
            .iter()
            .map(|&(tx, ty)| {
                let (dx, dy) = (tx - cx, ty - cy);
                let l = dx.hypot(dy).max(1e-9);
                (cx + dx + dx / l * shrink, cy + dy + dy / l * shrink)
            })
            .collect();
        let mut hit = false;
        let mut j = pts.len() - 1;
        for i in 0..pts.len() {
            let ((xi, yi), (xj, yj)) = (pts[i], pts[j]);
            if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
                hit = !hit;
            }
            j = i;
        }
        hit
    };
    for py in (min_y.floor().max(0.0) as usize)..(max_y.ceil().min(h as f64) as usize) {
        for px in (min_x.floor().max(0.0) as usize)..(max_x.ceil().min(w as f64) as usize) {
            let (fx, fy) = (px as f64 + 0.5, py as f64 + 0.5);
            if inside(fx, fy, 1.0) {
                if inside(fx, fy, -1.0) {
                    out[py * w + px] = fill;
                } else {
                    out[py * w + px] = edge;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::pack;
    use crate::store::Column;

    fn solid(c: Rgba) -> Vec<Column> {
        vec![Column { height: 64, color: c, water: true }; 256]
    }

    const RED: Rgba = pack(255, 0, 0, 255);
    const BLUE: Rgba = pack(0, 0, 255, 255);

    /// Red chunk at (0,0), blue chunk at (1,0): east of red is blue.
    fn two() -> MapStore {
        let mut s = MapStore::new();
        s.set_chunk(0, 0, &solid(RED));
        s.set_chunk(1, 0, &solid(BLUE));
        s
    }

    #[test]
    fn north_up_draws_east_on_the_right() {
        let s = two();
        let mut out = vec![0; 32 * 32];
        // centre on the seam between the chunks, 1 pixel per block
        render(&s, &View::north_up(16.0, 8.0, 1.0), 32, 32, &Options::default(), &mut out);
        assert_eq!(out[16 * 32 + 4], RED);
        assert_eq!(out[16 * 32 + 28], BLUE);
    }

    #[test]
    fn facing_east_puts_the_blue_chunk_ahead() {
        let s = two();
        let mut out = vec![0; 32 * 32];
        // standing in the red chunk, looking east (yaw -90): blue lies ahead, so it is in the top half
        render(&s, &View::facing(15.0, 8.0, 1.0, -90.0), 32, 32, &Options::default(), &mut out);
        assert_eq!(out[2 * 32 + 16], BLUE, "ahead is up");
        assert_eq!(out[30 * 32 + 16], RED, "behind is down");
    }

    #[test]
    fn the_axis_aligned_path_draws_what_the_general_path_does() {
        let mut s = two();
        s.set_chunk(0, 1, &solid(pack(0, 255, 0, 255)));
        for scale in [1.0, 3.0, 7.0] {
            let v = View::north_up(13.3, 9.7, scale);
            let (mut fast, mut general) = (vec![0; 50 * 37], vec![0; 50 * 37]);
            render(&s, &v, 50, 37, &Options::default(), &mut fast);
            // a one-sample supersample is the general path with the same sample point as the fast path's
            let slow = Options { supersample: false, shape: Shape::Circle, ..Options::default() };
            render(&s, &v, 50, 37, &slow, &mut general);
            let inside = |i: usize| {
                let (x, y) = ((i % 50) as f64 + 0.5 - 25.0, (i / 50) as f64 + 0.5 - 18.5);
                x.hypot(y) < 17.0
            };
            for i in (0..fast.len()).filter(|&i| inside(i)) {
                assert_eq!(fast[i], general[i], "scale {scale} pixel {i}");
            }
        }
    }

    #[test]
    fn zooming_out_blends_the_levels_without_inventing_colours() {
        let mut s = MapStore::new();
        // a checkerboard of two greens, one block each: far out it must read as their mean, whatever the phase
        let cols: Vec<Column> = (0..256)
            .map(|i| {
                let on = (i % 16 + i / 16) % 2 == 0;
                Column {
                    height: 64,
                    color: if on { pack(40, 120, 40, 255) } else { pack(80, 160, 80, 255) },
                    water: false,
                }
            })
            .collect();
        s.set_chunk(0, 0, &cols);
        let spread = |out: &[Rgba]| {
            let g: Vec<u8> = out.iter().map(|&p| color::rgb(p)[1]).collect();
            g.iter().max().unwrap() - g.iter().min().unwrap()
        };
        for scale in [0.5, 0.3, 0.2] {
            for shift in [0.0, 0.37, 1.1] {
                let mut out = vec![0; 8 * 8];
                render(&s, &View::north_up(8.0 + shift, 8.0, scale), 8, 8, &Options::default(), &mut out);
                // the middle of the picture, away from the edge of the known map
                let middle: Vec<Rgba> = [3, 4].iter().flat_map(|&y| [3, 4].map(|x| out[y * 8 + x])).collect();
                assert!(middle.iter().all(|&p| color::alpha(p) == 255), "scale {scale}");
                assert!(spread(&middle) <= 2, "scale {scale} shift {shift}: spread {}", spread(&middle));
            }
        }
    }

    #[test]
    fn unknown_ground_takes_the_unknown_colour() {
        let s = two();
        let mut out = vec![7; 8 * 8];
        let opts = Options { unknown: pack(0, 0, 0, 120), ..Options::default() };
        render(&s, &View::north_up(1000.0, 1000.0, 1.0), 8, 8, &opts, &mut out);
        assert!(out.iter().all(|&p| p == pack(0, 0, 0, 120)));
    }

    #[test]
    fn a_circle_clears_its_corners_and_keeps_its_middle() {
        let s = two();
        let mut out = vec![0; 40 * 40];
        let opts = Options { shape: Shape::Circle, ..Options::default() };
        render(&s, &View::north_up(8.0, 8.0, 1.0), 40, 40, &opts, &mut out);
        assert_eq!(out[0], CLEAR);
        assert_eq!(out[39 * 40 + 39], CLEAR);
        assert_eq!(out[20 * 40 + 20], RED);
    }

    #[test]
    fn zoomed_out_reads_a_coarser_level_and_still_shows_both_chunks() {
        let s = two();
        let mut out = vec![0; 16 * 16];
        // 4 blocks per pixel: 64 blocks across, both chunks (32 blocks) are in view
        render(&s, &View::north_up(16.0, 8.0, 0.25), 16, 16, &Options::default(), &mut out);
        assert!(out.contains(&RED) && out.contains(&BLUE));
    }

    #[test]
    fn supersampling_blends_a_seam_between_two_colours() {
        let s = two();
        let mut plain = vec![0; 33 * 33];
        let mut smooth = vec![0; 33 * 33];
        // a view turned 45 degrees puts the seam on the diagonal, where supersampling mixes
        let v = View { x: 16.0, z: 8.0, scale: 1.0, up: (1.0, -1.0) };
        render(&s, &v, 33, 33, &Options::default(), &mut plain);
        render(&s, &v, 33, 33, &Options { supersample: true, ..Options::default() }, &mut smooth);
        let mixed = |o: &[Rgba]| o.iter().filter(|&&p| p != RED && p != BLUE && p != CLEAR).count();
        assert_eq!(mixed(&plain), 0);
        assert!(mixed(&smooth) > 10);
    }

    #[test]
    fn the_arrow_stays_inside_the_picture_and_marks_its_middle() {
        let mut out = vec![CLEAR; 20 * 20];
        let white = pack(255, 255, 255, 255);
        let black = pack(0, 0, 0, 255);
        draw_arrow(&mut out, 20, 20, &Arrow { x: 10.0, y: 10.0, angle: 0.0, size: 6.0, fill: white, edge: black });
        assert_eq!(out[10 * 20 + 10], white);
        // an arrow centred past the corner draws what fits and does not panic
        draw_arrow(&mut out, 20, 20, &Arrow { x: 0.0, y: 0.0, angle: 1.0, size: 8.0, fill: white, edge: white });
    }

    #[test]
    #[ignore = "timing: cargo test --release -- --ignored --nocapture"]
    fn timing_of_a_turning_minimap_and_a_full_screen_map() {
        let mut s = MapStore::new();
        for cz in -20..20 {
            for cx in -20..20 {
                let cols: Vec<Column> = (0..256)
                    .map(|i| Column {
                        height: 60 + ((i * 7 + cx * 3 + cz * 5) % 9) as i16,
                        color: pack(60 + (i % 90) as u8, 120, 60, 255),
                        water: false,
                    })
                    .collect();
                s.set_chunk(cx, cz, &cols);
            }
        }
        for (name, w, h, scale, ss) in [
            ("minimap 320x320 at 2 px/block", 320, 320, 2.0, false),
            ("minimap 320x320 at 2 px/block, 4 samples", 320, 320, 2.0, true),
            ("map 960x540 at 4 px/block", 960, 540, 4.0, false),
            ("map 960x540 at 1/8 px/block", 960, 540, 0.125, false),
        ] {
            let mut out = vec![0; w * h];
            // the minimap turns with the player; the big map keeps north up
            let v = if w == 320 { View::facing(5.5, -3.25, scale, 37.0) } else { View::north_up(5.5, -3.25, scale) };
            let t = std::time::Instant::now();
            for _ in 0..20 {
                render(&s, &v, w, h, &Options { supersample: ss, ..Options::default() }, &mut out);
            }
            println!("{name}: {:.2} ms per picture", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
        }
    }
}

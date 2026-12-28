//! How big the pictures are: the minimap's side from the screen, and the big map's texels from the textures' budget.

/// The most strips the big map is cut into (each strip is one texture of at most `max_side` across).
const MAX_STRIPS: usize = 4;

/// The minimap's side in GUI pixels, by the Size setting (0 to 3): a share of the GUI's height, so it stays as large
/// to the eye on a big screen as on a small one, never wider than a third of the screen, and as a texture never
/// longer than `max_side` physical pixels.
pub fn mini_side(choice: u32, gui: usize, (gui_w, gui_h): (f32, f32), max_side: usize) -> usize {
    let share = [0.26, 0.36, 0.46, 0.58][(choice as usize).min(3)];
    let room = max_side / gui.max(1);
    ((gui_h * share) as usize).min((gui_w / 3.0) as usize).min(room).max(64.min(room))
}

/// How the big map's picture is made for a screen of `gui_w` x `gui_h` GUI pixels at `gui` physical pixels each:
/// physical pixels per texel, the picture's size in texels, and the strips `(first column, width)` it is cut into.
/// Texels are as small as the budget (`room` texels in all) and the size limit allow.
pub fn map_layout(
    gui_w: f32,
    gui_h: f32,
    gui: usize,
    room: usize,
    max_side: usize,
) -> (usize, (usize, usize), Vec<(usize, usize)>) {
    let (pw, ph) = ((gui_w as usize * gui).max(1), (gui_h as usize * gui).max(1));
    let mut texel = 1;
    loop {
        let (tw, th) = ((pw / texel).max(1), (ph / texel).max(1));
        if th <= max_side && tw.div_ceil(max_side) <= MAX_STRIPS && tw * th <= room {
            let n = tw.div_ceil(max_side);
            let strips = (0..n).map(|i| (tw * i / n, tw * (i + 1) / n - tw * i / n)).collect();
            return (texel, (tw, th), strips);
        }
        texel += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_minimap_grows_with_the_screen_and_stays_in_its_limits() {
        // 2560x1080 at GUI scale 2: a 1280x540 GUI, medium is a bit over a third of its height
        assert_eq!(mini_side(1, 2, (1280.0, 540.0), 1024), 194);
        assert!(mini_side(0, 2, (1280.0, 540.0), 1024) < mini_side(3, 2, (1280.0, 540.0), 1024));
        // never wider than a third of a narrow screen, never longer than the texture allows, never tiny
        assert_eq!(mini_side(3, 1, (300.0, 600.0), 1024), 100);
        assert_eq!(mini_side(3, 4, (4000.0, 4000.0), 1024), 256);
        assert_eq!(mini_side(0, 2, (200.0, 100.0), 1024), 64);
    }

    #[test]
    fn the_map_picks_the_finest_texels_the_budget_allows() {
        let room = 850_000;
        // 1920x1080 at GUI scale 2 is 960x540 GUI: 2 pixels per texel, one texture
        let (texel, size, strips) = map_layout(960.0, 540.0, 2, room, 1024);
        assert_eq!((texel, size, strips), (2, (960, 540), vec![(0, 960)]));
        // a 21:9 screen needs two strips of at most 1024
        let (texel, size, strips) = map_layout(1280.0, 540.0, 2, room, 1024);
        assert_eq!((texel, size), (2, (1280, 540)));
        assert_eq!(strips, vec![(0, 640), (640, 640)]);
        // a wider one coarsens the texels instead of passing the budget
        let (texel, (w, h), _) = map_layout(1720.0, 720.0, 2, room, 1024);
        assert_eq!(texel, 3);
        assert!(w * h <= room);
    }

    #[test]
    fn strips_cover_the_picture_exactly() {
        let (_, (w, _), strips) = map_layout(1730.0, 540.0, 2, 2_000_000, 1024);
        assert_eq!(strips.iter().map(|s| s.1).sum::<usize>(), w);
        assert!(strips.windows(2).all(|p| p[0].0 + p[0].1 == p[1].0));
        assert!(strips.iter().all(|s| s.1 <= 1024));
    }
}

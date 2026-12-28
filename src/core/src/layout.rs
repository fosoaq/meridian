//! How big the minimap is: its side from the screen.

/// The minimap's side in GUI pixels, by the Size setting (0 to 3): a share of the GUI's height, so it stays as large
/// to the eye on a big screen as on a small one, never wider than a third of the screen, and as a texture never
/// longer than `max_side` physical pixels.
pub fn mini_side(choice: u32, gui: usize, (gui_w, gui_h): (f32, f32), max_side: usize) -> usize {
    let share = [0.26, 0.36, 0.46, 0.58][(choice as usize).min(3)];
    let room = max_side / gui.max(1);
    ((gui_h * share) as usize).min((gui_w / 3.0) as usize).min(room).max(64.min(room))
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
}

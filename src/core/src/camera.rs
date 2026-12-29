//! The big map's camera: a continuous zoom that eases and keep the point under the cursor still, dragging with a little
//! inertia, and a follow mode that glides back to the player. All in block and pixel units, with no game types.

use crate::view::View;

/// The zoom range, in GUI pixels per block.
pub const ZOOM_MIN: f64 = 1.0 / 16.0;
pub const ZOOM_MAX: f64 = 16.0;
/// What one wheel notch multiplies the zoom by: any zoom between the ends can be reached, none is a step.
pub const NOTCH: f64 = 1.22;

/// How quickly the zoom eases, per second (the picture covers ~63% of the way in `1 / EASE` seconds).
const EASE: f64 = 11.0;
/// Drag speed decays by this factor per second after release.
const FRICTION: f64 = 7.0;
/// Under this speed (blocks per second) inertia stops.
const STOP_SPEED: f64 = 0.5;

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub x: f64,
    pub z: f64,
    /// The scale drawn now (eases towards the zoom the player chose).
    pub scale: f64,
    target: f64,
    /// A point of the world held under a screen position while the zoom eases: `(world x, world z, screen x, screen y)`.
    anchor: Option<(f64, f64, f64, f64)>,
    velocity: (f64, f64),
    dragging: bool,
    pub follow: bool,
    /// A place the camera glides to, set by [`Camera::centre_on`].
    goto: Option<(f64, f64)>,
}

impl Camera {
    /// A camera over `(x, z)` at `scale` pixels per block, following the player.
    pub fn new(x: f64, z: f64, scale: f64) -> Camera {
        let scale = scale.clamp(ZOOM_MIN, ZOOM_MAX);
        Camera {
            x,
            z,
            scale,
            target: scale,
            anchor: None,
            velocity: (0.0, 0.0),
            dragging: false,
            follow: true,
            goto: None,
        }
    }

    pub fn view(&self) -> View {
        View::north_up(self.x, self.z, self.scale)
    }

    pub fn target_scale(&self) -> f64 {
        self.target
    }

    /// A wheel turn of `notches` (> 0 zooms in; a fraction for a smooth wheel or a trackpad) with the cursor at
    /// `(mx, my)` of a `w` x `h` picture: the block under the cursor stays under it.
    pub fn zoom(&mut self, notches: f64, mx: f64, my: f64, w: f64, h: f64) {
        let target = (self.target * NOTCH.powf(notches)).clamp(ZOOM_MIN, ZOOM_MAX);
        if target == self.target {
            return;
        }
        self.target = target;
        let (wx, wz) = self.view().to_world(mx, my, w, h);
        self.anchor = Some((wx, wz, mx, my));
        // zooming with the cursor means the player is looking at something: stop following
        self.follow = false;
    }

    /// A drag of `(dx, dy)` pixels: the map moves with the cursor.
    pub fn drag(&mut self, dx: f64, dy: f64, dt: f64) {
        self.dragging = true;
        self.follow = false;
        self.anchor = None;
        self.goto = None;
        let (bx, bz) = (-dx / self.scale, -dy / self.scale);
        self.x += bx;
        self.z += bz;
        if dt > 1e-4 {
            // a smoothed speed, so the throw on release follows the last few moves, not one jitter
            let (vx, vz) = (bx / dt, bz / dt);
            self.velocity = (self.velocity.0 * 0.6 + vx * 0.4, self.velocity.1 * 0.6 + vz * 0.4);
        }
    }

    /// The mouse button went up: the map keeps drifting with the speed it had.
    pub fn release(&mut self) {
        self.dragging = false;
    }

    /// Moves the camera by blocks (arrow keys).
    pub fn pan_blocks(&mut self, dx: f64, dz: f64) {
        self.goto = None;
        self.x += dx;
        self.z += dz;
        self.follow = false;
        self.anchor = None;
    }

    /// Glides the camera to `(x, z)` and stops following the player.
    pub fn centre_on(&mut self, x: f64, z: f64) {
        self.follow = false;
        self.velocity = (0.0, 0.0);
        self.anchor = None;
        self.goto = Some((x, z));
    }

    pub fn recentre(&mut self) {
        self.goto = None;
        self.follow = true;
        self.velocity = (0.0, 0.0);
        self.anchor = None;
    }

    /// Advances by `dt` seconds. `player` is where the player stands; `(w, h)` the picture's size.
    /// Returns whether anything moved (the picture must be drawn again).
    pub fn tick(&mut self, dt: f64, player: (f64, f64), _size: (f64, f64)) -> bool {
        let before = (self.x, self.z, self.scale);
        // zoom easing, in log space so in and out feel the same
        let goal = self.target.ln();
        let now = self.scale.ln();
        let k = 1.0 - (-EASE * dt).exp();
        let arrived = (goal - now).abs() < 0.002;
        self.scale = if arrived { self.target } else { (now + (goal - now) * k).exp() };
        if let Some((wx, wz, mx, my)) = self.anchor {
            // keep the anchored block under its screen position: x = wx - (mx - w/2) / scale (north up)
            let (w, h) = _size;
            self.x = wx - (mx - w / 2.0) / self.scale;
            self.z = wz - (my - h / 2.0) / self.scale;
            if arrived {
                self.anchor = None;
            }
        }
        if let Some((gx, gz)) = self.goto {
            let k = 1.0 - (-10.0 * dt).exp();
            self.x += (gx - self.x) * k;
            self.z += (gz - self.z) * k;
            if (gx - self.x).abs() < 0.05 && (gz - self.z).abs() < 0.05 {
                (self.x, self.z) = (gx, gz);
                self.goto = None;
            }
        } else if self.follow && !self.dragging {
            let k = 1.0 - (-10.0 * dt).exp();
            self.x += (player.0 - self.x) * k;
            self.z += (player.1 - self.z) * k;
            if (player.0 - self.x).abs() < 0.01 && (player.1 - self.z).abs() < 0.01 {
                self.x = player.0;
                self.z = player.1;
            }
        } else if !self.dragging {
            let speed = self.velocity.0.hypot(self.velocity.1);
            if speed > STOP_SPEED {
                self.x += self.velocity.0 * dt;
                self.z += self.velocity.1 * dt;
                let decay = (-FRICTION * dt).exp();
                self.velocity = (self.velocity.0 * decay, self.velocity.1 * decay);
            } else {
                self.velocity = (0.0, 0.0);
            }
        }
        before != (self.x, self.z, self.scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f64, f64) = (800.0, 600.0);

    fn settle(c: &mut Camera, player: (f64, f64)) {
        for _ in 0..600 {
            c.tick(1.0 / 60.0, player, SIZE);
        }
    }

    #[test]
    fn the_block_under_the_cursor_stays_put_through_a_zoom() {
        let mut c = Camera::new(100.0, 100.0, 1.0);
        c.follow = false;
        let (mx, my) = (600.0, 150.0);
        let before = c.view().to_world(mx, my, SIZE.0, SIZE.1);
        c.zoom(2.0, mx, my, SIZE.0, SIZE.1);
        for _ in 0..30 {
            c.tick(1.0 / 60.0, (0.0, 0.0), SIZE);
            let now = c.view().to_world(mx, my, SIZE.0, SIZE.1);
            assert!((now.0 - before.0).abs() < 1e-6 && (now.1 - before.1).abs() < 1e-6);
        }
        settle(&mut c, (0.0, 0.0));
        assert_eq!(c.scale, NOTCH * NOTCH);
    }

    #[test]
    fn zoom_stops_at_both_ends() {
        let mut c = Camera::new(0.0, 0.0, 1.0);
        c.zoom(100.0, 0.0, 0.0, SIZE.0, SIZE.1);
        settle(&mut c, (0.0, 0.0));
        assert_eq!(c.scale, ZOOM_MAX);
        c.zoom(-100.0, 0.0, 0.0, SIZE.0, SIZE.1);
        settle(&mut c, (0.0, 0.0));
        assert_eq!(c.scale, ZOOM_MIN);
    }

    #[test]
    fn dragging_moves_the_map_with_the_cursor_and_stops_following() {
        let mut c = Camera::new(0.0, 0.0, 1.0);
        c.drag(40.0, 0.0, 1.0 / 60.0); // cursor moved right: the world moves right, the camera left
        assert!(c.x < 0.0);
        assert!(!c.follow);
    }

    #[test]
    fn a_throw_drifts_and_then_stops() {
        let mut c = Camera::new(0.0, 0.0, 1.0);
        for _ in 0..5 {
            c.drag(30.0, 0.0, 1.0 / 60.0);
        }
        c.release();
        let at_release = c.x;
        for _ in 0..10 {
            c.tick(1.0 / 60.0, (0.0, 0.0), SIZE);
        }
        assert!(c.x < at_release, "keeps going the same way");
        settle(&mut c, (0.0, 0.0));
        let rest = c.x;
        settle(&mut c, (0.0, 0.0));
        assert_eq!(c.x, rest, "has stopped");
    }

    #[test]
    fn recentre_glides_to_the_player() {
        let mut c = Camera::new(500.0, 500.0, 1.0);
        c.pan_blocks(300.0, 0.0);
        c.recentre();
        settle(&mut c, (500.0, 500.0));
        assert_eq!((c.x, c.z), (500.0, 500.0));
    }

    #[test]
    fn centring_on_a_place_glides_there_and_stays() {
        let mut c = Camera::new(0.0, 0.0, 1.0);
        c.centre_on(400.0, -250.0);
        assert!(!c.follow);
        settle(&mut c, (0.0, 0.0));
        assert_eq!((c.x, c.z), (400.0, -250.0));
        // a drag takes the camera away from it
        let mut c = Camera::new(0.0, 0.0, 1.0);
        c.centre_on(400.0, 0.0);
        c.drag(10.0, 0.0, 1.0 / 60.0);
        c.release();
        settle(&mut c, (0.0, 0.0));
        assert!(c.x < 400.0);
    }

    #[test]
    fn following_tracks_a_moving_player() {
        let mut c = Camera::new(0.0, 0.0, 1.0);
        let mut p = (0.0, 0.0);
        for _ in 0..120 {
            p.0 += 0.3;
            c.tick(1.0 / 60.0, p, SIZE);
        }
        assert!((c.x - p.0).abs() < 2.0);
    }
}

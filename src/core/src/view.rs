//! Where the map is looking: a point of the world, how many pixels a block takes, and which way is up.

/// The shape the picture is cut to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Square,
    Circle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The world position (in blocks) the middle of the picture shows.
    pub x: f64,
    pub z: f64,
    /// Pixels per block. Under 1, a pixel is several blocks wide.
    pub scale: f64,
    /// The world direction (x, z; need not be unit) that points up on the picture. North is `(0, -1)`.
    pub up: (f64, f64),
}

impl View {
    pub fn north_up(x: f64, z: f64, scale: f64) -> View {
        View { x, z, scale, up: (0.0, -1.0) }
    }

    /// Up is where a player with this yaw (degrees; 0 faces south, 90 faces west) looks.
    pub fn facing(x: f64, z: f64, scale: f64, yaw_degrees: f64) -> View {
        let a = yaw_degrees.to_radians();
        View { x, z, scale, up: (-a.sin(), a.cos()) }
    }

    fn axes(&self) -> ((f64, f64), (f64, f64)) {
        let len = self.up.0.hypot(self.up.1);
        let (fx, fz) = if len > 1e-9 { (self.up.0 / len, self.up.1 / len) } else { (0.0, -1.0) };
        // right-hand side of "up" seen from above: for up = north (0, -1) this is east (1, 0)
        ((-fz, fx), (fx, fz))
    }

    /// The world position under picture pixel `(px, py)` (fractions allowed) of a `w` x `h` picture.
    pub fn to_world(&self, px: f64, py: f64, w: f64, h: f64) -> (f64, f64) {
        let ((rx, rz), (fx, fz)) = self.axes();
        let a = (px - w / 2.0) / self.scale;
        let b = -(py - h / 2.0) / self.scale;
        (self.x + a * rx + b * fx, self.z + a * rz + b * fz)
    }

    /// The picture position of a world position.
    pub fn to_screen(&self, wx: f64, wz: f64, w: f64, h: f64) -> (f64, f64) {
        let ((rx, rz), (fx, fz)) = self.axes();
        let (dx, dz) = (wx - self.x, wz - self.z);
        let a = dx * rx + dz * rz;
        let b = dx * fx + dz * fz;
        (w / 2.0 + a * self.scale, h / 2.0 - b * self.scale)
    }

    /// The mip level a picture at this scale reads: a pixel of level `l` covers `2^l` blocks.
    pub fn level(&self) -> usize {
        let blocks_per_pixel = 1.0 / self.scale;
        if blocks_per_pixel < 2.0 {
            0
        } else {
            (blocks_per_pixel.log2().floor() as usize).min(crate::store::LEVELS - 1)
        }
    }

    /// The `(unit step along a picture row, unit step down a picture column)` in world blocks per pixel.
    pub(crate) fn steps(&self) -> ((f64, f64), (f64, f64)) {
        let ((rx, rz), (fx, fz)) = self.axes();
        ((rx / self.scale, rz / self.scale), (-fx / self.scale, -fz / self.scale))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn north_up_puts_north_above_and_east_right() {
        let v = View::north_up(100.0, 200.0, 2.0);
        // 10 blocks north (z - 10) is 20 px above the middle; 10 blocks east is 20 px right
        assert!(close(v.to_screen(100.0, 190.0, 100.0, 100.0), (50.0, 30.0)));
        assert!(close(v.to_screen(110.0, 200.0, 100.0, 100.0), (70.0, 50.0)));
    }

    #[test]
    fn facing_east_turns_the_map_so_east_is_up() {
        // yaw -90 faces east in Minecraft
        let v = View::facing(0.0, 0.0, 1.0, -90.0);
        let (sx, sy) = v.to_screen(10.0, 0.0, 100.0, 100.0);
        assert!((sx - 50.0).abs() < 1e-9 && (sy - 40.0).abs() < 1e-9, "{sx} {sy}");
        // and north is then on the left of the player
        let (sx, _) = v.to_screen(0.0, -10.0, 100.0, 100.0);
        assert!(sx < 50.0);
    }

    #[test]
    fn world_and_screen_are_inverse_for_any_heading() {
        for yaw in [0.0, 33.0, 90.0, 179.0, -120.0] {
            let v = View::facing(12.5, -40.25, 3.0, yaw);
            let (wx, wz) = v.to_world(17.0, 63.0, 120.0, 90.0);
            let (px, py) = v.to_screen(wx, wz, 120.0, 90.0);
            assert!((px - 17.0).abs() < 1e-9 && (py - 63.0).abs() < 1e-9, "yaw {yaw}");
        }
    }

    #[test]
    fn level_follows_blocks_per_pixel() {
        assert_eq!(View::north_up(0.0, 0.0, 4.0).level(), 0);
        assert_eq!(View::north_up(0.0, 0.0, 1.0).level(), 0);
        assert_eq!(View::north_up(0.0, 0.0, 0.5).level(), 1);
        assert_eq!(View::north_up(0.0, 0.0, 0.25).level(), 2);
        assert_eq!(View::north_up(0.0, 0.0, 1.0 / 1000.0).level(), 4);
    }
}

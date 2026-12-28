//! The player's arrow, as triangles the game draws at the screen's own resolution: sharp at any GUI scale and any
//! zoom, and turned to any angle without a texture to resample.

pub type Point = [f32; 2];
pub type Triangle = [Point; 3];

/// The arrow's outline around its middle, pointing up, one unit from the middle to the tip.
const SHAPE: [Point; 4] = [[0.0, -1.0], [0.72, 0.8], [0.0, 0.42], [-0.72, 0.8]];

/// An arrow at `(x, y)` turned `angle` radians clockwise from pointing up, `size` from its middle to its tip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
    pub size: f32,
}

impl Pointer {
    /// Its corners, in order round it.
    pub fn corners(&self) -> [Point; 4] {
        let (s, c) = self.angle.sin_cos();
        SHAPE.map(|[px, py]| {
            let (x, y) = (px * self.size, py * self.size);
            [self.x + x * c - y * s, self.y + x * s + y * c]
        })
    }

    /// The arrow filled: two triangles, the tip to each wing and the notch between them.
    pub fn fill(&self) -> [Triangle; 2] {
        triangles(self.corners())
    }

    /// The arrow grown by `width` all round (its border, drawn under the fill).
    pub fn border(&self, width: f32) -> [Triangle; 2] {
        triangles(offset(&self.corners(), width))
    }
}

fn triangles([tip, right, notch, left]: [Point; 4]) -> [Triangle; 2] {
    [[tip, right, notch], [tip, notch, left]]
}

/// A polygon grown by `d` outward along every edge, corners mitred (a sharp corner's miter kept within `3 * d`).
pub fn offset(poly: &[Point; 4], d: f32) -> [Point; 4] {
    let n = poly.len();
    let area: f32 = (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    // the outward normal of an edge going along `e`, for this polygon's winding
    let normal = |e: Point| -> Point {
        let l = (e[0] * e[0] + e[1] * e[1]).sqrt().max(1e-6);
        let e = [e[0] / l, e[1] / l];
        if area > 0.0 { [e[1], -e[0]] } else { [-e[1], e[0]] }
    };
    std::array::from_fn(|i| {
        let (prev, cur, next) = (poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]);
        let n1 = normal([cur[0] - prev[0], cur[1] - prev[1]]);
        let n2 = normal([next[0] - cur[0], next[1] - cur[1]]);
        let k = 1.0 + n1[0] * n2[0] + n1[1] * n2[1];
        let mut m = if k > 1e-3 { [(n1[0] + n2[0]) / k, (n1[1] + n2[1]) / k] } else { n1 };
        let len = (m[0] * m[0] + m[1] * m[1]).sqrt();
        if len > 3.0 {
            m = [m[0] * 3.0 / len, m[1] * 3.0 / len];
        }
        [cur[0] + m[0] * d, cur[1] + m[1] * d]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Point, b: Point) -> bool {
        (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
    }

    #[test]
    fn pointing_up_the_tip_is_above_the_middle() {
        let p = Pointer { x: 10.0, y: 10.0, angle: 0.0, size: 5.0 };
        assert!(close(p.corners()[0], [10.0, 5.0]));
        // turned a quarter clockwise it points right
        let p = Pointer { angle: std::f32::consts::FRAC_PI_2, ..p };
        assert!(close(p.corners()[0], [15.0, 10.0]));
    }

    #[test]
    fn a_square_grows_by_the_width_on_every_side() {
        let sq = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let g = offset(&sq, 0.5);
        assert!(close(g[0], [-0.5, -0.5]) && close(g[2], [1.5, 1.5]), "{g:?}");
        // the same square wound the other way grows the same
        let back = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
        assert!(close(offset(&back, 0.5)[2], [1.5, 1.5]));
    }

    #[test]
    fn the_border_surrounds_the_fill() {
        let p = Pointer { x: 0.0, y: 0.0, angle: 0.7, size: 6.0 };
        let (fill, border) = (p.corners(), offset(&p.corners(), 1.0));
        for (f, b) in fill.iter().zip(border) {
            assert!(f[0].hypot(f[1]) < b[0].hypot(b[1]) + 1e-3, "{f:?} {b:?}");
        }
    }
}

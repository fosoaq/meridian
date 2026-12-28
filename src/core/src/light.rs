//! How the map lights its relief. Two lights: the sky, which reaches every block alike, shade included, and is a
//! little blue; and a low sun in the north-north-west, which lights a block by how squarely its slope faces it. A
//! step down to the south falls into the shade and a step up catches the sun, so every rise of the land draws a
//! line: the relief reads at a glance, even on gentle hills, without whole slopes going dark.
//!
//! Water lies over the ground as a coloured glass: its own colour (the game's water texture, tinted by the biome)
//! at the texture's opacity, and through the rest the floor, dimmer the deeper it lies.

use crate::color::{self, Rgba};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// What the sky gives every block, per channel: all the light a block in the shade gets.
    pub sky: [f32; 3],
    /// What the sun adds, per channel, to ground facing it squarely.
    pub sun: [f32; 3],
    /// The direction towards the sun: x east, y up, z south. Unit length.
    pub to_sun: [f32; 3],
    /// Ground this far under the surface level (in blocks, from `surface`) is this much darker, so valleys and
    /// river beds sit lower than the plains around them.
    pub low: f32,
    pub low_depth: f32,
    /// The height (one above the top block) of ground at sea level: not darkened.
    pub surface: f32,
    /// How much a floor shows through water: `through + (1 - through) * exp(-depth / clear)` of what the water lets
    /// through, so the shallows show their sand and the deep only a hint of the floor.
    pub through: f32,
    pub clear: f32,
}

impl Default for Light {
    fn default() -> Self {
        let to_sun = normalise([-0.5, 1.0, -1.0]);
        // flat ground is lit a little over its colour and slightly cool, the shade about half of that and bluer
        let flat = [1.05, 1.07, 1.10];
        let shade = [0.57, 0.61, 0.70];
        let sun = std::array::from_fn(|i| (flat[i] - shade[i]) / to_sun[1]);
        Light { sky: shade, sun, to_sun, low: 0.10, low_depth: 16.0, surface: 64.0, through: 0.25, clear: 7.0 }
    }
}

fn normalise(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / l)
}

impl Light {
    /// The light on a block that stands `rise_north` blocks above its northern neighbour and `rise_west` above its
    /// western one (negative: below), per channel.
    pub fn slope(&self, rise_north: i32, rise_west: i32) -> [f32; 3] {
        // the ground's normal from the two steps: up, leaning away from the side it rises from
        let (rn, rw) = (rise_north.clamp(-8, 8) as f32, rise_west.clamp(-8, 8) as f32);
        let n = [-rw, 1.0, -rn];
        let len = (rn * rn + rw * rw + 1.0).sqrt();
        let lit = ((n[0] * self.to_sun[0] + n[1] * self.to_sun[1] + n[2] * self.to_sun[2]) / len).max(0.0);
        std::array::from_fn(|i| self.sky[i] + self.sun[i] * lit)
    }

    /// How much darker ground at `height` is for lying low.
    pub fn lowness(&self, height: i32) -> f32 {
        let under = (self.surface - height as f32).clamp(0.0, self.low_depth);
        1.0 - self.low * under / self.low_depth
    }

    /// Ground of colour `c` at `height`, with those steps to its neighbours. Light past a colour's own brightness
    /// lifts a channel by less the brighter it already is, so snow and sand keep their relief instead of all going
    /// white.
    pub fn ground(&self, c: Rgba, height: i32, rise_north: i32, rise_west: i32) -> Rgba {
        let low = self.lowness(height);
        let k = self.slope(rise_north, rise_west);
        let [r, g, b] = color::rgb(c);
        let lit = |v: u8, k: f32| {
            let v = v as f32;
            let out = if k <= 1.0 { v * k } else { v * (1.0 + (k - 1.0) * (1.0 - v / 255.0) * 1.6) };
            (out * low + 0.5).clamp(0.0, 255.0) as u8
        };
        color::pack(lit(r, k[0]), lit(g, k[1]), lit(b, k[2]), color::alpha(c))
    }

    /// Water of colour `water` (its opacity in alpha) over lit ground `floor` `depth` blocks down.
    pub fn water(&self, floor: Rgba, water: Rgba, depth: u8) -> Rgba {
        let a = color::alpha(water) as f32 / 255.0;
        let through = (1.0 - a) * (self.through + (1.0 - self.through) * (-(depth as f32) / self.clear).exp());
        let [wr, wg, wb] = color::rgb(water);
        let [fr, fg, fb] = color::rgb(floor);
        let mix = |w: u8, f: u8| (w as f32 * a + f as f32 * through + 0.5).clamp(0.0, 255.0) as u8;
        color::pack(mix(wr, fr), mix(wg, fg), mix(wb, fb), 255)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::pack;

    fn lum(k: [f32; 3]) -> f32 {
        k.iter().sum::<f32>() / 3.0
    }

    #[test]
    fn a_step_down_to_the_south_is_in_the_shade_and_a_step_up_catches_the_sun() {
        let l = Light::default();
        let flat = lum(l.slope(0, 0));
        assert!((flat - 1.07).abs() < 0.01, "flat ground keeps about its colour: {flat}");
        assert!(lum(l.slope(1, 0)) > flat + 0.1, "facing the sun");
        let shade = lum(l.slope(-1, 0));
        assert!(shade < flat * 0.65, "facing away: {shade}");
        assert_eq!(l.slope(-1, 0), l.slope(-5, 0), "any step down to the south is the same shade");
    }

    #[test]
    fn east_and_west_steps_draw_fainter_lines_than_north_and_south() {
        let l = Light::default();
        let flat = lum(l.slope(0, 0));
        let east = flat - lum(l.slope(0, -1));
        let south = flat - lum(l.slope(-1, 0));
        assert!(east > 0.1 && east < south, "{east} {south}");
    }

    #[test]
    fn the_shade_is_bluer_than_the_sunlit_ground() {
        let k = Light::default().slope(-2, 0);
        assert!(k[2] > k[0]);
    }

    #[test]
    fn snow_keeps_its_relief_in_the_sun() {
        let l = Light::default();
        let snow = pack(245, 250, 252, 255);
        let lit = color::rgb(l.ground(snow, 70, 1, 0));
        let flat = color::rgb(l.ground(snow, 70, 0, 0));
        assert!(lit.iter().all(|&v| v < 255), "{lit:?}");
        assert!(lit[0] >= flat[0]);
    }

    #[test]
    fn low_ground_is_darker_down_to_a_floor() {
        let l = Light::default();
        assert_eq!(l.lowness(70), 1.0);
        assert!(l.lowness(55) < 1.0);
        assert_eq!(l.lowness(10), l.lowness(-40));
    }

    #[test]
    fn deep_water_hides_its_floor_and_shallow_water_shows_it() {
        let l = Light::default();
        let water = pack(40, 80, 160, 180);
        let (sand, gravel) = (pack(220, 210, 160, 255), pack(120, 115, 110, 255));
        // a block deep the two floors look clearly different; forty blocks deep they nearly match
        let diff = |d: u8| {
            let (a, b) = (color::rgb(l.water(sand, water, d)), color::rgb(l.water(gravel, water, d)));
            (0..3).map(|i| (a[i] as i32 - b[i] as i32).abs()).sum::<i32>()
        };
        assert!(diff(1) > 3 * diff(40), "{} {}", diff(1), diff(40));
        assert_eq!(color::alpha(l.water(sand, water, 3)), 255);
    }
}

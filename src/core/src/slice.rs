//! The map's layer for places with a roof (caves, the Nether): a slice of the world the player stands in. From the
//! top of a band a few blocks over the player's head, each column is read downwards: rock at the top is passed through
//! to the cavity under it, and the first thing seen below that is what the map shows. A column with no cavity within
//! [`THROUGH_ROCK`] blocks is solid there and stays unknown, so the map draws the rooms and tunnels, not the stone
//! round them. A column open at the top is followed down [`FALL`] blocks, to the floor of a cavern far below.

/// How far under the top of a band rock is passed through to look for a cavity.
pub const THROUGH_ROCK: i32 = 24;
/// How far under the top of a band the open air is followed down to a floor.
pub const FALL: i32 = 128;

/// What a block is, for reading a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cls {
    /// Air, or anything looked through.
    Air,
    /// Seen from above and stopping the walk: stone, ore, lava.
    Rock,
    Water,
}

/// What a column showed: the Y of the first block seen, of the ground under it (the same for rock; the floor under
/// water), and of the floor when the first block is water.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub top: i32,
    pub ground: i32,
    pub floor: Option<i32>,
}

/// The top Y of the band for a player whose head is in block `head`: three to zero blocks over it, in steps of four.
pub fn band_top(head: i32) -> i32 {
    (head + 1).div_euclid(4) * 4 + 3
}

/// Whether the player at `head` is still well inside the band `top` (so a jump or a step does not change bands).
pub fn band_holds(top: i32, head: i32) -> bool {
    (top - 9..top).contains(&head)
}

/// Reads one column from `top`, `at` giving what block is at each Y: rock is passed through for `through_rock`
/// blocks, then air is followed for `fall` blocks under `top`. `None` when there is no cavity or no ground in reach.
pub fn find(top: i32, through_rock: i32, fall: i32, at: impl Fn(i32) -> Cls) -> Option<Found> {
    let (rock_bottom, bottom) = (top - through_rock, top - fall);
    let mut y = top;
    while at(y) == Cls::Rock {
        y -= 1;
        if y < rock_bottom {
            return None;
        }
    }
    while at(y) == Cls::Air {
        y -= 1;
        if y < bottom {
            return None;
        }
    }
    if at(y) == Cls::Rock {
        return Some(Found { top: y, ground: y, floor: None });
    }
    let mut floor = y;
    while at(floor) != Cls::Rock {
        floor -= 1;
        if floor < bottom {
            return None;
        }
    }
    Some(Found { top: y, ground: floor, floor: Some(floor) })
}

/// Whether a block of this name is a roof over a player's head: something that shuts a place in. Foliage (leaves,
/// vines, branches and trunks, nests), water and what light passes through are not, so the shade of a tree or a swim
/// under the surface is not a cave. `name` is a block state as text, properties and all.
pub fn is_roof(name: &str) -> bool {
    let id = name.split('[').next().unwrap_or(name);
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    if id.ends_with("air") || id.is_empty() {
        return false;
    }
    const SOFT: [&str; 17] = [
        "leaves",
        "vine",
        "_log",
        "_wood",
        "_stem",
        "hyphae",
        "roots",
        "hanging_moss",
        "bamboo",
        "cobweb",
        "glass",
        "bee_nest",
        "beehive",
        "water",
        "bubble_column",
        "kelp",
        "seagrass",
    ];
    !(SOFT.iter().any(|s| id.contains(s)) || id == "snow" || id == "light" || id == "barrier")
}

/// Turns a flickering "is there a roof" into a steady "underground": the answer changes only after `after` ticks in
/// a row of the other state.
#[derive(Clone, Copy, Debug, Default)]
pub struct Settle {
    covered: u32,
    open: u32,
    under: bool,
}

impl Settle {
    /// What the last tick decided.
    pub fn is_under(&self) -> bool {
        self.under
    }

    /// One tick: whether the player is under a roof now. Returns whether the map should be a slice.
    pub fn step(&mut self, covered: bool, after: u32) -> bool {
        if covered {
            (self.covered, self.open) = (self.covered + 1, 0);
        } else {
            (self.open, self.covered) = (self.open + 1, 0);
        }
        if self.covered >= after {
            self.under = true;
        } else if self.open >= after {
            self.under = false;
        }
        self.under
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Cls::{Air, Rock, Water};

    /// A column from its blocks at `top`, `top - 1`, ... (rock below the list).
    fn column(blocks: &[Cls]) -> impl Fn(i32) -> Cls + '_ {
        move |y| blocks.get((20 - y) as usize).copied().unwrap_or(Rock)
    }

    #[test]
    fn open_air_shows_the_floor() {
        let c = [Air, Air, Air, Rock, Rock];
        assert_eq!(find(20, 20, 20, column(&c)), Some(Found { top: 17, ground: 17, floor: None }));
    }

    #[test]
    fn a_roof_is_passed_through_to_the_room_under_it() {
        // rock, rock, air, air, floor
        let c = [Rock, Rock, Air, Air, Rock, Rock];
        assert_eq!(find(20, 20, 20, column(&c)), Some(Found { top: 16, ground: 16, floor: None }));
    }

    #[test]
    fn rock_all_the_way_is_unknown() {
        assert_eq!(find(20, 20, 20, |_| Rock), None);
        assert_eq!(find(20, 2, 20, |_| Rock), None);
    }

    #[test]
    fn water_shows_its_floor_beneath() {
        let c = [Air, Water, Water, Water, Rock];
        assert_eq!(find(20, 20, 20, column(&c)), Some(Found { top: 19, ground: 16, floor: Some(16) }));
    }

    #[test]
    fn a_cavity_deeper_than_the_reach_is_not_shown() {
        let c = [Rock, Rock, Rock, Air, Air, Rock];
        assert_eq!(find(20, 2, 20, column(&c)), None);
        assert!(find(20, 3, 20, column(&c)).is_some());
    }

    #[test]
    fn open_air_is_followed_far_down() {
        let mut c = vec![Air; 60];
        c.push(Rock);
        assert_eq!(find(70, 2, 100, column_from(70, &c)), Some(Found { top: 10, ground: 10, floor: None }));
        assert_eq!(find(70, 2, 50, column_from(70, &c)), None);
    }

    fn column_from(top: i32, blocks: &[Cls]) -> impl Fn(i32) -> Cls + '_ {
        move |y| blocks.get((top - y) as usize).copied().unwrap_or(Rock)
    }

    #[test]
    fn bands_keep_the_player_inside() {
        for head in -70..320 {
            let top = band_top(head);
            assert!(band_holds(top, head), "{head} {top}");
            assert!(top - head >= 1 && top - head <= 4);
        }
        assert_eq!(band_top(71), 75);
        assert!(band_holds(75, 66) && !band_holds(75, 75) && !band_holds(75, 65));
    }

    #[test]
    fn foliage_and_water_are_no_roof() {
        for n in [
            "minecraft:oak_leaves[distance=3,persistent=false,waterlogged=false]",
            "minecraft:cherry_leaves",
            "minecraft:jungle_log[axis=y]",
            "minecraft:dark_oak_wood",
            "minecraft:vine[north=true]",
            "minecraft:water[level=0]",
            "minecraft:air",
            "minecraft:cave_air",
            "minecraft:glass",
            "minecraft:snow[layers=2]",
            "minecraft:bee_nest[facing=north]",
            "minecraft:mangrove_roots",
        ] {
            assert!(!is_roof(n), "{n}");
        }
    }

    #[test]
    fn rock_and_planks_are_a_roof() {
        for n in [
            "minecraft:stone",
            "minecraft:deepslate",
            "minecraft:dirt",
            "minecraft:oak_planks",
            "minecraft:bedrock",
            "minecraft:oak_slab[type=top]",
            "minecraft:snow_block",
            "minecraft:ice",
        ] {
            assert!(is_roof(n), "{n}");
        }
    }

    #[test]
    fn the_layer_changes_only_after_a_steady_spell() {
        let mut s = Settle::default();
        // the shade of a tree never counts
        assert!((0..200).all(|_| !s.step(false, 20)));
        // a short dip under a roof does not flip it
        assert!((0..19).all(|_| !s.step(true, 20)));
        assert!(!s.step(false, 20));
        assert!((0..19).all(|_| !s.step(true, 20)));
        assert!(s.step(true, 20));
        // and a short step into the open does not flip it back
        assert!((0..19).all(|_| s.step(false, 20)));
        assert!(s.step(true, 20));
        assert!((0..19).all(|_| s.step(false, 20)));
        assert!(!s.step(false, 20));
    }
}

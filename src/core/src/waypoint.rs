//! Waypoints: named, coloured places a player keeps in one dimension of one world, grouped so a whole group can be
//! hidden at once. The book is plain data with a small text file format; where the marks show on the screen is the
//! game side's, but the arithmetic of the minimap's rim lives here, where it is tested.

/// The colours a waypoint can have (opaque ARGB): the sixteen dyes' tones, brighter than the dyes themselves so they
/// read on a dark map.
pub const COLORS: [u32; 16] = [
    0xFFF2F2F2, 0xFFF08A24, 0xFFE05CC8, 0xFF5DB5F0, 0xFFF2D83A, 0xFF8AD62E, 0xFFF08CB0, 0xFF8A8F96, 0xFFB4B8BE,
    0xFF2EB5B5, 0xFFA05CE0, 0xFF4A6CF0, 0xFFA8734A, 0xFF4EB04E, 0xFFE04848, 0xFF3A3D44,
];

/// The group deaths go to, and how many deaths are kept.
pub const DEATH_GROUP: &str = "Deaths";
pub const DEATHS_KEPT: usize = 5;

const NAME_MAX: usize = 32;
const GROUP_MAX: usize = 24;
const HEADER: &str = "meridian-waypoints 1";

#[derive(Clone, Debug, PartialEq)]
pub struct Waypoint {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// An index into [`COLORS`].
    pub color: u8,
    /// Its group; empty is the ungrouped ones.
    pub group: String,
    pub hidden: bool,
    /// Also shown in the other dimension of the pair (Overworld and Nether), at eight times or an eighth of its
    /// coordinates: for finding a way through a portal tunnel.
    pub linked: bool,
}

impl Waypoint {
    pub fn new(name: &str, [x, y, z]: [i32; 3], color: u8, group: &str) -> Waypoint {
        Waypoint {
            name: clean(name, NAME_MAX),
            x,
            y,
            z,
            color: color % COLORS.len() as u8,
            group: clean(group, GROUP_MAX),
            hidden: false,
            linked: false,
        }
    }

    /// This waypoint as it stands in the other dimension of the pair, `factor` times its coordinates (see
    /// [`crossing`]); its height stays.
    pub fn crossed(&self, factor: f64) -> Waypoint {
        let at = |v: i32| (v as f64 * factor).floor() as i32;
        Waypoint { x: at(self.x), z: at(self.z), ..self.clone() }
    }

    pub fn argb(&self) -> u32 {
        COLORS[self.color as usize % COLORS.len()]
    }

    /// The letter shown in its badge: the name's first letter or digit, upper case.
    pub fn initial(&self) -> char {
        self.name.chars().find(|c| c.is_alphanumeric()).map_or('•', |c| c.to_uppercase().next().unwrap_or(c))
    }

    /// Its distance in blocks along the ground from `(x, z)`.
    pub fn distance(&self, x: f64, z: f64) -> f64 {
        ((self.x as f64 + 0.5 - x).powi(2) + (self.z as f64 + 0.5 - z).powi(2)).sqrt()
    }
}

/// A name or group as typed: control characters out, ends trimmed, cut to `max` characters.
pub fn clean(text: &str, max: usize) -> String {
    let s: String = text.chars().filter(|c| !c.is_control()).collect();
    s.trim().chars().take(max).collect()
}

/// The overworld and the Nether: the pair whose coordinates relate by eight.
pub const OVERWORLD: &str = "minecraft:overworld";
pub const NETHER: &str = "minecraft:the_nether";

/// The dimension a mark of `from` is also shown in, and by how much its coordinates are multiplied there.
pub fn crossing(from: &str) -> Option<(&'static str, f64)> {
    match from {
        OVERWORLD => Some((NETHER, 0.125)),
        NETHER => Some((OVERWORLD, 8.0)),
        _ => None,
    }
}

/// A distance as the screen shows it: `42 m`, `1.3 km`.
pub fn distance_label(blocks: f64) -> String {
    if blocks < 1000.0 { format!("{} m", blocks.round() as i64) } else { format!("{:.1} km", blocks / 1000.0) }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Book {
    marks: Vec<Waypoint>,
    hidden_groups: Vec<String>,
}

impl Book {
    pub fn marks(&self) -> &[Waypoint] {
        &self.marks
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    pub fn add(&mut self, mark: Waypoint) -> usize {
        self.marks.push(mark);
        self.marks.len() - 1
    }

    pub fn remove(&mut self, index: usize) -> Option<Waypoint> {
        (index < self.marks.len()).then(|| self.marks.remove(index))
    }

    pub fn replace(&mut self, index: usize, mark: Waypoint) -> bool {
        match self.marks.get_mut(index) {
            Some(slot) => {
                *slot = mark;
                true
            }
            None => false,
        }
    }

    pub fn set_hidden(&mut self, index: usize, hidden: bool) {
        if let Some(m) = self.marks.get_mut(index) {
            m.hidden = hidden;
        }
    }

    /// The first waypoint called `name`, letters of any case alike.
    pub fn find(&self, name: &str) -> Option<usize> {
        let want = name.trim().to_lowercase();
        self.marks.iter().position(|m| m.name.to_lowercase() == want)
    }

    /// `base`, or `base 2`, `base 3`… when that name is taken.
    pub fn free_name(&self, base: &str) -> String {
        let base = clean(base, NAME_MAX - 4);
        let base = if base.is_empty() { "Waypoint".to_owned() } else { base };
        if self.find(&base).is_none() {
            return base;
        }
        (2..).map(|n| format!("{base} {n}")).find(|name| self.find(name).is_none()).unwrap_or(base)
    }

    /// The groups in use, the ungrouped (empty) first, then by name.
    pub fn groups(&self) -> Vec<String> {
        let mut groups: Vec<String> = self.marks.iter().map(|m| m.group.clone()).collect();
        groups.sort_by_key(|g| (!g.is_empty(), g.to_lowercase()));
        groups.dedup();
        groups
    }

    pub fn group_hidden(&self, group: &str) -> bool {
        self.hidden_groups.iter().any(|g| g == group)
    }

    pub fn set_group_hidden(&mut self, group: &str, hidden: bool) {
        self.hidden_groups.retain(|g| g != group);
        if hidden {
            self.hidden_groups.push(group.to_owned());
        }
    }

    /// Whether the waypoint at `index` is to be shown: neither it nor its group is hidden.
    pub fn shown(&self, index: usize) -> bool {
        self.marks.get(index).is_some_and(|m| !m.hidden && !self.group_hidden(&m.group))
    }

    /// Notes a death at `at`: a waypoint in the group of deaths, the oldest dropped past [`DEATHS_KEPT`].
    pub fn add_death(&mut self, at: [i32; 3], color: u8) {
        let name = self.free_name("Death");
        self.add(Waypoint::new(&name, at, color, DEATH_GROUP));
        let deaths: Vec<usize> =
            self.marks.iter().enumerate().filter(|(_, m)| m.group == DEATH_GROUP).map(|(i, _)| i).collect();
        for i in deaths.iter().take(deaths.len().saturating_sub(DEATHS_KEPT)).rev() {
            self.marks.remove(*i);
        }
    }

    pub fn encode(&self) -> String {
        let mut out = String::from(HEADER);
        out.push('\n');
        for g in &self.hidden_groups {
            out.push_str(&format!("hide\t{}\n", escape(g)));
        }
        for m in &self.marks {
            out.push_str(&format!(
                "wp\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                escape(&m.name),
                m.x,
                m.y,
                m.z,
                m.color,
                escape(&m.group),
                m.hidden as u8,
                m.linked as u8
            ));
        }
        out
    }

    /// A book read from `text`: `None` when it is not a book of this format, lines it cannot read are skipped.
    pub fn decode(text: &str) -> Option<Book> {
        let mut lines = text.lines();
        if lines.next()?.trim() != HEADER {
            return None;
        }
        let mut book = Book::default();
        for line in lines {
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["hide", group] => book.set_group_hidden(&unescape(group), true),
                ["wp", name, x, y, z, color, group, hidden, rest @ ..] => {
                    let (Ok(x), Ok(y), Ok(z), Ok(color)) = (x.parse(), y.parse(), z.parse(), color.parse()) else {
                        continue;
                    };
                    let mut mark = Waypoint::new(&unescape(name), [x, y, z], color, &unescape(group));
                    mark.hidden = *hidden == "1";
                    mark.linked = rest.first() == Some(&"1");
                    book.add(mark);
                }
                _ => {}
            }
        }
        Some(book)
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// A world offset `(dx, dz)` (east, south) as an offset on a minimap that turns with the player: `heading` is the
/// angle in radians the map is turned by (`-(yaw + 180)` degrees for a map that shows the player's view upward, `0`
/// for north up). The scale is the caller's.
pub fn turn(dx: f32, dz: f32, heading: f32) -> [f32; 2] {
    let (s, c) = heading.sin_cos();
    [dx * c - dz * s, dx * s + dz * c]
}

/// Where a waypoint at `(dx, dy)` from the minimap's middle is drawn on a minimap of half-side `half`: the same
/// place when it is inside the map's outline (less `margin`), else on the rim in its direction. Also whether it was
/// inside.
pub fn on_minimap(dx: f32, dy: f32, half: f32, circle: bool, margin: f32) -> ([f32; 2], bool) {
    let reach = (half - margin).max(1.0);
    let far = if circle { (dx * dx + dy * dy).sqrt() } else { dx.abs().max(dy.abs()) };
    if far <= reach {
        return ([dx, dy], true);
    }
    let k = reach / far;
    ([dx * k, dy * k], false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(name: &str, group: &str) -> Waypoint {
        Waypoint::new(name, [1, 64, -3], 2, group)
    }

    #[test]
    fn names_are_cleaned_and_cut() {
        assert_eq!(clean("  Home\tbase \n", 32), "Homebase");
        assert_eq!(clean(&"x".repeat(100), 32).len(), 32);
        assert_eq!(Waypoint::new("", [0; 3], 99, "").color, 99 % 16);
    }

    #[test]
    fn the_initial_is_the_first_letter() {
        assert_eq!(mark("  mine 2", "").initial(), 'M');
        assert_eq!(mark("--", "").initial(), '•');
    }

    #[test]
    fn a_free_name_counts_up() {
        let mut b = Book::default();
        assert_eq!(b.free_name("Base"), "Base");
        b.add(mark("Base", ""));
        assert_eq!(b.free_name("base"), "base 2");
        b.add(mark("base 2", ""));
        assert_eq!(b.free_name("Base"), "Base 3");
        assert_eq!(b.free_name("  "), "Waypoint");
    }

    #[test]
    fn groups_hide_their_marks() {
        let mut b = Book::default();
        b.add(mark("a", ""));
        let g = b.add(mark("b", "Mines"));
        b.add(mark("c", "Farms"));
        assert_eq!(b.groups(), ["", "Farms", "Mines"]);
        assert!(b.shown(g));
        b.set_group_hidden("Mines", true);
        assert!(!b.shown(g));
        assert!(b.shown(0));
        b.set_group_hidden("Mines", false);
        b.set_hidden(g, true);
        assert!(!b.shown(g));
        assert!(!b.shown(99));
    }

    #[test]
    fn deaths_keep_only_the_latest() {
        let mut b = Book::default();
        b.add(mark("Home", ""));
        for i in 0..8 {
            b.add_death([i, 70, 0], 14);
        }
        let deaths: Vec<_> = b.marks().iter().filter(|m| m.group == DEATH_GROUP).collect();
        assert_eq!(deaths.len(), DEATHS_KEPT);
        assert_eq!(deaths.last().unwrap().x, 7);
        assert_eq!(deaths[0].x, 3);
        assert!(b.find("Home").is_some());
    }

    #[test]
    fn the_file_round_trips() {
        let mut b = Book::default();
        b.add(Waypoint::new("Tab\there \\ back", [10, -5, 300], 7, "Far\nplaces"));
        let hidden = b.add(mark("Quiet", ""));
        b.set_hidden(hidden, true);
        let mut linked = mark("Route", "");
        linked.linked = true;
        b.add(linked);
        b.set_group_hidden("Far\nplaces", true);
        let text = b.encode();
        assert_eq!(text.lines().count(), 1 + 1 + 3);
        assert_eq!(Book::decode(&text), Some(b));
    }

    #[test]
    fn a_damaged_file_loses_only_its_bad_lines() {
        let text =
            format!("{HEADER}\nwp\tA\t1\t2\t3\t4\t\t0\nwp\tB\tx\t2\t3\t4\t\t0\nnonsense\nwp\tC\t5\t6\t7\t8\tG\t1\n");
        let b = Book::decode(&text).unwrap();
        let names: Vec<_> = b.marks().iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["A", "C"]);
        assert!(b.marks()[1].hidden);
        assert_eq!(Book::decode("something else\n"), None);
        assert_eq!(Book::decode(""), None);
    }

    #[test]
    fn a_mark_crosses_to_the_other_dimension() {
        let (to, k) = crossing(OVERWORLD).unwrap();
        assert_eq!((to, k), (NETHER, 0.125));
        let m = Waypoint::new("Base", [803, 64, -1600], 1, "");
        let there = m.crossed(k);
        assert_eq!((there.x, there.y, there.z), (100, 64, -200));
        // negative coordinates round down, as the game's own block coordinates do
        assert_eq!(Waypoint::new("a", [-1, 0, -9], 0, "").crossed(0.125).x, -1);
        assert_eq!(Waypoint::new("a", [-1, 0, -9], 0, "").crossed(0.125).z, -2);
        let back = there.crossed(crossing(NETHER).unwrap().1);
        assert_eq!((back.x, back.z), (800, -1600));
        assert_eq!(crossing("minecraft:the_end"), None);
        assert_eq!(back.name, "Base");
    }

    #[test]
    fn distances_read_short() {
        assert_eq!(distance_label(0.4), "0 m");
        assert_eq!(distance_label(999.4), "999 m");
        assert_eq!(distance_label(1260.0), "1.3 km");
        let m = Waypoint::new("a", [3, 0, 4], 0, "");
        assert!((m.distance(-0.0 + 0.5, 0.5) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn north_turns_with_the_view() {
        // facing south (yaw 0): north is behind, so a mark to the north is drawn below the middle
        let a = (0.0f32 + 180.0).to_radians();
        let [x, y] = turn(0.0, -10.0, -a);
        assert!(x.abs() < 1e-4 && (y - 10.0).abs() < 1e-4, "{x} {y}");
        // facing north (yaw 180): the map is as drawn, north up
        let a = (180.0f32 + 180.0).to_radians();
        let [x, y] = turn(0.0, -10.0, -a);
        assert!(x.abs() < 1e-4 && (y + 10.0).abs() < 1e-4, "{x} {y}");
        // facing west (yaw 90): east is behind, drawn below
        let a = (90.0f32 + 180.0).to_radians();
        let [x, y] = turn(10.0, 0.0, -a);
        assert!(x.abs() < 1e-4 && (y - 10.0).abs() < 1e-4, "{x} {y}");
    }

    #[test]
    fn a_far_mark_sits_on_the_rim() {
        let (p, inside) = on_minimap(3.0, 4.0, 50.0, true, 5.0);
        assert!(inside);
        assert_eq!(p, [3.0, 4.0]);
        let (p, inside) = on_minimap(90.0, 120.0, 50.0, true, 5.0);
        assert!(!inside);
        assert!(((p[0] * p[0] + p[1] * p[1]).sqrt() - 45.0).abs() < 1e-3);
        assert!((p[1] / p[0] - 120.0 / 90.0).abs() < 1e-4);
        // a square map clamps to its edge, a corner direction to the corner
        let (p, inside) = on_minimap(100.0, 100.0, 50.0, false, 5.0);
        assert!(!inside);
        assert_eq!(p, [45.0, 45.0]);
        let (p, _) = on_minimap(-40.0, 60.0, 50.0, false, 5.0);
        assert!((p[1] - 45.0).abs() < 1e-4 && p[0] < 0.0);
    }
}

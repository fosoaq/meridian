//! The radar: the players and mobs the client holds, as marks on the maps. The game side says what each one is and
//! where it stood at the last two ticks; this decides which are drawn, where between the ticks, how faded and in what
//! order.

/// What an entity is to the radar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// An animal, a villager, a golem: any living thing that is neither a player nor an enemy.
    Friendly,
    /// A monster.
    Hostile,
    Player,
}

/// Which kinds are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filter {
    pub players: bool,
    pub hostile: bool,
    pub friendly: bool,
}

impl Filter {
    pub fn wants(self, kind: Kind) -> bool {
        match kind {
            Kind::Player => self.players,
            Kind::Hostile => self.hostile,
            Kind::Friendly => self.friendly,
        }
    }

    pub fn any(self) -> bool {
        self.players || self.hostile || self.friendly
    }
}

/// What an entity of type `id` is, or `None` for one the radar leaves out. `enemy` and `living` (a type that has
/// health: not a boat, an item or an arrow) are the game's own answers for its type.
pub fn classify(id: &str, enemy: bool, living: bool) -> Option<Kind> {
    match id {
        "minecraft:player" => Some(Kind::Player),
        // furniture to a player, whatever the game makes of them
        "minecraft:armor_stand" | "minecraft:mannequin" => None,
        _ if enemy => Some(Kind::Hostile),
        _ if living => Some(Kind::Friendly),
        _ => None,
    }
}

/// Mobs drawn at once, at most: the nearest ones. A mob farm holds thousands. Players are always drawn.
pub const MOBS: usize = 200;

/// Up to this many blocks above or below the player a mark is drawn in full.
const LEVEL: f64 = 4.0;
/// This far above or below, and further, it is at its faintest.
const FAR: f64 = 24.0;
const FAINTEST: u32 = 0x60;

/// How opaque the mark of an entity `dy` blocks above (or below) the player is, 0 to 255.
pub fn alpha(dy: f64) -> u32 {
    let t = ((dy.abs() - LEVEL) / (FAR - LEVEL)).clamp(0.0, 1.0);
    255 - (t * f64::from(255 - FAINTEST)).round() as u32
}

/// An entity's feet at the start of the current tick and now, `partial` of a tick on.
pub fn between(previous: [f64; 3], now: [f64; 3], partial: f64) -> [f64; 3] {
    let t = partial.clamp(0.0, 1.0);
    std::array::from_fn(|i| previous[i] + (now[i] - previous[i]) * t)
}

/// The indices of `list` to keep, in the order to draw them: every player and the [`MOBS`] mobs nearest `centre`;
/// friendly mobs first, then enemies, then players, so what matters most lies on top.
pub fn select(list: &[(Kind, [f64; 3])], centre: [f64; 3]) -> Vec<usize> {
    let far = |i: usize| (0..3).map(|a| (list[i].1[a] - centre[a]).powi(2)).sum::<f64>();
    let (players, mut mobs): (Vec<usize>, Vec<usize>) = (0..list.len()).partition(|&i| list[i].0 == Kind::Player);
    mobs.sort_by(|&a, &b| far(a).total_cmp(&far(b)));
    mobs.truncate(MOBS);
    mobs.extend(players);
    // within a kind the nearest last, over the others
    mobs.sort_by(|&a, &b| list[a].0.cmp(&list[b].0).then_with(|| far(b).total_cmp(&far(a))));
    mobs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players_enemies_and_the_rest_are_told_apart() {
        assert_eq!(classify("minecraft:player", false, true), Some(Kind::Player));
        assert_eq!(classify("minecraft:zombie", true, true), Some(Kind::Hostile));
        assert_eq!(classify("minecraft:iron_golem", false, true), Some(Kind::Friendly));
        assert_eq!(classify("minecraft:armor_stand", false, true), None);
        assert_eq!(classify("minecraft:mannequin", false, true), None);
        assert_eq!(classify("minecraft:item", false, false), None);
    }

    #[test]
    fn a_kind_turned_off_is_not_wanted() {
        let f = Filter { players: true, hostile: false, friendly: false };
        assert!(f.wants(Kind::Player) && !f.wants(Kind::Hostile) && !f.wants(Kind::Friendly) && f.any());
        assert!(!Filter { players: false, ..f }.any());
    }

    #[test]
    fn height_fades_a_mark_down_to_a_floor() {
        assert_eq!(alpha(0.0), 255);
        assert_eq!(alpha(-4.0), 255);
        assert!(alpha(14.0) < 255 && alpha(14.0) > FAINTEST);
        assert_eq!(alpha(14.0), alpha(-14.0));
        assert_eq!(alpha(24.0), FAINTEST);
        assert_eq!(alpha(-300.0), FAINTEST);
    }

    #[test]
    fn a_mark_moves_between_the_ticks_and_not_past_them() {
        let (a, b) = ([0.0, 64.0, 0.0], [1.0, 64.0, -2.0]);
        assert_eq!(between(a, b, 0.5), [0.5, 64.0, -1.0]);
        assert_eq!(between(a, b, 3.0), b);
        assert_eq!(between(a, b, -1.0), a);
    }

    #[test]
    fn players_lie_on_top_and_are_never_dropped() {
        let at = |x: f64| [x, 0.0, 0.0];
        let list =
            [(Kind::Player, at(900.0)), (Kind::Hostile, at(5.0)), (Kind::Friendly, at(1.0)), (Kind::Hostile, at(2.0))];
        assert_eq!(select(&list, at(0.0)), vec![2, 1, 3, 0]);
        let mut crowd: Vec<(Kind, [f64; 3])> = (0..MOBS + 50).map(|i| (Kind::Friendly, at(i as f64))).collect();
        crowd.push((Kind::Player, at(10_000.0)));
        let kept = select(&crowd, at(0.0));
        assert_eq!(kept.len(), MOBS + 1);
        assert_eq!(*kept.last().unwrap(), MOBS + 50, "the far player stays");
        assert!(!kept.contains(&MOBS), "the far mobs go");
    }
}

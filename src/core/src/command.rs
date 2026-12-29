//! The chat command for waypoints, `/wp` (or `/waypoints`): what a typed line means. Running it is the game side's.
//!
//! ```text
//! /wp add [name] [x y z]     a waypoint here, or at the coordinates
//! /wp remove <name>
//! /wp list
//! /wp show <name or group>   /wp hide <name or group>
//! /wp link <name>            also show it across the portal (and /wp unlink <name>)
//! ```

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Help,
    List,
    Add {
        name: String,
        at: Option<[i32; 3]>,
    },
    Remove(String),
    /// Show or hide a waypoint, or a whole group when no waypoint has that name.
    Visible {
        name: String,
        shown: bool,
    },
    Link {
        name: String,
        linked: bool,
    },
}

/// What a typed line is: `None` when it is not for waypoints, `Some(Err(()))` when it is but cannot be understood.
pub fn parse(line: &str) -> Option<Result<Command, ()>> {
    let mut words = line.split_whitespace();
    let head = words.next()?.to_lowercase();
    if head != "waypoint" && head != "wp" && head != "waypoints" {
        return None;
    }
    let verb = words.next().map(str::to_lowercase);
    let rest: Vec<&str> = words.collect();
    let name = rest.join(" ");
    let named = |make: fn(String) -> Command| if name.is_empty() { Err(()) } else { Ok(make(name.clone())) };
    Some(match verb.as_deref() {
        None | Some("help") => Ok(Command::Help),
        Some("list") => Ok(Command::List),
        Some("add" | "new" | "set") => Ok(add(&rest)),
        Some("remove" | "delete" | "del") => named(Command::Remove),
        Some("show") if !name.is_empty() => Ok(Command::Visible { name, shown: true }),
        Some("hide") if !name.is_empty() => Ok(Command::Visible { name, shown: false }),
        Some("link") if !name.is_empty() => Ok(Command::Link { name, linked: true }),
        Some("unlink") if !name.is_empty() => Ok(Command::Link { name, linked: false }),
        _ => Err(()),
    })
}

/// `add`'s words: the name, then optionally three whole numbers.
fn add(words: &[&str]) -> Command {
    let n = words.len();
    let at = (n >= 3).then(|| words[n - 3..].iter().map(|w| w.parse::<i32>().ok()).collect::<Vec<_>>());
    match at.as_deref() {
        Some([Some(x), Some(y), Some(z)]) => Command::Add { name: words[..n - 3].join(" "), at: Some([*x, *y, *z]) },
        _ => Command::Add { name: words.join(" "), at: None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(line: &str) -> Command {
        parse(line).unwrap().unwrap()
    }

    #[test]
    fn other_commands_are_not_ours() {
        assert_eq!(parse("tp 1 2 3"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("waypointless"), None);
    }

    #[test]
    fn bare_and_help_show_the_usage() {
        assert_eq!(ok("waypoint"), Command::Help);
        assert_eq!(ok("WP help"), Command::Help);
        assert_eq!(ok("wp list"), Command::List);
    }

    #[test]
    fn add_takes_a_name_and_optional_coordinates() {
        assert_eq!(ok("wp add"), Command::Add { name: String::new(), at: None });
        assert_eq!(ok("wp add Iron mine"), Command::Add { name: "Iron mine".into(), at: None });
        assert_eq!(
            ok("wp add Iron mine 10 -64 300"),
            Command::Add { name: "Iron mine".into(), at: Some([10, -64, 300]) }
        );
        assert_eq!(ok("wp add 1 2 3"), Command::Add { name: String::new(), at: Some([1, 2, 3]) });
        // not three whole numbers: all of it is the name
        assert_eq!(ok("wp add Base 1 2 x"), Command::Add { name: "Base 1 2 x".into(), at: None });
        assert_eq!(ok("wp add Base 1.5 2 3"), Command::Add { name: "Base 1.5 2 3".into(), at: None });
    }

    #[test]
    fn the_rest_take_a_name() {
        assert_eq!(ok("wp remove Old base"), Command::Remove("Old base".into()));
        assert_eq!(ok("wp hide Mines"), Command::Visible { name: "Mines".into(), shown: false });
        assert_eq!(ok("wp show Mines"), Command::Visible { name: "Mines".into(), shown: true });
        assert_eq!(ok("wp link Base"), Command::Link { name: "Base".into(), linked: true });
        assert_eq!(ok("wp unlink Base"), Command::Link { name: "Base".into(), linked: false });
        assert_eq!(parse("wp remove"), Some(Err(())));
        assert_eq!(parse("wp hide"), Some(Err(())));
        assert_eq!(parse("wp dance"), Some(Err(())));
    }
}

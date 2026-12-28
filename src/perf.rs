//! What the map costs, for development: with `MERIDIAN_PERF` set in the game's environment, every five seconds the
//! time spent reading chunks, drawing the minimap and making map tiles is written to the game's output.

use std::time::{Duration, Instant};

#[derive(Default, Clone, Copy)]
struct Tally {
    time: Duration,
    count: u32,
    worst: Duration,
}

pub struct Perf {
    since: Instant,
    parts: [Tally; 3],
}

#[derive(Clone, Copy)]
pub enum Part {
    /// One chunk read from the world.
    Scan,
    /// One minimap picture drawn and uploaded.
    Minimap,
    /// One map tile made and uploaded.
    Tile,
}

impl Perf {
    pub fn from_env() -> Option<Perf> {
        std::env::var_os("MERIDIAN_PERF").map(|_| Perf { since: Instant::now(), parts: Default::default() })
    }

    pub fn add(&mut self, part: Part, time: Duration, count: u32) {
        let t = &mut self.parts[part as usize];
        t.time += time;
        t.count += count;
        t.worst = t.worst.max(time);
        if self.since.elapsed() >= Duration::from_secs(5) {
            let line: Vec<String> = ["scan", "minimap", "tile"]
                .iter()
                .zip(self.parts)
                .map(|(name, t)| {
                    let each = t.time.as_secs_f64() * 1000.0 / t.count.max(1) as f64;
                    format!("{name} {} x {each:.2} ms (worst call {:.2} ms)", t.count, t.worst.as_secs_f64() * 1000.0)
                })
                .collect();
            eprintln!("meridian perf: {}", line.join(", "));
            *self = Perf { since: Instant::now(), parts: Default::default() };
        }
    }
}

//! The list of waypoints beside the big map: marks under their groups, each group and mark with a box to show or hide
//! it, a click to bring the map to a mark and `...` to change it. The marks of the other dimension that are shown
//! across the portal are listed last, to look at only.

use meridian_core::waypoint::{Book, distance_label};
use mod_api::DrawContext;

use crate::editor::contains;
use crate::marks::Shown;

pub const WIDTH: f32 = 190.0;
const ROW: f32 = 13.0;
const TOP: f32 = 4.0;

#[derive(Default)]
pub struct Panel {
    pub open: bool,
    pub scroll: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    New,
    Group(String),
    Mark(usize),
    Portal,
    Foreign,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub kind: Kind,
    pub rect: [f32; 4],
    pub text: String,
    pub color: u32,
    /// Blocks from the player.
    pub dist: f64,
    /// Whether it is shown (its box is ticked).
    pub on: bool,
    /// Where a click brings the map to.
    pub place: Option<(f64, f64)>,
    /// Ticked, but not shown, because its group is hidden.
    pub muted: bool,
}

/// What a click on the panel asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    Nothing,
    New,
    Group(String),
    Mark(usize),
    Edit(usize),
    Centre(f64, f64),
}

/// The text the panel writes itself.
pub struct Words {
    pub new: String,
    pub ungrouped: String,
    pub portal: String,
    pub empty: String,
}

impl Panel {
    /// The panel's rectangle on a screen `size`: down its right side, under the tab, over the status line.
    pub fn rect(size: [f32; 2]) -> [f32; 4] {
        [size[0] - WIDTH - 4.0, 22.0, WIDTH, (size[1] - 22.0 - 18.0).max(40.0)]
    }

    /// The rows, scrolled, with the whole list's height. `book` is the dimension's own, `foreign` the marks
    /// across the portal.
    pub fn rows(
        &self,
        book: &Book,
        foreign: &[Shown],
        words: &Words,
        rect: [f32; 4],
        here: (f64, f64),
    ) -> (Vec<Row>, f32) {
        let mut all: Vec<Row> = Vec::new();
        let mut add =
            |kind: Kind, text: String, color: u32, dist: f64, on: bool, place: Option<(f64, f64)>, muted: bool| {
                all.push(Row { kind, rect: [0.0; 4], text, color, dist, on, place, muted });
            };
        add(Kind::New, words.new.clone(), 0xFF8AD62E, 0.0, true, None, false);
        for group in book.groups() {
            let members: Vec<usize> = (0..book.marks().len()).filter(|i| book.marks()[*i].group == group).collect();
            let name = if group.is_empty() { words.ungrouped.clone() } else { group.clone() };
            add(
                Kind::Group(group.clone()),
                format!("{name} ({})", members.len()),
                0xFFFFFFFF,
                0.0,
                !book.group_hidden(&group),
                None,
                false,
            );
            for i in members {
                let m = &book.marks()[i];
                let at = (m.x as f64 + 0.5, m.z as f64 + 0.5);
                add(
                    Kind::Mark(i),
                    m.name.clone(),
                    m.argb(),
                    m.distance(here.0, here.1),
                    !m.hidden,
                    Some(at),
                    book.group_hidden(&group),
                );
            }
        }
        if book.is_empty() {
            add(Kind::Portal, words.empty.clone(), 0xFF70737B, 0.0, true, None, false);
        }
        if !foreign.is_empty() {
            add(Kind::Portal, words.portal.clone(), 0xFFFFFFFF, 0.0, true, None, false);
            for s in foreign {
                let at = (s.mark.x as f64 + 0.5, s.mark.z as f64 + 0.5);
                add(
                    Kind::Foreign,
                    s.mark.name.clone(),
                    s.mark.argb(),
                    s.mark.distance(here.0, here.1),
                    true,
                    Some(at),
                    false,
                );
            }
        }
        let height = TOP + all.len() as f32 * ROW + 4.0;
        let scroll = self.scroll.clamp(0.0, (height - rect[3]).max(0.0));
        let rows = all
            .into_iter()
            .enumerate()
            .filter_map(|(n, mut r)| {
                let y = rect[1] + TOP + n as f32 * ROW - scroll;
                (y >= rect[1] - 1.0 && y + ROW <= rect[1] + rect[3] + 1.0).then(|| {
                    r.rect = [rect[0], y, rect[2], ROW];
                    r
                })
            })
            .collect();
        (rows, height)
    }

    pub fn draw(&self, draw: &mut dyn DrawContext, rows: &[Row], rect: [f32; 4], mouse: [f32; 2]) {
        draw.fill([rect[0] - 1.0, rect[1] - 1.0, rect[2] + 2.0, rect[3] + 2.0], 0xB0000000);
        draw.fill(rect, 0xD0181A1F);
        for r in rows {
            let [x, y, w, _] = r.rect;
            let over = contains(r.rect, mouse);
            if over && !matches!(r.kind, Kind::Portal) {
                draw.fill(r.rect, 0x28FFFFFF);
            }
            let ty = y + 2.0;
            let boxed = |draw: &mut dyn DrawContext, on: bool, muted: bool| {
                draw.fill([x + 4.0, y + 2.0, 9.0, 9.0], 0xFF70737B);
                draw.fill([x + 5.0, y + 3.0, 7.0, 7.0], 0xFF1B1C20);
                if on {
                    draw.fill([x + 6.0, y + 4.0, 5.0, 5.0], if muted { 0xFF4A6B22 } else { 0xFF8AD62E });
                }
            };
            match &r.kind {
                Kind::New => {
                    let tone = if over { 0xFFFFFFFF } else { 0xFFC8E8A0 };
                    draw.text(&format!("+ {}", r.text), [x + 5.0, ty], tone, false);
                }
                Kind::Group(_) => {
                    boxed(draw, r.on, false);
                    let text = fit(draw, &r.text, w - 22.0);
                    draw.text(&text, [x + 18.0, ty], 0xFFFFFFFF, false);
                }
                Kind::Portal => {
                    let tone = r.color;
                    draw.text(&fit(draw, &r.text, w - 8.0), [x + 5.0, ty], tone, false);
                }
                Kind::Mark(_) | Kind::Foreign => {
                    let mark = matches!(r.kind, Kind::Mark(_));
                    if mark {
                        boxed(draw, r.on, r.muted);
                    }
                    let alpha = if r.on { 0xFF } else { 0x70 };
                    draw.fill([x + 17.0, y + 3.0, 6.0, 6.0], (alpha << 24) | (r.color & 0xFFFFFF));
                    let dist = distance_label(r.dist);
                    let dw = draw.text_width(&dist);
                    let edit_w = if mark { 16.0 } else { 0.0 };
                    let tone = if !r.on || r.muted {
                        0xFF70737B
                    } else if mark {
                        0xFFE8E8E8
                    } else {
                        0xFFA8ABB3
                    };
                    let room = w - 28.0 - dw - edit_w - 8.0;
                    draw.text(&fit(draw, &r.text, room), [x + 27.0, ty], tone, false);
                    draw.text(&dist, [x + w - 5.0 - edit_w - dw, ty], 0xFF70737B, false);
                    if mark {
                        let edit = [x + w - 18.0, y, 16.0, ROW];
                        let tone = if contains(edit, mouse) { 0xFFFFFFFF } else { 0xFF70737B };
                        draw.text("...", [x + w - 17.0, ty], tone, false);
                    }
                }
            }
        }
    }

    /// What a left click at `at` asks for.
    pub fn click(&self, rows: &[Row], at: [f32; 2]) -> Click {
        let Some(r) = rows.iter().find(|r| contains(r.rect, at)) else { return Click::Nothing };
        let [x, _, w, _] = r.rect;
        match &r.kind {
            Kind::New => Click::New,
            Kind::Group(g) if at[0] < x + 16.0 => Click::Group(g.clone()),
            Kind::Group(_) | Kind::Portal => Click::Nothing,
            Kind::Mark(i) if at[0] < x + 16.0 => Click::Mark(*i),
            Kind::Mark(i) if at[0] >= x + w - 18.0 => Click::Edit(*i),
            Kind::Mark(_) | Kind::Foreign => r.place.map_or(Click::Nothing, |(x, z)| Click::Centre(x, z)),
        }
    }

    /// The mark's index when a right click at `at` is on a row of one of the dimension's own marks.
    pub fn mark_at(&self, rows: &[Row], at: [f32; 2]) -> Option<usize> {
        rows.iter().find(|r| contains(r.rect, at)).and_then(|r| if let Kind::Mark(i) = r.kind { Some(i) } else { None })
    }

    pub fn scrolled(&mut self, notches: f32) {
        self.scroll = (self.scroll - notches * ROW * 3.0).max(0.0);
    }
}

/// `text` cut to fit `room` GUI pixels, with an ellipsis when it had to be.
fn fit(draw: &dyn DrawContext, text: &str, room: f32) -> String {
    if draw.text_width(text) <= room {
        return text.to_owned();
    }
    let mut s: String = text.to_owned();
    while !s.is_empty() && draw.text_width(&format!("{s}...")) > room {
        s.pop();
    }
    format!("{s}...")
}

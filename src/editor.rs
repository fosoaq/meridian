//! The window that makes or changes a waypoint: a name, a group, the place, a colour and whether the waypoint also
//! shows across the portal. It is drawn over the map and takes every input while it is open.

use meridian_core::waypoint::{COLORS, NETHER, OVERWORLD, Waypoint};
use mod_api::client::widgets::{Button, Outcome, TextField, WidgetId, Widgets};
use mod_api::{ClientHost, DrawContext, Text};

/// A line of the mod's text in the player's language, else `english`.
pub fn tr(host: &dyn ClientHost, key: &str, english: &str) -> String {
    host.translate(&format!("{}.{key}", crate::ID)).unwrap_or_else(|| english.to_owned())
}

const W: f32 = 236.0;
const H: f32 = 206.0;
const SWATCH: [f32; 2] = [24.0, 12.0];

/// What an input made of the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Nothing,
    Save,
    Cancel,
    Delete,
}

pub struct Editor {
    widgets: Widgets,
    name: WidgetId,
    group: WidgetId,
    place: [WidgetId; 3],
    save: WidgetId,
    cancel: WidgetId,
    delete: Option<WidgetId>,
    /// The dimension the waypoint is in and, when it already exists, its place in that dimension's book.
    pub dimension: String,
    pub index: Option<usize>,
    /// What the place was when the window opened, kept where a field does not read as a number.
    was: [i32; 3],
    pub color: u8,
    pub hidden: bool,
    pub linked: bool,
    /// The groups in use, offered under the group's field.
    groups: Vec<String>,
    /// The window's top left corner.
    at: [f32; 2],
    labels: Labels,
}

struct Labels {
    title: String,
    name: String,
    group: String,
    place: String,
    portal: String,
}

impl Editor {
    /// A window for a waypoint that is `mark` in `dimension`: new when `index` is `None`, else the one at `index`.
    pub fn new(
        host: &dyn ClientHost,
        size: [f32; 2],
        dimension: &str,
        index: Option<usize>,
        mark: &Waypoint,
        groups: Vec<String>,
    ) -> Editor {
        let at = [((size[0] - W) / 2.0).floor(), ((size[1] - H) / 2.0).floor().max(4.0)];
        let [x, y] = at;
        let mut widgets = Widgets::new();
        let field = |widgets: &mut Widgets, rect: [f32; 4], max: usize, text: &str| {
            let mut f = TextField::new(rect, max);
            f.set_value(text);
            widgets.add_text_field(f)
        };
        let name = field(&mut widgets, [x + 10.0, y + 32.0, W - 20.0, 18.0], 32, &mark.name);
        let group = field(&mut widgets, [x + 10.0, y + 66.0, W - 20.0, 18.0], 24, &mark.group);
        let place = [
            field(&mut widgets, [x + 10.0, y + 100.0, 68.0, 18.0], 9, &mark.x.to_string()),
            field(&mut widgets, [x + 84.0, y + 100.0, 68.0, 18.0], 9, &mark.y.to_string()),
            field(&mut widgets, [x + 158.0, y + 100.0, 68.0, 18.0], 9, &mark.z.to_string()),
        ];
        let label = |key: &str, english: &str| Text::literal(tr(host, key, english));
        let (save, cancel, delete);
        let by = y + H - 28.0;
        if index.is_some() {
            save = widgets.add_button(Button::new([x + 10.0, by, 68.0, 20.0], label("waypoint.save", "Save")));
            cancel = widgets.add_button(Button::new([x + 84.0, by, 68.0, 20.0], label("waypoint.cancel", "Cancel")));
            delete =
                Some(widgets.add_button(Button::new([x + 158.0, by, 68.0, 20.0], label("waypoint.delete", "Delete"))));
        } else {
            save = widgets.add_button(Button::new([x + 10.0, by, 108.0, 20.0], label("waypoint.save", "Save")));
            cancel = widgets.add_button(Button::new([x + 118.0, by, 108.0, 20.0], label("waypoint.cancel", "Cancel")));
            delete = None;
        }
        widgets.set_focus(host, Some(name));
        let title = if index.is_some() { "Edit waypoint" } else { "New waypoint" };
        let title_key = if index.is_some() { "waypoint.edit" } else { "waypoint.new" };
        Editor {
            widgets,
            name,
            group,
            place,
            save,
            cancel,
            delete,
            dimension: dimension.to_owned(),
            index,
            was: [mark.x, mark.y, mark.z],
            color: mark.color,
            hidden: mark.hidden,
            linked: mark.linked,
            groups,
            at,
            labels: Labels {
                title: tr(host, title_key, title),
                name: tr(host, "waypoint.name", "Name"),
                group: tr(host, "waypoint.group", "Group"),
                place: tr(host, "waypoint.place", "Position"),
                portal: tr(host, "waypoint.portal", "Also show across the portal (x8)"),
            },
        }
    }

    /// What the window holds now, as a waypoint.
    pub fn mark(&self) -> Waypoint {
        let text = |id: WidgetId| self.widgets.text_field(id).map(|f| f.value().to_owned()).unwrap_or_default();
        let num = |i: usize| text(self.place[i]).trim().parse::<i32>().unwrap_or(self.was[i]);
        let mut mark = Waypoint::new(&text(self.name), [num(0), num(1), num(2)], self.color, &text(self.group));
        mark.hidden = self.hidden;
        mark.linked = self.linked && self.can_link();
        mark
    }

    /// Whether the dimension has a partner to show the waypoint in.
    fn can_link(&self) -> bool {
        self.dimension == OVERWORLD || self.dimension == NETHER
    }

    fn swatch(&self, i: usize) -> [f32; 4] {
        let [x, y] = self.at;
        let (col, row) = ((i % 8) as f32, (i / 8) as f32);
        [x + 15.0 + col * (SWATCH[0] + 2.0), y + 124.0 + row * (SWATCH[1] + 2.0), SWATCH[0], SWATCH[1]]
    }

    fn checkbox(&self) -> [f32; 4] {
        [self.at[0] + 10.0, self.at[1] + 156.0, W - 20.0, 12.0]
    }

    pub fn draw(&mut self, draw: &mut dyn DrawContext, host: &dyn ClientHost, mouse: [f32; 2]) {
        let [x, y] = self.at;
        let [w, h] = draw.size();
        draw.fill([0.0, 0.0, w, h], 0x90000000);
        draw.fill([x - 1.0, y - 1.0, W + 2.0, H + 2.0], 0xFF000000);
        draw.fill([x, y, W, H], 0xFF2B2D33);
        let grey = 0xFFA8ABB3;
        draw.text(&self.labels.title, [x + 10.0, y + 9.0], 0xFFFFFFFF, true);
        draw.text(&self.labels.name, [x + 10.0, y + 22.0], grey, false);
        draw.text(&self.labels.group, [x + 10.0, y + 56.0], grey, false);
        if !self.groups.is_empty() {
            let mut list = self.groups.iter().filter(|g| !g.is_empty()).cloned().collect::<Vec<_>>().join(", ");
            let room = W - 20.0 - draw.text_width(&self.labels.group) - 10.0;
            while draw.text_width(&list) > room && !list.is_empty() {
                list.pop();
            }
            let at = x + W - 10.0 - draw.text_width(&list);
            draw.text(&list, [at, y + 56.0], 0xFF70737B, false);
        }
        draw.text(&self.labels.place, [x + 10.0, y + 90.0], grey, false);
        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
            let at = x + 10.0 + 74.0 * i as f32 + 68.0 - draw.text_width(axis);
            draw.text(axis, [at, y + 90.0], 0xFF70737B, false);
        }
        let _ = self.widgets.draw(draw, host, mouse);
        for (i, argb) in COLORS.iter().enumerate() {
            let r = self.swatch(i);
            let on = i as u8 == self.color;
            let over = contains(r, mouse);
            if on || over {
                let g = if on { 2.0 } else { 1.0 };
                draw.fill(
                    [r[0] - g, r[1] - g, r[2] + 2.0 * g, r[3] + 2.0 * g],
                    if on { 0xFFFFFFFF } else { 0xFF8A8D95 },
                );
            }
            draw.fill(r, *argb);
        }
        let b = self.checkbox();
        let live = self.can_link();
        let tone = if live { 0xFFE8E8E8 } else { 0xFF70737B };
        draw.fill([b[0], b[1], 10.0, 10.0], if live && contains(b, mouse) { 0xFFFFFFFF } else { 0xFF70737B });
        draw.fill([b[0] + 1.0, b[1] + 1.0, 8.0, 8.0], 0xFF1B1C20);
        if self.linked && live {
            draw.fill([b[0] + 2.0, b[1] + 2.0, 6.0, 6.0], 0xFF8AD62E);
        }
        draw.text(&self.labels.portal, [b[0] + 16.0, b[1] + 1.0], tone, false);
    }

    fn act(&self, outcome: Outcome) -> Act {
        match outcome {
            Outcome::Pressed(id) if id == self.save => Act::Save,
            Outcome::Pressed(id) if id == self.cancel => Act::Cancel,
            Outcome::Pressed(id) if Some(id) == self.delete => Act::Delete,
            Outcome::Submitted(_) => Act::Save,
            _ => Act::Nothing,
        }
    }

    pub fn mouse_pressed(&mut self, host: &dyn ClientHost, at: [f32; 2], button: i32, modifiers: u32) -> Act {
        let outcome = self.widgets.mouse_pressed(host, at, button, modifiers);
        if outcome.handled() || button != 0 {
            return self.act(outcome);
        }
        if let Some(i) = (0..COLORS.len()).find(|i| contains(self.swatch(*i), at)) {
            self.color = i as u8;
        } else if contains(self.checkbox(), at) && self.can_link() {
            self.linked = !self.linked;
        }
        Act::Nothing
    }

    pub fn mouse_released(&mut self, button: i32) {
        self.widgets.mouse_released(button);
    }

    pub fn mouse_dragged(&mut self, host: &dyn ClientHost, at: [f32; 2], button: i32) {
        self.widgets.mouse_dragged(host, at, button);
    }

    pub fn key_pressed(&mut self, host: &dyn ClientHost, key: &str, modifiers: u32) -> Act {
        if key == "key.keyboard.escape" {
            return Act::Cancel;
        }
        let outcome = self.widgets.key_pressed(host, key, modifiers);
        self.act(outcome)
    }

    pub fn char_typed(&mut self, host: &dyn ClientHost, c: char) {
        self.widgets.char_typed(host, c);
    }
}

pub fn contains([x, y, w, h]: [f32; 4], [px, py]: [f32; 2]) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

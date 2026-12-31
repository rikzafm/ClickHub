//! The disc that adds things to a macro.

use super::icon::IconOf;
use super::parts::{announced, at, click, paragraph};
use super::rows::Row;
use super::text::{Type, words};
use super::theme::*;
use super::{Curve, DISC, Disc, Typing, View};
use crate::fuzzy;
use crate::keys;
use crate::macros::Step;
use crate::onboard::{MOUSE_BUTTONS, MacroId};
use crate::score::{self, Key};
use crate::state::Target;
use gpui::{AnyElement, Context, Window, div, prelude::*, px};

const GROUPS: [&str; 6] = ["Keys", "Shortcuts", "Mouse", "Media and apps", "Open an app", "Other macros"];
const APPS: usize = 4;

#[derive(Clone)]
pub(super) enum Add {
    Fold(usize),
    /// Presses, with the name to confirm them by.
    Keys(String, Vec<(Key, u32, u32)>),
    Scroll(bool, i8),
    Open(String, String),
    Macro(MacroId),
    Type(Typing),
    Pause,
    ClearSearch,
}

fn tap(name: &str, about: &str, key: Key) -> Row<Add> {
    Row::new(name, about, Add::Keys(name.into(), vec![(key, 0, 50)]))
}

impl View {
    pub fn open_adder(&mut self) {
        self.stop_recording();
        self.put_tools_away();
        if self.apps.is_none() {
            self.apps = Some(crate::apps::installed());
        }
        self.disc = Some(Disc::Add);
        self.disc_open = true;
        self.query.clear();
        self.group = None;
        self.actions_scroll = gpui::ScrollHandle::new();
        self.selected_event = None;
    }

    fn group_rows(&self, group: usize) -> Vec<Row<Add>> {
        match group {
            0 => keys::all().map(|(usage, name)| tap(name, "", Key::Key(usage))).collect(),
            1 => {
                let row = |&(mods, usage, name): &(u8, u8, &str)| {
                    Row::new(name, keys::shortcut_name(mods, usage), Add::Keys(name.into(), score::chord(mods, usage)))
                };
                keys::PRESETS.iter().map(row).collect()
            }
            2 => {
                let mut rows: Vec<Row<Add>> = MOUSE_BUTTONS.iter().map(|b| tap(b.1, "", Key::Mouse(b.0))).collect();
                let twice = vec![(Key::Mouse(1), 0, 40), (Key::Mouse(1), 100, 140)];
                rows.insert(1, Row::new("Double click", "", Add::Keys("Double click".into(), twice)));
                for (sideways, notches) in [(false, 1), (false, -1), (true, -1), (true, 1)] {
                    rows.push(Row::new(crate::macros::scroll_name((sideways, notches)), "One notch", Add::Scroll(sideways, notches)));
                }
                rows
            }
            3 => keys::MEDIA.iter().map(|m| tap(m.1, "", Key::Media(m.0))).collect(),
            APPS => {
                let apps = self.apps.iter().flatten();
                let mut rows: Vec<Row<Add>> =
                    apps.map(|a| Row {
                        icon: Some(IconOf::File(a.path.clone())),
                        ..Row::new(&a.name, &a.command, Add::Open(a.name.clone(), a.command.clone()))
                    })
                    .collect();
                rows.insert(0, Row::new("Something else", "App, folder or address", Add::Type(Typing::App)));
                rows
            }
            _ => {
                let Some(config) = self.state.config() else { return vec![] };
                let others = config.macros.keys().filter(|id| Some(**id) != self.macro_id && !self.state.macro_is_empty(**id));
                let whole = others.filter(|id| self.state.score(**id).timed_steps().is_some());
                whole.map(|id| Row::new(&self.state.sheet(*id).name, "A copy of its keys", Add::Macro(*id))).collect()
            }
        }
    }

    fn add_rows(&self) -> Vec<Row<Add>> {
        let big = |name: &str, act| Row { head: true, ..Row::new(name, "", act) };
        if !self.query.trim().is_empty() {
            let mut all = vec![
                Row::new("Type some text", "", Add::Type(Typing::Phrase)),
                Row::new("A pause", "Wait before what comes next", Add::Pause),
            ];
            let mut text: Vec<String> = all.iter().map(|r| format!("{} {}", r.name, r.about)).collect();
            for (g, name) in GROUPS.iter().enumerate() {
                for row in self.group_rows(g) {
                    text.push(format!("{} {} {name}", row.name, row.about));
                    all.push(row);
                }
            }
            let hits = fuzzy::search(&self.query, text.iter().map(String::as_str));
            let mut all: Vec<Option<Row<Add>>> = all.into_iter().map(Some).collect();
            let mut rows: Vec<Row<Add>> = hits.into_iter().filter_map(|i| all[i].take()).collect();
            if rows.is_empty() {
                rows.push(Row::new("No match. Try fewer letters.", "", Add::ClearSearch));
            }
            return rows;
        }
        let mut rows = vec![big("Type some text", Add::Type(Typing::Phrase)), big("A pause", Add::Pause)];
        for (g, name) in GROUPS.iter().enumerate() {
            let inside = self.group_rows(g);
            if inside.is_empty() {
                continue;
            }
            let open = self.group == Some(Some(g));
            rows.push(Row::group(name, Add::Fold(g), open));
            if open {
                rows.extend(inside);
            }
        }
        rows
    }

    fn add(&mut self, act: Add, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.macro_id else { return };
        let part = self.part_to_fill();
        let (name, new) = match act {
            Add::Fold(group) => {
                self.group = Some((self.group != Some(Some(group))).then_some(group));
                let rows = self.add_rows();
                return self.keep_row(&rows, |a| matches!(a, Add::Fold(g) if *g == group));
            }
            Add::ClearSearch => return self.query.clear(),
            Add::Type(what) => {
                self.close_disc();
                self.start_typing(what, "");
                return;
            }
            Add::Pause => {
                let rest = self.state.score(id).read().rest.map_or(0, |r| r.0);
                self.state.set_rest(id, rest + 50);
                self.close_disc();
                self.selected_event = None;
                self.scroll_to_end();
                window.focus(&self.root, cx);
                return;
            }
            Add::Keys(name, keys) => (name, self.state.add_keys(id, &keys, part, false)),
            Add::Scroll(sideways, notches) => {
                let step = Step::scroll(sideways, notches);
                let name = crate::macros::scroll_name((sideways, notches));
                (name, self.state.add_steps(id, &[(step, 0)], part, false))
            }
            Add::Open(name, command) => {
                self.untypable = self.state.add_app(id, &command, part).err();
                (name, None)
            }
            Add::Macro(other) => (self.state.sheet(other).name.clone(), self.state.add_macro(id, other, part)),
        };
        self.selected_event = new;
        self.added = Some(name);
        self.scroll_to_end();
    }

    /// Enter in the search field takes the best match.
    pub(super) fn add_best(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.add_rows().into_iter().next() {
            self.add(row.act, window, cx);
        }
    }

    pub(super) fn adder(&mut self, curve: Curve, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (cream, page) = (rgb(CREAM), self.page_color());
        let Some(id) = self.macro_id.filter(|id| self.state.has_macro(*id)) else { return vec![] };
        let mut out: Vec<AnyElement> = Vec::new();

        let left = curve.at(96.0, 46.0);
        let room = DISC - left - 30.0;
        let title = "Add to it";
        let part = match self.part_to_fill() {
            Some(0) => ", to play when I press",
            Some(_) => ", to play when I let go",
            None => "",
        };
        let now = match (&self.added, self.state.size_warning(id)) {
            (_, Some(warning)) => warning,
            (Some(added), _) => format!("Added {added}{part}."),
            (None, _) => format!("Goes at the end{part}."),
        };
        out.push(
            at(left, 82.0)
                .child(announced("adder title", title, words(title, Type::new(38.0, HEAVY).tight(-0.02).line(41.8), cream)))
                .child(div().mt(px(4.0)).child(announced(
                    "adder now",
                    &now,
                    paragraph(&now, Type::new(18.0, MEDIUM), page, room, false, window),
                )))
                .into_any_element(),
        );

        let left = curve.at(195.0, 46.0);
        let text = "Record keys and clicks";
        let (record, k) = self.bubble("record from disc", text, (left + 29.0, 211.0), 58.0, page, cream, window, cx);
        let record = record.child(div().size(px(20.0 * k)).rounded(px(10.0 * k)).bg(rgb(INK))).on_click(click(cx, move |v, _, _| {
            v.close_disc();
            v.start_recording(Target::Macro(id));
        }));
        out.push(record.into_any_element());
        out.push(
            at(left + 74.0, 182.0)
                .h(px(58.0))
                .flex()
                .flex_col()
                .justify_center()
                .child(words(text, Type::new(21.0, BOLD), cream))
                .child(words("Or pick something below", Type::new(18.0, MEDIUM), cream.alpha(0.74)))
                .into_any_element(),
        );
        out.push(self.find_field("Find something to add", curve, window, cx));
        let rows = self.add_rows();
        out.push(self.disc_rows(rows, Self::add, curve, h, window, cx));
        out
    }
}

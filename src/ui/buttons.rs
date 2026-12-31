//! The buttons page: a label at every button, and the disc that chooses what it does.

use super::field::FieldEvent;
use super::parts::{announced, at, chosen, click, paragraph};
use super::text::{Type, Under, fit, words};
use super::theme::*;
use super::mouse::{PLACES, REACH, edge_of};
use super::{Curve, Page, View, motion};
use super::menu::MenuKey;
use crate::fuzzy;
use crate::keys;
use crate::onboard::{Binding, FUNCTIONS, MOUSE_BUTTONS};
use crate::remap::{Does, Turn};
use crate::state::Target;
use gpui::{AnyElement, Context, Role, Window, div, prelude::*, px};

const GROUPS: [&str; 6] =
    ["Shortcuts", "Macros", "Mouse clicks", "Speed and profiles", "Media and apps", "Nothing"];
/// Keys of the keyboard have this instead of the speeds and profiles of the mouse.
const LIGHTS: &str = "Keyboard lights";

/// Short words for the functions, next to their names.
fn about_function(code: u8) -> &'static str {
    match code {
        0x05 => "Each speed in turn",
        0x03 => "Next speed",
        0x04 => "Previous speed",
        0x06 => "Start speed",
        0x07 => "While held",
        0x0a => "Each profile in turn",
        0x0b => "Second layer",
        _ => "",
    }
}

#[derive(Clone)]
enum Do {
    Assign(Binding),
    /// Turn the keyboard's lights.
    Turn(Turn),
    Toggle(usize),
    /// Back to what a key is by itself.
    Restore,
    NewMacro,
    EditMacro,
    ClearSearch,
}

type Row = super::rows::Row<Do>;

impl View {
    /// What each button does, written beside it.
    pub(super) fn labels(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let seen = self.labelled;
        if seen <= 0.0 {
            return vec![];
        }
        // From then on they ride along with the mouse.
        let target = self.pose(w, h).0;
        let x = self.motion.to("mouse x", target.x, 0.65, motion::GLIDE);
        let y = self.motion.to("mouse y", target.y, 0.65, motion::GLIDE);
        let scale = self.motion.to("mouse size", target.scale, 0.65, motion::GLIDE);
        let ink = rgb(INK);
        let open = match self.disc {
            Some(super::Disc::Chooser(b)) if self.disc_open => Some(b),
            _ => None,
        };
        let mut out = Vec::new();
        for (i, place) in PLACES.iter().enumerate() {
            let slot = self.state.slot();
            let binding = slot.buttons[self.layer][i].clone();
            let own = match self.layer {
                0 => binding != self.state.factory().buttons[0][i],
                _ => binding != Binding::Disabled,
            };
            let empty = matches!(binding, Binding::Macro(id) if self.state.macro_is_empty(id));
            let text = match binding {
                Binding::Disabled if self.layer == 1 => "Not set".into(),
                _ => self.state.action_name(&binding),
            };
            let on = open == Some(i);
            let kind = Type::new(19.0, if on || own { HEAVY } else { MEDIUM }).line(24.0);
            let shade = match () {
                _ if open.is_some() && !on => 0.74,
                _ if own || on => 1.0,
                _ => 0.78,
            };
            let edge = x + scale * edge_of(i);
            // The line ends a little before the words.
            let gap = REACH + 8.0;
            let shown = fit(window, &text, kind, if place.right { w - edge - gap - 24.0 } else { edge - gap - 14.0 });
            let width = super::text::width(window, &shown, kind);
            let left = if place.right { edge + gap } else { edge - gap - width };
            let label = self.press(format!("label {i}"), format!("{}: {text}", place.name), ink, window, cx);
            let label = chosen(label, on)
                .absolute()
                .left(px(left))
                .top(px(y + scale * place.spot.1 - 18.0))
                .py(px(6.0))
                .opacity(shade * seen)
                .hover(move |s| s.opacity(seen))
                .child(words(shown, kind, ink).under(match () {
                    _ if on => Under::Straight(3.0),
                    _ if empty => Under::Wavy,
                    _ => Under::Nothing,
                }))
                .on_click(click(cx, move |v, _, _| v.choose_button(i)));
            out.push(label.into_any_element());
        }
        out
    }

    /// `current` is `None` for a key that is just itself. Keys cannot do what only the mouse can.
    fn action_rows(&self, current: Option<&Binding>) -> Vec<Row> {
        let for_key = matches!(self.disc, Some(super::Disc::Key(_)));
        let row = |act: Binding, name: &str, about: String| Row {
            on: Some(&act) == current,
            ..Row::new(name, about, Do::Assign(act))
        };
        let shortcuts = || {
            keys::PRESETS.iter().map(|(mods, usage, name)| {
                let act = Binding::Key { mods: *mods, usage: *usage };
                let about = act.describe();
                row(act, name, about)
            })
        };
        let library = || {
            // There are none to be had until the mouse was there once.
            self.state.config().into_iter().flat_map(|c| &c.macros).map(|(id, m)| {
                let name = &self.state.sheet(*id).name;
                let does = m.describe();
                let about = match () {
                    _ if m.is_empty() => "No keys yet".into(),
                    _ if does == *name => String::new(),
                    _ => does,
                };
                row(Binding::Macro(*id), name, about)
            })
        };
        let clicks = || MOUSE_BUTTONS.iter().map(|b| row(Binding::Mouse(b.0), b.1, String::new()));
        let functions =
            || FUNCTIONS.iter().map(|f| row(Binding::Function(f.0), f.1, about_function(f.0).into()));
        let media = || keys::MEDIA.iter().filter(|m| !for_key || crate::remap::media_key(m.0).is_some()).map(|m| row(Binding::Media(m.0), m.1, String::new()));

        let turned = match self.disc {
            Some(super::Disc::Key(key)) => self.board.does(key).cloned(),
            _ => None,
        };
        let turns = || {
            Turn::ALL.into_iter().map(|turn| Row { on: turned == Some(Does::Turn(turn)), ..Row::new(turn.name(), "", Do::Turn(turn)) })
        };

        if !self.query.trim().is_empty() {
            let mut all: Vec<(Row, usize)> = library().map(|r| (r, 1)).collect();
            all.extend(shortcuts().map(|r| (r, 0)));
            if for_key {
                all.extend(turns().map(|r| (r, 3)));
            } else {
                all.extend(functions().map(|r| (r, 3)));
            }
            all.extend(clicks().map(|r| (r, 2)));
            all.extend(media().map(|r| (r, 4)));
            let plain = keys::all().filter(|k| k.0 < keys::FIRST_MODIFIER);
            all.extend(plain.map(|(usage, name)| (row(Binding::Key { mods: 0, usage }, name, "Key".into()), 0)));
            all.push((row(Binding::Disabled, "Nothing", String::new()), 5));
            let text: Vec<String> =
                all.iter().map(|(r, g)| format!("{} {} {}", r.name, r.about, if for_key && *g == 3 { LIGHTS } else { GROUPS[*g] })).collect();
            let hits = fuzzy::search(&self.query, text.iter().map(String::as_str));
            let mut all: Vec<Option<Row>> = all.into_iter().map(|r| Some(r.0)).collect();
            let mut rows: Vec<Row> = hits.into_iter().filter_map(|i| all[i].take()).collect();
            if rows.is_empty() {
                rows.push(Row::new("No match. Try fewer letters.", "", Do::ClearSearch));
            }
            return rows;
        }

        let home = match current {
            _ if matches!(turned, Some(Does::Turn(_))) => Some(3),
            Some(Binding::Key { .. }) => Some(0),
            Some(Binding::Macro(_)) => Some(1),
            Some(Binding::Mouse(_)) => Some(2),
            Some(Binding::Function(_)) => Some(3),
            Some(Binding::Media(_)) => Some(4),
            Some(Binding::Disabled | Binding::Raw(_)) => None,
            None => Some(0),
        };
        let open = self.group.unwrap_or(home);
        let mut rows = Vec::new();
        if for_key && current.is_some() {
            rows.push(Row { head: true, ..Row::new("Back to itself", "", Do::Restore) });
        }
        for (i, name) in GROUPS.iter().enumerate() {
            let name = if for_key && i == 3 { &LIGHTS } else { name };
            let nothing = i == GROUPS.len() - 1;
            rows.push(if nothing {
                let on = current == Some(&Binding::Disabled);
                Row { head: true, on, ..Row::new(*name, "", Do::Assign(Binding::Disabled)) }
            } else {
                Row::group(name, Do::Toggle(i), open == Some(i))
            });
            if open != Some(i) {
                continue;
            }
            match i {
                0 => rows.extend(shortcuts()),
                1 => {
                    rows.extend(library());
                    if self.state.config().is_some() {
                        rows.push(Row::new("Make a new macro", "", Do::NewMacro));
                    }
                    if matches!(current, Some(Binding::Macro(_))) {
                        rows.push(Row::new("Edit this macro", "", Do::EditMacro));
                    }
                }
                2 => rows.extend(clicks()),
                3 if for_key => rows.extend(turns()),
                3 => rows.extend(functions()),
                4 => rows.extend(media()),
                _ => {}
            }
        }
        rows
    }

    fn act(&mut self, act: Do) {
        let place = match self.disc {
            Some(super::Disc::Chooser(button)) => Some((self.layer, button)),
            _ => None,
        };
        match act {
            Do::Assign(binding) => {
                self.stop_recording();
                self.put_action(binding);
            }
            Do::Turn(turn) => {
                self.stop_recording();
                if let Some(super::Disc::Key(key)) = self.disc {
                    self.board.change(key, Some(Does::Turn(turn)), None);
                }
            }
            Do::Restore => {
                self.stop_recording();
                if let Some(super::Disc::Key(key)) = self.disc {
                    self.change_key(key, None);
                }
            }
            Do::Toggle(group) => {
                let now = self.chosen_action();
                let home = self.group.is_none()
                    && self.action_rows(now.as_ref()).iter().any(|r| matches!(r.act, Do::Toggle(g) if g == group) && r.on);
                self.group = Some((!home && self.group != Some(Some(group))).then_some(group));
                let rows = self.action_rows(now.as_ref());
                self.keep_row(&rows, |a| matches!(a, Do::Toggle(g) if *g == group));
            }
            Do::NewMacro => {
                let id = self.state.new_macro();
                self.put_action(Binding::Macro(id));
                self.show_page(Page::Macros);
                self.show_macro(id);
                self.macro_place = place;
            }
            Do::EditMacro => {
                if let Some(Binding::Macro(id)) = self.chosen_action() {
                    self.show_page(Page::Macros);
                    self.show_macro(id);
                    self.macro_place = place;
                }
            }
            Do::ClearSearch => self.query.clear(),
        }
    }

    /// What the open disc is for does this from now on.
    fn put_action(&mut self, action: Binding) {
        match self.disc {
            Some(super::Disc::Chooser(button)) => self.state.assign(self.layer, button, action),
            Some(super::Disc::Key(key)) => self.change_key(key, Some(action)),
            _ => {}
        }
    }

    pub(super) fn on_find_action(&mut self, event: FieldEvent, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Edited => {
                self.query = text.into();
                self.actions_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
            }
            FieldEvent::Entered if !self.query.trim().is_empty() => {
                // Enter takes the best match.
                if self.disc == Some(super::Disc::Add) {
                    self.add_best(window, cx);
                } else if self.disc == Some(super::Disc::Programs) {
                    self.pick_best_program(cx);
                } else if let now = self.chosen_action()
                    && let Some(row) = self.action_rows(now.as_ref()).into_iter().next()
                    && matches!(row.act, Do::Assign(_) | Do::Turn(_))
                {
                    self.act(row.act);
                }
            }
            _ => {}
        }
    }

    pub(super) fn chooser(
        &mut self,
        disc: super::Disc,
        curve: Curve,
        h: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (cream, page) = (rgb(CREAM), self.page_color());
        let mut out: Vec<AnyElement> = Vec::new();
        let left = curve.at(96.0, 46.0);
        let (name, current, now, target) = match disc {
            super::Disc::Key(key) => {
                let now = self.board.does(key).map_or("Types itself".into(), |d| self.does_name(d));
                (super::deck::name(key), self.key_action(key), now, Target::Key(key))
            }
            super::Disc::Chooser(button) => {
                let current = self.state.slot().buttons[self.layer][button].clone();
                let mut now = self.state.action_details(&current);
                if current == Binding::Disabled && self.layer == 1 {
                    now += " with G-Shift held";
                }
                (PLACES[button].name.to_owned(), Some(current), now, Target::Shortcut { layer: self.layer, button })
            }
            _ => return out,
        };
        out.push(
            at(left, 82.0)
                .child(announced("chooser title", &name, words(name.clone(), Type::new(38.0, HEAVY).tight(-0.02).line(41.8), cream)))
                .child(
                    div().mt(px(4.0)).child(announced(
                        "chooser now",
                        &now,
                        paragraph(&now, Type::new(18.0, MEDIUM), page, super::DISC - left - 30.0, false, window),
                    )),
                )
                .into_any_element(),
        );

        // Recording, or building the shortcut from its parts.
        let left = curve.at(195.0, 46.0);
        let recording = matches!(self.state.recording(), Some(Target::Shortcut { .. } | Target::Key(_)));
        let beat = if recording { self.throb(1.0) } else { 1.0 };
        let label = if recording { "Stop recording" } else { "Record a shortcut" };
        let (record, k) = self.bubble("record shortcut", label, (left + 29.0, 211.0), 58.0 * beat, page, cream, window, cx);
        let dot = 20.0 * k;
        let record = record
            .child(div().size(px(dot)).rounded(px(if recording { 4.0 } else { dot / 2.0 })).bg(rgb(INK)))
            .on_click(click(cx, move |v, _, _| {
                if recording {
                    v.stop_recording();
                } else {
                    v.start_recording(target);
                }
            }));
        out.push(record.into_any_element());
        let (mods, usage) = match current {
            Some(Binding::Key { mods, usage }) => (mods, usage),
            _ => (0, 0),
        };
        let mut parts = div().flex().items_start().gap(px(12.0));
        for (bit, name) in [(keys::CTRL, "Ctrl"), (keys::SHIFT, "Shift"), (keys::ALT, "Alt"), (keys::WIN, "Win")] {
            let on = mods & bit != 0;
            let kind = Type::new(18.0, if on { HEAVY } else { MEDIUM });
            let part = self.quiet(name, kind, if on { page } else { cream }, on, window, cx).py(px(3.0));
            let part = part.role(Role::CheckBox).aria_toggled(on.into());
            parts = parts.child(part.on_click(click(cx, move |v, _, _| v.put_shortcut(mods ^ bit, usage))));
        }
        let key = if usage == 0 { "+ key".into() } else { keys::name(usage) };
        let part = self
            .press("word shortcut key", format!("Shortcut key: {key}"), cream, window, cx)
            .role(Role::ComboBox)
            .py(px(3.0))
            .opacity(if usage == 0 { 0.74 } else { 1.0 })
            .hover(|s| s.opacity(1.0))
            .child(words(key, Type::new(18.0, HEAVY), if usage == 0 { cream } else { page }))
            .on_click(click(cx, |v, w, cx| v.open_menu(MenuKey::ShortcutKey, w, cx)));
        parts = parts.child(div().relative().child(part).children(self.menu_for(MenuKey::ShortcutKey, window, cx)));
        let title = if recording { "Press it now" } else { "Record a shortcut" };
        out.push(
            at(left + 74.0, 182.0)
                .h(px(58.0))
                .flex()
                .flex_col()
                .justify_center()
                .child(words(title, Type::new(21.0, BOLD), cream))
                .child(parts)
                .into_any_element(),
        );

        out.push(self.find_field("Find an action", curve, window, cx));
        let rows = self.action_rows(current.as_ref());
        out.push(self.disc_rows(rows, |v, act, _, _| v.act(act), curve, h, window, cx));
        out
    }

    /// The size of something that throbs while keys are being recorded.
    pub(super) fn throb(&mut self, seconds: f32) -> f32 {
        if self.motion.still {
            return 1.0;
        }
        self.motion.moving = true;
        let phase = (self.motion.now.as_secs_f32() / seconds).fract();
        let there = 1.0 - (2.0 * phase - 1.0).abs();
        1.0 + 0.1 * motion::bezier(motion::EASE_IN_OUT, there)
    }
}

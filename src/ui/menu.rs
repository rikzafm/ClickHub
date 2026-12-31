//! The words in a sentence that open a list, and the list.

use super::parts::{click, underline};
use super::text::{self, Type, words};
use super::theme::*;
use super::{Page, View};
use crate::keys;
use crate::macros::Repeat;
use crate::onboard::{Binding, MOUSE_BUTTONS};
use crate::score::Key;
use crate::store::Timing;
use crate::ui::mouse::PLACES;
use gpui::{
    Anchor, AnyElement, Context, FocusHandle, Hsla, KeyDownEvent, Role, ScrollHandle, SharedString, Window, anchored,
    deferred, div, prelude::*, px,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    StartSpeed,
    ShiftSpeed,
    ReportRate,
    MacroButton,
    Repeat,
    Timing,
    NoteKey,
    NoteRelease,
    ShortcutKey,
    /// Which part of a macro new keys go in.
    Part,
    /// The profile of an app, by its place in the settings.
    AppProfile(usize),
    AppKeyboard(usize),
}

pub struct Menu {
    pub key: MenuKey,
    cursor: usize,
    typed: String,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

struct Item {
    text: String,
    /// A heading, which cannot be picked.
    head: bool,
    on: bool,
}

const RATES: [(u8, &str); 4] = [(1, "1000"), (2, "500"), (4, "250"), (8, "125")];
/// For a device that an app does not switch.
pub const STAYS: &str = "as it is";
pub const REPEATS: [(Repeat, &str); 3] = [
    (Repeat::Once, "once"),
    (Repeat::WhileHeld, "over and over while held"),
    (Repeat::Toggle, "over and over until pressed again"),
];
/// The way of playing that is not a way of repeating.
pub const IN_TWO: &str = "in two parts";
pub const PARTS: [&str; 2] = ["first part", "second part"];
pub const TIMINGS: [(Timing, &str); 3] = [
    (Timing::Typed, "timed as I typed it"),
    (Timing::Even, "evenly spaced"),
    (Timing::Fast, "as fast as it goes"),
];

/// Every key a macro can press, under headings.
fn macro_keys() -> Vec<Result<Key, &'static str>> {
    let mut out = vec![Err("Keys")];
    out.extend(keys::all().map(|k| Ok(Key::Key(k.0))));
    out.push(Err("Mouse"));
    out.extend(MOUSE_BUTTONS.iter().map(|b| Ok(Key::Mouse(b.0))));
    out.push(Err("Media and apps"));
    out.extend(keys::MEDIA.iter().map(|m| Ok(Key::Media(m.0))));
    out
}

fn shortcut_keys() -> Vec<u8> {
    let plain = keys::all().map(|k| k.0).filter(|u| *u < keys::FIRST_MODIFIER);
    std::iter::once(0).chain(plain).collect()
}

impl View {
    fn menu_items(&self, key: MenuKey) -> Vec<Item> {
        let item = |text: &str, on: bool| Item { text: text.into(), head: false, on };
        let slot = self.state.slot();
        let speeds = |chosen: usize| -> Vec<Item> {
            slot.dpi.iter().enumerate().map(|(i, d)| item(&d.to_string(), i == chosen)).collect()
        };
        match key {
            MenuKey::AppProfile(app) => {
                let now = self.state.settings().apps.get(app).and_then(|r| r.profile);
                let all = self.state.profiles().into_iter().map(|id| item(&self.state.name_of(id), now == Some(id)));
                std::iter::once(item(STAYS, now.is_none())).chain(all).collect()
            }
            MenuKey::AppKeyboard(app) => {
                let now = self.state.settings().apps.get(app).and_then(|r| r.keyboard);
                let all = self.board.profiles().into_iter().map(|id| item(&self.board.name_of(id), now == Some(id)));
                std::iter::once(item(STAYS, now.is_none())).chain(all).collect()
            }
            MenuKey::StartSpeed => speeds(slot.default_dpi),
            MenuKey::ShiftSpeed => speeds(slot.shift_dpi),
            MenuKey::ReportRate => RATES.iter().map(|r| item(r.1, slot.interval_ms == r.0)).collect(),
            MenuKey::MacroButton => {
                let here = self.macro_button().map(|b| b.1);
                let names = PLACES.iter().enumerate().map(|(i, p)| item(p.name, here == Some(i)));
                std::iter::once(item("no button yet", here.is_none())).chain(names).collect()
            }
            MenuKey::Repeat | MenuKey::Timing | MenuKey::NoteKey | MenuKey::NoteRelease | MenuKey::Part if self.macro_id.is_none() => {
                vec![]
            }
            MenuKey::Repeat => {
                let now = self.state.body(self.macro_id.unwrap_or_default()).repeat;
                let two = self.part_to_fill().is_some();
                let ways = REPEATS.iter().map(|r| item(r.1, now == r.0 && !two));
                ways.chain([item(IN_TWO, two)]).collect()
            }
            MenuKey::Part => {
                PARTS.iter().enumerate().map(|(i, p)| item(p, self.part_to_fill() == Some(i))).collect()
            }
            MenuKey::Timing => {
                let now = self.state.sheet(self.macro_id.unwrap_or_default()).timing;
                TIMINGS.iter().map(|t| item(t.1, now == t.0)).collect()
            }
            MenuKey::NoteKey => {
                let now = self.note().map(|n| n.key);
                let row = |k: Result<Key, &str>| match k {
                    Ok(k) => item(&k.name(), now == Some(k)),
                    Err(head) => Item { text: head.into(), head: true, on: false },
                };
                macro_keys().into_iter().map(row).collect()
            }
            MenuKey::NoteRelease => {
                let note = self.note();
                let (held, stuck) = note.map_or((false, false), |n| (n.held(), n.up.is_none()));
                let mut out = vec![item("at", !held && !stuck), item("when I let go of the mouse", held)];
                if stuck {
                    out.push(item("never", true));
                }
                out
            }
            MenuKey::ShortcutKey => {
                let now = match self.chosen_action() {
                    Some(Binding::Key { usage, .. }) => usage,
                    _ => 0,
                };
                let name = |u: u8| if u == 0 { "no key".into() } else { keys::name(u) };
                shortcut_keys().into_iter().map(|u| item(&name(u), now == u)).collect()
            }
        }
    }

    fn pick(&mut self, key: MenuKey, index: usize) {
        match key {
            MenuKey::AppProfile(app) => {
                if let Some(rule) = self.state.settings().apps.get(app).cloned() {
                    let id = index.checked_sub(1).map(|i| self.state.profiles()[i]);
                    self.state.set_app(&rule.exe, &rule.name, id);
                }
            }
            MenuKey::AppKeyboard(app) => {
                if let Some(rule) = self.state.settings().apps.get(app).cloned() {
                    let id = index.checked_sub(1).map(|i| self.board.profiles()[i]);
                    self.state.set_app_keyboard(&rule.exe, &rule.name, id);
                }
            }
            MenuKey::StartSpeed => self.state.set_start_speed(index),
            MenuKey::ShiftSpeed => self.state.set_shift_speed(index),
            MenuKey::ReportRate => self.state.set_interval(RATES[index].0),
            MenuKey::MacroButton => {
                let from = self.macro_button();
                if let Some(id) = self.macro_id {
                    self.state.move_macro(id, from, index.checked_sub(1));
                    self.macro_place = index.checked_sub(1).map(|b| (0, b));
                }
            }
            MenuKey::Repeat => {
                if let Some(id) = self.macro_id {
                    self.first_part = false;
                    self.two_parts = (index == REPEATS.len()).then_some(id);
                    match REPEATS.get(index) {
                        Some(way) => self.state.set_repeat(id, way.0),
                        None => self.state.split_in_two(id),
                    }
                    self.selected_event = None;
                }
            }
            MenuKey::Timing => {
                if let Some(id) = self.macro_id {
                    self.state.set_timing(id, TIMINGS[index].0);
                }
            }
            MenuKey::Part => self.first_part = index == 0,
            MenuKey::NoteKey => {
                if let Some(Ok(new)) = macro_keys().into_iter().nth(index) {
                    self.rekey_note(|s, down| s.change_key(down, new));
                }
            }
            MenuKey::NoteRelease => match index {
                0 => self.retime_note(|s, down| s.time(down)),
                1 => self.retime_note(|s, down| s.hold(down)),
                _ => {}
            },
            MenuKey::ShortcutKey => {
                let mods = match self.chosen_action() {
                    Some(Binding::Key { mods, .. }) => mods,
                    _ => 0,
                };
                self.put_shortcut(mods, shortcut_keys()[index]);
            }
        }
    }

    pub fn open_menu(&mut self, key: MenuKey, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.menu_items(key).iter().position(|i| i.on).unwrap_or(0);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_top_of_item(cursor.saturating_sub(3));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.menu = Some(Menu { key, cursor, typed: String::new(), focus, scroll });
        cx.notify();
    }

    fn finish_menu(&mut self, pick: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        if let Some(index) = pick
            && self.menu_items(menu.key).get(index).is_some_and(|i| !i.head && !i.on)
        {
            self.pick(menu.key, index);
        }
        if let Some(handle) = self.handles.get(&SharedString::from(menu_id(menu.key))) {
            window.focus(handle, cx);
        }
        cx.notify();
    }

    fn menu_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.menu.as_ref().map(|m| m.key) else { return };
        let items = self.menu_items(key);
        let Some(menu) = &mut self.menu else { return };
        cx.stop_propagation();
        let mut go = |by: isize| {
            let mut at = menu.cursor as isize;
            loop {
                at += by;
                match items.get(at as usize) {
                    None => return,
                    Some(i) if i.head => {}
                    Some(_) => break,
                }
            }
            menu.cursor = at as usize;
        };
        match event.keystroke.key.as_str() {
            "up" => go(-1),
            "down" => go(1),
            "enter" | "space" if menu.typed.is_empty() || event.keystroke.key == "enter" => {
                let at = menu.cursor;
                return self.finish_menu(Some(at), window, cx);
            }
            "escape" | "tab" => return self.finish_menu(None, window, cx),
            "backspace" => {
                menu.typed.pop();
            }
            _ => {
                // Typing goes to the first item that starts that way.
                let typed = event.keystroke.key_char.clone().unwrap_or_default().to_lowercase();
                let find = |text: &str| {
                    items.iter().position(|i| !i.head && i.text.to_lowercase().starts_with(text))
                };
                let longer = menu.typed.clone() + &typed;
                if let Some(at) = find(&longer) {
                    (menu.typed, menu.cursor) = (longer, at);
                } else if let Some(at) = find(&typed) {
                    (menu.typed, menu.cursor) = (typed, at);
                }
            }
        }
        menu.scroll.scroll_to_item(menu.cursor);
        cx.notify();
    }

    /// A word in a sentence that opens a list. Returns it with its width.
    pub(super) fn word(
        &mut self,
        key: MenuKey,
        text: &str,
        kind: Type,
        color: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, f32) {
        self.word_in(f32::INFINITY, key, text, kind, color, window, cx)
    }

    /// The same, cut off if it is wider than `room`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn word_in(
        &mut self,
        room: f32,
        key: MenuKey,
        text: &str,
        kind: Type,
        color: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, f32) {
        let inner = Type { weight: HEAVY, ..kind };
        let shown = text::fit(window, text, inner, room);
        let label = format!("{}: {text}", self.menu_label(key));
        let word = self
            .press(menu_id(key), label, color, window, cx)
            .role(Role::ComboBox)
            .aria_expanded(self.menu.as_ref().is_some_and(|m| m.key == key))
            .child(underline(kind, color))
            .on_click(click(cx, move |v, w, cx| v.open_menu(key, w, cx)))
            .child(words(shown.clone(), inner, color));
        let width = text::width(window, &shown, inner);
        (div().relative().child(word).children(self.menu_for(key, window, cx)).into_any_element(), width)
    }

    /// The open list, if it belongs to `key`.
    pub(super) fn menu_for(&mut self, key: MenuKey, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref().filter(|m| m.key == key)?;
        let (focus, scroll, cursor) = (menu.focus.clone(), menu.scroll.clone(), menu.cursor);
        // On the dark disc the list is light, elsewhere it is dark.
        let light = key == MenuKey::ShortcutKey || self.page == Page::Lights;
        let (back, front) = if light { (rgb(CREAM), rgb(INK)) } else { (rgb(INK), rgb(CREAM)) };
        let page = self.page_color();
        let rows = self.menu_items(key).into_iter().enumerate().map(|(i, item)| {
            let (size, weight, height) = match (item.head, item.on) {
                (true, _) => (24.0, HEAVY, 44.0),
                (_, true) => (19.0, HEAVY, 36.0),
                _ => (19.0, MEDIUM, 36.0),
            };
            let color = if item.on && !light { page } else { front };
            let row = div()
                .id(("item", i))
                .h(px(height))
                .px(px(22.0))
                .flex()
                .items_center()
                .flex_none()
                .child(words(item.text.clone(), Type::new(size, weight), color));
            if item.head {
                return row.role(Role::Label).aria_label(item.text);
            }
            row.role(Role::ListBoxOption)
                .debug_selector(|| item.text.clone())
                .aria_label(item.text)
                .aria_selected(item.on)
                .cursor_pointer()
                .when(i == cursor, |d| d.bg(front.alpha(0.16)).aria_active_descendant())
                .hover(|s| s.bg(front.alpha(0.16)))
                .on_click(cx.listener(move |v, _, w, cx| v.finish_menu(Some(i), w, cx)))
        });
        let list = div()
            .id("menu")
            .role(Role::ListBox)
            .aria_label(self.menu_label(key))
            .track_focus(&focus)
            .on_key_down(cx.listener(Self::menu_key_down))
            .on_mouse_down_out(cx.listener(|v, _, w, cx| v.finish_menu(None, w, cx)))
            .occlude()
            .bg(back)
            .rounded(px(26.0))
            .py(px(14.0))
            .min_w(px(120.0))
            .child(
                div().id("items").max_h(px(306.0)).flex().flex_col().overflow_y_scroll().track_scroll(&scroll).children(rows),
            );
        // The sentences are low on the page, so their lists open upwards and leave them readable.
        let up = !matches!(key, MenuKey::ShortcutKey | MenuKey::AppProfile(_) | MenuKey::AppKeyboard(_));
        let corner = if up { Anchor::BottomLeft } else { Anchor::TopLeft };
        let place = anchored().anchor(corner).snap_to_window_with_margin(px(16.0)).child(div().py(px(6.0)).child(list));
        let spot = div().absolute().left(px(-22.0)).map(|d| if up { d.top_0() } else { d.top_full() });
        Some(spot.child(deferred(place).with_priority(2)).into_any_element())
    }
}

fn menu_id(key: MenuKey) -> String {
    let id = match key {
        MenuKey::AppProfile(app) => return format!("word app {app}"),
        MenuKey::AppKeyboard(app) => return format!("word app {app} keyboard"),
        MenuKey::StartSpeed => "word start speed",
        MenuKey::ShiftSpeed => "word shift speed",
        MenuKey::ReportRate => "word report rate",
        MenuKey::MacroButton => "word button",
        MenuKey::Repeat => "word repeat",
        MenuKey::Timing => "word timing",
        MenuKey::NoteKey => "word key",
        MenuKey::NoteRelease => "word released",
        MenuKey::ShortcutKey => "word shortcut key",
        MenuKey::Part => "word part",
    };
    id.into()
}

impl View {
    fn menu_label(&self, key: MenuKey) -> String {
        let label = match key {
            MenuKey::AppProfile(app) | MenuKey::AppKeyboard(app) => {
                let name = self.state.settings().apps.get(app).map_or("", |r| &r.name);
                let device = if matches!(key, MenuKey::AppProfile(_)) { "Mouse" } else { "Keyboard" };
                return format!("{device} profile for {name}");
            }
        MenuKey::StartSpeed => "Start speed",
        MenuKey::ShiftSpeed => "Shift speed",
        MenuKey::ReportRate => "Report rate",
        MenuKey::MacroButton => "Button",
        MenuKey::Repeat => "Repeat",
        MenuKey::Timing => "Timing",
        MenuKey::NoteKey => "Key",
        MenuKey::NoteRelease => "Released",
        MenuKey::ShortcutKey => "Shortcut key",
        MenuKey::Part => "New keys go in",
        };
        label.into()
    }
}

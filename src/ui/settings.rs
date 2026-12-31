//! The settings page: how ClickHub itself behaves, and which apps have their own profile.

use super::icon::IconOf;
use super::menu::{MenuKey, STAYS};
use super::parts::{announced, at, click, count_lines, paragraph};
use super::rows::Row;
use super::text::{Type, fit, width, words};
use super::theme::*;
use super::{Curve, DISC, Device, Disc, Life, View};
use crate::apps;
use crate::desktop::{self, Program};
use crate::{fuzzy, tray};
use gpui::{AnyElement, Context, PathPromptOptions, Role, Window, div, prelude::*, px};

/// Room for the icon of an app, and between the columns after it.
const ICON: f32 = 38.0;
const GAP: f32 = 28.0;

/// Make columns fit in `room`, by taking it from the widest.
fn share(columns: &mut [f32], room: f32) {
    let (mut left, mut count) = (room, columns.len());
    let mut sorted = columns.to_vec();
    sorted.sort_by(f32::total_cmp);
    for width in sorted {
        if width * count as f32 > left {
            let most = (left / count as f32).max(0.0);
            columns.iter_mut().for_each(|c| *c = c.min(most));
            return;
        }
        (left, count) = (left - width, count - 1);
    }
}

const GROUPS: [&str; 2] = ["Open now", "On this PC"];

#[derive(Clone)]
pub(super) enum Pick {
    Fold(usize),
    Program(Program),
    ClearSearch,
}

impl View {
    fn set_starts(&mut self, on: bool) {
        if self.life == Life::App {
            desktop::start_with_windows(on);
            self.starts = desktop::starts_with_windows();
        } else {
            self.starts = on;
        }
        if self.starts && !self.state.settings().tray {
            // What starts with Windows is the tray.
            self.set_tray(true);
        }
    }

    fn set_tray(&mut self, on: bool) {
        self.state.set_tray(on);
        self.watch_apps();
        if self.life == Life::App {
            if on {
                let _ = tray::start();
            } else {
                tray::stop();
            }
        }
        if !on && self.starts {
            self.set_starts(false);
        }
    }

    pub(super) fn settings_page(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (ink, cream, page) = (rgb(INK), rgb(CREAM), self.page_color());
        let room = w - 40.0 - 480.0;
        let small = Type::new(18.0, MEDIUM);
        let tray = self.state.settings().tray;
        let mut out: Vec<AnyElement> = Vec::new();

        // A low window needs its room for the list.
        let low = h < 760.0;
        let (first, gap, top) = if low { (100.0, 8.0, 254.0) } else { (128.0, 20.0, 324.0) };
        let mut switches = at(40.0, first).flex().flex_col().items_start().gap(px(gap));
        type Switch = (&'static str, &'static str, bool, fn(&mut View));
        let all: [Switch; 2] = [
            ("Start when I sign in", "Only the tray icon, not this window.", self.starts, |v| v.set_starts(!v.starts)),
            (
                "Stay in the tray when closed",
                "It keeps your apps on their profiles and uses next to nothing.",
                tray,
                |v| v.set_tray(!v.state.settings().tray),
            ),
        ];
        for (name, about, on, flip) in all {
            let dot = div().flex_none().size(px(28.0)).rounded(px(14.0)).border_4().border_color(ink).when(on, |d| d.bg(ink));
            let switch = self
                .press(name, name, ink, window, cx)
                .role(Role::Switch)
                .aria_toggled(on.into())
                .aria_description(about)
                .flex()
                .items_start()
                .gap(px(14.0))
                .child(dot.mt(px(6.0)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(words(name, Type::new(32.0, HEAVY).tight(-0.02), ink))
                        .child(words(about, small, ink)),
                )
                .on_click(click(cx, move |v, _, _| flip(v)));
            switches = switches.child(switch);
        }
        out.push(switches.into_any_element());

        let about = match () {
            _ if !tray => "This only works while ClickHub stays in the tray.",
            _ if self.state.g_hub_in_control() => "The keyboard switches when you use one of these. The mouse does once ClickHub has taken over from G HUB.",
            _ => "Mouse and keyboard switch for these, and stay as they are in any other app.",
        };
        let title = "Apps with their own profile";
        let about_height = count_lines(about, small, room + 80.0, window) as f32 * small.line;
        let about_lines = paragraph(about, small, ink, room + 80.0, false, window);
        out.push(
            at(40.0, top)
                .child(announced("apps title", title, words(title, Type::new(32.0, HEAVY).tight(-0.02), ink)))
                .child(announced("apps about", about, about_lines))
                .into_any_element(),
        );

        // As many as there is room for above the button at the bottom left; the rest scroll.
        const LINE: f32 = 40.0;
        let rules = self.state.settings().apps.clone();
        let head = if rules.is_empty() { 0.0 } else { 28.0 };
        let head_top = top + 40.0 + about_height + if low { 6.0 } else { 18.0 };
        let list_top = head_top + head;
        let space = h - 34.0 - 104.0 - 24.0 - 48.0 - 14.0 - list_top;
        let shown = (rules.len() as f32 * LINE).min(space.max(LINE));
        let kind = Type::new(25.0, MEDIUM).line(LINE);
        let heavy = Type { weight: HEAVY, ..kind };
        let remove = Type::new(19.0, BOLD).level_with(kind);
        let remove_width = width(window, "Remove", remove);
        let names: Vec<[String; 3]> = rules
            .iter()
            .map(|r| {
                let mouse = r.profile.map_or(STAYS.into(), |id| self.state.name_of(id));
                [r.name.clone(), mouse, r.keyboard.map_or(STAYS.into(), |id| self.board.name_of(id))]
            })
            .collect();
        // Up to where the mouse leans, in three columns after the icon.
        let heads = ["", "Mouse", "Keyboard"];
        let head_kind = Type::new(18.0, BOLD);
        let mut columns = [0, 1, 2].map(|c| {
            let widest = names.iter().map(|n| width(window, &n[c], heavy)).fold(0.0, f32::max);
            widest.max(width(window, heads[c], head_kind)).ceil() + 1.0
        });
        share(&mut columns, w - 515.0 - ICON - remove_width - 3.0 * GAP);
        let mut titles = at(40.0 + ICON, head_top).flex().gap(px(GAP));
        for (title, column) in heads.into_iter().zip(columns) {
            titles = titles.child(div().flex_none().w(px(column)).opacity(0.74).child(words(title, head_kind, ink)));
        }
        if !rules.is_empty() {
            out.push(titles.into_any_element());
        }
        let mut lines = Vec::new();
        for (i, rule) in rules.iter().enumerate() {
            let app = fit(window, &rule.name, heavy, columns[0]);
            let icon = self.icon(&IconOf::App(rule.exe.clone()), &rule.name, 28.0, ink, page, window, cx);
            let icon = div().flex_none().w(px(ICON)).h(px(LINE)).flex().items_center().child(icon);
            let exe = rule.exe.clone();
            let button = self
                .press(format!("remove app {i}"), format!("Remove {}", rule.name), ink, window, cx)
                .opacity(0.74)
                .hover(|s| s.opacity(1.0))
                .child(words("Remove", remove, ink))
                .on_click(click(cx, move |v, _, _| v.state.remove_app(&exe)));
            let column = |i: usize| div().flex_none().w(px(columns[i])).mr(px(GAP)).flex();
            let mut line = div().flex_none().h(px(LINE)).flex().items_start().child(icon).child(column(0).child(words(app, heavy, ink)));
            for (c, key) in [(1, MenuKey::AppProfile(i)), (2, MenuKey::AppKeyboard(i))] {
                line = line.child(column(c).child(self.word_in(columns[c], key, &names[i][c], kind, ink, window, cx).0));
            }
            lines.push(line.child(button));
        }
        out.push(
            // The extra at the left keeps the focus ring whole.
            at(30.0, list_top)
                .id("apps")
                .role(Role::List)
                .aria_label("Apps with their own profile")
                .w(px(room + 80.0))
                .h(px(shown))
                .pl(px(10.0))
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .children(lines)
                .into_any_element(),
        );

        let label = "+ Add an app";
        let heavy = Type::new(18.0, HEAVY);
        let wide = width(window, label, heavy) + 42.0;
        let (add, k) = self.bubble("add app", "Add an app", (0.0, 0.0), 48.0, ink, ink, window, cx);
        let add = add
            .left(px(40.0 + wide / 2.0 * (1.0 - k)))
            .top(px(list_top + shown + 14.0 + 24.0 * (1.0 - k)))
            .w(px(wide * k))
            .child(words(label, heavy.scaled(k), cream))
            .on_click(click(cx, |v, _, _| v.open_programs()));
        out.push(add.into_any_element());
        out
    }

    pub fn open_programs(&mut self) {
        self.stop_recording();
        let mut open = desktop::open_programs();
        let known = |p: &Program, list: &[Program]| list.iter().any(|o| o.exe == p.exe);
        let mut others: Vec<Program> = Vec::new();
        for (name, path) in apps::in_start_menu() {
            let program = Program { name, exe: desktop::exe_name(&path), path };
            // The Start menu has the better name for a program that is open as well.
            if let Some(same) = open.iter_mut().find(|o| o.exe == program.exe) {
                same.name = program.name;
            } else if !known(&program, &others) {
                others.push(program);
            }
        }
        self.programs = [open, others];
        self.disc = Some(Disc::Programs);
        self.disc_open = true;
        self.query.clear();
        self.group = Some(Some(0));
        self.actions_scroll = gpui::ScrollHandle::new();
    }

    /// For tests and pictures, which should not depend on this PC.
    #[doc(hidden)]
    pub fn offer_programs(&mut self, open: Vec<Program>, others: Vec<Program>) {
        self.programs = [open, others];
    }

    fn give_profile(&mut self, program: &Program, cx: &mut Context<Self>) {
        self.keep_icon(&program.exe, program.path.clone(), cx);
        // Of the device that was looked at last. The other stays as it is until that is changed.
        if self.device == Device::Keyboard {
            self.state.set_app_keyboard(&program.exe, &program.name, Some(self.board.current()));
        } else {
            self.state.set_app(&program.exe, &program.name, Some(self.state.current()));
        }
        self.close_disc();
    }

    fn program_rows(&self) -> Vec<Row<Pick>> {
        let rules = &self.state.settings().apps;
        let row = |p: &Program| {
            let rule = rules.iter().find(|r| r.exe == p.exe);
            let mouse = rule.and_then(|r| r.profile).map(|id| self.state.name_of(id));
            let keyboard = rule.and_then(|r| r.keyboard).map(|id| self.board.name_of(id));
            let about = mouse.into_iter().chain(keyboard).collect::<Vec<_>>().join(" and ");
            Row { on: rule.is_some(), icon: Some(IconOf::File(p.path.clone())), ..Row::new(&p.name, about, Pick::Program(p.clone())) }
        };
        if !self.query.trim().is_empty() {
            let all: Vec<&Program> = self.programs.iter().flatten().collect();
            let text: Vec<String> = all.iter().map(|p| format!("{} {}", p.name, p.exe)).collect();
            let hits = fuzzy::search(&self.query, text.iter().map(String::as_str));
            let mut rows: Vec<Row<Pick>> = hits.into_iter().map(|i| row(all[i])).collect();
            if rows.is_empty() {
                rows.push(Row::new("No match. Try fewer letters.", "", Pick::ClearSearch));
            }
            return rows;
        }
        let mut rows = Vec::new();
        for (g, name) in GROUPS.iter().enumerate() {
            let open = self.group == Some(Some(g));
            rows.push(Row::group(name, Pick::Fold(g), open));
            if open {
                rows.extend(self.programs[g].iter().map(row));
            }
        }
        rows
    }

    fn pick_program(&mut self, pick: Pick, _: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::Fold(group) => {
                self.group = Some((self.group != Some(Some(group))).then_some(group));
                let rows = self.program_rows();
                self.keep_row(&rows, |p| matches!(p, Pick::Fold(g) if *g == group));
            }
            Pick::Program(program) => self.give_profile(&program, cx),
            Pick::ClearSearch => self.query.clear(),
        }
    }

    /// Enter in the search field takes the best match.
    pub(super) fn pick_best_program(&mut self, cx: &mut Context<Self>) {
        if let Some(Row { act: Pick::Program(program), .. }) = self.program_rows().into_iter().next() {
            self.give_profile(&program, cx);
        }
    }

    pub(super) fn program_picker(&mut self, curve: Curve, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (cream, page) = (rgb(CREAM), self.page_color());
        let mut out: Vec<AnyElement> = Vec::new();

        let left = curve.at(96.0, 46.0);
        let title = "Pick an app";
        let (name, device) = match self.device {
            Device::Keyboard => (self.board.name_of(self.board.current()), "keyboard"),
            _ => (self.state.slot().display_name(self.state.current()), "mouse"),
        };
        let now = format!("It gets {name} on the {device}. You can change that.");
        out.push(
            at(left, 82.0)
                .child(announced("picker title", title, words(title, Type::new(38.0, HEAVY).tight(-0.02).line(41.8), cream)))
                .child(div().mt(px(4.0)).child(announced(
                    "picker now",
                    &now,
                    paragraph(&now, Type::new(18.0, MEDIUM), page, DISC - left - 30.0, false, window),
                )))
                .into_any_element(),
        );

        let left = curve.at(195.0, 46.0);
        let text = "Choose a program file";
        let (browse, k) = self.bubble("browse", text, (left + 29.0, 211.0), 58.0, page, cream, window, cx);
        let bar = |w: f32| div().w(px(w * k)).h(px(4.0 * k)).rounded(px(2.0 * k)).bg(rgb(INK));
        let browse = browse.gap(px(5.0 * k)).child(bar(24.0)).child(bar(24.0)).child(bar(24.0)).on_click(click(cx, |_, _, cx| {
            let options = PathPromptOptions { files: true, directories: false, multiple: false, prompt: None };
            let answer = cx.prompt_for_paths(options);
            cx.spawn(async move |view, cx| {
                let Ok(Ok(Some(paths))) = answer.await else { return };
                let Some(path) = paths.into_iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))) else {
                    return;
                };
                let program = Program { name: desktop::described(&path), exe: desktop::exe_name(&path), path };
                let _ = view.update(cx, |v, cx| {
                    v.give_profile(&program, cx);
                    cx.notify();
                });
            })
            .detach();
        }));
        out.push(browse.into_any_element());
        out.push(
            at(left + 74.0, 182.0)
                .h(px(58.0))
                .flex()
                .flex_col()
                .justify_center()
                .child(words(text, Type::new(21.0, BOLD), cream))
                .child(words("If it is not in the list", Type::new(18.0, MEDIUM), cream.alpha(0.74)))
                .into_any_element(),
        );
        out.push(self.find_field("Find an app", curve, window, cx));
        let rows = self.program_rows();
        out.push(self.disc_rows(rows, Self::pick_program, curve, h, window, cx));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::share;

    #[test]
    fn the_widest_columns_give_way() {
        let shared = |mut columns: [f32; 3], room| {
            share(&mut columns, room);
            columns
        };
        assert_eq!(shared([100.0, 50.0, 80.0], 300.0), [100.0, 50.0, 80.0]);
        assert_eq!(shared([200.0, 50.0, 180.0], 250.0), [100.0, 50.0, 100.0]);
        assert_eq!(shared([200.0, 50.0, 90.0], 300.0), [160.0, 50.0, 90.0]);
    }
}

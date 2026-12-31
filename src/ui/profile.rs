//! The disc for one profile: its name, whether it is used, backups and starting over.

use super::field::Look;
use super::parts::{announced, at, chosen, click, paragraph, scrolled};
use super::text::{Type, words};
use super::theme::*;
use super::{Asking, Curve, DISC, FieldKey, View};
use crate::onboard::{MAX_NAME, SLOTS};
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};
use gpui::{AnyElement, Context, Role, Window, div, prelude::*, px};
use std::path::Path;

/// When a backup was made, from its file name: day and time.
fn backup_label(path: &Path, today: NaiveDate) -> (String, String) {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let Some(made) = stem.get(..19).and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H-%M-%S").ok()) else {
        return (stem.into_owned(), String::new());
    };
    let day = match (today - made.date()).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ if made.year() == today.year() => made.format("%-d %B").to_string(),
        _ => made.format("%-d %B %Y").to_string(),
    };
    (day, made.format("%H:%M").to_string())
}

/// Something that is asked before it is done.
pub(super) struct Question {
    pub text: String,
    pub yes: &'static str,
    pub act: fn(&mut View),
}

impl View {
    pub(super) fn profile(&mut self, curve: Curve, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (cream, ink, page) = (rgb(CREAM), rgb(INK), self.page_color());
        let slot = self.state.current();
        let mut out: Vec<AnyElement> = Vec::new();

        let left = curve.at(96.0, 46.0);
        let mut look = Look::new("Profile name", Type::new(38.0, HEAVY).tight(-0.02).line(41.8), cream);
        (look.stretch, look.limit) = (true, MAX_NAME);
        let name = self.state.slot().display_name(slot);
        let field = self.field(FieldKey::ProfileName(slot), &name, look, window, cx);
        out.push(
            at(left, 84.0).right(px(30.0)).border_b_2().border_color(cream).child(field).into_any_element(),
        );

        let left = curve.at(195.0, 46.0);
        let in_use = self.state.profile_in_use() == Some(slot);
        let ready = !in_use && self.state.connected() && !self.state.busy();
        let (label, lines): (_, &[&str]) =
            if in_use { ("In use", &["In use"]) } else { ("Use it now", &["Use it", "now"]) };
        let fill = if in_use { gpui::transparent_black() } else { page };
        let (button, k) = self.bubble("use it", label, (left + 42.0, 208.0), 84.0, fill, cream, window, cx);
        let kind = Type::new(19.0, HEAVY).line(19.95).scaled(k);
        let button = button
            .when(!ready, |b| b.cursor_default())
            .when(!ready && !in_use, |b| b.opacity(0.45))
            .children(lines.iter().map(|l| words(*l, kind, if in_use { cream } else { ink })))
            .when(ready, |b| b.on_click(click(cx, |v, _, _| v.state.use_profile())));
        out.push(button.into_any_element());

        let switch_left = left + 84.0 + 16.0;
        if self.state.is_on_mouse(slot) {
            let on = self.state.slot().enabled;
            let stuck = on && !self.state.can_leave_cycle();
            let text = "Include when cycling profiles";
            let dot = div().flex_none().size(px(24.0)).rounded(px(12.0)).border_3().border_color(cream).when(on, |d| d.bg(page));
            let switch = self
                .press("cycling", text, cream, window, cx)
                .role(Role::Switch)
                .aria_toggled(on.into())
                .when(stuck, |b| b.aria_description("At least one profile has to stay in the cycle"))
                .absolute()
                .left(px(switch_left))
                .top(px(166.0))
                .h(px(84.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(dot)
                .child(paragraph(
                    if stuck { "The last one that cycles, so it has to stay in" } else { text },
                    Type::new(18.0, MEDIUM),
                    cream,
                    DISC - switch_left - 36.0 - 30.0,
                    false,
                    window,
                ))
                .on_click(click(cx, |v, _, _| v.state.toggle_cycling()));
            out.push(switch.into_any_element());
        } else {
            let text = "It waits on this PC. Using it puts it on the mouse, in place of the one you used longest ago.";
            let kind = Type::new(17.0, MEDIUM);
            let lines = paragraph(text, kind, cream, DISC - switch_left - 30.0, false, window);
            out.push(
                at(switch_left, 166.0)
                    .h(px(84.0))
                    .flex()
                    .items_center()
                    .child(announced("where it is", text, lines))
                    .into_any_element(),
            );
        }

        self.backups(curve, h, &mut out, window, cx);

        let name = self.state.slot().display_name(slot);
        let on_mouse = self.state.is_on_mouse(slot);
        let asking = self.asking.map(|asking| match asking {
            Asking::Reset => Question {
                text: if on_mouse {
                    "Buttons, lights, speeds and name go back to Logitech’s. Nothing changes on the mouse until you save.".into()
                } else {
                    "Buttons, lights, speeds and name go back to Logitech’s.".into()
                },
                yes: "Yes, reset it",
                act: |v| v.state.reset_slot(),
            },
            Asking::Delete => {
                let next = self.state.next_in_line().filter(|_| on_mouse).map(|id| self.state.name_of(id));
                let next = next.map_or(String::new(), |n| format!(" {n} takes its place on the mouse."));
                Question {
                    text: format!("{name} is gone for good. Its macros stay.{next}"),
                    yes: "Yes, delete it",
                    act: |v| v.state.delete_profile(),
                }
            }
        });
        let copy = self.state.can_add_profile();
        let delete = self.state.can_delete_profile();
        out.push(self.last_choices(curve, h, asking, copy.then_some(|v| v.state.copy_profile()), delete, window, cx));
        out
    }

    /// At the bottom of a profile's disc: to copy, reset or delete it, or what is asked before that.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn last_choices(
        &mut self,
        curve: Curve,
        h: f32,
        asking: Option<Question>,
        copy: Option<fn(&mut View)>,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (cream, page) = (rgb(CREAM), self.page_color());
        let left = curve.at(h - 60.0, 40.0);
        let small = Type::new(18.0, BOLD);
        let bottom = div().absolute().left(px(left)).right(px(40.0)).bottom(px(48.0));
        if let Some(Question { text, yes: label, act }) = asking {
            let yes = self.press(label, label, cream, window, cx).py(px(8.0));
            let yes = yes.child(words(label, Type::new(18.0, HEAVY), page)).on_click(click(cx, move |v, _, _| {
                act(v);
                v.close_disc();
                v.look_afresh();
            }));
            let no = self.quiet("Keep it", small, cream, false, window, cx).py(px(8.0));
            let no = no.on_click(click(cx, |v, _, _| (v.asking, v.refocus) = (None, true)));
            return bottom
                .child(announced("asking", &text, paragraph(&text, Type::new(16.0, MEDIUM), cream, DISC - left - 40.0, false, window)))
                .child(div().flex().gap(px(22.0)).child(yes).child(no))
                .into_any_element();
        }
        let mut choices = div().flex().gap(px(22.0));
        if let Some(copy) = copy {
            let choice = self.last_choice("Make a copy", "Copy", window, cx);
            choices = choices.child(choice.on_click(click(cx, move |v, _, _| {
                copy(v);
                v.look_afresh();
            })));
        }
        for (label, short, ask) in [("Reset to factory settings", "Reset", Asking::Reset), ("Delete this profile", "Delete", Asking::Delete)] {
            if ask == Asking::Reset || delete {
                let choice = self.last_choice(label, short, window, cx);
                choices = choices.child(choice.on_click(click(cx, move |v, _, _| (v.asking, v.refocus) = (Some(ask), true))));
            }
        }
        bottom.child(choices).into_any_element()
    }

    fn last_choice(&mut self, label: &'static str, short: &'static str, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        self.press(label, label, rgb(CREAM), window, cx)
            .py(px(8.0))
            .opacity(0.74)
            .hover(|s| s.opacity(1.0))
            .child(words(short, Type::new(18.0, BOLD), rgb(CREAM)))
    }

    fn backups(&mut self, curve: Curve, h: f32, out: &mut Vec<AnyElement>, window: &mut Window, cx: &mut Context<Self>) {
        let (cream, ink, page) = (rgb(CREAM), rgb(INK), self.page_color());
        let left = curve.at(330.0, 46.0);
        let files = self.backup_files.clone();
        let about = if files.is_empty() {
            "A copy is kept before every save. There are none yet."
        } else if self.state.profiles().len() > SLOTS {
            "A copy is kept before every save. Restoring replaces the five on the mouse."
        } else {
            "A copy is kept before every save. Restoring replaces all five profiles."
        };
        let about_kind = Type::new(16.0, MEDIUM);
        let text = paragraph(about, about_kind, cream.alpha(0.8), DISC - left - 30.0, false, window);
        out.push(
            at(left, 296.0)
                .child(announced("backups title", "Backups", words("Backups", Type::new(27.0, HEAVY), cream)))
                .child(div().mt(px(4.0)).child(announced("backups about", about, text)))
                .into_any_element(),
        );

        // As many rows as fit above the buttons; the rest scroll.
        let top = 296.0 + 33.75 + 4.0 + 40.0 + 10.0;
        let reserved = if self.asking.is_some() { 160.0 } else { 90.0 };
        let below = 62.0;
        let room = ((h - reserved - below - top) / 42.0).floor().max(1.0);
        // Half a row at the end shows that there is more.
        let shown = if files.len() as f32 > room { room - 0.5 } else { files.len() as f32 } * 42.0;
        let today = Local::now().date_naive();
        let mut y = top - scrolled(&self.backups_scroll, files.len() as f32 * 42.0, shown);
        let mut rows = Vec::new();
        for (i, file) in files.iter().enumerate() {
            let on = self.picked_backup == Some(i);
            let (mut day, time) = backup_label(file, today);
            if i + 1 == files.len() && files.len() > 1 {
                day += ", the oldest";
            }
            let row_left = curve.at((y + 21.0).clamp(330.0, h), 24.0).max(left);
            y += 42.0;
            let kind = Type::new(18.0, if on { HEAVY } else { MEDIUM });
            let color = if on { page } else { cream };
            let row = self.press(format!("backup {i}"), format!("{day}, {time}"), cream, window, cx);
            rows.push(
                chosen(row, on)
                    .flex_none()
                    .h(px(42.0))
                    .pl(px(row_left))
                    .pr(px(40.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .opacity(if on { 1.0 } else { 0.74 })
                    .hover(|s| s.opacity(1.0))
                    .child(div().debug_selector(|| format!("text of backup {i}")).child(words(day, kind, color)))
                    .child(words(time, kind, color))
                    .on_click(click(cx, move |v, _, _| v.picked_backup = (!on).then_some(i))),
            );
        }
        out.push(
            at(0.0, top)
                .id("backups")
                .role(Role::RadioGroup)
                .aria_label("Backups")
                .right_0()
                .h(px(shown))
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.backups_scroll)
                .children(rows)
                .into_any_element(),
        );

        let bottom = top + shown + 14.0;
        let mut row = at(curve.at((bottom + 24.0).max(330.0), 24.0).max(left), bottom).flex().items_center().gap(px(22.0));
        if let Some(file) = self.picked_backup.and_then(|i| files.get(i)).cloned() {
            let ready = self.state.connected() && !self.state.busy();
            let restore = self
                .press("restore", "Restore this one", cream, window, cx)
                .h(px(48.0))
                .px(px(24.0))
                .rounded(px(24.0))
                .bg(page)
                .flex()
                .items_center()
                .when(!ready, |b| b.opacity(0.45).cursor_default())
                .child(words("Restore this one", Type::new(18.0, HEAVY), ink))
                .on_click(click(cx, move |v, _, _| {
                    if ready {
                        v.state.restore(file.clone());
                        v.linked = None;
                        v.close_disc();
                    }
                }));
            row = row.child(restore);
        }
        let folder = self.quiet("Open folder", Type::new(18.0, BOLD), cream, false, window, cx).py(px(8.0));
        let folder = folder.on_click(click(cx, |v, _, _| {
            let dir = v.state.store.backup_dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("explorer").arg(dir).spawn();
        }));
        out.push(row.child(folder).into_any_element());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backups_are_named_by_day() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let label = |name: &str| backup_label(Path::new(name), today);
        assert_eq!(label("2026-12-31 03-50-07.123.json"), ("Today".into(), "03:50".into()));
        assert_eq!(label("2026-12-30 22-41-00.000.json").0, "Yesterday");
        assert_eq!(label("2026-12-09 22-41-00.000.json").0, "9 December");
        assert_eq!(label("2025-12-09 22-41-00.000.json").0, "9 December 2025");
        assert_eq!(label("mine.json"), ("mine".into(), String::new()));
    }
}

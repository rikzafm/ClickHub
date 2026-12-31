//! The list on the disc: a field to search with, and rows that follow the disc's edge.

use super::field::Look;
use super::icon::IconOf;
use super::parts::{at, chosen, click, scrolled};
use super::text::{Type, fit, words};
use super::theme::*;
use super::{Curve, DISC, FieldKey, View};
use gpui::{AnyElement, Context, Role, Window, div, prelude::*, px};

const TOP: f32 = 326.0;
const BELOW: f32 = 40.0;

/// One line of the list, and what it does.
pub(super) struct Row<A> {
    pub name: String,
    pub about: String,
    pub act: A,
    /// Big, like the name of a group.
    pub head: bool,
    /// It folds a group open and shut.
    pub folds: bool,
    pub on: bool,
    pub icon: Option<IconOf>,
}

impl<A> Row<A> {
    pub fn new(name: impl Into<String>, about: impl Into<String>, act: A) -> Self {
        Self { name: name.into(), about: about.into(), act, head: false, folds: false, on: false, icon: None }
    }

    pub fn group(name: &str, act: A, open: bool) -> Self {
        Self { head: true, folds: true, on: open, ..Self::new(name, "", act) }
    }

    fn height(&self) -> f32 {
        if self.head { 46.0 } else { 38.0 }
    }
}

impl View {
    /// Scroll back up to a row that has slipped out at the top, because a group above it closed.
    pub(super) fn keep_row<A>(&mut self, list: &[Row<A>], row: impl Fn(&A) -> bool) {
        let before = list.iter().take_while(|r| !row(&r.act)).map(Row::height).sum::<f32>();
        if before < -f32::from(self.actions_scroll.offset().y) {
            self.actions_scroll.set_offset(gpui::point(px(0.0), px(-before)));
        }
    }

    /// The search field above the list.
    pub(super) fn find_field(
        &mut self,
        label: &'static str,
        curve: Curve,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cream = rgb(CREAM);
        let mut look = Look::new(label, Type::new(24.0, MEDIUM), cream);
        (look.placeholder, look.stretch) = (label.into(), true);
        let query = self.query.clone();
        let find = self.field(FieldKey::FindAction, &query, look, window, cx);
        at(curve.at(285.0, 46.0), 268.0)
            .right(px(40.0))
            .h(px(44.0))
            .flex()
            .items_center()
            .border_b_2()
            .border_color(cream)
            .child(find)
            .into_any_element()
    }

    pub(super) fn disc_rows<A: Clone + 'static>(
        &mut self,
        list: Vec<Row<A>>,
        run: fn(&mut View, A, &mut Window, &mut Context<View>),
        curve: Curve,
        h: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (cream, page) = (rgb(CREAM), self.page_color());
        let content = list.iter().map(Row::height).sum::<f32>() + BELOW;
        let mut y = TOP - scrolled(&self.actions_scroll, content, h - TOP);
        let mut rows = Vec::new();
        for (i, row) in list.into_iter().enumerate() {
            let height = row.height();
            let left = curve.at((y + height / 2.0).clamp(300.0, h), 46.0);
            y += height;
            // Groups have the profile's colour and what is in them does not, so neither is mistaken
            // for the other. A dot marks what is chosen.
            let color = if row.head { page } else { cream };
            let dot = (row.on && !row.folds).then(|| {
                let size = if row.head { 11.0 } else { 9.0 };
                at(left - 20.0, (height - size) / 2.0 + 1.0).size(px(size)).rounded(px(size / 2.0)).bg(page)
            });
            let kind = match (row.head, row.on) {
                (true, _) => Type::new(27.0, HEAVY),
                (_, true) => Type::new(19.0, HEAVY),
                _ => Type::new(19.0, MEDIUM),
            };
            let label = if row.about.is_empty() { row.name.clone() } else { format!("{}, {}", row.name, row.about) };
            let act = row.act.clone();
            let line = self.press(format!("action {i}"), label, cream, window, cx);
            let line = if row.folds { line.aria_expanded(row.on) } else { chosen(line, row.on) };
            let icon = row.icon.as_ref().map(|of| {
                // Only what can be seen is worth reading.
                if (0.0..h + height).contains(&y) {
                    self.icon(of, &row.name, 24.0, cream, rgb(INK), window, cx)
                } else {
                    div().size(px(24.0)).into_any_element()
                }
            });
            let room = DISC - left - 40.0 - if icon.is_some() { 34.0 } else { 0.0 };
            let about = Type::new(15.0, MEDIUM);
            // Where the disc is narrow the name comes first.
            let both = super::text::width(window, &row.name, kind) + 14.0 + super::text::width(window, &row.about, about);
            let side = if both <= room { row.about } else { String::new() };
            let name = fit(window, &row.name, kind, room);
            rows.push(
                line.relative()
                    .children(dot)
                    .w_full()
                    .flex_none()
                    .h(px(height))
                    .pl(px(left))
                    .pr(px(40.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .opacity(if row.on || row.head { 1.0 } else { 0.74 })
                    .hover(|s| s.opacity(1.0))
                    .child(
                        div()
                            .debug_selector(|| format!("text of {}", row.name))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .children(icon)
                            .child(words(name, kind, color)),
                    )
                    .child(words(side, about, color))
                    .on_click(click(cx, move |v, window, cx| run(v, act.clone(), window, cx)))
                    .into_any_element(),
            );
        }
        at(0.0, TOP)
            .id("actions")
            .role(Role::RadioGroup)
            .aria_label("Actions")
            .right_0()
            .bottom_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.actions_scroll)
            .children(rows)
            .child(div().flex_none().h(px(BELOW)))
            .into_any_element()
    }
}

//! The speed page: rings around the mouse, one per speed, that are dragged wider or tighter.

use super::field::{FieldEvent, Look};
use super::menu::MenuKey;
use super::parts::{Flow, announced, at, click, link};
use super::text::{self, Type, words};
use super::theme::*;
use super::{Drag, FieldKey, Page, View, round};
use crate::onboard::{Binding, DPI_STEP, FN_DPI_SHIFT, MAX_DPI_STEPS};
use gpui::{AnyElement, Context, KeyDownEvent, MouseButton, MouseDownEvent, Role, Window, div, prelude::*, px};

/// Where speeds go: each on a ring around the middle of the left edge, one per row.
#[derive(Clone, Copy)]
struct Rings {
    middle: f32,
    span: f32,
    rows: usize,
    bottom: f32,
}

const FIRST_RADIUS: f32 = 200.0;
const TOP: f32 = 170.0;

impl Rings {
    fn new(w: f32, h: f32, speeds: usize) -> Self {
        Self {
            middle: h / 2.0 - 4.0,
            span: w - FIRST_RADIUS - 230.0,
            rows: MAX_DPI_STEPS.min(speeds + 1),
            bottom: h - 210.0,
        }
    }

    fn radius(&self, dpi: f32) -> f32 {
        FIRST_RADIUS + (dpi / 100.0).log2() / 8.0 * self.span
    }

    fn y(&self, row: usize) -> f32 {
        TOP + (self.bottom - TOP) * row as f32 / (self.rows - 1).max(1) as f32
    }

    fn x(&self, dpi: f32, row: usize) -> f32 {
        let dy = self.y(row) - self.middle;
        (self.radius(dpi).powi(2) - dy * dy).max(0.0).sqrt()
    }

    /// The speed whose ring goes through `x` on this row.
    fn dpi(&self, x: f32, row: usize) -> f32 {
        let radius = x.max(0.0).hypot(self.y(row) - self.middle);
        100.0 * 2f32.powf(((radius - FIRST_RADIUS) / self.span).clamp(0.0, 1.0) * 8.0)
    }
}

impl View {
    fn rings(&self, w: f32, h: f32) -> Rings {
        Rings::new(w, h, self.state.slot().dpi.len())
    }

    /// The mouse's speed when it is none of those shown with "right now".
    pub(super) fn live_speed(&self) -> Option<String> {
        let live = self.state.live_dpi()?;
        if self.state.g_hub_in_control() {
            return Some(format!("G HUB has the mouse at {live} DPI"));
        }
        let shown = self.state.profile_in_use() == Some(self.state.current()) && self.state.slot().dpi.contains(&live);
        (!shown).then(|| format!("The mouse is at {live} DPI right now"))
    }

    pub(super) fn speed_rings(&self, w: f32, h: f32) -> Vec<AnyElement> {
        let rings = self.rings(w, h);
        let mut speeds: Vec<(u16, f32)> = self.state.slot().dpi.iter().map(|d| (*d, 0.2)).collect();
        speeds.sort_by_key(|s| std::cmp::Reverse(s.0));
        let next = self.state.next_dpi().map(|d| (d, 0.1));
        next.into_iter()
            .chain(speeds)
            .map(|(dpi, shade)| {
                let d = 2.0 * rings.radius(dpi.into());
                round(0.0, rings.middle, d, rgba(0xffffff, shade)).into_any_element()
            })
            .collect()
    }

    pub(super) fn speed_page(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (ink, cream, page) = (rgb(INK), rgb(CREAM), self.page_color());
        let rings = self.rings(w, h);
        let slot = self.state.slot().clone();
        let live = self.state.live_dpi().filter(|_| self.state.profile_in_use() == Some(self.state.current()));
        let mut out: Vec<AnyElement> = Vec::new();

        for (i, dpi) in slot.dpi.iter().copied().enumerate() {
            let (x, y) = (rings.x(dpi.into(), i), rings.y(i));
            let now = live == Some(dpi);
            let id = format!("speed {i}");
            let label = format!("Drag speed {}", i + 1);
            let (grip, _) = self.bubble(&id, label, (x, y), 50.0, if now { cream } else { ink }, ink, window, cx);
            let grip = grip
                .role(Role::Slider)
                .aria_numeric_value(dpi.into())
                .aria_min_numeric_value(100.0)
                .aria_max_numeric_value(25600.0)
                .border_5()
                .border_color(ink)
                .cursor_ew_resize()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                        v.drag = Some(Drag::Speed { index: i, grip: f32::from(e.position.x) - x });
                        v.selected_speed = Some(i);
                        cx.notify();
                    }),
                )
                .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                    let step = f32::from(DPI_STEP);
                    let by = match e.keystroke.key.as_str() {
                        "right" | "up" => step,
                        "left" | "down" => -step,
                        "delete" => {
                            v.remove_speed(i);
                            cx.notify();
                            return;
                        }
                        _ => return,
                    };
                    v.selected_speed = Some(i);
                    v.state.set_dpi(i, f32::from(dpi) + by);
                    cx.notify();
                }));
            out.push(grip.into_any_element());

            let kind = Type::new(66.0, HEAVY).tight(-0.03).line(66.0);
            let mut look = Look::new(format!("Speed {}, DPI", i + 1), kind, ink);
            (look.numeric, look.limit) = (true, 5);
            let field = self.field(FieldKey::Speed(i), &dpi.to_string(), look, window, cx);
            let shown = field.read(cx).text().to_owned();
            let width = text::width(window, &shown, kind).max(90.0);
            let left = x + 25.0 + 18.0;
            out.push(at(left, y - 32.0).min_w(px(90.0)).child(field).into_any_element());

            // The fastest speeds sit at the edge of the window, so their note goes below.
            let room = left + width + 14.0 + 80.0 < w;
            let spot = if room { (left + width + 14.0, y - 40.0, 80.0) } else { (left, y + 26.0, 30.0) };
            let mut beside = at(spot.0, spot.1).h(px(spot.2)).flex().flex_col().items_start().justify_center();
            if now {
                beside = beside.child(announced("right now", "right now", words("right now", Type::new(18.0, BOLD), ink)));
            }
            if self.selected_speed == Some(i) && slot.dpi.len() > 1 {
                let remove = self.quiet("Remove", Type::new(18.0, MEDIUM), ink, false, window, cx).py(px(4.0));
                beside = beside.child(remove.on_click(click(cx, move |v, _, _| v.remove_speed(i))));
            }
            out.push(beside.into_any_element());
        }

        if let Some(next) = self.state.next_dpi() {
            let row = slot.dpi.len();
            let place = (rings.x(next.into(), row), rings.y(row));
            let (add, k) = self.bubble("add speed", "Add a speed", place, 50.0, ink, ink, window, cx);
            let plus = |w: f32, h: f32| at(25.0 * k - w * k / 2.0, 25.0 * k - h * k / 2.0).w(px(w * k)).h(px(h * k)).bg(page);
            let add = add.child(plus(16.0, 4.6)).child(plus(4.6, 16.0));
            out.push(
                add.on_click(click(cx, move |v, _, _| {
                    v.selected_speed = Some(row);
                    v.state.add_dpi();
                }))
                .into_any_element(),
            );
        }

        let kind = Type::new(25.0, MEDIUM).line(40.0);
        let speed = |i: usize| slot.dpi[i].to_string();
        let start = self.word(MenuKey::StartSpeed, &speed(slot.default_dpi), kind, ink, window, cx);
        let shift = self.word(MenuKey::ShiftSpeed, &speed(slot.shift_dpi), kind, ink, window, cx);
        let hertz = (1000 / u32::from(slot.interval_ms.max(1))).to_string();
        let rate = self.word(MenuKey::ReportRate, &hertz, kind, ink, window, cx);
        let sentence = Flow::new(kind, ink, window)
            .text("Starts at ", window)
            .item(start.0, start.1)
            .text(", drops to ", window)
            .item(shift.0, shift.1)
            .text(" on DPI shift, reports ", window)
            .item(rate.0, rate.1)
            .text(" times a second.", window)
            .stack(w - 390.0 - 40.0, true, true);

        let steps = slot.buttons.iter().flatten().any(|b| matches!(b, Binding::Function(3..=5)));
        let missing = match () {
            _ if !steps => Some("No button changes the speed yet. "),
            _ if !slot.uses_function(FN_DPI_SHIFT) => Some("No button is set to DPI shift yet. "),
            _ => None,
        };
        let mut bottom = div().absolute().left(px(390.0)).right(px(40.0)).bottom(px(32.0)).flex().flex_col().child(sentence);
        if let Some(missing) = missing {
            let small = Type::new(18.0, MEDIUM).line(28.8);
            let text = "Give one the job";
            let heavy = Type::new(18.0, HEAVY).line(28.8);
            let width = text::width(window, text, heavy);
            let button = self.press("give one the job", text, ink, window, cx).child(link(text, heavy, ink));
            let button = button.on_click(click(cx, |v, _, _| v.show_page(Page::Buttons)));
            let note = Flow::new(small, ink, window).text(missing, window).item(button, width);
            bottom = bottom.child(announced("speed note", missing, note.stack(w - 430.0, true, false)).pb(px(2.0)));
        }
        out.push(bottom.into_any_element());
        out
    }

    fn remove_speed(&mut self, index: usize) {
        self.state.remove_dpi(index);
        self.selected_speed = None;
    }

    pub(super) fn drag_speed(&mut self, x: f32) {
        let Some(Drag::Speed { index, grip }) = self.drag else { return };
        let rings = self.rings(self.size.width.into(), self.size.height.into());
        self.state.set_dpi(index, rings.dpi(x - grip, index));
    }

    pub(super) fn on_speed_field(&mut self, index: usize, event: FieldEvent, text: &str) {
        match event {
            FieldEvent::Edited => self.selected_speed = Some(index),
            FieldEvent::Left | FieldEvent::Entered => {
                // The typed number is taken when it is finished, so 800 can be typed as 8, 80, 800.
                if let Ok(dpi) = text.trim().parse::<f32>()
                    && dpi > 0.0
                    && self.state.slot().dpi.get(index).is_some_and(|d| f32::from(*d) != dpi)
                {
                    self.state.set_dpi(index, dpi);
                }
            }
            FieldEvent::Stepped(by) => {
                if let Some(dpi) = self.state.slot().dpi.get(index).copied() {
                    self.state.set_dpi(index, f32::from(dpi) + by as f32 * f32::from(DPI_STEP));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_on_a_ring_gives_its_speed_back() {
        for (w, h) in [(1280.0, 820.0), (1100.0, 700.0), (1900.0, 1000.0)] {
            for row in 0..5 {
                let rings = Rings::new(w, h, 5);
                for dpi in [800.0, 1600.0, 25600.0] {
                    let back = rings.dpi(rings.x(dpi, row), row);
                    let hidden = rings.x(dpi, row) == 0.0;
                    assert!(hidden || (back - dpi).abs() / dpi < 0.001, "{w} {row} {dpi} {back}");
                }
            }
        }
    }
}

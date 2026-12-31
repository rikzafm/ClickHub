//! The macros page. The mouse lies on its side and its cable is the timeline: every key is an
//! arch from where it goes down to where it comes up.

use super::field::{FieldEvent, Look};
use super::menu::{IN_TWO, MenuKey, PARTS, REPEATS, TIMINGS};
use super::mouse::PLACES;
use super::parts::{Flow, announced, at, chosen, click, paragraph, ring, underline};
use super::text::{Type, words};
use super::theme::*;
use super::{Drag, FieldKey, Typing, View, cable_y, round};
use crate::fuzzy;
use crate::macros::Repeat;
use crate::onboard::{Binding, MacroId};
use crate::score::{Edit, Moment, Oddity, Part, Reading, Score};
use crate::state::Target;
use crate::store::Timing;
use gpui::{
    AnyElement, Context, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, PathBuilder, Role,
    SharedString, Window, canvas, div, point, prelude::*, px,
};

/// Where the timeline starts, and where its first moment is.
const LEFT: f32 = 300.0;
const START: f32 = 40.0;
const TOP: f32 = 200.0;
/// How thick an arch is.
const THICK: f32 = 15.0;
/// With more macros than this there is a search field.
const MANY: usize = 6;

/// Half an ellipse standing on the cable, from `x` to `x + w`.
fn paint_arch(window: &mut Window, x: f32, base: f32, w: f32, h: f32, thick: f32, color: Hsla) {
    let p = |x: f32, y: f32| point(px(x), px(y));
    let radii = |inset: f32| p((w / 2.0 - inset).max(0.1), (h - inset).max(0.1));
    let mut path = PathBuilder::fill();
    path.move_to(p(x, base));
    path.arc_to(radii(0.0), px(0.0), false, true, p(x + w, base));
    if w > 2.0 * thick && h > thick {
        path.line_to(p(x + w - thick, base));
        path.arc_to(radii(thick), px(0.0), false, false, p(x + thick, base));
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// How a macro is stretched to fit: pixels per millisecond, and per level of nesting.
struct Scale {
    k: f32,
    step: f32,
    /// Short presses get smaller labels, so neighbours stay readable.
    small: bool,
    width: f32,
}

impl Scale {
    /// `spare` is what is taken up at the right, by the button or by the disc.
    fn new(r: &Reading, levels: &[u32], w: f32, room: f32, spare: f32, frozen: Option<f32>) -> Self {
        let end = r.stop().max(1) as f32;
        let available = (w - LEFT - 40.0 - spare).max(120.0);
        let lengths = || r.notes.iter().map(|n| (n.b - n.a) as f32);
        let least = lengths().fold(1e9, f32::min);
        let fit = available / end;
        let readable = if r.notes.is_empty() { 0.0 } else { (46.0 / least.max(5.0)).min(3.0) };
        let k = frozen.unwrap_or(fit.max(readable));
        let top = levels.iter().copied().max().unwrap_or(1).max(1) as f32;
        let tallest = if top == 1.0 { (0.8 * k * lengths().fold(0.0, f32::max)).clamp(92.0, 165.0) } else { 118.0 };
        Self {
            k,
            step: tallest.min((room - 40.0) / top),
            small: least * k < 84.0,
            width: (w - LEFT).max(START + end * k + spare),
        }
    }

    fn x(&self, t: u32) -> f32 {
        START + t as f32 * self.k
    }
}

impl View {
    /// The button of this profile that plays the macro, as (layer, button).
    pub(super) fn macro_button(&self) -> Option<(usize, usize)> {
        let id = self.macro_id?;
        let slot = self.state.slot();
        let plays = |&(l, b): &(usize, usize)| slot.buttons[l][b] == Binding::Macro(id);
        let all = || (0..2).flat_map(|l| (0..PLACES.len()).map(move |b| (l, b)));
        self.macro_place.filter(plays).or_else(|| all().find(plays))
    }

    /// Change what is pressed.
    pub(super) fn rekey_note(&mut self, f: impl FnOnce(&Score, usize) -> Edit) {
        if let (Some(id), Some(down)) = (self.macro_id, self.selected_event) {
            let new = self.state.rekey(id, |s| f(s, down));
            self.after_edit(new);
        }
    }

    /// Change when it happens.
    pub(super) fn retime_note(&mut self, f: impl FnOnce(&Score, usize) -> Edit) {
        if let (Some(id), Some(down)) = (self.macro_id, self.selected_event) {
            let edit = f(&self.state.score(id), down);
            let new = self.state.retime(id, edit);
            self.after_edit(new);
        }
    }

    fn after_edit(&mut self, new: Option<usize>) {
        self.tangled = new.is_none();
        if new.is_some() {
            self.selected_event = new;
        }
    }

    fn grab_note(&mut self, down: usize, part: Part, event: &MouseDownEvent, scale: f32) {
        let Some(id) = self.macro_id else { return };
        if self.state.recording().is_some() {
            return;
        }
        self.selected_event = Some(down);
        self.put_tools_away();
        self.drag = Some(Drag::Note {
            from: self.state.score(id),
            down,
            part,
            x: event.position.x.into(),
            scale,
            moved: false,
        });
    }

    pub(super) fn drag_note(&mut self, to: f32) {
        let (Some(Drag::Note { from, down, part, x, scale, moved }), Some(id)) = (&mut self.drag, self.macro_id)
        else {
            return;
        };
        let ms = ((to - *x) / *scale / 5.0).round() as i32 * 5;
        if ms == 0 && !*moved {
            return;
        }
        *moved = true;
        // Always worked out from where the drag began, so nothing on the way leaves a trace.
        let edit = from.drag(*down, *part, ms);
        if let Some(at) = self.state.retime(id, edit) {
            self.selected_event = Some(at);
        }
    }

    pub(super) fn on_time_field(&mut self, down: usize, release: bool, event: FieldEvent, text: &str) {
        if self.selected_event != Some(down) {
            return;
        }
        let mark = || {
            let marks = self.state.score(self.macro_id?).read().marks;
            marks.into_iter().find(|m| m.event == down)
        };
        let (now, mark) = match (self.note(), mark()) {
            (Some(note), _) if release => (note.to.map_or(0, |to| to.at), None),
            (Some(note), _) => (note.from.at, None),
            (None, Some(mark)) => (mark.when.at, Some(mark.when)),
            (None, None) => return,
        };
        let to = match event {
            FieldEvent::Left | FieldEvent::Entered => text.trim().parse::<f32>().ok().map(|t| t.max(0.0).round() as u32),
            FieldEvent::Stepped(by) => Some(now.saturating_add_signed(by * 5)),
            FieldEvent::Edited => None,
        };
        if let Some(to) = to.filter(|t| *t != now && *t <= 600_000) {
            self.retime_note(|s, down| match mark {
                Some(when) => s.mark_at(down, Moment { at: to, ..when }),
                None if release => s.release_at(down, to),
                None => s.press_at(down, to),
            });
        }
    }

    /// The gaps that belong to the whole macro.
    pub(super) fn on_gap_field(&mut self, key: FieldKey, event: FieldEvent, text: &str) {
        let Some(id) = self.macro_id.filter(|id| self.state.has_macro(*id)) else { return };
        let beat = key == FieldKey::Beat;
        let now = if beat { self.state.sheet(id).beat } else { self.state.score(id).rest() };
        let to = match event {
            FieldEvent::Left | FieldEvent::Entered => text.trim().parse::<f32>().ok().map(|t| t.max(0.0).round() as u32),
            FieldEvent::Stepped(by) => Some(now.saturating_add_signed(by * if beat { 5 } else { 10 })),
            FieldEvent::Edited => None,
        };
        match to.filter(|t| *t != now) {
            Some(to) if beat => self.state.set_beat(id, to),
            Some(to) => self.state.set_rest(id, to),
            None => {}
        }
    }

    /// Bring the newest end of the cable into view.
    pub(super) fn scroll_to_end(&mut self) {
        if !self.first_part {
            self.timeline_scroll.set_offset(point(px(-1e6), px(0.0)));
        }
    }

    /// Add what was typed in the line under the cable.
    pub(super) fn add_typed(&mut self) {
        let Some(id) = self.macro_id.filter(|_| !self.phrase.trim().is_empty()) else { return };
        let part = self.part_to_fill();
        self.untypable = match self.typing {
            Some(Typing::App) => self.state.add_app(id, &self.phrase, part),
            _ => self.state.add_phrase(id, &self.phrase, part),
        }
        .err();
        if self.untypable.is_none() {
            self.phrase.clear();
            self.typing = None;
            self.scroll_to_end();
        }
    }

    pub(super) fn on_find_macro(&mut self, event: FieldEvent, text: &str) {
        match event {
            FieldEvent::Edited => {
                self.macro_query = text.into();
                self.library_scroll.set_offset(point(px(0.0), px(0.0)));
            }
            FieldEvent::Entered => {
                if let Some(id) = self.found_macros().first().copied() {
                    self.show_macro(id);
                }
            }
            _ => {}
        }
    }

    /// The library, narrowed down by the search.
    fn found_macros(&self) -> Vec<MacroId> {
        let Some(config) = self.state.config() else { return vec![] };
        let ids: Vec<MacroId> = config.macros.keys().copied().collect();
        if ids.len() <= MANY {
            return ids;
        }
        let text: Vec<String> =
            config.macros.iter().map(|(id, m)| format!("{} {}", self.state.sheet(*id).name, m.describe())).collect();
        fuzzy::search(&self.macro_query, text.iter().map(String::as_str)).into_iter().map(|i| ids[i]).collect()
    }

    pub(super) fn macros_page(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let base = cable_y(h);
        let Some(id) = self.current_macro() else {
            let text = "No macros yet. Make one, then record it or add its keys.";
            out.push(self.prompt(text, w, window));
            out.push(self.library(None, window, cx));
            return out;
        };
        let recording = self.state.recording() == Some(Target::Macro(id));
        let score = self.state.score(id);
        let reading = score.read();
        // The selection may be gone after an undo.
        let marked = |e: usize| reading.note(e).is_some() || reading.marks.iter().any(|m| m.event == e);
        self.selected_event = self.selected_event.filter(|e| marked(*e));

        out.push(self.heading(id, w, &reading, window, cx));
        out.push(self.timeline(id, &reading, w, h, recording, window, cx));
        if score.is_empty() {
            let text = if recording {
                "Type your keys and click in this window. It all lands on the cable."
            } else {
                "Press Record, then type and click it. Or add things one at a time."
            };
            out.push(self.prompt(text, w, window));
        }

        let (ink, cream) = (rgb(INK), rgb(CREAM));
        let beat = if recording { self.throb(1.1) } else { 1.0 };
        let (label, lines): (_, &[&str]) = match () {
            _ if recording => ("Stop", &["Stop"]),
            _ if score.is_empty() => ("Record", &["Record"]),
            _ => ("Record more", &["Record", "more"]),
        };
        if recording && self.life != super::Life::Test {
            // Clicks on Stop have to stop, also while it throbs.
            let scale = window.scale_factor();
            let stop = ((w - 102.0) * scale, base * scale, 78.0 * scale);
            if let (Some(window), Ok(mut pad)) = (super::window_handle(window), self.pad.lock()) {
                *pad = crate::capture::Pad { window, stop };
            }
        }
        let (fill, text) = if recording { (cream, ink) } else { (ink, cream) };
        let (record, k) = self.bubble("record", label, (w - 102.0, base), 124.0 * beat, fill, ink, window, cx);
        let kind = Type::new(22.0, HEAVY).line(23.1).scaled(k);
        let record = record.children(lines.iter().map(|l| words(*l, kind, text))).on_click(click(cx, move |v, _, _| {
            v.selected_event = None;
            v.put_tools_away();
            if recording {
                v.stop_recording();
            } else {
                v.start_recording(Target::Macro(id));
            }
        }));
        out.push(record.into_any_element());
        if !(self.disc_open && self.disc == Some(super::Disc::Add)) {
            out.push(self.sentences(id, &reading, w, h, recording, window, cx));
        }
        out.push(self.library(Some(id), window, cx));
        out
    }

    fn prompt(&self, text: &str, w: f32, window: &Window) -> AnyElement {
        let kind = Type::new(40.0, HEAVY).tight(-0.02).line(46.0);
        let lines = paragraph(text, kind, rgb(INK), w - 330.0 - 220.0, true, window);
        at(330.0, 236.0).child(announced("prompt", text, lines)).into_any_element()
    }

    /// The macro's name, and what can be done to all of it.
    fn heading(&mut self, id: MacroId, w: f32, reading: &Reading, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ink = rgb(INK);
        let any = !(reading.notes.is_empty() && reading.marks.is_empty());
        let delete = if self.confirm_delete { "Really delete?" } else { "Delete" };
        let mut tools = vec!["Add", "Type a phrase", "Color"];
        if any {
            tools.insert(0, "Play");
            tools.push("Clear");
        }
        tools.push(delete);
        let kind = Type::new(19.0, BOLD);
        let mut row = div().mt(px(1.0)).flex().flex_none().items_center().gap(px(24.0));
        for name in tools {
            let button = self.quiet(name, kind, ink, false, window, cx).py(px(8.0));
            row = row.child(button.on_click(click(cx, move |v, window, cx| v.use_tool(id, name, window, cx))));
        }
        let mut look = Look::new("Macro name", Type::new(68.0, HEAVY).tight(-0.03).line(71.4), ink);
        (look.stretch, look.limit) = (true, 40);
        let name = self.state.sheet(id).name.clone();
        let field = self.field(FieldKey::MacroName(id), &name, look, window, cx);
        at(40.0, 115.0)
            .w(px(w - 80.0))
            .flex()
            .items_start()
            .justify_between()
            .gap(px(32.0))
            .child(div().flex_1().min_w_0().child(field))
            .child(row)
            .into_any_element()
    }

    fn use_tool(&mut self, id: MacroId, tool: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_recording();
        let (sure, typing, coloring) = (self.confirm_delete, self.typing, self.picking_color);
        self.put_tools_away();
        match tool {
            "Play" => {
                self.playing = Some(self.motion.now);
                self.timeline_scroll.set_offset(point(px(0.0), px(0.0)));
            }
            "Add" => self.open_adder(),
            "Type a phrase" if typing != Some(Typing::Phrase) => self.start_typing(Typing::Phrase, ""),
            "Type a phrase" => {}
            "Color" if coloring => {}
            "Color" => self.pick_color(),
            "Clear" => {
                self.state.clear_macro(id);
                self.selected_event = None;
                self.two_parts = None;
            }
            _ if sure => {
                self.state.delete_macro(id);
                self.selected_event = None;
                self.macro_id = None;
                window.focus(&self.root, cx);
            }
            _ => self.confirm_delete = true,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn timeline(
        &mut self,
        id: MacroId,
        reading: &Reading,
        w: f32,
        h: f32,
        recording: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (ink, cream, page) = (rgb(INK), rgb(CREAM), self.page_color());
        let base = cable_y(h) - TOP;
        let levels = reading.levels();
        let spare = if self.disc_open { 480.0 } else { 240.0 };
        let spare = self.motion.to("timeline room", spare, 0.65, super::motion::GLIDE);
        let frozen = match &self.drag {
            Some(Drag::Note { scale, .. }) => Some(*scale),
            _ => None,
        };
        let scale = Scale::new(reading, &levels, w, base, spare, frozen);
        let k = scale.k;
        let own = self.state.sheet(id).color.map(from_bytes);
        let mut inside = div().relative().flex_none().w(px(scale.width)).h_full();

        for (note, level) in reading.notes.iter().zip(&levels) {
            let on = self.selected_event == Some(note.down);
            let (fill, text) = if on { (cream, ink) } else { (ink, cream) };
            let (a, b, tall) = (scale.x(note.a), scale.x(note.b), *level as f32 * scale.step);
            let (x, width) = (a - THICK / 2.0, (b - a + THICK).max(THICK));
            inside = inside.child(
                canvas(|_, _, _| {}, move |bounds, _, window, _| {
                    let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                    paint_arch(window, left + x, top + base, width, tall, THICK, fill);
                })
                .absolute()
                .size_full(),
            );

            let name = note.key.name();
            let down = note.down;
            let mut feet = vec![(Part::Press, a, format!("{name} goes down at {} ms", note.from.at), fill)];
            if note.up.is_some() {
                feet.push((Part::Release, b, format!("{name} comes up"), page));
            }
            for (part, x, label, middle) in feet {
                let nudge = move |v: &mut Self, by: i32| {
                    v.selected_event = Some(down);
                    v.retime_note(|s, down| s.drag(down, part, by));
                };
                let foot = self
                    .press(format!("foot {down} {part:?}"), label, ink, window, cx)
                    .role(Role::Slider)
                    .absolute()
                    .left(px(x - 22.0))
                    .top(px(base - 22.0))
                    .size(px(44.0))
                    .cursor_ew_resize()
                    .child(ring(22.0, 22.0, 24.0, 5.0, fill, middle))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                        v.grab_note(down, part, e, k);
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                        match e.keystroke.key.as_str() {
                            "right" => nudge(v, 5),
                            "left" => nudge(v, -5),
                            _ => return,
                        }
                        cx.notify();
                    }));
                inside = inside.child(foot);
            }

            // The key itself, on top of its arch.
            let long = name.chars().count() > 2;
            let kind = Type::new(if scale.small { 17.0 } else if long { 23.0 } else { 28.0 }, HEAVY);
            let wanted = if long {
                let (letter, spare) = if scale.small { (9.0, 18.0) } else { (12.0, 28.0) };
                let measured = super::text::width(window, &name, kind) + spare - 4.0;
                measured.max(name.chars().count() as f32 * letter + spare)
            } else {
                0.0
            };
            let size = match () {
                _ if scale.small => 38.0,
                _ if wanted > 62.0 && wanted <= 90.0 => wanted,
                _ => 62.0,
            };
            let ends = match note.to {
                None => "never released".into(),
                _ if note.held() => "until you let go".into(),
                Some(to) => format!("to {} ms", to.at),
            };
            let bubble = self.key_disc(
                &format!("key {down}"),
                format!("{name}, {} {ends}", note.from.at),
                ((a + b) / 2.0, base - tall + 7.5),
                (wanted.max(size), size),
                (fill, text),
                (&name, kind),
                on,
                own,
                window,
                cx,
            );
            inside = inside.child(
                bubble
                    .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                        v.grab_note(down, Part::Whole, e, k);
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                        let by = match e.keystroke.key.as_str() {
                            "right" => 5,
                            "left" => -5,
                            "delete" => {
                                v.selected_event = Some(down);
                                v.remove_selected(id);
                                cx.notify();
                                return;
                            }
                            _ => return,
                        };
                        v.selected_event = Some(down);
                        v.retime_note(|s, down| s.drag(down, Part::Whole, by));
                        cx.notify();
                    }))
                    .on_click(click(cx, move |v, _, _| {
                        if v.state.recording().is_none() {
                            v.selected_event = Some(down);
                            v.put_tools_away();
                        }
                    })),
            );
        }

        for mark in &reading.marks {
            let on = self.selected_event == Some(mark.event);
            let (fill, text) = if on { (cream, ink) } else { (ink, cream) };
            let event = mark.event;
            let kind = Type::new(19.0, HEAVY);
            let sign = match mark.what {
                Oddity::Wait => "2",
                Oddity::Scroll { sideways: false, notches } => if notches > 0 { "↑" } else { "↓" },
                Oddity::Scroll { notches, .. } => if notches > 0 { "→" } else { "←" },
                Oddity::Unknown(_) => "?",
                Oddity::PressedAgain(_) | Oddity::ReleasedAlone(_) => "!",
            };
            let place = (scale.x(mark.t), base);
            let disc = self.key_disc(&format!("mark {event}"), mark.what.describe(), place, (32.0, 32.0), (fill, text), (sign, kind), on, None, window, cx);
            // Scrolling can be dragged along the cable; the others are where they are.
            let moves = matches!(mark.what, Oddity::Scroll { .. });
            inside = inside.child(
                disc.when(moves, |d| {
                    d.on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                        v.grab_note(event, Part::Whole, e, k);
                        cx.notify();
                    }))
                })
                .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                    let by = match e.keystroke.key.as_str() {
                        "right" => 5,
                        "left" => -5,
                        "delete" => {
                            v.selected_event = Some(event);
                            v.remove_selected(id);
                            cx.notify();
                            return;
                        }
                        _ => return,
                    };
                    if moves {
                        v.selected_event = Some(event);
                        v.retime_note(|s, event| s.drag(event, Part::Whole, by));
                        cx.notify();
                    }
                }))
                .on_click(click(cx, move |v, _, _| {
                    if v.state.recording().is_none() {
                        v.selected_event = Some(event);
                        v.put_tools_away();
                    }
                })),
            );
        }

        if reading.rest.is_some() {
            // Where the pause at the end is over.
            inside = inside.child(ring(scale.x(reading.stop()), base, 18.0, 4.0, ink, page));
        }
        if self.state.sheet(id).timing != Timing::Fast {
            let kind = Type::new(16.0, BOLD);
            let mut shown: Vec<(f32, f32, String)> = Vec::new();
            for (t, text) in reading.times() {
                let width = super::text::width(window, &text, kind);
                let left = scale.x(t) - width / 2.0;
                let clash = |s: &(f32, f32, String)| s.0 + s.1 + 10.0 > left;
                if shown.last().is_some_and(clash) {
                    if !text.contains("let go") {
                        continue;
                    }
                    // This one says more than a number.
                    while shown.last().is_some_and(clash) {
                        shown.pop();
                    }
                }
                shown.push((left, width, text));
            }
            if let Some((left, _, text)) = shown.last_mut()
                && !text.contains("let go")
                && !text.ends_with(" ms")
            {
                text.push_str(" ms");
                *left -= super::text::width(window, " ms", kind) / 2.0;
            }
            for (left, _, text) in shown {
                inside = inside.child(at(left, base + 22.0).child(words(text, kind, ink)));
            }
        }

        if let Some(since) = self.playing {
            // Half speed, so it can be followed.
            let seconds = (reading.stop() as f32 / 1000.0 * 2.0).max(0.9);
            let share = self.motion.now.saturating_sub(since).as_secs_f32() / seconds;
            if share >= 1.0 || self.motion.still {
                self.playing = None;
            } else {
                inside = inside.child(round(START + reading.stop() as f32 * k * share, base, 34.0, cream));
            }
        }

        if recording {
            // Keep the newest key in sight.
            self.timeline_scroll.set_offset(point(px(w - LEFT - scale.width), px(0.0)));
        }
        at(LEFT, TOP)
            .id("timeline")
            .role(Role::Group)
            .aria_label("Timeline")
            .right_0()
            .h(px(base + 46.0))
            .flex()
            .overflow_x_scroll()
            .track_scroll(&self.timeline_scroll)
            .child(inside)
            .into_any_element()
    }

    /// A round (or, for long names, pill-shaped) key label that grows when pointed at.
    #[allow(clippy::too_many_arguments)]
    fn key_disc(
        &mut self,
        id: &str,
        label: String,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
        (fill, color): (Hsla, Hsla),
        (text, kind): (&str, Type),
        on: bool,
        own: Option<Hsla>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        // A macro's own colour, with an ink edge to hold it on a page of the same colour.
        let own = own.filter(|_| !on);
        let (button, k) = self.bubble(id, label, (x, y), h, own.unwrap_or(fill), rgb(INK), window, cx);
        let (w, color) = (w * k, if own.is_some() { rgb(INK) } else { color });
        let button = button.when(own.is_some(), |b| b.border_5().border_color(rgb(INK)));
        chosen(button, on)
            .left(px(x - w / 2.0))
            .w(px(w))
            .child(words(SharedString::from(text.to_owned()), kind.scaled(k), color))
    }

    fn remove_selected(&mut self, id: MacroId) {
        let Some(event) = self.selected_event.take() else { return };
        self.state.rekey(id, |s| {
            let is_note = s.read().note(event).is_some();
            Some((if is_note { s.remove(event) } else { s.remove_mark(event) }, 0))
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn sentences(
        &mut self,
        id: MacroId,
        reading: &Reading,
        w: f32,
        h: f32,
        recording: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (ink, cream) = (rgb(INK), rgb(CREAM));
        let size = if w < 1240.0 || h < 760.0 { 22.0 } else { 27.0 };
        let kind = Type::new(size, MEDIUM).line((size * 1.5).ceil());
        let room = w - 330.0 - 40.0;
        let mut out = at(330.0, cable_y(h) + 66.0).w(px(room)).flex().flex_col();
        let mut tip: Option<String> = None;

        if let Some(what) = self.typing {
            let app = what == Typing::App;
            let phrase = self.phrase.clone();
            let label = if app { "App, folder or address" } else { "Phrase to type" };
            let (field, width) = self.inline_field(FieldKey::Phrase, label, &phrase, kind, ink, window, cx);
            if std::mem::take(&mut self.focus_phrase)
                && let Some((field, _)) = self.fields.get(&(FieldKey::Phrase, 0))
            {
                let handle = field.read(cx).focus.clone();
                window.focus(&handle, cx);
            }
            let heavy = Type::new(20.0, HEAVY);
            let label = super::text::width(window, "Add it", heavy);
            let add = self
                .press("add phrase", "Add it", ink, window, cx)
                .ml(px(14.0))
                .mt(px((kind.line - 33.0) / 2.0))
                .py(px(4.0))
                .px(px(22.0))
                .rounded(px(17.0))
                .bg(ink)
                .child(words("Add it", heavy, cream))
                .on_click(click(cx, |v, _, _| v.add_typed()));
            let start = if app { "Open " } else { "Type out " };
            let line = Flow::new(kind, ink, window).text(start, window).item(field, width).text(" ", window);
            out = out.child(line.item(add, label + 58.0).stack(room, false, false));
            tip = match self.untypable {
                // The mouse is a keyboard to Windows, and no keyboard has these.
                Some(c) if c > '\u{2000}' => Some(format!(
                    "The mouse can only press keys, so it cannot type “{c}”. The Emoji panel is under Add, Shortcuts."
                )),
                Some(c) => Some(format!("No single key types “{c}”, so nothing was added. Leave it out and try again.")),
                None if app => Some("Such as notepad, www.youtube.com or a folder. It goes through Windows’ Run box.".into()),
                None => None,
            };
        } else if self.picking_color {
            out = out.child(self.color_sentence(id, kind, room, window, cx));
        } else {
            let here = self.macro_button();
            let button = here.map_or("no button yet".into(), |(layer, b)| {
                format!("{}{}", PLACES[b].name, if layer == 1 { " with G-Shift" } else { "" })
            });
            let part = self.part_to_fill();
            let repeat = self.state.body(id).repeat;
            let looping = repeat != Repeat::Once;
            let way = REPEATS.iter().find(|r| r.0 == repeat).map_or("", |r| r.1);
            let way = if part.is_some() { IN_TWO } else { way };
            let (spacing, beat) = (self.state.sheet(id).timing, self.state.sheet(id).beat);
            let timing = TIMINGS.iter().find(|t| t.0 == spacing).map_or("", |t| t.1);
            let button = self.word(MenuKey::MacroButton, &button, kind, ink, window, cx);
            let way = self.word(MenuKey::Repeat, way, kind, ink, window, cx);
            let timing = self.word(MenuKey::Timing, timing, kind, ink, window, cx);
            let mut line = Flow::new(kind, ink, window)
                .text("When I press ", window)
                .item(button.0, button.1)
                .text(", play it ", window)
                .item(way.0, way.1)
                .text(", ", window)
                .item(timing.0, timing.1);
            if spacing == Timing::Even {
                let beat = self.inline_field(FieldKey::Beat, "Apart, ms", &beat.to_string(), kind, ink, window, cx);
                line = line.text(", ", window).item(beat.0, beat.1).text(" ms apart", window);
            }
            out = out.child(line.text(".", window).stack(room, false, false));

            let odd = reading.marks.iter().find(|m| self.selected_event == Some(m.event)).cloned();
            let rest = reading.rest.map_or(0, |r| r.0);
            if let Some(note) = self.note() {
                out = out.child(self.note_sentence(id, &note, kind, room, window, cx));
            } else if let Some(mark) = odd {
                let (remove, width) = self.remove_word(id, kind, window, cx);
                let line = Flow::new(kind, ink, window);
                let line = if matches!(mark.what, Oddity::Scroll { .. }) {
                    let at = mark.when.at.to_string();
                    let at = self.inline_field(FieldKey::PressedAt(mark.event), "Scrolls at, ms", &at, kind, ink, window, cx);
                    let late = mark.when.phase > 0;
                    line.text(&format!("{} at ", mark.what.describe()), window)
                        .item(at.0, at.1)
                        .text(if late { " ms after I let go. " } else { " ms. " }, window)
                } else if mark.when.phase > 0 || mark.what == Oddity::Wait {
                    line.text(&format!("{}. ", mark.what.describe()), window)
                } else {
                    line.text(&format!("{}, at {} ms. It is kept as it is. ", mark.what.describe(), mark.when.at), window)
                };
                out = out.child(line.item(remove, width).stack(room, false, false));
            } else if let Some(part) = part {
                let word = self.word(MenuKey::Part, PARTS[part], kind, ink, window, cx);
                let when = if part == 0 { ", which plays when I press." } else { ", which plays when I let go." };
                let line = Flow::new(kind, ink, window).text("New keys go in the ", window).item(word.0, word.1);
                out = out.child(line.text(when, window).stack(room, false, false));
            } else if (looping || rest > 0) && !recording {
                let rest = self.inline_field(FieldKey::Rest, "Pause at the end, ms", &rest.to_string(), kind, ink, window, cx);
                let line = Flow::new(kind, ink, window).text("Then pause for ", window).item(rest.0, rest.1);
                let end = if looping { " ms before it starts over." } else { " ms before anything you add." };
                out = out.child(line.text(end, window).stack(room, false, false));
            } else if recording {
                tip = Some("Keys and clicks in this window are recorded. Press Stop when you are done.".into());
            } else if !reading.notes.is_empty() {
                tip = Some("Drag a key, or either foot of its arch, to change when it happens.".into());
            }
        }

        let uses = self.state.uses_of(id);
        if self.confirm_delete && !uses.is_empty() {
            let (n, s) = (uses.len(), if uses.len() == 1 { "" } else { "s" });
            tip = Some(format!("{n} button{s} that play{} it will do nothing.", if n == 1 { "s" } else { "" }));
        } else if self.tangled {
            tip = Some("That key is already down then, so nothing was changed.".into());
        } else if let Some(size) = self.state.size_warning(id) {
            tip = Some(size);
        }
        if let Some(tip) = tip {
            let lines = paragraph(&tip, Type::new(18.0, MEDIUM).line(if tip.len() > 90 { 25.0 } else { 36.0 }), ink, room, false, window);
            out = out.child(announced("tip", &tip, lines));
        }
        out.into_any_element()
    }

    /// Colours to tell the macro by.
    fn color_sentence(&mut self, id: MacroId, kind: Type, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const SWATCHES: [(&str, u32); 8] = [
            ("Yellow", 0xf6c945), ("Orange", 0xff7f50), ("Red", 0xf0524f), ("Pink", 0xf5a3c4),
            ("Purple", 0xb79cf7), ("Blue", 0x93b4fb), ("Green", 0x8fd3b0), ("White", 0xfff6e9),
        ];
        let ink = rgb(INK);
        let now = self.state.sheet(id).color;
        let mut line = Flow::new(kind, ink, window).text("Mark it with ", window);
        for (name, hex) in SWATCHES {
            let [_, r, g, b] = hex.to_be_bytes();
            let on = now == Some([r, g, b]);
            let size = if on { 38.0 } else { 30.0 };
            let (disc, _) = self.bubble(&format!("color {name}"), name, (19.0, kind.line / 2.0), size, rgb(hex), ink, window, cx);
            let disc = chosen(disc.border_4().border_color(ink), on).on_click(click(cx, move |v, _, _| {
                v.state.set_color(id, Some([r, g, b]));
            }));
            line = line.item(div().relative().w(px(38.0)).h(px(kind.line)).child(disc), 38.0).text(" ", window);
        }
        let none = Type::new(kind.size, HEAVY).line(kind.line);
        let width = super::text::width(window, "no color", none);
        let clear = self
            .press("no color", "No color", ink, window, cx)
            .child(underline(kind, ink))
            .child(words("no color", none, ink))
            .on_click(click(cx, move |v, _, _| v.state.set_color(id, None)));
        line.text(" or ", window).item(clear, width).text(".", window).stack(room, false, false).into_any_element()
    }

    fn remove_word(&mut self, id: MacroId, kind: Type, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, f32) {
        let small = Type::new(19.0, BOLD).level_with(kind);
        let remove = self.quiet("Remove", small, rgb(INK), false, window, cx);
        let remove = remove.on_click(click(cx, move |v, _, _| v.remove_selected(id)));
        (remove.into_any_element(), super::text::width(window, "Remove", small))
    }

    /// "W goes down at 50 ms and comes up at 100 ms."
    fn note_sentence(
        &mut self,
        id: MacroId,
        note: &crate::score::Note,
        kind: Type,
        room: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = rgb(INK);
        let key = self.word(MenuKey::NoteKey, &note.key.name(), kind, ink, window, cx);
        let pressed = note.from.at.to_string();
        let pressed = self.inline_field(FieldKey::PressedAt(note.down), "Pressed at, ms", &pressed, kind, ink, window, cx);
        let late = note.from.phase > 0;
        let mut flow = Flow::new(kind, ink, window)
            .item(key.0, key.1)
            .text(if late { " goes down " } else { " goes down at " }, window)
            .item(pressed.0, pressed.1)
            .text(if late { " ms after I let go and comes up " } else { " ms and comes up " }, window);
        let delayed = note.held() && note.to.is_some_and(|to| to.at > 0);
        if late {
            // The button is already up, so there is nothing left to wait for.
            if note.to.is_none() {
                let never = self.word(MenuKey::NoteRelease, "never", kind, ink, window, cx);
                flow = flow.item(never.0, never.1);
            }
        } else if !delayed {
            let word = match note.to {
                None => "never",
                _ if note.held() => "when I let go of the mouse",
                _ => "at",
            };
            let word = self.word(MenuKey::NoteRelease, word, kind, ink, window, cx);
            flow = flow.item(word.0, word.1);
        }
        if let Some(to) = note.to.filter(|_| !note.held() || delayed) {
            let released = self.inline_field(FieldKey::ReleasedAt(note.down), "Released at, ms", &to.at.to_string(), kind, ink, window, cx);
            flow = flow.text(if late || delayed { "" } else { " " }, window);
            flow = flow.item(released.0, released.1);
            flow = if delayed {
                let word = self.word(MenuKey::NoteRelease, "I let go of the mouse", kind, ink, window, cx);
                flow.text(" ms after ", window).item(word.0, word.1)
            } else {
                flow.text(" ms", window)
            };
        }
        let remove = self.remove_word(id, kind, window, cx);
        flow.text(". ", window).item(remove.0, remove.1).stack(room, false, false).into_any_element()
    }

    /// Every macro, as a thumbnail of its arches.
    fn library(&mut self, current: Option<MacroId>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (ink, cream) = (rgb(INK), rgb(CREAM));
        let place = (46.5, 24.0);
        let (new, k) = self.bubble("new macro", "New macro", place, 48.0, ink, ink, window, cx);
        let new = new
            .left(px(place.0 - 46.5 * k))
            .w(px(93.0 * k))
            .pr(px(4.0))
            .child(words("+ New", Type::new(18.0, HEAVY).scaled(k), cream))
            .on_click(click(cx, |v, _, _| {
                v.macro_query.clear();
                let id = v.state.new_macro();
                v.show_macro(id);
                v.library_scroll.set_offset(point(px(-1e6), px(0.0)));
            }));
        let mut row = div().flex().flex_none().items_end().gap(px(38.0)).h_full().pr(px(40.0));
        row = row.child(div().relative().flex_none().w(px(93.0)).h(px(48.0)).mb(px(4.0)).child(new));

        let many = self.state.config().is_some_and(|c| c.macros.len() > MANY);
        if many {
            let mut look = Look::new("Find a macro", Type::new(20.0, MEDIUM), ink);
            (look.placeholder, look.stretch) = ("Find a macro".into(), true);
            let query = self.macro_query.clone();
            let field = self.field(FieldKey::FindMacro, &query, look, window, cx);
            row = row.child(div().flex_none().w(px(140.0)).mb(px(14.0)).border_b_2().border_color(ink).child(field));
        }
        let found = self.found_macros();
        if found.is_empty() && many {
            row = row.child(words("No match. Try fewer letters.", Type::new(18.0, MEDIUM), ink));
        }
        for id in found {
            let on = current == Some(id);
            let score = self.state.score(id);
            let reading = score.read();
            let levels = reading.levels();
            let highest = levels.iter().copied().max().unwrap_or(1) as f32;
            let end = reading.stop().max(1) as f32;
            let thick = if reading.notes.len() > 3 { 2.5 } else { 4.0 };
            let arcs: Vec<(f32, f32, f32)> = reading
                .notes
                .iter()
                .zip(levels)
                .take(12)
                .map(|(n, level)| {
                    let width = ((n.b - n.a) as f32 / end).max(0.06);
                    (n.a as f32 / end * 74.0, width * 74.0, level as f32 / highest * 28.0)
                })
                .collect();
            let picture = canvas(|_, _, _| {}, move |bounds, _, window, _| {
                let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                window.paint_quad(gpui::fill(
                    gpui::Bounds::new(point(px(x), px(y + 28.0)), gpui::size(px(74.0), px(4.0))),
                    ink,
                ));
                for (at, width, tall) in &arcs {
                    paint_arch(window, x + at, y + 28.0, *width, *tall, thick, ink);
                }
            });
            let (name, own) = (self.state.sheet(id).name.clone(), self.state.sheet(id).color.map(from_bytes));
            let kind = Type::new(18.0, if on { HEAVY } else { MEDIUM });
            let shown = super::text::fit(window, &name, kind, 220.0);
            let item = self.press(format!("macro {id}"), name, ink, window, cx);
            row = row.child(
                chosen(item, on)
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .pb(px(4.0))
                    .opacity(if on { 1.0 } else { 0.74 })
                    .hover(|s| s.opacity(1.0))
                    .child(picture.w(px(74.0)).h(px(32.0)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .children(own.map(|own| div().size(px(14.0)).rounded(px(7.0)).border_2().border_color(ink).bg(own)))
                            .child(words(shown, kind, ink)),
                    )
                    .on_click(click(cx, move |v, _, _| v.show_macro(id))),
            );
        }
        div()
            .id("library")
            .role(Role::RadioGroup)
            .aria_label("Macros")
            .absolute()
            .left(px(330.0))
            .right_0()
            .bottom(px(26.0))
            .h(px(74.0))
            .flex()
            .overflow_x_scroll()
            .track_scroll(&self.library_scroll)
            .child(row)
            .into_any_element()
    }
}

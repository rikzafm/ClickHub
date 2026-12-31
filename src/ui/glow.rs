//! How the keyboard shines: the keyboard in the light it gives, with a sentence that says what that
//! is, and the disc with all effects or, for painting it key by key, with groups of keys to fill.

use super::deck::{self, CAPS, Cap, HIGH, WIDE, cap};
use super::field::FieldEvent;
use super::parts::{Flow, announced, at, chosen, click, ring, underline};
use super::pc::{Bow, flood, wind};
use super::text::{Type, width, words};
use super::theme::*;
use super::{Curve, DISC, Disc, Drag, FieldKey, View, motion};
use crate::keyboard::{Effect, FULL, Look};
use gpui::{AnyElement, Context, Hsla, MouseDownEvent, Role, Window, div, prelude::*, px};
use std::f32::consts::TAU;

/// In two columns on the disc, line by line.
const EFFECTS: [(&str, &[Effect]); 3] = [
    ("Stays", &[Effect::Solid, Effect::Off]),
    (
        "Moves by itself",
        &[
            Effect::Breathing, Effect::Cycle, Effect::Sideways, Effect::Vertical, Effect::Sway, Effect::Diagonal, Effect::Rings,
            Effect::Spin, Effect::Swell, Effect::Snake, Effect::Rain, Effect::Twinkle, Effect::Confetti,
        ],
    ),
    ("Moves as you type", &[Effect::Press, Effect::PressDark, Effect::PressRow, Effect::PressLines, Effect::PressRipple]),
];

type Has = fn(u8) -> bool;
/// Keys that can be painted in one go.
const FILLS: [(&str, Has); 7] = [
    ("All keys", |_| true),
    ("Letters", |k| matches!(k, 0x04..=0x1d)),
    ("Numbers", |k| matches!(k, 0x1e..=0x27)),
    ("W A S D", |k| matches!(k, 0x1a | 0x04 | 0x16 | 0x07)),
    ("F keys", |k| matches!(k, 0x3a..=0x45)),
    ("Arrows", |k| matches!(k, 0x4f..=0x52)),
    ("Number pad", |k| matches!(k, 0x53..=0x63)),
];

/// What is left free at the ends of the hues, for the colors that have none.
const SPARE: f32 = 74.0;
const WHITE: [u8; 3] = [0xff; 3];
const DARK: [u8; 3] = [0; 3];

pub(super) fn can_paint(cap: &Cap) -> Option<u8> {
    crate::keyboard::lights().find(|l| l.0 == cap.usage).map(|l| l.1)
}

fn about(effect: Effect) -> &'static str {
    match effect {
        Effect::Off => "no light at all",
        Effect::Solid => "one color, all the time",
        Effect::Press => "keys light up as you press them",
        Effect::PressDark => "keys go dark as you press them",
        Effect::Twinkle => "keys come and go like stars",
        Effect::Rain => "drops fall down the keys",
        Effect::Confetti => "every key its own color",
        Effect::Breathing => "fades in and out",
        Effect::Cycle => "one color after another",
        Effect::Rings => "rings grow from the middle",
        Effect::Vertical => "waves from row to row",
        Effect::Sideways => "waves from side to side",
        Effect::Spin => "turns around the middle",
        Effect::PressRow => "the whole row lights up",
        Effect::PressLines => "lines run off from your key",
        Effect::PressRipple => "ripples spread from your key",
        Effect::Snake => "a snake goes along the rows",
        Effect::Swell => "a wave rolls through",
        Effect::Diagonal => "slanted stripes pass by",
        Effect::Sway => "rows go opposite ways",
        Effect::PerKey => "each key its own color",
    }
}

/// Which way it goes, if that can be turned around.
fn way(look: &Look) -> Option<&'static str> {
    look.effect.turns().then_some(match (look.effect, look.backwards) {
        (Effect::Sideways, false) => "to the right",
        (Effect::Sideways, true) => "to the left",
        (Effect::Vertical, false) => "downwards",
        (Effect::Vertical, true) => "upwards",
        (_, false) => "forwards",
        (_, true) => "backwards",
    })
}

impl View {
    /// How it shines, or would with the effect that is pointed at.
    pub(super) fn deck_look(&self) -> Look {
        let mut look = self.board.look().clone();
        if let Some(effect) = self.tried.filter(|_| self.disc_open && self.disc == Some(Disc::Glow)) {
            look.effect = effect;
        }
        look
    }

    /// The light floods the window, as on the PC's page. White and all colors leave it to the profile.
    pub(super) fn glow_color(&self) -> Hsla {
        let profile = profile_color(self.board.current());
        match self.board.look().one_color() {
            Some(color) if color.iter().max().unwrap_or(&0) - color.iter().min().unwrap_or(&0) >= 30 => flood(color),
            _ => profile,
        }
    }

    pub(super) fn glow_is_dark(&self) -> bool {
        self.board.look().effect == Effect::Off
    }

    fn is_painting(&self) -> bool {
        self.board.look().effect == Effect::PerKey
    }

    /// The choices under the page names.
    pub(super) fn glow_sections(&self) -> Vec<(&'static str, bool)> {
        let (one, painting) = (self.board.look().one_color().is_some(), self.is_painting());
        vec![("One color", one), ("All colors", !one && !painting && !self.glow_is_dark()), ("Key by key", painting)]
    }

    pub(super) fn pick_glow_section(&mut self, index: usize) {
        match index {
            0 => {
                let color = self.board.look().color;
                if self.is_painting() {
                    self.board.set_effect(Effect::Solid);
                }
                self.board.set_color(color);
            }
            1 => self.board.set_all_colors(),
            _ => {
                self.board.set_effect(Effect::PerKey);
                self.open_glow();
            }
        }
    }

    pub fn open_glow(&mut self) {
        self.stop_recording();
        self.tried = None;
        (self.disc, self.disc_open) = (Some(Disc::Glow), true);
    }

    /// The big circle behind the keyboard, which has all colors when that does.
    pub(super) fn glow_backdrop(&mut self, w: f32, h: f32) -> Vec<AnyElement> {
        let pose = self.deck_pose(w, h);
        let x = self.motion.to("deck halo", pose.x + WIDE * pose.scale / 2.0, 0.65, motion::GLIDE);
        let (look, now) = (self.deck_look(), self.seconds());
        let (y, r) = (h / 2.0, h * 0.46);
        let mut out = Vec::new();
        let all = !matches!(look.effect, Effect::Off | Effect::PerKey) && look.one_color().is_none();
        if all {
            out.push(wind(x, y, r, now / 60.0 * TAU));
        }
        // It breathes along.
        let size = match (look.effect, cap(0x0b)) {
            (Effect::Breathing, Some(key)) => 0.92 + 0.08 * deck::light(key, &Look { brightness: FULL, ..look.clone() }, now).1,
            _ => 1.0,
        };
        let white = if self.glow_is_dark() { 0.05 } else if all { 0.22 } else { 0.17 };
        out.push(super::round(x, y, 2.0 * r * size, rgba(0xffffff, white)).into_any_element());
        out
    }

    pub(super) fn paint_key(&mut self, place: u8) {
        let color = self.board.paint;
        self.board.edit(|l| l.set_key(place, color));
    }

    pub(super) fn drag_paint(&mut self, x: f32, y: f32) {
        let (x, y) = self.deck_pose(self.size.width.into(), self.size.height.into()).back(x, y);
        if let Some(place) = CAPS.iter().find(|c| c.has(x, y)).and_then(can_paint) {
            self.paint_key(place);
        }
    }

    pub(super) fn glow_page(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let front = self.front();
        let look = self.board.look().clone();
        let painting = self.is_painting();
        let pose = self.deck_pose_now(w, h);
        let mut out = if painting {
            self.key_buttons(pose, window, cx)
        } else {
            let whole = self.press("the keyboard", "Choose how it shines", front, window, cx);
            let whole = whole.absolute().left(px(pose.x)).top(px(pose.y)).w(px(WIDE * pose.scale)).h(px(HIGH * pose.scale));
            vec![whole.on_click(click(cx, |v, _, _| v.open_glow())).into_any_element()]
        };

        // What it does, below the keyboard: a big word, and the rest of the sentence.
        let middle = pose.x + WIDE * pose.scale / 2.0;
        let room = if self.disc_open { w - DISC } else { w - 160.0 };
        let line = |y: f32| div().absolute().left(px(middle - room / 2.0)).w(px(room)).top(px(y)).flex().justify_center();
        let top = pose.y + HIGH * pose.scale + 16.0;
        let kind = Type::new(50.0, HEAVY).tight(-0.02).line(60.0);
        let name = look.effect.name();
        let word = self
            .press("now shines", format!("Effect: {name}"), front, window, cx)
            .child(underline(Type::new(44.0, HEAVY).line(60.0), front))
            .child(words(name, kind, front))
            .on_click(click(cx, |v, _, _| v.open_glow()));
        out.push(line(top).child(word).into_any_element());

        if look.effect != Effect::Off {
            let kind = Type::new(24.0, MEDIUM).line(32.0);
            let heavy = Type { weight: HEAVY, ..kind };
            let mut flow = Flow::new(kind, front, window);
            if let Some(way) = way(&look) {
                let turn = self.press("turn", format!("Direction: {way}"), front, window, cx);
                let turn = turn.child(underline(kind, front)).child(words(way, heavy, front));
                flow = flow.item(turn.on_click(click(cx, |v, _, _| v.board.edit(|l| l.backwards = !l.backwards))), width(window, way, heavy));
            }
            if painting || look.one_color().is_some() {
                let color = self.board.color();
                flow = flow.text(if painting { "Paint with " } else { " in " }, window);
                let spot = self.press("the color", format!("Color {}", hex_text(color)), front, window, cx);
                let spot = spot.size(px(24.0)).mt(px(5.0)).rounded(px(12.0)).border_3().border_color(front).bg(from_bytes(color));
                flow = flow.item(spot.on_click(click(cx, |v, _, _| v.open_glow())), 24.0).text(" ", window);
                let (field, wide) = self.inline_field(FieldKey::GlowHex, "Color, as a hex code", &hex_text(color), kind, front, window, cx);
                flow = flow.item(field, wide);
            } else {
                flow = flow.text(" in all colors", window);
            }
            if look.effect.moves() {
                let (field, wide) = self.inline_field(FieldKey::GlowSpeed, "Speed, 1 to 15", &look.speed.to_string(), kind, front, window, cx);
                flow = flow.text(", speed ", window).item(field, wide);
            }
            let bright = (u32::from(look.brightness) * 100).div_ceil(u32::from(FULL)).to_string();
            let (field, wide) = self.inline_field(FieldKey::GlowBrightness, "Brightness, percent", &bright, kind, front, window, cx);
            flow = flow.text(", ", window).item(field, wide).text(" % bright", window);
            out.push(line(top + 64.0).child(flow.stack(room, false, false).items_center()).into_any_element());
        }
        out
    }

    // ------------------------------------------------------------ the disc

    pub(super) fn glow_chooser(&mut self, curve: Curve, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (cream, page) = (rgb(CREAM), self.page_color());
        let look = self.board.look().clone();
        let painting = self.is_painting();
        let bow = Bow::new(&curve, SPARE);
        let color = (painting || look.one_color().is_some()).then(|| self.board.color());
        let hued = color.filter(|c| *c != WHITE && *c != DARK);
        let dim = if look.effect == Effect::Off { 0.35 } else { 1.0 };
        let mut out = self.hue_bow(bow, "glow hue", hued, dim, Self::grab_glow, |v, color| v.board.set_color(color), window, cx);

        // White has no hue, and neither has a key without a light.
        let ends = [("White", WHITE, 32.0), ("No light", DARK, 76.0)];
        for (name, paint, far) in ends.into_iter().take(if painting { 2 } else { 1 }) {
            let spot = bow.after(far);
            let on = color == Some(paint);
            let size = if on { 28.0 } else { 26.0 };
            out.push(ring(spot.0, spot.1, size + if on { 16.0 } else { 6.0 }, if on { 5.0 } else { 3.0 }, cream, rgb(INK)).into_any_element());
            let (button, _) = self.bubble(name, name, spot, size, from_bytes(paint), cream, window, cx);
            out.push(chosen(button, on).on_click(click(cx, move |v, _, _| v.board.set_color(paint))).into_any_element());
        }

        let (title, now) = if painting { ("Paint the keys", "click, drag over them, or fill") } else { ("Pick a light", about(self.deck_look().effect)) };
        out.push(
            at(curve.at(104.0, 62.0), 82.0)
                .child(announced("glow title", title, words(title, Type::new(38.0, HEAVY).tight(-0.02).line(41.8), cream)))
                .child(div().mt(px(4.0)).child(announced("glow now", now, words(now, Type::new(18.0, MEDIUM), page))))
                .into_any_element(),
        );

        let low = h < 760.0;
        if painting {
            let row = if low { 46.0 } else { 52.0 };
            let mut y = if low { 186.0 } else { 206.0 };
            for (name, has) in FILLS {
                let kind = Type::new(34.0, HEAVY).tight(-0.02).line(row);
                let button = self.press(format!("fill {name}"), format!("Fill {name}"), cream, window, cx);
                let button = button.absolute().left(px(curve.at(y + row / 2.0, 62.0))).top(px(y)).opacity(0.74).hover(|s| s.opacity(1.0));
                out.push(button.child(words(name, kind, cream)).on_click(click(cx, move |v, _, _| v.fill(has))).into_any_element());
                y += row;
            }
            return out;
        }

        // All of them fit, so that nothing has to be looked for.
        let lines: usize = EFFECTS.iter().map(|(_, list)| list.len().div_ceil(2)).sum();
        let (head, gap) = if low { (28.0, 7.0) } else { (32.0, 14.0) };
        let start = if low { 160.0 } else { 176.0 };
        let row = ((h - start - 34.0 - 3.0 * head - 2.0 * gap) / lines as f32).clamp(28.0, 40.0);
        let kind = Type::new(row * 0.63, HEAVY).tight(-0.01).line(row);
        let mut y = start;
        for (group, list) in EFFECTS {
            let title = words(group, Type::new(17.0, MEDIUM).line(head), page);
            out.push(at(curve.at(y + head / 2.0, 62.0), y).child(title).into_any_element());
            y += head;
            let mut rows = div().id(group).role(Role::RadioGroup).aria_label(group);
            for pair in list.chunks(2) {
                let left = curve.at(y + row / 2.0, 62.0);
                for (i, effect) in pair.iter().copied().enumerate() {
                    let on = effect == look.effect;
                    let button = chosen(self.quiet(effect.name(), kind, if on { page } else { cream }, on, window, cx), on);
                    let button = button.absolute().left(px(left + 7.5 * kind.size * i as f32)).top(px(y));
                    // The keyboard shows it before it is chosen.
                    let button = button.on_hover(cx.listener(move |v, over: &bool, _, cx| {
                        if *over {
                            v.tried = Some(effect);
                        } else if v.tried == Some(effect) {
                            v.tried = None;
                        }
                        cx.notify();
                    }));
                    rows = rows.child(button.on_click(click(cx, move |v, _, _| v.board.set_effect(effect))));
                }
                y += row;
            }
            out.push(rows.into_any_element());
            y += gap;
        }
        out
    }

    fn fill(&mut self, has: Has) {
        let color = self.board.paint;
        self.board.edit(|l| {
            for (_, place) in crate::keyboard::lights().filter(|k| has(k.0)) {
                l.set_key(place, color);
            }
        });
    }

    fn grab_glow(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.drag = Some(Drag::Glow);
        self.drag_glow(event.position.y.into());
        cx.notify();
    }

    pub(super) fn drag_glow(&mut self, y: f32) {
        let hue = Bow::new(&Curve::new(self.size.height.into()), SPARE).hue(y);
        self.board.set_color(hue_color(hue));
    }

    pub(super) fn on_glow_field(&mut self, key: FieldKey, event: FieldEvent, text: &str) {
        let number = text.trim().parse::<f32>().ok().filter(|n| n.is_finite());
        let done = matches!(event, FieldEvent::Left | FieldEvent::Entered);
        match (key, event, number) {
            (FieldKey::GlowHex, ..) => {
                if let Some(color) = parse_hex(text).filter(|c| *c != self.board.color()) {
                    self.board.set_color(color);
                }
            }
            (FieldKey::GlowSpeed, FieldEvent::Stepped(by), _) => {
                self.board.edit(|l| l.speed = (i32::from(l.speed) + by).clamp(1, i32::from(FULL)) as u8);
            }
            (FieldKey::GlowSpeed, _, Some(n)) if done || (1.0..=15.0).contains(&n) => {
                self.board.edit(|l| l.speed = n.clamp(1.0, 15.0) as u8);
            }
            // The keyboard knows fifteen steps.
            (FieldKey::GlowBrightness, FieldEvent::Stepped(by), _) => {
                self.board.edit(|l| l.brightness = (i32::from(l.brightness) + by).clamp(1, i32::from(FULL)) as u8);
            }
            (FieldKey::GlowBrightness, _, Some(n)) if done || (1.0..=100.0).contains(&n) => {
                self.board.edit(|l| l.brightness = (n.clamp(1.0, 100.0) * f32::from(FULL) / 100.0).round().max(1.0) as u8);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_effect_is_offered_once() {
        let mut offered: Vec<_> = EFFECTS.iter().flat_map(|e| e.1).map(|e| e.name()).collect();
        // Painting is chosen above.
        assert_eq!(offered.len(), Effect::ALL.len() - 1);
        offered.sort_unstable();
        offered.dedup();
        assert_eq!(offered.len(), Effect::ALL.len() - 1);
    }

    #[test]
    fn fills_are_on_the_keyboard() {
        let count = |i: usize| CAPS.iter().filter(|c| can_paint(c).is_some() && FILLS[i].1(c.usage)).count();
        assert_eq!([1, 2, 3, 4, 5].map(count), [26, 10, 4, 12, 4]);
        assert!(count(0) == crate::keyboard::lights().count() && count(6) >= 16);
    }
}

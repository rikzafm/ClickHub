//! The lights page: a dark room lit by the mouse, and a ring of hues around it.

use super::field::{FieldEvent, Look};
use super::mouse::{Glow, LOGO};
use super::parts::{Flow, announced, at, chosen, click, paragraph, underline};
use super::text::Type;
use super::theme::*;
use super::{Drag, FieldKey, View, motion};
use crate::onboard::{Effect, Light};
use gpui::{
    AnyElement, Context, KeyDownEvent, MouseButton, MouseDownEvent, RenderImage, Role, Window,
    div, img, prelude::*, px,
};
use std::sync::Arc;

const EFFECTS: [(Effect, &str); 4] = [
    (Effect::Off, "Off"),
    (Effect::Fixed, "Solid"),
    (Effect::Breathing, "Breathing"),
    (Effect::Cycle, "Cycle"),
];

/// How thick the ring of hues is.
const BAND: f32 = 14.5;

/// What a light looks like when the mouse says that it is this colour now.
fn real_glow(light: &Light, now: [u8; 3]) -> Glow {
    let brightest = |c: [u8; 3]| f32::from(c[0].max(c[1]).max(c[2]));
    match light.effect {
        // Only its brightness changes. The colour of what is nearly dark says little.
        Effect::Breathing if brightest(light.color) > 0.0 => {
            Glow { color: from_bytes(light.color), strength: (brightest(now) / brightest(light.color)).min(1.0) }
        }
        Effect::Cycle if brightest(now) > 0.0 => {
            let full = now.map(|v| (f32::from(v) * 255.0 / brightest(now)).round() as u8);
            Glow { color: from_bytes(full), strength: brightest(now) / 255.0 }
        }
        _ => glow(light, 0.0),
    }
}

/// What a light looks like `now` seconds after it was lit.
fn glow(light: &Light, now: f32) -> Glow {
    let level = f32::from(light.brightness) / 100.0;
    let phase = (now * 1000.0 / f32::from(light.period_ms.max(1))).fract();
    let color = from_bytes(light.color);
    match light.effect {
        Effect::Off | Effect::Other(_) => Glow { color, strength: 0.0 },
        Effect::Fixed if light.color == [0; 3] => Glow { color, strength: 0.0 },
        Effect::Fixed => Glow { color, strength: 1.0 },
        Effect::Cycle => Glow { color: cycle_color(phase), strength: level },
        Effect::Breathing => {
            let low = motion::bezier(motion::EASE_IN_OUT, 1.0 - (2.0 * phase - 1.0).abs());
            Glow { color, strength: level + (0.1 * level - level) * low }
        }
    }
}

/// All hues in a circle, red at the top.
fn hue_ring(size: u32, band: f32) -> Arc<RenderImage> {
    let middle = size as f32 / 2.0;
    let pixels = image::RgbaImage::from_fn(size, size, |x, y| {
        let (dx, dy) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
        let r = dx.hypot(dy);
        let cover = (middle - r).clamp(0.0, 1.0) * (r - (middle - band)).clamp(0.0, 1.0);
        let [r, g, b] = hue_color(dx.atan2(-dy).to_degrees());
        // GPUI wants blue first.
        image::Rgba([b, g, r, (cover * 255.0) as u8])
    });
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

/// The light of the logo on the room: the colour fading out in a circle.
fn room_light([r, g, b]: [u8; 3]) -> Arc<RenderImage> {
    const SIZE: u32 = 96;
    let middle = SIZE as f32 / 2.0;
    let pixels = image::RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let far = (x as f32 + 0.5 - middle).hypot(y as f32 + 0.5 - middle) / middle;
        // The design's gradient: 52 % in the middle, 16 % a little over half way, then nothing.
        let turn = 0.38 / 0.68;
        let strength = if far < turn { 0.52 - 0.36 * far / turn } else { 0.16 * (1.0 - far) / (1.0 - turn) };
        image::Rgba([b, g, r, (strength.max(0.0) * 255.0).round() as u8])
    });
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

fn ring_of(w: f32, h: f32) -> (f32, f32, f32) {
    (w / 2.0, h / 2.0 + 26.0, (h - 210.0) / 2.0)
}

impl View {
    pub(super) fn light_glows(&self) -> [Glow; 2] {
        let lights = &self.state.slot().lights;
        if let Some(colors) = self.state.live_colors() {
            return std::array::from_fn(|i| real_glow(&lights[i], colors[i]));
        }
        let now = if self.motion.still { 0.0 } else { self.motion.now.as_secs_f32() };
        lights.map(|l| glow(&l, now))
    }

    /// Whether a light is on that changes by itself.
    pub(super) fn lights_move(&self) -> bool {
        match super::Device::of(self.page) {
            Some(super::Device::Pc) => return self.pc_moves(),
            Some(super::Device::Keyboard) => return self.deck_moves(),
            _ => {}
        }
        self.state.slot().lights.iter().any(|l| matches!(l.effect, Effect::Cycle | Effect::Breathing))
    }

    pub(super) fn lights_linked(&self) -> bool {
        let lights = &self.state.slot().lights;
        self.linked.unwrap_or(lights[0] == lights[1])
    }

    /// The light being edited, and its zone.
    fn light(&self) -> (Light, usize) {
        let zone = if self.lights_linked() { 0 } else { self.zone };
        (self.state.slot().lights[zone], zone)
    }

    fn edit_light(&mut self, f: impl FnOnce(&mut Light)) {
        let (both, zone) = (self.lights_linked(), self.light().1);
        self.state.edit_light(zone, both, f);
    }

    /// The picture of a room in this light, made when the light is another.
    pub(super) fn lit_room(&mut self, color: [u8; 3], window: &mut Window, cx: &mut Context<Self>) -> Arc<RenderImage> {
        if let Some((_, image)) = self.room_light.as_ref().filter(|l| l.0 == color) {
            return image.clone();
        }
        let image = room_light(color);
        if let Some((_, old)) = self.room_light.replace((color, image.clone())) {
            cx.drop_image(old, Some(window));
        }
        image
    }

    pub(super) fn lights_backdrop(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let logo = self.light_glows()[1];
        // Lit from where the logo is on its way to.
        let pose = self.pose(w, h).0;
        let (x, y) = pose.at(LOGO.0, LOGO.1);
        let reach = x.max(w - x).hypot(y.max(h - y));
        if logo.strength > 0.0 {
            let c = gpui::Rgba::from(logo.color);
            let color = [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8);
            let image = self.lit_room(color, window, cx);
            let radius = reach * 0.68;
            let light = at(x - radius, y - radius).opacity(logo.strength);
            out.push(light.child(img(image).size(px(2.0 * radius))).into_any_element());
        }

        let (cx_, cy, r) = ring_of(w, h);
        let screen = window.scale_factor();
        let key = ((2.0 * r * screen).round() as u32, screen.to_bits());
        if self.hue_ring.as_ref().is_none_or(|ring| ring.0 != key)
            && let Some((_, old)) = self.hue_ring.replace((key, hue_ring(key.0, BAND * screen)))
        {
            cx.drop_image(old, Some(window));
        }
        let (light, _) = self.light();
        if let Some((_, image)) = &self.hue_ring {
            let dim = matches!(light.effect, Effect::Off | Effect::Other(_));
            out.push(
                at(cx_ - r, cy - r)
                    .opacity(if dim { 0.25 } else { 1.0 })
                    .child(img(image.clone()).size(px(2.0 * r)))
                    .into_any_element(),
            );
        }
        out
    }

    pub(super) fn lights_page(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cream = rgb(CREAM);
        let (light, _) = self.light();
        let colored = matches!(light.effect, Effect::Fixed | Effect::Breathing);
        let timed = matches!(light.effect, Effect::Cycle | Effect::Breathing);
        let mut out: Vec<AnyElement> = Vec::new();

        if colored {
            let (x, y, r) = ring_of(w, h);
            // Grabbing anywhere on the band works, so it is covered with a few invisible squares.
            for i in 0..48 {
                let (s, c) = (i as f32 * 7.5_f32).to_radians().sin_cos();
                let grip = at(x + (r - BAND / 2.0) * s - 21.0, y - (r - BAND / 2.0) * c - 21.0).size(px(42.0));
                out.push(
                    grip.cursor_grab()
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::grab_hue))
                        .into_any_element(),
                );
            }
            let (s, c) = hue_of(light.color).to_radians().sin_cos();
            let (hx, hy) = (x + (r - 7.0) * s, y - (r - 7.0) * c);
            let handle = self
                .press("hue", format!("Hue, {}", hex_text(light.color)), cream, window, cx)
                .role(Role::Slider)
                .aria_numeric_value(hue_of(light.color).round().into())
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(359.0)
                .absolute()
                .left(px(hx - 23.0))
                .top(px(hy - 23.0))
                .size(px(46.0))
                .rounded(px(23.0))
                .border_5()
                .border_color(cream)
                .bg(from_bytes(light.color))
                .cursor_grab()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::grab_hue))
                .on_key_down(cx.listener(|v, e: &KeyDownEvent, _, cx| {
                    let step = match e.keystroke.key.as_str() {
                        "right" | "up" => 5.0,
                        "left" | "down" => -5.0,
                        _ => return,
                    };
                    v.edit_light(|l| l.color = hue_color(hue_of(l.color) + step));
                    cx.notify();
                }));
            out.push(handle.into_any_element());
        }

        let big = Type::new(46.0, HEAVY).tight(-0.02).line(53.36);
        let tall = 4.0 * 53.36 + 3.0 * 2.0;
        let mut effects = at(40.0, (h - tall) / 2.0)
            .id("effects")
            .role(Role::RadioGroup)
            .aria_label("Effect")
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.0));
        for (effect, name) in EFFECTS {
            let on = light.effect == effect;
            let color = if on && colored { from_bytes(light.color) } else { cream };
            let button = chosen(self.quiet(name, big, color, on, window, cx), on);
            effects = effects.child(button.on_click(click(cx, move |v, _, _| v.edit_light(|l| l.effect = effect))));
        }
        out.push(effects.into_any_element());

        let kind = Type::new(27.0, MEDIUM).line(33.0);
        let mut lines: Vec<AnyElement> = Vec::new();
        if let Effect::Other(code) = light.effect {
            let text = format!("Set by other software (effect {code:02x}). It stays as it is until you pick one.");
            lines.push(announced("effect", &text, paragraph(&text, Type::new(21.0, MEDIUM), cream, 230.0, false, window)).into_any_element());
        }
        if colored {
            let line = self.sentence_field("in ", FieldKey::Hex, "Color, as a hex code", hex_text(light.color), "", kind, window, cx);
            lines.push(line);
        }
        if timed {
            let seconds = f64::from(light.period_ms) / 1000.0;
            let text = format!("{}", (seconds * 100.0).round() / 100.0);
            lines.push(self.sentence_field("every ", FieldKey::Seconds, "Seconds", text, " s", kind, window, cx));
            let text = light.brightness.to_string();
            lines.push(self.sentence_field("at ", FieldKey::Brightness, "Brightness, percent", text, " %", kind, window, cx));
        }
        out.push(
            div()
                .absolute()
                .right(px(40.0))
                .top_0()
                .h(px(h))
                .w(px(230.0))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(22.0))
                .pb(px(2.0))
                .children(lines)
                .into_any_element(),
        );
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn sentence_field(
        &mut self,
        before: &str,
        key: FieldKey,
        label: &'static str,
        text: String,
        after: &str,
        kind: Type,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let color = rgb(CREAM);
        let (field, width) = self.inline_field(key, label, &text, kind, color, window, cx);
        let flow = Flow::new(kind, color, window).text(before, window).item(field, width).text(after, window);
        flow.stack(300.0, false, false).into_any_element()
    }

    /// A field that is part of a sentence: heavy, with a line under it. Returned with its width.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn inline_field(
        &mut self,
        key: FieldKey,
        label: &'static str,
        text: &str,
        kind: Type,
        color: gpui::Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, f32) {
        let inner = Type { weight: HEAVY, ..kind };
        let mut look = Look::new(label, inner, color);
        look.numeric = !matches!(key, FieldKey::Hex | FieldKey::ShineHex | FieldKey::GlowHex | FieldKey::Phrase);
        if key == FieldKey::Phrase {
            look.placeholder = if self.typing == Some(super::Typing::App) { "an app, folder or address" } else { "your phrase" }.into();
        }
        let hint = look.placeholder.clone();
        let field = self.field(key, text, look, window, cx);
        let shown = field.read(cx).text().to_owned();
        let shown = if shown.is_empty() { hint.to_string() } else { shown };
        let least = if key == FieldKey::Phrase { 160.0 } else { inner.size * 0.5 };
        let width = super::text::width(window, &shown, inner).max(least);
        let element = div().relative().min_w(px(least)).child(field).child(underline(kind, color));
        (element.into_any_element(), width)
    }

    fn grab_hue(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.drag = Some(Drag::Hue);
        self.drag_hue(event.position.x.into(), event.position.y.into());
        cx.notify();
    }

    pub(super) fn drag_hue(&mut self, x: f32, y: f32) {
        let (cx, cy, _) = ring_of(self.size.width.into(), self.size.height.into());
        let color = hue_color((x - cx).atan2(cy - y).to_degrees());
        self.edit_light(|l| l.color = color);
    }

    pub(super) fn on_light_field(&mut self, key: FieldKey, event: FieldEvent, text: &str) {
        let number = text.trim().parse::<f32>().ok().filter(|n| n.is_finite());
        match (key, event) {
            (FieldKey::Hex, FieldEvent::Edited | FieldEvent::Left | FieldEvent::Entered) => {
                if let Some(color) = parse_hex(text) {
                    self.edit_light(|l| l.color = color);
                }
            }
            (FieldKey::Seconds, FieldEvent::Edited) => {
                if let Some(s) = number.filter(|s| (1.0..=20.0).contains(s)) {
                    self.edit_light(|l| l.period_ms = (s * 1000.0).round() as u16);
                }
            }
            (FieldKey::Seconds, FieldEvent::Left | FieldEvent::Entered) => {
                if let Some(s) = number {
                    self.edit_light(|l| {
                        // Showing a time outside the usual range does not change it.
                        if (f32::from(l.period_ms) - s * 1000.0).abs() >= 5.0 {
                            l.period_ms = (s.clamp(1.0, 20.0) * 1000.0).round() as u16;
                        }
                    });
                }
            }
            (FieldKey::Seconds, FieldEvent::Stepped(by)) => {
                self.edit_light(|l| {
                    let ms = (i32::from(l.period_ms) + by * 500).clamp(1000, 20_000);
                    l.period_ms = ms as u16;
                });
            }
            (FieldKey::Brightness, FieldEvent::Edited) => {
                if let Some(b) = number.filter(|b| (1.0..=100.0).contains(b)) {
                    self.edit_light(|l| l.brightness = b as u8);
                }
            }
            (FieldKey::Brightness, FieldEvent::Left | FieldEvent::Entered) => {
                if let Some(b) = number {
                    self.edit_light(|l| l.brightness = b.clamp(1.0, 100.0) as u8);
                }
            }
            (FieldKey::Brightness, FieldEvent::Stepped(by)) => {
                self.edit_light(|l| l.brightness = (i32::from(l.brightness) + by * 5).clamp(1, 100) as u8);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lights_do_what_they_say() {
        let light = Light { effect: Effect::Breathing, color: [0, 200, 255], period_ms: 4000, brightness: 80 };
        assert_eq!(glow(&light, 0.0).strength, 0.8);
        assert!((glow(&light, 2.0).strength - 0.08).abs() < 0.01);
        for effect in [Effect::Off, Effect::Other(4)] {
            assert_eq!(glow(&Light { effect, ..light }, 1.0).strength, 0.0);
        }
        assert_eq!(glow(&Light { effect: Effect::Fixed, ..light }, 1.0).strength, 1.0);
        let real = |effect, now| real_glow(&Light { effect, ..light }, now);
        let half = real(Effect::Breathing, [0, 100, 128]);
        assert!((half.strength - 0.5).abs() < 0.01 && half.color == from_bytes([0, 200, 255]));
        assert_eq!(real(Effect::Cycle, [0, 64, 128]).color, from_bytes([0, 128, 255]));
        assert_eq!(real(Effect::Fixed, [1, 1, 1]).strength, 1.0);
        let start = glow(&Light { effect: Effect::Cycle, ..light }, 0.0).color;
        assert!((start.h - rgb(0xff3b30).h).abs() < 0.01);
    }
}

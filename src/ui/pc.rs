//! The PC page: the PC in the light it gives, a label at everything that can be read or lit, and
//! the disc that chooses how a light shines.

use super::case::{Camera, Scene, level};
use super::field::FieldEvent;
use super::mouse::REACH;
use super::parts::{announced, at, chosen, click};
use super::pen::{circle, filled, stroked, through};
use super::text::{Type, Under, width, words};
use super::theme::*;
use super::{Curve, Disc, Drag, FieldKey, Page, View, motion};
use crate::pc::{Effect, Lamp, Part, Processor};
use gpui::{
    AnyElement, Context, CursorStyle, DispatchPhase, FillRule, Hitbox, HitboxBehavior, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Role, Window, canvas, div, prelude::*, px, solid_background,
};
use std::f32::consts::TAU;
use std::rc::Rc;

/// A light floods the window with the nearest of the app's own colours, by the hue they stand for.
const FLOOD: [(f32, u32); 10] = [
    (-25.0, 0xf5a3c4), (16.0, 0xff7f50), (45.0, 0xf6c945), (72.0, 0xc3dc5e), (150.0, 0x8fd3b0), (187.0, 0x6fd0d8),
    (222.0, 0x93b4fb), (265.0, 0xc4a6f8), (335.0, 0xf5a3c4), (376.0, 0xff7f50),
];
const GREY: u32 = 0xc6c4bd;
const ORANGE: u32 = 0xff7f50;
/// The same colours in a circle, for a light that shows them all.
const WIND: [u32; 8] = [0xffb08e, 0xf6c945, 0xc3dc5e, 0x8fd3b0, 0x6fd0d8, 0x93b4fb, 0xc4a6f8, 0xf5a3c4];

const STILL: super::mouse::Pose = super::mouse::Pose { x: 0.0, y: 0.0, degrees: 0.0, scale: 1.0 };

pub fn flood(color: [u8; 3]) -> gpui::Hsla {
    let (min, max) = (color.iter().min().unwrap_or(&0), color.iter().max().unwrap_or(&0));
    if max - min < 30 {
        return rgb(GREY);
    }
    let hue = hue_of(color);
    let i = FLOOD.iter().position(|f| f.0 >= hue).unwrap_or(FLOOD.len() - 1).max(1);
    let ((from, a), (to, b)) = (FLOOD[i - 1], FLOOD[i]);
    mix(rgb(b), rgb(a), (hue - from) / (to - from))
}

/// The hues along the edge of the disc, red at both ends.
#[derive(Clone, Copy)]
pub(super) struct Bow {
    x: f32,
    r: f32,
    middle: f32,
    /// How far it reaches up and down, as an angle.
    reach: f32,
}

impl Bow {
    /// `spare` is what it leaves free at both ends.
    pub(super) fn new(curve: &Curve, spare: f32) -> Self {
        Self { x: curve.x, r: curve.r, middle: curve.middle, reach: (curve.middle / curve.r).asin() - 0.07 - spare / curve.r }
    }

    /// The middle of the band, this far below its lower end.
    pub(super) fn after(&self, far: f32) -> (f32, f32) {
        let (s, c) = (self.reach + far / self.r).sin_cos();
        (self.x - (self.r - 8.0) * c, self.middle + (self.r - 8.0) * s)
    }

    fn at(&self, r: f32, hue: f32) -> (f32, f32) {
        let (s, c) = (self.reach * (hue / 180.0 - 1.0)).sin_cos();
        (self.x - r * c, self.middle + r * s)
    }

    pub(super) fn hue(&self, y: f32) -> f32 {
        let angle = ((y - self.middle) / self.r).clamp(-1.0, 1.0).asin();
        ((angle / self.reach + 1.0) * 180.0).clamp(0.0, 359.9)
    }
}

/// All of our colors in a circle, with arms that trail behind.
pub(super) fn wind(x: f32, y: f32, r: f32, turn: f32) -> AnyElement {
    let wind = canvas(|_, _, _| (), move |_, _, window, _| {
        for (i, color) in WIND.into_iter().enumerate() {
            let arm = |from: f32| {
                (0..=30).map(move |j| {
                    let far = j as f32 / 30.0;
                    let (s, c) = (turn + from * TAU / 8.0 + 1.1 * far).sin_cos();
                    (x + r * far * c, y + r * far * s)
                })
            };
            let (a, b) = (i as f32, i as f32 + 1.01);
            let rim = (1..12).map(|j| {
                let (s, c) = (turn + (a + (b - a) * j as f32 / 12.0) * TAU / 8.0 + 1.1).sin_cos();
                (x + r * c, y + r * s)
            });
            let shape = through(arm(a).chain(rim).chain(arm(b).rev()), true);
            if let Some(path) = filled(&shape, &STILL, FillRule::NonZero) {
                window.paint_path(path, rgb(color));
            }
        }
    });
    wind.absolute().size_full().into_any_element()
}

/// From beside a label, over the edge of the case, to what the label is about.
struct Line {
    end: f32,
    edge: f32,
    x: f32,
    y: f32,
}

struct Label {
    /// What it lights, if anything.
    part: Option<Part>,
    name: &'static str,
    text: String,
    big: bool,
    /// Where its line goes.
    spot: [f32; 3],
    right: bool,
    set_up: bool,
}

impl View {
    /// How far into its effects everything is.
    pub(super) fn seconds(&self) -> f32 {
        if self.motion.still { 0.0 } else { self.motion.now.as_secs_f32() }
    }

    pub(super) fn pc_is_dark(&self) -> bool {
        self.pc.lamp().effect == Effect::Off
    }

    pub(super) fn pc_color(&self) -> gpui::Hsla {
        let lamp = self.pc.lamp();
        if lamp.effect.is_colored() { flood(lamp.color) } else { rgb(ORANGE) }
    }

    pub(super) fn pc_moves(&self) -> bool {
        Part::ALL.iter().any(|p| self.pc.lights().of(*p).effect.moves())
    }

    /// Where the PC belongs.
    pub(super) fn pc_camera(&self, w: f32, h: f32) -> Camera {
        let size = (h - 150.0) / 590.0;
        let yaw = match (self.pc.apart(), self.pc.part()) {
            (false, _) => 0.62,
            (true, Part::Fans) => 0.74,
            (true, _) => 0.12,
        };
        if self.disc_open {
            Camera { x: ((w - 455.0) / 2.0 + 24.0).max(404.0), y: h / 2.0 + 50.0, scale: size * 0.86, yaw }
        } else {
            Camera { x: w / 2.0, y: h / 2.0 + 44.0, scale: size, yaw }
        }
    }

    fn pc_camera_now(&mut self, w: f32, h: f32) -> Camera {
        let to = self.pc_camera(w, h);
        let mut glide = |name: &str, to: f32| self.motion.to(name, to, 0.65, motion::GLIDE);
        Camera { x: glide("pc x", to.x) + 2.0 * w - self.desk, y: glide("pc y", to.y), scale: glide("pc size", to.scale), yaw: glide("pc turn", to.yaw) }
    }

    /// The PC on its way in or out, while another device is looked at.
    pub(super) fn passing_pc(&mut self, w: f32, h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.page == Page::Pc || self.desk <= w * 1.02 {
            return None;
        }
        let (camera, lights) = (self.pc_camera_now(w, h), *self.pc.lights());
        let (page, now) = (self.page_color(), self.seconds());
        Some(self.pc_drawing(Rc::new(Scene::new(camera, &lights)), lights, vec![], vec![], [page; 2], now, cx))
    }

    /// The big circle, which moves with the light.
    pub(super) fn pc_backdrop(&mut self, w: f32, h: f32) -> Vec<AnyElement> {
        let x = self.pc_camera_now(w, h).x;
        let (lamp, now) = (*self.pc.lamp(), self.seconds());
        let (y, r) = (h * 0.56, h * 0.46);
        let mut out = Vec::new();
        let all = matches!(lamp.effect, Effect::Rainbow | Effect::Cycle);
        if all {
            // It turns once a minute.
            out.push(wind(x, y, r, now / 60.0 * TAU));
        }
        let white = if self.pc_is_dark() { 0.05 } else if all { 0.22 } else { 0.17 };
        // The same rhythm as the light: a swell for breathing, a blink for flashing.
        let share = level(&Lamp { brightness: 100, ..lamp }, now);
        let (size, alpha) = match lamp.effect {
            Effect::Breathing => (0.9 + 0.1 * (share - 0.1) / 0.9, 1.0),
            Effect::Flash | Effect::DoubleFlash => (1.0, 0.35 + 0.65 * (share - 0.05) / 0.95),
            _ => (1.0, 1.0),
        };
        out.push(super::round(x, y, 2.0 * r * size, rgba(0xffffff, white * alpha)).into_any_element());
        out
    }

    fn pc_labels(&self) -> Vec<Label> {
        let readings = self.pc.readings();
        let label = |part, name, text: String, spot, right| Label { part, name, text, big: false, spot, right, set_up: false };
        let degrees = |d: Option<i32>, l: Label| match d {
            Some(d) => Label { text: format!("{d}°"), big: true, ..l },
            None => Label { text: "…".into(), ..l },
        };
        let processor = label(None, "Processor", String::new(), [-62.0, 62.0, -123.0], false);
        let mut out = vec![
            label(None, "Fan speed", "Automatic".into(), [205.0, 112.0, -105.0], true),
            match readings.processor {
                Processor::NeedsSetup => Label { text: "Show it".into(), set_up: true, ..processor },
                Processor::Degrees(d) => degrees(Some(d), processor),
                Processor::Unknown => degrees(None, processor),
            },
            degrees(readings.card, label(None, "Graphics card", String::new(), [-176.0, -33.0, -54.0], false)),
        ];
        let effect = |part| self.pc.lights().of(part).effect.name().to_owned();
        let front = [205.0, -10.0, -105.0];
        if self.pc.apart() {
            let fans = if self.disc_open { "Fans" } else { Part::Fans.name() };
            out.push(label(Some(Part::Logo), Part::Logo.name(), effect(Part::Logo), [-134.0, -68.0, -54.0], false));
            out.push(label(Some(Part::CardFans), Part::CardFans.name(), effect(Part::CardFans), [-128.0, -111.0, -40.0], false));
            out.push(label(Some(Part::Fans), fans, effect(Part::Fans), front, true));
        } else {
            out.push(label(Some(Part::Fans), "All lights", effect(Part::Fans), front, true));
        }
        out
    }

    pub(super) fn pc_page(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let camera = self.pc_camera_now(w, h);
        let (ink, page, now) = (self.front(), self.page_color(), self.seconds());
        let lights = *self.pc.lights();
        let scene = match self.case.take().filter(|s| s.fits(camera, &lights)) {
            Some(scene) => scene,
            None => Rc::new(Scene::new(camera, &lights)),
        };
        self.case = Some(scene.clone());
        let labels = self.pc_labels();
        let (left, right) = camera.sides();
        // Beside the disc there is less room for the lines to go on outside the case.
        let reach = self.motion.to("pc reach", if self.disc_open { 10.0 } else { REACH }, 0.65, motion::GLIDE);
        let gap = reach + 8.0;
        let open = self.disc_open.then(|| self.pc.part());
        let mut marked: Vec<Part> = open.filter(|_| self.pc.apart()).into_iter().collect();
        marked.extend(self.hovered_light);
        let lines: Vec<_> = labels
            .iter()
            .map(|l| {
                let (x, y) = camera.at(l.spot);
                let (edge, out) = if l.right { (right, reach) } else { (left, -reach) };
                Line { end: edge + out, edge, x, y }
            })
            .collect();

        let mut out = vec![self.pc_drawing(scene, lights, marked, lines, [page, ink], now, cx)];
        for l in labels {
            let y = camera.at(l.spot).1;
            // With the disc open there is no room to say it all.
            let text = if self.disc_open && !l.big && !l.set_up { "" } else { &l.text };
            let on = open.is_some_and(|p| l.part == Some(p));
            let big = Type::new(30.0, HEAVY).tight(-0.03).line(24.0);
            let small = Type::new(19.0, MEDIUM).line(24.0);
            let name = Type { weight: HEAVY, ..small };
            let small = if l.set_up { name } else { small };
            let (name, value, up) = if l.big { (name.level_with(big), big, 13.9) } else { (name, small, 12.0) };
            let space = if text.is_empty() { 0.0 } else { 8.0 };
            let wide = width(window, l.name, name) + space + width(window, text, value);
            let x = if l.right { right + gap } else { left - gap - wide };
            let line = div()
                .flex()
                .items_start()
                .gap(px(space))
                .child(words(l.name, name, ink).under(if on { Under::Straight(3.0) } else { Under::Nothing }))
                .child(words(text.to_owned(), value, ink));
            let place = |d: gpui::Stateful<gpui::Div>| d.absolute().left(px(x)).top(px(y - up - 6.0)).py(px(6.0)).child(line);
            // Shortened only to look at.
            let whole = l.part.filter(|_| self.pc.apart()).map_or(l.name, Part::name);
            let label = format!("{whole}: {}", l.text);
            out.push(match l.part {
                Some(part) => place(chosen(self.press(format!("label {}", l.name), label, ink, window, cx), on))
                    .on_click(click(cx, move |v, _, _| v.choose_light(part)))
                    .into_any_element(),
                None if l.set_up => place(self.press(format!("label {}", l.name), label, ink, window, cx))
                    .on_click(click(cx, |v, _, _| v.pc.set_up()))
                    .into_any_element(),
                None => place(div().id(l.name).role(Role::Label).aria_label(label)).into_any_element(),
            });
        }
        out
    }

    /// The drawing with its lines, which can be pointed at.
    #[allow(clippy::too_many_arguments)]
    fn pc_drawing(
        &self,
        scene: Rc<Scene>,
        lights: crate::pc::Lights,
        marked: Vec<Part>,
        lines: Vec<Line>,
        [page, ink]: [gpui::Hsla; 2],
        now: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let pointing = self.hovered_light.is_some();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox: Hitbox, window, _| {
                scene.paint(window, &lights, page, &marked, now);
                for Line { end, edge, x, y } in lines {
                    let line = |from, to| stroked(&through([(from, y), (to, y)], false), &STILL, 1.6, false);
                    let dot = filled(&circle(x, y, 4.8), &STILL, FillRule::NonZero);
                    // As on the mouse: in the page's colour on the PC, and like the words beside it.
                    for (path, color) in [(line(end, edge), ink), (line(edge, x), page), (dot, page)] {
                        if let Some(path) = path {
                            window.paint_path(path, solid_background(color));
                        }
                    }
                }
                if pointing {
                    window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                }
                let find = move |x: gpui::Pixels, y: gpui::Pixels, window: &Window| {
                    hitbox.is_hovered(window).then(|| scene.part_at(x.into(), y.into())).flatten()
                };
                let (v, over) = (view.clone(), find.clone());
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let over = over(e.position.x, e.position.y, window);
                        v.update(cx, |v, cx| {
                            if std::mem::replace(&mut v.hovered_light, over) != over {
                                cx.notify();
                            }
                        });
                    }
                });
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && e.button == MouseButton::Left
                        && let Some(part) = find(e.position.x, e.position.y, window)
                    {
                        view.update(cx, |v, cx| {
                            v.choose_light(part);
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// Open the disc for a light. While all shine together it is for all.
    pub fn choose_light(&mut self, part: Part) {
        if self.page != Page::Pc {
            // It is only passing by.
            return;
        }
        self.stop_recording();
        self.pc.pick(part);
        (self.disc, self.disc_open) = (Some(Disc::Light), true);
    }

    pub(super) fn light_chooser(&mut self, curve: Curve, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (cream, page) = (rgb(CREAM), self.page_color());
        let lamp = *self.pc.lamp();
        let bow = Bow::new(&curve, 0.0);
        let dim = if lamp.effect == Effect::Off { 0.35 } else { 1.0 };
        let color = lamp.effect.is_colored().then_some(lamp.color);
        let mut out = self.hue_bow(bow, "pc hue", color, dim, Self::grab_shine, |v, color| v.pc.set_color(color), window, cx);
        let name = if self.pc.apart() { self.pc.part().name() } else { "All lights" };
        let about = match lamp.effect {
            Effect::Off => "off",
            Effect::Solid => "one color, all the time",
            Effect::Breathing => "fades in and out",
            Effect::Flash => "on and off",
            Effect::DoubleFlash => "on and off, twice",
            Effect::Cycle => "one color after another",
            Effect::Rainbow => "every color at once",
        };
        let (left, kind) = (curve.at(104.0, 62.0), Type::new(38.0, HEAVY).tight(-0.02));
        let room = super::DISC - left - 24.0;
        let title = words(name, kind.scaled((room / width(window, name, kind)).min(1.0)).line(41.8), cream);
        out.push(
            at(left, 82.0)
                .child(announced("light title", name, title))
                .child(div().mt(px(4.0)).child(announced("light now", about, words(about, Type::new(18.0, MEDIUM), page))))
                .into_any_element(),
        );

        // A low window needs its room for the list.
        let low = h < 760.0;
        let (first, row, gap, field) = if low { (160.0, 38.0, 12.0, 38.0) } else { (178.0, 48.0, 22.0, 46.0) };
        let big = Type::new(34.0, HEAVY).tight(-0.02).line(row);
        let mut y = first;
        for effect in self.pc.effects().collect::<Vec<_>>() {
            let on = lamp.effect == effect;
            let button = chosen(self.quiet(effect.name(), big, if on { page } else { cream }, on, window, cx), on);
            let button = button.absolute().left(px(curve.at(y + row / 2.0, 62.0))).top(px(y));
            out.push(button.on_click(click(cx, move |v, _, _| v.pc.edit(|l| l.effect = effect))).into_any_element());
            y += row;
        }
        y += gap;

        let kind = Type::new(25.0, MEDIUM).line(31.25);
        let seconds = f64::from((lamp.seconds * 100.0).round()) / 100.0;
        let fields: [(bool, &str, FieldKey, &'static str, String, &str); 3] = [
            (lamp.effect.is_colored(), "in ", FieldKey::ShineHex, "Color, as a hex code", hex_text(lamp.color), ""),
            (lamp.effect.moves(), "every ", FieldKey::ShineSeconds, "Seconds", seconds.to_string(), " s"),
            (lamp.effect != Effect::Off, "at ", FieldKey::ShineBrightness, "Brightness, percent", lamp.brightness.to_string(), " %"),
        ];
        for (_, before, key, label, text, after) in fields.into_iter().filter(|f| f.0) {
            let line = self.sentence_field(before, key, label, text, after, kind, window, cx);
            out.push(at(curve.at(y + 18.0, 62.0), y).child(line).into_any_element());
            y += field;
        }
        if self.state.config().is_some() {
            let link = self.quiet("Match the mouse", Type::new(18.0, BOLD), cream, false, window, cx);
            let link = link.absolute().left(px(curve.at(y + 18.0, 62.0))).top(px(y)).py(px(6.0));
            out.push(
                link.on_click(click(cx, |v, _, _| {
                    let logo = v.state.slot().lights[1];
                    v.pc.match_mouse(&logo);
                }))
                .into_any_element(),
            );
        }
        out
    }

    /// The hues along the edge of the disc, to grab anywhere, and a handle at `color`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn hue_bow(
        &mut self,
        bow: Bow,
        id: &'static str,
        color: Option<[u8; 3]>,
        dim: f32,
        grab: fn(&mut View, &MouseDownEvent, &mut Window, &mut Context<View>),
        pick: fn(&mut View, [u8; 3]),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let cream = rgb(CREAM);
        let mut out = Vec::new();
        let hues = canvas(|_, _, _| (), move |bounds, _, window, _| {
            const STEP: usize = 3;
            let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            for hue in (0..360).step_by(STEP) {
                // A little too long each, so that nothing shows in between.
                let (from, to) = (hue as f32, (hue as f32 + STEP as f32 + 0.6).min(360.0));
                let corner = |r, hue| {
                    let (x, y) = bow.at(r, hue);
                    (left + x, top + y)
                };
                let piece = [corner(bow.r, from), corner(bow.r, to), corner(bow.r - 16.0, to), corner(bow.r - 16.0, from)];
                if let Some(path) = filled(&through(piece, true), &STILL, FillRule::NonZero) {
                    // Mixed, not see-through: they overlap.
                    window.paint_path(path, mix(gpui::hsla((from + 1.5) / 360.0, 1.0, 0.5, 1.0), rgb(INK), dim));
                }
            }
        });
        out.push(hues.absolute().size_full().into_any_element());
        // Grabbing anywhere on it works, so it is covered with a few invisible squares.
        for i in 0..=30 {
            let (x, y) = bow.at(bow.r - 8.0, i as f32 * 12.0);
            let grip = at(x - 24.0, y - 24.0).size(px(48.0)).occlude();
            out.push(grip.cursor_grab().on_mouse_down(MouseButton::Left, cx.listener(grab)).into_any_element());
        }
        if let Some(color) = color {
            let (x, y) = bow.at(bow.r - 8.0, hue_of(color));
            let handle = self
                .press(id, format!("Color, {}", hex_text(color)), cream, window, cx)
                .role(Role::Slider)
                .aria_numeric_value(hue_of(color).round().into())
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(359.0)
                .absolute()
                .left(px(x - 23.0))
                .top(px(y - 23.0))
                .size(px(46.0))
                .rounded(px(23.0))
                .border_5()
                .border_color(cream)
                .bg(from_bytes(color))
                .cursor_grab()
                .on_mouse_down(MouseButton::Left, cx.listener(grab))
                .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                    let step = match e.keystroke.key.as_str() {
                        "right" | "down" => 5.0,
                        "left" | "up" => -5.0,
                        _ => return,
                    };
                    pick(v, hue_color(hue_of(color) + step));
                    cx.notify();
                }));
            out.push(handle.into_any_element());
        }
        out
    }

    fn grab_shine(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.drag = Some(Drag::Shine);
        self.drag_shine(event.position.y.into());
        cx.notify();
    }

    pub(super) fn drag_shine(&mut self, y: f32) {
        let hue = Bow::new(&Curve::new(self.size.height.into()), 0.0).hue(y);
        self.pc.set_color(hue_color(hue));
    }

    pub(super) fn on_shine_field(&mut self, key: FieldKey, event: FieldEvent, text: &str) {
        let number = text.trim().parse::<f32>().ok().filter(|n| n.is_finite());
        let done = matches!(event, FieldEvent::Left | FieldEvent::Entered);
        match key {
            FieldKey::ShineHex => {
                if let Some(color) = parse_hex(text) {
                    self.pc.edit(|l| l.color = color);
                }
            }
            FieldKey::ShineSeconds => match (event, number) {
                (FieldEvent::Stepped(by), _) => self.pc.edit(|l| l.seconds = (l.seconds + by as f32 * 0.5).clamp(1.0, 20.0)),
                // Half a number is not one that is meant.
                (_, Some(s)) if done || (1.0..=20.0).contains(&s) => self.pc.edit(|l| l.seconds = s),
                _ => {}
            },
            FieldKey::ShineBrightness => match (event, number) {
                (FieldEvent::Stepped(by), _) => {
                    self.pc.edit(|l| l.brightness = (i32::from(l.brightness) + by * 5).clamp(1, 100) as u8);
                }
                (_, Some(b)) if done || (1.0..=100.0).contains(&b) => {
                    self.pc.edit(|l| l.brightness = b.clamp(1.0, 100.0) as u8);
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// How wide the words at the bottom left can be without running into the PC.
    pub(super) fn beside_pc(&self, w: f32, h: f32, top: f32) -> f32 {
        let (x, y) = self.pc_camera(w, h).at([-205.0, -240.0, 0.0]);
        if self.page == Page::Pc && top < y + 8.0 { x - 50.0 } else { f32::MAX }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_light_floods_the_window_with_the_nearest_of_our_colors() {
        let at = |hue| gpui::Rgba::from(flood(hue_color(hue)));
        for (hue, color) in [(16.0, 0xff7f50), (265.0, 0xc4a6f8)] {
            let (a, b) = (at(hue), gpui::Rgba::from(rgb(color)));
            assert!((a.r - b.r).abs() < 0.01 && (a.g - b.g).abs() < 0.01 && (a.b - b.b).abs() < 0.01, "{a:?}");
        }
        assert_eq!(gpui::Rgba::from(flood([200, 200, 210])), rgb(GREY).into());
        // Both ends of the circle meet.
        let (a, b) = (at(0.0), at(359.9));
        assert!((a.r - b.r).abs() < 0.02 && (a.g - b.g).abs() < 0.02);
    }

    #[test]
    fn hues_are_found_where_they_are_drawn() {
        for h in [680.0, 820.0, 1400.0] {
            let bow = Bow::new(&Curve::new(h), 0.0);
            for hue in [0.0, 90.0, 215.0, 350.0] {
                assert!((bow.hue(bow.at(bow.r, hue).1) - hue).abs() < 0.1);
            }
        }
    }
}

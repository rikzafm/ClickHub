//! The drawing of the keyboard, a Keychron K4 from above, and the light under its keys.

use super::mouse::Pose;
use super::pen::{stroked, through};
use super::text::{Type, shape};
use super::theme::*;
use crate::keyboard::{Effect, FN, Look};
use gpui::{
    App, Background, Bounds, BoxShadow, Hsla, Pixels, Window, fill, linear_color_stop, linear_gradient, point, px, size,
    solid_background,
};
use std::f32::consts::TAU;
use std::sync::LazyLock;

/// The width of a key, and what is around them all. This and all below is in the drawing's measure.
const KEY: f32 = 52.0;
const RIM: f32 = 13.0;
pub const WIDE: f32 = 19.0 * KEY + 2.0 * RIM;
pub const HIGH: f32 = 6.0 * KEY + 2.0 * RIM;
/// Neither of these is known to Windows.
pub const LIGHT_KEY: u8 = 0xff;
pub const NUM_ENTER: u8 = 0x58;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tone {
    Light,
    Dark,
    Red,
}

#[derive(Clone, Copy, Debug)]
pub struct Cap {
    pub usage: u8,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    text: &'static str,
    tone: Tone,
}

impl Cap {
    pub fn row(&self) -> usize {
        (self.y / KEY).round() as usize
    }

    /// The middle, in key widths.
    fn middle(&self) -> (f32, f32) {
        ((self.x - RIM + self.w / 2.0) / KEY, (self.y - RIM) / KEY + 0.5)
    }

    pub fn has(&self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

/// Every row from the left: what is on a key, its HID usage and its width. `+` and the lower Enter
/// are two rows high. Capital tones as on the real one: the greys follow no rule.
type Row = &'static [(&'static str, u8, f32)];
const ROWS: [Row; 6] = [
    &[
        ("esc", 0x29, 1.0), ("F1", 0x3a, 1.0), ("F2", 0x3b, 1.0), ("F3", 0x3c, 1.0), ("F4", 0x3d, 1.0), ("F5", 0x3e, 1.0),
        ("F6", 0x3f, 1.0), ("F7", 0x40, 1.0), ("F8", 0x41, 1.0), ("F9", 0x42, 1.0), ("F10", 0x43, 1.0), ("F11", 0x44, 1.0),
        ("F12", 0x45, 1.0), ("del", 0x4c, 1.0), ("home", 0x4a, 1.0), ("end", 0x4d, 1.0), ("pgup", 0x4b, 1.0),
        ("pgdn", 0x4e, 1.0), ("", LIGHT_KEY, 1.0),
    ],
    &[
        ("` ~", 0x35, 1.0), ("1 !", 0x1e, 1.0), ("2 @", 0x1f, 1.0), ("3 #", 0x20, 1.0), ("4 $", 0x21, 1.0), ("5 %", 0x22, 1.0),
        ("6 ^", 0x23, 1.0), ("7 &", 0x24, 1.0), ("8 *", 0x25, 1.0), ("9 (", 0x26, 1.0), ("0 )", 0x27, 1.0), ("- _", 0x2d, 1.0),
        ("= +", 0x2e, 1.0), ("←", 0x2a, 2.0), ("num", 0x53, 1.0), ("/", 0x54, 1.0), ("*", 0x55, 1.0), ("-", 0x56, 1.0),
    ],
    &[
        ("tab", 0x2b, 1.5), ("Q", 0x14, 1.0), ("W", 0x1a, 1.0), ("E", 0x08, 1.0), ("R", 0x15, 1.0), ("T", 0x17, 1.0),
        ("Y", 0x1c, 1.0), ("U", 0x18, 1.0), ("I", 0x0c, 1.0), ("O", 0x12, 1.0), ("P", 0x13, 1.0), ("[ {", 0x2f, 1.0),
        ("] }", 0x30, 1.0), ("\\ |", 0x31, 1.5), ("7", 0x5f, 1.0), ("8", 0x60, 1.0), ("9", 0x61, 1.0), ("+", 0x57, 1.0),
    ],
    &[
        ("caps", 0x39, 1.75), ("A", 0x04, 1.0), ("S", 0x16, 1.0), ("D", 0x07, 1.0), ("F", 0x09, 1.0), ("G", 0x0a, 1.0),
        ("H", 0x0b, 1.0), ("J", 0x0d, 1.0), ("K", 0x0e, 1.0), ("L", 0x0f, 1.0), ("; :", 0x33, 1.0), ("' \"", 0x34, 1.0),
        ("↵", 0x28, 2.25), ("4", 0x5c, 1.0), ("5", 0x5d, 1.0), ("6", 0x5e, 1.0),
    ],
    &[
        ("shift", 0xe1, 2.25), ("Z", 0x1d, 1.0), ("X", 0x1b, 1.0), ("C", 0x06, 1.0), ("V", 0x19, 1.0), ("B", 0x05, 1.0),
        ("N", 0x11, 1.0), ("M", 0x10, 1.0), (", <", 0x36, 1.0), (". >", 0x37, 1.0), ("/ ?", 0x38, 1.0), ("shift", 0xe5, 1.75),
        ("↑", 0x52, 1.0), ("1", 0x59, 1.0), ("2", 0x5a, 1.0), ("3", 0x5b, 1.0), ("enter", NUM_ENTER, 1.0),
    ],
    &[
        ("control", 0xe0, 1.25), ("win", 0xe3, 1.25), ("alt", 0xe2, 1.25), ("space", 0x2c, 6.25), ("alt", 0xe6, 1.0),
        ("fn", FN, 1.0), ("control", 0xe4, 1.0), ("←", 0x50, 1.0), ("↓", 0x51, 1.0), ("→", 0x4f, 1.0), ("0", 0x62, 1.0),
        (".", 0x63, 1.0),
    ],
];

pub static CAPS: LazyLock<Vec<Cap>> = LazyLock::new(|| {
    let mut caps = Vec::new();
    for (row, keys) in ROWS.iter().enumerate() {
        let mut x = RIM;
        for (text, usage, w) in *keys {
            let tall = matches!(*usage, 0x57 | NUM_ENTER);
            let tone = match *usage {
                0x29 | LIGHT_KEY => Tone::Red,
                0x3e..=0x42 | 0x4a..=0x4e | 0x35 | 0x2a | 0x2b | 0x31 | 0x39 | 0x28 | 0xe0.. | FN | 0x4f..=0x52 => Tone::Dark,
                _ => Tone::Light,
            };
            let y = RIM + row as f32 * KEY;
            caps.push(Cap { usage: *usage, x, y, w: w * KEY, h: if tall { 2.0 * KEY } else { KEY }, text, tone });
            x += w * KEY;
        }
    }
    caps
});

pub fn cap(usage: u8) -> Option<&'static Cap> {
    CAPS.iter().find(|c| c.usage == usage)
}

/// What a key is called. Two of them have no name in Windows.
pub fn name(usage: u8) -> String {
    match usage {
        FN => "Fn".into(),
        LIGHT_KEY => "Light key".into(),
        _ => crate::keys::name(usage),
    }
}

// ---------------------------------------------------------------- the light

/// The same bit of noise every time, from 0 to 1.
fn chance(n: f32) -> f32 {
    let x = (n * 127.1).sin() * 43_758.547;
    x - x.floor()
}

fn wave(x: f32) -> f32 {
    0.5 + 0.5 * (TAU * x).cos()
}

fn bump(far: f32, wide: f32) -> f32 {
    (1.0 - far.abs() / wide).max(0.0)
}

/// Keys that are pressed for show, for effects that answer to typing.
const TYPED: [u8; 12] = [0x0b, 0x08, 0x0f, 0x0f, 0x12, 0x2c, 0x17, 0x0b, 0x08, 0x15, 0x08, 0x2c];

/// How many times a second a wave goes round at this speed. Measured on films: 0.34 at 1, 0.51 at 4,
/// 0.64 at 6 and 1.7 at 14.
fn rounds(speed: u8) -> f32 {
    0.3 * (0.124 * f32::from(speed)).exp()
}

/// Where a key is in the round of an effect that is a wave, `t` rounds after the start. With one color
/// this is how bright it is, with all colors it is which one. Every key was measured on films of the
/// real keyboard, and these waves fit what it did best.
fn phase(cap: &Cap, look: &Look, t: f32) -> Option<f32> {
    let (x, y) = cap.middle();
    let turn = if look.backwards { -1.0 } else { 1.0 };
    Some(match look.effect {
        // Outwards.
        Effect::Rings => -0.9 * (x - 9.5).hypot(y - 3.0) / 9.5 + 0.86 * t,
        Effect::Vertical => -0.9 * turn * y / 6.0 + 0.7 * t,
        Effect::Sideways => -0.9 * turn * x / 19.0 + t,
        // Against the clock.
        Effect::Spin => (y - 3.0).atan2(x - 9.5) / TAU + t,
        // Every other row goes the other way.
        Effect::Sway => -0.95 * x / 19.0 + if (cap.row() % 2 == 0) != look.backwards { t } else { -t },
        _ => return None,
    })
}

/// What the light of a key looks like `now`: its color, and how much of it. As on the real keyboard,
/// but not in step with it: it does not tell what it shows.
pub fn light(cap: &Cap, look: &Look, now: f32) -> ([u8; 3], f32) {
    let (x, y) = cap.middle();
    let t = now * rounds(look.speed);
    let n = f32::from(cap.usage);
    let presses = || {
        (0..3).map(move |back| {
            let at = (now * 2.5).floor() - back as f32;
            let key = TYPED[(at.max(0.0) as usize) % TYPED.len()];
            (key, (now * 2.5 - at) * 0.72 * rounds(look.speed))
        })
    };
    let from = |f: &dyn Fn(&Cap, f32, f32, f32) -> f32| {
        let sum: f32 = presses()
            .filter_map(|(key, age)| {
                let pressed = self::cap(key)?;
                let (px, py) = pressed.middle();
                Some(f(pressed, x - px, y - py, age))
            })
            .sum();
        sum.min(1.0)
    };
    let here = |c: &Cap, _: f32, _: f32, age: f32| if c.usage == cap.usage { (1.0 - age).max(0.0) } else { 0.0 };
    let phase = phase(cap, look, t);
    // When this key was last dark, for effects that then give it another color.
    let twinkle = 0.43 * t + chance(n);
    let column = chance(x.floor() + 3.0);
    let drop = 0.72 * t * (0.8 + 0.5 * column) + column * 7.0;
    let (strength, round) = match look.effect {
        Effect::Off => (0.0, 0.0),
        Effect::Solid | Effect::PerKey | Effect::Confetti | Effect::Cycle => (1.0, 0.0),
        Effect::Press => (from(&here), 0.0),
        Effect::PressDark => (1.0 - from(&here), 0.0),
        Effect::Twinkle => (wave(twinkle).powi(2), (twinkle + 0.5).floor()),
        Effect::Rain => (bump((drop % 1.5) * 7.0 - 1.5 - y, 1.7), (drop / 1.5).floor()),
        Effect::Breathing => (wave(0.27 * t), 0.0),
        Effect::Rings | Effect::Vertical | Effect::Sideways | Effect::Spin | Effect::Sway => {
            (if look.colorful { 1.0 } else { phase.map_or(0.0, wave) }, 0.0)
        }
        Effect::Snake => {
            let at = cap.row() as f32 * 20.0 + x;
            let head = (t * 37.0) % 125.0;
            let head = if look.backwards { 122.0 - head } else { head };
            (if (head - 5.0..head).contains(&at) { 1.0 } else { 0.0 }, 0.0)
        }
        Effect::Swell => (bump(y - 3.0 - 2.2 * (x / 3.0 - t * 4.3).sin(), 1.6), (t * 2.0).floor()),
        // Steep stripes, six keys apart.
        Effect::Diagonal => {
            let at = 3.3 * (x - y) / 19.0 - 3.0 * t;
            (wave(at).powf(1.5), (at + 0.5).floor())
        }
        Effect::PressRow => (from(&|c, _, _, age| if c.row() == cap.row() { (1.0 - age).max(0.0) } else { 0.0 }), 0.0),
        // Slanted lines that run away from the key to both sides.
        Effect::PressLines => {
            (from(&|_, dx, dy, age| bump((dx - 0.35 * dy).abs() - age * 14.0, 1.6) * (1.4 - age).clamp(0.0, 1.0)), 0.0)
        }
        Effect::PressRipple => (from(&|_, dx, dy, age| bump(dx.hypot(dy) - age * 11.0, 3.2) * (1.4 - age).clamp(0.0, 1.0)), 0.0),
    };
    let color = match (look.effect, phase) {
        (Effect::PerKey, _) => {
            let place = crate::keyboard::lights().find(|l| l.0 == cap.usage).map(|l| l.1);
            let color = place.map_or([0; 3], |p| look.key(p));
            return (color, if color == [0; 3] { 0.0 } else { 1.0 });
        }
        (Effect::Confetti, _) => hue_color(360.0 * chance(n + 17.0 * (1.1 * t + 3.0 * chance(n)).floor())),
        (Effect::Cycle, _) => hue_color(-72.0 * t),
        // It is one color for all keys, so all colors means one after another.
        (Effect::Breathing, _) if look.colorful => hue_color(360.0 * chance((0.27 * t + 0.5).floor())),
        (_, Some(phase)) if look.colorful => hue_color(360.0 * phase),
        // Every key has its own, and another one each time that it lights up.
        (_, None) if look.colorful && look.effect != Effect::Solid => hue_color(360.0 * chance(n + 29.0 * round)),
        _ => look.color,
    };
    (color, strength * (0.25 + 0.75 * f32::from(look.brightness) / f32::from(crate::keyboard::FULL)))
}

// ---------------------------------------------------------------- the drawing

pub struct Drawing<'a> {
    pub pose: Pose,
    /// The color of the page, picked up by the edge.
    pub page: Hsla,
    /// What it shines like, if this is about that.
    pub look: Option<(&'a Look, f32)>,
    /// Keys in the color of the page: the one being changed, and the one under the pointer.
    pub marked: [Option<u8>; 2],
}

fn grey(a: Hsla, b: Hsla, share: f32) -> Hsla {
    mix(a, b, share)
}

pub fn paint(window: &mut Window, d: &Drawing, cx: &mut App) {
    let (s, ox, oy) = (d.pose.scale, d.pose.x, d.pose.y);
    let ink = rgb(0x0c0807);
    let rect = |x: f32, y: f32, w: f32, h: f32| -> Bounds<Pixels> {
        Bounds::new(point(px(ox + x * s), px(oy + y * s)), size(px(w * s), px(h * s)))
    };
    let slab = |window: &mut Window, b: Bounds<Pixels>, r: f32, color: Background| {
        window.paint_quad(fill(b, color).corner_radii(px(r * s)));
    };
    let shadow = BoxShadow {
        color: rgba(0x280e04, 0.38),
        offset: point(px(0.0), px(18.0 * s)),
        blur_radius: px(32.0 * s),
        spread_radius: px(0.0),
        inset: false,
    };
    window.paint_drop_shadows(rect(0.0, 0.0, WIDE, HIGH), px(15.0 * s).into(), &[shadow]);
    slab(window, rect(-2.0, -2.0, WIDE + 4.0, HIGH + 4.0), 17.0, ink.into());
    slab(window, rect(2.0, 2.0, WIDE - 4.0, HIGH - 4.0), 13.0, rgb(0x2b2522).into());
    slab(window, rect(20.0, HIGH - 6.0, WIDE - 40.0, 2.0), 1.0, mix(d.page, rgb(0x4d423d), 0.55).into());
    slab(window, rect(RIM - 3.0, RIM - 3.0, WIDE - 2.0 * RIM + 6.0, HIGH - 2.0 * RIM + 6.0), 8.0, rgb(0x0c0908).into());

    let lit: Vec<([u8; 3], f32)> = CAPS.iter().map(|c| d.look.map_or(([0; 3], 0.0), |(look, now)| light(c, look, now))).collect();
    // The light comes out between the keys, so all of it is below all of them.
    for (cap, (color, strength)) in CAPS.iter().zip(&lit).filter(|(_, l)| l.1 > 0.01) {
        for (out, down, r, alpha) in [(6.0, 1.0, 13.0, 0.16), (3.0, 2.0, 11.0, 0.3), (0.0, 1.0, 9.0, 0.85)] {
            let b = rect(cap.x - out, cap.y - out + down, cap.w + 2.0 * out, cap.h + 2.0 * out);
            slab(window, b, r, from_bytes(*color).alpha(alpha * strength).into());
        }
    }
    for (cap, (color, strength)) in CAPS.iter().zip(&lit) {
        let marked = d.marked.contains(&Some(cap.usage));
        let top = if marked {
            d.page
        } else {
            // Darker where the light is looked at, as in a dark room.
            rgb(match (cap.tone, d.look.is_some()) {
                (Tone::Light, false) => 0x8b827d,
                (Tone::Dark, false) => 0x4e4744,
                (Tone::Light, true) => 0x5a5350,
                (Tone::Dark, true) => 0x393432,
                (Tone::Red, false) => 0xff5a26,
                (Tone::Red, true) => 0xe04a1b,
            })
        };
        let (x, y, w, h) = (cap.x, cap.y, cap.w, cap.h);
        // An outline, the sides, and the top, which is smaller and further back.
        slab(window, rect(x + 2.1, y + 1.8, w - 4.2, h - 3.9), 7.6, ink.into());
        slab(window, rect(x + 3.7, y + 3.4, w - 7.4, h - 7.1), 6.2, grey(top, rgb(0), 0.72).into());
        slab(window, rect(x + 5.4, y + 3.4, w - 10.8, h - 13.4), 6.0, top.into());
        let shine = linear_gradient(
            180.0,
            linear_color_stop(rgba(0xffffff, 0.15), 0.0),
            linear_color_stop(rgba(0xffffff, 0.0), 0.6),
        );
        slab(window, rect(x + 7.6, y + 4.4, w - 15.2, h - 16.2), 5.0, shine);

        let on = marked || cap.tone == Tone::Red;
        let color = if on {
            rgb(INK)
        } else {
            let plain = rgb(if d.look.is_some() { 0xcfc5bd } else { 0xf1e9e2 });
            // A dim light does not darken what is written on the key, which is light by itself.
            let bright = f32::from(*color.iter().max().unwrap_or(&0)) / 255.0;
            // Blue is the darkest of all colors, so it takes the most white.
            let [r, g, b] = color.map(|v| f32::from(v) / 255.0);
            let own = 0.42 + 0.4 * (0.3 * r + 0.59 * g + 0.11 * b);
            mix(mix(from_bytes(*color), rgb(0xffffff), own), plain, strength * bright)
        };
        legend(window, cap, &d.pose, color, cx);
    }
}

fn legend(window: &mut Window, cap: &Cap, pose: &Pose, color: Hsla, _: &mut App) {
    let at = |x: f32, y: f32| pose.at(x, y);
    let middle = cap.x + cap.w / 2.0;
    let mut line = |shape: &super::pen::Shape, width: f32| {
        if let Some(path) = stroked(shape, pose, width, true) {
            window.paint_path(path, solid_background(color));
        }
    };
    match cap.usage {
        0x2c => return line(&through([(middle - 24.0, cap.y + 14.0), (middle + 24.0, cap.y + 14.0)], false), 2.2),
        LIGHT_KEY => {
            let bulb = super::pen::arc((middle, cap.y + 16.0), 7.0, 0.7 * std::f32::consts::PI, 2.3 * std::f32::consts::PI);
            let (a, b) = (middle - 4.0, middle + 4.0);
            let neck = [(b, cap.y + 26.0), (a, cap.y + 26.0)];
            line(&through(bulb.chain(neck), true), 1.8);
            return line(&through([(a + 1.0, cap.y + 30.0), (b - 1.0, cap.y + 30.0)], false), 1.8);
        }
        0x2a | 0x50 | 0x4f | 0x51 | 0x52 => {
            // Arrows, a longer one for Backspace.
            let y = cap.y + 18.0;
            let (dx, dy) = match cap.usage {
                0x4f => (-1.0, 0.0),
                0x52 => (0.0, 1.0),
                0x51 => (0.0, -1.0),
                _ => (1.0, 0.0),
            };
            let long = if cap.usage == 0x2a { 9.0 } else { 0.0 };
            let tip = (middle - 4.0 * dx - long * dx, y - 4.0 * dy);
            let side = |k: f32| (tip.0 + 5.0 * dx + 5.0 * dy * k, tip.1 + 5.0 * dy + 5.0 * dx * k);
            line(&through([side(1.0), tip, side(-1.0)], false), 2.0);
            if long > 0.0 {
                line(&through([tip, (tip.0 + 2.0 * long, y)], false), 2.0);
            }
            return;
        }
        0x28 => {
            let y = cap.y + 20.0;
            line(&through([(middle + 10.0, y - 7.0), (middle + 10.0, y), (middle - 9.0, y)], false), 2.0);
            return line(&through([(middle - 4.5, y - 4.5), (middle - 9.0, y), (middle - 4.5, y + 4.5)], false), 2.0);
        }
        0xe3 => {
            for (dx, dy) in [(-7.0, 11.0), (1.0, 11.0), (-7.0, 19.0), (1.0, 19.0)] {
                let (x, y) = at(middle + dx, cap.y + dy);
                let b = Bounds::new(point(px(x), px(y)), size(px(6.0 * pose.scale), px(6.0 * pose.scale)));
                window.paint_quad(fill(b, color));
            }
            return;
        }
        _ => {}
    }
    let long = cap.text.chars().count() > 1;
    let pair = cap.text.contains(' ');
    let size = if pair { 13.0 } else if long { 12.0 } else { 15.0 };
    let base = match () {
        _ if cap.h > KEY => cap.h / 2.0 + 2.0,
        _ if cap.text.starts_with('F') && long => 28.0,
        _ if pair => 21.0,
        _ if long => 19.0,
        _ => 22.0,
    };
    let word = shape(window, cap.text, Type::new(size * pose.scale, 600.0));
    let (x, y) = at(middle, cap.y + base);
    word.paint(point(px(x - word.width() / 2.0), px(y - word.baseline())), color, window);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_keyboard_has_its_hundred_keys_and_no_gaps() {
        assert_eq!(CAPS.len(), 100);
        let usages: HashSet<u8> = CAPS.iter().map(|c| c.usage).collect();
        assert_eq!(usages.len(), 100, "no key twice");
        let area: f32 = CAPS.iter().map(|c| c.w * c.h).sum();
        assert_eq!(area, 19.0 * 6.0 * KEY * KEY);
        assert!(CAPS.iter().all(|c| c.x + c.w <= WIDE - RIM + 0.01 && c.y + c.h <= HIGH - RIM + 0.01));
        // Everything that has a light is on it.
        assert!(crate::keyboard::lights().all(|(usage, _)| cap(usage).is_some()));
        assert!(CAPS.iter().all(|c| !name(c.usage).starts_with("Key 0x")));
    }

    #[test]
    fn waves_run_as_they_were_filmed() {
        let key = |usage| cap(usage).unwrap();
        let at = |effect, usage, t| phase(key(usage), &Look { effect, ..Look::default() }, t).unwrap();
        // A crest that is on one key is on the next a moment later: from A to L, from 1 to Z, from H to A.
        for (effect, from, to) in [(Effect::Sideways, 0x04, 0x0f), (Effect::Vertical, 0x1e, 0x1d), (Effect::Rings, 0x0b, 0x04)] {
            let behind = at(effect, from, 0.0) - at(effect, to, 0.0);
            assert!(behind > 0.1 && behind < 1.0, "{effect:?} {behind}");
        }
        // Rows next to each other part, and meet again.
        assert!(at(Effect::Sway, 0x14, 0.2) > at(Effect::Sway, 0x14, 0.0) && at(Effect::Sway, 0x04, 0.2) < at(Effect::Sway, 0x04, 0.0));
        for (speed, filmed) in [(1, 0.33), (4, 0.5), (6, 0.64), (14, 1.7)] {
            assert!((rounds(speed) - filmed).abs() < 0.03, "{speed}: {}", rounds(speed));
        }
        // With all colors no key of a wave is dark, and they are not all alike.
        let look = Look { effect: Effect::Sideways, colorful: true, ..Look::default() };
        let (a, l) = (light(key(0x04), &look, 1.0), light(key(0x0f), &look, 1.0));
        assert!(a.1 == 1.0 && l.1 == 1.0 && a.0 != l.0);
    }

    #[test]
    fn effects_stay_within_what_can_be_shown() {
        for effect in Effect::ALL {
            for (speed, colorful) in [(1, false), (15, false), (1, true), (15, true)] {
                for backwards in [false, true] {
                    let look = Look { effect, speed, backwards, colorful, keys: vec![(35, [255, 0, 0])], ..Look::default() };
                    let mut lit = 0;
                    for tenth in 0..200 {
                        for cap in CAPS.iter() {
                            let strength = light(cap, &look, tenth as f32 / 10.0).1;
                            assert!((0.0..=1.0).contains(&strength), "{effect:?} {strength}");
                            lit += usize::from(strength > 0.3);
                        }
                    }
                    assert_eq!(lit == 0, effect == Effect::Off, "{effect:?} at {speed}");
                }
            }
        }
        let w = light(cap(0x1a).unwrap(), &Look { effect: Effect::PerKey, keys: vec![(35, [9, 8, 7])], ..Look::default() }, 0.0);
        assert_eq!(w, ([9, 8, 7], 1.0));
    }
}

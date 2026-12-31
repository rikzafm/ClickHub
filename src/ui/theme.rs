//! Colours, the typeface and the maths that turns the design's CSS into pixels.

use gpui::{App, Hsla, Rgba};
use std::borrow::Cow;

pub const INK: u32 = 0x17120f;
pub const CREAM: u32 = 0xfff6e9;
/// One per profile, and then over again. It floods the window.
pub const PROFILE_COLORS: [u32; 10] = [
    0xf6c945, 0xff7f50, 0x8fd3b0, 0x93b4fb, 0xf5a3c4, 0xc3dc5e, 0xc4a6f8, 0x6fd0d8, 0xefb587, 0xc6c4bd,
];
/// The room the lights page is set in, and the disc over it.
pub const DARK_ROOM: u32 = 0x0d0a09;
pub const DARK_DISC: u32 = 0x2b2320;

pub const MEDIUM: f32 = 500.0;
pub const BOLD: f32 = 700.0;
pub const HEAVY: f32 = 800.0;

pub const FONT: &str = "Gabarito";

pub fn load_fonts(cx: &App) {
    let fonts: [&'static [u8]; 3] = [
        include_bytes!("../../assets/fonts/Gabarito-Medium.ttf"),
        include_bytes!("../../assets/fonts/Gabarito-Bold.ttf"),
        include_bytes!("../../assets/fonts/Gabarito-ExtraBold.ttf"),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts.map(Cow::Borrowed).to_vec()) {
        eprintln!("could not load the bundled font: {e:#}");
    }
}

pub fn rgb(hex: u32) -> Hsla {
    gpui::rgb(hex).into()
}

pub fn profile_color(id: usize) -> Hsla {
    rgb(PROFILE_COLORS[id % PROFILE_COLORS.len()])
}

pub fn rgba(hex: u32, alpha: f32) -> Hsla {
    rgb(hex).alpha(alpha)
}

pub fn from_bytes([r, g, b]: [u8; 3]) -> Hsla {
    rgb(u32::from_be_bytes([0, r, g, b]))
}

/// `a` at `share`, the rest `b`, like CSS `color-mix(in srgb, …)`.
pub fn mix(a: Hsla, b: Hsla, share: f32) -> Hsla {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    let of = |x: f32, y: f32| x * share + y * (1.0 - share);
    Rgba { r: of(a.r, b.r), g: of(a.g, b.g), b: of(a.b, b.b), a: of(a.a, b.a) }.into()
}

/// The full-strength colour at `degrees` around the hue ring.
pub fn hue_color(degrees: f32) -> [u8; 3] {
    [5.0, 3.0, 1.0].map(|n| {
        let k = (n + degrees.rem_euclid(360.0) / 60.0) % 6.0;
        (255.0 * (1.0 - k.min(4.0 - k).clamp(0.0, 1.0))).round() as u8
    })
}

pub fn hue_of([r, g, b]: [u8; 3]) -> f32 {
    let [r, g, b] = [r, g, b].map(|v| f32::from(v) / 255.0);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    }
}

pub fn hex_text([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim().trim_start_matches('#');
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

/// The colour cycle the way the mouse plays it: evenly through all hues, from red.
pub fn cycle_color(phase: f32) -> Hsla {
    from_bytes(hue_color(360.0 * phase))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hues_and_hex_codes_survive_a_round_trip() {
        for degrees in [0.0, 47.0, 120.0, 193.0, 300.0] {
            assert!((hue_of(hue_color(degrees)) - degrees).abs() < 0.5);
        }
        assert_eq!(parse_hex("#00C8ff"), Some([0, 200, 255]));
        assert_eq!(parse_hex("00c8ff"), Some([0, 200, 255]));
        assert_eq!(hex_text([0, 200, 255]), "#00c8ff");
        for bad in ["", "#00c8f", "#00c8fg", "#+0c8ff"] {
            assert_eq!(parse_hex(bad), None);
        }
    }
}

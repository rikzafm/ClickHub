//! What appears on the screen for a moment when the mouse changes its speed, or the mouse or the
//! keyboard its profile: the speed page in small. Clicks go through it, and it never takes the
//! keyboard from the app in front.
//!
//! The tray shows it, so it is drawn here by hand and not with the window's graphics.

use crate::desktop::{animations_enabled, wide};
use crate::ui::theme::{CREAM, INK, PROFILE_COLORS};
use image::RgbaImage;
use std::ptr::{null, null_mut};
use std::sync::Once;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, AddFontMemResourceEx, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush,
    GetMonitorInfoW, GetTextExtentPoint32W, GetTextMetricsW, HBITMAP, HDC, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, SelectObject,
    SetBkMode, SetTextCharacterExtra, SetTextColor, TEXTMETRICW, TRANSPARENT, TextOutW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
    SW_SHOWNOACTIVATE, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const CLASS: &str = "ClickHubNotice";

/// How long it stays after the last press, without coming and going.
const STAY: Duration = Duration::from_millis(1300);
const COME: Duration = Duration::from_millis(130);
const GO: Duration = Duration::from_millis(220);
const SLIDE: Duration = Duration::from_millis(220);
const FRAME: Duration = Duration::from_millis(12);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Speed {
    pub dpi: u16,
    /// All speeds of the profile, in the order the buttons step through them.
    pub speeds: Vec<u16>,
    /// The number of the profile, from 0.
    pub profile: usize,
}

/// The two devices with profiles. Each has a place of its own on the screen, as an app can change both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    Mouse,
    Keyboard,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Speed(Speed),
    Profile { on: On, id: usize, name: String },
}

impl Notice {
    /// Where the grip is, counted in speeds.
    fn at(&self) -> Option<f32> {
        let Self::Speed(speed) = self else { return None };
        speed.speeds.iter().position(|s| *s == speed.dpi).map(|i| i as f32)
    }

    fn color(&self) -> u32 {
        let (Self::Speed(Speed { profile, .. }) | Self::Profile { id: profile, .. }) = self;
        PROFILE_COLORS[profile % PROFILE_COLORS.len()]
    }

    /// Whether the grip can slide from there to here.
    fn goes_on(&self, before: &Notice) -> bool {
        matches!((self, before), (Self::Speed(a), Self::Speed(b)) if (&a.speeds, a.profile) == (&b.speeds, b.profile))
    }
}

// ---------------------------------------------------------------- the picture

const HEIGHT: f32 = 52.0;
const OUTLINE: f32 = 3.5;
/// The first dot, and from one to the next.
const FIRST: f32 = 29.0;
const STEP: f32 = 21.0;
const DOT: f32 = 5.0;
const GRIP: f32 = 9.0;
/// The line around the cream of the grip.
const EDGE: f32 = 2.75;
/// The disc with the number of a profile.
const BADGE: f32 = 13.0;
/// Sizes of type: the speed, the name of a profile, its number and the word after them.
const NUMBER: f32 = 29.0;
const NAME: f32 = 23.0;
const COUNT: f32 = 16.0;
const UNIT: f32 = 14.0;
/// Names longer than this are cut.
const WIDEST: f32 = 220.0;

const HEAVY: &str = "Gabarito ExtraBold";
const MEDIUM: &str = "Gabarito Medium";

/// How much of each pixel text covers, without room around it.
struct Text {
    width: usize,
    height: usize,
    /// From its top down to the line that the letters stand on.
    base: usize,
    cover: Vec<u8>,
}

/// A notice, ready to be drawn with its grip anywhere.
struct Picture {
    notice: Notice,
    scale: f32,
    width: usize,
    height: usize,
    /// Each with where its left and top are.
    dark: Vec<(Text, usize, usize)>,
    /// The number of a profile, in its disc.
    count: Option<(Text, usize, usize)>,
}

impl Picture {
    fn new(notice: Notice, scale: f32) -> Self {
        let middle = (HEIGHT * scale).round() / 2.0;
        let heavy = |words: &str, size: f32| text(words, HEAVY, size * scale, -0.02);
        let (dots, size, main, widest, word) = match &notice {
            Notice::Speed(speed) => {
                let number = |dpi: u16| heavy(&dpi.to_string(), NUMBER);
                let main = number(speed.dpi);
                // As wide as for the longest, so that it keeps its size while stepping through them.
                let widest = speed.speeds.iter().map(|s| number(*s).width).chain([main.width]).max().unwrap_or(0);
                (speed.speeds.len().max(1), NUMBER, main, widest, "DPI")
            }
            Notice::Profile { on, name, .. } => {
                let main = shortened(name, |n| heavy(n, NAME), WIDEST * scale);
                let widest = main.width;
                (1, NAME, main, widest, if *on == On::Mouse { "Mouse" } else { "Keyboard" })
            }
        };
        let left = (FIRST + STEP * (dots - 1) as f32 + if dots > 1 { GRIP } else { BADGE } + 10.0) * scale;
        let unit = text(word, MEDIUM, UNIT * scale, 0.0);
        let unit_left = left + widest as f32 + 6.0 * scale;
        let width = (unit_left + unit.width as f32 + 21.0 * scale).ceil() as usize;
        // Capitals and digits are in the middle; tails of letters hang below that.
        let line = middle + heavy("H", size).height as f32 / 2.0;
        let top = |t: &Text| (line - t.base as f32).round().max(0.0) as usize;
        let count = match &notice {
            Notice::Speed(_) => None,
            Notice::Profile { id, .. } => {
                let count = heavy(&(id + 1).to_string(), COUNT);
                let (x, y) = (FIRST * scale - count.width as f32 / 2.0, middle - count.height as f32 / 2.0);
                Some((count, x.round() as usize, y.round() as usize))
            }
        };
        let (main_top, unit_top) = (top(&main), top(&unit));
        let dark = vec![(main, left.round() as usize, main_top), (unit, unit_left.round() as usize, unit_top)];
        Self { notice, scale, width, height: (HEIGHT * scale).round() as usize, dark, count }
    }

    /// Red, green, blue and alpha, with the colors already multiplied by alpha. `grip` is where the
    /// cream dot is, counted in speeds.
    fn draw(&self, grip: Option<f32>) -> RgbaImage {
        let s = self.scale;
        let (w, h) = (self.width as f32, self.height as f32);
        let (ink, cream, back) = (channels(INK), channels(CREAM), channels(self.notice.color()));
        let middle = h / 2.0;
        let at = |i: f32| (FIRST + STEP * i) * s;
        // A profile has the rings too, but only one thing on them.
        let (rings, dots) = match &self.notice {
            Notice::Speed(speed) => (speed.speeds.len(), speed.speeds.len()),
            Notice::Profile { .. } => (3, 0),
        };
        RgbaImage::from_fn(self.width as u32, self.height as u32, |px, py| {
            let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
            // How far inside the edge of a circle, in pixels, as what it covers of this one.
            let disc = |cx: f32, r: f32| (r - (x - cx).hypot(y - middle) + 0.5).clamp(0.0, 1.0);
            let from_edge = middle - (x - x.clamp(middle, w - middle)).hypot(y - middle);
            let mut color = back;
            for i in 0..rings {
                color = over(color, [255.0; 3], 0.2 * disc(0.0, at(i as f32)));
            }
            color = over(color, ink, 1.0 - (from_edge - OUTLINE * s + 0.5).clamp(0.0, 1.0));
            for i in 0..dots {
                color = over(color, ink, disc(at(i as f32), DOT * s));
            }
            if let Some(grip) = grip {
                color = over(color, ink, disc(at(grip), GRIP * s));
                color = over(color, cream, disc(at(grip), (GRIP - EDGE) * s));
            }
            if let Some(count) = &self.count {
                color = over(color, ink, disc(at(0.0), BADGE * s));
                color = over(color, cream, covered(count, px, py));
            }
            for text in &self.dark {
                color = over(color, ink, covered(text, px, py));
            }
            let alpha = (from_edge + 0.5).clamp(0.0, 1.0);
            let [r, g, b] = color.map(|c| (c * alpha).round() as u8);
            image::Rgba([r, g, b, (alpha * 255.0).round() as u8])
        })
    }
}

/// How it looks when it has settled, `scale` times the usual size.
pub fn picture(notice: &Notice, scale: f32) -> RgbaImage {
    Picture::new(notice.clone(), scale).draw(notice.at())
}

/// How much of a pixel this text covers.
fn covered((text, left, top): &(Text, usize, usize), x: u32, y: u32) -> f32 {
    let (Some(x), Some(y)) = ((x as usize).checked_sub(*left), (y as usize).checked_sub(*top)) else { return 0.0 };
    if x < text.width && y < text.height { f32::from(text.cover[y * text.width + x]) / 255.0 } else { 0.0 }
}

/// As much of `name` as there is room for.
fn shortened(name: &str, set: impl Fn(&str) -> Text, room: f32) -> Text {
    let whole = set(name);
    if whole.width as f32 <= room {
        return whole;
    }
    let letters: Vec<char> = name.chars().collect();
    let cut = |n: usize| set(&format!("{}…", letters[..n].iter().collect::<String>().trim_end()));
    (1..letters.len()).rev().map(cut).find(|t| t.width as f32 <= room).unwrap_or(whole)
}

fn channels(hex: u32) -> [f32; 3] {
    let [_, r, g, b] = hex.to_be_bytes();
    [r, g, b].map(f32::from)
}

fn over(below: [f32; 3], above: [f32; 3], share: f32) -> [f32; 3] {
    std::array::from_fn(|i| below[i] + (above[i] - below[i]) * share)
}

/// A bitmap to draw into, blue first and from top to bottom.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
    length: usize,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Option<Self> {
        // SAFETY: the header is complete, and `bits` belongs to the bitmap for as long as that lives.
        unsafe {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            SelectObject(dc, bitmap);
            Some(Self { dc, bitmap, bits: bits.cast(), length: width * height * 4 })
        }
    }

    fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: that is how long the bitmap is, and nothing is drawing after the flush.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.length)
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: both are ours. The bitmap can go once nothing has it selected.
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}

/// `size` is the font's, in pixels, and `spacing` goes between letters, in parts of that.
fn text(text: &str, face: &str, size: f32, spacing: f32) -> Text {
    static FONTS: Once = Once::new();
    FONTS.call_once(|| {
        let fonts: [&[u8]; 2] =
            [include_bytes!("../assets/fonts/Gabarito-ExtraBold.ttf"), include_bytes!("../assets/fonts/Gabarito-Medium.ttf")];
        for font in fonts {
            let count = 0u32;
            // SAFETY: Windows copies the font. It is only for this process, and goes with it.
            unsafe { AddFontMemResourceEx(font.as_ptr().cast(), font.len() as u32, null(), &count) };
        }
    });
    // Drawn bigger and then shrunk, which is smoother than what Windows does by itself.
    const FINER: usize = 4;
    let none = Text { width: 0, height: 0, base: 0, cover: vec![] };
    let size = size * FINER as f32;
    let letters: Vec<u16> = text.encode_utf16().collect();
    let Some(ruler) = Canvas::new(1, 1) else { return none };
    // SAFETY: the texts are passed with their length, and the font is deleted once nothing uses it.
    let (mut canvas, wide_, high, line) = unsafe {
        let font = CreateFontW(
            -(size.round() as i32), 0, 0, 0, 0, 0, 0, 0, DEFAULT_CHARSET.into(), 0, 0, ANTIALIASED_QUALITY.into(), 0, wide(face).as_ptr(),
        );
        let extra = (size * spacing).round() as i32;
        let before = SelectObject(ruler.dc, font);
        SetTextCharacterExtra(ruler.dc, extra);
        let mut room = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(ruler.dc, letters.as_ptr(), letters.len() as i32, &mut room);
        let mut metrics: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(ruler.dc, &mut metrics);
        SelectObject(ruler.dc, before);
        // Spacing below zero cuts the last letter's end off without some room.
        let (w, h) = (room.cx.max(1) as usize + size as usize / 4, room.cy.max(1) as usize);
        let Some(canvas) = Canvas::new(w, h) else {
            DeleteObject(font);
            return none;
        };
        let before = SelectObject(canvas.dc, font);
        SetTextCharacterExtra(canvas.dc, extra);
        SetBkMode(canvas.dc, TRANSPARENT as i32);
        SetTextColor(canvas.dc, 0xffffff);
        TextOutW(canvas.dc, 0, 0, letters.as_ptr(), letters.len() as i32);
        SelectObject(canvas.dc, before);
        DeleteObject(font);
        (canvas, w, h, metrics.tmAscent.max(0) as usize)
    };
    let pixels = canvas.pixels();
    let ink = |x: usize, y: usize| pixels[(y * wide_ + x) * 4 + 1];
    let filled = |x: usize, y: usize| ink(x, y) > 0;
    let (Some(left), Some(top)) = (
        (0..wide_).find(|x| (0..high).any(|y| filled(*x, y))),
        (0..high).find(|y| (0..wide_).any(|x| filled(x, *y))),
    ) else {
        return none;
    };
    let right = (0..wide_).rev().find(|x| (0..high).any(|y| filled(*x, y))).unwrap_or(left) + 1;
    let bottom = (0..high).rev().find(|y| (0..wide_).any(|x| filled(x, *y))).unwrap_or(top) + 1;
    let (width, height) = ((right - left).div_ceil(FINER), (bottom - top).div_ceil(FINER));
    let cover = (0..width * height)
        .map(|i| {
            let (x, y) = (left + i % width * FINER, top + i / width * FINER);
            let parts = (y..(y + FINER).min(bottom)).flat_map(|y| (x..(x + FINER).min(right)).map(move |x| (x, y)));
            (parts.map(|(x, y)| u32::from(ink(x, y))).sum::<u32>() / (FINER * FINER) as u32) as u8
        })
        .collect();
    Text { width, height, base: line.saturating_sub(top) / FINER, cover }
}

// ---------------------------------------------------------------- on the screen

/// Show every notice that is sent, until nobody can send any more.
pub fn start(on: On) -> Sender<Notice> {
    let (tell, news) = channel();
    std::thread::spawn(move || {
        while let Ok(notice) = news.recv() {
            show(notice, on, &news);
        }
    });
    tell
}

/// Where a notice goes: over the bottom of the screen that the pointer is on.
struct Place {
    middle: i32,
    bottom: i32,
    scale: f32,
}

impl Place {
    fn find(on: On) -> Self {
        let (mut x, mut y) = (96, 96);
        // SAFETY: each of these fills in what it is given.
        let area = unsafe {
            let mut pointer = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pointer);
            let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(monitor, &mut info);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            info.rcWork
        };
        let scale = x as f32 / 96.0;
        // High enough to leave Windows' own volume notice in sight, and the keyboard's over the mouse's.
        let up = 84.0 + if on == On::Keyboard { HEIGHT + 10.0 } else { 0.0 };
        Self { middle: (area.left + area.right) / 2, bottom: area.bottom - (up * scale) as i32, scale }
    }
}

/// From 0 to 1, fast at first.
fn eased(since: Instant, lasts: Duration, moves: bool) -> f32 {
    if !moves {
        return 1.0;
    }
    let left = 1.0 - (since.elapsed().as_secs_f32() / lasts.as_secs_f32()).min(1.0);
    1.0 - left * left * left
}

fn show(notice: Notice, on: On, news: &Receiver<Notice>) {
    let place = Place::find(on);
    let moves = animations_enabled();
    let Some(window) = Window::new() else { return };
    let mut to = notice.at();
    let mut from = to;
    let mut picture = Picture::new(notice, place.scale);
    let came = Instant::now();
    let mut changed = came;
    let mut drawn: Option<(Option<f32>, Canvas)> = None;
    let mut last = None;
    loop {
        let grip = to.map(|to| {
            let from = from.unwrap_or(to);
            from + (to - from) * eased(changed, SLIDE, moves)
        });
        if drawn.as_ref().is_none_or(|(g, _)| *g != grip) {
            let Some(mut canvas) = Canvas::new(picture.width, picture.height) else { return };
            canvas.pixels().copy_from_slice(&picture.draw(grip));
            // Windows wants blue first.
            canvas.pixels().as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
            drawn = Some((grip, canvas));
            last = None;
        }
        let gone = changed.elapsed().saturating_sub(STAY).as_secs_f32() / GO.as_secs_f32();
        if gone >= 1.0 || gone > 0.0 && !moves {
            return;
        }
        let come = eased(came, COME, moves);
        let look = (((come * (1.0 - gone)) * 255.0) as u8, ((1.0 - come) * 14.0 * place.scale) as i32);
        if last != Some(look) {
            let (_, canvas) = drawn.as_ref().expect("drawn above");
            let (w, h) = (picture.width as i32, picture.height as i32);
            window.put(canvas, (place.middle - w / 2, place.bottom - h + look.1), (w, h), look.0);
            last = Some(look);
        }
        window.listen();
        // Once it stands still there is nothing to draw, but Windows wants an answer now and then.
        let still = changed.elapsed() > SLIDE && changed.elapsed() + 2 * FRAME < STAY;
        match news.recv_timeout(if still { 2 * FRAME } else { FRAME }) {
            Ok(mut notice) => {
                // Only the newest matters.
                while let Ok(newer) = news.try_recv() {
                    notice = newer;
                }
                (from, to) = (grip.filter(|_| notice.goes_on(&picture.notice)), notice.at());
                picture = Picture::new(notice, place.scale);
                changed = Instant::now();
                drawn = None;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

struct Window(HWND);

impl Window {
    fn new() -> Option<Self> {
        // SAFETY: the names are terminated and outlive their calls. Registering twice only fails.
        unsafe {
            let module = GetModuleHandleW(null());
            let class = wide(CLASS);
            let info =
                WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: module, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&info);
            let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let window = CreateWindowExW(style, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), module, null());
            (!window.is_null()).then_some(Self(window))
        }
    }

    fn put(&self, canvas: &Canvas, (x, y): (i32, i32), (w, h): (i32, i32), alpha: u8) {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let (to, size, from) = (POINT { x, y }, SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
        // SAFETY: the canvas is that big, and all of these outlive the calls.
        unsafe {
            UpdateLayeredWindow(self.0, null_mut(), &to, &size, canvas.dc, &from, 0, &blend, ULW_ALPHA);
            ShowWindow(self.0, SW_SHOWNOACTIVATE);
        }
    }

    fn listen(&self) {
        // SAFETY: the window belongs to this thread.
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread.
        unsafe { DestroyWindow(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speed(dpi: u16) -> Notice {
        Notice::Speed(Speed { dpi, speeds: vec![800, 3200, 12800], profile: 1 })
    }

    #[test]
    fn it_keeps_its_size_and_marks_the_speed() {
        let [slow, fast] = [800, 12800].map(|d| picture(&speed(d), 1.0));
        assert_eq!(slow.dimensions(), fast.dimensions());
        let middle = slow.height() / 2;
        let at = |image: &RgbaImage, i: f32| image.get_pixel((FIRST + STEP * i) as u32, middle).0;
        let (ink, cream) = ([0x17, 0x12, 0x0f, 255], [0xff, 0xf6, 0xe9, 255]);
        assert_eq!([at(&slow, 0.0), at(&slow, 1.0), at(&slow, 2.0)], [cream, ink, ink]);
        assert_eq!([at(&fast, 0.0), at(&fast, 1.0), at(&fast, 2.0)], [ink, ink, cream]);
        // See-through around it.
        assert_eq!(slow.get_pixel(0, 0).0, [0; 4]);
    }

    #[test]
    fn it_uses_the_apps_own_font() {
        // Windows would quietly take another one for a name it does not know.
        let own = text("3200", "Gabarito ExtraBold", 40.0, 0.0);
        let other = text("3200", "No Such Font", 40.0, 0.0);
        assert!(own.width > 40 && own.height > 20);
        assert_ne!((own.width, own.cover), (other.width, other.cover));
    }

    #[test]
    fn a_speed_that_is_none_of_the_profiles_is_only_a_number() {
        let odd = picture(&speed(1000), 1.0);
        assert!(!odd.pixels().any(|p| p.0 == [0xff, 0xf6, 0xe9, 255]));
    }

    #[test]
    fn long_names_are_cut_and_tails_hang_down() {
        let profile = |name: &str| Notice::Profile { on: On::Mouse, id: 11, name: name.into() };
        let long = picture(&profile("A name that goes on and on and on and on"), 1.0);
        assert!((WIDEST as u32..WIDEST as u32 + 140).contains(&long.width()), "{}", long.width());
        assert!(picture(&profile("Me"), 1.0).width() < 160);
        let set = |t: &str| text(t, HEAVY, 40.0, 0.0);
        let (flat, tail) = (set("H"), set("Hg"));
        assert!(flat.base.abs_diff(flat.height) <= 1 && tail.height > tail.base + 3);
    }
}

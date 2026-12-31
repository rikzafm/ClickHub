//! The lights of a Keychron K4 with its original firmware, set over its USB cable and kept in its
//! memory. Learned from the protocol Keychron gave out (linked in OpenRGB's issue 1790) and by
//! filming the real keyboard.
//!
//! The protocol also has a key map, macros and a lock for the Windows key. This keyboard stores
//! them and does nothing with them, not even after it was switched off and on, so ClickHub only
//! reads those.

use crate::desktop::Held;
use crate::keys;
use anyhow::{Context, Result, anyhow, bail, ensure};
use hidapi::{HidApi, HidDevice};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const PAGE: usize = 64;
pub type Page = [u8; PAGE];

/// Held by whoever is talking to the keyboard: its conversations cannot be mixed.
const LOCK: &str = "ClickHubKeyboard";
const HEADER: u8 = 4;
const END: u8 = 2;
const CUSTOMIZE: u8 = 0x18;
const SHOW: u8 = 0xf0;
const TRIES: usize = 4;

/// The parts of the keyboard's memory. Each is read and written as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Info,
    Keys,
    Lights,
    Macros,
    Game,
}

impl Area {
    pub const ALL: [Area; 5] = [Area::Info, Area::Keys, Area::Lights, Area::Macros, Area::Game];

    pub fn pages(self) -> usize {
        match self {
            Area::Info => 2,
            Area::Keys => 9,
            Area::Lights => 18,
            Area::Macros => 48,
            Area::Game => 1,
        }
    }

    pub fn size(self) -> usize {
        self.pages() * PAGE
    }

    fn read_code(self) -> u8 {
        match self {
            Area::Info => 0x05,
            Area::Keys => 0x10,
            Area::Lights => 0x12,
            Area::Macros => 0x14,
            Area::Game => 0x16,
        }
    }

    fn write_code(self) -> Option<u8> {
        (self != Area::Info).then(|| self.read_code() + 1)
    }
}

/// Pages to and from the keyboard. Abstracted so tests can use a fake one.
pub trait Wire {
    fn send(&mut self, page: &Page) -> Result<()>;
    fn get(&mut self) -> Result<Page>;
    fn pause(&mut self, time: Duration);

    /// Keep other ClickHub processes from talking to the keyboard while the result lives.
    fn hold(&self) -> Result<Option<Held>> {
        Ok(None)
    }
}

pub struct Usb(HidDevice);

impl Usb {
    pub fn open() -> Result<Self> {
        let api = HidApi::new()?;
        // Keychron borrowed Apple's number, and many of its keyboards share this one. They do
        // not all keep their memory the same way, so the name counts too.
        let found = api
            .device_list()
            .find(|d| {
                (d.vendor_id(), d.product_id(), d.interface_number()) == (0x05ac, 0x024f, 0)
                    && (d.usage_page(), d.usage()) == (1, 6)
                    && d.product_string() == Some("Keychron K4")
            })
            .context("Keychron K4 not found. Is its cable plugged in?")?;
        Ok(Self(found.open_device(&api).context("The keyboard did not answer.")?))
    }
}

impl Wire for Usb {
    fn send(&mut self, page: &Page) -> Result<()> {
        let mut report = [0; PAGE + 1];
        report[1..].copy_from_slice(page);
        self.0.send_feature_report(&report).context("The keyboard did not answer.")
    }

    fn get(&mut self) -> Result<Page> {
        let mut report = [0; PAGE + 1];
        let n = self.0.get_feature_report(&mut report).context("The keyboard did not answer.")?;
        ensure!(n == report.len(), "The keyboard gave a short answer.");
        Ok(report[1..].try_into()?)
    }

    fn pause(&mut self, time: Duration) {
        std::thread::sleep(time);
    }

    fn hold(&self) -> Result<Option<Held>> {
        Ok(Some(Held::wait(LOCK, 15_000).ok_or_else(|| anyhow!("The keyboard is busy. Try again."))?))
    }
}

/// Between any two pages. The protocol asks for 10 ms; at 5 the keyboard was seen to skip some.
const GAP: Duration = Duration::from_millis(20);
/// The keyboard clears its memory first, before it can take the new.
const ERASE: Duration = Duration::from_millis(50);

pub struct Keyboard {
    wire: Box<dyn Wire + Send>,
}

impl Keyboard {
    pub fn new(wire: Box<dyn Wire + Send>) -> Self {
        Self { wire }
    }

    fn send(&mut self, page: &Page) -> Result<()> {
        let sent = self.wire.send(page);
        self.wire.pause(GAP);
        sent
    }

    fn get(&mut self) -> Result<Page> {
        let got = self.wire.get();
        self.wire.pause(GAP);
        got
    }

    fn command(&mut self, code: u8, pages: usize) -> Result<()> {
        let mut page = [0; PAGE];
        (page[0], page[1], page[8]) = (HEADER, code, pages as u8);
        self.send(&page)
    }

    /// Hand the keyboard back to its user. It answers with the sum of all that went over.
    fn end(&mut self) -> Result<u16> {
        self.command(END, 0)?;
        let answer = self.get()?;
        ensure!(answer[..2] == [HEADER, END], "The keyboard lost its place.");
        Ok(u16::from_le_bytes([answer[4], answer[5]]))
    }

    pub fn read(&mut self, area: Area) -> Result<Vec<u8>> {
        let _held = self.wire.hold()?;
        self.read_held(area)
    }

    /// Shine like this from now on, also after the keyboard was switched off.
    pub fn show(&mut self, look: &Look) -> Result<()> {
        let _held = self.wire.hold()?;
        let mut data = self.read_held(Area::Lights)?;
        check(&data)?;
        look.put(&mut data);
        self.write_held(Area::Lights, &data)?;
        if look.effect == Effect::PerKey {
            self.order(CUSTOMIZE)?;
        }
        self.order(SHOW)
    }

    /// What it was last told to show. It does not tell what was picked on its own keys since.
    pub fn look(&mut self) -> Result<Look> {
        let data = self.read(Area::Lights)?;
        check(&data)?;
        Ok(Look::of(&data))
    }

    /// A command that is only answered.
    fn order(&mut self, code: u8) -> Result<()> {
        self.command(code, 0)?;
        let answer = self.get()?;
        ensure!(answer[..2] == [HEADER, code], "The keyboard did not follow.");
        Ok(())
    }

    fn read_held(&mut self, area: Area) -> Result<Vec<u8>> {
        let mut last = anyhow!("The keyboard did not answer.");
        for _ in 0..TRIES {
            let data = self.read_pages(area);
            // Always, or it stays deaf to its own keys.
            let sum = self.end();
            match (data, sum) {
                (Ok(data), Ok(sum)) if sum == sum_of(&data) => return Ok(data),
                (Ok(_), Ok(_)) => last = anyhow!("The keyboard's memory did not come over in one piece."),
                (Err(e), _) | (_, Err(e)) => last = e,
            }
            self.wire.pause(ERASE);
        }
        Err(last)
    }

    fn read_pages(&mut self, area: Area) -> Result<Vec<u8>> {
        self.command(area.read_code(), area.pages())?;
        let mut data = Vec::with_capacity(area.size());
        while data.len() < area.size() {
            let page = self.get()?;
            // It says that it understood, but is often past that when asked.
            if data.is_empty() && is_answer(&page, area.read_code(), area.pages()) {
                continue;
            }
            data.extend(page);
        }
        Ok(data)
    }

    /// Replace an area with one that was read before.
    pub fn restore(&mut self, area: Area, data: &[u8]) -> Result<()> {
        if area == Area::Lights {
            check(data)?;
        }
        let _held = self.wire.hold()?;
        self.write_held(area, data)?;
        if area == Area::Lights { self.order(SHOW) } else { Ok(()) }
    }

    /// Replace an area, and read it back to be sure.
    fn write_held(&mut self, area: Area, data: &[u8]) -> Result<()> {
        let code = area.write_code().context("This part cannot be changed.")?;
        ensure!(data.len() == area.size(), "wrong size for {area:?}");
        let sent = self.write_pages(area, code, data);
        let sum = self.end();
        sent?;
        let sum = sum?;
        ensure!(sum == sum_of(data), "The keyboard got something else than was sent.");
        self.wire.pause(ERASE);
        if self.read_held(area)? != data {
            bail!("The keyboard did not keep what was sent.");
        }
        Ok(())
    }

    fn write_pages(&mut self, area: Area, code: u8, data: &[u8]) -> Result<()> {
        self.command(code, area.pages())?;
        let answer = self.get()?;
        ensure!(is_answer(&answer, code, area.pages()), "The keyboard did not agree to a change.");
        self.wire.pause(ERASE);
        for page in data.as_chunks().0 {
            self.send(page)?;
        }
        Ok(())
    }
}

fn is_answer(page: &Page, code: u8, pages: usize) -> bool {
    page[..2] == [HEADER, code] && page[8] == pages as u8 && page[16..].iter().all(|b| *b == 0)
}

fn sum_of(data: &[u8]) -> u16 {
    data.iter().fold(0, |sum, b| sum.wrapping_add(u16::from(*b)))
}

// ---------------------------------------------------------------- what is in the light memory

/// The light memory starts with a page for each of these effects. ClickHub never touches them:
/// a program that wrote over them made another K4 stop working.
const STORED: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 0x80];
const MARK: [u8; 2] = [0xaa, 0x55];
/// Then come the colors of the keys, four bytes each.
const COLORS: usize = 8 * PAGE;
pub const PLACES: usize = 144;
/// The last page is what the keyboard shows.
const SHOWN: usize = 17 * PAGE;

/// Other keyboards with this number, and other firmware, may keep their lights differently.
fn check(lights: &[u8]) -> Result<()> {
    let page = |i: usize| lights.get(i * PAGE..(i + 1) * PAGE).unwrap_or(&[]);
    let fits = |i: usize, id: u8| page(i).first() == Some(&id) && page(i).ends_with(&MARK);
    let known = STORED.iter().enumerate().all(|(i, id)| fits(i, *id)) && page(17).ends_with(&MARK);
    ensure!(
        lights.len() == Area::Lights.size() && known,
        "This keyboard keeps its lights in a way that ClickHub does not know, so nothing was changed."
    );
    Ok(())
}

/// What the keyboard can show by itself, in its own order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Off,
    #[default]
    Solid,
    /// Keys light up when they are pressed.
    Press,
    /// Keys go dark when they are pressed.
    PressDark,
    Twinkle,
    Rain,
    /// Every key in a color of its own that changes.
    Confetti,
    Breathing,
    /// All keys through all colors.
    Cycle,
    Rings,
    Vertical,
    Sideways,
    Spin,
    PressRow,
    PressLines,
    PressRipple,
    Snake,
    Swell,
    Diagonal,
    Sway,
    /// Each key in the color chosen for it.
    PerKey,
}

impl Effect {
    pub const ALL: [Effect; 21] = [
        Self::Off, Self::Solid, Self::Press, Self::PressDark, Self::Twinkle, Self::Rain, Self::Confetti,
        Self::Breathing, Self::Cycle, Self::Rings, Self::Vertical, Self::Sideways, Self::Spin, Self::PressRow,
        Self::PressLines, Self::PressRipple, Self::Snake, Self::Swell, Self::Diagonal, Self::Sway, Self::PerKey,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Solid => "Solid",
            Self::Press => "Light up",
            Self::PressDark => "Go dark",
            Self::Twinkle => "Twinkle",
            Self::Rain => "Rain",
            Self::Confetti => "Confetti",
            Self::Breathing => "Breathing",
            Self::Cycle => "Cycle",
            Self::Rings => "Rings",
            Self::Vertical => "Up and down",
            Self::Sideways => "Sideways",
            Self::Spin => "Spin",
            Self::PressRow => "Row",
            Self::PressLines => "Lines",
            Self::PressRipple => "Ripple",
            Self::Snake => "Snake",
            Self::Swell => "Swell",
            Self::Diagonal => "Diagonal",
            Self::Sway => "Back and forth",
            Self::PerKey => "Key by key",
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::Off | Self::PerKey => 0x80,
            other => Self::ALL.iter().position(|e| *e == other).unwrap_or(1) as u8,
        }
    }

    /// Whether it can show one color of one's choice.
    pub fn is_colored(self) -> bool {
        !matches!(self, Self::Off | Self::Confetti | Self::Cycle | Self::PerKey)
    }

    pub fn moves(self) -> bool {
        !matches!(self, Self::Off | Self::Solid | Self::PerKey)
    }

    /// Whether it can also run the other way.
    pub fn turns(self) -> bool {
        matches!(self, Self::Vertical | Self::Sideways | Self::Snake | Self::Sway)
    }
}

/// The colors that lights look good in, in the order the keyboard goes through them. Any other can be
/// chosen too.
pub const COLORS_TO_PICK: [[u8; 3]; 10] = [
    [0xff, 0x2a, 0x1f], [0xff, 0x8a, 0x00], [0xff, 0xe1, 0x00], [0x39, 0xff, 0x14], [0x00, 0xe5, 0xa8], [0x00, 0xc8, 0xff],
    [0x2f, 0x5b, 0xff], [0xa0, 0x2b, 0xff], [0xff, 0x2a, 0xd0], [0xff, 0xff, 0xff],
];

/// How bright and how fast at most. The protocol's document says that a high speed is slow, but a
/// wave was filmed to take 3 seconds at 1, 2.1 at 4 and 0.6 at 14.
pub const FULL: u8 = 15;

/// How the keyboard shines.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub effect: Effect,
    pub color: [u8; 3],
    /// All colors instead of the one.
    pub colorful: bool,
    pub brightness: u8,
    pub speed: u8,
    pub backwards: bool,
    /// For [`Effect::PerKey`]: the color of each place that has a light.
    pub keys: Vec<(u8, [u8; 3])>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            effect: Effect::default(),
            color: [0xff; 3],
            // As the keyboard does by itself.
            colorful: true,
            brightness: FULL,
            speed: 8,
            backwards: false,
            keys: vec![],
        }
    }
}

impl Look {
    /// Files can be edited by hand.
    pub fn sound(mut self) -> Self {
        (self.brightness, self.speed) = (self.brightness.clamp(1, FULL), self.speed.clamp(1, FULL));
        self.keys.retain(|k| usize::from(k.0) < PLACES);
        self
    }

    /// The one color of all keys, if they have just one.
    pub fn one_color(&self) -> Option<[u8; 3]> {
        // A light that stays has no use for all colors.
        (self.effect.is_colored() && !(self.colorful && self.effect.moves())).then_some(self.color)
    }

    /// The effect after this one, or before it, as the keyboard's own light key goes through them.
    pub fn turn_effect(&mut self, back: bool) {
        let all: Vec<Effect> = Effect::ALL.into_iter().filter(|e| !matches!(e, Effect::Off | Effect::PerKey)).collect();
        self.effect = match all.iter().position(|e| *e == self.effect) {
            Some(at) => all[(at + if back { all.len() - 1 } else { 1 }) % all.len()],
            None => Effect::Solid,
        };
    }

    /// The color after this one, or before it. All colors come before the first.
    pub fn turn_color(&mut self, back: bool) {
        if !self.effect.is_colored() {
            return;
        }
        let first = usize::from(self.effect.moves());
        let count = COLORS_TO_PICK.len() + first;
        // All colors are number 0 where there are any.
        let now = match self.one_color() {
            None => Some(0),
            Some(color) => COLORS_TO_PICK.iter().position(|c| *c == color).map(|i| i + first),
        };
        let next = now.map_or(first, |now| (now + if back { count - 1 } else { 1 }) % count);
        self.colorful = next < first;
        if let Some(color) = next.checked_sub(first).map(|i| COLORS_TO_PICK[i]) {
            self.color = color;
        }
    }

    /// The color of a place, which is dark if it has none.
    pub fn key(&self, place: u8) -> [u8; 3] {
        self.keys.iter().find(|k| k.0 == place).map_or([0; 3], |k| k.1)
    }

    pub fn set_key(&mut self, place: u8, color: [u8; 3]) {
        match self.keys.iter_mut().find(|k| k.0 == place) {
            Some(key) => key.1 = color,
            None => self.keys.push((place, color)),
        }
    }

    /// Read back what [`Self::put`] wrote.
    fn of(lights: &[u8]) -> Self {
        let shown = &lights[SHOWN..SHOWN + 16];
        let place = |p: u8| {
            let at = COLORS + 4 * usize::from(p) + 1;
            [lights[at], lights[at + 1], lights[at + 2]]
        };
        let keys = LIGHTS.iter().map(|l| (l.1, place(l.1))).collect();
        let effect = match shown[0] {
            0x80 if shown[9] == 0 => Effect::Off,
            0x80 => Effect::PerKey,
            // As it comes from the factory, where this page says nothing of use.
            _ if shown[9] == 0 => return Self { keys, ..Self::default() },
            code => Effect::ALL.get(usize::from(code)).copied().filter(|e| e.code() == code).unwrap_or_default(),
        };
        let colored = effect.is_colored() && shown[8] == 0;
        Self {
            effect,
            color: if colored { [shown[1], shown[2], shown[3]] } else { Self::default().color },
            colorful: effect.is_colored() && !colored,
            brightness: shown[9],
            speed: if effect.moves() { shown[10] } else { Self::default().speed },
            backwards: effect.turns() && shown[11] & 1 == 1,
            keys,
        }
        .sound()
    }

    fn put(&self, lights: &mut [u8]) {
        if self.effect == Effect::PerKey {
            for place in lights[COLORS..COLORS + 4 * PLACES].as_chunks_mut().0 {
                *place = [0x80, 0, 0, 0];
            }
            for (place, color) in self.keys.iter().filter(|k| usize::from(k.0) < PLACES) {
                let at = COLORS + 4 * usize::from(*place) + 1;
                lights[at..at + 3].copy_from_slice(color);
            }
        }
        let [r, g, b] = if self.effect.is_colored() { self.color } else { [0; 3] };
        let colorful = self.effect.moves() && self.one_color().is_none();
        let direction = match (self.effect, self.backwards) {
            (Effect::Vertical, back) => 2 + u8::from(back),
            (effect, back) => u8::from(effect.turns() && back),
        };
        let bright = if self.effect == Effect::Off { 0 } else { self.brightness.min(FULL) };
        let speed = if self.effect.moves() { self.speed.min(FULL) } else { 0 };
        let shown = &mut lights[SHOWN..SHOWN + 16];
        shown.copy_from_slice(&[
            self.effect.code(), r, g, b, 0, r, g, b, u8::from(colorful), bright, speed, direction, 0, 0, MARK[0], MARK[1],
        ]);
    }
}

/// Where the light of each key is kept, by HID usage. Read off a film of the real keyboard.
/// Delete, Home, End, Page Up, Num Enter and the light key take part in the keyboard's effects, but
/// stay dark when each key has its own color, whatever is in the other places.
const LIGHTS: &[(u8, u8)] = &[
    (0x29, 143), (0x3a, 2), (0x3b, 3), (0x3c, 4), (0x3d, 5), (0x3e, 6), (0x3f, 7), (0x40, 8), (0x41, 9),
    (0x42, 10), (0x43, 11), (0x44, 12), (0x45, 13), (0x4e, 106),
    (0x35, 15), (0x1e, 16), (0x1f, 17), (0x20, 18), (0x21, 19), (0x22, 20), (0x23, 21), (0x24, 22), (0x25, 23),
    (0x26, 24), (0x27, 25), (0x2d, 26), (0x2e, 27), (0x2a, 98), (0x53, 28), (0x54, 29), (0x55, 30), (0x56, 107),
    (0x2b, 33), (0x14, 34), (0x1a, 35), (0x08, 36), (0x15, 37), (0x17, 38), (0x1c, 39), (0x18, 40), (0x0c, 41),
    (0x12, 42), (0x13, 43), (0x2f, 44), (0x30, 45), (0x31, 63), (0x5f, 46), (0x60, 47), (0x61, 48), (0x57, 108),
    (0x39, 51), (0x04, 52), (0x16, 53), (0x07, 54), (0x09, 55), (0x0a, 56), (0x0b, 57), (0x0d, 58), (0x0e, 59),
    (0x0f, 60), (0x33, 61), (0x34, 62), (0x28, 81), (0x5c, 64), (0x5d, 65), (0x5e, 66),
    (0xe1, 69), (0x1d, 70), (0x1b, 71), (0x06, 72), (0x19, 73), (0x05, 74), (0x11, 75), (0x10, 76), (0x36, 77),
    (0x37, 78), (0x38, 79), (0xe5, 80), (0x52, 96), (0x59, 82), (0x5a, 83), (0x5b, 84),
    (0xe0, 87), (0xe3, 88), (0xe2, 89), (0x2c, 90), (0xe6, 91), (FN, 92), (0xe4, 93), (0x50, 94), (0x51, 95),
    (0x4f, 97), (0x62, 99), (0x63, 100),
];

/// The Fn key has no usage of its own, so this one stands for it.
pub const FN: u8 = 0;

/// All keys with a light: their HID usage and place.
pub fn lights() -> impl Iterator<Item = (u8, u8)> {
    LIGHTS.iter().copied()
}

/// The place of a key's light, by the key's name.
pub fn place(name: &str) -> Option<u8> {
    let usage = if name.eq_ignore_ascii_case("fn") {
        FN
    } else {
        keys::all().find(|k| k.1.eq_ignore_ascii_case(name))?.0
    };
    LIGHTS.iter().find(|l| l.0 == usage).map(|l| l.1)
}

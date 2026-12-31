//! On-board macro byte code (macro format 1).
//!
//! Opcode size depends on its range: 0x00-0x1f = 1 byte, 0x20-0x3f = 2, 0x40-0x5f = 3.
//! Longer opcodes (jumps, pointer moves) are not decoded; bindings using them are left untouched.

use crate::keys;
use serde::{Deserialize, Serialize};

const WAIT_RELEASE: u8 = 0x01;
const REPEAT_WHILE_HELD: u8 = 0x02;
const REPEAT_TOGGLE: u8 = 0x03;
const SCROLL: u8 = 0x20;
const SCROLL_SIDEWAYS: u8 = 0x21;
const DELAY: u8 = 0x40;
const MOUSE_DOWN: u8 = 0x41;
const MOUSE_UP: u8 = 0x42;
const KEY_DOWN: u8 = 0x43;
const KEY_UP: u8 = 0x44;
const MEDIA_DOWN: u8 = 0x45;
const MEDIA_UP: u8 = 0x46;
const END: u8 = 0xff;

/// A macro must fit in one flash sector, whose last two bytes are a checksum.
pub const MAX_BYTES: usize = 254;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    Key { usage: u8, down: bool },
    Mouse { buttons: u16, down: bool },
    Media { usage: u16, down: bool },
    Delay(u16),
    /// Pause until the mouse button that started the macro is released.
    WaitRelease,
    /// An instruction we do not model, kept byte for byte.
    Raw(Vec<u8>),
}

impl Step {
    /// Turn the wheel by one or more notches: up and to the right are positive.
    pub fn scroll(sideways: bool, notches: i8) -> Step {
        Step::Raw(vec![if sideways { SCROLL_SIDEWAYS } else { SCROLL }, notches as u8])
    }

    /// What the step scrolls, as given to [`Step::scroll`].
    pub fn as_scroll(&self) -> Option<(bool, i8)> {
        match self {
            Step::Raw(b) => match b[..] {
                [SCROLL, n] => Some((false, n as i8)),
                [SCROLL_SIDEWAYS, n] => Some((true, n as i8)),
                _ => None,
            },
            _ => None,
        }
    }
}

pub fn scroll_name((sideways, notches): (bool, i8)) -> String {
    let way = match (sideways, notches > 0) {
        (false, true) => "up",
        (false, false) => "down",
        (true, true) => "right",
        (true, false) => "left",
    };
    match notches.unsigned_abs() {
        1 => format!("Scroll {way}"),
        n => format!("Scroll {way} by {n}"),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Once,
    WhileHeld,
    Toggle,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Macro {
    pub steps: Vec<Step>,
    pub repeat: Repeat,
}

impl Macro {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for step in &self.steps {
            match step {
                Step::Key { usage, down } => out.extend([
                    if *down { KEY_DOWN } else { KEY_UP },
                    keys::modifier_bit(*usage).unwrap_or(0),
                    *usage,
                ]),
                Step::Mouse { buttons, down } => {
                    out.push(if *down { MOUSE_DOWN } else { MOUSE_UP });
                    out.extend(buttons.to_be_bytes());
                }
                Step::Media { usage, down } => {
                    out.push(if *down { MEDIA_DOWN } else { MEDIA_UP });
                    out.extend(usage.to_be_bytes());
                }
                Step::Delay(ms) => {
                    out.push(DELAY);
                    out.extend(ms.to_be_bytes());
                }
                Step::WaitRelease => out.push(WAIT_RELEASE),
                Step::Raw(bytes) => out.extend(bytes),
            }
        }
        match self.repeat {
            Repeat::Once => {}
            Repeat::WhileHeld => out.push(REPEAT_WHILE_HELD),
            Repeat::Toggle => out.push(REPEAT_TOGGLE),
        }
        out.push(END);
        out
    }

    /// Decode a macro at the start of `bytes`. Returns it with its encoded length,
    /// or `None` if it uses unsupported instructions or never ends.
    pub fn decode(bytes: &[u8]) -> Option<(Macro, usize)> {
        let mut out = Macro::default();
        let mut at = 0;
        loop {
            let op = *bytes.get(at)?;
            let len = match op {
                END => return Some((out, at + 1)),
                0x00..=0x1f => 1,
                0x20..=0x3f => 2,
                0x40..=0x5f => 3,
                _ => return None,
            };
            let code = bytes.get(at..at + len)?;
            at += len;
            let ends_here = bytes.get(at) == Some(&END);
            let wide = || u16::from_be_bytes([code[1], code[2]]);
            let step = match op {
                WAIT_RELEASE => Step::WaitRelease,
                REPEAT_WHILE_HELD if ends_here => {
                    out.repeat = Repeat::WhileHeld;
                    continue;
                }
                REPEAT_TOGGLE if ends_here => {
                    out.repeat = Repeat::Toggle;
                    continue;
                }
                DELAY => Step::Delay(wide()),
                MOUSE_DOWN | MOUSE_UP => Step::Mouse { buttons: wide(), down: op == MOUSE_DOWN },
                MEDIA_DOWN | MEDIA_UP => Step::Media { usage: wide(), down: op == MEDIA_DOWN },
                KEY_DOWN | KEY_UP if code[1] == keys::modifier_bit(code[2]).unwrap_or(0) => {
                    Step::Key { usage: code[2], down: op == KEY_DOWN }
                }
                _ => Step::Raw(code.to_vec()),
            };
            out.steps.push(step);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Whether the macro presses anything, as opposed to only waiting.
    pub fn does_something(&self) -> bool {
        self.steps
            .iter()
            .any(|s| matches!(s, Step::Key { .. } | Step::Mouse { .. } | Step::Media { .. }) || s.as_scroll().is_some())
    }

    /// A readable name derived from what is pressed, e.g. "Ctrl + Tab".
    pub fn describe(&self) -> String {
        let pressed: Vec<String> = self
            .steps
            .iter()
            .filter_map(|s| match s {
                Step::Key { usage, down: true } => Some(keys::name(*usage)),
                Step::Mouse { buttons, down: true } => Some(crate::onboard::mouse_name(*buttons)),
                Step::Media { usage, down: true } => Some(keys::media_name(*usage)),
                other => other.as_scroll().map(scroll_name),
            })
            .collect();
        match pressed.len() {
            0 => "Empty macro".into(),
            1..=4 => pressed.join(" + "),
            n => format!("{} + {} more", pressed[..3].join(" + "), n - 3),
        }
    }

    /// Keys, buttons or media usages pressed but never released, which would get stuck.
    pub fn stuck(&self) -> Vec<String> {
        let mut held: Vec<(Step, String)> = Vec::new();
        for s in &self.steps {
            let (down, name) = match s {
                Step::Key { usage, down } => (*down, keys::name(*usage)),
                Step::Mouse { buttons, down } => (*down, crate::onboard::mouse_name(*buttons)),
                Step::Media { usage, down } => (*down, keys::media_name(*usage)),
                _ => continue,
            };
            held.retain(|(_, n)| *n != name);
            if down {
                held.push((s.clone(), name));
            }
        }
        held.into_iter().map(|h| h.1).collect()
    }
}

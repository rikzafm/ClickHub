//! HID++ 2.0 transport for the G502 HERO over USB.

use crate::desktop::Held;
use anyhow::{Result, anyhow, bail};
use hidapi::{HidApi, HidDevice};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const VENDOR_ID: u16 = 0x046d;
pub const PRODUCT_ID: u16 = 0xc08b;

const REPORT_SHORT: u8 = 0x10;
const REPORT_LONG: u8 = 0x11;
const DEVICE_INDEX: u8 = 0xff;
/// Tags our requests so replies to G HUB (which may be running) are not mistaken for ours.
const SOFTWARE_ID: u8 = 0x0b;
/// The same for the tray, which can be talking to the mouse while the window does.
const TRAY_ID: u8 = 0x0c;
/// And for the part of the tray that waits for the buttons that change the speed.
const LISTENER_ID: u8 = 0x0d;
/// Held by whoever is changing the mouse, so a switch of profiles never lands inside a save.
pub const MOUSE_LOCK: &str = "ClickHubMouse";
const TIMEOUT: Duration = Duration::from_millis(2000);

pub type Params = [u8; 16];

/// Something the mouse says without being asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Told {
    pub feature_index: u8,
    pub event: u8,
}

/// One HID++ request/response exchange. Abstracted so tests can use a fake mouse.
pub trait Transport {
    fn request(&mut self, feature_index: u8, function: u8, params: &[u8]) -> Result<Params>;

    /// Wait until the mouse says something by itself. Fails when the mouse is gone.
    fn listen(&mut self) -> Result<Told> {
        bail!("this mouse only answers")
    }

    /// Keep other ClickHub processes from changing the mouse while the result lives. Only real
    /// mice are shared.
    fn hold(&self) -> Result<Option<Held>> {
        Ok(None)
    }
}

pub struct UsbTransport {
    /// Windows splits the HID++ interface into one device per collection:
    /// short (7 byte) reports and long (20 byte) reports.
    long: HidDevice,
    short: Option<HidDevice>,
    id: u8,
    /// What the mouse said by itself while an answer was awaited.
    told: VecDeque<Told>,
}

impl UsbTransport {
    pub fn open() -> Result<Self> {
        Self::open_as(SOFTWARE_ID)
    }

    pub fn open_for_tray() -> Result<Self> {
        Self::open_as(TRAY_ID)
    }

    pub fn open_to_listen() -> Result<Self> {
        Self::open_as(LISTENER_ID)
    }

    fn open_as(id: u8) -> Result<Self> {
        let api = HidApi::new()?;
        let find = |usage: u16| {
            api.device_list().find(|d| {
                d.vendor_id() == VENDOR_ID
                    && d.product_id() == PRODUCT_ID
                    && d.usage_page() == 0xff00
                    && d.usage() == usage
            })
        };
        let long = find(2)
            .ok_or_else(|| anyhow!("G502 HERO not found. Is it plugged in?"))?
            .open_device(&api)?;
        let short = find(1).and_then(|d| d.open_device(&api).ok());
        Ok(Self { long, short, id, told: VecDeque::new() })
    }
}

/// Answers carry the number of whoever asked. What the mouse says by itself has none.
fn told(message: &[u8]) -> Option<Told> {
    let &[REPORT_SHORT | REPORT_LONG, _, feature_index, address, ..] = message else { return None };
    // From 0x80 on are errors, and what older mice say.
    (address & 15 == 0 && feature_index < 0x80).then_some(Told { feature_index, event: address >> 4 })
}

impl Transport for UsbTransport {
    fn listen(&mut self) -> Result<Told> {
        if let Some(told) = self.told.pop_front() {
            return Ok(told);
        }
        let mut buf = [0u8; 64];
        loop {
            let mut n = self.long.read_timeout(&mut buf, 250)?;
            if n == 0
                && let Some(short) = &self.short
            {
                n = short.read_timeout(&mut buf, 0)?;
            }
            if let Some(told) = told(&buf[..n]) {
                return Ok(told);
            }
        }
    }

    fn hold(&self) -> Result<Option<Held>> {
        let held = Held::wait(MOUSE_LOCK, 15_000);
        Ok(Some(held.ok_or_else(|| anyhow!("the mouse is busy. Try again."))?))
    }

    fn request(&mut self, feature_index: u8, function: u8, params: &[u8]) -> Result<Params> {
        assert!(params.len() <= 16 && function < 16);
        let address = function << 4 | self.id;
        let mut msg = [0u8; 20];
        msg[..4].copy_from_slice(&[REPORT_LONG, DEVICE_INDEX, feature_index, address]);
        msg[4..4 + params.len()].copy_from_slice(params);
        self.long.write(&msg)?;

        let deadline = Instant::now() + TIMEOUT;
        let mut buf = [0u8; 64];
        while Instant::now() < deadline {
            let mut n = self.long.read_timeout(&mut buf, 20)?;
            if n == 0
                && let Some(short) = &self.short
            {
                n = short.read_timeout(&mut buf, 1)?;
            }
            if n < 7 || !matches!(buf[0], REPORT_SHORT | REPORT_LONG) {
                continue;
            }
            // Only the listener wants these, and it takes them out again.
            if self.id == LISTENER_ID
                && let Some(told) = told(&buf[..n])
            {
                self.told.push_back(told);
                continue;
            }
            // Errors: 0xff (HID++ 2.0) or 0x8f (HID++ 1.0), echoing feature and address.
            if matches!(buf[2], 0xff | 0x8f) && buf[3] == feature_index && buf[4] == address {
                bail!("mouse rejected the request: {}", error_name(buf[5]));
            }
            if buf[2] == feature_index && buf[3] == address {
                let mut out = [0u8; 16];
                let len = (n - 4).min(16);
                out[..len].copy_from_slice(&buf[4..4 + len]);
                return Ok(out);
            }
        }
        bail!("the mouse did not answer in time")
    }
}

fn error_name(code: u8) -> String {
    match code {
        1 => "unknown error".into(),
        2 => "invalid argument".into(),
        3 => "out of range".into(),
        4 => "hardware error".into(),
        5 => "internal error".into(),
        6 => "invalid feature".into(),
        7 => "invalid function".into(),
        8 => "busy".into(),
        9 => "unsupported".into(),
        c => format!("error {c:#04x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_mouse_says_by_itself_is_told_from_answers() {
        let speed = [REPORT_LONG, DEVICE_INDEX, 0x0c, 0x10, 2, 0, 0];
        assert_eq!(told(&speed), Some(Told { feature_index: 0x0c, event: 1 }));
        // An answer to the window, an error, the mouse's other reports and nothing at all.
        for other in [&[REPORT_LONG, DEVICE_INDEX, 0x0c, 0x1b, 2][..], &[REPORT_LONG, DEVICE_INDEX, 0xff, 0x0c, 0x10], &[1, 0, 0, 0, 0], &[]] {
            assert_eq!(told(other), None);
        }
    }
}

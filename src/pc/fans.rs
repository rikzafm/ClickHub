//! The light controller on Gigabyte's motherboards, an ITE chip on USB. It plays effects by
//! itself. Learned from the OpenRGB project and by watching this PC: all its fans hang on the
//! first of the two connectors for lights with colours of their own, side by side, so each shows
//! the same nine or so lights. A rainbow is the one thing the chip cannot do on them, so that is
//! sent to it picture by picture.

use super::{Effect, Lamp};
use anyhow::{Context, Result};
use hidapi::{HidApi, HidDevice};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ID: u8 = 0xcc;
/// Each connector has a slot for its effect.
const FIRST: u8 = 5;
const SECOND: u8 = 6;

type Packet = [u8; 64];

pub struct FanLights(HidDevice);

impl FanLights {
    pub fn open() -> Result<Self> {
        let api = HidApi::new()?;
        let is_it = |d: &&hidapi::DeviceInfo| {
            (d.vendor_id(), d.product_id(), d.usage_page(), d.usage()) == (0x048d, 0x5702, 0xff89, 0xcc)
        };
        let found = api.device_list().find(is_it).context("ClickHub found no fan lights that it knows.")?;
        Ok(Self(found.open_device(&api).context("The fan lights did not answer.")?))
    }

    fn send(&self, packet: &Packet) -> Result<()> {
        self.0.send_feature_report(packet).context("The fan lights did not answer.")?;
        std::thread::sleep(Duration::from_millis(20));
        Ok(())
    }

    fn command(&self, code: u8, value: u8) -> Result<()> {
        let mut packet = [0; 64];
        packet[..3].copy_from_slice(&[ID, code, value]);
        self.send(&packet)
    }

    /// Slots that are left filled fight each other, which flickers.
    fn clear(&self) -> Result<()> {
        for slot in 0..8 {
            self.command(0x20 + slot, 0)?;
        }
        self.command(0x28, 0xff)
    }

    pub fn show(&self, lamp: &Lamp) -> Result<()> {
        // From here on the chip's own effects are what the connectors show.
        self.command(0x32, 0)?;
        self.clear()?;
        let mut used = 0;
        for packet in effect(lamp) {
            self.send(&packet)?;
            used |= packet[2];
        }
        self.command(0x28, used)
    }

    /// Show what another program sends, instead of an effect.
    pub fn release(&self) -> Result<()> {
        self.clear()?;
        self.command(0x32, 3)
    }
}

/// The packets that fill the slots for this effect.
fn effect(lamp: &Lamp) -> Vec<Packet> {
    let ms = (lamp.seconds * 1000.0) as u16;
    let whole = (lamp.seconds * 1100.0) as u16;
    // What it is, its times, and its options.
    let (kind, times, options): (u8, [u16; 3], [u8; 3]) = match lamp.effect {
        // Black, as "no effect" keeps the last picture.
        Effect::Off | Effect::Solid => (1, [0; 3], [0; 3]),
        // In, out, and a moment in between.
        Effect::Breathing => (2, [(ms - 200) / 2, (ms - 200) / 2, 200], [0; 3]),
        // On, off, and all of it, which was measured to be a tenth shorter than it says. The last
        // number is how often it flashes each time round.
        Effect::Flash => (3, [ms / 2, 100, whole], [0, 1, 1]),
        Effect::DoubleFlash => (3, [100, 100, whole], [0, 1, 2]),
        // Seven colours, each fading into the next. This stands in for a rainbow when nothing is
        // there to send one: of the chip's own waves, filmed on these fans, 6 stays dark, 9 fades
        // to one colour, and 10 only goes between blue and purple, on all fans at once.
        Effect::Cycle | Effect::Rainbow => (4, [(ms / 7).max(300), (ms / 7).max(300) - 200, 0], [7, 0, 0]),
    };
    let [r, g, b] = if lamp.effect.is_colored() { lamp.color } else { [0; 3] };
    let fill = |slot: &u8| {
        let mut p = [0; 64];
        p[..3].copy_from_slice(&[ID, 0x20 + slot, 1 << slot]);
        p[11] = kind;
        p[12] = (u16::from(lamp.brightness) * 255 / 100) as u8;
        p[14..17].copy_from_slice(&[b, g, r]);
        for (at, time) in times.iter().enumerate() {
            p[22 + 2 * at..24 + 2 * at].copy_from_slice(&time.to_le_bytes());
        }
        p[30..33].copy_from_slice(&options);
        p
    };
    [FIRST, SECOND].iter().map(fill).collect()
}

// ---------------------------------------------------------------- a rainbow, picture by picture

/// How many lights go around a fan, and how much of the rainbow they show at once. All of it is
/// too much on a small fan. This is what Gigabyte's program does, measured from a video.
const AROUND: f32 = 9.0;
const SHARE: f32 = 0.5;
/// As many as fit in a packet, which is more than any of the fans has.
const LIGHTS: usize = 19;
const PICTURE: Duration = Duration::from_millis(33);
const RETRY: Duration = Duration::from_secs(2);

/// Sends a rainbow for as long as it is kept.
pub struct Rainbow {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Rainbow {
    pub fn start(lamp: Lamp) -> Result<Self> {
        let open = || -> Result<FanLights> {
            let fans = FanLights::open()?;
            fans.release()?;
            Ok(fans)
        };
        let mut fans = Some(open()?);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                // The time of day, so that the window and the tray icon show the same picture and
                // nobody sees one take over from the other.
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
                let phase = (now / f64::from(lamp.seconds)).fract() as f32;
                let sent = fans.as_ref().is_some_and(|f| f.0.send_feature_report(&picture(&lamp, phase)).is_ok());
                if sent {
                    std::thread::sleep(PICTURE);
                } else {
                    // Gone for a moment, as when the PC wakes up.
                    fans = None;
                    let mut waited = Duration::ZERO;
                    while waited < RETRY && !stopped.load(Ordering::Relaxed) {
                        std::thread::sleep(PICTURE);
                        waited += PICTURE;
                    }
                    if !stopped.load(Ordering::Relaxed) {
                        fans = open().ok();
                    }
                }
            }
        });
        Ok(Self { stop, thread: Some(thread) })
    }
}

impl Drop for Rainbow {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Half the hues around the fan, moved on by `phase`.
fn picture(lamp: &Lamp, phase: f32) -> Packet {
    let mut p = [0; 64];
    p[..5].copy_from_slice(&[ID, 0x58, 0, 0, (LIGHTS * 3) as u8]);
    let bright = f32::from(lamp.brightness) / 100.0;
    for i in 0..LIGHTS {
        let [r, g, b] = crate::ui::theme::hue_color(360.0 * (i as f32 / AROUND * SHARE + phase)).map(|v| (f32::from(v) * bright) as u8);
        // The order these lights take their colours in.
        p[5 + 3 * i..8 + 3 * i].copy_from_slice(&[g, r, b]);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_are_what_the_chip_was_seen_to_take() {
        let lamp = |effect| Lamp { effect, color: [1, 2, 3], ..Lamp::default() };
        let [a, b] = effect(&lamp(Effect::Solid)).try_into().unwrap();
        assert_eq!((&a[..6], &b[..6]), (&[0xcc, 0x25, 0x20, 0, 0, 0][..], &[0xcc, 0x26, 0x40, 0, 0, 0][..]));
        assert_eq!(a[11..17], [1, 255, 0, 3, 2, 1]);
        assert_eq!(effect(&lamp(Effect::Rainbow)), effect(&lamp(Effect::Cycle)), "the nearest that the chip can do");
        assert_eq!(effect(&lamp(Effect::Flash))[0][30..33], [0, 1, 1]);
        assert_eq!(effect(&lamp(Effect::Off))[0][14..17], [0; 3]);
        let full = |phase| picture(&lamp(Effect::Rainbow), phase);
        assert_eq!(full(0.0)[..8], [0xcc, 0x58, 0, 0, 57, 0, 255, 0], "red comes second");
        assert_eq!(full(0.0)[32..35], full(0.5)[5..8], "half a rainbow after nine lights");
        let half = picture(&Lamp { brightness: 50, ..lamp(Effect::Rainbow) }, 0.0);
        assert_eq!(half[6], 127);
        // No length of time that can be chosen runs out of room.
        for seconds in [1.0, 20.0] {
            for e in Effect::ALL {
                assert!(!effect(&Lamp { seconds, ..lamp(e) }).is_empty());
            }
        }
    }
}

//! The graphics card, an ASRock RX 9070 XT Steel Legend, through AMD's own library: its
//! temperature, and its light controller, which plays effects by itself. Learned from the OpenRGB
//! project. The controller can hang until the PC loses power when it is hurried, so everything
//! here waits, and only the commands that read and set an effect can be sent at all: nothing here
//! writes to the card's permanent memory.

use super::{Effect, Lamp, Part};
use crate::desktop::wide;
use anyhow::{Context, Result, ensure};
use std::ffi::{CStr, c_int, c_void};
use std::ptr::null_mut;
use std::time::Duration;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

#[repr(C)]
struct AdapterInfo {
    size: c_int,
    index: c_int,
    udid: [u8; 256],
    bus: c_int,
    device: c_int,
    function: c_int,
    vendor: c_int,
    name: [u8; 256],
    display: [u8; 256],
    present: c_int,
    exist: c_int,
    driver: [u8; 256],
    driver_more: [u8; 256],
    pnp: [u8; 256],
    os_index: c_int,
}

#[repr(C)]
struct Transfer {
    size: c_int,
    line: c_int,
    address: c_int,
    offset: c_int,
    action: c_int,
    speed: c_int,
    length: c_int,
    data: *mut u8,
}

#[repr(C)]
struct Log {
    size: c_int,
    /// Whether each sensor is there, and what it says.
    sensors: [[c_int; 2]; 256],
    reserved: [c_int; 16],
}

type Context_ = *mut c_void;
type Allocate = unsafe extern "system" fn(c_int) -> *mut c_void;
type Create = unsafe extern "C" fn(Allocate, c_int, *mut Context_) -> c_int;
type Count = unsafe extern "C" fn(Context_, *mut c_int) -> c_int;
type Infos = unsafe extern "C" fn(Context_, *mut AdapterInfo, c_int) -> c_int;
type Move = unsafe extern "C" fn(Context_, c_int, *mut Transfer) -> c_int;
type Query = unsafe extern "C" fn(Context_, c_int, *mut Log) -> c_int;

unsafe extern "system" fn allocate(bytes: c_int) -> *mut c_void {
    let layout = std::alloc::Layout::from_size_align(bytes.max(1) as usize, 16).expect("a small size");
    // SAFETY: the size is not zero.
    unsafe { std::alloc::alloc_zeroed(layout).cast() }
}

/// The controller's address on the card.
const ADDRESS: c_int = 0x36 << 1;
const READ: c_int = 1;
const WRITE: c_int = 2;
const ASK: u8 = 0x11;
const SET: u8 = 0x10;
/// Much more than the controller needs between two transfers.
const PAUSE: Duration = Duration::from_millis(100);
const EDGE: usize = 8;

pub struct Card {
    context: Context_,
    adapter: c_int,
    /// Whether it is the card whose lights this knows.
    lights: bool,
    transfer: Move,
    query: Query,
}

// SAFETY: the context belongs to no thread in particular, and only one has the card.
unsafe impl Send for Card {}

impl Card {
    pub fn open() -> Result<Self> {
        const NONE: &str = "ClickHub found no graphics card that it knows.";
        // SAFETY: the signatures are those of AMD's ADL, the names are terminated, and the library
        // stays loaded until the program ends.
        unsafe {
            let library = LoadLibraryExW(wide("atiadlxx.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            ensure!(!library.is_null(), NONE);
            macro_rules! find {
                ($name:literal as $kind:ty) => {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $kind>(
                        GetProcAddress(library, $name.as_ptr()).context(NONE)?,
                    )
                };
            }
            let create = find!(b"ADL2_Main_Control_Create\0" as Create);
            let count = find!(b"ADL2_Adapter_NumberOfAdapters_Get\0" as Count);
            let infos = find!(b"ADL2_Adapter_AdapterInfo_Get\0" as Infos);
            let transfer = find!(b"ADL2_Display_WriteAndReadI2C\0" as Move);
            let query = find!(b"ADL2_New_QueryPMLogData_Get\0" as Query);
            let mut context = null_mut();
            ensure!(create(allocate, 1, &mut context) == 0, NONE);
            let mut n = 0;
            ensure!(count(context, &mut n) == 0 && n > 0, NONE);
            let mut all: Vec<AdapterInfo> = (0..n).map(|_| std::mem::zeroed()).collect();
            ensure!(infos(context, all.as_mut_ptr(), n * size_of::<AdapterInfo>() as c_int) == 0, NONE);
            // A processor's own graphics can be there as well, so the card with lights goes first.
            let exact = |a: &&AdapterInfo| {
                CStr::from_bytes_until_nul(&a.pnp).is_ok_and(|p| p.to_string_lossy().contains("SUBSYS_54031849"))
            };
            let known = all.iter().find(exact);
            let adapter = known.or_else(|| all.iter().find(|a| a.present != 0)).context(NONE)?.index;
            Ok(Self { context, adapter, lights: known.is_some(), transfer, query })
        }
    }

    pub fn degrees(&self) -> Option<i32> {
        // SAFETY: the log is plain data that the library fills.
        unsafe {
            let mut log: Log = std::mem::zeroed();
            log.size = size_of::<Log>() as c_int;
            let ok = (self.query)(self.context, self.adapter, &mut log) == 0;
            let [there, degrees] = log.sensors[EDGE];
            (ok && there != 0 && (1..150).contains(&degrees)).then_some(degrees)
        }
    }

    fn talk(&self, action: c_int, data: &mut [u8]) -> Result<()> {
        ensure!(self.lights, "ClickHub does not know the lights of this graphics card.");
        let mut transfer = Transfer {
            size: size_of::<Transfer>() as c_int,
            line: 1,
            address: ADDRESS,
            offset: 0,
            action,
            speed: 100,
            length: data.len() as c_int,
            data: data.as_mut_ptr(),
        };
        // SAFETY: `data` outlives the call and is passed with its length.
        let result = unsafe { (self.transfer)(self.context, self.adapter, &mut transfer) };
        std::thread::sleep(PAUSE);
        ensure!(result == 0, "The graphics card's lights did not answer.");
        Ok(())
    }

    /// The effect a channel plays now, the way it is set.
    fn setting(&self, channel: u8) -> Result<[u8; 6]> {
        let mut ask = [0; 12];
        (ask[0], ask[2]) = (ASK, channel);
        self.talk(WRITE, &mut ask)?;
        let mut answer = [0; 32];
        self.talk(READ, &mut answer)?;
        ensure!(answer[3] == channel, "The graphics card's lights did not answer.");
        Ok(std::array::from_fn(|i| answer[4 + i]))
    }

    pub fn show(&self, lights: &[(Part, Lamp)]) -> Result<()> {
        let channel = |part| match part {
            Part::Logo => 6,
            Part::CardFans => 7,
            Part::Fans => unreachable!("those are not on the card"),
        };
        let wanted: Vec<(u8, [u8; 6])> = lights.iter().map(|(part, lamp)| (channel(*part), setting(lamp))).collect();
        let is_set = || -> Result<bool> {
            for (channel, setting) in &wanted {
                if self.setting(*channel)? != *setting {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        if is_set()? {
            return Ok(());
        }
        for packet in packets(&wanted) {
            self.talk(WRITE, &mut packet.clone())?;
            if packet[EVERYWHERE] != 0 {
                // The controller ignores what comes after one of those, so give it something to ignore.
                let _ = self.setting(6);
            }
        }
        ensure!(is_set()?, "The graphics card's lights did not take the change.");
        Ok(())
    }
}

/// Where a packet says that it is for all channels.
const EVERYWHERE: usize = 9;

/// What sets these channels. When they are to shine alike, one packet does it for all, because
/// each would otherwise keep a rhythm of its own. That includes the card's spare connector.
fn packets(wanted: &[(u8, [u8; 6])]) -> Vec<[u8; 12]> {
    let alike = wanted.len() > 1 && wanted.iter().all(|w| w.1 == wanted[0].1);
    let packet = |(channel, setting): &(u8, [u8; 6])| {
        let mut p = [0; 12];
        (p[0], p[2], p[EVERYWHERE]) = (SET, *channel, u8::from(alike));
        p[3..9].copy_from_slice(setting);
        // What it was found with.
        p[10] = 0x1a;
        p
    };
    wanted.iter().take(if alike { 1 } else { wanted.len() }).map(packet).collect()
}

/// The effect, its colour, how slow it is, and how bright.
fn setting(lamp: &Lamp) -> [u8; 6] {
    let effect = match lamp.effect.everywhere() {
        // It has an effect for this too, 0x00, but the lights at its fans stay on with that.
        Effect::Off | Effect::Solid => 0x01,
        Effect::Breathing => 0x02,
        Effect::Flash => 0x03,
        _ => 0x0f,
    };
    let [r, g, b] = if lamp.effect == Effect::Off { [0; 3] } else { lamp.color };
    let slow = match lamp.effect {
        // Measured from videos of the card. It cannot breathe slower than every 9 seconds, or
        // flash slower than every 3.8.
        Effect::Breathing => 100.0 * (lamp.seconds / 1.137).powf(0.451),
        Effect::Flash => (lamp.seconds - 0.24) / 0.01397,
        // The usual speed is in the middle, and so are the usual 6 seconds.
        _ if lamp.seconds <= 6.0 => (lamp.seconds - 1.0) / 5.0 * 128.0,
        _ => 128.0 + (lamp.seconds - 6.0) / 14.0 * 127.0,
    };
    [effect, r, g, b, slow as u8, (u16::from(lamp.brightness) * 255 / 100) as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_are_written_the_way_the_card_reads_them() {
        let lamp = |effect, seconds| Lamp { effect, seconds, color: [1, 2, 3], brightness: 100 };
        // What the card was found with, but for the colour that a rainbow does not use.
        assert_eq!(setting(&lamp(Effect::Rainbow, 6.0)), [0x0f, 1, 2, 3, 0x80, 0xff]);
        // As measured, within a step or two.
        for (effect, seconds, slow) in [(Effect::Breathing, 1.137, 100), (Effect::Breathing, 9.06, 255), (Effect::Flash, 1.3, 76), (Effect::Flash, 20.0, 255)] {
            assert!(setting(&lamp(effect, seconds))[4].abs_diff(slow) <= 2, "{effect:?} {seconds}");
        }
        assert_eq!(setting(&lamp(Effect::Off, 6.0))[..4], [1, 0, 0, 0]);
        assert_eq!(setting(&lamp(Effect::Cycle, 20.0))[4], 0xff);
        let (a, b) = (setting(&lamp(Effect::Solid, 6.0)), setting(&lamp(Effect::Flash, 2.0)));
        assert_eq!(packets(&[(6, a), (7, a)]), [[0x10, 0, 6, 1, 1, 2, 3, 0x80, 0xff, 1, 0x1a, 0]]);
        assert_eq!(packets(&[(6, a), (7, b)]).iter().map(|p| [p[EVERYWHERE], p[2]]).collect::<Vec<_>>(), [[0, 6], [0, 7]]);
        // The library reads these from memory, so they must be laid out as it expects.
        assert_eq!((size_of::<Transfer>(), size_of::<Log>()), (40, 4 + 2048 + 64));
    }
}

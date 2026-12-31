//! The G502 HERO's on-board memory: 16 flash sectors of 256 bytes.
//!
//! Sector 0 is the slot directory, 1-5 are the profile slots, 6-15 hold macros.
//! Factory profiles live in ROM at 0x0101. Slots are edited by patching the original bytes,
//! so any field this app does not understand survives a save.

use crate::hidpp::{Params, Transport};
use crate::keys;
use crate::macros::{MAX_BYTES, Macro};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SECTOR_SIZE: usize = 256;
pub const SECTORS: usize = 16;
pub const SLOTS: usize = 5;
pub const BUTTONS: usize = 11;
pub const MAX_DPI_STEPS: usize = 5;
pub const DPI_MIN: u16 = 100;
pub const DPI_MAX: u16 = 25600;
pub const DPI_STEP: u16 = 50;
pub const MAX_NAME: usize = 23;
const FIRST_MACRO_SECTOR: usize = 6;
const ROM_PROFILE: u16 = 0x0101;
const FEATURE_ONBOARD_PROFILES: u16 = 0x8100;
const FEATURE_ADJUSTABLE_DPI: u16 = 0x2201;
const FEATURE_LIGHTS: u16 = 0x8070;

const OFF_DPI: usize = 3;
/// What the on-board profiles say when a button has changed the profile, or the speed.
const EVENT_PROFILE: u8 = 0;
const EVENT_SPEED: u8 = 1;
const OFF_BUTTONS: [usize; 2] = [32, 96];
const OFF_NAME: usize = 160;
const NAME_BYTES: usize = 48;
const OFF_LIGHTS: usize = 208;
const LIGHT_LEN: usize = 11;
const CRC_AT: usize = SECTOR_SIZE - 2;

pub type Sector = Vec<u8>;
pub type MacroId = u32;

/// A full copy of the user-writable flash.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dump {
    pub sectors: Vec<Sector>,
}

impl Dump {
    pub fn is_well_formed(&self) -> bool {
        self.sectors.len() == SECTORS && self.sectors.iter().all(|s| s.len() == SECTOR_SIZE)
    }
}

// ---------------------------------------------------------------- settings model

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Binding {
    /// Mouse button bit mask: 1 left, 2 right, 4 middle, 8 back, 16 forward.
    Mouse(u16),
    Key { mods: u8, usage: u8 },
    Media(u16),
    /// Built-in mouse function, see [`FUNCTIONS`].
    Function(u8),
    Macro(MacroId),
    Disabled,
    /// Something we do not model, kept byte for byte.
    Raw([u8; 4]),
}

pub const MOUSE_BUTTONS: &[(u16, &str)] = &[
    (1, "Left click"), (2, "Right click"), (4, "Middle click"), (8, "Back"), (16, "Forward"),
];

pub const FN_DPI_SHIFT: u8 = 0x07;
pub const FN_G_SHIFT: u8 = 0x0b;
pub const FUNCTIONS: &[(u8, &str, &str)] = &[
    (0x05, "DPI cycle", "Step through your DPI speeds"),
    (0x03, "DPI up", "Next DPI speed"),
    (0x04, "DPI down", "Previous DPI speed"),
    (0x06, "DPI default", "Back to the starting speed"),
    (FN_DPI_SHIFT, "DPI shift", "Use the shift speed while held"),
    (0x0a, "Profile cycle", "Step through enabled slots"),
    (0x08, "Next profile", "Switch to the next slot"),
    (0x09, "Previous profile", "Switch to the previous slot"),
    (FN_G_SHIFT, "G-Shift", "Use the second button layer while held"),
    (0x01, "Scroll left", "Horizontal scroll"),
    (0x02, "Scroll right", "Horizontal scroll"),
];

pub fn mouse_name(mask: u16) -> String {
    MOUSE_BUTTONS
        .iter()
        .find(|b| b.0 == mask)
        .map_or_else(|| format!("Mouse button {}", mask.trailing_zeros() + 1), |b| b.1.into())
}

pub fn function_name(code: u8) -> String {
    FUNCTIONS
        .iter()
        .find(|f| f.0 == code)
        .map_or_else(|| format!("Function {code:#04x}"), |f| f.1.into())
}

impl Binding {
    /// Decode everything except macros, which need the flash contents.
    fn decode(b: [u8; 4]) -> Binding {
        match b {
            [0x80, 0x01, hi, lo] => Binding::Mouse(u16::from_be_bytes([hi, lo])),
            [0x80, 0x02, mods, usage] => Binding::Key { mods, usage },
            [0x80, 0x03, hi, lo] => Binding::Media(u16::from_be_bytes([hi, lo])),
            [0x90, code, ..] if FUNCTIONS.iter().any(|f| f.0 == code) => Binding::Function(code),
            [0xff, ..] => Binding::Disabled,
            raw => Binding::Raw(raw),
        }
    }

    fn encode(&self) -> Option<[u8; 4]> {
        Some(match *self {
            Binding::Mouse(m) => [0x80, 0x01, m.to_be_bytes()[0], m.to_be_bytes()[1]],
            Binding::Key { mods, usage } => [0x80, 0x02, mods, usage],
            Binding::Media(u) => [0x80, 0x03, u.to_be_bytes()[0], u.to_be_bytes()[1]],
            Binding::Function(code) => [0x90, code, 0xff, 0xff],
            Binding::Disabled => [0xff; 4],
            Binding::Raw(raw) => raw,
            Binding::Macro(_) => return None,
        })
    }

    pub fn describe(&self) -> String {
        match self {
            Binding::Mouse(m) => mouse_name(*m),
            Binding::Key { mods, usage } => keys::shortcut_name(*mods, *usage),
            Binding::Media(u) => keys::media_name(*u),
            Binding::Function(c) => function_name(*c),
            Binding::Macro(_) => "Macro".into(),
            Binding::Disabled => "Disabled".into(),
            Binding::Raw(_) => "Unrecognised action".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Off,
    Fixed,
    Breathing,
    Cycle,
    /// Not editable here; the stored bytes are kept.
    Other(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Light {
    pub effect: Effect,
    pub color: [u8; 3],
    pub period_ms: u16,
    /// Percent, 1-100.
    pub brightness: u8,
}

/// Order of [`Slot::lights`].
pub const LIGHT_NAMES: [&str; 2] = ["Primary", "Logo"];
/// Where each of those is stored: a profile holds the logo first.
const LIGHT_AT: [usize; 2] = [OFF_LIGHTS + LIGHT_LEN, OFF_LIGHTS];

impl Light {
    fn decode(b: &[u8]) -> Light {
        let mut light =
            Light { effect: Effect::Off, color: [0, 170, 255], period_ms: 8000, brightness: 100 };
        let percent = |v: u8| if (1..=100).contains(&v) { v } else { 100 };
        match b[0] {
            0x00 => {}
            0x01 => {
                light.effect = Effect::Fixed;
                light.color.copy_from_slice(&b[1..4]);
            }
            0x03 => {
                light.effect = Effect::Cycle;
                light.period_ms = u16::from_be_bytes([b[6], b[7]]);
                light.brightness = percent(b[8]);
            }
            0x0a => {
                light.effect = Effect::Breathing;
                light.color.copy_from_slice(&b[1..4]);
                light.period_ms = u16::from_be_bytes([b[4], b[5]]);
                light.brightness = percent(b[7]);
            }
            other => light.effect = Effect::Other(other),
        }
        light
    }

    fn encode(&self) -> Option<[u8; LIGHT_LEN]> {
        let mut b = [0u8; LIGHT_LEN];
        let period = self.period_ms.to_be_bytes();
        match self.effect {
            Effect::Off => {}
            Effect::Fixed => {
                b[0] = 0x01;
                b[1..4].copy_from_slice(&self.color);
            }
            Effect::Cycle => {
                b[0] = 0x03;
                b[6..8].copy_from_slice(&period);
                b[8] = self.brightness;
            }
            Effect::Breathing => {
                b[0] = 0x0a;
                b[1..4].copy_from_slice(&self.color);
                b[4..6].copy_from_slice(&period);
                b[7] = self.brightness;
            }
            Effect::Other(_) => return None,
        }
        Some(b)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub enabled: bool,
    pub name: String,
    /// Polling interval in milliseconds: 1, 2, 4 or 8.
    pub interval_ms: u8,
    /// One to five speeds, in the order the DPI buttons step through them.
    pub dpi: Vec<u16>,
    pub default_dpi: usize,
    pub shift_dpi: usize,
    /// `[normal, g_shift][button]`
    pub buttons: [Vec<Binding>; 2],
    pub lights: [Light; 2],
    raw: Sector,
}

impl Slot {
    pub fn has_left_click(&self) -> bool {
        self.buttons[0].contains(&Binding::Mouse(1))
    }

    /// Whether this can be written to the mouse. It may come from a file.
    pub fn is_well_formed(&self) -> bool {
        self.raw.len() == SECTOR_SIZE
            && self.buttons.iter().all(|layer| layer.len() == BUTTONS)
            && (1..=MAX_DPI_STEPS).contains(&self.dpi.len())
            && self.dpi.iter().all(|d| (DPI_MIN..=DPI_MAX).contains(d))
            && self.default_dpi < self.dpi.len()
            && self.shift_dpi < self.dpi.len()
            && (1..=8).contains(&self.interval_ms)
    }

    /// The same apart from the buttons, whose macros are numbered differently in every reading,
    /// and from bytes that do nothing.
    pub fn same_settings(&self, other: &Slot) -> bool {
        let settings = |s: &Slot| (s.name.clone(), s.interval_ms, s.dpi.clone(), s.default_dpi, s.shift_dpi, s.lights);
        settings(self) == settings(other)
    }

    pub fn uses_function(&self, code: u8) -> bool {
        self.buttons.iter().flatten().any(|b| *b == Binding::Function(code))
    }

    pub fn display_name(&self, index: usize) -> String {
        shown_name(&self.name, index)
    }
}

/// What a profile is called, as number `index`.
pub fn shown_name(name: &str, index: usize) -> String {
    match name.trim() {
        "" => format!("Profile {}", index + 1),
        // G HUB stores this placeholder for its default profile.
        "PROFILE_NAME_DEFAULT" => "Default".into(),
        name => name.into(),
    }
}

/// Everything the user can edit.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub slots: Vec<Slot>,
    pub macros: BTreeMap<MacroId, Macro>,
}

impl Config {
    /// Only the macros some button uses. Unused ones are not stored on the mouse.
    pub fn used_macros(&self) -> BTreeMap<MacroId, &Macro> {
        self.slots
            .iter()
            .flat_map(|s| s.buttons.iter().flatten())
            .filter_map(|b| match b {
                Binding::Macro(id) => self.macros.get_key_value(id).map(|(k, v)| (*k, v)),
                _ => None,
            })
            .collect()
    }

    /// Same settings as far as the mouse is concerned.
    pub fn same_on_mouse(&self, other: &Config) -> bool {
        self.slots == other.slots && self.used_macros() == other.used_macros()
    }
}

pub struct Loaded {
    pub config: Config,
    /// Macros still in flash that no button points to.
    pub orphans: Vec<Macro>,
    pub factory: Slot,
}

// ---------------------------------------------------------------- sector codec

pub fn crc(data: &[u8]) -> u16 {
    data.iter().fold(0xffff, |mut crc: u16, byte| {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { crc << 1 ^ 0x1021 } else { crc << 1 };
        }
        crc
    })
}

pub fn seal(sector: &mut Sector) {
    let sum = crc(&sector[..CRC_AT]);
    sector[CRC_AT..].copy_from_slice(&sum.to_be_bytes());
}

pub fn is_sealed(sector: &Sector) -> bool {
    sector[CRC_AT..] == crc(&sector[..CRC_AT]).to_be_bytes()
}

fn word(b: &[u8]) -> [u8; 4] {
    [b[0], b[1], b[2], b[3]]
}

/// The macro a raw binding points at, if it is a macro binding we can decode.
fn macro_at(sectors: &[Sector], b: [u8; 4]) -> Option<Macro> {
    let [0x00, page, 0x00, offset] = b else { return None };
    let page = page as usize;
    if !(FIRST_MACRO_SECTOR..SECTORS).contains(&page) {
        return None;
    }
    Some(Macro::decode(sectors.get(page)?.get(offset as usize..)?)?.0)
}

fn decode_name(raw: &[u8]) -> String {
    let units = raw.chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    String::from_utf16_lossy(&units.take_while(|u| *u != 0 && *u != 0xffff).collect::<Vec<_>>())
}

/// The speeds of a slot, from its first 16 bytes.
fn decode_speeds(raw: &[u8]) -> Vec<u16> {
    raw[OFF_DPI..OFF_DPI + 2 * MAX_DPI_STEPS]
        .chunks(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .take_while(|d| (DPI_MIN..=DPI_MAX).contains(d))
        .collect()
}

fn decode_slot(
    raw: Sector,
    enabled: bool,
    sectors: &[Sector],
    macros: &mut BTreeMap<MacroId, Macro>,
) -> Slot {
    let mut dpi = decode_speeds(&raw);
    if dpi.is_empty() {
        dpi.push(1600);
    }
    let buttons = OFF_BUTTONS.map(|start| {
        (0..BUTTONS)
            .map(|i| {
                let bytes = word(&raw[start + 4 * i..]);
                match macro_at(sectors, bytes) {
                    Some(m) => {
                        let known = macros.iter().find(|(_, v)| **v == m).map(|(k, _)| *k);
                        Binding::Macro(known.unwrap_or_else(|| {
                            let id = macros.len() as MacroId;
                            macros.insert(id, m);
                            id
                        }))
                    }
                    None => Binding::decode(bytes),
                }
            })
            .collect()
    });
    Slot {
        enabled,
        name: decode_name(&raw[OFF_NAME..OFF_NAME + NAME_BYTES]),
        interval_ms: raw[0].clamp(1, 8),
        default_dpi: (raw[1] as usize).min(dpi.len() - 1),
        shift_dpi: (raw[2] as usize).min(dpi.len() - 1),
        dpi,
        buttons,
        lights: LIGHT_AT.map(|at| Light::decode(&raw[at..])),
        raw,
    }
}

fn encode_slot(slot: &Slot, macro_addr: &BTreeMap<MacroId, [u8; 4]>) -> Result<Sector> {
    let mut raw = slot.raw.clone();
    let before = decode_slot(raw.clone(), slot.enabled, &[], &mut BTreeMap::new());

    raw[0] = slot.interval_ms;
    raw[1] = slot.default_dpi as u8;
    raw[2] = slot.shift_dpi as u8;
    for i in 0..MAX_DPI_STEPS {
        let dpi = slot.dpi.get(i).copied().unwrap_or(0);
        raw[OFF_DPI + 2 * i..][..2].copy_from_slice(&dpi.to_le_bytes());
    }
    for (layer, start) in OFF_BUTTONS.into_iter().enumerate() {
        for (i, binding) in slot.buttons[layer].iter().enumerate() {
            // Only touch buttons that changed, to keep unused bytes as they were.
            if *binding == before.buttons[layer][i] {
                continue;
            }
            let bytes = match binding {
                Binding::Macro(id) => *macro_addr.get(id).context("button uses a missing macro")?,
                other => other.encode().expect("only macros have no direct encoding"),
            };
            raw[start + 4 * i..][..4].copy_from_slice(&bytes);
        }
    }
    if slot.name != before.name {
        let mut units: Vec<u16> = slot.name.encode_utf16().take(MAX_NAME).collect();
        units.resize(24, 0);
        for (i, u) in units.into_iter().enumerate() {
            raw[OFF_NAME + 2 * i..][..2].copy_from_slice(&u.to_le_bytes());
        }
    }
    for i in 0..2 {
        if slot.lights[i] != before.lights[i]
            && let Some(bytes) = slot.lights[i].encode()
        {
            raw[LIGHT_AT[i]..][..LIGHT_LEN].copy_from_slice(&bytes);
        }
    }
    seal(&mut raw);
    Ok(raw)
}

/// Decode a flash dump. `rom` is the factory profile, used for slots with a bad checksum.
pub fn decode(dump: &Dump, rom: &Sector) -> Loaded {
    let sectors = &dump.sectors;
    let mut macros = BTreeMap::new();
    let directory_ok = is_sealed(&sectors[0]);
    let slots = (0..SLOTS)
        .map(|i| {
            let entry = &sectors[0][4 * i..][..4];
            let listed = directory_ok && entry[..2] != [0xff, 0xff];
            let enabled = if directory_ok { listed && entry[2] != 0 } else { i == 0 };
            let stored = &sectors[i + 1];
            let raw = if is_sealed(stored) { stored } else { rom };
            decode_slot(raw.clone(), enabled, sectors, &mut macros)
        })
        .collect();

    let mut orphans: Vec<Macro> = Vec::new();
    for sector in &sectors[FIRST_MACRO_SECTOR..] {
        let mut at = 0;
        while let Some((m, len)) = Macro::decode(&sector[at..]) {
            if m.is_empty() {
                break;
            }
            if m.does_something() && !orphans.contains(&m) && !macros.values().any(|k| *k == m) {
                orphans.push(m);
            }
            at += len;
        }
    }
    let factory = decode_slot(rom.clone(), true, sectors, &mut BTreeMap::new());
    Loaded { config: Config { slots, macros }, orphans, factory }
}

/// Work out where each used macro lives, repacking the macro area only when needed.
fn place_macros(
    config: &Config,
    sectors: &mut [Sector],
) -> Result<BTreeMap<MacroId, [u8; 4]>> {
    let wanted: BTreeMap<MacroId, Vec<u8>> =
        config.used_macros().into_iter().map(|(id, m)| (id, m.encode())).collect();
    for (id, code) in &wanted {
        ensure!(
            code.len() <= MAX_BYTES,
            "The macro \"{}\" is too long: {} of {MAX_BYTES} bytes.",
            config.macros[id].describe(),
            code.len()
        );
    }

    let unchanged = config.slots.iter().all(|slot| {
        OFF_BUTTONS.into_iter().zip(&slot.buttons).all(|(start, layer)| {
            layer.iter().enumerate().all(|(i, binding)| match binding {
                Binding::Macro(id) => {
                    macro_at(sectors, word(&slot.raw[start + 4 * i..])).as_ref()
                        == config.macros.get(id)
                }
                _ => true,
            })
        })
    });
    if unchanged {
        return Ok(BTreeMap::new());
    }

    // Reuse copies already in flash when every macro has one. G HUB leaves its macro sectors
    // without a checksum; those are rewritten rather than relied on.
    let in_place: Option<BTreeMap<_, _>> = wanted
        .iter()
        .map(|(id, code)| {
            (FIRST_MACRO_SECTOR..SECTORS).filter(|&p| is_sealed(&sectors[p])).find_map(|page| {
                let at = sectors[page][..CRC_AT].windows(code.len()).position(|w| w == code)?;
                Some((*id, [0x00, page as u8, 0x00, at as u8]))
            })
        })
        .collect();
    if let Some(found) = in_place {
        return Ok(found);
    }

    // A macro we could not decode may span sectors, so leave every written sector alone.
    let has_unknown = config
        .slots
        .iter()
        .flat_map(|s| s.buttons.iter().flatten())
        .any(|b| matches!(b, Binding::Raw([0x00, ..])));
    let mut free: Vec<(usize, Vec<u8>)> = (FIRST_MACRO_SECTOR..SECTORS)
        .filter(|&p| {
            !has_unknown || sectors[p].iter().all(|b| *b == 0) || sectors[p].iter().all(|b| *b == 0xff)
        })
        .map(|p| (p, Vec::new()))
        .collect();
    let mut placed = BTreeMap::new();
    for (id, code) in &wanted {
        let Some((page, used)) = free.iter_mut().find(|(_, u)| u.len() + code.len() <= MAX_BYTES)
        else {
            bail!("Your macros do not fit in the mouse's memory. Shorten or unassign some.");
        };
        placed.insert(*id, [0x00, *page as u8, 0x00, used.len() as u8]);
        used.extend(code);
    }
    for (page, mut used) in free {
        if !used.is_empty() {
            used.resize(SECTOR_SIZE, 0xff);
            seal(&mut used);
            sectors[page] = used;
        }
    }
    Ok(placed)
}

/// The flash contents that represent `config`, starting from what is there now.
pub fn encode(config: &Config, current: &Dump) -> Result<Dump> {
    let mut sectors = current.sectors.clone();
    let addresses = place_macros(config, &mut sectors)?;

    for (i, slot) in config.slots.iter().enumerate() {
        ensure!(slot.has_left_click(), "Slot {} has no button set to Left click.", i + 1);
        ensure!(
            !slot.dpi.is_empty()
                && slot.dpi.len() <= MAX_DPI_STEPS
                && slot.dpi.iter().all(|d| (DPI_MIN..=DPI_MAX).contains(d))
                && slot.default_dpi < slot.dpi.len()
                && slot.shift_dpi < slot.dpi.len(),
            "Slot {} has invalid DPI settings.",
            i + 1
        );
        let mut slot = slot.clone();
        // Keep a macro binding's current address if it still holds the right macro.
        for (layer, start) in OFF_BUTTONS.into_iter().enumerate() {
            for b in 0..BUTTONS {
                let raw = word(&slot.raw[start + 4 * b..]);
                if let Binding::Macro(id) = slot.buttons[layer][b]
                    && macro_at(&sectors, raw).as_ref() == config.macros.get(&id)
                {
                    slot.buttons[layer][b] = Binding::decode(raw);
                }
            }
        }
        sectors[i + 1] = encode_slot(&slot, &addresses)?;
    }

    ensure!(config.slots.iter().any(|s| s.enabled), "At least one slot must be enabled.");
    let listed = |s: &Sector| {
        is_sealed(s) && (0..SLOTS).all(|i| s[4 * i..][..2] == [0x00, i as u8 + 1])
    };
    if !listed(&sectors[0]) {
        let mut dir = vec![0xff; SECTOR_SIZE];
        for i in 0..SLOTS {
            dir[4 * i..][..4].copy_from_slice(&[0x00, i as u8 + 1, 0x00, 0x00]);
        }
        sectors[0] = dir;
    }
    for (i, slot) in config.slots.iter().enumerate() {
        sectors[0][4 * i + 2] = slot.enabled as u8;
    }
    seal(&mut sectors[0]);
    Ok(Dump { sectors })
}

// ---------------------------------------------------------------- device operations

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// False when software such as G HUB has taken over and slots are ignored.
    pub onboard: bool,
    pub active_slot: Option<usize>,
    /// What the sensor is running at right now, including DPI shift.
    pub dpi: u16,
}

/// What a button on the mouse has changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Profile,
    Speed,
}

pub struct Mouse {
    transport: Box<dyn Transport + Send>,
    feature: u8,
    dpi_feature: u8,
    /// Not every mouse has to tell what its lights do.
    light_feature: Option<u8>,
}

impl Mouse {
    pub fn new(mut transport: Box<dyn Transport + Send>) -> Result<Self> {
        let feature = transport.request(0, 0, &FEATURE_ONBOARD_PROFILES.to_be_bytes())?[0];
        ensure!(feature != 0, "this mouse has no on-board memory");
        let dpi_feature = transport.request(0, 0, &FEATURE_ADJUSTABLE_DPI.to_be_bytes())?[0];
        ensure!(dpi_feature != 0, "this mouse does not report its DPI");
        let light_feature = transport.request(0, 0, &FEATURE_LIGHTS.to_be_bytes())?[0];
        let light_feature = Some(light_feature).filter(|f| *f != 0);
        let mut mouse = Self { transport, feature, dpi_feature, light_feature };
        let d = mouse.call(0, &[])?;
        // memory model, profile format, macro format, slots, _, buttons, sectors, sector size
        ensure!(
            d[0] == 1
                && d[1] == 2
                && d[2] == 1
                && d[3] as usize == SLOTS
                && d[5] as usize == BUTTONS
                && d[6] as usize == SECTORS
                && u16::from_be_bytes([d[7], d[8]]) as usize == SECTOR_SIZE,
            "this mouse uses an unexpected memory layout"
        );
        Ok(mouse)
    }

    /// See [`Transport::hold`].
    pub fn hold(&self) -> Result<Option<crate::desktop::Held>> {
        self.transport.hold()
    }

    fn call(&mut self, function: u8, params: &[u8]) -> Result<Params> {
        self.transport.request(self.feature, function, params)
    }

    pub fn status(&mut self) -> Result<Status> {
        let onboard = self.call(2, &[])?[0] == 1;
        let current = self.call(4, &[])?;
        let active_slot = match (current[0], current[1] as usize) {
            (0, n @ 1..=SLOTS) => Some(n - 1),
            _ => None,
        };
        let sensor = self.transport.request(self.dpi_feature, 2, &[0])?;
        let dpi = u16::from_be_bytes([sensor[1], sensor[2]]);
        Ok(Status { onboard, active_slot, dpi })
    }

    /// The speeds of a slot, without reading the rest of it.
    pub fn speeds(&mut self, slot: usize) -> Result<Vec<u16>> {
        ensure!(slot < SLOTS);
        Ok(decode_speeds(&self.call(5, &[0, slot as u8 + 1, 0, 0])?))
    }

    /// The name a slot has on the mouse, which can be empty.
    pub fn name(&mut self, slot: usize) -> Result<String> {
        ensure!(slot < SLOTS);
        let mut raw = Vec::new();
        for at in (OFF_NAME..OFF_NAME + NAME_BYTES).step_by(16) {
            raw.extend(self.call(5, &[0, slot as u8 + 1, 0, at as u8])?);
        }
        Ok(decode_name(&raw))
    }

    /// Wait for a button on the mouse to change the speed or the profile. What software changes, the
    /// mouse does not tell.
    pub fn wait_for_press(&mut self) -> Result<Press> {
        loop {
            let told = self.transport.listen()?;
            match told.event {
                _ if told.feature_index != self.feature => {}
                EVENT_PROFILE => return Ok(Press::Profile),
                EVENT_SPEED => return Ok(Press::Speed),
                _ => {}
            }
        }
    }

    /// What the stripes and the logo look like at this moment, if the mouse can tell. It keeps its
    /// own time, a little slower than the PC's, so this cannot be worked out.
    pub fn colors(&mut self) -> Option<[[u8; 3]; 2]> {
        let feature = self.light_feature?;
        let mut color = |zone: u8| {
            let c = self.transport.request(feature, 12, &[zone]).ok()?;
            Some([c[1], c[2], c[3]])
        };
        Some([color(0)?, color(1)?])
    }

    /// Switch to on-board mode and make `slot` active. Also reloads it from flash.
    pub fn activate(&mut self, slot: usize) -> Result<()> {
        self.call(1, &[1])?;
        self.call(3, &[0, slot as u8 + 1])?;
        Ok(())
    }

    pub fn read_sector(&mut self, sector: u16) -> Result<Sector> {
        let mut data = vec![0; SECTOR_SIZE];
        for at in (0..SECTOR_SIZE).step_by(16) {
            let [s, o] = [sector.to_be_bytes(), (at as u16).to_be_bytes()];
            let part = self.call(5, &[s[0], s[1], o[0], o[1]])?;
            data[at..at + 16].copy_from_slice(&part);
        }
        Ok(data)
    }

    /// Write one sector and read it back to make sure it stuck.
    pub fn write_sector(&mut self, sector: u16, data: &Sector) -> Result<()> {
        ensure!(data.len() == SECTOR_SIZE && (sector as usize) < SECTORS);
        let [s, n] = [sector.to_be_bytes(), (SECTOR_SIZE as u16).to_be_bytes()];
        self.call(6, &[s[0], s[1], 0, 0, n[0], n[1]])?;
        for chunk in data.chunks(16) {
            self.call(7, chunk)?;
        }
        let finished = self.call(8, &[]);
        ensure!(self.read_sector(sector)? == *data, "sector {sector} did not verify after writing");
        // The firmware checks the checksum here and reports a "hardware error" if it is wrong, but
        // stores the data anyway. Only backups of blank or G HUB-written sectors lack a checksum.
        if is_sealed(data) {
            finished?;
        }
        Ok(())
    }

    pub fn dump(&mut self) -> Result<Dump> {
        let sectors = (0..SECTORS as u16).map(|s| self.read_sector(s)).collect::<Result<_>>()?;
        Ok(Dump { sectors })
    }

    pub fn factory_profile(&mut self) -> Result<Sector> {
        self.read_sector(ROM_PROFILE)
    }

    /// Write the sectors that differ. Macros go first and the directory last, so an interrupted
    /// save never leaves a slot pointing at a macro that is not there yet.
    pub fn write_changes(&mut self, from: &Dump, to: &Dump) -> Result<usize> {
        let order = (FIRST_MACRO_SECTOR..SECTORS).chain(1..FIRST_MACRO_SECTOR).chain([0]);
        let changed: Vec<usize> = order.filter(|&s| from.sectors[s] != to.sectors[s]).collect();
        for &s in &changed {
            self.write_sector(s as u16, &to.sectors[s])?;
        }
        Ok(changed.len())
    }
}

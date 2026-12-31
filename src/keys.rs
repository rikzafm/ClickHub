//! USB HID usage names, plus the PC scan code mapping used when recording keys.

pub const CTRL: u8 = 0x01;
pub const SHIFT: u8 = 0x02;
pub const ALT: u8 = 0x04;
pub const WIN: u8 = 0x08;

/// First modifier usage (Left Ctrl). The eight modifiers are 0xe0..=0xe7.
pub const FIRST_MODIFIER: u8 = 0xe0;

/// (HID usage, name, PC set-1 scan code; 0xe0xx = extended)
const KEYS: &[(u8, &str, u16)] = &[
    (0x04, "A", 0x1e), (0x05, "B", 0x30), (0x06, "C", 0x2e), (0x07, "D", 0x20),
    (0x08, "E", 0x12), (0x09, "F", 0x21), (0x0a, "G", 0x22), (0x0b, "H", 0x23),
    (0x0c, "I", 0x17), (0x0d, "J", 0x24), (0x0e, "K", 0x25), (0x0f, "L", 0x26),
    (0x10, "M", 0x32), (0x11, "N", 0x31), (0x12, "O", 0x18), (0x13, "P", 0x19),
    (0x14, "Q", 0x10), (0x15, "R", 0x13), (0x16, "S", 0x1f), (0x17, "T", 0x14),
    (0x18, "U", 0x16), (0x19, "V", 0x2f), (0x1a, "W", 0x11), (0x1b, "X", 0x2d),
    (0x1c, "Y", 0x15), (0x1d, "Z", 0x2c),
    (0x1e, "1", 0x02), (0x1f, "2", 0x03), (0x20, "3", 0x04), (0x21, "4", 0x05),
    (0x22, "5", 0x06), (0x23, "6", 0x07), (0x24, "7", 0x08), (0x25, "8", 0x09),
    (0x26, "9", 0x0a), (0x27, "0", 0x0b),
    (0x28, "Enter", 0x1c), (0x29, "Esc", 0x01), (0x2a, "Backspace", 0x0e),
    (0x2b, "Tab", 0x0f), (0x2c, "Space", 0x39), (0x2d, "-", 0x0c), (0x2e, "=", 0x0d),
    (0x2f, "[", 0x1a), (0x30, "]", 0x1b), (0x31, "\\", 0x2b), (0x33, ";", 0x27),
    (0x34, "'", 0x28), (0x35, "`", 0x29), (0x36, ",", 0x33), (0x37, ".", 0x34),
    (0x38, "/", 0x35), (0x39, "Caps Lock", 0x3a),
    (0x3a, "F1", 0x3b), (0x3b, "F2", 0x3c), (0x3c, "F3", 0x3d), (0x3d, "F4", 0x3e),
    (0x3e, "F5", 0x3f), (0x3f, "F6", 0x40), (0x40, "F7", 0x41), (0x41, "F8", 0x42),
    (0x42, "F9", 0x43), (0x43, "F10", 0x44), (0x44, "F11", 0x57), (0x45, "F12", 0x58),
    (0x46, "Print Screen", 0xe037), (0x47, "Scroll Lock", 0x46), (0x48, "Pause", 0x45),
    (0x49, "Insert", 0xe052), (0x4a, "Home", 0xe047), (0x4b, "Page Up", 0xe049),
    (0x4c, "Delete", 0xe053), (0x4d, "End", 0xe04f), (0x4e, "Page Down", 0xe051),
    (0x4f, "Right", 0xe04d), (0x50, "Left", 0xe04b), (0x51, "Down", 0xe050),
    (0x52, "Up", 0xe048), (0x53, "Num Lock", 0xe045), (0x54, "Num /", 0xe035),
    (0x55, "Num *", 0x37), (0x56, "Num -", 0x4a), (0x57, "Num +", 0x4e),
    (0x58, "Num Enter", 0xe01c), (0x59, "Num 1", 0x4f), (0x5a, "Num 2", 0x50),
    (0x5b, "Num 3", 0x51), (0x5c, "Num 4", 0x4b), (0x5d, "Num 5", 0x4c),
    (0x5e, "Num 6", 0x4d), (0x5f, "Num 7", 0x47), (0x60, "Num 8", 0x48),
    (0x61, "Num 9", 0x49), (0x62, "Num 0", 0x52), (0x63, "Num .", 0x53),
    (0x64, "ISO \\", 0x56), (0x65, "Menu", 0xe05d),
    (0x68, "F13", 0x64), (0x69, "F14", 0x65), (0x6a, "F15", 0x66), (0x6b, "F16", 0x67),
    (0x6c, "F17", 0x68), (0x6d, "F18", 0x69), (0x6e, "F19", 0x6a), (0x6f, "F20", 0x6b),
    (0x70, "F21", 0x6c), (0x71, "F22", 0x6d), (0x72, "F23", 0x6e), (0x73, "F24", 0x76),
    (0xe0, "Ctrl", 0x1d), (0xe1, "Shift", 0x2a), (0xe2, "Alt", 0x38), (0xe3, "Win", 0xe05b),
    (0xe4, "Right Ctrl", 0xe01d), (0xe5, "Right Shift", 0x36), (0xe6, "Right Alt", 0xe038),
    (0xe7, "Right Win", 0xe05c),
];

/// Consumer-control usages offered as media actions.
pub const MEDIA: &[(u16, &str)] = &[
    (0x00cd, "Play / Pause"), (0x00b5, "Next track"), (0x00b6, "Previous track"),
    (0x00b7, "Stop"), (0x00e2, "Mute"), (0x00e9, "Volume up"), (0x00ea, "Volume down"),
    (0x006f, "Screen brighter"), (0x0070, "Screen dimmer"), (0x0192, "Calculator"),
    (0x018a, "Email"), (0x0194, "File Explorer"), (0x0223, "Browser home"),
    (0x0221, "Browser search"), (0x0224, "Browser back"), (0x0225, "Browser forward"),
    (0x0227, "Browser refresh"), (0x022a, "Browser bookmarks"),
];

/// Common Windows shortcuts: (modifiers, key usage, description)
pub const PRESETS: &[(u8, u8, &str)] = &[
    (WIN, 0x07, "Show desktop"), (WIN, 0x08, "File Explorer"), (WIN, 0x15, "Run dialog"),
    (WIN, 0x0f, "Lock PC"), (WIN, 0x2b, "Task View"), (WIN | SHIFT, 0x16, "Screenshot"),
    (WIN, 0x19, "Clipboard history"), (WIN, 0x04, "Quick settings"),
    (WIN | CTRL, 0x50, "Previous desktop"), (WIN | CTRL, 0x4f, "Next desktop"),
    (ALT, 0x2b, "Switch window"), (ALT, 0x3d, "Close window"),
    (CTRL, 0x06, "Copy"), (CTRL, 0x19, "Paste"), (CTRL, 0x1b, "Cut"), (CTRL, 0x1d, "Undo"),
    (CTRL, 0x1c, "Redo"), (CTRL, 0x2b, "Next tab"), (CTRL | SHIFT, 0x2b, "Previous tab"),
    (CTRL, 0x1a, "Close tab"), (CTRL | SHIFT, 0x17, "Reopen tab"), (CTRL, 0x17, "New tab"),
    (CTRL, 0x04, "Select all"), (CTRL, 0x16, "Save"), (CTRL, 0x09, "Find"), (WIN, 0x37, "Emoji panel"),
];

pub fn all() -> impl Iterator<Item = (u8, &'static str)> {
    KEYS.iter().map(|k| (k.0, k.1))
}

pub fn name(usage: u8) -> String {
    KEYS.iter()
        .find(|k| k.0 == usage)
        .map_or_else(|| format!("Key {usage:#04x}"), |k| k.1.to_owned())
}

/// The key that types `c` on a US keyboard, and whether it needs Shift.
pub fn typed(c: char) -> Option<(u8, bool)> {
    const SHIFTED: &str = "!@#$%^&*()_+{}|:\"~<>?";
    const PLAIN: &str = "1234567890-=[]\\;'`,./";
    let find = |name: &str| KEYS.iter().find(|k| k.1 == name).map(|k| k.0);
    if c == ' ' {
        return Some((find("Space")?, false));
    }
    let shifted = SHIFTED.chars().position(|s| s == c);
    let plain = shifted.and_then(|i| PLAIN.chars().nth(i)).unwrap_or(c);
    if !plain.is_ascii_graphic() {
        return None;
    }
    let usage = find(plain.to_ascii_uppercase().encode_utf8(&mut [0; 4]))?;
    Some((usage, shifted.is_some() || c.is_ascii_uppercase()))
}

pub fn typed_enter() -> u8 {
    0x28
}

pub fn from_scan_code(scan: u16) -> Option<u8> {
    // Windows' hooks call the right Shift extended, which it is nowhere else.
    let scan = if scan == 0xe036 { 0x36 } else { scan };
    KEYS.iter().find(|k| k.2 == scan).map(|k| k.0)
}

pub fn scan_code(usage: u8) -> Option<u16> {
    KEYS.iter().find(|k| k.0 == usage).map(|k| k.2)
}

pub fn media_name(usage: u16) -> String {
    MEDIA
        .iter()
        .find(|m| m.0 == usage)
        .map_or_else(|| format!("Media {usage:#06x}"), |m| m.1.to_owned())
}

/// The modifier bit for a modifier key usage, if it is one.
pub fn modifier_bit(usage: u8) -> Option<u8> {
    (FIRST_MODIFIER..=0xe7).contains(&usage).then(|| 1 << (usage - FIRST_MODIFIER))
}

/// "Ctrl + Shift + T"
pub fn shortcut_name(mods: u8, usage: u8) -> String {
    let mut parts: Vec<String> = (0..8)
        .filter(|b| mods & (1 << b) != 0)
        .map(|b| name(FIRST_MODIFIER + b))
        .collect();
    if usage != 0 {
        parts.push(name(usage));
    }
    if parts.is_empty() { "No key".into() } else { parts.join(" + ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_character_of_a_us_keyboard_has_a_key() {
        for c in ' '..='~' {
            assert!(typed(c).is_some(), "{c}");
        }
        assert_eq!(typed('a'), Some((0x04, false)));
        assert_eq!(typed('A'), Some((0x04, true)));
        assert_eq!(typed('?'), Some((0x38, true)));
        assert_eq!(typed('\u{e9}'), None);
    }
}

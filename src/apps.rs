//! Apps that Windows' Run box opens by a short name, with the names people know them by.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW,
    RegGetValueW, RegOpenKeyExW,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub name: String,
    /// What to type in the Run box.
    pub command: String,
    /// The program, to get its icon.
    pub path: PathBuf,
}

/// These come with Windows and have no Start menu shortcut to learn their name from.
const BUILT_IN: [(&str, &str, &str); 8] = [
    ("Calculator", "calc", r"System32\calc.exe"),
    ("Control Panel", "control", r"System32\control.exe"),
    ("File Explorer", "explorer", "explorer.exe"),
    ("Notepad", "notepad", r"System32\notepad.exe"),
    ("Paint", "mspaint", r"System32\mspaint.exe"),
    ("Settings", "ms-settings:", r"ImmersiveControlPanel\SystemSettings.exe"),
    ("Task Manager", "taskmgr", r"System32\Taskmgr.exe"),
    ("Terminal", "wt", r"System32\cmd.exe"),
];

/// Apps on this PC, by name. Reads the registry and the Start menu, and changes nothing.
pub fn installed() -> Vec<App> {
    let mut found: BTreeMap<String, App> = BTreeMap::new();
    let windows = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_default());
    for (name, command, path) in BUILT_IN {
        found.insert(name.to_lowercase(), App { name: name.into(), command: command.into(), path: windows.join(path) });
    }
    let commands: Vec<(String, String)> = [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].into_iter().flat_map(app_paths).collect();
    for path in shortcuts() {
        let (Ok(bytes), Some(name)) = (std::fs::read(&path), path.file_stem().and_then(|n| n.to_str())) else { continue };
        let text = text_of(&bytes);
        if let Some((command, exe)) = commands.iter().find(|(_, exe)| !exe.is_empty() && text.contains(exe)) {
            // One app can have several shortcuts; the shortest name is the plain one.
            let known = found.values().find(|a| a.command == *command).map(|a| a.name.clone());
            if let Some(known) = known {
                if known.chars().count() <= name.chars().count() {
                    continue;
                }
                found.remove(&known.to_lowercase());
            }
            found.insert(name.to_lowercase(), App { name: name.into(), command: command.clone(), path: exe.into() });
        }
    }
    found.into_values().collect()
}

/// Every program with a shortcut in the Start menu, by name: `(name, program path)`.
pub fn in_start_menu() -> Vec<(String, PathBuf)> {
    let mut out: BTreeMap<String, PathBuf> = BTreeMap::new();
    for path in shortcuts() {
        let (Ok(bytes), Some(name)) = (std::fs::read(&path), path.file_stem().and_then(|n| n.to_str())) else { continue };
        let removes = ["uninstall", "remove "].iter().any(|w| name.to_lowercase().starts_with(w));
        if let Some(program) = target_of(&text_of(&bytes)).filter(|_| !removes) {
            // Several shortcuts can start one program; the shortest name is the plain one.
            let known = out.iter().find(|(_, p)| **p == program).map(|(n, _)| n.clone());
            match known {
                Some(known) if known.len() <= name.len() => continue,
                Some(known) => drop(out.remove(&known)),
                None => {}
            }
            out.insert(name.to_owned(), program);
        }
    }
    out.into_iter().collect()
}

/// The first whole program path in the text of a shortcut.
fn target_of(text: &str) -> Option<PathBuf> {
    text.match_indices(".exe").find_map(|(at, _)| {
        let end = at + 4;
        let start = text[..end].rfind(":\\")?.checked_sub(1)?;
        let path = text.get(start..end)?;
        (path.as_bytes()[0].is_ascii_lowercase() && !path.contains(|c: char| c.is_control())).then(|| path.into())
    })
}

fn shortcuts() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for folder in [std::env::var_os("ProgramData"), std::env::var_os("APPDATA")].into_iter().flatten() {
        collect(&PathBuf::from(folder).join(r"Microsoft\Windows\Start Menu\Programs"), 3, &mut out);
    }
    out
}

fn collect(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, out);
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            out.push(path);
        }
    }
}

/// The text in a shortcut file, in lower case. Paths are in there as plain or as wide text, which
/// look the same without the zeros.
fn text_of(shortcut: &[u8]) -> String {
    shortcut.iter().filter(|b| **b != 0).map(|b| b.to_ascii_lowercase() as char).collect()
}

/// `(short name, program path)` of everything registered for the Run box.
fn app_paths(root: HKEY) -> Vec<(String, String)> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let folder = wide(r"Software\Microsoft\Windows\CurrentVersion\App Paths");
    let mut key: HKEY = null_mut();
    let mut out = Vec::new();
    // SAFETY: every buffer outlives its call and is passed with its own length.
    unsafe {
        if RegOpenKeyExW(root, folder.as_ptr(), 0, KEY_READ, &mut key) != ERROR_SUCCESS {
            return out;
        }
        for index in 0.. {
            let mut name = [0u16; 256];
            let mut length = name.len() as u32;
            let next = RegEnumKeyExW(key, index, name.as_mut_ptr(), &mut length, null_mut(), null_mut(), null_mut(), null_mut());
            if next != ERROR_SUCCESS {
                break;
            }
            let mut value = [0u16; 1024];
            let mut size = size_of_val(&value) as u32;
            let read = RegGetValueW(key, name.as_ptr(), null_mut(), RRF_RT_REG_SZ, null_mut(), value.as_mut_ptr().cast(), &mut size);
            let name = String::from_utf16_lossy(&name[..length as usize]);
            let value = String::from_utf16_lossy(&value[..(size as usize / 2).saturating_sub(1).min(1023)]);
            let short = name.to_lowercase().strip_suffix(".exe").map(str::to_owned);
            if let (ERROR_SUCCESS, Some(short)) = (read, short) {
                out.push((short, value.trim_matches('"').to_ascii_lowercase()));
            }
        }
        RegCloseKey(key);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_apps_by_their_known_names() {
        let apps = installed();
        assert!(apps.iter().any(|a| a.command == "notepad"));
        assert!(apps.windows(2).all(|w| w[0].name.to_lowercase() < w[1].name.to_lowercase()));
        println!("{apps:#?}");
    }

    #[test]
    fn start_menu_programs_have_targets() {
        assert_eq!(target_of(r"l..c:\a b\game.exe..c:\a b"), Some(PathBuf::from(r"c:\a b\game.exe")));
        assert_eq!(target_of("c:\\\u{1}part\u{2}x.exe\u{0}d:\\x.exe"), Some(PathBuf::from(r"d:\x.exe")));
        assert_eq!(target_of("nothing here"), None);
        println!("{:#?}", in_start_menu());
    }

    #[test]
    fn shortcuts_are_matched_by_the_path_in_them() {
        let wide: Vec<u8> = "xC:\\A\\Vlc.exe".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(text_of(&wide[2..]).contains(r"c:\a\vlc.exe"));
        assert!(text_of(br"..C:\A\vlc.exe..").contains(r"c:\a\vlc.exe"));
        assert!(!text_of(br"C:\A\vlc2.exe").contains(r"c:\a\vlc.exe"));
    }
}

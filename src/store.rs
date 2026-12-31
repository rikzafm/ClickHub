//! Files kept on the PC: named macros (the mouse has no room for names) and flash backups.

use crate::keyboard::Look;
use crate::macros::{Macro, Step};
use crate::onboard::{Dump, SLOTS};
use crate::pc;
use crate::board::{Book, Profile};
use crate::remap::Change;
use crate::shelf::{ProfileId, Shelf};
use crate::switcher::AppRule;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const KEEP_BACKUPS: usize = 40;

/// How a macro is spaced when it plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Timing {
    #[default]
    Typed,
    Even,
    Fast,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NamedMacro {
    pub name: String,
    /// What is written to the mouse.
    #[serde(flatten)]
    pub body: Macro,
    #[serde(default, skip_serializing_if = "is_default")]
    pub timing: Timing,
    /// The steps with the timing they were typed with, while `body` is spaced differently.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typed: Option<Vec<Step>>,
    /// Milliseconds between events while evenly spaced, if not the usual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<u32>,
    /// A colour to tell it apart by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// What is about ClickHub itself and not about the mouse. The window writes it, the tray reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub apps: Vec<AppRule>,
    /// Keep running in the tray when the window is closed.
    pub tray: bool,
    /// The user has been told that it does.
    pub told: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { apps: vec![], tray: true, told: false }
    }
}

#[derive(Serialize, Deserialize)]
struct Backup {
    #[serde(flatten)]
    dump: Dump,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profiles: Option<[ProfileId; SLOTS]>,
}

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The usual folder, or the one in `CLICKHUB_DATA` for trying things out.
    pub fn in_app_data() -> Result<Self> {
        if let Some(folder) = std::env::var_os("CLICKHUB_DATA") {
            return Ok(Self::new(folder.into()));
        }
        Ok(Self::new(dirs::data_dir().context("no app data folder")?.join("ClickHub")))
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    /// Where the icon of a program is kept.
    pub fn icon_file(&self, exe: &str) -> PathBuf {
        self.root.join("icons").join(format!("{exe}.png"))
    }

    pub fn load_settings(&self) -> Result<Settings> {
        let path = self.root.join("settings.json");
        if !path.exists() {
            return Ok(Settings::default());
        }
        serde_json::from_slice(&fs::read(&path)?).with_context(|| format!("could not read {}", path.display()))
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.replace("settings.json", &serde_json::to_vec_pretty(settings)?)
    }

    /// Write a file in one go, so a reader never sees half of it.
    fn replace(&self, name: &str, contents: &[u8]) -> Result<()> {
        fs::create_dir_all(&self.root)?;
        let tmp = self.root.join(format!("{name}.tmp"));
        fs::write(&tmp, contents)?;
        fs::rename(tmp, self.root.join(name))?;
        Ok(())
    }

    pub fn load_shelf(&self) -> Result<Shelf> {
        let path = self.root.join("profiles.json");
        if !path.exists() {
            return Ok(Shelf::default());
        }
        let shelf: Shelf =
            serde_json::from_slice(&fs::read(&path)?).with_context(|| format!("could not read {}", path.display()))?;
        ensure!(shelf.is_well_formed(), "could not read {}", path.display());
        Ok(shelf)
    }

    pub fn save_shelf(&self, shelf: &Shelf) -> Result<()> {
        self.replace("profiles.json", &serde_json::to_vec(shelf)?)
    }

    /// The lights chosen for the PC, if any were.
    pub fn load_pc(&self) -> Result<Option<pc::Saved>> {
        let path = self.root.join("pc.json");
        if !path.exists() {
            return Ok(None);
        }
        let saved: pc::Saved =
            serde_json::from_slice(&fs::read(&path)?).with_context(|| format!("could not read {}", path.display()))?;
        Ok(Some(saved.sound()))
    }

    pub fn save_pc(&self, saved: &pc::Saved) -> Result<()> {
        self.replace("pc.json", &serde_json::to_vec_pretty(saved)?)
    }

    pub fn load_macros(&self) -> Result<Vec<NamedMacro>> {
        let path = self.root.join("macros.json");
        if !path.exists() {
            return Ok(Vec::new());
        }
        serde_json::from_slice(&fs::read(&path)?)
            .with_context(|| format!("could not read {}", path.display()))
    }

    pub fn save_macros(&self, macros: &[NamedMacro]) -> Result<()> {
        self.replace("macros.json", &serde_json::to_vec_pretty(macros)?)
    }

    /// The keyboard's profiles, if there are any yet.
    pub fn load_keyboard(&self) -> Result<Option<Book>> {
        if let Some(book) = self.read::<Book>("keyboard-profiles.json")? {
            return Ok(Some(book.sound()));
        }
        // From before there were profiles.
        let (look, keys) = (self.read::<Look>("keyboard.json")?, self.read::<Vec<Change>>("keys.json")?);
        if look.is_none() && keys.is_none() {
            return Ok(None);
        }
        let keys = keys.unwrap_or_default().into_iter().map(|c| (c.key, c.does)).collect();
        let first = Profile { look: look.unwrap_or_default(), keys, ..Profile::default() };
        Ok(Some(Book::of(first).sound()))
    }

    pub fn save_keyboard(&self, book: &Book) -> Result<()> {
        self.replace("keyboard-profiles.json", &serde_json::to_vec(book)?)
    }

    fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let path = self.root.join(name);
        if !path.exists() {
            return Ok(None);
        }
        let found = serde_json::from_slice(&fs::read(&path)?).with_context(|| format!("could not read {}", path.display()))?;
        Ok(Some(found))
    }

    pub fn write_backup(&self, dump: &Dump) -> Result<PathBuf> {
        let dir = self.backup_dir();
        fs::create_dir_all(&dir)?;
        let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S%.3f");
        let path = dir.join(format!("{stamp}.json"));
        let profiles = self.load_shelf().ok().map(|s| s.mouse);
        fs::write(&path, serde_json::to_vec(&Backup { dump: dump.clone(), profiles })?)?;
        // Keep the newest ones, and always the very first: the state before this app.
        let all = self.backups();
        if all.len() > KEEP_BACKUPS {
            for old in &all[KEEP_BACKUPS - 1..all.len() - 1] {
                let _ = fs::remove_file(old);
            }
        }
        Ok(path)
    }

    /// A copy of the mouse from before the last swap of profiles. Those can be frequent, so they
    /// must not push the real backups out.
    pub fn write_swap_backup(&self, dump: &Dump) -> Result<()> {
        self.replace("before-last-swap.json", &serde_json::to_vec(dump)?)
    }

    /// Newest first.
    pub fn backups(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = fs::read_dir(self.backup_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort_unstable_by(|a, b| b.cmp(a));
        files
    }

    /// The mouse's memory, and which profiles that was if it is known.
    pub fn read_backup(&self, path: &Path) -> Result<(Dump, Option<[ProfileId; SLOTS]>)> {
        let backup: Backup = serde_json::from_slice(&fs::read(path)?).context("not a backup file")?;
        ensure!(backup.dump.is_well_formed(), "the backup file is damaged");
        Ok((backup.dump, backup.profiles))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_from_before_timing_still_load_and_stay_the_same() {
        let old = r#"[{"name":"A","steps":[{"Key":{"usage":4,"down":true}},{"Delay":30},{"Key":{"usage":4,"down":false}}],"repeat":"Once"}]"#;
        let macros: Vec<NamedMacro> = serde_json::from_str(old).unwrap();
        assert_eq!((macros[0].timing, &macros[0].typed), (Timing::Typed, &None));
        assert_eq!(serde_json::to_string(&macros).unwrap(), old);
        let even = NamedMacro { timing: Timing::Even, typed: Some(vec![Step::Delay(3)]), ..macros[0].clone() };
        let text = serde_json::to_string(&even).unwrap();
        assert_eq!(serde_json::from_str::<NamedMacro>(&text).unwrap(), even);
    }
}

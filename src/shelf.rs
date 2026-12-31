//! Profiles beyond the five that the mouse has room for.
//!
//! Every profile has a number that never changes. Five of them are on the mouse, the rest wait in a
//! file on the PC. Using one that waits puts it on the mouse, and the one used longest ago takes
//! its place on the PC. Memory wears out a little with every write, so that only happens when the
//! wanted profile is not on the mouse already.

use crate::macros::Macro;
use crate::onboard::{Binding, Config, MacroId, SLOTS, Slot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A profile's number, from 0. The first five are what the mouse came with.
pub type ProfileId = usize;

/// More than this would not fit in the window, and nobody finds their way in more either.
pub const MAX_PROFILES: usize = 20;

/// A profile with everything it needs, so it makes sense without the mouse or the library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    pub slot: Slot,
    pub macros: BTreeMap<MacroId, Macro>,
}

impl Stored {
    pub fn new(slot: &Slot, library: &BTreeMap<MacroId, Macro>) -> Self {
        let used = slot.buttons.iter().flatten().filter_map(|b| match b {
            Binding::Macro(id) => library.get_key_value(id).map(|(k, m)| (*k, m.clone())),
            _ => None,
        });
        Self { slot: slot.clone(), macros: used.collect() }
    }

    /// The profile with its macros numbered the way `library` does. `add` finds or makes a number.
    pub fn unpack(self, mut add: impl FnMut(&Macro) -> MacroId) -> Slot {
        let ids: BTreeMap<MacroId, MacroId> = self.macros.iter().map(|(id, m)| (*id, add(m))).collect();
        let mut slot = self.slot;
        for b in slot.buttons.iter_mut().flatten() {
            if let Binding::Macro(id) = b {
                *b = ids.get(id).map_or(Binding::Disabled, |id| Binding::Macro(*id));
            }
        }
        slot
    }

    /// Put it in a slot of `config`, along with its macros.
    pub fn place(self, config: &mut Config, slot: usize) {
        let macros = &mut config.macros;
        config.slots[slot] = self.unpack(|m| {
            if let Some((id, _)) = macros.iter().find(|(_, known)| *known == m) {
                return *id;
            }
            let id = macros.keys().last().map_or(0, |k| k + 1);
            macros.insert(id, m.clone());
            id
        });
    }

    /// Whether both set the mouse up the same way.
    fn same_as(&self, other: &Stored) -> bool {
        let button = |s: &Stored, b: &Binding| match b {
            Binding::Macro(id) => Err(s.macros.get(id).cloned()),
            other => Ok(other.clone()),
        };
        let buttons = |s: &Stored| s.slot.buttons.iter().flatten().map(|b| button(s, b)).collect::<Vec<_>>();
        self.slot.same_settings(&other.slot) && buttons(self) == buttons(other)
    }
}

/// A swap that was begun. While this is in the file it is not known whether the mouse got it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub slot: usize,
    pub id: ProfileId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shelf {
    /// Which profile is in each slot of the mouse.
    pub mouse: [ProfileId; SLOTS],
    /// The profiles that wait on the PC.
    pub stored: BTreeMap<ProfileId, Stored>,
    /// When each was last used, in seconds. Only the order matters.
    pub used: BTreeMap<ProfileId, u64>,
    pub pending: Option<Pending>,
}

impl Default for Shelf {
    fn default() -> Self {
        Self { mouse: std::array::from_fn(|i| i), stored: BTreeMap::new(), used: BTreeMap::new(), pending: None }
    }
}

impl Shelf {
    pub fn is_well_formed(&self) -> bool {
        let mut ids: Vec<ProfileId> = self.mouse.to_vec();
        ids.sort_unstable();
        ids.dedup();
        ids.len() == SLOTS && self.stored.values().all(|s| s.slot.is_well_formed())
    }

    pub fn slot_of(&self, id: ProfileId) -> Option<usize> {
        self.mouse.iter().position(|m| *m == id)
    }

    pub fn mark_used(&mut self, id: ProfileId) {
        self.used.insert(id, now());
    }

    /// Finish what was begun, judging by what is on the mouse now.
    pub fn settle(&mut self, config: &Config) -> bool {
        let Some(Pending { slot, id }) = self.pending.take() else { return false };
        let there = Stored::new(&config.slots[slot], &config.macros);
        if self.stored.get(&id).is_some_and(|wanted| wanted.same_as(&there)) {
            self.stored.remove(&id);
            self.mouse[slot] = id;
        } else {
            // It never arrived, so the profile that was to make room is still on the mouse.
            self.stored.remove(&self.mouse[slot].clone());
        }
        true
    }

    /// After a backup was put on the mouse: `before` is what was there, `ids` the profiles that the
    /// backup is of. Profiles that are not in it go to the PC instead of getting lost.
    pub fn after_restore(&mut self, before: &Config, ids: Option<[ProfileId; SLOTS]>) {
        // A backup that does not say is from when there were only the first five.
        let ids = ids.unwrap_or(Shelf::default().mouse);
        for (slot, id) in ids.into_iter().enumerate() {
            let now = self.mouse[slot];
            if now != id && !ids.contains(&now) {
                self.stored.insert(now, Stored::new(&before.slots[slot], &before.macros));
            }
        }
        let mut mouse = ids;
        for id in &mut mouse {
            if self.stored.contains_key(id) {
                // A newer version waits on the PC. Both are kept, so this one needs a number.
                *id = free_id(self.stored.keys().chain(&ids).copied());
            }
        }
        self.mouse = mouse;
    }
}

/// The slot to give up for another profile: of those that can go, the one used longest ago.
pub fn oldest(mouse: &[ProfileId; SLOTS], used: &BTreeMap<ProfileId, u64>, can_go: impl Fn(usize) -> bool) -> Option<usize> {
    // Among those never used, the last slot goes first.
    (0..SLOTS).rev().filter(|s| can_go(*s)).min_by_key(|s| used.get(&mouse[*s]).copied().unwrap_or(0))
}

/// The lowest number that is not taken.
pub fn free_id(taken: impl Iterator<Item = ProfileId>) -> ProfileId {
    let taken: Vec<ProfileId> = taken.collect();
    (0..).find(|id| !taken.contains(id)).expect("numbers do not run out")
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_one_used_longest_ago_makes_room() {
        let mouse = [0, 1, 2, 7, 4];
        let none = BTreeMap::new();
        assert_eq!(oldest(&mouse, &none, |_| true), Some(4));
        assert_eq!(oldest(&mouse, &none, |s| s != 4), Some(3));
        let used = BTreeMap::from([(4, 50), (7, 40), (2, 10), (1, 30), (0, 20)]);
        assert_eq!(oldest(&mouse, &used, |_| true), Some(2));
        assert_eq!(oldest(&mouse, &used, |s| s != 2), Some(0));
        assert_eq!(oldest(&mouse, &used, |_| false), None);
    }

    #[test]
    fn numbers_are_filled_up() {
        assert_eq!(free_id([0, 1, 3].into_iter()), 2);
        assert_eq!(free_id([].into_iter()), 0);
        assert!(Shelf::default().is_well_formed());
        assert!(!Shelf { mouse: [0, 1, 2, 3, 3], ..Default::default() }.is_well_formed());
    }
}

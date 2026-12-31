//! Which profiles the mouse and the keyboard should use for the app in front.

use crate::board;
use crate::onboard::Status;
use crate::shelf::ProfileId;
use serde::{Deserialize, Serialize};

/// A program that has its own profile, of the mouse, the keyboard or both.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRule {
    /// The program's file name in lower case, such as `game.exe`. Folders change with updates.
    pub exe: String,
    pub name: String,
    /// The mouse's profile. It is called slot in the file from when there were only five.
    #[serde(rename = "slot", default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
    /// And the keyboard's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<board::ProfileId>,
}

/// The mouse's profile for an app. Without one the mouse stays as it is.
pub fn profile_for(rules: &[AppRule], exe: &str) -> Option<ProfileId> {
    rules.iter().find(|r| r.exe == exe)?.profile
}

/// The same for the keyboard.
pub fn keyboard_for(rules: &[AppRule], exe: &str) -> Option<board::ProfileId> {
    rules.iter().find(|r| r.exe == exe)?.keyboard
}

/// Whether the mouse has to be switched to be on the slot `wanted`. While G HUB is in control, profiles
/// are not ClickHub's to switch.
pub fn has_to_switch(wanted: usize, status: Status) -> bool {
    status.onboard && status.active_slot.is_some_and(|slot| slot != wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_apps_with_a_profile_switch() {
        // As it was written before the keyboard had profiles.
        let rules: Vec<AppRule> =
            serde_json::from_str(r#"[{"exe":"game.exe","name":"Game","slot":3},{"exe":"chat.exe","name":"Chat","keyboard":2}]"#).unwrap();
        assert_eq!((profile_for(&rules, "game.exe"), keyboard_for(&rules, "game.exe")), (Some(3), None));
        assert_eq!((profile_for(&rules, "chat.exe"), keyboard_for(&rules, "chat.exe")), (None, Some(2)));
        assert_eq!(profile_for(&rules, "other.exe"), None);
        let on = |slot| Status { onboard: true, active_slot: Some(slot), dpi: 800 };
        assert!(has_to_switch(3, on(1)));
        assert!(!has_to_switch(3, on(3)));
        assert!(!has_to_switch(3, Status { onboard: false, active_slot: None, dpi: 800 }));
    }
}

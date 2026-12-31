//! The app's behaviour without its window, against a fake mouse.
mod common;

use clickhub::capture::KeyEvent;
use clickhub::macros::{MAX_BYTES, Macro, Repeat, Step};
use clickhub::onboard::*;
use clickhub::score::{Key, Part};
use clickhub::state::{Action, State, Target};
use clickhub::store::{NamedMacro, Store, Timing};
use common::{FakeMouse, dump, rom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Rig {
    app: State,
    mouse: FakeMouse,
    dir: PathBuf,
}

impl Rig {
    fn with(test: &str, prepare: impl FnOnce(&FakeMouse, &Store)) -> Self {
        let dir = std::env::temp_dir().join(format!("clickhub-state-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mouse = FakeMouse::new();
        let store = Store::new(dir.clone());
        prepare(&mouse, &store);
        let plug = mouse.clone();
        let app = State::new(Box::new(move || Ok(Box::new(plug.clone()))), store, || {});
        let mut rig = Self { app, mouse, dir };
        rig.wait("the mouse to load", |a| a.config().is_some() && a.connected());
        rig
    }

    fn new(test: &str) -> Self {
        Self::with(test, |_, _| {})
    }

    fn wait(&mut self, what: &str, ready: impl Fn(&State) -> bool) {
        let start = Instant::now();
        loop {
            self.app.handle_events();
            if ready(&self.app) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn save(&mut self) {
        self.app.save();
        self.wait("save", |a| !a.is_dirty() && !a.busy());
    }

    fn on_mouse(&self) -> Config {
        decode(&self.mouse.state.lock().unwrap().dump, &rom()).config
    }

    fn text(&self) -> String {
        self.app.advice(false).text
    }

    fn named(&self, name: &str) -> MacroId {
        let ids = self.app.config().unwrap().macros.keys();
        ids.copied().find(|id| self.app.sheet(*id).name == name).expect(name)
    }

    fn stored(&self) -> Vec<NamedMacro> {
        Store::new(self.dir.clone()).load_macros().unwrap()
    }

    fn type_keys(&mut self, keys: &[(u8, bool, u64)]) {
        let start = Instant::now();
        for (usage, down, ms) in keys {
            let at = start + Duration::from_millis(*ms);
            self.app.on_key(KeyEvent { key: Key::Key(*usage), down: *down, at });
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn a_down() -> Step {
    Step::Key { usage: 4, down: true }
}

fn a_up() -> Step {
    Step::Key { usage: 4, down: false }
}

#[test]
fn opens_on_the_profile_g_hub_uses_with_nothing_to_save() {
    let rig = Rig::new("opens");
    assert_eq!(rig.app.current(), 1);
    assert_eq!(rig.app.slot().display_name(1), "Default");
    assert!(!rig.app.is_dirty());
    let advice = rig.app.advice(false);
    assert_eq!((advice.action, advice.ready, advice.undo), (Some(Action::TakeOver), true, false));
}

#[test]
fn saving_writes_the_mouse_and_keeps_a_backup() {
    let mut rig = Rig::new("save");
    rig.app.assign(0, 3, Binding::Key { mods: 1, usage: 0x2b });
    let advice = rig.app.advice(false);
    // Both things that need doing can be reached.
    assert_eq!((advice.action, advice.ready, advice.undo, advice.take_over), (Some(Action::Save), true, true, true));
    assert_eq!(advice.text, "Default: rear thumb");
    rig.save();
    assert_eq!(rig.on_mouse().slots[1].buttons[0][3], Binding::Key { mods: 1, usage: 0x2b });
    assert_eq!(rig.app.store.backups().len(), 1);
}

#[test]
fn only_real_differences_count() {
    let mut rig = Rig::new("differences");
    let before = rig.app.slot().buttons[0][3].clone();
    rig.app.assign(0, 3, Binding::Disabled);
    assert!(rig.app.is_dirty());
    rig.app.assign(0, 3, before);
    assert!(!rig.app.is_dirty());
    let name = rig.app.slot().display_name(1);
    rig.app.rename_slot(&name);
    assert!(!rig.app.is_dirty(), "showing a placeholder name must not store it");
    // Macros that are on no button are not on the mouse.
    let id = rig.app.new_macro();
    rig.app.rekey(id, |s| Some(s.append(&[(Key::Key(4), 0, 50)], None)));
    assert!(!rig.app.is_dirty());
}

#[test]
fn changes_are_listed_shortly() {
    let mut rig = Rig::new("list");
    for button in [3, 4, 5, 8] {
        rig.app.assign(0, button, Binding::Disabled);
    }
    rig.app.toggle_cycling();
    assert_eq!(rig.app.changes(), ["Default: cycling, rear thumb and 3 more"]);
    let id = rig.named("Empty macro");
    rig.app.assign(0, 3, Binding::Macro(id));
    rig.app.rekey(id, |s| Some(s.append(&[(Key::Key(4), 0, 50)], None)));
    assert_eq!(rig.app.changes()[1], "Empty macro");
}

#[test]
fn no_saving_without_a_left_click() {
    let mut rig = Rig::new("left-click");
    rig.app.assign(0, 0, Binding::Disabled);
    let advice = rig.app.advice(false);
    assert_eq!((advice.action, advice.ready, advice.undo), (Some(Action::Save), false, true));
    assert_eq!(advice.text, "Default has no left click. Put it on a button and you can save.");
    rig.app.save();
    assert!(!rig.app.busy());
    assert_eq!(rig.mouse.state.lock().unwrap().dump, dump());
    rig.app.undo();
    assert!(!rig.app.is_dirty());
}

#[test]
fn one_profile_stays_in_the_cycle_and_names_are_short() {
    let mut rig = Rig::new("cycle");
    for i in 0..SLOTS {
        rig.app.show_profile(i);
        if rig.app.slot().enabled {
            rig.app.toggle_cycling();
        }
    }
    assert_eq!(rig.app.config().unwrap().slots.iter().filter(|s| s.enabled).count(), 1);
    rig.app.show_profile(2);
    rig.app.rename_slot(&"x".repeat(40));
    assert_eq!(rig.app.slot().name.len(), MAX_NAME);
    rig.app.show_profile(0);
    rig.app.reset_slot();
    assert_eq!(rig.app.slot().dpi, [1200, 2400, 3200, 6400]);
}

#[test]
fn speeds_keep_their_roles_when_one_is_removed() {
    let mut rig = Rig::new("speeds");
    assert_eq!(rig.app.slot().dpi, [1200, 2400, 3200]);
    rig.app.set_start_speed(2);
    rig.app.set_shift_speed(0);
    rig.app.add_dpi();
    assert_eq!(rig.app.slot().dpi, [1200, 2400, 3200, 6400]);
    rig.app.remove_dpi(1);
    let slot = rig.app.slot();
    assert_eq!((slot.dpi.as_slice(), slot.default_dpi, slot.shift_dpi), (&[1200, 3200, 6400][..], 1, 0));
    rig.app.set_dpi(0, 1270.0);
    rig.app.set_interval(2);
    rig.save();
    let slot = &rig.on_mouse().slots[1];
    assert_eq!((slot.dpi.as_slice(), slot.interval_ms), (&[1250, 3200, 6400][..], 2));
    for _ in 0..5 {
        rig.app.remove_dpi(0);
    }
    assert_eq!(rig.app.slot().dpi.len(), 1);
}

#[test]
fn lights_change_together_or_alone_and_unknown_effects_are_kept() {
    let mut rig = Rig::with("lights", |mouse, _| {
        let mut s = mouse.state.lock().unwrap();
        // The logo is stored first. 0x04 is an effect this app does not know.
        let slot = &mut s.dump.sectors[2];
        slot[208..219].copy_from_slice(&[4, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
        seal(slot);
    });
    assert_eq!(rig.app.slot().lights[1].effect, Effect::Other(4));
    rig.app.match_lights(1);
    assert_ne!(rig.app.slot().lights[0].effect, Effect::Other(4), "it could not be written");
    rig.app.undo();
    rig.app.edit_light(0, false, |l| {
        l.effect = Effect::Fixed;
        l.color = [255, 110, 0];
    });
    rig.save();
    let raw = rig.mouse.state.lock().unwrap().dump.sectors[2].clone();
    assert_eq!(raw[208..219], [4, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
    rig.app.match_lights(0);
    rig.save();
    let lights = rig.on_mouse().slots[1].lights;
    assert!(lights.iter().all(|l| l.effect == Effect::Fixed && l.color == [255, 110, 0]));
}

#[test]
fn actions_from_other_software_are_shown_and_kept() {
    let mut rig = Rig::with("raw", |mouse, _| {
        let mut s = mouse.state.lock().unwrap();
        let slot = &mut s.dump.sectors[2];
        slot[32 + 4 * 5..][..4].copy_from_slice(&[0x80, 0x05, 0x01, 0x02]);
        seal(slot);
    });
    let raw = rig.app.slot().buttons[0][5].clone();
    assert_eq!(raw, Binding::Raw([0x80, 0x05, 0x01, 0x02]));
    assert_eq!(rig.app.action_name(&raw), "Unknown action");
    assert!(rig.app.action_details(&raw).contains("80 05 01 02"));
    rig.app.set_interval(4);
    rig.save();
    assert_eq!(rig.on_mouse().slots[1].buttons[0][5], raw);
}

#[test]
fn edits_survive_unplugging() {
    let mut rig = Rig::new("unplug");
    rig.app.use_profile();
    rig.wait("on-board mode", |a| !a.g_hub_in_control());
    assert_eq!(rig.mouse.state.lock().unwrap().slot, 2);
    assert_eq!(rig.app.profile_in_use(), Some(1));
    assert_eq!(rig.text(), "Saved on the mouse.");
    rig.app.set_interval(4);
    rig.mouse.state.lock().unwrap().unplugged = true;
    rig.wait("the unplugging", |a| !a.connected());
    let advice = rig.app.advice(false);
    assert_eq!((advice.action, advice.ready, advice.undo), (Some(Action::Save), false, true));
    assert!(advice.text.contains("unplugged"));
    rig.mouse.state.lock().unwrap().unplugged = false;
    rig.wait("the mouse to come back", |a| a.connected());
    assert_eq!(rig.app.slot().interval_ms, 4);
    assert!(rig.app.is_dirty());
}

#[test]
fn restoring_replaces_edits() {
    let mut rig = Rig::new("restore");
    rig.app.reset_slot();
    rig.save();
    let oldest = rig.app.store.backups().pop().unwrap();
    rig.app.set_interval(8);
    rig.app.restore(oldest);
    rig.wait("restore", |a| !a.busy());
    assert!(!rig.app.is_dirty());
    assert_eq!(rig.mouse.state.lock().unwrap().dump, dump());
    assert_eq!(rig.app.slot().dpi, [1200, 2400, 3200]);
}

#[test]
fn a_failed_save_says_so_and_keeps_the_edits() {
    let mut rig = Rig::new("failed");
    rig.mouse.state.lock().unwrap().drop_writes = true;
    rig.app.set_interval(4);
    rig.app.save();
    rig.wait("the failure", |a| !a.busy());
    assert!(rig.text().contains("Saving stopped part-way"), "{}", rig.text());
    assert!(rig.app.is_dirty() && rig.app.advice(false).ready);
}

#[test]
fn macros_found_on_the_mouse_join_the_library() {
    let mut rig = Rig::new("library");
    let id = rig.named("Ctrl + Tab");
    rig.app.assign(0, 3, Binding::Macro(id));
    rig.save();
    let mouse = rig.on_mouse();
    let Binding::Macro(on_mouse) = mouse.slots[1].buttons[0][3] else { panic!() };
    assert_eq!(mouse.macros[&on_mouse].describe(), "Ctrl + Tab");
    let id = rig.app.new_macro();
    rig.app.rename_macro(id, "Mine");
    rig.app.store_library();
    assert!(rig.stored().iter().any(|m| m.name == "Mine" && m.body == Macro::default()));
}

#[test]
fn moving_a_macro_gives_the_old_button_its_factory_action_back() {
    let mut rig = Rig::new("move");
    let id = rig.named("Ctrl + W");
    rig.app.move_macro(id, None, Some(5));
    assert_eq!(rig.app.uses_of(id), [(1, 0, 5)]);
    rig.app.move_macro(id, Some((0, 5)), Some(6));
    assert_eq!(rig.app.uses_of(id), [(1, 0, 6)]);
    assert_eq!(rig.app.slot().buttons[0][5], rig.app.factory().buttons[0][5]);
    rig.app.delete_macro(id);
    assert_eq!(rig.app.slot().buttons[0][6], Binding::Disabled);
}

#[test]
fn timing_can_be_changed_and_changed_back() {
    let old = vec![a_down(), Step::Delay(70), a_up(), Step::Delay(9)];
    let body = Macro { steps: old.clone(), repeat: Repeat::WhileHeld };
    let named = NamedMacro { name: "Old".into(), body, ..Default::default() };
    let mut rig = Rig::with("timing", |_, store| store.save_macros(&[named]).unwrap());
    let id = rig.named("Old");
    rig.app.set_timing(id, Timing::Fast);
    assert_eq!(rig.app.body(id).steps, [a_down(), a_up(), Step::Delay(9)]);
    rig.app.set_timing(id, Timing::Even);
    assert_eq!(rig.app.body(id).steps, [a_down(), Step::Delay(50), a_up(), Step::Delay(9)]);
    rig.app.store_library();
    // The typed timing is on the PC, also after a restart.
    let again = Rig::with("timing-again", |_, store| store.save_macros(&rig.stored()).unwrap());
    let mut app = again;
    let id = app.named("Old");
    app.app.set_timing(id, Timing::Typed);
    assert_eq!(app.app.body(id).steps, old);
}

#[test]
fn edits_keep_the_chosen_spacing_until_times_are_set_by_hand() {
    let mut rig = Rig::new("spacing");
    let id = rig.app.new_macro();
    rig.app.add_phrase(id, "ab", None).unwrap();
    rig.app.set_timing(id, Timing::Fast);
    rig.app.rekey(id, |s| Some(s.append(&[(Key::Mouse(1), 0, 50)], None)));
    assert_eq!(rig.app.sheet(id).timing, Timing::Fast);
    assert!(!rig.app.body(id).steps.iter().any(|s| matches!(s, Step::Delay(_))));
    // What is drawn is evenly spaced; dragging starts from there.
    let drawn = rig.app.score(id);
    assert_eq!(drawn.read().notes[1].a, 100);
    rig.app.retime(id, drawn.drag(2, Part::Whole, 25));
    assert_eq!(rig.app.sheet(id).timing, Timing::Typed);
    assert_eq!(rig.app.score(id).read().notes[1].a, 125);
}

#[test]
fn undo_brings_back_a_macro_with_its_timing() {
    let mut rig = Rig::new("undo-macro");
    let id = rig.named("Ctrl + W");
    rig.app.move_macro(id, None, Some(5));
    rig.save();
    let (body, sheet) = (rig.app.body(id).clone(), rig.app.sheet(id).clone());
    rig.app.set_timing(id, Timing::Even);
    rig.app.rekey(id, |s| Some(s.append(&[(Key::Key(4), 0, 50)], None)));
    assert!(rig.app.is_dirty());
    rig.app.undo();
    assert_eq!((rig.app.body(id), rig.app.sheet(id)), (&body, &sheet));
}

#[test]
fn macros_that_are_too_long_block_saving() {
    let mut rig = Rig::new("long");
    let id = rig.app.new_macro();
    rig.app.move_macro(id, None, Some(5));
    rig.app.add_phrase(id, "nineteen characters", None).unwrap();
    assert!(rig.app.size_warning(id).unwrap().starts_with("Nearly full"));
    rig.app.add_phrase(id, " and then some", None).unwrap();
    assert!(rig.app.body(id).encode().len() > MAX_BYTES);
    assert!(rig.app.size_warning(id).unwrap().starts_with("Too long"));
    let advice = rig.app.advice(false);
    assert!(!advice.ready && advice.text.contains("too long"), "{}", advice.text);
    rig.app.save();
    assert!(!rig.app.busy());
    rig.app.set_timing(id, Timing::Fast);
    rig.save();
    assert_eq!(rig.app.add_phrase(id, "caf\u{e9}", None), Err('\u{e9}'));
}

#[test]
fn recording_a_macro_keeps_the_rhythm_and_releases_everything() {
    let mut rig = Rig::new("record");
    let id = rig.app.new_macro();
    rig.app.start_recording(Target::Macro(id));
    rig.type_keys(&[(4, true, 500), (4, false, 580)]);
    rig.app.stop_recording();
    assert_eq!(rig.app.body(id).steps, [a_down(), Step::Delay(80), a_up()]);
    // Recording more goes on after a short pause, and a key still held is let go.
    rig.app.start_recording(Target::Macro(id));
    rig.type_keys(&[(5, true, 0)]);
    rig.app.stop_recording();
    let steps = &rig.app.body(id).steps;
    assert_eq!(steps[3..5], [Step::Delay(40), Step::Key { usage: 5, down: true }]);
    assert_eq!(steps.last(), Some(&Step::Key { usage: 5, down: false }));
}

#[test]
fn recording_a_shortcut_assigns_it() {
    let mut rig = Rig::new("shortcut");
    rig.app.start_recording(Target::Shortcut { layer: 1, button: 4 });
    rig.type_keys(&[(0xe0, true, 0), (0x17, true, 10), (0x17, false, 20)]);
    assert!(rig.app.recording().is_some());
    rig.type_keys(&[(0xe0, false, 30)]);
    assert!(rig.app.recording().is_none());
    assert_eq!(rig.app.slot().buttons[1][4], Binding::Key { mods: 1, usage: 0x17 });
    assert!(rig.app.advice(true).text.contains("front thumb"));
    rig.app.undo();
    rig.app.use_profile();
    rig.wait("on-board mode", |a| !a.g_hub_in_control());
    assert!(rig.app.advice(true).text.contains("out of reach"));
}

#[test]
fn a_damaged_macro_file_is_not_overwritten() {
    let mut rig = Rig::with("damaged", |_, store| {
        store.save_macros(&[]).unwrap();
        std::fs::write(store.backup_dir().with_file_name("macros.json"), "not json").unwrap();
    });
    assert!(rig.text().contains("could not read"), "{}", rig.text());
    rig.app.new_macro();
    rig.app.store_library();
    assert_eq!(std::fs::read_to_string(rig.dir.join("macros.json")).unwrap(), "not json");
}

#[test]
fn a_macro_in_two_parts_reaches_the_mouse() {
    let mut rig = Rig::new("two-parts");
    let id = rig.app.new_macro();
    rig.app.move_macro(id, None, Some(5));
    rig.app.add_keys(id, &[(Key::Key(4), 0, 50)], None, false);
    rig.app.set_repeat(id, Repeat::Toggle);
    rig.app.split_in_two(id);
    assert!(rig.app.is_sequence(id));
    // Recording can grow either part.
    rig.app.record_part(Target::Macro(id), Some(1));
    rig.type_keys(&[(5, true, 0), (5, false, 80)]);
    rig.app.stop_recording();
    rig.app.record_part(Target::Macro(id), Some(0));
    rig.type_keys(&[(6, true, 0), (6, false, 30)]);
    rig.app.stop_recording();
    let key = |usage, down| Step::Key { usage, down };
    let steps = vec![
        a_down(), Step::Delay(50), a_up(), Step::Delay(40), key(6, true), Step::Delay(30), key(6, false),
        Step::WaitRelease, key(5, true), Step::Delay(80), key(5, false),
    ];
    assert_eq!(rig.app.body(id), &Macro { steps: steps.clone(), repeat: Repeat::Once });
    rig.save();
    assert!(rig.on_mouse().macros.values().any(|m| m.steps == steps));
    // Going back to repeating joins the parts.
    rig.app.set_repeat(id, Repeat::WhileHeld);
    assert!(!rig.app.body(id).steps.contains(&Step::WaitRelease));
    assert!(!rig.app.is_sequence(id));
}

#[test]
fn clicks_are_recorded_like_keys_but_not_into_shortcuts() {
    let mut rig = Rig::new("clicks");
    let id = rig.app.new_macro();
    rig.app.start_recording(Target::Macro(id));
    let start = Instant::now();
    let event = |key, down, ms| KeyEvent { key, down, at: start + Duration::from_millis(ms) };
    for (key, down, ms) in [(Key::Key(0xe0), true, 0), (Key::Mouse(1), true, 40), (Key::Mouse(1), false, 110)] {
        rig.app.on_key(event(key, down, ms));
    }
    rig.app.stop_recording();
    let body = rig.app.body(id).clone();
    let mouse = |down| Step::Mouse { buttons: 1, down };
    let ctrl = |down| Step::Key { usage: 0xe0, down };
    assert_eq!(body.steps[..5], [ctrl(true), Step::Delay(40), mouse(true), Step::Delay(70), mouse(false)]);
    assert_eq!(body.steps.last(), Some(&ctrl(false)));
    assert_eq!(body.describe(), "Ctrl + Left click");
    let before = rig.app.slot().buttons[0][3].clone();
    rig.app.start_recording(Target::Shortcut { layer: 0, button: 3 });
    rig.app.on_key(event(Key::Mouse(1), true, 0));
    rig.app.on_key(event(Key::Mouse(1), false, 10));
    assert!(rig.app.recording().is_some());
    assert_eq!(rig.app.slot().buttons[0][3], before);
}

#[test]
fn spacing_pause_and_color_are_kept_on_the_pc() {
    let mut rig = Rig::new("gaps");
    let id = rig.app.new_macro();
    rig.app.rename_macro(id, "Mine");
    rig.app.add_phrase(id, "ab", None).unwrap();
    rig.app.set_timing(id, Timing::Even);
    rig.app.set_beat(id, 20);
    assert_eq!(rig.app.score(id).read().end, 60);
    rig.app.set_rest(id, 300);
    // The pause after the last key belongs to the macro however it is spaced.
    for timing in [Timing::Fast, Timing::Typed, Timing::Even] {
        rig.app.set_timing(id, timing);
        assert_eq!(rig.app.body(id).steps.last(), Some(&Step::Delay(300)), "{timing:?}");
    }
    rig.app.set_color(id, Some([1, 2, 3]));
    rig.app.store_library();
    let again = Rig::with("gaps-again", |_, store| store.save_macros(&rig.stored()).unwrap());
    let sheet = again.app.sheet(again.named("Mine"));
    assert_eq!((sheet.beat, sheet.color, sheet.timing), (20, Some([1, 2, 3]), Timing::Even));
    // Something added after a pause waits for it, even in a macro that plays without gaps.
    rig.app.set_timing(id, Timing::Fast);
    rig.app.add_keys(id, &[(Key::Mouse(2), 0, 50)], None, false);
    assert!(rig.app.body(id).steps.contains(&Step::Delay(300)));
    assert_eq!(rig.app.sheet(id).timing, Timing::Typed);
}

#[test]
fn opening_an_app_waits_for_the_run_box_and_fits_if_it_can() {
    let mut rig = Rig::new("apps");
    let id = rig.app.new_macro();
    rig.app.set_timing(id, Timing::Fast);
    rig.app.add_app(id, " Spotify ", None).unwrap();
    assert!(rig.app.body(id).steps.iter().any(|s| matches!(s, Step::Delay(ms) if *ms >= 300)));
    assert_eq!(rig.app.body(id).describe(), "Win + R + S + 7 more");
    rig.app.clear_macro(id);
    rig.app.add_app(id, "www.youtube.com/feed", None).unwrap();
    let size = rig.app.body(id).encode().len();
    assert!(size <= MAX_BYTES, "{size}");
    assert!(rig.app.score(id).still_down().is_empty());
    assert_eq!(rig.app.add_app(id, "caf\u{e9}", None), Err('\u{e9}'));
}

#[test]
fn one_macro_can_be_copied_into_another() {
    let mut rig = Rig::new("copy");
    let (from, to) = (rig.named("Ctrl + W"), rig.app.new_macro());
    rig.app.add_keys(to, &[(Key::Key(4), 0, 50)], None, false);
    rig.app.add_macro(to, from, None);
    assert_eq!(rig.app.body(to).describe(), "A + Ctrl + W");
    // One that waits for the button cannot be played inside another.
    rig.app.split_in_two(from);
    assert_eq!(rig.app.add_macro(to, from, None), None);
}

#[test]
fn settings_are_kept_and_an_app_has_one_profile() {
    let mut rig = Rig::new("settings");
    assert!(rig.app.settings().tray && rig.app.settings().apps.is_empty());
    rig.app.set_app("Game.EXE", "Game", Some(2));
    rig.app.set_app("chat.exe", "Chat", Some(0));
    rig.app.set_app("game.exe", "Game", Some(4));
    rig.app.set_tray(false);
    assert!(rig.app.tell_about_tray() && !rig.app.tell_about_tray());
    let stored = rig.app.store.load_settings().unwrap();
    let rules: Vec<_> = stored.apps.iter().map(|r| (r.exe.as_str(), r.profile)).collect();
    assert_eq!(rules, [("chat.exe", Some(0)), ("game.exe", Some(4))]);
    assert!(!stored.tray && stored.told);
    rig.app.remove_app("chat.exe");
    assert_eq!(rig.app.store.load_settings().unwrap().apps.len(), 1);
}

#[test]
fn damaged_settings_are_not_overwritten() {
    let mut rig = Rig::with("bad-settings", |_, store| {
        store.save_macros(&[]).unwrap();
        std::fs::write(store.backup_dir().with_file_name("settings.json"), "{").unwrap();
    });
    assert!(rig.text().contains("could not read"), "{}", rig.text());
    rig.app.set_app("game.exe", "Game", Some(2));
    assert_eq!(std::fs::read_to_string(rig.dir.join("settings.json")).unwrap(), "{");
}

#[test]
fn the_tray_switches_only_for_apps_with_a_profile() {
    use clickhub::worker::Opener;
    let dir = std::env::temp_dir().join(format!("clickhub-tray-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::new(dir.clone());
    let mouse = FakeMouse::new();
    let opened = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (plug, count) = (mouse.clone(), opened.clone());
    let mut open: Opener = Box::new(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(Box::new(plug.clone()))
    });
    let rule = |exe: &str, profile| clickhub::switcher::AppRule { exe: exe.into(), name: exe.into(), profile: Some(profile), keyboard: None };
    let apps = vec![rule("game.exe", 3), rule("chat.exe", 0)];
    store.save_settings(&clickhub::store::Settings { apps, ..Default::default() }).unwrap();
    let mut front = |app: &str| clickhub::tray::adjust(app, &mut open, &store);
    let slot = || mouse.state.lock().unwrap().slot;

    // G HUB keeps the mouse if it has it.
    front("game.exe").unwrap();
    assert_eq!((slot(), mouse.state.lock().unwrap().mode), (0, 2));
    {
        let mut m = mouse.state.lock().unwrap();
        (m.mode, m.slot) = (1, 2);
    }
    assert_eq!(front("game.exe").unwrap().map(|(id, _)| id), Some(3));
    assert_eq!(slot(), 4);
    assert_eq!(front("game.exe").unwrap(), None, "it was there already");
    // Another app leaves it there, without even opening the mouse.
    let before = opened.load(std::sync::atomic::Ordering::Relaxed);
    front("notepad.exe").unwrap();
    assert_eq!((slot(), opened.load(std::sync::atomic::Ordering::Relaxed)), (4, before));
    front("chat.exe").unwrap();
    assert_eq!(slot(), 1);
    // Unplugged is an error, so that the tray tries again.
    mouse.state.lock().unwrap().unplugged = true;
    assert!(front("game.exe").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_tray_tells_of_what_the_mouses_buttons_change() {
    use clickhub::notice::{Notice, On};
    use std::sync::mpsc::channel;
    let dir = std::env::temp_dir().join(format!("clickhub-speeds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::new(dir.clone());
    // The third slot has a profile that came from the PC, with the seventh color.
    store.save_shelf(&clickhub::shelf::Shelf { mouse: [0, 1, 6, 3, 4], ..Default::default() }).unwrap();
    let mouse = FakeMouse::new();
    let listed = clickhub::onboard::decode(&dump(), &rom()).config.slots[2].dpi.clone();
    let (plug, (plugged, arrivals), (tell, speeds)) = (mouse.clone(), channel(), channel());
    let open = Box::new(move || Ok(Box::new(plug.clone()) as Box<_>));
    let waiting = std::thread::spawn(move || clickhub::tray::wait_for_presses(open, &store, &arrivals, &tell));
    let next = || speeds.recv_timeout(Duration::from_secs(5)).ok();
    let quiet = || speeds.recv_timeout(Duration::from_millis(100)).is_err();

    // G HUB has the mouse, so what its profiles say means nothing.
    mouse.press_speed(800);
    assert!(quiet());
    {
        let mut m = mouse.state.lock().unwrap();
        (m.mode, m.slot) = (1, 3);
        // Some other news.
        m.told.push_back(clickhub::hidpp::Told { feature_index: 12, event: 2 });
    }
    assert!(quiet());
    mouse.press_speed(1600);
    let Some(Notice::Speed(speed)) = next() else { panic!("no speed") };
    assert_eq!((speed.dpi, &speed.speeds, speed.profile), (1600, &listed, 6));

    // Another profile brings its own speed, which is not told on top of it. Later presses are.
    let named = clickhub::onboard::decode(&dump(), &rom()).config.slots[1].display_name(1);
    mouse.press_profile(2);
    mouse.press_speed(2400);
    assert_eq!(next().unwrap(), Notice::Profile { on: On::Mouse, id: 1, name: named });
    assert!(quiet());
    std::thread::sleep(Duration::from_millis(300));
    mouse.press_speed(1200);
    assert!(matches!(next(), Some(Notice::Speed(s)) if (s.dpi, s.profile) == (1200, 1)));

    // It goes on after the mouse was unplugged.
    mouse.state.lock().unwrap().unplugged = true;
    assert!(quiet());
    mouse.state.lock().unwrap().unplugged = false;
    plugged.send(()).unwrap();
    mouse.press_speed(3200);
    assert!(matches!(next(), Some(Notice::Speed(s)) if s.dpi == 3200));

    mouse.state.lock().unwrap().unplugged = true;
    drop(plugged);
    waiting.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- more than five profiles

impl Rig {
    /// Hand the mouse over from G HUB, on profile `id`.
    fn take_over(&mut self, id: usize) {
        self.app.show_profile(id);
        self.use_it();
    }

    fn use_it(&mut self) {
        self.app.use_profile();
        self.idle();
    }

    fn idle(&mut self) {
        self.wait("the mouse", |a| !a.busy());
    }

    fn shelf(&self) -> clickhub::shelf::Shelf {
        Store::new(self.dir.clone()).load_shelf().unwrap()
    }

    /// The names of the slots, as the mouse has them.
    fn names(&self) -> Vec<String> {
        self.on_mouse().slots.into_iter().map(|s| s.name).collect()
    }

    fn slot(&self) -> u8 {
        self.mouse.state.lock().unwrap().slot
    }

    /// Start the app again, on the same mouse and folder.
    fn restart(self) -> Self {
        let (mouse, dir) = (self.mouse.clone(), self.dir.clone());
        let plug = mouse.clone();
        let app = State::new(Box::new(move || Ok(Box::new(plug.clone()))), Store::new(dir.clone()), || {});
        // The folder stays.
        std::mem::forget(self);
        let mut rig = Self { app, mouse, dir };
        rig.wait("the mouse to load", |a| a.config().is_some() && a.connected());
        rig
    }

    /// Two more profiles, called Six and Seven. Six has a macro.
    fn with_seven(test: &str) -> Self {
        let mut rig = Self::new(test);
        rig.take_over(0);
        rig.app.new_profile();
        rig.app.rename_slot("Six");
        let id = rig.app.new_macro();
        rig.app.replace_steps(id, vec![a_down(), a_up()]);
        rig.app.assign(0, 5, Binding::Macro(id));
        rig.app.new_profile();
        rig.app.rename_slot("Seven");
        rig.app.store_library();
        rig
    }
}

#[test]
fn more_than_five_profiles_wait_on_the_pc() {
    let mut rig = Rig::with_seven("shelf");
    let before = rig.mouse.state.lock().unwrap().dump.clone();
    assert_eq!(rig.app.profiles(), [0, 1, 2, 3, 4, 5, 6]);
    assert!(!rig.app.is_dirty(), "the mouse has nothing to do with it yet");
    assert!(rig.text().contains("waits on the PC"));
    assert_eq!(rig.mouse.state.lock().unwrap().dump, before);
    rig = rig.restart();
    assert_eq!((rig.app.name_of(5), rig.app.name_of(6)), ("Six".into(), "Seven".into()));

    // Using one swaps it with one that was not used, and nothing else changes.
    rig.app.show_profile(5);
    rig.use_it();
    assert_eq!(rig.app.slot_of(5), Some(4));
    assert!(!rig.app.is_on_mouse(4) && rig.app.profile_in_use() == Some(5) && !rig.app.is_dirty());
    assert_eq!((rig.names()[4].as_str(), rig.slot()), ("Six", 5));
    let there = rig.on_mouse();
    let Binding::Macro(id) = there.slots[4].buttons[0][5] else { panic!("the macro came along") };
    assert_eq!(there.macros[&id].steps, [a_down(), a_up()]);
    assert_eq!(there.slots[..4], decode(&before, &rom()).config.slots[..4]);
    // That is not worth a listed backup.
    assert_eq!(Store::new(rig.dir.clone()).backups().len(), 0);
    assert!(rig.dir.join("before-last-swap.json").exists());

    // The one that made way is whole, and comes back as it was.
    rig.app.show_profile(4);
    rig.use_it();
    assert_eq!(rig.app.profile_in_use(), Some(4));
    let slot = rig.app.slot_of(4).unwrap();
    assert_ne!(slot, 4, "the one in use before stays for now");
    assert_eq!(rig.on_mouse().slots[slot], decode(&before, &rom()).config.slots[4]);
    assert!(rig.app.is_on_mouse(5) && !rig.app.is_on_mouse(6));
    // Going back to one that is still there only selects it.
    let now = rig.mouse.state.lock().unwrap().dump.clone();
    rig.app.show_profile(5);
    rig.use_it();
    assert_eq!((rig.app.profile_in_use(), rig.slot()), (Some(5), 5));
    assert_eq!(rig.mouse.state.lock().unwrap().dump, now);
}

#[test]
fn a_swap_leaves_unsaved_changes_alone() {
    let mut rig = Rig::with_seven("shelf-dirty");
    for id in [4, 3] {
        rig.app.show_profile(id);
        rig.app.set_interval(2);
    }
    rig.app.show_profile(6);
    rig.use_it();
    assert_eq!(rig.app.slot_of(6), Some(2), "of those without changes");
    assert!(rig.app.is_dirty() && rig.on_mouse().slots[3].interval_ms != 2);
    rig.save();
    assert_eq!((rig.on_mouse().slots[3].interval_ms, rig.names()[2].as_str()), (2, "Seven"));

    // With changes everywhere there is no room.
    for id in rig.app.profiles().into_iter().filter(|id| rig.app.is_on_mouse(*id)).collect::<Vec<_>>() {
        rig.app.show_profile(id);
        rig.app.set_interval(8);
    }
    rig.app.show_profile(5);
    rig.use_it();
    assert!(rig.text().contains("Save your changes first"), "{}", rig.text());
    assert!(!rig.app.is_on_mouse(5));
}

#[test]
fn a_profile_without_a_left_click_is_not_used() {
    let mut rig = Rig::with_seven("shelf-click");
    rig.app.assign(0, 0, Binding::Disabled);
    rig.use_it();
    assert!(rig.text().contains("Seven has no left click"), "{}", rig.text());
    assert_eq!(rig.names(), decode(&dump(), &rom()).config.slots.into_iter().map(|s| s.name).collect::<Vec<_>>());
}

#[test]
fn an_interrupted_swap_loses_nothing() {
    // Pulled out before anything was written.
    let mut rig = Rig::with_seven("shelf-cut");
    let fifth = rig.on_mouse().slots[4].clone();
    rig.mouse.state.lock().unwrap().unplugged = true;
    rig.app.use_profile();
    rig.wait("the failure", |a| !a.connected());
    assert_eq!(rig.shelf().pending.map(|p| p.id), Some(6));
    rig.mouse.state.lock().unwrap().unplugged = false;
    rig.wait("the mouse", |a| a.connected() && !a.busy());
    assert_eq!(rig.app.profiles().len(), 7);
    assert!(rig.app.is_on_mouse(4) && !rig.app.is_on_mouse(6));
    assert_eq!((rig.shelf().pending, rig.shelf().stored.len()), (None, 2));

    // Writes that did not stick are noticed, and the mouse is asked what it has.
    rig.mouse.state.lock().unwrap().drop_writes = true;
    rig.app.use_profile();
    rig.idle();
    assert!(!rig.app.is_on_mouse(6) && rig.app.is_on_mouse(4) && !rig.app.is_dirty());
    rig.mouse.state.lock().unwrap().drop_writes = false;

    // It got there, but ClickHub was closed before it could note that.
    rig.use_it();
    assert!(rig.app.is_on_mouse(6));
    let store = Store::new(rig.dir.clone());
    let mut file = store.load_shelf().unwrap();
    let slot = file.slot_of(6).unwrap();
    let config = rig.on_mouse();
    file.stored.insert(6, clickhub::shelf::Stored::new(&config.slots[slot], &config.macros));
    file.mouse[slot] = 4;
    file.pending = Some(clickhub::shelf::Pending { slot, id: 6 });
    store.save_shelf(&file).unwrap();
    rig = rig.restart();
    assert!(rig.app.is_on_mouse(6) && !rig.app.is_on_mouse(4));
    rig.app.show_profile(4);
    assert_eq!(rig.app.slot(), &fifth);
    assert_eq!(rig.app.profiles().len(), 7);
}

#[test]
fn profiles_can_be_copied_and_deleted() {
    let mut rig = Rig::new("shelf-delete");
    rig.take_over(1);
    assert!(!rig.app.can_delete_profile(), "the mouse always has five");
    rig.app.set_dpi(0, 4000.0);
    rig.app.copy_profile();
    assert_eq!((rig.app.current(), rig.app.name_of(5).as_str()), (5, "Default copy"));
    assert_eq!(rig.app.slot().dpi[0], 4000);
    rig.app.set_app("game.exe", "Game", Some(1));
    rig.app.set_app("chat.exe", "Chat", Some(5));

    // One on the mouse is replaced, even if it is in use.
    rig.app.show_profile(1);
    assert_eq!((rig.app.can_delete_profile(), rig.app.next_in_line()), (true, Some(5)));
    rig.app.delete_profile();
    rig.idle();
    assert_eq!(rig.app.profiles(), [0, 2, 3, 4, 5]);
    assert_eq!((rig.names()[1].as_str(), rig.app.current(), rig.app.profile_in_use()), ("Default copy", 5, Some(5)));
    assert_eq!(rig.app.settings().apps.iter().map(|r| r.exe.as_str()).collect::<Vec<_>>(), ["chat.exe"]);
    assert!(!rig.app.can_delete_profile() && !rig.app.is_dirty());

    // A new one gets the free number, and one on the PC just goes.
    rig.app.new_profile();
    assert_eq!((rig.app.current(), rig.app.name_of(1).as_str()), (1, "Profile 2"));
    rig.app.delete_profile();
    rig.app.store_library();
    assert_eq!(rig.app.current(), 5);
    rig = rig.restart();
    assert_eq!(rig.app.profiles(), [0, 2, 3, 4, 5]);
    for _ in 0..40 {
        rig.app.new_profile();
    }
    assert_eq!(rig.app.profiles().len(), clickhub::shelf::MAX_PROFILES);
}

#[test]
fn restoring_a_backup_keeps_every_profile() {
    restore_with_seven("shelf-restore", false);
    restore_with_seven("shelf-restore-old", true);
}

/// `old` is whether the backup is from before there could be more than five.
fn restore_with_seven(test: &str, old: bool) {
    let mut rig = Rig::with_seven(test);
    rig.app.show_profile(0);
    rig.app.set_interval(2);
    rig.save();
    rig.app.show_profile(5);
    rig.use_it();
    let backup = Store::new(rig.dir.clone()).backups()[0].clone();
    if old {
        let mut file: serde_json::Value = serde_json::from_slice(&std::fs::read(&backup).unwrap()).unwrap();
        assert!(file.as_object_mut().unwrap().remove("profiles").is_some());
        std::fs::write(&backup, file.to_string()).unwrap();
    }
    rig.app.restore(backup);
    rig.wait("restore", |a| !a.busy() && a.config().unwrap().slots[0].interval_ms != 2);
    // The backup is from when the fifth was on the mouse, and nothing else was lost.
    assert!(!rig.app.is_on_mouse(5) && rig.app.name_of(5) == "Six");
    let all: Vec<String> = rig.app.profiles().into_iter().map(|id| rig.app.name_of(id)).collect();
    assert!(all.len() >= 7 && ["Six", "Seven", "Default"].iter().all(|n| all.iter().any(|a| a == n)), "{all:?}");
    assert_eq!(rig.names(), decode(&dump(), &rom()).config.slots.into_iter().map(|s| s.name).collect::<Vec<_>>());
    let kept = rig.app.profiles();
    assert_eq!(rig.restart().app.profiles(), kept);
}

#[test]
fn a_damaged_profile_file_is_left_alone() {
    let mut rig = Rig::with("shelf-damaged", |_, store| {
        store.save_macros(&[]).unwrap();
        std::fs::write(store.backup_dir().with_file_name("profiles.json"), "{").unwrap();
    });
    assert!(rig.text().contains("could not read"), "{}", rig.text());
    assert!(!rig.app.can_add_profile());
    rig.take_over(3);
    assert_eq!(rig.app.profile_in_use(), Some(3));
    rig.app.set_interval(2);
    rig.save();
    assert_eq!(std::fs::read_to_string(rig.dir.join("profiles.json")).unwrap(), "{");
}

#[test]
fn the_open_window_follows_the_app_in_front() {
    let mut rig = Rig::with_seven("follow");
    rig.app.set_app("game.exe", "Game", Some(5));
    rig.app.set_app("chat.exe", "Chat", Some(2));
    let viewed = rig.app.current();
    rig.app.follow("chat.exe".into());
    rig.idle();
    assert_eq!((rig.app.profile_in_use(), rig.app.take_followed()), (Some(2), Some(2)));
    assert_eq!(rig.app.take_followed(), None, "told once");
    // One app after the other, while the mouse is still busy with the first.
    rig.app.follow("game.exe".into());
    rig.app.follow("other.exe".into());
    rig.app.follow("chat.exe".into());
    rig.app.follow("game.exe".into());
    rig.idle();
    rig.idle();
    assert_eq!((rig.app.profile_in_use(), rig.names().contains(&"Six".into())), (Some(5), true));
    rig.app.follow("other.exe".into());
    rig.idle();
    assert_eq!((rig.app.profile_in_use(), rig.app.current()), (Some(5), viewed), "it stays, and so does the view");

    // Plugged in again, the mouse is back on some other profile.
    rig.app.follow("chat.exe".into());
    rig.idle();
    rig.mouse.state.lock().unwrap().unplugged = true;
    rig.wait("unplugging", |a| !a.connected());
    {
        let mut m = rig.mouse.state.lock().unwrap();
        (m.unplugged, m.slot) = (false, 1);
    }
    rig.wait("the profile", |a| a.connected() && !a.busy() && a.profile_in_use() == Some(2));

    // What G HUB runs is not ours to switch.
    rig.mouse.state.lock().unwrap().mode = 2;
    rig.wait("G HUB", |a| a.g_hub_in_control());
    rig.app.follow("game.exe".into());
    assert!(!rig.app.busy());
}

#[test]
fn the_tray_brings_profiles_from_the_pc() {
    let mut rig = Rig::with_seven("tray-shelf");
    rig.app.set_app("game.exe", "Game", Some(5));
    rig.app.set_app("chat.exe", "Chat", Some(4));
    let fifth = rig.on_mouse().slots[4].clone();
    let store = Store::new(rig.dir.clone());
    let plug = rig.mouse.clone();
    let mut open: clickhub::worker::Opener = Box::new(move || Ok(Box::new(plug.clone())));
    let mut front = |app: &str| clickhub::tray::adjust(app, &mut open, &store).unwrap();
    front("game.exe");
    assert_eq!((rig.names()[4].as_str(), rig.slot(), rig.shelf().mouse), ("Six", 5, [0, 1, 2, 3, 5]));
    let written = rig.mouse.state.lock().unwrap().dump.clone();
    front("game.exe");
    assert_eq!(rig.mouse.state.lock().unwrap().dump, written);
    front("chat.exe");
    let shelf = rig.shelf();
    assert_eq!((shelf.pending, shelf.stored.keys().copied().collect::<Vec<_>>()), (None, vec![3, 6]));
    assert_eq!((rig.on_mouse().slots[3].clone(), rig.slot()), (fifth, 4));
    // The window finds everything where the tray left it.
    rig = rig.restart();
    assert_eq!((rig.app.profile_in_use(), rig.app.profiles().len(), rig.app.is_dirty()), (Some(4), 7, false));
}

#[test]
fn the_lights_are_shown_as_the_mouse_shows_them() {
    let (red, blue) = ([[255, 0, 0]; 2], [[0, 0, 255]; 2]);
    let mut rig = Rig::with("live-lights", |mouse, _| {
        let mut s = mouse.state.lock().unwrap();
        (s.mode, s.slot, s.colors) = (1, 2, Some(red));
    });
    rig.app.show_profile(1);
    assert_eq!(rig.app.live_colors(), None, "nobody looks yet");
    rig.app.watch_lights(true);
    rig.wait("red", |a| a.live_colors() == Some(red));
    rig.mouse.state.lock().unwrap().colors = Some(blue);
    rig.wait("blue", |a| a.live_colors() == Some(blue));
    // What is not on the mouse cannot be seen on it: a change that is not saved, or another profile.
    rig.app.edit_light(0, true, |l| l.period_ms += 1000);
    assert_eq!(rig.app.live_colors(), None);
    rig.app.undo();
    assert_eq!(rig.app.live_colors(), Some(blue));
    rig.app.show_profile(3);
    assert_eq!(rig.app.live_colors(), None);
    rig.app.show_profile(1);
    // Saving and everything else goes on in between.
    rig.app.rename_slot("Lit");
    rig.save();
    rig.mouse.state.lock().unwrap().unplugged = true;
    rig.wait("the mouse to be gone", |a| !a.connected());
    assert_eq!(rig.app.live_colors(), None);
}

#[test]
fn a_mouse_that_does_not_tell_its_colors_is_fine() {
    let mut rig = Rig::with("no-live-lights", |mouse, _| {
        let mut s = mouse.state.lock().unwrap();
        (s.mode, s.slot) = (1, 2);
    });
    rig.app.show_profile(1);
    rig.app.watch_lights(true);
    std::thread::sleep(Duration::from_millis(200));
    rig.app.handle_events();
    assert!(rig.app.connected() && rig.app.live_colors().is_none());
}

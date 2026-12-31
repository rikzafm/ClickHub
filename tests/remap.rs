//! Keys that do something else, without a real keyboard, and once with Windows' own.
use clickhub::macros::{Macro, Repeat, Step};
use clickhub::board::{Ask, Book, Deck, Profile, turn_lights};
use clickhub::keyboard::{COLORS_TO_PICK, Effect, Look};
use clickhub::remap::{Changes, Does, Hands, Listener, Out, Plans, Remapper, Turn, media_key};
use clickhub::store::{NamedMacro, Settings, Store};
use clickhub::switcher::AppRule;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const A: u8 = 0x04;
const B: u8 = 0x05;
const C: u8 = 0x06;
const CAPS: u8 = 0x39;
const CTRL: u8 = 0xe0;
const SHIFT: u8 = 0xe1;
const WIN: u8 = 0xe3;

#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<Out>>>);

impl Hands for Notes {
    fn act(&self, outs: &[Out]) {
        self.0.lock().unwrap().extend(outs);
    }
}

impl Notes {
    fn take(&self) -> Vec<Out> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }

    fn count(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    fn wait_for(&self, count: usize) {
        let start = Instant::now();
        while self.count() < count {
            assert!(start.elapsed() < Duration::from_secs(5), "only {:?}", self.0.lock().unwrap());
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn change(key: u8, does: Does) -> (u8, Does) {
    (key, does)
}

fn all(changes: &[(u8, Does)]) -> Changes {
    changes.iter().cloned().collect()
}

fn with(changes: &[(u8, Does)], macros: &[NamedMacro]) -> (Remapper, Notes) {
    let notes = Notes::default();
    (Remapper::new(Plans::new(&all(changes), macros), Arc::new(notes.clone())), notes)
}

fn tap(usage: u8) -> [Step; 2] {
    [Step::Key { usage, down: true }, Step::Key { usage, down: false }]
}

fn named(name: &str, steps: Vec<Step>, repeat: Repeat) -> NamedMacro {
    NamedMacro { name: name.into(), body: Macro { steps, repeat }, ..NamedMacro::default() }
}

#[test]
fn other_keys_are_left_alone() {
    let (mut keys, notes) = with(&[change(CAPS, Does::Nothing)], &[]);
    assert!(!keys.key(A, true) && !keys.key(A, true) && !keys.key(A, false));
    assert!(keys.key(CAPS, true) && keys.key(CAPS, false));
    assert_eq!(notes.take(), []);
}

#[test]
fn a_key_can_be_another_and_repeats_like_it() {
    let (mut keys, notes) = with(&[change(A, Does::Key { mods: 0, usage: B })], &[]);
    assert!(keys.key(A, true) && keys.key(A, true) && keys.key(A, false));
    assert_eq!(notes.take(), [Out::Key(B, true), Out::Key(B, true), Out::Key(B, false)]);
    // A modifier is held for as long as its key is, and does not repeat.
    let (mut keys, notes) = with(&[change(CAPS, Does::Key { mods: 0, usage: CTRL })], &[]);
    keys.key(CAPS, true);
    keys.key(CAPS, true);
    assert!(!keys.key(C, true));
    keys.key(CAPS, false);
    assert_eq!(notes.take(), [Out::Key(CTRL, true), Out::Key(CTRL, false)]);
}

#[test]
fn a_shortcut_is_pressed_and_let_go_in_order() {
    let (mut keys, notes) = with(&[change(A, Does::Key { mods: 0x0a, usage: 0x16 })], &[]);
    keys.key(A, true);
    keys.key(A, false);
    let expected = [(SHIFT, true), (WIN, true), (0x16, true), (0x16, false), (WIN, false), (SHIFT, false)];
    assert_eq!(notes.take(), expected.map(|(k, d)| Out::Key(k, d)));
}

#[test]
fn locking_lets_go_of_everything_first() {
    let changes = [change(CAPS, Does::Key { mods: 0, usage: CTRL }), change(A, Does::Key { mods: 8, usage: 0x0f })];
    let (mut keys, notes) = with(&changes, &[]);
    keys.key(CAPS, true);
    assert!(keys.key(A, true));
    assert_eq!(notes.take(), [Out::Key(CTRL, true), Out::Key(CTRL, false), Out::Lock]);
    // Nobody told that either came up, and both still work.
    keys.key(CAPS, true);
    keys.key(A, true);
    assert_eq!(notes.take(), [Out::Key(CTRL, true), Out::Key(CTRL, false), Out::Lock]);
}

#[test]
fn a_release_that_was_never_told_is_noticed_at_the_next_press() {
    let (mut keys, notes) = with(&[change(CAPS, Does::Key { mods: 0, usage: CTRL })], &[]);
    let start = Instant::now();
    keys.key_at(CAPS, true, start);
    keys.key_at(CAPS, true, start + Duration::from_secs(1));
    assert_eq!(notes.take(), [Out::Key(CTRL, true)], "that was a repeat");
    keys.key_at(CAPS, true, start + Duration::from_secs(60));
    assert_eq!(notes.take(), [Out::Key(CTRL, false), Out::Key(CTRL, true)]);
}

#[test]
fn changing_the_plans_never_leaves_a_key_down() {
    let (mut keys, notes) = with(&[change(A, Does::Key { mods: 0, usage: B })], &[]);
    keys.key(A, true);
    // B was pressed before it was changed, so it must also come up as itself.
    assert!(!keys.key(B, true));
    keys.change(Plans::new(&all(&[change(B, Does::Nothing)]), &[]));
    assert!(keys.key(A, false) && !keys.key(B, false));
    assert_eq!(notes.take(), [Out::Key(B, true), Out::Key(B, false)]);
    assert!(!keys.key(A, true) && keys.key(B, true));
    keys.end();
    let (mut keys, notes) = with(&[change(A, Does::Mouse(1))], &[]);
    keys.key(A, true);
    keys.end();
    assert_eq!(notes.take(), [Out::Mouse(1, true), Out::Mouse(1, false)]);
}

#[test]
fn a_macro_plays_once_however_long_the_key_is_held() {
    let steps = [tap(A).to_vec(), vec![Step::Delay(20), Step::scroll(false, -2)], tap(B).to_vec()].concat();
    let (mut keys, notes) = with(&[change(C, Does::Macro("Hi".into()))], &[named("Hi", steps, Repeat::Once)]);
    assert!(keys.key(C, true) && keys.key(C, true) && keys.key(C, false));
    notes.wait_for(5);
    std::thread::sleep(Duration::from_millis(40));
    let expected = [
        Out::Key(A, true), Out::Key(A, false), Out::Scroll { sideways: false, notches: -2 }, Out::Key(B, true), Out::Key(B, false),
    ];
    assert_eq!(notes.take(), expected);
    // And again the next time.
    keys.key(C, true);
    notes.wait_for(5);
}

#[test]
fn macros_that_repeat_stop_when_they_should() {
    for repeat in [Repeat::WhileHeld, Repeat::Toggle] {
        let (mut keys, notes) = with(&[change(C, Does::Macro("Go".into()))], &[named("Go", tap(A).to_vec(), repeat)]);
        keys.key(C, true);
        notes.wait_for(6);
        keys.key(C, false);
        if repeat == Repeat::Toggle {
            notes.wait_for(notes.count() + 4);
            keys.key(C, true);
            keys.key(C, false);
        }
        std::thread::sleep(Duration::from_millis(60));
        let outs = notes.take();
        assert_eq!(outs.last(), Some(&Out::Key(A, false)), "{repeat:?}");
        assert!(outs.len() < 60, "it takes a breath between rounds: {}", outs.len());
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(notes.take(), [], "{repeat:?}");
    }
}

#[test]
fn a_macro_in_two_parts_waits_for_the_key_and_leaves_nothing_pressed() {
    let steps = vec![Step::Key { usage: SHIFT, down: true }, Step::WaitRelease, Step::Key { usage: SHIFT, down: false }];
    let (mut keys, notes) = with(&[change(C, Does::Macro("Run".into()))], &[named("Run", steps, Repeat::Once)]);
    keys.key(C, true);
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(notes.take(), [Out::Key(SHIFT, true)]);
    keys.key(C, false);
    notes.wait_for(1);
    assert_eq!(notes.take(), [Out::Key(SHIFT, false)]);
    // Quitting in the middle.
    keys.key(C, true);
    notes.wait_for(1);
    keys.end();
    assert_eq!(notes.take(), [Out::Key(SHIFT, true), Out::Key(SHIFT, false)]);
}

#[test]
fn a_key_whose_macro_is_gone_is_itself_again() {
    let (mut keys, _) = with(&[change(C, Does::Macro("Gone".into()))], &[]);
    assert!(!keys.key(C, true));
    assert!(Plans::new(&all(&[change(C, Does::Macro("Gone".into()))]), &[]).is_empty());
}

#[test]
fn changed_keys_are_kept_and_what_is_offered_can_be_done() {
    let dir = std::env::temp_dir().join(format!("clickhub-remap-{}", std::process::id()));
    let store = Store::new(dir.clone());
    assert_eq!(store.load_keyboard().unwrap(), None);
    // From before there were profiles.
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("keyboard.json"), r#"{"effect":"Cycle","color":[57,255,20],"colorful":false,"brightness":15,"speed":8,"backwards":false,"keys":[[143,[40,40,40]]]}"#).unwrap();
    std::fs::write(dir.join("keys.json"), r#"[{"key":57,"does":{"Key":{"mods":0,"usage":42}}}]"#).unwrap();
    let book = store.load_keyboard().unwrap().unwrap();
    assert_eq!((book.now().look.effect, book.now().look.key(143)), (Effect::Cycle, [40; 3]));
    assert_eq!(book.now().keys, all(&[change(CAPS, Does::Key { mods: 0, usage: 0x2a })]));

    let keys = all(&[change(CAPS, Does::Key { mods: 1, usage: C }), change(A, Does::Macro("Hi".into())), change(B, Does::Turn(Turn::Color))]);
    let mut book = Book::of(Profile { name: "Work".into(), keys, ..Profile::default() });
    book.profiles.insert(3, Profile::default());
    store.save_keyboard(&book).unwrap();
    assert_eq!(store.load_keyboard().unwrap(), Some(book.clone()), "and the old files do not matter any more");
    book.current = 9;
    store.save_keyboard(&book).unwrap();
    assert_eq!(store.load_keyboard().unwrap().unwrap().current, 0, "there is no such profile");
    std::fs::write(dir.join("keyboard-profiles.json"), "[{").unwrap();
    assert!(store.load_keyboard().is_err());
    let _ = std::fs::remove_dir_all(dir);

    let not: Vec<&str> = clickhub::keys::MEDIA.iter().filter(|m| media_key(m.0).is_none()).map(|m| m.1).collect();
    assert_eq!(not, ["Screen brighter", "Screen dimmer"], "Windows has no keys for these");
    for (usage, name) in clickhub::keys::all() {
        assert_eq!(clickhub::keys::from_scan_code(clickhub::keys::scan_code(usage).unwrap()), Some(usage), "{name}");
    }
}

#[test]
fn a_key_that_turns_the_lights_does_so_once_a_press() {
    let (mut keys, notes) = with(&[change(A, Does::Turn(Turn::Effect))], &[]);
    assert!(keys.key(A, true) && keys.key(A, true) && keys.key(A, false) && keys.key(A, true));
    assert_eq!(notes.take(), [Out::Turn(Turn::Effect); 2]);
}

#[test]
fn effects_and_colors_go_round_and_back() {
    let mut look = Look::default();
    let mut seen = vec![];
    for _ in 0..19 {
        seen.push(look.effect);
        look.turn_effect(false);
    }
    assert_eq!(look.effect, Effect::Solid, "once round");
    assert_eq!(seen[1..4], [Effect::Press, Effect::PressDark, Effect::Twinkle], "in the order of the light key");
    look.turn_effect(true);
    assert_eq!(look.effect, Effect::Sway);

    // A light that moves has all colors too, before the first.
    assert_eq!(look.one_color(), None);
    look.turn_color(false);
    assert_eq!(look.one_color(), Some(COLORS_TO_PICK[0]));
    look.turn_color(true);
    assert_eq!(look.one_color(), None);
    look.turn_color(true);
    assert_eq!(look.one_color(), Some(COLORS_TO_PICK[9]));
    look = Look { effect: Effect::Solid, color: [1, 2, 3], ..look };
    look.turn_color(false);
    assert_eq!(look.one_color(), Some(COLORS_TO_PICK[0]), "from one of one's own to the first");
    look.turn_color(true);
    assert_eq!(look.one_color(), Some(COLORS_TO_PICK[9]));
    let cycle = Look { effect: Effect::Cycle, ..Look::default() };
    let mut same = cycle.clone();
    same.turn_color(false);
    assert_eq!(same, cycle);
    for effect in [Effect::Off, Effect::PerKey] {
        let mut look = Look { effect, ..Look::default() };
        look.turn_effect(false);
        assert_eq!(look.effect, Effect::Solid);
    }
}

#[derive(Clone, Default)]
struct Lamp(Arc<Mutex<Vec<Look>>>);

impl Deck for Lamp {
    fn is_here(&mut self) -> bool {
        true
    }

    fn look(&mut self) -> anyhow::Result<Look> {
        anyhow::bail!("not asked for")
    }

    fn show(&mut self, look: &Look) -> anyhow::Result<()> {
        self.0.lock().unwrap().push(look.clone());
        std::thread::sleep(Duration::from_millis(60));
        Ok(())
    }
}

#[test]
fn the_tray_turns_lights_and_profiles() {
    let dir = std::env::temp_dir().join(format!("clickhub-turn-{}", std::process::id()));
    let store = Store::new(dir.clone());
    let mut book = Book::of(Profile { look: Look { effect: Effect::Rain, ..Look::default() }, ..Profile::default() });
    book.profiles.insert(4, Profile { look: Look { effect: Effect::Off, ..Look::default() }, ..Profile::default() });
    store.save_keyboard(&book).unwrap();
    let (turns, asked) = channel();
    let (tell, other_keys) = channel();
    let lamp = Lamp::default();
    let (deck, file) = (Box::new(lamp.clone()), store.clone());
    let tray = std::thread::spawn(move || turn_lights(deck, &file, &asked, |_| tell.send(()).unwrap()));
    turns.send(Ask::Turn(Turn::Effect)).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    // While that is on its way, more is asked for. It goes in one.
    for turn in [Turn::Effect, Turn::Effect, Turn::Color] {
        turns.send(Ask::Turn(turn)).unwrap();
    }
    std::thread::sleep(Duration::from_millis(200));
    let now = |store: &Store| store.load_keyboard().unwrap().unwrap();
    assert_eq!((now(&store).now().look.effect, now(&store).now().look.one_color()), (Effect::Cycle, None));
    assert!(other_keys.try_recv().is_err());
    turns.send(Ask::Turn(Turn::Profile)).unwrap();
    other_keys.recv_timeout(Duration::from_secs(5)).expect("the keys are others now");
    assert_eq!(now(&store).current, 4);
    turns.send(Ask::Turn(Turn::Profile)).unwrap();
    other_keys.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(now(&store).current, 0, "after the last comes the first");
    drop(turns);
    tray.join().unwrap();
    let shown: Vec<Effect> = lamp.0.lock().unwrap().iter().map(|l| l.effect).collect();
    assert_eq!(shown, [Effect::Confetti, Effect::Cycle, Effect::Off, Effect::Cycle]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn apps_change_the_keyboards_profile() {
    let dir = std::env::temp_dir().join(format!("clickhub-deck-apps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::new(dir.clone());
    let lit = |effect| Profile { look: Look { effect, ..Look::default() }, ..Profile::default() };
    let mut book = Book::of(lit(Effect::Rain));
    book.profiles.extend([(1, lit(Effect::Spin)), (2, lit(Effect::Spin))]);
    store.save_keyboard(&book).unwrap();
    let rule = |exe: &str, keyboard| AppRule { exe: exe.into(), name: exe.into(), profile: None, keyboard };
    let apps = vec![rule("chat.exe", Some(0)), rule("game.exe", Some(1)), rule("other.exe", Some(2)), rule("gone.exe", Some(9)), rule("mouse.exe", None)];
    store.save_settings(&Settings { apps, ..Settings::default() }).unwrap();
    let (asks, asked) = channel();
    let (tell, other_keys) = channel();
    let lamp = Lamp::default();
    let (deck, file) = (Box::new(lamp.clone()), store.clone());
    let tray = std::thread::spawn(move || turn_lights(deck, &file, &asked, |_| tell.send(()).unwrap()));
    let front = |app: &str| asks.send(Ask::App(app.into())).unwrap();
    let current = || store.load_keyboard().unwrap().unwrap().current;
    let shown = || lamp.0.lock().unwrap().iter().map(|l| l.effect).collect::<Vec<_>>();
    let long = Duration::from_millis(2600);

    // The keys are others at once, the light only once the app stays.
    front("game.exe");
    other_keys.recv_timeout(Duration::from_secs(1)).expect("other keys");
    assert_eq!((current(), shown()), (1, vec![]));
    // Back before that, so nothing has to be written to the keyboard.
    front("chat.exe");
    other_keys.recv_timeout(Duration::from_secs(1)).unwrap();
    std::thread::sleep(long);
    assert_eq!((current(), shown()), (0, vec![]));
    front("game.exe");
    std::thread::sleep(long);
    assert_eq!((current(), shown()), (1, vec![Effect::Spin]));
    // Nor when the next profile has the same light, or an app has none that is there.
    for app in ["other.exe", "gone.exe", "mouse.exe", "unknown.exe"] {
        front(app);
    }
    std::thread::sleep(long);
    assert_eq!((current(), shown()), (2, vec![Effect::Spin]));
    // A key does not wait.
    asks.send(Ask::Turn(Turn::Profile)).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((current(), shown()), (0, vec![Effect::Spin, Effect::Rain]));
    drop(asks);
    tray.join().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// F13 to F24 are on no keyboard here, so this disturbs nobody.
#[test]
#[ignore = "presses keys in Windows"]
fn windows_sees_the_other_key() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, KEYEVENTF_KEYUP, keybd_event};
    let changes = [change(0x68, Does::Key { mods: 0, usage: 0x69 }), change(0x6a, Does::Macro("Hi".into()))];
    let macros = [named("Hi", vec![Step::Key { usage: 0x6b, down: true }, Step::Delay(150), Step::Key { usage: 0x6b, down: false }], Repeat::Once)];
    let listener = Listener::with(Plans::new(&all(&changes), &macros), channel().0, true).expect("a hook");
    let press = |vk: u8, scan: u8, up: bool| {
        // SAFETY: no pointers involved.
        unsafe { keybd_event(vk, scan, if up { KEYEVENTF_KEYUP } else { 0 }, 0) };
        std::thread::sleep(Duration::from_millis(50));
    };
    // SAFETY: as above.
    let is_down = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
    press(0x7c, 0x64, false);
    assert!(!is_down(0x7c) && is_down(0x7d), "F13 is F14");
    press(0x7c, 0x64, true);
    assert!(!is_down(0x7d));
    press(0x7e, 0x66, false);
    assert!(!is_down(0x7e) && is_down(0x7f), "F15 plays the macro");
    press(0x7e, 0x66, true);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!is_down(0x7f));
    press(0x7c, 0x64, false);
    drop(listener);
    std::thread::sleep(Duration::from_millis(50));
    assert!(!is_down(0x7d), "nothing stays pressed");
    press(0x7c, 0x64, true);
}

//! Drives the real window against a fake mouse, finding things by the names screen readers get.
mod common;

use clickhub::macros::{Macro, Step};
use clickhub::keyboard::{Effect as Glow, place};
use clickhub::onboard::{Binding, Config, Effect, decode};
use clickhub::pc::{Effect as Shine, Part};
use clickhub::remap::{Changes, Does, Turn};
use clickhub::state::Target;
use clickhub::store::{NamedMacro, Store, Timing};
use clickhub::ui::{self, Devices, Life, Page, View};
use common::{FakeDeck, FakeMouse, FakePc, dump, rom};
use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualTestContext, point, px, size,
};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Rig {
    view: Entity<View>,
    cx: VisualTestContext,
    mouse: FakeMouse,
    pc: FakePc,
    deck: FakeDeck,
    dir: PathBuf,
}

#[derive(Clone, Debug)]
struct Node {
    label: String,
    role: String,
    value: String,
    /// Checked, chosen or selected.
    on: bool,
}

impl Rig {
    fn sized(cx: &mut TestAppContext, test: &str, w: f32, h: f32, library: &[NamedMacro]) -> Self {
        let mut rig = Self::open(cx, test, w, h, library, true);
        rig.wait("the mouse to load", |v| v.state.config().is_some() && v.state.connected());
        rig
    }

    fn unplugged(cx: &mut TestAppContext, test: &str) -> Self {
        Self::open(cx, test, 1280.0, 820.0, &[], false)
    }

    fn open(cx: &mut TestAppContext, test: &str, w: f32, h: f32, library: &[NamedMacro], plugged: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("clickhub-ui-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mouse = FakeMouse::new();
        mouse.state.lock().unwrap().unplugged = !plugged;
        let store = Store::new(dir.clone());
        if !library.is_empty() {
            store.save_macros(library).unwrap();
        }
        cx.executor().allow_parking();
        cx.update(ui::init);
        let (plug, pc) = (mouse.clone(), FakePc::new());
        let hardware = Box::new(pc.clone());
        let keys = FakeDeck::new();
        let deck = Box::new(keys.clone());
        let window = cx.open_window(size(px(w), px(h)), move |window, cx| {
            let open = Box::new(move || Ok(Box::new(plug.clone()) as Box<_>));
            View::new(Devices { mouse: open, keyboard: deck, pc: hardware, lit: false }, store, Life::Test, window, cx)
        });
        let view = window.root(cx).unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.simulate_accessibility_activation();
        // Things are where they belong at once, unless a test is about moving.
        cx.update(|_, cx| cx.set_reduce_motion(true));
        Self { view, cx, mouse, pc, deck: keys, dir }
    }

    fn new(cx: &mut TestAppContext, test: &str) -> Self {
        Self::sized(cx, test, 1280.0, 820.0, &[])
    }

    fn read<R>(&mut self, f: impl FnOnce(&View) -> R) -> R {
        self.view.read_with(&self.cx.cx, |v, _| f(v))
    }

    fn change<R>(&mut self, f: impl FnOnce(&mut View) -> R) -> R {
        let out = self.view.update(&mut self.cx, |v, cx| {
            cx.notify();
            f(v)
        });
        self.cx.run_until_parked();
        out
    }

    fn wait(&mut self, what: &str, ready: impl Fn(&View) -> bool) {
        let start = Instant::now();
        loop {
            self.view.update(&mut self.cx, |v, cx| v.pump(cx));
            self.cx.run_until_parked();
            if self.read(&ready) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn nodes(&mut self) -> Vec<Node> {
        let text = self.cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.debug_a11y_tree_json().expect("screen reader support is on")
        });
        let tree: Value = serde_json::from_str(&text).unwrap();
        let mut out = Vec::new();
        collect(&tree, &mut out);
        out
    }

    fn all(&mut self, label: &str) -> Vec<Node> {
        self.nodes().into_iter().filter(|n| n.label == label).collect()
    }

    fn find(&mut self, label: &str) -> Node {
        let found = self.all(label);
        assert!(!found.is_empty(), "no \"{label}\" in {:#?}", self.labels());
        found[0].clone()
    }

    fn shows(&mut self, part: &str) -> bool {
        self.nodes().iter().any(|n| n.label.contains(part))
    }

    fn labels(&mut self) -> Vec<String> {
        self.nodes().into_iter().map(|n| n.label).collect()
    }

    /// The middle of the thing with this name.
    fn at(&mut self, label: &str) -> Point<Pixels> {
        self.find(label);
        let name: &'static str = Box::leak(label.to_owned().into_boxed_str());
        self.cx.debug_bounds(name).unwrap_or_else(|| panic!("\"{label}\" is nowhere")).center()
    }

    /// Scroll the disc's list until this is in view, as anyone would.
    fn reach(&mut self, label: &str) -> Point<Pixels> {
        let bottom = self.cx.update(|w, _| w.viewport_size().height) - px(12.0);
        for _ in 0..60 {
            let at = self.at(label);
            if at.y < bottom {
                return at;
            }
            let position = point(self.cx.update(|w, _| w.viewport_size().width) - px(100.0), px(560.0));
            self.cx.simulate_event(gpui::ScrollEvent {
                position,
                delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-60.0))),
                ..Default::default()
            });
        }
        panic!("\"{label}\" cannot be scrolled to");
    }

    fn click(&mut self, label: &str) {
        let at = self.reach(label);
        self.click_at(at);
    }

    /// The name of what has the keyboard focus.
    fn focused(&mut self) -> Option<String> {
        let text = self.cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.debug_a11y_tree_json().unwrap()
        });
        let tree: Value = serde_json::from_str(&text).unwrap();
        let node = tree.get("nodes")?.get(tree.get("gpui_focus")?.as_str()?)?;
        Some(node.get("aria")?.get("label")?.as_str()?.to_owned())
    }

    /// Buttons act when Enter or Space is let go, which `keys` does not do.
    fn press_and_release(&mut self, key: &'static str) {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        self.cx.simulate_event(gpui::KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
        self.cx.simulate_event(gpui::KeyUpEvent { keystroke });
    }

    fn click_at(&mut self, at: Point<Pixels>) {
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.cx.simulate_click(at, Modifiers::none());
    }

    fn drag(&mut self, from: Point<Pixels>, dx: f32, dy: f32) {
        self.cx.simulate_mouse_move(from, None, Modifiers::none());
        self.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        for i in 1..=5 {
            let to = from + point(px(dx * i as f32 / 5.0), px(dy * i as f32 / 5.0));
            self.cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        }
        let to = from + point(px(dx), px(dy));
        self.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    }

    fn hover(&mut self, label: &str) {
        let at = self.at(label);
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
    }

    /// Replace what a field says.
    fn fill(&mut self, label: &str, text: &str) {
        self.click(label);
        self.cx.simulate_keystrokes("ctrl-a");
        self.cx.simulate_input(text);
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
    }

    fn pick(&mut self, word: &str, item: &str) {
        self.click(word);
        self.click(item);
    }

    fn book(&self) -> clickhub::board::Book {
        Store::new(self.dir.clone()).load_keyboard().unwrap().unwrap()
    }

    fn kept_keys(&self) -> Changes {
        self.book().now().keys.clone()
    }

    fn save(&mut self) {
        self.click("Save");
        self.wait("save", |v| !v.state.is_dirty() && !v.state.busy());
    }

    fn dirty(&mut self) -> bool {
        self.read(|v| v.state.is_dirty())
    }

    fn config(&mut self) -> Config {
        self.read(|v| v.state.config().unwrap().clone())
    }

    fn on_mouse(&self) -> Config {
        decode(&self.mouse.state.lock().unwrap().dump, &rom()).config
    }

    fn macro_named(&mut self, name: &str) -> Macro {
        self.read(|v| {
            let config = v.state.config().unwrap();
            let id = config.macros.keys().find(|id| v.state.sheet(**id).name == name).expect(name);
            config.macros[id].clone()
        })
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn collect(value: &Value, out: &mut Vec<Node>) {
    match value {
        Value::Object(o) => {
            let text = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
            if o.contains_key("role") && o.contains_key("label") {
                let on = text("toggled") == "True" || o.get("selected") == Some(&Value::Bool(true));
                out.push(Node { label: text("label"), role: text("role"), value: text("value"), on });
            }
            o.values().for_each(|v| collect(v, out));
        }
        Value::Array(a) => a.iter().for_each(|v| collect(v, out)),
        _ => {}
    }
}

fn key(usage: u8, down: bool) -> Step {
    Step::Key { usage, down }
}

fn named(name: &str, steps: Vec<Step>) -> NamedMacro {
    NamedMacro { name: name.into(), body: Macro { steps, ..Default::default() }, ..Default::default() }
}

fn tap(name: &str, usage: u8) -> NamedMacro {
    named(name, vec![key(usage, true), Step::Delay(60), key(usage, false)])
}

#[gpui::test]
fn assign_a_shortcut_and_save(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "shortcut");
    assert!(!rig.dirty());
    rig.click("Rear thumb: Empty macro");
    rig.click("Shortcuts");
    rig.click("Next tab, Ctrl + Tab");
    assert!(rig.dirty());
    assert!(rig.all("Next tab, Ctrl + Tab").iter().any(|n| n.on), "the chosen row is marked");
    rig.save();
    assert_eq!(rig.on_mouse().slots[1].buttons[0][3], Binding::Key { mods: 1, usage: 0x2b });
    assert_eq!(Store::new(rig.dir.clone()).backups().len(), 1);
    assert!(rig.shows("Rear thumb: Next tab"));
}

#[gpui::test]
fn a_shortcut_can_be_built_from_its_parts(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "parts");
    rig.click("Rear thumb: Empty macro");
    rig.click("Ctrl");
    rig.click("Shift");
    rig.click("Shortcut key: + key");
    rig.keys("f 1 2 enter");
    assert_eq!(rig.config().slots[1].buttons[0][3], Binding::Key { mods: 3, usage: 0x45 });
    rig.click("Ctrl");
    assert_eq!(rig.config().slots[1].buttons[0][3], Binding::Key { mods: 2, usage: 0x45 });
    // The other layer has its own actions.
    rig.click("Close");
    rig.click("With G-Shift held");
    rig.click("Rear thumb: Empty macro");
    rig.click("Media and apps");
    rig.click("Mute");
    assert_eq!(rig.config().slots[1].buttons[1][3], Binding::Media(0xe2));
}

#[gpui::test]
fn recovered_macro_can_be_put_back(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "macro");
    rig.click("Rear thumb: Empty macro");
    rig.click("Ctrl + Tab");
    rig.save();
    let mouse = rig.on_mouse();
    let Binding::Macro(id) = mouse.slots[1].buttons[0][3] else { panic!() };
    assert_eq!(mouse.macros[&id].describe(), "Ctrl + Tab");

    rig.click("Close");
    rig.click("Macros");
    rig.click("Ctrl + W");
    rig.click("New macro");
    // Unassigned macros live on the PC, so they are not unsaved mouse changes.
    assert!(!rig.dirty());
    let stored = Store::new(rig.dir.clone()).load_macros().unwrap();
    assert!(stored.iter().any(|m| m.name == "Macro 1" && m.body == Macro::default()));
}

#[gpui::test]
fn lighting(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "lights");
    rig.click("Lights");
    rig.click("Stripes");
    rig.click("Solid");
    rig.fill("Color, as a hex code", "#ff6e00");
    assert_eq!(rig.config().slots[1].lights[0].color, [255, 110, 0]);
    assert_ne!(rig.config().slots[1].lights[1].color, [255, 110, 0]);
    rig.click("Both lights");
    rig.save();
    let lights = rig.on_mouse().slots[1].lights;
    assert!(lights.iter().all(|l| l.effect == Effect::Fixed && l.color == [255, 110, 0]));

    // Dragging around the ring picks a hue: straight up is red.
    let middle = point(px(640.0), px(436.0));
    let from = middle + point(px(298.0), px(0.0));
    rig.drag(from, -298.0, -300.0);
    assert_eq!(rig.config().slots[1].lights[0].color, [255, 0, 0]);
    rig.click("Breathing");
    rig.fill("Seconds", "2.5");
    rig.fill("Brightness, percent", "40");
    rig.keys("enter");
    let light = rig.config().slots[1].lights[1];
    assert_eq!((light.effect, light.period_ms, light.brightness), (Effect::Breathing, 2500, 40));
}

#[gpui::test]
fn speeds(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "speeds");
    rig.click("Speed");
    assert!(rig.shows("No button changes the speed yet"));
    rig.click("Add a speed");
    rig.pick("Report rate: 1000", "500");
    rig.pick("Start speed: 3200", "2400");
    rig.save();
    let slot = rig.on_mouse().slots[1].clone();
    assert_eq!((slot.dpi.as_slice(), slot.default_dpi, slot.interval_ms), (&[1200, 2400, 3200, 6400][..], 1, 2));

    rig.fill("Speed 1, DPI", "777");
    assert_eq!(rig.config().slots[1].dpi[0], 1200, "a number is taken when it is finished");
    rig.keys("enter");
    assert_eq!(rig.config().slots[1].dpi[0], 800);
    rig.click("Speed 1, DPI");
    rig.keys("up up");
    assert_eq!(rig.find("Speed 1, DPI").value, "900");
    let grip = rig.at("Drag speed 2");
    rig.drag(grip, 120.0, 0.0);
    assert!(rig.config().slots[1].dpi[1] > 3000);
    rig.click("Remove");
    assert_eq!(rig.config().slots[1].dpi.len(), 3);
}

#[gpui::test]
fn a_half_typed_value_never_lands_on_another_profile(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "half-typed");
    let untouched = rig.config().slots[0].clone();
    rig.click("Speed");
    rig.fill("Speed 1, DPI", "800");
    // The profile changes before the field has heard that it lost the keyboard.
    rig.change(|v| v.show_profile(0));
    rig.click("Add a speed");
    assert_eq!(rig.config().slots[0].dpi[..untouched.dpi.len()], untouched.dpi);
    rig.click("Lights");
    rig.click("Solid");
    rig.fill("Color, as a hex code", "#112233");
    let other = rig.config().slots[2].lights;
    rig.change(|v| v.show_profile(2));
    rig.click("Buttons");
    assert_eq!(rig.config().slots[2].lights, other);
}

#[gpui::test]
fn small_window_reset_and_backups(cx: &mut TestAppContext) {
    let mut rig = Rig::sized(cx, "small", 1100.0, 700.0, &[]);
    rig.click("Default. Profile settings");
    assert!(rig.shows("There are none yet"));
    rig.click("Reset to factory settings");
    rig.click("Keep it");
    rig.click("Reset to factory settings");
    rig.click("Yes, reset it");
    assert_eq!(rig.config().slots[1].dpi, [1200, 2400, 3200, 6400]);
    rig.save();
    rig.change(|v| v.open_profile());
    let labels = rig.labels();
    let oldest = labels.iter().find(|l| l.starts_with("Today, ")).expect("a backup from just now");
    rig.click(&oldest.clone());
    rig.click("Restore this one");
    rig.wait("restore", |v| v.state.config().unwrap().slots[1].dpi.len() == 3);
    assert_eq!(rig.mouse.state.lock().unwrap().dump, dump());
    assert!(rig.shows("Backup restored."));
}

#[gpui::test]
fn profiles_can_be_renamed_and_skipped(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "profiles");
    rig.click("Profile 3");
    rig.click("Profile 3. Profile settings");
    rig.fill("Profile name", "A name that is far too long to fit");
    assert_eq!(rig.config().slots[2].name, "A name that is far too ");
    let cycling = rig.config().slots[2].enabled;
    rig.click("Include when cycling profiles");
    assert_ne!(rig.config().slots[2].enabled, cycling);
    rig.keys("escape");
    assert!(!rig.shows("Backups"));
}

#[gpui::test]
fn cannot_save_without_a_left_click_and_undo_undoes(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "safety");
    rig.click("Left button: Left click");
    rig.click("Nothing");
    assert!(rig.shows("Default has no left click"));
    rig.click("Save");
    assert!(rig.dirty() && !rig.read(|v| v.state.busy()));
    assert_eq!(rig.mouse.state.lock().unwrap().dump, dump());
    rig.click("Undo");
    assert!(!rig.dirty());
    assert!(rig.shows("Left button: Left click"));
}

#[gpui::test]
fn takes_over_from_g_hub_and_survives_unplugging(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "takeover");
    assert!(rig.shows("G HUB is running the mouse"));
    // With something to save as well, both can be done.
    rig.click("Speed");
    rig.pick("Report rate: 1000", "250");
    assert!(rig.shows("Save") && rig.shows("Take over"));
    rig.click("Take over");
    rig.wait("on-board mode", |v| !v.state.g_hub_in_control());
    assert_eq!(rig.mouse.state.lock().unwrap().slot, 2);
    assert!(!rig.shows("Take over"));
    rig.mouse.state.lock().unwrap().unplugged = true;
    rig.wait("unplugging", |v| !v.state.connected());
    assert!(rig.shows("The mouse is unplugged. Your changes are kept."));
    assert!(rig.shows("Speed 1, DPI"), "the page stays");
    rig.mouse.state.lock().unwrap().unplugged = false;
    rig.wait("the mouse to come back", |v| v.state.connected());
    assert_eq!(rig.config().slots[1].interval_ms, 4);
    assert!(rig.dirty());
}

#[gpui::test]
fn fuzzy_search_finds_actions_and_macros(cx: &mut TestAppContext) {
    let library: Vec<NamedMacro> = ["One", "Two", "Three", "Four", "Five", "Six"]
        .iter()
        .zip(4..)
        .map(|(n, u)| tap(n, u))
        .chain([tap("Ctrl + W", 0x1a), tap("Shift", 0xe1)])
        .collect();
    let mut rig = Rig::sized(cx, "search", 1280.0, 820.0, &library);
    rig.click("Rear thumb: Empty macro");
    rig.click("Find an action");
    rig.cx.simulate_input("clsoe tab");
    rig.click("Close tab, Ctrl + W");
    assert_eq!(rig.config().slots[1].buttons[0][3], Binding::Key { mods: 1, usage: 0x1a });
    // Moving to another button starts a fresh search, and Enter takes the best match.
    rig.click("Front thumb: Empty macro");
    rig.click("Find an action");
    rig.cx.simulate_input("dpi cyc");
    rig.keys("enter");
    assert_eq!(rig.config().slots[1].buttons[0][4], Binding::Function(5));

    rig.click("Close");
    rig.click("Macros");
    rig.click("Find a macro");
    rig.cx.simulate_input("ctl w");
    assert!(!rig.all("Ctrl + W").is_empty());
    assert!(rig.all("Shift").is_empty());
    rig.keys("enter");
    assert_eq!(rig.find("Macro name").value, "Ctrl + W");
}

#[gpui::test]
fn shows_the_live_dpi(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "live-dpi");
    rig.click("Speed");
    assert!(rig.shows("G HUB has the mouse at 2400 DPI"));
    assert!(rig.all("right now").is_empty());
    rig.click("Take over");
    for (dpi, marked) in [(3200, true), (1200, true), (800, false)] {
        rig.mouse.state.lock().unwrap().dpi = dpi;
        rig.wait("the new speed", |v| v.state.live_dpi() == Some(dpi) && !v.state.g_hub_in_control());
        assert_eq!(!rig.all("right now").is_empty(), marked);
        assert_eq!(rig.shows(&format!("The mouse is at {dpi} DPI")), !marked);
    }
}

#[gpui::test]
fn buttons_can_be_picked_on_the_drawing(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "drawing");
    // Between its outline and its label line, the wheel is at the same place in every profile.
    rig.click_at(point(px(674.0), px(300.0)));
    assert!(rig.shows("Wheel press"));
    assert!(rig.find("Wheel press: Middle click").on);
    // The disc covers what is behind it.
    rig.click_at(point(px(1240.0), px(700.0)));
    assert!(rig.shows("Choose an action"));
}

/// How far something starts from the left edge of the disc at its height.
fn inset(rig: &mut Rig, name: &'static str) -> f32 {
    let (w, h) = rig.cx.update(|win, _| (f32::from(win.viewport_size().width), f32::from(win.viewport_size().height)));
    let b = rig.cx.debug_bounds(name).unwrap_or_else(|| panic!("{name} is not drawn"));
    let (x, dy) = (f32::from(b.left()), f32::from(b.center().y) - h / 2.0);
    x - (w + h * 0.2 - ((h * 0.76).powi(2) - dy * dy).sqrt())
}

fn wheel(rig: &mut Rig, y: f32, by: f32) {
    let w = rig.cx.update(|win, _| win.viewport_size().width);
    rig.cx.simulate_event(gpui::ScrollEvent {
        position: point(w - px(100.0), px(y)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(by))),
        ..Default::default()
    });
}

#[gpui::test]
fn lists_follow_the_disc_when_scrolled_past_their_ends(cx: &mut TestAppContext) {
    for (test, w, h) in [("past-the-end", 1280.0, 820.0), ("past-the-end-small", 1100.0, 700.0)] {
        let mut rig = Rig::sized(cx, test, w, h, &[]);
        rig.click("Behind wheel: Profile cycle");
        for _ in 0..8 {
            wheel(&mut rig, 560.0, -120.0);
        }
        for name in ["text of Media and apps", "text of Nothing"] {
            assert!((inset(&mut rig, name) - 46.0).abs() < 1.5, "{name}: {}", inset(&mut rig, name));
        }
        // Back past the top, and with a list that got shorter while it was scrolled.
        for _ in 0..12 {
            wheel(&mut rig, 560.0, 120.0);
        }
        assert!((inset(&mut rig, "text of Shortcuts") - 46.0).abs() < 1.5);
        rig.click("Shortcuts");
        for _ in 0..12 {
            wheel(&mut rig, 560.0, -120.0);
        }
        rig.click("Nothing");
        assert!((inset(&mut rig, "text of Nothing") - 46.0).abs() < 1.5);
    }
}

#[gpui::test]
fn arches_are_dragged_and_typed(cx: &mut TestAppContext) {
    let chord = vec![
        key(0xe0, true), Step::Delay(50), key(0x1a, true), Step::Delay(50), key(0x1a, false), Step::Delay(50), key(0xe0, false),
    ];
    let mut rig = Rig::sized(cx, "arches", 1280.0, 820.0, &[named("Close", chord)]);
    rig.click("Macros");
    // 700 pixels are 150 ms here, so this is 30 ms.
    let w = rig.at("W, 50 to 100 ms");
    rig.drag(w, 140.0, 0.0);
    assert!(rig.shows("W, 80 to 130 ms"));
    let foot = rig.at("W comes up");
    rig.drag(foot, -70.0, 0.0);
    assert!(rig.shows("W, 80 to 115 ms"));
    rig.fill("Pressed at, ms", "20");
    rig.keys("enter");
    assert!(rig.shows("W, 20 to 115 ms"));
    rig.fill("Released at, ms", "200");
    rig.keys("enter");
    // Up and down arrows nudge.
    rig.click("Released at, ms");
    rig.keys("down");
    assert!(rig.shows("W, 20 to 195 ms"), "{:?}", rig.labels());
    rig.pick("Released: at", "when I let go of the mouse");
    assert!(rig.shows("W, 20 until you let go"));
    let steps = rig.macro_named("Close").steps;
    assert_eq!(steps[4..], [key(0xe0, false), Step::WaitRelease, key(0x1a, false)]);
    rig.click("Key: W");
    rig.keys("q enter");
    assert!(rig.shows("Q, 20 until you let go"));
    rig.click("Remove");
    assert_eq!(rig.macro_named("Close").steps, [key(0xe0, true), Step::Delay(150), key(0xe0, false)]);
}

#[gpui::test]
fn a_macro_from_scratch(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "scratch");
    rig.click("Macros");
    rig.click("New macro");
    rig.fill("Macro name", "Greeting");
    rig.click("Add");
    rig.click("Keys");
    rig.click("A");
    rig.click("Close");
    rig.click("Key: A");
    rig.keys("v o l u m e enter");
    rig.click("Type a phrase");
    rig.cx.simulate_input("H\u{e9}y");
    rig.click("Add it");
    assert!(rig.shows("No single key types"));
    rig.fill("Phrase to type", "Hey you");
    rig.keys("enter");
    assert_eq!(rig.macro_named("Greeting").describe(), "Volume up + Shift + H + 6 more");
    assert!(rig.shows("Default, a macro") || !rig.dirty());

    rig.pick("Button: no button yet", "Sniper");
    rig.pick("Repeat: once", "over and over while held");
    let typed = rig.macro_named("Greeting");
    rig.pick("Timing: timed as I typed it", "as fast as it goes");
    assert!(!rig.macro_named("Greeting").steps.iter().any(|s| matches!(s, Step::Delay(_))));
    let stored = Store::new(rig.dir.clone()).load_macros().unwrap();
    assert!(stored.iter().any(|m| m.name == "Greeting" && m.timing == Timing::Fast && m.typed.is_some()));
    rig.pick("Timing: as fast as it goes", "timed as I typed it");
    assert_eq!(rig.macro_named("Greeting"), typed);
    rig.save();
    let mouse = rig.on_mouse();
    assert_eq!(mouse.slots[1].buttons[0][5], Binding::Macro(1));
    assert!(mouse.macros.values().any(|m| *m == typed));

    // Another button: the first one gets its factory action back.
    rig.click("Button: Sniper");
    rig.keys("b e h enter");
    let factory = rig.read(|v| v.state.factory().buttons[0][5].clone());
    assert_eq!(rig.config().slots[1].buttons[0][5], factory);

    rig.click("Type a phrase");
    rig.fill("Phrase to type", "this is far too long for it");
    rig.keys("enter");
    assert!(rig.shows("Too long for the mouse:") && rig.shows("Greeting is too long for the mouse:"));
    rig.click("Clear");
    assert!(rig.macro_named("Greeting").is_empty());
    rig.click("Delete");
    assert!(rig.shows("1 button that plays it will do nothing"));
    rig.click("Really delete?");
    assert!(!rig.shows("Greeting"));
    assert_eq!(rig.config().slots[1].buttons[0][8], Binding::Disabled);
}

#[gpui::test]
fn the_add_disc_adds_all_kinds_of_things(cx: &mut TestAppContext) {
    let mut rig = Rig::sized(cx, "adding", 1280.0, 820.0, &[tap("One", 4), tap("Two", 5)]);
    rig.click("Macros");
    rig.click("Add");
    assert!(rig.shows("Goes at the end."));
    rig.click("Shortcuts");
    rig.click("Copy, Ctrl + C");
    assert!(rig.shows("Added Copy."));
    rig.click("Mouse");
    rig.click("Double click");
    rig.click("Scroll down, One notch");
    rig.click("Other macros");
    rig.click("Two, A copy of its keys");
    assert_eq!(
        rig.macro_named("One").describe(),
        "A + Ctrl + C + 4 more"
    );
    // Search covers everything, and Enter takes the best match.
    rig.click("Find something to add");
    rig.cx.simulate_input("volume up");
    rig.keys("enter");
    assert_eq!(rig.macro_named("One").steps.last(), Some(&Step::Media { usage: 0xe9, down: false }));
    rig.click("Close");
    rig.click("Scroll down");
    rig.fill("Scrolls at, ms", "0");
    rig.keys("enter");
    assert_eq!(rig.macro_named("One").steps[1], Step::scroll(false, -1));
    rig.click("Remove");
    assert!(!rig.macro_named("One").steps.contains(&Step::scroll(false, -1)));

    rig.click("Two");
    rig.click("Add");
    rig.click("Open an app");
    rig.click("Something else, App, folder or address");
    rig.cx.simulate_input("vlc");
    rig.click("Add it");
    assert!(rig.macro_named("Two").describe().starts_with("B + Win + R"));
    rig.click("Type a phrase");
    rig.cx.simulate_input("hi \u{1f642}");
    rig.keys("enter");
    assert!(rig.shows("cannot type"));
}

#[gpui::test]
fn pauses_spacing_and_colors(cx: &mut TestAppContext) {
    let mut rig = Rig::sized(cx, "gaps", 1280.0, 820.0, &[tap("One", 4)]);
    rig.click("Macros");
    rig.click("Add");
    rig.click("A pause");
    assert_eq!(rig.macro_named("One").steps.last(), Some(&Step::Delay(50)));
    rig.pick("Repeat: once", "over and over while held");
    rig.fill("Pause at the end, ms", "120");
    rig.keys("enter");
    assert_eq!(rig.macro_named("One").steps.last(), Some(&Step::Delay(120)));
    rig.pick("Timing: timed as I typed it", "evenly spaced");
    rig.fill("Apart, ms", "75");
    rig.keys("enter");
    assert_eq!(rig.macro_named("One").steps, [key(4, true), Step::Delay(75), key(4, false), Step::Delay(120)]);
    rig.click("Color");
    rig.click("Green");
    let color = |rig: &mut Rig| Store::new(rig.dir.clone()).load_macros().unwrap()[0].color;
    assert_eq!(color(&mut rig), Some([0x8f, 0xd3, 0xb0]));
    rig.click("No color");
    assert_eq!(color(&mut rig), None);
}

#[gpui::test]
fn a_macro_in_two_parts(cx: &mut TestAppContext) {
    let mut rig = Rig::sized(cx, "parts-of-macro", 1280.0, 820.0, &[tap("One", 4)]);
    rig.click("Macros");
    rig.pick("Repeat: once", "in two parts");
    assert!(rig.shows("Repeat: in two parts") && rig.shows("New keys go in: second part"));
    rig.click("Add");
    assert!(rig.shows("to play when I let go"));
    rig.click("Keys");
    rig.click("B");
    rig.click("Close");
    rig.keys("escape");
    rig.pick("New keys go in: second part", "first part");
    rig.click("Add");
    rig.click("Keys");
    rig.click("C");
    let steps = rig.macro_named("One").steps;
    let wait = steps.iter().position(|s| *s == Step::WaitRelease).unwrap();
    assert!(steps[..wait].contains(&key(6, true)) && steps[wait..].contains(&key(5, true)));
    rig.click("Close");
    rig.keys("escape");
    rig.pick("Repeat: in two parts", "once");
    assert!(!rig.macro_named("One").steps.contains(&Step::WaitRelease));
}

#[gpui::test]
fn odd_macros_are_shown_as_they_are(cx: &mut TestAppContext) {
    let steps = vec![key(4, true), Step::Delay(30), Step::Raw(vec![0x05]), Step::Delay(30), Step::WaitRelease];
    let mut rig = Rig::sized(cx, "odd", 1280.0, 820.0, &[named("Odd", steps.clone())]);
    rig.click("Macros");
    assert!(rig.shows("A, 0 never released"));
    rig.click("An instruction from other software (05)");
    assert_eq!(rig.macro_named("Odd").steps, steps);
    rig.click("Remove");
    assert_eq!(rig.macro_named("Odd").steps, [key(4, true), Step::Delay(60), Step::WaitRelease]);
    rig.click("A, 0 never released");
    rig.pick("Released: never", "at");
    assert_eq!(rig.macro_named("Odd").steps, [key(4, true), Step::Delay(100), key(4, false), Step::WaitRelease]);
}

#[gpui::test]
fn everything_works_from_the_keyboard(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "keyboard");
    let focus = |rig: &mut Rig, label: &str| {
        for _ in 0..80 {
            rig.keys("tab");
            if rig.focused().as_deref() == Some(label) {
                return;
            }
        }
        panic!("tab never reaches {label}");
    };
    focus(&mut rig, "Speed");
    rig.press_and_release("enter");
    assert_eq!(rig.read(|v| v.page()), Page::Speed);
    focus(&mut rig, "Drag speed 1");
    rig.keys("right right left");
    assert_eq!(rig.config().slots[1].dpi[0], 1250);
    focus(&mut rig, "Report rate: 1000");
    rig.press_and_release("space");
    rig.keys("down enter");
    assert_eq!(rig.config().slots[1].interval_ms, 2);
    assert_eq!(rig.focused().as_deref(), Some("Report rate: 500"), "focus comes back to the word");
    focus(&mut rig, "Macros");
    rig.press_and_release("enter");
    focus(&mut rig, "Ctrl + Tab");
    rig.press_and_release("enter");
    let arch = rig.labels().into_iter().find(|l| l.starts_with("Tab, ")).unwrap();
    focus(&mut rig, &arch);
    let before = rig.macro_named("Ctrl + Tab");
    rig.keys("right");
    assert_ne!(rig.macro_named("Ctrl + Tab"), before);
    assert!(rig.focused().unwrap().starts_with("Tab, "));
}

#[gpui::test]
fn everything_that_can_be_pressed_has_a_name(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "names");
    for page in [Page::Buttons, Page::Lights, Page::Speed, Page::Macros, Page::Keys, Page::Glow, Page::Pc] {
        for slot in 0..5 {
            rig.change(|v| {
                v.show_page(page);
                v.show_profile(slot);
            });
            let nodes = rig.nodes();
            assert!(nodes.len() > 9, "{page:?}: {nodes:#?}");
            assert!(nodes.iter().all(|n| !n.label.trim().is_empty() && !n.role.is_empty()), "{nodes:#?}");
        }
    }
    rig.change(|v| {
        v.show_page(Page::Buttons);
        v.choose_button(4);
    });
    assert!(rig.nodes().iter().all(|n| !n.label.trim().is_empty()));
}

#[gpui::test]
fn the_mouse_glides_between_pages_unless_animations_are_off(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "glide");
    let label = "Rear thumb: Empty macro";
    let start = rig.at(label);
    rig.cx.update(|_, cx| cx.set_reduce_motion(false));
    rig.change(|v| v.choose_button(0));
    let soon = rig.at(label);
    assert!((soon.x - start.x).abs() < px(30.0), "it starts where it was");
    rig.cx.executor().advance_clock(Duration::from_millis(700));
    rig.change(|_| {});
    let there = rig.at(label);
    assert!(start.x - there.x > px(150.0));
    rig.cx.update(|_, cx| cx.set_reduce_motion(true));
    rig.keys("escape");
    assert_eq!(rig.at(label), start);
}

#[gpui::test]
fn labels_wait_until_the_mouse_is_in_its_place(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "arrive");
    let label = "Rear thumb: Empty macro";
    rig.change(|v| v.show_page(Page::Speed));
    rig.cx.update(|_, cx| cx.set_reduce_motion(false));
    let later = |rig: &mut Rig, ms| {
        rig.cx.executor().advance_clock(Duration::from_millis(ms));
        rig.change(|_| {});
    };
    rig.nodes();
    rig.change(|v| v.show_page(Page::Buttons));
    assert!(!rig.shows(label), "it only starts to move");
    later(&mut rig, 200);
    assert!(!rig.shows(label), "it is on its way");
    later(&mut rig, 500);
    // They come one frame after it is there, and do not go when the disc moves it aside.
    rig.nodes();
    later(&mut rig, 50);
    assert!(rig.shows(label));
    rig.change(|v| v.choose_button(0));
    later(&mut rig, 50);
    assert!(rig.shows(label));
    // Coming from the keyboard, the mouse slides in from the side.
    rig.change(|v| v.show_page(Page::Keys));
    later(&mut rig, 900);
    rig.nodes();
    rig.change(|v| v.show_page(Page::Buttons));
    later(&mut rig, 200);
    assert!(!rig.shows(label));
}

#[gpui::test]
fn backups_follow_the_disc_when_scrolled_past_their_end(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "many-backups");
    let folder = Store::new(rig.dir.clone()).backup_dir();
    std::fs::create_dir_all(&folder).unwrap();
    for day in 1..=30 {
        std::fs::write(folder.join(format!("2026-11-{day:02} 10-00-00.000.json")), "{}").unwrap();
    }
    rig.click("Default. Profile settings");
    for _ in 0..20 {
        wheel(&mut rig, 440.0, -120.0);
    }
    let inside = inset(&mut rig, "text of backup 29");
    assert!((23.0..60.0).contains(&inside), "{inside}");
}

fn program(name: &str) -> clickhub::desktop::Program {
    clickhub::desktop::Program { name: name.into(), exe: format!("{}.exe", name.to_lowercase()), path: PathBuf::new() }
}

#[gpui::test]
fn settings_page_and_app_profiles(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "settings");
    rig.keys("ctrl-,");
    assert_eq!(rig.read(|v| v.page()), Page::Settings);
    rig.click("Add an app");
    rig.change(|v| v.offer_programs(vec![program("Game"), program("Chat")], vec![program("Paint")]));
    assert!(rig.shows("It gets Default on the mouse."));
    rig.click("Game");
    assert!(rig.shows("Mouse profile for Game: Default"));
    rig.pick("Mouse profile for Game: Default", "Profile 4");
    rig.click("Add an app");
    rig.change(|v| v.offer_programs(vec![program("Game")], vec![program("Paint")]));
    assert!(rig.shows("Game, Profile 4"));
    rig.click("Find an app");
    rig.cx.simulate_input("pain");
    rig.keys("enter");
    let apps = |rig: &Rig| Store::new(rig.dir.clone()).load_settings().unwrap().apps;
    let rules: Vec<_> = apps(&rig).into_iter().map(|r| (r.exe, r.profile)).collect();
    assert_eq!(rules, [("game.exe".to_string(), Some(3)), ("paint.exe".to_string(), Some(1))]);
    rig.click("Remove Game");
    assert_eq!(apps(&rig).len(), 1);

    // Starting with Windows starts the tray, so one needs the other.
    rig.click("Stay in the tray when closed");
    assert!(rig.shows("This only works while ClickHub stays in the tray."));
    rig.click("Start when I sign in");
    assert!(rig.find("Stay in the tray when closed").on && rig.find("Start when I sign in").on);
    rig.click("Stay in the tray when closed");
    assert!(!rig.find("Start when I sign in").on);
}

#[gpui::test]
fn closing_asks_once_about_unsaved_changes(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "closing");
    rig.click("Speed");
    rig.pick("Report rate: 1000", "250");
    assert!(!rig.cx.simulate_close());
    assert!(rig.shows("close again to drop your changes"));
    // Asking wears off.
    rig.cx.executor().advance_clock(Duration::from_secs(9));
    assert!(!rig.cx.simulate_close());
    assert!(rig.cx.simulate_close());
}

#[gpui::test]
fn closing_with_nothing_to_save_just_closes(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "closing-clean");
    assert!(rig.cx.simulate_close());
}

#[gpui::test]
fn profiles_beyond_the_fifth(cx: &mut TestAppContext) {
    let mut rig = Rig::sized(cx, "more-profiles", 1100.0, 700.0, &[]);
    rig.click("Add a profile");
    assert!(rig.shows("It waits on this PC."));
    rig.fill("Profile name", "Extra");
    rig.click("Close");
    assert!(rig.shows("Extra, on this PC. Profile settings"));
    rig.click("Extra, on this PC. Profile settings");
    rig.click("Use it now");
    rig.wait("the swap", |v| !v.state.busy() && v.state.profile_in_use() == Some(5));
    assert_eq!(rig.on_mouse().slots[4].name, "Extra");
    assert!(rig.shows("In use") && rig.shows("Include when cycling profiles"));

    rig.click("Make a copy");
    assert_eq!(rig.read(|v| (v.state.current(), v.state.slot().name.clone())), (6, "Extra copy".into()));
    rig.click("Delete this profile");
    assert!(rig.shows("Extra copy is gone for good."));
    rig.click("Keep it");
    rig.click("Delete this profile");
    rig.click("Yes, delete it");
    assert_eq!(rig.read(|v| v.state.profiles().len()), 6);

    // An app can have any of them, whatever their number.
    rig.keys("ctrl-,");
    rig.click("Add an app");
    rig.change(|v| v.offer_programs(vec![program("Game")], vec![]));
    rig.click("Game");
    rig.pick("Mouse profile for Game: Extra", "Profile 5");
    assert_eq!(Store::new(rig.dir.clone()).load_settings().unwrap().apps[0].profile, Some(4));

    // However many there are, each can be reached.
    rig.change(|v| (0..30).for_each(|_| v.state.new_profile()));
    assert!(!rig.shows("Add a profile"));
    let edge = px(1100.0);
    for n in 1..=20 {
        let label = rig.labels().into_iter().find(|l| *l == format!("Profile {n}") || l.starts_with(&format!("Profile {n},"))).unwrap();
        let at = rig.at(&label);
        assert!(at.x > px(500.0) && at.x < edge && at.y < px(130.0), "{label} is at {at:?}");
        rig.click(&label);
        assert_eq!(rig.read(|v| v.state.current()), n - 1);
    }
}

#[gpui::test]
fn apps_show_their_icon(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "icons");
    let explorer = PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("explorer.exe");
    rig.keys("ctrl-,");
    rig.click("Add an app");
    let with_icon = clickhub::desktop::Program { name: "Files".into(), exe: "explorer.exe".into(), path: explorer };
    rig.change(|v| v.offer_programs(vec![with_icon, program("Game")], vec![]));
    rig.click("Files");
    let kept = Store::new(rig.dir.clone()).icon_file("explorer.exe");
    rig.wait("the icon", |_| kept.exists());
    assert!(rig.shows("Mouse profile for Files: Default"));
    // One without an icon is still there.
    rig.click("Add an app");
    rig.change(|v| v.offer_programs(vec![program("Game")], vec![]));
    rig.click("Game");
    assert!(rig.shows("Mouse profile for Game: Default"));
}

#[gpui::test]
fn the_pc_page_lights_the_pc(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "pc");
    rig.click("PC");
    rig.wait("the temperatures", |v| v.pc.readings().card.is_some());
    for label in ["Processor: 52°", "Graphics card: 45°", "Fan speed: Automatic", "All lights: Rainbow"] {
        rig.find(label);
    }
    assert!(!rig.shows("Profile settings"), "profiles are about the mouse");

    // From the label, a color for everything.
    rig.click("All lights: Rainbow");
    assert!(rig.shows("Choose a light"));
    assert!(rig.all("Cycle").is_empty(), "the card cannot do that");
    rig.click("Breathing");
    rig.fill("Color, as a hex code", "#00c8ff");
    rig.fill("Seconds", "4");
    let lamp = |v: &View| (v.pc.lamp().effect, v.pc.lamp().color, v.pc.lamp().seconds);
    assert_eq!(rig.read(lamp), (Shine::Breathing, [0, 200, 255], 4.0));
    let pc = rig.pc.clone();
    rig.wait("the lights", move |_| pc.lamp(Part::CardFans).is_some_and(|l| l.color == [0, 200, 255] && l.seconds == 4.0));
    rig.keys("escape");
    assert!(!rig.shows("Choose a light"));

    // Part by part, picked on the drawing: the fans at the front, then the logo.
    rig.click("Part by part");
    rig.click_at(point(px(835.0), px(480.0)));
    assert!(rig.find("Fans and cooler: Breathing").on);
    rig.click("Double flash");
    let (x, y) = (px(290.0), px(535.0));
    rig.click("Card logo: Breathing");
    rig.click_at(point(x, y));
    rig.click("Off");
    let effects = rig.read(|v| Part::ALL.map(|p| v.pc.lights().of(p).effect));
    assert_eq!(effects, [Shine::DoubleFlash, Shine::Off, Shine::Breathing]);
    rig.click("All lights together");
    assert_eq!(rig.read(|v| v.pc.lights().logo.effect), Shine::Flash);
}

#[gpui::test]
fn a_hue_dragged_on_the_disc_is_sent_when_it_is_let_go(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "pc-hue");
    rig.change(|v| {
        v.show_page(Page::Pc);
        v.pc.set_color([255, 0, 0]);
        v.choose_light(Part::Fans);
    });
    let pc = rig.pc.clone();
    rig.wait("red", move |_| pc.lamp(Part::CardFans).is_some());
    let before = rig.pc.state.lock().unwrap().shown.len();
    let knob = rig.at("Color, #ff0000");
    rig.cx.simulate_mouse_down(knob, MouseButton::Left, Modifiers::none());
    for y in [200.0, 300.0, 410.0] {
        rig.cx.simulate_mouse_move(point(px(830.0), px(y)), MouseButton::Left, Modifiers::none());
        rig.nodes();
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(rig.pc.state.lock().unwrap().shown.len(), before, "not while dragging");
    rig.cx.simulate_mouse_up(point(px(830.0), px(410.0)), MouseButton::Left, Modifiers::none());
    rig.nodes();
    let pc = rig.pc.clone();
    // The middle of the edge is half-way round the hues.
    rig.wait("the new color", move |_| pc.lamp(Part::CardFans).is_some_and(|l| l.color[0] == 0 && l.color[1] > 240 && l.color[2] > 240));
    rig.keys("escape");
}

#[gpui::test]
fn the_pc_is_there_without_a_mouse(cx: &mut TestAppContext) {
    let mut rig = Rig::unplugged(cx, "pc-alone");
    rig.click("Your PC");
    rig.wait("the temperatures", |v| v.pc.readings().card.is_some());
    rig.click("All lights: Rainbow");
    rig.click("Solid");
    assert!(rig.all("Match the mouse").is_empty(), "there is none to match");
    rig.keys("escape");
    rig.click("Mouse");
    assert!(rig.shows("Plug in your mouse"));
}

#[gpui::test]
fn taking_the_fans_over_from_gigabyte(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "pc-rival");
    rig.pc.state.lock().unwrap().rival = true;
    rig.change(|v| v.show_page(Page::Pc));
    rig.wait("Gigabyte's program", |v| v.pc.readings().rival);
    assert!(rig.shows("Gigabyte Control Center is running the fan lights"));
    rig.click("Take over");
    rig.wait("the fans", |v| !v.pc.readings().rival && !v.pc.is_busy());
    let pc = rig.pc.clone();
    rig.wait("the light", move |_| pc.lamp(Part::Fans).is_some());
    // Changes to the mouse still come first.
    rig.change(|v| v.state.assign(0, 5, Binding::Disabled));
    rig.find("Save");
}

#[gpui::test]
fn each_device_is_a_click_away_and_as_it_was_left(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "dock");
    rig.click("Speed");
    assert!(rig.find("Mouse").on && !rig.find("Keyboard").on);
    rig.click("Keyboard");
    assert_eq!(rig.read(|v| v.page()), Page::Keys);
    assert!(rig.find("Keyboard").on && rig.shows("Profile 1, in use. Profile settings"), "it has its own");
    rig.click("Lights");
    assert_eq!(rig.read(|v| v.page()), Page::Glow);
    rig.click("PC");
    assert_eq!(rig.read(|v| v.page()), Page::Pc);
    rig.click("Keyboard");
    assert_eq!(rig.read(|v| v.page()), Page::Glow);
    rig.click("Settings");
    assert_eq!(rig.read(|v| v.page()), Page::Settings);
    rig.click("Mouse");
    assert_eq!(rig.read(|v| v.page()), Page::Speed);
    // Also with the disc open, which then closes.
    rig.click("Buttons");
    rig.click("Rear thumb: Empty macro");
    rig.click("PC");
    assert!(!rig.shows("Choose an action"));
}

#[gpui::test]
fn keys_are_changed_and_kept(cx: &mut TestAppContext) {
    let mut rig = Rig::sized(cx, "keys", 1280.0, 820.0, &[tap("Hello", 0x0b)]);
    rig.click("Keyboard");
    assert!(rig.shows("Click a key to change what it does."));
    assert!(rig.all("Fn").is_empty(), "Windows never hears of it");

    // From the list.
    rig.click("Caps Lock");
    assert!(rig.shows("Types itself"));
    for not in ["Speed and profiles", "Back to itself"] {
        assert!(rig.all(not).is_empty(), "{not}");
    }
    rig.click("Lock PC, Win + L");
    assert_eq!(rig.kept_keys(), Changes::from([(0x39, Does::Key { mods: 8, usage: 0x0f })]));
    assert!(rig.shows("1 key changed"));

    // By searching for a key, after closing and opening it from its label.
    rig.click("Caps Lock: Lock PC");
    rig.click("Caps Lock is Lock PC");
    rig.click("Find an action");
    rig.cx.simulate_input("backsp");
    rig.keys("enter");
    assert_eq!(rig.kept_keys()[&0x39], Does::Key { mods: 0, usage: 0x2a });

    // Built from its parts, or recorded.
    rig.keys("escape");
    rig.click("Home");
    rig.click("Ctrl");
    assert_eq!(rig.read(|v| v.board.does(0x4a).cloned()), Some(Does::Key { mods: 1, usage: 0 }));
    rig.click("Record a shortcut");
    rig.change(|v| {
        assert_eq!(v.state.recording(), Some(Target::Key(0x4a)));
        for (usage, down) in [(0xe1, true), (0x3e, true), (0x3e, false), (0xe1, false)] {
            v.state.on_key(clickhub::capture::KeyEvent { key: clickhub::score::Key::Key(usage), down, at: Instant::now() });
        }
        v.take_recorded();
    });
    assert_eq!(rig.read(|v| v.board.does(0x4a).cloned()), Some(Does::Key { mods: 2, usage: 0x3e }));

    // A key that is made itself is not changed.
    rig.click("Back to itself");
    assert_eq!(rig.kept_keys().len(), 1);
    rig.change(|v| v.change_key(0x04, Some(Binding::Key { mods: 0, usage: 0x04 })));
    assert_eq!(rig.kept_keys().len(), 1);
}

#[gpui::test]
fn a_key_keeps_its_macro_when_that_gets_another_name(cx: &mut TestAppContext) {
    let mut rig = Rig::sized(cx, "key-macro", 1280.0, 820.0, &[tap("Hello", 0x0b), tap("Bye", 0x05)]);
    rig.click("Keyboard");
    rig.click("Num *");
    rig.click("Macros");
    rig.click("Hello, H");
    assert_eq!(rig.kept_keys(), Changes::from([(0x55, Does::Macro("Hello".into()))]));
    assert!(rig.shows("Num * is Hello"));
    rig.click("Edit this macro");
    assert_eq!(rig.read(|v| v.page()), Page::Macros);
    let id = rig.read(|v| v.board.macro_of(0x55).unwrap());
    // Also when it is for a moment called like another.
    for name in ["Bye", "Bye bye"] {
        rig.change(|v| v.state.rename_macro(id, name));
    }
    assert_eq!(rig.kept_keys()[&0x55], Does::Macro("Bye bye".into()));
    rig.change(|v| v.state.delete_macro(id));
    assert_eq!(rig.kept_keys(), Changes::new(), "the key is itself again");
}

#[gpui::test]
fn the_keyboard_shines_as_chosen(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "glow");
    rig.click("Keyboard");
    rig.wait("what it shines like", |v| v.board.look().effect == Glow::Rain);
    rig.click("Lights");
    assert!(rig.shows("Effect: Rain") && rig.shows("Color #00c8ff") && rig.find("One color").on);
    assert!(rig.deck.last().is_none(), "looking changes nothing");
    let deck = rig.deck.clone();
    let shown = move |test: fn(&clickhub::keyboard::Look) -> bool| {
        let deck = deck.clone();
        move |_: &View| deck.last().is_some_and(|l| test(&l))
    };

    // Pointing at an effect shows it here, and only choosing it sends it.
    rig.click("Choose how it shines");
    assert!(rig.shows("drops fall down the keys"));
    rig.hover("Spin");
    assert!(rig.shows("turns around the middle") && rig.read(|v| v.board.look().effect) == Glow::Rain);
    rig.click("Sideways");
    rig.click("White");
    assert_eq!(rig.read(|v| v.board.color()), [255; 3]);
    // Along the edge of the disc are the hues.
    rig.fill("Color, as a hex code", "#00ffff");
    let handle = rig.at("Color, #00ffff");
    rig.drag(handle, 0.0, 150.0);
    let dragged = rig.read(|v| v.board.color());
    assert!(dragged[2] > 200 && dragged[1] < 60, "{dragged:?}");
    rig.fill("Color, as a hex code", "#ff2ad0");
    rig.fill("Speed, 1 to 15", "12");
    rig.fill("Brightness, percent", "40");
    rig.keys("enter");
    rig.click("Direction: to the right");
    rig.wait("the light", shown(|l| (l.effect, l.color, l.speed, l.brightness, l.backwards) == (Glow::Sideways, [255, 0x2a, 0xd0], 12, 6, true)));
    rig.fill("Color, as a hex code", "#102030");
    rig.wait("the typed color", shown(|l| l.color == [0x10, 0x20, 0x30]));
    rig.click("All colors");
    rig.wait("all colors", shown(|l| l.colorful));

    // Painting: one key, then a row of them in one go.
    rig.click("Key by key");
    assert!(rig.shows("Paint the keys"));
    rig.fill("Color, as a hex code", "#39ff14");
    rig.click("Esc, #102030");
    let from = rig.at("A, #102030");
    rig.drag(from, 120.0, 0.0);
    let green = [0x39, 0xff, 0x14];
    let keys = |v: &View| ["Esc", "A", "S", "D", "Q", "F1"].map(|k| v.board.look().key(place(k).unwrap()));
    assert_eq!(rig.read(keys), [green, green, green, green, [0x10, 0x20, 0x30], [0x10, 0x20, 0x30]]);
    rig.wait("the paint", shown(|l| l.effect == Glow::PerKey && l.key(52) == [0x39, 0xff, 0x14]));
    assert!(rig.all("Home, #102030").is_empty(), "that one cannot be painted");
    rig.click("No light");
    rig.click("Fill Arrows");
    assert_eq!(rig.read(|v| ["Up", "Q"].map(|k| v.board.look().key(place(k).unwrap()))), [[0; 3], [0x10, 0x20, 0x30]]);
    // One color, or all, leaves the painting for a light that has them.
    rig.click("All colors");
    assert_eq!(rig.read(|v| v.board.look().effect), Glow::Cycle);
    rig.click("One color");
    assert_eq!(rig.read(|v| v.board.look().effect), Glow::Solid);
    rig.click("Off");
    rig.wait("dark", shown(|l| l.effect == Glow::Off));
    assert_eq!(rig.book().now().look.effect, Glow::Off);
}

#[gpui::test]
fn a_keyboard_without_its_cable_gets_its_light_later(cx: &mut TestAppContext) {
    let mut rig = Rig::unplugged(cx, "no-cable");
    rig.deck.state.lock().unwrap().here = false;
    rig.click("Your keyboard");
    rig.click("Lights");
    rig.wait("the cable to be missed", |v| v.board.is_here() == Some(false));
    assert!(rig.shows("cable to change its lights"));
    rig.click("Choose how it shines");
    rig.click("Solid");
    rig.deck.state.lock().unwrap().here = true;
    let deck = rig.deck.clone();
    rig.wait("the light", move |_| deck.last().is_some_and(|l| l.effect == Glow::Solid));
    // Its keys can be changed without a mouse too.
    rig.click("Keys");
    rig.click("Page Up");
    rig.click("Media and apps");
    rig.click("Mute");
    assert_eq!(rig.kept_keys(), Changes::from([(0x4b, Does::Media(0xe2))]));
}

#[gpui::test]
fn the_keyboard_is_used_with_the_keyboard(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "deck-keys");
    rig.click("Keyboard");
    for _ in 0..20 {
        rig.keys("tab");
        if rig.focused().as_deref() == Some("Esc") {
            break;
        }
    }
    rig.keys("down down right");
    assert_eq!(rig.focused().as_deref(), Some("Q"));
    rig.press_and_release("enter");
    assert!(rig.shows("Choose an action"));
}

#[gpui::test]
fn the_keyboard_has_profiles_like_the_mouse(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "deck-profiles");
    rig.click("Keyboard");
    rig.wait("what it shines like", |v| v.board.look().effect == Glow::Rain);
    rig.click("Caps Lock");
    rig.click("Lock PC, Win + L");
    rig.keys("escape");
    let deck = rig.deck.clone();
    let shows = move |effect| {
        let deck = deck.clone();
        move |_: &View| deck.last().is_some_and(|l| l.effect == effect)
    };

    // There are five to begin with. An empty one is plain, gets a name, and is in use right away.
    rig.click("Profile 5");
    rig.click("Profile 2");
    rig.wait("its light", shows(Glow::Solid));
    rig.click("Profile 2, in use. Profile settings");
    assert!(!rig.shows("Delete this profile"), "there are always five");
    rig.fill("Profile name", "Games");
    assert!(rig.shows("No key changed"));
    rig.click("Change keys");
    assert!(rig.shows("Games, in use. Profile settings") && rig.all("Caps Lock").len() == 1, "that key is itself here");
    rig.click("Lights");
    rig.click("Choose how it shines");
    rig.click("Spin");
    rig.click("Close");
    rig.wait("the other light", shows(Glow::Spin));
    assert!(rig.find("Profile 2, Games").on);

    // Back to the first, which kept both.
    rig.click("Profile 1");
    rig.wait("the first light", shows(Glow::Rain));
    rig.click("Keys");
    assert!(rig.shows("Caps Lock is Lock PC"));
    let book = rig.book();
    assert_eq!((book.current, book.profiles.len(), book.profiles[&1].name.as_str()), (0, 5, "Games"));

    rig.click("Profile 1, in use. Profile settings");
    assert!(rig.shows("1 key changed") && rig.shows("Rain in #00c8ff"));
    rig.click("Make a copy");
    assert_eq!(rig.book().current, 5);
    assert_eq!(rig.kept_keys().len(), 1);
    rig.click("Reset to factory settings");
    rig.click("Yes, reset it");
    assert!(rig.kept_keys().is_empty());
    rig.click("Profile 6, in use. Profile settings");
    rig.click("Delete this profile");
    rig.click("Yes, delete it");
    assert_eq!((rig.book().current, rig.book().profiles.len()), (4, 5));

    // The mouse still has its own.
    rig.click("Mouse");
    assert!(rig.shows("Default. Profile settings"));
}

#[gpui::test]
fn apps_have_a_profile_of_the_keyboard_too(cx: &mut TestAppContext) {
    let mut rig = Rig::sized(cx, "deck-apps", 1100.0, 700.0, &[]);
    rig.click("Keyboard");
    rig.wait("what it shines like", |v| v.board.look().effect == Glow::Rain);
    rig.click("Lights");
    rig.click("Choose how it shines");
    rig.click("Snake");
    rig.click("Close");
    rig.click("Profile 2");
    rig.click("Profile 2, in use. Profile settings");
    rig.fill("Profile name", "Games");
    rig.click("Close");
    rig.click("Keys");
    rig.click("Caps Lock");
    rig.click("Lock PC, Win + L");
    rig.keys("escape");
    rig.click("Settings");
    rig.click("Add an app");
    rig.change(|v| v.offer_programs(vec![program("Game")], vec![]));
    assert!(rig.shows("It gets Games on the keyboard."));
    rig.click("Game");
    assert!(rig.shows("Mouse profile for Game: as it is") && rig.shows("Keyboard profile for Game: Games"));
    rig.pick("Mouse profile for Game: as it is", "Profile 3");
    let rule = |rig: &Rig| Store::new(rig.dir.clone()).load_settings().unwrap().apps.first().map(|r| (r.profile, r.keyboard));
    assert_eq!(rule(&rig), Some((Some(2), Some(1))));
    rig.pick("Mouse profile for Game: Profile 3", "as it is");
    assert_eq!(rule(&rig), Some((None, Some(1))));

    // Its keys come at once, and its light if it stays in front.
    rig.click("Keyboard");
    rig.click("Profile 1");
    let deck = rig.deck.clone();
    rig.wait("the first light", move |_| deck.last().is_some_and(|l| l.effect == Glow::Snake));
    assert!(rig.kept_keys().is_empty());
    rig.change(|v| v.app_in_front("other.exe".into()));
    assert_eq!(rig.book().current, 0);
    rig.change(|v| v.app_in_front("game.exe".into()));
    assert_eq!((rig.book().current, rig.kept_keys().len()), (1, 1));
    let deck = rig.deck.clone();
    rig.wait("the light of the app", move |_| deck.last().is_some_and(|l| l.effect == Glow::Solid));

    // With the profile goes the app that had nothing else.
    rig.click("Add a profile");
    rig.click("Close");
    rig.click("Profile 2, Games");
    rig.click("Games, in use. Profile settings");
    rig.click("Delete this profile");
    rig.click("Yes, delete it");
    assert_eq!(rule(&rig), None);
}

#[gpui::test]
fn keys_turn_the_lights_and_the_window_follows(cx: &mut TestAppContext) {
    let mut rig = Rig::new(cx, "turning");
    rig.click("Keyboard");
    rig.click("Page Up");
    rig.click("Keyboard lights");
    rig.click("Next light effect");
    assert_eq!(rig.kept_keys(), Changes::from([(0x4b, Does::Turn(Turn::Effect))]));
    rig.keys("escape");
    assert!(rig.shows("Page Up is Next light effect"));
    rig.click("Home");
    rig.click("Find an action");
    rig.cx.simulate_input("keyboard prof");
    rig.keys("enter");
    assert_eq!(rig.kept_keys()[&0x4a], Does::Turn(Turn::Profile));
    rig.keys("escape");

    // The tray does it, and only writes it down.
    let store = Store::new(rig.dir.clone());
    let mut book = rig.book();
    book.turn(Turn::Effect);
    let now = book.now().look.effect;
    store.save_keyboard(&book).unwrap();
    rig.wait("the window to notice", move |v| v.board.look().effect == now);
    // What is chosen again is sent again, as the light key may have changed it.
    rig.click("Lights");
    rig.click("Choose how it shines");
    let sent = rig.deck.state.lock().unwrap().shown.len();
    rig.click(now.name());
    let deck = rig.deck.clone();
    rig.wait("it to be sent", move |_| deck.state.lock().unwrap().shown.len() > sent);
}

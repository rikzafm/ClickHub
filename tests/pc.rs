//! The lights and temperatures of the PC, with a pretend one.
mod common;

use clickhub::onboard::{self, Light};
use clickhub::pc::{Effect, Keeper, Lamp, Lights, News, Part, Pc, Processor, Saved, stay};
use clickhub::state::Action;
use clickhub::store::Store;
use common::FakePc;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

struct Rig {
    pc: Pc,
    fake: FakePc,
    store: Store,
    dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    fn with(test: &str, saved: Option<&str>, lit: bool, set: impl FnOnce(&FakePc)) -> Self {
        let dir = std::env::temp_dir().join(format!("clickhub-pc-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(saved) = saved {
            std::fs::write(dir.join("pc.json"), saved).unwrap();
        }
        let (fake, store) = (FakePc::new(), Store::new(dir.clone()));
        set(&fake);
        let pc = Pc::new(Box::new(fake.clone()), store.clone(), lit, || {});
        Self { pc, fake, store, dir }
    }

    fn new(test: &str) -> Self {
        Self::with(test, None, false, |_| {})
    }

    fn wait(&mut self, what: &str, ready: impl Fn(&Pc, &FakePc) -> bool) {
        let start = Instant::now();
        while !ready(&self.pc, &self.fake) {
            assert!(start.elapsed() < Duration::from_secs(12), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
            self.pc.handle_events();
        }
    }

    fn count(&self) -> usize {
        self.fake.state.lock().unwrap().shown.len()
    }
}

/// Long enough for a change to be sent.
fn a_while() {
    std::thread::sleep(Duration::from_millis(600));
}

#[test]
fn nothing_is_touched_until_a_light_is_chosen() {
    let mut rig = Rig::new("untouched");
    rig.pc.watch(true);
    rig.wait("the temperatures", |pc, _| pc.readings().card == Some(45) && pc.readings().processor == Processor::Degrees(52));
    rig.pc.apply();
    a_while();
    assert_eq!(rig.count(), 0);
    assert!(rig.store.load_pc().unwrap().is_none());
}

#[test]
fn a_drag_through_many_colors_is_sent_once() {
    let mut rig = Rig::new("drag");
    for i in 0..100 {
        rig.pc.set_color([i, 0, 255]);
        rig.pc.apply();
    }
    rig.wait("the lights", |_, fake| fake.lamp(Part::CardFans).is_some());
    a_while();
    assert_eq!(rig.count(), 3, "once for each part");
    for part in Part::ALL {
        let lamp = rig.fake.lamp(part).unwrap();
        assert_eq!((lamp.effect, lamp.color), (Effect::Solid, [99, 0, 255]), "a rainbow has no color of its own");
    }
    // The same again is not news to the hardware.
    rig.pc.edit(|l| l.color = [1, 2, 3]);
    rig.pc.edit(|l| l.color = [99, 0, 255]);
    rig.pc.apply();
    a_while();
    assert_eq!(rig.count(), 3);
    assert_eq!(rig.store.load_pc().unwrap().unwrap().lights.fans.color, [99, 0, 255]);
}

#[test]
fn parts_are_set_one_by_one_and_only_the_fans_know_every_effect() {
    let mut rig = Rig::new("parts");
    assert_eq!(rig.pc.effects().count(), 5);
    rig.pc.set_apart(true);
    assert_eq!(rig.pc.effects().count(), 7);
    rig.pc.edit(|l| l.effect = Effect::Cycle);
    rig.pc.pick(Part::Logo);
    assert_eq!(rig.pc.effects().count(), 5);
    rig.pc.set_color([255, 0, 0]);
    rig.pc.apply();
    let lights = *rig.pc.lights();
    assert_eq!([lights.fans.effect, lights.logo.effect, lights.card_fans.effect], [Effect::Cycle, Effect::Solid, Effect::Rainbow]);
    // Together again, all follow the fans, in what the card can do too.
    rig.pc.set_apart(false);
    let lights = *rig.pc.lights();
    assert_eq!([lights.fans, lights.logo], [lights.card_fans; 2]);
    assert_eq!(lights.fans.effect, Effect::Rainbow);
}

#[test]
fn a_light_can_match_the_mouse() {
    let mut rig = Rig::new("match");
    let light = |effect| Light { effect, color: [1, 2, 3], period_ms: 60_000, brightness: 0 };
    rig.pc.match_mouse(&light(onboard::Effect::Breathing));
    assert_eq!(*rig.pc.lamp(), Lamp { effect: Effect::Breathing, color: [1, 2, 3], seconds: 20.0, brightness: 1 });
    rig.pc.match_mouse(&light(onboard::Effect::Cycle));
    assert_eq!(rig.pc.lamp().effect, Effect::Rainbow);
    rig.pc.match_mouse(&light(onboard::Effect::Other(9)));
    assert_eq!(rig.pc.lamp().effect, Effect::Rainbow, "what is not known is left alone");
}

#[test]
fn gigabytes_program_keeps_the_fans_until_it_is_taken_over() {
    let mut rig = Rig::with("rival", None, false, |fake| fake.state.lock().unwrap().rival = true);
    rig.pc.set_color([0, 255, 0]);
    rig.pc.apply();
    rig.wait("the card", |pc, fake| fake.lamp(Part::CardFans).is_some() && pc.readings().rival);
    assert_eq!(rig.fake.lamp(Part::Fans), None);
    assert_eq!(rig.pc.advice(true, true).action, Some(Action::TakeOverFans));
    rig.pc.take_over();
    assert!(rig.pc.is_busy());
    rig.wait("the fans", |pc, fake| fake.lamp(Part::Fans).is_some() && !pc.is_busy() && !pc.readings().rival);
    assert_eq!(rig.fake.lamp(Part::Fans).unwrap().color, [0, 255, 0]);
    assert_eq!(rig.pc.advice(true, true).action, None);
}

#[test]
fn fans_are_handed_back_when_gigabytes_program_starts() {
    let fake = FakePc::new();
    let mut keeper = Keeper::new(Box::new(fake.clone()));
    keeper.want(Lights::default());
    keeper.look();
    assert!(keeper.light(Instant::now()).unwrap());
    fake.state.lock().unwrap().rival = true;
    for _ in 0..3 {
        keeper.look();
        assert!(!keeper.light(Instant::now()).unwrap());
    }
    assert_eq!(fake.state.lock().unwrap().released, 1, "once is enough");
    fake.state.lock().unwrap().rival = false;
    keeper.look();
    keeper.light(Instant::now()).unwrap();
    let shown = fake.state.lock().unwrap().shown.iter().filter(|s| s.0 == Part::Fans).count();
    assert_eq!(shown, 2);
}

#[test]
fn a_controller_that_fails_gets_to_rest() {
    let fake = FakePc::new();
    fake.state.lock().unwrap().broken = true;
    let mut keeper = Keeper::new(Box::new(fake.clone()));
    keeper.want(Lights::default());
    let start = Instant::now();
    assert!(keeper.light(start).is_err());
    assert!(!keeper.light(start + Duration::from_secs(1)).unwrap(), "not again right away");
    // After three times it is left alone, until something else is asked for.
    for i in 1..8 {
        let _ = keeper.light(start + Duration::from_secs(11 * i));
    }
    fake.state.lock().unwrap().broken = false;
    assert!(!keeper.light(start + Duration::from_secs(200)).unwrap());
    assert!(!keeper.is_waiting());
    let red = Lamp { effect: Effect::Solid, color: [255, 0, 0], ..Lamp::default() };
    keeper.want(Lights { fans: red, logo: red, card_fans: red });
    assert!(keeper.light(start + Duration::from_secs(300)).unwrap());
    assert_eq!(fake.lamp(Part::Logo), Some(red));
}

#[test]
fn failures_are_said_and_forgotten_once_it_works() {
    let mut rig = Rig::with("broken", None, false, |fake| fake.state.lock().unwrap().broken = true);
    rig.pc.set_color([1, 2, 3]);
    rig.pc.apply();
    rig.wait("the failure", |pc, _| pc.advice(true, true).text.contains("did not answer"));
    rig.fake.state.lock().unwrap().broken = false;
    // The controllers rest for a while before they are tried again.
    rig.wait("it to work after all", |pc, _| pc.advice(true, true).text == "These stay on with ClickHub closed.");
}

#[test]
fn saved_lights_come_back_unless_they_are_on_already() {
    let saved = r#"{"apart":true,"fans":{"effect":"Solid","color":[1,2,3],"seconds":6,"brightness":100},"logo":{"effect":"Cycle","seconds":9000}}"#;
    let mut rig = Rig::with("saved", Some(saved), false, |_| {});
    rig.wait("the lights", |_, fake| fake.lamp(Part::CardFans).is_some());
    assert_eq!(rig.fake.lamp(Part::Fans).unwrap().color, [1, 2, 3]);
    // What the card cannot do, or nobody can, is made into something it can.
    let logo = rig.fake.lamp(Part::Logo).unwrap();
    assert_eq!((logo.effect, logo.seconds), (Effect::Rainbow, 20.0));
    assert!(rig.pc.advice(false, true).text.contains("sign in"));

    let mut rig = Rig::with("lit", Some(saved), true, |_| {});
    a_while();
    assert_eq!(rig.count(), 0, "the tray icon did it");
    rig.pc.edit(|l| l.color = [9, 9, 9]);
    rig.pc.apply();
    a_while();
    assert_eq!(rig.count(), 1, "only what changed");
}

#[test]
fn a_damaged_file_is_said_and_not_shown() {
    let rig = Rig::with("damaged", Some("{ nonsense"), false, |_| {});
    assert!(rig.pc.advice(true, true).text.contains("pc.json"));
    assert_eq!(*rig.pc.lights(), Saved::default().lights);
}

#[test]
fn the_driver_is_installed_when_asked_and_a_no_is_fine() {
    let mut rig = Rig::with("driver", None, false, |fake| {
        let mut s = fake.state.lock().unwrap();
        (s.processor, s.refuses) = (Processor::NeedsSetup, true);
    });
    rig.pc.watch(true);
    rig.wait("the question", |pc, _| pc.readings().processor == Processor::NeedsSetup);
    assert!(rig.pc.advice(true, true).text.contains("Show it"));
    rig.pc.set_up();
    rig.wait("the no", |pc, _| !pc.is_busy());
    assert!(rig.pc.advice(true, true).text.contains("nothing was changed"));
    rig.fake.state.lock().unwrap().refuses = false;
    rig.pc.set_up();
    rig.wait("the temperature", |pc, _| pc.readings().processor == Processor::Degrees(52));
}

#[test]
fn a_rainbow_on_the_fans_is_taken_over_when_the_window_opens() {
    let rainbow = r#"{"fans":{"effect":"Rainbow"},"logo":{"effect":"Rainbow"},"card_fans":{"effect":"Rainbow"}}"#;
    let mut rig = Rig::with("handover", Some(rainbow), true, |_| {});
    rig.wait("the fans", |_, fake| fake.lamp(Part::Fans).is_some());
    a_while();
    assert_eq!(rig.count(), 1, "the card plays its own");
    assert!(rig.pc.advice(true, false).text.contains("tray icon"));
    rig.pc.leave();
    assert_eq!(rig.fake.state.lock().unwrap().left, 1);
}

#[test]
fn the_tray_goes_on_where_the_window_stops() {
    let dir = std::env::temp_dir().join(format!("clickhub-pc-{}-tray", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (fake, store) = (FakePc::new(), Store::new(dir.clone()));
    store.save_pc(&Saved::default()).unwrap();
    let open = Arc::new(AtomicBool::new(true));
    let (tell, news) = mpsc::channel();
    let (hardware, shelf, is_open) = (Box::new(fake.clone()), store.clone(), open.clone());
    let tray = std::thread::spawn(move || stay(hardware, &shelf, &news, || is_open.load(Ordering::Relaxed)));
    let shown = || fake.state.lock().unwrap().shown.len();
    let wait = |what: &str, ready: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < Duration::from_secs(8), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    a_while();
    assert_eq!(shown(), 0, "the window does it");
    // What was changed in the window meanwhile counts.
    let mut saved = Saved::default();
    saved.lights.fans.seconds = 3.0;
    store.save_pc(&saved).unwrap();
    open.store(false, Ordering::Relaxed);
    wait("the rainbow", &|| fake.lamp(Part::Fans).is_some_and(|l| l.seconds == 3.0));
    let rested = fake.state.lock().unwrap().rested;
    open.store(true, Ordering::Relaxed);
    wait("it to stop", &|| fake.state.lock().unwrap().rested > rested);
    open.store(false, Ordering::Relaxed);
    let before = shown();
    wait("it to go on", &|| shown() > before);
    // After sleep everything is set again.
    let before = shown();
    tell.send(News::Woke).unwrap();
    wait("all three parts", &|| shown() >= before + 3);
    let (done, is_done) = mpsc::channel();
    tell.send(News::Quit(done)).unwrap();
    is_done.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(fake.state.lock().unwrap().left, 1);
    tray.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

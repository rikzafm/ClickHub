//! The whole app with a pretend mouse, a pretend PC and a throwaway folder. Nothing you do here
//! reaches a real mouse, the PC's lights, your real macros or Windows' settings: `cargo run --example demo`.
//!
//! `cargo run --example demo -- --tray notepad.exe:4` is the tray alone, with profile 4 for Notepad.
#[path = "../tests/common/mod.rs"]
mod common;

use clickhub::switcher::AppRule;
use clickhub::board::{Book, Profile};
use clickhub::keyboard::Look;
use clickhub::{store::Settings, store::Store, tray, ui};
use common::{FakeDeck, FakeMouse, FakePc};

/// Those of the pretend mouse's profile, in the order its button steps through them.
const SPEEDS: [u16; 3] = [1200, 2400, 3200];

fn main() {
    let dir = std::env::temp_dir().join(format!("clickhub-demo-{}", std::process::id()));
    println!("Macros and backups of this demo are in {}", dir.display());
    let (mouse, store) = (FakeMouse::new(), Store::new(dir));
    let plug = mouse.clone();
    let open = Box::new(move || Ok(Box::new(plug.clone()) as Box<_>));
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--tray") {
        let rule = |a: &String| {
            let mut parts = a.split(':');
            let exe = parts.next()?;
            let mut id = || parts.next()?.parse::<usize>().ok()?.checked_sub(1);
            Some(AppRule { exe: exe.into(), name: exe.into(), profile: Some(id()?), keyboard: id() })
        };
        store.save_settings(&Settings { apps: args.iter().filter_map(rule).collect(), ..Default::default() }).unwrap();
        {
            let mut state = mouse.state.lock().unwrap();
            (state.mode, state.slot) = (1, 2);
        }
        let pressed = mouse.clone();
        // The keyboard has two profiles, of which the second is Rain.
        let mut book = Book::default();
        let rain = Look { effect: clickhub::keyboard::Effect::Rain, ..Look::default() };
        book.profiles.insert(1, Profile { look: rain, ..Profile::default() });
        store.save_keyboard(&book).unwrap();
        let deck = FakeDeck::new();
        let shown = deck.clone();
        std::thread::spawn(move || {
            let (mut last, mut lights) = (0, 0);
            loop {
                let now = mouse.state.lock().unwrap().slot;
                if std::mem::replace(&mut last, now) != now {
                    println!("The pretend mouse is on profile {now}");
                }
                for look in shown.state.lock().unwrap().shown.iter().skip(lights) {
                    println!("The pretend keyboard shows {}", look.effect.name());
                    lights += 1;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        // A press of the pretend mouse's speed button now and then.
        let presses = pressed.clone();
        std::thread::spawn(move || {
            for dpi in SPEEDS.into_iter().cycle() {
                std::thread::sleep(std::time::Duration::from_millis(if dpi == SPEEDS[0] { 4000 } else { 700 }));
                presses.press_speed(dpi);
            }
        });
        let listener = Box::new(move || Ok(Box::new(pressed.clone()) as Box<_>));
        return tray::run(open, listener, Box::new(FakePc::new()), Box::new(deck), store);
    }
    gpui_platform::application().run(move |cx| {
        ui::init(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let devices = ui::Devices { mouse: open, keyboard: Box::new(FakeDeck::new()), pc: Box::new(FakePc::new()), lit: false };
        ui::open_window(devices, store, ui::Life::Demo, cx).detach();
    });
}

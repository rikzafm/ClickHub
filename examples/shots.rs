//! Draws the app's screens with the real renderer and a pretend mouse:
//! `cargo run --example shots -- <folder> [width height] [name…]`.
#[path = "../tests/common/mod.rs"]
mod common;

use clickhub::macros::{Macro, Repeat, Step};
use clickhub::onboard::{Binding, Effect};
use clickhub::store::{NamedMacro, Store, Timing};
use clickhub::pc::{self, Part, Processor};
use clickhub::ui::{self, Devices, Life, MenuKey, Page, Typing, View};
use common::{FakeDeck, FakeMouse, FakePc, dump};
use gpui::{AppContext, AsyncApp, Context, Window, WindowHandle, px, size};
use std::time::Duration;

type Step_ = fn(&mut View, &mut Window, &mut Context<View>);

struct Shot {
    name: &'static str,
    slot: usize,
    g_hub: bool,
    offline: bool,
    /// Gigabyte Control Center has the fan lights.
    rival: bool,
    /// The driver for the processor's temperature is there.
    driver: bool,
    act: Step_,
}

const fn shot(name: &'static str, act: Step_) -> Shot {
    Shot { name, slot: 1, g_hub: false, offline: false, rival: false, driver: true, act }
}

fn named(view: &View, name: &str) -> u32 {
    let ids = view.state.config().unwrap().macros.keys();
    ids.copied().find(|id| view.state.sheet(*id).name == name).unwrap()
}

fn open_macro(v: &mut View, name: &str, event: Option<usize>) {
    v.show_page(Page::Macros);
    let id = named(v, name);
    v.show_macro(id);
    v.select_event(event);
}

fn shots() -> Vec<Shot> {
    vec![
        shot("01-buttons", |_, _, _| {}),
        shot("02-choosing-an-action", |v, _, _| {
            v.choose_button(3);
            v.open_group(0);
        }),
        shot("03-lights", |v, _, _| {
            v.show_page(Page::Lights);
            v.state.edit_light(0, true, |l| {
                (l.effect, l.color, l.period_ms) = (Effect::Breathing, [0, 200, 255], 4000);
            });
            v.state.save();
        }),
        shot("04-speed", |v, _, _| v.show_page(Page::Speed)),
        shot("05-empty-macro", |v, _, _| open_macro(v, "Empty macro", None)),
        shot("06-finished-macro", |v, _, _| open_macro(v, "Ctrl + W", None)),
        shot("07-changing-one-key", |v, _, _| open_macro(v, "Ctrl + W", Some(1))),
        shot("08-held-until-you-let-go", |v, _, _| open_macro(v, "Shift", Some(0))),
        Shot {
            slot: 2,
            ..shot("09-unsaved-changes", |v, _, _| {
                for (button, mods, usage) in [(3, 1, 0x1a), (4, 3, 0x17), (5, 8, 0x07)] {
                    v.state.assign(0, button, Binding::Key { mods, usage });
                }
                v.state.assign(0, 8, Binding::Media(0xe2));
            })
        },
        Shot { slot: 3, ..shot("10-profile-and-backups", |v, _, _| v.open_profile()) },
        Shot { slot: 4, g_hub: true, ..shot("11-g-hub-in-control", |_, _, _| {}) },
        Shot { offline: true, ..shot("12-no-mouse-connected", |_, _, _| {}) },
        shot("keyboard-Keys", |v, _, _| keys(v)),
        shot("keyboard-Key", |v, _, _| {
            keys(v);
            v.choose_key(0x4a);
        }),
        shot("keyboard-Lights", |v, _, _| glow(v, clickhub::keyboard::Effect::Sideways)),
        shot("keyboard-KeyByKey", |v, _, _| painted(v)),
        shot("keyboard-Profile", |v, _, _| {
            keys(v);
            v.board.rename_profile("Work");
            for _ in 0..3 {
                v.board.new_profile();
            }
            v.board.show_profile(0);
            v.open_profile();
        }),
        shot("keyboard-Turning", |v, _, _| {
            keys(v);
            for _ in 0..2 {
                v.board.copy_profile();
            }
            v.board.change(0x4e, Some(clickhub::remap::Does::Turn(clickhub::remap::Turn::Effect)), None);
            v.choose_key(0x4e);
        }),
        shot("keyboard-Pick", |v, _, _| {
            glow(v, clickhub::keyboard::Effect::Sideways);
            v.open_glow();
        }),
        shot("keyboard-AllColors", |v, _, _| colors(v, clickhub::keyboard::Effect::Sideways)),
        shot("keyboard-Paint", |v, _, _| {
            painted(v);
            v.open_glow();
        }),
        shot("keyboard-Off", |v, _, _| glow(v, clickhub::keyboard::Effect::Off)),
        shot("pc-Main", |v, _, _| v.show_page(Page::Pc)),
        shot("pc-Solid", |v, _, _| shine(v, pc::Effect::Breathing, [0xff, 0xc8, 0])),
        shot("pc-Off", |v, _, _| shine(v, pc::Effect::Off, [0xff, 0x7f, 0x50])),
        shot("pc-Pick", |v, _, _| {
            shine(v, pc::Effect::Solid, [0x2f, 0x7b, 0xff]);
            v.choose_light(Part::Fans);
        }),
        shot("pc-Parts", |v, _, _| parts(v)),
        shot("pc-Card", |v, _, _| {
            parts(v);
            v.choose_light(Part::Logo);
        }),
        Shot { rival: true, ..shot("pc-Gigabyte", |v, _, _| v.show_page(Page::Pc)) },
        Shot { driver: false, ..shot("pc-Setup", |v, _, _| v.show_page(Page::Pc)) },
    ]
}

fn keys(v: &mut View) {
    v.show_page(Page::Keys);
    v.board.edit(|l| (l.effect, l.color) = (clickhub::keyboard::Effect::Rain, [0, 200, 255]));
    let tab = named(v, "Ctrl + Tab");
    let changes = [
        (0x39, Binding::Key { mods: 0, usage: 0x2a }), (0x4a, Binding::Key { mods: 0x0a, usage: 0x16 }), (0x4b, Binding::Key { mods: 8, usage: 0x0f }),
        (0x55, Binding::Macro(tab)), (0xe4, Binding::Media(0xcd)), (0x3d, Binding::Key { mods: 8, usage: 0x2b }), (0x62, Binding::Media(0xe2)),
    ];
    for (key, action) in changes {
        v.change_key(key, Some(action));
    }
}

fn painted(v: &mut View) {
    glow(v, clickhub::keyboard::Effect::PerKey);
    v.board.edit(|l| {
        for (usage, place) in clickhub::keyboard::lights() {
            l.set_key(place, match usage {
                0x1a | 0x04 | 0x16 | 0x07 => [0xff, 0x2a, 0x1f],
                0x4f..=0x52 => [0x39, 0xff, 0x14],
                0x53..=0x63 => [0x2f, 0x5b, 0xff],
                _ => [0x3a, 0x2c, 0x22],
            });
        }
    });
}

fn colors(v: &mut View, effect: clickhub::keyboard::Effect) {
    glow(v, effect);
    v.board.edit(|l| (l.colorful, l.speed) = (true, 2));
}

fn glow(v: &mut View, effect: clickhub::keyboard::Effect) {
    v.show_page(Page::Glow);
    v.board.edit(|l| (l.effect, l.color, l.colorful) = (effect, [0, 200, 255], false));
}

fn shine(v: &mut View, effect: pc::Effect, color: [u8; 3]) {
    v.show_page(Page::Pc);
    v.pc.edit(|l| (l.effect, l.color) = (effect, color));
}

fn parts(v: &mut View) {
    v.show_page(Page::Pc);
    v.pc.set_apart(true);
    for (part, color) in [(Part::Logo, [0, 0xc8, 0xff]), (Part::CardFans, [0xff, 0x3d, 0x9a]), (Part::Fans, [0x8a, 0x5c, 0xff])] {
        v.pc.pick(part);
        v.pc.set_color(color);
    }
}

/// A folder with the macros and backups that the screens show.
fn prepare(dir: &std::path::Path) -> Store {
    let _ = std::fs::remove_dir_all(dir);
    let store = Store::new(dir.to_path_buf());
    let key = |usage, down| Step::Key { usage, down };
    let chord = |a: u8, b: u8| {
        let wait = || Step::Delay(50);
        vec![key(a, true), wait(), key(b, true), wait(), key(b, false), wait(), key(a, false)]
    };
    let library = [
        ("Empty macro", vec![]),
        ("Ctrl + Tab", chord(0xe0, 0x2b)),
        ("Shift", vec![key(0xe1, true), Step::WaitRelease, key(0xe1, false)]),
        ("Ctrl + W", chord(0xe0, 0x1a)),
    ];
    let library = library.map(|(name, steps)| {
        let body = Macro { steps, ..Default::default() };
        NamedMacro { name: name.into(), body, ..Default::default() }
    });
    store.save_macros(&library).unwrap();
    std::fs::create_dir_all(store.backup_dir()).unwrap();
    let text = serde_json::to_vec(&dump()).unwrap();
    for stamp in ["2026-12-31 03-50-00", "2026-12-31 01-12-00", "2026-12-29 22-41-00", "2026-12-24 18-05-00"] {
        std::fs::write(store.backup_dir().join(format!("{stamp}.000.json")), &text).unwrap();
    }
    store
}

async fn settle(window: WindowHandle<View>, cx: &mut AsyncApp, ready: impl Fn(&View) -> bool) {
    for _ in 0..2000 {
        let done = window.update(cx, |v, _, cx| {
            v.pump(cx);
            ready(v)
        });
        if done.unwrap() {
            return;
        }
        cx.background_executor().timer(Duration::from_millis(3)).await;
    }
    panic!("nothing happened");
}

async fn take(shot: Shot, folder: String, w: f32, h: f32, scale: f32, cx: &mut AsyncApp) {
    let dir = std::env::temp_dir().join(format!("clickhub-shots-{}-{}", std::process::id(), shot.name));
    let store = prepare(&dir);
    let mouse = FakeMouse::new();
    {
        let mut state = mouse.state.lock().unwrap();
        (state.unplugged, state.dpi) = (shot.offline, 3200);
        if !shot.g_hub {
            (state.mode, state.slot) = (1, 2);
        }
    }
    let computer = FakePc::new();
    {
        let mut state = computer.state.lock().unwrap();
        state.rival = shot.rival;
        if !shot.driver {
            state.processor = Processor::NeedsSetup;
        }
    }
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds {
            origin: gpui::point(px(-10_000.0), px(-10_000.0)),
            size: size(px(w), px(h)),
        })),
        focus: false,
        show: true,
        ..Default::default()
    };
    let opened = cx.update(|cx| {
        cx.open_window(options, move |window, cx| {
            let open = Box::new(move || Ok(Box::new(mouse.clone()) as Box<_>));
            let devices = Devices { mouse: open, keyboard: Box::new(FakeDeck::new()), pc: Box::new(computer), lit: false };
            cx.new(|cx| View::new(devices, store, Life::Test, window, cx))
        })
    });
    let window = opened.await.unwrap();
    if scale != 1.0 {
        let hwnd = window.update(cx, |_, window, _| {
            let handle = raw_window_handle::HasWindowHandle::window_handle(window).unwrap().as_raw();
            let raw_window_handle::RawWindowHandle::Win32(h) = handle else { panic!("not Windows") };
            h.hwnd.get()
        });
        let dpi = (96.0 * scale) as usize;
        let place = windows_sys::Win32::Foundation::RECT { left: -10_000, top: -10_000, right: -8_000, bottom: -9_000 };
        // SAFETY: what Windows sends when a window moves to another display; `place` outlives the call.
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_DPICHANGED};
            SendMessageW(hwnd.unwrap() as _, WM_DPICHANGED, dpi << 16 | dpi, &raw const place as isize);
        }
        cx.background_executor().timer(Duration::from_millis(50)).await;
    }
    window.update(cx, |_, window, _| window.resize(size(px(w), px(h)))).unwrap();
    cx.background_executor().timer(Duration::from_millis(50)).await;
    // Everything goes straight to where it belongs, and lights stay at the start of their cycle.
    cx.update(|cx| cx.set_reduce_motion(true));
    if !shot.offline {
        settle(window, cx, |v| v.state.config().is_some() && v.state.connected()).await;
        window
            .update(cx, |v, window, cx| {
                v.show_profile(shot.slot);
                (shot.act)(v, window, cx);
            })
            .unwrap();
        settle(window, cx, |v| !v.state.busy() && (v.page() != Page::Pc || v.pc.readings().card.is_some())).await;
    }
    if shot.name.contains("real") {
        // Icons are read in the background, once they are drawn.
        for _ in 0..3 {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
            cx.background_executor().timer(Duration::from_millis(300)).await;
        }
    }
    let mut image = None;
    for _ in 0..3 {
        // Scrolling and measured text settle after a frame.
        let drawn = cx.update_window(window.into(), |_, window, cx| {
            cx.set_reduce_motion(true);
            window.draw(cx).clear(cx);
            window.render_to_image()
        });
        image = Some(drawn.unwrap().unwrap());
    }
    let image = image.unwrap();
    println!("{} {}x{}", shot.name, image.width(), image.height());
    image.save(std::path::Path::new(&folder).join(format!("{}.png", shot.name))).unwrap();
    window.update(cx, |_, window, _| window.remove_window()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The states shown in the README. Taken with `readme`.
fn readme() -> Vec<Shot> {
    vec![
        Shot { offline: true, ..shot("r-mouse", |_, _, _| {}) },
        Shot { slot: 2, ..shot("r-buttons", |v, _, _| {
            v.state.rename_slot("Work");
            for (button, mods, usage) in [(3, 1, 0x19), (4, 1, 0x06), (5, 8, 0x07), (6, 3, 0x17), (7, 1, 0x1a)] {
                v.state.assign(0, button, Binding::Key { mods, usage });
            }
            v.state.assign(0, 8, Binding::Media(0xe2));
            v.state.save();
        }) },
        Shot { slot: 0, ..shot("r-macro", |v, _, _| {
            let key = |usage, down| Step::Key { usage, down };
            let wait = Step::Delay;
            let steps = vec![
                key(0xe0, true), wait(60), key(0x06, true), wait(60), key(0x06, false), wait(60), key(0xe0, false), wait(60),
                key(0xe2, true), wait(60), key(0x2b, true), wait(60), key(0x2b, false), wait(60), key(0xe2, false), wait(60),
                key(0xe0, true), wait(60), key(0x19, true), wait(60), key(0x19, false), wait(60), key(0xe0, false),
            ];
            let id = v.state.new_macro();
            v.state.rename_macro(id, "Copy across");
            v.state.assign(0, 3, Binding::Macro(id));
            v.show_page(Page::Macros);
            v.show_macro(id);
            v.state.replace_steps(id, steps);
            v.state.save();
        }) },
        Shot { slot: 3, ..shot("r-speed", |v, _, _| {
            v.show_page(Page::Speed);
            for _ in 0..4 {
                v.state.add_dpi();
            }
            for (at, dpi) in [400.0, 800.0, 1600.0, 3200.0, 6400.0].into_iter().enumerate() {
                v.state.set_dpi(at, dpi);
            }
            v.state.save();
        }) },
        Shot { slot: 4, ..shot("r-apps", |v, _, _| {
            for (exe, name, slot) in [("game.exe", "Elden Ring", 4), ("blender.exe", "Blender", 2), ("code.exe", "VS Code", 0)] {
                v.state.set_app(exe, name, Some(slot));
            }
            v.state.set_app_keyboard("game.exe", "Elden Ring", Some(1));
            v.state.set_app_keyboard("code.exe", "VS Code", Some(0));
            v.show_page(Page::Settings);
        }) },
        shot("r-glow", |v, _, _| {
            v.board.show_profile(1);
            colors(v, clickhub::keyboard::Effect::Sideways);
        }),
        shot("r-keys", |v, _, _| {
            keys(v);
            v.board.copy_profile();
            v.choose_key(0x4a);
        }),
        shot("r-pc", |v, _, _| parts(v)),
        shot("r-pc-all", |v, _, _| v.show_page(Page::Pc)),
    ]
}

/// Less common states. Taken with `extra`.
fn extras() -> Vec<Shot> {
    fn plug(v: &mut View, name: &str, steps: Vec<Step>) {
        let id = v.state.new_macro();
        v.state.rename_macro(id, name);
        v.show_page(Page::Macros);
        v.show_macro(id);
        v.state.replace_steps(id, steps);
    }
    vec![
        // As the keyboard does them by itself.
        shot("k-white", |v, _, _| {
            glow(v, clickhub::keyboard::Effect::Solid);
            v.board.set_color([0xff; 3]);
            v.open_glow();
        }),
        shot("k-longest", |v, _, _| {
            glow(v, clickhub::keyboard::Effect::Sway);
            v.open_glow();
        }),
        shot("k-Sideways", |v, _, _| colors(v, clickhub::keyboard::Effect::Sideways)),
        shot("k-Vertical", |v, _, _| colors(v, clickhub::keyboard::Effect::Vertical)),
        shot("k-Rings", |v, _, _| colors(v, clickhub::keyboard::Effect::Rings)),
        shot("k-Spin", |v, _, _| colors(v, clickhub::keyboard::Effect::Spin)),
        shot("k-Sway", |v, _, _| colors(v, clickhub::keyboard::Effect::Sway)),
        shot("k-Diagonal", |v, _, _| colors(v, clickhub::keyboard::Effect::Diagonal)),
        shot("k-Twinkle", |v, _, _| colors(v, clickhub::keyboard::Effect::Twinkle)),
        shot("k-Confetti", |v, _, _| colors(v, clickhub::keyboard::Effect::Confetti)),
        // These two have to look like keyboard-Keys and pc-Main: nothing of the mouse stays behind.
        shot("x-macros-then-keys", |v, _, _| {
            open_macro(v, "Ctrl + W", None);
            keys(v);
        }),
        shot("x-macros-then-pc", |v, _, _| {
            open_macro(v, "Ctrl + W", None);
            v.show_page(Page::Pc);
        }),
        shot("x-menu-button", |v, w, cx| {
            open_macro(v, "Ctrl + W", None);
            v.open_menu(MenuKey::MacroButton, w, cx);
        }),
        shot("x-menu-key", |v, w, cx| {
            open_macro(v, "Ctrl + W", Some(1));
            v.open_menu(MenuKey::NoteKey, w, cx);
        }),
        shot("x-menu-shortcut", |v, w, cx| {
            v.choose_button(10);
            v.open_menu(MenuKey::ShortcutKey, w, cx);
        }),
        shot("x-menu-start", |v, w, cx| {
            v.show_page(Page::Speed);
            v.open_menu(MenuKey::StartSpeed, w, cx);
        }),
        shot("x-odd-macro", |v, _, _| {
            let key = |usage, down| Step::Key { usage, down };
            plug(v, "From elsewhere", vec![
                key(0xe1, true), Step::Delay(80), Step::Raw(vec![5]), Step::Delay(60), key(4, true), Step::Delay(50),
                key(4, false), Step::WaitRelease, key(0xe1, false), Step::Delay(60), key(5, true), Step::Delay(90), key(5, false),
                Step::Delay(40), key(6, true),
            ]);
            v.select_event(Some(1));
        }),
        shot("x-long-macro", |v, _, _| {
            plug(v, "A long name for a macro that says hello", vec![]);
            let id = named(v, "A long name for a macro that says hello");
            v.state.add_phrase(id, "Hello there, how are you?", None).unwrap();
            v.state.move_macro(id, None, Some(5));
        }),
        shot("x-after-release", |v, _, _| {
            let key = |usage, down| Step::Key { usage, down };
            plug(v, "Ends late", vec![key(0xe1, true), Step::WaitRelease, Step::Delay(70), key(0xe1, false)]);
            v.select_event(Some(0));
        }),
        shot("x-lights-cycle", |v, _, _| v.show_page(Page::Lights)),
        shot("x-lights-off", |v, _, _| {
            v.show_page(Page::Lights);
            v.state.edit_light(0, true, |l| l.effect = Effect::Off);
        }),
        shot("x-lights-other", |v, _, _| {
            v.show_page(Page::Lights);
            v.state.edit_light(0, true, |l| l.effect = Effect::Other(4));
        }),
        shot("x-five-speeds", |v, _, _| {
            v.show_page(Page::Speed);
            v.state.add_dpi();
            v.state.add_dpi();
            v.state.set_dpi(4, 25600.0);
        }),
        shot("x-raw-action", |v, _, _| {
            v.state.assign(0, 5, Binding::Raw([0x80, 5, 1, 2]));
            v.choose_button(5);
        }),
        shot("x-no-left-click", |v, _, _| {
            v.state.assign(0, 0, Binding::Disabled);
            v.choose_button(0);
        }),
        Shot {
            slot: 4,
            g_hub: true,
            ..shot("x-g-hub-and-changes", |v, _, _| {
                v.state.assign(0, 5, Binding::Disabled);
                v.show_page(Page::Macros);
            })
        },
        shot("x-many-backups", |v, _, _| {
            for day in 1..30 {
                let name = format!("2026-11-{day:02} 10-00-00.000.json");
                std::fs::write(v.state.store.backup_dir().join(name), "{}").unwrap();
            }
            v.open_profile();
            v.pick_backup(0);
        }),
        shot("s-settings", |v, _, _| {
            for (exe, name, slot) in [("game.exe", "Elden Ring", 2), ("code.exe", "Visual Studio Code", 1), ("zen.exe", "Zen", 0)] {
                v.state.set_app(exe, name, Some(slot));
            }
            v.board.new_profile();
            v.board.rename_profile("Games");
            v.board.show_profile(0);
            v.state.set_app_keyboard("game.exe", "Elden Ring", Some(1));
            v.state.set_app_keyboard("code.exe", "Visual Studio Code", Some(0));
            v.show_page(Page::Settings);
        }),
        shot("p-new", |v, _, _| v.add_profile()),
        shot("p-seven", |v, _, _| {
            v.state.new_profile();
            v.state.new_profile();
            v.state.rename_slot("Elden Ring");
        }),
        shot("p-seven-lights", |v, _, _| {
            v.state.new_profile();
            v.state.new_profile();
            v.show_profile(3);
            v.show_page(Page::Lights);
        }),
        shot("p-twenty", |v, _, _| {
            for _ in 5..20 {
                v.state.new_profile();
            }
            v.state.rename_slot("A profile with a name");
            v.show_profile(12);
            v.state.rename_slot("A profile with a name");
        }),
        shot("p-delete", |v, _, _| {
            v.state.new_profile();
            v.show_profile(1);
            v.open_profile();
            v.ask_delete();
        }),
        shot("p-copy", |v, _, _| {
            v.state.copy_profile();
            v.open_profile();
        }),
        shot("s-real-programs", |v, _, cx| {
            v.show_page(Page::Settings);
            for (exe, name) in [("explorer.exe", "File Explorer"), ("nothing.exe", "Unknown")] {
                v.state.set_app(exe, name, Some(1));
            }
            let explorer = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("explorer.exe");
            clickhub::icons::keep(&clickhub::icons::of_file(&explorer).unwrap(), "explorer.exe", &v.state.store);
            v.open_programs();
            cx.notify();
        }),
        shot("s-real-settings", |v, _, _| {
            v.show_page(Page::Settings);
            for (_, path) in clickhub::apps::in_start_menu().into_iter().step_by(9).take(5) {
                let exe = clickhub::desktop::exe_name(&path);
                if let Some(icon) = clickhub::icons::of_file(&path) {
                    clickhub::icons::keep(&icon, &exe, &v.state.store);
                }
                v.state.set_app(&exe, &clickhub::desktop::described(&path), Some(1));
            }
        }),
        shot("s-settings-empty", |v, _, _| v.show_page(Page::Settings)),
        shot("s-settings-long", |v, _, _| {
            v.state.rename_slot("A profile with a name");
            v.board.rename_profile("Writing long letters to friends");
            v.state.set_app("code.exe", "Visual Studio Code", Some(1));
            v.state.set_app_keyboard("code.exe", "Visual Studio Code", Some(0));
            v.state.set_app_keyboard("a.exe", "Chat", Some(0));
            v.show_page(Page::Settings);
        }),
        shot("s-settings-many", |v, _, _| {
            for i in 0..12 {
                v.state.set_app(&format!("{i}.exe"), &format!("Program number {i}"), Some(i % 5));
            }
            v.state.set_interval(4);
            v.show_page(Page::Settings);
        }),
        shot("s-programs", |v, _, _| {
            v.show_page(Page::Settings);
            v.state.set_app("chat.exe", "Chat", Some(2));
            v.open_programs();
            let program = |name: &str| clickhub::desktop::Program {
                name: name.into(),
                exe: format!("{}.exe", name.to_lowercase()),
                path: "".into(),
            };
            v.offer_programs(["Chat", "Elden Ring", "Firefox", "Spotify"].map(program).into(), vec![]);
        }),
        shot("s-chooser", |v, _, _| {
            v.choose_button(8);
            v.open_group(3);
        }),
        shot("z-add", |v, _, _| {
            open_macro(v, "Ctrl + W", None);
            v.open_adder();
        }),
        shot("z-add-mouse", |v, _, _| {
            open_macro(v, "Ctrl + W", None);
            v.open_adder();
            v.open_group(2);
        }),
        shot("z-add-apps", |v, _, _| {
            open_macro(v, "Ctrl + W", None);
            v.open_adder();
            v.open_group(4);
        }),
        shot("z-two-parts", |v, _, _| {
            open_macro(v, "Ctrl + W", None);
            let id = named(v, "Ctrl + W");
            v.state.split_in_two(id);
            v.state.add_phrase(id, "ok", Some(1)).unwrap();
            v.state.set_color(id, Some([0x8f, 0xd3, 0xb0]));
        }),
        shot("z-two-parts-new", |v, _, _| {
            open_macro(v, "Ctrl + W", None);
            let id = named(v, "Ctrl + W");
            v.state.split_in_two(id);
        }),
        shot("z-color", |v, _, _| {
            open_macro(v, "Ctrl + W", None);
            let id = named(v, "Ctrl + W");
            v.state.set_color(id, Some([0xff, 0x7f, 0x50]));
            v.pick_color();
        }),
        shot("z-clicks", |v, _, _| {
            let mouse = |down| Step::Mouse { buttons: 1, down };
            plug(v, "Clicker", vec![mouse(true), Step::Delay(40), mouse(false), Step::Delay(60), Step::scroll(false, -1), Step::Delay(100)]);
            let id = named(v, "Clicker");
            v.state.set_repeat(id, Repeat::Toggle);
            v.state.set_timing(id, Timing::Even);
        }),
        shot("z-scroll", |v, _, _| {
            let mouse = |down| Step::Mouse { buttons: 1, down };
            plug(v, "Clicker", vec![mouse(true), Step::Delay(40), mouse(false), Step::Delay(60), Step::scroll(false, -1)]);
            v.select_event(Some(2));
        }),
        shot("z-app", |v, _, _| {
            open_macro(v, "Empty macro", None);
            let id = named(v, "Empty macro");
            v.state.add_app(id, "spotify", None).unwrap();
            v.start_typing(Typing::App, "");
        }),
        shot("z-recording", |v, _, _| {
            open_macro(v, "Ctrl + W", None);
            let id = named(v, "Ctrl + W");
            v.state.start_recording(clickhub::state::Target::Macro(id));
        }),
        shot("z-dots", |v, _, _| {
            for (name, button, color) in [("Ctrl + W", 3, [0xb7, 0x9c, 0xf7]), ("Shift", 4, [0x8f, 0xd3, 0xb0])] {
                let id = named(v, name);
                v.state.assign(0, button, Binding::Macro(id));
                v.state.set_color(id, Some(color));
            }
        }),
        shot("y-unplugged", |v, _, _| {
            v.state.assign(0, 5, Binding::Disabled);
            v.state.pretend_unplugged();
        }),
        shot("y-phrase", |v, _, _| {
            open_macro(v, "Ctrl + Tab", None);
            v.start_typing(Typing::Phrase, "Kind regards");
        }),
        shot("y-search", |v, _, _| {
            v.choose_button(6);
            v.search_actions("volum");
        }),
        shot("y-recording", |v, _, _| {
            open_macro(v, "Empty macro", None);
            let id = named(v, "Empty macro");
            v.state.start_recording(clickhub::state::Target::Macro(id));
        }),
        shot("y-g-shift", |v, _, _| {
            v.show_layer(1);
            v.state.assign(1, 3, Binding::Disabled);
            v.state.save();
        }),
        shot("y-reset", |v, _, _| {
            v.open_profile();
            v.ask_reset();
        }),
        shot("y-focus", |_, w, cx| {
            for _ in 0..17 {
                w.focus_next(cx);
            }
            // The ring only shows once the keyboard is in use.
            w.defer(cx, |w, cx| {
                w.dispatch_keystroke(gpui::Keystroke::parse("shift-f20").unwrap(), cx);
            });
        }),
        shot("x-pc-fans", |v, _, _| {
            parts(v);
            v.choose_light(Part::Fans);
            v.pc.edit(|l| l.effect = pc::Effect::DoubleFlash);
        }),
        shot("x-pc-off", |v, _, _| {
            shine(v, pc::Effect::Off, [0xff, 0x7f, 0x50]);
            v.choose_light(Part::Fans);
        }),
        Shot {
            rival: true,
            driver: false,
            ..shot("x-pc-both", |v, _, _| {
                v.show_page(Page::Pc);
                v.choose_light(Part::Fans);
            })
        },
        shot("x-pc-mouse-changed", |v, _, _| {
            v.state.assign(0, 5, Binding::Disabled);
            v.show_page(Page::Pc);
        }),
        shot("x-many-macros", |v, _, _| {
            for i in 0..9 {
                let id = v.state.new_macro();
                v.state.add_phrase(id, &"abcdefghi"[..=i], None).unwrap();
            }
            open_macro(v, "Macro 1", None);
        }),
    ]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = args.first().expect("where to put the pictures").clone();
    let number = |i: usize| args.get(i).and_then(|a| a.parse::<f32>().ok());
    let (w, h) = (number(1).unwrap_or(1280.0), number(2).unwrap_or(820.0));
    let wanted: Vec<String> = args[1..].iter().filter(|a| a.parse::<f32>().is_err()).cloned().collect();
    // `SCALE=1.5` draws as on a display set to 150 %.
    let scale = std::env::var("SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    std::fs::create_dir_all(&folder).unwrap();
    gpui_platform::application().run(move |cx| {
        ui::init(cx);
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        cx.spawn(async move |cx| {
            let chosen = |s: &Shot| wanted.is_empty() || wanted.iter().any(|w| s.name.contains(w.as_str()));
            let extra = wanted.iter().any(|w| w == "extra" || w.starts_with("x-") || w.starts_with("y-") || w.starts_with("z-") || w.starts_with("s-") || w.starts_with("k-"));
            let shown = wanted.iter().any(|w| w == "readme" || w.starts_with("r-"));
            let all = if shown { readme() } else if extra { extras() } else { shots() };
            let all = all.into_iter().filter(|s| wanted == ["extra"] || wanted == ["readme"] || chosen(s)).map(|shot| {
                let folder = folder.clone();
                cx.spawn(async move |cx| take(shot, folder, w, h, scale, cx).await)
            });
            for shot in all.collect::<Vec<_>>() {
                shot.await;
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use clickhub::hidpp::UsbTransport;
use clickhub::ui::{self, Devices, Life};
use clickhub::{board, desktop, pc, store::Store, tray};

fn main() {
    let asked = |what: &str| std::env::args().any(|a| a == what);
    // Both of these run as administrator, and have nothing to do with the window.
    if asked("--setup") {
        std::process::exit(pc::helper::set_up_elevated());
    }
    if asked("--helper") {
        return pc::helper::run();
    }
    let store = Store::in_app_data().expect("Windows has a place for app data");
    if asked("--tray") {
        let mouse = Box::new(|| Ok(Box::new(UsbTransport::open_for_tray()?) as Box<_>));
        let listener = Box::new(|| Ok(Box::new(UsbTransport::open_to_listen()?) as Box<_>));
        return tray::run(mouse, listener, Box::new(pc::Real::default()), Box::new(board::Real), store);
    }
    if !desktop::claim(desktop::WINDOW) {
        desktop::show_own_window();
        return;
    }
    // The tray icon has set the PC's lights, if it was there before the window.
    let lit = tray::is_running();
    if store.load_settings().unwrap_or_default().tray {
        let _ = tray::start();
    }
    gpui_platform::application().run(move |cx| {
        ui::init(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let mouse = Box::new(|| Ok(Box::new(UsbTransport::open()?) as Box<_>));
        let devices = Devices { mouse, keyboard: Box::new(board::Real), pc: Box::new(pc::Real::default()), lit };
        let window = ui::open_window(devices, store, Life::App, cx);
        cx.spawn(async move |cx| {
            if let Err(e) = window.await {
                eprintln!("could not open the window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

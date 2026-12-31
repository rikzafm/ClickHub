//! Exercises the real Windows keyboard hook, so it is opt-in: `cargo test -- --ignored`.
use clickhub::capture::Capture;
use clickhub::score::Key;
use std::time::Duration;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_KEYUP, VK_F24, keybd_event};

#[test]
#[ignore = "takes over the keyboard for a moment"]
fn hook_reports_keys_once_and_lets_go() {
    let capture = Capture::start(None, || {}).expect("hook installed");
    let press = |flags| unsafe { keybd_event(VK_F24 as u8, 0x76, flags, 0) };
    press(0);
    press(0); // auto-repeat must not show up as a second press
    press(KEYEVENTF_KEYUP);
    let mut got = Vec::new();
    while let Ok(e) = capture.events.recv_timeout(Duration::from_millis(500)) {
        if e.key == Key::Key(0x73) {
            got.push(e.down);
        }
    }
    assert_eq!(got, [true, false]);
    drop(capture); // joins the hook thread; hangs the test if it cannot stop
}

//! Records keystrokes, and mouse clicks if asked, with low-level Windows hooks.
//!
//! Window key events are not enough here: they miss the Win key, cannot tell left from right
//! modifiers, and Windows would act on combinations such as Win+D while you record them.
//! The hooks exist only while a recording is running. They swallow what they record.

use crate::keys;
use crate::score::Key;
use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetClientRect, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_UP,
    MSG, MSLLHOOKSTRUCT, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_QUIT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP, WindowFromPoint,
};

#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    pub key: Key,
    pub down: bool,
    pub at: Instant,
}

/// The window whose clicks are recorded. Clicks anywhere else are left alone.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pad {
    /// The window's handle, as a number so it can go to another thread.
    pub window: isize,
    /// The button that ends the recording has to keep working: its middle and radius, in the
    /// window's own pixels.
    pub stop: (f32, f32, f32),
}

pub type SharedPad = Arc<Mutex<Pad>>;

struct Sink {
    events: Sender<KeyEvent>,
    held: Vec<Key>,
    pad: Option<SharedPad>,
    wake: Box<dyn Fn()>,
}

impl Sink {
    /// Returns whether this belongs to the recording and Windows should not see it.
    fn take(&mut self, key: Key, down: bool) -> bool {
        let was_held = self.held.contains(&key);
        if down && !was_held {
            self.held.push(key);
        } else if !down {
            if !was_held {
                // Pressed before recording began: let Windows see the release.
                return false;
            }
            self.held.retain(|k| *k != key);
        }
        if !(down && was_held) {
            let _ = self.events.send(KeyEvent { key, down, at: Instant::now() });
            (self.wake)();
        }
        true
    }
}

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

pub struct Capture {
    pub events: Receiver<KeyEvent>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// With a `pad`, clicks in its window are recorded too.
    pub fn start(pad: Option<SharedPad>, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let (sender, events) = channel();
        let (ready, is_ready) = channel();
        let thread = std::thread::spawn(move || unsafe {
            let clicks = pad.is_some();
            SINK.set(Some(Sink { events: sender, held: Vec::new(), pad, wake: Box::new(wake) }));
            let module = GetModuleHandleW(null_mut());
            let mut hooks = vec![SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0)];
            if clicks {
                hooks.push(SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0));
            }
            let all = hooks.iter().all(|h| !h.is_null());
            let _ = ready.send(all.then(|| GetCurrentThreadId()));
            if all {
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {}
            }
            for hook in hooks.into_iter().filter(|h| !h.is_null()) {
                UnhookWindowsHookEx(hook);
            }
        });
        let thread_id = is_ready.recv().ok()??;
        Some(Self { events, thread_id, thread: Some(thread) })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let extended = if info.flags & LLKHF_EXTENDED != 0 { 0xe000 } else { 0 };
        if let Some(usage) = keys::from_scan_code(info.scanCode as u16 & 0xff | extended) {
            let down = info.flags & LLKHF_UP == 0;
            if SINK.with_borrow_mut(|s| s.as_mut().is_some_and(|s| s.take(Key::Key(usage), down))) {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

/// Whether a click at `at` on the screen is one to record.
fn on_pad(pad: &Pad, at: POINT) -> bool {
    let window = pad.window as HWND;
    let mut spot = at;
    let mut size = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: a window that is gone only makes these calls fail.
    unsafe {
        if WindowFromPoint(at) != window || ScreenToClient(window, &mut spot) == 0 || GetClientRect(window, &mut size) == 0 {
            return false;
        }
    }
    let inside = (0..size.right).contains(&spot.x) && (0..size.bottom).contains(&spot.y);
    let (x, y, r) = pad.stop;
    inside && (spot.x as f32 - x).hypot(spot.y as f32 - y) > r
}

unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let side = if info.mouseData >> 16 == 1 { 8 } else { 16 };
        let click = match wparam as u32 {
            WM_LBUTTONDOWN => Some((1, true)),
            WM_LBUTTONUP => Some((1, false)),
            WM_RBUTTONDOWN => Some((2, true)),
            WM_RBUTTONUP => Some((2, false)),
            WM_MBUTTONDOWN => Some((4, true)),
            WM_MBUTTONUP => Some((4, false)),
            WM_XBUTTONDOWN => Some((side, true)),
            WM_XBUTTONUP => Some((side, false)),
            _ => None,
        };
        if let Some((button, down)) = click {
            let taken = SINK.with_borrow_mut(|sink| {
                let Some(sink) = sink else { return false };
                let pad = sink.pad.as_ref().and_then(|p| p.lock().ok().map(|p| *p));
                // A release always goes with its press, wherever the pointer is by then.
                (!down || pad.is_some_and(|p| on_pad(&p, info.pt))) && sink.take(Key::Mouse(button), down)
            });
            if taken {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

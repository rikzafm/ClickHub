//! ClickHub while its window is closed: an icon in the tray, and profiles that follow the app in
//! front. This is a process of its own that never loads the window's graphics. It sleeps until
//! Windows says that another app came to the front, and only talks to the devices to switch.

use crate::board::{Ask, Deck, turn_lights};
use crate::desktop::{self, Watcher, wide};
use crate::notice::{self, Notice, On, Speed};
use crate::onboard::{self, Mouse, Press, shown_name};
use crate::pc::{Hardware, News};
use crate::remap::{Listener, Plans};
use crate::shelf::{Pending, ProfileId, Stored, oldest};
use crate::store::Store;
use crate::switcher::{has_to_switch, profile_for};
use crate::worker::{Opener, swap};
use anyhow::Result;
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NONE, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, FindWindowW,
    GetCursorPos, GetMessageW, IDI_APPLICATION, LoadIconW, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
    PBT_APMRESUMEAUTOMATIC, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD,
    TrackPopupMenu, TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_DEVICECHANGE, WM_LBUTTONUP, WM_POWERBROADCAST,
    WM_RBUTTONUP, WNDCLASSW,
};

const CLASS: &str = "ClickHubTray";
/// From the icon.
const ICON: u32 = WM_APP;
/// Asks the tray to end. The window sends this when staying in the tray is turned off.
const QUIT: u32 = WM_APP + 1;
/// The window was closed for the first time, so say where ClickHub went.
const TELL: u32 = WM_APP + 2;
/// The changed keys, or macros that they play, are not what they were.
const KEYS: u32 = WM_APP + 3;

const RETRY: Duration = Duration::from_secs(3);
/// To look for a mouse that is not there, if Windows does not say that something was plugged in.
const LOOK: Duration = Duration::from_secs(10);

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

struct Tray {
    watcher: Option<Watcher>,
    /// Sent by Windows when the taskbar was restarted and has forgotten its icons.
    taskbar_created: u32,
    /// Tells the PC's lights what happens.
    lights: Sender<News>,
    store: Store,
    /// While any key is changed.
    keys: Option<Listener>,
    /// Where keys send what they want of the keyboard's lights.
    turns: Sender<Ask>,
    /// Tells who waits for the mouse that something was plugged in.
    plugged: Sender<()>,
}

impl Tray {
    fn read_keys(&mut self) {
        // A file that cannot be read changes nothing, and least of all the keys one would mend it with.
        let keys = self.store.load_keyboard().ok().flatten().map(|book| book.now().keys.clone()).unwrap_or_default();
        let plans = Plans::new(&keys, &self.store.load_macros().unwrap_or_default());
        match &self.keys {
            _ if plans.is_empty() => self.keys = None,
            Some(keys) => keys.change(plans),
            None => self.keys = Listener::start(plans, self.turns.clone()),
        }
    }
}

/// Whether the tray is there, and a way to reach it.
fn running() -> Option<HWND> {
    // SAFETY: both names are terminated.
    let window = unsafe { FindWindowW(wide(CLASS).as_ptr(), null()) };
    (!window.is_null()).then_some(window)
}

pub fn is_running() -> bool {
    running().is_some()
}

fn post(message: u32) {
    if let Some(window) = running() {
        // SAFETY: a window that is gone only makes this fail.
        unsafe { PostMessageW(window, message, 0, 0) };
    }
}

/// Start the tray in a process of its own, unless it is there already.
pub fn start() -> std::io::Result<()> {
    if running().is_none() {
        std::process::Command::new(std::env::current_exe()?).arg("--tray").spawn()?;
    }
    Ok(())
}

pub fn stop() {
    post(QUIT);
}

pub fn tell_where_it_went() {
    post(TELL);
}

/// Changed keys were saved, or macros that they may play.
pub fn keys_changed() {
    post(KEYS);
}

/// Be the tray, until the user quits it.
pub fn run(open: Opener, listener: Opener, pc: Box<dyn Hardware>, keyboard: Box<dyn Deck>, store: Store) {
    if !desktop::claim("ClickHubTray") {
        return;
    }
    let (front, apps) = channel();
    let (lights, news) = channel();
    let again = lights.clone();
    let shelf = store.clone();
    let (kept, lit) = (store.clone(), store.clone());
    let (turns, asked) = channel();
    let (tell_mouse, tell_board) = (notice::start(On::Mouse), notice::start(On::Keyboard));
    let tell = tell_mouse.clone();
    std::thread::spawn(move || {
        turn_lights(keyboard, &lit, &asked, |book| {
            keys_changed();
            let _ = tell_board.send(Notice::Profile { on: On::Keyboard, id: book.current, name: book.name_of(book.current) });
        });
    });
    let (plugged, arrivals) = channel();
    let heard = store.clone();
    std::thread::spawn(move || wait_for_presses(listener, &heard, &arrivals, &tell_mouse));
    std::thread::spawn(move || follow(open, &store, &apps, &tell));
    std::thread::spawn(move || crate::pc::stay(pc, &shelf, &news, || desktop::is_claimed(desktop::WINDOW)));
    let deck = turns.clone();
    let watcher = Watcher::start(move |app| {
        // The window does this itself, as it does for the mouse.
        if !desktop::is_claimed(desktop::WINDOW) {
            let _ = deck.send(Ask::App(app.clone()));
        }
        // It may be the program that wants the PC's lights.
        let _ = again.send(News::Look);
        let _ = front.send(app);
    });
    // SAFETY: this is the usual life of a window. The names are terminated and outlive their calls,
    // and everything runs on this thread.
    unsafe {
        let module = GetModuleHandleW(null());
        let class = wide(CLASS);
        let info = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&info);
        // Not a message-only window: those do not hear about devices or the taskbar.
        let window = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), module, null());
        if window.is_null() {
            return;
        }
        let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        let mut tray = Tray { watcher, taskbar_created, lights: lights.clone(), store: kept, keys: None, turns, plugged };
        tray.read_keys();
        TRAY.set(Some(tray));
        show_icon(window);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        Shell_NotifyIconW(NIM_DELETE, &icon(window));
    }
    // Lets go of keys that are still held.
    TRAY.with_borrow_mut(|t| t.as_mut().map(|t| t.keys = None));
    let (tell, done) = channel();
    if lights.send(News::Quit(tell)).is_ok() {
        let _ = done.recv_timeout(Duration::from_secs(2));
    }
}

fn icon(window: HWND) -> NOTIFYICONDATAW {
    // SAFETY: plain data, for which zeros are fine.
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data
}

fn put(text: &str, into: &mut [u16]) {
    let last = into.len() - 1;
    for (to, from) in into[..last].iter_mut().zip(text.encode_utf16()) {
        *to = from;
    }
}

fn show_icon(window: HWND) {
    let mut data = icon(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = ICON;
    put("ClickHub", &mut data.szTip);
    // SAFETY: resource 1 is the logo; without it there is always Windows' own.
    unsafe {
        data.hIcon = LoadIconW(GetModuleHandleW(null()), 1 as _);
        if data.hIcon.is_null() {
            data.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        }
        Shell_NotifyIconW(NIM_ADD, &data);
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = TRAY.with_borrow(|t| t.as_ref().map(|t| t.taskbar_created));
    match message {
        ICON => match lparam as u32 {
            WM_LBUTTONUP => open_window(),
            WM_RBUTTONUP | WM_CONTEXTMENU => menu(window),
            _ => {}
        },
        // The mouse may have been plugged in, and then it starts with a profile of its own.
        WM_DEVICECHANGE => TRAY.with_borrow(|tray| {
            if let Some(watcher) = tray.as_ref().and_then(|t| t.watcher.as_ref()) {
                watcher.look_again();
            }
            tray.as_ref().map(|t| t.plugged.send(()));
        }),
        WM_POWERBROADCAST => {
            if wparam as u32 == PBT_APMRESUMEAUTOMATIC {
                TRAY.with_borrow(|tray| tray.as_ref().map(|t| t.lights.send(News::Woke)));
            }
            return 1;
        }
        QUIT => {
            // SAFETY: ends the loop in `run`.
            unsafe { PostQuitMessage(0) };
        }
        KEYS => {
            TRAY.with_borrow_mut(|t| t.as_mut().map(Tray::read_keys));
        }
        TELL => {
            let mut data = icon(window);
            data.uFlags = NIF_INFO;
            data.dwInfoFlags = NIIF_NONE;
            put("ClickHub is still here", &mut data.szInfoTitle);
            put("It keeps your apps on their profiles. Right-click the icon to quit.", &mut data.szInfo);
            // SAFETY: `data` is complete.
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
        }
        WM_DESTROY => {}
        m if Some(m) == taskbar_created => show_icon(window),
        // SAFETY: hands on what it was given.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

fn open_window() {
    if !desktop::show_own_window()
        && let Ok(own) = std::env::current_exe()
    {
        let _ = std::process::Command::new(own).spawn();
    }
}

fn menu(window: HWND) {
    let starts = desktop::starts_with_windows();
    // SAFETY: the menu is destroyed again, and the texts are terminated.
    let picked = unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, 1, wide("Open ClickHub").as_ptr());
        let tick = if starts { MF_CHECKED } else { 0 };
        AppendMenuW(menu, MF_STRING | tick, 2, wide("Start when I sign in").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, 3, wide("Quit").as_ptr());
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // Without this the menu stays open when clicking somewhere else.
        SetForegroundWindow(window);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, 0, window, null());
        DestroyMenu(menu);
        picked
    };
    match picked {
        1 => open_window(),
        2 => {
            desktop::start_with_windows(!starts);
        }
        3 => {
            desktop::close_own_window();
            // SAFETY: ends the loop in `run`.
            unsafe { PostQuitMessage(0) };
        }
        _ => {}
    }
}

/// Tell of every speed and profile that a button on the mouse changes to, whichever mouse that is by
/// then.
pub fn wait_for_presses(mut open: Opener, store: &Store, arrivals: &Receiver<()>, tell: &Sender<Notice>) {
    loop {
        while arrivals.try_recv().is_ok() {}
        let mut wait = LOOK;
        if let Ok(mut mouse) = open().and_then(Mouse::new) {
            // If this stops it may just have been busy.
            wait = RETRY;
            let mut switched = None;
            while let Ok(notice) = next_press(&mut mouse, store, &mut switched) {
                if notice.is_some_and(|n| tell.send(n).is_err()) {
                    return;
                }
            }
        }
        if arrivals.recv_timeout(wait) == Err(RecvTimeoutError::Disconnected) {
            return;
        }
    }
}

/// A new profile brings a speed of its own, which is not worth a notice in place of the profile's.
const ALONG: Duration = Duration::from_millis(300);

fn next_press(mouse: &mut Mouse, store: &Store, switched: &mut Option<Instant>) -> Result<Option<Notice>> {
    let press = mouse.wait_for_press()?;
    if press == Press::Speed && switched.is_some_and(|at| at.elapsed() < ALONG) {
        return Ok(None);
    }
    // Reading in the middle of a save would disturb it.
    let _held = mouse.hold()?;
    let status = mouse.status()?;
    let Some(slot) = status.active_slot.filter(|_| status.onboard) else { return Ok(None) };
    let id = store.load_shelf().unwrap_or_default().mouse[slot];
    Ok(Some(match press {
        Press::Speed => Notice::Speed(Speed { dpi: status.dpi, speeds: mouse.speeds(slot)?, profile: id }),
        Press::Profile => {
            let name = shown_name(&mouse.name(slot)?, id);
            *switched = Some(Instant::now());
            Notice::Profile { on: On::Mouse, id, name }
        }
    }))
}

/// Keep the mouse on the profile of the app in front, if it has one.
fn follow(mut open: Opener, store: &Store, apps: &Receiver<String>, tell: &Sender<Notice>) {
    let mut app = String::new();
    let mut settled = true;
    loop {
        // After a failure, such as a mouse that is still starting up, try again for this app.
        let news = if settled { apps.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { apps.recv_timeout(RETRY) };
        match news {
            Ok(front) => app = front,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Only the newest matters.
        while let Ok(front) = apps.try_recv() {
            app = front;
        }
        // While the window is open it does this itself, as it knows of changes that are not saved.
        if desktop::is_claimed(desktop::WINDOW) {
            settled = true;
            continue;
        }
        let switched = adjust(&app, &mut open, store);
        settled = switched.is_ok();
        if let Ok(Some((id, name))) = switched {
            let _ = tell.send(Notice::Profile { on: On::Mouse, id, name });
        }
    }
}

/// Switch the mouse if this app has a profile and the mouse is on another one. Apps without a
/// profile do not even wake the mouse. Returns the profile it was switched to and its name.
pub fn adjust(app: &str, open: &mut Opener, store: &Store) -> Result<Option<(ProfileId, String)>> {
    let Some(wanted) = profile_for(&store.load_settings().unwrap_or_default().apps, app) else { return Ok(None) };
    let mut mouse = Mouse::new(open()?)?;
    // Never in the middle of a save by the window.
    let _held = mouse.hold()?;
    let status = mouse.status()?;
    let mut shelf = store.load_shelf()?;
    if let Some(slot) = shelf.slot_of(wanted).filter(|_| shelf.pending.is_none()) {
        if !has_to_switch(slot, status) {
            return Ok(None);
        }
        mouse.activate(slot)?;
        shelf.mark_used(wanted);
        store.save_shelf(&shelf)?;
        return Ok(Some((wanted, shown_name(&mouse.name(slot)?, wanted))));
    }
    if !status.onboard {
        return Ok(None);
    }
    // It waits on the PC, so it takes the place of another.
    let rom = mouse.factory_profile()?;
    let mut config = onboard::decode(&mouse.dump()?, &rom).config;
    shelf.settle(&config);
    let slot = shelf.slot_of(wanted);
    let Some((slot, profile)) = slot.map(|s| (s, None)).or_else(|| {
        let slot = oldest(&shelf.mouse, &shelf.used, |s| Some(s) != status.active_slot)?;
        Some((slot, Some(shelf.stored.get(&wanted)?.clone())))
    }) else {
        // The profile was deleted.
        return store.save_shelf(&shelf).map(|_| None);
    };
    if let Some(profile) = profile {
        shelf.stored.insert(shelf.mouse[slot], Stored::new(&config.slots[slot], &config.macros));
        shelf.pending = Some(Pending { slot, id: wanted });
        // From here on the profile that makes way is safe on the PC.
        store.save_shelf(&shelf)?;
        profile.place(&mut config, slot);
        config.slots[slot].enabled |= !config.slots.iter().any(|s| s.enabled);
    }
    swap(&mut mouse, &config, Some(slot), store)?;
    if shelf.pending.take().is_some() {
        shelf.stored.remove(&wanted);
        shelf.mouse[slot] = wanted;
    }
    shelf.mark_used(wanted);
    store.save_shelf(&shelf)?;
    Ok((status.active_slot != Some(slot)).then(|| (wanted, config.slots[slot].display_name(wanted))))
}

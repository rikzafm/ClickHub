//! Keys that do something else than what is printed on them, in Windows, for keyboards that cannot
//! do that by themselves. The tray icon does this for as long as it runs.
//!
//! Windows tells which key is pressed, but not on which keyboard, so this goes for all of them, and
//! for keys that the mouse presses. Programs that run as administrator are out of its reach.

use crate::board::Ask;
use crate::keys::{self, WIN};
use crate::macros::{Macro, Repeat, Step};
use crate::store::NamedMacro;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::ptr::null_mut;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Shutdown::LockWorkStation;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, SendInput,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_UP, MSG,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_QUIT,
};

/// What a key does instead of its own thing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Does {
    /// Another key, or a shortcut.
    Key { mods: u8, usage: u8 },
    Mouse(u16),
    Media(u16),
    /// One of the user's macros, by name.
    Macro(String),
    /// Something with the keyboard's lights.
    Turn(Turn),
    Nothing,
}

/// What a key can do with the keyboard's lights and profiles. Its own light key does some of this
/// too, but tells nobody.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Turn {
    Effect,
    EffectBack,
    Color,
    ColorBack,
    Profile,
}

impl Turn {
    pub const ALL: [Turn; 5] = [Turn::Effect, Turn::EffectBack, Turn::Color, Turn::ColorBack, Turn::Profile];

    pub fn name(self) -> &'static str {
        match self {
            Self::Effect => "Next light effect",
            Self::EffectBack => "Previous light effect",
            Self::Color => "Next light color",
            Self::ColorBack => "Previous light color",
            Self::Profile => "Next keyboard profile",
        }
    }
}

/// Keys that do something else, by their HID usage.
pub type Changes = BTreeMap<u8, Does>;

/// A changed key, as it was kept before there were profiles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub key: u8,
    pub does: Does,
}

/// Something to press, let go or turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    Key(u8, bool),
    Mouse(u16, bool),
    Media(u16, bool),
    Scroll { sideways: bool, notches: i8 },
    /// Windows does not let programs press Win + L.
    Lock,
    Turn(Turn),
}

/// Where it all goes. Abstracted so tests do not type on the real PC.
pub trait Hands: Send + Sync {
    fn act(&self, outs: &[Out]);
}

#[derive(Clone, Debug, PartialEq)]
enum Plan {
    /// Pressed in this order, and let go in the opposite one.
    Hold(Vec<Out>),
    Lock,
    Turn(Turn),
    Play(Macro),
    Nothing,
}

/// All changed keys, with their macros looked up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plans(HashMap<u8, Plan>);

impl Plans {
    /// Keys whose macro is gone go back to being themselves.
    pub fn new(changes: &Changes, macros: &[NamedMacro]) -> Self {
        let plan = |does: &Does| {
            Some(match does {
                Does::Key { mods: WIN, usage: 0x0f } => Plan::Lock,
                Does::Key { mods, usage } => {
                    let mods = (0..8).filter(|b| mods & (1 << b) != 0).map(|b| keys::FIRST_MODIFIER + b);
                    Plan::Hold(mods.chain((*usage != 0).then_some(*usage)).map(|k| Out::Key(k, true)).collect())
                }
                Does::Mouse(button) => Plan::Hold(vec![Out::Mouse(*button, true)]),
                Does::Media(usage) => Plan::Hold(vec![Out::Media(*usage, true)]),
                Does::Macro(name) => Plan::Play(macros.iter().find(|m| m.name == *name)?.body.clone()),
                Does::Turn(turn) => Plan::Turn(*turn),
                Does::Nothing => Plan::Nothing,
            })
        };
        Self(changes.iter().filter_map(|(key, does)| Some((*key, plan(does)?))).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The other half of a press.
fn let_go(outs: &[Out]) -> Vec<Out> {
    let up = |out: &Out| match *out {
        Out::Key(usage, true) => Some(Out::Key(usage, false)),
        Out::Mouse(button, true) => Some(Out::Mouse(button, false)),
        Out::Media(usage, true) => Some(Out::Media(usage, false)),
        _ => None,
    };
    outs.iter().rev().filter_map(up).collect()
}

// ---------------------------------------------------------------- playing a macro

#[derive(Default)]
struct Told {
    released: bool,
    stop: bool,
}

/// What a playing macro hears about its key.
#[derive(Default)]
struct Ear {
    told: Mutex<Told>,
    news: Condvar,
}

impl Ear {
    fn tell(&self, change: impl FnOnce(&mut Told)) {
        change(&mut self.told.lock().unwrap_or_else(|e| e.into_inner()));
        self.news.notify_all();
    }

    /// Wait this long, or until `enough`. Returns whether to go on.
    fn wait(&self, time: Option<Duration>, enough: impl Fn(&Told) -> bool) -> bool {
        let start = Instant::now();
        let mut told = self.told.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if told.stop {
                return false;
            }
            let left = match time {
                Some(time) => time.saturating_sub(start.elapsed()),
                None => Duration::from_secs(60),
            };
            if enough(&told) || time.is_some() && left.is_zero() {
                return true;
            }
            told = self.news.wait_timeout(told, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn released(&self) -> bool {
        self.told.lock().unwrap_or_else(|e| e.into_inner()).released
    }
}

struct Playing {
    ear: Arc<Ear>,
    toggles: bool,
    thread: JoinHandle<()>,
}

/// A macro without a pause that plays over and over must not flood Windows.
const BREATH: Duration = Duration::from_millis(10);

fn play(body: &Macro, ear: &Ear, hands: &dyn Hands) {
    let mut held: Vec<Out> = vec![];
    'over: loop {
        let started = Instant::now();
        for step in &body.steps {
            let out = match step {
                Step::Key { usage, down } => Out::Key(*usage, *down),
                Step::Mouse { buttons, down } => Out::Mouse(*buttons, *down),
                Step::Media { usage, down } => Out::Media(*usage, *down),
                Step::Delay(ms) => {
                    if ear.wait(Some(Duration::from_millis(u64::from(*ms))), |_| false) {
                        continue;
                    }
                    break 'over;
                }
                Step::WaitRelease => {
                    if ear.wait(None, |t| t.released) {
                        continue;
                    }
                    break 'over;
                }
                Step::Raw(_) => match step.as_scroll() {
                    Some((sideways, notches)) => Out::Scroll { sideways, notches },
                    None => continue,
                },
            };
            if !ear.wait(Some(Duration::ZERO), |_| true) {
                break 'over;
            }
            hands.act(&[out]);
            let press = |o: Out| let_go(&[o]).first().map(|up| (o, *up));
            match press(out) {
                Some((down, _)) => held.push(down),
                None => held.retain(|h| press(*h).is_some_and(|(_, up)| up != out)),
            }
        }
        let again = match body.repeat {
            Repeat::Once => false,
            Repeat::WhileHeld => !ear.released(),
            Repeat::Toggle => true,
        };
        if !again || !ear.wait(Some(BREATH.saturating_sub(started.elapsed())), |_| false) {
            break;
        }
    }
    // Whatever happened, nothing stays pressed.
    hands.act(&let_go(&held));
}

// ---------------------------------------------------------------- deciding what a key does

enum Down {
    Holding(Vec<Out>),
    /// A macro, or nothing.
    Swallowed,
}

/// A held key repeats at least this often, or not at all because another was pressed after it. When
/// it goes down after a longer time, it came up while nobody told, as on the lock screen.
const STALE: Duration = Duration::from_millis(1500);

pub struct Remapper {
    plans: Plans,
    hands: Arc<dyn Hands>,
    /// With when they last went down.
    down: HashMap<u8, (Down, Instant)>,
    playing: HashMap<u8, Playing>,
}

impl Remapper {
    pub fn new(plans: Plans, hands: Arc<dyn Hands>) -> Self {
        Self { plans, hands, down: HashMap::new(), playing: HashMap::new() }
    }

    /// A key went down, again if it repeats, or up. Returns whether Windows should not see it.
    pub fn key(&mut self, usage: u8, down: bool) -> bool {
        self.key_at(usage, down, Instant::now())
    }

    pub fn key_at(&mut self, usage: u8, down: bool, now: Instant) -> bool {
        if !down {
            if let Some(playing) = self.playing.get(&usage) {
                playing.ear.tell(|t| t.released = true);
            }
            return match self.down.remove(&usage) {
                Some((Down::Holding(outs), _)) => {
                    self.hands.act(&let_go(&outs));
                    true
                }
                Some((Down::Swallowed, _)) => true,
                // It went down as itself, so it has to come up as itself.
                None => false,
            };
        }
        if self.down.get(&usage).is_some_and(|d| now.saturating_duration_since(d.1) > STALE) {
            self.key_at(usage, false, now);
        }
        match self.down.get_mut(&usage) {
            Some((Down::Holding(outs), at)) => {
                *at = now;
                // Held keys repeat, held mouse buttons do not, and neither do shortcuts' modifiers.
                if let Some(Out::Key(last, _)) = outs.last().filter(|o| matches!(o, Out::Key(k, _) if keys::modifier_bit(*k).is_none())) {
                    self.hands.act(&[Out::Key(*last, true)]);
                }
                return true;
            }
            Some((Down::Swallowed, at)) => {
                *at = now;
                return true;
            }
            None => {}
        }
        let Some(plan) = self.plans.0.get(&usage).cloned() else { return false };
        let state = match plan {
            Plan::Hold(outs) => {
                self.hands.act(&outs);
                Down::Holding(outs)
            }
            Plan::Lock => {
                // After this no key is told to come up. So let go of all now.
                let held: Vec<Out> = self.down.drain().flat_map(|(_, d)| if let Down::Holding(o) = d.0 { let_go(&o) } else { vec![] }).collect();
                self.hands.act(&held);
                self.hands.act(&[Out::Lock]);
                return true;
            }
            Plan::Play(body) => {
                self.start(usage, body);
                Down::Swallowed
            }
            Plan::Turn(turn) => {
                self.hands.act(&[Out::Turn(turn)]);
                Down::Swallowed
            }
            Plan::Nothing => Down::Swallowed,
        };
        self.down.insert(usage, (state, now));
        true
    }

    fn start(&mut self, usage: u8, body: Macro) {
        if let Some(playing) = self.playing.get(&usage).filter(|p| !p.thread.is_finished()) {
            // Pressing it again is how a macro that plays over and over ends. Others play to their end.
            if playing.toggles {
                playing.ear.tell(|t| t.stop = true);
            }
            return;
        }
        let (ear, toggles) = (Arc::new(Ear::default()), body.repeat == Repeat::Toggle);
        let (hears, hands) = (ear.clone(), self.hands.clone());
        let thread = std::thread::spawn(move || play(&body, &hears, &*hands));
        self.playing.insert(usage, Playing { ear, toggles, thread });
    }

    /// Other plans from now on. Keys that are down stay what they were until they come up.
    pub fn change(&mut self, plans: Plans) {
        self.plans = plans;
        for playing in self.playing.values() {
            playing.ear.tell(|t| t.stop = true);
        }
    }

    /// Leave nothing pressed or playing.
    pub fn end(&mut self) {
        for (_, playing) in self.playing.drain() {
            playing.ear.tell(|t| t.stop = true);
            let _ = playing.thread.join();
        }
        for (_, down) in self.down.drain() {
            if let Down::Holding(outs) = down.0 {
                self.hands.act(&let_go(&outs));
            }
        }
    }
}

// ---------------------------------------------------------------- Windows

/// On everything ClickHub presses, so that it is not changed again.
const OURS: usize = 0x436c_4875;

pub struct Windows {
    /// Where the lights are turned, which takes too long to wait for here.
    turns: Sender<Ask>,
}

impl Hands for Windows {
    fn act(&self, outs: &[Out]) {
        for out in outs {
            if let Out::Turn(turn) = out {
                let _ = self.turns.send(Ask::Turn(*turn));
            }
        }
        let inputs: Vec<INPUT> = outs.iter().filter_map(input).collect();
        // SAFETY: the list is complete and outlives the call.
        unsafe {
            if !inputs.is_empty() {
                SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32);
            }
            if outs.contains(&Out::Lock) {
                LockWorkStation();
            }
        }
    }
}

/// Windows' own numbers for keys that programs do not know by their scan code, and for media.
fn virtual_key(usage: u8) -> Option<u16> {
    Some(match usage {
        0x46 => 0x2c,
        0x48 => 0x13,
        0x53 => 0x90,
        _ => return None,
    })
}

/// The media actions that Windows can be told to do.
pub fn media_key(usage: u16) -> Option<u16> {
    Some(match usage {
        0x00cd => 0xb3,
        0x00b5 => 0xb0,
        0x00b6 => 0xb1,
        0x00b7 => 0xb2,
        0x00e2 => 0xad,
        0x00e9 => 0xaf,
        0x00ea => 0xae,
        0x0192 => 0xb7,
        0x018a => 0xb4,
        0x0194 => 0xb6,
        0x0223 => 0xac,
        0x0221 => 0xaa,
        0x0224 => 0xa6,
        0x0225 => 0xa7,
        0x0227 => 0xa8,
        0x022a => 0xab,
        _ => return None,
    })
}

fn input(out: &Out) -> Option<INPUT> {
    let key = |vk: u16, scan: u16, flags: u32, down: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags | if down { 0 } else { KEYEVENTF_KEYUP }, time: 0, dwExtraInfo: OURS },
        },
    };
    let mouse = |flags: u32, data: i32| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: OURS } },
    };
    Some(match *out {
        Out::Key(usage, down) => {
            let scan = keys::scan_code(usage)?;
            let extended = if scan > 0xff { KEYEVENTF_EXTENDEDKEY } else { 0 };
            match virtual_key(usage) {
                Some(vk) => key(vk, scan & 0xff, extended, down),
                None => key(0, scan & 0xff, extended | KEYEVENTF_SCANCODE, down),
            }
        }
        Out::Media(usage, down) => key(media_key(usage)?, 0, KEYEVENTF_EXTENDEDKEY, down),
        Out::Mouse(button, down) => match (button, down) {
            (1, true) => mouse(MOUSEEVENTF_LEFTDOWN, 0),
            (1, false) => mouse(MOUSEEVENTF_LEFTUP, 0),
            (2, true) => mouse(MOUSEEVENTF_RIGHTDOWN, 0),
            (2, false) => mouse(MOUSEEVENTF_RIGHTUP, 0),
            (4, true) => mouse(MOUSEEVENTF_MIDDLEDOWN, 0),
            (4, false) => mouse(MOUSEEVENTF_MIDDLEUP, 0),
            (8 | 16, _) => mouse(if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, i32::from(button / 8)),
            _ => return None,
        },
        Out::Scroll { sideways, notches } => {
            mouse(if sideways { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL }, i32::from(notches) * 120)
        }
        Out::Lock | Out::Turn(_) => return None,
    })
}

thread_local! {
    static KEYS: RefCell<Option<Remapper>> = const { RefCell::new(None) };
    /// Tests press keys as programs do, which is otherwise left alone.
    static ANY: RefCell<bool> = const { RefCell::new(false) };
}

const CHANGE: u32 = WM_APP;

/// Listens to the keyboard while it exists. Only there when a key was changed, as Windows asks it
/// about every single key.
pub struct Listener {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    next: Arc<Mutex<Option<Plans>>>,
}

impl Listener {
    pub fn start(plans: Plans, turns: Sender<Ask>) -> Option<Self> {
        Self::with(plans, turns, false)
    }

    /// Also change the keys that other programs press, as tests do.
    #[doc(hidden)]
    pub fn with(plans: Plans, turns: Sender<Ask>, any: bool) -> Option<Self> {
        let (ready, is_ready) = channel();
        let next = Arc::new(Mutex::new(None));
        let changed = next.clone();
        let thread = std::thread::spawn(move || {
            KEYS.set(Some(Remapper::new(plans, Arc::new(Windows { turns }))));
            ANY.set(any);
            // SAFETY: the usual life of a hook. It is called on this thread, while it waits for messages.
            unsafe {
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), GetModuleHandleW(null_mut()), 0);
                let _ = ready.send((!hook.is_null()).then(|| GetCurrentThreadId()));
                if hook.is_null() {
                    return;
                }
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    let plans = changed.lock().unwrap_or_else(|e| e.into_inner()).take();
                    if let (CHANGE, Some(plans)) = (message.message, plans) {
                        KEYS.with_borrow_mut(|k| k.as_mut().map(|k| k.change(plans)));
                    }
                }
                UnhookWindowsHookEx(hook);
            }
            KEYS.with_borrow_mut(|k| k.as_mut().map(Remapper::end));
        });
        let thread_id = is_ready.recv().ok()??;
        Some(Self { thread_id, thread: Some(thread), next })
    }

    pub fn change(&self, plans: Plans) {
        *self.next.lock().unwrap_or_else(|e| e.into_inner()) = Some(plans);
        // SAFETY: a thread that is gone only makes this fail.
        unsafe { PostThreadMessageW(self.thread_id, CHANGE, 0, 0) };
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: Windows gives this with every key.
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let pressed = info.flags & LLKHF_INJECTED == 0 || ANY.with_borrow(|any| *any) && info.dwExtraInfo != OURS;
        // Windows makes up keys with higher numbers, to go with others.
        if pressed && info.scanCode <= 0xff {
            let extended = if info.flags & LLKHF_EXTENDED != 0 { 0xe000 } else { 0 };
            if let Some(usage) = keys::from_scan_code(info.scanCode as u16 | extended) {
                let down = info.flags & LLKHF_UP == 0;
                // Never waits: pressing something here can bring this function back in at once.
                let taken = KEYS.with(|k| k.try_borrow_mut().is_ok_and(|mut k| k.as_mut().is_some_and(|k| k.key(usage, down))));
                if taken {
                    return 1;
                }
            }
        }
    }
    // SAFETY: hands on what it was given.
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

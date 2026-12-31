//! The window. One colour, one mouse, and whatever the page adds around it.
//!
//! Every position is worked out from the window's size, so nothing depends on layout: `render`
//! places the mouse and each page places its own words.

mod add;
mod buttons;
mod case;
mod deck;
pub mod field;
mod glow;
mod icon;
mod keyboard;
mod lights;
mod macros;
mod menu;
pub mod motion;
pub mod mouse;
mod mouse_art;
mod parts;
mod pc;
mod pen;
mod profile;
mod rows;
mod settings;
mod speed;
pub mod text;
pub mod theme;

use crate::notice::{self, Notice, On};
use crate::board::{Board, Deck};
use crate::capture::{Capture, SharedPad};
use crate::desktop::{self, Program, Watcher};
use crate::keyboard::Effect;
use crate::onboard::{Binding, BUTTONS, MacroId};
use crate::pc::{Hardware, Part as Shine, Pc};
use crate::score::{Note, Part, Score};
use crate::shelf::ProfileId;
use crate::state::{Action, State, Target};
use crate::store::Store;
use crate::switcher::keyboard_for;
use crate::worker::Opener;
use field::{Field, FieldEvent, Look};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, Hitbox,
    HitboxBehavior, Hsla, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, RenderImage, Role, ScrollHandle, SharedString, Size,
    Subscription, Task, Window, WindowHandle, actions, canvas, div, prelude::*, px,
};
use menu::Menu;
pub use menu::MenuKey;
use mouse::Pose;
use parts::{announced, at, chosen, click, count_lines, link, paragraph};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::time::{Duration, Instant};
use text::{Type, fit, width, words};
use theme::*;

actions!(clickhub, [NextStop, PreviousStop, OpenSettings]);

/// Fonts and keys. Call once, before opening the window.
pub fn init(cx: &mut App) {
    load_fonts(cx);
    // The type sits on moving colours, where coloured edges would show.
    cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
    cx.bind_keys([
        KeyBinding::new("tab", NextStop, None),
        KeyBinding::new("shift-tab", PreviousStop, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
    ]);
    field::bind_keys(cx);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Buttons,
    Lights,
    Speed,
    Macros,
    /// What the keyboard's keys do, and how it shines.
    Keys,
    Glow,
    Pc,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Mouse,
    Keyboard,
    Pc,
}

impl Device {
    pub const ALL: [Device; 3] = [Device::Mouse, Device::Keyboard, Device::Pc];

    pub fn name(self) -> &'static str {
        match self {
            Self::Mouse => "Mouse",
            Self::Keyboard => "Keyboard",
            Self::Pc => "PC",
        }
    }

    fn pages(self) -> &'static [(Page, &'static str)] {
        match self {
            Self::Mouse => {
                &[(Page::Buttons, "Buttons"), (Page::Lights, "Lights"), (Page::Speed, "Speed"), (Page::Macros, "Macros")]
            }
            Self::Keyboard => &[(Page::Keys, "Keys"), (Page::Glow, "Lights")],
            Self::Pc => &[(Page::Pc, "Lights")],
        }
    }

    /// The device a page is about.
    fn of(page: Page) -> Option<Device> {
        match page {
            Page::Settings => None,
            Page::Pc => Some(Self::Pc),
            Page::Keys | Page::Glow => Some(Self::Keyboard),
            _ => Some(Self::Mouse),
        }
    }
}

/// What the window works with: real things, or pretend ones.
pub struct Devices {
    pub mouse: Opener,
    pub keyboard: Box<dyn Deck>,
    pub pc: Box<dyn Hardware>,
    /// Whether the PC's lights were already set before the window opened.
    pub lit: bool,
}

/// Whether this is the app itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    /// It records real keys, sits in the tray and can start with Windows.
    App,
    /// The same to look at, but it changes nothing in Windows.
    Demo,
    /// Not even the keyboard is touched.
    Test,
}

/// What the disc on the right holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Disc {
    Chooser(usize),
    /// What a key of the keyboard does, by its HID usage.
    Key(u8),
    Profile,
    /// The same for a profile of the keyboard.
    DeckProfile,
    /// Things to add to the macro.
    Add,
    /// Programs to give a profile.
    Programs,
    /// How a light of the PC shines.
    Light,
    /// How the keyboard shines.
    Glow,
}

/// What the line under the timeline takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typing {
    Phrase,
    /// An app, a folder or a web address to open.
    App,
}

/// A text field, by what it edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum FieldKey {
    FindAction,
    ProfileName(ProfileId),
    DeckProfileName(ProfileId),
    Hex,
    Seconds,
    Brightness,
    Speed(usize),
    MacroName(MacroId),
    FindMacro,
    Phrase,
    PressedAt(usize),
    ReleasedAt(usize),
    /// The gap of "evenly spaced".
    Beat,
    /// The pause after the last key.
    Rest,
    /// The same three as for the mouse, for a light of the PC.
    ShineHex,
    ShineSeconds,
    ShineBrightness,
    /// And for the keyboard.
    GlowHex,
    GlowSpeed,
    GlowBrightness,
}

enum Drag {
    Hue,
    /// The colour of a light of the PC.
    Shine,
    /// The colour of the keyboard.
    Glow,
    /// Keys that take a colour as the pointer goes over them.
    Paint,
    Speed { index: usize, grip: f32 },
    Note { from: Score, down: usize, part: Part, x: f32, scale: f32, moved: bool },
}

/// What the profile's disc asks before doing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asking {
    Reset,
    Delete,
}

pub struct View {
    pub state: State,
    pub pc: Pc,
    pub board: Board,
    life: Life,
    /// Whether ClickHub starts when the user signs in.
    starts: bool,
    /// When closing the window was refused once, because there are unsaved changes.
    leaving: Option<Instant>,
    /// It was refused because of a save, and goes on after that.
    closes_next: bool,
    /// The mouse has reached its place on the buttons page, so its labels can come.
    arrived: bool,
    /// How much there is to see of the labels and their lines.
    labelled: f32,
    /// Programs that can get a profile: those with a window open, and all others.
    programs: [Vec<Program>; 2],
    icons: icon::Icons,
    /// Show which profile an app has brought, on the mouse and on the keyboard.
    pills: [Option<Sender<Notice>>; 2],
    /// Tells which app is in front. While the window is open the tray leaves that to it, because
    /// it knows of changes that are not saved.
    watcher: Option<(Watcher, Receiver<String>)>,
    title_color: Option<u32>,
    capture: Option<Capture>,
    /// Where clicks are recorded, for the capture to read.
    pad: SharedPad,
    wake: UnboundedSender<()>,
    _listen: Task<()>,
    _watch: Subscription,
    root: FocusHandle,
    handles: HashMap<SharedString, FocusHandle>,
    fields: HashMap<(FieldKey, usize), (Entity<Field>, Subscription)>,
    /// A focused field whose value was changed with an arrow key and has to show it.
    stepped: Option<FieldKey>,
    started: Instant,
    size: Size<Pixels>,
    motion: motion::Motion,
    tick: Option<Task<()>>,
    /// The round button under the pointer, and the one being pressed.
    pointed: Option<SharedString>,
    pressed: Option<SharedString>,
    drag: Option<Drag>,
    menu: Option<Menu>,

    page: Page,
    /// Which device is looked at, and the page last seen of each.
    device: Device,
    last: [Page; 3],
    /// How far the window has gone along the devices, which stand side by side.
    desk: f32,
    /// The disc stays filled while it slides out.
    disc: Option<Disc>,
    disc_open: bool,
    /// 1 while the G-Shift layer is shown.
    layer: usize,
    /// The part of the drawing under the pointer.
    hovered_part: Option<usize>,
    query: String,
    /// The open group in the list of actions, if it is not simply the one of the current action.
    group: Option<Option<usize>>,
    actions_scroll: ScrollHandle,

    /// Newest first, as they were when the disc was opened or the mouse last had news.
    backup_files: Vec<std::path::PathBuf>,
    picked_backup: Option<usize>,
    backups_scroll: ScrollHandle,
    asking: Option<Asking>,
    /// What had the keyboard is going away, so the window takes it back.
    refocus: bool,

    zone: usize,
    /// Whether both lights are edited together. By default they are when they are alike.
    linked: Option<bool>,
    hue_ring: Option<((u32, u32), Arc<RenderImage>)>,
    room_light: Option<([u8; 3], Arc<RenderImage>)>,

    selected_speed: Option<usize>,

    /// The drawing of the PC from where it is looked at now.
    case: Option<Rc<case::Scene>>,
    /// The light of the PC under the pointer.
    hovered_light: Option<Shine>,
    hovered_key: Option<u8>,
    /// The effect of the keyboard that is pointed at in the list.
    tried: Option<Effect>,

    macro_id: Option<MacroId>,
    /// The (layer, button) last chosen for the macro, when it is on several.
    macro_place: Option<(usize, usize)>,
    /// The selected note, by the index of its press, or the selected oddity.
    selected_event: Option<usize>,
    /// The last edit was refused, because a key cannot go down twice.
    tangled: bool,
    typing: Option<Typing>,
    phrase: String,
    focus_phrase: bool,
    picking_color: bool,
    /// The macro that was just given a second part, which is still empty.
    two_parts: Option<MacroId>,
    /// The part that new things go in, if not the second.
    first_part: bool,
    /// What the disc added last.
    added: Option<String>,
    /// Read when it is first needed.
    apps: Option<Vec<crate::apps::App>>,
    /// The character of the phrase that no key types.
    untypable: Option<char>,
    confirm_delete: bool,
    playing: Option<Duration>,
    macro_query: String,
    timeline_scroll: ScrollHandle,
    library_scroll: ScrollHandle,
}

impl View {
    pub fn new(devices: Devices, store: Store, life: Life, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (wake, mut woken) = unbounded();
        let from_worker = wake.clone();
        let (from_keeper, from_board) = (wake.clone(), wake.clone());
        let board = Board::new(devices.keyboard, store.clone(), move || {
            let _ = from_board.unbounded_send(());
        });
        let pc = Pc::new(devices.pc, store.clone(), devices.lit, move || {
            let _ = from_keeper.unbounded_send(());
        });
        let state = State::new(devices.mouse, store, move || {
            let _ = from_worker.unbounded_send(());
        });
        let listen = cx.spawn(async move |view, cx| {
            while woken.next().await.is_some() {
                if view.update(cx, |v: &mut View, cx| v.pump(cx)).is_err() {
                    break;
                }
            }
        });
        let watch = cx.observe_window_activation(window, |v, window, cx| {
            cx.set_reduce_motion(!crate::desktop::animations_enabled());
            if v.life == Life::App {
                // The tray's menu can change this too.
                v.starts = desktop::starts_with_windows();
            }
            if !window.is_window_active() {
                // Keys must not stay captured while another program is in front.
                v.stop_recording();
                cx.notify();
            }
        });
        cx.set_reduce_motion(!crate::desktop::animations_enabled());
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| view.update(cx, |v, cx| v.may_close(cx)).unwrap_or(true));
        let root = cx.focus_handle();
        window.focus(&root, cx);
        let mut view = Self {
            state,
            pc,
            board,
            life,
            starts: life == Life::App && desktop::starts_with_windows(),
            leaving: None,
            closes_next: false,
            arrived: false,
            labelled: 0.0,
            programs: Default::default(),
            icons: Default::default(),
            pills: Default::default(),
            watcher: None,
            title_color: None,
            capture: None,
            pad: SharedPad::default(),
            wake,
            _listen: listen,
            _watch: watch,
            root,
            handles: HashMap::new(),
            fields: HashMap::new(),
            stepped: None,
            started: cx.background_executor().now(),
            size: window.viewport_size(),
            motion: Default::default(),
            tick: None,
            pointed: None,
            pressed: None,
            drag: None,
            menu: None,
            page: Page::Buttons,
            device: Device::Mouse,
            last: [Page::Buttons, Page::Keys, Page::Pc],
            desk: 0.0,
            disc: None,
            disc_open: false,
            layer: 0,
            hovered_part: None,
            query: String::new(),
            group: None,
            actions_scroll: ScrollHandle::new(),
            backup_files: Vec::new(),
            picked_backup: None,
            backups_scroll: ScrollHandle::new(),
            asking: None,
            refocus: false,
            zone: 0,
            linked: None,
            hue_ring: None,
            room_light: None,
            selected_speed: None,
            case: None,
            hovered_light: None,
            hovered_key: None,
            tried: None,
            macro_id: None,
            macro_place: None,
            selected_event: None,
            tangled: false,
            typing: None,
            phrase: String::new(),
            focus_phrase: false,
            picking_color: false,
            two_parts: None,
            first_part: false,
            added: None,
            apps: None,
            untypable: None,
            confirm_delete: false,
            playing: None,
            macro_query: String::new(),
            timeline_scroll: ScrollHandle::new(),
            library_scroll: ScrollHandle::new(),
        };
        view.watch_apps();
        view
    }

    /// Follow the app in front, if that is turned on.
    fn watch_apps(&mut self) {
        if self.life != Life::App || !self.state.settings().tray {
            self.watcher = None;
        } else if self.watcher.is_none() {
            let (tell, front) = channel();
            let wake = self.wake.clone();
            let watcher = Watcher::start(move |app| {
                let _ = tell.send(app);
                let _ = wake.unbounded_send(());
            });
            self.watcher = watcher.map(|w| (w, front));
        }
    }

    /// Collect news from the worker and the keyboard hook.
    pub fn pump(&mut self, cx: &mut Context<Self>) {
        if let Some(app) = self.watcher.as_ref().and_then(|(_, front)| front.try_iter().last()) {
            self.app_in_front(app);
            cx.notify();
        }
        let mut news = self.state.handle_events() | self.pc.handle_events() | self.board.handle_events();
        if let Some(id) = self.state.take_followed() {
            self.tell_of(On::Mouse, id, self.state.name_of(id));
        }
        if let Some(capture) = &self.capture {
            for key in capture.events.try_iter().collect::<Vec<_>>() {
                self.state.on_key(key);
                news = true;
            }
            self.take_recorded();
            if self.state.recording().is_none() {
                self.capture = None;
            }
        }
        if self.closes_next && !self.state.busy() {
            self.closes_next = false;
            if self.may_close(cx) {
                cx.quit();
            }
        }
        if news {
            if self.disc == Some(Disc::Profile) {
                self.backup_files = self.state.store.backups();
            }
            cx.notify();
        }
    }

    /// Put the devices on the profiles of this app, if it has any.
    pub fn app_in_front(&mut self, app: String) {
        if let Some(id) = keyboard_for(&self.state.settings().apps, &app) {
            let before = self.board.current();
            self.board.follow_app(id);
            if self.board.current() != before {
                self.tell_of(On::Keyboard, id, self.board.name_of(id));
            }
            // Nothing is drawn while the window is minimised, so it cannot wait for that.
            self.keep_board(false);
        }
        self.state.follow(app);
    }

    /// Say on the screen that an app brought its profile. What is clicked in the window shows there.
    fn tell_of(&mut self, on: On, id: usize, name: String) {
        if self.life == Life::App {
            let _ = self.pills[on as usize].get_or_insert_with(|| notice::start(on)).send(Notice::Profile { on, id, name });
        }
    }

    /// Store and show what changed about the keyboard, and tell the tray. `heard` if that has to hear
    /// of something else already.
    fn keep_board(&mut self, heard: bool) {
        if (self.board.apply() || heard) && self.life == Life::App && self.state.settings().tray {
            let _ = crate::tray::start();
            crate::tray::keys_changed();
        }
    }

    // ------------------------------------------------------------ going places

    /// Back to where one was on a device.
    pub fn go_to(&mut self, device: Device) {
        self.show_page(self.last[device as usize]);
    }

    pub fn show_page(&mut self, page: Page) {
        self.stop_recording();
        self.page = page;
        if let Some(device) = Device::of(page) {
            (self.device, self.last[device as usize]) = (device, page);
        }
        self.board.watch(Device::of(page) == Some(Device::Keyboard));
        self.pc.watch(page == Page::Pc);
        self.close_disc();
        self.selected_event = None;
        self.put_tools_away();
        self.hovered_part = None;
        self.hovered_light = None;
        self.hovered_key = None;
    }

    pub fn show_profile(&mut self, id: ProfileId) {
        self.stop_recording();
        if self.device == Device::Keyboard {
            self.board.show_profile(id);
        } else {
            self.state.show_profile(id);
        }
        self.look_afresh();
    }

    /// Another profile is shown, so what was picked in the last one is not any more.
    fn look_afresh(&mut self) {
        self.linked = None;
        self.selected_speed = None;
        self.macro_place = None;
        if !matches!(self.disc, Some(Disc::Profile | Disc::DeckProfile)) {
            self.close_disc();
        }
    }

    /// Add a profile and open its disc, to give it a name.
    pub fn add_profile(&mut self) {
        if self.device == Device::Keyboard {
            if self.board.can_add_profile() {
                self.board.new_profile();
                self.look_afresh();
                self.open_profile();
            }
        } else if self.state.can_add_profile() {
            self.state.new_profile();
            self.look_afresh();
            self.open_profile();
        }
    }

    pub fn choose_button(&mut self, button: usize) {
        self.stop_recording();
        self.open_actions(Disc::Chooser(button));
    }

    fn open_actions(&mut self, disc: Disc) {
        self.disc = Some(disc);
        self.disc_open = true;
        self.query.clear();
        self.group = None;
        self.actions_scroll = ScrollHandle::new();
    }

    pub fn show_layer(&mut self, layer: usize) {
        self.stop_recording();
        self.layer = layer;
    }

    pub fn open_profile(&mut self) {
        self.stop_recording();
        self.disc = Some(if self.device == Device::Keyboard { Disc::DeckProfile } else { Disc::Profile });
        self.disc_open = true;
        self.backup_files = self.state.store.backups();
        self.picked_backup = None;
        self.asking = None;
    }

    fn close_disc(&mut self) {
        if self.disc_open {
            self.stop_recording();
            self.refocus = true;
        }
        self.disc_open = false;
        self.menu = None;
    }

    pub fn show_macro(&mut self, id: MacroId) {
        self.stop_recording();
        self.macro_id = Some(id);
        self.macro_place = None;
        self.selected_event = None;
        self.put_tools_away();
        (self.two_parts, self.first_part) = (None, false);
        self.timeline_scroll = ScrollHandle::new();
    }

    pub fn select_event(&mut self, event: Option<usize>) {
        self.selected_event = event;
    }

    pub fn pick_backup(&mut self, index: usize) {
        self.picked_backup = Some(index);
    }

    pub fn ask_reset(&mut self) {
        self.asking = Some(Asking::Reset);
    }

    pub fn ask_delete(&mut self) {
        self.asking = Some(Asking::Delete);
    }

    /// Close whatever was open for the macro, without changing the macro.
    fn put_tools_away(&mut self) {
        self.tangled = false;
        self.typing = None;
        self.untypable = None;
        self.picking_color = false;
        self.confirm_delete = false;
        self.playing = None;
        self.added = None;
    }

    pub fn start_typing(&mut self, what: Typing, text: &str) {
        self.put_tools_away();
        self.selected_event = None;
        (self.typing, self.focus_phrase) = (Some(what), true);
        self.phrase = text.into();
    }

    pub fn pick_color(&mut self) {
        self.put_tools_away();
        self.selected_event = None;
        self.picking_color = true;
    }

    /// Which part of the macro new things go in, when it has two.
    fn part_to_fill(&self) -> Option<usize> {
        let id = self.macro_id?;
        let two = self.two_parts == Some(id) || self.state.has_macro(id) && self.state.is_sequence(id);
        two.then_some(usize::from(!self.first_part))
    }

    pub fn search_actions(&mut self, text: &str) {
        self.query = text.into();
    }

    /// Unfold one group in the list of actions.
    pub fn open_group(&mut self, group: usize) {
        self.group = Some(Some(group));
    }

    pub fn page(&self) -> Page {
        self.page
    }

    fn start_recording(&mut self, target: Target) {
        let part = self.part_to_fill();
        self.state.record_part(target, part);
        if self.life != Life::Test {
            let wake = self.wake.clone();
            // A shortcut for a button is keys only.
            let pad = matches!(target, Target::Macro(_)).then(|| self.pad.clone());
            self.capture = Capture::start(pad, move || {
                let _ = wake.unbounded_send(());
            });
            if self.capture.is_none() {
                self.state.fail_recording();
            }
        }
    }

    /// A shortcut that was recorded for a key of the keyboard.
    pub fn take_recorded(&mut self) {
        if let Some((key, action)) = self.state.take_recorded() {
            self.change_key(key, Some(action));
        }
    }

    fn stop_recording(&mut self) {
        self.capture = None;
        self.state.stop_recording();
    }

    // ------------------------------------------------------------ shared by the pages

    /// The profile's colour, or that of the PC's light.
    fn page_color(&self) -> Hsla {
        match Device::of(self.page) {
            Some(Device::Pc) => return self.pc_color(),
            Some(Device::Keyboard) => return self.deck_color(),
            _ => {}
        }
        // Without a mouse the window waits in blue.
        profile_color(if self.state.config().is_some() { self.state.current() } else { 3 })
    }

    /// The colour of type on the page.
    fn front(&self) -> Hsla {
        rgb(if self.is_dark() { CREAM } else { INK })
    }

    /// Whether the page is a dark room, to see a light in or because it is off.
    fn is_dark(&self) -> bool {
        match self.page {
            Page::Lights => true,
            Page::Glow => self.glow_is_dark(),
            Page::Pc => self.pc_is_dark(),
            _ => false,
        }
    }

    /// Which profile and light a field belongs to, if its key does not say.
    fn home_of(&self, key: FieldKey) -> usize {
        match key {
            FieldKey::Speed(_) => self.state.current(),
            FieldKey::Hex | FieldKey::Seconds | FieldKey::Brightness => {
                let zone = if self.lights_linked() { 2 } else { self.zone };
                3 * self.state.current() + zone
            }
            FieldKey::ShineHex | FieldKey::ShineSeconds | FieldKey::ShineBrightness => {
                if self.pc.apart() { self.pc.part() as usize } else { Shine::ALL.len() }
            }
            _ => 0,
        }
    }

    /// The field for `key`, showing `text` unless it is being typed in.
    fn field(&mut self, key: FieldKey, text: &str, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Entity<Field> {
        let home = self.home_of(key);
        let entry = self.fields.entry((key, home)).or_insert_with(|| {
            let first = look.clone();
            let field = cx.new(|cx| Field::new(first, window, cx));
            let subscription = cx.subscribe_in(&field, window, move |v, field, event: &FieldEvent, window, cx| {
                if v.home_of(key) != home {
                    // Left behind on another profile, so it has nothing to say about this one.
                    return;
                }
                let text = field.read(cx).text().to_owned();
                v.on_field(key, *event, &text, window, cx);
                cx.notify();
            });
            (field, subscription)
        });
        let field = entry.0.clone();
        let stepped = self.stepped.take_if(|k| *k == key).is_some();
        field.update(cx, |f, _| {
            f.dress(look);
            if stepped || !f.focus.is_focused(window) {
                f.show(text);
            }
        });
        field
    }

    fn on_field(&mut self, key: FieldKey, event: FieldEvent, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            FieldKey::FindAction => self.on_find_action(event, text, window, cx),
            FieldKey::DeckProfileName(id) => {
                if event == FieldEvent::Edited && id == self.board.current() {
                    self.board.rename_profile(text);
                }
            }
            FieldKey::ProfileName(slot) => {
                if event == FieldEvent::Edited && slot == self.state.current() {
                    self.state.rename_slot(text);
                }
            }
            FieldKey::Hex | FieldKey::Seconds | FieldKey::Brightness => self.on_light_field(key, event, text),
            FieldKey::ShineHex | FieldKey::ShineSeconds | FieldKey::ShineBrightness => self.on_shine_field(key, event, text),
            FieldKey::GlowHex | FieldKey::GlowSpeed | FieldKey::GlowBrightness => self.on_glow_field(key, event, text),
            FieldKey::Speed(index) => self.on_speed_field(index, event, text),
            FieldKey::MacroName(id) => {
                if event == FieldEvent::Edited {
                    self.state.rename_macro(id, text);
                }
            }
            FieldKey::FindMacro => self.on_find_macro(event, text),
            FieldKey::Phrase => match event {
                FieldEvent::Edited => self.phrase = text.into(),
                FieldEvent::Entered => self.add_typed(),
                _ => {}
            },
            FieldKey::Beat | FieldKey::Rest => self.on_gap_field(key, event, text),
            FieldKey::PressedAt(down) | FieldKey::ReleasedAt(down) => {
                let release = matches!(key, FieldKey::ReleasedAt(_));
                self.on_time_field(down, release, event, text);
            }
        }
        if matches!(event, FieldEvent::Stepped(_)) {
            self.stepped = Some(key);
        }
        // Enter is done with a number or a name.
        let stays = matches!(key, FieldKey::FindAction | FieldKey::FindMacro);
        if event == FieldEvent::Entered && !stays {
            window.focus(&self.root, cx);
        }
    }

    /// The action being chosen in the disc.
    fn chosen_action(&self) -> Option<Binding> {
        match self.disc {
            Some(Disc::Chooser(button)) => Some(self.state.slot().buttons[self.layer][button].clone()),
            Some(Disc::Key(key)) => self.key_action(key),
            _ => None,
        }
    }

    fn put_shortcut(&mut self, mods: u8, usage: u8) {
        let binding = if (mods, usage) == (0, 0) { Binding::Disabled } else { Binding::Key { mods, usage } };
        match self.disc {
            Some(Disc::Chooser(button)) => self.state.assign(self.layer, button, binding),
            Some(Disc::Key(key)) => self.change_key(key, Some(binding)),
            _ => {}
        }
    }

    /// The selected macro.
    fn current_macro(&mut self) -> Option<MacroId> {
        if self.macro_id.is_none_or(|id| !self.state.has_macro(id)) {
            self.macro_id = self.state.config().and_then(|c| c.macros.keys().next().copied());
        }
        self.macro_id
    }

    /// The selected note of the selected macro.
    fn note(&self) -> Option<Note> {
        let id = self.macro_id.filter(|id| self.state.has_macro(*id))?;
        self.state.score(id).read().note(self.selected_event?).cloned()
    }

    /// Where the mouse belongs on this page: the drawing's pose, its cable's width, and which way
    /// down is for its shadow.
    fn pose(&self, w: f32, h: f32) -> (Pose, f32, (f32, f32)) {
        let wide = |x, y, degrees, scale| Pose { x, y, degrees, scale };
        if self.state.config().is_none() {
            return (wide(w - 420.0, 150.0, 24.0, 1.5), 9.0, (0.0, 18.0));
        }
        // While another device is looked at, it waits as it was left.
        let page = if Device::of(self.page).is_some_and(|d| d != Device::Mouse) { self.last[0] } else { self.page };
        match page {
            Page::Buttons => {
                let narrow = self.disc_open && w < 1240.0;
                let s = (h - 160.0) / 505.0 * if narrow { 0.93 } else { 1.0 };
                // With the disc open the cable still has to clear the names of the pages.
                let x = match () {
                    _ if !self.disc_open => w / 2.0,
                    _ if narrow => 430.0,
                    _ => ((w - 455.0) / 2.0 + 34.0).max(454.0),
                };
                (wide(x - 150.0 * s, 124.0 - 28.0 * s, 0.0, s), 9.0, (0.0, 18.0))
            }
            Page::Lights => {
                let s = (h - 330.0) / 498.0;
                (wide(w / 2.0 - 150.0 * s, h / 2.0 + 26.0 - 268.0 * s, 0.0, s), 9.0, (0.0, 18.0))
            }
            // In a low window it moves up, to leave room for the button below it, and aside, to stay
            // clear of the names of the pages.
            Page::Speed => {
                let y = h / 2.0 - 278.0;
                let up = (y - (h - 660.0)).max(0.0);
                (wide(-153.0 - 0.9 * up, y - up, 0.0, 1.02), 9.0, (0.0, 18.0))
            }
            // Leaning on the right side, out of the way of the words.
            Page::Settings => (wide(w - 300.0, 190.0, 24.0, 1.2), 9.0, (0.0, 18.0)),
            Page::Macros => (wide(296.0, cable_y(h) - 0.98 * mouse::CABLE, 90.0, 0.98), 15.3, (18.0, 0.0)),
            Page::Keys | Page::Glow | Page::Pc => unreachable!("these are not about the mouse"),
        }
    }

    // ------------------------------------------------------------ the frame

    fn navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let color = self.front();
        let mut top = div().flex().gap(px(26.0));
        for (page, name) in self.device.pages().iter().copied().chain([(Page::Settings, "Settings")]) {
            let on = page == self.page;
            // With the disc open the mouse's cable runs where this word is.
            if page == Page::Settings && !on && self.disc_open {
                continue;
            }
            let kind = Type::new(19.0, if on { HEAVY } else { MEDIUM });
            let tab = self.quiet(name, kind, color, on, window, cx);
            let tab = tab.role(Role::Tab).aria_selected(on).py(px(6.0));
            top = top.child(tab.on_click(click(cx, move |v, _, _| v.show_page(page))));
        }
        let mut below = div().flex().gap(px(20.0));
        for (i, (name, on)) in self.sections().into_iter().enumerate() {
            let kind = Type::new(17.0, if on { HEAVY } else { MEDIUM });
            let dot = div().size(px(9.0)).rounded(px(4.5)).border_2().border_color(color).when(on, |d| d.bg(color));
            let button = self.press(name, name, color, window, cx);
            let button = chosen(button, on)
                .opacity(if on { 1.0 } else { 0.74 })
                .hover(|s| s.opacity(1.0))
                .py(px(4.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(dot)
                .child(words(name, kind, color));
            below = below.child(button.on_click(click(cx, move |v, _, _| v.pick_section(i))));
        }
        let live = self.live_speed().filter(|_| self.page == Page::Speed).map(|text| {
            announced("live speed", &text, words(text.clone(), Type::new(17.0, MEDIUM), color)).py(px(4.0))
        });
        // Below the devices.
        at(40.0, 46.0).flex().flex_col().gap(px(6.0)).child(top).child(below.children(live)).into_any_element()
    }

    /// The choices under the page names.
    fn sections(&self) -> Vec<(&'static str, bool)> {
        match self.page {
            Page::Buttons => vec![("Normal", self.layer == 0), ("With G-Shift held", self.layer == 1)],
            Page::Lights => {
                let linked = self.lights_linked();
                vec![
                    ("Both lights", linked),
                    ("Stripes", !linked && self.zone == 0),
                    ("Logo", !linked && self.zone == 1),
                ]
            }
            Page::Pc => {
                let apart = self.pc.apart();
                vec![("All lights together", !apart), ("Part by part", apart)]
            }
            Page::Glow => self.glow_sections(),
            Page::Speed | Page::Macros | Page::Keys | Page::Settings => vec![],
        }
    }

    fn pick_section(&mut self, index: usize) {
        match (self.page, index) {
            (Page::Buttons, i) => self.show_layer(i),
            (Page::Lights, 0) => {
                self.linked = Some(true);
                self.state.match_lights(self.zone);
            }
            (Page::Lights, i) => (self.linked, self.zone) = (Some(false), i - 1),
            (Page::Pc, i) => {
                self.close_disc();
                self.pc.set_apart(i == 1);
            }
            (Page::Glow, i) => self.pick_glow_section(i),
            _ => {}
        }
    }

    /// The profile's name, a dot for every profile, and one to add another.
    fn profiles(&mut self, w: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let show = self.motion.to("profiles", if self.disc_open { 0.0 } else { 1.0 }, 0.3, motion::EASE);
        let (color, back) = (self.front(), if self.is_dark() { rgb(INK) } else { rgb(CREAM) });
        // The keyboard is always on the one that is shown.
        let deck = self.device == Device::Keyboard;
        let (current, ids, more) = if deck {
            (self.board.current(), self.board.profiles(), self.board.can_add_profile())
        } else {
            (self.state.current(), self.state.profiles(), self.state.can_add_profile())
        };
        let name_of = |v: &Self, id| if deck { v.board.name_of(id) } else { v.state.name_of(id) };
        let in_use = self.state.profile_in_use();

        // Everything stays to the right of the cable. Big dots next to the name if they fit there,
        // or else small ones below it.
        let count = ids.len() + usize::from(more);
        let space = w / 2.0 - 65.0;
        let row = |n: usize| 39.0 * n as f32 + 3.0;
        let big = row(count) + 205.0 <= space;
        let (cell, dot_size, gap) = if big { (30.0, 30.0, 9.0) } else { (28.0, 23.0, 3.0) };
        let on_size = if big { 42.0 } else { 28.0 };
        let per_row = if big { count } else { ((space + gap) / (cell + gap)) as usize };
        // Rows of about the same length.
        let per_row = count.div_ceil(count.div_ceil(per_row));
        let number = Type::new(if big { 17.0 } else { 14.0 }, HEAVY);

        let on_mouse = deck || self.state.is_on_mouse(current);
        let state = match in_use {
            _ if deck => "in use",
            Some(id) if id == current => "in use",
            _ if !on_mouse => "on this PC",
            _ if self.state.slot().enabled => "",
            _ => "skipped",
        };
        let full = name_of(self, current);
        let label = format!("{full}{}{state}. Profile settings", if state.is_empty() { "" } else { ", " });
        let (kind, small) = (Type::new(24.0, HEAVY), Type::new(17.0, MEDIUM).level_with(Type::new(24.0, HEAVY)));
        let beside = if big { row(count) + 22.0 } else { 0.0 };
        let room = space - beside - 10.0 - width(window, state, small);
        let short = fit(window, &full, kind, room);
        let name = self
            .press("profile", label, color, window, cx)
            .when(big, |d| d.my(px(8.0)))
            .h(px(30.0))
            .flex()
            .items_start()
            .gap(px(10.0))
            .child(words(short, kind, color))
            .children((!state.is_empty()).then(|| words(state, small, color)))
            .on_click(click(cx, |v, _, _| v.open_profile()));

        let mut dots = Vec::new();
        for id in ids {
            let on = id == current;
            let size = if on { on_size } else { dot_size };
            let kept = !deck && !self.state.is_on_mouse(id);
            // The ones on the mouse are filled, the ones that wait on the PC are rings.
            let (fill, edge, ink) = match (kept, on) {
                (false, true) => (color, color, back),
                (false, false) => (profile_color(id), profile_color(id), rgb(INK)),
                (true, true) => (gpui::transparent_black(), color, color),
                (true, false) => (gpui::transparent_black(), profile_color(id), color),
            };
            let text = (id + 1).to_string();
            let called = format!("Profile {text}");
            let name = name_of(self, id);
            let label = if name == called { called } else { format!("{called}, {name}") };
            let label = if kept { format!("{label}, on this PC") } else { label };
            let wide = if big { size } else { cell };
            let (dot, k) = self.bubble(&format!("dot {id}"), label, (wide / 2.0, size.max(cell) / 2.0), size, fill, color, window, cx);
            let dot = chosen(dot, on)
                .when(kept, |d| d.border(px(if big { 4.0 } else { 3.0 })).border_color(edge))
                .on_click(click(cx, move |v, _, _| v.show_profile(id)))
                .child(words(text, number.scaled(k), ink));
            dots.push(div().relative().flex_none().w(px(wide)).h(px(size.max(cell))).child(dot));
        }
        if more {
            let place = (cell / 2.0, cell / 2.0);
            let (add, k) =
                self.bubble("add profile", "Add a profile", place, dot_size, gpui::transparent_black(), color, window, cx);
            let bar = |w: f32, h: f32| round_bar((dot_size * k - w * k) / 2.0, (dot_size * k - h * k) / 2.0, w * k, h * k, color);
            let long = if big { 16.0 } else { 13.0 };
            let add = add.child(bar(long, 3.5)).child(bar(3.5, long)).on_click(click(cx, |v, window, cx| {
                v.add_profile();
                window.focus(&v.root, cx);
            }));
            dots.push(div().relative().flex_none().size(px(cell)).child(add));
        }
        let mut rows = div().flex_none().flex().flex_col().items_end().gap(px(gap));
        while !dots.is_empty() {
            let line: Vec<_> = dots.drain(..per_row.clamp(1, dots.len())).collect();
            rows = rows.child(div().flex().items_center().gap(px(gap)).children(line));
        }
        div()
            .absolute()
            .right(px(40.0))
            .top(px(24.0))
            .flex()
            .map(|d| if big { d.items_center().gap(px(22.0)) } else { d.flex_col().items_end().gap(px(6.0)) })
            .opacity(show)
            .when(show > 0.0, |d| d.child(name).child(rows))
            .into_any_element()
    }

    /// Bottom left: the one thing that needs doing.
    fn advice(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Unsaved changes to the mouse stay in sight on the pages of other devices, but for the one
        // that has no room for them.
        let mut advice = if self.page == Page::Glow || self.page == Page::Keys && !self.state.is_dirty() {
            self.deck_advice()
        } else if self.page == Page::Pc && !self.state.is_dirty() {
            self.pc.advice(self.starts || self.life != Life::App, self.state.settings().tray)
        } else {
            self.state.advice(self.page == Page::Buttons && self.layer == 1)
        };
        let asked = self.leaving.is_some_and(|at| cx.background_executor().now().saturating_duration_since(at) < LEAVING);
        if asked && self.state.is_dirty() && !self.state.busy() {
            advice.text = "Not saved yet. Save, or close again to drop your changes.".into();
            advice.short = "Not saved. Close again to drop it.".into();
        }
        let (color, back) = (self.front(), if self.is_dark() { rgb(INK) } else { rgb(CREAM) });
        let kind = Type::new(17.0, MEDIUM).line(22.95);
        let mut left = 0.0;
        let mut out = div().absolute().left(px(40.0)).bottom(px(34.0)).flex().items_center();
        if let Some(action) = advice.action {
            left = 104.0 + 18.0;
            let (label, lines): (_, &[&str]) = match action {
                Action::Save => ("Save", &["Save"]),
                Action::TakeOver | Action::TakeOverFans => ("Take over", &["Take", "over"]),
            };
            let (button, k) = self.bubble("main", label, (52.0, 52.0), 104.0, color, color, window, cx);
            let type_ = Type::new(23.0, HEAVY).line(24.15).scaled(k);
            let button = button
                .when(!advice.ready, |b| b.opacity(0.45).cursor_default().aria_description("Not possible yet"))
                .children(lines.iter().map(|l| words(*l, type_, back)))
                .on_click(click(cx, move |v, _, _| match action {
                    _ if !advice.ready => {}
                    Action::Save => v.state.save(),
                    Action::TakeOver => v.state.use_profile(),
                    Action::TakeOverFans => v.pc.take_over(),
                }));
            out = out.child(div().relative().flex_none().size(px(104.0)).mr(px(18.0)).child(button));
        }
        let mut column = div().flex().flex_col().items_start();
        // The type must not run over the mouse, which is as dark as it is.
        let widest: f32 = if self.page == Page::Buttons && !self.disc_open { 330.0 } else { 274.0 } - left;
        let links = if advice.undo || advice.take_over { 31.0 } else { 0.0 };
        let pose = self.pose(w, h).0;
        let room_for = |lines: usize| {
            let bottom = h - 34.0;
            let top = bottom - links - lines as f32 * kind.line;
            match self.page {
                Page::Buttons => widest.min(mouse::left_edge(&pose, top, bottom) - 40.0 - left - 10.0),
                Page::Macros if top < cable_y(h) + 106.0 => 0.0,
                Page::Pc => widest.min(self.beside_pc(w, h, top) - left),
                Page::Keys | Page::Glow => w * 0.5 - left,
                _ => widest,
            }
        };
        let fits = |text: &str| {
            (1..=8).map(room_for).zip(1..).find(|(room, n)| *room > 90.0 && count_lines(text, kind, *room, window) <= *n)
        };
        let (text, room) = match (fits(&advice.text), fits(&advice.short)) {
            (Some((room, n)), _) if n <= 6 => (&advice.text, room),
            (_, Some((room, _))) => (&advice.short, room),
            _ => (&advice.short, widest),
        };
        let lines = paragraph(text, kind, color, room, false, window);
        column = column.child(announced("advice", &advice.text, lines));
        if advice.undo || advice.take_over {
            let small = Type::new(17.0, HEAVY).line(22.95);
            let mut links = div().flex().gap(px(18.0)).pt(px(4.0));
            if advice.undo {
                let undo = self.press("undo", "Undo", color, window, cx).child(link("Undo", small, color).pb(px(4.0)));
                links = links.child(undo.on_click(click(cx, |v, _, _| {
                    v.stop_recording();
                    v.selected_event = None;
                    v.state.undo();
                })));
            }
            if advice.take_over {
                let take = self.press("take over", "Take over", color, window, cx);
                let take = take.child(link("Take over", small, color).pb(px(4.0)));
                links = links.child(take.on_click(click(cx, |v, _, _| v.state.use_profile())));
            }
            column = column.child(links);
        }
        out.child(column).into_any_element()
    }

    /// The drawing, and everything that follows the pointer across the whole window.
    fn stage(&mut self, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let online = self.state.config().is_some();
        let (target, cable_width, down) = self.pose(w, h);
        let mut glide = |name: &str, to: f32| self.motion.to(name, to, 0.65, motion::GLIDE);
        let pose = Pose {
            x: glide("mouse x", target.x) - self.desk,
            y: glide("mouse y", target.y),
            degrees: glide("mouse turn", target.degrees),
            scale: glide("mouse size", target.scale),
        };
        let shadow = (glide("shadow x", down.0), glide("shadow y", down.1));
        let cable_width = glide("cable", cable_width);
        let page = self.page_color();
        let on_buttons = online && self.page == Page::Buttons;
        // To less than a pixel. Once there, the labels ride along when the disc moves the mouse.
        let off = [pose.x - target.x, pose.y - target.y, 500.0 * (pose.scale - target.scale), 5.0 * (pose.degrees - target.degrees)];
        self.arrived = on_buttons && (self.arrived || off.iter().all(|o| o.abs() < 1.0));
        let labelled = self.motion.to("labels", if self.arrived { 1.0 } else { 0.0 }, 0.2, motion::EASE);
        self.labelled = if self.arrived { labelled } else { 0.0 };
        let chosen = match self.disc {
            Some(Disc::Chooser(b)) if self.disc_open => Some(b),
            _ => None,
        };
        let fills = std::array::from_fn::<Hsla, BUTTONS, _>(|i| {
            if on_buttons && (chosen == Some(i) || self.hovered_part == Some(i)) {
                page
            } else {
                mouse::button_color(i)
            }
        });
        let lights = if online { self.light_glows() } else { [mouse::Glow { color: page, strength: 0.0 }; 2] };
        let dots = std::array::from_fn(|i| match self.state.config().map(|_| &self.state.slot().buttons[self.layer][i]) {
            Some(Binding::Macro(id)) if on_buttons && self.state.has_macro(*id) => self.state.sheet(*id).color.map(from_bytes),
            _ => None,
        });
        let look = mouse::Look {
            dots,
            pose,
            page,
            cable: if online { -3000.0 } else { -400.0 },
            cable_width,
            shadow,
            fills,
            pointers: self.labelled,
            lights,
        };
        let desk = self.desk;
        let view = cx.entity();
        let pointing = on_buttons && self.hovered_part.is_some();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox: Hitbox, window, cx| {
                // Its cable goes on far beyond the window, but not into the pages of other devices.
                let own = gpui::ContentMask { bounds: Bounds::new(gpui::point(px(-desk), px(0.0)), gpui::size(px(w), px(h))) };
                window.with_content_mask(Some(own), |window| mouse::paint(window, &look, cx));
                if pointing {
                    window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                }
                let part = move |at: Point<Pixels>, window: &Window| {
                    let over = on_buttons && hitbox.is_hovered(window);
                    over.then(|| mouse::button_at(&target, at.x.into(), at.y.into())).flatten()
                };
                let (v, find) = (view.clone(), part.clone());
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let over = find(e.position, window);
                    v.update(cx, |v, cx| {
                        if v.drag.is_some() {
                            v.drag_to(e.position.x.into(), e.position.y.into());
                            cx.notify();
                        }
                        if v.hovered_part != over {
                            v.hovered_part = over;
                            cx.notify();
                        }
                    });
                });
                let v = view.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                        v.update(cx, |v, cx| {
                            if v.drag.take().is_some() || v.pressed.take().is_some() {
                                v.pressed = None;
                                cx.notify();
                            }
                        });
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && e.button == MouseButton::Left
                        && let Some(button) = part(e.position, window)
                    {
                        v.update(cx, |v, cx| {
                            v.choose_button(button);
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// Whether the window can go. A save is never cut short, and unsaved changes are not dropped
    /// at the first click.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        let now = cx.background_executor().now();
        let asked = self.leaving.is_some_and(|at| now.saturating_duration_since(at) < LEAVING);
        if self.state.busy() || self.state.is_dirty() && !asked {
            self.closes_next = self.state.busy();
            if !self.closes_next {
                self.leaving = Some(now);
            }
            return false;
        }
        self.stop_recording();
        self.state.store_library();
        if self.life != Life::App || !crate::tray::is_running() {
            self.pc.leave();
        }
        self.board.leave();
        if self.life == Life::App && self.state.settings().tray && self.state.tell_about_tray() {
            crate::tray::tell_where_it_went();
        }
        true
    }

    fn drag_to(&mut self, x: f32, y: f32) {
        match self.drag {
            Some(Drag::Hue) => self.drag_hue(x, y),
            Some(Drag::Shine) => self.drag_shine(y),
            Some(Drag::Paint) => self.drag_paint(x, y),
            Some(Drag::Glow) => self.drag_glow(y),
            Some(Drag::Speed { .. }) => self.drag_speed(x),
            Some(Drag::Note { .. }) => self.drag_note(x),
            None => {}
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.state.recording().is_none() {
            if self.disc_open {
                self.close_disc();
            }
            self.selected_event = None;
            self.put_tools_away();
            window.focus(&self.root, cx);
            cx.notify();
        }
    }

    fn offline(&mut self, w: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let color = rgb(INK);
        let small = Type::new(22.0, MEDIUM);
        let meanwhile = self.others(color, small, window, cx);
        let big = Type::new(116.0, HEAVY).tight(-0.045).line(106.72).scaled((w / 1240.0).min(1.0));
        div()
            .absolute()
            .left(px(64.0))
            .bottom(px(64.0))
            .child(announced(
                "offline",
                "Plug in your mouse. ClickHub is looking for a G502 HERO.",
                paragraph("Plug in your mouse", big, color, 660.0_f32.min(w - 128.0), false, window),
            ))
            .child(div().mt(px(22.0)).child(words("ClickHub is looking for a G502 HERO.", small, color)))
            .child(meanwhile)
            .into_any_element()
    }
}

/// The height of the cable on the macros page, which is its timeline.
fn cable_y(h: f32) -> f32 {
    (h * 0.605).round()
}

/// A plain bar with round ends.
fn round_bar(x: f32, y: f32, w: f32, h: f32, fill: Hsla) -> gpui::Div {
    at(x, y).w(px(w)).h(px(h)).rounded(px(w.min(h) / 2.0)).bg(fill)
}

/// A plain filled circle.
fn round(x: f32, y: f32, d: f32, fill: Hsla) -> gpui::Div {
    at(x - d / 2.0, y - d / 2.0).size(px(d)).rounded(px(d / 2.0)).bg(fill)
}

impl View {
    /// The page's colour fills the window, title bar included. Windows 10 ignores this.
    fn tint_title_bar(&mut self, ground: gpui::Rgba, window: &Window) {
        let color = blue_green_red(ground);
        if self.title_color.replace(color) == Some(color) {
            return;
        }
        if let Some(handle) = window_handle(window) {
            let logo = blue_green_red(rgb(PROFILE_COLORS[1]).into());
            paint_title_bar(handle as _, color, blue_green_red(self.front().into()), color == logo);
        }
    }
}

/// Windows' own handle for the window.
fn window_handle(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// A colour the way Windows writes it.
fn blue_green_red(c: gpui::Rgba) -> u32 {
    let byte = |v: f32| (v * 255.0).round() as u32;
    byte(c.b) << 16 | byte(c.g) << 8 | byte(c.r)
}

/// `hide_logo` is whether the bar is as orange as the logo, which then needs its light version.
fn paint_title_bar(window: windows_sys::Win32::Foundation::HWND, back: u32, text: u32, hide_logo: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_SMALL, IMAGE_ICON, LR_SHARED, LoadImageW, SM_CXSMICON, SendMessageW, WM_SETICON,
    };
    // SAFETY: the window is alive while it is drawn, each attribute is one COLORREF, and shared
    // icons stay loaded until the program ends.
    unsafe {
        for (what, color) in [(DWMWA_CAPTION_COLOR, back), (DWMWA_TEXT_COLOR, text)] {
            DwmSetWindowAttribute(window, what as u32, (&raw const color).cast(), 4);
        }
        let id = if hide_logo { 2 } else { 1 };
        let size = GetSystemMetrics(SM_CXSMICON);
        let icon = LoadImageW(GetModuleHandleW(std::ptr::null()), id as _, IMAGE_ICON, size, size, LR_SHARED);
        if !icon.is_null() {
            SendMessageW(window, WM_SETICON, ICON_SMALL as usize, icon as isize);
        }
    }
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        // A minimised window has no size at all.
        let (w, h) = (f32::from(size.width).max(400.0), f32::from(size.height).max(400.0));
        self.motion.now = cx.background_executor().now().saturating_duration_since(self.started);
        self.motion.still = cx.reduce_motion() || std::mem::replace(&mut self.size, size) != size;
        self.motion.moving = false;
        if self.drag.is_none() {
            let heard = self.state.store_library() && self.board.changes().next().is_some();
            self.pc.apply();
            if let Some(config) = self.state.config() {
                let macros: Vec<(MacroId, &str)> = config.macros.keys().map(|id| (*id, self.state.sheet(*id).name.as_str())).collect();
                self.board.follow(&macros);
            }
            self.keep_board(heard);
        }
        if std::mem::take(&mut self.refocus) || window.focused(cx).is_none() {
            window.focus(&self.root, cx);
        }

        // The other devices have their pages without a mouse too.
        let device = Device::of(self.page).unwrap_or(Device::Mouse);
        let online = self.state.config().is_some();
        let shown = online || device != Device::Mouse;
        self.desk = self.motion.to("desk", device as usize as f32, 0.65, motion::GLIDE) * w;
        let ground = if shown && self.is_dark() { rgb(DARK_ROOM) } else { self.page_color() };
        let ground = {
            let c = gpui::Rgba::from(ground);
            let mut fade = |name: &str, to: f32| self.motion.to(name, to, 0.5, motion::EASE);
            gpui::Rgba { r: fade("red", c.r), g: fade("green", c.g), b: fade("blue", c.b), a: 1.0 }
        };
        if self.life != Life::Test {
            self.tint_title_bar(ground, window);
        }
        let slide = self.motion.to("disc", if self.disc_open { 0.0 } else { 640.0 }, 0.65, motion::GLIDE);
        if slide >= 640.0 && !self.disc_open {
            self.disc = None;
        }

        let mut root = div()
            .id("clickhub")
            .role(Role::Application)
            .aria_label("ClickHub")
            .track_focus(&self.root)
            .on_action(cx.listener(|v, _: &OpenSettings, window, cx| {
                if v.state.config().is_some() && v.state.recording().is_none() {
                    v.show_page(Page::Settings);
                    window.focus(&v.root, cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|_, _: &NextStop, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &PreviousStop, window, cx| window.focus_prev(cx)))
            .on_key_down(cx.listener(Self::on_key_down))
            // A click beside a field is done with it.
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, window, cx| window.focus(&v.root, cx)))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(ground);

        if shown {
            root = root.children(self.backdrop(w, h, window, cx));
        }
        root = root.child(self.stage(w, h, cx));
        root = root.children(self.deck_drawing(w, h, window)).children(self.passing_pc(w, h, cx));
        root = root.child(self.devices(window, cx));
        if !shown {
            root = root.child(self.offline(w, window, cx));
        } else {
            root = root.child(self.navigation(window, cx));
            if device != Device::Pc {
                root = root.child(self.profiles(w, window, cx));
            }
            root = root.children(match self.page {
                Page::Buttons => self.labels(w, h, window, cx),
                Page::Lights => self.lights_page(w, h, window, cx),
                Page::Speed => self.speed_page(w, h, window, cx),
                Page::Macros => self.macros_page(w, h, window, cx),
                Page::Keys => self.keys_page(w, h, window, cx),
                Page::Glow => self.glow_page(w, h, window, cx),
                Page::Pc => self.pc_page(w, h, window, cx),
                Page::Settings => self.settings_page(w, h, window, cx),
            });
            root = root.child(self.advice(w, h, window, cx));
            if let Some(disc) = self.disc {
                root = root.child(self.disc(disc, slide, h, window, cx));
            }
        }

        // The mouse's own lights are asked for, not guessed.
        let looking = window.is_window_active() && !cx.reduce_motion();
        let following = online && device == Device::Mouse && looking && self.lights_move();
        self.state.watch_lights(following);
        if self.motion.moving || self.playing.is_some() {
            window.request_animation_frame();
        } else if shown && looking && self.lights_move() && !(following && self.state.live_colors().is_some()) {
            // The lights change slowly, so they do not need every frame.
            self.tick = Some(cx.spawn(async |view, cx| {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let _ = view.update(cx, |_, cx| cx.notify());
            }));
        }
        root
    }
}

impl View {
    /// What is behind the mouse.
    fn backdrop(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.page {
            Page::Buttons => {
                let pose = self.pose(w, h).0;
                let x = self.motion.to("halo", pose.x + 150.0 * pose.scale, 0.65, motion::GLIDE);
                vec![round(x, h * 0.57, h * 0.92, rgba(0xffffff, 0.17)).into_any_element()]
            }
            Page::Lights => self.lights_backdrop(w, h, window, cx),
            Page::Speed => self.speed_rings(w, h),
            Page::Keys => self.keys_backdrop(w, h),
            Page::Glow => self.glow_backdrop(w, h),
            Page::Pc => self.pc_backdrop(w, h),
            Page::Macros | Page::Settings => vec![],
        }
    }

    /// The ink disc that everything secondary slides in on.
    fn disc(&mut self, disc: Disc, slide: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let curve = Curve::new(h);
        let back = rgb(if self.page == Page::Lights { DARK_DISC } else { INK });
        let content = match disc {
            Disc::Chooser(_) | Disc::Key(_) => self.chooser(disc, curve, h, window, cx),
            Disc::Profile => self.profile(curve, h, window, cx),
            Disc::DeckProfile => self.deck_profile(curve, h, window, cx),
            Disc::Add => self.adder(curve, h, window, cx),
            Disc::Programs => self.program_picker(curve, h, window, cx),
            Disc::Light => self.light_chooser(curve, h, window, cx),
            Disc::Glow => self.glow_chooser(curve, h, window, cx),
        };
        let shape = round(curve.x, h / 2.0, 2.0 * curve.r, back);
        let close = self.quiet("Close", Type::new(18.0, BOLD), rgb(CREAM), false, window, cx);
        div()
            .id("disc")
            .role(Role::Dialog)
            .aria_label(match disc {
                Disc::Chooser(_) | Disc::Key(_) => "Choose an action",
                Disc::Profile | Disc::DeckProfile => "Profile",
                Disc::Add => "Add to the macro",
                Disc::Programs => "Pick an app",
                Disc::Light | Disc::Glow => "Choose a light",
            })
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-slide))
            .w(px(DISC))
            .child(shape)
            .child(div().absolute().left(px(CURVE_ROOM)).right_0().top_0().bottom_0().occlude())
            .child(
                div().absolute().top(px(40.0)).right(px(40.0)).child(
                    close.py(px(6.0)).on_click(click(cx, |v, window, cx| {
                        v.close_disc();
                        window.focus(&v.root, cx);
                    })),
                ),
            )
            .children(content)
            .into_any_element()
    }
}

/// How long a refused close counts as asked.
const LEAVING: Duration = Duration::from_secs(8);
/// The width of the strip that holds the disc.
const DISC: f32 = 520.0;
/// From here on the strip is all disc, so the page behind it cannot be clicked.
const CURVE_ROOM: f32 = 70.0;

/// The left edge of the disc, which its contents follow.
#[derive(Clone, Copy)]
struct Curve {
    x: f32,
    r: f32,
    middle: f32,
}

impl Curve {
    fn new(h: f32) -> Self {
        Self { x: DISC + h * 0.2, r: h * 0.76, middle: h / 2.0 }
    }

    /// Where something at height `y` starts, `pad` in from the edge.
    fn at(&self, y: f32, pad: f32) -> f32 {
        let dy = y - self.middle;
        (self.x - (self.r * self.r - dy * dy).max(0.0).sqrt() + pad).round()
    }
}

/// Opens the app's window.
pub fn open_window(devices: Devices, store: Store, life: Life, cx: &mut App) -> Task<gpui::Result<WindowHandle<View>>> {
    let bounds = Bounds::centered(None, gpui::size(px(1280.0), px(820.0)), cx);
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
        window_min_size: Some(gpui::size(px(1100.0), px(700.0))),
        titlebar: Some(gpui::TitlebarOptions { title: Some("ClickHub".into()), ..Default::default() }),
        app_id: Some("ClickHub".into()),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| cx.new(|cx| View::new(devices, store, life, window, cx)))
}

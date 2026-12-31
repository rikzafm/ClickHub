//! Everything the window shows and changes, without the window: loading and saving, what counts
//! as a change, and every edit. Nothing here knows about GPUI.

use crate::board;
use crate::capture::KeyEvent;
use crate::keys;
use crate::macros::{MAX_BYTES, Macro, Repeat, Step};
use crate::onboard::{
    BUTTONS, Binding, Config, DPI_MAX, DPI_MIN, DPI_STEP, Effect, FN_G_SHIFT, Light, Loaded,
    MAX_DPI_STEPS, MAX_NAME, MacroId, SLOTS, Slot, Status,
};
use crate::score::{self, BEAT, Edit, Key, Score};
use crate::store::{NamedMacro, Settings, Store, Timing};
use crate::shelf::{self, MAX_PROFILES, Pending, ProfileId, Shelf, Stored};
use crate::switcher::{AppRule, profile_for};
use crate::ui::mouse::PLACES;
use crate::worker::{Command, Event, Opener, Worker};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

/// What the PC remembers about a macro besides its steps.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub timing: Timing,
    typed: Option<Vec<Step>>,
    /// Milliseconds between events while evenly spaced.
    pub beat: u32,
    pub color: Option<[u8; 3]>,
}

impl Sheet {
    fn of(name: String, body: &Macro) -> Self {
        // A macro without a single delay already plays as fast as it goes.
        let instant = Score::from_steps(&body.steps).is_instant();
        Self { name, timing: if instant { Timing::Fast } else { Timing::Typed }, typed: None, beat: BEAT, color: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Notice {
    Good(String),
    Bad(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Shortcut { layer: usize, button: usize },
    /// The same for a key of the keyboard, by its HID usage. See [`State::take_recorded`].
    Key(u8),
    Macro(MacroId),
}

struct Recording {
    target: Target,
    chord: Chord,
    last: Option<Instant>,
    /// Which part of the macro grows, if not simply the last.
    part: Option<usize>,
}

/// Collects one key combination. Done once everything has been let go again.
#[derive(Default)]
struct Chord {
    held: Vec<u8>,
    mods: u8,
    usage: u8,
}

impl Chord {
    fn on_key(&mut self, usage: u8, down: bool) -> Option<Binding> {
        if down {
            self.held.push(usage);
            match keys::modifier_bit(usage) {
                Some(bit) if self.usage == 0 => self.mods |= bit,
                Some(_) => {}
                None => {
                    // Modifiers let go before the main key do not count.
                    self.mods = self.held.iter().filter_map(|k| keys::modifier_bit(*k)).sum();
                    self.usage = usage;
                }
            }
        } else {
            self.held.retain(|k| *k != usage);
        }
        (self.held.is_empty() && (self.mods, self.usage) != (0, 0))
            .then_some(Binding::Key { mods: self.mods, usage: self.usage })
    }
}

/// A profile on its way to the mouse.
struct Swap {
    slot: usize,
    id: ProfileId,
    /// What will be on the mouse.
    config: Box<Config>,
    /// The profile that makes way is to be deleted, not kept.
    drop: bool,
}

/// The one thing that needs doing, shown at the bottom left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Advice {
    pub action: Option<Action>,
    /// False when the action is shown but cannot be taken yet. `text` says why.
    pub ready: bool,
    pub text: String,
    /// The same in fewer words, for where there is little room.
    pub short: String,
    pub undo: bool,
    /// G HUB is in control while the action is something else.
    pub take_over: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Save,
    TakeOver,
    /// The same for the fan lights of the PC.
    TakeOverFans,
}

pub struct State {
    worker: Worker,
    pub store: Store,
    /// `None` until the mouse has been read once.
    config: Option<Config>,
    /// What is on the mouse, as last read or written.
    saved: Option<Config>,
    factory: Option<Slot>,
    /// One for every macro in `config.macros`, which holds the whole library.
    sheets: BTreeMap<MacroId, Sheet>,
    saved_sheets: BTreeMap<MacroId, Sheet>,
    library_changed: bool,
    /// The macro file could not be read, so it must not be overwritten.
    library_locked: bool,
    settings: Settings,
    settings_locked: bool,
    connection: Result<Status, String>,
    /// A reload the user asked for, which may replace unsaved edits.
    replace_edits: bool,
    busy: bool,
    notice: Option<Notice>,
    /// The profile being looked at.
    current: ProfileId,
    /// Which profile is in each slot of the mouse. `config` has their settings.
    on_mouse: [ProfileId; SLOTS],
    /// The profiles that wait on the PC. Like macros they are stored as they are edited.
    shelf: BTreeMap<ProfileId, Slot>,
    used: BTreeMap<ProfileId, u64>,
    shelf_changed: bool,
    /// The profile file could not be read, so it must not be overwritten and nothing can be swapped.
    shelf_locked: bool,
    swap: Option<Swap>,
    /// The app in front that has not been looked at yet, and the last one that was.
    front: Option<String>,
    last_front: Option<String>,
    /// The profile that the mouse was told to use for an app, until it does and that was told.
    followed: Option<ProfileId>,
    /// Open on the profile in use, once, when the mouse is first read.
    pick_slot: bool,
    recording: Option<Recording>,
    recorded: Option<(u8, Binding)>,
    /// What the lights of the mouse look like, as last told.
    colors: Option<[[u8; 3]; 2]>,
    watching_lights: bool,
}

impl State {
    /// `wake` is called from another thread whenever [`Self::handle_events`] has news to collect.
    pub fn new(open: Opener, store: Store, wake: impl Fn() + Send + 'static) -> Self {
        let settings = store.load_settings();
        Self {
            settings_locked: settings.is_err(),
            notice: settings.as_ref().err().map(|e| Notice::Bad(format!("{e:#}. It is left as it is, so changed settings are not kept."))),
            settings: settings.unwrap_or_default(),
            worker: Worker::spawn(open, store.clone(), wake),
            store,
            config: None,
            saved: None,
            factory: None,
            sheets: BTreeMap::new(),
            saved_sheets: BTreeMap::new(),
            library_changed: false,
            library_locked: false,
            connection: Err("Looking for the mouse…".into()),
            replace_edits: false,
            busy: false,
            current: 0,
            on_mouse: Shelf::default().mouse,
            shelf: BTreeMap::new(),
            used: BTreeMap::new(),
            shelf_changed: false,
            shelf_locked: false,
            swap: None,
            front: None,
            last_front: None,
            followed: None,
            pick_slot: true,
            recording: None,
            recorded: None,
            colors: None,
            watching_lights: false,
        }
    }

    // ------------------------------------------------------------ what is there

    pub fn config(&self) -> Option<&Config> {
        self.config.as_ref()
    }

    /// The number of the profile being looked at.
    pub fn current(&self) -> ProfileId {
        self.current
    }

    /// Every profile, in order.
    pub fn profiles(&self) -> Vec<ProfileId> {
        let mut all: Vec<ProfileId> = self.on_mouse.iter().chain(self.shelf.keys()).copied().collect();
        all.sort_unstable();
        all
    }

    /// Where a profile is on the mouse, or `None` while it waits on the PC.
    pub fn slot_of(&self, id: ProfileId) -> Option<usize> {
        self.on_mouse.iter().position(|m| *m == id)
    }

    pub fn is_on_mouse(&self, id: ProfileId) -> bool {
        self.slot_of(id).is_some()
    }

    fn profile(&self, id: ProfileId) -> Option<&Slot> {
        match self.slot_of(id) {
            Some(slot) => self.config.as_ref().map(|c| &c.slots[slot]),
            None => self.shelf.get(&id),
        }
    }

    pub fn name_of(&self, id: ProfileId) -> String {
        self.profile(id).map_or_else(String::new, |s| s.display_name(id))
    }

    /// The profile being looked at. Only call this once there is a config.
    pub fn slot(&self) -> &Slot {
        self.profile(self.current).expect("the current profile exists")
    }

    pub fn factory(&self) -> &Slot {
        self.factory.as_ref().expect("read along with the config")
    }

    fn loaded(&self) -> &Config {
        self.config.as_ref().expect("the mouse has been read")
    }

    pub fn connected(&self) -> bool {
        self.connection.is_ok()
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    /// For pictures of what happens without a mouse.
    #[doc(hidden)]
    pub fn pretend_unplugged(&mut self) {
        self.connection = Err("unplugged".into());
    }

    fn status(&self) -> Option<Status> {
        self.connection.as_ref().ok().copied()
    }

    /// The profile the mouse is running, unless other software is in control.
    pub fn profile_in_use(&self) -> Option<ProfileId> {
        self.status().filter(|s| s.onboard)?.active_slot.map(|s| self.on_mouse[s])
    }

    pub fn g_hub_in_control(&self) -> bool {
        self.status().is_some_and(|s| !s.onboard)
    }

    /// What the sensor is running at right now.
    pub fn live_dpi(&self) -> Option<u16> {
        self.status().map(|s| s.dpi)
    }

    /// Whether the profile being looked at is what the mouse shows right now, lights and all.
    fn shows_real_lights(&self) -> bool {
        let Some(slot) = self.slot_of(self.current).filter(|_| self.profile_in_use() == Some(self.current)) else {
            return false;
        };
        let lights = |c: &Option<Config>| c.as_ref().map(|c| c.slots[slot].lights);
        lights(&self.config) == lights(&self.saved)
    }

    /// What the stripes and the logo of the mouse look like right now, if that is known and the
    /// profile being looked at is the one it shows.
    pub fn live_colors(&self) -> Option<[[u8; 3]; 2]> {
        self.colors.filter(|_| self.shows_real_lights())
    }

    /// Follow the lights of the mouse while somebody is looking at them move.
    pub fn watch_lights(&mut self, on: bool) {
        let on = on && self.shows_real_lights();
        if on != self.watching_lights {
            self.watching_lights = on;
            let _ = self.worker.commands.send(Command::WatchLights(on));
        }
    }

    pub fn is_dirty(&self) -> bool {
        match (&self.config, &self.saved) {
            (Some(a), Some(b)) => !a.same_on_mouse(b),
            _ => false,
        }
    }

    pub fn recording(&self) -> Option<Target> {
        self.recording.as_ref().map(|r| r.target)
    }

    /// The name of an action, as shown on the mouse.
    pub fn action_name(&self, binding: &Binding) -> String {
        match binding {
            Binding::Macro(id) => self.sheets.get(id).map_or("Missing macro".into(), |s| s.name.clone()),
            Binding::Disabled => "Nothing".into(),
            Binding::Key { mods, usage } => preset(*mods, *usage).map_or_else(|| binding.describe(), str::to_owned),
            Binding::Raw(_) => "Unknown action".into(),
            other => other.describe(),
        }
    }

    /// The same action, with what kind of thing it is.
    pub fn action_details(&self, binding: &Binding) -> String {
        let name = self.action_name(binding);
        match binding {
            Binding::Macro(id) => match self.macro_is_empty(*id) {
                true => format!("{name}, which has no keys yet"),
                false => format!("{name}, a macro"),
            },
            Binding::Key { mods, usage } if preset(*mods, *usage).is_some() => {
                format!("{name}, {}", binding.describe())
            }
            Binding::Key { .. } => format!("{name}, Shortcut"),
            Binding::Mouse(_) => format!("{name}, Mouse click"),
            Binding::Function(_) => format!("{name}, Mouse function"),
            Binding::Media(_) => format!("{name}, Media and apps"),
            Binding::Disabled => "does nothing".into(),
            Binding::Raw(raw) => {
                let bytes: Vec<String> = raw.iter().map(|b| format!("{b:02x}")).collect();
                format!("Set by other software ({}). Kept until you pick something.", bytes.join(" "))
            }
        }
    }

    /// What is different from the mouse, one entry per profile or macro.
    pub fn changes(&self) -> Vec<String> {
        let (Some(config), Some(saved)) = (&self.config, &self.saved) else { return vec![] };
        let mut out = Vec::new();
        for (i, (new, old)) in config.slots.iter().zip(&saved.slots).enumerate() {
            let mut bits: Vec<String> = Vec::new();
            let mut note = |changed: bool, what: &str| changed.then(|| bits.push(what.to_lowercase()));
            note(new.name != old.name, "its name");
            note(new.enabled != old.enabled, "cycling");
            for (b, place) in PLACES.iter().enumerate() {
                note((0..2).any(|l| new.buttons[l][b] != old.buttons[l][b]), place.name);
            }
            note(new.lights != old.lights, "lights");
            let speed = |s: &Slot| (s.dpi.clone(), s.default_dpi, s.shift_dpi, s.interval_ms);
            note(speed(new) != speed(old), "speed");
            if bits.is_empty() && new != old {
                bits.push("factory settings".into());
            }
            let list = match bits.len() {
                0 => continue,
                1..=3 => bits.join(", "),
                n => format!("{} and {} more", bits[..2].join(", "), n - 2),
            };
            out.push(format!("{}: {list}", new.display_name(self.on_mouse[i])));
        }
        let old = saved.used_macros();
        for (id, body) in config.used_macros() {
            if old.get(&id).is_some_and(|m| *m != body) {
                out.push(self.sheets[&id].name.clone());
            }
        }
        out
    }

    /// Why the mouse cannot be saved as things are, in full and in short.
    fn obstacle(&self) -> Option<(String, String)> {
        let config = self.config.as_ref()?;
        if let Some(i) = config.slots.iter().position(|s| !s.has_left_click()) {
            let name = config.slots[i].display_name(self.on_mouse[i]);
            return Some((
                format!("{name} has no left click. Put it on a button and you can save."),
                format!("{name} has no left click yet."),
            ));
        }
        let (id, size) = config
            .used_macros()
            .into_iter()
            .map(|(id, m)| (id, m.encode().len()))
            .find(|(_, size)| *size > MAX_BYTES)?;
        let mut name = self.sheets[&id].name.clone();
        if name.chars().count() > 24 {
            name = name.chars().take(23).collect::<String>().trim_end().to_owned() + "…";
        }
        Some((
            format!("{name} is too long for the mouse: {size} of {MAX_BYTES} bytes. Shorten it and you can save."),
            format!("{name} is too long: {size} of {MAX_BYTES} bytes."),
        ))
    }

    /// `g_shift` is whether the G-Shift layer is being looked at.
    pub fn advice(&self, g_shift: bool) -> Advice {
        let mut advice = self.full_advice(g_shift);
        if advice.short.is_empty() {
            advice.short.clone_from(&advice.text);
        }
        advice
    }

    fn full_advice(&self, g_shift: bool) -> Advice {
        let dirty = self.is_dirty();
        let base = Advice { undo: dirty && !self.busy, take_over: self.g_hub_in_control(), ..Default::default() };
        let save = Advice { action: Some(Action::Save), ..base.clone() };
        if self.busy {
            return Advice { text: "One moment…".into(), take_over: false, ..if dirty { save } else { base } };
        }
        if !self.connected() {
            if !dirty {
                return Advice { text: "The mouse is unplugged.".into(), ..base };
            }
            let text = "The mouse is unplugged. Your changes are kept. Plug it back in to save them.".into();
            return Advice { text, short: "Unplugged. Your changes are kept.".into(), ..save };
        }
        if dirty && let Some((text, short)) = self.obstacle() {
            return Advice { text, short, ..save };
        }
        if let Some(Notice::Bad(text)) = &self.notice {
            let main = if dirty { save } else { base };
            return Advice { text: text.clone(), ready: true, ..main };
        }
        if dirty {
            let changes = self.changes();
            let short = match changes.as_slice() {
                [one] => format!("{} has changes.", one.split(':').next().unwrap_or(one)),
                many => format!("Changes in {} places.", many.len()),
            };
            return Advice { text: changes.join(". "), short, ready: true, ..save };
        }
        if self.g_hub_in_control() {
            let g_hub = "G HUB is running the mouse, so none of this is in effect yet.";
            return Advice {
                action: Some(Action::TakeOver),
                ready: true,
                text: match &self.notice {
                    Some(Notice::Good(done)) => format!("{done} {g_hub}"),
                    _ => g_hub.into(),
                },
                short: "G HUB is running the mouse.".into(),
                take_over: false,
                undo: false,
            };
        }
        if !self.is_on_mouse(self.current) && !matches!(self.notice, Some(Notice::Good(_))) {
            return Advice {
                text: "This profile waits on the PC. Every change to it is kept right away.".into(),
                short: "Kept on this PC.".into(),
                ..base
            };
        }
        if g_shift && !self.slot().uses_function(FN_G_SHIFT) {
            return Advice { text: "No button is set to G-Shift yet, so this layer is out of reach.".into(), ..base };
        }
        let text = match &self.notice {
            Some(Notice::Good(text)) => text.clone(),
            _ => "Saved on the mouse.".into(),
        };
        Advice { text, ..base }
    }

    // ------------------------------------------------------------ the mouse

    fn send(&mut self, command: Command) {
        self.busy = true;
        self.notice = None;
        let _ = self.worker.commands.send(command);
    }

    pub fn save(&mut self) {
        let can = self.is_dirty() && !self.busy && self.connected() && self.obstacle().is_none();
        if let (true, Some(config)) = (can, &self.config) {
            self.send(Command::Save(Box::new(config.clone())));
        }
    }

    /// Make the profile being looked at the one in use, taking the mouse from G HUB if needed.
    pub fn use_profile(&mut self) {
        if self.connected() && !self.busy {
            self.go_to(self.current);
        }
    }

    /// Use a profile, putting it on the mouse first if it waits on the PC.
    fn go_to(&mut self, id: ProfileId) {
        let Some(slot) = self.slot_of(id) else { return self.bring(id) };
        self.send(Command::Activate(slot));
    }

    /// Put a profile on the mouse, in place of the one used longest ago.
    fn bring(&mut self, id: ProfileId) {
        let (Some(config), Some(saved)) = (&self.config, &self.saved) else { return };
        let active = self.status().and_then(|s| s.active_slot);
        // Changes that are not saved yet stay where they are.
        let clean = |s: usize| Some(s) != active && config.slots[s] == saved.slots[s];
        match shelf::oldest(&self.on_mouse, &self.used, clean) {
            Some(slot) => self.start_swap(id, slot, false),
            None => self.notice = Some(Notice::Bad("Save your changes first. There is no other profile that can make room.".into())),
        }
    }

    fn start_swap(&mut self, id: ProfileId, slot: usize, drop: bool) {
        let (Some(profile), Some(saved)) = (self.shelf.get(&id), &self.saved) else { return };
        if !profile.has_left_click() {
            let name = self.name_of(id);
            self.notice = Some(Notice::Bad(format!("{name} has no left click. Put it on a button and you can use it.")));
            return;
        }
        if self.shelf_locked {
            self.notice = Some(Notice::Bad("The file with your other profiles could not be read, so none can be put on the mouse.".into()));
            return;
        }
        let mut config = saved.clone();
        config.slots[slot] = profile.clone();
        config.slots[slot].enabled |= !config.slots.iter().any(|s| s.enabled);
        for id in Stored::new(profile, &self.loaded().macros).macros.keys() {
            // Where the mouse has an older version of a macro, that is still to be saved.
            config.macros.entry(*id).or_insert_with(|| self.loaded().macros[id].clone());
        }
        let config = Box::new(config);
        let mut file = self.shelf_file();
        if !drop {
            let out = Stored::new(&saved.slots[slot], &saved.macros);
            file.stored.insert(self.on_mouse[slot], out);
        }
        file.pending = Some(Pending { slot, id });
        // From here on the profile that makes way is safe on the PC.
        if let Err(e) = self.store.save_shelf(&file) {
            self.notice = Some(Notice::Bad(format!("Could not store your profiles: {e:#}")));
            return;
        }
        self.swap = Some(Swap { slot, id, config: config.clone(), drop });
        let activate = (!drop).then_some(slot);
        self.send(Command::Swap { config, activate });
    }

    /// The mouse has the profile now.
    fn finish_swap(&mut self) {
        let Some(Swap { slot, id, config, drop }) = self.swap.take() else { return };
        let (Some(now), Some(profile)) = (&mut self.config, self.shelf.remove(&id)) else { return };
        let out = std::mem::replace(&mut now.slots[slot], profile);
        let old = std::mem::replace(&mut self.on_mouse[slot], id);
        self.saved = Some(*config);
        if drop {
            self.forget(old);
        } else {
            self.shelf.insert(old, out);
            self.used.insert(id, shelf::now());
        }
        self.shelf_changed = true;
        self.store_shelf();
    }

    /// The mouse does not have it, so everything is as before.
    fn cancel_swap(&mut self) {
        if self.swap.take().is_some() {
            self.shelf_changed = true;
            self.store_shelf();
        }
    }

    /// Another app came to the front.
    pub fn follow(&mut self, app: String) {
        self.front = Some(app);
        self.go_with_front();
    }

    fn go_with_front(&mut self) {
        let ready = self.connected() && !self.busy && self.config.is_some() && !self.g_hub_in_control();
        let Some(app) = self.front.take_if(|_| ready) else { return };
        let wanted = profile_for(&self.settings.apps, &app);
        self.last_front = Some(app);
        if let Some(id) = wanted.filter(|id| self.profile(*id).is_some() && self.profile_in_use() != Some(*id)) {
            self.go_to(id);
            self.followed = self.busy.then_some(id);
        }
    }

    /// The profile that the mouse is on now because of the app in front. Told once.
    pub fn take_followed(&mut self) -> Option<ProfileId> {
        let now = self.profile_in_use();
        self.followed.take_if(|id| now == Some(*id))
    }

    pub fn restore(&mut self, backup: PathBuf) {
        if self.connected() && !self.busy {
            self.store_shelf();
            self.send(Command::Restore(backup));
            self.replace_edits = true;
        }
    }

    /// Collect what the worker has done. Returns whether there was anything.
    pub fn handle_events(&mut self) -> bool {
        let mut any = false;
        while let Ok(event) = self.worker.events.try_recv() {
            any = true;
            match event {
                Event::Status(status) => {
                    let before = self.profile_in_use();
                    self.connection = Ok(status);
                    if let Some(config) = &self.config
                        && std::mem::take(&mut self.pick_slot)
                    {
                        // While G HUB is in control no slot is active. It names the one it uses.
                        let named = || config.slots.iter().position(|s| !s.name.is_empty());
                        self.current = self.on_mouse[status.active_slot.or_else(named).unwrap_or(0)];
                    }
                    if let Some(id) = self.profile_in_use().filter(|id| before != Some(*id)) {
                        // The mouse's own buttons switch profiles too.
                        self.used.insert(id, shelf::now());
                        self.shelf_changed |= !self.shelf.is_empty();
                    }
                    self.busy = self.swap.is_some();
                }
                Event::Colors(colors) => self.colors = colors,
                Event::Loaded(loaded, shelf) => {
                    self.busy = false;
                    let arrived = |s: &Swap| shelf.as_ref().as_ref().is_ok_and(|f| f.mouse[s.slot] == s.id);
                    match &self.swap {
                        Some(swap) if arrived(swap) => self.finish_swap(),
                        Some(_) => self.cancel_swap(),
                        None => {}
                    }
                    if self.replace_edits || !self.is_dirty() {
                        self.adopt(*loaded, *shelf);
                    }
                    if std::mem::take(&mut self.replace_edits) {
                        self.notice = Some(Notice::Good("Backup restored.".into()));
                    }
                }
                Event::Saved { config, sectors } => {
                    self.busy = false;
                    self.saved = Some(*config);
                    self.saved_sheets = self.sheets.clone();
                    self.notice = Some(Notice::Good(match sectors {
                        0 => "The mouse already had these settings.".into(),
                        _ => "Saved on the mouse.".into(),
                    }));
                }
                Event::Swapped => {
                    self.busy = false;
                    self.finish_swap();
                    self.notice = None;
                }
                Event::Failed(message) => {
                    self.busy = false;
                    self.followed = None;
                    if self.swap.is_some() && self.connected() {
                        // How far it got is only known after looking.
                        self.send(Command::Reload);
                    }
                    self.replace_edits = false;
                    self.notice = Some(Notice::Bad(message));
                }
                Event::Disconnected(message) => {
                    self.busy = false;
                    self.followed = None;
                    self.replace_edits = false;
                    self.connection = Err(message);
                    self.colors = None;
                    // A mouse that comes back starts with a profile of its own.
                    self.front = self.front.take().or(self.last_front.take());
                }
            }
        }
        self.go_with_front();
        any
    }

    /// Take over what was read from the mouse, matching its macros to the named library.
    fn adopt(&mut self, loaded: Loaded, shelf: anyhow::Result<Shelf>) {
        let mut library: BTreeMap<MacroId, Macro> = match self.config.take() {
            Some(config) => config.macros,
            None => {
                let stored = self.store.load_macros().unwrap_or_else(|e| {
                    self.library_locked = true;
                    self.notice = Some(Notice::Bad(format!("{e:#}. It is left as it is, so new macros are not kept.")));
                    Vec::new()
                });
                let mut bodies = BTreeMap::new();
                for (id, m) in stored.into_iter().enumerate() {
                    let id = id as MacroId;
                    let mut sheet = Sheet::of(m.name, &m.body);
                    if m.timing != Timing::Typed {
                        (sheet.timing, sheet.typed) = (m.timing, m.typed);
                    }
                    (sheet.beat, sheet.color) = (m.beat.unwrap_or(BEAT), m.color);
                    self.sheets.insert(id, sheet);
                    bodies.insert(id, m.body);
                }
                bodies
            }
        };
        let first_run = library.is_empty();
        let sheets = &mut self.sheets;
        let mut changed = false;
        let mut add = |body: &Macro| {
            if let Some((id, _)) = library.iter().find(|(_, m)| *m == body) {
                return *id;
            }
            let id = library.keys().last().map_or(0, |k| k + 1);
            library.insert(id, body.clone());
            sheets.insert(id, Sheet::of(body.describe(), body));
            changed = true;
            id
        };
        let ids: BTreeMap<MacroId, MacroId> =
            loaded.config.macros.iter().map(|(id, m)| (*id, add(m))).collect();
        if first_run {
            loaded.orphans.iter().for_each(|m| {
                add(m);
            });
        }
        match shelf {
            Ok(file) => {
                let before = std::mem::take(&mut self.shelf);
                self.shelf = file.stored.into_iter().map(|(id, s)| (id, s.unpack(&mut add))).collect();
                if self.shelf_changed {
                    // Edited while the mouse was busy, so the file does not have that yet.
                    self.shelf.extend(before.into_iter().filter(|(id, _)| !file.mouse.contains(id)));
                }
                (self.on_mouse, self.used) = (file.mouse, file.used);
                self.shelf_locked = false;
            }
            Err(e) => {
                self.shelf_locked = true;
                self.notice = Some(Notice::Bad(format!("{e:#}. Your other profiles are left as they are.")));
            }
        }
        self.library_changed |= changed;

        let mut slots = loaded.config.slots;
        for binding in slots.iter_mut().flat_map(|s| s.buttons.iter_mut().flatten()) {
            if let Binding::Macro(id) = binding {
                *id = ids[id];
            }
        }
        let config = Config { slots, macros: library };
        self.saved = Some(config.clone());
        self.saved_sheets = self.sheets.clone();
        self.config = Some(config);
        self.factory = Some(loaded.factory);
        if self.profile(self.current).is_none() {
            self.current = self.on_mouse[0];
        }
    }

    /// The profiles as they are kept in their file.
    fn shelf_file(&self) -> Shelf {
        let library = &self.loaded().macros;
        Shelf {
            mouse: self.on_mouse,
            stored: self.shelf.iter().map(|(id, s)| (*id, Stored::new(s, library))).collect(),
            used: self.used.clone(),
            pending: None,
        }
    }

    /// Write the profiles that wait on the PC, if they changed. Not while one is on its way: then
    /// the file has a note about that.
    fn store_shelf(&mut self) {
        if self.shelf_locked || self.swap.is_some() || self.config.is_none() || !std::mem::take(&mut self.shelf_changed) {
            return;
        }
        if let Err(e) = self.store.save_shelf(&self.shelf_file()) {
            self.notice = Some(Notice::Bad(format!("Could not store your profiles: {e:#}")));
        }
    }

    /// Go back to what is on the mouse.
    pub fn undo(&mut self) {
        self.stop_recording();
        let (Some(config), Some(saved)) = (&mut self.config, &self.saved) else { return };
        config.slots = saved.slots.clone();
        for (id, body) in saved.used_macros() {
            if config.macros.get(&id) == Some(body) {
                continue;
            }
            config.macros.insert(id, body.clone());
            let sheet = self.saved_sheets.get(&id).cloned();
            let mut sheet = sheet.unwrap_or_else(|| Sheet::of(body.describe(), body));
            if let Some(now) = self.sheets.get(&id) {
                // Names and colours are not on the mouse, so they are not undone.
                sheet.name.clone_from(&now.name);
                sheet.color = now.color;
            }
            self.sheets.insert(id, sheet);
            self.library_changed = true;
        }
        self.notice = None;
    }

    /// Write the macro library to the PC if it changed. Call this when a drag is over, not during.
    /// Returns whether it did.
    pub fn store_library(&mut self) -> bool {
        // They have copies of their macros with them.
        self.shelf_changed |= self.library_changed && !self.shelf.is_empty();
        self.store_shelf();
        let Some(config) = &self.config else { return false };
        if !std::mem::take(&mut self.library_changed) || self.library_locked {
            return false;
        }
        let library: Vec<NamedMacro> = config
            .macros
            .iter()
            .map(|(id, body)| {
                let Sheet { name, timing, typed, beat, color } = self.sheets[id].clone();
                NamedMacro { name, body: body.clone(), timing, typed, beat: (beat != BEAT).then_some(beat), color }
            })
            .collect();
        if let Err(e) = self.store.save_macros(&library) {
            self.notice = Some(Notice::Bad(format!("Could not store your macros: {e:#}")));
        }
        true
    }

    // ------------------------------------------------------------ editing profiles

    fn edit_slot<R>(&mut self, f: impl FnOnce(&mut Slot) -> R) -> R {
        self.notice = None;
        if let Some(profile) = self.shelf.get_mut(&self.current) {
            self.shelf_changed = true;
            return f(profile);
        }
        let slot = self.slot_of(self.current).expect("the current profile exists");
        f(&mut self.config.as_mut().expect("the mouse has been read").slots[slot])
    }

    pub fn show_profile(&mut self, id: ProfileId) {
        self.stop_recording();
        if self.profile(id).is_some() {
            self.current = id;
        }
    }

    pub fn can_add_profile(&self) -> bool {
        self.profiles().len() < MAX_PROFILES && !self.shelf_locked && self.config.is_some()
    }

    /// Add a profile and look at it. It waits on the PC until it is used.
    fn add_profile(&mut self, mut profile: Slot, name: String) {
        if self.can_add_profile() {
            let id = shelf::free_id(self.profiles().into_iter());
            profile.name = name.chars().take(MAX_NAME).collect();
            profile.enabled = true;
            self.shelf.insert(id, profile);
            self.shelf_changed = true;
            self.notice = None;
            self.show_profile(id);
        }
    }

    pub fn new_profile(&mut self) {
        // It is called by its number until it gets a name.
        self.add_profile(self.factory().clone(), String::new());
    }

    pub fn copy_profile(&mut self) {
        let name = self.name_of(self.current);
        self.add_profile(self.slot().clone(), format!("{name} copy"));
    }

    /// What would take the place of a profile on the mouse, which always has five.
    pub fn next_in_line(&self) -> Option<ProfileId> {
        let able = self.shelf.iter().filter(|(_, s)| s.has_left_click()).map(|(id, _)| *id);
        able.max_by_key(|id| self.used.get(id).copied().unwrap_or(0))
    }

    pub fn can_delete_profile(&self) -> bool {
        let replaceable = || self.connected() && self.next_in_line().is_some();
        !self.shelf_locked && !self.busy && (!self.is_on_mouse(self.current) || replaceable())
    }

    pub fn delete_profile(&mut self) {
        if !self.can_delete_profile() {
            return;
        }
        let id = self.current;
        match self.slot_of(id) {
            Some(slot) => {
                if let Some(next) = self.next_in_line() {
                    self.start_swap(next, slot, true);
                }
            }
            None => {
                self.shelf.remove(&id);
                self.shelf_changed = true;
                self.forget(id);
            }
        }
    }

    /// Clean up after a profile that is gone.
    fn forget(&mut self, id: ProfileId) {
        self.used.remove(&id);
        self.edit_rules(|r| r.profile = r.profile.filter(|p| *p != id));
        if self.current == id {
            self.current = self.profile_in_use().unwrap_or(self.on_mouse[0]);
        }
    }

    pub fn assign(&mut self, layer: usize, button: usize, binding: Binding) {
        self.edit_slot(|s| s.buttons[layer][button] = binding);
    }

    pub fn rename_slot(&mut self, name: &str) {
        let index = self.current;
        let name: String = name.chars().take(MAX_NAME).collect();
        self.edit_slot(|s| {
            if s.display_name(index) != name {
                s.name = name;
            }
        });
    }

    /// At least one profile has to stay in the cycle.
    pub fn can_leave_cycle(&self) -> bool {
        self.loaded().slots.iter().filter(|s| s.enabled).count() > 1
    }

    pub fn toggle_cycling(&mut self) {
        if !self.slot().enabled || self.can_leave_cycle() {
            self.edit_slot(|s| s.enabled = !s.enabled);
        }
    }

    pub fn reset_slot(&mut self) {
        let mut fresh = self.factory().clone();
        fresh.enabled = self.slot().enabled;
        self.edit_slot(|s| *s = fresh);
    }

    /// Change one light, or both alike.
    pub fn edit_light(&mut self, zone: usize, both: bool, f: impl FnOnce(&mut Light)) {
        self.edit_slot(|s| {
            f(&mut s.lights[zone]);
            if both {
                s.lights[1 - zone] = s.lights[zone];
            }
        });
    }

    /// Make the other light like `zone`. An effect this app does not know cannot be copied.
    pub fn match_lights(&mut self, zone: usize) {
        self.edit_slot(|s| {
            let unknown = |l: &Light| matches!(l.effect, Effect::Other(_));
            let from = if unknown(&s.lights[zone]) { 1 - zone } else { zone };
            if !unknown(&s.lights[from]) {
                s.lights[1 - from] = s.lights[from];
            }
        });
    }

    pub fn set_dpi(&mut self, index: usize, dpi: f32) {
        self.edit_slot(|s| {
            if let Some(speed) = s.dpi.get_mut(index) {
                *speed = snap_dpi(dpi);
            }
        });
    }

    /// The speed that adding one would give.
    pub fn next_dpi(&self) -> Option<u16> {
        let dpi = &self.slot().dpi;
        (dpi.len() < MAX_DPI_STEPS).then(|| snap_dpi(dpi.last().map_or(1600.0, |d| f32::from(*d) * 2.0)))
    }

    pub fn add_dpi(&mut self) {
        if let Some(next) = self.next_dpi() {
            self.edit_slot(|s| s.dpi.push(next));
        }
    }

    pub fn remove_dpi(&mut self, index: usize) {
        self.edit_slot(|s| {
            if s.dpi.len() < 2 || index >= s.dpi.len() {
                return;
            }
            s.dpi.remove(index);
            for at in [&mut s.default_dpi, &mut s.shift_dpi] {
                if *at > index || *at == s.dpi.len() {
                    *at -= 1;
                }
            }
        });
    }

    pub fn set_start_speed(&mut self, index: usize) {
        self.edit_slot(|s| s.default_dpi = index);
    }

    pub fn set_shift_speed(&mut self, index: usize) {
        self.edit_slot(|s| s.shift_dpi = index);
    }

    pub fn set_interval(&mut self, ms: u8) {
        self.edit_slot(|s| s.interval_ms = ms);
    }

    // ------------------------------------------------------------ settings

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    fn edit_settings(&mut self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.settings);
        if self.settings_locked {
            return;
        }
        if let Err(e) = self.store.save_settings(&self.settings) {
            self.notice = Some(Notice::Bad(format!("Could not store your settings: {e:#}")));
        }
    }

    pub fn set_tray(&mut self, on: bool) {
        self.edit_settings(|s| s.tray = on);
    }

    /// Note that the user knows about the tray. Returns whether that is new.
    pub fn tell_about_tray(&mut self) -> bool {
        let new = !self.settings.told;
        if new {
            self.edit_settings(|s| s.told = true);
        }
        new
    }

    /// Give an app a profile of the mouse. An app has one at most.
    pub fn set_app(&mut self, exe: &str, name: &str, profile: Option<ProfileId>) {
        self.edit_app(exe, name, |r| r.profile = profile);
    }

    /// The same for the keyboard, whose profiles are not kept here.
    pub fn set_app_keyboard(&mut self, exe: &str, name: &str, profile: Option<board::ProfileId>) {
        self.edit_app(exe, name, |r| r.keyboard = profile);
    }

    fn edit_app(&mut self, exe: &str, name: &str, f: impl FnOnce(&mut AppRule)) {
        let exe = exe.to_lowercase();
        self.edit_settings(|s| {
            if !s.apps.iter().any(|r| r.exe == exe) {
                s.apps.push(AppRule { exe: exe.clone(), name: name.into(), profile: None, keyboard: None });
                s.apps.sort_by_key(|r| r.name.to_lowercase());
            }
            if let Some(rule) = s.apps.iter_mut().find(|r| r.exe == exe) {
                f(rule);
            }
        });
    }

    /// A profile of the keyboard is gone.
    pub fn forget_keyboard_profile(&mut self, id: board::ProfileId) {
        self.edit_rules(|r| r.keyboard = r.keyboard.filter(|p| *p != id));
    }

    /// Change what apps use. One that is left without any profile goes.
    fn edit_rules(&mut self, f: impl Fn(&mut AppRule)) {
        let mut apps = self.settings.apps.clone();
        apps.iter_mut().for_each(f);
        if apps != self.settings.apps {
            apps.retain(|r| r.profile.is_some() || r.keyboard.is_some());
            self.edit_settings(|s| s.apps = apps);
        }
    }

    pub fn remove_app(&mut self, exe: &str) {
        self.edit_settings(|s| s.apps.retain(|r| r.exe != exe));
    }

    // ------------------------------------------------------------ macros

    pub fn sheet(&self, id: MacroId) -> &Sheet {
        &self.sheets[&id]
    }

    pub fn body(&self, id: MacroId) -> &Macro {
        &self.loaded().macros[&id]
    }

    pub fn has_macro(&self, id: MacroId) -> bool {
        self.config.as_ref().is_some_and(|c| c.macros.contains_key(&id))
    }

    pub fn macro_is_empty(&self, id: MacroId) -> bool {
        self.loaded().macros.get(&id).is_none_or(Macro::is_empty)
    }

    pub fn new_macro(&mut self) -> MacroId {
        let config = self.config.as_mut().expect("the mouse has been read");
        let id = config.macros.keys().last().map_or(0, |k| k + 1);
        config.macros.insert(id, Macro::default());
        let mut n = 1;
        while self.sheets.values().any(|s| s.name == format!("Macro {n}")) {
            n += 1;
        }
        self.sheets.insert(id, Sheet { timing: Timing::Typed, ..Sheet::of(format!("Macro {n}"), &Macro::default()) });
        self.library_changed = true;
        id
    }

    pub fn rename_macro(&mut self, id: MacroId, name: &str) {
        if let Some(sheet) = self.sheets.get_mut(&id) {
            sheet.name = name.into();
            self.library_changed = true;
        }
    }

    /// Buttons that used the macro do nothing afterwards.
    pub fn delete_macro(&mut self, id: MacroId) {
        self.stop_recording();
        let Some(config) = &mut self.config else { return };
        config.macros.remove(&id);
        self.shelf_changed |= !self.shelf.is_empty();
        let profiles = config.slots.iter_mut().chain(self.shelf.values_mut());
        for b in profiles.flat_map(|s| s.buttons.iter_mut().flatten()) {
            if *b == Binding::Macro(id) {
                *b = Binding::Disabled;
            }
        }
        self.sheets.remove(&id);
        self.library_changed = true;
        self.notice = None;
    }

    /// Where a macro is used, as (profile, layer, button).
    pub fn uses_of(&self, id: MacroId) -> Vec<(ProfileId, usize, usize)> {
        let mut out = Vec::new();
        for (s, slot) in self.profiles().into_iter().filter_map(|id| Some((id, self.profile(id)?))) {
            for (l, layer) in slot.buttons.iter().enumerate() {
                out.extend(layer.iter().enumerate().filter(|(_, b)| **b == Binding::Macro(id)).map(|(b, _)| (s, l, b)));
            }
        }
        out
    }

    /// Put a macro on another button. The button that had it goes back to its factory action.
    pub fn move_macro(&mut self, id: MacroId, from: Option<(usize, usize)>, to: Option<usize>) {
        let factory = self.factory().clone();
        self.edit_slot(|s| {
            if let Some((layer, button)) = from {
                s.buttons[layer][button] = factory.buttons[layer][button].clone();
            }
            if let Some(button) = to.filter(|b| *b < BUTTONS) {
                s.buttons[0][button] = Binding::Macro(id);
            }
        });
    }

    /// Playing it over and over leaves no place for a second part, so the parts are joined.
    pub fn set_repeat(&mut self, id: MacroId, repeat: Repeat) {
        self.edit_body(id, |m| m.repeat = repeat);
        if self.typed_score(id).is_sequence() {
            self.rekey(id, |s| Some((s.joined(), 0)));
        }
    }

    /// Play one part when the button is pressed and another when it is let go.
    pub fn split_in_two(&mut self, id: MacroId) {
        self.edit_body(id, |m| m.repeat = Repeat::Once);
        self.rekey(id, |s| Some((s.split(), 0)));
    }

    pub fn is_sequence(&self, id: MacroId) -> bool {
        self.typed_score(id).is_sequence()
    }

    pub fn set_color(&mut self, id: MacroId, color: Option<[u8; 3]>) {
        if let Some(sheet) = self.sheets.get_mut(&id) {
            sheet.color = color;
            self.library_changed = true;
        }
    }

    /// The gap that "evenly spaced" leaves.
    pub fn set_beat(&mut self, id: MacroId, ms: u32) {
        let typed = self.typed_score(id);
        if let Some(sheet) = self.sheets.get_mut(&id) {
            sheet.beat = ms.clamp(1, 10_000);
            let timing = sheet.timing;
            self.respace(id, typed, timing);
        }
    }

    /// The pause after the last key.
    pub fn set_rest(&mut self, id: MacroId, ms: u32) {
        self.rekey(id, |s| Some((s.with_rest(ms.min(600_000)), 0)));
    }

    fn edit_body(&mut self, id: MacroId, f: impl FnOnce(&mut Macro)) {
        if let Some(m) = self.config.as_mut().and_then(|c| c.macros.get_mut(&id)) {
            f(m);
            self.library_changed = true;
            self.notice = None;
        }
    }

    /// The timing the macro was typed with, even while it plays differently.
    fn typed_score(&self, id: MacroId) -> Score {
        let body = Score::from_steps(&self.body(id).steps);
        match (&self.sheet(id).typed, self.sheet(id).timing) {
            (Some(steps), _) => Score::from_steps(steps),
            (None, Timing::Fast) => body.evenly(BEAT),
            (None, _) => body,
        }
    }

    /// The timing to draw. "As fast as it goes" is drawn evenly, to have something to see.
    pub fn score(&self, id: MacroId) -> Score {
        match self.sheet(id).timing {
            Timing::Fast => self.typed_score(id).evenly(BEAT),
            _ => Score::from_steps(&self.body(id).steps),
        }
    }

    pub fn set_timing(&mut self, id: MacroId, timing: Timing) {
        let typed = self.typed_score(id);
        self.respace(id, typed, timing);
    }

    fn respace(&mut self, id: MacroId, typed: Score, timing: Timing) {
        let steps = match timing {
            Timing::Typed => typed.steps(),
            Timing::Even => typed.evenly(self.sheet(id).beat).steps(),
            Timing::Fast => typed.instantly().steps(),
        };
        if let Some(sheet) = self.sheets.get_mut(&id) {
            sheet.timing = timing;
            sheet.typed = (timing != Timing::Typed).then(|| typed.steps());
        }
        self.edit_body(id, |m| m.steps = steps);
    }

    /// Change when things happen, starting from what is drawn. From then on that is the timing.
    pub fn retime(&mut self, id: MacroId, edit: Edit) -> Option<usize> {
        let (score, down) = edit?;
        self.respace(id, score, Timing::Typed);
        Some(down)
    }

    /// Change what is pressed. The way the macro is spaced stays as it was chosen.
    pub fn rekey(&mut self, id: MacroId, f: impl FnOnce(&Score) -> Edit) -> Option<usize> {
        let (score, down) = f(&self.typed_score(id))?;
        let timing = self.sheet(id).timing;
        self.respace(id, score, timing);
        Some(down)
    }

    pub fn clear_macro(&mut self, id: MacroId) {
        self.stop_recording();
        self.replace_steps(id, vec![]);
    }

    pub fn replace_steps(&mut self, id: MacroId, steps: Vec<Step>) {
        self.respace(id, Score::from_steps(&steps), Timing::Typed);
    }

    /// Add something at the end of a part. The spacing stays as chosen, unless that would lose a
    /// pause somebody asked for, or `timed` says that the gaps matter.
    pub fn add_steps(&mut self, id: MacroId, steps: &[(Step, u32)], part: Option<usize>, timed: bool) -> Option<usize> {
        let paused = self.typed_score(id).rest() > 0 && self.sheet(id).timing != Timing::Typed;
        if timed || paused {
            let edit = self.score(id).insert(steps, part, None);
            self.retime(id, Some(edit))
        } else {
            self.rekey(id, |s| Some(s.insert(steps, part, None)))
        }
    }

    pub fn add_keys(&mut self, id: MacroId, keys: &[(Key, u32, u32)], part: Option<usize>, timed: bool) -> Option<usize> {
        let steps: Vec<(Step, u32)> =
            keys.iter().flat_map(|(k, down, up)| [(k.step(true), *down), (k.step(false), *up)]).collect();
        self.add_steps(id, &steps, part, timed)
    }

    /// Add the keys that type `text`. Fails with the first character that has no key of its own.
    pub fn add_phrase(&mut self, id: MacroId, text: &str, part: Option<usize>) -> Result<(), char> {
        let keys = score::phrase(text)?;
        if !keys.is_empty() {
            self.add_keys(id, &keys, part, false);
        }
        Ok(())
    }

    /// Add the keys that open an app, a folder or a web address.
    pub fn add_app(&mut self, id: MacroId, text: &str, part: Option<usize>) -> Result<(), char> {
        // Only addresses can care about capitals, and each one costs a Shift.
        let text = if text.contains('/') { text.trim().to_owned() } else { text.trim().to_lowercase() };
        if text.is_empty() {
            return Ok(());
        }
        let before = (self.sheet(id).clone(), self.body(id).clone());
        self.add_keys(id, &score::launch(&text, 10)?, part, true);
        if self.body(id).encode().len() > MAX_BYTES && before.1.encode().len() <= MAX_BYTES {
            // Letting go of each key at once takes fewer steps.
            self.sheets.insert(id, before.0);
            self.edit_body(id, |m| *m = before.1);
            self.add_keys(id, &score::launch(&text, 0)?, part, true);
        }
        Ok(())
    }

    /// Put a copy of another macro's keys at the end.
    pub fn add_macro(&mut self, id: MacroId, other: MacroId, part: Option<usize>) -> Option<usize> {
        let steps = self.score(other).timed_steps()?;
        let timed = self.sheet(other).timing != self.sheet(id).timing;
        self.add_steps(id, &steps, part, timed)
    }

    /// Bytes used on the mouse, once that is worth knowing.
    pub fn size_warning(&self, id: MacroId) -> Option<String> {
        let size = self.body(id).encode().len();
        if size > MAX_BYTES {
            let hint = if self.sheet(id).timing == Timing::Fast { "" } else { ", or play it as fast as it goes" };
            Some(format!("Too long for the mouse: {size} of {MAX_BYTES} bytes. Take some keys out{hint}."))
        } else if size >= MAX_BYTES * 4 / 5 {
            Some(format!("Nearly full: {size} of {MAX_BYTES} bytes."))
        } else {
            None
        }
    }

    // ------------------------------------------------------------ recording

    pub fn start_recording(&mut self, target: Target) {
        self.record_part(target, None);
    }

    pub fn record_part(&mut self, target: Target, part: Option<usize>) {
        self.stop_recording();
        self.notice = None;
        self.recording = Some(Recording { target, chord: Chord::default(), last: None, part });
    }

    pub fn fail_recording(&mut self) {
        self.recording = None;
        self.notice = Some(Notice::Bad("Windows did not allow recording.".into()));
    }

    pub fn stop_recording(&mut self) {
        let Some(Recording { target: Target::Macro(id), last, part, .. }) = self.recording.take() else { return };
        if !self.has_macro(id) {
            return;
        }
        // Release anything still held, so a half-recorded macro cannot leave a key stuck.
        let held = self.typed_score(id).still_down();
        if let Some(last) = last.filter(|_| !held.is_empty()) {
            let after = milliseconds(last, Instant::now());
            self.rekey(id, |s| {
                let mut s = s.clone();
                for (i, key) in held.into_iter().enumerate() {
                    s = s.push(key, false, Some(if i == 0 { after } else { 0 }), part);
                }
                Some((s, 0))
            });
        }
    }

    /// What was recorded for a key of the keyboard, which is not the mouse's to keep.
    pub fn take_recorded(&mut self) -> Option<(u8, Binding)> {
        self.recorded.take()
    }

    /// Feed a captured key to whatever is being recorded.
    pub fn on_key(&mut self, key: KeyEvent) {
        let Some(rec) = &mut self.recording else { return };
        match rec.target {
            Target::Shortcut { layer, button } => {
                if let Key::Key(usage) = key.key
                    && let Some(binding) = rec.chord.on_key(usage, key.down)
                {
                    self.recording = None;
                    self.assign(layer, button, binding);
                }
            }
            Target::Key(changed) => {
                if let Key::Key(usage) = key.key
                    && let Some(binding) = rec.chord.on_key(usage, key.down)
                {
                    self.recording = None;
                    self.recorded = Some((changed, binding));
                }
            }
            Target::Macro(id) => {
                let (after, part) = (rec.last.replace(key.at).map(|last| milliseconds(last, key.at)), rec.part);
                self.rekey(id, |s| Some((s.push(key.key, key.down, after, part), 0)));
            }
        }
    }
}

fn milliseconds(from: Instant, to: Instant) -> u32 {
    to.saturating_duration_since(from).as_millis().clamp(1, 60_000) as u32
}

fn snap_dpi(dpi: f32) -> u16 {
    let step = f32::from(DPI_STEP);
    ((dpi / step).round() * step).clamp(DPI_MIN.into(), DPI_MAX.into()) as u16
}

pub fn preset(mods: u8, usage: u8) -> Option<&'static str> {
    keys::PRESETS.iter().find(|p| (p.0, p.1) == (mods, usage)).map(|p| p.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(keys: &[(u8, bool)]) -> Option<Binding> {
        let mut s = Chord::default();
        keys.iter().filter_map(|(k, d)| s.on_key(*k, *d)).next()
    }

    #[test]
    fn shortcut_waits_for_release() {
        let win_shift_s = [(0xe3, true), (0xe1, true), (0x16, true)];
        assert_eq!(play(&win_shift_s), None);
        let all = [&win_shift_s[..], &[(0x16, false), (0xe1, false), (0xe3, false)]].concat();
        assert_eq!(play(&all), Some(Binding::Key { mods: 0x0a, usage: 0x16 }));
    }

    #[test]
    fn a_modifier_can_be_a_shortcut_on_its_own() {
        assert_eq!(play(&[(0xe3, true), (0xe3, false)]), Some(Binding::Key { mods: 8, usage: 0 }));
    }

    #[test]
    fn speeds_snap_to_what_the_sensor_takes() {
        assert_eq!([12.0, 1224.0, 1226.0, 99_999.0].map(snap_dpi), [100, 1200, 1250, 25600]);
    }
}

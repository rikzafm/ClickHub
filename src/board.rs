//! What the keyboard's pages show and change, without the window: its profiles, each with a light and
//! with keys that do something else. The light is kept in the keyboard, the keys are done by the tray
//! icon.

use crate::keyboard::{Effect, Keyboard, Look, Usb};
use crate::onboard::MacroId;
use crate::remap::{Changes, Does, Turn};
use crate::store::Store;
use crate::switcher::keyboard_for;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

pub type ProfileId = usize;

/// As many as the mouse always has.
const MIN_PROFILES: usize = 5;
const MAX_PROFILES: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Empty for one that is just called by its number.
    pub name: String,
    pub look: Look,
    pub keys: Changes,
}

/// All profiles of the keyboard, and which one it is on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub current: ProfileId,
    pub profiles: BTreeMap<ProfileId, Profile>,
}

impl Default for Book {
    fn default() -> Self {
        Self::of(Profile::default())
    }
}

impl Book {
    pub fn of(first: Profile) -> Self {
        Self { current: 0, profiles: BTreeMap::from([(0, first)]) }.filled()
    }

    /// There are always a few to go to, also when they are still empty.
    fn filled(mut self) -> Self {
        for id in 0..MAX_PROFILES {
            if self.profiles.len() < MIN_PROFILES {
                self.profiles.entry(id).or_default();
            }
        }
        self
    }

    /// Files can be edited by hand.
    pub fn sound(mut self) -> Self {
        self.profiles.retain(|id, _| *id < MAX_PROFILES);
        for profile in self.profiles.values_mut() {
            profile.look = std::mem::take(&mut profile.look).sound();
        }
        match self.profiles.keys().next() {
            None => self = Self::default(),
            Some(first) if !self.profiles.contains_key(&self.current) => self.current = *first,
            _ => {}
        }
        self.filled()
    }

    pub fn now(&self) -> &Profile {
        &self.profiles[&self.current]
    }

    pub fn now_mut(&mut self) -> &mut Profile {
        self.profiles.get_mut(&self.current).expect("the current profile exists")
    }

    pub fn name_of(&self, id: ProfileId) -> String {
        match self.profiles.get(&id).map(|p| p.name.trim()) {
            Some(name) if !name.is_empty() => name.into(),
            _ => format!("Profile {}", id + 1),
        }
    }

    /// Go to a profile, if it is there.
    fn go_to(&mut self, id: ProfileId) {
        if self.profiles.contains_key(&id) {
            self.current = id;
        }
    }

    /// Do what a key asks for.
    pub fn turn(&mut self, turn: Turn) {
        match turn {
            Turn::Effect | Turn::EffectBack => self.now_mut().look.turn_effect(turn == Turn::EffectBack),
            Turn::Color | Turn::ColorBack => self.now_mut().look.turn_color(turn == Turn::ColorBack),
            Turn::Profile => {
                // Those that nothing was ever done with are not worth a stop.
                let used = |id: &ProfileId| *id == self.current || self.profiles[id] != Profile::default();
                let used: Vec<ProfileId> = self.profiles.keys().copied().filter(used).collect();
                let after = used.iter().find(|id| **id > self.current);
                self.current = *after.unwrap_or(&used[0]);
            }
        }
    }
}

/// The lights of a keyboard, or of a pretend one.
pub trait Deck: Send {
    fn is_here(&mut self) -> bool;
    fn look(&mut self) -> Result<Look>;
    fn show(&mut self, look: &Look) -> Result<()>;
}

/// The keyboard on the cable. It is opened anew each time, as it comes and goes.
pub struct Real;

impl Deck for Real {
    fn is_here(&mut self) -> bool {
        Usb::open().is_ok()
    }

    fn look(&mut self) -> Result<Look> {
        Keyboard::new(Box::new(Usb::open()?)).look()
    }

    fn show(&mut self, look: &Look) -> Result<()> {
        Keyboard::new(Box::new(Usb::open()?)).show(look)
    }
}

/// What the tray wants of the keyboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A key was pressed.
    Turn(Turn),
    /// This app came to the front.
    App(String),
}

/// How long an app has to stay in front before the keyboard gets the light of its profile. Each light
/// is written to the keyboard's memory, which does not last forever.
const STAY: Duration = Duration::from_secs(2);

/// A light that the keyboard has to get.
struct Owed {
    look: Look,
    due: Instant,
    /// How it shines already, so that this need not be sent.
    has: Option<Look>,
}

impl Owed {
    fn after(look: Look, wait: Duration) -> Self {
        Self { look, due: Instant::now() + wait, has: None }
    }

    /// An app wants `look`, after `before`. Nothing is owed any more when that is how it still shines.
    fn follow(old: Option<Self>, before: Look, look: Look) -> Option<Self> {
        let has = old.map_or(Some(before), |o| o.has);
        (has.as_ref() != Some(&look)).then(|| Self { has, ..Self::after(look, STAY) })
    }
}

/// Turn the lights and change profiles when keys or apps ask for it, for as long as the tray icon is
/// there. The window finds out from the file. `other_keys` is called when it is on
/// another profile, so that the keys may do other things now.
pub fn turn_lights(mut deck: Box<dyn Deck>, store: &Store, asks: &Receiver<Ask>, other_keys: impl Fn(&Book)) {
    let mut owed: Option<Owed> = None;
    // Without its cable it stays as it is, and gets the light the next time anything happens.
    let mut missed = false;
    loop {
        if let Some(Owed { look, has, .. }) = owed.take_if(|o| o.due <= Instant::now()) {
            // The window may have chosen another one by now.
            let look = store.load_keyboard().ok().flatten().map_or(look, |book| book.now().look.clone());
            if has.as_ref() != Some(&look) {
                missed = deck.show(&look).is_err();
            }
        }
        let first = match &owed {
            Some(o) => asks.recv_timeout(o.due.saturating_duration_since(Instant::now())),
            None => asks.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let first = match first {
            Ok(first) => first,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // A file that cannot be read is left as it is.
        let Ok(book) = store.load_keyboard() else { continue };
        let mut book = book.unwrap_or_default();
        let before = book.clone();
        let mut turned = false;
        // Sending takes a second, so what was asked for in the meantime goes in one.
        for ask in std::iter::once(first).chain(asks.try_iter()) {
            match ask {
                Ask::Turn(turn) => {
                    book.turn(turn);
                    turned = true;
                }
                Ask::App(app) => {
                    let rules = store.load_settings().unwrap_or_default().apps;
                    keyboard_for(&rules, &app).into_iter().for_each(|id| book.go_to(id));
                }
            }
        }
        if book != before && store.save_keyboard(&book).is_err() {
            continue;
        }
        if book.current != before.current {
            other_keys(&book);
        }
        let look = book.now().look.clone();
        if turned {
            owed = Some(Owed::after(look, Duration::ZERO));
        } else if missed {
            owed = Some(Owed::after(look, STAY));
        } else if book.current != before.current {
            owed = Owed::follow(owed, before.now().look.clone(), look);
        }
    }
}

enum Command {
    /// Shine like this, which is in the file since this many changes.
    Show(Look),
    /// An app wants the second light, and so far it was the first.
    Follow(Box<[Look; 2]>),
    /// The file was written, for this many times now.
    Saved(u64),
    /// Whether anyone is looking, and whether they know how it shines.
    Watch { on: bool, known: bool },
    /// ClickHub ends. Answered once nothing waits any more.
    Leave(Sender<()>),
}

enum Event {
    Here(bool),
    Found(Box<Look>),
    /// What is in the file, as of this many changes by the window.
    Book(Box<Book>, u64),
    Shown,
    Failed(String),
}

/// How long a change has to be left alone. Each one is written to the keyboard's memory, which does
/// not last forever.
const SETTLE: Duration = Duration::from_millis(400);
const LOOK: Duration = Duration::from_secs(2);
/// How soon the window sees what a key did.
const READ: Duration = Duration::from_millis(300);
const REST: Duration = Duration::from_secs(1);
const TRIES: u8 = 3;

fn run(mut deck: Box<dyn Deck>, store: &Store, inbox: &Receiver<Command>, tell: impl Fn(Event)) {
    let mut wanted: Option<Owed> = None;
    let mut failures = 0;
    let (mut watching, mut known, mut here) = (false, true, None);
    let (mut looked, mut told, mut edition): (Option<Instant>, Option<Book>, u64) = (None, None, 0);
    loop {
        let wait = match &wanted {
            Some(owed) if here != Some(false) => owed.due.saturating_duration_since(Instant::now()).min(READ),
            None if !watching => REST,
            _ => READ,
        };
        match inbox.recv_timeout(wait) {
            Ok(Command::Show(look)) => {
                (wanted, failures, known) = (Some(Owed::after(look, SETTLE)), 0, true);
                continue;
            }
            Ok(Command::Follow(looks)) => {
                let [before, look] = *looks;
                (wanted, failures) = (Owed::follow(wanted, before, look), 0);
                continue;
            }
            Ok(Command::Saved(times)) => {
                (edition, told) = (times, None);
                continue;
            }
            Ok(Command::Watch { on, known: knows }) => (watching, known, looked) = (on, knows, None),
            Ok(Command::Leave(done)) => {
                if let Some(owed) = wanted {
                    let _ = deck.show(&owed.look);
                }
                let _ = done.send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Ok(Some(book)) = store.load_keyboard()
            && told.as_ref() != Some(&book)
        {
            told = Some(book.clone());
            tell(Event::Book(Box::new(book), edition));
        }
        if (watching || wanted.is_some()) && looked.is_none_or(|at| at.elapsed() >= LOOK) {
            let now = deck.is_here();
            looked = Some(Instant::now());
            if here.replace(now) != Some(now) {
                tell(Event::Here(now));
            }
        }
        if here != Some(true) {
            continue;
        }
        if watching && !known {
            // One try is enough: what it shines like only matters until something is chosen.
            known = true;
            if let Ok(look) = deck.look() {
                tell(Event::Found(Box::new(look)));
            }
        }
        if let Some(owed) = wanted.take_if(|o| o.due <= Instant::now()) {
            match deck.show(&owed.look) {
                Ok(()) => tell(Event::Shown),
                Err(e) => {
                    // It may have been unplugged.
                    looked = None;
                    failures += 1;
                    if failures < TRIES {
                        wanted = Some(Owed::after(owed.look, REST));
                    } else {
                        tell(Event::Failed(format!("{e:#}")));
                    }
                }
            }
        }
    }
}

pub struct Board {
    book: Book,
    /// Whether this is how the keyboard shines, or only how it might.
    known: bool,
    /// The light has to be sent, the file has to be written, and the tray has to hear of other keys.
    lit: bool,
    changed: bool,
    keys_changed: bool,
    /// How it shone before an app changed the profile.
    shone: Option<Look>,
    /// The file could not be read, so it must not be overwritten.
    locked: bool,
    /// How often the file was written.
    saved: u64,
    /// The color that keys are painted with.
    pub paint: [u8; 3],
    /// Which macros the changed keys mean, so that they survive a new name.
    links: BTreeMap<(ProfileId, u8), MacroId>,
    here: Option<bool>,
    notice: Option<String>,
    watching: bool,
    store: Store,
    commands: Sender<Command>,
    events: Receiver<Event>,
}

impl Board {
    /// `wake` is called from another thread whenever [`Self::handle_events`] has news to collect.
    pub fn new(deck: Box<dyn Deck>, store: Store, wake: impl Fn() + Send + 'static) -> Self {
        let (book, notice) = match store.load_keyboard() {
            Ok(book) => (book, None),
            Err(e) => (None, Some(format!("{e:#}. It is left as it is, so changes are not kept."))),
        };
        let (commands, inbox) = channel();
        let (outbox, events) = channel();
        let file = store.clone();
        std::thread::spawn(move || {
            run(deck, &file, &inbox, |e| {
                let _ = outbox.send(e);
                wake();
            });
        });
        Self {
            known: book.is_some(),
            book: book.unwrap_or_default(),
            lit: false,
            changed: false,
            keys_changed: false,
            shone: None,
            locked: notice.is_some(),
            saved: 0,
            paint: [0xff, 0x2a, 0x1f],
            links: BTreeMap::new(),
            here: None,
            notice,
            watching: false,
            store,
            commands,
            events,
        }
    }

    pub fn look(&self) -> &Look {
        &self.book.now().look
    }

    /// `None` until someone looked.
    pub fn is_here(&self) -> Option<bool> {
        self.here
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn edit(&mut self, f: impl FnOnce(&mut Look)) {
        let look = &mut self.book.now_mut().look;
        let before = look.clone();
        f(look);
        *look = std::mem::take(look).sound();
        // What is not known may well be something else, also when it looks the same here.
        if *look != before || !self.known {
            (self.changed, self.lit) = (true, true);
        }
        self.known = true;
    }

    /// The keyboard's own light key may have changed it, which nobody tells. So choosing something
    /// always sends it, also when it is what was there.
    fn insist(&mut self) {
        (self.lit, self.known) = (true, true);
    }

    pub fn set_effect(&mut self, effect: Effect) {
        self.edit(|l| {
            l.effect = effect;
            if effect == Effect::PerKey && l.keys.iter().all(|k| k.1 == [0; 3]) {
                // All dark would look broken.
                l.keys = crate::keyboard::lights().map(|k| (k.1, l.color)).collect();
            }
        });
        self.insist();
    }

    /// The color that is being chosen: of all keys, or to paint them with.
    pub fn color(&self) -> [u8; 3] {
        if self.look().effect == Effect::PerKey { self.paint } else { self.look().color }
    }

    pub fn set_color(&mut self, color: [u8; 3]) {
        if self.look().effect == Effect::PerKey {
            self.paint = color;
        } else {
            self.edit(|l| {
                (l.color, l.colorful) = (color, false);
                if !l.effect.is_colored() {
                    l.effect = Effect::Solid;
                }
            });
            self.insist();
        }
    }

    pub fn set_all_colors(&mut self) {
        self.edit(|l| {
            l.colorful = true;
            // A light that stays has just one color at a time.
            if !l.effect.moves() {
                l.effect = Effect::Cycle;
            }
        });
        self.insist();
    }

    // ------------------------------------------------------------ profiles

    pub fn current(&self) -> ProfileId {
        self.book.current
    }

    pub fn profiles(&self) -> Vec<ProfileId> {
        self.book.profiles.keys().copied().collect()
    }

    pub fn name_of(&self, id: ProfileId) -> String {
        self.book.name_of(id)
    }

    /// The keyboard is on this profile from now on.
    pub fn show_profile(&mut self, id: ProfileId) {
        if self.book.profiles.contains_key(&id) {
            self.book.current = id;
            self.all_changed();
        }
    }

    /// An app came to the front that has this profile. The light may take a moment, as the app may be
    /// gone again soon.
    pub fn follow_app(&mut self, id: ProfileId) {
        if id == self.book.current || !self.book.profiles.contains_key(&id) {
            return;
        }
        if self.known {
            self.shone.get_or_insert(self.book.now().look.clone());
        } else {
            self.insist();
        }
        self.book.go_to(id);
        (self.changed, self.keys_changed) = (true, true);
    }

    fn all_changed(&mut self) {
        (self.changed, self.lit, self.keys_changed, self.known) = (true, true, true, true);
    }

    pub fn can_add_profile(&self) -> bool {
        self.book.profiles.len() < MAX_PROFILES
    }

    fn add_profile(&mut self, profile: Profile) {
        if let Some(id) = (0..MAX_PROFILES).find(|id| !self.book.profiles.contains_key(id)) {
            self.book.profiles.insert(id, profile);
            self.show_profile(id);
        }
    }

    pub fn new_profile(&mut self) {
        self.add_profile(Profile::default());
    }

    pub fn copy_profile(&mut self) {
        let (from, name) = (self.current(), format!("{} copy", self.name_of(self.current())));
        self.add_profile(Profile { name, ..self.book.now().clone() });
        let links: Vec<_> = self.links.iter().filter(|(k, _)| k.0 == from).map(|(k, id)| ((self.book.current, k.1), *id)).collect();
        self.links.extend(links);
    }

    pub fn rename_profile(&mut self, name: &str) {
        self.book.now_mut().name = name.into();
        self.changed = true;
    }

    /// Lights and keys go back to how a new profile has them.
    pub fn reset_profile(&mut self) {
        *self.book.now_mut() = Profile::default();
        self.forget_links();
        self.all_changed();
    }

    pub fn can_delete_profile(&self) -> bool {
        self.book.profiles.len() > MIN_PROFILES
    }

    pub fn delete_profile(&mut self) {
        if !self.can_delete_profile() {
            return;
        }
        self.forget_links();
        let gone = self.book.current;
        self.book.profiles.remove(&gone);
        // The one before it, or else the first.
        let next = self.book.profiles.range(..gone).next_back().or_else(|| self.book.profiles.iter().next());
        self.book.current = *next.expect("there is another").0;
        self.all_changed();
    }

    fn forget_links(&mut self) {
        let current = self.book.current;
        self.links.retain(|k, _| k.0 != current);
    }

    // ------------------------------------------------------------ keys

    /// What a key does, if that was changed.
    pub fn does(&self, key: u8) -> Option<&Does> {
        self.book.now().keys.get(&key)
    }

    pub fn changes(&self) -> impl Iterator<Item = (u8, &Does)> {
        self.book.now().keys.iter().map(|(k, d)| (*k, d))
    }

    /// The macro a key plays, once [`Self::follow`] has found it.
    pub fn macro_of(&self, key: u8) -> Option<MacroId> {
        self.links.get(&(self.book.current, key)).copied()
    }

    /// Give a key something to do, or nothing but its own thing. A macro comes with its number.
    pub fn change(&mut self, key: u8, does: Option<Does>, link: Option<MacroId>) {
        self.change_in(self.book.current, key, does, link);
    }

    fn change_in(&mut self, id: ProfileId, key: u8, does: Option<Does>, link: Option<MacroId>) {
        // Being itself is no change.
        let does = does.filter(|d| *d != Does::Key { mods: 0, usage: key });
        self.links.remove(&(id, key));
        if let Some(link) = link.filter(|_| matches!(does, Some(Does::Macro(_)))) {
            self.links.insert((id, key), link);
        }
        let Some(profile) = self.book.profiles.get_mut(&id) else { return };
        let before = match &does {
            Some(does) => profile.keys.insert(key, does.clone()),
            None => profile.keys.remove(&key),
        };
        if before != does {
            (self.changed, self.keys_changed) = (true, true);
        }
    }

    /// Keep up with macros that get another name or are deleted, in all profiles.
    pub fn follow(&mut self, macros: &[(MacroId, &str)]) {
        let named = |id: MacroId| macros.iter().find(|m| m.0 == id).map(|m| m.1);
        let mut gone = vec![];
        for (id, profile) in &mut self.book.profiles {
            for (key, does) in &mut profile.keys {
                let Does::Macro(name) = does else { continue };
                match self.links.get(&(*id, *key)) {
                    Some(link) => match named(*link) {
                        Some(now) if now == name => {}
                        Some(now) => {
                            *name = now.to_owned();
                            (self.changed, self.keys_changed) = (true, true);
                        }
                        None => gone.push((*id, *key)),
                    },
                    None => match macros.iter().find(|m| m.1 == name) {
                        Some((link, _)) => {
                            self.links.insert((*id, *key), *link);
                        }
                        None => gone.push((*id, *key)),
                    },
                }
            }
        }
        for (id, key) in gone {
            self.change_in(id, key, None, None);
        }
    }

    /// Keep what was changed, and have the keyboard show it. Not while something is being dragged.
    /// Returns whether the tray has to hear about changed keys.
    pub fn apply(&mut self) -> bool {
        if std::mem::take(&mut self.changed) && !self.locked {
            self.saved += 1;
            self.notice = self.store.save_keyboard(&self.book).err().map(|e| format!("{e:#}"));
            let _ = self.commands.send(Command::Saved(self.saved));
        }
        let shone = self.shone.take();
        if std::mem::take(&mut self.lit) {
            let _ = self.commands.send(Command::Show(self.look().clone()));
        } else if let Some(before) = shone {
            let _ = self.commands.send(Command::Follow(Box::new([before, self.look().clone()])));
        }
        std::mem::take(&mut self.keys_changed) && !self.locked && self.notice.is_none()
    }

    /// Whether anyone is looking at the keyboard.
    pub fn watch(&mut self, on: bool) {
        if on != self.watching {
            self.watching = on;
            let _ = self.commands.send(Command::Watch { on, known: self.known });
        }
    }

    /// ClickHub ends, so what was just chosen has to go now.
    pub fn leave(&self) {
        let (tell, done) = channel();
        if self.commands.send(Command::Leave(tell)).is_ok() {
            let _ = done.recv_timeout(Duration::from_secs(4));
        }
    }

    pub fn handle_events(&mut self) -> bool {
        let mut any = false;
        while let Ok(event) = self.events.try_recv() {
            any = true;
            match event {
                Event::Here(here) => self.here = Some(here),
                Event::Found(look) if !self.known => {
                    self.book.now_mut().look = *look;
                    self.known = true;
                }
                Event::Found(_) => {}
                // A key changed it. What was read before the last change here is old news.
                Event::Book(book, edition) if edition == self.saved && !self.changed && !self.locked => {
                    if *book != self.book {
                        self.links.retain(|k, _| book.profiles.get(&k.0).map(|p| &p.keys) == self.book.profiles.get(&k.0).map(|p| &p.keys));
                        (self.book, self.known) = (*book, true);
                    }
                }
                Event::Book(..) => {}
                Event::Shown => {
                    if !self.locked {
                        self.notice = None;
                    }
                }
                Event::Failed(text) => self.notice = Some(text),
            }
        }
        any
    }
}

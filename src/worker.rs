//! Talks to the mouse on its own thread so the window never waits on USB.

use crate::hidpp::Transport;
use crate::onboard::{self, Config, Dump, Loaded, Mouse, SLOTS, Sector, Status};
use crate::shelf::Shelf;
use crate::store::Store;
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// Short enough that a press of a DPI button shows up at once.
const POLL: Duration = Duration::from_millis(250);
/// Between two looks at the lights, while they are watched.
const GLANCE: Duration = Duration::from_millis(33);
/// How often to look for a mouse that is not there.
const RETRY: Duration = Duration::from_millis(1500);

pub enum Command {
    Reload,
    /// Whether to tell what the lights look like all the time.
    WatchLights(bool),
    Save(Box<Config>),
    /// Hand control to the on-board slot, taking it from G HUB if needed.
    Activate(usize),
    Restore(PathBuf),
    /// Write a changed set of profiles without a listed backup, and use one of them if asked.
    Swap { config: Box<Config>, activate: Option<usize> },
}

pub enum Event {
    /// What is on the mouse, and which profiles that is. The latter fails if its file is damaged.
    Loaded(Box<Loaded>, Box<Result<Shelf>>),
    Swapped,
    Status(Status),
    /// What the stripes and the logo look like now, or that the mouse does not tell.
    Colors(Option<[[u8; 3]; 2]>),
    Saved { config: Box<Config>, sectors: usize },
    Failed(String),
    Disconnected(String),
}

pub type Opener = Box<dyn FnMut() -> Result<Box<dyn Transport + Send>> + Send>;

pub struct Worker {
    pub commands: Sender<Command>,
    pub events: Receiver<Event>,
}

struct Session {
    mouse: Mouse,
    rom: Sector,
}

impl Worker {
    pub fn spawn(mut open: Opener, store: Store, wake: impl Fn() + Send + 'static) -> Self {
        let (commands, inbox) = channel();
        let (outbox, events) = channel();
        std::thread::spawn(move || {
            let mut session: Option<Session> = None;
            let mut reported: Option<Status> = None;
            let mut watching = false;
            let mut seen = None;
            let mut status_due = Instant::now();
            let send = |e: Event| {
                let ok = outbox.send(e).is_ok();
                wake();
                ok
            };
            loop {
                if session.is_none() {
                    let opened = open().and_then(|t| {
                        let mut mouse = Mouse::new(t)?;
                        let rom = mouse.factory_profile()?;
                        let mut s = Session { mouse, rom };
                        let loaded = s.load(&store)?;
                        Ok((s, loaded))
                    });
                    match opened {
                        Ok((s, loaded)) => {
                            session = Some(s);
                            send(loaded);
                        }
                        Err(e) => {
                            if !send(Event::Disconnected(format!("{e:#}"))) {
                                return;
                            }
                        }
                    }
                }
                if let Some(s) = session.as_mut().filter(|_| watching) {
                    let colors = s.mouse.colors();
                    if seen != Some(colors) {
                        seen = Some(colors);
                        send(Event::Colors(colors));
                    }
                }
                if let Some(s) = session.as_mut().filter(|_| Instant::now() >= status_due) {
                    status_due = Instant::now() + POLL;
                    match s.mouse.status() {
                        // Only news is worth waking the window for.
                        Ok(status) if reported == Some(status) => {}
                        Ok(status) => {
                            reported = Some(status);
                            if !send(Event::Status(status)) {
                                return;
                            }
                        }
                        Err(e) => {
                            session = None;
                            reported = None;
                            send(Event::Disconnected(format!("{e:#}")));
                        }
                    }
                }
                let command = match inbox.recv_timeout(match &session {
                    Some(_) if watching => GLANCE,
                    Some(_) => status_due.saturating_duration_since(Instant::now()),
                    None => RETRY,
                }) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                // Whatever it is, see right after it how the mouse is.
                status_due = Instant::now();
                if let Command::WatchLights(on) = command {
                    (watching, seen) = (on, None);
                    continue;
                }
                let Some(s) = &mut session else {
                    send(Event::Failed("The mouse is not connected.".into()));
                    continue;
                };
                let result = match command {
                    Command::WatchLights(_) => continue,
                    Command::Reload => s.load(&store),
                    Command::Save(config) => s
                        .save(&config, &store)
                        .map(|sectors| Event::Saved { config, sectors }),
                    Command::Activate(slot) => s.activate(slot).map(Event::Status),
                    Command::Restore(path) => s.restore(&path, &store),
                    Command::Swap { config, activate } => s.swap(&config, activate, &store).map(|_| Event::Swapped),
                };
                send(result.unwrap_or_else(|e| Event::Failed(format!("{e:#}"))));
            }
        });
        Self { commands, events }
    }
}

impl Session {
    fn load(&mut self, store: &Store) -> Result<Event> {
        // The tray may be swapping profiles right now.
        let _held = self.mouse.hold()?;
        let loaded = onboard::decode(&self.mouse.dump()?, &self.rom);
        let shelf = store.load_shelf().and_then(|mut shelf| {
            if shelf.settle(&loaded.config) {
                store.save_shelf(&shelf)?;
            }
            Ok(shelf)
        });
        Ok(Event::Loaded(Box::new(loaded), Box::new(shelf)))
    }

    fn swap(&mut self, config: &Config, activate: Option<usize>, store: &Store) -> Result<()> {
        let _held = self.mouse.hold()?;
        swap(&mut self.mouse, config, activate, store)
    }

    fn write(&mut self, before: &Dump, after: &Dump, store: &Store) -> Result<usize> {
        if before == after {
            return Ok(0);
        }
        store.write_backup(before).context("could not back up the mouse first")?;
        let written = self
            .mouse
            .write_changes(before, after)
            .context("Saving stopped part-way. Your previous settings are the newest backup")?;
        // The mouse keeps running its old copy of a slot until the slot is selected again.
        let status = self.mouse.status()?;
        if let (true, Some(slot)) = (status.onboard, status.active_slot) {
            self.mouse.activate(slot)?;
        }
        Ok(written)
    }

    fn activate(&mut self, slot: usize) -> Result<Status> {
        let _held = self.mouse.hold()?;
        self.mouse.activate(slot)?;
        self.mouse.status()
    }

    fn save(&mut self, config: &Config, store: &Store) -> Result<usize> {
        let _held = self.mouse.hold()?;
        let before = self.mouse.dump()?;
        let after = onboard::encode(config, &before)?;
        self.write(&before, &after, store)
    }

    fn restore(&mut self, path: &std::path::Path, store: &Store) -> Result<Event> {
        let (after, ids) = store.read_backup(path)?;
        ensure!(
            onboard::decode(&after, &self.rom).config.slots[..SLOTS]
                .iter()
                .all(|s| s.has_left_click()),
            "That backup has a slot without a left click, so it was not restored."
        );
        let _held = self.mouse.hold()?;
        let before = self.mouse.dump()?;
        self.write(&before, &after, store)?;
        if let Ok(mut shelf) = store.load_shelf() {
            shelf.after_restore(&onboard::decode(&before, &self.rom).config, ids);
            store.save_shelf(&shelf)?;
        }
        self.load(store)
    }
}

/// Write `config` and make one of its slots active. The caller holds the mouse.
pub fn swap(mouse: &mut Mouse, config: &Config, activate: Option<usize>, store: &Store) -> Result<()> {
    let before = mouse.dump()?;
    let after = onboard::encode(config, &before)?;
    if before != after {
        store.write_swap_backup(&before).context("could not back up the mouse first")?;
        mouse.write_changes(&before, &after)?;
    }
    let status = mouse.status()?;
    // Selecting a slot, even the same one, makes the mouse read it again.
    if let Some(slot) = activate.or(status.active_slot.filter(|_| status.onboard)) {
        mouse.activate(slot)?;
    }
    Ok(())
}

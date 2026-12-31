//! Makes the PC show the lights that were chosen, on a thread of its own, and reads its
//! temperatures. The light controllers do not take being hurried, so this waits until a change has
//! settled, never sends what is already there, and rests after a failure.

use super::{Effect, Hardware, Lamp, Lights, Part, Processor, Readings};
use crate::desktop::Held;
use crate::store::Store;
use anyhow::Result;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

pub enum Command {
    /// These are the lights now.
    Show(Lights),
    /// These are the lights, and they are on already.
    Adopt(Lights),
    /// Whether anyone is looking at the temperatures.
    Watch(bool),
    SetUp,
    TakeOver,
    /// ClickHub ends. Answers once the lights can do without it.
    Leave(Sender<()>),
}

pub enum Event {
    Read(Readings),
    /// The lights are what was asked for.
    Shown,
    Failed(String),
    /// The thing that was asked for is done.
    Done,
}

/// How long a change has to be left alone before it is sent.
const SETTLE: Duration = Duration::from_millis(250);
const READ: Duration = Duration::from_secs(2);
/// How often to see whether another program took the fans.
const LOOK: Duration = Duration::from_secs(5);
const REST: Duration = Duration::from_secs(10);
const TRIES: u8 = 3;

/// The two light controllers, which fail on their own.
const CONTROLLERS: [&[Part]; 2] = [&[Part::Fans], &[Part::Logo, Part::CardFans]];

fn controller(part: Part) -> usize {
    usize::from(part != Part::Fans)
}

pub struct Keeper {
    pub hardware: Box<dyn Hardware>,
    wanted: Option<Lights>,
    shown: [Option<Lamp>; 3],
    failures: [u8; 2],
    rest: [Option<Instant>; 2],
    pub rival: bool,
}

impl Keeper {
    pub fn new(hardware: Box<dyn Hardware>) -> Self {
        Self { hardware, wanted: None, shown: [None; 3], failures: [0; 2], rest: [None; 2], rival: false }
    }

    pub fn want(&mut self, lights: Lights) {
        if self.wanted.replace(lights) != Some(lights) {
            self.failures = [0; 2];
        }
    }

    /// The hardware may have forgotten everything, as after sleep.
    pub fn start_over(&mut self) {
        self.shown = [None; 3];
        self.failures = [0; 2];
    }

    /// These are on already. Only a rainbow on the fans has to be taken over from who sends it.
    pub fn adopt(&mut self, lights: Lights) {
        self.want(lights);
        self.shown = Part::ALL.map(|p| Some(*lights.of(p)));
        if lights.fans.effect == Effect::Rainbow {
            self.shown[0] = None;
        }
        self.rival = self.hardware.rival();
        if self.rival {
            self.shown[0] = None;
        }
    }

    /// See who has the fans, and hand them over if another program came for them.
    pub fn look(&mut self) {
        let rival = self.hardware.rival();
        if rival && !self.rival && self.shown[0].take().is_some() {
            let _ = self.hardware.release_fans();
        }
        self.rival = rival;
    }

    /// Whether a light still has to be set, and may be tried now or later.
    fn waits(&self, part: Part) -> bool {
        let here = self.wanted.is_some_and(|w| self.shown[part as usize] != Some(*w.of(part)));
        here && self.failures[controller(part)] < TRIES && !(part == Part::Fans && self.rival)
    }

    pub fn is_waiting(&self) -> bool {
        Part::ALL.into_iter().any(|p| self.waits(p))
    }

    /// Set what is not set yet. Returns whether anything was, or the first thing that went wrong.
    pub fn light(&mut self, now: Instant) -> Result<bool> {
        let Some(wanted) = self.wanted.filter(|_| self.is_waiting()) else { return Ok(false) };
        // The window and the tray must not talk at the same time.
        let _held = Held::wait("ClickHubLights", 5000);
        let (mut any, mut wrong) = (false, None);
        for (c, parts) in CONTROLLERS.into_iter().enumerate() {
            let lights: Vec<(Part, Lamp)> =
                parts.iter().filter(|p| self.waits(**p)).map(|p| (*p, *wanted.of(*p))).collect();
            if lights.is_empty() || self.rest[c].is_some_and(|until| now < until) {
                continue;
            }
            match self.hardware.show(&lights) {
                Ok(()) => {
                    for (part, lamp) in lights {
                        self.shown[part as usize] = Some(lamp);
                    }
                    (self.failures[c], self.rest[c]) = (0, None);
                    any = true;
                }
                Err(e) => {
                    for (part, _) in lights {
                        self.shown[part as usize] = None;
                    }
                    self.failures[c] += 1;
                    self.rest[c] = Some(now + REST);
                    wrong = wrong.or(Some(e));
                }
            }
        }
        wrong.map_or(Ok(any), Err)
    }
}

pub(super) fn spawn(hardware: Box<dyn Hardware>, wake: impl Fn() + Send + 'static) -> (Sender<Command>, Receiver<Event>) {
    let (commands, inbox) = channel();
    let (outbox, events) = channel();
    std::thread::spawn(move || {
        let tell = |e: Event| {
            let _ = outbox.send(e);
            wake();
        };
        run(Keeper::new(hardware), &inbox, tell);
    });
    (commands, events)
}

fn run(mut keeper: Keeper, inbox: &Receiver<Command>, tell: impl Fn(Event)) {
    let mut watching = false;
    let mut told = Readings::default();
    let mut settled = Instant::now();
    loop {
        let now = Instant::now();
        let wait = match () {
            _ if keeper.is_waiting() && now < settled => settled - now,
            _ if watching => READ,
            _ if keeper.wanted.is_some() => LOOK,
            _ => Duration::from_secs(3600),
        };
        match inbox.recv_timeout(wait) {
            Ok(Command::Show(lights)) => {
                keeper.want(lights);
                settled = Instant::now() + SETTLE;
                continue;
            }
            Ok(Command::Adopt(lights)) => keeper.adopt(lights),
            Ok(Command::Watch(on)) => watching = on,
            Ok(Command::SetUp) => tell(match keeper.hardware.set_up() {
                Ok(()) => Event::Done,
                Err(e) => Event::Failed(format!("{e:#}")),
            }),
            Ok(Command::TakeOver) => tell(match keeper.hardware.close_rival() {
                Ok(()) => Event::Done,
                Err(e) => Event::Failed(format!("{e:#}")),
            }),
            Ok(Command::Leave(done)) => {
                if keeper.is_waiting() {
                    let _ = keeper.light(Instant::now());
                }
                keeper.hardware.leave();
                let _ = done.send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        keeper.look();
        if Instant::now() >= settled {
            match keeper.light(Instant::now()) {
                Ok(true) => tell(Event::Shown),
                Ok(false) => {}
                Err(e) => tell(Event::Failed(format!("{e:#}"))),
            }
        }
        let mut readings = Readings { rival: keeper.rival, ..told };
        if watching {
            readings.card = keeper.hardware.card_degrees();
            readings.processor = match keeper.hardware.processor() {
                // One missed answer is not worth a gap on the screen.
                Processor::Unknown if matches!(told.processor, Processor::Degrees(_)) => told.processor,
                other => other,
            };
        }
        // Only news is worth waking the window for.
        if readings != told {
            told = readings;
            tell(Event::Read(readings));
        }
    }
}

/// What the tray icon tells its lights.
pub enum News {
    /// Another program came to the front, which may want the lights.
    Look,
    /// The PC was asleep, and may have forgotten them.
    Woke,
    /// ClickHub ends. Answered once the lights can do without it.
    Quit(Sender<()>),
}

/// Keep the lights on while only the tray icon is there.
pub fn stay(hardware: Box<dyn Hardware>, store: &Store, news: &Receiver<News>, window_is_open: impl Fn() -> bool) {
    /// Other programs may still be starting this long after signing in.
    const BUSY: Duration = Duration::from_secs(120);
    /// How soon the tray notices that the window is gone, or there.
    const SOON: Duration = Duration::from_millis(500);
    let mut keeper = Keeper::new(hardware);
    let mut quiet_from = Instant::now() + BUSY;
    let mut woke = false;
    loop {
        let open = window_is_open();
        if open {
            // The window does all of this itself, and knows best.
            keeper.hardware.rest();
        }
        if let Ok(Some(saved)) = store.load_pc() {
            if open && !woke {
                keeper.adopt(saved.lights);
            } else {
                keeper.want(saved.lights);
                keeper.look();
                let _ = keeper.light(Instant::now());
            }
        }
        if open && woke {
            keeper.hardware.rest();
        }
        let streams = keeper.wanted.is_some_and(|w| w.fans.effect == Effect::Rainbow);
        let heard = match () {
            // It has to be noticed when the window opens or closes.
            _ if open || streams => {
                let mut heard = news.recv_timeout(SOON).map(Some);
                let start = Instant::now();
                while matches!(heard, Err(RecvTimeoutError::Timeout)) && window_is_open() == open && start.elapsed() < LOOK {
                    heard = news.recv_timeout(SOON).map(Some);
                }
                heard
            }
            _ if Instant::now() < quiet_from => news.recv_timeout(LOOK).map(Some),
            _ => news.recv().map(Some).map_err(Into::into),
        };
        woke = false;
        match heard {
            Ok(Some(News::Woke)) => {
                woke = true;
                keeper.start_over();
                quiet_from = Instant::now() + BUSY;
            }
            Ok(Some(News::Quit(done))) => {
                if !window_is_open() {
                    keeper.hardware.leave();
                }
                let _ = done.send(());
                return;
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

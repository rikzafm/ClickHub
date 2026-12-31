//! The lights and temperatures of the PC itself: what the PC page shows and changes, without the
//! window. The hardware is behind [`Hardware`], so tests can bring a pretend one.

mod card;
mod fans;
pub mod helper;
mod keeper;
mod real;

pub use keeper::{Command, Event, Keeper, News, stay};
pub use real::Real;

use crate::onboard::{self, Light};
use crate::state::{Action, Advice};
use crate::store::Store;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{Receiver, Sender};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Off,
    Solid,
    Breathing,
    Flash,
    /// Only the fans can do this one and the next.
    DoubleFlash,
    Cycle,
    #[default]
    Rainbow,
}

impl Effect {
    pub const ALL: [Effect; 7] =
        [Self::Off, Self::Solid, Self::Breathing, Self::Flash, Self::DoubleFlash, Self::Cycle, Self::Rainbow];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Solid => "Solid",
            Self::Breathing => "Breathing",
            Self::Flash => "Flash",
            Self::DoubleFlash => "Double flash",
            Self::Cycle => "Cycle",
            Self::Rainbow => "Rainbow",
        }
    }

    /// The nearest that the graphics card can do as well.
    pub fn everywhere(self) -> Self {
        match self {
            Self::DoubleFlash => Self::Flash,
            Self::Cycle => Self::Rainbow,
            other => other,
        }
    }

    /// Whether it shows one colour of one's choice.
    pub fn is_colored(self) -> bool {
        matches!(self, Self::Solid | Self::Breathing | Self::Flash | Self::DoubleFlash)
    }

    pub fn moves(self) -> bool {
        !matches!(self, Self::Off | Self::Solid)
    }
}

/// How a light shines.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lamp {
    pub effect: Effect,
    pub color: [u8; 3],
    /// How long an effect takes to come round, from 1 to 20.
    pub seconds: f32,
    /// In percent, from 1.
    pub brightness: u8,
}

impl Default for Lamp {
    fn default() -> Self {
        Self { effect: Effect::default(), color: [0xff, 0x7f, 0x50], seconds: 6.0, brightness: 100 }
    }
}

impl Lamp {
    fn sound(mut self) -> Self {
        self.seconds = if self.seconds.is_finite() { self.seconds.clamp(1.0, 20.0) } else { 6.0 };
        self.brightness = self.brightness.clamp(1, 100);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// All fans of the case and the cooler, which hang on one connector.
    Fans,
    Logo,
    CardFans,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Fans, Part::Logo, Part::CardFans];

    pub fn name(self) -> &'static str {
        match self {
            Self::Fans => "Fans and cooler",
            Self::Logo => "Card logo",
            Self::CardFans => "Card fans",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lights {
    pub fans: Lamp,
    pub logo: Lamp,
    pub card_fans: Lamp,
}

impl Lights {
    pub fn of(&self, part: Part) -> &Lamp {
        match part {
            Part::Fans => &self.fans,
            Part::Logo => &self.logo,
            Part::CardFans => &self.card_fans,
        }
    }

    fn of_mut(&mut self, part: Part) -> &mut Lamp {
        match part {
            Part::Fans => &mut self.fans,
            Part::Logo => &mut self.logo,
            Part::CardFans => &mut self.card_fans,
        }
    }
}

/// What is kept on the PC about its lights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// Whether the parts are set one by one.
    pub apart: bool,
    #[serde(flatten)]
    pub lights: Lights,
}

impl Saved {
    /// Files can be edited by hand, and the hardware must not be asked for what it cannot do.
    pub fn sound(mut self) -> Self {
        for part in Part::ALL {
            let lamp = self.lights.of_mut(part);
            *lamp = lamp.sound();
            if part != Part::Fans {
                lamp.effect = lamp.effect.everywhere();
            }
        }
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Processor {
    /// Not asked yet, or it did not answer.
    #[default]
    Unknown,
    /// Reading it takes a driver and permission that are not there.
    NeedsSetup,
    Degrees(i32),
}

/// What was last read from the PC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Readings {
    pub processor: Processor,
    pub card: Option<i32>,
    /// Gigabyte Control Center is running, which plays its own colours on the fans.
    pub rival: bool,
}

/// The PC, or a pretend one.
pub trait Hardware: Send {
    /// Make these parts, which share a controller, shine like this. Only called when that is news.
    fn show(&mut self, lights: &[(Part, Lamp)]) -> Result<()>;
    /// Stop sending what has to be sent all the time, because ClickHub's other process does it now.
    fn rest(&mut self);
    /// Nobody will be there to send anything, so leave something on that lasts by itself.
    fn leave(&mut self);
    /// Leave the fans to the program that streams colours to them.
    fn release_fans(&mut self) -> Result<()>;
    fn rival(&mut self) -> bool;
    fn processor(&mut self) -> Processor;
    fn card_degrees(&mut self) -> Option<i32>;
    /// Install what the processor's temperature needs. Windows asks the user first.
    fn set_up(&mut self) -> Result<()>;
    fn close_rival(&mut self) -> Result<()>;
}

/// What the PC page shows and changes.
pub struct Pc {
    saved: Saved,
    /// Whether these lights were ever chosen here. Until then the PC keeps its own.
    chosen: bool,
    changed: bool,
    part: Part,
    readings: Readings,
    /// What is being waited for, in words.
    busy: Option<&'static str>,
    notice: Option<String>,
    watching: bool,
    store: Store,
    commands: Sender<Command>,
    events: Receiver<Event>,
}

impl Pc {
    /// `lit` says whether the lights were already set when ClickHub's tray icon started.
    /// `wake` is called from another thread whenever [`Self::handle_events`] has news to collect.
    pub fn new(hardware: Box<dyn Hardware>, store: Store, lit: bool, wake: impl Fn() + Send + 'static) -> Self {
        let (saved, notice) = match store.load_pc() {
            Ok(saved) => (saved, None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let (commands, events) = keeper::spawn(hardware, wake);
        if let Some(saved) = saved {
            let _ = commands.send(if lit { Command::Adopt(saved.lights) } else { Command::Show(saved.lights) });
        }
        Self {
            saved: saved.unwrap_or_default(),
            chosen: saved.is_some(),
            changed: false,
            part: Part::Fans,
            readings: Readings::default(),
            busy: None,
            notice,
            watching: false,
            store,
            commands,
            events,
        }
    }

    pub fn lights(&self) -> &Lights {
        &self.saved.lights
    }

    pub fn apart(&self) -> bool {
        self.saved.apart
    }

    /// The part being looked at, which stands for all while they are set together.
    pub fn part(&self) -> Part {
        if self.saved.apart { self.part } else { Part::Fans }
    }

    pub fn lamp(&self) -> &Lamp {
        self.saved.lights.of(self.part())
    }

    pub fn readings(&self) -> Readings {
        self.readings
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    /// The effects that can be chosen for the part being looked at.
    pub fn effects(&self) -> impl Iterator<Item = Effect> + use<> {
        let all = self.saved.apart && self.part == Part::Fans;
        Effect::ALL.into_iter().filter(move |e| all || e.everywhere() == *e)
    }

    pub fn pick(&mut self, part: Part) {
        self.part = part;
    }

    /// Set the parts one by one, or all of them like the fans.
    pub fn set_apart(&mut self, apart: bool) {
        if apart == self.saved.apart {
            return;
        }
        self.part = Part::Fans;
        self.saved.apart = apart;
        if !apart {
            self.edit(|l| l.effect = l.effect.everywhere());
        }
        self.changed = true;
    }

    pub fn edit(&mut self, f: impl FnOnce(&mut Lamp)) {
        let mut lamp = *self.lamp();
        f(&mut lamp);
        let lamp = lamp.sound();
        let before = self.saved;
        for part in Part::ALL {
            if !self.saved.apart || part == self.part {
                *self.saved.lights.of_mut(part) = lamp;
            }
        }
        self.saved = self.saved.sound();
        self.changed |= self.saved != before;
    }

    /// Take a colour. What has none of its own becomes solid.
    pub fn set_color(&mut self, color: [u8; 3]) {
        self.edit(|l| {
            l.color = color;
            if !l.effect.is_colored() {
                l.effect = Effect::Solid;
            }
        });
    }

    /// Shine like a light of the mouse.
    pub fn match_mouse(&mut self, light: &Light) {
        let all = self.saved.apart && self.part == Part::Fans;
        let effect = match light.effect {
            onboard::Effect::Off => Effect::Off,
            onboard::Effect::Fixed => Effect::Solid,
            onboard::Effect::Breathing => Effect::Breathing,
            onboard::Effect::Cycle if all => Effect::Cycle,
            onboard::Effect::Cycle => Effect::Rainbow,
            onboard::Effect::Other(_) => return,
        };
        self.edit(|l| {
            l.effect = effect;
            l.color = light.color;
            if effect.moves() {
                l.seconds = f32::from(light.period_ms) / 1000.0;
                l.brightness = light.brightness;
            }
        });
    }

    /// Keep what was changed and make the PC show it. Not while something is being dragged.
    pub fn apply(&mut self) {
        if !std::mem::take(&mut self.changed) {
            return;
        }
        self.chosen = true;
        self.notice = self.store.save_pc(&self.saved).err().map(|e| format!("{e:#}"));
        let _ = self.commands.send(Command::Show(self.saved.lights));
    }

    /// Whether anyone is looking at the temperatures.
    pub fn watch(&mut self, on: bool) {
        if on != self.watching {
            self.watching = on;
            let _ = self.commands.send(Command::Watch(on));
        }
    }

    /// Install what the processor's temperature needs.
    pub fn set_up(&mut self) {
        if self.busy.is_none() {
            (self.busy, self.notice) = (Some("Windows asks for your OK first. This can take a minute."), None);
            let _ = self.commands.send(Command::SetUp);
        }
    }

    /// Close the program that runs the fan lights, and light them from here.
    pub fn take_over(&mut self) {
        if self.busy.is_none() {
            (self.busy, self.notice) = (Some("Closing Gigabyte Control Center. Windows may ask for your OK."), None);
            self.changed = true;
            self.apply();
            let _ = self.commands.send(Command::TakeOver);
        }
    }

    /// ClickHub ends, and its tray icon is not there to keep a rainbow going.
    pub fn leave(&self) {
        let (tell, done) = std::sync::mpsc::channel();
        if self.commands.send(Command::Leave(tell)).is_ok() {
            // Not long: a window that does not close is worse than a rainbow that stands still.
            let _ = done.recv_timeout(std::time::Duration::from_secs(2));
        }
    }

    pub fn handle_events(&mut self) -> bool {
        let mut any = false;
        while let Ok(event) = self.events.try_recv() {
            any = true;
            match event {
                Event::Read(readings) => self.readings = readings,
                Event::Done => self.busy = None,
                Event::Failed(text) => (self.busy, self.notice) = (None, Some(text)),
                Event::Shown => self.notice = None,
            }
        }
        any
    }

    /// The one thing to say at the bottom left. `stays` is whether ClickHub is there again after a
    /// restart, and `tray` whether it is there while the window is closed.
    pub fn advice(&self, stays: bool, tray: bool) -> Advice {
        let say = |text: &str| Advice { text: text.into(), short: text.into(), ..Default::default() };
        if let Some(busy) = self.busy {
            return say(busy);
        }
        if let Some(notice) = &self.notice {
            return say(notice);
        }
        if self.readings.rival {
            return Advice {
                action: Some(Action::TakeOverFans),
                ready: true,
                short: "Gigabyte has the fan lights.".into(),
                ..say("Gigabyte Control Center is running the fan lights, so those are not in effect yet.")
            };
        }
        if self.readings.processor == Processor::NeedsSetup {
            return Advice {
                short: "“Show it” installs a small driver.".into(),
                ..say("“Show it” installs the small driver that reads the processor’s temperature.")
            };
        }
        if self.chosen && !tray && self.saved.lights.fans.effect == Effect::Rainbow {
            return Advice {
                short: "Closed, the fans show one color at a time.".into(),
                ..say("Without its tray icon ClickHub cannot keep the fans’ rainbow going. They then show one color at a time.")
            };
        }
        if self.chosen && !stays {
            return Advice {
                short: "These stay on with ClickHub closed.".into(),
                ..say("These stay on until the PC restarts. To keep them, let ClickHub start when you sign in.")
            };
        }
        say("These stay on with ClickHub closed.")
    }
}

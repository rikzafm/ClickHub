#![allow(dead_code)]
use anyhow::{Result, bail};
use clickhub::board::Deck;
use clickhub::hidpp::{Params, Told, Transport};
use clickhub::keyboard::Look;
use clickhub::onboard::{Dump, SECTOR_SIZE, Sector};
use clickhub::pc::{Hardware, Lamp, Part, Processor};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

pub fn dump() -> Dump {
    serde_json::from_str(include_str!("../fixtures/g502.json")).unwrap()
}

pub fn rom() -> Sector {
    serde_json::from_str(include_str!("../fixtures/g502.json.rom")).unwrap()
}

pub struct State {
    pub dump: Dump,
    pub mode: u8,
    pub slot: u8,
    pub dpi: u16,
    pub drop_writes: bool,
    pub unplugged: bool,
    /// What the mouse has to say by itself.
    pub told: VecDeque<Told>,
    /// What the stripes and the logo look like, if this mouse tells.
    pub colors: Option<[[u8; 3]; 2]>,
    write: Option<(usize, Vec<u8>)>,
}

/// Answers feature 0x8100 requests the way the firmware does.
#[derive(Clone)]
pub struct FakeMouse {
    pub state: Arc<Mutex<State>>,
}

impl FakeMouse {
    pub fn new() -> Self {
        let state = State {
            dump: dump(), mode: 2, slot: 0, dpi: 2400, drop_writes: false, unplugged: false, told: VecDeque::new(), colors: None, write: None,
        };
        Self { state: Arc::new(Mutex::new(state)) }
    }

    /// Press a button that changes the profile to that of a slot, counted from 1.
    pub fn press_profile(&self, slot: u8) {
        let mut s = self.state.lock().unwrap();
        s.slot = slot;
        s.told.push_back(Told { feature_index: 12, event: 0 });
    }

    /// Press a button that changes the speed.
    pub fn press_speed(&self, dpi: u16) {
        let mut s = self.state.lock().unwrap();
        s.dpi = dpi;
        s.told.push_back(Told { feature_index: 12, event: 1 });
    }
}

impl Transport for FakeMouse {
    fn listen(&mut self) -> Result<Told> {
        loop {
            let mut s = self.state.lock().unwrap();
            if s.unplugged {
                bail!("the mouse is gone");
            }
            if let Some(told) = s.told.pop_front() {
                return Ok(told);
            }
            drop(s);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn request(&mut self, feature: u8, function: u8, p: &[u8]) -> Result<Params> {
        let mut s = self.state.lock().unwrap();
        if s.unplugged {
            bail!("the mouse did not answer in time");
        }
        let mut out = [0u8; 16];
        if feature == 0 {
            out[0] = match p {
                [0x81, 0x00] => 12,
                [0x22, 0x01] => 10,
                [0x80, 0x70] if s.colors.is_some() => 14,
                _ => 0,
            };
            return Ok(out);
        }
        if (feature, function) == (10, 2) {
            out[1..3].copy_from_slice(&s.dpi.to_be_bytes());
            return Ok(out);
        }
        if (feature, function) == (14, 12) {
            out[0] = p[0];
            out[1..4].copy_from_slice(&s.colors.expect("only asked if it tells")[p[0] as usize]);
            return Ok(out);
        }
        assert_eq!(feature, 12);
        let word = |i: usize| u16::from_be_bytes([p[i], p[i + 1]]) as usize;
        match function {
            0 => out[..11].copy_from_slice(&[1, 2, 1, 5, 5, 11, 16, 1, 0, 0x0a, 1]),
            1 => s.mode = p[0],
            2 => out[0] = s.mode,
            3 => s.slot = p[1],
            4 => out[1] = if s.mode == 1 { s.slot.max(1) } else { 0 },
            5 => {
                let rom = rom();
                let (sector, at) = (word(0), word(2));
                if at + 16 > SECTOR_SIZE {
                    bail!("invalid argument");
                }
                let data = if sector >= 0x100 { &rom } else { &s.dump.sectors[sector] };
                out.copy_from_slice(&data[at..at + 16]);
            }
            6 => {
                assert_eq!((word(2), word(4)), (0, SECTOR_SIZE));
                s.write = Some((word(0), Vec::new()));
            }
            7 => s.write.as_mut().expect("write not started").1.extend(p),
            8 => {
                let (sector, data) = s.write.take().expect("write not started");
                assert_eq!(data.len(), SECTOR_SIZE);
                let sealed = clickhub::onboard::is_sealed(&data);
                if !s.drop_writes {
                    s.dump.sectors[sector] = data;
                }
                if !sealed {
                    bail!("mouse rejected the request: hardware error");
                }
            }
            f => bail!("invalid function {f}"),
        }
        Ok(out)
    }
}

/// What a pretend PC was told, and what it says.
pub struct PcState {
    /// Every light that was set, in order.
    pub shown: Vec<(Part, Lamp)>,
    pub released: usize,
    pub rested: usize,
    pub left: usize,
    pub rival: bool,
    pub processor: Processor,
    pub card: Option<i32>,
    /// The light controllers do not answer.
    pub broken: bool,
    /// The user says no when Windows asks.
    pub refuses: bool,
}

/// A PC that only remembers what it was told, so no test touches a real one.
#[derive(Clone)]
pub struct FakePc {
    pub state: Arc<Mutex<PcState>>,
}

impl FakePc {
    pub fn new() -> Self {
        let state = PcState {
            shown: vec![], released: 0, rested: 0, left: 0, rival: false, processor: Processor::Degrees(52), card: Some(45), broken: false, refuses: false,
        };
        Self { state: Arc::new(Mutex::new(state)) }
    }

    /// How a part shines now, if it was ever told.
    pub fn lamp(&self, part: Part) -> Option<Lamp> {
        self.state.lock().unwrap().shown.iter().rev().find(|s| s.0 == part).map(|s| s.1)
    }
}

impl Hardware for FakePc {
    fn show(&mut self, lights: &[(Part, Lamp)]) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.broken {
            bail!("The lights did not answer.");
        }
        s.shown.extend(lights);
        Ok(())
    }

    fn rest(&mut self) {
        self.state.lock().unwrap().rested += 1;
    }

    fn leave(&mut self) {
        self.state.lock().unwrap().left += 1;
    }

    fn release_fans(&mut self) -> Result<()> {
        self.state.lock().unwrap().released += 1;
        Ok(())
    }

    fn rival(&mut self) -> bool {
        self.state.lock().unwrap().rival
    }

    fn processor(&mut self) -> Processor {
        self.state.lock().unwrap().processor
    }

    fn card_degrees(&mut self) -> Option<i32> {
        self.state.lock().unwrap().card
    }

    fn set_up(&mut self) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.refuses {
            bail!("Windows did not get your OK, so nothing was changed.");
        }
        s.processor = Processor::Degrees(52);
        Ok(())
    }

    fn close_rival(&mut self) -> Result<()> {
        self.state.lock().unwrap().rival = false;
        Ok(())
    }
}

pub struct DeckState {
    pub here: bool,
    /// How it shines, as far as it tells.
    pub look: Look,
    /// Everything it was told to show.
    pub shown: Vec<Look>,
    pub broken: bool,
}

/// A keyboard that only remembers what it was told.
#[derive(Clone)]
pub struct FakeDeck {
    pub state: Arc<Mutex<DeckState>>,
}

impl FakeDeck {
    pub fn new() -> Self {
        let look = Look { effect: clickhub::keyboard::Effect::Rain, color: [0, 200, 255], colorful: false, ..Look::default() };
        Self { state: Arc::new(Mutex::new(DeckState { here: true, look, shown: vec![], broken: false })) }
    }

    pub fn last(&self) -> Option<Look> {
        self.state.lock().unwrap().shown.last().cloned()
    }
}

impl Deck for FakeDeck {
    fn is_here(&mut self) -> bool {
        self.state.lock().unwrap().here
    }

    fn look(&mut self) -> Result<Look> {
        Ok(self.state.lock().unwrap().look.clone())
    }

    fn show(&mut self, look: &Look) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.broken || !s.here {
            bail!("The keyboard did not answer.");
        }
        s.look = look.clone();
        s.shown.push(look.clone());
        Ok(())
    }
}

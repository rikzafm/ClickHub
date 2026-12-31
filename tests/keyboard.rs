//! The keyboard's lights, with a pretend keyboard that behaves like the real one was seen to.
use anyhow::{Result, bail};
use clickhub::keyboard::{Area, Effect, FULL, Keyboard, Look, PAGE, PLACES, Page, Wire, lights, place};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The light memory of the real keyboard from before ClickHub ever changed it.
const REAL: &[u8] = include_bytes!("fixtures/k4-lights.bin");

struct State {
    lights: Vec<u8>,
    others: Vec<u8>,
    out: VecDeque<Page>,
    /// Where pages go that are sent, once a change was agreed to.
    taking: Option<(u8, usize, Vec<u8>)>,
    sum: u16,
    orders: Vec<u8>,
    /// Pages that were given or taken since the last end.
    open: bool,
    /// Past its "understood" when asked, as the real one often is.
    hasty: bool,
    /// How many times to lose a page on the way.
    lose: usize,
    forgetful: bool,
    unplugged: bool,
}

#[derive(Clone)]
struct Fake(Arc<Mutex<State>>);

impl Fake {
    fn new(lights: &[u8]) -> Self {
        Self(Arc::new(Mutex::new(State {
            lights: lights.to_vec(), others: vec![0; Area::Macros.size()], out: VecDeque::new(), taking: None, sum: 0,
            orders: vec![], open: false, hasty: true, lose: 0, forgetful: false, unplugged: false,
        })))
    }

    fn with(set: impl FnOnce(&mut State)) -> (Self, Keyboard) {
        let fake = Self::new(REAL);
        set(&mut fake.0.lock().unwrap());
        (fake.clone(), Keyboard::new(Box::new(fake)))
    }

    fn lights(&self) -> Vec<u8> {
        self.0.lock().unwrap().lights.clone()
    }
}

fn answer(code: u8, pages: u8, sum: u16) -> Page {
    let mut page = [0; PAGE];
    page[..4].copy_from_slice(&[4, code, 0, 1]);
    page[4..6].copy_from_slice(&sum.to_le_bytes());
    page[8] = pages;
    page
}

fn sum(data: &[u8]) -> u16 {
    data.iter().fold(0, |s, b| s.wrapping_add(u16::from(*b)))
}

impl Wire for Fake {
    fn send(&mut self, page: &Page) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        if s.unplugged {
            bail!("The keyboard did not answer.");
        }
        if let Some((code, pages, mut data)) = s.taking.take() {
            data.extend(page);
            s.sum = sum(&data);
            if data.len() < pages * PAGE {
                s.taking = Some((code, pages, data));
            } else if code == 0x13 && !s.forgetful {
                s.lights = data;
            }
            return Ok(());
        }
        assert_eq!(page[0], 4, "a command");
        let (code, pages) = (page[1], usize::from(page[8]));
        s.out.clear();
        match code {
            2 => {
                let sum = s.sum;
                s.open = false;
                s.out.push_back(answer(2, 0, sum));
            }
            0x05 | 0x10 | 0x12 | 0x14 | 0x16 => {
                s.open = true;
                let data = if code == 0x12 { s.lights.clone() } else { s.others[..pages * PAGE].to_vec() };
                s.sum = sum(&data);
                if !s.hasty {
                    s.out.push_back(answer(code, pages as u8, 0));
                }
                s.out.extend(data.as_chunks().0);
                if s.lose > 0 {
                    s.lose -= 1;
                    // The next one is there twice instead.
                    let next = s.out[4];
                    s.out[3] = next;
                }
            }
            0x11 | 0x13 | 0x15 | 0x17 => {
                s.open = true;
                s.taking = Some((code, pages, vec![]));
                s.out.push_back(answer(code, pages as u8, 0));
            }
            0x18 | 0x19 | 0xf0 => {
                s.orders.push(code);
                s.out.push_back(answer(code, 0, 0));
            }
            code => panic!("the keyboard was sent {code:#04x}"),
        }
        Ok(())
    }

    fn get(&mut self) -> Result<Page> {
        let mut s = self.0.lock().unwrap();
        if s.unplugged {
            bail!("The keyboard did not answer.");
        }
        Ok(s.out.pop_front().unwrap_or([0; PAGE]))
    }

    fn pause(&mut self, _: Duration) {}
}

#[test]
fn reads_with_and_without_the_keyboards_first_answer() {
    for hasty in [true, false] {
        let (fake, mut keyboard) = Fake::with(|s| s.hasty = hasty);
        assert_eq!(keyboard.read(Area::Lights).unwrap(), REAL);
        for area in Area::ALL {
            assert_eq!(keyboard.read(area).unwrap().len(), area.size());
        }
        assert!(!fake.0.lock().unwrap().open, "the keyboard got its keys back");
    }
}

#[test]
fn a_lost_page_is_noticed_and_read_again() {
    let (_, mut keyboard) = Fake::with(|s| s.lose = 2);
    assert_eq!(keyboard.read(Area::Lights).unwrap(), REAL);
    let (fake, mut keyboard) = Fake::with(|s| s.lose = 100);
    assert!(keyboard.read(Area::Lights).is_err());
    assert!(keyboard.show(&Look::default()).is_err());
    assert_eq!(fake.lights(), REAL, "nothing is built on a bad reading");
}

#[test]
fn a_look_only_changes_what_is_shown() {
    let (fake, mut keyboard) = Fake::with(|_| {});
    let green = Look { color: [0, 255, 0], ..Look::default() };
    keyboard.show(&green).unwrap();
    let lights = fake.lights();
    assert_eq!(lights[..17 * PAGE], REAL[..17 * PAGE], "the stored effects and the keys' colors stay");
    // Byte for byte what made the real one green.
    assert_eq!(lights[17 * PAGE..17 * PAGE + 16], [1, 0, 255, 0, 0, 0, 255, 0, 0, 15, 0, 0, 0, 0, 0xaa, 0x55]);
    assert_eq!(lights[17 * PAGE + 16..], REAL[17 * PAGE + 16..]);
    assert_eq!(fake.0.lock().unwrap().orders, [0xf0]);

    for effect in Effect::ALL {
        for (colorful, backwards) in [(false, false), (true, true)] {
            keyboard.show(&Look { effect, colorful, backwards, speed: 99, brightness: 99, ..green.clone() }).unwrap();
            let now = fake.lights();
            assert_eq!(now[..8 * PAGE], REAL[..8 * PAGE], "{effect:?}");
            let shown = &now[17 * PAGE..17 * PAGE + 16];
            assert!(shown[0] == 0x80 || (1..=19).contains(&shown[0]), "{effect:?}");
            assert!(shown[8] <= 1 && shown[9] <= FULL && shown[10] <= FULL && shown[11] <= 3, "{effect:?}");
        }
    }
}

#[test]
fn the_numbers_of_the_effects_are_those_that_were_filmed() {
    let code = |effect| {
        let (fake, mut keyboard) = Fake::with(|_| {});
        keyboard.show(&Look { effect, ..Look::default() }).unwrap();
        fake.lights()[17 * PAGE]
    };
    let seen = [
        (Effect::Solid, 1), (Effect::Twinkle, 4), (Effect::Rain, 5), (Effect::Breathing, 7), (Effect::Rings, 9),
        (Effect::Vertical, 10), (Effect::Sideways, 11), (Effect::Spin, 12), (Effect::Snake, 16), (Effect::Swell, 17),
        (Effect::Press, 2), (Effect::PressDark, 3), (Effect::Confetti, 6), (Effect::Cycle, 8), (Effect::PressRow, 13),
        (Effect::PressLines, 14), (Effect::PressRipple, 15), (Effect::Diagonal, 18), (Effect::Sway, 19),
        (Effect::Off, 0x80), (Effect::PerKey, 0x80),
    ];
    for (effect, number) in seen {
        assert_eq!(code(effect), number, "{effect:?}");
    }
}

#[test]
fn keys_get_their_own_colors() {
    let (fake, mut keyboard) = Fake::with(|_| {});
    let keys = vec![(place("W").unwrap(), [255, 0, 0]), (place("fn").unwrap(), [0, 0, 255]), (200, [1, 2, 3])];
    keyboard.show(&Look { effect: Effect::PerKey, keys, ..Look::default() }).unwrap();
    let lights = fake.lights();
    let at = |place: usize| &lights[8 * PAGE + 4 * place..8 * PAGE + 4 * place + 4];
    assert_eq!((at(35), at(92), at(36)), (&[0x80, 255, 0, 0][..], &[0x80, 0, 0, 255][..], &[0x80, 0, 0, 0][..]));
    assert_eq!(lights[17 * PAGE + 9], FULL, "or it would be off");
    assert_eq!(fake.0.lock().unwrap().orders, [0x18, 0xf0]);
}

#[test]
fn every_light_is_one_keys_own() {
    let all: Vec<(u8, u8)> = lights().collect();
    assert_eq!(all.len(), 94, "of 100 keys, six have no known place");
    assert!(all.iter().all(|l| usize::from(l.1) < PLACES));
    assert_eq!(all.iter().map(|l| l.0).collect::<HashSet<_>>().len(), all.len());
    assert_eq!(all.iter().map(|l| l.1).collect::<HashSet<_>>().len(), all.len());
    assert_eq!((place("Esc"), place("num 5"), place("Right"), place("Delete")), (Some(143), Some(65), Some(97), None));
}

#[test]
fn an_unknown_layout_is_left_alone() {
    // What another program made of a K4 that then stopped working: effect 9 put where page 3 is.
    let mut broken = REAL.to_vec();
    broken[2 * PAGE] = 9;
    let (fake, mut keyboard) = Fake::with(|s| s.lights = broken.clone());
    assert!(format!("{:#}", keyboard.show(&Look::default()).unwrap_err()).contains("nothing was changed"));
    assert_eq!(fake.lights(), broken);
    // But a good copy can still be put back.
    keyboard.restore(Area::Lights, REAL).unwrap();
    assert_eq!(fake.lights(), REAL);
    assert!(keyboard.restore(Area::Lights, &broken).is_err());
    assert!(keyboard.restore(Area::Info, &[0; 128]).is_err());
}

#[test]
fn it_says_so_when_a_change_did_not_stay() {
    let (_, mut keyboard) = Fake::with(|s| s.forgetful = true);
    let error = keyboard.show(&Look::default()).unwrap_err();
    assert!(format!("{error:#}").contains("did not keep"), "{error:#}");
    let (_, mut keyboard) = Fake::with(|s| s.unplugged = true);
    assert!(keyboard.show(&Look::default()).is_err());
}

#[test]
fn what_was_chosen_can_be_read_back() {
    let (_, mut keyboard) = Fake::with(|_| {});
    let fresh = keyboard.look().unwrap();
    assert_eq!((fresh.effect, fresh.brightness), (Effect::Solid, FULL), "from the factory it says nothing of use");
    for effect in Effect::ALL {
        for (colorful, backwards) in [(false, false), (true, true)] {
            let keys = lights().map(|l| (l.1, [l.1, 0, 7])).collect();
            let look = Look { effect, color: [1, 2, 3], colorful, backwards, brightness: 9, speed: 4, keys };
            keyboard.show(&look).unwrap();
            let back = keyboard.look().unwrap();
            assert_eq!(back.effect, effect);
            if effect.is_colored() {
                assert_eq!(back.one_color(), look.one_color(), "{effect:?}");
            }
            if effect.moves() {
                assert_eq!((back.speed, back.brightness, back.backwards), (4, 9, backwards && effect.turns()), "{effect:?}");
            }
            if effect == Effect::PerKey {
                assert_eq!(back.keys, look.keys);
            }
        }
    }
}

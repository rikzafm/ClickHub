//! A macro seen as keys on a timeline.
//!
//! The mouse stores a macro as a flat list of steps. The window shows arches: one per key, from
//! press to release. [`Score`] sits in between. Turning steps into a score and back gives exactly
//! the same steps, whatever is in them, so opening a macro never changes it. Edits move single
//! events and leave everything else, including instructions this app does not know, as it was.
//!
//! A macro can pause until the mouse button is let go. Times before and after such a pause are
//! counted separately (`phase`), because nobody knows how long the button will be held.

use crate::keys;
use crate::macros::{Step, scroll_name};
use crate::onboard::mouse_name;

/// How long a pause for the button is drawn, at least.
const HOLD: u32 = 100;
/// The usual spacing of "evenly spaced".
pub const BEAT: u32 = 50;
/// The gap left before keys that are added at the end.
pub const PAUSE: u32 = 40;
/// Arches cannot be dragged shorter than this.
const SHORTEST: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Key(u8),
    Mouse(u16),
    Media(u16),
}

impl Key {
    pub fn name(self) -> String {
        match self {
            Key::Key(usage) => keys::name(usage),
            Key::Mouse(buttons) => mouse_name(buttons),
            Key::Media(usage) => keys::media_name(usage),
        }
    }

    pub fn step(self, down: bool) -> Step {
        match self {
            Key::Key(usage) => Step::Key { usage, down },
            Key::Mouse(buttons) => Step::Mouse { buttons, down },
            Key::Media(usage) => Step::Media { usage, down },
        }
    }

    fn of(step: &Step) -> Option<(Key, bool)> {
        Some(match *step {
            Step::Key { usage, down } => (Key::Key(usage), down),
            Step::Mouse { buttons, down } => (Key::Mouse(buttons), down),
            Step::Media { usage, down } => (Key::Media(usage), down),
            Step::Delay(_) | Step::WaitRelease | Step::Raw(_) => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Event {
    /// The delays right before it, as they were stored.
    gap: Vec<u16>,
    step: Step,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    events: Vec<Event>,
    /// Delays after the last event. They matter when the macro repeats.
    tail: Vec<u16>,
}

/// A moment: milliseconds since the start, or since the button was let go for the `phase`th time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment {
    pub phase: usize,
    pub at: u32,
}

/// A key that goes down and, unless the macro forgets to, comes up again.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub key: Key,
    /// The index of the press among all events. This is what identifies a note.
    pub down: usize,
    pub up: Option<usize>,
    pub from: Moment,
    pub to: Option<Moment>,
    /// The same moments as positions on the drawn timeline.
    pub a: u32,
    pub b: u32,
}

impl Note {
    /// It stays down until the mouse button is let go.
    pub fn held(&self) -> bool {
        self.to.is_some_and(|to| to.phase > self.from.phase)
    }
}

/// Something an arch cannot show. It is kept as it is and marked on the cable.
#[derive(Clone, Debug, PartialEq)]
pub enum Oddity {
    /// Waits for the button, with nothing released at that moment.
    Wait,
    /// Turns the wheel. That takes no time, so it has no arch.
    Scroll { sideways: bool, notches: i8 },
    /// The key is already down.
    PressedAgain(Key),
    /// The key is not down.
    ReleasedAlone(Key),
    Unknown(Vec<u8>),
}

impl Oddity {
    pub fn describe(&self) -> String {
        match self {
            Oddity::Wait => "The second part starts here, when you let go of the button".into(),
            Oddity::Scroll { sideways, notches } => scroll_name((*sideways, *notches)),
            Oddity::PressedAgain(key) => format!("{} pressed while it is already down", key.name()),
            Oddity::ReleasedAlone(key) => format!("{} released without a press", key.name()),
            Oddity::Unknown(bytes) => {
                let bytes: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
                format!("An instruction from other software ({})", bytes.join(" "))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub event: usize,
    pub when: Moment,
    pub t: u32,
    pub what: Oddity,
}

/// A score laid out for drawing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub notes: Vec<Note>,
    pub marks: Vec<Mark>,
    /// Where each phase starts on the drawn timeline. All but the first are "when you let go".
    pub starts: Vec<u32>,
    /// The last drawn moment.
    pub end: u32,
    /// The pause after it, and when that is over.
    pub rest: Option<(u32, Moment)>,
}

impl Reading {
    pub fn note(&self, down: usize) -> Option<&Note> {
        self.notes.iter().find(|n| n.down == down)
    }

    /// The last drawn moment, with the pause at the end.
    pub fn stop(&self) -> u32 {
        self.end + self.rest.map_or(0, |r| r.0)
    }

    /// Every moment worth writing under the cable.
    pub fn times(&self) -> Vec<(u32, String)> {
        let moments = self.notes.iter().flat_map(|n| [Some((n.a, n.from)), n.to.map(|to| (n.b, to))]);
        let marks = self.marks.iter().map(|m| (m.t, m.when)).chain(self.rest.map(|r| (self.stop(), r.1)));
        let mut out: Vec<(u32, String)> = moments
            .flatten()
            .chain(marks)
            .map(|(t, when)| match (when.phase, when.at) {
                (0, at) => (t, at.to_string()),
                (_, 0) => (t, "when you let go".into()),
                (_, at) => (t, format!("+{at}")),
            })
            .collect();
        out.sort();
        out.dedup_by_key(|t| t.0);
        if let Some((_, text)) = out.last_mut()
            && !text.contains("let go")
        {
            text.push_str(" ms");
        }
        out
    }

    /// How high each arch has to be to clear the ones under it: 1, 2, 3…
    pub fn levels(&self) -> Vec<u32> {
        let notes = &self.notes;
        let mut order: Vec<usize> = (0..notes.len()).collect();
        order.sort_by_key(|&i| (notes[i].b - notes[i].a, std::cmp::Reverse(i)));
        let mut levels = vec![0; notes.len()];
        for (k, &i) in order.iter().enumerate() {
            let under = order[..k].iter().filter(|&&j| notes[j].a < notes[i].b && notes[j].b > notes[i].a);
            levels[i] = 1 + under.map(|&j| levels[j]).max().unwrap_or(0);
        }
        levels
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Whole,
    Press,
    Release,
}

/// An event taken off the timeline to be put back somewhere else.
struct Loose {
    id: usize,
    when: Moment,
    /// Decides between events at the same moment.
    order: i32,
    event: Event,
}

/// The new score, and the press of the note that was edited.
pub type Edit = Option<(Score, usize)>;

fn sum(gap: &[u16]) -> u32 {
    gap.iter().map(|g| u32::from(*g)).sum()
}

fn delays(mut ms: u32) -> Vec<u16> {
    let mut out = Vec::new();
    while ms > 0 {
        let part = ms.min(u16::MAX.into());
        out.push(part as u16);
        ms -= part;
    }
    out
}

impl Score {
    pub fn from_steps(steps: &[Step]) -> Self {
        let mut score = Score::default();
        for step in steps {
            match step {
                Step::Delay(ms) => score.tail.push(*ms),
                other => {
                    let gap = std::mem::take(&mut score.tail);
                    score.events.push(Event { gap, step: other.clone() });
                }
            }
        }
        score
    }

    pub fn steps(&self) -> Vec<Step> {
        let mut out = Vec::new();
        for event in &self.events {
            out.extend(event.gap.iter().map(|ms| Step::Delay(*ms)));
            out.push(event.step.clone());
        }
        out.extend(self.tail.iter().map(|ms| Step::Delay(*ms)));
        out
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    fn has_delays(&self) -> bool {
        self.events.iter().any(|e| sum(&e.gap) > 0)
    }

    /// The pause after the last event. It matters when the macro repeats.
    pub fn rest(&self) -> u32 {
        sum(&self.tail)
    }

    pub fn with_rest(&self, ms: u32) -> Score {
        Score { tail: delays(ms), ..self.clone() }
    }

    /// Whether something new happens after the button is let go, or could: the macro ends there.
    pub fn is_sequence(&self) -> bool {
        let Some(wait) = self.events.iter().position(|e| e.step == Step::WaitRelease) else { return false };
        let after = &self.events[wait + 1..];
        after.is_empty() || after.iter().any(|e| Key::of(&e.step).is_none_or(|k| k.1))
    }

    /// Make room for a second part, played when the button is let go.
    pub fn split(&self) -> Score {
        let mut score = self.clone();
        if !self.events.iter().any(|e| e.step == Step::WaitRelease) {
            let gap = std::mem::take(&mut score.tail);
            score.events.push(Event { gap, step: Step::WaitRelease });
        }
        score
    }

    /// Play everything in one go, without waiting for the button.
    pub fn joined(&self) -> Score {
        let mut score = self.clone();
        while let Some(wait) = score.events.iter().position(|e| e.step == Step::WaitRelease) {
            score = score.remove_mark(wait);
        }
        score
    }

    /// Several events and not one pause between them, except for the button.
    pub fn is_instant(&self) -> bool {
        let neighbours = self.events.windows(2).any(|w| w.iter().all(|e| e.step != Step::WaitRelease));
        neighbours && !self.has_delays()
    }

    fn moments(&self) -> Vec<Moment> {
        let mut now = Moment { phase: 0, at: 0 };
        self.events
            .iter()
            .map(|e| {
                now.at += sum(&e.gap);
                let when = now;
                if e.step == Step::WaitRelease {
                    now = Moment { phase: now.phase + 1, at: 0 };
                }
                when
            })
            .collect()
    }

    pub fn read(&self) -> Reading {
        let moments = self.moments();
        let mut starts = vec![0];
        for (event, when) in self.events.iter().zip(&moments) {
            if event.step == Step::WaitRelease {
                let from = starts[when.phase];
                starts.push(from + (when.at + PAUSE).max(HOLD));
            }
        }
        let drawn = |when: Moment| starts[when.phase] + when.at;

        let mut notes: Vec<Note> = Vec::new();
        let mut marks: Vec<Mark> = Vec::new();
        for (i, event) in self.events.iter().enumerate() {
            let when = moments[i];
            let mut odd = |what| marks.push(Mark { event: i, when, t: drawn(when), what });
            match &event.step {
                step @ (Step::Key { .. } | Step::Mouse { .. } | Step::Media { .. }) => {
                    let (key, down) = Key::of(step).expect("these are keys");
                    let open = notes.iter_mut().find(|n| n.key == key && n.up.is_none());
                    match (open, down) {
                        (Some(_), true) => odd(Oddity::PressedAgain(key)),
                        (None, false) => odd(Oddity::ReleasedAlone(key)),
                        (Some(note), false) => {
                            (note.up, note.to, note.b) = (Some(i), Some(when), drawn(when));
                        }
                        (None, true) => {
                            let a = drawn(when);
                            notes.push(Note { key, down: i, up: None, from: when, to: None, a, b: a });
                        }
                    }
                }
                step @ Step::Raw(bytes) => odd(match step.as_scroll() {
                    Some((sideways, notches)) => Oddity::Scroll { sideways, notches },
                    None => Oddity::Unknown(bytes.clone()),
                }),
                Step::WaitRelease => {
                    let t = starts[when.phase + 1];
                    let when = Moment { phase: when.phase + 1, at: 0 };
                    marks.push(Mark { event: i, when, t, what: Oddity::Wait });
                }
                Step::Delay(_) => unreachable!("delays are kept as gaps"),
            }
        }
        // The usual pause needs no mark: an arch ends there.
        marks.retain(|m| m.what != Oddity::Wait || !notes.iter().any(|n| n.held() && n.to == Some(m.when)));
        let last = notes.iter().map(|n| n.b).chain(marks.iter().map(|m| m.t)).max().unwrap_or(0);
        let stuck = notes.iter().filter(|n| n.up.is_none()).map(|n| n.a + HOLD).max();
        let end = last.max(stuck.unwrap_or(0));
        for note in notes.iter_mut().filter(|n| n.up.is_none()) {
            // Never released: drawn to the end.
            note.b = end;
        }
        let rest = (self.rest() > 0).then(|| {
            let last = self.events.iter().zip(&moments).next_back();
            let mut over = last.map_or(Moment { phase: 0, at: 0 }, |(_, m)| *m);
            if last.is_some_and(|(e, _)| e.step == Step::WaitRelease) {
                over = Moment { phase: over.phase + 1, at: 0 };
            }
            over.at += self.rest();
            (self.rest(), over)
        });
        Reading { notes, marks, starts, end, rest }
    }

    fn loosen(&self) -> Vec<Loose> {
        let events = self.events.iter().cloned().zip(self.moments()).enumerate();
        events.map(|(id, (event, when))| Loose { id, when, order: id as i32, event }).collect()
    }

    /// Put events back in order. Returns where the event with `id` went.
    fn settle(&self, mut loose: Vec<Loose>, id: usize) -> (Score, usize) {
        for i in 0..loose.len() {
            // A pause for the button always comes after everything it waits for.
            if loose[i].event.step == Step::WaitRelease {
                let phase = loose[i].when.phase;
                let others = loose.iter().filter(|l| l.when.phase == phase && l.id != loose[i].id);
                let last = others.map(|l| l.when.at).max().unwrap_or(0);
                // It follows directly unless the macro had a delay in front of it.
                let own = if sum(&loose[i].event.gap) > 0 { loose[i].when.at } else { 0 };
                loose[i].when.at = last.max(own);
                loose[i].order = i32::MAX;
            }
        }
        loose.sort_by_key(|l| (l.when, l.order));
        let mut before = Moment { phase: 0, at: 0 };
        for l in &mut loose {
            if l.when.phase != before.phase {
                before = Moment { phase: l.when.phase, at: 0 };
            }
            let gap = l.when.at - before.at;
            if sum(&l.event.gap) != gap {
                l.event.gap = delays(gap);
            }
            before = l.when;
        }
        let at = loose.iter().position(|l| l.id == id).unwrap_or(0);
        (Score { events: loose.into_iter().map(|l| l.event).collect(), tail: self.tail.clone() }, at)
    }

    /// Settle an edit, unless it would tangle up two presses of the same key.
    fn settle_note(&self, loose: Vec<Loose>, id: usize) -> Edit {
        let old = self.read();
        let (score, down) = self.settle(loose, id);
        let new = score.read();
        let odd = |r: &Reading| r.marks.iter().filter(|m| m.what != Oddity::Wait).count();
        (new.note(down).is_some() && new.notes.len() == old.notes.len() && odd(&new) <= odd(&old))
            .then_some((score, down))
    }

    /// Drag something that has no arch.
    fn drag_mark(&self, reading: &Reading, event: usize, ms: i32) -> Edit {
        let mark = reading.marks.iter().find(|m| m.event == event && matches!(m.what, Oddity::Scroll { .. }))?;
        let t = mark.t.saturating_add_signed(ms);
        let phase = (0..=mark.when.phase).rev().find(|&p| reading.starts[p] <= t).unwrap_or(0);
        self.mark_at(event, Moment { phase, at: t - reading.starts[phase] })
    }

    /// Set when something without an arch happens.
    pub fn mark_at(&self, event: usize, when: Moment) -> Edit {
        let mut loose = self.loosen();
        loose.get_mut(event)?.when = when;
        Some(self.settle(loose, event))
    }

    /// Drag a note, or one foot of it, by `ms`.
    pub fn drag(&self, down: usize, part: Part, ms: i32) -> Edit {
        let reading = self.read();
        let Some(note) = reading.note(down) else { return self.drag_mark(&reading, down, ms) };
        let mut loose = self.loosen();
        let moved = |t: u32, least: u32| t.saturating_add_signed(ms).max(least);
        let same_phase = note.to.is_some() && !note.held();
        let length = note.b - note.a;
        match part {
            Part::Release if same_phase => {
                loose[note.up?].when.at = moved(note.to?.at, note.from.at + SHORTEST);
            }
            Part::Release => loose[note.up?].when.at = moved(note.to?.at, 0),
            Part::Press if same_phase => {
                loose[down].when.at = moved(note.from.at, 0).min(note.to?.at.saturating_sub(SHORTEST));
            }
            Part::Whole | Part::Press => {
                // Dragging left past "when you let go" goes back to before it.
                let a = moved(note.a, 0);
                let phase = (0..=note.from.phase).rev().find(|&p| reading.starts[p] <= a).unwrap_or(0);
                let from = Moment { phase, at: a - reading.starts[phase] };
                loose[down].when = from;
                if same_phase {
                    loose[note.up?].when = Moment { phase, at: from.at + length };
                }
            }
        }
        self.settle_note(loose, down)
    }

    /// Set when a key goes down. A later press takes its release along.
    pub fn press_at(&self, down: usize, at: u32) -> Edit {
        let reading = self.read();
        let note = reading.note(down)?;
        let mut loose = self.loosen();
        loose[down].when.at = at;
        if let (Some(up), Some(to), false) = (note.up, note.to, note.held())
            && to.at <= at
        {
            loose[up].when.at = at + (to.at - note.from.at).max(SHORTEST);
        }
        self.settle_note(loose, down)
    }

    /// Set when a key comes up, counted within the phase its release is in.
    pub fn release_at(&self, down: usize, at: u32) -> Edit {
        let reading = self.read();
        let note = reading.note(down)?;
        if !note.held() && at <= note.from.at {
            return None;
        }
        let mut loose = self.loosen();
        loose[note.up?].when.at = at;
        self.settle_note(loose, down)
    }

    /// Keep a key down until the mouse button is let go.
    pub fn hold(&self, down: usize) -> Edit {
        let reading = self.read();
        let note = reading.note(down)?;
        let phase = note.from.phase;
        let mut loose = self.loosen();
        let release = Moment { phase: phase + 1, at: 0 };
        let up = Event { gap: vec![], step: note.key.step(false) };
        match note.up {
            // First of those released, so the key pressed last comes up first.
            Some(up) => (loose[up].when, loose[up].order) = (release, -1),
            None => loose.push(Loose { id: usize::MAX, when: release, order: -1, event: up }),
        }
        if phase + 1 >= reading.starts.len() {
            let event = Event { gap: vec![], step: Step::WaitRelease };
            loose.push(Loose { id: usize::MAX - 1, when: Moment { phase, at: 0 }, order: 0, event });
        }
        self.settle_note(loose, down)
    }

    /// Let a key come up by itself, at the end of what is played while it is down.
    pub fn time(&self, down: usize) -> Edit {
        let reading = self.read();
        let note = reading.note(down)?;
        let phase = note.from.phase;
        let mut loose = self.loosen();
        let others = loose.iter().filter(|l| l.when.phase == phase && l.event.step != Step::WaitRelease);
        let at = others.map(|l| l.when.at).max().unwrap_or(0).max(note.from.at + HOLD);
        let when = Moment { phase, at };
        match note.up {
            Some(up) => (loose[up].when, loose[up].order) = (when, i32::MAX - 1),
            None => {
                let event = Event { gap: vec![], step: note.key.step(false) };
                loose.push(Loose { id: usize::MAX, when, order: i32::MAX - 1, event });
            }
        }
        let was_held = note.held();
        self.settle_note(loose, down).map(|(s, i)| (if was_held { s.without_idle_wait() } else { s }, i))
    }

    /// Drop a pause at the very end that the last edit left with nothing to release.
    fn without_idle_wait(mut self) -> Score {
        if self.tail.is_empty() && self.events.last().is_some_and(|e| e.step == Step::WaitRelease) {
            self.events.pop();
        }
        self
    }

    /// With nothing left to play there is nothing to pause after either.
    fn without_idle_rest(mut self) -> Score {
        if self.events.is_empty() {
            self.tail.clear();
        }
        self
    }

    pub fn change_key(&self, down: usize, key: Key) -> Edit {
        let reading = self.read();
        let note = reading.note(down)?;
        let mut loose = self.loosen();
        loose[down].event.step = key.step(true);
        if let Some(up) = note.up {
            loose[up].event.step = key.step(false);
        }
        self.settle_note(loose, down)
    }

    pub fn remove(&self, down: usize) -> Score {
        let reading = self.read();
        let Some(note) = reading.note(down) else { return self.clone() };
        let mut loose = self.loosen();
        loose.retain(|l| l.id != note.down && Some(l.id) != note.up);
        let score = self.settle(loose, 0).0.without_idle_rest();
        if note.held() { score.without_idle_wait() } else { score }
    }

    /// Remove one marked event.
    pub fn remove_mark(&self, event: usize) -> Score {
        let mut loose = self.loosen();
        if loose.get(event).is_some_and(|l| l.event.step == Step::WaitRelease) {
            // What came after the pause now follows on directly.
            let when = loose[event].when;
            for l in loose.iter_mut().filter(|l| l.when.phase > when.phase) {
                if l.when.phase == when.phase + 1 {
                    l.when.at += when.at;
                }
                l.when.phase -= 1;
            }
        }
        loose.retain(|l| l.id != event);
        self.settle(loose, 0).0.without_idle_rest()
    }

    /// The phase that new keys go in when nobody says: the last one, except that a macro that only
    /// holds keys until the button is let go gets its new keys while they are held.
    fn usual_phase(&self, moments: &[Moment]) -> usize {
        let last = moments.last().map_or(0, |m| m.phase);
        let only_releases = |phase: usize| {
            self.events.iter().zip(moments).filter(|(_, m)| m.phase == phase).all(|(e, m)| {
                m.at == 0 && Key::of(&e.step).is_some_and(|k| !k.1)
            })
        };
        match () {
            _ if self.events.last().is_some_and(|e| e.step == Step::WaitRelease) => last + 1,
            _ if last > 0 && only_releases(last) => last - 1,
            _ => last,
        }
    }

    /// Where something new goes: `after` the last event of the phase, or after a natural gap.
    /// The pause at the end counts as that gap and is used up.
    fn open_end(&self, phase: Option<usize>, after: Option<u32>) -> (Moment, Vec<u16>) {
        let moments = self.moments();
        let waits = self.events.iter().filter(|e| e.step == Step::WaitRelease).count();
        let phase = phase.unwrap_or_else(|| self.usual_phase(&moments)).min(waits);
        let there = self.events.iter().zip(&moments).filter(|(e, m)| m.phase == phase && e.step != Step::WaitRelease);
        let last = there.map(|(_, m)| m.at).max();
        let (rest, tail) = if phase == waits { (self.rest(), vec![]) } else { (0, self.tail.clone()) };
        let gap = after.unwrap_or(if last.is_some() { PAUSE } else { 0 }).max(rest);
        (Moment { phase, at: last.unwrap_or(0) + gap }, tail)
    }

    /// Put steps after everything else in their phase, each at so many milliseconds from there.
    pub fn insert(&self, steps: &[(Step, u32)], phase: Option<usize>, after: Option<u32>) -> (Score, usize) {
        let (from, tail) = self.open_end(phase, after);
        let mut loose = self.loosen();
        let first = loose.len();
        for (i, (step, at)) in steps.iter().enumerate() {
            let when = Moment { phase: from.phase, at: from.at + at };
            let event = Event { gap: vec![], step: step.clone() };
            loose.push(Loose { id: first + i, when, order: (first + i) as i32, event });
        }
        let (score, at) = self.settle(loose, first);
        (Score { tail, ..score }, at)
    }

    /// Append key presses, each `(key, down after, up after)` in milliseconds.
    pub fn append(&self, keys: &[(Key, u32, u32)], phase: Option<usize>) -> (Score, usize) {
        let steps: Vec<(Step, u32)> =
            keys.iter().flat_map(|(key, down, up)| [(key.step(true), *down), (key.step(false), *up)]).collect();
        self.insert(&steps, phase, None)
    }

    /// Add one press or release. This is how recording grows a macro.
    pub fn push(&self, key: Key, down: bool, after: Option<u32>, phase: Option<usize>) -> Score {
        self.insert(&[(key.step(down), 0)], phase, after).0
    }

    /// Everything that happens, with its time, for putting it into another macro. `None` if it
    /// waits for the button.
    pub fn timed_steps(&self) -> Option<Vec<(Step, u32)>> {
        let waits = self.events.iter().any(|e| e.step == Step::WaitRelease);
        (!waits).then(|| self.events.iter().zip(self.moments()).map(|(e, m)| (e.step.clone(), m.at)).collect())
    }

    /// Keys that are down at the end, last pressed first.
    pub fn still_down(&self) -> Vec<Key> {
        self.read().notes.iter().rev().filter(|n| n.up.is_none()).map(|n| n.key).collect()
    }

    /// The same events `beat` milliseconds apart, counting events at the same moment as one.
    pub fn evenly(&self, beat: u32) -> Score {
        let spread = !self.has_delays();
        let moments = self.moments();
        let mut loose = self.loosen();
        for (i, l) in loose.iter_mut().enumerate() {
            let phase = l.when.phase;
            let earlier = moments[..i].iter().enumerate().filter(|(_, m)| m.phase == phase);
            let mut seen: Vec<u32> =
                earlier.map(|(k, m)| if spread { k as u32 } else { m.at }).filter(|&t| spread || t < l.when.at).collect();
            seen.dedup();
            l.when.at = seen.len() as u32 * beat;
        }
        // A pause for the button does not take a beat of its own.
        for l in loose.iter_mut().filter(|l| l.event.step == Step::WaitRelease) {
            l.when.at = 0;
        }
        self.settle(loose, 0).0
    }

    /// The same events with no waiting at all, except for the button.
    pub fn instantly(&self) -> Score {
        let events = self.events.iter().map(|e| Event { gap: vec![], step: e.step.clone() });
        Score { events: events.collect(), tail: self.tail.clone() }
    }
}

/// A shortcut: the modifiers go down first and come up last.
pub fn chord(mods: u8, usage: u8) -> Vec<(Key, u32, u32)> {
    let held: Vec<u8> = (0..8).filter(|b| mods & 1 << b != 0).map(|b| keys::FIRST_MODIFIER + b).collect();
    let at = held.len() as u32 * 10;
    let modifiers = held.iter().enumerate().map(|(i, k)| (Key::Key(*k), i as u32 * 10, 2 * at + 50 - i as u32 * 10));
    modifiers.chain((usage != 0).then_some((Key::Key(usage), at, at + 50))).collect()
}

/// Open an app, a folder or a web address through Windows' Run box. Each key is down for `hold`.
pub fn launch(text: &str, hold: u32) -> Result<Vec<(Key, u32, u32)>, char> {
    let mut out = chord(keys::WIN, keys::typed('r').ok_or('r')?.0);
    // The box takes a moment to appear.
    let mut t = 470;
    for c in text.chars() {
        let (usage, shift) = keys::typed(c).ok_or(c)?;
        if shift {
            out.push((Key::Key(keys::FIRST_MODIFIER + 1), t, t + hold));
        }
        out.push((Key::Key(usage), t, t + hold));
        t += hold + 10;
    }
    let enter = keys::typed_enter();
    out.push((Key::Key(enter), t + 90, t + 130));
    Ok(out)
}

/// The key presses that type `text` on a US keyboard, or the first character that has none.
pub fn phrase(text: &str) -> Result<Vec<(Key, u32, u32)>, char> {
    let mut out = Vec::new();
    let mut t = 0;
    for c in text.chars() {
        let (usage, shift) = keys::typed(c).ok_or(c)?;
        if shift {
            out.push((Key::Key(keys::FIRST_MODIFIER + 1), t, t + 60));
            out.push((Key::Key(usage), t + 10, t + 50));
            t += 80;
        } else {
            out.push((Key::Key(usage), t, t + 40));
            t += 60;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Step::{Delay, Raw, WaitRelease};

    const CTRL: u8 = 0xe0;
    const SHIFT: u8 = 0xe1;
    const W: u8 = 0x1a;
    const A: u8 = 0x04;

    fn d(usage: u8) -> Step {
        Step::Key { usage, down: true }
    }

    fn u(usage: u8) -> Step {
        Step::Key { usage, down: false }
    }

    fn ctrl_w() -> Vec<Step> {
        vec![d(CTRL), Delay(50), d(W), Delay(50), u(W), Delay(50), u(CTRL)]
    }

    /// `(key, from, to)` of every note, as drawn.
    fn arches(score: &Score) -> Vec<(String, u32, u32)> {
        score.read().notes.iter().map(|n| (n.key.name(), n.a, n.b)).collect()
    }

    fn arch(name: &str, a: u32, b: u32) -> (String, u32, u32) {
        (name.into(), a, b)
    }

    #[test]
    fn any_list_of_steps_survives_unchanged() {
        // A little generator that favours the odd cases: zero and split delays, loose releases,
        // repeated presses, several waits, unknown bytes, trailing delays.
        let mut seed = 0x2545_f491u32;
        let mut random = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        for _ in 0..2000 {
            let steps: Vec<Step> = (0..random(14))
                .map(|_| match random(9) {
                    0 | 1 => d(A + random(3) as u8),
                    2 | 3 => u(A + random(3) as u8),
                    4 => Delay([0, 1, 50, 65535][random(4) as usize]),
                    5 => WaitRelease,
                    6 => Raw(vec![0x0a + random(3) as u8]),
                    7 => Step::Mouse { buttons: 1, down: random(2) == 0 },
                    _ => Step::Media { usage: 0xcd, down: random(2) == 0 },
                })
                .collect();
            let score = Score::from_steps(&steps);
            assert_eq!(score.steps(), steps);
            // Reading must cope with anything, and account for every event.
            let r = score.read();
            let paired = r.notes.iter().map(|n| 1 + usize::from(n.up.is_some())).sum::<usize>();
            let quiet_waits = r.starts.len() - 1 - r.marks.iter().filter(|m| m.what == Oddity::Wait).count();
            assert_eq!(paired + r.marks.len() + quiet_waits, score.events.len());
            // Putting everything back where it was changes nothing either.
            assert_eq!(score.settle(score.loosen(), 0).0, score);
            for n in &r.notes {
                if let Some((same, down)) = score.drag(n.down, Part::Whole, 0) {
                    assert_eq!((same.steps(), down), (steps.clone(), n.down));
                }
            }
        }
    }

    #[test]
    fn a_chord_reads_as_nested_arches() {
        let r = Score::from_steps(&ctrl_w()).read();
        assert_eq!(arches(&Score::from_steps(&ctrl_w())), [arch("Ctrl", 0, 150), arch("W", 50, 100)]);
        assert_eq!(r.levels(), [2, 1]);
        assert_eq!(r.end, 150);
        assert!(r.marks.is_empty());
        let times: Vec<String> = r.times().into_iter().map(|t| t.1).collect();
        assert_eq!(times, ["0", "50", "100", "150 ms"]);
    }

    #[test]
    fn dragging_moves_only_what_was_grabbed() {
        let s = Score::from_steps(&ctrl_w());
        let (moved, _) = s.drag(1, Part::Whole, 20).unwrap();
        assert_eq!(moved.steps(), [d(CTRL), Delay(70), d(W), Delay(50), u(W), Delay(30), u(CTRL)]);
        let (longer, _) = s.drag(1, Part::Release, 100).unwrap();
        assert_eq!(arches(&longer), [arch("Ctrl", 0, 150), arch("W", 50, 200)]);
        // A foot stops just before the other one, and at the start of the macro.
        assert_eq!(arches(&s.drag(1, Part::Press, 500).unwrap().0)[1], arch("W", 95, 100));
        assert_eq!(arches(&s.drag(1, Part::Release, -500).unwrap().0)[1], arch("W", 50, 55));
        // Going past another key swaps the order, and the note is found again.
        let (early, down) = s.drag(0, Part::Press, 80).unwrap();
        assert_eq!((down, early.read().note(down).unwrap().key), (1, Key::Key(CTRL)));
    }

    #[test]
    fn typed_times() {
        let s = Score::from_steps(&ctrl_w());
        assert_eq!(arches(&s.press_at(1, 300).unwrap().0)[1], arch("W", 300, 350));
        assert_eq!(arches(&s.release_at(1, 120).unwrap().0)[1], arch("W", 50, 120));
        assert!(s.release_at(1, 50).is_none());
    }

    #[test]
    fn holding_until_the_button_is_let_go() {
        let shift = Score::from_steps(&[d(SHIFT), WaitRelease, u(SHIFT)]);
        let r = shift.read();
        assert_eq!((r.notes[0].a, r.notes[0].b, r.notes[0].held()), (0, 100, true));
        assert!(r.marks.is_empty());
        assert_eq!(r.times()[1].1, "when you let go");
        assert_eq!(shift.time(0).unwrap().0.steps(), [d(SHIFT), Delay(100), u(SHIFT)]);

        let s = Score::from_steps(&ctrl_w());
        let (one, _) = s.hold(0).unwrap();
        assert_eq!(one.steps(), [d(CTRL), Delay(50), d(W), Delay(50), u(W), WaitRelease, u(CTRL)]);
        let (both, down) = one.hold(1).unwrap();
        assert_eq!(both.steps(), [d(CTRL), Delay(50), d(W), WaitRelease, u(W), u(CTRL)]);
        assert_eq!(down, 1);
        // Taking them back one by one drops the pause with the last.
        let back = both.time(1).unwrap().0.time(0).unwrap().0;
        assert_eq!(back.steps(), [d(CTRL), Delay(50), d(W), Delay(100), u(W), u(CTRL)]);
        assert_eq!(one.remove(0).steps(), [Delay(50), d(W), Delay(50), u(W)]);
    }

    #[test]
    fn keys_added_to_a_held_key_go_inside_it() {
        let held = Score::from_steps(&[d(SHIFT), WaitRelease, u(SHIFT)]);
        let (more, down) = held.append(&[(Key::Key(A), 0, 50)], None);
        assert_eq!(more.steps(), [d(SHIFT), Delay(40), d(A), Delay(50), u(A), WaitRelease, u(SHIFT)]);
        assert_eq!(down, 1);
        let (first, _) = Score::default().append(&[(Key::Key(A), 0, 50)], None);
        assert_eq!(first.steps(), [d(A), Delay(50), u(A)]);
        let (after, _) = Score::from_steps(&ctrl_w()).append(&[(Key::Key(A), 0, 50)], None);
        assert_eq!(arches(&after)[2], arch("A", 190, 240));
    }

    #[test]
    fn keys_after_the_pause_can_be_dragged_in_front_of_it() {
        let s = Score::from_steps(&[d(SHIFT), WaitRelease, u(SHIFT), Delay(20), d(A), Delay(30), u(A)]);
        assert_eq!(arches(&s), [arch("Shift", 0, 100), arch("A", 120, 150)]);
        assert_eq!(s.read().times()[2].1, "+20");
        let (before, _) = s.drag(3, Part::Whole, -60).unwrap();
        assert_eq!(before.steps(), [d(SHIFT), Delay(60), d(A), Delay(30), u(A), WaitRelease, u(SHIFT)]);
    }

    #[test]
    fn what_arches_cannot_show_is_marked_and_kept() {
        let odd = vec![
            d(A), Delay(10), Raw(vec![0x05]), Delay(10), d(A), u(W), WaitRelease, Delay(5), Delay(6), d(CTRL),
        ];
        let s = Score::from_steps(&odd);
        let r = s.read();
        let marks: Vec<Oddity> = r.marks.iter().map(|m| m.what.clone()).collect();
        let key = Key::Key;
        assert_eq!(
            marks,
            [Oddity::Unknown(vec![5]), Oddity::PressedAgain(key(A)), Oddity::ReleasedAlone(key(W)), Oddity::Wait]
        );
        assert!(r.notes.iter().all(|n| n.up.is_none() && n.b == r.end));
        assert_eq!(s.still_down(), [key(CTRL), key(A)]);
        // Editing one key leaves the rest alone, down to the split delay.
        let steps = s.time(0).unwrap().0.steps();
        assert!(steps.contains(&Raw(vec![0x05])));
        assert!(steps.windows(2).any(|w| w == [Delay(5), Delay(6)]));
        // A pause that nothing depends on stays until it is removed by hand.
        let wait = r.marks[3].event;
        assert_eq!(s.remove_mark(wait).steps().iter().filter(|s| **s == WaitRelease).count(), 0);
        assert!(s.remove(0).steps().contains(&WaitRelease));
    }

    #[test]
    fn edits_that_tangle_a_key_with_itself_are_refused() {
        let s = Score::from_steps(&[d(A), Delay(50), u(A), Delay(50), d(A), Delay(50), u(A)]);
        assert!(s.drag(0, Part::Release, 60).is_none());
        assert!(s.drag(0, Part::Release, 40).is_some());
        let s = Score::from_steps(&ctrl_w());
        assert!(s.change_key(1, Key::Key(CTRL)).is_none());
        assert_eq!(arches(&s.change_key(1, Key::Mouse(1)).unwrap().0)[1].0, "Left click");
    }

    #[test]
    fn even_and_instant_timing() {
        let uneven = Score::from_steps(&[
            d(CTRL), Delay(7), d(W), Delay(300), u(W), u(CTRL), WaitRelease, Delay(9), d(A), Delay(3), u(A), Delay(20),
        ]);
        let even = uneven.evenly(BEAT).steps();
        assert_eq!(
            even,
            [d(CTRL), Delay(50), d(W), Delay(50), u(W), u(CTRL), WaitRelease, d(A), Delay(50), u(A), Delay(20)]
        );
        let fast = uneven.instantly();
        assert_eq!(fast.steps(), [d(CTRL), d(W), u(W), u(CTRL), WaitRelease, d(A), u(A), Delay(20)]);
        assert!(fast.is_instant() && !uneven.is_instant());
        assert!(!Score::from_steps(&[d(SHIFT), WaitRelease, u(SHIFT)]).is_instant());
        // Without any timing to go by, every event gets its own beat.
        assert_eq!(arches(&fast.evenly(20))[0], arch("Ctrl", 0, 60));
    }

    #[test]
    fn long_gaps_are_split_and_recording_appends() {
        let s = Score::default().push(Key::Key(A), true, None, None).push(Key::Key(A), false, Some(70_000), None);
        assert_eq!(s.steps(), [d(A), Delay(65535), Delay(4465), u(A)]);
    }

    #[test]
    fn phrases_become_key_presses() {
        let (s, _) = Score::default().append(&phrase("aA?").unwrap(), None);
        assert_eq!(
            arches(&s),
            [arch("A", 0, 40), arch("Shift", 60, 120), arch("A", 70, 110), arch("Shift", 140, 200), arch("/", 150, 190)]
        );
        assert_eq!(phrase("na\u{ef}ve"), Err('\u{ef}'));
    }

    #[test]
    fn a_second_part_plays_when_the_button_is_let_go() {
        let one = Score::from_steps(&[d(A), Delay(30), u(A)]);
        assert!(!one.is_sequence());
        let two = one.split();
        assert!(two.is_sequence());
        assert_eq!(two.split(), two);
        let w = [(Key::Key(W), 0, 50)];
        let both = two.append(&w, Some(1)).0;
        assert_eq!(both.steps(), [d(A), Delay(30), u(A), WaitRelease, d(W), Delay(50), u(W)]);
        // The first part can still grow.
        let first = both.append(&w, Some(0)).0;
        assert_eq!(first.steps()[..7], [d(A), Delay(30), u(A), Delay(40), d(W), Delay(50), u(W)]);
        assert_eq!(first.steps()[7..], [WaitRelease, d(W), Delay(50), u(W)]);
        assert_eq!(both.joined().steps(), [d(A), Delay(30), u(A), d(W), Delay(50), u(W)]);
        // Holding a key until the button is let go is not a second part.
        assert!(!Score::from_steps(&[d(SHIFT), WaitRelease, u(SHIFT)]).is_sequence());
    }

    #[test]
    fn a_pause_at_the_end_is_kept_until_something_follows_it() {
        let s = Score::from_steps(&[d(A), Delay(30), u(A)]).with_rest(200);
        assert_eq!(s.steps().last(), Some(&Delay(200)));
        let r = s.read();
        assert_eq!((r.end, r.stop()), (30, 230));
        assert_eq!(r.times().last().unwrap().1, "230 ms");
        let more = s.append(&[(Key::Key(W), 0, 50)], None).0;
        assert_eq!(more.steps(), [d(A), Delay(30), u(A), Delay(200), d(W), Delay(50), u(W)]);
        assert_eq!(s.remove(0).steps(), []);
    }

    #[test]
    fn scrolling_is_a_moment_that_can_be_moved() {
        let up = Step::scroll(false, 1);
        let (s, at) = Score::from_steps(&[d(A), Delay(30), u(A)]).insert(&[(up.clone(), 0)], None, None);
        assert_eq!((s.steps().last(), at), (Some(&up), 2));
        assert_eq!(s.read().marks[0].what.describe(), "Scroll up");
        let (s, at) = s.drag(2, Part::Whole, -60).unwrap();
        assert_eq!((s.steps(), at), (vec![d(A), Delay(10), up, Delay(20), u(A)], 1));
        assert_eq!(scroll_name((true, -3)), "Scroll left by 3");
    }

    #[test]
    fn shortcuts_and_apps_become_key_presses() {
        let s = Score::default().append(&chord(keys::CTRL | keys::SHIFT, 0x17), None).0;
        assert_eq!(arches(&s), [arch("Ctrl", 0, 90), arch("Shift", 10, 80), arch("T", 20, 70)]);
        let s = Score::default().append(&launch("vlc", 10).unwrap(), None).0;
        assert_eq!(s.read().notes.iter().map(|n| n.key.name()).collect::<Vec<_>>(), ["Win", "R", "V", "L", "C", "Enter"]);
        assert!(s.read().marks.is_empty());
        // With no time between down and up it takes less room, but every key still comes up.
        let tight = Score::default().append(&launch("a:B", 0).unwrap(), None).0;
        assert!(tight.read().marks.is_empty() && tight.still_down().is_empty());
        assert_eq!(launch("\u{fc}", 10), Err('\u{fc}'));
    }
}

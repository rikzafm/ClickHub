//! The keyboard's two pages: what its keys do, and how it shines. Both are about one drawing.

use super::deck::{self, CAPS, Cap, Drawing, HIGH, LIGHT_KEY, WIDE, cap};
use super::field::Look;
use super::motion;
use super::mouse::Pose;
use super::parts::{Flow, announced, at, chosen, click, link};
use super::pen::{filled, stroked, through};
use super::text::{Type, Under, fit, width, words};
use super::theme::*;
use super::glow::can_paint;
use super::{Curve, Device, Disc, Drag, FieldKey, Page, View};
use crate::keyboard::{Effect, FN};
use crate::keys;
use crate::onboard::{Binding, MacroId};
use crate::remap::Does;
use crate::state::{self, Advice};
use gpui::{
    AnyElement, Context, FillRule, KeyDownEvent, MouseButton, Role, Window, canvas, div, prelude::*, px, solid_background,
};

const STILL: Pose = Pose { x: 0.0, y: 0.0, degrees: 0.0, scale: 1.0 };
/// How many labels can stand above each other.
const FLOORS: usize = 4;
const FLOOR: f32 = 34.0;

/// A changed key's label, and its line.
struct Tag {
    key: u8,
    text: String,
    left: f32,
    top: f32,
    /// From the spot on the key, over the keyboard's edge, to the label.
    line: [f32; 4],
}

fn can_change(cap: &Cap) -> bool {
    !matches!(cap.usage, FN | LIGHT_KEY)
}

/// The key that an arrow key leads to.
fn neighbour(from: &Cap, way: &str) -> Option<&'static Cap> {
    let (dx, dy) = match way {
        "left" => (-1.0, 0.0),
        "right" => (1.0, 0.0),
        "up" => (0.0, -1.0),
        "down" => (0.0, 1.0),
        _ => return None,
    };
    let middle = |c: &Cap| (c.x + c.w / 2.0, c.y + c.h / 2.0);
    let (x, y) = middle(from);
    let far = |c: &Cap| {
        let (cx, cy) = middle(c);
        let (along, across) = ((cx - x) * dx + (cy - y) * dy, ((cx - x) * dy).abs() + ((cy - y) * dx).abs());
        (along > 8.0).then_some(along + 3.0 * across)
    };
    let all = CAPS.iter().filter(|c| can_change(c)).filter_map(|c| Some((c, far(c)?)));
    all.min_by(|a, b| a.1.total_cmp(&b.1)).map(|c| c.0)
}

impl View {
    // ------------------------------------------------------------ the drawing

    /// Where the keyboard belongs on this page.
    pub(super) fn deck_pose(&self, w: f32, h: f32) -> Pose {
        let pose = |x, y, scale| Pose { x, y, degrees: 0.0, scale };
        let across = (w - 266.0) / WIDE;
        if self.disc_open && self.disc == Some(Disc::Glow) {
            // All of it stays in sight next to the disc, to see what is being chosen.
            let room = w - 460.0 - 74.0;
            let s = (room / WIDE).min((h - 360.0) / HIGH).clamp(0.5, 1.6);
            return pose(36.0 + (room - WIDE * s) / 2.0, h / 2.0 - 16.0 - HIGH * s / 2.0, s);
        }
        let s = across.min((h - 360.0) / HIGH).clamp(0.6, 1.6);
        let y = h / 2.0 + 9.0 - HIGH * s / 2.0;
        let x = match self.disc {
            // The key being changed comes to the middle of what the disc leaves free.
            Some(Disc::Key(key)) if self.disc_open => {
                let middle = cap(key).map_or(WIDE / 2.0, |c| c.x + c.w / 2.0);
                let (a, b) = (w - 480.0 - WIDE * s, 56.0_f32);
                ((w - 460.0) / 2.0 - middle * s).clamp(a.min(b), a.max(b))
            }
            _ => (w - WIDE * s) / 2.0,
        };
        pose(x, y, s)
    }

    pub(super) fn deck_pose_now(&mut self, w: f32, h: f32) -> Pose {
        let to = self.deck_pose(w, h);
        let mut glide = |name: &str, to: f32| self.motion.to(name, to, 0.65, motion::GLIDE);
        let (x, y, scale) = (glide("deck x", to.x), glide("deck y", to.y), glide("deck size", to.scale));
        // The devices stand next to each other, and the window goes from one to the next.
        Pose { x: x + Device::Keyboard as usize as f32 * w - self.desk, y, degrees: 0.0, scale }
    }

    pub(super) fn deck_color(&self) -> gpui::Hsla {
        if self.page == Page::Glow { self.glow_color() } else { profile_color(self.board.current()) }
    }

    pub(super) fn deck_moves(&self) -> bool {
        self.page == Page::Glow && self.deck_look().effect.moves()
    }

    /// The keyboard, as long as any of it can be seen, and the lines to its labels.
    pub(super) fn deck_drawing(&mut self, w: f32, h: f32, window: &mut Window) -> Option<AnyElement> {
        let pose = self.deck_pose_now(w, h);
        if pose.x > w + 40.0 || pose.x + WIDE * pose.scale < -40.0 {
            return None;
        }
        let page = if self.device == Device::Keyboard { self.page_color() } else { self.deck_color() };
        let ink = rgb(INK);
        let glowing = self.device == Device::Keyboard && self.page == Page::Glow;
        let look = glowing.then(|| (self.deck_look(), self.seconds()));
        let chosen = match self.disc {
            Some(Disc::Key(key)) if self.disc_open => Some(key),
            _ => None,
        };
        let marked = [chosen, self.hovered_key];
        let lines: Vec<[f32; 4]> = match self.page {
            Page::Keys => self.tags(pose, w, window).into_iter().map(|t| t.line).collect(),
            _ => vec![],
        };
        let drawing = canvas(
            |_, _, _| (),
            move |_, _, window, cx| {
                let look = look.as_ref().map(|(look, now)| (look, *now));
                deck::paint(window, &Drawing { pose, page, look, marked }, cx);
                for [x, spot, edge, end] in lines {
                    let line = |from: f32, to: f32| stroked(&through([(x, from), (x, to)], false), &STILL, 1.6, false);
                    let dot = filled(&super::pen::circle(x, spot, 4.7), &STILL, FillRule::NonZero);
                    for (path, color) in [(line(end, edge), ink), (line(edge, spot), page), (dot, page)] {
                        if let Some(path) = path {
                            window.paint_path(path, solid_background(color));
                        }
                    }
                }
            },
        );
        Some(drawing.absolute().size_full().into_any_element())
    }

    pub(super) fn keys_backdrop(&mut self, w: f32, h: f32) -> Vec<AnyElement> {
        let x = if self.disc_open { (w - 460.0) / 2.0 } else { w / 2.0 };
        let x = self.motion.to("deck halo", x, 0.65, motion::GLIDE);
        vec![super::round(x, h / 2.0, h * 0.92, rgba(0xffffff, 0.17)).into_any_element()]
    }

    // ------------------------------------------------------------ what the keys do

    /// What a changed key does, in words.
    pub(super) fn does_name(&self, does: &Does) -> String {
        match does {
            Does::Key { mods, usage } => match state::preset(*mods, *usage) {
                Some(name) => name.into(),
                None => keys::shortcut_name(*mods, *usage),
            },
            Does::Mouse(button) => crate::onboard::mouse_name(*button),
            Does::Media(usage) => keys::media_name(*usage),
            Does::Macro(name) => name.clone(),
            Does::Turn(turn) => turn.name().into(),
            Does::Nothing => "Nothing".into(),
        }
    }

    /// The same as the mouse would call it, to share its list of actions.
    pub(super) fn key_action(&self, key: u8) -> Option<Binding> {
        Some(match self.board.does(key)? {
            Does::Key { mods, usage } => Binding::Key { mods: *mods, usage: *usage },
            Does::Mouse(button) => Binding::Mouse(*button),
            Does::Media(usage) => Binding::Media(*usage),
            Does::Macro(_) => Binding::Macro(self.board.macro_of(key)?),
            Does::Nothing => Binding::Disabled,
            // Nothing the mouse has a word for.
            Does::Turn(_) => Binding::Raw([0; 4]),
        })
    }

    pub fn change_key(&mut self, key: u8, action: Option<Binding>) {
        let macro_ = |id: MacroId| (Some(Does::Macro(self.state.sheet(id).name.clone())), Some(id));
        let (does, link) = match action {
            None => (None, None),
            Some(Binding::Key { mods: 0, usage: 0 } | Binding::Disabled) => (Some(Does::Nothing), None),
            Some(Binding::Key { mods, usage }) => (Some(Does::Key { mods, usage }), None),
            Some(Binding::Mouse(button)) => (Some(Does::Mouse(button)), None),
            Some(Binding::Media(usage)) => (Some(Does::Media(usage)), None),
            Some(Binding::Macro(id)) => macro_(id),
            // Only the mouse can do these.
            Some(Binding::Function(_) | Binding::Raw(_)) => return,
        };
        self.board.change(key, does, link);
    }

    pub fn choose_key(&mut self, key: u8) {
        self.stop_recording();
        if self.disc_open && self.disc == Some(Disc::Key(key)) {
            return self.close_disc();
        }
        self.open_actions(Disc::Key(key));
    }

    /// The labels of changed keys: those of the upper three rows above the keyboard, the others
    /// below it, each as near as there is room.
    fn tags(&self, pose: Pose, w: f32, window: &Window) -> Vec<Tag> {
        let kind = Type::new(19.0, HEAVY);
        let mut out = Vec::new();
        // The disc covers what is beyond this.
        let end_of_room = if self.disc_open { w - 474.0 } else { w - 18.0 };
        for up in [true, false] {
            let mut changed: Vec<(&Cap, String)> = self
                .board
                .changes()
                .filter_map(|(key, does)| Some((cap(key).filter(|c| (c.row() < 3) == up)?, self.does_name(does))))
                .collect();
            changed.sort_by(|a, b| b.0.x.total_cmp(&a.0.x).then(a.0.y.total_cmp(&b.0.y)));
            // How far to the left each floor is taken.
            let mut taken = [f32::MAX; FLOORS];
            for (cap, text) in changed {
                let text = fit(window, &text, kind, 210.0);
                let wide = width(window, &text, kind);
                let side = if cap.w > cap.h || cap.w > 53.0 { 11.0 } else { cap.w / 2.0 + 15.0 };
                let (x, spot) = pose.at(cap.x + side, cap.y + if up { 31.0 } else { 29.0 });
                if x > end_of_room {
                    continue;
                }
                let left = (x - 1.0).min(end_of_room - wide);
                let Some(floor) = taken.iter().position(|t| left + wide + 14.0 <= *t) else { continue };
                taken[floor] = left;
                let edge = if up { pose.y } else { pose.y + HIGH * pose.scale };
                let (end, top) = if up {
                    let end = edge - 30.0 - floor as f32 * FLOOR;
                    (end, end - 25.0)
                } else {
                    let end = edge + 30.0 + floor as f32 * FLOOR;
                    (end, end + 1.0)
                };
                out.push(Tag { key: cap.usage, text, left, top, line: [x, spot, edge, end] });
            }
        }
        out
    }

    /// Something to press on every key. Tab stops at one of them, and the arrow keys go on.
    pub(super) fn key_buttons(&mut self, pose: Pose, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let glowing = self.page == Page::Glow;
        let mut out = Vec::new();
        for cap in CAPS.iter() {
            let place = can_paint(cap);
            if if glowing { place.is_none() } else { !can_change(cap) } {
                continue;
            }
            let (key, name) = (cap.usage, deck::name(cap.usage));
            let id = format!("key {key}");
            let first = key == 0x29;
            self.handles.entry(id.clone().into()).or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(first));
            let label = match (place, self.board.does(key)) {
                (Some(place), _) if glowing => format!("{name}, {}", hex_text(self.board.look().key(place))),
                (_, Some(does)) => format!("{name}: {}", self.does_name(does)),
                _ => name,
            };
            let (x, y) = pose.at(cap.x, cap.y);
            let color = self.front();
            let button = self
                .press(id, label, color, window, cx)
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(cap.w * pose.scale))
                .h(px(cap.h * pose.scale))
                .on_hover(cx.listener(move |v, on: &bool, _, cx| {
                    if *on {
                        v.hovered_key = Some(key);
                    } else if v.hovered_key == Some(key) {
                        v.hovered_key = None;
                    }
                    cx.notify();
                }))
                .on_key_down(cx.listener(move |v, e: &KeyDownEvent, window, cx| {
                    let to = deck::cap(key).and_then(|c| neighbour(c, &e.keystroke.key));
                    if let Some(handle) = to.and_then(|c| v.handles.get(format!("key {}", c.usage).as_str())) {
                        window.focus(handle, cx);
                        cx.notify();
                    }
                }));
            let button = match place {
                Some(place) if glowing => button
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, _, _, cx| {
                            v.drag = Some(Drag::Paint);
                            v.paint_key(place);
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |v, _, _, cx| {
                            v.board.paint = v.board.look().key(place);
                            cx.notify();
                        }),
                    )
                    .on_click(click(cx, move |v, _, _| v.paint_key(place))),
                _ => {
                    let on = self.disc_open && self.disc == Some(Disc::Key(key));
                    chosen(button, on).on_click(click(cx, move |v, _, _| v.choose_key(key)))
                }
            };
            out.push(button.into_any_element());
        }
        out
    }

    pub(super) fn keys_page(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let pose = self.deck_pose_now(w, h);
        let ink = rgb(INK);
        let mut out = self.key_buttons(pose, window, cx);
        let open = match self.disc {
            Some(Disc::Key(key)) if self.disc_open => Some(key),
            _ => None,
        };
        for tag in self.tags(pose, w, window) {
            let on = open == Some(tag.key);
            let empty = matches!(self.key_action(tag.key), Some(Binding::Macro(id)) if self.state.macro_is_empty(id));
            let key = tag.key;
            let label = self
                .press(format!("tag {key}"), format!("{} is {}", deck::name(key), tag.text), ink, window, cx)
                .absolute()
                .left(px(tag.left))
                .top(px(tag.top))
                .opacity(if open.is_some() && !on { 0.74 } else { 1.0 })
                .hover(|s| s.opacity(1.0))
                .child(words(tag.text, Type::new(19.0, HEAVY).line(24.0), ink).under(match () {
                    _ if on => Under::Straight(3.0),
                    _ if empty => Under::Wavy,
                    _ => Under::Nothing,
                }))
                .on_click(click(cx, move |v, _, _| v.choose_key(key)));
            out.push(label.into_any_element());
        }
        out
    }

    /// The one thing to say at the bottom left.
    pub(super) fn deck_advice(&self) -> Advice {
        let say = |text: &str| Advice { text: text.into(), short: text.into(), ..Default::default() };
        if let Some(notice) = self.board.notice() {
            return say(notice);
        }
        if self.page == Page::Glow {
            return match () {
                _ if self.board.is_here() == Some(false) => say("Plug in the keyboard’s cable to change its lights."),
                _ if self.board.look().effect == Effect::PerKey => say("Click or drag over keys to paint them. A right-click takes a key’s color."),
                _ => say("Kept in the keyboard. ClickHub cannot see what its light key does.\nFn + Z + J resets the keyboard."),
            };
        }
        let count = self.board.changes().count();
        match count {
            0 => say("Click a key to change what it does."),
            _ if !self.state.settings().tray => say("Changed keys only work while ClickHub stays in the tray, which is off in Settings."),
            1 => say("1 key changed. This works while ClickHub is in the tray."),
            _ => say(&format!("{count} keys changed. This works while ClickHub is in the tray.")),
        }
    }

    /// The disc for one of the keyboard's profiles.
    pub(super) fn deck_profile(&mut self, curve: Curve, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (cream, page) = (rgb(CREAM), self.page_color());
        let id = self.board.current();
        let name = self.board.name_of(id);
        let mut out: Vec<AnyElement> = Vec::new();
        let left = curve.at(96.0, 46.0);
        let mut look = Look::new("Profile name", Type::new(38.0, HEAVY).tight(-0.02).line(41.8), cream);
        (look.stretch, look.limit) = (true, 40);
        let field = self.field(FieldKey::DeckProfileName(id), &name, look, window, cx);
        out.push(at(left, 84.0).right(px(30.0)).border_b_2().border_color(cream).child(field).into_any_element());

        // What is in it, and where that is set.
        let light = self.board.look();
        let shade = match light.effect {
            Effect::Off => "no light".into(),
            Effect::PerKey => "its own color for each key".into(),
            effect => match light.one_color() {
                Some(color) => format!("{} in {}", effect.name(), hex_text(color)),
                None => format!("{} in all colors", effect.name()),
            },
        };
        let keys = match self.board.changes().count() {
            0 => "No key changed".into(),
            1 => "1 key changed".into(),
            n => format!("{n} keys changed"),
        };
        let big = Type::new(27.0, HEAVY);
        for (i, (text, to, go)) in [(keys, "Change keys", Page::Keys), (shade, "Change lights", Page::Glow)].into_iter().enumerate() {
            let y = 178.0 + 96.0 * i as f32;
            let left = curve.at(y + 30.0, 46.0);
            let mut first = text.chars();
            let text = first.next().map_or(String::new(), |c| c.to_uppercase().collect::<String>() + first.as_str());
            let shown = fit(window, &text, big, super::DISC - left - 30.0);
            let id = if i == 0 { "profile keys" } else { "profile lights" };
            let go_there = self.quiet(to, Type::new(18.0, BOLD), page, false, window, cx).py(px(6.0));
            out.push(
                at(left, y)
                    .child(announced(id, &text, words(shown, big, cream)))
                    .child(div().flex().child(go_there.on_click(click(cx, move |v, _, _| v.show_page(go)))))
                    .into_any_element(),
            );
        }
        let y = 382.0;
        let left = curve.at(y + 30.0, 46.0);
        let about = "Apps can switch profiles, in Settings. So can a key: click it, and look under Keyboard lights.";
        let kind = Type::new(17.0, MEDIUM);
        let lines = super::parts::paragraph(about, kind, cream.alpha(0.8), super::DISC - left - 40.0, false, window);
        out.push(at(left, y).child(announced("about turning", about, lines)).into_any_element());

        let asking = self.asking.map(|asking| match asking {
            super::Asking::Reset => super::profile::Question {
                text: "Its keys become themselves again, and its light solid white.".into(),
                yes: "Yes, reset it",
                act: |v| v.board.reset_profile(),
            },
            super::Asking::Delete => super::profile::Question {
                text: format!("{name} is gone for good. Its macros stay."),
                yes: "Yes, delete it",
                act: |v| {
                    let gone = v.board.current();
                    v.board.delete_profile();
                    v.state.forget_keyboard_profile(gone);
                },
            },
        });
        let copy = self.board.can_add_profile();
        let delete = self.board.can_delete_profile();
        out.push(self.last_choices(curve, h, asking, copy.then_some(|v| v.board.copy_profile()), delete, window, cx));
        out
    }

    // ------------------------------------------------------------ going from one device to another

    /// The devices, over the names of their pages. They stand still while the devices go by.
    pub(super) fn devices(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let color = self.front();
        let mut row = at(40.0, 10.0).id("devices").role(Role::TabList).aria_label("Devices").flex().gap(px(24.0));
        for device in Device::ALL {
            let on = self.device == device;
            let kind = Type::new(29.0, if on { HEAVY } else { MEDIUM }).tight(-0.01).line(36.0);
            let word = self.quiet(device.name(), kind, color, on, window, cx).role(Role::Tab).aria_selected(on);
            row = row.child(word.on_click(click(cx, move |v, _, _| v.go_to(device))));
        }
        row.into_any_element()
    }

    /// A link to the devices that are there, for when the mouse is not.
    pub(super) fn others(&mut self, color: gpui::Hsla, kind: Type, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let heavy = Type { weight: HEAVY, ..kind };
        let mut flow = Flow::new(kind, color, window);
        for (i, (device, text)) in [(Device::Keyboard, "Your keyboard"), (Device::Pc, "Your PC")].into_iter().enumerate() {
            let button = self.press(format!("offline {text}"), text, color, window, cx).child(link(text, heavy, color));
            let button = button.on_click(click(cx, move |v, _, _| v.go_to(device)));
            if i > 0 {
                flow = flow.text(" and ", window);
            }
            flow = flow.item(button, width(window, text, heavy));
        }
        flow.text(" are here meanwhile.", window).stack(660.0, false, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_keys_go_over_the_whole_keyboard() {
        let to = |from: u8, way| neighbour(cap(from).unwrap(), way).map(|c| c.usage);
        assert_eq!([to(0x04, "right"), to(0x04, "left"), to(0x04, "up"), to(0x2c, "right")], [Some(0x16), Some(0x39), Some(0x14), Some(0xe6)]);
        assert_eq!((to(0x29, "left"), to(0x29, "up"), to(0x04, "a")), (None, None, None));
        // From anywhere, any key can be reached.
        let mut seen = vec![0x29];
        let mut next = 0;
        while let Some(key) = seen.get(next).copied() {
            next += 1;
            for way in ["left", "right", "up", "down"] {
                if let Some(key) = to(key, way).filter(|k| !seen.contains(k)) {
                    seen.push(key);
                }
            }
        }
        assert_eq!(seen.len(), 98);
    }
}

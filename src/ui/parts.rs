//! The pieces every page is made of: quiet words, round buttons, and text that wraps.

use super::text::{self, Type, words};
use super::{View, motion};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Hsla, MouseButton, Role, ScrollHandle, SharedString, Stateful,
    Window, div, prelude::*, px,
};

pub fn at(x: f32, y: f32) -> Div {
    div().absolute().left(px(x)).top(px(y))
}

/// The state of something that is one of a few, for screen readers.
pub fn chosen<E: StatefulInteractiveElement>(e: E, on: bool) -> E {
    e.role(Role::RadioButton).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
}

/// A click handler that redraws the window.
pub fn click(
    cx: &mut Context<View>,
    f: impl Fn(&mut View, &mut Window, &mut Context<View>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |v, _, window, cx| {
        f(v, window, cx);
        cx.notify();
    })
}

impl View {
    /// Something to press, also with the keyboard. `color` is that of its focus ring.
    pub fn press(
        &mut self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        color: Hsla,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, label): (_, SharedString) = (id.into(), label.into());
        let handle = self
            .handles
            .entry(id.clone())
            .or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
            .clone();
        let ring = handle.is_focused(window) && window.last_input_was_keyboard();
        div()
            .id(id)
            .role(Role::Button)
            .debug_selector(|| label.to_string())
            .aria_label(label)
            .track_focus(&handle)
            .cursor_pointer()
            .when(ring, |d| {
                let ring = div().absolute().inset(px(-6.0)).rounded(px(14.0)).border_color(color);
                d.child(ring.border_3())
            })
    }

    /// A word that steps back until it is pointed at or chosen.
    pub fn quiet(
        &mut self,
        text: &str,
        kind: Type,
        color: Hsla,
        on: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.press(text.to_owned(), text.to_owned(), color, window, cx)
            .opacity(if on { 1.0 } else { 0.74 })
            .hover(|s| s.opacity(1.0))
            .child(words(text.to_owned(), kind, color))
    }

    /// A round button around a centre point. It grows a little when pointed at; the second value
    /// is by how much, for its contents.
    #[allow(clippy::too_many_arguments)]
    pub fn bubble(
        &mut self,
        id: &str,
        label: impl Into<SharedString>,
        (x, y): (f32, f32),
        diameter: f32,
        fill: Hsla,
        ring: Hsla,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, f32) {
        let target = match (&self.pressed, &self.pointed) {
            (Some(p), _) if p == id => 0.96,
            (_, Some(p)) if p == id => 1.07,
            _ => 1.0,
        };
        let grown = self.motion.to(format!("grow {id}"), target, 0.2, motion::BOUNCE);
        let d = diameter * grown;
        let (over, down) = (SharedString::from(id.to_owned()), SharedString::from(id.to_owned()));
        let button = self
            .press(id.to_owned(), label, ring, window, cx)
            .absolute()
            .left(px(x - d / 2.0))
            .top(px(y - d / 2.0))
            .size(px(d))
            .rounded(px(d / 2.0))
            .bg(fill)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .on_hover(cx.listener(move |v, on: &bool, _, cx| {
                if *on {
                    v.pointed = Some(over.clone());
                } else if v.pointed.as_ref() == Some(&over) {
                    v.pointed = None;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, _, cx| {
                    v.pressed = Some(down.clone());
                    cx.notify();
                }),
            );
        (button, grown)
    }
}

enum Piece {
    Word(String),
    Item(AnyElement),
    Break,
}

/// Text with controls in it, broken into lines the way a browser would.
pub struct Flow {
    kind: Type,
    color: Hsla,
    pieces: Vec<(Piece, f32, bool)>,
    space: f32,
    /// Whether the last piece may be followed by a line break.
    open: bool,
}

impl Flow {
    pub fn new(kind: Type, color: Hsla, window: &Window) -> Self {
        let space = text::width(window, "n n", kind) - 2.0 * text::width(window, "n", kind);
        Self { kind, color, pieces: Vec::new(), space, open: true }
    }

    pub fn text(mut self, text: &str, window: &Window) -> Self {
        if text.is_empty() {
            return self;
        }
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.pieces.push((Piece::Break, 0.0, false));
                self.open = true;
            }
            self.open |= line.starts_with(' ');
            for word in line.split_whitespace() {
                let width = text::width(window, word, self.kind);
                self.pieces.push((Piece::Word(word.into()), width, !self.open));
                self.open = true;
            }
            self.open = line.ends_with(' ');
        }
        self
    }

    pub fn item(mut self, item: impl IntoElement, width: f32) -> Self {
        self.pieces.push((Piece::Item(item.into_any_element()), width, !self.open));
        self.open = false;
        self
    }

    /// The index each line starts at.
    fn lines(&self, room: f32) -> Vec<usize> {
        let mut starts = vec![0];
        let mut x = 0.0;
        for (i, (piece, width, glued)) in self.pieces.iter().enumerate() {
            if matches!(piece, Piece::Break) {
                starts.push(i + 1);
                x = 0.0;
                continue;
            }
            let glue_after = self.pieces[i + 1..].iter().take_while(|p| p.2).map(|p| p.1).sum::<f32>();
            let gap = if x == 0.0 || *glued { 0.0 } else { self.space };
            if x > 0.0 && !glued && x + gap + width + glue_after > room {
                starts.push(i);
                x = *width;
            } else {
                x += gap + width;
            }
        }
        starts
    }

    /// Stack the lines. `balanced` makes them about equally long.
    pub fn stack(self, room: f32, right: bool, balanced: bool) -> Div {
        let mut width = room;
        if balanced {
            let count = self.lines(room).len();
            while width > 60.0 && self.lines(width - 8.0).len() == count {
                width -= 8.0;
            }
        }
        let starts = self.lines(width);
        let (kind, color, space) = (self.kind, self.color, self.space);
        let row = || div().flex().items_start().h(px(kind.line)).when(right, |d| d.justify_end());
        let mut rows = Vec::new();
        let mut current = row();
        let mut first = true;
        for (i, (piece, _, glued)) in self.pieces.into_iter().enumerate() {
            if starts.contains(&i) && i > 0 {
                rows.push(std::mem::replace(&mut current, row()));
                first = true;
            }
            let gap = if first || glued { 0.0 } else { space };
            first = false;
            current = match piece {
                Piece::Word(word) => current.child(div().flex_none().ml(px(gap)).child(words(word, kind, color))),
                Piece::Item(item) => current.child(div().flex_none().ml(px(gap)).child(item)),
                Piece::Break => {
                    first = true;
                    current
                }
            };
        }
        rows.push(current);
        div().flex().flex_col().children(rows)
    }
}

/// How far a list of rows is scrolled down, kept within its ends. GPUI lets the wheel go past
/// them until the list has been drawn, which is too late for rows that are placed along the disc.
pub fn scrolled(scroll: &ScrollHandle, content: f32, room: f32) -> f32 {
    let wanted = -f32::from(scroll.offset().y);
    let down = wanted.clamp(0.0, (content - room).max(0.0));
    if down != wanted {
        scroll.set_offset(gpui::point(px(0.0), px(-down)));
    }
    down
}

pub fn count_lines(text: &str, kind: Type, room: f32, window: &Window) -> usize {
    Flow::new(kind, gpui::black(), window).text(text, window).lines(room).len()
}

/// A plain paragraph.
pub fn paragraph(text: &str, kind: Type, color: Hsla, room: f32, balanced: bool, window: &Window) -> Div {
    Flow::new(kind, color, window).text(text, window).stack(room, false, balanced)
}

/// Text read out by screen readers. GPUI only announces elements that say what they are.
pub fn announced(id: &'static str, text: &str, content: impl IntoElement) -> Stateful<Div> {
    div().id(id).role(Role::Label).aria_label(text.to_owned()).child(content)
}

/// The line under a word that can be changed, in a sentence set in `kind`.
pub fn underline(kind: Type, color: Hsla) -> Div {
    at(0.0, ((kind.line + 1.15 * kind.size) / 2.0).round()).w_full().h(px(3.0)).bg(color)
}

/// Bold text with a line under it, as used for small links.
pub fn link(text: &str, kind: Type, color: Hsla) -> Div {
    div().border_b_2().border_color(color).child(words(text.to_owned(), kind, color))
}

/// A ring with a filled middle.
pub fn ring(x: f32, y: f32, d: f32, width: f32, edge: Hsla, middle: Hsla) -> Div {
    let disc = |d: f32, color| div().size(px(d)).rounded(px(d / 2.0)).bg(color);
    // Two discs, because the edge of a border lets a hairline of what is behind it through.
    disc(d, edge).absolute().left(px(x - d / 2.0)).top(px(y - d / 2.0)).child(
        disc(d - 2.0 * width, middle).absolute().left(px(width)).top(px(width)),
    )
}

//! Text you can edit where it stands: names, numbers and the words to search for.

use super::text::{Line, Type, fit, shape};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, GlobalElementId,
    Hsla, InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, Role, SharedString, Style, Subscription, UTF16Selection,
    Window, actions, div, fill, point, prelude::*, px, relative, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

actions!(
    field,
    [
        Backspace, Delete, DeleteWord, Left, Right, WordLeft, WordRight, SelectLeft, SelectRight,
        SelectWordLeft, SelectWordRight, SelectAll, Home, End, SelectHome, SelectEnd, Paste, Cut,
        Copy, Enter, Up, Down,
    ]
);

pub fn bind_keys(cx: &mut App) {
    const IN: Option<&str> = Some("Field");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, IN),
        KeyBinding::new("shift-backspace", Backspace, IN),
        KeyBinding::new("ctrl-backspace", DeleteWord, IN),
        KeyBinding::new("delete", Delete, IN),
        KeyBinding::new("left", Left, IN),
        KeyBinding::new("right", Right, IN),
        KeyBinding::new("ctrl-left", WordLeft, IN),
        KeyBinding::new("ctrl-right", WordRight, IN),
        KeyBinding::new("shift-left", SelectLeft, IN),
        KeyBinding::new("shift-right", SelectRight, IN),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, IN),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, IN),
        KeyBinding::new("ctrl-a", SelectAll, IN),
        KeyBinding::new("home", Home, IN),
        KeyBinding::new("end", End, IN),
        KeyBinding::new("shift-home", SelectHome, IN),
        KeyBinding::new("shift-end", SelectEnd, IN),
        KeyBinding::new("ctrl-v", Paste, IN),
        KeyBinding::new("ctrl-x", Cut, IN),
        KeyBinding::new("ctrl-c", Copy, IN),
        KeyBinding::new("enter", Enter, IN),
        KeyBinding::new("up", Up, IN),
        KeyBinding::new("down", Down, IN),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEvent {
    Edited,
    /// Enter was pressed.
    Entered,
    /// The field lost focus.
    Left,
    /// The up (1) or down (-1) arrow.
    Stepped(i32),
}

/// How a field looks and how it is announced. Set by the page every time it is drawn.
#[derive(Clone)]
pub struct Look {
    pub kind: Type,
    pub color: Hsla,
    pub label: SharedString,
    pub placeholder: SharedString,
    /// Fill the space there is instead of being as wide as the text.
    pub stretch: bool,
    pub limit: usize,
    pub numeric: bool,
}

impl Look {
    pub fn new(label: impl Into<SharedString>, kind: Type, color: Hsla) -> Self {
        let label = label.into();
        Self { kind, color, label, placeholder: "".into(), stretch: false, limit: 200, numeric: false }
    }
}

pub struct Field {
    pub focus: FocusHandle,
    content: String,
    look: Look,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    line: Option<Line>,
    bounds: Bounds<Pixels>,
    /// How far long text is pushed to the left to keep the cursor in sight.
    shift: f32,
    selecting: bool,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<FieldEvent> for Field {}

impl Field {
    pub fn new(look: Look, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let subscriptions = [
            cx.on_focus(&focus, window, |f, window, cx| {
                if window.last_input_was_keyboard() {
                    f.selected = 0..f.content.len();
                    f.reversed = false;
                }
                cx.notify();
            }),
            cx.on_blur(&focus, window, |f, _, cx| {
                f.selected = 0..0;
                f.marked = None;
                f.shift = 0.0;
                cx.emit(FieldEvent::Left);
                cx.notify();
            }),
        ];
        Self {
            focus,
            content: String::new(),
            look,
            selected: 0..0,
            reversed: false,
            marked: None,
            line: None,
            bounds: Bounds::default(),
            shift: 0.0,
            selecting: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Show `text`. Does nothing to a field that already shows it, so typing is not disturbed.
    pub fn show(&mut self, text: &str) {
        if self.content != text {
            self.content = text.into();
            let end = self.content.len();
            self.selected = end..end;
            self.marked = None;
        }
    }

    pub fn dress(&mut self, look: Look) {
        self.look = look;
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn move_to(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected = at..at;
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn select_to(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        if self.reversed { self.selected.start = at } else { self.selected.end = at }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn before(&self, at: usize) -> usize {
        self.content.grapheme_indices(true).rev().find(|g| g.0 < at).map_or(0, |g| g.0)
    }

    fn after(&self, at: usize) -> usize {
        self.content.grapheme_indices(true).find(|g| g.0 > at).map_or(self.content.len(), |g| g.0)
    }

    fn word_before(&self, at: usize) -> usize {
        self.content.unicode_word_indices().rev().find(|w| w.0 < at).map_or(0, |w| w.0)
    }

    fn word_after(&self, at: usize) -> usize {
        let ends = self.content.unicode_word_indices().map(|(i, w)| i + w.len());
        ends.into_iter().find(|e| *e > at).unwrap_or(self.content.len())
    }

    fn step(&mut self, to: usize, edge: usize, window: &Window, cx: &mut Context<Self>) {
        // With text selected, an arrow goes to that end of it.
        let at = if self.selected.is_empty() { to } else { edge };
        self.move_to(at, window, cx);
    }

    fn erase_to(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(at, window, cx);
        }
        if !self.selected.is_empty() {
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        let x = f32::from(position.x - self.bounds.left()) + self.shift;
        self.line.as_ref().filter(|_| !self.content.is_empty()).map_or(0, |l| l.index_at(x).min(self.content.len()))
    }

    fn selected_text(&self) -> Option<String> {
        (!self.selected.is_empty()).then(|| self.content[self.selected.clone()].to_owned())
    }

    fn index_of_unit(&self, at: usize) -> usize {
        let mut units = 0;
        for (i, c) in self.content.char_indices() {
            if units >= at {
                return i;
            }
            units += c.len_utf16();
        }
        self.content.len()
    }

    fn unit_of_index(&self, at: usize) -> usize {
        self.content[..at].encode_utf16().count()
    }

    fn range_of_units(&self, r: &Range<usize>) -> Range<usize> {
        self.index_of_unit(r.start)..self.index_of_unit(r.end)
    }

    fn units_of_range(&self, r: &Range<usize>) -> Range<usize> {
        self.unit_of_index(r.start)..self.unit_of_index(r.end)
    }

    /// Put `text` in place of a range, keeping to the length limit. Returns what was put in.
    fn put(&mut self, range: Option<Range<usize>>, text: &str) -> Range<usize> {
        let range = range
            .map(|r| self.range_of_units(&r))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let kept = self.content.chars().count() - self.content[range.clone()].chars().count();
        let room = self.look.limit.saturating_sub(kept);
        let text: String = text.chars().filter(|c| !c.is_control()).take(room).collect();
        self.content.replace_range(range.clone(), &text);
        range.start..range.start + text.len()
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_of_units(&range);
        actual.replace(self.units_of_range(&range));
        Some(self.content[range].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.units_of_range(&self.selected), reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.units_of_range(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let put = self.put(range, text);
        self.selected = put.end..put.end;
        self.reversed = false;
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Edited);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let put = self.put(range, text);
        let start = self.unit_of_index(put.start);
        self.selected = match selected {
            Some(s) => {
                let r = self.range_of_units(&(start + s.start..start + s.end));
                r.start.min(put.end)..r.end.min(put.end)
            }
            None => put.end..put.end,
        };
        self.reversed = false;
        self.marked = (!put.is_empty()).then_some(put);
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Edited);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let range = self.range_of_units(&range);
        let x = |i| bounds.left() + px(line.x_at(i) - self.shift);
        Some(Bounds::from_corners(point(x(range.start), bounds.top()), point(x(range.end), bounds.bottom())))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.unit_of_index(self.index_at(position)))
    }
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        macro_rules! on {
            ($d:expr, $($action:ident => |$f:ident, $w:ident, $c:ident| $body:expr;)*) => {
                $d$(.on_action(cx.listener(|$f: &mut Self, _: &$action, $w, $c| { $body; })))*
            };
        }
        let role = if self.look.numeric { Role::NumberInput } else { Role::TextInput };
        let field = div()
            .id("field")
            .key_context("Field")
            .track_focus(&self.focus)
            .role(role)
            .aria_label(self.look.label.clone())
            .debug_selector(|| self.look.label.to_string())
            .aria_value(self.content.clone())
            .aria_placeholder(self.look.placeholder.clone())
            .cursor(CursorStyle::IBeam)
            .when(self.look.stretch, |d| d.w_full())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|f, e: &MouseDownEvent, window, cx| {
                    f.selecting = true;
                    let at = f.index_at(e.position);
                    match e.click_count {
                        1 if e.modifiers.shift => f.select_to(at, window, cx),
                        1 => f.move_to(at, window, cx),
                        2 => {
                            f.selected = f.word_before(f.after(at))..f.word_after(at);
                            f.selecting = false;
                        }
                        _ => f.selected = 0..f.content.len(),
                    }
                    window.focus(&f.focus, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|f, e: &MouseMoveEvent, window, cx| {
                if f.selecting && e.dragging() {
                    f.select_to(f.index_at(e.position), window, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|f, _: &MouseUpEvent, _, _| f.selecting = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|f, _: &MouseUpEvent, _, _| f.selecting = false))
            .child(FieldText { field: cx.entity() });
        on!(field,
            Left => |f, w, c| f.step(f.before(f.cursor()), f.selected.start, w, c);
            Right => |f, w, c| f.step(f.after(f.cursor()), f.selected.end, w, c);
            WordLeft => |f, w, c| f.move_to(f.word_before(f.cursor()), w, c);
            WordRight => |f, w, c| f.move_to(f.word_after(f.cursor()), w, c);
            Home => |f, w, c| f.move_to(0, w, c);
            End => |f, w, c| f.move_to(f.content.len(), w, c);
            SelectLeft => |f, w, c| f.select_to(f.before(f.cursor()), w, c);
            SelectRight => |f, w, c| f.select_to(f.after(f.cursor()), w, c);
            SelectWordLeft => |f, w, c| f.select_to(f.word_before(f.cursor()), w, c);
            SelectWordRight => |f, w, c| f.select_to(f.word_after(f.cursor()), w, c);
            SelectHome => |f, w, c| f.select_to(0, w, c);
            SelectEnd => |f, w, c| f.select_to(f.content.len(), w, c);
            SelectAll => |f, w, c| { f.move_to(0, w, c); f.select_to(f.content.len(), w, c) };
            Backspace => |f, w, c| f.erase_to(f.before(f.cursor()), w, c);
            DeleteWord => |f, w, c| f.erase_to(f.word_before(f.cursor()), w, c);
            Delete => |f, w, c| f.erase_to(f.after(f.cursor()), w, c);
            Paste => |f, w, c| if let Some(text) = c.read_from_clipboard().and_then(|i| i.text()) {
                f.replace_text_in_range(None, &text, w, c);
            };
            Copy => |f, _w, c| if let Some(text) = f.selected_text() {
                c.write_to_clipboard(ClipboardItem::new_string(text));
            };
            Cut => |f, w, c| if let Some(text) = f.selected_text() {
                c.write_to_clipboard(ClipboardItem::new_string(text));
                f.replace_text_in_range(None, "", w, c);
            };
            Enter => |_f, _w, c| c.emit(FieldEvent::Entered);
            Up => |_f, _w, c| c.emit(FieldEvent::Stepped(1));
            Down => |_f, _w, c| c.emit(FieldEvent::Stepped(-1));
        )
    }
}

struct FieldText {
    field: Entity<Field>,
}

impl Element for FieldText {
    type RequestLayoutState = (Line, bool);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, (Line, bool)) {
        let f = self.field.read(cx);
        let hint = f.content.is_empty();
        let line = shape(window, if hint { &f.look.placeholder } else { &f.content }, f.look.kind);
        let mut style = Style { flex_shrink: 0.0, ..Style::default() };
        style.size.height = px(f.look.kind.line).into();
        // An empty field still has to be wide enough to hit.
        let width = line.width().max(f.look.kind.size * 0.5);
        style.size.width = if f.look.stretch { relative(1.0).into() } else { px(width).into() };
        (window.request_layout(style, [], cx), (line, hint))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (line, hint): &mut (Line, bool),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.field.update(cx, |f, _| {
            f.bounds = bounds;
            let (room, cursor) = (f32::from(bounds.size.width), if *hint { 0.0 } else { line.x_at(f.cursor()) });
            if !f.look.stretch || line.width() <= room {
                f.shift = 0.0;
            } else if f.focus.is_focused(window) {
                f.shift = f.shift.clamp((cursor + 3.0 - room).max(0.0), cursor);
            }
            f.line = Some(line.clone());
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (line, hint): &mut (Line, bool),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let f = self.field.read(cx);
        let (focus, shift, color, selected) = (f.focus.clone(), f.shift, f.look.color, f.selected.clone());
        let (cursor, stretch, marked, text) = (f.cursor(), f.look.stretch, f.marked.clone(), f.content.clone());
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.field.clone()), cx);
        let at = |i: usize| bounds.left() + px(if *hint { 0.0 } else { line.x_at(i) } - shift);
        let block = |from: Pixels, to: Pixels| {
            Bounds::from_corners(point(from, bounds.top()), point(to, bounds.bottom()))
        };
        let mask = stretch.then(|| ContentMask {
            bounds: Bounds::new(bounds.origin - point(px(3.0), px(4.0)), bounds.size + size(px(6.0), px(12.0))),
        });
        window.with_content_mask(mask, |window| {
            let focused = focus.is_focused(window);
            if focused && !selected.is_empty() {
                window.paint_quad(fill(block(at(selected.start), at(selected.end)), color.alpha(0.25)));
            }
            if stretch && !focused && !*hint && line.width() > f32::from(bounds.size.width) {
                let short = fit(window, &text, line.kind(), bounds.size.width.into());
                return shape(window, &short, line.kind()).paint(bounds.origin, color, window);
            }
            let shade = if *hint { color.alpha(color.a * 0.72) } else { color };
            line.paint(point(bounds.left() - px(shift), bounds.top()), shade, window);
            if let Some(m) = marked {
                let y = bounds.bottom() - px(2.0);
                window.paint_quad(fill(Bounds::from_corners(point(at(m.start), y), point(at(m.end), y + px(1.0))), color));
            }
            if focused && selected.is_empty() {
                let x = at(cursor);
                window.paint_quad(fill(block(x, x + px(2.0)), color));
            }
        });
    }
}

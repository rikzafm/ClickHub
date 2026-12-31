//! One line of type, measured and painted glyph by glyph.
//!
//! GPUI has no letter spacing, and the big headings need it, so this places the glyphs itself.

use super::theme::FONT;
use gpui::{
    App, Bounds, Element, ElementId, FontFeatures, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, LineLayout, PathBuilder, Pixels, Point,
    SharedString, Style, TextRun, Window, point, px, size,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Type {
    pub size: f32,
    pub weight: f32,
    /// Letter spacing, as a share of the size.
    pub tracking: f32,
    pub line: f32,
}

impl Type {
    pub const fn new(size: f32, weight: f32) -> Self {
        Self { size, weight, tracking: 0.0, line: size * 1.25 }
    }

    pub const fn tight(self, tracking: f32) -> Self {
        Self { tracking, ..self }
    }

    pub const fn line(self, line: f32) -> Self {
        Self { line, ..self }
    }

    pub fn scaled(self, by: f32) -> Self {
        Self { size: self.size * by, line: self.line * by, ..self }
    }

    /// The same type in a line box that puts it on the baseline of `other`.
    pub fn level_with(self, other: Type) -> Self {
        Self { line: other.line + 0.68 * (other.size - self.size), ..self }
    }

    fn font(&self) -> gpui::Font {
        let mut font = gpui::font(FONT);
        font.weight = FontWeight(self.weight);
        if self.tracking != 0.0 {
            // As in CSS: spaced letters do not join up.
            font.features = FontFeatures(Arc::new(vec![("liga".into(), 0), ("clig".into(), 0)]));
        }
        font
    }
}

/// Shaped text that knows its letter spacing.
#[derive(Clone)]
pub struct Line {
    layout: Arc<LineLayout>,
    kind: Type,
    /// Where each glyph starts: byte index and x.
    stops: Vec<(usize, f32)>,
    len: usize,
}

pub fn shape(window: &Window, text: &str, kind: Type) -> Line {
    let run = TextRun {
        len: text.len(),
        font: kind.font(),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let runs = if text.is_empty() { vec![] } else { vec![run] };
    let layout =
        window.text_system().layout_line(SharedString::from(text.to_owned()), px(kind.size), &runs, None);
    let mut stops = Vec::new();
    for glyph in layout.runs.iter().flat_map(|r| r.glyphs.iter()) {
        let spacing = stops.len() as f32 * kind.tracking * kind.size;
        stops.push((glyph.index, f32::from(glyph.position.x) + spacing));
    }
    Line { layout, kind, stops, len: text.len() }
}

pub fn width(window: &Window, text: &str, kind: Type) -> f32 {
    shape(window, text, kind).width()
}

/// `text`, cut short if it would not fit in `room`.
pub fn fit(window: &Window, text: &str, kind: Type, room: f32) -> String {
    if width(window, text, kind) <= room {
        return text.into();
    }
    let mut cut: String = text.into();
    while cut.pop().is_some() {
        let short = format!("{}…", cut.trim_end());
        if width(window, &short, kind) <= room {
            return short;
        }
    }
    String::new()
}

impl Line {
    pub fn kind(&self) -> Type {
        self.kind
    }

    pub fn width(&self) -> f32 {
        f32::from(self.layout.width) + self.stops.len() as f32 * self.kind.tracking * self.kind.size
    }

    pub fn x_at(&self, index: usize) -> f32 {
        if index >= self.len {
            return self.width();
        }
        self.stops.iter().find(|s| s.0 >= index).map_or(self.width(), |s| s.1)
    }

    /// The character boundary nearest to `x`.
    pub fn index_at(&self, x: f32) -> usize {
        let ends = self.stops.iter().copied().chain([(self.len, self.width())]);
        ends.min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map_or(0, |s| s.0)
    }

    /// Distance from the top of the line box to the baseline.
    pub fn baseline(&self) -> f32 {
        // The bundled font's own metrics, so an empty line has a baseline too.
        let (ascent, descent) = (0.94 * self.kind.size, 0.26 * self.kind.size);
        (self.kind.line - ascent - descent) / 2.0 + ascent
    }

    pub fn paint(&self, origin: Point<Pixels>, color: Hsla, window: &mut Window) {
        let y = origin.y + px(self.baseline());
        let mut stops = self.stops.iter();
        for run in &self.layout.runs {
            for (glyph, stop) in run.glyphs.iter().zip(&mut stops) {
                let at = point(origin.x + px(stop.1), y + glyph.position.y);
                let size = self.layout.font_size;
                let _ = if glyph.is_emoji {
                    window.paint_emoji(at, run.font_id, glyph.id, size)
                } else {
                    window.paint_glyph(at, run.font_id, glyph.id, size, color)
                };
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Under {
    Nothing,
    /// A straight line of this thickness.
    Straight(f32),
    Wavy,
}

/// An element that shows one line of text.
pub struct Words {
    text: SharedString,
    kind: Type,
    color: Hsla,
    under: Under,
}

pub fn words(text: impl Into<SharedString>, kind: Type, color: Hsla) -> Words {
    Words { text: text.into(), kind, color, under: Under::Nothing }
}

impl Words {
    pub fn under(self, under: Under) -> Self {
        Self { under, ..self }
    }
}

impl Element for Words {
    type RequestLayoutState = Line;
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
    ) -> (LayoutId, Line) {
        let line = shape(window, &self.text, self.kind);
        let mut style = Style { flex_shrink: 0.0, ..Style::default() };
        style.size = size(px(line.width()).into(), px(self.kind.line).into());
        (window.request_layout(style, [], cx), line)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Line,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        line: &mut Line,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        let left = bounds.origin.x;
        let top = bounds.origin.y + px(line.baseline() + 5.0);
        let width = line.width();
        match self.under {
            Under::Nothing => {}
            Under::Straight(thickness) => {
                let rect = Bounds::new(point(left, top), size(px(width), px(thickness)));
                window.paint_quad(gpui::fill(rect, self.color));
            }
            Under::Wavy => {
                let mut path = PathBuilder::stroke(px(1.5));
                let (mut x, step, y) = (0.0, 5.5, top + px(2.9));
                let mut up = false;
                path.move_to(point(left, y));
                while x < width {
                    let swing = px(if up { -4.5 } else { 4.5 });
                    path.curve_to(
                        point(left + px(x + step), y),
                        point(left + px(x + step / 2.0), y + swing),
                    );
                    x += step;
                    up = !up;
                }
                let mask = gpui::ContentMask {
                    bounds: Bounds::new(point(left, top - px(4.0)), size(px(width), px(14.0))),
                };
                if let Ok(path) = path.build() {
                    window.with_content_mask(Some(mask), |w| w.paint_path(path, self.color));
                }
            }
        }
        line.paint(bounds.origin, self.color, window);
    }
}

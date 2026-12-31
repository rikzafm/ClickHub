//! Outlines and how to paint them, shared by the two drawings: the mouse and the PC.

use super::theme::{rgb, rgba};
use gpui::{
    App, Background, Bounds, FillRule, Hsla, LineCap, LineJoin, Path, PathBuilder, PathStyle, Pixels, Point,
    StrokeOptions, TransformationMatrix, Window, linear_color_stop, linear_gradient, point, px, size, solid_background,
};

/// Where a drawing sits: scaled, then turned clockwise, then moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub degrees: f32,
    pub scale: f32,
}

impl Pose {
    pub fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let (s, c) = self.degrees.to_radians().sin_cos();
        let (x, y) = (x * self.scale, y * self.scale);
        (self.x + c * x - s * y, self.y + s * x + c * y)
    }

    pub fn back(&self, x: f32, y: f32) -> (f32, f32) {
        let (s, c) = self.degrees.to_radians().sin_cos();
        let (x, y) = (x - self.x, y - self.y);
        ((c * x + s * y) / self.scale, (c * y - s * x) / self.scale)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Cubic([f32; 6]),
    Close,
}

pub type Shape = Vec<Seg>;

/// Reads the few SVG path commands the drawings use.
pub fn parse(d: &str) -> Shape {
    let mut out = Vec::new();
    let mut rest = d;
    let mut command = 'M';
    while let Some(first) = rest.chars().next() {
        if first.is_ascii_alphabetic() {
            command = first;
            rest = &rest[1..];
            if command == 'Z' {
                out.push(Seg::Close);
                continue;
            }
        }
        let mut number = || {
            rest = rest.trim_start_matches([' ', ',']);
            let end = rest
                .char_indices()
                .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || c == '-' && i == 0))
                .map_or(rest.len(), |(i, _)| i);
            let value = rest[..end].parse().expect("a number in the drawing");
            rest = &rest[end..];
            value
        };
        out.push(match command {
            'M' => Seg::Move(number(), number()),
            'L' => Seg::Line(number(), number()),
            'C' => Seg::Cubic([number(), number(), number(), number(), number(), number()]),
            other => unreachable!("path command {other}"),
        });
        rest = rest.trim_start();
    }
    out
}

/// Straight lines through these points, and back to the first if `closed`.
pub fn through(points: impl IntoIterator<Item = (f32, f32)>, closed: bool) -> Shape {
    let points = points.into_iter().enumerate();
    let mut out: Shape = points.map(|(i, (x, y))| if i == 0 { Seg::Move(x, y) } else { Seg::Line(x, y) }).collect();
    if closed {
        out.push(Seg::Close);
    }
    out
}

/// Points on a circle between two angles, in radians from the right and clockwise.
pub fn arc((x, y): (f32, f32), r: f32, from: f32, to: f32) -> impl DoubleEndedIterator<Item = (f32, f32)> + Clone {
    const STEPS: usize = 48;
    (0..=STEPS).map(move |i| {
        let (s, c) = (from + (to - from) * i as f32 / STEPS as f32).sin_cos();
        (x + r * c, y + r * s)
    })
}

pub fn circle(x: f32, y: f32, r: f32) -> Shape {
    through(arc((x, y), r, 0.0, std::f32::consts::TAU), true)
}

/// Points along a shape's outline, one list per contour.
pub fn flatten(shape: &Shape, mut each: impl FnMut(usize, f32, f32)) {
    let (mut contour, mut at) = (0, (0.0, 0.0));
    for seg in shape {
        match *seg {
            Seg::Move(x, y) => {
                contour += 1;
                at = (x, y);
                each(contour, x, y);
            }
            Seg::Line(x, y) => {
                at = (x, y);
                each(contour, x, y);
            }
            Seg::Cubic([ax, ay, bx, by, x, y]) => {
                for i in 1..=24 {
                    let t = i as f32 / 24.0;
                    let u = 1.0 - t;
                    let of = |p: f32, a: f32, b: f32, q: f32| {
                        u * u * u * p + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * q
                    };
                    each(contour, of(at.0, ax, bx, x), of(at.1, ay, by, y));
                }
                at = (x, y);
            }
            Seg::Close => {}
        }
    }
}

/// Whether a point is inside a closed outline.
pub fn inside(points: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    for (k, a) in points.iter().enumerate() {
        let b = points[(k + points.len() - 1) % points.len()];
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    inside
}

/// A linear gradient in the drawing's own coordinates, as `t = x * dx + y * dy + c`.
#[derive(Clone, Copy)]
pub struct Slope {
    dx: f32,
    dy: f32,
    c: f32,
}

impl Slope {
    /// From an SVG `objectBoundingBox` gradient vector and the box of its shape.
    pub fn in_box(shape: &Shape, x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        let (mut min, mut max) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        flatten(shape, |_, x, y| {
            min = (min.0.min(x), min.1.min(y));
            max = (max.0.max(x), max.1.max(y));
        });
        let (vx, vy) = (x2 - x1, y2 - y1);
        let length = vx * vx + vy * vy;
        let (dx, dy) = (vx / length / (max.0 - min.0), vy / length / (max.1 - min.1));
        Self { dx, dy, c: -(x1 * vx + y1 * vy) / length - min.0 * dx - min.1 * dy }
    }
}

/// `rule` decides what is inside where outlines overlap.
pub fn filled(shape: &Shape, pose: &Pose, rule: FillRule) -> Option<Path> {
    let mut path = PathBuilder::fill().with_style(PathStyle::Fill(gpui::FillOptions { fill_rule: rule }));
    trace(&mut path, shape, pose);
    path.build().ok()
}

/// `width` is in the drawing's own measure.
pub fn stroked(shape: &Shape, pose: &Pose, width: f32, round: bool) -> Option<Path> {
    let options = StrokeOptions {
        line_width: width * pose.scale,
        line_cap: if round { LineCap::Round } else { LineCap::Butt },
        line_join: LineJoin::Round,
        ..Default::default()
    };
    let mut path = PathBuilder::stroke(px(1.0)).with_style(PathStyle::Stroke(options));
    trace(&mut path, shape, pose);
    path.build().ok()
}

fn trace(path: &mut PathBuilder, shape: &Shape, pose: &Pose) {
    let p = |x: f32, y: f32| -> Point<Pixels> {
        let (x, y) = pose.at(x, y);
        point(px(x), px(y))
    };
    for seg in shape {
        match *seg {
            Seg::Move(x, y) => path.move_to(p(x, y)),
            Seg::Line(x, y) => path.line_to(p(x, y)),
            Seg::Cubic([ax, ay, bx, by, x, y]) => path.cubic_bezier_to(p(x, y), p(ax, ay), p(bx, by)),
            Seg::Close => path.close(),
        }
    }
}

/// Two stops of a gradient at any angle. GPUI measures gradients against the bounds of the
/// painted path, so this works out which angle and stops give the wanted slope there.
pub fn gradient(shape: &Shape, pose: &Pose, slope: Slope, from: (f32, Hsla), to: (f32, Hsla)) -> Background {
    let (mut min, mut max) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    flatten(shape, |_, x, y| {
        let (x, y) = pose.at(x, y);
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    });
    let (w, h) = (max.0 - min.0, max.1 - min.1);
    let (cx, cy) = pose.back((min.0 + max.0) / 2.0, (min.1 + max.1) / 2.0);
    let middle = cx * slope.dx + cy * slope.dy + slope.c;
    let (s, c) = pose.degrees.to_radians().sin_cos();
    let steep = (slope.dx * slope.dx + slope.dy * slope.dy).sqrt();
    let (ux, uy) = ((slope.dx * c - slope.dy * s) / steep, (slope.dx * s + slope.dy * c) / steep);
    let angle = (uy * w).atan2(ux * h);
    let extent = if ux.abs() > uy.abs() { w } else { h };
    let reach = steep / pose.scale * extent;
    let stop = |(at, color): (f32, Hsla)| linear_color_stop(color, (at - middle) / reach + 0.5);
    linear_gradient((angle.to_degrees() + 90.0).rem_euclid(360.0), stop(from), stop(to))
}

/// Three opaque stops at 0, `at` and 1, as layers to paint over each other.
pub fn shade(shape: &Shape, pose: &Pose, slope: Slope, [a, b, c]: [u32; 3], at: f32) -> [Background; 3] {
    [
        solid_background(rgb(b)),
        gradient(shape, pose, slope, (0.0, rgb(a)), (at, rgba(a, 0.0))),
        gradient(shape, pose, slope, (at, rgba(c, 0.0)), (1.0, rgb(c))),
    ]
}

pub struct Brush<'a> {
    pub window: &'a mut Window,
    pub pose: Pose,
}

impl Brush<'_> {
    pub fn fill(&mut self, shape: &Shape, color: impl Into<Background>) {
        if let Some(path) = filled(shape, &self.pose, FillRule::NonZero) {
            self.window.paint_path(path, color);
        }
    }

    pub fn stroke(&mut self, shape: &Shape, width: f32, round: bool, color: Hsla) {
        if let Some(path) = stroked(shape, &self.pose, width, round) {
            self.window.paint_path(path, color);
        }
    }

    pub fn gradient(&mut self, shape: &Shape, slope: Slope, from: (f32, Hsla), to: (f32, Hsla)) {
        let paint = gradient(shape, &self.pose, slope, from, to);
        self.fill(shape, paint);
    }

    /// Three opaque stops at 0, `at` and 1.
    pub fn shade(&mut self, shape: &Shape, slope: Slope, colors: [u32; 3], at: f32) {
        for paint in shade(shape, &self.pose, slope, colors, at) {
            self.fill(shape, paint);
        }
    }

    /// A blurred stand-in for the drawing, tinted. `box_` is the SVG's view box.
    pub fn mask(&mut self, name: &'static str, svg: &str, box_: [f32; 4], shift: (f32, f32), color: Hsla, cx: &App) {
        let [x, y, w, h] = box_;
        let screen = self.window.scale_factor();
        let (s, c) = self.pose.degrees.to_radians().sin_cos();
        let (tx, ty) = self.pose.at(x + shift.0, y + shift.1);
        let k = self.pose.scale;
        let matrix = TransformationMatrix {
            rotation_scale: [[c * k, -s * k], [s * k, c * k]],
            translation: [tx * screen, ty * screen],
        };
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(w), px(h)));
        let _ = self.window.paint_svg(bounds, name.into(), Some(svg.as_bytes()), matrix, color, cx);
    }
}

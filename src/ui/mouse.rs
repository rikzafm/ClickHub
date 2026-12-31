//! The drawing of the mouse, painted at any place, size and angle.

use super::mouse_art::{BODY, Edge, Fill, MARKS, Piece, SILHOUETTE, STRIPES, UNDER};
use super::pen::{Brush, Seg, Shape, Slope, arc, circle, flatten, inside, parse, through};
use super::theme::{INK, mix, rgb, rgba};
use crate::onboard::BUTTONS;
use gpui::{App, Hsla, Window, solid_background};
use std::f32::consts::PI;
use std::sync::LazyLock;

pub use super::pen::Pose;

/// Where a button is: name, the spot its line points at, and which side its label is on (true is
/// right). Index = position in the on-board button table.
pub struct Place {
    pub name: &'static str,
    pub spot: (f32, f32),
    pub right: bool,
}

const fn place(name: &'static str, x: f32, y: f32, right: bool) -> Place {
    Place { name, spot: (x, y), right }
}

/// How far a line goes on outside the mouse, towards its label. Not in the drawing's measure.
pub const REACH: f32 = 18.0;

/// Where the line of each button crosses the outline.
static EDGES: LazyLock<[f32; BUTTONS]> = LazyLock::new(|| {
    let mut points = Vec::new();
    flatten(&DRAWING.silhouette, |_, x, y| points.push((x, y)));
    PLACES.each_ref().map(|p| {
        let y = p.spot.1;
        let crossings = (0..points.len()).filter_map(|i| {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            ((a.1 > y) != (b.1 > y)).then_some(a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1))
        });
        if p.right { crossings.fold(f32::MIN, f32::max) } else { crossings.fold(f32::MAX, f32::min) }
    })
});

pub fn edge_of(button: usize) -> f32 {
    EDGES[button]
}

pub const PLACES: [Place; BUTTONS] = [
    place("Left button", 126.7, 63.4, false),
    place("Right button", 220.6, 63.4, true),
    place("Wheel press", 173.6, 125.4, true),
    place("Rear thumb", 61.6, 342.6, false),
    place("Front thumb", 51.0, 286.3, false),
    place("Sniper", 29.0, 256.9, false),
    place("Index, rear", 61.6, 192.4, false),
    place("Index, front", 66.6, 116.0, false),
    place("Behind wheel", 181.8, 253.7, true),
    place("Wheel tilt right", 210.6, 152.3, true),
    place("Wheel tilt left", 134.2, 152.3, false),
];

/// The logo's centre in the drawing.
pub const LOGO: (f32, f32) = (121.7, 364.5);
/// Where the cable runs.
pub const CABLE: f32 = 169.9;

/// What a button looks like when nothing is going on.
pub fn button_color(button: usize) -> Hsla {
    rgb(match button {
        0 | 1 => 0x2f2825,
        2 => 0x7a6d64,
        6 | 7 => 0x3d3531,
        9 | 10 => 0x0c0807,
        _ => 0x554b45,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub color: Hsla,
    pub strength: f32,
}

pub struct Look {
    pub pose: Pose,
    /// The colour of the page, picked up by the edges.
    pub page: Hsla,
    pub cable: f32,
    pub cable_width: f32,
    pub shadow: (f32, f32),
    pub fills: [Hsla; BUTTONS],
    /// The dots that differ in colour from the page, for macros that have their own.
    pub dots: [Option<Hsla>; BUTTONS],
    /// How much there is to see of the lines from each button to its label.
    pub pointers: f32,
    /// Stripes, then logo.
    pub lights: [Glow; 2],
}

struct Part {
    shape: Shape,
    fill: Fill,
    edge: Edge,
}

struct Drawing {
    silhouette: Shape,
    under: Vec<Part>,
    body: Vec<Part>,
    marks: Vec<Shape>,
    /// The two arrows of the button that goes through the speeds.
    turn: Shape,
    stripes: Shape,
    logo: Shape,
}

static DRAWING: LazyLock<Drawing> = LazyLock::new(|| {
    let part = |&(d, fill, edge): &Piece| Part { shape: parse(d), fill, edge };
    let arrow = |a: (f32, f32), b: (f32, f32)| {
        // The short way round a circle of 4.4 through both ends.
        let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let far = (4.4 * 4.4 / (dx * dx + dy * dy) - 0.25).sqrt();
        let (x, y) = (mx - dy * far, my + dx * far);
        let (from, mut to) = ((a.1 - y).atan2(a.0 - x), (b.1 - y).atan2(b.0 - x));
        if to < from {
            to += 2.0 * PI;
        }
        through(arc((x, y), 4.4, from, to), false)
    };
    let (cx, cy) = (122.9, 364.85);
    let half = |r| arc((cx, cy), r, 1.5 * PI, 0.5 * PI);
    let hook = [(cx, 360.8), (143.0, 360.8), (143.0, 380.8), (133.0, 380.8), (133.0, 370.8), (cx, 370.8)];
    Drawing {
        silhouette: parse(SILHOUETTE),
        under: UNDER.iter().map(part).collect(),
        body: BODY.iter().map(part).collect(),
        marks: MARKS.iter().map(|(x, y, d)| shifted(parse(d), *x, *y)).collect(),
        turn: [arrow((171.1, 220.6), (178.7, 222.2)), arrow((179.9, 226.2), (172.3, 224.6))].concat(),
        stripes: parse(STRIPES),
        logo: [through(half(22.25).chain(half(12.9).rev()), true), through(hook, true)].concat(),
    }
});

fn shifted(shape: Shape, x: f32, y: f32) -> Shape {
    let moved = |seg| match seg {
        Seg::Move(a, b) => Seg::Move(a + x, b + y),
        Seg::Line(a, b) => Seg::Line(a + x, b + y),
        Seg::Cubic([a, b, c, d, e, f]) => Seg::Cubic([a + x, b + y, c + x, d + y, e + x, f + y]),
        Seg::Close => Seg::Close,
    };
    shape.into_iter().map(moved).collect()
}

/// The leftmost point of the drawing between two heights of the window.
pub fn left_edge(pose: &Pose, top: f32, bottom: f32) -> f32 {
    let mut edge = f32::MAX;
    flatten(&DRAWING.silhouette, |_, x, y| {
        let (x, y) = pose.at(x, y);
        if (top..=bottom).contains(&y) {
            edge = edge.min(x);
        }
    });
    edge
}

/// The button under a point of the window.
pub fn button_at(pose: &Pose, x: f32, y: f32) -> Option<usize> {
    let (x, y) = pose.back(x, y);
    // The wheel tilts are small, so they win over what is next to them.
    [9, 10, 2, 8, 7, 6, 5, 4, 3, 0, 1].into_iter().find(|&i| {
        let part = DRAWING.body.iter().find(|p| matches!(p.fill, Fill::Button(b) if b == i));
        let mut points = Vec::new();
        flatten(&part.expect("every button is drawn").shape, |_, x, y| points.push((x, y)));
        inside(&points, x, y)
    })
}

static SHADOW: LazyLock<String> = LazyLock::new(|| {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-60 -40 420 640" width="420" height="640"><filter id="b" filterUnits="userSpaceOnUse" x="-60" y="-40" width="420" height="640"><feGaussianBlur stdDeviation="16"/></filter><path filter="url(#b)" d="{SILHOUETTE}"/></svg>"##
    )
});

/// The part of the wheel above, and that below, the line where it shines.
static WHEEL: LazyLock<[Shape; 2]> = LazyLock::new(|| {
    let slice = |top: f32, bottom: f32| through([(160.5, top), (186.8, top), (186.8, bottom), (160.5, bottom)], true);
    [slice(113.5, 145.6), slice(145.6, 189.9)]
});

fn paint_part(b: &mut Brush, part: &Part, look: &Look) {
    let shape = &part.shape;
    let white = |a| rgba(0xffffff, a);
    match part.fill {
        Fill::Nothing => {}
        Fill::Flat(color) => b.fill(shape, solid_background(rgb(color))),
        Fill::Veil(color, alpha) => b.fill(shape, solid_background(rgba(color, alpha))),
        Fill::Button(i) => b.fill(shape, solid_background(look.fills[i])),
        Fill::Wing => b.shade(shape, Slope::in_box(shape, 0.0, 0.2, 1.0, 0.5), [0x2a2421, 0x443b37, 0x241f1c], 0.6),
        Fill::Palm => b.shade(shape, Slope::in_box(shape, 0.15, 0.05, 0.75, 1.0), [0x564b46, 0x332c29, 0x1c1715], 0.4),
        Fill::Gloss => {
            let slope = Slope::in_box(shape, 0.2, 0.0, 0.7, 1.0);
            b.gradient(shape, slope, (0.0, white(0.2)), (0.58, white(0.0)));
            b.gradient(shape, slope, (0.55, rgba(0, 0.0)), (1.0, rgba(0, 0.22)));
        }
        Fill::Wheel => {
            let slope = Slope::in_box(shape, 0.0, 0.0, 0.0, 1.0);
            let (black, shine) = (rgba(0, 0.7), white(0.25));
            let [top, bottom] = &*WHEEL;
            b.gradient(top, slope, (0.0, black), (0.42, shine));
            b.gradient(bottom, slope, (0.42, shine), (1.0, black));
        }
    }
    match part.edge {
        Edge::Nothing => {}
        Edge::Dark(width) => b.stroke(shape, width, true, rgb(0x0c0807)),
        Edge::Lit(width, alpha) => b.stroke(shape, width, true, mix(look.page, rgb(0x4d423d), 0.55).alpha(alpha)),
        Edge::Metal(width) => b.stroke(shape, width, true, rgb(0xb9ada5)),
    }
}

pub fn paint(window: &mut Window, look: &Look, cx: &App) {
    let d = &*DRAWING;
    let mut b = Brush { window, pose: look.pose };
    let dark = rgb(0x0c0807);

    b.stroke(&vec![Seg::Move(CABLE, 28.4), Seg::Line(CABLE, look.cable)], look.cable_width, true, rgb(INK));
    for part in &d.under {
        paint_part(&mut b, part, look);
    }
    b.mask("mouse-shadow", &SHADOW, [-60.0, -40.0, 420.0, 640.0], look.shadow, rgba(0x280e04, 0.38), cx);
    b.fill(&d.silhouette, solid_background(rgb(0x171210)));
    b.stroke(&d.silhouette, 3.4, true, dark);
    for part in &d.body {
        paint_part(&mut b, part, look);
    }
    b.stroke(&d.turn, 1.7, true, dark);
    for mark in &d.marks {
        b.fill(mark, solid_background(dark.alpha(0.9)));
    }

    let [stripes, logo] = look.lights;
    if stripes.strength > 0.0 {
        for (width, alpha) in [(24.0, 0.1), (13.0, 0.25), (5.4, 1.0)] {
            b.stroke(&d.stripes, width, alpha < 1.0, stripes.color.alpha(alpha * stripes.strength));
        }
    }

    if look.pointers > 0.0 {
        let seen = |color: Hsla| color.alpha(color.a * look.pointers);
        let color = seen(look.page.alpha(0.9));
        for ((p, dot), edge) in PLACES.iter().zip(look.dots).zip(*EDGES) {
            let out = if p.right { 1.0 } else { -1.0 };
            let y = p.spot.1;
            let mut line = |from: f32, to: f32, color| {
                b.stroke(&vec![Seg::Move(from, y), Seg::Line(to, y)], 1.1, false, color);
            };
            // In the page's colour on the mouse, and in ink on the page. The outline is ink too.
            line(edge, p.spot.0 + 3.55 * out, color);
            line(edge + REACH / look.pose.scale * out, edge, seen(rgb(INK)));
            // The prototype outlines the dot too.
            match dot {
                Some(own) => {
                    b.fill(&circle(p.spot.0, p.spot.1, 7.0), solid_background(seen(dark)));
                    b.fill(&circle(p.spot.0, p.spot.1, 5.4), solid_background(seen(own)));
                }
                None => b.fill(&circle(p.spot.0, p.spot.1, 3.55), solid_background(color)),
            }
        }
    }

    if logo.strength > 0.0 {
        let lit = |a: f32| solid_background(logo.color.alpha(a * logo.strength));
        b.fill(&circle(LOGO.0, LOGO.1, 50.0), lit(0.07));
        b.fill(&circle(LOGO.0, LOGO.1, 35.0), lit(0.14));
        b.fill(&d.logo, lit(1.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_leave_the_mouse_at_its_outline() {
        let mut outline = Vec::new();
        flatten(&DRAWING.silhouette, |_, x, y| outline.push((x, y)));
        for (i, p) in PLACES.iter().enumerate() {
            let out = if p.right { 1.0 } else { -1.0 };
            let at = |by: f32| inside(&outline, edge_of(i) + by * out, p.spot.1);
            assert!(at(-0.5) && !at(0.5), "{} at {}", p.name, edge_of(i));
        }
    }

    #[test]
    fn every_button_is_found_at_its_spot() {
        for degrees in [0.0, 24.0, 90.0] {
            let pose = Pose { x: 40.0, y: 70.0, degrees, scale: 1.3 };
            for (i, p) in PLACES.iter().enumerate() {
                let (x, y) = pose.at(p.spot.0, p.spot.1);
                assert_eq!(button_at(&pose, x, y), Some(i), "{}", p.name);
            }
            let (x, y) = pose.at(LOGO.0, LOGO.1);
            assert_eq!(button_at(&pose, x, y), None);
        }
    }
}

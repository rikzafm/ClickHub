//! The drawing of the PC, in millimetres measured from photos of it: x from the back to the front
//! of the case, y up, z towards the glass. It is turned and projected to flat outlines, which are
//! then painted like the mouse: dark, flat, inked, and light only where there are lights.

use super::pen::{Pose, Seg, Shape, Slope, filled, inside, parse, shade, stroked, through};
use super::theme::{cycle_color, from_bytes, mix, rgb, rgba};
use crate::pc::{Effect, Lamp, Lights, Part};
use gpui::{Background, FillRule, Hsla, Path, Window, solid_background};
use std::f32::consts::{PI, TAU};

const INK: u32 = 0x0c0807;
const BLACK: u32 = 0x17120f;
const PANEL: u32 = 0x2b2522;
const FRAME: u32 = 0x3a322e;
const METAL: u32 = 0x4b423d;
const COVER: u32 = 0x564b46;
const WHITE: u32 = 0xd6c9bd;
const SHADE: u32 = 0xa89a8f;

/// How far away it is looked at from.
const FAR: f32 = 1150.0;
/// From this turn on the front is drawn, and up to that one the fans behind it show at the side.
const FRONT_FROM: f32 = 206.0;
const FANS_UP_TO: f32 = 150.0;

type P3 = [f32; 3];

/// Where the PC stands in the window, its size, and how far it is turned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub yaw: f32,
}

impl Camera {
    pub fn at(&self, [x, y, z]: P3) -> (f32, f32) {
        let (si, co) = self.yaw.sin_cos();
        let q = z + 105.0;
        let s = self.scale * FAR / (FAR - q * co - x * si);
        (self.x + (x * co - q * si) * s, self.y - (y - 6.0) * s)
    }

    /// Where the labels on the left and on the right begin.
    pub fn sides(&self) -> (f32, f32) {
        let x = |x, z| self.at([x, 0.0, z]).0;
        (x(-205.0, 0.0), x(205.0, -210.0).max(x(205.0, 0.0)))
    }
}

/// The way a flat round thing faces.
#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
    Z,
}

/// A point `a` and `b` away from `c`, in the plane that faces `axis`.
fn on([x, y, z]: P3, axis: Axis, a: f32, b: f32) -> P3 {
    match axis {
        Axis::X => [x, y + b, z + a],
        Axis::Y => [x + a, y, z + b],
        Axis::Z => [x + a, y + b, z],
    }
}

fn bow(c: P3, axis: Axis, r: f32, from: f32, to: f32, steps: usize) -> Vec<P3> {
    let point = |i| {
        let (s, co) = (from + (to - from) * i as f32 / steps as f32).sin_cos();
        on(c, axis, r * co, r * s)
    };
    (0..=steps).map(point).collect()
}

fn disc(c: P3, axis: Axis, r: f32) -> Vec<P3> {
    bow(c, axis, r, 0.0, TAU, 40)
}

/// Rectangles facing each way.
fn rx(x: f32, y: (f32, f32), z: (f32, f32)) -> Vec<P3> {
    vec![[x, y.0, z.0], [x, y.1, z.0], [x, y.1, z.1], [x, y.0, z.1]]
}

fn ry(y: f32, x: (f32, f32), z: (f32, f32)) -> Vec<P3> {
    vec![[x.0, y, z.0], [x.1, y, z.0], [x.1, y, z.1], [x.0, y, z.1]]
}

fn rz(z: f32, x: (f32, f32), y: (f32, f32)) -> Vec<P3> {
    vec![[x.0, y.0, z], [x.1, y.0, z], [x.1, y.1, z], [x.0, y.1, z]]
}

/// A soft curve through all points.
fn smooth(points: &[P3]) -> Vec<P3> {
    let mut out = Vec::new();
    let last = points.len() - 1;
    for i in 0..last {
        let (a, b, c, d) = (points[i.saturating_sub(1)], points[i], points[i + 1], points[(i + 2).min(last)]);
        for j in 0..6 {
            let t = j as f32 / 6.0;
            out.push(std::array::from_fn(|q| {
                0.5 * (2.0 * b[q]
                    + (c[q] - a[q]) * t
                    + (2.0 * a[q] - 5.0 * b[q] + 4.0 * c[q] - d[q]) * t * t
                    + (3.0 * b[q] - a[q] - 3.0 * c[q] + d[q]) * t * t * t)
            }));
        }
    }
    out.push(points[last]);
    out
}

#[derive(Clone, Copy)]
enum Ink {
    Flat(u32, f32),
    /// Light caught from the page.
    Edge,
    /// The light of a part. In a rainbow every bit has a hue of its own.
    Lit(Part, f32, f32),
    /// The name on the logo, which is dark on its light.
    Name,
    /// The frame, by which layer of its shading this is.
    Frame(Background),
}

struct Item {
    path: Path,
    ink: Ink,
}

/// Everything that only changes when the PC moves.
pub struct Scene {
    key: Key,
    items: Vec<Item>,
    /// Where the glass and the frame begin, which cover what sticks out of the case.
    glass: usize,
    hole: Vec<(f32, f32)>,
    /// What can be picked, the front one last.
    spots: Vec<Spot>,
    /// The corners of the case, for its shadow.
    hull: Vec<(f32, f32)>,
}

struct Spot {
    part: Part,
    /// Whether it is seen through the glass.
    behind: bool,
    outline: Vec<(f32, f32)>,
}

type Key = (Camera, bool, bool);

struct Build {
    camera: Camera,
    items: Vec<Item>,
}

const STILL: Pose = Pose { x: 0.0, y: 0.0, degrees: 0.0, scale: 1.0 };

impl Build {
    fn flat(&self, points: &[P3]) -> Vec<(f32, f32)> {
        points.iter().map(|p| self.camera.at(*p)).collect()
    }

    fn area(&self, points: &[P3]) -> Shape {
        through(self.flat(points), true)
    }

    fn fill_shape(&mut self, shape: &Shape, ink: Ink) {
        self.items.extend(filled(shape, &STILL, FillRule::EvenOdd).map(|path| Item { path, ink }));
    }

    fn stroke_shape(&mut self, shape: &Shape, width: f32, ink: Ink) {
        self.items.extend(stroked(shape, &STILL, width * self.camera.scale, true).map(|path| Item { path, ink }));
    }

    fn fill(&mut self, points: &[P3], color: u32) {
        self.fill_shape(&self.area(points), Ink::Flat(color, 1.0));
    }

    /// Filled, with ink around it.
    fn inked(&mut self, points: &[P3], color: u32, width: f32) {
        self.fill(points, color);
        self.outline(points, width);
    }

    fn outline(&mut self, points: &[P3], width: f32) {
        self.stroke_shape(&self.area(points), width, Ink::Flat(INK, 1.0));
    }

    fn light(&mut self, points: &[P3], part: Part, hue: f32, alpha: f32) {
        self.fill_shape(&self.area(points), Ink::Lit(part, hue, alpha));
    }

    fn line(&mut self, points: &[P3], width: f32, ink: Ink) {
        self.stroke_shape(&through(self.flat(points), false), width, ink);
    }

    /// Seven blades, each lit; around the hub a ring, and the light it throws.
    fn fan(&mut self, c: P3, axis: Axis, hue: f32) {
        let blade = |i: usize| {
            let turn = TAU * i as f32 / 7.0;
            let p = |r: f32, b: f32| on(c, axis, r * (turn + b).cos(), r * (turn + b).sin());
            let up = (0..=5).map(|j| p(17.0 + j as f32 * 7.2, j as f32 * 0.13));
            let down = (0..=5).rev().map(|j| p(17.0 + j as f32 * 7.2, j as f32 * 0.16 + 0.5));
            up.chain(down).collect::<Vec<_>>()
        };
        self.inked(&disc(c, axis, 61.0), METAL, 2.6);
        self.inked(&disc(c, axis, 55.0), BLACK, 1.6);
        for i in 0..7 {
            self.fill(&blade(i), FRAME);
        }
        for i in 0..7 {
            self.light(&blade(i), Part::Fans, hue + i as f32 * 51.0, 1.0);
        }
        self.light(&disc(c, axis, 61.0), Part::Fans, hue, 0.13);
        for i in 0..7 {
            self.outline(&blade(i), 1.6);
        }
        self.inked(&disc(c, axis, 20.0), PANEL, 2.0);
        self.fill(&disc(c, axis, 11.0), BLACK);
        let ring = self.area(&disc(c, axis, 13.0));
        self.stroke_shape(&ring, 3.0, Ink::Lit(Part::Fans, hue + 180.0, 1.0));
    }

    fn inside(&mut self, eye: f32) {
        self.fill(&rz(-205.0, (-200.0, 200.0), (-205.0, 205.0)), 0x2f2825);
        self.inked(&rx(-200.0, (-205.0, 205.0), (-205.0, 0.0)), 0x241e1b, 2.0);
        self.inked(&ry(205.0, (-200.0, 200.0), (-205.0, 0.0)), 0x1d1816, 2.0);
        for (x, y) in [((88.0, 134.0), (-12.0, 20.0)), ((66.0, 72.0), (-42.0, -10.0)), ((76.0, 79.0), (18.0, 34.0)), ((82.0, 85.0), (18.0, 34.0))] {
            self.fill(&rz(-204.0, x, y), BLACK);
        }
        // The motherboard, its red heatsink, and memory.
        self.inked(&rz(-198.0, (-192.0, 54.0), (-122.0, 126.0)), BLACK, 2.2);
        for i in 0..7 {
            let x = i as f32 * 13.0;
            self.fill(&rz(-192.0, (x - 70.0, x - 61.0), (98.0, 108.0)), METAL);
        }
        for i in 0..8 {
            self.fill(&disc([-112.0 + i as f32 * 19.0, 116.0, -188.0], Axis::Z, 3.6), 0x8a7d74);
        }
        for i in 0..5 {
            self.fill(&disc([-113.0, 20.0 + i as f32 * 19.0, -188.0], Axis::Z, 3.4), 0x8a7d74);
        }
        self.inked(&rx(-86.0, (6.0, 84.0), (-196.0, -170.0)), 0x5e1a14, 1.8);
        self.inked(&rz(-170.0, (-106.0, -86.0), (6.0, 84.0)), 0xa8382a, 1.8);
        for i in 1..9 {
            let y = 6.0 + i as f32 * 8.6;
            self.line(&[[-106.0, y, -170.0], [-86.0, y, -170.0]], 1.6, Ink::Flat(0x5e1a14, 1.0));
        }
        for x in [6.0, 19.0] {
            self.inked(&rx(x + 7.0, (-4.0, 128.0), (-196.0, -160.0)), BLACK, 1.6);
            self.inked(&rz(-160.0, (x, x + 7.0), (-4.0, 128.0)), METAL, 1.6);
        }
        for i in 0..5 {
            let q = i as f32;
            let cable = [
                [74.0 + q * 4.6, 112.0, -192.0], [66.0 + q * 4.6, 92.0, -170.0],
                [44.0 + q * 4.6, 66.0, -172.0], [50.0 + q * 4.4, 38.0, -190.0],
            ];
            self.line(&smooth(&cable), 4.4, Ink::Flat(if i % 2 == 1 { INK } else { FRAME }, 1.0));
        }
        self.fan([-196.0, 78.0, -98.0], Axis::X, 30.0);

        // The radiator and its two fans.
        self.inked(&ry(180.0, (-128.0, 134.0), (-158.0, -38.0)), SHADE, 2.0);
        self.inked(&rz(-38.0, (-128.0, 134.0), (180.0, 204.0)), WHITE, 2.4);
        for x in [-64.0, 66.0] {
            self.inked(&ry(154.0, (x - 62.0, x + 62.0), (-158.0, -38.0)), SHADE, 2.0);
            self.inked(&rz(-38.0, (x - 62.0, x + 62.0), (154.0, 180.0)), WHITE, 2.4);
            let bone = [(-54.0, 158.0), (-30.0, 167.0), (30.0, 167.0), (54.0, 158.0), (54.0, 176.0), (30.0, 171.0), (-30.0, 171.0), (-54.0, 176.0)];
            self.fill(&bone.map(|(a, y)| [x + a, y, -37.5]), SHADE);
        }
        self.fan([-64.0, 153.0, -98.0], Axis::Y, 200.0);
        self.fan([66.0, 153.0, -98.0], Axis::Y, 290.0);

        // The cover at the bottom, and what the card's fans throw on it.
        self.inked(&ry(-112.0, (-200.0, 200.0), (-205.0, -12.0)), 0x6e645e, 2.2);
        self.inked(&rz(-12.0, (-200.0, 200.0), (-208.0, -112.0)), COVER, 2.4);
        for (x, hue) in [(-128.0, 45.0), (-32.0, 330.0), (70.0, 205.0)] {
            for (r, alpha) in [(52.0, 0.3), (36.0, 0.5), (19.0, 1.0)] {
                self.light(&disc([x, -111.6, -98.0], Axis::Y, r), Part::CardFans, hue, alpha);
            }
        }
        let logo: [&[(f32, f32)]; 3] = [
            &[
                (617.0, 1502.0), (748.0, 1499.0), (734.0, 1530.0), (678.0, 1532.0), (700.0, 1564.0), (748.0, 1563.0),
                (778.0, 1498.0), (932.0, 1492.0), (916.0, 1523.0), (802.0, 1527.0), (770.0, 1597.0), (670.0, 1598.0),
            ],
            &[(800.0, 1545.0), (906.0, 1541.0), (894.0, 1563.0), (790.0, 1567.0)],
            &[(784.0, 1579.0), (886.0, 1575.0), (876.0, 1593.0), (776.0, 1597.0)],
        ];
        for piece in logo {
            let points: Vec<P3> = piece.iter().map(|(x, y)| photo(*x, y + 4.0 * 3.42, -11.6)).collect();
            self.fill(&points, BLACK);
        }
        if eye < FANS_UP_TO {
            for (y, hue) in [(-140.0, 20.0), (-18.0, 320.0), (104.0, 290.0)] {
                self.fan([170.0, y, -100.0], Axis::X, hue);
            }
        }
    }

    fn pump(&mut self, rainbow: bool) {
        let at = |z| [-40.0, 44.0, z];
        self.inked(&disc(at(-178.0), Axis::Z, 38.0), SHADE, 2.4);
        for i in 1..8 {
            self.fill(&disc(at(-178.0 + i as f32 * 6.6), Axis::Z, 37.4), SHADE);
        }
        self.inked(&disc(at(-125.0), Axis::Z, 38.0), WHITE, 2.4);
        self.inked(&disc(at(-124.5), Axis::Z, 31.0), BLACK, 1.6);
        for (r, alpha) in [(54.0, 0.13), (44.0, 0.2)] {
            self.light(&disc(at(-124.0), Axis::Z, r), Part::Fans, 300.0, alpha);
        }
        let n = if rainbow { 12 } else { 1 };
        for i in 0..n {
            let (from, to) = (TAU * i as f32 / n as f32, TAU * (i as f32 + 1.05) / n as f32);
            let ring = bow(at(-124.0), Axis::Z, 24.0, from, to, if rainbow { 4 } else { 40 });
            self.line(&ring, 9.0, Ink::Lit(Part::Fans, i as f32 * 30.0, 1.0));
        }
        self.fill(&disc(at(-123.5), Axis::Z, 9.0), WHITE);
        let hoses: [&[P3]; 2] = [
            &[
                [372.0, 440.0, -112.0], [366.0, 570.0, -112.0], [318.0, 700.0, -106.0], [300.0, 830.0, -104.0], [345.0, 940.0, -108.0],
                [470.0, 1004.0, -114.0], [610.0, 1006.0, -120.0], [712.0, 940.0, -126.0], [750.0, 850.0, -134.0],
            ],
            &[
                [310.0, 440.0, -72.0], [304.0, 560.0, -72.0], [284.0, 730.0, -74.0], [302.0, 880.0, -78.0], [390.0, 985.0, -84.0],
                [530.0, 1040.0, -90.0], [660.0, 1022.0, -100.0], [752.0, 940.0, -112.0], [772.0, 812.0, -126.0],
            ],
        ];
        for hose in hoses {
            let points: Vec<P3> = hose.iter().map(|[x, y, z]| photo(*x, *y, *z)).collect();
            let points = smooth(&points);
            for (width, color) in [(13.5, INK), (8.6, WHITE), (2.0, SHADE)] {
                self.line(&points, width, Ink::Flat(color, 1.0));
            }
        }
    }

    fn card(&mut self, eye: f32, rainbow: bool) {
        self.inked(&ry(-26.0, (-194.0, 128.0), (-190.0, -55.0)), SHADE, 2.4);
        if eye > 128.0 {
            self.inked(&rx(128.0, (-84.0, -26.0), (-190.0, -55.0)), 0x8a7d74, 2.4);
        }
        self.inked(&rz(-55.0, (-194.0, 128.0), (-84.0, -26.0)), WHITE, 2.6);
        let grille = [(-172.0, -40.0), (96.0, -40.0), (108.0, -46.0), (108.0, -64.0), (-172.0, -64.0)];
        self.inked(&grille.map(|(x, y)| [x, y, -54.9]), BLACK, 1.8);
        for (from, to, hue) in [(-172.0, -118.0, 40.0), (-118.0, -64.0, 190.0), (-64.0, -10.0, 220.0), (-10.0, 44.0, 320.0), (44.0, 106.0, 40.0)] {
            self.light(&rz(-54.8, (from, to), (-62.5, -45.0)), Part::CardFans, hue, 0.55);
        }
        for i in 0..34 {
            let x = -170.0 + i as f32 * 8.2;
            self.line(&[[x, -41.0, -54.7], [x, -63.0, -54.7]], 2.6, Ink::Flat(BLACK, 1.0));
        }
        let plate = [(-156.0, -66.0), (-145.0, -54.0), (-39.0, -54.0), (-28.0, -66.0), (-33.0, -82.0), (-151.0, -82.0)];
        self.inked(&plate.map(|(x, y)| [x, y, -54.5]), COVER, 2.0);
        self.inked(&rz(-54.4, (-143.0, -41.0), (-77.0, -59.0)), BLACK, 1.6);
        for (q, alpha) in [(13.0, 0.1), (7.0, 0.2)] {
            self.light(&rz(-54.2, (-143.0 - q, q - 41.0), (-77.0 - q, q - 59.0)), Part::Logo, 200.0, alpha);
        }
        let n = if rainbow { 8 } else { 1 };
        for i in 0..n {
            let (i, n) = (i as f32, n as f32);
            let end = -141.0 + 98.0 * (i + 1.04) / n - if i + 1.0 == n { 4.0 / n } else { 0.0 };
            self.light(&rz(-54.1, (-141.0 + 98.0 * i / n, end), (-75.0, -61.0)), Part::Logo, 225.0 - 175.0 * i / n, 1.0);
        }
        self.letters(LEGEND, [-132.0, -71.4, -54.0], Ink::Name);
        self.letters(RADEON, [62.0, -77.5, -54.0], Ink::Flat(COVER, 1.0));
        for i in 0..4 {
            let q = i as f32;
            let cable = [
                [-14.0 + q * 4.4, -30.0, -52.0], [-24.0 + q * 4.4, -58.0, -34.0],
                [-46.0 + q * 5.0, -92.0, -32.0], [-50.0 + q * 5.0, -106.0, -44.0],
            ];
            self.line(&smooth(&cable), 5.0, Ink::Flat(if i % 2 == 1 { FRAME } else { INK }, 1.0));
        }
        for i in 0..3 {
            let q = i as f32;
            let cable = [
                [14.0 + q * 2.4, -30.0, -52.0], [2.0 + q * 3.0, -58.0, -36.0], [4.0 + q * 3.0, -82.0, -32.0], [18.0, -92.0 + q * 3.6, -32.0],
                [32.0 - q * 3.0, -76.0, -34.0], [30.0 - q * 2.0, -48.0, -40.0], [22.0 - q * 1.4, -30.0, -52.0],
            ];
            self.line(&smooth(&cable), 3.8, Ink::Flat(if i % 2 == 1 { FRAME } else { INK }, 1.0));
        }
    }

    /// Letters that lie on the card, from this corner on.
    fn letters(&mut self, d: &str, from: P3, ink: Ink) {
        let [x, y, z] = from;
        let (o, a, b) = (self.camera.at(from), self.camera.at([x + 1.0, y, z]), self.camera.at([x, y - 1.0, z]));
        let (a, b) = ((a.0 - o.0, a.1 - o.1), (b.0 - o.0, b.1 - o.1));
        let at = |u: f32, v: f32| (o.0 + u * a.0 + v * b.0, o.1 + u * a.1 + v * b.1);
        let shape: Shape = parse(d)
            .into_iter()
            .map(|seg| match seg {
                Seg::Move(u, v) => Seg::Move(at(u, v).0, at(u, v).1),
                Seg::Line(u, v) => Seg::Line(at(u, v).0, at(u, v).1),
                Seg::Cubic([a, b, c, d, e, f]) => {
                    let (p, q, r) = (at(a, b), at(c, d), at(e, f));
                    Seg::Cubic([p.0, p.1, q.0, q.1, r.0, r.1])
                }
                Seg::Close => Seg::Close,
            })
            .collect();
        self.items.extend(filled(&shape, &STILL, FillRule::NonZero).map(|path| Item { path, ink }));
    }

    fn frame(&mut self) {
        let glare: [&[(f32, f32)]; 2] = [
            &[(-184.0, 40.0), (-184.0, 192.0), (-60.0, 192.0), (-150.0, -203.0), (-184.0, -203.0)],
            &[(-36.0, 192.0), (-10.0, 192.0), (-100.0, -203.0), (-126.0, -203.0)],
        ];
        for (points, alpha) in glare.into_iter().zip([0.06, 0.04]) {
            let points: Vec<P3> = points.iter().map(|(x, y)| [*x, *y, 0.0]).collect();
            self.fill_shape(&self.area(&points), Ink::Flat(0xffffff, alpha));
        }
        let outer = [[205.0, -215.0, 0.0], [205.0, 215.0, 0.0], [-205.0, 215.0, 0.0], [-205.0, -215.0, 0.0]];
        let shape = [self.area(&outer), self.area(&HOLE)].concat();
        for paint in shade(&shape, &STILL, Slope::in_box(&shape, 0.0, 0.0, 1.0, 0.0), [0x1d1816, 0x2f2825, 0x1a1513], 0.5) {
            self.fill_shape(&shape, Ink::Frame(paint));
        }
        self.stroke_shape(&shape, 3.0, Ink::Flat(INK, 1.0));
        self.inked(&rz(0.0, (-205.0, 205.0), (213.0, 221.0)), WHITE, 2.6);
        self.inked(&rz(0.0, (-205.0, 205.0), (-222.0, -213.0)), SHADE, 2.6);
        self.line(&[[-194.0, 150.0, 0.5], [-194.0, 202.0, 0.5], [-120.0, 202.0, 0.5]], 1.7, Ink::Edge);
        self.line(&[[178.0, -150.0, 0.5], [178.0, -205.0, 0.5], [90.0, -205.0, 0.5]], 1.7, Ink::Edge);
    }

    /// Three fans behind a mesh.
    fn front(&mut self, eye: f32) {
        let shown = ((eye - FRONT_FROM) / 60.0).min(1.0);
        const FANS: [(f32, f32); 3] = [(-132.0, 20.0), (-10.0, 320.0), (112.0, 290.0)];
        self.inked(&rx(205.0, (-222.0, 221.0), (-210.0, 0.0)), BLACK, 3.0);
        for (y, hue) in FANS {
            self.fan([204.6, y, -105.0], Axis::X, hue);
        }
        let mut mesh = self.area(&front_panel());
        for j in 0..36 {
            for i in 0..16 {
                let z = -195.0 + i as f32 * 11.8 + if j % 2 == 1 { 5.9 } else { 0.0 };
                let y = -199.0 + j as f32 * 11.4;
                if z <= -13.0 {
                    mesh.extend(self.area(&bow([205.0, y, z], Axis::X, 5.3, 0.0, TAU * 5.0 / 6.0, 5)));
                }
            }
        }
        self.fill_shape(&mesh, Ink::Flat(FRAME, shown));
        for (y, hue) in FANS {
            let c = [205.0, y, -105.0];
            for i in 0..7 {
                let turn = TAU * i as f32 / 7.0;
                let p = |r: f32, b: f32| on(c, Axis::X, r * (turn + b).cos(), r * (turn + b).sin());
                let up = (0..=5).map(|j| p(22.0 + j as f32 * 6.2, j as f32 * 0.13 + 0.1));
                let down = (0..=5).rev().map(|j| p(22.0 + j as f32 * 6.2, j as f32 * 0.16 + 0.6));
                self.light(&up.chain(down).collect::<Vec<_>>(), Part::Fans, hue + i as f32 * 51.0, 0.55 * shown);
            }
            self.light(&disc(c, Axis::X, 64.0), Part::Fans, hue, 0.14 * shown);
        }
        self.outline(&front_panel(), 2.4);
        self.inked(&rx(205.0, (213.0, 221.0), (-210.0, 0.0)), WHITE, 2.6);
        self.inked(&rx(205.0, (-222.0, -213.0), (-210.0, 0.0)), SHADE, 2.6);
        self.line(&[[205.2, 206.0, -196.0], [205.2, 206.0, -60.0]], 1.7, Ink::Edge);
    }

    fn feet(&mut self) {
        for x in [-150.0, 158.0] {
            let foot = [(-17.0, -222.0), (17.0, -222.0), (14.0, -237.0), (-14.0, -237.0)];
            self.inked(&foot.map(|(a, y)| [x + a, y, -18.0]), SHADE, 2.6);
        }
    }
}

/// Through the glass.
const HOLE: [P3; 4] = [[-184.0, -203.0, 0.0], [-184.0, 192.0, 0.0], [168.0, 192.0, 0.0], [168.0, -203.0, 0.0]];

fn front_panel() -> Vec<P3> {
    rx(205.0, (-207.0, 207.0), (-201.0, -9.0))
}

/// A point of the photo that the hoses were taken from.
fn photo(x: f32, y: f32, z: f32) -> P3 {
    [(x - 760.0) / 3.42, 205.0 - (y - 270.0) / 3.42, z]
}

/// How bright a light is `now` seconds after it was lit.
pub fn level(lamp: &Lamp, now: f32) -> f32 {
    use super::motion::{EASE_IN_OUT, bezier};
    let bright = f32::from(lamp.brightness) / 100.0;
    let phase = (now / lamp.seconds.max(0.1)).fract();
    // Between the marks it goes over in a straight line, like the design.
    let blink = |marks: &[(f32, bool)]| {
        let of = |on: bool| if on { bright } else { 0.05 };
        let next = marks.iter().position(|m| m.0 > phase);
        match next {
            Some(0) => of(marks[0].1),
            Some(i) => {
                let ((a, from), (b, to)) = (marks[i - 1], marks[i]);
                of(from) + (of(to) - of(from)) * (phase - a) / (b - a)
            }
            None => of(marks[marks.len() - 1].1),
        }
    };
    match lamp.effect {
        Effect::Off => 0.0,
        Effect::Solid | Effect::Cycle | Effect::Rainbow => bright,
        Effect::Breathing => bright + (0.1 - bright) * bezier(EASE_IN_OUT, 1.0 - (2.0 * phase - 1.0).abs()),
        Effect::Flash => blink(&[(0.0, true), (0.46, true), (0.5, false), (0.96, false), (1.0, true)]),
        Effect::DoubleFlash => blink(&[
            (0.0, true), (0.08, true), (0.12, false), (0.2, false), (0.24, true), (0.32, true), (0.36, false), (0.96, false), (1.0, true),
        ]),
    }
}

fn tint(lamp: &Lamp, hue: f32, now: f32) -> Hsla {
    let phase = (now / lamp.seconds.max(0.1)).fract();
    match lamp.effect {
        Effect::Rainbow => gpui::hsla((hue / 360.0 + phase).rem_euclid(1.0), 0.92, 0.62, 1.0),
        Effect::Cycle => cycle_color(phase),
        _ => from_bytes(lamp.color),
    }
}

impl Scene {
    fn key(camera: Camera, lights: &Lights) -> Key {
        (camera, lights.fans.effect == Effect::Rainbow, lights.logo.effect == Effect::Rainbow)
    }

    /// Whether this still shows the PC from there.
    pub fn fits(&self, camera: Camera, lights: &Lights) -> bool {
        self.key == Self::key(camera, lights)
    }

    pub fn new(camera: Camera, lights: &Lights) -> Self {
        let key = Self::key(camera, lights);
        let eye = FAR * camera.yaw.sin();
        let mut b = Build { camera, items: Vec::new() };
        b.inside(eye);
        b.pump(key.1);
        b.card(eye, key.2);
        let glass = b.items.len();
        b.frame();
        if eye > FRONT_FROM {
            b.front(eye);
        }
        b.feet();

        let behind = |part, points: &[P3]| Spot { part, behind: true, outline: b.flat(points) };
        let mut spots = vec![
            behind(Part::Fans, &disc([-196.0, 78.0, -98.0], Axis::X, 60.0)),
            behind(Part::Fans, &disc([-64.0, 153.0, -98.0], Axis::Y, 60.0)),
            behind(Part::Fans, &disc([66.0, 153.0, -98.0], Axis::Y, 60.0)),
            behind(Part::Fans, &disc([-40.0, 44.0, -124.0], Axis::Z, 37.0)),
            behind(Part::CardFans, &rz(-55.0, (-194.0, 128.0), (-84.0, -26.0))),
            behind(Part::CardFans, &ry(-112.0, (-190.0, 160.0), (-190.0, -30.0))),
            behind(Part::Logo, &rz(-54.0, (-156.0, -28.0), (-82.0, -54.0))),
        ];
        if eye > FRONT_FROM {
            spots.push(Spot { part: Part::Fans, behind: false, outline: b.flat(&front_panel()) });
        }
        let corners: Vec<P3> = [-205.0, 205.0]
            .into_iter()
            .flat_map(|x| [-222.0, 221.0].into_iter().flat_map(move |y| [-210.0, 0.0].map(|z| [x, y, z])))
            .collect();
        let hull = hull(b.flat(&corners));
        Self { key, glass, hole: b.flat(&HOLE), spots, hull, items: b.items }
    }

    /// The part of the lights under a point of the window.
    pub fn part_at(&self, x: f32, y: f32) -> Option<Part> {
        let through_glass = inside(&self.hole, x, y);
        let hit = |s: &&Spot| (through_glass || !s.behind) && inside(&s.outline, x, y);
        self.spots.iter().rev().find(hit).map(|s| s.part)
    }

    /// `marked` parts get an outline in the colour of the page.
    pub fn paint(&self, window: &mut Window, lights: &Lights, page: Hsla, marked: &[Part], now: f32) {
        self.paint_shadow(window);
        for (i, item) in self.items.iter().enumerate() {
            if i == self.glass {
                self.paint_marks(window, page, marked, true);
            }
            let paint = match item.ink {
                Ink::Flat(color, alpha) => solid_background(rgba(color, alpha)),
                Ink::Edge => solid_background(mix(page, rgb(0x4d423d), 0.55)),
                Ink::Name if lights.logo.effect == Effect::Off => solid_background(rgb(0x6e645e)),
                Ink::Name => solid_background(rgb(BLACK)),
                Ink::Frame(paint) => paint,
                Ink::Lit(part, hue, alpha) => {
                    let lamp = lights.of(part);
                    let alpha = alpha * level(lamp, now);
                    if alpha <= 0.0 {
                        continue;
                    }
                    solid_background(tint(lamp, hue, now).alpha(alpha))
                }
            };
            window.paint_path(item.path.clone(), paint);
        }
        self.paint_marks(window, page, marked, false);
    }

    fn paint_marks(&self, window: &mut Window, page: Hsla, marked: &[Part], glass: bool) {
        for spot in &self.spots {
            if spot.behind == glass
                && marked.contains(&spot.part)
                && let Some(path) = stroked(&through(spot.outline.iter().copied(), true), &STILL, 4.0, true)
            {
                window.paint_path(path, page);
            }
        }
    }

    /// A blur of 16, as many thin layers of the case's outline.
    fn paint_shadow(&self, window: &mut Window) {
        const STEP: f32 = 3.0;
        const STEPS: i32 = 11;
        // Blurring rounds the corners off, so all layers grow from the innermost one.
        let deep = STEPS as f32 * STEP;
        let core = grown(&self.hull, -deep);
        let mut dark = 0.0;
        for i in (-STEPS..=STEPS).rev() {
            let far = i as f32 * STEP;
            let wanted = 0.46 * share_beyond(far / 16.0);
            let alpha = 1.0 - (1.0 - wanted) / (1.0 - dark);
            dark = wanted;
            let outline = grown(&core, far + deep).into_iter().map(|(x, y)| (x, y + 18.0));
            if let Some(path) = filled(&through(outline, true), &STILL, FillRule::NonZero) {
                window.paint_path(path, rgba(0x280e04, alpha));
            }
        }
    }
}

/// How much of a bell curve lies beyond `x`.
fn share_beyond(x: f32) -> f32 {
    // Close enough to the real thing, which has no formula.
    1.0 / (1.0 + (1.702 * x).exp())
}

/// The outline around all points, clockwise on the screen.
fn hull(mut points: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let turn = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let half = |points: &mut dyn Iterator<Item = &(f32, f32)>| {
        let mut out: Vec<(f32, f32)> = Vec::new();
        for p in points {
            while out.len() > 1 && turn(out[out.len() - 2], out[out.len() - 1], *p) <= 0.0 {
                out.pop();
            }
            out.push(*p);
        }
        out.pop();
        out
    };
    let mut out = half(&mut points.iter());
    out.extend(half(&mut points.iter().rev()));
    out
}

/// A clockwise outline moved outwards, with round corners, or inwards.
fn grown(points: &[(f32, f32)], by: f32) -> Vec<(f32, f32)> {
    let n = points.len();
    let mut out = Vec::new();
    for i in 0..n {
        let (before, (x, y), after) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
        // The way out from an edge.
        let angle = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).atan2(b.1 - a.1);
        let (a, b) = (angle(before, (x, y)), angle((x, y), after));
        let turn = (b - a + PI).rem_euclid(TAU) - PI;
        if by >= 0.0 {
            for j in 0..=8 {
                let (s, c) = (a + turn * j as f32 / 8.0).sin_cos();
                out.push((x + by * c, y + by * s));
            }
        } else {
            let (s, c) = (a + turn / 2.0).sin_cos();
            let far = by / (turn / 2.0).cos().max(0.3);
            out.push((x + far * c, y + far * s));
        }
    }
    out
}

/// "STEEL LEGEND" and "RADEON" as outlines, because type cannot be painted at a slant.
#[rustfmt::skip]
const LEGEND: &str = "M3.77 0.17C3.25 0.17 2.77 0.11 2.32 -0.01C1.88 -0.13 1.49 -0.31 1.14 -0.54C0.80 -0.77 0.51 -1.07 0.28 -1.42L1.85 -2.21C2.09 -1.92 2.39 -1.70 2.74 -1.54C3.09 -1.39 3.47 -1.31 3.88 -1.31C4.22 -1.31 4.48 -1.36 4.65 -1.47C4.82 -1.58 4.90 -1.72 4.90 -1.89C4.90 -2.00 4.86 -2.09 4.79 -2.18C4.71 -2.27 4.57 -2.35 4.35 -2.43C4.14 -2.50 3.84 -2.57 3.45 -2.64C2.72 -2.77 2.14 -2.94 1.71 -3.14C1.29 -3.34 0.98 -3.58 0.80 -3.87C0.63 -4.15 0.54 -4.47 0.54 -4.83C0.54 -5.23 0.67 -5.59 0.93 -5.92C1.19 -6.24 1.56 -6.50 2.05 -6.69C2.54 -6.88 3.12 -6.97 3.78 -6.97C4.54 -6.97 5.18 -6.85 5.71 -6.62C6.23 -6.39 6.65 -6.08 6.95 -5.71L5.38 -4.83C5.16 -5.05 4.90 -5.21 4.58 -5.30C4.26 -5.39 3.95 -5.44 3.64 -5.44C3.32 -5.44 3.07 -5.39 2.89 -5.30C2.71 -5.21 2.62 -5.07 2.62 -4.90C2.62 -4.74 2.71 -4.61 2.90 -4.50C3.10 -4.40 3.47 -4.30 4.03 -4.20C4.75 -4.07 5.33 -3.90 5.77 -3.71C6.21 -3.52 6.54 -3.28 6.75 -3.00C6.96 -2.71 7.06 -2.37 7.06 -1.96C7.06 -1.55 6.93 -1.18 6.66 -0.86C6.39 -0.54 6.01 -0.29 5.52 -0.10C5.03 0.08 4.45 0.17 3.77 0.17ZM9.97 0.00L9.97 -6.14L12.05 -6.14L12.05 0.00ZM7.44 -5.24L7.44 -6.81L14.61 -6.81L14.61 -5.24ZM16.71 -2.64L16.71 -4.18L20.31 -4.18L20.31 -2.64ZM16.67 -5.27L17.45 -5.95L17.45 -0.80L16.61 -1.55L21.00 -1.55L21.00 0.00L15.39 0.00L15.39 -6.81L21.00 -6.81L21.00 -5.27ZM23.47 -2.64L23.47 -4.18L27.07 -4.18L27.07 -2.64ZM23.43 -5.27L24.21 -5.95L24.21 -0.80L23.37 -1.55L27.76 -1.55L27.76 0.00L22.14 0.00L22.14 -6.81L27.76 -6.81L27.76 -5.27ZM34.28 0.00L28.89 0.00L28.89 -6.81L30.96 -6.81L30.96 -0.88L30.39 -1.57L34.28 -1.57ZM43.90 0.00L38.51 0.00L38.51 -6.81L40.58 -6.81L40.58 -0.88L40.00 -1.57L43.90 -1.57ZM46.13 -2.64L46.13 -4.18L49.73 -4.18L49.73 -2.64ZM46.09 -5.27L46.87 -5.95L46.87 -0.80L46.03 -1.55L50.42 -1.55L50.42 0.00L44.80 0.00L44.80 -6.81L50.42 -6.81L50.42 -5.27ZM55.57 0.13C54.68 0.13 53.91 -0.02 53.24 -0.32C52.58 -0.61 52.06 -1.02 51.69 -1.54C51.32 -2.07 51.14 -2.66 51.14 -3.33C51.14 -3.87 51.24 -4.36 51.45 -4.80C51.67 -5.24 51.97 -5.62 52.36 -5.94C52.75 -6.25 53.22 -6.50 53.77 -6.67C54.31 -6.84 54.91 -6.93 55.57 -6.93C56.56 -6.93 57.39 -6.76 58.05 -6.42C58.71 -6.09 59.21 -5.60 59.55 -4.97L57.69 -4.35C57.45 -4.69 57.15 -4.94 56.80 -5.11C56.46 -5.28 56.04 -5.36 55.57 -5.36C55.11 -5.36 54.71 -5.28 54.37 -5.12C54.02 -4.95 53.74 -4.72 53.54 -4.42C53.34 -4.12 53.24 -3.76 53.24 -3.33C53.24 -2.94 53.34 -2.60 53.54 -2.31C53.74 -2.01 54.01 -1.78 54.36 -1.62C54.70 -1.46 55.10 -1.38 55.55 -1.38C55.97 -1.38 56.33 -1.44 56.64 -1.55C56.96 -1.67 57.20 -1.84 57.39 -2.05C57.58 -2.26 57.69 -2.52 57.74 -2.83L58.40 -2.34L55.39 -2.34L55.39 -3.77L59.63 -3.77C59.66 -3.66 59.69 -3.53 59.70 -3.40C59.72 -3.27 59.73 -3.13 59.73 -3.00C59.73 -2.52 59.62 -2.09 59.39 -1.70C59.16 -1.31 58.86 -0.98 58.46 -0.71C58.07 -0.44 57.63 -0.23 57.13 -0.09C56.63 0.06 56.11 0.13 55.57 0.13ZM61.95 -2.64L61.95 -4.18L65.55 -4.18L65.55 -2.64ZM61.91 -5.27L62.69 -5.95L62.69 -0.80L61.85 -1.55L66.24 -1.55L66.24 0.00L60.62 0.00L60.62 -6.81L66.24 -6.81L66.24 -5.27ZM73.07 0.00L68.61 -4.81L69.44 -4.99L69.44 0.00L67.38 0.00L67.38 -6.81L69.29 -6.81L73.68 -2.04L72.90 -1.90L72.90 -6.81L74.97 -6.81L74.97 0.00ZM76.29 0.00L76.29 -6.81L79.39 -6.81C80.31 -6.81 81.10 -6.67 81.75 -6.41C82.41 -6.13 82.91 -5.75 83.26 -5.24C83.61 -4.73 83.78 -4.12 83.78 -3.41C83.78 -2.69 83.61 -2.08 83.25 -1.57C82.90 -1.06 82.40 -0.68 81.74 -0.41C81.08 -0.14 80.30 -0.00 79.38 0.00ZM78.36 -0.90L77.50 -1.57L79.24 -1.57C79.73 -1.57 80.16 -1.63 80.52 -1.76C80.88 -1.88 81.16 -2.08 81.36 -2.35C81.56 -2.62 81.66 -2.98 81.66 -3.41C81.66 -3.84 81.57 -4.19 81.37 -4.46C81.17 -4.73 80.90 -4.92 80.53 -5.05C80.17 -5.18 79.74 -5.24 79.25 -5.24L77.41 -5.24L78.36 -5.69Z";
#[rustfmt::skip]
const RADEON: &str = "M0.48 0.00L0.48 -6.40L2.85 -6.40C3.31 -6.40 3.73 -6.31 4.10 -6.13C4.47 -5.95 4.76 -5.69 4.98 -5.35C5.20 -5.01 5.31 -4.60 5.31 -4.12C5.31 -3.63 5.20 -3.21 4.98 -2.88C4.76 -2.54 4.47 -2.28 4.10 -2.11C3.73 -1.93 3.31 -1.84 2.85 -1.84L1.65 -1.84L1.65 -3.31L2.76 -3.31C3.08 -3.31 3.33 -3.38 3.50 -3.52C3.67 -3.65 3.76 -3.85 3.76 -4.12C3.76 -4.38 3.67 -4.58 3.50 -4.72C3.33 -4.86 3.08 -4.93 2.76 -4.93L1.65 -4.93L2.00 -5.25L2.00 0.00ZM3.71 0.00L2.40 -2.58L4.06 -2.58L5.38 0.00ZM9.86 -2.49L12.72 -2.49L12.72 -1.08L9.86 -1.08ZM8.39 0.00L10.66 -6.40L12.27 -6.40L14.37 0.00L12.84 0.00L11.18 -5.36L11.74 -5.36L9.92 0.00ZM17.66 0.00L17.66 -6.40L19.94 -6.40C20.62 -6.40 21.20 -6.27 21.68 -6.02C22.17 -5.77 22.53 -5.40 22.79 -4.93C23.05 -4.45 23.18 -3.88 23.18 -3.21C23.18 -2.53 23.05 -1.95 22.79 -1.48C22.53 -1.00 22.16 -0.63 21.67 -0.38C21.19 -0.13 20.61 -0.00 19.93 0.00ZM19.18 -0.85L18.55 -1.48L19.83 -1.48C20.19 -1.48 20.51 -1.53 20.78 -1.65C21.04 -1.77 21.25 -1.95 21.40 -2.21C21.54 -2.47 21.62 -2.80 21.62 -3.21C21.62 -3.61 21.54 -3.93 21.40 -4.19C21.26 -4.44 21.05 -4.63 20.78 -4.75C20.52 -4.87 20.20 -4.93 19.84 -4.93L18.49 -4.93L19.18 -5.35ZM27.54 -2.48L27.54 -3.93L30.19 -3.93L30.19 -2.48ZM27.51 -4.95L28.08 -5.59L28.08 -0.75L27.46 -1.46L30.70 -1.46L30.70 0.00L26.56 0.00L26.56 -6.40L30.70 -6.40L30.70 -4.95ZM33.97 -3.20C33.97 -3.68 34.04 -4.13 34.20 -4.54C34.36 -4.94 34.58 -5.29 34.87 -5.59C35.16 -5.89 35.51 -6.12 35.92 -6.28C36.32 -6.44 36.76 -6.52 37.25 -6.52C37.73 -6.52 38.17 -6.44 38.58 -6.28C38.98 -6.12 39.33 -5.89 39.62 -5.59C39.92 -5.29 40.14 -4.94 40.30 -4.54C40.46 -4.13 40.54 -3.68 40.54 -3.20C40.54 -2.71 40.46 -2.27 40.30 -1.86C40.14 -1.45 39.92 -1.10 39.62 -0.80C39.33 -0.51 38.98 -0.28 38.58 -0.12C38.17 0.04 37.73 0.12 37.25 0.12C36.76 0.12 36.32 0.04 35.92 -0.12C35.51 -0.28 35.16 -0.51 34.87 -0.80C34.58 -1.10 34.36 -1.45 34.20 -1.86C34.04 -2.27 33.97 -2.71 33.97 -3.20ZM35.52 -3.20C35.52 -2.82 35.59 -2.50 35.74 -2.22C35.88 -1.95 36.09 -1.74 36.35 -1.60C36.62 -1.45 36.91 -1.38 37.25 -1.38C37.59 -1.38 37.89 -1.45 38.15 -1.60C38.41 -1.74 38.61 -1.95 38.76 -2.23C38.91 -2.50 38.98 -2.83 38.98 -3.21C38.98 -3.58 38.91 -3.90 38.76 -4.17C38.61 -4.44 38.41 -4.65 38.15 -4.80C37.89 -4.95 37.59 -5.02 37.25 -5.02C36.91 -5.02 36.62 -4.95 36.35 -4.80C36.09 -4.65 35.88 -4.44 35.74 -4.17C35.59 -3.90 35.52 -3.57 35.52 -3.20ZM48.11 0.00L44.83 -4.52L45.44 -4.69L45.44 0.00L43.92 0.00L43.92 -6.40L45.33 -6.40L48.56 -1.92L47.99 -1.79L47.99 -6.40L49.51 -6.40L49.51 0.00Z";

#[cfg(test)]
mod tests {
    use super::*;

    fn lights(effect: Effect) -> Lights {
        let lamp = Lamp { effect, ..Lamp::default() };
        Lights { fans: lamp, logo: lamp, card_fans: lamp }
    }

    fn scene(yaw: f32) -> (Camera, Scene) {
        let camera = Camera { x: 640.0, y: 454.0, scale: 1.13, yaw };
        (camera, Scene::new(camera, &lights(Effect::Solid)))
    }

    #[test]
    fn every_part_is_found_where_it_is() {
        for yaw in [0.12, 0.62, 0.74] {
            let (camera, scene) = scene(yaw);
            let part_at = |p| {
                let (x, y) = camera.at(p);
                scene.part_at(x, y)
            };
            assert_eq!(part_at([-40.0, 44.0, -124.0]), Some(Part::Fans), "the pump at {yaw}");
            assert_eq!(part_at([-134.0, -68.0, -54.0]), Some(Part::Logo));
            assert_eq!(part_at([-176.0, -33.0, -54.0]), Some(Part::CardFans));
            assert_eq!(part_at([0.0, -160.0, 0.0]), None, "the cover");
            // The front only shows once the PC is turned.
            let front = scene.part_at(camera.at([205.0, -10.0, -105.0]).0, camera.at([205.0, -10.0, -105.0]).1);
            assert_eq!(front, (yaw > 0.5).then_some(Part::Fans));
        }
    }

    #[test]
    fn lights_do_what_they_say() {
        let lamp = |effect| Lamp { effect, seconds: 4.0, brightness: 80, ..Lamp::default() };
        assert_eq!(level(&lamp(Effect::Off), 1.0), 0.0);
        assert_eq!(level(&lamp(Effect::Solid), 1.0), 0.8);
        assert!((level(&lamp(Effect::Breathing), 2.0) - 0.1).abs() < 0.01);
        assert_eq!([0.0, 1.0, 2.5, 3.0].map(|t| level(&lamp(Effect::Flash), t)), [0.8, 0.8, 0.05, 0.05]);
        assert_eq!([0.2, 0.6, 1.1, 2.0].map(|t| level(&lamp(Effect::DoubleFlash), t)), [0.8, 0.05, 0.8, 0.05]);
        assert_ne!(tint(&lamp(Effect::Rainbow), 0.0, 0.0), tint(&lamp(Effect::Rainbow), 0.0, 1.0));
    }

    #[test]
    fn the_shadow_grows_around_the_case() {
        let square = hull(vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (5.0, 5.0)]);
        assert_eq!(square.len(), 4);
        let reach = |by| grown(&square, by).iter().fold(f32::MIN, |m, p| m.max(p.0));
        assert!((reach(3.0) - 13.0).abs() < 0.01 && (reach(-3.0) - 7.0).abs() < 0.01);
        assert!((share_beyond(0.0) - 0.5).abs() < 0.001 && share_beyond(2.0) < 0.04);
    }
}

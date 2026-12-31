//! Values that ease to a new target, the way CSS transitions do.

use std::collections::HashMap;
use std::time::Duration;

/// A CSS `cubic-bezier()` curve.
pub type Curve = [f32; 4];
/// How the mouse and the disc move between pages.
pub const GLIDE: Curve = [0.3, 0.9, 0.25, 1.0];
/// Round buttons overshoot a little when pointed at.
pub const BOUNCE: Curve = [0.2, 0.9, 0.3, 1.3];
pub const EASE: Curve = [0.25, 0.1, 0.25, 1.0];
pub const EASE_IN_OUT: Curve = [0.42, 0.0, 0.58, 1.0];

pub fn bezier([x1, y1, x2, y2]: Curve, x: f32) -> f32 {
    if x <= 0.0 || x >= 1.0 {
        return x.clamp(0.0, 1.0);
    }
    let at = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..20 {
        let t = (low + high) / 2.0;
        if at(x1, x2, t) < x { low = t } else { high = t }
    }
    at(y1, y2, (low + high) / 2.0)
}

struct Tween {
    from: f32,
    to: f32,
    start: Duration,
}

/// Every moving value in the window, by name. A value seen for the first time does not move.
#[derive(Default)]
pub struct Motion {
    tweens: HashMap<String, Tween>,
    pub now: Duration,
    /// Go straight to every target: the window is being resized, or Windows' animations are off.
    pub still: bool,
    /// Whether anything asked for this frame has yet to arrive.
    pub moving: bool,
}

impl Motion {
    pub fn to(&mut self, name: impl Into<String>, target: f32, seconds: f32, curve: Curve) -> f32 {
        let now = self.now;
        let tween = self
            .tweens
            .entry(name.into())
            .or_insert(Tween { from: target, to: target, start: now });
        let value = |t: &Tween| {
            let share = now.saturating_sub(t.start).as_secs_f32() / seconds;
            if share >= 1.0 { t.to } else { t.from + (t.to - t.from) * bezier(curve, share) }
        };
        if self.still {
            *tween = Tween { from: target, to: target, start: now };
        } else if tween.to != target {
            *tween = Tween { from: value(tween), to: target, start: now };
        }
        let value = value(tween);
        self.moving |= tween.from != tween.to && now.saturating_sub(tween.start).as_secs_f32() < seconds;
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_ease_retarget_and_stop() {
        let mut m = Motion::default();
        let to = |m: &mut Motion, ms, target| {
            m.now = Duration::from_millis(ms);
            m.moving = false;
            m.to("x", target, 1.0, [0.0, 0.0, 1.0, 1.0])
        };
        assert_eq!(to(&mut m, 0, 10.0), 10.0);
        assert!(!m.moving);
        assert_eq!(to(&mut m, 0, 20.0), 10.0);
        assert!((to(&mut m, 500, 20.0) - 15.0).abs() < 0.01 && m.moving);
        // Turning back half-way starts from where it is.
        assert!((to(&mut m, 500, 10.0) - 15.0).abs() < 0.01);
        assert_eq!(to(&mut m, 1500, 10.0), 10.0);
        assert!(!m.moving);
        m.still = true;
        assert_eq!(to(&mut m, 1500, 50.0), 50.0);
        assert!(!m.moving);
    }
}

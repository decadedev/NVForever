//! FALLOUT RP's action wheel (BACKLOG A12): the model. Holding the wheel key opens a ring
//! of the actions available where the player stands (work the object under the crosshair,
//! the RP windows, emotes); the mouse points at one and letting go does it. A click does it
//! too, Esc or the right button closes the wheel doing nothing.
//!
//! The pointer is the mouse's motion added up and kept within [`REACH`] of the centre, as the
//! game's weapon wheel reads it; inside [`DEAD_ZONE`] nothing is picked. Slices go clockwise
//! from the top. No Bevy here: `super::draw` draws it, `super::menus` fills and works it.

/// How far the pointer goes from the centre, interface units.
pub const REACH: f32 = 160.0;
/// Inside this nothing is picked.
pub const DEAD_ZONE: f32 = 40.0;
/// Seconds the key is held before the wheel opens (a tap does nothing).
pub const HOLD: f32 = 0.18;
/// The ring's radii, interface units.
pub const INNER: f32 = 90.0;
pub const OUTER: f32 = 250.0;

/// One action on the wheel.
use super::kit::{FaceKind, Ink, Measure, Piece, Rect};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slice<A> {
    pub label: String,
    /// Shown dim and not picked when false (no object to work, not in a session).
    pub enabled: bool,
    pub action: A,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wheel<A> {
    pub slices: Vec<Slice<A>>,
    pub pointer: (f32, f32),
    pub picked: Option<usize>,
}

/// The angle of slice `i` of `n`, degrees clockwise from the top.
pub fn angle_of(i: usize, n: usize) -> f32 {
    360.0 * i as f32 / n.max(1) as f32
}

/// The slice of `n` a point (y down) lies in, by its angle.
pub fn slice_at(p: (f32, f32), n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    // Clockwise from the top with y down: atan2(x, -y).
    let deg = p.0.atan2(-p.1).to_degrees().rem_euclid(360.0);
    let width = 360.0 / n as f32;
    (((deg + width / 2.0) / width).floor() as usize) % n
}

/// Where a slice's label centres, from the wheel's centre.
pub fn label_at(i: usize, n: usize) -> (f32, f32) {
    let a = angle_of(i, n).to_radians();
    let r = (INNER + OUTER) / 2.0;
    (r * a.sin(), -r * a.cos())
}

impl<A: Clone> Wheel<A> {
    pub fn new(slices: Vec<Slice<A>>) -> Wheel<A> {
        Wheel { slices, pointer: (0.0, 0.0), picked: None }
    }

    /// The mouse moved by `d` (interface units).
    pub fn moved(&mut self, d: (f32, f32)) {
        let (x, y) = (self.pointer.0 + d.0, self.pointer.1 + d.1);
        let len = (x * x + y * y).sqrt();
        self.pointer = if len > REACH { (x / len * REACH, y / len * REACH) } else { (x, y) };
        self.picked = if len < DEAD_ZONE || self.slices.is_empty() {
            None
        } else {
            let i = slice_at(self.pointer, self.slices.len());
            self.slices[i].enabled.then_some(i)
        };
    }

    /// Point at slice `i` (keys, a test aid).
    pub fn point_at(&mut self, i: usize) {
        let n = self.slices.len();
        if i < n {
            let (x, y) = label_at(i, n);
            let len = (x * x + y * y).sqrt().max(1.0);
            self.pointer = (x / len * REACH, y / len * REACH);
            self.picked = self.slices[i].enabled.then_some(i);
        }
    }

    /// Step the pointed slice by `by` (the arrow keys, the wheel), skipping dim ones.
    pub fn step(&mut self, by: i64) {
        let n = self.slices.len();
        if n == 0 || !self.slices.iter().any(|s| s.enabled) {
            return;
        }
        let mut i = self.picked.map_or(if by >= 0 { n - 1 } else { 0 }, |p| p) as i64;
        loop {
            i = (i + by.signum()).rem_euclid(n as i64);
            if self.slices[i as usize].enabled {
                break;
            }
        }
        self.point_at(i as usize);
    }

    /// The action picked, if any.
    pub fn action(&self) -> Option<A> {
        self.picked.map(|i| self.slices[i].action.clone())
    }
}

/// The wheel laid out on a screen `screen` units across: a box for each slice's label on a
/// ring round the screen's centre, the picked one lit, and in the middle `title` over the
/// picked slice's label (or `hint` with none picked).
pub fn layout<A: Clone>(w: &Wheel<A>, title: &str, hint: &str, m: &dyn Measure, screen: (f32, f32)) -> Vec<Piece> {
    let c = (screen.0 / 2.0, screen.1 / 2.0);
    let n = w.slices.len();
    let mut out = Vec::new();
    let line = m.line(FaceKind::Entry);
    for (i, s) in w.slices.iter().enumerate() {
        let (lx, ly) = label_at(i, n);
        let tw = m.width(FaceKind::Entry, &s.label);
        let r = Rect::new(c.0 + lx - tw / 2.0 - 14.0, c.1 + ly - line / 2.0 - 8.0, tw + 28.0, line + 16.0);
        let picked = w.picked == Some(i);
        out.push(Piece::Fill { rect: r, ink: Ink::Backing });
        if picked {
            out.push(Piece::Fill { rect: r, ink: Ink::Highlight });
        }
        out.push(Piece::Frame { rect: r, ink: if picked { Ink::Text } else { Ink::Frame }, line: if picked { 3.0 } else { 2.0 } });
        let ink = if !s.enabled { Ink::Dim } else if picked { Ink::Selected } else { Ink::Text };
        out.push(Piece::Text { text: s.label.clone(), x: r.x + 14.0, top: r.y + 8.0, face: FaceKind::Entry, ink });
    }
    let middle = w.picked.map_or(hint, |i| w.slices[i].label.as_str());
    let small = m.line(FaceKind::Small);
    let width = m.width(FaceKind::Small, title).max(m.width(FaceKind::Entry, middle)) + 32.0;
    let r = Rect::new(c.0 - width / 2.0, c.1 - (small + line) / 2.0 - 10.0, width, small + line + 20.0);
    out.push(Piece::Fill { rect: r, ink: Ink::Backing });
    out.push(Piece::Frame { rect: r, ink: Ink::Frame, line: 2.0 });
    out.push(Piece::Text { text: title.to_string(), x: c.0 - m.width(FaceKind::Small, title) / 2.0, top: r.y + 8.0, face: FaceKind::Small, ink: Ink::Dim });
    out.push(Piece::Text { text: middle.to_string(), x: c.0 - m.width(FaceKind::Entry, middle) / 2.0, top: r.y + 8.0 + small, face: FaceKind::Entry, ink: if w.picked.is_some() { Ink::Text } else { Ink::Dim } });
    // Where the pointer is: a small square on its way out to the ring.
    let k = (INNER + OUTER) / 2.0 / REACH;
    if w.pointer.0.hypot(w.pointer.1) >= DEAD_ZONE {
        let (px, py) = (c.0 + w.pointer.0 * k, c.1 + w.pointer.1 * k);
        out.push(Piece::Fill { rect: Rect::new(px - 5.0, py - 5.0, 10.0, 10.0), ink: Ink::Fill });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wheel(enabled: [bool; 6]) -> Wheel<usize> {
        Wheel::new(enabled.iter().enumerate().map(|(i, e)| Slice { label: format!("s{i}"), enabled: *e, action: i }).collect())
    }

    #[test]
    fn slices_go_clockwise_from_the_top() {
        assert_eq!(slice_at((0.0, -100.0), 6), 0);
        assert_eq!(slice_at((100.0, -58.0), 6), 1);
        assert_eq!(slice_at((0.0, 100.0), 6), 3);
        assert_eq!(slice_at((-100.0, -58.0), 6), 5);
        for i in 0..8 {
            assert_eq!(slice_at(label_at(i, 8), 8), i, "a label lies in its own slice");
        }
    }

    #[test]
    fn the_pointer_picks_only_outside_the_dead_zone_and_never_a_dim_slice() {
        let mut w = wheel([true, false, true, true, true, true]);
        w.moved((0.0, -20.0));
        assert_eq!(w.picked, None);
        w.moved((0.0, -200.0));
        assert_eq!(w.picked, Some(0));
        let len = (w.pointer.0.powi(2) + w.pointer.1.powi(2)).sqrt();
        assert!((len - REACH).abs() < 0.01, "kept within reach");
        w.pointer = (0.0, 0.0);
        w.moved((120.0, -70.0));
        assert_eq!(w.picked, None, "slice 1 is dim");
        assert_eq!(w.action(), None);
        w.moved((0.0, 160.0));
        assert_eq!(w.action(), Some(2));
    }

    #[test]
    fn keys_step_over_dim_slices() {
        let mut w = wheel([true, false, false, true, false, true]);
        w.step(1);
        assert_eq!(w.picked, Some(0));
        w.step(1);
        assert_eq!(w.picked, Some(3));
        w.step(1);
        assert_eq!(w.picked, Some(5));
        w.step(1);
        assert_eq!(w.picked, Some(0));
        w.step(-1);
        assert_eq!(w.picked, Some(5));
        let mut none = wheel([false; 6]);
        none.step(1);
        assert_eq!(none.picked, None);
    }

    #[test]
    fn layout_lights_the_picked_slice() {
        let mut w = wheel([true; 6]);
        w.point_at(2);
        let pieces = layout(&w, "Actions", "Point at one", &super::super::kit::Mono::default(), (1706.0, 960.0));
        let lit: Vec<_> = pieces.iter().filter(|p| matches!(p, Piece::Text { ink: Ink::Selected, .. })).collect();
        assert_eq!(lit.len(), 1);
        assert!(matches!(lit[0], Piece::Text { text, .. } if text == "s2"));
        assert!(pieces.iter().any(|p| matches!(p, Piece::Text { text, .. } if text == "Actions")));
    }
}

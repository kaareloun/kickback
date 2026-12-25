//! Floors that are not part of the solid terrain: walkways a soldier stands on but shots pass, and the cars of a
//! train, whose walls move.

use glam::Vec2;

use crate::map::{Map, RayHit, Segment};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeckKind {
    /// Sleepers and rails on a steel trestle. Blasts bring a bay down.
    Trestle,
    /// Steel grating that nothing breaks.
    Catwalk,
}

/// One level bay of a walkway. Feet land on it from above. Heads, bullets and eyes go through it.
#[derive(Clone, Copy, Debug)]
pub struct Deck {
    pub a: f32,
    pub b: f32,
    pub y: f32,
    pub kind: DeckKind,
    pub hp: f32,
    /// It lies on the ground.
    pub down: bool,
}

pub const TRESTLE_HP: f32 = 760.0;

impl Deck {
    pub fn new(a: f32, b: f32, y: f32, kind: DeckKind) -> Deck {
        let hp = if kind == DeckKind::Trestle { TRESTLE_HP } else { f32::INFINITY };
        Deck { a, b, y, kind, hp, down: false }
    }

    fn holds(&self, x: f32) -> bool {
        !self.down && x >= self.a && x <= self.b
    }
}

/// A rigid car. Its walls are in its own space, with the origin on the rail under its middle.
#[derive(Clone, Debug)]
pub struct Mover {
    pub at: Vec2,
    pub angle: f32,
    /// False while it is out of the map.
    pub on: bool,
    pub walls: Vec<Segment>,
}

/// No car reaches further than this from its middle.
const CAR_REACH: f32 = 215.0;

impl Mover {
    pub fn new(shapes: &[Vec<Vec2>]) -> Mover {
        let walls = shapes
            .iter()
            .flat_map(|p| {
                (0..p.len()).map(|i| {
                    let (a, b) = (p[i], p[(i + 1) % p.len()]);
                    Segment { a, b, normal: -(b - a).perp().normalize() }
                })
            })
            .collect();
        Mover { at: Vec2::ZERO, angle: 0.0, on: false, walls }
    }

    fn near(&self, x0: f32, x1: f32) -> bool {
        self.on && x0.min(x1) < self.at.x + CAR_REACH && x0.max(x1) > self.at.x - CAR_REACH
    }

    pub fn local(&self, p: Vec2) -> Vec2 {
        Vec2::from_angle(-self.angle).rotate(p - self.at)
    }

    pub fn world(&self, p: Vec2) -> Vec2 {
        self.at + Vec2::from_angle(self.angle).rotate(p)
    }
}

impl Map {
    /// The walkway under `x` nearest below `y`.
    pub fn deck_under(&self, x: f32, y: f32) -> Option<f32> {
        self.decks.iter().filter(|d| d.holds(x) && d.y <= y).map(|d| d.y).max_by(f32::total_cmp)
    }

    /// Like `raycast`, for things that fall and stand: walkways crossed from above stop it too.
    pub fn floor_ray(&self, from: Vec2, to: Vec2) -> Option<RayHit> {
        let hit = self.raycast(from, to);
        let d = to - from;
        if d.y >= 0.0 {
            return hit;
        }
        let deck = self
            .decks
            .iter()
            .filter(|k| k.y <= from.y && k.y >= to.y)
            .map(|k| (k, (k.y - from.y) / d.y))
            .filter(|(k, t)| k.holds(from.x + d.x * t))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(k, t)| RayHit { point: Vec2::new(from.x + d.x * t, k.y), normal: Vec2::Y, t });
        match (hit, deck) {
            (Some(h), Some(k)) => Some(if k.t < h.t { k } else { h }),
            (h, k) => h.or(k),
        }
    }

    pub(crate) fn mover_ray(&self, from: Vec2, to: Vec2) -> Option<RayHit> {
        let mut best: Option<RayHit> = None;
        for m in self.movers.iter().filter(|m| m.near(from.x, to.x)) {
            let (p, d) = (m.local(from), Vec2::from_angle(-m.angle).rotate(to - from));
            for s in m.walls.iter().filter(|s| d.dot(s.normal) < 0.0) {
                let e = s.b - s.a;
                let denom = d.perp_dot(e);
                if denom.abs() < 1e-6 {
                    continue;
                }
                let w = s.a - p;
                let (t, u) = (w.perp_dot(e) / denom, w.perp_dot(d) / denom);
                let point = from + (to - from) * t;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) && best.is_none_or(|h| t < h.t) && self.on_track(point.x) {
                    best = Some(RayHit { point, normal: Vec2::from_angle(m.angle).rotate(s.normal), t });
                }
            }
        }
        best
    }

    /// Pushes a circle out of the cars it overlaps, with the deepest contact as in `push_out_circle`.
    pub(crate) fn mover_push(&self, c: &mut Vec2, radius: f32, deepest: &mut Option<(f32, Vec2)>) {
        for m in &self.movers {
            if !m.near(c.x - radius, c.x + radius) {
                continue;
            }
            for s in &m.walls {
                let p = m.local(*c);
                let e = s.b - s.a;
                let closest = s.a + e * ((p - s.a).dot(e) / e.length_squared()).clamp(0.0, 1.0);
                let off = p - closest;
                let dist = off.length();
                if dist < radius && off.dot(s.normal) > -1e-3 && self.on_track(m.world(closest).x) {
                    let n = Vec2::from_angle(m.angle).rotate(if dist > 1e-4 { off / dist } else { s.normal });
                    *c += n * (radius - dist);
                    if deepest.is_none_or(|(d, _)| radius - dist > d) {
                        *deepest = Some((radius - dist, n));
                    }
                }
            }
        }
    }

    /// Past the ends of the open track the cars are inside the hill.
    pub fn on_track(&self, x: f32) -> bool {
        self.track.is_some_and(|(x0, x1)| x > x0 && x < x1)
    }
}

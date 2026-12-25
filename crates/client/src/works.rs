//! Paint for what is built of steel in the rail yard and at the dam: wagons, walkways, halls. Client only.

use bevy::prelude::*;
use kickback_sim::train::{CarKind, FLOOR, PITCH};

use crate::fx::{Batch, srgb, tone};

const HALF: f32 = PITCH * 0.5;

/// Draws in the space of a car: origin on the rail, x toward the end of the train it is at.
pub(crate) struct Pen<'a> {
    pub batch: &'a mut Batch,
    pub at: Vec2,
    pub rot: Vec2,
    pub side: f32,
}

impl Pen<'_> {
    pub fn spot(&self, x: f32, y: f32) -> Vec2 {
        self.at + self.rot.rotate(Vec2::new(x * self.side, y))
    }

    /// Four corners from the lower left, dark below and light above.
    pub fn face(&mut self, corners: [(f32, f32); 4], low: Vec4, high: Vec4) {
        self.batch.quad(corners.map(|(x, y)| self.spot(x, y)), [[0.5, 0.5]; 4], [low, low, high, high]);
    }

    /// A steel plate with a dark edge and a lit top.
    pub fn plate(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: Vec4) {
        let ink = tone(c, 0.28);
        self.face([(x0 - 0.9, y0 - 0.9), (x1 + 0.9, y0 - 0.9), (x1 + 0.9, y1 + 0.9), (x0 - 0.9, y1 + 0.9)], ink, ink);
        self.face([(x0, y0), (x1, y0), (x1, y1), (x0, y1)], tone(c, 0.68), tone(c, 1.12));
        self.face([(x0, y1 - 1.4), (x1, y1 - 1.4), (x1, y1), (x0, y1)], tone(c, 1.7), tone(c, 1.7));
    }

    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), w: f32, c: Vec4) {
        let (a, b) = (self.spot(a.0, a.1), self.spot(b.0, b.1));
        self.batch.bar(a, b, w, c);
    }

    fn rivets(&mut self, x0: f32, x1: f32, y: f32, every: f32, c: Vec4) {
        for k in 0..((x1 - x0) / every) as usize {
            let at = self.spot(x0 + (k as f32 + 0.5) * every, y);
            self.batch.solid(at, Vec2::splat(2.0), 0.0, c);
        }
    }

    fn disc(&mut self, x: f32, y: f32, r: f32, inner: Vec4, outer: Vec4) {
        let c = self.spot(x, y);
        for k in 0..7 {
            let [a, b, d] = [0.0, 0.5, 1.0].map(|f| c + Vec2::from_angle((k as f32 + f) / 7.0 * std::f32::consts::TAU) * r);
            self.batch.quad([c, a, b, d], [[0.5, 0.5]; 4], [inner, outer, outer, outer]);
        }
    }
}

pub(crate) fn armor() -> Vec4 {
    srgb(0.27, 0.31, 0.27)
}

pub(crate) fn dark() -> Vec4 {
    srgb(0.105, 0.11, 0.115)
}

/// Wheels, the frame over them and the buffers.
fn frame(p: &mut Pen, roll: f32, loco: bool) {
    let (steel, dark) = (srgb(0.27, 0.27, 0.28), dark());
    p.face([(-HALF + 8.0, 7.0), (HALF - 8.0, 7.0), (HALF - 4.0, 24.0), (-HALF + 4.0, 24.0)], tone(dark, 0.5), tone(dark, 0.9));
    let axles: &[f32] = if loco { &[-108.0, -72.0, -36.0, 0.0, 36.0, 72.0, 108.0] } else { &[-112.0, -76.0, 76.0, 112.0] };
    for &x in axles {
        p.disc(x, 13.0, 14.0, tone(steel, 0.5), tone(steel, 0.4));
        p.disc(x, 13.0, 11.5, tone(steel, 1.25), tone(steel, 0.75));
        p.disc(x, 13.0, 4.0, tone(steel, 0.5), dark);
        for k in 0..3 {
            let d = Vec2::from_angle(roll * p.side + k as f32 * 1.05) * 10.5;
            p.line((x - d.x, 13.0 - d.y), (x + d.x, 13.0 + d.y), 1.8, tone(steel, 0.6));
        }
    }
    // The rod that joins the wheels goes round with them.
    if loco {
        let d = Vec2::from_angle(roll * p.side) * 7.0;
        p.line((-108.0 + d.x, 13.0 + d.y), (108.0 + d.x, 13.0 + d.y), 4.0, tone(steel, 1.5));
    } else {
        for x in [-94.0, 94.0] {
            p.plate(x - 24.0, 13.0, x + 24.0, 19.0, tone(steel, 0.7));
            for k in -2..=2 {
                p.line((x + k as f32 * 3.4, 18.0), (x + k as f32 * 3.4 + 1.4, 25.0), 1.3, steel);
            }
        }
        p.plate(-34.0, 8.0, 30.0, 20.0, tone(armor(), 0.55));
    }
    p.plate(-HALF + 1.0, 23.0, HALF - 1.0, FLOOR, tone(armor(), 0.8));
    p.rivets(-HALF + 4.0, HALF - 4.0, 28.5, 14.0, tone(armor(), 0.4));
    p.face([(HALF - 1.0, 14.0), (HALF + 2.0, 14.0), (HALF + 2.0, 22.0), (HALF - 1.0, 22.0)], dark, tone(dark, 1.6));
}

fn camouflage(p: &mut Pen, spots: &[(f32, f32, f32, f32)]) {
    let c = srgb(0.36, 0.33, 0.235);
    for &(x, y, w, h) in spots {
        p.face([(x, y), (x + w * 0.75, y), (x + w, y + h), (x + w * 0.2, y + h)], tone(c, 0.75), c);
    }
}

/// Stripes of yellow and black.
pub(crate) fn hazard(p: &mut Pen, x0: f32, y0: f32, x1: f32, y1: f32) {
    let (yellow, black) = (srgb(0.78, 0.58, 0.12), srgb(0.06, 0.06, 0.06));
    p.face([(x0, y0), (x1, y0), (x1, y1), (x0, y1)], tone(yellow, 0.7), yellow);
    let step = 9.0;
    let lean = (y1 - y0).min(step);
    let mut x = x0;
    while x + 4.5 + lean <= x1 {
        p.face([(x, y0), (x + 4.5, y0), (x + 4.5 + lean, y1), (x + lean, y1)], black, black);
        x += step;
    }
}

/// One car. `lamp` is how bright its inside lamps burn. Soldiers stand in front of all of it.
pub(crate) fn car(p: &mut Pen, kind: CarKind, roll: f32, lamp: f32) {
    let (green, dark, steel) = (armor(), dark(), srgb(0.3, 0.31, 0.32));
    let warm = Vec4::new(1.5, 0.95, 0.42, 1.0) * (0.35 + 0.65 * lamp);
    let warm = warm.with_w(1.0);
    frame(p, roll, kind == CarKind::Loco);
    match kind {
        CarKind::Gun => {
            // The far wall, lower than a man, with a rail over it.
            p.plate(-HALF + 5.0, FLOOR, 118.0, 58.0, tone(green, 0.52));
            camouflage(p, &[(-120.0, 36.0, 40.0, 18.0), (8.0, 38.0, 52.0, 16.0)]);
            for k in 0..7 {
                let x = -HALF + 14.0 + k as f32 * 38.0;
                p.line((x, FLOOR), (x, 72.0), 2.4, tone(green, 0.5));
            }
            p.line((-HALF + 14.0, 71.0), (104.0, 71.0), 2.2, tone(green, 0.8));
            // The parapet at the end, the ammunition box and the step.
            p.face([(114.0, FLOOR), (129.0, FLOOR), (125.0, 63.0), (115.0, 63.0)], tone(green, 0.55), tone(green, 1.2));
            p.rivets(116.0, 126.0, 56.0, 5.0, tone(green, 0.45));
            hazard(p, HALF, 4.0, HALF + 18.0, 17.0);
            p.plate(-66.0, FLOOR, -22.0, 66.0, tone(srgb(0.33, 0.34, 0.22), 0.95));
            for x in [-55.0, -33.0] {
                p.plate(x - 2.0, FLOOR, x + 2.0, 66.0, tone(srgb(0.33, 0.34, 0.22), 0.6));
            }
            p.face([(-51.0, 46.0), (-37.0, 46.0), (-37.0, 54.0), (-51.0, 54.0)], srgb(0.7, 0.62, 0.35), srgb(0.75, 0.66, 0.4));
        }
        CarKind::Troop => {
            // The inside: ribs, benches, a lamp and firing slits with the sky behind them.
            p.face([(-137.0, FLOOR), (137.0, FLOOR), (137.0, 137.0), (-137.0, 137.0)], tone(green, 0.22), tone(green, 0.36));
            for k in 0..=6 {
                let x = -132.0 + k as f32 * 44.0;
                p.plate(x - 3.0, FLOOR, x + 3.0, 137.0, tone(green, 0.45));
            }
            for k in 0..6 {
                let x = -110.0 + k as f32 * 44.0;
                p.plate(x - 13.0, 84.0, x + 13.0, 98.0, tone(green, 0.5));
                p.face([(x - 9.0, 88.0), (x + 9.0, 88.0), (x + 9.0, 94.0), (x - 9.0, 94.0)], srgb(0.36, 0.4, 0.45), srgb(0.5, 0.55, 0.6));
                p.line((x, 88.0), (x, 94.0), 1.6, dark);
            }
            for (a, b) in [(-128.0, -22.0), (22.0, 128.0)] {
                p.plate(a, 49.0, b, 53.0, srgb(0.3, 0.22, 0.15));
                p.line((a + 8.0, FLOOR), (a + 8.0, 49.0), 2.4, dark);
                p.line((b - 8.0, FLOOR), (b - 8.0, 49.0), 2.4, dark);
            }
            for x in [-66.0, 66.0] {
                p.line((x, 137.0), (x, 126.0), 1.4, dark);
                p.face([(x - 7.0, 121.0), (x + 7.0, 121.0), (x + 4.0, 127.0), (x - 4.0, 127.0)], warm, tone(dark, 1.4));
            }
            p.plate(-7.0, FLOOR, 7.0, 64.0, tone(green, 0.95));
            // The roof, with hatches, and the posts at both doors.
            for x in [-137.0, 137.0] {
                p.line((x, FLOOR), (x, 138.0), 5.0, tone(green, 0.75));
            }
            p.face([(-141.0, 134.0), (141.0, 134.0), (133.0, 149.0), (-133.0, 149.0)], tone(green, 0.3), tone(green, 0.3));
            p.face([(-138.0, 135.5), (138.0, 135.5), (131.0, 148.0), (-131.0, 148.0)], tone(green, 0.75), tone(green, 1.25));
            p.face([(-131.0, 146.4), (131.0, 146.4), (131.0, 148.2), (-131.0, 148.2)], tone(green, 1.9), tone(green, 1.9));
            p.rivets(-130.0, 130.0, 140.0, 13.0, tone(green, 0.45));
        }
        CarKind::Loco => {
            p.face([(-114.0, FLOOR), (114.0, FLOOR), (114.0, 85.0), (-114.0, 85.0)], tone(green, 0.28), tone(green, 0.28));
            p.face([(-112.0, FLOOR), (112.0, FLOOR), (112.0, 84.0), (-112.0, 84.0)], tone(green, 0.6), tone(green, 1.0));
            p.face([(-112.0, 84.0), (112.0, 84.0), (100.0, 98.0), (-100.0, 98.0)], tone(green, 1.05), tone(green, 1.35));
            p.face([(-100.0, 96.4), (100.0, 96.4), (100.0, 98.2), (-100.0, 98.2)], tone(green, 1.9), tone(green, 1.9));
            camouflage(p, &[(-104.0, 40.0, 56.0, 38.0), (20.0, 36.0, 48.0, 26.0), (64.0, 58.0, 44.0, 24.0)]);
            for x in [-84.0, 84.0] {
                p.plate(x - 20.0, 44.0, x + 20.0, 76.0, tone(green, 0.6));
                for k in 0..6 {
                    p.line((x - 17.0, 48.0 + k as f32 * 5.0), (x + 17.0, 48.0 + k as f32 * 5.0), 1.8, dark);
                }
            }
            for x in [-56.0, 56.0] {
                p.line((x, FLOOR), (x, 96.0), 2.0, tone(green, 0.45));
            }
            p.rivets(-108.0, 108.0, 80.0, 12.0, tone(green, 0.45));
            p.rivets(-108.0, 108.0, 38.0, 12.0, tone(green, 0.45));
            // The cab in the middle and two chimneys.
            p.face([(-46.0, 98.0), (46.0, 98.0), (39.5, 130.0), (-39.5, 130.0)], tone(green, 0.28), tone(green, 0.28));
            p.face([(-44.0, 98.0), (44.0, 98.0), (38.0, 128.0), (-38.0, 128.0)], tone(green, 0.7), tone(green, 1.2));
            for x in [-25.0, 0.0, 25.0] {
                p.plate(x - 9.0, 107.0, x + 9.0, 119.0, dark);
                p.face([(x - 7.0, 109.0), (x + 7.0, 109.0), (x + 7.0, 117.0), (x - 7.0, 117.0)], tone(warm, 0.7), warm);
            }
            p.plate(-40.0, 127.0, 40.0, 131.0, tone(green, 0.9));
            for x in [-68.0, 68.0] {
                p.plate(x - 7.0, 97.0, x + 7.0, 112.0, steel);
                p.plate(x - 9.0, 111.0, x + 9.0, 115.0, tone(steel, 0.7));
            }
            hazard(p, -HALF + 2.0, FLOOR, -118.0, 43.0);
            hazard(p, 118.0, FLOOR, HALF - 2.0, 43.0);
        }
    }
}

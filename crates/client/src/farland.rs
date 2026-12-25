//! What stands far behind the rail yard and the dam, in place of the town and hills of the other maps.

use std::f32::consts::{FRAC_PI_2, PI};

use bevy::prelude::*;
use fastrand::Rng;
use kickback_sim::place::Place;

use super::{BOTTOM, Shape, fbm, panes, pine, pylon, ridge, table, wire};

/// Draws layer i of these two maps. False: the map has the common one there.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint(place: Place, i: usize, shape: &mut Shape, windows: &mut Shape, fires: &mut Vec<(Vec2, Vec2)>, rng: &mut Rng, x0: f32, x1: f32) -> bool {
    match (place, i) {
        (Place::Yard, 3) => steelworks(shape, windows, fires, rng, x0, x1),
        (Place::Yard, 5) => sidings(shape, windows, rng, x0, x1),
        (Place::Yard, 7) => heaps(shape, rng, x0, x1),
        (Place::Dam, 0) => peaks(shape, rng, x0, x1, 270.0, 330.0, 900.0),
        (Place::Dam, 1) => peaks(shape, rng, x0, x1, 235.0, 300.0, 640.0),
        (Place::Dam, 3) => uplands(shape, windows, rng, x0, x1),
        (Place::Dam, 5) => cableway(shape, rng, x0, x1),
        (Place::Dam, 7) => ridge(shape, rng, x0, x1, 140.0, 120.0, 260.0, Some((60.0, 120.0, 0.3))),
        _ => return false,
    }
    true
}

fn ground(shape: &mut Shape, rng: &mut Rng, x0: f32, x1: f32, base: f32, rise: f32, scale: f32) -> impl Fn(f32) -> f32 + use<> {
    let t = table(rng);
    let height = move |x: f32| base + rise * fbm(&t, x / scale, 4);
    let pts: Vec<Vec2> = (0..=((x1 - x0) / 12.0) as i32).map(|i| x0 + i as f32 * 12.0).map(|x| Vec2::new(x, height(x))).collect();
    shape.profile(&pts, BOTTOM);
    height
}

/// Sharp mountains.
fn peaks(shape: &mut Shape, rng: &mut Rng, x0: f32, x1: f32, base: f32, rise: f32, scale: f32) {
    let t = table(rng);
    let height = |x: f32| {
        let ridge = 1.0 - (2.0 * fbm(&t, x / scale, 6) - 1.0).abs();
        base + rise * ridge.powi(2) * (0.5 + 0.8 * fbm(&t, x / 1900.0 + 40.0, 2))
    };
    let pts: Vec<Vec2> = (0..=((x1 - x0) / 7.0) as i32).map(|i| x0 + i as f32 * 7.0).map(|x| Vec2::new(x, height(x))).collect();
    shape.profile(&pts, BOTTOM);
}

fn chimney(shape: &mut Shape, x: f32, y: f32, w: f32, h: f32) {
    shape.taper(Vec2::new(x, y), Vec2::new(x, y + h), w, w * 0.66);
    shape.rect(x - w * 0.43, y + h - 9.0, x + w * 0.43, y + h - 3.0);
}

/// Blast furnaces, cooling towers and gas holders.
fn steelworks(shape: &mut Shape, windows: &mut Shape, fires: &mut Vec<(Vec2, Vec2)>, rng: &mut Rng, x0: f32, x1: f32) {
    let height = ground(shape, rng, x0, x1, 205.0, 40.0, 420.0);
    let mut hot = Vec::new();
    let mut x = x0;
    while x < x1 {
        let y = height(x) - 6.0;
        match rng.usize(..10) {
            0..=2 => {
                // Two or three cooling towers in a row.
                for _ in 0..2 + rng.usize(..2) {
                    let (h, r) = (170.0 + 90.0 * rng.f32(), 48.0 + 20.0 * rng.f32());
                    let half = |f: f32| r * (0.6 + 0.85 * (f - 0.76).powi(2) * 1.1);
                    for k in 0..12 {
                        let (a, b) = (k as f32 / 12.0, (k + 1) as f32 / 12.0);
                        let c = x + r;
                        shape.quad(Vec2::new(c - half(a), y + a * h), Vec2::new(c + half(a), y + a * h), Vec2::new(c + half(b), y + b * h), Vec2::new(c - half(b), y + b * h));
                    }
                    x += r * 2.1;
                }
            }
            3..=5 => {
                // A blast furnace with its stoves, the skip hoist and a stack.
                let h = 150.0 + 60.0 * rng.f32();
                shape.taper(Vec2::new(x + 60.0, y), Vec2::new(x + 60.0, y + h), 62.0, 34.0);
                shape.rect(x + 22.0, y + h * 0.42, x + 98.0, y + h * 0.42 + 5.0);
                shape.rect(x + 30.0, y + h * 0.7, x + 90.0, y + h * 0.7 + 4.0);
                shape.rect(x + 48.0, y + h, x + 72.0, y + h + 26.0);
                shape.line(Vec2::new(x - 70.0, y), Vec2::new(x + 52.0, y + h + 14.0), 7.0);
                shape.line(Vec2::new(x + 60.0, y + h + 20.0), Vec2::new(x + 118.0, y + h * 0.62), 9.0);
                for k in 0..3 {
                    let cx = x + 124.0 + k as f32 * 27.0;
                    shape.rect(cx - 11.0, y, cx + 11.0, y + h * 0.62);
                    for q in 0..5 {
                        let (a, b) = (PI * q as f32 / 5.0, PI * (q + 1) as f32 / 5.0);
                        let c = Vec2::new(cx, y + h * 0.62);
                        shape.tri(c, c + Vec2::from_angle(a) * 11.0, c + Vec2::from_angle(b) * 11.0);
                    }
                }
                chimney(shape, x + 214.0, y, 17.0, h + 120.0);
                for _ in 0..9 {
                    let at = Vec2::new(x + 30.0 + 160.0 * rng.f32(), y + 14.0 + h * 0.55 * rng.f32());
                    windows.rect(at.x, at.y, at.x + 3.6, at.y + 4.6);
                }
                hot.push(Vec2::new(x + 60.0, y + h * 0.4));
                x += 240.0;
            }
            6 | 7 => {
                // A long shed with a sawtooth roof.
                let (w, top) = (170.0 + 130.0 * rng.f32(), y + 58.0 + 30.0 * rng.f32());
                shape.rect(x, y, x + w, top);
                let teeth = (w / 34.0) as usize;
                for k in 0..teeth {
                    let tx = x + k as f32 * w / teeth as f32;
                    shape.tri(Vec2::new(tx, top), Vec2::new(tx + w / teeth as f32, top), Vec2::new(tx + 3.0, top + 22.0));
                }
                panes(windows, rng, x, x + w, y + 14.0, top - 8.0);
                for k in 0..1 + rng.usize(..3) {
                    chimney(shape, x + 26.0 + k as f32 * 44.0, top, 15.0, 130.0 + 170.0 * rng.f32());
                }
                x += w;
            }
            8 => {
                // A gas holder in its frame.
                let (r, h) = (52.0, 74.0 + 40.0 * rng.f32());
                shape.rect(x, y, x + r * 2.0, y + h);
                shape.taper(Vec2::new(x + r, y + h), Vec2::new(x + r, y + h + 13.0), r * 2.0, r * 0.9);
                for k in 0..=6 {
                    let px = x + k as f32 * r / 3.0;
                    shape.line(Vec2::new(px, y), Vec2::new(px, y + 142.0), 2.4);
                }
                for dy in [92.0, 118.0, 142.0] {
                    shape.rect(x - 2.0, y + dy, x + r * 2.0 + 2.0, y + dy + 2.4);
                }
                x += r * 2.0;
            }
            _ => {}
        }
        x += 14.0 + 70.0 * rng.f32();
    }
    hot.retain(|p| p.x > -400.0 && p.x < 2900.0);
    rng.shuffle(&mut hot);
    fires.extend(hot.into_iter().take(3).map(|p| (p, Vec2::new(300.0, 520.0) * (0.8 + 0.4 * rng.f32()))));
}

/// Rows of wagons under gantry cranes.
fn sidings(shape: &mut Shape, windows: &mut Shape, rng: &mut Rng, x0: f32, x1: f32) {
    let height = ground(shape, rng, x0, x1, 178.0, 26.0, 900.0);
    let mut x = x0;
    while x < x1 {
        let kind = rng.usize(..3);
        for _ in 0..3 + rng.usize(..7) {
            let y = height(x + 34.0) - 1.0;
            shape.rect(x, y + 6.0, x + 66.0, y + 9.0);
            for dx in [9.0, 19.0, 47.0, 57.0] {
                shape.rect(x + dx - 3.5, y, x + dx + 3.5, y + 6.5);
            }
            match kind {
                0 => {
                    shape.rect(x + 2.0, y + 9.0, x + 64.0, y + 33.0);
                    shape.quad(Vec2::new(x, y + 33.0), Vec2::new(x + 66.0, y + 33.0), Vec2::new(x + 58.0, y + 38.0), Vec2::new(x + 8.0, y + 38.0));
                }
                1 => shape.quad(Vec2::new(x + 8.0, y + 9.0), Vec2::new(x + 58.0, y + 9.0), Vec2::new(x + 65.0, y + 27.0), Vec2::new(x + 1.0, y + 27.0)),
                _ => {
                    shape.rect(x + 5.0, y + 12.0, x + 61.0, y + 28.0);
                    shape.rect(x + 8.0, y + 9.0, x + 58.0, y + 31.0);
                    shape.rect(x + 28.0, y + 31.0, x + 38.0, y + 35.0);
                }
            }
            shape.rect(x + 64.0, y + 8.0, x + 72.0, y + 10.0);
            x += 71.0;
        }
        x += 60.0 + 240.0 * rng.f32();
    }
    let mut x = x0 + 300.0 * rng.f32();
    while x < x1 {
        // A gantry crane over the tracks.
        let (y, w, h) = (height(x) - 4.0, 190.0 + 60.0 * rng.f32(), 128.0 + 26.0 * rng.f32());
        for lx in [x, x + w] {
            shape.line(Vec2::new(lx - 13.0, y), Vec2::new(lx, y + h), 4.0);
            shape.line(Vec2::new(lx + 13.0, y), Vec2::new(lx, y + h), 4.0);
            shape.rect(lx - 9.0, y + h * 0.4, lx + 9.0, y + h * 0.4 + 2.4);
        }
        shape.rect(x - 44.0, y + h, x + w + 44.0, y + h + 5.0);
        shape.rect(x - 44.0, y + h + 15.0, x + w + 44.0, y + h + 18.0);
        let n = ((w + 88.0) / 16.0) as usize;
        for k in 0..n {
            let (a, up) = (x - 44.0 + k as f32 * 16.0, k % 2 == 0);
            let (p, q) = if up { (y + h + 4.0, y + h + 16.0) } else { (y + h + 16.0, y + h + 4.0) };
            shape.line(Vec2::new(a, p), Vec2::new(a + 16.0, q), 1.6);
        }
        let trolley = x + w * (0.2 + 0.6 * rng.f32());
        shape.rect(trolley - 13.0, y + h - 12.0, trolley + 13.0, y + h);
        windows.rect(trolley - 8.0, y + h - 9.0, trolley + 2.0, y + h - 4.0);
        shape.line(Vec2::new(trolley, y + h - 10.0), Vec2::new(trolley, y + h - 62.0), 1.5);
        shape.rect(trolley - 16.0, y + h - 74.0, trolley + 16.0, y + h - 62.0);
        x += w + 420.0 + 500.0 * rng.f32();
    }
}

/// Coal heaps and the belts that build them, close behind the yard.
fn heaps(shape: &mut Shape, rng: &mut Rng, x0: f32, x1: f32) {
    let height = ground(shape, rng, x0, x1, 150.0, 45.0, 420.0);
    let mut x = x0;
    while x < x1 {
        let (w, h) = (170.0 + 210.0 * rng.f32(), 54.0 + 58.0 * rng.f32());
        let y = height(x + w * 0.5) - 12.0;
        let pts: Vec<Vec2> = (0..=14)
            .map(|k| k as f32 / 14.0)
            .map(|f| Vec2::new(x + f * w, y + h * (1.0 - (2.0 * f - 1.0).abs()).powf(0.85) + 5.0 * rng.f32()))
            .collect();
        shape.profile(&pts, y - 60.0);
        if rng.f32() < 0.5 {
            // The belt climbs from a hopper to over the heap.
            let (foot, tip) = (Vec2::new(x - 150.0, height(x - 150.0) + 6.0), Vec2::new(x + w * 0.46, y + h + 34.0));
            shape.line(foot, tip, 7.0);
            shape.line(foot + Vec2::Y * 10.0, tip + Vec2::Y * 10.0, 1.6);
            for f in [0.35, 0.68] {
                let at = foot.lerp(tip, f);
                shape.line(Vec2::new(at.x - 10.0, height(at.x) - 6.0), at, 3.0);
                shape.line(Vec2::new(at.x + 10.0, height(at.x) - 6.0), at, 3.0);
            }
            shape.rect(foot.x - 22.0, foot.y - 14.0, foot.x + 14.0, foot.y + 30.0);
        }
        x += w * 0.8 + 120.0 + 300.0 * rng.f32();
        if rng.f32() < 0.6 {
            // A signal with its arm.
            let at = Vec2::new(x - 60.0, height(x - 60.0) - 6.0);
            shape.line(at, at + Vec2::Y * 104.0, 4.0);
            let lean = if rng.bool() { 0.0 } else { -0.8 };
            shape.line(at + Vec2::Y * 98.0, at + Vec2::Y * 98.0 + Vec2::from_angle(lean) * 26.0, 6.0);
        }
    }
}

/// A wooded slope with a power line to the valley and a village asleep on it.
fn uplands(shape: &mut Shape, windows: &mut Shape, rng: &mut Rng, x0: f32, x1: f32) {
    ridge(shape, rng, x0, x1, 215.0, 110.0, 560.0, Some((16.0, 30.0, 0.55)));
    let height = ground(shape, rng, x0, x1, 200.0, 70.0, 700.0);
    let mut last: Option<[Vec2; 2]> = None;
    let mut x = x0;
    while x < x1 {
        if let Some(tips) = pylon(shape, rng, Vec2::new(x, height(x) - 6.0)) {
            if let Some(last) = last {
                (0..2).for_each(|k| wire(shape, last[k], tips[k], 16.0));
            }
            last = Some(tips);
        }
        x += 300.0 + 120.0 * rng.f32();
    }
    let mut x = x0 + 200.0;
    while x < x1 {
        let church = rng.usize(..6);
        for k in 0..6 + rng.usize(..5) {
            let (w, h) = (18.0 + 14.0 * rng.f32(), 11.0 + 6.0 * rng.f32());
            let y = height(x + w * 0.5) - 3.0;
            shape.rect(x, y, x + w, y + h);
            shape.tri(Vec2::new(x - 3.0, y + h), Vec2::new(x + w + 3.0, y + h), Vec2::new(x + w * 0.5, y + h + 13.0));
            if rng.f32() < 0.4 {
                windows.rect(x + w * 0.3, y + 4.0, x + w * 0.3 + 4.0, y + 8.5);
            }
            if k == church {
                shape.rect(x + w, y, x + w + 13.0, y + 42.0);
                shape.tri(Vec2::new(x + w - 2.0, y + 42.0), Vec2::new(x + w + 15.0, y + 42.0), Vec2::new(x + w + 6.5, y + 84.0));
                x += 13.0;
            }
            x += w + 4.0 + 18.0 * rng.f32();
        }
        x += 700.0 + 700.0 * rng.f32();
    }
}

/// Steep woods with a cable railway over them.
fn cableway(shape: &mut Shape, rng: &mut Rng, x0: f32, x1: f32) {
    let t = table(rng);
    let height = |x: f32| 165.0 + 190.0 * fbm(&t, x / 480.0, 5).powf(1.3);
    let pts: Vec<Vec2> = (0..=((x1 - x0) / 9.0) as i32).map(|i| x0 + i as f32 * 9.0).map(|x| Vec2::new(x, height(x))).collect();
    shape.profile(&pts, BOTTOM);
    let mut x = x0;
    while x < x1 {
        if fbm(&t, x / 700.0 + 70.0, 2) < 0.62 {
            let h = 34.0 + 34.0 * rng.f32();
            pine(shape, rng, Vec2::new(x, height(x) - 4.0), h);
            x += h * (0.2 + 0.35 * rng.f32());
        } else {
            x += 60.0;
        }
    }
    let mut last: Option<Vec2> = None;
    let mut x = x0 + 200.0;
    while x < x1 {
        let (foot, up) = (Vec2::new(x, height(x) - 5.0), 118.0 + 40.0 * rng.f32());
        let top = foot + Vec2::Y * up;
        shape.line(foot - Vec2::X * 11.0, top, 3.2);
        shape.line(foot + Vec2::X * 11.0, top, 3.2);
        shape.rect(top.x - 22.0, top.y, top.x + 22.0, top.y + 4.0);
        if let Some(last) = last {
            wire(shape, last, top, 20.0);
            let f = 0.3 + 0.4 * rng.f32();
            let at = last.lerp(top, f) - Vec2::Y * 80.0 * f * (1.0 - f);
            let hang = at + Vec2::from_angle(-FRAC_PI_2) * 20.0;
            shape.line(at, hang, 1.8);
            shape.rect(hang.x - 14.0, hang.y - 17.0, hang.x + 14.0, hang.y);
        }
        last = Some(top);
        x += 460.0 + 160.0 * rng.f32();
    }
}

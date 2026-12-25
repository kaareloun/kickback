//! The guns: what each one looks like with its parts on, how it kicks and swings, and what the hands do to load it.

use std::{collections::HashMap, f32::consts::{PI, TAU}};

use bevy::prelude::*;
use kickback_sim::{Map, Mods, PlayerId, WeaponKind, WeaponState, weapons::{LOAD_CLOSE, LOAD_OPEN}};

use crate::soldier_view::{Shape, arc, poly, rgb, rrect, tone};

/// How a gun sits in the hands and moves. All points are in gun space: the butt at (0, 0), the muzzle along +X.
pub struct Spec {
    pub grip: Vec2,
    pub fore: Vec2,
    /// Where the hand takes the magazine, and which way it leaves the gun.
    pub well: Vec2,
    pub out: Vec2,
    /// The bolt handle, slide or pump, and how far back it goes.
    pub knob: Vec2,
    pub travel: f32,
    /// Where the empty cases fly out.
    pub port: Vec2,
    /// How far a shot pushes the gun back, how far it throws the muzzle up, and how fast it comes back from both.
    pub push: f32,
    pub rise: f32,
    pub settle: f32,
    /// 0 swings with the mouse, 1 drags behind it and swings past.
    pub weight: f32,
}

pub fn spec(kind: WeaponKind, mods: Mods) -> Spec {
    use WeaponKind::*;
    let s = |grip: (f32, f32), fore: (f32, f32), well: (f32, f32), knob: (f32, f32), port: (f32, f32), travel: f32, [push, rise, settle, weight]: [f32; 4]| Spec {
        grip: grip.into(),
        fore: fore.into(),
        well: well.into(),
        out: Vec2::new(0.15, -1.0),
        knob: knob.into(),
        travel,
        port: port.into(),
        push,
        rise,
        settle,
        weight,
    };
    let mut s = match kind {
        Rifle => s((7.9, -4.3), (19.6, -1.9), (12.8, -5.6), (7.4, 1.6), (12.0, 0.4), 3.2, [2.6, 0.05, 24.0, 0.35]),
        Ak => s((7.7, -4.3), (19.6, -1.9), (12.6, -5.6), (14.6, 1.0), (13.0, 0.6), 3.6, [3.5, 0.09, 18.0, 0.5]),
        Aug => s((11.0, -4.6), (17.2, -3.8), (1.4, -5.4), (15.6, 1.4), (4.6, 0.4), 3.2, [2.2, 0.035, 24.0, 0.45]),
        Dmr => s((8.0, -4.0), (21.0, -1.9), (12.3, -4.6), (14.2, 1.1), (12.8, 0.6), 3.4, [5.0, 0.13, 15.0, 0.55]),
        Sniper => s((9.2, -4.0), (20.0, -1.9), (13.6, -3.8), (10.4, -1.3), (12.6, 0.5), 4.4, [7.5, 0.2, 11.0, 0.75]),
        Lmg => s((7.9, -4.3), (20.5, -2.4), (13.4, -6.6), (15.4, -0.4), (13.6, 1.6), 3.8, [2.2, 0.03, 20.0, 1.0]),
        Smg => s((7.0, -4.3), (12.2, -5.2), (11.4, -6.8), (13.6, 1.8), (9.6, 0.5), 2.8, [1.7, 0.04, 30.0, 0.15]),
        Vector => s((6.6, -4.6), (15.2, -3.4), (10.8, -7.0), (13.0, 1.4), (12.2, 0.2), 2.6, [1.0, 0.02, 34.0, 0.2]),
        MachinePistol => s((5.6, -3.6), (7.4, -4.6), (5.5, -8.0), (4.0, 1.0), (8.4, 1.0), 2.6, [1.3, 0.07, 28.0, 0.05]),
        Pistol => s((5.4, -3.4), (7.0, -4.4), (5.0, -6.2), (4.0, 0.9), (8.0, 1.0), 3.0, [1.4, 0.2, 20.0, 0.05]),
        Revolver => s((4.7, -3.6), (6.4, -4.4), (7.6, -2.0), (4.6, 2.0), (7.6, 0.0), 1.2, [2.2, 0.4, 13.0, 0.1]),
        SawnOff => s((4.2, -1.8), (13.4, -2.4), (9.6, 0.6), (8.6, 1.6), (9.4, 0.4), 0.0, [5.0, 0.5, 11.0, 0.2]),
        Shotgun => s((5.6, -2.2), (17.2, -2.4), (11.2, -3.0), (17.2, -2.4), (11.0, 0.4), 5.0, [6.2, 0.24, 12.0, 0.4]),
        GrenadeLauncher => s((6.3, -4.4), (19.6, -3.6), (11.0, 1.4), (8.0, 1.6), (9.0, 0.0), 0.0, [6.5, 0.2, 11.0, 0.8]),
        Rocket => s((7.2, -4.8), (15.0, -4.2), (-13.0, 0.0), (12.0, 4.0), (0.0, 0.0), 0.0, [4.0, 0.12, 9.0, 0.9]),
        Minigun | Mortar => s((1.0, -6.0), (18.5, -1.8), (1.0, 6.0), (6.0, 3.0), (6.0, -3.0), 0.0, [0.8, 0.01, 30.0, 1.0]),
    };
    if kind == Aug {
        s.out = Vec2::new(-0.1, -1.0);
    }
    if mods.has(Mods::GRIP) {
        s.fore = under(kind) + Vec2::new(0.0, -3.0);
        s.push *= 0.85;
        s.rise *= 0.55;
    }
    if mods.has(Mods::SUPPRESSOR) {
        s.rise *= 0.85;
        s.weight = (s.weight + 0.12).min(1.0);
    }
    if mods.has(Mods::BARREL) {
        s.weight = (s.weight + 0.15).min(1.0);
    }
    s
}

/// Where a foregrip hangs.
fn under(kind: WeaponKind) -> Vec2 {
    use WeaponKind::*;
    match kind {
        Smg => vec2(17.4, -1.4),
        Vector => vec2(17.6, -1.2),
        MachinePistol => vec2(11.4, -1.2),
        Shotgun => vec2(17.2, -3.0),
        Dmr => vec2(22.6, -1.8),
        Lmg => vec2(20.2, -1.8),
        GrenadeLauncher => vec2(20.6, -3.2),
        _ => vec2(20.6, -2.0),
    }
}

/// Where a sight stands, and its size.
fn rail(kind: WeaponKind) -> (Vec2, f32) {
    use WeaponKind::*;
    match kind {
        Rifle => (vec2(10.4, 1.9), 1.0),
        Ak => (vec2(11.0, 1.7), 1.0),
        Lmg => (vec2(10.6, 2.7), 1.1),
        Smg => (vec2(8.8, 1.8), 0.9),
        Vector => (vec2(10.0, 1.9), 0.95),
        Shotgun => (vec2(10.0, 1.4), 0.95),
        GrenadeLauncher => (vec2(13.0, 3.0), 1.1),
        Pistol => (vec2(5.0, 1.7), 0.62),
        MachinePistol => (vec2(5.4, 1.8), 0.68),
        _ => (vec2(8.0, 1.9), 0.62),
    }
}

// ---- Art. A colour with no alpha is bare metal, which the shader makes shine. Up to half it is also the share of the
// barrel's heat that shows there.

fn metal(r: f32, g: f32, b: f32) -> LinearRgba {
    rgb(r, g, b).with_alpha(0.0)
}

struct Paint {
    steel: LinearRgba,
    dark: LinearRgba,
    worn: LinearRgba,
    hole: LinearRgba,
    polymer: LinearRgba,
    tan: LinearRgba,
    wood: LinearRgba,
    olive: LinearRgba,
    brass: LinearRgba,
}

fn paint() -> Paint {
    Paint {
        steel: metal(0.225, 0.23, 0.245),
        dark: metal(0.135, 0.14, 0.15),
        worn: metal(0.44, 0.45, 0.47),
        hole: rgb(0.03, 0.03, 0.035),
        polymer: rgb(0.135, 0.13, 0.125),
        tan: rgb(0.47, 0.40, 0.285),
        wood: rgb(0.47, 0.26, 0.12),
        olive: rgb(0.31, 0.33, 0.215),
        brass: metal(0.74, 0.55, 0.22),
    }
}

impl Shape {
    /// A plate lit from above over its own height.
    fn plate(&mut self, pts: &[Vec2], c: LinearRgba) {
        let (lo, hi) = pts.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)));
        self.inked(pts, |p| tone(c, 0.62 + 0.62 * ((p.y - lo) / (hi - lo).max(0.1))));
    }

    fn slab(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, c: LinearRgba) {
        self.plate(&rrect(x0, y0, x1, y1, r), c);
    }

    fn bar(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: LinearRgba) {
        self.fill(&[vec2(x0, y0), vec2(x1, y0), vec2(x1, y1), vec2(x0, y1)], |_| c);
    }

    /// A round barrel: dark below, a bright line along the top. It glows toward `x1` when `hot`.
    fn tube(&mut self, x0: f32, x1: f32, y: f32, r: f32, c: LinearRgba, hot: bool) {
        let heat = |p: Vec2, c: LinearRgba| if hot { c.with_alpha(0.5 * ((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0).sqrt()) } else { c };
        self.fill(&rrect(x0 - 0.3, y - r - 0.35, x1 + 0.3, y + r + 0.35, 0.3), |p| heat(p, tone(c, 0.24)));
        let row = |s: &mut Shape, a: f32, b: f32, k: f32| {
            let half = (x0 + x1) * 0.5;
            for (l, h) in [(x0, half), (half, x1)] {
                s.fill(&[vec2(l, y + r * a), vec2(h, y + r * a), vec2(h, y + r * b), vec2(l, y + r * b)], |p| heat(p, tone(c, k)));
            }
        };
        row(self, -1.0, -0.35, 0.55);
        row(self, -0.35, 0.3, 0.95);
        row(self, 0.3, 0.72, 1.9);
        row(self, 0.72, 1.0, 1.1);
    }

    /// The toothed rail on top of a receiver.
    fn rail(&mut self, x0: f32, x1: f32, y: f32, c: LinearRgba) {
        self.bar(x0, y - 0.1, x1, y + 0.35, tone(c, 0.8));
        let mut x = x0 + 0.15;
        while x < x1 - 0.5 {
            self.bar(x, y + 0.3, x + 0.55, y + 0.75, tone(c, 1.35));
            x += 1.05;
        }
    }

    fn vents(&mut self, x0: f32, x1: f32, y0: f32, y1: f32, n: usize, c: LinearRgba) {
        let step = (x1 - x0) / n as f32;
        for i in 0..n {
            let x = x0 + step * i as f32;
            self.fill(&rrect(x, y0, x + step * 0.62, y1, ((y1 - y0) * 0.45).min(step * 0.28)), |_| c);
        }
    }

    fn pins(&mut self, at: &[(f32, f32)], c: LinearRgba) {
        for &(x, y) in at {
            self.fill(&arc(vec2(x, y), 0.34, 0.0, TAU, 6), |_| tone(c, 0.45));
            self.fill(&arc(vec2(x - 0.05, y + 0.08), 0.18, 0.0, TAU, 5), |_| tone(c, 1.8));
        }
    }

    fn trigger(&mut self, x: f32, y: f32, c: LinearRgba) {
        self.bar(x, y - 1.75, x + 2.7, y - 1.4, c);
        self.bar(x + 2.4, y - 1.6, x + 2.75, y + 0.2, c);
        self.fill(&poly(&[(x + 1.0, y), (x + 1.45, y), (x + 1.25, y - 1.1), (x + 0.85, y - 1.0)]), |_| tone(c, 1.8));
    }

    /// A pistol grip that hangs from `top`, raked back, with finger grooves.
    fn handle(&mut self, x: f32, y: f32, c: LinearRgba) {
        self.plate(&poly(&[(x - 1.1, y), (x + 1.2, y), (x + 0.75, y - 2.4), (x + 0.4, y - 4.4), (x - 1.7, y - 4.1), (x - 1.35, y - 2.2)]), c);
        for k in 0..4 {
            let at = y - 1.0 - 0.75 * k as f32;
            let dx = -0.15 * k as f32;
            self.bar(x - 0.75 + dx, at, x + 0.6 + dx, at + 0.22, tone(c, 0.5));
        }
    }
}

fn red_dot(s: &mut Shape, at: Vec2, k: f32) {
    let p = paint();
    let x = |v: f32| at.x + v * k;
    let y = |v: f32| at.y + v * k;
    s.slab(x(-2.0), y(-0.2), x(2.2), y(0.8), 0.2, p.dark);
    s.slab(x(-2.2), y(0.7), x(2.3), y(3.9), 0.7 * k, p.steel);
    s.fill(&rrect(x(-1.3), y(1.2), x(1.6), y(3.4), 0.5 * k), |q| LinearRgba::rgb(0.05, 0.12, 0.16) * (0.5 + 0.9 * ((q.y - y(1.2)) / (2.2 * k))));
    s.fill(&arc(vec2(x(0.2), y(2.3)), 0.42 * k, 0.0, TAU, 8), |_| LinearRgba::rgb(7.0, 0.5, 0.25));
    s.fill(&arc(vec2(x(-0.4), y(4.1)), 0.5 * k, 0.0, PI, 6), |_| p.worn);
}

/// A long scope with a lens at each end.
fn scope(s: &mut Shape, x0: f32, x1: f32, y: f32) {
    let p = paint();
    for x in [x0 + 3.0, x1 - 4.0] {
        s.slab(x, y - 1.9, x + 1.2, y - 0.4, 0.1, p.dark);
    }
    s.tube(x0 + 2.0, x1 - 3.4, y, 0.8, p.dark, false);
    s.plate(&poly(&[(x0, y - 1.15), (x0 + 2.4, y - 0.8), (x0 + 2.4, y + 0.8), (x0, y + 1.15)]), p.dark);
    s.plate(&poly(&[(x1 - 3.8, y - 0.8), (x1 - 2.4, y - 1.5), (x1, y - 1.5), (x1, y + 1.5), (x1 - 2.4, y + 1.5), (x1 - 3.8, y + 0.8)]), p.dark);
    let mid = (x0 + x1) * 0.5;
    s.slab(mid - 0.9, y + 0.6, mid + 0.9, y + 2.0, 0.2, p.steel);
    s.bar(mid - 0.7, y + 1.1, mid + 0.7, y + 1.3, p.hole);
    s.bar(x1 - 0.45, y - 1.2, x1 + 0.05, y + 1.2, LinearRgba::rgb(0.55, 0.85, 1.4));
    s.bar(x0 - 0.05, y - 0.85, x0 + 0.3, y + 0.85, LinearRgba::rgb(0.2, 0.3, 0.45));
}

/// The barrel from `x0` to where the gun ends, with what is on its muzzle. `own` draws the maker's muzzle device.
fn barrel(s: &mut Shape, kind: WeaponKind, mods: Mods, x0: f32, y: f32, r: f32, own: impl Fn(&mut Shape, f32)) {
    let p = paint();
    let base = kind.stats().barrel;
    if mods.has(Mods::SUPPRESSOR) {
        s.tube(x0, base - 1.4, y, r, p.steel, true);
        let r = (r * 1.9).clamp(1.25, 1.7);
        s.tube(base - 2.0, base + 6.0, y, r, p.dark, true);
        s.bar(base - 0.9, y - r, base - 0.6, y + r, p.hole);
        s.bar(base + 4.7, y - r, base + 5.0, y + r, p.hole);
        return;
    }
    let tip = base + if mods.has(Mods::BARREL) { 5.0 } else { 0.0 };
    s.tube(x0, tip - 0.6, y, r, p.steel, true);
    if mods.has(Mods::BARREL) {
        // The longer barrel is a heavy fluted one.
        s.tube(x0 + 0.4, tip - 4.4, y, r * 1.45, p.steel, true);
        s.vents(x0 + 1.4, tip - 5.0, y - 0.25, y + 0.2, 3, tone(p.dark, 0.6));
    }
    own(s, tip);
}

fn birdcage(s: &mut Shape, tip: f32) {
    let p = paint();
    s.slab(tip - 2.2, -1.05, tip, 0.55, 0.25, p.dark);
    s.vents(tip - 1.9, tip - 0.1, -0.7, 0.2, 2, p.hole);
}

fn brake(s: &mut Shape, tip: f32) {
    let p = paint();
    s.slab(tip - 3.0, -1.35, tip, 0.95, 0.3, p.steel);
    s.vents(tip - 2.6, tip - 0.1, -1.0, 0.6, 2, p.hole);
}

fn ring(s: &mut Shape, tip: f32) {
    s.slab(tip - 0.9, -0.95, tip, 0.5, 0.15, paint().worn);
}

fn open_sights(s: &mut Shape, mods: Mods, rear: Vec2) {
    if !mods.has(Mods::SIGHT) {
        let p = paint();
        s.slab(rear.x, rear.y, rear.x + 1.3, rear.y + 1.7, 0.2, p.dark);
        s.bar(rear.x + 0.4, rear.y + 0.9, rear.x + 0.9, rear.y + 1.3, p.hole);
    }
}

/// `rest` with `part` swung about `hinge`, for a gun that breaks open.
fn hinged(rest: Shape, part: &Shape, hinge: Vec2, angle: f32) -> Shape {
    rest.join(part, hinge - Vec2::from_angle(angle).rotate(hinge), angle)
}

/// The gun without the parts that move. `open` shows it broken open, with the cover up or the cylinder out.
pub fn body(kind: WeaponKind, mods: Mods, open: bool) -> Shape {
    let p = paint();
    let mut s = Shape::default();
    let s = &mut s;
    match kind {
        WeaponKind::Rifle => {
            s.tube(-0.6, 7.0, 0.1, 0.75, p.dark, false);
            s.plate(&poly(&[(-3.0, 1.2), (2.4, 1.2), (4.4, 0.2), (4.4, -1.0), (1.4, -1.6), (-0.4, -4.2), (-3.0, -4.2)]), p.tan);
            s.bar(-2.2, -0.2, 2.8, 0.05, tone(p.tan, 0.5));
            s.slab(-3.8, -4.4, -2.8, 1.3, 0.3, p.polymer);
            s.handle(8.1, -2.1, p.polymer);
            s.trigger(9.0, -2.4, p.dark);
            s.plate(&poly(&[(6.2, -0.5), (15.4, -0.5), (15.4, -2.4), (14.5, -3.5), (10.9, -3.5), (10.6, -2.6), (6.4, -2.2)]), p.steel);
            s.slab(6.0, -0.9, 15.8, 1.5, 0.35, p.dark);
            s.bar(6.4, 1.0, 15.4, 1.25, p.worn);
            s.fill(&rrect(10.3, -0.3, 13.8, 0.8, 0.2), |_| p.hole);
            s.plate(&poly(&[(9.2, -0.4), (10.2, -0.4), (10.2, 0.8)]), p.steel);
            s.pins(&[(7.2, -1.3), (14.7, -1.4)], p.steel);
            s.slab(15.4, -2.3, 24.4, 1.3, 0.45, p.tan);
            s.vents(16.4, 24.0, -0.8, 0.2, 4, tone(p.tan, 0.3));
            s.bar(15.8, -1.9, 24.0, -1.6, tone(p.tan, 0.55));
            s.rail(6.2, 24.2, 1.4, p.dark);
            barrel(s, kind, mods, 24.4, -0.25, 0.55, birdcage);
            s.plate(&poly(&[(24.7, 0.2), (26.6, 0.2), (26.0, 3.0), (25.3, 3.0)]), p.dark);
            open_sights(s, mods, vec2(7.0, 2.0));
        }
        WeaponKind::Ak => {
            s.plate(&poly(&[(-3.4, 1.0), (5.8, 0.7), (5.8, -1.7), (1.6, -2.1), (-3.0, -4.2)]), p.wood);
            s.bar(-2.4, -0.8, 5.0, -0.55, tone(p.wood, 0.55));
            s.bar(-2.0, 0.2, 4.6, 0.36, tone(p.wood, 1.5));
            s.slab(-4.0, -4.3, -3.0, 1.1, 0.2, p.steel);
            s.handle(7.8, -2.1, tone(p.wood, 0.7));
            s.trigger(8.8, -2.3, p.dark);
            s.slab(5.4, -2.5, 17.0, 0.6, 0.3, p.steel);
            s.plate(&poly(&[(5.8, 0.4), (16.6, 0.4), (16.6, 1.2), (15.6, 1.7), (6.4, 1.7), (5.8, 1.1)]), p.dark);
            for x in [8.0, 10.0, 12.0] {
                s.bar(x, 0.7, x + 0.35, 1.5, tone(p.dark, 1.7));
            }
            s.fill(&rrect(11.2, 0.1, 15.4, 0.9, 0.2), |_| p.hole);
            s.plate(&poly(&[(9.4, -0.2), (13.6, -0.5), (13.6, -0.1), (9.4, 0.3)]), p.worn);
            s.pins(&[(6.6, -1.6), (10.2, -1.7), (15.8, -1.6)], p.steel);
            s.plate(&poly(&[(16.8, -2.6), (23.0, -2.2), (23.6, -0.6), (23.6, 0.3), (16.8, 0.4)]), p.wood);
            s.plate(&poly(&[(17.2, 0.6), (23.4, 0.6), (23.0, 1.9), (17.6, 1.9)]), tone(p.wood, 0.9));
            s.bar(17.6, -1.2, 23.0, -0.95, tone(p.wood, 0.5));
            s.slab(16.6, 0.5, 18.4, 2.6, 0.2, p.dark);
            s.tube(23.4, 25.6, 1.1, 0.55, p.dark, false);
            barrel(s, kind, mods, 23.4, -0.35, 0.6, |s, tip| s.plate(&poly(&[(tip - 2.2, -1.2), (tip, -1.4), (tip - 0.9, 0.5), (tip - 2.2, 0.5)]), p.dark));
            s.plate(&poly(&[(25.4, 0.0), (27.4, 0.0), (27.0, 3.2), (26.2, 3.2)]), p.dark);
        }
        WeaponKind::Aug => {
            s.plate(&poly(&[(-4.2, 2.2), (9.8, 2.2), (14.2, 1.0), (14.2, -1.8), (9.6, -2.6), (4.4, -3.4), (-1.2, -4.0), (-4.2, -3.6)]), p.olive);
            s.slab(-4.8, -4.0, -3.8, 2.3, 0.4, p.polymer);
            s.bar(-3.2, 1.0, 9.0, 1.25, tone(p.olive, 1.45));
            s.bar(-3.0, -1.6, 6.0, -1.35, tone(p.olive, 0.5));
            s.fill(&rrect(2.6, -0.3, 6.8, 0.9, 0.3), |_| p.hole);
            // The big guard around the whole hand.
            s.plate(&poly(&[(9.6, -2.2), (11.8, -2.2), (11.6, -6.6), (9.2, -6.4)]), p.olive);
            s.bar(11.6, -6.6, 15.6, -6.1, tone(p.olive, 0.7));
            s.fill(&poly(&[(14.8, -2.0), (15.6, -2.0), (16.0, -6.4), (15.2, -6.5)]), |_| tone(p.olive, 0.9));
            s.slab(13.6, -1.6, 19.0, 1.1, 0.4, p.steel);
            s.plate(&poly(&[(16.2, -1.4), (18.2, -1.4), (18.0, -6.0), (16.4, -6.0)]), tone(p.olive, 0.85));
            s.plate(&poly(&[(4.0, 2.0), (6.0, 2.0), (6.6, 3.4), (5.2, 3.4)]), p.steel);
            s.plate(&poly(&[(12.4, 1.2), (14.6, 1.2), (13.4, 3.4), (12.0, 3.4)]), p.steel);
            s.tube(3.4, 14.2, 4.0, 0.95, p.dark, false);
            s.slab(2.8, 2.7, 4.6, 5.3, 0.4, p.dark);
            s.slab(12.6, 2.6, 14.6, 5.4, 0.4, p.dark);
            s.bar(14.2, 3.0, 14.8, 5.0, LinearRgba::rgb(0.5, 0.8, 1.3));
            barrel(s, kind, mods, 19.0, -0.25, 0.6, birdcage);
        }
        WeaponKind::Dmr => {
            s.plate(&poly(&[(-3.8, 1.4), (4.8, 1.0), (6.4, 0.6), (6.4, -1.6), (4.6, -2.8), (2.4, -2.4), (-0.6, -4.4), (-3.8, -4.4)]), p.wood);
            s.slab(0.0, 1.0, 4.4, 2.1, 0.4, tone(p.wood, 0.85));
            s.bar(-3.0, -0.6, 5.6, -0.4, tone(p.wood, 1.4));
            s.slab(-4.6, -4.6, -3.6, 1.5, 0.2, p.polymer);
            s.handle(8.1, -1.9, p.wood);
            s.trigger(9.0, -2.0, p.dark);
            s.slab(6.0, -2.3, 19.4, 1.4, 0.3, p.steel);
            s.bar(6.6, 0.9, 19.0, 1.1, p.worn);
            s.fill(&rrect(11.2, 0.0, 14.8, 0.95, 0.2), |_| p.hole);
            s.pins(&[(7.0, -1.5), (16.4, -1.5)], p.steel);
            s.plate(&poly(&[(17.6, -2.4), (27.0, -1.9), (27.4, 0.0), (27.0, 0.9), (17.6, 1.0)]), p.wood);
            s.vents(19.0, 26.6, -0.5, 0.2, 4, tone(p.wood, 0.35));
            scope(s, 6.2, 19.6, 3.5);
            barrel(s, kind, mods, 27.0, -0.3, 0.6, birdcage);
            s.tube(27.0, 29.6, 0.9, 0.4, p.dark, false);
        }
        WeaponKind::Sniper => {
            s.plate(&poly(&[(-4.2, 0.9), (3.0, 0.9), (8.6, 1.0), (8.6, -1.9), (6.2, -2.2), (3.4, -1.6), (1.0, -4.4), (-4.2, -4.4)]), p.olive);
            s.fill(&poly(&[(-1.6, -1.0), (1.4, -0.8), (0.2, -2.9), (-1.6, -3.0)]), |_| p.hole);
            s.slab(-2.4, 0.7, 3.6, 2.1, 0.5, tone(p.olive, 0.8));
            s.slab(-5.0, -4.6, -4.0, 1.0, 0.3, p.polymer);
            s.handle(9.3, -1.9, p.olive);
            s.trigger(10.2, -2.1, p.dark);
            s.slab(8.0, -2.2, 19.0, 0.2, 0.4, p.olive);
            s.tube(8.0, 18.6, 0.5, 0.9, p.steel, false);
            s.fill(&rrect(11.0, 0.0, 14.6, 1.0, 0.2), |_| p.hole);
            s.plate(&poly(&[(18.4, -2.3), (26.0, -1.7), (26.6, -0.4), (18.4, 0.1)]), p.olive);
            s.vents(19.6, 26.0, -1.3, -0.7, 4, tone(p.olive, 0.35));
            scope(s, 6.4, 21.0, 3.5);
            // The bipod is folded along the barrel.
            s.plate(&poly(&[(25.0, -1.4), (33.0, -2.6), (33.2, -2.0), (25.2, -0.7)]), p.dark);
            barrel(s, kind, mods, 18.6, 0.1, 0.7, brake);
        }
        WeaponKind::Lmg => {
            s.plate(&poly(&[(-3.4, 1.3), (2.0, 1.3), (5.8, 0.9), (5.8, -1.7), (2.6, -2.1), (-0.4, -4.6), (-3.4, -4.6)]), p.polymer);
            s.bar(-2.4, 0.2, 5.0, 0.4, tone(p.polymer, 1.9));
            s.slab(-4.2, -4.8, -3.2, 1.4, 0.3, tone(p.polymer, 0.8));
            s.handle(8.1, -2.4, p.polymer);
            s.trigger(9.0, -2.7, p.dark);
            s.slab(5.4, -2.8, 20.0, 1.2, 0.35, p.steel);
            s.pins(&[(6.8, -1.8), (9.0, -1.0), (18.6, -1.8)], p.steel);
            s.bar(6.2, -0.4, 19.4, -0.2, p.worn);
            s.fill(&rrect(11.6, 0.4, 16.4, 1.5, 0.2), |_| p.hole);
            let mut cover = Shape::default();
            cover.plate(&poly(&[(7.4, 1.0), (19.4, 1.0), (18.8, 2.5), (8.2, 2.6)]), p.dark);
            cover.bar(8.6, 2.1, 18.4, 2.3, p.worn);
            cover.rail(8.4, 15.4, 2.4, p.dark);
            *s = hinged(std::mem::take(s), &cover, vec2(7.6, 1.2), if open { 1.0 } else { 0.0 });
            // The belt climbs out of the box into the feed.
            for k in 0..5 {
                let at = vec2(14.6 + 0.4 * (k as f32 * 1.3).sin(), -2.2 + 0.85 * k as f32);
                s.bar(at.x - 1.5, at.y, at.x + 1.5, at.y + 0.55, p.brass);
                s.bar(at.x + 0.8, at.y + 0.05, at.x + 1.9, at.y + 0.45, metal(0.55, 0.3, 0.18));
            }
            s.slab(19.8, -1.8, 26.6, 0.9, 0.4, p.polymer);
            s.vents(20.6, 26.2, -0.9, 0.1, 4, p.hole);
            s.tube(20.0, 27.0, 1.5, 0.45, p.dark, false);
            // The carrying handle.
            s.bar(18.8, 1.8, 19.3, 3.6, p.dark);
            s.slab(17.4, 3.4, 22.6, 4.3, 0.3, p.polymer);
            barrel(s, kind, mods, 26.4, -0.3, 0.75, brake);
            s.plate(&poly(&[(27.0, -0.9), (28.0, -0.9), (31.6, -9.2), (30.5, -9.4)]), p.dark);
            s.plate(&poly(&[(28.0, -0.9), (29.0, -0.9), (26.0, -9.4), (24.9, -9.2)]), p.dark);
            s.slab(30.2, -9.9, 32.4, -9.0, 0.2, p.polymer);
            s.slab(24.2, -9.9, 26.4, -9.0, 0.2, p.polymer);
        }
        WeaponKind::Smg => {
            s.bar(-2.4, 0.1, 5.4, 0.7, p.steel);
            s.bar(-2.4, -1.0, 5.4, -0.5, p.dark);
            s.slab(-3.6, -4.2, -2.3, 1.0, 0.4, p.polymer);
            s.handle(7.0, -2.2, p.polymer);
            s.trigger(7.9, -2.4, p.dark);
            s.plate(&poly(&[(4.8, -2.4), (14.6, -2.4), (15.2, -1.2), (15.2, 1.4), (4.8, 1.4)]), p.steel);
            s.bar(5.2, 0.9, 14.8, 1.1, p.worn);
            s.fill(&rrect(8.2, -0.1, 11.0, 0.9, 0.2), |_| p.hole);
            s.slab(10.0, -3.6, 12.9, -1.8, 0.2, p.dark);
            s.pins(&[(5.8, -1.4), (13.8, -1.6)], p.steel);
            s.slab(14.8, -1.9, 20.4, 1.0, 0.5, p.polymer);
            s.vents(15.6, 20.0, -0.8, 0.1, 3, p.hole);
            s.tube(12.0, 20.0, 1.7, 0.4, p.dark, false);
            barrel(s, kind, mods, 20.2, -0.3, 0.5, ring);
            s.plate(&poly(&[(19.0, 0.9), (20.4, 0.9), (20.0, 2.8), (19.4, 2.8)]), p.dark);
            open_sights(s, mods, vec2(5.6, 1.4));
        }
        WeaponKind::Vector => {
            s.bar(-2.4, -0.1, 4.2, 0.7, p.steel);
            s.plate(&poly(&[(-3.4, 1.1), (-2.2, 1.1), (-2.2, -3.4), (-3.4, -3.6)]), p.polymer);
            s.handle(6.4, -2.4, p.polymer);
            s.trigger(7.0, -2.6, p.dark);
            // The body drops deep in front of the grip, where the bolt goes down.
            s.plate(&poly(&[(3.8, 1.4), (17.2, 1.4), (17.2, -1.0), (14.4, -2.4), (13.4, -5.0), (9.4, -5.0), (9.0, -2.2), (3.8, -2.2)]), p.polymer);
            s.bar(4.4, 0.7, 16.8, 0.95, tone(p.polymer, 2.2));
            s.plate(&poly(&[(9.8, 0.2), (14.6, 0.2), (13.0, -4.2), (9.8, -4.2)]), p.steel);
            s.fill(&rrect(10.6, -0.4, 13.8, 0.6, 0.2), |_| p.hole);
            s.pins(&[(5.0, -1.2), (12.4, -3.4), (16.2, -0.4)], p.steel);
            s.rail(4.4, 16.6, 1.4, p.dark);
            barrel(s, kind, mods, 17.0, -0.4, 0.55, ring);
            open_sights(s, mods, vec2(4.8, 2.0));
        }
        WeaponKind::MachinePistol => {
            s.plate(&poly(&[(3.4, -0.8), (6.9, -0.8), (6.5, -3.4), (6.3, -5.6), (3.3, -5.4), (3.6, -3.0)]), p.polymer);
            for k in 0..3 {
                s.bar(3.9, -2.4 - k as f32 * 0.9, 6.0, -2.15 - k as f32 * 0.9, tone(p.polymer, 0.45));
            }
            s.trigger(6.8, -0.9, p.dark);
            s.slab(2.6, -1.5, 13.4, 0.2, 0.25, p.dark);
            s.bar(3.2, -0.6, 13.0, -0.45, p.worn);
            barrel(s, kind, mods, 12.6, 0.3, 0.45, ring);
        }
        WeaponKind::Pistol => {
            s.plate(&poly(&[(3.4, -0.8), (6.8, -0.8), (6.3, -3.2), (6.0, -6.2), (2.8, -5.9), (3.5, -2.6)]), p.polymer);
            for k in 0..4 {
                s.bar(3.6 - 0.12 * k as f32, -2.2 - k as f32 * 0.85, 5.8 - 0.05 * k as f32, -1.95 - k as f32 * 0.85, tone(p.polymer, 0.45));
            }
            s.trigger(6.7, -0.9, p.dark);
            s.slab(3.0, -1.5, 13.2, 0.1, 0.25, p.dark);
            s.bar(8.8, -1.35, 12.8, -1.0, p.hole);
            barrel(s, kind, mods, 11.0, 0.5, 0.45, |_, _| {});
        }
        WeaponKind::Revolver => {
            s.plate(&poly(&[(3.6, 0.4), (6.2, -0.6), (5.8, -2.6), (5.1, -6.4), (2.2, -6.0), (2.9, -3.2), (2.9, -1.0)]), p.wood);
            s.bar(3.2, -3.4, 4.8, -3.2, tone(p.wood, 1.6));
            s.trigger(6.0, -1.4, p.worn);
            s.plate(&poly(&[(4.4, 1.7), (10.6, 1.9), (10.6, -1.9), (5.4, -1.9), (4.4, -0.4)]), p.steel);
            let (cx, cy) = if open { (7.8, -3.6) } else { (7.8, -0.1) };
            if open {
                s.bar(9.4, -3.2, 10.2, -1.0, p.steel);
            }
            s.slab(cx - 2.1, cy - 1.7, cx + 2.1, cy + 1.7, 0.5, p.worn);
            for dy in [-1.0, 0.0, 1.0] {
                s.bar(cx - 1.6, cy + dy - 0.16, cx + 1.0, cy + dy + 0.16, tone(p.dark, 0.8));
            }
            barrel(s, kind, mods, 10.4, 0.6, 0.75, |s, tip| s.plate(&poly(&[(tip - 1.8, 1.3), (tip - 0.2, 1.3), (tip - 0.6, 2.5), (tip - 1.3, 2.5)]), p.dark));
            s.tube(10.4, 15.6, -0.8, 0.5, p.dark, false);
        }
        WeaponKind::SawnOff => {
            s.plate(&poly(&[(-1.6, -3.4), (0.4, -4.9), (2.6, -4.2), (6.6, -1.6), (7.0, 1.0), (4.4, 1.3), (1.6, -0.6)]), p.wood);
            s.bar(0.6, -3.0, 2.8, -2.8, tone(p.wood, 1.5));
            s.plate(&poly(&[(5.8, 1.5), (9.8, 1.5), (9.8, -1.9), (6.4, -1.9)]), p.steel);
            s.plate(&poly(&[(5.8, 1.4), (6.8, 1.4), (6.0, 2.9), (5.2, 2.6)]), p.worn);
            s.trigger(6.2, -1.7, p.dark);
            let mut front = Shape::default();
            front.tube(9.6, 19.0, -0.85, 0.8, p.steel, true);
            front.tube(9.6, 19.0, 0.75, 0.8, p.steel, true);
            front.bar(18.7, -1.6, 19.1, 1.5, p.hole);
            front.plate(&poly(&[(10.0, -1.4), (16.0, -1.4), (15.4, -3.2), (11.0, -3.2)]), p.wood);
            if open {
                front.bar(9.0, 0.4, 9.7, 1.2, p.brass);
                front.bar(9.0, -1.2, 9.7, -0.4, p.brass);
            }
            *s = hinged(std::mem::take(s), &front, vec2(9.8, -1.8), if open { -0.62 } else { 0.0 });
        }
        WeaponKind::Shotgun => {
            s.plate(&poly(&[(-3.4, 0.7), (2.4, 0.6), (7.2, 0.9), (7.2, -1.7), (4.6, -2.8), (1.6, -2.3), (-3.4, -4.4)]), p.wood);
            s.bar(-2.6, -0.5, 5.8, -0.3, tone(p.wood, 1.45));
            s.slab(-4.2, -4.6, -3.2, 0.8, 0.2, p.polymer);
            s.trigger(6.6, -1.8, p.dark);
            s.slab(6.8, -2.4, 14.4, 1.3, 0.35, p.steel);
            s.bar(7.2, 0.8, 14.0, 1.0, p.worn);
            s.fill(&rrect(9.0, -0.4, 12.6, 0.8, 0.2), |_| p.hole);
            s.pins(&[(7.8, -1.5), (13.4, -1.6)], p.steel);
            let tip = if mods.has(Mods::BARREL) { 31.0 } else { 26.0 };
            s.tube(14.0, tip - 1.6, -1.7, 0.75, p.dark, false);
            s.tube(14.0, tip, 0.2, 0.8, p.steel, true);
            s.slab(tip - 2.8, -2.6, tip - 1.4, 0.9, 0.2, p.dark);
            s.fill(&arc(vec2(tip - 0.7, 1.2), 0.42, 0.0, TAU, 6), |_| p.brass);
            // Spare shells in a rack on the side.
            for k in 0..4 {
                let x = 7.6 + 1.5 * k as f32;
                s.bar(x, -1.5, x + 1.0, 0.1, rgb(0.6, 0.12, 0.09));
                s.bar(x, -1.9, x + 1.0, -1.4, p.brass);
            }
        }
        WeaponKind::GrenadeLauncher => {
            s.plate(&poly(&[(-3.4, 0.9), (4.6, 1.5), (4.6, -1.5), (1.6, -1.9), (-1.0, -4.4), (-3.4, -4.4)]), p.polymer);
            s.slab(-4.2, -4.6, -3.2, 1.0, 0.3, tone(p.polymer, 0.8));
            s.handle(6.4, -2.4, p.polymer);
            s.trigger(7.2, -2.8, p.dark);
            s.slab(4.2, -2.8, 9.0, 2.3, 0.5, p.steel);
            s.pins(&[(5.4, 1.2), (5.4, -1.6)], p.steel);
            let mut front = Shape::default();
            front.slab(8.0, -6.4, 16.4, 3.4, 1.6, p.steel);
            for y in [-4.7, -1.5, 1.5] {
                front.fill(&rrect(8.8, y - 0.6, 15.6, y + 0.7, 0.4), |q| tone(p.dark, 0.6 + 0.5 * (q.y - y + 0.6)));
            }
            front.bar(11.8, -6.0, 12.4, 3.0, p.worn);
            front.tube(16.2, 24.0, 0.0, 2.2, p.olive.with_alpha(0.0), false);
            front.bar(23.5, -2.0, 24.1, 2.0, p.hole);
            front.slab(16.6, -3.4, 22.4, -1.6, 0.4, p.polymer);
            front.rail(9.4, 16.0, 3.2, p.dark);
            *s = hinged(std::mem::take(s), &front, vec2(8.4, -5.4), if open { -0.42 } else { 0.0 });
        }
        WeaponKind::Rocket => {
            s.slab(-14.0, -2.5, 30.0, 2.7, 0.8, p.olive);
            s.bar(-13.0, 1.5, 29.0, 1.9, tone(p.olive, 1.5));
            s.bar(-13.0, -1.9, 29.0, -1.4, tone(p.olive, 0.55));
            s.slab(-15.4, -3.3, -11.4, 3.5, 0.5, p.polymer);
            s.slab(27.2, -3.3, 31.4, 3.5, 0.5, p.polymer);
            s.bar(31.0, -2.4, 31.6, 2.6, p.hole);
            for x in [-6.0, 20.0] {
                s.bar(x, -2.6, x + 1.0, 2.8, tone(p.olive, 0.5));
            }
            s.bar(3.0, 0.1, 16.0, 0.5, rgb(0.85, 0.68, 0.18));
            s.bar(3.0, -0.8, 11.0, -0.5, rgb(0.8, 0.78, 0.7));
            s.handle(7.6, -2.6, p.polymer);
            s.trigger(8.5, -2.6, p.dark);
            s.plate(&poly(&[(10.4, 2.6), (13.8, 2.6), (13.2, 6.4), (11.2, 6.4)]), p.dark);
            s.bar(11.4, 4.0, 12.9, 5.8, LinearRgba::rgb(0.2, 0.4, 0.5));
            s.bar(26.0, 2.6, 26.5, 5.6, p.dark);
        }
        WeaponKind::Minigun => {
            s.slab(-6.0, -4.4, 8.0, 3.6, 1.2, p.olive);
            s.bar(-5.0, 2.3, 7.4, 2.7, tone(p.olive, 1.5));
            s.pins(&[(-4.6, -3.2), (-4.6, 1.4), (6.6, -3.2), (6.6, 1.4)], p.steel);
            s.handle(1.4, -4.4, p.polymer);
            s.slab(-3.4, 3.4, 5.4, 9.4, 0.8, tone(p.olive, 0.85));
            s.bar(-2.6, 6.2, 4.6, 6.5, tone(p.olive, 0.5));
            s.slab(7.4, -3.6, 11.4, 2.8, 0.5, p.steel);
            s.tube(11.0, 32.0, -2.3, 0.75, p.steel, true);
            s.tube(11.0, 32.0, 1.5, 0.75, p.steel, true);
            s.tube(11.0, 33.0, -0.4, 0.85, p.worn, true);
            for x in [19.6, 30.0] {
                s.slab(x, -3.5, x + 1.8, 2.8, 0.3, p.worn);
            }
        }
        WeaponKind::Mortar => return round(),
    }
    if mods.has(Mods::SIGHT) {
        let (at, k) = rail(kind);
        red_dot(s, at, k);
    }
    if mods.has(Mods::GRIP) {
        let at = under(kind);
        s.slab(at.x - 1.7, at.y - 0.5, at.x + 1.7, at.y + 0.5, 0.2, p.dark);
        s.plate(&poly(&[(at.x - 1.0, at.y - 0.3), (at.x + 1.0, at.y - 0.3), (at.x + 0.8, at.y - 5.0), (at.x - 1.1, at.y - 5.0)]), p.polymer);
        for k in 0..3 {
            let y = at.y - 1.6 - k as f32;
            s.bar(at.x - 0.8, y, at.x + 0.7, y + 0.25, tone(p.polymer, 0.45));
        }
    }
    std::mem::take(s)
}

/// The magazine or the ammunition box, where it sits in the gun.
pub fn mag(kind: WeaponKind) -> Option<Shape> {
    let p = paint();
    let mut m = Shape::default();
    let ribs = |m: &mut Shape, at: &[(f32, f32, f32)], c: LinearRgba| {
        for &(x0, x1, y) in at {
            m.bar(x0, y, x1, y + 0.3, tone(c, 0.5));
        }
    };
    match kind {
        WeaponKind::Rifle => {
            m.plate(&poly(&[(11.2, -2.6), (14.2, -2.6), (14.5, -5.6), (15.2, -8.8), (12.1, -9.3), (11.5, -5.8)]), p.dark);
            ribs(&mut m, &[(11.9, 14.2, -4.8), (12.0, 14.5, -6.2), (12.3, 14.8, -7.6)], p.worn);
        }
        WeaponKind::Ak => {
            m.plate(&poly(&[(11.2, -2.2), (14.2, -2.2), (14.9, -5.2), (16.6, -8.8), (14.0, -10.3), (12.0, -6.4)]), metal(0.27, 0.23, 0.2));
            ribs(&mut m, &[(12.0, 14.2, -4.4), (12.6, 14.9, -6.0), (13.4, 15.6, -7.6)], p.worn);
        }
        WeaponKind::Aug => {
            m.plate(&poly(&[(-0.4, -3.4), (3.0, -3.4), (3.2, -6.4), (2.6, -9.6), (-1.0, -9.2), (-0.6, -6.4)]), rgb(0.3, 0.3, 0.24));
            for k in 0..5 {
                m.bar(0.0, -4.8 - 0.85 * k as f32, 2.4, -4.4 - 0.85 * k as f32, p.brass);
            }
        }
        WeaponKind::Dmr => {
            m.slab(10.8, -7.0, 14.0, -2.0, 0.3, p.dark);
            ribs(&mut m, &[(11.2, 13.6, -4.0), (11.2, 13.6, -5.4)], p.worn);
        }
        WeaponKind::Sniper => m.slab(12.0, -5.0, 15.6, -1.9, 0.3, p.dark),
        WeaponKind::Lmg => {
            m.slab(10.0, -10.2, 18.0, -2.6, 0.5, p.olive);
            m.bar(10.6, -4.2, 17.4, -3.9, tone(p.olive, 0.5));
            m.bar(12.4, -7.8, 15.8, -6.0, tone(p.olive, 1.5));
            m.bar(13.0, -2.8, 14.8, -2.0, p.brass);
        }
        WeaponKind::Smg => {
            m.plate(&poly(&[(10.3, -2.4), (12.6, -2.4), (12.9, -6.4), (13.6, -10.6), (11.2, -11.0), (10.6, -6.6)]), p.dark);
            ribs(&mut m, &[(10.8, 12.5, -4.6), (10.9, 12.7, -6.2), (11.2, 12.9, -7.8), (11.3, 13.1, -9.4)], p.worn);
        }
        WeaponKind::Vector => {
            m.plate(&poly(&[(9.8, -3.0), (12.4, -3.0), (12.0, -10.8), (9.4, -10.8)]), p.dark);
            ribs(&mut m, &[(9.9, 11.9, -6.0), (9.8, 11.8, -7.6), (9.7, 11.7, -9.2)], p.worn);
        }
        WeaponKind::MachinePistol => m.slab(4.0, -10.6, 6.2, -1.4, 0.3, p.steel),
        WeaponKind::Pistol => m.plate(&poly(&[(3.6, -1.4), (5.8, -1.4), (5.4, -6.8), (2.7, -6.6)]), p.steel),
        _ => return None,
    }
    Some(m)
}

/// The bolt, slide, pump or hammer, with the bright steel of a moving part.
pub fn bolt(kind: WeaponKind) -> Option<Shape> {
    let p = paint();
    let mut b = Shape::default();
    let slide = |b: &mut Shape, x0: f32, x1: f32| {
        b.slab(x0, -0.1, x1, 1.7, 0.25, p.steel);
        b.bar(x0 + 0.3, 1.25, x1 - 0.3, 1.45, p.worn);
        for k in 0..4 {
            b.bar(x0 + 0.5 + 0.45 * k as f32, 0.1, x0 + 0.7 + 0.45 * k as f32, 1.2, p.hole);
        }
        b.fill(&rrect(x1 - 5.8, 0.7, x1 - 3.2, 1.7, 0.1), |_| p.hole);
        b.bar(x1 - 1.0, 1.6, x1 - 0.5, 2.3, p.dark);
        b.bar(x0 + 0.5, 1.6, x0 + 1.3, 2.3, p.dark);
    };
    match kind {
        WeaponKind::Rifle => {
            b.bar(10.5, -0.2, 13.7, 0.7, p.worn);
            b.slab(6.2, 1.0, 8.0, 1.7, 0.2, p.steel);
        }
        WeaponKind::Ak | WeaponKind::Dmr => {
            b.bar(11.3, 0.2, 15.2, 0.85, p.worn);
            b.slab(14.0, 0.3, 15.2, 1.9, 0.3, p.worn);
        }
        WeaponKind::Lmg => {
            b.bar(11.8, 0.6, 16.2, 1.4, p.worn);
            b.slab(14.6, -1.0, 16.4, 0.1, 0.3, p.worn);
        }
        WeaponKind::Aug => {
            b.bar(2.8, -0.2, 6.6, 0.8, p.worn);
            b.slab(14.8, 0.9, 16.4, 2.0, 0.2, p.steel);
        }
        WeaponKind::Vector => b.bar(10.8, -0.3, 13.6, 0.5, p.worn),
        WeaponKind::Smg => {
            b.bar(8.4, 0.0, 10.8, 0.8, p.worn);
            b.slab(12.9, 1.2, 14.4, 2.7, 0.3, p.worn);
        }
        WeaponKind::Pistol => slide(&mut b, 3.0, 13.4),
        WeaponKind::MachinePistol => slide(&mut b, 2.6, 13.4),
        WeaponKind::Revolver => b.plate(&poly(&[(4.0, 1.4), (5.4, 1.5), (4.9, 3.2), (3.4, 3.0)]), p.worn),
        WeaponKind::Shotgun => {
            b.plate(&poly(&[(14.2, -0.8), (20.4, -0.8), (20.0, -3.4), (14.6, -3.4)]), p.wood);
            for k in 0..6 {
                b.bar(14.9 + 0.9 * k as f32, -3.1, 15.2 + 0.9 * k as f32, -1.1, tone(p.wood, 0.45));
            }
        }
        WeaponKind::Sniper => {
            b.tube(10.6, 14.8, 0.5, 0.5, p.worn, false);
            b.plate(&poly(&[(10.0, 0.4), (11.0, 0.4), (11.0, -1.4), (10.0, -1.4)]), p.worn);
            b.plate(&arc(vec2(10.5, -1.6), 0.95, 0.0, TAU, 10), p.steel);
        }
        _ => return None,
    }
    Some(b)
}

pub fn shell() -> Shape {
    let mut s = Shape::default();
    s.plate(&rrect(-0.9, -1.0, 0.9, 2.2, 0.3), rgb(0.62, 0.11, 0.08));
    s.bar(-0.95, -1.8, 0.95, -0.9, paint().brass);
    s
}

pub fn round() -> Shape {
    let mut s = Shape::default();
    s.plate(&poly(&[(-1.3, -4.5), (1.3, -4.5), (1.3, 2.5), (0.0, 5.0), (-1.3, 2.5)]), rgb(0.33, 0.36, 0.24));
    s.bar(-1.3, -1.0, 1.3, -0.3, rgb(0.8, 0.68, 0.2));
    s
}

/// Every gun mesh, made the first time someone carries a gun with those parts.
#[derive(Resource, Default)]
pub struct GunArt {
    bodies: HashMap<(WeaponKind, Mods, bool), Handle<Mesh>>,
    whole: HashMap<(WeaponKind, Mods), Handle<Mesh>>,
    mags: HashMap<WeaponKind, Handle<Mesh>>,
    bolts: HashMap<WeaponKind, Handle<Mesh>>,
    loose: HashMap<WeaponKind, Option<Handle<Mesh>>>,
}

impl GunArt {
    pub fn body(&mut self, meshes: &mut Assets<Mesh>, w: (WeaponKind, Mods), open: bool) -> Handle<Mesh> {
        self.bodies.entry((w.0, w.1, open)).or_insert_with(|| meshes.add(body(w.0, w.1, open).mesh())).clone()
    }

    pub fn mag(&mut self, meshes: &mut Assets<Mesh>, kind: WeaponKind) -> Handle<Mesh> {
        self.mags.entry(kind).or_insert_with(|| mag(kind).map_or_else(Handle::default, |m| meshes.add(m.mesh()))).clone()
    }

    pub fn bolt(&mut self, meshes: &mut Assets<Mesh>, kind: WeaponKind) -> Handle<Mesh> {
        self.bolts.entry(kind).or_insert_with(|| bolt(kind).map_or_else(Handle::default, |m| meshes.add(m.mesh()))).clone()
    }

    /// A magazine that left the gun, around its own middle.
    pub fn loose_mag(&mut self, meshes: &mut Assets<Mesh>, kind: WeaponKind) -> Option<Handle<Mesh>> {
        let made = self.loose.entry(kind).or_insert_with(|| mag(kind).map(|m| meshes.add(Shape::default().join(&m, -spec(kind, Mods::NONE).well, 0.0).mesh())));
        made.clone()
    }

    /// The gun in one piece, for the ground, the back and a dead hand.
    pub fn whole(&mut self, meshes: &mut Assets<Mesh>, w: (WeaponKind, Mods)) -> Handle<Mesh> {
        self.whole
            .entry(w)
            .or_insert_with(|| {
                let parts = [mag(w.0), Some(body(w.0, w.1, false)), bolt(w.0)];
                meshes.add(parts.into_iter().flatten().fold(Shape::default(), |all, part| all.join(&part, Vec2::ZERO, 0.0)).mesh())
            })
            .clone()
    }
}

// ---- Loading.

/// The sound of one step of a reload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Beat {
    Release,
    MagOut,
    MagDrop,
    Pouch,
    MagIn,
    Slap,
    Charge,
    ChargeRelease,
    SlideRelease,
    BoltUp,
    BoltBack,
    BoltForward,
    BoltDown,
    Shell,
    PumpBack,
    PumpForward,
    CylinderOut,
    Eject,
    SpeedLoad,
    CylinderIn,
    CoverOpen,
    BeltIn,
    CoverClose,
    BreakOpen,
    ShellsOut,
    BreakClose,
    TubeIn,
    TubeLock,
}

/// Where the free hand goes.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Fore,
    /// On the magazine in the gun, and below it with the magazine drawn.
    Well,
    Clear,
    Pouch,
    Knob,
    Back,
    /// The feed or the breech.
    Port,
}

/// What is in the free hand. The old magazine falls where `Old` turns into `Gone`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Load {
    /// The magazine sits in the gun.
    In,
    Old,
    Gone,
    New,
    /// A single round in the hand. The gun has no magazine to take out.
    Round,
}

/// From `at` on, 0..1 through the reload: the hand has arrived, holds `load`, and the gun points `tilt` over the aim.
#[derive(Clone, Copy)]
struct Step {
    at: f32,
    hand: At,
    load: Load,
    tilt: f32,
    open: bool,
    beat: Option<Beat>,
}

const fn s(at: f32, hand: At, load: Load, tilt: f32) -> Step {
    Step { at, hand, load, tilt, open: false, beat: None }
}
const fn b(at: f32, hand: At, load: Load, tilt: f32, beat: Beat) -> Step {
    Step { at, hand, load, tilt, open: false, beat: Some(beat) }
}
const fn o(at: f32, hand: At, load: Load, tilt: f32, beat: Beat) -> Step {
    Step { at, hand, load, tilt, open: true, beat: Some(beat) }
}

use At::{Back, Clear, Fore, Knob, Port, Pouch, Well};
use Load::{Gone, In, New, Old, Round};

const EMPTY_MAG: &[Step] = &[
    s(0.0, Fore, In, 0.0), b(0.11, Well, In, 0.34, Beat::Release), b(0.17, Well, Old, 0.4, Beat::MagOut), s(0.25, Clear, Old, 0.42), b(0.3, Clear, Gone, 0.38, Beat::MagDrop),
    b(0.42, Pouch, New, 0.3, Beat::Pouch), s(0.6, Clear, New, 0.44), b(0.67, Well, In, 0.4, Beat::MagIn), s(0.71, Clear, In, 0.32), b(0.75, Well, In, 0.3, Beat::Slap),
    s(0.83, Knob, In, 0.14), b(0.88, Back, In, 0.12, Beat::Charge), b(0.92, Knob, In, 0.06, Beat::ChargeRelease), s(1.0, Fore, In, 0.0),
];
const TOP_UP: &[Step] = &[
    s(0.0, Fore, In, 0.0), b(0.14, Well, In, 0.34, Beat::Release), b(0.2, Well, Old, 0.4, Beat::MagOut), s(0.3, Clear, Old, 0.42), b(0.36, Clear, Gone, 0.38, Beat::MagDrop),
    b(0.52, Pouch, New, 0.3, Beat::Pouch), s(0.74, Clear, New, 0.44), b(0.82, Well, In, 0.4, Beat::MagIn), s(0.87, Clear, In, 0.3), b(0.91, Well, In, 0.2, Beat::Slap), s(1.0, Fore, In, 0.0),
];
const PISTOL: &[Step] = &[
    s(0.0, Fore, In, 0.0), b(0.09, Fore, In, 0.5, Beat::Release), b(0.14, Fore, Gone, 0.55, Beat::MagOut), b(0.36, Pouch, New, 0.45, Beat::Pouch),
    s(0.55, Clear, New, 0.6), b(0.62, Well, In, 0.55, Beat::MagIn), b(0.7, Well, In, 0.35, Beat::Slap), s(0.8, Knob, In, 0.2), s(0.86, Back, In, 0.15), b(0.89, Knob, In, 0.08, Beat::SlideRelease), s(1.0, Fore, In, 0.0),
];
const PISTOL_TOP_UP: &[Step] = &[
    s(0.0, Fore, In, 0.0), b(0.11, Fore, In, 0.5, Beat::Release), b(0.17, Fore, Gone, 0.55, Beat::MagOut), b(0.44, Pouch, New, 0.45, Beat::Pouch),
    s(0.68, Clear, New, 0.6), b(0.76, Well, In, 0.55, Beat::MagIn), b(0.86, Well, In, 0.3, Beat::Slap), s(1.0, Fore, In, 0.0),
];
const BELT: &[Step] = &[
    s(0.0, Fore, In, 0.0), s(0.05, Port, In, 0.1), o(0.09, Port, In, 0.12, Beat::CoverOpen), o(0.18, Well, Old, 0.2, Beat::MagOut), o(0.29, Clear, Gone, 0.18, Beat::MagDrop), o(0.42, Pouch, New, 0.1, Beat::Pouch),
    o(0.58, Well, In, 0.2, Beat::MagIn), o(0.69, Port, In, 0.16, Beat::BeltIn), b(0.8, Port, In, 0.1, Beat::CoverClose), s(0.86, Knob, In, 0.05), b(0.9, Back, In, 0.04, Beat::Charge), b(0.94, Knob, In, 0.02, Beat::ChargeRelease),
    s(1.0, Fore, In, 0.0),
];
const BOLT: &[Step] = &[
    s(0.0, Fore, In, 0.0), b(0.07, Knob, In, 0.12, Beat::BoltUp), b(0.13, Back, In, 0.14, Beat::BoltBack), b(0.24, Well, Old, 0.24, Beat::MagOut), b(0.33, Clear, Gone, 0.24, Beat::MagDrop),
    b(0.47, Pouch, New, 0.2, Beat::Pouch), s(0.6, Clear, New, 0.26), b(0.66, Well, In, 0.22, Beat::MagIn), s(0.78, Back, In, 0.1), b(0.84, Knob, In, 0.08, Beat::BoltForward), b(0.9, Knob, In, 0.04, Beat::BoltDown), s(1.0, Fore, In, 0.0),
];
const BREAK: &[Step] = &[
    s(0.0, Fore, In, 0.0), o(0.09, Port, In, 0.45, Beat::BreakOpen), o(0.18, Port, In, 0.55, Beat::ShellsOut), o(0.35, Pouch, Round, 0.35, Beat::Pouch), o(0.5, Port, Round, 0.35, Beat::Shell), o(0.63, Port, In, 0.35, Beat::Shell),
    b(0.82, Fore, In, 0.15, Beat::BreakClose), s(1.0, Fore, In, 0.0),
];
const CYLINDER: &[Step] = &[
    s(0.0, Fore, In, 0.0), o(0.09, Port, In, 0.5, Beat::CylinderOut), o(0.21, Port, In, 1.05, Beat::Eject), o(0.41, Pouch, Round, 0.1, Beat::Pouch), o(0.62, Port, In, -0.2, Beat::SpeedLoad), b(0.84, Port, In, 0.2, Beat::CylinderIn),
    s(1.0, Fore, In, 0.0),
];
const TUBE: &[Step] = &[s(0.0, Fore, In, 0.0), b(0.16, Pouch, Round, 0.2, Beat::Pouch), b(0.5, Well, In, 0.25, Beat::TubeIn), b(0.78, Knob, In, 0.1, Beat::TubeLock), s(1.0, Fore, In, 0.0)];
const SHELL_OPEN: &[Step] = &[s(0.0, Fore, In, 0.0), b(1.0, Pouch, In, 0.3, Beat::Pouch)];
const SHELL_IN: &[Step] = &[s(0.0, Pouch, Round, 0.3), s(0.52, Clear, Round, 0.34), b(0.7, Well, In, 0.4, Beat::Shell), s(1.0, Pouch, In, 0.3)];
const SHELL_CLOSE: &[Step] = &[s(0.0, Pouch, In, 0.3), s(0.4, Fore, In, 0.12), b(0.55, Back, In, 0.1, Beat::PumpBack), b(0.8, Fore, In, 0.05, Beat::PumpForward), s(1.0, Fore, In, 0.0)];
const DRUM_OPEN: &[Step] = &[s(0.0, Fore, In, 0.0), o(0.5, Port, In, 0.35, Beat::BreakOpen), o(1.0, Pouch, In, 0.3, Beat::Pouch)];
const DRUM_IN: &[Step] = &[Step { open: true, ..s(0.0, Pouch, Round, 0.3) }, o(0.66, Port, In, 0.34, Beat::TubeIn), Step { open: true, ..s(1.0, Pouch, In, 0.3) }];
const DRUM_CLOSE: &[Step] = &[Step { open: true, ..s(0.0, Pouch, In, 0.3) }, b(0.5, Port, In, 0.1, Beat::BreakClose), s(1.0, Fore, In, 0.0)];

/// The steps a gun is loaded with now and how far through them it is.
fn script(w: &WeaponState, left: f32) -> (&'static [Step], f32) {
    use WeaponKind::*;
    if w.kind.shell_fed() {
        let [open, each, close] = if w.kind == Shotgun { [SHELL_OPEN, SHELL_IN, SHELL_CLOSE] } else { [DRUM_OPEN, DRUM_IN, DRUM_CLOSE] };
        let shell = w.shell_seconds();
        let missing = (w.kind.stats().mag - w.ammo).min(w.spare);
        let togo = (left - LOAD_CLOSE) / shell;
        return if togo <= 0.0 {
            (close, 1.0 - left / LOAD_CLOSE)
        } else if togo > missing as f32 {
            (open, 1.0 - (togo - missing as f32) * shell / LOAD_OPEN)
        } else {
            (each, 1.0 - (togo - (togo.ceil() - 1.0)))
        };
    }
    let steps = match w.kind {
        Pistol | MachinePistol => if w.ammo > 0 { PISTOL_TOP_UP } else { PISTOL },
        Lmg | Minigun => BELT,
        Sniper => BOLT,
        SawnOff => BREAK,
        Revolver => CYLINDER,
        Rocket | Mortar => TUBE,
        _ => if w.ammo > 0 { TOP_UP } else { EMPTY_MAG },
    };
    (steps, 1.0 - left / w.reload_seconds())
}

/// What the hands do at one moment of a reload.
pub struct Moment {
    /// The free hand, in gun space. None is at the pouches on the belt, and in between it is a share of the way.
    pub hand: Vec2,
    pub at_pouch: f32,
    pub load: Load,
    pub tilt: f32,
    pub open: bool,
    /// How far back the bolt or the pump is pulled, 0..1.
    pub pull: f32,
    /// 1 while a hand is on the bolt handle.
    pub on_knob: f32,
}

pub fn moment(w: &WeaponState, spec: &Spec, left: f32) -> Moment {
    let (steps, p) = script(w, left);
    let i = steps.iter().rposition(|k| k.at <= p).unwrap_or(0);
    let (a, z) = (&steps[i], &steps[(i + 1).min(steps.len() - 1)]);
    let u = ((p - a.at) / (z.at - a.at).max(1e-3)).clamp(0.0, 1.0);
    let u = u * u * (3.0 - 2.0 * u);
    let place = |at: At| match at {
        Fore => spec.fore,
        Well => spec.well,
        Clear => spec.well + spec.out * 6.5,
        Knob => spec.knob,
        Back => spec.knob - Vec2::X * spec.travel,
        Port => spec.port + Vec2::Y * 1.4,
        Pouch => Vec2::ZERO,
    };
    let of = |f: fn(At) -> bool| f(a.hand) as u8 as f32 * (1.0 - u) + f(z.hand) as u8 as f32 * u;
    let at_pouch = of(|h| h == Pouch);
    let hand = match (a.hand, z.hand) {
        (Pouch, h) | (h, Pouch) => place(h),
        (f, t) => place(f).lerp(place(t), u),
    };
    Moment {
        hand,
        at_pouch,
        load: a.load,
        tilt: a.tilt + (z.tilt - a.tilt) * u,
        open: a.open,
        pull: of(|h| h == Back),
        on_knob: of(|h| matches!(h, Knob | Back)),    }
}

/// The step a reload is at, which differs from the one before, and its sound.
pub fn beat(w: &WeaponState, left: f32) -> ((usize, u16), Option<Beat>) {
    let (steps, p) = script(w, left);
    let i = steps.iter().rposition(|k| k.at <= p).unwrap_or(0);
    ((steps.as_ptr() as usize + i, w.ammo), steps[i].beat)
}

/// Every sound a gun makes while it is loaded.
pub fn beats(kind: WeaponKind) -> Vec<Beat> {
    let full = kind.stats().reload;
    let mut all = Vec::new();
    for ammo in [0, 1] {
        let w = WeaponState { ammo, ..WeaponState::new(kind) };
        for k in 0..200 {
            all.extend(beat(&w, full * k as f32 / 200.0).1.filter(|b| !all.contains(b)));
        }
    }
    all
}

/// Empty cases that leave a gun.
#[derive(Message)]
pub struct Eject {
    pub at: Vec2,
    pub vel: Vec2,
    pub kind: WeaponKind,
    pub count: u8,
}

/// Shots from a gun with a suppressor make no flash and little noise.
pub fn quiet(world: &kickback_sim::World, shooter: PlayerId) -> bool {
    world.soldier(shooter).is_some_and(|s| s.held().mods.has(Mods::SUPPRESSOR))
}

/// An empty magazine that a soldier dropped.
#[derive(Component)]
pub struct Fallen {
    pub vel: Vec2,
    pub spin: f32,
    pub age: f32,
}

const LIES_FOR: f32 = 14.0;

pub fn fall(mut commands: Commands, time: Res<Time>, sim: Res<crate::Sim>, mut fallen: Query<(Entity, &mut Fallen, &mut Transform)>) {
    let dt = time.delta_secs().min(0.05);
    let map: &Map = &sim.0.map;
    for (e, mut f, mut tf) in &mut fallen {
        f.age += dt;
        if f.age > LIES_FOR {
            commands.entity(e).despawn();
            continue;
        }
        if f.vel == Vec2::ZERO {
            continue;
        }
        f.vel.y -= 900.0 * dt;
        let from = tf.translation.truncate();
        let to = from + f.vel * dt;
        tf.rotate_z(f.spin * dt);
        match map.raycast(from, to) {
            Some(hit) => {
                let at = hit.point + hit.normal * 1.2;
                (tf.translation.x, tf.translation.y) = (at.x, at.y);
                f.vel = (f.vel - 2.0 * f.vel.dot(hit.normal) * hit.normal) * 0.3;
                f.spin *= -0.4;
                if f.vel.length() < 45.0 {
                    f.vel = Vec2::ZERO;
                }
            }
            None => (tf.translation.x, tf.translation.y) = (to.x, to.y),
        }
    }
}

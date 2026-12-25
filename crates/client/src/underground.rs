//! What lies in the earth, seen where the picture cuts it open: roots, boulders, pipes, cables, bones, old shells, dens,
//! drains, a mine and the cellars of the houses. Client only. Whatever a crater comes too close to is gone.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::{prelude::*, sprite_render::AlphaMode2d};
use kickback_sim::{collapse::TreeKind, map::Map, place::Place};

use crate::{
    Sim,
    lighting::{PropMaterial, WritesDepth},
    soldier_view::{Shape, arc, rgb, rrect, tone},
    z,
};

/// Things lie at least this far under the turf.
const COVER: f32 = 26.0;
const BONE: (f32, f32, f32) = (0.63, 0.57, 0.45);

pub struct UndergroundPlugin;

impl Plugin for UndergroundPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, bury);
    }
}

/// The box it lies in.
#[derive(Component)]
struct Buried(Vec2, Vec2);

type Rng = fastrand::Rng;

fn bury(
    mut commands: Commands,
    sim: Res<Sim>,
    mut dug: Local<Option<(u64, u32)>>,
    old: Query<(Entity, &Buried)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut props: ResMut<Assets<PropMaterial>>,
) {
    let map = &sim.0.map;
    let before = dug.replace((map.seed, map.revision));
    if before == *dug {
        return;
    }
    if before.is_some_and(|(seed, revision)| seed == map.seed && revision < map.revision) {
        for (e, b) in &old {
            if lowest(map, b.0.x, b.1.x) < b.1.y + 5.0 {
                commands.entity(e).despawn();
            }
        }
        return;
    }
    for (e, _) in &old {
        commands.entity(e).despawn();
    }
    let material = props.add(PropMaterial { base: ColorMaterial { alpha_mode: AlphaMode2d::Blend, ..default() }, extension: WritesDepth {} });
    for (i, (lo, hi, shape)) in fill(map).into_iter().enumerate() {
        commands.spawn((Buried(lo, hi), Mesh2d(meshes.add(shape.mesh())), MeshMaterial2d(material.clone()), Transform::from_xyz(0.0, 0.0, z::TERRAIN + 0.3 + i as f32 * 1e-3)));
    }
}

fn lowest(map: &Map, a: f32, b: f32) -> f32 {
    let n = ((b - a) / 10.0).ceil().max(1.0) as usize;
    (0..=n).map(|i| map.ground_height(a + (b - a) * i as f32 / n as f32)).fold(f32::MAX, f32::min)
}

/// Deeper is darker, as in the shader of the ground.
fn dim(map: &Map, p: Vec2) -> f32 {
    let t = ((map.ground_height(p.x) - p.y - 40.0) / 340.0).clamp(0.0, 1.0);
    1.0 - 0.6 * t * t * (3.0 - 2.0 * t)
}

struct Dig<'a> {
    map: &'a Map,
    rng: Rng,
    solids: Vec<(Vec2, Vec2)>,
    out: Vec<(Vec2, Vec2, Shape)>,
}

impl Dig<'_> {
    fn free(&self, lo: Vec2, hi: Vec2) -> bool {
        let apart = |&(a, b): &(Vec2, Vec2), gap: f32| lo.x > b.x + gap || hi.x < a.x - gap || lo.y > b.y + gap || hi.y < a.y - gap;
        lo.x > 60.0
            && hi.x < self.map.width - 60.0
            && lowest(self.map, lo.x - 8.0, hi.x + 8.0) > hi.y + COVER
            && self.solids.iter().all(|s| apart(s, 9.0))
            && self.out.iter().all(|o| apart(&(o.0, o.1), 12.0))
    }

    /// A free box of this size, `deep` under the ground, near x. Returns its lower left corner.
    fn near(&mut self, x: f32, spread: f32, size: Vec2, deep: (f32, f32)) -> Option<Vec2> {
        (0..14).find_map(|_| {
            let x = x + (self.rng.f32() - 0.5) * spread - size.x * 0.5;
            let top = lowest(self.map, x, x + size.x) - deep.0 - (deep.1 - deep.0) * self.rng.f32();
            let lo = Vec2::new(x, top - size.y);
            self.free(lo, lo + size).then_some(lo)
        })
    }

    fn add(&mut self, lo: Vec2, size: Vec2, draw: impl FnOnce(&mut Pen)) {
        let mut pen = Pen { shape: Shape::default(), rng: self.rng.fork(), map: self.map, lamp: None };
        draw(&mut pen);
        self.out.push((lo, lo + size, pen.shape));
    }
}

struct Pen<'a> {
    shape: Shape,
    rng: Rng,
    map: &'a Map,
    /// Rooms are lit by their own lamp, the rest by what comes down from above.
    lamp: Option<Vec2>,
}

impl Pen<'_> {
    fn light(&self, p: Vec2) -> f32 {
        match self.lamp {
            Some(l) => 0.32 + 1.5 * (-(p - l).length_squared() / 5200.0).exp(),
            None => dim(self.map, p),
        }
    }

    fn fill(&mut self, pts: &[Vec2], c: LinearRgba) {
        let light = self.light(pts.iter().sum::<Vec2>() / pts.len() as f32);
        let spread = self.lamp.map(|l| move |p: Vec2| 0.32 + 1.5 * (-(p - l).length_squared() / 5200.0).exp());
        self.shape.fill(pts, |p| tone(c, spread.map_or(light, |f| f(p))));
    }

    /// Lit from above, with a dark outline.
    fn solid(&mut self, pts: &[Vec2], c: LinearRgba) {
        let light = self.light(pts.iter().sum::<Vec2>() / pts.len() as f32);
        let (lo, hi) = pts.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)));
        self.shape.inked(pts, |p| tone(c, light * (0.62 + 0.62 * (p.y - lo) / (hi - lo).max(0.1))));
    }

    fn rect(&mut self, lo: Vec2, hi: Vec2, c: LinearRgba) {
        self.fill(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)], c);
    }

    /// A tapered line through the points.
    fn line(&mut self, pts: &[Vec2], w0: f32, w1: f32, c: LinearRgba) {
        let n = (pts.len() - 1) as f32;
        for (i, w) in pts.windows(2).enumerate() {
            let width = |k: usize| (w0 + (w1 - w0) * k as f32 / n) * 0.5;
            let d = (w[1] - w[0]).normalize_or(Vec2::X);
            let (s, over) = (d.perp(), d * width(i) * 0.6);
            self.fill(&[w[0] - s * width(i) - over, w[1] - s * width(i + 1) + over, w[1] + s * width(i + 1) + over, w[0] + s * width(i) - over], c);
        }
    }

    /// Loose darker earth round something, so it sits in the ground.
    fn hollow(&mut self, c: Vec2, r: Vec2) {
        let phase = self.rng.f32() * TAU;
        let ring: Vec<Vec2> = (0..18).map(|i| Vec2::from_angle(i as f32 / 18.0 * TAU)).map(|a| c + a * r * (1.0 + 0.08 * (a.to_angle() * 3.0 + phase).sin())).collect();
        self.shape.fill(&ring, |p| LinearRgba::new(0.012, 0.008, 0.006, if p.distance(c) < 1.0 { 0.85 } else { 0.0 }));
    }

    fn glow(&mut self, c: Vec2, r: f32, color: LinearRgba) {
        self.shape.fill(&arc(c, r, 0.0, TAU, 24)[1..], |p| color.with_alpha(if p.distance(c) < 1.0 { color.alpha } else { 0.0 }));
    }

    fn blob(&mut self, c: Vec2, r: Vec2, corners: usize, rough: f32) -> Vec<Vec2> {
        let turn = self.rng.f32() * TAU;
        (0..corners).map(|i| c + Vec2::from_angle(turn + (i as f32 + 0.5 * self.rng.f32()) / corners as f32 * TAU) * r * (1.0 - rough * self.rng.f32())).collect()
    }

    fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.rng.f32()
    }
}

/// Everything in the ground of this map: its box and its mesh.
fn fill(map: &Map) -> Vec<(Vec2, Vec2, Shape)> {
    let place = Place::of(map.seed);
    let town = matches!(place, Place::OldTown | Place::HighRise | Place::Village);
    let mut solids: Vec<(Vec2, Vec2)> = map.platforms.iter().map(|p| p.bounds()).collect();
    solids.extend(map.bases.iter().chain(&map.tunnels).chain(&map.bridges).copied());
    let mut dig = Dig { map, rng: Rng::with_seed(map.seed ^ 0xD16), solids, out: Vec::new() };

    for i in 0..map.buildings.len() {
        let (lo, hi) = map.buildings[i].backdrop;
        let size = Vec2::new((hi.x - lo.x - 24.0).clamp(90.0, 210.0), 62.0);
        if dig.rng.f32() > 0.72 {
            continue;
        }
        let x = (lo.x + hi.x - size.x) * 0.5;
        if let Some(at) = (0..16).map(|k| Vec2::new(x, lo.y - 34.0 - 6.0 * k as f32 - size.y)).find(|at| dig.free(*at, *at + size)) {
            dig.add(at, size, |p| cellar(p, at, size));
        }
    }
    // One of each big find, and not at the same place on every map.
    let x = map.width * (0.28 + 0.44 * dig.rng.f32());
    let size = Vec2::new(330.0, 62.0);
    if let Some(at) = dig.near(x, map.width * 0.5, size, (70.0, 130.0)) {
        dig.add(at, size, |p| mine(p, at, size));
    }
    let size = Vec2::new(186.0, 74.0);
    let x = map.width * dig.rng.f32();
    if let Some(at) = dig.near(x, map.width, size, (105.0, 160.0)) {
        dig.add(at, size, |p| beast(p, at, size));
    }
    // Long lines first, the small things fill what is left.
    let every = |dig: &mut Dig, gap: f32| {
        let mut xs = Vec::new();
        let mut x = gap * dig.rng.f32();
        while x < map.width {
            xs.push(x);
            x += gap * (0.6 + 0.8 * dig.rng.f32());
        }
        xs
    };
    for x in every(&mut dig, if town { 900.0 } else { 2200.0 }) {
        let size = Vec2::new(240.0 + 360.0 * dig.rng.f32(), 18.0);
        if let Some(at) = dig.near(x, 400.0, size, (34.0, 110.0)) {
            dig.add(at, size, |p| pipe(p, at, size));
        }
    }
    for x in every(&mut dig, 1300.0) {
        cable(&mut dig, x);
    }
    if town {
        for x in every(&mut dig, 1500.0) {
            let size = Vec2::splat(74.0);
            if let Some(at) = dig.near(x, 900.0, size, (36.0, 80.0)) {
                dig.add(at, size, |p| drain(p, at + size * 0.5));
            }
        }
    }
    for (i, t) in map.structure.trees.iter().enumerate() {
        let mut pen = Pen { shape: Shape::default(), rng: Rng::with_seed(map.seed ^ 0x2007 ^ i as u64), map, lamp: None };
        roots(&mut pen, t.foot, t.height, if t.kind == TreeKind::Pine { 0.6 } else { 1.0 });
        let reach = Vec2::new(t.height * 0.4, t.height * 0.36);
        // They may cross other things, so they only keep new ones away.
        dig.out.push((t.foot - reach, t.foot + Vec2::new(reach.x, -40.0), pen.shape));
    }
    for x in every(&mut dig, 210.0) {
        type Draw = fn(&mut Pen, Vec2, Vec2);
        let finds: [(f32, Vec2, (f32, f32), Draw); 8] = [
            (1.6, Vec2::new(92.0, 50.0), (30.0, 210.0), boulders),
            (if town { 0.5 } else { 1.0 }, Vec2::new(60.0, 24.0), (28.0, 90.0), skeleton),
            (0.8, Vec2::new(46.0, 40.0), (28.0, 100.0), dud),
            (0.1, Vec2::new(44.0, 30.0), (40.0, 110.0), chest),
            (0.6, Vec2::new(40.0, 40.0), (120.0, 230.0), ammonite),
            (if town { 0.2 } else { 0.7 }, Vec2::new(92.0, 40.0), (34.0, 70.0), den),
            (0.7, Vec2::new(60.0, 28.0), (28.0, 90.0), scraps),
            (if town { 0.8 } else { 0.3 }, Vec2::new(110.0, 44.0), (30.0, 80.0), old_wall),
        ];
        let mut pick = dig.rng.f32() * finds.iter().map(|f| f.0).sum::<f32>();
        let find = finds.iter().find(|f| {
            pick -= f.0;
            pick <= 0.0
        });
        if let Some(&(_, size, deep, draw)) = find
            && let Some(at) = dig.near(x, 200.0, size, deep)
        {
            dig.add(at, size, |p| draw(p, at, size));
        }
    }
    dig.out
}

fn roots(p: &mut Pen, foot: Vec2, height: f32, spread: f32) {
    let c = rgb(0.34, 0.25, 0.17);
    let mut todo: Vec<(Vec2, f32, f32, f32, u32)> = (0..6)
        .map(|i| {
            let u = i as f32 / 5.0 * 2.0 - 1.0;
            (foot + Vec2::new(u * 7.0, 1.0), -FRAC_PI_2 + u * 1.25 * spread + p.between(-0.15, 0.15), height * p.between(0.2, 0.34), 5.2 - 1.6 * u.abs(), 2)
        })
        .collect();
    while let Some((from, angle, long, w, more)) = todo.pop() {
        let mut pts = vec![from];
        let mut a = angle;
        for _ in 0..7 {
            a += p.between(-0.34, 0.34) + (-FRAC_PI_2 - a) * 0.05;
            let last = pts[pts.len() - 1];
            let next = last + Vec2::from_angle(a) * long / 7.0;
            pts.push(Vec2::new(next.x, next.y.min(p.map.ground_height(next.x) - 5.0).min(last.y + 2.0)));
        }
        p.line(&pts, w * 1.35, 0.7, tone(c, 0.35));
        let k = p.between(0.8, 1.05);
        p.line(&pts, w, 0.4, tone(c, k));
        if more > 0 {
            for _ in 0..2 {
                let k = 2 + p.rng.usize(..4);
                let turn = p.between(0.45, 0.95) * if p.rng.bool() { 1.0 } else { -1.0 };
                todo.push((pts[k], a + turn, long * 0.55, w * (1.0 - k as f32 / 7.0) * 0.8, more - 1));
            }
        }
    }
}

fn boulders(p: &mut Pen, at: Vec2, size: Vec2) {
    for _ in 0..3 + p.rng.usize(..3) {
        let r = p.between(7.0, 17.0);
        let c = at + Vec2::new(p.between(r, size.x - r), p.between(r, size.y - r));
        let color = tone(rgb(0.33, 0.3, 0.26), p.between(0.75, 1.1));
        p.hollow(c, Vec2::splat(r * 1.5));
        let pts = p.blob(c, Vec2::new(r, r * 0.8), 8, 0.22);
        p.solid(&pts, color);
        // The faces that look up are lighter.
        let face: Vec<Vec2> = pts.iter().map(|q| c + (*q - c) * 0.6 + Vec2::new(r * 0.08, r * 0.22)).collect();
        p.fill(&face, tone(color, 1.3));
    }
}

fn bone(p: &mut Pen, a: Vec2, b: Vec2, w: f32, c: LinearRgba) {
    p.line(&[a, b], w, w * 0.85, c);
    for e in [a, b] {
        p.fill(&arc(e, w * 0.85, 0.0, TAU, 8)[1..], tone(c, 1.08));
    }
}

fn skeleton(p: &mut Pen, at: Vec2, _: Vec2) {
    let side = if p.rng.bool() { 1.0 } else { -1.0 };
    let mid = at + Vec2::new(30.0, 10.0);
    let c = rgb(BONE.0, BONE.1, BONE.2);
    p.hollow(mid, Vec2::new(40.0, 19.0));
    let q = |x: f32, y: f32| mid + Vec2::new(x * side, y);
    for i in 0..9 {
        let x = -12.0 + i as f32 * 2.3;
        p.fill(&arc(q(x, (x * 0.12).sin() * 1.2), 1.15, 0.0, TAU, 7)[1..], c);
    }
    for i in 0..5 {
        let x = -10.5 + i as f32 * 2.5;
        let rib = [q(x, 0.5), q(x + 1.6, 4.0), q(x + 0.8, 7.2 - 0.5 * i as f32), q(x - 1.4, 8.2 - 0.5 * i as f32)];
        p.line(&rib, 1.1, 0.7, tone(c, 0.92));
    }
    p.fill(&[q(7.0, -2.2), q(11.5, -1.4), q(11.0, 3.2), q(7.6, 2.4)], tone(c, 0.9));
    for (a, b, d) in [(q(10.0, 1.0), q(19.0, 6.0), q(28.0, -1.0)), (q(10.0, -1.0), q(20.5, -1.5), q(30.0, -4.0)), (q(-12.0, 4.0), q(-5.0, -4.5), q(4.0, -5.5)), (q(-12.5, 0.0), q(-20.0, -5.0), q(-12.0, -7.0))] {
        bone(p, a, b, 1.5, tone(c, 0.95));
        bone(p, b, d, 1.3, tone(c, 0.86));
    }
    // The skull lies on its side, in the helmet he wore.
    let head = q(-19.0, 2.4);
    p.solid(&arc(head + Vec2::Y * 1.2, 7.2, 0.0, PI, 10), rgb(0.33, 0.34, 0.25));
    p.fill(&arc(head, 5.0, 0.0, TAU, 12)[1..], c);
    p.fill(&[head + Vec2::new(-3.0, -3.0), head + Vec2::new(3.2, -3.4), head + Vec2::new(2.6, -6.4), head + Vec2::new(-1.8, -6.2)], tone(c, 0.9));
    for x in [-1.9, 1.9] {
        p.fill(&arc(head + Vec2::new(x, -0.6), 1.35, 0.0, TAU, 7)[1..], rgb(0.07, 0.05, 0.04));
    }
    p.fill(&[head + Vec2::new(-0.6, -2.8), head + Vec2::new(0.6, -2.8), head + Vec2::new(0.0, -1.6)], rgb(0.07, 0.05, 0.04));
    let (a, b) = (q(-4.0, 12.5), q(24.0, 9.0));
    p.line(&[a, b], 1.6, 1.2, rgb(0.27, 0.2, 0.17));
    p.line(&[a, a + (a - b).normalize() * 9.0 - Vec2::Y * 2.0], 2.4, 3.6, rgb(0.33, 0.22, 0.14));
}

/// A shell that never went off.
fn dud(p: &mut Pen, at: Vec2, size: Vec2) {
    let mid = at + size * 0.5;
    p.hollow(mid, size * 0.62);
    let dir = Vec2::from_angle(-FRAC_PI_2 + p.between(-0.8, 0.8));
    let side = dir.perp();
    let q = |x: f32, y: f32| mid + dir * x + side * y;
    let c = rgb(0.36, 0.37, 0.27);
    for s in [-1.0, 1.0] {
        p.solid(&[q(-10.0, s * 2.0), q(-18.0, s * 7.5), q(-22.0, s * 7.5), q(-19.0, s * 1.0)], tone(c, 0.75));
    }
    p.solid(&[q(-10.0, -5.0), q(6.0, -6.4), q(13.0, -4.4), q(17.5, 0.0), q(13.0, 4.4), q(6.0, 6.4), q(-10.0, 5.0), q(-21.0, 1.6), q(-21.0, -1.6)], c);
    p.fill(&[q(3.0, -6.3), q(5.0, -6.4), q(5.0, 6.4), q(3.0, 6.3)], rgb(0.62, 0.5, 0.16));
    p.fill(&[q(13.0, -4.3), q(17.5, 0.0), q(13.0, 4.3)], rgb(0.45, 0.33, 0.2));
    p.fill(&[q(-8.0, 1.5), q(5.0, 2.0), q(5.0, 4.0), q(-8.0, 3.2)], tone(c, 1.5));
    for _ in 0..4 {
        let r = p.between(1.0, 2.4);
        let spot = q(p.between(-9.0, 9.0), p.between(-4.0, 4.0));
        let pts = p.blob(spot, Vec2::splat(r), 6, 0.3);
        p.fill(&pts, rgb(0.33, 0.17, 0.1));
    }
}

fn chest(p: &mut Pen, at: Vec2, size: Vec2) {
    let mid = at + size * 0.5;
    p.hollow(mid, size * 0.72);
    let lo = mid - Vec2::new(16.0, 10.0);
    let wood = rgb(0.36, 0.24, 0.14);
    p.solid(&rrect(lo.x, lo.y, lo.x + 32.0, lo.y + 13.0, 0.6), wood);
    // Coins under a lid that gave way.
    for _ in 0..16 {
        let c = lo + Vec2::new(p.between(4.0, 28.0), 12.5 + p.between(0.0, 3.4));
        let bright = p.between(0.7, 1.25);
        p.fill(&arc(c, 1.5, 0.0, TAU, 7)[1..], tone(rgb(0.78, 0.58, 0.2), bright));
    }
    let lid = arc(lo + Vec2::new(16.0, 13.0), 16.0, 0.0, PI, 10).into_iter().map(|q| Vec2::new(q.x, lo.y + 17.0 + (q.y - lo.y - 13.0) * 0.42 + (q.x - lo.x) * 0.1)).collect::<Vec<_>>();
    p.solid(&lid, tone(wood, 1.1));
    for x in [3.0, 15.0, 27.0] {
        p.rect(lo + Vec2::new(x, 0.0), lo + Vec2::new(x + 2.2, 13.0), rgb(0.3, 0.29, 0.28));
    }
    p.rect(lo + Vec2::new(14.0, 7.0), lo + Vec2::new(18.2, 12.0), rgb(0.55, 0.45, 0.22));
}

fn ammonite(p: &mut Pen, at: Vec2, size: Vec2) {
    let mid = at + size * 0.5;
    let c = rgb(0.5, 0.46, 0.4);
    let r = |a: f32| 1.4 * (a * 0.155).exp();
    p.fill(&arc(mid, 17.0, 0.0, TAU, 22)[1..], tone(c, 0.3));
    let turns = 15.0;
    for i in 0..58 {
        let (a, b) = (i as f32 / 58.0 * turns, (i + 1) as f32 / 58.0 * turns);
        let inner = |a: f32| r(a - TAU).min(r(a) * 0.62);
        let q = |a: f32, r: f32| mid + Vec2::from_angle(a) * r;
        // Ribs across the shell.
        let k = if i % 2 == 0 { 1.06 } else { 0.74 };
        p.fill(&[q(a, inner(a)), q(b, inner(b)), q(b, r(b)), q(a, r(a))], tone(c, k * (0.85 + 0.3 * a.sin())));
    }
}

/// A fox asleep in its den, with the way out.
fn den(p: &mut Pen, at: Vec2, size: Vec2) {
    let side = if p.rng.bool() { 1.0 } else { -1.0 };
    let mid = at + size * 0.5;
    let up = Vec2::new(mid.x + side * p.between(80.0, 120.0), 0.0);
    let up = Vec2::new(up.x, p.map.ground_height(up.x) - 1.0);
    let dark = rgb(0.13, 0.1, 0.08);
    let way: Vec<Vec2> = (0..=12)
        .map(|i| {
            let t = i as f32 / 12.0;
            let from = mid + Vec2::new(side * 24.0, -4.0);
            from.lerp(up, t) + Vec2::Y * (up.y - from.y) * 0.28 * -(t * PI).sin() + Vec2::X * 5.0 * (t * 9.0).sin()
        })
        .collect();
    p.line(&way, 17.0, 14.0, tone(dark, 1.9));
    p.line(&way, 13.0, 10.0, dark);
    let room: Vec<Vec2> = arc(mid, 1.0, 0.0, TAU, 20)[1..].iter().map(|q| mid + (*q - mid) * Vec2::new(39.0, 18.0)).collect();
    let grown: Vec<Vec2> = room.iter().map(|q| mid + (*q - mid) * 1.09).collect();
    p.fill(&grown, tone(dark, 1.9));
    p.fill(&room, dark);
    let floor = mid.y - 13.0;
    for _ in 0..26 {
        let a = Vec2::new(mid.x + p.between(-26.0, 26.0), floor + p.between(-1.0, 3.0));
        let d = Vec2::from_angle(p.between(-0.4, 0.4)) * p.between(4.0, 9.0);
        let k = p.between(0.7, 1.2);
        p.line(&[a - d, a + d], 0.8, 0.5, tone(rgb(0.56, 0.45, 0.24), k));
    }
    let fur = rgb(0.68, 0.34, 0.13);
    let c = Vec2::new(mid.x, floor + 7.0);
    let q = |x: f32, y: f32| c + Vec2::new(x * side, y);
    let body: Vec<Vec2> = (0..18).map(|i| Vec2::from_angle(i as f32 / 18.0 * TAU)).map(|a| q(a.x * 14.0, a.y * if a.y > 0.0 { 8.0 } else { 6.0 })).collect();
    p.solid(&body, fur);
    // The tail lies round to the nose, white at the tip.
    p.line(&[q(-13.0, 0.0), q(-9.0, -5.0), q(0.0, -6.4), q(6.0, -5.6)], 5.0, 5.8, tone(fur, 1.12));
    p.fill(&[q(5.0, -8.2), q(12.0, -5.0), q(5.0, -2.8)], rgb(0.8, 0.76, 0.68));
    let head = q(9.5, 0.6);
    let h = |x: f32, y: f32| head + Vec2::new(x * side, y);
    for x in [-2.2, 2.4] {
        p.fill(&[h(x - 1.8, 2.6), h(x + 1.8, 2.8), h(x - 0.4, 7.4)], tone(fur, 0.75));
    }
    p.solid(&[h(-4.6, 2.6), h(-3.6, -2.4), h(1.6, -3.4), h(8.4, -2.4), h(5.0, 1.6), h(1.4, 4.2)], tone(fur, 1.15));
    p.fill(&[h(-1.0, -2.9), h(1.6, -3.4), h(8.2, -2.5), h(3.6, -0.6)], rgb(0.8, 0.76, 0.68));
    p.fill(&arc(h(8.0, -1.9), 0.9, 0.0, TAU, 6)[1..], rgb(0.08, 0.06, 0.06));
    p.line(&[h(1.2, 0.8), h(3.4, 0.2)], 0.7, 0.7, rgb(0.12, 0.07, 0.05));
}

/// Bottles, a boot, a mess tin and a wheel.
fn scraps(p: &mut Pen, at: Vec2, size: Vec2) {
    p.hollow(at + size * 0.5, size * 0.6);
    for i in 0..4 {
        let c = at + Vec2::new(7.0 + 15.0 * i as f32, p.between(8.0, 18.0));
        let turn = Vec2::from_angle(p.between(-0.9, 0.9));
        let q = |x: f32, y: f32| c + turn.rotate(Vec2::new(x, y));
        match p.rng.u32(..4) {
            0 => {
                let glass = [rgb(0.2, 0.36, 0.2), rgb(0.36, 0.22, 0.1), rgb(0.36, 0.46, 0.46)][p.rng.usize(..3)];
                p.solid(&[q(-3.0, -7.0), q(3.0, -7.0), q(3.0, 2.0), q(1.2, 4.6), q(1.2, 8.0), q(-1.2, 8.0), q(-1.2, 4.6), q(-3.0, 2.0)], glass);
                p.fill(&[q(-2.0, -5.0), q(-1.0, -5.0), q(-1.0, 1.6), q(-2.0, 1.6)], tone(glass, 2.2));
            }
            1 => p.solid(&[q(-3.0, 8.0), q(3.0, 8.0), q(3.0, -1.0), q(9.0, -3.0), q(9.6, -6.0), q(-3.4, -6.0)], rgb(0.28, 0.2, 0.15)),
            2 => {
                p.solid(&rrect(c.x - 6.0, c.y - 4.0, c.x + 6.0, c.y + 4.0, 2.0), rgb(0.42, 0.42, 0.4));
                p.line(&[q(-5.0, 4.0), q(0.0, 9.0), q(5.0, 4.0)], 0.8, 0.8, rgb(0.4, 0.3, 0.24));
            }
            _ => {
                p.solid(&arc(c, 9.0, 0.0, TAU, 16)[1..], rgb(0.35, 0.24, 0.16));
                p.fill(&arc(c, 6.6, 0.0, TAU, 16)[1..], rgb(0.14, 0.1, 0.08));
                for k in 0..4 {
                    let d = Vec2::from_angle(k as f32 * PI / 4.0) * 7.4;
                    p.line(&[c - d, c + d], 1.3, 1.3, rgb(0.37, 0.26, 0.17));
                }
                p.fill(&arc(c, 2.2, 0.0, TAU, 8)[1..], rgb(0.3, 0.29, 0.28));
            }
        }
    }
}

/// The foot of a house that stood here before.
fn old_wall(p: &mut Pen, at: Vec2, size: Vec2) {
    let brick = rgb(0.36, 0.22, 0.17);
    p.hollow(at + size * 0.5, size * 0.6);
    let rows = (size.y / 7.0) as usize;
    for r in 0..rows {
        let mut x = at.x + if r % 2 == 0 { 0.0 } else { 7.0 };
        let y = at.y + r as f32 * 7.0;
        while x < at.x + size.x - 13.0 {
            // It is worn down to the sides and along the top.
            let u = ((x - at.x) / size.x * 2.0 - 0.95).abs();
            if p.rng.f32() > (r as f32 / rows as f32) * 0.75 + u * u * 0.8 - 0.1 {
                let k = p.between(0.7, 1.12);
                p.solid(&rrect(x + 0.5, y + 0.4, x + 13.0, y + 6.4, 0.7), tone(brick, k));
            }
            x += 14.0;
        }
    }
}

/// Iron or clay pipe with sleeves, somewhere cracked and leaking.
fn pipe(p: &mut Pen, at: Vec2, size: Vec2) {
    let (y, r) = (at.y + size.y * 0.5, 6.4);
    let c = [rgb(0.3, 0.21, 0.16), rgb(0.27, 0.28, 0.27), rgb(0.36, 0.24, 0.18)][p.rng.usize(..3)];
    let crack = p.between(0.25, 0.8) * size.x;
    let run = |p: &mut Pen, a: f32, b: f32| {
        let n = ((b - a) / 60.0).ceil() as usize;
        for i in 0..n {
            let (x0, x1) = (a + (b - a) * i as f32 / n as f32, a + (b - a) * (i + 1) as f32 / n as f32);
            for (lo, hi, k) in [(-1.0, -0.45, 0.45), (-0.45, 0.2, 0.85), (0.2, 0.62, 1.35), (0.62, 1.0, 0.75)] {
                p.rect(Vec2::new(x0, y + lo * r), Vec2::new(x1, y + hi * r), tone(c, k));
            }
            for _ in 0..2 {
                let spot = Vec2::new(p.between(x0 + 5.0, x1 - 5.0), y + p.between(-4.0, 3.0));
                let r = Vec2::new(p.between(2.0, 6.0), 1.8);
                let pts = p.blob(spot, r, 7, 0.4);
                p.fill(&pts, tone(rgb(0.36, 0.18, 0.1), 0.9));
            }
        }
        for i in 0..=n {
            let x = a + (b - a) * i as f32 / n as f32;
            p.solid(&rrect(x - 3.4, y - r - 1.8, x + 3.4, y + r + 1.8, 0.8), tone(c, 0.92));
            p.rect(Vec2::new(x - 3.0, y + 2.0), Vec2::new(x + 3.0, y + 4.4), tone(c, 1.6));
        }
    };
    p.hollow(at + size * 0.5, Vec2::new(size.x * 0.55, r * 2.6));
    // The wet earth under the leak, and what still runs out.
    let leak = Vec2::new(at.x + crack + 7.0, y);
    p.hollow(leak - Vec2::Y * 24.0, Vec2::new(26.0, 34.0));
    run(p, at.x, at.x + crack);
    run(p, at.x + crack + 15.0, at.x + size.x);
    let water = LinearRgba::new(0.12, 0.17, 0.2, 0.75);
    p.fill(&[leak + Vec2::new(-5.0, -2.0), leak + Vec2::new(-1.0, -1.0), leak + Vec2::new(2.0, -24.0), leak + Vec2::new(-1.0, -30.0), leak + Vec2::new(-3.0, -20.0)], water);
    let pool = p.blob(leak - Vec2::new(0.0, 32.0), Vec2::new(15.0, 4.0), 12, 0.15);
    p.fill(&pool, water);
    // A stop valve with its wheel.
    if p.rng.f32() < 0.6 {
        let x = at.x + crack * 0.45;
        p.solid(&rrect(x - 6.0, y - 8.0, x + 6.0, y + 8.0, 2.0), rgb(0.34, 0.33, 0.32));
        p.line(&[Vec2::new(x, y + 7.0), Vec2::new(x, y + 17.0)], 2.2, 2.2, rgb(0.3, 0.29, 0.28));
        p.solid(&rrect(x - 8.0, y + 15.6, x + 8.0, y + 19.0, 1.4), rgb(0.4, 0.14, 0.11));
    }
}

/// Field telephone lines in the ground, until something is in the way.
fn cable(dig: &mut Dig, x: f32) {
    const STEP: f32 = 78.0;
    let deep = 34.0 + 12.0 * dig.rng.f32();
    let most = 6 + dig.rng.usize(..9);
    let mut pts: Vec<Vec2> = Vec::new();
    for i in 0..most {
        let at = Vec2::new(x + STEP * i as f32, 0.0);
        let at = Vec2::new(at.x, lowest(dig.map, at.x - 20.0, at.x + 20.0) - deep);
        let from = pts.last().copied().unwrap_or(at);
        if !dig.free(from.min(at) - Vec2::new(0.0, 8.0), from.max(at) + Vec2::Y * 3.0) {
            break;
        }
        pts.push(at);
    }
    if pts.len() < 4 {
        return;
    }
    let (lo, hi) = pts.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), q| (lo.min(*q), hi.max(*q)));
    dig.add(lo - Vec2::Y * 8.0, hi - lo + Vec2::Y * 11.0, |p| {
        for (k, c) in [rgb(0.36, 0.13, 0.1), rgb(0.33, 0.29, 0.17), rgb(0.1, 0.1, 0.1)].into_iter().enumerate() {
            let sag = 2.0 + 1.6 * k as f32;
            for w in pts.windows(2) {
                let run: Vec<Vec2> = (0..=6).map(|i| i as f32 / 6.0).map(|t| w[0].lerp(w[1], t) - Vec2::Y * (sag * 4.0 * t * (1.0 - t) - 1.6 * k as f32)).collect();
                let w = if k == 2 { 2.4 } else { 1.1 };
                p.line(&run, w, w, c);
                let shine: Vec<Vec2> = run.iter().map(|q| *q + Vec2::Y * 0.4).collect();
                p.line(&shine, 0.5, 0.5, tone(c, 1.8));
            }
        }
        for q in &pts[1..pts.len() - 1] {
            p.solid(&rrect(q.x - 2.2, q.y - 1.6, q.x + 2.2, q.y + 5.0, 0.8), rgb(0.31, 0.29, 0.26));
        }
        let first = pts[0];
        p.solid(&rrect(first.x - 9.0, first.y - 9.0, first.x + 9.0, first.y + 9.0, 1.2), rgb(0.25, 0.27, 0.23));
        p.rect(first + Vec2::new(-5.0, -3.0), first + Vec2::new(5.0, 5.0), rgb(0.2, 0.22, 0.19));
        // The far end is torn.
        let last = pts[pts.len() - 1];
        for k in 0..5 {
            let d = Vec2::from_angle(-0.7 + 0.35 * k as f32) * p.between(6.0, 13.0);
            p.line(&[last + Vec2::Y * (k % 3) as f32, last + d], 0.9, 0.5, rgb(0.62, 0.38, 0.2));
        }
    });
}

/// A brick drain under the town.
fn drain(p: &mut Pen, c: Vec2) {
    let brick = rgb(0.36, 0.24, 0.19);
    p.hollow(c, Vec2::splat(46.0));
    for ring in 0..2 {
        let (r0, r1) = (27.0 + 4.6 * ring as f32, 31.2 + 4.6 * ring as f32);
        let n = 22 + 4 * ring;
        for i in 0..n {
            let (a, b) = ((i as f32 + 0.06) / n as f32 * TAU, (i as f32 + 0.94) / n as f32 * TAU);
            let q = |a: f32, r: f32| c + Vec2::from_angle(a) * r;
            let k = p.between(0.7, 1.1) * (0.85 + 0.3 * a.sin());
            p.fill(&[q(a, r0), q(b, r0), q(b, r1), q(a, r1)], tone(brick, k));
        }
    }
    p.fill(&arc(c, 27.0, 0.0, TAU, 28)[1..], rgb(0.1, 0.09, 0.09));
    // Smaller rings lead away into the dark.
    for (r, k) in [(21.0, 0.72), (15.0, 0.52), (9.0, 0.3)] {
        p.fill(&arc(c + Vec2::Y * (27.0 - r) * 0.3, r, 0.0, TAU, 24)[1..], tone(rgb(0.16, 0.12, 0.11), k));
    }
    let level = -11.0f32;
    let a = (level / 27.0).asin();
    p.fill(&arc(c, 26.8, PI - a, TAU + a, 16), rgb(0.17, 0.21, 0.19));
    for k in 0..4 {
        let y = level - 1.0 - 3.0 * k as f32;
        let half = (26.0f32 * 26.0 - y * y).sqrt() * p.between(0.3, 0.8);
        let x = p.between(-6.0, 6.0);
        p.line(&[c + Vec2::new(x - half * 0.7, y), c + Vec2::new(x + half * 0.7, y)], 0.8, 0.4, rgb(0.4, 0.46, 0.42));
    }
    let rat = c + Vec2::new(p.between(-9.0, 9.0), level + 1.6);
    p.fill(&[rat + Vec2::new(-4.6, -1.6), rat + Vec2::new(4.0, -1.6), rat + Vec2::new(6.4, 0.2), rat + Vec2::new(3.0, 2.8), rat + Vec2::new(-3.0, 2.6)], rgb(0.24, 0.2, 0.18));
    p.line(&[rat + Vec2::new(-4.0, 0.0), rat + Vec2::new(-9.0, -1.0), rat + Vec2::new(-12.0, 0.8)], 0.9, 0.5, rgb(0.42, 0.3, 0.27));
}

fn lamp(p: &mut Pen, at: Vec2, cord: f32) {
    p.line(&[at + Vec2::Y * cord, at], 0.7, 0.7, rgb(0.08, 0.08, 0.08));
    p.glow(at, 58.0, LinearRgba::new(1.0, 0.52, 0.18, 0.34));
    p.fill(&[at + Vec2::new(-6.0, 0.0), at + Vec2::new(6.0, 0.0), at + Vec2::new(2.0, 4.6), at + Vec2::new(-2.0, 4.6)], rgb(0.2, 0.26, 0.22));
    p.glow(at - Vec2::Y * 1.4, 7.0, LinearRgba::new(3.4, 2.2, 1.0, 1.0));
}

fn cask(p: &mut Pen, c: Vec2, r: f32) {
    let wood = rgb(0.42, 0.28, 0.17);
    p.solid(&arc(c, r, 0.0, TAU, 18)[1..], rgb(0.27, 0.26, 0.25));
    p.fill(&arc(c, r * 0.87, 0.0, TAU, 18)[1..], wood);
    for k in -2..=2 {
        let x = k as f32 * r * 0.33;
        let half = ((r * 0.84).powi(2) - x * x).sqrt();
        p.line(&[c + Vec2::new(x, -half), c + Vec2::new(x, half)], 0.7, 0.7, tone(wood, 0.45));
    }
    p.fill(&arc(c - Vec2::Y * r * 0.45, r * 0.13, 0.0, TAU, 7)[1..], rgb(0.6, 0.5, 0.3));
}

/// A room under a house, with what people keep down there.
fn cellar(p: &mut Pen, at: Vec2, size: Vec2) {
    let hi = at + size;
    p.lamp = Some(Vec2::new(at.x + size.x * p.between(0.38, 0.66), hi.y - 17.0));
    let stone = rgb(0.33, 0.31, 0.29);
    p.rect(at - 5.0, hi + 5.0, tone(stone, 0.8));
    let mut x = at.x - 5.0;
    while x < hi.x + 4.0 {
        let w = p.between(11.0, 19.0).min(hi.x + 5.0 - x);
        for y in [at.y - 5.0, hi.y] {
            let k = p.between(0.85, 1.25);
            p.solid(&rrect(x + 0.4, y + 0.4, x + w - 0.4, y + 4.6, 0.8), tone(stone, k));
        }
        x += w;
    }
    let wall = rgb(0.31, 0.21, 0.16);
    p.rect(at, hi, tone(wall, 0.55));
    for r in 0..(size.y / 6.2) as usize {
        let mut x = at.x + if r % 2 == 0 { 0.6 } else { -5.4 };
        while x < hi.x {
            let (a, b) = (x.max(at.x), (x + 11.2).min(hi.x));
            let k = p.between(0.72, 1.05);
            if b - a > 1.0 && p.rng.f32() < 0.93 {
                p.rect(Vec2::new(a, at.y + r as f32 * 6.2 + 0.5), Vec2::new(b, at.y + r as f32 * 6.2 + 5.7), tone(wall, k));
            }
            x += 12.0;
        }
    }
    p.rect(at, Vec2::new(hi.x, at.y + 4.0), rgb(0.25, 0.21, 0.18));
    let floor = at.y + 4.0;
    // Steps up to the hatch in one corner.
    let left = p.rng.bool();
    let corner = |x: f32| if left { at.x + x } else { hi.x - x };
    for i in 0..7 {
        let (a, b) = (corner(i as f32 * 5.4), corner(i as f32 * 5.4 + 5.4));
        let top = hi.y - 5.0 - i as f32 * 7.2;
        p.rect(Vec2::new(a.min(b), floor), Vec2::new(a.max(b), top), rgb(0.27, 0.22, 0.19));
        p.rect(Vec2::new(a.min(b) - 0.6, top - 1.8), Vec2::new(a.max(b) + 0.6, top), rgb(0.5, 0.36, 0.23));
    }
    let mut x = 46.0;
    while x < size.x - 26.0 {
        let c = corner(x + 13.0);
        match p.rng.u32(..5) {
            0 => {
                for (dx, dy) in [(-10.0, 9.0), (9.6, 9.0), (0.0, 25.0)] {
                    cask(p, Vec2::new(c + dx, floor + dy), 9.0);
                }
                x += 8.0;
            }
            1 => {
                // Shelves with jars.
                for s in 0..3 {
                    let y = floor + 8.0 + 14.0 * s as f32;
                    for j in 0..5 {
                        let jar = Vec2::new(c - 12.0 + 6.0 * j as f32, y + 1.4);
                        if p.rng.f32() < 0.8 {
                            let tint = [rgb(0.6, 0.18, 0.12), rgb(0.62, 0.45, 0.15), rgb(0.3, 0.42, 0.2), rgb(0.5, 0.5, 0.46)][p.rng.usize(..4)];
                            let tall = p.between(5.0, 8.0);
                            p.solid(&rrect(jar.x - 2.2, jar.y, jar.x + 2.2, jar.y + tall, 0.9), tint);
                            p.rect(jar + Vec2::new(-1.8, tall), jar + Vec2::new(1.8, tall + 1.3), rgb(0.6, 0.57, 0.5));
                        }
                    }
                    p.rect(Vec2::new(c - 16.0, y), Vec2::new(c + 16.0, y + 1.6), rgb(0.44, 0.31, 0.2));
                }
                for dx in [-15.6, 14.2] {
                    p.rect(Vec2::new(c + dx, floor), Vec2::new(c + dx + 1.6, floor + 46.0), rgb(0.38, 0.27, 0.18));
                }
                x += 10.0;
            }
            2 => {
                // Coal, with a shovel in it.
                p.line(&[Vec2::new(c + 5.0, floor + 6.0), Vec2::new(c + 12.0, floor + 34.0)], 1.6, 1.6, rgb(0.45, 0.33, 0.21));
                for i in 0..34 {
                    let u = p.between(-1.0, 1.0);
                    let q = Vec2::new(c + u * 17.0, floor + 1.5 + p.rng.f32() * 15.0 * (1.0 - u.abs()));
                    let k = 0.7 + 0.03 * i as f32;
                    let pts = p.blob(q, Vec2::splat(3.0), 6, 0.3);
                    p.solid(&pts, tone(rgb(0.15, 0.15, 0.17), k));
                }
                x += 10.0;
            }
            3 => {
                for (dx, dy, w) in [(-9.0, 0.0, 17.0), (9.0, 0.0, 16.0), (-3.0, 15.0, 16.0)] {
                    let lo = Vec2::new(c + dx - w * 0.5, floor + dy);
                    let wood = tone(rgb(0.46, 0.34, 0.21), p.between(0.8, 1.1));
                    p.solid(&rrect(lo.x, lo.y, lo.x + w, lo.y + 14.6, 0.5), wood);
                    for k in 1..3 {
                        p.rect(lo + Vec2::new(0.6, k as f32 * 4.9), lo + Vec2::new(w - 0.6, k as f32 * 4.9 + 0.6), tone(wood, 0.4));
                    }
                }
                x += 8.0;
            }
            _ => {
                // A bed for the nights when shells fall.
                let lo = Vec2::new(c - 17.0, floor);
                p.rect(lo + Vec2::Y * 8.0, lo + Vec2::new(35.0, 10.4), rgb(0.4, 0.29, 0.19));
                for dx in [0.0, 33.0] {
                    p.rect(lo + Vec2::X * dx, lo + Vec2::new(dx + 2.0, 15.0), rgb(0.4, 0.29, 0.19));
                }
                p.solid(&rrect(lo.x + 1.0, lo.y + 10.4, lo.x + 34.0, lo.y + 14.4, 1.6), rgb(0.5, 0.47, 0.4));
                p.solid(&rrect(lo.x + 12.0, lo.y + 10.2, lo.x + 34.6, lo.y + 16.0, 1.8), rgb(0.33, 0.24, 0.25));
                p.solid(&rrect(lo.x + 2.0, lo.y + 13.6, lo.x + 11.0, lo.y + 17.6, 1.8), rgb(0.62, 0.59, 0.52));
                x += 14.0;
            }
        }
        x += 30.0;
    }
    let l = p.lamp.unwrap();
    lamp(p, l, hi.y - l.y);
}

/// An old gallery on timber props, with a cart on its rails and both ends fallen in.
fn mine(p: &mut Pen, at: Vec2, size: Vec2) {
    let hi = at + size;
    p.lamp = Some(Vec2::new(at.x + size.x * 0.45, hi.y - 20.0));
    let rock = rgb(0.24, 0.2, 0.17);
    let edge: Vec<Vec2> = [(0.0, 0.0), (1.0, 0.0), (1.0, 0.55), (0.96, 0.9), (0.8, 1.0), (0.55, 0.95), (0.3, 1.02), (0.05, 0.92), (0.0, 0.5)].map(|(x, y)| at + size * Vec2::new(x, y)).to_vec();
    let mid = at + size * 0.5;
    let grown: Vec<Vec2> = edge.iter().map(|q| *q + (*q - mid).normalize() * 5.0).collect();
    p.fill(&grown, tone(rock, 0.35));
    // In slices, so the light of the lamp falls off along it.
    const SLICES: usize = 24;
    for i in 0..SLICES {
        let x = |k: usize| at.x + size.x * k as f32 / SLICES as f32;
        let top = |k: usize| hi.y - 3.0 - 2.5 * (k as f32 * 1.3).sin();
        p.fill(&[Vec2::new(x(i), at.y), Vec2::new(x(i + 1), at.y), Vec2::new(x(i + 1), top(i + 1)), Vec2::new(x(i), top(i))], tone(rock, 0.72));
    }
    for _ in 0..46 {
        let c = Vec2::new(p.between(at.x + 6.0, hi.x - 6.0), p.between(at.y + 6.0, hi.y - 8.0));
        let r = Vec2::new(p.between(5.0, 13.0), p.between(3.0, 7.0));
        let k = p.between(0.5, 1.15);
        let pts = p.blob(c, r, 7, 0.3);
        p.fill(&pts, tone(rock, k));
    }
    // A vein that glints.
    let mut q = Vec2::new(at.x + size.x * 0.58, at.y + 12.0);
    for _ in 0..9 {
        let next = q + Vec2::new(p.between(5.0, 12.0), p.between(-3.0, 8.0));
        p.line(&[q, next], 2.4, 1.6, rgb(0.72, 0.56, 0.24));
        q = Vec2::new(next.x, next.y.min(hi.y - 12.0));
    }
    let floor = at.y + 5.0;
    p.rect(at, Vec2::new(hi.x, floor), rgb(0.2, 0.17, 0.15));
    let wood = rgb(0.42, 0.3, 0.19);
    let mut x = at.x + 16.0;
    while x < hi.x - 30.0 {
        for s in [0.0, 34.0] {
            p.solid(&[Vec2::new(x + s, floor), Vec2::new(x + s + 5.4, floor), Vec2::new(x + s + 4.8, hi.y - 7.0), Vec2::new(x + s + 0.4, hi.y - 7.0)], wood);
        }
        p.solid(&rrect(x - 5.0, hi.y - 8.0, x + 44.0, hi.y - 2.0, 0.6), tone(wood, 1.1));
        p.line(&[Vec2::new(x + 4.0, hi.y - 19.0), Vec2::new(x + 13.0, hi.y - 8.0)], 3.0, 3.0, tone(wood, 0.8));
        x += 62.0;
    }
    let mut x = at.x + 8.0;
    while x < hi.x - 8.0 {
        p.rect(Vec2::new(x, floor), Vec2::new(x + 6.0, floor + 1.6), tone(wood, 0.7));
        x += 12.0;
    }
    p.rect(Vec2::new(at.x + 8.0, floor + 1.6), Vec2::new(hi.x - 8.0, floor + 3.2), rgb(0.42, 0.36, 0.33));
    let cart = Vec2::new(at.x + size.x * p.between(0.24, 0.34), floor + 3.2);
    for dx in [-9.0, 9.0] {
        p.solid(&arc(cart + Vec2::new(dx, 4.0), 4.0, 0.0, TAU, 12)[1..], rgb(0.3, 0.28, 0.27));
    }
    for _ in 0..12 {
        let c = cart + Vec2::new(p.between(-13.0, 13.0), p.between(20.0, 26.0));
        let pts = p.blob(c, Vec2::splat(4.0), 6, 0.3);
        p.solid(&pts, rgb(0.4, 0.35, 0.28));
    }
    p.solid(&[cart + Vec2::new(-13.0, 6.0), cart + Vec2::new(13.0, 6.0), cart + Vec2::new(18.0, 22.0), cart + Vec2::new(-18.0, 22.0)], rgb(0.37, 0.27, 0.22));
    p.rect(cart + Vec2::new(-18.4, 20.0), cart + Vec2::new(18.4, 22.6), rgb(0.48, 0.36, 0.3));
    for end in [at.x, hi.x] {
        for _ in 0..26 {
            let u = p.rng.f32();
            let x = end + if end == at.x { u * 40.0 - 4.0 } else { 4.0 - u * 40.0 };
            let r = p.between(4.0, 9.0);
            let c = Vec2::new(x, at.y + 2.0 + p.rng.f32() * (size.y - 6.0) * (1.0 - u));
            let k = p.between(0.7, 1.2);
            let pts = p.blob(c, Vec2::splat(r), 7, 0.28);
            p.solid(&pts, tone(rgb(0.33, 0.28, 0.24), k));
        }
    }
    let l = p.lamp.unwrap();
    lamp(p, l, hi.y - 6.0 - l.y);
}

/// The bones of something that lived here long ago, in the rock.
fn beast(p: &mut Pen, at: Vec2, size: Vec2) {
    let side = if p.rng.bool() { 1.0 } else { -1.0 };
    let mid = at + size * 0.5;
    let c = rgb(0.52, 0.48, 0.4);
    let q = |x: f32, y: f32| mid + Vec2::new(x * side, y);
    let back = |x: f32| 14.0 * (1.0 - (x / 62.0).powi(2) * 0.8) + if x > 40.0 { (x - 40.0) * 0.55 } else { 0.0 };
    for i in 0..30 {
        let x = -86.0 + i as f32 * 5.0;
        let r = (3.4 - (x - 6.0).abs() * 0.026).max(1.0);
        p.fill(&arc(q(x, back(x)), r, 0.0, TAU, 8)[1..], tone(c, 1.05));
        p.line(&[q(x, back(x) + r * 0.6), q(x - 2.0, back(x) + r + 3.2)], 1.6, 0.8, tone(c, 0.9));
    }
    for i in 0..11 {
        let x = -26.0 + i as f32 * 5.6;
        let long = 30.0 * (1.0 - ((i as f32 - 5.0) / 7.6).powi(2));
        let top = back(x);
        p.line(&[q(x, top - 2.0), q(x + 5.0, top - long * 0.4), q(x + 4.0, top - long * 0.8), q(x - 1.0, top - long)], 2.4, 1.2, tone(c, 0.94));
    }
    for (a, b, d) in [(q(-34.0, 8.0), q(-24.0, -12.0), q(-36.0, -28.0)), (q(38.0, 10.0), q(30.0, -10.0), q(40.0, -27.0))] {
        bone(p, a, b, 4.0, c);
        bone(p, b, d, 3.0, tone(c, 0.9));
        for k in 0..3 {
            p.line(&[d, d + Vec2::new(side * (4.0 + 3.0 * k as f32), -4.0 + 1.6 * k as f32)], 1.8, 0.8, c);
        }
    }
    let head = q(72.0, back(62.0) + 4.0);
    let h = |x: f32, y: f32| head + Vec2::new(x * side, y);
    p.solid(&[h(-10.0, 5.0), h(-9.0, -3.0), h(6.0, -3.6), h(20.0, -2.0), h(20.0, 2.0), h(8.0, 6.0), h(-2.0, 9.0)], tone(c, 1.08));
    p.solid(&[h(-8.0, -5.0), h(17.0, -7.6), h(18.0, -5.0), h(-6.0, -2.6)], tone(c, 0.92));
    p.fill(&arc(h(0.0, 3.4), 2.2, 0.0, TAU, 9)[1..], rgb(0.12, 0.1, 0.09));
    for k in 0..6 {
        let x = 5.0 + k as f32 * 2.4;
        p.fill(&[h(x - 1.0, -3.0), h(x + 1.0, -3.0), h(x, -5.8)], tone(c, 1.3));
    }
}

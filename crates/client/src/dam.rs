//! The great wall over the valley: sluices, pipes, lamps, and how it cracks and breaks. Where the water is comes from
//! the sim. Client only.

use std::f32::consts::{PI, TAU};

use bevy::{camera::visibility::NoFrustumCulling, prelude::*, sprite_render::AlphaMode2d};
use kickback_sim::{
    dam::{POUR, valley_floor},
    map::Map,
    train::RAIL,
};

use crate::{
    Noise, NoiseKind, Scatter, ScatterKind, Sim,
    camera::{MainCamera, Shake},
    fx::{Additive, Batch, GlowMaterial, empty_mesh, srgb, tone},
    lighting::{LightFlash, PropMaterial, WritesDepth},
    weather::Daylight,
    z,
};

/// Height of the crest over the valley floor, and half the width of the wall.
const CREST: f32 = 575.0;
const HALF: f32 = 1880.0;
/// The bottom of the breach over the valley floor.
const LIP: f32 = 165.0;
const BAY: f32 = 270.0;
const GLOW: f32 = z::BACKDROPS + 5.7;

pub struct DamPlugin;

impl Plugin for DamPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Wall>().add_systems(Startup, setup).add_systems(Update, (watch, draw).chain());
    }
}

/// Back to front. The wall itself changes only when it breaks.
#[derive(Component, Clone, Copy, PartialEq)]
enum Layer {
    Wall,
    Water,
    /// Soft white water in front of the wall, behind the fighters.
    Foam,
    Glow,
    Spray,
}

/// A crack: points from its root, and which part of the time before the water it grows in.
struct Crack {
    points: Vec<Vec2>,
    from: f32,
    to: f32,
    width: f32,
}

#[derive(Resource, Default)]
struct Wall {
    seed: Option<u64>,
    broken: bool,
    cracks: Vec<Crack>,
    /// Seconds since the first crack, last frame.
    last: Option<f32>,
    rush: f32,
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut props: ResMut<Assets<PropMaterial>>,
    mut glows: ResMut<Assets<GlowMaterial>>,
    mut colors: ResMut<Assets<ColorMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let base = ColorMaterial { texture: Some(images.add(crate::fx::soft_dot())), alpha_mode: AlphaMode2d::Blend, ..default() };
    let prop = props.add(PropMaterial { base: ColorMaterial::default(), extension: WritesDepth {} });
    for (layer, z) in [(Layer::Wall, z::BACKDROPS - 1.2), (Layer::Water, z::BACKDROPS - 1.1)] {
        commands.spawn((layer, Mesh2d(meshes.add(empty_mesh())), MeshMaterial2d(prop.clone()), Transform::from_xyz(0.0, 0.0, z), NoFrustumCulling));
    }
    let glow = GlowMaterial { base: base.clone(), extension: Additive { after: z::LIGHTS + 0.2 - GLOW } };
    commands.spawn((Layer::Glow, Mesh2d(meshes.add(empty_mesh())), MeshMaterial2d(glows.add(glow)), Transform::from_xyz(0.0, 0.0, GLOW), NoFrustumCulling));
    let soft = colors.add(base);
    for (layer, z) in [(Layer::Foam, z::BACKDROPS - 1.05), (Layer::Spray, z::PARTICLES - 1.0)] {
        commands.spawn((layer, Mesh2d(meshes.add(empty_mesh())), MeshMaterial2d(soft.clone()), Transform::from_xyz(0.0, 0.0, z), NoFrustumCulling));
    }
}

/// A number in 0..1 that stays the same for the same input.
fn hash(a: f32, b: f32) -> f32 {
    ((a * 12.9898 + b * 78.233).sin() * 43758.547).rem_euclid(1.0)
}

/// Smooth noise in 0..1.
fn noise(a: f32, b: f32) -> f32 {
    let (i, f) = (Vec2::new(a.floor(), b.floor()), Vec2::new(a.fract().abs(), b.fract().abs()));
    let f = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let row = |dy: f32| hash(i.x, i.y + dy) + (hash(i.x + 1.0, i.y + dy) - hash(i.x, i.y + dy)) * f.x;
    row(0.0) + (row(1.0) - row(0.0)) * f.y
}

/// Half the width of the breach at this height over the valley floor, on one side.
fn breach(y: f32, side: f32) -> f32 {
    if y < LIP {
        return 0.0;
    }
    let k = (y - LIP) / (CREST - LIP);
    170.0 + 170.0 * k.powf(0.7) + 58.0 * (noise(y / 46.0, side * 7.0) - 0.5) + 26.0 * (hash((y / 21.0).floor(), side) - 0.5)
}

fn cracks() -> Vec<Crack> {
    let mut rng = fastrand::Rng::with_seed(0xDA3);
    let mut grow = |from: Vec2, angle: f32, n: usize, start: f32, end: f32, width: f32| {
        let mut points = vec![from];
        let mut at = from;
        for _ in 0..n {
            at += Vec2::from_angle(angle + (rng.f32() - 0.5) * 1.5) * (16.0 + 22.0 * rng.f32());
            points.push(at);
        }
        Crack { points, from: start, to: end, width }
    };
    let main = grow(Vec2::new(24.0, CREST - 8.0), -PI / 2.0 - 0.1, 14, 0.0, 0.55, 8.0);
    let (upper, lower) = (main.points[4], main.points[9]);
    let end = *main.points.last().unwrap();
    vec![
        main,
        grow(upper, PI - 0.35, 9, 0.2, 0.7, 5.0),
        grow(upper, -0.5, 10, 0.3, 0.8, 5.5),
        grow(lower, PI + 0.5, 10, 0.42, 0.9, 6.0),
        grow(lower, -0.15, 11, 0.5, 0.95, 5.0),
        grow(end, PI + 0.2, 8, 0.6, 1.0, 5.0),
        grow(end, 0.3, 8, 0.66, 1.0, 4.0),
    ]
}

/// Sounds, shaking and falling stone.
#[allow(clippy::too_many_arguments)]
fn watch(
    sim: Res<Sim>,
    time: Res<Time>,
    camera: Single<&Transform, With<MainCamera>>,
    layers: Query<(&Layer, &Mesh2d)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut wall: ResMut<Wall>,
    mut shake: ResMut<Shake>,
    mut sounds: MessageWriter<Noise>,
    mut scatter: MessageWriter<Scatter>,
) {
    let map = &sim.0.map;
    let burst = sim.0.dam.and_then(|d| d.burst);
    let broken = burst.is_some_and(|t| t > POUR);
    if wall.seed != Some(map.seed) || wall.broken != broken {
        let mut b = Batch::default();
        if sim.0.dam.is_some() {
            build(&mut b, map, broken);
        }
        let mesh = layers.iter().find(|(l, _)| **l == Layer::Wall).unwrap().1;
        if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
            b.write(&mut mesh);
        }
        *wall = Wall { seed: Some(map.seed), broken, cracks: cracks(), last: wall.last, rush: 0.0 };
    }
    let before = std::mem::replace(&mut wall.last, burst);
    let Some(t) = burst else { return };
    // Someone who joins late does not hear what is long past.
    let before = before.unwrap_or(if t < 1.0 { -1.0 } else { t });
    let passed = |at: f32| before < at && t >= at;
    let (mid, floor) = (map.width * 0.5, valley_floor(map));
    let ear = camera.translation.truncate();
    let far = (ear.x - mid).abs();
    let close = (1.0 - (far - 900.0) / 2600.0).clamp(0.0, 1.0);
    for at in [0.0, 9.5, POUR + 6.0] {
        if passed(at) {
            sounds.write(Noise { kind: NoiseKind::Siren, pos: Vec2::new(mid, floor + CREST), volume: 0.5 + 0.4 * close });
        }
    }
    let chips = |scatter: &mut MessageWriter<Scatter>, at: Vec2, reach: f32| {
        scatter.write(Scatter { kind: ScatterKind::Shards(Vec3::new(0.16, 0.165, 0.16)), min: at - reach, max: at + reach, push: Vec2::NEG_Y * 60.0 });
        scatter.write(Scatter { kind: ScatterKind::Dust, min: at - reach, max: at + reach, push: Vec2::NEG_Y * 30.0 });
    };
    for c in &wall.cracks {
        if passed(c.from * POUR) || passed((c.from + c.to) * 0.5 * POUR) {
            let at = Vec2::new(mid, floor) + c.points[c.points.len() / 2];
            sounds.write(Noise { kind: NoiseKind::Creak, pos: at, volume: 1.0 });
            chips(&mut scatter, at, 30.0);
            shake.trauma = shake.trauma.max(0.32 * close);
        }
    }
    if passed(POUR) {
        sounds.write(Noise { kind: NoiseKind::Burst, pos: Vec2::new(mid, floor + 300.0), volume: 1.0 });
        shake.trauma = shake.trauma.max(0.4 + 0.6 * close);
        for k in 0..7 {
            chips(&mut scatter, Vec2::new(mid - 300.0 + k as f32 * 100.0, floor + LIP + 60.0 + 300.0 * hash(k as f32, 3.0)), 55.0);
        }
    }
    if t > POUR && t < POUR + 90.0 {
        wall.rush -= time.delta_secs();
        if wall.rush <= 0.0 {
            wall.rush = 1.45;
            sounds.write(Noise { kind: NoiseKind::Rush, pos: Vec2::new(mid, floor + 60.0), volume: 0.75 });
        }
        if t < POUR + 5.0 {
            shake.trauma = shake.trauma.max(0.34 * close * (1.0 - (t - POUR) / 5.0));
        }
    }
}

fn face(b: &mut Batch, c: [Vec2; 4], low: Vec4, high: Vec4) {
    b.quad(c, [[0.5, 0.5]; 4], [low, low, high, high]);
}

fn slab(b: &mut Batch, x0: f32, y0: f32, x1: f32, y1: f32, low: Vec4, high: Vec4) {
    face(b, [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)], low, high);
}

fn build(b: &mut Batch, map: &Map, broken: bool) {
    let (mid, floor) = (map.width * 0.5, valley_floor(map));
    let c = srgb(0.36, 0.37, 0.36);
    let bend = |off: f32| 0.68 + 0.34 * (off / HALF * 1.35).cos();
    rock(b, mid, floor);
    // Blocks as they were poured. Around the breach they are small, so its edge is ragged.
    let mut block = |x0: f32, x1: f32, y0: f32, y1: f32, seed: Vec2| {
        let shade = |y: f32| {
            let damp = (1.0 - y / 190.0).clamp(0.0, 1.0);
            let k = (0.86 + 0.16 * hash(seed.x, seed.y)) * bend((x0 + x1) * 0.5) * (0.62 + 0.42 * y / CREST);
            tone(c, k).lerp(tone(srgb(0.15, 0.19, 0.14), k), damp * 0.7)
        };
        slab(b, mid + x0, floor + y0, mid + x1, floor + y1, tone(shade(y0), 0.93), tone(shade(y1), 1.05));
    };
    let (wide, high) = (144.0, 46.0);
    let columns = (HALF / wide) as i32;
    for i in -columns..columns {
        for j in -1..(CREST / high) as i32 {
            let (x0, y0) = (i as f32 * wide, j as f32 * high + CREST % high);
            let seed = Vec2::new(i as f32, j as f32);
            if broken && x0.abs().min((x0 + wide).abs()) < 420.0 && y0 + high > LIP {
                for (u, v) in (0..8).flat_map(|u| (0..3).map(move |v| (u as f32, v as f32))) {
                    let (x, y) = (x0 + u * wide / 8.0, y0 + v * high / 3.0);
                    let m = x + wide / 16.0;
                    if m.abs() > breach(y + 8.0, m.signum()) {
                        block(x, x + wide / 8.0, y, y + high / 3.0, seed);
                    }
                }
            } else {
                block(x0, x0 + wide, y0, y0 + high, seed);
            }
        }
    }
    let gone = |off: f32, y: f32| broken && off.abs() < breach(y, off.signum()) + 6.0;
    let ink = tone(c, 0.36);
    for i in -columns..=columns {
        let x = i as f32 * wide;
        let mut y = -30.0;
        while y < CREST {
            if !gone(x, y + 23.0) {
                slab(b, mid + x - 1.3, floor + y, mid + x + 1.3, floor + (y + 46.0).min(CREST), ink, ink);
            }
            y += 46.0;
        }
    }
    let mut rng = fastrand::Rng::with_seed(0x57A1);
    for _ in 0..150 {
        let x = (rng.f32() * 2.0 - 1.0) * (HALF - 40.0);
        let (top, long, w) = (CREST * (0.35 + 0.62 * rng.f32()), 60.0 + 230.0 * rng.f32(), 5.0 + 17.0 * rng.f32());
        if gone(x, top) || gone(x, top - long) {
            continue;
        }
        let stain = if rng.f32() < 0.35 { srgb(0.62, 0.62, 0.58) } else { srgb(0.12, 0.13, 0.11) };
        let (p, a) = (Vec2::new(mid + x, floor + top), 0.08 + 0.17 * rng.f32());
        let mark = |y0: f32, w0: f32, a0: f32, y1: f32, w1: f32, a1: f32, b: &mut Batch| {
            face(b, [p + Vec2::new(-w0, y0), p + Vec2::new(w0, y0), p + Vec2::new(w1, y1), p + Vec2::new(-w1, y1)], stain.with_w(a0), stain.with_w(a1));
        };
        mark(-long, w * 0.25, 0.0, 0.0, w * 0.8, a, b);
        mark(0.0, w * 0.8, a, 30.0, w, 0.0, b);
    }
    for i in -columns * 2..columns * 2 {
        let x = i as f32 * wide * 0.5 + 36.0;
        // Lit windows of the gallery inside the wall.
        if x.abs() > 720.0 && (x.abs() - 960.0).abs() > 110.0 && (x.abs() - 1260.0).abs() > 150.0 {
            let y = floor + 322.0;
            slab(b, mid + x - 11.0, y - 3.0, mid + x + 11.0, y + 27.0, tone(c, 0.3), tone(c, 0.3));
            let lit = hash(i as f32, 9.0) > 0.35;
            let pane = if lit { Vec4::new(1.25, 0.82, 0.36, 1.0) } else { srgb(0.1, 0.12, 0.14) };
            slab(b, mid + x - 8.0, y, mid + x + 8.0, y + 24.0, tone(pane, 0.75), pane);
            slab(b, mid + x - 0.8, y, mid + x + 0.8, y + 24.0, tone(c, 0.2), tone(c, 0.2));
        }
    }
    for k in -2..=2 {
        sluice(b, mid + k as f32 * BAY, floor, k, broken);
    }
    for side in [-1.0f32, 1.0] {
        for off in [1185.0, 1335.0] {
            pipe(b, mid + side * off, floor);
        }
        tower(b, mid + side * 960.0, floor);
    }
    // The road on the crest, with a parapet.
    for i in -columns * 2..columns * 2 {
        let (x0, x1) = (i as f32 * wide * 0.5, (i + 1) as f32 * wide * 0.5);
        if gone(x0, CREST) || gone(x1, CREST) {
            continue;
        }
        let y = floor + CREST;
        slab(b, mid + x0, y - 9.0, mid + x1, y + 7.0, tone(c, 0.45), tone(c, 1.0));
        slab(b, mid + x0, y + 5.0, mid + x1, y + 8.0, tone(c, 1.7), tone(c, 1.7));
        for q in 0..3 {
            let x = mid + x0 + 12.0 + q as f32 * 24.0;
            slab(b, x - 2.5, y + 8.0, x + 2.5, y + 24.0, tone(c, 0.5), tone(c, 0.9));
        }
        slab(b, mid + x0, y + 23.0, mid + x1, y + 28.0, tone(c, 0.7), tone(c, 1.3));
    }
    if broken {
        // The thickness of the wall shows in the breach, with bent steel in it.
        for side in [-1.0, 1.0] {
            let mut y = LIP;
            while y < CREST {
                let (w0, w1) = (breach(y, side), breach(y + 14.0, side));
                let p = |w: f32, y: f32| Vec2::new(mid + side * w, floor + y);
                let deep = 26.0 + 16.0 * hash(y, side);
                face(b, [p(w0 - deep, y), p(w0 + 16.0, y), p(w1 + 16.0, y + 14.0), p(w1 - deep, y + 14.0)], tone(c, 0.16), tone(c, 0.3));
                if hash(y, side + 5.0) > 0.55 {
                    let a = p(w0 - deep, y + 6.0);
                    let tip = a + Vec2::new(-side * (12.0 + 22.0 * hash(y, 2.0)), -16.0 * hash(y, 4.0));
                    b.bar(a, tip, 2.0, srgb(0.3, 0.16, 0.1));
                }
                y += 14.0;
            }
        }
    }
}

/// The mountain on both sides, in facets like the trees.
fn rock(b: &mut Batch, mid: f32, floor: f32) {
    let cell = 74.0;
    let top = |x: f32| 470.0 + 330.0 * ((x - HALF + 330.0) / 260.0).clamp(0.0, 1.0) * (1.0 - ((x - HALF - 150.0) / 820.0).clamp(0.0, 1.0)).powf(0.8) + 90.0 * (noise(x / 170.0, 1.0) - 0.4);
    let c = srgb(0.21, 0.22, 0.235);
    for side in [-1.0f32, 1.0] {
        let point = |i: i32, j: i32| {
            let (x, y) = (HALF - 330.0 + i as f32 * cell, -60.0 + j as f32 * cell);
            let (dx, dy) = (hash(i as f32, j as f32) - 0.5, hash(j as f32, i as f32 + 3.0) - 0.5);
            let x = x + dx * cell * 0.7;
            Vec2::new(x, (y + dy * cell * 0.7).min(top(x)))
        };
        let put = |p: Vec2| Vec2::new(mid + side * p.x, floor + p.y);
        for (i, j) in (0..17).flat_map(|i| (0..13).map(move |j| (i, j))) {
            let q = [point(i, j), point(i + 1, j), point(i + 1, j + 1), point(i, j + 1)];
            if q[3].y - q[0].y < 1.0 && q[2].y - q[1].y < 1.0 {
                continue;
            }
            for (tri, seed) in [([q[0], q[1], q[2]], 0.0), ([q[0], q[2], q[3]], 40.0)] {
                let slope = (tri[1] - tri[0]).normalize_or_zero().y;
                let k = 0.72 + 0.26 * hash(i as f32 + seed, j as f32) - 0.18 * slope + 0.25 * tri[2].y / 700.0;
                // Snow lies on the ledges high up.
                let snow = ((tri[2].y - 540.0) / 190.0).clamp(0.0, 1.0) * (0.35 + 0.65 * hash(j as f32, i as f32 + seed));
                let c = tone(c, k).lerp(srgb(0.42, 0.46, 0.52), snow);
                let [p0, p1, p2] = tri.map(put);
                b.quad([p0, p1, p2, p2], [[0.5, 0.5]; 4], [tone(c, 0.85), tone(c, 0.9), c, c]);
            }
        }
    }
}

/// One gate between two piers, with its chute down to the valley floor.
fn sluice(b: &mut Batch, x: f32, floor: f32, k: i32, broken: bool) {
    let c = srgb(0.44, 0.45, 0.44);
    let whole = !broken || k.abs() == 2;
    let (top, sill) = (CREST - 34.0, CREST - 190.0);
    let end = if whole { sill } else { LIP - 26.0 - 30.0 * hash(k as f32, 6.0) };
    for i in 0..4 {
        let (x0, x1) = (x - 96.0 + i as f32 * 48.0, x - 48.0 + i as f32 * 48.0);
        let k = [1.0, 0.86, 0.8, 0.68][i];
        slab(b, x0, floor - 20.0, x1, floor + end, tone(c, 0.5 * k), tone(c, 0.95 * k));
    }
    for i in 1..8 {
        let y = 48.0 * i as f32;
        if y < end {
            slab(b, x - 96.0, floor + y, x + 96.0, floor + y + 1.6, tone(c, 0.42), tone(c, 0.42));
        }
    }
    if whole {
        slab(b, x - 100.0, floor + sill, x + 100.0, floor + top, tone(c, 0.12), tone(c, 0.2));
        let red = tone(srgb(0.33, 0.165, 0.12), 0.9 + 0.25 * hash(k as f32, 15.0));
        slab(b, x - 90.0, floor + sill + 14.0, x + 90.0, floor + sill + 112.0, tone(red, 0.55), tone(red, 1.05));
        for i in 0..5 {
            let y = floor + sill + 20.0 + i as f32 * 22.0;
            slab(b, x - 90.0, y, x + 90.0, y + 5.0, tone(red, 0.4), tone(red, 1.5));
        }
        for i in -2..=2 {
            let x = x + i as f32 * 42.0;
            slab(b, x - 3.0, floor + sill + 14.0, x + 3.0, floor + sill + 112.0, tone(red, 0.7), tone(red, 1.3));
        }
        for s in [-1.0, 1.0] {
            b.bar(Vec2::new(x + s * 60.0, floor + sill + 112.0), Vec2::new(x + s * 60.0, floor + top + 4.0), 3.0, srgb(0.12, 0.12, 0.13));
        }
    }
    // The piers left and right of the gate. The breach took the inner ones.
    for s in if k == 2 { vec![-1.0, 1.0] } else { vec![-1.0] } {
        let px = x + s * BAY * 0.5;
        let inner = ((px - x) / BAY + k as f32).abs() < 1.0;
        let tall = if broken && inner { LIP - 12.0 } else { CREST + 44.0 };
        slab(b, px - 40.0, floor - 20.0, px + 40.0, floor + tall, tone(c, 0.3), tone(c, 0.34));
        slab(b, px - 37.0, floor - 20.0, px + 12.0, floor + tall, tone(c, 0.66), tone(c, 1.25));
        slab(b, px + 12.0, floor - 20.0, px + 37.0, floor + tall, tone(c, 0.42), tone(c, 0.74));
        slab(b, px - 37.0, floor - 20.0, px + 37.0, floor + 64.0, srgb(0.1, 0.13, 0.09), srgb(0.2, 0.24, 0.17).with_w(0.0));
        if broken && inner {
            continue;
        }
        // The winch house on top, with a light in it.
        let y = floor + tall;
        slab(b, px - 48.0, y, px + 48.0, y + 9.0, tone(c, 0.7), tone(c, 1.4));
        slab(b, px - 36.0, y + 9.0, px + 36.0, y + 60.0, srgb(0.16, 0.2, 0.21), srgb(0.25, 0.31, 0.32));
        for dx in [-21.0, 0.0, 21.0] {
            slab(b, px + dx - 8.0, y + 27.0, px + dx + 8.0, y + 47.0, Vec4::new(0.95, 0.62, 0.26, 1.0), Vec4::new(1.35, 0.95, 0.45, 1.0));
        }
        face(b, [Vec2::new(px - 44.0, y + 58.0), Vec2::new(px + 44.0, y + 58.0), Vec2::new(px + 36.0, y + 68.0), Vec2::new(px - 36.0, y + 68.0)], tone(c, 0.3), tone(c, 0.55));
    }
    // The bridge the winches stand on.
    if whole {
        slab(b, x - 96.0, floor + top, x + 96.0, floor + top + 18.0, tone(c, 0.4), tone(c, 0.8));
    }
}

/// A steel pipe from the wall to the turbines, wide enough to drive through.
fn pipe(b: &mut Batch, x: f32, floor: f32) {
    let (c, top) = (srgb(0.2, 0.3, 0.28), floor + 268.0);
    slab(b, x - 60.0, top - 8.0, x + 60.0, top + 26.0, srgb(0.13, 0.135, 0.13), srgb(0.3, 0.31, 0.3));
    for (x0, x1, a, z) in [(-46.0, -30.0, 0.35, 0.95), (-30.0, -14.0, 0.95, 1.5), (-14.0, 12.0, 1.5, 0.8), (12.0, 46.0, 0.8, 0.22)] {
        let (l, r) = (tone(c, a), tone(c, z));
        b.quad([Vec2::new(x + x0, floor - 20.0), Vec2::new(x + x1, floor - 20.0), Vec2::new(x + x1, top), Vec2::new(x + x0, top)], [[0.5, 0.5]; 4], [tone(l, 0.7), tone(r, 0.7), r, l]);
    }
    let mut y = floor + 26.0;
    while y < top {
        slab(b, x - 51.0, y, x + 51.0, y + 9.0, tone(c, 0.35), tone(c, 0.8));
        slab(b, x - 40.0, y + 1.5, x - 4.0, y + 7.5, tone(c, 1.3), tone(c, 1.9));
        y += 58.0;
    }
}

fn tower(b: &mut Batch, x: f32, floor: f32) {
    let c = srgb(0.4, 0.4, 0.385);
    let top = floor + CREST + 128.0;
    slab(b, x - 72.0, floor - 20.0, x + 72.0, top, tone(c, 0.28), tone(c, 0.28));
    slab(b, x - 69.0, floor - 20.0, x + 28.0, top, tone(c, 0.52), tone(c, 1.05));
    slab(b, x + 28.0, floor - 20.0, x + 69.0, top, tone(c, 0.36), tone(c, 0.66));
    for dx in [-42.0, -8.0] {
        slab(b, x + dx - 9.0, floor + 90.0, x + dx + 9.0, top - 70.0, tone(c, 0.2), tone(c, 0.35));
        for k in 0..9 {
            let y = floor + 100.0 + k as f32 * 58.0;
            let lit = hash(k as f32 + dx, x) > 0.45;
            let pane = if lit { Vec4::new(1.25, 0.82, 0.36, 1.0) } else { srgb(0.09, 0.11, 0.13) };
            slab(b, x + dx - 6.0, y, x + dx + 6.0, y + 34.0, tone(pane, 0.7), pane);
        }
    }
    slab(b, x - 82.0, top - 6.0, x + 82.0, top + 10.0, tone(c, 0.6), tone(c, 1.45));
    let copper = srgb(0.22, 0.31, 0.285);
    face(b, [Vec2::new(x - 78.0, top + 10.0), Vec2::new(x + 30.0, top + 10.0), Vec2::new(x + 8.0, top + 74.0), Vec2::new(x - 24.0, top + 74.0)], tone(copper, 0.7), tone(copper, 1.25));
    face(b, [Vec2::new(x + 30.0, top + 10.0), Vec2::new(x + 78.0, top + 10.0), Vec2::new(x + 24.0, top + 74.0), Vec2::new(x + 8.0, top + 74.0)], tone(copper, 0.45), tone(copper, 0.7));
    b.bar(Vec2::new(x, top + 74.0), Vec2::new(x, top + 128.0), 3.0, srgb(0.14, 0.14, 0.15));
}

/// A soft streak of water, blurred at both ends too.
fn drip(b: &mut Batch, head: Vec2, tail: Vec2, width: f32, head_color: Vec4, tail_color: Vec4) {
    let along = (head - tail).normalize_or(Vec2::NEG_Y) * width * 0.4;
    let side = along.perp() * 1.25;
    let (head, tail) = (head + along, tail - along);
    b.quad([tail - side, tail + side, head + side, head - side], [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], [tail_color, tail_color, head_color, head_color]);
}

/// White threads that ride down a fall.
#[allow(clippy::too_many_arguments)]
fn threads(b: &mut Batch, x: f32, top: f32, bottom: f32, half_top: f32, half_bottom: f32, now: f32, count: usize, light: f32) {
    let at = |s: f32, k: f32| Vec2::new(x + s * (half_top + (half_bottom - half_top) * k.powf(1.6)), top + (bottom - top) * k.powf(1.25));
    for i in 0..count {
        let i = i as f32;
        let (s, g, h) = (hash(i, 41.0) * 2.0 - 1.0, hash(i, 42.0), hash(i, 43.0));
        let k = (now * (0.62 + 0.3 * h) + g).fract();
        let long = 0.07 + 0.13 * h;
        // Every third one is dark, so the fall keeps its depth.
        let c = if i as usize % 3 == 0 { Vec3::new(0.05, 0.1, 0.12) } else { Vec3::new(0.78, 0.84, 0.87) * light };
        let a = 0.6 * (k * 5.0).min(1.0) * (1.0 - s.abs().powi(8));
        drip(b, at(s, (k + long).min(1.0)), at(s, k), 15.0 + 20.0 * h * (0.5 + k), c.extend(a), c.extend(a * 0.6));
    }
}

/// Falling water: strips whose light and dark parts run down.
#[allow(clippy::too_many_arguments)]
fn sheet(b: &mut Batch, x: f32, top: f32, bottom: f32, half_top: f32, half_bottom: f32, now: f32, body: Vec4, strength: f32) {
    let strips = (half_top / 8.0) as usize + 4;
    let rows = ((top - bottom) / 44.0) as usize + 2;
    let foam = srgb(0.74, 0.8, 0.82);
    let at = |i: usize, j: usize| {
        let (u, v) = (i as f32 / strips as f32 * 2.0 - 1.0, j as f32 / rows as f32);
        let half = half_top + (half_bottom - half_top) * v.powf(1.6);
        let edge = 1.0 + 0.05 * (noise(v * 6.0 - now * 2.6, u.signum() * 3.0) - 0.5);
        let p = Vec2::new(x + u * half * edge, top + (bottom - top) * v.powf(1.25));
        let streak = noise(i as f32 * 1.7 + x, v * 5.0 - now * 3.4) * 0.65 + noise(i as f32 * 4.1, v * 11.0 - now * 6.0) * 0.35;
        let white = (0.42 * v + 1.9 * (streak - 0.44)).clamp(0.0, 1.0);
        (p, body.lerp(foam, white).with_w(strength * (1.0 - 0.35 * u.abs().powi(6))))
    };
    for (i, j) in (0..strips).flat_map(|i| (0..rows).map(move |j| (i, j))) {
        let q = [at(i, j + 1), at(i + 1, j + 1), at(i + 1, j), at(i, j)];
        b.quad(q.map(|q| q.0), [[0.5, 0.5]; 4], q.map(|q| q.1));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    sim: Res<Sim>,
    time: Res<Time>,
    daylight: Res<Daylight>,
    wall: Res<Wall>,
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    layers: Query<(&Layer, &Mesh2d)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut lights: MessageWriter<LightFlash>,
    mut shows: Local<bool>,
) {
    let map = &sim.0.map;
    let (mid, floor) = (map.width * 0.5, valley_floor(map));
    let Projection::Orthographic(o) = camera.1 else { return };
    let (center, half) = (camera.0.translation.x, o.area.width() * 0.5);
    let near = |x: f32, reach: f32| (x - center).abs() < half + reach;
    let here = sim.0.dam.filter(|_| near(mid, HALF + 200.0));
    if here.is_none() && !*shows {
        return;
    }
    *shows = here.is_some();
    let [mut water, mut foam, mut glow, mut spray] = std::array::from_fn(|_| Batch::default());
    if let Some(dam) = here {
        let (now, night) = (time.elapsed_secs(), 1.0 - daylight.day);
        let light = 0.5 + 0.5 * daylight.day;
        let burst = dam.burst;
        let gone = burst.is_some_and(|t| t > POUR);
        let origin = Vec2::new(mid, floor);

        // Two gates let a little water through all the time.
        for k in [-2.0, 2.0] {
            let x = mid + k * BAY;
            if near(x, 130.0) {
                sheet(&mut water, x, floor + CREST - 180.0, floor, 84.0, 94.0, now * 0.7, srgb(0.3, 0.4, 0.42), 0.42);
                threads(&mut foam, x, floor + CREST - 180.0, floor, 84.0, 94.0, now * 0.7, 26, light * 0.7);
                for i in 0..9 {
                    let age = (now * 0.5 + i as f32 / 9.0).fract();
                    let at = Vec2::new(x + (hash(i as f32, k) - 0.5) * 190.0, floor + 6.0 + 26.0 * age);
                    spray.sprite(at, 40.0 + 50.0 * age, (Vec3::splat(0.34) * light).extend(0.16 * (1.0 - age)));
                }
            }
        }
        // The basin under the chutes.
        if near(mid, 700.0) {
            let c = srgb(0.34, 0.35, 0.34);
            slab(&mut water, mid - 690.0, floor - 20.0, mid + 690.0, floor + 21.0, tone(c, 0.35), tone(c, 0.8));
            slab(&mut water, mid - 694.0, floor + 19.0, mid + 694.0, floor + 24.0, tone(c, 1.0), tone(c, 1.6));
        }

        if let Some(t) = burst {
            if !gone {
                let p = t / POUR;
                for (i, c) in wall.cracks.iter().enumerate() {
                    let grown = ((p - c.from) / (c.to - c.from)).clamp(0.0, 1.0) * (c.points.len() - 1) as f32;
                    for k in 0..grown.ceil() as usize {
                        let (a, b) = (origin + c.points[k], origin + c.points[k + 1]);
                        let b = a.lerp(b, (grown - k as f32).min(1.0));
                        let w = c.width * (0.4 + 0.8 * p) * (1.0 - 0.75 * k as f32 / c.points.len() as f32);
                        water.bar(a + Vec2::new(1.6, -1.6), b + Vec2::new(1.6, -1.6), w + 3.0, srgb(0.56, 0.57, 0.55));
                        water.bar(a, b, w + 1.0, srgb(0.03, 0.035, 0.035));
                        // Wet stone under the crack.
                        let long = 90.0 * p * hash(k as f32, i as f32);
                        face(&mut water, [a - Vec2::Y * long, b - Vec2::Y * long, b, a], srgb(0.08, 0.1, 0.1).with_w(0.0), srgb(0.08, 0.1, 0.1).with_w(0.5));
                    }
                    // Water shoots out where a crack is wide enough.
                    for k in [3usize, 7] {
                        let since = grown - k as f32 - 1.0;
                        if since > 0.0 {
                            let force = (since / 4.0).min(1.0) * (0.5 + 0.5 * p);
                            jet(&mut foam, &mut spray, origin + c.points[k], floor, force, now, (i * 10 + k) as f32, light);
                        }
                    }
                }
            } else {
                let past = t - POUR;
                let power = (past / 0.5).min(1.0) * (0.55 + 0.45 * (1.0 - past / 70.0).max(0.0));
                let level = CREST - 70.0 - 130.0 * (1.0 - (-past / 45.0).exp());
                let wide = breach(level, 1.0).min(breach(level, -1.0)) + 10.0;
                // The lake behind the breach follows its broken sides, then the fall in front of it.
                for i in 0..7 {
                    let y = level + 7.0 - 10.0 * i as f32;
                    let [left, right] = [-1.0, 1.0].map(|side| breach(y - 5.0, side) + 5.0);
                    let shade = |i: usize| srgb(0.2, 0.29, 0.33).lerp(srgb(0.1, 0.17, 0.2), i as f32 / 7.0);
                    slab(&mut water, mid - left, floor + y - 10.0, mid + right, floor + y, shade(i + 1), shade(i));
                }
                sheet(&mut water, mid, floor + level, floor + LIP - 20.0, wide, 205.0, now, srgb(0.1, 0.2, 0.225), 1.0);
                sheet(&mut water, mid, floor + LIP + 34.0, floor - 8.0, 192.0, 270.0 + 80.0 * power, now * 1.15 + 40.0, srgb(0.2, 0.31, 0.335), 1.0);
                threads(&mut foam, mid, floor + level, floor, wide * 0.9, 270.0 + 60.0 * power, now, 130, light);
                rubble(&mut water, origin, past);
                for i in 0..46 {
                    let (h, g) = (hash(i as f32, 1.0), hash(i as f32, 2.0));
                    let age = (now * (0.7 + 0.5 * h) + g).fract();
                    let x = (h * 2.0 - 1.0) * (250.0 + 130.0 * power);
                    let at = origin + Vec2::new(x * (1.0 + 0.25 * age), 6.0 + (150.0 * g + 40.0) * power * age * (2.0 - age) * (1.0 - (x / 520.0).powi(2)));
                    spray.sprite(at, 46.0 + 70.0 * age, (Vec3::new(0.7, 0.75, 0.78) * light).extend(0.55 * (1.0 - age) * power));
                }
                for i in 0..12 {
                    let h = hash(i as f32, 8.0);
                    let age = (now * 0.16 + h).fract();
                    let at = origin + Vec2::new((hash(i as f32, 9.0) - 0.5) * 900.0, 60.0 + 260.0 * age);
                    spray.sprite(at, 210.0 + 190.0 * age, (Vec3::new(0.42, 0.46, 0.5) * light).extend(0.15 * power * (age * 4.0).min(1.0) * (1.0 - age)));
                }
            }
            if let Some(front) = dam.front().filter(|&f| f < HALF - 60.0) {
                for side in [-1.0f32, 1.0] {
                    wave(&mut spray, map, mid + side * front, side, floor + dam.depth(), now, light);
                }
            }
            // Amber lamps turn on the piers until the end of the round.
            for (i, off) in [-2.5, -1.5, 1.5, 2.5].into_iter().enumerate() {
                let at = Vec2::new(mid + off * BAY, floor + CREST + 124.0);
                if !near(at.x, 500.0) {
                    continue;
                }
                let turn = now * 4.4 + i as f32 * 1.3;
                let toward = 0.5 + 0.5 * turn.cos();
                water.solid(at, Vec2::new(11.0, 13.0), 0.0, Vec4::new(1.6 + 2.6 * toward, 0.6 + 0.9 * toward, 0.05, 1.0));
                glow.sprite(at, 40.0 + 60.0 * toward.powi(3), Vec4::new(1.5, 0.6, 0.06, 0.2 + 0.3 * toward));
                lights.write(LightFlash { pos: at, color: LinearRgba::rgb(3.2, 1.25, 0.12), radius: 760.0, life: 0.0, cone: Vec2::new(turn % TAU, 0.42) });
            }
        }
        // Lamps on the crest and along the walkway.
        if night > 0.05 {
            for i in -6..=6 {
                let off = i as f32 * 288.0 + 144.0;
                let crest = Vec2::new(mid + off, floor + CREST + 66.0);
                if (gone && off.abs() < 480.0) || !near(off + mid, 300.0) {
                    continue;
                }
                water.bar(crest - Vec2::Y * 44.0, crest, 3.0, srgb(0.13, 0.135, 0.14));
                glow.sprite(crest, 18.0, Vec4::new(4.0, 3.4, 2.2, 0.9 * night));
                glow.sprite(crest, 120.0, Vec4::new(0.9, 0.72, 0.42, 0.16 * night));
                let walk = Vec2::new(crest.x, RAIL - 26.0);
                glow.sprite(walk, 14.0, Vec4::new(2.6, 3.0, 3.2, 0.9 * night));
                lights.write(LightFlash { pos: crest, color: LinearRgba::rgb(1.0, 0.8, 0.5) * 1.9 * night, radius: 420.0, life: 0.0, cone: Vec2::ZERO });
                lights.write(LightFlash { pos: walk, color: LinearRgba::rgb(0.75, 0.9, 1.0) * 1.7 * night, radius: 330.0, life: 0.0, cone: Vec2::new(-PI / 2.0, 0.9) });
            }
        }
    }
    let mut batches = [(Layer::Water, water), (Layer::Foam, foam), (Layer::Glow, glow), (Layer::Spray, spray)].map(|(l, b)| (l, Some(b)));
    for (layer, mesh) in layers.iter().filter(|(l, _)| **l != Layer::Wall) {
        if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
            batches.iter_mut().find(|(l, _)| l == layer).and_then(|(_, b)| b.take()).unwrap().write(&mut mesh);
        }
    }
}

/// Water out of a crack. It comes toward the viewer, so it spreads as it falls.
#[allow(clippy::too_many_arguments)]
fn jet(b: &mut Batch, spray: &mut Batch, from: Vec2, floor: f32, force: f32, now: f32, seed: f32, light: f32) {
    let fall = |k: f32, s: f32| from + Vec2::new(s * 130.0 * k * force, 90.0 * k * force - 620.0 * k * k);
    let land = ((from.y - floor) / 620.0).sqrt() + 0.08;
    let white = (Vec3::new(0.78, 0.84, 0.87) * light).extend(1.0);
    for i in 0..(16.0 + 34.0 * force) as usize {
        let s = hash(i as f32, seed) * 2.0 - 1.0;
        let k = (now * 1.15 + hash(seed, i as f32)).fract() * land;
        drip(b, fall(k + 0.06, s), fall((k - 0.05).max(0.0), s), 10.0 + 18.0 * k * force, white.with_w(0.8), white.with_w(0.5));
    }
    spray.sprite(from, 30.0 + 26.0 * force, (Vec3::splat(0.75) * light).extend(0.5 * force));
    for i in 0..4 {
        let age = (now * 0.9 + hash(i as f32, seed + 1.0)).fract();
        let at = Vec2::new(from.x + (hash(i as f32, seed + 2.0) - 0.5) * 120.0, floor + 8.0 + 30.0 * age);
        spray.sprite(at, 34.0 + 46.0 * age, (Vec3::splat(0.7) * light).extend(0.4 * force * (1.0 - age)));
    }
}

/// Blocks of the wall that ride down with the first water.
fn rubble(b: &mut Batch, origin: Vec2, past: f32) {
    let c = srgb(0.36, 0.37, 0.36);
    for i in 0..44 {
        let i = i as f32;
        let (h, g, q) = (hash(i, 11.0), hash(i, 12.0), hash(i, 13.0));
        let t = past - 0.5 * q;
        let from = Vec2::new((h * 2.0 - 1.0) * 280.0, LIP + 40.0 + (CREST - LIP - 60.0) * g);
        let at = from + Vec2::new((h - 0.5) * 230.0, 60.0 * q) * t.max(0.0) - Vec2::Y * 330.0 * t.max(0.0).powi(2);
        if at.y > -30.0 {
            let size = Vec2::new(20.0 + 46.0 * q, 16.0 + 30.0 * h);
            b.prop(origin + at, size, t.max(0.0) * (g - 0.5) * 5.0, tone(c, 0.7 + 0.5 * g));
        }
    }
}

/// The front of the flood: a dark body of water that leans over its foot, a white lip that falls off it and boils.
fn wave(b: &mut Batch, map: &Map, x: f32, side: f32, level: f32, now: f32, light: f32) {
    let foam = Vec3::new(0.8, 0.85, 0.87) * light;
    let (dark, body) = (srgb(0.09, 0.17, 0.19), srgb(0.27, 0.41, 0.43));
    const STRIP: f32 = 11.0;
    // Behind the front by `u`, up the body by `v`.
    let at = |i: usize, v: f32| {
        let u = i as f32 * STRIP;
        let swell = (u / 58.0).min(1.0).powf(0.6) * (1.0 - (u / 330.0).powi(2)).max(0.0);
        let lump = noise(u * 0.022 + now * 2.4, side * 5.0) - 0.5;
        let lean = 58.0 * v.powi(2) * (1.0 - u / 190.0).max(0.0);
        let foot = x - side * u;
        let ground = map.ground_height(foot) - 2.0;
        let top = level.max(ground) + 58.0 * swell * (1.0 + 0.5 * lump);
        let streak = noise(u * 0.045 + v * 1.5, v * 3.2 - now * 5.0);
        let white = (v.powi(3) * 0.9 + 1.5 * (streak - 0.52)).clamp(0.0, 1.0) * (0.35 + 0.65 * v);
        let color = dark.lerp(body, v).lerp(foam.extend(1.0), white);
        (Vec2::new(foot + side * lean, ground + (top - ground) * v), color.with_w(0.96 * (1.0 - (u / 330.0).powi(3))))
    };
    for i in 0..30 {
        for k in 0..5 {
            let (v0, v1) = (k as f32 / 5.0, (k + 1) as f32 / 5.0);
            let q = [at(i, v0), at(i + 1, v0), at(i + 1, v1), at(i, v1)];
            b.quad(q.map(|q| q.0), [[0.5, 0.5]; 4], q.map(|q| q.1));
        }
    }
    // The lip breaks up along the crest.
    for i in 0..70 {
        let i = i as f32;
        let (h, g, q) = (hash(i, 21.0), hash(i, 22.0), hash(i, 23.0));
        let age = (now * (1.3 + 0.7 * h) + g).fract();
        let crest = at((h * h * 24.0) as usize, 1.0).0;
        let p = crest + Vec2::new(side * 52.0 * age * (1.0 - 0.6 * h), 10.0 * q - 6.0 + 26.0 * age - 74.0 * age * age * (1.0 - h));
        b.sprite(p, 13.0 + 17.0 * q + 12.0 * age, foam.extend(0.9 * (1.0 - age * age)));
    }
    // White water churns where the lip lands.
    for i in 0..44 {
        let i = i as f32;
        let (h, g) = (hash(i, 26.0), hash(i, 27.0));
        let age = (now * (1.9 + h) + g).fract();
        let foot = x + side * (62.0 - 84.0 * h + 26.0 * age);
        let p = Vec2::new(foot, map.ground_height(foot) + 5.0 + 34.0 * age * (1.4 - age) * (0.4 + g));
        b.sprite(p, 15.0 + 24.0 * age, foam.extend(0.8 * (1.0 - age)));
    }
    for i in 0..34 {
        let i = i as f32;
        let (h, g) = (hash(i, 31.0), hash(i, 32.0));
        let age = (now * 1.7 + g).fract() * 0.62;
        let way = Vec2::new(side * (90.0 + 250.0 * h), 90.0 + 190.0 * hash(i, 33.0));
        let from = Vec2::new(x + side * 40.0 * h, level + 34.0);
        let fly = |t: f32| from + way * t - Vec2::Y * 430.0 * t * t;
        drip(b, fly(age + 0.03), fly(age), 4.0 + 5.0 * g, foam.extend(0.9), foam.extend(0.5));
    }
}

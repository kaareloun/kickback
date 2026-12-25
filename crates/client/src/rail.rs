//! The rail yard: the trestle over it, the armoured train, the tunnel mouths, signals and sidings. Client only.

use bevy::{camera::visibility::NoFrustumCulling, prelude::*, sprite_render::AlphaMode2d};
use kickback_sim::{
    DT,
    map::Map,
    place::Place,
    train::{self, CARS, CarKind, FLOOR, GUN_X, NOSE, PITCH, RAIL, Ride, Train},
};

use crate::{
    Noise, NoiseKind, Scatter, ScatterKind, Sim,
    camera::MainCamera,
    fx::{Additive, Batch, GlowMaterial, empty_mesh, srgb, tone},
    lighting::{LightFlash, PropMaterial, WritesDepth},
    weather::{Daylight, Weather},
    works::{Pen, armor, car, dark, hazard},
    z,
};

const GLOW: f32 = z::BACKDROPS + 5.6;
const HALF: f32 = PITCH * 0.5;
/// Height of the signal lamps over the rail.
const LAMP: f32 = 189.0;

pub struct RailPlugin;

impl Plugin for RailPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Yard>().add_systems(Startup, setup).add_systems(Update, (watch, draw).chain());
    }
}

/// The layers of the yard, back to front.
#[derive(Component, Clone, Copy, PartialEq)]
enum Layer {
    Back,
    /// The trestle and the train.
    Track,
    Glow,
    Smoke,
}

struct Puff {
    pos: Vec2,
    vel: Vec2,
    age: f32,
    size: f32,
    shade: f32,
}

#[derive(Resource, Default)]
struct Yard {
    seed: Option<u64>,
    /// When each bay came down, in seconds of the app. Bays that lay there on arrival are long down.
    fell: Vec<Option<f32>>,
    puffs: Vec<Puff>,
    bell: f32,
    clack: f32,
    horn: bool,
    /// Where the train was last frame.
    last: Option<f32>,
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut props: ResMut<Assets<PropMaterial>>,
    mut glows: ResMut<Assets<GlowMaterial>>,
    mut colors: ResMut<Assets<ColorMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let soft = images.add(crate::fx::soft_dot());
    let base = ColorMaterial { texture: Some(soft), alpha_mode: AlphaMode2d::Blend, ..default() };
    let prop = props.add(PropMaterial { base: ColorMaterial::default(), extension: WritesDepth {} });
    for (layer, z) in [(Layer::Back, z::BACKDROPS - 1.0), (Layer::Track, z::BACKDROPS + 4.0)] {
        commands.spawn((layer, Mesh2d(meshes.add(empty_mesh())), MeshMaterial2d(prop.clone()), Transform::from_xyz(0.0, 0.0, z), NoFrustumCulling));
    }
    let glow = GlowMaterial { base: base.clone(), extension: Additive { after: z::LIGHTS + 0.2 - GLOW } };
    commands.spawn((Layer::Glow, Mesh2d(meshes.add(empty_mesh())), MeshMaterial2d(glows.add(glow)), Transform::from_xyz(0.0, 0.0, GLOW), NoFrustumCulling));
    commands.spawn((Layer::Smoke, Mesh2d(meshes.add(empty_mesh())), MeshMaterial2d(colors.add(base)), Transform::from_xyz(0.0, 0.0, z::PARTICLES - 1.0), NoFrustumCulling));
}

/// The train as it is drawn: a part of a tick behind the sim, like the soldiers.
fn shown(train: &Train, alpha: f32) -> Train {
    Train { clock: train.clock - (1.0 - alpha) * DT, ..*train }
}

/// Follows the train and the bays: noise, smoke and falling steel.
fn watch(sim: Res<Sim>, time: Res<Time>, weather: Res<Weather>, camera: Single<&Transform, With<MainCamera>>, mut yard: ResMut<Yard>, mut noise: MessageWriter<Noise>, mut scatter: MessageWriter<Scatter>) {
    let map = &sim.0.map;
    let (now, dt) = (time.elapsed_secs(), time.delta_secs());
    if yard.seed != Some(map.seed) {
        *yard = Yard { seed: Some(map.seed), fell: map.decks.iter().map(|d| d.down.then_some(-100.0)).collect(), ..default() };
    }
    let Some(train) = &sim.0.train else { return };
    let yard = &mut *yard;
    for (d, fell) in map.decks.iter().zip(&mut yard.fell).filter(|(d, fell)| d.down && fell.is_none()) {
        *fell = Some(now);
        let mid = (d.a + d.b) * 0.5;
        noise.write(Noise { kind: NoiseKind::Creak, pos: Vec2::new(mid, RAIL), volume: 1.0 });
        noise.write(Noise { kind: NoiseKind::Fall, pos: Vec2::new(mid, map.ground_height(mid)), volume: 1.0 });
        scatter.write(Scatter { kind: ScatterKind::Splinters(Vec3::new(0.1, 0.07, 0.05)), min: Vec2::new(d.a, d.y - 20.0), max: Vec2::new(d.b, d.y), push: Vec2::NEG_Y * 40.0 });
        scatter.write(Scatter { kind: ScatterKind::Dust, min: Vec2::new(d.a, map.ground_height(mid)), max: Vec2::new(d.b, map.ground_height(mid) + 20.0), push: Vec2::ZERO });
    }

    let ear = camera.translation.truncate();
    if train.warns() {
        yard.bell -= dt;
        if yard.bell <= 0.0 {
            yard.bell = 0.46;
            if let Some(x) = signals(map).into_iter().min_by(|a, b| (a - ear.x).abs().total_cmp(&(b - ear.x).abs())) {
                noise.write(Noise { kind: NoiseKind::Bell, pos: Vec2::new(x, RAIL + 70.0), volume: 0.6 });
            }
        }
    }
    let mid = map.width * 0.5;
    let Some(r) = train.ride() else {
        (yard.last, yard.horn) = (None, false);
        yard.puffs.clear();
        return;
    };
    let x = mid + r.x;
    let run = yard.last.map_or(0.0, |last| (x - last).abs());
    yard.last = Some(x);
    // The horn when it sets off inside the hill, and before it leaves.
    let calls = r.time < 1.2 || train.leaves_in().is_some_and(|t| t < 2.4);
    if calls && !yard.horn {
        noise.write(Noise { kind: NoiseKind::Horn, pos: Vec2::new(x.clamp(ear.x - 1500.0, ear.x + 1500.0), RAIL + 100.0), volume: 1.0 });
    }
    yard.horn = calls;
    // Wheels over the rail joints, nearest car first.
    yard.clack += run;
    if yard.clack > 118.0 && run < 60.0 {
        yard.clack = 0.0;
        let near = (0..CARS).map(|c| x + (c as f32 - 2.0) * PITCH).min_by(|a, b| (a - ear.x).abs().total_cmp(&(b - ear.x).abs())).unwrap();
        noise.write(Noise { kind: NoiseKind::Clack, pos: Vec2::new(near, RAIL), volume: 0.35 + 0.65 * (r.speed / 330.0) });
    }
    // Exhaust from the two chimneys, more of it under load.
    let load = if train.wreck.is_some() { 0.0 } else if r.speed < 1.0 { 0.12 } else { 0.45 };
    let wind = weather.wind;
    for side in [-68.0, 68.0] {
        if fastrand::f32() < load * dt * 60.0 {
            let pos = Vec2::new(x + side + fastrand::f32() * 6.0 - 3.0, RAIL + 118.0);
            yard.puffs.push(Puff { pos, vel: Vec2::new(r.speed * r.dir * 0.35, 85.0 + fastrand::f32() * 40.0), age: 0.0, size: 13.0 + fastrand::f32() * 8.0, shade: 0.55 + fastrand::f32() * 0.5 });
        }
    }
    for p in &mut yard.puffs {
        p.age += dt;
        p.vel += (Vec2::new(40.0 + 90.0 * wind, 34.0) - p.vel) * (1.6 * dt).min(1.0);
        p.pos += p.vel * dt;
        p.size += 30.0 * dt;
    }
    yard.puffs.retain(|p| p.age < 2.6);
}

/// Where the warning lamps stand on the trestle.
fn signals(map: &Map) -> [f32; 6] {
    let mid = map.width * 0.5;
    let end = map.decks[0].a;
    [end + 90.0, mid - 1010.0, mid - 330.0, mid + 330.0, mid + 1010.0, map.width - end - 90.0]
}

fn bent(b: &mut Batch, map: &Map, x: f32) {
    let (steel, low) = (srgb(0.23, 0.2, 0.185), RAIL - 46.0);
    let g = map.ground_height(x) - 6.0;
    let h = low - g;
    if h < 8.0 {
        return;
    }
    let wide = 5.0 + h * 0.11;
    let leg = |side: f32, y: f32| Vec2::new(x + side * (7.0 + (wide - 5.0) * (low - y) / h), y);
    let rows = (h / 48.0).round().max(1.0) as usize;
    for k in 0..rows {
        let (y0, y1) = (g + h * k as f32 / rows as f32, g + h * (k + 1) as f32 / rows as f32);
        b.bar(leg(-1.0, y0), leg(1.0, y1), 2.0, tone(steel, 0.6));
        b.bar(leg(1.0, y0), leg(-1.0, y1), 2.0, tone(steel, 0.7));
        b.bar(leg(-1.0, y1), leg(1.0, y1), 3.0, steel);
    }
    for side in [-1.0, 1.0] {
        b.bar(leg(side, g), leg(side, low), 6.0, steel);
    }
    let foot = srgb(0.36, 0.35, 0.33);
    b.prop(Vec2::new(x, g + 8.0), Vec2::new(wide * 2.0 + 26.0, 20.0), 0.0, foot);
}

/// One half of a bay in its own space, hinged at `hinge` and running toward `dir`. `torn` leaves its end ragged.
fn span(b: &mut Batch, hinge: Vec2, dir: Vec2, long: f32, torn: bool) {
    let (steel, rust) = (srgb(0.25, 0.215, 0.195), srgb(0.34, 0.215, 0.15));
    let up = if dir.x >= 0.0 { dir.perp() } else { -dir.perp() };
    let at = |x: f32, y: f32| hinge + dir * x + up * y;
    let quad = |b: &mut Batch, x0: f32, y0: f32, x1: f32, y1: f32, low: Vec4, high: Vec4| b.quad([at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)], [[0.5, 0.5]; 4], [low, low, high, high]);
    let end = |k: usize| if torn { long - [0.0, 17.0, 6.0][k] } else { long };
    // Lattice girder.
    let n = (long / 29.5).round().max(1.0);
    for k in 0..n as usize {
        let (x0, x1) = (long * k as f32 / n, long * (k + 1) as f32 / n);
        let (a, c) = if k % 2 == 0 { (-43.0, -13.0) } else { (-13.0, -43.0) };
        b.bar(at(x0, a), at(x1, c), 3.2, tone(steel, 0.75));
        b.bar(at(x1, -43.0), at(x1, -13.0), 2.6, tone(steel, 0.65));
    }
    quad(b, 0.0, -48.0, end(1), -41.0, tone(steel, 0.5), tone(steel, 1.1));
    quad(b, 0.0, -18.0, end(2), -10.0, tone(steel, 0.55), tone(rust, 1.0));
    for k in 0..(long / 14.75) as usize {
        let x = (k as f32 + 0.5) * 14.75;
        quad(b, x - 4.5, -10.0, x + 4.5, -4.5, srgb(0.11, 0.085, 0.07), srgb(0.27, 0.21, 0.165));
    }
    quad(b, 0.0, -4.5, end(0), -1.0, srgb(0.2, 0.15, 0.12), srgb(0.3, 0.25, 0.22));
    quad(b, 0.0, -1.2, end(0), 0.4, srgb(0.55, 0.55, 0.57), srgb(0.75, 0.75, 0.78));
}

fn trestle(b: &mut Batch, map: &Map, yard: &Yard, now: f32, near: &impl Fn(f32, f32) -> bool) {
    for (i, (d, fell)) in map.decks.iter().filter(|d| d.y == RAIL).zip(&yard.fell).enumerate().filter(|(_, (d, _))| near((d.a + d.b) * 0.5, 320.0)) {
        if i == 0 {
            bent(b, map, d.a);
        }
        bent(b, map, d.b);
        let half = (d.b - d.a) * 0.5;
        // Hit girders buckle before they give way. The halves of a fallen bay hang from its two bents.
        let bend = (1.0 - d.hp / kickback_sim::decks::TRESTLE_HP).clamp(0.0, 1.0) * 0.07;
        let drop = fell.map_or(bend, |t| {
            let age = (now - t).max(0.0);
            let swing = 1.8 * age * age;
            if swing < 1.28 { bend + swing } else { 1.28 + 0.12 * (-(age - 0.84) * 2.2).exp() * ((age - 0.84) * 7.0).sin() }
        });
        let torn = d.down || drop > 0.04;
        span(b, Vec2::new(d.a, d.y), Vec2::from_angle(-drop), half, torn);
        let other = Vec2::from_angle(-drop * if d.down { 0.94 } else { 1.0 });
        span(b, Vec2::new(d.b, d.y), Vec2::new(-other.x, other.y), half, torn);
    }
    let (portal, end) = (map.track.unwrap().0, map.decks[0].a);
    // Ballast from the tunnel to the first bay.
    for (x0, x1) in [(portal - 40.0, end), (map.width - end, map.width - portal + 40.0)] {
        if near((x0 + x1) * 0.5, 200.0) {
            b.rect(Vec2::new(x0, RAIL - 60.0), Vec2::new(x1, RAIL - 4.0), srgb(0.2, 0.19, 0.18), srgb(0.34, 0.32, 0.3));
            b.rect(Vec2::new(x0, RAIL - 1.2), Vec2::new(x1, RAIL + 0.4), srgb(0.55, 0.55, 0.57), srgb(0.75, 0.75, 0.78));
        }
    }
}

/// The concrete mouth of a tunnel, in front of the train.
fn portal(b: &mut Batch, x: f32, out: f32) {
    let c = srgb(0.42, 0.4, 0.365);
    let mut p = Pen { batch: b, at: Vec2::new(x, RAIL), rot: Vec2::X, side: out };
    p.face([(-430.0, -80.0), (2.0, -80.0), (2.0, 186.0), (-430.0, 186.0)], tone(c, 0.5), tone(c, 0.95));
    // Courses of big blocks, and streaks of soot over the opening.
    for row in 0..11 {
        let y = -80.0 + row as f32 * 24.2;
        p.face([(-430.0, y), (0.0, y), (0.0, y + 1.6), (-430.0, y + 1.6)], tone(c, 0.38), tone(c, 0.38));
        for k in 0..9 {
            let x = -14.0 - k as f32 * 48.0 - if row % 2 == 0 { 24.0 } else { 0.0 };
            p.face([(x, y), (x + 1.6, y), (x + 1.6, y + 24.2), (x, y + 24.2)], tone(c, 0.42), tone(c, 0.42));
        }
    }
    for k in 0..6 {
        let (x, h) = (-6.0 - k as f32 * 11.0, 60.0 - k as f32 * 8.0);
        let soot = Vec4::new(0.01, 0.01, 0.01, 0.5 - k as f32 * 0.07);
        p.face([(x - 11.0, 150.0 - h * 0.2), (x, 150.0 - h * 0.2), (x, 150.0 + h * 0.6), (x - 11.0, 150.0 + h * 0.6)], soot, soot.with_w(0.0));
    }
    // The frame of the opening stands out, with a coping on top.
    p.plate(-12.0, -80.0, 8.0, 172.0, tone(c, 0.92));
    p.plate(-436.0, 184.0, 12.0, 197.0, tone(c, 1.15));
    hazard(&mut p, -11.0, 2.0, 7.0, 60.0);
}

/// Boards, lamps and rails that belong to no fight: a long engine shed, tanks and masts behind the trestle.
fn yard_back(b: &mut Batch, map: &Map, near: &impl Fn(f32, f32) -> bool, night: f32, lamps: &mut Vec<Vec2>) {
    let mid = map.width * 0.5;
    let (brick, trim) = (srgb(0.27, 0.165, 0.13), srgb(0.36, 0.31, 0.27));
    let g = map.fobs[2].y - 6.0;
    // The engine shed: arched windows, a door for each track and a saw-tooth roof.
    for k in -4..4 {
        let x0 = mid + k as f32 * 236.0;
        if !near(x0 + 118.0, 180.0) {
            continue;
        }
        let x1 = x0 + 236.0;
        b.rect(Vec2::new(x0, g), Vec2::new(x1, g + 262.0), tone(brick, 0.42), tone(brick, 0.72));
        for row in 0..13 {
            let y = g + row as f32 * 20.0;
            b.rect(Vec2::new(x0, y), Vec2::new(x1, y + 1.2), tone(brick, 0.4), tone(brick, 0.4));
        }
        // Glass teeth that look north.
        for tooth in 0..2 {
            let a = x0 + tooth as f32 * 118.0;
            let glass = srgb(0.3, 0.36, 0.4);
            b.quad([Vec2::new(a, g + 262.0), Vec2::new(a + 118.0, g + 262.0), Vec2::new(a + 118.0, g + 268.0), Vec2::new(a + 14.0, g + 322.0)], [[0.5, 0.5]; 4], [tone(dark(), 0.8), tone(dark(), 0.8), tone(dark(), 1.6), tone(dark(), 2.1)]);
            for m in 0..4 {
                let t = m as f32 / 4.0;
                let (p, q) = (Vec2::new(a + 1.0 + 13.0 * t, g + 264.0 + 56.0 * t), Vec2::new(a + 1.0 + 13.0 * (t + 0.22), g + 264.0 + 56.0 * (t + 0.22)));
                b.bar(p, q, 4.0, tone(glass, 0.9));
            }
        }
        b.prop(Vec2::new(x0, g + 131.0), Vec2::new(16.0, 262.0), 0.0, tone(brick, 0.85));
        b.prop(Vec2::new(x0 + 118.0, g + 256.0), Vec2::new(238.0, 9.0), 0.0, trim);
        let door = k % 2 == 0;
        let lit = (k * 7 + 3) % 5 != 0;
        for w in 0..if door { 1 } else { 3 } {
            let (cx, half, low, high) = if door { (x0 + 118.0, 56.0, 0.0, 150.0) } else { (x0 + 52.0 + w as f32 * 66.0, 19.0, 74.0, 160.0) };
            let glass = if lit { Vec4::new(0.95, 0.56, 0.22, 1.0) * (0.12 + 0.55 * night) } else { srgb(0.13, 0.15, 0.17) }.with_w(1.0);
            let inner = if door { tone(dark(), 0.45) } else { glass };
            b.rect(Vec2::new(cx - half - 5.0, g + low), Vec2::new(cx + half + 5.0, g + high), tone(trim, 0.5), tone(trim, 0.8));
            b.rect(Vec2::new(cx - half, g + low), Vec2::new(cx + half, g + high), inner, inner);
            // The arch over it.
            for s in 0..6 {
                let [a0, a1] = [s, s + 1].map(|s| Vec2::from_angle(s as f32 / 6.0 * std::f32::consts::PI));
                let c = Vec2::new(cx, g + high);
                let flat = Vec2::new(1.0, 0.55);
                b.quad([c, c + a0 * (half + 5.0) * flat, c + a1 * (half + 5.0) * flat, c], [[0.5, 0.5]; 4], [tone(trim, 0.75); 4]);
                b.quad([c, c + a0 * half * flat, c + a1 * half * flat, c], [[0.5, 0.5]; 4], [inner; 4]);
            }
            if door {
                // A locomotive waits in the dark behind the door, with its lamps on.
                b.rect(Vec2::new(cx - 34.0, g + 10.0), Vec2::new(cx + 34.0, g + 104.0), tone(armor(), 0.16), tone(armor(), 0.34));
                b.rect(Vec2::new(cx - 40.0, g + 10.0), Vec2::new(cx + 40.0, g + 26.0), srgb(0.2, 0.06, 0.04), srgb(0.32, 0.1, 0.06));
                for side in [-24.0, 24.0] {
                    b.solid(Vec2::new(cx + side, g + 40.0), Vec2::splat(6.0), 0.0, Vec4::new(1.3, 1.0, 0.55, 1.0));
                }
            } else {
                for m in 1..4 {
                    let y = g + low + (high - low) * m as f32 / 4.0;
                    b.rect(Vec2::new(cx - half, y), Vec2::new(cx + half, y + 2.0), tone(dark(), 0.7), tone(dark(), 0.7));
                }
                b.rect(Vec2::new(cx - 1.0, g + low), Vec2::new(cx + 1.0, g + high + 10.0), tone(dark(), 0.7), tone(dark(), 0.7));
            }
        }
    }
    for side in [-1.0, 1.0] {
        // The water tower.
        let x = mid + side * 1210.0;
        if near(x, 160.0) {
            let g = map.ground_height(x) - 6.0;
            let steel = srgb(0.22, 0.2, 0.19);
            for (a, c) in [(-52.0, -34.0), (52.0, 34.0), (-18.0, -12.0), (18.0, 12.0)] {
                b.bar(Vec2::new(x + a, g), Vec2::new(x + c, g + 262.0), 7.0, steel);
            }
            for k in 0..4 {
                let (y, w) = (g + 20.0 + k as f32 * 60.0, 50.0 - k as f32 * 4.0);
                b.bar(Vec2::new(x - w, y), Vec2::new(x + w - 3.0, y + 60.0), 2.4, tone(steel, 0.7));
                b.bar(Vec2::new(x + w, y), Vec2::new(x - w + 3.0, y + 60.0), 2.4, tone(steel, 0.7));
            }
            let tank = srgb(0.33, 0.22, 0.17);
            for (x0, x1, lo, hi) in [(-62.0, -30.0, 0.42, 0.8), (-30.0, 14.0, 0.8, 1.15), (14.0, 62.0, 1.15, 0.5)] {
                let (l, h) = (tone(tank, lo), tone(tank, hi));
                b.quad([Vec2::new(x + x0, g + 262.0), Vec2::new(x + x1, g + 262.0), Vec2::new(x + x1, g + 372.0), Vec2::new(x + x0, g + 372.0)], [[0.5, 0.5]; 4], [l, h, h, l]);
            }
            for y in [262.0, 296.0, 334.0, 368.0] {
                b.rect(Vec2::new(x - 64.0, g + y), Vec2::new(x + 64.0, g + y + 4.0), tone(tank, 0.4), tone(tank, 1.4));
            }
            b.quad([Vec2::new(x - 68.0, g + 372.0), Vec2::new(x + 68.0, g + 372.0), Vec2::new(x + 6.0, g + 404.0), Vec2::new(x - 6.0, g + 404.0)], [[0.5, 0.5]; 4], [tone(dark(), 0.8), tone(dark(), 1.4), tone(dark(), 2.2), tone(dark(), 1.6)]);
            b.bar(Vec2::new(x + 30.0, g + 262.0), Vec2::new(x + 30.0, g + 120.0), 5.0, tone(steel, 1.2));
        }
        // The signal box on stilts, with lit windows all round.
        let x = mid + side * 1560.0;
        if near(x, 160.0) {
            let g = map.ground_height(x) - 20.0;
            let wood = srgb(0.29, 0.24, 0.17);
            b.rect(Vec2::new(x - 58.0, g), Vec2::new(x + 58.0, g + 196.0), tone(brick, 0.5), tone(brick, 0.85));
            b.prop(Vec2::new(x, g + 200.0), Vec2::new(146.0, 9.0), 0.0, tone(wood, 0.7));
            b.rect(Vec2::new(x - 66.0, g + 204.0), Vec2::new(x + 66.0, g + 280.0), tone(wood, 0.6), tone(wood, 0.9));
            for k in 0..5 {
                let cx = x - 50.0 + k as f32 * 25.0;
                let glass = (Vec4::new(1.0, 0.72, 0.36, 1.0) * (0.25 + 0.6 * night)).with_w(1.0);
                b.rect(Vec2::new(cx - 10.0, g + 226.0), Vec2::new(cx + 10.0, g + 266.0), tone(glass, 0.8), glass);
                b.rect(Vec2::new(cx - 10.0, g + 245.0), Vec2::new(cx + 10.0, g + 246.6), dark(), dark());
            }
            b.quad([Vec2::new(x - 84.0, g + 280.0), Vec2::new(x + 84.0, g + 280.0), Vec2::new(x + 54.0, g + 312.0), Vec2::new(x - 54.0, g + 312.0)], [[0.5, 0.5]; 4], [tone(dark(), 0.9), tone(dark(), 0.9), tone(dark(), 2.0), tone(dark(), 2.0)]);
        }
        // Light masts over the yard.
        for x in [mid + side * 640.0, mid + side * 1370.0] {
            let g = map.ground_height(x) - 6.0;
            lamps.push(Vec2::new(x, g + 452.0));
            if near(x, 80.0) {
                let steel = srgb(0.2, 0.205, 0.215);
                for (s, w) in [(-1.0, 3.4), (1.0, 3.4)] {
                    b.bar(Vec2::new(x + s * 13.0, g), Vec2::new(x + s * 5.0, g + 450.0), w, steel);
                }
                for k in 0..14 {
                    let (y, w) = (g + k as f32 * 32.0, 12.6 - k as f32 * 0.55);
                    let s = if k % 2 == 0 { 1.0 } else { -1.0 };
                    b.bar(Vec2::new(x - s * w, y), Vec2::new(x + s * w, y + 32.0), 1.6, tone(steel, 0.7));
                }
                b.prop(Vec2::new(x, g + 454.0), Vec2::new(74.0, 7.0), 0.0, steel);
                for k in -2..=2 {
                    b.prop(Vec2::new(x + k as f32 * 15.0, g + 445.0), Vec2::new(11.0, 11.0), 0.0, tone(steel, 0.8));
                }
            }
        }
    }
    // Rails of the sidings, on sleepers, along the floor of the yard.
    let (x0, x1) = (mid - 1330.0, mid + 1330.0);
    let mut x = x0;
    while x < x1 {
        if near(x, 60.0) {
            let (g0, g1) = (map.ground_height(x), map.ground_height(x + 20.0));
            b.quad([Vec2::new(x + 4.0, g0 - 4.0), Vec2::new(x + 15.0, g0 - 4.0), Vec2::new(x + 15.0, g1 + 2.6), Vec2::new(x + 4.0, g0 + 2.6)], [[0.5, 0.5]; 4], [srgb(0.13, 0.1, 0.08), srgb(0.13, 0.1, 0.08), srgb(0.27, 0.21, 0.16), srgb(0.27, 0.21, 0.16)]);
            b.quad([Vec2::new(x, g0 + 2.4), Vec2::new(x + 20.2, g1 + 2.4), Vec2::new(x + 20.2, g1 + 6.6), Vec2::new(x, g0 + 6.6)], [[0.5, 0.5]; 4], [srgb(0.25, 0.17, 0.13), srgb(0.25, 0.17, 0.13), srgb(0.62, 0.6, 0.6), srgb(0.62, 0.6, 0.6)]);
        }
        x += 20.0;
    }
}

fn gun(b: &mut Batch, at: Vec2, rot: Vec2, out: f32, manned: bool) {
    let mut p = Pen { batch: b, at, rot, side: out };
    let steel = srgb(0.24, 0.245, 0.25);
    p.plate(-9.0, 0.0, 9.0, 5.0, tone(steel, 0.8));
    p.line((0.0, 4.0), (0.0, 26.0), 5.0, steel);
    if manned {
        return;
    }
    p.plate(-15.0, 25.0, 9.0, 34.0, steel);
    for y in [27.5, 30.0, 32.5] {
        p.line((9.0, y), (38.0, y), 1.6, tone(steel, 0.55));
    }
    p.plate(20.0, 25.5, 22.0, 34.5, tone(steel, 1.2));
    p.face([(8.0, 20.0), (12.0, 20.0), (9.0, 44.0), (5.0, 44.0)], tone(armor(), 0.7), tone(armor(), 1.3));
}

/// Sparks under braking wheels and on the nose of a wreck, red in the air for a moment.
fn sparks(b: &mut Batch, at: Vec2, dir: f32, much: f32) {
    for _ in 0..(much * 6.0) as usize {
        let way = Vec2::new(dir * (0.4 + fastrand::f32()), 0.25 + 0.7 * fastrand::f32()).normalize();
        let from = at + way * fastrand::f32() * 26.0;
        let c = Vec4::new(6.0, 2.6 + fastrand::f32() * 1.6, 0.7, 0.9);
        b.streak(from + way * (5.0 + 16.0 * fastrand::f32()), from, 1.1, c, c.with_w(0.0));
    }
}

fn draw(
    sim: Res<Sim>,
    time: Res<Time>,
    fixed: Res<Time<Fixed>>,
    daylight: Res<Daylight>,
    yard: Res<Yard>,
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    layers: Query<(&Layer, &Mesh2d)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut lights: MessageWriter<LightFlash>,
    mut shows: Local<bool>,
) {
    let map = &sim.0.map;
    let here = Place::of(map.seed) == Place::Yard && map.track.is_some();
    if !here && !*shows {
        return;
    }
    *shows = here;
    let [mut back, mut track, mut glow, mut smoke] = std::array::from_fn(|_| Batch::default());
    if let (true, Some(train), Projection::Orthographic(o)) = (here, &sim.0.train, camera.1) {
        let (center, half) = (camera.0.translation.x, o.area.width() * 0.5);
        let near = |x: f32, reach: f32| (x - center).abs() < half + reach;
        let now = time.elapsed_secs();
        let night = 1.0 - daylight.day;
        let mut masts = Vec::new();
        yard_back(&mut back, map, &near, night, &mut masts);
        for at in masts.into_iter().filter(|p| near(p.x, 500.0)) {
            for k in -2..=2 {
                let bulb = at + Vec2::new(k as f32 * 15.0, -8.0);
                glow.sprite(bulb, 13.0, Vec4::new(4.2, 4.0, 3.3, 0.9 * night));
            }
            glow.sprite(at, 150.0, Vec4::new(0.5, 0.52, 0.45, 0.1 * night));
            if night > 0.05 {
                lights.write(LightFlash { pos: at, color: LinearRgba::rgb(0.95, 0.96, 0.84) * 3.0 * night, radius: 900.0, life: 0.0, cone: Vec2::new(-std::f32::consts::FRAC_PI_2, 0.75) });
            }
        }
        for w in map.parked.iter().filter(|w| near(w.foot.x, 220.0)) {
            car(&mut Pen { batch: &mut track, at: w.foot, rot: Vec2::X, side: w.out }, w.kind, 0.0, 0.0);
        }
        trestle(&mut track, map, &yard, now, &near);
        lamps(&mut track, &mut glow, &mut lights, map, train, now, night, &near);
        let seen = shown(train, fixed.overstep_fraction());
        if let Some(r) = seen.ride() {
            let poses = train::poses(map, &seen);
            draw_train(&mut track, &mut glow, &mut lights, &sim.0, &seen, &r, &poses, night, &near);
        }
        let (a, b) = map.track.unwrap();
        for (x, out) in [(a, 1.0), (b, -1.0)] {
            if near(x, 460.0) {
                portal(&mut track, x, out);
            }
        }
        for p in &yard.puffs {
            let k = p.age / 2.6;
            let c = Vec3::new(0.105, 0.1, 0.1) * p.shade * (0.45 + 0.9 * daylight.day);
            smoke.sprite(p.pos, p.size, c.extend(0.5 * (1.0 - k) * (p.age * 6.0).min(1.0)));
        }
    }
    let mut batches = [(Layer::Back, back), (Layer::Track, track), (Layer::Glow, glow), (Layer::Smoke, smoke)].map(|(l, b)| (l, Some(b)));
    for (layer, mesh) in &layers {
        if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
            batches.iter_mut().find(|(l, _)| l == layer).and_then(|(_, b)| b.take()).unwrap().write(&mut mesh);
        }
    }
}

/// Two red lamps that take turns while a train is near, else one white lamp that burns low.
#[allow(clippy::too_many_arguments)]
fn lamps(b: &mut Batch, glow: &mut Batch, lights: &mut MessageWriter<LightFlash>, map: &Map, train: &Train, now: f32, night: f32, near: &impl Fn(f32, f32) -> bool) {
    let warns = train.warns();
    for x in signals(map).into_iter().filter(|&x| near(x, 400.0)) {
        let mut p = Pen { batch: b, at: Vec2::new(x, RAIL), rot: Vec2::X, side: 1.0 };
        // Taller than the train, so its lamps show over the roofs.
        p.line((0.0, -12.0), (0.0, 196.0), 5.0, srgb(0.3, 0.3, 0.31));
        for k in 0..10 {
            let y = 4.0 + k as f32 * 18.0;
            p.face([(-2.5, y), (2.5, y), (2.5, y + 9.0), (-2.5, y + 9.0)], srgb(0.62, 0.62, 0.6), srgb(0.75, 0.75, 0.72));
        }
        p.plate(-24.0, 178.0, 24.0, 200.0, dark());
        for (k, side) in [-13.0, 13.0].into_iter().enumerate() {
            let on = warns && ((now * 2.2) as usize % 2 == k);
            let c = if on { Vec4::new(1.3 + 3.2 * night, 0.07 + 0.18 * night, 0.04 + 0.08 * night, 1.0) } else { srgb(0.24, 0.04, 0.03) };
            p.batch.sprite(Vec2::new(x + side, RAIL + LAMP), 19.0, dark());
            p.batch.solid(Vec2::new(x + side, RAIL + LAMP), Vec2::splat(9.5), 0.785, c);
            if on {
                let at = Vec2::new(x + side, RAIL + LAMP);
                glow.sprite(at, 44.0, Vec4::new(2.4, 0.22, 0.09, 0.5));
                glow.sprite(at, 130.0, Vec4::new(0.8, 0.05, 0.02, 0.14));
                lights.write(LightFlash { pos: at, color: LinearRgba::rgb(2.2, 0.16, 0.08), radius: 340.0, life: 0.0, cone: Vec2::ZERO });
            }
        }
        // The arm: down and white while the line is clear, up across the track when it is not.
        let lift = if warns { 0.0 } else { -0.95 };
        let tip = Vec2::from_angle(lift) * 44.0;
        p.line((3.0, 166.0), (3.0 + tip.x, 166.0 + tip.y), 7.0, if warns { srgb(0.72, 0.14, 0.09) } else { srgb(0.7, 0.68, 0.62) });
        if !warns {
            p.batch.solid(Vec2::new(x, RAIL + LAMP), Vec2::splat(5.0), 0.785, Vec4::new(0.8, 1.6, 1.0, 1.0));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_train(b: &mut Batch, glow: &mut Batch, lights: &mut MessageWriter<LightFlash>, world: &kickback_sim::World, train: &Train, r: &Ride, poses: &[Option<(Vec2, f32)>; CARS], night: f32, near: &impl Fn(f32, f32) -> bool) {
    let roll = -r.x / 14.0;
    let dead = train.wreck.is_some();
    let lamp = if dead { 0.0 } else { night };
    let mut roof_lamps = 0;
    for (c, pose) in poses.iter().enumerate() {
        let Some((at, angle)) = *pose else { continue };
        if !near(at.x, 260.0) {
            continue;
        }
        let (rot, out) = (Vec2::from_angle(angle), if c < CARS / 2 { -1.0 } else { 1.0 });
        let kind = train::kind(c);
        // The car rocks a little on its springs, but not the floor that soldiers stand on.
        car(&mut Pen { batch: b, at, rot, side: out }, kind, roll * out, lamp);
        if c + 1 < CARS && !dead {
            Pen { batch: b, at, rot, side: 1.0 }.line((HALF - 5.0, 17.0), (HALF + 5.0, 17.0), 5.0, dark());
        }
        if kind == CarKind::Gun {
            let k = kickback_sim::emplacements::COUNT + if c == 0 { 0 } else { 1 };
            let manned = world.soldiers.iter().any(|s| s.alive && s.mount.as_ref().is_some_and(|m| m.at as usize == k));
            gun(b, at + rot.rotate(Vec2::new(GUN_X * out, FLOOR)), rot, out, manned);
        }
        if kind == CarKind::Troop && lamp > 0.05 {
            for x in [-66.0, 66.0] {
                let bulb = at + rot.rotate(Vec2::new(x, 120.0));
                glow.sprite(bulb, 64.0, Vec4::new(1.4, 0.85, 0.35, 0.3 * lamp));
                roof_lamps += 1;
                if roof_lamps <= 4 {
                    lights.write(LightFlash { pos: bulb, color: LinearRgba::rgb(1.0, 0.66, 0.34) * 1.5 * lamp, radius: 230.0, life: 0.0, cone: Vec2::ZERO });
                }
            }
        }
        // Brakes: the wheels lock and burn.
        if r.speed > 20.0 && (dead || (r.x * r.dir < 0.0 && r.speed < 329.0)) {
            for x in [-94.0, 94.0] {
                sparks(glow, at + rot.rotate(Vec2::new(x, 2.0)), -r.dir, 0.5);
            }
            lights.write(LightFlash { pos: at, color: LinearRgba::rgb(2.4, 1.0, 0.3), radius: 200.0, life: 0.0, cone: Vec2::ZERO });
        }
    }
    // The headlamps at the front, and red tail lamps behind.
    let mid = world.map.width * 0.5;
    let (front, tail) = if r.dir > 0.0 { (CARS - 1, 0) } else { (0, CARS - 1) };
    if let Some((at, angle)) = poses[front].filter(|_| !dead)
        && near(at.x, 1200.0)
        && world.map.on_track(mid + r.x + r.dir * NOSE)
    {
        let head = at + Vec2::from_angle(angle).rotate(Vec2::new(r.dir * (HALF + 2.0), 44.0));
        let way = if r.dir > 0.0 { 0.0 } else { std::f32::consts::PI };
        let power = 0.35 + 0.65 * night;
        glow.sprite(head, 30.0, Vec4::new(6.0, 5.4, 4.0, 1.0));
        glow.sprite(head, 130.0, Vec4::new(0.9, 0.78, 0.5, 0.25 * power));
        let far = head + Vec2::new(r.dir * 760.0, -36.0);
        // The beam is brightest along the middle and fades to its edges.
        let c = Vec4::new(1.0, 0.88, 0.6, 0.3 * power);
        for edge in [150.0, -150.0] {
            for k in 0..6 {
                let at = |k: f32| (head.lerp(far, k / 6.0), head.lerp(far + Vec2::Y * edge, k / 6.0), c.with_w(c.w * (1.0 - k / 6.0).powf(1.5)));
                let ((m0, e0, c0), (m1, e1, c1)) = (at(k as f32), at(k as f32 + 1.0));
                glow.quad([m0, m1, e1, e0], [[0.5, 0.5]; 4], [c0, c1, c1.with_w(0.0), c0.with_w(0.0)]);
            }
        }
        lights.write(LightFlash { pos: head, color: LinearRgba::rgb(1.0, 0.9, 0.68) * 5.5 * power, radius: 1250.0, life: 0.0, cone: Vec2::new(way, 0.17) });
    }
    if let Some((at, _)) = poses[tail].filter(|_| !dead)
        && near(at.x, 300.0)
        && world.map.on_track(mid + r.x - r.dir * NOSE)
    {
        let lamp = at + Vec2::new(-r.dir * (HALF + 1.0), 27.0);
        b.solid(lamp, Vec2::splat(6.0), 0.785, Vec4::new(3.0, 0.15, 0.08, 1.0));
        glow.sprite(lamp, 60.0, Vec4::new(2.2, 0.15, 0.06, 0.5));
    }
}

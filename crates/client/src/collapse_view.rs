//! Houses and chimneys on their way down. The sim says which rooms sag and fall and where the rubble lies then. This
//! module bends the rooms that sag, and lets the pieces tumble until they burst. The pieces hurt nobody.

use std::{collections::HashSet, f32::consts::PI};

use bevy::prelude::*;
use kickback_sim::{Event, collapse::{Fallen, SAG_SECONDS, Stack, Stage, tilt}, map::{Building, Map, Part, Platform}};

use crate::{
    LocalPlayer, Noise, NoiseKind, Scatter, ScatterKind, Sim, SimEvent,
    camera::{MainCamera, Shake},
    terrain::{BATTERED, BRICK, Loose, LooseBack, LooseFront, back_of, blasts, block_tag, torn},
};

const GRAVITY: f32 = 900.0;
const MAX_BODIES: usize = 460;
/// A piece that lands faster than this bursts.
const BURST: f32 = 190.0;
/// Seconds a piece lies there before it is one with the heap.
const LINGER: f32 = 5.0;
/// Height of one part of a tall chimney.
const PART: f32 = 42.0;

pub struct CollapseViewPlugin;

impl Plugin for CollapseViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Falling>().add_systems(Update, (watch, tremble, tumble, draw).chain());
    }
}

#[derive(Clone, Copy)]
enum Look {
    /// Masonry with this tag for the terrain shader.
    Block(f32),
    /// Inner wall of the house with this lower left corner.
    Wall(Vec2),
}

/// A piece of a house in the air or on the ground.
struct Body {
    /// Its outline and its middle where it was built.
    points: Vec<Vec2>,
    mid: Vec2,
    look: Look,
    pos: Vec2,
    vel: Vec2,
    angle: f32,
    spin: f32,
    /// From its middle to its lowest side.
    half: f32,
    /// Seconds until it lets go.
    wait: f32,
    whole: bool,
    /// Seconds since it came to rest.
    still: Option<f32>,
}

/// Rooms over each other that are about to come down.
struct Sag {
    root: u16,
    rooms: Vec<u16>,
    age: f32,
    /// What is left of their back wall.
    back: Vec<[Vec2; 4]>,
    cracks: Vec<[Vec2; 2]>,
    /// Edges its blocks share, so the wall still reads as one piece.
    seams: HashSet<[u32; 4]>,
}

/// A tall chimney that leans or falls, and since when.
struct Lean {
    stack: usize,
    stage: Stage,
    age: f32,
}

#[derive(Resource, Default)]
pub struct Falling {
    map: Option<(u64, u32)>,
    falls: usize,
    sags: Vec<Sag>,
    leans: Vec<Lean>,
    bodies: Vec<Body>,
    later: Vec<(f32, Scatter)>,
}

fn rand(lo: f32, hi: f32) -> f32 {
    lo + fastrand::f32() * (hi - lo)
}

fn edge(a: Vec2, b: Vec2) -> [u32; 4] {
    [a.x, a.y, b.x, b.y].map(f32::to_bits)
}

fn house<'a>(map: &'a Map, room: u16) -> &'a Building {
    &map.buildings[map.structure.rooms[room as usize].building as usize]
}

/// 1 for the rooms at the right end of a house, -1 at the left end, 0 in the middle.
fn outer(map: &Map, room: u16) -> f32 {
    let r = &map.structure.rooms[room as usize];
    match r.bay {
        0 => -1.0,
        b if b + 1 == house(map, room).bays => 1.0,
        _ => 0.0,
    }
}

impl Sag {
    /// Where a spot of the sagging rooms is now.
    fn place(&self, map: &Map, q: Vec2, t: f32) -> Vec2 {
        let r = &map.structure.rooms[self.root as usize];
        let k = (self.age / SAG_SECONDS).min(1.4);
        let give = k * k;
        let out = outer(map, self.root);
        let u = ((q.x - r.min.x) / (r.max.x - r.min.x)).clamp(-0.1, 1.1);
        // The outer end hangs, a room in the middle has a belly.
        let hang = if out > 0.0 { u } else if out < 0.0 { 1.0 - u } else { (u * PI).sin().max(0.0) };
        let up = ((q.y - r.min.y) / (r.max.y - r.min.y)).max(0.0);
        let low = up.min(1.0);
        let shiver = give * (0.5 * (t * 53.0 + q.y * 0.31).sin() + 0.4 * (t * 71.0 + q.x * 0.17).sin());
        let bulge = out * give * hang * (11.0 * (low * PI).sin() + 2.2 * (up - 1.0).max(0.0));
        q + Vec2::new(bulge + shiver, -13.0 * give * hang * low * low)
    }
}

impl Falling {
    pub fn sags(&self, room: u16) -> bool {
        self.sags.iter().any(|g| g.rooms.contains(&room))
    }

    /// Where a spot in a room is now, when the room sags.
    pub fn moved(&self, map: &Map, room: u16, q: Vec2, t: f32) -> Vec2 {
        self.sags.iter().find(|g| g.rooms.contains(&room)).map_or(q, |g| g.place(map, q, t))
    }
}

/// Cracks that run through the sagging rooms, short steps first to last.
fn cracks(map: &Map, rooms: &[u16]) -> Vec<[Vec2; 2]> {
    let mut lines = Vec::new();
    let mut rng = fastrand::Rng::with_seed(rooms[0] as u64 + map.seed);
    for &i in rooms {
        let r = &map.structure.rooms[i as usize];
        for _ in 0..4 {
            let mut at = r.min + (r.max - r.min) * Vec2::new(rng.f32(), if rng.bool() { 1.05 } else { 0.0 });
            let mut angle = if at.y > r.min.y + 10.0 { -PI * 0.5 } else { PI * 0.5 } + (rng.f32() - 0.5) * 1.6;
            for _ in 0..7 + rng.usize(..9) {
                angle += (rng.f32() - 0.5) * 1.5;
                let to = at + Vec2::from_angle(angle) * (5.0 + 9.0 * rng.f32());
                lines.push([at, to]);
                at = to;
            }
        }
    }
    lines
}

/// Notices what started to sag, to lean and to fall since the last frame.
fn watch(sim: Res<Sim>, me: Res<LocalPlayer>, time: Res<Time>, mut f: ResMut<Falling>, mut scatter: MessageWriter<Scatter>, mut noise: MessageWriter<Noise>, mut shake: ResMut<Shake>) {
    let map = &sim.0.map;
    let key = (map.seed, map.revision);
    let f = &mut *f;
    if f.map == Some(key) {
        return;
    }
    let s = &map.structure;
    if f.map.is_none_or(|(seed, revision)| seed != map.seed || revision > map.revision) {
        *f = Falling { falls: s.falls.len(), ..default() };
    }
    f.map = Some(key);
    let ear = sim.0.soldier(me.0).map(|s| s.pos);
    let mut rumble = |at: Vec2, power: f32| {
        if let Some(p) = ear {
            shake.trauma += power * (1.0 - p.distance(at) / 2200.0).max(0.0);
        }
    };
    let t = time.elapsed_secs();
    for fall in &s.falls[f.falls..] {
        match fall.what {
            Fallen::Rooms(root) => {
                let rooms: Vec<u16> = map.column(root).collect();
                let sag = f.sags.iter().position(|g| rooms.contains(&g.root) || g.rooms.contains(&root)).map(|i| f.sags.swap_remove(i));
                let sag = sag.unwrap_or(Sag { root, rooms: rooms.clone(), age: SAG_SECONDS, back: Vec::new(), cracks: Vec::new(), seams: HashSet::new() });
                bring_down(map, &fall.pieces, &rooms, &sag, t, &mut f.bodies);
                let (r, top) = (&s.rooms[root as usize], s.rooms[*rooms.last().unwrap() as usize].max.y);
                let mid = Vec2::new((r.min.x + r.max.x) * 0.5, r.min.y + 40.0);
                noise.write(Noise { kind: NoiseKind::Fall, pos: mid, volume: 0.75 + 0.1 * rooms.len() as f32 });
                rumble(mid, 0.35 + 0.12 * rooms.len() as f32);
                let dust = |min: Vec2, max: Vec2, kind: ScatterKind| Scatter { kind, min, max, push: Vec2::new(outer(map, root) * 60.0, 0.0) };
                for &i in &rooms {
                    let r = &s.rooms[i as usize];
                    scatter.write(dust(r.min, r.max, ScatterKind::Dust));
                }
                f.later.push((0.42, dust(Vec2::new(r.min.x - 20.0, r.min.y), Vec2::new(r.max.x + 20.0, top), ScatterKind::Wave)));
            }
            Fallen::Stack(i) => {
                let s = &s.stacks[i as usize];
                // The one on a roof goes over in one piece, a tall one leans over part by part.
                for p in &fall.pieces {
                    f.bodies.push(body(p.points.clone(), Look::Block(block_tag(p)), Vec2::new(s.dir * 105.0, 40.0), -s.dir * 2.4));
                }
                noise.write(Noise { kind: NoiseKind::Crack, pos: s.foot, volume: 0.8 });
                scatter.write(Scatter { kind: ScatterKind::Dust, min: s.foot - 20.0, max: s.foot + 24.0, push: Vec2::ZERO });
            }
        }
    }
    f.falls = s.falls.len();

    // Rooms that sag: the lowest of each column takes the ones over it along.
    let mut sags = Vec::new();
    for (i, r) in s.rooms.iter().enumerate().filter(|(_, r)| r.stage == Stage::Sagging) {
        let bays = map.buildings[r.building as usize].bays as usize;
        if r.storey > 0 && s.rooms[i - bays].stage == Stage::Sagging {
            continue;
        }
        let rooms: Vec<u16> = map.column(i as u16).collect();
        let age = match f.sags.iter().find(|g| g.rooms.contains(&(i as u16)) || rooms.contains(&g.root)) {
            Some(g) => g.age,
            None => {
                let at = (r.min + r.max) * 0.5;
                noise.write(Noise { kind: NoiseKind::Creak, pos: at, volume: 1.0 });
                rumble(at, 0.2);
                0.0
            }
        };
        let mut back = Vec::new();
        back_of(map, &map.buildings[r.building as usize], &rooms, |q| back.push(q));
        let blocks = map.platforms.iter().filter(|p| matches!(p.part, Part::Room(k) if rooms.contains(&k)));
        let seams = blocks.flat_map(|p| (0..p.points.len()).map(|k| edge(p.points[(k + 1) % p.points.len()], p.points[k]))).collect();
        sags.push(Sag { seams, root: i as u16, age, back, cracks: cracks(map, &rooms), rooms });
    }
    f.sags = sags;

    for (i, stack) in s.stacks.iter().enumerate().filter(|(_, s)| s.room.is_none()) {
        let was = f.leans.iter().position(|l| l.stack == i);
        match (stack.stage, was) {
            (Stage::Standing, _) | (Stage::Gone, None) => {}
            (Stage::Gone, Some(k)) => {
                let lean = f.leans.swap_remove(k);
                let speed = 2.2;
                for (points, tag) in parts(map, i).into_iter().skip(1) {
                    let mut b = body(points, Look::Block(tag), Vec2::ZERO, 0.0);
                    let at = bend(stack, &lean, b.mid);
                    b.angle = (bend(stack, &lean, b.mid + Vec2::Y) - at).to_angle() - PI * 0.5;
                    let arm = at - stack.foot;
                    (b.pos, b.vel, b.spin) = (at, Vec2::new(arm.y, -arm.x) * stack.dir * speed, -stack.dir * speed);
                    f.bodies.push(b);
                }
                let end = stack.foot.x + stack.dir * stack.size.y * stack.rest.sin();
                let (lo, hi) = (stack.foot.x.min(end), stack.foot.x.max(end));
                scatter.write(Scatter { kind: ScatterKind::Wave, min: Vec2::new(lo, stack.foot.y), max: Vec2::new(hi, stack.foot.y + 90.0), push: Vec2::ZERO });
                let mid = Vec2::new((lo + hi) * 0.5, stack.foot.y);
                noise.write(Noise { kind: NoiseKind::Fall, pos: mid, volume: 1.1 });
                rumble(mid, 0.8);
            }
            (stage, Some(k)) if f.leans[k].stage != stage => f.leans[k] = Lean { stack: i, stage, age: 0.0 },
            (_, Some(_)) => {}
            (stage, None) => {
                noise.write(Noise { kind: NoiseKind::Creak, pos: stack.foot + Vec2::Y * 60.0, volume: 1.0 });
                f.leans.push(Lean { stack: i, stage, age: 0.0 });
            }
        }
    }
    // What lay on something that moved falls on.
    for b in f.bodies.iter_mut().filter(|b| b.still.is_some()) {
        b.still = None;
        let up = map.raycast(b.pos + Vec2::Y * 160.0, b.pos).map_or(b.pos.y, |h| h.point.y + b.half * 0.6);
        b.pos.y = b.pos.y.max(up);
        b.vel = Vec2::ZERO;
    }
}

fn body(points: Vec<Vec2>, look: Look, vel: Vec2, spin: f32) -> Body {
    let mid = points.iter().copied().sum::<Vec2>() / points.len() as f32;
    let half = points.iter().map(|p| (p.y - mid.y).abs()).fold(0.0, f32::max).min(points.iter().map(|p| (p.x - mid.x).abs()).fold(0.0, f32::max));
    Body { points, mid, look, pos: mid, vel, angle: 0.0, spin, half, wait: 0.0, whole: true, still: None }
}

/// Turns falling rooms into pieces: the blocks of the walls and floors, and slabs of the back wall.
fn bring_down(map: &Map, pieces: &[Platform], rooms: &[u16], sag: &Sag, t: f32, bodies: &mut Vec<Body>) {
    let out = outer(map, sag.root);
    let base = map.structure.rooms[sag.root as usize].min.y;
    let mut loose = |points: Vec<Vec2>, look: Look| {
        let high = points[0].y - base;
        let vel = Vec2::new(out * (12.0 + 0.16 * high) + rand(-16.0, 16.0), rand(-40.0, 0.0));
        let mut b = body(points, look, vel, -out * rand(0.1, 0.7) + rand(-0.35, 0.35));
        b.pos = sag.place(map, b.mid, t);
        b.wait = high / 2300.0 + rand(0.0, 0.1);
        bodies.push(b);
    };
    for p in pieces {
        loose(p.points.clone(), Look::Block(block_tag(p)));
    }
    let b = house(map, sag.root);
    let holes: Vec<_> = blasts(map).collect();
    for &i in rooms {
        let r = &map.structure.rooms[i as usize];
        let cells = Vec2::new(((r.max.x - r.min.x) / 46.0).round().max(1.0), 4.0);
        let size = (r.max + Vec2::Y * 16.0 - r.min) / cells;
        // The wall breaks along crooked lines. Slabs that touch share their corners.
        let mut rng = fastrand::Rng::with_seed(i as u64);
        let wide = cells.x as usize + 1;
        let corners: Vec<Vec2> = (0..wide * (cells.y as usize + 1))
            .map(|k| r.min + (Vec2::new((k % wide) as f32, (k / wide) as f32) + Vec2::new(rng.f32() - 0.5, rng.f32() - 0.5) * 0.62) * size)
            .collect();
        for k in (0..corners.len() - wide).filter(|k| k % wide < wide - 1) {
            let [a, b_, c, d] = [corners[k], corners[k + 1], corners[k + wide + 1], corners[k + wide]];
            if holes.iter().any(|&h| torn((a + c) * 0.5, h, 1.0)) {
                continue;
            }
            // Some slabs come off in two pieces.
            if rng.f32() < 0.45 {
                loose(vec![a, b_, c], Look::Wall(b.backdrop.0));
                loose(vec![a, c, d], Look::Wall(b.backdrop.0));
            } else {
                loose(vec![a, b_, c, d], Look::Wall(b.backdrop.0));
            }
        }
    }
}

/// A tall chimney from the foot up, narrower at the top, with their tags. The first part stays as a stump.
fn parts(map: &Map, i: usize) -> Vec<(Vec<Vec2>, f32)> {
    let s = &map.structure.stacks[i];
    let n = (s.size.y / PART).round() as usize;
    let half = |y: f32| s.size.x * 0.5 * (1.0 - 0.36 * y / s.size.y);
    let mut out: Vec<(Vec<Vec2>, f32)> = (0..n)
        .map(|k| {
            let (y0, y1) = (s.size.y * k as f32 / n as f32, s.size.y * (k + 1) as f32 / n as f32);
            (vec![s.foot + Vec2::new(-half(y0), y0), s.foot + Vec2::new(half(y0), y0), s.foot + Vec2::new(half(y1), y1), s.foot + Vec2::new(-half(y1), y1)], BRICK + BATTERED * (k == 0) as u8 as f32)
        })
        .collect();
    // Two rings of stone and the crown.
    for (y, h, over) in [(s.size.y * 0.62, 7.0, 2.5), (s.size.y - 26.0, 7.0, 3.0), (s.size.y - 9.0, 12.0, 5.0)] {
        let w = half(y) + over;
        out.push((vec![s.foot + Vec2::new(-w, y), s.foot + Vec2::new(w, y), s.foot + Vec2::new(w, y + h), s.foot + Vec2::new(-w, y + h)], 0.0));
    }
    out
}

/// Where a spot of a leaning chimney is now. The upper part lags behind, so the shaft bends.
fn bend(s: &Stack, lean: &Lean, q: Vec2) -> Vec2 {
    let hinge = s.foot + Vec2::new(s.dir * s.size.x * 0.4, PART * 0.8);
    let up = ((q.y - hinge.y) / s.size.y).max(0.0);
    let a = match lean.stage {
        Stage::Sagging => 0.06 * (lean.age / 1.6).min(1.0).powi(2),
        _ => tilt(s.size.y, lean.age).min(s.rest),
    };
    if q.y < hinge.y {
        return q;
    }
    let lag = 1.0 - 0.3 * up * up * (a * 1.4).min(1.0);
    hinge + Vec2::from_angle(-s.dir * a * lag).rotate(q - hinge)
}

/// Rooms shed crumbs while they sag, and every ceiling near a blast lets go of its dust.
fn tremble(sim: Res<Sim>, time: Res<Time>, camera: Single<&Transform, With<MainCamera>>, mut events: MessageReader<SimEvent>, mut f: ResMut<Falling>, mut scatter: MessageWriter<Scatter>, mut noise: MessageWriter<Noise>, mut shake: ResMut<Shake>) {
    let dt = time.delta_secs().min(0.05);
    let map = &sim.0.map;
    let center = camera.translation.truncate();
    let f = &mut *f;
    let ceiling = |i: u16, share: f32| {
        let r = &map.structure.rooms[i as usize];
        let wide = (r.max.x - r.min.x) * share;
        let x = r.min.x + fastrand::f32() * (r.max.x - r.min.x - wide);
        Scatter { kind: ScatterKind::Trickle, min: Vec2::new(x, r.max.y - 3.0), max: Vec2::new(x + wide, r.max.y), push: Vec2::ZERO }
    };
    for g in &mut f.sags {
        let before = g.age;
        g.age += dt;
        for &i in &g.rooms {
            if fastrand::f32() < dt * (4.0 + 9.0 * g.age) {
                scatter.write(ceiling(i, 0.3));
            }
        }
        let at = map.structure.rooms[g.root as usize].max;
        if (before / 0.9) as u32 != (g.age / 0.9) as u32 {
            noise.write(Noise { kind: NoiseKind::Creak, pos: at, volume: 0.9 });
        }
        shake.trauma += dt * 0.35 * (1.0 - center.distance(at) / 900.0).max(0.0);
    }
    for l in &mut f.leans {
        l.age += dt;
        let s = &map.structure.stacks[l.stack];
        if fastrand::f32() < dt * 14.0 {
            let at = s.foot + Vec2::Y * PART;
            scatter.write(Scatter { kind: ScatterKind::Shards(Vec3::new(0.15, 0.062, 0.037)), min: at - Vec2::new(s.size.x * 0.5, 8.0), max: at + Vec2::new(s.size.x * 0.5, 8.0), push: Vec2::new(s.dir * 50.0, 20.0) });
        }
    }
    for e in events.read() {
        let (Event::Explosion { pos, .. } | Event::StrikeLanded { pos }) = e.0 else { continue };
        for (i, r) in map.structure.rooms.iter().enumerate().filter(|(_, r)| r.stands()) {
            let d = pos.clamp(r.min, r.max).distance(pos);
            if d < 620.0 && r.min.distance(center) < 1500.0 {
                for k in 0..3 {
                    f.later.push((d / 3000.0 + k as f32 * 0.16, ceiling(i as u16, 0.45)));
                }
            }
        }
    }
    f.later.retain_mut(|(wait, s)| {
        *wait -= dt;
        if *wait <= 0.0 {
            scatter.write(*s);
        }
        *wait > 0.0
    });
}

/// Cuts a convex outline in two along a line through `at`.
fn cut(points: &[Vec2], at: Vec2, along: Vec2) -> [Vec<Vec2>; 2] {
    let side = |q: Vec2| along.perp_dot(q - at);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        let (da, db) = (side(a), side(b));
        if da >= 0.0 {
            left.push(a);
        }
        if da <= 0.0 {
            right.push(a);
        }
        if da * db < 0.0 {
            let c = a.lerp(b, da / (da - db));
            left.push(c);
            right.push(c);
        }
    }
    [left, right]
}

fn tumble(sim: Res<Sim>, time: Res<Time>, mut f: ResMut<Falling>, mut scatter: MessageWriter<Scatter>) {
    let dt = time.delta_secs().min(0.04);
    let map = &sim.0.map;
    let mut shards = Vec::new();
    let mut puffs = 0;
    f.bodies.retain_mut(|b| {
        if b.wait > 0.0 {
            b.wait -= dt;
            return true;
        }
        if let Some(still) = &mut b.still {
            *still += dt;
            return *still < LINGER + 1.0;
        }
        b.vel.y -= GRAVITY * dt;
        b.angle += b.spin * dt;
        let foot = Vec2::Y * b.half * 0.8;
        let next = b.pos + b.vel * dt;
        let Some(hit) = map.raycast(b.pos - foot, next - foot) else {
            b.pos = next;
            return b.pos.y > -2000.0;
        };
        let speed = b.vel.length();
        if b.whole && speed > BURST {
            if puffs < 5 {
                puffs += 1;
                scatter.write(Scatter { kind: ScatterKind::Dust, min: hit.point - 18.0, max: hit.point + 18.0, push: Vec2::new(b.vel.x, 0.0) });
            }
            let along = Vec2::from_angle(rand(0.0, PI));
            for half in cut(&b.points, b.mid, along) {
                let mid = half.iter().copied().sum::<Vec2>() / half.len().max(1) as f32;
                for quarter in cut(&half, mid, along.perp() + along * rand(-0.5, 0.5)) {
                    if quarter.len() < 3 {
                        continue;
                    }
                    let turn = Vec2::from_angle(b.angle);
                    let mut s = body(quarter, b.look, Vec2::ZERO, rand(-7.0, 7.0));
                    s.pos = b.pos + turn.rotate(s.mid - b.mid);
                    s.pos.y = s.pos.y.max(hit.point.y + s.half);
                    s.vel = Vec2::new(b.vel.x * 0.5 + rand(-1.0, 1.0) * speed * 0.3, rand(0.02, 0.32) * speed);
                    (s.angle, s.whole) = (b.angle, false);
                    shards.push(s);
                }
            }
            return false;
        }
        let into = b.vel.dot(hit.normal);
        b.pos = hit.point + hit.normal * 0.5 + foot;
        b.vel = (b.vel - hit.normal * into) * 0.6 - hit.normal * into * 0.22;
        b.spin = b.spin * 0.4 - b.vel.x * 0.012;
        if hit.normal.y > 0.4 {
            // Nothing stays on top of a bare wall. It slips off on the open side.
            let open = |side: f32| map.raycast(hit.point + Vec2::new(side * 13.0, 9.0), hit.point + Vec2::new(side * 13.0, -26.0)).is_none();
            match (open(-1.0), open(1.0)) {
                (false, false) if b.vel.length() < 55.0 => b.still = Some(rand(0.0, LINGER * 0.6)),
                (false, false) => {}
                (left, right) => {
                    let side = if left && right { if fastrand::bool() { 1.0 } else { -1.0 } } else if right { 1.0 } else { -1.0 };
                    b.vel = Vec2::new(side * rand(50.0, 130.0), rand(20.0, 90.0));
                    b.spin = -side * rand(2.0, 6.0);
                }
            }
        }
        true
    });
    f.bodies.extend(shards);
    let over = f.bodies.len().saturating_sub(MAX_BODIES);
    f.bodies.drain(..over);
}

fn draw(
    sim: Res<Sim>,
    time: Res<Time>,
    f: Res<Falling>,
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    front: Option<Single<&Mesh2d, With<LooseFront>>>,
    back: Option<Single<&Mesh2d, With<LooseBack>>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let (Some(front), Some(back), Projection::Orthographic(o)) = (front, back, camera.1) else { return };
    let map = &sim.0.map;
    let t = time.elapsed_secs();
    let reach = o.area.width() * 0.5 + 400.0;
    let near = |x: f32| (x - camera.0.translation.x).abs() < reach;
    let (mut solid, mut wall) = (Loose::default(), Loose::default());
    for g in &f.sags {
        let r = &map.structure.rooms[g.root as usize];
        if !near(r.min.x) {
            continue;
        }
        let corner = house(map, g.root).backdrop.0;
        for q in &g.back {
            wall.wall(q, corner, |q| g.place(map, q, t));
        }
        for p in map.platforms.iter().filter(|p| matches!(p.part, Part::Room(i) if g.rooms.contains(&i))) {
            solid.block(&p.points, block_tag(p), 1.0, |a, b| g.seams.contains(&edge(a, b)), |q| g.place(map, q, t));
        }
        let shown = (g.cracks.len() as f32 * (0.25 + g.age / SAG_SECONDS)) as usize;
        for (k, [a, b]) in g.cracks.iter().enumerate() {
            // Each room has as many cracks, so every one of them grows at the same time.
            if k % 13 < shown * 13 / g.cracks.len().max(1) {
                let side = (*b - *a).perp().normalize_or_zero() * (1.7 - 0.08 * (k % 13) as f32);
                solid.block(&[*a - side, *b - side * 0.7, *b + side * 0.7, *a + side], 0.0, 0.02, |_, _| true, |q| g.place(map, q, t));
            }
        }
    }
    for (i, s) in map.structure.stacks.iter().enumerate().filter(|(_, s)| s.room.is_none() && near(s.foot.x)) {
        let lean = f.leans.iter().find(|l| l.stack == i);
        let gone = s.stage == Stage::Gone;
        for (k, (points, tag)) in parts(map, i).into_iter().enumerate() {
            if gone && k > 0 {
                break;
            }
            // Smoke of many years darkens the top.
            let soot = 0.72 - 0.4 * ((points[2].y - s.foot.y) / s.size.y).powi(3);
            wall.block(&points, tag, soot, |_, _| false, |q| lean.map_or(q, |l| bend(s, l, q)));
        }
    }
    for b in f.bodies.iter().filter(|b| near(b.pos.x)) {
        let small = b.still.map_or(1.0, |s| (LINGER + 1.0 - s).clamp(0.0, 1.0));
        let turn = Vec2::from_angle(b.angle) * small;
        let sink = Vec2::Y * b.half * (1.0 - small);
        let place = |q: Vec2| b.pos - sink + turn.rotate(q - b.mid);
        match b.look {
            Look::Block(tag) => solid.block(&b.points, tag, 1.0, |_, _| false, place),
            Look::Wall(corner) => wall.wall(&b.points, corner, place),
        }
    }
    for (mesh, loose) in [(&front.0, solid), (&back.0, wall)] {
        if let Some(mut mesh) = meshes.get_mut(mesh) {
            *mesh = loose.mesh();
        }
    }
}

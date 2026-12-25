//! What stands along the road: telegraph poles with their lines, and wooden fences. Client only, placed from the map
//! seed. Blasts snap the poles, drop the lines and splinter the fences. All of it follows `Map::hits`, so who joins
//! later sees the same street.

use bevy::{camera::visibility::NoFrustumCulling, prelude::*};
use kickback_sim::{collapse::{tilt, tilt_seconds}, map::{Map, TerrainHit}, place::Place};

use crate::{
    Noise, NoiseKind, Scatter, ScatterKind, Sim,
    camera::MainCamera,
    fixtures::open,
    fx::{Batch, empty_mesh, srgb, tone},
    lighting::{PropMaterial, WritesDepth},
    terrain::{sandbags, stroke},
    weather::{Weather, gust},
    z,
};

const GRAVITY: f32 = 900.0;
/// Parts of one line.
const PARTS: usize = 14;
/// A fallen pole lies at this angle.
const LYING: f32 = 1.5;

pub struct StreetPlugin;

impl Plugin for StreetPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Street>().add_systems(Startup, setup).add_systems(Update, (place, fall, draw).chain());
    }
}

#[derive(Component)]
struct StreetMesh;

/// A telegraph pole. A broken one is a stump with these splinters on top.
#[derive(Clone)]
pub(crate) struct Pole {
    pub foot: Vec2,
    pub top: Vec2,
    pub splinters: Option<[f32; 3]>,
}

/// Where the telegraph poles stand along the road. In the trenches only broken stumps are left.
pub(crate) fn poles(map: &Map) -> Vec<Pole> {
    let place = Place::of(map.seed);
    if place == Place::HighRise {
        return Vec::new();
    }
    let mut rng = fastrand::Rng::with_seed(map.seed ^ 0x901E);
    let taken = |x: f32| map.backdrops.iter().chain(&map.bridges).chain(&map.tunnels).any(|(lo, hi)| x > lo.x - 60.0 && x < hi.x + 60.0) || map.decks.iter().any(|d| x > d.a - 60.0 && x < d.b + 60.0);
    let mut poles = Vec::new();
    let mut x = 820.0;
    while x < map.width - 800.0 {
        let gap = 420.0 + rng.f32() * 160.0;
        let (lean, broken) = ((rng.f32() - 0.5) * 0.1, place == Place::Trenches || rng.f32() < 0.15);
        let tall = if broken { 60.0 + rng.f32() * 90.0 } else { 215.0 };
        if taken(x) {
            x += 120.0;
            continue;
        }
        let foot = Vec2::new(x, map.ground_height(x) - 40.0);
        let top = foot + Vec2::new(lean, 1.0).normalize() * (tall + 40.0);
        poles.push(Pole { foot, top, splinters: broken.then(|| std::array::from_fn(|_| rng.f32())) });
        x += gap;
    }
    poles
}


struct Standing {
    pole: Pole,
    snap: Option<Snap>,
}

struct Snap {
    /// How far up it broke, 0..1.
    at: f32,
    dir: f32,
    age: f32,
}

impl Standing {
    /// A spot on the pole, `t` of the way up and `side` away from its middle.
    fn spot(&self, t: f32, side: f32) -> Vec2 {
        let (foot, up) = (self.pole.foot, self.pole.top - self.pole.foot);
        let across = Vec2::new(up.y, -up.x).normalize() * side;
        let Some(s) = self.snap.as_ref().filter(|s| t > s.at) else { return foot + up * t + across };
        let hinge = foot + up * s.at;
        let turn = Vec2::from_angle(-s.dir * tilt(up.length() * (1.0 - s.at), s.age).min(LYING));
        hinge + turn.rotate(up * (t - s.at) + across)
    }

    fn hook(&self, side: f32) -> Vec2 {
        self.spot(1.0 - 14.0 / (self.pole.top - self.pole.foot).length(), side * 22.0)
    }
}

struct Line {
    /// The poles at its ends.
    from: usize,
    to: usize,
    side: f32,
    /// Where each part is and was. Empty while it hangs still.
    parts: Vec<(Vec2, Vec2)>,
    /// The part after which it is torn.
    torn: Option<usize>,
    reach: f32,
}

struct Picket {
    foot: Vec2,
    height: f32,
    lean: f32,
    broken: bool,
    /// The next one belongs to the same fence.
    joined: bool,
    shade: f32,
}

#[derive(Resource, Default)]
struct Street {
    seed: Option<u64>,
    hits: usize,
    poles: Vec<Standing>,
    lines: Vec<Line>,
    pickets: Vec<Picket>,
    covers: Vec<(Vec2, Vec2)>,
}

/// The feet of the poles that blasts snapped. The lamps on them are gone.
#[derive(Resource, Default)]
pub struct Snapped(pub Vec<Vec2>);

fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut props: ResMut<Assets<PropMaterial>>) {
    commands.init_resource::<Snapped>();
    commands.spawn((
        StreetMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(props.add(PropMaterial { base: ColorMaterial::default(), extension: WritesDepth {} })),
        Transform::from_xyz(0.0, 0.0, z::BACKDROPS + 1.1),
        NoFrustumCulling,
    ));
}

fn fences(map: &Map) -> Vec<Picket> {
    let (share, every) = match Place::of(map.seed) {
        Place::Village => (0.9, 380.0),
        Place::Hill | Place::Bridges => (0.7, 700.0),
        Place::OldTown => (0.5, 700.0),
        Place::Trenches | Place::HighRise | Place::Yard | Place::Dam => return Vec::new(),
    };
    let mut rng = fastrand::Rng::with_seed(map.seed ^ 0xFE2C);
    let water = kickback_sim::water::initial_depth(map);
    let free = |x: f32| open(map, x, 26.0) && water[(x / map.ground_step) as usize] <= 0.0 && map.fobs.iter().all(|f| (f.x - x).abs() > 190.0);
    let mut pickets = Vec::new();
    let mut x = 900.0;
    while x < map.width - 900.0 {
        let count = 9 + rng.usize(..15);
        if rng.f32() < share {
            let (tall, shade) = (30.0 + rng.f32() * 10.0, 0.75 + rng.f32() * 0.5);
            for k in 0..count {
                let at = x + k as f32 * 11.5;
                if !free(at) {
                    break;
                }
                if k > 0 {
                    pickets.last_mut().map(|p: &mut Picket| p.joined = true);
                }
                let foot = Vec2::new(at, map.ground_height(at) - 3.0);
                let missing = rng.f32() < 0.07;
                pickets.push(Picket { foot, height: tall * (0.94 + 0.12 * rng.f32()), lean: (rng.f32() - 0.5) * 0.12, broken: missing, joined: false, shade: shade * (0.8 + 0.4 * rng.f32()) });
            }
        }
        x += count as f32 * 11.5 + every * (0.5 + rng.f32());
    }
    pickets
}

/// Sets up the street of a new map, then lets the blasts since the last frame work on it.
fn place(sim: Res<Sim>, mut street: ResMut<Street>, mut snapped: ResMut<Snapped>, mut scatter: MessageWriter<Scatter>, mut noise: MessageWriter<Noise>) {
    let map = &sim.0.map;
    let fresh = street.seed != Some(map.seed) || street.hits > map.hits.len();
    if fresh {
        let poles: Vec<Standing> = poles(map).into_iter().map(|pole| Standing { pole, snap: None }).collect();
        let mut lines = Vec::new();
        for k in 1..poles.len() {
            let (a, b) = (&poles[k - 1].pole, &poles[k].pole);
            // No wire hangs across a whole valley.
            if a.splinters.is_none() && b.splinters.is_none() && b.foot.x - a.foot.x < 900.0 {
                lines.extend([-1.0, 1.0].map(|side| Line { from: k - 1, to: k, side, parts: Vec::new(), torn: None, reach: 0.0 }));
            }
        }
        *street = Street { seed: Some(map.seed), hits: 0, poles, lines, pickets: fences(map), covers: map.covers.clone() };
        snapped.0.clear();
    }
    let Street { hits, poles, lines, pickets, covers, .. } = &mut *street;
    if *covers != map.covers {
        // Sand pours out of the bags that burst.
        for &(min, max) in covers.iter().filter(|c| sandbags(**c) && !map.covers.contains(c)) {
            let left = map.covers.iter().find(|c| c.0 == min).map_or(min.y, |c| c.1.y);
            let sand = Vec3::new(0.27, 0.205, 0.12);
            let burst = |kind: ScatterKind, push: Vec2| Scatter { kind, min: Vec2::new(min.x, left), max, push };
            for push in [Vec2::new(-150.0, 190.0), Vec2::new(0.0, 260.0), Vec2::new(150.0, 190.0)] {
                scatter.write(burst(ScatterKind::Shards(sand), push));
            }
            scatter.write(burst(ScatterKind::Leaves(sand * 0.7), Vec2::Y * 150.0));
            scatter.write(burst(ScatterKind::Trickle, Vec2::ZERO));
        }
        covers.clone_from(&map.covers);
    }
    let new: Vec<TerrainHit> = map.hits[*hits..].iter().filter(|h| h.radius > 10.0).copied().collect();
    *hits = map.hits.len();
    for h in new {
        for (i, p) in poles.iter_mut().enumerate().filter(|(_, p)| p.snap.is_none() && p.pole.splinters.is_none()) {
            let (foot, up) = (p.pole.foot, p.pole.top - p.pole.foot);
            let t = ((h.pos - foot).dot(up) / up.length_squared()).clamp(0.0, 1.0);
            if (foot + up * t).distance(h.pos) > h.radius * 1.15 {
                continue;
            }
            let dir = if h.pos.x < foot.x { 1.0 } else { -1.0 };
            p.snap = Some(Snap { at: t.clamp(0.24, 0.6), dir, age: if fresh { 60.0 } else { 0.0 } });
            snapped.0.push(foot);
            for line in lines.iter_mut().filter(|l| l.parts.is_empty() && (l.from == i || l.to == i)) {
                line.parts = vec![(Vec2::ZERO, Vec2::ZERO); PARTS + 1];
                line.reach = -1.0;
            }
            if !fresh {
                let at = foot + up * t;
                scatter.write(Scatter { kind: ScatterKind::Splinters(Vec3::new(0.05, 0.036, 0.024)), min: at - 12.0, max: at + 12.0, push: (at - h.pos).normalize_or(Vec2::Y) * 220.0 });
                noise.write(Noise { kind: NoiseKind::Crack, pos: at, volume: 0.8 });
            }
        }
        for p in pickets.iter_mut().filter(|p| !p.broken) {
            let mid = p.foot + Vec2::Y * p.height * 0.5;
            let near = 1.0 - mid.distance(h.pos) / (h.radius * 2.6);
            if near <= 0.0 {
                continue;
            }
            p.lean -= (mid.x - h.pos.x).signum() * near * 0.5;
            if near > 0.35 {
                p.broken = true;
                p.height *= 0.15 + 0.35 * fastrand::f32();
                if !fresh {
                    let color = Vec3::new(0.09, 0.066, 0.045) * p.shade;
                    scatter.write(Scatter { kind: ScatterKind::Splinters(color), min: mid - Vec2::new(3.0, 14.0), max: mid + Vec2::new(3.0, 14.0), push: (mid - h.pos).normalize_or(Vec2::Y) * 380.0 * near + Vec2::Y * 90.0 });
                }
            }
        }
    }
}

fn catenary(a: Vec2, b: Vec2, t: f32) -> Vec2 {
    a.lerp(b, t) - Vec2::Y * 4.0 * t * (1.0 - t) * (b.x - a.x).abs() * 0.06
}

/// Poles go over, and lines without a pole to hold them come down on the street.
fn fall(sim: Res<Sim>, time: Res<Time>, weather: Res<Weather>, mut street: ResMut<Street>, mut noise: MessageWriter<Noise>) {
    let (dt, t) = (time.delta_secs().min(0.033), time.elapsed_secs());
    let map = &sim.0.map;
    let Street { poles, lines, .. } = &mut *street;
    for p in poles.iter_mut() {
        let long = (p.pole.top - p.pole.foot).length();
        if let Some(s) = &mut p.snap {
            let down = tilt_seconds(long * (1.0 - s.at), LYING);
            if s.age < down && s.age + dt >= down {
                noise.write(Noise { kind: NoiseKind::Thud, pos: p.pole.foot + Vec2::X * s.dir * long * 0.4, volume: 0.7 });
            }
            s.age += dt;
        }
    }
    for line in lines.iter_mut().filter(|l| !l.parts.is_empty()) {
        let ends = [&poles[line.from], &poles[line.to]].map(|p| p.hook(line.side) + Vec2::Y * 6.0);
        if line.reach < 0.0 {
            // Until now it hung between two standing poles.
            let still = [&poles[line.from], &poles[line.to]].map(|p| Standing { pole: p.pole.clone(), snap: None }.hook(line.side) + Vec2::Y * 6.0);
            for (k, part) in line.parts.iter_mut().enumerate() {
                let at = catenary(still[0], still[1], k as f32 / PARTS as f32);
                *part = (at, at);
            }
            line.reach = still[0].distance(still[1]) * 1.01 / PARTS as f32;
            line.torn = (fastrand::f32() < 0.6).then(|| 2 + fastrand::usize(..PARTS - 4));
        }
        for (at, was) in line.parts.iter_mut() {
            let vel = (*at - *was) * 0.985;
            *was = *at;
            *at += vel + Vec2::new(gust(weather.wind, at.x, t) * 60.0, -GRAVITY) * dt * dt;
        }
        for _ in 0..10 {
            line.parts[0].0 = ends[0];
            line.parts[PARTS].0 = ends[1];
            for k in (0..PARTS).filter(|&k| line.torn != Some(k)) {
                let d = line.parts[k + 1].0 - line.parts[k].0;
                let over = d.length() - line.reach;
                if over > 0.0 {
                    let pull = d.normalize_or_zero() * over * 0.5;
                    line.parts[k].0 += pull;
                    line.parts[k + 1].0 -= pull;
                }
            }
        }
        for (at, was) in line.parts.iter_mut() {
            let ground = map.ground_height(at.x) + 1.5;
            if at.y < ground {
                at.y = ground;
                was.x = at.x + (was.x - at.x) * 0.2;
                was.y = ground;
            }
        }
    }
}

fn draw(street: Res<Street>, camera: Single<(&Transform, &Projection), With<MainCamera>>, mesh: Single<&Mesh2d, With<StreetMesh>>, mut meshes: ResMut<Assets<Mesh>>) {
    let Projection::Orthographic(o) = camera.1 else { return };
    let (center, half) = (camera.0.translation.x, o.area.width() * 0.5);
    let near = |x: f32, reach: f32| (x - center).abs() < half + reach;
    let mut batch = Batch::default();
    let mut quad = |q: [Vec2; 4], c: Vec4| batch.quad(q, [[0.5, 0.5]; 4], [c; 4]);
    let (wood, lit, wire) = (srgb(0.12, 0.09, 0.07), srgb(0.2, 0.155, 0.12), srgb(0.05, 0.05, 0.055));
    for s in street.poles.iter().filter(|s| near(s.pole.foot.x, 260.0)) {
        let broken = s.snap.as_ref().map(|k| k.at);
        for (a, b) in [(0.0, broken.unwrap_or(1.0)), (broken.map_or(1.0, |a| a + 0.001), 1.0)] {
            if b - a > 0.002 {
                quad(stroke(s.spot(a, 0.0), s.spot(b, 0.0), 7.0), wood);
                quad(stroke(s.spot(a, -2.0), s.spot(b, -2.0), 1.6), lit);
            }
        }
        // Raw wood where it broke.
        if let Some(at) = broken {
            for (k, long) in [0.07, 0.03, 0.085].into_iter().enumerate() {
                let side = k as f32 * 2.4 - 2.4;
                quad(stroke(s.spot(at - 0.01, side), s.spot(at - 0.01, side) + Vec2::new(side * 0.8, long * 130.0), 1.9), tone(lit, 1.7));
                quad(stroke(s.spot(at + 0.02, side), s.spot(at + 0.002, side) - (s.spot(at + long, side) - s.spot(at + 0.002, side)) * 0.5, 1.7), tone(lit, 1.7));
            }
        }
        if let Some(splinters) = s.pole.splinters {
            for (k, h) in splinters.into_iter().enumerate() {
                let side = k as f32 * 3.0 - 3.0;
                quad(stroke(s.pole.top + Vec2::new(side, -2.0), s.pole.top + Vec2::new(side, 8.0 + h * 12.0), 1.8), lit);
            }
            continue;
        }
        let hooks = [-1.0, 1.0].map(|side| s.hook(side));
        let arm = (hooks[1] - hooks[0]).normalize();
        quad(stroke(hooks[0] - arm * 5.0, hooks[1] + arm * 5.0, 4.5), wood);
        for h in hooks {
            quad(stroke(h, h + arm.perp() * 7.0, 3.0), lit);
        }
    }
    for line in street.lines.iter().filter(|l| near((street.poles[l.from].pole.foot.x + street.poles[l.to].pole.foot.x) * 0.5, 460.0)) {
        if line.parts.is_empty() {
            let [a, b] = [line.from, line.to].map(|i| street.poles[i].hook(line.side) + Vec2::Y * 7.0);
            for k in 0..12 {
                quad(stroke(catenary(a, b, k as f32 / 12.0), catenary(a, b, (k + 1) as f32 / 12.0), 1.3), wire);
            }
        }
        for k in (1..line.parts.len()).filter(|k| line.torn != Some(k - 1)) {
            quad(stroke(line.parts[k - 1].0, line.parts[k].0, 1.4), wire);
        }
    }
    for (i, p) in street.pickets.iter().enumerate().filter(|(_, p)| near(p.foot.x, 30.0)) {
        let color = tone(srgb(0.33, 0.285, 0.24), p.shade);
        let up = Vec2::from_angle(p.lean).rotate(Vec2::Y);
        let at = |x: f32, y: f32| p.foot + up * y - up.perp() * x;
        let next = street.pickets.get(i + 1).filter(|n| p.joined && !p.broken && !n.broken);
        if let Some(n) = next {
            let far = Vec2::from_angle(n.lean).rotate(Vec2::Y);
            for h in [0.28, 0.72] {
                quad(stroke(at(-6.0, p.height * h), n.foot + far * n.height * h + Vec2::X * 6.0, 3.0), tone(color, 0.55));
            }
        }
        let tip = if p.broken { [at(-3.4, p.height), at(-0.5, p.height * 0.7), at(1.0, p.height * 1.15), at(3.4, p.height * 0.6)] } else { [at(-3.4, p.height), at(0.0, p.height + 5.0), at(0.0, p.height + 5.0), at(3.4, p.height)] };
        quad([at(-3.4, 0.0), at(3.4, 0.0), at(3.4, p.height * if p.broken { 0.6 } else { 1.0 }), at(-3.4, p.height)], color);
        quad(tip, color);
        quad(stroke(at(-2.8, 2.0), at(-2.8, p.height), 1.0), tone(color, 1.5));
    }
    if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
        batch.write(&mut mesh);
    }
}

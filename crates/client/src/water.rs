//! How the water looks: waves, ripples, splashes, bubbles, rain on wet ground. Where the water is comes from
//! the sim (`kickback_sim::water`).

use std::collections::HashMap;

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kickback_sim::{
    Event, PlayerId,
    map::Map,
    water::{SHOWS, water_at},
};

use crate::{Sim, SimEvent, camera::MainCamera, weather::Weather, z};

const GRAVITY: f32 = 900.0;
const MAX_DROPS: usize = 1500;
const STEP: f32 = 8.0;

pub struct WaterPlugin;

impl Plugin for WaterPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, water);
    }
}

struct Drop {
    pos: Vec2,
    vel: Vec2,
    life: f32,
    size: f32,
    /// Drips off roofs stop on floors and ledges, not only on the ground.
    solid: bool,
}

#[derive(Default)]
struct Water {
    /// Where a ring of waves started, and seconds since, and how strong.
    ripples: Vec<(f32, f32, f32)>,
    drops: Vec<Drop>,
    /// Whether each soldier stood in water last frame.
    wading: HashMap<PlayerId, bool>,
    mesh: Option<Handle<Mesh>>,
    /// Flashes that light up the water and wet edges: where, seconds since, how bright, how long it lasts.
    lights: Vec<(Vec2, f32, f32, f32)>,
    /// The water as drawn. It eases toward the sim's, so a correction from the server does not jump.
    shown: Vec<f32>,
    /// Air rising from soldiers under water: where, seconds left.
    bubbles: Vec<(Vec2, f32)>,
    front: Option<Handle<Mesh>>,
    /// Roof and ledge corners that rain drips off, for this map and revision.
    drips: (Option<(u64, u32)>, Vec<Vec2>),
}

fn rand(lo: f32, hi: f32) -> f32 {
    lo + fastrand::f32() * (hi - lo)
}

/// Ends of the tops of roofs, slabs and ledges with nothing under them: where rain runs off.
fn drip_points(map: &Map) -> Vec<Vec2> {
    let ground = map.ground.len() - 1;
    let mut out = Vec::new();
    for s in map.segments.iter().skip(ground).filter(|s| s.normal.y > 0.7) {
        let along = (s.b - s.a).normalize_or_zero();
        for (p, out_dir) in [(s.a, -along), (s.b, along)] {
            let edge = p + out_dir * 2.0;
            if map.raycast(edge + Vec2::new(0.0, -1.0), edge + Vec2::new(0.0, -12.0)).is_none() {
                out.push(edge - Vec2::Y * 2.0);
            }
        }
    }
    out
}

/// Height of the water surface over its level: slow swell, wind chop and rings from splashes.
fn surface(x: f32, t: f32, rough: f32, ripples: &[(f32, f32, f32)]) -> f32 {
    let mut y = (x * 0.021 + t * 1.6).sin() * 0.9 + (x * 0.057 - t * 2.3).sin() * 0.5 * rough;
    for &(at, age, strength) in ripples {
        let d = (x - at).abs();
        let front = age * 140.0;
        let near = (-(d - front).abs() / 18.0).exp();
        y += strength * (-age * 2.2).exp() * ((d - front) * 0.22).sin() * near;
    }
    y
}

fn splash(w: &mut Water, at: Vec2, count: usize, speed: f32, ring: f32) {
    for _ in 0..count {
        if w.drops.len() >= MAX_DROPS {
            w.drops.remove(0);
        }
        let up = rand(0.4, 1.0) * speed;
        w.drops.push(Drop { pos: at + Vec2::new(rand(-6.0, 6.0), 1.0), vel: Vec2::new(rand(-0.45, 0.45) * speed, up), life: rand(0.6, 1.4), size: rand(1.4, 3.2), solid: false });
    }
    w.ripples.push((at.x, 0.0, ring));
}

#[allow(clippy::too_many_arguments)]
fn water(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<Sim>,
    weather: Res<Weather>,
    cameras: Query<(&Transform, &Projection), With<MainCamera>>,
    mut events: MessageReader<SimEvent>,
    mut state: Local<Water>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    let dt = time.delta_secs().min(0.05);
    let t = time.elapsed_secs();
    let map = &sim.0.map;
    let w = &mut *state;
    if w.shown.len() != sim.0.water.len() {
        w.shown = sim.0.water.clone();
    }
    let ease = (dt * 3.0).min(1.0);
    for (shown, &d) in w.shown.iter_mut().zip(&sim.0.water) {
        *shown += (d - *shown) * ease;
    }
    let depth = std::mem::take(&mut w.shown);
    let at = |x: f32| water_at(map, &depth, x);

    for SimEvent(event) in events.read() {
        match *event {
            Event::Shot { muzzle, .. } => w.lights.push((muzzle, 0.0, 1.2, 0.06)),
            Event::Explosion { pos, .. } => w.lights.push((pos, 0.0, 5.0, 0.5)),
            Event::StrikeLanded { pos } => w.lights.push((pos, 0.0, 14.0, 1.8)),
            _ => {}
        }
        match *event {
            Event::Impact { pos, .. } => {
                if let Some(level) = at(pos.x).filter(|&l| pos.y <= l + 4.0) {
                    splash(w, Vec2::new(pos.x, level), 10, 380.0, 3.0);
                }
            }
            Event::Explosion { pos, .. } | Event::StrikeLanded { pos } => {
                // The nearest water within reach throws up a column.
                let near = (-12..=12).map(|k| pos.x + k as f32 * 20.0).filter_map(|x| at(x).map(|l| Vec2::new(x, l))).filter(|p| p.distance(pos) < 260.0).min_by(|a, b| a.distance(pos).total_cmp(&b.distance(pos)));
                if let Some(p) = near {
                    splash(w, p, 70, 900.0, 9.0);
                }
            }
            _ => {}
        }
    }

    // Soldiers kick up water as they run through it, and throw up a sheet when they land in it.
    for s in sim.0.soldiers.iter().filter(|s| s.alive) {
        let head = s.head_center();
        if at(head.x).is_some_and(|l| head.y < l) && fastrand::f32() < dt * 8.0 {
            w.bubbles.push((head + Vec2::new(rand(-4.0, 4.0), 4.0), 3.0));
        }
        let level = at(s.pos.x).filter(|&l| s.pos.y < l + 2.0);
        let was = w.wading.insert(s.id, level.is_some()).unwrap_or(false);
        let Some(level) = level else { continue };
        let at = Vec2::new(s.pos.x, level);
        if !was && s.vel.y < -250.0 {
            splash(w, at, 40, (-s.vel.y).min(900.0) * 0.8, 6.0);
        } else if s.vel.x.abs() > 60.0 && fastrand::f32() < s.vel.x.abs() * dt * 0.06 {
            splash(w, at - Vec2::new(s.vel.x.signum() * 6.0, 0.0), 6, 220.0, 1.6);
        }
    }
    w.wading.retain(|id, _| sim.0.soldier(*id).is_some());

    // Rain: rings on the pools, tiny splashes on the ground and the roofs.
    let view = cameras.iter().next().and_then(|(tf, p)| match p {
        Projection::Orthographic(o) => Some((tf.translation.truncate() + o.area.min, tf.translation.truncate() + o.area.max)),
        _ => None,
    });
    if let Some((lo, hi)) = view
        && weather.rain > 0.02
    {
        let count = weather.rain * (hi.x - lo.x) * 0.12 * dt;
        let whole = count.floor() as usize + usize::from(fastrand::f32() < count.fract());
        for _ in 0..whole {
            let x = rand(lo.x, hi.x);
            if at(x).is_some() {
                w.ripples.push((x, 0.0, 0.5));
                continue;
            }
            let Some(hit) = map.raycast(Vec2::new(x, hi.y + 50.0), Vec2::new(x, lo.y - 50.0)) else { continue };
            for _ in 0..2 {
                if w.drops.len() >= MAX_DROPS {
                    break;
                }
                w.drops.push(Drop { pos: hit.point + Vec2::Y * 1.5, vel: Vec2::new(rand(-55.0, 55.0) + weather.wind * 40.0, rand(50.0, 120.0)), life: rand(0.15, 0.3), size: rand(1.0, 1.8), solid: false });
            }
        }
    }

    let key = (map.seed, map.revision);
    if w.drips.0 != Some(key) {
        w.drips = (Some(key), drip_points(map));
    }
    if let Some((lo, hi)) = view {
        for &p in w.drips.1.iter().filter(|p| p.x > lo.x && p.x < hi.x && p.y > lo.y && p.y < hi.y + 200.0) {
            if fastrand::f32() < weather.rain * dt * 2.5 && w.drops.len() < MAX_DROPS {
                w.drops.push(Drop { pos: p, vel: Vec2::new(weather.wind * 10.0, -10.0), life: 4.0, size: rand(1.2, 1.9), solid: true });
            }
        }
    }

    for r in &mut w.ripples {
        r.1 += dt;
    }
    for l in &mut w.lights {
        l.1 += dt;
    }
    w.lights.retain(|l| l.1 < l.3 * 4.0);
    if w.lights.len() > 64 {
        let extra = w.lights.len() - 64;
        w.lights.drain(..extra);
    }
    w.ripples.retain(|r| r.1 < 2.0);
    if w.ripples.len() > 160 {
        let extra = w.ripples.len() - 160;
        w.ripples.drain(..extra);
    }
    let mut rings = Vec::new();
    let mut pops = Vec::new();
    w.drops.retain_mut(|d| {
        d.life -= dt;
        d.vel.y -= GRAVITY * dt;
        let next = d.pos + d.vel * dt;
        if d.solid && let Some(hit) = map.raycast(d.pos, next) {
            for _ in 0..2 {
                pops.push(Drop { pos: hit.point + Vec2::Y, vel: Vec2::new(rand(-40.0, 40.0), rand(40.0, 90.0)), life: 0.2, size: 1.1, solid: false });
            }
            return false;
        }
        d.pos = next;
        let level = at(d.pos.x);
        let floor = level.unwrap_or_else(|| map.ground_height(d.pos.x));
        if d.vel.y < 0.0 && d.pos.y < floor {
            if level.is_some() && d.size > 2.0 {
                rings.push((d.pos.x, 0.0, 0.6));
            }
            return false;
        }
        d.life > 0.0
    });
    w.ripples.extend(rings);
    w.drops.extend(pops);

    w.bubbles.retain_mut(|b| {
        b.0 += Vec2::new((t * 9.0 + b.0.y * 0.3).sin() * 12.0, 70.0) * dt;
        b.1 -= dt;
        b.1 > 0.0 && at(b.0.x).is_some_and(|l| b.0.y < l - 1.0)
    });

    let (back, front) = build(map, &depth, w, t, weather.rain, view);
    w.shown = depth;
    // The water behind the ground, so the ground hides its edges. A thin veil of it in front of the soldiers,
    // so who wades in it is in it, with the drops and the wet edges.
    for (mesh, slot, z) in [(back, &mut w.mesh, z::TERRAIN - 1.0), (front, &mut w.front, z::SOLDIERS + 3.0)] {
        match slot {
            Some(handle) => {
                meshes.insert(handle.id(), mesh).ok();
            }
            None => {
                let handle = meshes.add(mesh);
                commands.spawn((Mesh2d(handle.clone()), MeshMaterial2d(materials.add(ColorMaterial::default())), Transform::from_xyz(0.0, 0.0, z)));
                *slot = Some(handle);
            }
        }
    }
}

#[derive(Default)]
struct Quads {
    pos: Vec<[f32; 3]>,
    col: Vec<[f32; 4]>,
    idx: Vec<u32>,
}

impl Quads {
    fn quad(&mut self, p: [Vec2; 4], c: [Vec4; 4]) {
        let base = self.pos.len() as u32;
        for (p, c) in p.iter().zip(c) {
            self.pos.push([p.x, p.y, 0.0]);
            self.col.push(c.to_array());
        }
        self.idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn mesh(self) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.col)
            .with_inserted_indices(Indices::U32(self.idx))
    }
}

/// The water behind the ground, and what goes in front of the soldiers.
fn build(map: &Map, depth: &[f32], w: &Water, t: f32, rain: f32, view: Option<(Vec2, Vec2)>) -> (Mesh, Mesh) {
    let mut back_quads = Quads::default();
    let mut front_quads = Quads::default();
    let mut quad = |p: [Vec2; 4], c: [Vec4; 4]| back_quads.quad(p, c);
    let mut front = |p: [Vec2; 4], c: [Vec4; 4]| front_quads.quad(p, c);
    let (lo, hi) = view.unwrap_or((Vec2::splat(-1e9), Vec2::splat(1e9)));
    let rough = 1.0 + rain * 1.5;
    let lit = |p: Vec2| w.lights.iter().map(|&(at, age, power, last)| power * (-age / last).exp() * (-at.distance(p) / 260.0).exp()).sum::<f32>().min(3.0);
    let flash = Vec4::new(1.0, 0.62, 0.3, 0.0);
    // Murky water under a red sky: dark teal deep down, the sky's glow on top, a bright line where it meets the air.
    let deep = Vec4::new(0.008, 0.014, 0.02, 0.92);
    let top = Vec4::new(0.03, 0.035, 0.045, 0.78);
    let sheen = Vec4::new(0.75, 0.4, 0.2, 0.85);
    let ripples: Vec<(f32, f32, f32)> = w.ripples.iter().copied().filter(|r| r.0 > lo.x - 300.0 && r.0 < hi.x + 300.0).collect();
    let step = map.ground_step;
    let first = ((lo.x / step).floor().max(0.0)) as usize;
    let last = ((hi.x / step).ceil() as usize + 1).min(depth.len() - 1);
    for i in first..last {
        let (d0, d1) = (depth[i], depth[i + 1]);
        if d0.max(d1) < SHOWS {
            continue;
        }
        let (h0, h1) = (map.ground[i], map.ground[i + 1]);
        // A wet column next to a dry one holds its own water line up to the shore.
        let (s0, s1) = match (d0 >= SHOWS, d1 >= SHOWS) {
            (true, true) => (h0 + d0, h1 + d1),
            (true, false) => (h0 + d0, h0 + d0),
            _ => (h1 + d1, h1 + d1),
        };
        let x0 = i as f32 * step;
        let parts = (step / STEP).ceil() as usize;
        for k in 0..parts {
            let (mut x, mut nx) = (x0 + step * k as f32 / parts as f32, x0 + step * (k + 1) as f32 / parts as f32);
            let f = |x: f32| (x - x0) / step;
            let ground = |x: f32| h0 + (h1 - h0) * f(x);
            let level = |x: f32| s0 + (s1 - s0) * f(x);
            let (da, db) = (level(x) - ground(x), level(nx) - ground(nx));
            if da.max(db) <= 0.3 {
                continue;
            }
            // Ends the slice where the ground comes up out of the water, so every layer meets the bank there.
            let shore = x + (nx - x) * da / (da - db);
            if da < 0.0 {
                x = shore;
            } else if db < 0.0 {
                nx = shore;
            }
            let (dep0, dep1) = ((level(x) - ground(x)).max(0.0), (level(nx) - ground(nx)).max(0.0));
            // Waves need depth: calm in the shallows and at the shores.
            let wave = |x: f32, d: f32| surface(x, t, rough, &ripples) * (d / 12.0).clamp(0.0, 1.0);
            let (y0, y1) = (level(x) + wave(x, dep0), level(nx) + wave(nx, dep1));
            // Down to the ground under the water, so the dirt below the pool floor is not tinted.
            let (b0, b1) = (ground(x).min(y0), ground(nx).min(y1));
            let shade = |b: f32, y: f32| deep.lerp(top, 1.0 - ((y - b) / 40.0).clamp(0.0, 1.0));
            quad([Vec2::new(x, b0), Vec2::new(nx, b1), Vec2::new(nx, y1), Vec2::new(x, y0)], [shade(b0, y0), shade(b1, y1), top, top]);
            // The veil and the water line thin out to nothing at the bank, so they have no edge of their own.
            let veil = |d: f32| Vec4::new(0.03, 0.045, 0.06, 0.5 * (d / 20.0).clamp(0.0, 1.0));
            let (v0, v1) = (veil(dep0), veil(dep1));
            front([Vec2::new(x, b0), Vec2::new(nx, b1), Vec2::new(nx, y1 - 1.0), Vec2::new(x, y0 - 1.0)], [v0.with_w(v0.w * 1.4), v1.with_w(v1.w * 1.4), v1, v0]);
            let line = |d: f32| (sheen * 0.8).with_w(0.5 * (d / 3.0).clamp(0.0, 1.0));
            let (n0, n1) = (line(dep0), line(dep1));
            front([Vec2::new(x, y0 - 1.0), Vec2::new(nx, y1 - 1.0), Vec2::new(nx, y1 + 0.6), Vec2::new(x, y0 + 0.6)], [n0, n1, n1, n0]);
            if dep0.max(dep1) < 1.0 {
                continue;
            }
            // The bright edge is brighter where a wave crest catches the light.
            let glint = |y: f32, base: f32| sheen.with_w(sheen.w * (0.55 + 0.45 * ((y - base) / 2.0).clamp(-1.0, 1.0)));
            let (l0, l1) = (lit(Vec2::new(x, y0)), lit(Vec2::new(nx, y1)));
            let taper = |g: Vec4, d: f32| g.with_w(g.w * (d / 2.0).clamp(0.0, 1.0));
            let (g0, g1) = (taper(glint(y0, level(x)) + flash * l0 * 0.4, dep0), taper(glint(y1, level(nx)) + flash * l1 * 0.4, dep1));
            // A flash nearby shows as a bright column mirrored down into the water.
            if l0.max(l1) > 0.03 {
                let column = |l: f32| (flash * 0.9).with_w((l * 0.5).min(0.85));
                let (c0, c1) = (column(l0), column(l1));
                quad([Vec2::new(x, b0.max(y0 - 70.0)), Vec2::new(nx, b1.max(y1 - 70.0)), Vec2::new(nx, y1), Vec2::new(x, y0)], [c0.with_w(0.0), c1.with_w(0.0), c1, c0]);
            }
            quad([Vec2::new(x, y0 - 1.2), Vec2::new(nx, y1 - 1.2), Vec2::new(nx, y1 + 1.0), Vec2::new(x, y0 + 1.0)], [g0, g1, g1, g0]);
            // The red sky mirrored in the top of the water, fading with depth.
            let band = Vec4::new(0.32, 0.15, 0.07, 0.55);
            let fade = |b: f32, y: f32| band.with_w(band.w * (1.0 - (y - 1.2 - b) / 22.0).clamp(0.0, 1.0));
            quad([Vec2::new(x, b0.max(y0 - 22.0)), Vec2::new(nx, b1.max(y1 - 22.0)), Vec2::new(nx, y1 - 1.2), Vec2::new(x, y0 - 1.2)], [fade(b0.max(y0 - 22.0), y0), fade(b1.max(y1 - 22.0), y1), band, band]);
            // Glints that come and go on the swell.
            let cell = (x / 24.0).floor();
            let phase = (cell * 12.9898).sin() * 43758.5;
            let shine = ((t * (0.7 + phase.fract().abs()) + phase).sin() * 0.5 + 0.5).powi(6);
            let under = 3.0 + (phase * 0.37).fract().abs() * 8.0;
            if shine > 0.05 && b0.max(b1) < y0.min(y1) - under - 2.0 {
                let g = sheen.with_w(0.5 * shine);
                quad([Vec2::new(x + 1.0, y0 - under - 0.8), Vec2::new(nx - 1.0, y1 - under - 0.8), Vec2::new(nx - 1.0, y1 - under + 0.8), Vec2::new(x + 1.0, y0 - under + 0.8)], [g; 4]);
            }
        }
    }
    // Wet tops of the ground, roofs and ledges catch the red sky in the rain.
    if rain > 0.05 {
        let wet = Vec4::new(0.7, 0.4, 0.24, 0.3 * rain);
        for s in map.segments.iter().filter(|s| s.normal.y > 0.6 && s.a.x.max(s.b.x) > lo.x && s.a.x.min(s.b.x) < hi.x && s.a.y < hi.y && s.a.y > lo.y - 100.0) {
            if water_at(map, depth, (s.a.x + s.b.x) * 0.5).is_some_and(|l| s.a.y.max(s.b.y) < l) {
                continue;
            }
            let d = -s.normal * 1.6;
            let (wa, wb) = (wet + flash * lit(s.a) * 0.35, wet + flash * lit(s.b) * 0.35);
            front([s.a + d, s.b + d, s.b, s.a], [wa.with_w(0.0), wb.with_w(0.0), wb, wa]);
        }
    }
    let drop = Vec4::new(0.42, 0.45, 0.5, 0.6);
    for d in &w.drops {
        let along = d.vel.normalize_or(Vec2::Y) * (d.size + d.vel.length() * 0.012);
        let side = along.perp().normalize_or_zero() * d.size * 0.5;
        let c = drop.with_w(drop.w * (d.life * 4.0).min(1.0));
        front([d.pos - along - side, d.pos - along + side, d.pos + along + side, d.pos + along - side], [c; 4]);
    }
    let bubble = Vec4::new(0.5, 0.58, 0.65, 0.55);
    for &(p, left) in &w.bubbles {
        let r = 1.6 + (3.0 - left) * 0.5;
        let c = bubble.with_w(bubble.w * left.min(1.0));
        front([p + Vec2::new(-r, 0.0), p + Vec2::new(0.0, -r), p + Vec2::new(r, 0.0), p + Vec2::new(0.0, r)], [c; 4]);
    }
    (back_quads.mesh(), front_quads.mesh())
}

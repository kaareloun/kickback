//! Trees and bushes on the open ground. Client only, placed from the map seed. They sway in the
//! wind, shed leaves when shot through or pushed aside, and blasts strip them.

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use kickback_sim::{Event, map::Map};

use crate::soldier_view::{Shape, SoldierArt, rgb, tone};
use crate::{Scatter, ScatterKind, Sim, SimEvent, z};

/// Blasts strip leaves this far away.
const BLAST_REACH: f32 = 150.0;
const BOMB_REACH: f32 = 700.0;

pub struct NaturePlugin;

impl Plugin for NaturePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (grow, disturb, sway).chain().run_if(resource_exists::<SoldierArt>));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Broadleaf,
    Autumn,
    Pine,
    Bush,
}

/// One plant. The entity is the leaves (a whole bush, or a tree crown); trunks do not move.
#[derive(Component)]
struct Plant {
    kind: Kind,
    base: Vec2,
    /// The leafy part as a circle, for bullets and blasts.
    center: Vec2,
    radius: f32,
    leaf: Vec3,
    /// Lean from being pushed or shot, springs back.
    lean: f32,
    lean_vel: f32,
    trunk: Option<Entity>,
}

/// Places plants on open, flat-ish ground away from houses and the bomb sites.
fn spots(map: &Map, rng: &mut fastrand::Rng, every: (f32, f32), clear: f32) -> Vec<f32> {
    let open = |x: f32| {
        let flat = (map.ground_height(x - 15.0) - map.ground_height(x + 15.0)).abs() < 16.0;
        let houses = map.backdrops.iter().chain(map.bases.iter()).all(|(lo, hi)| x < lo.x - clear || x > hi.x + clear);
        let covers = map.covers.iter().all(|(lo, hi)| x < lo.x - 30.0 || x > hi.x + 30.0);
        let sites = map.sites.iter().all(|s| (s.x - x).abs() > 160.0);
        flat && houses && covers && sites
    };
    let mut out = Vec::new();
    let mut x = 120.0 + rng.f32() * every.1;
    while x < map.width - 120.0 {
        if open(x) {
            out.push(x);
        }
        x += every.0 + rng.f32() * (every.1 - every.0);
    }
    out
}

fn grow(
    mut commands: Commands,
    sim: Res<Sim>,
    art: Res<SoldierArt>,
    mut grown: Local<Option<u64>>,
    plants: Query<(Entity, &Plant)>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let map = &sim.0.map;
    if *grown == Some(map.seed) {
        return;
    }
    *grown = Some(map.seed);
    for (e, p) in &plants {
        commands.entity(e).despawn();
        if let Some(t) = p.trunk {
            commands.entity(t).despawn();
        }
    }
    let mut rng = fastrand::Rng::with_seed(map.seed ^ 0x7AEE);
    let mut spawn = |rng: &mut fastrand::Rng, kind: Kind, x: f32, depth: f32| {
        let base = Vec2::new(x, map.ground_height(x) - 2.0);
        let (trunk, crown, center, radius, leaf) = plant(rng, kind);
        let trunk = trunk.map(|t| {
            commands
                .spawn((Mesh2d(meshes.add(t.mesh())), MeshMaterial2d(art.lit.clone()), Transform::from_translation(base.extend(depth - 0.01))))
                .id()
        });
        commands.spawn((
            Mesh2d(meshes.add(crown.mesh())),
            MeshMaterial2d(art.lit.clone()),
            Transform::from_translation(base.extend(depth)),
            Plant { kind, base, center: base + center, radius, leaf, lean: 0.0, lean_vel: 0.0, trunk },
        ));
    };
    for x in spots(map, &mut rng, (260.0, 600.0), 60.0) {
        let kind = match rng.f32() {
            r if r < 0.62 => Kind::Broadleaf,
            r if r < 0.8 => Kind::Autumn,
            _ => Kind::Pine,
        };
        let depth = z::BACKDROPS + 2.0 + rng.f32();
        spawn(&mut rng, kind, x, depth);
    }
    for x in spots(map, &mut rng, (110.0, 330.0), 40.0) {
        // Most bushes stand behind the fighters. Low ones in front hide a crouching soldier, not a standing one.
        let depth = if rng.f32() < 0.3 { z::SOLDIERS + 1.2 } else { z::BACKDROPS + 4.0 + rng.f32() };
        spawn(&mut rng, Kind::Bush, x, depth);
    }
}

/// A rough round blob of leaves.
fn blob(rng: &mut fastrand::Rng, c: Vec2, r: Vec2) -> Vec<Vec2> {
    let n = 14;
    let phase = rng.f32() * TAU;
    let lobes = 4.0 + rng.u32(0..3) as f32;
    (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * TAU;
            let k = 1.0 + 0.13 * (a * lobes + phase).sin() + 0.06 * (rng.f32() - 0.5);
            c + Vec2::new(a.cos() * r.x, a.sin() * r.y) * k
        })
        .collect()
}

/// Leaves are darker deep inside and low down, bright on top where the sky reaches.
fn leaves(shape: &mut Shape, rng: &mut fastrand::Rng, color: LinearRgba, center: Vec2, size: Vec2, count: usize) {
    for layer in 0..3 {
        let light = [0.55, 0.8, 1.05][layer];
        let spread = [1.0, 0.85, 0.6][layer];
        for _ in 0..count {
            let off = Vec2::new((rng.f32() - 0.5) * 2.0, (rng.f32() - 0.5) * 2.0 + 0.25 * layer as f32) * size * spread * 0.62;
            let r = size * (0.32 + 0.18 * rng.f32()) * [1.0, 0.85, 0.65][layer];
            let c = center + off;
            let pts = blob(rng, c, r);
            let hue = tone(color, light * (0.88 + 0.24 * rng.f32()));
            let (y0, y1) = (c.y - r.y, c.y + r.y);
            shape.fill(&pts, move |p| tone(hue, 0.78 + 0.35 * ((p.y - y0) / (y1 - y0)).clamp(0.0, 1.0)));
        }
    }
}

/// Builds one plant around its foot at (0, 0): the trunk (trees only), the crown or bush, and the
/// crown's circle and leaf colour.
fn plant(rng: &mut fastrand::Rng, kind: Kind) -> (Option<Shape>, Shape, Vec2, f32, Vec3) {
    let bark = tone(rgb(0.16, 0.12, 0.09), 0.8 + 0.3 * rng.f32());
    let jitter = |rng: &mut fastrand::Rng, c: (f32, f32, f32)| rgb(c.0 * (0.85 + 0.3 * rng.f32()), c.1 * (0.85 + 0.3 * rng.f32()), c.2);
    let mut crown = Shape::default();
    let leaf = match kind {
        Kind::Broadleaf => jitter(rng, (0.20, 0.30, 0.10)),
        Kind::Autumn => jitter(rng, (0.55, 0.27, 0.07)),
        Kind::Pine => jitter(rng, (0.10, 0.19, 0.11)),
        Kind::Bush => jitter(rng, (0.21, 0.29, 0.11)),
    };
    let leaf3 = Vec3::new(leaf.red, leaf.green, leaf.blue);
    if kind == Kind::Bush {
        let w = 18.0 + rng.f32() * 16.0;
        let h = 11.0 + rng.f32() * 9.0;
        leaves(&mut crown, rng, leaf, Vec2::new(0.0, h * 0.75), Vec2::new(w, h), 4);
        return (None, crown, Vec2::new(0.0, h * 0.8), w, leaf3);
    }
    let height = 120.0 + rng.f32() * 80.0;
    let lean = (rng.f32() - 0.5) * 0.12;
    let mut trunk = Shape::default();
    let top = Vec2::new(lean * height, height * 0.78);
    let side = |t: f32, w: f32| Vec2::new(lean * height * t * t, height * 0.78 * t) + Vec2::X * w;
    let n = 8;
    let mut pts: Vec<Vec2> = (0..=n).map(|i| i as f32 / n as f32).map(|t| side(t, 4.5 * (1.0 - t) + 1.6)).collect();
    pts.extend((0..=n).rev().map(|i| i as f32 / n as f32).map(|t| side(t, -(4.5 * (1.0 - t) + 1.6) - 1.5 * (1.0 - t).powi(4))));
    trunk.inked(&pts, move |p| tone(bark, 0.75 + 0.5 * (p.x / 6.0 + 0.5).clamp(0.0, 1.0)));
    // A few limbs reaching up into the crown.
    for k in 0..3 {
        let t = 0.45 + 0.15 * k as f32;
        let from = side(t, 0.0);
        let dir = Vec2::from_angle(PI * 0.5 + (if k % 2 == 0 { -1.0 } else { 1.0 }) * (0.5 + rng.f32() * 0.4));
        let to = from + dir * height * (0.18 + rng.f32() * 0.1);
        let across = dir.perp();
        trunk.inked(&[from + across * 1.6, to + across * 0.5, to - across * 0.5, from - across * 1.6], move |_| bark);
    }
    let (center, size) = match kind {
        Kind::Pine => (top + Vec2::Y * height * 0.02, Vec2::new(height * 0.2, height * 0.42)),
        _ => (top, Vec2::new(height * (0.26 + rng.f32() * 0.08), height * 0.3)),
    };
    if kind == Kind::Pine {
        // Tiers of needles, narrower going up.
        for tier in 0..5 {
            let t = tier as f32 / 5.0;
            let y = center.y - size.y + t * size.y * 1.6;
            let w = size.x * (1.0 - t * 0.75);
            let h = size.y * 0.5;
            let hue = tone(leaf, 0.75 + 0.3 * t);
            let pts = [
                Vec2::new(center.x - w, y),
                Vec2::new(center.x - w * 0.45, y - 3.0),
                Vec2::new(center.x, y - 1.0),
                Vec2::new(center.x + w * 0.45, y - 3.0),
                Vec2::new(center.x + w, y),
                Vec2::new(center.x, y + h),
            ];
            crown.inked(&pts, move |p| tone(hue, 0.8 + 0.3 * ((p.y - y) / h).clamp(0.0, 1.0)));
        }
    } else {
        leaves(&mut crown, rng, leaf, center, size, 6);
    }
    (Some(trunk), crown, center, size.x.max(size.y), leaf3)
}

/// Bullets through the leaves and soldiers walking through bushes shake them and knock leaves off.
/// Blasts strip a plant bare, and a crater under it takes it away.
fn disturb(
    mut commands: Commands,
    sim: Res<Sim>,
    mut events: MessageReader<SimEvent>,
    mut scatter: MessageWriter<Scatter>,
    mut plants: Query<(Entity, &mut Plant)>,
    mut last: Local<HashMap<u32, Vec2>>,
    time: Res<Time>,
) {
    let dt = time.delta_secs().min(0.05);
    let world = &sim.0;
    let blasts: Vec<(Vec2, f32)> = events
        .read()
        .filter_map(|SimEvent(e)| match *e {
            Event::Explosion { pos, .. } => Some((pos, BLAST_REACH)),
            Event::BombExploded { pos } => Some((pos, BOMB_REACH)),
            _ => None,
        })
        .collect();
    let leaves_of = |p: &Plant, push: Vec2| {
        let r = Vec2::splat(p.radius * 0.7);
        Scatter { kind: ScatterKind::Leaves(p.leaf), min: p.center - r, max: p.center + r, push }
    };
    for (entity, mut p) in &mut plants {
        let sunk = world.map.ground_height(p.base.x) < p.base.y - 8.0;
        let blasted = blasts.iter().find(|(at, reach)| at.distance(p.center) < reach + p.radius);
        if sunk || blasted.is_some() {
            let push = blasted.map_or(Vec2::Y * 80.0, |(at, _)| (p.center - *at).normalize_or(Vec2::Y) * 300.0);
            scatter.write(leaves_of(&p, push));
            commands.entity(entity).despawn();
            // A blasted tree stands bare; a crater takes the trunk too.
            if sunk && let Some(t) = p.trunk {
                commands.entity(t).despawn();
            }
            continue;
        }
        for b in &world.bullets {
            let Some(&from) = last.get(&b.id) else { continue };
            let d = b.pos - from;
            let t = ((p.center - from).dot(d) / d.length_squared().max(1.0)).clamp(0.0, 1.0);
            if (from + d * t).distance(p.center) < p.radius * 0.8 {
                p.lean_vel += d.x.signum() * 1.2;
                if fastrand::f32() < 0.5 {
                    let mut s = leaves_of(&p, b.vel.normalize_or_zero() * 90.0);
                    let at = from + d * t;
                    (s.min, s.max) = (at - Vec2::splat(6.0), at + Vec2::splat(6.0));
                    scatter.write(s);
                }
            }
        }
        if p.kind == Kind::Bush {
            for s in world.soldiers.iter().filter(|s| s.alive && s.vel.x.abs() > 40.0) {
                if (s.pos.x - p.base.x).abs() < p.radius && (s.pos.y - p.base.y).abs() < 20.0 {
                    p.lean_vel += s.vel.x * 0.045 * dt;
                    if fastrand::f32() < 0.02 {
                        scatter.write(leaves_of(&p, Vec2::new(s.vel.x * 0.3, 40.0)));
                    }
                }
            }
        }
    }
    *last = world.bullets.iter().map(|b| (b.id, b.pos)).collect();
}

/// Wind sway plus a spring back from pushes, bending from the foot of a bush or the top of a trunk.
fn sway(time: Res<Time>, mut plants: Query<(&mut Plant, &mut Transform)>) {
    let dt = time.delta_secs().min(0.05);
    let t = time.elapsed_secs();
    for (mut p, mut tf) in &mut plants {
        let accel = -60.0 * p.lean - 7.0 * p.lean_vel;
        p.lean_vel += accel * dt;
        p.lean = (p.lean + p.lean_vel * dt).clamp(-0.35, 0.35);
        let gust = 0.5 + 0.5 * (t * 0.31 + p.base.x * 0.0007).sin();
        let wind = (t * 1.3 + p.base.x * 0.013).sin() * 0.025 * (0.4 + gust) + 0.012 * gust;
        let stiff = if p.kind == Kind::Bush { 1.0 } else { 0.35 };
        let angle = -(wind + p.lean) * stiff;
        // Trees bend at the crown's base, bushes at the ground.
        let pivot = if p.kind == Kind::Bush { Vec2::ZERO } else { p.center - p.base - Vec2::Y * p.radius * 0.6 };
        let rot = Vec2::from_angle(angle);
        let at = p.base + pivot - rot.rotate(pivot);
        tf.translation.x = at.x;
        tf.translation.y = at.y;
        tf.rotation = Quat::from_rotation_z(angle);
    }
}

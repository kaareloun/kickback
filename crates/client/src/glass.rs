//! Window glass in the back walls of houses. Client only: every client breaks the same panes
//! from the same bullets and blasts, so the sim and the protocol stay as they are.

use std::collections::HashMap;

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kickback_sim::{Event, map::Map};

use crate::{Scatter, ScatterKind, Sim, SimEvent, z};

// Must match the windows in terrain.wesl.
const STOREY: f32 = 210.0;
const WINDOW_EVERY: f32 = 150.0;
const WINDOW_X: (f32, f32) = (50.0, 100.0);
const WINDOW_Y: (f32, f32) = (85.0, 165.0);
const FRAME: f32 = 3.0;
const BLAST_REACH: f32 = 230.0;
const BOMB_REACH: f32 = 900.0;

pub struct GlassPlugin;

impl Plugin for GlassPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, break_panes);
    }
}

struct Pane {
    min: Vec2,
    max: Vec2,
    broken: bool,
}

#[derive(Default)]
struct Glass {
    map: Option<(u64, u32)>,
    panes: Vec<Pane>,
    /// Where each bullet was last frame.
    bullets: HashMap<u32, Vec2>,
    mesh: Option<Handle<Mesh>>,
}

fn panes_of(map: &Map) -> Vec<Pane> {
    let mut panes = Vec::new();
    for &(min, max) in &map.backdrops {
        let mut floor = 0.0;
        while floor + WINDOW_Y.1 <= max.y - min.y {
            let mut x = min.x + WINDOW_X.0;
            while x + FRAME < max.x {
                let lo = Vec2::new(x + FRAME, min.y + floor + WINDOW_Y.0 + FRAME);
                let hi = Vec2::new((x + WINDOW_X.1 - WINDOW_X.0 - FRAME).min(max.x), min.y + floor + WINDOW_Y.1 - FRAME);
                panes.push(Pane { min: lo, max: hi, broken: false });
                x += WINDOW_EVERY;
            }
            floor += STOREY;
        }
    }
    panes
}

/// Slab test: does the segment a..b pass through the box?
fn crosses(a: Vec2, b: Vec2, min: Vec2, max: Vec2) -> bool {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, v, lo, hi) in [(a.x, d.x, min.x, max.x), (a.y, d.y, min.y, max.y)] {
        if v.abs() < 1e-6 {
            if p < lo || p > hi {
                return false;
            }
            continue;
        }
        let (u0, u1) = ((lo - p) / v, (hi - p) / v);
        t0 = t0.max(u0.min(u1));
        t1 = t1.min(u0.max(u1));
    }
    t0 <= t1
}

#[allow(clippy::too_many_arguments)]
fn break_panes(
    mut commands: Commands,
    sim: Res<Sim>,
    mut events: MessageReader<SimEvent>,
    mut scatter: MessageWriter<Scatter>,
    mut glass: Local<Glass>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    let map = &sim.0.map;
    let mut changed = false;
    let key = (map.seed, map.revision);
    if glass.map.map(|k| k.0) != Some(map.seed) {
        glass.panes = panes_of(map);
        glass.bullets.clear();
        changed = true;
    } else if glass.map != Some(key) {
        // A house fell in: its panes go with it.
        for pane in glass.panes.iter_mut().filter(|p| !p.broken) {
            let stands = map.backdrops.iter().any(|(lo, hi)| pane.min.x >= lo.x - 1.0 && pane.max.x <= hi.x + 1.0 && pane.max.y <= hi.y);
            if !stands {
                pane.broken = true;
                scatter.write(Scatter { kind: ScatterKind::Glass, min: pane.min, max: pane.max, push: Vec2::new(0.0, -60.0) });
                changed = true;
            }
        }
    }
    glass.map = Some(key);

    let mut smash = |glass: &mut Glass, hit: &dyn Fn(&Pane) -> Option<Vec2>| {
        for pane in glass.panes.iter_mut().filter(|p| !p.broken) {
            if let Some(push) = hit(pane) {
                pane.broken = true;
                changed = true;
                scatter.write(Scatter { kind: ScatterKind::Glass, min: pane.min, max: pane.max, push });
            }
        }
    };
    for SimEvent(event) in events.read() {
        let (pos, reach) = match *event {
            Event::Explosion { pos, .. } => (pos, BLAST_REACH),
            Event::BombExploded { pos } => (pos, BOMB_REACH),
            _ => continue,
        };
        smash(&mut glass, &|p: &Pane| {
            let near = pos.clamp(p.min, p.max);
            (near.distance(pos) < reach).then(|| (near - pos).normalize_or(Vec2::Y) * 260.0)
        });
    }
    let bullets: Vec<(u32, Vec2, Vec2)> = sim.0.bullets.iter().map(|b| (b.id, b.pos, b.vel)).collect();
    let mut seen = HashMap::new();
    for (id, pos, vel) in bullets {
        if let Some(&from) = glass.bullets.get(&id) {
            smash(&mut glass, &|p: &Pane| crosses(from, pos, p.min, p.max).then(|| vel.normalize_or_zero() * 140.0));
        }
        seen.insert(id, pos);
    }
    glass.bullets = seen;

    if glass.mesh.is_none() {
        let handle = meshes.add(build(&glass.panes));
        commands.spawn((
            Mesh2d(handle.clone()),
            MeshMaterial2d(materials.add(ColorMaterial::default())),
            Transform::from_xyz(0.0, 0.0, z::BACKDROPS + 0.5),
        ));
        glass.mesh = Some(handle);
    }
    if changed && let Some(handle) = &glass.mesh {
        meshes.insert(handle.id(), build(&glass.panes)).ok();
    }
}

fn build(panes: &[Pane]) -> Mesh {
    let (mut pos, mut col, mut idx) = (Vec::new(), Vec::new(), Vec::new());
    let mut tri = |pts: [Vec2; 3], c: [Vec4; 3]| {
        let base = pos.len() as u32;
        for (p, c) in pts.iter().zip(c) {
            pos.push([p.x, p.y, 0.0]);
            col.push(c.to_array());
        }
        idx.extend([base, base + 1, base + 2]);
    };
    for pane in panes {
        let (lo, hi) = (pane.min, pane.max);
        let size = hi - lo;
        if pane.broken {
            // Jagged shards left in the frame.
            let seed = (lo.x * 0.37 + lo.y * 0.11).sin() * 43758.5;
            let r = |k: f32| ((seed + k * 12.9898).sin() * 43758.5).fract().abs();
            let shard = Vec4::new(0.55, 0.62, 0.68, 0.32);
            for (k, (corner, dx, dy)) in [(lo, 1.0, 1.0), (Vec2::new(hi.x, lo.y), -1.0, 1.0), (hi, -1.0, -1.0), (Vec2::new(lo.x, hi.y), 1.0, -1.0)].into_iter().enumerate() {
                let k = k as f32;
                let a = corner + Vec2::new(dx * size.x * (0.2 + 0.4 * r(k)), 0.0);
                let b = corner + Vec2::new(0.0, dy * size.y * (0.15 + 0.35 * r(k + 4.0)));
                tri([corner, a, b], [shard, shard, shard.with_w(0.12)]);
            }
            continue;
        }
        // Sky seen through dusty glass: clearer at the top, dirt at the bottom, two streaks of reflection.
        let top = Vec4::new(0.55, 0.62, 0.70, 0.16);
        let bottom = Vec4::new(0.20, 0.19, 0.17, 0.42);
        let (a, b, c, d) = (lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y));
        tri([a, b, c], [bottom, bottom, top]);
        tri([a, c, d], [bottom, top, top]);
        let glint = Vec4::new(1.0, 0.85, 0.7, 0.22);
        for (at, w) in [(0.25, 0.16), (0.55, 0.07)] {
            let x0 = lo.x + size.x * at;
            let p = [Vec2::new(x0, hi.y), Vec2::new(x0 + size.x * w, hi.y), Vec2::new(x0 + size.x * w - size.y * 0.35, lo.y), Vec2::new(x0 - size.y * 0.35, lo.y)];
            let p = p.map(|v| v.clamp(lo, hi));
            let fade = glint.with_w(0.0);
            tri([p[0], p[1], p[2]], [glint, glint, fade]);
            tri([p[0], p[2], p[3]], [glint, fade, fade]);
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col)
        .with_inserted_indices(Indices::U32(idx))
}

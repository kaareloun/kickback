//! Tiled roofs behind the parapets of the lower houses. Blasts send the tiles sliding, and the roof comes down with the
//! room under it. Client only, placed from the map seed. It follows `Map::hits`, so who joins later sees the same roof.

use bevy::{camera::visibility::NoFrustumCulling, prelude::*};
use kickback_sim::{biome::{self, Biome}, map::Map, place::Place};

use crate::{
    Noise, NoiseKind, Scatter, ScatterKind, Sim,
    camera::MainCamera,
    collapse_view::Falling,
    fx::{Batch, empty_mesh, srgb, tone},
    lighting::{PropMaterial, WritesDepth},
    terrain::stroke,
    z,
};

const TILE: Vec2 = Vec2::new(12.0, 11.0);
const HEIGHT: f32 = 72.0;
/// How far the eaves reach over the walls.
const OVER: f32 = 20.0;
const GRAVITY: f32 = 900.0;

pub struct RoofsPlugin;

impl Plugin for RoofsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Roofs>().add_systems(Startup, setup).add_systems(Update, (place, slide, draw).chain());
    }
}

#[derive(Component)]
struct RoofMesh;

#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Firm,
    /// It lets go after these seconds.
    Loose(f32),
    Free,
}

struct Tile {
    room: u16,
    /// Middle of its lower edge.
    pos: Vec2,
    vel: Vec2,
    angle: f32,
    spin: f32,
    shade: f32,
    hold: Hold,
    /// It slides on the roof until it is under this height.
    eave: f32,
}

struct Timber {
    room: u16,
    from: Vec2,
    to: Vec2,
    width: f32,
}

struct Roof {
    min: Vec2,
    max: Vec2,
    color: Vec4,
    snow: f32,
    tiles: Vec<Tile>,
    timbers: Vec<Timber>,
    falling: Vec<Stick>,
}

/// A piece of a rafter on its way down.
struct Stick {
    mid: Vec2,
    half: Vec2,
    vel: Vec2,
    spin: f32,
    width: f32,
}

impl Timber {
    fn drop(&self, vel: Vec2) -> Stick {
        Stick { mid: (self.from + self.to) * 0.5, half: (self.to - self.from) * 0.5, vel, spin: (fastrand::f32() - 0.5) * 9.0, width: self.width }
    }
}

#[derive(Resource, Default)]
struct Roofs {
    seed: Option<u64>,
    hits: usize,
    roofs: Vec<Roof>,
}

fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut props: ResMut<Assets<PropMaterial>>) {
    commands.spawn((
        RoofMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(props.add(PropMaterial { base: ColorMaterial::default(), extension: WritesDepth {} })),
        Transform::from_xyz(0.0, 0.0, z::BACKDROPS + 0.7),
        NoFrustumCulling,
    ));
}

fn build(map: &Map) -> Vec<Roof> {
    if matches!(Place::of(map.seed), Place::HighRise | Place::Trenches) {
        return Vec::new();
    }
    let mut roofs = Vec::new();
    for (i, b) in map.buildings.iter().enumerate().filter(|(_, b)| b.storeys <= 3) {
        // Houses that mirror each other look alike.
        let twin = (b.backdrop.0.x + b.backdrop.1.x - map.width).abs() as u64;
        let mut rng = fastrand::Rng::with_seed(map.seed ^ twin.wrapping_mul(0x9E37));
        let first = b.rooms.1 - b.bays as u16;
        let rooms = &map.structure.rooms;
        let room_at = |x: f32| (first..b.rooms.1).rfind(|&r| x > rooms[r as usize].min.x - 8.0).unwrap_or(first);
        let deck = b.levels[b.storeys as usize];
        let (min, max) = (Vec2::new(b.backdrop.0.x - OVER, deck + 1.0), Vec2::new(b.backdrop.1.x + OVER, deck + HEIGHT));
        let top = |x: f32| ((x - min.x).min(max.x - x) * 1.05).clamp(0.0, HEIGHT);
        // Old shells tore these holes.
        let holes: [(Vec2, f32); 2] = std::array::from_fn(|_| (Vec2::new(min.x + (max.x - min.x) * rng.f32(), min.y + HEIGHT * (0.3 + 0.7 * rng.f32())), 12.0 + 17.0 * rng.f32()));
        let mut tiles = Vec::new();
        for row in 0..(HEIGHT / (TILE.y - 2.0)) as usize {
            let y = row as f32 * (TILE.y - 2.0);
            let mut x = min.x + if row % 2 == 0 { TILE.x * 0.5 } else { TILE.x };
            while x < max.x {
                let pos = Vec2::new(x, min.y + y);
                let torn = holes.iter().any(|(at, r)| at.distance(pos) < r * (0.8 + 0.4 * rng.f32()));
                if top(x) > y + 4.0 && !torn && rng.f32() > 0.03 {
                    let tilt = if rng.f32() < 0.08 { (rng.f32() - 0.5) * 0.5 } else { 0.0 };
                    tiles.push(Tile { room: room_at(x), pos, vel: Vec2::ZERO, angle: tilt, spin: 0.0, shade: 0.72 + 0.45 * rng.f32(), hold: Hold::Firm, eave: min.y });
                }
                x += TILE.x;
            }
        }
        let mut timbers = Vec::new();
        let mut rib = |from: Vec2, to: Vec2, width: f32| {
            let parts = (from.distance(to) / 26.0).ceil().max(1.0) as usize;
            for k in 0..parts {
                let at = |k: usize| from.lerp(to, k as f32 / parts as f32);
                timbers.push(Timber { room: room_at((at(k).x + at(k + 1).x) * 0.5), from: at(k), to: at(k + 1), width });
            }
        };
        let ribs = ((max.x - min.x) / 25.0).round();
        for k in 0..=ribs as usize {
            let x = min.x + (max.x - min.x) * k as f32 / ribs;
            if top(x) > 8.0 {
                rib(Vec2::new(x, min.y), Vec2::new(x, min.y + top(x)), 3.4);
            }
        }
        for y in [18.0, 36.0, 54.0] {
            rib(Vec2::new(min.x + y / 1.05, min.y + y), Vec2::new(max.x - y / 1.05, min.y + y), 1.8);
        }
        let hip = HEIGHT / 1.05;
        rib(Vec2::new(min.x + hip, max.y), Vec2::new(max.x - hip, max.y), 5.0);
        rib(min, Vec2::new(min.x + hip, max.y), 4.0);
        rib(Vec2::new(max.x, min.y), Vec2::new(max.x - hip, max.y), 4.0);
        let color = [srgb(0.36, 0.2, 0.155), srgb(0.31, 0.215, 0.175), srgb(0.25, 0.255, 0.275)][(twin as usize + i.min(map.buildings.len() - 1 - i)) % 3];
        let snow = biome::weights(map, (min.x + max.x) * 0.5)[Biome::Winter as usize];
        roofs.push(Roof { min, max, color, snow, tiles, timbers, falling: Vec::new() });
    }
    roofs
}

fn dirt(c: Vec4) -> Vec3 {
    c.truncate() * 0.8
}

/// Builds the roofs of a new map, then lets the blasts since the last frame work on them.
fn place(sim: Res<Sim>, mut roofs: ResMut<Roofs>, mut noise: MessageWriter<Noise>) {
    let map = &sim.0.map;
    let fresh = roofs.seed != Some(map.seed) || roofs.hits > map.hits.len();
    if fresh {
        *roofs = Roofs { seed: Some(map.seed), hits: 0, roofs: build(map) };
    }
    let Roofs { hits, roofs, .. } = &mut *roofs;
    for h in map.hits[*hits..].iter().filter(|h| h.radius > 10.0) {
        for roof in roofs.iter_mut() {
            let far = h.pos.distance(h.pos.clamp(roof.min, roof.max));
            if far > h.radius * 2.6 {
                continue;
            }
            let mut loose = 0;
            for t in roof.tiles.iter_mut().filter(|t| t.hold == Hold::Firm) {
                let d = t.pos.distance(h.pos);
                let near = 1.0 - d / (h.radius * 1.25);
                if near > 0.0 {
                    let away = (t.pos - h.pos).normalize_or(Vec2::Y);
                    (t.vel, t.spin, t.hold) = (away * (120.0 + 420.0 * near) + Vec2::Y * 140.0, (fastrand::f32() - 0.5) * 22.0, Hold::Free);
                } else if fastrand::f32() < 0.75 * (1.0 - d / (h.radius * 2.8)).max(0.0) {
                    t.hold = Hold::Loose(0.1 + d / 500.0 + fastrand::f32() * 1.1);
                } else {
                    continue;
                }
                loose += 1;
            }
            roof.timbers.retain(|b| {
                let mid = (b.from + b.to) * 0.5;
                let keep = mid.distance(h.pos) > h.radius * 0.95;
                if !keep && !fresh {
                    roof.falling.push(b.drop((mid - h.pos).normalize_or(Vec2::Y) * 300.0 + Vec2::Y * 80.0));
                }
                keep
            });
            if fresh {
                roof.tiles.retain(|t| t.hold == Hold::Firm);
            } else if loose > 3 {
                noise.write(Noise { kind: NoiseKind::Tiles, pos: h.pos.clamp(roof.min, roof.max), volume: (0.3 + loose as f32 * 0.02).min(0.9) });
            }
        }
    }
    *hits = map.hits.len();
    for roof in roofs.iter_mut() {
        let lost = |room: u16| !map.structure.rooms[room as usize].stands();
        if fresh {
            roof.tiles.retain(|t| !lost(t.room));
        }
        for t in roof.tiles.iter_mut().filter(|t| t.hold != Hold::Free && lost(t.room)) {
            (t.hold, t.spin) = (Hold::Free, (fastrand::f32() - 0.5) * 12.0);
            t.vel = Vec2::new((fastrand::f32() - 0.5) * 90.0, -120.0 * fastrand::f32());
        }
        roof.timbers.retain(|b| {
            if !lost(b.room) {
                return true;
            }
            if !fresh {
                roof.falling.push(b.drop(Vec2::new((fastrand::f32() - 0.5) * 50.0, -90.0 * fastrand::f32())));
            }
            false
        });
    }
}

/// Loose tiles slide to the eaves, then they fall and break.
fn slide(sim: Res<Sim>, time: Res<Time>, falling: Res<Falling>, mut roofs: ResMut<Roofs>, mut scatter: MessageWriter<Scatter>) {
    let dt = time.delta_secs().min(0.04);
    let map = &sim.0.map;
    for roof in &mut roofs.roofs {
        let color = dirt(roof.color);
        roof.tiles.retain_mut(|t| {
            match &mut t.hold {
                Hold::Firm => {
                    // A sagging room shakes them off one after another.
                    if falling.sags(t.room) && fastrand::f32() < dt * 0.3 {
                        t.hold = Hold::Loose(0.0);
                    }
                    return true;
                }
                Hold::Loose(wait) if *wait > 0.0 => {
                    *wait -= dt;
                    return true;
                }
                Hold::Loose(_) => {
                    t.vel.y -= 330.0 * dt;
                    t.spin = (t.spin + (fastrand::f32() - 0.5) * 30.0 * dt).clamp(-4.0, 4.0);
                    if t.pos.y < t.eave {
                        t.hold = Hold::Free;
                        t.vel.x += (fastrand::f32() - 0.5) * 60.0;
                    }
                }
                Hold::Free => t.vel.y -= GRAVITY * dt,
            }
            t.angle += t.spin * dt;
            let next = t.pos + t.vel * dt;
            if t.hold == Hold::Free && let Some(hit) = map.raycast(t.pos, next) {
                scatter.write(Scatter { kind: ScatterKind::Shards(color * t.shade), min: hit.point - 3.0, max: hit.point + 3.0, push: Vec2::new(t.vel.x * 0.4, 90.0) });
                return false;
            }
            t.pos = next;
            t.pos.y > -2000.0
        });
        roof.falling.retain_mut(|s| {
            s.vel.y -= GRAVITY * dt;
            s.half = Vec2::from_angle(s.spin * dt).rotate(s.half);
            let next = s.mid + s.vel * dt;
            if let Some(hit) = map.raycast(s.mid, next) {
                scatter.write(Scatter { kind: ScatterKind::Splinters(Vec3::new(0.06, 0.042, 0.028)), min: hit.point - 6.0, max: hit.point + 6.0, push: Vec2::new(s.vel.x * 0.4, 110.0) });
                return false;
            }
            s.mid = next;
            s.mid.y > -2000.0
        });
    }
}

fn draw(sim: Res<Sim>, time: Res<Time>, falling: Res<Falling>, roofs: Res<Roofs>, camera: Single<(&Transform, &Projection), With<MainCamera>>, mesh: Single<&Mesh2d, With<RoofMesh>>, mut meshes: ResMut<Assets<Mesh>>) {
    let Projection::Orthographic(o) = camera.1 else { return };
    let (center, half) = (camera.0.translation.x, o.area.width() * 0.5 + 60.0);
    let map = &sim.0.map;
    let t = time.elapsed_secs();
    let mut batch = Batch::default();
    let mut quad = |q: [Vec2; 4], c: Vec4| batch.quad(q, [[0.5, 0.5]; 4], [c; 4]);
    let (wood, lit) = (srgb(0.17, 0.125, 0.095), srgb(0.27, 0.205, 0.155));
    for roof in roofs.roofs.iter().filter(|r| r.max.x > center - half && r.min.x < center + half) {
        for b in &roof.timbers {
            let [a, c] = [b.from, b.to].map(|q| falling.moved(map, b.room, q, t));
            quad(stroke(a, c, b.width), wood);
            let side = Vec2::new(b.width * 0.3, b.width * 0.3);
            quad(stroke(a - side, c - side, 1.0), lit);
        }
        for s in &roof.falling {
            quad(stroke(s.mid - s.half, s.mid + s.half, s.width), wood);
        }
        for tile in &roof.tiles {
            let at = if tile.hold == Hold::Free { tile.pos } else { falling.moved(map, tile.room, tile.pos, t) };
            let turn = Vec2::from_angle(tile.angle);
            let spot = |x: f32, y: f32| at + turn.rotate(Vec2::new(x * TILE.x, y * TILE.y));
            // Rows near the ridge get more light. Each tile has a dark gap under it and a lit edge.
            let up = ((tile.pos.y - roof.min.y) / HEIGHT).clamp(0.0, 1.0);
            let color = tone(roof.color, tile.shade * (0.7 + 0.45 * up));
            quad([spot(-0.5, -0.1), spot(0.5, -0.1), spot(0.5, 0.35), spot(-0.5, 0.35)], tone(color, 0.32));
            quad([spot(-0.46, 0.16), spot(0.46, 0.16), spot(0.46, 1.0), spot(-0.46, 1.0)], color);
            quad([spot(-0.3, 0.0), spot(0.3, 0.0), spot(0.46, 0.17), spot(-0.46, 0.17)], color);
            quad([spot(-0.38, 0.17), spot(-0.18, 0.12), spot(-0.18, 0.95), spot(-0.38, 0.95)], tone(color, 1.35));
            if roof.snow > 0.3 && tile.hold != Hold::Free {
                let deep = ((tile.pos.x * 0.043).sin() * (tile.pos.x * 0.017 + tile.pos.y * 0.09).cos() + up * 1.1 - 0.25 + 0.3 * tile.shade).clamp(0.0, 1.0) * roof.snow;
                if deep > 0.25 {
                    quad([spot(-0.5, 1.0 - 0.95 * deep), spot(0.5, 1.0 - 0.95 * deep), spot(0.5, 1.05), spot(-0.5, 1.05)], srgb(0.72, 0.76, 0.82));
                }
            }
        }
        // Caps along the ridge, where the tiles under them still lie.
        for b in roof.timbers.iter().filter(|b| b.width == 5.0) {
            let [a, c] = [b.from, b.to].map(|q| falling.moved(map, b.room, q, t));
            quad(stroke(a, c, 8.0), tone(roof.color, 0.7));
            quad(stroke(a + Vec2::Y * 2.4, c + Vec2::Y * 2.4, 2.6), if roof.snow > 0.3 { srgb(0.72, 0.76, 0.82) } else { tone(roof.color, 1.5) });
        }
    }
    if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
        batch.write(&mut mesh);
    }
}

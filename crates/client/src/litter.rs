//! Loose things on the ground: leaves, paper and tumbleweed. They lie still until a gust, a running soldier or a blast
//! picks them up. A fixed number follows the camera.

use bevy::{camera::visibility::NoFrustumCulling, prelude::*};
use kickback_sim::{Event, biome::{self, Biome}, map::Map, place::Place};

use crate::{
    Sim, SimEvent,
    camera::MainCamera,
    fx::{Batch, empty_mesh, srgb, tone},
    lighting::{PropMaterial, WritesDepth},
    weather::{Weather, gust},
    z,
};

const PIECES: usize = 110;
/// Leaves torn off trees fly on top of that, and rot away.
const TORN: usize = 260;
/// Pieces live this far to both sides of the camera.
const REACH: f32 = 1100.0;

/// A leaf that comes off a plant.
#[derive(Message, Clone, Copy)]
pub struct Shed {
    pub at: Vec2,
    pub vel: Vec2,
    pub color: Vec3,
}

pub struct LitterPlugin;

impl Plugin for LitterPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<Shed>().add_systems(Startup, setup).add_systems(Update, (blow, draw).chain());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Leaf,
    Paper,
    Tumbleweed,
    /// Bare snow and marsh have nothing to blow away.
    Nothing,
}

struct Piece {
    kind: Kind,
    pos: Vec2,
    vel: Vec2,
    angle: f32,
    spin: f32,
    /// Lies on the ground.
    rests: bool,
    /// Its look and how hard the wind must blow to lift it, 0..1.
    luck: f32,
    /// A torn leaf: its colour and the seconds it has left.
    torn: Option<(Vec3, f32)>,
}

#[derive(Component)]
struct LitterMesh(Vec<Piece>);

fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut props: ResMut<Assets<PropMaterial>>) {
    commands.spawn((
        LitterMesh(Vec::new()),
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(props.add(PropMaterial { base: ColorMaterial::default(), extension: WritesDepth {} })),
        Transform::from_xyz(0.0, 0.0, z::SOLDIERS - 1.0),
        NoFrustumCulling,
    ));
}

fn kind_at(map: &Map, x: f32) -> Kind {
    let share = biome::weights(map, x);
    let town = matches!(Place::of(map.seed), Place::OldTown | Place::HighRise | Place::Village);
    let r = fastrand::f32();
    if town && r < 0.45 {
        Kind::Paper
    } else if fastrand::f32() < share[Biome::Autumn as usize] {
        if r < 0.85 { Kind::Leaf } else { Kind::Paper }
    } else if fastrand::f32() < share[Biome::Steppe as usize] {
        if r < 0.16 { Kind::Tumbleweed } else if r < 0.45 { Kind::Paper } else { Kind::Nothing }
    } else {
        Kind::Nothing
    }
}

fn blow(
    sim: Res<Sim>,
    time: Res<Time>,
    weather: Res<Weather>,
    camera: Single<&Transform, With<MainCamera>>,
    mut events: MessageReader<SimEvent>,
    mut shed: MessageReader<Shed>,
    mut litter: Single<&mut LitterMesh>,
) {
    let (dt, t) = (time.delta_secs().min(0.05), time.elapsed_secs());
    let map = &sim.0.map;
    let center = camera.translation.x;
    let pieces = &mut litter.0;
    let drop = |x: f32| Piece {
        kind: kind_at(map, x),
        pos: Vec2::new(x, map.ground_height(x)),
        vel: Vec2::ZERO,
        angle: fastrand::f32() * 6.3,
        spin: 0.0,
        rests: true,
        luck: fastrand::f32(),
        torn: None,
    };
    while pieces.len() < PIECES {
        pieces.push(drop(center + (fastrand::f32() * 2.0 - 1.0) * REACH));
    }
    for s in shed.read().filter(|s| (s.at.x - center).abs() < REACH) {
        let leaf = Piece { kind: Kind::Leaf, pos: s.at, vel: s.vel, angle: fastrand::f32() * 6.3, spin: (fastrand::f32() - 0.5) * 16.0, rests: false, luck: fastrand::f32(), torn: Some((s.color, 9.0 + 9.0 * fastrand::f32())) };
        if pieces.len() < PIECES + TORN {
            pieces.push(leaf);
        } else {
            // The torn leaves come after the others.
            pieces[PIECES + fastrand::usize(..TORN)] = leaf;
        }
    }
    pieces.retain_mut(|p| {
        let Some((_, left)) = &mut p.torn else { return true };
        *left -= dt;
        *left > 0.0 && (p.pos.x - center).abs() < REACH
    });
    let blasts: Vec<Vec2> = events.read().filter_map(|e| if let Event::Explosion { pos, .. } | Event::StrikeLanded { pos } = e.0 { Some(pos) } else { None }).collect();
    let runners: Vec<(Vec2, f32)> = sim.0.soldiers.iter().filter(|s| s.alive && s.vel.x.abs() > 90.0).map(|s| (s.pos, s.vel.x)).collect();
    for p in pieces.iter_mut() {
        let off = p.pos.x - center;
        if off.abs() > REACH {
            // Gone out of reach: another one lies on the other side, or anywhere after a jump of the camera.
            *p = drop(if off.abs() < REACH * 1.5 { center - off.signum() * REACH * 0.98 } else { center + (fastrand::f32() * 2.0 - 1.0) * REACH });
        }
        if p.kind == Kind::Nothing {
            continue;
        }
        let ball = p.kind == Kind::Tumbleweed;
        for b in &blasts {
            let d = p.pos + Vec2::Y * 12.0 - *b;
            if d.length() < 330.0 {
                p.vel += d.normalize_or(Vec2::Y) * (330.0 - d.length()) * 1.5 + Vec2::Y * 90.0;
                p.rests = false;
            }
        }
        let wind = gust(weather.wind, p.pos.x, t);
        if p.rests {
            if let Some((_, run)) = runners.iter().find(|(s, _)| s.distance(p.pos) < 16.0) {
                p.vel = Vec2::new(run * 0.4, 45.0 + 60.0 * p.luck);
                p.rests = false;
            } else if wind > 0.2 + 0.75 * p.luck && fastrand::f32() < dt * 2.5 {
                p.vel = Vec2::new(wind * 60.0, if ball { 20.0 } else { 30.0 + 80.0 * wind * fastrand::f32() });
                p.rests = false;
            }
            if p.rests {
                continue;
            }
            p.spin = (fastrand::f32() - 0.35) * 14.0;
        }
        let flutter = Vec2::new((t * 5.0 + p.luck * 40.0).sin(), (t * 3.6 + p.luck * 70.0).sin()) * 34.0;
        let (goal, drag) = if ball { (Vec2::new(wind * 165.0, -190.0), 1.1) } else { (Vec2::new(wind * 135.0, -36.0) + flutter, 2.6) };
        p.vel += (goal - p.vel) * (drag * dt).min(1.0);
        p.pos += p.vel * dt;
        p.angle += p.spin * dt;
        let ground = map.ground_height(p.pos.x);
        if p.pos.y <= ground {
            p.pos.y = ground;
            if ball {
                // It hops along and rolls as fast as it runs.
                p.vel.y = p.vel.y.abs() * 0.45 + wind * 40.0 * fastrand::f32();
                p.spin = -p.vel.x / 9.0;
                p.rests = p.vel.x.abs() < 14.0;
            } else {
                p.rests = fastrand::f32() < 0.6 || wind < 0.3;
                p.vel.y = 25.0 + 30.0 * wind;
            }
        }
    }
}

fn draw(litter: Single<(&LitterMesh, &Mesh2d)>, time: Res<Time>, mut meshes: ResMut<Assets<Mesh>>) {
    let t = time.elapsed_secs();
    let mut batch = Batch::default();
    for p in &litter.0.0 {
        let turn = Vec2::from_angle(p.angle);
        // Flat things show their edge now and then while they turn over in the air.
        let flip = if p.rests { 0.4 } else { (t * (5.0 + 4.0 * p.luck) + p.luck * 30.0).cos() };
        let at = |x: f32, y: f32| p.pos + Vec2::Y * 1.6 + if p.rests { Vec2::new(x, y * 0.5) } else { turn.rotate(Vec2::new(x, y * flip)) };
        let light = 0.8 + 0.35 * flip.abs();
        match p.kind {
            Kind::Leaf => {
                let own = [srgb(0.72, 0.33, 0.1), srgb(0.62, 0.2, 0.08), srgb(0.76, 0.52, 0.16), srgb(0.42, 0.26, 0.12)][(p.luck * 3.99) as usize];
                let c = tone(p.torn.map_or(own, |(c, _)| c.extend(1.0)), light);
                let s = (2.8 + 1.6 * p.luck) * p.torn.map_or(1.0, |(_, left)| left.min(1.0));
                batch.quad([at(-s, 0.0), at(0.0, -s * 0.55), at(s, 0.0), at(0.0, s * 0.55)], [[0.5, 0.5]; 4], [tone(c, 0.75), c, tone(c, 1.15), c]);
            }
            Kind::Paper => {
                let c = tone(srgb(0.66, 0.63, 0.55), light * (0.75 + 0.3 * p.luck));
                let (w, h) = (3.2 + 1.8 * p.luck, 2.4 + p.luck);
                batch.quad([at(-w, -h), at(w, -h), at(w, h), at(-w, h)], [[0.5, 0.5]; 4], [tone(c, 0.8), c, c, tone(c, 0.9)]);
            }
            Kind::Tumbleweed => {
                let r = 7.0 + 5.0 * p.luck;
                let mid = p.pos + Vec2::Y * (r - 1.0);
                let c = srgb(0.5, 0.38, 0.22);
                // Twigs that curl round each other.
                for k in 0..11 {
                    let a = p.angle + k as f32 * 2.4;
                    let b = a + 1.5 + 0.5 * (k as f32 * 1.7).sin();
                    let (ra, rb) = (r * (0.75 + 0.25 * (k as f32 * 2.1).sin()), r * (0.8 + 0.2 * (k as f32 * 3.3).cos()));
                    let (from, to) = (mid + Vec2::from_angle(a) * ra, mid + Vec2::from_angle(b) * rb);
                    let shade = tone(c, 0.55 + 0.5 * ((from.y + to.y) * 0.5 - mid.y + r) / (2.0 * r));
                    batch.streak(from, to, 0.7, shade, shade);
                }
            }
            Kind::Nothing => {}
        }
    }
    if let Some(mut mesh) = meshes.get_mut(litter.1) {
        batch.write(&mut mesh);
    }
}

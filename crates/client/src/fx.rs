use std::{collections::HashMap, f32::consts::TAU};

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    prelude::*,
    render::render_resource::{
        AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, Extent3d, RenderPipelineDescriptor,
        SpecializedMeshPipelineError, TextureDimension, TextureFormat,
    },
    sprite_render::{
        AlphaMode2d, ExtendedMaterial2d, Material2dKey, Material2dPipeline, Material2dPlugin, MaterialExtension2d,
    },
};
use kickback_sim::{
    BombState, DT, Event, GrenadeKind, Map, WeaponKind,
    grenades::{SMOKE_GROW_SECONDS, SMOKE_RADIUS, SMOKE_SECONDS},
    rules,
};

const ROCKET_SMOKE_EVERY: f32 = 0.012;

use crate::{LocalPlayer, Sim, SimEvent, camera::Shake, z};

const MAX_SPARKS: usize = 400;
const MAX_PUFFS: usize = 600;
const MAX_CASINGS: usize = 200;
const MAX_CHIPS: usize = 200;
const GRAVITY: f32 = 900.0;
const MAX_SCORCHES: usize = 16;
const SCORCH_LIFE: f32 = 20.0;

pub struct FxPlugin;

impl Plugin for FxPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(Material2dPlugin::<GlowMaterial>::default())
            .init_resource::<Fx>()
            .add_systems(Startup, setup)
            .add_systems(Update, (simulate, spawn_from_events, draw).chain());
    }
}

type GlowMaterial = ExtendedMaterial2d<ColorMaterial, Additive>;

/// Turns the soft ColorMaterial into an additive one, so flashes and tracers light up what is behind them.
#[derive(AsBindGroup, TypePath, Clone)]
struct Additive {}

impl MaterialExtension2d for Additive {
    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(target) = descriptor.fragment.as_mut().and_then(|f| f.targets[0].as_mut()) {
            target.blend = Some(BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::SrcAlpha,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
                alpha: BlendComponent::OVER,
            });
        }
        Ok(())
    }
}

#[derive(Component)]
struct GlowMesh;

#[derive(Component)]
struct SolidMesh;

#[derive(Component)]
struct ScorchMesh;

struct Tracer {
    origin: Vec2,
    pos: Vec2,
    vel: Vec2,
    kind: WeaponKind,
}

/// A short-lived additive shape: muzzle flash, light glow, spark or the last bit of a tracer.
struct Glow {
    kind: GlowKind,
    pos: Vec2,
    vel: Vec2,
    dir: Vec2,
    scale: f32,
    life: f32,
    max_life: f32,
}

#[derive(Clone, Copy)]
enum GlowKind {
    Flash(WeaponKind),
    Light(f32),
    Spark,
    TracerEnd(Vec2, WeaponKind),
    /// The white-hot core of an explosion.
    Blast,
    /// One lobe of a fireball. `scale` is its start diameter.
    Fire,
    Ember,
    /// The pressure ring of an explosion. `scale` is its end radius.
    Ring,
}

/// Soft smoke or dust.
struct Puff {
    pos: Vec2,
    vel: Vec2,
    size: f32,
    grow: f32,
    /// Steady push: buoyancy and wind.
    drift: Vec2,
    color: Vec4,
    life: f32,
    max_life: f32,
}

/// A small solid that falls and bounces: shell casing or debris chip.
struct Bit {
    pos: Vec2,
    vel: Vec2,
    angle: f32,
    spin: f32,
    size: Vec2,
    color: Vec4,
    bounces: u8,
    resting: bool,
    life: f32,
    fade: f32,
}

/// A burnt patch on the ground. Blobs are (center, size, angle, color), made once so the shape does not flicker.
struct Scorch {
    blobs: Vec<(Vec2, Vec2, f32, Vec4)>,
    age: f32,
}

#[derive(Resource, Default)]
struct Fx {
    tracers: HashMap<u32, Tracer>,
    /// Spin angle of each grenade in flight.
    grenades: HashMap<u32, f32>,
    glows: Vec<Glow>,
    puffs: Vec<Puff>,
    casings: Vec<Bit>,
    chips: Vec<Bit>,
    scorches: Vec<Scorch>,
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut glow_materials: ResMut<Assets<GlowMaterial>>,
    mut solid_materials: ResMut<Assets<ColorMaterial>>,
) {
    // White with a smooth round alpha falloff. Quads sample the middle texel to draw solid shapes.
    const N: u32 = 64;
    let mut data = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let p = (Vec2::new(x as f32, y as f32) + 0.5) / N as f32 * 2.0 - 1.0;
            let a = (1.0 - p.length_squared()).max(0.0).powi(2);
            data.extend_from_slice(&[255, 255, 255, (a * 255.0) as u8]);
        }
    }
    let soft = images.add(Image::new(
        Extent3d { width: N, height: N, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    ));
    let base = ColorMaterial { texture: Some(soft), alpha_mode: AlphaMode2d::Blend, ..default() };
    commands.spawn((
        GlowMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(glow_materials.add(GlowMaterial { base: base.clone(), extension: Additive {} })),
        Transform::from_xyz(0.0, 0.0, z::LIGHTS),
        NoFrustumCulling,
    ));
    commands.spawn((
        SolidMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(solid_materials.add(base.clone())),
        Transform::from_xyz(0.0, 0.0, z::PARTICLES),
        NoFrustumCulling,
    ));
    commands.spawn((
        ScorchMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(solid_materials.add(base)),
        Transform::from_xyz(0.0, 0.0, z::SPLATS + 0.5),
        NoFrustumCulling,
    ));
}

fn empty_mesh() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    Batch::default().write(&mut mesh);
    mesh
}

fn rand(lo: f32, hi: f32) -> f32 {
    lo + fastrand::f32() * (hi - lo)
}

/// Pushes `item`, dropping the oldest entry when the list is full.
fn push<T>(list: &mut Vec<T>, cap: usize, item: T) {
    if list.len() >= cap {
        list.remove(0);
    }
    list.push(item);
}

fn spawn_from_events(
    mut events: MessageReader<SimEvent>,
    mut fx: ResMut<Fx>,
    me: Res<LocalPlayer>,
    sim: Res<Sim>,
    mut shake: ResMut<Shake>,
) {
    let me_pos = sim.0.soldier(me.0).map(|s| s.pos);
    for SimEvent(event) in events.read() {
        match *event {
            Event::Shot { shooter, muzzle, dir, weapon } => {
                shot(&mut fx, muzzle, dir, weapon);
                if shooter == me.0 {
                    shake.trauma += match weapon {
                        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr => 0.07,
                        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver => 0.05,
                        WeaponKind::Shotgun | WeaponKind::SawnOff => 0.22,
                        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket | WeaponKind::Mortar => 0.3,
                    };
                }
            }
            Event::Impact { pos, normal, weapon } => {
                impact(&mut fx, pos, normal, weapon);
                if let Some(p) = me_pos {
                    shake.trauma += 0.12 * (1.0 - p.distance(pos) / 220.0).max(0.0);
                }
            }
            Event::Hit { victim, .. } if victim == me.0 => shake.trauma += 0.3,
            Event::Explosion { pos, .. } => {
                explosion(&mut fx, &sim.0.map, pos);
                if let Some(p) = me_pos {
                    shake.trauma += 0.95 * (1.0 - p.distance(pos) / 1100.0).max(0.0);
                }
            }
            Event::GrenadeBounced { pos, speed } => bounce(&mut fx, pos, speed),
            Event::Flashbang { pos } => {
                let glow = |kind, scale, life| Glow { kind, pos, vel: Vec2::ZERO, dir: Vec2::X, scale, life, max_life: life };
                fx.glows.push(glow(GlowKind::Light(1100.0), 1.0, 0.6));
                fx.glows.push(glow(GlowKind::Ring, 320.0, 0.25));
            }
            _ => {}
        }
    }
}

fn explosion(fx: &mut Fx, map: &Map, pos: Vec2) {
    let glow = |kind, pos, vel, scale, life| Glow { kind, pos, vel, dir: Vec2::X, scale, life, max_life: life };
    fx.glows.push(glow(GlowKind::Blast, pos, Vec2::ZERO, 150.0, 0.14));
    fx.glows.push(glow(GlowKind::Ring, pos, Vec2::ZERO, 230.0, 0.3));
    fx.glows.push(glow(GlowKind::Light(420.0), pos, Vec2::ZERO, 1.0, 0.35));
    for _ in 0..14 {
        let v = Vec2::from_angle(rand(0.0, TAU)) * rand(40.0, 260.0) + Vec2::Y * 90.0;
        fx.glows.push(glow(GlowKind::Fire, pos + v * 0.08, v, rand(40.0, 80.0), rand(0.3, 0.6)));
    }
    for _ in 0..40 {
        let v = Vec2::from_angle(rand(0.2, TAU / 2.0 - 0.2)) * rand(250.0, 900.0);
        let g = glow(GlowKind::Ember, pos, v, rand(0.8, 1.6), rand(0.5, 1.4));
        push(&mut fx.glows, MAX_SPARKS, g);
    }
    for i in 0..26 {
        let life = rand(3.0, 7.0);
        let shade = rand(0.6, 1.0);
        let puff = Puff {
            pos: pos + Vec2::from_angle(rand(0.0, TAU)) * rand(0.0, 40.0),
            vel: Vec2::from_angle(rand(0.0, TAU)) * rand(40.0, 220.0) + Vec2::Y * rand(40.0, 140.0),
            size: rand(30.0, 60.0),
            grow: rand(40.0, 90.0),
            drift: Vec2::new(rand(4.0, 12.0), 18.0 + i as f32 * 0.6),
            color: Vec4::new(0.07 * shade, 0.065 * shade, 0.06 * shade, rand(0.5, 0.75)),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, MAX_PUFFS, puff);
    }
    for _ in 0..30 {
        let s = rand(1.5, 4.5);
        let shade = rand(0.5, 1.0);
        let chip = Bit {
            pos,
            vel: Vec2::from_angle(rand(0.15, TAU / 2.0 - 0.15)) * rand(250.0, 750.0),
            angle: rand(0.0, TAU),
            spin: rand(-30.0, 30.0),
            size: Vec2::new(s, s * rand(0.5, 1.0)),
            color: Vec4::new(0.15 * shade, 0.12 * shade, 0.09 * shade, 1.0),
            bounces: 1,
            resting: false,
            life: rand(2.0, 4.0),
            fade: 1.0,
        };
        push(&mut fx.chips, MAX_CHIPS, chip);
    }
    if let Some(hit) = map.raycast(pos + Vec2::Y * 10.0, pos - Vec2::Y * 60.0) {
        let blobs = (0..9)
            .map(|_| {
                let along = hit.normal.perp() * rand(-55.0, 55.0);
                let size = Vec2::new(rand(30.0, 70.0), rand(12.0, 26.0));
                let dark = rand(0.03, 0.07);
                (hit.point + along + hit.normal * rand(-4.0, 6.0), size, hit.normal.perp().to_angle(), Vec4::new(dark, dark * 0.9, dark * 0.8, rand(0.5, 0.8)))
            })
            .collect();
        push(&mut fx.scorches, MAX_SCORCHES, Scorch { blobs, age: 0.0 });
    }
}

fn bounce(fx: &mut Fx, pos: Vec2, speed: f32) {
    for _ in 0..3 {
        let life = rand(0.4, 0.8);
        let puff = Puff {
            pos,
            vel: Vec2::new(rand(-40.0, 40.0), rand(10.0, 50.0)),
            size: rand(4.0, 8.0) * (speed / 400.0).clamp(0.6, 1.5),
            grow: 25.0,
            drift: Vec2::new(0.0, 5.0),
            color: Vec4::new(0.14, 0.11, 0.08, 0.35),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, MAX_PUFFS, puff);
    }
}

fn shot(fx: &mut Fx, muzzle: Vec2, dir: Vec2, weapon: WeaponKind) {
    let flash_life = if weapon == WeaponKind::Sniper { 0.06 } else { 0.045 };
    fx.glows.push(Glow {
        kind: GlowKind::Flash(weapon),
        pos: muzzle,
        vel: Vec2::ZERO,
        dir: Vec2::from_angle(rand(-0.12, 0.12)).rotate(dir),
        scale: rand(0.8, 1.2),
        life: flash_life,
        max_life: flash_life,
    });
    let (radius, light_life) = match weapon {
        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr => (120.0, 0.07),
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver => (100.0, 0.06),
        WeaponKind::Shotgun | WeaponKind::SawnOff => (150.0, 0.09),
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket | WeaponKind::Mortar => (170.0, 0.12),
    };
    fx.glows.push(Glow {
        kind: GlowKind::Light(radius),
        pos: muzzle + dir * 6.0,
        vel: Vec2::ZERO,
        dir,
        scale: 1.0,
        life: light_life,
        max_life: light_life,
    });

    // Smoke builds up over a burst, so one thin wisp per shot is enough.
    let wisps = if matches!(weapon, WeaponKind::Shotgun | WeaponKind::Sniper) { 2 } else { 1 };
    for _ in 0..wisps {
        if fx.puffs.len() >= MAX_PUFFS {
            fx.puffs.remove(0);
        }
        let life = rand(1.4, 2.4);
        fx.puffs.push(Puff {
            pos: muzzle + dir * rand(2.0, 14.0),
            vel: dir * rand(20.0, 70.0) + Vec2::new(rand(-6.0, 6.0), rand(12.0, 26.0)),
            size: rand(6.0, 10.0),
            grow: rand(18.0, 30.0),
            drift: Vec2::new(0.0, 6.0),
            color: Vec4::new(0.16, 0.155, 0.15, rand(0.07, 0.12)),
            life,
            max_life: life,
        });
    }

    let up = if dir.x >= 0.0 { dir.perp() } else { -dir.perp() };
    let (size, color) = match weapon {
        WeaponKind::Shotgun | WeaponKind::SawnOff => (Vec2::new(7.0, 3.2), Vec4::new(0.25, 0.03, 0.02, 1.0)),
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket | WeaponKind::Mortar => (Vec2::new(6.5, 2.0), Vec4::new(0.42, 0.26, 0.07, 1.0)),
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver => (Vec2::new(3.6, 1.7), Vec4::new(0.4, 0.25, 0.07, 1.0)),
        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr => (Vec2::new(4.6, 1.7), Vec4::new(0.42, 0.26, 0.07, 1.0)),
    };
    if fx.casings.len() >= MAX_CASINGS {
        fx.casings.remove(0);
    }
    fx.casings.push(Bit {
        pos: muzzle - dir * 18.0 + up * 3.0,
        vel: -dir * rand(30.0, 90.0) + up * rand(160.0, 260.0),
        angle: rand(0.0, 6.28),
        spin: rand(-30.0, 30.0),
        size,
        color,
        bounces: 0,
        resting: false,
        life: rand(3.0, 4.5),
        fade: 1.0,
    });
}

fn impact(fx: &mut Fx, pos: Vec2, normal: Vec2, weapon: WeaponKind) {
    let tangent = normal.perp();
    // A shotgun blast lands 8 pellets at once, so each one gets less.
    let (sparks, puffs) = match weapon {
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket | WeaponKind::Mortar => (14, 4),
        WeaponKind::Shotgun | WeaponKind::SawnOff => (3, 1),
        _ => (8, 3),
    };
    for _ in 0..sparks {
        if fx.glows.len() >= MAX_SPARKS {
            fx.glows.remove(0);
        }
        let life = rand(0.08, 0.3);
        fx.glows.push(Glow {
            kind: GlowKind::Spark,
            pos: pos + normal,
            vel: Vec2::from_angle(rand(-1.2, 1.2)).rotate(normal) * rand(220.0, 720.0),
            dir: normal,
            scale: rand(0.7, 1.3),
            life,
            max_life: life,
        });
    }
    fx.glows.push(Glow {
        kind: GlowKind::Light(45.0),
        pos: pos + normal * 4.0,
        vel: Vec2::ZERO,
        dir: normal,
        scale: 1.0,
        life: 0.06,
        max_life: 0.06,
    });
    for i in 0..puffs {
        if fx.puffs.len() >= MAX_PUFFS {
            fx.puffs.remove(0);
        }
        let life = rand(0.7, 1.4);
        let shade = rand(0.85, 1.1);
        fx.puffs.push(Puff {
            pos: pos + normal * (3.0 + i as f32 * 3.0) + tangent * rand(-4.0, 4.0),
            vel: normal * rand(30.0, 110.0) + tangent * rand(-45.0, 45.0),
            size: rand(8.0, 14.0),
            grow: rand(30.0, 55.0),
            drift: Vec2::new(0.0, 6.0),
            color: Vec4::new(0.14 * shade, 0.11 * shade, 0.08 * shade, rand(0.3, 0.5)),
            life,
            max_life: life,
        });
    }
    for _ in 0..fastrand::usize(1..puffs + 3) {
        if fx.chips.len() >= MAX_CHIPS {
            fx.chips.remove(0);
        }
        let s = rand(1.2, 2.6);
        let shade = rand(0.6, 1.0);
        fx.chips.push(Bit {
            pos: pos + normal * 2.0,
            vel: Vec2::from_angle(rand(-0.9, 0.9)).rotate(normal) * rand(140.0, 380.0),
            angle: rand(0.0, 6.28),
            spin: rand(-25.0, 25.0),
            size: Vec2::new(s, s * rand(0.6, 1.0)),
            color: Vec4::new(0.16 * shade, 0.13 * shade, 0.1 * shade, 1.0),
            bounces: 1,
            resting: false,
            life: rand(1.0, 2.0),
            fade: 1.0,
        });
    }
}

fn simulate(time: Res<Time>, sim: Res<Sim>, mut fx: ResMut<Fx>) {
    let dt = time.delta_secs().min(0.05);
    let map = &sim.0.map;
    let fx = &mut *fx;

    let mut ended = Vec::new();
    fx.tracers.retain(|id, t| {
        let alive = sim.0.bullets.iter().any(|b| b.id == *id);
        if !alive {
            ended.push(Glow {
                kind: GlowKind::TracerEnd(t.origin, t.kind),
                pos: map.raycast(t.pos, t.pos + t.vel * DT).map_or(t.pos + t.vel * DT * 0.5, |h| h.point),
                vel: t.vel,
                dir: t.vel.normalize_or_zero(),
                scale: 1.0,
                life: 0.05,
                max_life: 0.05,
            });
        }
        alive
    });
    fx.glows.extend(ended);
    for b in &sim.0.bullets {
        fx.tracers
            .entry(b.id)
            .and_modify(|t| {
                t.pos = b.pos;
                t.vel = b.vel;
            })
            .or_insert(Tracer { origin: b.pos - b.vel * DT, pos: b.pos, vel: b.vel, kind: b.kind });
    }

    for g in &mut fx.glows {
        g.life -= dt;
        match g.kind {
            GlowKind::Spark | GlowKind::Ember => {
                g.vel.y -= GRAVITY * dt;
                g.vel *= 1.0 - 3.0 * dt;
                g.pos += g.vel * dt;
            }
            GlowKind::Fire => {
                g.vel *= 1.0 - 4.0 * dt;
                g.vel.y += 120.0 * dt;
                g.pos += g.vel * dt;
            }
            _ => {}
        }
    }
    fx.glows.retain(|g| g.life > 0.0);
    for s in &mut fx.scorches {
        s.age += dt;
    }
    fx.scorches.retain(|s| s.age < SCORCH_LIFE);
    fx.grenades.retain(|id, _| sim.0.grenades.iter().any(|g| g.id == *id));
    for g in &sim.0.grenades {
        *fx.grenades.entry(g.id).or_insert(0.0) += g.vel.x.signum() * -12.0 * dt * (g.vel.length() / 300.0).min(1.0);
        if g.weapon == Some(WeaponKind::Rocket) && fastrand::f32() < dt / ROCKET_SMOKE_EVERY {
            let life = rand(0.8, 1.6);
            let puff = Puff {
                pos: g.pos - g.vel.normalize_or_zero() * 14.0,
                vel: Vec2::new(rand(-20.0, 20.0), rand(-10.0, 25.0)),
                size: rand(6.0, 10.0),
                grow: rand(30.0, 50.0),
                drift: Vec2::new(4.0, 10.0),
                color: Vec4::new(0.2, 0.19, 0.18, 0.45),
                life,
                max_life: life,
            };
            push(&mut fx.puffs, MAX_PUFFS, puff);
        }
    }

    for p in &mut fx.puffs {
        p.life -= dt;
        p.pos += p.vel * dt;
        p.vel *= 1.0 - 2.2 * dt;
        p.vel += p.drift * dt;
        p.size += p.grow * dt;
        p.grow *= 1.0 - 1.2 * dt;
    }
    fx.puffs.retain(|p| p.life > 0.0);

    for b in fx.casings.iter_mut().chain(fx.chips.iter_mut()) {
        b.life -= dt;
        if b.life < 0.0 {
            b.fade -= dt * 1.5;
        }
        if b.resting {
            continue;
        }
        b.vel.y -= GRAVITY * dt;
        b.angle += b.spin * dt;
        let next = b.pos + b.vel * dt;
        match map.raycast(b.pos, next) {
            Some(hit) => {
                b.pos = hit.point + hit.normal * 0.8;
                let vn = b.vel.dot(hit.normal);
                let vt = b.vel - hit.normal * vn;
                b.vel = vt * 0.55 - hit.normal * vn * 0.4;
                b.spin = -b.spin * 0.5 + rand(-8.0, 8.0);
                b.bounces += 1;
                if b.bounces >= 3 || b.vel.length() < 60.0 {
                    b.resting = true;
                    b.angle = hit.normal.perp().to_angle();
                }
            }
            None => b.pos = next,
        }
    }
    fx.casings.retain(|b| b.fade > 0.0);
    fx.chips.retain(|b| b.fade > 0.0);
}

fn draw(
    fx: Res<Fx>,
    sim: Res<Sim>,
    fixed: Res<Time<Fixed>>,
    mut meshes: ResMut<Assets<Mesh>>,
    glow_mesh: Single<&Mesh2d, With<GlowMesh>>,
    solid_mesh: Single<&Mesh2d, With<SolidMesh>>,
    scorch_mesh: Single<&Mesh2d, With<ScorchMesh>>,
) {
    let alpha = fixed.overstep_fraction();
    let mut glow = Batch::default();

    for t in fx.tracers.values() {
        let head = t.pos - t.vel * DT * (1.0 - alpha);
        tracer(&mut glow, t.origin, head, t.vel, t.kind, 1.0);
    }

    for g in &fx.glows {
        let f = g.life / g.max_life;
        match g.kind {
            GlowKind::TracerEnd(origin, kind) => tracer(&mut glow, origin, g.pos, g.vel, kind, f),
            GlowKind::Spark => {
                let tail = g.pos - g.vel * 0.022 * g.scale;
                let c = Vec4::new(7.0, 3.2, 0.9, f.min(1.0));
                glow.streak(g.pos, tail, 1.3 * g.scale, c, c * Vec4::new(0.5, 0.25, 0.1, 0.0));
            }
            GlowKind::Light(radius) => {
                glow.sprite(g.pos, radius * 2.0, Vec4::new(0.55, 0.22, 0.06, 0.45 * f));
                glow.sprite(g.pos, radius * 0.7, Vec4::new(0.9, 0.42, 0.12, 0.5 * f));
            }
            GlowKind::Flash(kind) => flash(&mut glow, g.pos, g.dir, g.scale, kind, f),
            GlowKind::Blast => {
                glow.sprite(g.pos, g.scale * (1.6 - f * 0.6), Vec4::new(12.0, 9.0, 5.0, f));
                glow.sprite(g.pos, g.scale * 3.0, Vec4::new(3.0, 1.2, 0.3, 0.5 * f));
            }
            GlowKind::Fire => {
                let heat = f * f;
                glow.sprite(g.pos, g.scale * (1.8 - f * 0.8), Vec4::new(4.0 * f + 0.6, 1.4 * heat + 0.15, 0.25 * heat, f));
            }
            GlowKind::Ember => {
                let tail = g.pos - g.vel * 0.03;
                let c = Vec4::new(5.0, 1.8, 0.4, f.min(1.0));
                glow.streak(g.pos, tail, 1.6 * g.scale, c, c * Vec4::new(0.4, 0.2, 0.1, 0.0));
            }
            GlowKind::Ring => {
                let r = g.scale * (1.0 - f).sqrt();
                for i in 0..24 {
                    let a = i as f32 / 24.0 * TAU;
                    let p = g.pos + Vec2::from_angle(a) * r;
                    glow.sprite(p, 26.0, Vec4::new(1.5, 1.1, 0.8, 0.25 * f));
                }
            }
        }
    }
    let now = fixed.elapsed_secs();
    for gr in sim.0.grenades.iter().filter(|g| g.weapon == Some(WeaponKind::Rocket)) {
        let pos = gr.pos - gr.vel * DT * (1.0 - alpha);
        let back = -gr.vel.normalize_or_zero();
        glow.sprite(pos + back * 12.0, 26.0, Vec4::new(8.0, 3.5, 0.8, 1.0));
        glow.streak(pos + back * 10.0, pos + back * 42.0, 5.0, Vec4::new(6.0, 2.2, 0.4, 1.0), Vec4::new(1.0, 0.2, 0.0, 0.0));
    }
    for gr in sim.0.grenades.iter().filter(|g| g.weapon.is_none()) {
        let pos = gr.pos - gr.vel * DT * (1.0 - alpha);
        let blink = gr.fuse < 1.0 && (now * 14.0).fract() < 0.5;
        if blink {
            glow.sprite(pos + Vec2::new(0.0, 4.0), 14.0, Vec4::new(6.0, 0.6, 0.2, 1.0));
        }
    }

    let mut solid = Batch::default();
    for p in &fx.puffs {
        let f = p.life / p.max_life;
        // Fades in quickly, then out slowly.
        let a = p.color.w * f.min((1.0 - f) * 8.0).min(1.0);
        solid.sprite(p.pos, p.size * 2.0, p.color.with_w(a));
    }
    for b in fx.chips.iter().chain(&fx.casings) {
        solid.solid(b.pos, b.size, b.angle, b.color.with_w(b.fade.clamp(0.0, 1.0)));
    }
    for gr in &sim.0.grenades {
        let pos = gr.pos - gr.vel * DT * (1.0 - alpha);
        if gr.weapon.is_some() {
            // Launched rounds point along their flight.
            let angle = gr.vel.to_angle();
            let size = if gr.weapon == Some(WeaponKind::Rocket) { Vec2::new(22.0, 5.0) } else { Vec2::new(9.0, 5.0) };
            solid.solid(pos, size, angle, Vec4::new(0.16, 0.17, 0.13, 1.0));
            solid.solid(pos + Vec2::from_angle(angle) * size.x * 0.5, Vec2::new(4.0, size.y * 0.8), angle, Vec4::new(0.32, 0.24, 0.12, 1.0));
            continue;
        }
        let spin = fx.grenades.get(&gr.id).copied().unwrap_or(0.0);
        let body = match gr.kind {
            GrenadeKind::Frag => Vec4::new(0.12, 0.14, 0.1, 1.0),
            GrenadeKind::Flash => Vec4::new(0.55, 0.58, 0.6, 1.0),
            GrenadeKind::Smoke => Vec4::new(0.3, 0.34, 0.3, 1.0),
        };
        solid.solid(pos, Vec2::new(8.0, 10.0), spin, body);
        solid.solid(pos + Vec2::from_angle(spin + 1.57) * 6.0, Vec2::new(2.0, 5.0), spin, Vec4::new(0.35, 0.33, 0.28, 1.0));
    }
    bomb_and_site(&sim.0, now, &mut glow, &mut solid);
    smoke_clouds(&sim.0.smokes, now, &mut solid);
    let mut scorch = Batch::default();
    for s in &fx.scorches {
        let fade = (1.0 - s.age / SCORCH_LIFE).min(1.0);
        for &(c, size, _, color) in &s.blobs {
            scorch.sprite(c, size.x, color * Vec4::new(1.0, 1.0, 1.0, fade));
        }
    }

    if let Some(mut mesh) = meshes.get_mut(&glow_mesh.0) {
        glow.write(&mut mesh);
    }
    if let Some(mut mesh) = meshes.get_mut(&solid_mesh.0) {
        solid.write(&mut mesh);
    }
    if let Some(mut mesh) = meshes.get_mut(&scorch_mesh.0) {
        scorch.write(&mut mesh);
    }
}

/// A glowing strip on the ground marks the site. The bomb blinks faster as its fuse runs down.
/// Many soft blobs on fixed offsets, so the cloud is solid in the middle and hides soldiers behind it.
fn smoke_clouds(smokes: &[kickback_sim::Smoke], now: f32, solid: &mut Batch) {
    for smoke in smokes {
        let age = SMOKE_SECONDS - smoke.left;
        let grow = (age / SMOKE_GROW_SECONDS).min(1.0);
        let grow = 1.0 - (1.0 - grow).powi(3);
        let fade = (smoke.left / 2.0).min(1.0);
        let seed = smoke.pos.x.to_bits() ^ smoke.pos.y.to_bits();
        for i in 0..34u32 {
            let h = (seed ^ i.wrapping_mul(2654435761)).wrapping_mul(2246822519);
            let angle = (h & 0xffff) as f32 / 65535.0 * TAU + now * 0.05;
            let reach = ((h >> 16) & 0xff) as f32 / 255.0;
            let offset = Vec2::from_angle(angle) * Vec2::new(1.25, 0.8) * reach * SMOKE_RADIUS * 0.75 * grow;
            let bob = Vec2::new((now * 0.4 + i as f32).sin(), (now * 0.3 + i as f32 * 1.7).cos()) * 6.0;
            let shade = 0.36 + ((h >> 24) & 0x3f) as f32 / 63.0 * 0.16 + (1.0 - reach) * 0.06;
            let size = SMOKE_RADIUS * (0.45 + 0.4 * (1.0 - reach)) * grow;
            let alpha = (0.95 - reach * 0.35) * fade;
            solid.sprite(smoke.pos + offset + bob + Vec2::Y * 30.0 * grow, size * 2.0, Vec4::new(shade * 1.04, shade, shade * 0.95, alpha));
        }
    }
}

fn bomb_and_site(world: &kickback_sim::World, now: f32, glow: &mut Batch, solid: &mut Batch) {
    let site = rules::site(world);
    let amber = Vec4::new(2.4, 1.3, 0.35, 0.55);
    let edge = Vec2::new(rules::SITE_RADIUS, 0.0);
    glow.streak(site - edge + Vec2::Y * 2.0, site + edge + Vec2::Y * 2.0, 2.0, amber, amber);
    for end in [site - edge, site + edge] {
        glow.streak(end, end + Vec2::Y * 26.0, 2.0, amber, amber.with_w(0.0));
    }
    let bomb = &world.bomb;
    let pos = match bomb.state {
        BombState::Carried(id) => match world.soldier(id) {
            Some(s) => s.pos + Vec2::new(-s.facing * 9.0, s.height() * 0.62),
            None => return,
        },
        BombState::Exploded => return,
        _ => bomb.pos + Vec2::Y * 5.0,
    };
    solid.solid(pos, Vec2::new(16.0, 10.0), 0.0, Vec4::new(0.13, 0.12, 0.1, 1.0));
    solid.solid(pos + Vec2::Y * 5.5, Vec2::new(11.0, 2.5), 0.0, Vec4::new(0.42, 0.33, 0.18, 1.0));
    let lit = match bomb.state {
        BombState::Planted { fuse } => (now / (0.12 + 0.9 * fuse / rules::BOMB_SECONDS)).fract() < 0.35,
        BombState::Defused => false,
        _ => (now * 1.2).fract() < 0.5,
    };
    if lit {
        glow.sprite(pos + Vec2::new(4.0, 2.0), 16.0, Vec4::new(7.0, 0.5, 0.2, 1.0));
    }
}

fn tracer(batch: &mut Batch, origin: Vec2, head: Vec2, vel: Vec2, kind: WeaponKind, fade: f32) {
    let (length, width, power): (f32, f32, f32) = match kind {
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket | WeaponKind::Mortar => (320.0, 2.6, 14.0),
        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr => (130.0, 1.8, 7.0),
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver => (100.0, 1.6, 5.5),
        WeaponKind::Shotgun | WeaponKind::SawnOff => (60.0, 1.4, 4.0),
    };
    let dir = vel.normalize_or_zero();
    // Never draw the tail behind the muzzle.
    let length = length.min((head - origin).dot(dir).max(0.0));
    let tail = head - dir * length;
    let core = Vec4::new(power, power * 0.62, power * 0.3, fade);
    let end = Vec4::new(power * 0.3, power * 0.08, 0.0, 0.0);
    batch.streak(head, tail, width, core, end);
    batch.streak(head, tail, width * 4.0, core * Vec4::new(0.12, 0.1, 0.08, 1.0), end * 0.1);
}

fn flash(batch: &mut Batch, pos: Vec2, dir: Vec2, scale: f32, kind: WeaponKind, fade: f32) {
    // (angle from the barrel, length, width) of each flame spike.
    let spikes: &[(f32, f32, f32)] = match kind {
        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr => &[(0.0, 40.0, 13.0), (1.3, 11.0, 4.5), (-1.3, 11.0, 4.5)],
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver => &[(0.0, 28.0, 11.0), (0.7, 12.0, 5.0), (-0.7, 12.0, 5.0)],
        WeaponKind::Shotgun | WeaponKind::SawnOff => &[(0.0, 50.0, 22.0), (0.45, 26.0, 9.0), (-0.45, 26.0, 9.0)],
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket | WeaponKind::Mortar => &[(0.0, 60.0, 16.0), (1.57, 22.0, 9.0), (-1.57, 22.0, 9.0)],
    };
    let a = fade.sqrt();
    let flame = Vec4::new(7.0, 2.8, 0.6, a);
    for &(angle, length, width) in spikes {
        let d = Vec2::from_angle(angle + rand(-0.06, 0.06)).rotate(dir);
        batch.spike(pos, d, length * scale * rand(0.8, 1.15), width * scale, flame);
    }
    let core = match kind {
        WeaponKind::Shotgun | WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket | WeaponKind::Mortar => 22.0,
        _ => 15.0,
    };
    batch.sprite(pos + dir * 3.0, core * scale, Vec4::new(6.0, 3.6, 1.4, a));
}

#[derive(Default)]
struct Batch {
    positions: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Batch {
    fn quad(&mut self, corners: [Vec2; 4], uvs: [[f32; 2]; 4], colors: [Vec4; 4]) {
        let base = self.positions.len() as u32;
        for i in 0..4 {
            self.positions.push(corners[i].extend(0.0).to_array());
            self.uvs.push(uvs[i]);
            self.colors.push(colors[i].to_array());
        }
        self.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// A line with soft sides, `head_color` at `head` fading to `tail_color`.
    fn streak(&mut self, head: Vec2, tail: Vec2, width: f32, head_color: Vec4, tail_color: Vec4) {
        let side = (head - tail).normalize_or(Vec2::X).perp() * width;
        self.quad(
            [head + side, head - side, tail - side, tail + side],
            [[0.5, 0.0], [0.5, 1.0], [0.5, 1.0], [0.5, 0.0]],
            [head_color, head_color, tail_color, tail_color],
        );
    }

    /// A round soft blob of diameter `size`.
    fn sprite(&mut self, center: Vec2, size: f32, color: Vec4) {
        let h = size * 0.5;
        self.quad(
            [center + Vec2::new(-h, -h), center + Vec2::new(h, -h), center + Vec2::new(h, h), center + Vec2::new(-h, h)],
            [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            [color; 4],
        );
    }

    /// A hard-edged rotated rectangle.
    fn solid(&mut self, center: Vec2, size: Vec2, angle: f32, color: Vec4) {
        let x = Vec2::from_angle(angle) * size.x * 0.5;
        let y = Vec2::from_angle(angle).perp() * size.y * 0.5;
        self.quad([center - x - y, center + x - y, center + x + y, center - x + y], [[0.5, 0.5]; 4], [color; 4]);
    }

    /// A flame tongue: bright at `base`, thin and transparent at the tip.
    fn spike(&mut self, base: Vec2, dir: Vec2, length: f32, width: f32, color: Vec4) {
        let mid = base + dir * length * 0.35;
        let side = dir.perp() * width * 0.5;
        let edge = color * Vec4::new(0.5, 0.4, 0.3, 0.5);
        self.quad(
            [base, mid + side, base + dir * length, mid - side],
            [[0.5, 0.5], [0.5, 0.0], [0.5, 0.5], [0.5, 1.0]],
            [color, edge, color.with_w(0.0), edge],
        );
    }

    fn write(mut self, mesh: &mut Mesh) {
        if self.indices.is_empty() {
            // Empty buffers are invalid on some backends, so keep one invisible triangle.
            self.quad([Vec2::ZERO; 4], [[0.5, 0.5]; 4], [Vec4::ZERO; 4]);
        }
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        mesh.insert_indices(Indices::U32(self.indices));
    }
}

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
    DT, Event, Map, PlayerId, WeaponKind, artillery, biome,
    map::Material,
    grenades::{SMOKE_GROW_SECONDS, SMOKE_RADIUS, SMOKE_SECONDS},
    rules,
    squads::OrderKind,
};

/// Landing speed of a fall from about a storey up. Harder landings shake the view.
const BIG_DROP: f32 = 650.0;
const ROCKET_SMOKE_EVERY: f32 = 0.012;

use crate::{LocalPlayer, Scatter, ScatterKind, Sim, SimEvent, camera::{CursorWorld, Shake}, graphics::Graphics, guns::{Eject, quiet}, lighting::{Heat, LightFlash, PropMaterial, SceneLights, WritesDepth}, sight::Seen, weather::{Daylight, Weather, gust}, z};

const MAX_SPARKS: usize = 400;
const MAX_PUFFS: usize = 1400;
const MAX_CASINGS: usize = 200;
const MAX_CHIPS: usize = 900;
const MAX_PRINTS: usize = 240;
/// Seconds a boot print stays in the mud.
const PRINT_LIFE: f32 = 30.0;
const MAX_HOLES: usize = 500;
const HOLE_LIFE: f32 = 90.0;
const GRAVITY: f32 = 900.0;
const MAX_SCORCHES: usize = 16;
const SCORCH_LIFE: f32 = 20.0;

pub struct FxPlugin;

impl Plugin for FxPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(Material2dPlugin::<GlowMaterial>::default())
            .init_resource::<Fx>()
            .add_systems(Startup, setup)
            .add_systems(PreUpdate, set_limits.run_if(resource_changed::<Graphics>))
            .add_systems(Update, (simulate, spawn_from_events, draw).chain());
    }
}

pub(crate) type GlowMaterial = ExtendedMaterial2d<ColorMaterial, Additive>;

/// Turns the soft ColorMaterial into an additive one, so flashes and tracers light up what is behind them.
#[derive(AsBindGroup, TypePath, Clone)]
pub(crate) struct Additive {
    /// Added to its depth for the draw order only: something that stands behind the soldiers can still glow after the light pass.
    pub after: f32,
}

impl MaterialExtension2d for Additive {
    fn depth_bias(&self) -> Option<f32> {
        Some(self.after)
    }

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

/// Birds, casings, debris, FOB posts: solid things that take the light like the ground does.
#[derive(Component)]
struct SolidMesh;

/// Smoke and dust. They blend, so they write no depth. Drawn after the light pass, which would light a cloud
/// unevenly by what is behind it.
#[derive(Component)]
struct SmokeMesh;

#[derive(Component)]
struct ScorchMesh;

/// The FOB flag and its post. They stand behind the soldiers, so they never hide a fight.
#[derive(Component)]
struct PostMesh;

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
    glows: Vec<Glow>,
    puffs: Vec<Puff>,
    casings: Vec<Bit>,
    chips: Vec<Bit>,
    scorches: Vec<Scorch>,
    max_puffs: usize,
    max_sparks: usize,
    /// Barrel heat per soldier: 0 cold, 1 after a long burst.
    heat: HashMap<PlayerId, f32>,
    /// Artillery strikes: where, and seconds since.
    blasts: Vec<(Vec2, f32)>,
    /// Rubble heaps that still smoke: middle, half width, seconds left.
    smolders: Vec<(Vec2, f32, f32)>,
    birds: Vec<Bird>,
    /// Boot prints in wet ground: where, seconds old.
    prints: Vec<(Vec2, f32)>,
    /// x of each soldier's last boot print.
    strides: HashMap<PlayerId, f32>,
    /// Map seed and revision the birds and the bullet holes belong to.
    map_for: Option<(u64, u32)>,
    /// Bullet holes in the terrain: where, surface normal, seconds old.
    holes: Vec<(Vec2, Vec2, f32)>,
}

/// A crow on a roof. Shots and blasts nearby send the flock up and away; it comes back later.
struct Bird {
    perch: Vec2,
    pos: Vec2,
    vel: Vec2,
    /// Seconds until it lands on its perch again, 0 while perched.
    away: f32,
    phase: f32,
}

/// A few crows on each roof.
fn perch_birds(map: &Map) -> Vec<Bird> {
    let mut rng = fastrand::Rng::with_seed(map.seed);
    let mut birds = Vec::new();
    for &(lo, hi) in &map.backdrops {
        for _ in 0..rng.usize(2..6) {
            let x = rng.f32() * (hi.x - lo.x) + lo.x;
            let Some(roof) = map.raycast(Vec2::new(x, hi.y + 400.0), Vec2::new(x, lo.y)) else { continue };
            birds.push(Bird { perch: roof.point, pos: roof.point, vel: Vec2::ZERO, away: 0.0, phase: rng.f32() * TAU });
        }
    }
    birds
}

fn set_limits(graphics: Res<Graphics>, mut fx: ResMut<Fx>) {
    fx.max_puffs = (MAX_PUFFS as f32 * graphics.particles()) as usize;
    fx.max_sparks = (MAX_SPARKS as f32 * graphics.particles()) as usize;
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut glow_materials: ResMut<Assets<GlowMaterial>>,
    mut solid_materials: ResMut<Assets<PropMaterial>>,
    mut soft_materials: ResMut<Assets<ColorMaterial>>,
) {
    let soft = images.add(soft_dot());
    let base = ColorMaterial { texture: Some(soft), alpha_mode: AlphaMode2d::Blend, ..default() };
    commands.spawn((
        GlowMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(glow_materials.add(GlowMaterial { base: base.clone(), extension: Additive { after: 0.0 } })),
        Transform::from_xyz(0.0, 0.0, z::LIGHTS),
        NoFrustumCulling,
    ));
    commands.spawn((
        SolidMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(solid_materials.add(PropMaterial { base: base.clone(), extension: WritesDepth {} })),
        Transform::from_xyz(0.0, 0.0, z::PARTICLES - 1.0),
        NoFrustumCulling,
    ));
    commands.spawn((
        PostMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(solid_materials.add(PropMaterial { base: base.clone(), extension: WritesDepth {} })),
        Transform::from_xyz(0.0, 0.0, z::SOLDIERS - 5.0),
        NoFrustumCulling,
    ));
    commands.spawn((
        SmokeMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(soft_materials.add(base.clone())),
        Transform::from_xyz(0.0, 0.0, z::LIGHTS - 0.25),
        NoFrustumCulling,
    ));
    commands.spawn((
        ScorchMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(soft_materials.add(base)),
        Transform::from_xyz(0.0, 0.0, z::SPLATS + 0.5),
        NoFrustumCulling,
    ));
}

/// White with a smooth round alpha falloff. Quads sample the middle texel to draw solid shapes.
pub(crate) fn soft_dot() -> Image {
    const N: u32 = 64;
    let mut data = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let p = (Vec2::new(x as f32, y as f32) + 0.5) / N as f32 * 2.0 - 1.0;
            let a = (1.0 - p.length_squared()).max(0.0).powi(2);
            data.extend_from_slice(&[255, 255, 255, (a * 255.0) as u8]);
        }
    }
    Image::new(
        Extent3d { width: N, height: N, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    )
}

pub(crate) fn empty_mesh() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    Batch::default().write(&mut mesh);
    mesh
}

/// A puff of dust at the feet, with flecks of mud when it rains.
fn kick(fx: &mut Fx, soil: Vec4, feet: Vec2, vel: Vec2, size: f32, rain: f32) {
    let life = rand(0.6, 1.1);
    let dust = (soil * 1.3).with_w(0.3 * (1.0 - 0.7 * rain));
    let puff = Puff { pos: feet + Vec2::Y * 3.0, vel, size, grow: size * 1.6, drift: Vec2::new(0.0, 6.0), color: dust, life, max_life: life };
    push(&mut fx.puffs, fx.max_puffs, puff);
    if rain > 0.3 {
        for _ in 0..2 {
            let chip = Bit {
                pos: feet + Vec2::Y * 2.0,
                vel: Vec2::new(vel.x * rand(1.5, 3.0), rand(80.0, 180.0)),
                angle: rand(0.0, TAU),
                spin: rand(-12.0, 12.0),
                size: Vec2::splat(rand(1.5, 2.6)),
                color: Vec4::new(0.07, 0.05, 0.035, 1.0),
                bounces: 0,
                resting: false,
                life: rand(1.0, 2.0),
                fade: 1.0,
            };
            push(&mut fx.chips, MAX_CHIPS, chip);
        }
    }
}

/// One puff of dust off cloth, stone or wood.
fn dust(fx: &mut Fx, pos: Vec2, vel: Vec2, size: f32, color: Vec4) {
    let life = rand(0.5, 0.9);
    let cap = fx.max_puffs;
    push(&mut fx.puffs, cap, Puff { pos, vel, size: size * rand(0.7, 1.2), grow: size * 2.2, drift: Vec2::new(0.0, 6.0), color, life, max_life: life });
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
    mut seen_rubble: Local<Option<usize>>,
    (mut scatters, mut cases): (MessageReader<Scatter>, MessageReader<Eject>),
    time: Res<Time>,
    weather: Res<Weather>,
) {
    for e in cases.read() {
        eject(&mut fx, e);
    }
    for s in scatters.read() {
        scatter(&mut fx, &sim.0.map, s);
    }
    let me_pos = sim.0.soldier(me.0).map(|s| s.pos);
    let events: Vec<&Event> = events.read().map(|e| &e.0).collect();
    let blasts: Vec<Vec2> = events.iter().filter_map(|e| if let Event::Explosion { pos, .. } | Event::StrikeLanded { pos } = **e { Some(pos) } else { None }).collect();
    let map_key = (sim.0.map.seed, sim.0.map.revision);
    if fx.map_for != Some(map_key) {
        // Holes in blocks that a blast knocked away go with them.
        let map = &sim.0.map;
        fx.holes.retain(|&(at, n, _)| map.raycast(at + n * 3.0, at - n * 3.0).is_some());
        if fx.map_for.is_none_or(|(seed, _)| seed != map_key.0) {
            fx.birds = perch_birds(&sim.0.map);
        }
        fx.map_for = Some(map_key);
    }
    let dt = time.delta_secs().min(0.05);
    // Blocks that broke out come down as chunks in a cloud of dust. A new round starts a new map.
    let rubble = &sim.0.map.rubble;
    if let Some(fresh) = seen_rubble.and_then(|n| rubble.get(n..)) {
        for r in fresh {
            let blast = blasts.iter().copied().filter(|b| b.distance(r.pos) < 700.0).min_by(|a, b| a.distance(r.pos).total_cmp(&b.distance(r.pos)));
            crumble(&mut fx, r, blast);
        }
        if let Some(p) = me_pos.filter(|_| fresh.len() >= 4) {
            shake.trauma += (0.6 - p.distance(fresh[0].pos) / 3000.0).max(0.0);
        }
    }
    *seen_rubble = Some(rubble.len());
    for &event in &events {
        match *event {
            Event::Shot { shooter, muzzle, dir, weapon } => {
                shot(&mut fx, muzzle, dir, weapon, quiet(&sim.0, shooter));
                let warm = match weapon {
                    WeaponKind::Sniper | WeaponKind::Shotgun | WeaponKind::SawnOff | WeaponKind::Revolver => 0.22,
                    WeaponKind::GrenadeLauncher | WeaponKind::Rocket => 0.35,
                    WeaponKind::Minigun => 0.02,
                    _ => 0.06,
                };
                let heat = fx.heat.entry(shooter).or_default();
                *heat = (*heat + warm).min(1.2);
                if shooter == me.0 {
                    shake.trauma += match weapon {
                        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr | WeaponKind::Ak | WeaponKind::Aug => 0.12,
                        WeaponKind::Minigun => 0.04,
                        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Vector => 0.08,
                        WeaponKind::Revolver => 0.2,
                        WeaponKind::Shotgun | WeaponKind::SawnOff => 0.3,
                        WeaponKind::Sniper => 0.4,
                        WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => 0.3,
                    };
                    // The view kicks back against the shot.
                    let kick = match weapon {
                        WeaponKind::Minigun => 2.5,
                        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Vector => 6.0,
                        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr | WeaponKind::Ak | WeaponKind::Aug => 10.0,
                        WeaponKind::Revolver => 16.0,
                        WeaponKind::Shotgun | WeaponKind::SawnOff => 30.0,
                        WeaponKind::Sniper => 38.0,
                        WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => 18.0,
                    };
                    shake.punch(-dir * kick);
                }
            }
            Event::Impact { pos, normal, weapon } => {
                impact(&mut fx, &sim.0.map, pos, normal, weapon);
                push(&mut fx.holes, MAX_HOLES, (pos, normal, 0.0));
                if let Some(p) = me_pos {
                    shake.trauma += 0.12 * (1.0 - p.distance(pos) / 220.0).max(0.0);
                }
            }
            Event::Hit { victim, .. } if victim == me.0 => shake.trauma += 0.3,
            Event::Explosion { pos, .. } => {
                explosion(&mut fx, &sim.0.map, pos);
                if let Some(p) = me_pos {
                    let near = (1.0 - p.distance(pos) / 1600.0).max(0.0);
                    shake.trauma += near.powf(0.6);
                    shake.punch((p - pos).normalize_or(Vec2::Y) * 55.0 * near * near);
                }
            }
            Event::StrikeLanded { pos } => {
                strike_blast(&mut fx, pos);
                // A barrage drops many shells. Only the close ones hit the view hard.
                let near = me_pos.map_or(0.7, |p| (1.0 - p.distance(pos) / 1400.0).clamp(0.3, 1.0));
                shake.trauma = shake.trauma.max(near);
                if near > 0.5 {
                    shake.blast = Some(0.0);
                }
                if let Some(p) = me_pos {
                    shake.punch((p - pos).normalize_or(Vec2::Y) * 75.0 * near);
                }
            }
            Event::GrenadeBounced { pos, speed } => bounce(&mut fx, pos, speed),
            // Your own throw: the whole body puts its weight behind it, and the view goes with it.
            Event::GrenadeThrown { id, .. } if id == me.0 => {
                if let Some(s) = sim.0.soldier(id) {
                    shake.punch(s.aim_dir() * 10.0);
                    shake.trauma += 0.06;
                }
            }
            // The weight of a blow goes through both bodies, and the dust flies out of the uniform.
            Event::Struck { by, victim, pos, dir, knife } => {
                if by == me.0 || victim == me.0 {
                    shake.punch(Vec2::X * dir * if knife { 14.0 } else { 30.0 });
                    shake.trauma += if knife { 0.12 } else { 0.26 };
                }
                for _ in 0..if knife { 2 } else { 6 } {
                    let vel = Vec2::new(dir * rand(30.0, 150.0), rand(-20.0, 70.0));
                    dust(&mut fx, pos + Vec2::new(rand(-3.0, 3.0), rand(-5.0, 5.0)), vel, 5.0, Vec4::new(0.4, 0.36, 0.29, 0.34));
                }
            }
            Event::Clashed { pos } => {
                if let Some(p) = me_pos {
                    shake.trauma += 0.25 * (1.0 - p.distance(pos) / 160.0).max(0.0);
                }
                for _ in 0..9 {
                    let k = rand(0.6, 1.3);
                    let chip = Bit {
                        pos,
                        vel: Vec2::from_angle(rand(0.2, TAU / 2.0 - 0.2)) * rand(70.0, 260.0),
                        angle: rand(0.0, TAU),
                        spin: rand(-22.0, 22.0),
                        size: Vec2::new(rand(1.6, 3.6), rand(0.7, 1.2)),
                        color: Vec4::new(0.26 * k, 0.17 * k, 0.1 * k, 1.0),
                        bounces: 1,
                        resting: false,
                        life: rand(1.5, 3.0),
                        fade: 1.0,
                    };
                    push(&mut fx.chips, MAX_CHIPS, chip);
                }
                dust(&mut fx, pos, Vec2::Y * 20.0, 6.0, Vec4::new(0.42, 0.39, 0.33, 0.3));
            }
            Event::Vaulted { hand, .. } => dust(&mut fx, hand + Vec2::Y * 2.0, Vec2::Y * 12.0, 4.0, Vec4::new(0.42, 0.39, 0.33, 0.28)),
            Event::Flashbang { pos } => {
                let glow = |kind, scale, life| Glow { kind, pos, vel: Vec2::ZERO, dir: Vec2::X, scale, life, max_life: life };
                fx.glows.push(glow(GlowKind::Light(1100.0), 1.0, 0.6));
                fx.glows.push(glow(GlowKind::Ring, 320.0, 0.25));
            }
            Event::Landed { id, speed } if speed > 280.0 => {
                // Only a drop from more than a storey shakes the view. A plain jump lands at about 410.
                if id == me.0 && speed > BIG_DROP {
                    shake.punch(Vec2::new(0.0, -((speed - BIG_DROP) * 0.06).min(24.0)));
                }
                if let Some(s) = sim.0.soldier(id) {
                    let k = ((speed - 280.0) / 500.0).clamp(0.2, 1.0);
                    for side in [-1.0, 1.0] {
                        kick(&mut fx, soil(&sim.0.map, s.pos.x), s.pos, Vec2::new(side * rand(60.0, 140.0) * k, rand(10.0, 40.0)), 10.0 + 10.0 * k, weather.0.rain);
                    }
                }
            }
            _ => {}
        }
    }
    let noises: Vec<Vec2> = events
        .iter()
        .filter_map(|e| match **e {
            Event::Shot { muzzle, .. } => Some(muzzle),
            Event::Explosion { pos, .. } | Event::StrikeLanded { pos } => Some(pos),
            _ => None,
        })
        .collect();
    for b in &mut fx.birds {
        if b.away <= 0.0 {
            if let Some(n) = noises.iter().find(|n| n.distance(b.perch) < 1100.0) {
                let away = (b.perch.x - n.x).signum();
                b.vel = Vec2::new(away * rand(140.0, 260.0), rand(160.0, 280.0));
                b.away = rand(35.0, 70.0);
            }
            continue;
        }
        b.away -= dt;
        b.phase += dt * 15.0;
        b.vel.y += (40.0 - b.vel.y) * dt * 0.6;
        b.pos += b.vel * dt;
        if b.away <= 0.0 {
            b.pos = b.perch;
        }
    }
    for p in &mut fx.prints {
        p.1 += dt;
    }
    for h in &mut fx.holes {
        h.2 += dt;
    }
    fx.holes.retain(|h| h.2 < HOLE_LIFE);
    fx.prints.retain(|p| p.1 < PRINT_LIFE);
    if weather.0.rain > 0.3 {
        for s in sim.0.soldiers.iter().filter(|s| s.alive && s.grounded) {
            let last = *fx.strides.entry(s.id).or_insert(s.pos.x);
            if (s.pos.x - last).abs() > 26.0 {
                fx.strides.insert(s.id, s.pos.x);
                push(&mut fx.prints, MAX_PRINTS, (s.pos, 0.0));
            }
        }
    }
    // Running feet kick up dust, or mud when the ground is wet. Water splashes are in water.rs.
    for s in sim.0.soldiers.iter().filter(|s| s.alive && s.grounded && s.vel.x.abs() > 180.0) {
        let wading = kickback_sim::water::water_at(&sim.0.map, &sim.0.water, s.pos.x).is_some_and(|l| s.pos.y < l + 2.0);
        if !wading && s.slide_left > 0.0 {
            // The boots plough up the ground in front of a slide.
            if fastrand::f32() < dt * 48.0 {
                let ahead = s.vel.x.signum();
                kick(&mut fx, soil(&sim.0.map, s.pos.x), s.pos + Vec2::new(ahead * rand(-6.0, 15.0), 1.0), Vec2::new(ahead * rand(20.0, 130.0), rand(20.0, 80.0)), 9.0, weather.0.rain);
            }
        } else if !wading && fastrand::f32() < dt * 7.0 {
            kick(&mut fx, soil(&sim.0.map, s.pos.x), s.pos, Vec2::new(-s.vel.x.signum() * rand(20.0, 60.0), rand(8.0, 30.0)), 7.0, weather.0.rain);
        }
    }
    // Breath in the cold air: a pale puff at the mouth now and then, more often while running.
    for s in sim.0.soldiers.iter().filter(|s| s.alive) {
        let rate = if s.vel.x.abs() > 180.0 { 1.1 } else { 0.45 };
        if fastrand::f32() < dt * rate {
            let max_puffs = fx.max_puffs;
            let life = rand(1.1, 1.6);
            push(&mut fx.puffs, max_puffs, Puff {
                pos: s.head_center() + Vec2::new(s.facing * 6.0, -2.5),
                vel: Vec2::new(s.facing * rand(16.0, 28.0) + s.vel.x * 0.4, rand(2.0, 8.0)),
                size: rand(3.0, 4.5),
                grow: rand(9.0, 13.0),
                drift: Vec2::new(0.0, 5.0),
                color: Vec4::new(0.82, 0.85, 0.9, rand(0.1, 0.16)),
                life,
                max_life: life,
            });
        }
    }
}

/// Radius the white shock dome of an artillery strike grows toward.
const DOME_RADIUS: f32 = 3600.0;
const BLAST_SECONDS: f32 = 6.0;

/// An artillery strike: a white-hot core, a fireball and a shower of embers. The dome, the dust wave
/// and the mushroom cloud grow over the next seconds in `blast_tick`.
fn strike_blast(fx: &mut Fx, pos: Vec2) {
    let glow = |kind, pos, vel, scale, life| Glow { kind, pos, vel, dir: Vec2::X, scale, life, max_life: life };
    fx.glows.push(glow(GlowKind::Blast, pos, Vec2::ZERO, 1600.0, 0.6));
    fx.glows.push(glow(GlowKind::Light(7500.0), pos, Vec2::ZERO, 1.0, 3.5));
    fx.glows.push(glow(GlowKind::Ring, pos, Vec2::ZERO, 3400.0, 1.0));
    // A second, slower shock ring behind the first.
    fx.glows.push(glow(GlowKind::Ring, pos, Vec2::ZERO, 2200.0, 1.6));
    for _ in 0..110 {
        let v = Vec2::from_angle(rand(0.0, TAU / 2.0)) * rand(150.0, 1400.0);
        fx.glows.push(glow(GlowKind::Fire, pos + v * 0.1, v, rand(160.0, 380.0), rand(0.8, 2.2)));
    }
    for _ in 0..450 {
        let v = Vec2::from_angle(rand(0.1, TAU / 2.0 - 0.1)) * rand(400.0, 3000.0);
        push(&mut fx.glows, fx.max_sparks, glow(GlowKind::Ember, pos, v, rand(1.0, 3.0), rand(1.5, 4.5)));
    }
    // Earth and concrete thrown high over the field.
    for _ in 0..120 {
        let s = rand(3.0, 11.0);
        let shade = rand(0.4, 1.0);
        let chip = Bit {
            pos: pos + Vec2::new(rand(-120.0, 120.0), rand(0.0, 60.0)),
            vel: Vec2::from_angle(rand(0.25, TAU / 2.0 - 0.25)) * rand(600.0, 2000.0),
            angle: rand(0.0, TAU),
            spin: rand(-20.0, 20.0),
            size: Vec2::new(s, s * rand(0.5, 1.0)),
            color: Vec4::new(0.13 * shade, 0.1 * shade, 0.08 * shade, 1.0),
            bounces: 1,
            resting: false,
            life: rand(4.0, 7.0),
            fade: 1.0,
        };
        push(&mut fx.chips, MAX_CHIPS, chip);
    }
    fx.blasts.push((pos, 0.0));
}

fn dome_radius(age: f32) -> f32 {
    DOME_RADIUS * (1.0 - (-age * 2.6).exp())
}

/// Keeps an artillery strike going: a dust wave runs out along the ground under the dome, and a
/// rust-brown column climbs and spreads into a cap.
fn blast_tick(fx: &mut Fx, map: &Map, dt: f32) {
    let mut puffs = Vec::new();
    for (pos, age) in &mut fx.blasts {
        *age += dt;
        let (pos, age) = (*pos, *age);
        let mut puff = |at: Vec2, vel: Vec2, size: f32, drift: Vec2, color: Vec4, life: f32| {
            puffs.push(Puff { pos: at, vel, size, grow: size * 0.8, drift, color, life, max_life: life });
        };
        if age < 2.2 {
            let r = dome_radius(age);
            for side in [-1.0, 1.0] {
                for _ in 0..(180.0 * dt).ceil() as usize {
                    let x = pos.x + side * r * rand(0.85, 1.0);
                    let at = Vec2::new(x, map.ground_height(x).max(pos.y - 200.0) + rand(0.0, 50.0));
                    let shade = rand(0.06, 0.11);
                    puff(at, Vec2::new(side * rand(150.0, 450.0), rand(40.0, 220.0)), rand(30.0, 110.0), Vec2::new(0.0, rand(10.0, 30.0)), Vec4::new(shade * 1.15, shade, shade * 0.85, rand(0.4, 0.6)), rand(4.0, 8.0));
                }
            }
        }
        // The column: dark at the root, rust-brown higher up.
        if age < 4.5 {
            for _ in 0..(200.0 * dt).ceil() as usize {
                let at = pos + Vec2::new(rand(-170.0, 170.0), rand(0.0, 80.0));
                let t = rand(0.0, 1.0);
                let color = Vec4::new(0.06 + 0.14 * t, 0.04 + 0.06 * t, 0.03 + 0.03 * t, rand(0.85, 0.95));
                puff(at, Vec2::new(rand(-50.0, 50.0), rand(1000.0, 1600.0)), rand(70.0, 140.0), Vec2::new(rand(-6.0, 6.0), rand(130.0, 200.0)), color, rand(12.0, 18.0));
            }
        }
        // The cap rolls out from the top of the column.
        if (0.9..5.5).contains(&age) {
            let top = 400.0 + 1700.0 * (age / 4.5).min(1.0);
            for _ in 0..(90.0 * dt).ceil() as usize {
                let side = if fastrand::bool() { 1.0 } else { -1.0 };
                let at = pos + Vec2::new(side * rand(0.0, 220.0), top + rand(-110.0, 110.0));
                let t = rand(0.0, 1.0);
                let color = Vec4::new(0.15 + 0.12 * t, 0.075 + 0.06 * t, 0.045 + 0.04 * t, rand(0.8, 0.92));
                puff(at, Vec2::new(side * rand(200.0, 700.0), rand(-40.0, 120.0)), rand(90.0, 180.0), Vec2::new(side * rand(5.0, 20.0), rand(40.0, 70.0)), color, rand(11.0, 16.0));
            }
        }
    }
    fx.blasts.retain(|(_, age)| *age < BLAST_SECONDS);
    for p in puffs {
        push(&mut fx.puffs, fx.max_puffs, p);
    }
}

/// The white condensation dome of an artillery strike: a thin bright shell over a hazy inside, above the ground only.
fn blast_dome(blasts: &[(Vec2, f32)], air: &Lit, solid: &mut Batch) {
    for &(pos, age) in blasts.iter().filter(|(_, age)| *age < 1.5) {
        let r = dome_radius(age);
        let fade = (1.0 - age / 1.5).powf(1.5);
        for (share, size, alpha) in [(1.0, 0.07, 0.55), (0.93, 0.14, 0.2), (0.7, 0.3, 0.12), (0.4, 0.45, 0.1)] {
            let ring = r * share;
            let n = ((ring / 18.0) as usize).clamp(12, 120);
            for i in 0..n {
                let a = std::f32::consts::PI * i as f32 / (n - 1) as f32;
                solid.sprite(pos + Vec2::from_angle(a) * ring, ring * size + 30.0, air.ambient * Vec4::new(0.96, 0.96, 0.94, alpha * fade));
            }
        }
    }
}

/// The light smoke and dust hang in: the sky, then every lamp, fire and flash near a puff.
struct Lit {
    ambient: Vec4,
    /// Toward the sun or the moon, as long as it is strong.
    sun: Vec2,
    lights: Vec<(Vec2, f32, Vec3)>,
}

impl Lit {
    fn new(scene: &SceneLights, daylight: &Daylight) -> Lit {
        let night = daylight.night;
        Lit {
            ambient: Vec4::new(1.0 - night, 1.0 - night, 1.0 - 0.9 * night, 1.0),
            sun: Vec2::new(0.62, 0.78) * daylight.sun().max_element() * 0.55,
            lights: scene.0.clone(),
        }
    }

    /// The colour of a puff at its four corners: brighter on the side its light comes from, so it reads as a round body.
    fn on(&self, at: Vec2, color: Vec4) -> [Vec4; 4] {
        let (mut glow, mut from) = (Vec3::ZERO, self.sun);
        for &(pos, radius, c) in &self.lights {
            let to = pos - at;
            let d = to.length() / radius;
            if d < 1.0 {
                let k = (1.0 - d * d).powi(2) / (1.0 + 6.0 * d * d) * 0.6;
                glow += c * k;
                from += to.normalize_or_zero() * c.max_element() * k * 1.6;
            }
        }
        // Scaled as a whole: many fires stay orange.
        let glow = glow / (glow.max_element() / 3.5).max(1.0);
        let body = (color.truncate() * (self.ambient.truncate() + glow)).extend(color.w);
        let from = from.clamp_length_max(1.0);
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| {
            let k = 1.0 + 0.42 * Vec2::new(x, y).dot(from);
            (body.truncate() * k).extend(body.w)
        })
    }
}

/// The colour of the top soil at x, for what blasts, bullets and boots throw up: brown earth, snow, dry dust or peat.
fn soil(map: &Map, x: f32) -> Vec4 {
    const SOILS: [Vec4; 4] =
        [Vec4::new(0.2, 0.15, 0.1, 1.0), Vec4::new(0.6, 0.64, 0.72, 1.0), Vec4::new(0.42, 0.32, 0.2, 1.0), Vec4::new(0.13, 0.115, 0.08, 1.0)];
    biome::weights(map, x).into_iter().zip(SOILS).map(|(w, c)| c * w).sum()
}

fn explosion(fx: &mut Fx, map: &Map, pos: Vec2) {
    let glow = |kind, pos, vel, scale, life| Glow { kind, pos, vel, dir: Vec2::X, scale, life, max_life: life };
    fx.glows.push(glow(GlowKind::Blast, pos, Vec2::ZERO, 230.0, 0.16));
    fx.glows.push(glow(GlowKind::Ring, pos, Vec2::ZERO, 340.0, 0.28));
    fx.glows.push(glow(GlowKind::Light(760.0), pos, Vec2::ZERO, 1.0, 0.55));
    // Many small tongues that burst out fast. A few big ones read as crystals.
    for _ in 0..46 {
        let v = Vec2::from_angle(rand(0.05, TAU / 2.0 - 0.05)) * rand(60.0, 620.0) + Vec2::Y * 60.0;
        fx.glows.push(glow(GlowKind::Fire, pos + v * 0.06, v, rand(16.0, 46.0), rand(0.16, 0.5)));
    }
    for _ in 0..60 {
        let v = Vec2::from_angle(rand(0.2, TAU / 2.0 - 0.2)) * rand(250.0, 900.0);
        let g = glow(GlowKind::Ember, pos, v, rand(0.8, 1.6), rand(0.5, 1.4));
        push(&mut fx.glows, fx.max_sparks, g);
    }
    // It clears fast, so a house that sags behind it is seen in time.
    for i in 0..26 {
        let life = rand(1.1, 3.0);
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
        push(&mut fx.puffs, fx.max_puffs, puff);
    }
    // Fine dust that hangs over the spot long after, thin enough to see through. It is there to catch the light.
    let ground = soil(map, pos.x);
    for _ in 0..7 {
        let life = rand(8.0, 14.0);
        let puff = Puff {
            pos: pos + Vec2::new(rand(-90.0, 90.0), rand(5.0, 90.0)),
            vel: Vec2::new(rand(-40.0, 40.0), rand(5.0, 40.0)),
            size: rand(38.0, 70.0),
            grow: rand(24.0, 44.0),
            drift: Vec2::new(0.0, rand(-2.0, 3.0)),
            color: (ground * 1.5 + Vec4::splat(0.06)).with_w(rand(0.06, 0.11)),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, fx.max_puffs, puff);
    }
    for _ in 0..8 {
        let s = rand(1.5, 3.0);
        let shade = rand(0.5, 1.0);
        let chip = Bit {
            pos,
            vel: Vec2::from_angle(rand(0.15, TAU / 2.0 - 0.15)) * rand(150.0, 450.0),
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
        push(&mut fx.puffs, fx.max_puffs, puff);
    }
}

fn shot(fx: &mut Fx, muzzle: Vec2, dir: Vec2, weapon: WeaponKind, quiet: bool) {
    if !quiet {
        flare(fx, muzzle, dir, weapon);
    }

    // Smoke builds up over a burst and hangs in the air after it.
    let wisps = match weapon {
        WeaponKind::Shotgun | WeaponKind::SawnOff | WeaponKind::Sniper => 3,
        // 33 shots a second would fill the puff budget.
        WeaponKind::Minigun => (fastrand::f32() < 0.3) as usize,
        _ => 1,
    };
    for _ in 0..wisps {
        if fx.puffs.len() >= fx.max_puffs {
            fx.puffs.remove(0);
        }
        let life = rand(1.5, 2.6);
        fx.puffs.push(Puff {
            pos: muzzle + dir * rand(2.0, 14.0),
            vel: dir * rand(20.0, 70.0) + Vec2::new(rand(-6.0, 6.0), rand(12.0, 26.0)),
            size: rand(7.0, 12.0),
            grow: rand(20.0, 34.0),
            drift: Vec2::new(0.0, 6.0),
            color: Vec4::new(0.42, 0.41, 0.4, rand(0.05, 0.085)),
            life,
            max_life: life,
        });
    }
}

fn flare(fx: &mut Fx, muzzle: Vec2, dir: Vec2, weapon: WeaponKind) {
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
        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Minigun => (120.0, 0.07),
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver | WeaponKind::Vector => (100.0, 0.06),
        WeaponKind::Shotgun | WeaponKind::SawnOff => (150.0, 0.09),
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => (170.0, 0.12),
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
}

/// Brass, hulls and the links of a belt.
fn eject(fx: &mut Fx, e: &Eject) {
    let brass = Vec4::new(0.5, 0.31, 0.08, 1.0);
    let (size, color) = match e.kind {
        WeaponKind::Shotgun | WeaponKind::SawnOff => (Vec2::new(4.2, 1.8), Vec4::new(0.36, 0.03, 0.02, 1.0)),
        WeaponKind::GrenadeLauncher => (Vec2::new(4.4, 2.6), brass),
        WeaponKind::Sniper => (Vec2::new(4.6, 1.2), brass),
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Vector => (Vec2::new(1.9, 1.0), brass),
        WeaponKind::Revolver => (Vec2::new(2.3, 1.0), brass),
        _ => (Vec2::new(3.0, 1.05), brass),
    };
    let mut throw = |size: Vec2, color: Vec4, k: f32| {
        push(&mut fx.casings, MAX_CASINGS, Bit {
            pos: e.at + if e.count > 1 { Vec2::new(rand(-2.5, 2.5), rand(-2.0, 2.0)) } else { Vec2::ZERO },
            vel: e.vel * k * rand(0.5, 1.35) + Vec2::new(rand(-22.0, 22.0), rand(-12.0, 28.0)),
            angle: rand(0.0, TAU),
            spin: rand(-30.0, 30.0),
            size,
            color,
            bounces: 0,
            resting: false,
            life: rand(4.0, 7.0),
            fade: 1.0,
        });
    };
    for _ in 0..e.count {
        throw(size, color, 1.0);
    }
    if e.kind == WeaponKind::Lmg {
        throw(Vec2::new(1.4, 1.0), Vec4::new(0.07, 0.07, 0.08, 1.0), 0.45);
    }
    // The open breech breathes out a little smoke.
    let life = rand(0.5, 0.9);
    let cap = fx.max_puffs;
    push(&mut fx.puffs, cap, Puff { pos: e.at, vel: e.vel * 0.12 + Vec2::Y * 12.0, size: 2.5, grow: 9.0, drift: Vec2::new(0.0, 14.0), color: Vec4::new(0.5, 0.49, 0.47, 0.13), life, max_life: life });
}

/// What a bullet knocks out of each material: (sparks per shot, dust colour, chip colour, chip shape, how far debris sprays).
fn debris(m: Material) -> (f32, Vec4, Vec4, Vec2, f32) {
    match m {
        Material::Earth => (0.0, Vec4::new(0.2, 0.15, 0.1, 1.0), Vec4::new(0.17, 0.12, 0.08, 1.0), Vec2::new(1.0, 0.8), 1.4),
        Material::Concrete => (0.35, Vec4::new(0.3, 0.29, 0.27, 1.0), Vec4::new(0.36, 0.35, 0.33, 1.0), Vec2::new(1.0, 0.7), 1.0),
        Material::Brick => (0.25, Vec4::new(0.26, 0.185, 0.145, 1.0), Vec4::new(0.24, 0.105, 0.066, 1.0), Vec2::new(1.0, 0.7), 1.0),
        Material::Rubble => (0.2, Vec4::new(0.3, 0.24, 0.19, 1.0), Vec4::new(0.36, 0.27, 0.21, 1.0), Vec2::new(1.0, 0.7), 1.2),
        Material::Metal => (1.0, Vec4::new(0.16, 0.15, 0.14, 1.0), Vec4::new(0.3, 0.3, 0.3, 1.0), Vec2::new(0.8, 0.5), 0.5),
        Material::Wood => (0.15, Vec4::new(0.3, 0.23, 0.15, 1.0), Vec4::new(0.42, 0.3, 0.17, 1.0), Vec2::new(2.6, 0.5), 0.9),
    }
}

/// Brick and plaster dust in the air.
const DUST: Vec4 = Vec4::new(0.25, 0.2, 0.165, 1.0);

/// Glass falls in glinting splinters, leaves flutter out slower.
fn scatter(fx: &mut Fx, map: &Map, s: &Scatter) {
    let size = s.max - s.min;
    let spot = || Vec2::new(rand(s.min.x, s.max.x), rand(s.min.y, s.max.y));
    let (count, color, speed, bits) = match s.kind {
        ScatterKind::Wave => return dust_wave(fx, map, s.min, s.max),
        ScatterKind::Dust => {
            for _ in 0..((size.x * size.y / 2600.0) as usize).clamp(3, 12) {
                let life = rand(1.4, 3.6);
                let puff = Puff {
                    pos: spot(),
                    vel: s.push * rand(0.0, 0.5) + Vec2::new(rand(-60.0, 60.0), rand(-30.0, 50.0)),
                    size: rand(12.0, 26.0),
                    grow: rand(24.0, 48.0),
                    drift: Vec2::new(0.0, 5.0),
                    color: (DUST * rand(0.75, 1.1)).with_w(rand(0.22, 0.42)),
                    life,
                    max_life: life,
                };
                push(&mut fx.puffs, fx.max_puffs, puff);
            }
            return;
        }
        ScatterKind::Trickle => {
            // A thin veil that sinks, with crumbs falling through it.
            for _ in 0..(size.x / 26.0) as usize + 1 {
                let life = rand(1.2, 2.4);
                let puff = Puff {
                    pos: spot(),
                    vel: Vec2::new(rand(-6.0, 6.0), rand(-150.0, -60.0)),
                    size: rand(5.0, 10.0),
                    grow: rand(12.0, 22.0),
                    drift: Vec2::new(0.0, -14.0),
                    color: (DUST * rand(0.9, 1.2)).with_w(rand(0.12, 0.26)),
                    life,
                    max_life: life,
                };
                push(&mut fx.puffs, fx.max_puffs, puff);
            }
            ((size.x / 14.0) as usize + 1, Vec3::new(0.24, 0.2, 0.16), 0.25, Vec2::new(0.9, 2.6))
        }
        ScatterKind::Splinters(c) => (((size.x * size.y) / 70.0).clamp(6.0, 16.0) as usize, c, 1.0, Vec2::new(5.0, 17.0)),
        ScatterKind::Shards(c) => (((size.x * size.y) / 110.0).clamp(3.0, 14.0) as usize, c, 0.8, Vec2::new(2.4, 6.5)),
        ScatterKind::Glass => ((size.x * size.y / 90.0).clamp(8.0, 30.0) as usize, Vec3::new(0.62, 0.72, 0.8), 1.0, Vec2::new(1.0, 3.2)),
        ScatterKind::Leaves(c) => (((size.x * size.y) / 160.0).clamp(4.0, 26.0) as usize, c, 0.4, Vec2::new(1.6, 2.6)),
    };
    let thin = if matches!(s.kind, ScatterKind::Splinters(_)) { Vec2::new(0.12, 0.26) } else { Vec2::new(0.3, 0.8) };
    for _ in 0..count {
        let s_ = rand(bits.x, bits.y);
        let chip = Bit {
            pos: spot(),
            vel: s.push * rand(0.3, 1.0) + Vec2::new(rand(-60.0, 60.0), rand(-20.0, 80.0)) * speed,
            angle: rand(0.0, TAU),
            spin: rand(-20.0, 20.0) * speed,
            size: Vec2::new(s_, s_ * rand(thin.x, thin.y)),
            color: (color * rand(0.7, 1.3)).extend(if s.kind == ScatterKind::Glass { 0.75 } else { 1.0 }),
            bounces: 1,
            resting: false,
            life: rand(1.5, 3.0),
            fade: 1.0,
        };
        push(&mut fx.chips, MAX_CHIPS, chip);
    }
    if s.kind == ScatterKind::Glass {
        for _ in 0..6 {
            let g = Glow {
                kind: GlowKind::Spark,
                pos: Vec2::new(rand(s.min.x, s.max.x), rand(s.min.y, s.max.y)),
                vel: s.push * rand(0.2, 0.8) + Vec2::new(rand(-80.0, 80.0), rand(-40.0, 60.0)),
                dir: Vec2::X,
                scale: rand(0.5, 1.0),
                life: rand(0.15, 0.4),
                max_life: 0.4,
            };
            push(&mut fx.glows, fx.max_sparks, g);
        }
    }
}

/// A block coming down: a few big tumbling chunks, small chips and dust. Near a blast the chunks fly out from it.
fn crumble(fx: &mut Fx, r: &kickback_sim::map::Rubble, blast: Option<Vec2>) {
    let (_, dust, chip, shape, _) = debris(r.material);
    let half = r.width * 0.5;
    let center = r.pos + Vec2::new(0.0, r.width * 0.5);
    let fling = |p: Vec2| match blast {
        Some(b) => (p - b).normalize_or(Vec2::Y) * rand(250.0, 750.0) * (1.0 - b.distance(p) / 700.0).max(0.2) + Vec2::new(0.0, rand(80.0, 260.0)),
        None => Vec2::new(rand(-50.0, 50.0), rand(-40.0, 40.0)),
    };
    for _ in 0..rand(2.0, 4.0) as usize {
        let s = rand(9.0, 20.0).min(r.width * 0.6);
        let pos = center + Vec2::new(rand(-half, half), rand(-half, half)) * 0.6;
        push(
            &mut fx.chips,
            MAX_CHIPS,
            Bit {
                pos,
                vel: fling(pos),
                angle: rand(0.0, TAU),
                spin: rand(-5.0, 5.0),
                size: Vec2::new(s, s * rand(0.55, 0.9)) * Vec2::new(shape.x.min(1.6), 1.0),
                color: (chip * rand(0.5, 0.85)).with_w(1.0),
                bounces: 1,
                resting: false,
                life: rand(5.0, 9.0),
                fade: 1.0,
            },
        );
    }
    for _ in 0..(r.width / 5.0).clamp(3.0, 9.0) as usize {
        let s = rand(2.5, 6.0);
        let pos = r.pos + Vec2::new(rand(-half, half), rand(0.0, r.width));
        push(
            &mut fx.chips,
            MAX_CHIPS,
            Bit {
                pos,
                vel: fling(pos) * 1.3 + Vec2::new(rand(-70.0, 70.0), rand(-60.0, 90.0)),
                angle: rand(0.0, 6.28),
                spin: rand(-8.0, 8.0),
                size: Vec2::new(s, s * rand(0.6, 1.0)) * shape,
                color: (chip * rand(0.65, 1.0)).with_w(1.0),
                bounces: 2,
                resting: false,
                life: rand(2.0, 3.5),
                fade: 1.0,
            },
        );
    }
    for _ in 0..3 {
        let life = rand(2.5, 4.5);
        let puff = Puff {
            pos: r.pos + Vec2::new(rand(-half, half), rand(0.0, r.width)),
            vel: Vec2::new(rand(-30.0, 30.0), rand(-50.0, 10.0)),
            size: rand(18.0, 30.0),
            grow: rand(30.0, 55.0),
            drift: Vec2::new(rand(-10.0, 10.0), 8.0),
            color: (dust * rand(0.85, 1.1)).with_w(rand(0.4, 0.6)),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, fx.max_puffs, puff);
    }
}

/// The dust of a fallen building: a low wave rolling out both ways along the ground and a slow column over the ruin.
fn dust_wave(fx: &mut Fx, map: &Map, min: Vec2, max: Vec2) {
    let mid = (min.x + max.x) * 0.5;
    let count = ((max.x - min.x) * 0.22).clamp(18.0, 60.0) as usize;
    for k in 0..count {
        let x = rand(min.x, max.x);
        let wave = k % 3 != 0;
        let low = min.y.max(map.ground_height(x));
        let out = if x < mid { -1.0 } else { 1.0 };
        let life = rand(3.5, 7.5);
        let puff = Puff {
            pos: Vec2::new(x, if wave { low + rand(6.0, 40.0) } else { rand(low, max.y) }),
            vel: if wave { Vec2::new(out * rand(180.0, 480.0), rand(0.0, 40.0)) } else { Vec2::new(rand(-30.0, 30.0), rand(10.0, 50.0)) },
            size: rand(30.0, 60.0),
            grow: rand(35.0, 75.0),
            drift: Vec2::new(0.0, if wave { 3.0 } else { 10.0 }),
            color: (DUST * rand(0.75, 1.05)).with_w(rand(0.3, 0.5)),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, fx.max_puffs, puff);
    }
    if max.y - min.y > 200.0 {
        fx.smolders.push((Vec2::new(mid, map.ground_height(mid)), (max.x - min.x) * 0.5, 22.0));
    }
}

fn impact(fx: &mut Fx, map: &Map, pos: Vec2, normal: Vec2, weapon: WeaponKind) {
    let tangent = normal.perp();
    let material = map.material_at(pos - normal * 2.0);
    let (spark_share, mut dust, mut chip, shape, spray) = debris(material);
    if material == Material::Earth {
        dust = soil(map, pos.x);
        chip = dust * 0.85;
    }
    // A shotgun blast lands 8 pellets at once, so each one gets less.
    let power = match weapon {
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket => 1.8,
        WeaponKind::Shotgun | WeaponKind::SawnOff => 0.4,
        _ => 1.0,
    };
    let sparks = (16.0 * power * spark_share).round() as usize;
    for _ in 0..sparks {
        let life = rand(0.08, 0.3);
        let g = Glow {
            kind: GlowKind::Spark,
            pos: pos + normal,
            vel: Vec2::from_angle(rand(-1.2, 1.2)).rotate(normal) * rand(220.0, 720.0),
            dir: normal,
            scale: rand(0.7, 1.3),
            life,
            max_life: life,
        };
        push(&mut fx.glows, fx.max_sparks, g);
    }
    if sparks > 0 {
        fx.glows.push(Glow {
            kind: GlowKind::Light(70.0),
            pos: pos + normal * 4.0,
            vel: Vec2::ZERO,
            dir: normal,
            scale: 1.0,
            life: 0.08,
            max_life: 0.08,
        });
    }
    // A quick jet of grit along the normal, then a slow cloud that hangs.
    for i in 0..(6.0 * power * spray).round() as usize {
        let life = rand(0.35, 0.7);
        let shade = rand(0.8, 1.15);
        let puff = Puff {
            pos: pos + normal * (2.0 + i as f32 * 2.0),
            vel: Vec2::from_angle(rand(-0.35, 0.35)).rotate(normal) * rand(160.0, 340.0) * spray.min(1.2),
            size: rand(6.0, 12.0),
            grow: rand(60.0, 100.0),
            drift: Vec2::new(0.0, -120.0),
            color: (dust * shade).with_w(rand(0.45, 0.65)),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, fx.max_puffs, puff);
    }
    for i in 0..(4.0 * power).round() as usize {
        let life = rand(0.9, 1.8);
        let shade = rand(0.85, 1.1);
        let puff = Puff {
            pos: pos + normal * (3.0 + i as f32 * 3.0) + tangent * rand(-4.0, 4.0),
            vel: normal * rand(30.0, 110.0) + tangent * rand(-45.0, 45.0),
            size: rand(13.0, 22.0),
            grow: rand(30.0, 55.0),
            drift: Vec2::new(0.0, 6.0),
            color: (dust * shade).with_w(rand(0.3, 0.5)),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, fx.max_puffs, puff);
    }
    for _ in 0..(rand(6.0, 11.0) * power * spray) as usize {
        if fx.chips.len() >= MAX_CHIPS {
            fx.chips.remove(0);
        }
        let s = rand(1.8, 4.2);
        let shade = rand(0.65, 1.05);
        fx.chips.push(Bit {
            pos: pos + normal * 2.0,
            vel: Vec2::from_angle(rand(-0.9, 0.9)).rotate(normal) * rand(200.0, 520.0) * spray.sqrt(),
            angle: rand(0.0, 6.28),
            spin: rand(-25.0, 25.0),
            size: Vec2::new(s, s * rand(0.6, 1.0)) * shape,
            color: (chip * shade).with_w(1.0),
            bounces: 1,
            resting: false,
            life: rand(1.0, 2.0),
            fade: 1.0,
        });
    }
}

fn simulate(time: Res<Time>, sim: Res<Sim>, seen: Res<crate::sight::Seen>, weather: Res<Weather>, mut fx: ResMut<Fx>) {
    let dt = time.delta_secs().min(0.05);
    let now = time.elapsed_secs();
    let map = &sim.0.map;
    let fx = &mut *fx;

    // A hot barrel smokes: thin wisps that curl up from the muzzle, thicker the hotter it is.
    fx.heat.retain(|_, h| {
        *h -= dt * 0.22;
        *h > 0.0
    });
    for s in sim.0.soldiers.iter().filter(|s| s.alive && s.held().overheated) {
        fx.heat.insert(s.id, 1.2);
    }
    for (&id, &heat) in &fx.heat {
        let Some(s) = sim.0.soldier(id).filter(|s| s.alive) else { continue };
        if heat < 0.2 || fastrand::f32() > (heat - 0.2) * dt * 40.0 {
            continue;
        }
        let life = rand(1.2, 2.2);
        let puff = Puff {
            pos: s.muzzle() + Vec2::new(rand(-2.0, 2.0), 2.0),
            vel: Vec2::new(rand(-8.0, 8.0), rand(20.0, 45.0)),
            size: rand(3.0, 6.0),
            grow: rand(14.0, 24.0),
            drift: Vec2::new((rand(-1.0, 1.0)) * 30.0, 22.0),
            color: Vec4::new(0.55, 0.55, 0.55, rand(0.1, 0.22) * heat.min(1.0)),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, fx.max_puffs, puff);
    }

    // Breath steams in the cold, faster on the run.
    for s in sim.0.soldiers.iter().filter(|s| s.alive && seen.shows(s.id)) {
        let rate = 0.5 + (s.vel.x.abs() / 260.0).min(1.0);
        if fastrand::f32() > dt * rate || biome::weights(map, s.pos.x)[biome::Biome::Winter as usize] < 0.6 {
            continue;
        }
        let life = rand(0.8, 1.3);
        let puff = Puff {
            pos: s.head_center() + Vec2::new(s.facing.signum() * 7.0, -2.0),
            vel: s.vel * 0.6 + Vec2::new(s.facing.signum() * rand(18.0, 30.0), rand(0.0, 8.0)),
            size: rand(2.0, 3.0),
            grow: rand(9.0, 14.0),
            drift: Vec2::new(0.0, 8.0),
            color: Vec4::new(0.7, 0.74, 0.8, 0.2),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, fx.max_puffs, puff);
    }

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
                if g.pos.y < map.ground_height(g.pos.x) {
                    g.life = 0.0;
                }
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
    blast_tick(fx, map, dt);
    for g in &sim.0.grenades {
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
            push(&mut fx.puffs, fx.max_puffs, puff);
        }
    }

    for p in &mut fx.puffs {
        p.life -= dt;
        p.pos += p.vel * dt;
        p.vel *= 1.0 - 2.2 * dt;
        p.vel += p.drift * dt;
        // The wind takes old smoke more than a fresh burst.
        p.vel.x += 46.0 * gust(weather.wind, p.pos.x, now) * (1.0 - p.life / p.max_life).min(0.5) * dt;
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
        match map.floor_ray(b.pos, next) {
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

    // A fresh heap of rubble keeps smoking for a while, thinner as it cools.
    for s in &mut fx.smolders {
        s.2 -= dt;
    }
    fx.smolders.retain(|s| s.2 > 0.0);
    for k in 0..fx.smolders.len() {
        let (at, half, left) = fx.smolders[k];
        let heat = (left / 30.0).min(1.0);
        // Fires still burn in the heap for the first seconds, then only embers glow.
        // The heap center comes from the ground line, which ignores craters and rubble.
        let top = |x: f32| map.raycast(Vec2::new(x, at.y + 400.0), Vec2::new(x, at.y - 400.0)).map_or(at, |h| h.point);
        if fastrand::f32() < heat * heat * dt * 12.0 {
            let pos = top(at.x + rand(-half, half) * 0.8) + Vec2::new(0.0, rand(0.0, 20.0));
            let life = rand(0.4, 1.0);
            let fire = Glow { kind: GlowKind::Fire, pos, vel: Vec2::new(rand(-15.0, 15.0), rand(20.0, 60.0)), dir: Vec2::X, scale: rand(18.0, 46.0) * heat, life, max_life: life };
            push(&mut fx.glows, fx.max_sparks, fire);
            let light = Glow { kind: GlowKind::Light(260.0 * heat), pos, vel: Vec2::ZERO, dir: Vec2::X, scale: 0.5, life: 0.25, max_life: 0.25 };
            push(&mut fx.glows, fx.max_sparks, light);
        }
        if fastrand::f32() < heat * dt * 7.0 {
            let pos = top(at.x + rand(-half, half)) + Vec2::new(0.0, rand(0.0, 14.0));
            let vel = Vec2::new(rand(-60.0, 60.0), rand(160.0, 340.0));
            let ember = Glow { kind: GlowKind::Ember, pos, vel, dir: Vec2::X, scale: rand(0.6, 1.3), life: rand(0.8, 1.8), max_life: 1.8 };
            push(&mut fx.glows, fx.max_sparks, ember);
        }
        if fastrand::f32() > heat * dt * 9.0 {
            continue;
        }
        let life = rand(4.0, 7.0);
        let puff = Puff {
            pos: top(at.x + rand(-half, half)) + Vec2::new(0.0, rand(5.0, 30.0)),
            vel: Vec2::new(rand(-10.0, 10.0), rand(25.0, 55.0)),
            size: rand(10.0, 18.0),
            grow: rand(18.0, 30.0),
            drift: Vec2::new(14.0, 10.0),
            color: Vec4::new(0.1, 0.095, 0.09, rand(0.25, 0.45) * (0.4 + 0.6 * heat)),
            life,
            max_life: life,
        };
        push(&mut fx.puffs, fx.max_puffs, puff);
    }
}

fn draw(
    fx: Res<Fx>,
    sim: Res<Sim>,
    seen: Res<Seen>,
    me: Res<LocalPlayer>,
    cursor: Res<CursorWorld>,
    fixed: Res<Time<Fixed>>,
    mut meshes: ResMut<Assets<Mesh>>,
    glow_mesh: Single<&Mesh2d, With<GlowMesh>>,
    solid_mesh: Single<&Mesh2d, With<SolidMesh>>,
    (smoke_mesh, scorch_mesh, post_mesh): (Single<&Mesh2d, With<SmokeMesh>>, Single<&Mesh2d, With<ScorchMesh>>, Single<&Mesh2d, With<PostMesh>>),
    daylight: Res<Daylight>,
    scene: Res<SceneLights>,
    time: Res<Time>,
    mut lights: MessageWriter<LightFlash>,
    mut hot: ResMut<Heat>,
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
                // Big lights from blasts and fires light the scene with shadows. The sprite is only the glow in the air.
                let haze = if radius >= 200.0 {
                    let color = LinearRgba::rgb(1.0, 0.5, 0.2) * 5.0 * f;
                    lights.write(LightFlash { pos: g.pos, color, radius: (radius * 1.5).min(2400.0), life: 0.0, cone: Vec2::ZERO });
                    0.4
                } else {
                    1.0
                };
                glow.sprite(g.pos, radius * 2.0, Vec4::new(0.55, 0.22, 0.06, 0.24 * f * haze));
                glow.sprite(g.pos, radius * 0.7, Vec4::new(0.9, 0.42, 0.12, 0.26 * f * haze));
            }
            GlowKind::Flash(kind) => flash(&mut glow, g.pos, g.dir, g.scale, kind, f),
            GlowKind::Blast => {
                glow.sprite(g.pos, g.scale * (1.6 - f * 0.6), Vec4::new(12.0, 9.0, 5.0, f));
                glow.sprite(g.pos, g.scale * 3.0, Vec4::new(3.0, 1.2, 0.3, 0.5 * f));
            }
            GlowKind::Fire => {
                // Tongues that lick upward and flicker. A round sprite alone read as a red disc.
                let heat = f * f;
                let color = Vec4::new(4.0 * f + 0.6, 1.4 * heat + 0.15, 0.25 * heat, f);
                let size = g.scale * (1.8 - f * 0.8);
                let sway = (time.elapsed_secs() * 11.0 + g.pos.x * 0.13).sin() * 0.35;
                let up = (Vec2::new(sway, 1.0) + g.vel.normalize_or_zero() * 0.5).normalize();
                glow.spike(g.pos - up * size * 0.25, up, size * 1.3, size * 0.55, color);
                glow.spike(g.pos, (up + Vec2::new(-sway, 0.0)).normalize(), size * 0.8, size * 0.4, color * Vec4::new(1.2, 1.3, 1.0, 0.8));
                glow.sprite(g.pos, size * 0.5, color.with_w(f * 0.5));
            }
            GlowKind::Ember => {
                let tail = g.pos - g.vel * 0.03;
                let c = Vec4::new(5.0, 1.8, 0.4, f.min(1.0));
                glow.streak(g.pos, tail, 1.6 * g.scale, c, c * Vec4::new(0.4, 0.2, 0.1, 0.0));
            }
            GlowKind::Ring => {
                let r = g.scale * (1.0 - f).sqrt();
                glow.ring(g.pos, r, g.scale * 0.1 * f, Vec4::new(1.3, 1.1, 0.95, 0.14 * f));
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

    // Tracers light the ground and the walls they pass.
    let mut near: Vec<&Tracer> = fx.tracers.values().filter(|t| t.pos.distance(cursor.0) < 1500.0).collect();
    near.sort_by(|a, b| a.pos.distance_squared(cursor.0).total_cmp(&b.pos.distance_squared(cursor.0)));
    for t in near.into_iter().take(5) {
        let head = t.pos - t.vel * DT * (1.0 - alpha);
        lights.write(LightFlash { pos: head - t.vel.normalize_or_zero() * 30.0, color: LinearRgba::rgb(1.0, 0.6, 0.28) * 1.5, radius: 170.0, life: 0.0, cone: Vec2::ZERO });
    }

    let mut solid = Batch::default();
    let mut smoke = Batch::default();
    let air = Lit::new(&scene, &daylight);
    for b in fx.birds.iter().filter(|b| (b.pos - cursor.0).length() < 2500.0) {
        let ink = Vec4::new(0.025, 0.025, 0.03, 1.0);
        if b.away <= 0.0 {
            solid.solid(b.pos + Vec2::new(0.0, 3.0), Vec2::new(8.0, 4.0), 0.1, ink);
            solid.solid(b.pos + Vec2::new(4.0, 5.5), Vec2::new(3.0, 3.0), 0.0, ink);
            solid.solid(b.pos + Vec2::new(6.0, 5.5), Vec2::new(2.5, 1.0), 0.0, ink);
        } else {
            let flap = b.phase.sin() * 0.7;
            let dir = b.vel.x.signum();
            solid.solid(b.pos, Vec2::new(7.0, 3.0), 0.0, ink);
            for side in [-1.0, 1.0] {
                let a = side * (0.25 + flap);
                let tip = b.pos + Vec2::new(side * 6.0 * a.cos().abs() * dir.abs(), 6.0 * a.sin() * side);
                solid.solid((b.pos + tip) / 2.0, Vec2::new(8.0, 1.6), (tip - b.pos).to_angle(), ink);
            }
        }
    }
    for p in &fx.puffs {
        let f = p.life / p.max_life;
        // Fades in quickly, then out slowly.
        let a = p.color.w * f.min((1.0 - f) * 8.0).min(1.0);
        smoke.shaded(p.pos, p.size * 2.0, air.on(p.pos, p.color.with_w(a)));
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
    }
    let mut posts = Batch::default();
    fobs(&sim.0, cursor.0.x, now, &mut glow, &mut posts, &mut solid);
    revive_markers(&sim.0, me.0, now, &mut glow);
    order_mark(&sim.0, me.0, now, &mut glow, &mut solid);
    throw_arc(&sim.0, me.0, now, &mut glow, &mut solid);
    for (&id, &heat) in &fx.heat {
        if heat > 0.55
            && let Some(s) = sim.0.soldier(id).filter(|s| s.alive && seen.shows(s.id))
        {
            hot.0.push((s.muzzle() - s.aim_dir() * 8.0, 20.0, (heat - 0.55).min(0.5) * 1.6));
        }
    }
    smoke_clouds(&sim.0.smokes, now, &air, &mut smoke);
    blast_dome(&fx.blasts, &air, &mut smoke);
    strikes(&sim.0, me.0, cursor.0, now, &mut glow, &mut solid);
    let mut scorch = Batch::default();
    contact_shadows(&sim.0.map, &mut scorch);
    for &(at, age) in &fx.prints {
        let fade = 1.0 - age / PRINT_LIFE;
        scorch.solid(at + Vec2::new(0.0, 1.0), Vec2::new(9.0, 2.2), 0.0, Vec4::new(0.02, 0.015, 0.01, 0.55 * fade));
    }
    for &(at, normal, age) in &fx.holes {
        let fade = ((HOLE_LIFE - age) / 10.0).min(1.0);
        let at = at - normal;
        scorch.sprite(at, 7.0, Vec4::new(0.03, 0.025, 0.02, 0.35 * fade));
        scorch.solid(at, Vec2::splat(2.0), 0.0, Vec4::new(0.01, 0.008, 0.006, 0.9 * fade));
    }
    for s in &fx.scorches {
        let fade = (1.0 - s.age / SCORCH_LIFE).min(1.0);
        for &(c, size, _, color) in &s.blobs {
            scorch.sprite(c, size.x, color * Vec4::new(1.0, 1.0, 1.0, fade));
        }
    }

    if let Some(mut mesh) = meshes.get_mut(&glow_mesh.0) {
        glow.write(&mut mesh);
    }
    if let Some(mut mesh) = meshes.get_mut(&smoke_mesh.0) {
        smoke.write(&mut mesh);
    }
    if let Some(mut mesh) = meshes.get_mut(&solid_mesh.0) {
        solid.write(&mut mesh);
    }
    if let Some(mut mesh) = meshes.get_mut(&post_mesh.0) {
        posts.write(&mut mesh);
    }
    if let Some(mut mesh) = meshes.get_mut(&scorch_mesh.0) {
        scorch.write(&mut mesh);
    }
}

/// Soft shade on the ground at the foot of buildings and crates, so they sit on the ground and do not float.
fn contact_shadows(map: &Map, batch: &mut Batch) {
    let mut spans: Vec<(f32, f32)> = map
        .platforms
        .iter()
        .map(|p| p.points.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), &q| (lo.min(q), hi.max(q))))
        .filter(|(lo, hi)| (lo.y - map.ground_height((lo.x + hi.x) * 0.5)).abs() < 14.0)
        .map(|(lo, hi)| (lo.x, hi.x))
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (a, b) in spans {
        match merged.last_mut() {
            Some(last) if a <= last.1 + 8.0 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    const SPREAD: f32 = 46.0;
    const RISE: f32 = 34.0;
    for (a, b) in merged {
        let (from, to) = (a - SPREAD, b + SPREAD);
        let mut x = from;
        while x < to {
            let nx = (x + 16.0).min(to);
            let edge = |x: f32| ((x - from).min(to - x) / SPREAD).clamp(0.0, 1.0);
            let shade = |x: f32| Vec4::new(0.0, 0.0, 0.0, 0.5 * edge(x) * edge(x));
            let (g0, g1) = (map.ground_height(x), map.ground_height(nx));
            batch.quad(
                [Vec2::new(x, g0 - 3.0), Vec2::new(nx, g1 - 3.0), Vec2::new(nx, g1 + RISE), Vec2::new(x, g0 + RISE)],
                [[0.5, 0.5]; 4],
                [shade(x), shade(nx), Vec4::ZERO, Vec4::ZERO],
            );
            x = nx;
        }
    }
}

/// Dots along the path of the grenade in hand, fading out toward where it goes off.
/// Many soft blobs on fixed offsets, so the cloud is solid in the middle and hides soldiers behind it.
fn smoke_clouds(smokes: &[kickback_sim::Smoke], now: f32, air: &Lit, batch: &mut Batch) {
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
            let at = smoke.pos + offset + bob + Vec2::Y * 30.0 * grow;
            batch.shaded(at, size * 2.0, air.on(at, Vec4::new(shade * 1.04, shade, shade * 0.95, alpha)));
        }
    }
}

/// Each FOB: a pole whose flag climbs as a team takes it, in that team's colour, and a painted line
/// with a low haze along the ground that marks the capture area.
fn fobs(world: &kickback_sim::World, around: f32, now: f32, glow: &mut Batch, solid: &mut Batch, front: &mut Batch) {
    let map = &world.map;
    let t = world.tick as f32 / kickback_sim::TICK_HZ as f32;
    for (k, (&fob, &control)) in map.fobs.iter().zip(&world.territory).enumerate() {
        if (fob.x - around).abs() > rules::FOB_REACH + 2500.0 {
            continue;
        }
        let wind = kickback_sim::weather::at(map, t, fob.x).wind;
        let holder = if control > 0.0 { kickback_sim::Team::Red } else { kickback_sim::Team::Blue };
        let team = if holder == world.attackers { Vec4::new(0.36, 0.045, 0.015, 1.0) } else { Vec4::new(0.03, 0.08, 0.34, 1.0) };
        let tint = Vec4::new(0.2, 0.19, 0.17, 1.0).lerp(team, control.abs());
        let (left, right) = (fob.x - rules::FOB_REACH, fob.x + rules::FOB_REACH);
        let mut x = left;
        while x < right {
            let w = 24.0f32.min(right - x);
            let (g0, g1) = (map.ground_height(x), map.ground_height(x + w));
            let edge = ((x - left).min(right - x - w) / 60.0).clamp(0.0, 1.0);
            // A dashed line, so it reads as a marked area and not as part of the ground.
            if ((x - left) / 24.0) as i32 % 2 == 0 {
                let line = tint.with_w(0.45);
                solid.quad([Vec2::new(x, g0 - 1.5), Vec2::new(x + w, g1 - 1.5), Vec2::new(x + w, g1 + 1.5), Vec2::new(x, g0 + 1.5)], [[0.5, 0.5]; 4], [line; 4]);
            }
            let haze = (tint * 0.35).with_w(0.35 * edge * (0.3 + 0.7 * control.abs()));
            glow.quad([Vec2::new(x, g0), Vec2::new(x + w, g1), Vec2::new(x + w, g1 + 160.0), Vec2::new(x, g0 + 160.0)], [[0.5, 0.5]; 4], [haze, haze, haze.with_w(0.0), haze.with_w(0.0)]);
            x += w;
        }
        // Tall stakes mark both edges of the area.
        for edge in [left, right] {
            let g = map.ground_height(edge);
            solid.prop(Vec2::new(edge, g + 40.0), Vec2::new(5.0, 80.0), 0.0, Vec4::new(0.07, 0.05, 0.035, 1.0));
            glow.sprite(Vec2::new(edge, g + 82.0), 26.0, (tint * 2.5).with_w(0.6));
        }
        let ground = map.ground_height(fob.x);
        let top = ground + crate::FOB_POLE;
        let steel = Vec4::new(0.16, 0.15, 0.14, 1.0);
        solid.prop(Vec2::new(fob.x, ground + crate::FOB_POLE * 0.5), Vec2::new(5.0, crate::FOB_POLE), 0.0, steel);
        // The lit side of the pole and a brass cap.
        solid.prop(Vec2::new(fob.x + 1.4, ground + crate::FOB_POLE * 0.5), Vec2::new(1.4, crate::FOB_POLE), 0.0, Vec4::new(0.12, 0.11, 0.1, 1.0));
        solid.sprite(Vec2::new(fob.x, top + 4.0), 11.0, Vec4::new(0.28, 0.19, 0.07, 1.0));
        glow.sprite(Vec2::new(fob.x + 1.5, top + 5.5), 5.0, Vec4::new(1.6, 1.2, 0.7, 0.5));
        // The flag hangs low on a neutral FOB and reaches the top once a team holds it.
        let fly = ground + 52.0 + (crate::FOB_POLE - 70.0) * control.abs();
        flag(solid, Vec2::new(fob.x + 2.5, fly), tint, control.abs(), holder == world.attackers, world.banners[holder.index()], wind, now + k as f32 * 1.9);
        supply_post(map, fob, control.abs(), now + k as f32, glow, solid);
    }
    // The guns on the train are drawn with the train.
    for (k, e) in world.emplacements.iter().enumerate().filter(|(_, e)| e.car.is_none()) {
        let crew = world.soldiers.iter().find(|s| s.alive && s.mount.as_ref().is_some_and(|m| m.at as usize == k));
        emplacement(map, e, crew, front);
    }
}

pub(crate) fn srgb(r: f32, g: f32, b: f32) -> Vec4 {
    Color::srgb(r, g, b).to_linear().to_vec4()
}

pub(crate) fn tone(c: Vec4, k: f32) -> Vec4 {
    (c.truncate() * k).extend(c.w)
}

/// A rounded burlap sandbag, lit from above, with a seam, a tied end and a dark edge.
fn sandbag(solid: &mut Batch, c: Vec2, size: Vec2, k: f32, flip: bool) {
    let cloth = tone(srgb(0.44, 0.38, 0.27), k);
    let (hw, hh) = (size.x * 0.5, size.y * 0.5);
    let r = size.y * 0.32;
    let ink = tone(cloth, 0.3);
    solid.rect(c - Vec2::new(hw - r, hh + 0.8), c + Vec2::new(hw - r, hh + 0.8), ink, ink);
    solid.rect(c - Vec2::new(hw + 0.8, hh - r), c + Vec2::new(hw + 0.8, hh - r), ink, ink);
    solid.rect(c - Vec2::new(hw - r, hh), c + Vec2::new(hw - r, hh), tone(cloth, 0.55), tone(cloth, 1.1));
    solid.rect(c - Vec2::new(hw, hh - r), c + Vec2::new(hw, hh - r), tone(cloth, 0.6), tone(cloth, 1.0));
    // Weave and a stitched seam along the side.
    let weave = tone(cloth, 0.7).with_w(0.5);
    solid.rect(c + Vec2::new(-hw + r, -hh * 0.2), c + Vec2::new(hw - r, -hh * 0.2 + 0.6), weave, weave);
    let seam = tone(cloth, 0.45);
    solid.rect(c + Vec2::new(-hw + r, hh * 0.35), c + Vec2::new(hw - r, hh * 0.35 + 0.7), seam, seam);
    // The tied end is pinched and darker, with a stub of cord.
    let end = if flip { -1.0 } else { 1.0 };
    let tie = c + Vec2::new(end * (hw - 2.2), 0.0);
    solid.rect(tie - Vec2::new(1.4, hh * 0.6), tie + Vec2::new(1.4, hh * 0.6), tone(cloth, 0.5), tone(cloth, 0.75));
    let cord = srgb(0.2, 0.16, 0.1);
    solid.rect(tie + Vec2::new(end.min(0.0) * 3.0 + 1.0, hh * 0.1), tie + Vec2::new(end.max(0.0) * 3.0 - 1.0 + 1.0, hh * 0.1 + 0.8), cord, cord);
    let lip = tone(cloth, 1.45);
    solid.rect(c + Vec2::new(-hw + r + 1.0, hh - 1.0), c + Vec2::new(hw - r - 1.0, hh), lip, lip);
}

/// A FOB gun behind a low ring of sandbags. The minigun's crew holds the gun itself, so a manned nest shows
/// only the tripod. The mortar tube leans toward where its crew aims.
fn emplacement(map: &kickback_sim::Map, e: &kickback_sim::emplacements::Emplacement, crew: Option<&kickback_sim::Soldier>, solid: &mut Batch) {
    let g = e.pos(map);
    let steel = srgb(0.2, 0.205, 0.21);
    let dark = srgb(0.12, 0.12, 0.125);
    let olive = srgb(0.25, 0.27, 0.18);
    for (i, side) in [-1.0f32, 1.0].into_iter().enumerate() {
        for b in 0..5 {
            let (row, col) = ((b / 3) as f32, (b % 3) as f32);
            let shade = 0.85 + 0.2 * (((b + i * 3) * 7 % 5) as f32 / 4.0);
            let x = e.x + side * (30.0 + col * 13.0 - row * 6.0);
            sandbag(solid, Vec2::new(x, map.ground_height(x) + 4.5 + row * 8.0), Vec2::new(14.5, 9.0), shade, (b + i) % 2 == 0);
        }
    }
    let facing = crew.map_or(1.0, |s| s.facing);
    if e.kind == WeaponKind::Minigun {
        let head = g + Vec2::new(0.0, 27.0);
        for lean in [-0.45f32, 0.0, 0.45] {
            let foot = g + Vec2::new(lean * 30.0, 0.0);
            solid.bar(foot, head, if lean == 0.0 { 2.0 } else { 2.8 }, steel);
            solid.rect(foot - Vec2::new(2.5, 0.0), foot + Vec2::new(2.5, 1.5), dark, steel);
        }
        solid.rect(head - Vec2::new(3.0, 3.0), head + Vec2::new(3.0, 3.0), dark, steel);
        if crew.is_none() {
            let dir = Vec2::from_angle(0.12);
            let up = dir.perp();
            let pivot = head + up * 2.0;
            // Barrels in a cluster, two clamps and a flash hider.
            for k in [-1.6f32, 0.0, 1.6] {
                solid.bar(pivot + dir * 10.0 + up * k, pivot + dir * 40.0 + up * k, 0.9, dark);
            }
            for at in [20.0, 34.0] {
                solid.bar(pivot + dir * at - up * 3.2, pivot + dir * at + up * 3.2, 1.3, steel);
            }
            solid.bar(pivot + dir * 39.0, pivot + dir * 43.0, 2.8, dark);
            // Receiver and motor housing, with a carry handle.
            solid.prop(pivot + dir * 2.0, Vec2::new(20.0, 9.0), 0.12, steel);
            solid.prop(pivot - dir * 10.0 + up * 0.5, Vec2::new(7.0, 7.5), 0.12, dark);
            solid.bar(pivot + up * 6.5 - dir * 4.0, pivot + up * 6.5 + dir * 6.0, 1.1, dark);
            solid.bar(pivot + up * 4.5 - dir * 4.0, pivot + up * 6.5 - dir * 4.0, 1.0, dark);
            solid.bar(pivot + up * 4.5 + dir * 6.0, pivot + up * 6.5 + dir * 6.0, 1.0, dark);
            // Ammo can below with a brass belt feeding up into the gun.
            let can = g + Vec2::new(-16.0, 6.0);
            solid.prop(can, Vec2::new(12.0, 11.0), 0.0, olive);
            solid.rect(can + Vec2::new(-6.0, 4.0), can + Vec2::new(6.0, 5.5), tone(olive, 0.6), tone(olive, 1.3));
            let brass = srgb(0.62, 0.47, 0.2);
            for i in 0..6 {
                let f = i as f32 / 5.0;
                let p = (can + Vec2::new(3.0, 6.0)).lerp(pivot - up * 3.0, f) + Vec2::new(-3.0, 2.0) * (f * (1.0 - f) * 4.0);
                solid.rect(p - Vec2::new(0.9, 1.6), p + Vec2::new(0.9, 1.6), tone(brass, 0.7), brass);
            }
        }
    } else {
        let base = g + Vec2::new(facing * 16.0, 3.0);
        let up: f32 = if crew.is_some() { 1.15 } else { 1.3 };
        let dir = Vec2::new(facing * up.cos(), up.sin());
        // Base plate dug into the ground.
        solid.quad([base + Vec2::new(-11.0, -3.0), base + Vec2::new(11.0, -3.0), base + Vec2::new(8.0, 1.5), base + Vec2::new(-8.0, 1.5)], [[0.5, 0.5]; 4], [dark, dark, steel, steel]);
        solid.rect(base + Vec2::new(-3.0, 0.0), base + Vec2::new(3.0, 3.0), dark, steel);
        // The tube, shaded round, with a muzzle ring and a band of lighter paint.
        let tube = srgb(0.21, 0.23, 0.16);
        solid.bar(base + dir * 1.0, base + dir * 44.0, 3.8, tube);
        solid.bar(base + dir * 42.0, base + dir * 46.0, 4.6, dark);
        solid.bar(base + dir * 12.0, base + dir * 14.0, 4.2, tone(tube, 1.4));
        // Bipod, its cross bar and the elevation screw.
        let collar = base + dir * 27.0;
        let side = Vec2::new(facing, 0.0);
        let (foot_a, foot_b) = (base + side * 13.0 + Vec2::new(0.0, -2.0), base + side * 19.0 + Vec2::new(0.0, -2.0));
        solid.bar(collar, foot_a, 1.8, steel);
        solid.bar(collar, foot_b, 1.8, tone(steel, 0.8));
        solid.bar(collar.lerp(foot_a, 0.6), collar.lerp(foot_b, 0.6), 1.0, dark);
        solid.bar(collar, collar.lerp((foot_a + foot_b) * 0.5, 0.45), 1.4, dark);
        // Its ammo crate with rounds standing in it.
        let crate_at = g + Vec2::new(-facing * 26.0, 0.0);
        let shell = srgb(0.3, 0.32, 0.24);
        for k in 0..3 {
            let x = crate_at.x - 8.0 + k as f32 * 8.0;
            let top = crate_at.y + 22.0 + (k % 2) as f32 * 1.5;
            solid.bar(Vec2::new(x, crate_at.y + 12.0), Vec2::new(x, top), 2.6, shell);
            solid.bar(Vec2::new(x, top), Vec2::new(x, top + 3.0), 1.6, srgb(0.6, 0.48, 0.22));
        }
        let mut quad = |p: [Vec2; 4], c: [Vec4; 4]| solid.quad(p, [[0.5, 0.5]; 4], c);
        crate::terrain::paint_crate(crate_at - Vec2::new(17.0, 0.0), crate_at + Vec2::new(17.0, 15.0), true, e.x.to_bits(), &mut quad);
    }
}

/// A field post at a FOB, so it reads as the place to heal and rearm: sandbags, a timber hut with a tin roof,
/// an ammo crate and a first-aid case. It goes up piece by piece while a team takes the FOB and comes
/// down again while it is lost. p is how far the take has got, 0 to 1.
fn supply_post(map: &kickback_sim::Map, fob: Vec2, p: f32, now: f32, glow: &mut Batch, solid: &mut Batch) {
    let stage = |a: f32, b: f32| ((p - a) / (b - a)).clamp(0.0, 1.0);
    let hx = fob.x + 80.0;
    let g = map.ground_height(hx - 32.0).min(map.ground_height(hx + 32.0));
    // The same timber as the wooden cover crates.
    let wood = srgb(0.42, 0.3, 0.19);
    let frame = srgb(0.29, 0.2, 0.12);
    let line = srgb(0.19, 0.13, 0.08);
    let hash = |i: u32| ((i.wrapping_mul(2654435761) ^ fob.x.to_bits()) % 1000) as f32 / 1000.0;

    let wall = stage(0.4, 0.7);
    if wall > 0.0 {
        let h = 58.0 * wall;
        let (x0, x1) = (hx - 30.0, hx + 30.0);
        solid.rect(Vec2::new(x0, g), Vec2::new(x1, g + h), tone(frame, 0.7), frame);
        // Boards, each its own tone, grimy low down, with a dark gap above.
        let mut y = g;
        let mut i = 0;
        while y < g + h {
            let top = (y + 8.0).min(g + h);
            let k = 0.85 + 0.25 * hash(i);
            let low = 0.6 + 0.4 * ((y - g) / 30.0).min(1.0);
            solid.rect(Vec2::new(x0, y), Vec2::new(x1, top - 1.0), tone(wood, 0.78 * k * low), tone(wood, 1.05 * k * low));
            // A butt joint somewhere along each board, with two nails.
            let jx = x0 + 10.0 + hash(i + 50) * 40.0;
            solid.rect(Vec2::new(jx, y), Vec2::new(jx + 0.8, top - 1.0), line, line);
            for nx in [jx - 2.5, jx + 3.0] {
                solid.rect(Vec2::new(nx, y + 3.5), Vec2::new(nx + 1.0, y + 4.5), srgb(0.12, 0.11, 0.1), srgb(0.3, 0.29, 0.27));
            }
            y = top;
            i += 1;
        }
        // Corner battens.
        for x in [x0, x1 - 4.0] {
            solid.rect(Vec2::new(x, g), Vec2::new(x + 4.0, g + h), tone(frame, 0.75), tone(frame, 1.15));
        }
        if wall >= 1.0 {
            // A plank door with a Z brace and a latch, and a small window with a cross bar.
            let (d0, d1) = (Vec2::new(hx - 16.0, g), Vec2::new(hx, g + 40.0));
            solid.rect(d0 - Vec2::new(1.5, 0.0), d1 + Vec2::new(1.5, 1.5), line, line);
            for k in 0..4 {
                let x = d0.x + k as f32 * 4.0;
                let t = 0.75 + 0.2 * hash(k + 90);
                solid.rect(Vec2::new(x, d0.y), Vec2::new(x + 3.4, d1.y), tone(frame, 0.75 * t), tone(frame, t));
            }
            for y in [g + 8.0, g + 32.0] {
                solid.rect(Vec2::new(d0.x, y), Vec2::new(d1.x, y + 3.0), tone(wood, 0.7), tone(wood, 0.95));
            }
            solid.bar(Vec2::new(d0.x + 1.0, g + 11.0), Vec2::new(d1.x - 1.0, g + 32.0), 1.6, tone(wood, 0.8));
            solid.rect(Vec2::new(d1.x - 4.0, g + 19.0), Vec2::new(d1.x - 2.0, g + 22.0), srgb(0.15, 0.15, 0.15), srgb(0.35, 0.35, 0.33));
            let (w0, w1) = (Vec2::new(hx + 7.0, g + 28.0), Vec2::new(hx + 21.0, g + 40.0));
            solid.rect(w0 - 1.5, w1 + 1.5, frame, tone(frame, 1.2));
            let pane = if p >= 1.0 { srgb(0.32, 0.22, 0.1) } else { srgb(0.04, 0.035, 0.03) };
            solid.rect(w0, w1, tone(pane, 0.6), pane);
            solid.rect(Vec2::new(w0.x, (w0.y + w1.y) * 0.5 - 0.5), Vec2::new(w1.x, (w0.y + w1.y) * 0.5 + 0.5), frame, frame);
            solid.rect(Vec2::new((w0.x + w1.x) * 0.5 - 0.5, w0.y), Vec2::new((w0.x + w1.x) * 0.5 + 0.5, w1.y), frame, frame);
        }
    }
    let posts = stage(0.2, 0.45);
    if posts > 0.0 {
        for x in [hx - 31.0, hx + 31.0] {
            let h = 64.0 * posts;
            solid.bar(Vec2::new(x, g), Vec2::new(x, g + h), 2.8, frame);
        }
    }
    // The tin roof drops onto the posts: corrugated sheet with rust runs and a lit front edge.
    let roof = stage(0.7, 0.9);
    if roof > 0.0 {
        let y = g + 66.0 + (1.0 - roof).powi(2) * 50.0;
        let tin = srgb(0.33, 0.34, 0.34);
        if roof >= 1.0 {
            let shadow = Vec4::new(0.0, 0.0, 0.0, 0.4);
            solid.rect(Vec2::new(hx - 30.0, y - 10.0), Vec2::new(hx + 30.0, y - 2.5), shadow.with_w(0.0), shadow);
        }
        solid.rect(Vec2::new(hx - 41.0, y - 3.5), Vec2::new(hx + 41.0, y + 3.5), tone(tin, 0.3), tone(tin, 0.4));
        let mut x = hx - 40.0;
        let mut i = 0;
        while x < hx + 40.0 {
            let k = if i % 2 == 0 { 1.15 } else { 0.7 };
            solid.rect(Vec2::new(x, y - 2.5), Vec2::new(x + 3.0, y + 2.5), tone(tin, 0.6 * k), tone(tin, k));
            x += 3.0;
            i += 1;
        }
        for k in 0..4 {
            let rx = hx - 34.0 + hash(k + 20) * 64.0;
            let rust = srgb(0.36, 0.17, 0.07).with_w(0.6);
            solid.rect(Vec2::new(rx, y - 2.5), Vec2::new(rx + 3.0 + hash(k + 30) * 6.0, y + 1.0), rust, rust.with_w(0.0));
        }
        solid.rect(Vec2::new(hx - 41.0, y + 2.5), Vec2::new(hx + 41.0, y + 3.5), tone(tin, 1.7), tone(tin, 1.7));
    }
    // Sandbags along the front, the first thing to go down.
    let bags = (stage(0.0, 0.25) * 9.0).round() as usize;
    for i in 0..bags {
        let (row, col) = ((i / 5) as f32, (i % 5) as f32);
        let shade = 0.85 + 0.2 * ((i * 7 % 5) as f32 / 4.0);
        sandbag(solid, Vec2::new(hx - 30.0 + col * 15.0 + row * 7.5, g + 4.5 + row * 8.0), Vec2::new(15.0, 9.0), shade, i % 2 == 0);
    }
    if p >= 1.0 {
        // A lantern under the eave.
        let flicker = 0.85 + 0.15 * (now * 9.0).sin() * (now * 3.7).sin();
        solid.rect(Vec2::new(hx + 21.0, g + 57.0), Vec2::new(hx + 23.0, g + 62.0), line, line);
        solid.rect(Vec2::new(hx + 20.0, g + 51.0), Vec2::new(hx + 24.0, g + 57.0), srgb(0.75, 0.55, 0.3), Vec4::new(1.0, 0.82, 0.45, 1.0));
        glow.sprite(Vec2::new(hx + 22.0, g + 54.0), 22.0, Vec4::new(2.4, 1.5, 0.6, 0.7 * flicker));
    }
    // Supplies on the other side of the pole drop in once the hut stands.
    let supplies = stage(0.55, 0.85);
    if supplies > 0.0 {
        let drop = (1.0 - supplies).powi(2) * 70.0;
        let cx = fob.x - 74.0;
        let cg = map.ground_height(cx - 20.0).min(map.ground_height(cx + 34.0));
        let ammo = Vec2::new(cx, cg + drop);
        let mut quad = |p: [Vec2; 4], c: [Vec4; 4]| solid.quad(p, [[0.5, 0.5]; 4], c);
        crate::terrain::paint_crate(ammo - Vec2::new(19.0, 0.0), ammo + Vec2::new(19.0, 22.0), true, fob.x.to_bits(), &mut quad);
        // First aid: an olive case with a white panel and a red cross, a handle and two latches.
        let aid = Vec2::new(cx + 33.0, cg + drop * 1.4);
        let case = srgb(0.27, 0.29, 0.18);
        let shadow = Vec4::new(0.0, 0.0, 0.0, 0.45);
        solid.rect(aid + Vec2::new(-15.0, -2.0), aid + Vec2::new(15.0, 3.0), shadow, shadow.with_w(0.0));
        solid.rect(aid - Vec2::new(12.0, 0.0), aid + Vec2::new(12.0, 18.0), tone(case, 0.45), tone(case, 0.6));
        solid.rect(aid - Vec2::new(11.0, -1.0), aid + Vec2::new(11.0, 17.0), tone(case, 0.78), tone(case, 1.12));
        solid.rect(aid + Vec2::new(-11.0, 11.5), aid + Vec2::new(11.0, 12.3), tone(case, 0.5), tone(case, 0.5));
        let white = srgb(0.8, 0.79, 0.74);
        solid.rect(aid + Vec2::new(-6.0, 2.5), aid + Vec2::new(6.0, 10.5), tone(white, 0.85), white);
        let red = srgb(0.62, 0.09, 0.06);
        solid.rect(aid + Vec2::new(-1.2, 3.5), aid + Vec2::new(1.2, 9.5), red, red);
        solid.rect(aid + Vec2::new(-4.0, 5.3), aid + Vec2::new(4.0, 7.7), red, red);
        for x in [-9.0, 7.0] {
            solid.rect(aid + Vec2::new(x, 13.0), aid + Vec2::new(x + 2.0, 16.0), srgb(0.2, 0.2, 0.2), srgb(0.42, 0.42, 0.4));
        }
        solid.bar(aid + Vec2::new(-4.0, 19.5), aid + Vec2::new(4.0, 19.5), 1.0, srgb(0.12, 0.12, 0.12));
        solid.rect(aid + Vec2::new(-11.0, 16.5), aid + Vec2::new(11.0, 17.0), tone(case, 1.6), tone(case, 1.6));
    }
}

/// A cloth flag on its pole at `hoist` (the top corner). Waves run out to the forked end; folds facing
/// the light are brighter. Once a team holds the FOB its pale sign shows: the flag its players drew, else
/// a chevron for the attackers and a ring for the defenders.
#[allow(clippy::too_many_arguments)]
fn flag(solid: &mut Batch, hoist: Vec2, tint: Vec4, held: f32, attackers: bool, banner: rules::Banner, wind: f32, t: f32) {
    const COLS: usize = 18;
    const ROWS: usize = 6;
    let (w, h) = (66.0, 40.0);
    let strength = 0.35 + 0.65 * wind;
    let phase = |u: f32| t * (4.0 + 4.0 * wind) - u * 7.0;
    // Where a point of the cloth is: `u` from the pole out, `v` from the top down.
    let at = |u: f32, v: f32| {
        let fork = 9.0 * (1.0 - (2.0 * v - 1.0).abs()) * u.powi(4);
        let ripple = phase(u).sin() * (1.5 + 3.0 * strength) * u.powf(1.5) + (phase(u) * 1.7 + v * 2.0).sin() * 0.8 * u;
        let droop = (1.0 - strength) * 14.0 * u * u;
        let shrink = 1.0 - 0.05 * (phase(u) * 2.0).cos().abs() * u;
        hoist + Vec2::new((u * w - fork) * shrink * (0.82 + 0.18 * strength), -v * h + ripple - droop)
    };
    let light = |u: f32| 0.86 + 0.26 * (phase(u) + 0.6).cos() * u.sqrt();
    for c in 0..COLS {
        let (u0, u1) = (c as f32 / COLS as f32, (c + 1) as f32 / COLS as f32);
        for r in 0..ROWS {
            let (v0, v1) = (r as f32 / ROWS as f32, (r + 1) as f32 / ROWS as f32);
            // A darker hem along the pole and a darker band along the top and bottom edges.
            let hem = if c == 0 { 0.6 } else if r == 0 || r == ROWS - 1 { 0.85 } else { 1.0 };
            let base = tint * hem;
            let (a, b) = ((base * light(u0)).with_w(1.0), (base * light(u1)).with_w(1.0));
            solid.quad([at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1)], [[0.5, 0.5]; 4], [a, b, b, a]);
        }
    }
    if held < 0.05 {
        return;
    }
    let sign = tint.lerp(FLAG_COLORS[banner.color as usize % FLAG_COLORS.len()], 0.85);
    // The pattern goes on in small cells that bend with the folds.
    let (cols, rows) = (33, 20);
    for cy in 0..rows {
        for cx in (0..cols).filter(|&cx| flag_mark(banner.style, attackers, (cx as f32 + 0.5) / cols as f32, (cy as f32 + 0.5) / rows as f32)) {
            let (u0, u1) = (cx as f32 / cols as f32, (cx + 1) as f32 / cols as f32);
            let (v0, v1) = (cy as f32 / rows as f32, (cy + 1) as f32 / rows as f32);
            let (a, b) = ((sign * light(u0)).with_w(held), (sign * light(u1)).with_w(held));
            solid.quad([at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1)], [[0.5, 0.5]; 4], [a, b, b, a]);
        }
    }
}

/// Colours a flag's pattern can take, by `Banner::color`: bone, soot, ochre, olive, ash and steel.
pub(crate) const FLAG_COLORS: [Vec4; rules::FLAG_COLORS as usize] = [
    Vec4::new(0.92, 0.88, 0.8, 1.0),
    Vec4::new(0.07, 0.065, 0.06, 1.0),
    Vec4::new(0.88, 0.62, 0.2, 1.0),
    Vec4::new(0.44, 0.5, 0.24, 1.0),
    Vec4::new(0.58, 0.57, 0.54, 1.0),
    Vec4::new(0.34, 0.42, 0.5, 1.0),
];

/// True where flag `style` has its pattern, at `u` from the pole out and `v` from the top down, both 0..1.
/// Style 0 is the side's own sign: a chevron for red, a ring for blue.
pub(crate) fn flag_mark(style: u8, attackers: bool, u: f32, v: f32) -> bool {
    // In cloth units, so round shapes stay round. Marks keep clear of the forked end.
    let p = Vec2::new(u * 66.0, v * 40.0);
    let near = |a: Vec2, b: Vec2, r: f32| {
        let e = b - a;
        p.distance(a + e * ((p - a).dot(e) / e.length_squared()).clamp(0.0, 1.0)) < r
    };
    let mid = Vec2::new(28.0, 20.0);
    match style {
        0 if attackers => near(Vec2::new(20.0, 8.0), Vec2::new(36.0, 20.0), 2.8) || near(Vec2::new(36.0, 20.0), Vec2::new(20.0, 32.0), 2.8),
        0 => (p.distance(mid) - 8.7).abs() < 2.8,
        1 => near(Vec2::new(11.0, 34.0), Vec2::new(50.0, 6.0), 4.0),
        2 => p.y > 5.0 && p.y < 35.0 && ((30.0..35.0).contains(&p.x) || (39.0..44.0).contains(&p.x)),
        3 => {
            let tooth = 2.0 * (p.x / 14.0 - (p.x / 14.0 + 0.5).floor()).abs();
            p.x > 6.0 && p.x < 52.0 && (p.y - 20.0 - 12.0 * (tooth - 0.5)).abs() < 2.8
        }
        4 => (p.distance(mid) - 11.0).abs() < 2.4 || p.distance(mid) < 4.0,
        5 => {
            let q = (p - mid).abs();
            (0.62..1.0).contains(&(q.x / 15.0 + q.y / 13.0))
        }
        6 => (p.x - mid.x).abs() < 13.0 && [12.0, 21.0].iter().any(|&c| (p.y - c - 0.55 * (p.x - mid.x).abs()).abs() < 2.6),
        _ => [Vec2::new(15.0, 11.0), Vec2::new(29.0, 21.0), Vec2::new(43.0, 31.0)].iter().any(|&c| p.distance(c) < 4.6),
    }
}

/// Incoming shells: a red band on the ground over the blast reach, and the shell dropping out of the sky.
/// A spectator with a strike ready sees the same band under the mouse.
fn strikes(world: &kickback_sim::World, me: PlayerId, cursor: Vec2, now: f32, glow: &mut Batch, solid: &mut Batch) {
    let ready = world.spectator(me).filter(|s| s.strike_in <= 0.0).map(|_| (cursor.x, 0.5));
    let incoming = world.strikes.iter().map(|s| (s.pos.x, 1.0 - s.left / artillery::FALL_SECONDS));
    for (x, closing) in ready.into_iter().chain(incoming) {
        let pulse = 0.5 + 0.5 * (now * (4.0 + 10.0 * closing)).sin();
        let (left, right) = (x - artillery::RADIUS, x + artillery::RADIUS);
        let mut at = left;
        while at < right {
            let w = 30.0f32.min(right - at);
            let (g0, g1) = (world.map.ground_height(at), world.map.ground_height(at + w));
            let near = 1.0 - ((at + w * 0.5 - x).abs() / artillery::RADIUS);
            let red = Vec4::new(3.0, 0.3, 0.12, 0.25 * near * (0.4 + 0.6 * pulse) * (0.5 + closing));
            glow.quad([Vec2::new(at, g0), Vec2::new(at + w, g1), Vec2::new(at + w, g1 + 120.0 * near), Vec2::new(at, g0 + 120.0 * near)], [[0.5, 0.5]; 4], [red, red, red.with_w(0.0), red.with_w(0.0)]);
            at += w;
        }
        let ground = world.map.ground_height(x);
        glow.streak(Vec2::new(x, ground), Vec2::new(x, ground + 2400.0), 3.0, Vec4::new(4.0, 0.4, 0.15, 0.5 * pulse), Vec4::new(4.0, 0.4, 0.15, 0.0));
    }
    for s in world.strikes.iter().filter(|s| s.left <= artillery::FLIGHT_SECONDS) {
        let (pos, vel) = artillery::shell_flight(world.map.width, s.pos, s.left);
        let dir = vel.normalize_or(Vec2::NEG_Y);
        // A smoke trail along the arc behind it, hot near the shell.
        let mut head = pos - dir * 14.0;
        for j in 1..=16 {
            let (tail, _) = artillery::shell_flight(world.map.width, s.pos, s.left + j as f32 * 0.05);
            let fade = 1.0 - j as f32 / 16.0;
            let hot = Vec4::new(3.0, 1.3, 0.45, 0.7 * fade);
            glow.streak(head, tail, 3.0 + 5.0 * (1.0 - fade), hot, Vec4::new(0.5, 0.45, 0.4, 0.35 * fade));
            head = tail;
        }
        solid.solid(pos, Vec2::new(34.0, 11.0), dir.to_angle(), Vec4::new(0.08, 0.08, 0.07, 1.0));
        solid.solid(pos + dir * 15.0, Vec2::new(8.0, 7.0), dir.to_angle(), Vec4::new(0.36, 0.3, 0.16, 1.0));
        glow.sprite(pos - dir * 18.0, 34.0, Vec4::new(3.0, 1.4, 0.5, 0.55));
    }
}

/// A green cross over each fallen teammate, so you can find them to revive. It fills while they are revived.
fn revive_markers(world: &kickback_sim::World, me: kickback_sim::PlayerId, now: f32, glow: &mut Batch) {
    let Some(team) = world.soldier(me).map(|s| s.team) else { return };
    for d in world.soldiers.iter().filter(|d| !d.alive && !d.new_joiner && d.team == team && d.id != me) {
        let top = d.pos + Vec2::Y * (40.0 + 3.0 * (now * 2.2 + d.id as f32).sin());
        let green = Vec4::new(0.5, 2.6, 0.9, 0.55 + 0.45 * d.revive);
        glow.streak(top + Vec2::new(-6.0, 0.0), top + Vec2::new(6.0, 0.0), 3.0, green, green);
        glow.streak(top + Vec2::new(0.0, -6.0), top + Vec2::new(0.0, 6.0), 3.0, green, green);
        if d.revive > 0.0 {
            glow.sprite(top, 30.0 + 40.0 * d.revive, Vec4::new(0.3, 1.6, 0.6, 0.35));
        }
    }
}

/// While Space is held: dots along the way the grenade will fly and a cross where it first hits.
fn throw_arc(world: &kickback_sim::World, me: PlayerId, now: f32, glow: &mut Batch, solid: &mut Batch) {
    use kickback_sim::grenades::{launch, next_nade, path};
    let Some(s) = world.soldier(me).filter(|s| s.alive && s.mount.is_none() && s.input.throw && next_nade(s).is_some()) else { return };
    let from = s.shoulder();
    let path = path(&world.map, from, launch(&world.map, from, s.input.aim));
    let ink = Vec4::new(0.03, 0.025, 0.02, 0.75);
    let light = Vec4::new(2.0, 1.7, 1.1, 0.9);
    // The dots run along the arc, so it reads as a way to go.
    let step = 3;
    for at in path.iter().skip(4 + (now * 20.0) as usize % step).step_by(step) {
        solid.solid(*at, Vec2::splat(7.5), 0.0, ink);
        glow.solid(*at, Vec2::splat(4.6), 0.0, light);
    }
    let land = path[path.len() - 1];
    for (a, b) in [(Vec2::new(-11.0, -7.0), Vec2::new(11.0, 7.0)), (Vec2::new(-11.0, 7.0), Vec2::new(11.0, -7.0))] {
        solid.bar(land + a, land + b, 7.0, ink);
        glow.bar(land + a, land + b, 3.8, light);
    }
}

/// Where the player sent the squad: a gold mark over the spot and a line of light on the ground, as wide as they spread.
/// Attack points down, hold is a shield.
fn order_mark(world: &kickback_sim::World, me: PlayerId, now: f32, glow: &mut Batch, solid: &mut Batch) {
    let Some(order) = kickback_sim::squads::squad_of(world, me).filter(|q| q.leader == me).and_then(|q| q.order).filter(|o| o.kind != OrderKind::Follow) else { return };
    let x = order.at.x;
    let floor = world.map.raycast(order.at + Vec2::Y * 10.0, order.at - Vec2::Y * 2000.0).map_or(order.at.y, |h| h.point.y);
    let beat = (now * 2.4).sin();
    let gold = Vec4::new(1.0, 0.72, 0.28, 0.95);
    let light = Vec4::new(2.2, 1.45, 0.45, 0.24 + 0.07 * beat);
    glow.streak(Vec2::new(x, floor + 66.0), Vec2::new(x, floor + 260.0), 3.0, light, light.with_w(0.0));
    let wide = if order.kind == OrderKind::Hold { 210.0 } else { 90.0 };
    let steps = (wide / 15.0) as i32;
    for i in -steps..steps {
        let (a, b) = (x + i as f32 * 15.0, x + (i + 1) as f32 * 15.0);
        let ground = |x: f32| if floor > world.map.ground_height(order.at.x) + 20.0 { floor } else { world.map.ground_height(x) };
        let near = |x: f32| 1.0 - ((x - order.at.x) / wide).abs().min(1.0);
        let (ga, gb) = (Vec2::new(a, ground(a)), Vec2::new(b, ground(b)));
        let (la, lb) = (light * Vec4::new(1.0, 1.0, 1.0, near(a)), light * Vec4::new(1.0, 1.0, 1.0, near(b)));
        glow.quad([ga, gb, gb + Vec2::Y * 7.0, ga + Vec2::Y * 7.0], [[0.5, 0.5]; 4], [la, lb, lb.with_w(0.0), la.with_w(0.0)]);
    }
    let at = Vec2::new(x, floor + 92.0 + 4.0 * beat);
    let ink = Vec4::new(0.03, 0.025, 0.02, 0.75);
    let strokes: &[(Vec2, Vec2)] = if order.kind == OrderKind::Attack {
        &[(Vec2::new(-15.0, 13.0), Vec2::new(0.0, -2.0)), (Vec2::new(15.0, 13.0), Vec2::new(0.0, -2.0)), (Vec2::new(-15.0, 25.0), Vec2::new(0.0, 10.0)), (Vec2::new(15.0, 25.0), Vec2::new(0.0, 10.0))]
    } else {
        &[
            (Vec2::new(-12.0, 23.0), Vec2::new(12.0, 23.0)),
            (Vec2::new(-12.0, 24.0), Vec2::new(-12.0, 9.0)),
            (Vec2::new(12.0, 24.0), Vec2::new(12.0, 9.0)),
            (Vec2::new(-12.0, 10.0), Vec2::new(0.0, -2.0)),
            (Vec2::new(12.0, 10.0), Vec2::new(0.0, -2.0)),
        ]
    };
    for (color, width) in [(ink, 6.5), (gold, 3.5)] {
        for (a, b) in strokes {
            solid.bar(at + *a, at + *b, width, color);
        }
    }
}

/// A thin hot line that tapers to nothing behind the bullet.
fn tracer(batch: &mut Batch, origin: Vec2, head: Vec2, vel: Vec2, kind: WeaponKind, fade: f32) {
    let (length, width, power): (f32, f32, f32) = match kind {
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => (420.0, 1.7, 9.0),
        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Minigun => (190.0, 1.15, 5.0),
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver | WeaponKind::Vector => (130.0, 1.0, 4.0),
        WeaponKind::Shotgun | WeaponKind::SawnOff => (70.0, 0.9, 3.0),
    };
    let dir = vel.normalize_or_zero();
    // Never draw the tail behind the muzzle.
    let length = length.min((head - origin).dot(dir).max(0.0));
    let color = Vec4::new(power, power * 0.6, power * 0.26, fade);
    batch.needle(head, dir, length, width, color);
    batch.needle(head, dir, length * 0.45, width * 4.5, color * Vec4::new(0.07, 0.05, 0.04, 1.0));
}

fn flash(batch: &mut Batch, pos: Vec2, dir: Vec2, scale: f32, kind: WeaponKind, fade: f32) {
    // (angle from the barrel, length, width) of each jet of burning gas. Muzzle brakes and flash hiders split it.
    let jets: &[(f32, f32, f32)] = match kind {
        WeaponKind::Rifle | WeaponKind::Aug | WeaponKind::Dmr => &[(0.0, 34.0, 7.0), (0.5, 20.0, 4.5), (-0.5, 20.0, 4.5), (1.25, 11.0, 3.5), (-1.25, 11.0, 3.5)],
        WeaponKind::Ak => &[(0.0, 44.0, 9.0), (0.95, 20.0, 5.0), (-0.3, 24.0, 5.0)],
        WeaponKind::Lmg | WeaponKind::Minigun => &[(0.0, 46.0, 9.0), (0.7, 22.0, 5.0), (-0.7, 22.0, 5.0)],
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Vector => &[(0.0, 21.0, 6.0), (0.6, 10.0, 3.5), (-0.6, 10.0, 3.5)],
        WeaponKind::Revolver => &[(0.0, 34.0, 9.0), (0.9, 14.0, 5.0), (-0.9, 14.0, 5.0)],
        WeaponKind::Shotgun | WeaponKind::SawnOff => &[(0.0, 58.0, 14.0), (0.22, 46.0, 9.0), (-0.22, 46.0, 9.0), (0.5, 26.0, 7.0), (-0.5, 26.0, 7.0)],
        WeaponKind::Sniper => &[(0.0, 52.0, 9.0), (1.35, 32.0, 8.0), (-1.35, 32.0, 8.0), (2.0, 20.0, 5.0), (-2.0, 20.0, 5.0)],
        WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => &[(0.0, 40.0, 14.0), (0.5, 24.0, 8.0), (-0.5, 24.0, 8.0)],
    };
    let a = fade.sqrt();
    for &(angle, length, width) in jets {
        let d = Vec2::from_angle(angle + rand(-0.1, 0.1)).rotate(dir);
        let length = length * scale * rand(0.6, 1.2);
        batch.spike(pos, d, length, width * scale, Vec4::new(5.0, 1.7, 0.35, a));
        batch.spike(pos, d, length * 0.6, width * 0.45 * scale, Vec4::new(6.0, 4.6, 2.6, a));
    }
    batch.sprite(pos + dir * 2.0, 9.0 * scale, Vec4::new(5.0, 3.6, 1.8, a));
}

#[derive(Default)]
pub(crate) struct Batch {
    positions: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Batch {
    pub(crate) fn quad(&mut self, corners: [Vec2; 4], uvs: [[f32; 2]; 4], colors: [Vec4; 4]) {
        let base = self.positions.len() as u32;
        for i in 0..4 {
            self.positions.push(corners[i].extend(0.0).to_array());
            self.uvs.push(uvs[i]);
            self.colors.push(colors[i].to_array());
        }
        self.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// A line with soft sides, `head_color` at `head` fading to `tail_color`.
    pub(crate) fn streak(&mut self, head: Vec2, tail: Vec2, width: f32, head_color: Vec4, tail_color: Vec4) {
        let side = (head - tail).normalize_or(Vec2::X).perp() * width;
        self.quad(
            [head + side, head - side, tail - side, tail + side],
            [[0.5, 0.0], [0.5, 1.0], [0.5, 1.0], [0.5, 0.0]],
            [head_color, head_color, tail_color, tail_color],
        );
    }

    /// A sliver: `width` wide just behind `tip`, thinning out to a point `length` behind it.
    fn needle(&mut self, tip: Vec2, dir: Vec2, length: f32, width: f32, color: Vec4) {
        let side = dir.perp() * width * 0.5;
        let (belly, tail) = (tip - dir * length.min(width * 5.0), tip - dir * length);
        let clear = color.with_w(0.0);
        self.quad([tip, belly + side, tail, belly - side], [[0.5, 0.5]; 4], [color, color, clear, color]);
    }

    /// A round soft blob of diameter `size`.
    pub(crate) fn sprite(&mut self, center: Vec2, size: f32, color: Vec4) {
        let h = size * 0.5;
        self.quad(
            [center + Vec2::new(-h, -h), center + Vec2::new(h, -h), center + Vec2::new(h, h), center + Vec2::new(-h, h)],
            [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            [color; 4],
        );
    }

    /// A round soft blob whose corners differ: bottom left, bottom right, top right, top left.
    fn shaded(&mut self, center: Vec2, size: f32, colors: [Vec4; 4]) {
        let h = size * 0.5;
        self.quad(
            [center + Vec2::new(-h, -h), center + Vec2::new(h, -h), center + Vec2::new(h, h), center + Vec2::new(-h, h)],
            [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            colors,
        );
    }

    /// A thin ring that fades out on both sides, `width` from its middle line.
    fn ring(&mut self, center: Vec2, radius: f32, width: f32, color: Vec4) {
        const PARTS: usize = 56;
        let clear = color.with_w(0.0);
        for i in 0..PARTS {
            let [a, b] = [i, i + 1].map(|k| Vec2::from_angle(k as f32 / PARTS as f32 * TAU));
            for side in [-width, width] {
                self.quad(
                    [center + a * radius, center + b * radius, center + b * (radius + side), center + a * (radius + side)],
                    [[0.5, 0.5]; 4],
                    [color, color, clear, clear],
                );
            }
        }
    }

    /// A hard-edged rotated rectangle.
    pub(crate) fn solid(&mut self, center: Vec2, size: Vec2, angle: f32, color: Vec4) {
        let x = Vec2::from_angle(angle) * size.x * 0.5;
        let y = Vec2::from_angle(angle).perp() * size.y * 0.5;
        self.quad([center - x - y, center + x - y, center + x + y, center - x + y], [[0.5, 0.5]; 4], [color; 4]);
    }

    /// An upright rectangle, bottom colour fading to top.
    pub(crate) fn rect(&mut self, min: Vec2, max: Vec2, bottom: Vec4, top: Vec4) {
        self.quad([min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)], [[0.5, 0.5]; 4], [bottom, bottom, top, top]);
    }

    /// A round bar from a to b: dark on its edges, with a highlight on the side that faces the sky.
    pub(crate) fn bar(&mut self, a: Vec2, b: Vec2, width: f32, color: Vec4) {
        let mut side = (b - a).normalize_or(Vec2::Y).perp() * width * 0.5;
        if side.y < 0.0 || (side.y == 0.0 && side.x < 0.0) {
            side = -side;
        }
        let (edge, lit) = (tone(color, 0.45), tone(color, 1.45));
        let mid = side * 0.35;
        self.quad([a - side, b - side, b + mid, a + mid], [[0.5, 0.5]; 4], [edge, edge, lit, lit]);
        self.quad([a + mid, b + mid, b + side, a + side], [[0.5, 0.5]; 4], [lit, lit, tone(color, 0.8), tone(color, 0.8)]);
    }

    /// A solid prop drawn like the rest of the world: a dark ink edge, lit from above, with a bright top lip.
    /// Thin details stay plain.
    pub(crate) fn prop(&mut self, center: Vec2, size: Vec2, angle: f32, color: Vec4) {
        if size.min_element() < 3.0 || color.max_element() > 0.6 {
            self.solid(center, size, angle, color);
            return;
        }
        let rot = Vec2::from_angle(angle);
        let ink = (color.truncate() * 0.3).extend(color.w);
        self.solid(center, size + 1.6, angle, ink);
        let x = rot * size.x * 0.5;
        let y = rot.perp() * size.y * 0.5;
        let (low, high) = ((color.truncate() * 0.7).extend(color.w), (color.truncate() * 1.15).extend(color.w));
        self.quad([center - x - y, center + x - y, center + x + y, center - x + y], [[0.5, 0.5]; 4], [low, low, high, high]);
        let lip = (color.truncate() * 1.6 + Vec3::splat(0.01)).extend(color.w);
        let top = center + y - rot.perp() * 0.5;
        self.solid(top, Vec2::new(size.x - 1.0, 1.0), angle, lip);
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

    pub(crate) fn write(mut self, mesh: &mut Mesh) {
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

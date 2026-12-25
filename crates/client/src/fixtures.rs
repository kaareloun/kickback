//! Things on the field that burn or shine: lamps in rooms and along the road, fire barrels, burning wrecks, the
//! searchlights on the bases and the parachute flares. Client only, placed from the map seed, so every player sees the
//! same ones. Bullets and blasts put lamps out for the rest of the round.

use std::{collections::HashMap, f32::consts::{FRAC_PI_2, PI, TAU}};

use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    camera::visibility::NoFrustumCulling,
    mesh::MeshVertexBufferLayoutRef,
    prelude::*,
    render::render_resource::{AsBindGroup, BlendState, RenderPipelineDescriptor, SpecializedMeshPipelineError},
    shader::ShaderRef,
    sprite_render::{AlphaMode2d, Material2d, Material2dKey, Material2dPipeline, Material2dPlugin},
};
use kickback_sim::{Event, map::{Map, Wreck, WreckKind}, place::Place, water::water_at};

use crate::{
    Scatter, ScatterKind, Sim, SimEvent,
    camera::MainCamera,
    fx::{Additive, Batch, GlowMaterial, empty_mesh, srgb, tone},
    lighting::{Heat, LightFlash, PropMaterial, WritesDepth},
    street::Snapped,
    weather::{Daylight, Weather, gust},
    z,
};

/// Lamp posts, barrels and the like stand behind the soldiers and in front of the walls.
const PROPS: f32 = z::SOLDIERS - 6.0;
/// Fire and beams stand behind the soldiers too, but are drawn after the light pass, so the night does not darken them.
const FIRE: f32 = z::SOLDIERS - 5.5;
const BEAMS: f32 = z::SOLDIERS - 5.2;
const ROOM_CORD: f32 = 46.0;
const STREET_CORD: f32 = 9.0;
const FLARE_RISE: f32 = 0.9;
const FLARE_BURN: f32 = 17.0;
const FLARE_SINK: f32 = 25.0;
const MAX_EMBERS: usize = 260;

pub struct FixturesPlugin;

impl Plugin for FixturesPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "flame.wesl");
        app.add_plugins(Material2dPlugin::<FlameMaterial>::default())
            .init_resource::<Fixtures>()
            .init_resource::<Blazes>()
            .init_resource::<RoomFires>()
            .init_resource::<TreeFires>()
            .add_systems(Startup, setup)
            .add_systems(Update, (place, stir, draw).chain());
    }
}

/// Fire and the smoke over it. Vertex colours carry the seed, the power and 1 for smoke.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct FlameMaterial {
    #[uniform(0)]
    ambient: Vec4,
}

impl Material2d for FlameMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(AssetPath::from_path_buf(embedded_path!("flame.wesl")).with_source("embedded"))
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }

    fn depth_bias(&self) -> f32 {
        z::LIGHTS + 0.1 - FIRE
    }

    // Premultiplied, so one mesh holds smoke that covers and fire that adds.
    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(target) = descriptor.fragment.as_mut().and_then(|f| f.targets[0].as_mut()) {
            target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        }
        Ok(())
    }
}

#[derive(Component)]
struct PropMesh;
#[derive(Component)]
struct FlameMesh;
#[derive(Component)]
struct BeamMesh;

/// A lamp on a cord. Blasts set it swinging and flickering, and its light swings with it.
struct Lamp {
    anchor: Vec2,
    /// The foot of its own steel post, for a street without telegraph poles.
    post: Option<Vec2>,
    /// The end of the arm at the post. None in a room.
    arm: Option<Vec2>,
    angle: f32,
    spin: f32,
    flicker: f32,
    broken: bool,
    /// A bad contact: it stutters now and then on its own.
    faulty: bool,
    seed: f32,
}

impl Lamp {
    fn cord(&self) -> f32 {
        if self.arm.is_some() { STREET_CORD } else { ROOM_CORD }
    }

    fn bulb(&self) -> Vec2 {
        self.anchor + Vec2::from_angle(self.angle).rotate(Vec2::new(0.0, -self.cord()))
    }
}

pub(crate) struct Fire {
    /// Middle of the fuel.
    pub at: Vec2,
    pub size: Vec2,
    pub seed: f32,
    /// Reach of its light.
    pub light: f32,
    /// How high its smoke climbs, 0 for none.
    pub smoke: f32,
    /// The ground under a barrel fire. None for a wreck.
    pub barrel: Option<Vec2>,
}

/// What burns in the rooms this frame. `interior` fills it.
#[derive(Resource, Default)]
pub(crate) struct RoomFires(pub Vec<Fire>);

/// The trees on fire this frame. `nature` fills it.
#[derive(Resource, Default)]
pub(crate) struct TreeFires(pub Vec<Fire>);

struct Searchlight {
    at: Vec2,
    /// 1 looks to the right, -1 to the left.
    side: f32,
    broken: bool,
}

impl Searchlight {
    /// Where the beam points at `t`, as a world angle: slow sweeps over the sky, now and then down on the field.
    fn aim(&self, t: f32) -> f32 {
        let t = t + self.side * 9.0;
        let up = 0.62 + 0.4 * (t * 0.19).sin() + 0.14 * (t * 0.43 + 1.0).sin();
        if self.side > 0.0 { up } else { PI - up }
    }
}

struct Flare {
    from: Vec2,
    /// The middle of the canopy.
    at: Vec2,
    age: f32,
    /// Lies on the ground and burns out.
    down: bool,
    trail: Vec<(Vec2, f32)>,
    shed: f32,
}

impl Flare {
    fn swing(&self) -> f32 {
        if self.down { 0.0 } else { 0.3 * (self.age * 1.6).sin() * (-self.age * 0.06).exp() + 0.05 * (self.age * 3.7).sin() }
    }

    fn star(&self) -> Vec2 {
        if self.age < FLARE_RISE || self.down { self.at } else { self.at + Vec2::from_angle(self.swing()).rotate(Vec2::new(0.0, -40.0)) }
    }
}

struct Ember {
    pos: Vec2,
    vel: Vec2,
    life: f32,
    max_life: f32,
    size: f32,
}

#[derive(Resource, Default)]
struct Fixtures {
    map: Option<(u64, u32)>,
    lamps: Vec<Lamp>,
    fires: Vec<Fire>,
    wrecks: Vec<Wreck>,
    searchlights: Vec<Searchlight>,
    flare: Option<Flare>,
    /// Seconds until the next flare goes up.
    dark: f32,
    embers: Vec<Ember>,
    /// Where each bullet was last frame.
    bullets: HashMap<u32, Vec2>,
}

/// Where fires burn, for the sound of them.
#[derive(Resource, Default)]
pub struct Blazes(pub Vec<Vec2>);

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut props: ResMut<Assets<PropMaterial>>,
    mut flames: ResMut<Assets<FlameMaterial>>,
    mut glows: ResMut<Assets<GlowMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let soft = images.add(crate::fx::soft_dot());
    let base = ColorMaterial { texture: Some(soft), alpha_mode: AlphaMode2d::Blend, ..default() };
    commands.spawn((
        PropMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(props.add(PropMaterial { base: base.clone(), extension: WritesDepth {} })),
        Transform::from_xyz(0.0, 0.0, PROPS),
        NoFrustumCulling,
    ));
    commands.spawn((FlameMesh, Mesh2d(meshes.add(empty_mesh())), MeshMaterial2d(flames.add(FlameMaterial { ambient: Vec4::ONE })), Transform::from_xyz(0.0, 0.0, FIRE), NoFrustumCulling));
    commands.spawn((
        BeamMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(glows.add(GlowMaterial { base, extension: Additive { after: z::LIGHTS + 0.2 - BEAMS } })),
        Transform::from_xyz(0.0, 0.0, BEAMS),
        NoFrustumCulling,
    ));
}

/// Hangs, stands and lights everything on a new map. After a hit on the map only the room lamps are hung again.
fn place(sim: Res<Sim>, mut f: ResMut<Fixtures>, mut blazes: ResMut<Blazes>, mut scatter: MessageWriter<Scatter>) {
    let map = &sim.0.map;
    let key = (map.seed, map.revision);
    if f.map == Some(key) {
        return;
    }
    let fresh = f.map.is_none_or(|(seed, _)| seed != map.seed);
    f.map = Some(key);
    if fresh {
        *f = Fixtures { map: Some(key), lamps: street_lamps(map), fires: fires(map), wrecks: map.wrecks.clone(), searchlights: searchlights(map), dark: 3.0, ..default() };
    }
    let mut lamps: Vec<Lamp> = Vec::new();
    std::mem::swap(&mut lamps, &mut f.lamps);
    let (street, mut old): (Vec<Lamp>, Vec<Lamp>) = lamps.into_iter().partition(|l| l.arm.is_some());
    f.lamps = room_lamps(map, &mut old);
    // The ceiling these hung from is gone.
    for l in old.iter().filter(|l| !l.broken) {
        scatter.write(Scatter { kind: ScatterKind::Glass, min: l.bulb() - 8.0, max: l.bulb() + 8.0, push: Vec2::NEG_Y * 80.0 });
    }
    f.lamps.extend(street);
    // The fire stays on a wreck that a blast shoved.
    let Fixtures { fires, wrecks, .. } = &mut *f;
    for (was, now) in wrecks.iter().zip(&map.wrecks).filter(|(was, now)| was.foot != now.foot) {
        let (lo, hi) = (was.foot, was.foot + was.kind.size() * Vec2::new(1.0, 1.5));
        for fire in fires.iter_mut().filter(|fire| fire.barrel.is_none() && fire.at.cmpge(lo).all() && fire.at.cmple(hi).all()) {
            fire.at += now.foot - was.foot;
        }
    }
    wrecks.clone_from(&map.wrecks);
    blazes.0 = f.fires.iter().map(|b| b.at).collect();
}

/// One lamp under each ceiling that still stands, two in wide rooms.
fn room_lamps(map: &Map, old: &mut Vec<Lamp>) -> Vec<Lamp> {
    let mut lamps = Vec::new();
    for &(lo, hi) in &map.backdrops {
        let spots = if hi.x - lo.x > 600.0 { vec![lo.x + (hi.x - lo.x) / 3.0, hi.x - (hi.x - lo.x) / 3.0] } else { vec![(lo.x + hi.x) / 2.0] };
        for x in spots {
            let mut y = lo.y + 10.0;
            while y + 120.0 < hi.y {
                let Some(hit) = map.raycast(Vec2::new(x, y), Vec2::new(x, hi.y + 40.0)) else { break };
                if hit.point.y - y > 110.0 && map.roofed(hit.point - Vec2::Y * 20.0) {
                    lamps.push(match old.iter().position(|l| l.anchor.distance(hit.point) < 1.0) {
                        Some(i) => old.swap_remove(i),
                        None => Lamp { anchor: hit.point, post: None, arm: None, angle: 0.0, spin: 0.0, flicker: 0.0, broken: false, faulty: false, seed: hit.point.x + hit.point.y },
                    });
                }
                y = hit.point.y + 1.0;
            }
        }
    }
    lamps
}

/// Nothing stands or lies within `clear` of x.
pub(crate) fn open(map: &Map, x: f32, clear: f32) -> bool {
    let boxes = map.backdrops.iter().chain(&map.bases).chain(&map.covers).chain(&map.wires).chain(&map.bridges).chain(&map.tunnels);
    let wrecks = map.wrecks.iter().map(|w| (w.foot, w.foot + w.kind.size()));
    let parked = map.parked.iter().map(|p| (p.foot - Vec2::X * 147.0, p.foot + Vec2::X * 147.0));
    boxes.copied().chain(wrecks).chain(parked).all(|(lo, hi)| x < lo.x - clear || x > hi.x + clear)
}

fn street_lamps(map: &Map) -> Vec<Lamp> {
    let mut rng = fastrand::Rng::with_seed(map.seed ^ 0x1A39);
    let place = Place::of(map.seed);
    let mut lamps = Vec::new();
    let mut hang = |rng: &mut fastrand::Rng, at: Vec2, post: Option<Vec2>, side: f32| {
        lamps.push(Lamp {
            anchor: at + Vec2::new(side * 30.0, 6.0),
            post,
            arm: Some(at),
            angle: 0.0,
            spin: 0.0,
            flicker: 0.0,
            broken: rng.f32() < 0.18,
            faulty: rng.f32() < 0.2,
            seed: rng.f32() * 100.0,
        });
    };
    let share = match place {
        Place::OldTown | Place::Village => 0.85,
        Place::Bridges => 0.6,
        Place::Hill => 0.4,
        Place::Dam => 0.5,
        Place::Trenches | Place::HighRise | Place::Yard => 0.0,
    };
    for pole in crate::street::poles(map).iter().filter(|p| p.splinters.is_none()) {
        if rng.f32() < share {
            let side = if rng.bool() { 1.0 } else { -1.0 };
            hang(&mut rng, pole.foot + (pole.top - pole.foot).normalize() * 196.0, None, side);
        }
    }
    if place == Place::HighRise {
        let mut x = 860.0;
        while x < map.width - 840.0 {
            if open(map, x, 34.0) {
                let foot = Vec2::new(x, map.ground_height(x) - 4.0);
                let side = if rng.bool() { 1.0 } else { -1.0 };
                hang(&mut rng, foot + Vec2::Y * 176.0, Some(foot), side);
                x += 430.0 + rng.f32() * 160.0;
            } else {
                x += 40.0;
            }
        }
    }
    lamps
}

fn fires(map: &Map) -> Vec<Fire> {
    let mut rng = fastrand::Rng::with_seed(map.seed ^ 0xF14E);
    let mut fires = Vec::new();
    for w in &map.wrecks {
        // Two of three wrecks still burn.
        if rng.f32() < 0.34 {
            continue;
        }
        let long = w.kind.size().x;
        let at = |x: f32, y: f32| w.foot + Vec2::new(if w.facing > 0.0 { x } else { long - x }, y);
        let seed = rng.f32() * 50.0;
        match w.kind {
            WreckKind::Tank => {
                fires.push(Fire { at: at(24.0, 30.0), size: Vec2::new(66.0, 104.0), seed, light: 560.0, smoke: 760.0, barrel: None });
                fires.push(Fire { at: at(70.0, 58.0), size: Vec2::new(34.0, 58.0), seed: seed + 3.0, light: 0.0, smoke: 0.0, barrel: None });
            }
            WreckKind::Car => {
                fires.push(Fire { at: at(46.0, 26.0), size: Vec2::new(58.0, 84.0), seed, light: 500.0, smoke: 620.0, barrel: None });
                fires.push(Fire { at: at(92.0, 18.0), size: Vec2::new(30.0, 48.0), seed: seed + 5.0, light: 0.0, smoke: 0.0, barrel: None });
            }
        }
    }
    // Barrels to get warm at: in front of both bases, by the FOBs and here and there between.
    let mut spots = vec![map.bases[0].1.x + 130.0, map.bases[1].0.x - 130.0];
    for f in &map.fobs {
        spots.push(f.x + if rng.bool() { 1.0 } else { -1.0 } * (190.0 + rng.f32() * 150.0));
    }
    for w in map.fobs.windows(2) {
        spots.push(w[0].x + (w[1].x - w[0].x) * (0.35 + 0.3 * rng.f32()));
    }
    for x in spots {
        let Some(x) = (0..14).map(|k| x + k as f32 * 22.0).find(|&x| open(map, x, 26.0) && (map.ground_height(x - 12.0) - map.ground_height(x + 12.0)).abs() < 7.0) else { continue };
        let ground = Vec2::new(x, map.ground_height(x) - 1.0);
        fires.push(Fire { at: ground + Vec2::Y * 27.0, size: Vec2::new(24.0, 42.0), seed: rng.f32() * 50.0, light: 360.0, smoke: 0.0, barrel: Some(ground) });
    }
    fires
}

fn searchlights(map: &Map) -> Vec<Searchlight> {
    map.bases
        .iter()
        .zip([1.0, -1.0])
        .filter_map(|(&(lo, hi), side)| {
            let x = if side > 0.0 { hi.x - 60.0 } else { lo.x + 60.0 };
            let roof = map.raycast(Vec2::new(x, hi.y + 600.0), Vec2::new(x, lo.y))?.point;
            Some(Searchlight { at: roof + Vec2::Y * 24.0, side, broken: false })
        })
        .collect()
}

fn rand(lo: f32, hi: f32) -> f32 {
    lo + fastrand::f32() * (hi - lo)
}

/// Unsteady light of a fire, about 0.6 to 1.1.
fn flicker(seed: f32, t: f32) -> f32 {
    0.85 + 0.12 * (t * 11.0 + seed * 3.0).sin() + 0.09 * (t * 23.0 + seed * 7.0).sin() + 0.05 * (t * 41.0 + seed).sin()
}

/// Does the segment a..b pass within `r` of `p`?
fn grazes(a: Vec2, b: Vec2, p: Vec2, r: f32) -> bool {
    let d = b - a;
    let k = ((p - a).dot(d) / d.length_squared().max(1.0)).clamp(0.0, 1.0);
    (a + d * k).distance(p) < r
}

#[allow(clippy::too_many_arguments)]
fn stir(
    sim: Res<Sim>,
    time: Res<Time>,
    weather: Res<Weather>,
    daylight: Res<Daylight>,
    camera: Single<&Transform, With<MainCamera>>,
    (snapped, trees): (Res<Snapped>, Res<TreeFires>),
    mut events: MessageReader<SimEvent>,
    mut scatter: MessageWriter<Scatter>,
    mut blazes: ResMut<Blazes>,
    mut f: ResMut<Fixtures>,
) {
    let (dt, t) = (time.delta_secs().min(0.05), time.elapsed_secs());
    let map = &sim.0.map;
    let f = &mut *f;
    let blasts: Vec<Vec2> = events.read().filter_map(|e| if let Event::Explosion { pos, .. } | Event::StrikeLanded { pos } = e.0 { Some(pos) } else { None }).collect();
    let now: HashMap<u32, Vec2> = sim.0.bullets.iter().map(|b| (b.id, b.pos)).collect();
    let paths: Vec<(Vec2, Vec2)> = now.iter().filter_map(|(id, &to)| f.bullets.get(id).map(|&from| (from, to))).collect();
    f.bullets = now;

    let mut sparks = Vec::new();
    if snapped.is_changed() {
        f.lamps.retain(|l| {
            let falls = l.post.is_none() && l.arm.is_some_and(|arm| snapped.0.iter().any(|p| (p.x - arm.x).abs() < 40.0));
            if falls && !l.broken {
                sparks.push(l.bulb());
                scatter.write(Scatter { kind: ScatterKind::Glass, min: l.bulb() - 6.0, max: l.bulb() + 6.0, push: Vec2::ZERO });
            }
            !falls
        });
    }
    for lamp in &mut f.lamps {
        for b in &blasts {
            let d = lamp.anchor - *b;
            let near = (1.0 - d.length() / 1100.0).max(0.0);
            lamp.spin += d.x.signum() * near * 7.0;
            lamp.flicker = lamp.flicker.max(near * 2.5);
        }
        let bulb = lamp.bulb();
        for &(a, b) in &paths {
            if grazes(a, b, bulb, 40.0) {
                lamp.spin += (b.x - a.x).signum() * 0.9;
            }
        }
        if !lamp.broken && (blasts.iter().any(|b| b.distance(bulb) < 170.0) || paths.iter().any(|&(a, b)| grazes(a, b, bulb, 8.0))) {
            lamp.broken = true;
            sparks.push(bulb);
            scatter.write(Scatter { kind: ScatterKind::Glass, min: bulb - 5.0, max: bulb + 5.0, push: Vec2::new(0.0, -20.0) });
        }
        let wind = if lamp.arm.is_some() { gust(weather.wind, lamp.anchor.x, t) * 1.5 } else { 0.0 };
        lamp.spin += (wind - (9.0 * ROOM_CORD / lamp.cord().max(20.0)) * lamp.angle.sin() - 0.5 * lamp.spin) * dt;
        lamp.angle = (lamp.angle + lamp.spin * dt).clamp(-1.4, 1.4);
        lamp.flicker = (lamp.flicker - dt).max(0.0);
        if lamp.faulty && fastrand::f32() < dt * 0.35 {
            lamp.flicker = lamp.flicker.max(rand(0.3, 1.1));
        }
    }
    for s in f.searchlights.iter_mut().filter(|s| !s.broken) {
        if blasts.iter().any(|b| b.distance(s.at) < 160.0) || paths.iter().any(|&(a, b)| grazes(a, b, s.at, 11.0)) {
            s.broken = true;
            sparks.push(s.at);
            scatter.write(Scatter { kind: ScatterKind::Glass, min: s.at - 9.0, max: s.at + 9.0, push: Vec2::ZERO });
        }
    }
    let before = f.fires.len();
    f.fires.retain(|fire| {
        let out = fire.barrel.is_some() && blasts.iter().any(|b| b.distance(fire.at) < 120.0);
        if out {
            sparks.extend([fire.at; 3]);
        }
        !out && water_at(map, &sim.0.water, fire.at.x).is_none_or(|level| level < fire.at.y)
    });
    if f.fires.len() != before {
        blazes.0 = f.fires.iter().map(|b| b.at).collect();
    }

    let spawn = |embers: &mut Vec<Ember>, pos: Vec2, vel: Vec2, life: f32, size: f32| {
        if embers.len() < MAX_EMBERS {
            embers.push(Ember { pos, vel, life, max_life: life, size });
        }
    };
    for at in sparks {
        for _ in 0..14 {
            spawn(&mut f.embers, at, Vec2::from_angle(rand(0.0, TAU)) * rand(30.0, 190.0), rand(0.4, 1.2), rand(1.2, 2.2));
        }
    }
    let center = camera.translation.truncate();
    for fire in f.fires.iter().chain(&trees.0).filter(|b| b.light > 0.0 && b.at.distance(center) < 1300.0) {
        if fastrand::f32() < dt * fire.size.x * 0.16 {
            let pos = fire.at + Vec2::new(rand(-0.4, 0.4) * fire.size.x, rand(0.2, 0.6) * fire.size.y);
            spawn(&mut f.embers, pos, Vec2::new(rand(-14.0, 14.0), rand(40.0, 110.0)), rand(1.2, 3.4), rand(1.1, 2.4));
        }
    }

    // One flare at a time drifts down over the fight.
    let wanted = daylight.night > 0.45 || (Place::of(map.seed) == Place::Trenches && daylight.day < 0.5);
    if f.flare.is_none() && wanted {
        f.dark -= dt;
        if f.dark <= 0.0 {
            let x = center.x + rand(-420.0, 420.0);
            let from = Vec2::new(x, map.ground_height(x));
            f.flare = Some(Flare { from, at: from, age: 0.0, down: false, trail: Vec::new(), shed: 0.0 });
        }
    }
    if let Some(flare) = &mut f.flare {
        flare.age += dt;
        if flare.age < FLARE_RISE {
            let k = flare.age / FLARE_RISE;
            flare.at = flare.from + Vec2::new(46.0 * k, 455.0 * (1.0 - (1.0 - k) * (1.0 - k)));
        } else if !flare.down {
            flare.at += Vec2::new(gust(weather.wind, flare.at.x, t) * 20.0, -FLARE_SINK) * dt;
            // It comes down on a roof or on the ground, and never sinks into a house it drifts over.
            let roof = map.raycast(Vec2::new(flare.at.x, 6000.0), Vec2::new(flare.at.x, -2000.0)).map_or(f32::MIN, |h| h.point.y);
            if flare.star().y < roof + 4.0 {
                flare.at = Vec2::new(flare.at.x, roof + 4.0);
                flare.down = true;
                flare.age = flare.age.max(FLARE_BURN - 2.5);
            }
        }
        let star = flare.star();
        flare.shed += dt;
        if flare.shed > 0.09 {
            flare.shed = 0.0;
            flare.trail.push((star + Vec2::Y * 3.0, 0.0));
        }
        let drift = gust(weather.wind, star.x, t) * 16.0;
        for p in &mut flare.trail {
            p.1 += dt;
            p.0 += Vec2::new(drift, 7.0) * dt;
        }
        flare.trail.retain(|p| p.1 < 4.0);
        if fastrand::f32() < dt * 16.0 {
            spawn(&mut f.embers, star, Vec2::new(rand(-22.0, 22.0), rand(-70.0, -10.0)), rand(0.4, 1.1), rand(1.0, 1.9));
        }
        if flare.age > FLARE_BURN + 4.0 {
            f.flare = None;
            f.dark = rand(4.0, 11.0);
        }
    }

    for e in &mut f.embers {
        e.life -= dt;
        let blow = Vec2::new(gust(weather.wind, e.pos.x, t) * 85.0, 34.0);
        let curl = Vec2::new((t * 3.1 + e.pos.y * 0.05 + e.size * 9.0).sin(), (t * 2.3 + e.pos.x * 0.06 + e.size * 5.0).cos()) * 46.0;
        e.vel += (blow + curl - e.vel) * (1.6 * dt).min(1.0);
        e.pos += e.vel * dt;
    }
    f.embers.retain(|e| e.life > 0.0);
}

/// Light you can see in the air: rays from a lamp that end where they hit something, faint at the sides and far out.
#[allow(clippy::too_many_arguments)]
fn fan(beams: &mut Batch, map: &Map, at: Vec2, angle: f32, half: f32, reach: f32, lens: f32, rays: usize, color: Vec4) {
    let edge: Vec<(Vec2, Vec2, f32, f32)> = (0..=rays)
        .map(|i| {
            let u = i as f32 / rays as f32 * 2.0 - 1.0;
            let dir = Vec2::from_angle(angle + u * half);
            let from = at + Vec2::from_angle(angle).perp() * u * lens;
            let far = map.raycast(from + dir * 2.0, from + dir * reach).map_or(1.0, |h| h.t) * reach;
            (from, dir, far, (1.0 - u * u).powf(1.4))
        })
        .collect();
    let shade = |d: f32, w: f32| color.with_w(color.w * w * (1.0 - d / reach).powi(2));
    for pair in edge.windows(2) {
        let ((a, da, ra, wa), (b, db, rb, wb)) = (pair[0], pair[1]);
        for (n, m) in [(0.0, 0.12), (0.12, 0.35), (0.35, 1.0)] {
            beams.quad(
                [a + da * ra * n, b + db * rb * n, b + db * rb * m, a + da * ra * m],
                [[0.5, 0.5]; 4],
                [shade(ra * n, wa), shade(rb * n, wb), shade(rb * m, wb), shade(ra * m, wa)],
            );
        }
    }
}

fn unit(seed: f32, k: usize) -> f32 {
    ((seed * 12.9898 + k as f32 * 78.233).sin() * 43758.547).fract().abs()
}

#[allow(clippy::too_many_arguments)]
fn draw(
    (f, rooms, trees): (Res<Fixtures>, Res<RoomFires>, Res<TreeFires>),
    sim: Res<Sim>,
    time: Res<Time>,
    weather: Res<Weather>,
    daylight: Res<Daylight>,
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    (prop_mesh, flame_mesh, beam_mesh): (Single<&Mesh2d, With<PropMesh>>, Single<(&Mesh2d, &MeshMaterial2d<FlameMaterial>), With<FlameMesh>>, Single<&Mesh2d, With<BeamMesh>>),
    mut meshes: ResMut<Assets<Mesh>>,
    mut flames: ResMut<Assets<FlameMaterial>>,
    mut lights: MessageWriter<LightFlash>,
    mut heat: ResMut<Heat>,
) {
    let t = time.elapsed_secs();
    let map = &sim.0.map;
    let Projection::Orthographic(o) = camera.1 else { return };
    let (center, half) = (camera.0.translation.truncate(), o.area.size() * 0.5);
    let near = |p: Vec2, reach: f32| (p.x - center.x).abs() < half.x + reach && (p.y - center.y).abs() < half.y + reach;
    let (mut props, mut fire, mut beams) = (Batch::default(), Batch::default(), Batch::default());
    let dark = 1.0 - daylight.day;

    for lamp in f.lamps.iter().filter(|l| near(l.bulb(), 480.0)) {
        draw_lamp(lamp, &mut props);
        if lamp.broken {
            continue;
        }
        let bulb = lamp.bulb();
        // A shaken bulb stutters for a moment.
        let on = if lamp.flicker > 0.0 && fastrand::f32() < 0.35 * lamp.flicker.min(1.0) { 0.15 } else { 1.0 };
        let down = lamp.angle - FRAC_PI_2;
        let street = lamp.arm.is_some();
        let on = on * if street { dark } else { 0.55 + 0.45 * dark };
        if on < 0.05 {
            continue;
        }
        let (tint, power, radius, spread) = if street { (Vec3::new(1.0, 0.6, 0.26), 6.0, 520.0, 0.95) } else { (Vec3::new(1.0, 0.68, 0.38), 2.2, 430.0, 1.32) };
        let c = tint * power * on;
        lights.write(LightFlash { pos: bulb, color: LinearRgba::rgb(c.x, c.y, c.z), radius, life: 0.0, cone: Vec2::new(down, spread) });
        beams.sprite(bulb, 11.0, Vec4::new(6.5, 4.4, 2.2, on));
        beams.sprite(bulb, 74.0, (tint * 1.1).extend(0.26 * on));
        // Wet and dusty air shows more of the beam.
        let air = 0.17 + 0.1 * (weather.rain + weather.snow + weather.dust).min(1.0);
        let (wide, reach) = if street { (0.66, 380.0) } else { (0.95, 230.0) };
        fan(&mut beams, map, bulb, down, wide, reach, 5.0, 8, tint.extend(air * on));
        if street {
            falling(lamp, bulb, wide, map, &weather, t, on, &mut beams);
        }
    }

    for s in f.searchlights.iter().filter(|s| near(s.at, 2100.0)) {
        let angle = s.aim(t);
        draw_searchlight(s, angle, &mut props);
        if s.broken || dark < 0.05 {
            continue;
        }
        let tint = Vec3::new(0.72, 0.86, 1.0);
        let at = s.at + Vec2::from_angle(angle) * 14.0;
        let c = tint * 3.4 * dark;
        lights.write(LightFlash { pos: at, color: LinearRgba::rgb(c.x, c.y, c.z), radius: 2100.0, life: 0.0, cone: Vec2::new(angle, 0.055) });
        fan(&mut beams, map, at, angle, 0.05, 1900.0, 11.0, 6, tint.extend(0.26 * dark));
        beams.sprite(at, 46.0, Vec4::new(3.0, 3.6, 4.4, 0.7 * dark));
        beams.sprite(at, 170.0, Vec4::new(0.5, 0.62, 0.8, 0.22 * dark));
    }

    // Rain keeps fires low.
    let strong = 1.0 - 0.3 * weather.rain;
    for b in f.fires.iter().chain(&rooms.0).chain(&trees.0).filter(|b| near(b.at, 800.0)) {
        let wind = gust(weather.wind, b.at.x, t);
        if let Some(ground) = b.barrel {
            draw_barrel(ground, b.seed, flicker(b.seed, t), &mut props);
        }
        if b.smoke > 0.0 {
            smoke_column(b, wind, &mut fire);
        }
        let mut tongue = |dx: f32, scale: f32, seed: f32| {
            let size = b.size * scale * strong;
            let foot = b.at + Vec2::new(dx * b.size.x, 0.0);
            let lean = Vec2::new(size.y * 0.3 * wind, size.y);
            let side = Vec2::X * size.x * 0.5;
            fire.quad([foot - side, foot + side, foot + side + lean, foot - side + lean], [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], [Vec4::new(seed, 1.0, 0.0, 1.0); 4]);
        };
        tongue(-0.24, 0.72, b.seed + 11.0);
        tongue(0.26, 0.64, b.seed + 23.0);
        tongue(0.0, 1.0, b.seed);
        if b.light > 0.0 {
            let k = flicker(b.seed, t) * strong * (0.5 + 0.5 * dark);
            let middle = b.at + Vec2::new(wind * 6.0, b.size.y * 0.42 + 8.0);
            lights.write(LightFlash { pos: middle, color: LinearRgba::rgb(1.0, 0.47, 0.15) * 3.1 * k, radius: b.light, life: 0.0, cone: Vec2::ZERO });
            beams.sprite(middle, b.light * 0.75, Vec4::new(0.75, 0.27, 0.06, 0.2 * k));
            heat.0.push((b.at + Vec2::Y * b.size.y * 1.1, b.size.x * 1.5, 1.0));
        }
    }

    if let Some(flare) = &f.flare {
        draw_flare(flare, &mut props, &mut beams, &mut lights);
    }
    for e in f.embers.iter().filter(|e| near(e.pos, 20.0)) {
        let k = e.life / e.max_life;
        let glow = 0.7 + 0.3 * (t * 17.0 + e.size * 40.0).sin();
        let c = Vec4::new(5.0, 1.0 + 1.2 * k, 0.25, k.min(1.0) * glow);
        beams.streak(e.pos, e.pos - e.vel * 0.02, e.size * 0.7, c, c.with_w(0.0));
        beams.sprite(e.pos, e.size * 1.7, c);
    }

    let mut put = |mesh: &Mesh2d, batch: Batch| {
        if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
            batch.write(&mut mesh);
        }
    };
    put(&prop_mesh, props);
    put(&beam_mesh, beams);
    put(flame_mesh.0, fire);
    if daylight.is_changed() && let Some(mut m) = flames.get_mut(&flame_mesh.1.0) {
        let night = daylight.night;
        m.ambient = Vec4::new(1.0 - night, 1.0 - night, 1.0 - 0.9 * night, 1.0) * (1.0 + daylight.day);
    }
}

/// Drops and flakes that cross the light of a street lamp shine for a moment.
#[allow(clippy::too_many_arguments)]
fn falling(lamp: &Lamp, bulb: Vec2, wide: f32, map: &Map, weather: &Weather, t: f32, on: f32, beams: &mut Batch) {
    let drop = bulb.y - map.ground_height(bulb.x);
    let blown = 0.12 + 0.5 * weather.wind;
    let count = |share: f32, most: f32| (share * most) as usize;
    for k in 0..count(weather.rain, 26.0) {
        let down = (unit(lamp.seed, k) + t * 5.2).fract() * drop;
        let x = (unit(lamp.seed, k + 40) * 2.0 - 1.0) * down * wide.tan();
        let head = bulb + Vec2::new(x, -down);
        let shine = (1.0 - down / drop) * 0.8 * on;
        beams.streak(head, head - Vec2::new(blown * 17.0, -17.0), 0.9, Vec4::new(1.5, 1.05, 0.6, shine), Vec4::new(1.5, 1.05, 0.6, 0.0));
    }
    for k in 0..count(weather.snow, 34.0) {
        let turn = unit(lamp.seed, k) + t * (0.2 + 0.16 * unit(lamp.seed, k + 90));
        let down = turn.fract() * drop;
        let sway = (t * 1.3 + k as f32).sin() * 9.0 + down * blown * 0.4;
        let x = (unit(lamp.seed + turn.floor(), k + 40) * 2.0 - 1.0) * down * wide.tan() * 0.85 + sway;
        let shine = ((1.0 - down / drop) * 1.5).min(1.0) * on * (down / 24.0).min(1.0);
        beams.sprite(bulb + Vec2::new(x, -down), 3.4, Vec4::new(1.7, 1.3, 0.85, shine));
    }
}

fn draw_lamp(lamp: &Lamp, props: &mut Batch) {
    let steel = srgb(0.15, 0.155, 0.16);
    if let Some(foot) = lamp.post {
        let top = lamp.arm.expect("a post has an arm");
        props.bar(foot, top, 6.0, steel);
        props.bar(foot, foot + Vec2::Y * 26.0, 9.0, steel);
    }
    if let Some(arm) = lamp.arm {
        // The bracket: a rod out from the pole with a stay under it.
        let hook = lamp.anchor;
        props.bar(arm, hook, 2.6, steel);
        props.bar(arm - Vec2::Y * 16.0, arm.lerp(hook, 0.7), 1.6, steel);
    }
    let bulb = lamp.bulb();
    let turn = Vec2::from_angle(lamp.angle);
    let at = |x: f32, y: f32| bulb + turn.rotate(Vec2::new(x, y));
    props.streak(lamp.anchor, at(0.0, 6.0), 0.8, Vec4::new(0.02, 0.02, 0.022, 1.0), Vec4::new(0.02, 0.02, 0.022, 1.0));
    // An enamel shade: dark outside, with a pale lip that the bulb lights.
    let wide = if lamp.arm.is_some() { 12.0 } else { 10.0 };
    let (dark, lit) = (srgb(0.1, 0.13, 0.12), srgb(0.22, 0.27, 0.25));
    props.quad([at(-wide, 0.0), at(wide, 0.0), at(3.0, 7.0), at(-3.0, 7.0)], [[0.5, 0.5]; 4], [dark, lit, lit, dark]);
    props.quad([at(-2.4, 6.5), at(2.4, 6.5), at(1.8, 10.0), at(-1.8, 10.0)], [[0.5, 0.5]; 4], [steel; 4]);
    let lip = if lamp.broken { srgb(0.2, 0.2, 0.19) } else { srgb(0.95, 0.8, 0.55) };
    props.quad([at(-wide, -1.3), at(wide, -1.3), at(wide, 0.3), at(-wide, 0.3)], [[0.5, 0.5]; 4], [lip; 4]);
}

fn draw_searchlight(s: &Searchlight, angle: f32, props: &mut Batch) {
    let (steel, dark) = (srgb(0.26, 0.29, 0.26), srgb(0.12, 0.13, 0.12));
    let foot = s.at - Vec2::Y * 24.0;
    for x in [-13.0, 13.0] {
        props.bar(foot + Vec2::new(x, 0.0), s.at - Vec2::Y * 8.0, 2.6, dark);
    }
    props.bar(foot, s.at, 3.4, steel);
    let dir = Vec2::from_angle(angle);
    let up = dir.perp();
    // The drum, widening to the lens.
    let body = |along: f32, half: f32| (s.at + dir * along + up * half, s.at + dir * along - up * half);
    let ((a, b), (c, d)) = (body(-13.0, 7.0), body(13.0, 12.5));
    props.quad([b, d, c, a], [[0.5, 0.5]; 4], [tone(steel, 0.5), tone(steel, 0.6), tone(steel, 1.3), tone(steel, 1.1)]);
    for k in [-6.0, 1.0, 8.0] {
        let (p, q) = body(k, 8.6 + k * 0.21);
        props.streak(p, q, 0.8, dark, dark);
    }
    let (p, q) = body(13.5, 13.0);
    let lens = if s.broken { dark } else { Vec4::new(0.9, 1.0, 1.0, 1.0) };
    props.streak(p, q, 2.4, lens, lens);
}

/// An oil drum with holes knocked in its side, and the fire showing through.
fn draw_barrel(ground: Vec2, seed: f32, glow: f32, props: &mut Batch) {
    let (low, high, rust) = (srgb(0.13, 0.1, 0.085), srgb(0.3, 0.2, 0.14), srgb(0.44, 0.24, 0.12));
    let (hw, h) = (10.0, 29.0);
    let shadow = Vec4::new(0.0, 0.0, 0.0, 0.5);
    props.rect(ground + Vec2::new(-hw - 5.0, -2.0), ground + Vec2::new(hw + 5.0, 3.0), shadow, shadow.with_w(0.0));
    // Round: dark at both sides.
    let at = |x: f32, y: f32| ground + Vec2::new(x, y);
    for (x0, x1, c0, c1) in [(-hw, -3.0, low, high), (-3.0, 4.0, high, rust), (4.0, hw, rust, low)] {
        props.quad([at(x0, 0.0), at(x1, 0.0), at(x1, h), at(x0, h)], [[0.5, 0.5]; 4], [c0, c1, c1, c0]);
    }
    for y in [9.5, 19.0, h - 1.4] {
        props.rect(at(-hw - 0.8, y), at(hw + 0.8, y + 1.5), tone(low, 0.8), tone(rust, 1.2));
    }
    let hot = Vec4::new(2.6, 0.85, 0.16, 1.0) * glow;
    for k in 0..5 {
        let p = at((unit(seed, k) - 0.5) * 14.0, 4.0 + unit(seed, k + 9) * 13.0 + if k > 2 { 9.0 } else { 0.0 });
        props.solid(p, Vec2::new(2.6, 2.0), 0.0, hot.with_w(1.0));
    }
}

/// The smoke over a wreck: a strip that bends over with the wind.
fn smoke_column(b: &Fire, wind: f32, fire: &mut Batch) {
    const PARTS: usize = 7;
    let spine = |k: usize| {
        let v = k as f32 / PARTS as f32;
        let at = b.at + Vec2::new(b.smoke * (0.1 * v + 0.42 * wind * v.powf(1.5)), 14.0 + b.smoke * v * (1.0 - 0.18 * wind.min(1.2) * v));
        (at, b.size.x * (0.42 + 1.35 * v), v)
    };
    let look = Vec4::new(b.seed, 1.0, 1.0, 1.0);
    for k in 0..PARTS {
        let ((p, w, v), (q, u, n)) = (spine(k), spine(k + 1));
        fire.quad([p - Vec2::X * w, p + Vec2::X * w, q + Vec2::X * u, q - Vec2::X * u], [[0.0, v], [1.0, v], [1.0, n], [0.0, n]], [look; 4]);
    }
}

fn draw_flare(flare: &Flare, props: &mut Batch, beams: &mut Batch, lights: &mut MessageWriter<LightFlash>) {
    let star = flare.star();
    for &(p, age) in &flare.trail {
        let k = 1.0 - age / 4.0;
        beams.sprite(p, 9.0 + age * 13.0, Vec4::new(0.62, 0.58, 0.5, 0.1 * k * k));
    }
    let burn = ((FLARE_BURN - flare.age) / 1.6).clamp(0.0, 1.0);
    if burn <= 0.0 {
        return;
    }
    let shiver = 0.86 + 0.14 * fastrand::f32();
    if flare.age < FLARE_RISE {
        beams.sprite(star, 16.0, Vec4::new(6.0, 4.4, 2.4, 1.0));
        lights.write(LightFlash { pos: star, color: LinearRgba::rgb(1.0, 0.8, 0.5) * 1.3, radius: 420.0, life: 0.0, cone: Vec2::ZERO });
        return;
    }
    let open = ((flare.age - FLARE_RISE) / 0.5).min(1.0);
    if !flare.down {
        // The canopy: gores that catch the light from below, over four thin cords.
        let turn = Vec2::from_angle(flare.swing());
        let at = |x: f32, y: f32| flare.at + turn.rotate(Vec2::new(x, y));
        let (w, h) = (25.0 * open, 15.0);
        let rim = |k: usize| {
            let a = PI * k as f32 / 8.0;
            Vec2::new(-a.cos() * w, a.sin() * h)
        };
        for k in 0..8 {
            let (p, q) = (rim(k), rim(k + 1));
            let c = if k % 2 == 0 { srgb(0.78, 0.76, 0.7) } else { srgb(0.6, 0.58, 0.54) };
            props.quad([at(p.x, 0.0), at(q.x, 0.0), at(q.x, q.y), at(p.x, p.y)], [[0.5, 0.5]; 4], [c, c, tone(c, 0.55), tone(c, 0.55)]);
        }
        let cord = Vec4::new(0.06, 0.06, 0.06, 1.0);
        for x in [-w, -w * 0.4, w * 0.4, w] {
            props.streak(at(x, 0.0), star, 0.55, cord, cord);
        }
    }
    let power = burn * shiver * open;
    lights.write(LightFlash { pos: star, color: LinearRgba::rgb(1.0, 0.86, 0.62) * 2.5 * power, radius: 1500.0, life: 0.0, cone: Vec2::ZERO });
    beams.sprite(star, 13.0, Vec4::new(12.0, 10.0, 7.0, power));
    beams.sprite(star, 60.0, Vec4::new(2.2, 1.7, 1.0, 0.45 * power));
    beams.sprite(star, 330.0, Vec4::new(0.7, 0.55, 0.34, 0.2 * power));
}

use std::f32::consts::TAU;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::Anchor;
use fastrand::f32 as rand;
use kickback_sim::map::{Platform, RayHit};
use kickback_sim::{Event, HitZone, Map};

use crate::{Sim, SimEvent, z};

const MAX_DROPS: usize = 1500;
const MAX_SPLATS: usize = 3000;
const MAX_DRIPS: usize = 128;
const GRAVITY: f32 = 1000.0;
const SPLAT_PX: u32 = 64;
const SPLAT_VARIANTS: u32 = 8;
const DOT: Rect = Rect { min: Vec2::new(0.0, 64.0), max: Vec2::new(16.0, 80.0) };
const MIST: Rect = Rect { min: Vec2::new(64.0, 64.0), max: Vec2::new(128.0, 128.0) };
const STREAK: Rect = Rect { min: Vec2::new(128.0, 64.0), max: Vec2::new(144.0, 128.0) };

pub struct BloodPlugin;

impl Plugin for BloodPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup)
            .add_systems(Update, (spawn_from_events, update_drops, update_drips, clear_loose_splats).chain());
    }
}

#[derive(Component)]
struct Droplet {
    vel: Vec2,
    age: f32,
    life: f32,
    size: f32,
    alpha: f32,
    mist: bool,
    alive: bool,
}

#[derive(Component)]
struct Splat;

/// A streak that runs down a wall or hangs under a ledge, then lets drops fall.
struct Drip {
    entity: Entity,
    top: Vec2,
    len: f32,
    max_len: f32,
    speed: f32,
    falls: u8,
    timer: f32,
}

/// Fixed pools of sprites, reused oldest first, so nothing is spawned or freed during play.
#[derive(Resource)]
struct Blood {
    drops: Vec<Entity>,
    next_drop: usize,
    splats: Vec<Entity>,
    splat_count: usize,
    drips: Vec<Drip>,
}

type DropItem = (&'static mut Droplet, &'static mut Transform, &'static mut Sprite, &'static mut Visibility);
type SplatItem = (&'static mut Transform, &'static mut Sprite, &'static mut Visibility, &'static mut Anchor);
type SplatFilter = (With<Splat>, Without<Droplet>);

fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let atlas = images.add(make_atlas());
    let sprite = Sprite { image: atlas, rect: Some(DOT), custom_size: Some(Vec2::ONE), ..default() };
    let drops = (0..MAX_DROPS)
        .map(|_| {
            let d = Droplet { vel: Vec2::ZERO, age: 0.0, life: 0.0, size: 0.0, alpha: 1.0, mist: false, alive: false };
            commands.spawn((d, sprite.clone(), Transform::default(), Visibility::Hidden)).id()
        })
        .collect();
    let splats = (0..MAX_SPLATS)
        .map(|_| commands.spawn((Splat, sprite.clone(), Anchor::CENTER, Transform::default(), Visibility::Hidden)).id())
        .collect();
    commands.insert_resource(Blood { drops, next_drop: 0, splats, splat_count: 0, drips: Vec::with_capacity(MAX_DRIPS) });
}

fn spawn_from_events(mut events: MessageReader<SimEvent>, mut blood: ResMut<Blood>, mut drops: Query<DropItem>) {
    let blood = &mut *blood;
    for SimEvent(event) in events.read() {
        match *event {
            Event::Hit { pos, dir, zone, damage, .. } => spray(blood, &mut drops, pos, dir, damage, zone == HitZone::Head),
            Event::Bleed { pos, .. } => {
                for _ in 0..1 + fastrand::usize(0..3) {
                    let at = pos + Vec2::new(rand() * 10.0 - 5.0, rand() * 8.0 - 6.0);
                    let vel = Vec2::new(rand() * 50.0 - 25.0, rand() * 30.0 - 20.0);
                    spawn_drop(blood, &mut drops, at, vel, 1.4 + rand() * 1.4, false);
                }
            }
            Event::Killed { pos, vel, zone, .. } => burst(blood, &mut drops, pos, vel, zone == Some(HitZone::Head)),
            _ => {}
        }
    }
}

fn spray(blood: &mut Blood, drops: &mut Query<DropItem>, pos: Vec2, dir: Vec2, damage: f32, head: bool) {
    let dir = dir.try_normalize().unwrap_or(Vec2::X);
    let angle = dir.to_angle();
    let mut count = (8.0 + damage * 0.55).clamp(15.0, 40.0);
    if head {
        count *= 1.6;
    }
    for _ in 0..count as usize {
        // Most droplets stay in a tight cone, a few fly wide.
        let spread = (rand() - 0.5) * 0.8 * (0.25 + rand() * rand() * 1.5);
        let size = 1.2 + 3.2 * rand() * rand();
        let speed = (180.0 + 520.0 * rand().sqrt()) * (1.25 - size * 0.08);
        let vel = Vec2::from_angle(angle + spread) * speed + Vec2::new(0.0, 30.0);
        spawn_drop(blood, drops, pos + dir * rand() * 6.0, vel, size, false);
    }
    for _ in 0..3 + fastrand::usize(0..5) {
        let vel = Vec2::from_angle(angle + std::f32::consts::PI + (rand() - 0.5) * 1.2) * (60.0 + rand() * 180.0);
        spawn_drop(blood, drops, pos - dir * 2.0, vel, 1.0 + rand() * 1.6, false);
    }
    for i in 0..if head { 5 } else { 3 } {
        let vel = Vec2::from_angle(angle + (rand() - 0.5) * 0.6) * (30.0 + rand() * 110.0);
        let at = pos + dir * (2.0 + i as f32 * 5.0) + Vec2::new(rand() - 0.5, rand() - 0.5) * 6.0;
        spawn_drop(blood, drops, at, vel, 10.0 + rand() * 8.0 + if head { 6.0 } else { 0.0 }, true);
    }
}

fn burst(blood: &mut Blood, drops: &mut Query<DropItem>, pos: Vec2, vel: Vec2, head: bool) {
    let center = pos + Vec2::new(0.0, if head { 39.0 } else { 28.0 });
    let push = vel.clamp_length_max(300.0) * 0.6;
    for _ in 0..45 + fastrand::usize(0..25) {
        let size = 1.2 + 3.6 * rand() * rand();
        let vel = Vec2::from_angle(rand() * TAU) * (60.0 + rand() * 380.0) + push + Vec2::new(0.0, 140.0);
        spawn_drop(blood, drops, center + Vec2::new(rand() - 0.5, rand() - 0.5) * 12.0, vel, size, false);
    }
    for _ in 0..6 {
        let at = center + Vec2::new(rand() - 0.5, rand() - 0.5) * 16.0;
        let vel = Vec2::from_angle(rand() * TAU) * (20.0 + rand() * 60.0) + push * 0.3;
        spawn_drop(blood, drops, at, vel, 16.0 + rand() * 10.0, true);
    }
}

fn spawn_drop(blood: &mut Blood, drops: &mut Query<DropItem>, pos: Vec2, vel: Vec2, size: f32, mist: bool) {
    let entity = blood.drops[blood.next_drop];
    blood.next_drop = (blood.next_drop + 1) % MAX_DROPS;
    let Ok((mut d, mut tf, mut sprite, mut vis)) = drops.get_mut(entity) else { return };
    let alpha = if mist { 0.28 + rand() * 0.14 } else { 1.0 };
    *d = Droplet { vel, age: 0.0, life: if mist { 0.35 + rand() * 0.35 } else { 4.0 }, size, alpha, mist, alive: true };
    tf.translation = pos.extend(z::PARTICLES + if mist { 0.0 } else { 0.1 });
    tf.rotation = Quat::from_rotation_z(rand() * TAU);
    sprite.rect = Some(if mist { MIST } else { DOT });
    sprite.custom_size = Some(Vec2::splat(size));
    let k = 0.8 + rand() * 0.3;
    sprite.color = if mist {
        Color::srgba(0.34, 0.03, 0.03, alpha)
    } else {
        Color::srgb(0.42 * k, 0.022 * k, 0.028 * k)
    };
    *vis = Visibility::Inherited;
}

fn update_drops(
    time: Res<Time>,
    sim: Res<Sim>,
    mut blood: ResMut<Blood>,
    mut drops: Query<DropItem>,
    mut splats: Query<SplatItem, SplatFilter>,
) {
    let dt = time.delta_secs();
    let map = &sim.0.map;
    let blood = &mut *blood;
    for (mut d, mut tf, mut sprite, mut vis) in &mut drops {
        if !d.alive {
            continue;
        }
        d.age += dt;
        if d.age >= d.life {
            d.alive = false;
            *vis = Visibility::Hidden;
            continue;
        }
        if d.mist {
            d.vel *= (-3.5 * dt).exp();
            d.vel.y -= 30.0 * dt;
            let t = d.age / d.life;
            sprite.custom_size = Some(Vec2::splat(d.size * (1.0 + 2.2 * t.sqrt())));
            sprite.color.set_alpha(d.alpha * (1.0 - t) * (1.0 - t));
            tf.translation += (d.vel * dt).extend(0.0);
            continue;
        }
        d.vel.y -= GRAVITY * dt;
        d.vel *= (-0.6 * dt).exp();
        let pos = tf.translation.truncate();
        let next = pos + d.vel * dt;
        if let Some(hit) = terrain_hit(map, pos, next) {
            d.alive = false;
            *vis = Visibility::Hidden;
            add_splat(blood, &mut splats, map, hit.point, hit.normal, d.vel, d.size);
            continue;
        }
        if next.y < map.ground_bottom || solid(map, next) {
            d.alive = false;
            *vis = Visibility::Hidden;
            continue;
        }
        tf.translation = next.extend(tf.translation.z);
        tf.rotation = Quat::from_rotation_z(d.vel.to_angle());
        // Stretched along the motion, like a camera streak.
        sprite.custom_size = Some(Vec2::new(d.size + d.vel.length() * 0.018, d.size * 0.85));
    }
}

fn add_splat(blood: &mut Blood, splats: &mut Query<SplatItem, SplatFilter>, map: &Map, point: Vec2, normal: Vec2, vel: Vec2, size: f32) {
    let mut tangent = normal.perp();
    if vel.dot(tangent) < 0.0 {
        tangent = -tangent;
    }
    let speed = vel.length();
    let along = vel.dot(tangent) / (speed + 1.0);
    let base = size * (1.7 + speed * 0.0025) * (0.6 + rand() * 0.8);
    let stretch = 1.0 + along * (0.3 + rand() * 0.8);
    let (rect, len, height) = if size < 1.8 {
        (DOT, base * 0.7 * stretch, base * 0.45)
    } else {
        let v = fastrand::u32(0..SPLAT_VARIANTS) as f32 * SPLAT_PX as f32;
        (Rect::new(v, 0.0, v + SPLAT_PX as f32, SPLAT_PX as f32), base * 1.5 * stretch, base * (0.8 + rand() * 0.4))
    };
    // Pushed into the solid side so the stain coats the surface instead of floating in front of it.
    let center = point + tangent * len * 0.1 - normal * height * 0.3;
    let k = 0.78 + rand() * 0.3;
    let color = Color::srgba(0.34 * k, 0.014 * k, 0.02 * k, 0.7 + rand() * 0.25);
    place_splat(blood, splats, center, tangent.to_angle(), Vec2::new(len, height), rect, color, Anchor::CENTER);

    if size < 1.6 || normal.y > 0.6 || rand() > 0.55 || blood.drips.len() >= MAX_DRIPS {
        return;
    }
    let underside = normal.y < -0.6;
    let top = point - normal * if underside { 0.8 } else { 1.5 };
    let depth = (1..=20).map(|i| i as f32 * 2.0).find(|l| !solid(map, top - Vec2::Y * *l)).unwrap_or(40.0);
    let (max_len, falls) = if underside {
        (3.0 + rand() * 6.0, 1 + fastrand::u8(0..3))
    } else {
        let len = (8.0 + rand() * 30.0).min(depth);
        (len, if len >= depth { fastrand::u8(0..2) } else { 0 })
    };
    let width = 4.0 + rand() * 2.5;
    let entity = place_splat(blood, splats, top, 0.0, Vec2::new(width, 0.5), STREAK, color.with_alpha(1.0), Anchor::TOP_CENTER);
    let speed = 12.0 + rand() * 16.0;
    blood.drips.push(Drip { entity, top, len: 0.5, max_len, speed, falls, timer: 0.3 + rand() * 1.5 });
}

#[allow(clippy::too_many_arguments)]
fn place_splat(
    blood: &mut Blood,
    splats: &mut Query<SplatItem, SplatFilter>,
    center: Vec2,
    angle: f32,
    size: Vec2,
    rect: Rect,
    color: Color,
    anchor: Anchor,
) -> Entity {
    let slot = blood.splat_count % MAX_SPLATS;
    blood.splat_count += 1;
    let entity = blood.splats[slot];
    blood.drips.retain(|d| d.entity != entity);
    if let Ok((mut tf, mut sprite, mut vis, mut a)) = splats.get_mut(entity) {
        // Newer splats sit a hair in front so overlaps do not flicker.
        tf.translation = center.extend(z::SPLATS + slot as f32 * 1e-4);
        tf.rotation = Quat::from_rotation_z(angle);
        sprite.rect = Some(rect);
        sprite.custom_size = Some(size);
        sprite.color = color;
        sprite.flip_y = fastrand::bool();
        *a = anchor;
        *vis = Visibility::Inherited;
    }
    entity
}

fn update_drips(
    time: Res<Time>,
    mut blood: ResMut<Blood>,
    mut drops: Query<DropItem>,
    mut splats: Query<&mut Sprite, (With<Splat>, Without<Droplet>)>,
) {
    let dt = time.delta_secs();
    let blood = &mut *blood;
    let mut i = 0;
    while i < blood.drips.len() {
        let d = &mut blood.drips[i];
        if d.len < d.max_len {
            d.len = (d.len + d.speed * dt).min(d.max_len);
            d.speed = (d.speed - 4.0 * dt).max(2.5);
            if let Ok(mut sprite) = splats.get_mut(d.entity)
                && let Some(size) = sprite.custom_size.as_mut()
            {
                size.y = d.len;
            }
        } else if d.falls > 0 {
            d.timer -= dt;
            if d.timer <= 0.0 {
                d.falls -= 1;
                d.timer = 0.8 + rand() * 2.0;
                let at = d.top - Vec2::Y * (d.len + 1.0);
                spawn_drop(blood, &mut drops, at, Vec2::new(0.0, -20.0), 1.6 + rand() * 0.8, false);
            }
        } else {
            blood.drips.swap_remove(i);
            continue;
        }
        i += 1;
    }
}

/// A blast or a falling building can take away what a stain was on. Such stains go.
fn clear_loose_splats(sim: Res<Sim>, mut blood: ResMut<Blood>, mut splats: Query<(Entity, &Transform, &mut Visibility), With<Splat>>, mut seen: Local<(u64, u32)>) {
    let map = &sim.0.map;
    if *seen == (map.seed, map.revision) {
        return;
    }
    *seen = (map.seed, map.revision);
    for (entity, tf, mut vis) in &mut splats {
        let c = tf.translation.truncate();
        let on_terrain = [Vec2::ZERO, Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y].iter().any(|&d| solid(map, c + d * 3.0));
        if *vis != Visibility::Hidden && !on_terrain {
            *vis = Visibility::Hidden;
            blood.drips.retain(|d| d.entity != entity);
        }
    }
}

/// Raycasts only when the move is near some terrain: a full raycast tests every map edge.
fn terrain_hit(map: &Map, from: Vec2, to: Vec2) -> Option<RayHit> {
    let (lo, hi) = (from.min(to), from.max(to));
    let near_ground = lo.y <= map.ground_height(from.x).max(map.ground_height(to.x)) + 1.0;
    let near_platform = map.platforms.iter().any(|p| {
        let (min, max) = platform_box(p);
        hi.x >= min.x && lo.x <= max.x && hi.y >= min.y && lo.y <= max.y
    });
    if near_ground || near_platform { map.raycast(from, to) } else { None }
}

fn platform_box(p: &Platform) -> (Vec2, Vec2) {
    p.points.iter().fold((Vec2::MAX, Vec2::MIN), |(min, max), &q| (min.min(q), max.max(q)))
}

fn solid(map: &Map, p: Vec2) -> bool {
    p.y < map.ground_height(p.x)
        || map.platforms.iter().any(|pl| {
            let n = pl.points.len();
            (0..n).all(|i| {
                let (a, b) = (pl.points[i], pl.points[(i + 1) % n]);
                (b - a).perp_dot(p - a) >= 0.0
            })
        })
}

fn make_atlas() -> Image {
    let (w, h) = (SPLAT_PX * SPLAT_VARIANTS, 128);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut rng = fastrand::Rng::with_seed(0xb100d);
    for v in 0..SPLAT_VARIANTS {
        let shape = SplatShape::new(&mut rng);
        paint(&mut px, w, v * SPLAT_PX, 0, SPLAT_PX, SPLAT_PX, |x, y| {
            let p = Vec2::new(x, y) / (SPLAT_PX as f32 * 0.5) - 1.0;
            shape.sample(p)
        });
    }
    paint(&mut px, w, 0, 64, 16, 16, |x, y| {
        let r = (Vec2::new(x, y) / 8.0 - 1.0).length();
        (0.85 + 0.15 * (1.0 - r), ((0.8 - r) / 0.18 + 0.5).clamp(0.0, 1.0))
    });
    paint(&mut px, w, 64, 64, 64, 64, |x, y| {
        let p = Vec2::new(x, y) / 32.0 - 1.0;
        let r = p.length();
        let wisp = 0.5 + 0.5 * fbm(p * 3.5, 9);
        (1.0, (-r * r * 5.0).exp() * wisp * ((1.0 - r) * 4.0).clamp(0.0, 1.0))
    });
    paint(&mut px, w, 128, 64, 16, 64, |x, y| {
        // A thin run that ends in a round drop at the bottom.
        let half = 1.6 + y / 64.0 * 0.6;
        let line = half - (x - 8.0).abs() + if y < 52.0 { 0.0 } else { -99.0 };
        let bulb = 4.2 - Vec2::new(x - 8.0, y - 57.0).length();
        (0.9, (line.max(bulb) + 0.5).clamp(0.0, 1.0))
    });
    Image::new(
        Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        TextureDimension::D2,
        px,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Writes one atlas cell. `f` gets pixel-center coordinates inside the cell and returns (brightness, alpha).
fn paint(px: &mut [u8], stride: u32, x0: u32, y0: u32, w: u32, h: u32, f: impl Fn(f32, f32) -> (f32, f32)) {
    for y in 0..h {
        for x in 0..w {
            let (value, alpha) = f(x as f32 + 0.5, y as f32 + 0.5);
            let i = (((y0 + y) * stride + x0 + x) * 4) as usize;
            let v = (value.clamp(0.0, 1.0) * 255.0) as u8;
            px[i..i + 4].copy_from_slice(&[v, v, v, (alpha.clamp(0.0, 1.0) * 255.0) as u8]);
        }
    }
}

/// An irregular blob with splash fingers and loose droplets, mostly thrown towards +x.
struct SplatShape {
    radius: f32,
    lobes: Vec<(f32, f32, f32)>,
    fingers: Vec<(Vec2, f32)>,
    dots: Vec<(Vec2, f32)>,
    seed: u32,
}

impl SplatShape {
    fn new(rng: &mut fastrand::Rng) -> SplatShape {
        let radius = 0.3 + rng.f32() * 0.1;
        let lobes = (2..8).map(|k| (k as f32, 0.02 + rng.f32() * 0.08 / (k as f32 * 0.4), rng.f32() * TAU)).collect();
        let fingers = (0..2 + rng.usize(0..4))
            .map(|i| {
                let a = if i == 0 { std::f32::consts::PI + (rng.f32() - 0.5) * 0.8 } else { (rng.f32() - 0.5) * 1.8 };
                (Vec2::from_angle(a) * (0.5 + rng.f32() * 0.3), 0.08 + rng.f32() * 0.06)
            })
            .collect();
        let dots = (0..6 + rng.usize(0..10))
            .map(|_| {
                let side = if rng.f32() < 0.75 { 0.0 } else { std::f32::consts::PI };
                let a = side + (rng.f32() - 0.5) * 1.6;
                let r = 0.012 + rng.f32() * rng.f32() * 0.06;
                (Vec2::from_angle(a) * (0.45 + rng.f32() * (0.86 - 0.45 - r)), r)
            })
            .collect();
        SplatShape { radius, lobes, fingers, dots, seed: rng.u32(..) }
    }

    fn sample(&self, p: Vec2) -> (f32, f32) {
        let a = p.y.atan2(p.x);
        let r = self.radius * (1.0 + self.lobes.iter().map(|(k, amp, ph)| amp * (k * a + ph).sin()).sum::<f32>());
        let body = r - p.length();
        let mut d = body;
        for &(tip, base) in &self.fingers {
            let t = (p.dot(tip) / tip.length_squared()).clamp(0.0, 1.0);
            let width = base * (1.0 - t) + 0.03 * t;
            d = d.max(width - (p - tip * t).length()).max(0.045 - (p - tip).length());
        }
        for &(c, rad) in &self.dots {
            d = d.max(rad - (p - c).length());
        }
        let aa = 1.3 / 32.0;
        let alpha = (d / aa + 0.5).clamp(0.0, 1.0);
        let mut value = 0.68 + 0.16 * fbm(p * 5.0, self.seed);
        // Dried rim, slightly darker; and a faint wet sheen near the middle.
        value *= 0.8 + 0.2 * (d / 0.06).clamp(0.0, 1.0);
        value += 0.2 * (-(p - Vec2::new(-0.08, -0.1)).length_squared() / 0.015).exp() * (body / 0.1).clamp(0.0, 1.0);
        (value, alpha)
    }
}

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6b343) ^ (y as u32).wrapping_mul(0xd8163841) ^ seed.wrapping_mul(0xcb1ab31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}

fn value_noise(p: Vec2, seed: u32) -> f32 {
    let (i, f) = (p.floor(), p - p.floor());
    let (x, y) = (i.x as i32, i.y as i32);
    let s = f * f * (3.0 - 2.0 * f);
    let top = hash(x, y, seed) * (1.0 - s.x) + hash(x + 1, y, seed) * s.x;
    let bottom = hash(x, y + 1, seed) * (1.0 - s.x) + hash(x + 1, y + 1, seed) * s.x;
    top * (1.0 - s.y) + bottom * s.y
}

/// Noise in 0..1 from three octaves.
fn fbm(p: Vec2, seed: u32) -> f32 {
    (value_noise(p, seed) * 4.0 + value_noise(p * 2.0, seed + 1) * 2.0 + value_noise(p * 4.0, seed + 2)) / 7.0
}

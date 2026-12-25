use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::sprite_render::AlphaMode2d;
use fastrand::f32 as rand;
use kickback_sim::{Cause, Event, HitZone, Map, PlayerId, Team, WeaponKind};

use crate::guns::GunArt;
use crate::soldier_view::{SoldierArt, SoldierPose, SoldierRig};
use crate::{Sim, SimEvent, z};

const MAX_RAGDOLLS: usize = 24;
const MAX_DRIPS: usize = 700;
const GRAVITY: f32 = 1300.0;
const STEP: f32 = 1.0 / 120.0;
const ITERATIONS: usize = 6;
const MAX_MOVE: f32 = 22.0;
const FRICTION: f32 = 0.2;
const BOUNCE: f32 = 0.15;
const STAY: f32 = 10.0;
const FADE: f32 = 1.2;
const FADE_LEVELS: usize = 8;
const STAIN_LIFE: f32 = 12.0;

const HEAD: usize = 0;
const NECK: usize = 1;
const HIPS: usize = 2;
const SHOULDERS: [usize; 2] = [3, 4];
const ELBOWS: [usize; 2] = [5, 6];
const HANDS: [usize; 2] = [7, 8];
const KNEES: [usize; 2] = [9, 10];
const FEET: [usize; 2] = [11, 12];
const BUTT: usize = 13;
const MUZZLE: usize = 14;
const BODY_POINTS: usize = 13;

pub struct RagdollPlugin;

impl Plugin for RagdollPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, make_art).add_systems(Update, (spawn_ragdolls, step_ragdolls, update_drips).chain());
    }
}

#[derive(Clone, Copy)]
struct Pt {
    p: Vec2,
    prev: Vec2,
    r: f32,
    /// Inverse mass.
    w: f32,
    angle: f32,
    spin: f32,
}

impl Pt {
    fn new(p: Vec2, r: f32, w: f32) -> Pt {
        Pt { p, prev: p, r, w, angle: 0.0, spin: 0.0 }
    }
    fn vel(&self) -> Vec2 {
        (self.p - self.prev) / STEP
    }
    fn set_vel(&mut self, v: Vec2) {
        self.prev = self.p - v * STEP;
    }
    fn push(&mut self, dv: Vec2) {
        self.prev -= dv * STEP;
    }
}

struct Link {
    a: usize,
    b: usize,
    len: f32,
    min_only: bool,
}

/// A joint that bends one way only: `side` +1 for elbows, -1 for knees, in facing space.
struct Bend {
    a: usize,
    m: usize,
    c: usize,
    side: f32,
}

/// One drawn mesh, placed at point `at` and turned so its local vector `u` points from `a` to `b`.
/// With `a == b` it turns with the point's own spin.
struct Part {
    entity: Entity,
    mesh: Handle<Mesh>,
    at: usize,
    a: usize,
    b: usize,
    u: Vec2,
    scale: f32,
    shade: bool,
}

struct Bleeder {
    at: usize,
    /// Blood spurts along `from -> at`. None: it only drips.
    from: Option<usize>,
    left: f32,
    rate: f32,
    speed: f32,
    pulse: bool,
    carry: f32,
}

struct Pool {
    entity: Entity,
    age: f32,
    at: Vec2,
    normal: Vec2,
}

#[derive(Component)]
struct Ragdoll {
    serial: u64,
    victim: PlayerId,
    /// Where the simulation has the body. It only moves when a teammate drags it.
    body: Option<Vec2>,
    facing: f32,
    pts: Vec<Pt>,
    links: Vec<Link>,
    bends: Vec<Bend>,
    parts: Vec<Part>,
    bleeders: Vec<Bleeder>,
    age: f32,
    still: f32,
    asleep: bool,
    pool_at: usize,
    pool_max: f32,
    pool: Option<Pool>,
    faded: usize,
}

#[derive(Component)]
struct Drip {
    vel: Vec2,
    size: f32,
    stain: Option<f32>,
}

#[derive(Resource)]
struct GoreArt {
    stump: Handle<Mesh>,
    wound: Handle<Mesh>,
    chunks: [Handle<Mesh>; 4],
    helmets: [Handle<Mesh>; 2],
    /// A head with its helmet shot off.
    bare_head: Handle<Mesh>,
    pool: Handle<Mesh>,
    pool_material: Handle<ColorMaterial>,
    fade_lit: Vec<Handle<ColorMaterial>>,
    fade_shade: Vec<Handle<ColorMaterial>>,
}

struct Hit {
    pos: Vec2,
    dir: Vec2,
    damage: f32,
}

#[allow(clippy::too_many_arguments)]
fn spawn_ragdolls(
    mut commands: Commands,
    mut events: MessageReader<SimEvent>,
    sim: Res<Sim>,
    art: Option<Res<SoldierArt>>,
    (mut guns, mut meshes): (ResMut<GunArt>, ResMut<Assets<Mesh>>),
    gore: Res<GoreArt>,
    rigs: Query<(&SoldierRig, &SoldierPose)>,
    ragdolls: Query<(Entity, &Ragdoll)>,
    drips: Query<(), With<Drip>>,
    mut serial: Local<u64>,
) {
    let events: Vec<&Event> = events.read().map(|e| &e.0).collect();
    let Some(art) = art else { return };
    let mut live: Vec<(Entity, u64)> = ragdolls.iter().map(|(e, r)| (e, r.serial)).collect();
    let mut budget = MAX_DRIPS.saturating_sub(drips.iter().len());
    for event in &events {
        let Event::Killed { victim, killer, weapon, zone, cause, pos, vel } = **event else { continue };
        let Some((_, pose)) = rigs.iter().find(|(r, _)| r.id == victim) else { continue };
        let Some(soldier) = sim.0.soldier(victim) else { continue };
        if pose.facing == 0.0 {
            continue;
        }
        let hits: Vec<Hit> = events
            .iter()
            .filter_map(|e| match **e {
                Event::Hit { victim: v, pos, dir, damage, .. } if v == victim => Some(Hit { pos, dir, damage }),
                _ => None,
            })
            .collect();
        let range = killer.and_then(|k| sim.0.soldier(k)).map_or(f32::MAX, |k| k.pos.distance(pos));
        if live.len() >= MAX_RAGDOLLS
            && let Some(i) = (0..live.len()).min_by_key(|&i| live[i].1)
        {
            commands.entity(live.swap_remove(i).0).despawn();
        }
        *serial += 1;
        let kill = Kill { victim, weapon, cause, zone, vel, range, hits, team: soldier.team, gun: soldier.weapon.kind, gun_mesh: guns.whole(&mut meshes, (soldier.weapon.kind, soldier.weapon.mods)) };
        let root = build(&mut commands, &art, &gore, pose, &kill, *serial, &mut budget);
        live.push((root, *serial));
    }
}

struct Kill {
    victim: PlayerId,
    weapon: Option<WeaponKind>,
    cause: Option<Cause>,
    zone: Option<HitZone>,
    vel: Vec2,
    range: f32,
    hits: Vec<Hit>,
    team: Team,
    gun: WeaponKind,
    gun_mesh: Handle<Mesh>,
}

fn build(commands: &mut Commands, art: &SoldierArt, gore: &GoreArt, pose: &SoldierPose, kill: &Kill, serial: u64, budget: &mut usize) -> Entity {
    let f = pose.facing;
    let team = &art.teams[kill.team.index()];
    let gun_len = match kill.gun {
        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Minigun => 26.0,
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver | WeaponKind::Vector => 18.0,
        WeaponKind::Shotgun | WeaponKind::SawnOff => 23.0,
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => 32.0,
    };
    let mut pts = vec![
        Pt::new(pose.head, 6.0, 1.0),
        Pt::new(pose.neck, 4.5, 0.8),
        Pt::new(pose.hips, 5.5, 0.5),
        Pt::new(pose.shoulders[0], 5.0, 0.8),
        Pt::new(pose.shoulders[1], 5.0, 0.8),
        Pt::new(pose.elbows[0], 2.4, 1.4),
        Pt::new(pose.elbows[1], 2.4, 1.4),
        Pt::new(pose.hands[0], 2.0, 1.8),
        Pt::new(pose.hands[1], 2.0, 1.8),
        Pt::new(pose.knees[0], 3.0, 1.1),
        Pt::new(pose.knees[1], 3.0, 1.1),
        Pt::new(pose.feet[0], 2.6, 1.3),
        Pt::new(pose.feet[1], 2.6, 1.3),
        Pt::new(pose.gun, 2.0, 1.0),
        Pt::new(pose.gun + Vec2::from_angle(pose.gun_angle) * gun_len, 2.0, 1.0),
    ];
    let mut links = Vec::new();
    let mut link = |a: usize, b: usize, min: Option<f32>| {
        let len = pts[a].p.distance(pts[b].p);
        links.push(Link { a, b, len: min.map_or(len, |m| len * m), min_only: min.is_some() });
    };
    link(HEAD, NECK, None);
    link(HEAD, HIPS, Some(0.85));
    for a in [NECK, HIPS, SHOULDERS[0], SHOULDERS[1]] {
        for b in [NECK, HIPS, SHOULDERS[0], SHOULDERS[1]] {
            if a < b {
                link(a, b, None);
            }
        }
    }
    for i in 0..2 {
        link(SHOULDERS[i], ELBOWS[i], None);
        link(ELBOWS[i], HANDS[i], None);
        link(HIPS, KNEES[i], None);
        link(KNEES[i], FEET[i], None);
        link(SHOULDERS[i], HANDS[i], Some(0.35));
        link(HIPS, FEET[i], Some(0.5));
        link(NECK, KNEES[i], Some(0.6));
    }
    link(BUTT, MUZZLE, None);
    let bends = (0..2)
        .flat_map(|i| [Bend { a: HIPS, m: KNEES[i], c: FEET[i], side: -1.0 }, Bend { a: SHOULDERS[i], m: ELBOWS[i], c: HANDS[i], side: 1.0 }])
        .collect();

    let down = vec2(0.0, -1.0);
    let part = |mesh: &Handle<Mesh>, at: usize, a: usize, b: usize, u: Vec2, shade: bool| Part {
        entity: Entity::PLACEHOLDER,
        mesh: mesh.clone(),
        at,
        a,
        b,
        u,
        scale: 1.0,
        shade,
    };
    let limbs = |i: usize, shade: bool| {
        [
            part(&team.thigh, HIPS, HIPS, KNEES[i], down, shade),
            part(&team.shin, KNEES[i], KNEES[i], FEET[i], down, shade),
            part(&art.boot, FEET[i], KNEES[i], FEET[i], down, shade),
        ]
    };
    let arm = |i: usize, shade: bool| {
        [
            part(&team.upper_arm, SHOULDERS[i], SHOULDERS[i], ELBOWS[i], down, shade),
            part(&team.forearm, ELBOWS[i], ELBOWS[i], HANDS[i], down, shade),
            part(&art.hand, HANDS[i], ELBOWS[i], HANDS[i], down, shade),
        ]
    };
    let mut parts: Vec<Part> = Vec::new();
    parts.extend(limbs(1, true));
    parts.extend(arm(1, true));
    parts.push(part(&team.torso, HIPS, HIPS, NECK, vec2(0.0, 10.5), false));
    parts.push(part(&team.head, NECK, NECK, HEAD, vec2(0.6, 6.0), false));
    parts.extend(limbs(0, false));
    parts.push(part(&kill.gun_mesh, BUTT, BUTT, MUZZLE, Vec2::X, false));
    parts.extend(arm(0, false));

    // Velocity: the soldier's own motion plus a push along the killing shot. A bullet does not throw a body:
    // it knocks the chest back, so the soldier topples the way the shot went while the knees give.
    let last = kill.hits.last();
    let base = kill.vel - last.map_or(Vec2::ZERO, |h| h.dir * (h.damage * 3.0).min(500.0));
    let dir = last.map_or(vec2(-f, 0.0), |h| h.dir);
    let pellets = kill.hits.len();
    let close = kill.range < 220.0 || pellets >= 5;
    let throw = match kill.weapon {
        Some(WeaponKind::Rocket | WeaponKind::GrenadeLauncher | WeaponKind::Mortar) => 420.0,
        Some(WeaponKind::Sniper) => 120.0,
        Some(WeaponKind::Shotgun | WeaponKind::SawnOff) => 14.0 * pellets.min(8) as f32 * if close { 1.3 } else { 0.6 },
        Some(WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Minigun) => 55.0,
        Some(WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver | WeaponKind::Vector) => 40.0,
        None => match kill.cause {
            Some(Cause::Artillery) => 640.0,
            Some(Cause::Grenade) => 480.0,
            Some(Cause::Butt) => 190.0,
            Some(Cause::Knife) => 40.0,
            _ => 0.0,
        },
    };
    let blast = throw > 250.0;
    let lift = if blast { 260.0 } else { 0.0 };
    let legs = kill.zone == Some(HitZone::Legs);
    for pt in pts.iter_mut() {
        let h = ((pt.p.y - pose.hips.y) / 14.0).clamp(-1.0, 1.2);
        let k = if legs { 0.9 - 0.5 * h } else { 0.6 + 0.5 * h };
        pt.set_vel(base * 0.85 + dir * throw * k + Vec2::Y * lift);
    }
    for h in &kill.hits {
        let near = (0..BODY_POINTS).min_by(|&a, &b| pts[a].p.distance(h.pos).total_cmp(&pts[b].p.distance(h.pos))).unwrap_or(HIPS);
        pts[near].push(h.dir * if blast { (h.damage * 5.0).min(450.0) } else { (h.damage * 2.5).min(140.0) });
    }
    if kill.weapon.is_some() && !blast {
        for i in 0..2 {
            pts[KNEES[i]].push(vec2(-dir.x * 40.0, -20.0));
        }
    }
    if kill.weapon.is_none() && !blast {
        // Bled out: the knees buckle and the body folds.
        for i in 0..2 {
            pts[KNEES[i]].push(vec2(f * 70.0, 0.0));
        }
        pts[HEAD].push(vec2(-f * 50.0, 0.0));
    }
    pts[MUZZLE].push(dir.perp() * (rand() - 0.5) * 500.0);

    let wound = last.map_or(HIPS, |h| (0..BODY_POINTS).min_by(|&a, &b| pts[a].p.distance(h.pos).total_cmp(&pts[b].p.distance(h.pos))).unwrap_or(HIPS));
    let mut rd = Ragdoll {
        serial,
        victim: kill.victim,
        body: None,
        facing: f,
        pts,
        links,
        bends,
        parts,
        bleeders: Vec::new(),
        age: 0.0,
        still: 0.0,
        asleep: false,
        pool_at: wound,
        pool_max: 30.0 + rand() * 12.0,
        pool: None,
        faded: 0,
    };
    let mut drips = Vec::new();
    let head_gib = kill.zone == Some(HitZone::Head)
        && (kill.weapon == Some(WeaponKind::Sniper) || (kill.weapon == Some(WeaponKind::Shotgun) && close));
    if head_gib {
        gib_head(&mut rd, gore, kill.team, dir, base, &mut drips);
    } else if kill.zone == Some(HitZone::Head) {
        rd.pts[HEAD].push(dir * 260.0);
        rd.pts[NECK].push(dir * 80.0);
        // Only blue wears a helmet. Red's shemagh stays on.
        if kill.team == Team::Blue {
            pop_helmet(&mut rd, gore, kill.team, dir, base, 0.6);
            if let Some(p) = rd.parts.iter_mut().find(|p| p.at == NECK && p.b == HEAD) {
                p.mesh = gore.bare_head.clone();
            }
        }
        rd.bleeders.push(Bleeder { at: HEAD, from: Some(NECK), left: 3.5, rate: 22.0, speed: 50.0, pulse: false, carry: 0.0 });
        rd.pool_at = HEAD;
        rd.pool_max = 40.0;
    } else {
        rd.bleeders.push(Bleeder { at: wound, from: None, left: 4.0, rate: 14.0, speed: 0.0, pulse: false, carry: 0.0 });
    }
    if kill.weapon == Some(WeaponKind::Shotgun) && close && !head_gib && rand() < 0.4 {
        let (joint, child, parent) = if legs { (KNEES[0], FEET[0], HIPS) } else { (ELBOWS[0], HANDS[0], SHOULDERS[0]) };
        sever(&mut rd, gore, joint, child, parent, dir);
    }
    // Right on top of a blast a leg goes.
    if blast && last.is_some_and(|h| h.damage > 90.0) && !head_gib && rand() < 0.6 {
        sever(&mut rd, gore, KNEES[0], FEET[0], HIPS, dir);
    }

    let slot = (serial % MAX_RAGDOLLS as u64) as f32;
    let root_z = z::SPLATS + 2.0 + slot * 0.35;
    let root = commands.spawn((Transform::from_xyz(0.0, 0.0, root_z), Visibility::default())).id();
    for (i, p) in rd.parts.iter_mut().enumerate() {
        let material = if p.shade { &art.shade } else { &art.lit };
        p.entity = commands
            .spawn((
                Mesh2d(p.mesh.clone()),
                MeshMaterial2d(material.clone()),
                Transform::from_xyz(0.0, 0.0, i as f32 * 0.008),
                ChildOf(root),
            ))
            .id();
    }
    for (at, vel, size) in drips {
        spawn_drip(commands, budget, at, vel, size);
    }
    draw(&rd, &mut |e, tf| {
        commands.entity(e).insert(tf);
    });
    commands.entity(root).insert(rd);
    root
}

fn gib_head(rd: &mut Ragdoll, gore: &GoreArt, team: Team, dir: Vec2, base: Vec2, drips: &mut Vec<(Vec2, Vec2, f32)>) {
    let head = rd.pts[HEAD].p;
    rd.links.retain(|l| l.a != HEAD && l.b != HEAD);
    rd.pts[HEAD].r = 0.5;
    if let Some(p) = rd.parts.iter_mut().find(|p| p.at == NECK && p.b == HEAD) {
        p.mesh = gore.stump.clone();
        p.a = HIPS;
        p.b = NECK;
        p.u = vec2(0.0, 1.0);
    }
    rd.pts[NECK].push(dir * 220.0);
    pop_helmet(rd, gore, team, dir, base, 1.0);

    let angle = dir.to_angle();
    for i in 0..14 + fastrand::usize(0..6) {
        let mut pt = Pt::new(head + vec2(rand() - 0.5, rand() - 0.5) * 6.0, 1.4, 1.0);
        let v = Vec2::from_angle(angle + (rand() - 0.5) * 1.5) * (140.0 + rand() * 620.0) + Vec2::Y * (60.0 + rand() * 200.0);
        pt.set_vel(base * 0.4 + v);
        pt.angle = rand() * TAU;
        pt.spin = (rand() - 0.5) * 40.0;
        let at = rd.pts.len();
        rd.pts.push(pt);
        rd.parts.push(Part {
            entity: Entity::PLACEHOLDER,
            mesh: gore.chunks[i % 4].clone(),
            at,
            a: at,
            b: at,
            u: Vec2::Y,
            scale: 1.3 + rand() * 1.6,
            shade: false,
        });
        if i % 2 == 0 {
            rd.bleeders.push(Bleeder { at, from: None, left: 0.7, rate: 16.0, speed: 0.0, pulse: false, carry: 0.0 });
        }
    }
    for _ in 0..90 {
        let size = 1.2 + 3.4 * rand() * rand();
        let v = Vec2::from_angle(angle + (rand() - 0.5) * 1.3) * (120.0 + 700.0 * rand().sqrt()) + Vec2::Y * 80.0;
        drips.push((head + vec2(rand() - 0.5, rand() - 0.5) * 8.0, base * 0.3 + v, size));
    }
    for _ in 0..25 {
        let v = Vec2::from_angle(rand() * TAU) * (40.0 + rand() * 220.0) + Vec2::Y * 120.0;
        drips.push((head, v, 1.2 + rand() * 2.0));
    }
    rd.bleeders.push(Bleeder { at: NECK, from: Some(HIPS), left: 3.0, rate: 70.0, speed: 230.0, pulse: true, carry: 0.0 });
    rd.pool_at = NECK;
    rd.pool_max = 58.0;
}

/// The helmet flies off: two points, so it tumbles and lands on its rim. `strength` scales the pop.
fn pop_helmet(rd: &mut Ragdoll, gore: &GoreArt, team: Team, dir: Vec2, base: Vec2, strength: f32) {
    let (head, neck) = (rd.pts[HEAD].p, rd.pts[NECK].p);
    let (a, b) = (rd.pts.len(), rd.pts.len() + 1);
    let spin = if rand() < 0.5 { -1.0 } else { 1.0 };
    let pop = base * 0.5 + (dir * (260.0 + rand() * 200.0) + Vec2::Y * (380.0 + rand() * 180.0)) * strength;
    let mut pa = Pt::new(neck, 3.0, 1.0);
    let mut pb = Pt::new(head, 4.5, 1.0);
    pa.set_vel(pop - dir.perp() * spin * 160.0);
    pb.set_vel(pop + dir.perp() * spin * 160.0);
    rd.pts.extend([pa, pb]);
    rd.links.push(Link { a, b, len: neck.distance(head), min_only: false });
    rd.parts.push(Part {
        entity: Entity::PLACEHOLDER,
        mesh: gore.helmets[team.index()].clone(),
        at: a,
        a,
        b,
        u: vec2(0.6, 6.0),
        scale: 1.0,
        shade: false,
    });
}

/// Tears the limb off at `joint`: the piece from `joint` to `child` gets its own copy of the joint.
fn sever(rd: &mut Ragdoll, gore: &GoreArt, joint: usize, child: usize, parent: usize, dir: Vec2) {
    let n = rd.pts.len();
    rd.pts.push(rd.pts[joint]);
    for l in &mut rd.links {
        if (l.a, l.b) == (joint, child) {
            l.a = n;
        } else if (l.a, l.b) == (child, joint) {
            l.b = n;
        }
    }
    rd.links.retain(|l| !(l.min_only && (l.a == child || l.b == child)));
    rd.bends.retain(|b| b.m != joint);
    for p in &mut rd.parts {
        if p.a == joint && p.b == child {
            p.a = n;
            if p.at == joint {
                p.at = n;
            }
        }
    }
    for i in [n, child] {
        rd.pts[i].push(dir * 320.0 + Vec2::Y * 180.0);
    }
    rd.pts[n].r = 2.6;
    for at in [joint, n] {
        rd.parts.push(Part { entity: Entity::PLACEHOLDER, mesh: gore.wound.clone(), at, a: at, b: at, u: Vec2::Y, scale: 1.0, shade: false });
    }
    rd.bleeders.push(Bleeder { at: joint, from: Some(parent), left: 3.0, rate: 45.0, speed: 170.0, pulse: true, carry: 0.0 });
    rd.bleeders.push(Bleeder { at: n, from: Some(child), left: 1.6, rate: 25.0, speed: 60.0, pulse: false, carry: 0.0 });
    rd.pool_at = joint;
    rd.pool_max = 50.0;
}

#[allow(clippy::too_many_arguments)]
fn step_ragdolls(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<Sim>,
    gore: Res<GoreArt>,
    mut ragdolls: Query<(Entity, &mut Ragdoll)>,
    mut tfs: Query<&mut Transform, Without<Ragdoll>>,
    mut mats: Query<&mut MeshMaterial2d<ColorMaterial>>,
    drips: Query<(), With<Drip>>,
    mut acc: Local<f32>,
) {
    let dt = time.delta_secs().min(0.05);
    *acc += dt;
    let steps = (*acc / STEP) as usize;
    *acc -= steps as f32 * STEP;
    let map = &sim.0.map;
    let mut budget = MAX_DRIPS.saturating_sub(drips.iter().len());
    for (root, mut rd) in &mut ragdolls {
        let rd = &mut *rd;
        rd.age += dt;
        // The body stays while the soldier is dead, so teammates can find it to revive.
        // It fades when they stand up again or the next round starts.
        match sim.0.soldier(rd.victim) {
            Some(s) if !s.alive => {
                rd.age = rd.age.min(STAY);
                let moved = rd.body.map_or(0.0, |b| s.pos.x - b.x);
                rd.body = Some(s.pos);
                if moved.abs() > 0.05 && moved.abs() < 40.0 {
                    rd.asleep = false;
                    rd.still = 0.0;
                    rd.haul(s.pos + Vec2::Y * 8.0);
                }
            }
            Some(_) => rd.age = rd.age.max(STAY),
            None => {}
        }
        if rd.age > STAY + FADE {
            commands.entity(root).despawn();
            continue;
        }
        let awake = !rd.asleep;
        if awake {
            for _ in 0..steps.min(5) {
                rd.step(map);
            }
        }
        bleed(rd, dt, &mut commands, &mut budget);
        update_pool(rd, dt, root, map, &gore, &mut commands, &mut tfs);
        if rd.age > STAY {
            let level = (((rd.age - STAY) / FADE * FADE_LEVELS as f32) as usize).min(FADE_LEVELS - 1);
            if rd.faded != level + 1 {
                rd.faded = level + 1;
                for p in &rd.parts {
                    if let Ok(mut m) = mats.get_mut(p.entity) {
                        m.0 = if p.shade { gore.fade_shade[level].clone() } else { gore.fade_lit[level].clone() };
                    }
                }
                if let Some(pool) = &rd.pool
                    && let Ok(mut m) = mats.get_mut(pool.entity)
                {
                    m.0 = gore.fade_lit[level].clone();
                }
            }
        }
        if awake {
            draw(rd, &mut |e, new| {
                if let Ok(mut tf) = tfs.get_mut(e) {
                    tf.translation.x = new.translation.x;
                    tf.translation.y = new.translation.y;
                    tf.rotation = new.rotation;
                    tf.scale = new.scale;
                }
            });
        }
    }
}

fn draw(rd: &Ragdoll, set: &mut impl FnMut(Entity, Transform)) {
    let f = rd.facing;
    for (i, p) in rd.parts.iter().enumerate() {
        let at = rd.pts[p.at].p;
        let angle = if p.a == p.b {
            rd.pts[p.a].angle
        } else {
            (rd.pts[p.b].p - rd.pts[p.a].p).to_angle() - vec2(p.u.x * f, p.u.y).to_angle()
        };
        let tf = Transform {
            translation: at.extend(i as f32 * 0.008),
            rotation: Quat::from_rotation_z(angle),
            scale: vec3(f * p.scale, p.scale, 1.0),
        };
        set(p.entity, tf);
    }
}

impl Ragdoll {
    /// Pulls the shoulders to the hands of who drags the body. The rest trails behind.
    fn haul(&mut self, to: Vec2) {
        for i in [3, 4] {
            let pt = &mut self.pts[i];
            let step = ((to - pt.p) * 0.35).clamp_length_max(9.0);
            pt.p += step;
            pt.prev = pt.p;
        }
    }

    fn step(&mut self, map: &Map) {
        let g = Vec2::new(0.0, -GRAVITY * STEP * STEP);
        for pt in &mut self.pts {
            let v = (pt.p - pt.prev).clamp_length_max(MAX_MOVE) * 0.999;
            pt.prev = pt.p;
            pt.p += v + g;
            pt.angle += pt.spin * STEP;
        }
        for _ in 0..ITERATIONS {
            for l in &self.links {
                let (pa, pb) = (self.pts[l.a], self.pts[l.b]);
                let d = pb.p - pa.p;
                let len = d.length();
                if len < 1e-4 || (l.min_only && len >= l.len) {
                    continue;
                }
                let corr = d * ((len - l.len) / (len * (pa.w + pb.w)));
                self.pts[l.a].p += corr * pa.w;
                self.pts[l.b].p -= corr * pb.w;
            }
            for b in &self.bends {
                let (a, m, c) = (self.pts[b.a].p, self.pts[b.m].p, self.pts[b.c].p);
                if (m - a).perp_dot(c - m) * self.facing * b.side >= 0.0 {
                    continue;
                }
                let line = (c - a).normalize_or_zero();
                let on_line = a + line * (m - a).dot(line);
                let fix = (on_line - m) * 1.2;
                // Moves the previous position too, so the fix adds no speed.
                self.pts[b.m].p += fix;
                self.pts[b.m].prev += fix;
            }
        }
        // A gun that lands on its butt would balance forever, so it tips over.
        let gun = self.pts[MUZZLE].p - self.pts[BUTT].p;
        if gun.y > 0.0 && gun.x.abs() < gun.y * 0.3 {
            self.pts[MUZZLE].p.x += if gun.x < 0.0 { -0.05 } else { 0.05 };
        }
        let mut moved = 0.0f32;
        for pt in &mut self.pts {
            collide(map, pt);
            moved = moved.max(pt.p.distance(pt.prev));
        }
        self.still = if moved < 0.05 { self.still + STEP } else { 0.0 };
        self.asleep = self.still > 0.4;
    }
}

fn collide(map: &Map, pt: &mut Pt) {
    let mv = pt.p - pt.prev;
    if mv.length_squared() > pt.r * pt.r * 0.5
        && let Some(hit) = map.raycast(pt.prev, pt.p)
    {
        pt.p = hit.point + hit.normal * 0.5;
    }
    let ground = map.ground_height(pt.p.x);
    if pt.p.y < ground {
        pt.p.y = ground + 0.5;
    }
    let deck = map.deck_under(pt.p.x, pt.prev.y).filter(|y| pt.p.y < y + pt.r).map(|y| (Vec2::Y * (y + pt.r - pt.p.y), Vec2::Y));
    let Some((push, n)) = map.push_out_circle(pt.p, pt.r).or(deck) else { return };
    let v = pt.p - pt.prev;
    pt.p += push;
    let vn = v.dot(n);
    let vt = v - n * vn;
    let v = vt * (1.0 - FRICTION) + n * if vn < 0.0 { -vn * BOUNCE } else { vn };
    pt.prev = pt.p - v;
    pt.spin *= 0.8;
}

fn bleed(rd: &mut Ragdoll, dt: f32, commands: &mut Commands, budget: &mut usize) {
    for b in &mut rd.bleeders {
        if b.left <= 0.0 {
            continue;
        }
        b.left -= dt;
        let pulse = if b.pulse { (rd.age * 10.0).sin().max(0.0).powi(2) * 2.2 } else { 1.0 };
        b.carry += b.rate * dt * pulse * (b.left / 1.2).min(1.0);
        let pt = rd.pts[b.at];
        let dir = b.from.map_or(Vec2::ZERO, |from| (pt.p - rd.pts[from].p).normalize_or_zero());
        while b.carry >= 1.0 {
            b.carry -= 1.0;
            let jitter = vec2(rand() - 0.5, rand() - 0.5);
            let vel = pt.vel() * 0.8 + dir.rotate(Vec2::from_angle((rand() - 0.5) * 0.5)) * b.speed * (0.5 + rand() * 0.7) * pulse.sqrt() + jitter * 40.0;
            spawn_drip(commands, budget, pt.p + jitter * 2.0, vel, 1.3 + rand() * 1.5);
        }
    }
}

fn update_pool(
    rd: &mut Ragdoll,
    dt: f32,
    root: Entity,
    map: &Map,
    gore: &GoreArt,
    commands: &mut Commands,
    tfs: &mut Query<&mut Transform, Without<Ragdoll>>,
) {
    if rd.pool.is_none() && rd.age > 0.5 {
        let pt = rd.pts[rd.pool_at];
        if pt.vel().length() < 40.0
            && let Some(hit) = map.floor_ray(pt.p + Vec2::Y * 2.0, pt.p - Vec2::Y * (pt.r + 14.0))
            && hit.normal.y > 0.5
        {
            let root_z = z::SPLATS + 2.0 + (rd.serial % MAX_RAGDOLLS as u64) as f32 * 0.35;
            let entity = commands
                .spawn((
                    Mesh2d(gore.pool.clone()),
                    MeshMaterial2d(gore.pool_material.clone()),
                    Transform::from_xyz(hit.point.x, hit.point.y, z::SPLATS + 0.5 - root_z).with_scale(Vec3::ZERO),
                    ChildOf(root),
                ))
                .id();
            rd.pool = Some(Pool { entity, age: 0.0, at: hit.point, normal: hit.normal });
        }
    }
    let Some(pool) = &mut rd.pool else { return };
    pool.age += dt;
    let w = rd.pool_max * 1.3 * (1.0 - (-pool.age / 2.8).exp());
    let h = 1.5 + w * 0.11;
    if let Ok(mut tf) = tfs.get_mut(pool.entity) {
        let at = pool.at - pool.normal * h * 0.15;
        tf.translation.x = at.x;
        tf.translation.y = at.y;
        tf.rotation = Quat::from_rotation_z(pool.normal.to_angle() - FRAC_PI_2);
        tf.scale = vec3(w * 0.5, h * 0.5, 1.0);
    }
}

fn spawn_drip(commands: &mut Commands, budget: &mut usize, pos: Vec2, vel: Vec2, size: f32) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    let k = 0.8 + rand() * 0.3;
    commands.spawn((
        Drip { vel, size, stain: None },
        Sprite::from_color(Color::srgb(0.42 * k, 0.022 * k, 0.028 * k), Vec2::splat(size)),
        Transform::from_translation(pos.extend(z::PARTICLES + 0.2)),
    ));
}

fn update_drips(mut commands: Commands, time: Res<Time>, sim: Res<Sim>, mut drips: Query<(Entity, &mut Drip, &mut Transform, &mut Sprite)>) {
    let dt = time.delta_secs().min(0.05);
    let map = &sim.0.map;
    for (entity, mut d, mut tf, mut sprite) in &mut drips {
        if let Some(age) = d.stain.as_mut() {
            *age += dt;
            if *age > STAIN_LIFE {
                commands.entity(entity).despawn();
            } else if *age > STAIN_LIFE - 2.0 {
                sprite.color.set_alpha((STAIN_LIFE - *age) / 2.0 * 0.85);
            }
            continue;
        }
        d.vel.y -= GRAVITY * dt;
        let pos = tf.translation.truncate();
        let next = pos + d.vel * dt;
        let ground = map.ground_height(next.x);
        let hit = map
            .floor_ray(pos, next)
            .map(|h| (h.point, h.normal))
            .or_else(|| (next.y < ground).then(|| (vec2(next.x, ground), Vec2::Y)));
        let speed = d.vel.length();
        if let Some((point, normal)) = hit {
            d.stain = Some(0.0);
            tf.translation = (point - normal * d.size * 0.15).extend(z::SPLATS + 0.6);
            tf.rotation = Quat::from_rotation_z(normal.to_angle() - FRAC_PI_2);
            sprite.custom_size = Some(vec2(d.size * (1.6 + speed * 0.003), d.size * 0.55));
            sprite.color = Color::srgba(0.30, 0.012, 0.018, 0.85);
            continue;
        }
        tf.translation = next.extend(tf.translation.z);
        tf.rotation = Quat::from_rotation_z(d.vel.to_angle());
        sprite.custom_size = Some(vec2(d.size + speed * 0.012, d.size * 0.85));
    }
}

// ---- Gore meshes, vertex coloured like the soldier rig.

#[derive(Default)]
struct Shape {
    pos: Vec<[f32; 3]>,
    col: Vec<[f32; 4]>,
    idx: Vec<u32>,
}

impl Shape {
    fn fill(&mut self, pts: &[Vec2], shade: impl Fn(Vec2) -> LinearRgba) {
        let c = pts.iter().copied().sum::<Vec2>() / pts.len() as f32;
        let base = self.pos.len() as u32;
        for p in std::iter::once(c).chain(pts.iter().copied()) {
            self.pos.push([p.x, p.y, 0.0]);
            self.col.push(shade(p).to_f32_array());
        }
        let n = pts.len() as u32;
        for i in 0..n {
            self.idx.extend([base, base + 1 + i, base + 1 + (i + 1) % n]);
        }
    }

    fn mesh(self) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.col)
            .with_inserted_indices(Indices::U32(self.idx))
    }
}

fn rgb(r: f32, g: f32, b: f32) -> LinearRgba {
    Color::srgb(r, g, b).into()
}

fn arc(c: Vec2, r: f32, a0: f32, a1: f32, n: usize) -> Vec<Vec2> {
    (0..=n).map(|i| c + Vec2::from_angle(a0 + (a1 - a0) * i as f32 / n as f32) * r).collect()
}

fn ragged(rng: &mut fastrand::Rng, c: Vec2, r: f32, n: usize, rough: f32) -> Vec<Vec2> {
    (0..n).map(|i| c + Vec2::from_angle(i as f32 / n as f32 * TAU) * r * (1.0 - rough * rng.f32())).collect()
}

/// Dark rim, lighter wet middle.
fn wet(inner: LinearRgba, outer: LinearRgba, c: Vec2, r: f32) -> impl Fn(Vec2) -> LinearRgba {
    move |p| inner.mix(&outer, ((p - c).length() / r).min(1.0))
}

fn make_art(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<ColorMaterial>>) {
    let mut rng = fastrand::Rng::with_seed(0x60e);
    let ink = rgb(0.08, 0.07, 0.06);
    let flesh = rgb(0.56, 0.1, 0.09);
    let blood = rgb(0.24, 0.01, 0.015);
    let bone = rgb(0.84, 0.79, 0.68);
    let skin = rgb(0.64, 0.47, 0.37);
    let mut add = |s: Shape| meshes.add(s.mesh());

    let mut stump = Shape::default();
    stump.fill(&[vec2(-2.3, -1.8), vec2(2.5, -1.8), vec2(2.5, 2.4), vec2(-2.3, 2.4)], |_| ink);
    stump.fill(&[vec2(-1.8, -1.5), vec2(2.0, -1.5), vec2(2.0, 2.4), vec2(-1.8, 2.4)], |p| skin.mix(&rgb(0.4, 0.28, 0.22), (-p.y / 2.0).clamp(0.0, 1.0)));
    let top = vec2(0.1, 2.8);
    stump.fill(&ragged(&mut rng, top, 3.0, 11, 0.45), wet(flesh, blood, top, 3.0));
    stump.fill(&arc(vec2(-0.3, 3.2), 0.8, 0.0, TAU, 8), |_| bone);
    stump.fill(&[vec2(1.0, 4.0), vec2(1.8, 4.2), vec2(1.6, 6.4), vec2(1.1, 6.6)], |_| blood);

    let mut wound = Shape::default();
    wound.fill(&ragged(&mut rng, Vec2::ZERO, 3.0, 10, 0.4), wet(flesh, blood, Vec2::ZERO, 3.0));
    wound.fill(&arc(Vec2::ZERO, 0.9, 0.0, TAU, 8), |_| bone);

    let chunks = std::array::from_fn(|i| {
        let mut s = Shape::default();
        match i {
            0 => s.fill(&ragged(&mut rng, Vec2::ZERO, 1.0, 7, 0.45), wet(flesh, blood, Vec2::ZERO, 1.0)),
            1 => {
                s.fill(&ragged(&mut rng, Vec2::ZERO, 1.1, 8, 0.4), wet(flesh, blood, Vec2::ZERO, 1.1));
                s.fill(&ragged(&mut rng, vec2(0.3, 0.2), 0.45, 5, 0.3), |_| bone);
            }
            2 => {
                s.fill(&ragged(&mut rng, Vec2::ZERO, 1.0, 8, 0.35), wet(flesh, blood, Vec2::ZERO, 1.0));
                s.fill(&arc(vec2(0.0, 0.1), 0.95, 0.2, PI - 0.2, 6), |_| skin);
            }
            _ => s.fill(&ragged(&mut rng, Vec2::ZERO, 1.0, 6, 0.5), |_| blood),
        }
        add(s)
    });

    let helmet_colors = [(rgb(0.34, 0.26, 0.18), Some(rgb(0.42, 0.08, 0.07))), (rgb(0.26, 0.30, 0.34), None)];
    let helmets = helmet_colors.map(|(color, band)| {
        let lit = move |p: Vec2| {
            let k = 0.72 + 0.45 * (p.y / 14.0).clamp(0.0, 1.0);
            LinearRgba::new(color.red * k, color.green * k, color.blue * k, 1.0)
        };
        let (c, r) = (vec2(0.3, 7.9), 6.0);
        let mut s = Shape::default();
        s.fill(&arc(c, r + 0.5, -0.2, PI + 0.2, 16), |_| ink);
        s.fill(&arc(c, r, -0.17, PI + 0.17, 16), lit);
        s.fill(&[vec2(4.9, 7.0), vec2(7.4, 6.6), vec2(7.3, 6.0), vec2(4.7, 6.3)], lit);
        s.fill(&[vec2(-5.4, 6.9), vec2(6.0, 6.9), vec2(5.6, 7.7), vec2(-5.0, 7.7)], |_| rgb(0.1, 0.09, 0.08));
        if let Some(band) = band {
            let x = |y: f32| (r * r - (y - c.y) * (y - c.y)).sqrt() - 0.1;
            let (y0, y1) = (9.0, 10.4);
            s.fill(&[vec2(c.x - x(y0), y0), vec2(c.x + x(y0), y0), vec2(c.x + x(y1), y1), vec2(c.x - x(y1), y1)], |_| band);
        }
        add(s)
    });

    let mut bare_head = Shape::default();
    bare_head.fill(&[vec2(-2.3, -1.9), vec2(2.5, -1.9), vec2(2.5, 3.2), vec2(-2.3, 3.2)], |_| ink);
    bare_head.fill(&[vec2(-1.8, -1.5), vec2(2.0, -1.5), vec2(2.0, 3.2), vec2(-1.8, 3.2)], |_| rgb(0.45, 0.33, 0.26));
    let mut face = arc(vec2(0.6, 5.6), 5.3, -0.17, 4.0, 14);
    face.extend([vec2(1.6, 0.0), vec2(4.3, 0.4), vec2(6.1, 2.4)]);
    bare_head.fill(&face, |_| ink);
    let mut face = arc(vec2(0.6, 5.6), 4.8, -0.17, 4.0, 14);
    face.extend([vec2(1.6, 0.5), vec2(4.0, 0.9), vec2(5.6, 2.6)]);
    bare_head.fill(&face, move |p| skin.mix(&rgb(0.5, 0.36, 0.28), (1.0 - p.y / 9.0).clamp(0.0, 1.0)));
    // Short dark hair over the crown and the back of the head.
    bare_head.fill(&arc(vec2(0.2, 6.4), 5.0, 0.35, PI + 0.55, 14), |_| rgb(0.11, 0.08, 0.06));
    bare_head.fill(&arc(vec2(4.4, 5.6), 0.55, 0.0, TAU, 8), |_| ink);

    let mut pool = Shape::default();
    let edge = LinearRgba::new(0.16, 0.004, 0.008, 0.9);
    let middle = LinearRgba::new(0.3, 0.012, 0.02, 0.97);
    pool.fill(&arc(Vec2::ZERO, 1.0, 0.0, TAU, 28)[..28], wet(middle, edge, Vec2::ZERO, 1.0));

    let fade = |materials: &mut Assets<ColorMaterial>, c: Color| {
        (0..FADE_LEVELS)
            .map(|k| {
                let alpha = 1.0 - (k + 1) as f32 / (FADE_LEVELS + 1) as f32;
                materials.add(ColorMaterial { color: c.with_alpha(alpha), alpha_mode: AlphaMode2d::Blend, ..default() })
            })
            .collect()
    };
    let gore = GoreArt {
        stump: add(stump),
        wound: add(wound),
        chunks,
        helmets,
        bare_head: add(bare_head),
        pool: add(pool),
        pool_material: materials.add(ColorMaterial { alpha_mode: AlphaMode2d::Blend, ..default() }),
        fade_lit: fade(&mut materials, Color::WHITE),
        fade_shade: fade(&mut materials, Color::srgb(0.6, 0.6, 0.65)),
    };
    commands.insert_resource(gore);
}

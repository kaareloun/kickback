use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::sprite_render::AlphaMode2d;
use kickback_sim::movement::{FLIP_SECONDS, ROLL_SECONDS};
use kickback_sim::{DT, Event, PlayerId, Soldier, Team, WeaponKind};

use crate::{LocalPlayer, PrevPositions, Sim, SimEvent, lerp_pos, z};

/// How long the throwing arm takes to swing through and return to the gun.
const THROW_SECONDS: f32 = 0.35;

pub struct SoldierViewPlugin;

impl Plugin for SoldierViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, make_art).add_systems(Update, (sync_rigs, animate).chain());
    }
}

/// Root entity of one drawn soldier. It also carries `SoldierPose`.
#[derive(Component)]
pub struct SoldierRig {
    pub id: PlayerId,
    team: Team,
    tagged: bool,
    weapon: WeaponKind,
    parts: [Entity; PARTS],
    tag: Option<Entity>,
    last_pos: Option<Vec2>,
    phase: f32,
    run: f32,
    crouch: f32,
    air: f32,
    jet: f32,
    reload: f32,
    kick: f32,
    squash: f32,
    tuck: f32,
    windup: f32,
    throw: f32,
}

/// World-space joints of a soldier, updated every frame while alive and frozen at the last
/// alive frame after death, so a ragdoll can start from the exact pose.
/// Index 0 is the near limb (drawn in front), 1 the far one.
#[derive(Component, Clone, Copy, Default, Debug)]
pub struct SoldierPose {
    /// +1 faces right, -1 left.
    pub facing: f32,
    pub head: Vec2,
    pub neck: Vec2,
    pub hips: Vec2,
    pub shoulders: [Vec2; 2],
    pub elbows: [Vec2; 2],
    pub hands: [Vec2; 2],
    pub knees: [Vec2; 2],
    /// Ankles.
    pub feet: [Vec2; 2],
    /// Gun origin (butt at the shoulder) and its world angle.
    pub gun: Vec2,
    pub gun_angle: f32,
}

/// Shared meshes and materials of the rig. Limb meshes hang along -Y from their upper joint,
/// the torso stands on its hip point, the head on its neck point, boots on the ankle,
/// guns point along +X from the shoulder. All face +X.
#[derive(Resource)]
pub struct SoldierArt {
    pub teams: [TeamArt; 2],
    pub boot: Handle<Mesh>,
    pub hand: Handle<Mesh>,
    pub flame: Handle<Mesh>,
    pub shadow: Handle<Mesh>,
    /// Indexed by `WeaponKind as usize`.
    /// Indexed by `WeaponKind as usize`.
    pub guns: [Handle<Mesh>; 13],
    pub lit: Handle<ColorMaterial>,
    /// Darker tint for the far limbs.
    pub shade: Handle<ColorMaterial>,
    pub flame_material: Handle<ColorMaterial>,
    pub shadow_material: Handle<ColorMaterial>,
}

pub struct TeamArt {
    pub thigh: Handle<Mesh>,
    pub shin: Handle<Mesh>,
    pub upper_arm: Handle<Mesh>,
    pub forearm: Handle<Mesh>,
    pub torso: Handle<Mesh>,
    pub head: Handle<Mesh>,
}

// Draw order, back to front.
const BACK_THIGH: usize = 0;
const BACK_SHIN: usize = 1;
const BACK_BOOT: usize = 2;
const BACK_UPPER: usize = 3;
const BACK_FORE: usize = 4;
const FLAME: usize = 5;
const TORSO: usize = 6;
const HEAD: usize = 7;
const FRONT_THIGH: usize = 8;
const FRONT_SHIN: usize = 9;
const FRONT_BOOT: usize = 10;
const GUN: usize = 11;
const BACK_HAND: usize = 12;
const FRONT_UPPER: usize = 13;
const FRONT_FORE: usize = 14;
const FRONT_HAND: usize = 15;
const SHADOW: usize = 16;
const PARTS: usize = 17;

const THIGH: f32 = 11.2;
const SHIN: f32 = 11.2;
const UPPER_ARM: f32 = 10.5;
const FOREARM: f32 = 10.5;

fn sync_rigs(
    mut commands: Commands,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    art: Res<SoldierArt>,
    rigs: Query<(Entity, &SoldierRig)>,
) {
    let soldiers = &sim.0.soldiers;
    let my_team = soldiers.iter().find(|s| s.id == me.0).map(|s| s.team);
    let wants_tag = |s: &Soldier| Some(s.team) == my_team && s.id != me.0;
    let mut have = Vec::new();
    for (entity, rig) in &rigs {
        match soldiers.iter().find(|s| s.id == rig.id) {
            Some(s) if s.team == rig.team && wants_tag(s) == rig.tagged => have.push(rig.id),
            _ => commands.entity(entity).despawn(),
        }
    }
    for s in soldiers.iter().filter(|s| !have.contains(&s.id)) {
        spawn_rig(&mut commands, &art, s, wants_tag(s));
    }
}

fn spawn_rig(commands: &mut Commands, art: &SoldierArt, s: &Soldier, tagged: bool) {
    let team = &art.teams[s.team.index()];
    let root = commands.spawn((Transform::default(), Visibility::Hidden, SoldierPose::default())).id();
    let parts = std::array::from_fn(|i| {
        let mesh = match i {
            BACK_THIGH | FRONT_THIGH => &team.thigh,
            BACK_SHIN | FRONT_SHIN => &team.shin,
            BACK_BOOT | FRONT_BOOT => &art.boot,
            BACK_UPPER | FRONT_UPPER => &team.upper_arm,
            BACK_FORE | FRONT_FORE => &team.forearm,
            BACK_HAND | FRONT_HAND => &art.hand,
            SHADOW => &art.shadow,
            TORSO => &team.torso,
            HEAD => &team.head,
            GUN => &art.guns[s.held().kind as usize],
            _ => &art.flame,
        };
        let material = match i {
            BACK_THIGH | BACK_SHIN | BACK_BOOT | BACK_UPPER | BACK_FORE | BACK_HAND => &art.shade,
            FLAME => &art.flame_material,
            SHADOW => &art.shadow_material,
            _ => &art.lit,
        };
        commands
            .spawn((
                Mesh2d(mesh.clone()),
                MeshMaterial2d(material.clone()),
                Transform::from_xyz(0.0, 0.0, if i == SHADOW { -0.02 } else { i as f32 * 0.01 }),
                ChildOf(root),
            ))
            .id()
    });
    let tag = tagged.then(|| {
        commands
            .spawn((
                Text2d::new(s.name.clone()),
                TextFont::from_font_size(9.0),
                TextColor(Color::srgba(0.86, 0.84, 0.76, 0.7)),
                Transform::from_xyz(0.0, 58.0, 1.0),
                ChildOf(root),
            ))
            .id()
    });
    commands.entity(root).insert(SoldierRig {
        id: s.id,
        team: s.team,
        tagged,
        weapon: s.held().kind,
        parts,
        tag,
        last_pos: None,
        phase: 0.0,
        run: 0.0,
        crouch: 0.0,
        air: 0.0,
        jet: 0.0,
        reload: 0.0,
        kick: 0.0,
        squash: 0.0,
        tuck: 0.0,
        windup: 0.0,
        throw: 0.0,
    });
}

/// Where the hands go on each gun, in gun space: trigger grip, front grip, magazine.
/// Then recoil distance and recoil time.
fn gun_spec(kind: WeaponKind) -> (Vec2, Vec2, Vec2, f32, f32) {
    match kind {
        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr => (vec2(8.2, -4.2), vec2(18.5, -1.8), vec2(12.4, -5.5), 2.2, 0.08),
        WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver => (vec2(7.0, -4.2), vec2(11.2, -5.6), vec2(11.2, -7.5), 1.6, 0.06),
        WeaponKind::Shotgun | WeaponKind::SawnOff => (vec2(5.2, -1.8), vec2(16.5, -1.8), vec2(11.5, -2.2), 4.5, 0.22),
        WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket | WeaponKind::Mortar => (vec2(9.2, -4.2), vec2(19.5, -1.6), vec2(13.5, -3.8), 5.0, 0.3),
    }
}

#[allow(clippy::too_many_arguments)]
fn animate(
    time: Res<Time>,
    fixed: Res<Time<Fixed>>,
    sim: Res<Sim>,
    prev: Res<PrevPositions>,
    me: Res<LocalPlayer>,
    art: Res<SoldierArt>,
    mut events: MessageReader<SimEvent>,
    mut rigs: Query<(&mut SoldierRig, &mut SoldierPose, &mut Transform, &mut Visibility)>,
    mut parts: Query<&mut Transform, Without<SoldierRig>>,
    mut meshes: Query<&mut Mesh2d>,
) {
    let dt = time.delta_secs().min(0.05);
    let t = time.elapsed_secs();
    let alpha = fixed.overstep_fraction();
    let mut shots = Vec::new();
    let mut landings = Vec::new();
    let mut jumps = Vec::new();
    let mut throws = Vec::new();
    for SimEvent(event) in events.read() {
        match event {
            Event::Shot { shooter, .. } => shots.push(*shooter),
            Event::Landed { id, speed } => landings.push((*id, *speed)),
            Event::Jumped { id } => jumps.push(*id),
            Event::GrenadeThrown { id, .. } => throws.push(*id),
            _ => {}
        }
    }
    let ease = |v: &mut f32, target: f32, rate: f32| *v += (target - *v) * (1.0 - (-rate * dt).exp());
    let soldiers = &sim.0.soldiers;

    for (mut rig, mut pose, mut root, mut vis) in &mut rigs {
        let Some((slot, s)) = soldiers.iter().enumerate().find(|(_, s)| s.id == rig.id) else { continue };
        if !s.alive {
            vis.set_if_neq(Visibility::Hidden);
            rig.last_pos = None;
            continue;
        }
        vis.set_if_neq(Visibility::Inherited);
        let ids = rig.parts;
        if rig.weapon != s.held().kind {
            rig.weapon = s.held().kind;
            if let Ok(mut mesh) = meshes.get_mut(ids[GUN]) {
                mesh.0 = art.guns[rig.weapon as usize].clone();
            }
        }

        let pos = lerp_pos(&prev, s.id, s.pos, alpha);
        let moved = rig.last_pos.map_or(Vec2::ZERO, |p| pos - p);
        // A big jump is a respawn or teleport, not walking.
        let moved = if moved.length() > 40.0 { Vec2::ZERO } else { moved };
        rig.last_pos = Some(pos);

        let f = if s.facing < 0.0 { -1.0 } else { 1.0 };
        let aim_dir = Vec2::from_angle(s.aim_angle);
        let aim = vec2(aim_dir.x * f, aim_dir.y).to_angle().clamp(-1.5, 1.5);
        let speed = (s.vel.x.abs() / 260.0).min(1.0);
        let (grip, fore, mag, kick_dist, kick_time) = gun_spec(s.held().kind);

        ease(&mut rig.run, smooth(s.vel.x.abs() / 50.0), 10.0);
        ease(&mut rig.crouch, s.crouching as u8 as f32, 14.0);
        ease(&mut rig.air, !s.grounded as u8 as f32, if s.grounded { 20.0 } else { 7.0 });
        ease(&mut rig.jet, (s.input.jet && !s.grounded && s.jet_fuel > 0.0) as u8 as f32, 14.0);
        ease(&mut rig.reload, (s.weapon.reload_left > 0.0) as u8 as f32, 12.0);
        rig.kick = if shots.contains(&s.id) { 1.0 } else { (rig.kick - dt / kick_time).max(0.0) };
        // Squash on landing, stretch (below 0) on takeoff.
        rig.squash = match landings.iter().find(|l| l.0 == s.id) {
            Some(&(_, v)) => (v / 900.0).clamp(0.2, 1.0),
            None if jumps.contains(&s.id) => -0.7,
            None => rig.squash * (-9.0 * dt).exp(),
        };
        // Roll and backflip: the body turns once around its middle with the legs tucked.
        let spin_time = if s.roll_left > 0.0 {
            Some((s.roll_left, ROLL_SECONDS))
        } else if s.flip_left > 0.0 {
            Some((s.flip_left, FLIP_SECONDS))
        } else {
            None
        };
        // Near-constant turn speed reads as momentum; a full ease in and out looked robotic.
        let spin = spin_time.map_or(0.0, |(left, total)| {
            let p = (1.0 - (left - alpha * DT).max(0.0) / total).clamp(0.0, 1.0);
            lerp(p, smooth(p), 0.3)
        });
        let turn_angle = -s.vel.x.signum() * TAU * spin;
        ease(&mut rig.tuck, spin_time.is_some() as u8 as f32, 30.0);
        let c = rig.crouch;
        let kick = rig.kick * rig.kick;

        // Legs. The phase follows distance walked, so planted feet do not slide.
        let reach = lerp(4.5, 10.0, speed) * lerp(1.0, 0.7, c);
        let stance = lerp(0.62, 0.38, speed);
        let lift = lerp(2.5, 10.0, speed) * lerp(1.0, 0.6, c);
        if s.grounded {
            rig.phase = (rig.phase + moved.x * f * stance / (2.0 * reach)).rem_euclid(1.0);
        }
        let gait = [0.0, 0.5].map(|o| gait((rig.phase + o).fract(), reach, stance, lift));
        let load = gait[0].2.max(gait[1].2);
        let idle = [
            (vec2(3.5, 1.5).lerp(vec2(7.5, 1.5), c), 0.0),
            (vec2(-3.0, 1.5).lerp(vec2(-13.0, 4.5), c), -0.75 * c),
        ];
        let breath = (t * 1.9 + s.id as f32).sin() * (1.0 - rig.run);
        let ground_hip = lerp(lerp(23.0, 22.2 - 1.2 * load, rig.run), lerp(12.5, 15.0 - load, rig.run), c);
        let hip = vec2(-c, lerp(ground_hip, 23.0, rig.air) - 5.0 * rig.squash).lerp(vec2(0.0, 15.0), rig.tuck);
        let rise = smooth((s.vel.y + 150.0) / 300.0);
        let air = [
            [(vec2(5.0, -12.5), -0.3), (vec2(3.5, -19.5), 0.1), (vec2(0.5, -19.5), -0.5)],
            [(vec2(-5.0, -19.0), -0.6), (vec2(-3.5, -18.0), -0.2), (vec2(-4.5, -18.5), -0.7)],
        ];
        let n = s.ground_normal;
        let slope = if s.grounded { -n.x / n.y.max(0.3) * f } else { 0.0 };
        let mut ankles = [Vec2::ZERO; 2];
        let mut boot_angles = [0.0; 2];
        for i in 0..2 {
            let mut ground = idle[i].0.lerp(gait[i].0, rig.run);
            ground.y += ground.x * slope;
            let ground_angle = lerp(idle[i].1, gait[i].1, rig.run) + slope.atan();
            let [jump, fall, jet] = air[i];
            let air_at = jump.0.lerp(fall.0, 1.0 - rise).lerp(jet.0, rig.jet);
            let air_angle = lerp(lerp(jump.1, fall.1, 1.0 - rise), jet.1, rig.jet);
            let tucked = hip + [vec2(5.0, -7.0), vec2(1.0, -8.5)][i];
            ankles[i] = ground.lerp(hip + air_at, rig.air).lerp(tucked, rig.tuck);
            boot_angles[i] = lerp(lerp(ground_angle, air_angle, rig.air), -0.4, rig.tuck);
        }
        let hips = [hip + vec2(0.6, 0.0), hip + vec2(-0.6, 0.3)];
        let ankles = [0, 1].map(|i| reach_to(hips[i], ankles[i], THIGH + SHIN));
        let knees = [0, 1].map(|i| ik(hips[i], ankles[i], THIGH, SHIN, 1.0));

        // Upper body leans with the aim, the run and the crouch.
        let lean = aim * 0.22 - rig.run * (0.1 + 0.12 * speed) * (1.0 - rig.air) - c * 0.5 + c * aim * 0.15
            - rig.jet * 0.15
            + kick * 0.06
            + breath * 0.01;
        // Curled up in a roll or flip: chest over the knees, chin down, gun pulled in along the back.
        let lean = lerp(lean, -1.0, rig.tuck);
        let rot = Vec2::from_angle(lean);
        let shoulder = hip + rot.rotate(vec2(-0.5, 8.0)) + vec2(0.0, 0.25 * breath);
        let neck = hip + rot.rotate(vec2(0.0, 10.5)) + vec2(0.0, 0.25 * breath);
        let head_angle = lerp(lean * 0.4 + aim.clamp(-0.8, 0.8) * 0.5, -0.9, rig.tuck);

        let progress = 1.0 - s.held().reload_left / s.held().kind.stats().reload;
        let gun_angle = lerp(aim, -0.5 + aim * 0.3, rig.reload * 0.9)
            + (progress * TAU).sin() * 0.05 * rig.reload
            + kick * 0.08
            + (rig.phase * TAU * 2.0).sin() * 0.03 * rig.run * (1.0 - rig.air);
        let gun_angle = lerp(gun_angle, -2.4, rig.tuck);
        let gun_dir = Vec2::from_angle(gun_angle);
        let gun = vec2(-3.0, 2.0) * rig.tuck + shoulder + vec2(2.0, -1.0) + vec2(-1.5, -2.0) * rig.reload - gun_dir * kick_dist * kick;
        let on_gun = |v: Vec2| gun + gun_dir.rotate(v);
        let pull = (progress * PI).sin().powi(2);
        let off_hand = on_gun(fore).lerp(on_gun(mag) + vec2(-1.0, -7.0) * pull, rig.reload);
        // Grenade: the free hand draws back behind the head while fire is held with a grenade out, then whips forward over the shoulder.
        ease(&mut rig.windup, (s.input.fire && s.holding.is_some() && !throws.contains(&s.id)) as u8 as f32, 10.0);
        rig.throw = if throws.contains(&s.id) { 1.0 } else { (rig.throw - dt / THROW_SECONDS).max(0.0) };
        let swing = smooth(1.0 - rig.throw);
        let drawn_back = shoulder + vec2(-10.0, 9.0);
        let thrown = shoulder + vec2(4.0, 13.0).lerp(vec2(13.0, -2.0), swing);
        let off_hand = off_hand.lerp(drawn_back, rig.windup).lerp(thrown, (rig.throw * 3.0).min(1.0));
        let shoulders = [shoulder + vec2(0.4, 0.0), shoulder + vec2(-0.4, 0.4)];
        let targets = [on_gun(grip), off_hand];
        let hands = [0, 1].map(|i| reach_to(shoulders[i], targets[i], UPPER_ARM + FOREARM));
        let elbows = [0, 1].map(|i| ik(shoulders[i], hands[i], UPPER_ARM, FOREARM, -1.0));

        let place = |parts: &mut Query<&mut Transform, Without<SoldierRig>>, i: usize, at: Vec2, angle: f32, scale: Vec2| {
            if let Ok(mut tf) = parts.get_mut(ids[i]) {
                tf.translation.x = at.x;
                tf.translation.y = at.y;
                tf.rotation = Quat::from_rotation_z(angle);
                tf.scale = scale.extend(1.0);
            }
        };
        let bone = |a: Vec2, b: Vec2| (b - a).to_angle() + FRAC_PI_2;
        for (i, (thigh, shin, boot)) in [(FRONT_THIGH, FRONT_SHIN, FRONT_BOOT), (BACK_THIGH, BACK_SHIN, BACK_BOOT)].into_iter().enumerate() {
            place(&mut parts, thigh, hips[i], bone(hips[i], knees[i]), Vec2::ONE);
            place(&mut parts, shin, knees[i], bone(knees[i], ankles[i]), Vec2::ONE);
            place(&mut parts, boot, ankles[i], boot_angles[i], Vec2::ONE);
        }
        for (i, (upper, fore, hand)) in [(FRONT_UPPER, FRONT_FORE, FRONT_HAND), (BACK_UPPER, BACK_FORE, BACK_HAND)].into_iter().enumerate() {
            place(&mut parts, upper, shoulders[i], bone(shoulders[i], elbows[i]), Vec2::ONE);
            place(&mut parts, fore, elbows[i], bone(elbows[i], hands[i]), Vec2::ONE);
            place(&mut parts, hand, hands[i], bone(elbows[i], hands[i]), Vec2::ONE);
        }
        place(&mut parts, TORSO, hip, lean, Vec2::ONE);
        place(&mut parts, HEAD, neck, head_angle, Vec2::ONE);
        place(&mut parts, GUN, gun, gun_angle, vec2(lerp(1.0, 0.6, rig.tuck), 1.0));
        let flicker = 1.0 + 0.5 * fastrand::f32();
        let flame_size = vec2(rig.jet * (1.1 + 0.2 * fastrand::f32()), rig.jet * flicker);
        place(&mut parts, SHADOW, vec2(hip.x, 0.0), slope.atan(), vec2(1.0 - 0.5 * c, 1.0) * (1.0 - rig.air));
        place(&mut parts, FLAME, hip + rot.rotate(vec2(-8.0, -1.0)), lean - 0.3, flame_size);

        let slot = if s.id == me.0 { 32 } else { slot % 32 };
        let scale = vec2(f * (1.0 + 0.05 * rig.squash), 1.0 - 0.06 * rig.squash);
        let turn = Vec2::from_angle(turn_angle);
        let pivot = vec2(0.0, 15.0);
        let origin = pos + pivot - turn.rotate(pivot) + vec2(0.0, 3.0 * (spin * PI).sin());
        root.translation = origin.extend(z::SOLDIERS + slot as f32 * 0.24);
        root.rotation = Quat::from_rotation_z(turn_angle);
        root.scale = scale.extend(1.0);
        if let Some(tag) = rig.tag {
            if let Ok(mut tf) = parts.get_mut(tag) {
                // The name stays upright over the head while the body turns.
                let at = (vec2(0.0, 58.0) - pivot).rotate(vec2(turn.x, -turn.y)) + pivot;
                tf.translation = (at / scale).extend(1.0);
                tf.rotation = Quat::from_rotation_z(-turn_angle * f);
                tf.scale = (1.0 / scale).extend(1.0);
            }
        }

        let w = |v: Vec2| origin + turn.rotate(v * scale);
        *pose = SoldierPose {
            facing: f,
            head: w(neck + Vec2::from_angle(head_angle).rotate(vec2(0.6, 6.0))),
            neck: w(neck),
            hips: w(hip),
            shoulders: shoulders.map(w),
            elbows: elbows.map(w),
            hands: hands.map(w),
            knees: knees.map(w),
            feet: ankles.map(w),
            gun: w(gun),
            gun_angle: vec2(gun_dir.x * f, gun_dir.y).to_angle() + turn_angle,
        };
    }
}

/// Ankle offset, boot angle and load (0..1) of one leg at gait phase `t`.
/// In stance the foot slides back exactly as far as the body moves.
fn gait(t: f32, reach: f32, stance: f32, lift: f32) -> (Vec2, f32, f32) {
    if t < stance {
        let u = t / stance;
        let angle = 0.25 * (1.0 - u).powi(3) - 0.45 * u.powi(3);
        (vec2(reach - 2.0 * reach * u, 1.5), angle, (u * PI).sin())
    } else {
        let u = (t - stance) / (1.0 - stance);
        // The heel kicks up behind first, then the knee drives the foot forward.
        let x = -reach + 2.0 * reach * smooth(u).powf(1.6);
        (vec2(x, 1.5 + lift * (u.powf(0.6) * PI).sin()), lerp(-0.9, 0.2, u), 0.0)
    }
}

/// Two-bone IK: the middle joint for a chain from `a` to `b`. `bend` picks the side.
fn ik(a: Vec2, b: Vec2, l1: f32, l2: f32, bend: f32) -> Vec2 {
    let d = b - a;
    let len = d.length().clamp(0.01, l1 + l2 - 0.01);
    let dir = d.normalize_or(Vec2::NEG_Y);
    let x = (l1 * l1 - l2 * l2 + len * len) / (2.0 * len);
    let h = (l1 * l1 - x * x).max(0.0).sqrt();
    a + dir * x + dir.perp() * h * bend
}

fn reach_to(a: Vec2, b: Vec2, max: f32) -> Vec2 {
    a + (b - a).clamp_length_max(max - 0.02)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

// ---- Art: every part is a vertex-coloured mesh built here.

#[derive(Default)]
struct Shape {
    pos: Vec<[f32; 3]>,
    col: Vec<[f32; 4]>,
    idx: Vec<u32>,
}

impl Shape {
    /// A convex (or star-shaped) polygon, fanned from its centre.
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

    /// The polygon over a dark rim.
    fn inked(&mut self, pts: &[Vec2], shade: impl Fn(Vec2) -> LinearRgba) {
        self.fill(&grow(pts, 0.5), |_| rgb(0.08, 0.07, 0.06));
        self.fill(pts, shade);
    }

    fn mesh(self) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.col)
            .with_inserted_indices(Indices::U32(self.idx))
    }
}

fn grow(pts: &[Vec2], w: f32) -> Vec<Vec2> {
    let n = pts.len();
    let area: f32 = (0..n).map(|i| pts[i].perp_dot(pts[(i + 1) % n])).sum();
    let out = |d: Vec2| (vec2(d.y, -d.x) * area.signum()).normalize_or_zero();
    (0..n)
        .map(|i| {
            let n1 = out(pts[i] - pts[(i + n - 1) % n]);
            let n2 = out(pts[(i + 1) % n] - pts[i]);
            let m = (n1 + n2).normalize_or(n2);
            pts[i] + m * w / m.dot(if n1 == Vec2::ZERO { n2 } else { n1 }).max(0.5)
        })
        .collect()
}

fn arc(c: Vec2, r: f32, a0: f32, a1: f32, n: usize) -> Vec<Vec2> {
    (0..=n).map(|i| c + Vec2::from_angle(lerp(a0, a1, i as f32 / n as f32)) * r).collect()
}

/// Rounded limb hanging from (0, 0) down to (0, -len).
fn capsule(r0: f32, r1: f32, len: f32) -> Vec<Vec2> {
    let mut p = arc(Vec2::ZERO, r0, 0.0, PI, 8);
    p.extend(arc(vec2(0.0, -len), r1, PI, TAU, 8));
    p
}

fn rrect(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Vec<Vec2> {
    [(x1 - r, y1 - r, 0.0), (x0 + r, y1 - r, FRAC_PI_2), (x0 + r, y0 + r, PI), (x1 - r, y0 + r, PI + FRAC_PI_2)]
        .into_iter()
        .flat_map(|(x, y, a)| arc(vec2(x, y), r, a, a + FRAC_PI_2, 3))
        .collect()
}

fn poly(p: &[(f32, f32)]) -> Vec<Vec2> {
    p.iter().map(|&(x, y)| vec2(x, y)).collect()
}

fn rgb(r: f32, g: f32, b: f32) -> LinearRgba {
    Color::srgb(r, g, b).into()
}

fn tone(c: LinearRgba, f: f32) -> LinearRgba {
    LinearRgba::new(c.red * f, c.green * f, c.blue * f, c.alpha)
}

fn flat(c: LinearRgba) -> impl Fn(Vec2) -> LinearRgba {
    move |_| c
}

/// Lit from above: dark at `y0`, light at `y1`.
fn vgrad(c: LinearRgba, y0: f32, y1: f32) -> impl Fn(Vec2) -> LinearRgba {
    move |p| tone(c, 0.72 + 0.45 * ((p.y - y0) / (y1 - y0)).clamp(0.0, 1.0))
}

/// Round limb: dark back edge, light front edge (front turns to top when the limb points forward).
fn side(c: LinearRgba, r: f32) -> impl Fn(Vec2) -> LinearRgba {
    move |p| tone(c, 0.7 + 0.5 * (p.x / r * 0.5 + 0.5).clamp(0.0, 1.0))
}

struct Kit {
    fatigue: LinearRgba,
    trousers: LinearRgba,
    helmet: LinearRgba,
    /// Helmet band stripes, top to bottom.
    band: Vec<LinearRgba>,
    armband: LinearRgba,
}

fn make_art(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<ColorMaterial>>) {
    let gear = rgb(0.21, 0.21, 0.17);
    let strap = rgb(0.11, 0.11, 0.09);
    let metal = rgb(0.12, 0.12, 0.13);
    let skin = rgb(0.64, 0.47, 0.37);
    let kits = [
        Kit {
            fatigue: rgb(0.45, 0.31, 0.19),
            trousers: rgb(0.37, 0.26, 0.17),
            helmet: rgb(0.34, 0.26, 0.18),
            band: vec![rgb(0.85, 0.85, 0.82), rgb(0.10, 0.22, 0.62), rgb(0.70, 0.10, 0.09)],
            armband: rgb(0.85, 0.85, 0.82),
        },
        Kit {
            fatigue: rgb(0.29, 0.33, 0.38),
            trousers: rgb(0.24, 0.27, 0.32),
            helmet: rgb(0.26, 0.30, 0.34),
            band: vec![rgb(0.05, 0.30, 0.70), rgb(0.95, 0.78, 0.05)],
            armband: rgb(0.95, 0.78, 0.05),
        },
    ];
    let mut add = |shape: Shape| meshes.add(shape.mesh());

    let teams = kits.map(|k| {
        let mut thigh = Shape::default();
        thigh.inked(&capsule(3.0, 2.5, THIGH), side(k.trousers, 3.0));
        thigh.fill(&rrect(-2.4, -7.8, 0.2, -4.0, 0.6), side(tone(k.trousers, 0.82), 3.0));

        let mut shin = Shape::default();
        shin.inked(&capsule(2.5, 2.0, SHIN), side(k.trousers, 2.5));
        shin.inked(&rrect(0.3, -3.6, 3.0, 0.8, 1.0), side(gear, 3.0));

        let mut upper = Shape::default();
        upper.inked(&capsule(2.4, 2.0, UPPER_ARM), side(k.fatigue, 2.4));
        upper.fill(&poly(&[(-2.35, -3.0), (2.35, -3.0), (2.3, -5.0), (-2.3, -5.0)]), side(k.armband, 2.35));

        let mut fore = Shape::default();
        fore.inked(&capsule(2.0, 1.7, FOREARM), side(k.fatigue, 2.0));
        fore.fill(&rrect(-2.0, -2.4, 2.0, -0.8, 0.4), side(tone(k.fatigue, 0.82), 2.0));

        let g = |c| vgrad(c, -3.0, 12.0);
        let mut torso = Shape::default();
        torso.inked(&rrect(-10.5, 0.5, -5.0, 11.0, 1.4), g(rgb(0.17, 0.17, 0.15)));
        torso.fill(&rrect(-9.8, 6.5, -5.6, 7.4, 0.3), flat(strap));
        torso.inked(&poly(&[(-9.6, 0.8), (-6.4, 0.8), (-6.9, -1.2), (-9.1, -1.2)]), g(metal));
        torso.inked(&rrect(-5.0, -3.0, 5.0, 3.5, 2.4), g(k.trousers));
        let shirt = [(-5.2, 1.0), (4.6, 1.0), (5.4, 6.0), (4.8, 10.5), (2.0, 11.8), (-3.0, 11.8), (-5.6, 9.0)];
        torso.inked(&poly(&shirt), g(k.fatigue));
        let vest = [(-5.9, 2.8), (5.3, 2.8), (6.2, 6.5), (5.6, 10.0), (1.5, 10.6), (-4.0, 10.6), (-6.3, 8.0)];
        torso.inked(&poly(&vest), g(gear));
        for y in [3.3, 5.7] {
            torso.inked(&rrect(5.0, y, 7.6, y + 2.1, 0.5), g(tone(gear, 1.12)));
            torso.fill(&rrect(5.2, y + 1.5, 7.4, y + 2.1, 0.2), flat(tone(gear, 0.7)));
        }
        torso.fill(&poly(&[(0.4, 10.3), (2.6, 10.3), (1.8, 12.4), (-0.4, 12.4)]), flat(strap));
        torso.fill(&rrect(-5.4, 1.0, 5.3, 2.6, 0.3), g(strap));
        torso.fill(&rrect(3.4, 1.1, 4.6, 2.5, 0.2), flat(rgb(0.3, 0.28, 0.22)));
        torso.fill(&poly(&[(-2.2, 11.2), (2.4, 11.2), (2.0, 12.6), (-1.8, 12.6)]), g(tone(k.fatigue, 0.85)));

        let hg = |c| vgrad(c, 0.0, 14.0);
        let mut head = Shape::default();
        head.inked(&rrect(-1.8, -1.5, 2.0, 3.2, 0.8), flat(tone(skin, 0.7)));
        let mut face = arc(vec2(0.6, 5.6), 4.8, -0.17, 4.0, 14);
        face.extend(poly(&[(1.6, 0.5), (4.0, 0.9), (5.6, 2.6)]));
        head.inked(&face, hg(skin));
        head.fill(&poly(&[(5.3, 5.4), (6.6, 4.2), (5.5, 3.6)]), flat(tone(skin, 0.85)));
        head.fill(&arc(vec2(-0.6, 5.0), 1.2, 0.0, TAU, 8), flat(tone(skin, 0.72)));
        head.fill(&rrect(-4.4, 5.0, 4.0, 6.4, 0.3), flat(strap));
        head.inked(&rrect(3.6, 4.6, 6.0, 6.6, 0.7), vgrad(rgb(0.08, 0.09, 0.11), 4.6, 6.6));
        head.fill(&poly(&[(4.9, 6.1), (5.7, 6.3), (5.5, 5.8)]), flat(LinearRgba::rgb(2.0, 1.7, 1.3)));
        head.fill(&poly(&[(1.6, 6.6), (2.3, 6.6), (3.0, 1.0), (2.4, 0.9)]), flat(strap));
        head.inked(&poly(&[(4.9, 7.0), (7.4, 6.6), (7.3, 6.0), (4.7, 6.3)]), hg(k.helmet));
        let (cx, cy, r) = (0.3, 7.9, 6.0);
        head.inked(&arc(vec2(cx, cy), r, -0.17, PI + 0.17, 16), hg(k.helmet));
        let x = |y: f32| (r * r - (y - cy) * (y - cy)).sqrt() - 0.1;
        let step = 1.8 / k.band.len() as f32;
        for (i, &band) in k.band.iter().enumerate() {
            let y1 = 10.8 - i as f32 * step;
            let y0 = y1 - step;
            head.fill(&poly(&[(cx - x(y0), y0), (cx + x(y0), y0), (cx + x(y1), y1), (cx - x(y1), y1)]), flat(band));
        }

        TeamArt {
            thigh: add(thigh),
            shin: add(shin),
            upper_arm: add(upper),
            forearm: add(fore),
            torso: add(torso),
            head: add(head),
        }
    });

    let mut boot = Shape::default();
    let boot_color = rgb(0.10, 0.09, 0.08);
    boot.inked(&rrect(-2.2, -0.5, 2.0, 3.4, 0.5), vgrad(boot_color, -1.5, 3.6));
    let foot = [(-2.4, -1.5), (5.6, -1.5), (6.0, -0.4), (5.5, 0.5), (4.0, 1.0), (2.0, 1.5), (-2.3, 1.4)];
    boot.inked(&poly(&foot), vgrad(boot_color, -1.5, 3.6));
    boot.fill(&rrect(-2.5, -1.6, 5.9, -0.8, 0.3), flat(rgb(0.05, 0.045, 0.04)));
    boot.fill(&rrect(-2.0, 2.5, 1.8, 3.2, 0.2), flat(rgb(0.16, 0.15, 0.12)));

    let mut hand = Shape::default();
    let glove = rgb(0.15, 0.13, 0.11);
    hand.inked(&arc(Vec2::ZERO, 1.7, 0.0, TAU, 10), side(glove, 1.7));
    hand.fill(&rrect(0.2, -1.2, 1.7, 0.7, 0.5), flat(tone(glove, 1.25)));

    let mut flame = Shape::default();
    let fire = |p: Vec2| {
        let t = (-p.y / 14.0).clamp(0.0, 1.0);
        let hot = LinearRgba::new(1.0, 0.75, 0.4, 1.0);
        let mid = LinearRgba::new(1.0, 0.32, 0.07, 0.85);
        let tip = LinearRgba::new(0.5, 0.1, 0.02, 0.0);
        if t < 0.4 { hot.mix(&mid, t / 0.4) } else { mid.mix(&tip, (t - 0.4) / 0.6) }
    };
    flame.fill(&poly(&[(-1.6, 0.0), (1.6, 0.0), (2.4, -3.0), (1.3, -9.0), (0.0, -14.0), (-1.3, -9.0), (-2.4, -3.0)]), fire);
    flame.fill(&poly(&[(-0.8, 0.0), (0.8, 0.0), (1.1, -2.2), (0.0, -6.0), (-1.1, -2.2)]), flat(LinearRgba::new(1.0, 0.85, 0.55, 1.0)));

    let mut shadow = Shape::default();
    let ellipse: Vec<Vec2> = arc(Vec2::ZERO, 1.0, 0.0, TAU, 16).iter().map(|p| *p * vec2(11.0, 2.2)).collect();
    shadow.fill(&ellipse, |p| LinearRgba::new(0.0, 0.0, 0.0, if p == Vec2::ZERO { 0.5 } else { 0.0 }));

    let gg = |c| vgrad(c, -8.0, 4.0);
    let furniture = rgb(0.19, 0.18, 0.16);
    let tan = rgb(0.38, 0.32, 0.23);
    let wood = rgb(0.34, 0.21, 0.12);

    let mut rifle = Shape::default();
    rifle.inked(&poly(&[(-3.0, -4.0), (5.5, -1.8), (5.5, 0.9), (-3.0, 0.8)]), gg(tan));
    rifle.inked(&poly(&[(6.8, -2.4), (9.4, -2.4), (8.6, -6.6), (6.4, -6.4)]), gg(furniture));
    rifle.inked(&poly(&[(10.8, -2.4), (14.0, -2.4), (14.6, -8.4), (11.8, -8.8)]), gg(furniture));
    rifle.inked(&rrect(4.5, -2.6, 17.5, 1.4, 0.5), gg(metal));
    rifle.fill(&rrect(5.0, 1.2, 17.0, 1.8, 0.2), flat(metal));
    rifle.inked(&rrect(9.0, 1.4, 15.0, 3.6, 0.6), gg(metal));
    rifle.fill(&rrect(14.4, 2.0, 15.1, 3.1, 0.2), flat(LinearRgba::rgb(0.5, 0.65, 0.8)));
    rifle.inked(&rrect(17.0, -2.2, 25.0, 1.1, 0.5), gg(tan));
    rifle.inked(&rrect(24.5, -0.8, 30.0, 0.4, 0.2), gg(metal));
    rifle.fill(&poly(&[(23.5, 1.0), (24.3, 1.0), (24.3, 2.6), (23.8, 2.6)]), flat(metal));

    let mut smg = Shape::default();
    smg.fill(&rrect(-2.6, -3.2, -1.4, 0.4, 0.3), flat(metal));
    smg.fill(&rrect(-2.4, -0.6, 5.0, 0.4, 0.2), flat(metal));
    smg.inked(&rrect(10.0, -10.0, 12.4, -2.0, 0.4), gg(metal));
    smg.inked(&poly(&[(5.6, -2.4), (8.2, -2.4), (7.6, -6.4), (5.4, -6.2)]), gg(furniture));
    smg.inked(&rrect(4.0, -2.6, 15.0, 1.4, 0.6), gg(furniture));
    smg.inked(&rrect(14.5, -1.6, 20.5, 0.8, 0.6), gg(metal));
    smg.inked(&rrect(20.0, -1.0, 22.0, 0.4, 0.2), gg(metal));
    smg.fill(&rrect(6.0, 1.2, 8.0, 2.2, 0.2), flat(metal));

    let mut shotgun = Shape::default();
    shotgun.inked(&rrect(-3.2, -3.8, 1.0, 0.6, 0.5), gg(wood));
    shotgun.inked(&poly(&[(0.5, -2.4), (7.2, -1.8), (7.2, 0.8), (0.5, 0.6)]), gg(wood));
    shotgun.inked(&rrect(6.5, -2.4, 14.0, 1.2, 0.5), gg(metal));
    shotgun.inked(&rrect(13.0, -2.4, 24.0, -0.9, 0.4), gg(metal));
    shotgun.inked(&rrect(13.5, -0.7, 26.0, 0.6, 0.3), gg(metal));
    shotgun.inked(&rrect(13.5, -3.2, 19.5, -0.4, 0.8), gg(tone(wood, 1.1)));
    shotgun.fill(&arc(vec2(25.4, 0.9), 0.35, 0.0, TAU, 6), flat(rgb(0.6, 0.55, 0.45)));

    let mut sniper = Shape::default();
    sniper.inked(&rrect(-4.0, -4.2, 3.0, 0.8, 0.6), gg(furniture));
    sniper.inked(&poly(&[(2.0, -2.4), (9.0, -1.6), (9.0, 1.0), (2.0, 0.8)]), gg(furniture));
    sniper.fill(&rrect(-3.0, 0.4, 3.5, 1.9, 0.5), gg(tone(furniture, 1.15)));
    sniper.inked(&poly(&[(8.0, -2.0), (10.4, -2.0), (9.8, -6.4), (7.6, -6.2)]), gg(furniture));
    sniper.inked(&rrect(12.0, -5.0, 15.0, -1.8, 0.4), gg(metal));
    sniper.inked(&rrect(8.5, -2.2, 18.0, 1.2, 0.5), gg(metal));
    sniper.inked(&rrect(17.5, -2.0, 26.0, 0.6, 0.6), gg(furniture));
    sniper.inked(&rrect(25.0, -0.6, 36.0, 0.5, 0.25), gg(metal));
    sniper.inked(&rrect(35.5, -1.0, 38.0, 0.9, 0.3), gg(metal));
    sniper.fill(&rrect(10.0, 1.0, 11.2, 2.2, 0.2), flat(metal));
    sniper.fill(&rrect(15.5, 1.0, 16.7, 2.2, 0.2), flat(metal));
    sniper.inked(&poly(&[(7.0, 1.4), (9.5, 2.0), (9.5, 3.6), (7.0, 4.2)]), gg(metal));
    sniper.inked(&rrect(8.0, 2.0, 19.5, 3.6, 0.8), gg(metal));
    sniper.inked(&poly(&[(16.5, 1.8), (20.5, 1.0), (20.5, 4.6), (16.5, 3.8)]), gg(metal));
    sniper.fill(&rrect(20.0, 1.4, 20.5, 4.2, 0.2), flat(LinearRgba::rgb(0.6, 0.8, 1.2)));

    let olive = rgb(0.24, 0.26, 0.17);

    let mut pistol = Shape::default();
    pistol.inked(&poly(&[(4.0, -1.0), (6.6, -1.0), (5.8, -6.0), (3.4, -5.6)]), gg(furniture));
    pistol.inked(&rrect(3.0, -1.4, 13.0, 1.6, 0.4), gg(metal));
    pistol.fill(&rrect(3.4, 1.2, 12.6, 1.8, 0.2), flat(tone(metal, 1.3)));

    let mut revolver = Shape::default();
    revolver.inked(&poly(&[(3.6, -0.6), (6.2, -0.8), (5.0, -6.4), (2.6, -5.6)]), gg(wood));
    revolver.inked(&rrect(5.4, -1.8, 10.0, 1.6, 0.8), gg(metal));
    revolver.inked(&rrect(9.0, -0.4, 18.0, 1.4, 0.3), gg(metal));
    revolver.fill(&rrect(16.8, 1.2, 17.6, 2.2, 0.2), flat(metal));

    let mut machine_pistol = Shape::default();
    machine_pistol.inked(&rrect(4.6, -11.0, 6.4, -1.0, 0.3), gg(metal));
    machine_pistol.inked(&poly(&[(3.6, -1.0), (6.8, -1.0), (6.2, -5.0), (3.2, -4.6)]), gg(furniture));
    machine_pistol.inked(&rrect(2.6, -1.4, 14.0, 1.8, 0.4), gg(metal));
    machine_pistol.inked(&rrect(13.5, -0.6, 16.0, 0.8, 0.2), gg(metal));

    let mut sawn_off = Shape::default();
    sawn_off.inked(&poly(&[(-1.5, -4.6), (1.5, -4.6), (6.5, -1.2), (6.5, 1.0), (1.0, 0.4)]), gg(wood));
    sawn_off.inked(&rrect(6.0, -1.8, 10.0, 1.4, 0.5), gg(metal));
    sawn_off.inked(&rrect(9.5, -1.6, 19.0, -0.1, 0.3), gg(metal));
    sawn_off.inked(&rrect(9.5, 0.0, 19.0, 1.4, 0.3), gg(metal));
    sawn_off.inked(&rrect(10.0, -2.8, 15.0, -1.4, 0.6), gg(tone(wood, 1.1)));

    let mut lmg = Shape::default();
    lmg.inked(&poly(&[(-3.0, -4.0), (5.5, -1.8), (5.5, 1.0), (-3.0, 1.0)]), gg(furniture));
    lmg.inked(&poly(&[(6.8, -2.4), (9.4, -2.4), (8.6, -6.6), (6.4, -6.4)]), gg(furniture));
    lmg.inked(&rrect(10.0, -9.0, 17.0, -2.2, 0.6), gg(olive));
    lmg.inked(&rrect(4.5, -2.6, 22.0, 2.0, 0.6), gg(metal));
    lmg.inked(&rrect(21.5, -1.6, 28.0, 1.0, 0.5), gg(tone(metal, 1.2)));
    lmg.inked(&rrect(27.5, -0.8, 36.0, 0.4, 0.2), gg(metal));
    lmg.inked(&poly(&[(27.0, -1.0), (28.0, -1.0), (31.0, -9.0), (30.0, -9.0)]), gg(metal));
    lmg.inked(&poly(&[(28.0, -1.0), (29.0, -1.0), (26.0, -9.0), (25.0, -9.0)]), gg(metal));

    let mut dmr = Shape::default();
    dmr.inked(&poly(&[(-3.5, -4.0), (5.5, -1.8), (5.5, 1.0), (-3.5, 1.2)]), gg(wood));
    dmr.inked(&poly(&[(6.8, -2.4), (9.4, -2.4), (8.6, -6.6), (6.4, -6.4)]), gg(wood));
    dmr.inked(&rrect(10.8, -6.8, 13.6, -2.2, 0.4), gg(metal));
    dmr.inked(&rrect(4.5, -2.4, 20.0, 1.2, 0.5), gg(metal));
    dmr.inked(&rrect(19.0, -2.0, 27.0, 0.8, 0.5), gg(wood));
    dmr.inked(&rrect(26.5, -0.6, 34.0, 0.4, 0.2), gg(metal));
    dmr.inked(&rrect(8.0, 1.8, 18.0, 3.6, 0.8), gg(metal));
    dmr.fill(&rrect(17.4, 2.0, 18.0, 3.4, 0.2), flat(LinearRgba::rgb(0.6, 0.8, 1.2)));

    let mut launcher = Shape::default();
    launcher.inked(&poly(&[(-3.0, -4.2), (4.0, -1.6), (4.0, 1.4), (-3.0, 0.6)]), gg(wood));
    launcher.inked(&poly(&[(5.0, -2.0), (7.6, -2.0), (7.0, -6.4), (4.8, -6.2)]), gg(wood));
    launcher.inked(&rrect(3.5, -2.8, 9.0, 2.2, 0.6), gg(metal));
    launcher.inked(&rrect(8.5, -3.2, 24.0, 2.6, 1.2), gg(olive));
    launcher.fill(&rrect(23.0, -2.8, 24.0, 2.2, 0.3), flat(rgb(0.05, 0.05, 0.05)));

    let mut rocket = Shape::default();
    rocket.inked(&rrect(-14.0, -2.6, 30.0, 2.8, 1.4), gg(olive));
    rocket.inked(&rrect(-15.0, -3.2, -11.0, 3.4, 0.6), gg(tone(olive, 0.8)));
    rocket.inked(&rrect(27.0, -3.2, 31.0, 3.4, 0.6), gg(tone(olive, 0.8)));
    rocket.inked(&poly(&[(6.0, -2.4), (8.6, -2.4), (7.8, -6.8), (5.6, -6.6)]), gg(furniture));
    rocket.inked(&rrect(10.0, 2.6, 14.0, 5.6, 0.4), gg(metal));
    rocket.fill(&rrect(2.0, -0.4, 22.0, 0.4, 0.1), flat(rgb(0.55, 0.45, 0.15)));

    let mut mortar = Shape::default();
    mortar.inked(&rrect(-2.0, -3.6, 22.0, 3.6, 1.0), gg(olive));
    mortar.inked(&rrect(20.0, -4.2, 23.0, 4.2, 0.6), gg(tone(olive, 0.8)));
    mortar.inked(&rrect(-4.0, -5.0, 0.0, 5.0, 0.8), gg(metal));
    mortar.inked(&poly(&[(8.0, -3.6), (10.0, -3.6), (7.0, -12.0), (5.0, -12.0)]), gg(metal));

    let art = SoldierArt {
        teams,
        boot: add(boot),
        hand: add(hand),
        flame: add(flame),
        shadow: add(shadow),
        guns: [
            add(rifle),
            add(smg),
            add(shotgun),
            add(sniper),
            add(pistol),
            add(lmg),
            add(dmr),
            add(launcher),
            add(rocket),
            add(mortar),
            add(revolver),
            add(machine_pistol),
            add(sawn_off),
        ],
        lit: materials.add(ColorMaterial { alpha_mode: AlphaMode2d::Opaque, ..default() }),
        shade: materials.add(ColorMaterial {
            color: Color::srgb(0.6, 0.6, 0.65),
            alpha_mode: AlphaMode2d::Opaque,
            ..default()
        }),
        flame_material: materials.add(ColorMaterial::from_color(LinearRgba::new(3.0, 3.0, 3.0, 1.0))),
        shadow_material: materials.add(ColorMaterial::default()),
    };
    commands.insert_resource(art);
}

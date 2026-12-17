use glam::Vec2;

use crate::{DT, Event, Grenade, GrenadeKind, HitZone, Map, Smoke, Soldier, World, map::{RayHit, TerrainHit}};

const FUSE_SECONDS: f32 = 2.5;
const FLASH_FUSE_SECONDS: f32 = 1.6;
const SMOKE_FUSE_SECONDS: f32 = 1.8;
/// A flash this close and in view blinds for the full time.
const FLASH_RANGE: f32 = 850.0;
const FLASH_SECONDS: f32 = 2.5;
/// Looking away from the flash still blinds this share.
const FLASH_FROM_BEHIND: f32 = 0.2;
pub const SMOKE_SECONDS: f32 = 15.0;
pub const SMOKE_RADIUS: f32 = 170.0;
/// Seconds a new cloud takes to reach full size.
pub const SMOKE_GROW_SECONDS: f32 = 1.2;
const MIN_THROW_SPEED: f32 = 220.0;
const MAX_THROW_SPEED: f32 = 950.0;
pub const WINDUP_SECONDS: f32 = 1.0;
const INHERITED_VEL: f32 = 0.5;
pub const GRAVITY: f32 = 900.0;
const BOUNCE: f32 = 0.45;
const BOUNCE_FRICTION: f32 = 0.7;
const ROLL_DECEL: f32 = 600.0;
const HARD_BOUNCE_SPEED: f32 = 150.0;
const REST_SPEED: f32 = 15.0;
const BLAST_RADIUS: f32 = 180.0;
const BLAST_DAMAGE: f32 = 150.0;
const KNOCKBACK: f32 = 700.0;
/// The hole a blast leaves, as a share of its damage radius.
const CRATER_SHARE: f32 = 0.3;
/// Enough to break any crate or building block in reach.
const BLAST_POWER: f32 = 1000.0;

/// Throws, grenade flight and explosions.
pub fn step(world: &mut World) {
    for s in &mut world.soldiers {
        s.flashed = (s.flashed - DT).max(0.0);
    }
    for smoke in &mut world.smokes {
        smoke.left -= DT;
    }
    world.smokes.retain(|s| s.left > 0.0);
    throw(world);
    fly(world);
    let (done, live): (Vec<Grenade>, Vec<Grenade>) = std::mem::take(&mut world.grenades).into_iter().partition(|g| g.fuse <= 0.0);
    world.grenades = live;
    for g in &done {
        match g.kind {
            GrenadeKind::Frag => explode(world, g),
            GrenadeKind::Flash => flash(world, g.pos),
            GrenadeKind::Smoke => {
                world.smokes.push(Smoke { pos: g.pos, left: SMOKE_SECONDS });
                world.events.push(Event::SmokePopped { pos: g.pos });
            }
        }
    }
}

/// True when a smoke cloud lies across the line from `a` to `b`.
pub fn smoke_blocks(smokes: &[Smoke], a: Vec2, b: Vec2) -> bool {
    smokes.iter().any(|s| {
        let size = ((SMOKE_SECONDS - s.left) / SMOKE_GROW_SECONDS).min(1.0) * SMOKE_RADIUS;
        let ab = b - a;
        let t = ((s.pos - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
        (a + ab * t).distance(s.pos) < size
    })
}

/// Blinds everyone who sees it, teammates too. Looking away helps.
fn flash(world: &mut World, pos: Vec2) {
    world.events.push(Event::Flashbang { pos });
    for s in world.soldiers.iter_mut().filter(|s| s.alive) {
        let eye = s.head_center();
        let near = 1.0 - eye.distance(pos) / FLASH_RANGE;
        if near <= 0.0 || !world.map.line_of_sight(pos, eye) || smoke_blocks(&world.smokes, pos, eye) {
            continue;
        }
        let facing = if s.aim_dir().dot(pos - eye) > 0.0 { 1.0 } else { FLASH_FROM_BEHIND };
        s.flashed = s.flashed.max(FLASH_SECONDS * near * facing);
    }
}

fn throw(world: &mut World) {
    let World { soldiers, grenades, events, next_id, .. } = world;
    for s in soldiers.iter_mut() {
        let Some(kind) = s.holding.filter(|_| s.alive) else {
            s.grenade_charge = 0.0;
            continue;
        };
        if s.input.fire {
            s.grenade_charge = (s.grenade_charge + DT).min(WINDUP_SECONDS);
            continue;
        }
        if !s.prev_input.fire {
            continue;
        }
        let from = s.shoulder();
        let vel = launch_vel(s);
        s.grenade_charge = 0.0;
        let count = &mut s.grenades[kind as usize];
        *count -= 1;
        if *count == 0 {
            s.holding = None;
        }
        grenades.push(Grenade {
            id: *next_id,
            owner: s.id,
            team: s.team,
            pos: from,
            vel,
            fuse: fuse(kind),
            weapon: None,
            kind,
        });
        *next_id += 1;
        events.push(Event::GrenadeThrown { id: s.id, pos: from });
    }
}

fn fuse(kind: GrenadeKind) -> f32 {
    match kind {
        GrenadeKind::Frag => FUSE_SECONDS,
        GrenadeKind::Flash => FLASH_FUSE_SECONDS,
        GrenadeKind::Smoke => SMOKE_FUSE_SECONDS,
    }
}

fn launch_vel(s: &Soldier) -> Vec2 {
    let speed = MIN_THROW_SPEED + (MAX_THROW_SPEED - MIN_THROW_SPEED) * s.grenade_charge / WINDUP_SECONDS;
    (s.input.aim - s.shoulder()).normalize_or_zero() * speed + s.vel * INHERITED_VEL
}

/// Where the grenade in hand would fly if `s` let go now: one point per tick until its fuse runs out.
pub fn predict(map: &Map, s: &Soldier) -> Vec<Vec2> {
    let Some(kind) = s.holding else { return Vec::new() };
    let (mut pos, mut vel) = (s.shoulder(), launch_vel(s));
    let ticks = (fuse(kind) / DT) as usize;
    let mut path = Vec::with_capacity(ticks);
    for _ in 0..ticks {
        vel.y -= GRAVITY * DT;
        let to = pos + vel * DT;
        match map.raycast(pos, to) {
            Some(hit) => {
                bounce(&mut pos, &mut vel, &hit);
            }
            None => pos = to,
        }
        path.push(pos);
    }
    path
}

/// Bounces off the terrain. Returns the speed into the surface when the hit is hard enough to hear.
fn bounce(pos: &mut Vec2, vel: &mut Vec2, hit: &RayHit) -> Option<f32> {
    let n = hit.normal;
    let into = -vel.dot(n);
    let mut along = *vel + n * into;
    let hard = into > HARD_BOUNCE_SPEED;
    if hard {
        along *= BOUNCE_FRICTION;
    } else {
        along = along.clamp_length_max((along.length() - ROLL_DECEL * DT).max(0.0));
    }
    *vel = along + n * into * BOUNCE;
    if vel.length() < REST_SPEED {
        *vel = Vec2::ZERO;
    }
    *pos = hit.point + n * 0.5;
    hard.then_some(into)
}

fn fly(world: &mut World) {
    let World { map, grenades, events, soldiers, .. } = world;
    for g in grenades.iter_mut() {
        g.fuse -= DT;
        let blast = g.weapon.and_then(|k| k.stats().blast);
        g.vel.y -= GRAVITY * blast.as_ref().map_or(1.0, |b| b.gravity) * DT;
        let to = g.pos + g.vel * DT;
        let hit = map.raycast(g.pos, to);
        if blast.is_some() {
            let enemy = soldiers.iter().any(|s| s.alive && s.team != g.team && (s.pos + Vec2::Y * s.height() * 0.5).distance(to) < 18.0);
            if hit.is_some() || enemy {
                g.pos = hit.map_or(to, |h| h.point + h.normal * 2.0);
                g.fuse = 0.0;
                continue;
            }
        }
        let Some(hit) = hit else {
            g.pos = to;
            continue;
        };
        if let Some(speed) = bounce(&mut g.pos, &mut g.vel, &hit) {
            events.push(Event::GrenadeBounced { pos: hit.point, speed });
        }
    }
}

fn explode(world: &mut World, g: &Grenade) {
    world.events.push(Event::Explosion { owner: g.owner, pos: g.pos });
    let (radius, power) = g.weapon.and_then(|k| k.stats().blast).map_or((BLAST_RADIUS, BLAST_DAMAGE), |b| (b.radius, b.damage));
    for i in 0..world.soldiers.len() {
        let s = &world.soldiers[i];
        // No friendly fire, but your own grenade still hurts you.
        if !s.alive || (s.team == g.team && s.id != g.owner) {
            continue;
        }
        let center = s.pos + Vec2::new(0.0, s.height() * 0.5);
        let off = center - g.pos;
        let near = 1.0 - off.length() / radius;
        if near <= 0.0 || !world.map.line_of_sight(g.pos, center) {
            continue;
        }
        let damage = power * near;
        let dir = off.normalize_or(Vec2::Y);
        let s = &mut world.soldiers[i];
        s.health -= damage;
        s.vel += dir * KNOCKBACK * near;
        world.events.push(Event::Hit { victim: s.id, attacker: g.owner, pos: center, dir, zone: HitZone::Torso, damage });
        if s.health <= 0.0 {
            // A thrower who kills himself gets no kill and no spree point.
            let killer = (s.id != g.owner).then_some(g.owner);
            crate::combat::kill(world, i, killer, g.weapon, None, Vec2::ZERO);
        }
    }
    world.map.hit(&[TerrainHit { pos: g.pos, radius: radius * CRATER_SHARE, power: BLAST_POWER }]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(w: &mut World, id: crate::PlayerId, x: f32) {
        let s = w.soldier_mut(id).unwrap();
        s.alive = true;
        s.health = 100.0;
        s.grounded = true;
        s.pos = Vec2::new(x, 0.0);
    }

    #[test]
    fn explodes_after_fuse_and_hurts_everyone_in_view() {
        let mut w = World::new(1);
        w.map = crate::Map::flat(w.map.width, 0.0);
        let thrower = w.add_player("thrower", false);
        let enemy = w.add_player("enemy", false);
        let mate = w.add_player("mate", false);
        let below = w.add_player("below", false);
        place(&mut w, thrower, 0.0);
        place(&mut w, enemy, 1100.0);
        place(&mut w, mate, 900.0);
        place(&mut w, below, 1000.0);
        w.soldier_mut(below).unwrap().pos.y = -120.0;
        let team = w.soldier(thrower).unwrap().team;
        assert_eq!(w.soldier(mate).unwrap().team, team);
        assert_ne!(w.soldier(below).unwrap().team, team);
        w.grenades.push(Grenade { id: 99, owner: thrower, team, pos: Vec2::new(1000.0, 1.0), vel: Vec2::ZERO, fuse: FUSE_SECONDS, weapon: None, kind: GrenadeKind::Frag });

        for _ in 0..(FUSE_SECONDS / DT) as usize - 2 {
            step(&mut w);
        }
        assert_eq!(w.grenades.len(), 1);
        assert_eq!(w.soldier(enemy).unwrap().health, 100.0);
        for _ in 0..4 {
            step(&mut w);
        }
        assert!(w.grenades.is_empty());
        let hurt = w.soldier(enemy).unwrap();
        assert!(hurt.health < 70.0 && hurt.vel.x > 0.0);
        assert_eq!(w.soldier(mate).unwrap().health, 100.0, "no friendly fire");
        assert_eq!(w.soldier(below).unwrap().health, 100.0, "the floor blocks the blast");
    }

    #[test]
    fn longer_windup_throws_faster() {
        let mut speeds = Vec::new();
        for hold in [6, 60] {
            let mut w = World::new(1);
            let id = w.add_player("a", false);
            place(&mut w, id, 1000.0);
            let s = w.soldier_mut(id).unwrap();
            s.grenades = [1, 0, 0];
            s.holding = Some(GrenadeKind::Frag);
            s.input.aim = s.pos + Vec2::new(300.0, 100.0);
            for tick in 0..=hold {
                let s = w.soldier_mut(id).unwrap();
                s.prev_input = s.input;
                s.input.fire = tick < hold;
                throw(&mut w);
            }
            speeds.push(w.grenades[0].vel.length());
        }
        assert!(speeds[1] > speeds[0] * 2.0, "{speeds:?}");
    }

    #[test]
    fn the_predicted_path_ends_where_the_grenade_lands() {
        let mut w = World::new(3);
        let a = w.add_player("a", false);
        place(&mut w, a, 1000.0);
        let y = w.map.ground_height(1000.0);
        let s = w.soldier_mut(a).unwrap();
        s.pos.y = y;
        s.grenades = [1, 0, 0];
        s.holding = Some(GrenadeKind::Frag);
        s.grenade_charge = 0.6;
        s.input.aim = s.shoulder() + Vec2::new(300.0, 200.0);
        s.prev_input.fire = true;
        let path = predict(&w.map, w.soldier(a).unwrap());
        throw(&mut w);
        for _ in 0..path.len() {
            fly(&mut w);
        }
        assert!(w.grenades[0].pos.distance(*path.last().unwrap()) < 0.01);
    }

    #[test]
    fn a_flashbang_blinds_who_looks_at_it_and_smoke_hides_it() {
        let mut w = World::new(1);
        w.map = crate::Map::flat(w.map.width, 0.0);
        let (a, b) = (w.add_player("a", false), w.add_player("b", false));
        place(&mut w, a, 1000.0);
        place(&mut w, b, 1400.0);
        w.soldier_mut(a).unwrap().aim_angle = 0.0;
        w.soldier_mut(b).unwrap().aim_angle = 0.0;
        flash(&mut w, Vec2::new(1200.0, 30.0));
        let (seen, behind) = (w.soldier(a).unwrap().flashed, w.soldier(b).unwrap().flashed);
        assert!(seen > 1.5 && behind < seen * 0.5, "{seen} {behind}");

        w.smokes.push(Smoke { pos: Vec2::new(1100.0, 30.0), left: SMOKE_SECONDS - SMOKE_GROW_SECONDS });
        w.soldier_mut(a).unwrap().flashed = 0.0;
        flash(&mut w, Vec2::new(1200.0, 30.0));
        assert_eq!(w.soldier(a).unwrap().flashed, 0.0);
    }
}

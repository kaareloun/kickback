use glam::Vec2;

use crate::{DT, Event, Grenade, HitZone, World, map::TerrainHit};

const FUSE_SECONDS: f32 = 2.5;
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
    throw(world);
    fly(world);
    let (done, live): (Vec<Grenade>, Vec<Grenade>) = std::mem::take(&mut world.grenades).into_iter().partition(|g| g.fuse <= 0.0);
    world.grenades = live;
    for g in &done {
        explode(world, g);
    }
}

fn throw(world: &mut World) {
    let World { soldiers, grenades, events, next_id, .. } = world;
    for s in soldiers.iter_mut() {
        if !s.alive || s.grenades == 0 {
            s.grenade_charge = 0.0;
            continue;
        }
        if s.input.grenade {
            s.grenade_charge = (s.grenade_charge + DT).min(WINDUP_SECONDS);
            continue;
        }
        if !s.prev_input.grenade {
            continue;
        }
        let from = s.shoulder();
        let to_aim = s.input.aim - from;
        let speed = MIN_THROW_SPEED + (MAX_THROW_SPEED - MIN_THROW_SPEED) * s.grenade_charge / WINDUP_SECONDS;
        s.grenade_charge = 0.0;
        s.grenades -= 1;
        grenades.push(Grenade {
            id: *next_id,
            owner: s.id,
            team: s.team,
            pos: from,
            vel: to_aim.normalize_or_zero() * speed + s.vel * INHERITED_VEL,
            fuse: FUSE_SECONDS,
            weapon: None,
        });
        *next_id += 1;
        events.push(Event::GrenadeThrown { id: s.id, pos: from });
    }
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
        let n = hit.normal;
        let into = -g.vel.dot(n);
        let mut along = g.vel + n * into;
        if into > HARD_BOUNCE_SPEED {
            along *= BOUNCE_FRICTION;
            events.push(Event::GrenadeBounced { pos: hit.point, speed: into });
        } else {
            along = along.clamp_length_max((along.length() - ROLL_DECEL * DT).max(0.0));
        }
        g.vel = along + n * into * BOUNCE;
        if g.vel.length() < REST_SPEED {
            g.vel = Vec2::ZERO;
        }
        g.pos = hit.point + n * 0.5;
    }
}

fn explode(world: &mut World, g: &Grenade) {
    world.events.push(Event::Explosion { owner: g.owner, pos: g.pos });
    let (radius, power) = g.weapon.and_then(|k| k.stats().blast).map_or((BLAST_RADIUS, BLAST_DAMAGE), |b| (b.radius, b.damage));
    for i in 0..world.soldiers.len() {
        let s = &world.soldiers[i];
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
            // A thrower who kills himself gets no kill and no money.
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
    fn explodes_after_fuse_and_hurts_only_visible_enemies() {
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
        w.grenades.push(Grenade { id: 99, owner: thrower, team, pos: Vec2::new(1000.0, 1.0), vel: Vec2::ZERO, fuse: FUSE_SECONDS, weapon: None });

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
        assert_eq!(w.soldier(mate).unwrap().health, 100.0);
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
            s.grenades = 1;
            s.input.aim = s.pos + Vec2::new(300.0, 100.0);
            for tick in 0..=hold {
                let s = w.soldier_mut(id).unwrap();
                s.prev_input = s.input;
                s.input.grenade = tick < hold;
                throw(&mut w);
            }
            speeds.push(w.grenades[0].vel.length());
        }
        assert!(speeds[1] > speeds[0] * 2.0, "{speeds:?}");
    }
}

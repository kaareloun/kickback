//! The close fight: a heavy hit with the rifle butt, or the knife with a pistol out.
//! A blow is slow enough to see coming. Swinging back while it is on its way knocks it aside.

use glam::Vec2;

use crate::{Cause, DT, Event, HitZone, Soldier, World};

pub struct Blow {
    /// Length of the whole swing, and how far into it the blow lands.
    pub seconds: f32,
    pub lands: f32,
    pub reach: f32,
    pub damage: f32,
    pub stagger: f32,
    pub push: f32,
    pub cause: Cause,
}

/// From behind a blow does this much more.
const BEHIND: f32 = 2.2;
/// Most height between the feet of two fighters.
const LEVEL: f32 = 34.0;
/// An own swing this young does not yet guard, and it stops guarding this long after its blow.
const GUARD_FROM: f32 = 0.03;
const GUARD_AFTER: f32 = 0.06;
/// Seconds off balance after a blow that was knocked aside.
const OPEN: f32 = 0.85;
/// The step into the swing, as a share of the run.
const LUNGE: f32 = 0.62;
const RECOVER: f32 = 0.22;
const ARMS_LENGTH: f32 = 29.0;

pub fn blow(s: &Soldier) -> Blow {
    if s.using_secondary {
        return Blow { seconds: 0.72, lands: 0.27, reach: 40.0, damage: 68.0, stagger: 0.35, push: 90.0, cause: Cause::Knife };
    }
    // A heavy gun swings slower and hits harder.
    let heavy = (1.0 - s.weapon.stats().carry).max(0.0);
    Blow { seconds: 0.95 + heavy, lands: 0.4 + heavy * 0.5, reach: 46.0, damage: 80.0 + 160.0 * heavy, stagger: 0.8, push: 250.0, cause: Cause::Butt }
}

/// Seconds since the swing started, while it lasts.
pub fn swung_for(s: &Soldier) -> Option<f32> {
    (s.swing_left > 0.0).then(|| blow(s).seconds - s.swing_left)
}

/// The run while swinging: a step into the blow, then heavy feet.
pub(crate) fn pace(s: &Soldier) -> f32 {
    match swung_for(s) {
        Some(t) if t < blow(s).lands => LUNGE,
        Some(_) => RECOVER,
        None => 1.0,
    }
}

/// The step into a blow stops at arm's length, not inside the enemy.
pub(crate) fn hold_distance(soldiers: &mut [Soldier], i: usize) {
    let me = &soldiers[i];
    let ahead = |s: &Soldier| s.alive && s.team != me.team && (0.0..ARMS_LENGTH).contains(&((s.pos.x - me.pos.x) * me.facing)) && (s.pos.y - me.pos.y).abs() < LEVEL;
    if me.swing_left > 0.0 && me.grounded && me.vel.x * me.facing > 0.0 && soldiers.iter().any(ahead) {
        let me = &mut soldiers[i];
        me.pos.x -= me.vel.x * DT;
        me.vel.x = 0.0;
    }
}

/// Starts a swing on a fresh press and counts it down.
pub(crate) fn swing(s: &mut Soldier, events: &mut Vec<Event>) {
    s.swing_left = if s.stagger > 0.0 { 0.0 } else { (s.swing_left - DT).max(0.0) };
    let pressed = s.input.melee && !s.prev_input.melee;
    let free = s.swing_left == 0.0 && !s.hands_busy() && s.settle == 0.0 && s.roll_left == 0.0 && !s.prone && !s.on_stairs && s.holding.is_none();
    if pressed && free {
        s.swing_left = blow(s).seconds;
        s.slide_left = 0.0;
        events.push(Event::Swung { id: s.id });
    }
}

/// Lands the blows of this tick.
pub fn step(world: &mut World) {
    for i in 0..world.soldiers.len() {
        let me = &mut world.soldiers[i];
        let Some(t) = swung_for(me).filter(|_| me.alive) else { continue };
        // A hand on the magazine cannot swing.
        let gun = if me.using_secondary { &mut me.secondary } else { &mut me.weapon };
        gun.reload_left = 0.0;
        let me = &world.soldiers[i];
        let b = blow(me);
        if !(b.lands..b.lands + DT).contains(&(t + 1e-4)) {
            continue;
        }
        let (dir, chest) = (me.facing, me.pos + Vec2::Y * 26.0);
        // Enemies are tested where the attacker saw them.
        let past = world.tick.checked_sub(me.view_delay_ticks as u64).and_then(|tick| world.history.iter().rev().find(|(t, _)| *t == tick));
        let seen = |s: &Soldier| past.and_then(|(_, poses)| poses.iter().find(|p| p.id == s.id)).map_or(s.pos, |p| p.pos);
        let hit = world
            .soldiers
            .iter()
            .enumerate()
            .filter(|(_, s)| s.alive && s.team != me.team)
            .map(|(k, s)| (k, seen(s) - me.pos))
            .filter(|(_, d)| (-8.0..b.reach).contains(&(d.x * dir)) && d.y.abs() < LEVEL)
            .min_by(|a, b| a.1.x.abs().total_cmp(&b.1.x.abs()));
        let Some((k, _)) = hit else { continue };
        let victim = &world.soldiers[k];
        let at = victim.pos + Vec2::new(-dir * 5.0, victim.height() * 0.78);
        if !world.map.line_of_sight(chest, at) {
            continue;
        }
        let faces = victim.facing == -dir;
        let guards = faces && swung_for(victim).is_some_and(|t| (GUARD_FROM..blow(victim).lands + GUARD_AFTER).contains(&t));
        if guards {
            let me = &mut world.soldiers[i];
            (me.stagger, me.vel) = (OPEN, Vec2::new(-dir * 200.0, 0.0));
            world.events.push(Event::Clashed { pos: chest.lerp(at, 0.6) + Vec2::Y * 4.0 });
            continue;
        }
        land(world, i, k, &b, at, dir, !faces);
    }
}

fn land(world: &mut World, i: usize, k: usize, b: &Blow, at: Vec2, dir: f32, behind: bool) {
    let by = world.soldiers[i].id;
    let damage = b.damage * if behind { BEHIND } else { 1.0 };
    let knife = b.cause == Cause::Knife;
    let s = &mut world.soldiers[k];
    let victim = s.id;
    s.health -= damage;
    s.stagger = b.stagger;
    s.vel = Vec2::new(dir * b.push, if s.grounded { 0.0 } else { s.vel.y });
    // The blow knocks a climber off the wall, and hands off a magazine or a grenade.
    (s.climb, s.on_ladder, s.on_stairs, s.swing_left, s.slide_left, s.holding) = (None, false, false, 0.0, 0.0, None);
    s.last_attacker = Some(by);
    if knife {
        s.bleed = crate::combat::BLEED_SECONDS;
    }
    let zone = if knife || behind { HitZone::Torso } else { HitZone::Head };
    let dead = s.health <= 0.0;
    world.events.push(Event::Struck { by, victim, pos: at, dir, knife });
    world.events.push(Event::Hit { victim, attacker: by, pos: at, dir: Vec2::X * dir, zone, damage });
    if dead {
        crate::combat::kill(world, k, Some(by), None, Some(zone), Some(b.cause), Vec2::new(dir * b.push, 40.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Input, Map, Team, WeaponKind, WeaponState};

    /// A red with a rifle and a blue with a rifle, face to face in reach of each other.
    fn face_off() -> World {
        let mut w = World::new(1);
        w.map = Map::flat(w.map.width, 0.0);
        w.freeze_left = 0.0;
        for (x, team) in [(500.0, Team::Red), (535.0, Team::Blue)] {
            let id = w.add_player("", false);
            let s = w.soldier_mut(id).unwrap();
            (s.alive, s.new_joiner, s.grounded, s.team, s.health) = (true, false, true, team, crate::MAX_HEALTH);
            (s.pos, s.weapon, s.using_secondary) = (Vec2::new(x, 0.0), WeaponState::new(WeaponKind::Rifle), false);
        }
        w
    }

    /// Both hold their aim on the other. Blue swings at `answer` seconds, if at all.
    fn fight(w: &mut World, answer: Option<f32>) {
        for t in 0..60 {
            let now = t as f32 * DT;
            let (a, b) = (w.soldiers[0].pos, w.soldiers[1].pos);
            w.soldiers[0].input = Input { aim: b + Vec2::Y * 30.0, melee: t < 5, ..Default::default() };
            w.soldiers[1].input = Input { aim: a + Vec2::Y * 30.0, melee: answer.is_some_and(|at| (at..at + 0.1).contains(&now)), ..Default::default() };
            crate::movement::step(w);
            step(w);
            for s in &mut w.soldiers {
                s.prev_input = s.input;
            }
        }
    }

    #[test]
    fn a_butt_hits_hard_and_a_swing_in_time_knocks_it_aside() {
        let mut w = face_off();
        fight(&mut w, None);
        assert_eq!(w.soldiers[1].health, crate::MAX_HEALTH - 80.0);

        let mut w = face_off();
        fight(&mut w, Some(0.2));
        assert_eq!(w.soldiers[1].health, crate::MAX_HEALTH, "the guard holds");
        assert!(w.soldiers[0].stagger > 0.0 || w.soldiers[0].health < crate::MAX_HEALTH, "the attacker is open");
    }
}

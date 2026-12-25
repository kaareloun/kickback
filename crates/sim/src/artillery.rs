use glam::Vec2;

use crate::{DT, Event, PlayerId, World, map::TerrainHit};

/// Seconds between two strikes of one spectator.
pub const STRIKE_EVERY: f32 = 60.0;
/// A new spectator waits this long for the first strike, so leaving and coming back gives no free one.
pub const FIRST_STRIKE: f32 = 60.0;
/// Seconds from the call to the hit. The marker, the far guns and the whistle give soldiers time to run.
pub const FALL_SECONDS: f32 = 6.0;
/// Seconds a shell flies from the guns far behind the lines. Their thump is heard this long before it lands.
pub const FLIGHT_SECONDS: f32 = 4.5;
const SHELL_VX: f32 = 900.0;
const SHELL_GRAVITY: f32 = 300.0;
/// The shell leaves the guns at ground height `FLIGHT_SECONDS` before it lands.
const SHELL_VY: f32 = 0.5 * SHELL_GRAVITY * FLIGHT_SECONDS;
/// A strike is a barrage: this many shells over this many units each side of the call, one after another.
pub(crate) const SHELLS: usize = 8;
const SPREAD: f32 = 320.0;
const SHELL_GAP: f32 = 0.35;
/// One shell kills within about half this and hurts out to all of it.
pub const RADIUS: f32 = 300.0;
const DAMAGE: f32 = 300.0;
const CRATER: f32 = 150.0;
const POWER: f32 = 3000.0;
/// Share of the damage that gets through a roof or wall between the shell and a soldier.
const SHELTER: f32 = 0.35;

/// Seconds between two stray shells, at least and at most. A gun far off keeps shelling the houses near the front.
const STRAY_EVERY: (f32, f32) = (32.0, 60.0);
pub(crate) const FIRST_STRAY: f32 = 30.0;
/// Nobody is this close to the spot when the shell leaves the gun, and somebody is near enough to see it.
const STRAY_CLEAR: f32 = 380.0;
const STRAY_SEEN: f32 = 1500.0;
/// A stray shell is smaller than one of a barrage. It opens a wall, and what stood on that wall follows.
pub const STRAY_RADIUS: f32 = 190.0;
const STRAY_DAMAGE: f32 = 170.0;
const STRAY_CRATER: f32 = 92.0;

/// A player who watches the fight and calls in artillery.
#[derive(Clone, Debug)]
pub struct Spectator {
    pub id: PlayerId,
    pub name: String,
    /// Seconds until the next strike may be called.
    pub strike_in: f32,
}

/// A shell on its way down.
#[derive(Clone, Debug, PartialEq)]
pub struct Strike {
    pub pos: Vec2,
    /// Seconds until it hits.
    pub left: f32,
    /// Who called it. Nobody called a stray shell. Not sent to clients.
    pub caller: Option<PlayerId>,
}

impl World {
    pub fn add_spectator(&mut self, name: &str) -> PlayerId {
        let id = self.next_id;
        self.next_id += 1;
        self.spectators.push(Spectator { id, name: name.to_string(), strike_in: FIRST_STRIKE });
        id
    }

    pub fn spectator(&self, id: PlayerId) -> Option<&Spectator> {
        self.spectators.iter().find(|s| s.id == id)
    }
}

/// Calls a strike on the first roof or ground under `x`. A spectator waits between strikes, a living soldier
/// pays `rules::STRIKE_COST` spree points. False when the caller may not call one now.
pub fn call(world: &mut World, id: PlayerId, x: f32) -> bool {
    if let Some(s) = world.spectators.iter_mut().find(|s| s.id == id) {
        if s.strike_in > 0.0 {
            return false;
        }
        s.strike_in = STRIKE_EVERY;
    } else {
        let Some(s) = world.soldiers.iter_mut().find(|s| s.id == id && s.alive && s.spree >= crate::rules::STRIKE_COST) else {
            return false;
        };
        s.spree -= crate::rules::STRIKE_COST;
    }
    let center = x.clamp(0.0, world.map.width);
    for k in 0..SHELLS {
        let x = (center + (world.rng.f32() * 2.0 - 1.0) * SPREAD).clamp(0.0, world.map.width);
        let ground = Vec2::new(x, world.map.ground_height(x));
        let pos = world.map.floor_ray(ground + Vec2::Y * 10000.0, ground - Vec2::Y * 10.0).map_or(ground, |h| h.point);
        world.strikes.push(Strike { pos, left: FALL_SECONDS + k as f32 * SHELL_GAP * (0.6 + 0.8 * world.rng.f32()), caller: Some(id) });
    }
    let ground = Vec2::new(center, world.map.ground_height(center));
    world.events.push(Event::StrikeCalled { pos: ground });
    true
}

/// Where a shell is `left` seconds before it lands at `pos`, and its velocity. It comes in on a high arc
/// from the nearer map edge. Only drawn; the hit is decided by `Strike::left`.
pub fn shell_flight(map_width: f32, pos: Vec2, left: f32) -> (Vec2, Vec2) {
    let from = if pos.x < map_width * 0.5 { -1.0 } else { 1.0 };
    let vx = -from * SHELL_VX;
    let at = Vec2::new(pos.x - vx * left, pos.y + SHELL_VY * left - 0.5 * SHELL_GRAVITY * left * left);
    (at, Vec2::new(vx, -SHELL_VY + SHELL_GRAVITY * left))
}

/// Sends a shell at a house or a chimney near the fight that has nobody close to it.
fn stray(world: &mut World) {
    if world.freeze_left > 0.0 || world.round_over_in > 0.0 {
        return;
    }
    world.stray_in -= DT;
    if world.stray_in > 0.0 {
        return;
    }
    world.stray_in = STRAY_EVERY.0 + (STRAY_EVERY.1 - STRAY_EVERY.0) * world.rng.f32();
    let map = &world.map;
    let men = || world.soldiers.iter().filter(|s| s.alive);
    let player = men().any(|s| !s.is_bot);
    let fits = |p: Vec2| {
        let seen = men().filter(|s| s.is_bot != player).any(|s| s.pos.distance(p) < STRAY_SEEN);
        seen && men().all(|s| s.pos.distance(p) > STRAY_CLEAR)
    };
    // It flies in from the nearer end of the map, so it meets the outer wall on that side.
    let walls = map.structure.rooms.iter().filter(|r| r.stands()).filter_map(|r| {
        let left = r.min.x < map.width * 0.5;
        let outer = if left { r.bay == 0 } else { r.bay + 1 == map.buildings[r.building as usize].bays };
        outer.then(|| Vec2::new(if left { r.min.x - 8.0 } else { r.max.x + 8.0 }, r.min.y + (r.max.y - r.min.y) * 0.45))
    });
    let stacks = map.structure.stacks.iter().filter(|s| s.room.is_none() && s.stage == crate::collapse::Stage::Standing).map(|s| s.foot + Vec2::Y * 50.0);
    let targets: Vec<Vec2> = walls.chain(stacks).filter(|&p| fits(p)).collect();
    if let Some(&pos) = world.rng.choice(&targets) {
        world.strikes.push(Strike { pos, left: FALL_SECONDS, caller: None });
    }
}

pub fn step(world: &mut World) {
    stray(world);
    for s in &mut world.spectators {
        s.strike_in = (s.strike_in - DT).max(0.0);
    }
    for s in &mut world.strikes {
        s.left -= DT;
    }
    let (done, live): (Vec<Strike>, Vec<Strike>) = std::mem::take(&mut world.strikes).into_iter().partition(|s| s.left <= 0.0);
    world.strikes = live;
    for s in done {
        land(world, s.pos, s.caller);
    }
}

/// Hurts both teams. A roof or wall in between takes most of it. The caller gets the kills of enemies.
fn land(world: &mut World, pos: Vec2, caller: Option<PlayerId>) {
    let caller_team = caller.and_then(|id| world.soldier(id)).map(|s| s.team);
    let (reach, damage, crater) = if caller.is_some() { (RADIUS, DAMAGE, CRATER) } else { (STRAY_RADIUS, STRAY_DAMAGE, STRAY_CRATER) };
    if caller.is_some() {
        world.events.push(Event::StrikeLanded { pos });
    }
    world.events.push(Event::Explosion { owner: 0, pos });
    for i in 0..world.soldiers.len() {
        let s = &world.soldiers[i];
        let center = s.pos + Vec2::new(0.0, s.height() * 0.5);
        let near = 1.0 - center.distance(pos) / reach;
        if !s.alive || near <= 0.0 {
            continue;
        }
        let shelter = if world.map.line_of_sight(pos, center) { 1.0 } else { SHELTER };
        let s = &mut world.soldiers[i];
        s.health -= damage * near * shelter;
        if s.health <= 0.0 {
            // A spectator has no team, so every kill is theirs.
            let killer = caller.filter(|_| caller_team != Some(s.team));
            crate::combat::kill(world, i, killer, None, None, Some(crate::Cause::Artillery), ((center - pos).normalize_or(Vec2::Y) + Vec2::Y * 0.5) * 1700.0 * near);
        }
    }
    // It breaks what is near the hit: a shell on a roof takes the top floor, not the whole house.
    world.map.hit(&[TerrainHit { pos, radius: crater, power: POWER }]);
    crate::collapse::follow(world, caller);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spectator_calls_one_barrage_per_wait_and_it_kills_both_teams_near_it() {
        let mut w = World::new(9);
        let (a, b) = (w.add_player("a", false), w.add_player("b", false));
        let eye = w.add_spectator("eye");
        w.step();
        let x = w.map.fobs[2].x;
        assert!(!call(&mut w, eye, x), "the first strike waits");
        w.spectators[0].strike_in = 0.0;
        for (id, dx) in [(a, -100.0), (b, 100.0)] {
            let pos = Vec2::new(x + dx, w.map.ground_height(x + dx) + 1.0);
            let s = w.soldier_mut(id).unwrap();
            (s.alive, s.health, s.pos) = (true, crate::MAX_HEALTH, pos);
        }
        assert!(call(&mut w, eye, x));
        assert_eq!(w.strikes.len(), SHELLS);
        assert!(!call(&mut w, eye, x), "one strike per wait");
        let mut credited = 0;
        for _ in 0..((FALL_SECONDS + SHELLS as f32 * SHELL_GAP * 1.4) / DT) as usize + 2 {
            w.step();
            credited += w.events.iter().filter(|e| matches!(e, Event::Killed { killer: Some(k), .. } if *k == eye)).count();
        }
        assert!(w.strikes.is_empty());
        assert!(!w.soldier(a).unwrap().alive && !w.soldier(b).unwrap().alive);
        assert_eq!(credited, 2, "the spectator gets both kills");
        assert!(w.spectator(eye).unwrap().strike_in > STRIKE_EVERY - 10.0);
    }

    #[test]
    fn a_shell_on_a_roof_hurts_who_shelters_under_it_but_kills_who_stands_in_the_open() {
        let mut w = World::new(7);
        let tall = (0..w.map.buildings.len()).max_by(|&a, &b| w.map.buildings[a].backdrop.1.y.total_cmp(&w.map.buildings[b].backdrop.1.y)).unwrap();
        let (min, max) = w.map.buildings[tall].backdrop;
        let mid = (min.x + max.x) * 0.5;
        let roof = w.map.platforms.iter().filter(|p| p.building == Some(tall as u16)).map(|p| p.bounds()).filter(|b| b.1.y > max.y);
        let roof = roof.min_by(|a, b| ((a.0.x + a.1.x) * 0.5 - mid).abs().total_cmp(&((b.0.x + b.1.x) * 0.5 - mid).abs())).unwrap();
        let roof = Vec2::new((roof.0.x + roof.1.x) * 0.5, roof.1.y);
        let (inside, outside) = (w.add_player("in", false), w.add_player("out", false));
        for (id, dy) in [(inside, -100.0), (outside, 100.0)] {
            let s = w.soldier_mut(id).unwrap();
            s.alive = true;
            s.health = crate::MAX_HEALTH;
            s.pos = roof + Vec2::new(0.0, dy - s.height() * 0.5);
        }
        let eye = w.add_spectator("eye");
        land(&mut w, roof, Some(eye));
        let s = w.soldier(inside).unwrap();
        assert!(s.alive && s.health < crate::MAX_HEALTH, "under the roof: {}", s.health);
        assert!(!w.soldier(outside).unwrap().alive);
        assert!(w.map.structure.rooms.iter().any(|r| r.building == tall as u16 && !r.stands() || r.stage == crate::collapse::Stage::Sagging), "the top floor gives way");
    }
}

use glam::Vec2;

use crate::{DT, Event, PlayerId, World, map::TerrainHit};

/// Seconds between two strikes of one spectator.
pub const STRIKE_EVERY: f32 = 600.0;
/// A new spectator waits this long for the first strike, so leaving and coming back gives no free one.
pub const FIRST_STRIKE: f32 = 60.0;
/// Seconds from the call to the hit. The marker and the whistle give soldiers time to run.
pub const FALL_SECONDS: f32 = 4.0;
pub const RADIUS: f32 = 1000.0;
const DAMAGE: f32 = 900.0;
const CRATER: f32 = 240.0;
const POWER: f32 = 5000.0;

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
    let x = x.clamp(0.0, world.map.width);
    let ground = Vec2::new(x, world.map.ground_height(x));
    let pos = world.map.raycast(ground + Vec2::Y * 10000.0, ground - Vec2::Y * 10.0).map_or(ground, |h| h.point);
    world.strikes.push(Strike { pos, left: FALL_SECONDS });
    world.events.push(Event::StrikeCalled { pos });
    true
}

pub fn step(world: &mut World) {
    for s in &mut world.spectators {
        s.strike_in = (s.strike_in - DT).max(0.0);
    }
    for s in &mut world.strikes {
        s.left -= DT;
    }
    let (done, live): (Vec<Strike>, Vec<Strike>) = std::mem::take(&mut world.strikes).into_iter().partition(|s| s.left <= 0.0);
    world.strikes = live;
    for s in done {
        land(world, s.pos);
    }
}

/// Hurts both teams, through walls. Nobody gets the kills.
fn land(world: &mut World, pos: Vec2) {
    world.events.push(Event::StrikeLanded { pos });
    world.events.push(Event::Explosion { owner: 0, pos });
    for i in 0..world.soldiers.len() {
        let s = &mut world.soldiers[i];
        let center = s.pos + Vec2::new(0.0, s.height() * 0.5);
        let near = 1.0 - center.distance(pos) / RADIUS;
        if !s.alive || near <= 0.0 {
            continue;
        }
        s.health -= DAMAGE * near;
        if s.health <= 0.0 {
            crate::combat::kill(world, i, None, None, None, ((center - pos).normalize_or(Vec2::Y) + Vec2::Y * 0.5) * 1700.0 * near);
        }
    }
    // The shock wave runs out along the ground and brings down every house it reaches.
    // The ring hits sit above the ground, so they wreck walls without digging more crater.
    let mut hits = vec![TerrainHit { pos, radius: CRATER, power: POWER }];
    for k in 1..=4 {
        for side in [-1.0, 1.0] {
            let x = pos.x + side * k as f32 * 160.0;
            hits.push(TerrainHit { pos: Vec2::new(x, world.map.ground_height(x) + 50.0), radius: 110.0, power: POWER });
        }
    }
    world.map.hit(&hits);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spectator_calls_one_strike_per_wait_and_it_kills_both_teams_near_it() {
        let mut w = World::new(7);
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
        assert!(!call(&mut w, eye, x), "one strike per wait");
        for _ in 0..(FALL_SECONDS / DT) as usize + 2 {
            w.step();
        }
        assert!(w.strikes.is_empty());
        assert!(!w.soldier(a).unwrap().alive && !w.soldier(b).unwrap().alive);
        assert!(w.spectator(eye).unwrap().strike_in > STRIKE_EVERY - 10.0);
    }

    #[test]
    fn a_strike_on_the_roof_of_the_tallest_house_brings_it_all_down() {
        let mut w = World::new(7);
        let tall = (0..w.map.buildings.len()).max_by(|&a, &b| w.map.buildings[a].backdrop.1.y.total_cmp(&w.map.buildings[b].backdrop.1.y)).unwrap();
        let x = w.map.buildings[tall].middle;
        let pos = w.map.raycast(Vec2::new(x, 10000.0), Vec2::new(x, 0.0)).unwrap().point;
        land(&mut w, pos);
        assert!(w.map.platforms.iter().all(|p| p.building != Some(tall as u16)), "no block of the house still stands");
    }
}

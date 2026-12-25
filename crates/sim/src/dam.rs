//! The dam over the power station. Late in the round its wall cracks and the valley fills with water.

use crate::map::Map;
use crate::place::Place;
use crate::rules::ROUND_POINTS;
use crate::{DT, World};

/// The wall cracks with this much of the round left, or when a team has this share of the points it needs.
const CRACK_AT: f32 = 165.0;
const CRACK_POINTS: f32 = 0.62;
/// Seconds from the first crack to the water.
pub const POUR: f32 = 14.0;
/// How fast the wave runs from the foot of the wall to both sides.
const WAVE: f32 = 380.0;
const CREST: f32 = 30.0;
const CREST_WIDTH: f32 = 230.0;
/// Depth on the valley floor behind the wave, and at last. The last is over a head.
const WAIST: f32 = 27.0;
const DEEP: f32 = 66.0;
/// Seconds after the wave when the water starts to rise again, and how long that takes.
const PAUSE: f32 = 26.0;
const RISE: f32 = 50.0;
/// Speed of a soldier the wave takes along.
const SWEEP: f32 = 250.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dam {
    /// Seconds since the wall cracked.
    pub burst: Option<f32>,
}

impl Dam {
    /// How far the wave is from the centre.
    pub fn front(&self) -> Option<f32> {
        self.burst.filter(|&t| t > POUR).map(|t| (t - POUR) * WAVE)
    }

    /// Water over the valley floor behind the wave.
    pub fn depth(&self) -> f32 {
        let t = self.burst.map_or(0.0, |t| t - POUR);
        if t <= 0.0 {
            return 0.0;
        }
        WAIST * (t / 4.0).min(1.0) + (DEEP - WAIST) * ((t - PAUSE) / RISE).clamp(0.0, 1.0)
    }

    /// The depth the valley floor gets in the end, once the wall is cracked.
    pub fn ends_at(&self) -> Option<f32> {
        self.burst.map(|_| DEEP)
    }

    /// Water over the valley floor at this distance from the centre.
    fn depth_at(&self, off: f32) -> f32 {
        let Some(behind) = self.front().map(|f| f - off.abs()).filter(|&b| b > 0.0) else { return 0.0 };
        let crest = (1.0 - behind / CREST_WIDTH).max(0.0) * (behind / 30.0).min(1.0);
        self.depth() * (behind / 60.0).min(1.0) + CREST * crest
    }
}

pub(crate) fn of(map: &Map) -> Option<Dam> {
    (Place::of(map.seed) == Place::Dam).then(Dam::default)
}

/// The valley floor before any blast.
pub fn valley_floor(map: &Map) -> f32 {
    map.fobs[2].y
}

/// Lets the water run on. Also runs on clients.
pub fn advance(world: &mut World, dt: f32) {
    let World { dam: Some(dam), map, water, .. } = world else { return };
    let Some(t) = &mut dam.burst else { return };
    *t += dt;
    if dam.front().is_none() {
        return;
    }
    let (floor, mid) = (valley_floor(map), map.width * 0.5);
    for (i, d) in water.iter_mut().enumerate() {
        let depth = dam.depth_at(i as f32 * map.ground_step - mid);
        let level = floor + depth - map.ground[i];
        if depth > 0.0 && level > 0.0 {
            *d = level;
        }
    }
}

pub fn step(world: &mut World) {
    let Some(dam) = world.dam else { return };
    if world.freeze_left > 0.0 || world.round_over_in > 0.0 {
        return;
    }
    let points = world.round_points[0].max(world.round_points[1]);
    if dam.burst.is_none() && (world.round_left < CRACK_AT || points > ROUND_POINTS * CRACK_POINTS) {
        world.dam = Some(Dam { burst: Some(0.0) });
    }
    advance(world, DT);
    let Some(front) = dam.front() else { return };
    let (floor, mid) = (valley_floor(&world.map), world.map.width * 0.5);
    for s in world.soldiers.iter_mut().filter(|s| s.alive && s.mount.is_none()) {
        let off = s.pos.x - mid;
        if (0.0..120.0).contains(&(front - off.abs())) && s.pos.y < floor + WAIST {
            s.vel.x = off.signum() * SWEEP;
            s.stagger = s.stagger.max(0.3);
        }
    }
}

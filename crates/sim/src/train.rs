//! The armoured train of the rail yard. Where it is depends only on the round clock, so clients run the same code
//! between two snapshots and riders stay on their feet.

use glam::Vec2;

use crate::decks::{Deck, DeckKind, Mover};
use crate::map::Map;
use crate::{Cause, DT, Event, World};

/// Seconds into the round when the first train sets off, and from one train to the next.
const FIRST: f32 = 38.0;
const CYCLE: f32 = 94.0;
/// The lamps and the bell start this long before a train sets off.
pub const WARNING: f32 = 9.0;
/// It starts and ends this far from the centre, inside the hill.
const START: f32 = 3650.0;
const SPEED: f32 = 330.0;
const BRAKE: f32 = 70.0;
const PULL: f32 = 60.0;
pub const HALT: f32 = 22.0;
pub const CARS: usize = 5;
/// From the middle of one car to the next.
pub const PITCH: f32 = 294.0;
const HALF: f32 = PITCH * 0.5;
/// Middle of the train to its nose.
pub const NOSE: f32 = PITCH * CARS as f32 * 0.5;
/// Feet on a wagon floor are this high over the rail.
pub const FLOOR: f32 = 34.0;
/// The rail over the yard.
pub const RAIL: f32 = 490.0;
/// A car this far from the centre is deep enough in the hill to put it on the track unseen.
const HIDDEN: f32 = 2950.0;
/// Where the gun stands on each gun wagon, from the middle of the car toward the end of the train.
pub const GUN_X: f32 = 74.0;
const DEADLY: f32 = 110.0;
/// Length of a trestle bay.
const BAY: f32 = 236.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CarKind {
    Gun,
    Troop,
    Loco,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Train {
    /// Seconds of the round, without the freeze.
    pub clock: f32,
    /// The clock when the nose ran over the edge of a gap. That train stays there for the rest of the round.
    pub wreck: Option<f32>,
}

/// One pass of the train at a moment.
#[derive(Clone, Copy, Debug)]
pub struct Ride {
    /// The middle of the train.
    pub x: f32,
    /// Speed along its way.
    pub speed: f32,
    /// 1 to the right, -1 to the left.
    pub dir: f32,
    /// Seconds since it set off.
    pub time: f32,
    /// How far the first car went over the edge, 0..1.
    pub fallen: f32,
}

const ROLL: f32 = (START - SPEED * SPEED / (2.0 * BRAKE)) / SPEED;
const STOP: f32 = ROLL + SPEED / BRAKE;
const GO: f32 = STOP + HALT;
const FAST: f32 = GO + SPEED / PULL;
const GONE: f32 = FAST + (START - SPEED * SPEED / (2.0 * PULL)) / SPEED;

/// Distance along the way from the centre, and the speed, `t` seconds after it set off.
fn motion(t: f32) -> (f32, f32) {
    if t < ROLL {
        (t * SPEED - START, SPEED)
    } else if t < STOP {
        let left = STOP - t;
        (-0.5 * BRAKE * left * left, BRAKE * left)
    } else if t < GO {
        (0.0, 0.0)
    } else if t < FAST {
        let on = t - GO;
        (0.5 * PULL * on * on, PULL * on)
    } else {
        (SPEED * SPEED / (2.0 * PULL) + (t - FAST) * SPEED, SPEED)
    }
}

impl Train {
    /// The last train that set off by `clock`: when, and which way it goes.
    fn last(clock: f32) -> Option<(f32, f32)> {
        let k = ((clock - FIRST) / CYCLE).floor();
        (k >= 0.0).then_some((FIRST + k * CYCLE, if k % 2.0 == 0.0 { 1.0 } else { -1.0 }))
    }

    pub fn ride(&self) -> Option<Ride> {
        let at = self.wreck.unwrap_or(self.clock);
        let (start, dir) = Train::last(at)?;
        let time = at - start;
        if time > GONE {
            return None;
        }
        let (along, speed) = motion(time);
        let Some(wreck) = self.wreck else { return Some(Ride { x: along * dir, speed, dir, time, fallen: 0.0 }) };
        // The first car goes over the edge and the ones behind it grind to a stop.
        let v = speed.max(150.0);
        let t = ((self.clock - wreck) * v / (2.0 * PITCH)).clamp(0.0, 1.0);
        let slid = 1.0 - (1.0 - t) * (1.0 - t);
        Some(Ride { x: (along + slid * PITCH) * dir, speed: v * (1.0 - t), dir, time, fallen: slid })
    }

    /// The next train: seconds until it sets off and its way. None after a wreck.
    pub fn next(&self) -> Option<(f32, f32)> {
        if self.wreck.is_some() {
            return None;
        }
        let k = ((self.clock - FIRST) / CYCLE).ceil().max(0.0);
        Some((FIRST + k * CYCLE - self.clock, if k % 2.0 == 0.0 { 1.0 } else { -1.0 }))
    }

    /// Seconds until the train that stands at the centre leaves.
    pub fn leaves_in(&self) -> Option<f32> {
        let r = self.ride().filter(|_| self.wreck.is_none())?;
        (r.time > STOP && r.time < GO).then_some(GO - r.time)
    }

    /// The train comes down the track at `x` soon.
    pub fn threatens(&self, map: &Map, x: f32) -> bool {
        let mid = map.width * 0.5;
        match self.ride() {
            Some(r) => r.speed > DEADLY * 0.5 && ((x - mid - r.x) * r.dir - NOSE + 20.0) < 1300.0 && (x - mid - r.x) * r.dir > NOSE - 20.0,
            None => self.next().is_some_and(|(t, _)| t < 5.0),
        }
    }

    /// Lamps are red and bells ring: a train is about to come or is on the track.
    pub fn warns(&self) -> bool {
        self.wreck.is_none() && (self.ride().is_some() || self.next().is_some_and(|(t, _)| t < WARNING))
    }
}

pub fn kind(car: usize) -> CarKind {
    match car {
        0 | 4 => CarKind::Gun,
        2 => CarKind::Loco,
        _ => CarKind::Troop,
    }
}

/// The solid parts of a car in its own space, counter-clockwise. `out` is the side of the train end it is at.
pub fn shapes(kind: CarKind, out: f32) -> Vec<Vec<Vec2>> {
    let v = |pts: &[(f32, f32)]| -> Vec<Vec2> {
        let mut pts: Vec<Vec2> = pts.iter().map(|&(x, y)| Vec2::new(x * out, y)).collect();
        if out < 0.0 {
            pts.reverse();
        }
        pts
    };
    let frame = v(&[(-HALF, 4.0), (HALF, 4.0), (HALF, FLOOR), (-HALF, FLOOR)]);
    match kind {
        CarKind::Gun => vec![
            frame,
            v(&[(HALF, 4.0), (HALF + 18.0, 4.0), (HALF + 18.0, 17.0), (HALF, 17.0)]),
            v(&[(116.0, FLOOR), (128.0, FLOOR), (124.0, 62.0), (116.0, 62.0)]),
            v(&[(-66.0, FLOOR), (-22.0, FLOOR), (-22.0, 66.0), (-66.0, 66.0)]),
        ],
        CarKind::Troop => vec![frame, v(&[(-137.0, 136.0), (137.0, 136.0), (131.0, 148.0), (-131.0, 148.0)]), v(&[(-7.0, FLOOR), (7.0, FLOOR), (7.0, 64.0), (-7.0, 64.0)])],
        CarKind::Loco => vec![
            frame,
            v(&[(-112.0, FLOOR), (112.0, FLOOR), (112.0, 84.0), (100.0, 98.0), (-100.0, 98.0), (-112.0, 84.0)]),
            v(&[(-44.0, 98.0), (44.0, 98.0), (38.0, 128.0), (-38.0, 128.0)]),
        ],
    }
}

/// The trestle from hill to hill, the open track and the cars, still out of sight.
pub(crate) fn build(map: &mut Map) {
    let mid = map.width * 0.5;
    let from_centre = |low: f32| (0..).map(|i| mid - i as f32 * 10.0).find(|&x| map.ground_height(x) > low).unwrap();
    let (portal, end) = (from_centre(RAIL - 4.0), from_centre(RAIL - 34.0));
    let n = ((mid - end) * 2.0 / BAY).round();
    let bay = (mid - end) * 2.0 / n;
    map.decks = (0..n as usize).map(|i| Deck::new(end + i as f32 * bay, end + (i + 1) as f32 * bay, RAIL, DeckKind::Trestle)).collect();
    map.track = Some((portal, map.width - portal));
    map.movers = (0..CARS).map(|c| Mover::new(&shapes(kind(c), if c < CARS / 2 { -1.0 } else { 1.0 }))).collect();
}

/// The spot of the gun on the first or the last car.
pub fn gun_at(map: &Map, car: usize) -> Option<Vec2> {
    let m = map.movers.get(car).filter(|m| m.on)?;
    let p = m.world(Vec2::new(if car == 0 { -GUN_X } else { GUN_X }, FLOOR));
    map.on_track(p.x).then_some(p)
}

/// The end of the nearest gap in front of a train whose nose is at `nose`.
fn gap_ahead(map: &Map, nose: f32, dir: f32) -> Option<f32> {
    map.decks.iter().filter(|d| d.down).map(|d| if dir > 0.0 { d.a } else { d.b }).find(|&edge| (nose - edge) * dir >= 0.0 && (nose - edge) * dir < 60.0)
}

/// Puts the cars where the clock says and takes everybody on board along. Also runs on clients.
pub fn advance(world: &mut World, dt: f32) {
    let World { train: Some(train), map, soldiers, drops, grenades, .. } = world else { return };
    let before = train.ride();
    train.clock += dt;
    let ride = train.ride();
    place(map, train);
    let (Some(a), Some(b)) = (before, ride) else { return };
    let by = Vec2::new(b.x - a.x, 0.0);
    if by.x == 0.0 || a.dir != b.dir {
        return;
    }
    let mid = map.width * 0.5 + a.x;
    let aboard = |p: Vec2| (p.x - mid).abs() < NOSE + 16.0 && p.y > RAIL + 12.0 && p.y < RAIL + 250.0 && map.on_track(p.x);
    for s in soldiers.iter_mut().filter(|s| aboard(s.pos)) {
        s.pos += by;
        if let Some(c) = &mut s.climb {
            (c.from, c.edge, c.to) = (c.from + by, c.edge + by, c.to + by);
        }
    }
    for p in drops.iter_mut().map(|d| &mut d.pos).chain(grenades.iter_mut().map(|g| &mut g.pos)).filter(|p| aboard(**p)) {
        *p += by;
    }
    for s in soldiers.iter_mut() {
        if let Some(gun) = s.mount.as_ref().and_then(|m| (m.at as usize).checked_sub(crate::emplacements::COUNT)).and_then(|k| gun_at(map, k * (CARS - 1))) {
            s.pos = gun;
        }
    }
}

/// Where each car is at the moment of `train`, on the rail under its middle, and how far it tips. None out of the map.
pub fn poses(map: &Map, train: &Train) -> [Option<(Vec2, f32)>; CARS] {
    let ride = train.ride();
    let mid = map.width * 0.5;
    std::array::from_fn(|c| {
        let r = ride?;
        let off = (c as f32 - 2.0) * PITCH;
        let x = mid + r.x + off;
        if r.fallen == 0.0 || off * r.dir < PITCH * 1.5 {
            return ((x - mid).abs() < HIDDEN).then_some((Vec2::new(x, RAIL), 0.0));
        }
        // It tips round its back end until its nose is on the ground.
        let back = Vec2::new(x - r.dir * HALF, RAIL);
        let deep = (RAIL - map.ground_height(back.x + r.dir * PITCH * 0.75)) / PITCH;
        let angle = -r.dir * deep.clamp(0.0, 0.95).asin() * r.fallen * r.fallen;
        Some((back + Vec2::from_angle(angle).rotate(Vec2::X * r.dir * HALF), angle))
    })
}

/// Sets the cars for the moment of `train`.
pub fn place(map: &mut Map, train: &Train) {
    let poses = poses(map, train);
    for (m, pose) in map.movers.iter_mut().zip(poses) {
        m.on = pose.is_some();
        if let Some(pose) = pose {
            (m.at, m.angle) = pose;
        }
    }
}

/// Moves the train, runs over whoever stands on the track, and brings down broken bays.
pub fn step(world: &mut World) {
    if world.train.is_none() {
        return;
    }
    let runs = world.freeze_left <= 0.0 && world.round_over_in <= 0.0;
    let fallen = world.train.and_then(|t| t.ride()).map_or(0.0, |r| r.fallen);
    advance(world, if runs { DT } else { 0.0 });
    let train = world.train.expect("checked above");
    let mid = world.map.width * 0.5;
    let ride = train.ride();
    let over = |d: &Deck| ride.is_some_and(|r| d.b > mid + r.x - NOSE && d.a < mid + r.x + NOSE);
    // A broken bay holds on while a train stands on it.
    let falls: Vec<u16> = world.map.decks.iter().enumerate().filter(|(_, d)| d.hp <= 0.0 && !d.down && !over(d)).map(|(i, _)| i as u16).collect();
    for i in falls {
        world.map.hit(&[crate::collapse::Order::Bay(i).hit()]);
    }
    let Some(r) = ride else { return };
    let nose = mid + r.x + r.dir * NOSE;
    if train.wreck.is_none() && gap_ahead(&world.map, nose, r.dir).is_some() {
        world.train = Some(Train { wreck: Some(train.clock), ..train });
    }
    // The boiler blows when the nose hits the ground.
    if fallen < 0.93 && r.fallen >= 0.93 {
        let car = &world.map.movers[if r.dir > 0.0 { CARS - 1 } else { 0 }];
        let pos = car.world(Vec2::new(r.dir * HALF, 20.0));
        world.strikes.push(crate::artillery::Strike { pos, left: 0.0, caller: None });
    }
    for i in 0..world.soldiers.len() {
        let s = &world.soldiers[i];
        if !s.alive {
            continue;
        }
        let ahead = (s.pos.x - nose) * r.dir;
        if r.speed > DEADLY && r.fallen == 0.0 && (-30.0..26.0).contains(&ahead) && s.pos.y > RAIL - 24.0 && s.pos.y < RAIL + 26.0 && world.map.on_track(s.pos.x) {
            world.events.push(Event::Hit { victim: s.id, attacker: s.id, pos: s.pos + Vec2::Y * 24.0, dir: Vec2::X * r.dir, zone: crate::HitZone::Torso, damage: 200.0 });
            crate::combat::kill(world, i, None, None, None, Some(Cause::Train), Vec2::new(r.dir * r.speed * 1.2, 160.0));
        } else if s.mount.as_ref().is_some_and(|m| m.at as usize >= crate::emplacements::COUNT && gun_at(&world.map, (m.at as usize - crate::emplacements::COUNT) * (CARS - 1)).is_none()) {
            crate::emplacements::leave(world, i);
        }
    }
}

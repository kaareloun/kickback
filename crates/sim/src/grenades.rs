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
/// Reaches about 580 units over flat ground, half of the normal view.
const THROW_SPEED: f32 = 760.0;
/// The arm goes back this long before the grenade can leave the hand.
pub const WINDUP_SECONDS: f32 = 0.16;
pub const GRAVITY: f32 = 1000.0;
/// A heavy lump of iron: it thuds down and rolls a little, it does not bounce like a ball.
const BOUNCE: f32 = 0.3;
const BOUNCE_FRICTION: f32 = 0.6;
const ROLL_DECEL: f32 = 600.0;
/// On ice it slides on much further.
const ICE_DECEL: f32 = 120.0;
/// Water slows a grenade and lets it sink slowly.
const WATER_DRAG: f32 = 4.0;
const WATER_SINK: f32 = 0.25;
const HARD_BOUNCE_SPEED: f32 = 150.0;
const REST_SPEED: f32 = 15.0;
const BLAST_RADIUS: f32 = 180.0;
const BLAST_DAMAGE: f32 = 150.0;
const KNOCKBACK: f32 = 700.0;
/// The hole a blast leaves, as a share of its damage radius.
const CRATER_SHARE: f32 = 0.3;
/// Enough to break any crate or building block in reach.
const BLAST_POWER: f32 = 200.0;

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
        let wet = g.weapon.is_none() && crate::water::water_at(&world.map, &world.water, g.pos.x).is_some_and(|l| g.pos.y < l - 1.0);
        if wet {
            world.events.push(Event::Doused { pos: g.pos, kind: g.kind });
            continue;
        }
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

/// What Space throws: the picked grenade, else the first kind the soldier still has.
pub fn next_nade(s: &Soldier) -> Option<GrenadeKind> {
    let have = |k: &GrenadeKind| s.grenades[*k as usize] > 0;
    Some(s.nade).filter(have).or_else(|| GrenadeKind::ALL.into_iter().find(have))
}

/// Space takes a grenade in hand, letting go throws it to the cursor. A tap does both.
/// A press during a climb, a swing or a stumble counts too: the throw waits until the arm is free.
fn throw(world: &mut World) {
    let World { soldiers, map, grenades, events, next_id, .. } = world;
    for s in soldiers.iter_mut() {
        if !s.alive || s.mount.is_some() {
            s.holding = None;
            s.grenade_charge = 0.0;
            continue;
        }
        if s.input.throw && !s.prev_input.throw && s.holding.is_none() {
            s.holding = next_nade(s);
            s.grenade_charge = 0.0;
        }
        let Some(kind) = s.holding else { continue };
        if s.climb.is_some() || s.swing_left > 0.0 || s.stagger > 0.0 {
            continue;
        }
        s.grenade_charge = (s.grenade_charge + DT).min(WINDUP_SECONDS);
        if s.input.throw || s.grenade_charge < WINDUP_SECONDS {
            continue;
        }
        let from = s.shoulder();
        let vel = launch(map, from, s.input.aim);
        s.holding = None;
        s.grenade_charge = 0.0;
        s.grenades[kind as usize] -= 1;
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

/// The throw that goes through `to`: a lob, or a flatter one where a roof is in the way. Out of reach it goes as far that way as it can.
pub fn launch(map: &Map, from: Vec2, to: Vec2) -> Vec2 {
    let d = to - from;
    let far = d.length().max(1.0);
    if GRAVITY * (d.y + far) >= THROW_SPEED * THROW_SPEED {
        return (d / far + Vec2::Y).normalize_or(Vec2::Y) * THROW_SPEED;
    }
    let lob = (2.0 * far / GRAVITY).sqrt();
    let through = |t: f32| d / t + Vec2::Y * GRAVITY * t * 0.5;
    [1.0, 0.75, 0.55]
        .map(|k| lob * k)
        .into_iter()
        .filter(|&t| through(t).length() <= THROW_SPEED)
        .find(|&t| {
            let at = |k: usize| from + through(t) * (t * k as f32 / 10.0) - Vec2::Y * GRAVITY * 0.5 * (t * k as f32 / 10.0).powi(2);
            (0..9).all(|k| map.line_of_sight(at(k), at(k + 1)))
        })
        .map_or(through(lob), through)
}

/// Where a thrown grenade flies, a point each tick, up to what it hits first.
pub fn path(map: &Map, from: Vec2, mut vel: Vec2) -> Vec<Vec2> {
    let mut path = vec![from];
    for _ in 0..(FUSE_SECONDS / DT) as usize {
        let at = path[path.len() - 1];
        vel.y -= GRAVITY * DT;
        let to = at + vel * DT;
        let hit = map.floor_ray(at, to);
        path.push(hit.map_or(to, |h| h.point));
        if hit.is_some() {
            break;
        }
    }
    path
}

/// Bounces off the terrain. Returns the speed into the surface when the hit is hard enough to hear.
fn bounce(pos: &mut Vec2, vel: &mut Vec2, hit: &RayHit, decel: f32) -> Option<f32> {
    let n = hit.normal;
    let into = -vel.dot(n);
    let mut along = *vel + n * into;
    let hard = into > HARD_BOUNCE_SPEED;
    if hard {
        along *= BOUNCE_FRICTION;
    } else {
        along = along.clamp_length_max((along.length() - decel * DT).max(0.0));
    }
    *vel = along + n * into * BOUNCE;
    if vel.length() < REST_SPEED {
        *vel = Vec2::ZERO;
    }
    *pos = hit.point + n * 0.5;
    hard.then_some(into)
}

fn fly(world: &mut World) {
    let World { map, grenades, events, soldiers, water, .. } = world;
    for g in grenades.iter_mut() {
        g.fuse -= DT;
        let blast = g.weapon.and_then(|k| k.stats().blast);
        let wet = crate::water::water_at(map, water, g.pos.x).is_some_and(|l| g.pos.y < l);
        let sink = if wet && blast.is_none() { WATER_SINK } else { 1.0 };
        g.vel.y -= GRAVITY * blast.as_ref().map_or(1.0, |b| b.gravity) * sink * DT;
        if sink < 1.0 {
            g.vel *= (1.0 - WATER_DRAG * DT).max(0.0);
        }
        let to = g.pos + g.vel * DT;
        let ice = crate::water::ice_at(map, water, to.x).filter(|&l| g.pos.y >= l && to.y < l);
        let hit = match (map.floor_ray(g.pos, to), ice) {
            (h, Some(l)) if h.is_none_or(|h| h.point.y < l) => {
                let t = (g.pos.y - l) / (g.pos.y - to.y);
                Some(RayHit { point: Vec2::new(g.pos.x + (to.x - g.pos.x) * t, l), normal: Vec2::Y, t })
            }
            (h, _) => h,
        };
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
        let decel = if ice.is_some() { ICE_DECEL } else { ROLL_DECEL };
        if let Some(speed) = bounce(&mut g.pos, &mut g.vel, &hit, decel) {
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
            crate::combat::kill(world, i, killer, g.weapon, None, g.weapon.is_none().then_some(crate::Cause::Grenade), Vec2::ZERO);
        }
    }
    world.map.hit(&[TerrainHit { pos: g.pos, radius: radius * CRATER_SHARE, power: BLAST_POWER }]);
    crate::collapse::follow(world, Some(g.owner));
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
        w.water = vec![0.0; w.map.ground.len()];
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
    fn a_frag_under_water_throws_water_and_hurts_no_one() {
        let mut w = World::new(1);
        w.map = crate::Map::flat(w.map.width, 0.0);
        let x = (0..20).map(|k| 400.0 + k as f32 * 600.0).find(|&x| !crate::water::frozen(&w.map, x)).unwrap();
        w.water = vec![40.0; w.map.ground.len()];
        let thrower = w.add_player("thrower", false);
        let enemy = w.add_player("enemy", false);
        place(&mut w, thrower, 0.0);
        place(&mut w, enemy, x + 60.0);
        let team = w.soldier(thrower).unwrap().team;
        w.grenades.push(Grenade { id: 99, owner: thrower, team, pos: Vec2::new(x, 5.0), vel: Vec2::ZERO, fuse: 0.05, weapon: None, kind: GrenadeKind::Frag });
        for _ in 0..10 {
            step(&mut w);
        }
        assert_eq!(w.soldier(enemy).unwrap().health, 100.0);
        assert!(w.events.iter().any(|e| matches!(e, Event::Doused { kind: GrenadeKind::Frag, .. })));
    }

    #[test]
    fn a_tap_throws_to_the_cursor_also_from_a_stumble() {
        for (dx, hold, stagger) in [(150.0, 1, 0.0), (-450.0, 40, 0.0), (300.0, 1, 0.3)] {
            let mut w = World::new(1);
            w.map = crate::Map::flat(w.map.width, 0.0);
            let id = w.add_player("a", false);
            place(&mut w, id, 1000.0);
            let s = w.soldier_mut(id).unwrap();
            s.grenades = [0, 1, 0];
            s.stagger = stagger;
            s.input.aim = Vec2::new(1000.0 + dx, 2.0);
            for tick in 0..60 {
                let s = w.soldier_mut(id).unwrap();
                s.stagger = (s.stagger - DT).max(0.0);
                s.prev_input = s.input;
                s.input.throw = tick < hold;
                throw(&mut w);
            }
            assert_eq!(w.grenades.len(), 1);
            let g = &w.grenades[0];
            assert_eq!(g.kind, GrenadeKind::Flash, "Space throws what the soldier has when the pick is used up");
            let land = *path(&w.map, g.pos, g.vel).last().unwrap();
            assert!((land.x - 1000.0 - dx).abs() < 25.0, "{dx}: {land}");
        }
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

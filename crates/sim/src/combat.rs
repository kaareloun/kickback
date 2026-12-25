use glam::Vec2;

use crate::{BODY_RADIUS, Bullet, DT, Event, Grenade, HEAD_RADIUS, HitZone, PRONE_HEIGHT, PlayerId, STAND_HEIGHT, Soldier, WeaponKind, World, map::{Material, TerrainHit}};

const MAX_RECOIL: f32 = 0.3;
const RECOIL_RECOVERY: f32 = 3.0;
pub(crate) const BULLET_GRAVITY: f32 = 350.0;
/// Air slows a bullet by this share each second, so long shots arc down.
pub(crate) const BULLET_DRAG: f32 = 0.3;
/// Seconds a bullet fired at `speed` takes to fly `dist`, slowed by the air. None when it never gets there.
pub(crate) fn flight_time(dist: f32, speed: f32) -> Option<f32> {
    let left = 1.0 - dist * BULLET_DRAG / speed;
    (left > 0.05).then(|| -left.ln() / BULLET_DRAG)
}

/// A bullet chips a hole this big into earth.
const BULLET_DENT: f32 = 4.0;
/// Long enough for a bullet shot straight up to come back down.
const BULLET_LIFE: f32 = 20.0;
pub(crate) const BLEED_SECONDS: f32 = 3.0;
const BLEED_DPS: f32 = 4.0;
const BLEED_EVENT_TICKS: u64 = 9;
/// A hit in the legs makes a soldier limp this long.
const LIMP_SECONDS: f32 = 2.5;
/// Damage left in a bullet that went through a wooden crate.
const THROUGH_WOOD: f32 = 0.5;
/// Launched rounds burst on impact; this only ends ones that fly off the map.
const SHELL_FUSE: f32 = 12.0;
/// The most a shooter's view is rewound, 200 ms.
pub const MAX_VIEW_DELAY_TICKS: u16 = 12;
const HISTORY_TICKS: usize = 15;

/// What a hit test needs of a soldier at one tick.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub id: PlayerId,
    pub pos: Vec2,
    pub height: f32,
    pub facing: f32,
    pub alive: bool,
}

/// Firing, bullets, hits, bleeding and deaths.
pub fn step(world: &mut World) {
    record_history(world);
    fire(world);
    move_bullets(world);
    bleed(world);
    for s in &mut world.soldiers {
        s.pinned = (s.pinned - PIN_FADE * DT).max(0.0);
    }
}

/// Near misses within this of an enemy's head pin the enemy down. Closer ones pin more.
const PIN_REACH: f32 = 90.0;
const PIN_PER_MISS: f32 = 0.2;
const PIN_FADE: f32 = 0.35;
/// A machine gun pins this much more: its job is to keep heads down.
const PIN_MACHINE_GUN: f32 = 2.0;
/// A pinned soldier shoots wider, by up to this much more spread.
const PINNED_SPREAD: f32 = 0.6;
/// Paid to the shooter who pins an enemy down.
pub const SUPPRESS_SCORE: u32 = 1;

/// What the stance, the sights and the movement make of the gun's spread and kick.
pub fn steadiness(s: &Soldier) -> (f32, f32) {
    let kind = s.held().kind;
    let (spread, kick) = if !s.grounded {
        (3.0, 1.5)
    } else if s.prone {
        (0.4, 0.4)
    } else if s.crouching {
        (0.65, 0.65)
    } else {
        (1.0, 1.0)
    };
    // A machine gun is wild until its weight rests on something.
    let (spread, kick) = if kind == WeaponKind::Lmg && s.grounded && (s.prone || s.crouching) { (spread * 0.3, kick * 0.5) } else { (spread, kick) };
    // The sights also take some of the kick.
    let (spread, kick) = if s.aiming { (spread * s.held().stats().aimed, kick * 0.75) } else { (spread, kick) };
    let jolt = match kind {
        WeaponKind::Smg => 0.0,
        WeaponKind::Rifle => 0.4,
        _ => 1.0,
    };
    (spread * (1.0 + jolt * s.vel.length() / 300.0), kick)
}

/// Pins down the living enemies a bullet passes close to on its way from `from` to `to`.
fn near_misses(world: &mut World, b: &Bullet, from: Vec2, to: Vec2) {
    let path = to - from;
    let mut paid = None;
    for s in world.soldiers.iter_mut().filter(|s| s.alive && s.team != b.team) {
        let head = s.head_center();
        let t = ((head - from).dot(path) / path.length_squared().max(1.0)).clamp(0.0, 1.0);
        let d = (from + path * t).distance(head);
        if d >= PIN_REACH {
            continue;
        }
        let before = s.pinned;
        let weight = if b.kind == WeaponKind::Lmg { PIN_MACHINE_GUN } else { 1.0 };
        s.pinned = (s.pinned + PIN_PER_MISS * weight * (1.0 - d / PIN_REACH)).min(2.0);
        if before < 1.0 && s.pinned >= 1.0 {
            // Held above 1 until it fades, so steady fire pays once.
            s.pinned = 2.0;
            paid = Some(s.id);
        }
    }
    if let Some(victim) = paid
        && let Some(by) = world.soldiers.iter_mut().find(|s| s.id == b.owner)
    {
        by.score += SUPPRESS_SCORE;
        world.events.push(Event::Suppressed { by: b.owner, victim });
    }
}

fn record_history(world: &mut World) {
    let mut poses = if world.history.len() >= HISTORY_TICKS { world.history.pop_front().unwrap().1 } else { Vec::new() };
    poses.clear();
    poses.extend(world.soldiers.iter().map(|s| Pose { id: s.id, pos: s.pos, height: s.height(), facing: s.facing, alive: s.alive }));
    world.history.push_back((world.tick, poses));
}

fn fire(world: &mut World) {
    let busy = crate::rules::revivals(world).into_iter().map(|(r, _)| r).collect::<Vec<_>>();
    let World { soldiers, bullets, grenades, events, rng, next_id, .. } = world;
    for s in soldiers.iter_mut() {
        let held = s.input.fire;
        let pressed = held && !s.prev_input.fire;
        if !s.alive {
            continue;
        }
        if s.mount.is_none() && !s.hands_busy() {
            select(s, events);
        }
        let primary = s.weapon.stats();
        let pistol = s.secondary.stats();
        let manned = s.mount.as_ref().map(|m| m.gun.stats());
        // All guns tick, so a primary reload goes on while the pistol is out.
        let mount = s.mount.as_mut().zip(manned.as_ref()).map(|(m, stats)| (&mut m.gun, stats));
        for (w, stats) in [(&mut s.weapon, &primary), (&mut s.secondary, &pistol)].into_iter().chain(mount) {
            if w.cooldown > 0.0 {
                w.cooldown -= DT;
            }
            w.heat = (w.heat - crate::weapons::COOL_RATE * DT).max(0.0);
            w.overheated &= w.heat > crate::weapons::COOLED;
            if w.reload_left > 0.0 && w.kind.shell_fed() {
                w.reload_left = (w.reload_left - DT).max(0.0);
                let full = stats.mag.min(w.ammo + w.spare);
                let put = full.saturating_sub(w.shells_left()).saturating_sub(w.ammo);
                w.ammo += put;
                w.spare -= put;
            } else if w.reload_left > 0.0 {
                w.reload_left -= DT;
                if w.reload_left <= 0.0 {
                    w.reload_left = 0.0;
                    let take = (stats.mag - w.ammo).min(w.spare);
                    w.ammo += take;
                    w.spare -= take;
                }
            }
        }
        let hands_busy = s.hands_busy();
        let (spread_mult, kick_mult) = steadiness(s);
        let muzzle = s.muzzle();
        let dir = s.aim_dir();
        let (w, stats) = match (s.mount.as_mut(), manned.as_ref()) {
            (Some(m), Some(stats)) => (&mut m.gun, stats),
            _ if s.using_secondary => (&mut s.secondary, &pistol),
            _ => (&mut s.weapon, &primary),
        };
        if w.kind.shell_fed() && pressed && w.ammo > 0 {
            w.reload_left = 0.0;
        }
        // Sums of DT leave tiny float remainders; without the margin a shot slips one tick late.
        let ready = w.cooldown <= 1e-4;
        let law = w.kind == WeaponKind::Rocket;
        // The LAW is aimed crouched and held a second before it fires.
        s.law_aim = if law && held && s.crouching && s.holding.is_none() && ready && w.ammo > 0 && w.reload_left <= 0.0 { s.law_aim + DT } else { 0.0 };
        let pulled = if law { s.law_aim >= crate::weapons::LAW_AIM - 1e-4 } else if stats.automatic { held } else { pressed };
        let trigger = !hands_busy && s.holding.is_none() && !busy.contains(&s.id) && pulled;
        let can_fire = w.ammo > 0 && w.reload_left <= 0.0 && !w.overheated;
        if w.kind == WeaponKind::Minigun {
            use crate::weapons::{SPIN_DOWN, SPIN_UP};
            w.spin = if trigger && can_fire { (w.spin + DT / SPIN_UP).min(1.0) } else { (w.spin - DT / SPIN_DOWN).max(0.0) };
        }
        let spun = w.kind != WeaponKind::Minigun || w.spin >= 1.0 - 1e-4;
        let fired = trigger && ready && can_fire && spun;
        if fired {
            w.ammo -= 1;
            w.cooldown += stats.fire_interval;
            w.heat += w.kind.heat_per_shot();
            w.overheated = w.heat >= 1.0;
            let spread = stats.spread * spread_mult * (1.0 + PINNED_SPREAD * s.pinned.min(1.0));
            if let Some(blast) = &stats.blast {
                let jitter = (rng.f32() * 2.0 - 1.0) * spread;
                let (pos, vel) = if w.kind == WeaponKind::Mortar {
                    let from = s.pos + Vec2::Y * 36.0;
                    let gravity = crate::grenades::GRAVITY * blast.gravity;
                    (from, Vec2::from_angle(jitter).rotate(crate::emplacements::mortar_launch(from, s.input.aim, stats.bullet_speed, gravity)))
                } else {
                    (muzzle, Vec2::from_angle(s.aim_angle + jitter) * stats.bullet_speed)
                };
                grenades.push(Grenade { id: *next_id, owner: s.id, team: s.team, pos, vel, fuse: SHELL_FUSE, weapon: Some(w.kind), kind: crate::GrenadeKind::Frag });
                *next_id += 1;
            }
            for _ in 0..stats.pellets * stats.blast.is_none() as u8 {
                let angle = s.aim_angle + (rng.f32() * 2.0 - 1.0) * spread;
                bullets.push(Bullet {
                    id: *next_id,
                    owner: s.id,
                    team: s.team,
                    kind: w.kind,
                    pos: muzzle,
                    vel: Vec2::from_angle(angle) * stats.bullet_speed,
                    damage: stats.damage,
                    life: BULLET_LIFE,
                    view_delay_ticks: s.view_delay_ticks,
                    full_for: stats.range / stats.bullet_speed,
                });
                *next_id += 1;
            }
            events.push(Event::Shot { shooter: s.id, muzzle, dir, weapon: w.kind });
            s.recoil = (s.recoil + stats.kick * kick_mult * (0.7 + 0.6 * rng.f32())).min(MAX_RECOIL);
        } else if ready {
            s.recoil = (s.recoil - RECOIL_RECOVERY * DT).max(0.0);
        }
        if !hands_busy && w.reload_left <= 0.0 && w.spare > 0 && (w.ammo == 0 || (s.input.reload && w.ammo < stats.mag)) {
            w.reload_left = w.reload_seconds();
            events.push(Event::ReloadStarted { id: s.id });
        }
    }
}

/// A high lob that lands near the aim point's x, a little off by `jitter` in -1..1. Ignores height differences.
/// Number keys pick a gun, or the grenade Space throws. Q goes back to the gun from a grenade, else swaps primary and pistol.
fn select(s: &mut Soldier, events: &mut Vec<Event>) {
    let gun = |s: &mut Soldier, secondary: bool, events: &mut Vec<Event>| {
        if s.holding.is_none() && s.using_secondary == secondary {
            return;
        }
        s.holding = None;
        s.using_secondary = secondary;
        let w = if secondary { &mut s.secondary } else { &mut s.weapon };
        w.cooldown = w.cooldown.max(w.kind.draw_seconds());
        events.push(Event::WeaponSwitched { id: s.id, secondary });
    };
    let key = s.input.select;
    if key != 0 && key != s.prev_input.select {
        match key {
            1 if s.has_primary() => gun(s, false, events),
            2 => gun(s, true, events),
            3..=5 => s.nade = crate::GrenadeKind::ALL[key as usize - 3],
            _ => {}
        }
    }
    if s.input.switch_weapon && !s.prev_input.switch_weapon {
        let secondary = if s.holding.is_some() { s.using_secondary } else { !s.using_secondary || !s.has_primary() };
        gun(s, secondary, events);
    }
    let dry = s.weapon.ammo == 0 && s.weapon.spare == 0 && s.weapon.reload_left <= 0.0;
    if !s.using_secondary && s.holding.is_none() && s.has_primary() && dry {
        gun(s, true, events);
    }
}

fn move_bullets(world: &mut World) {
    let mut bullets = std::mem::take(&mut world.bullets);
    bullets.retain_mut(|b| {
        b.life -= DT;
        let map = &world.map;
        if b.life <= 0.0 || b.pos.y < map.ground_bottom || b.pos.x < -500.0 || b.pos.x > map.width + 500.0 {
            return false;
        }
        let from = b.pos;
        b.vel.y -= BULLET_GRAVITY * DT;
        b.vel *= 1.0 - BULLET_DRAG * DT;
        let to = from + b.vel * DT;
        let wall = world.map.raycast(from, to);
        let wall_t = wall.map_or(f32::MAX, |h| h.t);
        // Enemies are tested where the shooter saw them, the terrain as it is now.
        let past = (b.view_delay_ticks > 0)
            .then(|| world.tick.checked_sub(b.view_delay_ticks as u64))
            .flatten()
            .and_then(|tick| world.history.iter().rev().find(|(t, _)| *t == tick))
            .map(|(_, poses)| poses.as_slice());
        if let Some((i, zone, t)) = first_soldier_hit(&world.soldiers, past, b, from, to, wall_t) {
            hit(world, i, b, zone, from + (to - from) * t);
            return false;
        }
        near_misses(world, b, from, wall.map_or(to, |h| h.point));
        if let Some(h) = wall {
            world.events.push(Event::Impact { pos: h.point, normal: h.normal, weapon: b.kind });
            world.map.hit(&[TerrainHit { pos: h.point, radius: BULLET_DENT, power: b.damage }]);
            let inside = h.point - h.normal;
            if world.map.material_at(inside) == Material::Wood && !world.map.covers.iter().any(|&(lo, hi)| inside.clamp(lo, hi) == inside) {
                b.damage *= THROUGH_WOOD;
                b.pos = inside;
                return true;
            }
            let dir = b.vel.normalize_or_zero();
            // Shallow hits glance off and keep flying, weaker.
            if dir.dot(h.normal) > -0.35 && world.rng.f32() < 0.6 {
                b.vel = (b.vel - 2.0 * b.vel.dot(h.normal) * h.normal) * 0.55;
                b.damage *= 0.5;
                b.pos = h.point + h.normal * 0.5;
                return true;
            }
            return false;
        }
        b.pos = to;
        true
    });
    world.bullets = bullets;
}

fn first_soldier_hit(soldiers: &[Soldier], past: Option<&[Pose]>, b: &Bullet, from: Vec2, to: Vec2, mut best_t: f32) -> Option<(usize, HitZone, f32)> {
    let lo = from.min(to) - Vec2::splat(STAND_HEIGHT);
    let hi = from.max(to) + Vec2::splat(STAND_HEIGHT);
    let mut best = None;
    for (i, s) in soldiers.iter().enumerate() {
        // No friendly fire: bullets pass through the shooter's team.
        if !s.alive || s.team == b.team {
            continue;
        }
        let (pos, height, facing) = match past {
            None => (s.pos, s.height(), s.facing),
            Some(poses) => match poses.iter().find(|p| p.id == s.id) {
                Some(p) if p.alive => (p.pos, p.height, p.facing),
                _ => continue,
            },
        };
        if pos.cmplt(lo).any() || pos.cmpgt(hi).any() {
            continue;
        }
        for (zone, center, radius) in hit_circles(pos, height, facing) {
            if let Some(t) = ray_circle(from, to, center, radius)
                && t < best_t
            {
                best_t = t;
                best = Some((i, zone, t));
            }
        }
    }
    best
}

fn chest(s: &Soldier) -> Vec2 {
    hit_circles(s.pos, s.height(), s.facing)[1].1
}

fn hit_circles(pos: Vec2, height: f32, facing: f32) -> [(HitZone, Vec2, f32); 4] {
    if height == PRONE_HEIGHT {
        let at = |x: f32, y: f32| pos + Vec2::new(facing * x, y);
        return [
            (HitZone::Head, at(13.0, 8.0), HEAD_RADIUS),
            (HitZone::Torso, at(3.0, 7.0), BODY_RADIUS),
            (HitZone::Torso, at(-7.0, 6.0), BODY_RADIUS),
            (HitZone::Legs, at(-17.0, 5.0), BODY_RADIUS),
        ];
    }
    let head = pos + Vec2::new(0.0, height - HEAD_RADIUS);
    let chest = head - Vec2::new(0.0, HEAD_RADIUS + BODY_RADIUS - 2.0);
    let legs = pos + Vec2::new(0.0, 10.0);
    [
        (HitZone::Head, head, HEAD_RADIUS),
        (HitZone::Torso, chest, BODY_RADIUS),
        (HitZone::Torso, chest.lerp(legs, 0.5), BODY_RADIUS),
        (HitZone::Legs, legs, BODY_RADIUS),
    ]
}

/// Where along `from..to` (0..1) the segment enters the circle.
fn ray_circle(from: Vec2, to: Vec2, center: Vec2, radius: f32) -> Option<f32> {
    let f = from - center;
    let c = f.length_squared() - radius * radius;
    if c <= 0.0 {
        return Some(0.0);
    }
    let d = to - from;
    let b = f.dot(d);
    let a = d.length_squared();
    let disc = b * b - a * c;
    if b >= 0.0 || disc < 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    (t <= 1.0).then_some(t)
}

fn hit(world: &mut World, i: usize, b: &Bullet, zone: HitZone, pos: Vec2) {
    let zone_mult = match zone {
        // The sniper, the marksman rifle and the revolver kill with one head shot, a rifle needs three.
        HitZone::Head => 3.0,
        HitZone::Torso => 1.0,
        HitZone::Legs => 0.6,
    };
    let falloff = (1.5 - 0.5 * (BULLET_LIFE - b.life) / b.full_for).clamp(0.5, 1.0);
    let damage = b.damage * zone_mult * falloff;
    let dir = b.vel.normalize_or_zero();
    let s = &mut world.soldiers[i];
    s.health -= damage;
    s.bleed = BLEED_SECONDS;
    if zone == HitZone::Legs {
        s.limp = LIMP_SECONDS;
    }
    s.last_attacker = Some(b.owner);
    world.events.push(Event::Hit { victim: s.id, attacker: b.owner, pos, dir, zone, damage });
    if s.health <= 0.0 {
        kill(world, i, Some(b.owner), Some(b.kind), Some(zone), None, dir * (damage * 3.0).min(500.0));
    }
}

fn bleed(world: &mut World) {
    for i in 0..world.soldiers.len() {
        let s = &mut world.soldiers[i];
        if !s.alive || s.bleed <= 0.0 {
            continue;
        }
        s.bleed -= DT;
        s.health -= BLEED_DPS * DT;
        if (world.tick + s.id as u64) % BLEED_EVENT_TICKS == 0 {
            world.events.push(Event::Bleed { victim: s.id, pos: chest(s) });
        }
        if s.health <= 0.0 {
            let killer = s.last_attacker;
            kill(world, i, killer, None, None, Some(crate::Cause::Bleeding), Vec2::ZERO);
        }
    }
}

pub(crate) fn kill(world: &mut World, i: usize, killer: Option<PlayerId>, weapon: Option<WeaponKind>, zone: Option<HitZone>, cause: Option<crate::Cause>, push: Vec2) {
    let v = &mut world.soldiers[i];
    v.alive = false;
    (v.climb, v.on_ladder) = (None, false);
    (v.swing_left, v.stagger, v.slide_left, v.settle) = (0.0, 0.0, 0.0, 0.0);
    v.bleed = 0.0;
    v.deaths += 1;
    v.spree = 0;
    v.respawn_in = crate::rules::RESPAWN_SECONDS;
    let (victim, pos, vel) = (v.id, v.pos, v.vel + push);
    if v.has_primary() {
        let gun = std::mem::replace(&mut v.weapon, crate::WeaponState::new(WeaponKind::Pistol));
        v.using_secondary = true;
        crate::drops::drop(world, pos + Vec2::Y * 20.0, vel * 0.3 + Vec2::Y * 120.0, gun);
    }
    if let Some(id) = killer.filter(|&id| id != victim)
        && let Some(k) = world.soldiers.iter_mut().find(|s| s.id == id)
    {
        k.kills += 1;
        k.score += crate::rules::KILL_SCORE;
        k.spree = (k.spree + 1).min(crate::rules::MAX_SPREE);
    }
    crate::emplacements::leave(world, i);
    world.events.push(Event::Killed { victim, killer, weapon, zone, cause, pos, vel });
    // The body lies where teammates can reach it to revive.
    world.soldiers[i].pos = crate::rules::resting_point(&world.map, pos);
    world.soldiers[i].revive = 0.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn duel() -> World {
        let mut w = World::new(1);
        w.map = crate::Map::flat(w.map.width, 0.0);
        let red = w.add_player("red", false);
        let blue = w.add_player("blue", false);
        for (id, x) in [(red, 0.0), (blue, 300.0)] {
            let s = w.soldier_mut(id).unwrap();
            s.alive = true;
            s.health = crate::MAX_HEALTH;
            s.grounded = true;
            s.pos = Vec2::new(x, 0.0);
            s.weapon = crate::WeaponState::new(WeaponKind::Rifle);
            s.using_secondary = false;
        }
        w.soldiers[0].crouching = true;
        w
    }

    fn shoot_at(w: &mut World, target: Vec2) {
        let s = &mut w.soldiers[0];
        s.recoil = 0.0;
        s.weapon.cooldown = 0.0;
        s.aim_angle = (target - s.shoulder()).to_angle();
        s.input.fire = true;
        step(w);
        w.soldiers[0].input.fire = false;
        for _ in 0..30 {
            step(w);
        }
    }

    #[test]
    fn sniper_headshot_kills() {
        let mut w = duel();
        w.soldiers[0].weapon = crate::WeaponState::new(WeaponKind::Sniper);
        let head = w.soldiers[1].head_center();
        shoot_at(&mut w, head);
        assert!(!w.soldiers[1].alive);
        assert_eq!(w.soldiers[0].spree, 1);
        assert!(w.events.iter().any(|e| matches!(e, Event::Killed { zone: Some(HitZone::Head), .. })));
    }

    #[test]
    fn rifle_torso_takes_nine_hits_and_a_kill_adds_a_spree_point() {
        let mut w = duel();
        let chest = chest(&w.soldiers[1]);
        let mut hits = 0;
        while w.soldiers[1].alive {
            let s = &mut w.soldiers[0];
            s.recoil = 0.0;
            s.aim_angle = (chest - s.shoulder()).to_angle();
            s.input.fire = true;
            step(&mut w);
            hits += w.events.drain(..).filter(|e| matches!(e, Event::Hit { zone: HitZone::Torso, .. })).count();
            assert!(hits <= 9);
        }
        assert_eq!(hits, 9);
        assert_eq!(w.soldiers[1].deaths, 1);
        assert_eq!(w.soldiers[0].kills, 1);
        assert_eq!((w.soldiers[0].spree, w.soldiers[1].spree), (1, 0));
    }

    #[test]
    fn steady_fire_just_over_an_enemy_pins_them_down_and_pays_once() {
        let mut w = duel();
        let over = w.soldiers[1].head_center() + Vec2::Y * 40.0;
        let mut pinned = 0;
        for _ in 0..90 {
            let s = &mut w.soldiers[0];
            s.recoil = 0.0;
            s.aim_angle = (over - s.shoulder()).to_angle();
            s.input.fire = true;
            step(&mut w);
            pinned += w.events.drain(..).filter(|e| matches!(e, Event::Suppressed { .. })).count();
        }
        assert!(w.soldiers[1].alive);
        assert_eq!((pinned, w.soldiers[0].score), (1, SUPPRESS_SCORE));
    }

    #[test]
    fn the_law_fires_after_a_second_held_crouched_then_reloads_slowly() {
        let mut w = duel();
        let s = &mut w.soldiers[0];
        s.secondary = crate::WeaponState::new(WeaponKind::Rocket);
        s.using_secondary = true;
        s.crouching = false;
        s.input.fire = true;
        let fired = |w: &World| w.events.iter().any(|e| matches!(e, Event::Shot { weapon: WeaponKind::Rocket, .. }));
        for _ in 0..120 {
            step(&mut w);
        }
        assert!(!fired(&w), "not standing up");
        w.soldiers[0].crouching = true;
        for _ in 0..(crate::weapons::LAW_AIM / DT) as usize - 2 {
            step(&mut w);
        }
        assert!(!fired(&w), "not before a second");
        for _ in 0..4 {
            step(&mut w);
        }
        assert!(fired(&w));
        let law = &w.soldiers[0].secondary;
        assert_eq!((law.kind, law.ammo, law.spare), (WeaponKind::Rocket, 0, 3));
        assert!(law.reload_left > 5.0, "a slow reload");
    }

    #[test]
    fn the_minigun_fires_only_after_it_spins_up() {
        let mut w = duel();
        let s = &mut w.soldiers[0];
        s.weapon = crate::WeaponState::new(WeaponKind::Minigun);
        s.using_secondary = false;
        s.input.fire = true;
        let fired = |w: &World| w.events.iter().any(|e| matches!(e, Event::Shot { weapon: WeaponKind::Minigun, .. }));
        for _ in 0..(crate::weapons::SPIN_UP / DT) as usize - 2 {
            step(&mut w);
            assert!(!fired(&w), "not while spinning up");
        }
        for _ in 0..4 {
            step(&mut w);
        }
        assert!(fired(&w));
    }

    #[test]
    fn a_reload_takes_rounds_from_the_spares_and_a_dry_gun_gives_way_to_the_pistol() {
        let mut w = duel();
        let s = &mut w.soldiers[0];
        s.weapon = crate::WeaponState { ammo: 0, spare: 10, ..crate::WeaponState::new(WeaponKind::Ak) };
        s.using_secondary = false;
        for _ in 0..(WeaponKind::Ak.stats().reload / DT) as u32 + 10 {
            step(&mut w);
        }
        assert_eq!((w.soldiers[0].weapon.ammo, w.soldiers[0].weapon.spare), (10, 0));
        w.soldiers[0].weapon.ammo = 0;
        step(&mut w);
        assert!(w.soldiers[0].using_secondary && w.soldiers[0].weapon.reload_left == 0.0);
    }

    #[test]
    fn a_shotgun_loads_shell_by_shell_and_a_shot_breaks_it_off() {
        let mut w = duel();
        let s = &mut w.soldiers[0];
        s.weapon = crate::WeaponState { ammo: 0, spare: 10, ..crate::WeaponState::new(WeaponKind::Shotgun) };
        s.using_secondary = false;
        let all = s.weapon.reload_seconds();
        for _ in 0..(all * 0.6 / DT) as u32 {
            step(&mut w);
        }
        let gun = &w.soldiers[0].weapon;
        assert!(gun.ammo > 0 && gun.ammo < 6 && gun.reload_left > 0.0 && gun.ammo + gun.spare == 10);
        let loaded = gun.ammo;
        w.soldiers[0].input.fire = true;
        step(&mut w);
        assert!(w.events.iter().any(|e| matches!(e, Event::Shot { .. })));
        assert_eq!((w.soldiers[0].weapon.ammo, w.soldiers[0].weapon.reload_left), (loaded - 1, 0.0));
    }

    #[test]
    fn pistol_fires_while_primary_reloads() {
        let mut w = duel();
        let chest = chest(&w.soldiers[1]);
        let tick = |w: &mut World, input: crate::Input| {
            let s = &mut w.soldiers[0];
            s.prev_input = s.input;
            s.input = input;
            s.aim_angle = (chest - s.shoulder()).to_angle();
            step(w);
        };
        let fire = crate::Input { fire: true, ..Default::default() };
        w.soldiers[0].weapon.ammo = 0;
        tick(&mut w, Default::default());
        assert!(w.soldiers[0].weapon.reload_left > 0.0);
        tick(&mut w, crate::Input { switch_weapon: true, ..fire });
        assert!(w.soldiers[0].using_secondary);
        assert!(w.events.iter().any(|e| matches!(e, Event::WeaponSwitched { secondary: true, .. })));
        assert!(!w.events.iter().any(|e| matches!(e, Event::Shot { .. })), "fired during the switch");
        for _ in 0..26 {
            tick(&mut w, Default::default());
        }
        tick(&mut w, fire);
        for _ in 0..30 {
            tick(&mut w, Default::default());
        }
        assert!(w.events.iter().any(|e| matches!(e, Event::Shot { weapon: WeaponKind::Pistol, .. })));
        assert_eq!(w.soldiers[0].secondary.ammo, WeaponKind::Pistol.stats().mag - 1);
        assert!(w.soldiers[1].health < crate::MAX_HEALTH);
        for _ in 0..120 {
            tick(&mut w, Default::default());
        }
        assert_eq!(w.soldiers[0].weapon.ammo, w.soldiers[0].weapon.kind.stats().mag);
    }

    #[test]
    fn bullets_pass_through_a_teammate_to_the_enemy() {
        let mut w = duel();
        let mate = w.add_player("mate", false);
        let team = w.soldiers[0].team;
        let s = w.soldier_mut(mate).unwrap();
        s.team = team;
        s.alive = true;
        s.health = 100.0;
        s.pos = Vec2::new(150.0, 0.0);
        let chest = chest(&w.soldiers[1]);
        shoot_at(&mut w, chest);
        assert_eq!(w.soldiers[2].health, 100.0);
        assert!(w.soldiers[1].health < crate::MAX_HEALTH);
    }

    fn shot_at_moved_target(view_delay_ticks: u16) -> f32 {
        let mut w = duel();
        w.soldiers[1].pos.x = 100.0;
        let seen = chest(&w.soldiers[1]);
        w.soldiers[0].view_delay_ticks = view_delay_ticks;
        let tick = |w: &mut World| {
            step(w);
            w.tick += 1;
        };
        for _ in 0..10 {
            tick(&mut w);
        }
        w.soldiers[1].pos.x = -300.0;
        for _ in 0..2 {
            tick(&mut w);
        }
        let s = &mut w.soldiers[0];
        s.aim_angle = (seen - s.shoulder()).to_angle();
        s.input.fire = true;
        tick(&mut w);
        w.soldiers[0].input.fire = false;
        for _ in 0..30 {
            tick(&mut w);
        }
        w.soldiers[1].health
    }

    #[test]
    fn delayed_shooter_hits_where_it_saw_the_target() {
        assert!(shot_at_moved_target(6) < crate::MAX_HEALTH);
        assert_eq!(shot_at_moved_target(0), crate::MAX_HEALTH);
    }

    #[test]
    fn a_machine_gun_hits_little_standing_and_well_crouched() {
        let hits = |crouching: bool| {
            let mut w = duel();
            w.soldiers[0].weapon = crate::WeaponState::new(WeaponKind::Lmg);
            w.soldiers[0].crouching = crouching;
            w.soldiers[1].pos.x = 600.0;
            let mut hits = 0;
            for _ in 0..300 {
                w.soldiers[1].health = crate::MAX_HEALTH;
                let chest = chest(&w.soldiers[1]);
                let s = &mut w.soldiers[0];
                s.aim_angle = (chest - s.shoulder()).to_angle() + s.recoil;
                s.input.fire = true;
                step(&mut w);
                hits += w.events.drain(..).filter(|e| matches!(e, Event::Hit { .. })).count();
            }
            hits
        };
        let (standing, crouched) = (hits(false), hits(true));
        assert!(standing * 2 < crouched, "standing {standing}, crouched {crouched}");
    }

    #[test]
    fn a_bullet_goes_through_a_crate_weaker_and_a_leg_hit_slows() {
        let damage = |crate_between: bool| {
            let mut w = duel();
            if crate_between {
                w.map.platforms.push(crate::map::Platform { points: vec![Vec2::new(140.0, 0.0), Vec2::new(180.0, 0.0), Vec2::new(180.0, 60.0), Vec2::new(140.0, 60.0)], material: Material::Wood, hp: 60.0, broken: false, building: None, part: crate::map::Part::Loose });
                w.map.build_segments();
            }
            let legs = w.soldiers[1].pos + Vec2::Y * 10.0;
            shoot_at(&mut w, legs);
            assert!(w.soldiers[1].limp > 0.0);
            w.events.iter().find_map(|e| if let Event::Hit { damage, .. } = e { Some(*damage) } else { None }).unwrap()
        };
        assert!((damage(true) - damage(false) * THROUGH_WOOD).abs() < 0.5);
    }

    #[test]
    fn recoil_climbs() {
        let mut w = duel();
        w.soldiers[0].input.fire = true;
        let mut angles = Vec::new();
        for _ in 0..40 {
            let s = &mut w.soldiers[0];
            s.aim_angle = s.recoil * s.facing;
            step(&mut w);
            for e in w.events.drain(..) {
                if let Event::Shot { dir, .. } = e {
                    angles.push(dir.to_angle());
                }
            }
        }
        assert!(angles.len() >= 5);
        assert!(angles[4] > angles[0] + 0.03);
    }
}

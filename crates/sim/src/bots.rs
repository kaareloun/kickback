use glam::Vec2;

use crate::map::Map;
use crate::{Bounds, DT, Input, PlayerId, Soldier, WeaponKind, World, rules};

const SCAN_TICKS: u64 = 12;
const SIGHT_RANGE: f32 = 1500.0;
/// Players up to this rank count as new. See `scan`.
const ROOKIE_RANKS: std::ops::RangeInclusive<u16> = 1..=3;

/// What one bot remembers between ticks.
#[derive(Clone, Debug, Default)]
pub struct Brain {
    target: Option<PlayerId>,
    aim_head: bool,
    seen_for: f32,
    reaction: f32,
    /// Radians off the target. Shrinks while the bot keeps the same target.
    aim_error: f32,
    /// How much of the recoil the bot pulls down, 0..1.
    recoil_control: f32,
    last_known: Option<Vec2>,
    burst: f32,
    pause: f32,
    crouch: bool,
    strafe: i8,
    strafe_for: f32,
    progress_x: f32,
    stuck_for: f32,
    /// Seconds left walking away from a spot the bot could not get past.
    detour_for: f32,
    detour_dir: i8,
    /// Seconds left of spraying over cover at a hidden enemy.
    cover_for: f32,
    cover_wait: f32,
    cover_dir: Vec2,
}

/// Where a bot heads when it sees no enemy: the nearest FOB its team does not hold, else the nearest one.
/// Bots spread over the FOB area so they do not stand in a line.
fn objective(world: &World, me: &Soldier) -> Vec2 {
    let dist = |k: &usize| (world.map.fobs[*k].x - me.pos.x).abs() as u32;
    let k = (0..rules::FOBS).filter(|&k| rules::owner(world, k) != Some(me.team)).min_by_key(dist).or_else(|| (0..rules::FOBS).min_by_key(dist)).unwrap();
    let x = world.map.fobs[k].x + ((me.id % 5) as f32 - 2.0) * 0.3 * rules::FOB_REACH;
    rules::resting_point(&world.map, Vec2::new(x, world.map.ground_height(x) + 40.0))
}

/// Sets the input of every bot for this tick.
pub fn think(world: &mut World) {
    let objectives: Vec<Option<Vec2>> =
        world.soldiers.iter().map(|s| (s.alive && s.is_bot).then(|| objective(world, s))).collect();
    let World { soldiers, map, smokes, rng, bounds, tick, bot_brains, .. } = world;
    bot_brains.retain(|id, _| soldiers.iter().any(|s| s.id == *id));
    for i in 0..soldiers.len() {
        if !soldiers[i].alive || !soldiers[i].is_bot {
            continue;
        }
        let brain = bot_brains.entry(soldiers[i].id).or_default();
        if (*tick + soldiers[i].id as u64 * 5).is_multiple_of(SCAN_TICKS) {
            scan(soldiers, map, smokes, rng, i, brain);
        }
        let Some(objective) = &objectives[i] else { continue };
        let input = think_one(soldiers, map, rng, *bounds, i, brain, *objective);
        soldiers[i].input = input;
    }
}

fn torso(s: &Soldier) -> Vec2 {
    s.pos + Vec2::new(0.0, s.height() * 0.55)
}

/// Picks the nearest enemy the bot can see. A flashed bot sees nobody, and nobody sees through smoke.
fn scan(soldiers: &[Soldier], map: &Map, smokes: &[crate::Smoke], rng: &mut fastrand::Rng, i: usize, b: &mut Brain) {
    let me = &soldiers[i];
    let eye = me.shoulder();
    let sees = |p: Vec2| me.flashed < 0.5 && map.line_of_sight(eye, p) && !crate::grenades::smoke_blocks(smokes, eye, p);
    let mut enemies: Vec<(f32, &Soldier)> = soldiers
        .iter()
        .filter(|s| s.alive && s.team != me.team)
        .map(|s| (s.pos.distance(me.pos), s))
        .filter(|(d, _)| *d < SIGHT_RANGE)
        .collect();
    enemies.sort_by(|a, b| a.0.total_cmp(&b.0));
    let seen = enemies.iter().find_map(|(_, e)| {
        if sees(torso(e)) {
            Some((e.id, false))
        } else if sees(e.head_center()) {
            Some((e.id, true))
        } else {
            None
        }
    });
    match seen {
        Some((id, head_only)) => {
            if b.target != Some(id) {
                b.target = Some(id);
                b.seen_for = 0.0;
                // New players get a slower, looser bot, so their first fights can be won.
                let rookie = soldiers.iter().find(|s| s.id == id).is_some_and(|s| !s.is_bot && ROOKIE_RANKS.contains(&s.rank));
                let (slow, loose) = if rookie { (0.3, 2.0) } else { (0.0, 1.0) };
                b.reaction = 0.25 + rng.f32() * 0.2 + slow;
                b.aim_error = (0.04 + rng.f32() * 0.1) * loose * if rng.bool() { 1.0 } else { -1.0 };
                b.recoil_control = 0.4 + rng.f32() * 0.4;
                b.aim_head = rng.f32() < 0.25;
            }
            b.aim_head |= head_only;
        }
        None => {
            if let Some(t) = b.target.and_then(|t| soldiers.iter().find(|s| s.id == t)) {
                b.last_known = Some(t.pos);
            }
            b.target = None;
        }
    }
}

fn think_one(soldiers: &[Soldier], map: &Map, rng: &mut fastrand::Rng, bounds: Bounds, i: usize, b: &mut Brain, objective: Vec2) -> Input {
    let me = &soldiers[i];
    let mut input = Input { aim: me.shoulder() + Vec2::new(me.facing * 200.0, 0.0), ..Default::default() };
    match b.target.and_then(|t| soldiers.iter().find(|s| s.id == t && s.alive)) {
        Some(t) => {
            b.cover_for = 0.0;
            fight(me, t, rng, b, &mut input);
        }
        None => {
            b.target = None;
            b.crouch = false;
            b.burst = 0.0;
            roam(me, map, b, objective, &mut input);
            cover_fire(soldiers, map, rng, i, b, &mut input);
            // Pinned down: duck and stay put until the fire lets up.
            if me.pinned >= 1.0 && me.grounded {
                input.crouch = true;
                input.move_x = 0;
            }
        }
    }

    // The foot of the base stairs is this close to the edge: bots walk off them first.
    if !me.on_stairs && me.pos.x < bounds.left + 40.0 {
        input.move_x = 1;
    } else if !me.on_stairs && me.pos.x > bounds.right - 40.0 {
        input.move_x = -1;
    }

    if input.move_x != 0 {
        // Knee and chest: a crate on a slope can hang over the knee.
        let blocked = [14.0, 34.0].iter().any(|&h| {
            let from = me.pos + Vec2::new(0.0, h);
            map.raycast(from, from + Vec2::new(input.move_x as f32 * 30.0, 0.0)).is_some()
        });
        // Jump held through the rise: a tap is a short hop that never clears a crate.
        if (me.grounded || me.vel.y > 0.0) && blocked {
            input.jump = true;
        }
        if me.grounded && !crate::movement::in_wire(map, me.pos) && crate::movement::in_wire(map, me.pos + Vec2::X * input.move_x as f32 * 30.0) {
            input.jump = true;
        }
        if (me.pos.x - b.progress_x).abs() > 24.0 {
            b.progress_x = me.pos.x;
            b.stuck_for = 0.0;
        } else {
            b.stuck_for += DT;
        }
        if b.stuck_for > 1.0 && (me.grounded || me.vel.y > 0.0) {
            input.jump = true;
        }
        // Jumping in place never ends on its own. Back off, then try again.
        if b.stuck_for > 3.0 {
            b.stuck_for = 0.0;
            b.detour_dir = -input.move_x;
            b.detour_for = 1.0 + rng.f32() * 1.5;
        }
    } else {
        b.progress_x = me.pos.x;
        b.stuck_for = 0.0;
    }
    if b.detour_for > 0.0 {
        b.detour_for -= DT;
        b.progress_x = me.pos.x;
        input.move_x = b.detour_dir;
        input.jump = false;
        input.use_key = false;
    }

    let w = me.held();
    let mag = w.kind.stats().mag;
    if w.reload_left <= 0.0 && w.ammo < mag && (w.ammo == 0 || (b.target.is_none() && w.ammo * 5 < mag * 2)) {
        input.reload = true;
        input.fire = false;
    }
    input
}

fn fight(me: &Soldier, t: &Soldier, rng: &mut fastrand::Rng, b: &mut Brain, input: &mut Input) {
    let stats = me.held().kind.stats();
    let shoulder = me.shoulder();
    let mut point = if b.aim_head { t.head_center() } else { torso(t) };
    let dist = point.distance(shoulder).max(50.0);
    // Lead a moving target and aim over the drop.
    let time = crate::combat::flight_time(dist, stats.bullet_speed).unwrap_or(dist / stats.bullet_speed);
    point += t.vel * time + Vec2::Y * 0.5 * crate::combat::BULLET_GRAVITY * time * time;
    let facing = if point.x < shoulder.x { -1.0 } else { 1.0 };

    b.seen_for += DT;
    let pinned = me.pinned >= 1.0;
    // Pinned down, the aim shakes. A shaky aim holds back the trigger of a semi-automatic.
    let shake = if pinned { 0.03 } else { 0.004 };
    b.aim_error = b.aim_error * (-2.5 * DT).exp() + (rng.f32() - 0.5) * shake;
    let mut angle = (point - shoulder).to_angle() + b.aim_error;
    // Pull down only once the kick is felt, and never all of it.
    if me.recoil > stats.kick * 2.5 {
        angle -= me.recoil * facing * b.recoil_control;
    }
    input.aim = shoulder + Vec2::from_angle(angle) * dist;

    let max_error = if stats.automatic { 0.1 } else { 0.02 };
    let ready = b.seen_for >= b.reaction && me.held().reload_left <= 0.0 && me.held().ammo > 0;
    if b.pause > 0.0 {
        b.pause -= DT;
    } else if ready && b.aim_error.abs() < max_error {
        if b.burst <= 0.0 {
            b.burst = if stats.automatic { 0.2 + rng.f32() * 0.45 } else { DT };
            b.crouch = me.grounded && (me.held().kind == WeaponKind::Lmg || rng.f32() < 0.35);
        }
        input.fire = true;
        b.burst -= DT;
        if b.burst <= 0.0 {
            b.pause = if stats.automatic { 0.2 + rng.f32() * 0.4 } else { stats.fire_interval + 0.1 + rng.f32() * 0.35 };
        }
    }
    input.crouch = (b.crouch || pinned) && me.grounded;
    // Guns that hit little from the hip.
    input.aim_down = stats.aimed < 0.3;

    let keep = match me.held().kind {
        WeaponKind::Sniper => 900.0,
        WeaponKind::Dmr | WeaponKind::Rocket | WeaponKind::Mortar => 700.0,
        WeaponKind::Rifle | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Lmg | WeaponKind::Minigun | WeaponKind::GrenadeLauncher => 550.0,
        WeaponKind::Smg | WeaponKind::Vector | WeaponKind::Revolver => 350.0,
        WeaponKind::Pistol | WeaponKind::MachinePistol => 300.0,
        WeaponKind::Shotgun | WeaponKind::SawnOff => 160.0,
    };
    b.strafe_for -= DT;
    if b.strafe_for <= 0.0 {
        b.strafe = rng.i8(-1..=1);
        b.strafe_for = 0.4 + rng.f32() * 0.9;
    }
    let dx = t.pos.x - me.pos.x;
    input.move_x = if input.crouch {
        0
    } else if dx.abs() > keep * 1.3 {
        dx.signum() as i8
    } else if dx.abs() < keep * 0.7 {
        -dx.signum() as i8
    } else {
        b.strafe
    };
    // Now and then a jump, or a tap of crouch while running, which is a roll.
    if me.grounded && !input.crouch && rng.f32() < 0.004 {
        input.jump = true;
    } else if me.grounded && input.move_x != 0 && rng.f32() < 0.006 {
        input.crouch = true;
    }
}

/// Bots with an automatic rifle now and then spray long bursts over cover at an enemy they cannot see.
/// Most bullets pass over heads: the other side hears them whiz by and keeps down.
fn cover_fire(soldiers: &[Soldier], map: &Map, rng: &mut fastrand::Rng, i: usize, b: &mut Brain, input: &mut Input) {
    let me = &soldiers[i];
    let w = me.held();
    let stats = w.kind.stats();
    b.cover_wait -= DT;
    if b.cover_for <= 0.0 {
        let rifle = matches!(w.kind, WeaponKind::Rifle | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Lmg | WeaponKind::Minigun);
        if b.cover_wait > 0.0 || !rifle || w.ammo * 3 < stats.mag || !me.grounded || rng.f32() > 0.02 {
            return;
        }
        // A failed look costs a short wait, a burst a long one.
        b.cover_wait = 1.0;
        let Some(t) = soldiers
            .iter()
            .filter(|s| s.alive && s.team != me.team && (600.0..3200.0).contains(&s.pos.distance(me.pos)))
            .min_by(|a, c| a.pos.distance(me.pos).total_cmp(&c.pos.distance(me.pos)))
        else {
            return;
        };
        let Some(dir) = lob(map, me.shoulder(), t.head_center() + Vec2::X * (rng.f32() - 0.5) * 200.0, stats.bullet_speed) else { return };
        b.cover_dir = dir;
        b.cover_for = 1.2 + rng.f32() * 1.8;
        b.cover_wait = 6.0 + rng.f32() * 6.0;
    }
    b.cover_for -= DT;
    input.move_x = 0;
    input.jump = false;
    let facing = b.cover_dir.x.signum();
    let angle = b.cover_dir.to_angle() - me.recoil * facing * 0.6 + (rng.f32() - 0.5) * 0.01;
    input.aim = me.shoulder() + Vec2::from_angle(angle) * 400.0;
    input.fire = w.reload_left <= 0.0 && w.ammo > 0;
}

/// The lowest firing direction whose bullets clear the cover on the way and pass a little over `head`.
fn lob(map: &Map, from: Vec2, head: Vec2, speed: f32) -> Option<Vec2> {
    const STEP: f32 = 1.0 / 30.0;
    let side = (head.x - from.x).signum();
    let flat = (head.y - from.y).atan2((head.x - from.x).abs());
    for k in 0..30 {
        let up = flat + k as f32 * 0.012;
        let dir = Vec2::new(side * up.cos(), up.sin());
        let (mut p, mut v) = (from, dir * speed);
        for _ in 0..120 {
            let next = p + v * STEP;
            v.y -= crate::combat::BULLET_GRAVITY * STEP;
            v *= 1.0 - crate::combat::BULLET_DRAG * STEP;
            if (next.x - head.x) * side >= -150.0 {
                let over = next.y - head.y;
                if over > 220.0 {
                    return None;
                }
                if over > 30.0 {
                    return Some(dir);
                }
                break;
            }
            if !map.line_of_sight(p, next) {
                break;
            }
            p = next;
        }
    }
    None
}

fn roam(me: &Soldier, map: &Map, b: &mut Brain, objective: Vec2, input: &mut Input) {
    let goal = b.last_known.unwrap_or(objective);
    let dx = goal.x - me.pos.x;
    if dx.abs() < 60.0 {
        b.last_known = None;
    }
    if dx.abs() > 40.0 {
        input.move_x = dx.signum() as i8;
        input.aim = me.shoulder() + Vec2::new(dx.signum() * 200.0, 0.0);
    }
    // On the stairs: walk up while the goal is higher, else back down.
    if me.on_stairs {
        if let Some((st, _)) = map.stair_near(me.pos, 0.0) {
            let up_x = (st.top.x - st.foot.x).signum() as i8;
            input.move_x = if goal.y > st.top.y - 60.0 { up_x } else { -up_x };
        }
        input.jump = false;
        return;
    }
    // A goal up on a floor or a roof: walk to the foot of the nearest stairs that lead up from here.
    if me.grounded && goal.y > me.pos.y + 90.0 && dx.abs() < 250.0 {
        let stairs = map.stairs.iter().filter(|st| (st.foot.y - me.pos.y).abs() < 30.0 && st.top.y > me.pos.y + 60.0).min_by(|a, c| (a.foot.x - me.pos.x).abs().total_cmp(&(c.foot.x - me.pos.x).abs()));
        if let Some(st) = stairs {
            let to = st.foot.x - me.pos.x;
            input.move_x = if to.abs() < 10.0 { 0 } else { to.signum() as i8 };
            // A fresh press steps onto them.
            input.jump = input.move_x == 0 && !me.prev_input.jump;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(world: &mut World, id: PlayerId, x: f32) {
        let y = world.map.ground_height(x);
        let s = world.soldier_mut(id).unwrap();
        s.pos = Vec2::new(x, y);
        s.alive = true;
        s.health = 100.0;
        s.grounded = true;
    }

    #[test]
    fn bot_aims_at_visible_enemy_and_fires() {
        let mut world = World::new(7);
        let bot = world.add_player("bot", true);
        let enemy = world.add_player("enemy", false);
        let mut x = 600.0;
        loop {
            place(&mut world, bot, x);
            place(&mut world, enemy, x + 400.0);
            let (b, e) = (world.soldier(bot).unwrap(), world.soldier(enemy).unwrap());
            if world.map.line_of_sight(b.shoulder(), torso(e)) {
                break;
            }
            x += 100.0;
        }

        let mut fired = None;
        for _ in 0..60 {
            think(&mut world);
            world.tick += 1;
            let b = world.soldier(bot).unwrap();
            if b.input.fire {
                fired = Some(b.input);
                break;
            }
        }
        let input = fired.expect("bot did not fire within 1 s");
        let b = world.soldier(bot).unwrap();
        let e = world.soldier(enemy).unwrap();
        let off = (input.aim - b.shoulder()).angle_to(torso(e) - b.shoulder()).abs();
        assert!(off < 0.12, "aim is {off} rad off the enemy");
    }

    #[test]
    fn pinned_bot_ducks_and_holds_its_ground() {
        let mut world = World::new(7);
        let bot = world.add_player("bot", true);
        place(&mut world, bot, 600.0);
        world.soldier_mut(bot).unwrap().pinned = 2.0;
        think(&mut world);
        let input = world.soldier(bot).unwrap().input;
        assert!(input.crouch && input.move_x == 0);
    }

    #[test]
    fn bot_without_enemy_heads_for_the_front() {
        let mut world = World::new(3);
        let bot = world.add_player("bot", true);
        let start = world.bounds.left + 300.0;
        place(&mut world, bot, start);
        for _ in 0..120 {
            think(&mut world);
            crate::movement::step(&mut world);
            world.tick += 1;
        }
        assert!(world.soldier(bot).unwrap().pos.x > start + 200.0);
    }

    #[test]
    fn rifle_bot_sprays_over_cover_at_a_hidden_enemy() {
        let mut world = World::new(7);
        let bot = world.add_player("bot", true);
        let enemy = world.add_player("enemy", false);
        world.soldier_mut(enemy).unwrap().team = world.soldier(bot).unwrap().team.other();
        let s = world.soldier_mut(bot).unwrap();
        s.weapon = crate::WeaponState::new(WeaponKind::Ak);
        s.using_secondary = false;
        let mut x = world.bounds.left + 200.0;
        loop {
            place(&mut world, bot, x);
            place(&mut world, enemy, x + 1400.0);
            let (b, e) = (world.soldier(bot).unwrap(), world.soldier(enemy).unwrap());
            if !world.map.line_of_sight(b.shoulder(), e.head_center())
                && !world.map.line_of_sight(b.shoulder(), torso(e))
                && lob(&world.map, b.shoulder(), e.head_center(), WeaponKind::Ak.stats().bullet_speed).is_some()
            {
                break;
            }
            x += 50.0;
            assert!(x < world.bounds.right - 1500.0, "no hidden enemy on this map");
        }

        let fired = (0..900).find_map(|_| {
            think(&mut world);
            world.tick += 1;
            Some(world.soldier(bot).unwrap().input).filter(|i| i.fire)
        });
        let input = fired.expect("bot gave no cover fire within 15 s");
        let b = world.soldier(bot).unwrap();
        let e = world.soldier(enemy).unwrap();
        let aim = input.aim - b.shoulder();
        assert!(aim.x > 0.0 && aim.to_angle() > (e.head_center() - b.shoulder()).to_angle(), "fires above the direct line");
    }
}

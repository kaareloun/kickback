use glam::Vec2;

use crate::map::Map;
use crate::{Bounds, DT, Input, PlayerId, Soldier, WeaponKind, World};

const SCAN_TICKS: u64 = 12;
const SIGHT_RANGE: f32 = 1500.0;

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
    jet_for: f32,
}

/// Sets the input of every bot for this tick.
pub fn think(world: &mut World) {
    let World { soldiers, map, rng, bounds, tick, bot_brains, .. } = world;
    bot_brains.retain(|id, _| soldiers.iter().any(|s| s.id == *id));
    for i in 0..soldiers.len() {
        if !soldiers[i].alive || !soldiers[i].is_bot {
            continue;
        }
        let brain = bot_brains.entry(soldiers[i].id).or_default();
        if (*tick + soldiers[i].id as u64 * 5).is_multiple_of(SCAN_TICKS) {
            scan(soldiers, map, rng, i, brain);
        }
        let input = think_one(soldiers, map, rng, *bounds, i, brain);
        soldiers[i].input = input;
    }
}

fn torso(s: &Soldier) -> Vec2 {
    s.pos + Vec2::new(0.0, s.height() * 0.55)
}

/// Picks the nearest enemy the bot can see. A new target means a new reaction delay and a fresh aim error.
fn scan(soldiers: &[Soldier], map: &Map, rng: &mut fastrand::Rng, i: usize, b: &mut Brain) {
    let me = &soldiers[i];
    let eye = me.shoulder();
    let mut enemies: Vec<(f32, &Soldier)> = soldiers
        .iter()
        .filter(|s| s.alive && s.team != me.team)
        .map(|s| (s.pos.distance(me.pos), s))
        .filter(|(d, _)| *d < SIGHT_RANGE)
        .collect();
    enemies.sort_by(|a, b| a.0.total_cmp(&b.0));
    let seen = enemies.iter().find_map(|(_, e)| {
        if map.line_of_sight(eye, torso(e)) {
            Some((e.id, false))
        } else if map.line_of_sight(eye, e.head_center()) {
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
                b.reaction = 0.25 + rng.f32() * 0.2;
                b.aim_error = (0.04 + rng.f32() * 0.1) * if rng.bool() { 1.0 } else { -1.0 };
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

fn think_one(soldiers: &[Soldier], map: &Map, rng: &mut fastrand::Rng, bounds: Bounds, i: usize, b: &mut Brain) -> Input {
    let me = &soldiers[i];
    let mut input = Input { aim: me.shoulder() + Vec2::new(me.facing * 200.0, 0.0), ..Default::default() };
    match b.target.and_then(|t| soldiers.iter().find(|s| s.id == t && s.alive)) {
        Some(t) => fight(me, t, rng, b, &mut input),
        None => {
            b.target = None;
            b.crouch = false;
            b.burst = 0.0;
            roam(me, bounds, b, &mut input);
        }
    }

    if me.pos.x < bounds.left + 40.0 {
        input.move_x = 1;
    } else if me.pos.x > bounds.right - 40.0 {
        input.move_x = -1;
    }

    if input.move_x != 0 {
        let knee = me.pos + Vec2::new(0.0, 14.0);
        if map.raycast(knee, knee + Vec2::new(input.move_x as f32 * 30.0, 0.0)).is_some() {
            if me.grounded {
                input.jump = true;
            } else if me.vel.y < 80.0 {
                input.jet = true;
            }
        }
        if (me.pos.x - b.progress_x).abs() > 24.0 {
            b.progress_x = me.pos.x;
            b.stuck_for = 0.0;
        } else {
            b.stuck_for += DT;
        }
        if b.stuck_for > 1.0 {
            b.stuck_for = 0.0;
            b.jet_for = 0.6;
            input.jump = true;
        }
    } else {
        b.progress_x = me.pos.x;
        b.stuck_for = 0.0;
    }
    if b.jet_for > 0.0 {
        b.jet_for -= DT;
        input.jet = true;
    }

    let w = &me.weapon;
    let mag = w.kind.stats().mag;
    if w.reload_left <= 0.0 && w.ammo < mag && (w.ammo == 0 || (b.target.is_none() && w.ammo * 5 < mag * 2)) {
        input.reload = true;
        input.fire = false;
    }
    // Jet drains fuel on the ground too. Let it refill first, else the bot is stuck in any pit.
    if me.grounded && me.jet_fuel < 0.5 {
        input.jet = false;
    }
    input
}

fn fight(me: &Soldier, t: &Soldier, rng: &mut fastrand::Rng, b: &mut Brain, input: &mut Input) {
    let stats = me.weapon.kind.stats();
    let shoulder = me.shoulder();
    let mut point = if b.aim_head { t.head_center() } else { torso(t) };
    let dist = point.distance(shoulder).max(50.0);
    point += t.vel * (dist / stats.bullet_speed);
    let facing = if point.x < shoulder.x { -1.0 } else { 1.0 };

    b.seen_for += DT;
    b.aim_error = b.aim_error * (-2.5 * DT).exp() + (rng.f32() - 0.5) * 0.004;
    let mut angle = (point - shoulder).to_angle() + b.aim_error;
    // Pull down only once the kick is felt, and never all of it.
    if me.recoil > stats.kick * 2.5 {
        angle -= me.recoil * facing * b.recoil_control;
    }
    input.aim = shoulder + Vec2::from_angle(angle) * dist;

    let max_error = if stats.automatic { 0.1 } else { 0.02 };
    let ready = b.seen_for >= b.reaction && me.weapon.reload_left <= 0.0 && me.weapon.ammo > 0;
    if b.pause > 0.0 {
        b.pause -= DT;
    } else if ready && b.aim_error.abs() < max_error {
        if b.burst <= 0.0 {
            b.burst = if stats.automatic { 0.2 + rng.f32() * 0.45 } else { DT };
            b.crouch = me.grounded && rng.f32() < 0.35;
        }
        input.fire = true;
        b.burst -= DT;
        if b.burst <= 0.0 {
            b.pause = if stats.automatic { 0.2 + rng.f32() * 0.4 } else { stats.fire_interval + 0.1 + rng.f32() * 0.35 };
        }
    }
    input.crouch = b.crouch && me.grounded;

    let keep = match me.weapon.kind {
        WeaponKind::Sniper | WeaponKind::Mortar => 900.0,
        WeaponKind::Dmr | WeaponKind::Rocket => 700.0,
        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::GrenadeLauncher => 550.0,
        WeaponKind::Smg | WeaponKind::Revolver => 350.0,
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
    // A jump while backing off is a backflip. A tap of crouch while running is a roll.
    if me.grounded && !input.crouch && rng.f32() < 0.004 {
        input.jump = true;
    } else if me.grounded && input.move_x != 0 && rng.f32() < 0.006 {
        input.crouch = true;
    }
}

fn roam(me: &Soldier, bounds: Bounds, b: &mut Brain, input: &mut Input) {
    let goal = b.last_known.unwrap_or(Vec2::new((bounds.left + bounds.right) * 0.5, me.pos.y));
    let dx = goal.x - me.pos.x;
    if dx.abs() < 60.0 {
        b.last_known = None;
    }
    if dx.abs() > 40.0 {
        input.move_x = dx.signum() as i8;
        input.aim = me.shoulder() + Vec2::new(dx.signum() * 200.0, 0.0);
    }
    if goal.y > me.pos.y + 90.0 && dx.abs() < 250.0 && me.jet_fuel > 0.2 {
        input.jet = true;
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
    fn bot_without_enemy_walks_to_the_middle() {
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
}

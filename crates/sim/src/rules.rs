use crate::{Bomb, BombState, Bounds, DT, Event, Map, Team, Vec2, WeaponKind, WeaponState, World};

const BOT_COUNT: usize = 5;
const MIN_HUMANS_WITHOUT_BOTS: usize = 2;
const HEAL_PER_SECOND: f32 = 6.0;
const HEAL_REACH: f32 = 45.0;
const BOT_NAMES: [&str; 10] = ["Viper", "Hawk", "Ghost", "Rook", "Jinx", "Talon", "Echo", "Brick", "Dash", "Fang"];

pub const MAX_PER_TEAM: usize = 16;
pub const FREEZE_SECONDS: f32 = 4.0;
pub const BUY_SECONDS: f32 = 20.0;
pub const ROUND_SECONDS: f32 = 105.0;
pub const ROUND_OVER_SECONDS: f32 = 6.0;
pub const ROUNDS_TO_WIN: u32 = 7;
/// Teams swap attack and defense after this many rounds.
pub const HALF_ROUNDS: u32 = 6;
pub const PLANT_SECONDS: f32 = 3.0;
pub const DEFUSE_SECONDS: f32 = 5.0;
pub const BOMB_SECONDS: f32 = 40.0;
/// How close to the site centre the bomb can be planted.
pub const SITE_RADIUS: f32 = 110.0;
/// How close a soldier must be to pick up or defuse the bomb.
pub const BOMB_REACH: f32 = 40.0;
const BOMB_BLAST_RADIUS: f32 = 600.0;
const BOMB_BLAST_DAMAGE: f32 = 500.0;
const BOMB_CRATER: f32 = 90.0;
const BOMB_POWER: f32 = 5000.0;

pub const START_MONEY: u32 = 800;
pub const MAX_MONEY: u32 = 16000;
const WIN_MONEY: u32 = 3250;
const LOSS_MONEY: u32 = 1400;
const LOSS_STEP: u32 = 500;
const MAX_LOSS_STEPS: u32 = 4;
/// Paid to every attacker when the bomb went down, even in a lost round.
const PLANTED_MONEY: u32 = 800;
const PLANTER_MONEY: u32 = 300;

/// Match rules that run before anything moves: bots, buy time, the bomb, round ends and spawns.
pub fn update(world: &mut World) {
    fill_bots(world);
    if world.round_over_in > 0.0 {
        world.round_over_in -= DT;
        if world.round_over_in <= 0.0 {
            new_round(world);
        }
    } else {
        world.buy_left = (world.buy_left - DT).max(0.0);
        if world.freeze_left > 0.0 {
            world.freeze_left = (world.freeze_left - DT).max(0.0);
        } else {
            if !matches!(world.bomb.state, BombState::Planted { .. }) {
                world.round_left = (world.round_left - DT).max(0.0);
            }
            bomb(world);
        }
        heal(world);
        end_round_if_decided(world);
    }
    spawn_new_joiners(world);
}

/// The future server asks this before it adds a human.
pub fn can_join(world: &World) -> bool {
    world.soldiers.iter().filter(|s| !s.is_bot).count() < MAX_PER_TEAM * 2
}

fn team_size(world: &World, team: Team) -> usize {
    world.soldiers.iter().filter(|s| s.team == team).count()
}

fn fill_bots(world: &mut World) {
    let humans = world.soldiers.iter().filter(|s| !s.is_bot).count();
    let wanted = if humans < MIN_HUMANS_WITHOUT_BOTS { BOT_COUNT } else { 0 };
    let mut bots = world.soldiers.len() - humans;
    while bots > wanted {
        let bigger = if team_size(world, Team::Red) >= team_size(world, Team::Blue) { Team::Red } else { Team::Blue };
        let id = world
            .soldiers
            .iter()
            .filter(|s| s.is_bot)
            .max_by_key(|s| s.team == bigger)
            .map(|s| s.id)
            .unwrap();
        world.remove_player(id);
        bots -= 1;
    }
    while bots < wanted {
        let name = BOT_NAMES
            .iter()
            .find(|n| !world.soldiers.iter().any(|s| s.name == **n))
            .copied()
            .unwrap_or("Bot");
        world.add_player(name, true);
        bots += 1;
    }
    loop {
        let (red, blue) = (team_size(world, Team::Red), team_size(world, Team::Blue));
        if red.abs_diff(blue) <= 1 {
            break;
        }
        let bigger = if red > blue { Team::Red } else { Team::Blue };
        // Moves a bot first, else the newest human. The moved soldier respawns on the new side next tick.
        let moved = world
            .soldiers
            .iter_mut()
            .filter(|s| s.team == bigger)
            .max_by_key(|s| (s.is_bot, s.id))
            .unwrap();
        moved.team = bigger.other();
        moved.alive = false;
        moved.new_joiner = true;
    }
}

pub fn site(world: &World) -> Vec2 {
    world.map.sites[world.attackers.other().index()]
}

fn bomb(world: &mut World) {
    let site = site(world);
    let World { soldiers, bomb, events, map, attackers, .. } = world;
    let mut boom = false;
    let reach = |s: &crate::Soldier, pos: Vec2| s.alive && s.grounded && s.input.use_key && s.pos.distance(pos) < BOMB_REACH;
    match bomb.state {
        BombState::Loose => {
            if let Some(s) = soldiers.iter().find(|s| s.alive && s.team == *attackers && s.pos.distance(bomb.pos) < BOMB_REACH) {
                bomb.state = BombState::Carried(s.id);
                events.push(Event::BombTaken { by: s.id });
            }
        }
        BombState::Carried(id) => match soldiers.iter_mut().find(|s| s.id == id && s.alive) {
            Some(s) => {
                bomb.pos = s.pos;
                if s.input.use_key && s.input.move_x == 0 && s.grounded && s.pos.distance(site) < SITE_RADIUS {
                    bomb.progress += DT / PLANT_SECONDS;
                    if bomb.progress >= 1.0 {
                        bomb.state = BombState::Planted { fuse: BOMB_SECONDS };
                        bomb.progress = 0.0;
                        s.money = (s.money + PLANTER_MONEY).min(MAX_MONEY);
                        events.push(Event::BombPlanted { by: s.id, pos: s.pos });
                    }
                } else {
                    bomb.progress = 0.0;
                }
            }
            None => {
                bomb.pos = resting_point(map, bomb.pos);
                bomb.state = BombState::Loose;
                bomb.progress = 0.0;
                events.push(Event::BombDropped { pos: bomb.pos });
            }
        },
        BombState::Planted { fuse } => {
            if let Some(s) = soldiers.iter().find(|s| s.team != *attackers && reach(s, bomb.pos)) {
                bomb.progress += DT / DEFUSE_SECONDS;
                if bomb.progress >= 1.0 {
                    bomb.state = BombState::Defused;
                    events.push(Event::BombDefused { by: s.id });
                    return;
                }
            } else {
                bomb.progress = 0.0;
            }
            bomb.state = BombState::Planted { fuse: fuse - DT };
            boom = fuse - DT <= 0.0;
        }
        BombState::Defused | BombState::Exploded => {}
    }
    if boom {
        explode(world);
    }
}

/// The ground under a point, so a dropped bomb does not hang in the air.
pub(crate) fn resting_point(map: &Map, pos: Vec2) -> Vec2 {
    map.raycast(pos + Vec2::Y * 4.0, pos - Vec2::Y * 4000.0).map_or(pos, |h| h.point)
}

/// Hurts everyone near, through walls. The planter gets the kills.
fn explode(world: &mut World) {
    let (pos, att) = (world.bomb.pos, world.attackers);
    world.bomb.state = BombState::Exploded;
    world.events.push(Event::BombExploded { pos });
    let planter = world.soldiers.iter().find(|s| s.team == att).map(|s| s.id);
    world.events.push(Event::Explosion { owner: planter.unwrap_or(0), pos });
    for i in 0..world.soldiers.len() {
        let s = &mut world.soldiers[i];
        let center = s.pos + Vec2::new(0.0, s.height() * 0.5);
        let near = 1.0 - center.distance(pos) / BOMB_BLAST_RADIUS;
        if !s.alive || near <= 0.0 {
            continue;
        }
        s.health -= BOMB_BLAST_DAMAGE * near;
        if s.health <= 0.0 {
            let killer = planter.filter(|_| s.team != att);
            crate::combat::kill(world, i, killer, None, None, (center - pos).normalize_or(Vec2::Y) * 900.0 * near);
        }
    }
    world.map.hit(&[crate::map::TerrainHit { pos, radius: BOMB_CRATER, power: BOMB_POWER }]);
}

fn heal(world: &mut World) {
    let spots = &world.map.heal_spots;
    for s in world.soldiers.iter_mut().filter(|s| s.alive) {
        if spots.iter().any(|&p| s.pos.distance(p) < HEAL_REACH) {
            s.health = (s.health + HEAL_PER_SECOND * DT).min(100.0);
        }
    }
}

fn end_round_if_decided(world: &mut World) {
    let (att, def) = (world.attackers, world.attackers.other());
    let wiped = |team: Team| {
        let mut members = world.soldiers.iter().filter(|s| s.team == team && !s.new_joiner).peekable();
        members.peek().is_some() && members.all(|s| !s.alive)
    };
    let winner = match world.bomb.state {
        BombState::Exploded => att,
        BombState::Defused => def,
        _ if wiped(def) => att,
        BombState::Planted { .. } => return,
        _ if wiped(att) || world.round_left <= 0.0 => def,
        _ => return,
    };
    let loser = winner.other();
    let planted = matches!(world.bomb.state, BombState::Planted { .. } | BombState::Defused | BombState::Exploded);
    let streak = world.loss_streak[loser.index()].min(MAX_LOSS_STEPS);
    for s in &mut world.soldiers {
        let pay = if s.team == winner {
            WIN_MONEY
        } else {
            LOSS_MONEY + LOSS_STEP * streak + if s.team == att && planted { PLANTED_MONEY } else { 0 }
        };
        s.money = (s.money + pay).min(MAX_MONEY);
    }
    world.loss_streak[winner.index()] = 0;
    world.loss_streak[loser.index()] += 1;
    world.score[winner.index()] += 1;
    world.round_over_in = ROUND_OVER_SECONDS;
    world.events.push(Event::RoundOver { winner });
}

/// A fresh map. Survivors keep their weapons, the dead start with a pistol. A won match or the half resets the money.
fn new_round(world: &mut World) {
    let played = world.score[0] + world.score[1];
    let match_over = world.score.iter().any(|&s| s >= ROUNDS_TO_WIN);
    let half = played == HALF_ROUNDS;
    if match_over {
        world.score = [0, 0];
        world.attackers = Team::Red;
    } else if half {
        world.attackers = world.attackers.other();
    }
    if match_over || half {
        world.loss_streak = [0, 0];
        for s in &mut world.soldiers {
            s.money = START_MONEY;
            s.alive = false;
        }
    }
    let seed = world.rng.u64(..);
    world.map = Map::generate(seed);
    world.bounds = Bounds { left: 0.0, right: world.map.width, target_left: 0.0, target_right: world.map.width };
    world.bullets.clear();
    world.grenades.clear();
    world.freeze_left = FREEZE_SECONDS;
    world.buy_left = BUY_SECONDS;
    world.round_left = ROUND_SECONDS;
    world.round_over_in = 0.0;
    for i in 0..world.soldiers.len() {
        let s = &mut world.soldiers[i];
        if s.alive {
            s.weapon = WeaponState::new(s.weapon.kind);
            s.secondary = WeaponState::new(s.secondary.kind);
        } else {
            s.strip();
        }
        spawn(world, i);
    }
    let attackers: Vec<_> = world.soldiers.iter().filter(|s| s.team == world.attackers).map(|s| s.id).collect();
    let state = match world.rng.choice(attackers) {
        Some(id) => BombState::Carried(id),
        None => BombState::Loose,
    };
    let pos = resting_point(&world.map, world.map.spawn_point(world.attackers, &mut world.rng));
    world.bomb = Bomb { pos, state, progress: 0.0 };
}

fn spawn_new_joiners(world: &mut World) {
    let open = world.buy_left > 0.0 && world.round_over_in <= 0.0;
    for i in 0..world.soldiers.len() {
        if world.soldiers[i].new_joiner && open {
            spawn(world, i);
        }
    }
}

fn spawn(world: &mut World, i: usize) {
    let s = &mut world.soldiers[i];
    s.new_joiner = false;
    s.pos = world.map.spawn_point(s.team, &mut world.rng);
    s.vel = Vec2::ZERO;
    s.health = 100.0;
    s.alive = true;
    s.bleed = 0.0;
    s.recoil = 0.0;
    s.jet_fuel = 1.0;
    s.using_secondary = !s.has_primary();
    if s.is_bot {
        bot_buys(s, &mut world.rng);
    }
    world.events.push(Event::Spawned { id: s.id, pos: s.pos });
}

/// Bots buy the best primary they can afford, with some luck in the pick. They throw no grenades.
fn bot_buys(s: &mut crate::Soldier, rng: &mut fastrand::Rng) {
    if !s.has_primary() {
        let mut affordable: Vec<WeaponKind> = WeaponKind::PRIMARIES.into_iter().filter(|k| k.price() <= s.money).collect();
        affordable.sort_by_key(|k| k.price());
        let best = &affordable[affordable.len().saturating_sub(3)..];
        if !best.is_empty() {
            let kind = best[rng.usize(..best.len())];
            s.money -= kind.price();
            s.weapon = WeaponState::new(kind);
            s.using_secondary = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bots(world: &World) -> usize {
        world.soldiers.iter().filter(|s| s.is_bot).count()
    }

    #[test]
    fn one_human_gets_five_bots_and_even_teams() {
        let mut world = World::new(1);
        world.add_player("Kaarel", false);
        update(&mut world);
        assert_eq!(bots(&world), 5);
        assert_eq!(team_size(&world, Team::Red), 3);
        assert_eq!(team_size(&world, Team::Blue), 3);
    }

    #[test]
    fn two_humans_play_without_bots() {
        let mut world = World::new(1);
        world.add_player("h0", false);
        update(&mut world);
        world.add_player("h1", false);
        update(&mut world);
        assert_eq!(bots(&world), 0);
        assert_eq!(team_size(&world, Team::Red), 1);
    }

    /// A 1 v 1 after the freeze: the attacker carries the bomb.
    fn duel() -> (World, crate::PlayerId, crate::PlayerId) {
        let mut world = World::new(3);
        let a = world.add_player("A", false);
        let d = world.add_player("D", false);
        world.round_over_in = DT;
        update(&mut world);
        world.freeze_left = 0.0;
        for s in &mut world.soldiers {
            s.grounded = true;
        }
        (world, a, d)
    }

    fn hold_e(world: &mut World, id: crate::PlayerId, seconds: f32) {
        for _ in 0..(seconds / DT).ceil() as u32 + 1 {
            world.soldier_mut(id).unwrap().input.use_key = true;
            update(world);
        }
    }

    #[test]
    fn a_planted_bomb_explodes_and_wins_the_round_for_the_attackers() {
        let (mut world, a, d) = duel();
        assert_eq!(world.bomb.state, BombState::Carried(a));
        world.soldier_mut(a).unwrap().pos = site(&world);
        world.soldier_mut(d).unwrap().pos = world.map.sites[Team::Red.index()];
        hold_e(&mut world, a, PLANT_SECONDS);
        assert!(matches!(world.bomb.state, BombState::Planted { .. }));
        for _ in 0..(BOMB_SECONDS / DT) as u32 + 2 {
            update(&mut world);
        }
        assert_eq!(world.bomb.state, BombState::Exploded);
        assert_eq!(world.score, [1, 0]);
        let paid = |id| world.soldier(id).unwrap().money;
        assert_eq!(paid(a), START_MONEY + PLANTER_MONEY + WIN_MONEY);
        assert_eq!(paid(d), START_MONEY + LOSS_MONEY);
    }

    #[test]
    fn defusing_wins_for_the_defenders_and_planting_still_pays() {
        let (mut world, a, d) = duel();
        world.soldier_mut(a).unwrap().pos = site(&world);
        hold_e(&mut world, a, PLANT_SECONDS);
        world.soldier_mut(d).unwrap().pos = world.bomb.pos;
        hold_e(&mut world, d, DEFUSE_SECONDS);
        assert_eq!(world.bomb.state, BombState::Defused);
        assert_eq!(world.score, [0, 1]);
        assert_eq!(world.soldier(a).unwrap().money, START_MONEY + PLANTER_MONEY + LOSS_MONEY + PLANTED_MONEY);
    }

    #[test]
    fn the_dead_wait_for_the_next_round_and_lose_their_primary() {
        let (mut world, a, d) = duel();
        world.soldier_mut(a).unwrap().weapon = WeaponState::new(WeaponKind::Rifle);
        let i = world.soldiers.iter().position(|s| s.id == a).unwrap();
        crate::combat::kill(&mut world, i, Some(d), None, None, Vec2::ZERO);
        update(&mut world);
        assert!(!world.soldier(a).unwrap().alive);
        assert_eq!(world.score, [0, 1], "the only attacker is dead and the bomb is not down");
        assert!(matches!(world.bomb.state, BombState::Loose));
        for _ in 0..(ROUND_OVER_SECONDS / DT) as u32 + 1 {
            update(&mut world);
        }
        let s = world.soldier(a).unwrap();
        assert!(s.alive && !s.has_primary());
        assert_eq!(world.bomb.state, BombState::Carried(a));
    }
}

use crate::{Bomb, BombState, Bounds, DT, Event, Map, PlayerId, Team, Vec2, WeaponKind, WeaponState, World};

const BOT_COUNT: usize = 5;
const MIN_HUMANS_WITHOUT_BOTS: usize = 2;
const HEAL_PER_SECOND: f32 = 6.0;
const HEAL_REACH: f32 = 45.0;
const BOT_NAMES: [&str; 10] = ["Viper", "Hawk", "Ghost", "Rook", "Jinx", "Talon", "Echo", "Brick", "Dash", "Fang"];

pub const MAX_PER_TEAM: usize = 16;
pub const FREEZE_SECONDS: f32 = 7.0;
pub const BUY_SECONDS: f32 = 20.0;
pub const ROUND_SECONDS: f32 = 105.0;
pub const ROUND_OVER_SECONDS: f32 = 9.0;
/// Longer breaks so everyone can read the scores and see the side switch.
pub const HALF_TIME_SECONDS: f32 = 14.0;
pub const MATCH_OVER_SECONDS: f32 = 20.0;
pub const ROUNDS_TO_WIN: u32 = 7;
/// Teams swap attack and defense after this many rounds.
pub const HALF_ROUNDS: u32 = 6;
pub const PLANT_SECONDS: f32 = 3.0;
pub const REVIVE_SECONDS: f32 = 4.0;
pub const REVIVE_REACH: f32 = 45.0;
const REVIVE_HEALTH: f32 = crate::MAX_HEALTH * 0.5;
/// A revived soldier takes back its own gun if it lies this close to the body.
const OWN_GUN_REACH: f32 = 150.0;
pub const DEFUSE_SECONDS: f32 = 5.0;
pub const BOMB_SECONDS: f32 = 40.0;
/// When the defenders are all dead the planted bomb goes off within this many seconds, before the next round.
const BOMB_LAST_SECONDS: f32 = 5.0;
/// How close to the site centre the bomb can be planted.
pub const SITE_RADIUS: f32 = 110.0;
/// How close a soldier must be to pick up or defuse the bomb.
pub const BOMB_REACH: f32 = 40.0;
const BOMB_BLAST_RADIUS: f32 = 1100.0;
const BOMB_BLAST_DAMAGE: f32 = 900.0;
const BOMB_CRATER: f32 = 240.0;
const BOMB_POWER: f32 = 5000.0;
/// A falling building also crushes who stands in its doorways.
const WALL_REACH: f32 = 25.0;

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
        if matches!(world.bomb.state, BombState::Planted { .. }) {
            bomb(world);
        }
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
            revive(world);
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
    world.map.sites[Team::Blue.index()]
}

/// The soldier who is planting or defusing the bomb now. Clients can tell it from a snapshot too.
pub fn bomb_user(world: &World) -> Option<PlayerId> {
    if world.bomb.progress <= 0.0 {
        return None;
    }
    match world.bomb.state {
        BombState::Carried(id) => Some(id),
        BombState::Planted { .. } => world
            .soldiers
            .iter()
            .filter(|s| s.alive && s.team != world.attackers && s.pos.distance(world.bomb.pos) < BOMB_REACH)
            .min_by(|a, b| a.pos.distance(world.bomb.pos).total_cmp(&b.pos.distance(world.bomb.pos)))
            .map(|s| s.id),
        _ => None,
    }
}

fn bomb(world: &mut World) {
    let site = site(world);
    let World { soldiers, bomb, events, map, attackers, .. } = world;
    let mut boom = false;
    let reach = |s: &crate::Soldier, pos: Vec2| s.alive && s.grounded && s.input.use_key && s.pos.distance(pos) < BOMB_REACH;
    match bomb.state {
        BombState::Loose => {
            // The ground under it can be blasted away or a floor can fall in.
            bomb.pos = resting_point(map, bomb.pos);
            let touches = |s: &crate::Soldier| (s.pos.x - bomb.pos.x).abs() < BOMB_REACH && bomb.pos.y > s.pos.y - 30.0 && bomb.pos.y < s.pos.y + s.height();
            if let Some(s) = soldiers.iter().find(|s| s.alive && s.team == *attackers && touches(s)) {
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
            crate::combat::kill(world, i, killer, None, None, ((center - pos).normalize_or(Vec2::Y) + Vec2::Y * 0.5) * 1700.0 * near);
        }
    }
    // The shock wave runs out along the ground and wrecks the houses next to the site too.
    let ring = [(0.0, 0.0, BOMB_CRATER), (-320.0, 50.0, 120.0), (320.0, 50.0, 120.0), (-600.0, 80.0, 90.0), (600.0, 80.0, 90.0)];
    let hits: Vec<_> = ring.iter().map(|&(dx, dy, radius)| crate::map::TerrainHit { pos: pos + Vec2::new(dx, dy), radius, power: BOMB_POWER }).collect();
    world.map.hit(&hits);
}

/// A building that fell in kills everyone inside it and leaves a cloud of dust nobody sees through.
pub(crate) fn crush(world: &mut World) {
    for (min, max) in std::mem::take(&mut world.map.fallen) {
        for k in [0.25, 0.75] {
            world.smokes.push(crate::Smoke { pos: Vec2::new(min.x + (max.x - min.x) * k, min.y + 40.0), left: crate::grenades::SMOKE_SECONDS });
        }
        for i in 0..world.soldiers.len() {
            let s = &world.soldiers[i];
            if s.alive && s.pos.x > min.x - WALL_REACH && s.pos.x < max.x + WALL_REACH && s.pos.y > min.y - 5.0 && s.pos.y < max.y {
                crate::combat::kill(world, i, None, None, None, Vec2::new(0.0, -300.0));
            }
        }
    }
}

/// The nearest dead teammate `s` can revive.
pub fn patient_of(world: &World, s: &crate::Soldier) -> Option<PlayerId> {
    world
        .soldiers
        .iter()
        .filter(|d| !d.alive && !d.new_joiner && d.team == s.team && d.pos.distance(s.pos) < REVIVE_REACH)
        .min_by(|a, b| a.pos.distance(s.pos).total_cmp(&b.pos.distance(s.pos)))
        .map(|d| d.id)
}

/// Who is reviving whom now: (reviver, patient). Clients can tell it from a snapshot too.
pub fn revivals(world: &World) -> Vec<(PlayerId, PlayerId)> {
    world
        .soldiers
        .iter()
        .filter(|s| s.alive && s.grounded)
        .filter_map(|s| patient_of(world, s).filter(|&p| world.soldier(p).is_some_and(|d| d.revive > 0.0)).map(|p| (s.id, p)))
        .collect()
}

/// A teammate holding E next to a body for `REVIVE_SECONDS` brings it back with half health.
fn revive(world: &mut World) {
    let bomb_user = bomb_user(world);
    let helping: Vec<(PlayerId, PlayerId)> = world
        .soldiers
        .iter()
        .filter(|s| s.alive && s.grounded && s.input.use_key && s.input.move_x == 0 && bomb_user != Some(s.id))
        .filter_map(|s| patient_of(world, s).map(|p| (s.id, p)))
        .collect();
    for i in 0..world.soldiers.len() {
        let d = &mut world.soldiers[i];
        if d.alive {
            continue;
        }
        if !helping.iter().any(|&(_, p)| p == d.id) {
            d.revive = 0.0;
            continue;
        }
        d.revive += DT / REVIVE_SECONDS;
        if d.revive < 1.0 {
            continue;
        }
        d.alive = true;
        d.health = REVIVE_HEALTH;
        d.revive = 0.0;
        d.vel = Vec2::ZERO;
        d.bleed = 0.0;
        d.flashed = 0.0;
        d.jet_fuel = 1.0;
        let (id, pos) = (d.id, d.pos);
        if !d.has_primary()
            && let Some(j) = (0..world.drops.len())
                .filter(|&j| !world.drops[j].weapon.kind.is_secondary() && world.drops[j].pos.distance(pos) < OWN_GUN_REACH)
                .min_by(|&a, &b| world.drops[a].pos.distance(pos).total_cmp(&world.drops[b].pos.distance(pos)))
        {
            let d = &mut world.soldiers[i];
            d.weapon = world.drops.remove(j).weapon;
            d.using_secondary = false;
        }
        world.events.push(Event::Spawned { id, pos });
    }
}

fn heal(world: &mut World) {
    let spots = &world.map.heal_spots;
    for s in world.soldiers.iter_mut().filter(|s| s.alive) {
        if spots.iter().any(|&p| s.pos.distance(p) < HEAL_REACH) {
            s.health = (s.health + HEAL_PER_SECOND * DT).min(crate::MAX_HEALTH);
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
    world.round_over_in = if match_decided(world) {
        MATCH_OVER_SECONDS
    } else if half_time(world) {
        HALF_TIME_SECONDS
    } else {
        ROUND_OVER_SECONDS
    };
    if let BombState::Planted { fuse } = world.bomb.state {
        let fuse = fuse.min(BOMB_LAST_SECONDS);
        world.bomb.state = BombState::Planted { fuse };
        world.round_over_in = world.round_over_in.max(fuse + 4.0);
    }
    world.events.push(Event::RoundOver { winner });
}

/// A team has won the match. True from the last round end until the next match starts.
pub fn match_decided(world: &World) -> bool {
    world.score.iter().any(|&s| s >= ROUNDS_TO_WIN)
}

/// The rounds of the first half are played. True from the half's last round end until the round after the switch ends.
pub fn half_time(world: &World) -> bool {
    world.score[0] + world.score[1] == HALF_ROUNDS
}

/// A fresh map. Survivors keep their weapons, the dead start with a pistol. A won match or the half resets the money.
fn new_round(world: &mut World) {
    let match_over = match_decided(world);
    let half = half_time(world);
    if match_over {
        world.score = [0, 0];
        world.attackers = Team::Red;
        for s in &mut world.soldiers {
            s.kills = 0;
            s.deaths = 0;
        }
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
    world.drops.clear();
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
    let pos = resting_point(&world.map, world.map.spawn_point(Team::Red, &mut world.rng));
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
    // Attackers always start in the left base. So at the half each team moves to the other side of the map.
    let side = if s.team == world.attackers { Team::Red } else { Team::Blue };
    s.pos = world.map.spawn_point(side, &mut world.rng);
    s.vel = Vec2::ZERO;
    s.health = crate::MAX_HEALTH;
    s.alive = true;
    s.bleed = 0.0;
    s.revive = 0.0;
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
        hold_e(&mut world, d, DEFUSE_SECONDS / 2.0);
        assert_eq!(bomb_user(&world), Some(d), "the defuser cannot shoot");
        hold_e(&mut world, d, DEFUSE_SECONDS / 2.0);
        assert_eq!(world.bomb.state, BombState::Defused);
        assert_eq!(world.score, [0, 1]);
        assert_eq!(world.soldier(a).unwrap().money, START_MONEY + PLANTER_MONEY + LOSS_MONEY + PLANTED_MONEY);
    }

    #[test]
    fn the_dead_wait_for_the_next_round_and_lose_their_primary() {
        let (mut world, a, d) = duel();
        world.soldier_mut(a).unwrap().weapon = WeaponState::new(WeaponKind::Rifle);
        world.soldier_mut(d).unwrap().weapon = WeaponState::new(WeaponKind::Ak);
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
        assert_eq!(world.soldier(d).unwrap().weapon.kind, WeaponKind::Ak, "a survivor keeps the gun");
        assert_eq!(world.bomb.state, BombState::Carried(a));
    }

    #[test]
    fn at_the_half_teams_swap_roles_and_spawn_sides() {
        let (mut world, a, d) = duel();
        let middle = world.map.width / 2.0;
        assert!(world.soldier(a).unwrap().pos.x < middle && world.soldier(d).unwrap().pos.x > middle);
        world.score = [HALF_ROUNDS - 1, 0];
        let i = world.soldiers.iter().position(|s| s.id == d).unwrap();
        crate::combat::kill(&mut world, i, Some(a), None, None, Vec2::ZERO);
        update(&mut world);
        assert!(half_time(&world));
        assert_eq!(world.round_over_in, HALF_TIME_SECONDS);
        for _ in 0..(HALF_TIME_SECONDS / DT) as u32 + 2 {
            update(&mut world);
        }
        assert_eq!(world.attackers, Team::Blue);
        assert!(world.soldier(a).unwrap().pos.x > middle, "the old attackers start on the right now");
        assert!(world.soldier(d).unwrap().pos.x < middle);
    }

    #[test]
    fn a_falling_building_crushes_who_is_inside() {
        let mut world = World::new(3);
        let id = world.add_player("inside", false);
        let b = world.map.buildings[0];
        let s = world.soldier_mut(id).unwrap();
        s.alive = true;
        s.pos = b.backdrop.0 + Vec2::new(40.0, 1.0);
        let feet: Vec<Vec2> = world.map.platforms.iter().filter(|p| p.building == Some(0) && p.points[0].y == b.footing).map(|p| (p.points[0] + p.points[2]) * 0.5).collect();
        for pos in feet {
            world.map.hit(&[crate::map::TerrainHit { pos, radius: 12.0, power: 1000.0 }]);
        }
        crush(&mut world);
        assert!(!world.soldier(id).unwrap().alive);
        assert_eq!(world.smokes.len(), 2);
    }

    #[test]
    fn a_planted_bomb_still_goes_off_when_the_defenders_are_all_dead() {
        let (mut world, a, d) = duel();
        world.soldier_mut(a).unwrap().pos = site(&world);
        hold_e(&mut world, a, PLANT_SECONDS);
        let i = world.soldiers.iter().position(|s| s.id == d).unwrap();
        crate::combat::kill(&mut world, i, Some(a), None, None, Vec2::ZERO);
        update(&mut world);
        assert_eq!(world.score, [1, 0]);
        let mut exploded = false;
        while world.round_over_in > DT {
            update(&mut world);
            exploded |= world.bomb.state == BombState::Exploded;
        }
        assert!(exploded, "the bomb goes off before the next round");
    }

    #[test]
    fn holding_e_at_a_fallen_teammate_revives_them_with_their_gun() {
        let (mut world, a, _) = duel();
        let mate = world.add_player("M", false);
        world.soldier_mut(mate).unwrap().team = world.soldier(a).unwrap().team;
        let at = world.soldier(a).unwrap().pos;
        let m = world.soldier_mut(mate).unwrap();
        (m.alive, m.new_joiner, m.pos, m.grounded) = (true, false, at + Vec2::new(20.0, 0.0), true);
        world.soldier_mut(a).unwrap().weapon = WeaponState::new(WeaponKind::Ak);
        let i = world.soldiers.iter().position(|s| s.id == a).unwrap();
        crate::combat::kill(&mut world, i, None, None, None, Vec2::ZERO);
        for _ in 0..30 {
            crate::drops::step(&mut world);
        }
        hold_e(&mut world, mate, REVIVE_SECONDS);
        let s = world.soldier(a).unwrap();
        assert!(s.alive);
        assert_eq!(s.health, REVIVE_HEALTH);
        assert_eq!(s.weapon.kind, WeaponKind::Ak);
    }
}

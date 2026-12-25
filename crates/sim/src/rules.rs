use crate::place::Place;
use crate::{Bounds, DT, Event, Map, Mods, PlayerId, Team, Vec2, WeaponKind, WeaponState, World};

/// Bots fill the game up to this many soldiers, five a side. Each human who joins takes a bot's place.
const MIN_SOLDIERS: usize = 10;
const HEAL_PER_SECOND: f32 = 6.0;
const HEAL_REACH: f32 = 45.0;
const SUPPLY_HEAL_PER_SECOND: f32 = 20.0;
const BOT_NAMES: [&str; 10] = ["Viper", "Hawk", "Ghost", "Rook", "Jinx", "Talon", "Echo", "Brick", "Dash", "Fang"];

pub const MAX_PER_TEAM: usize = 16;
pub const FREEZE_SECONDS: f32 = 7.0;
pub const ROUND_SECONDS: f32 = 480.0;
/// Round points that win the round. A team gains one a second for each FOB it holds more than the enemy.
pub const ROUND_POINTS: f32 = 250.0;
pub const ROUND_OVER_SECONDS: f32 = 15.0;
/// Longer breaks so everyone can read the scores and see the side switch.
pub const HALF_TIME_SECONDS: f32 = 18.0;
pub const MATCH_OVER_SECONDS: f32 = 20.0;
pub const ROUNDS_TO_WIN: u32 = 2;
/// Teams swap sides after this many rounds.
pub const HALF_ROUNDS: u32 = 1;
pub const RESPAWN_SECONDS: f32 = 5.0;
pub use crate::map::{FOB_REACH, FOBS};
/// Seconds one soldier needs to take a neutral FOB, or to make an enemy one neutral.
/// Each extra soldier over the enemy count goes faster, up to `MAX_CAPTURERS`.
const CAPTURE_SECONDS: f32 = 10.0;
const MAX_CAPTURERS: i32 = 3;
/// Paid to each soldier at a FOB when the team takes it.
pub const KILL_SCORE: u32 = 1;
/// Each soldier in the area when the FOB turns gets this many points.
pub const CAPTURE_SCORE: u32 = 3;
/// Flag patterns a round winner picks from. Pattern 0 is the side's own sign.
pub const FLAG_STYLES: u8 = 8;
/// Colours the pattern can take on the team's cloth.
pub const FLAG_COLORS: u8 = 6;

/// A team's flag: a premade pattern in one of a few colours, always on the team's own cloth.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Banner {
    pub style: u8,
    pub color: u8,
}
pub const REVIVE_SECONDS: f32 = 4.0;
pub const REVIVE_REACH: f32 = 45.0;
/// How far from the hands the body trails.
const DRAG_ARM: f32 = 22.0;
const REVIVE_HEALTH: f32 = crate::MAX_HEALTH * 0.5;
/// A revived soldier takes back its own gun if it lies this close to the body.
const OWN_GUN_REACH: f32 = 150.0;

/// Kill-spree points a soldier can hold. A kill or a capture adds one, death clears them.
pub const MAX_SPREE: u32 = 10;
/// Spree points an artillery strike costs.
pub const STRIKE_COST: u32 = 3;

/// Match rules that run before anything moves: bots, sectors, round ends and spawns.
pub fn update(world: &mut World) {
    fill_bots(world);
    if world.round_over_in > 0.0 {
        world.round_over_in -= DT;
        if world.round_over_in <= 0.0 {
            new_round(world);
        }
        return;
    }
    if world.freeze_left > 0.0 {
        world.freeze_left = (world.freeze_left - DT).max(0.0);
    } else {
        world.round_left = (world.round_left - DT).max(0.0);
        capture(world);
        hold(world);
        revive(world);
        drag(world);
    }
    heal(world);
    resupply(world);
    end_round_if_decided(world);
    respawn(world);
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
    let wanted = MIN_SOLDIERS.saturating_sub(humans);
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

/// +1 for Red, -1 for Blue: the end of `World::territory` each team pushes toward.
fn sign(team: Team) -> f32 {
    match team {
        Team::Red => 1.0,
        Team::Blue => -1.0,
    }
}

/// The FOB whose area holds this point.
pub fn fob_at(map: &Map, pos: Vec2) -> Option<usize> {
    map.fobs.iter().position(|f| (f.x - pos.x).abs() < FOB_REACH)
}

/// The team that holds the FOB, if one does.
pub fn owner(world: &World, k: usize) -> Option<Team> {
    [Team::Red, Team::Blue].into_iter().find(|&t| world.territory[k] == sign(t))
}

fn enemy_at(world: &World, k: usize, team: Team) -> bool {
    world.soldiers.iter().any(|s| s.alive && s.team != team && fob_at(&world.map, s.pos) == Some(k))
}

/// In the team's own base, or at one of its FOBs with no enemy there. Soldiers buy, heal and rearm there.
pub fn can_buy(world: &World, s: &crate::Soldier) -> bool {
    let (min, max) = world.map.bases[base_side(world, s.team).index()];
    let home = s.pos.x > min.x - 100.0 && s.pos.x < max.x + 100.0;
    s.alive && (home || fob_at(&world.map, s.pos).is_some_and(|k| owner(world, k) == Some(s.team) && !enemy_at(world, k, s.team)))
}

/// Supply points heal and fill up the spare ammo of everyone who stands in them.
fn resupply(world: &mut World) {
    let supplied: Vec<bool> = world.soldiers.iter().map(|s| can_buy(world, s)).collect();
    for (s, here) in world.soldiers.iter_mut().zip(supplied) {
        if !here {
            continue;
        }
        s.health = (s.health + SUPPLY_HEAL_PER_SECOND * DT).min(crate::MAX_HEALTH);
        (s.bleed, s.limp) = (0.0, 0.0);
        for w in [&mut s.weapon, &mut s.secondary] {
            w.spare = w.kind.full_spare();
        }
    }
}

/// The attackers' home is the left side, the Red base.
fn base_side(world: &World, team: Team) -> Team {
    if team == world.attackers { Team::Red } else { Team::Blue }
}

/// The side with more soldiers in a FOB area moves it toward their team. Even numbers hold it still.
fn capture(world: &mut World) {
    let mut lead = [0i32; FOBS];
    for s in world.soldiers.iter().filter(|s| s.alive) {
        if let Some(k) = fob_at(&world.map, s.pos) {
            lead[k] += sign(s.team) as i32;
        }
    }
    for (k, lead) in lead.into_iter().enumerate() {
        if lead == 0 {
            continue;
        }
        let team = if lead > 0 { Team::Red } else { Team::Blue };
        let before = world.territory[k];
        let push = lead.clamp(-MAX_CAPTURERS, MAX_CAPTURERS) as f32 * DT / CAPTURE_SECONDS;
        world.territory[k] = (before + push).clamp(-1.0, 1.0);
        if world.taken[k].is_some_and(|t| world.territory[k] * sign(t) <= 0.0) {
            world.taken[k] = None;
        }
        // An owner who only wins back the last bit has not taken it again.
        if world.territory[k] == sign(team) && world.taken[k] != Some(team) {
            world.taken[k] = Some(team);
            for s in world.soldiers.iter_mut().filter(|s| s.alive && s.team == team && fob_at(&world.map, s.pos) == Some(k)) {
                s.spree = (s.spree + 1).min(MAX_SPREE);
                s.score += CAPTURE_SCORE;
            }
            world.events.push(Event::Captured { fob: k as u8, team });
        }
    }
}

/// The ground under a point.
pub(crate) fn resting_point(map: &Map, pos: Vec2) -> Vec2 {
    map.floor_ray(pos + Vec2::Y * 4.0, pos - Vec2::Y * 4000.0).map_or(pos, |h| h.point)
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

/// Holding E on the move pulls the body along, so a wounded mate can be helped up behind cover.
fn drag(world: &mut World) {
    let pulls: Vec<(Vec2, PlayerId)> = world
        .soldiers
        .iter()
        .filter(|s| crate::movement::drags(&world.soldiers, s))
        .filter_map(|s| patient_of(world, s).map(|p| (s.pos, p)))
        .collect();
    for (at, id) in pulls {
        let body = world.soldiers.iter().position(|d| d.id == id).unwrap();
        let from = world.soldiers[body].pos;
        let x = at.x + (from.x - at.x).clamp(-DRAG_ARM, DRAG_ARM);
        if x != from.x {
            world.soldiers[body].pos = resting_point(&world.map, Vec2::new(x, from.y.max(at.y) + 14.0));
        }
    }
}

/// A teammate holding E next to a body for `REVIVE_SECONDS` brings it back with half health.
fn revive(world: &mut World) {
    let helping: Vec<(PlayerId, PlayerId)> = world
        .soldiers
        .iter()
        .filter(|s| s.alive && s.grounded && s.input.use_key && s.input.move_x == 0)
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
        (d.revive, d.waited) = (0.0, 0.0);
        d.vel = Vec2::ZERO;
        (d.bleed, d.limp) = (0.0, 0.0);
        d.flashed = 0.0;
        d.on_stairs = false;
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

/// The team that holds more FOBs gains round points: one a second for each FOB more than the enemy holds.
fn hold(world: &mut World) {
    let held = |team: Team| (0..FOBS).filter(|&k| owner(world, k) == Some(team)).count() as f32;
    let lead = held(Team::Red) - held(Team::Blue);
    let team = if lead > 0.0 { Team::Red } else { Team::Blue };
    let points = &mut world.round_points[team.index()];
    *points = (*points + lead.abs() * DT).min(ROUND_POINTS);
}

/// The first team to `ROUND_POINTS` wins. When the time is up, the team with more points wins.
/// An exact tie plays on until one team is ahead.
fn end_round_if_decided(world: &mut World) {
    let [red, blue] = world.round_points;
    if red.max(blue) < ROUND_POINTS && (world.round_left > 0.0 || red == blue) {
        return;
    }
    let winner = if red > blue { Team::Red } else { Team::Blue };
    world.score[winner.index()] += 1;
    world.round_over_in = if match_decided(world) {
        MATCH_OVER_SECONDS
    } else if half_time(world) {
        HALF_TIME_SECONDS
    } else {
        ROUND_OVER_SECONDS
    };
    // The winners' best human picks their flag. With no human on the team the old one stays.
    world.maker = world.soldiers.iter().filter(|s| s.team == winner && !s.is_bot).min_by_key(|s| std::cmp::Reverse(s.score)).map(|s| s.id);
    world.events.push(Event::RoundOver { winner });
}

/// True while `id` picks the team flag: during the round break and the freeze after it.
pub fn making(world: &World, id: PlayerId) -> bool {
    world.maker == Some(id) && (world.round_over_in > 0.0 || world.freeze_left > 0.0)
}

/// Sets the maker's team flag. False when `id` may not pick it now.
pub fn edit_banner(world: &mut World, id: PlayerId, banner: Banner) -> bool {
    let Some(team) = world.soldier(id).map(|s| s.team).filter(|_| making(world, id)) else { return false };
    world.banners[team.index()] = Banner { style: banner.style % FLAG_STYLES, color: banner.color % FLAG_COLORS };
    true
}

/// The name of the team's side.
pub fn team_name(world: &World, team: Team) -> &'static str {
    if team == world.attackers { "RED TEAM" } else { "BLUE TEAM" }
}

/// A team has won the match. True from the last round end until the next match starts.
pub fn match_decided(world: &World) -> bool {
    world.score.iter().any(|&s| s >= ROUNDS_TO_WIN)
}

/// The rounds of the first half are played. True from the half's last round end until the round after the switch ends.
pub fn half_time(world: &World) -> bool {
    world.score[0] + world.score[1] == HALF_ROUNDS
}

/// A fresh map. Survivors keep their weapons, the dead start with a pistol. A won match or the half clears the spree points.
fn new_round(world: &mut World) {
    let match_over = match_decided(world);
    let half = half_time(world);
    if match_over {
        world.score = [0, 0];
        world.attackers = Team::Red;
        for s in &mut world.soldiers {
            s.kills = 0;
            s.deaths = 0;
            s.score = 0;
        }
    } else if half {
        world.attackers = world.attackers.other();
    }
    if match_over || half {
        for s in &mut world.soldiers {
            s.spree = 0;
            s.alive = false;
        }
    }
    // Never the same battlefield twice in a row.
    let last = Place::of(world.map.seed);
    let seed = std::iter::repeat_with(|| world.rng.u64(..)).find(|&s| Place::of(s) != last).unwrap();
    world.map = Map::generate(seed);
    world.emplacements = crate::emplacements::build(&world.map);
    for s in &mut world.soldiers {
        s.mount = None;
    }
    world.water = crate::water::initial_depth(&world.map);
    (world.train, world.dam) = (world.map.track.map(|_| Default::default()), crate::dam::of(&world.map));
    world.bounds = Bounds { left: 0.0, right: world.map.width, target_left: 0.0, target_right: world.map.width };
    world.bullets.clear();
    world.drops.clear();
    world.grenades.clear();
    world.strikes.clear();
    world.stray_in = crate::artillery::FIRST_STRAY;
    world.pending.clear();
    world.freeze_left = FREEZE_SECONDS;
    world.round_left = ROUND_SECONDS;
    world.round_over_in = 0.0;
    world.territory = [0.0; FOBS];
    world.taken = [None; FOBS];
    world.round_points = [0.0; 2];
    for i in 0..world.soldiers.len() {
        let s = &mut world.soldiers[i];
        if s.alive {
            s.weapon = WeaponState::fitted(s.weapon.kind, &s.fits);
            s.secondary = WeaponState::fitted(s.secondary.kind, &s.fits);
        } else {
            s.strip();
        }
        spawn(world, i);
    }
}

/// New players spawn at once. The dead come back in their base after `RESPAWN_SECONDS`: bots by themselves, players on a click.
fn respawn(world: &mut World) {
    for i in 0..world.soldiers.len() {
        let s = &mut world.soldiers[i];
        if s.alive {
            continue;
        }
        s.respawn_in = (s.respawn_in - DT).max(0.0);
        let clicked = s.input.fire && !s.prev_input.fire;
        if s.new_joiner || (s.respawn_in <= 0.0 && (s.is_bot || clicked)) {
            s.fire_locked = clicked;
            s.strip();
            spawn(world, i);
        }
    }
}

fn spawn(world: &mut World, i: usize) {
    world.soldiers[i].new_joiner = false;
    let side = base_side(world, world.soldiers[i].team);
    let pos = world.map.spawn_point(side, &mut world.rng);
    let s = &mut world.soldiers[i];
    s.pos = pos;
    s.vel = Vec2::ZERO;
    s.health = crate::MAX_HEALTH;
    s.alive = true;
    (s.bleed, s.limp) = (0.0, 0.0);
    (s.revive, s.waited) = (0.0, 0.0);
    s.recoil = 0.0;
    s.on_stairs = false;
    if s.is_bot {
        bot_buys(s, &mut world.rng);
    } else {
        let kit = s.kit;
        if kit.primary != WeaponKind::Pistol && !s.has_primary() {
            s.weapon = WeaponState::fitted(kit.primary, &s.fits);
        }
        if kit.secondary != s.secondary.kind {
            s.secondary = WeaponState::fitted(kit.secondary, &s.fits);
        }
    }
    // Everyone gets one grenade of each kind. They are not bought.
    for n in &mut s.grenades {
        *n = (*n).max(1);
    }
    s.using_secondary = !s.has_primary();
    world.events.push(Event::Spawned { id: s.id, pos: s.pos });
}

/// Bots pick a primary and its parts at random.
fn bot_buys(s: &mut crate::Soldier, rng: &mut fastrand::Rng) {
    if !s.has_primary() {
        let kind = WeaponKind::PRIMARIES[rng.usize(..WeaponKind::PRIMARIES.len())];
        // Parts change nothing in the luck of the round.
        let mut own = fastrand::Rng::with_seed(s.id as u64 * 31 + s.deaths as u64);
        s.fits[kind as usize] = Mods::EVERY.iter().filter(|&&m| kind.takes(m)).fold(Mods::NONE, |all, &m| if own.f32() < 0.35 { all.toggle(m) } else { all });
        s.weapon = WeaponState::fitted(kind, &s.fits);
        s.using_secondary = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bots(world: &World) -> usize {
        world.soldiers.iter().filter(|s| s.is_bot).count()
    }

    #[test]
    fn bots_fill_five_a_side_and_each_human_takes_a_bots_place() {
        let mut world = World::new(1);
        world.add_player("Kaarel", false);
        update(&mut world);
        assert_eq!(bots(&world), 9);
        assert_eq!((team_size(&world, Team::Red), team_size(&world, Team::Blue)), (5, 5));
        for n in 0..3 {
            world.add_player(&format!("h{n}"), false);
            update(&mut world);
        }
        assert_eq!(bots(&world), 6);
        assert_eq!((team_size(&world, Team::Red), team_size(&world, Team::Blue)), (5, 5));
        for n in 3..10 {
            world.add_player(&format!("h{n}"), false);
            update(&mut world);
        }
        assert_eq!(bots(&world), 0);
        assert_eq!(world.soldiers.len(), 11);
    }

    /// A 1 v 1 after the freeze: A is Red on the left, D is Blue on the right.
    #[test]
    fn picked_gear_comes_back_after_death_and_can_be_changed_while_dead() {
        let (mut world, a, _) = duel();
        assert_eq!(crate::shop::buy_weapon(&mut world, a, WeaponKind::Ak), Ok(()));
        let i = world.soldiers.iter().position(|s| s.id == a).unwrap();
        crate::combat::kill(&mut world, i, None, None, None, None, Vec2::ZERO);
        spawn(&mut world, i);
        assert_eq!(world.soldiers[i].weapon.kind, WeaponKind::Ak, "the dropped gun comes back");
        crate::combat::kill(&mut world, i, None, None, None, None, Vec2::ZERO);
        assert_eq!(crate::shop::buy_weapon(&mut world, a, WeaponKind::Sniper), Ok(()));
        spawn(&mut world, i);
        assert_eq!(world.soldiers[i].weapon.kind, WeaponKind::Sniper);
    }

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

    fn put_at_fob(world: &mut World, id: crate::PlayerId, k: usize) {
        world.soldier_mut(id).unwrap().pos.x = world.map.fobs[k].x;
    }

    #[test]
    fn a_lone_soldier_takes_a_fob_and_earns_a_spree_point() {
        let (mut world, a, _) = duel();
        put_at_fob(&mut world, a, 1);
        let mut captured = false;
        for _ in 0..(CAPTURE_SECONDS / DT) as u32 + 2 {
            update(&mut world);
            captured |= world.events.iter().any(|e| matches!(e, Event::Captured { team: Team::Red, .. }));
        }
        assert!(captured);
        assert_eq!(owner(&world, 1), Some(Team::Red));
        assert_eq!(world.soldier(a).unwrap().spree, 1);
        assert_eq!(world.soldier(a).unwrap().score, CAPTURE_SCORE);

        world.territory[1] = 0.9;
        world.events.clear();
        for _ in 0..(CAPTURE_SECONDS / DT) as u32 / 5 {
            update(&mut world);
        }
        assert_eq!(owner(&world, 1), Some(Team::Red));
        assert!(!world.events.iter().any(|e| matches!(e, Event::Captured { .. })), "it was theirs all the time");
        assert_eq!(world.soldier(a).unwrap().spree, 1);
    }

    #[test]
    fn even_numbers_hold_a_fob_still() {
        let (mut world, a, d) = duel();
        put_at_fob(&mut world, a, 2);
        put_at_fob(&mut world, d, 2);
        world.territory[2] = 0.5;
        update(&mut world);
        assert_eq!(world.territory[2], 0.5);
    }

    #[test]
    fn when_time_is_up_more_round_points_win_and_a_tie_plays_on() {
        let (mut world, a, d) = duel();
        world.round_left = DT;
        update(&mut world);
        assert_eq!(world.score, [0, 0], "even points play on");
        world.round_points = [10.0, 40.0];
        update(&mut world);
        assert_eq!(world.score, [0, 1]);
        let flag = Banner { style: 3, color: 9 };
        assert!(!edit_banner(&mut world, a, flag), "the losers do not pick");
        assert!(edit_banner(&mut world, d, flag));
        let team = world.soldier(d).unwrap().team;
        assert_eq!(world.banners[team.index()], Banner { style: 3, color: 9 % FLAG_COLORS });
        world.round_over_in = 0.0;
        world.freeze_left = 0.0;
        assert!(!edit_banner(&mut world, d, flag), "not once the next round is on");
    }

    #[test]
    fn holding_more_fobs_gains_round_points_and_the_first_to_the_goal_wins() {
        let (mut world, _, _) = duel();
        world.territory = [1.0, 1.0, -1.0, 0.0, 0.0];
        update(&mut world);
        assert_eq!(world.round_points, [DT, 0.0], "one FOB more: one point a second");
        world.round_points[0] = ROUND_POINTS - DT * 0.5;
        update(&mut world);
        assert_eq!(world.score, [1, 0]);
    }

    #[test]
    fn the_dead_respawn_on_a_click_in_their_base_without_their_primary() {
        let (mut world, a, d) = duel();
        world.territory = [1.0, 1.0, 0.0, -1.0, -1.0];
        world.soldier_mut(a).unwrap().weapon = WeaponState::new(WeaponKind::Rifle);
        let i = world.soldiers.iter().position(|s| s.id == a).unwrap();
        crate::combat::kill(&mut world, i, Some(d), None, None, None, Vec2::ZERO);
        world.soldier_mut(a).unwrap().input.fire = true;
        for _ in 0..(RESPAWN_SECONDS / DT) as u32 - 1 {
            update(&mut world);
        }
        assert!(!world.soldier(a).unwrap().alive, "not before the delay");
        world.soldier_mut(a).unwrap().input.fire = false;
        for _ in 0..30 {
            update(&mut world);
        }
        assert!(!world.soldier(a).unwrap().alive, "only on a click");
        world.soldier_mut(a).unwrap().input = crate::Input { fire: true, select: 1, ..Default::default() };
        update(&mut world);
        let s = world.soldier(a).unwrap();
        assert!(s.alive && !s.has_primary());
        let (min, max) = world.map.bases[base_side(&world, s.team).index()];
        assert!(s.pos.x > min.x - 100.0 && s.pos.x < max.x + 100.0, "in the base, not at the held FOB");
        let ammo = s.secondary.ammo;
        let fire = crate::Input { fire: true, ..Default::default() };
        for _ in 0..30 {
            world.set_input(a, fire);
            world.step();
        }
        assert_eq!(world.soldier(a).unwrap().secondary.ammo, ammo, "the respawn click does not shoot");
        world.set_input(a, crate::Input::default());
        world.step();
        world.set_input(a, fire);
        world.step();
        assert!(world.soldier(a).unwrap().secondary.ammo < ammo, "the next click does");
    }

    #[test]
    fn a_held_fob_heals_and_refills_spare_ammo_and_a_contested_one_does_not() {
        let (mut world, a, d) = duel();
        world.territory = [1.0, 1.0, 0.0, -1.0, -1.0];
        let fob = world.map.fobs[1];
        let s = world.soldier_mut(a).unwrap();
        s.pos = fob;
        s.health = 50.0;
        s.secondary.spare = 0;
        update(&mut world);
        let s = world.soldier(a).unwrap();
        assert!(s.health > 50.0 && s.secondary.spare == WeaponKind::Pistol.full_spare());
        let s = world.soldier_mut(a).unwrap();
        s.health = 50.0;
        s.secondary.spare = 0;
        world.soldier_mut(d).unwrap().pos = fob + Vec2::X * 50.0;
        update(&mut world);
        let s = world.soldier(a).unwrap();
        assert!(s.health == 50.0 && s.secondary.spare == 0, "an enemy in the yard cuts supply");
    }

    #[test]
    fn at_the_half_teams_swap_sides() {
        let (mut world, a, d) = duel();
        let middle = world.map.width / 2.0;
        assert!(world.soldier(a).unwrap().pos.x < middle && world.soldier(d).unwrap().pos.x > middle);
        world.score = [HALF_ROUNDS - 1, 0];
        world.round_points = [ROUND_POINTS, 0.0];
        update(&mut world);
        assert!(half_time(&world));
        assert_eq!(world.round_over_in, HALF_TIME_SECONDS);
        for _ in 0..(HALF_TIME_SECONDS / DT) as u32 + 2 {
            update(&mut world);
        }
        assert_eq!(world.attackers, Team::Blue);
        assert!(world.soldier(a).unwrap().pos.x > middle, "Red starts on the right now");
        assert!(world.soldier(d).unwrap().pos.x < middle);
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
        crate::combat::kill(&mut world, i, None, None, None, None, Vec2::ZERO);
        for _ in 0..30 {
            crate::drops::step(&mut world);
        }
        hold_e(&mut world, mate, REVIVE_SECONDS);
        let s = world.soldier(a).unwrap();
        assert!(s.alive);
        assert!((s.health - REVIVE_HEALTH).abs() < 1.0, "the base heals a little in the same tick");
        assert_eq!(s.weapon.kind, WeaponKind::Ak);
    }
}

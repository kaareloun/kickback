use crate::{Bounds, DT, Event, Map, PlayerId, Team, Vec2, WeaponKind, WeaponState, World};

const BOT_COUNT: usize = 5;
const MIN_HUMANS_WITHOUT_BOTS: usize = 2;
const HEAL_PER_SECOND: f32 = 6.0;
const HEAL_REACH: f32 = 45.0;
const SUPPLY_HEAL_PER_SECOND: f32 = 20.0;
const BOT_NAMES: [&str; 10] = ["Viper", "Hawk", "Ghost", "Rook", "Jinx", "Talon", "Echo", "Brick", "Dash", "Fang"];

pub const MAX_PER_TEAM: usize = 16;
pub const FREEZE_SECONDS: f32 = 7.0;
pub const ROUND_SECONDS: f32 = 480.0;
/// Round points that win the round. A team gains one a second for each FOB it holds more than the enemy.
pub const ROUND_POINTS: f32 = 250.0;
pub const ROUND_OVER_SECONDS: f32 = 9.0;
/// Longer breaks so everyone can read the scores and see the side switch.
pub const HALF_TIME_SECONDS: f32 = 14.0;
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
pub const FLAG_W: usize = 16;
pub const FLAG_H: usize = 10;
/// One bit per cell of a drawn flag, row by row from the top, the pole on the left.
pub type FlagArt = [u8; FLAG_W * FLAG_H / 8];
/// Longest team name, the same as a player name.
pub const MAX_TEXT: usize = 16;

/// What a team made of itself: its flag and name. An empty part shows the default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Banner {
    pub flag: Option<FlagArt>,
    pub name: String,
}

/// The parts of a banner. The best player of the winning team draws the flag, the second names
/// the team. Alone, the best one makes both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Flag,
    Name,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Flag(FlagArt),
    Name(String),
}

impl Edit {
    pub fn part(&self) -> Part {
        match self {
            Edit::Flag(_) => Part::Flag,
            Edit::Name(_) => Part::Name,
        }
    }
}
pub const REVIVE_SECONDS: f32 = 4.0;
pub const REVIVE_REACH: f32 = 45.0;
const REVIVE_HEALTH: f32 = crate::MAX_HEALTH * 0.5;
/// A revived soldier takes back its own gun if it lies this close to the body.
const OWN_GUN_REACH: f32 = 150.0;
/// A falling building also crushes who stands in its doorways.
const WALL_REACH: f32 = 25.0;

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
        s.bleed = 0.0;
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
        if world.territory[k] == sign(team) && before != sign(team) {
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
    map.raycast(pos + Vec2::Y * 4.0, pos - Vec2::Y * 4000.0).map_or(pos, |h| h.point)
}

/// A building that fell in kills everyone inside it.
pub(crate) fn crush(world: &mut World) {
    for (min, max) in std::mem::take(&mut world.map.fallen) {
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
        d.revive = 0.0;
        d.vel = Vec2::ZERO;
        d.bleed = 0.0;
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
    // The winners' best humans make their banner. With no human on the team the old one stays.
    let mut best: Vec<&crate::Soldier> = world.soldiers.iter().filter(|s| s.team == winner && !s.is_bot).collect();
    best.sort_by_key(|s| std::cmp::Reverse(s.score));
    world.makers = [0, 1].map(|k| best.get(k).or(best.first()).map(|s| s.id));
    world.events.push(Event::RoundOver { winner });
}

/// True while `id` may make that part of the team banner: during the round break and the freeze after it.
pub fn making(world: &World, id: PlayerId, part: Part) -> bool {
    world.makers[part as usize] == Some(id) && (world.round_over_in > 0.0 || world.freeze_left > 0.0)
}

/// True while `id` makes any part of the banner.
pub fn making_any(world: &World, id: PlayerId) -> bool {
    [Part::Flag, Part::Name].into_iter().any(|p| making(world, id, p))
}

/// Applies a maker's edit to their team banner. False when `id` may not make that part now.
pub fn edit_banner(world: &mut World, id: PlayerId, edit: Edit) -> bool {
    let Some(team) = world.soldier(id).map(|s| s.team).filter(|_| making(world, id, edit.part())) else { return false };
    let banner = &mut world.banners[team.index()];
    match edit {
        Edit::Flag(art) => banner.flag = Some(art),
        Edit::Name(text) => banner.name = clean(&text),
    }
    true
}

/// Capitals, digits and a little punctuation, so a name reads the same in every font and stays short.
pub fn clean(text: &str) -> String {
    let kept: String = text.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric() || " !?'.-".contains(*c)).take(MAX_TEXT).collect();
    kept.trim().to_string()
}

/// The team's own name, else the name of its side.
pub fn team_name(world: &World, team: Team) -> String {
    let own = &world.banners[team.index()].name;
    if !own.is_empty() {
        own.clone()
    } else if team == world.attackers {
        "RED TEAM".to_string()
    } else {
        "BLUE TEAM".to_string()
    }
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
    let seed = world.rng.u64(..);
    world.map = Map::generate(seed);
    world.water = crate::water::initial_depth(&world.map);
    world.bounds = Bounds { left: 0.0, right: world.map.width, target_left: 0.0, target_right: world.map.width };
    world.bullets.clear();
    world.drops.clear();
    world.grenades.clear();
    world.strikes.clear();
    world.freeze_left = FREEZE_SECONDS;
    world.round_left = ROUND_SECONDS;
    world.round_over_in = 0.0;
    world.territory = [0.0; FOBS];
    world.round_points = [0.0; 2];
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
    s.bleed = 0.0;
    s.revive = 0.0;
    s.recoil = 0.0;
    s.on_stairs = false;
    if s.is_bot {
        bot_buys(s, &mut world.rng);
    } else {
        let kit = s.kit;
        if kit.primary != WeaponKind::Pistol && !s.has_primary() {
            s.weapon = WeaponState::new(kit.primary);
        }
        if kit.secondary != s.secondary.kind && s.secondary.kind.price() == 0 {
            s.secondary = WeaponState::new(kit.secondary);
        }
        for (have, want) in s.grenades.iter_mut().zip(kit.grenades) {
            *have = (*have).max(want);
        }
    }
    s.using_secondary = !s.has_primary();
    world.events.push(Event::Spawned { id: s.id, pos: s.pos });
}

/// Bots pick a free primary at random. They throw no grenades.
fn bot_buys(s: &mut crate::Soldier, rng: &mut fastrand::Rng) {
    if !s.has_primary() {
        let free: Vec<WeaponKind> = WeaponKind::PRIMARIES.into_iter().filter(|k| k.price() == 0).collect();
        s.weapon = WeaponState::new(free[rng.usize(..free.len())]);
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

    /// A 1 v 1 after the freeze: A is Red on the left, D is Blue on the right.
    #[test]
    fn picked_gear_comes_back_after_death_and_can_be_changed_while_dead() {
        let (mut world, a, _) = duel();
        assert_eq!(crate::shop::buy_weapon(&mut world, a, WeaponKind::Ak), Ok(()));
        let i = world.soldiers.iter().position(|s| s.id == a).unwrap();
        crate::combat::kill(&mut world, i, None, None, None, Vec2::ZERO);
        spawn(&mut world, i);
        assert_eq!(world.soldiers[i].weapon.kind, WeaponKind::Ak, "the dropped gun comes back");
        crate::combat::kill(&mut world, i, None, None, None, Vec2::ZERO);
        assert_eq!(crate::shop::buy_weapon(&mut world, a, WeaponKind::Shotgun), Ok(()));
        assert_eq!(crate::shop::buy_weapon(&mut world, a, WeaponKind::Minigun), Err(crate::shop::BuyError::NotBuyTime), "rewards only alive");
        spawn(&mut world, i);
        assert_eq!(world.soldiers[i].weapon.kind, WeaponKind::Shotgun);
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
        let art = [0b1010_0101; 20];
        assert!(!edit_banner(&mut world, a, Edit::Flag(art)), "the losers do not draw");
        assert!(edit_banner(&mut world, d, Edit::Flag(art)));
        assert!(edit_banner(&mut world, d, Edit::Name("wolves <3".into())), "the only winner makes every part");
        let team = world.soldier(d).unwrap().team;
        assert_eq!((world.banners[team.index()].flag, team_name(&world, team).as_str()), (Some(art), "WOLVES 3"));
        world.round_over_in = 0.0;
        world.freeze_left = 0.0;
        assert!(!edit_banner(&mut world, d, Edit::Name("late".into())), "not once the next round is on");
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
        crate::combat::kill(&mut world, i, Some(d), None, None, Vec2::ZERO);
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
        assert!((s.health - REVIVE_HEALTH).abs() < 1.0, "the base heals a little in the same tick");
        assert_eq!(s.weapon.kind, WeaponKind::Ak);
    }
}

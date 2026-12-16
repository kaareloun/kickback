use crate::{Bounds, DT, Event, Map, Team, World};

const RESPAWN_SECONDS: f32 = 3.0;
const BOT_COUNT: usize = 5;
const MIN_HUMANS_WITHOUT_BOTS: usize = 5;
const FLAG_RETURN_SECONDS: f32 = 15.0;
/// How close a soldier's feet must come to a flag to touch it.
const FLAG_TOUCH: f32 = 40.0;
pub const CAPTURES_TO_WIN: u32 = 3;
pub const ROUND_OVER_SECONDS: f32 = 10.0;
const HEAL_PER_SECOND: f32 = 6.0;
const HEAL_REACH: f32 = 45.0;
const BOT_NAMES: [&str; 10] = ["Viper", "Hawk", "Ghost", "Rook", "Jinx", "Talon", "Echo", "Brick", "Dash", "Fang"];

pub const MAX_PER_TEAM: usize = 16;
pub const ROUND_SECONDS: f32 = 600.0;

/// Match rules that run before anything moves: bot count, flags, rounds and respawns.
pub fn update(world: &mut World) {
    fill_bots(world);
    if world.round_over_in > 0.0 {
        world.round_over_in -= DT;
        if world.round_over_in <= 0.0 {
            new_round(world);
        }
    } else {
        world.round_left -= DT;
        flags(world);
        heal(world);
        end_round_if_decided(world);
    }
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
        moved.respawn_in = 0.0;
    }
}

fn flags(world: &mut World) {
    for flag in &mut world.flags {
        let Some(id) = flag.carrier else {
            if flag.return_in > 0.0 {
                flag.return_in -= DT;
                if flag.return_in <= 0.0 {
                    flag.pos = flag.home;
                    flag.return_in = 0.0;
                    world.events.push(Event::FlagReturned { flag: flag.team });
                }
            }
            continue;
        };
        match world.soldiers.iter().find(|s| s.id == id && s.alive) {
            Some(s) => flag.pos = s.pos,
            None => {
                let pos = world.soldiers.iter().find(|s| s.id == id).map_or(flag.pos, |s| s.pos);
                flag.pos = pos;
                flag.carrier = None;
                flag.return_in = FLAG_RETURN_SECONDS;
                world.events.push(Event::FlagDropped { flag: flag.team, pos });
            }
        }
    }
    for s in world.soldiers.iter().filter(|s| s.alive) {
        let (own, enemy) = (s.team.index(), s.team.other().index());
        let touches = |pos: glam::Vec2| s.pos.distance(pos) < FLAG_TOUCH;
        let flag = &mut world.flags[enemy];
        if flag.carrier.is_none() && touches(flag.pos) {
            flag.carrier = Some(s.id);
            flag.return_in = 0.0;
            world.events.push(Event::FlagTaken { flag: flag.team, by: s.id });
        }
        let home = &mut world.flags[own];
        if home.return_in > 0.0 && touches(home.pos) {
            home.pos = home.home;
            home.return_in = 0.0;
            world.events.push(Event::FlagReturned { flag: home.team });
        }
        let at_home = home.carrier.is_none() && home.return_in == 0.0;
        if at_home && touches(home.home) && world.flags[enemy].carrier == Some(s.id) {
            let flag = &mut world.flags[enemy];
            flag.carrier = None;
            flag.pos = flag.home;
            world.score[own] += 1;
            world.events.push(Event::FlagCaptured { flag: flag.team, by: s.id });
        }
    }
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
    let [red, blue] = world.score;
    if red.max(blue) < CAPTURES_TO_WIN && world.round_left > 0.0 {
        return;
    }
    let winner = match red.cmp(&blue) {
        std::cmp::Ordering::Greater => Some(Team::Red),
        std::cmp::Ordering::Less => Some(Team::Blue),
        std::cmp::Ordering::Equal => None,
    };
    world.round_over_in = ROUND_OVER_SECONDS;
    world.events.push(Event::RoundOver { winner });
}

/// A fresh map sized for the current players. Everyone respawns at their base this tick and keeps their money.
fn new_round(world: &mut World) {
    let seed = world.rng.u64(..);
    world.map = Map::generate(seed);
    world.bounds = Bounds { left: 0.0, right: world.map.width, target_left: 0.0, target_right: world.map.width };
    world.flags = crate::home_flags(&world.map);
    world.bullets.clear();
    world.grenades.clear();
    world.score = [0, 0];
    world.round_left = ROUND_SECONDS;
    world.round_over_in = 0.0;
    for s in &mut world.soldiers {
        s.alive = false;
        s.respawn_in = 0.0;
        s.awaits_respawn_press = false;
    }
}

fn respawn(world: &mut World) {
    for s in world.soldiers.iter_mut().filter(|s| !s.alive) {
        s.respawn_in = (s.respawn_in - DT).max(0.0);
        if s.respawn_in <= 0.0 && (!s.awaits_respawn_press || s.input.respawn) {
            s.awaits_respawn_press = false;
            s.pos = world.map.spawn_point(s.team, &mut world.rng);
            s.vel = glam::Vec2::ZERO;
            s.health = 100.0;
            s.alive = true;
            s.bleed = 0.0;
            s.recoil = 0.0;
            s.jet_fuel = 1.0;
            s.weapon = crate::WeaponState::new(s.loadout.primary);
            s.secondary = crate::WeaponState::new(s.loadout.secondary);
            s.using_secondary = false;
            s.grenades = crate::GRENADES_PER_LIFE;
            s.respawn_in = RESPAWN_SECONDS;
            world.events.push(Event::Spawned { id: s.id, pos: s.pos });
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
    fn six_humans_play_without_bots() {
        let mut world = World::new(1);
        world.add_player("h0", false);
        update(&mut world);
        for i in 1..6 {
            world.add_player(&format!("h{i}"), false);
        }
        update(&mut world);
        assert_eq!(bots(&world), 0);
        assert!(team_size(&world, Team::Red).abs_diff(team_size(&world, Team::Blue)) <= 1);
    }


    #[test]
    fn carrying_the_enemy_flag_home_scores() {
        let mut world = World::new(3);
        let id = world.add_player("A", false);
        update(&mut world);
        let team = world.soldier(id).unwrap().team;
        let enemy_flag = world.flags[team.other().index()].home;
        world.soldier_mut(id).unwrap().pos = enemy_flag;
        update(&mut world);
        assert_eq!(world.flags[team.other().index()].carrier, Some(id));
        world.soldier_mut(id).unwrap().pos = world.flags[team.index()].home;
        update(&mut world);
        assert_eq!(world.score[team.index()], 1);
        assert_eq!(world.flags[team.other().index()].pos, enemy_flag);
    }
}

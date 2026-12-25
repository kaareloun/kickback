//! Fixed guns at each FOB: a minigun nest and a mortar pit. E next to one mans it, E again leaves it.
//! While manned the gun moves into the soldier, so `Soldier::held` and everything that reads it see that gun.

use crate::{Event, Map, Vec2, WeaponKind, WeaponState, World, map::FOBS};

/// How far from the gun a soldier may stand to man it.
pub const MAN_REACH: f32 = 45.0;
/// Offsets from the FOB pole. The supply hut stands right of the pole and the crates left of it.
const SPOTS: [(WeaponKind, f32); 2] = [(WeaponKind::Minigun, -190.0), (WeaponKind::Mortar, 200.0)];
/// Guns of the FOBs. The two on the train come after them.
pub const COUNT: usize = FOBS * SPOTS.len();
pub const MOST: usize = COUNT + 2;
/// The mortar never fires flatter or steeper than this, in radians from the ground.
const MORTAR_FLAT: f32 = 0.8;
const MORTAR_STEEP: f32 = 1.48;

#[derive(Clone, Debug)]
pub struct Emplacement {
    pub kind: WeaponKind,
    pub x: f32,
    /// The car of the train it stands on.
    pub car: Option<usize>,
    /// The gun while nobody mans it. It keeps its heat and magazine between crews.
    pub gun: Option<WeaponState>,
}

impl Emplacement {
    /// Deep under the map while its train is away.
    pub fn pos(&self, map: &Map) -> Vec2 {
        if let Some(car) = self.car {
            return crate::train::gun_at(map, car).unwrap_or(Vec2::new(0.0, -1e5));
        }
        Vec2::new(self.x, map.ground_height(self.x))
    }
}

/// The gun a soldier mans and which emplacement it belongs to.
#[derive(Clone, Debug)]
pub struct Mount {
    pub at: u8,
    pub gun: WeaponState,
}

pub fn build(map: &Map) -> Vec<Emplacement> {
    let new = |kind, x, car| Emplacement { kind, x, car, gun: Some(WeaponState::new(kind)) };
    let cars = map.track.map(|_| [0, crate::train::CARS - 1]);
    let on_train = cars.into_iter().flatten().map(|car| new(WeaponKind::Minigun, map.width * 0.5, Some(car)));
    map.fobs.iter().flat_map(|f| SPOTS.map(|(kind, dx)| new(kind, f.x + dx, None))).chain(on_train).collect()
}

/// Puts a manned gun back, as when its crew dies or leaves.
pub fn leave(world: &mut World, i: usize) {
    if let Some(m) = world.soldiers[i].mount.take() {
        world.emplacements[m.at as usize].gun = Some(m.gun);
    }
}

pub fn step(world: &mut World) {
    for i in 0..world.soldiers.len() {
        let s = &world.soldiers[i];
        if !(s.input.use_key && !s.prev_input.use_key) || !s.alive {
            continue;
        }
        if s.mount.is_some() {
            leave(world, i);
            continue;
        }
        // E also picks up guns and revives. Those win when one is in reach.
        let busy = crate::rules::patient_of(world, s).is_some()
            || world.drops.iter().any(|d| d.pos.distance(s.pos + Vec2::Y * 10.0) < crate::drops::PICKUP_REACH);
        let near = |e: &Emplacement| e.gun.is_some() && e.pos(&world.map).distance(s.pos) < MAN_REACH;
        let Some(at) = world.emplacements.iter().position(near).filter(|_| s.grounded && !busy && !s.hands_busy()) else { continue };
        let pos = world.emplacements[at].pos(&world.map);
        let mut gun = world.emplacements[at].gun.take().expect("near() checked it");
        gun.spare = gun.kind.full_spare();
        let s = &mut world.soldiers[i];
        (s.pos, s.vel, s.holding, s.prone, s.crouching) = (pos, Vec2::ZERO, None, false, false);
        s.mount = Some(Mount { at: at as u8, gun });
        world.events.push(Event::GunPickedUp { id: s.id });
    }
}

/// The launch velocity of a mortar shell that comes down on `target`: the high arc, as a mortar fires.
/// Past the longest range it fires as far as it can.
pub fn mortar_launch(from: Vec2, target: Vec2, speed: f32, gravity: f32) -> Vec2 {
    let (dx, dy) = (target.x - from.x, target.y - from.y);
    let side = if dx < 0.0 { -1.0 } else { 1.0 };
    let v2 = speed * speed;
    let disc = v2 * v2 - gravity * (gravity * dx * dx + 2.0 * dy * v2);
    let up = if disc < 0.0 { std::f32::consts::FRAC_PI_4 } else { ((v2 + disc.sqrt()) / (gravity * dx.abs().max(1.0))).atan() };
    let up = up.clamp(MORTAR_FLAT, MORTAR_STEEP);
    Vec2::new(side * up.cos(), up.sin()) * speed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DT, Team};

    #[test]
    fn e_mans_the_mortar_and_its_shell_lands_where_the_soldier_aims() {
        let mut world = World::new(1);
        world.map = Map::flat(world.map.width, 0.0);
        world.emplacements = build(&world.map);
        world.freeze_left = 0.0;
        let id = world.add_player("A", false);
        let at = world.emplacements.iter().position(|e| e.kind == WeaponKind::Mortar).unwrap();
        let x = world.emplacements[at].x;
        let s = world.soldier_mut(id).unwrap();
        (s.alive, s.grounded, s.team, s.health, s.new_joiner) = (true, true, Team::Red, crate::MAX_HEALTH, false);
        s.pos = Vec2::new(x + 20.0, 0.0);
        s.input.use_key = true;
        world.step();
        assert_eq!(world.soldier(id).unwrap().held().kind, WeaponKind::Mortar);
        let target = Vec2::new(x + 1800.0, 0.0);
        world.set_input(id, crate::Input { fire: true, aim: target, ..Default::default() });
        world.step();
        let shell = world.grenades.iter().find(|g| g.weapon == Some(WeaponKind::Mortar)).expect("a shell in the air");
        let (mut p, mut v) = (shell.pos, shell.vel);
        let g = crate::grenades::GRAVITY * WeaponKind::Mortar.stats().blast.unwrap().gravity;
        while p.y > 0.0 || v.y > 0.0 {
            v.y -= g * DT;
            p += v * DT;
        }
        assert!((p.x - target.x).abs() < 150.0, "lands at {}", p.x);

        world.set_input(id, crate::Input { use_key: true, ..Default::default() });
        world.step();
        assert!(world.soldier(id).unwrap().mount.is_none());
        assert!(world.emplacements[at].gun.is_some(), "the gun is free again");
    }
}

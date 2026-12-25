//! Guns on the ground. A dead soldier drops the primary. Walking over a gun with an empty slot takes it,
//! E near a gun swaps it for the one in hand.

use crate::{DT, Event, Vec2, WeaponState, World};

const GRAVITY: f32 = 900.0;
pub const PICKUP_REACH: f32 = 36.0;
pub const MAX_DROPS: usize = 12;

#[derive(Clone, Debug)]
pub struct DroppedGun {
    pub pos: Vec2,
    pub vel: Vec2,
    pub weapon: WeaponState,
}

pub fn drop(world: &mut World, pos: Vec2, vel: Vec2, weapon: WeaponState) {
    if world.drops.len() >= MAX_DROPS {
        world.drops.remove(0);
    }
    world.drops.push(DroppedGun { pos, vel, weapon: WeaponState { reload_left: 0.0, cooldown: 0.0, spin: 0.0, ..weapon } });
}

pub fn step(world: &mut World) {
    for d in &mut world.drops {
        // The floor can go away under a gun: a fallen bay, a broken crate.
        if d.vel == Vec2::ZERO && world.map.floor_ray(d.pos, d.pos - Vec2::Y * 4.0).is_some() {
            continue;
        }
        d.vel.y -= GRAVITY * DT;
        let next = d.pos + d.vel * DT;
        match world.map.floor_ray(d.pos, next) {
            Some(hit) => {
                d.pos = hit.point + hit.normal * 2.0;
                d.vel = if hit.normal.y > 0.35 { Vec2::ZERO } else { hit.normal * 40.0 };
            }
            None => d.pos = next,
        }
    }
    let bottom = world.map.ground_bottom;
    world.drops.retain(|d| d.pos.y > bottom);

    for i in 0..world.soldiers.len() {
        let s = &world.soldiers[i];
        // At a fallen teammate E revives, so their gun stays for them.
        if !s.alive || s.mount.is_some() || crate::rules::patient_of(world, s).is_some() {
            continue;
        }
        let at = s.pos + Vec2::Y * 10.0;
        let Some(j) = (0..world.drops.len())
            .filter(|&j| world.drops[j].pos.distance(at) < PICKUP_REACH)
            .min_by(|&a, &b| world.drops[a].pos.distance(at).total_cmp(&world.drops[b].pos.distance(at)))
        else {
            continue;
        };
        let kind = world.drops[j].weapon.kind;
        let pressed = s.input.use_key && !s.prev_input.use_key;
        let empty_slot = !kind.is_secondary() && !s.has_primary();
        if !pressed && !empty_slot {
            continue;
        }
        let gun = world.drops.remove(j).weapon;
        let s = &mut world.soldiers[i];
        let old = if kind.is_secondary() { std::mem::replace(&mut s.secondary, gun) } else { std::mem::replace(&mut s.weapon, gun) };
        s.using_secondary = kind.is_secondary();
        s.holding = None;
        let (id, pos, facing) = (s.id, s.pos, s.facing);
        world.events.push(Event::GunPickedUp { id });
        // With no primary the primary slot holds a spare pistol. That one is not dropped.
        if kind.is_secondary() || !old.kind.is_secondary() {
            drop(world, pos + Vec2::Y * 20.0, Vec2::new(-facing * 60.0, 120.0), old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, Team, WeaponKind};

    #[test]
    fn a_dead_soldiers_rifle_lands_and_e_swaps_it_for_yours() {
        let mut world = World::new(1);
        world.map = Map::flat(2000.0, 0.0);
        world.freeze_left = 0.0;
        let a = world.add_player("A", false);
        let b = world.add_player("B", false);
        for (id, x) in [(a, 1000.0), (b, 1030.0)] {
            let s = world.soldier_mut(id).unwrap();
            s.pos = Vec2::new(x, 0.0);
            s.alive = true;
            s.team = Team::Red;
        }
        world.soldier_mut(a).unwrap().weapon = WeaponState::new(WeaponKind::Sniper);
        world.soldier_mut(b).unwrap().weapon = WeaponState::new(WeaponKind::Smg);
        let i = world.soldiers.iter().position(|s| s.id == a).unwrap();
        crate::combat::kill(&mut world, i, None, None, None, None, Vec2::ZERO);
        for _ in 0..60 {
            step(&mut world);
        }
        assert_eq!(world.drops.len(), 1);
        assert!(world.drops[0].pos.y < 5.0);

        world.soldier_mut(b).unwrap().input.use_key = true;
        step(&mut world);
        assert_eq!(world.soldier(b).unwrap().weapon.kind, WeaponKind::Sniper);
        assert_eq!(world.drops.len(), 1);
        assert_eq!(world.drops[0].weapon.kind, WeaponKind::Smg);
    }
}

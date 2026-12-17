use crate::{GRENADE_LIMIT, GrenadeKind, PlayerId, WeaponKind, WeaponState, World};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Helmet,
    Camo,
    Finish,
}

impl Slot {
    pub const ALL: [Slot; 3] = [Slot::Helmet, Slot::Camo, Slot::Finish];

    /// Style names and spree costs. All are free.
    pub fn styles(self) -> &'static [(&'static str, u32)] {
        match self {
            Slot::Helmet => &[("Standard", 0), ("Boonie hat", 0), ("Beret", 0), ("Tactical", 0), ("Night vision", 0)],
            Slot::Camo => &[("Plain", 0), ("Woodland", 0), ("Desert", 0), ("Urban", 0), ("Arctic", 0), ("Tiger stripe", 0)],
            Slot::Finish => &[("Factory", 0), ("Olive", 0), ("Tan", 0), ("Carbon", 0), ("Gold", 0)],
        }
    }
}

/// The client draws a cosmetic from its slot and style number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cosmetic {
    pub slot: Slot,
    pub style: u8,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub cosmetic: Cosmetic,
    pub name: String,
    pub price: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuyError {
    NoPlayer,
    NotEnoughSpree,
    AlreadyOwned,
    NotOwned,
    UnknownItem,
    NotBuyTime,
}

/// Looks a player owns. They stay across rounds and matches.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loadout {
    /// Bought cosmetics. Style 0 of each slot is always owned.
    pub cosmetics: Vec<Cosmetic>,
    /// Equipped style per slot, indexed by `Slot as usize`.
    pub equipped: [u8; 3],
}

impl Loadout {
    pub fn owns(&self, c: Cosmetic) -> bool {
        c.style == 0 || self.cosmetics.contains(&c)
    }

    pub fn equipped(&self, slot: Slot) -> Cosmetic {
        Cosmetic { slot, style: self.equipped[slot as usize] }
    }
}

pub fn catalog() -> Vec<Item> {
    let mut items = Vec::new();
    for slot in Slot::ALL {
        for (style, (name, price)) in slot.styles().iter().enumerate().skip(1) {
            items.push(Item { cosmetic: Cosmetic { slot, style: style as u8 }, name: name.to_string(), price: *price });
        }
    }
    items
}

pub fn buy(world: &mut World, id: PlayerId, c: Cosmetic) -> Result<(), BuyError> {
    let s = world.soldier_mut(id).ok_or(BuyError::NoPlayer)?;
    if s.loadout.owns(c) {
        return Err(BuyError::AlreadyOwned);
    }
    let cost = c.slot.styles().get(c.style as usize).ok_or(BuyError::UnknownItem)?.1;
    if s.spree < cost {
        return Err(BuyError::NotEnoughSpree);
    }
    s.spree -= cost;
    s.loadout.cosmetics.push(c);
    Ok(())
}

/// Puts the weapon in hand at once, in place of the primary or the pistol. Only alive and on safe ground.
/// A free weapon is also kept in the kit for every later spawn. A dead player can pick free gear for the next life.
pub fn buy_weapon(world: &mut World, id: PlayerId, kind: WeaponKind) -> Result<(), BuyError> {
    let s = world.soldier(id).ok_or(BuyError::NoPlayer)?;
    let picking = !s.alive && kind.price() == 0;
    if !picking && !crate::rules::can_buy(world, s) {
        return Err(BuyError::NotBuyTime);
    }
    let s = world.soldier_mut(id).unwrap();
    if kind.price() == 0 {
        *if kind.is_secondary() { &mut s.kit.secondary } else { &mut s.kit.primary } = kind;
    }
    if picking {
        return Ok(());
    }
    let owned = if kind.is_secondary() { s.secondary.kind } else { s.weapon.kind };
    if owned == kind {
        return Err(BuyError::AlreadyOwned);
    }
    if s.spree < kind.price() {
        return Err(BuyError::NotEnoughSpree);
    }
    s.spree -= kind.price();
    if kind.is_secondary() {
        s.secondary = WeaponState::new(kind);
        s.using_secondary = !s.has_primary();
    } else {
        s.weapon = WeaponState::new(kind);
        s.using_secondary = false;
    }
    Ok(())
}

pub fn buy_grenade(world: &mut World, id: PlayerId, kind: GrenadeKind) -> Result<(), BuyError> {
    let s = world.soldier(id).ok_or(BuyError::NoPlayer)?;
    if s.alive && !crate::rules::can_buy(world, s) {
        return Err(BuyError::NotBuyTime);
    }
    let s = world.soldier_mut(id).unwrap();
    let count = if s.alive { &mut s.grenades[kind as usize] } else { &mut s.kit.grenades[kind as usize] };
    if *count >= GRENADE_LIMIT {
        return Err(BuyError::AlreadyOwned);
    }
    *count += 1;
    s.kit.grenades[kind as usize] = s.kit.grenades[kind as usize].max(s.grenades[kind as usize]);
    Ok(())
}

pub fn equip(world: &mut World, id: PlayerId, cosmetic: Cosmetic) -> Result<(), BuyError> {
    let l = &mut world.soldier_mut(id).ok_or(BuyError::NoPlayer)?.loadout;
    if !l.owns(cosmetic) {
        return Err(BuyError::NotOwned);
    }
    l.equipped[cosmetic.slot as usize] = cosmetic.style;
    Ok(())
}

/// Bots get looks by id so they differ.
pub fn bot_loadout(id: PlayerId) -> Loadout {
    let pick = |slot: Slot, salt: u32| ((id.wrapping_mul(7) + salt) as usize % slot.styles().len()) as u8;
    let equipped = [pick(Slot::Helmet, 1), pick(Slot::Camo, 3), pick(Slot::Finish, 5)];
    let cosmetics = Slot::ALL.iter().map(|&slot| Cosmetic { slot, style: equipped[slot as usize] }).filter(|c| c.style > 0).collect();
    Loadout { cosmetics, equipped }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(spree: u32) -> (World, PlayerId) {
        let mut world = World::new(1);
        let id = world.add_player("h0", false);
        world.soldier_mut(id).unwrap().spree = spree;
        (world, id)
    }

    #[test]
    fn standard_guns_are_free_and_rewards_cost_spree_points() {
        let (mut world, id) = player(4);
        world.soldier_mut(id).unwrap().alive = true;
        assert_eq!(buy_weapon(&mut world, id, WeaponKind::Ak), Ok(()));
        let s = world.soldier(id).unwrap();
        assert_eq!((s.held().kind, s.spree), (WeaponKind::Ak, 4));
        assert_eq!(buy_weapon(&mut world, id, WeaponKind::Ak), Err(BuyError::AlreadyOwned));
        assert_eq!(buy_weapon(&mut world, id, WeaponKind::Lmg), Ok(()));
        assert_eq!(world.soldier(id).unwrap().spree, 2);
        assert_eq!(buy_weapon(&mut world, id, WeaponKind::Minigun), Err(BuyError::NotEnoughSpree));
        assert!(!crate::artillery::call(&mut world, id, 900.0), "a strike costs more than what is left");
        world.soldier_mut(id).unwrap().spree = crate::rules::STRIKE_COST;
        assert!(crate::artillery::call(&mut world, id, 900.0));
        assert_eq!((world.soldier(id).unwrap().spree, world.strikes.len()), (0, 1));
        world.soldier_mut(id).unwrap().pos = world.map.fobs[2];
        assert_eq!(buy_grenade(&mut world, id, GrenadeKind::Smoke), Err(BuyError::NotBuyTime), "a FOB nobody holds");
    }
}

use crate::{GRENADE_LIMIT, GrenadeKind, PlayerId, WeaponKind, WeaponState, World};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Helmet,
    Camo,
    Finish,
}

impl Slot {
    pub const ALL: [Slot; 3] = [Slot::Helmet, Slot::Camo, Slot::Finish];

    /// Style names and prices. Style 0 is the free default.
    pub fn styles(self) -> &'static [(&'static str, u32)] {
        match self {
            Slot::Helmet => &[("Standard", 0), ("Boonie hat", 100), ("Beret", 150), ("Tactical", 250), ("Night vision", 400)],
            Slot::Camo => &[("Plain", 0), ("Woodland", 100), ("Desert", 100), ("Urban", 150), ("Arctic", 150), ("Tiger stripe", 250)],
            Slot::Finish => &[("Factory", 0), ("Olive", 100), ("Tan", 100), ("Carbon", 200), ("Gold", 500)],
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
    NotEnoughMoney,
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
    if s.money < cost {
        return Err(BuyError::NotEnoughMoney);
    }
    s.money -= cost;
    s.loadout.cosmetics.push(c);
    Ok(())
}

/// Puts the weapon in hand at once, in place of the primary or the pistol. Only alive and on safe ground.
pub fn buy_weapon(world: &mut World, id: PlayerId, kind: WeaponKind) -> Result<(), BuyError> {
    let s = world.soldier(id).ok_or(BuyError::NoPlayer)?;
    if !crate::rules::can_buy(world, s) {
        return Err(BuyError::NotBuyTime);
    }
    let s = world.soldier_mut(id).unwrap();
    let owned = if kind.is_secondary() { s.secondary.kind } else { s.weapon.kind };
    if owned == kind {
        return Err(BuyError::AlreadyOwned);
    }
    if s.money < kind.price() {
        return Err(BuyError::NotEnoughMoney);
    }
    s.money -= kind.price();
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
    if !crate::rules::can_buy(world, s) {
        return Err(BuyError::NotBuyTime);
    }
    let s = world.soldier_mut(id).unwrap();
    let count = &mut s.grenades[kind as usize];
    if *count >= GRENADE_LIMIT {
        return Err(BuyError::AlreadyOwned);
    }
    if s.money < kind.price() {
        return Err(BuyError::NotEnoughMoney);
    }
    s.money -= kind.price();
    *count += 1;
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

    fn player(money: u32) -> (World, PlayerId) {
        let mut world = World::new(1);
        let id = world.add_player("h0", false);
        world.soldier_mut(id).unwrap().money = money;
        (world, id)
    }

    #[test]
    fn buying_deducts_money_and_owns_the_item() {
        let (mut world, id) = player(1000);
        let beret = Cosmetic { slot: Slot::Helmet, style: 2 };
        assert_eq!(buy(&mut world, id, beret), Ok(()));
        assert_eq!(world.soldier(id).unwrap().money, 850);
        assert_eq!(buy(&mut world, id, beret), Err(BuyError::AlreadyOwned));
    }

    #[test]
    fn not_enough_money_fails_and_keeps_money() {
        let (mut world, id) = player(50);
        assert_eq!(buy(&mut world, id, Cosmetic { slot: Slot::Camo, style: 1 }), Err(BuyError::NotEnoughMoney));
        assert_eq!(world.soldier(id).unwrap().money, 50);
    }

    #[test]
    fn a_bought_weapon_is_in_hand_at_once_and_only_on_safe_ground() {
        let (mut world, id) = player(3000);
        world.soldier_mut(id).unwrap().alive = true;
        assert_eq!(buy_weapon(&mut world, id, WeaponKind::Ak), Ok(()));
        let s = world.soldier(id).unwrap();
        assert_eq!((s.held().kind, s.money), (WeaponKind::Ak, 300));
        assert_eq!(buy_weapon(&mut world, id, WeaponKind::Ak), Err(BuyError::AlreadyOwned));
        assert_eq!(buy_weapon(&mut world, id, WeaponKind::Smg), Err(BuyError::NotEnoughMoney));
        world.soldier_mut(id).unwrap().pos = world.map.fobs[2];
        assert_eq!(buy_grenade(&mut world, id, GrenadeKind::Smoke), Err(BuyError::NotBuyTime), "a FOB nobody holds");
    }
}

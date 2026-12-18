#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WeaponKind {
    Rifle,
    Smg,
    Shotgun,
    Sniper,
    Pistol,
    Lmg,
    Dmr,
    GrenadeLauncher,
    Rocket,
    Minigun,
    Revolver,
    MachinePistol,
    SawnOff,
    Ak,
    Aug,
    Vector,
    Mortar,
}

/// Explosive round: it flies as a `Grenade` and blows up on impact.
pub struct Blast {
    pub radius: f32,
    pub damage: f32,
    /// 1 = falls like a grenade, near 0 = flies almost straight.
    pub gravity: f32,
}

pub struct WeaponStats {
    pub name: &'static str,
    /// Damage of one pellet to the torso. Head and legs use the multipliers in `combat`.
    pub damage: f32,
    pub pellets: u8,
    /// Seconds between shots.
    pub fire_interval: f32,
    pub automatic: bool,
    pub mag: u16,
    pub reload: f32,
    pub bullet_speed: f32,
    /// Base spread in radians.
    pub spread: f32,
    /// Upward kick per shot in radians.
    pub kick: f32,
    /// Gun length from the shoulder to the muzzle.
    pub barrel: f32,
    pub blast: Option<Blast>,
}

impl WeaponKind {
    /// In enum order, so `kind as usize` indexes it.
    pub const EVERY: [WeaponKind; 17] = [
        WeaponKind::Rifle,
        WeaponKind::Smg,
        WeaponKind::Shotgun,
        WeaponKind::Sniper,
        WeaponKind::Pistol,
        WeaponKind::Lmg,
        WeaponKind::Dmr,
        WeaponKind::GrenadeLauncher,
        WeaponKind::Rocket,
        WeaponKind::Minigun,
        WeaponKind::Revolver,
        WeaponKind::MachinePistol,
        WeaponKind::SawnOff,
        WeaponKind::Ak,
        WeaponKind::Aug,
        WeaponKind::Vector,
        WeaponKind::Mortar,
    ];
    /// The minigun and the mortar stand at the FOBs. Nobody carries them.
    pub const PRIMARIES: [WeaponKind; 10] = [
        WeaponKind::Smg,
        WeaponKind::Vector,
        WeaponKind::Shotgun,
        WeaponKind::Ak,
        WeaponKind::Rifle,
        WeaponKind::Aug,
        WeaponKind::Dmr,
        WeaponKind::Sniper,
        WeaponKind::Lmg,
        WeaponKind::GrenadeLauncher,
    ];
    pub const SECONDARIES: [WeaponKind; 5] = [WeaponKind::Pistol, WeaponKind::Revolver, WeaponKind::MachinePistol, WeaponKind::SawnOff, WeaponKind::Rocket];

    pub fn is_secondary(self) -> bool {
        Self::SECONDARIES.contains(&self)
    }

    /// Spare rounds on spawn and after a resupply: three magazines, two for the grenade launcher.
    pub fn full_spare(self) -> u16 {
        match self {
            WeaponKind::GrenadeLauncher => 12,
            WeaponKind::Minigun => 1000,
            WeaponKind::Mortar => 100,
            _ => self.stats().mag * 3,
        }
    }

    pub fn stats(self) -> WeaponStats {
        match self {
            WeaponKind::Rifle => WeaponStats {
                name: "M4",
                damage: 18.0,
                pellets: 1,
                fire_interval: 0.1,
                automatic: true,
                mag: 30,
                reload: 2.2,
                bullet_speed: 2600.0,
                spread: 0.012,
                kick: 0.0158,
                barrel: 30.0,
                blast: None,
            },
            WeaponKind::Smg => WeaponStats {
                name: "SMG",
                damage: 13.0,
                pellets: 1,
                fire_interval: 0.07,
                automatic: true,
                mag: 32,
                reload: 1.8,
                bullet_speed: 2100.0,
                spread: 0.03,
                kick: 0.0123,
                barrel: 22.0,
                blast: None,
            },
            WeaponKind::Shotgun => WeaponStats {
                name: "Shotgun",
                damage: 10.0,
                pellets: 8,
                fire_interval: 0.8,
                automatic: false,
                mag: 6,
                reload: 3.0,
                bullet_speed: 1800.0,
                spread: 0.12,
                kick: 0.07,
                barrel: 26.0,
                blast: None,
            },
            WeaponKind::Sniper => WeaponStats {
                name: "Sniper",
                damage: 55.0,
                pellets: 1,
                fire_interval: 1.3,
                automatic: false,
                mag: 5,
                reload: 3.2,
                bullet_speed: 4200.0,
                spread: 0.002,
                kick: 0.105,
                barrel: 38.0,
                blast: None,
            },
            WeaponKind::Pistol => WeaponStats {
                name: "Pistol",
                damage: 15.0,
                pellets: 1,
                fire_interval: 0.16,
                automatic: false,
                mag: 12,
                reload: 1.4,
                bullet_speed: 1900.0,
                spread: 0.02,
                kick: 0.028,
                barrel: 16.0,
                blast: None,
            },
            WeaponKind::Lmg => WeaponStats {
                name: "Machine gun",
                damage: 17.0,
                pellets: 1,
                fire_interval: 0.085,
                automatic: true,
                mag: 80,
                reload: 4.5,
                bullet_speed: 2400.0,
                spread: 0.035,
                kick: 0.014,
                barrel: 32.0,
                blast: None,
            },
            WeaponKind::Dmr => WeaponStats {
                name: "Marksman rifle",
                damage: 34.0,
                pellets: 1,
                fire_interval: 0.28,
                automatic: false,
                mag: 10,
                reload: 2.6,
                bullet_speed: 3400.0,
                spread: 0.005,
                kick: 0.049,
                barrel: 34.0,
                blast: None,
            },
            WeaponKind::GrenadeLauncher => WeaponStats {
                name: "Grenade launcher",
                damage: 0.0,
                pellets: 1,
                fire_interval: 0.3,
                automatic: true,
                mag: 6,
                reload: 3.2,
                bullet_speed: 950.0,
                spread: 0.03,
                kick: 0.0875,
                barrel: 24.0,
                blast: Some(Blast { radius: 115.0, damage: 95.0, gravity: 1.0 }),
            },
            WeaponKind::Mortar => WeaponStats {
                name: "Mortar",
                damage: 0.0,
                pellets: 1,
                fire_interval: 0.4,
                automatic: false,
                mag: 1,
                reload: 2.6,
                bullet_speed: 1500.0,
                spread: 0.015,
                kick: 0.0,
                barrel: 0.0,
                blast: Some(Blast { radius: 190.0, damage: 150.0, gravity: 1.0 }),
            },
            WeaponKind::Rocket => WeaponStats {
                name: "LAW",
                damage: 0.0,
                pellets: 1,
                fire_interval: 1.0,
                automatic: false,
                mag: 1,
                reload: 6.0,
                bullet_speed: 1900.0,
                spread: 0.004,
                kick: 0.105,
                barrel: 34.0,
                blast: Some(Blast { radius: 160.0, damage: 170.0, gravity: 0.08 }),
            },
            WeaponKind::Minigun => WeaponStats {
                name: "Minigun",
                damage: 12.0,
                pellets: 1,
                fire_interval: 0.03,
                automatic: true,
                mag: 200,
                reload: 5.5,
                bullet_speed: 2400.0,
                spread: 0.04,
                kick: 0.005,
                barrel: 34.0,
                blast: None,
            },
            WeaponKind::Revolver => WeaponStats {
                name: "Revolver",
                damage: 34.0,
                pellets: 1,
                fire_interval: 0.4,
                automatic: false,
                mag: 6,
                reload: 2.4,
                bullet_speed: 2200.0,
                spread: 0.012,
                kick: 0.077,
                barrel: 18.0,
                blast: None,
            },
            WeaponKind::MachinePistol => WeaponStats {
                name: "Machine pistol",
                damage: 10.0,
                pellets: 1,
                fire_interval: 0.06,
                automatic: true,
                mag: 20,
                reload: 1.6,
                bullet_speed: 1800.0,
                spread: 0.05,
                kick: 0.0175,
                barrel: 14.0,
                blast: None,
            },
            WeaponKind::SawnOff => WeaponStats {
                name: "Sawn-off",
                damage: 11.0,
                pellets: 7,
                fire_interval: 0.35,
                automatic: false,
                mag: 2,
                reload: 2.0,
                bullet_speed: 1600.0,
                spread: 0.2,
                kick: 0.105,
                barrel: 14.0,
                blast: None,
            },
            WeaponKind::Ak => WeaponStats {
                name: "AK",
                damage: 27.0,
                pellets: 1,
                fire_interval: 0.125,
                automatic: true,
                mag: 30,
                reload: 2.5,
                bullet_speed: 2500.0,
                spread: 0.014,
                kick: 0.026,
                barrel: 30.0,
                blast: None,
            },
            WeaponKind::Aug => WeaponStats {
                name: "AUG",
                damage: 20.0,
                pellets: 1,
                fire_interval: 0.09,
                automatic: true,
                mag: 30,
                reload: 3.0,
                bullet_speed: 2800.0,
                spread: 0.008,
                kick: 0.012,
                barrel: 28.0,
                blast: None,
            },
            WeaponKind::Vector => WeaponStats {
                name: "Vector",
                damage: 11.0,
                pellets: 1,
                fire_interval: 0.045,
                automatic: true,
                mag: 25,
                reload: 1.9,
                bullet_speed: 2000.0,
                spread: 0.028,
                kick: 0.009,
                barrel: 20.0,
                blast: None,
            },
        }
    }

    /// Heat one shot adds. The gun locks up at 1 and cools at `COOL_RATE` per second.
    pub fn heat_per_shot(self) -> f32 {
        match self {
            WeaponKind::Minigun => 0.011,
            _ => 0.0,
        }
    }
}

/// Heat lost per second.
pub const COOL_RATE: f32 = 0.32;
/// The LAW fires after the trigger is held this long, so a launch is never a quick snap shot.
pub const LAW_AIM: f32 = 1.0;
/// The minigun fires only once its barrels are spun up. They spin down slower, so short pauses keep it ready.
pub const SPIN_UP: f32 = 1.2;
pub const SPIN_DOWN: f32 = 2.0;
/// An overheated gun fires again once it is down to this.
pub const COOLED: f32 = 0.35;

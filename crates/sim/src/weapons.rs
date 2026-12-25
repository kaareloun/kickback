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
    /// Bullets hit in full up to this far. From there the damage falls to half at twice the distance.
    pub range: f32,
    /// Run speed with the gun in hand. 1 is a normal run.
    pub carry: f32,
    /// Aiming down the sights multiplies the spread by this.
    pub aimed: f32,
    /// What the gun is good and bad at, for the loadout menu.
    pub note: &'static str,
    pub blast: Option<Blast>,
}

/// What is fixed to a gun: any of `SIGHT`, `GRIP` and one thing on the muzzle, `BARREL` or `SUPPRESSOR`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods(pub u8);

impl Mods {
    pub const NONE: Mods = Mods(0);
    pub const SIGHT: Mods = Mods(1);
    pub const BARREL: Mods = Mods(2);
    pub const GRIP: Mods = Mods(4);
    pub const SUPPRESSOR: Mods = Mods(8);
    pub const EVERY: [Mods; 4] = [Mods::SIGHT, Mods::BARREL, Mods::SUPPRESSOR, Mods::GRIP];

    pub fn has(self, m: Mods) -> bool {
        self.0 & m.0 != 0
    }

    /// Fits or removes `m`. The long barrel and the suppressor share the muzzle.
    pub fn toggle(self, m: Mods) -> Mods {
        let muzzle = Mods::BARREL.0 | Mods::SUPPRESSOR.0;
        if self.has(m) {
            Mods(self.0 & !m.0)
        } else if m.0 & muzzle != 0 {
            Mods(self.0 & !muzzle | m.0)
        } else {
            Mods(self.0 | m.0)
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mods::SIGHT => "Red dot sight",
            Mods::BARREL => "Long barrel",
            Mods::GRIP => "Foregrip",
            _ => "Suppressor",
        }
    }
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

    /// The parts that go on this gun. Scoped guns keep their own scope.
    pub fn takes(self, m: Mods) -> bool {
        use WeaponKind::*;
        match m {
            Mods::SIGHT => matches!(self, Rifle | Smg | Shotgun | Pistol | Lmg | GrenadeLauncher | Revolver | MachinePistol | Ak | Vector),
            Mods::BARREL => matches!(self, Rifle | Smg | Shotgun | Sniper | Dmr | Revolver | Ak | Aug | Vector),
            Mods::GRIP => matches!(self, Rifle | Smg | Shotgun | Dmr | Lmg | GrenadeLauncher | MachinePistol | Ak | Vector),
            Mods::SUPPRESSOR => matches!(self, Rifle | Smg | Sniper | Pistol | Dmr | MachinePistol | Ak | Aug | Vector),
            _ => false,
        }
    }

    /// Loaded one round at a time, so a shot can break off the reload.
    pub fn shell_fed(self) -> bool {
        matches!(self, WeaponKind::Shotgun | WeaponKind::GrenadeLauncher)
    }

    /// Seconds from one gun to the other until it can fire. Heavy guns take longer to bring up.
    pub fn draw_seconds(self) -> f32 {
        if self.is_secondary() && self != WeaponKind::Rocket { 0.38 } else { 0.5 + 1.6 * (1.0 - self.stats().carry).max(0.0) }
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
                reload: 2.0,
                bullet_speed: 2600.0,
                spread: 0.012,
                kick: 0.0158,
                barrel: 30.0,
                range: 800.0,
                carry: 1.0,
                aimed: 0.5,
                note: "STEADY, GOOD AT ANYTHING",
                blast: None,
            },
            WeaponKind::Smg => WeaponStats {
                name: "SMG",
                damage: 14.5,
                pellets: 1,
                fire_interval: 0.07,
                automatic: true,
                mag: 32,
                reload: 1.7,
                bullet_speed: 2100.0,
                spread: 0.026,
                kick: 0.011,
                barrel: 22.0,
                range: 420.0,
                carry: 1.07,
                aimed: 0.6,
                note: "SHOOTS STRAIGHT ON THE RUN",
                blast: None,
            },
            WeaponKind::Shotgun => WeaponStats {
                name: "Shotgun",
                damage: 17.0,
                pellets: 8,
                fire_interval: 0.8,
                automatic: false,
                mag: 6,
                reload: 3.0,
                bullet_speed: 1800.0,
                spread: 0.085,
                kick: 0.07,
                barrel: 26.0,
                range: 380.0,
                carry: 1.0,
                aimed: 0.8,
                note: "TWO BLASTS UP CLOSE KILL ANYONE",
                blast: None,
            },
            WeaponKind::Sniper => WeaponStats {
                name: "Sniper",
                damage: 90.0,
                pellets: 1,
                fire_interval: 1.3,
                automatic: false,
                mag: 5,
                reload: 3.2,
                bullet_speed: 4200.0,
                spread: 0.03,
                kick: 0.105,
                barrel: 38.0,
                range: 4000.0,
                carry: 0.88,
                aimed: 0.05,
                note: "AIM FIRST. ONE HEAD SHOT KILLS",
                blast: None,
            },
            WeaponKind::Pistol => WeaponStats {
                name: "Pistol",
                damage: 17.0,
                pellets: 1,
                fire_interval: 0.16,
                automatic: false,
                mag: 12,
                reload: 1.4,
                bullet_speed: 1900.0,
                spread: 0.02,
                kick: 0.028,
                barrel: 16.0,
                range: 450.0,
                carry: 1.0,
                aimed: 0.5,
                note: "QUICK TO DRAW AND RELOAD",
                blast: None,
            },
            WeaponKind::Lmg => WeaponStats {
                name: "Machine gun",
                damage: 16.0,
                pellets: 1,
                fire_interval: 0.09,
                automatic: true,
                mag: 80,
                reload: 5.0,
                bullet_speed: 2400.0,
                spread: 0.075,
                kick: 0.024,
                barrel: 32.0,
                range: 900.0,
                carry: 0.78,
                aimed: 0.7,
                note: "HEAVY. CROUCH, THEN PIN THEM",
                blast: None,
            },
            WeaponKind::Dmr => WeaponStats {
                name: "Marksman rifle",
                damage: 50.0,
                pellets: 1,
                fire_interval: 0.42,
                automatic: false,
                mag: 8,
                reload: 2.6,
                bullet_speed: 3400.0,
                spread: 0.008,
                kick: 0.055,
                barrel: 34.0,
                range: 2000.0,
                carry: 0.94,
                aimed: 0.4,
                note: "ONE CLEAN HEAD SHOT KILLS",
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
                range: 1000.0,
                carry: 0.9,
                aimed: 0.5,
                note: "LOBS SHELLS OVER COVER",
                blast: Some(Blast { radius: 125.0, damage: 110.0, gravity: 1.0 }),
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
                range: 1000.0,
                carry: 1.0,
                aimed: 0.5,
                note: "SHELLS THE SPOT UNDER THE CURSOR",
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
                range: 1000.0,
                carry: 0.85,
                aimed: 0.5,
                note: "CROUCH AND HOLD. BREAKS WALLS",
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
                range: 1200.0,
                carry: 1.0,
                aimed: 0.5,
                note: "SPINS UP, THEN MOWS",
                blast: None,
            },
            WeaponKind::Revolver => WeaponStats {
                name: "Revolver",
                damage: 50.0,
                pellets: 1,
                fire_interval: 0.4,
                automatic: false,
                mag: 6,
                reload: 2.4,
                bullet_speed: 2200.0,
                spread: 0.012,
                kick: 0.077,
                barrel: 18.0,
                range: 500.0,
                carry: 1.0,
                aimed: 0.4,
                note: "HEAD SHOTS KILL, HARD KICK",
                blast: None,
            },
            WeaponKind::MachinePistol => WeaponStats {
                name: "Machine pistol",
                damage: 11.0,
                pellets: 1,
                fire_interval: 0.06,
                automatic: true,
                mag: 20,
                reload: 1.6,
                bullet_speed: 1800.0,
                spread: 0.05,
                kick: 0.0175,
                barrel: 14.0,
                range: 220.0,
                carry: 1.0,
                aimed: 0.7,
                note: "A QUICK SPRAY UP CLOSE",
                blast: None,
            },
            WeaponKind::SawnOff => WeaponStats {
                name: "Sawn-off",
                damage: 13.0,
                pellets: 7,
                fire_interval: 0.35,
                automatic: false,
                mag: 2,
                reload: 2.0,
                bullet_speed: 1600.0,
                spread: 0.2,
                kick: 0.105,
                barrel: 14.0,
                range: 150.0,
                carry: 1.0,
                aimed: 0.9,
                note: "TWO SHELLS FOR ONE ROOM",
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
                spread: 0.012,
                kick: 0.034,
                barrel: 30.0,
                range: 1000.0,
                carry: 0.96,
                aimed: 0.5,
                note: "KICKS HARD. SHORT BURSTS",
                blast: None,
            },
            WeaponKind::Aug => WeaponStats {
                name: "AUG",
                damage: 20.0,
                pellets: 1,
                fire_interval: 0.1,
                automatic: true,
                mag: 30,
                reload: 3.0,
                bullet_speed: 2800.0,
                spread: 0.02,
                kick: 0.012,
                barrel: 28.0,
                range: 1500.0,
                carry: 0.95,
                aimed: 0.2,
                note: "PRECISE WHEN AIMED",
                blast: None,
            },
            WeaponKind::Vector => WeaponStats {
                name: "Vector",
                damage: 12.5,
                pellets: 1,
                fire_interval: 0.045,
                automatic: true,
                mag: 25,
                reload: 1.9,
                bullet_speed: 2000.0,
                spread: 0.03,
                kick: 0.011,
                barrel: 20.0,
                range: 340.0,
                carry: 1.03,
                aimed: 0.7,
                note: "MELTS UP CLOSE, EMPTY FAST",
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
/// A shell-fed reload: opening the gun, then the same time for every shell, then closing it.
pub const LOAD_OPEN: f32 = 0.5;
pub const LOAD_CLOSE: f32 = 0.4;
/// A magazine change with a round still in the chamber skips the bolt and takes this much of the time.
pub const TOPPED_UP: f32 = 0.78;

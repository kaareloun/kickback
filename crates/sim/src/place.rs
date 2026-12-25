//! The battlefields. The map seed picks one, and varies where its houses, trenches and crates stand.

use crate::biome::Biome::{self, Autumn, Marsh, Steppe, Winter};
use crate::map::WreckKind::{self, Car, Tank};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Hill,
    OldTown,
    Trenches,
    HighRise,
    Village,
    Bridges,
    Yard,
    Dam,
}

pub const ALL: [Place; 8] = [Place::Hill, Place::OldTown, Place::Trenches, Place::HighRise, Place::Village, Place::Bridges, Place::Yard, Place::Dam];

/// The left half of a battlefield. Every x is a distance from the end of the map; the right half is its mirror.
pub struct Plan {
    pub name: &'static str,
    /// The land at the ends, between, and at the centre. None picks any three.
    pub bands: Option<[Biome; 3]>,
    /// Height of the ground over the base floor, straight lines between the points.
    pub relief: &'static [(f32, f32)],
    /// Left edge and storeys.
    pub houses: &'static [(f32, u8)],
    /// Concrete shelters that nothing breaks.
    pub bunkers: &'static [f32],
    /// Left edge of each roofed trench. It takes up to 440 of ground.
    pub dugouts: &'static [f32],
    pub fobs: [f32; 2],
    /// Least and most ground between two ditches.
    pub gap: (f32, f32),
    /// Share of the ditches that are wide enough to fight from.
    pub trenches: f32,
    pub wrecks: &'static [(f32, WreckKind)],
    /// Free-standing brick walls: left edge and height. Low ones are vaulted, high ones climbed.
    pub walls: &'static [(f32, f32)],
    /// Tall brick chimneys: middle and height. A blast at the foot brings one down across the street.
    pub stacks: &'static [(f32, f32)],
    /// Belts of barbed wire.
    pub wires: &'static [f32],
    /// Banks of a river with a broken bridge over it.
    pub river: Option<(f32, f32)>,
    /// A ruin round the centre flag.
    pub ruin: bool,
}

impl Place {
    pub fn of(seed: u64) -> Place {
        ALL[(seed % ALL.len() as u64) as usize]
    }

    pub fn plan(self) -> &'static Plan {
        match self {
            Place::OldTown => &OLD_TOWN,
            Place::Hill => &HILL,
            Place::Trenches => &TRENCHES,
            Place::HighRise => &HIGH_RISE,
            Place::Village => &VILLAGE,
            Place::Bridges => &BRIDGES,
            Place::Yard => &YARD,
            Place::Dam => &DAM,
        }
    }

    /// Where the flat valley round the centre starts.
    pub fn valley(self) -> Option<f32> {
        match self {
            Place::Yard => Some(5700.0),
            Place::Dam => Some(5460.0),
            _ => None,
        }
    }

    /// Left edge and width of the steel halls.
    pub(crate) fn halls(self) -> &'static [(f32, f32)] {
        match self {
            Place::Yard => &[(1060.0, 660.0)],
            Place::Dam => &[(3240.0, 760.0)],
            _ => &[],
        }
    }
}

const OLD_TOWN: Plan = Plan {
    name: "OLD TOWN",
    bands: None,
    relief: &[],
    houses: &[(1000.0, 1), (2750.0, 4), (3550.0, 2), (5400.0, 3)],
    bunkers: &[],
    dugouts: &[6150.0],
    fobs: [2100.0, 4650.0],
    gap: (120.0, 300.0),
    trenches: 0.45,
    wrecks: &[(3230.0, Car), (5080.0, Tank)],
    walls: &[(1500.0, 42.0), (1640.0, 92.0), (2560.0, 42.0), (3880.0, 92.0), (4240.0, 42.0), (5900.0, 42.0)],
    stacks: &[(4020.0, 430.0)],
    wires: &[],
    river: None,
    ruin: true,
};

/// Three terraces up from each side to the flag on the top.
const HILL: Plan = Plan {
    name: "THE HILL",
    bands: Some([Autumn, Steppe, Steppe]),
    relief: &[(1480.0, 0.0), (1660.0, 120.0), (2760.0, 120.0), (2940.0, 240.0), (5260.0, 240.0), (5480.0, 390.0), (6390.0, 390.0), (6560.0, 500.0)],
    houses: &[(960.0, 1), (3780.0, 2)],
    bunkers: &[3060.0, 5550.0],
    dugouts: &[5820.0],
    fobs: [2200.0, 4660.0],
    gap: (120.0, 260.0),
    trenches: 0.6,
    wrecks: &[(3420.0, Tank)],
    walls: &[(1360.0, 42.0), (2700.0, 88.0), (4200.0, 42.0), (4990.0, 92.0)],
    stacks: &[],
    wires: &[6270.0],
    river: None,
    ruin: true,
};

const TRENCHES: Plan = Plan {
    name: "NO MAN'S LAND",
    bands: Some([Autumn, Marsh, Marsh]),
    relief: &[],
    houses: &[],
    bunkers: &[1050.0, 3100.0, 5600.0],
    dugouts: &[2510.0, 5070.0, 6080.0],
    fobs: [2100.0, 4650.0],
    gap: (50.0, 150.0),
    trenches: 0.85,
    wrecks: &[(6720.0, Tank)],
    walls: &[(1700.0, 42.0), (3700.0, 42.0), (4130.0, 88.0)],
    stacks: &[],
    wires: &[1440.0, 3440.0, 5940.0, 6570.0],
    river: None,
    ruin: false,
};

const HIGH_RISE: Plan = Plan {
    name: "HIGH-RISE",
    bands: Some([Steppe, Autumn, Autumn]),
    relief: &[],
    houses: &[(960.0, 3), (2600.0, 5), (3260.0, 3), (5180.0, 5), (5960.0, 4)],
    bunkers: &[],
    dugouts: &[6390.0],
    fobs: [2060.0, 4500.0],
    gap: (200.0, 500.0),
    trenches: 0.2,
    wrecks: &[(1500.0, Car), (2960.0, Car), (3760.0, Tank), (5560.0, Car)],
    walls: &[(1420.0, 42.0), (1720.0, 92.0), (3000.0, 42.0), (4080.0, 92.0), (4900.0, 42.0), (5700.0, 92.0)],
    stacks: &[(3950.0, 520.0)],
    wires: &[],
    river: None,
    ruin: true,
};

const VILLAGE: Plan = Plan {
    name: "WINTER VILLAGE",
    bands: Some([Winter, Winter, Winter]),
    relief: &[],
    houses: &[(820.0, 1), (1300.0, 1), (2620.0, 1), (3140.0, 2), (3740.0, 1), (5140.0, 2), (5740.0, 1), (6260.0, 1)],
    bunkers: &[],
    dugouts: &[],
    fobs: [2140.0, 4640.0],
    gap: (100.0, 220.0),
    trenches: 0.4,
    wrecks: &[(6680.0, Car)],
    walls: &[(1660.0, 42.0), (1800.0, 92.0), (2480.0, 42.0), (3560.0, 42.0), (4120.0, 92.0), (4260.0, 42.0), (5520.0, 42.0), (6080.0, 42.0)],
    stacks: &[(4420.0, 330.0)],
    wires: &[],
    river: None,
    ruin: true,
};

const BRIDGES: Plan = Plan {
    name: "BROKEN BRIDGES",
    bands: Some([Steppe, Marsh, Autumn]),
    relief: &[],
    houses: &[(1000.0, 2), (5320.0, 3), (6360.0, 1)],
    bunkers: &[4120.0],
    dugouts: &[5800.0],
    fobs: [2060.0, 4780.0],
    gap: (120.0, 280.0),
    trenches: 0.5,
    wrecks: &[(1560.0, Car)],
    walls: &[(1420.0, 42.0), (1720.0, 92.0), (4560.0, 42.0), (5180.0, 42.0), (5680.0, 92.0)],
    stacks: &[(4960.0, 400.0)],
    wires: &[2560.0],
    river: Some((2820.0, 3820.0)),
    ruin: true,
};

/// A hill with a tunnel on each side, and a trestle over the yard between them.
const YARD: Plan = Plan {
    name: "THE RAIL YARD",
    bands: Some([Autumn, Steppe, Steppe]),
    relief: &[(2920.0, 0.0), (3640.0, 400.0), (4800.0, 400.0), (5660.0, 0.0)],
    houses: &[(2560.0, 1), (3700.0, 2)],
    bunkers: &[],
    dugouts: &[],
    fobs: [2180.0, 4460.0],
    gap: (120.0, 260.0),
    trenches: 0.5,
    wrecks: &[(1840.0, Car)],
    walls: &[(1900.0, 42.0), (5030.0, 42.0)],
    stacks: &[],
    wires: &[],
    river: None,
    ruin: false,
};

/// Two banks with a machine hall each, and a deep valley under the wall.
const DAM: Plan = Plan {
    name: "THE DAM",
    bands: Some([Autumn, Autumn, Marsh]),
    relief: &[(2380.0, 0.0), (2760.0, 190.0), (4980.0, 190.0), (5420.0, 0.0)],
    houses: &[(980.0, 2), (2800.0, 1)],
    bunkers: &[1560.0],
    dugouts: &[],
    fobs: [2060.0, 4460.0],
    gap: (120.0, 280.0),
    trenches: 0.5,
    wrecks: &[(4080.0, Car)],
    walls: &[(1460.0, 42.0), (3130.0, 42.0), (4860.0, 42.0)],
    stacks: &[],
    wires: &[],
    river: None,
    ruin: false,
};

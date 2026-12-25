use glam::Vec2;

use crate::Team;
use crate::collapse::{self, Structure};
use crate::place::{Place, Plan};
use crate::decks::{Deck, Mover};
use crate::works::{self, Hall, Parked};

const WIDTH: f32 = 14400.0;
const MID: f32 = WIDTH / 2.0;
const GROUND_STEP: f32 = 20.0;
/// Forward operating bases a team can take and spawn at, left to right.
pub const FOBS: usize = 5;
/// Half the width of the area around a FOB flag that counts for taking it.
pub const FOB_REACH: f32 = 450.0;
const CELL: f32 = 128.0;
/// Height of the open ground before ditches are cut.
const SURFACE: f32 = 300.0;
/// A blast dents the ground over this share of its crater radius, and this share of that deep.
const EARTH_GIVE: f32 = 1.1;
const DENT: f32 = 0.16;
/// Largest side of a building block.
const BLOCK: f32 = 40.0;
/// Base building: inner wall x, slab and wall thickness, door height.
const BASE_W: f32 = 460.0;
/// The deepest mud. Up to the shins of a standing soldier.
pub const MUD_DEPTH: f32 = 10.0;
/// Floor of a roofed trench under the field, deep enough to stand up in under the roof.
const DUGOUT_DEPTH: f32 = 80.0;
const WALL: f32 = 20.0;
pub(crate) const SLAB: f32 = 16.0;
const DOOR: f32 = 100.0;
/// Floor between a window and the hole in the floor.
const LEDGE: f32 = 40.0;
const STOREY: f32 = 250.0;
const BUNKER_W: f32 = 230.0;
/// Thickness of a free-standing brick wall.
const GARDEN_WALL: f32 = 18.0;
const WIRE: Vec2 = Vec2::new(110.0, 24.0);
/// The river bed is this far under the bridge. Ground water fills it to the waist.
const RIVER_DEPTH: f32 = 110.0;

/// A wall edge. `normal` points out of the solid side.
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub a: Vec2,
    pub b: Vec2,
    pub normal: Vec2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Material {
    /// The open ground.
    Earth,
    Concrete,
    Metal,
    Wood,
    /// Building walls and floors, cut into blocks. Blasts knock blocks out.
    Brick,
    /// What is left of a fallen house, in a heap.
    Rubble,
}

/// What a piece belongs to, by its index there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Loose,
    Room(u16),
    Stack(u16),
    Tree(u16),
    Wreck(u16),
    Rubble,
    /// Built only in the rail yard or at the dam, and drawn by its own view.
    Works,
}

impl Material {
    /// Damage a piece takes before it breaks.
    pub fn hp(self) -> f32 {
        match self {
            Material::Metal => 320.0,
            Material::Brick => 120.0,
            Material::Wood => 60.0,
            _ => f32::INFINITY,
        }
    }
}

/// A solid polygon, points counter-clockwise.
#[derive(Clone, Debug)]
pub struct Platform {
    pub points: Vec<Vec2>,
    pub material: Material,
    pub hp: f32,
    /// A broken piece is the jagged lower part of what stood there. It breaks for good next time.
    pub broken: bool,
    /// The building this piece belongs to, index into `Map::buildings`.
    pub building: Option<u16>,
    pub part: Part,
}

impl Platform {
    pub(crate) fn new(points: Vec<Vec2>, material: Material) -> Platform {
        Platform { points, material, hp: material.hp(), broken: false, building: None, part: Part::Loose }
    }

    pub fn bounds(&self) -> (Vec2, Vec2) {
        self.points.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), &q| (lo.min(q), hi.max(q)))
    }

    /// The lower part of the piece with a jagged top. The heights come from its position, so every client gets the same.
    fn break_off(&mut self) {
        let (lo, hi) = self.bounds();
        let h = hi.y - lo.y;
        let mut seed = lo.x.to_bits() ^ lo.y.to_bits().rotate_left(16);
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        self.points = vec![lo, Vec2::new(hi.x, lo.y)];
        for k in (0..=4).rev() {
            let x = lo.x + (hi.x - lo.x) * k as f32 / 4.0;
            // Most of the block stays, so a wall of broken blocks reads as cracked masonry with slits, not chips in the air.
            self.points.push(Vec2::new(x, lo.y + h * (0.6 + 0.25 * next())));
        }
        self.hp = self.material.hp() * 0.5;
        self.broken = true;
    }
}

/// What is left of a broken piece or cover, lying on whatever is under `pos`. No collision.
#[derive(Clone, Copy, Debug)]
pub struct Rubble {
    pub pos: Vec2,
    pub width: f32,
    pub material: Material,
}

/// A blast or a bullet hitting the terrain. Earth in `radius` is dug out, pieces in reach take `power` damage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainHit {
    pub pos: Vec2,
    pub radius: f32,
    pub power: f32,
}

/// Crates in front of soldiers break from a hit this strong.
const COVER_POWER: f32 = 60.0;
/// A blast this strong knocks a cracked house block out of its wall.
const KNOCK_OUT: f32 = 150.0;
/// Sandbags higher than this lose their top rows first.
const LOW_COVER: f32 = 22.0;

#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    pub point: Vec2,
    pub normal: Vec2,
    /// 0..1 along the ray.
    pub t: f32,
}

/// Open ground cut by ditches, with houses on it. y points up.
#[derive(Clone, Debug)]
pub struct Map {
    pub seed: u64,
    pub width: f32,
    /// Ground top heights, one every `ground_step` units from x = 0.
    pub ground: Vec<f32>,
    pub ground_step: f32,
    /// The ground before any blast. Dents are measured from it, so they never add up to a pit.
    surface: Vec<f32>,
    /// The ground polygon goes down to this y.
    pub ground_bottom: f32,
    pub platforms: Vec<Platform>,
    /// All solid edges, ground and platforms.
    pub segments: Vec<Segment>,
    /// Building interiors drawn behind soldiers, no collision: (min, max).
    pub backdrops: Vec<(Vec2, Vec2)>,
    /// Crates and sandbags drawn in front of soldiers, no collision: (min, max).
    pub covers: Vec<(Vec2, Vec2)>,
    /// Belts of barbed wire, no collision: (min, max). Soldiers wade through them slowly, a blast clears them.
    pub wires: Vec<(Vec2, Vec2)>,
    pub wrecks: Vec<Wreck>,
    /// The whole length of each broken bridge, from bank to bank: (min, max) of its deck.
    pub bridges: Vec<(Vec2, Vec2)>,
    pub rubble: Vec<Rubble>,
    /// Spots where soldiers slowly heal.
    pub heal_spots: Vec<Vec2>,
    /// Spawn building of each side, by `Team::index`: the attackers use the Red one. (min, max).
    pub bases: [(Vec2, Vec2); 2],
    /// Foot of each FOB flag, left to right.
    pub fobs: [Vec2; FOBS],
    /// Floor heights inside each base, bottom to top. Same for both bases.
    pub base_floors: Vec<f32>,
    pub buildings: Vec<Building>,
    pub structure: Structure,
    pub stairs: Vec<Stair>,
    pub ladders: Vec<Ladder>,
    /// Every hit on the terrain so far, in order. Clients replay them on the generated map.
    pub hits: Vec<TerrainHit>,
    /// Depth of soft mud on each ground column, up to `MUD_DEPTH`. Feet sink into it and it slows the run.
    pub mud: Vec<f32>,
    /// The covered part of each roofed trench, from its floor to the underside of its roof: (min, max).
    pub tunnels: Vec<(Vec2, Vec2)>,
    /// Walkways, in the rail yard first the bays of the trestle from left to right.
    pub decks: Vec<Deck>,
    /// The cars of the train.
    pub movers: Vec<Mover>,
    /// Where the track is in the open, between the two tunnel mouths.
    pub track: Option<(f32, f32)>,
    pub halls: Vec<Hall>,
    pub parked: Vec<Parked>,
    /// Goes up whenever the solid shapes change, so the client knows to redraw them.
    pub revision: u32,
    /// Segment indices per `CELL` wide x column.
    grid: Vec<Vec<u32>>,
}

/// A steep steel flight of stairs along the back wall, up through a hole in a floor or the roof.
/// It is behind the soldiers and blocks nothing. It falls with its building.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stair {
    /// Where the feet stand at the bottom and at the top, level with the floors.
    pub foot: Vec2,
    pub top: Vec2,
    pub building: Option<u16>,
}

impl Stair {
    /// Height of the steps at `x`, or none when `x` is past either end.
    pub fn height_at(&self, x: f32) -> Option<f32> {
        let t = (x - self.foot.x) / (self.top.x - self.foot.x);
        (-0.001..=1.001).contains(&t).then(|| self.foot.y + (self.top.y - self.foot.y) * t.clamp(0.0, 1.0))
    }
}

/// A steel ladder on an outer wall, up to a window or a roof. It blocks nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ladder {
    /// Where the feet stand at the bottom.
    pub foot: Vec2,
    /// Height of the edge it leads to.
    pub top: f32,
    /// 1 when the wall is to its right, -1 to its left.
    pub wall: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WreckKind {
    Car,
    Tank,
}

/// A burnt-out vehicle: steel cover that nothing breaks.
#[derive(Clone, Copy, Debug)]
pub struct Wreck {
    pub kind: WreckKind,
    /// The lower left corner.
    pub foot: Vec2,
    /// 1 when it points right.
    pub facing: f32,
}

impl WreckKind {
    pub fn size(self) -> Vec2 {
        match self {
            WreckKind::Car => Vec2::new(112.0, 40.0),
            WreckKind::Tank => Vec2::new(160.0, 64.0),
        }
    }

    /// Solid shapes of one that points right, counter-clockwise from its lower left corner.
    fn shapes(self) -> &'static [&'static [(f32, f32)]] {
        match self {
            WreckKind::Car => &[&[(2.0, -4.0), (110.0, -4.0), (110.0, 22.0), (80.0, 27.0), (66.0, 40.0), (28.0, 40.0), (4.0, 26.0)]],
            WreckKind::Tank => &[
                &[(12.0, -4.0), (148.0, -4.0), (160.0, 16.0), (140.0, 40.0), (8.0, 40.0), (0.0, 20.0)],
                &[(40.0, 40.0), (108.0, 40.0), (96.0, 64.0), (48.0, 64.0)],
            ],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Building {
    /// Its interior wall in `Map::backdrops`.
    pub backdrop: (Vec2, Vec2),
    pub storeys: u8,
    /// Rooms side by side on each storey.
    pub bays: u8,
    /// The floor of each storey from the ground up, then the top of the roof.
    pub levels: [f32; MAX_STOREYS + 1],
    /// Its rooms in `Structure::rooms`: from the first to before the last.
    pub rooms: (u16, u16),
}

const MAX_STOREYS: usize = 5;

/// The left half of a map. `generate` mirrors it onto the right half.
#[derive(Default)]
pub(crate) struct Half {
    pub(crate) platforms: Vec<Platform>,
    pub(crate) backdrops: Vec<(Vec2, Vec2)>,
    pub(crate) covers: Vec<(Vec2, Vec2)>,
    pub(crate) heal_spots: Vec<Vec2>,
    pub(crate) halls: Vec<Hall>,
    pub(crate) parked: Vec<Parked>,
    /// Breakable pieces added from now on belong to this building.
    building: Option<u16>,
    buildings: Vec<Building>,
    stairs: Vec<Stair>,
    pub(crate) ladders: Vec<Ladder>,
    wires: Vec<(Vec2, Vec2)>,
    wrecks: Vec<Wreck>,
}

impl Half {
    pub(crate) fn solid(&mut self, material: Material, x0: f32, y0: f32, x1: f32, y1: f32) {
        let mut p = Platform::new(rect(x0, y0, x1, y1), material);
        p.building = self.building.filter(|_| p.hp.is_finite());
        self.platforms.push(p);
    }

    pub(crate) fn stair(&mut self, foot: Vec2, top: Vec2) {
        self.stairs.push(Stair { foot, top, building: self.building });
    }

    /// `foot` is the lower left corner.
    fn wreck(&mut self, kind: WreckKind, foot: Vec2, facing: f32) {
        for shape in kind.shapes() {
            let mut points: Vec<Vec2> = shape.iter().map(|&(x, y)| Vec2::new(if facing > 0.0 { x } else { kind.size().x - x }, y) + foot).collect();
            if facing < 0.0 {
                points.reverse();
            }
            let part = Part::Wreck(self.wrecks.len() as u16);
            self.platforms.push(Platform { hp: f32::INFINITY, part, ..Platform::new(points, Material::Metal) });
        }
        self.wrecks.push(Wreck { kind, foot, facing });
    }

    fn start_building(&mut self) {
        self.building = Some(self.buildings.len() as u16);
    }

    /// `tops` are the floors over the ground floor, then the top of the roof.
    fn finish_building(&mut self, backdrop: (Vec2, Vec2), tops: &[f32]) {
        let mut levels = [backdrop.0.y; MAX_STOREYS + 1];
        levels[1..=tops.len()].copy_from_slice(tops);
        self.buildings.push(Building { backdrop, storeys: tops.len() as u8, bays: 1, levels, rooms: (0, 0) });
        self.backdrops.push(backdrop);
        self.building = None;
    }

    /// A breakable box, cut into blocks of at most `BLOCK` per side.
    pub(crate) fn bricks(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.blocks(Material::Brick, x0, y0, x1, y1);
    }

    fn blocks(&mut self, material: Material, x0: f32, y0: f32, x1: f32, y1: f32) {
        let (nx, ny) = (((x1 - x0) / BLOCK).ceil() as usize, ((y1 - y0) / BLOCK).ceil() as usize);
        let x = |i: usize| x0 + (x1 - x0) * i as f32 / nx as f32;
        let y = |j: usize| y0 + (y1 - y0) * j as f32 / ny as f32;
        for i in 0..nx {
            for j in 0..ny {
                self.solid(material, x(i), y(j), x(i + 1), y(j + 1));
            }
        }
    }
}

/// Mud on the floor of every roofed trench, and patches out in the open: more of them in low ground, none
/// in standing water, the bases, the houses or at the FOB flags. The map is mirrored, so the mud is too.
/// Mud on the ground. `trenches` are trench floors with their own mud depth.
fn mud_patches(map: &Map, trenches: &[(f32, f32, f32)]) -> Vec<f32> {
    let s = (map.seed % 977) as f32;
    let n = map.ground.len();
    let water = crate::water::initial_depth(map);
    (0..n)
        .map(|i| {
            let x = i as f32 * map.ground_step;
            if let Some(&(_, _, mud)) = trenches.iter().find(|&&(a, b, _)| x > a - 10.0 && x < b + 10.0) {
                return mud;
            }
            if (i.saturating_sub(4)..(i + 5).min(n)).any(|k| water[k] > 0.0) {
                return 0.0;
            }
            let m = x.min(map.width - x);
            let indoors = map.backdrops.iter().any(|(lo, hi)| x > lo.x - 40.0 && x < hi.x + 40.0);
            let flag = map.fobs.iter().any(|f| (f.x - x).abs() < 160.0);
            if m < BASE_W + 300.0 || indoors || flag {
                return 0.0;
            }
            let around = (i.saturating_sub(6)..(i + 7).min(n)).map(|k| map.ground[k]).sum::<f32>() / (i + 7).min(n).saturating_sub(i.saturating_sub(6)) as f32;
            let low = ((around - map.ground[i]) / 30.0).clamp(0.0, 1.0);
            let patch = (m * 0.0041 + s).sin() + (m * 0.0107 + s * 1.3).sin() * 0.7;
            ((patch + low * 0.8 - 0.9) * 12.0).clamp(0.0, MUD_DEPTH)
        })
        .collect()
}

impl Map {
    pub fn generate(seed: u64) -> Map {
        let mut rng = fastrand::Rng::with_seed(seed);
        let place = Place::of(seed);
        let plan = place.plan();
        let mut half = Half::default();
        let mut surface = surface_line(&mut rng, plan);
        let floors = vec![SURFACE, SURFACE + STOREY];
        base(&mut half, &floors);

        let houses: Vec<(f32, f32, u8)> = plan
            .houses
            .iter()
            .map(|&(x, storeys)| {
                let (lo, hi) = [(260.0, 320.0), (340.0, 420.0), (280.0, 340.0), (200.0, 240.0), (220.0, 260.0)][storeys as usize - 1];
                (x + rng.f32() * 80.0, range(&mut rng, lo, hi), storeys)
            })
            .collect();
        let fobs = plan.fobs.map(|x| x + (rng.f32() - 0.5) * 120.0);
        let ruin = if plan.ruin { MID - 170.0 } else { MID - 300.0 };
        // Flat ground under all that is built: left edge and width.
        let mut sites: Vec<(f32, f32)> = houses.iter().map(|&(x, w, _)| (x, w)).collect();
        sites.extend(place.halls());
        sites.extend(plan.bunkers.iter().map(|&x| (x, BUNKER_W)));
        sites.extend(plan.wrecks.iter().map(|&(x, kind)| (x, kind.size().x)));
        sites.extend(plan.wires.iter().map(|&x| (x, WIRE.x)));
        sites.extend(plan.walls.iter().map(|&(x, _)| (x, GARDEN_WALL)));
        sites.extend(plan.stacks.iter().map(|&(x, _)| (x - 30.0, 60.0)));
        // Ditches keep off all of it, off the FOB yards and off the slopes.
        let mut keep_flat: Vec<(f32, f32)> = vec![(0.0, BASE_W + 260.0), (ruin - 90.0, MID)];
        keep_flat.extend(sites.iter().map(|&(x, w)| (x - 90.0, x + w + 90.0)));
        keep_flat.extend(fobs.map(|x| (x - 300.0, x + 300.0)));
        keep_flat.extend(plan.relief.windows(2).filter(|w| w[0].1 != w[1].1).map(|w| (w[0].0 - 60.0, w[1].0 + 60.0)));
        keep_flat.extend(place.valley().map(|x| (x, MID)));
        keep_flat.extend(plan.river.map(|(a, b)| (a - 160.0, b + 160.0)));
        // Trenches dug deeper than a ditch, with a timber roof over the middle: a short tunnel under the field.
        let dugouts: Vec<(f32, f32)> = plan.dugouts.iter().map(|&x| (x + rng.f32() * 40.0, range(&mut rng, 340.0, 400.0))).collect();
        let mut trenches = Vec::new();
        let mut tunnels = Vec::new();
        for &(x, w) in &dugouts {
            let top = surface[(x / GROUND_STEP) as usize];
            ditch(&mut surface, x, w, DUGOUT_DEPTH);
            let side = DUGOUT_DEPTH * 0.8;
            // Logs under a thick layer of earth, so the field runs on over the dugout.
            let (x0, x1) = (x + side + 10.0, x + w - side - 10.0);
            half.platforms.push(Platform::new(vec![Vec2::new(x0, top - 20.0), Vec2::new(x1, top - 20.0), Vec2::new(x1 - 6.0, top + 3.0), Vec2::new(x0 + 6.0, top + 3.0)], Material::Earth));
            trenches.push((x + side, x + w - side, MUD_DEPTH * 0.8));
            tunnels.push((Vec2::new(x0, top - DUGOUT_DEPTH), Vec2::new(x1, top - 20.0)));
            keep_flat.push((x - 50.0, x + w + 50.0));
        }
        keep_flat.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut x = BASE_W + 260.0;
        while x < ruin {
            x += range(&mut rng, plan.gap.0, plan.gap.1);
            let (w, depth) = if rng.f32() < plan.trenches { (range(&mut rng, 150.0, 260.0), range(&mut rng, 46.0, 62.0)) } else { (range(&mut rng, 50.0, 80.0), range(&mut rng, 28.0, 40.0)) };
            if x > ruin {
                break;
            }
            if let Some(&(_, end)) = keep_flat.iter().find(|&&(a, b)| x + w + 40.0 > a && x - 40.0 < b) {
                x = end;
                continue;
            }
            ditch(&mut surface, x, w, depth);
            // Trench floors never hold water: most are deep mud, the rest a damp skin of it.
            let deep = ((x * 0.0173).sin() * 43758.5).fract().abs() < 0.65;
            let mud = if deep { MUD_DEPTH * (0.5 + 0.4 * ((x * 0.031).sin() * 0.5 + 0.5)) } else { MUD_DEPTH * 0.15 };
            trenches.push((x + w * 0.15, x + w * 0.85, mud));
            // Sandbags on the lip that faces the enemy.
            if w > 120.0 && rng.bool() {
                let lip = x + w + 6.0;
                let y = surface[((lip + 30.0) / GROUND_STEP) as usize];
                half.covers.push((Vec2::new(lip, y - 4.0), Vec2::new(lip + 60.0, y + 26.0)));
            }
            x += w;
        }
        for (x0, w) in sites.iter().copied().chain(fobs.map(|x| (x - 260.0, 520.0))).chain([(ruin, MID - ruin)]).chain(place.valley().map(|x| (x, MID - x))) {
            level(&mut surface, x0 - 20.0, x0 + w + 20.0);
        }
        let bridge = plan.river.map(|(a, b)| river(&mut half, &mut surface, a, b));
        let at = |x: f32| surface[((x / GROUND_STEP).round() as usize).min(surface.len() - 1)];

        for (k, &(x, w, storeys)) in houses.iter().enumerate() {
            let (_, roof) = building(&mut half, &mut rng, x, w, storeys, &at);
            if k == 0 {
                half.heal_spots.push(Vec2::new(x + w * 0.5, at(x)));
            } else if storeys == 2 {
                half.heal_spots.push(Vec2::new(x + 60.0, roof - STOREY + 10.0));
            }
        }
        for &x in plan.bunkers {
            bunker(&mut half, x, at(x));
            half.heal_spots.push(Vec2::new(x + BUNKER_W * 0.5, at(x)));
        }
        for &(x, w) in place.halls() {
            works::hall(&mut half, x, w, at(x));
        }
        works::valley(&mut half, place, MID, &at);
        if plan.ruin {
            centre_ruin(&mut half, &mut rng, ruin, &at);
        }
        for &(x, kind) in plan.wrecks {
            half.wreck(kind, Vec2::new(x, at(x)), if rng.bool() { 1.0 } else { -1.0 });
        }
        // Never right in front of a door.
        for &(x, h) in plan.walls.iter().filter(|w| !houses.iter().any(|h| w.0 + GARDEN_WALL > h.0 - 60.0 && w.0 < h.0 + h.1 + 60.0)) {
            half.bricks(x, at(x) - 6.0, x + GARDEN_WALL, at(x) + h);
        }
        half.wires.extend(plan.wires.iter().map(|&x| (Vec2::new(x, at(x)), Vec2::new(x, at(x)) + WIRE)));

        // Crates to stand on and hide behind, where nothing else stands.
        let free = |x: f32| x > BASE_W + 180.0 && !sites.iter().chain(&dugouts).any(|&(a, w)| x + 50.0 > a - 10.0 && x < a + w + 20.0);
        let beside = houses.iter().map(|&(x, _, _)| x - 140.0).chain(houses.first().map(|&(x, w, _)| x + w + 80.0));
        for x in beside.chain(plan.bunkers.iter().map(|x| x - 100.0)).chain([ruin - 260.0]).filter(|&x| free(x)) {
            // Sunk into the higher side of a slope, so a jump clears the stack from the lower side too.
            let y = at(x).min(at(x + 40.0));
            half.solid(Material::Wood, x, y - 4.0, x + 40.0, y + 36.0);
            if rng.bool() {
                half.solid(Material::Wood, x + 6.0, y + 36.0, x + 40.0, y + 70.0);
            }
        }
        // Each FOB yard has a sandbag wall on both sides of the flag and a crate stack.
        for fob in fobs {
            for x in [fob - 230.0, fob + 170.0] {
                half.covers.push((Vec2::new(x, at(x) - 4.0), Vec2::new(x + 60.0, at(x) + 30.0)));
            }
            let x = fob + rng.f32() * 80.0 - 120.0;
            let y = at(x);
            half.solid(Material::Wood, x, y - 4.0, x + 40.0, y + 36.0);
            half.solid(Material::Wood, x + 40.0, y - 4.0, x + 80.0, y + 36.0);
        }
        let fob_at = |x: f32| Vec2::new(x, at(x));

        let mut ground: Vec<f32> = surface.clone();
        ground.extend(surface.iter().rev().skip(1));
        let flip = |p: Vec2| Vec2::new(WIDTH - p.x, p.y);
        let flip_box = |(a, b): (Vec2, Vec2)| (Vec2::new(WIDTH - b.x, a.y), Vec2::new(WIDTH - a.x, b.y));
        let base_box = (Vec2::new(0.0, SURFACE), Vec2::new(BASE_W, floors[1] + STOREY));
        let mut map = Map {
            seed,
            mud: Vec::new(),
            tunnels: Vec::new(),
            width: WIDTH,
            surface: ground.clone(),
            ground,
            ground_step: GROUND_STEP,
            ground_bottom: -1500.0,
            platforms: Vec::new(),
            segments: Vec::new(),
            backdrops: half.backdrops.iter().copied().chain(half.backdrops.iter().copied().map(flip_box)).collect(),
            covers: half.covers.iter().copied().chain(half.covers.iter().copied().map(flip_box)).collect(),
            wires: half.wires.iter().copied().chain(half.wires.iter().copied().map(flip_box)).collect(),
            wrecks: half.wrecks.iter().copied().chain(half.wrecks.iter().map(|w| Wreck { foot: Vec2::new(WIDTH - w.foot.x - w.kind.size().x, w.foot.y), facing: -w.facing, ..*w })).collect(),
            bridges: bridge.into_iter().flat_map(|b| [b, flip_box(b)]).collect(),
            rubble: Vec::new(),
            heal_spots: half.heal_spots.iter().copied().chain(half.heal_spots.iter().copied().map(flip)).collect(),
            bases: [base_box, flip_box(base_box)],
            fobs: [fob_at(fobs[0]), fob_at(fobs[1]), fob_at(MID), flip(fob_at(fobs[1])), flip(fob_at(fobs[0]))],
            base_floors: floors,
            buildings: Vec::new(),
            structure: Structure::default(),
            stairs: Vec::new(),
            ladders: Vec::new(),
            hits: Vec::new(),
            decks: Vec::new(),
            movers: Vec::new(),
            track: None,
            halls: half.halls.iter().flat_map(|h| [*h, Hall { min: Vec2::new(WIDTH - h.max.x, h.min.y), max: Vec2::new(WIDTH - h.min.x, h.max.y) }]).collect(),
            parked: half.parked.iter().flat_map(|p| [*p, Parked { foot: flip(p.foot), out: -p.out, ..*p }]).collect(),
            revision: 0,
            grid: Vec::new(),
        };
        let right = half.buildings.iter().map(|b| Building { backdrop: flip_box(b.backdrop), ..*b });
        map.buildings = half.buildings.iter().copied().chain(right).collect();
        let mirrored = half.stairs.iter().map(|st| Stair { foot: flip(st.foot), top: flip(st.top), building: st.building.map(|b| b + half.buildings.len() as u16) });
        map.stairs = half.stairs.iter().copied().chain(mirrored).collect();
        map.ladders = half.ladders.iter().flat_map(|&l| [l, Ladder { foot: flip(l.foot), wall: -l.wall, ..l }]).collect();
        for p in half.platforms {
            // Mirroring reverses the winding; reversing the order restores counter-clockwise.
            let mut mirrored = Platform::new(p.points.iter().rev().map(|&q| flip(q)).collect(), p.material);
            mirrored.hp = p.hp;
            mirrored.building = p.building.map(|b| b + half.buildings.len() as u16);
            mirrored.part = if let Part::Wreck(i) = p.part { Part::Wreck(i + half.wrecks.len() as u16) } else { p.part };
            map.platforms.push(mirrored);
            map.platforms.push(p);
        }
        collapse::build(&mut map, plan.stacks);
        works::finish(&mut map, place);
        map.build_segments();
        let floors: Vec<(f32, f32, f32)> = trenches.iter().flat_map(|&(a, b, m)| [(a, b, m), (WIDTH - b, WIDTH - a, m)]).collect();
        map.mud = mud_patches(&map, &floors);
        map.tunnels = tunnels.iter().flat_map(|&(lo, hi): &(Vec2, Vec2)| [(lo, hi), (Vec2::new(WIDTH - hi.x, lo.y), Vec2::new(WIDTH - lo.x, hi.y))]).collect();
        map
    }

    /// Flat ground at `height`, no platforms.
    pub fn flat(width: f32, height: f32) -> Map {
        let mut map = Map {
            seed: 0,
            width,
            surface: vec![height; (width / GROUND_STEP) as usize + 1],
            ground: vec![height; (width / GROUND_STEP) as usize + 1],
            mud: vec![0.0; (width / GROUND_STEP) as usize + 1],
            tunnels: Vec::new(),
            ground_step: GROUND_STEP,
            ground_bottom: height - 400.0,
            platforms: Vec::new(),
            segments: Vec::new(),
            backdrops: Vec::new(),
            covers: Vec::new(),
            wires: Vec::new(),
            wrecks: Vec::new(),
            bridges: Vec::new(),
            rubble: Vec::new(),
            heal_spots: Vec::new(),
            bases: [(Vec2::ZERO, Vec2::ZERO); 2],
            fobs: std::array::from_fn(|k| Vec2::new(width * (k as f32 + 1.0) / (FOBS as f32 + 1.0), height)),
            base_floors: vec![height],
            buildings: Vec::new(),
            structure: Structure::default(),
            stairs: Vec::new(),
            ladders: Vec::new(),
            hits: Vec::new(),
            decks: Vec::new(),
            movers: Vec::new(),
            track: None,
            halls: Vec::new(),
            parked: Vec::new(),
            revision: 0,
            grid: Vec::new(),
        };
        map.build_segments();
        map
    }

    /// Applies hits in order: dents the earth, and breaks crates and building blocks.
    pub fn hit(&mut self, hits: &[TerrainHit]) {
        let mut changed = false;
        for &h in hits {
            changed |= self.apply(h);
        }
        if changed {
            self.revision += 1;
            self.build_segments();
        }
    }

    fn apply(&mut self, hit: TerrainHit) -> bool {
        // Rounded like snapshots send them, so every client digs the exact same hole.
        let center = (hit.pos * 8.0).round() / 8.0;
        let (radius, power) = ((hit.radius * 8.0).round() / 8.0, hit.power.round());
        self.hits.push(TerrainHit { pos: center, radius, power });
        if radius == 0.0 {
            return self.carry_out(power);
        }
        let mut changed = false;
        // Bullets and blasts break a house block down to a stub at most. A blast also leaves a shallow dent
        // in the ground and takes loose pieces away.
        let blast = radius > 10.0;
        if blast {
            let r = radius * EARTH_GIVE;
            for (i, (h, &surface)) in self.ground.iter_mut().zip(&self.surface).enumerate() {
                let x = i as f32 * self.ground_step;
                let near = 1.0 - Vec2::new(x, surface).distance_squared(center) / (r * r);
                if near <= 0.0 {
                    continue;
                }
                // Bumps a few columns wide, not spikes from one column to the next, so water in the dent has no
                // teeth sticking out of it.
                let (k, f) = ((x / 60.0).floor(), (x / 60.0).fract());
                let bump = jag(k, center) + (jag(k + 1.0, center) - jag(k, center)) * f * f * (3.0 - 2.0 * f);
                let y = h.min(surface - r * DENT * near * (0.7 + 0.6 * bump));
                changed |= y != *h;
                *h = y;
            }
        }
        let reach = |(min, max): (Vec2, Vec2)| center.clamp(min, max).distance(center) < radius;
        let before = (self.covers.len(), self.wires.len());
        let (mut damaged, mut broke) = self.strike(center, radius, power, blast);
        if blast {
            for d in self.decks.iter_mut().filter(|d| d.hp.is_finite() && !d.down) {
                if reach((Vec2::new(d.a, d.y - 30.0), Vec2::new(d.b, d.y))) {
                    d.hp -= power;
                    damaged = true;
                }
            }
        }
        if blast {
            broke |= self.shock(center, radius, power) | self.scatter_heap(center, radius) | self.shove_wrecks(center, radius);
        }
        if blast && power >= COVER_POWER {
            self.wires.retain(|&w| !reach(w));
            for (min, max) in self.covers.iter_mut().filter(|c| reach(**c)) {
                self.rubble.push(Rubble { pos: Vec2::new((min.x + max.x) * 0.5, min.y), width: max.x - min.x, material: Material::Wood });
                // The top rows burst first. A shell takes all of it.
                let left = if max.y - min.y > LOW_COVER && power < 1000.0 { (max.y - min.y) * 0.55 } else { 0.0 };
                max.y = min.y + left;
                broke = true;
            }
            self.covers.retain(|(min, max)| max.y > min.y);
        }
        let changed = changed || broke || before != (self.covers.len(), self.wires.len());
        // A hit on metal or concrete changes nothing, so clients need not hear of it.
        if !changed && !damaged {
            self.hits.pop();
        }
        changed
    }

    /// Damages the pieces round a hit. Returns if any was hit, and if any broke.
    pub(crate) fn strike(&mut self, center: Vec2, radius: f32, power: f32, blast: bool) -> (bool, bool) {
        let reach = |(min, max): (Vec2, Vec2)| center.clamp(min, max).distance(center) < radius;
        let before = self.platforms.len();
        let mut damaged = false;
        let mut broke = false;
        for p in self.platforms.iter_mut().filter(|p| p.hp.is_finite()) {
            if reach(p.bounds()) {
                p.hp -= power;
                damaged = true;
                // A hit that just breaks a whole piece leaves its lower part standing. A big blast takes all of it.
                // Bullets never take the last of a block, and a log has no lower part.
                let enough = if p.building.is_some() { 4.0 } else { 1.0 };
                if p.hp <= 0.0 && !p.broken && !matches!(p.part, Part::Tree(_)) && (!blast || p.hp > -p.material.hp() * enough) {
                    p.break_off();
                    broke = true;
                } else if !blast || (p.building.is_some() && power < KNOCK_OUT) {
                    p.hp = p.hp.max(1.0);
                }
            }
        }
        for p in self.platforms.iter().filter(|p| p.hp <= 0.0) {
            let (lo, hi) = p.bounds();
            self.rubble.push(Rubble { pos: Vec2::new((lo.x + hi.x) * 0.5, lo.y), width: hi.x - lo.x, material: p.material });
        }
        self.platforms.retain(|p| p.hp > 0.0);
        // A bullet that breaks the crate under another one drops the top one too.
        if blast || broke || before != self.platforms.len() {
            self.drop_loose(center, radius);
        }
        (damaged, broke || before != self.platforms.len())
    }

    /// The stairs nearest to feet at `pos`, and the step on them nearest to the feet. With `way` above 0 stairs
    /// whose step is above the feet come first, below 0 stairs whose step is below them. On a landing between two
    /// flights this picks the one the soldier wants to go on.
    pub fn stair_near(&self, pos: Vec2, way: f32) -> Option<(Stair, Vec2)> {
        let behind = |step: Vec2| (way > 0.0 && step.y < pos.y - 1.0) || (way < 0.0 && step.y > pos.y + 1.0);
        self.stairs
            .iter()
            .map(|st| {
                let x = pos.x.clamp(st.foot.x.min(st.top.x), st.foot.x.max(st.top.x));
                (*st, Vec2::new(x, st.height_at(x).unwrap()))
            })
            .min_by(|a, b| (behind(a.1), a.1.distance(pos)).partial_cmp(&(behind(b.1), b.1.distance(pos))).unwrap())
    }

    /// Takes out the breakable pieces near the hit that touch nothing, as rubble. House blocks stay: a wall with a
    /// broken block in it still holds what is above the hole.
    /// Only pieces near the hit can have lost their support, and checking all of them on every bullet costs too much.
    fn drop_loose(&mut self, center: Vec2, radius: f32) {
        let bounds: Vec<(Vec2, Vec2)> = self.platforms.iter().map(Platform::bounds).collect();
        let touches = |(a0, a1): (Vec2, Vec2), (b0, b1): (Vec2, Vec2)| a0.x <= b1.x + 0.5 && b0.x <= a1.x + 0.5 && a0.y <= b1.y + 0.5 && b0.y <= a1.y + 0.5;
        let loose: Vec<bool> = (0..bounds.len())
            .map(|i| {
                let p = &self.platforms[i];
                if !p.hp.is_finite() || p.building.is_some() {
                    return false;
                }
                let (lo, hi) = bounds[i];
                if center.clamp(lo, hi).distance(center) > radius + 2.0 * BLOCK {
                    return false;
                }
                let on_ground = [lo.x, (lo.x + hi.x) * 0.5, hi.x].into_iter().any(|x| lo.y <= self.ground_height(x) + 1.0);
                !on_ground && !(0..bounds.len()).any(|j| j != i && touches(bounds[i], bounds[j]))
            })
            .collect();
        for (i, p) in self.platforms.iter().enumerate().filter(|&(i, _)| loose[i]) {
            let (lo, hi) = bounds[i];
            self.rubble.push(Rubble { pos: Vec2::new((lo.x + hi.x) * 0.5, lo.y), width: hi.x - lo.x, material: p.material });
        }
        let mut i = 0;
        self.platforms.retain(|_| {
            i += 1;
            !loose[i - 1]
        });
    }

    pub(crate) fn build_segments(&mut self) {
        let mut segs = Vec::new();
        for i in 0..self.ground.len() - 1 {
            let a = Vec2::new(i as f32 * self.ground_step, self.ground[i]);
            let b = Vec2::new((i + 1) as f32 * self.ground_step, self.ground[i + 1]);
            segs.push(edge(a, b));
        }
        let edges = || self.platforms.iter().flat_map(|p| (0..p.points.len()).map(|i| (p.points[i], p.points[(i + 1) % p.points.len()])));
        let key = |a: Vec2, b: Vec2| [a.x, a.y, b.x, b.y].map(f32::to_bits);
        // An edge two blocks share is inside the wall. Leaving it out keeps feet from catching on block seams.
        let all: std::collections::HashSet<[u32; 4]> = edges().map(|(a, b)| key(a, b)).collect();
        for (a, b) in edges().filter(|&(a, b)| !all.contains(&key(b, a))) {
            // Counter-clockwise polygon: the outside is on the right of each edge.
            segs.push(Segment { a, b, normal: -(b - a).perp().normalize() });
        }
        // Cover crates are solid boxes: they stop bullets and soldiers, who vault or jump over them.
        for &(min, max) in &self.covers {
            let corners = [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
            for k in 0..4 {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                segs.push(Segment { a, b, normal: -(b - a).perp().normalize() });
            }
        }
        self.grid = vec![Vec::new(); (self.width / CELL).ceil() as usize];
        for (i, s) in segs.iter().enumerate() {
            for c in self.col(s.a.x.min(s.b.x))..=self.col(s.a.x.max(s.b.x)) {
                self.grid[c].push(i as u32);
            }
        }
        self.segments = segs;
    }

    fn col(&self, x: f32) -> usize {
        ((x / CELL).floor() as isize).clamp(0, self.grid.len() as isize - 1) as usize
    }

    /// Mud depth at `x` on the ground.
    pub fn mud_at(&self, x: f32) -> f32 {
        let f = (x / self.ground_step).clamp(0.0, (self.mud.len() - 1) as f32);
        let i = (f as usize).min(self.mud.len() - 2);
        let t = f - i as f32;
        self.mud[i] * (1.0 - t) + self.mud[i + 1] * t
    }

    pub fn ground_height(&self, x: f32) -> f32 {
        let f = (x / self.ground_step).clamp(0.0, (self.ground.len() - 1) as f32);
        let i = (f as usize).min(self.ground.len() - 2);
        let t = f - i as f32;
        self.ground[i] * (1.0 - t) + self.ground[i + 1] * t
    }

    /// First solid edge between `from` and `to`. Only edges facing the ray count.
    pub fn raycast(&self, from: Vec2, to: Vec2) -> Option<RayHit> {
        let fixed = self.solid_ray(from, to);
        match (fixed, self.mover_ray(from, to)) {
            (Some(a), Some(b)) => Some(if b.t < a.t { b } else { a }),
            (a, b) => a.or(b),
        }
    }

    fn solid_ray(&self, from: Vec2, to: Vec2) -> Option<RayHit> {
        let d = to - from;
        let (first, last) = (self.col(from.x), self.col(to.x));
        let mut best: Option<RayHit> = None;
        let mut c = first;
        loop {
            for &i in &self.grid[c] {
                let s = &self.segments[i as usize];
                if d.dot(s.normal) >= 0.0 {
                    continue;
                }
                let e = s.b - s.a;
                let denom = d.perp_dot(e);
                if denom.abs() < 1e-6 {
                    continue;
                }
                let w = s.a - from;
                let t = w.perp_dot(e) / denom;
                let u = w.perp_dot(d) / denom;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) && best.is_none_or(|h| t < h.t) {
                    best = Some(RayHit { point: from + d * t, normal: s.normal, t });
                }
            }
            // Columns are walked in ray order, so a hit inside this column beats anything in later ones.
            if c == last || best.is_some_and(|h| self.col(h.point.x) == c) {
                return best;
            }
            c = if last > first { c + 1 } else { c - 1 };
        }
    }

    /// Under a building or a base, where no rain falls and no water stands.
    pub fn indoors(&self, x: f32) -> bool {
        let under = self.backdrops.iter().chain(&self.bases).any(|(lo, hi)| x > lo.x - 20.0 && x < hi.x + 20.0);
        // The ground floor falls last, so a gap there is open to the sky.
        under && !self.structure.rooms.iter().any(|r| r.storey == 0 && !r.stands() && x > r.min.x && x < r.max.x)
    }

    /// What a point inside the terrain is made of. Covers count as wood, open ground as earth.
    pub fn material_at(&self, p: Vec2) -> Material {
        let inside = |pts: &[Vec2]| {
            let mut odd = false;
            for (i, a) in pts.iter().enumerate() {
                let b = pts[(i + 1) % pts.len()];
                if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                    odd = !odd;
                }
            }
            odd
        };
        if self.covers.iter().any(|&(min, max)| p.cmpge(min).all() && p.cmple(max).all()) {
            return Material::Wood;
        }
        self.platforms.iter().find(|pl| inside(&pl.points)).map_or(Material::Earth, |pl| pl.material)
    }

    pub fn line_of_sight(&self, a: Vec2, b: Vec2) -> bool {
        self.raycast(a, b).is_none()
    }

    /// Pushes a circle out of the walls it overlaps. Returns the total push and the normal of the deepest contact.
    pub fn push_out_circle(&self, center: Vec2, radius: f32) -> Option<(Vec2, Vec2)> {
        let mut c = center;
        let mut deepest: Option<(f32, Vec2)> = None;
        let (first, last) = (self.col(center.x - radius), self.col(center.x + radius));
        for col in first..=last {
            for &i in &self.grid[col] {
                let s = &self.segments[i as usize];
                // A segment in several columns is tested only in the first column of this query it shows up in.
                if col > first && self.col(s.a.x.min(s.b.x)) < col {
                    continue;
                }
                let e = s.b - s.a;
                let t = ((c - s.a).dot(e) / e.length_squared()).clamp(0.0, 1.0);
                let closest = s.a + e * t;
                let off = c - closest;
                let dist = off.length();
                if dist < radius && off.dot(s.normal) > -1e-3 {
                    let n = if dist > 1e-4 { off / dist } else { s.normal };
                    let depth = radius - dist;
                    c += n * depth;
                    if deepest.is_none_or(|(d, _)| depth > d) {
                        deepest = Some((depth, n));
                    }
                }
            }
        }
        self.mover_push(&mut c, radius, &mut deepest);
        deepest.map(|(_, n)| (c - center, n))
    }

    /// A free spot on one of the floors inside the team's base.
    pub fn spawn_point(&self, team: Team, rng: &mut fastrand::Rng) -> Vec2 {
        // The middle of each floor is solid; holes are at both ends.
        let off = 180.0 + rng.f32() * 110.0;
        let (min, max) = self.bases[team.index()];
        let x = match team {
            Team::Red => min.x + off,
            Team::Blue => max.x - off,
        };
        let floor = self.base_floors[rng.usize(..self.base_floors.len())];
        Vec2::new(x, floor + 1.0)
    }
}

fn edge(a: Vec2, b: Vec2) -> Segment {
    // The ground runs left to right with the solid below, so the outside is on the left of a->b.
    let normal = (b - a).perp().normalize();
    Segment { a, b, normal }
}

fn range(rng: &mut fastrand::Rng, lo: f32, hi: f32) -> f32 {
    lo + rng.f32() * (hi - lo)
}

pub(crate) fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Vec2> {
    vec![Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]
}

/// 0..1, the same for the same ground point and blast on every client.
fn jag(x: f32, center: Vec2) -> f32 {
    let mut h = x.to_bits() ^ center.x.to_bits().rotate_left(11) ^ center.y.to_bits().rotate_left(23);
    h = h.wrapping_mul(0x9E37_79B9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85EB_CA6B);
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Ground heights from x = 0 to the centre: low rolling ground over the plan's relief, flat at the base door and the centre seam.
fn surface_line(rng: &mut fastrand::Rng, plan: &Plan) -> Vec<f32> {
    let n = (MID / GROUND_STEP) as usize + 1;
    let waves: Vec<(f32, f32, f32)> =
        [(14.0, 30.0, 1100.0), (4.0, 9.0, 300.0)].iter().map(|&(a0, a1, l)| (range(rng, a0, a1), l * range(rng, 0.8, 1.2), rng.f32() * 6.28)).collect();
    (0..n)
        .map(|i| {
            let x = i as f32 * GROUND_STEP;
            let calm = ((x - BASE_W) / 200.0).clamp(0.0, 1.0) * ((MID - x) / 200.0).clamp(0.0, 1.0);
            let after = plan.relief.partition_point(|p| p.0 <= x);
            let relief = match (after.checked_sub(1).map(|k| plan.relief[k]), plan.relief.get(after)) {
                (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0),
                (Some(a), None) => a.1,
                _ => 0.0,
            };
            (SURFACE + relief + calm * waves.iter().map(|&(a, l, p)| a * (x / l * 6.28 + p).sin()).sum::<f32>()).round()
        })
        .collect()
}

/// Flattens the ground from x0 to x1 to its mean height, with ramps on both sides.
fn level(surface: &mut [f32], x0: f32, x1: f32) {
    const RAMP: f32 = 120.0;
    let (i0, i1) = ((x0 / GROUND_STEP) as usize, ((x1 / GROUND_STEP) as usize).min(surface.len() - 1));
    let h = surface[i0..=i1].iter().sum::<f32>() / (i1 - i0 + 1) as f32;
    for (i, y) in surface.iter_mut().enumerate() {
        let x = i as f32 * GROUND_STEP;
        let t = 1.0 - ((x0 - x).max(x - x1).max(0.0) / RAMP).min(1.0);
        *y = (*y + (h - *y) * t).round();
    }
}

/// Cuts a ditch with a flat floor and walkable sides, and piles the dirt into low lips on both sides.
fn ditch(surface: &mut [f32], x0: f32, w: f32, depth: f32) {
    let side = (depth * 0.8).min(w * 0.3);
    let top = surface[(x0 / GROUND_STEP) as usize];
    for (i, h) in surface.iter_mut().enumerate() {
        let x = i as f32 * GROUND_STEP;
        let inside = (x - x0).min(x0 + w - x);
        if inside > 0.0 {
            *h = (top - depth * (inside / side).min(1.0)).round();
        } else if inside > -40.0 {
            *h += (10.0 * (1.0 + inside / 40.0)).round();
        }
    }
}

/// The team base at the left end: floors with a door each on the inner wall.
fn base(half: &mut Half, floors: &[f32]) {
    use Material::Concrete;
    let top = *floors.last().unwrap();
    let roof = top + STOREY;
    half.solid(Concrete, -40.0, SURFACE - 40.0, WALL, roof + SLAB);
    half.solid(Concrete, -40.0, roof, BASE_W + 30.0, roof + SLAB);
    let wx = BASE_W - WALL;
    for w in floors.windows(2) {
        half.solid(Concrete, wx, w[0] + DOOR, BASE_W, w[1]);
    }
    half.solid(Concrete, wx, top + DOOR, BASE_W, roof);
    // Upper floors with a hole at the back to climb up through and one at the front to drop down.
    for w in floors.windows(2) {
        half.stair(Vec2::new(WALL + 6.0, w[0]), Vec2::new(170.0, w[1]));
    }
    for &y in &floors[1..] {
        half.solid(Concrete, WALL, y - SLAB, 90.0, y);
        half.solid(Concrete, 170.0, y - SLAB, 300.0, y);
        half.solid(Concrete, 380.0, y - SLAB, wx, y);
    }
    // A balcony outside the top door.
    half.solid(Concrete, BASE_W, top - SLAB, BASE_W + 160.0, top);
    half.backdrops.push((Vec2::new(WALL, SURFACE), Vec2::new(wx, roof)));
}

/// A brick house on a concrete foundation, with a door in each side wall. Two storeys get a steel floor
/// with a hole and stairs up through it, and the roof has a hatch with stairs too. Returns the right edge and the roof height.
fn building(half: &mut Half, rng: &mut fastrand::Rng, x0: f32, w: f32, storeys: u8, at: &impl Fn(f32) -> f32) -> (f32, f32) {
    let x1 = x0 + w;
    let heights: Vec<f32> = (0..=(w / GROUND_STEP) as usize).map(|i| at(x0 + i as f32 * GROUND_STEP)).chain([at(x1)]).collect();
    let y = heights.iter().copied().fold(f32::MIN, f32::max);
    let low = heights.iter().copied().fold(f32::MAX, f32::min);
    let roof = y + 230.0 + (storeys - 1) as f32 * 200.0;
    // Foundation down into the earth, so the floor is flat on a slope.
    half.solid(Material::Concrete, x0 - 10.0, low - 30.0, x1 + 10.0, y);
    half.start_building();
    // A window band on each upper floor, and a hole in each floor on alternating sides to climb up through.
    // The sill is as high as a crouched soldier: crouch to hide, stand to shoot over it.
    let floors: Vec<f32> = (1..storeys).map(|k| y + 210.0 + (k - 1) as f32 * 200.0).collect();
    for wx in [x0, x1 - WALL] {
        let mut from = y + DOOR;
        for &f in &floors {
            half.bricks(wx, from, wx + WALL, f + crate::CROUCH_HEIGHT);
            from = f + 130.0;
        }
        half.bricks(wx, from, wx + WALL, roof);
    }
    let first_left = rng.bool();
    let mut below = y;
    for (k, upper) in floors.iter().copied().chain([roof + SLAB]).enumerate() {
        // The hole stays clear of the wall, so both windows have floor to stand on.
        let left = first_left == (k % 2 == 0);
        let gap = if left { x0 + WALL + LEDGE } else { x1 - WALL - LEDGE - 90.0 };
        // From the wall beside the hole up to its far edge, where the floor is wide.
        let (foot, top) = if left { (x0 + WALL + 6.0, gap + 90.0) } else { (x1 - WALL - 6.0, gap) };
        half.stair(Vec2::new(foot, below), Vec2::new(top, upper));
        below = upper;
        if k < floors.len() {
            half.blocks(Material::Metal, x0 + WALL, upper - SLAB, gap, upper);
            half.blocks(Material::Metal, gap + 90.0, upper - SLAB, x1 - WALL, upper);
            continue;
        }
        // Now and then the roof is broken off, but never where the stairs come out.
        let (mut from, mut to) = (x0 - 10.0, x1 + 10.0);
        if rng.f32() < 0.35 {
            let cut = x0 + w * range(rng, 0.35, 0.6);
            if left && cut.max(top + 60.0) < x1 - 40.0 {
                to = cut.max(top + 60.0);
            } else if !left && cut.min(top - 60.0) > x0 + 40.0 {
                from = cut.min(top - 60.0);
            }
        }
        half.bricks(from, roof, gap, roof + SLAB);
        half.bricks(gap + 90.0, roof, to, roof + SLAB);
        // One storey: a ladder up to the eave where the roof still stands.
        if storeys == 1 {
            let whole = if to > x1 { Ladder { foot: Vec2::new(x1 + 18.0, at(x1 + 18.0)), top: roof + SLAB, wall: -1.0 } } else { Ladder { foot: Vec2::new(x0 - 18.0, at(x0 - 18.0)), top: roof + SLAB, wall: 1.0 } };
            half.ladders.push(whole);
        }
    }
    // Higher houses have one on both sides, up to the first window.
    if let Some(&f) = floors.first() {
        let top = f + crate::CROUCH_HEIGHT;
        half.ladders.push(Ladder { foot: Vec2::new(x0 - 9.0, y), top, wall: 1.0 });
        half.ladders.push(Ladder { foot: Vec2::new(x1 + 9.0, y), top, wall: -1.0 });
    }
    let tops: Vec<f32> = floors.iter().copied().chain([roof + SLAB]).collect();
    half.finish_building((Vec2::new(x0 + WALL, y), Vec2::new(x1 - WALL, roof)), &tops);
    (x1 + 10.0, roof + SLAB)
}

/// A concrete shelter under a thick roof, open on both sides like the houses, with sandbags on top.
fn bunker(half: &mut Half, x0: f32, y: f32) {
    let (x1, roof) = (x0 + BUNKER_W, y + 104.0);
    half.solid(Material::Concrete, x0 - 10.0, y - 40.0, x1 + 10.0, y);
    let slab = vec![Vec2::new(x0 - 14.0, roof), Vec2::new(x1 + 14.0, roof), Vec2::new(x1, roof + 34.0), Vec2::new(x0, roof + 34.0)];
    half.platforms.push(Platform::new(slab, Material::Concrete));
    half.ladders.push(Ladder { foot: Vec2::new(x0 - 22.0, y), top: roof + 34.0, wall: 1.0 });
    half.covers.push((Vec2::new(x1 - 74.0, roof + 32.0), Vec2::new(x1 - 14.0, roof + 62.0)));
    half.backdrops.push((Vec2::new(x0, y), Vec2::new(x1, roof)));
}

/// A river from x0 to x1 under a bridge that broke in the middle. The two fallen slabs lead down to the water.
/// Returns the box of the deck.
fn river(half: &mut Half, surface: &mut [f32], x0: f32, x1: f32) -> (Vec2, Vec2) {
    const DECK: f32 = 24.0;
    level(surface, x0 - 100.0, x1 + 100.0);
    let top = surface[(x0 / GROUND_STEP) as usize];
    for (i, h) in surface.iter_mut().enumerate() {
        let x = i as f32 * GROUND_STEP;
        let inside = (x - x0).min(x1 - x);
        if inside > 0.0 {
            *h = (SURFACE - RIVER_DEPTH + (top - SURFACE + RIVER_DEPTH) * (1.0 - inside / 170.0).max(0.0)).round();
        }
    }
    let mid = (x0 + x1) * 0.5;
    let bed = SURFACE - RIVER_DEPTH;
    for (end, side) in [(x0, -1.0), (x1, 1.0)] {
        let edge = mid + side * 190.0;
        half.solid(Material::Concrete, end.min(edge), top - DECK, end.max(edge), top + 1.0);
        let mut slab = vec![Vec2::new(edge, top - DECK), Vec2::new(edge, top + 1.0), Vec2::new(edge - side * 150.0, bed + 4.0), Vec2::new(edge - side * 165.0, bed - 18.0)];
        if side < 0.0 {
            slab.reverse();
        }
        half.platforms.push(Platform::new(slab, Material::Concrete));
        let bags = edge + side * 80.0;
        half.covers.push((Vec2::new(bags - 30.0, top - 3.0), Vec2::new(bags + 30.0, top + 31.0)));
    }
    (Vec2::new(x0, top - DECK), Vec2::new(x1, top))
}

/// Half of a one-storey ruin on the centre seam. The mirror adds the other half.
fn centre_ruin(half: &mut Half, rng: &mut fastrand::Rng, x0: f32, at: &impl Fn(f32) -> f32) {
    let y = at(x0).max(at(MID));
    half.solid(Material::Concrete, x0 - 10.0, y - 40.0, MID, y);
    half.start_building();
    let roof = y + 220.0;
    half.bricks(x0, y + DOOR, x0 + WALL, roof);
    let broken = range(rng, 40.0, 110.0);
    half.bricks(x0 - 10.0, roof, MID - broken, roof + SLAB);
    half.finish_building((Vec2::new(x0 + WALL, y), Vec2::new(MID, roof)), &[roof + SLAB]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BODY_RADIUS;
    use std::f32::consts::TAU;

    /// Even-odd test, so concave earth polygons work too.
    fn inside(p: &Platform, q: Vec2) -> bool {
        let n = p.points.len();
        (0..n)
            .filter(|&i| {
                let (a, b) = (p.points[i], p.points[(i + 1) % n]);
                (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x)
            })
            .count()
            % 2
            == 1
    }

    fn brute_raycast(map: &Map, from: Vec2, to: Vec2) -> Option<f32> {
        let d = to - from;
        map.segments
            .iter()
            .filter(|s| d.dot(s.normal) < 0.0)
            .filter_map(|s| {
                let e = s.b - s.a;
                let denom = d.perp_dot(e);
                let w = s.a - from;
                let (t, u) = (w.perp_dot(e) / denom, w.perp_dot(d) / denom);
                (denom.abs() >= 1e-6 && (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some(t)
            })
            .min_by(f32::total_cmp)
    }

    #[test]
    fn a_barrage_on_one_spot_scars_the_ground_but_digs_no_pit() {
        let mut map = Map::generate(3);
        let before = map.ground.clone();
        let x = map.fobs[1].x;
        for dx in (0..40).map(|n| (n % 8) as f32 * 40.0 - 160.0) {
            map.hit(&[TerrainHit { pos: Vec2::new(x + dx, map.ground_height(x + dx)), radius: 150.0, power: 3000.0 }]);
        }
        let deepest = map.ground.iter().zip(&before).map(|(now, was)| was - now).fold(0.0, f32::max);
        assert!((15.0..40.0).contains(&deepest), "{deepest}");
    }

    #[test]
    fn a_broken_block_leaves_a_stub_then_rubble() {
        let mut map = Map::flat(2000.0, 0.0);
        map.platforms.push(Platform::new(rect(1000.0, 0.0, 1040.0, 40.0), Material::Brick));
        map.build_segments();
        let shot = TerrainHit { pos: Vec2::new(1020.0, 20.0), radius: 4.0, power: 120.0 };
        map.hit(&[shot]);
        assert!(map.platforms[0].broken && map.platforms[0].bounds().1.y < 36.0);
        assert!(map.rubble.is_empty());
        map.hit(&[TerrainHit { pos: Vec2::new(1020.0, 10.0), ..shot }]);
        assert!(map.platforms[0].broken, "bullets never take the last of a block");
        map.hit(&[TerrainHit { pos: Vec2::new(1020.0, 10.0), radius: 20.0, ..shot }]);
        assert!(map.platforms.is_empty());
        assert_eq!(map.rubble.len(), 1);
    }

    #[test]
    fn material_at_finds_the_block_under_a_point() {
        let mut map = Map::flat(2000.0, 0.0);
        map.platforms.push(Platform::new(rect(1000.0, 0.0, 1040.0, 40.0), Material::Metal));
        assert_eq!(map.material_at(Vec2::new(1020.0, 38.0)), Material::Metal);
        assert_eq!(map.material_at(Vec2::new(900.0, -2.0)), Material::Earth);
    }

    #[test]
    fn same_seed_gives_same_map() {
        let (a, b, c) = (Map::generate(7), Map::generate(7), Map::generate(8));
        assert_eq!(a.ground, b.ground);
        let points = |m: &Map| m.platforms.iter().flat_map(|p| p.points.clone()).collect::<Vec<_>>();
        assert_eq!(points(&a), points(&b));
        assert_ne!(points(&a), points(&c));
    }

    #[test]
    fn every_map_has_its_dugouts_and_no_two_places_look_the_same() {
        let mut seen = Vec::new();
        for seed in 0..40 {
            let map = Map::generate(seed);
            let plan = Place::of(seed).plan();
            assert_eq!(map.tunnels.len(), plan.dugouts.len() * 2, "seed {seed}");
            if seed < 6 {
                assert!(!seen.contains(&map.ground), "{}", plan.name);
                seen.push(map.ground);
            }
        }
    }

    #[test]
    fn ray_from_above_stops_at_or_above_ground() {
        let map = Map::generate(3);
        for i in 0..64 {
            let x = 50.0 + i as f32 * 85.0;
            let hit = map.raycast(Vec2::new(x, 1500.0), Vec2::new(x, -100.0)).expect("ray must hit");
            assert!(hit.point.y >= map.ground_height(x) - 0.01 && hit.normal.y > 0.0);
        }
        let g = map.ground_height(40.0);
        let hit = map.raycast(Vec2::new(40.0, g + 30.0), Vec2::new(40.0, g - 30.0)).unwrap();
        assert!((hit.point.y - g).abs() < 0.1);
    }

    #[test]
    fn grid_raycast_matches_testing_every_segment() {
        let mut rng = fastrand::Rng::with_seed(1);
        for seed in 0..5 {
            let map = Map::generate(seed);
            for _ in 0..400 {
                let from = Vec2::new(rng.f32() * 6400.0, rng.f32() * 1400.0);
                let to = from + Vec2::from_angle(rng.f32() * TAU) * rng.f32() * 2000.0;
                let grid = map.raycast(from, to).map(|h| h.t);
                let brute = brute_raycast(&map, from, to);
                assert_eq!(grid.is_some(), brute.is_some(), "{from} -> {to}");
                if let (Some(g), Some(b)) = (grid, brute) {
                    assert!((g - b).abs() < 1e-4, "{from} -> {to}: {g} vs {b}");
                }
            }
        }
    }

    #[test]
    fn circle_in_ground_is_pushed_up_out() {
        let map = Map::generate(5);
        let g = map.ground_height(60.0);
        let (push, normal) = map.push_out_circle(Vec2::new(60.0, g + 4.0), BODY_RADIUS).expect("overlaps ground");
        assert!(push.y > 0.0 && normal.y > 0.5);
        assert!(map.push_out_circle(Vec2::new(60.0, g + 4.0) + push, BODY_RADIUS - 0.5).is_none());
    }

    #[test]
    fn upper_windows_have_floor_and_a_sill_that_hides_a_crouched_soldier() {
        for seed in 0..10 {
            let map = Map::generate(seed);
            for &(lo, hi) in map.backdrops.iter().filter(|(lo, hi)| hi.y - lo.y > 600.0) {
                let floor = lo.y + 210.0;
                for (inner, out) in [(lo.x, -1.0), (hi.x, 1.0)] {
                    let stand = Vec2::new(inner - out * 12.0, floor);
                    assert!(map.raycast(stand + Vec2::Y * 5.0, stand - Vec2::Y * 5.0).is_some(), "seed {seed}: no floor at {stand}");
                    let far = Vec2::X * out * 300.0;
                    let crouched = stand + Vec2::Y * (crate::CROUCH_HEIGHT - 1.0);
                    assert!(map.raycast(crouched, crouched + far).is_some(), "seed {seed}: crouched head shows at {stand}");
                    let shoulder = stand + Vec2::Y * (crate::STAND_HEIGHT - 14.0);
                    assert!(map.raycast(shoulder, shoulder + far).is_none(), "seed {seed}: cannot shoot out at {stand}");
                }
            }
        }
    }

    #[test]
    fn a_crate_falls_when_a_bullet_breaks_the_crate_under_it() {
        // Crates only: a dugout roof is wood above the ground too.
        let crates = |m: &Map| m.platforms.iter().filter(|p| p.material == Material::Wood).map(Platform::bounds).filter(|(lo, hi)| hi.x - lo.x < 100.0).collect::<Vec<_>>();
        let mut map = (0..20).map(Map::generate).find(|m| crates(m).iter().any(|(lo, _)| lo.y > m.ground_height(lo.x) + 20.0)).unwrap();
        let wood = crates;
        let (top_lo, _) = *wood(&map).iter().find(|(lo, _)| lo.y > map.ground_height(lo.x) + 20.0).unwrap();
        let (lo, hi) = *wood(&map).iter().find(|(lo, hi)| (hi.y - top_lo.y).abs() < 0.5 && lo.x <= top_lo.x && hi.x >= top_lo.x).unwrap();
        map.hit(&[TerrainHit { pos: (lo + hi) * 0.5, radius: 4.0, power: 70.0 }]);
        assert!(!wood(&map).iter().any(|&(l, _)| l == top_lo), "the top crate floats");
        assert!(wood(&map).iter().any(|&(l, _)| l == lo), "the stub of the lower crate stays");
    }

    #[test]
    fn spawn_points_are_never_inside_solids() {
        let mut rng = fastrand::Rng::with_seed(9);
        for seed in 0..20 {
            let map = Map::generate(seed);
            for team in [Team::Red, Team::Blue] {
                for _ in 0..20 {
                    let pos = map.spawn_point(team, &mut rng);
                    assert!(pos.y >= map.ground_height(pos.x) - 0.01, "seed {seed}: {pos} under ground");
                    for p in &map.platforms {
                        for q in [pos, pos + Vec2::new(0.0, 23.0), pos + Vec2::new(0.0, 46.0)] {
                            assert!(!inside(p, q), "seed {seed}: {q} inside a solid");
                        }
                    }
                    let below = map.raycast(pos + Vec2::Y * 2.0, pos - Vec2::Y * 10.0);
                    assert!(below.is_some(), "seed {seed}: {pos} spawns in the air");
                }
            }
        }
    }
}

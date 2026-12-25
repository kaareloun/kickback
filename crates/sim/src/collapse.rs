//! How things come down: houses room by room, chimneys, and trees.
//!
//! A house is divided into rooms, some side by side on each storey. A room carries its own ceiling, the outer wall
//! next to it and all rooms over it. Blasts wear down its back wall and its outer wall. When too little is left the
//! room sags for a moment, then it falls with everything above it, and what fell lies there as a heap to climb on.
//!
//! `Map::hit` changes the map and says what must follow and when. Only `step` keeps the time: it sends each `Order`
//! through `Map::hits`, so every client brings down the same rooms in the same order.

use glam::Vec2;

use crate::biome::{self, Biome};
use crate::map::{Map, Material, Part, Platform, TerrainHit, Wreck, WreckKind};
use crate::{Cause, DT, Event, PlayerId, World};

/// A room gives way when less than this of what holds it up is left.
const LIMIT: f32 = 0.42;
/// Share of an edge room that rests on its outer wall. The back wall holds the rest.
const WALL_SHARE: f32 = 0.55;
/// A cracked block still carries this much.
const STUB: f32 = 0.3;
/// Seconds of creaking before a room falls, and before a tower of rooms with nothing beside it does.
pub const SAG_SECONDS: f32 = 2.2;
const LONE_SECONDS: f32 = 4.0;
/// Seconds from the fall of a room until its pieces lie below.
const DROP_SECONDS: f32 = 0.62;
/// Seconds a free-standing chimney leans before it goes over.
const LEAN_SECONDS: f32 = 1.6;
/// Rubble slides until neighbour columns differ by at most this.
const REPOSE: f32 = 13.0;
/// Angle a falling tree or chimney starts from.
const FIRST_TILT: f32 = 0.06;
const FALL_GRAVITY: f32 = 900.0;
/// The crater of a hand grenade. Other blasts count by their size against it.
const FRAG: f32 = 54.0;
const SHELL_POWER: f32 = 1000.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Standing,
    /// It creaks and comes down in a moment.
    Sagging,
    Falling,
    Gone,
}

#[derive(Clone, Debug)]
pub struct Room {
    pub building: u16,
    /// From the ground up.
    pub storey: u8,
    /// From the left.
    pub bay: u8,
    /// From the floor to the underside of the ceiling. The outer walls are not in it.
    pub min: Vec2,
    pub max: Vec2,
    /// What is left of the back wall, 1 whole.
    pub back: f32,
    pub stage: Stage,
    /// Blocks in the outer wall when it was built. 0 for a room in the middle.
    wall: u16,
    /// Rubble on the floor: heights from the left end to the right.
    pub pile: Vec<f32>,
    /// What falls right now, as an area.
    load: f32,
}

/// A brick chimney, on a roof or free-standing.
#[derive(Clone, Debug)]
pub struct Stack {
    pub foot: Vec2,
    pub size: Vec2,
    /// The room whose ceiling it stands on.
    pub room: Option<u16>,
    hp: f32,
    /// The way it falls, 1 right.
    pub dir: f32,
    /// How far it tips over before something stops it, in radians.
    pub rest: f32,
    pub stage: Stage,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TreeKind {
    Broadleaf,
    Autumn,
    Pine,
    Bare,
}

#[derive(Clone, Debug)]
pub struct Tree {
    pub foot: Vec2,
    pub height: f32,
    pub kind: TreeKind,
    pub biome: Biome,
    hp: f32,
    pub dir: f32,
    pub rest: f32,
    pub stage: Stage,
}

/// Something that came loose, for the clients to draw.
#[derive(Clone, Debug)]
pub struct Fall {
    pub pieces: Vec<Platform>,
    pub what: Fallen,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fallen {
    /// This room and all over it.
    Rooms(u16),
    Stack(u16),
}

/// All that can come down.
#[derive(Clone, Debug, Default)]
pub struct Structure {
    pub rooms: Vec<Room>,
    pub stacks: Vec<Stack>,
    pub trees: Vec<Tree>,
    /// Height of the rubble on each ground column.
    pub heap: Vec<f32>,
    /// Everything that fell so far, in order.
    pub falls: Vec<Fall>,
    /// What must follow the last hits, and after how many seconds.
    pub(crate) queue: Vec<(Order, f32)>,
}

/// A step of something coming down. It travels as a `TerrainHit` with no radius.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Order {
    /// The room and all over it fall.
    Drop(u16),
    /// They lie below.
    Land(u16),
    /// The chimney goes over.
    Topple(u16),
    Crash(u16),
    /// The tree lies on the ground.
    Lie(u16),
    /// A bay of the trestle comes down.
    Bay(u16),
}

impl Order {
    pub(crate) fn hit(self) -> TerrainHit {
        let (kind, i) = match self {
            Order::Drop(i) => (0, i),
            Order::Land(i) => (1, i),
            Order::Topple(i) => (2, i),
            Order::Crash(i) => (3, i),
            Order::Lie(i) => (4, i),
            Order::Bay(i) => (5, i),
        };
        TerrainHit { pos: Vec2::ZERO, radius: 0.0, power: (kind * 4096 + i as u32) as f32 }
    }

    /// The order in a hit from the net. None for a number no map has.
    fn read(power: f32, map: &Map) -> Option<Order> {
        let s = &map.structure;
        let code = power as u32;
        let i = (code % 4096) as u16;
        let (order, len) = match code / 4096 {
            0 => (Order::Drop(i), s.rooms.len()),
            1 => (Order::Land(i), s.rooms.len()),
            2 => (Order::Topple(i), s.stacks.len()),
            3 => (Order::Crash(i), s.stacks.len()),
            4 => (Order::Lie(i), s.trees.len()),
            5 => (Order::Bay(i), map.decks.len()),
            _ => return None,
        };
        ((i as usize) < len).then_some(order)
    }
}

/// How far a falling tree or chimney of height `h` has tipped `t` seconds after it let go.
pub fn tilt(h: f32, t: f32) -> f32 {
    FIRST_TILT * ((1.5 * FALL_GRAVITY / h).sqrt() * t).cosh()
}

/// Seconds until it has tipped to `rest`.
pub fn tilt_seconds(h: f32, rest: f32) -> f32 {
    (rest / FIRST_TILT).max(1.0).acosh() / (1.5 * FALL_GRAVITY / h).sqrt()
}

fn overlaps(a: (f32, f32), b: (f32, f32)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

impl Room {
    pub fn stands(&self) -> bool {
        matches!(self.stage, Stage::Standing | Stage::Sagging)
    }
}

/// Divides the houses of a new map into rooms, and sets up its chimneys and trees.
pub(crate) fn build(map: &mut Map, stacks: &[(f32, f32)]) {
    let mut rooms = Vec::new();
    for (b, building) in map.buildings.iter_mut().enumerate() {
        building.rooms = (rooms.len() as u16, 0);
        let (lo, hi) = building.backdrop;
        let bays = if hi.x - lo.x > 285.0 { 3 } else { 2 };
        for storey in 0..building.storeys {
            for bay in 0..bays {
                let x = |k: u8| lo.x + (hi.x - lo.x) * k as f32 / bays as f32;
                let (floor, ceiling) = (building.levels[storey as usize], building.levels[storey as usize + 1] - crate::map::SLAB);
                let min = Vec2::new(x(bay), floor);
                rooms.push(Room { building: b as u16, storey, bay, min, max: Vec2::new(x(bay + 1), ceiling), back: 1.0, stage: Stage::Standing, wall: 0, pile: Vec::new(), load: 0.0 });
            }
        }
        building.bays = bays;
        building.rooms.1 = rooms.len() as u16;
    }
    for p in map.platforms.iter_mut() {
        let Some(b) = p.building else { continue };
        let (lo, hi) = p.bounds();
        let mid = (lo + hi) * 0.5;
        let building = &map.buildings[b as usize];
        let (from, to) = building.rooms;
        let bay = (from..to).min_by(|&i, &j| {
            let off = |i: u16| {
                let r = &rooms[i as usize];
                // A slab belongs to the room under it.
                let y = (r.min.y - mid.y).max(mid.y - r.max.y - crate::map::SLAB).max(0.0);
                let x = (r.min.x - mid.x).max(mid.x - r.max.x).max(0.0);
                y * 10.0 + x
            };
            off(i).total_cmp(&off(j))
        });
        let Some(i) = bay else { continue };
        p.part = Part::Room(i);
        rooms[i as usize].wall += in_wall(&rooms[i as usize], (lo, hi)) as u16;
    }
    map.structure = Structure { rooms, heap: vec![0.0; map.ground.len()], ..Default::default() };
    chimneys(map);
    for &(x, h) in stacks {
        for x in [x, map.width - x] {
            let foot = Vec2::new(x, map.ground_height(x) - 6.0);
            put_stack(map, Stack { foot, size: Vec2::new(46.0, h), room: None, hp: 2.6, dir: 1.0, rest: 0.0, stage: Stage::Standing });
        }
    }
    map.structure.trees = plant(map);
}

/// Outer wall blocks stand beside the room, ceiling blocks lie over it.
fn in_wall(r: &Room, (lo, _): (Vec2, Vec2)) -> bool {
    lo.y < r.max.y - 1.0
}

/// One on a roof is solid. A tall one stands behind the street, so soldiers walk past it until it falls.
fn put_stack(map: &mut Map, s: Stack) {
    if s.room.is_some() {
        let half = Vec2::new(s.size.x * 0.5, 0.0);
        let up = Vec2::Y * s.size.y;
        let points = vec![s.foot - half, s.foot + half, s.foot + up + half, s.foot + up - half];
        map.platforms.push(Platform { points, material: Material::Brick, hp: f32::INFINITY, broken: false, building: None, part: Part::Stack(map.structure.stacks.len() as u16) });
    }
    map.structure.stacks.push(s);
}

/// Most lower houses have a chimney on the end of the roof away from the hatch. Both halves of the map get the same.
fn chimneys(map: &mut Map) {
    let half = map.buildings.len() / 2;
    let mut rng = fastrand::Rng::with_seed(map.seed ^ 0xC41A);
    for b in 0..half {
        let (storeys, (lo, hi)) = (map.buildings[b].storeys, map.buildings[b].backdrop);
        let size = Vec2::new(24.0 + rng.f32() * 8.0, 46.0 + rng.f32() * 22.0);
        let wanted = rng.f32() < if storeys <= 3 { 0.95 } else { 0.6 };
        // A ruin with one storey and an open side has no hatch, and no chimney either.
        let hatch = map.stairs.iter().filter(|s| s.building == Some(b as u16)).max_by(|p, q| p.top.y.total_cmp(&q.top.y)).map(|s| (s.foot.x + s.top.x) * 0.5);
        let Some(hatch) = hatch.filter(|_| wanted) else { continue };
        let x = if hatch < (lo.x + hi.x) * 0.5 { hi.x - 34.0 } else { lo.x + 34.0 };
        let top = map.buildings[b].levels[storeys as usize];
        let Some(room) = map.platforms.iter().find_map(|p| {
            let (a, c) = p.bounds();
            (p.building == Some(b as u16) && (c.y - top).abs() < 1.0 && a.x <= x && c.x >= x).then_some(p.part)
        }) else { continue };
        let Part::Room(room) = room else { continue };
        for (x, shift) in [(x, 0), (map.width - x, half)] {
            // The mirror also turns the bays round.
            let r = &map.structure.rooms[room as usize];
            let to = &map.buildings[b + shift];
            let bay = if shift == 0 { r.bay } else { to.bays - 1 - r.bay };
            let room = to.rooms.0 + r.storey as u16 * to.bays as u16 + bay as u16;
            put_stack(map, Stack { foot: Vec2::new(x, top), size, room: Some(room), hp: 1.0, dir: 1.0, rest: 0.0, stage: Stage::Standing });
        }
    }
}

/// Open, flat-ish ground away from all that is built, one spot every `every` units or so.
pub fn spots(map: &Map, rng: &mut fastrand::Rng, every: (f32, f32), clear: f32) -> Vec<f32> {
    let open = |x: f32| {
        let flat = (map.ground_height(x - 15.0) - map.ground_height(x + 15.0)).abs() < 16.0;
        let far = |list: &[(Vec2, Vec2)], clear: f32| list.iter().all(|(lo, hi)| x < lo.x - clear || x > hi.x + clear);
        let wrecks = map.wrecks.iter().all(|w| x < w.foot.x - 40.0 || x > w.foot.x + w.kind.size().x + 40.0);
        let stacks = map.structure.stacks.iter().all(|s| (x - s.foot.x).abs() > 70.0);
        flat && far(&map.backdrops, clear) && far(&map.bases, clear) && far(&map.covers, 30.0) && far(&map.wires, 30.0) && wrecks && stacks
    };
    let mut out = Vec::new();
    let mut x = 120.0 + rng.f32() * every.1;
    while x < map.width - 120.0 {
        if open(x) {
            out.push(x);
        }
        x += every.0 + rng.f32() * (every.1 - every.0);
    }
    out
}

/// One of the biomes at `x`, picked by their shares, so plants of both mix where two biomes blend.
pub fn pick(map: &Map, rng: &mut fastrand::Rng, x: f32) -> Biome {
    let mut r = rng.f32();
    let mut picked = Biome::Autumn;
    for (b, share) in biome::ALL.into_iter().zip(biome::weights(map, x)).filter(|&(_, share)| share > 0.0) {
        picked = b;
        r -= share;
        if r < 0.0 {
            break;
        }
    }
    picked
}

fn plant(map: &Map) -> Vec<Tree> {
    let mut rng = fastrand::Rng::with_seed(map.seed ^ 0x7AEE);
    let mut trees = Vec::new();
    let valley = crate::place::Place::of(map.seed).valley().map_or(0.0..0.0, |x| x..map.width - x);
    for x in spots(map, &mut rng, (200.0, 470.0), 60.0) {
        // Steel and concrete all the way in these valleys.
        if valley.contains(&x) {
            continue;
        }
        let biome = pick(map, &mut rng, x);
        let kind = match (biome, rng.f32()) {
            (Biome::Autumn, r) if r < 0.55 => TreeKind::Broadleaf,
            (Biome::Autumn, r) if r < 0.8 => TreeKind::Autumn,
            (Biome::Winter, r) if r < 0.2 => TreeKind::Bare,
            (Biome::Autumn | Biome::Winter, _) => TreeKind::Pine,
            // The steppe is bare but for a dead tree now and then.
            (Biome::Steppe, r) if r < 0.65 => continue,
            (Biome::Steppe, _) => TreeKind::Bare,
            (Biome::Marsh, r) if r < 0.25 => continue,
            (Biome::Marsh, r) if r < 0.7 => TreeKind::Broadleaf,
            (Biome::Marsh, _) => TreeKind::Bare,
        };
        let foot = Vec2::new(x, map.ground_height(x) - 2.0);
        trees.push(Tree { foot, height: 130.0 + rng.f32() * 90.0, kind, biome, hp: 0.5 + rng.f32() * 0.5, dir: 1.0, rest: 0.0, stage: Stage::Standing });
    }
    trees
}

impl Map {
    /// The room round a point, while it stands.
    pub fn room_at(&self, p: Vec2) -> Option<&Room> {
        self.structure.rooms.iter().find(|r| r.stands() && p.cmpge(r.min - Vec2::new(1.0, 1.0)).all() && p.cmple(r.max + Vec2::ONE).all())
    }

    /// False only where a room used to be.
    pub fn roofed(&self, p: Vec2) -> bool {
        let fallen = |r: &Room| !r.stands() && p.cmpge(r.min - Vec2::new(1.0, 1.0)).all() && p.cmple(r.max + Vec2::new(1.0, crate::map::SLAB)).all();
        !self.structure.rooms.iter().any(fallen)
    }

    /// The rooms over this one and itself, bottom up.
    pub fn column(&self, i: u16) -> impl Iterator<Item = u16> + '_ {
        let root = &self.structure.rooms[i as usize];
        let b = &self.buildings[root.building as usize];
        (root.storey..b.storeys).map(move |k| b.rooms.0 + k as u16 * b.bays as u16 + root.bay as u16)
    }

    /// Where to run from `pos` when something is about to come down on it: 1 right, -1 left.
    pub fn flee(&self, pos: Vec2) -> Option<f32> {
        let sagging = self.structure.rooms.iter().find(|r| r.stage == Stage::Sagging && pos.y < r.max.y + 60.0 && overlaps((pos.x, pos.x), (r.min.x - 70.0, r.max.x + 70.0)));
        if let Some(r) = sagging {
            let (lo, hi) = self.buildings[r.building as usize].backdrop;
            return Some(if pos.x - lo.x < hi.x - pos.x { -1.0 } else { 1.0 });
        }
        let leaning = self.structure.stacks.iter().find(|s| {
            let along = (pos.x - s.foot.x) * s.dir;
            s.room.is_none() && matches!(s.stage, Stage::Sagging | Stage::Falling) && (-40.0..s.size.y + 60.0).contains(&along) && pos.y < s.foot.y + 80.0
        })?;
        let along = (pos.x - leaning.foot.x) * leaning.dir;
        Some(if along > leaning.size.y * 0.6 { leaning.dir } else { -leaning.dir })
    }

    /// Ground, or the concrete a house stands on.
    fn bed(&self, x: f32) -> f32 {
        let house = self.buildings.iter().find(|b| x > b.backdrop.0.x - 32.0 && x < b.backdrop.1.x + 32.0);
        house.map_or(self.ground_height(x), |b| b.levels[0].max(self.ground_height(x)))
    }

    /// The way a tree or a chimney falls until it meets a house, and the house it meets.
    fn fall_line(&self, foot: Vec2, h: f32, dir: f32) -> (f32, Option<(Vec2, f32)>) {
        let mut best: Option<(f32, f32)> = None;
        for b in &self.buildings {
            let edge = if dir > 0.0 { b.backdrop.0.x - 20.0 } else { b.backdrop.1.x + 20.0 };
            let away = (edge - foot.x) * dir;
            let top = self.structure.rooms[b.rooms.0 as usize..b.rooms.1 as usize].iter().filter(|r| r.stands()).map(|r| r.max.y).fold(f32::MIN, f32::max);
            if away > 0.0 && away < h * 0.95 && top > foot.y && best.is_none_or(|(d, _)| away < d) {
                best = Some((away, top - foot.y));
            }
        }
        let Some((away, tall)) = best else { return (1.5, None) };
        // Over the corner of the roof, or with its tip against the wall.
        let over = away.hypot(tall) < h;
        let rest = if over { away.atan2(tall) } else { (away / h).asin() };
        let y = if over { tall } else { h * rest.cos() };
        (rest, Some((foot + Vec2::new(away * dir, y), (h - away.hypot(y)).max(0.0))))
    }

    /// Wears down the rooms, chimneys and trees round a blast. True when one of them starts to come down.
    pub(crate) fn shock(&mut self, center: Vec2, radius: f32, power: f32) -> bool {
        let force = radius / FRAG * if power >= SHELL_POWER { 2.2 } else { 1.0 };
        for i in 0..self.structure.rooms.len() {
            let r = &self.structure.rooms[i];
            let near = 1.0 - center.clamp(r.min, r.max).distance(center) / (radius * 1.3);
            if !r.stands() || near <= 0.0 {
                continue;
            }
            let over = (self.buildings[r.building as usize].storeys - r.storey - 1) as f32;
            self.structure.rooms[i].back -= 0.17 * force * near / (1.0 + 0.2 * over);
        }
        let mut changed = self.settle();
        for i in 0..self.structure.stacks.len() {
            let s = &mut self.structure.stacks[i];
            let up = (center.y - s.foot.y).clamp(0.0, s.size.y);
            let near = 1.0 - center.distance(s.foot + Vec2::Y * up) / (radius * 1.2 + s.size.x * 0.5);
            if s.stage != Stage::Standing || near <= 0.0 {
                continue;
            }
            // Low hits cut a tall one down, high ones only chip it.
            s.hp -= force * (0.4 + near) * if s.room.is_none() { 1.1 - up / s.size.y } else { 1.0 };
            if s.hp <= 0.0 {
                s.dir = if center.x < s.foot.x { 1.0 } else { -1.0 };
                s.stage = Stage::Sagging;
                let wait = if s.room.is_some() { 0.3 } else { LEAN_SECONDS };
                let (foot, h, dir) = (s.foot, s.size.y, s.dir);
                let rest = self.fall_line(foot, h, dir).0;
                self.structure.stacks[i].rest = rest;
                self.structure.queue.push((Order::Topple(i as u16), wait));
                changed = true;
            }
        }
        for i in 0..self.structure.trees.len() {
            let t = &mut self.structure.trees[i];
            let up = (center.y - t.foot.y).clamp(0.0, t.height * 0.6);
            let near = 1.0 - center.distance(t.foot + Vec2::Y * up) / (radius * 1.7);
            if t.stage != Stage::Standing || near <= 0.0 {
                continue;
            }
            t.hp -= force * near * 1.3;
            if t.hp > 0.0 {
                continue;
            }
            t.dir = if center.x < t.foot.x { 1.0 } else { -1.0 };
            t.stage = Stage::Falling;
            let (foot, h, dir) = (t.foot, t.height, t.dir);
            let (mut rest, met) = self.fall_line(foot, h, dir);
            if met.is_none() {
                // It comes to rest along the slope.
                let end = Vec2::new(foot.x + dir * h * 0.6, self.ground_height(foot.x + dir * h * 0.6));
                rest = 1.5 - ((end.y - foot.y) / (h * 0.6)).atan();
            }
            self.structure.trees[i].rest = rest;
            self.structure.queue.push((Order::Lie(i as u16), tilt_seconds(h, rest)));
            changed = true;
        }
        changed
    }

    /// Lets every room sag that has too little left to stand on.
    fn settle(&mut self) -> bool {
        let mut left = vec![0.0; self.structure.rooms.len()];
        for p in &self.platforms {
            if let Part::Room(i) = p.part
                && in_wall(&self.structure.rooms[i as usize], p.bounds())
            {
                left[i as usize] += if p.broken { STUB } else { 1.0 };
            }
        }
        let mut changed = false;
        for i in 0..left.len() {
            let r = &self.structure.rooms[i];
            let hold = if r.wall > 0 { WALL_SHARE * left[i] / r.wall as f32 + (1.0 - WALL_SHARE) * r.back } else { r.back };
            if r.stage == Stage::Standing && hold < LIMIT {
                self.sag(i as u16, SAG_SECONDS);
                changed = true;
            }
        }
        changed
    }

    fn sag(&mut self, i: u16, seconds: f32) {
        for k in self.column(i).collect::<Vec<_>>() {
            let r = &mut self.structure.rooms[k as usize];
            if r.stage == Stage::Standing {
                r.stage = Stage::Sagging;
            }
        }
        self.structure.queue.push((Order::Drop(i), seconds));
    }

    pub(crate) fn carry_out(&mut self, power: f32) -> bool {
        match Order::read(power, self) {
            Some(Order::Drop(i)) => self.drop_rooms(i),
            Some(Order::Land(i)) => self.land(i),
            Some(Order::Topple(i)) => self.topple(i),
            Some(Order::Crash(i)) => self.crash(i),
            Some(Order::Lie(i)) => self.lie(i),
            Some(Order::Bay(i)) => {
                self.decks[i as usize].down = true;
                true
            }
            None => false,
        }
    }

    fn drop_rooms(&mut self, root: u16) -> bool {
        let falling: Vec<u16> = self.column(root).filter(|&i| self.structure.rooms[i as usize].stands()).collect();
        // A room under it went first and took it along.
        if falling.first() != Some(&root) {
            return false;
        }
        let stacks: Vec<u16> = (0..self.structure.stacks.len() as u16)
            .filter(|&i| {
                let s = &self.structure.stacks[i as usize];
                s.room.is_some_and(|r| falling.contains(&r)) && matches!(s.stage, Stage::Standing | Stage::Sagging)
            })
            .collect();
        let goes = |p: &Platform| match p.part {
            Part::Room(i) => falling.contains(&i),
            Part::Stack(i) => stacks.contains(&i),
            _ => false,
        };
        let pieces: Vec<Platform> = self.platforms.iter().filter(|p| goes(p)).cloned().collect();
        self.platforms.retain(|p| !goes(p));
        for i in stacks {
            self.structure.stacks[i as usize].stage = Stage::Gone;
        }
        let mut load: f32 = pieces.iter().map(|p| { let (lo, hi) = p.bounds(); (hi.x - lo.x) * (hi.y - lo.y) }).sum();
        for &i in &falling {
            let r = &mut self.structure.rooms[i as usize];
            load += std::mem::take(&mut r.pile).iter().sum::<f32>() * 20.0;
            r.stage = Stage::Gone;
        }
        let r = &mut self.structure.rooms[root as usize];
        (r.stage, r.load) = (Stage::Falling, load);
        let (b, bay, min, max) = (r.building, r.bay, r.min, self.structure.rooms[*falling.last().unwrap() as usize].max);
        let (lo, hi) = self.buildings[b as usize].backdrop;
        self.stairs.retain(|s| {
            let mid = (s.foot.x + s.top.x) * 0.5;
            !(s.building == Some(b) && mid > min.x && mid < max.x && s.foot.y > min.y - 2.0)
        });
        self.ladders.retain(|l| {
            let beside = (l.wall > 0.0 && min.x == lo.x && (l.foot.x - lo.x).abs() < 60.0) || (l.wall < 0.0 && max.x == hi.x && (l.foot.x - hi.x).abs() < 60.0);
            !(beside && l.top > min.y + 20.0)
        });
        // The next rooms are torn open. A tower of rooms with nothing beside it does not stand for long.
        let building = &self.buildings[b as usize];
        let (first, bays) = (building.rooms.0, building.bays);
        for &i in &falling {
            for side in [bay.checked_sub(1), Some(bay + 1)].into_iter().flatten().filter(|&s| s < bays) {
                self.structure.rooms[(i + side as u16 - bay as u16) as usize].back -= 0.14;
            }
        }
        let standing = |bay: u8| (first..self.buildings[b as usize].rooms.1).filter(|&i| self.structure.rooms[i as usize].bay == bay && self.structure.rooms[i as usize].stands()).count();
        let columns: Vec<usize> = (0..bays).map(standing).collect();
        let lone: Vec<u16> = (0..bays as usize)
            .filter(|&k| columns[k] >= 3 && k.checked_sub(1).is_none_or(|l| columns[l] == 0) && columns.get(k + 1).is_none_or(|&r| r == 0))
            .map(|k| first + k as u16)
            .collect();
        for i in lone {
            if self.structure.rooms[i as usize].stage == Stage::Standing {
                self.sag(i, LONE_SECONDS);
            }
        }
        self.structure.falls.push(Fall { pieces, what: Fallen::Rooms(root) });
        self.structure.queue.push((Order::Land(root), DROP_SECONDS));
        self.settle();
        true
    }

    fn land(&mut self, i: u16) -> bool {
        let r = &mut self.structure.rooms[i as usize];
        if r.stage != Stage::Falling {
            return false;
        }
        r.stage = Stage::Gone;
        let (load, storey, min, max) = (std::mem::take(&mut r.load), r.storey, r.min, r.max);
        let bays = self.buildings[r.building as usize].bays as u16;
        if storey == 0 {
            self.pour(min.x - 12.0, max.x + 12.0, load);
        } else {
            let below = (i - bays) as usize;
            let r = &mut self.structure.rooms[below];
            let n = ((max.x - min.x) / 20.0).round() as usize;
            r.pile.resize(n + 1, 0.0);
            let share = load / (max.x - min.x) * 1.5;
            for (k, h) in r.pile.iter_mut().enumerate() {
                let u = k as f32 / n as f32 * 2.0 - 1.0;
                *h = (*h + share * (1.0 - u * u * 0.85)).min(90.0);
            }
            // The floor may not carry the weight.
            r.back -= 0.12 + load / 60000.0;
            self.settle();
        }
        self.pile_up();
        for k in 0..self.heal_spots.len() {
            let p = self.heal_spots[k];
            if p.x > min.x - 20.0 && p.x < max.x + 20.0 && p.y > min.y - 20.0 {
                self.heal_spots[k] = crate::rules::resting_point(self, p + Vec2::Y * 120.0);
            }
        }
        true
    }

    /// Heaps rubble on the ground between `x0` and `x1`. It slides out to both sides until it lies still.
    fn pour(&mut self, x0: f32, x1: f32, area: f32) {
        let step = self.ground_step;
        let last = self.ground.len() - 1;
        let (a, b) = (((x0 / step).ceil().max(1.0) as usize).min(last - 1), ((x1 / step).floor().max(1.0) as usize).min(last - 1));
        let each = area / step / (b - a + 1) as f32;
        for h in &mut self.structure.heap[a..=b] {
            *h += each;
        }
        self.slide();
    }

    fn slide(&mut self) {
        let bed: Vec<f32> = (0..self.ground.len()).map(|i| self.bed(i as f32 * self.ground_step)).collect();
        let heap = &mut self.structure.heap;
        for _ in 0..80 {
            let mut still = true;
            for i in 1..heap.len() - 2 {
                let d = bed[i] + heap[i] - bed[i + 1] - heap[i + 1];
                let (from, to) = if d > 0.0 { (i, i + 1) } else { (i + 1, i) };
                let slip = ((d.abs() - REPOSE) * 0.5).min(heap[from]);
                if slip > 0.05 {
                    heap[from] -= slip;
                    heap[to] += slip;
                    still = false;
                }
            }
            if still {
                break;
            }
        }
    }

    /// A blast scatters rubble.
    pub(crate) fn scatter_heap(&mut self, center: Vec2, radius: f32) -> bool {
        let mut hit = false;
        for i in 0..self.structure.heap.len() {
            let x = i as f32 * self.ground_step;
            let h = self.structure.heap[i];
            if h <= 1.0 || (x - center.x).abs() > radius {
                continue;
            }
            let near = 1.0 - Vec2::new(x, self.bed(x) + h).distance(center) / radius;
            if near > 0.0 {
                self.structure.heap[i] = (h - radius * 0.2 * near).max(0.0);
                hit = true;
            }
        }
        if hit {
            self.slide();
            self.pile_up();
        }
        hit
    }

    /// Makes the heaps solid.
    fn pile_up(&mut self) {
        self.platforms.retain(|p| p.part != Part::Rubble);
        let rough = |x: f32, h: f32| if h > 6.0 { h + 7.0 * (((x * 12.9898).sin() * 43758.5).fract().abs() - 0.5) } else { h };
        let mut new = Vec::new();
        let mut quad = |a: (f32, f32, f32), b: (f32, f32, f32)| {
            let points = vec![Vec2::new(a.0, a.1 - 10.0), Vec2::new(b.0, b.1 - 10.0), Vec2::new(b.0, b.1 + b.2), Vec2::new(a.0, a.1 + a.2)];
            new.push(Platform { points, material: Material::Rubble, hp: f32::INFINITY, broken: false, building: None, part: Part::Rubble });
        };
        let heap = &self.structure.heap;
        for i in 0..heap.len() - 1 {
            if heap[i] > 1.0 || heap[i + 1] > 1.0 {
                let end = |i: usize| { let x = i as f32 * self.ground_step; (x, self.bed(x), rough(x, heap[i])) };
                quad(end(i), end(i + 1));
            }
        }
        for (i, r) in self.structure.rooms.iter().enumerate().filter(|(_, r)| r.pile.len() > 1 && r.stands()) {
            let n = r.pile.len() - 1;
            let at = |k: usize| { let x = r.min.x + (r.max.x - r.min.x) * k as f32 / n as f32; (x, r.min.y, rough(x, r.pile[k])) };
            let below = r.storey.checked_sub(1).map(|_| i as u16 - self.buildings[r.building as usize].bays as u16);
            for k in 0..n {
                let mid = (at(k).0 + at(k + 1).0) * 0.5;
                // Nothing lies over a hole in the floor.
                let floor = self.platforms.iter().any(|p| {
                    let (lo, hi) = p.bounds();
                    below.is_some_and(|b| p.part == Part::Room(b)) && lo.x < mid && hi.x > mid && hi.y > r.min.y - 12.0
                });
                if floor {
                    quad(at(k), at(k + 1));
                }
            }
        }
        self.platforms.extend(new);
    }

    fn topple(&mut self, i: u16) -> bool {
        let s = &mut self.structure.stacks[i as usize];
        if s.stage != Stage::Sagging {
            return false;
        }
        s.stage = Stage::Falling;
        let part = Part::Stack(i);
        let pieces: Vec<Platform> = self.platforms.iter().filter(|p| p.part == part).cloned().collect();
        self.platforms.retain(|p| p.part != part);
        let s = &self.structure.stacks[i as usize];
        let seconds = match s.room {
            None => tilt_seconds(s.size.y, s.rest),
            // Off the edge of the roof, or flat onto it.
            Some(_) => 0.55 + if self.over_edge(s) { (2.0 * (s.foot.y - self.ground_height(s.foot.x)).max(0.0) / FALL_GRAVITY).sqrt() } else { 0.1 },
        };
        self.structure.falls.push(Fall { pieces, what: Fallen::Stack(i) });
        self.structure.queue.push((Order::Crash(i), seconds));
        true
    }

    /// True when a chimney on a roof falls past the eave.
    pub fn over_edge(&self, s: &Stack) -> bool {
        let Some(room) = s.room else { return false };
        let (lo, hi) = self.buildings[self.structure.rooms[room as usize].building as usize].backdrop;
        let x = s.foot.x + s.dir * s.size.y * 0.7;
        x < lo.x - 20.0 || x > hi.x + 20.0
    }

    fn crash(&mut self, i: u16) -> bool {
        let s = &mut self.structure.stacks[i as usize];
        if s.stage != Stage::Falling {
            return false;
        }
        s.stage = Stage::Gone;
        let s = s.clone();
        let area = s.size.x * s.size.y * 0.75;
        if s.room.is_some() {
            if self.over_edge(&s) {
                let x = s.foot.x + s.dir * (s.size.y * 0.7 + 30.0);
                self.pour(x - 26.0, x + 26.0, area);
                self.pile_up();
            } else {
                self.strike(s.foot + Vec2::X * s.dir * s.size.y * 0.5, 30.0, 200.0, true);
            }
            return true;
        }
        let (_, met) = self.fall_line(s.foot, s.size.y, s.dir);
        let Some((at, over)) = met else {
            let end = s.foot.x + s.dir * s.size.y;
            self.pour(s.foot.x.min(end), s.foot.x.max(end), area);
            self.pile_up();
            return true;
        };
        // It breaks its back on the house and smashes what is under it.
        self.pour(s.foot.x.min(at.x), s.foot.x.max(at.x), area * (1.0 - over / s.size.y));
        self.pile_up();
        for k in 0..3 {
            let pos = at + Vec2::new(s.dir * (20.0 + over * k as f32 * 0.4), -20.0);
            self.strike(pos, 70.0, 400.0, true);
            self.shock(pos, 90.0, 400.0);
        }
        true
    }

    fn lie(&mut self, i: u16) -> bool {
        let t = &mut self.structure.trees[i as usize];
        if t.stage != Stage::Falling {
            return false;
        }
        t.stage = Stage::Gone;
        let (foot, dir, h) = (t.foot, t.dir, t.height);
        if self.fall_line(foot, h, dir).1.is_some() {
            return true;
        }
        let at = |along: f32, up: f32| { let x = foot.x + dir * along; Vec2::new(x, self.ground_height(x) + up) };
        let (a, b) = (16.0, h * 0.62);
        let mut points = vec![at(a, -4.0), at(b, -4.0), at(b, 9.0), at(a, 14.0)];
        if dir < 0.0 {
            points.reverse();
        }
        self.platforms.push(Platform { points, material: Material::Wood, hp: 110.0, broken: false, building: None, part: Part::Tree(i) });
        true
    }

    /// A blast shoves a wreck away over the ground, unless something stands there.
    pub(crate) fn shove_wrecks(&mut self, center: Vec2, radius: f32) -> bool {
        let mut moved = false;
        for i in 0..self.wrecks.len() {
            let w = self.wrecks[i];
            let size = w.kind.size();
            let near = 1.0 - center.clamp(w.foot, w.foot + size).distance(center) / radius;
            if near <= 0.0 {
                continue;
            }
            let push = (w.foot.x + size.x * 0.5 - center.x).signum() * radius * near * if w.kind == WreckKind::Car { 0.4 } else { 0.08 };
            let x = (w.foot.x + push).round();
            let foot = Vec2::new(x, self.ground_height(x + 14.0).min(self.ground_height(x + size.x - 14.0)));
            let part = Part::Wreck(i as u16);
            let box_hits = |(lo, hi): (Vec2, Vec2)| overlaps((foot.x, foot.x + size.x), (lo.x, hi.x)) && overlaps((foot.y + 6.0, foot.y + size.y), (lo.y, hi.y));
            if push.abs() < 1.0 || self.platforms.iter().any(|p| p.part != part && box_hits(p.bounds())) || self.covers.iter().any(|&c| box_hits(c)) {
                continue;
            }
            let by = foot - w.foot;
            for p in self.platforms.iter_mut().filter(|p| p.part == part) {
                for q in &mut p.points {
                    *q += by;
                }
            }
            self.wrecks[i] = Wreck { foot, ..w };
            moved = true;
        }
        moved
    }
}

/// An order on its way, and who caused it.
#[derive(Clone, Debug)]
pub struct Pending {
    order: Order,
    left: f32,
    by: Option<PlayerId>,
    /// Who was on the falling floors. They ride down, the others are under it.
    riders: Vec<PlayerId>,
}

/// Takes over what must follow the hits so far, as the work of `by`.
pub(crate) fn follow(world: &mut World, by: Option<PlayerId>) {
    let queue = std::mem::take(&mut world.map.structure.queue);
    world.pending.extend(queue.into_iter().map(|(order, left)| Pending { order, left, by, riders: Vec::new() }));
}

/// Brings down what is due.
pub fn step(world: &mut World) {
    follow(world, None);
    for p in &mut world.pending {
        p.left -= DT;
    }
    let (due, wait): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut world.pending).into_iter().partition(|p| p.left <= 0.0);
    world.pending = wait;
    for p in due {
        let riders = match p.order {
            Order::Drop(i) => {
                let r = &world.map.structure.rooms[i as usize];
                let slab = r.max.y;
                world.soldiers.iter().filter(|s| s.pos.x > r.min.x - 24.0 && s.pos.x < r.max.x + 24.0 && s.pos.y >= slab).map(|s| s.id).collect()
            }
            _ => p.riders.clone(),
        };
        world.map.hit(&[p.order.hit()]);
        follow(world, p.by);
        if let Order::Drop(i) = p.order
            && let Some(land) = world.pending.iter_mut().find(|q| q.order == Order::Land(i))
        {
            land.riders = riders;
            continue;
        }
        bury(world, &p);
        lift(world);
    }
}

/// Hurts whoever is under what just came down.
fn bury(world: &mut World, p: &Pending) {
    let map = &world.map;
    let (x0, x1, low, high, damage) = match p.order {
        Order::Land(i) => {
            let r = &map.structure.rooms[i as usize];
            let floors = map.buildings[r.building as usize].storeys - r.storey;
            (r.min.x - 22.0, r.max.x + 22.0, r.min.y - 220.0 * (r.storey > 0) as u8 as f32, r.max.y, 90.0 + 35.0 * floors as f32)
        }
        Order::Crash(i) => {
            let s = &map.structure.stacks[i as usize];
            if s.room.is_some() {
                let x = s.foot.x + s.dir * (s.size.y * 0.7 + 10.0);
                (x - 34.0, x + 34.0, map.ground_height(x) - 10.0, map.ground_height(x) + 60.0, 90.0)
            } else {
                let end = s.foot.x + s.dir * s.size.y * s.rest.sin();
                (s.foot.x.min(end), s.foot.x.max(end), f32::MIN, s.foot.y + 70.0, 260.0)
            }
        }
        Order::Lie(i) => {
            let t = &map.structure.trees[i as usize];
            let end = t.foot.x + t.dir * t.height * t.rest.sin();
            (t.foot.x.min(end), t.foot.x.max(end), f32::MIN, t.foot.y + 50.0, 45.0)
        }
        Order::Drop(_) | Order::Topple(_) | Order::Bay(_) => return,
    };
    for i in 0..world.soldiers.len() {
        let s = &mut world.soldiers[i];
        if !s.alive || s.pos.x < x0 || s.pos.x > x1 || s.pos.y < low || s.pos.y > high {
            continue;
        }
        let rode = p.riders.contains(&s.id);
        let damage = if rode { 45.0 } else { damage };
        s.health -= damage;
        s.stagger = s.stagger.max(0.7);
        s.climb = None;
        let (id, pos) = (s.id, s.pos + Vec2::Y * 30.0);
        world.events.push(Event::Hit { victim: id, attacker: p.by.unwrap_or(id), pos, dir: Vec2::NEG_Y, zone: crate::HitZone::Torso, damage });
        if world.soldiers[i].health <= 0.0 {
            let team = world.soldiers[i].team;
            let killer = p.by.filter(|&by| by != id && world.soldier(by).is_none_or(|k| k.team != team));
            crate::combat::kill(world, i, killer, None, None, Some(Cause::Crushed), Vec2::NEG_Y * 60.0);
        }
    }
}

/// Rubble that came down on somebody or something lies under it, not round it.
fn lift(world: &mut World) {
    let World { map, soldiers, drops, grenades, .. } = world;
    let rubble: Vec<&Platform> = map.platforms.iter().filter(|p| p.part == Part::Rubble).collect();
    let top = |q: Vec2| {
        rubble
            .iter()
            .filter(|p| p.points[0].x <= q.x && p.points[1].x >= q.x && p.points[0].y - 12.0 <= q.y)
            .map(|p| p.points[3].y + (p.points[2].y - p.points[3].y) * (q.x - p.points[3].x) / (p.points[2].x - p.points[3].x))
            .find(|&y| y > q.y)
    };
    for s in soldiers.iter_mut() {
        if let Some(y) = top(s.pos) {
            s.pos.y = y + 0.5;
            s.vel.y = s.vel.y.max(0.0);
        }
    }
    for (pos, vel) in drops.iter_mut().map(|d| (&mut d.pos, &mut d.vel)).chain(grenades.iter_mut().map(|g| (&mut g.pos, &mut g.vel))) {
        if let Some(y) = top(*pos) {
            pos.y = y + 2.0;
            vel.y = vel.y.max(0.0);
        } else if *vel == Vec2::ZERO {
            // What lay on a floor that is gone falls on.
            vel.y = -1.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(w: &mut World, seconds: f32) {
        for _ in 0..(seconds / DT) as usize {
            follow(w, None);
            step(w);
        }
    }

    #[test]
    fn a_house_hit_at_the_foot_falls_over_who_stayed_and_every_client_gets_the_same_ruin() {
        let mut w = World::new(1);
        let id = w.add_player("slow", false);
        let tall = (0..w.map.buildings.len()).max_by_key(|&b| w.map.buildings[b].storeys).unwrap();
        let room = w.map.buildings[tall].rooms.0;
        let (min, max) = (w.map.structure.rooms[room as usize].min, w.map.structure.rooms[room as usize].max);
        let inside = Vec2::new((min.x + max.x) * 0.5, min.y + 1.0);
        let s = w.soldier_mut(id).unwrap();
        (s.alive, s.health, s.pos) = (true, crate::MAX_HEALTH, inside);
        let mut blasts = 0;
        while w.map.structure.rooms[room as usize].stage == Stage::Standing {
            w.map.hit(&[TerrainHit { pos: min + Vec2::new(-10.0, 110.0), radius: 54.0, power: 200.0 }]);
            blasts += 1;
            assert!(blasts < 9);
        }
        assert!(blasts > 2, "{blasts}");
        run(&mut w, SAG_SECONDS - 0.2);
        assert!(w.soldier(id).unwrap().alive, "it creaks first");
        run(&mut w, 12.0);
        assert!(!w.soldier(id).unwrap().alive);
        assert!(w.map.column(room).all(|i| w.map.structure.rooms[i as usize].stage == Stage::Gone));
        let top = w.map.raycast(inside + Vec2::Y * 3000.0, inside).unwrap();
        assert!(top.point.y > min.y + 30.0 && top.normal.y > crate::movement::WALKABLE, "a heap to climb on: {top:?}");
        assert!(w.soldier(id).unwrap().pos.y > min.y + 20.0, "the body lies on the heap");

        let mut client = Map::generate(1);
        for h in &w.map.hits {
            client.hit(&[*h]);
        }
        let shape = |m: &Map| m.platforms.iter().map(|p| (p.points.clone(), p.part)).collect::<Vec<_>>();
        assert_eq!(shape(&client), shape(&w.map));
    }

    #[test]
    fn a_chimney_cut_at_the_foot_falls_away_from_the_blast_and_leaves_a_wall_of_rubble() {
        let mut w = World::new(1);
        let i = w.map.structure.stacks.iter().position(|s| s.room.is_none()).unwrap();
        let s = w.map.structure.stacks[i].clone();
        for _ in 0..6 {
            w.map.hit(&[TerrainHit { pos: s.foot + Vec2::new(-30.0, 10.0), radius: 54.0, power: 200.0 }]);
        }
        run(&mut w, 8.0);
        assert_eq!((w.map.structure.stacks[i].stage, w.map.structure.stacks[i].dir), (Stage::Gone, 1.0));
        let heap = |dx: f32| w.map.structure.heap[((s.foot.x + dx) / w.map.ground_step) as usize];
        assert!(heap(s.size.y * 0.5) > 15.0 && heap(-120.0) < 1.0);
    }
}

//! What only the rail yard and the dam have: big halls, wagons on sidings, plinths and the walkways over the valley.

use glam::Vec2;

use crate::decks::{Deck, DeckKind};
use crate::map::{Half, Map, Material, Part, Platform, rect};
use crate::place::Place;
use crate::World;
use crate::train::{self, CarKind, RAIL};

/// A high steel hall with a walkway inside: the floor's left end and the eaves' right end.
#[derive(Clone, Copy, Debug)]
pub struct Hall {
    pub min: Vec2,
    pub max: Vec2,
}

/// A wagon that stands on a siding for good. `foot` is on the rail under its middle.
#[derive(Clone, Copy, Debug)]
pub struct Parked {
    pub kind: CarKind,
    pub foot: Vec2,
    pub out: f32,
}

const HALL_HEIGHT: f32 = 268.0;
const HALL_WALK: f32 = 152.0;
/// The upper walkway at the dam is this high over the main one.
const GANTRY: f32 = 150.0;
/// Concrete islands on the valley floor stay over the water.
pub const PLINTH: f32 = 84.0;

fn fixed(half: &mut Half, points: Vec<Vec2>, material: Material) {
    half.platforms.push(Platform { hp: f32::INFINITY, part: Part::Works, ..Platform::new(points, material) });
}

fn slab(half: &mut Half, x0: f32, y0: f32, x1: f32, y1: f32, material: Material) {
    fixed(half, rect(x0, y0, x1, y1), material);
}

/// Open doors at both ends, brick over them, a roof that holds, a walkway along the back and machines on the floor.
pub(crate) fn hall(half: &mut Half, x0: f32, w: f32, y: f32) {
    let (x1, eaves) = (x0 + w, y + HALL_HEIGHT);
    half.solid(Material::Concrete, x0 - 14.0, y - 50.0, x1 + 14.0, y);
    for (a, b) in [(x0, x0 + 20.0), (x1 - 20.0, x1)] {
        half.bricks(a, y + 116.0, b, eaves - 14.0);
    }
    slab(half, x0 - 16.0, eaves - 14.0, x1 + 16.0, eaves, Material::Metal);
    for k in 1..=3 {
        let x = x0 + w * k as f32 / 4.0;
        fixed(half, vec![Vec2::new(x - 42.0, y), Vec2::new(x + 42.0, y), Vec2::new(x + 36.0, y + 34.0), Vec2::new(x + 18.0, y + 46.0), Vec2::new(x - 18.0, y + 46.0), Vec2::new(x - 36.0, y + 34.0)], Material::Metal);
    }
    half.stair(Vec2::new(x0 + 60.0, y), Vec2::new(x0 + 190.0, y + HALL_WALK));
    half.ladders.push(crate::map::Ladder { foot: Vec2::new(x1 + 24.0, y), top: eaves, wall: -1.0 });
    half.backdrops.push((Vec2::new(x0 + 20.0, y), Vec2::new(x1 - 20.0, eaves - 14.0)));
    half.heal_spots.push(Vec2::new(x0 + w * 0.62, y));
    half.halls.push(Hall { min: Vec2::new(x0, y), max: Vec2::new(x1, eaves) });
}

/// Crates and steel plates on a flat floor.
fn cover(half: &mut Half, x: f32, y: f32) {
    half.covers.push((Vec2::new(x, y - 4.0), Vec2::new(x + 60.0, y + 30.0)));
}

pub(crate) fn valley(half: &mut Half, place: Place, mid: f32, at: &impl Fn(f32) -> f32) {
    match place {
        Place::Yard => {
            for (x, kind) in [(6040.0, CarKind::Troop), (6560.0, CarKind::Gun)] {
                let foot = Vec2::new(x, at(x) - 3.0);
                for points in train::shapes(kind, -1.0) {
                    fixed(half, points.into_iter().map(|p| p + foot).collect(), Material::Metal);
                }
                half.parked.push(Parked { kind, foot, out: -1.0 });
            }
            for x in [5740.0, 6170.0] {
                half.stair(Vec2::new(x, at(x)), Vec2::new(x + 150.0, RAIL));
            }
        }
        Place::Dam => {
            for x in [5960.0, 6560.0] {
                let y = at(x);
                let points = [(-150.0, -10.0), (150.0, -10.0), (150.0, 0.0), (86.0, PLINTH), (-86.0, PLINTH), (-150.0, 0.0)];
                fixed(half, points.map(|(dx, dy)| Vec2::new(x + dx, y + dy)).to_vec(), Material::Concrete);
                cover(half, x - 30.0, y + PLINTH);
            }
            for x in [5640.0, 6190.0, 6740.0] {
                half.stair(Vec2::new(x, at(x)), Vec2::new(x + 150.0, RAIL));
            }
            half.stair(Vec2::new(6370.0, RAIL), Vec2::new(6480.0, RAIL + GANTRY));
            for x in [5560.0, 6060.0, 6930.0] {
                cover(half, x, RAIL);
            }
            cover(half, mid - 330.0, RAIL + GANTRY);
        }
        _ => {}
    }
}

/// The walkways, once both halves are there.
pub(crate) fn finish(map: &mut Map, place: Place) {
    let mid = map.width * 0.5;
    match place {
        Place::Yard => train::build(map),
        Place::Dam => {
            let start = (0..).map(|i| mid - i as f32 * 10.0).find(|&x| map.ground_height(x) > RAIL - 34.0).unwrap();
            let mut walk = |from: f32, y: f32| {
                let n = ((mid - from) * 2.0 / 240.0).round();
                let bay = (mid - from) * 2.0 / n;
                map.decks.extend((0..n as usize).map(|i| Deck::new(from + i as f32 * bay, from + (i + 1) as f32 * bay, y, DeckKind::Catwalk)));
            };
            walk(start, RAIL);
            walk(6480.0, RAIL + GANTRY);
        }
        _ => {}
    }
    for h in &map.halls {
        let left = h.min.x < mid;
        let (a, b) = if left { (h.min.x + 190.0, h.max.x - 20.0) } else { (h.min.x + 20.0, h.max.x - 190.0) };
        map.decks.push(Deck::new(a, b, h.min.y + HALL_WALK, DeckKind::Catwalk));
    }
}

/// False under the coming water, and on the track when a train is near.
pub(crate) fn safe(world: &World, p: Vec2) -> bool {
    let flooded = world.dam.and_then(|d| d.ends_at()).is_some_and(|deep| p.y < crate::dam::valley_floor(&world.map) + deep);
    !flooded && !world.train.is_some_and(|t| t.warns() && (p.y - RAIL).abs() < 20.0 && world.map.on_track(p.x))
}

/// The spot, or the walkway over it once the valley fills with water.
pub(crate) fn dry(world: &World, p: Vec2) -> Vec2 {
    if world.dam.is_none() || safe(world, p) {
        return p;
    }
    world.map.deck_under(p.x, RAIL + 1.0).map_or(p, |y| Vec2::new(p.x, y))
}

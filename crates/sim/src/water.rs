//! Rain water in the ditches and craters. It runs downhill into new craters, rain adds a little, thin
//! sheets soak away and deep holes seep in ground water. A soldier whose head stays under water drowns.

use glam::Vec2;

use crate::{DT, World, map::Map};

/// How deep the ditches are filled when a map starts.
const DEPTH: f32 = 34.0;
/// How fast water runs between neighbouring columns, per unit of height difference.
const FLOW: f32 = 30.0;
/// Depth that full rain adds each second.
const RAIN_FILL: f32 = 0.12;
/// Thin water soaks into the ground fast, pools only slowly. Thin is below `THIN`.
const SOAK_THIN: f32 = 0.35;
const SOAK: f32 = 0.02;
const THIN: f32 = 4.0;
/// Ground water seeps slowly into holes dug below this height, never above it.
const WATER_TABLE: f32 = 225.0;
const SEEP: f32 = 0.2;
/// Least depth that shows as water.
pub const SHOWS: f32 = 0.8;
/// Seconds a soldier can hold its breath, and the damage per second after that.
const BREATH: f32 = 3.0;
const DROWN_DAMAGE: f32 = 25.0;

/// A pool as the map starts: the stretch between its shores and its water line.
#[derive(Clone, Copy)]
struct Pool {
    x0: f32,
    x1: f32,
    level: f32,
}


/// Water stands where the ground has higher ground on both sides, like rain caught between two walls,
/// but never deeper than `depth` over the lowest point of the pool.
fn pools(map: &Map, depth: f32) -> Vec<Pool> {
    let h = &map.ground;
    let n = h.len();
    let mut left = vec![0.0; n];
    let mut right = vec![0.0; n];
    for i in 0..n {
        left[i] = if i == 0 { h[0] } else { h[i].max(left[i - 1]) };
    }
    for i in (0..n).rev() {
        right[i] = if i == n - 1 { h[i] } else { h[i].max(right[i + 1]) };
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        if left[i].min(right[i]) <= h[i] + 1.0 {
            i += 1;
            continue;
        }
        let start = i;
        let mut floor = f32::MAX;
        while i < n && left[i].min(right[i]) > h[i] + 1.0 {
            floor = floor.min(h[i]);
            i += 1;
        }
        let level = left[start].min(right[start]).min(floor + depth);
        // The pool shrinks to where the ground is under the capped level.
        let (mut a, mut b) = (start, i - 1);
        while a < b && h[a] >= level {
            a += 1;
        }
        while b > a && h[b] >= level {
            b -= 1;
        }
        let x = |k: usize| k as f32 * map.ground_step;
        // The shores: where the ground crosses the water line between two columns.
        let cross = |k0: usize, k1: usize| {
            let (h0, h1) = (h[k0], h[k1]);
            x(k0) + (x(k1) - x(k0)) * ((level - h0) / (h1 - h0)).clamp(0.0, 1.0)
        };
        if level - floor > 3.0 {
            let x0 = if a > 0 { cross(a - 1, a) } else { x(a) };
            let x1 = if b + 1 < n { cross(b + 1, b) } else { x(b) };
            out.push(Pool { x0, x1, level });
        }
    }
    out
}


/// Depth over each ground column as a map starts: ditches and hollows filled up to `DEPTH`.
pub fn initial_depth(map: &Map) -> Vec<f32> {
    let mut depth = vec![0.0; map.ground.len()];
    // The rivers under the bridges stand at the water table.
    for (lo, hi) in &map.bridges {
        for (i, d) in depth.iter_mut().enumerate() {
            let x = i as f32 * map.ground_step;
            if x > lo.x && x < hi.x {
                *d = (WATER_TABLE - map.ground[i]).max(0.0);
            }
        }
    }
    for p in pools(map, DEPTH) {
        // Trenches start dry, with mud on the floor.
        let trench = map.mud.iter().enumerate().any(|(i, &m)| m > 0.0 && map.ground[i] < p.level && (p.x0..p.x1).contains(&(i as f32 * map.ground_step)));
        let under_roof = (0..map.ground.len()).map(|i| i as f32 * map.ground_step).any(|x| (p.x0..p.x1).contains(&x) && map.indoors(x));
        let yard = map.fobs.iter().any(|f| f.x > p.x0 - 150.0 && f.x < p.x1 + 150.0);
        if trench || under_roof || yard {
            continue;
        }
        for (i, d) in depth.iter_mut().enumerate() {
            let x = i as f32 * map.ground_step;
            if x > p.x0 && x < p.x1 {
                *d = (p.level - map.ground[i]).max(0.0);
            }
        }
    }
    depth
}

/// Moves water for `dt` seconds: downhill to the neighbours, in from the rain and the ground water, out into the soil.
/// `rain` gives the rain over each column.
pub fn step(ground: &[f32], depth: &mut [f32], rain: impl Fn(usize) -> f32, dt: f32) {
    let n = depth.len();
    let steps = (dt * FLOW / 0.3).ceil().max(1.0) as usize;
    let h = dt / steps as f32;
    let mut flow = vec![0.0; n - 1];
    for _ in 0..steps {
        for i in 0..n - 1 {
            flow[i] = FLOW * h * ((ground[i] + depth[i]) - (ground[i + 1] + depth[i + 1]));
        }
        // No column gives away more water than it holds.
        for i in 0..n {
            let out = flow.get(i).map_or(0.0, |f| f.max(0.0)) + if i > 0 { (-flow[i - 1]).max(0.0) } else { 0.0 };
            if out > depth[i] {
                let keep = depth[i] / out;
                if i < n - 1 && flow[i] > 0.0 {
                    flow[i] *= keep;
                }
                if i > 0 && flow[i - 1] < 0.0 {
                    flow[i - 1] *= keep;
                }
            }
        }
        for i in 0..n - 1 {
            depth[i] -= flow[i];
            depth[i + 1] += flow[i];
        }
    }
    for (i, (d, &g)) in depth.iter_mut().zip(ground).enumerate() {
        *d += rain(i) * RAIN_FILL * dt;
        // Below the water table the soil is full: water seeps in and nothing soaks away.
        if g + *d < WATER_TABLE {
            *d += SEEP * dt;
            continue;
        }
        let soak = if *d < THIN { SOAK_THIN } else { SOAK };
        *d = (*d - soak * dt).max(0.0);
    }
}

/// The water line at `x`, where the water is deep enough to splash in. None over ice.
pub fn water_at(map: &Map, depth: &[f32], x: f32) -> Option<f32> {
    let i = ((x / map.ground_step).round() as usize).min(depth.len() - 1);
    (depth[i] > 2.0 && !frozen(map, x)).then(|| map.ground[i] + depth[i])
}

/// Water deep in the winter band is frozen over. Where winter blends into a rainy band it stays open water.
pub fn frozen(map: &Map, x: f32) -> bool {
    crate::biome::weights(map, x)[crate::biome::Biome::Winter as usize] > 0.9
}

/// The top of the ice at `x`: a floor that soldiers and grenades stop on.
pub fn ice_at(map: &Map, depth: &[f32], x: f32) -> Option<f32> {
    let i = ((x / map.ground_step).round() as usize).min(depth.len() - 1);
    (depth[i] > 2.0 && frozen(map, x)).then(|| map.ground[i] + depth[i])
}


/// Moves the water one tick and drowns soldiers whose heads stay under it.
pub fn update(world: &mut World) {
    let t = world.tick as f32 * DT;
    let rain = crate::biome::bands(&world.map).map(|b| crate::weather::of(b, t).rain);
    let map = &world.map;
    let rain_at = |i: usize| crate::biome::band_weights(map, i as f32 * map.ground_step).iter().zip(rain).map(|(k, r)| k * r).sum();
    step(&map.ground, &mut world.water, rain_at, DT);
    // Water that runs in under a roof soaks into the floor. Mud drinks rain and ground water, so trenches stay
    // muddy, not flooded.
    for (i, d) in world.water.iter_mut().enumerate() {
        if map.indoors(i as f32 * map.ground_step) {
            *d = 0.0;
        } else if map.mud[i] > 0.0 {
            *d = (*d - (SOAK_THIN + SEEP) * DT).max(0.0);
        }
    }
    for i in 0..world.soldiers.len() {
        let s = &mut world.soldiers[i];
        if !s.alive {
            continue;
        }
        let head = s.head_center();
        let under = water_at(&world.map, &world.water, head.x).is_some_and(|level| head.y < level);
        s.under_water = if under { s.under_water + DT } else { (s.under_water - 2.0 * DT).max(0.0) };
        if s.under_water > BREATH {
            s.health -= DROWN_DAMAGE * DT;
            if s.health <= 0.0 {
                crate::combat::kill(world, i, None, None, None, Some(crate::Cause::Drowned), Vec2::ZERO);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ditch_map() -> Map {
        let mut map = Map::flat(2000.0, 300.0);
        for (i, h) in map.ground.iter_mut().enumerate() {
            let x = i as f32 * map.ground_step;
            if (600.0..800.0).contains(&x) {
                *h = 240.0;
            } else if x > 1200.0 {
                *h = 300.0 + (x - 1200.0) * 0.3;
            }
        }
        // FOB yards start dry. Keep the FOBs clear of the ditch.
        for f in &mut map.fobs {
            f.x = 1900.0;
        }
        map
    }

    #[test]
    fn a_map_starts_with_water_in_its_ditch_and_none_on_the_slope_or_the_flat() {
        let map = ditch_map();
        let depth = initial_depth(&map);
        for (i, &d) in depth.iter().enumerate() {
            let x = i as f32 * map.ground_step;
            let want = if (600.0..800.0).contains(&x) { DEPTH } else { 0.0 };
            assert_eq!(d, want, "at {x}");
        }
    }

    #[test]
    fn water_runs_into_a_new_crater_and_keeps_off_the_flat_between() {
        let mut map = ditch_map();
        let mut depth = initial_depth(&map);
        // A deep crater dug into the end of the ditch and past it.
        for i in 38..44 {
            map.ground[i] = 200.0;
        }
        for _ in 0..600 {
            step(&map.ground, &mut depth, |_| 0.0, 1.0 / 60.0);
        }
        assert!(depth[42] > 20.0, "the crater fills: {}", depth[42]);
        assert!((map.ground[42] + depth[42] - map.ground[33] - depth[33]).abs() < 1.0, "one flat water line");
        assert!(map.ground[33] + depth[33] < 270.0, "the ditch drained into the crater");
        assert!(depth[50] < SHOWS && depth[20] < SHOWS, "no water on the flat");
    }

    #[test]
    fn ground_water_seeps_only_into_deep_holes_and_never_above_the_table() {
        let mut map = Map::flat(2000.0, 300.0);
        for i in 10..15 {
            map.ground[i] = 150.0;
        }
        let mut depth = vec![0.0; map.ground.len()];
        for _ in 0..60 * 600 {
            step(&map.ground, &mut depth, |_| 0.0, 1.0 / 60.0);
        }
        assert!((map.ground[12] + depth[12] - WATER_TABLE).abs() < 2.0, "the hole fills up to the table: {}", map.ground[12] + depth[12]);
        assert!(depth[30] < SHOWS);
    }

    #[test]
    fn a_soldier_lying_in_a_flooded_ditch_drowns_and_one_standing_in_it_does_not() {
        let deepest = |w: &World| (0..w.water.len()).max_by(|&i, &j| w.water[i].total_cmp(&w.water[j])).unwrap();
        let mut world = (0..20).map(World::new).find(|w| w.water[deepest(w)] > 20.0).expect("a map with a flooded ditch");
        let (a, b) = (world.add_player("a", true), world.add_player("b", true));
        let i = deepest(&world);
        let x = i as f32 * world.map.ground_step;
        let floor = Vec2::new(x, world.map.ground[i]);
        for (id, prone) in [(a, true), (b, false)] {
            let s = world.soldier_mut(id).unwrap();
            (s.alive, s.pos, s.prone, s.health) = (true, floor, prone, crate::MAX_HEALTH);
        }
        for _ in 0..(10.0 / DT) as usize {
            for id in [a, b] {
                let s = world.soldier_mut(id).unwrap();
                (s.pos, s.vel) = (floor, Vec2::ZERO);
            }
            update(&mut world);
        }
        assert!(!world.soldier(a).unwrap().alive, "the one lying down drowns");
        assert!(world.soldier(b).unwrap().alive, "the one standing breathes");
    }
}

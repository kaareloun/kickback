use glam::Vec2;

use crate::Team;

const WIDTH: f32 = 5600.0;
const MID: f32 = WIDTH / 2.0;
const GROUND_STEP: f32 = 20.0;
const CELL: f32 = 128.0;
/// Tunnel floor and ceiling. The middle level is earth on top of the tunnel.
const FLOOR: f32 = 0.0;
const CEILING: f32 = 120.0;
/// Blasts dig the tunnel floor at most this deep, so a crater never traps a soldier without fuel.
const MAX_FLOOR_DIG: f32 = 28.0;
/// Earth over a tunnel keeps at least this much roof.
const MIN_ROOF: f32 = 10.0;
/// Point spacing of a crater's rim.
const CRATER_STEP: f32 = 5.0;
/// Largest side of a building block.
const BLOCK: f32 = 40.0;
/// Base building: inner wall x, floor heights above the tunnel floor, door height.
const BASE_W: f32 = 460.0;
const WALL: f32 = 20.0;
const SLAB: f32 = 16.0;
const DOOR: f32 = 100.0;
const STOREY: f32 = 250.0;

/// A wall edge. `normal` points out of the solid side.
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub a: Vec2,
    pub b: Vec2,
    pub normal: Vec2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    /// Packed dirt above the tunnels. Points: bottom left, bottom right, then the top line from right to left.
    Earth,
    Concrete,
    Metal,
    Wood,
    /// Building walls and floors, cut into blocks. Blasts knock blocks out.
    Brick,
}

impl Material {
    /// Damage a piece takes before it breaks.
    fn hp(self) -> f32 {
        match self {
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
}

impl Platform {
    fn new(points: Vec<Vec2>, material: Material) -> Platform {
        Platform { points, material, hp: material.hp() }
    }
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

#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    pub point: Vec2,
    pub normal: Vec2,
    /// 0..1 along the ray.
    pub t: f32,
}

/// Three levels: tunnels at the bottom, the earth surface in the middle, building floors and roofs on top. y points up.
#[derive(Clone, Debug)]
pub struct Map {
    pub seed: u64,
    pub width: f32,
    /// Ground top heights, one every `ground_step` units from x = 0. Under the earth this is the tunnel floor.
    pub ground: Vec<f32>,
    pub ground_step: f32,
    /// The ground polygon goes down to this y.
    pub ground_bottom: f32,
    pub platforms: Vec<Platform>,
    /// All solid edges, ground and platforms.
    pub segments: Vec<Segment>,
    /// Building interiors drawn behind soldiers, no collision: (min, max).
    pub backdrops: Vec<(Vec2, Vec2)>,
    /// Dark tunnel spaces: (min, max).
    pub tunnels: Vec<(Vec2, Vec2)>,
    /// Crates and sandbags drawn in front of soldiers, no collision: (min, max).
    pub covers: Vec<(Vec2, Vec2)>,
    /// Spots where soldiers slowly heal.
    pub heal_spots: Vec<Vec2>,
    /// Spawn building of each team, by `Team::index`: (min, max).
    pub bases: [(Vec2, Vec2); 2],
    /// Bomb site on each team's half, in front of its second building, by `Team::index`. Attackers plant at the defenders' one.
    pub sites: [Vec2; 2],
    /// Floor heights inside each base, bottom to top. Same for both bases.
    pub base_floors: Vec<f32>,
    /// Every hit on the terrain so far, in order. Clients replay them on the generated map.
    pub hits: Vec<TerrainHit>,
    /// Goes up whenever the solid shapes change, so the client knows to redraw them.
    pub revision: u32,
    /// Segment indices per `CELL` wide x column.
    grid: Vec<Vec<u32>>,
}

/// The left half of a map. `generate` mirrors it onto the right half.
#[derive(Default)]
struct Half {
    platforms: Vec<Platform>,
    backdrops: Vec<(Vec2, Vec2)>,
    tunnels: Vec<(Vec2, Vec2)>,
    covers: Vec<(Vec2, Vec2)>,
    heal_spots: Vec<Vec2>,
}

impl Half {
    fn solid(&mut self, material: Material, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.platforms.push(Platform::new(rect(x0, y0, x1, y1), material));
    }

    /// A breakable box, cut into blocks of at most `BLOCK` per side.
    fn bricks(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let (nx, ny) = (((x1 - x0) / BLOCK).ceil() as usize, ((y1 - y0) / BLOCK).ceil() as usize);
        let x = |i: usize| x0 + (x1 - x0) * i as f32 / nx as f32;
        let y = |j: usize| y0 + (y1 - y0) * j as f32 / ny as f32;
        for i in 0..nx {
            for j in 0..ny {
                self.solid(Material::Brick, x(i), y(j), x(i + 1), y(j + 1));
            }
        }
    }
}

impl Map {
    pub fn generate(seed: u64) -> Map {
        let mut rng = fastrand::Rng::with_seed(seed);
        let n = (WIDTH / GROUND_STEP) as usize + 1;
        let ground = vec![FLOOR; n];
        let mut half = Half::default();
        let surface = surface_line(&mut rng);
        let at = |x: f32| surface[((x / GROUND_STEP).round() as usize).min(surface.len() - 1)];

        let base_mid = at(BASE_W);
        let floors = vec![FLOOR, base_mid, base_mid + STOREY];
        base(&mut half, &floors);

        // Holes into the tunnel: one on each side and one in the centre.
        let hole = range(&mut rng, 1050.0, 1500.0);
        let spans = [(BASE_W, hole - 60.0), (hole + 60.0, MID - 80.0)];
        for (x0, x1) in spans {
            let i0 = (x0 / GROUND_STEP).ceil() as usize;
            let i1 = (x1 / GROUND_STEP).floor() as usize;
            let mut points = vec![Vec2::new(x0, CEILING), Vec2::new(x1, CEILING)];
            points.push(Vec2::new(x1, at(x1)));
            points.extend((i0..=i1).rev().map(|i| Vec2::new(i as f32 * GROUND_STEP, surface[i])));
            points.push(Vec2::new(x0, at(x0)));
            points.dedup();
            half.platforms.push(Platform::new(points, Material::Earth));
        }
        half.tunnels.push((Vec2::new(BASE_W, FLOOR), Vec2::new(MID, CEILING)));
        // Steps inside the holes, so a soldier can climb out without fuel.
        half.solid(Material::Metal, hole - 60.0, 80.0, hole - 25.0, 100.0);
        half.solid(Material::Metal, hole + 25.0, 180.0, hole + 60.0, 200.0);
        half.solid(Material::Metal, MID - 80.0, 80.0, MID - 45.0, 100.0);
        half.solid(Material::Metal, MID - 20.0, 180.0, MID, 200.0);

        let first = range(&mut rng, 620.0, 760.0);
        let second = range(&mut rng, 1750.0, 2000.0);
        let (w1, w2) = (range(&mut rng, 300.0, 380.0), range(&mut rng, 320.0, 420.0));
        building(&mut half, &mut rng, first, w1, &at);
        let (edge, roof) = building(&mut half, &mut rng, second, w2, &at);

        // A bridge from the roof of the centre building over the centre hole to the mirrored one.
        half.solid(Material::Metal, edge, roof - 12.0, MID, roof);

        // Crates: some solid to stand on, some cover in front of soldiers.
        for x in [hole - 260.0, second - 160.0, MID - 520.0] {
            let y = at(x).max(at(x + 40.0));
            half.solid(Material::Wood, x, y - 4.0, x + 40.0, y + 36.0);
            if rng.bool() {
                half.solid(Material::Wood, x + 6.0, y + 36.0, x + 40.0, y + 70.0);
            }
        }
        for x in [hole + 150.0, first + 470.0, MID - 260.0] {
            let y = at(x).min(at(x + 70.0));
            half.covers.push((Vec2::new(x, y - 4.0), Vec2::new(x + 70.0, y + 34.0)));
        }
        // Tunnels stay a clear run: only cover there, nothing to trip on in the dark.
        for x in [hole - 500.0, MID - 700.0] {
            half.covers.push((Vec2::new(x + 90.0, FLOOR), Vec2::new(x + 150.0, FLOOR + 32.0)));
        }
        half.heal_spots.push(Vec2::new(hole + 300.0, FLOOR));
        half.heal_spots.push(Vec2::new(second + 60.0, at(second) + STOREY * 0.8));

        let flip = |p: Vec2| Vec2::new(WIDTH - p.x, p.y);
        let flip_box = |(a, b): (Vec2, Vec2)| (Vec2::new(WIDTH - b.x, a.y), Vec2::new(WIDTH - a.x, b.y));
        let mut map = Map {
            seed,
            width: WIDTH,
            ground,
            ground_step: GROUND_STEP,
            ground_bottom: -1500.0,
            platforms: Vec::new(),
            segments: Vec::new(),
            backdrops: half.backdrops.iter().copied().chain(half.backdrops.iter().copied().map(flip_box)).collect(),
            tunnels: half.tunnels.iter().copied().chain(half.tunnels.iter().copied().map(flip_box)).collect(),
            covers: half.covers.iter().copied().chain(half.covers.iter().copied().map(flip_box)).collect(),
            heal_spots: half.heal_spots.iter().copied().chain(half.heal_spots.iter().copied().map(flip)).collect(),
            bases: [(Vec2::new(0.0, FLOOR), Vec2::new(BASE_W, floors[2] + STOREY)), flip_box((Vec2::new(0.0, FLOOR), Vec2::new(BASE_W, floors[2] + STOREY)))],
            sites: [Vec2::new(second - 100.0, at(second - 100.0)), flip(Vec2::new(second - 100.0, at(second - 100.0)))],
            base_floors: floors,
            hits: Vec::new(),
            revision: 0,
            grid: Vec::new(),
        };
        for p in half.platforms {
            let points = p.points.iter().rev().map(|&q| flip(q)).collect();
            // Mirroring reverses the winding; reversing the order restores counter-clockwise.
            let mirrored = match p.material {
                Material::Earth => earth_order(points),
                _ => points,
            };
            map.platforms.push(Platform::new(mirrored, p.material));
            map.platforms.push(p);
        }
        map.build_segments();
        map
    }

    /// Flat ground at `height`, no platforms.
    pub fn flat(width: f32, height: f32) -> Map {
        let mut map = Map {
            seed: 0,
            width,
            ground: vec![height; (width / GROUND_STEP) as usize + 1],
            ground_step: GROUND_STEP,
            ground_bottom: height - 400.0,
            platforms: Vec::new(),
            segments: Vec::new(),
            backdrops: Vec::new(),
            tunnels: Vec::new(),
            covers: Vec::new(),
            heal_spots: Vec::new(),
            bases: [(Vec2::ZERO, Vec2::ZERO); 2],
            sites: [Vec2::ZERO; 2],
            base_floors: vec![height],
            hits: Vec::new(),
            revision: 0,
            grid: Vec::new(),
        };
        map.build_segments();
        map
    }

    /// Applies hits in order: digs the earth and the tunnel floor, and breaks crates and building blocks.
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
        let mut changed = false;
        // Lowers a surface point inside the circle to the circle's bottom.
        let mut dig = |p: Vec2, lowest: f32| {
            let dx = p.x - center.x;
            if dx.abs() >= radius {
                return p.y;
            }
            let half = (radius * radius - dx * dx).sqrt();
            let y = if p.y > center.y - half && p.y < center.y + half { (center.y - half).max(lowest).min(p.y) } else { p.y };
            changed |= y != p.y;
            y
        };
        for (i, h) in self.ground.iter_mut().enumerate() {
            *h = dig(Vec2::new(i as f32 * self.ground_step, *h), FLOOR - MAX_FLOOR_DIG);
        }
        for p in self.platforms.iter_mut().filter(|p| p.material == Material::Earth) {
            // Points 2.. are the top line, right to left. Extra points inside the hole give it a round shape.
            let mut top = vec![p.points[2]];
            for w in p.points[2..].windows(2) {
                let (a, b) = (w[0], w[1]);
                let near = a.x.min(b.x) < center.x + radius && a.x.max(b.x) > center.x - radius;
                let n = if near { ((a.x - b.x).abs() / CRATER_STEP) as usize } else { 0 };
                top.extend((1..n).map(|k| a.lerp(b, k as f32 / n as f32)));
                top.push(b);
            }
            let roof = p.points[0].y + MIN_ROOF;
            p.points.truncate(2);
            p.points.extend(top.into_iter().map(|q| Vec2::new(q.x, dig(q, roof))));
        }
        let reach = |(min, max): (Vec2, Vec2)| center.clamp(min, max).distance(center) < radius;
        let before = (self.platforms.len(), self.covers.len());
        let mut damaged = false;
        for p in self.platforms.iter_mut().filter(|p| p.hp.is_finite()) {
            if reach(p.points.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), &q| (lo.min(q), hi.max(q)))) {
                p.hp -= power;
                damaged = true;
            }
        }
        self.platforms.retain(|p| p.hp > 0.0);
        if power >= COVER_POWER {
            self.covers.retain(|&c| !reach(c));
        }
        let changed = changed || before != (self.platforms.len(), self.covers.len());
        // A hit on metal or concrete changes nothing, so clients need not hear of it.
        if !changed && !damaged {
            self.hits.pop();
        }
        changed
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

    pub fn ground_height(&self, x: f32) -> f32 {
        let f = (x / self.ground_step).clamp(0.0, (self.ground.len() - 1) as f32);
        let i = (f as usize).min(self.ground.len() - 2);
        let t = f - i as f32;
        self.ground[i] * (1.0 - t) + self.ground[i + 1] * t
    }

    /// First solid edge between `from` and `to`. Only edges facing the ray count.
    pub fn raycast(&self, from: Vec2, to: Vec2) -> Option<RayHit> {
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

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Vec2> {
    vec![Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]
}

/// Puts a mirrored earth polygon back into the Earth point order: bottom left, bottom right, top right to left.
fn earth_order(points: Vec<Vec2>) -> Vec<Vec2> {
    let start = points.iter().position(|p| p.y == CEILING).unwrap();
    let out: Vec<Vec2> = points[start..].iter().chain(&points[..start]).copied().collect();
    out
}

/// Surface heights of the earth from x = 0 to the centre. Smooth hills, never too close to the tunnel.
fn surface_line(rng: &mut fastrand::Rng) -> Vec<f32> {
    let n = (MID / GROUND_STEP) as usize + 1;
    let base = range(rng, 290.0, 330.0);
    let waves: Vec<(f32, f32, f32)> =
        [(25.0, 55.0, 700.0), (8.0, 18.0, 260.0)].iter().map(|&(a0, a1, l)| (range(rng, a0, a1), l * range(rng, 0.8, 1.2), rng.f32() * 6.28)).collect();
    (0..n)
        .map(|i| {
            let x = i as f32 * GROUND_STEP;
            // Flat next to the base door and at the centre seam.
            let calm = ((x - BASE_W) / 200.0).clamp(0.0, 1.0) * ((MID - x) / 200.0).clamp(0.0, 1.0);
            let h = base + calm * waves.iter().map(|&(a, l, p)| a * (x / l * 6.28 + p).sin()).sum::<f32>();
            h.round()
        })
        .collect()
}

/// The team base at the left end: three floors, each with a door on the inner wall.
fn base(half: &mut Half, floors: &[f32]) {
    use Material::Concrete;
    let roof = floors[2] + STOREY;
    half.solid(Concrete, -40.0, FLOOR, WALL, roof + SLAB);
    half.solid(Concrete, -40.0, roof, BASE_W + 30.0, roof + SLAB);
    let wx = BASE_W - WALL;
    for w in floors.windows(2) {
        half.solid(Concrete, wx, w[0] + DOOR, BASE_W, w[1]);
    }
    half.solid(Concrete, wx, floors[2] + DOOR, BASE_W, roof);
    // Upper floors with a hole at the back to jet up through and one at the front to drop down.
    for &y in &floors[1..] {
        half.solid(Concrete, WALL, y - SLAB, 90.0, y);
        half.solid(Concrete, 170.0, y - SLAB, 300.0, y);
        half.solid(Concrete, 380.0, y - SLAB, wx, y);
    }
    // A balcony outside the top door.
    half.solid(Concrete, BASE_W, floors[2] - SLAB, BASE_W + 160.0, floors[2]);
    half.backdrops.push((Vec2::new(WALL, FLOOR), Vec2::new(wx, roof)));
}

/// A two-storey building standing on the earth, with doors at the bottom, windows upstairs and sometimes a broken roof.
/// Returns the right edge and the roof height.
fn building(half: &mut Half, rng: &mut fastrand::Rng, x0: f32, w: f32, at: &impl Fn(f32) -> f32) -> (f32, f32) {
    use Material::Concrete;
    let x1 = x0 + w;
    let heights: Vec<f32> = (0..=(w / GROUND_STEP) as usize).map(|i| at(x0 + i as f32 * GROUND_STEP)).chain([at(x1)]).collect();
    let y = heights.iter().copied().fold(f32::MIN, f32::max);
    let low = heights.iter().copied().fold(f32::MAX, f32::min);
    let (upper, roof) = (y + 210.0, y + 410.0);
    // Foundation down into the earth, so the floor is flat on a slope.
    half.solid(Concrete, x0 - 10.0, low - 30.0, x1 + 10.0, y);
    for wx in [x0, x1 - WALL] {
        half.bricks(wx, y + DOOR, wx + WALL, y + 270.0);
        half.bricks(wx, y + 340.0, wx + WALL, roof);
    }
    let gap = if rng.bool() { x0 + WALL } else { x1 - WALL - 90.0 };
    if gap > x0 + WALL {
        half.bricks(x0 + WALL, upper - SLAB, gap, upper);
    }
    half.bricks(gap + 90.0, upper - SLAB, x1 - WALL, upper);
    if rng.f32() < 0.35 {
        let cut = x0 + w * range(rng, 0.35, 0.6);
        half.bricks(x0 - 10.0, roof, cut, roof + SLAB);
    } else {
        half.bricks(x0 - 10.0, roof, x1 + 10.0, roof + SLAB);
    }
    half.backdrops.push((Vec2::new(x0 + WALL, y), Vec2::new(x1 - WALL, roof)));
    (x1 + 10.0, roof + SLAB)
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
    fn same_seed_gives_same_map() {
        let (a, b, c) = (Map::generate(7), Map::generate(7), Map::generate(8));
        assert_eq!(a.ground, b.ground);
        let points = |m: &Map| m.platforms.iter().flat_map(|p| p.points.clone()).collect::<Vec<_>>();
        assert_eq!(points(&a), points(&b));
        assert_ne!(points(&a), points(&c));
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

    #[test]
    fn mirrored_earth_keeps_its_point_order() {
        let map = Map::generate(4);
        for p in map.platforms.iter().filter(|p| p.material == Material::Earth) {
            assert_eq!((p.points[0].y, p.points[1].y), (CEILING, CEILING));
            assert!(p.points[0].x < p.points[1].x);
        }
    }
}

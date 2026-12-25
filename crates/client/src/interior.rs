//! What people left behind in the houses: furniture, stoves, pictures and curtains, and the timber frame that holds the
//! ceilings. Client only, placed from the map seed, behind the soldiers. Blasts throw it about, break it and set it on
//! fire, and it falls with the floor under it.

use std::{collections::HashMap, f32::consts::{FRAC_PI_2, PI, TAU}};

use bevy::{camera::visibility::NoFrustumCulling, prelude::*};
use kickback_sim::{Event, collapse::Room, map::Map};

use crate::{
    Noise, NoiseKind, Scatter, ScatterKind, Sim, SimEvent,
    camera::MainCamera,
    collapse_view::Falling,
    fixtures::{Fire, RoomFires},
    fx::{Batch, empty_mesh, srgb, tone},
    lighting::{PropMaterial, WritesDepth},
    weather::{Weather, gust},
    z,
};

const GRAVITY: f32 = 900.0;
/// Things break when they hit something faster than this.
const BREAKS: f32 = 380.0;
/// Blasts throw things this far away.
const REACH: f32 = 330.0;
/// Broken boards and beams that lie about at once.
const MAX_BOARDS: usize = 150;
/// Between two joists.
const JOIST: f32 = 36.0;

pub struct InteriorPlugin;

impl Plugin for InteriorPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Rooms>().add_systems(Startup, setup).add_systems(Update, (furnish, shake, toss, draw).chain());
    }
}

#[derive(Component)]
struct FurnitureMesh;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Bed,
    Table,
    Chair,
    Wardrobe,
    Shelf,
    Stove,
    Sofa,
    Dresser,
    Cooker,
    Clock,
    Picture,
    Curtain,
    /// A loose piece of something wooden, or a beam.
    Board,
}

impl Kind {
    fn size(self) -> Vec2 {
        match self {
            Kind::Bed => Vec2::new(70.0, 34.0),
            Kind::Table => Vec2::new(52.0, 29.0),
            Kind::Chair => Vec2::new(17.0, 34.0),
            Kind::Wardrobe => Vec2::new(40.0, 78.0),
            Kind::Shelf => Vec2::new(36.0, 72.0),
            Kind::Stove => Vec2::new(28.0, 44.0),
            Kind::Sofa => Vec2::new(62.0, 32.0),
            Kind::Dresser => Vec2::new(42.0, 36.0),
            Kind::Cooker => Vec2::new(32.0, 36.0),
            Kind::Clock => Vec2::new(13.0, 24.0),
            Kind::Picture => Vec2::new(22.0, 17.0),
            Kind::Curtain => Vec2::new(17.0, 92.0),
            Kind::Board => Vec2::new(26.0, 4.0),
        }
    }

    /// Hangs on the wall until something shakes it off.
    fn hangs(self) -> bool {
        matches!(self, Kind::Clock | Kind::Picture | Kind::Curtain)
    }

    fn burns(self) -> bool {
        !matches!(self, Kind::Stove | Kind::Cooker)
    }

    fn sturdy(self) -> f32 {
        match self {
            Kind::Stove | Kind::Cooker => 7.0,
            Kind::Wardrobe | Kind::Bed | Kind::Dresser => 3.0,
            Kind::Board => 99.0,
            Kind::Table | Kind::Sofa | Kind::Shelf => 2.4,
            Kind::Chair | Kind::Clock | Kind::Picture | Kind::Curtain => 1.0,
        }
    }
}

struct Item {
    kind: Kind,
    room: u16,
    /// Its middle.
    pos: Vec2,
    size: Vec2,
    angle: f32,
    vel: Vec2,
    spin: f32,
    /// Moves on its own. Otherwise it stands or hangs where it is.
    free: bool,
    strength: f32,
    /// 0..1, for its colours and details.
    luck: f32,
    /// Seconds it still burns.
    fire: f32,
    burnt: f32,
}

impl Item {
    fn new(kind: Kind, room: u16, pos: Vec2, luck: f32) -> Item {
        Item { kind, room, pos, size: kind.size(), angle: 0.0, vel: Vec2::ZERO, spin: 0.0, free: false, strength: kind.sturdy(), luck, fire: 0.0, burnt: 0.0 }
    }

    /// Half its height as it lies now.
    fn half(&self) -> f32 {
        (self.size.x * self.angle.sin().abs() + self.size.y * self.angle.cos().abs()) * 0.5
    }

    fn wood(&self) -> Vec4 {
        let c = [srgb(0.36, 0.235, 0.15), srgb(0.27, 0.17, 0.115), srgb(0.42, 0.3, 0.19), srgb(0.31, 0.27, 0.22)][(self.luck * 3.99) as usize];
        tone(c, 1.0 - 0.78 * self.burnt)
    }
}

#[derive(Resource, Default)]
struct Rooms {
    map: Option<(u64, u32)>,
    items: Vec<Item>,
    /// Which rooms still had their floor and ceiling at the last look.
    standing: Vec<bool>,
    bullets: HashMap<u32, Vec2>,
}

fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut props: ResMut<Assets<PropMaterial>>) {
    commands.spawn((
        FurnitureMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(props.add(PropMaterial { base: ColorMaterial::default(), extension: WritesDepth {} })),
        Transform::from_xyz(0.0, 0.0, z::BACKDROPS + 1.35),
        NoFrustumCulling,
    ));
}

fn rand(lo: f32, hi: f32) -> f32 {
    lo + fastrand::f32() * (hi - lo)
}

/// Fills each room with what belongs together: a bedroom, a kitchen, a parlour or a workshop.
fn fill(map: &Map, i: u16, r: &Room) -> Vec<Item> {
    let mut rng = fastrand::Rng::with_seed(map.seed ^ 0xF0B1 ^ ((i as u64) << 24));
    let house = map.buildings[r.building as usize].backdrop;
    // Things fit under the stairs only where these are high enough.
    let stairs: Vec<_> = map.stairs.iter().filter(|s| s.building == Some(r.building) && (s.foot.y - r.min.y).abs() < 8.0).collect();
    let free = |from: f32, to: f32, tall: f32| {
        let clear = |x: f32| stairs.iter().all(|s| s.height_at(x).is_none_or(|y| y - r.min.y > tall + 12.0));
        from > r.min.x + 4.0 && to < r.max.x - 4.0 && clear(from - 4.0) && clear((from + to) * 0.5) && clear(to + 4.0)
    };
    let mut set: Vec<Kind> = match rng.u32(0..if r.storey == 0 { 4 } else { 3 }) {
        0 => vec![Kind::Bed, Kind::Wardrobe, Kind::Chair, Kind::Dresser],
        1 => vec![Kind::Sofa, Kind::Shelf, Kind::Stove, Kind::Table],
        2 => vec![Kind::Cooker, Kind::Table, Kind::Chair, Kind::Chair, Kind::Dresser],
        _ => vec![Kind::Shelf, Kind::Table, Kind::Stove, Kind::Wardrobe],
    };
    rng.shuffle(&mut set);
    let mut items = Vec::new();
    let mut x = r.min.x + 8.0 + rng.f32() * 14.0;
    for kind in set {
        let size = kind.size();
        let Some(spot) = (0..40).map(|k| x + k as f32 * 6.0).find(|&x| free(x, x + size.x, size.y)) else { continue };
        x = spot;
        items.push(Item::new(kind, i, Vec2::new(x + size.x * 0.5, r.min.y + size.y * 0.5), rng.f32()));
        x += size.x + 3.0 + rng.f32() * 12.0;
    }
    // Pictures hang between the windows, curtains beside them.
    let mut k = 0;
    loop {
        let left = house.0.x + k as f32 * 150.0;
        k += 1;
        if left > house.1.x {
            break;
        }
        for x in [left + 24.0, left + 126.0] {
            if rng.f32() < 0.5 && x > r.min.x + 14.0 && x < r.max.x - 14.0 {
                let kind = if rng.f32() < 0.22 { Kind::Clock } else { Kind::Picture };
                items.push(Item::new(kind, i, Vec2::new(x, r.min.y + 108.0 + rng.f32() * 26.0), rng.f32()));
            }
        }
        let bare = rng.f32() < 0.3;
        // Must match the windows of terrain.wesl: 210 units per storey, from the ground floor of the house.
        let rail = house.0.y + r.storey as f32 * 210.0 + 171.0;
        for (x, luck) in [(left + 46.0, 0.0), (left + 104.0, 1.0)] {
            if !bare && left + 50.0 > r.min.x && left + 100.0 < r.max.x && rail < r.max.y - 6.0 {
                items.push(Item::new(Kind::Curtain, i, Vec2::new(x, rail - 46.0), luck * 0.5 + (k * 7 + i as usize) as f32 % 5.0 * 0.1));
            }
        }
    }
    items
}

/// Furnishes the houses of a new map. When something broke, whatever lost its floor or its wall comes loose.
fn furnish(sim: Res<Sim>, mut rooms: ResMut<Rooms>) {
    let map = &sim.0.map;
    let key = (map.seed, map.revision);
    if rooms.map == Some(key) {
        return;
    }
    let s = &map.structure.rooms;
    if rooms.map.is_none_or(|(seed, revision)| seed != map.seed || revision > map.revision) {
        *rooms = Rooms { standing: vec![true; s.len()], ..default() };
        rooms.items = s.iter().enumerate().flat_map(|(i, r)| if r.stands() { fill(map, i as u16, r) } else { Vec::new() }).collect();
    }
    rooms.map = Some(key);
    let Rooms { items, standing, .. } = &mut *rooms;
    for item in items.iter_mut().filter(|i| !i.free) {
        let gone = !s[item.room as usize].stands();
        let floor = map.raycast(item.pos, item.pos - Vec2::Y * (item.half() + 8.0)).is_some();
        if gone || (!item.kind.hangs() && !floor) {
            item.free = true;
            item.spin = rand(-1.6, 1.6);
            item.vel = Vec2::new(rand(-30.0, 30.0), 0.0);
        }
    }
    // The beams come down with the ceiling they carried.
    for (i, r) in s.iter().enumerate() {
        if standing[i] && !r.stands() {
            for _ in 0..5 {
                let mut b = Item::new(Kind::Board, i as u16, Vec2::new(rand(r.min.x + 20.0, r.max.x - 20.0), r.max.y - rand(4.0, 30.0)), rand(0.3, 0.6));
                b.size = Vec2::new(rand(46.0, 96.0), rand(6.0, 8.5));
                (b.free, b.vel, b.spin) = (true, Vec2::new(rand(-50.0, 50.0), rand(-60.0, 20.0)), rand(-2.2, 2.2));
                items.push(b);
            }
            standing[i] = false;
        }
    }
    let boards = items.iter().filter(|i| i.kind == Kind::Board).count();
    let mut over = boards.saturating_sub(MAX_BOARDS);
    items.retain(|i| {
        let drop = over > 0 && i.kind == Kind::Board;
        over -= drop as usize;
        !drop
    });
}

/// Blasts and bullets work on the furniture.
fn shake(sim: Res<Sim>, camera: Single<&Transform, With<MainCamera>>, mut events: MessageReader<SimEvent>, mut rooms: ResMut<Rooms>, mut scatter: MessageWriter<Scatter>) {
    let map = &sim.0.map;
    let blasts: Vec<(Vec2, f32)> = events
        .read()
        .filter_map(|e| match e.0 {
            Event::Explosion { pos, .. } => Some((pos, 1.0)),
            Event::StrikeLanded { pos } => Some((pos, 1.9)),
            _ => None,
        })
        .collect();
    let rooms = &mut *rooms;
    for &(at, power) in &blasts {
        for item in rooms.items.iter_mut() {
            let d = item.pos - at;
            let near = 1.0 - d.length() / (REACH * power);
            // What stands in another room behind a floor only shakes.
            if near <= 0.0 || (near < 0.55 && map.raycast(at + d.normalize_or(Vec2::Y) * 12.0, item.pos).is_some()) {
                continue;
            }
            let push = near * power;
            item.strength -= push * 1.7;
            if item.kind == Kind::Curtain {
                item.free = push > 0.75;
            } else if push > 0.12 {
                item.free = true;
                let light = (3.0 / item.kind.sturdy().min(8.0)).clamp(0.45, 1.6);
                item.vel += (d.normalize_or(Vec2::Y) + Vec2::Y * 0.5) * push * 420.0 * light;
                item.vel = item.vel.clamp_length_max(520.0);
                item.spin += -d.x.signum() * push * rand(3.0, 9.0) * light;
            }
            if item.kind.burns() && item.fire <= 0.0 && item.burnt == 0.0 && push > 0.3 && fastrand::f32() < 0.38 {
                item.fire = rand(9.0, 19.0);
            }
        }
    }
    let center = camera.translation.truncate();
    let now: HashMap<u32, Vec2> = sim.0.bullets.iter().map(|b| (b.id, b.pos)).collect();
    for (id, &to) in &now {
        let Some(&from) = rooms.bullets.get(id).filter(|_| to.distance(center) < 1400.0) else { continue };
        for item in rooms.items.iter_mut().filter(|i| i.kind != Kind::Board) {
            let d = to - from;
            let k = ((item.pos - from).dot(d) / d.length_squared().max(1.0)).clamp(0.0, 1.0);
            let hit = from + d * k;
            if (hit - item.pos).abs().cmplt(item.size * 0.5).all() && fastrand::f32() < 0.3 {
                item.strength -= 0.22;
                if item.kind.hangs() && item.kind != Kind::Curtain {
                    item.free = true;
                } else if item.free {
                    item.vel += d.normalize_or_zero() * 25.0;
                }
                let c = item.wood().truncate();
                scatter.write(Scatter { kind: ScatterKind::Splinters(c * 1.3), min: hit - 2.0, max: hit + 2.0, push: d.normalize_or_zero() * 120.0 });
            }
        }
    }
    rooms.bullets = now;
}

/// Everything loose falls, tips over onto a side, breaks and burns out.
fn toss(sim: Res<Sim>, time: Res<Time>, mut rooms: ResMut<Rooms>, mut fires: ResMut<RoomFires>, mut scatter: MessageWriter<Scatter>, mut noise: MessageWriter<Noise>) {
    let dt = time.delta_secs().min(0.04);
    let map = &sim.0.map;
    let mut boards = Vec::new();
    rooms.items.retain_mut(|item| {
        if item.fire > 0.0 {
            item.fire -= dt;
            item.burnt = (item.burnt + dt * 0.12).min(1.0);
            if item.fire <= 0.0 {
                item.strength = item.strength.min(0.4);
                if item.kind == Kind::Curtain {
                    return false;
                }
            }
        }
        if item.free && item.kind == Kind::Curtain {
            let c = curtain(item.luck).truncate();
            scatter.write(Scatter { kind: ScatterKind::Leaves(c), min: item.pos - item.size * 0.5, max: item.pos + item.size * 0.5, push: Vec2::NEG_Y * 20.0 });
            return false;
        }
        if item.free {
            item.vel.y -= GRAVITY * dt;
            item.angle += item.spin * dt;
            // Walls stop it.
            let side = Vec2::X * item.vel.x.signum() * (item.size.x * item.angle.cos().abs() + item.size.y * item.angle.sin().abs()) * 0.5;
            if map.raycast(item.pos, item.pos + side + Vec2::X * item.vel.x * dt).is_some_and(|h| h.normal.x.abs() > 0.7) {
                item.vel.x *= -0.25;
            }
            let half = item.half();
            let next = item.pos + item.vel * dt;
            match map.raycast(item.pos, next + Vec2::Y * half.copysign(item.vel.y)) {
                Some(hit) if item.vel.y <= 0.0 && hit.normal.y > 0.3 => {
                    let speed = -item.vel.y;
                    item.pos = Vec2::new(next.x, hit.point.y + half);
                    item.vel.y = if speed > 130.0 { speed * 0.18 } else { 0.0 };
                    item.vel.x *= (1.0 - 9.0 * dt).max(0.0);
                    if speed > 160.0 && item.kind != Kind::Board {
                        noise.write(Noise { kind: NoiseKind::Thud, pos: item.pos, volume: 0.3 });
                    }
                    if speed > BREAKS {
                        item.strength -= speed / 260.0;
                    }
                    // It stands up again when it leans a little, and lies down on its side when it leans far.
                    let up = (item.angle / PI).round() * PI;
                    let tips = (item.size.x / item.size.y).atan();
                    let off = item.angle - up;
                    let goal = if off.abs() < tips { up } else { up + off.signum() * FRAC_PI_2 };
                    // Along the slope of what it lies on.
                    let goal = goal - hit.normal.x.asin() * if item.kind == Kind::Board { 1.0 } else { 0.5 };
                    item.spin += ((goal - item.angle) * 95.0 - item.spin * 9.0) * dt;
                    if item.vel.length() < 9.0 && item.spin.abs() < 0.12 && (goal - item.angle).abs() < 0.03 {
                        (item.free, item.vel, item.spin) = (false, Vec2::ZERO, 0.0);
                    }
                }
                Some(hit) if hit.normal.y < -0.3 => item.vel.y = -40.0,
                _ => item.pos = next,
            }
        }
        if item.strength > 0.0 && item.pos.y > -1500.0 {
            return true;
        }
        let c = item.wood().truncate();
        let half = item.size * 0.5;
        scatter.write(Scatter { kind: ScatterKind::Splinters(c), min: item.pos - half, max: item.pos + half, push: item.vel * 0.3 + Vec2::Y * 110.0 });
        noise.write(Noise { kind: NoiseKind::Crack, pos: item.pos, volume: 0.35 });
        if !item.kind.hangs() {
            for _ in 0..4 {
                let mut b = Item::new(Kind::Board, item.room, item.pos + Vec2::new(rand(-0.5, 0.5), rand(-0.5, 0.5)) * item.size, item.luck);
                b.size = Vec2::new(rand(14.0, item.size.max_element().min(46.0)), rand(2.6, 5.0));
                (b.free, b.vel, b.angle, b.spin) = (true, item.vel * 0.5 + Vec2::new(rand(-110.0, 110.0), rand(30.0, 190.0)), rand(0.0, TAU), rand(-9.0, 9.0));
                b.burnt = item.burnt;
                boards.push(b);
            }
        }
        false
    });
    rooms.items.extend(boards);
    fires.0.clear();
    for i in rooms.items.iter().filter(|i| i.fire > 0.0) {
        let k = (i.fire * 0.4).min(1.0) * (i.burnt * 9.0).min(1.0);
        let wide = (i.size.x * i.angle.cos().abs() + i.size.y * i.angle.sin().abs()).max(16.0);
        fires.0.push(Fire { at: i.pos + Vec2::Y * i.half() * if i.kind == Kind::Curtain { -0.6 } else { 0.35 }, size: Vec2::new(wide, 34.0 + wide * 0.7) * k, seed: i.luck * 40.0 + i.pos.x * 0.01, light: 330.0 * k, smoke: 0.0, barrel: None });
    }
}

fn curtain(luck: f32) -> Vec4 {
    [srgb(0.42, 0.16, 0.13), srgb(0.5, 0.45, 0.34), srgb(0.22, 0.31, 0.27), srgb(0.44, 0.34, 0.17), srgb(0.27, 0.27, 0.36)][((luck * 10.0).round() as usize) % 5]
}

fn draw(
    rooms: Res<Rooms>,
    sim: Res<Sim>,
    falling: Res<Falling>,
    weather: Res<Weather>,
    time: Res<Time>,
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    mesh: Single<&Mesh2d, With<FurnitureMesh>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Projection::Orthographic(o) = camera.1 else { return };
    let (center, half) = (camera.0.translation.truncate(), o.area.size() * 0.5 + 130.0);
    let seen = |p: Vec2| (p - center).abs().cmplt(half).all();
    let map = &sim.0.map;
    let t = time.elapsed_secs();
    let mut batch = Batch::default();
    for (i, r) in map.structure.rooms.iter().enumerate().filter(|(_, r)| r.stands() && r.max.x > center.x - half.x && r.min.x < center.x + half.x) {
        frame(map, r, &|q| falling.moved(map, i as u16, q, t), &mut batch);
    }
    for item in rooms.items.iter().filter(|i| seen(i.pos)) {
        let turn = Vec2::from_angle(item.angle);
        let at = |x: f32, y: f32| {
            let q = item.pos + turn.rotate(Vec2::new(x, y));
            if item.free { q } else { falling.moved(map, item.room, q, t) }
        };
        paint(item, &at, gust(weather.wind, item.pos.x, t), t, &mut batch);
    }
    if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
        batch.write(&mut mesh);
    }
}

/// Joists under the ceiling, and a post with braces where two rooms meet.
fn frame(map: &Map, r: &Room, at: &dyn Fn(Vec2) -> Vec2, batch: &mut Batch) {
    let (wood, end, dark) = (srgb(0.17, 0.115, 0.08), srgb(0.27, 0.19, 0.13), srgb(0.075, 0.05, 0.036));
    let mut bar = |a: Vec2, b: Vec2, w: f32, low: Vec4, high: Vec4| {
        let side = (b - a).perp().normalize_or_zero() * w * 0.5;
        batch.quad([at(a - side), at(b - side), at(b + side), at(a + side)], [[0.5, 0.5]; 4], [low, low, high, high]);
    };
    let top = r.max.y;
    // The beam that carries the joists.
    let n = ((r.max.x - r.min.x) / 40.0).ceil().max(1.0);
    for k in 0..n as usize {
        let x = |k: f32| r.min.x + (r.max.x - r.min.x) * k / n;
        let (a, b) = (Vec2::new(x(k as f32), top - 14.0), Vec2::new(x(k as f32 + 1.0), top - 14.0));
        bar(a, b, 7.0, dark, wood);
    }
    let first = (r.min.x / JOIST).ceil() as i32;
    for k in first..=(r.max.x / JOIST) as i32 {
        let x = k as f32 * JOIST;
        if x > r.min.x + 6.0 && x < r.max.x - 6.0 {
            bar(Vec2::new(x - 4.5, top - 5.5), Vec2::new(x + 4.5, top - 5.5), 11.0, tone(end, 0.6), end);
        }
    }
    let house = map.buildings[r.building as usize].backdrop;
    if r.max.x < house.1.x - 1.0 {
        let x = r.max.x;
        bar(Vec2::new(x, r.min.y), Vec2::new(x, top - 10.0), 9.0, tone(wood, 0.8), tone(wood, 1.2));
        for side in [-1.0, 1.0] {
            bar(Vec2::new(x + side * 3.0, top - 48.0), Vec2::new(x + side * 34.0, top - 15.0), 6.0, tone(wood, 0.75), tone(wood, 0.95));
        }
    }
    bar(Vec2::new(r.min.x, r.min.y + 3.5), Vec2::new(r.max.x, r.min.y + 3.5), 7.0, dark, wood);
}

/// One thing, drawn round its middle. `at` turns and moves it.
fn paint(item: &Item, at: &dyn Fn(f32, f32) -> Vec2, wind: f32, t: f32, batch: &mut Batch) {
    let (w, h) = (item.size.x * 0.5, item.size.y * 0.5);
    let char = 1.0 - 0.78 * item.burnt;
    let wood = item.wood();
    let (dark, lit) = (tone(wood, 0.42), tone(wood, 1.5));
    // A face lit from above, with an ink line round it.
    let mut face = |x0: f32, y0: f32, x1: f32, y1: f32, c: Vec4, ink: f32| {
        if ink > 0.0 {
            batch.quad([at(x0 - ink, y0 - ink), at(x1 + ink, y0 - ink), at(x1 + ink, y1 + ink), at(x0 - ink, y1 + ink)], [[0.5, 0.5]; 4], [tone(c, 0.25); 4]);
        }
        let (low, high) = (tone(c, 0.68), tone(c, 1.14));
        batch.quad([at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)], [[0.5, 0.5]; 4], [low, low, high, high]);
    };
    let iron = tone(srgb(0.17, 0.17, 0.18), 0.6 + 0.4 * char);
    let brass = srgb(0.5, 0.4, 0.2);
    match item.kind {
        Kind::Bed => {
            let cloth = tone([srgb(0.4, 0.42, 0.36), srgb(0.44, 0.24, 0.2), srgb(0.25, 0.33, 0.42)][(item.luck * 2.99) as usize], char);
            let linen = tone(srgb(0.62, 0.58, 0.49), char);
            face(-w, -h, -w + 5.0, h, wood, 0.7);
            face(w - 5.0, -h, w, h - 11.0, wood, 0.7);
            face(-w + 5.0, -h + 7.0, w - 5.0, -h + 13.0, tone(wood, 0.8), 0.7);
            face(-w + 5.0, -h + 13.0, w - 5.0, -h + 20.0, linen, 0.0);
            // The blanket hangs over the side and is thrown back at the pillow.
            face(-w + 24.0, -h + 9.0, w - 5.0, -h + 22.0, cloth, 0.7);
            for k in 0..4 {
                let x = -w + 30.0 + k as f32 * 9.0;
                face(x, -h + 9.0, x + 1.4, -h + 20.0, tone(cloth, 0.55), 0.0);
            }
            face(-w + 7.0, -h + 19.0, -w + 22.0, -h + 26.0, linen, 0.7);
        }
        Kind::Table => {
            for x in [-w + 3.0, w - 6.5] {
                face(x, -h, x + 3.5, h - 4.0, tone(wood, 0.8), 0.6);
            }
            face(-w + 5.0, h - 8.5, w - 5.0, h - 3.5, tone(wood, 0.7), 0.0);
            face(-w, h - 4.0, w, h, wood, 0.7);
            face(-w, h - 1.0, w, h, lit, 0.0);
            if !item.free && item.angle == 0.0 {
                // Somebody was about to eat.
                let clay = tone(srgb(0.55, 0.52, 0.45), char);
                face(-9.0, h, -1.0, h + 1.6, clay, 0.4);
                face(6.0, h, 10.0, h + 5.5, tone(clay, 0.8), 0.4);
                face(14.0, h, 17.0, h + 11.0, tone(srgb(0.17, 0.27, 0.18), char), 0.4);
                face(14.9, h + 11.0, 16.1, h + 14.0, tone(srgb(0.17, 0.27, 0.18), char), 0.4);
            }
        }
        Kind::Chair => {
            let s = if item.luck < 0.5 { -1.0 } else { 1.0 };
            let mut bar = |x0: f32, y0: f32, x1: f32, y1: f32, c: Vec4| face((x0 * s).min(x1 * s), y0, (x0 * s).max(x1 * s), y1, c, 0.5);
            bar(-w, -h, -w + 2.6, h, wood);
            bar(w - 2.6, -h, w, -1.0, wood);
            bar(-w, -2.5, w, 0.8, wood);
            bar(-w + 0.6, h - 8.0, -w + 3.6, h - 3.0, lit);
            bar(-w + 2.0, -h + 6.0, w - 2.0, -h + 7.8, tone(wood, 0.7));
        }
        Kind::Wardrobe => {
            face(-w, -h + 4.0, w, h - 4.0, wood, 0.8);
            face(-w - 2.0, h - 5.0, w + 2.0, h, tone(wood, 1.15), 0.7);
            face(-w + 2.0, -h, -w + 7.0, -h + 4.0, dark, 0.0);
            face(w - 7.0, -h, w - 2.0, -h + 4.0, dark, 0.0);
            for s in [-1.0f32, 1.0] {
                let (a, b) = ((s * 2.0).min(s * (w - 3.0)), (s * 2.0).max(s * (w - 3.0)));
                face(a, 4.0, b, h - 10.0, tone(wood, 0.8), 0.6);
                face(a, -h + 9.0, b, 0.0, tone(wood, 0.8), 0.6);
                face(s * 3.2 - 0.8, 0.0, s * 3.2 + 0.8, 4.0, brass, 0.0);
            }
            face(-0.5, -h + 5.0, 0.5, h - 6.0, dark, 0.0);
        }
        Kind::Shelf => {
            face(-w, -h, w, h, tone(wood, 0.35), 0.8);
            for k in 0..4 {
                let y = -h + 2.0 + k as f32 * (item.size.y - 4.0) / 4.0;
                // Books, some gone and some leaning.
                let mut x = -w + 4.0;
                let mut j = 0;
                while x < w - 6.0 {
                    let s = ((item.luck * 91.0 + k as f32 * 17.3 + j as f32 * 5.7).sin() * 43758.5).fract().abs();
                    j += 1;
                    let (bw, bh) = (2.2 + 2.6 * s, 8.5 + 4.5 * (s * 7.0).fract());
                    if s > 0.2 {
                        let c = [srgb(0.4, 0.17, 0.13), srgb(0.2, 0.27, 0.24), srgb(0.44, 0.35, 0.2), srgb(0.2, 0.2, 0.28), srgb(0.5, 0.46, 0.37)][(s * 40.0) as usize % 5];
                        face(x, y, x + bw - 0.5, y + bh, tone(c, 0.8 * char), 0.0);
                    }
                    x += bw;
                }
                face(-w, y - 2.0, w, y, wood, 0.0);
            }
            face(-w, -h, -w + 3.0, h, wood, 0.0);
            face(w - 3.0, -h, w, h, wood, 0.0);
            face(-w - 1.0, h - 3.0, w + 1.0, h, lit, 0.5);
        }
        Kind::Stove => {
            if !item.free && item.angle == 0.0 {
                // The pipe goes up through the ceiling.
                face(-3.4, h, 3.4, 150.0, tone(iron, 0.8), 0.6);
                for y in [h + 34.0, h + 78.0] {
                    face(-4.4, y, 4.4, y + 3.0, iron, 0.0);
                }
            }
            for x in [-w + 3.0, w - 6.0] {
                face(x, -h, x + 3.0, -h + 7.0, iron, 0.5);
            }
            face(-w, -h + 6.0, w, h - 4.0, iron, 0.8);
            face(-w - 2.0, h - 5.0, w + 2.0, h - 1.0, tone(iron, 1.5), 0.6);
            face(-w + 4.0, -2.0, w - 4.0, 11.0, tone(iron, 0.7), 0.6);
            // Embers behind the grate, until it falls over.
            let glow = if item.angle.abs() < 0.3 { 0.75 + 0.25 * (t * 5.0 + item.luck * 30.0).sin() * (t * 7.7).sin() } else { 0.05 };
            for k in 0..4 {
                let x = -w + 6.5 + k as f32 * 4.2;
                face(x, 1.0, x + 2.2, 7.5, Vec4::new(1.5, 0.36, 0.05, 1.0) * Vec4::new(glow, glow, glow, 1.0), 0.0);
            }
            face(-w + 5.0, -h + 9.0, w - 5.0, -5.0, tone(iron, 0.8), 0.5);
        }
        Kind::Sofa => {
            let c = tone([srgb(0.3, 0.33, 0.24), srgb(0.41, 0.23, 0.17), srgb(0.36, 0.31, 0.23)][(item.luck * 2.99) as usize], char);
            face(-w + 4.0, -h + 4.0, w - 4.0, h, tone(c, 0.8), 0.8);
            for s in [-1.0f32, 1.0] {
                face((s * w).min(s * (w - 9.0)), -h + 3.0, (s * w).max(s * (w - 9.0)), 5.0, c, 0.7);
                face((s * 1.0).min(s * (w - 9.0)), -6.0, (s * 1.0).max(s * (w - 9.0)), 1.0, tone(c, 1.25), 0.6);
                face((s * (w - 7.0)).min(s * (w - 4.0)), -h, (s * (w - 7.0)).max(s * (w - 4.0)), -h + 3.0, dark, 0.0);
            }
        }
        Kind::Dresser => {
            face(-w, -h + 3.0, w, h, wood, 0.8);
            face(-w - 1.5, h - 2.5, w + 1.5, h, lit, 0.6);
            for k in 0..3 {
                let y = -h + 6.0 + k as f32 * 9.4;
                face(-w + 3.0, y, w - 3.0, y + 7.6, tone(wood, 0.82), 0.5);
                for x in [-w + 10.0, w - 12.0] {
                    face(x, y + 3.0, x + 2.4, y + 4.8, brass, 0.0);
                }
            }
            if !item.free && item.angle == 0.0 {
                // A wireless on top.
                let c = tone(srgb(0.33, 0.2, 0.12), char);
                face(-9.0, h, 11.0, h + 13.0, c, 0.6);
                face(-7.0, h + 2.0, 2.0, h + 11.0, tone(srgb(0.5, 0.42, 0.27), char), 0.0);
                face(4.5, h + 7.0, 9.0, h + 10.5, tone(srgb(0.6, 0.5, 0.25), char), 0.0);
            }
        }
        Kind::Cooker => {
            let enamel = tone(srgb(0.55, 0.54, 0.48), 0.45 + 0.4 * char);
            face(-w, -h + 3.0, w, h - 3.0, enamel, 0.8);
            face(-w - 1.0, h - 4.0, w + 1.0, h, iron, 0.6);
            face(-w + 4.0, -h + 7.0, w - 4.0, 5.0, tone(enamel, 0.75), 0.6);
            face(-w + 6.0, 3.0, w - 6.0, 4.6, iron, 0.0);
            for k in 0..4 {
                let x = -w + 5.0 + k as f32 * 6.4;
                face(x, 9.0, x + 3.0, 12.0, iron, 0.0);
            }
            if !item.free && item.angle == 0.0 {
                face(-10.0, h, 3.0, h + 8.0, tone(iron, 1.6), 0.5);
                face(3.0, h + 5.0, 10.0, h + 6.6, tone(iron, 1.2), 0.3);
            }
        }
        Kind::Clock => {
            face(-w, -h, w, h, wood, 0.7);
            face(-w + 2.0, h - 12.0, w - 2.0, h - 3.0, tone(srgb(0.68, 0.64, 0.52), char), 0.3);
            face(-0.4, h - 8.0, 0.4, h - 4.0, dark, 0.0);
            let s = if item.free || item.angle != 0.0 { 0.0 } else { (t * 3.1 + item.luck * 6.0).sin() * 2.6 };
            face(-w + 2.0, -h + 2.0, w - 2.0, -1.5, tone(wood, 0.4), 0.0);
            face(s - 1.4, -h + 3.0, s + 1.4, -h + 5.8, brass, 0.0);
        }
        Kind::Picture => {
            let gilt = tone(srgb(0.45, 0.35, 0.18), char);
            face(-w, -h, w, h, gilt, 0.6);
            let (sky, land) = ([srgb(0.42, 0.45, 0.42), srgb(0.5, 0.4, 0.28), srgb(0.3, 0.34, 0.4)][(item.luck * 2.99) as usize], srgb(0.2, 0.22, 0.14));
            face(-w + 2.5, -h + 2.5, w - 2.5, h - 2.5, tone(sky, 0.8 * char), 0.0);
            batch.quad([at(-w + 2.5, -h + 2.5), at(w - 2.5, -h + 2.5), at(w - 2.5, 2.0 - 4.0 * item.luck), at(-w + 2.5, -1.0 + 4.0 * item.luck)], [[0.5, 0.5]; 4], [tone(land, char); 4]);
        }
        Kind::Curtain => {
            let c = tone(curtain(item.luck), 0.75 * char);
            let side = if item.luck >= 0.5 { 1.0 } else { -1.0 };
            // It hangs from a rail and swells into the room when the wind comes in.
            const PARTS: usize = 7;
            let swell = (0.25 + wind.max(0.0)) * (0.7 + 0.3 * (t * 1.9 + item.pos.x).sin());
            let edge = |k: usize, u: f32| {
                let v = k as f32 / PARTS as f32;
                let wave = (v * 5.0 - t * 2.6 + item.pos.x * 0.1 + u * 1.7).sin() * 3.0 * v * (0.3 + swell);
                let tuck = 1.0 - 0.32 * (v * PI).sin();
                at((u * item.size.x * tuck - w) * -side + swell * 10.0 * v * v + wave, h - item.size.y * v * (1.0 - 0.05 * swell * v))
            };
            for k in 0..PARTS {
                for f in 0..4 {
                    let (u0, u1) = (f as f32 / 4.0, (f + 1) as f32 / 4.0);
                    let (a, b) = (tone(c, 0.55), tone(c, 1.15));
                    batch.quad([edge(k + 1, u0), edge(k + 1, u1), edge(k, u1), edge(k, u0)], [[0.5, 0.5]; 4], [a, b, b, a]);
                }
            }
            if side < 0.0 {
                let rail = |x: f32, y: f32| at(x, h + y);
                batch.quad([rail(-14.0, 0.0), rail(72.0, 0.0), rail(72.0, 2.4), rail(-14.0, 2.4)], [[0.5, 0.5]; 4], [tone(dark, 0.7), tone(dark, 0.7), dark, dark]);
            }
        }
        Kind::Board => {
            face(-w, -h, w, h, tone(wood, 0.85), 0.7);
            face(-w, h - 1.0, w, h, lit, 0.0);
        }
    }
}

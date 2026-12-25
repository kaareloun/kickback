use bevy::asset::{AssetPath, RenderAssetUsages, embedded_asset, embedded_path};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d, Material2dPlugin};
use kickback_sim::map::{Building, Map, Material, Part, Platform, Wreck, WreckKind};

use kickback_sim::collapse::Stage;

use crate::{
    Sim,
    camera::MainCamera,
    lighting::{PropMaterial, SceneLights, WritesDepth},
    weather::{Biomes, Daylight},
    z,
};

/// Grass blades stick out this far above the ground line.
const GRASS_OVERHANG: f32 = 7.0;
/// The ground continues flat this far past both map ends, so the camera never sees its edge.
const SKIRT: f32 = 2000.0;
/// UV1 values that pick a look in the shader. Ground and earth use -1; platforms use their edge distance.
const INTERIOR: f32 = -2.0;
const MEDKIT: f32 = -4.0;
/// The inner wall of a bunker is bare concrete with a firing slit.
const BUNKER: f32 = -2000.0;
/// The bottom of a crater. The shader blends from the ground's -1 to it over the columns at the rim.
const DUG: f32 = -1.25;
/// Plain dirt under a roof.
const BARE: f32 = -1.4;
/// Added to the edge distance of solids by what they are made of. Concrete adds nothing.
const WOOD: f32 = 10000.0;
pub(crate) const BRICK: f32 = 20000.0;
const STEEL: f32 = 30000.0;
/// A heap of rubble.
const HEAP: f32 = 40000.0;
/// UV.y of a brick or steel block carries how battered it is, 0 to 4, in steps of this. 5 is rubble.
pub(crate) const BATTERED: f32 = 1000.0;
/// Added when the top of a solid lies under the open sky, so snow settles on it.
const OPEN_TOP: f32 = 500.0;
/// Edge distance of an edge two blocks share: far from any edge, so no line shows between them.
const INNER: f32 = 440.0;
/// Added to the depth of a block with another one on top, past everything the shader draws near a top edge.
const BURIED: f32 = 100.0;

pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "terrain.wesl");
        app.add_plugins(Material2dPlugin::<TerrainMaterial>::default())
            .init_resource::<Wet>()
            .add_systems(Update, (rebuild_terrain, soak, feet, relief));
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct TerrainMaterial {
    /// How wet the outside surfaces are in each biome, 0..1. Then x: seconds, for running water.
    #[uniform(0)]
    wet: [Vec4; 2],
    /// Feet of the soldiers nearest the camera: x, y, x speed. Grass bends away from them.
    #[uniform(1)]
    feet: [Vec4; FEET],
    /// See `Biomes`.
    #[uniform(2)]
    biome: [Vec4; 6],
    /// The brightest lights near the camera, two per light: (x, y, radius, 0) and the colour. Last the colour of the sun.
    #[uniform(3)]
    lights: [Vec4; RELIEF_LIGHTS * 2 + 1],
}

const FEET: usize = 8;
const RELIEF_LIGHTS: usize = 4;

impl Material2d for TerrainMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(AssetPath::from_path_buf(embedded_path!("terrain.wesl")).with_source("embedded"))
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Opaque
    }
}

#[derive(Component)]
struct Terrain;

/// Meshes for what is sagging or falling, in the look of the terrain. `collapse_view` fills them each frame.
#[derive(Component)]
pub(crate) struct LooseFront;
#[derive(Component)]
pub(crate) struct LooseBack;

const MESHES: [fn(&Map) -> Mesh; 5] = [terrain_mesh, front_mesh, crate_mesh, back_mesh, stair_mesh];

fn rebuild_terrain(
    mut commands: Commands,
    sim: Res<Sim>,
    mut built: Local<Option<(u64, u32)>>,
    mut live: Local<Option<[Handle<Mesh>; 5]>>,
    (mut stale, mut turn): (Local<usize>, Local<usize>),
    old: Query<Entity, With<Terrain>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<TerrainMaterial>>,
    mut props: ResMut<Assets<PropMaterial>>,
) {
    let map = &sim.0.map;
    let key = (map.seed, map.revision);
    // A hit changes the ground, the crates and the walls of fallen houses. Writing into the meshes in place avoids
    // a frame without terrain. So the meshes stay in the main world too. One mesh a frame, or a big blast would stutter.
    if let (Some((seed, revision)), Some(live)) = (*built, live.as_ref())
        && seed == map.seed
    {
        if revision != map.revision {
            *built = Some(key);
            *stale = live.len();
        }
        if *stale > 0 {
            *stale -= 1;
            *turn = (*turn + 1) % live.len();
            if let Some(mut mesh) = meshes.get_mut(&live[*turn]) {
                *mesh = MESHES[*turn](map);
            }
        }
        return;
    }
    *built = Some(key);
    for e in &old {
        commands.entity(e).despawn();
    }
    let material = materials.add(TerrainMaterial { wet: [Vec4::ZERO; 2], feet: [Vec4::ZERO; FEET], biome: [Vec4::ZERO; 6], lights: [Vec4::ZERO; RELIEF_LIGHTS * 2 + 1] });
    let prop = props.add(PropMaterial { base: ColorMaterial::default(), extension: WritesDepth {} });
    let [ground, front, crates, back, stairs] = MESHES.map(|build| meshes.add(build(map)));
    *live = Some([ground.clone(), front.clone(), crates.clone(), back.clone(), stairs.clone()]);
    *stale = 0;
    commands.spawn((
        Terrain,
        Mesh2d(stairs),
        MeshMaterial2d(prop.clone()),
        Transform::from_xyz(0.0, 0.0, z::BACKDROPS + 1.0),
    ));
    commands.spawn((
        Terrain,
        Mesh2d(crates),
        MeshMaterial2d(prop.clone()),
        Transform::from_xyz(0.0, 0.0, z::SOLDIERS + 2.0 - 0.4),
    ));
    commands.spawn((
        Terrain,
        Mesh2d(ground),
        MeshMaterial2d(material.clone()),
        Transform::from_xyz(0.0, 0.0, z::TERRAIN),
    ));
    commands.spawn((
        Terrain,
        Mesh2d(back),
        MeshMaterial2d(material.clone()),
        Transform::from_xyz(0.0, 0.0, z::BACKDROPS),
    ));
    commands.spawn((Terrain, LooseFront, Mesh2d(meshes.add(Loose::default().mesh())), MeshMaterial2d(material.clone()), Transform::from_xyz(0.0, 0.0, z::TERRAIN + 0.2), NoFrustumCulling));
    commands.spawn((Terrain, LooseBack, Mesh2d(meshes.add(Loose::default().mesh())), MeshMaterial2d(material.clone()), Transform::from_xyz(0.0, 0.0, z::BACKDROPS + 0.3), NoFrustumCulling));
    commands.spawn((
        Terrain,
        Mesh2d(front),
        MeshMaterial2d(material),
        Transform::from_xyz(0.0, 0.0, z::SOLDIERS + 2.0 - 0.5),
    ));
}

/// How wet things outside are where the camera is, 0..1.
#[derive(Resource, Default)]
pub struct Wet(pub f32);

/// Surfaces get wet over some seconds of rain and dry slower after it, in each biome on its own. The first frame
/// starts at the current rain.
fn soak(
    time: Res<Time>,
    sim: Res<Sim>,
    biomes: Res<Biomes>,
    camera: Single<&Transform, With<MainCamera>>,
    mut soaked: Local<Option<Vec4>>,
    mut wet: ResMut<Wet>,
    mut materials: ResMut<Assets<TerrainMaterial>>,
) {
    let rain = biomes[4] * Vec4::new(1.0, 0.0, 0.0, 1.0);
    let soaked = soaked.get_or_insert(rain);
    for k in 0..4 {
        let rate = if rain[k] > soaked[k] { 0.12 } else { 0.03 };
        soaked[k] += (rain[k] - soaked[k]) * (rate * time.delta_secs()).min(1.0);
    }
    wet.0 = Vec4::from_array(kickback_sim::biome::weights(&sim.0.map, camera.translation.x)).dot(*soaked);
    for (_, m) in materials.iter_mut() {
        m.wet = [*soaked, Vec4::new(time.elapsed_secs_wrapped(), 0.0, 0.0, 0.0)];
        m.biome = biomes.0;
    }
}

/// Gives the ground and the walls the nearest lights, so bumps facing a flash catch it.
fn relief(
    lights: Res<SceneLights>,
    daylight: Res<Daylight>,
    camera: Single<&Transform, With<MainCamera>>,
    mut materials: ResMut<Assets<TerrainMaterial>>,
    mut last: Local<[Vec4; RELIEF_LIGHTS * 2 + 1]>,
) {
    let mut near = [Vec4::ZERO; RELIEF_LIGHTS * 2 + 1];
    for (slot, light) in near.chunks_mut(2).zip(lights.brightest::<RELIEF_LIGHTS>(camera.translation.truncate())) {
        let Some((pos, radius, color)) = light else { break };
        slot[0] = pos.extend(radius).extend(0.0);
        slot[1] = color.extend(0.0);
    }
    near[RELIEF_LIGHTS * 2] = daylight.sun().extend(0.0);
    if *last == near {
        return;
    }
    *last = near;
    for (_, m) in materials.iter_mut() {
        m.lights = near;
    }
}

fn feet(sim: Res<Sim>, camera: Single<&Transform, With<MainCamera>>, mut materials: ResMut<Assets<TerrainMaterial>>) {
    let center = camera.translation.truncate();
    let mut near: Vec<_> = sim.0.soldiers.iter().filter(|s| s.alive).collect();
    near.sort_by(|a, b| a.pos.distance_squared(center).total_cmp(&b.pos.distance_squared(center)));
    let mut feet = [Vec4::new(0.0, -1e6, 0.0, 0.0); FEET];
    for (f, s) in feet.iter_mut().zip(near) {
        *f = Vec4::new(s.pos.x, s.pos.y, s.vel.x, 0.0);
    }
    for (_, m) in materials.iter_mut() {
        m.feet = feet;
    }
}

/// How far a blast tears the inner wall, as a share of its crater.
const HOLE: f32 = 0.7;
/// Soot round a hole, as a share of the hole.
const SCORCH: f32 = 1.45;
/// Size of the cells a torn wall is cut into.
const CELL: f32 = 3.0;

/// Blasts on the map, for holes in inner walls.
pub(crate) fn blasts(map: &Map) -> impl Iterator<Item = (Vec2, f32)> + '_ {
    map.hits.iter().filter(|h| h.radius > 10.0).map(|h| (h.pos, h.radius * HOLE))
}

/// True when `q` is inside the ragged hole a blast at `pos` tore. `size` scales the hole, for the soot round it.
pub(crate) fn torn(q: Vec2, (pos, r): (Vec2, f32), size: f32) -> bool {
    let d = q - pos;
    let a = d.y.atan2(d.x);
    let s = pos.x * 0.013 + pos.y * 0.007;
    let edge = r * size * (1.0 + 0.2 * (a * 3.0 + s).sin() + 0.12 * (a * 7.0 + s * 2.3).sin() + 0.08 * (a * 13.0 + s * 5.1).sin() + 0.045 * (a * 29.0 + s * 3.7).sin());
    d.length() < edge
}

/// Fills the part of `min..max` that `keep` lets through. Whole cells in a row make one piece, and cells at an edge are cut
/// along it.
fn fill(min: Vec2, max: Vec2, keep: impl Fn(Vec2) -> bool, mut out: impl FnMut([Vec2; 4])) {
    let (nx, ny) = (((max.x - min.x) / CELL).ceil() as usize, ((max.y - min.y) / CELL).ceil() as usize);
    let at = |x: usize, y: usize| (min + Vec2::new(x as f32, y as f32) * CELL).min(max);
    let kept: Vec<bool> = (0..(nx + 1) * (ny + 1)).map(|k| keep(at(k % (nx + 1), k / (nx + 1)))).collect();
    let edge = |mut inside: Vec2, mut outside: Vec2| {
        for _ in 0..4 {
            let mid = (inside + outside) * 0.5;
            if keep(mid) { inside = mid } else { outside = mid }
        }
        inside
    };
    for y in 0..ny {
        let mut start = None;
        for x in 0..=nx {
            let cell = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
            let inside = cell.map(|(x, y)| x <= nx && kept[y * (nx + 1) + x]);
            if x < nx && inside == [true; 4] {
                start.get_or_insert(x);
                continue;
            }
            if let Some(s) = start.take() {
                out([at(s, y), at(x, y), at(x, y + 1), at(s, y + 1)]);
            }
            if x == nx || inside == [false; 4] {
                continue;
            }
            let mut cut = Vec::with_capacity(6);
            for k in 0..4 {
                let n = (k + 1) % 4;
                let (a, b) = (at(cell[k].0, cell[k].1), at(cell[n].0, cell[n].1));
                match (inside[k], inside[n]) {
                    (true, true) => cut.push(a),
                    (true, false) => cut.extend([a, edge(a, b)]),
                    (false, true) => cut.push(edge(b, a)),
                    (false, false) => {}
                }
            }
            for k in (1..cut.len() - 1).step_by(2) {
                out([cut[0], cut[k], cut[k + 1], cut[(k + 2).min(cut.len() - 1)]]);
            }
        }
    }
}

/// The room a spot on the back wall of a house belongs to, with a ragged line of bricks between two rooms.
fn room_behind(b: &Building, q: Vec2) -> u16 {
    let hash = |v: f32, s: f32| ((v * 12.9898 + s).sin() * 43758.547).fract().abs();
    let (lo, hi) = b.backdrop;
    let x = q.x + (hash((q.y / 12.5).floor(), lo.x) - 0.5) * 36.0;
    let y = q.y + (hash((q.x / 12.5).floor(), 3.0) - 0.5) * 24.0;
    let bay = (((x - lo.x) / (hi.x - lo.x) * b.bays as f32).max(0.0) as u16).min(b.bays as u16 - 1);
    let storey = (1..b.storeys as usize).rev().find(|&k| y >= b.levels[k]).unwrap_or(0) as u16;
    b.rooms.0 + storey * b.bays as u16 + bay
}

/// The back wall of these rooms, without the holes in it.
pub(crate) fn back_of(map: &Map, b: &Building, rooms: &[u16], out: impl FnMut([Vec2; 4])) {
    let bounds = rooms.iter().map(|&i| &map.structure.rooms[i as usize]).fold((Vec2::MAX, Vec2::MIN), |(lo, hi), r| (lo.min(r.min), hi.max(r.max)));
    let (min, max) = ((bounds.0 - 30.0).max(b.backdrop.0), (bounds.1 + 30.0).min(b.backdrop.1));
    let near: Vec<_> = blasts(map).filter(|&(pos, r)| pos.clamp(min, max).distance(pos) < r * 1.5).collect();
    fill(min, max, |q| rooms.contains(&room_behind(b, q)) && !near.iter().any(|&h| torn(q, h, 1.0)), out);
}

/// Inside walls of the houses, drawn behind soldiers. Blasts tear ragged holes in them, so a hit house shows the sky.
fn back_mesh(map: &Map) -> Mesh {
    let mut back = Quads::default();
    for &(min, max) in &map.backdrops {
        let house = map.buildings.iter().find(|b| b.backdrop.0 == min);
        let bunker = min.x > map.bases[0].1.x && max.x < map.bases[1].0.x && house.is_none();
        // uv.y carries the distance from the left wall, for the windows.
        let uv = |q: Vec2| Vec2::new(q.y - min.y, if bunker { BUNKER } else { INTERIOR } - (q.x - min.x));
        let near: Vec<_> = blasts(map).filter(|&(pos, r)| pos.clamp(min, max).distance(pos) < r * 1.5).collect();
        if let Some(b) = house {
            let all: Vec<u16> = (b.rooms.0..b.rooms.1).collect();
            let whole: Vec<u16> = all.iter().copied().filter(|&i| map.structure.rooms[i as usize].stage == Stage::Standing).collect();
            if whole.len() < all.len() {
                if !whole.is_empty() {
                    back_of(map, b, &whole, |q| back.quad(q, uv));
                }
                continue;
            }
        }
        if near.is_empty() {
            back.rect(min, max, uv);
            continue;
        }
        fill(min, max, |q| !near.iter().any(|&b| torn(q, b, 1.0)), |q| back.quad(q, uv));
    }
    let mut mesh = back.mesh();
    mesh.asset_usage = RenderAssetUsages::default();
    mesh
}

/// Heal spots, drawn in front of soldiers.
fn front_mesh(map: &Map) -> Mesh {
    let mut front = Quads::default();
    for &p in &map.heal_spots {
        let (min, max) = (p + Vec2::new(-14.0, 0.0), p + Vec2::new(14.0, 20.0));
        front.rect(min, max, |q| q - min + Vec2::new(0.0, MEDKIT * 1000.0));
    }
    let mut mesh = front.mesh();
    mesh.asset_usage = RenderAssetUsages::default();
    mesh
}

fn cover_seed(min: Vec2) -> u32 {
    (min.x.to_bits() ^ min.y.to_bits().rotate_left(7)).wrapping_mul(2654435761)
}

/// Two of three covers are walls of sandbags, the others are crates.
pub(crate) fn sandbags((min, _): (Vec2, Vec2)) -> bool {
    (cover_seed(min) >> 8) % 3 > 0
}

/// Rows of sandbags, the upper ones shorter. What a blast left of them has a torn bag on top.
fn paint_bags(min: Vec2, max: Vec2, seed: u32, quad: &mut impl FnMut([Vec2; 4], [Vec4; 4])) {
    let mut rng = fastrand::Rng::with_seed(seed as u64);
    let rows = ((max.y - min.y) / 7.6).round().max(1.0) as usize;
    let tall = (max.y - min.y) / rows as f32;
    for row in 0..rows {
        let y = min.y + row as f32 * tall;
        let inset = row as f32 * 1.6 + if row % 2 == 1 { 6.0 } else { 0.0 };
        let n = ((max.x - min.x - 2.0 * inset) / 15.0).round().max(1.0) as usize;
        let wide = (max.x - min.x - 2.0 * inset) / n as f32;
        for k in 0..n {
            let c = Vec2::new(min.x + inset + (k as f32 + 0.5) * wide, y + tall * 0.5);
            let (w, h) = (wide * 0.54, tall * (0.56 + 0.05 * rng.f32()));
            let tone = 0.8 + 0.4 * rng.f32();
            let shade = |r: f32, g: f32, b: f32| (Color::srgb(r, g, b).to_linear().to_vec4() * tone).with_w(1.0);
            let (lit, mid, dark) = (shade(0.56, 0.5, 0.38), shade(0.41, 0.36, 0.265), shade(0.17, 0.145, 0.105));
            let tilt = Vec2::from_angle((rng.f32() - 0.5) * 0.12);
            let at = |x: f32, y: f32| c + tilt.rotate(Vec2::new(x * w, y * h));
            quad([at(-0.8, -1.0), at(0.8, -1.0), at(1.0, -0.1), at(-1.0, -0.1)], [dark, dark, mid, mid]);
            quad([at(-1.0, -0.1), at(1.0, -0.1), at(0.82, 0.75), at(-0.82, 0.75)], [mid, mid, lit, lit]);
            quad([at(-0.82, 0.75), at(0.82, 0.75), at(0.5, 1.0), at(-0.5, 1.0)], [lit; 4]);
            // The tied end.
            let side = if rng.bool() { 1.0 } else { -1.0 };
            quad([at(side * 0.84, -0.45), at(side * 1.02, -0.4), at(side * 1.02, 0.35), at(side * 0.84, 0.45)], [dark, mid, mid, dark]);
        }
    }
}

/// Cover: walls of sandbags, wooden crates and olive ammo crates, painted with vertex colours. Then the wrecks and
/// the barbed wire.
fn crate_mesh(map: &Map) -> Mesh {
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut col: Vec<[f32; 4]> = Vec::new();
    let mut quad = |p: [Vec2; 4], c: [Vec4; 4]| {
        for i in [0, 1, 2, 0, 2, 3] {
            pos.push(p[i].extend(0.0).to_array());
            col.push(c[i].to_array());
        }
    };
    for &(min, max) in &map.covers {
        let seed = cover_seed(min);
        if sandbags((min, max)) {
            paint_bags(min, max, seed, &mut quad);
        } else {
            paint_crate(min, max, seed & 1 == 0, seed, &mut quad);
        }
        // Snow settles on what stands still in the winter land.
        let snow = kickback_sim::biome::weights(map, (min.x + max.x) * 0.5)[kickback_sim::biome::Biome::Winter as usize];
        if snow > 0.4 {
            let inset = if sandbags((min, max)) { 9.0 } else { 0.0 };
            paint_snow(min.x + inset, max.x - inset, max.y, seed, &mut quad);
        }
    }
    for w in &map.wrecks {
        paint_wreck(w, &mut quad);
    }
    for &(min, max) in &map.wires {
        paint_wire(min, max, &mut quad);
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col);
    mesh.asset_usage = RenderAssetUsages::default();
    mesh
}

/// A cap of snow on a flat top, thick in the middle, with a ragged lip that hangs over the front.
fn paint_snow(x0: f32, x1: f32, top: f32, seed: u32, quad: &mut impl FnMut([Vec2; 4], [Vec4; 4])) {
    let (lit, shade) = (Color::srgb(0.88, 0.91, 0.96).to_linear().to_vec4(), Color::srgb(0.58, 0.65, 0.78).to_linear().to_vec4());
    let bump = |k: usize| ((seed % 97) as f32 + k as f32 * 2.7).sin() * 0.5 + 0.5;
    let n = 9;
    let edge = |k: usize| {
        let u = k as f32 / n as f32;
        let round = (1.0 - (u * 2.0 - 1.0).abs().powi(4)).max(0.0);
        let x = x0 - 2.5 + (x1 - x0 + 5.0) * u;
        (Vec2::new(x, top - 1.5 - 4.5 * bump(k + 5) * round), Vec2::new(x, top + round * (3.5 + 3.0 * bump(k))))
    };
    for k in 0..n {
        let ((a, b), (c, d)) = (edge(k), edge(k + 1));
        quad([a, c, d, b], [shade, shade, lit, lit]);
    }
}

/// One crate with a frame, boards, a brace or stencils, metal fittings, wear and a contact shadow.
/// The FOB supply crates use it too, so they match the cover crates.
pub(crate) fn paint_crate(min: Vec2, max: Vec2, ammo: bool, seed: u32, quad: &mut impl FnMut([Vec2; 4], [Vec4; 4])) {
    let mut rng = fastrand::Rng::with_seed(seed as u64);
    let rect = |min: Vec2, max: Vec2, bottom: Vec4, top: Vec4| ([min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)], [bottom, bottom, top, top]);
    let srgb = |r: f32, g: f32, b: f32| Color::srgb(r, g, b).to_linear().to_vec4();
    let size = max - min;
    let (body, frame, line) = if ammo {
        (srgb(0.27, 0.29, 0.18), srgb(0.19, 0.2, 0.13), srgb(0.15, 0.16, 0.1))
    } else {
        (srgb(0.46, 0.33, 0.2), srgb(0.3, 0.2, 0.12), srgb(0.22, 0.15, 0.09))
    };
    let shade = |c: Vec4, k: f32| (c.truncate() * k).extend(1.0);
    let (p, c) = rect(min + Vec2::new(-5.0, -2.0), Vec2::new(max.x + 5.0, min.y + 3.0), Vec4::new(0.0, 0.0, 0.0, 0.45), Vec4::new(0.0, 0.0, 0.0, 0.0));
    quad(p, c);
    let (p, c) = rect(min, max, shade(frame, 0.8), shade(frame, 1.15));
    quad(p, c);
    let inner = (min + Vec2::splat(4.0), max - Vec2::splat(4.0));
    let (p, c) = rect(inner.0, inner.1, shade(body, 0.78), shade(body, 1.12));
    quad(p, c);
    // Boards, each a touch different.
    let boards = ((inner.1.y - inner.0.y) / 8.0).round().max(2.0) as usize;
    let h = (inner.1.y - inner.0.y) / boards as f32;
    for b in 0..boards {
        let y = inner.0.y + b as f32 * h;
        let k = 0.9 + rng.f32() * 0.2;
        let (p, c) = rect(Vec2::new(inner.0.x, y), Vec2::new(inner.1.x, y + h), shade(body, 0.8 * k), shade(body, 1.05 * k));
        quad(p, c);
        let (p, c) = rect(Vec2::new(inner.0.x, y + h - 1.0), Vec2::new(inner.1.x, y + h), line, line);
        quad(p, c);
    }
    if ammo {
        // Stencil blocks and two latches.
        let c = (inner.0 + inner.1) * 0.5;
        let paint = srgb(0.78, 0.7, 0.35) * Vec4::new(1.0, 1.0, 1.0, 0.0) + Vec4::new(0.0, 0.0, 0.0, 0.75);
        for i in 0..5 {
            let x = c.x - 14.0 + i as f32 * 6.0;
            let (p, c) = rect(Vec2::new(x, c.y + 1.0), Vec2::new(x + 4.0, c.y + 5.0), paint, paint);
            quad(p, c);
        }
        let (p, c) = rect(Vec2::new(c.x - 14.0, c.y - 4.0), Vec2::new(c.x + 14.0, c.y - 2.5), paint, paint);
        quad(p, c);
        for x in [inner.0.x + 6.0, inner.1.x - 12.0] {
            let (p, c) = rect(Vec2::new(x, max.y - 9.0), Vec2::new(x + 6.0, max.y - 2.0), srgb(0.2, 0.2, 0.2), srgb(0.42, 0.42, 0.4));
            quad(p, c);
        }
    } else {
        // A diagonal brace across the boards.
        let (a, b) = (inner.0, inner.1);
        let w = 3.5;
        let brace = [Vec2::new(a.x, a.y), Vec2::new(a.x + w * 1.6, a.y), Vec2::new(b.x, b.y - w * 0.0), Vec2::new(b.x - w * 1.6, b.y)];
        quad(brace, [shade(frame, 0.9), shade(frame, 0.9), shade(frame, 1.2), shade(frame, 1.2)]);
    }
    // Metal corner fittings with a lit top edge.
    for (cx, cy) in [(min.x, min.y), (max.x - 6.0, min.y), (min.x, max.y - 6.0), (max.x - 6.0, max.y - 6.0)] {
        let (p, c) = rect(Vec2::new(cx, cy), Vec2::new(cx + 6.0, cy + 6.0), srgb(0.16, 0.16, 0.16), srgb(0.36, 0.36, 0.34));
        quad(p, c);
        let (p, c) = rect(Vec2::new(cx + 2.4, cy + 2.4), Vec2::new(cx + 3.6, cy + 3.6), srgb(0.5, 0.5, 0.48), srgb(0.5, 0.5, 0.48));
        quad(p, c);
    }
    let (p, c) = rect(Vec2::new(min.x, max.y - 1.0), max, shade(frame, 1.6), shade(frame, 1.6));
    quad(p, c);
    // Scuffs.
    for _ in 0..(size.x / 14.0) as usize {
        let p = Vec2::new(rng.f32() * (size.x - 12.0), rng.f32() * (size.y - 6.0)) + min + Vec2::splat(4.0);
        let scuff = shade(body, 1.35).with_w(0.5);
        let (p, c) = rect(p, p + Vec2::new(3.0 + rng.f32() * 7.0, 0.8), scuff, scuff);
        quad(p, c);
    }
}

/// A line `w` wide from `a` to `b`.
pub(crate) fn stroke(a: Vec2, b: Vec2, w: f32) -> [Vec2; 4] {
    let side = (b - a).perp().normalize_or_zero() * w * 0.5;
    [a - side, b - side, b + side, a + side]
}

/// A burnt-out vehicle, rusty with soot over the openings.
fn paint_wreck(w: &Wreck, quad: &mut impl FnMut([Vec2; 4], [Vec4; 4])) {
    let srgb = |r: f32, g: f32, b: f32| Color::srgb(r, g, b).to_linear().to_vec4();
    let mut rng = fastrand::Rng::with_seed(w.foot.x.to_bits() as u64);
    let long = w.kind.size().x;
    let at = |x: f32, y: f32| w.foot + Vec2::new(if w.facing > 0.0 { x } else { long - x }, y);
    // Four corners as pairs from the lower to the upper edge, each edge with its own colour.
    let mut plate = |low: [(f32, f32); 2], high: [(f32, f32); 2], a: Vec4, b: Vec4| {
        quad([at(low[0].0, low[0].1), at(low[1].0, low[1].1), at(high[1].0, high[1].1), at(high[0].0, high[0].1)], [a, a, b, b]);
    };
    let (black, rubber, rim) = (srgb(0.035, 0.03, 0.03), srgb(0.07, 0.065, 0.065), srgb(0.2, 0.17, 0.15));
    let disc = |plate: &mut dyn FnMut([(f32, f32); 2], [(f32, f32); 2], Vec4, Vec4), x: f32, y: f32, r: f32, c: Vec4| {
        for k in 0..8 {
            let (a, b) = ((k as f32 / 8.0 * 2.0 - 1.0) * r, ((k + 1) as f32 / 8.0 * 2.0 - 1.0) * r);
            let h = |d: f32| (r * r - d * d).max(0.0).sqrt();
            plate([(x + a, y - h(a)), (x + b, y - h(b))], [(x + a, y + h(a)), (x + b, y + h(b))], c * Vec4::new(0.7, 0.7, 0.7, 1.0), c);
        }
    };
    plate([(-8.0, -3.0), (long + 8.0, -3.0)], [(-2.0, 5.0), (long + 2.0, 5.0)], Vec4::new(0.0, 0.0, 0.0, 0.5), Vec4::ZERO);
    match w.kind {
        WreckKind::Car => {
            let (low, high, edge) = (srgb(0.1, 0.075, 0.065), srgb(0.21, 0.155, 0.13), srgb(0.38, 0.28, 0.22));
            // Body from the tail to the nose, charred round the cabin and rusty at both ends. Then the cabin with
            // its empty windows.
            let rust = srgb(0.36, 0.2, 0.125);
            let top = |x: f32| if x < 28.0 { 25.0 + (x - 2.0) / 13.0 } else { 27.0 - (x - 80.0).max(0.0) / 6.0 };
            for k in 0..18 {
                let (a, b) = (2.0 + k as f32 * 6.0, 8.0 + k as f32 * 6.0);
                let far = (((a - 50.0).abs() - 16.0) / 40.0 + rng.f32() * 0.5 - 0.25).clamp(0.0, 1.0);
                plate([(a, 6.0), (b, 6.0)], [(a, top(a)), (b, top(b))], low, high.lerp(rust, far));
                plate([(a, top(a) - 1.3), (b, top(b) - 1.3)], [(a, top(a)), (b, top(b))], edge, edge);
            }
            plate([(14.0, 27.0), (80.0, 27.0)], [(28.0, 40.0), (66.0, 40.0)], low, high);
            plate([(19.0, 27.5), (44.0, 27.5)], [(30.0, 37.5), (44.0, 37.5)], black, black);
            plate([(48.0, 27.5), (75.0, 27.5)], [(48.0, 37.5), (65.0, 37.5)], black, black);
            plate([(28.0, 39.0), (66.0, 39.0)], [(28.0, 40.5), (66.0, 40.5)], edge, edge);
            for x in [46.0, 74.0, 22.0] {
                plate([(x, 8.0), (x + 1.0, 8.0)], [(x, 27.0), (x + 1.0, 27.0)], black, black);
            }
            // The hood hangs open.
            plate([(80.0, 27.0), (83.0, 27.0)], [(98.0, 41.0), (101.0, 40.0)], low, edge);
            // The tyres burnt away, so it sits on its rims.
            for x in [22.0, 90.0] {
                disc(&mut plate, x, 9.0, 11.5, black);
                disc(&mut plate, x, 4.0, 6.5, rim);
                disc(&mut plate, x, 4.0, 4.6, rubber);
                disc(&mut plate, x, 4.0, 1.8, rim);
            }
        }
        WreckKind::Tank => {
            let (low, high, edge) = (srgb(0.13, 0.12, 0.09), srgb(0.29, 0.26, 0.18), srgb(0.45, 0.4, 0.29));
            // Track, sprockets and road wheels.
            plate([(16.0, -2.0), (144.0, -2.0)], [(1.0, 12.0), (159.0, 12.0)], rubber, rubber);
            plate([(1.0, 12.0), (159.0, 12.0)], [(12.0, 24.0), (150.0, 24.0)], rubber, black);
            for (k, x) in [14.0, 38.0, 61.0, 84.0, 107.0, 130.0, 147.0].into_iter().enumerate() {
                let (y, r) = if k == 0 || k == 6 { (13.0, 8.0) } else { (9.0, 10.0) };
                disc(&mut plate, x, y, r, rim);
                disc(&mut plate, x, y, r * 0.55, rubber);
                disc(&mut plate, x, y, r * 0.25, rim);
            }
            for k in 0..26 {
                let x = 8.0 + k as f32 * 5.6;
                plate([(x, -3.0), (x + 3.0, -3.0)], [(x, -1.0), (x + 3.0, -1.0)], black, black);
            }
            // Hull with a sloped nose, side skirt and a torn fender.
            plate([(4.0, 22.0), (156.0, 22.0)], [(8.0, 40.0), (138.0, 40.0)], low, high);
            plate([(2.0, 20.0), (120.0, 20.0)], [(2.0, 25.0), (124.0, 25.0)], low, edge);
            plate([(8.0, 38.6), (138.0, 38.6)], [(8.0, 40.0), (138.0, 40.0)], edge, edge);
            for x in [34.0, 70.0, 104.0] {
                plate([(x, 26.0), (x + 1.2, 26.0)], [(x, 39.0), (x + 1.2, 39.0)], black, black);
            }
            // The gun hangs down, the hatch stands open.
            plate([(98.0, 45.0), (176.0, 39.0)], [(98.0, 52.0), (176.0, 43.5)], low, high);
            plate([(166.0, 38.0), (182.0, 36.8)], [(166.0, 46.0), (182.0, 44.8)], low, high);
            plate([(40.0, 40.0), (108.0, 40.0)], [(48.0, 62.0), (96.0, 64.0)], low, high);
            plate([(94.0, 42.0), (106.0, 42.0)], [(92.0, 58.0), (101.0, 56.0)], low, edge);
            plate([(48.0, 61.0), (96.0, 62.6)], [(48.0, 62.4), (96.0, 64.0)], edge, edge);
            plate([(58.0, 62.0), (61.0, 62.0)], [(48.0, 78.0), (51.0, 79.0)], low, edge);
            plate([(60.0, 60.0), (80.0, 60.5)], [(62.0, 64.0), (78.0, 64.5)], black, black);
        }
    }
    // Rust and soot streaks.
    let top = if w.kind == WreckKind::Tank { 38.0 } else { 25.0 };
    for _ in 0..14 {
        let (x, len, wide) = (8.0 + rng.f32() * (long - 26.0), 5.0 + rng.f32() * 12.0, 1.5 + rng.f32() * 5.0);
        let c = if rng.bool() { srgb(0.4, 0.17, 0.07).with_w(0.45) } else { black.with_w(0.6) };
        plate([(x, top - len), (x + wide, top - len)], [(x, top), (x + wide, top)], c.with_w(0.0), c);
    }
}

/// A belt of coiled barbed wire on crossed pickets.
fn paint_wire(min: Vec2, max: Vec2, quad: &mut impl FnMut([Vec2; 4], [Vec4; 4])) {
    let srgb = |r: f32, g: f32, b: f32| Color::srgb(r, g, b).to_linear().to_vec4();
    let (wood, steel, glint) = (srgb(0.17, 0.12, 0.08), srgb(0.16, 0.15, 0.15), srgb(0.42, 0.4, 0.38));
    for k in 0..4 {
        let x = min.x + 8.0 + k as f32 / 3.0 * (max.x - min.x - 16.0);
        for side in [-1.0, 1.0] {
            quad(stroke(Vec2::new(x - side * 9.0, min.y - 4.0), Vec2::new(x + side * 7.0, max.y + 5.0), 3.0), [wood; 4]);
        }
    }
    let coils = ((max.x - min.x) / 9.0) as i32;
    for c in 0..coils {
        let center = Vec2::new(min.x + (c as f32 + 0.5) * 9.0, min.y + 11.0 + (c as f32 * 2.4).sin() * 1.5);
        let r = Vec2::new(8.0, 11.0 + (c as f32 * 1.7).sin());
        let p = |k: i32| center + Vec2::from_angle(k as f32 / 12.0 * std::f32::consts::TAU) * r + Vec2::X * k as f32 * 0.6;
        for k in 0..12 {
            quad(stroke(p(k), p(k + 1), 1.1), [if k < 6 { glint } else { steel }; 4]);
            if (k + c) % 3 == 0 {
                quad(stroke(p(k) - Vec2::new(2.2, 2.0), p(k) + Vec2::new(2.2, 2.0), 0.9), [glint; 4]);
            }
        }
    }
}

/// Piers, girders and the railing of the broken bridges.
fn paint_bridge((min, max): (Vec2, Vec2), quad: &mut impl FnMut([Vec2; 4], Vec4)) {
    let srgb = |r: f32, g: f32, b: f32| Color::srgb(r, g, b).to_linear().to_vec4();
    let (pier, lit, steel, rail) = (srgb(0.15, 0.145, 0.14), srgb(0.22, 0.21, 0.2), srgb(0.1, 0.085, 0.08), srgb(0.15, 0.13, 0.125));
    let mid = (min.x + max.x) * 0.5;
    for (end, side) in [(min.x, -1.0), (max.x, 1.0)] {
        let edge = mid + side * 190.0;
        let (a, b) = (end.min(edge), end.max(edge));
        for x in [edge + side * 26.0, edge + side * 180.0] {
            let block = |w: f32, y0: f32, y1: f32| [Vec2::new(x - w, y0), Vec2::new(x + w, y0), Vec2::new(x + w, y1), Vec2::new(x - w, y1)];
            quad(block(17.0, min.y - 140.0, min.y), pier);
            quad(block(3.0, min.y - 140.0, min.y), lit);
            quad(block(25.0, min.y - 12.0, min.y), lit);
        }
        // A steel truss over the deck.
        let panels = ((b - a) / 62.0).round().max(1.0);
        let p = |k: f32, up: f32| Vec2::new(a + (b - a) * k / panels, max.y + up);
        quad(stroke(p(0.0, 92.0), p(panels, 92.0), 6.0), steel);
        for k in 0..panels as i32 {
            let k = k as f32;
            quad(stroke(p(k, 0.0), p(k, 92.0), 4.0), steel);
            let (lo, hi) = if k as i32 % 2 == 0 { (0.0, 92.0) } else { (92.0, 0.0) };
            quad(stroke(p(k, lo), p(k + 1.0, hi), 3.0), steel);
        }
        quad(stroke(p(panels, 0.0), p(panels, 92.0), 4.0), steel);
        quad(stroke(p(0.0, 30.0), p(panels, 30.0), 2.4), rail);
        // Bent bars where it broke off.
        for (dy, len) in [(92.0, 34.0), (30.0, 22.0), (-8.0, 26.0)] {
            quad(stroke(Vec2::new(edge, max.y + dy), Vec2::new(edge - side * len, max.y + dy - len * 0.7), 2.6), steel);
        }
    }
}

/// Bridge trusses, soot round the holes in the inner walls, then steel stairs on the back wall: a stringer, open treads, and a
/// handrail on posts. Drawn behind the soldiers and the floors, like the wall they stand against.
fn stair_mesh(map: &Map) -> Mesh {
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut col: Vec<[f32; 4]> = Vec::new();
    let srgb = |r: f32, g: f32, b: f32| Color::srgb(r, g, b).to_linear().to_vec4();
    let mut quad = |q: [Vec2; 4], c: Vec4| {
        for i in [0, 1, 2, 0, 2, 3] {
            pos.push(q[i].extend(0.0).to_array());
            col.push(c.to_array());
        }
    };
    for &bridge in &map.bridges {
        paint_bridge(bridge, &mut quad);
    }
    let (stringer, tread, edge, rail) = (srgb(0.1, 0.1, 0.11), srgb(0.19, 0.19, 0.2), srgb(0.38, 0.38, 0.39), srgb(0.13, 0.13, 0.14));
    let band = |a: Vec2, b: Vec2, lo: f32, hi: f32| [a + Vec2::Y * lo, b + Vec2::Y * lo, b + Vec2::Y * hi, a + Vec2::Y * hi];
    let rect = |min: Vec2, max: Vec2| [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
    for &(min, max) in &map.backdrops {
        let near: Vec<_> = blasts(map).filter(|&(pos, r)| pos.clamp(min, max).distance(pos) < r * SCORCH * 1.5).collect();
        // Two rings, so the soot is darkest at the torn edge.
        for size in [SCORCH, 1.0 + (SCORCH - 1.0) * 0.4] {
            let soot = |q: Vec2| near.iter().any(|&b| torn(q, b, size)) && !near.iter().any(|&b| torn(q, b, 1.0)) && map.roofed(q);
            fill(min, max, soot, |q| quad(q, Vec4::new(0.0, 0.0, 0.0, 0.45)));
        }
    }
    for st in &map.stairs {
        let (foot, top) = (st.foot, st.top);
        quad(band(foot, top, -13.0, -1.0), stringer);
        let steps = ((top.y - foot.y) / 20.0).round().max(1.0);
        let run = (top.x - foot.x) / steps;
        for i in 1..=steps as usize {
            let nose = foot + (top - foot) * (i as f32 / steps);
            let back = nose.x - run;
            let (x0, x1) = (back.min(nose.x) - 3.0, back.max(nose.x) + 3.0);
            quad(rect(Vec2::new(x0, nose.y - 6.0), Vec2::new(x1, nose.y)), tread);
            quad(rect(Vec2::new(x0, nose.y - 1.5), Vec2::new(x1, nose.y)), edge);
        }
        // The rail follows the steps at hand height, with a post at each end and in the middle.
        quad(band(foot, top, 34.0, 37.5), rail);
        for p in [foot, (foot + top) * 0.5, top] {
            quad(rect(Vec2::new(p.x - 1.5, p.y - 2.0), Vec2::new(p.x + 1.5, p.y + 37.0)), rail);
        }
    }
    // Ladders, seen a little from the side: two rails, a rung for every step of the climb, and brackets into the wall.
    for l in &map.ladders {
        let (near, far) = (l.foot.x + l.wall * 3.2, l.foot.x + l.wall * 8.2);
        let top = l.top + 10.0;
        let bar = |x: f32, w: f32, lo: f32, hi: f32| rect(Vec2::new(x - w, lo), Vec2::new(x + w, hi));
        for i in 0..((top - l.foot.y - 40.0) / 78.0).ceil() as usize {
            let (y, wall) = (l.foot.y + 40.0 + i as f32 * 78.0, far + l.wall * 5.0);
            quad(rect(Vec2::new(far.min(wall), y - 1.1), Vec2::new(far.max(wall), y + 1.1)), rail);
        }
        quad(bar(far, 1.0, l.foot.y - 6.0, top - 2.0), rail);
        for i in 0..((top - l.foot.y - 17.5) / 14.0).ceil() as usize {
            let y = l.foot.y + 13.5 + i as f32 * 14.0;
            quad([Vec2::new(near, y - 1.0), Vec2::new(far, y + 0.4), Vec2::new(far, y + 2.0), Vec2::new(near, y + 0.8)], tread);
            quad([Vec2::new(near, y + 0.2), Vec2::new(far, y + 1.4), Vec2::new(far, y + 2.0), Vec2::new(near, y + 0.8)], edge);
        }
        quad(bar(near, 1.3, l.foot.y - 6.0, top), stringer);
        quad(bar(near - l.wall * 0.8, 0.4, l.foot.y - 6.0, top), edge);
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col);
    mesh.asset_usage = RenderAssetUsages::default();
    mesh
}

/// Rectangles with a UV per corner.
#[derive(Default)]
struct Quads {
    pos: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
}

impl Quads {
    fn rect(&mut self, min: Vec2, max: Vec2, uv: impl Fn(Vec2) -> Vec2) {
        self.quad([min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)], uv);
    }

    fn quad(&mut self, [a, b, c, d]: [Vec2; 4], uv: impl Fn(Vec2) -> Vec2) {
        for q in [a, b, c, a, c, d] {
            self.pos.push([q.x, q.y, 0.0]);
            self.uv.push(uv(q).into());
        }
    }

    fn mesh(self) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uv)
    }
}

fn material_tag(m: Material) -> f32 {
    match m {
        Material::Wood => WOOD,
        Material::Brick => BRICK,
        Material::Metal => STEEL,
        Material::Rubble => HEAP,
        Material::Earth | Material::Concrete => 0.0,
    }
}

pub(crate) fn block_tag(p: &Platform) -> f32 {
    let level = match p.material {
        _ if p.broken => 4.0,
        m if p.hp.is_finite() => ((1.0 - p.hp / m.hp()) * 4.0).ceil().clamp(0.0, 3.0),
        _ => 0.0,
    };
    material_tag(p.material) + level * BATTERED
}

/// Triangles of a convex block with their UVs. `inner` says which edges it shares with the next block.
fn fan(pts: &[Vec2], tag: f32, sunk: f32, inner: impl Fn(Vec2, Vec2) -> bool, mut corner: impl FnMut(Vec2, Vec2)) {
    let n = pts.len();
    let center = pts.iter().copied().sum::<Vec2>() / n as f32;
    let top_y = pts.iter().fold(f32::MIN, |m, p| m.max(p.y));
    // Height of the upward-facing edges at x. Exact for flat or sloped tops of convex shapes.
    let top_at = |x: f32| {
        (0..n)
            .filter_map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
                // Counter-clockwise: an edge that runs right to left faces up.
                (b.x < a.x && x >= lo - 0.01 && x <= hi + 0.01).then(|| a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x))
            })
            .fold(f32::MIN, f32::max)
    };
    let depth = |q: Vec2| {
        let t = top_at(q.x);
        (if t == f32::MIN { top_y } else { t }) - q.y + sunk
    };
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let edge_normal = (b - a).perp().normalize_or_zero();
        let to_edge = (center - a).dot(edge_normal).abs().min(INNER);
        let (at_edge, to_edge) = if inner(a, b) { (INNER, INNER) } else { (0.0, to_edge) };
        // The center vertex is not shared, so each fan triangle holds the exact distance to its own edge.
        for (q, e) in [(center, to_edge), (a, at_edge), (b, at_edge)] {
            corner(q, Vec2::new(depth(q), tag + e));
        }
    }
}

/// Triangles for the terrain shader that are not where they were built. The shader paints each spot as it looked there.
#[derive(Default)]
pub(crate) struct Loose {
    pos: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    /// Where it was built, and how bright it is.
    rest: Vec<[f32; 4]>,
}

impl Loose {
    /// `inner` says which edges it shares with the next block, `place` moves a spot from where it was built to where it is now.
    pub fn block(&mut self, points: &[Vec2], tag: f32, bright: f32, inner: impl Fn(Vec2, Vec2) -> bool, place: impl Fn(Vec2) -> Vec2) {
        fan(points, tag, BURIED, inner, |q, uv| self.corner(q, uv, place(q), bright));
    }

    /// A piece of the back wall of the house whose lower left corner is `house`.
    pub fn wall(&mut self, points: &[Vec2], house: Vec2, place: impl Fn(Vec2) -> Vec2) {
        for k in 1..points.len() - 1 {
            for q in [points[0], points[k], points[k + 1]] {
                self.corner(q, Vec2::new(q.y - house.y, INTERIOR - (q.x - house.x)), place(q), 1.0);
            }
        }
    }

    fn corner(&mut self, rest: Vec2, uv: Vec2, at: Vec2, bright: f32) {
        self.pos.push([at.x, at.y, 0.0]);
        self.uv.push(uv.into());
        self.rest.push([rest.x, rest.y, bright, 1.0]);
    }

    pub fn mesh(mut self) -> Mesh {
        if self.pos.is_empty() {
            // Empty buffers are invalid on some backends, so keep one invisible triangle.
            (self.pos, self.uv, self.rest) = (vec![[0.0; 3]; 3], vec![[0.0; 2]; 3], vec![[0.0; 4]; 3]);
        }
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uv)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.rest)
    }
}

/// UV0 is (depth below the top surface, distance to the nearest edge). The ground has no side
/// edges, so it gets -1, `DUG` or `BARE` there, which also tells the shader it is ground and not a platform.
fn terrain_mesh(map: &Map) -> Mesh {
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let tri_corner = |pos: &mut Vec<[f32; 3]>, uvs: &mut Vec<[f32; 2]>, q: Vec2, uv: Vec2| {
        pos.push([q.x, q.y, 0.0]);
        uvs.push(uv.into());
    };

    let last = map.ground.len() - 1;
    let mut columns = vec![(-SKIRT, map.ground[0])];
    columns.extend(map.ground.iter().enumerate().map(|(i, &h)| (i as f32 * map.ground_step, h)));
    columns.push((last as f32 * map.ground_step + SKIRT, map.ground[last]));
    let bottom = map.ground_bottom;
    let covered = |x: f32| map.bases.iter().any(|(min, max)| x >= min.x && x <= max.x);
    let mut column = |ends: [(Vec2, f32); 2], bottom: f32| {
        // No grass grows under a roof or in a crater.
        let [(top0, bot0), (top1, bot1)] = ends.map(|(p, kind)| {
            let lift = if kind == -1.0 { GRASS_OVERHANG } else { 0.0 };
            ((p + Vec2::Y * lift, Vec2::new(-lift, kind)), (Vec2::new(p.x, bottom), Vec2::new(p.y - bottom, kind)))
        });
        for (q, uv) in [top0, bot0, bot1, top0, bot1, top1] {
            tri_corner(&mut pos, &mut uvs, q, uv);
        }
    };
    let blasts: Vec<_> = map.hits.iter().filter(|h| h.radius > 10.0).collect();
    let dug = |p: Vec2| if blasts.iter().any(|h| p.distance(h.pos) < h.radius + 2.0) { DUG } else { -1.0 };
    for w in columns.windows(2) {
        let ((x0, h0), (x1, h1)) = (w[0], w[1]);
        let roofed = covered((x0 + x1) * 0.5);
        column([Vec2::new(x0, h0), Vec2::new(x1, h1)].map(|p| (p, if roofed { BARE } else { dug(p) })), bottom);
    }

    // Blocks of one wall share their edges, so the wall reads as one piece. The other direction of an edge is its key.
    let key = |a: Vec2, b: Vec2| [a.x, a.y, b.x, b.y].map(f32::to_bits);
    let edges = |p: &[Vec2]| (0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()])).collect::<Vec<_>>();
    let shared: std::collections::HashSet<[u32; 4]> = map.platforms.iter().flat_map(|p| edges(&p.points)).map(|(a, b)| key(b, a)).collect();
    let boxes: Vec<(Vec2, Vec2)> = map.platforms.iter().map(|p| p.points.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), &q| (lo.min(q), hi.max(q)))).collect();

    // Wrecks are the only steel that never breaks. They have their own paint, and so do fallen trees. Rooms that sag are drawn with the loose pieces.
    let sagging = |p: &Platform| matches!(p.part, Part::Room(i) if map.structure.rooms[i as usize].stage != Stage::Standing);
    let painted = |p: &Platform| matches!(p.part, Part::Wreck(_) | Part::Tree(_) | Part::Works);
    let whole = |a: Vec2, b: Vec2| shared.contains(&key(a, b));
    for (p, &(lo, hi)) in map.platforms.iter().zip(&boxes).filter(|(p, _)| !painted(p) && !sagging(p)) {
        let over = |t: f32| Vec2::new(lo.x + (hi.x - lo.x) * t, hi.y + 2.0);
        let buried = boxes.iter().any(|&(lo, hi)| over(0.5).cmpge(lo).all() && over(0.5).cmple(hi).all());
        let sunk = if buried { BURIED } else { 0.0 };
        if p.material == Material::Earth {
            // Earth heaped on a dugout roof is shaded like the ground, with its own grass or snow on top.
            fan(&p.points, 0.0, sunk, |_, _| true, |q, uv| tri_corner(&mut pos, &mut uvs, q, Vec2::new(uv.x, -1.0)));
            let lift = Vec2::Y * GRASS_OVERHANG;
            for (a, b) in edges(&p.points).into_iter().filter(|(a, b)| b.x < a.x) {
                for (q, d) in [(a, 0.0), (a + lift, -GRASS_OVERHANG), (b + lift, -GRASS_OVERHANG), (a, 0.0), (b + lift, -GRASS_OVERHANG), (b, 0.0)] {
                    tri_corner(&mut pos, &mut uvs, q, Vec2::new(d, -1.0));
                }
            }
            continue;
        }
        let open = !buried && [0.1, 0.3, 0.5, 0.7, 0.9].iter().all(|&t| map.raycast(over(t), over(t) + Vec2::Y * 3000.0).is_none());
        let tag = block_tag(p) + if open { OPEN_TOP } else { 0.0 };
        fan(&p.points, tag, sunk, whole, |q, uv| tri_corner(&mut pos, &mut uvs, q, uv));
    }
    let mut poly = |pts: &[Vec2], tag: f32| fan(pts, tag, 0.0, |_, _| false, |q, uv| tri_corner(&mut pos, &mut uvs, q, uv));
    // Slabs, bricks and beams stick out of a heap. They belong to its column, so they stay put while it grows.
    for p in map.platforms.iter().filter(|p| p.part == Part::Rubble) {
        let (a, b) = (p.points[3], p.points[2]);
        let deep = (a.y - p.points[0].y).max(b.y - p.points[1].y) - 10.0;
        let mut rng = fastrand::Rng::with_seed(a.x.to_bits() as u64 ^ (a.y * 0.01) as u64);
        for _ in 0..if deep > 12.0 { 2 + rng.usize(..2) } else { 1 } {
            let at = a.lerp(b, rng.f32());
            let (size, tag, turn, sink) = match rng.f32() {
                r if r < 0.12 && deep > 16.0 => (Vec2::new(46.0 + 40.0 * rng.f32(), 6.0), WOOD, 1.1, 0.0),
                r if r < 0.3 => (Vec2::new(24.0 + 18.0 * rng.f32(), 9.0 + 4.0 * rng.f32()), 5.0 * BATTERED, 0.9, 1.0),
                r if r < 0.42 => (Vec2::new(19.0 + 12.0 * rng.f32(), 14.0 + 8.0 * rng.f32()), BRICK, 1.3, 3.0),
                _ => (Vec2::new(11.0, 6.0) * (0.8 + 0.4 * rng.f32()), BRICK + 5.0 * BATTERED, 2.0, 0.0),
            };
            let rot = Vec2::from_angle((b - a).to_angle() + (rng.f32() - 0.5) * turn);
            let corners = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -0.9), Vec2::new(0.8, 1.0), Vec2::new(-1.0, 0.8)].map(|c| at - Vec2::Y * sink + rot.rotate(c * size * 0.5));
            poly(&corners, tag);
        }
    }
    // Rubble that lands on the same spot piles up, so a fallen house leaves a heap. Same order on every client.
    let mut heap: std::collections::HashMap<i32, f32> = std::collections::HashMap::new();
    for r in &map.rubble {
        let ground = map.raycast(r.pos + Vec2::Y * 4.0, r.pos - Vec2::Y * 3000.0).map_or(r.pos.y, |h| h.point.y);
        let mut seed = r.pos.x.to_bits() ^ r.pos.y.to_bits().rotate_left(13);
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let half = r.width * 0.55;
        // A low mound: chunks sit higher in the middle than at the sides.
        for _ in 0..(r.width / 7.0).clamp(4.0, 12.0) as usize {
            let x = (next() * 2.0 - 1.0) * half;
            let rise = 16.0 * (1.0 - (x / half).powi(2)) * next();
            let (size, angle) = if r.material == Material::Wood {
                (Vec2::new(14.0 + 14.0 * next(), 4.0 + next()), (next() - 0.5) * 1.2)
            } else {
                (Vec2::new(11.0, 6.5) * (0.7 + 0.6 * next()), next() * 3.0)
            };
            let pile = heap.entry(((r.pos.x + x) / 24.0).floor() as i32).or_default();
            let center = Vec2::new(r.pos.x + x, ground + size.y * 0.4 + rise * 0.5 + *pile);
            *pile = (*pile + size.y * 0.3).min(14.0);
            let rot = Vec2::from_angle(angle);
            let corners = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)].map(|c| center + rot.rotate(c * size * 0.5));
            poly(&corners, material_tag(r.material) + 5.0 * BATTERED);
        }
    }

    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
}

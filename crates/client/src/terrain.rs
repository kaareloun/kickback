use bevy::asset::{AssetPath, RenderAssetUsages, embedded_asset, embedded_path};
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d, Material2dPlugin};
use kickback_sim::map::{Map, Material};

use crate::{Sim, camera::MainCamera, weather::Biomes, z};

/// Grass blades stick out this far above the ground line.
const GRASS_OVERHANG: f32 = 7.0;
/// The ground continues flat this far past both map ends, so the camera never sees its edge.
const SKIRT: f32 = 2000.0;
/// UV1 values that pick a look in the shader. Ground and earth use -1; platforms use their edge distance.
const INTERIOR: f32 = -2.0;
const MEDKIT: f32 = -4.0;
/// Added to the edge distance of wooden solids.
const WOOD: f32 = 10000.0;
/// UV.y of a brick or metal block carries how battered it is, 0 to 4, in steps of this.
const BATTERED: f32 = 1000.0;

pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "terrain.wesl");
        app.add_plugins(Material2dPlugin::<TerrainMaterial>::default())
            .init_resource::<Wet>()
            .add_systems(Update, (rebuild_terrain, soak, feet));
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
}

const FEET: usize = 8;

impl Material2d for TerrainMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(AssetPath::from_path_buf(embedded_path!("terrain.wesl")).with_source("embedded"))
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Mask(0.5)
    }
}

#[derive(Component)]
struct Terrain;

fn rebuild_terrain(
    mut commands: Commands,
    sim: Res<Sim>,
    mut built: Local<Option<(u64, u32)>>,
    mut live: Local<Option<[Handle<Mesh>; 5]>>,
    old: Query<Entity, With<Terrain>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<TerrainMaterial>>,
    mut color_materials: ResMut<Assets<ColorMaterial>>,
) {
    let map = &sim.0.map;
    let key = (map.seed, map.revision);
    if *built == Some(key) {
        return;
    }
    // A hit changes the ground, the crates and the walls of fallen houses. Writing into the meshes in place avoids
    // a frame without terrain. So the meshes stay in the main world too.
    if let (Some((seed, _)), Some([ground, front, crates, back, stairs])) = (*built, live.as_ref())
        && seed == map.seed
    {
        *built = Some(key);
        if let Some(mut mesh) = meshes.get_mut(ground) {
            *mesh = terrain_mesh(map);
        }
        if let Some(mut mesh) = meshes.get_mut(front) {
            *mesh = front_mesh(map);
        }
        if let Some(mut mesh) = meshes.get_mut(crates) {
            *mesh = crate_mesh(map);
        }
        if let Some(mut mesh) = meshes.get_mut(back) {
            *mesh = back_mesh(map);
        }
        if let Some(mut mesh) = meshes.get_mut(stairs) {
            *mesh = stair_mesh(map);
        }
        return;
    }
    *built = Some(key);
    for e in &old {
        commands.entity(e).despawn();
    }
    let material = materials.add(TerrainMaterial { wet: [Vec4::ZERO; 2], feet: [Vec4::ZERO; FEET], biome: [Vec4::ZERO; 6] });
    let ground = meshes.add(terrain_mesh(map));
    let front = meshes.add(front_mesh(map));
    let crates = meshes.add(crate_mesh(map));
    let back = meshes.add(back_mesh(map));
    let stairs = meshes.add(stair_mesh(map));
    *live = Some([ground.clone(), front.clone(), crates.clone(), back.clone(), stairs.clone()]);
    commands.spawn((
        Terrain,
        Mesh2d(stairs),
        MeshMaterial2d(color_materials.add(ColorMaterial::default())),
        Transform::from_xyz(0.0, 0.0, z::BACKDROPS + 1.0),
    ));
    commands.spawn((
        Terrain,
        Mesh2d(crates),
        MeshMaterial2d(color_materials.add(ColorMaterial::default())),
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
fn blasts(map: &Map) -> impl Iterator<Item = (Vec2, f32)> + '_ {
    map.hits.iter().filter(|h| h.radius > 10.0).map(|h| (h.pos, h.radius * HOLE))
}

/// True when `q` is inside the ragged hole a blast at `pos` tore. `size` scales the hole, for the soot round it.
fn torn(q: Vec2, (pos, r): (Vec2, f32), size: f32) -> bool {
    let d = q - pos;
    let a = d.y.atan2(d.x);
    let s = pos.x * 0.013 + pos.y * 0.007;
    let edge = r * size * (1.0 + 0.2 * (a * 3.0 + s).sin() + 0.12 * (a * 7.0 + s * 2.3).sin() + 0.08 * (a * 13.0 + s * 5.1).sin());
    d.length() < edge
}

/// Runs of cells in each row of `min..max` that `keep` lets through, as rectangles.
fn runs(min: Vec2, max: Vec2, keep: impl Fn(Vec2) -> bool, mut out: impl FnMut(Vec2, Vec2)) {
    let mut y = min.y;
    while y < max.y {
        let top = (y + CELL).min(max.y);
        let mut start = None;
        let mut x = min.x;
        while x < max.x {
            let right = (x + CELL).min(max.x);
            match (keep(Vec2::new((x + right) * 0.5, (y + top) * 0.5)), start) {
                (true, None) => start = Some(x),
                (false, Some(s)) => {
                    out(Vec2::new(s, y), Vec2::new(x, top));
                    start = None;
                }
                _ => {}
            }
            x = right;
        }
        if let Some(s) = start {
            out(Vec2::new(s, y), Vec2::new(max.x, top));
        }
        y = top;
    }
}

/// Inside walls of the houses, drawn behind soldiers. Blasts tear ragged holes in them, so a hit house shows the sky.
fn back_mesh(map: &Map) -> Mesh {
    let mut back = Quads::default();
    for &(min, max) in &map.backdrops {
        // uv.y carries the distance from the left wall, for the windows.
        let uv = |q: Vec2| Vec2::new(q.y - min.y, INTERIOR - (q.x - min.x));
        let near: Vec<_> = blasts(map).filter(|&(pos, r)| pos.clamp(min, max).distance(pos) < r * 1.5).collect();
        if near.is_empty() {
            back.rect(min, max, uv);
            continue;
        }
        runs(min, max, |q| !near.iter().any(|&b| torn(q, b, 1.0)), |a, b| back.rect(a, b, uv));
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

/// Cover crates, painted with vertex colours: half are wooden crates, half olive ammo crates.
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
        let seed = (min.x.to_bits() ^ min.y.to_bits().rotate_left(7)).wrapping_mul(2654435761);
        paint_crate(min, max, seed & 1 == 0, seed, &mut quad);
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col);
    mesh.asset_usage = RenderAssetUsages::default();
    mesh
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

/// Soot round the holes in the inner walls, then steel stairs on the back wall: a stringer, open treads, and a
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
    let (stringer, tread, edge, rail) = (srgb(0.1, 0.1, 0.11), srgb(0.19, 0.19, 0.2), srgb(0.38, 0.38, 0.39), srgb(0.13, 0.13, 0.14));
    let band = |a: Vec2, b: Vec2, lo: f32, hi: f32| [a + Vec2::Y * lo, b + Vec2::Y * lo, b + Vec2::Y * hi, a + Vec2::Y * hi];
    let rect = |min: Vec2, max: Vec2| [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
    for &(min, max) in &map.backdrops {
        let near: Vec<_> = blasts(map).filter(|&(pos, r)| pos.clamp(min, max).distance(pos) < r * SCORCH * 1.5).collect();
        // Two rings, so the soot is darkest at the torn edge.
        for size in [SCORCH, 1.0 + (SCORCH - 1.0) * 0.4] {
            let soot = |q: Vec2| near.iter().any(|&b| torn(q, b, size)) && !near.iter().any(|&b| torn(q, b, 1.0));
            runs(min, max, soot, |a, b| quad(rect(a, b), Vec4::new(0.0, 0.0, 0.0, 0.45)));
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
        let (a, b, c, d) = (min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y));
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

/// UV0 is (depth below the top surface, distance to the nearest edge). The ground has no side
/// edges, so it gets -1 there, which also tells the shader it is ground and not a platform.
fn terrain_mesh(map: &Map) -> Mesh {
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut uv: Vec<[f32; 2]> = Vec::new();
    let mut tri = |verts: [(Vec2, Vec2); 3]| {
        for (p, u) in verts {
            pos.push([p.x, p.y, 0.0]);
            uv.push(u.into());
        }
    };

    let last = map.ground.len() - 1;
    let mut columns = vec![(-SKIRT, map.ground[0])];
    columns.extend(map.ground.iter().enumerate().map(|(i, &h)| (i as f32 * map.ground_step, h)));
    columns.push((last as f32 * map.ground_step + SKIRT, map.ground[last]));
    let bottom = map.ground_bottom;
    let covered = |x: f32| map.bases.iter().any(|(min, max)| x >= min.x && x <= max.x);
    let mut column = |x0: f32, h0: f32, x1: f32, h1: f32, bottom: f32, grass: bool| {
        // Ground under a roof has no grass: its top starts as plain dirt.
        let (lift, d) = if grass { (GRASS_OVERHANG, -GRASS_OVERHANG) } else { (0.0, 30.0) };
        let top0 = (Vec2::new(x0, h0 + lift), Vec2::new(d, -1.0));
        let top1 = (Vec2::new(x1, h1 + lift), Vec2::new(d, -1.0));
        let bot0 = (Vec2::new(x0, bottom), Vec2::new(h0 - bottom + d.max(0.0), -1.0));
        let bot1 = (Vec2::new(x1, bottom), Vec2::new(h1 - bottom + d.max(0.0), -1.0));
        tri([top0, bot0, bot1]);
        tri([top0, bot1, top1]);
    };
    let blasts: Vec<_> = map.hits.iter().filter(|h| h.radius > 10.0).collect();
    for w in columns.windows(2) {
        let ((x0, h0), (x1, h1)) = (w[0], w[1]);
        // Crater floors are bare dirt.
        let mid = Vec2::new((x0 + x1) * 0.5, (h0 + h1) * 0.5);
        let dug = blasts.iter().any(|h| mid.distance(h.pos) < h.radius + 2.0);
        column(x0, h0, x1, h1, bottom, !dug && !covered(mid.x));
    }

    let mut poly = |pts: &[Vec2], wood: f32, earth: bool| {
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
            (if t == f32::MIN { top_y } else { t }) - q.y
        };
        // Earth heaped on a dugout roof is shaded like the ground, with its own grass or snow on top.
        if earth {
            for i in 0..n {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                tri([(center, Vec2::new(depth(center), -1.0)), (a, Vec2::new(depth(a), -1.0)), (b, Vec2::new(depth(b), -1.0))]);
                if b.x < a.x {
                    let lift = Vec2::Y * GRASS_OVERHANG;
                    let top = |p: Vec2| (p + lift, Vec2::new(-GRASS_OVERHANG, -1.0));
                    let low = |p: Vec2| (p, Vec2::new(0.0, -1.0));
                    tri([low(a), top(a), top(b)]);
                    tri([low(a), top(b), low(b)]);
                }
            }
            return;
        }
        for i in 0..n {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let edge_normal = (b - a).perp().normalize();
            let to_edge = (center - a).dot(edge_normal).abs();
            // The center vertex is not shared, so each fan triangle holds the exact distance to its own edge.
            tri([
                (center, Vec2::new(depth(center), to_edge + wood)),
                (a, Vec2::new(depth(a), wood)),
                (b, Vec2::new(depth(b), wood)),
            ]);
        }
    };
    for p in &map.platforms {
        let tag = match p.material {
            Material::Wood => WOOD,
            _ if p.broken => 4.0 * BATTERED,
            m if p.hp.is_finite() => ((1.0 - p.hp / m.hp()) * 4.0).ceil().clamp(0.0, 3.0) * BATTERED,
            _ => 0.0,
        };
        poly(&p.points, tag, p.material == Material::Earth);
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
                (Vec2::splat(7.0 + 8.0 * next()), next() * 3.0)
            };
            let pile = heap.entry(((r.pos.x + x) / 24.0).floor() as i32).or_default();
            let center = Vec2::new(r.pos.x + x, ground + size.y * 0.4 + rise * 0.5 + *pile);
            *pile = (*pile + size.y * 0.3).min(70.0);
            let rot = Vec2::from_angle(angle);
            let corners = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)].map(|c| center + rot.rotate(c * size * 0.5));
            poly(&corners, if r.material == Material::Wood { WOOD } else { 0.0 }, false);
        }
    }

    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
}

use bevy::asset::{AssetPath, RenderAssetUsages, embedded_asset, embedded_path};
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d, Material2dPlugin};
use kickback_sim::map::{Map, Material};

use crate::{Sim, z};

/// Grass blades stick out this far above the ground line.
const GRASS_OVERHANG: f32 = 7.0;
/// The ground continues flat this far past both map ends, so the camera never sees its edge.
const SKIRT: f32 = 2000.0;
/// UV1 values that pick a look in the shader. Ground and earth use -1; platforms use their edge distance.
const INTERIOR: f32 = -2.0;
const TUNNEL_WALL: f32 = -3.0;
const MEDKIT: f32 = -4.0;
/// Added to the edge distance of wooden solids.
const WOOD: f32 = 10000.0;

pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "terrain.wesl");
        app.add_plugins(Material2dPlugin::<TerrainMaterial>::default())
            .add_systems(Update, rebuild_terrain);
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct TerrainMaterial {}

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
    mut live: Local<Option<(Handle<Mesh>, Handle<Mesh>)>>,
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
    // A crater changes only the ground and the crates. Writing into the meshes in place avoids a frame without terrain.
    // So both meshes stay in the main world too.
    if let (Some((seed, _)), Some((ground, front))) = (*built, live.as_ref())
        && seed == map.seed
    {
        *built = Some(key);
        if let Some(mut mesh) = meshes.get_mut(ground) {
            *mesh = terrain_mesh(map);
        }
        if let Some(mut mesh) = meshes.get_mut(front) {
            *mesh = front_mesh(map);
        }
        return;
    }
    *built = Some(key);
    for e in &old {
        commands.entity(e).despawn();
    }
    let material = materials.add(TerrainMaterial {});
    let ground = meshes.add(terrain_mesh(map));
    let front = meshes.add(front_mesh(map));
    *live = Some((ground.clone(), front.clone()));
    commands.spawn((
        Terrain,
        Mesh2d(ground),
        MeshMaterial2d(material.clone()),
        Transform::from_xyz(0.0, 0.0, z::TERRAIN),
    ));
    let mut back = Quads::default();
    for &(min, max) in &map.backdrops {
        back.rect(min, max, |q| Vec2::new(q.y - min.y, INTERIOR));
    }
    for &(min, max) in &map.tunnels {
        back.rect(min, max, |q| Vec2::new(q.y - min.y, TUNNEL_WALL));
    }
    commands.spawn((
        Terrain,
        Mesh2d(meshes.add(back.mesh())),
        MeshMaterial2d(material.clone()),
        Transform::from_xyz(0.0, 0.0, z::BACKDROPS),
    ));
    commands.spawn((
        Terrain,
        Mesh2d(front),
        MeshMaterial2d(material),
        Transform::from_xyz(0.0, 0.0, z::SOLDIERS + 2.0 - 0.5),
    ));
    let mut dark = Quads::default();
    for &(min, max) in &map.tunnels {
        dark.rect(min, max, |_| Vec2::ZERO);
    }
    let shade = color_materials.add(ColorMaterial::from(Color::srgba(0.0, 0.0, 0.01, 0.8)));
    commands.spawn((
        Terrain,
        Mesh2d(meshes.add(dark.mesh())),
        MeshMaterial2d(shade),
        Transform::from_xyz(0.0, 0.0, z::SOLDIERS + 3.0),
    ));
}

/// Heal spots and cover crates, drawn in front of soldiers.
fn front_mesh(map: &Map) -> Mesh {
    let mut front = Quads::default();
    for &p in &map.heal_spots {
        let (min, max) = (p + Vec2::new(-14.0, 0.0), p + Vec2::new(14.0, 20.0));
        front.rect(min, max, |q| q - min + Vec2::new(0.0, MEDKIT * 1000.0));
    }
    for &(min, max) in &map.covers {
        let c = (min + max) * 0.5;
        front.rect(min, max, |q| Vec2::new(max.y - q.y, WOOD + ((q - c).abs() - (max - min) * 0.5).max_element().abs()));
    }
    let mut mesh = front.mesh();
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
    let covered = |x: f32| map.tunnels.iter().chain(&map.bases).any(|(min, max)| x >= min.x && x <= max.x);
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
    for w in columns.windows(2) {
        let ((x0, h0), (x1, h1)) = (w[0], w[1]);
        column(x0, h0, x1, h1, bottom, !covered((x0 + x1) * 0.5));
    }
    let blasts: Vec<_> = map.hits.iter().filter(|h| h.radius > 10.0).collect();
    for p in map.platforms.iter().filter(|p| p.material == Material::Earth) {
        let bottom = p.points[0].y;
        let top: Vec<Vec2> = p.points[2..].iter().rev().copied().collect();
        for w in top.windows(2) {
            // Crater floors are bare dirt.
            let mid = (w[0] + w[1]) * 0.5;
            let grass = !blasts.iter().any(|h| mid.distance(h.pos) < h.radius + 2.0);
            column(w[0].x, w[0].y, w[1].x, w[1].y, bottom, grass);
        }
    }

    for p in map.platforms.iter().filter(|p| p.material != Material::Earth) {
        let wood = if p.material == Material::Wood { WOOD } else { 0.0 };
        let pts = &p.points;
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
    }

    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
}

use std::collections::HashSet;

use bevy::{
    asset::{RenderAssetUsages, embedded_asset},
    mesh::PrimitiveTopology,
    prelude::*,
    render::render_resource::AsBindGroup,
    shader::ShaderRef,
    sprite_render::{AlphaMode2d, Material2d, Material2dPlugin},
};
use kickback_sim::{
    HEAD_RADIUS, PlayerId, STAND_HEIGHT, Smoke,
    grenades::{SMOKE_GROW_SECONDS, SMOKE_RADIUS, SMOKE_SECONDS},
    map::Map,
};

use crate::{LocalPlayer, PrevPositions, Sim, lerp_pos, weather::Weather, z};

const RAYS: usize = 420;
/// Rays end here. Past the widest view.
const REACH: f32 = 2600.0;
/// The shadow fades in over this distance behind an edge, so wall faces and floors stay readable.
const SOFT: f32 = 46.0;
/// Rays on each side that a ray blends with.
const BLUR: usize = 5;
/// Points along each ray where the shade is set.
const RINGS: usize = 10;
const FOG: Vec4 = Vec4::new(0.012, 0.016, 0.024, 0.68);
/// The fog covers the back walls and the sky behind this depth. Ground, floors and soldiers in front of it stay clear.
const FOG_DEPTH: f32 = z::BLOOD_BEHIND + 1.0;

/// Must match sight.wesl and atmosphere.wesl.
pub const ROOMS: usize = 16;

/// Draws the fog after the lights and the flashes, so a flash behind a wall stays dim.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct FogMaterial {
    /// The boxes near the camera where the fog is thick: min, max.
    #[uniform(0)]
    rooms: [Vec4; ROOMS],
    /// Height of the eye, number of boxes.
    #[uniform(1)]
    info: Vec4,
}

impl Material2d for FogMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://kickback/sight.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }

    fn depth_bias(&self) -> f32 {
        z::LIGHTS + 1.0 - FOG_DEPTH
    }
}

/// Line of sight from your own eyes, like standing in a real room: what is behind a wall is dark and
/// enemies there are not drawn. You still hear them.
pub struct SightPlugin;

impl Plugin for SightPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "sight.wesl");
        app.add_plugins(Material2dPlugin::<FogMaterial>::default()).init_resource::<Seen>().add_systems(Startup, spawn_fog).add_systems(Update, update_sight);
    }
}

/// Enemies you cannot see right now. Empty while you are dead: then everything shows.
#[derive(Resource, Default)]
pub struct Seen(HashSet<PlayerId>);

impl Seen {
    pub fn shows(&self, id: PlayerId) -> bool {
        !self.0.contains(&id)
    }
}

#[derive(Component)]
struct Fog;

fn spawn_fog(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<FogMaterial>>) {
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, Vec::<[f32; 3]>::new())
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, Vec::<[f32; 4]>::new());
    commands.spawn((
        Fog,
        Mesh2d(meshes.add(mesh)),
        MeshMaterial2d(materials.add(FogMaterial { rooms: [Vec4::ZERO; ROOMS], info: Vec4::ZERO })),
        Transform::from_xyz(0.0, 0.0, FOG_DEPTH),
    ));
}

/// The boxes under a roof nearest to `x`, as min and max, and how many there are.
pub fn rooms_near(map: &Map, x: f32) -> ([Vec4; ROOMS], usize) {
    let house = |b: &(Vec2, Vec2)| map.buildings.iter().find(|h| h.backdrop.0 == b.0);
    let mut rooms: Vec<(Vec2, Vec2)> = map.backdrops.iter().filter(|b| house(b).is_none()).chain(&map.bases).chain(&map.tunnels).copied().collect();
    for b in &map.buildings {
        // What is left of a broken house: one box for the storeys that still stand in each column of rooms.
        let bays = b.bays as usize;
        let of = |bay: usize| map.structure.rooms[b.rooms.0 as usize + bay..b.rooms.1 as usize].iter().step_by(bays).filter(|r| r.stands());
        if (0..bays).all(|k| of(k).count() == b.storeys as usize) {
            rooms.push(b.backdrop);
            continue;
        }
        rooms.extend((0..bays).filter(|&k| of(k).next().is_some()).map(|k| of(k).fold((Vec2::MAX, Vec2::MIN), |(lo, hi), r| (lo.min(r.min), hi.max(r.max)))));
    }
    rooms.sort_by_key(|(lo, hi)| (lo.x - x).max(x - hi.x).max(0.0) as i32);
    let count = rooms.len().min(ROOMS);
    (std::array::from_fn(|i| rooms.get(i).map_or(Vec4::ZERO, |(lo, hi)| lo.extend(hi.x).extend(hi.y))), count)
}

/// Distance along a ray to the first smoke cloud, as thick as it looks.
fn smoke_hit(smokes: &[Smoke], from: Vec2, dir: Vec2) -> f32 {
    smokes.iter().fold(REACH, |best, smoke| {
        let age = SMOKE_SECONDS - smoke.left;
        let grow = 1.0 - (1.0 - (age / SMOKE_GROW_SECONDS).min(1.0)).powi(3);
        let radius = SMOKE_RADIUS * 0.85 * grow * (smoke.left / 1.5).min(1.0);
        let to = smoke.pos + Vec2::Y * 30.0 * grow - from;
        let along = to.dot(dir);
        let miss = to.length_squared() - along * along;
        if radius <= 0.0 || miss > radius * radius {
            return best;
        }
        let depth = along - (radius * radius - miss).sqrt();
        if depth < 0.0 && to.length() > radius { best } else { best.min(depth.max(0.0)) }
    })
}

#[allow(clippy::too_many_arguments)]
fn update_sight(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    prev: Res<PrevPositions>,
    fixed: Res<Time<Fixed>>,
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
    weather: Res<Weather>,
    mut seen: ResMut<Seen>,
    fog: Single<(&Mesh2d, &MeshMaterial2d<FogMaterial>, &mut Visibility), With<Fog>>,
    mut materials: ResMut<Assets<FogMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let world = &sim.0;
    let (mesh, material, mut visibility) = fog.into_inner();
    #[cfg(feature = "menu")]
    let in_menu = menu.0;
    #[cfg(not(feature = "menu"))]
    let in_menu = false;
    // From where the soldier is drawn this frame, so the shadows do not lag a tick behind.
    let eye = world.soldier(me.0).filter(|s| s.alive && !in_menu).map(|s| {
        // A crouched soldier sees as if it stood: out over a window sill, while its head stays hidden from enemies outside.
        let eye = if s.crouching && !s.prone { s.pos + Vec2::Y * (STAND_HEIGHT - HEAD_RADIUS) } else { s.head_center() };
        eye - s.pos + lerp_pos(&prev, s.id, s.pos, fixed.overstep_fraction())
    });
    let Some(eye) = eye else {
        seen.0.clear();
        visibility.set_if_neq(Visibility::Hidden);
        return;
    };
    visibility.set_if_neq(Visibility::Inherited);
    let map = &world.map;
    let reach = |dir: Vec2| {
        let wall = map.raycast(eye, eye + dir * REACH).map_or(REACH, |h| h.t * REACH);
        wall.min(smoke_hit(&world.smokes, eye, dir)).min(REACH * weather.visibility())
    };

    if let Some(mut material) = materials.get_mut(&material.0) {
        let (rooms, count) = rooms_near(map, eye.x);
        material.info = Vec4::new(eye.y, count as f32, 0.0, 0.0);
        material.rooms = rooms;
    }

    let me_team = world.soldier(me.0).map(|s| s.team);
    seen.0 = world
        .soldiers
        .iter()
        .filter(|s| s.alive && Some(s.team) != me_team)
        .filter(|s| {
            [s.head_center(), s.pos + Vec2::Y * (s.height() * 0.5), s.pos + Vec2::Y * 4.0].into_iter().all(|p| {
                let d = p - eye;
                reach(d.normalize_or_zero()) < d.length()
            })
        })
        .map(|s| s.id)
        .collect();

    let Some(mut mesh) = meshes.get_mut(&mesh.0) else { return };
    let ends: Vec<(Vec2, f32)> = (0..=RAYS)
        .map(|i| {
            let dir = Vec2::from_angle(i as f32 / RAYS as f32 * std::f32::consts::TAU);
            (dir, reach(dir))
        })
        .collect();
    // Each ray blends the reach of its neighbours, so a shadow edge fades over a few degrees, not on a hard line.
    let rings: Vec<[(f32, f32); RINGS]> = (0..=RAYS)
        .map(|i| {
            let near: Vec<f32> = (0..=2 * BLUR).map(|k| ends[(i + RAYS + k - BLUR) % RAYS].1).collect();
            let lo = near.iter().copied().fold(REACH, f32::min);
            let hi = (near.iter().copied().fold(0.0, f32::max) + SOFT).min(REACH);
            std::array::from_fn(|k| {
                let d = if k == RINGS - 1 { REACH } else { lo + (hi - lo) * k as f32 / (RINGS - 2) as f32 };
                let shade = near.iter().map(|&r| ((d - r) / SOFT).clamp(0.0, 1.0)).sum::<f32>() / near.len() as f32;
                (d, shade)
            })
        })
        .collect();
    let mut pos = Vec::with_capacity(RAYS * RINGS * 6);
    let mut col = Vec::with_capacity(RAYS * RINGS * 6);
    for i in 0..RAYS {
        let (da, db) = (ends[i].0, ends[i + 1].0);
        for k in 0..RINGS - 1 {
            let (a0, a1, b0, b1) = (rings[i][k], rings[i][k + 1], rings[i + 1][k], rings[i + 1][k + 1]);
            if a0.1 + a1.1 + b0.1 + b1.1 == 0.0 {
                continue;
            }
            let v = [(da, a0), (db, b0), (db, b1), (da, a1)];
            for j in [0, 1, 2, 0, 2, 3] {
                let (dir, (d, shade)) = v[j];
                pos.push((eye + dir * d).extend(0.0).to_array());
                col.push(FOG.with_w(FOG.w * shade).to_array());
            }
        }
    }
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, col);
}
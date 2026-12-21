use std::collections::HashSet;

use bevy::{
    asset::RenderAssetUsages,
    mesh::PrimitiveTopology,
    prelude::*,
    render::render_resource::AsBindGroup,
    sprite_render::{AlphaMode2d, ExtendedMaterial2d, Material2dPlugin, MaterialExtension2d},
};
use kickback_sim::{
    HEAD_RADIUS, PlayerId, STAND_HEIGHT, Smoke,
    grenades::{SMOKE_GROW_SECONDS, SMOKE_RADIUS, SMOKE_SECONDS},
};

use crate::{LocalPlayer, PrevPositions, Sim, lerp_pos, weather::Weather, z};

const RAYS: usize = 600;
/// Rays end here. Past the widest view.
const REACH: f32 = 2600.0;
/// The shadow fades in over this distance behind an edge, so wall faces and floors stay readable.
const SOFT: f32 = 46.0;
/// Rays on each side that a ray blends with.
const BLUR: usize = 7;
/// Points along each ray where the shade is set.
const RINGS: usize = 10;
const FOG: Vec4 = Vec4::new(0.012, 0.016, 0.024, 0.68);
/// The fog covers the back walls and the sky behind this depth. Ground, floors and soldiers in front of it stay clear.
const FOG_DEPTH: f32 = z::BLOOD_BEHIND + 1.0;

type FogMaterial = ExtendedMaterial2d<ColorMaterial, OverLights>;

/// Draws the fog after the lights and the flashes, so a flash behind a wall stays dim.
#[derive(AsBindGroup, TypePath, Clone)]
struct OverLights {}

impl MaterialExtension2d for OverLights {
    fn depth_bias(&self) -> Option<f32> {
        Some(z::LIGHTS + 1.0 - FOG_DEPTH)
    }
}

/// Line of sight from your own eyes, like standing in a real room: what is behind a wall is dark and
/// enemies there are not drawn. You still hear them.
pub struct SightPlugin;

impl Plugin for SightPlugin {
    fn build(&self, app: &mut App) {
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
        MeshMaterial2d(materials.add(FogMaterial {
            base: ColorMaterial { alpha_mode: AlphaMode2d::Blend, ..default() },
            extension: OverLights {},
        })),
        Transform::from_xyz(0.0, 0.0, FOG_DEPTH),
    ));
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
    fog: Single<(&Mesh2d, &mut Visibility), With<Fog>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let world = &sim.0;
    let (mesh, mut visibility) = fog.into_inner();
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

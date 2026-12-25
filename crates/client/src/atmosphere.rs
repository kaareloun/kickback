use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::mesh::{MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, BlendState, RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d, Material2dKey, Material2dPipeline, Material2dPlugin};
use bevy::transform::TransformSystems;
use kickback_sim::map::Map;

use crate::{Sim, camera::MainCamera, graphics::Graphics, sight::{ROOMS, rooms_near}, weather::{Biomes, Daylight, Weather}, z};

const AIR: f32 = 0.0;
const PARTICLES: f32 = 1.0;

/// The air mesh continues this far past both map ends, like the terrain skirt.
const SKIRT: f32 = 3000.0;
const AIR_HEIGHT: f32 = 4000.0;
/// The mist starts this far below the ground line, so it softens the grass lip.
const MIST_SINK: f32 = 24.0;
/// How far left and right a valley looks for its rims.
const VALLEY_REACH: f32 = 700.0;

pub struct AtmospherePlugin;

impl Plugin for AtmospherePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "atmosphere.wesl");
        app.add_plugins(Material2dPlugin::<Atmos>::default())
            .add_systems(Startup, spawn_particles)
            .add_systems(Update, (rebuild, apply_weather).chain())
            .add_systems(PostUpdate, follow_camera.before(TransformSystems::Propagate));
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Atmos {
    /// Kind (air, particles), seed, 1 to draw ash.
    #[uniform(0)]
    params: Vec4,
    /// Gloom and lightning flash where the camera is, then how much it is day and night. Rain, snow, dust and fog come per pixel from `biome`.
    #[uniform(1)]
    weather: Vec4,
    /// Wind, world x of the bolt, bolt seed, how much it is dawn.
    #[uniform(2)]
    storm: Vec4,
    /// See `Biomes`.
    #[uniform(3)]
    biome: [Vec4; 6],
    /// Boxes under a roof near the camera, where no rain and snow falls, and how many there are.
    #[uniform(4)]
    rooms: [Vec4; ROOMS],
    #[uniform(5)]
    room_count: Vec4,
}

impl Material2d for Atmos {
    fn fragment_shader() -> ShaderRef {
        "embedded://kickback/atmosphere.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }

    // Premultiplied, so one pass can tint with mist, ash and paper.
    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(target) = descriptor.fragment.as_mut().and_then(|f| f.targets[0].as_mut()) {
            target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        }
        Ok(())
    }
}

#[derive(Component)]
struct FollowCamera;

#[derive(Component)]
struct SeedBuilt;

fn spawn_particles(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<Atmos>>) {
    let quad = Mesh::from(Rectangle::new(6000.0, 6000.0));
    let count = quad.count_vertices();
    // atmosphere.wesl reads vertex colors, so every mesh with this material needs them.
    commands.spawn((
        FollowCamera,
        Mesh2d(meshes.add(quad.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; count]))),
        MeshMaterial2d(materials.add(Atmos { params: Vec4::new(PARTICLES, 0.0, 0.0, 0.0), weather: Vec4::ZERO, storm: Vec4::ZERO, biome: [Vec4::ZERO; 6], rooms: [Vec4::ZERO; ROOMS], room_count: Vec4::ZERO })),
        Transform::from_xyz(0.0, 0.0, z::PARTICLES + 2.0),
    ));
}

fn apply_weather(sim: Res<Sim>, camera: Single<&Transform, With<MainCamera>>, weather: Res<Weather>, biomes: Res<Biomes>, graphics: Res<Graphics>, daylight: Res<Daylight>, mut materials: ResMut<Assets<Atmos>>) {
    let (rooms, count) = rooms_near(&sim.0.map, camera.translation.x);
    for (_, m) in materials.iter_mut() {
        (m.rooms, m.room_count) = (rooms, Vec4::splat(count as f32));
        m.biome = biomes.0;
        m.params.z = graphics.ash() as u8 as f32;
        m.weather = Vec4::new(weather.gloom, weather.flash, daylight.day, daylight.night);
        m.storm = Vec4::new(weather.wind, weather.bolt_x, (weather.bolt % 997) as f32, daylight.dawn);
    }
}

fn rebuild(
    mut commands: Commands,
    sim: Res<Sim>,
    mut built_seed: Local<Option<u64>>,
    old: Query<Entity, With<SeedBuilt>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<Atmos>>,
) {
    let map = &sim.0.map;
    if *built_seed == Some(map.seed) {
        return;
    }
    *built_seed = Some(map.seed);
    for e in &old {
        commands.entity(e).despawn();
    }
    let seed = (map.seed % 997) as f32;
    commands.spawn((
        SeedBuilt,
        Mesh2d(meshes.add(air_mesh(map))),
        MeshMaterial2d(materials.add(Atmos { params: Vec4::new(AIR, seed, 0.0, 0.0), weather: Vec4::ZERO, storm: Vec4::ZERO, biome: [Vec4::ZERO; 6], rooms: [Vec4::ZERO; ROOMS], room_count: Vec4::ZERO })),
        Transform::from_xyz(0.0, 0.0, z::SPLATS + 0.5),
    ));
}

fn follow_camera(
    camera: Single<&Transform, With<MainCamera>>,
    mut followers: Query<&mut Transform, (With<FollowCamera>, Without<MainCamera>)>,
) {
    let cam = camera.translation.truncate();
    for mut t in &mut followers {
        t.translation.x = cam.x;
        t.translation.y = cam.y;
    }
}

/// The air above the ground line. UV is (how deep the valley is here, height above the ground).
fn air_mesh(map: &Map) -> Mesh {
    let n = map.ground.len();
    let reach = (VALLEY_REACH / map.ground_step) as usize;
    let fill: Vec<f32> = (0..n)
        .map(|i| {
            let left = map.ground[i.saturating_sub(reach)..=i].iter().copied().fold(f32::MIN, f32::max);
            let right = map.ground[i..(i + reach + 1).min(n)].iter().copied().fold(f32::MIN, f32::max);
            left.min(right) - map.ground[i]
        })
        .collect();

    let mut columns = vec![(-SKIRT, map.ground[0], fill[0])];
    columns.extend((0..n).map(|i| (i as f32 * map.ground_step, map.ground[i], fill[i])));
    columns.push(((n - 1) as f32 * map.ground_step + SKIRT, map.ground[n - 1], fill[n - 1]));

    let mut pos = Vec::new();
    let mut uv = Vec::new();
    for w in columns.windows(2) {
        let ((x0, h0, f0), (x1, h1, f1)) = (w[0], w[1]);
        let bot0 = ([x0, h0 - MIST_SINK, 0.0], [f0, -MIST_SINK]);
        let bot1 = ([x1, h1 - MIST_SINK, 0.0], [f1, -MIST_SINK]);
        let top0 = ([x0, h0 + AIR_HEIGHT, 0.0], [f0, AIR_HEIGHT]);
        let top1 = ([x1, h1 + AIR_HEIGHT, 0.0], [f1, AIR_HEIGHT]);
        for (p, u) in [top0, bot0, bot1, top0, bot1, top1] {
            pos.push(p);
            uv.push(u);
        }
    }
    let count = pos.len();
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; count])
}
use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    mesh::MeshVertexBufferLayoutRef,
    prelude::*,
    render::render_resource::{
        AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, RenderPipelineDescriptor, ShaderType,
        SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
    sprite_render::{AlphaMode2d, Material2d, Material2dKey, Material2dPipeline, Material2dPlugin},
};
use kickback_sim::{Event, Team, WeaponKind};

use crate::{PrevPositions, Sim, SimEvent, camera::MainCamera, graphics::Graphics, lerp_pos, z};

const MAX_LIGHTS: usize = 64;
/// Ground heights around the camera that the shader gets, so light does not shine deep into the earth.
const GROUND_SAMPLES: usize = 128;

pub struct LightingPlugin;

impl Plugin for LightingPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "lighting.wesl");
        app.add_plugins(Material2dPlugin::<LightMaterial>::default())
            .add_message::<LightFlash>()
            .init_resource::<Flashes>()
            .add_systems(Startup, spawn_light_layer)
            .add_systems(Update, collect_flashes)
            .add_systems(PostUpdate, draw_lights.before(TransformSystems::Propagate));
    }
}

/// A short point light. Write it with `MessageWriter<LightFlash>`. `color` may go above 1 for a strong light.
/// `life` 0 lights one frame only: send it every frame for a steady light.
#[derive(Message, Clone, Copy, Debug)]
pub struct LightFlash {
    pub pos: Vec2,
    pub color: LinearRgba,
    pub radius: f32,
    pub life: f32,
}

#[derive(Resource, Default)]
struct Flashes(Vec<(LightFlash, f32)>);

#[derive(ShaderType, Clone)]
struct LightData {
    /// Two per light: (x, y, radius, 0) and (r, g, b, 0).
    lights: [Vec4; MAX_LIGHTS * 2],
    ground: [Vec4; GROUND_SAMPLES / 4],
    /// x: light count, y: x of the first ground sample, z: ground step.
    info: Vec4,
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct LightMaterial {
    #[uniform(0)]
    data: LightData,
}

impl Material2d for LightMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(AssetPath::from_path_buf(embedded_path!("lighting.wesl")).with_source("embedded"))
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }

    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // scene + scene * light: lights brighten and tint what is there instead of painting over it.
        if let Some(target) = descriptor.fragment.as_mut().and_then(|f| f.targets[0].as_mut()) {
            target.blend = Some(BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::Dst,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
                alpha: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
            });
        }
        Ok(())
    }
}

#[derive(Component)]
struct LightLayer;

fn spawn_light_layer(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<LightMaterial>>) {
    let data = LightData {
        lights: [Vec4::ZERO; MAX_LIGHTS * 2],
        ground: [Vec4::ZERO; GROUND_SAMPLES / 4],
        info: Vec4::ZERO,
    };
    commands.spawn((
        LightLayer,
        Mesh2d(meshes.add(Rectangle::new(4000.0, 4000.0))),
        MeshMaterial2d(materials.add(LightMaterial { data })),
        // Below the fx glows, so flashes are not lit twice.
        Transform::from_xyz(0.0, 0.0, z::LIGHTS - 0.5),
        Visibility::Hidden,
    ));
}

fn collect_flashes(
    time: Res<Time>,
    mut flashes: ResMut<Flashes>,
    mut events: MessageReader<SimEvent>,
    mut written: MessageReader<LightFlash>,
) {
    let dt = time.delta_secs();
    flashes.0.retain_mut(|(f, age)| {
        *age += dt;
        *age <= f.life
    });
    for SimEvent(event) in events.read() {
        match *event {
            Event::Shot { muzzle, dir, weapon, .. } => {
                let (radius, power) = match weapon {
                    WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver | WeaponKind::Vector => (220.0, 5.0),
                    WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Minigun => (260.0, 6.0),
                    WeaponKind::Shotgun | WeaponKind::SawnOff => (300.0, 7.0),
                    WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Rocket => (340.0, 8.0),
                };
                let power = power * fastrand::f32().mul_add(0.3, 0.85);
                let color = LinearRgba::rgb(1.0, 0.58, 0.24) * power;
                flashes.0.push((LightFlash { pos: muzzle + dir * 12.0, color, radius, life: 0.06 }, 0.0));
            }
            Event::Impact { pos, normal, .. } => {
                let color = LinearRgba::rgb(1.0, 0.68, 0.36) * 3.0;
                flashes.0.push((LightFlash { pos: pos + normal * 6.0, color, radius: 110.0, life: 0.08 }, 0.0));
            }
            _ => {}
        }
    }
    flashes.0.extend(written.read().map(|f| (*f, 0.0)));
}

#[allow(clippy::too_many_arguments)]
fn draw_lights(
    sim: Res<Sim>,
    graphics: Res<Graphics>,
    prev: Res<PrevPositions>,
    fixed: Res<Time<Fixed>>,
    flashes: Res<Flashes>,
    camera: Single<&Transform, With<MainCamera>>,
    layer: Single<(&mut Transform, &mut Visibility, &MeshMaterial2d<LightMaterial>), (With<LightLayer>, Without<MainCamera>)>,
    mut materials: ResMut<Assets<LightMaterial>>,
) {
    let (mut transform, mut visibility, material) = layer.into_inner();
    let center = camera.translation.truncate();
    transform.translation = center.extend(z::LIGHTS - 0.5);

    let mut lights: Vec<(Vec2, f32, LinearRgba)> = Vec::new();
    let alpha = fixed.overstep_fraction();
    for s in sim.0.soldiers.iter().filter(|s| s.alive && !s.grounded && s.input.jet && s.jet_fuel > 0.0) {
        let pos = lerp_pos(&prev, s.id, s.pos, alpha) + Vec2::new(-s.facing * 8.0, 14.0);
        let flicker = fastrand::f32().mul_add(0.4, 0.8);
        lights.push((pos, 150.0, LinearRgba::rgb(1.0, 0.48, 0.16) * 2.5 * flicker));
    }
    // A lamp on each FOB flag in the colour of the team that holds it.
    for (fob, &control) in sim.0.map.fobs.iter().zip(&sim.0.territory) {
        if (fob.x - center.x).abs() < 1600.0 {
            let holder = if control > 0.0 { Team::Red } else { Team::Blue };
            let team = if holder == sim.0.attackers { LinearRgba::rgb(1.0, 0.4, 0.18) } else { LinearRgba::rgb(0.3, 0.55, 1.0) };
            let color = LinearRgba::rgb(1.0, 0.8, 0.55) * 0.5 * (1.0 - control.abs()) + team * 1.6 * control.abs();
            lights.push((*fob + Vec2::Y * crate::FOB_POLE, 300.0, color));
        }
    }
    let b = sim.0.bounds;
    for edge in [b.left, b.right] {
        if (edge - center.x).abs() < 1400.0 {
            lights.push((Vec2::new(edge, center.y), 700.0, LinearRgba::rgb(0.55, 0.05, 0.03) * 1.2));
        }
    }
    for (f, age) in flashes.0.iter().rev() {
        let fade = if f.life > 0.0 { 1.0 - age / f.life } else { 1.0 };
        lights.push((f.pos, f.radius, f.color * fade));
    }
    lights.truncate(graphics.max_lights().min(MAX_LIGHTS));

    let shown = if lights.is_empty() { Visibility::Hidden } else { Visibility::Inherited };
    visibility.set_if_neq(shown);
    if lights.is_empty() {
        return;
    }
    let Some(mut material) = materials.get_mut(&material.0) else { return };
    let data = &mut material.data;
    for (i, (pos, radius, color)) in lights.iter().enumerate() {
        data.lights[i * 2] = pos.extend(*radius).extend(0.0);
        data.lights[i * 2 + 1] = color.to_vec4().with_w(0.0);
    }
    let map = &sim.0.map;
    let start = center.x - (GROUND_SAMPLES / 2) as f32 * map.ground_step;
    for i in 0..GROUND_SAMPLES {
        data.ground[i / 4][i % 4] = map.ground_height(start + i as f32 * map.ground_step);
    }
    data.info = Vec4::new(lights.len() as f32, start, map.ground_step, 0.0);
}


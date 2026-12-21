use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_asset, embedded_path},
    image::ImageSampler,
    mesh::MeshVertexBufferLayoutRef,
    prelude::*,
    render::render_resource::{
        AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, CompareFunction, Extent3d, RenderPipelineDescriptor,
        ShaderType, SpecializedMeshPipelineError, TextureDimension, TextureFormat,
    },
    shader::ShaderRef,
    sprite_render::{
        AlphaMode2d, ExtendedMaterial2d, Material2d, Material2dKey, Material2dPipeline, Material2dPlugin, MaterialExtension2d,
    },
};
use kickback_sim::{Event, Team, WeaponKind, map::Map};

use crate::{Sim, SimEvent, camera::MainCamera, graphics::Graphics, weather::{Daylight, Weather}, z};

const MAX_LIGHTS: usize = 64;
/// Ground heights around the camera that the shader gets, so light does not shine deep into the earth.
const GROUND_SAMPLES: usize = 128;
/// Solid map around the camera for shadows: OCC_W x OCC_H cells of OCC_CELL world units.
const OCC_W: usize = 256;
const OCC_H: usize = 128;
const OCC_CELL: f32 = 16.0;
/// Low evening sun up to the right, so houses throw long shadows to the left.
const SUN_DIR: Vec2 = Vec2::new(0.86, 0.5);
/// A parachute flare burns this long, and the next one goes up this long after.
const FLARE_LIFE: f32 = 14.0;
const FLARE_GAP: f32 = 6.0;
/// Between the parallax layers and the back walls. Light falls in full on what is in front of this depth.
/// The sky and the far hills behind it only get the glow in the air.
const WORLD_DEPTH: f32 = -50.0;

pub struct LightingPlugin;

impl Plugin for LightingPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "lighting.wesl");
        app.add_plugins((Material2dPlugin::<LightMaterial>::default(), Material2dPlugin::<PropMaterial>::default()))
            .add_message::<LightFlash>()
            .init_resource::<Flashes>()
            .init_resource::<SceneLights>()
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

/// The lights of this frame: position, radius, colour. The soldier and terrain shaders light their edges and relief with them.
#[derive(Resource, Default)]
pub struct SceneLights(pub Vec<(Vec2, f32, Vec3)>);

impl SceneLights {
    /// The `N` lights that matter most at `at`, brightest first.
    pub fn brightest<const N: usize>(&self, at: Vec2) -> [Option<(Vec2, f32, Vec3)>; N] {
        let shine = |l: &(Vec2, f32, Vec3)| l.2.max_element() * l.1 / (l.1 + l.0.distance(at));
        let mut lit = self.0.clone();
        lit.sort_by(|a, b| shine(b).total_cmp(&shine(a)));
        std::array::from_fn(|i| lit.get(i).copied())
    }
}

#[derive(ShaderType, Clone)]
struct LightData {
    /// Two per light: (x, y, radius, 0) and (r, g, b, 0).
    lights: [Vec4; MAX_LIGHTS * 2],
    ground: [Vec4; GROUND_SAMPLES / 4],
    /// x: light count, y: x of the first ground sample, z: ground step, w: lights that cast shadows.
    info: Vec4,
    /// xy: world position of the solid map's corner, zw: its size.
    solid: Vec4,
    /// xy: direction to the sun, z: sun shadow strength, w: how much it is night, 0..1.
    sun: Vec4,
}

/// Vertex-coloured props that write depth, so the light pass takes them for the world and not for the sky behind them.
pub type PropMaterial = ExtendedMaterial2d<ColorMaterial, WritesDepth>;

#[derive(AsBindGroup, TypePath, Clone, Default)]
pub struct WritesDepth {}

impl MaterialExtension2d for WritesDepth {
    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.depth_stencil.as_mut().expect("2D meshes test depth").depth_write_enabled = Some(true);
        Ok(())
    }
}

#[repr(C)]
#[derive(Copy, Clone, Hash, Eq, PartialEq)]
struct LightKey {
    air: bool,
}

impl From<&LightMaterial> for LightKey {
    fn from(m: &LightMaterial) -> LightKey {
        LightKey { air: m.air }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(LightKey)]
struct LightMaterial {
    #[uniform(0)]
    data: LightData,
    #[texture(1)]
    #[sampler(2)]
    solid: Handle<Image>,
    /// The pass for the sky and the far hills.
    air: bool,
}

impl Material2d for LightMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(AssetPath::from_path_buf(embedded_path!("lighting.wesl")).with_source("embedded"))
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }

    // Drawn over the world, below the fx glows, so flashes are not lit twice.
    fn depth_bias(&self) -> f32 {
        z::LIGHTS - 0.5 - WORLD_DEPTH
    }

    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Each pixel gets one pass: the air pass where nothing stands in front of the far layers, the world pass elsewhere.
        if key.bind_group_data.air {
            descriptor.fragment.as_mut().expect("has a fragment shader").shader_defs.push("AIR".into());
        } else {
            descriptor.depth_stencil.as_mut().expect("2D meshes test depth").depth_compare = Some(CompareFunction::Less);
        }
        // scene * (1 + light - shadow): lights brighten and tint what is there, alpha darkens it.
        if let Some(target) = descriptor.fragment.as_mut().and_then(|f| f.targets[0].as_mut()) {
            target.blend = Some(BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::Dst,
                    dst_factor: BlendFactor::OneMinusSrcAlpha,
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

/// The burning flare itself. Bloom makes the small hot square a round glow.
#[derive(Component)]
struct FlareDot;

fn spawn_light_layer(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<LightMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    commands.spawn((FlareDot, Sprite::from_color(Color::linear_rgb(9.0, 7.5, 5.0), Vec2::splat(5.0)), Transform::from_xyz(0.0, 0.0, z::LIGHTS + 1.0), Visibility::Hidden));
    let data = LightData {
        lights: [Vec4::ZERO; MAX_LIGHTS * 2],
        ground: [Vec4::ZERO; GROUND_SAMPLES / 4],
        info: Vec4::ZERO,
        solid: Vec4::ZERO,
        sun: Vec4::ZERO,
    };
    let mut image = Image::new_fill(
        Extent3d { width: OCC_W as u32, height: OCC_H as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[0],
        TextureFormat::R8Unorm,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::linear();
    let solid = images.add(image);
    let mesh = meshes.add(Rectangle::new(6000.0, 6000.0));
    for air in [false, true] {
        commands.spawn((
            LightLayer,
            Mesh2d(mesh.clone()),
            MeshMaterial2d(materials.add(LightMaterial { data: data.clone(), solid: solid.clone(), air })),
            Transform::from_xyz(0.0, 0.0, WORLD_DEPTH),
        ));
    }
}

fn collect_flashes(
    time: Res<Time>,
    sim: Res<Sim>,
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
                    WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => (340.0, 8.0),
                };
                let power = power * fastrand::f32().mul_add(0.3, 0.85);
                let color = LinearRgba::rgb(1.0, 0.58, 0.24) * power;
                flashes.0.push((LightFlash { pos: muzzle + dir * 12.0, color, radius, life: 0.06 }, 0.0));
            }
            Event::Impact { pos, normal, .. } => {
                let color = LinearRgba::rgb(1.0, 0.68, 0.36) * 3.0;
                flashes.0.push((LightFlash { pos: pos + normal * 6.0, color, radius: 110.0, life: 0.08 }, 0.0));
            }
            // A taken FOB lights up in the new owner's colour.
            Event::Captured { fob, team } => {
                let w = &sim.0;
                let color = if team == w.attackers { LinearRgba::rgb(1.0, 0.36, 0.2) } else { LinearRgba::rgb(0.35, 0.55, 1.0) };
                let pos = w.map.fobs[fob as usize] + Vec2::Y * 140.0;
                flashes.0.push((LightFlash { pos, color: color * 7.0, radius: 1300.0, life: 1.6 }, 0.0));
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
    flashes: Res<Flashes>,
    weather: Res<Weather>,
    time: Res<Time>,
    camera: Single<&Transform, With<MainCamera>>,
    mut layers: Query<(&mut Transform, &MeshMaterial2d<LightMaterial>), (With<LightLayer>, Without<MainCamera>)>,
    mut scene: ResMut<SceneLights>,
    mut materials: ResMut<Assets<LightMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut built: Local<Option<(Vec2, u64, u32)>>,
    daylight: Res<Daylight>,
    mut flare: Local<Option<(Vec2, f32)>>,
    dot: Single<(&mut Transform, &mut Visibility), (With<FlareDot>, Without<MainCamera>, Without<LightLayer>)>,
) {
    let center = camera.translation.truncate();
    let night = daylight.night;

    // (pos, radius, colour, casts shadows)
    let mut lights: Vec<(Vec2, f32, LinearRgba, bool)> = Vec::new();
    // At night a parachute flare now and then drifts down over the fight. Its shadows swing with it.
    let fresh = || (center + Vec2::new(fastrand::f32() * 1000.0 - 500.0, 340.0), 0.0);
    let (launch, age) = flare.get_or_insert_with(fresh);
    *age += time.delta_secs();
    if *age > FLARE_LIFE + FLARE_GAP {
        (*launch, *age) = fresh();
    }
    let (launch, age) = (*launch, *age);
    let (mut dot_at, mut dot_shown) = dot.into_inner();
    let burning = night > 0.45 && age < FLARE_LIFE;
    dot_shown.set_if_neq(if burning { Visibility::Inherited } else { Visibility::Hidden });
    if burning {
        let pos = launch + Vec2::new(14.0 * age + 30.0 * (age * 0.9).sin(), -32.0 * age);
        // Over the roofs: in a side view a flare inside a house would light it from within.
        let roof = sim.0.map.raycast(pos + Vec2::Y * 3000.0, Vec2::new(pos.x, -2000.0)).map_or(f32::MIN, |h| h.point.y);
        let pos = Vec2::new(pos.x, pos.y.max(roof + 90.0));
        let burn = (age * 3.0).min(1.0) * ((FLARE_LIFE - age) / 1.5).min(1.0);
        let flicker = 0.85 + 0.15 * fastrand::f32();
        lights.push((pos, 1500.0, LinearRgba::rgb(1.0, 0.86, 0.62) * 2.2 * burn * flicker, true));
        dot_at.translation = pos.extend(z::LIGHTS + 1.0);
        dot_at.scale = Vec3::splat(burn * flicker);
    }
    // A lamp on each FOB flag in the colour of the team that holds it.
    for (fob, &control) in sim.0.map.fobs.iter().zip(&sim.0.territory) {
        if (fob.x - center.x).abs() < 1600.0 {
            let holder = if control > 0.0 { Team::Red } else { Team::Blue };
            let team = if holder == sim.0.attackers { LinearRgba::rgb(1.0, 0.4, 0.18) } else { LinearRgba::rgb(0.3, 0.55, 1.0) };
            let color = LinearRgba::rgb(1.0, 0.8, 0.55) * 0.5 * (1.0 - control.abs()) + team * 1.6 * control.abs();
            lights.push((*fob + Vec2::Y * crate::FOB_POLE, 300.0, color, true));
        }
    }
    let b = sim.0.bounds;
    for edge in [b.left, b.right] {
        if (edge - center.x).abs() < 1400.0 {
            lights.push((Vec2::new(edge, center.y), 700.0, LinearRgba::rgb(0.55, 0.05, 0.03) * 1.2, false));
        }
    }
    for (f, age) in flashes.0.iter().rev() {
        let fade = if f.life > 0.0 { 1.0 - age / f.life } else { 1.0 };
        lights.push((f.pos, f.radius, f.color * fade, true));
    }
    lights.truncate(graphics.max_lights().min(MAX_LIGHTS));
    // The shader traces shadows for the first lights only.
    lights.sort_by_key(|l| !l.3);
    let shadowed = lights.iter().filter(|l| l.3).count().min(graphics.shadow_lights());

    let corner = ((center - Vec2::new(OCC_W as f32, OCC_H as f32) * OCC_CELL / 2.0) / OCC_CELL).floor() * OCC_CELL;
    let map = &sim.0.map;
    let w = weather.0;
    let sun = 0.42 * (1.0 - w.gloom) * (1.0 - 0.6 * w.fog) * (1.0 - 0.5 * w.rain) * (1.0 - 0.3 * w.snow) * (1.0 - 0.4 * w.dust) * (1.0 - night) * (1.0 + 0.3 * daylight.day);
    scene.0 = lights.iter().map(|&(pos, radius, c, _)| (pos, radius, Vec3::new(c.red, c.green, c.blue))).collect();
    for (mut transform, material) in &mut layers {
        transform.translation = center.extend(WORLD_DEPTH);
        let Some(mut material) = materials.get_mut(&material.0) else { continue };
        if *built != Some((corner, map.seed, map.revision))
            && let Some(mut image) = images.get_mut(&material.solid)
        {
            *built = Some((corner, map.seed, map.revision));
            image.data = Some(solid_cells(map, corner));
        }
        fill(&mut material.data, &lights, shadowed, center, corner, map, sun, night);
    }
}

#[allow(clippy::too_many_arguments)]
fn fill(data: &mut LightData, lights: &[(Vec2, f32, LinearRgba, bool)], shadowed: usize, center: Vec2, corner: Vec2, map: &Map, sun: f32, night: f32) {
    for (i, (pos, radius, color, _)) in lights.iter().enumerate() {
        data.lights[i * 2] = pos.extend(*radius).extend(0.0);
        data.lights[i * 2 + 1] = color.to_vec4().with_w(0.0);
    }
    data.solid = corner.extend(OCC_W as f32 * OCC_CELL).extend(OCC_H as f32 * OCC_CELL);
    data.sun = SUN_DIR.normalize().extend(sun).extend(night);
    let start = center.x - (GROUND_SAMPLES / 2) as f32 * map.ground_step;
    for i in 0..GROUND_SAMPLES {
        data.ground[i / 4][i % 4] = map.ground_height(start + i as f32 * map.ground_step);
    }
    data.info = Vec4::new(lights.len() as f32, start, map.ground_step, shadowed as f32);
}

/// How solid each cell around `corner` is, 0..255, bottom row first. Ground edges get partial cover so shadows stay soft.
fn solid_cells(map: &Map, corner: Vec2) -> Vec<u8> {
    let mut cells = vec![0u8; OCC_W * OCC_H];
    for x in 0..OCC_W {
        let ground = map.ground_height(corner.x + (x as f32 + 0.5) * OCC_CELL);
        for y in 0..OCC_H {
            let fill = ((ground - corner.y) / OCC_CELL - y as f32).clamp(0.0, 1.0);
            cells[y * OCC_W + x] = (fill * 255.0) as u8;
        }
    }
    let size = Vec2::new(OCC_W as f32, OCC_H as f32) * OCC_CELL;
    for p in &map.platforms {
        let (lo, hi) = p.points.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), q| (lo.min(*q), hi.max(*q)));
        if hi.x < corner.x || hi.y < corner.y || lo.x > corner.x + size.x || lo.y > corner.y + size.y {
            continue;
        }
        let x0 = (((lo.x - corner.x) / OCC_CELL).floor().max(0.0)) as usize;
        let x1 = (((hi.x - corner.x) / OCC_CELL).ceil() as usize).min(OCC_W);
        let y0 = (((lo.y - corner.y) / OCC_CELL).floor().max(0.0)) as usize;
        let y1 = (((hi.y - corner.y) / OCC_CELL).ceil() as usize).min(OCC_H);
        for y in y0..y1 {
            for x in x0..x1 {
                let q = corner + (Vec2::new(x as f32, y as f32) + 0.5) * OCC_CELL;
                if inside(&p.points, q) {
                    cells[y * OCC_W + x] = 255;
                }
            }
        }
    }
    cells
}

/// Even-odd test, so concave pieces work too.
fn inside(points: &[Vec2], q: Vec2) -> bool {
    let n = points.len();
    (0..n)
        .filter(|&i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x)
        })
        .count()
        % 2
        == 1
}


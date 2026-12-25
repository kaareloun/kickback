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
/// Shadow lights kept free for flashes, so a gunshot never takes the shadows of a lamp away for a moment.
const FLASH_SLOTS: usize = 3;
/// Smaller lights cast no shadows.
const SHADOWS_FROM: f32 = 180.0;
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
            .init_resource::<Heat>()
            .add_systems(Startup, spawn_light_layer)
            .add_systems(PreUpdate, |mut heat: ResMut<Heat>| heat.0.clear())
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
    /// World angle and half width of a beam. Half width 0 shines all round.
    pub cone: Vec2,
}

/// Hot air over fires and barrels this frame: where it rises from, how wide, how strong. The screen pass bends the picture there.
#[derive(Resource, Default)]
pub struct Heat(pub Vec<(Vec2, f32, f32)>);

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
    /// Two per light: (x, y, radius, cone angle) and (r, g, b, cone half width).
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

fn spawn_light_layer(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<LightMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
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
            Event::Shot { shooter, muzzle, dir, weapon } if !crate::guns::quiet(&sim.0, shooter) => {
                let (radius, power) = match weapon {
                    WeaponKind::Smg | WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver | WeaponKind::Vector => (220.0, 5.0),
                    WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Minigun => (260.0, 6.0),
                    WeaponKind::Shotgun | WeaponKind::SawnOff => (300.0, 7.0),
                    WeaponKind::Sniper | WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => (340.0, 8.0),
                };
                let power = power * fastrand::f32().mul_add(0.3, 0.85);
                let color = LinearRgba::rgb(1.0, 0.58, 0.24) * power;
                flashes.0.push((LightFlash { pos: muzzle + dir * 12.0, color, radius, life: 0.06, cone: Vec2::ZERO }, 0.0));
            }
            Event::Impact { pos, normal, .. } => {
                let color = LinearRgba::rgb(1.0, 0.68, 0.36) * 3.0;
                flashes.0.push((LightFlash { pos: pos + normal * 6.0, color, radius: 110.0, life: 0.08, cone: Vec2::ZERO }, 0.0));
            }
            // A taken FOB lights up in the new owner's colour.
            Event::Captured { fob, team } => {
                let w = &sim.0;
                let color = if team == w.attackers { LinearRgba::rgb(1.0, 0.36, 0.2) } else { LinearRgba::rgb(0.35, 0.55, 1.0) };
                let pos = w.map.fobs[fob as usize] + Vec2::Y * 140.0;
                flashes.0.push((LightFlash { pos, color: color * 7.0, radius: 1300.0, life: 1.6, cone: Vec2::ZERO }, 0.0));
            }
            _ => {}
        }
    }
    flashes.0.extend(written.read().map(|f| (*f, 0.0)));
}

/// One light of this frame. Steady ones keep their shadows, flashes share the rest.
struct Lit {
    pos: Vec2,
    radius: f32,
    color: LinearRgba,
    cone: Vec2,
    shadows: bool,
}

impl Lit {
    /// How much it matters for a view round `center`.
    fn weight(&self, center: Vec2) -> f32 {
        self.color.to_vec3().max_element() * self.radius / (self.radius + self.pos.distance(center))
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_lights(
    sim: Res<Sim>,
    graphics: Res<Graphics>,
    flashes: Res<Flashes>,
    weather: Res<Weather>,
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    mut layers: Query<(&mut Transform, &MeshMaterial2d<LightMaterial>), (With<LightLayer>, Without<MainCamera>)>,
    mut scene: ResMut<SceneLights>,
    mut materials: ResMut<Assets<LightMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut built: Local<Option<(Vec2, u64, u32)>>,
    daylight: Res<Daylight>,
) {
    let center = camera.0.translation.truncate();
    let Projection::Orthographic(view) = camera.1 else { return };
    let half = view.area.size() * 0.5;
    let night = daylight.night;

    let mut steady: Vec<Lit> = Vec::new();
    // A lamp on each FOB flag in the colour of the team that holds it.
    for (fob, &control) in sim.0.map.fobs.iter().zip(&sim.0.territory) {
        let holder = if control > 0.0 { Team::Red } else { Team::Blue };
        let team = if holder == sim.0.attackers { LinearRgba::rgb(1.0, 0.4, 0.18) } else { LinearRgba::rgb(0.3, 0.55, 1.0) };
        let color = LinearRgba::rgb(1.0, 0.8, 0.55) * 0.5 * (1.0 - control.abs()) + team * 1.6 * control.abs();
        steady.push(Lit { pos: *fob + Vec2::Y * crate::FOB_POLE, radius: 300.0, color, cone: Vec2::ZERO, shadows: true });
    }
    let b = sim.0.bounds;
    for edge in [b.left, b.right] {
        steady.push(Lit { pos: Vec2::new(edge, center.y), radius: 700.0, color: LinearRgba::rgb(0.55, 0.05, 0.03) * 1.2, cone: Vec2::ZERO, shadows: false });
    }
    let mut sudden: Vec<Lit> = Vec::new();
    for (f, age) in &flashes.0 {
        let fade = if f.life > 0.0 { 1.0 - age / f.life } else { 1.0 };
        let lit = Lit { pos: f.pos, radius: f.radius, color: f.color * fade, cone: f.cone, shadows: f.radius >= SHADOWS_FROM };
        if f.life > 0.0 { sudden.push(lit) } else { steady.push(lit) }
    }
    // Only lights that reach the view.
    let near = |l: &Lit| {
        let off = ((l.pos - center).abs() - half).max(Vec2::ZERO);
        off.length() < l.radius
    };
    steady.retain(near);
    sudden.retain(near);
    for list in [&mut steady, &mut sudden] {
        list.sort_by(|a, b| b.shadows.cmp(&a.shadows).then(b.weight(center).total_cmp(&a.weight(center))));
    }
    let slots = graphics.shadow_lights();
    let kept = steady.iter().filter(|l| l.shadows).count().min(slots - FLASH_SLOTS.min(slots / 2));
    let quick = sudden.iter().filter(|l| l.shadows).count().min(slots - kept);
    let rest = steady.split_off(kept);
    let late = sudden.split_off(quick);
    let mut lights = steady;
    lights.extend(sudden);
    let shadowed = lights.len();
    lights.extend(rest);
    lights.extend(late);
    lights.truncate(graphics.max_lights().min(MAX_LIGHTS));

    let corner = ((center - Vec2::new(OCC_W as f32, OCC_H as f32) * OCC_CELL / 2.0) / OCC_CELL).floor() * OCC_CELL;
    let map = &sim.0.map;
    let w = weather.0;
    let sun = 0.42 * (1.0 - w.gloom) * (1.0 - 0.6 * w.fog) * (1.0 - 0.5 * w.rain) * (1.0 - 0.3 * w.snow) * (1.0 - 0.4 * w.dust) * (1.0 - night) * (1.0 + 0.3 * daylight.day);
    // A narrow beam lights what it points at, not every edge near it.
    scene.0 = lights.iter().filter(|l| l.cone.y == 0.0 || l.cone.y > 0.5).map(|l| (l.pos, l.radius, l.color.to_vec3())).collect();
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
fn fill(data: &mut LightData, lights: &[Lit], shadowed: usize, center: Vec2, corner: Vec2, map: &Map, sun: f32, night: f32) {
    for (i, l) in lights.iter().enumerate() {
        data.lights[i * 2] = l.pos.extend(l.radius).extend(l.cone.x);
        data.lights[i * 2 + 1] = l.color.to_vec4().with_w(l.cone.y);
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
use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::mesh::{MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, BlendState, RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d, Material2dKey, Material2dPipeline, Material2dPlugin};
use bevy::transform::TransformSystems;
use kickback_sim::map::Map;

use crate::{Sim, camera::MainCamera, z};

const AIR: f32 = 0.0;
const PARTICLES: f32 = 1.0;
const FOREGROUND: f32 = 2.0;

/// The air mesh continues this far past both map ends, like the terrain skirt.
const SKIRT: f32 = 3000.0;
const AIR_HEIGHT: f32 = 4000.0;
/// The mist starts this far below the ground line, so it softens the grass lip.
const MIST_SINK: f32 = 24.0;
/// How far left and right a valley looks for its rims.
const VALLEY_REACH: f32 = 700.0;

/// Foreground moves this many times as fast as the world.
const FG_PARALLAX: f32 = 1.4;
/// Out-of-focus blur of the foreground edges, in world units.
const FG_BLUR: f32 = 10.0;
/// Height of the foreground's y = 0 above the screen bottom.
const FG_BASE: f32 = 30.0;
/// Where the rim light on foreground edges comes from.
const SUN_DIR: Vec2 = Vec2::new(0.5, 0.866);
const STRIP: f32 = 0.0;
const ELLIPSE: f32 = 1.0;

pub struct AtmospherePlugin;

impl Plugin for AtmospherePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "atmosphere.wesl");
        app.add_plugins(Material2dPlugin::<Atmos>::default())
            .add_systems(Startup, spawn_particles)
            .add_systems(Update, rebuild)
            .add_systems(PostUpdate, follow_camera.before(TransformSystems::Propagate));
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Atmos {
    /// Kind (air, particles, foreground), seed, foreground blur.
    #[uniform(0)]
    params: Vec4,
}

impl Material2d for Atmos {
    fn fragment_shader() -> ShaderRef {
        "embedded://kickback/atmosphere.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }

    // Premultiplied, so one pass can both tint (mist, ash) and add light (embers).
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
struct Foreground;

#[derive(Component)]
struct SeedBuilt;

fn spawn_particles(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<Atmos>>) {
    let quad = Mesh::from(Rectangle::new(6000.0, 6000.0));
    let count = quad.count_vertices();
    // atmosphere.wesl reads vertex colors, so every mesh with this material needs them.
    commands.spawn((
        FollowCamera,
        Mesh2d(meshes.add(quad.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; count]))),
        MeshMaterial2d(materials.add(Atmos { params: Vec4::new(PARTICLES, 0.0, 0.0, 0.0) })),
        Transform::from_xyz(0.0, 0.0, z::PARTICLES + 2.0),
    ));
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
        MeshMaterial2d(materials.add(Atmos { params: Vec4::new(AIR, seed, 0.0, 0.0) })),
        Transform::from_xyz(0.0, 0.0, z::SPLATS + 0.5),
    ));
    commands.spawn((
        SeedBuilt,
        Foreground,
        Mesh2d(meshes.add(foreground_mesh(map))),
        MeshMaterial2d(materials.add(Atmos { params: Vec4::new(FOREGROUND, seed, FG_BLUR, 0.0) })),
        Transform::from_xyz(0.0, 0.0, z::LIGHTS + 5.0),
    ));
}

fn follow_camera(
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    mut followers: Query<&mut Transform, (With<FollowCamera>, Without<MainCamera>)>,
    mut foreground: Query<&mut Transform, (With<Foreground>, Without<FollowCamera>, Without<MainCamera>)>,
) {
    let (cam, projection) = *camera;
    let cam = cam.translation.truncate();
    for mut t in &mut followers {
        t.translation.x = cam.x;
        t.translation.y = cam.y;
    }
    let Projection::Orthographic(ortho) = projection else { return };
    for mut t in &mut foreground {
        t.translation.x = cam.x * (1.0 - FG_PARALLAX);
        t.translation.y = cam.y + ortho.area.min.y + FG_BASE;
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

/// Soft shapes for the foreground. A strip vertex has UV (signed distance across, distance along) and
/// color (kind, half width, sun facing). An ellipse vertex has UV in radii and color (kind, smaller radius).
#[derive(Default)]
struct Soft {
    pos: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    color: Vec<[f32; 4]>,
}

impl Soft {
    fn vert(&mut self, p: Vec2, uv: Vec2, kind: f32, size: f32, lit: f32) {
        self.pos.push([p.x, p.y, 0.0]);
        self.uv.push(uv.into());
        self.color.push([kind, size, lit, 0.0]);
    }

    /// A strip along `pts` that tapers from `w0` to `w1` wide, grown by the blur on both sides.
    fn strip(&mut self, pts: &[Vec2], w0: f32, w1: f32) {
        let last = pts.len() - 1;
        let mut along = 0.0;
        let mut rows = Vec::new();
        for i in 0..=last {
            let dir = (pts[(i + 1).min(last)] - pts[i.saturating_sub(1)]).normalize();
            if i > 0 {
                along += pts[i].distance(pts[i - 1]);
            }
            let half = (w0 + (w1 - w0) * i as f32 / last as f32) * 0.5;
            let out = half + FG_BLUR;
            let side = dir.perp() * out;
            let lit = side.normalize().dot(SUN_DIR);
            rows.push((pts[i] - side, pts[i] + side, out, half, along, lit));
        }
        for r in rows.windows(2) {
            let (a, b) = (r[0], r[1]);
            let verts = [(a.0, -a.2, a.3, a.4, -a.5), (a.1, a.2, a.3, a.4, a.5), (b.1, b.2, b.3, b.4, b.5), (b.0, -b.2, b.3, b.4, -b.5)];
            for k in [0, 1, 2, 0, 2, 3] {
                let (p, u, half, along, lit) = verts[k];
                self.vert(p, Vec2::new(u, along), STRIP, half, lit.max(0.0));
            }
        }
    }

    fn ellipse(&mut self, center: Vec2, radii: Vec2) {
        let grow = Vec2::ONE + FG_BLUR / radii;
        let small = radii.min_element();
        let corners = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)];
        for k in [0, 1, 2, 0, 2, 3] {
            let c = corners[k] * grow;
            self.vert(center + c * radii, c, ELLIPSE, small, 0.0);
        }
    }

    fn blade(&mut self, rng: &mut fastrand::Rng, x: f32, height: f32, lean: f32, width: f32) {
        let pts: Vec<Vec2> = (0..=5)
            .map(|k| {
                let t = k as f32 / 5.0;
                Vec2::new(x + lean * t * t, -20.0 + (height + 20.0) * t)
            })
            .collect();
        self.strip(&pts, width * (0.8 + rng.f32() * 0.4), 0.0);
    }

    fn tuft(&mut self, rng: &mut fastrand::Rng, x: f32, spread: f32, count: usize, tall: f32) {
        for _ in 0..count {
            let bx = x + (rng.f32() - 0.5) * spread;
            let h = tall * (0.35 + rng.f32() * 0.65);
            let lean = (rng.f32() - 0.5) * h * 0.9 + (bx - x) * 0.3;
            let width = 9.0 + rng.f32() * 7.0;
            self.blade(rng, bx, h, lean, width);
        }
    }

    fn post(&mut self, rng: &mut fastrand::Rng, x: f32, height: f32, width: f32) -> Vec2 {
        let tilt = (rng.f32() - 0.5) * 0.35;
        let top = Vec2::new(x + tilt * height, height);
        self.strip(&[Vec2::new(x, -30.0), Vec2::new(x + tilt * height * 0.5, height * 0.5), top], width, width * 0.75);
        top
    }

    fn into_mesh(self) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uv)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.color)
    }
}

/// Dark shapes at the bottom of the screen. y = 0 is the screen bottom.
fn foreground_mesh(map: &Map) -> Mesh {
    let mut rng = fastrand::Rng::with_seed(map.seed ^ 0x666f_7265);
    let mut soft = Soft::default();
    let mut x = -1500.0 + rng.f32() * 600.0;
    let end = map.width * FG_PARALLAX + 1500.0;
    while x < end {
        let kind = rng.f32();
        if kind < 0.35 {
            let (count, tall) = (16 + rng.usize(..12), 150.0 + rng.f32() * 70.0);
            soft.ellipse(Vec2::new(x, -50.0), Vec2::new(220.0 + rng.f32() * 120.0, 85.0));
            soft.tuft(&mut rng, x, 200.0, count, tall);
        } else if kind < 0.6 {
            // Barbed wire between two posts.
            let gap = 340.0 + rng.f32() * 160.0;
            let (ha, hb) = (150.0 + rng.f32() * 50.0, 130.0 + rng.f32() * 50.0);
            let a = soft.post(&mut rng, x, ha, 16.0);
            let b = soft.post(&mut rng, x + gap, hb, 16.0);
            for k in 0..3 {
                let drop = k as f32 * 40.0;
                let (p, q) = (a - Vec2::Y * (drop + 6.0), b - Vec2::Y * (drop + 6.0));
                let sag = 20.0 + rng.f32() * 25.0;
                let pts: Vec<Vec2> = (0..=12)
                    .map(|i| {
                        let t = i as f32 / 12.0;
                        p.lerp(q, t) - Vec2::Y * sag * 4.0 * t * (1.0 - t)
                    })
                    .collect();
                soft.strip(&pts, 4.0, 4.0);
                for &c in pts.iter().skip(1).step_by(2) {
                    soft.strip(&[c - Vec2::new(8.0, 8.0), c + Vec2::new(8.0, 8.0)], 3.5, 3.5);
                    soft.strip(&[c - Vec2::new(8.0, -8.0), c + Vec2::new(8.0, -8.0)], 3.5, 3.5);
                }
            }
            soft.ellipse(Vec2::new(x + gap * 0.5, -50.0), Vec2::new(gap * 0.75, 70.0));
            soft.tuft(&mut rng, x + gap * 0.5, gap + 100.0, 14, 100.0);
        } else if kind < 0.8 {
            // Broken post with grass at its foot.
            let (height, width) = (230.0 + rng.f32() * 80.0, 30.0 + rng.f32() * 10.0);
            let top = soft.post(&mut rng, x, height, width);
            soft.strip(&[top - Vec2::new(0.0, 10.0), top + Vec2::new(14.0 + rng.f32() * 10.0, 28.0)], 14.0, 3.0);
            soft.ellipse(Vec2::new(x, -45.0), Vec2::new(170.0, 75.0));
            let count = 12 + rng.usize(..6);
            soft.tuft(&mut rng, x + 15.0, 150.0, count, 120.0);
        } else {
            // Sandbag wall.
            let bags = 4 + rng.usize(..3);
            for row in 0..3 {
                for k in 0..bags - row {
                    let bx = x + (k as f32 + row as f32 * 0.5) * 100.0;
                    soft.ellipse(Vec2::new(bx, 10.0 + row as f32 * 42.0), Vec2::new(58.0, 27.0 + rng.f32() * 5.0));
                }
            }
            soft.ellipse(Vec2::new(x + bags as f32 * 45.0, -50.0), Vec2::new(bags as f32 * 65.0, 70.0));
            soft.tuft(&mut rng, x - 50.0, 90.0, 8, 90.0);
        }
        x += 800.0 + rng.f32() * 1100.0;
    }
    soft.into_mesh()
}

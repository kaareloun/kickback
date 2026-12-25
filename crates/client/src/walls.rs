//! Light and shadow on the back walls of houses: the shadows of the soldiers, thrown by the lamps, fires and shots
//! round them, and the pale shafts that fall in through the windows.

use bevy::{
    camera::visibility::NoFrustumCulling,
    mesh::MeshVertexBufferLayoutRef,
    prelude::*,
    render::render_resource::{AsBindGroup, CompareFunction, RenderPipelineDescriptor, SpecializedMeshPipelineError},
    sprite_render::{AlphaMode2d, ExtendedMaterial2d, Material2dKey, Material2dPipeline, Material2dPlugin, MaterialExtension2d},
};
use kickback_sim::map::Map;

use crate::{
    Sim,
    camera::MainCamera,
    fx::{Additive, Batch, GlowMaterial, empty_mesh},
    glass::{Pane, panes_of},
    lighting::SceneLights,
    sight::Seen,
    soldier_view::{SoldierPose, SoldierRig},
    weather::{Daylight, Weather},
    z,
};

const SHADOWS: f32 = z::BACKDROPS + 1.5;
const SHAFTS: f32 = z::BACKDROPS + 1.6;
/// Lights that throw a shadow of one soldier.
const PER_SOLDIER: usize = 2;
/// How far light from a window moves to the left for each unit it falls. Must match terrain.wesl.
const SLANT: f32 = 0.45;
const SHAFT: f32 = 230.0;

type ShadowMaterial = ExtendedMaterial2d<ColorMaterial, Once>;

/// Each pixel takes one shadow at most, so the parts of a body do not darken it twice.
#[derive(AsBindGroup, TypePath, Clone)]
struct Once {}

impl MaterialExtension2d for Once {
    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let depth = descriptor.depth_stencil.as_mut().expect("2D meshes test depth");
        depth.depth_write_enabled = Some(true);
        depth.depth_compare = Some(CompareFunction::Greater);
        Ok(())
    }
}

pub struct WallsPlugin;

impl Plugin for WallsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(Material2dPlugin::<ShadowMaterial>::default()).add_systems(Startup, setup).add_systems(PostUpdate, (draw_shadows, draw_shafts));
    }
}

#[derive(Component)]
struct ShadowMesh;
#[derive(Component)]
struct ShaftMesh;

fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut shadows: ResMut<Assets<ShadowMaterial>>, mut glows: ResMut<Assets<GlowMaterial>>, mut images: ResMut<Assets<Image>>) {
    let base = ColorMaterial { texture: Some(images.add(crate::fx::soft_dot())), alpha_mode: AlphaMode2d::Blend, ..default() };
    commands.spawn((ShadowMesh, Mesh2d(meshes.add(empty_mesh())), MeshMaterial2d(shadows.add(ShadowMaterial { base: base.clone(), extension: Once {} })), Transform::from_xyz(0.0, 0.0, SHADOWS), NoFrustumCulling));
    let extension = Additive { after: z::LIGHTS + 0.2 - SHAFTS };
    commands.spawn((ShaftMesh, Mesh2d(meshes.add(empty_mesh())), MeshMaterial2d(glows.add(GlowMaterial { base, extension })), Transform::from_xyz(0.0, 0.0, SHAFTS), NoFrustumCulling));
}

/// Cuts a convex outline to a box.
fn clip(mut outline: Vec<Vec2>, (lo, hi): (Vec2, Vec2)) -> Vec<Vec2> {
    let sides: [(Vec2, f32); 4] = [(Vec2::X, lo.x), (Vec2::NEG_X, -hi.x), (Vec2::Y, lo.y), (Vec2::NEG_Y, -hi.y)];
    for (n, at) in sides {
        let points = std::mem::take(&mut outline);
        for (i, &a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            let (da, db) = (a.dot(n) - at, b.dot(n) - at);
            if da >= 0.0 {
                outline.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                outline.push(a.lerp(b, da / (da - db)));
            }
        }
    }
    outline
}

fn capsule(a: Vec2, b: Vec2, r: f32) -> Vec<Vec2> {
    let along = (b - a).normalize_or(Vec2::Y);
    let turn = |k: i32| Vec2::from_angle((k as f32 - 2.0) * std::f32::consts::FRAC_PI_4).rotate(along) * r;
    (0..5).map(|k| b + turn(k)).chain((0..5).map(|k| a - turn(k))).collect()
}

fn body(p: &SoldierPose) -> Vec<Vec<Vec2>> {
    let middle = (p.shoulders[0] + p.shoulders[1]) * 0.5;
    let gun = p.gun + Vec2::from_angle(p.gun_angle) * 30.0;
    let mut parts = vec![capsule(p.head, p.head + Vec2::Y * 0.1, 6.2), capsule(p.hips, p.neck, 5.4), capsule(p.neck, p.head, 3.0), capsule(p.gun, gun, 1.5)];
    parts.push(capsule(middle - Vec2::X * p.facing * 5.0, p.hips - Vec2::X * p.facing * 4.5, 3.6));
    for k in 0..2 {
        parts.push(capsule(p.shoulders[k], p.elbows[k], 2.5));
        parts.push(capsule(p.elbows[k], p.hands[k], 2.1));
        parts.push(capsule(p.hips, p.knees[k], 3.2));
        parts.push(capsule(p.knees[k], p.feet[k], 2.6));
    }
    parts
}

/// Where a point of the body falls on the wall. The feet of the shadow stay on the floor. It slides away from the light,
/// and stands taller the lower the light is.
fn cast(p: Vec2, light: Vec2, chest: Vec2, floor: f32) -> Vec2 {
    let tall = (1.05 + 38.0 / (light.y - floor).max(16.0)).min(2.1);
    let away = ((chest.x - light.x) * 0.55 + 7.0 * (chest.x - light.x).signum()).clamp(-80.0, 80.0);
    // The top leans further out than the feet.
    let up = (p.y - floor) / 45.0;
    Vec2::new(chest.x + (p.x - chest.x) * (0.9 + 0.2 * tall) + away * (0.45 + 0.55 * up), floor + (p.y - floor) * tall)
}

fn draw_shadows(
    sim: Res<Sim>,
    seen: Res<Seen>,
    lights: Res<SceneLights>,
    rigs: Query<(&SoldierRig, &SoldierPose)>,
    mesh: Single<&Mesh2d, With<ShadowMesh>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let map = &sim.0.map;
    let mut batch = Batch::default();
    for (rig, pose) in &rigs {
        if !seen.shows(rig.id) || !sim.0.soldier(rig.id).is_some_and(|s| s.alive) {
            continue;
        }
        let chest = pose.hips.lerp(pose.neck, 0.6);
        let Some(&wall) = map.backdrops.iter().find(|(lo, hi)| chest.cmpgt(*lo).all() && chest.cmplt(*hi).all()).filter(|_| map.roofed(chest)) else { continue };
        let floor = pose.feet[0].y.min(pose.feet[1].y) - 3.0;
        let mut near: Vec<(f32, Vec2)> = lights
            .0
            .iter()
            .filter_map(|&(pos, radius, color)| {
                let d = pos.distance(chest) / radius;
                let power = color.max_element() * (1.0 - d * d).max(0.0).powi(2) / (1.0 + 6.0 * d * d);
                (power > 0.25).then_some((power, pos))
            })
            .collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        let all: f32 = near.iter().map(|l| l.0).sum();
        let clear = near.into_iter().filter(|(_, pos)| map.raycast(*pos, chest).is_none());
        for (power, light) in clear.take(PER_SOLDIER) {
            // The more of the light comes from here, the deeper the shadow.
            let dark = 0.9 * (power / (power + 0.3)) * (power / all).sqrt();
            let color = Vec4::new(0.004, 0.005, 0.01, dark);
            for part in body(pose) {
                let part = clip(part.into_iter().map(|p| cast(p, light, chest, floor)).collect(), wall);
                for k in 1..part.len().saturating_sub(1) {
                    batch.quad([part[0], part[k], part[k + 1], part[k + 1]], [[0.5, 0.5]; 4], [color; 4]);
                }
            }
        }
    }
    if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
        batch.write(&mut mesh);
    }
}

fn draw_shafts(
    sim: Res<Sim>,
    time: Res<Time>,
    daylight: Res<Daylight>,
    weather: Res<Weather>,
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    mesh: Single<&Mesh2d, With<ShaftMesh>>,
    mut panes: Local<(Option<(u64, u32)>, Vec<Pane>)>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let map = &sim.0.map;
    let key = Some((map.seed, map.revision));
    if panes.0 != key {
        *panes = (key, panes_of(map));
    }
    let Projection::Orthographic(o) = camera.1 else { return };
    let (center, half) = (camera.0.translation.truncate(), o.area.size() * 0.5 + 260.0);
    let clear = (1.0 - 0.6 * weather.gloom) * (1.0 - 0.5 * weather.fog);
    let tint = daylight.sun() * clear * (0.15 + 0.07 * daylight.day) + Vec3::new(0.8, 0.88, 1.0) * weather.flash * 0.5;
    let t = time.elapsed_secs();
    let mut batch = Batch::default();
    for pane in panes.1.iter().filter(|p| ((p.min - center).abs()).cmplt(half).all()) {
        shaft(map, pane, tint, t, &mut batch);
    }
    if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
        batch.write(&mut mesh);
    }
}

fn shaft(map: &Map, pane: &Pane, tint: Vec3, t: f32, batch: &mut Batch) {
    const COLUMNS: usize = 6;
    let dir = Vec2::new(-SLANT, -1.0).normalize();
    let sides: Vec<(Vec2, Vec2, f32)> = (0..=COLUMNS)
        .map(|i| {
            let u = i as f32 / COLUMNS as f32;
            let from = Vec2::new(pane.min.x + (pane.max.x - pane.min.x) * u, pane.max.y - 4.0);
            let to = from + dir * SHAFT;
            let to = map.raycast(from, to).map_or(to, |h| h.point);
            // Darker behind the bar in the middle, and soft at both sides.
            let bar = 1.0 - 0.5 * (1.0 - ((u - 0.5).abs() * 7.0).min(1.0));
            (from, to, bar * (1.0 - (u * 2.0 - 1.0).abs().powi(3)))
        })
        .collect();
    for w in sides.windows(2) {
        let ((a, b, p), (c, d, q)) = (w[0], w[1]);
        for (n, m) in [(0.0, 0.3), (0.3, 1.0)] {
            let shade = |k: f32, side: f32| tint.extend(side * if k < 0.1 { 0.0 } else if k < 0.5 { 1.0 } else { 0.12 });
            batch.quad([a.lerp(b, n), c.lerp(d, n), c.lerp(d, m), a.lerp(b, m)], [[0.5, 0.5]; 4], [shade(n, p), shade(n, q), shade(m, q), shade(m, p)]);
        }
    }
    // Dust that turns over slowly in the light.
    let seed = pane.min.x * 0.37 + pane.min.y * 0.11;
    for k in 0..7 {
        let f = k as f32;
        let u = 0.5 + 0.42 * (seed + f * 2.4 + t * 0.11).sin();
        let v = (seed * 0.3 + f * 0.173 + t * (0.008 + 0.004 * (f * 1.7).sin())).fract();
        let from = Vec2::new(pane.min.x + (pane.max.x - pane.min.x) * u, pane.max.y);
        let at = from + dir * SHAFT * v + Vec2::new((t * 0.7 + f).sin(), (t * 0.5 + f * 2.0).cos()) * 3.0;
        let glint = 0.55 + 0.45 * (t * (0.8 + 0.2 * f) + f * 3.0).sin();
        if at.y > pane.min.y - 62.0 {
            batch.sprite(at, 2.2, (tint * 5.0).extend(glint * (v * 6.0).min(1.0) * (1.0 - v)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shadow_stays_inside_its_wall() {
        let wall = (Vec2::ZERO, Vec2::splat(100.0));
        let cut = clip(capsule(Vec2::new(-20.0, 50.0), Vec2::new(130.0, 50.0), 10.0), wall);
        assert!(cut.len() >= 4 && cut.iter().all(|p| p.x >= -1e-3 && p.x <= 100.001 && p.y >= 0.0 && p.y <= 100.0));
        assert!(clip(capsule(Vec2::new(-50.0, 50.0), Vec2::new(-20.0, 50.0), 10.0), wall).is_empty());
    }
}
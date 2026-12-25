use std::f32::consts::FRAC_PI_2;

use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d, Material2dPlugin};
use bevy::transform::TransformSystems;

#[path = "farland.rs"]
mod farland;

use kickback_sim::place::Place;

use crate::{Sim, camera::MainCamera, weather::{Biomes, Daylight, FarShell}, z};

/// Camera height at which the layers sit where they were generated. Must match background.wesl.
const CAM_REF_Y: f32 = 200.0;
const BOTTOM: f32 = -20000.0;
const SKY: f32 = 0.0;
const LAYER: f32 = 1.0;
const FIRE: f32 = 2.0;
const BATTLE: f32 = 3.0;
const WINDOWS: f32 = 4.0;
/// The lowest the bottom of the view goes. Must match LOWEST_VIEW in camera.rs.
const LOWEST_BOTTOM: f32 = 60.0;

pub struct BackgroundPlugin;

impl Plugin for BackgroundPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "background.wesl");
        app.add_plugins(Material2dPlugin::<Backdrop>::default())
            .add_systems(Update, ((spawn, apply_biomes).chain(), light_sky.run_if(resource_changed::<FarShell>)))
            .add_systems(PostUpdate, follow_camera.before(TransformSystems::Propagate));
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Backdrop {
    #[uniform(0)]
    color: LinearRgba,
    /// Kind (sky, layer, fire, battle, windows), parallax, haze, fire seed or layer ground height.
    #[uniform(0)]
    params: Vec4,
    /// How much it is day, night and dawn, see `Daylight`.
    #[uniform(0)]
    day: Vec4,
    /// The last far shell: where across the sky, when, how strong.
    #[uniform(0)]
    shell: Vec4,
    /// See `Biomes`.
    #[uniform(1)]
    biome: [Vec4; 6],
}

impl Material2d for Backdrop {
    fn fragment_shader() -> ShaderRef {
        "embedded://kickback/background.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        // The layers in front of the soldiers blend, so they leave no depth and the light pass does not touch them.
        // Masked meshes are drawn after the opaque terrain, so what a wall hides costs nothing.
        if self.params.x >= FIRE || self.params.y > 1.0 { AlphaMode2d::Blend } else { AlphaMode2d::Mask(0.5) }
    }
}

fn apply_biomes(biomes: Res<Biomes>, daylight: Res<Daylight>, fresh: Query<(), Added<Parallax>>, mut materials: ResMut<Assets<Backdrop>>) {
    if !biomes.is_changed() && !daylight.is_changed() && fresh.is_empty() {
        return;
    }
    for (_, m) in materials.iter_mut() {
        m.biome = biomes.0;
        m.day = Vec4::new(daylight.day, daylight.night, daylight.dawn, 0.0);
    }
}

fn light_sky(shell: Res<FarShell>, mut materials: ResMut<Assets<Backdrop>>) {
    for (_, m) in materials.iter_mut() {
        m.shell = Vec4::new(shell.side * 1500.0, shell.at, shell.power, 0.0);
    }
}

/// 0 moves with the camera, 1 is fixed to the world, more than 1 is in front of the world and moves faster.
#[derive(Component)]
struct Parallax(f32);

fn follow_camera(cameras: Query<(&Transform, &Projection), (With<MainCamera>, Without<Parallax>)>, mut layers: Query<(&Parallax, &mut Transform)>) {
    let Some((cam, projection)) = cameras.iter().next() else { return };
    let Projection::Orthographic(o) = projection else { return };
    let bottom = cam.translation.y + o.area.min.y;
    let cam = cam.translation.truncate() - Vec2::new(0.0, CAM_REF_Y);
    for (parallax, mut transform) in &mut layers {
        let offset = cam * (1.0 - parallax.0);
        transform.translation.x = offset.x;
        // The foreground hugs the bottom of the view. When the view climbs, the ground comes down to the bottom,
        // so the foreground drops away faster to keep clear of where soldiers stand.
        transform.translation.y = if parallax.0 > 1.0 { bottom - (bottom - LOWEST_BOTTOM).max(0.0) * (parallax.0 - 1.0) * 3.0 } else { offset.y };
    }
}

/// Which far land a map has: its own at the rail yard and the dam, the common one elsewhere.
fn land(place: Place) -> Place {
    if matches!(place, Place::Yard | Place::Dam) { place } else { Place::Hill }
}

fn spawn(
    mut commands: Commands,
    sim: Res<Sim>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<Backdrop>>,
    old: Query<Entity, With<Parallax>>,
    mut drawn: Local<Option<Place>>,
) {
    let place = land(Place::of(sim.0.map.seed));
    if drawn.replace(place) == Some(place) {
        return;
    }
    for layer in &old {
        commands.entity(layer).despawn();
    }
    let map_width = sim.0.map.width;
    let mut rng = fastrand::Rng::with_seed(sim.0.map.seed ^ 0x6261_636b);

    // Bevy draws meshes in the order of their ids. The nearest layer gets the first one, so it hides the others before
    // their pixels are worked out. The sky comes last.
    let mut handles: Vec<Handle<Mesh>> = (0..12).map(|_| meshes.reserve_handle()).collect();
    let mut put = |meshes: &mut Assets<Mesh>, mesh: Mesh| {
        let handle = handles.pop().unwrap();
        _ = meshes.insert(&handle, mesh);
        handle
    };
    let mut sky = Shape::default();
    sky.rect(-20000.0, -20000.0, 20000.0, 20000.0);
    commands.spawn((
        Parallax(0.0),
        Mesh2d(put(&mut meshes, sky.into_mesh())),
        MeshMaterial2d(materials.add(Backdrop { color: LinearRgba::BLACK, params: Vec4::new(SKY, 0.0, 0.0, 0.0), biome: [Vec4::ZERO; 6], day: Vec4::ZERO, shell: Vec4::ZERO })),
        Transform::from_xyz(0.0, 0.0, z::SKY),
    ));
    // The far battle, just in front of the ridge at parallax 0.12 so the fights sit on it.
    commands.spawn((
        Parallax(0.0),
        Mesh2d(meshes.add(Rectangle::new(40000.0, 40000.0))),
        MeshMaterial2d(materials.add(Backdrop { color: LinearRgba::BLACK, params: Vec4::new(BATTLE, 0.0, 0.0, 0.0), biome: [Vec4::ZERO; 6], day: Vec4::ZERO, shell: Vec4::ZERO })),
        Transform::from_xyz(0.0, 0.0, z::PARALLAX + 2.0 * 2.0 + 1.0),
    ));

    // Far to near. Each layer is darker and less hazy than the one behind it, so the ranges read as separate bands.
    let layers: [(f32, f32, [f32; 3], f32); 11] = [
        (0.03, 0.72, [0.06, 0.04, 0.045], 290.0),
        (0.07, 0.56, [0.05, 0.035, 0.04], 260.0),
        (0.12, 0.46, [0.035, 0.026, 0.03], 240.0),
        (0.18, 0.38, [0.02, 0.016, 0.02], 200.0),
        (0.25, 0.3, [0.016, 0.013, 0.019], 200.0),
        (0.33, 0.22, [0.012, 0.01, 0.017], 180.0),
        (0.42, 0.15, [0.01, 0.009, 0.017], 165.0),
        (0.52, 0.09, [0.008, 0.008, 0.015], 150.0),
        (0.64, 0.04, [0.006, 0.006, 0.013], 110.0),
        // In front of the soldiers. Heights count from the bottom of the view; no mist on them.
        (1.3, 0.0, [0.008, 0.007, 0.014], -1e5),
        (1.75, 0.0, [0.0022, 0.0022, 0.005], -1e5),
    ];
    for (i, (parallax, haze, color, ground)) in layers.into_iter().enumerate() {
        let x0 = -2500.0 * parallax.max(1.0);
        let x1 = parallax * map_width + 2500.0 * parallax.max(1.0);
        let mut shape = Shape::default();
        let mut fires = Vec::new();
        let mut windows = Shape::default();
        let own = farland::paint(place, i, &mut shape, &mut windows, &mut fires, &mut rng, x0, x1);
        match i {
            _ if own => {}
            0 => ridge(&mut shape, &mut rng, x0, x1, 290.0, 170.0, 700.0, None),
            1 => mountains(&mut shape, &mut rng, x0, x1),
            2 => ridge(&mut shape, &mut rng, x0, x1, 245.0, 130.0, 520.0, Some((14.0, 26.0, 0.5))),
            3 => city(&mut shape, &mut windows, &mut fires, &mut rng, x0, x1),
            4 => ridge(&mut shape, &mut rng, x0, x1, 205.0, 95.0, 460.0, Some((24.0, 42.0, 0.6))),
            5 => hills(&mut shape, &mut fires, &mut rng, x0, x1),
            6 => ridge(&mut shape, &mut rng, x0, x1, 170.0, 70.0, 380.0, Some((40.0, 70.0, 0.35))),
            7 => near(&mut shape, &mut rng, x0, x1),
            9 => foreground(&mut shape, &mut rng, x0, x1, 85.0, false),
            10 => foreground(&mut shape, &mut rng, x0, x1, 45.0, true),
            _ => ridge(&mut shape, &mut rng, x0, x1, 95.0, 55.0, 300.0, Some((45.0, 85.0, 0.15))),
        }
        let z = z::PARALLAX + i as f32 * 2.0;
        let z = if parallax > 1.0 { z::FOREGROUND + i as f32 } else { z };
        commands
            .spawn((
                Parallax(parallax),
                Mesh2d(put(&mut meshes, shape.into_mesh())),
                MeshMaterial2d(materials.add(Backdrop {
                    color: LinearRgba::rgb(color[0], color[1], color[2]),
                    params: Vec4::new(LAYER, parallax, haze, ground),
                    biome: [Vec4::ZERO; 6],
                    day: Vec4::ZERO,
                    shell: Vec4::ZERO,
                })),
                Transform::from_xyz(0.0, 0.0, z),
            ))
            .with_children(|layer| {
                if !windows.positions.is_empty() {
                    layer.spawn((
                        Mesh2d(meshes.add(windows.into_mesh())),
                        MeshMaterial2d(materials.add(Backdrop {
                            color: LinearRgba::BLACK,
                            params: Vec4::new(WINDOWS, parallax, 0.0, 0.0),
                            biome: [Vec4::ZERO; 6],
                            day: Vec4::ZERO,
                            shell: Vec4::ZERO,
                        })),
                        Transform::from_xyz(0.0, 0.0, 0.5),
                    ));
                }
                for (pos, size) in fires {
                    layer.spawn((
                        Mesh2d(meshes.add(Rectangle::from_size(size))),
                        MeshMaterial2d(materials.add(Backdrop {
                            color: LinearRgba::BLACK,
                            params: Vec4::new(FIRE, 0.0, 0.0, rng.f32() * 100.0),
                            biome: [Vec4::ZERO; 6],
                            day: Vec4::ZERO,
                            shell: Vec4::ZERO,
                        })),
                        // Behind its own layer, so roofs and hills hide the base of the flames.
                        Transform::from_xyz(pos.x, pos.y + size.y * 0.45, -1.0),
                    ));
                }
            });
    }
}

/// Smooth 1D value noise in 0..1.
fn noise(table: &[f32], x: f32) -> f32 {
    let i = x.floor();
    let f = x - i;
    let n = table.len() as i64;
    let a = table[(i as i64).rem_euclid(n) as usize];
    let b = table[(i as i64 + 1).rem_euclid(n) as usize];
    a + (b - a) * f * f * (3.0 - 2.0 * f)
}

fn fbm(table: &[f32], x: f32, octaves: u32) -> f32 {
    let (mut v, mut a, mut x) = (0.0, 0.5, x);
    for _ in 0..octaves {
        v += a * noise(table, x);
        x = x * 2.03 + 11.7;
        a *= 0.5;
    }
    v / (1.0 - 0.5f32.powi(octaves as i32))
}

fn table(rng: &mut fastrand::Rng) -> Vec<f32> {
    (0..512).map(|_| rng.f32()).collect()
}

fn mountains(shape: &mut Shape, rng: &mut fastrand::Rng, x0: f32, x1: f32) {
    let t = table(rng);
    let height = |x: f32| {
        let ridge = 1.0 - (2.0 * fbm(&t, x / 700.0, 5) - 1.0).abs();
        250.0 + 90.0 * fbm(&t, x / 2200.0 + 40.0, 2) + 170.0 * ridge * ridge
    };
    let pts: Vec<Vec2> = (0..=((x1 - x0) / 10.0) as i32).map(|i| x0 + i as f32 * 10.0).map(|x| Vec2::new(x, height(x))).collect();
    shape.profile(&pts, BOTTOM);
}

/// Rubble, rocks and grass just in front of the soldiers. The nearest one has tall weeds and now and then
/// a dead tree that leans up out of the view.
fn foreground(shape: &mut Shape, rng: &mut fastrand::Rng, x0: f32, x1: f32, base: f32, near: bool) {
    let t = table(rng);
    let height = |x: f32| base + 45.0 * fbm(&t, x / 260.0, 4) - 25.0;
    let pts: Vec<Vec2> = (0..=((x1 - x0) / 8.0) as i32).map(|i| x0 + i as f32 * 8.0).map(|x| Vec2::new(x, height(x))).collect();
    shape.profile(&pts, BOTTOM);
    let mut x = x0;
    while x < x1 {
        let g = height(x);
        let r = rng.f32();
        if r < 0.55 {
            // A tuft of grass.
            let reach = if near { 70.0 + rng.f32() * 110.0 } else { 25.0 + rng.f32() * 40.0 };
            for _ in 0..5 + rng.usize(..7) {
                let from = Vec2::new(x + rng.f32() * 26.0, g - 4.0);
                let lean = FRAC_PI_2 + (rng.f32() - 0.5) * 0.9;
                let len = reach * (0.5 + rng.f32() * 0.5);
                let mid = from + Vec2::from_angle(lean) * len * 0.55;
                let tip = mid + Vec2::from_angle(lean + (lean - FRAC_PI_2) * 0.8) * len * 0.45;
                shape.taper(from, mid, 4.0, 2.4);
                shape.taper(mid, tip, 2.4, 0.4);
            }
        } else if r < 0.8 {
            // A broken slab of concrete with rebar sticking out.
            let w = 30.0 + rng.f32() * 60.0;
            let h = 14.0 + rng.f32() * 26.0;
            let tilt = (rng.f32() - 0.5) * 0.5;
            let up = Vec2::from_angle(FRAC_PI_2 + tilt);
            let side = Vec2::new(up.y, -up.x);
            let a = Vec2::new(x, g - 8.0);
            shape.quad(a, a + side * w, a + side * w + up * h * (0.6 + rng.f32() * 0.4), a + up * h);
            for _ in 0..rng.usize(..3) {
                let from = a + side * w * rng.f32() + up * h * 0.6;
                shape.line(from, from + Vec2::from_angle(FRAC_PI_2 + (rng.f32() - 0.5) * 1.6) * (15.0 + rng.f32() * 25.0), 1.6);
            }
        } else {
            // A rock.
            let w = 20.0 + rng.f32() * 40.0;
            let h = w * (0.4 + rng.f32() * 0.3);
            let c = Vec2::new(x, g - 4.0);
            let n = 8;
            for k in 0..n {
                let a = std::f32::consts::PI * k as f32 / n as f32;
                let b = std::f32::consts::PI * (k + 1) as f32 / n as f32;
                let p = |a: f32| c + Vec2::new(a.cos() * w * 0.5, a.sin() * h);
                shape.tri(c, p(a), p(b));
            }
        }
        x += if near { 160.0 + rng.f32() * 420.0 } else { 70.0 + rng.f32() * 200.0 };
    }
}

/// A rolling ridge. With `pines` (min height, max height, share of ground covered) it carries a fir line.
fn ridge(shape: &mut Shape, rng: &mut fastrand::Rng, x0: f32, x1: f32, base: f32, rise: f32, scale: f32, pines: Option<(f32, f32, f32)>) {
    let t = table(rng);
    let height = |x: f32| base + rise * fbm(&t, x / scale, 5);
    let pts: Vec<Vec2> = (0..=((x1 - x0) / 10.0) as i32).map(|i| x0 + i as f32 * 10.0).map(|x| Vec2::new(x, height(x))).collect();
    shape.profile(&pts, BOTTOM);
    let Some((lo, hi, cover)) = pines else { return };
    let mut x = x0;
    while x < x1 {
        // Firs grow in stands with gaps between them.
        if fbm(&t, x / 900.0 + 70.0, 2) < cover + 0.25 {
            let h = lo + rng.f32() * (hi - lo);
            pine(shape, rng, Vec2::new(x, height(x) - 3.0), h);
            x += h * (0.18 + rng.f32() * 0.3);
        } else {
            x += hi;
        }
    }
}

fn pine(shape: &mut Shape, rng: &mut fastrand::Rng, base: Vec2, h: f32) {
    let w = h * (0.32 + rng.f32() * 0.1);
    shape.line(base, base + Vec2::new(0.0, h * 0.3), w * 0.12);
    let tiers = 4;
    for k in 0..tiers {
        let f = k as f32 / tiers as f32;
        let y = base.y + h * (0.15 + 0.62 * f);
        let half = w * 0.5 * (1.0 - f * 0.7);
        let top = base.y + h * (0.42 + 0.58 * (k + 1) as f32 / tiers as f32);
        shape.tri(Vec2::new(base.x - half, y), Vec2::new(base.x + half, y), Vec2::new(base.x, top));
    }
}

/// Panes of light in a far house. Whole floors stay dark, and a few neighbours burn together.
fn panes(windows: &mut Shape, rng: &mut fastrand::Rng, x0: f32, x1: f32, y0: f32, y1: f32) {
    let share = if rng.f32() < 0.35 { 0.0 } else { 0.05 + 0.16 * rng.f32() };
    let mut y = y0;
    while y + 7.0 < y1 {
        let mut run = 0;
        let mut x = x0 + 6.0;
        while x + 5.0 < x1 - 4.0 {
            if run == 0 && rng.f32() < share {
                run = 1 + rng.usize(..3);
            }
            if run > 0 {
                run -= 1;
                windows.rect(x, y, x + 4.2, y + 5.6);
            }
            x += 9.0;
        }
        y += 14.0;
    }
}

fn city(shape: &mut Shape, windows: &mut Shape, fires: &mut Vec<(Vec2, Vec2)>, rng: &mut fastrand::Rng, x0: f32, x1: f32) {
    let t = table(rng);
    let ground = |x: f32| 195.0 + 18.0 * fbm(&t, x / 300.0, 3);
    let pts: Vec<Vec2> = (0..=((x1 - x0) / 20.0) as i32).map(|i| x0 + i as f32 * 20.0).map(|x| Vec2::new(x, ground(x))).collect();
    shape.profile(&pts, BOTTOM);

    let mut fire_spots = Vec::new();
    let mut x = x0;
    while x < x1 {
        let base = ground(x) - 30.0;
        let r = rng.f32();
        if r < 0.42 {
            // Block, sometimes with a broken corner and roof boxes.
            let w = 50.0 + rng.f32() * 110.0;
            let h = 60.0 + rng.f32() * 150.0;
            let top = base + 30.0 + h;
            let mut tops = vec![Vec2::new(x, top), Vec2::new(x + w, top)];
            let mut lit = (x + w, top);
            if rng.bool() {
                let cut = w * (0.3 + rng.f32() * 0.4);
                let drop = 20.0 + rng.f32() * h * 0.5;
                lit = (x + w - cut, top - 8.0);
                tops = jagged(rng, x, x + w - cut, top, 6.0);
                tops.extend(jagged(rng, x + w - cut, x + w, top - drop, 14.0));
            }
            shape.profile(&tops, base);
            panes(windows, rng, x, lit.0, base + 52.0, lit.1);
            if rng.f32() < 0.4 {
                let bw = w * (0.15 + rng.f32() * 0.2);
                let bx = x + rng.f32() * (w - bw);
                shape.rect(bx, top - 2.0, bx + bw, top + 8.0 + rng.f32() * 14.0);
            }
            if rng.f32() < 0.25 {
                let ax = x + w * rng.f32();
                shape.line(Vec2::new(ax, top), Vec2::new(ax + rng.f32() * 6.0 - 3.0, top + 30.0 + rng.f32() * 40.0), 1.8);
            }
            x += w;
        } else if r < 0.58 {
            // Broken tower with exposed beams.
            let w = 40.0 + rng.f32() * 45.0;
            let top = base + 30.0 + 200.0 + rng.f32() * 130.0;
            let tops = jagged(rng, x, x + w, top, 55.0);
            shape.profile(&tops, base);
            panes(windows, rng, x, x + w, base + 60.0, top - 90.0);
            for _ in 0..2 + rng.usize(..3) {
                let bx = x + rng.f32() * w;
                let a = FRAC_PI_2 + (rng.f32() - 0.5) * 1.1;
                let len = 15.0 + rng.f32() * 40.0;
                let from = Vec2::new(bx, top - 40.0);
                shape.line(from, from + Vec2::from_angle(a) * len, 2.2);
            }
            x += w;
        } else if r < 0.75 {
            // Factory with a sawtooth roof and chimneys.
            let w = 120.0 + rng.f32() * 120.0;
            let top = base + 30.0 + 50.0 + rng.f32() * 50.0;
            let teeth = 3 + rng.usize(..4);
            let tw = w / teeth as f32;
            let mut tops = Vec::new();
            for k in 0..teeth {
                let tx = x + k as f32 * tw;
                tops.extend([Vec2::new(tx, top), Vec2::new(tx + tw * 0.75, top + 22.0), Vec2::new(tx + tw * 0.75, top)]);
            }
            tops.push(Vec2::new(x + w, top));
            shape.profile(&tops, base);
            for _ in 0..1 + rng.usize(..3) {
                let cx = x + 15.0 + rng.f32() * (w - 30.0);
                let cw = 9.0 + rng.f32() * 9.0;
                let ch = 140.0 + rng.f32() * 200.0;
                let lean = (rng.f32() - 0.5) * 6.0;
                shape.quad(
                    Vec2::new(cx - cw, top),
                    Vec2::new(cx + cw, top),
                    Vec2::new(cx + cw * 0.7 + lean, top + ch),
                    Vec2::new(cx - cw * 0.7 + lean, top + ch),
                );
                shape.rect(cx - cw * 0.85 + lean, top + ch - 8.0, cx + cw * 0.85 + lean, top + ch - 3.0);
            }
            x += w;
        } else if r < 0.8 {
            crane(shape, rng, x + 20.0, base + 30.0);
            x += 40.0;
        } else {
            // Rubble gap. Some of them burn.
            let w = 50.0 + rng.f32() * 110.0;
            let h = 10.0 + rng.f32() * 30.0;
            let pts: Vec<Vec2> = (0..=8)
                .map(|k| {
                    let f = k as f32 / 8.0;
                    Vec2::new(x + f * w, base + 30.0 + h * (f * std::f32::consts::PI).sin() * (0.6 + rng.f32() * 0.4))
                })
                .collect();
            shape.profile(&pts, base);
            fire_spots.push(Vec2::new(x + w * 0.5, base + 30.0 + h * 0.6));
            x += w;
        }
        x += if rng.f32() < 0.25 { 20.0 + rng.f32() * 80.0 } else { rng.f32() * 12.0 };
    }

    // Only spots the camera can see: the layer scrolls over about parallax * map width.
    fire_spots.retain(|p| p.x > -500.0 && p.x < 1900.0);
    rng.shuffle(&mut fire_spots);
    for spot in fire_spots.into_iter().take(3) {
        let s = 0.8 + rng.f32() * 0.5;
        fires.push((spot, Vec2::new(380.0, 640.0) * s));
    }
}

fn crane(shape: &mut Shape, rng: &mut fastrand::Rng, x: f32, base: f32) {
    let h = 230.0 + rng.f32() * 90.0;
    let w = 12.0;
    let (l, r) = (x - w / 2.0, x + w / 2.0);
    shape.line(Vec2::new(l, base), Vec2::new(l, base + h), 2.0);
    shape.line(Vec2::new(r, base), Vec2::new(r, base + h), 2.0);
    let mut y = base;
    while y < base + h - 14.0 {
        shape.line(Vec2::new(l, y), Vec2::new(r, y + 14.0), 1.3);
        y += 14.0;
    }
    let top = Vec2::new(x, base + h);
    let dir = if rng.bool() { 1.0 } else { -1.0 };
    let len = 140.0 + rng.f32() * 90.0;
    // Some jibs hang broken.
    let droop = if rng.f32() < 0.4 { -0.5 - rng.f32() * 0.5 } else { 0.0 };
    let tip = top + Vec2::new(dir * len, droop * len);
    shape.line(top, tip, 3.0);
    shape.line(top + Vec2::new(0.0, 4.0), tip + Vec2::new(0.0, 2.0), 1.4);
    shape.line(top, top - Vec2::new(dir * 45.0, 0.0), 3.0);
    shape.rect(top.x - dir * 45.0 - 8.0, top.y - 12.0, top.x - dir * 45.0 + 8.0, top.y);
    shape.line(top + Vec2::new(0.0, 30.0), tip, 1.0);
    shape.line(top + Vec2::new(0.0, 30.0), top - Vec2::new(dir * 45.0, 0.0), 1.0);
    shape.line(top, top + Vec2::new(0.0, 30.0), 2.0);
    shape.line(tip, tip - Vec2::new(0.0, 40.0 + rng.f32() * 60.0), 0.9);
}

fn jagged(rng: &mut fastrand::Rng, x0: f32, x1: f32, top: f32, depth: f32) -> Vec<Vec2> {
    let n = 3 + ((x1 - x0) / 9.0) as usize;
    (0..=n)
        .map(|k| Vec2::new(x0 + (x1 - x0) * k as f32 / n as f32, top - rng.f32() * depth))
        .collect()
}

fn hills(shape: &mut Shape, fires: &mut Vec<(Vec2, Vec2)>, rng: &mut fastrand::Rng, x0: f32, x1: f32) {
    let t = table(rng);
    let height = |x: f32| 170.0 + 90.0 * fbm(&t, x / 650.0, 4);
    let pts: Vec<Vec2> = (0..=((x1 - x0) / 12.0) as i32).map(|i| x0 + i as f32 * 12.0).map(|x| Vec2::new(x, height(x))).collect();
    shape.profile(&pts, BOTTOM);

    let mut x = x0 + rng.f32() * 100.0;
    while x < x1 {
        let n = 1 + rng.usize(..3);
        for _ in 0..n {
            let tx = x + rng.f32() * 60.0;
            let base = Vec2::new(tx, height(tx) - 4.0);
            let len = 30.0 + rng.f32() * 35.0;
            let angle = FRAC_PI_2 + (rng.f32() - 0.5) * 0.25;
            tree(shape, rng, base, angle, len, 3.0 + len * 0.05, 4);
        }
        x += 120.0 + rng.f32() * 420.0;
    }

    let mut prev: Option<[Vec2; 2]> = None;
    let mut x = x0 + rng.f32() * 300.0;
    while x < x1 {
        let base = Vec2::new(x, height(x) - 6.0);
        let tips = pylon(shape, rng, base);
        if let (Some(a), Some(b)) = (prev, tips) {
            for k in 0..2 {
                wire(shape, a[k], b[k], 18.0 + rng.f32() * 18.0);
            }
        }
        prev = tips;
        x += 600.0 + rng.f32() * 350.0;
    }

    for _ in 0..2 {
        let fx = 200.0 + rng.f32() * 2200.0;
        let s = 1.0 + rng.f32() * 0.3;
        fires.push((Vec2::new(fx, height(fx) - 2.0), Vec2::new(420.0, 720.0) * s));
    }
}

fn tree(shape: &mut Shape, rng: &mut fastrand::Rng, from: Vec2, angle: f32, len: f32, width: f32, depth: u32) {
    let to = from + Vec2::from_angle(angle) * len;
    shape.taper(from, to, width, width * 0.65);
    if depth == 0 {
        return;
    }
    for _ in 0..1 + rng.usize(..3) {
        let a = angle + (rng.f32() - 0.5) * 1.5;
        // Bend branches back up a little, like real dead trees.
        let a = a + (FRAC_PI_2 - a) * 0.2;
        let len = len * (0.55 + rng.f32() * 0.25);
        tree(shape, rng, to, a, len, width * 0.62, depth - 1);
    }
}

/// A lattice power pylon. Returns its two wire tips, or none when it is broken.
fn pylon(shape: &mut Shape, rng: &mut fastrand::Rng, base: Vec2) -> Option<[Vec2; 2]> {
    let h = 150.0 + rng.f32() * 50.0;
    let broken = rng.f32() < 0.3;
    let tilt = if broken { (rng.f32() - 0.5) * 0.5 } else { 0.0 };
    let up = Vec2::from_angle(FRAC_PI_2 + tilt);
    let side = Vec2::new(up.y, -up.x);
    let at = |f: f32, s: f32| base + up * (h * f) + side * (s * (18.0 * (1.0 - f) + 4.0));
    let top_f = if broken { 0.5 + rng.f32() * 0.25 } else { 1.0 };
    shape.line(at(0.0, -1.0), at(top_f, -1.0), 2.2);
    shape.line(at(0.0, 1.0), at(top_f, 1.0), 2.2);
    let mut f = 0.0;
    while f + 0.12 <= top_f {
        shape.line(at(f, -1.0), at(f + 0.12, 1.0), 1.0);
        shape.line(at(f, 1.0), at(f + 0.12, -1.0), 1.0);
        f += 0.12;
    }
    if broken {
        return None;
    }
    let arms = [(0.78, 30.0), (0.93, 22.0)];
    let mut tips = [Vec2::ZERO; 2];
    for (k, (f, half)) in arms.into_iter().enumerate() {
        let c = at(f, 0.0);
        shape.line(c - side * half, c + side * half, 2.0);
        shape.line(c - side * half, at(f + 0.05, 0.0), 1.0);
        shape.line(c + side * half, at(f + 0.05, 0.0), 1.0);
        tips[k] = c + side * half - up * 4.0;
    }
    shape.line(at(1.0, 0.0), at(1.08, 0.0), 1.5);
    Some(tips)
}

fn wire(shape: &mut Shape, a: Vec2, b: Vec2, sag: f32) {
    let n = 24;
    let point = |k: usize| {
        let f = k as f32 / n as f32;
        a.lerp(b, f) - Vec2::new(0.0, sag * 4.0 * f * (1.0 - f))
    };
    for k in 0..n {
        shape.line(point(k), point(k + 1), 0.9);
    }
}

fn near(shape: &mut Shape, rng: &mut fastrand::Rng, x0: f32, x1: f32) {
    let t = table(rng);
    let height = |x: f32| 150.0 + 75.0 * fbm(&t, x / 420.0, 4);
    let pts: Vec<Vec2> = (0..=((x1 - x0) / 10.0) as i32).map(|i| x0 + i as f32 * 10.0).map(|x| Vec2::new(x, height(x))).collect();
    shape.profile(&pts, BOTTOM);

    let mut x = x0;
    while x < x1 {
        let r = rng.f32();
        if r < 0.4 {
            // Broken fence run with sagging barbed wire.
            let posts = 3 + rng.usize(..6);
            let mut last: Option<Vec2> = None;
            for _ in 0..posts {
                let lean = (rng.f32() - 0.5) * 0.35;
                let h = 22.0 + rng.f32() * 14.0;
                let base = Vec2::new(x, height(x) - 6.0);
                let top = base + Vec2::from_angle(FRAC_PI_2 + lean) * h;
                shape.taper(base, top, 3.2, 2.4);
                if let Some(prev) = last
                    && rng.f32() < 0.8
                {
                    wire(shape, prev, top, 3.0 + rng.f32() * 6.0);
                    wire(shape, prev - Vec2::new(0.0, 10.0), top - Vec2::new(0.0, 10.0), 2.0 + rng.f32() * 5.0);
                }
                last = Some(top);
                x += 28.0 + rng.f32() * 14.0;
            }
        } else if r < 0.6 {
            // Steel tank trap: three crossed beams.
            let s = 12.0 + rng.f32() * 6.0;
            let c = Vec2::new(x, height(x) + s * 0.6);
            shape.line(c - Vec2::new(s, s), c + Vec2::new(s, s), 3.0);
            shape.line(c - Vec2::new(-s, s), c + Vec2::new(-s, s), 3.0);
            shape.line(c - Vec2::new(0.0, s * 1.1), c + Vec2::new(s * 0.2, s * 1.1), 3.0);
        } else if r < 0.75 {
            // Leaning telegraph pole.
            let base = Vec2::new(x, height(x) - 8.0);
            let up = Vec2::from_angle(FRAC_PI_2 + (rng.f32() - 0.5) * 0.3);
            let h = 90.0 + rng.f32() * 40.0;
            shape.taper(base, base + up * h, 5.0, 3.5);
            let side = Vec2::new(up.y, -up.x);
            let arm = base + up * (h - 10.0);
            shape.line(arm - side * 16.0, arm + side * 16.0, 2.5);
        } else {
            // Dead stump with a couple of snapped branches.
            let base = Vec2::new(x, height(x) - 4.0);
            let (angle, len) = (FRAC_PI_2 + (rng.f32() - 0.5) * 0.3, 18.0 + rng.f32() * 16.0);
            tree(shape, rng, base, angle, len, 6.0, 2);
        }
        x += 80.0 + rng.f32() * 260.0;
    }
}

#[derive(Default)]
struct Shape {
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
}

impl Shape {
    fn quad(&mut self, a: Vec2, b: Vec2, c: Vec2, d: Vec2) {
        let i = self.positions.len() as u32;
        self.positions.extend([a, b, c, d].map(|p| [p.x, p.y, 0.0]));
        self.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
    }

    fn tri(&mut self, a: Vec2, b: Vec2, c: Vec2) {
        self.quad(a, b, c, c);
    }

    fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.quad(Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1));
    }

    fn taper(&mut self, a: Vec2, b: Vec2, wa: f32, wb: f32) {
        let n = (b - a).normalize_or_zero().perp() * 0.5;
        self.quad(a - n * wa, a + n * wa, b + n * wb, b - n * wb);
    }

    fn line(&mut self, a: Vec2, b: Vec2, width: f32) {
        self.taper(a, b, width, width);
    }

    /// Fills from a top outline down to `bottom`.
    fn profile(&mut self, top: &[Vec2], bottom: f32) {
        for w in top.windows(2) {
            self.quad(Vec2::new(w[0].x, bottom), Vec2::new(w[1].x, bottom), w[1], w[0]);
        }
    }

    fn into_mesh(self) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
            .with_inserted_indices(Indices::U32(self.indices))
    }
}
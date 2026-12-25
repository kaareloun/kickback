//! The right side of the loadout menu: the gun from close by, its numbers and the parts that go on it.

use bevy::{
    camera::{RenderTarget, ScalingMode, primitives::MeshAabb, visibility::RenderLayers},
    core_pipeline::tonemapping::Tonemapping,
    picking::hover::Hovered,
    prelude::*,
    render::render_resource::TextureFormat,
};
use kickback_sim::{
    Mods, Soldier, WeaponKind, WeaponState,
    bots::{HEARD, HEARD_QUIET},
    shop,
    weapons::WeaponStats,
};

use crate::{
    LocalPlayer, Sim,
    guns::GunArt,
    progress::Profile,
    shop_ui::{DIM, FAINT, INK, PANEL, Press, ShopButton, ShopOpen, caps, keycap, section_head, shop_row, text},
    soldier_view::SoldierMaterial,
};

const LAYER: usize = 6;
const PICTURE: UVec2 = UVec2::new(1280, 440);
const UP: Color = Color::srgb(0.5, 0.78, 0.42);
const DOWN: Color = Color::srgb(0.9, 0.36, 0.28);
pub const PART_KEYS: [(KeyCode, &str); 4] = [(KeyCode::KeyY, "Y"), (KeyCode::KeyU, "U"), (KeyCode::KeyI, "I"), (KeyCode::KeyO, "O")];

pub struct BenchPlugin;

impl Plugin for BenchPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Bench>().add_systems(Startup, setup).add_systems(Update, (keep_fits, show));
    }
}

/// Which of the two guns lies on the bench.
#[derive(Resource, Default)]
pub struct Bench {
    pub sidearm: bool,
    picture: Handle<Image>,
}

impl Bench {
    pub fn gun(&self, primary: Option<WeaponKind>, secondary: WeaponKind) -> WeaponKind {
        primary.filter(|_| !self.sidearm).unwrap_or(secondary)
    }
}

#[derive(Component)]
struct BenchGun;

#[derive(Component)]
struct BenchCamera;

fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>, mut materials: ResMut<Assets<SoldierMaterial>>, mut bench: ResMut<Bench>) {
    bench.picture = images.add(Image::new_target_texture(PICTURE.x, PICTURE.y, TextureFormat::Rgba8UnormSrgb, None));
    commands.spawn((
        BenchCamera,
        Camera2d,
        Camera { order: -2, is_active: false, clear_color: Color::NONE.into(), ..default() },
        RenderTarget::Image(bench.picture.clone().into()),
        Projection::Orthographic(OrthographicProjection { scaling_mode: ScalingMode::FixedHorizontal { viewport_width: 60.0 }, ..OrthographicProjection::default_2d() }),
        Tonemapping::None,
        Msaa::Off,
        RenderLayers::layer(LAYER),
    ));
    commands.spawn((BenchGun, Mesh2d::default(), MeshMaterial2d(materials.add(SoldierMaterial::studio())), Transform::default(), RenderLayers::layer(LAYER)));
}

/// The soldier in the game always gets the parts picked in the menu.
fn keep_fits(mut sim: ResMut<Sim>, me: Res<LocalPlayer>, profile: Res<Profile>) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    let wrong: Vec<WeaponKind> = WeaponKind::EVERY.into_iter().filter(|&k| s.fits[k as usize] != profile.fits[k as usize]).collect();
    for kind in wrong {
        let _ = shop::fit(&mut sim.0, me.0, kind, profile.fits[kind as usize]);
    }
}

/// Draws the gun into the picture while the menu is open. A new gun or part swings in.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn show(
    open: Res<ShopOpen>,
    bench: Res<Bench>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    profile: Res<Profile>,
    time: Res<Time>,
    mut art: ResMut<GunArt>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SoldierMaterial>>,
    camera: Single<(&mut Camera, &mut Projection, &mut Transform), With<BenchCamera>>,
    gun: Single<(&mut Mesh2d, &MeshMaterial2d<SoldierMaterial>, &mut Transform), (With<BenchGun>, Without<BenchCamera>)>,
    mut shown: Local<Option<(WeaponKind, Mods)>>,
    mut age: Local<f32>,
) {
    let (mut camera, mut projection, mut eye) = camera.into_inner();
    if camera.is_active != open.0 {
        camera.is_active = open.0;
    }
    let Some(s) = sim.0.soldier(me.0).filter(|_| open.0) else { return };
    let (primary, secondary) = picked(s);
    let kind = bench.gun(primary, secondary);
    let now = (kind, profile.fits[kind as usize]);
    let (mut mesh, material, mut at) = gun.into_inner();
    if *shown != Some(now) {
        (*shown, *age) = (Some(now), 0.0);
        mesh.0 = art.whole(&mut meshes, now);
        if let Some(mut m) = materials.get_mut(&material.0) {
            *m = SoldierMaterial::studio();
        }
        if let Some(b) = meshes.get(&mesh.0).and_then(|m| m.get_aabb())
            && let Projection::Orthographic(p) = &mut *projection
        {
            let wide = (b.half_extents.x * 2.24).max(b.half_extents.y * 2.5 * PICTURE.x as f32 / PICTURE.y as f32).max(30.0);
            p.scaling_mode = ScalingMode::FixedHorizontal { viewport_width: wide };
            eye.translation = Vec3::new(b.center.x, b.center.y, eye.translation.z);
        }
    }
    *age += time.delta_secs();
    let swing = (-*age * 7.0).exp();
    at.rotation = Quat::from_rotation_z(0.05 * swing * (*age * 16.0).cos() + 0.008 * (time.elapsed_secs() * 0.7).sin());
    at.translation.y = -3.0 * swing;
}

/// The gear in hand, or of the next life for a man who is down.
pub fn picked(s: &Soldier) -> (Option<WeaponKind>, WeaponKind) {
    if s.alive { (s.has_primary().then_some(s.weapon.kind), s.secondary.kind) } else { ((s.kit.primary != WeaponKind::Pistol).then_some(s.kit.primary), s.kit.secondary) }
}

/// What a part does to the gun: better first, then worse.
fn effects(m: Mods) -> (&'static str, &'static str) {
    match m {
        Mods::SIGHT => ("AIMED SHOTS", "HIP SHOTS"),
        Mods::BARREL => ("RANGE, FASTER BULLETS", "RUN SPEED"),
        Mods::SUPPRESSOR => ("QUIET, NO FLASH", "RANGE"),
        _ => ("LESS KICK", "RELOAD SPEED"),
    }
}

/// Rows of the numbers: name, how full the bar is for these stats (1 is the best gun), and the raw number.
type Row = (&'static str, fn(&WeaponStats, Mods) -> f32, bool);

const ROWS: [Row; 7] = [
    ("RANGE", |s, _| s.range, true),
    ("AIMED SHOTS", |s, _| s.spread * s.aimed, false),
    ("HIP SHOTS", |s, _| s.spread, false),
    ("KICK", |s, _| s.kick, false),
    ("RELOAD", |s, _| s.reload, false),
    ("RUN SPEED", |s, _| s.carry, true),
    ("NOISE", |_, m| if m.has(Mods::SUPPRESSOR) { HEARD_QUIET } else { HEARD }, false),
];

pub fn column(p: &mut ChildSpawnerCommands, bench: &Bench, primary: Option<WeaponKind>, secondary: WeaponKind, mods: Mods, accent: Color) {
    let kind = bench.gun(primary, secondary);
    section_head(p, "PARTS", "", accent, |p| {
        for (gun, sidearm) in primary.map(|g| (g, false)).into_iter().chain([(secondary, true)]) {
            let active = gun == kind;
            p.spawn((
                ShopButton(Press::Bench(sidearm), INK.with_alpha(0.08), Color::NONE),
                Hovered::default(),
                Node { padding: UiRect::axes(px(6), px(1)), border: UiRect::bottom(px(2)), ..default() },
                BorderColor::all(if active { accent } else { Color::NONE }),
                BackgroundColor(Color::NONE),
            ))
            .with_child((caps(gun.stats().name.to_uppercase(), 11.0, if active { INK } else { DIM }), TextLayout::no_wrap()));
        }
    });
    p.spawn((Node { width: percent(100), aspect_ratio: Some(PICTURE.x as f32 / PICTURE.y as f32), margin: UiRect::bottom(px(2)), ..default() }, BackgroundColor(PANEL.with_alpha(0.5))))
        .with_child((ImageNode::new(bench.picture.clone()), Node { width: percent(100), height: percent(100), ..default() }));

    let plain = kind.stats();
    let fitted = WeaponState { mods, ..WeaponState::new(kind) }.stats();
    p.spawn((Node { flex_direction: FlexDirection::Column, row_gap: px(5), padding: UiRect::axes(px(12), px(10)), margin: UiRect::bottom(px(2)), ..default() }, BackgroundColor(PANEL.with_alpha(0.35)))).with_children(|p| {
        for (name, of, more) in ROWS {
            let best = WeaponKind::PRIMARIES.iter().chain(&WeaponKind::SECONDARIES).map(|k| of(&k.stats(), Mods::NONE)).fold(if more { 0.0 } else { f32::MAX }, if more { f32::max } else { f32::min });
            // The best gun with the best part still fits in the bar.
            let full = |v: f32| (0.62 * if more { v / best } else { best / v.max(1e-4) }).clamp(0.03, 1.0);
            let (before, after) = (of(&plain, Mods::NONE), of(&fitted, mods));
            let change = after / before - 1.0;
            let better = (change > 0.0) == more;
            let (low, high) = (full(before).min(full(after)), full(before).max(full(after)));
            p.spawn(Node { align_items: AlignItems::Center, column_gap: px(12), height: px(13), ..default() }).with_children(|p| {
                p.spawn((Node { width: px(92), ..default() }, caps(name, 10.0, DIM)));
                p.spawn((Node { flex_grow: 1.0, height: px(4), ..default() }, BackgroundColor(FAINT))).with_children(|p| {
                    p.spawn((Node { width: percent(low * 100.0), height: percent(100), ..default() }, BackgroundColor(INK.with_alpha(0.8))));
                    p.spawn((Node { width: percent((high - low) * 100.0), height: percent(100), ..default() }, BackgroundColor(if better { UP } else { DOWN })));
                });
                p.spawn(Node { width: px(56), ..default() }).with_children(|p| {
                    if change.abs() > 0.005 {
                        arrow(p, better, format!("{:.0}%", change.abs() * 100.0), 11.0);
                    }
                });
            });
        }
    });

    let mut any = false;
    for (m, (_, key)) in Mods::EVERY.into_iter().zip(PART_KEYS).filter(|(m, _)| kind.takes(*m)) {
        any = true;
        let on = mods.has(m);
        let (good, bad) = effects(m);
        shop_row(p, on, Some(Press::Fit(kind, m)), accent).with_children(|p| {
            p.spawn((Node { width: px(28), ..default() }, children![keycap(key, DIM)]));
            p.spawn(Node { flex_grow: 1.0, flex_basis: px(0), min_width: px(0), flex_direction: FlexDirection::Column, row_gap: px(1), ..default() }).with_children(|p| {
                p.spawn((text(m.name(), 17.0, INK), TextLayout::no_wrap()));
                p.spawn(Node { column_gap: px(14), ..default() }).with_children(|p| {
                    arrow(p, true, good.to_string(), 10.0);
                    arrow(p, false, bad.to_string(), 10.0);
                });
            });
            p.spawn(caps(if on { "ON" } else { "FIT" }, 11.0, if on { INK } else { DIM }));
        });
    }
    if !any {
        p.spawn((Node { padding: UiRect::axes(px(12), px(10)), ..default() }, BackgroundColor(PANEL.with_alpha(0.35)))).with_child(caps("NO PARTS FIT THIS GUN", 11.0, DIM));
    }
}

fn arrow(p: &mut ChildSpawnerCommands, up: bool, label: String, size: f32) {
    let color = if up { UP } else { DOWN };
    p.spawn(Node { align_items: AlignItems::Center, column_gap: px(4), ..default() }).with_children(|p| {
        p.spawn(text(if up { "\u{25b2}" } else { "\u{25bc}" }, size + 1.0, color));
        p.spawn((caps(label, size, color), TextLayout::no_wrap()));
    });
}

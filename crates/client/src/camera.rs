use bevy::{
    camera::{Hdr, RenderTarget, ScalingMode, visibility::RenderLayers},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    input::mouse::{AccumulatedMouseScroll, MouseScrollUnit},
    post_process::bloom::{Bloom, BloomCompositeMode, BloomPrefilter},
    prelude::*,
    render::render_resource::TextureFormat,
    window::PrimaryWindow,
};

use kickback_sim::{Event, PlayerId};

use crate::{
    LocalPlayer, PrevPositions, Sim, SimEvent,
    graphics::Graphics,
    lerp_pos,
    progress::{Award, AwardKind},
};

const LOOK_AHEAD: f32 = 0.38;
/// Extra look-ahead and zoom while aiming down the sights.
const AIM_LOOK: f32 = 0.22;
const AIM_ZOOM: f32 = 0.08;
/// The camera never shows the ground below this height.
const LOWEST_VIEW: f32 = 60.0;
/// The followed soldier stands this share of the view height under the centre: more battlefield, less earth.
const FRAME_UP: f32 = 0.2;
const FOLLOW_RATE: f32 = 9.0;
const SHAKE_DECAY: f32 = 1.5;
const SHAKE_OFFSET: f32 = 30.0;
const SHAKE_ANGLE: f32 = 0.035;
const SWITCH_SECS: f32 = 1.5;
/// How much wider the view gets at the height of an artillery strike.
const BLAST_PULL: f32 = 0.9;
/// Seconds the camera stays where you died, before it moves to your killer or a teammate.
const DEATH_HOLD: f32 = 1.3;
/// Seconds the camera then stays on your killer before it moves to a teammate.
const KILL_CAM: f32 = 3.0;
/// While dead, the camera glides to a new target this slowly instead of jumping.
const GLIDE_RATE: f32 = 3.0;
const GLIDE_SECS: f32 = 1.4;
/// A new life starts this much closer in, and the view settles back out over `ARRIVE_SECONDS`.
const ARRIVE_ZOOM: f32 = 0.12;
const ARRIVE_SECONDS: f32 = 0.9;
/// How much wider the view gets in the break after a round.
const ROUND_PULL: f32 = 0.45;
/// Game speed right after the round-deciding moment. It eases back to full over `SLOW_SECONDS`.
const SLOW_SPEED: f32 = 0.25;
const SLOW_SECONDS: f32 = 2.2;
/// Real seconds a kill freezes the game. Each kill in a chain adds a little.
const HITSTOP: f32 = 0.045;
const SCREEN_LAYER: usize = 1;

#[derive(Component)]
pub struct MainCamera;

/// How much of the world the view shows across, whatever the window size. Set with the mouse wheel or in the menu.
#[derive(Resource)]
pub struct ViewWidth(pub f32);

impl ViewWidth {
    pub const MIN: f32 = 1200.0;
    pub const MAX: f32 = 3400.0;

    fn load() -> ViewWidth {
        let saved = crate::config_file("zoom").and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| s.trim().parse().ok());
        ViewWidth(saved.unwrap_or(Self::MIN).clamp(Self::MIN, Self::MAX))
    }

    pub fn save(&self) {
        let Some(file) = crate::config_file("zoom") else { return };
        // A setting that cannot be saved only resets next time.
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, format!("{:.0}", self.0));
    }
}

/// Shows the world image scaled to the window, and draws the UI at full resolution.
#[derive(Component)]
struct ScreenCamera;

#[derive(Component)]
struct ScreenImage;

/// Add trauma (0..1) for shots, hits and explosions. The shake is trauma squared.
#[derive(Resource, Default)]
pub struct Shake {
    pub trauma: f32,
    /// Seconds into an artillery strike, which pulls the camera back to show it. `None` otherwise.
    pub blast: Option<f32>,
    /// A blast shoves the view away from it, then it springs back.
    punch: Vec2,
    punch_age: f32,
}

impl Shake {
    pub fn punch(&mut self, shove: Vec2) {
        // Adds to what is left of the last shove, so small kicks do not cut off a blast.
        self.punch = self.punch * (-self.punch_age * 7.0).exp() + shove;
        self.punch_age = 0.0;
    }
}

/// Shot mode `--follow-action`: the camera follows this fighter instead of the local player.
#[derive(Resource)]
pub struct FollowAction {
    pub target: Option<PlayerId>,
    pub switched: f32,
}

/// The soldier in the latest fight: the last attacker that hit, else the last shooter.
pub fn fighter(events: &[Event]) -> Option<PlayerId> {
    let hit = events.iter().rev().find_map(|e| match e {
        Event::Hit { attacker, .. } => Some(*attacker),
        _ => None,
    });
    hit.or_else(|| {
        events.iter().rev().find_map(|e| match e {
            Event::Shot { shooter, .. } => Some(*shooter),
            _ => None,
        })
    })
}

/// Where a spectator looks. `None` until spectating starts.
#[derive(Resource, Default)]
pub struct FreeLook(pub Option<Vec2>);

/// The world point under the mouse cursor. Keeps the last value when there is no cursor.
#[derive(Resource, Default)]
pub struct CursorWorld(pub Vec2);

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Shake>()
            .insert_resource(ViewWidth::load())
            .init_resource::<CursorWorld>()
            .init_resource::<FreeLook>()
            .add_systems(Startup, spawn_camera)
            .add_systems(PreUpdate, (fit_render_size, update_cursor_world).chain())
            .add_systems(PreUpdate, set_quality.run_if(resource_changed::<Graphics>))
            .add_systems(Update, (wheel_zoom, pick_fighter.run_if(resource_exists::<FollowAction>), follow).chain())
            .add_systems(Update, slow_motion);
    }
}

fn spawn_camera(mut commands: Commands, window: Option<Single<(), With<PrimaryWindow>>>) {
    let mut main = commands.spawn((
        MainCamera,
        Camera2d,
        Hdr,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedHorizontal { viewport_width: 1750.0 },
            ..OrthographicProjection::default_2d()
        }),
        Tonemapping::TonyMcMapface,
        DebandDither::Enabled,
    ));
    if window.is_none() {
        main.insert(IsDefaultUiCamera);
        return;
    }
    commands.spawn((
        ScreenCamera,
        Camera2d,
        Camera { order: 1, ..default() },
        RenderLayers::layer(SCREEN_LAYER),
        Msaa::Off,
        Tonemapping::None,
        DebandDither::Disabled,
        IsDefaultUiCamera,
    ));
    // Not pickable: it covers the whole window and would take clicks meant for the shop buttons.
    commands.spawn((ScreenImage, Sprite::default(), RenderLayers::layer(SCREEN_LAYER), Pickable::IGNORE));
}

fn set_quality(graphics: Res<Graphics>, camera: Single<Entity, With<MainCamera>>, mut commands: Commands) {
    commands.entity(*camera).insert(graphics.msaa());
    if !graphics.bloom() {
        commands.entity(*camera).remove::<Bloom>();
        return;
    }
    // Only HDR-bright things (muzzle flashes, tracers, explosions) glow, with a tight halo.
    commands.entity(*camera).insert(Bloom {
        intensity: 0.18,
        low_frequency_boost: 0.5,
        low_frequency_boost_curvature: 0.8,
        high_pass_frequency: 0.8,
        prefilter: BloomPrefilter { threshold: 1.0, threshold_softness: 0.4 },
        composite_mode: BloomCompositeMode::Additive,
        ..Bloom::NATURAL
    });
}

fn fit_render_size(
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    graphics: Res<Graphics>,
    mut images: ResMut<Assets<Image>>,
    mut main: Single<&mut RenderTarget, With<MainCamera>>,
    mut screen: Single<&mut Sprite, With<ScreenImage>>,
    mut current: Local<UVec2>,
) {
    let Some(window) = window else { return };
    let physical = window.physical_size().as_vec2();
    let size = (physical * (graphics.render_width() / physical.x).min(1.0)).round().as_uvec2().max(UVec2::ONE);
    if screen.custom_size != Some(window.size()) {
        screen.custom_size = Some(window.size());
    }
    if size == *current {
        return;
    }
    *current = size;
    let image = images.add(Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None));
    **main = RenderTarget::Image(image.clone().into());
    screen.image = image;
}

// Runs in PreUpdate with last frame's camera, so it matches what is on screen.
fn update_cursor_world(
    mut cursor: ResMut<CursorWorld>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<MainCamera>>,
) {
    let (camera, transform) = *camera;
    let Some(view) = camera.logical_viewport_size() else { return };
    if let Some(pos) = window.cursor_position()
        && let Ok(world) = camera.viewport_to_world_2d(transform, pos * view / window.size())
    {
        cursor.0 = world;
    }
}

fn pick_fighter(sim: Res<Sim>, time: Res<Time>, mut events: MessageReader<SimEvent>, mut action: ResMut<FollowAction>) {
    let events: Vec<Event> = events.read().map(|e| e.0.clone()).collect();
    let Some(id) = fighter(&events) else { return };
    let alive = action.target.and_then(|t| sim.0.soldier(t)).is_some_and(|s| s.alive);
    let now = time.elapsed_secs();
    if !alive || now - action.switched >= SWITCH_SECS {
        action.target = Some(id);
        action.switched = now;
    }
}

fn wheel_zoom(
    scroll: Res<AccumulatedMouseScroll>,
    mut view: ResMut<ViewWidth>,
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
    #[cfg(feature = "shop_ui")] shop: Res<crate::shop_ui::ShopOpen>,
) {
    #[cfg(feature = "menu")]
    if menu.0 {
        return;
    }
    #[cfg(feature = "shop_ui")]
    if shop.0 {
        return;
    }
    let steps = match scroll.unit {
        MouseScrollUnit::Line => scroll.delta.y,
        MouseScrollUnit::Pixel => scroll.delta.y / 60.0,
    };
    if steps == 0.0 {
        return;
    }
    let width = (view.0 * 0.9_f32.powf(steps)).clamp(ViewWidth::MIN, ViewWidth::MAX).round();
    if width != view.0 {
        view.0 = width;
        view.save();
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn follow(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    action: Option<Res<FollowAction>>,
    prev: Res<PrevPositions>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time>,
    mut shake: ResMut<Shake>,
    (view, settings): (Res<ViewWidth>, Res<crate::settings::Settings>),
    free: Res<FreeLook>,
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    mut camera: Single<&mut Transform, With<MainCamera>>,
    mut projection: Single<&mut Projection, With<MainCamera>>,
    mut events: MessageReader<SimEvent>,
    mut aim: Local<(Option<Vec2>, Vec2)>,
    mut width: Local<Option<f32>>,
    mut drama: Local<Drama>,
) {
    let (focus, look) = &mut *aim;
    let Drama { killer, round_pull, dead_for, watching, glide, ads, arrive } = &mut *drama;
    *arrive = (*arrive - time.delta_secs() / ARRIVE_SECONDS).max(0.0);
    // Aiming down the sights leans the view out toward the cursor and closes in a little.
    let aiming = sim.0.soldier(me.0).is_some_and(|s| s.alive && s.aiming);
    ads.smooth_nudge(&if aiming { 1.0 } else { 0.0 }, 8.0, time.delta_secs());
    for SimEvent(event) in events.read() {
        if let Event::Killed { victim, killer: Some(by), .. } = *event
            && victim == me.0
            && by != me.0
        {
            *killer = Some((by, 0.0));
        }
        // A cut to the new life, not a race across the map.
        if matches!(event, Event::Spawned { id, .. } if *id == me.0) {
            *focus = None;
            *arrive = 1.0;
        }
    }
    *killer = killer.map(|(id, t)| (id, t + time.delta_secs())).filter(|&(id, t)| {
        t < DEATH_HOLD + KILL_CAM && sim.0.soldier(me.0).is_some_and(|s| !s.alive) && sim.0.soldier(id).is_some_and(|s| s.alive)
    });
    let dead = sim.0.soldier(me.0).is_some_and(|s| !s.alive);
    *dead_for = if dead { *dead_for + time.delta_secs() } else { 0.0 };
    let width = width.get_or_insert(view.0);
    width.smooth_nudge(&view.0, 10.0, time.delta_secs());
    let width = *width;
    // Look-ahead uses the cursor's screen offset, not its world point, so the camera
    // does not chase its own movement.
    if let Some(window) = &window
        && let Some(px) = window.cursor_position()
    {
        let half = window.size() / 2.0;
        let offset = (px - half) * (width / window.width());
        look.smooth_nudge(&(Vec2::new(offset.x, -offset.y) * (LOOK_AHEAD + AIM_LOOK * *ads)), 8.0, time.delta_secs());
    }

    let id = action.and_then(|a| a.target).unwrap_or(me.0);
    // The dead first stay where they fell, then see who got them, then a living teammate.
    let watched = sim.0.soldier(id).and_then(|me| {
        Some(me)
            .filter(|s| s.alive || *dead_for < DEATH_HOLD)
            .or_else(|| killer.and_then(|(k, _)| sim.0.soldier(k)))
            .or_else(|| sim.0.soldiers.iter().find(|s| s.alive && s.team == me.team))
    });
    let now_watching = watched.map(|s| s.id);
    if dead && watching.is_some() && now_watching != *watching {
        *glide = GLIDE_SECS;
    }
    *watching = now_watching;
    *glide = if dead { (*glide - time.delta_secs()).max(0.0) } else { 0.0 };
    let rate = if *glide > 0.0 { GLIDE_RATE } else { FOLLOW_RATE };
    let aspect = window.as_ref().map_or(16.0 / 9.0, |w| w.width() / w.height());
    let spectating = sim.0.spectator(me.0).and(free.0);
    let watched = watched.map(|s| lerp_pos(&prev, s.id, s.pos, fixed.overstep_fraction()) + *look + Vec2::Y * FRAME_UP * width / aspect);
    if let Some(target) = spectating.or(watched) {
        match focus.as_mut() {
            Some(f) => f.smooth_nudge(&target, rate, time.delta_secs()),
            None => *focus = Some(target),
        }
    }
    let Some(mut center) = *focus else { return };
    // Out fast, hold while the cloud rises, then ease back in.
    let pull = shake.blast.map_or(0.0, |t| {
        if t < 0.5 {
            1.0 - (1.0 - t / 0.5).powi(3)
        } else {
            1.0 - ((t - 3.0) / 3.5).clamp(0.0, 1.0).powi(2)
        }
    });
    shake.blast = shake.blast.map(|t| t + time.delta_secs()).filter(|&t| t < 6.5);
    // The ground keeps rumbling while the cloud climbs.
    if let Some(t) = shake.blast {
        shake.trauma = shake.trauma.max(0.75 * (1.0 - t / 3.5));
    }
    round_pull.smooth_nudge(&if sim.0.round_over_in > 0.0 { 1.0 } else { 0.0 }, 1.5, time.delta_secs());
    // The kill cam leans in on the killer.
    let kill_cam = if killer.is_some() && *dead_for >= DEATH_HOLD { -0.15 } else { 0.0 };
    let scale = 1.0 + BLAST_PULL * pull + ROUND_PULL * *round_pull + kill_cam - AIM_ZOOM * *ads - ARRIVE_ZOOM * arrive.powi(2);
    if let Projection::Orthographic(o) = &mut **projection {
        o.scale = scale;
        o.scaling_mode = ScalingMode::FixedHorizontal { viewport_width: width };
    }
    center.y = center.y.max(LOWEST_VIEW + width * scale / aspect * 0.5);

    shake.trauma = (shake.trauma.min(1.0) - SHAKE_DECAY * time.delta_secs()).max(0.0);
    let amount = shake.trauma * shake.trauma * settings.shake;
    let t = time.elapsed_secs();
    shake.punch_age += time.delta_secs();
    let spring = (shake.punch_age * 38.0).cos() * (-shake.punch_age * 7.0).exp();
    let offset = Vec2::new(noise(t, 0.0), noise(t, 7.3)) * SHAKE_OFFSET * amount + shake.punch * spring * settings.shake;

    camera.translation.x = center.x + offset.x;
    camera.translation.y = center.y + offset.y;
    camera.rotation = Quat::from_rotation_z(noise(t, 13.1) * SHAKE_ANGLE * amount);
}

/// The moment a round is decided plays in slow motion, then the game eases back to full speed.
/// A kill of the local player's also freezes the game for a few frames, longer in a chain, so it lands with weight.
fn slow_motion(
    real: Res<Time<Real>>,
    mut virt: ResMut<Time<Virtual>>,
    mut events: MessageReader<SimEvent>,
    mut awards: MessageReader<Award>,
    mut since: Local<Option<f32>>,
    mut stop: Local<f32>,
) {
    if events.read().any(|SimEvent(e)| matches!(e, Event::RoundOver { .. })) {
        *since = Some(0.0);
    }
    for a in awards.read() {
        if let AwardKind::Kill { chain } = a.kind {
            *stop = stop.max(HITSTOP + 0.015 * chain.min(4) as f32);
        }
    }
    if since.is_none() && *stop <= 0.0 && virt.relative_speed() == 1.0 {
        return;
    }
    let mut speed = 1.0;
    if let Some(t) = since.as_mut() {
        *t += real.delta_secs();
        let k = (*t / SLOW_SECONDS).clamp(0.0, 1.0);
        speed = SLOW_SPEED + (1.0 - SLOW_SPEED) * k * k;
        if k >= 1.0 {
            *since = None;
        }
    }
    if *stop > 0.0 {
        *stop -= real.delta_secs();
        speed = speed.min(0.05);
    }
    virt.set_relative_speed(speed);
}

/// What the camera watches around a death and a round's end.
#[derive(Default)]
pub(crate) struct Drama {
    /// Who killed the local player, and seconds since.
    killer: Option<(PlayerId, f32)>,
    round_pull: f32,
    dead_for: f32,
    watching: Option<PlayerId>,
    /// Seconds left of a slow glide to a new target.
    glide: f32,
    /// 0..1, how far into aiming down the sights the view is.
    ads: f32,
    /// 1 at a spawn, down to 0.
    arrive: f32,
}

/// Smooth noise in -1..1 from sines: a slow sway under a fast rattle.
fn noise(t: f32, seed: f32) -> f32 {
    ((t * 23.0 + seed).sin() + (t * 37.0 + seed * 1.7).sin() * 0.5 + (t * 71.0 + seed * 2.3).sin() * 0.6) / 2.1
}

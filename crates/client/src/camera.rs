use bevy::{
    camera::{Hdr, RenderTarget, ScalingMode, visibility::RenderLayers},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    post_process::bloom::{Bloom, BloomCompositeMode, BloomPrefilter},
    prelude::*,
    render::render_resource::TextureFormat,
    window::PrimaryWindow,
};

use kickback_sim::{Event, PlayerId};

use crate::{LocalPlayer, PrevPositions, Sim, SimEvent, lerp_pos};

/// Every player sees the same width of the world, whatever the window size.
const VIEW_WIDTH: f32 = 1500.0;
const LOOK_AHEAD: f32 = 0.38;
/// The camera never shows more than this much of the solid ground under the tunnels.
const LOWEST_VIEW: f32 = -160.0;
const FOLLOW_RATE: f32 = 9.0;
const SHAKE_DECAY: f32 = 1.5;
const SHAKE_OFFSET: f32 = 30.0;
const SHAKE_ANGLE: f32 = 0.035;
const SWITCH_SECS: f32 = 1.5;
/// The full-screen shaders cost too much at 1440p on a laptop GPU. The world renders at most this wide and is scaled up.
const MAX_RENDER_WIDTH: f32 = 1920.0;
const SCREEN_LAYER: usize = 1;

#[derive(Component)]
pub struct MainCamera;

/// Shows the world image scaled to the window, and draws the UI at full resolution.
#[derive(Component)]
struct ScreenCamera;

#[derive(Component)]
struct ScreenImage;

/// Add trauma (0..1) for shots, hits and explosions. The shake is trauma squared.
#[derive(Resource, Default)]
pub struct Shake {
    pub trauma: f32,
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

/// The world point under the mouse cursor. Keeps the last value when there is no cursor.
#[derive(Resource, Default)]
pub struct CursorWorld(pub Vec2);

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Shake>()
            .init_resource::<CursorWorld>()
            .add_systems(Startup, spawn_camera)
            .add_systems(PreUpdate, (fit_render_size, update_cursor_world).chain())
            .add_systems(Update, (pick_fighter.run_if(resource_exists::<FollowAction>), follow).chain());
    }
}

fn spawn_camera(mut commands: Commands, window: Option<Single<(), With<PrimaryWindow>>>) {
    let mut main = commands.spawn((
        MainCamera,
        Camera2d,
        Hdr,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedHorizontal { viewport_width: VIEW_WIDTH },
            ..OrthographicProjection::default_2d()
        }),
        Tonemapping::TonyMcMapface,
        // Only HDR-bright things (muzzle flashes, tracers, explosions) glow, with a tight halo.
        Bloom {
            intensity: 0.18,
            low_frequency_boost: 0.5,
            low_frequency_boost_curvature: 0.8,
            high_pass_frequency: 0.8,
            prefilter: BloomPrefilter { threshold: 1.0, threshold_softness: 0.4 },
            composite_mode: BloomCompositeMode::Additive,
            ..Bloom::NATURAL
        },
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

fn fit_render_size(
    window: Option<Single<&Window, (With<PrimaryWindow>, Changed<Window>)>>,
    mut images: ResMut<Assets<Image>>,
    mut main: Single<&mut RenderTarget, With<MainCamera>>,
    mut screen: Single<&mut Sprite, With<ScreenImage>>,
    mut current: Local<UVec2>,
) {
    let Some(window) = window else { return };
    let physical = window.physical_size().as_vec2();
    let size = (physical * (MAX_RENDER_WIDTH / physical.x).min(1.0)).round().as_uvec2().max(UVec2::ONE);
    screen.custom_size = Some(window.size());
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

#[allow(clippy::too_many_arguments)]
fn follow(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    action: Option<Res<FollowAction>>,
    prev: Res<PrevPositions>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time>,
    mut shake: ResMut<Shake>,
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    mut camera: Single<&mut Transform, With<MainCamera>>,
    mut focus: Local<Option<Vec2>>,
    mut look: Local<Vec2>,
) {
    // Look-ahead uses the cursor's screen offset, not its world point, so the camera
    // does not chase its own movement.
    if let Some(window) = &window
        && let Some(px) = window.cursor_position()
    {
        let half = window.size() / 2.0;
        let offset = (px - half) * (VIEW_WIDTH / window.width());
        look.smooth_nudge(&(Vec2::new(offset.x, -offset.y) * LOOK_AHEAD), 8.0, time.delta_secs());
    }

    let id = action.and_then(|a| a.target).unwrap_or(me.0);
    // The dead watch a living teammate until the next round.
    let watched = sim.0.soldier(id).and_then(|me| {
        Some(me).filter(|s| s.alive).or_else(|| sim.0.soldiers.iter().find(|s| s.alive && s.team == me.team))
    });
    if let Some(s) = watched {
        let target = lerp_pos(&prev, s.id, s.pos, fixed.overstep_fraction()) + *look;
        match focus.as_mut() {
            Some(f) => f.smooth_nudge(&target, FOLLOW_RATE, time.delta_secs()),
            None => *focus = Some(target),
        }
    }
    let Some(mut center) = *focus else { return };
    let aspect = window.as_ref().map_or(16.0 / 9.0, |w| w.width() / w.height());
    center.y = center.y.max(LOWEST_VIEW + VIEW_WIDTH / aspect * 0.5);

    shake.trauma = (shake.trauma.min(1.0) - SHAKE_DECAY * time.delta_secs()).max(0.0);
    let amount = shake.trauma * shake.trauma;
    let t = time.elapsed_secs();
    let offset = Vec2::new(noise(t, 0.0), noise(t, 7.3)) * SHAKE_OFFSET * amount;

    camera.translation.x = center.x + offset.x;
    camera.translation.y = center.y + offset.y;
    camera.rotation = Quat::from_rotation_z(noise(t, 13.1) * SHAKE_ANGLE * amount);
}

/// Smooth noise in -1..1 from two sines, enough for a camera shake.
fn noise(t: f32, seed: f32) -> f32 {
    ((t * 23.0 + seed).sin() + (t * 37.0 + seed * 1.7).sin() * 0.5) / 1.5
}

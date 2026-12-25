use std::time::Duration;

use bevy::app::ScheduleRunnerPlugin;
use bevy::prelude::*;
use bevy::camera::RenderTarget;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};
use bevy::window::ExitCondition;
use bevy::winit::WinitPlugin;
use kickback_sim::TICK_HZ;

use crate::Sim;
use crate::camera::{FollowAction, fighter};

/// `--shot out.png [--warmup 8] [--seed 42] [--size 1600x900] [--frames 30] [--follow-action]`: render offscreen,
/// save one PNG and exit. No window is opened.
#[derive(Resource)]
struct Shot {
    path: String,
    warmup: u32,
    frames: u32,
    size: UVec2,
    seed: Option<u64>,
    follow_action: bool,
}

#[derive(Resource)]
struct ShotTarget(Handle<Image>);

fn parse_args() -> Option<Shot> {
    let args: Vec<String> = std::env::args().collect();
    let value = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].as_str());
    let mut shot = Shot {
        path: value("--shot")?.to_string(),
        warmup: value("--warmup").map_or(0, |v| v.parse().expect("--warmup")),
        frames: value("--frames").map_or(30, |v| v.parse().expect("--frames")),
        size: UVec2::new(1600, 900),
        seed: value("--seed").map(|v| v.parse().expect("--seed")),
        follow_action: args.iter().any(|a| a == "--follow-action"),
    };
    if let Some(size) = value("--size") {
        let (w, h) = size.split_once('x').expect("--size WxH");
        shot.size = UVec2::new(w.parse().expect("--size"), h.parse().expect("--size"));
    }
    Some(shot)
}

/// Adds Bevy's default plugins: the game window, or no window in shot mode. Returns the world seed.
pub fn add_default_plugins(app: &mut App) -> u64 {
    let Some(shot) = parse_args() else {
        app.add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Kickback".into(),
                // The app id on Wayland and the class on X11. The launcher entry matches it.
                name: Some("kickback".into()),
                // Vsync queues up to 3 frames, which makes the mouse feel slow.
                present_mode: bevy::window::PresentMode::AutoNoVsync,
                ..default()
            }),
            ..default()
        }));
        return fastrand::u64(..);
    };
    app.add_plugins((
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .disable::<WinitPlugin>(),
        ScheduleRunnerPlugin::run_loop(Duration::from_secs_f64(1.0 / 60.0)),
    ));
    let seed = shot.seed.unwrap_or_else(|| fastrand::u64(..));
    app.insert_resource(shot);
    seed
}

pub struct ShotPlugin;

impl Plugin for ShotPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<Shot>() {
            return;
        }
        app.add_systems(PreStartup, (make_target, warmup))
            .add_systems(PostUpdate, (redirect_cameras, take_shot));
    }
}

fn make_target(mut commands: Commands, shot: Res<Shot>, mut images: ResMut<Assets<Image>>) {
    let image = Image::new_target_texture(shot.size.x, shot.size.y, TextureFormat::Rgba8UnormSrgb, None);
    commands.insert_resource(ShotTarget(images.add(image)));
}

fn warmup(mut commands: Commands, shot: Res<Shot>, mut sim: ResMut<Sim>) {
    let mut target = None;
    for _ in 0..shot.warmup * TICK_HZ {
        sim.0.step();
        target = fighter(&sim.0.events).filter(|&id| sim.0.soldier(id).is_some_and(|s| s.alive)).or(target);
    }
    if shot.follow_action {
        commands.insert_resource(FollowAction { target, switched: 0.0 });
    }
}

/// Not the cameras before the first one: they draw pictures for the menus.
fn redirect_cameras(target: Res<ShotTarget>, mut cameras: Query<(&mut RenderTarget, &Camera)>) {
    for (mut camera_target, _) in cameras.iter_mut().filter(|c| c.1.order >= 0) {
        if camera_target.as_image() != Some(&target.0) {
            *camera_target = RenderTarget::Image(target.0.clone().into());
        }
    }
}

fn take_shot(mut commands: Commands, shot: Res<Shot>, target: Res<ShotTarget>, mut frame: Local<u32>) {
    *frame += 1;
    if *frame != shot.frames {
        return;
    }
    commands
        .spawn(Screenshot::image(target.0.clone()))
        .observe(save_to_disk(shot.path.clone()))
        .observe(|_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
            exit.write(AppExit::Success);
        });
}

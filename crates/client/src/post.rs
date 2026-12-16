use bevy::asset::embedded_asset;
use bevy::core_pipeline::fullscreen_material::{FullscreenMaterial, FullscreenMaterialPlugin};
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::{Core2d, Core2dSystems};
use bevy::ecs::schedule::{ScheduleConfigs, ScheduleLabel};
use bevy::ecs::system::BoxedSystem;
use bevy::prelude::*;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::RenderApp;
use bevy::render::render_resource::ShaderType;
use bevy::shader::ShaderRef;
use kickback_sim::Event;

use crate::{LocalPlayer, Sim, SimEvent, camera::MainCamera};

const DAMAGE_DECAY: f32 = 2.2;
const DEATH_RATE: f32 = 6.0;

/// Gameplay inputs for the screen pass, both 0..1.
#[derive(Resource, Default)]
pub struct PostFx {
    pub damage: f32,
    pub dead: f32,
}

#[derive(Component, ExtractComponent, ShaderType, Clone, Copy, Default)]
#[extract_app(RenderApp)]
struct PostSettings {
    time: f32,
    damage: f32,
    dead: f32,
    _pad: f32,
}

impl FullscreenMaterial for PostSettings {
    fn fragment_shader() -> ShaderRef {
        "embedded://kickback/post.wesl".into()
    }

    fn schedule() -> impl ScheduleLabel + Clone {
        Core2d
    }

    // After tonemapping, so the grade works on display colours in 0..1.
    fn schedule_configs(system: ScheduleConfigs<BoxedSystem>) -> ScheduleConfigs<BoxedSystem> {
        system.in_set(Core2dSystems::PostProcess).after(tonemapping)
    }
}

pub struct PostPlugin;

impl Plugin for PostPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "post.wesl");
        app.add_plugins(FullscreenMaterialPlugin::<PostSettings>::default())
            .init_resource::<PostFx>()
            .add_systems(Update, (update_fx, attach, sync).chain());
    }
}

fn update_fx(
    mut fx: ResMut<PostFx>,
    mut events: MessageReader<SimEvent>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
) {
    let dt = time.delta_secs();
    fx.damage = (fx.damage - DAMAGE_DECAY * dt).max(0.0);
    for SimEvent(event) in events.read() {
        if let Event::Hit { victim, damage, .. } = event
            && *victim == me.0
        {
            fx.damage = (fx.damage + (damage / 40.0).clamp(0.4, 1.0)).min(1.0);
        }
    }
    let dead = sim.0.soldier(me.0).is_some_and(|s| !s.alive);
    fx.dead = fx.dead.lerp(if dead { 1.0 } else { 0.0 }, (DEATH_RATE * dt).min(1.0));
}

fn attach(mut commands: Commands, cameras: Query<Entity, (With<MainCamera>, Without<PostSettings>)>) {
    for camera in &cameras {
        commands.entity(camera).insert(PostSettings::default());
    }
}

fn sync(fx: Res<PostFx>, time: Res<Time>, mut settings: Query<&mut PostSettings>) {
    for mut s in &mut settings {
        s.time = time.elapsed_secs_wrapped();
        s.damage = fx.damage;
        s.dead = fx.dead;
    }
}

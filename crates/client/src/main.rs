// No console window next to the game on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(feature = "audio")]
mod audio;
#[cfg(feature = "background")]
mod background;
#[cfg(feature = "blood")]
mod blood;
mod camera;
#[cfg(feature = "fx")]
mod fx;
#[cfg(feature = "atmosphere")]
mod atmosphere;
#[cfg(feature = "hud")]
mod hud;
#[cfg(feature = "lighting")]
mod lighting;
mod input;
mod install;
#[cfg(feature = "music")]
mod music;
mod net_client;
#[cfg(feature = "menu")]
mod menu;
#[cfg(feature = "post")]
mod post;
#[cfg(feature = "ragdoll")]
mod ragdoll;
#[cfg(feature = "scoreboard")]
mod scoreboard;
#[cfg(feature = "shop_ui")]
mod shop_ui;
mod shot;
#[cfg(feature = "soldier_view")]
mod soldier_view;
#[cfg(feature = "terrain")]
mod terrain;

use std::collections::HashMap;

use bevy::prelude::*;
use kickback_sim::{Event, PlayerId, TICK_HZ, World};

/// The game state. Offline for now: the client runs the sim itself.
#[derive(Resource)]
pub struct Sim(pub World);

/// The soldier this client controls.
#[derive(Resource)]
pub struct LocalPlayer(pub PlayerId);

/// Soldier feet positions before the last tick, for smooth drawing between ticks.
#[derive(Resource, Default)]
pub struct PrevPositions(pub HashMap<PlayerId, Vec2>);

/// One sim event, sent after each tick. Read it with `MessageReader<SimEvent>`.
#[derive(Message, Clone, Debug)]
pub struct SimEvent(pub Event);

/// Draw order. Higher is in front.
pub mod z {
    pub const SKY: f32 = -100.0;
    pub const PARALLAX: f32 = -90.0;
    pub const BACKDROPS: f32 = -10.0;
    pub const BLOOD_BEHIND: f32 = -5.0;
    pub const TERRAIN: f32 = 0.0;
    pub const SPLATS: f32 = 1.0;
    pub const SOLDIERS: f32 = 10.0;
    pub const BULLETS: f32 = 20.0;
    pub const PARTICLES: f32 = 30.0;
    pub const LIGHTS: f32 = 40.0;
}

/// Set of systems that run in `FixedUpdate`, in this order.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum TickSet {
    /// Write the local `Input` into the sim.
    Input,
    Step,
}

fn main() {
    install::register();
    let mut app = App::new();
    let seed = shot::add_default_plugins(&mut app);
    let mut world = World::new(seed);
    let me = world.add_player("You", false);
    app.insert_resource(Sim(world))
        .insert_resource(LocalPlayer(me))
        .insert_resource(Time::<Fixed>::from_hz(TICK_HZ as f64))
        .init_resource::<PrevPositions>()
        .add_message::<SimEvent>()
        .configure_sets(FixedUpdate, (TickSet::Input, TickSet::Step).chain())
        .add_systems(FixedUpdate, step_sim.in_set(TickSet::Step).run_if(not(resource_exists::<net_client::NetStatus>)))
        .add_plugins(net_client::NetClientPlugin)
        .add_plugins((input::InputPlugin, camera::CameraPlugin, shot::ShotPlugin));
    #[cfg(feature = "audio")]
    app.add_plugins(audio::AudioPlugin);
    #[cfg(feature = "background")]
    app.add_plugins(background::BackgroundPlugin);
    #[cfg(feature = "blood")]
    app.add_plugins(blood::BloodPlugin);
    #[cfg(feature = "fx")]
    app.add_plugins(fx::FxPlugin);
    #[cfg(feature = "hud")]
    app.add_plugins(hud::HudPlugin);
    #[cfg(feature = "music")]
    app.add_plugins(music::MusicPlugin);
    #[cfg(feature = "ragdoll")]
    app.add_plugins(ragdoll::RagdollPlugin);
    #[cfg(feature = "shop_ui")]
    app.add_plugins(shop_ui::ShopUiPlugin);
    #[cfg(feature = "soldier_view")]
    app.add_plugins(soldier_view::SoldierViewPlugin);
    #[cfg(feature = "terrain")]
    app.add_plugins(terrain::TerrainPlugin);
    #[cfg(feature = "menu")]
    app.add_plugins(menu::MenuPlugin);
    #[cfg(feature = "scoreboard")]
    app.add_plugins(scoreboard::ScoreboardPlugin);
    #[cfg(feature = "atmosphere")]
    app.add_plugins(atmosphere::AtmospherePlugin);
    #[cfg(feature = "lighting")]
    app.add_plugins(lighting::LightingPlugin);
    #[cfg(feature = "post")]
    app.add_plugins(post::PostPlugin);
    app.run();
}

fn step_sim(mut sim: ResMut<Sim>, mut prev: ResMut<PrevPositions>, mut events: MessageWriter<SimEvent>) {
    prev.0 = sim.0.soldiers.iter().map(|s| (s.id, s.pos)).collect();
    sim.0.step();
    events.write_batch(sim.0.events.iter().cloned().map(SimEvent));
}

/// Where to draw a soldier this frame: between its last two tick positions.
pub fn lerp_pos(prev: &PrevPositions, id: PlayerId, now: Vec2, alpha: f32) -> Vec2 {
    match prev.0.get(&id) {
        // A jump over 200 units is a respawn: no blending.
        Some(p) if p.distance(now) < 200.0 => p.lerp(now, alpha),
        _ => now,
    }
}

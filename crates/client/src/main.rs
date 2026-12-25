// No console window next to the game on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(feature = "audio")]
mod audio;
#[cfg(feature = "audio")]
mod voice;
#[cfg(feature = "background")]
mod background;
#[cfg(feature = "blood")]
mod blood;
mod callout;
mod camera;
#[cfg(feature = "fx")]
mod fixtures;
#[cfg(feature = "fx")]
mod fx;
#[cfg(feature = "atmosphere")]
mod atmosphere;
mod graphics;
mod highlights;
#[cfg(feature = "glass")]
mod glass;
#[cfg(feature = "hud")]
mod hud;
#[cfg(feature = "lighting")]
mod lighting;
mod input;
mod install;
#[cfg(feature = "fx")]
mod litter;
#[cfg(feature = "music")]
mod music;
#[cfg(feature = "nature")]
mod nature;
mod paint;
mod net_client;
#[cfg(feature = "menu")]
mod menu;
#[cfg(feature = "post")]
mod post;
mod progress;
#[cfg(feature = "fx")]
mod rail;
mod halls;
mod dam;
mod setpiece;
#[cfg(feature = "ragdoll")]
mod ragdoll;
#[cfg(feature = "scoreboard")]
mod roofs;
mod scoreboard;
#[cfg(feature = "shop_ui")]
mod bench;
#[cfg(feature = "shop_ui")]
mod shop_ui;
#[cfg(feature = "nature")]
mod underground;
mod settings;
mod shot;
mod sight;
#[cfg(feature = "fx")]
mod collapse_view;
#[cfg(feature = "fx")]
mod interior;
#[cfg(feature = "fx")]
mod street;
#[cfg(feature = "soldier_view")]
mod anim;
#[cfg(feature = "soldier_view")]
mod clips;
#[cfg(feature = "soldier_view")]
mod soldier_view;
mod guns;
#[cfg(feature = "terrain")]
mod terrain;
#[cfg(feature = "fx")]
mod walls;
mod water;
mod weather;
#[cfg(feature = "fx")]
mod works;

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

/// Fira Sans Condensed SemiBold, cut down to Latin (SIL Open Font License 1.1). The HUD and all menus use it.
pub const UI_FONT: Handle<Font> = bevy::asset::uuid_handle!("6f1c2a43-0d1e-4b7a-9a52-3c8e1f0b7d21");

/// The UI font with tabular figures, so changing numbers do not shift sideways.
pub fn ui_font(size: f32) -> TextFont {
    TextFont { font: UI_FONT.into(), font_size: FontSize::Px(size), font_features: [bevy::text::FontFeatureTag::TABULAR_FIGURES].into(), ..default() }
}

/// Multiplies the alpha of every colour under `root`. The caller rebuilds the tree each frame while it fades.
pub fn fade_tree(
    root: Entity,
    alpha: f32,
    children: &Query<&Children>,
    colors: &mut Query<(Option<&mut TextColor>, Option<&mut BackgroundColor>, Option<&mut BorderColor>, Option<&mut TextShadow>)>,
) {
    let fade = |c: &mut Color| c.set_alpha(c.alpha() * alpha);
    for entity in children.iter_descendants(root) {
        let Ok((text, background, border, shadow)) = colors.get_mut(entity) else { continue };
        if let Some(mut c) = text {
            fade(&mut c.0);
        }
        if let Some(mut c) = background {
            fade(&mut c.0);
        }
        if let Some(mut c) = border {
            let c = &mut *c;
            for side in [&mut c.top, &mut c.right, &mut c.bottom, &mut c.left] {
                fade(side);
            }
        }
        if let Some(mut c) = shadow {
            fade(&mut c.color);
        }
    }
}

/// Height of a FOB flag pole. The flag and its lamp hang at the top.
pub const FOB_POLE: f32 = 170.0;

/// A settings file in the user's config folder. `None` in the browser.
#[cfg(not(target_arch = "wasm32"))]
pub fn config_file(name: &str) -> Option<std::path::PathBuf> {
    use std::{env::var_os, path::PathBuf};
    let base = var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| var_os("APPDATA").map(PathBuf::from)).or_else(|| {
        let home = PathBuf::from(var_os("HOME")?);
        Some(if cfg!(target_os = "macos") { home.join("Library/Application Support") } else { home.join(".config") })
    })?;
    Some(base.join("kickback").join(name))
}

#[cfg(target_arch = "wasm32")]
pub fn config_file(_: &str) -> Option<std::path::PathBuf> {
    None
}

/// The page keeps its loading screen up until this: the first frames are black while the shaders compile.
#[cfg(target_arch = "wasm32")]
fn tell_page_ready(frames: Res<bevy::diagnostic::FrameCount>, mut told: Local<bool>) {
    if !*told && frames.0 >= 30 {
        *told = true;
        let _ = js_sys::Reflect::set(&web_sys::window().expect("browser window"), &"kickbackReady".into(), &true.into());
    }
}

/// F toggles fullscreen. The menu swallows keys while it is open, so typing a name does not trigger it.
#[cfg(not(target_arch = "wasm32"))]
fn toggle_fullscreen(keys: Res<ButtonInput<KeyCode>>, mut window: Single<&mut Window, With<bevy::window::PrimaryWindow>>) {
    use bevy::window::{MonitorSelection, WindowMode};
    if keys.just_pressed(KeyCode::KeyF) {
        window.mode = if window.mode == WindowMode::Windowed { WindowMode::BorderlessFullscreen(MonitorSelection::Current) } else { WindowMode::Windowed };
    }
}

/// In the browser it asks the page directly, because Esc also leaves fullscreen there without Bevy knowing.
#[cfg(target_arch = "wasm32")]
fn toggle_fullscreen(keys: Res<ButtonInput<KeyCode>>) {
    use wasm_bindgen::{JsCast, JsValue};
    if !keys.just_pressed(KeyCode::KeyF) {
        return;
    }
    let get = |o: &JsValue, key: &str| js_sys::Reflect::get(o, &key.into()).unwrap_or(JsValue::NULL);
    let document = get(&web_sys::window().expect("browser window").into(), "document");
    let (target, method) = if get(&document, "fullscreenElement").is_null() {
        (get(&document, "documentElement"), "requestFullscreen")
    } else {
        (document, "exitFullscreen")
    };
    if let Ok(call) = get(&target, method).dyn_into::<js_sys::Function>() {
        let _ = call.call0(&target);
    }
}

/// A bullet closer to the head than this snaps past. It shakes the view and pins the player down.
const NEAR_MISS: f32 = 110.0;
/// A bullet farther out than that is still heard rushing by.
const EARSHOT: f32 = 340.0;

/// A bullet that passed my head within earshot. `closeness` is 1 at the head and 0 from `NEAR_MISS` on.
#[derive(Message, Clone, Copy)]
pub struct NearMiss {
    pub pos: Vec2,
    pub closeness: f32,
}

/// How pinned down the local player is by near misses. The HUD, the screen pass and the heartbeat read it.
#[derive(Resource, Default)]
pub struct Suppression {
    /// 0..1, eased so a single burst builds up over a few rounds instead of in one frame.
    pub level: f32,
    /// Jumps on each near miss and fades in a fifth of a second: the snap of a bullet going past.
    pub snap: f32,
    charge: f32,
    /// Seconds before the charge starts to fade. Each near miss starts it again.
    hold: f32,
}

fn suppression(mut near_misses: MessageReader<NearMiss>, time: Res<Time>, mut sup: ResMut<Suppression>) {
    let dt = time.delta_secs();
    sup.hold -= dt;
    if sup.hold <= 0.0 {
        sup.charge = (sup.charge - 0.45 * dt).max(0.0);
    }
    sup.snap = (sup.snap - 5.0 * dt).max(0.0);
    for miss in near_misses.read().filter(|m| m.closeness > 0.0) {
        sup.charge = (sup.charge + 0.08 + 0.17 * miss.closeness).min(1.4);
        sup.hold = 0.8;
        sup.snap = sup.snap.max(0.4 + 0.6 * miss.closeness);
    }
    let target = sup.charge.min(1.0);
    let rate = if target > sup.level { 8.0 } else { 2.5 };
    sup.level += (target - sup.level) * (1.0 - (-rate * dt).exp());
}

/// Follows each bullet from tick to tick, so a fast one cannot skip past the head between two ticks.
/// My own shots fly away from the head from the start, so they never pass it.
fn near_misses(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    mut last: Local<HashMap<u32, (Vec2, Vec2)>>,
    mut shake: ResMut<camera::Shake>,
    mut out: MessageWriter<NearMiss>,
) {
    let Some(ear) = sim.0.soldier(me.0).filter(|s| s.alive).map(|s| s.head_center()) else {
        last.clear();
        return;
    };
    let now: HashMap<u32, (Vec2, Vec2)> = sim.0.bullets.iter().map(|b| (b.id, (b.pos, b.vel))).collect();
    for (id, &(from, vel)) in last.iter() {
        // A bullet that is gone still flew on for up to one snapshot before it hit something.
        let to = now.get(id).map_or(from + vel * (2.0 * kickback_sim::DT), |b| b.0);
        let path = to - from;
        let t = (ear - from).dot(path) / path.length_squared().max(1.0);
        let closest = from + path * t;
        let d = closest.distance(ear);
        if t <= 0.0 || t > 1.0 || d > EARSHOT || sim.0.map.raycast(from, closest).is_some() {
            continue;
        }
        let closeness = (1.0 - d / NEAR_MISS).max(0.0);
        shake.trauma += 0.07 * closeness;
        // Flinch away from the bullet.
        shake.punch((ear - closest).normalize_or_zero() * 10.0 * closeness);
        out.write(NearMiss { pos: closest, closeness });
    }
    *last = now;
}

/// Debris only the client knows about: glass, leaves, splinters and the dust of a falling house. Fx draws it, audio plays the glass and the leaves.
#[derive(Message, Clone, Copy)]
pub struct Scatter {
    pub kind: ScatterKind,
    pub min: Vec2,
    pub max: Vec2,
    /// Speed the pieces fly off with.
    pub push: Vec2,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ScatterKind {
    Glass,
    /// Leaves of this linear colour.
    Leaves(Vec3),
    /// Broken wood of this linear colour.
    Splinters(Vec3),
    /// Lumps of clay, plaster or stone of this linear colour.
    Shards(Vec3),
    /// Dust and crumbs that trickle down from a ceiling.
    Trickle,
    /// A cloud of dust where masonry hits the ground.
    Dust,
    /// The dust of a fallen house rolling out along the ground from `min.x` to `max.x`.
    Wave,
}

/// A sound of something coming down that the sim has no event for.
#[derive(Message, Clone, Copy)]
pub struct Noise {
    pub kind: NoiseKind,
    pub pos: Vec2,
    pub volume: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NoiseKind {
    /// Beams and walls about to give way.
    Creak,
    /// Thick wood breaking.
    Crack,
    /// Something heavy hitting the ground.
    Thud,
    /// Masonry coming down.
    Fall,
    /// Roof tiles sliding and breaking.
    Tiles,
    /// One stroke of a crossing bell.
    Bell,
    /// The two-tone horn of the train.
    Horn,
    /// Wheels over a rail joint.
    Clack,
    /// The siren on the dam.
    Siren,
    /// The wall of the dam gives way.
    Burst,
    /// A second of falling water.
    Rush,
}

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
    pub const FOREGROUND: f32 = 50.0;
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
    // The Linux install script runs this once to add the launcher entry without starting the game.
    if std::env::args().any(|a| a == "--register") {
        return;
    }
    let mut app = App::new();
    let seed = shot::add_default_plugins(&mut app);
    app.world_mut().resource_mut::<Assets<Font>>().insert(UI_FONT.id(), Font::from_bytes(include_bytes!("ui_font.ttf").to_vec())).unwrap();
    let mut world = World::new(seed);
    let me = world.add_player("You", false);
    app.insert_resource(Sim(world))
        .insert_resource(LocalPlayer(me))
        .insert_resource(Time::<Fixed>::from_hz(TICK_HZ as f64))
        .init_resource::<PrevPositions>()
        .init_resource::<Suppression>()
        .insert_resource(graphics::Graphics::load())
        .insert_resource(settings::Settings::load())
        .add_systems(FixedUpdate, near_misses.after(TickSet::Step))
        .add_systems(Update, suppression)
        .add_message::<SimEvent>()
        .add_message::<NearMiss>()
        .add_message::<Scatter>()
        .add_message::<Noise>()
        .configure_sets(FixedUpdate, (TickSet::Input, TickSet::Step).chain())
        .add_systems(FixedUpdate, step_sim.in_set(TickSet::Step).run_if(not(resource_exists::<net_client::NetStatus>)))
        .add_plugins(net_client::NetClientPlugin)
        .add_plugins((input::InputPlugin, camera::CameraPlugin, shot::ShotPlugin, sight::SightPlugin, weather::WeatherPlugin, water::WaterPlugin, paint::PaintPlugin))
        .add_plugins((progress::ProgressPlugin, callout::CalloutPlugin, highlights::HighlightsPlugin));
    #[cfg(target_arch = "wasm32")]
    app.add_systems(Update, tell_page_ready);
    app.add_systems(Update, toggle_fullscreen);
    #[cfg(feature = "audio")]
    app.add_plugins(audio::AudioPlugin);
    #[cfg(feature = "background")]
    app.add_plugins(background::BackgroundPlugin);
    #[cfg(feature = "blood")]
    app.add_plugins(blood::BloodPlugin);
    #[cfg(feature = "fx")]
    app.add_plugins((fx::FxPlugin, fixtures::FixturesPlugin, litter::LitterPlugin, walls::WallsPlugin, collapse_view::CollapseViewPlugin, interior::InteriorPlugin, street::StreetPlugin, roofs::RoofsPlugin, rail::RailPlugin, halls::HallPlugin, dam::DamPlugin));
    #[cfg(feature = "glass")]
    app.add_plugins(glass::GlassPlugin);
    #[cfg(feature = "hud")]
    app.add_plugins((hud::HudPlugin, setpiece::SetPiecePlugin));
    #[cfg(feature = "nature")]
    app.add_plugins((nature::NaturePlugin, underground::UndergroundPlugin));
    #[cfg(feature = "music")]
    app.add_plugins(music::MusicPlugin);
    #[cfg(feature = "ragdoll")]
    app.add_plugins(ragdoll::RagdollPlugin);
    #[cfg(feature = "shop_ui")]
    app.add_plugins((shop_ui::ShopUiPlugin, bench::BenchPlugin));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bullet_overhead_is_heard_once_and_my_own_never() {
        let mut world = World::new(3);
        let me = world.add_player("me", false);
        let head = Vec2::new(3000.0, world.map.ground_height(3000.0) + 600.0);
        let s = world.soldier_mut(me).unwrap();
        s.alive = true;
        s.pos += head - s.head_center();
        let mut app = App::new();
        app.insert_resource(Sim(world)).insert_resource(LocalPlayer(me)).init_resource::<camera::Shake>().add_message::<NearMiss>().add_systems(Update, near_misses);
        let mut heard = |from: Vec2, vel: Vec2| {
            let mut count = 0;
            for i in 0..20 {
                let pos = from + vel * (kickback_sim::DT * i as f32);
                app.world_mut().resource_mut::<Sim>().0.bullets = vec![kickback_sim::Bullet { id: 1, owner: 0, team: kickback_sim::Team::Red, kind: kickback_sim::WeaponKind::Rifle, pos, vel, damage: 1.0, life: 1.0, view_delay_ticks: 0 }];
                app.update();
                count += app.world_mut().resource_mut::<Messages<NearMiss>>().drain().count();
            }
            app.world_mut().resource_mut::<Sim>().0.bullets.clear();
            app.update();
            count
        };
        let fast = Vec2::new(-3000.0, 0.0);
        assert_eq!(heard(head + Vec2::new(280.0, 60.0), fast), 1, "fired from close by, past my head");
        assert_eq!(heard(head + Vec2::new(800.0, 250.0), fast), 1, "high overhead");
        assert_eq!(heard(head + Vec2::new(-24.0, -6.0), fast), 0, "my own shot");
        assert_eq!(heard(head + Vec2::new(800.0, 900.0), fast), 0, "out of earshot");
    }
}
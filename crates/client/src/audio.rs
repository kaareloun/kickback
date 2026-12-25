use std::collections::HashMap;
use std::f32::consts::TAU;

use bevy::audio::{AddAudioSource, SpatialScale, Volume};
use bevy::prelude::*;
use fastrand::Rng;
use kickback_sim::{Event, GrenadeKind, HitZone, Map, PlayerId, Vec2, WeaponKind, artillery, biome, map::Material, squads::Signal};

use crate::{
    guns::{self, Beat},
    LocalPlayer, NearMiss, Noise, NoiseKind, Scatter, ScatterKind, Sim, SimEvent, Suppression, TickSet,
    callout::{Callout, Tone},
    camera::{FreeLook, MainCamera},
    settings::Settings,
    voice::{EARS, Heard, Space},
    weather::{Daylight, FarShell, Weather},
};

pub struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        app.add_audio_source::<Heard>().add_systems(Startup, load_sounds).add_systems(FixedUpdate, (play_sounds, shouts).after(TickSet::Step)).init_resource::<Scene>().add_systems(Update, (play_callouts, beds));
    }
}

const RATE: u32 = 44100;
const SR: f32 = RATE as f32;
/// Seconds in one rain clip.
const RAIN_CLIP: f32 = 2.4;
const MAX_VOICES: usize = 40;
/// After this long only the echo of a voice is left, so a new sound may take its place.
const FAINT_AFTER: f32 = 0.5;
/// Seconds until the ears are clear again after a blast right next to them.
const DEAF_SECONDS: f32 = 3.0;
const HEARING_RANGE: f32 = 2000.0;
/// Blasts closer than this leave the ears ringing.
const RING_REACH: f32 = 260.0;
/// The heartbeat starts under this health.
const LOW_HEALTH: f32 = kickback_sim::MAX_HEALTH * 0.35;

/// What teammates shout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Say {
    FragOut,
    Reloading,
    ManDown,
    Grenade,
    Contact,
    TakingFire,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Sfx {
    Shot(WeaponKind),
    Reload(Beat, WeaponKind),
    /// A shot through a suppressor.
    Muffled,
    /// A bullet striking a surface.
    Impact(Material),
    Flesh,
    Head,
    Death,
    Jump,
    Land(Material),
    Respawn,
    Empty,
    /// A big callout going up: a trailer-style hit for good news, a darker falling one for bad, a bell for a warning.
    Callout(Tone),
    Step(Material),
    Heart,
    Switch,
    Blast,
    /// An artillery shell landing: a deep boom, then debris raining down.
    Strike,
    /// An artillery shell falling: a rush of air that swells and stops as it lands. Generated with ElevenLabs.
    Whistle,
    /// An artillery gun firing far behind the lines: a dull thud and a long rolling echo.
    FarGun,
    /// A stretch of rain. Played back to back while it rains.
    Rain,
    /// A crack of lightning and the rumble after it.
    Thunder,
    /// A smoke grenade going off and hissing out.
    Smoke,
    /// An overheated barrel venting steam.
    Vent,
    /// A building coming down.
    Collapse,
    /// Beams and walls groaning before they give way.
    Creak,
    /// A trunk or a beam breaking.
    Timber,
    /// Roof tiles sliding off and breaking.
    Tiles,
    /// Fighting somewhere else in the city: gunfire and blasts, dulled by distance.
    Distant,
    /// An air-raid siren far off over the town, rising and falling once.
    Siren,
    /// A crossing bell struck once: cracked iron, dull and short.
    Bell,
    /// The horn of a heavy locomotive.
    Horn,
    /// A bogie over a rail joint: two pairs of wheels.
    Clack,
    /// The wall of the dam breaking.
    Burst,
    /// A second and a half of falling water. Played back to back near a flood.
    Rush,
    /// A plane passing high over the town.
    Flyover,
    /// A crow calling. Made with ElevenLabs, like the next one.
    Crow,
    /// A flock of crows leaving a roof.
    Flock,
    /// A teammate shouting. Two voices made with ElevenLabs.
    Shout(Say),
    /// A bullet breaking the air right at the head.
    Snap,
    /// A bullet rushing by farther out.
    Flyby,
    /// Ringing ears after a close blast.
    Ring,
    /// A window pane shattering.
    Glass,
    /// Leaves shot through or pushed aside.
    Rustle,
    /// A low punch under your own shots, felt more than heard.
    Thump,
    /// Spent brass landing near the shooter.
    Brass,
    /// Your shot killed someone: a heavy dull knock.
    Confirm,
    /// A grenade's pin pulled as the throw winds up.
    Pin,
    /// The arm swinging a heavy grenade through the air.
    Toss,
    /// A grenade hitting the ground: a dull heavy knock.
    Clunk,
    /// A frag going off under water: a deep muffled boom and the water heaving.
    Douse,
    /// A smoke grenade under water: a hiss of steam and bubbles.
    Fizz,
    /// The last seconds before a round starts: a low drum stroke per second.
    Count,
    /// A snare roll that swells into the round start.
    Roll,
    /// Your side won the round: a short brass fanfare over timpani.
    Victory,
    /// Your side lost the round: low brass sinking under a slow drum.
    Defeat,
}

/// Sounds that never stop: wind, crickets, frogs, fire, the battle beyond the hills and the tension under a fight.
/// They swell and fade with where you are. All but the last are made with ElevenLabs.
const BEDS: [&[u8]; 6] = [
    include_bytes!("../sounds/bed_wind.ogg"),
    include_bytes!("../sounds/bed_night.ogg"),
    include_bytes!("../sounds/bed_marsh.ogg"),
    include_bytes!("../sounds/bed_fire.ogg"),
    include_bytes!("../sounds/bed_battle.ogg"),
    include_bytes!("../sounds/bed_tension.ogg"),
];
const TENSION: usize = 5;

/// Index into `BEDS`, and its volume now.
#[derive(Component)]
struct Bed(usize, f32);

/// What the place around you is like.
#[derive(Resource, Default)]
struct Scene {
    /// 1 right after shots near you, 0 after a quiet while. Frogs and crickets fall silent.
    hush: f32,
    deaf: f32,
    /// Ruins that still burn: where, seconds left.
    fires: Vec<(Vec2, f32)>,
}

/// All variations of each sound.
#[derive(Resource)]
struct Bank(HashMap<Sfx, Vec<AudioSource>>);

/// A playing sound, for the voice cap: its start volume, and when only its echo is left.
#[derive(Component)]
struct Voice(f32, f32);

/// Soldier state from the last tick, for sounds that have no sim event.
#[derive(Default)]
struct Track {
    dry_fire: bool,
    /// Distance walked since the last footstep.
    stride: f32,
    held: Option<WeaponKind>,
    overheated: bool,
}

/// Gunshots recorded on a range, with a low punch and a tail mixed under them. From The Free Firearm Sound Library (CC0)
/// on OpenGameArt.
const RECORDED: [(WeaponKind, [&[u8]; 3]); 14] = [
    (WeaponKind::Rifle, [include_bytes!("../sounds/rifle_0.ogg"), include_bytes!("../sounds/rifle_1.ogg"), include_bytes!("../sounds/rifle_2.ogg")]),
    (WeaponKind::Dmr, [include_bytes!("../sounds/dmr_0.ogg"), include_bytes!("../sounds/dmr_1.ogg"), include_bytes!("../sounds/dmr_2.ogg")]),
    (WeaponKind::Smg, [include_bytes!("../sounds/smg_0.ogg"), include_bytes!("../sounds/smg_1.ogg"), include_bytes!("../sounds/smg_2.ogg")]),
    (WeaponKind::MachinePistol, [include_bytes!("../sounds/machine_pistol_0.ogg"), include_bytes!("../sounds/machine_pistol_1.ogg"), include_bytes!("../sounds/machine_pistol_2.ogg")]),
    (WeaponKind::Lmg, [include_bytes!("../sounds/lmg_0.ogg"), include_bytes!("../sounds/lmg_1.ogg"), include_bytes!("../sounds/lmg_2.ogg")]),
    (WeaponKind::Sniper, [include_bytes!("../sounds/sniper_0.ogg"), include_bytes!("../sounds/sniper_1.ogg"), include_bytes!("../sounds/sniper_2.ogg")]),
    (WeaponKind::Pistol, [include_bytes!("../sounds/pistol_0.ogg"), include_bytes!("../sounds/pistol_1.ogg"), include_bytes!("../sounds/pistol_2.ogg")]),
    (WeaponKind::Revolver, [include_bytes!("../sounds/revolver_0.ogg"), include_bytes!("../sounds/revolver_1.ogg"), include_bytes!("../sounds/revolver_2.ogg")]),
    (WeaponKind::Shotgun, [include_bytes!("../sounds/shotgun_0.ogg"), include_bytes!("../sounds/shotgun_1.ogg"), include_bytes!("../sounds/shotgun_2.ogg")]),
    (WeaponKind::SawnOff, [include_bytes!("../sounds/sawn_off_0.ogg"), include_bytes!("../sounds/sawn_off_1.ogg"), include_bytes!("../sounds/sawn_off_2.ogg")]),
    (WeaponKind::Ak, [include_bytes!("../sounds/ak_0.ogg"), include_bytes!("../sounds/ak_1.ogg"), include_bytes!("../sounds/ak_2.ogg")]),
    (WeaponKind::Aug, [include_bytes!("../sounds/aug_0.ogg"), include_bytes!("../sounds/aug_1.ogg"), include_bytes!("../sounds/aug_2.ogg")]),
    (WeaponKind::Vector, [include_bytes!("../sounds/vector_0.ogg"), include_bytes!("../sounds/vector_1.ogg"), include_bytes!("../sounds/vector_2.ogg")]),
    (WeaponKind::Minigun, [include_bytes!("../sounds/minigun_0.ogg"), include_bytes!("../sounds/minigun_1.ogg"), include_bytes!("../sounds/minigun_2.ogg")]),
];

const BLASTS: [&[u8]; 4] = [include_bytes!("../sounds/blast_0.ogg"), include_bytes!("../sounds/blast_1.ogg"), include_bytes!("../sounds/blast_2.ogg"), include_bytes!("../sounds/blast_3.ogg")];
const SNAPS: [&[u8]; 4] = [include_bytes!("../sounds/snap_0.ogg"), include_bytes!("../sounds/snap_1.ogg"), include_bytes!("../sounds/snap_2.ogg"), include_bytes!("../sounds/snap_3.ogg")];
const FLYBYS: [&[u8]; 3] = [include_bytes!("../sounds/flyby_0.ogg"), include_bytes!("../sounds/flyby_1.ogg"), include_bytes!("../sounds/flyby_2.ogg")];

fn load_sounds(mut commands: Commands, mut heard: ResMut<Assets<Heard>>) {
    let mut bank: HashMap<Sfx, Vec<AudioSource>> = HashMap::new();
    for (key, samples) in synth() {
        bank.entry(key).or_default().push(AudioSource { bytes: wav(&samples).into() });
    }
    for bytes in [include_bytes!("../sounds/incoming_0.ogg").as_slice(), include_bytes!("../sounds/incoming_1.ogg")] {
        bank.entry(Sfx::Whistle).or_default().push(AudioSource { bytes: bytes.into() });
    }
    for (kind, takes) in RECORDED {
        for bytes in takes {
            bank.entry(Sfx::Shot(kind)).or_default().push(AudioSource { bytes: bytes.into() });
        }
    }
    for (key, takes) in [(Sfx::Blast, BLASTS.as_slice()), (Sfx::Snap, &SNAPS), (Sfx::Flyby, &FLYBYS)] {
        bank.insert(key, takes.iter().map(|&bytes| AudioSource { bytes: bytes.into() }).collect());
    }
    bank.insert(Sfx::Crow, vec![AudioSource { bytes: include_bytes!("../sounds/crow_0.ogg").as_slice().into() }]);
    bank.insert(Sfx::Flock, vec![AudioSource { bytes: include_bytes!("../sounds/crow_1.ogg").as_slice().into() }]);
    for (say, takes) in SHOUTS {
        bank.insert(Sfx::Shout(say), takes.map(|bytes| AudioSource { bytes: bytes.into() }).to_vec());
    }
    commands.insert_resource(Bank(bank));
    for (i, bytes) in BEDS.into_iter().enumerate() {
        let space = Space { inner: i == TENSION, looped: true, ..Space::CLEAR };
        let bed = heard.add(Heard { source: AudioSource { bytes: bytes.into() }, space });
        commands.spawn((Bed(i, 0.0), AudioPlayer(bed), PlaybackSettings::ONCE.with_volume(Volume::SILENT)));
    }
}

/// True inside the walls of a house.
fn indoors(map: &Map, p: Vec2) -> bool {
    map.backdrops.iter().any(|(lo, hi)| p.cmpge(*lo).all() && p.cmple(*hi).all()) && map.roofed(p)
}

/// Moves each bed toward how loud it is here and now, and the ears back from deafness.
fn beds(
    sim: Res<Sim>,
    (me, sup): (Res<LocalPlayer>, Res<Suppression>),
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
    #[cfg(feature = "fx")] (blazes, trees): (Res<crate::fixtures::Blazes>, Res<crate::fixtures::TreeFires>),
    camera: Single<&Transform, With<MainCamera>>,
    (weather, daylight): (Res<Weather>, Res<Daylight>),
    settings: Res<Settings>,
    time: Res<Time<Real>>,
    mut scene: ResMut<Scene>,
    mut beds: Query<(&mut Bed, &mut AudioSink)>,
) {
    let dt = time.delta_secs();
    let map = &sim.0.map;
    let ear = camera.translation.truncate();
    let scene = &mut *scene;
    scene.hush = (scene.hush - dt / 9.0).max(0.0);
    scene.deaf = (scene.deaf - dt / DEAF_SECONDS).max(0.0);
    EARS.set(settings.sound, scene.deaf);
    scene.fires.retain_mut(|f| {
        f.1 -= dt;
        f.1 > 0.0
    });
    let [autumn, winter, steppe, marsh] = biome::weights(map, ear.x);
    let dark = (1.0 - daylight.day - 0.5 * daylight.dawn).clamp(0.15, 1.0);
    let calm = (1.0 - 0.85 * scene.hush) * (1.0 - weather.rain);
    let fire = scene.fires.iter().map(|(p, left)| (1.0 - p.distance(ear) / 1100.0).max(0.0) * (left / 8.0).min(1.0)).fold(0.0, f32::max);
    // Barrels and wrecks burn all round, but softer than a fallen house.
    #[cfg(feature = "fx")]
    let fire = blazes.0.iter().copied().chain(trees.0.iter().map(|f| f.at)).map(|p| 0.6 * (1.0 - p.distance(ear) / 620.0).max(0.0)).fold(fire, f32::max);
    let open = if indoors(map, ear) { 0.4 } else { 1.0 };
    #[cfg(feature = "menu")]
    let fighting = !menu.0;
    #[cfg(not(feature = "menu"))]
    let fighting = true;
    let hurt = sim.0.soldier(me.0).filter(|s| s.alive).map_or(0.0, |s| (1.0 - s.health / kickback_sim::MAX_HEALTH).max(0.0));
    let danger = (0.5 * scene.hush + 0.5 * sup.level + 0.4 * hurt).min(1.0);
    let goal = [
        (0.1 + 0.3 * winter + 0.26 * steppe + 0.25 * weather.wind) * open,
        (0.8 * autumn + steppe) * dark * calm * 0.2 * open,
        marsh * (0.4 + 0.6 * dark) * calm * 0.32 * open,
        fire * 0.7,
        if fighting { 0.3 * open } else { 0.0 },
        if fighting { (0.05 + 0.3 * danger) * settings.music } else { 0.0 },
    ];
    for (mut bed, mut sink) in &mut beds {
        bed.1 += (goal[bed.0] - bed.1) * (dt * 1.2).min(1.0);
        sink.set_volume(Volume::Linear(bed.1));
    }
}

fn play_sounds(
    mut commands: Commands,
    mut events: MessageReader<SimEvent>,
    mut near_misses: MessageReader<NearMiss>,
    (mut scatters, mut noises): (MessageReader<Scatter>, MessageReader<Noise>),
    (sim, me, free): (Res<Sim>, Res<LocalPlayer>, Res<FreeLook>),
    // Next rain clip, then the bolt and the time its thunder is due.
    (weather, mut sky): (Res<Weather>, Local<(f32, u64, f32)>),
    time: Res<Time>,
    (mut next_miss, mut last_freeze): (Local<f32>, Local<f32>),
    (mut heartbeat, sup): (Local<i64>, Res<Suppression>),
    // When the next far-off fight, siren, plane and crow are due, and the far shells on their way: (due, side, power).
    (mut next_distant, mut fired_shells, far_shell, mut booms): (Local<[f32; 4]>, Local<Vec<Vec2>>, Res<FarShell>, Local<Vec<(f32, f32, f32)>>),
    (mut scene, mut heard): (ResMut<Scene>, ResMut<Assets<Heard>>),
    (mut seen_rubble, mut holding, mut loading): (Local<Option<usize>>, Local<Vec<PlayerId>>, Local<HashMap<PlayerId, (usize, u16)>>),
    bank: Res<Bank>,
    voices: Query<(Entity, &Voice)>,
    mut tracks: Local<HashMap<PlayerId, Track>>,
) {
    let world = &sim.0;
    // A spectator hears from where the camera looks.
    let Some(ear) = world.soldier(me.0).map(|s| s.head_center()).or(free.0) else {
        events.clear();
        near_misses.clear();
        scatters.clear();
        noises.clear();
        return;
    };
    let clock = time.elapsed_secs();
    let mut playing: Vec<(Entity, f32)> = voices.iter().map(|(e, v)| (e, if clock > v.1 { v.0 * 0.15 } else { v.0 })).collect();
    let ear_indoors = indoors(&world.map, ear);
    let mut play = |key: Sfx, pos: Vec2, volume: f32| {
        let offset = pos - ear;
        let falloff = (1.0 - offset.length() / HEARING_RANGE).max(0.0);
        let volume = volume * falloff * falloff;
        if volume < 0.005 {
            return;
        }
        if playing.len() >= MAX_VOICES {
            let (i, &(quietest, quiet_volume)) =
                playing.iter().enumerate().min_by(|a, b| a.1.1.total_cmp(&b.1.1)).unwrap();
            if quiet_volume >= volume {
                return;
            }
            commands.entity(quietest).despawn();
            playing.swap_remove(i);
        }
        let takes = &bank.0[&key];
        let source = takes[fastrand::usize(..takes.len())].clone();
        let space = place(key, &world.map, ear, pos, ear_indoors);
        let faint = clock + space.delay + FAINT_AFTER;
        let pan = (offset.x / 900.0).clamp(-1.0, 1.0);
        let settings = PlaybackSettings::DESPAWN
            .with_volume(Volume::Linear(volume))
            // The whistle must end as its shell lands.
            .with_speed(if key == Sfx::Whistle { 1.0 } else { 0.96 + fastrand::f32() * 0.08 })
            .with_spatial(true)
            .with_spatial_scale(SpatialScale::new(0.25));
        // With no SpatialListener the ears sit at x = -2 and 2. Scaled by 0.25 every emitter stays
        // within 1 unit of both ears, so rodio only pans and does not fade. Rodio 0.22 makes the
        // far ear louder, so x is mirrored.
        let entity = commands
            .spawn((
                AudioPlayer(heard.add(Heard { source, space })),
                settings,
                Transform::from_xyz(-2.0 * pan, 0.0, 0.0),
                Voice(volume, faint),
            ))
            .id();
        playing.push((entity, volume));
    };

    // Each shell's gun fires far off a few seconds before it lands, then its whistle grows.
    fired_shells.retain(|p| world.strikes.iter().any(|s| s.pos == *p));
    for s in world.strikes.iter().filter(|s| s.left <= artillery::FLIGHT_SECONDS) {
        if fired_shells.contains(&s.pos) {
            continue;
        }
        fired_shells.push(s.pos);
        let (from, _) = artillery::shell_flight(world.map.width, s.pos, artillery::FLIGHT_SECONDS);
        let side = (from.x - ear.x).signum();
        play(Sfx::FarGun, ear + Vec2::new(side * HEARING_RANGE * 0.5, 0.0), 1.6 + fastrand::f32() * 0.6);
        play(Sfx::Whistle, ear + (s.pos - ear).clamp_length_max(HEARING_RANGE * 0.5), 0.6);
    }
    // The war goes on beyond the map: (sound, how far off, volume, shortest and longest wait).
    let far_off = [(Sfx::Distant, 700.0, 0.5, 3.0, 10.0), (Sfx::Siren, 1200.0, 0.35, 70.0, 160.0), (Sfx::Flyover, 600.0, 0.4, 60.0, 150.0), (Sfx::Crow, 700.0, 0.45, 16.0, 55.0)];
    for (due, (key, far, volume, soonest, latest)) in next_distant.iter_mut().zip(far_off) {
        if time.elapsed_secs() <= *due {
            continue;
        }
        if *due > 0.0 {
            let side = if fastrand::bool() { 1.0 } else { -1.0 };
            play(key, ear + Vec2::new(side * far * (1.0 + fastrand::f32() * 0.4), 0.0), volume * (0.7 + fastrand::f32() * 0.6));
        }
        *due = time.elapsed_secs() + soonest + fastrand::f32() * (latest - soonest);
    }

    // The sky lit up over a far shell. Its boom rolls in a good while later.
    if far_shell.is_changed() {
        booms.push((clock + 1.6 + fastrand::f32() * 0.3, far_shell.side, far_shell.power));
    }
    booms.retain(|&(due, side, power)| {
        if clock > due {
            play(Sfx::FarGun, ear + Vec2::new(side * HEARING_RANGE * 0.45, 0.0), 1.5 * power);
        }
        clock <= due
    });

    let now = time.elapsed_secs();
    if weather.rain > 0.05 && now > sky.0 {
        play(Sfx::Rain, ear, weather.rain * 0.55);
        sky.0 = now + RAIN_CLIP - 0.4;
    }
    // Thunder comes a moment after the flash, later for a bolt farther away.
    let far = (weather.bolt_x - ear.x).abs();
    if weather.flash > 0.5 && weather.bolt != sky.1 {
        (sky.1, sky.2) = (weather.bolt, now + 0.3 + far / 2000.0);
    }
    if sky.2 > 0.0 && now > sky.2 {
        play(Sfx::Thunder, ear, (1.2 - far / 4000.0).max(0.4));
        sky.2 = 0.0;
    }

    for miss in near_misses.read() {
        // A minigun burst overhead would stack dozens of these into noise.
        if clock >= *next_miss {
            if miss.closeness > 0.0 {
                play(Sfx::Snap, miss.pos, 0.8 + 0.5 * miss.closeness);
            } else {
                play(Sfx::Flyby, miss.pos, 0.8);
            }
            *next_miss = clock + 0.05;
        }
    }

    let mut glass = 0;
    for s in scatters.read() {
        let at = (s.min + s.max) * 0.5;
        match s.kind {
            // A blast breaks a whole row of windows at once.
            ScatterKind::Glass if glass < 3 => {
                glass += 1;
                play(Sfx::Glass, at, 0.8);
            }
            ScatterKind::Leaves(_) => play(Sfx::Rustle, at, 0.35),
            _ => {}
        }
    }

    let mut hit_victims = Vec::new();
    let mut impacts = 0;
    // A spectator watches from the sky: the booms, without the ringing ears.
    let in_body = world.soldier(me.0).is_some_and(|s| s.alive);
    // Two drum strokes count down the last seconds before a round, then a snare roll runs into the start.
    let freeze = world.freeze_left;
    for (mark, key, volume) in [(3.0, Sfx::Count, 0.5), (2.0, Sfx::Count, 0.5), (1.0, Sfx::Roll, 0.55)] {
        if *last_freeze > mark && freeze <= mark {
            play(key, ear, volume);
        }
    }
    *last_freeze = freeze;
    // The pin comes out as a soldier starts to wind up a throw.
    for s in world.soldiers.iter().filter(|s| s.alive && s.holding.is_some() && !holding.contains(&s.id)) {
        play(Sfx::Pin, s.shoulder(), if s.id == me.0 { 0.6 } else { 0.35 });
    }
    *holding = world.soldiers.iter().filter(|s| s.alive && s.holding.is_some()).map(|s| s.id).collect();
    // Each step of a reload sounds as the hands do it.
    loading.retain(|id, _| world.soldier(*id).is_some_and(|s| s.held().reload_left > 0.0));
    for s in world.soldiers.iter().filter(|s| s.alive && s.held().reload_left > 0.0) {
        let (step, beat) = guns::beat(s.held(), s.held().reload_left);
        if loading.insert(s.id, step) != Some(step)
            && let Some(beat) = beat
        {
            play(Sfx::Reload(beat, s.held().kind), s.pos, if s.id == me.0 { 0.75 } else { 0.55 });
        }
    }
    for SimEvent(event) in events.read() {
        match *event {
            Event::Shot { shooter, muzzle, weapon, .. } => {
                let volume = if shooter == me.0 { 0.9 } else { 0.7 };
                // The minigun fires 33 shots a second, so each shot is quieter.
                let volume = if weapon == WeaponKind::Minigun { volume * 0.55 } else { volume };
                if guns::quiet(world, shooter) {
                    play(Sfx::Muffled, muzzle, volume * 0.5);
                    continue;
                }
                play(Sfx::Shot(weapon), muzzle, volume);
                if muzzle.distance(ear) < 1300.0 {
                    // The first shot after a quiet while sends the crows off the nearest roof.
                    let roof = world.map.backdrops.iter().map(|(lo, hi)| Vec2::new((lo.x + hi.x) * 0.5, hi.y)).min_by(|a, b| a.distance(muzzle).total_cmp(&b.distance(muzzle)));
                    if scene.hush == 0.0
                        && let Some(roof) = roof.filter(|r| r.distance(muzzle) < 1100.0)
                    {
                        play(Sfx::Flock, roof, 0.7);
                    }
                    scene.hush = 1.0;
                }
                if shooter == me.0 {
                    let weight = match weapon {
                        WeaponKind::Shotgun | WeaponKind::SawnOff | WeaponKind::Sniper => 0.5,
                        WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => 0.8,
                        WeaponKind::Rifle | WeaponKind::Lmg | WeaponKind::Dmr | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Revolver => 0.25,
                        WeaponKind::Minigun => 0.06,
                        _ => 0.18,
                    };
                    play(Sfx::Thump, ear, weight);
                }
                // Brass rings only on hard floors. On earth it lands without a sound.
                let hard = world.map.raycast(muzzle, muzzle - Vec2::Y * 400.0).is_some_and(|h| world.map.material_at(h.point - Vec2::Y * 2.0) != Material::Earth);
                // Only now and then, and quietly: brass is a texture under the gunfire, not a sound of its own.
                let brass = hard
                    && fastrand::f32() < 0.35
                    && !matches!(weapon, WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket)
                    && (weapon != WeaponKind::Minigun || fastrand::f32() < 0.25);
                if brass {
                    play(Sfx::Brass, muzzle, 0.12);
                }
            }
            Event::Impact { pos, normal, weapon } => {
                // A shotgun blast lands 8 pellets in one tick.
                impacts += 1;
                if impacts <= 4 {
                    let struck = world.map.material_at(pos - normal * 3.0);
                    play(Sfx::Impact(struck), pos, if weapon == WeaponKind::Shotgun { 0.3 } else { 0.5 });
                }
            }
            Event::Hit { victim, attacker, pos, zone, .. } => {
                if !hit_victims.contains(&victim) {
                    hit_victims.push(victim);
                    let key = if zone == HitZone::Head { Sfx::Head } else { Sfx::Flesh };
                    // Your own hits come through at any range, so you know the shot landed.
                    if attacker == me.0 && victim != me.0 {
                        play(key, ear + (pos - ear).clamp_length_max(250.0), 1.1);
                    } else {
                        play(key, pos, 0.75);
                    }
                }
            }
            Event::Killed { pos, victim, killer, .. } => {
                play(Sfx::Death, pos, 0.8);
                if killer == Some(me.0) && victim != me.0 {
                    play(Sfx::Confirm, ear, 0.8);
                }
            }
            Event::Explosion { pos, .. } => {
                play(Sfx::Blast, pos, 1.3);
                let near = 1.0 - pos.distance(ear) / RING_REACH;
                if near > 0.0 && in_body {
                    play(Sfx::Ring, ear, 0.2 + 0.4 * near);
                    scene.deaf = scene.deaf.max(0.35 + 0.65 * near);
                }
            }
            Event::StrikeLanded { pos } => {
                play(Sfx::Strike, ear + (pos - ear).clamp_length_max(HEARING_RANGE * 0.5), 1.8);
                if in_body && pos.distance(ear) < RING_REACH * 2.0 {
                    play(Sfx::Ring, ear, 0.5);
                    scene.deaf = 1.0;
                }
            }
            Event::Flashbang { pos } => play(Sfx::Shot(WeaponKind::Rocket), pos, 1.0),
            Event::SmokePopped { pos } => play(Sfx::Smoke, pos, 0.8),
            Event::GrenadeThrown { id, pos } => play(Sfx::Toss, pos, if id == me.0 { 0.7 } else { 0.45 }),
            Event::GrenadeBounced { pos, speed } => play(Sfx::Clunk, pos, (speed / 500.0).clamp(0.25, 1.0)),
            Event::Doused { pos, kind } => match kind {
                GrenadeKind::Frag => play(Sfx::Douse, pos, 1.0),
                GrenadeKind::Smoke => {
                    play(Sfx::Douse, pos, 0.6);
                    play(Sfx::Fizz, pos, 0.7);
                }
                GrenadeKind::Flash => play(Sfx::Douse, pos, 0.7),
            },
            Event::Spawned { pos, .. } => play(Sfx::Respawn, pos, 0.5),
            Event::GunPickedUp { id } => {
                if let Some(s) = world.soldier(id) {
                    play(Sfx::Switch, s.pos, 0.6);
                }
            }
            Event::Jumped { id } => {
                if let Some(s) = world.soldier(id) {
                    play(Sfx::Jump, s.pos, 0.35);
                }
            }
            // The hand slaps down and the gear rattles.
            Event::Vaulted { hand, .. } => {
                play(Sfx::Jump, hand, 0.35);
                play(Sfx::Switch, hand, 0.22);
            }
            Event::Slid { id } => {
                if let Some(s) = world.soldier(id) {
                    play(Sfx::Land(under(world, s)), s.pos, 0.4);
                    play(Sfx::Rustle, s.pos, 0.6);
                }
            }
            Event::Swung { id } => {
                if let Some(s) = world.soldier(id) {
                    play(Sfx::Toss, s.shoulder(), if id == me.0 { 0.65 } else { 0.5 });
                }
            }
            // The flesh sound comes with the hit itself. This is the weight behind it.
            Event::Struck { pos, by, victim, knife, .. } if !knife => {
                let own = by == me.0 || victim == me.0;
                play(Sfx::Thump, pos, if own { 1.0 } else { 0.6 });
                play(Sfx::Clunk, pos, if own { 0.8 } else { 0.5 });
            }
            Event::Clashed { pos } => {
                play(Sfx::Impact(Material::Wood), pos, 0.9);
                play(Sfx::Clunk, pos, 1.0);
            }
            Event::RoundOver { winner } => {
                let won = world.soldier(me.0).is_none_or(|s| s.team == winner);
                play(if won { Sfx::Victory } else { Sfx::Defeat }, ear, 0.9);
            }
            Event::Landed { id, speed } => {
                if let Some(s) = world.soldier(id) {
                    play(Sfx::Land(under(world, s)), s.pos, (speed / 900.0).clamp(0.15, 0.8));
                }
            }
            _ => {}
        }
    }

    // On the beat of the red throb that post.wesl draws near death.
    let beat_index = ((time.elapsed_secs_wrapped() * 7.5 - std::f32::consts::FRAC_PI_2) / std::f32::consts::TAU).floor() as i64;
    if beat_index != *heartbeat {
        *heartbeat = beat_index;
        // Pinned down, the heart pounds too.
        if let Some(s) = world.soldier(me.0).filter(|s| s.alive && (s.health < LOW_HEALTH || sup.level > 0.6)) {
            let hurt = (1.0 - s.health / LOW_HEALTH).max(0.0);
            play(Sfx::Heart, ear, (0.35 + 0.5 * hurt).max(0.25 + 0.3 * sup.level));
        }
    }
    for n in noises.read() {
        match n.kind {
            NoiseKind::Creak => play(Sfx::Creak, n.pos, n.volume),
            NoiseKind::Crack => play(Sfx::Timber, n.pos, n.volume),
            NoiseKind::Thud => play(Sfx::Thump, n.pos, n.volume),
            NoiseKind::Tiles => play(Sfx::Tiles, n.pos, n.volume),
            NoiseKind::Bell => play(Sfx::Bell, n.pos, n.volume),
            NoiseKind::Horn => play(Sfx::Horn, n.pos, n.volume),
            NoiseKind::Clack => play(Sfx::Clack, n.pos, n.volume),
            NoiseKind::Siren => play(Sfx::Siren, n.pos, n.volume),
            NoiseKind::Burst => play(Sfx::Burst, n.pos, n.volume),
            NoiseKind::Rush => play(Sfx::Rush, n.pos, n.volume),
            NoiseKind::Fall => {
                play(Sfx::Collapse, n.pos, n.volume);
                scene.fires.push((n.pos, 22.0));
            }
        }
    }
    // Several blocks knocked out at once.
    let rubble = &world.map.rubble;
    let fresh = seen_rubble.and_then(|n| rubble.get(n..)).unwrap_or_default();
    if fresh.len() >= 4 {
        let centre = fresh.iter().map(|r| r.pos).sum::<Vec2>() / fresh.len() as f32;
        play(Sfx::Collapse, centre, 0.55);
    }
    *seen_rubble = Some(rubble.len());
    for s in &world.soldiers {
        let track = tracks.entry(s.id).or_default();
        let dry_fire = s.alive && s.input.fire && s.weapon.ammo == 0;
        if dry_fire && !track.dry_fire {
            play(Sfx::Empty, s.muzzle(), 0.5);
        }
        track.dry_fire = dry_fire;
        if track.held.is_some_and(|k| k != s.held().kind) && s.alive {
            play(Sfx::Switch, s.pos, if s.id == me.0 { 0.5 } else { 0.3 });
        }
        track.held = Some(s.held().kind);
        if s.held().overheated && !track.overheated {
            play(Sfx::Vent, s.muzzle(), if s.id == me.0 { 0.7 } else { 0.5 });
        }
        track.overheated = s.held().overheated;
        if s.alive && s.on_ladder {
            track.stride += s.vel.y.abs() * time.delta_secs();
            if track.stride > 14.0 {
                track.stride = 0.0;
                play(Sfx::Step(Material::Metal), s.pos, if s.id == me.0 { 0.14 } else { 0.18 });
            }
        } else if s.alive && s.grounded {
            track.stride += s.vel.x.abs() * time.delta_secs() * if s.on_stairs { 1.3 } else { 1.0 };
            let (every, volume) = if s.prone { (55.0, 0.12) } else if s.crouching { (30.0, 0.14) } else { (38.0, 0.24) };
            if track.stride > every {
                track.stride = 0.0;
                let under = if s.on_stairs { Material::Metal } else { under(world, s) };
                let volume = if under == Material::Metal { volume * 0.7 } else { volume };
                play(Sfx::Step(under), s.pos, if s.id == me.0 { volume * 0.8 } else { volume });
            }
        }
    }
}

/// How a sound made at `pos` reaches the ear: distance and walls take the high notes, rooms slap, hills roll.
fn place(key: Sfx, map: &Map, ear: Vec2, pos: Vec2, ear_indoors: bool) -> Space {
    if pos == ear {
        return Space { inner: !matches!(key, Sfx::Rain | Sfx::Thunder), ..Space::CLEAR };
    }
    // These come from beyond the map or from high up, and sound far off already.
    if matches!(key, Sfx::Distant | Sfx::Siren | Sfx::Flyover | Sfx::FarGun | Sfx::Whistle | Sfx::Crow) {
        return Space { inner: false, ..Space::CLEAR };
    }
    let loud = matches!(key, Sfx::Shot(_) | Sfx::Blast | Sfx::Strike | Sfx::Collapse | Sfx::Horn | Sfx::Burst);
    let far = pos.distance(ear);
    let toward = (ear - pos).normalize_or_zero();
    // Stops short of the sound, or an impact would hide behind the wall it hit.
    let wall = far > 40.0 && map.raycast(ear, pos + toward * 12.0).is_some();
    let clear = 20000.0 * (-far / if loud { 950.0 } else { 550.0 }).exp();
    let indoors = indoors(map, pos);
    // 33 shots a second would pile up into one long roar.
    let echoes = key != Sfx::Shot(WeaponKind::Minigun) || fastrand::f32() < 0.08;
    Space {
        delay: if loud { ((far - 300.0) / 3400.0).max(0.0) } else { 0.0 },
        cutoff: (clear * if wall { 0.3 } else { 1.0 }).max(550.0),
        room: if indoors && echoes { if ear_indoors { 0.7 } else { 0.35 } } else { 0.0 },
        hills: if loud && echoes && !ear_indoors { 0.4 + 0.4 * (far / 1200.0).min(1.0) } else { 0.0 },
        inner: false,
        looped: false,
    }
}

/// Each soldier keeps one of the two voices.
const SHOUTS: [(Say, [&[u8]; 2]); 6] = [
    (Say::FragOut, [include_bytes!("../sounds/bark_0_0.ogg"), include_bytes!("../sounds/bark_1_0.ogg")]),
    (Say::Reloading, [include_bytes!("../sounds/bark_0_1.ogg"), include_bytes!("../sounds/bark_1_1.ogg")]),
    (Say::ManDown, [include_bytes!("../sounds/bark_0_2.ogg"), include_bytes!("../sounds/bark_1_2.ogg")]),
    (Say::Grenade, [include_bytes!("../sounds/bark_0_3.ogg"), include_bytes!("../sounds/bark_1_3.ogg")]),
    (Say::Contact, [include_bytes!("../sounds/bark_0_4.ogg"), include_bytes!("../sounds/bark_1_4.ogg")]),
    (Say::TakingFire, [include_bytes!("../sounds/bark_0_5.ogg"), include_bytes!("../sounds/bark_1_5.ogg")]),
];
/// Teammates farther away than this are not heard.
const SHOUT_REACH: f32 = 700.0;
/// At least this long between two shouts, and between two of the same.
const SHOUT_GAP: f32 = 5.0;
const SAME_SHOUT_GAP: f32 = 14.0;
/// No shots nearby for this long makes the next one a new contact.
const QUIET: f32 = 15.0;

#[derive(Default)]
struct Talk {
    last: f32,
    said: HashMap<Say, f32>,
    last_shot: f32,
    reloading: Vec<PlayerId>,
    seen_grenades: Vec<u32>,
    signals: HashMap<PlayerId, Signal>,
}

/// Teammates near you shout what they do and see: useful to hear, and rare enough not to wear out.
#[allow(clippy::too_many_arguments)]
fn shouts(
    mut commands: Commands,
    mut events: MessageReader<SimEvent>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    bank: Res<Bank>,
    mut heard: ResMut<Assets<Heard>>,
    mut talk: Local<Talk>,
) {
    let (world, now) = (&sim.0, time.elapsed_secs());
    let Some(mine) = world.soldier(me.0) else {
        events.clear();
        return;
    };
    let ear = mine.head_center();
    let mate = |id: PlayerId| world.soldier(id).filter(|s| s.alive && s.team == mine.team && s.id != me.0 && s.pos.distance(ear) < SHOUT_REACH);
    let nearest = |to: Vec2, reach: f32| {
        let close = world.soldiers.iter().filter_map(|s| mate(s.id)).filter(|s| s.pos.distance(to) < reach);
        close.min_by(|a, b| a.pos.distance(to).total_cmp(&b.pos.distance(to)))
    };
    let mut said = None;
    let mut say = |who: Option<&kickback_sim::Soldier>, what: Say, chance: f32| {
        if let Some(s) = who
            && said.is_none()
            && fastrand::f32() < chance
        {
            said = Some((s.id, s.head_center(), what));
        }
    };

    let frag = |g: &&kickback_sim::Grenade| g.kind == GrenadeKind::Frag && g.weapon.is_none();
    for g in world.grenades.iter().filter(frag).filter(|g| g.team != mine.team) {
        if !talk.seen_grenades.contains(&g.id)
            && let Some(s) = nearest(g.pos, 240.0)
        {
            say(Some(s), Say::Grenade, 1.0);
            talk.seen_grenades.push(g.id);
        }
    }
    talk.seen_grenades.retain(|id| world.grenades.iter().any(|g| g.id == *id));
    for SimEvent(event) in events.read() {
        match *event {
            Event::Killed { victim, pos, .. } if victim != me.0 && world.soldier(victim).is_some_and(|s| s.team == mine.team) => say(nearest(pos, SHOUT_REACH), Say::ManDown, 1.0),
            Event::GrenadeThrown { id, pos } if world.grenades.iter().filter(frag).any(|g| g.pos.distance(pos) < 60.0) => say(mate(id), Say::FragOut, 0.8),
            Event::Hit { victim, .. } => say(mate(victim), Say::TakingFire, 0.12),
            Event::Shot { shooter, muzzle, .. } if muzzle.distance(ear) < 1300.0 => {
                if now - talk.last_shot > QUIET {
                    say(mate(shooter), Say::Contact, 1.0);
                }
                talk.last_shot = now;
            }
            _ => {}
        }
    }
    for s in world.soldiers.iter().filter(|s| s.held().reload_left > 0.0 && !talk.reloading.contains(&s.id)) {
        say(mate(s.id), Say::Reloading, 0.3);
    }
    for s in &world.soldiers {
        if talk.signals.insert(s.id, s.signal) == Some(s.signal) {
            continue;
        }
        match s.signal {
            Signal::Point if now - talk.last_shot > QUIET * 0.5 => say(mate(s.id), Say::Contact, 1.0),
            Signal::Down => say(mate(s.id), Say::TakingFire, 0.6),
            _ => {}
        }
    }
    talk.reloading = world.soldiers.iter().filter(|s| s.held().reload_left > 0.0).map(|s| s.id).collect();

    let Some((id, pos, what)) = said else { return };
    if now - talk.last < SHOUT_GAP || talk.said.get(&what).is_some_and(|at| now - at < SAME_SHOUT_GAP) {
        return;
    }
    talk.last = now;
    talk.said.insert(what, now);
    let key = Sfx::Shout(what);
    let space = place(key, &world.map, ear, pos, indoors(&world.map, ear));
    // It takes a moment to see it and shout.
    let space = Space { delay: 0.12 + fastrand::f32() * 0.2, ..space };
    let near = 1.0 - pos.distance(ear) / SHOUT_REACH;
    commands.spawn((
        AudioPlayer(heard.add(Heard { source: bank.0[&key][id as usize % 2].clone(), space })),
        PlaybackSettings::DESPAWN.with_volume(Volume::Linear(0.2 + 0.4 * near)).with_spatial(true).with_spatial_scale(SpatialScale::new(0.25)),
        Transform::from_xyz(-2.0 * ((pos.x - ear.x) / 900.0).clamp(-1.0, 1.0), 0.0, 0.0),
    ));
}

/// A callout's sound plays in both ears, as soon as the callout goes up.
fn play_callouts(mut commands: Commands, mut callouts: MessageReader<Callout>, bank: Res<Bank>, mut heard: ResMut<Assets<Heard>>, time: Res<Time>) {
    for c in callouts.read() {
        let volume = match c.tone {
            Tone::Gain => 0.7,
            Tone::Loss => 0.75,
            Tone::Alert => 0.6,
        };
        let sound = heard.add(Heard { source: bank.0[&Sfx::Callout(c.tone)][0].clone(), space: Space::CLEAR });
        commands.spawn((AudioPlayer(sound), PlaybackSettings::DESPAWN.with_volume(Volume::Linear(volume)), Voice(volume, time.elapsed_secs() + 2.0)));
    }
}

fn wav(samples: &[f32]) -> Vec<u8> {
    let data_len = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

#[derive(Clone, Copy)]
enum Pass {
    Low,
    High,
    Band,
}

#[derive(Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn new(pass: Pass, freq: f32, q: f32) -> Biquad {
        let mut b = Biquad::default();
        b.set(pass, freq, q);
        b
    }

    fn set(&mut self, pass: Pass, freq: f32, q: f32) {
        let (sin, cos) = (TAU * freq.min(SR * 0.45) / SR).sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = match pass {
            Pass::Low => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0),
            Pass::High => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0),
            Pass::Band => (alpha, 0.0, -alpha),
        };
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = -2.0 * cos / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

fn idx(seconds: f32) -> usize {
    (seconds * SR) as usize
}

fn decay_factor(time_constant: f32) -> f32 {
    (-1.0 / (time_constant * SR)).exp()
}

/// Filtered white noise with a linear attack and an exponential decay.
fn noise(
    buf: &mut [f32],
    rng: &mut Rng,
    start: f32,
    amp: f32,
    attack: f32,
    decay: f32,
    mut filter: impl FnMut(f32) -> f32,
) {
    let attack = idx(attack).max(1);
    let k = decay_factor(decay);
    let mut env = amp;
    for (j, out) in buf.iter_mut().skip(idx(start)).enumerate() {
        let e = if j < attack {
            amp * j as f32 / attack as f32
        } else {
            env *= k;
            env
        };
        if env < amp * 1e-4 {
            break;
        }
        *out += filter(rng.f32() * 2.0 - 1.0) * e;
    }
}

/// A sine whose pitch falls from `hi` to `lo`, with an exponential decay. `hi == lo` gives a ping.
fn thump(buf: &mut [f32], start: f32, hi: f32, lo: f32, drop: f32, amp: f32, decay: f32) {
    let (kf, ka) = (decay_factor(drop), decay_factor(decay));
    let (mut f, mut a, mut phase) = (hi - lo, amp, 0.0f32);
    for (j, out) in buf.iter_mut().skip(idx(start)).enumerate() {
        phase = (phase + TAU * (lo + f) / SR) % TAU;
        f *= kf;
        a *= ka;
        if a < amp * 1e-4 {
            break;
        }
        *out += phase.sin() * a * (j as f32 / 40.0).min(1.0);
    }
}

/// Random clicks rung through `filter`, thinning out over `dur`: gravel, bone, gear rattle.
fn crackle(
    buf: &mut [f32],
    rng: &mut Rng,
    start: f32,
    dur: f32,
    per_second: f32,
    amp: f32,
    mut filter: impl FnMut(f32) -> f32,
) {
    let n = idx(dur);
    let chance = per_second / SR;
    for (j, out) in buf.iter_mut().skip(idx(start)).take(n + idx(0.04)).enumerate() {
        let x = if j < n && rng.f32() < chance { (rng.f32() * 2.0 - 1.0) * (1.0 - j as f32 / n as f32) } else { 0.0 };
        *out += filter(x) * amp;
    }
}

/// A small metal part snapping into place.
fn click(buf: &mut [f32], rng: &mut Rng, start: f32, amp: f32, tone: f32) {
    let mut hp = Biquad::new(Pass::High, 3000.0, 0.7);
    noise(buf, rng, start, amp * 1.5, 0.0, 0.0006, |x| hp.run(x));
    thump(buf, start, tone, tone, 1.0, amp * 0.35, 0.006);
    thump(buf, start, tone * 0.3, tone * 0.2, 0.004, amp * 0.4, 0.012);
}

/// A struck metal part: a noise tick rings a few inharmonic modes, like a latch or a bolt.
fn metal(buf: &mut [f32], rng: &mut Rng, start: f32, amp: f32, f0: f32, decay: f32) {
    let mut hp = Biquad::new(Pass::High, 2500.0, 0.7);
    noise(buf, rng, start, amp * 0.9, 0.0, 0.0007, |x| hp.run(x));
    for (k, (ratio, gain)) in [(1.0, 1.0), (2.76, 0.55), (5.4, 0.3), (8.93, 0.18)].into_iter().enumerate() {
        let f = f0 * ratio * jitter(1.0, 0.02);
        thump(buf, start, f, f, 1.0, amp * gain * 0.3, decay / (1.0 + k as f32 * 0.7));
    }
}

/// A hard polymer knock: short and dull, with some body.
fn knock(buf: &mut [f32], rng: &mut Rng, start: f32, amp: f32, f0: f32) {
    let mut bp = Biquad::new(Pass::Band, f0 * 2.2, 1.2);
    noise(buf, rng, start, amp * 2.5, 0.0, 0.01, |x| bp.run(x));
    thump(buf, start, f0 * 1.6, f0, 0.006, amp * 0.8, 0.022);
}

/// Parts sliding along each other. The pitch moves from `from` to `to` as the part speeds up or slows down.
fn slide(buf: &mut [f32], rng: &mut Rng, start: f32, len: f32, amp: f32, from: f32, to: f32) {
    for i in 0..10 {
        let u = i as f32 / 9.0;
        let mut bp = Biquad::new(Pass::Band, lerp(from, to, u), 2.5);
        noise(buf, rng, start + u * len * 0.8, amp * 1.4, len / 6.0, len / 6.0, |x| bp.run(x));
    }
    let mut grit = Biquad::new(Pass::Band, (from + to) * 1.2, 5.0);
    crackle(buf, rng, start, len, 700.0, amp * 1.5, |x| grit.run(x));
}

/// Cloth and webbing: a hand in a pouch.
fn rustle(buf: &mut [f32], rng: &mut Rng, start: f32, amp: f32) {
    let mut lp = Biquad::new(Pass::Low, 1400.0, 0.7);
    noise(buf, rng, start, amp, 0.05, 0.07, |x| lp.run(x));
    let mut velcro = Biquad::new(Pass::Band, 3800.0, 1.5);
    crackle(buf, rng, start + 0.02, 0.12, 400.0, amp * 0.8, |x| velcro.run(x));
}

/// Brass cases falling on the ground, one after another.
fn casings(buf: &mut [f32], rng: &mut Rng, start: f32, count: usize) {
    for _ in 0..count {
        let t = start + 0.12 + rng.f32() * 0.3;
        let f = jitter(4800.0, 0.15);
        metal(buf, rng, t, 0.25, f, 0.05);
        let bounce = t + 0.06 + rng.f32() * 0.05;
        metal(buf, rng, bounce, 0.1, f * 1.03, 0.03);
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn jitter(x: f32, amount: f32) -> f32 {
    x * (1.0 + (fastrand::f32() * 2.0 - 1.0) * amount)
}

/// Scales to peak 1, then soft-clips. Gives the blast its grit and loudness.
fn drive(buf: &mut [f32], k: f32) {
    let peak = buf.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let norm = k.tanh();
    for x in buf.iter_mut() {
        *x = (*x / peak * k).tanh() / norm;
    }
}

/// Adds delayed, darker copies: the slap-back of hills and walls.
fn echo(buf: &mut [f32], taps: &[(f32, f32)]) {
    let dry = buf.to_vec();
    for &(delay, gain) in taps {
        let mut lp = Biquad::new(Pass::Low, 1500.0, 0.7);
        for (out, x) in buf.iter_mut().skip(idx(delay)).zip(&dry) {
            *out += lp.run(*x) * gain;
        }
    }
}

/// Detuned saw waves, one set per note, through a low-pass that follows `cutoff(t)`: the brass-like swell of a film
/// trailer hit. The pitch glides to `glide` times the start over the buffer.
fn braam(buf: &mut [f32], notes: &[f32], glide: f32, amp: f32, attack: f32, decay: f32, cutoff: impl Fn(f32) -> f32) {
    let mut voices: Vec<(f32, f32)> = notes.iter().flat_map(|&f| [0.996, 1.0, 1.005].map(|d| (f * d, fastrand::f32()))).collect();
    let (mut lp1, mut lp2) = (Biquad::new(Pass::Low, cutoff(0.0), 0.9), Biquad::new(Pass::Low, cutoff(0.0), 0.9));
    let (len, k, scale) = (buf.len() as f32 / SR, decay_factor(decay), amp / voices.len() as f32);
    let mut env = 1.0;
    for (j, out) in buf.iter_mut().enumerate() {
        let t = j as f32 / SR;
        if j % 32 == 0 {
            lp1.set(Pass::Low, cutoff(t), 0.9);
            lp2.set(Pass::Low, cutoff(t), 0.9);
        }
        let bend = glide.powf(t / len);
        let mut x = 0.0;
        for (f, phase) in &mut voices {
            *phase = (*phase + *f * bend / SR) % 1.0;
            x += 2.0 * *phase - 1.0;
        }
        let a = if t < attack {
            t / attack
        } else {
            env *= k;
            env
        };
        *out += lp2.run(lp1.run(x)) * a * scale;
    }
}

/// Removes DC, fades the end and scales to `peak`.
fn finish(mut buf: Vec<f32>, peak: f32) -> Vec<f32> {
    let r = 1.0 - TAU * 20.0 / SR;
    let (mut x1, mut y1) = (0.0, 0.0);
    for x in buf.iter_mut() {
        let y = *x - x1 + r * y1;
        x1 = *x;
        y1 = y;
        *x = y;
    }
    let fade = idx(0.005).min(buf.len());
    let n = buf.len();
    for (j, x) in buf[n - fade..].iter_mut().enumerate() {
        *x *= 1.0 - j as f32 / fade as f32;
    }
    let max = buf.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if max > 0.0 {
        buf.iter_mut().for_each(|x| *x *= peak / max);
    }
    buf
}

struct Gun {
    len: f32,
    crack: f32,
    crack_decay: f32,
    body_freq: f32,
    body_decay: f32,
    boom_freq: f32,
    boom: f32,
    boom_decay: f32,
    thump_hi: f32,
    thump_lo: f32,
    thump: f32,
    thump_decay: f32,
    tail_freq: f32,
    tail: f32,
    tail_decay: f32,
    drive: f32,
    echoes: &'static [(f32, f32)],
}

fn gun(rng: &mut Rng, g: &Gun) -> Vec<f32> {
    let mut buf = vec![0.0; idx(g.len)];
    let crack_cut = jitter(2500.0, 0.1);
    let mut hp = Biquad::new(Pass::High, crack_cut, 0.7);
    noise(&mut buf, rng, 0.0, g.crack, 0.0, jitter(g.crack_decay, 0.1), |x| hp.run(x));
    let mut body = Biquad::new(Pass::Band, jitter(g.body_freq, 0.08), 0.8);
    noise(&mut buf, rng, 0.0, 4.0, 0.0005, jitter(g.body_decay, 0.1), |x| body.run(x));
    let mut boom = Biquad::new(Pass::Low, jitter(g.boom_freq, 0.1), 0.8);
    noise(&mut buf, rng, 0.0, g.boom, 0.001, jitter(g.boom_decay, 0.1), |x| boom.run(x));
    let pitch = jitter(1.0, 0.08);
    thump(&mut buf, 0.0, g.thump_hi * pitch, g.thump_lo * pitch, 0.02, g.thump, g.thump_decay);
    let (mut lp1, mut lp2) = (Biquad::new(Pass::Low, g.tail_freq, 0.7), Biquad::new(Pass::Low, g.tail_freq, 0.7));
    noise(&mut buf, rng, 0.0, g.tail, 0.01, jitter(g.tail_decay, 0.15), |x| lp2.run(lp1.run(x)));
    drive(&mut buf, g.drive);
    let taps: Vec<(f32, f32)> = g.echoes.iter().map(|&(d, gain)| (jitter(d, 0.15), gain)).collect();
    echo(&mut buf, &taps);
    buf
}

/// What the soldier stands on.
fn under(world: &kickback_sim::World, s: &kickback_sim::Soldier) -> Material {
    world.map.material_at(s.pos - Vec2::Y * 3.0)
}

/// A boot on a surface. A landing is heavier and adds gear rattle.
fn footfall(rng: &mut Rng, m: Material, land: bool) -> Vec<f32> {
    let weight = if land { 1.0 } else { 0.45 };
    let mut b = vec![0.0; idx(if land { 0.45 } else { 0.18 })];
    match m {
        Material::Earth => {
            thump(&mut b, 0.0, jitter(95.0, 0.15), 45.0, 0.015, weight, 0.05);
            let mut lp = Biquad::new(Pass::Low, jitter(700.0, 0.2), 0.7);
            noise(&mut b, rng, 0.0, 2.5 * weight, 0.004, jitter(0.04, 0.3), |x| lp.run(x));
            let mut grit = Biquad::new(Pass::Band, jitter(3000.0, 0.2), 1.5);
            crackle(&mut b, rng, 0.01, jitter(0.06, 0.3), 450.0, 1.3 * weight, |x| grit.run(x));
        }
        Material::Concrete | Material::Brick | Material::Rubble => {
            thump(&mut b, 0.0, jitter(140.0, 0.15), 70.0, 0.008, weight, 0.03);
            let mut slap = Biquad::new(Pass::Band, jitter(1500.0, 0.2), 1.2);
            noise(&mut b, rng, 0.0, 2.0 * weight, 0.001, jitter(0.018, 0.3), |x| slap.run(x));
            let mut grit = Biquad::new(Pass::Band, jitter(4500.0, 0.2), 2.0);
            crackle(&mut b, rng, 0.004, jitter(0.04, 0.3), 700.0, 0.9 * weight, |x| grit.run(x));
        }
        Material::Metal => {
            // A boot on a steel tread: the heel's thud, a dull clank that dies at once, and the grating rattling.
            thump(&mut b, 0.0, jitter(110.0, 0.1), 55.0, 0.01, weight, 0.035);
            for (f, a, d) in [(230.0, 0.2, 0.07), (587.0, 0.13, 0.045), (1043.0, 0.08, 0.03), (1710.0, 0.05, 0.02), (2890.0, 0.03, 0.012)] {
                let f = jitter(f, 0.12);
                thump(&mut b, 0.0, f * 1.02, f, 0.01, a * weight, d);
            }
            let mut hit = Biquad::new(Pass::Band, jitter(1800.0, 0.2), 1.0);
            noise(&mut b, rng, 0.0, 1.4 * weight, 0.0005, 0.012, |x| hit.run(x));
            let mut rattle = Biquad::new(Pass::Band, jitter(3400.0, 0.2), 2.0);
            crackle(&mut b, rng, 0.006, jitter(0.05, 0.3), 260.0, 0.6 * weight, |x| rattle.run(x));
        }
        Material::Wood => {
            thump(&mut b, 0.0, jitter(170.0, 0.15), 110.0, 0.01, weight, 0.05);
            let mut body = Biquad::new(Pass::Band, jitter(520.0, 0.15), 4.0);
            noise(&mut b, rng, 0.0, 4.0 * weight, 0.001, jitter(0.035, 0.2), |x| body.run(x));
            let mut creak = Biquad::new(Pass::Band, jitter(1800.0, 0.2), 3.0);
            crackle(&mut b, rng, 0.01, 0.05, 120.0, 0.6 * weight, |x| creak.run(x));
        }
    }
    if land {
        let mut gear = Biquad::new(Pass::Band, jitter(3800.0, 0.15), 4.0);
        crackle(&mut b, rng, jitter(0.03, 0.3), jitter(0.14, 0.2), 180.0, 1.6, |x| gear.run(x));
    }
    let mut b = finish(b, 1.0);
    drive(&mut b, 1.3);
    finish(b, if land { 0.85 } else { 0.6 })
}

fn synth() -> Vec<(Sfx, Vec<f32>)> {
    let mut rng = Rng::with_seed(7);
    let rng = &mut rng;
    let mut out = Vec::new();

    let shotgun = Gun {
        len: 0.8,
        crack: 1.0,
        crack_decay: 0.002,
        body_freq: 900.0,
        body_decay: 0.06,
        boom_freq: 250.0,
        boom: 5.0,
        boom_decay: 0.12,
        thump_hi: 110.0,
        thump_lo: 38.0,
        thump: 1.1,
        thump_decay: 0.16,
        tail_freq: 600.0,
        tail: 2.0,
        tail_decay: 0.35,
        drive: 2.2,
        echoes: &[(0.12, 0.3), (0.27, 0.15)],
    };
    let sniper = Gun {
        len: 1.5,
        crack: 2.0,
        crack_decay: 0.0025,
        body_freq: 1200.0,
        body_decay: 0.05,
        boom_freq: 200.0,
        boom: 6.0,
        boom_decay: 0.15,
        thump_hi: 90.0,
        thump_lo: 32.0,
        thump: 1.3,
        thump_decay: 0.22,
        tail_freq: 700.0,
        tail: 2.2,
        tail_decay: 0.45,
        drive: 2.5,
        echoes: &[(0.15, 0.35), (0.34, 0.2), (0.6, 0.1)],
    };
    // Launchers have no recording: a deep synthesized thump for the grenade tube, a long crack for the rocket.
    for _ in 0..3 {
        out.push((Sfx::Shot(WeaponKind::GrenadeLauncher), finish(gun(rng, &shotgun), 0.95)));
        let mut buf = gun(rng, &sniper);
        // The supersonic N-wave: a sharp jump up, a ramp down, a jump back.
        for (j, x) in buf.iter_mut().take(idx(0.0008)).enumerate() {
            *x += 0.8 * (1.0 - 2.0 * j as f32 / idx(0.0008) as f32);
        }
        out.push((Sfx::Shot(WeaponKind::Rocket), finish(buf, 0.95)));
        out.push((Sfx::Shot(WeaponKind::Mortar), finish(gun(rng, &shotgun), 0.95)));
    }

    for kind in WeaponKind::EVERY {
        for beat in guns::beats(kind) {
            let mut buf = vec![0.0; idx(0.45)];
            reload_beat(&mut buf, rng, 0.06, beat, reload_pitch(kind));
            out.push((Sfx::Reload(beat, kind), finish(buf, 0.7)));
        }
    }
    for _ in 0..3 {
        // A cough of gas, the thud of the bolt and its clack.
        let mut buf = vec![0.0; idx(0.3)];
        let mut lp = Biquad::new(Pass::Low, 1500.0 + 300.0 * rng.f32(), 0.8);
        noise(&mut buf, rng, 0.0, 2.2, 0.001, 0.028, |x| lp.run(x));
        thump(&mut buf, 0.0, 210.0, 90.0, 0.012, 1.0, 0.04);
        clip(&mut buf, 0.03, SLIDE_FORWARD, 0.02, 0.35, 1.5);
        out.push((Sfx::Muffled, finish(buf, 0.8)));
    }

    // The crack of the strike, the body of what it struck, and what crumbles off it. No ring, not even on steel.
    for (m, body, ring, snap, grit, crumbs) in [
        (Material::Earth, 420.0, 0.8, 1100.0, 1900.0, 0.16),
        (Material::Concrete, 900.0, 1.0, 3200.0, 3000.0, 0.22),
        (Material::Brick, 750.0, 1.0, 2600.0, 2400.0, 0.22),
        (Material::Rubble, 620.0, 0.9, 2200.0, 2100.0, 0.3),
        (Material::Wood, 480.0, 3.0, 1700.0, 1500.0, 0.1),
        (Material::Metal, 640.0, 2.5, 2400.0, 1800.0, 0.05),
    ] {
        for _ in 0..4 {
            let mut b = vec![0.0; idx(0.35)];
            thump(&mut b, 0.0, jitter(210.0, 0.15), 65.0, 0.012, 0.8, 0.04);
            let mut dull = Biquad::new(Pass::Band, jitter(body, 0.2), ring);
            noise(&mut b, rng, 0.0, 4.0, 0.0005, jitter(0.028, 0.2), |x| dull.run(x));
            let mut crack = Biquad::new(Pass::Band, jitter(snap, 0.2), 0.8);
            noise(&mut b, rng, 0.0, 2.2, 0.0, 0.005, |x| crack.run(x));
            let mut rubble = Biquad::new(Pass::Band, jitter(grit, 0.2), 1.6);
            crackle(&mut b, rng, 0.015, jitter(crumbs, 0.2), 320.0, 2.2, |x| rubble.run(x));
            let mut b = finish(b, 1.0);
            drive(&mut b, 1.6);
            out.push((Sfx::Impact(m), finish(b, 0.9)));
        }
    }
    for _ in 0..3 {
        let mut b = vec![0.0; idx(0.3)];
        thump(&mut b, 0.0, jitter(120.0, 0.1), 55.0, 0.015, 1.0, 0.06);
        let mut lp = Biquad::new(Pass::Low, jitter(450.0, 0.15), 0.8);
        noise(&mut b, rng, 0.0, 3.5, 0.001, 0.04, |x| lp.run(x));
        let mut slap = Biquad::new(Pass::Band, 2000.0, 1.0);
        noise(&mut b, rng, 0.0, 1.2, 0.0, 0.004, |x| slap.run(x));
        let mut wet = Biquad::new(Pass::Band, jitter(900.0, 0.2), 4.0);
        crackle(&mut b, rng, 0.005, jitter(0.08, 0.2), 400.0, 6.0, |x| wet.run(x));
        let mut b = finish(b, 1.0);
        drive(&mut b, 1.5);
        out.push((Sfx::Flesh, finish(b, 0.9)));
    }
    for _ in 0..3 {
        let mut b = vec![0.0; idx(0.35)];
        let mut hp = Biquad::new(Pass::High, 3000.0, 0.7);
        noise(&mut b, rng, 0.0, 1.2, 0.0, 0.002, |x| hp.run(x));
        let mut crunch = Biquad::new(Pass::Band, jitter(2200.0, 0.15), 2.0);
        crackle(&mut b, rng, 0.0, jitter(0.05, 0.2), 1500.0, 5.0, |x| crunch.run(x));
        thump(&mut b, 0.0, jitter(170.0, 0.1), 70.0, 0.01, 0.9, 0.05);
        let mut lp = Biquad::new(Pass::Low, 600.0, 0.8);
        noise(&mut b, rng, 0.0, 2.5, 0.001, 0.03, |x| lp.run(x));
        let mut wet = Biquad::new(Pass::Band, 1000.0, 4.0);
        crackle(&mut b, rng, 0.01, 0.09, 300.0, 5.0, |x| wet.run(x));
        let mut b = finish(b, 1.0);
        drive(&mut b, 2.0);
        out.push((Sfx::Head, finish(b, 0.92)));
    }
    for vowel in [(520.0, 950.0), (600.0, 1150.0), (450.0, 850.0)] {
        let mut b = vec![0.0; idx(0.85)];
        // The wind knocked out: a short breathy push through two vowel formants. A buzzing voice read as a robot.
        let (mut f1, mut f2) = (Biquad::new(Pass::Band, jitter(vowel.0, 0.08), 4.0), Biquad::new(Pass::Band, jitter(vowel.1, 0.08), 5.0));
        let dur = jitter(0.16, 0.2);
        noise(&mut b, rng, 0.0, 9.0, 0.012, dur * 0.45, |x| f1.run(x) + 0.7 * f2.run(x));
        let mut hiss = Biquad::new(Pass::High, 2500.0, 0.7);
        noise(&mut b, rng, 0.0, 0.1, 0.004, 0.05, |x| hiss.run(x));
        thump(&mut b, 0.0, 150.0, 60.0, 0.015, 0.8, 0.07);
        let t = dur + jitter(0.06, 0.3);
        thump(&mut b, t, 80.0, 38.0, 0.03, 1.0, 0.12);
        let mut lp = Biquad::new(Pass::Low, 300.0, 0.8);
        noise(&mut b, rng, t, 4.0, 0.002, 0.07, |x| lp.run(x));
        let mut gear = Biquad::new(Pass::Band, 2500.0, 3.0);
        crackle(&mut b, rng, t, 0.1, 200.0, 2.0, |x| gear.run(x));
        let t2 = t + jitter(0.14, 0.2);
        thump(&mut b, t2, 90.0, 45.0, 0.02, 0.5, 0.08);
        let mut lp = Biquad::new(Pass::Low, 350.0, 0.8);
        noise(&mut b, rng, t2, 2.0, 0.002, 0.05, |x| lp.run(x));
        let mut b = finish(b, 1.0);
        drive(&mut b, 1.5);
        out.push((Sfx::Death, finish(b, 0.9)));
    }
    for _ in 0..3 {
        let mut b = vec![0.0; idx(0.25)];
        let mut lp = Biquad::new(Pass::Low, jitter(1200.0, 0.2), 0.7);
        noise(&mut b, rng, 0.0, 2.0, 0.004, 0.03, |x| lp.run(x));
        thump(&mut b, 0.0, 160.0, 90.0, 0.01, 0.4, 0.03);
        let mut cloth = Biquad::new(Pass::Band, jitter(600.0, 0.2), 1.0);
        noise(&mut b, rng, 0.0, 1.5, 0.02, 0.05, |x| cloth.run(x));
        let mut gear = Biquad::new(Pass::Band, 3500.0, 4.0);
        crackle(&mut b, rng, 0.01, 0.1, 250.0, 3.0, |x| gear.run(x));
        out.push((Sfx::Jump, finish(b, 0.7)));
    }
    for m in [Material::Earth, Material::Concrete, Material::Metal, Material::Wood, Material::Brick, Material::Rubble] {
        for _ in 0..4 {
            out.push((Sfx::Land(m), footfall(rng, m, true)));
            out.push((Sfx::Step(m), footfall(rng, m, false)));
        }
    }
    for _ in 0..2 {
        let mut b = vec![0.0; idx(0.65)];
        let rise = jitter(0.45, 0.1);
        let (mut bp, mut shimmer) = (Biquad::default(), Biquad::default());
        let release = decay_factor(0.06);
        let (mut tail, mut phase) = (1.0, 0.0f32);
        for (j, x) in b.iter_mut().enumerate() {
            let t = j as f32 / SR;
            let p = (t / rise).min(1.0);
            if j % 32 == 0 {
                let f = 250.0 * 10f32.powf(p);
                bp.set(Pass::Band, f, 1.8);
                shimmer.set(Pass::Band, f * 2.0, 4.0);
            }
            if t > rise {
                tail *= release;
            }
            phase = (phase + TAU * (55.0 + 55.0 * p) / SR) % TAU;
            let w = rng.f32() * 2.0 - 1.0;
            *x = (bp.run(w) + 0.4 * shimmer.run(w) + 0.15 * phase.sin()) * p * p * tail;
        }
        out.push((Sfx::Respawn, finish(b, 0.8)));
    }
    for _ in 0..2 {
        let mut b = vec![0.0; idx(0.08)];
        click(&mut b, rng, 0.0, 1.0, jitter(2400.0, 0.1));
        click(&mut b, rng, 0.018, 0.3, 3100.0);
        out.push((Sfx::Empty, finish(b, 0.7)));
    }
    {
        // Good news: a sub hit under an open power chord of brass-like saws and a struck steel plate.
        let mut b = vec![0.0; idx(2.6)];
        thump(&mut b, 0.0, 120.0, 40.0, 0.08, 1.0, 0.7);
        let mut lp = Biquad::new(Pass::Low, 180.0, 0.7);
        noise(&mut b, rng, 0.0, 3.0, 0.002, 0.35, |x| lp.run(x));
        braam(&mut b, &[55.0, 82.4, 110.0, 164.8], 1.0, 1.4, 0.015, 0.9, |t| 300.0 + 2400.0 * (-t * 4.0).exp());
        metal(&mut b, rng, 0.0, 0.35, 900.0, 0.9);
        echo(&mut b, &[(0.18, 0.25), (0.4, 0.15)]);
        drive(&mut b, 1.6);
        out.push((Sfx::Callout(Tone::Gain), finish(b, 0.9)));
    }
    {
        // Bad news: a deeper hit, a clashing chord that sinks in pitch and closes up, a darker plate.
        let mut b = vec![0.0; idx(3.6)];
        thump(&mut b, 0.0, 90.0, 28.0, 0.1, 1.0, 1.0);
        let mut lp = Biquad::new(Pass::Low, 150.0, 0.7);
        noise(&mut b, rng, 0.0, 3.0, 0.002, 0.45, |x| lp.run(x));
        braam(&mut b, &[49.0, 51.9, 69.3, 98.0], 0.92, 1.4, 0.02, 1.3, |t| 200.0 + 1600.0 * (-t * 1.5).exp());
        metal(&mut b, rng, 0.0, 0.25, 600.0, 1.2);
        echo(&mut b, &[(0.22, 0.25), (0.5, 0.15)]);
        drive(&mut b, 1.6);
        out.push((Sfx::Callout(Tone::Loss), finish(b, 0.9)));
    }
    {
        // A warning: two strokes of a big bronze bell.
        let mut b = vec![0.0; idx(3.4)];
        for (start, amp) in [(0.0, 1.0), (0.42, 0.8)] {
            for (ratio, gain, decay) in [(0.5, 0.6, 2.2), (1.0, 0.8, 1.6), (1.19, 0.5, 1.2), (1.5, 0.3, 0.9), (2.0, 0.6, 1.0), (2.52, 0.25, 0.6), (2.98, 0.2, 0.4)] {
                let f = 196.0 * ratio;
                thump(&mut b, start, f, f, 1.0, amp * gain, decay);
            }
            thump(&mut b, start, 90.0, 50.0, 0.03, amp * 0.6, 0.15);
            let mut bp = Biquad::new(Pass::Band, 1800.0, 1.0);
            noise(&mut b, rng, start, amp * 1.5, 0.0, 0.004, |x| bp.run(x));
        }
        out.push((Sfx::Callout(Tone::Alert), finish(b, 0.85)));
    }
    for _ in 0..3 {
        let mut b = vec![0.0; idx(0.4)];
        thump(&mut b, 0.0, jitter(90.0, 0.08), 34.0, 0.03, 1.0, 0.16);
        let mut lp = Biquad::new(Pass::Low, 180.0, 0.7);
        noise(&mut b, rng, 0.0, 1.5, 0.002, 0.05, |x| lp.run(x));
        out.push((Sfx::Thump, finish(b, 0.9)));

        let mut b = vec![0.0; idx(0.8)];
        casings(&mut b, rng, 0.05, 1);
        out.push((Sfx::Brass, finish(b, 0.6)));
    }
    {
        let mut b = vec![0.0; idx(0.45)];
        thump(&mut b, 0.0, 135.0, 48.0, 0.03, 1.0, 0.11);
        let mut lp = Biquad::new(Pass::Low, 380.0, 0.7);
        noise(&mut b, rng, 0.0, 1.6, 0.002, 0.05, |x| lp.run(x));
        drive(&mut b, 1.8);
        out.push((Sfx::Confirm, finish(b, 0.85)));
    }
    for _ in 0..3 {
        // Gear rustle, then the new gun's grip slapped into the hand and a safety click.
        let mut b = vec![0.0; idx(0.3)];
        let mut cloth = Biquad::new(Pass::Band, jitter(900.0, 0.2), 0.8);
        noise(&mut b, rng, 0.0, 1.4, 0.03, 0.06, |x| cloth.run(x));
        let t = jitter(0.12, 0.2);
        thump(&mut b, t, 300.0, 160.0, 0.01, 0.7, 0.025);
        click(&mut b, rng, t + 0.01, 0.6, jitter(2400.0, 0.1));
        click(&mut b, rng, t + jitter(0.09, 0.2), 0.8, jitter(3300.0, 0.1));
        out.push((Sfx::Switch, finish(b, 0.7)));
    }
    {
        // Lub-dub, low and muffled.
        let mut b = vec![0.0; idx(0.5)];
        thump(&mut b, 0.0, 70.0, 45.0, 0.03, 1.0, 0.07);
        thump(&mut b, 0.17, 62.0, 40.0, 0.03, 0.7, 0.07);
        let mut lp = Biquad::new(Pass::Low, 160.0, 0.7);
        noise(&mut b, rng, 0.0, 1.5, 0.005, 0.05, |x| lp.run(x));
        out.push((Sfx::Heart, finish(b, 0.8)));
    }
    {
        // Two close tones that beat slowly, fading over two seconds.
        let mut b = vec![0.0; idx(2.2)];
        thump(&mut b, 0.0, 3950.0, 3950.0, 1.0, 0.5, 0.9);
        thump(&mut b, 0.0, 4010.0, 4010.0, 1.0, 0.35, 0.7);
        out.push((Sfx::Ring, finish(b, 0.6)));
    }
    for _ in 0..3 {
        // The crash, then splinters ringing as they land.
        let mut b = vec![0.0; idx(0.9)];
        let mut hp = Biquad::new(Pass::High, 3800.0, 0.7);
        noise(&mut b, rng, 0.0, 1.6, 0.0, 0.05, |x| hp.run(x));
        for _ in 0..18 {
            let t = 0.01 + fastrand::f32().powf(1.8) * 0.7;
            let f = jitter(5200.0, 0.35);
            thump(&mut b, t, f, f, 1.0, 0.22 * (1.0 - t), jitter(0.03, 0.4));
        }
        out.push((Sfx::Glass, finish(b, 0.8)));
    }
    for _ in 0..3 {
        let mut b = vec![0.0; idx(0.45)];
        let mut bp = Biquad::new(Pass::Band, jitter(1800.0, 0.2), 0.7);
        noise(&mut b, rng, 0.0, 1.4, 0.06, 0.12, |x| bp.run(x));
        let mut twigs = Biquad::new(Pass::Band, 3500.0, 2.0);
        crackle(&mut b, rng, 0.0, 0.3, 200.0, 1.0, |x| twigs.run(x));
        out.push((Sfx::Rustle, finish(b, 0.7)));
    }
    {
        let mut b = vec![0.0; idx(9.0)];
        thump(&mut b, 0.0, 90.0, 20.0, 0.25, 1.0, 1.3);
        // A sub drop under it, felt more than heard.
        thump(&mut b, 0.0, 45.0, 14.0, 0.6, 0.9, 2.4);
        let mut lp = Biquad::new(Pass::Low, 450.0, 0.7);
        noise(&mut b, rng, 0.0, 1.4, 0.004, 1.2, |x| lp.run(x));
        // Debris raining down for seconds after.
        let mut fall = Biquad::new(Pass::Band, 1200.0, 0.9);
        crackle(&mut b, rng, 1.2, 4.5, 60.0, 0.7, |x| fall.run(x));
        let mut mid = Biquad::new(Pass::Low, 1800.0, 0.7);
        noise(&mut b, rng, 0.0, 0.9, 0.002, 0.35, |x| mid.run(x));
        let mut hp = Biquad::new(Pass::High, 2200.0, 0.7);
        noise(&mut b, rng, 0.0, 0.6, 0.0005, 0.03, |x| hp.run(x));
        let mut rumble = Biquad::new(Pass::Low, 160.0, 0.7);
        noise(&mut b, rng, 0.2, 0.9, 0.5, 2.2, |x| rumble.run(x));
        drive(&mut b, 2.4);
        echo(&mut b, &[(0.28, 0.4), (0.65, 0.3), (1.2, 0.25), (2.1, 0.18), (3.4, 0.1)]);
        out.push((Sfx::Strike, finish(b, 0.97)));
    }
    let far_gun = Gun {
        len: 3.2,
        crack: 0.0,
        crack_decay: 0.002,
        body_freq: 260.0,
        body_decay: 0.08,
        boom_freq: 90.0,
        boom: 7.0,
        boom_decay: 0.5,
        thump_hi: 62.0,
        thump_lo: 24.0,
        thump: 1.8,
        thump_decay: 0.45,
        tail_freq: 170.0,
        tail: 2.6,
        tail_decay: 1.3,
        drive: 1.6,
        echoes: &[(0.45, 0.45), (1.0, 0.3), (1.7, 0.18), (2.4, 0.1)],
    };
    for _ in 0..3 {
        out.push((Sfx::FarGun, finish(gun(rng, &far_gun), 0.9)));
    }
    // A plane passing high over the town: a dull roar that swells and fades, brighter as it comes over.
    for _ in 0..2 {
        let len = 14.0;
        let mut b = vec![0.0; idx(len)];
        let mut roar = Biquad::new(Pass::Low, 300.0, 0.7);
        let mut roar2 = Biquad::new(Pass::Low, 300.0, 0.7);
        let (mut phase, drone) = (0.0f32, jitter(92.0, 0.15));
        for (j, x) in b.iter_mut().enumerate() {
            let t = j as f32 / SR / len;
            let near = (t * std::f32::consts::PI).sin().powi(3);
            roar.set(Pass::Low, 220.0 + 520.0 * near, 0.7);
            roar2.set(Pass::Low, 220.0 + 520.0 * near, 0.7);
            // The engine note drops as the plane passes over.
            let f = drone * (1.06 - 0.12 * t);
            phase = (phase + f / SR * TAU) % TAU;
            let engine = phase.sin() + 0.5 * (2.0 * phase).sin() + 0.25 * (3.0 * phase).sin();
            *x = (roar2.run(roar.run(rng.f32() * 2.0 - 1.0)) * 6.0 + engine * 0.08) * near;
        }
        out.push((Sfx::Flyover, finish(b, 0.6)));
    }
    {
        let mut b = vec![0.0; idx(RAIN_CLIP)];
        let mut hiss = Biquad::new(Pass::Band, 5000.0, 0.4);
        let mut patter = Biquad::new(Pass::Band, 1800.0, 0.7);
        for (j, x) in b.iter_mut().enumerate() {
            let t = j as f32 / SR;
            let fade = (t / 0.4).min(1.0) * ((RAIN_CLIP - t) / 0.4).min(1.0);
            let drop = if rng.f32() < 0.004 { rng.f32() * 2.0 - 1.0 } else { 0.0 };
            *x = (hiss.run(rng.f32() * 2.0 - 1.0) * 0.5 + patter.run(drop) * 2.5) * fade;
        }
        out.push((Sfx::Rain, finish(b, 0.6)));
    }
    for _ in 0..2 {
        let mut b = vec![0.0; idx(5.0)];
        let mut crack = Biquad::new(Pass::High, 1500.0, 0.7);
        noise(&mut b, rng, 0.0, 1.2, 0.002, 0.12, |x| crack.run(x));
        let mut lp = Biquad::new(Pass::Low, 220.0, 0.7);
        noise(&mut b, rng, 0.05, 3.5, 0.3, jitter(1.6, 0.2), |x| lp.run(x));
        let mut roll = Biquad::new(Pass::Low, 90.0, 0.7);
        noise(&mut b, rng, 0.6, 4.0, 0.8, 1.8, |x| roll.run(x));
        echo(&mut b, &[(jitter(0.5, 0.2), 0.4), (jitter(1.3, 0.2), 0.3)]);
        out.push((Sfx::Thunder, finish(b, 0.9)));
    }
    {
        let mut b = vec![0.0; idx(3.4)];
        let mut lp = Biquad::new(Pass::Low, 900.0, 0.7);
        noise(&mut b, rng, 0.0, 1.5, 0.0, 0.03, |x| lp.run(x));
        metal(&mut b, rng, 0.0, 0.5, 2200.0, 0.03);
        // The hiss swells as the can vents, then thins out.
        let mut hiss = Biquad::new(Pass::High, 2800.0, 0.6);
        let mut body = Biquad::new(Pass::Band, 1500.0, 0.8);
        let mut flutter = Biquad::new(Pass::Low, 12.0, 0.7);
        for (j, x) in b.iter_mut().enumerate().skip(idx(0.05)) {
            let t = j as f32 / SR - 0.05;
            let env = (t / 0.15).min(1.0) * (-t / 1.4).exp() * (1.0 + 6.0 * flutter.run(rng.f32() * 2.0 - 1.0));
            let w = rng.f32() * 2.0 - 1.0;
            *x += (hiss.run(w) * 0.5 + body.run(w) * 0.6) * env * 0.5;
        }
        out.push((Sfx::Smoke, finish(b, 0.8)));
    }
    {
        // Pin: a bright tick of the ring, the pin scraping out, the spoon's spring.
        let mut b = vec![0.0; idx(0.3)];
        click(&mut b, rng, 0.0, 0.5, 3200.0);
        thump(&mut b, 0.0, 4100.0, 4100.0, 1.0, 0.25, 0.04);
        let mut hp = Biquad::new(Pass::Band, 5200.0, 2.0);
        noise(&mut b, rng, 0.03, 0.4, 0.02, 0.05, |x| hp.run(x));
        thump(&mut b, 0.12, 2300.0, 2300.0, 1.0, 0.18, 0.06);
        out.push((Sfx::Pin, finish(b, 0.6)));
    }
    for _ in 0..2 {
        // Toss: air torn by the arm, rising then gone, with a grunt-like low push.
        let mut b = vec![0.0; idx(0.45)];
        let mut bp = Biquad::new(Pass::Band, jitter(700.0, 0.15), 1.2);
        noise(&mut b, rng, 0.0, 0.8, 0.12, 0.08, |x| bp.run(x));
        thump(&mut b, 0.02, 140.0, 90.0, 0.08, 0.35, 0.12);
        out.push((Sfx::Toss, finish(b, 0.6)));
    }
    for _ in 0..3 {
        // Clunk: a dense lump hitting the ground, with a short dull ring of the iron body.
        let mut b = vec![0.0; idx(0.35)];
        thump(&mut b, 0.0, jitter(160.0, 0.1), 70.0, 0.03, 1.0, 0.07);
        let mut lp = Biquad::new(Pass::Low, 900.0, 0.7);
        noise(&mut b, rng, 0.0, 0.6, 0.001, 0.03, |x| lp.run(x));
        thump(&mut b, 0.0, jitter(1250.0, 0.1), 1250.0, 1.0, 0.12, 0.05);
        out.push((Sfx::Clunk, finish(b, 0.75)));
    }
    {
        // Douse: the boom is swallowed by the water. A deep thud, the water heaving, then bubbles.
        let mut b = vec![0.0; idx(1.8)];
        thump(&mut b, 0.0, 70.0, 30.0, 0.2, 1.0, 0.5);
        let mut lp = Biquad::new(Pass::Low, 260.0, 0.7);
        noise(&mut b, rng, 0.0, 1.2, 0.01, 0.35, |x| lp.run(x));
        let mut bp = Biquad::new(Pass::Band, 1400.0, 0.9);
        noise(&mut b, rng, 0.15, 0.5, 0.08, 0.4, |x| bp.run(x));
        for k in 0..14 {
            let f = 300.0 + rng.f32() * 500.0;
            thump(&mut b, 0.25 + k as f32 * 0.07 + rng.f32() * 0.05, f * 1.6, f, 0.02, 0.15, 0.03);
        }
        out.push((Sfx::Douse, finish(b, 0.85)));
    }
    {
        // Fizz: steam hissing up through the water and bubbles bursting.
        let mut b = vec![0.0; idx(2.2)];
        let mut hp = Biquad::new(Pass::Band, 4200.0, 0.7);
        noise(&mut b, rng, 0.0, 0.7, 0.05, 0.8, |x| hp.run(x));
        for k in 0..24 {
            let f = 400.0 + rng.f32() * 700.0;
            thump(&mut b, k as f32 * 0.07 + rng.f32() * 0.05, f * 1.5, f, 0.02, 0.12, 0.025);
        }
        out.push((Sfx::Fizz, finish(b, 0.7)));
    }
    {
        // Count: a tight low drum with a stick click on top.
        let mut b = vec![0.0; idx(0.6)];
        thump(&mut b, 0.0, 170.0, 105.0, 0.03, 1.0, 0.16);
        let mut bp = Biquad::new(Pass::Band, 900.0, 0.8);
        noise(&mut b, rng, 0.0, 0.8, 0.001, 0.04, |x| bp.run(x));
        click(&mut b, rng, 0.0, 0.5, 2200.0);
        out.push((Sfx::Count, finish(b, 0.75)));
    }
    {
        // Roll: snare strokes that speed up and grow louder for one second, then stop on the round start.
        let mut b = vec![0.0; idx(1.2)];
        let mut t = 0.0;
        while t < 0.97 {
            let k = t / 0.97;
            let amp = 0.25 + 0.75 * k * k;
            let mut bp = Biquad::new(Pass::Band, 2600.0 + rng.f32() * 600.0, 0.6);
            noise(&mut b, rng, t, amp * 1.4, 0.0005, 0.07, |x| bp.run(x));
            thump(&mut b, t, 230.0, 180.0, 0.01, amp * 0.5, 0.05);
            t += 0.085 - 0.05 * k + rng.f32() * 0.006;
        }
        let mut lp = Biquad::new(Pass::Low, 120.0, 0.7);
        noise(&mut b, rng, 0.2, 0.8, 0.7, 0.2, |x| lp.run(x));
        out.push((Sfx::Roll, finish(b, 0.8)));
    }
    {
        // Victory: two short brass stabs and a long open major chord, with timpani and a cymbal swell.
        let mut b = vec![0.0; idx(4.2)];
        for (at, notes, amp, decay) in [
            (0.0, &[110.0, 164.8, 220.0][..], 1.0, 0.18),
            (0.24, &[123.5, 185.0, 246.9][..], 1.0, 0.18),
            (0.5, &[110.0, 138.6, 164.8, 220.0, 277.2, 329.6][..], 1.5, 1.4),
        ] {
            braam(&mut b[idx(at)..], notes, 1.0, amp, 0.012, decay, |t| 500.0 + 3000.0 * (-t * 2.0).exp());
            thump(&mut b, at, 95.0, 55.0, 0.05, 0.9, 0.35);
        }
        for k in 0..10 {
            thump(&mut b, 0.5 + k as f32 * 0.045, 90.0, 60.0, 0.04, 0.25, 0.12);
        }
        let mut hp = Biquad::new(Pass::High, 5000.0, 0.7);
        noise(&mut b, rng, 0.5, 0.5, 0.01, 1.6, |x| hp.run(x));
        echo(&mut b, &[(0.2, 0.22), (0.45, 0.12)]);
        drive(&mut b, 1.4);
        out.push((Sfx::Victory, finish(b, 0.9)));
    }
    {
        // Defeat: a low minor chord, then a darker one that sinks and fades under two slow drum strokes.
        let mut b = vec![0.0; idx(4.8)];
        braam(&mut b, &[55.0, 65.4, 82.4, 110.0], 1.0, 1.3, 0.05, 0.9, |t| 250.0 + 1400.0 * (-t * 2.5).exp());
        braam(&mut b[idx(0.9)..], &[49.0, 58.3, 73.4, 98.0], 0.93, 1.4, 0.08, 1.8, |t| 180.0 + 1100.0 * (-t * 1.2).exp());
        for at in [0.0, 0.9] {
            thump(&mut b, at, 80.0, 40.0, 0.08, 1.0, 0.7);
            let mut lp = Biquad::new(Pass::Low, 140.0, 0.7);
            noise(&mut b, rng, at, 2.0, 0.002, 0.3, |x| lp.run(x));
        }
        metal(&mut b, rng, 0.9, 0.18, 420.0, 1.6);
        echo(&mut b, &[(0.3, 0.25), (0.7, 0.15)]);
        drive(&mut b, 1.3);
        out.push((Sfx::Defeat, finish(b, 0.85)));
    }
    {
        let mut b = vec![0.0; idx(1.6)];
        metal(&mut b, rng, 0.0, 0.35, 3100.0, 0.02);
        let mut hiss = Biquad::new(Pass::High, 3500.0, 0.6);
        for (j, x) in b.iter_mut().enumerate() {
            let t = j as f32 / SR;
            *x += hiss.run(rng.f32() * 2.0 - 1.0) * (t / 0.04).min(1.0) * (-t / 0.5).exp() * 0.6;
        }
        out.push((Sfx::Vent, finish(b, 0.7)));
    }
    // A house coming down: the crack of the walls giving, a deep thump, a long low roar of masonry, stones
    // and bricks that keep hitting the pile, then dust and grit trickling down.
    for _ in 0..2 {
        let mut b = vec![0.0; idx(4.5)];
        let mut crack = Biquad::new(Pass::Band, 900.0, 0.6);
        noise(&mut b, rng, 0.0, 1.4, 0.0, 0.05, |x| crack.run(x));
        thump(&mut b, 0.0, 90.0, 38.0, 0.25, 1.2, 0.6);
        let mut roar = Biquad::new(Pass::Low, 110.0, 0.8);
        let mut body = Biquad::new(Pass::Low, 420.0, 0.7);
        noise(&mut b, rng, 0.05, 2.2, 0.35, 1.3, |x| roar.run(x));
        noise(&mut b, rng, 0.1, 0.5, 0.25, 0.9, |x| body.run(x));
        // Stones: dense at first, then fewer, smaller and higher as the pile settles.
        for _ in 0..140 {
            let settle = rng.f32().powf(1.8);
            let t = 0.08 + settle * 3.6;
            let mut stone = Biquad::new(Pass::Band, jitter(260.0 + 1400.0 * settle, 0.4), 1.4);
            let amp = (0.25 + 0.5 * rng.f32()) * (1.0 - settle).powf(1.5);
            let ring = 0.012 + 0.03 * rng.f32();
            noise(&mut b, rng, t, amp, 0.002, ring, |x| stone.run(x));
        }
        let mut grit = Biquad::new(Pass::High, 2600.0, 0.6);
        noise(&mut b, rng, 0.6, 0.12, 0.8, 1.4, |x| grit.run(x));
        drive(&mut b, 1.3);
        out.push((Sfx::Collapse, finish(b, 0.9)));
    }
    // Wood under load: short dry ticks that come faster, each a little lower or higher than the last, over the groan of
    // the wall. Only noise through narrow bands, no pitch of its own.
    for _ in 0..3 {
        let mut b = vec![0.0; idx(1.7)];
        let mut t = 0.0;
        let mut gap = jitter(0.07, 0.3);
        let tone = jitter(520.0, 0.25);
        while t < 1.2 {
            let mut fibre = Biquad::new(Pass::Band, tone * jitter(1.0, 0.3), 5.0);
            noise(&mut b, rng, t, 2.6 * (0.4 + t), 0.0008, 0.012, |x| fibre.run(x));
            t += gap * jitter(1.0, 0.5);
            gap = (gap * 0.93).max(0.012);
        }
        let mut groan = Biquad::new(Pass::Band, jitter(170.0, 0.15), 1.6);
        noise(&mut b, rng, 0.0, 1.6, 0.5, 0.5, |x| groan.run(x));
        let mut grit = Biquad::new(Pass::High, 2400.0, 0.7);
        crackle(&mut b, rng, 0.2, 1.3, 120.0, 0.5, |x| grit.run(x));
        out.push((Sfx::Creak, finish(b, 0.8)));
    }
    // A thick trunk snapping: two hard cracks, fibres tearing, the boom of it.
    for _ in 0..3 {
        let mut b = vec![0.0; idx(1.0)];
        for t in [0.0, jitter(0.09, 0.4)] {
            let mut crack = Biquad::new(Pass::Band, jitter(1500.0, 0.2), 0.7);
            noise(&mut b, rng, t, 3.2, 0.0, 0.014, |x| crack.run(x));
            let mut body = Biquad::new(Pass::Band, jitter(420.0, 0.2), 1.4);
            noise(&mut b, rng, t, 3.5, 0.001, 0.05, |x| body.run(x));
        }
        let mut fibres = Biquad::new(Pass::Band, jitter(2300.0, 0.2), 1.8);
        crackle(&mut b, rng, 0.04, 0.55, 420.0, 2.4, |x| fibres.run(x));
        thump(&mut b, 0.0, 120.0, 48.0, 0.03, 0.9, 0.12);
        drive(&mut b, 1.5);
        out.push((Sfx::Timber, finish(b, 0.9)));
    }
    // Clay tiles: a rasp as they slide, then dry clacks as they break below.
    for _ in 0..2 {
        let mut b = vec![0.0; idx(1.5)];
        let mut rasp = Biquad::new(Pass::Band, 1900.0, 0.9);
        noise(&mut b, rng, 0.0, 0.7, 0.12, 0.25, |x| rasp.run(x));
        for _ in 0..16 {
            let t = 0.25 + rng.f32() * 0.9;
            let hard = 0.55 + 0.85 * rng.f32();
            let mut clack = Biquad::new(Pass::Band, jitter(1500.0, 0.35), 2.2);
            noise(&mut b, rng, t, hard, 0.0005, 0.012, |x| clack.run(x));
        }
        out.push((Sfx::Tiles, finish(b, 0.7)));
    }
    for v in 0..8 {
        let mut b = vec![0.0; idx(3.0)];
        if v < 2 {
            let mut lp = Biquad::new(Pass::Low, 160.0, 0.7);
            noise(&mut b, rng, 0.0, 4.0, 0.02, jitter(0.5, 0.2), |x| lp.run(x));
            thump(&mut b, 0.0, 70.0, 32.0, 0.1, 0.8, 0.4);
        } else {
            let auto = v % 2 == 0;
            let shots = if auto { 3 + rng.usize(..6) } else { 1 + rng.usize(..3) };
            let gap = if auto { jitter(0.1, 0.15) } else { jitter(0.55, 0.3) };
            for k in 0..shots {
                let t = 0.05 + k as f32 * gap * jitter(1.0, 0.1);
                let mut lp = Biquad::new(Pass::Low, jitter(700.0, 0.2), 0.7);
                noise(&mut b, rng, t, 3.0, 0.0, 0.04, |x| lp.run(x));
                thump(&mut b, t, 150.0, 60.0, 0.02, 0.5, 0.06);
            }
        }
        // Walls far away answer late and dark.
        echo(&mut b, &[(jitter(0.3, 0.2), 0.45), (jitter(0.65, 0.2), 0.3), (jitter(1.1, 0.2), 0.18)]);
        let (mut lp1, mut lp2) = (Biquad::new(Pass::Low, 1200.0, 0.7), Biquad::new(Pass::Low, 1200.0, 0.7));
        b.iter_mut().for_each(|x| *x = lp2.run(lp1.run(*x)));
        out.push((Sfx::Distant, finish(b, 0.6)));
    }
    {
        let len = 9.0;
        let mut b = vec![0.0; idx(len)];
        let mut phase = 0.0f32;
        for (i, x) in b.iter_mut().enumerate() {
            let t = i as f32 / SR;
            let sweep = (t / len * std::f32::consts::PI).sin();
            let f = 250.0 + 430.0 * sweep * (0.96 + 0.04 * (t * 5.5).sin());
            phase = (phase + f / SR * TAU) % TAU;
            let env = (t / 1.5).min(1.0) * ((len - t) / 2.5).min(1.0);
            *x = (phase.sin() + 0.35 * (2.0 * phase).sin() + 0.15 * (3.0 * phase).sin()) * env * 0.3;
        }
        // Heard across the town: late echoes and only the low end.
        echo(&mut b, &[(0.4, 0.5), (0.9, 0.35), (1.6, 0.2)]);
        let mut lp = Biquad::new(Pass::Low, 1100.0, 0.7);
        b.iter_mut().for_each(|x| *x = lp.run(*x));
        out.push((Sfx::Siren, finish(b, 0.6)));
    }
    for _ in 0..2 {
        let mut b = vec![0.0; idx(0.5)];
        knock(&mut b, rng, 0.0, 0.8, 420.0);
        metal(&mut b, rng, 0.0, 0.5, jitter(640.0, 0.02), 0.09);
        let mut lp = Biquad::new(Pass::Low, 2400.0, 0.7);
        b.iter_mut().for_each(|x| *x = lp.run(*x));
        out.push((Sfx::Bell, finish(b, 0.6)));
    }
    {
        let mut b = vec![0.0; idx(3.4)];
        braam(&mut b, &[155.6, 185.0, 233.1], 0.985, 1.0, 0.12, 1.1, |t| 1500.0 * (1.0 - (t / 3.4) * 0.6));
        let mut air = Biquad::new(Pass::Band, 1100.0, 0.8);
        noise(&mut b, rng, 0.0, 0.25, 0.1, 0.8, |x| air.run(x));
        echo(&mut b, &[(0.35, 0.4), (0.8, 0.25)]);
        out.push((Sfx::Horn, finish(b, 0.8)));
    }
    for _ in 0..4 {
        let mut b = vec![0.0; idx(0.6)];
        let gap = jitter(0.085, 0.1);
        for (t, amp) in [(0.0, 1.0), (gap, 0.8)] {
            knock(&mut b, rng, t, amp, jitter(170.0, 0.08));
            thump(&mut b, t, 95.0, 48.0, 0.03, amp * 0.9, 0.09);
            metal(&mut b, rng, t, amp * 0.3, jitter(1250.0, 0.06), 0.03);
        }
        let mut lp = Biquad::new(Pass::Low, 420.0, 0.7);
        noise(&mut b, rng, 0.0, 0.5, 0.06, 0.16, |x| lp.run(x));
        out.push((Sfx::Clack, finish(b, 0.75)));
    }
    {
        let mut b = vec![0.0; idx(6.0)];
        for (t, amp) in [(0.0, 0.7), (0.18, 0.5), (0.5, 1.0), (0.95, 0.6)] {
            thump(&mut b, t, 90.0, 26.0, 0.12, amp, 0.7);
            let mut crack = Biquad::new(Pass::Band, jitter(700.0, 0.3), 0.8);
            noise(&mut b, rng, t, amp * 1.6, 0.001, 0.09, |x| crack.run(x));
        }
        let mut stone = Biquad::new(Pass::Band, 480.0, 1.4);
        crackle(&mut b, rng, 0.1, 3.0, 90.0, 2.4, |x| stone.run(x));
        let mut lp = Biquad::new(Pass::Low, 620.0, 0.6);
        noise(&mut b, rng, 0.5, 1.8, 1.6, 1.7, |x| lp.run(x));
        drive(&mut b, 1.6);
        echo(&mut b, &[(0.5, 0.35), (1.1, 0.2)]);
        out.push((Sfx::Burst, finish(b, 0.9)));
    }
    for _ in 0..3 {
        let len = 1.9;
        let mut b = vec![0.0; idx(len)];
        let (mut low, mut high) = (Biquad::new(Pass::Low, 480.0, 0.6), Biquad::new(Pass::Band, 1700.0, 0.5));
        let (slow, at) = (jitter(3.0, 0.3), rng.f32() * TAU);
        for (i, x) in b.iter_mut().enumerate() {
            let t = i as f32 / SR;
            let w = rng.f32() * 2.0 - 1.0;
            let env = (t / 0.4).min(1.0) * ((len - t) / 0.4).min(1.0);
            *x = (low.run(w) * 1.6 + high.run(w) * 0.28 * (0.8 + 0.2 * (t * slow + at).sin())) * env;
        }
        out.push((Sfx::Rush, finish(b, 0.6)));
    }
    out
}

#[cfg(test)]
mod tests {
    /// Also writes every sound to /tmp/kickback-sfx to listen to.
    #[test]
    fn sounds_are_clean_and_fast() {
        let start = std::time::Instant::now();
        let sounds = super::synth();
        eprintln!("{} sounds in {} ms", sounds.len(), start.elapsed().as_millis());
        let dir = std::env::temp_dir().join("kickback-sfx");
        std::fs::create_dir_all(&dir).unwrap();
        for (i, (key, s)) in sounds.iter().enumerate() {
            let peak = s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            let dc = s.iter().sum::<f32>() / s.len() as f32;
            let rms = (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
            let name: String = format!("{key:?}").chars().filter(char::is_ascii_alphanumeric).collect();
            eprintln!("{i:02} {name:16} {:.2}s peak {peak:.2} rms {rms:.3} dc {dc:.4}", s.len() as f32 / super::SR);
            assert!(peak > 0.5 && peak < 0.99 && s.iter().all(|x| x.is_finite()), "{name} peak {peak}");
            assert!(dc.abs() < 0.01, "{name} dc {dc}");
            std::fs::write(dir.join(format!("{i:02}-{name}.wav")), super::wav(s)).unwrap();
        }
    }
}

/// Bigger guns have bigger, lower parts.
fn reload_pitch(kind: WeaponKind) -> f32 {
    match kind {
        WeaponKind::Pistol | WeaponKind::MachinePistol | WeaponKind::Revolver => 1.25,
        WeaponKind::Smg | WeaponKind::Vector => 1.12,
        WeaponKind::Rifle | WeaponKind::Dmr | WeaponKind::Sniper | WeaponKind::Ak | WeaponKind::Aug => 1.0,
        WeaponKind::Shotgun | WeaponKind::SawnOff | WeaponKind::Lmg | WeaponKind::Minigun => 0.88,
        WeaponKind::GrenadeLauncher | WeaponKind::Mortar | WeaponKind::Rocket => 0.72,
    }
}

// Reload foley cut from CC0 recordings on OpenGameArt: "Handgun Reload Sound Effect" (zer0_sol),
// "Gun reload sounds" (SpringySpringo), "Gun Reload Sound Effects" (BMacZero), "Equipment clicks III" (lfa).
// Mono 16-bit 44.1 kHz.
const MAG_OUT: &[u8] = include_bytes!("../sounds/reload_mag_out.pcm");
const MAG_IN: &[u8] = include_bytes!("../sounds/reload_mag_in.pcm");
const RIFLE_MAG_IN: &[u8] = include_bytes!("../sounds/reload_rifle_mag_in.pcm");
const SLIDE_BACK: &[u8] = include_bytes!("../sounds/reload_slide_back.pcm");
const SLIDE_FORWARD: &[u8] = include_bytes!("../sounds/reload_slide_forward.pcm");
const PUMP_BACK: &[u8] = include_bytes!("../sounds/reload_pump_back.pcm");
const PUMP_FORWARD: &[u8] = include_bytes!("../sounds/reload_pump_forward.pcm");
const SLAP: &[u8] = include_bytes!("../sounds/reload_slap.pcm");
const SEAT: &[u8] = include_bytes!("../sounds/reload_seat.pcm");
const SHELL: &[u8] = include_bytes!("../sounds/reload_shell.pcm");
const CLICK_A: &[u8] = include_bytes!("../sounds/reload_click_a.pcm");
const CLICK_B: &[u8] = include_bytes!("../sounds/reload_click_b.pcm");
const CLICK_C: &[u8] = include_bytes!("../sounds/reload_click_c.pcm");

/// Mixes a recorded part into `b` so its hit lands at `t`: `lead` is how long the part runs before its hit.
/// `rate` above 1 plays it faster and higher.
fn clip(b: &mut [f32], t: f32, pcm: &[u8], lead: f32, gain: f32, rate: f32) {
    let samples: Vec<f32> = pcm.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
    let start = t - lead / rate;
    let skip = idx((-start).max(0.0)) as f32 * rate;
    for (j, out) in b.iter_mut().skip(idx(start.max(0.0))).enumerate() {
        let at = skip + j as f32 * rate;
        let i = at as usize;
        if i + 1 >= samples.len() {
            break;
        }
        *out += gain * (samples[i] + (samples[i + 1] - samples[i]) * at.fract());
    }
}

fn reload_beat(b: &mut [f32], rng: &mut Rng, t: f32, beat: Beat, p: f32) {
    // Recorded parts shift less than the synthesized ones: a big shift makes them sound like toys.
    let r = p.powf(0.6);
    let pistol = p > 1.2;
    match beat {
        Beat::Release => clip(b, t, CLICK_A, 0.01, 0.5, r),
        Beat::MagOut => clip(b, t, MAG_OUT, 0.0, 0.55, r),
        Beat::MagDrop => {
            thump(b, t, 170.0, 85.0, 0.01, 0.3, 0.03);
            knock(b, rng, t, 0.45, 380.0 * p);
            metal(b, rng, t + 0.005, 0.18, 2100.0 * p, 0.03);
            knock(b, rng, t + 0.09, 0.15, 420.0 * p);
        }
        Beat::Pouch => rustle(b, rng, t, 0.35),
        Beat::MagIn if pistol => clip(b, t, MAG_IN, 0.2, 0.9, r),
        Beat::MagIn => {
            clip(b, t, RIFLE_MAG_IN, 0.02, 0.85, r);
            clip(b, t, SEAT, 0.035, 0.5, r);
        }
        Beat::Slap => {
            thump(b, t, 300.0, 150.0, 0.008, 0.5, 0.02);
            clip(b, t, SLAP, 0.035, 0.7, r);
        }
        Beat::Charge => clip(b, t, SLIDE_BACK, 0.08, 0.7, r),
        Beat::ChargeRelease => clip(b, t, SLIDE_FORWARD, 0.05, 1.0, r),
        Beat::SlideRelease => clip(b, t, SLIDE_FORWARD, 0.05, 0.9, r),
        Beat::BoltUp => clip(b, t, CLICK_B, 0.01, 0.6, r),
        Beat::BoltBack => clip(b, t, PUMP_BACK, 0.05, 0.8, r * 1.15),
        Beat::BoltForward => clip(b, t, PUMP_FORWARD, 0.03, 0.8, r * 1.15),
        Beat::BoltDown => {
            clip(b, t, CLICK_C, 0.01, 0.9, r);
            knock(b, rng, t, 0.4, 600.0 * p);
        }
        Beat::Shell => clip(b, t, SHELL, 0.035, 0.7, r),
        Beat::PumpBack => clip(b, t, PUMP_BACK, 0.05, 0.9, r),
        Beat::PumpForward => clip(b, t, PUMP_FORWARD, 0.03, 1.0, r),
        Beat::CylinderOut => {
            clip(b, t, CLICK_A, 0.01, 0.6, r);
            clip(b, t + 0.05, CLICK_B, 0.01, 0.5, r * 0.9);
        }
        Beat::Eject => {
            slide(b, rng, t, 0.06, 0.4, 1600.0, 2400.0);
            casings(b, rng, t, 6);
        }
        Beat::SpeedLoad => {
            knock(b, rng, t, 0.5, 900.0);
            let mut ring = Biquad::new(Pass::Band, 4200.0, 6.0);
            crackle(b, rng, t, 0.05, 600.0, 1.2, |x| ring.run(x));
        }
        Beat::CylinderIn => {
            clip(b, t, CLICK_C, 0.01, 1.0, r);
            let mut ratchet = Biquad::new(Pass::Band, 3600.0, 5.0);
            crackle(b, rng, t + 0.03, 0.18, 90.0, 1.5, |x| ratchet.run(x));
        }
        Beat::CoverOpen => clip(b, t, CLICK_B, 0.01, 0.7, r * 0.85),
        Beat::BeltIn => {
            let mut links = Biquad::new(Pass::Band, 3200.0, 3.0);
            crackle(b, rng, t, 0.25, 220.0, 2.5, |x| links.run(x));
            knock(b, rng, t + 0.2, 0.4, 700.0);
        }
        Beat::CoverClose => {
            knock(b, rng, t, 0.8, 380.0 * p);
            clip(b, t, CLICK_C, 0.01, 1.0, r * 0.8);
        }
        Beat::BreakOpen => clip(b, t, CLICK_A, 0.01, 0.7, r * 0.8),
        Beat::ShellsOut => {
            slide(b, rng, t, 0.05, 0.3, 1500.0, 1900.0);
            knock(b, rng, t + 0.3, 0.35, 750.0);
            knock(b, rng, t + 0.36, 0.25, 820.0);
        }
        Beat::BreakClose => {
            knock(b, rng, t, 0.8, 420.0 * p);
            clip(b, t, CLICK_C, 0.01, 1.0, r * 0.75);
        }
        Beat::TubeIn => {
            slide(b, rng, t - 0.22, 0.22, 0.6, 380.0, 700.0);
            thump(b, t, 220.0, 110.0, 0.02, 0.9, 0.05);
            knock(b, rng, t, 0.9, 260.0);
        }
        Beat::TubeLock => {
            clip(b, t, CLICK_C, 0.01, 0.9, r * 0.7);
            knock(b, rng, t, 0.6, 350.0);
        }
    }
}

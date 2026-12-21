use std::f32::consts::{PI, TAU};

use bevy::audio::Volume;
use bevy::prelude::*;

const SR: u32 = 22050;
const SRF: f32 = SR as f32;
const BARS: usize = 32;
/// Samples per 16th note at 172 BPM.
const STEP: f64 = SR as f64 * 60.0 / 172.0 / 4.0;
const LEN: usize = (BARS as f64 * 16.0 * STEP) as usize;
const TAIL: usize = 2 * SR as usize;
const VOLUME: f32 = 0.4;
/// Share of the menu volume left in a battle.
const IN_BATTLE: f32 = 0.3;

pub struct MusicPlugin;

impl Plugin for MusicPlugin {
    fn build(&self, app: &mut App) {
        let saved = crate::config_file("music").and_then(|f| std::fs::read_to_string(f).ok());
        let song = Song::ALL.into_iter().find(|s| saved.as_deref().is_some_and(|v| v.trim() == s.name())).unwrap_or(Song::JingleBells);
        app.insert_resource(Render { mix: Mix::new(), bar: 0, song })
            .init_resource::<Player>()
            .add_systems(Update, (render_step.run_if(resource_exists::<Render>), toggle_mute, next_song, level));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Song {
    Breakbeat,
    JingleBells,
    DeckTheHalls,
}

impl Song {
    const ALL: [Song; 3] = [Song::Breakbeat, Song::JingleBells, Song::DeckTheHalls];

    fn name(self) -> &'static str {
        match self {
            Song::Breakbeat => "breakbeat",
            Song::JingleBells => "jingle-bells",
            Song::DeckTheHalls => "deck-the-halls",
        }
    }
}

#[derive(Component)]
struct Music;

/// Rendered songs, so switching back plays at once. M mutes every song.
#[derive(Resource, Default)]
struct Player {
    songs: std::collections::HashMap<Song, Handle<AudioSource>>,
    muted: bool,
}

/// A song is rendered one bar per frame, because the web build has no threads.
#[derive(Resource)]
struct Render {
    mix: Mix,
    bar: usize,
    song: Song,
}

#[derive(Default)]
struct Mix {
    dry: Vec<[f32; 2]>,
    /// Goes through the echo too.
    send: Vec<[f32; 2]>,
}

impl Mix {
    fn new() -> Self {
        Mix { dry: vec![[0.0; 2]; LEN + TAIL], send: vec![[0.0; 2]; LEN + TAIL] }
    }
}

fn render_step(mut commands: Commands, mut render: ResMut<Render>, mut sources: ResMut<Assets<AudioSource>>, mut player: ResMut<Player>, playing: Query<Entity, With<Music>>) {
    if render.bar < BARS {
        let (bar, song) = (render.bar, render.song);
        render_bar(&mut render.mix, bar, song);
        render.bar += 1;
        return;
    }
    let samples = finish(std::mem::take(&mut render.mix));
    let handle = sources.add(AudioSource { bytes: wav(&samples).into() });
    player.songs.insert(render.song, handle.clone());
    play(&mut commands, &player, handle, &playing);
    commands.remove_resource::<Render>();
}

fn play(commands: &mut Commands, player: &Player, handle: Handle<AudioSource>, playing: &Query<Entity, With<Music>>) {
    for e in playing {
        commands.entity(e).despawn();
    }
    let settings = PlaybackSettings::LOOP.with_volume(Volume::SILENT);
    commands.spawn((Music, AudioPlayer(handle), if player.muted { settings.muted() } else { settings }));
}

/// The music is loud in the menu and quiet under the battle. It drops back more while a round ends, so the fanfare carries.
fn level(
    open: Res<crate::menu::MenuOpen>,
    sim: Res<crate::Sim>,
    settings: Res<crate::settings::Settings>,
    time: Res<Time<Real>>,
    mut sinks: Query<&mut AudioSink, With<Music>>,
) {
    let place = if open.0 {
        1.0
    } else if sim.0.round_over_in > 0.0 {
        0.1
    } else {
        IN_BATTLE
    };
    let target = VOLUME * place * settings.music;
    let k = (time.delta_secs() * 2.0).min(1.0);
    for mut sink in &mut sinks {
        let v = sink.volume().to_linear();
        if (v - target).abs() > 0.001 {
            sink.set_volume(Volume::Linear(v + (target - v) * k));
        }
    }
}

fn toggle_mute(keys: Res<ButtonInput<KeyCode>>, mut player: ResMut<Player>, mut sinks: Query<&mut AudioSink, With<Music>>) {
    if keys.just_pressed(KeyCode::KeyM) {
        player.muted = !player.muted;
        for mut sink in &mut sinks {
            if player.muted { sink.mute() } else { sink.unmute() }
        }
    }
}

/// N plays the next song and remembers it. A song not heard yet renders first, in about half a second.
fn next_song(
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    player: Res<Player>,
    render: Option<Res<Render>>,
    mut current: Local<Option<Song>>,
    playing: Query<Entity, With<Music>>,
) {
    let now = *current.get_or_insert_with(|| render.as_ref().map_or(Song::Breakbeat, |r| r.song));
    if !keys.just_pressed(KeyCode::KeyN) || render.is_some() {
        return;
    }
    let next = Song::ALL[(Song::ALL.iter().position(|&s| s == now).unwrap_or(0) + 1) % Song::ALL.len()];
    *current = Some(next);
    match player.songs.get(&next) {
        Some(handle) => play(&mut commands, &player, handle.clone(), &playing),
        None => commands.insert_resource(Render { mix: Mix::new(), bar: 0, song: next }),
    }
    if let Some(file) = crate::config_file("music") {
        // A setting that cannot be saved only resets next time.
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, next.name());
    }
}

const EVEN: &[(usize, usize, i32)] = &[(0, 3, 0), (3, 3, 0), (6, 4, 3), (10, 4, 0), (14, 2, -2)];
const ODD: &[(usize, usize, i32)] = &[(0, 3, 0), (3, 3, 0), (6, 2, 5), (8, 4, 3), (12, 2, 1), (14, 2, -4)];
const DROP_EVEN: &[(usize, usize, i32)] = &[(0, 3, 0), (3, 2, 12), (5, 1, 0), (6, 4, 3), (10, 4, 0), (14, 2, 10)];
const DROP_ODD: &[(usize, usize, i32)] =
    &[(0, 3, 0), (3, 3, 0), (6, 2, 5), (8, 4, 3), (12, 1, 13), (13, 1, 1), (14, 2, -4)];

/// Bars 0-7 groove, 8-15 adds stabs and hits, 16-19 break and build, 20-31 drop. The carols keep the drums
/// and swap the bass line, stabs and lead for their own tune on bells.
fn render_bar(mix: &mut Mix, bar: usize, song: Song) {
    let at = |step: usize| ((bar * 16 + step) as f64 * STEP).round() as usize;
    let odd = bar % 2 == 1;
    let build = (16..20).contains(&bar);
    let drop = bar >= 20;

    for &k in kicks(bar) {
        kick(mix, at(k), 1.0);
    }

    match bar {
        18 => (0..16).step_by(2).for_each(|s| snare(mix, at(s), 0.35 + s as f32 * 0.025)),
        19 => (0..14).for_each(|s| snare(mix, at(s), 0.6 + s as f32 * 0.03)),
        _ => {
            snare(mix, at(4), 1.0);
            snare(mix, at(12), 1.0);
            if bar % 8 == 7 {
                for s in [9, 13, 14, 15] {
                    snare(mix, at(s), 0.3 + (s - 9) as f32 * 0.1);
                }
            } else {
                for s in if odd { [9, 15] } else { [7, 14] } {
                    snare(mix, at(s), 0.3);
                }
            }
        }
    }

    if bar != 19 {
        for s in (0..16).step_by(2) {
            let offbeat = s % 4 == 2;
            if build && !offbeat {
                continue;
            }
            hat(mix, at(s), if offbeat { 1.0 } else { 0.5 }, odd && s == 14 && !build);
        }
        if drop {
            (1..16).step_by(2).for_each(|s| hat(mix, at(s), 0.3, false));
        }
    }

    if bar == 18 {
        riser(mix, at(0), at(30) - at(0));
    }
    if bar == 20 {
        impact(mix, at(0));
    }
    if let Some(carol) = carol(song) {
        carol_bar(mix, bar, &carol);
        return;
    }

    let riff: &[(usize, usize, i32)] = match bar {
        16 | 18 => &[(0, 16, 0)],
        17 => &[(0, 8, -4), (8, 8, -2)],
        19 => &[(0, 14, 0)],
        20.. if odd => DROP_ODD,
        20.. => DROP_EVEN,
        _ if odd => ODD,
        _ => EVEN,
    };
    for &(s, len, note) in riff {
        reese(mix, at(s), at(s + len) - at(s), note);
    }

    let chord = if odd { [46, 50, 53, 58] } else { [50, 53, 57, 62] };
    if (8..16).contains(&bar) || drop {
        let steps = if odd { [3, 11] } else { [6, 14] };
        stab(mix, at(steps[0]), chord, -0.5);
        stab(mix, at(steps[1]), chord, 0.5);
    }
    if bar == 16 || bar == 17 {
        stab(mix, at(0), chord, 0.0);
    }

    if bar % 4 == 0 && ((8..16).contains(&bar) || drop) {
        lead(mix, at(0), 62, 1.0);
    }
    if drop && bar % 4 == 2 {
        lead(mix, at(8), 65, 0.8);
        lead(mix, at(11), 60, 0.7);
    }
}

/// A carol: the tune as (start, length, MIDI note) in eighth notes, four to a bar of the loop, and the chord root
/// of every two bars as an offset from D.
struct Carol {
    tune: Vec<(usize, usize, i32)>,
    roots: [i32; 16],
}

const C: i32 = 60;
const D: i32 = 62;
const E: i32 = 64;
const F: i32 = 65;
const G: i32 = 67;
const A: i32 = 69;
const B: i32 = 71;

fn carol(song: Song) -> Option<Carol> {
    // Bars of the tune in eighths: (offset in the bar, length, note).
    let line = |bars: &[&[(usize, usize, i32)]]| -> Vec<(usize, usize, i32)> {
        bars.iter().enumerate().flat_map(|(b, notes)| notes.iter().map(move |&(s, l, n)| (b * 8 + s, l, n))).collect()
    };
    let shift = |notes: Vec<(usize, usize, i32)>, by: usize| notes.into_iter().map(move |(s, l, n)| (s + by, l, n));
    match song {
        Song::Breakbeat => None,
        Song::JingleBells => {
            let start: &[&[(usize, usize, i32)]] = &[
                &[(0, 2, E), (2, 2, E), (4, 4, E)],
                &[(0, 2, E), (2, 2, E), (4, 4, E)],
                &[(0, 2, E), (2, 2, G), (4, 3, C), (7, 1, D)],
                &[(0, 8, E)],
                &[(0, 2, F), (2, 2, F), (4, 3, F), (7, 1, F)],
                &[(0, 2, F), (2, 2, E), (4, 2, E), (6, 1, E), (7, 1, E)],
            ];
            let mut first = start.to_vec();
            first.extend_from_slice(&[&[(0, 2, E), (2, 2, D), (4, 2, D), (6, 2, E)], &[(0, 4, D), (4, 4, G)]]);
            let mut second = start.to_vec();
            second.extend_from_slice(&[&[(0, 2, G), (2, 2, G), (4, 2, F), (6, 2, D)], &[(0, 8, C)]]);
            let tune = line(&first).into_iter().chain(shift(line(&second), 64)).collect();
            Some(Carol { tune, roots: [-2, -2, -2, -2, 3, -2, 0, 5, -2, -2, -2, -2, 3, -2, 5, -2] })
        }
        Song::DeckTheHalls => {
            let fa_la: &[&[(usize, usize, i32)]] = &[
                &[(0, 3, G), (3, 1, F), (4, 2, E), (6, 2, D)],
                &[(0, 2, C), (2, 2, D), (4, 2, E), (6, 2, C)],
                &[(0, 1, D), (1, 1, E), (2, 1, F), (3, 1, D), (4, 3, E), (7, 1, D)],
                &[(0, 2, C), (2, 2, B - 12), (4, 4, C)],
            ];
            let season: &[&[(usize, usize, i32)]] = &[
                &[(0, 3, D), (3, 1, E), (4, 2, F), (6, 2, D)],
                &[(0, 3, E), (3, 1, F), (4, 2, G), (6, 2, D)],
                &[(0, 1, E), (1, 1, F + 1), (2, 2, G), (4, 1, A), (5, 1, B), (6, 2, C + 12)],
                &[(0, 2, B), (2, 2, A), (4, 4, G)],
            ];
            let tune = line(fa_la).into_iter().chain(shift(line(fa_la), 32)).chain(shift(line(season), 64)).chain(shift(line(fa_la), 96)).collect();
            Some(Carol { tune, roots: [-2, -2, 5, -2, -2, -2, 5, -2, 5, -2, 0, 5, -2, -2, 5, -2] })
        }
    }
}

fn carol_bar(mix: &mut Mix, bar: usize, carol: &Carol) {
    let at = |step: usize| ((bar * 16 + step) as f64 * STEP).round() as usize;
    let root = carol.roots[bar / 2];
    for &(s, len, note) in &[(0, 3, root), (3, 3, root), (6, 4, root + 7), (10, 6, root)] {
        reese(mix, at(s), at(s + len) - at(s), note);
    }
    // A major triad over the root, an octave up.
    let triad = [50 + root, 54 + root, 57 + root, 62 + root];
    if bar >= 8 && !(16..20).contains(&bar) {
        stab(mix, at(6), triad, -0.5);
        stab(mix, at(14), triad, 0.5);
    }
    for (s, _, note) in carol.tune.iter().filter(|n| n.0 / 4 == bar) {
        bell(mix, at((s % 4) * 4), note + 12, 1.0);
    }
    for s in (0..16).step_by(2) {
        sleigh(mix, at(s), if s % 4 == 2 { 1.0 } else { 0.55 });
    }
}

/// A struck bell: a sine phase-modulated at an odd ratio, the clang dying faster than the tone.
fn bell(mix: &mut Mix, at: usize, note: i32, vel: f32) {
    let n = secs(1.6);
    let f = midi(note);
    let (mut carrier, mut modulator) = (0.0f32, 0.0f32);
    for i in 0..n {
        let t = i as f32 / SRF;
        carrier = (carrier + f / SRF).fract();
        modulator = (modulator + f * 3.5 / SRF).fract();
        let index = 2.4 * (-t * 7.0).exp() + 0.25;
        let x = (TAU * carrier + index * (TAU * modulator).sin()).sin();
        let y = x * (-t * 3.0).exp() * 0.13 * vel * edge(i, n);
        add(&mut mix.send, at + i, y * 0.85, y);
    }
}

/// Sleigh bells: a short shake of bright metal on every eighth.
fn sleigh(mix: &mut Mix, at: usize, vel: f32) {
    let n = secs(0.12);
    let mut rng = fastrand::Rng::with_seed(at as u64 ^ 0x51e1);
    let mut bands = [Svf::default(); 3];
    for i in 0..n {
        let t = i as f32 / SRF;
        let nz = noise(&mut rng);
        let ring: f32 = bands.iter_mut().zip([6200.0, 8100.0, 10400.0]).map(|(b, fc)| b.run(nz, fc, 6.0).1).sum();
        let shake = (-t * 38.0).exp() * (1.0 + 0.6 * (TAU * 45.0 * t).sin());
        let x = ring * shake * 0.06 * vel * edge(i, n);
        add(&mut mix.dry, at + i, x * 0.7, x);
    }
}

fn kicks(bar: usize) -> &'static [usize] {
    match (bar, bar % 2) {
        (16..20, _) => &[],
        (20.., 0) => &[0, 3, 10],
        (20.., _) => &[0, 2, 10, 13],
        (_, 0) => &[0, 10],
        _ => &[0, 2, 10],
    }
}

/// Sidechain gain for the bass: dips after each kick.
fn duck(abs: usize) -> f32 {
    let s = (abs % LEN) as f64 / STEP;
    let bar = s as usize / 16;
    let pos = s - (bar * 16) as f64;
    let mut since = 99.0f64;
    for &k in kicks((bar + BARS - 1) % BARS) {
        since = since.min(pos + 16.0 - k as f64);
    }
    for &k in kicks(bar) {
        if k as f64 <= pos {
            since = since.min(pos - k as f64);
        }
    }
    let t = (since * STEP) as f32 / SRF;
    1.0 - 0.55 * (-t * 14.0).exp() * (t / 0.004).min(1.0)
}

/// Bass filter base cutoff, drive and post filter cutoff at this point of the track.
fn bass_tone(abs: usize) -> (f32, f32, f32) {
    let bars = ((abs % LEN) as f64 / STEP / 16.0) as f32;
    match bars as usize {
        16..20 => {
            let p = (bars - 16.0) / 4.0;
            (150.0 * 2f32.powf(5.0 * p), 2.0 + 3.0 * p, 1500.0 + 1500.0 * p)
        }
        20.. => {
            let lfo = 0.5 - 0.5 * (TAU * bars).cos();
            (350.0 * 2f32.powf(2.8 * lfo), 4.0, 2600.0)
        }
        _ => {
            let lfo = 0.5 - 0.5 * (TAU * bars / 2.0).cos();
            (250.0 * 2f32.powf(2.2 * lfo), 2.5, 1800.0)
        }
    }
}

fn kick(mix: &mut Mix, at: usize, vel: f32) {
    let n = secs(0.3);
    let mut rng = fastrand::Rng::with_seed(at as u64);
    let mut ph = 0.0f32;
    for i in 0..n {
        let t = i as f32 / SRF;
        ph += (45.0 + 150.0 * (-t * 30.0).exp()) / SRF;
        let body = (TAU * ph).sin() * (-t * 8.0).exp();
        let click = noise(&mut rng) * (-t * 400.0).exp() * 0.4;
        let x = ((body + click) * 2.5).tanh() * 0.8 * vel * edge(i, n);
        add(&mut mix.dry, at + i, x, x);
    }
}

fn snare(mix: &mut Mix, at: usize, vel: f32) {
    let n = secs(0.2);
    let mut rng = fastrand::Rng::with_seed(at as u64 ^ 0x5a);
    let mut hp = Svf::default();
    let mut ph = 0.0f32;
    for i in 0..n {
        let t = i as f32 / SRF;
        ph += (175.0 + 80.0 * (-t * 50.0).exp()) / SRF;
        let tone = (TAU * ph).sin() * (-t * 30.0).exp();
        let nz = hp.run(noise(&mut rng), 1500.0, 0.8).2 * (-t * 16.0).exp();
        let x = ((tone * 0.8 + nz * 1.4) * 2.0).tanh() * 0.45 * vel * edge(i, n);
        add(&mut mix.dry, at + i, x, x);
    }
}

fn hat(mix: &mut Mix, at: usize, vel: f32, open: bool) {
    let (n, decay) = if open { (secs(0.18), 16.0) } else { (secs(0.05), 80.0) };
    let mut rng = fastrand::Rng::with_seed(at as u64 ^ 0xa7);
    let mut hp = Svf::default();
    for i in 0..n {
        let t = i as f32 / SRF;
        let x = hp.run(noise(&mut rng), 7000.0, 1.2).2 * (-t * decay).exp() * 0.1 * vel * edge(i, n);
        add(&mut mix.dry, at + i, x * 0.8, x);
    }
}

/// Detuned saws through a moving filter and distortion, with a sine sub.
fn reese(mix: &mut Mix, at: usize, len: usize, note: i32) {
    let f = midi(38 + note);
    let release = secs(0.02);
    let mut ph = [0.11f32, 0.53, 0.87];
    let detune = [0.993, 1.0, 1.0075];
    let mut sub = 0.0f32;
    let mut lp = [Svf::default(); 2];
    let mut post = [Svf::default(); 2];
    for i in 0..len + release {
        let t = i as f32 / SRF;
        let abs = at + i;
        let (base, drive, post_fc) = bass_tone(abs);
        let fc = base * (1.0 + 1.5 * (-t * 14.0).exp());
        let mut saw = [0.0; 3];
        for k in 0..3 {
            ph[k] = (ph[k] + f * detune[k] / SRF).fract();
            saw[k] = ph[k] * 2.0 - 1.0;
        }
        sub = (sub + f / SRF).fract();
        let gate = if i < len { 1.0 } else { 1.0 - (i - len) as f32 / release as f32 };
        let env = (i as f32 / 90.0).min(1.0) * gate * duck(abs);
        let input = [saw[0] + 0.6 * saw[1], saw[2] + 0.6 * saw[1]];
        let mut out = [0.0; 2];
        for c in 0..2 {
            let d = (lp[c].run(input[c], fc, 1.4).0 * drive).tanh();
            out[c] = (post[c].run(d, post_fc, 0.7).0 * 0.3 + (TAU * sub).sin() * 0.38) * env;
        }
        add(&mut mix.dry, abs, out[0], out[1]);
    }
}

fn stab(mix: &mut Mix, at: usize, chord: [i32; 4], pan: f32) {
    let n = secs(0.3);
    let mut ph = [0.0f32; 8];
    let mut lp = Svf::default();
    for i in 0..n {
        let t = i as f32 / SRF;
        let mut sum = 0.0;
        for (k, p) in ph.iter_mut().enumerate() {
            let detune = if k % 2 == 0 { 0.996 } else { 1.004 };
            *p = (*p + midi(chord[k / 2]) * detune / SRF).fract();
            sum += *p * 2.0 - 1.0;
        }
        let x = lp.run(sum, 500.0 + 3500.0 * (-t * 25.0).exp(), 2.0).0;
        let y = (x * 1.5).tanh() * (-t * 9.0).exp() * 0.09 * edge(i, n);
        add(&mut mix.send, at + i, y * (1.0 - pan.max(0.0)), y * (1.0 + pan.min(0.0)));
    }
}

/// A saw lead that dives an octave into the note.
fn lead(mix: &mut Mix, at: usize, note: i32, vel: f32) {
    let n = secs(0.45);
    let f0 = midi(note);
    let (mut saw, mut sq) = (0.0f32, 0.0f32);
    let mut lp = Svf::default();
    for i in 0..n {
        let t = i as f32 / SRF;
        let vibrato = 0.15 * (TAU * 6.0 * t).sin() * (t * 4.0).min(1.0);
        let f = f0 * 2f32.powf((12.0 * (-t * 25.0).exp() + vibrato) / 12.0);
        saw = (saw + f / SRF).fract();
        sq = (sq + f * 0.5 * 1.003 / SRF).fract();
        let x = saw * 2.0 - 1.0 + if sq < 0.5 { 0.6 } else { -0.6 };
        let y = (lp.run(x, 2400.0, 1.5).0 * 2.0).tanh() * (-t * 5.0).exp() * 0.1 * vel * edge(i, n);
        add(&mut mix.send, at + i, y, y);
    }
}

fn riser(mix: &mut Mix, at: usize, n: usize) {
    let mut rng = fastrand::Rng::with_seed(at as u64);
    let mut bp = Svf::default();
    let mut ph = 0.0f32;
    for i in 0..n {
        let p = i as f32 / n as f32;
        ph += 200.0 * 2f32.powf(2.0 * p) / SRF;
        let nz = bp.run(noise(&mut rng), 300.0 * 2f32.powf(4.3 * p), 3.0).1;
        let x = (nz * 0.8 + (TAU * ph).sin() * 0.2) * p * p * 0.25 * edge(i, n);
        add(&mut mix.send, at + i, x, x);
    }
}

fn impact(mix: &mut Mix, at: usize) {
    let n = secs(1.5);
    let mut rng = fastrand::Rng::with_seed(at as u64);
    let mut lp = Svf::default();
    let mut ph = 0.0f32;
    for i in 0..n {
        let t = i as f32 / SRF;
        ph += (30.0 + 60.0 * (-t * 6.0).exp()) / SRF;
        let nz = lp.run(noise(&mut rng), 100.0 + 1200.0 * (-t * 2.0).exp(), 0.7).0 * (-t * 3.0).exp();
        let x = (nz * 0.6 + (TAU * ph).sin() * (-t * 2.5).exp() * 0.8) * 0.45 * edge(i, n);
        add(&mut mix.dry, at + i, x, x);
    }
}

/// Wraps the tails onto the start, adds a ping-pong echo and masters to a seamless loop.
fn finish(mut mix: Mix) -> Vec<[f32; 2]> {
    for buf in [&mut mix.dry, &mut mix.send] {
        for i in LEN..buf.len() {
            let [l, r] = buf[i];
            buf[i - LEN][0] += l;
            buf[i - LEN][1] += r;
        }
        buf.truncate(LEN);
    }
    // Two passes over the loop so the echo at the start includes the end.
    let d = (3.0 * STEP) as usize;
    let mut echo = vec![[0.0f32; 2]; LEN];
    for _ in 0..2 {
        for i in 0..LEN {
            let j = (i + LEN - d) % LEN;
            let (s, e) = (mix.send[j], echo[j]);
            echo[i] = [s[0] + 0.4 * e[1], s[1] + 0.4 * e[0]];
        }
    }
    let mut out: Vec<[f32; 2]> = (0..LEN)
        .map(|i| std::array::from_fn(|c| mix.dry[i][c] + mix.send[i][c] + 0.35 * echo[i][c]))
        .collect();
    let mut mean = [0.0f64; 2];
    for s in &out {
        for c in 0..2 {
            mean[c] += s[c] as f64 / LEN as f64;
        }
    }
    for s in &mut out {
        for c in 0..2 {
            s[c] -= mean[c] as f32;
        }
    }
    let peak = out.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
    for x in out.iter_mut().flatten() {
        *x *= 0.89 / peak;
    }
    out
}

fn wav(samples: &[[f32; 2]]) -> Vec<u8> {
    let data = (samples.len() * 4) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&SR.to_le_bytes());
    b.extend_from_slice(&(SR * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for x in samples.iter().flatten() {
        b.extend_from_slice(&((x * 32767.0) as i16).to_le_bytes());
    }
    b
}

/// Topology-preserving state variable filter. Returns (low, band, high).
#[derive(Default, Clone, Copy)]
struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    fn run(&mut self, x: f32, fc: f32, q: f32) -> (f32, f32, f32) {
        let g = (PI * fc.min(SRF * 0.45) / SRF).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        (v2, v1, x - k * v1 - v2)
    }
}

fn add(buf: &mut [[f32; 2]], i: usize, l: f32, r: f32) {
    buf[i][0] += l;
    buf[i][1] += r;
}

/// 1 ms fade in and 3 ms fade out, so no voice starts or stops with a click.
fn edge(i: usize, n: usize) -> f32 {
    (i as f32 / 22.0).min((n - i) as f32 / 66.0).min(1.0)
}

fn secs(s: f32) -> usize {
    (s * SRF) as usize
}

fn midi(note: i32) -> f32 {
    440.0 * 2f32.powf((note - 69) as f32 / 12.0)
}

fn noise(rng: &mut fastrand::Rng) -> f32 {
    rng.f32() * 2.0 - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_song_renders_a_clean_loop() {
        for song in Song::ALL {
            renders_clean_loop(song);
        }
    }

    fn renders_clean_loop(song: Song) {
        let start = std::time::Instant::now();
        let mut mix = Mix::new();
        let mut slowest = std::time::Duration::ZERO;
        for bar in 0..BARS {
            let t = std::time::Instant::now();
            render_bar(&mut mix, bar, song);
            slowest = slowest.max(t.elapsed());
        }
        let t = std::time::Instant::now();
        let out = finish(mix);
        let bytes = wav(&out);
        println!("total {:?}, slowest bar {slowest:?}, finish {:?}", start.elapsed(), t.elapsed());

        let peak = out.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak < 0.98, "peak {peak}");
        for c in 0..2 {
            let mean = out.iter().map(|s| s[c] as f64).sum::<f64>() / LEN as f64;
            assert!(mean.abs() < 1e-3, "dc {mean}");
        }
        let mut diffs: Vec<f32> = out.windows(2).map(|w| (w[1][0] - w[0][0]).abs()).collect();
        diffs.sort_by(f32::total_cmp);
        let p99 = diffs[diffs.len() * 99 / 100];
        let jump = (0..2).map(|c| (out[0][c] - out[LEN - 1][c]).abs()).fold(0.0, f32::max);
        println!("peak {peak}, loop jump {jump}, p99 step {p99}");
        assert!(jump < p99, "click at loop point");

        std::fs::create_dir_all("/tmp/kickback-music").unwrap();
        std::fs::write(format!("/tmp/kickback-music/{}.wav", song.name()), bytes).unwrap();
    }
}
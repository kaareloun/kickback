use std::collections::HashMap;
use std::f32::consts::TAU;

use bevy::audio::{SpatialScale, Volume};
use bevy::prelude::*;
use fastrand::Rng;
use kickback_sim::{Event, HitZone, PlayerId, WeaponKind};

use crate::{LocalPlayer, Sim, SimEvent, TickSet};

pub struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, load_sounds).add_systems(FixedUpdate, play_sounds.after(TickSet::Step));
    }
}

const RATE: u32 = 44100;
const SR: f32 = RATE as f32;
const MAX_VOICES: usize = 24;
const HEARING_RANGE: f32 = 2000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Sfx {
    Shot(WeaponKind),
    Reload(WeaponKind),
    Dirt,
    Ricochet,
    Flesh,
    Head,
    Death,
    Jump,
    Land,
    Jet,
    Respawn,
    Empty,
}

/// All variations of each sound.
#[derive(Resource)]
struct Bank(HashMap<Sfx, Vec<Handle<AudioSource>>>);

/// A playing sound and its start volume, for the voice cap.
#[derive(Component)]
struct Voice(f32);

/// Soldier state from the last tick, for sounds that have no sim event.
#[derive(Default)]
struct Track {
    dry_fire: bool,
    fuel: f32,
    next_jet: u64,
}

fn load_sounds(mut commands: Commands, mut sources: ResMut<Assets<AudioSource>>) {
    let mut bank: HashMap<Sfx, Vec<Handle<AudioSource>>> = HashMap::new();
    for (key, samples) in synth() {
        bank.entry(key).or_default().push(sources.add(AudioSource { bytes: wav(&samples).into() }));
    }
    commands.insert_resource(Bank(bank));
}

fn play_sounds(
    mut commands: Commands,
    mut events: MessageReader<SimEvent>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    bank: Res<Bank>,
    voices: Query<(Entity, &Voice)>,
    mut tracks: Local<HashMap<PlayerId, Track>>,
) {
    let world = &sim.0;
    let Some(ear) = world.soldier(me.0).map(|s| s.head_center()) else {
        events.clear();
        return;
    };
    let mut playing: Vec<(Entity, f32)> = voices.iter().map(|(e, v)| (e, v.0)).collect();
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
        let handles = &bank.0[&key];
        let pan = (offset.x / 900.0).clamp(-1.0, 1.0);
        let settings = PlaybackSettings::DESPAWN
            .with_volume(Volume::Linear(volume))
            .with_speed(0.96 + fastrand::f32() * 0.08)
            .with_spatial(true)
            .with_spatial_scale(SpatialScale::new(0.25));
        // With no SpatialListener the ears sit at x = -2 and 2. Scaled by 0.25 every emitter stays
        // within 1 unit of both ears, so rodio only pans and does not fade. Rodio 0.22 makes the
        // far ear louder, so x is mirrored.
        let entity = commands
            .spawn((
                AudioPlayer::new(handles[fastrand::usize(..handles.len())].clone()),
                settings,
                Transform::from_xyz(-2.0 * pan, 0.0, 0.0),
                Voice(volume),
            ))
            .id();
        playing.push((entity, volume));
    };

    let mut hit_victims = Vec::new();
    let mut impacts = 0;
    for SimEvent(event) in events.read() {
        match *event {
            Event::Shot { shooter, muzzle, weapon, .. } => {
                play(Sfx::Shot(shot_sound(weapon)), muzzle, if shooter == me.0 { 1.0 } else { 0.75 })
            }
            Event::Impact { pos, weapon, .. } => {
                // A shotgun blast lands 8 pellets in one tick.
                impacts += 1;
                if impacts <= 4 {
                    let key = if fastrand::f32() < 0.2 { Sfx::Ricochet } else { Sfx::Dirt };
                    play(key, pos, if weapon == WeaponKind::Shotgun { 0.2 } else { 0.35 });
                }
            }
            Event::Hit { victim, pos, zone, .. } => {
                if !hit_victims.contains(&victim) {
                    hit_victims.push(victim);
                    let key = if zone == HitZone::Head { Sfx::Head } else { Sfx::Flesh };
                    play(key, pos, 0.75);
                }
            }
            Event::Killed { pos, .. } => play(Sfx::Death, pos, 0.8),
            Event::Flashbang { pos } => play(Sfx::Shot(shot_sound(WeaponKind::Sniper)), pos, 1.0),
            Event::SmokePopped { pos } => play(Sfx::Dirt, pos, 0.6),
            Event::Spawned { pos, .. } => play(Sfx::Respawn, pos, 0.5),
            Event::ReloadStarted { id } => {
                if let Some(s) = world.soldier(id) {
                    play(Sfx::Reload(s.weapon.kind), s.pos, 0.55);
                }
            }
            Event::Jumped { id } => {
                if let Some(s) = world.soldier(id) {
                    play(Sfx::Jump, s.pos, 0.35);
                }
            }
            Event::Landed { id, speed } => {
                if let Some(s) = world.soldier(id) {
                    play(Sfx::Land, s.pos, (speed / 900.0).clamp(0.15, 0.8));
                }
            }
            _ => {}
        }
    }

    for s in &world.soldiers {
        let track = tracks.entry(s.id).or_default();
        let dry_fire = s.alive && s.input.fire && s.weapon.ammo == 0;
        if dry_fire && !track.dry_fire {
            play(Sfx::Empty, s.muzzle(), 0.5);
        }
        track.dry_fire = dry_fire;
        if s.alive && s.input.jet && s.jet_fuel < track.fuel && world.tick >= track.next_jet {
            play(Sfx::Jet, s.pos, 0.4);
            track.next_jet = world.tick + 12;
        }
        track.fuel = s.jet_fuel;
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

/// Metal sliding on metal.
fn scrape(buf: &mut [f32], rng: &mut Rng, start: f32, amp: f32, freq: f32, len: f32) {
    let mut bp = Biquad::new(Pass::Band, freq, 2.0);
    noise(buf, rng, start, amp * 3.0, len * 0.4, len * 0.35, |x| bp.run(x));
    let mut ring = Biquad::new(Pass::Band, freq * 2.2, 6.0);
    crackle(buf, rng, start, len, 900.0, amp * 2.0, |x| ring.run(x));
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

/// Mixes in `mech` at `level` of the finished `blast` peak.
fn add_mech(blast: Vec<f32>, mech: Vec<f32>, level: f32) -> Vec<f32> {
    let mech = finish(mech, level);
    finish(blast.iter().zip(&mech).map(|(a, b)| a + b).collect(), 0.95)
}

fn synth() -> Vec<(Sfx, Vec<f32>)> {
    let mut rng = Rng::with_seed(7);
    let rng = &mut rng;
    let mut out = Vec::new();

    let rifle = Gun {
        len: 0.75,
        crack: 1.2,
        crack_decay: 0.0015,
        body_freq: 1500.0,
        body_decay: 0.035,
        boom_freq: 300.0,
        boom: 3.0,
        boom_decay: 0.06,
        thump_hi: 150.0,
        thump_lo: 55.0,
        thump: 0.9,
        thump_decay: 0.07,
        tail_freq: 900.0,
        tail: 1.4,
        tail_decay: 0.22,
        drive: 2.2,
        echoes: &[(0.09, 0.25), (0.21, 0.12)],
    };
    let smg = Gun {
        len: 0.4,
        crack: 1.0,
        crack_decay: 0.001,
        body_freq: 2200.0,
        body_decay: 0.022,
        boom_freq: 400.0,
        boom: 2.0,
        boom_decay: 0.03,
        thump_hi: 200.0,
        thump_lo: 80.0,
        thump: 0.6,
        thump_decay: 0.04,
        tail_freq: 1300.0,
        tail: 1.0,
        tail_decay: 0.1,
        drive: 2.5,
        echoes: &[(0.07, 0.15)],
    };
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
    for _ in 0..4 {
        out.push((Sfx::Shot(WeaponKind::Rifle), finish(gun(rng, &rifle), 0.95)));
        out.push((Sfx::Shot(WeaponKind::Smg), finish(gun(rng, &smg), 0.9)));
    }
    for _ in 0..3 {
        let blast = finish(gun(rng, &shotgun), 1.0);
        let mut pump = vec![0.0; blast.len()];
        let t = jitter(0.45, 0.05);
        click(&mut pump, rng, t, 0.6, 3000.0);
        scrape(&mut pump, rng, t + 0.01, 1.0, 1500.0, 0.08);
        click(&mut pump, rng, t + 0.13, 1.0, 2500.0);
        scrape(&mut pump, rng, t + 0.14, 0.8, 1700.0, 0.06);
        out.push((Sfx::Shot(WeaponKind::Shotgun), add_mech(blast, pump, 0.25)));

        let mut buf = gun(rng, &sniper);
        // The supersonic N-wave: a sharp jump up, a ramp down, a jump back.
        for (j, x) in buf.iter_mut().take(idx(0.0008)).enumerate() {
            *x += 0.8 * (1.0 - 2.0 * j as f32 / idx(0.0008) as f32);
        }
        let blast = finish(buf, 1.0);
        let mut bolt = vec![0.0; blast.len()];
        let t = jitter(0.8, 0.05);
        click(&mut bolt, rng, t, 0.7, 3400.0);
        scrape(&mut bolt, rng, t + 0.06, 1.0, 1800.0, 0.09);
        scrape(&mut bolt, rng, t + 0.2, 0.9, 2000.0, 0.08);
        click(&mut bolt, rng, t + 0.29, 1.0, 2800.0);
        out.push((Sfx::Shot(WeaponKind::Sniper), add_mech(blast, bolt, 0.22)));
    }

    for kind in WeaponKind::EVERY {
        let r = kind.stats().reload;
        let mut buf = vec![0.0; idx(r + 0.15)];
        let b = &mut buf;
        if kind == WeaponKind::Shotgun {
            let shells = kind.stats().mag;
            for i in 0..shells {
                let t = 0.15 + i as f32 * 0.7 * r / shells as f32 + rng.f32() * 0.03;
                scrape(b, rng, t, 0.8, jitter(1600.0, 0.1), 0.05);
                click(b, rng, t + 0.04, 0.6, jitter(2200.0, 0.1));
            }
            let t = 0.85 * r;
            click(b, rng, t, 0.6, 3000.0);
            scrape(b, rng, t + 0.01, 1.2, 1500.0, 0.08);
            click(b, rng, t + 0.12, 1.0, 2500.0);
        } else {
            click(b, rng, 0.06, 0.8, 3200.0);
            scrape(b, rng, 0.09, 1.0, 1400.0, 0.12);
            scrape(b, rng, 0.45 * r - 0.1, 0.8, 1200.0, 0.1);
            click(b, rng, 0.45 * r, 1.0, 2600.0);
            thump(b, 0.45 * r, 420.0, 250.0, 0.01, 0.6, 0.02);
            if kind == WeaponKind::Sniper {
                let t = 0.72 * r;
                click(b, rng, t, 0.7, 3400.0);
                scrape(b, rng, t + 0.06, 1.0, 1800.0, 0.09);
                scrape(b, rng, t + 0.2, 0.9, 2000.0, 0.08);
                click(b, rng, t + 0.29, 1.0, 2800.0);
            } else {
                let t = 0.8 * r;
                click(b, rng, t, 0.7, 3800.0);
                scrape(b, rng, t + 0.01, 0.8, 2500.0, 0.06);
                click(b, rng, t + 0.09, 1.0, 2900.0);
                thump(b, t + 0.09, 500.0, 300.0, 0.01, 0.5, 0.02);
            }
        }
        out.push((Sfx::Reload(kind), finish(buf, 0.8)));
    }

    for _ in 0..3 {
        let mut b = vec![0.0; idx(0.3)];
        thump(&mut b, 0.0, jitter(220.0, 0.1), 70.0, 0.01, 0.6, 0.03);
        let mut lp = Biquad::new(Pass::Low, jitter(700.0, 0.15), 0.8);
        noise(&mut b, rng, 0.0, 3.0, 0.0005, 0.025, |x| lp.run(x));
        let mut snap = Biquad::new(Pass::Band, jitter(2500.0, 0.15), 1.0);
        noise(&mut b, rng, 0.0, 2.0, 0.0, 0.006, |x| snap.run(x));
        let mut grit = Biquad::new(Pass::Band, jitter(3000.0, 0.2), 3.0);
        crackle(&mut b, rng, 0.01, jitter(0.14, 0.2), 350.0, 2.5, |x| grit.run(x));
        out.push((Sfx::Dirt, finish(b, 0.9)));
    }
    for _ in 0..3 {
        let mut b = vec![0.0; idx(0.55)];
        let mut hp = Biquad::new(Pass::High, 3000.0, 0.7);
        noise(&mut b, rng, 0.0, 1.0, 0.0, 0.002, |x| hp.run(x));
        let hi = jitter(4200.0, 0.12);
        let lo = jitter(1600.0, 0.12);
        let start = jitter(0.015, 0.3);
        // Two close pitches beat against each other: the metallic wobble of a spinning bullet.
        thump(&mut b, start, hi, lo, 0.2, 0.35, jitter(0.14, 0.2));
        thump(&mut b, start, hi * 1.035, lo * 1.035, 0.2, 0.25, 0.12);
        let mut grit = Biquad::new(Pass::Band, 2800.0, 3.0);
        crackle(&mut b, rng, 0.0, 0.06, 300.0, 1.5, |x| grit.run(x));
        out.push((Sfx::Ricochet, finish(b, 0.8)));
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
    for base in [100.0, 125.0, 145.0] {
        let mut b = vec![0.0; idx(0.85)];
        let (mut f1, mut f2, mut f3) = (
            Biquad::new(Pass::Band, jitter(650.0, 0.1), 5.0),
            Biquad::new(Pass::Band, jitter(1100.0, 0.1), 6.0),
            Biquad::new(Pass::Band, 2400.0, 8.0),
        );
        let dur = jitter(0.2, 0.15);
        let (mut phase, release) = (0.0f32, decay_factor(0.03));
        let mut tail = 1.0;
        for (j, x) in b.iter_mut().take(idx(dur + 0.15)).enumerate() {
            let t = j as f32 / SR;
            phase = (phase + base * (1.0 - 0.2 * t / dur) * (1.0 + 0.03 * (rng.f32() - 0.5)) / SR).fract();
            let src = 2.0 * phase - 1.0 + 0.3 * (rng.f32() * 2.0 - 1.0);
            if t > dur {
                tail *= release;
            }
            let env = (t / 0.02).min(1.0) * tail;
            *x += (f1.run(src) + 0.6 * f2.run(src) + 0.25 * f3.run(src)) * env * 4.0;
        }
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
    for _ in 0..3 {
        let mut b = vec![0.0; idx(0.4)];
        thump(&mut b, 0.0, jitter(100.0, 0.1), 42.0, 0.02, 1.0, 0.08);
        let mut lp = Biquad::new(Pass::Low, jitter(350.0, 0.15), 0.8);
        noise(&mut b, rng, 0.0, 4.0, 0.002, 0.05, |x| lp.run(x));
        let mut gravel = Biquad::new(Pass::Band, jitter(2800.0, 0.15), 2.0);
        crackle(&mut b, rng, 0.0, 0.1, 600.0, 3.0, |x| gravel.run(x));
        let mut gear = Biquad::new(Pass::Band, 4000.0, 5.0);
        crackle(&mut b, rng, 0.02, 0.15, 200.0, 2.5, |x| gear.run(x));
        let mut b = finish(b, 1.0);
        drive(&mut b, 1.5);
        out.push((Sfx::Land, finish(b, 0.9)));
    }
    for _ in 0..3 {
        let mut b = vec![0.0; idx(0.34)];
        let mut hiss = Biquad::new(Pass::Band, jitter(2600.0, 0.1), 0.6);
        let mut air = Biquad::new(Pass::High, 5000.0, 0.7);
        let mut rumble = Biquad::new(Pass::Low, jitter(160.0, 0.15), 0.9);
        let mut flutter = Biquad::new(Pass::Low, 35.0, 0.7);
        let release = decay_factor(0.04);
        let mut tail = 1.0;
        for (j, x) in b.iter_mut().enumerate() {
            let t = j as f32 / SR;
            if t > 0.2 {
                tail *= release;
            }
            let env = (t / 0.02).min(1.0) * tail * (1.0 + 10.0 * flutter.run(rng.f32() * 2.0 - 1.0));
            let w = rng.f32() * 2.0 - 1.0;
            *x = (hiss.run(w) + 0.3 * air.run(w) + 3.0 * rumble.run(rng.f32() * 2.0 - 1.0)) * env;
        }
        out.push((Sfx::Jet, finish(b, 0.8)));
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

/// Weapons without their own recording borrow the closest one.
fn shot_sound(kind: WeaponKind) -> WeaponKind {
    match kind {
        WeaponKind::Lmg | WeaponKind::Dmr => WeaponKind::Rifle,
        WeaponKind::Pistol | WeaponKind::Revolver | WeaponKind::MachinePistol => WeaponKind::Smg,
        WeaponKind::SawnOff | WeaponKind::GrenadeLauncher | WeaponKind::Mortar => WeaponKind::Shotgun,
        WeaponKind::Rocket => WeaponKind::Sniper,
        k => k,
    }
}

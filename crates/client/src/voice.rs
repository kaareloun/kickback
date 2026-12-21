use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use bevy::{
    audio::{ChannelCount, Decodable, SampleRate, Source},
    prelude::*,
};

/// A sound as the ear gets it: dulled by distance and walls, and coloured by the place it was made in.
#[derive(Asset, TypePath, Clone)]
pub struct Heard {
    pub source: AudioSource,
    pub space: Space,
}

#[derive(Clone, Copy)]
pub struct Space {
    /// Seconds until the sound arrives. A far blast is seen first and heard later.
    pub delay: f32,
    /// Highest pitch that comes through, in Hz.
    pub cutoff: f32,
    /// Slap off the walls of a room, 0..1.
    pub room: f32,
    /// Echo rolling off the hills, 0..1.
    pub hills: f32,
    /// Your own ears make it, so deafness does not dull it.
    pub inner: bool,
    /// Starts over when it ends. Bevy's own loop keeps a copy of the first pass, volume and all.
    pub looped: bool,
}

impl Space {
    pub const CLEAR: Space = Space { delay: 0.0, cutoff: 20000.0, room: 0.0, hills: 0.0, inner: true, looped: false };
}

/// The ears right now, read by every playing sound. The audio thread reads it, so it is not a resource.
pub struct Ears {
    volume: AtomicU32,
    /// 1 is stone deaf after a close blast.
    deaf: AtomicU32,
}

pub static EARS: Ears = Ears { volume: AtomicU32::new(0x3f80_0000), deaf: AtomicU32::new(0) };

impl Ears {
    pub fn set(&self, volume: f32, deaf: f32) {
        self.volume.store(volume.to_bits(), Relaxed);
        self.deaf.store(deaf.to_bits(), Relaxed);
    }
}

/// Echo taps: (seconds, gain).
const ROOM: [(f32, f32); 6] = [(0.011, 0.5), (0.019, 0.42), (0.031, 0.36), (0.043, 0.28), (0.059, 0.22), (0.083, 0.18)];
const HILLS: [(f32, f32); 5] = [(0.13, 0.3), (0.21, 0.26), (0.34, 0.24), (0.5, 0.18), (0.71, 0.13)];
/// The echo keeps sounding this long after the sound itself ends.
const TAIL: f32 = 1.6;

pub struct Filtered {
    source: AudioSource,
    inner: <AudioSource as Decodable>::Decoder,
    space: Space,
    channels: usize,
    rate: f32,
    /// Counts samples of all channels.
    at: usize,
    wait: usize,
    tail: usize,
    /// Two low-pass poles per channel, then one for the echo.
    low: [[f32; 3]; 2],
    /// Ring of the last second, a power of two long.
    past: Vec<f32>,
    /// Echo taps: (samples back, gain).
    taps: Vec<(usize, f32)>,
    volume: f32,
    k: f32,
}

impl Decodable for Heard {
    type Decoder = Filtered;

    fn decoder(&self) -> Filtered {
        let inner = self.source.decoder();
        let (channels, rate) = (inner.channels().get() as usize, inner.sample_rate().get() as f32);
        let echo = self.space.room > 0.0 || self.space.hills > 0.0;
        let per_second = rate as usize * channels;
        let tap = |t: f32| (t * rate) as usize * channels;
        let taps = ROOM.iter().map(|&(t, g)| (tap(t), g * self.space.room)).chain(HILLS.iter().map(|&(t, g)| (tap(t), g * self.space.hills)));
        Filtered {
            source: self.source.clone(),
            inner,
            space: self.space,
            channels,
            rate,
            at: 0,
            wait: (self.space.delay * rate) as usize * channels,
            tail: if echo { (TAIL * per_second as f32) as usize } else { 0 },
            low: [[0.0; 3]; 2],
            past: vec![0.0; if echo { per_second.next_power_of_two() } else { 0 }],
            taps: taps.filter(|t| t.1 > 0.0).collect(),
            volume: 0.0,
            k: 1.0,
        }
    }
}

impl Iterator for Filtered {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.wait > 0 {
            self.wait -= 1;
            return Some(0.0);
        }
        if self.at % 256 == 0 {
            self.volume = f32::from_bits(EARS.volume.load(Relaxed));
            let deaf = if self.space.inner { 0.0 } else { f32::from_bits(EARS.deaf.load(Relaxed)) };
            self.volume *= 1.0 - 0.45 * deaf;
            let cutoff = self.space.cutoff.min(20000.0 * 0.025f32.powf(deaf));
            self.k = 1.0 - (-std::f32::consts::TAU * cutoff / self.rate).exp();
        }
        let mut x = self.inner.next();
        if x.is_none() && self.space.looped {
            self.inner = self.source.decoder();
            x = self.inner.next();
        }
        let x = match x {
            Some(x) => x,
            None if self.tail > 0 => {
                self.tail -= 1;
                0.0
            }
            None => return None,
        };
        let low = &mut self.low[self.at % self.channels % 2];
        low[0] += (x - low[0]) * self.k;
        low[1] += (low[0] - low[1]) * self.k;
        let mut out = low[1];
        if !self.past.is_empty() {
            let mask = self.past.len() - 1;
            let echo: f32 = self.taps.iter().map(|&(back, g)| self.past[self.at.wrapping_sub(back) & mask] * g).sum();
            // Air and earth swallow the high notes first.
            low[2] += (echo - low[2]) * if self.space.room > self.space.hills { 0.45 } else { 0.13 };
            self.past[self.at & mask] = out + low[2] * 0.55;
            // The last of the echo fades, so it never ends in a click.
            out += low[2] * (self.tail as f32 / (0.4 * self.rate * self.channels as f32)).min(1.0);
        }
        self.at += 1;
        Some(out * self.volume)
    }
}

impl Source for Filtered {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<std::time::Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echoes_die_out_and_loops_go_on() {
        let source = AudioSource { bytes: include_bytes!("../sounds/crow_0.ogg").as_slice().into() };
        let dry = source.decoder().count();
        // The loudest rooms and hills in the game.
        for (room, hills) in [(0.7, 0.0), (0.35, 0.8)] {
            let space = Space { room, hills, inner: false, ..Space::CLEAR };
            let wet: Vec<f32> = Heard { source: source.clone(), space }.decoder().collect();
            assert!(wet.len() > dry && wet.iter().all(|x| x.abs() < 3.0));
            assert!(wet[wet.len() - 500..].iter().all(|x| x.abs() < 0.02), "the echo is still loud when it is cut off");
        }

        let looped = Heard { source, space: Space { looped: true, ..Space::CLEAR } };
        assert_eq!(looped.decoder().take(dry * 3).count(), dry * 3);
    }
}

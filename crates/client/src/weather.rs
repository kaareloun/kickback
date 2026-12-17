use bevy::prelude::*;
use kickback_sim::TICK_HZ;

use crate::Sim;

/// Seconds one kind of weather lasts.
const SPELL: f32 = 150.0;
/// Seconds it takes to turn into the next kind.
const CHANGE: f32 = 30.0;
/// Lightning may strike in each slot this long.
const BOLT_SLOT: f32 = 0.5;

/// The weather now, all values 0..1. It follows the server clock, so every player sees the same sky.
#[derive(Resource, Default, Clone, Copy, PartialEq, Debug)]
pub struct Weather {
    pub rain: f32,
    pub fog: f32,
    /// Dark clouds over the sun.
    pub gloom: f32,
    pub wind: f32,
    /// How often lightning strikes.
    pub storm: f32,
    /// Lightning on screen now.
    pub flash: f32,
    /// The slot number of the latest bolt, so audio plays each thunder once.
    pub bolt: u64,
    /// World x of the latest bolt.
    pub bolt_x: f32,
}

impl Weather {
    /// Share of the normal sight range left in fog and rain.
    pub fn visibility(&self) -> f32 {
        1.0 - 0.45 * self.fog - 0.15 * self.rain
    }

    fn lerp(self, o: Weather, k: f32) -> Weather {
        let mix = |a: f32, b: f32| a + (b - a) * k;
        Weather { rain: mix(self.rain, o.rain), fog: mix(self.fog, o.fog), gloom: mix(self.gloom, o.gloom), wind: mix(self.wind, o.wind), storm: mix(self.storm, o.storm), ..self }
    }
}

const fn kind(rain: f32, fog: f32, gloom: f32, wind: f32, storm: f32) -> Weather {
    Weather { rain, fog, gloom, wind, storm, flash: 0.0, bolt: 0, bolt_x: 0.0 }
}

/// Clear sky comes up most often.
const KINDS: [Weather; 8] = [
    kind(0.0, 0.0, 0.0, 0.2, 0.0),
    kind(0.0, 0.0, 0.0, 0.3, 0.0),
    kind(0.0, 0.1, 0.5, 0.4, 0.0),
    kind(0.6, 0.1, 0.6, 0.5, 0.0),
    kind(0.35, 0.0, 0.4, 0.3, 0.0),
    kind(1.0, 0.2, 1.0, 1.0, 1.0),
    kind(0.0, 1.0, 0.3, 0.05, 0.0),
    kind(0.15, 0.7, 0.5, 0.1, 0.0),
];

fn hash(n: u64) -> u64 {
    let mut x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    x ^= x >> 31;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^ (x >> 29)
}

fn unit(n: u64) -> f32 {
    (hash(n) >> 40) as f32 / (1u64 << 24) as f32
}

fn spell(i: u64) -> Weather {
    KINDS[(hash(i) % KINDS.len() as u64) as usize]
}

/// The weather at `t` seconds of server time over a map this wide.
pub fn at(t: f32, width: f32) -> Weather {
    let i = (t / SPELL) as u64;
    let into = t - i as f32 * SPELL;
    let k = ((into - (SPELL - CHANGE)) / CHANGE).clamp(0.0, 1.0);
    let mut w = spell(i).lerp(spell(i + 1), k * k * (3.0 - 2.0 * k));
    // The newest of the last few slots that had a bolt.
    let slot = (t / BOLT_SLOT) as u64;
    if let Some(s) = (slot.saturating_sub(6)..=slot).rev().find(|&s| unit(s) < 0.06 * w.storm) {
        let age = t - s as f32 * BOLT_SLOT;
        // Two quick flickers, then it fades.
        w.flash = (-age * 6.0).exp() * if (0.08..0.16).contains(&age) { 0.3 } else { 1.0 };
        w.bolt = s;
        w.bolt_x = unit(s ^ 0xABCD) * width;
    }
    w
}

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Weather>().add_systems(PreUpdate, update);
    }
}

fn update(sim: Res<Sim>, mut weather: ResMut<Weather>) {
    weather.set_if_neq(at(sim.0.tick as f32 / TICK_HZ as f32, sim.0.map.width));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_changes_slowly_and_storms_bring_lightning() {
        let mut bolts = 0;
        let mut last = at(0.0, 1000.0);
        let mut t = 0.0;
        while t < 40.0 * SPELL {
            let w = at(t, 1000.0);
            assert!((w.rain - last.rain).abs() < 0.05 && (w.fog - last.fog).abs() < 0.05, "a jump at {t}");
            bolts += (w.flash > 0.9 && w.storm > 0.5) as u32;
            last = w;
            t += 0.25;
        }
        assert!(bolts > 0, "no lightning in 40 spells");
    }
}

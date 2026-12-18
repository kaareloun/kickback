//! The weather. It follows the server clock, so every player sees the same sky and the same rain fills the ditches.
//! Each biome has its own kinds of weather and changes on its own, and the weather blends where the biomes do.

use crate::biome::{self, Biome};
use crate::map::Map;

/// Seconds one kind of weather lasts.
const SPELL: f32 = 150.0;
/// Seconds it takes to turn into the next kind.
const CHANGE: f32 = 30.0;
/// Lightning may strike in each slot this long.
const BOLT_SLOT: f32 = 0.5;
/// A bolt this far away lights the sky a third as much.
const FLASH_REACH: f32 = 3000.0;

/// The weather now, all values 0..1. It follows the server clock, so every player sees the same sky.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct Weather {
    pub rain: f32,
    pub snow: f32,
    /// Dust blown along the ground.
    pub dust: f32,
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
    /// Share of the normal sight range left in fog, rain, snow and dust.
    pub fn visibility(&self) -> f32 {
        1.0 - 0.45 * self.fog - 0.15 * self.rain - 0.15 * self.snow - 0.25 * self.dust
    }

    /// The weathers mixed by their shares, without lightning.
    fn mix<const N: usize>(parts: [(Weather, f32); N]) -> Weather {
        let sum = |f: fn(&Weather) -> f32| parts.iter().map(|(w, k)| f(w) * k).sum::<f32>();
        Weather {
            rain: sum(|w| w.rain),
            snow: sum(|w| w.snow),
            dust: sum(|w| w.dust),
            fog: sum(|w| w.fog),
            gloom: sum(|w| w.gloom),
            wind: sum(|w| w.wind),
            storm: sum(|w| w.storm),
            ..Weather::default()
        }
    }
}

/// `fall` is rain here. `of` turns it into snow in winter and blown dust on the steppe.
const fn kind(fall: f32, fog: f32, gloom: f32, wind: f32, storm: f32) -> Weather {
    Weather { rain: fall, snow: 0.0, dust: 0.0, fog, gloom, wind, storm, flash: 0.0, bolt: 0, bolt_x: 0.0 }
}

/// The kinds of weather of each biome. Clear sky comes up most often, so rain does not set in for long.
/// Kept mild: thick fog and dark storms were hard on the eyes.
const AUTUMN: [Weather; 8] = [
    kind(0.0, 0.0, 0.0, 0.2, 0.0),
    kind(0.0, 0.0, 0.0, 0.3, 0.0),
    kind(0.0, 0.05, 0.3, 0.4, 0.0),
    kind(0.45, 0.05, 0.35, 0.5, 0.0),
    kind(0.0, 0.0, 0.2, 0.6, 0.0),
    kind(0.7, 0.1, 0.55, 0.8, 1.0),
    kind(0.0, 0.35, 0.2, 0.05, 0.0),
    kind(0.15, 0.25, 0.3, 0.1, 0.0),
];
const WINTER: [Weather; 6] = [
    kind(0.0, 0.0, 0.05, 0.2, 0.0),
    kind(0.0, 0.1, 0.3, 0.3, 0.0),
    kind(0.4, 0.1, 0.3, 0.2, 0.0),
    kind(0.8, 0.25, 0.45, 0.9, 0.0),
    kind(0.2, 0.3, 0.2, 0.05, 0.0),
    kind(0.0, 0.0, 0.0, 0.1, 0.0),
];
/// Dry storms: lightning without rain.
const STEPPE: [Weather; 6] = [
    kind(0.0, 0.0, 0.0, 0.3, 0.0),
    kind(0.0, 0.0, 0.0, 0.5, 0.0),
    kind(0.0, 0.1, 0.0, 0.1, 0.0),
    kind(0.45, 0.05, 0.15, 0.8, 0.0),
    kind(0.8, 0.1, 0.3, 1.0, 0.0),
    kind(0.0, 0.0, 0.45, 0.7, 0.8),
];
/// Fog hangs over the marsh more often than not.
const MARSH: [Weather; 7] = [
    kind(0.0, 0.4, 0.15, 0.05, 0.0),
    kind(0.2, 0.3, 0.3, 0.1, 0.0),
    kind(0.0, 0.1, 0.05, 0.2, 0.0),
    kind(0.5, 0.1, 0.4, 0.5, 0.0),
    kind(0.7, 0.15, 0.55, 0.8, 1.0),
    kind(0.0, 0.2, 0.3, 0.3, 0.0),
    kind(0.0, 0.05, 0.0, 0.2, 0.0),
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

fn spell(b: Biome, i: u64) -> Weather {
    let kinds: &[Weather] = match b {
        Biome::Autumn => &AUTUMN,
        Biome::Winter => &WINTER,
        Biome::Steppe => &STEPPE,
        Biome::Marsh => &MARSH,
    };
    kinds[(hash(i ^ ((b as u64) << 48)) % kinds.len() as u64) as usize]
}

/// The weather of one biome at `t` seconds of server time, without lightning.
pub fn of(b: Biome, t: f32) -> Weather {
    let i = (t / SPELL) as u64;
    let into = t - i as f32 * SPELL;
    let k = ((into - (SPELL - CHANGE)) / CHANGE).clamp(0.0, 1.0);
    let k = k * k * (3.0 - 2.0 * k);
    let mut w = Weather::mix([(spell(b, i), 1.0 - k), (spell(b, i + 1), k)]);
    match b {
        Biome::Winter => (w.snow, w.rain) = (w.rain, 0.0),
        Biome::Steppe => (w.dust, w.rain) = (w.rain, 0.0),
        Biome::Autumn | Biome::Marsh => {}
    }
    w
}

/// The weather at `x` on `map` at `t` seconds of server time: the biomes there blended, and the latest lightning.
pub fn at(map: &Map, t: f32, x: f32) -> Weather {
    let bands = biome::bands(map).map(|b| of(b, t));
    let here = |x: f32| {
        let k = biome::band_weights(map, x);
        Weather::mix([(bands[0], k[0]), (bands[1], k[1]), (bands[2], k[2])])
    };
    let mut w = here(x);
    // The newest of the last few slots that had a bolt. Bolts strike only where a storm is.
    let slot = (t / BOLT_SLOT) as u64;
    let bolt_x = |s: u64| unit(s ^ 0xABCD) * map.width;
    if let Some(s) = (slot.saturating_sub(6)..=slot).rev().find(|&s| unit(s) < 0.06 * here(bolt_x(s)).storm) {
        let age = t - s as f32 * BOLT_SLOT;
        w.bolt = s;
        w.bolt_x = bolt_x(s);
        // Two quick flickers, then it fades.
        let flicker = if (0.08..0.16).contains(&age) { 0.3 } else { 1.0 };
        w.flash = (-age * 6.0).exp() * flicker * (-(x - w.bolt_x).abs() / FLASH_REACH).exp();
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_changes_slowly_and_storms_bring_lightning() {
        let map = Map::generate(3);
        let mut bolts = 0;
        for x in [500.0, 3600.0, 7200.0] {
            let mut last = at(&map, 0.0, x);
            let mut t = 0.0;
            while t < 40.0 * SPELL {
                let w = at(&map, t, x);
                assert!((w.rain - last.rain).abs() < 0.05 && (w.fog - last.fog).abs() < 0.05, "a jump at {t}");
                bolts += (w.flash > 0.9 && w.storm > 0.5) as u32;
                last = w;
                t += 0.25;
            }
        }
        assert!(bolts > 0, "no lightning in 40 spells");
    }

    #[test]
    fn snow_falls_in_winter_dust_blows_on_the_steppe_and_rain_comes_now_and_then() {
        let spells = |b: Biome, f: fn(&Weather) -> f32| (0..200).filter(|&i| f(&of(b, i as f32 * SPELL)) > 0.05).count();
        assert_eq!(spells(Biome::Winter, |w| w.rain + w.dust), 0);
        assert_eq!(spells(Biome::Steppe, |w| w.rain + w.snow), 0);
        assert!(spells(Biome::Winter, |w| w.snow) > 40);
        assert!(spells(Biome::Steppe, |w| w.dust) > 30);
        for b in [Biome::Autumn, Biome::Marsh] {
            let rainy = spells(b, |w| w.rain);
            assert!(rainy > 20 && rainy < 100, "{b:?} rains in {rainy} of 200 spells");
        }
    }
}

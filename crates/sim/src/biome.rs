//! Biomes. A map has three bands from each end to its centre, mirrored like the rest of the map, so both sides
//! fight in the same land. Each band has its own look and its own weather, and two bands blend over a wide strip.

use crate::map::Map;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Biome {
    Autumn,
    Winter,
    Steppe,
    Marsh,
}

/// Every biome, in the order of the shares that `weights` returns.
pub const ALL: [Biome; 4] = [Biome::Autumn, Biome::Winter, Biome::Steppe, Biome::Marsh];
/// Distance from the nearer map end where the end band turns into the middle band, and where that turns into the
/// centre band.
pub const MIDDLE_FROM: f32 = 2400.0;
pub const CENTRE_FROM: f32 = 5200.0;
/// Width of the strip over which two bands blend.
pub const BLEND: f32 = 1600.0;

/// The biomes of a map's bands: at both ends, between, and at the centre.
pub fn bands(map: &Map) -> [Biome; 3] {
    if let Some(bands) = crate::place::Place::of(map.seed).plan().bands {
        return bands;
    }
    let mut all = ALL;
    fastrand::Rng::with_seed(map.seed ^ 0xB10E).shuffle(&mut all);
    [all[0], all[1], all[2]]
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let k = ((x - a) / (b - a)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// How much of each band is at `x`. The shares add up to 1.
pub fn band_weights(map: &Map, x: f32) -> [f32; 3] {
    let d = x.min(map.width - x);
    let middle = smoothstep(MIDDLE_FROM - BLEND * 0.5, MIDDLE_FROM + BLEND * 0.5, d);
    let centre = smoothstep(CENTRE_FROM - BLEND * 0.5, CENTRE_FROM + BLEND * 0.5, d);
    [(1.0 - middle) * (1.0 - centre), middle * (1.0 - centre), centre]
}

/// How much of each biome is at `x`, in the order of `ALL`. The shares add up to 1.
pub fn weights(map: &Map, x: f32) -> [f32; 4] {
    let mut out = [0.0; 4];
    for (b, w) in bands(map).into_iter().zip(band_weights(map, x)) {
        out[b as usize] += w;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biomes_blend_smoothly_and_mirror() {
        let map = Map::generate(5);
        let mut last = weights(&map, 0.0);
        let mut x = 0.0;
        while x <= map.width {
            let w = weights(&map, x);
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5, "shares add up at {x}");
            assert_eq!(w, weights(&map, map.width - x), "mirrored at {x}");
            assert!(w.iter().zip(last).all(|(a, b)| (a - b).abs() < 0.03), "no hard edge at {x}");
            last = w;
            x += 20.0;
        }
        let [end, _, centre] = bands(&map);
        assert_eq!(weights(&map, 100.0)[end as usize], 1.0);
        assert_eq!(weights(&map, map.width * 0.5)[centre as usize], 1.0);
    }
}

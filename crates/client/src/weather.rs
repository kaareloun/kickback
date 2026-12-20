use bevy::prelude::*;
use kickback_sim::{TICK_HZ, biome, weather};

use crate::{Sim, camera::MainCamera};

/// The weather where the camera is. See `kickback_sim::weather`.
#[derive(Resource, Default, Deref, PartialEq)]
pub struct Weather(pub weather::Weather);

/// The map's biomes and the weather of each, so shaders can blend them per pixel like `kickback_sim::biome`.
/// 0..3: the share of each biome (autumn, winter, steppe, marsh) in the end, middle and centre bands.
/// 3: where the middle and the centre bands start, the blend width and the map width.
/// 4: what falls in each biome now: rain, snow, dust, rain. 5: the fog in each biome.
#[derive(Resource, Default, Deref, PartialEq)]
pub struct Biomes(pub [Vec4; 6]);

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Weather>().init_resource::<Biomes>().init_resource::<Daylight>().add_systems(PreUpdate, (update, time_of_day));
    }
}

/// The time of day this round, eased: day 1 is noon, night 1 is darkest. Both 0 is dusk.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub struct Daylight {
    pub day: f32,
    pub night: f32,
}

// Each round plays at another time of day: night, dusk, dawn, then day. Three of four rounds are dark.
fn time_of_day(sim: Res<Sim>, time: Res<Time>, mut light: ResMut<Daylight>, mut eased: Local<Option<Daylight>>) {
    let round = (sim.0.score[0] + sim.0.score[1]) as usize;
    let (day, night) = [(0.0, 0.62), (0.0, 0.0), (0.0, 0.28), (1.0, 0.0)][round % 4];
    let now = eased.get_or_insert(Daylight { day, night });
    now.day.smooth_nudge(&day, 0.8, time.delta_secs());
    now.night.smooth_nudge(&night, 0.8, time.delta_secs());
    // Skips tiny steps, so the backdrop materials are not rewritten every frame.
    if (now.day - light.day).abs() > 2e-3 || (now.night - light.night).abs() > 2e-3 {
        *light = *now;
    }
}

fn update(sim: Res<Sim>, camera: Query<&Transform, With<MainCamera>>, mut now: ResMut<Weather>, mut biomes: ResMut<Biomes>) {
    let map = &sim.0.map;
    let t = sim.0.tick as f32 / TICK_HZ as f32;
    let x = camera.iter().next().map_or(map.width * 0.5, |tf| tf.translation.x);
    now.set_if_neq(Weather(weather::at(map, t, x)));
    let share = |b: biome::Biome| Vec4::from_array(std::array::from_fn(|k| (biome::ALL[k] == b) as u8 as f32));
    let [end, middle, centre] = biome::bands(map).map(share);
    let each = biome::ALL.map(|b| weather::of(b, t));
    biomes.set_if_neq(Biomes([
        end,
        middle,
        centre,
        Vec4::new(biome::MIDDLE_FROM, biome::CENTRE_FROM, biome::BLEND, map.width),
        Vec4::new(each[0].rain, each[1].snow, each[2].dust, each[3].rain),
        Vec4::from_array(each.map(|w| w.fog)),
    ]));
}

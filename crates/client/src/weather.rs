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

/// How hard it blows at `x` now, about 0.1 to 1.4. Gusts roll over the field with the wind, to the right.
pub fn gust(wind: f32, x: f32, t: f32) -> f32 {
    let roll = (t * 0.9 - x * 0.0021).sin() * 0.5 + (t * 2.3 - x * 0.0047 + 1.3).sin() * 0.3 + (t * 0.31 - x * 0.0008 + 4.0).sin() * 0.4;
    0.12 + (0.15 + wind) * (0.75 + 0.45 * roll)
}

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Weather>().init_resource::<Biomes>().init_resource::<Daylight>().init_resource::<FarShell>().add_systems(PreUpdate, (update, time_of_day, far_war));
    }
}

/// How dark the night round is. The shaders divide `Daylight::night` by it.
const DARKEST: f32 = 0.62;

/// The time of day this round, eased: day 1 is noon, night `DARKEST` is midnight, dawn 1 is sunrise. All 0 is dusk.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub struct Daylight {
    pub day: f32,
    pub night: f32,
    pub dawn: f32,
}

impl Daylight {
    fn mix(self, dusk: Vec3, day: Vec3, night: Vec3, dawn: Vec3) -> Vec3 {
        dusk + (day - dusk) * self.day + (night - dusk) * (self.night / DARKEST).min(1.0) + (dawn - dusk) * self.dawn
    }

    /// The light of the low sun, or of the moon. The rim on soldiers, ground and window sills takes it.
    pub fn sun(self) -> Vec3 {
        self.mix(vec3(1.25, 0.62, 0.3), vec3(1.45, 1.35, 1.15), vec3(0.48, 0.63, 0.95), vec3(1.35, 0.72, 0.62))
    }

    /// The light of the open sky on the side away from the sun.
    pub fn sky(self) -> Vec3 {
        self.mix(vec3(0.2, 0.22, 0.3), vec3(0.4, 0.5, 0.68), vec3(0.1, 0.135, 0.21), vec3(0.3, 0.27, 0.42))
    }
}

// Each round plays at another time of day: night, dusk, dawn, then day. Three of four rounds are dark.
fn time_of_day(sim: Res<Sim>, time: Res<Time>, mut light: ResMut<Daylight>, mut eased: Local<Option<Daylight>>) {
    let round = (sim.0.score[0] + sim.0.score[1]) as usize;
    let (day, night, dawn) = [(0.0, DARKEST, 0.0), (0.0, 0.0, 0.0), (0.0, 0.0, 1.0), (1.0, 0.0, 0.0)][round % 4];
    let now = eased.get_or_insert(Daylight { day, night, dawn });
    now.day.smooth_nudge(&day, 0.8, time.delta_secs());
    now.night.smooth_nudge(&night, 0.8, time.delta_secs());
    now.dawn.smooth_nudge(&dawn, 0.8, time.delta_secs());
    // Skips tiny steps, so the backdrop materials are not rewritten every frame.
    if (now.day - light.day).abs() > 2e-3 || (now.night - light.night).abs() > 2e-3 || (now.dawn - light.dawn).abs() > 2e-3 {
        *light = *now;
    }
}

/// The last heavy shell that came down far behind the hills. The sky lights up at once, the boom comes later.
#[derive(Resource, Default)]
pub struct FarShell {
    /// Where it fell across the sky, -1 far left to 1 far right.
    pub side: f32,
    /// When, in `elapsed_secs_wrapped`.
    pub at: f32,
    /// 0..1
    pub power: f32,
}

/// Shells fall in salvos: a few close together, then a long wait.
fn far_war(time: Res<Time>, mut shell: ResMut<FarShell>, mut due: Local<(f32, u32)>) {
    let (next, left) = &mut *due;
    *next -= time.delta_secs();
    if *next > 0.0 {
        return;
    }
    let first = *left == 0;
    if first {
        *left = fastrand::u32(1..=5);
    }
    *left -= 1;
    *next = if *left == 0 { 6.0 + fastrand::f32() * 16.0 } else { 0.25 + fastrand::f32() * 1.1 };
    let side = if first { fastrand::f32() * 2.0 - 1.0 } else { (shell.side + (fastrand::f32() - 0.5) * 0.3).clamp(-1.0, 1.0) };
    *shell = FarShell { side, at: time.elapsed_secs_wrapped(), power: 0.45 + 0.55 * fastrand::f32() };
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

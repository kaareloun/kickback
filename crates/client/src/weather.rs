use bevy::prelude::*;
use kickback_sim::TICK_HZ;

use crate::Sim;

/// The weather now. See `kickback_sim::weather`.
#[derive(Resource, Default, Deref, PartialEq)]
pub struct Weather(pub kickback_sim::weather::Weather);

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Weather>().add_systems(PreUpdate, update);
    }
}

fn update(sim: Res<Sim>, mut weather: ResMut<Weather>) {
    weather.set_if_neq(Weather(kickback_sim::weather::at(sim.0.tick as f32 / TICK_HZ as f32, sim.0.map.width)));
}

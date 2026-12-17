use bevy::{
    prelude::*,
    window::{CursorOptions, PrimaryWindow},
};
use kickback_sim::Input;

use crate::{LocalPlayer, Sim, TickSet, camera::CursorWorld};

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SpawnChoice>()
            .add_systems(Startup, hide_cursor)
            .add_systems(FixedUpdate, send_input.in_set(TickSet::Input));
    }
}

/// The FOB the player wants to respawn at, 1 to 5, picked with the number keys while dead. 0 for the front one.
#[derive(Resource, Default)]
pub struct SpawnChoice(pub u8);

/// The HUD draws a crosshair instead.
fn hide_cursor(mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>) {
    cursor.visible = false;
}

fn send_input(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    cursor: Res<CursorWorld>,
    me: Res<LocalPlayer>,
    mut sim: ResMut<Sim>,
    mut choice: ResMut<SpawnChoice>,
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
    #[cfg(feature = "shop_ui")] shop: Res<crate::shop_ui::ShopOpen>,
    #[cfg(feature = "scoreboard")] board: Res<crate::scoreboard::ScoreboardOpen>,
) {
    #[cfg(feature = "menu")]
    if menu.0 {
        sim.0.set_input(me.0, Input { aim: cursor.0, ..default() });
        return;
    }
    #[allow(unused_mut)]
    let mut overlay = false;
    #[cfg(feature = "shop_ui")]
    {
        overlay |= shop.0;
    }
    #[cfg(feature = "scoreboard")]
    {
        overlay |= board.0;
    }
    let any = |codes: &[KeyCode]| keys.any_pressed(codes.iter().copied());
    let number = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5].iter().position(|&k| keys.pressed(k)).map_or(0, |i| i as u8 + 1);
    let dead = sim.0.soldier(me.0).is_some_and(|s| !s.alive);
    if dead && number != 0 {
        choice.0 = number;
    }
    let input = Input {
        move_x: keys.pressed(KeyCode::KeyD) as i8 - keys.pressed(KeyCode::KeyA) as i8,
        jump: keys.pressed(KeyCode::KeyW),
        jet: mouse.pressed(MouseButton::Right) && !overlay,
        crouch: any(&[KeyCode::KeyS, KeyCode::ControlLeft, KeyCode::ControlRight]),
        fire: mouse.pressed(MouseButton::Left) && !overlay,
        reload: keys.pressed(KeyCode::KeyR),
        prone: keys.pressed(KeyCode::KeyX),
        switch_weapon: keys.pressed(KeyCode::KeyQ),
        // The buy menu uses the number keys itself. While dead they pick the FOB to respawn at.
        select: if dead {
            choice.0
        } else if overlay {
            0
        } else {
            number
        },
        use_key: keys.pressed(KeyCode::KeyE),
        aim: cursor.0,
    };
    sim.0.set_input(me.0, input);
}

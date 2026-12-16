use bevy::{
    prelude::*,
    window::{CursorOptions, PrimaryWindow},
};
use kickback_sim::Input;

use crate::{LocalPlayer, Sim, TickSet, camera::CursorWorld};

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, hide_cursor)
            .add_systems(FixedUpdate, send_input.in_set(TickSet::Input));
    }
}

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
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
    #[cfg(feature = "shop_ui")] shop: Res<crate::shop_ui::ShopOpen>,
    #[cfg(feature = "shop_ui")] deploy: Res<crate::shop_ui::DeployPressed>,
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
    #[cfg(feature = "shop_ui")]
    let deploying = deploy.0;
    #[cfg(not(feature = "shop_ui"))]
    let deploying = false;
    let any = |codes: &[KeyCode]| keys.any_pressed(codes.iter().copied());
    let input = Input {
        move_x: keys.pressed(KeyCode::KeyD) as i8 - keys.pressed(KeyCode::KeyA) as i8,
        jump: keys.pressed(KeyCode::KeyW),
        jet: mouse.pressed(MouseButton::Right) && !overlay,
        crouch: any(&[KeyCode::KeyS, KeyCode::ControlLeft, KeyCode::ControlRight]),
        fire: mouse.pressed(MouseButton::Left) && !overlay,
        reload: keys.pressed(KeyCode::KeyR),
        prone: keys.pressed(KeyCode::KeyX),
        switch_weapon: keys.pressed(KeyCode::KeyQ),
        grenade: keys.pressed(KeyCode::Space),
        respawn: deploying || keys.pressed(KeyCode::Enter) || (mouse.pressed(MouseButton::Left) && !overlay),
        aim: cursor.0,
    };
    sim.0.set_input(me.0, input);
}

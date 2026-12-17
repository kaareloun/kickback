use bevy::{
    prelude::*,
    window::{CursorOptions, PrimaryWindow},
};
use kickback_sim::{Input, net::ClientMsg};

use crate::{
    LocalPlayer, Sim, TickSet,
    camera::{CursorWorld, FreeLook, ViewWidth},
    net_client::ToServer,
};

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SpawnChoice>()
            .add_systems(Startup, hide_cursor)
            .add_systems(FixedUpdate, send_input.in_set(TickSet::Input))
            .add_systems(Update, spectate);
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

/// Spectators fly the camera with A D W S, faster with Shift, and call artillery with a click.
fn spectate(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    time: Res<Time>,
    cursor: Res<CursorWorld>,
    me: Res<LocalPlayer>,
    sim: Res<Sim>,
    view: Res<ViewWidth>,
    mut free: ResMut<FreeLook>,
    mut out: MessageWriter<ToServer>,
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
) {
    let Some(spectator) = sim.0.spectator(me.0) else {
        free.0 = None;
        return;
    };
    let map = &sim.0.map;
    let at = free.0.get_or_insert_with(|| Vec2::new(map.width * 0.5, map.ground_height(map.width * 0.5) + 200.0));
    #[cfg(feature = "menu")]
    if menu.0 {
        return;
    }
    let axis = |plus: [KeyCode; 2], minus: [KeyCode; 2]| keys.any_pressed(plus) as i8 as f32 - keys.any_pressed(minus) as i8 as f32;
    let dir = Vec2::new(axis([KeyCode::KeyD, KeyCode::ArrowRight], [KeyCode::KeyA, KeyCode::ArrowLeft]), axis([KeyCode::KeyW, KeyCode::ArrowUp], [KeyCode::KeyS, KeyCode::ArrowDown]));
    let speed = view.0 * if keys.pressed(KeyCode::ShiftLeft) { 2.0 } else { 0.8 };
    *at += dir * speed * time.delta_secs();
    *at = at.clamp(Vec2::ZERO, Vec2::new(map.width, 4000.0));
    if mouse.just_pressed(MouseButton::Left) && spectator.strike_in <= 0.0 {
        out.write(ToServer(ClientMsg::Strike { x: cursor.0.x }));
    }
}

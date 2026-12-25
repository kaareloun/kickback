use bevy::{
    prelude::*,
    window::{CursorOptions, PrimaryWindow},
};
use kickback_sim::{
    Input, artillery,
    net::ClientMsg,
    rules::STRIKE_COST,
    squads::{self, Order, OrderKind},
};

use crate::{
    LocalPlayer, Sim, TickSet,
    camera::{CursorWorld, FreeLook, ViewWidth},
    net_client::{NetStatus, ToServer},
};

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, hide_cursor)
            .add_systems(FixedUpdate, send_input.in_set(TickSet::Input))
            .add_systems(Update, (spectate, call_strike, give_order));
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
    #[cfg(feature = "shop_ui")] shop_buttons: Query<&bevy::picking::hover::Hovered, With<crate::shop_ui::ShopButton>>,
    #[cfg(feature = "scoreboard")] board: Res<crate::scoreboard::ScoreboardOpen>,
) {
    #[cfg(feature = "menu")]
    if menu.0 {
        sim.0.set_input(me.0, Input { aim: cursor.0, ..default() });
        return;
    }
    // The flag panel takes the keys while it is open.
    if kickback_sim::rules::making(&sim.0, me.0) {
        sim.0.set_input(me.0, Input { aim: cursor.0, ..default() });
        return;
    }
    #[allow(unused_mut)]
    let mut overlay = false;
    #[cfg(feature = "shop_ui")]
    {
        // The loadout opens on death. A click that misses its buttons still respawns.
        let dead = sim.0.soldier(me.0).is_some_and(|s| !s.alive);
        overlay |= shop.0 && !(dead && !shop_buttons.iter().any(|h| h.get()));
    }
    #[cfg(feature = "scoreboard")]
    {
        overlay |= board.0;
    }
    let any = |codes: &[KeyCode]| keys.any_pressed(codes.iter().copied());
    let number = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5].iter().position(|&k| keys.pressed(k)).map_or(0, |i| i as u8 + 1);
    let input = Input {
        move_x: keys.pressed(KeyCode::KeyD) as i8 - keys.pressed(KeyCode::KeyA) as i8,
        jump: keys.pressed(KeyCode::KeyW),
        crouch: any(&[KeyCode::KeyS, KeyCode::ControlLeft, KeyCode::ControlRight]),
        fire: mouse.pressed(MouseButton::Left) && !overlay,
        reload: keys.pressed(KeyCode::KeyR),
        prone: keys.pressed(KeyCode::KeyX),
        sprint: any(&[KeyCode::ShiftLeft, KeyCode::ShiftRight]),
        aim_down: mouse.pressed(MouseButton::Right) && !overlay,
        switch_weapon: keys.pressed(KeyCode::KeyQ),
        // The buy menu uses the number keys itself.
        select: if overlay { 0 } else { number },
        use_key: keys.pressed(KeyCode::KeyE),
        // A tap shorter than a slow frame counts too.
        throw: (keys.pressed(KeyCode::Space) || keys.just_pressed(KeyCode::Space)) && !overlay,
        melee: keys.pressed(KeyCode::KeyV) && !overlay,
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

/// T calls an artillery strike at the cursor for spree points.
fn call_strike(
    keys: Res<ButtonInput<KeyCode>>,
    cursor: Res<CursorWorld>,
    me: Res<LocalPlayer>,
    mut sim: ResMut<Sim>,
    online: Option<Res<NetStatus>>,
    mut out: MessageWriter<ToServer>,
) {
    if !keys.just_pressed(KeyCode::KeyT) || !sim.0.soldier(me.0).is_some_and(|s| s.alive && s.spree >= STRIKE_COST) {
        return;
    }
    if online.is_some() {
        out.write(ToServer(ClientMsg::Strike { x: cursor.0.x }));
    } else {
        artillery::call(&mut sim.0, me.0, cursor.0.x);
    }
}

/// The keys of the squad orders.
pub const ORDER_KEYS: [(OrderKind, KeyCode, &str, &str); 3] =
    [(OrderKind::Follow, KeyCode::KeyZ, "Z", "FOLLOW"), (OrderKind::Hold, KeyCode::KeyC, "C", "HOLD"), (OrderKind::Attack, KeyCode::KeyG, "G", "ATTACK")];
/// The same order this close to the last one takes it back.
const SAME_PLACE: f32 = 160.0;

/// Z calls the squad along, C holds the place the player stands on, G sends it to the cursor.
fn give_order(
    keys: Res<ButtonInput<KeyCode>>,
    cursor: Res<CursorWorld>,
    me: Res<LocalPlayer>,
    mut sim: ResMut<Sim>,
    online: Option<Res<NetStatus>>,
    mut out: MessageWriter<ToServer>,
) {
    let Some(kind) = ORDER_KEYS.iter().find(|k| keys.just_pressed(k.1)).map(|k| k.0) else { return };
    let Some(s) = sim.0.soldier(me.0).filter(|s| s.alive) else { return };
    let Some(squad) = squads::squad_of(&sim.0, me.0).filter(|q| q.leader == me.0 && q.members.len() > 1) else { return };
    let at = if kind == OrderKind::Attack { cursor.0 } else { s.pos };
    let again = squad.order.is_some_and(|o| o.kind == kind && (kind == OrderKind::Follow || (o.at.x - at.x).abs() < SAME_PLACE));
    let order = (!again).then_some(Order { kind, at });
    if online.is_some() {
        out.write(ToServer(ClientMsg::Order(order)));
    } else {
        squads::give_order(&mut sim.0, me.0, order);
    }
}

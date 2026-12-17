use bevy::{
    prelude::*,
    text::LetterSpacing,
    ui::{BackgroundGradient, ColorStop, Gradient, RadialGradient, RadialGradientShape, UiPosition},
    window::PrimaryWindow,
};
use kickback_sim::{BombState, Event, GRENADE_LIMIT, GrenadeKind, HitZone, MAX_HEALTH, Team, rules};

use crate::{
    LocalPlayer, NearMiss, Sim, SimEvent,
    camera::MainCamera,
};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const TRACK: Color = Color::srgba(0.93, 0.92, 0.88, 0.16);
const RUST: Color = Color::srgb(0.86, 0.42, 0.3);
const SLATE: Color = Color::srgb(0.55, 0.66, 0.85);
const BLOOD: Color = Color::srgb(0.88, 0.16, 0.12);
const CASH: Color = Color::srgb(0.66, 0.78, 0.5);
const SHADOW: TextShadow = TextShadow { offset: Vec2::new(0.0, 1.5), color: Color::srgba(0.0, 0.0, 0.0, 0.75) };

const HURT_TIME: f32 = 0.6;
const HIT_TIME: f32 = 0.18;
const KILL_TIME: f32 = 0.4;
const POP_TIME: f32 = 1.2;
const FEED_LIFE: f32 = 5.0;
const FEED_FADE: f32 = 0.6;
const FEED_ROWS: usize = 5;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Flash>()
            .add_systems(Startup, setup)
            .add_systems(Update, ((read_events, (health, weapon, score, money, feed, crosshair, overlay, banner, objective)).chain(), hide_under_screens));
    }
}

/// Seconds left on each short HUD effect.
#[derive(Resource, Default)]
struct Flash {
    hurt: f32,
    /// Darkens the screen edges when bullets pass close.
    suppressed: f32,
    hit: f32,
    kill: f32,
    round_winner: Option<Team>,
}

#[derive(Component)]
struct HudRoot;
#[derive(Component)]
struct HealthText;
#[derive(Component)]
struct HealthFill;
#[derive(Component)]
struct FuelFill;
#[derive(Component)]
struct WeaponText;
#[derive(Component)]
struct AmmoText;
#[derive(Component)]
struct ReloadBar;
#[derive(Component)]
struct ReloadFill;
#[derive(Component)]
struct ScoreText(Team);

/// "T" or "CT" next to a team's score, and its colour bar. Teams swap sides at half time.
#[derive(Component)]
struct SideLabel(Team);

#[derive(Component)]
struct SideBar(Team);
#[derive(Component)]
struct MoneyText;
#[derive(Component)]
struct MoneyPop;
#[derive(Component)]
struct Feed;
/// Age in seconds.
#[derive(Component)]
struct FeedRow(f32);
/// Full colour of one part of a feed row, before the fade.
#[derive(Component)]
struct FeedPart(Color);
#[derive(Component)]
struct Crosshair;

/// Grenade windup under the crosshair. It fills while fire is held with a grenade out.
#[derive(Component)]
struct WindupBar;
/// Outward direction of one crosshair line.
#[derive(Component)]
struct CrossLine(Vec2);
#[derive(Component)]
struct HitMark;
#[derive(Component)]
struct Vignette;
#[derive(Component)]
struct DeathShade;
#[derive(Component)]
struct FlashWhite;
#[derive(Component)]
struct SlotsText;
#[derive(Component)]
struct RespawnText;
#[derive(Component)]
struct RespawnLabel;
#[derive(Component)]
struct RoundBanner;
#[derive(Component)]
struct RoundText;
#[derive(Component)]
struct RoundReason;
#[derive(Component)]
struct ClockText;
#[derive(Component)]
struct BuyHint;
#[derive(Component)]
struct ObjectiveText;
#[derive(Component)]
struct ObjectiveBar;
#[derive(Component)]
struct ObjectiveFill;

fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), TextFont::from_font_size(size), TextColor(color), SHADOW)
}

fn caps(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (text(value, size, color), LetterSpacing::Px(1.6))
}

fn bar(width: f32, height: f32) -> impl Bundle {
    (Node { width: px(width), height: px(height), ..default() }, BackgroundColor(TRACK))
}

fn fill(color: Color) -> impl Bundle {
    (Node { width: percent(100), height: percent(100), ..default() }, BackgroundColor(color))
}

/// Terrorists are warm, counter-terrorists blue, whichever team is on that side.
fn team_color(world: &kickback_sim::World, team: Team) -> Color {
    if team == world.attackers { RUST } else { SLATE }
}

fn side_name(world: &kickback_sim::World, team: Team) -> &'static str {
    if team == world.attackers { "T" } else { "CT" }
}

fn full_screen() -> Node {
    Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() }
}

fn setup(mut commands: Commands) {
    let root = commands.spawn((HudRoot, full_screen())).id();
    commands.spawn((ChildOf(root), Vignette, full_screen(), BackgroundGradient::default()));
    commands.spawn((ChildOf(root), FlashWhite, full_screen(), BackgroundColor(Color::NONE)));

    commands
        .spawn((
            ChildOf(root),
            DeathShade,
            Node {
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: px(6),
                ..full_screen()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.03, 0.25)),
            Visibility::Hidden,
        ))
        .with_children(|p| {
            p.spawn((RespawnLabel, caps("", 13.0, DIM)));
            p.spawn((RespawnText, text("", 40.0, INK)));
        });

    commands
        .spawn((
            ChildOf(root),
            RoundBanner,
            Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(6), top: percent(22), ..full_screen() },
            Visibility::Hidden,
        ))
        .with_children(|p| {
            p.spawn((RoundText, text("", 34.0, INK)));
            p.spawn((RoundReason, caps("", 13.0, DIM)));
        });

    commands
        .spawn((ChildOf(root), Node {
            position_type: PositionType::Absolute,
            left: px(36),
            bottom: px(32),
            flex_direction: FlexDirection::Column,
            row_gap: px(7),
            ..default()
        }))
        .with_children(|p| {
            p.spawn(Node { align_items: AlignItems::Baseline, column_gap: px(8), ..default() }).with_children(|p| {
                p.spawn((HealthText, text("100", 36.0, INK)));
                p.spawn(caps("HP", 12.0, DIM));
            });
            p.spawn(bar(220.0, 4.0)).with_child((HealthFill, fill(INK)));
            p.spawn(bar(220.0, 2.0)).with_child((FuelFill, fill(DIM)));
        });

    commands
        .spawn((ChildOf(root), Node {
            position_type: PositionType::Absolute,
            right: px(36),
            bottom: px(32),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexEnd,
            row_gap: px(7),
            ..default()
        }))
        .with_children(|p| {
            p.spawn((SlotsText, caps("", 11.0, DIM)));
            p.spawn((AmmoText, text("30", 36.0, INK))).with_child((
                TextSpan::new(" / 30"),
                TextFont::from_font_size(18.0),
                TextColor(DIM),
            ));
            p.spawn((WeaponText, caps("RIFLE", 12.0, DIM)));
            p.spawn((ReloadBar, bar(160.0, 2.0), Visibility::Hidden)).with_child((ReloadFill, fill(INK)));
        });

    commands
        .spawn((ChildOf(root), Node {
            position_type: PositionType::Absolute,
            top: px(22),
            width: percent(100),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            column_gap: px(14),
            ..default()
        }))
        .with_children(|p| {
            p.spawn((SideLabel(Team::Red), caps("", 13.0, RUST)));
            for team in [Team::Red, Team::Blue] {
                p.spawn(Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(3), ..default() })
                    .with_children(|p| {
                        p.spawn((ScoreText(team), text("0", 28.0, INK)));
                        p.spawn((SideBar(team), Node { width: px(22), height: px(2), ..default() }, BackgroundColor(RUST)));
                    });
                if team == Team::Red {
                    p.spawn(text(":", 22.0, DIM));
                }
            }
            p.spawn((SideLabel(Team::Blue), caps("", 13.0, SLATE)));
        });

    commands
        .spawn((ChildOf(root), Node { position_type: PositionType::Absolute, top: px(66), width: percent(100), justify_content: JustifyContent::Center, ..default() }))
        .with_child((ClockText, caps("", 15.0, INK)));

    commands
        .spawn((ChildOf(root), Node {
            position_type: PositionType::Absolute,
            bottom: px(120),
            width: percent(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(8),
            ..default()
        }))
        .with_children(|p| {
            p.spawn((ObjectiveText, caps("", 13.0, INK)));
            p.spawn((ObjectiveBar, bar(220.0, 4.0), Visibility::Hidden)).with_child((ObjectiveFill, fill(INK)));
        });

    commands
        .spawn((ChildOf(root), Node {
            position_type: PositionType::Absolute,
            left: px(36),
            top: px(24),
            align_items: AlignItems::Baseline,
            column_gap: px(10),
            ..default()
        }))
        .with_children(|p| {
            p.spawn((MoneyText, text("$ 0", 22.0, INK)));
            p.spawn((MoneyPop, text("", 16.0, CASH), Node { position_type: PositionType::Relative, ..default() }));
        });

    commands.spawn((ChildOf(root), BuyHint, Node { position_type: PositionType::Absolute, left: px(36), top: px(56), ..default() }, caps("", 11.0, CASH)));

    commands.spawn((
        ChildOf(root),
        Feed,
        Node {
            position_type: PositionType::Absolute,
            right: px(36),
            top: px(24),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexEnd,
            row_gap: px(6),
            ..default()
        },
    ));

    commands
        .spawn((ChildOf(root), Crosshair, Node { position_type: PositionType::Absolute, ..default() }, Visibility::Hidden))
        .with_children(|p| {
            p.spawn((
                WindupBar,
                Node { position_type: PositionType::Absolute, left: px(-20), top: px(22), width: px(0), height: px(3), ..default() },
                BackgroundColor(INK),
                Outline::new(px(1), px(0), Color::srgba(0.0, 0.0, 0.0, 0.45)),
            ));
            for dir in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y] {
                let size = if dir.x != 0.0 { (9.0, 2.0) } else { (2.0, 9.0) };
                p.spawn((
                    CrossLine(dir),
                    Node { position_type: PositionType::Absolute, width: px(size.0), height: px(size.1), ..default() },
                    BackgroundColor(INK),
                    Outline::new(px(1), px(0), Color::srgba(0.0, 0.0, 0.0, 0.45)),
                ));
            }
            for (x, y) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
                p.spawn((
                    HitMark,
                    Node {
                        position_type: PositionType::Absolute,
                        left: px(x * 11.0 - 1.0),
                        top: px(y * 11.0 - 5.0),
                        width: px(2),
                        height: px(10),
                        ..default()
                    },
                    UiTransform::from_rotation(Rot2::degrees(if x * y > 0.0 { -45.0 } else { 45.0 })),
                    BackgroundColor(Color::NONE),
                    Outline::new(px(1), px(0), Color::NONE),
                ));
            }
        });
}

fn read_events(
    mut commands: Commands,
    mut events: MessageReader<SimEvent>,
    mut near_misses: MessageReader<NearMiss>,
    mut flash: ResMut<Flash>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    feed: Single<Entity, With<Feed>>,
) {
    let dt = time.delta_secs();
    flash.hurt = (flash.hurt - dt).max(0.0);
    flash.suppressed = (flash.suppressed - dt * 0.8).max(0.0);
    for miss in near_misses.read() {
        flash.suppressed = (flash.suppressed + 0.25 * miss.closeness).min(1.0);
    }
    flash.hit = (flash.hit - dt).max(0.0);
    flash.kill = (flash.kill - dt).max(0.0);

    for SimEvent(event) in events.read() {
        match *event {
            Event::Hit { victim, .. } if victim == me.0 => flash.hurt = HURT_TIME,
            Event::Hit { attacker, .. } if attacker == me.0 => flash.hit = HIT_TIME,
            Event::RoundOver { winner } => flash.round_winner = Some(winner),
            Event::Killed { victim, killer, weapon, zone, .. } => {
                if killer == Some(me.0) && victim != me.0 {
                    flash.kill = KILL_TIME;
                }
                let name = |id| sim.0.soldier(id).map(|s| (s.name.clone(), team_color(&sim.0, s.team)));
                let Some((victim_name, victim_color)) = name(victim) else { continue };
                let killer = killer.and_then(name);
                let cause = weapon.map_or("BOUNDS".to_string(), |w| w.stats().name.to_uppercase());
                commands.entity(*feed).with_children(|p| {
                    p.spawn((FeedRow(0.0), Node { align_items: AlignItems::Center, column_gap: px(9), ..default() }))
                        .with_children(|p| {
                            if let Some((killer_name, killer_color)) = killer {
                                p.spawn((FeedPart(killer_color), text(killer_name, 15.0, killer_color)));
                            }
                            p.spawn((FeedPart(DIM), caps(cause, 11.0, DIM)));
                            if zone == Some(HitZone::Head) {
                                p.spawn((
                                    FeedPart(INK),
                                    Node { width: px(8), height: px(8), border: px(1).all(), border_radius: BorderRadius::MAX, ..default() },
                                    BorderColor::all(INK),
                                ));
                            }
                            p.spawn((FeedPart(victim_color), text(victim_name, 15.0, victim_color)));
                        });
                });
            }
            _ => {}
        }
    }
}

fn health(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    flash: Res<Flash>,
    mut number: Single<(&mut Text, &mut TextColor), With<HealthText>>,
    mut health: Single<(&mut Node, &mut BackgroundColor), With<HealthFill>>,
    mut fuel: Single<&mut Node, (With<FuelFill>, Without<HealthFill>)>,
) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    let hp = if s.alive { s.health.max(0.0) } else { 0.0 };
    let low = if hp < MAX_HEALTH * 0.3 { 0.6 } else { 0.0 };
    let color = INK.mix(&BLOOD, (flash.hurt / HURT_TIME).max(low));
    number.0.set_if_neq(Text::new(format!("{}", hp.ceil() as u32)));
    number.1.0 = color;
    health.0.width = percent(hp / MAX_HEALTH * 100.0);
    health.1.0 = color;
    fuel.width = percent(s.jet_fuel * 100.0);
}

fn weapon(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    mut writer: TextUiWriter,
    ammo: Single<Entity, With<AmmoText>>,
    name: Single<Entity, With<WeaponText>>,
    slots: Single<Entity, With<SlotsText>>,
    mut reload: Single<&mut Visibility, With<ReloadBar>>,
    mut reload_fill: Single<&mut Node, With<ReloadFill>>,
) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    let owned = GrenadeKind::ALL.into_iter().zip(s.grenades).filter(|&(_, n)| n > 0);
    let list: Vec<String> = owned.map(|(kind, n)| format!("{}  {} x{n}", kind as u8 + 3, short(kind))).collect();
    writer.text(*slots, 0).set_if_neq(list.join("     "));
    if let Some(kind) = s.holding {
        writer.text(*ammo, 0).set_if_neq(format!("{}", s.grenades[kind as usize]));
        writer.text(*ammo, 1).set_if_neq(format!(" / {GRENADE_LIMIT}"));
        writer.color(*ammo, 0).set_if_neq(TextColor(INK));
        writer.text(*name, 0).set_if_neq(kind.name().to_uppercase());
        reload.set_if_neq(Visibility::Hidden);
        return;
    }
    let held = s.held();
    let stats = held.kind.stats();
    let reloading = held.reload_left > 0.0;
    writer.text(*ammo, 0).set_if_neq(format!("{}", held.ammo));
    writer.text(*ammo, 1).set_if_neq(format!(" / {}", stats.mag));
    let empty = held.ammo == 0 || reloading;
    writer.color(*ammo, 0).set_if_neq(TextColor(if empty { DIM } else { INK }));
    let name_caps = stats.name.to_uppercase();
    let label = if reloading {
        format!("{name_caps}   RELOADING")
    } else if held.overheated {
        format!("{name_caps}   OVERHEATED")
    } else {
        name_caps
    };
    writer.text(*name, 0).set_if_neq(label);
    let hot = held.heat > 0.0;
    reload.set_if_neq(if reloading || hot { Visibility::Inherited } else { Visibility::Hidden });
    reload_fill.width = percent(100.0 * if reloading { 1.0 - held.reload_left / stats.reload } else { held.heat.min(1.0) });
}

fn score(
    sim: Res<Sim>,
    mut texts: Query<(&ScoreText, &mut Text), Without<SideLabel>>,
    mut labels: Query<(&SideLabel, &mut Text, &mut TextColor)>,
    mut bars: Query<(&SideBar, &mut BackgroundColor)>,
) {
    for (team, mut text) in &mut texts {
        text.set_if_neq(Text::new(sim.0.score[team.0.index()].to_string()));
    }
    for (side, mut text, mut color) in &mut labels {
        text.set_if_neq(Text::new(side_name(&sim.0, side.0)));
        color.set_if_neq(TextColor(team_color(&sim.0, side.0)));
    }
    for (side, mut bar) in &mut bars {
        bar.set_if_neq(BackgroundColor(team_color(&sim.0, side.0)));
    }
}

fn money(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    mut total: Single<&mut Text, (With<MoneyText>, Without<MoneyPop>)>,
    mut pop: Single<(&mut Text, &mut TextColor, &mut Node), With<MoneyPop>>,
    mut last: Local<Option<u32>>,
    mut pop_left: Local<f32>,
) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    if let Some(before) = *last
        && s.money > before
    {
        pop.0.0 = format!("+{}", s.money - before);
        *pop_left = POP_TIME;
    }
    *last = Some(s.money);
    total.set_if_neq(Text::new(format!("$ {}", s.money)));

    *pop_left = (*pop_left - time.delta_secs()).max(0.0);
    let t = 1.0 - *pop_left / POP_TIME;
    pop.1.0 = CASH.with_alpha((*pop_left / POP_TIME * 3.0).min(1.0));
    pop.2.top = px(-10.0 * t);
}

fn feed(
    mut commands: Commands,
    time: Res<Time>,
    mut rows: Query<(Entity, &mut FeedRow)>,
    mut parts: Query<(&FeedPart, &ChildOf, Option<&mut TextColor>, Option<&mut BorderColor>)>,
) {
    for (_, mut row) in &mut rows {
        row.0 += time.delta_secs();
    }
    let mut by_age: Vec<(Entity, f32)> = rows.iter().map(|(e, r)| (e, r.0)).collect();
    by_age.sort_by(|a, b| a.1.total_cmp(&b.1));
    for (i, (entity, age)) in by_age.iter().enumerate() {
        if i >= FEED_ROWS || *age > FEED_LIFE + FEED_FADE {
            commands.entity(*entity).despawn();
        }
    }
    for (part, parent, text, border) in &mut parts {
        let Ok((_, row)) = rows.get(parent.parent()) else { continue };
        let fade = ((FEED_LIFE + FEED_FADE - row.0) / FEED_FADE).clamp(0.0, 1.0);
        let color = part.0.with_alpha(part.0.alpha() * fade);
        if let Some(mut text) = text {
            text.0 = color;
        }
        if let Some(mut border) = border {
            *border = BorderColor::all(color);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn crosshair(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    flash: Res<Flash>,
    time: Res<Time>,
    windows: Query<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<MainCamera>>,
    mut cross: Single<(&mut Node, &mut Visibility), With<Crosshair>>,
    mut lines: Query<(&CrossLine, &mut Node), (Without<Crosshair>, Without<WindupBar>)>,
    mut windup: Single<&mut Node, (With<WindupBar>, Without<Crosshair>)>,
    mut marks: Query<(&mut BackgroundColor, &mut Outline), With<HitMark>>,
    mut gap: Local<f32>,
    #[cfg(feature = "shop_ui")] shop: Res<crate::shop_ui::ShopOpen>,
    #[cfg(feature = "scoreboard")] board: Res<crate::scoreboard::ScoreboardOpen>,
) {
    #[allow(unused_mut)]
    let mut covered = false;
    #[cfg(feature = "shop_ui")]
    {
        covered |= shop.0;
    }
    #[cfg(feature = "scoreboard")]
    {
        covered |= board.0;
    }
    let Some(s) = sim.0.soldier(me.0).filter(|s| s.alive && !covered) else {
        *cross.1 = Visibility::Hidden;
        return;
    };
    let (camera, transform) = *camera;
    // Straight from the mouse, so the crosshair never trails behind it. Shot mode has no window: show where the soldier aims.
    let screen = match windows.single().ok().and_then(|w| w.cursor_position()) {
        Some(px) => px,
        None => {
            let aim = s.shoulder() + s.aim_dir() * 260.0;
            let Ok(screen) = camera.world_to_viewport(transform, aim.extend(0.0)) else { return };
            screen
        }
    };
    *cross.1 = Visibility::Inherited;
    cross.0.left = px(screen.x);
    cross.0.top = px(screen.y);

    // Same spread rules as the sim's shot code, plus the recoil kick.
    let mut spread = s.held().kind.stats().spread * (1.0 + s.vel.length() / 300.0);
    if s.crouching {
        spread *= 0.5;
    }
    if !s.grounded {
        spread *= 3.0;
    }
    windup.width = px(40.0 * s.grenade_charge / kickback_sim::grenades::WINDUP_SECONDS);
    let target = (4.0 + spread * 500.0 + s.recoil * 40.0).min(60.0);
    *gap += (target - *gap) * (1.0 - (-20.0 * time.delta_secs()).exp());
    for (line, mut node) in &mut lines {
        let center = line.0 * (*gap + 4.5);
        let half = if line.0.x != 0.0 { Vec2::new(4.5, 1.0) } else { Vec2::new(1.0, 4.5) };
        node.left = px(center.x - half.x);
        node.top = px(-center.y - half.y);
    }

    let (color, alpha) = if flash.kill > 0.0 { (BLOOD, flash.kill / KILL_TIME) } else { (INK, flash.hit / HIT_TIME) };
    for (mut fill, mut outline) in &mut marks {
        fill.0 = color.with_alpha(alpha);
        outline.color = Color::srgba(0.0, 0.0, 0.0, 0.5 * alpha);
    }
}

#[cfg(feature = "menu")]
/// The menu and the loadout screen hide the HUD.
fn hide_under_screens(
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
    #[cfg(feature = "shop_ui")] shop: Res<crate::shop_ui::ShopOpen>,
    mut root: Single<&mut Visibility, With<HudRoot>>,
) {
    #[allow(unused_mut)]
    let mut hidden = false;
    #[cfg(feature = "menu")]
    {
        hidden |= menu.0;
    }
    #[cfg(feature = "shop_ui")]
    {
        hidden |= shop.0;
    }
    root.set_if_neq(if hidden { Visibility::Hidden } else { Visibility::Inherited });
}

fn overlay(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    flash: Res<Flash>,
    mut vignette: Single<&mut BackgroundGradient, With<Vignette>>,
    mut shade: Single<&mut Visibility, With<DeathShade>>,
    mut white: Single<&mut BackgroundColor, With<FlashWhite>>,
    mut respawn: Single<&mut Text, With<RespawnText>>,
    mut label: Single<&mut Text, (With<RespawnLabel>, Without<RespawnText>)>,
) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    let hurt = flash.hurt / HURT_TIME;
    let dark = flash.suppressed * 0.55;
    let edge = Color::BLACK.mix(&BLOOD, hurt / (hurt + flash.suppressed).max(0.01));
    vignette.0 = vec![Gradient::Radial(RadialGradient::new(
        UiPosition::CENTER,
        RadialGradientShape::FarthestCorner,
        vec![ColorStop::percent(edge.with_alpha(0.0), 55.0), ColorStop::percent(edge.with_alpha((0.28 * hurt).max(dark)), 100.0)],
    ))];
    white.0 = Color::WHITE.with_alpha((s.flashed / 1.2).min(0.9));
    shade.set_if_neq(if s.alive { Visibility::Hidden } else { Visibility::Inherited });
    let (top, big) = if s.new_joiner { ("YOU JOIN", "NEXT ROUND") } else { ("YOU ARE DOWN", "BACK NEXT ROUND") };
    label.set_if_neq(Text::new(top));
    respawn.set_if_neq(Text::new(big));
}

fn short(kind: GrenadeKind) -> &'static str {
    match kind {
        GrenadeKind::Frag => "FRAG",
        GrenadeKind::Flash => "FLASH",
        GrenadeKind::Smoke => "SMOKE",
    }
}


fn clock(seconds: f32) -> String {
    let s = seconds.ceil() as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Who won the round, why, and when the next one starts. After the half it tells the player the new side.
fn banner(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    flash: Res<Flash>,
    mut shown: Single<&mut Visibility, With<RoundBanner>>,
    mut title: Single<(&mut Text, &mut TextColor, &mut TextFont), With<RoundText>>,
    mut reason: Single<&mut Text, (With<RoundReason>, Without<RoundText>)>,
) {
    let w = &sim.0;
    let switched = rules::half_time(w) && w.round_over_in <= 0.0 && w.freeze_left > 0.0;
    // The scoreboard shows the match result.
    let winner = flash.round_winner.filter(|_| w.round_over_in > 0.0 && !rules::match_decided(w));
    let mine = w.soldier(me.0).map(|s| s.team);
    shown.set_if_neq(if winner.is_some() || (switched && mine.is_some()) { Visibility::Inherited } else { Visibility::Hidden });
    if let Some(winner) = winner {
        let side = if winner == w.attackers { "TERRORISTS" } else { "COUNTER-TERRORISTS" };
        title.0.set_if_neq(Text::new(format!("{side} WIN THE ROUND")));
        title.1.0 = team_color(w, winner);
        title.2.font_size = FontSize::Px(34.0);
        let why = match w.bomb.state {
            BombState::Exploded => "BOMB EXPLODED",
            BombState::Defused => "BOMB DEFUSED",
            _ if w.round_left <= 0.0 => "TIME RAN OUT",
            _ => "TEAM WIPED OUT",
        };
        let next = if rules::half_time(w) { "HALF TIME   SIDES SWITCH" } else { "NEXT ROUND" };
        reason.set_if_neq(Text::new(format!("{why}   {next} IN {:.0}", w.round_over_in.ceil())));
    } else if let Some(team) = mine.filter(|_| switched) {
        let (role, goal) = if team == w.attackers { ("TERRORISTS", "PLANT THE BOMB") } else { ("COUNTER-TERRORISTS", "DEFEND THE SITE") };
        let base = if team == w.attackers { "LEFT" } else { "RIGHT" };
        title.0.set_if_neq(Text::new("SIDES SWITCHED"));
        title.1.0 = team_color(w, team);
        title.2.font_size = FontSize::Px(64.0);
        reason.set_if_neq(Text::new(format!("YOU ARE NOW {role}   YOUR BASE IS ON THE {base}   {goal}")));
    }
}

/// Round clock, buy time, and what the player should do about the bomb.
#[allow(clippy::too_many_arguments)]
fn objective(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    mut clock_text: Single<(&mut Text, &mut TextColor), With<ClockText>>,
    mut buy: Single<&mut Text, (With<BuyHint>, Without<ClockText>)>,
    mut line: Single<&mut Text, (With<ObjectiveText>, Without<ClockText>, Without<BuyHint>)>,
    mut bar: Single<&mut Visibility, With<ObjectiveBar>>,
    mut bar_fill: Single<&mut Node, With<ObjectiveFill>>,
) {
    let w = &sim.0;
    let (value, color) = match w.bomb.state {
        BombState::Planted { fuse } => (format!("BOMB  {}", clock(fuse)), RUST),
        _ if w.freeze_left > 0.0 => (clock(w.round_left), DIM),
        _ => (clock(w.round_left), INK),
    };
    clock_text.0.set_if_neq(Text::new(value));
    clock_text.1.0 = color;

    let Some(s) = w.soldier(me.0).filter(|s| s.alive) else {
        let saved = w.soldier(me.0).filter(|s| s.revive > 0.0);
        let helper = rules::revivals(w).into_iter().find(|&(_, p)| p == me.0).and_then(|(r, _)| w.soldier(r));
        buy.set_if_neq(Text::new(""));
        line.set_if_neq(Text::new(helper.map_or(String::new(), |r| format!("{} IS REVIVING YOU", r.name.to_uppercase()))));
        bar.set_if_neq(if saved.is_some() { Visibility::Inherited } else { Visibility::Hidden });
        bar_fill.width = percent(saved.map_or(0.0, |s| s.revive) * 100.0);
        return;
    };
    buy.set_if_neq(Text::new(if w.buy_left > 0.0 { format!("B  BUY  {}", clock(w.buy_left)) } else { String::new() }));

    let attack = s.team == w.attackers;
    let site = rules::site(w);
    let near_bomb = s.pos.distance(w.bomb.pos) < rules::BOMB_REACH;
    let (value, working) = if w.freeze_left > 0.0 {
        let goal = if attack { "ATTACK  PLANT THE BOMB ON THEIR SITE" } else { "DEFEND  KEEP THE BOMB OFF YOUR SITE" };
        (format!("{goal}   GO IN {:.0}", w.freeze_left.ceil()), false)
    } else {
        match w.bomb.state {
            BombState::Carried(id) if id == s.id => {
                let on_site = s.pos.distance(site) < rules::SITE_RADIUS;
                ((if on_site { "HOLD E TO PLANT" } else { "YOU HAVE THE BOMB  TAKE IT TO THEIR SITE" }).to_string(), true)
            }
            BombState::Loose if attack => ("THE BOMB IS DOWN  PICK IT UP".to_string(), false),
            BombState::Planted { .. } if attack => ("BOMB PLANTED  GUARD IT".to_string(), false),
            BombState::Planted { .. } => ((if near_bomb { "HOLD E TO DEFUSE" } else { "BOMB PLANTED  DEFUSE IT" }).to_string(), near_bomb),
            _ => (String::new(), false),
        }
    };
    let patient = rules::patient_of(w, s).and_then(|p| w.soldier(p)).filter(|_| w.freeze_left <= 0.0 && !(working && w.bomb.progress > 0.0));
    if let Some(p) = patient {
        line.set_if_neq(Text::new(format!("HOLD E TO REVIVE {}", p.name.to_uppercase())));
        bar.set_if_neq(if p.revive > 0.0 { Visibility::Inherited } else { Visibility::Hidden });
        bar_fill.width = percent(p.revive * 100.0);
        return;
    }
    let gun = w.drops.iter().find(|d| d.pos.distance(s.pos + Vec2::Y * 10.0) < kickback_sim::drops::PICKUP_REACH);
    let value = match gun {
        Some(d) if value.is_empty() => format!("E  TAKE {}", d.weapon.kind.stats().name.to_uppercase()),
        _ => value,
    };
    line.set_if_neq(Text::new(value));
    let busy = working && w.bomb.progress > 0.0;
    bar.set_if_neq(if busy { Visibility::Inherited } else { Visibility::Hidden });
    bar_fill.width = percent(w.bomb.progress * 100.0);
}

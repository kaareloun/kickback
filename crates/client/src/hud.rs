use bevy::{
    prelude::*,
    text::LetterSpacing,
    ui::{BackgroundGradient, ColorStop, Gradient, RadialGradient, RadialGradientShape, UiPosition},
    window::PrimaryWindow,
};
use std::collections::HashMap;

use kickback_sim::place::Place;
use kickback_sim::{
    Cause, Event, GrenadeKind, HitZone, MAX_HEALTH, PlayerId, Team, WeaponKind,
    rules::{self, MAX_SPREE, STRIKE_COST},
    squads::{self, OrderKind},
};

use crate::{
    LocalPlayer, Sim, SimEvent, Suppression,
    callout::FOB_NAMES,
    camera::{FreeLook, MainCamera},
    progress::{Award, AwardKind},
};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const TRACK: Color = Color::srgba(0.93, 0.92, 0.88, 0.16);
const RUST: Color = Color::srgb(0.84, 0.38, 0.27);
const SLATE: Color = Color::srgb(0.5, 0.62, 0.84);
const BLOOD: Color = Color::srgb(0.88, 0.16, 0.12);
const GOLD: Color = Color::srgb(0.93, 0.74, 0.36);
const PANEL: Color = Color::srgba(0.025, 0.03, 0.04, 0.72);
const SHADOW: TextShadow = TextShadow { offset: Vec2::new(0.0, 1.5), color: Color::srgba(0.0, 0.0, 0.0, 0.75) };

const HURT_TIME: f32 = 0.6;
const HIT_TIME: f32 = 0.18;
const KILL_TIME: f32 = 0.4;
/// How long a line of the points ticker stays, and how long it takes to fade at the end.
const TICKER_TIME: f32 = 2.6;
const TICKER_FADE: f32 = 0.6;
const TICKER_LINES: usize = 5;
const POP_TIME: f32 = 1.2;
const ARC_TIME: f32 = 1.2;
const ARC_RADIUS: f32 = 130.0;
/// How long a damage number floats up before it is gone.
const NUMBER_TIME: f32 = 0.85;
const FEED_LIFE: f32 = 5.0;
const FEED_FADE: f32 = 0.6;
const FEED_SLIDE: f32 = 0.18;
const FEED_ROWS: usize = 5;
/// The FOB strip under the clock stands for the whole map, this wide.
pub(crate) const STRIP_WIDTH: f32 = 620.0;
pub(crate) const BADGE: f32 = 34.0;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Flash>().add_systems(Startup, setup).add_systems(
            Update,
            (
                (read_events, (health, weapon, (slots, squad), score, spree, feed, crosshair, overlay, banner, (mvp, mvp_fade).chain(), objective, fob_strip, damage_arcs, accents)).chain(),
                ticker,
                (damage_numbers, grenade_tags),
                strike_ready,
                hide_under_screens,
                soldier_only,
            ),
        );
    }
}

/// Seconds left on each short HUD effect.
#[derive(Resource, Default)]
struct Flash {
    hurt: f32,
    hit: f32,
    kill: f32,
    /// The last kill was a headshot: the kill mark is bigger and gold.
    headshot: bool,
    round_winner: Option<Team>,
    /// Who killed the local player last, in their team colour. Shown while dead.
    killed_by: Option<(String, Color)>,
}

/// Points and feats of the local player, newest on top, under the middle of the screen.
#[derive(Component)]
struct Ticker;
/// Seconds a ticker line has been up.
#[derive(Component)]
struct TickerLine(f32);

#[derive(Component)]
pub(crate) struct HudRoot;
/// Health, gun and spree. Hidden for spectators.
#[derive(Component)]
struct SoldierOnly;
/// A panel edge drawn in the local player's team colour.
#[derive(Component)]
struct TeamAccent;
#[derive(Component)]
struct HealthText;
#[derive(Component)]
struct HealthIcon;
#[derive(Component)]
struct HealthFill;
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

/// Round points so far, as a bar under the team's score.
#[derive(Component)]
struct RoundFill(Team);

/// "RED" or "BLUE" next to a team's score, and its colour box. Teams swap sides at half time.
#[derive(Component)]
struct SideLabel(Team);

#[derive(Component)]
struct SideBar(Team);
#[derive(Component)]
struct SpreeText;
#[derive(Component)]
struct SpreePop;
#[derive(Component)]
struct Pip(u32);
/// The key cap and label of the artillery hint. Lit once the spree pays for a strike.
#[derive(Component)]
struct StrikePart;
#[derive(Component)]
struct Feed;
/// Age in seconds.
#[derive(Component)]
struct FeedRow(f32);
/// Full text or background colour of one part of a feed row, before the fade.
#[derive(Component)]
struct FeedPart(Color);
/// Full border colour of one part of a feed row, before the fade.
#[derive(Component)]
struct FeedEdge(Color);
#[derive(Component)]
struct Crosshair;

/// Under the crosshair: how far the LAW is aimed or the minigun has spun up.
#[derive(Component)]
struct WindupBar;
/// Outward direction of one crosshair line.
#[derive(Component)]
struct CrossLine(Vec2);
/// Outward diagonal of one hit marker tick.
#[derive(Component)]
struct HitMark(Vec2);
#[derive(Component)]
struct ArcLayer;
/// Red arc around the screen centre, toward where a hit on the local player came from.
#[derive(Component)]
struct DamageArc {
    from: Vec2,
    age: f32,
}
#[derive(Component)]
struct Vignette;
#[derive(Component)]
struct DeathShade;
#[derive(Component)]
struct FlashWhite;
/// The weapons the player carries, each with the number key that takes it in hand.
/// The player's squad under the score plate: who is up, and the orders.
#[derive(Component)]
struct SquadList;
#[derive(Component)]
struct SlotsRow;
#[derive(Component)]
struct RespawnText;
/// What the player is close to, shown while dead.
#[derive(Component)]
struct RespawnGoals;
#[derive(Component)]
struct RespawnLabel;
#[derive(Component)]
struct RespawnKiller;
#[derive(Component)]
struct RoundBanner;
/// The thin lines above and below the round banner.
#[derive(Component)]
struct BandLine;
#[derive(Component)]
struct RoundText;
#[derive(Component)]
struct RoundReason;
/// How far the MVP card has faded in.
#[derive(Component)]
struct MvpCard(f32);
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
/// A FOB on the strip: its badge, by index.
#[derive(Component)]
struct FobBadge(usize);
/// How far the FOB is taken, under its badge.
#[derive(Component)]
struct FobFill(usize);
/// Where the player is on the strip.
#[derive(Component)]
struct YouMarker;

fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), crate::ui_font(size), TextColor(color), SHADOW)
}

fn caps(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (text(value, size, color), LetterSpacing::Px(1.8))
}

fn bar(width: f32, height: f32) -> impl Bundle {
    (Node { width: px(width), height: px(height), ..default() }, BackgroundColor(TRACK))
}

fn fill(color: Color) -> impl Bundle {
    (Node { width: percent(100), height: percent(100), ..default() }, BackgroundColor(color))
}

/// A dark plate that fades out toward the screen centre, with the team accent on its outer edge.
fn plate(left: bool) -> impl Bundle {
    let stops = vec![ColorStop::percent(PANEL, 0.0), ColorStop::percent(PANEL.with_alpha(0.0), 100.0)];
    let gradient = if left { LinearGradient::to_right(stops) } else { LinearGradient::to_left(stops) };
    (BackgroundGradient::from(gradient), BorderColor::all(INK), TeamAccent)
}

fn keycap(key: &str, color: Color) -> impl Bundle {
    (
        Node { min_width: px(18), justify_content: JustifyContent::Center, padding: UiRect::axes(px(4), px(1)), border: px(1).all(), ..default() },
        BorderColor::all(color),
        children![(Text::new(key), crate::ui_font(11.0), TextColor(color))],
    )
}

/// The attackers are the red team, the defenders the blue team, whichever players are on that side.
fn team_color(world: &kickback_sim::World, team: Team) -> Color {
    if team == world.attackers { RUST } else { SLATE }
}

fn side_name(world: &kickback_sim::World, team: Team) -> &'static str {
    if team == world.attackers { "RED" } else { "BLUE" }
}

fn full_screen() -> Node {
    Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() }
}

/// Moves `t` toward 1 while `on`, else toward 0, over `seconds`.
fn approach(t: &mut f32, on: bool, dt: f32, seconds: f32) {
    let step = dt / seconds;
    *t = (*t + if on { step } else { -step }).clamp(0.0, 1.0);
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn setup(mut commands: Commands) {
    let root = commands.spawn((HudRoot, full_screen())).id();
    commands.spawn((ChildOf(root), Vignette, full_screen(), BackgroundGradient::default()));
    commands.spawn((ChildOf(root), FlashWhite, full_screen(), BackgroundColor(Color::NONE)));
    commands.spawn((ChildOf(root), ArcLayer, full_screen()));

    commands
        .spawn((
            ChildOf(root),
            DeathShade,
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(4),
                // Over the body and the killer, under the callouts.
                padding: UiRect::top(percent(20)),
                ..full_screen()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.03, 0.12)),
            Visibility::Hidden,
        ))
        .with_children(|p| {
            p.spawn((RespawnKiller, caps("", 20.0, INK), Node { margin: UiRect::bottom(px(6)), ..default() }));
            p.spawn((RespawnLabel, caps("", 13.0, DIM)));
            p.spawn((RespawnText, text("", 44.0, INK)));
            p.spawn((RespawnGoals, caps("", 12.0, GOLD), TextLayout::justify(Justify::Center), Node { margin: UiRect::top(px(18)), ..default() }));
        });

    commands
        .spawn((
            ChildOf(root),
            RoundBanner,
            Node {
                position_type: PositionType::Absolute,
                top: percent(17),
                width: percent(100),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::vertical(px(18)),
                row_gap: px(4),
                ..default()
            },
            BackgroundGradient::default(),
            UiTransform::default(),
            Visibility::Hidden,
        ))
        .with_children(|p| {
            for top in [true, false] {
                let edge = if top { Node { top: px(0), ..default() } } else { Node { bottom: px(0), ..default() } };
                p.spawn((BandLine, Node { position_type: PositionType::Absolute, width: percent(100), height: px(2), ..edge }, BackgroundGradient::default()));
            }
            p.spawn((RoundText, text("", 52.0, INK), LetterSpacing::Px(2.0)));
            p.spawn((RoundReason, caps("", 13.0, DIM)));
        });

    commands.spawn((
        ChildOf(root),
        MvpCard(0.0),
        Node {
            position_type: PositionType::Absolute,
            top: percent(33),
            // The highlights sit at the bottom, under the round's XP card.
            bottom: px(180),
            width: percent(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            display: Display::None,
            ..default()
        },
    ));

    // Health left of the centre line, the gun right of it, the weapon slots above both.
    commands
        .spawn((ChildOf(root), SoldierOnly, Node {
            position_type: PositionType::Absolute,
            bottom: px(22),
            width: percent(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(8),
            ..default()
        }))
        .with_children(|p| {
            p.spawn((SlotsRow, Node { column_gap: px(4), ..default() }));
            p.spawn(Node::default()).with_children(|p| {
                let half = |left: bool| {
                    let stops = vec![ColorStop::percent(PANEL, 0.0), ColorStop::percent(PANEL.with_alpha(0.0), 100.0)];
                    (
                        Node {
                            width: px(300),
                            flex_direction: FlexDirection::Column,
                            align_items: if left { AlignItems::FlexEnd } else { AlignItems::FlexStart },
                            row_gap: px(6),
                            padding: UiRect::new(px(if left { 0 } else { 18 }), px(if left { 18 } else { 0 }), px(8), px(12)),
                            ..default()
                        },
                        BackgroundGradient::from(if left { LinearGradient::to_left(stops) } else { LinearGradient::to_right(stops) }),
                    )
                };
                p.spawn(half(true)).with_children(|p| {
                    p.spawn(Node { align_items: AlignItems::Center, column_gap: px(10), ..default() }).with_children(|p| {
                        p.spawn((caps("HP", 11.0, DIM), Node { margin: UiRect::top(px(12)), ..default() }));
                        p.spawn((HealthText, text("100", 40.0, INK)));
                        p.spawn(Node { width: px(16), height: px(16), ..default() }).with_children(|p| {
                            p.spawn((HealthIcon, Node { position_type: PositionType::Absolute, left: px(6), width: px(4), height: px(16), ..default() }, BackgroundColor(INK)));
                            p.spawn((HealthIcon, Node { position_type: PositionType::Absolute, top: px(6), width: px(16), height: px(4), ..default() }, BackgroundColor(INK)));
                        });
                    });
                    // Both bars drain toward the centre line.
                    p.spawn((Node { width: px(240), height: px(6), justify_content: JustifyContent::FlexEnd, ..default() }, BackgroundColor(TRACK))).with_child((HealthFill, fill(INK)));
                });
                p.spawn((TeamAccent, Node { width: px(2), border: UiRect::left(px(2)), ..default() }, BorderColor::all(INK)));
                p.spawn(half(false)).with_children(|p| {
                    p.spawn(Node { align_items: AlignItems::Center, column_gap: px(10), ..default() }).with_children(|p| {
                        // A cartridge: round tip, straight case.
                        p.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(1), ..default() }).with_children(|p| {
                            p.spawn((Node { width: px(6), height: px(6), border_radius: BorderRadius::top(px(3)), ..default() }, BackgroundColor(DIM)));
                            p.spawn((Node { width: px(6), height: px(11), ..default() }, BackgroundColor(DIM)));
                        });
                        p.spawn((AmmoText, text("30", 40.0, INK))).with_child((TextSpan::new(" / 30"), crate::ui_font(18.0), TextColor(DIM)));
                    });
                    p.spawn((WeaponText, caps("RIFLE", 12.0, DIM)));
                    p.spawn((ReloadBar, bar(180.0, 3.0), Visibility::Hidden)).with_child((ReloadFill, fill(INK)));
                });
            });
        });

    // A score bug: team names, their scores on team colour, and the round clock between them.
    commands
        .spawn((
            ChildOf(root),
            Node { position_type: PositionType::Absolute, top: px(16), width: percent(100), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, ..default() },
        ))
        .with_children(|p| {
            p.spawn(Node { height: px(44), ..default() }).with_children(|p| {
                let name_plate = |team: Team| {
                    let stops = vec![ColorStop::percent(PANEL, 0.0), ColorStop::percent(PANEL.with_alpha(0.0), 100.0)];
                    let red = team == Team::Red;
                    (
                        Node {
                            width: px(150),
                            align_items: AlignItems::Center,
                            justify_content: if red { JustifyContent::FlexEnd } else { JustifyContent::FlexStart },
                            padding: UiRect::horizontal(px(14)),
                            ..default()
                        },
                        BackgroundGradient::from(if red { LinearGradient::to_left(stops) } else { LinearGradient::to_right(stops) }),
                    )
                };
                let score_box = |team: Team| {
                    (
                        SideBar(team),
                        Node { width: px(56), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() },
                        BackgroundColor(RUST),
                        children![(ScoreText(team), text("0", 30.0, INK))],
                    )
                };
                p.spawn(name_plate(Team::Red)).with_child((SideLabel(Team::Red), caps("", 14.0, RUST)));
                p.spawn(score_box(Team::Red));
                p.spawn((Node { width: px(92), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() }, BackgroundColor(PANEL)))
                    .with_child((ClockText, text("", 22.0, INK)));
                p.spawn(score_box(Team::Blue));
                p.spawn(name_plate(Team::Blue)).with_child((SideLabel(Team::Blue), caps("", 14.0, SLATE)));
            });
            // Round points fill outward from the clock.
            p.spawn(Node { column_gap: px(92), margin: UiRect::top(px(2)), ..default() }).with_children(|p| {
                for team in [Team::Red, Team::Blue] {
                    let toward = if team == Team::Red { JustifyContent::FlexEnd } else { JustifyContent::FlexStart };
                    p.spawn((Node { width: px(206), height: px(4), justify_content: toward, ..default() }, BackgroundColor(TRACK)))
                        .with_child((RoundFill(team), SideBar(team), Node { width: percent(0), height: percent(100), ..default() }, BackgroundColor(RUST)));
                }
            });
        });

    // The map from base to base, with each FOB at its place in the colour of the team that holds it.
    commands
        .spawn((ChildOf(root), Node { position_type: PositionType::Absolute, top: px(74), width: percent(100), justify_content: JustifyContent::Center, ..default() }))
        .with_children(|p| {
            p.spawn(Node { width: px(STRIP_WIDTH), height: px(BADGE + 8.0), ..default() }).with_children(|p| {
                p.spawn((Node { position_type: PositionType::Absolute, top: px(BADGE * 0.5), width: percent(100), height: px(2), ..default() }, BackgroundColor(TRACK)));
                for k in 0..rules::FOBS {
                    p.spawn((
                        FobBadge(k),
                        Node {
                            position_type: PositionType::Absolute,
                            width: px(BADGE),
                            height: px(BADGE),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: px(2).all(),
                            ..default()
                        },
                        BackgroundColor(TRACK),
                        BorderColor::all(Color::NONE),
                    ))
                    .with_children(|p| {
                        p.spawn(text(FOB_NAMES[k], 18.0, INK));
                        p.spawn((Node { position_type: PositionType::Absolute, left: px(-2), bottom: px(-8), width: px(BADGE), height: px(3), ..default() }, BackgroundColor(TRACK)))
                            .with_child((FobFill(k), fill(INK)));
                    });
                }
                p.spawn((YouMarker, Node { position_type: PositionType::Absolute, top: px(BADGE + 4.0), width: px(2), height: px(8), ..default() }, BackgroundColor(INK)));
            });
        });

    commands
        .spawn((ChildOf(root), Node {
            position_type: PositionType::Absolute,
            bottom: px(170),
            width: percent(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(8),
            ..default()
        }))
        .with_children(|p| {
            p.spawn((ObjectiveText, caps("", 14.0, INK)));
            p.spawn((ObjectiveBar, bar(220.0, 4.0), Visibility::Hidden)).with_child((ObjectiveFill, fill(INK)));
        });

    commands
        .spawn((ChildOf(root), SoldierOnly, plate(true), Node {
            position_type: PositionType::Absolute,
            left: px(24),
            top: px(16),
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::new(px(16), px(64), px(8), px(12)),
            border: UiRect::left(px(2)),
            ..default()
        }))
        .with_children(|p| {
            p.spawn(Node { align_items: AlignItems::Baseline, column_gap: px(10), ..default() }).with_children(|p| {
                p.spawn(caps("SPREE", 11.0, DIM));
                p.spawn((SpreeText, text("0", 24.0, INK)));
                p.spawn((SpreePop, text("", 15.0, GOLD), Node { position_type: PositionType::Relative, ..default() }));
            });
            p.spawn(Node { align_items: AlignItems::FlexEnd, column_gap: px(3), ..default() }).with_children(|p| {
                for i in 0..MAX_SPREE {
                    // The pip that pays for a strike stands taller.
                    let tall = i + 1 == STRIKE_COST;
                    p.spawn((Pip(i), Node { width: px(12), height: px(if tall { 10 } else { 6 }), ..default() }, BackgroundColor(TRACK)));
                }
            });
            p.spawn(Node { align_items: AlignItems::Center, column_gap: px(8), margin: UiRect::top(px(2)), ..default() }).with_children(|p| {
                p.spawn((StrikePart, keycap("T", TRACK)));
                p.spawn((StrikePart, caps("ARTILLERY", 10.0, TRACK)));
                p.spawn((BuyHint, Node { align_items: AlignItems::Center, column_gap: px(8), margin: UiRect::left(px(10)), ..default() }, Visibility::Hidden)).with_children(|p| {
                    p.spawn(keycap("B", GOLD));
                    p.spawn(caps("LOADOUT", 10.0, GOLD));
                });
            });
            p.spawn((SquadList, Node { flex_direction: FlexDirection::Column, row_gap: px(4), margin: UiRect::top(px(6)), ..default() }));
        });

    commands.spawn((
        ChildOf(root),
        Ticker,
        SoldierOnly,
        Node {
            position_type: PositionType::Absolute,
            top: percent(60),
            width: percent(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(2),
            ..default()
        },
    ));

    commands.spawn((
        ChildOf(root),
        Feed,
        Node {
            position_type: PositionType::Absolute,
            right: px(24),
            top: px(16),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexEnd,
            row_gap: px(4),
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
                    HitMark(Vec2::new(x, y).normalize()),
                    Node { position_type: PositionType::Absolute, width: px(2), height: px(10), ..default() },
                    UiTransform::from_rotation(Rot2::degrees(if x * y > 0.0 { -45.0 } else { 45.0 })),
                    BackgroundColor(Color::NONE),
                    Outline::new(px(1), px(0), Color::NONE),
                ));
            }
        });
}

/// One kill feed line: a dark plate with the first team's colour as a bar on its left.
fn feed_row(p: &mut ChildSpawnerCommands, accent: Color, mine: bool, parts: impl FnOnce(&mut ChildSpawnerCommands)) {
    let plate = if mine { Color::srgba(0.1, 0.1, 0.11, 0.86) } else { PANEL };
    p.spawn((
        FeedRow(0.0),
        FeedPart(plate),
        Node { align_items: AlignItems::Center, column_gap: px(8), padding: UiRect::new(px(0), px(12), px(4), px(5)), ..default() },
        BackgroundColor(plate),
        UiTransform::default(),
    ))
    .with_children(|p| {
        p.spawn((FeedPart(accent), Node { width: px(3), align_self: AlignSelf::Stretch, margin: UiRect::right(px(4)), ..default() }, BackgroundColor(accent)));
        if mine {
            // Outlines the rows the local player is part of.
            p.spawn((FeedEdge(INK.with_alpha(0.35)), Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), border: px(1).all(), ..default() }, BorderColor::all(INK.with_alpha(0.35))));
        }
        parts(p);
    });
}

fn feed_text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (FeedPart(color), Text::new(value), crate::ui_font(size), TextColor(color))
}

#[allow(clippy::too_many_arguments)]
fn read_events(
    mut commands: Commands,
    mut events: MessageReader<SimEvent>,
    mut flash: ResMut<Flash>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    feed: Single<Entity, With<Feed>>,
    arc_layer: Single<Entity, With<ArcLayer>>,
    mut arcs: Query<&mut DamageArc>,
) {
    let dt = time.delta_secs();
    flash.hurt = (flash.hurt - dt).max(0.0);
    flash.hit = (flash.hit - dt).max(0.0);
    flash.kill = (flash.kill - dt).max(0.0);

    for SimEvent(event) in events.read() {
        match *event {
            Event::Hit { victim, dir, .. } if victim == me.0 => {
                flash.hurt = HURT_TIME;
                let Some(from) = (-dir).try_normalize() else { continue };
                // Hits from about the same side share one arc.
                if let Some(mut arc) = arcs.iter_mut().find(|a| a.from.dot(from) > 0.9) {
                    *arc = DamageArc { from, age: 0.0 };
                    continue;
                }
                commands.spawn((
                    ChildOf(*arc_layer),
                    DamageArc { from, age: 0.0 },
                    Node {
                        position_type: PositionType::Absolute,
                        left: percent(50),
                        top: percent(50),
                        width: px(ARC_RADIUS * 2.0),
                        height: px(ARC_RADIUS * 2.0),
                        margin: UiRect::new(px(-ARC_RADIUS), px(0), px(-ARC_RADIUS), px(0)),
                        border: px(6).all(),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BorderColor::all(Color::NONE),
                    UiTransform::default(),
                ));
            }
            Event::Hit { attacker, .. } if attacker == me.0 => flash.hit = HIT_TIME,
            Event::RoundOver { winner } => flash.round_winner = Some(winner),
            Event::Captured { fob, team } => {
                let color = team_color(&sim.0, team);
                let who = side_name(&sim.0, team);
                let mine = sim.0.soldier(me.0).is_some_and(|s| s.team == team);
                commands.entity(*feed).with_children(|p| {
                    feed_row(p, color, mine, |p| {
                        p.spawn((feed_text(who, 15.0, color), LetterSpacing::Px(1.2)));
                        p.spawn((feed_text("TOOK FOB", 11.0, DIM), LetterSpacing::Px(1.8)));
                        p.spawn(feed_text(FOB_NAMES[fob as usize], 15.0, INK));
                    });
                });
            }
            Event::Killed { victim, killer, weapon, zone, cause: died, .. } => {
                if killer == Some(me.0) && victim != me.0 {
                    flash.kill = KILL_TIME;
                    flash.headshot = zone == Some(HitZone::Head);
                }
                let name = |id| sim.0.soldier(id).map(|s| (s.name.clone(), team_color(&sim.0, s.team)));
                let Some((victim_name, victim_color)) = name(victim) else { continue };
                let mine = victim == me.0 || killer == Some(me.0);
                let killer = killer.filter(|&k| k != victim).and_then(name);
                let cause = match (weapon, died) {
                    (Some(w), _) => w.stats().name.to_uppercase(),
                    (None, Some(Cause::Grenade)) => "GRENADE".to_string(),
                    (None, Some(Cause::Artillery)) => "ARTILLERY".to_string(),
                    (None, Some(Cause::Bleeding)) => "BLED OUT".to_string(),
                    (None, Some(Cause::Drowned)) => "DROWNED".to_string(),
                    (None, Some(Cause::Butt)) => "RIFLE BUTT".to_string(),
                    (None, Some(Cause::Knife)) => "KNIFE".to_string(),
                    (None, Some(Cause::Crushed)) => "CRUSHED".to_string(),
                    (None, Some(Cause::Train)) => "THE TRAIN".to_string(),
                    (None, None) => "BOUNDS".to_string(),
                };
                if victim == me.0 {
                    let how = if zone == Some(HitZone::Head) { "HEADSHOT" } else { "KILLED" };
                    let armed = weapon.is_some() || matches!(died, Some(Cause::Grenade | Cause::Artillery | Cause::Butt | Cause::Knife));
                    let with = if armed { format!(" WITH {cause}") } else { String::new() };
                    flash.killed_by = killer.as_ref().map(|(n, c)| (format!("{how} BY {n}{with}"), *c));
                }
                let accent = killer.as_ref().map_or(victim_color, |k| k.1);
                commands.entity(*feed).with_children(|p| {
                    feed_row(p, accent, mine, |p| {
                        if let Some((killer_name, killer_color)) = killer {
                            p.spawn(feed_text(killer_name, 15.0, killer_color));
                        }
                        p.spawn((feed_text(cause, 11.0, DIM), LetterSpacing::Px(1.8)));
                        if zone == Some(HitZone::Head) {
                            // A ring with a red dot: the shot went to the head.
                            p.spawn((
                                FeedEdge(INK),
                                Node { width: px(11), height: px(11), border: px(2).all(), border_radius: BorderRadius::MAX, justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() },
                                BorderColor::all(INK),
                            ))
                            .with_child((FeedPart(BLOOD), Node { width: px(3), height: px(3), ..default() }, BackgroundColor(BLOOD)));
                        }
                        p.spawn(feed_text(victim_name, 15.0, victim_color));
                    });
                });
            }
            _ => {}
        }
    }
}

#[allow(clippy::type_complexity)]
fn health(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    flash: Res<Flash>,
    mut number: Single<(&mut Text, &mut TextColor), With<HealthText>>,
    mut health: Single<(&mut Node, &mut BackgroundColor), With<HealthFill>>,
    mut icon: Query<&mut BackgroundColor, (With<HealthIcon>, Without<HealthFill>)>,
) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    let hp = if s.alive { s.health.max(0.0) } else { 0.0 };
    let low = if hp < MAX_HEALTH * 0.3 { 0.6 } else { 0.0 };
    let color = INK.mix(&BLOOD, (flash.hurt / HURT_TIME).max(low));
    number.0.set_if_neq(Text::new(format!("{}", hp.ceil() as u32)));
    number.1.0 = color;
    health.0.width = percent(hp / MAX_HEALTH * 100.0);
    health.1.0 = color;
    for mut bg in &mut icon {
        bg.0 = color;
    }
}

fn weapon(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    mut writer: TextUiWriter,
    ammo: Single<Entity, With<AmmoText>>,
    name: Single<Entity, With<WeaponText>>,
    mut reload: Single<&mut Visibility, With<ReloadBar>>,
    mut reload_fill: Single<&mut Node, With<ReloadFill>>,
) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    if let Some(kind) = s.holding {
        writer.text(*ammo, 0).set_if_neq(format!("{}", s.grenades[kind as usize]));
        writer.text(*ammo, 1).set_if_neq(String::new());
        writer.color(*ammo, 0).set_if_neq(TextColor(INK));
        writer.text(*name, 0).set_if_neq(kind.name().to_uppercase());
        reload.set_if_neq(Visibility::Hidden);
        return;
    }
    let held = s.held();
    let stats = held.kind.stats();
    let reloading = held.reload_left > 0.0;
    writer.text(*ammo, 0).set_if_neq(format!("{}", held.ammo));
    writer.text(*ammo, 1).set_if_neq(format!(" / {}", held.spare));
    let empty = held.ammo == 0 || reloading;
    writer.color(*ammo, 0).set_if_neq(TextColor(if empty { DIM } else { INK }));
    let name_caps = stats.name.to_uppercase();
    let label = if reloading {
        format!("{name_caps}   RELOADING")
    } else if held.overheated {
        format!("{name_caps}   OVERHEATED")
    } else if held.ammo == 0 && held.spare == 0 {
        format!("{name_caps}   REARM AT A FOB")
    } else if held.kind == WeaponKind::Rocket && !s.crouching {
        format!("{name_caps}   CROUCH AND HOLD FIRE")
    } else {
        name_caps
    };
    writer.text(*name, 0).set_if_neq(label);
    let hot = held.heat > 0.0;
    reload.set_if_neq(if reloading || hot { Visibility::Inherited } else { Visibility::Hidden });
    reload_fill.width = percent(100.0 * if reloading { 1.0 - held.reload_left / stats.reload } else { held.heat.min(1.0) });
}

/// Rebuilt when the carried weapons or the one in hand change. Keys as in the sim: 1 primary, 2 sidearm, 3 to 5 pick
/// the grenade Space throws. That one shows SPACE as its key.
fn slots(mut commands: Commands, sim: Res<Sim>, me: Res<LocalPlayer>, row: Single<Entity, With<SlotsRow>>, mut last: Local<Vec<(String, String, bool)>>) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    // At a FOB gun no carried gun is in hand.
    let gun_out = s.holding.is_none() && s.mount.is_none();
    let mut now = Vec::new();
    if s.has_primary() {
        now.push(("1".to_string(), s.weapon.kind.stats().name.to_uppercase(), gun_out && !s.using_secondary));
    }
    now.push(("2".to_string(), s.secondary.kind.stats().name.to_uppercase(), gun_out && s.using_secondary));
    let next = kickback_sim::grenades::next_nade(s);
    for (i, kind) in GrenadeKind::ALL.into_iter().enumerate() {
        let n = s.grenades[i];
        if n > 0 {
            let key = if next == Some(kind) { "SPACE".to_string() } else { (i + 3).to_string() };
            now.push((key, format!("{} x{n}", short(kind)), s.holding == Some(kind)));
        }
    }
    if *last == now {
        return;
    }
    commands.entity(*row).despawn_children().with_children(|p| {
        for (key, name, held) in &now {
            let ink = if *held { INK } else { DIM };
            p.spawn((
                Node { align_items: AlignItems::Center, column_gap: px(7), padding: UiRect::new(px(8), px(10), px(3), px(4)), border: UiRect::bottom(px(2)), ..default() },
                BackgroundColor(if *held { INK.with_alpha(0.04) } else { PANEL.with_alpha(0.5) }),
                BorderColor::all(if *held { INK } else { Color::NONE }),
            ))
            .with_children(|p| {
                p.spawn(keycap(key, ink));
                p.spawn(caps(name.clone(), 12.0, ink));
            });
        }
    });
    *last = now;
}

/// The bots of the player's squad with their health, and the three orders, lit while they stand.
fn squad(mut commands: Commands, sim: Res<Sim>, me: Res<LocalPlayer>, list: Single<Entity, With<SquadList>>, mut last: Local<Option<(Vec<(String, u8)>, Option<OrderKind>)>>) {
    let squad = squads::squad_of(&sim.0, me.0).filter(|q| q.leader == me.0);
    let mates = squad.iter().flat_map(|q| &q.members).filter(|&&id| id != me.0).filter_map(|&id| sim.0.soldier(id));
    let rows: Vec<(String, u8)> = mates.map(|s| (s.name.clone(), if s.alive { (s.health / MAX_HEALTH * 12.0).ceil().max(1.0) as u8 } else { 0 })).collect();
    let now = Some((rows, squad.and_then(|q| q.order).map(|o| o.kind)));
    if *last == now {
        return;
    }
    let (rows, order) = now.as_ref().unwrap();
    commands.entity(*list).despawn_children().with_children(|p| {
        if rows.is_empty() {
            return;
        }
        for (name, health) in rows {
            p.spawn(Node { align_items: AlignItems::Center, column_gap: px(8), ..default() }).with_children(|p| {
                let color = if *health == 0 { BLOOD } else if *health < 5 { GOLD } else { INK };
                p.spawn(bar(36.0, 3.0)).with_child((Node { width: percent(*health as f32 / 12.0 * 100.0), height: percent(100), ..default() }, BackgroundColor(color)));
                p.spawn(caps(name.to_uppercase(), 10.0, if *health == 0 { BLOOD } else { DIM }));
                if *health == 0 {
                    p.spawn(caps("DOWN", 10.0, BLOOD));
                }
            });
        }
        p.spawn(Node { align_items: AlignItems::Center, column_gap: px(6), margin: UiRect::top(px(4)), ..default() }).with_children(|p| {
            for (kind, _, key, word) in crate::input::ORDER_KEYS {
                let on = *order == Some(kind);
                p.spawn(keycap(key, if on { GOLD } else { DIM }));
                p.spawn((caps(word, 10.0, if on { GOLD } else { DIM }), Node { margin: UiRect::right(px(6)), ..default() }));
            }
        });
    });
    *last = now;
}

fn score(
    sim: Res<Sim>,
    mut texts: Query<(&ScoreText, &mut Text), Without<SideLabel>>,
    mut labels: Query<(&SideLabel, &mut Text, &mut TextColor)>,
    mut bars: Query<(&SideBar, &mut BackgroundColor)>,
    mut fills: Query<(&RoundFill, &mut Node)>,
) {
    for (team, mut text) in &mut texts {
        text.set_if_neq(Text::new(sim.0.score[team.0.index()].to_string()));
    }
    for (team, mut node) in &mut fills {
        node.width = percent(sim.0.round_points[team.0.index()] / rules::ROUND_POINTS * 100.0);
    }
    for (side, mut text, mut color) in &mut labels {
        text.set_if_neq(Text::new(side_name(&sim.0, side.0)));
        color.set_if_neq(TextColor(team_color(&sim.0, side.0)));
    }
    for (side, mut bar) in &mut bars {
        bar.set_if_neq(BackgroundColor(team_color(&sim.0, side.0).with_alpha(0.88)));
    }
}

/// Spree points as pips, a "+1" when one comes in, and the artillery hint once a strike is paid for.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn spree(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    mut total: Single<&mut Text, (With<SpreeText>, Without<SpreePop>)>,
    mut pop: Single<(&mut Text, &mut TextColor, &mut Node), With<SpreePop>>,
    mut pips: Query<(&Pip, &mut BackgroundColor)>,
    mut strike: Query<(Option<&mut TextColor>, Option<&mut BorderColor>), Without<SpreePop>>,
    children: Query<&Children>,
    strike_parts: Query<Entity, With<StrikePart>>,
    mut last: Local<Option<u32>>,
    mut pop_left: Local<f32>,
) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    if let Some(before) = *last
        && s.spree > before
    {
        pop.0.0 = format!("+{}", s.spree - before);
        *pop_left = POP_TIME;
    }
    *last = Some(s.spree);
    total.set_if_neq(Text::new(s.spree.to_string()));
    for (pip, mut bg) in &mut pips {
        bg.0 = if pip.0 < s.spree { GOLD } else { TRACK };
    }
    // Pulses while a strike is paid for, so it is hard to miss.
    let lit = if s.spree >= STRIKE_COST { GOLD.with_alpha(0.7 + 0.3 * (time.elapsed_secs() * 5.0).sin()) } else { TRACK };
    let parts: Vec<Entity> = strike_parts.iter().flat_map(|e| std::iter::once(e).chain(children.iter_descendants(e))).collect();
    for e in parts {
        let Ok((text, border)) = strike.get_mut(e) else { continue };
        if let Some(mut c) = text {
            c.0 = lit;
        }
        if let Some(mut c) = border {
            *c = BorderColor::all(lit);
        }
    }

    *pop_left = (*pop_left - time.delta_secs()).max(0.0);
    let t = 1.0 - *pop_left / POP_TIME;
    pop.1.0 = GOLD.with_alpha((*pop_left / POP_TIME * 3.0).min(1.0));
    pop.2.top = px(-10.0 * t);
}

#[allow(clippy::type_complexity)]
fn feed(
    mut commands: Commands,
    time: Res<Time>,
    mut rows: Query<(Entity, &mut FeedRow, &mut UiTransform)>,
    mut parts: Query<(Entity, &FeedPart, Option<&mut TextColor>, Option<&mut BackgroundColor>)>,
    mut edges: Query<(Entity, &FeedEdge, &mut BorderColor)>,
    parents: Query<&ChildOf>,
) {
    for (_, mut row, mut transform) in &mut rows {
        row.0 += time.delta_secs();
        transform.translation = Val2::px(48.0 * (1.0 - ease((row.0 / FEED_SLIDE).min(1.0))), 0.0);
    }
    let mut by_age: Vec<(Entity, f32)> = rows.iter().map(|(e, r, _)| (e, r.0)).collect();
    by_age.sort_by(|a, b| a.1.total_cmp(&b.1));
    for (i, (entity, age)) in by_age.iter().enumerate() {
        if i >= FEED_ROWS || *age > FEED_LIFE + FEED_FADE {
            commands.entity(*entity).despawn();
        }
    }
    let faded = |entity: Entity, color: Color| {
        let age = std::iter::once(entity).chain(parents.iter_ancestors(entity)).find_map(|e| rows.get(e).ok().map(|(_, r, _)| r.0))?;
        let fade = ((FEED_LIFE + FEED_FADE - age) / FEED_FADE).clamp(0.0, 1.0) * (age / FEED_SLIDE).min(1.0);
        Some(color.with_alpha(color.alpha() * fade))
    };
    for (entity, part, text, background) in &mut parts {
        let Some(color) = faded(entity, part.0) else { continue };
        match (text, background) {
            (Some(mut text), _) => text.0 = color,
            (None, Some(mut background)) => background.0 = color,
            _ => {}
        }
    }
    for (entity, edge, mut border) in &mut edges {
        if let Some(color) = faded(entity, edge.0) {
            *border = BorderColor::all(color);
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn crosshair(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    flash: Res<Flash>,
    time: Res<Time>,
    windows: Query<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<MainCamera>>,
    mut cross: Single<(&mut Node, &mut Visibility), With<Crosshair>>,
    mut lines: Query<(&CrossLine, &mut Node), (Without<Crosshair>, Without<WindupBar>, Without<HitMark>)>,
    mut windup: Single<&mut Node, (With<WindupBar>, Without<Crosshair>, Without<HitMark>)>,
    mut marks: Query<(&HitMark, &mut Node, &mut BackgroundColor, &mut Outline), (Without<Crosshair>, Without<CrossLine>, Without<WindupBar>)>,
    mut gap: Local<f32>,
    mut law: Local<f32>,
    mut spin: Local<f32>,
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

    let spread = s.held().stats().spread * kickback_sim::combat::steadiness(s).0;
    // Online the server times the LAW and the minigun spin, so the bar times the held trigger here.
    use kickback_sim::weapons::{LAW_AIM, SPIN_DOWN, SPIN_UP};
    let held = s.held();
    let ready = s.holding.is_none() && s.input.fire && held.ammo > 0 && held.reload_left <= 0.0;
    let dt = time.delta_secs();
    *law = if held.kind == WeaponKind::Rocket && ready && s.crouching { (*law + dt).min(LAW_AIM) } else { 0.0 };
    *spin = if held.kind != WeaponKind::Minigun {
        0.0
    } else if ready && !held.overheated {
        (*spin + dt / SPIN_UP).min(1.0)
    } else {
        (*spin - dt / SPIN_DOWN).max(0.0)
    };
    let charge = *law / LAW_AIM;
    windup.width = px(40.0 * if *spin < 1.0 { charge.max(*spin) } else { charge });
    let target = (4.0 + spread * 500.0 + s.recoil * 40.0).min(60.0);
    *gap += (target - *gap) * (1.0 - (-20.0 * time.delta_secs()).exp());
    for (line, mut node) in &mut lines {
        let center = line.0 * (*gap + 4.5);
        let half = if line.0.x != 0.0 { Vec2::new(4.5, 1.0) } else { Vec2::new(1.0, 4.5) };
        node.left = px(center.x - half.x);
        node.top = px(-center.y - half.y);
    }

    // A hit flicks four white ticks. A kill throws out a bigger red X, a headshot a still bigger gold one.
    let (color, alpha, reach, length, width) = if flash.kill > 0.0 && flash.headshot {
        let t = flash.kill / KILL_TIME;
        (GOLD, t.min(1.0), 14.0 + 16.0 * (1.0 - t), 22.0, 4.0)
    } else if flash.kill > 0.0 {
        let t = flash.kill / KILL_TIME;
        (BLOOD, t.min(1.0), 12.0 + 8.0 * (1.0 - t), 16.0, 3.0)
    } else {
        let t = flash.hit / HIT_TIME;
        (INK, t, 10.0 + 3.0 * (1.0 - t), 9.0, 2.0)
    };
    for (mark, mut node, mut fill, mut outline) in &mut marks {
        let at = mark.0 * reach;
        node.left = px(at.x - width * 0.5);
        node.top = px(at.y - length * 0.5);
        node.width = px(width);
        node.height = px(length);
        fill.0 = color.with_alpha(alpha);
        outline.color = Color::srgba(0.0, 0.0, 0.0, 0.5 * alpha);
    }
}

/// Adds a line to the points ticker for each thing the local player earns, and fades the old lines.
/// Also calls out chains of quick kills, kill streaks, and other players' long streaks in the kill feed.
#[allow(clippy::too_many_arguments)]
fn ticker(
    mut commands: Commands,
    mut events: MessageReader<SimEvent>,
    mut awards: MessageReader<Award>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    list: Single<(Entity, Option<&Children>), With<Ticker>>,
    feed: Single<Entity, With<Feed>>,
    mut lines: Query<(Entity, &mut TickerLine, &Children)>,
    mut colors: Query<&mut TextColor>,
    mut shake: ResMut<crate::camera::Shake>,
    mut streaks: Local<HashMap<PlayerId, u32>>,
) {
    let dt = time.delta_secs();
    let (list, shown) = *list;
    for SimEvent(event) in events.read() {
        if let Event::Killed { victim, killer, .. } = *event {
            streaks.remove(&victim);
            // The local player's own streaks show in the ticker.
            let Some(by) = killer.filter(|&k| k != victim && k != me.0) else { continue };
            let streak = streaks.entry(by).or_insert(0);
            *streak += 1;
            let streak = *streak;
            if streak == 5 || streak == 10 {
                let Some(s) = sim.0.soldier(by) else { continue };
                let color = team_color(&sim.0, s.team);
                commands.entity(*feed).with_children(|p| {
                    feed_row(p, color, false, |p| {
                        p.spawn(feed_text(s.name.clone(), 15.0, color));
                        p.spawn((feed_text(format!("{streak} KILL STREAK"), 11.0, GOLD), LetterSpacing::Px(1.8)));
                    });
                });
            }
        }
    }
    for a in awards.read().filter(|a| !matches!(a.kind, AwardKind::RankUp | AwardKind::StrikeReady)) {
        let feat = matches!(a.kind, AwardKind::Medal | AwardKind::Challenge);
        if let AwardKind::Kill { chain } = a.kind {
            shake.trauma += 0.12 + 0.06 * chain.min(4) as f32;
        }
        let line = commands
            .spawn((TickerLine(0.0), Node { column_gap: px(8), align_items: AlignItems::Center, ..default() }))
            .with_children(|p| {
                if a.xp > 0 {
                    p.spawn(text(format!("+{}", a.xp), 18.0, GOLD));
                }
                if a.kind == AwardKind::Challenge {
                    p.spawn(caps("CHALLENGE DONE", 13.0, INK));
                }
                p.spawn(caps(a.label.clone(), if feat { 20.0 } else { 13.0 }, if feat { GOLD } else { INK }));
            })
            .id();
        commands.entity(list).insert_children(0, &[line]);
    }
    for (i, child) in shown.into_iter().flatten().enumerate() {
        let Ok((entity, mut line, parts)) = lines.get_mut(*child) else { continue };
        line.0 += dt;
        if line.0 > TICKER_TIME || i >= TICKER_LINES {
            commands.entity(entity).despawn();
            continue;
        }
        let alpha = ((TICKER_TIME - line.0) / TICKER_FADE).min(1.0);
        for part in parts {
            if let Ok(mut color) = colors.get_mut(*part) {
                color.0.set_alpha(alpha);
            }
        }
    }
}

/// "ARTILLERY READY" across the upper screen once a strike can be called, with how to call it.
#[derive(Component)]
struct ReadyBanner(f32);

const READY_SECONDS: f32 = 3.5;

fn strike_ready(
    mut commands: Commands,
    mut awards: MessageReader<Award>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    root: Single<Entity, With<HudRoot>>,
    mut banners: Query<(Entity, &mut ReadyBanner, &mut UiTransform)>,
) {
    if awards.read().any(|a| a.kind == AwardKind::StrikeReady) {
        for (e, ..) in &banners {
            commands.entity(e).despawn();
        }
        let how = if sim.0.soldier(me.0).is_some() { "PRESS T TO SHELL THE SPOT UNDER YOUR CURSOR" } else { "CLICK TO SHELL THE SPOT UNDER YOUR CURSOR" };
        commands
            .spawn((
                ChildOf(*root),
                ReadyBanner(0.0),
                Node { position_type: PositionType::Absolute, top: percent(48), width: percent(100), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(4), ..default() },
                UiTransform::default(),
            ))
            .with_children(|p| {
                p.spawn((text("ARTILLERY READY", 40.0, GOLD), LetterSpacing::Px(4.0)));
                p.spawn(caps(how, 13.0, INK));
            });
    }
    for (e, mut banner, mut ui) in &mut banners {
        banner.0 += time.delta_secs();
        // A death takes the strike away.
        if banner.0 > READY_SECONDS || sim.0.soldier(me.0).is_some_and(|s| !s.alive) {
            commands.entity(e).despawn();
            continue;
        }
        let t = banner.0;
        let out = ((READY_SECONDS - t) / 0.35).clamp(0.0, 1.0);
        ui.scale = Vec2::splat((1.0 + 0.3 * (-t * 9.0).exp() * (t * 28.0).cos()) * (0.85 + 0.15 * out));
    }
}

/// Damage the local player deals floats up from the hit. Hits on one soldier close together add up in one number.
/// An enemy the local player pins down gets a SUPPRESSED tag the same way.
#[derive(Component)]
struct DamageNumber {
    victim: PlayerId,
    at: Vec2,
    age: f32,
    damage: f32,
    head: bool,
    pinned: bool,
}

#[allow(clippy::type_complexity)]
fn damage_numbers(
    mut commands: Commands,
    mut events: MessageReader<SimEvent>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    root: Single<Entity, With<HudRoot>>,
    camera: Single<(&Camera, &GlobalTransform), With<MainCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut numbers: Query<(Entity, &mut DamageNumber, &mut Node, &mut Text, &mut TextColor, &mut UiTransform)>,
) {
    let mut fresh: Vec<DamageNumber> = Vec::new();
    for SimEvent(event) in events.read() {
        if let Event::Suppressed { by, victim } = *event
            && by == me.0
            && let Some(v) = sim.0.soldier(victim)
        {
            fresh.push(DamageNumber { victim, at: v.head_center(), age: 0.0, damage: 0.0, head: false, pinned: true });
            continue;
        }
        let Event::Hit { victim, attacker, pos, zone, damage, .. } = *event else { continue };
        if attacker != me.0 || victim == me.0 {
            continue;
        }
        let head = zone == HitZone::Head;
        let open = numbers.iter_mut().map(|(_, n, ..)| n).find(|n| n.victim == victim && !n.pinned && n.age < 0.3);
        if let Some(mut n) = open {
            n.damage += damage;
            n.head |= head;
            n.at = pos;
            n.age = n.age.min(0.08);
        } else if let Some(n) = fresh.iter_mut().find(|n| n.victim == victim && !n.pinned) {
            n.damage += damage;
            n.head |= head;
        } else {
            fresh.push(DamageNumber { victim, at: pos, age: 0.0, damage, head, pinned: false });
        }
    }
    for n in fresh {
        let size = if n.pinned { 12.0 } else if n.head { 24.0 } else { 18.0 };
        let spacing = if n.pinned { 2.0 } else { 0.0 };
        commands.spawn((
            ChildOf(*root),
            n,
            Node { position_type: PositionType::Absolute, ..default() },
            text("", size, INK),
            LetterSpacing::Px(spacing),
            UiTransform::default(),
        ));
    }
    let (camera, transform) = *camera;
    let scale = windows.single().ok().zip(camera.logical_viewport_size()).map_or(Vec2::ONE, |(w, view)| w.size() / view);
    for (entity, mut n, mut node, mut label, mut color, mut ui) in &mut numbers {
        n.age += time.delta_secs();
        if n.age > NUMBER_TIME {
            commands.entity(entity).despawn();
            continue;
        }
        let t = n.age / NUMBER_TIME;
        let world = n.at + Vec2::new(0.0, 26.0 + 60.0 * ease(t));
        let Ok(screen) = camera.world_to_viewport(transform, world.extend(0.0)) else { continue };
        let screen = screen * scale;
        node.left = px(screen.x - if n.pinned { 40.0 } else { 14.0 });
        node.top = px(screen.y - 12.0);
        let value = if n.pinned { "SUPPRESSED".to_string() } else { format!("{:.0}", n.damage) };
        if label.0 != value {
            label.0 = value;
        }
        let fade = ((NUMBER_TIME - n.age) / 0.25).min(1.0);
        color.0 = if n.pinned { INK.with_alpha(0.75 * fade) } else if n.head { GOLD.with_alpha(fade) } else { INK.with_alpha(fade) };
        ui.scale = Vec2::splat(1.0 + 0.6 * (-n.age * 14.0).exp());
    }
}

/// A mark over a live frag that can hurt the local player. It beats faster as the fuse runs out.
#[derive(Component)]
struct GrenadeTag {
    id: u32,
    beat: f32,
}

/// Frags closer than this, with a clear line to the player, get a tag. Their blast reaches 180.
const TAG_REACH: f32 = 260.0;
const TAG_SIZE: f32 = 26.0;

#[allow(clippy::type_complexity)]
fn grenade_tags(
    mut commands: Commands,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    root: Single<Entity, With<HudRoot>>,
    camera: Single<(&Camera, &GlobalTransform), With<MainCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut tags: Query<(Entity, &mut GrenadeTag, &mut Node, &mut BorderColor, &mut UiTransform)>,
) {
    let mine = sim.0.soldier(me.0).filter(|s| s.alive);
    let threat = |g: &&kickback_sim::Grenade| {
        mine.is_some_and(|s| {
            let near = g.pos.distance(s.head_center()) < TAG_REACH;
            near && g.kind == GrenadeKind::Frag && g.weapon.is_none() && (g.team != s.team || g.owner == s.id) && sim.0.map.line_of_sight(g.pos + Vec2::Y * 6.0, s.head_center())
        })
    };
    let (camera, transform) = *camera;
    let scale = windows.single().ok().zip(camera.logical_viewport_size()).map_or(Vec2::ONE, |(w, view)| w.size() / view);
    for (entity, mut tag, mut node, mut border, mut ui) in &mut tags {
        let Some(g) = sim.0.grenades.iter().filter(threat).find(|g| g.id == tag.id) else {
            commands.entity(entity).despawn();
            continue;
        };
        let Ok(screen) = camera.world_to_viewport(transform, (g.pos + Vec2::Y * 34.0).extend(0.0)) else { continue };
        let screen = screen * scale;
        node.left = px(screen.x - TAG_SIZE * 0.5);
        node.top = px(screen.y - TAG_SIZE * 0.5);
        let danger = 1.0 - (g.fuse / 2.0).clamp(0.0, 1.0);
        tag.beat = (tag.beat + time.delta_secs() * (2.5 + 6.0 * danger)).fract();
        ui.scale = Vec2::splat(1.0 + 0.25 * (-tag.beat * 5.0).exp());
        *border = BorderColor::all(GOLD.mix(&BLOOD, danger));
    }
    for g in sim.0.grenades.iter().filter(threat).filter(|g| !tags.iter().any(|t| t.1.id == g.id)) {
        commands
            .spawn((
                ChildOf(*root),
                GrenadeTag { id: g.id, beat: 0.0 },
                Node {
                    position_type: PositionType::Absolute,
                    width: px(TAG_SIZE),
                    height: px(TAG_SIZE),
                    border: px(2).all(),
                    border_radius: BorderRadius::MAX,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(GOLD),
                UiTransform::default(),
            ))
            .with_child(text("!", 17.0, INK));
    }
}

/// Points each damage arc back along the shot that hit, and fades it out.
fn damage_arcs(mut commands: Commands, time: Res<Time>, mut arcs: Query<(Entity, &mut DamageArc, &mut UiTransform, &mut BorderColor)>) {
    for (entity, mut arc, mut transform, mut border) in &mut arcs {
        arc.age += time.delta_secs();
        if arc.age > ARC_TIME {
            commands.entity(entity).despawn();
            continue;
        }
        let t = arc.age / ARC_TIME;
        // The top edge of the ring is the arc. World y points up, screen y down.
        transform.rotation = Rot2::radians(arc.from.x.atan2(arc.from.y));
        transform.scale = Vec2::splat(1.0 + 0.08 * (1.0 - ease((arc.age / 0.15).min(1.0))));
        *border = BorderColor { top: BLOOD.with_alpha(0.85 * (1.0 - t * t)), ..BorderColor::all(Color::NONE) };
    }
}

fn accents(sim: Res<Sim>, me: Res<LocalPlayer>, mut edges: Query<&mut BorderColor, With<TeamAccent>>) {
    let color = sim.0.soldier(me.0).map_or(DIM, |s| team_color(&sim.0, s.team));
    for mut edge in &mut edges {
        edge.set_if_neq(BorderColor::all(color));
    }
}

#[cfg(feature = "menu")]
/// The menu and the loadout screen hide the HUD.
fn hide_under_screens(
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
    #[cfg(feature = "shop_ui")] shop: Res<crate::shop_ui::ShopOpen>,
    #[cfg(feature = "scoreboard")] board: Res<crate::scoreboard::ScoreboardOpen>,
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
    #[cfg(feature = "scoreboard")]
    {
        hidden |= board.0;
    }
    root.set_if_neq(if hidden { Visibility::Hidden } else { Visibility::Inherited });
}

fn soldier_only(sim: Res<Sim>, me: Res<LocalPlayer>, mut panels: Query<&mut Visibility, With<SoldierOnly>>) {
    let shown = if sim.0.soldier(me.0).is_some() { Visibility::Inherited } else { Visibility::Hidden };
    for mut v in &mut panels {
        v.set_if_neq(shown);
    }
}

#[allow(clippy::too_many_arguments)]
fn overlay(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    flash: Res<Flash>,
    sup: Res<Suppression>,
    mut vignette: Single<&mut BackgroundGradient, With<Vignette>>,
    mut shade: Single<&mut Visibility, With<DeathShade>>,
    mut white: Single<&mut BackgroundColor, With<FlashWhite>>,
    mut respawn: Single<&mut Text, With<RespawnText>>,
    mut label: Single<&mut Text, (With<RespawnLabel>, Without<RespawnText>)>,
    mut goals: Single<&mut Text, (With<RespawnGoals>, Without<RespawnText>, Without<RespawnLabel>)>,
    mut killer: Single<(&mut Text, &mut TextColor), (With<RespawnKiller>, Without<RespawnText>, Without<RespawnLabel>, Without<RespawnGoals>)>,
    profile: Res<crate::progress::Profile>,
) {
    let Some(s) = sim.0.soldier(me.0) else {
        shade.set_if_neq(Visibility::Hidden);
        return;
    };
    // Pinned down: the edges darken a little. The screen pass blurs and drains them, so the middle stays readable.
    let pinned = sup.level;
    let dark = pinned * 0.45 + sup.snap * 0.15;
    vignette.0 = vec![Gradient::Radial(RadialGradient::new(
        UiPosition::CENTER,
        RadialGradientShape::FarthestCorner,
        vec![
            ColorStop::percent(Color::BLACK.with_alpha(0.0), 55.0 - 12.0 * pinned),
            ColorStop::percent(Color::BLACK.with_alpha(dark * 0.5), 80.0 - 6.0 * pinned),
            ColorStop::percent(Color::BLACK.with_alpha(dark), 100.0),
        ],
    ))];
    white.0 = Color::WHITE.with_alpha((s.flashed / 1.2).min(0.9));
    shade.set_if_neq(if s.alive { Visibility::Hidden } else { Visibility::Inherited });
    let w = &sim.0;
    let (top, big) = if w.round_over_in > 0.0 {
        ("ROUND OVER".to_string(), "BACK NEXT ROUND".to_string())
    } else if s.respawn_in > 0.0 {
        ("YOU ARE DOWN".to_string(), format!("RESPAWN IN {:.0}", s.respawn_in.ceil()))
    } else {
        ("HELD FOBS HEAL AND REARM".to_string(), "CLICK TO RESPAWN AT BASE".to_string())
    };
    label.set_if_neq(Text::new(top));
    respawn.set_if_neq(Text::new(big));
    let (by, color) = match &flash.killed_by {
        Some((by, color)) if w.round_over_in <= 0.0 => (by.clone(), *color),
        _ => (String::new(), INK),
    };
    killer.0.set_if_neq(Text::new(by));
    killer.1.set_if_neq(TextColor(color.mix(&Color::WHITE, 0.35)));
    if !s.alive {
        goals.set_if_neq(Text::new(crate::progress::goals(&profile, s.weapon.kind)));
    }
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

/// The round banner's text, colour and size while it is up.
struct Shown {
    title: String,
    reason: String,
    color: Color,
    size: f32,
}

/// Who won the round, why, and when the next one starts. After the half it tells the player the new side.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn banner(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    flash: Res<Flash>,
    time: Res<Time>,
    band: Single<(&mut Visibility, &mut BackgroundGradient, &mut UiTransform), (With<RoundBanner>, Without<BandLine>)>,
    mut lines: Query<&mut BackgroundGradient, (With<BandLine>, Without<RoundBanner>)>,
    mut title: Single<(&mut Text, &mut TextColor, &mut TextFont), With<RoundText>>,
    mut reason: Single<(&mut Text, &mut TextColor), (With<RoundReason>, Without<RoundText>)>,
    mut shown: Local<Option<Shown>>,
    mut t: Local<f32>,
) {
    let w = &sim.0;
    let switched = rules::half_time(w) && w.round_over_in <= 0.0 && w.freeze_left > 0.0;
    // The scoreboard shows the match result.
    let winner = flash.round_winner.filter(|_| w.round_over_in > 0.0 && !rules::match_decided(w));
    let mine = w.soldier(me.0).map(|s| s.team);
    let now = if let Some(winner) = winner {
        let held = |t: Team| (0..rules::FOBS).filter(|&k| rules::owner(w, k) == Some(t)).count();
        let why = if held(winner) == rules::FOBS { "EVERY FOB TAKEN".to_string() } else { format!("TIME RAN OUT   FOBS {} : {}", held(winner), held(winner.other())) };
        let next = if rules::half_time(w) { "HALF TIME   SIDES SWITCH" } else { "NEXT ROUND" };
        Some(Shown {
            title: format!("{} WIN THE ROUND", rules::team_name(w, winner)),
            reason: format!("{why}   {next} IN {:.0}", w.round_over_in.ceil()),
            color: team_color(w, winner),
            size: 52.0,
        })
    } else if let Some(team) = mine.filter(|_| switched) {
        let role = if team == w.attackers { "RED TEAM" } else { "BLUE TEAM" };
        let base = if team == w.attackers { "LEFT" } else { "RIGHT" };
        Some(Shown { title: "SIDES SWITCHED".into(), reason: format!("YOU ARE NOW {role}   YOUR BASE IS ON THE {base}"), color: team_color(w, team), size: 68.0 })
    } else if mine.is_some() && w.freeze_left > 0.0 {
        let round = w.score[0] + w.score[1] + 1;
        Some(Shown { title: Place::of(w.map.seed).plan().name.into(), reason: format!("ROUND {round}"), color: INK, size: 60.0 })
    } else {
        None
    };
    approach(&mut t, now.is_some(), time.delta_secs(), if now.is_some() { 0.3 } else { 0.45 });
    if now.is_some() {
        *shown = now;
    }
    let (mut visible, mut gradient, mut transform) = band.into_inner();
    let Some(content) = shown.as_ref().filter(|_| *t > 0.0) else {
        visible.set_if_neq(Visibility::Hidden);
        return;
    };
    visible.set_if_neq(Visibility::Inherited);
    let a = ease(*t);
    let across = |color: Color, peak: f32| {
        BackgroundGradient::from(LinearGradient::to_right(vec![
            ColorStop::percent(color.with_alpha(0.0), 0.0),
            ColorStop::percent(color.with_alpha(peak * a), 50.0),
            ColorStop::percent(color.with_alpha(0.0), 100.0),
        ]))
    };
    *gradient = across(PANEL, 0.85);
    for mut line in &mut lines {
        *line = across(content.color, 0.9);
    }
    transform.translation = Val2::px(0.0, -16.0 * (1.0 - a));
    title.0.set_if_neq(Text::new(content.title.clone()));
    title.1.0 = content.color.with_alpha(a);
    title.2.font_size = FontSize::Px(content.size);
    reason.0.set_if_neq(Text::new(content.reason.clone()));
    reason.1.0 = DIM.with_alpha(DIM.alpha() * a);
}

/// The round's best player of the winning team, by score.
struct Mvp {
    name: String,
    kills: u32,
    deaths: u32,
    score: u32,
    color: Color,
    /// Who was best at what this round, under the card.
    highlights: Vec<crate::highlights::Highlight>,
}

/// Rebuilt every frame while it shows, so it can fade as a whole.
fn mvp(
    mut commands: Commands,
    sim: Res<Sim>,
    flash: Res<Flash>,
    time: Res<Time>,
    highlights: Res<crate::highlights::Highlights>,
    card: Single<(Entity, &mut MvpCard, &mut Node)>,
    mut best: Local<Option<Mvp>>,
) {
    let w = &sim.0;
    let winner = flash.round_winner.filter(|_| w.round_over_in > 0.0 && !rules::match_decided(w));
    let now = winner.and_then(|team| w.soldiers.iter().filter(|s| s.team == team).max_by_key(|s| (s.score, s.kills)));
    if let Some(s) = now {
        let highlights = crate::highlights::best(w, &highlights, false, |t| team_color(w, t));
        *best = Some(Mvp { name: s.name.clone(), kills: s.kills, deaths: s.deaths, score: s.score, color: team_color(w, s.team), highlights });
    }
    let (entity, mut card, mut node) = card.into_inner();
    approach(&mut card.0, now.is_some(), time.delta_secs(), if now.is_some() { 0.35 } else { 0.45 });
    let Some(mvp) = best.as_ref().filter(|_| card.0 > 0.0) else {
        node.display = Display::None;
        return;
    };
    node.display = Display::Flex;
    let rise = 14.0 * (1.0 - ease(card.0));
    commands.entity(entity).despawn_children().with_children(|p| {
        p.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                min_width: px(320),
                padding: UiRect::new(px(40), px(40), px(12), px(16)),
                border: UiRect::top(px(2)),
                row_gap: px(2),
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(mvp.color),
            UiTransform::from_translation(Val2::px(0.0, rise)),
        ))
        .with_children(|p| {
            p.spawn((text("ROUND MVP", 11.0, mvp.color), LetterSpacing::Px(3.0)));
            p.spawn(text(mvp.name.clone(), 32.0, INK));
            p.spawn(Node { column_gap: px(32), margin: UiRect::top(px(8)), ..default() }).with_children(|p| {
                for (value, label) in [(mvp.kills, "KILLS"), (mvp.deaths, "DEATHS"), (mvp.score, "SCORE")] {
                    p.spawn(Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, ..default() }).with_children(|p| {
                        p.spawn(text(value.to_string(), 24.0, INK));
                        p.spawn(caps(label, 10.0, DIM));
                    });
                }
            });
        });
        p.spawn((Node::default(), UiTransform::from_translation(Val2::px(0.0, rise * 1.6)))).with_children(|p| crate::highlights::cards(p, &mvp.highlights));
    });
}

#[allow(clippy::type_complexity)]
fn mvp_fade(
    card: Single<(Entity, &MvpCard)>,
    children: Query<&Children>,
    mut colors: Query<(Option<&mut TextColor>, Option<&mut BackgroundColor>, Option<&mut BorderColor>, Option<&mut TextShadow>)>,
) {
    let (entity, card) = *card;
    if card.0 > 0.0 && card.0 < 1.0 {
        crate::fade_tree(entity, ease(card.0), &children, &mut colors);
    }
}

/// Round clock, where to buy, and what is going on at the FOB the player stands in.
#[allow(clippy::too_many_arguments)]
fn objective(
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    mut clock_text: Single<(&mut Text, &mut TextColor), With<ClockText>>,
    mut buy: Single<&mut Visibility, (With<BuyHint>, Without<ObjectiveBar>)>,
    mut line: Single<&mut Text, (With<ObjectiveText>, Without<ClockText>)>,
    mut bar: Single<&mut Visibility, With<ObjectiveBar>>,
    mut bar_fill: Single<&mut Node, With<ObjectiveFill>>,
) {
    let w = &sim.0;
    let (value, color) = match () {
        _ if w.freeze_left > 0.0 => (clock(w.round_left), DIM),
        _ if w.round_left <= 0.0 => ("OVERTIME".to_string(), RUST),
        _ => (clock(w.round_left), INK),
    };
    clock_text.0.set_if_neq(Text::new(value));
    clock_text.1.0 = color;

    if let Some(eye) = w.spectator(me.0) {
        let strike = if eye.strike_in > 0.0 { format!("ARTILLERY IN {}", clock(eye.strike_in)) } else { "ARTILLERY READY   CLICK TO FIRE".to_string() };
        buy.set_if_neq(Visibility::Hidden);
        line.set_if_neq(Text::new(format!("SPECTATING   A D W S MOVE   {strike}")));
        bar.set_if_neq(Visibility::Hidden);
        return;
    }
    let Some(s) = w.soldier(me.0).filter(|s| s.alive) else {
        let saved = w.soldier(me.0).filter(|s| s.revive > 0.0);
        let helper = rules::revivals(w).into_iter().find(|&(_, p)| p == me.0).and_then(|(r, _)| w.soldier(r));
        buy.set_if_neq(Visibility::Hidden);
        line.set_if_neq(Text::new(helper.map_or(String::new(), |r| format!("{} IS REVIVING YOU", r.name.to_uppercase()))));
        bar.set_if_neq(if saved.is_some() { Visibility::Inherited } else { Visibility::Hidden });
        bar_fill.width = percent(saved.map_or(0.0, |s| s.revive) * 100.0);
        return;
    };
    buy.set_if_neq(if rules::can_buy(w, s) { Visibility::Inherited } else { Visibility::Hidden });

    let mut progress = None;
    let value = if w.freeze_left > 0.0 {
        format!("TAKE THE FOBS   GO IN {:.0}", w.freeze_left.ceil())
    } else if let Some(k) = rules::fob_at(&w.map, s.pos) {
        let lead: i32 = w.soldiers.iter().filter(|o| o.alive && rules::fob_at(&w.map, o.pos) == Some(k)).map(|o| if o.team == s.team { 1 } else { -1 }).sum();
        let ours = if s.team == Team::Red { w.territory[k] } else { -w.territory[k] };
        let name = FOB_NAMES[k];
        progress = Some((ours + 1.0) * 0.5);
        match lead {
            0 => format!("FOB {name} CONTESTED"),
            _ if ours >= 1.0 => format!("FOB {name}   HEALS AND REARMS YOU"),
            l if l > 0 => format!("TAKING FOB {name}"),
            _ => format!("LOSING FOB {name}"),
        }
    } else {
        String::new()
    };
    let patient = rules::patient_of(w, s).and_then(|p| w.soldier(p)).filter(|_| w.freeze_left <= 0.0);
    if let Some(p) = patient {
        line.set_if_neq(Text::new(format!("HOLD E TO REVIVE {}", p.name.to_uppercase())));
        bar.set_if_neq(if p.revive > 0.0 { Visibility::Inherited } else { Visibility::Hidden });
        bar_fill.width = percent(p.revive * 100.0);
        return;
    }
    let gun = w.drops.iter().find(|d| d.pos.distance(s.pos + Vec2::Y * 10.0) < kickback_sim::drops::PICKUP_REACH);
    let manned = |k: usize| w.soldiers.iter().any(|o| o.alive && o.mount.as_ref().is_some_and(|m| m.at as usize == k));
    let post = (0..w.emplacements.len()).find(|&k| !manned(k) && w.emplacements[k].pos(&w.map).distance(s.pos) < kickback_sim::emplacements::MAN_REACH);
    let value = match (gun, post, &s.mount) {
        _ if !value.is_empty() => value,
        (_, _, Some(m)) => format!("E  LEAVE {}", m.gun.kind.stats().name.to_uppercase()),
        (Some(d), _, _) => format!("E  TAKE {}", d.weapon.kind.stats().name.to_uppercase()),
        (_, Some(k), _) => format!("E  MAN {}", w.emplacements[k].kind.stats().name.to_uppercase()),
        _ => value,
    };
    line.set_if_neq(Text::new(value));
    bar.set_if_neq(if progress.is_some() { Visibility::Inherited } else { Visibility::Hidden });
    bar_fill.width = percent(progress.unwrap_or(0.0) * 100.0);
}

/// Places the FOB badges along the strip and colours them by who holds them. A FOB being fought over blinks.
#[allow(clippy::type_complexity)]
fn fob_strip(
    sim: Res<Sim>,
    local: Res<LocalPlayer>,
    free: Res<FreeLook>,
    time: Res<Time>,
    mut badges: Query<(&FobBadge, &mut Node, &mut BackgroundColor, &mut BorderColor), (Without<FobFill>, Without<YouMarker>)>,
    mut fills: Query<(&FobFill, &mut Node, &mut BackgroundColor), (Without<FobBadge>, Without<YouMarker>)>,
    you: Single<(&mut Node, &mut Visibility), (With<YouMarker>, Without<FobBadge>, Without<FobFill>)>,
) {
    let w = &sim.0;
    let along = |x: f32| (x / w.map.width).clamp(0.0, 1.0) * STRIP_WIDTH;
    let me = w.soldier(local.0);
    let holder_color = |c: f32| team_color(w, if c > 0.0 { Team::Red } else { Team::Blue });
    let blink = (time.elapsed_secs() * 6.0).sin() > 0.0;
    for (badge, mut node, mut bg, mut border) in &mut badges {
        let k = badge.0;
        let c = w.territory[k];
        node.left = px(along(w.map.fobs[k].x) - BADGE * 0.5);
        bg.0 = if c.abs() >= 1.0 { holder_color(c).with_alpha(0.9) } else { PANEL.mix(&holder_color(c).with_alpha(0.6), c.abs()) };
        let teams: Vec<Team> = w.soldiers.iter().filter(|s| s.alive && rules::fob_at(&w.map, s.pos) == Some(k)).map(|s| s.team).collect();
        let fought = teams.contains(&Team::Red) && teams.contains(&Team::Blue);
        *border = BorderColor::all(if fought && blink { BLOOD } else { Color::NONE });
    }
    for (f, mut node, mut bg) in &mut fills {
        let c = w.territory[f.0];
        node.width = percent(c.abs() * 100.0);
        bg.0 = holder_color(c);
    }
    let (mut node, mut vis) = you.into_inner();
    // A spectator is where the camera looks.
    let at = me.filter(|s| s.alive).map(|s| s.pos.x).or(free.0.filter(|_| w.spectator(local.0).is_some()).map(|p| p.x));
    match at {
        Some(x) => {
            node.left = px(along(x) - 1.0);
            vis.set_if_neq(Visibility::Inherited);
        }
        None => {
            vis.set_if_neq(Visibility::Hidden);
        }
    }
}


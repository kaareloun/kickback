use bevy::{prelude::*, text::LetterSpacing};
use kickback_sim::{
    Soldier, Team,
    rules::{self, MAX_PER_TEAM},
};

use crate::{
    LocalPlayer, Sim,
    progress::{self, Profile, Round},
};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const FAINT: Color = Color::srgba(0.93, 0.92, 0.88, 0.32);
/// Darkens every other row. Light overlays blend too bright in linear colour.
const STRIPE: Color = Color::srgba(0.0, 0.0, 0.0, 0.28);
const RUST: Color = Color::srgb(0.84, 0.38, 0.27);
const SLATE: Color = Color::srgb(0.5, 0.62, 0.84);
const PANEL: Color = Color::srgba(0.025, 0.03, 0.04, 0.72);
const BACKDROP: Color = Color::srgba(0.02, 0.025, 0.03, 0.6);
const SHADOW: TextShadow = TextShadow { offset: Vec2::new(0.0, 1.5), color: Color::srgba(0.0, 0.0, 0.0, 0.6) };

const COLUMN_WIDTH: f32 = 510.0;
const STAT_WIDTH: f32 = 58.0;
const RANK_WIDTH: f32 = 34.0;
const ROW_HEIGHT: f32 = 32.0;
const OPEN_TIME: f32 = 0.16;
const CLOSE_TIME: f32 = 0.12;

pub struct ScoreboardPlugin;

impl Plugin for ScoreboardPlugin {
    fn build(&self, app: &mut App) {
        let demo = std::env::var("KICKBACK_SCOREBOARD_DEMO").is_ok_and(|v| v == "1");
        app.insert_resource(Demo(demo)).init_resource::<ScoreboardOpen>().add_systems(Startup, setup).add_systems(Update, (show, fade).chain());
    }
}

/// `KICKBACK_SCOREBOARD_DEMO=1` keeps the board open, for `--shot` (no keyboard there).
#[derive(Resource)]
struct Demo(bool);

#[derive(Resource, Default)]
pub struct ScoreboardOpen(pub bool);

/// How far the board has faded in, 0 to 1.
#[derive(Component)]
struct Board(f32);

fn setup(mut commands: Commands) {
    commands.spawn((
        Board(0.0),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            row_gap: px(24),
            display: Display::None,
            ..default()
        },
        BackgroundColor(Color::NONE),
        GlobalZIndex(90),
    ));
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

#[allow(clippy::too_many_arguments)]
fn show(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    demo: Res<Demo>,
    time: Res<Time>,
    mut board_open: ResMut<ScoreboardOpen>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    (profile, round, highlights): (Res<Profile>, Res<Round>, Res<crate::highlights::Highlights>),
    board: Single<(Entity, &mut Board, &mut Node, &mut BackgroundColor)>,
) {
    let (entity, mut board, mut node, mut backdrop) = board.into_inner();
    let w = &sim.0;
    let match_over = rules::match_decided(w) && w.round_over_in > 0.0;
    // Tab picks the flag style while the panel is open.
    let open = demo.0 || match_over || (keys.pressed(KeyCode::Tab) && !rules::making(w, me.0));
    board_open.0 = open;
    let step = time.delta_secs() / if open { OPEN_TIME } else { -CLOSE_TIME };
    board.0 = (board.0 + step).clamp(0.0, 1.0);
    let shown = board.0 > 0.0;
    if node.display != if shown { Display::Flex } else { Display::None } {
        node.display = if shown { Display::Flex } else { Display::None };
    }
    if !shown {
        return;
    }
    let a = ease(board.0);
    backdrop.0 = BACKDROP.with_alpha(BACKDROP.alpha() * a);
    let rise = Val2::px(0.0, 18.0 * (1.0 - a));
    // Rebuilt every frame while open: a few dozen nodes, and no state to keep in sync.
    commands.entity(entity).despawn_children().with_children(|p| {
        if match_over {
            p.spawn((Node::default(), UiTransform::from_translation(rise))).with_children(|p| result(p, w));
            let best = crate::highlights::best(w, &highlights, true, |t| role(w, t).0);
            p.spawn((Node::default(), UiTransform::from_translation(rise))).with_children(|p| crate::highlights::cards(p, &best));
        }
        p.spawn((Node { column_gap: px(40), ..default() }, UiTransform::from_translation(rise))).with_children(|p| {
            for team in [Team::Red, Team::Blue] {
                let mut players: Vec<&Soldier> = w.soldiers.iter().filter(|s| s.team == team).collect();
                players.sort_by_key(|s| (std::cmp::Reverse(s.score), s.deaths));
                p.spawn((
                    Node { width: px(COLUMN_WIDTH), flex_direction: FlexDirection::Column, padding: UiRect::new(px(20), px(20), px(16), px(18)), border: UiRect::top(px(3)), ..default() },
                    BackgroundColor(PANEL),
                    BorderColor::all(role(w, team).0),
                ))
                .with_children(|p| column(p, w, team, &players, me.0));
            }
        });
        // The round's XP card sits under the teams, not on top of them.
        if w.round_over_in > 0.0 {
            p.spawn((Node::default(), UiTransform::from_translation(rise))).with_children(|p| progress::round_summary(p, &profile, &round));
        }
    });
}

/// Runs after `show` has rebuilt the board, so the colours it fades are fresh.
fn fade(
    board: Single<(Entity, &Board)>,
    children: Query<&Children>,
    mut colors: Query<(Option<&mut TextColor>, Option<&mut BackgroundColor>, Option<&mut BorderColor>, Option<&mut TextShadow>)>,
) {
    let (entity, board) = *board;
    if board.0 > 0.0 && board.0 < 1.0 {
        crate::fade_tree(entity, ease(board.0), &children, &mut colors);
    }
}

/// The match winner and final score, above the player lists until the next match starts.
fn result(p: &mut ChildSpawnerCommands, world: &kickback_sim::World) {
    let winner = if world.score[0] >= world.score[1] { Team::Red } else { Team::Blue };
    let (accent, name) = role(world, winner);
    let [red, blue] = world.score;
    p.spawn(Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(10), ..default() }).with_children(|p| {
        p.spawn(caps("MATCH OVER", 14.0, DIM, 4.0));
        p.spawn(caps(format!("{name} WIN"), 48.0, accent, 3.0));
        p.spawn(text(format!("{red}  :  {blue}"), 56.0, INK));
        p.spawn(caps(format!("NEW MATCH IN {:.0}", world.round_over_in.ceil()), 13.0, FAINT, 2.4));
    });
}

fn role(world: &kickback_sim::World, team: Team) -> (Color, String) {
    (if team == world.attackers { RUST } else { SLATE }, rules::team_name(world, team).to_string())
}

fn column(p: &mut ChildSpawnerCommands, world: &kickback_sim::World, team: Team, players: &[&Soldier], me: u32) {
    let score = world.score[team.index()];
    let (accent, name) = role(world, team);
    p.spawn(Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::FlexEnd, ..default() })
        .with_children(|p| {
            p.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(4), ..default() }).with_children(|p| {
                p.spawn(caps(name, 22.0, accent, 3.0));
                p.spawn(caps(format!("{} / {MAX_PER_TEAM}", players.len()), 12.0, DIM, 1.6));
            });
            p.spawn(text(score.to_string(), 56.0, INK));
        });
    p.spawn(Node { padding: UiRect::new(px(38), px(8), px(0), px(0)), margin: UiRect::top(px(12)), ..row_node() }).with_children(|p| {
        p.spawn((Node { width: px(RANK_WIDTH), margin: UiRect::right(px(10)), ..default() }, children![caps("RANK", 11.0, FAINT, 1.6)]));
        p.spawn((Node { flex_grow: 1.0, ..default() }, children![caps("PLAYER", 11.0, FAINT, 1.6)]));
        for label in ["SCORE", "K", "D", "PING"] {
            p.spawn(stat_cell(caps(label, 11.0, FAINT, 1.6)));
        }
    });
    for (rank, soldier) in players.iter().enumerate() {
        let mine = soldier.id == me;
        let stripe = if rank % 2 == 1 { STRIPE } else { Color::NONE };
        p.spawn((row_node(), BackgroundColor(if mine { accent.with_alpha(0.08) } else { stripe })))
            .with_children(|p| {
                p.spawn((Node { width: px(2), height: percent(100), margin: UiRect::right(px(10)), ..default() }, BackgroundColor(if mine { accent } else { Color::NONE })));
                p.spawn(Node { flex_grow: 1.0, align_items: AlignItems::Center, column_gap: px(10), ..default() })
                    .with_children(|p| {
                        p.spawn((Node { width: px(16), ..default() }, children![text((rank + 1).to_string(), 12.0, FAINT)]));
                        p.spawn(Node { width: px(RANK_WIDTH), ..default() }).with_children(|p| {
                            if soldier.rank > 0 {
                                p.spawn(progress::rank_badge(soldier.rank, 11.0));
                            }
                        });
                        p.spawn(text(soldier.name.clone(), 17.0, INK));
                        if soldier.is_bot {
                            p.spawn(caps("BOT", 10.0, FAINT, 1.6));
                        }
                    });
                p.spawn(stat_cell(text(soldier.score.to_string(), 17.0, INK)));
                p.spawn(stat_cell(text(soldier.kills.to_string(), 17.0, DIM)));
                p.spawn(stat_cell(text(soldier.deaths.to_string(), 17.0, DIM)));
                p.spawn(stat_cell(text("-", 17.0, FAINT)));
            });
    }
}

fn row_node() -> Node {
    Node { height: px(ROW_HEIGHT), align_items: AlignItems::Center, padding: UiRect::right(px(8)), ..default() }
}

fn stat_cell(content: impl Bundle) -> impl Bundle {
    (Node { width: px(STAT_WIDTH), justify_content: JustifyContent::FlexEnd, ..default() }, children![content])
}

fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), crate::ui_font(size), TextColor(color), SHADOW)
}

fn caps(value: impl Into<String>, size: f32, color: Color, spacing: f32) -> impl Bundle {
    (text(value, size, color), LetterSpacing::Px(spacing))
}

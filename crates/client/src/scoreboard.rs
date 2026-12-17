use bevy::{prelude::*, text::LetterSpacing};
use kickback_sim::{
    Soldier, Team,
    rules::{self, MAX_PER_TEAM},
};

use crate::{LocalPlayer, Sim};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.5);
const FAINT: Color = Color::srgba(0.93, 0.92, 0.88, 0.32);
const LINE: Color = Color::srgba(0.93, 0.92, 0.88, 0.1);
const RUST: Color = Color::srgb(0.78, 0.34, 0.24);
const SLATE: Color = Color::srgb(0.47, 0.58, 0.76);
const BACKDROP: Color = Color::srgba(0.02, 0.025, 0.03, 0.78);
const SHADOW: TextShadow = TextShadow { offset: Vec2::new(0.0, 1.5), color: Color::srgba(0.0, 0.0, 0.0, 0.6) };

const COLUMN_WIDTH: f32 = 440.0;
const STAT_WIDTH: f32 = 60.0;
const ROW_HEIGHT: f32 = 30.0;

pub struct ScoreboardPlugin;

impl Plugin for ScoreboardPlugin {
    fn build(&self, app: &mut App) {
        let demo = std::env::var("KICKBACK_SCOREBOARD_DEMO").is_ok_and(|v| v == "1");
        app.insert_resource(Demo(demo)).init_resource::<ScoreboardOpen>().add_systems(Startup, setup).add_systems(Update, show);
    }
}

/// `KICKBACK_SCOREBOARD_DEMO=1` keeps the board open, for `--shot` (no keyboard there).
#[derive(Resource)]
struct Demo(bool);

#[derive(Resource, Default)]
pub struct ScoreboardOpen(pub bool);

#[derive(Component)]
struct Board;

fn setup(mut commands: Commands) {
    commands.spawn((
        Board,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            row_gap: px(36),
            display: Display::None,
            ..default()
        },
        BackgroundColor(BACKDROP),
        GlobalZIndex(90),
    ));
}

fn show(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    demo: Res<Demo>,
    mut board_open: ResMut<ScoreboardOpen>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    board: Single<(Entity, &mut Node), With<Board>>,
) {
    let (entity, mut node) = board.into_inner();
    let w = &sim.0;
    let match_over = rules::match_decided(w) && w.round_over_in > 0.0;
    let open = demo.0 || match_over || keys.pressed(KeyCode::Tab);
    board_open.0 = open;
    node.display = if open { Display::Flex } else { Display::None };
    if !open {
        return;
    }
    // Rebuilt every frame while open: a few dozen nodes, and no state to keep in sync.
    commands.entity(entity).despawn_children().with_children(|p| {
        if match_over {
            result(p, w);
        }
        p.spawn(Node { column_gap: px(64), ..default() }).with_children(|p| {
            for team in [Team::Red, Team::Blue] {
                let mut players: Vec<&Soldier> = w.soldiers.iter().filter(|s| s.team == team).collect();
                players.sort_by_key(|s| (std::cmp::Reverse(s.score), s.deaths));
                p.spawn(Node { width: px(COLUMN_WIDTH), flex_direction: FlexDirection::Column, ..default() })
                    .with_children(|p| column(p, w, team, &players, me.0));
            }
        });
    });
}

/// The match winner and final score, above the player lists until the next match starts.
fn result(p: &mut ChildSpawnerCommands, world: &kickback_sim::World) {
    let winner = if world.score[0] >= world.score[1] { Team::Red } else { Team::Blue };
    let (accent, name) = role(world, winner);
    let [red, blue] = world.score;
    p.spawn(Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(10), ..default() }).with_children(|p| {
        p.spawn(caps("MATCH OVER", 14.0, DIM, 4.0));
        p.spawn(caps(format!("{name} WIN"), 52.0, accent, 3.0));
        p.spawn(text(format!("{red}  :  {blue}"), 72.0, INK));
        p.spawn(caps(format!("NEW MATCH IN {:.0}", world.round_over_in.ceil()), 13.0, FAINT, 2.4));
    });
}

fn role(world: &kickback_sim::World, team: Team) -> (Color, String) {
    (if team == world.attackers { RUST } else { SLATE }, rules::team_name(world, team))
}

fn column(p: &mut ChildSpawnerCommands, world: &kickback_sim::World, team: Team, players: &[&Soldier], me: u32) {
    let score = world.score[team.index()];
    let (accent, name) = role(world, team);
    p.spawn(Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::FlexEnd, ..default() })
        .with_children(|p| {
            p.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(4), ..default() }).with_children(|p| {
                p.spawn(caps(name, 15.0, accent, 3.0));
                let motto = &world.banners[team.index()].motto;
                if !motto.is_empty() {
                    p.spawn(caps(format!("\"{motto}\""), 12.0, INK, 1.6));
                }
                p.spawn(caps(format!("{} / {MAX_PER_TEAM}", players.len()), 12.0, DIM, 1.6));
            });
            p.spawn(text(score.to_string(), 44.0, INK));
        });
    p.spawn((Node { height: px(2), margin: UiRect::vertical(px(10)), ..default() }, BackgroundColor(accent)));
    p.spawn(Node { padding: UiRect::new(px(12), px(8), px(0), px(0)), ..row_node() }).with_children(|p| {
        p.spawn((Node { flex_grow: 1.0, ..default() }, children![caps("PLAYER", 11.0, FAINT, 1.6)]));
        for label in ["SCORE", "K", "D", "PING"] {
            p.spawn(stat_cell(caps(label, 11.0, FAINT, 1.6)));
        }
    });
    for soldier in players {
        let mine = soldier.id == me;
        p.spawn((Node { height: px(1), ..default() }, BackgroundColor(LINE)));
        p.spawn((row_node(), BackgroundColor(if mine { accent.with_alpha(0.12) } else { Color::NONE })))
            .with_children(|p| {
                p.spawn((Node { width: px(2), height: percent(100), margin: UiRect::right(px(10)), ..default() }, BackgroundColor(if mine { accent } else { Color::NONE })));
                p.spawn(Node { flex_grow: 1.0, align_items: AlignItems::Baseline, column_gap: px(10), ..default() })
                    .with_children(|p| {
                        p.spawn(text(soldier.name.clone(), 16.0, INK));
                        if soldier.is_bot {
                            p.spawn(caps("BOT", 10.0, FAINT, 1.6));
                        }
                    });
                p.spawn(stat_cell(text(soldier.score.to_string(), 16.0, INK)));
                p.spawn(stat_cell(text(soldier.kills.to_string(), 16.0, DIM)));
                p.spawn(stat_cell(text(soldier.deaths.to_string(), 16.0, DIM)));
                p.spawn(stat_cell(text("-", 16.0, FAINT)));
            });
    }
    p.spawn((Node { height: px(1), ..default() }, BackgroundColor(LINE)));
}

fn row_node() -> Node {
    Node { height: px(ROW_HEIGHT), align_items: AlignItems::Center, padding: UiRect::right(px(8)), ..default() }
}

fn stat_cell(content: impl Bundle) -> impl Bundle {
    (Node { width: px(STAT_WIDTH), justify_content: JustifyContent::FlexEnd, ..default() }, children![content])
}

fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), TextFont::from_font_size(size), TextColor(color), SHADOW)
}

fn caps(value: impl Into<String>, size: f32, color: Color, spacing: f32) -> impl Bundle {
    (text(value, size, color), LetterSpacing::Px(spacing))
}

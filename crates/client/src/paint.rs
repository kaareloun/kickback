//! The flag panel. After a round win the best player of the winning team picks the team's flag for the next
//! round: one of a few premade patterns in one of a few colours, always on the team's own cloth.

use bevy::{prelude::*, text::LetterSpacing};
use kickback_sim::{
    net::ClientMsg,
    rules::{self, Banner, FLAG_COLORS, FLAG_STYLES},
};

use crate::{
    LocalPlayer, Sim,
    fx::{FLAG_COLORS as INKS, flag_mark},
    net_client::{NetStatus, ToServer},
};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const RUST: Color = Color::srgb(0.62, 0.16, 0.1);
const SLATE: Color = Color::srgb(0.16, 0.26, 0.55);
const PANEL: Color = Color::srgba(0.025, 0.03, 0.04, 0.8);
/// Team colours for the panel edge, brighter than the flag cloth.
const RUST_EDGE: Color = Color::srgb(0.84, 0.38, 0.27);
const SLATE_EDGE: Color = Color::srgb(0.5, 0.62, 0.84);
/// The preview flag in cells, the same grid the cloth uses.
const COLS: usize = 33;
const ROWS: usize = 20;
const CELL: f32 = 8.0;

pub struct PaintPlugin;

impl Plugin for PaintPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Draft>().add_systems(Startup, setup).add_systems(Update, pick);
    }
}

/// The maker's own copy, so snapshots that lag behind do not undo fresh picks.
#[derive(Resource, Default)]
struct Draft {
    open: bool,
    banner: Banner,
}

#[derive(Component)]
struct Panel;

#[derive(Component)]
struct Cell(usize);

/// One dot per style or colour, so the maker sees how many there are and which is on.
#[derive(Component)]
struct Dot {
    colour: bool,
    index: u8,
}

fn caps(value: &str, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), crate::ui_font(size), TextColor(color), LetterSpacing::Px(2.4))
}

fn setup(mut commands: Commands) {
    let dots = |colour: bool, count: u8| {
        (Node { column_gap: px(6), ..default() }, Children::spawn(SpawnIter((0..count).map(move |index| (Dot { colour, index }, Node { width: px(8), height: px(8), ..default() }, BackgroundColor(DIM))))))
    };
    commands
        .spawn((
            Panel,
            // A card on the right, clear of the round banner in the middle and the HUD at the bottom.
            Node {
                position_type: PositionType::Absolute,
                right: px(36),
                top: px(170),
                padding: UiRect::new(px(22), px(22), px(16), px(22)),
                border: UiRect::top(px(2)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(14),
                display: Display::None,
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(INK),
            GlobalZIndex(80),
        ))
        .with_children(|p| {
            p.spawn(caps("YOUR TEAM FLAG FOR NEXT ROUND", 11.0, DIM));
            p.spawn((Node { width: percent(100), height: px(1), ..default() }, BackgroundColor(INK.with_alpha(0.12))));
            p.spawn((
                Node { display: Display::Grid, grid_template_columns: RepeatedGridTrack::px(COLS as u16, CELL), padding: UiRect::all(px(8)), ..default() },
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)),
            ))
            .with_children(|p| {
                for i in 0..COLS * ROWS {
                    p.spawn((Cell(i), Node { width: px(CELL), height: px(CELL), ..default() }, BackgroundColor(RUST)));
                }
            });
            for (key, what, colour, count) in [("TAB", "STYLE", false, FLAG_STYLES), ("C", "COLOUR", true, FLAG_COLORS)] {
                p.spawn(Node { column_gap: px(12), align_items: AlignItems::Center, ..default() }).with_children(|p| {
                    p.spawn((Node { padding: UiRect::axes(px(8), px(3)), ..default() }, BackgroundColor(INK.with_alpha(0.12)), children![caps(key, 11.0, INK)]));
                    p.spawn((caps(what, 11.0, DIM), Node { width: px(70), ..default() }));
                    p.spawn(dots(colour, count));
                });
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn pick(
    mut sim: ResMut<Sim>,
    me: Res<LocalPlayer>,
    keys: Res<ButtonInput<KeyCode>>,
    online: Option<Res<NetStatus>>,
    mut to_server: MessageWriter<ToServer>,
    mut draft: ResMut<Draft>,
    panel: Single<(&mut Node, &mut BorderColor), With<Panel>>,
    mut cells: Query<(&Cell, &mut BackgroundColor), Without<Dot>>,
    mut dots: Query<(&Dot, &mut BackgroundColor), Without<Cell>>,
) {
    let world = &sim.0;
    let team = world.soldier(me.0).map(|s| s.team).filter(|_| rules::making(world, me.0));
    let (mut node, mut edge) = panel.into_inner();
    node.display = if team.is_some() { Display::Flex } else { Display::None };
    let Some(team) = team else {
        draft.open = false;
        return;
    };
    let attackers = team == world.attackers;
    if !draft.open {
        draft.banner = world.banners[team.index()];
        draft.open = true;
    }
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let turn = |value: u8, count: u8| if shift { (value + count - 1) % count } else { (value + 1) % count };
    let before = draft.banner;
    if keys.just_pressed(KeyCode::Tab) {
        draft.banner.style = turn(draft.banner.style, FLAG_STYLES);
    }
    if keys.just_pressed(KeyCode::KeyC) {
        draft.banner.color = turn(draft.banner.color, FLAG_COLORS);
    }
    if draft.banner != before {
        rules::edit_banner(&mut sim.0, me.0, draft.banner);
        if online.is_some() {
            to_server.write(ToServer(ClientMsg::Banner(draft.banner)));
        }
    }

    edge.set_if_neq(BorderColor::all(if attackers { RUST_EDGE } else { SLATE_EDGE }));
    let cloth = if attackers { RUST } else { SLATE };
    let ink = INKS[draft.banner.color as usize].truncate();
    let ink = cloth.mix(&Color::srgb(ink.x, ink.y, ink.z), 0.85);
    for (cell, mut bg) in &mut cells {
        let (u, v) = (((cell.0 % COLS) as f32 + 0.5) / COLS as f32, ((cell.0 / COLS) as f32 + 0.5) / ROWS as f32);
        bg.set_if_neq(BackgroundColor(if flag_mark(draft.banner.style, attackers, u, v) { ink } else { cloth }));
    }
    for (dot, mut bg) in &mut dots {
        let on = dot.index == if dot.colour { draft.banner.color } else { draft.banner.style };
        bg.set_if_neq(BackgroundColor(if on { INK } else { DIM.with_alpha(0.25) }));
    }
}

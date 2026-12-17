//! The banner panel. After a round win the best players of the winning team make their team's banner:
//! the first draws the flag, the second names the team, the third writes the motto.

use bevy::{
    input::keyboard::{Key, KeyboardInput},
    picking::hover::Hovered,
    prelude::*,
    text::LetterSpacing,
};
use kickback_sim::{
    net::ClientMsg,
    rules::{self, Edit, FLAG_H, FLAG_W, FlagArt, MAX_TEXT, Part},
};

use crate::{
    LocalPlayer, Sim,
    net_client::{NetStatus, ToServer},
};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const RUST: Color = Color::srgb(0.62, 0.16, 0.1);
const SLATE: Color = Color::srgb(0.16, 0.26, 0.55);
const PALE: Color = Color::srgb(0.92, 0.88, 0.8);
const CELL: f32 = 17.0;
/// Online, a drawing goes to the server at most this often while the mouse is down.
const SEND_EVERY: f32 = 0.15;

pub struct PaintPlugin;

impl Plugin for PaintPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Draft>()
            .add_systems(Startup, setup)
            .add_systems(PreUpdate, swallow_keys.after(bevy::input::InputSystems))
            .add_systems(Update, (show, draw_flag, type_text).chain());
    }
}

/// The maker's own copy, so snapshots that lag behind do not undo fresh strokes and letters.
#[derive(Resource, Default)]
struct Draft {
    open: bool,
    art: FlagArt,
    name: String,
    motto: String,
    /// The text field that takes the keys.
    typing: Option<Part>,
    unsent: bool,
    sent_at: f32,
}

#[derive(Component)]
struct Panel;

/// A section of the panel, shown to the player who makes that part.
#[derive(Component)]
struct Section(Part);

#[derive(Component)]
struct Cell(usize);

#[derive(Component)]
struct Clear;

#[derive(Component)]
struct Field(Part);

fn caps(value: &str, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), TextFont::from_font_size(size), TextColor(color), LetterSpacing::Px(2.4))
}

fn setup(mut commands: Commands) {
    let section = |part| (Section(part), Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(8), ..default() });
    let field = |part| {
        (
            Field(part),
            Hovered::default(),
            Node { width: px(FLAG_W as f32 * CELL + 12.0), padding: UiRect::axes(px(10), px(6)), ..default() },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.6)),
            children![(Text::new(""), TextFont::from_font_size(18.0), TextColor(INK), LetterSpacing::Px(2.6))],
        )
    };
    commands
        .spawn((
            Panel,
            // A card on the right, clear of the round banner in the middle and the HUD at the bottom.
            Node {
                position_type: PositionType::Absolute,
                right: px(36),
                top: px(170),
                padding: UiRect::all(px(20)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(18),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.025, 0.03, 0.72)),
            GlobalZIndex(80),
        ))
        .with_children(|p| {
            p.spawn(caps("YOUR TEAM BANNER FOR NEXT ROUND", 11.0, DIM));
            p.spawn(section(Part::Flag)).with_children(|p| {
                p.spawn(caps("DRAW THE FLAG", 16.0, INK));
                p.spawn((
                    Node { display: Display::Grid, grid_template_columns: RepeatedGridTrack::px(FLAG_W as u16, CELL), padding: UiRect::all(px(6)), ..default() },
                    BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)),
                ))
                .with_children(|p| {
                    for i in 0..FLAG_W * FLAG_H {
                        p.spawn((Cell(i), Node { width: px(CELL), height: px(CELL), ..default() }, BackgroundColor(RUST), Hovered::default()));
                    }
                });
                p.spawn(Node { column_gap: px(12), align_items: AlignItems::Center, ..default() }).with_children(|p| {
                    p.spawn(caps("LEFT PAINT   RIGHT ERASE", 11.0, DIM));
                    p.spawn((Clear, Hovered::default(), Node { padding: UiRect::axes(px(10), px(4)), ..default() }, BackgroundColor(INK.with_alpha(0.12)), children![caps("CLEAR", 11.0, INK)]));
                });
            });
            p.spawn(section(Part::Name)).with_children(|p| {
                p.spawn(caps("NAME THE TEAM", 16.0, INK));
                p.spawn(field(Part::Name));
            });
            p.spawn(section(Part::Motto)).with_children(|p| {
                p.spawn(caps("WRITE THE MOTTO", 16.0, INK));
                p.spawn(field(Part::Motto));
            });
        });
}

fn show(sim: Res<Sim>, me: Res<LocalPlayer>, mut draft: ResMut<Draft>, panel: Single<&mut Node, With<Panel>>, mut sections: Query<(&Section, &mut Node), Without<Panel>>) {
    let world = &sim.0;
    let team = world.soldier(me.0).map(|s| s.team).filter(|_| rules::making_any(world, me.0));
    panel.into_inner().display = if team.is_some() { Display::Flex } else { Display::None };
    let Some(team) = team else {
        draft.open = false;
        return;
    };
    for (section, mut node) in &mut sections {
        node.display = if rules::making(world, me.0, section.0) { Display::Flex } else { Display::None };
    }
    if !draft.open {
        let banner = &world.banners[team.index()];
        draft.art = banner.flag.unwrap_or_default();
        draft.name.clone_from(&banner.name);
        draft.motto.clone_from(&banner.motto);
        draft.typing = [Part::Name, Part::Motto].into_iter().find(|&p| rules::making(world, me.0, p));
        draft.open = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_flag(
    mut sim: ResMut<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    mouse: Res<ButtonInput<MouseButton>>,
    online: Option<Res<NetStatus>>,
    mut to_server: MessageWriter<ToServer>,
    mut draft: ResMut<Draft>,
    clear: Single<(&Hovered, &mut BackgroundColor), (With<Clear>, Without<Cell>)>,
    mut cells: Query<(&Cell, &Hovered, &mut BackgroundColor)>,
) {
    if !draft.open || !rules::making(&sim.0, me.0, Part::Flag) {
        return;
    }
    let attackers = sim.0.soldier(me.0).is_some_and(|s| s.team == sim.0.attackers);
    let ground = if attackers { RUST } else { SLATE };
    let mut changed = false;
    let (clear_hover, mut clear_bg) = clear.into_inner();
    clear_bg.0 = INK.with_alpha(if clear_hover.get() { 0.24 } else { 0.12 });
    if clear_hover.get() && mouse.just_pressed(MouseButton::Left) {
        draft.art = FlagArt::default();
        changed = true;
    }
    let want = if mouse.pressed(MouseButton::Left) { Some(true) } else if mouse.pressed(MouseButton::Right) { Some(false) } else { None };
    for (cell, hovered, mut bg) in &mut cells {
        let (byte, bit) = (cell.0 / 8, 1u8 << (cell.0 % 8));
        if hovered.get() && want.is_some_and(|on| (draft.art[byte] & bit != 0) != on) {
            draft.art[byte] ^= bit;
            changed = true;
        }
        let on = draft.art[byte] & bit != 0;
        bg.0 = if on { PALE } else { ground }.lighter(if hovered.get() { 0.06 } else { 0.0 });
    }
    if changed {
        rules::edit_banner(&mut sim.0, me.0, Edit::Flag(draft.art));
        draft.unsent = true;
    }
    let now = time.elapsed_secs();
    let drawing = want.is_some();
    if online.is_some() && draft.unsent && (!drawing || now - draft.sent_at > SEND_EVERY) {
        to_server.write(ToServer(ClientMsg::Banner(Edit::Flag(draft.art))));
        draft.unsent = false;
        draft.sent_at = now;
    }
}

/// While a field takes the keys, letters must not open the shop or mute the music.
fn swallow_keys(draft: Res<Draft>, mut keys: ResMut<ButtonInput<KeyCode>>) {
    if draft.open && draft.typing.is_some() {
        keys.reset_all();
    }
}

/// Keys go to the focused field. A click or Enter moves the focus.
#[allow(clippy::too_many_arguments)]
fn type_text(
    mut sim: ResMut<Sim>,
    me: Res<LocalPlayer>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut keys: MessageReader<KeyboardInput>,
    online: Option<Res<NetStatus>>,
    mut to_server: MessageWriter<ToServer>,
    mut draft: ResMut<Draft>,
    fields: Query<(&Field, &Hovered, &Children)>,
    mut texts: Query<&mut Text>,
) {
    let mine = |p| rules::making(&sim.0, me.0, p);
    if !draft.open || !(mine(Part::Name) || mine(Part::Motto)) {
        keys.clear();
        return;
    }
    for (field, hovered, _) in &fields {
        if hovered.get() && mouse.just_pressed(MouseButton::Left) && mine(field.0) {
            draft.typing = Some(field.0);
        }
    }
    let mut edits = Vec::new();
    for key in keys.read().filter(|k| k.state.is_pressed()) {
        let Some(part) = draft.typing else { break };
        let text = if part == Part::Name { &mut draft.name } else { &mut draft.motto };
        match &key.logical_key {
            Key::Character(c) => text.push_str(c),
            Key::Space => text.push(' '),
            Key::Backspace => {
                text.pop();
            }
            Key::Enter => {
                let other = if part == Part::Name { Part::Motto } else { Part::Name };
                if mine(other) {
                    draft.typing = Some(other);
                }
                continue;
            }
            _ => continue,
        }
        // Cleaned as the server cleans it, so what shows is what the others get. Spaces stay while typing.
        let ends_in_space = text.ends_with(' ');
        *text = rules::clean(text);
        if ends_in_space && text.len() < MAX_TEXT && !text.is_empty() {
            text.push(' ');
        }
        edits.push(if part == Part::Name { Edit::Name(text.clone()) } else { Edit::Motto(text.clone()) });
    }
    for edit in edits {
        rules::edit_banner(&mut sim.0, me.0, edit.clone());
        if online.is_some() {
            to_server.write(ToServer(ClientMsg::Banner(edit)));
        }
    }
    for (field, _, children) in &fields {
        if let Some(mut text) = children.first().and_then(|&c| texts.get_mut(c).ok()) {
            let value = if field.0 == Part::Name { &draft.name } else { &draft.motto };
            let caret = if draft.typing == Some(field.0) { "_" } else { "" };
            text.0 = format!("{value}{caret}");
        }
    }
}

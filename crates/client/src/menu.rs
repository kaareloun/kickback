use bevy::{
    input::{
        InputSystems,
        keyboard::{Key, KeyboardInput},
    },
    picking::hover::Hovered,
    ui::RelativeCursorPosition,
    prelude::*,
    text::LetterSpacing,
    window::{CursorOptions, PrimaryWindow},
};

use crate::{
    LocalPlayer, Sim,
    camera::{MainCamera, ViewWidth},
    graphics::Graphics,
    settings::Settings,
};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const FAINT: Color = Color::srgba(0.93, 0.92, 0.88, 0.16);
const RUST: Color = Color::srgb(0.84, 0.38, 0.27);
const PANEL: Color = Color::srgba(0.025, 0.03, 0.04, 0.72);
const MAX_NAME: usize = 16;
const COLUMN: f32 = 460.0;

pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        let shot = std::env::args().any(|a| a == "--shot");
        let open = !shot || std::env::var("KICKBACK_MENU_DEMO").is_ok_and(|v| v == "1");
        app.insert_resource(MenuOpen(open))
            .insert_resource(PlayerName(load_name()))
            .init_resource::<MenuNotice>()
            .insert_resource(Board { rows: Vec::new(), table: 1 })
            .add_systems(PostStartup, setup)
            .add_systems(PreUpdate, swallow_input.after(InputSystems).run_if(menu_open))
            .add_systems(Update, (reopen, type_name, show).chain())
            .add_systems(Update, (hover, blink, graphics_options, slide_in, show_sliders.run_if(resource_changed::<ViewWidth>.or_else(resource_changed::<Settings>))))
            .add_systems(Update, (fetch_board, show_board.run_if(resource_changed::<Board>)).chain())
            // Right after the camera follows, so the background layers see this frame's view.
            .add_systems(Update, pan_camera.after(crate::camera::follow).run_if(menu_open))
            .add_observer(on_click);
    }
}

/// While true the title screen is up and the local soldier must get no input.
#[derive(Resource)]
pub struct MenuOpen(pub bool);

/// Set when the player leaves the menu. Asks net_client to join the shared server.
#[derive(Resource, Clone)]
pub struct JoinRequest {
    pub name: String,
    /// Watch and call artillery instead of fighting.
    pub spectate: bool,
}

/// The leaderboard panel: the rows of all tables, fetched each time the menu opens, and which table shows.
#[derive(Resource)]
struct Board {
    /// (table, points, kills, rank, name).
    rows: Vec<(String, u32, u32, u16, String)>,
    table: usize,
}

const TABLES: [(&str, &str); 3] = [("today", "TODAY"), ("week", "WEEK"), ("all", "ALL TIME")];
const BOARD_ROWS: usize = 8;

#[derive(Component)]
struct BoardTab(usize);

#[derive(Component)]
struct BoardRows;

/// One line shown under the buttons the next time the menu opens, e.g. why joining failed.
#[derive(Resource, Default)]
pub struct MenuNotice(pub String);

#[derive(Resource)]
struct PlayerName(String);

#[derive(Component)]
struct MenuRoot;

#[derive(Component)]
struct NameText;

#[derive(Component)]
struct Caret;

#[derive(Component)]
struct NoticeText;

#[derive(Component, Clone, Copy)]
struct MenuButton {
    spectate: bool,
}

/// Background of a menu button at rest and under the mouse.
#[derive(Component)]
struct Look {
    idle: Color,
    hot: Color,
}

/// One segment of the graphics setting.
#[derive(Component)]
struct GraphicsOption(Graphics);

/// The left column, which slides in when the menu opens.
#[derive(Component)]
struct MenuColumn;

/// A setting you drag along a bar.
#[derive(Component, Clone, Copy, PartialEq)]
enum Slider {
    Zoom,
    Sound,
    Music,
    Shake,
}

impl Slider {
    /// Where the handle sits, 0..1.
    fn at(self, view: &ViewWidth, settings: &Settings) -> f32 {
        match self {
            Slider::Zoom => (view.0 - ViewWidth::MIN) / (ViewWidth::MAX - ViewWidth::MIN),
            Slider::Sound => settings.sound,
            Slider::Music => settings.music,
            Slider::Shake => settings.shake,
        }
    }
}

#[derive(Component)]
struct SliderHandle(Slider);

/// The filled part of the track, left of the handle.
#[derive(Component)]
struct SliderTrail(Slider);

#[derive(Component)]
struct SliderText(Slider);

fn menu_open(open: Res<MenuOpen>) -> bool {
    open.0
}

fn setup(mut commands: Commands, name: Res<PlayerName>, graphics: Res<Graphics>, camera: Single<Entity, With<IsDefaultUiCamera>>) {
    commands
        .spawn((
            MenuRoot,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                padding: UiRect::new(px(120), px(0), px(0), px(24)),
                ..default()
            },
            BackgroundGradient(vec![
                LinearGradient::to_right(vec![
                    ColorStop::percent(shade(0.95), 0),
                    ColorStop::percent(shade(0.78), 36),
                    ColorStop::percent(shade(0.1), 100),
                ])
                .into(),
                // Letterbox bands dim the HUD at the top and bottom edges.
                LinearGradient::to_bottom(vec![
                    ColorStop::percent(shade(0.9), 0),
                    ColorStop::percent(shade(0.0), 16),
                    ColorStop::percent(shade(0.0), 80),
                    ColorStop::percent(shade(0.92), 100),
                ])
                .into(),
            ]),
            GlobalZIndex(200),
            // Other cameras draw the background layers; the menu belongs on the main one.
            UiTargetCamera(*camera),
        ))
        .with_children(|p| {
            p.spawn((MenuColumn, Node { flex_direction: FlexDirection::Column, ..default() }, UiTransform::default())).with_children(|p| {
                wordmark(p);
                p.spawn(Node { width: px(COLUMN), column_gap: px(14), align_items: AlignItems::Center, margin: UiRect::top(px(6)), ..default() }).with_children(|p| {
                    p.spawn((Node { width: px(56), height: px(4), ..default() }, BackgroundColor(RUST)));
                    p.spawn(caps("TEAM SIDE SHOOTER", 12.0, INK));
                    p.spawn((Node { flex_grow: 1.0, height: px(1), ..default() }, BackgroundColor(FAINT)));
                });
                p.spawn((Node { margin: UiRect::top(px(14)), ..default() }, caps("ONE SERVER. EVERYONE ON IT. HOLD THE LINE.", 13.0, DIM)));

                p.spawn(Node { margin: UiRect::new(px(0), px(0), px(32), px(8)), ..default() }).with_child(caps("CALLSIGN", 11.0, DIM));
                p.spawn((
                    Node {
                        width: px(COLUMN),
                        align_items: AlignItems::Center,
                        column_gap: px(3),
                        padding: UiRect::new(px(16), px(16), px(10), px(10)),
                        border: UiRect::bottom(px(2)),
                        ..default()
                    },
                    BackgroundColor(PANEL),
                    BorderColor::all(RUST),
                ))
                .with_children(|p| {
                    let (value, color) = name_label(&name.0);
                    p.spawn((NameText, text(value, 28.0, color), LetterSpacing::Px(1.5)));
                    p.spawn((Caret, Node { width: px(2), height: px(28), ..default() }, BackgroundColor(RUST)));
                });

                p.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(6), margin: UiRect::top(px(22)), ..default() }).with_children(|p| {
                    button(p, "PLAY", "ENTER", false);
                    button(p, "SPECTATE", "CALL ARTILLERY", true);
                });

                section(p, "SETTINGS");
                p.spawn(setting_row()).with_children(|p| {
                    p.spawn((Node { flex_grow: 1.0, ..default() }, caps("GRAPHICS", 12.0, DIM)));
                    p.spawn((Node { column_gap: px(2), ..default() }, BackgroundColor(PANEL))).with_children(|p| {
                        let mut level = Graphics::Low;
                        for _ in 0..4 {
                            let on = level == *graphics;
                            p.spawn((
                                GraphicsOption(level),
                                Hovered::default(),
                                Node { width: px(70), justify_content: JustifyContent::Center, padding: UiRect::vertical(px(7)), ..default() },
                                BackgroundColor(if on { RUST } else { Color::NONE }),
                            ))
                            .with_child(caps(level.label().to_uppercase(), 11.0, if on { INK } else { DIM }));
                            level = level.next();
                        }
                    });
                });
                p.spawn((
                    Node {
                        width: px(COLUMN),
                        flex_wrap: FlexWrap::Wrap,
                        justify_content: JustifyContent::SpaceBetween,
                        row_gap: px(6),
                        padding: UiRect::new(px(16), px(16), px(8), px(4)),
                        ..default()
                    },
                    BackgroundColor(PANEL),
                ))
                .with_children(|p| {
                    for (kind, label) in [(Slider::Zoom, "ZOOM"), (Slider::Sound, "SOUND"), (Slider::Music, "MUSIC"), (Slider::Shake, "SCREEN SHAKE")] {
                        slider(p, kind, label);
                    }
                });
                p.spawn((NoticeText, Node { margin: UiRect::top(px(16)), ..default() }, caps("", 11.0, RUST)));
            });

            p.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    right: px(64),
                    top: px(56),
                    width: px(460),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(10),
                    padding: UiRect::new(px(20), px(20), px(14), px(16)),
                    ..default()
                },
                BackgroundColor(PANEL),
            ))
            .with_children(|p| {
                p.spawn(Node { column_gap: px(16), align_items: AlignItems::Center, ..default() }).with_children(|p| {
                    p.spawn((Node { flex_grow: 1.0, ..default() }, text("LEADERBOARD", 12.0, INK), LetterSpacing::Px(3.0)));
                    for (i, (_, label)) in TABLES.into_iter().enumerate() {
                        p.spawn((BoardTab(i), Hovered::default(), Node { padding: UiRect::vertical(px(3)), ..default() })).with_child(caps(label, 10.0, DIM));
                    }
                });
                p.spawn((BoardRows, Node { flex_direction: FlexDirection::Column, row_gap: px(5), ..default() }));
            });
            p.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    right: px(64),
                    bottom: px(56),
                    width: px(460),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(12),
                    padding: UiRect::new(px(20), px(20), px(14), px(18)),
                    border: UiRect::top(px(2)),
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(RUST),
            ))
            .with_children(|p| {
                p.spawn((text("CONTROLS", 12.0, INK), LetterSpacing::Px(3.0)));
                p.spawn(Node { display: Display::Grid, grid_template_columns: vec![RepeatedGridTrack::flex(2, 1.0)], column_gap: px(16), row_gap: px(7), ..default() })
                    .with_children(|p| {
                        let controls = [
                            ("A D", "MOVE"),
                            ("SHIFT", "SPRINT"),
                            ("RIGHT MOUSE", "AIM DOWN SIGHTS"),
                            ("W", "JUMP, CLIMB A WALL"),
                            ("W / S", "UP / DOWN STAIRS, LADDERS"),
                            ("S", "CROUCH"),
                            ("X", "PRONE"),
                            ("1 2", "PRIMARY / PISTOL"),
                            ("SPACE", "HOLD TO AIM GRENADE"),
                            ("3 4 5", "PICK FRAG / FLASH / SMOKE"),
                            ("Q", "LAST GUN"),
                            ("E", "REVIVE, TAKE OR MAN GUN"),
                            ("E + A D", "DRAG A WOUNDED MAN"),
                            ("Z", "SQUAD: FOLLOW ME"),
                            ("C", "SQUAD: HOLD HERE"),
                            ("G", "SQUAD: ATTACK THERE"),
                            ("R", "RELOAD"),
                            ("RUN + S", "ROLL"),
                            ("SPRINT + S", "SLIDE"),
                            ("V", "HIT UP CLOSE, PARRY"),
                            ("B", "LOADOUT"),
                            ("T", "ARTILLERY"),
                            ("TAB", "SCORES"),
                            ("M", "MUSIC"),
                            ("N", "NEXT SONG"),
                            ("F", "FULLSCREEN"),
                        ];
                        for (key, action) in controls {
                            p.spawn(Node { column_gap: px(8), align_items: AlignItems::Center, ..default() }).with_children(|p| {
                                p.spawn((
                                    Node { min_width: px(20), justify_content: JustifyContent::Center, padding: UiRect::axes(px(5), px(1)), border: px(1).all(), ..default() },
                                    BorderColor::all(DIM),
                                    children![(caps(key, 10.0, INK), TextLayout::no_wrap())],
                                ));
                                p.spawn((caps(action, 10.0, DIM), TextLayout::no_wrap()));
                            });
                        }
                    });
            });
            p.spawn((
                Node { position_type: PositionType::Absolute, left: px(120), bottom: px(28), ..default() },
                caps(format!("VERSION {}", env!("CARGO_PKG_VERSION")), 10.0, FAINT),
            ));
        });
}

/// Tall condensed caps with a rust copy offset behind, cut through by a thin stencil line.
fn wordmark(p: &mut ChildSpawnerCommands) {
    let letters = |color: Color| (text("KICKBACK", 156.0, color), LetterSpacing::Px(6.0));
    p.spawn(Node { margin: UiRect::left(px(-8)), align_self: AlignSelf::FlexStart, ..default() }).with_children(|p| {
        p.spawn((Node { position_type: PositionType::Absolute, left: px(6), top: px(5), ..default() }, letters(RUST.with_alpha(0.7))));
        p.spawn((letters(INK), TextShadow { offset: Vec2::new(0.0, 3.0), color: Color::srgba(0.0, 0.0, 0.0, 0.5) }));
        p.spawn((Node { position_type: PositionType::Absolute, left: px(0), right: px(0), top: percent(57), height: px(4), ..default() }, BackgroundColor(shade(0.92))));
    });
}

fn section(p: &mut ChildSpawnerCommands, title: &str) {
    p.spawn(Node { width: px(COLUMN), column_gap: px(12), align_items: AlignItems::Center, margin: UiRect::new(px(0), px(0), px(30), px(6)), ..default() }).with_children(|p| {
        p.spawn((text(title, 11.0, INK), LetterSpacing::Px(3.0)));
        p.spawn((Node { flex_grow: 1.0, height: px(1), ..default() }, BackgroundColor(FAINT)));
    });
}

fn setting_row() -> impl Bundle {
    (
        Node { width: px(COLUMN), align_items: AlignItems::Center, column_gap: px(16), padding: UiRect::new(px(16), px(12), px(9), px(9)), ..default() },
        BackgroundColor(PANEL.with_alpha(0.4)),
    )
}

fn slider(p: &mut ChildSpawnerCommands, kind: Slider, label: &str) {
    p.spawn(Node { width: px(204), flex_direction: FlexDirection::Column, ..default() }).with_children(|p| {
        p.spawn(Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Center, ..default() }).with_children(|p| {
            p.spawn(caps(label, 12.0, DIM));
            p.spawn((SliderText(kind), text("", 14.0, INK)));
        });
        p.spawn((kind, RelativeCursorPosition::default(), Node { width: percent(100), height: px(20), align_items: AlignItems::Center, ..default() }))
            .with_child((Node { width: percent(100), height: px(3), ..default() }, BackgroundColor(FAINT)))
            .with_children(|p| {
                p.spawn((SliderTrail(kind), Node { position_type: PositionType::Absolute, height: px(3), ..default() }, BackgroundColor(RUST)));
                p.spawn((SliderHandle(kind), Node { position_type: PositionType::Absolute, width: px(4), height: px(14), margin: UiRect::left(px(-2)), ..default() }, BackgroundColor(INK)));
            })
            .observe(move |_: On<PointerPress>, mut commands: Commands| commands.run_system_cached_with(set_slider, kind))
            .observe(move |_: On<PointerDrag>, mut commands: Commands| commands.run_system_cached_with(set_slider, kind))
            .observe(|_: On<PointerRelease>, view: Res<ViewWidth>, settings: Res<Settings>| {
                view.save();
                settings.save();
            });
    });
}

fn button(p: &mut ChildSpawnerCommands, label: &str, hint: &str, spectate: bool) {
    let (idle, hot) = if spectate { (PANEL, INK.with_alpha(0.04)) } else { (RUST, RUST.lighter(0.06)) };
    p.spawn((
        MenuButton { spectate },
        Look { idle, hot },
        Hovered::default(),
        Node {
            width: px(COLUMN),
            align_items: AlignItems::Center,
            column_gap: px(20),
            padding: UiRect::new(px(18), px(16), px(15), px(15)),
            border: UiRect::left(px(3)),
            ..default()
        },
        BorderColor::all(Color::NONE),
        BackgroundColor(idle),
    ))
    .with_children(|p| {
        p.spawn((Node { flex_grow: 1.0, ..default() }, text(label, 24.0, INK), LetterSpacing::Px(5.0)));
        p.spawn(caps(hint, 11.0, if spectate { DIM } else { INK.with_alpha(0.8) }));
    });
}

fn name_label(name: &str) -> (String, Color) {
    if name.is_empty() { ("Type your name".into(), FAINT) } else { (name.into(), INK) }
}

fn shade(alpha: f32) -> Color {
    Color::srgba(0.015, 0.02, 0.025, alpha)
}

fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), crate::ui_font(size), TextColor(color))
}

fn caps(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (text(value, size, color), LetterSpacing::Px(1.8))
}

/// Keys typed into the name field must not also open the shop, toggle music or move the soldier.
fn swallow_input(mut keys: ResMut<ButtonInput<KeyCode>>, mut mouse: ResMut<ButtonInput<MouseButton>>) {
    keys.reset_all();
    mouse.reset_all();
}

fn reopen(keys: Res<ButtonInput<KeyCode>>, mut open: ResMut<MenuOpen>, #[cfg(feature = "shop_ui")] shop: Res<crate::shop_ui::ShopOpen>) {
    #[cfg(feature = "shop_ui")]
    if shop.0 {
        return;
    }
    if !open.0 && keys.just_pressed(KeyCode::Escape) {
        open.0 = true;
    }
}

fn type_name(
    mut events: MessageReader<KeyboardInput>,
    mut commands: Commands,
    mut open: ResMut<MenuOpen>,
    mut name: ResMut<PlayerName>,
    mut sim: ResMut<Sim>,
    me: Res<LocalPlayer>,
    mut label: Single<(&mut Text, &mut TextColor), With<NameText>>,
) {
    if !open.0 {
        events.clear();
        return;
    }
    for event in events.read().filter(|e| e.state.is_pressed()) {
        match &event.logical_key {
            Key::Backspace => {
                name.0.pop();
            }
            Key::Enter => {
                leave(&mut commands, &mut open, &name.0, &mut sim, me.0, false);
                return;
            }
            _ => {
                let typed = event.text.iter().flat_map(|t| t.chars()).filter(|c| c.is_alphanumeric() || "-_. ".contains(*c));
                for c in typed {
                    if name.0.chars().count() < MAX_NAME {
                        name.0.push(c);
                    }
                }
            }
        }
    }
    if name.is_changed() {
        let (value, color) = name_label(&name.0);
        label.0.0 = value;
        label.1.0 = color;
    }
}

#[allow(clippy::too_many_arguments)]
fn on_click(
    click: On<PointerClick>,
    buttons: Query<&MenuButton>,
    options: Query<&GraphicsOption>,
    tabs: Query<&BoardTab>,
    mut board: ResMut<Board>,
    mut graphics: ResMut<Graphics>,
    mut commands: Commands,
    mut open: ResMut<MenuOpen>,
    name: Res<PlayerName>,
    mut sim: ResMut<Sim>,
    me: Res<LocalPlayer>,
) {
    if let Ok(option) = options.get(click.entity) {
        *graphics = option.0;
        graphics.save();
    }
    if let Ok(tab) = tabs.get(click.entity) {
        board.table = tab.0;
    }
    if let Ok(button) = buttons.get(click.entity) {
        leave(&mut commands, &mut open, &name.0, &mut sim, me.0, button.spectate);
    }
}

fn leave(commands: &mut Commands, open: &mut MenuOpen, name: &str, sim: &mut Sim, me: kickback_sim::PlayerId, spectate: bool) {
    let name = name.trim();
    let name = if name.is_empty() { "You" } else { name };
    if let Some(s) = sim.0.soldier_mut(me) {
        s.name = name.to_string();
    }
    save_name(name);
    commands.insert_resource(JoinRequest { name: name.to_string(), spectate });
    open.0 = false;
}

fn show(
    open: Res<MenuOpen>,
    mut notice: ResMut<MenuNotice>,
    mut root: Single<&mut Node, With<MenuRoot>>,
    mut notice_text: Single<&mut Text, With<NoticeText>>,
    cursor: Option<Single<&mut CursorOptions, With<PrimaryWindow>>>,
) {
    if !open.is_changed() {
        return;
    }
    root.display = if open.0 { Display::Flex } else { Display::None };
    notice_text.0 = std::mem::take(&mut notice.0);
    if let Some(mut cursor) = cursor {
        cursor.visible = open.0;
    }
}

fn fetch_board(open: Res<MenuOpen>, mut rx: Local<Option<std::sync::mpsc::Receiver<String>>>, mut board: ResMut<Board>) {
    if open.is_changed() && open.0 {
        *rx = Some(crate::net_client::fetch_board());
    }
    let Some(text) = rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
    board.rows = text
        .lines()
        .filter_map(|line| {
            let mut f = line.splitn(5, '\t');
            Some((f.next()?.to_string(), f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next()?.to_string()))
        })
        .collect();
}

fn show_board(
    board: Res<Board>,
    rows: Single<Entity, With<BoardRows>>,
    tabs: Query<(&BoardTab, &Children)>,
    mut labels: Query<&mut TextColor>,
    mut commands: Commands,
) {
    for (tab, children) in &tabs {
        if let Ok(mut color) = labels.get_mut(children[0]) {
            color.0 = if tab.0 == board.table { RUST } else { DIM };
        }
    }
    let table = TABLES[board.table].0;
    let shown: Vec<_> = board.rows.iter().filter(|r| r.0 == table).take(BOARD_ROWS).collect();
    commands.entity(*rows).despawn_related::<Children>().with_children(|p| {
        if shown.is_empty() {
            p.spawn(caps("NO SCORES YET. BOTS DO NOT COUNT.", 10.0, DIM));
        }
        for (place, (_, points, kills, rank, name)) in shown.into_iter().enumerate() {
            p.spawn(Node { column_gap: px(12), align_items: AlignItems::Center, ..default() }).with_children(|p| {
                p.spawn((Node { width: px(18), ..default() }, caps(format!("{}", place + 1), 11.0, DIM)));
                p.spawn(Node { width: px(30), ..default() }).with_children(|p| {
                    if *rank > 0 {
                        p.spawn(crate::progress::rank_badge(*rank, 10.0));
                    }
                });
                p.spawn((Node { flex_grow: 1.0, ..default() }, text(name.clone(), 15.0, INK), TextLayout::no_wrap()));
                p.spawn(caps(format!("{kills} KILLS"), 10.0, DIM));
                p.spawn((Node { width: px(64), justify_content: JustifyContent::End, ..default() }, text(format!("{points}"), 15.0, INK)));
            });
        }
    });
}

fn set_slider(In(kind): In<Slider>, bars: Query<(&Slider, &RelativeCursorPosition)>, mut view: ResMut<ViewWidth>, mut settings: ResMut<Settings>) {
    let Some(at) = bars.iter().find(|(k, _)| **k == kind).and_then(|(_, bar)| bar.normalized) else { return };
    let t = (at.x + 0.5).clamp(0.0, 1.0);
    match kind {
        Slider::Zoom => view.0 = (ViewWidth::MIN + (ViewWidth::MAX - ViewWidth::MIN) * t).round(),
        Slider::Sound => settings.sound = t,
        Slider::Music => settings.music = t,
        Slider::Shake => settings.shake = t,
    }
}

/// Also follows the mouse wheel, which zooms in game.
fn show_sliders(
    view: Res<ViewWidth>,
    settings: Res<Settings>,
    mut handles: Query<(&SliderHandle, &mut Node)>,
    mut trails: Query<(&SliderTrail, &mut Node), Without<SliderHandle>>,
    mut labels: Query<(&SliderText, &mut Text)>,
) {
    for (handle, mut node) in &mut handles {
        node.left = percent(handle.0.at(&view, &settings) * 100.0);
    }
    for (trail, mut node) in &mut trails {
        node.width = percent(trail.0.at(&view, &settings) * 100.0);
    }
    for (label, mut text) in &mut labels {
        text.0 = match label.0 {
            Slider::Zoom => format!("{:.0}", view.0),
            other => format!("{:.0}%", other.at(&view, &settings) * 100.0),
        };
    }
}

fn hover(mut buttons: Query<(&Look, &Hovered, &mut BorderColor, &mut BackgroundColor), Changed<Hovered>>) {
    for (look, hovered, mut border, mut background) in &mut buttons {
        let on = hovered.get();
        border.left = if on { INK } else { Color::NONE };
        background.0 = if on { look.hot } else { look.idle };
    }
}

/// The chosen level is filled with rust, a hovered one lights up.
fn graphics_options(graphics: Res<Graphics>, mut options: Query<(&GraphicsOption, &Hovered, &mut BackgroundColor, &Children)>, mut labels: Query<&mut TextColor>) {
    for (option, hovered, mut background, children) in &mut options {
        let on = option.0 == *graphics;
        background.set_if_neq(BackgroundColor(if on { RUST } else if hovered.get() { INK.with_alpha(0.04) } else { Color::NONE }));
        for &child in children {
            if let Ok(mut color) = labels.get_mut(child) {
                color.set_if_neq(TextColor(if on || hovered.get() { INK } else { DIM }));
            }
        }
    }
}

/// Slides the left column in each time the menu opens.
fn slide_in(time: Res<Time>, open: Res<MenuOpen>, mut column: Single<&mut UiTransform, With<MenuColumn>>, mut t: Local<f32>) {
    if open.is_changed() && open.0 {
        *t = 0.0;
    }
    if *t >= 1.0 {
        return;
    }
    *t = (*t + time.delta_secs() / 0.5).min(1.0);
    column.translation = Val2::px(-48.0 * (1.0 - *t).powi(3), 0.0);
}

fn blink(time: Res<Time>, mut caret: Single<&mut Visibility, With<Caret>>) {
    **caret = if time.elapsed_secs().fract() < 0.55 { Visibility::Inherited } else { Visibility::Hidden };
}

/// Drifts the view slowly over the battlefield behind the title.
fn pan_camera(time: Res<Time>, mut camera: Single<&mut Transform, With<MainCamera>>) {
    let t = time.elapsed_secs();
    camera.translation.x += (t * 0.09).sin() * 420.0;
    camera.translation.y += 60.0 + (t * 0.13).sin() * 40.0;
}

fn load_name() -> String {
    let saved = crate::config_file("name").and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    saved.trim().chars().take(MAX_NAME).collect()
}

fn save_name(name: &str) {
    let Some(file) = crate::config_file("name") else { return };
    // A name that cannot be saved is only asked again next time.
    let _ = file.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(file, name);
}

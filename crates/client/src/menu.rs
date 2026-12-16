use bevy::{
    input::{
        InputSystems,
        keyboard::{Key, KeyboardInput},
    },
    picking::hover::Hovered,
    prelude::*,
    text::LetterSpacing,
    transform::TransformSystems,
    window::{CursorOptions, PrimaryWindow},
};

use crate::{LocalPlayer, Sim, camera::MainCamera};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const FAINT: Color = Color::srgba(0.93, 0.92, 0.88, 0.16);
const RUST: Color = Color::srgb(0.78, 0.34, 0.24);
const SLATE: Color = Color::srgb(0.47, 0.58, 0.76);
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
            .add_systems(PostStartup, setup)
            .add_systems(PreUpdate, swallow_input.after(InputSystems).run_if(menu_open))
            .add_systems(Update, (reopen, type_name, show).chain())
            .add_systems(Update, (hover, blink))
            .add_systems(PostUpdate, pan_camera.before(TransformSystems::Propagate).run_if(menu_open))
            .add_observer(on_click);
    }
}

/// While true the title screen is up and the local soldier must get no input.
#[derive(Resource)]
pub struct MenuOpen(pub bool);

/// Set when the player leaves the menu. `online: true` asks net_client to join the shared server.
#[derive(Resource, Clone)]
pub struct JoinRequest {
    pub name: String,
    pub online: bool,
}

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
    online: bool,
}

fn menu_open(open: Res<MenuOpen>) -> bool {
    open.0
}

fn setup(mut commands: Commands, name: Res<PlayerName>, camera: Single<Entity, With<IsDefaultUiCamera>>) {
    commands
        .spawn((
            MenuRoot,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                padding: UiRect::new(px(128), px(0), px(0), px(40)),
                ..default()
            },
            BackgroundGradient(vec![
                LinearGradient::to_right(vec![
                    ColorStop::percent(shade(0.94), 0),
                    ColorStop::percent(shade(0.72), 38),
                    ColorStop::percent(shade(0.12), 100),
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
            wordmark(p);
            p.spawn(Node { width: px(COLUMN), column_gap: px(14), align_items: AlignItems::Center, margin: UiRect::top(px(10)), ..default() })
                .with_children(|p| {
                    p.spawn((Node { width: px(56), height: px(3), ..default() }, BackgroundColor(RUST)));
                    p.spawn((Node { flex_grow: 1.0, height: px(1), ..default() }, BackgroundColor(FAINT)));
                });
            p.spawn((
                Node { margin: UiRect::top(px(16)), ..default() },
                caps("One server. Everyone on it. Hold the line.", 14.0, DIM),
            ));

            p.spawn(Node { margin: UiRect::top(px(72)), ..default() }).with_child(caps("CALLSIGN", 11.0, DIM));
            p.spawn((
                Node {
                    width: px(COLUMN),
                    align_items: AlignItems::Center,
                    column_gap: px(3),
                    padding: UiRect::new(px(0), px(0), px(8), px(10)),
                    border: UiRect::bottom(px(1)),
                    ..default()
                },
                BorderColor::all(FAINT),
            ))
            .with_children(|p| {
                let (value, color) = name_label(&name.0);
                p.spawn((NameText, text(value, 30.0, color), LetterSpacing::Px(2.0)));
                p.spawn((Caret, Node { width: px(2), height: px(30), ..default() }, BackgroundColor(RUST)));
            });

            p.spawn(Node { flex_direction: FlexDirection::Column, margin: UiRect::top(px(40)), ..default() })
                .with_children(|p| {
                    button(p, "01", "PLAY ONLINE", "ENTER", true);
                    button(p, "02", "PRACTICE WITH BOTS", "", false);
                });
            p.spawn((NoticeText, Node { margin: UiRect::top(px(16)), ..default() }, caps("", 11.0, RUST)));

            p.spawn(Node {
                width: px(COLUMN),
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(22),
                row_gap: px(10),
                margin: UiRect::top(px(36)),
                ..default()
            })
            .with_children(|p| {
                let controls = [
                    ("A D", "MOVE"),
                    ("W", "JUMP"),
                    ("RMB", "JETPACK"),
                    ("S", "CROUCH"),
                    ("X", "PRONE"),
                    ("SPACE", "GRENADE"),
                    ("Q", "SWITCH GUN"),
                    ("R", "RELOAD"),
                    ("RUN + S", "ROLL"),
                    ("BACK + W", "BACKFLIP"),
                    ("B", "SHOP"),
                    ("TAB", "SCORES"),
                    ("M", "MUSIC"),
                ];
                for (key, action) in controls {
                    p.spawn(Node { column_gap: px(8), ..default() }).with_children(|p| {
                        p.spawn(caps(key, 11.0, INK));
                        p.spawn(caps(action, 11.0, DIM));
                    });
                }
            });
        });
}

/// Monospace caps, spaced wide, with a rust copy offset behind for a printed, misregistered look.
fn wordmark(p: &mut ChildSpawnerCommands) {
    let letters = |color: Color| (text("KICKBACK", 132.0, color), LetterSpacing::Px(10.0));
    p.spawn(Node { margin: UiRect::left(px(-6)), ..default() }).with_children(|p| {
        p.spawn((Node { position_type: PositionType::Absolute, left: px(5), top: px(4), ..default() }, letters(RUST.with_alpha(0.55))));
        p.spawn((letters(INK), TextShadow { offset: Vec2::new(0.0, 2.0), color: Color::srgba(0.0, 0.0, 0.0, 0.5) }));
    });
}

fn button(p: &mut ChildSpawnerCommands, index: &str, label: &str, hint: &str, online: bool) {
    p.spawn((
        MenuButton { online },
        Hovered::default(),
        Node {
            width: px(COLUMN),
            align_items: AlignItems::Center,
            column_gap: px(20),
            padding: UiRect::new(px(16), px(16), px(17), px(17)),
            border: UiRect::new(px(2), px(0), px(0), px(1)),
            ..default()
        },
        BorderColor { left: Color::NONE, bottom: FAINT, ..BorderColor::all(Color::NONE) },
        BackgroundColor(Color::NONE),
    ))
    .with_children(|p| {
        p.spawn(caps(index, 12.0, if online { RUST } else { SLATE }));
        p.spawn((Node { flex_grow: 1.0, ..default() }, text(label, 19.0, INK), LetterSpacing::Px(4.0)));
        p.spawn(caps(hint, 11.0, DIM));
    });
}

fn name_label(name: &str) -> (String, Color) {
    if name.is_empty() { ("Type your name".into(), FAINT) } else { (name.into(), INK) }
}

fn shade(alpha: f32) -> Color {
    Color::srgba(0.015, 0.02, 0.025, alpha)
}

fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), TextFont::from_font_size(size), TextColor(color))
}

fn caps(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (text(value, size, color), LetterSpacing::Px(1.6))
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
                leave(&mut commands, &mut open, &name.0, &mut sim, me.0, true);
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

fn on_click(
    click: On<PointerClick>,
    buttons: Query<&MenuButton>,
    mut commands: Commands,
    mut open: ResMut<MenuOpen>,
    name: Res<PlayerName>,
    mut sim: ResMut<Sim>,
    me: Res<LocalPlayer>,
) {
    let Ok(button) = buttons.get(click.entity) else { return };
    leave(&mut commands, &mut open, &name.0, &mut sim, me.0, button.online);
}

fn leave(commands: &mut Commands, open: &mut MenuOpen, name: &str, sim: &mut Sim, me: kickback_sim::PlayerId, online: bool) {
    let name = name.trim();
    let name = if name.is_empty() { "You" } else { name };
    if let Some(s) = sim.0.soldier_mut(me) {
        s.name = name.to_string();
    }
    save_name(name);
    commands.insert_resource(JoinRequest { name: name.to_string(), online });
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

fn hover(mut buttons: Query<(&Hovered, &mut BorderColor, &mut BackgroundColor), (With<MenuButton>, Changed<Hovered>)>) {
    for (hovered, mut border, mut background) in &mut buttons {
        let on = hovered.get();
        border.left = if on { RUST } else { Color::NONE };
        background.0 = if on { INK.with_alpha(0.06) } else { Color::NONE };
    }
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

#[cfg(not(target_arch = "wasm32"))]
fn name_file() -> Option<std::path::PathBuf> {
    use std::{env::var_os, path::PathBuf};
    let base = var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| var_os("APPDATA").map(PathBuf::from)).or_else(|| {
        let home = PathBuf::from(var_os("HOME")?);
        Some(if cfg!(target_os = "macos") { home.join("Library/Application Support") } else { home.join(".config") })
    })?;
    Some(base.join("kickback").join("name"))
}

#[cfg(not(target_arch = "wasm32"))]
fn load_name() -> String {
    let saved = name_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    saved.trim().chars().take(MAX_NAME).collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn save_name(name: &str) {
    let Some(file) = name_file() else { return };
    // A name that cannot be saved is only asked again next time.
    let _ = file.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(file, name);
}

#[cfg(target_arch = "wasm32")]
fn load_name() -> String {
    String::new()
}

#[cfg(target_arch = "wasm32")]
fn save_name(_: &str) {}

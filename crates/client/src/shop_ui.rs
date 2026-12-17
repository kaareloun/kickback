use bevy::{
    picking::hover::Hovered,
    prelude::*,
    text::LetterSpacing,
    window::{CursorOptions, PrimaryWindow},
};
use kickback_sim::{
    GRENADE_LIMIT, GrenadeKind, PlayerId, Soldier, Team, WeaponKind, World,
    net::ClientMsg,
    shop::{self, Cosmetic, Loadout, Slot},
    weapons::WeaponStats,
};

use crate::{
    LocalPlayer, Sim,
    net_client::{NetStatus, ToServer},
};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const FAINT: Color = Color::srgba(0.93, 0.92, 0.88, 0.14);
const RUST: Color = Color::srgb(0.78, 0.34, 0.24);
const SLATE: Color = Color::srgb(0.47, 0.58, 0.76);
const SHADE: Color = Color::srgb(0.02, 0.025, 0.03);

pub struct ShopUiPlugin;

impl Plugin for ShopUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShopOpen>()
            .init_resource::<Tab>()
            .add_systems(Startup, (setup, demo))
            .add_systems(Update, (toggle, keys_pick, rebuild, hover, buy_clock).chain())
            .add_observer(on_click);
    }
}

/// While true, mouse clicks belong to the shop and must not fire.
#[derive(Resource, Default)]
pub struct ShopOpen(pub bool);

#[derive(Resource, Default, Clone, Copy, PartialEq)]
enum Tab {
    #[default]
    Weapons,
    Cosmetics,
}

impl Tab {
    const ALL: [Tab; 2] = [Tab::Weapons, Tab::Cosmetics];

    fn name(self) -> &'static str {
        match self {
            Tab::Weapons => "WEAPONS",
            Tab::Cosmetics => "LOOKS",
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Buy(Cosmetic),
    BuyWeapon(WeaponKind),
    BuyGrenade(GrenadeKind),
    Equip(Cosmetic),
}

#[derive(Clone, Copy)]
enum Press {
    Tab(Tab),
    Act(Action),
}

/// What a click does, the background while hovered and the background otherwise.
#[derive(Component)]
struct ShopButton(Press, Color, Color);

#[derive(Component)]
struct ShopRoot;

#[derive(Component)]
struct BuyClock;

/// Offline only. Online the server applies the action.
fn act(world: &mut World, me: PlayerId, action: Action) {
    // The shop shows only valid actions, so an error here changes nothing worth showing.
    let _ = match action {
        Action::Buy(item) => shop::buy(world, me, item),
        Action::BuyWeapon(kind) => shop::buy_weapon(world, me, kind),
        Action::BuyGrenade(kind) => shop::buy_grenade(world, me, kind),
        Action::Equip(cosmetic) => shop::equip(world, me, cosmetic),
    };
}

fn client_msg(action: Action) -> ClientMsg {
    match action {
        Action::Buy(item) => {
            let index = shop::catalog().iter().position(|i| i.cosmetic == item).expect("shop shows only catalog items");
            ClientMsg::Buy { item: index as u16 }
        }
        Action::BuyWeapon(weapon) => ClientMsg::BuyWeapon { weapon },
        Action::BuyGrenade(kind) => ClientMsg::BuyGrenade { kind },
        Action::Equip(cosmetic) => ClientMsg::Equip { slot: cosmetic.slot as u8, style: cosmetic.style },
    }
}

/// `KICKBACK_SHOP_DEMO=weapons|cosmetics` opens the shop with a few things picked, for `--shot`.
fn demo(mut open: ResMut<ShopOpen>, mut tab: ResMut<Tab>, mut sim: ResMut<Sim>, me: Res<LocalPlayer>) {
    let Ok(value) = std::env::var("KICKBACK_SHOP_DEMO") else { return };
    open.0 = true;
    *tab = if value == "cosmetics" { Tab::Cosmetics } else { Tab::Weapons };
    let s = sim.0.soldier_mut(me.0).unwrap();
    s.money = 9000;
    s.alive = true;
    let camo = Cosmetic { slot: Slot::Camo, style: 1 };
    act(&mut sim.0, me.0, Action::Buy(camo));
    act(&mut sim.0, me.0, Action::Equip(camo));
    act(&mut sim.0, me.0, Action::BuyWeapon(WeaponKind::Rifle));
    act(&mut sim.0, me.0, Action::BuyGrenade(GrenadeKind::Frag));
    act(&mut sim.0, me.0, Action::BuyGrenade(GrenadeKind::Smoke));
    sim.0.soldier_mut(me.0).unwrap().money = 3150;
}

fn setup(mut commands: Commands) {
    commands.spawn((
        ShopRoot,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            padding: UiRect::new(px(72), px(72), px(48), px(48)),
            display: Display::None,
            ..default()
        },
        // Dark behind the panel on the left, clear on the right, so the game stays in view.
        BackgroundGradient::from(LinearGradient::to_right(vec![
            ColorStop::percent(SHADE.with_alpha(0.86), 0.0),
            ColorStop::percent(SHADE.with_alpha(0.7), 45.0),
            ColorStop::percent(SHADE.with_alpha(0.0), 80.0),
        ])),
        GlobalZIndex(100),
    ));
}

/// B opens and closes it.
fn toggle(
    keys: Res<ButtonInput<KeyCode>>,
    mut open: ResMut<ShopOpen>,
    mut root: Single<&mut Node, With<ShopRoot>>,
    cursor: Option<Single<&mut CursorOptions, With<PrimaryWindow>>>,
) {
    if keys.just_pressed(KeyCode::KeyB) {
        open.0 = !open.0;
    } else if open.0 && keys.just_pressed(KeyCode::Escape) {
        open.0 = false;
    }
    if !open.is_changed() {
        return;
    }
    root.display = if open.0 { Display::Flex } else { Display::None };
    if let Some(mut cursor) = cursor {
        cursor.visible = open.0;
    }
}

fn hover(mut buttons: Query<(&ShopButton, &Hovered, &mut BackgroundColor), Changed<Hovered>>) {
    for (button, hovered, mut background) in &mut buttons {
        background.0 = if hovered.get() { button.1 } else { button.2 };
    }
}

fn on_click(
    mut click: On<PointerClick>,
    buttons: Query<&ShopButton>,
    mut tab: ResMut<Tab>,
    mut sim: ResMut<Sim>,
    me: Res<LocalPlayer>,
    online: Option<Res<NetStatus>>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(button) = buttons.get(click.entity) else { return };
    click.propagate(false);
    match button.0 {
        Press::Tab(t) => *tab = t,
        Press::Act(action) => apply(&mut sim.0, me.0, action, online.is_some(), &mut to_server),
    }
}

/// Online the server decides. The change is also made here so the menu answers at once.
fn apply(world: &mut World, me: PlayerId, action: Action, online: bool, to_server: &mut MessageWriter<ToServer>) {
    if online {
        to_server.write(ToServer(client_msg(action)));
    }
    act(world, me, action);
}

/// Left and right arrows switch tabs. On the weapons tab 1 to 9 buy a primary, Shift with 1 to 4 a pistol, Shift with 5 to 7 a grenade.
fn keys_pick(
    keys: Res<ButtonInput<KeyCode>>,
    open: Res<ShopOpen>,
    mut tab: ResMut<Tab>,
    mut sim: ResMut<Sim>,
    me: Res<LocalPlayer>,
    online: Option<Res<NetStatus>>,
    mut to_server: MessageWriter<ToServer>,
) {
    if !open.0 {
        return;
    }
    if keys.just_pressed(KeyCode::ArrowLeft) {
        *tab = Tab::Weapons;
    } else if keys.just_pressed(KeyCode::ArrowRight) {
        *tab = Tab::Cosmetics;
    }
    if *tab != Tab::Weapons {
        return;
    }
    const DIGITS: [KeyCode; 12] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::Digit0,
        KeyCode::Minus,
        KeyCode::Equal,
    ];
    let Some(n) = DIGITS.iter().position(|&k| keys.just_pressed(k)) else { return };
    let action = if keys.pressed(KeyCode::ShiftLeft) {
        let sidearms = WeaponKind::SECONDARIES.len();
        match WeaponKind::SECONDARIES.get(n) {
            Some(&kind) => Some(Action::BuyWeapon(kind)),
            None => GrenadeKind::ALL.get(n - sidearms).map(|&kind| Action::BuyGrenade(kind)),
        }
    } else {
        WeaponKind::PRIMARIES.get(n).map(|&kind| Action::BuyWeapon(kind))
    };
    if let Some(action) = action {
        apply(&mut sim.0, me.0, action, online.is_some(), &mut to_server);
    }
}

fn buy_clock(sim: Res<Sim>, me: Res<LocalPlayer>, mut label: Query<&mut Text, With<BuyClock>>) {
    let here = sim.0.soldier(me.0).is_some_and(|s| kickback_sim::rules::can_buy(&sim.0, s));
    for mut text in &mut label {
        text.set_if_neq(Text::new(if here { "YOU CAN BUY HERE" } else { "BUY IN YOUR BASE OR AT A FOB YOU HOLD" }));
    }
}

/// What the buy menu shows of a soldier. It is rebuilt when this changes.
#[derive(Clone, PartialEq)]
struct Shown {
    tab: Tab,
    loadout: Loadout,
    money: u32,
    team: Team,
    can_buy: bool,
    primary: Option<WeaponKind>,
    secondary: WeaponKind,
    grenades: [u8; 3],
}

impl Shown {
    fn of(tab: Tab, s: &Soldier, can_buy: bool) -> Shown {
        Shown {
            tab,
            loadout: s.loadout.clone(),
            money: s.money,
            team: s.team,
            can_buy,
            primary: s.has_primary().then_some(s.weapon.kind),
            secondary: s.secondary.kind,
            grenades: s.grenades,
        }
    }
}

fn rebuild(
    mut commands: Commands,
    open: Res<ShopOpen>,
    tab: Res<Tab>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    root: Single<Entity, With<ShopRoot>>,
    mut last: Local<Option<Shown>>,
) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    let shown = Shown::of(*tab, s, kickback_sim::rules::can_buy(&sim.0, s));
    if !open.0 || last.as_ref() == Some(&shown) {
        return;
    }
    *last = Some(shown.clone());
    let (tab, money) = (shown.tab, shown.money);
    let accent = if shown.team == Team::Red { RUST } else { SLATE };

    let panel = Node { width: percent(100), max_width: px(980), height: percent(100), flex_direction: FlexDirection::Column, ..default() };
    commands.entity(*root).despawn_children().with_children(|p| {
        p.spawn(panel).with_children(|p| {
            p.spawn(Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::FlexEnd, ..default() }).with_children(|p| {
                p.spawn(Node { align_items: AlignItems::FlexEnd, column_gap: px(28), ..default() }).with_children(|p| {
                    p.spawn((text("BUY", 26.0, INK), LetterSpacing::Px(6.0), Node { margin: UiRect::right(px(16)), ..default() }));
                    for t in Tab::ALL {
                        let active = t == tab;
                        p.spawn((
                            ShopButton(Press::Tab(t), INK.with_alpha(0.06), Color::NONE),
                            Hovered::default(),
                            Node { padding: UiRect::new(px(4), px(4), px(6), px(8)), border: UiRect::bottom(px(2)), ..default() },
                            BorderColor::all(if active { accent } else { Color::NONE }),
                            BackgroundColor(Color::NONE),
                        ))
                        .with_child(caps(t.name(), 13.0, if active { INK } else { DIM }));
                    }
                    p.spawn((caps("< >  ARROWS", 10.0, DIM), Node { margin: UiRect::bottom(px(10)), ..default() }));
                });
                p.spawn(text(format!("$ {money}"), 22.0, INK));
            });

            p.spawn(Node { flex_grow: 1.0, flex_direction: FlexDirection::Column, padding: UiRect::vertical(px(20)), ..default() })
                .with_children(|p| match tab {
                    Tab::Weapons => weapons(p, &shown, accent),
                    Tab::Cosmetics => cosmetics(p, &shown.loadout, money),
                });

            p.spawn(Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Center, ..default() }).with_children(|p| {
                p.spawn((BuyClock, caps("", 12.0, DIM)));
                p.spawn(caps("B  CLOSE", 12.0, DIM));
            });
        });
    });
}

fn weapons(p: &mut ChildSpawnerCommands, shown: &Shown, accent: Color) {
    let all = WeaponKind::PRIMARIES.iter().chain(&WeaponKind::SECONDARIES).map(|k| k.stats());
    let top = all.fold([0.0f32; 3], |m, st| {
        let v = bars(&st);
        [m[0].max(v[0]), m[1].max(v[1]), m[2].max(v[2])]
    });
    let sections = [
        ("PRIMARY", "1 TO 0  -  =", &WeaponKind::PRIMARIES[..], shown.primary),
        ("SIDEARM", "SHIFT 1 TO 7", &WeaponKind::SECONDARIES[..], Some(shown.secondary)),
    ];
    p.spawn(Node { column_gap: px(40), ..default() }).with_children(|p| {
        for (title, keys, kinds, picked) in sections {
            p.spawn(Node { flex_grow: 1.0, flex_basis: px(0), flex_direction: FlexDirection::Column, ..default() }).with_children(|p| {
                p.spawn((
                    Node { align_items: AlignItems::Baseline, column_gap: px(14), padding: UiRect::new(px(12), px(10), px(0), px(10)), border: UiRect::bottom(px(1)), ..default() },
                    BorderColor::all(FAINT),
                ))
                .with_children(|p| {
                    p.spawn((text(title, 13.0, INK), LetterSpacing::Px(3.0)));
                    p.spawn((caps(keys, 10.0, DIM), TextLayout::no_wrap(), Node { flex_grow: 1.0, ..default() }));
                    p.spawn((Node { width: px(64), ..default() }, caps("PRICE", 10.0, DIM)));
                    for label in ["DMG", "RATE", "MAG"] {
                        p.spawn((Node { width: px(52), ..default() }, caps(label, 10.0, DIM)));
                    }
                });
                for (n, &kind) in kinds.iter().enumerate() {
                    let owned = Some(kind) == picked;
                    let buy = (shown.can_buy && !owned && kind.price() <= shown.money).then_some(Action::BuyWeapon(kind));
                    weapon_row(p, kind, n + 1, owned, buy, accent, top);
                }
                if title == "SIDEARM" {
                    for (i, kind) in GrenadeKind::ALL.into_iter().enumerate() {
                        let count = shown.grenades[i];
                        let buy = (shown.can_buy && count < GRENADE_LIMIT && kind.price() <= shown.money).then_some(Action::BuyGrenade(kind));
                        grenade_row(p, kind, kinds.len() + i + 1, count, buy);
                    }
                }
            });
        }
    });
}

/// Damage per trigger pull, shots per minute and magazine size.
fn bars(stats: &WeaponStats) -> [f32; 3] {
    let damage = stats.blast.as_ref().map_or(stats.damage * stats.pellets as f32, |b| b.damage);
    [damage, 60.0 / stats.fire_interval, stats.mag as f32]
}

/// A row that can be bought is a button. An owned row is filled with the team colour. Others are dimmed.
fn shop_row<'a>(p: &'a mut ChildSpawnerCommands, owned: bool, buy: Option<Action>, accent: Color) -> EntityCommands<'a> {
    let base = if owned { accent.with_alpha(0.22) } else { Color::NONE };
    let node = Node {
        align_items: AlignItems::Center,
        column_gap: px(14),
        padding: UiRect::new(px(10), px(10), px(9), px(9)),
        border: UiRect::left(px(2)),
        ..default()
    };
    let mut row = p.spawn((node, BorderColor::all(if owned { accent } else { Color::NONE }), BackgroundColor(base)));
    if let Some(action) = buy {
        row.insert((ShopButton(Press::Act(action), INK.with_alpha(0.07), base), Hovered::default()));
    }
    row
}

const KEY_LABELS: [&str; 12] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "="];

fn weapon_row(p: &mut ChildSpawnerCommands, kind: WeaponKind, number: usize, owned: bool, buy: Option<Action>, accent: Color, top: [f32; 3]) {
    let stats = kind.stats();
    let ink = if owned || buy.is_some() { INK } else { DIM };
    shop_row(p, owned, buy, accent).with_children(|p| {
        p.spawn((Node { width: px(14), ..default() }, caps(KEY_LABELS[number - 1], 11.0, DIM)));
        p.spawn((Node { flex_grow: 1.0, ..default() }, text(stats.name, 16.0, ink), TextLayout::no_wrap()));
        p.spawn((Node { width: px(64), ..default() }, caps(if owned { "OWNED".to_string() } else { format!("$ {}", kind.price()) }, 11.0, ink)));
        for (value, max) in bars(&stats).into_iter().zip(top) {
            p.spawn((Node { width: px(52), height: px(3), ..default() }, BackgroundColor(FAINT))).with_child((
                Node { width: percent((value / max).max(0.06) * 100.0), height: percent(100), ..default() },
                BackgroundColor(if owned { accent } else { ink.with_alpha(0.75) }),
            ));
        }
    });
}

fn grenade_row(p: &mut ChildSpawnerCommands, kind: GrenadeKind, number: usize, count: u8, buy: Option<Action>) {
    let ink = if buy.is_some() { INK } else { DIM };
    shop_row(p, false, buy, INK).with_children(|p| {
        p.spawn((Node { width: px(14), ..default() }, caps(KEY_LABELS[number - 1], 11.0, DIM)));
        p.spawn((Node { flex_grow: 1.0, ..default() }, text(kind.name(), 16.0, ink), TextLayout::no_wrap()));
        p.spawn((Node { width: px(64), ..default() }, caps(format!("$ {}", kind.price()), 11.0, ink)));
        p.spawn((Node { width: px(184), ..default() }, caps(format!("{count} / {GRENADE_LIMIT}"), 11.0, ink)));
    });
}

fn cosmetics(p: &mut ChildSpawnerCommands, loadout: &Loadout, money: u32) {
    p.spawn(Node { column_gap: px(48), ..default() }).with_children(|p| {
        for slot in Slot::ALL {
            p.spawn(Node { flex_grow: 1.0, flex_basis: px(0), flex_direction: FlexDirection::Column, ..default() })
                .with_children(|p| {
                    p.spawn((
                        Node { padding: UiRect::bottom(px(10)), border: UiRect::bottom(px(1)), ..default() },
                        BorderColor::all(FAINT),
                    ))
                    .with_child((text(slot_name(slot), 14.0, INK), LetterSpacing::Px(3.0)));
                    for (style, (name, price)) in slot.styles().iter().enumerate() {
                        let cosmetic = Cosmetic { slot, style: style as u8 };
                        row(p, 11.0).with_children(|p| {
                            p.spawn(text(*name, 16.0, INK));
                            p.spawn(Node { align_items: AlignItems::Center, column_gap: px(16), ..default() }).with_children(|p| {
                                if loadout.equipped(slot) == cosmetic {
                                    status(p, "EQUIPPED", SLATE, 96.0);
                                } else if loadout.owns(cosmetic) {
                                    button(p, "EQUIP", SLATE, Some(Action::Equip(cosmetic)), 96.0);
                                } else {
                                    p.spawn(caps(format!("$ {price}"), 14.0, INK));
                                    button(p, "BUY", RUST, (money >= *price).then_some(Action::Buy(cosmetic)), 96.0);
                                }
                            });
                        });
                    }
                });
        }
    });
}

fn slot_name(slot: Slot) -> &'static str {
    match slot {
        Slot::Helmet => "HEADGEAR",
        Slot::Camo => "CAMO",
        Slot::Finish => "WEAPON FINISH",
    }
}

fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), TextFont::from_font_size(size), TextColor(color))
}

fn caps(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (text(value, size, color), LetterSpacing::Px(1.6))
}

fn row<'a>(p: &'a mut ChildSpawnerCommands, pad: f32) -> EntityCommands<'a> {
    p.spawn((
        Node {
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(24),
            padding: UiRect::vertical(px(pad)),
            border: UiRect::bottom(px(1)),
            ..default()
        },
        BorderColor::all(FAINT),
    ))
}

/// `None` draws the button greyed out, for things you cannot afford.
fn button(p: &mut ChildSpawnerCommands, label: &str, color: Color, action: Option<Action>, width: f32) {
    let node = Node {
        width: px(width),
        justify_content: JustifyContent::Center,
        padding: UiRect::vertical(px(8)),
        border: px(1).all(),
        ..default()
    };
    match action {
        Some(action) => {
            p.spawn((
                ShopButton(Press::Act(action), color.with_alpha(0.18), Color::NONE),
                Hovered::default(),
                node,
                BorderColor::all(color),
                BackgroundColor(Color::NONE),
            ))
            .with_child(caps(label, 12.0, color));
        }
        None => {
            p.spawn((node, BorderColor::all(FAINT))).with_child(caps(label, 12.0, FAINT));
        }
    }
}

fn status(p: &mut ChildSpawnerCommands, label: &str, color: Color, width: f32) {
    p.spawn(Node { width: px(width), justify_content: JustifyContent::Center, padding: UiRect::vertical(px(9)), ..default() })
        .with_child(caps(label, 12.0, color));
}

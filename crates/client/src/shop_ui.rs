use bevy::{
    picking::hover::Hovered,
    prelude::*,
    text::LetterSpacing,
    window::{CursorOptions, PrimaryWindow},
};
use kickback_sim::{
    Event, GRENADE_LIMIT, GrenadeKind, PlayerId, Soldier, Team, WeaponKind, World,
    net::ClientMsg,
    rules::{MAX_SPREE, STRIKE_COST},
    shop::{self, Cosmetic, Loadout, Slot},
    weapons::WeaponStats,
};

use crate::{
    LocalPlayer, Sim, SimEvent,
    net_client::{NetStatus, ToServer},
    progress::{self, Profile},
};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const FAINT: Color = Color::srgba(0.93, 0.92, 0.88, 0.16);
const RUST: Color = Color::srgb(0.84, 0.38, 0.27);
const SLATE: Color = Color::srgb(0.5, 0.62, 0.84);
const GOLD: Color = Color::srgb(0.93, 0.74, 0.36);
const PANEL: Color = Color::srgba(0.025, 0.03, 0.04, 0.72);
const SHADE: Color = Color::srgb(0.02, 0.025, 0.03);
const OPEN_TIME: f32 = 0.2;
const CLOSE_TIME: f32 = 0.14;

pub struct ShopUiPlugin;

impl Plugin for ShopUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShopOpen>()
            .init_resource::<Tab>()
            .add_systems(Startup, (setup, demo))
            .add_systems(Update, (toggle, keys_pick, slide, rebuild, fade, hover).chain())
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
    /// Unlocks a look and puts it on.
    Wear(Cosmetic),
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
pub struct ShopButton(Press, Color, Color);

/// How far the menu has slid in, 0 to 1.
#[derive(Component)]
struct ShopRoot(f32);

/// Offline only. Online the server applies the action.
fn act(world: &mut World, me: PlayerId, action: Action) {
    // The menu shows only valid actions, so an error here changes nothing worth showing.
    let _ = match action {
        Action::Wear(item) => shop::buy(world, me, item).and_then(|_| shop::equip(world, me, item)),
        Action::BuyWeapon(kind) => shop::buy_weapon(world, me, kind),
        Action::BuyGrenade(kind) => shop::buy_grenade(world, me, kind),
        Action::Equip(cosmetic) => shop::equip(world, me, cosmetic),
    };
}

fn client_msgs(action: Action) -> Vec<ClientMsg> {
    let equip = |c: Cosmetic| ClientMsg::Equip { slot: c.slot as u8, style: c.style };
    match action {
        Action::Wear(item) => {
            let index = shop::catalog().iter().position(|i| i.cosmetic == item).expect("menu shows only catalog items");
            vec![ClientMsg::Buy { item: index as u16 }, equip(item)]
        }
        Action::BuyWeapon(weapon) => vec![ClientMsg::BuyWeapon { weapon }],
        Action::BuyGrenade(kind) => vec![ClientMsg::BuyGrenade { kind }],
        Action::Equip(cosmetic) => vec![equip(cosmetic)],
    }
}

/// `KICKBACK_SHOP_DEMO=weapons|cosmetics` opens the menu with a few things picked, for `--shot`.
fn demo(mut open: ResMut<ShopOpen>, mut tab: ResMut<Tab>, mut sim: ResMut<Sim>, me: Res<LocalPlayer>) {
    let Ok(value) = std::env::var("KICKBACK_SHOP_DEMO") else { return };
    open.0 = true;
    *tab = if value == "cosmetics" { Tab::Cosmetics } else { Tab::Weapons };
    let s = sim.0.soldier_mut(me.0).unwrap();
    s.spree = 3;
    s.alive = true;
    act(&mut sim.0, me.0, Action::Wear(Cosmetic { slot: Slot::Camo, style: 1 }));
    act(&mut sim.0, me.0, Action::BuyWeapon(WeaponKind::Rifle));
    act(&mut sim.0, me.0, Action::BuyGrenade(GrenadeKind::Frag));
    act(&mut sim.0, me.0, Action::BuyGrenade(GrenadeKind::Smoke));
}

fn backdrop(alpha: f32) -> BackgroundGradient {
    // Dark behind the panel on the left, clear on the right, so the game stays in view.
    BackgroundGradient::from(LinearGradient::to_right(vec![
        ColorStop::percent(SHADE.with_alpha(0.88 * alpha), 0.0),
        ColorStop::percent(SHADE.with_alpha(0.72 * alpha), 45.0),
        ColorStop::percent(SHADE.with_alpha(0.0), 80.0),
    ]))
}

fn setup(mut commands: Commands) {
    commands.spawn((
        ShopRoot(0.0),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            padding: UiRect::new(px(72), px(72), px(48), px(40)),
            display: Display::None,
            ..default()
        },
        backdrop(0.0),
        GlobalZIndex(100),
    ));
}

/// B opens and closes it. It also opens when the player dies, and closes again when the player is back up. On the first
/// spawn without a primary it opens too, and closes once a primary is picked.
#[allow(clippy::too_many_arguments)]
fn toggle(
    keys: Res<ButtonInput<KeyCode>>,
    mut open: ResMut<ShopOpen>,
    mut events: MessageReader<SimEvent>,
    me: Res<LocalPlayer>,
    sim: Res<Sim>,
    mut opened_on_death: Local<bool>,
    mut opened_on_spawn: Local<bool>,
    mut greeted: Local<Option<PlayerId>>,
    cursor: Option<Single<&mut CursorOptions, With<PrimaryWindow>>>,
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
) {
    #[cfg(feature = "menu")]
    let in_game = !menu.0;
    #[cfg(not(feature = "menu"))]
    let in_game = true;
    let me_soldier = sim.0.soldier(me.0);
    if events.read().any(|e| matches!(e.0, Event::Killed { victim, .. } if victim == me.0)) && !open.0 {
        (open.0, *opened_on_death, *opened_on_spawn) = (true, true, false);
    } else if *opened_on_death && me_soldier.is_some_and(|s| s.alive) {
        (open.0, *opened_on_death) = (false, false);
    } else if *opened_on_spawn && me_soldier.is_some_and(|s| s.has_primary()) {
        (open.0, *opened_on_spawn) = (false, false);
    } else if in_game && *greeted != Some(me.0) && me_soldier.is_some_and(|s| s.alive) {
        *greeted = Some(me.0);
        if !open.0 && me_soldier.is_some_and(|s| !s.has_primary()) {
            (open.0, *opened_on_spawn) = (true, true);
        }
    }
    if keys.just_pressed(KeyCode::KeyB) {
        (*opened_on_death, *opened_on_spawn) = (false, false);
        open.0 = !open.0;
    } else if open.0 && keys.just_pressed(KeyCode::Escape) {
        (open.0, *opened_on_spawn) = (false, false);
    }
    if open.is_changed()
        && let Some(mut cursor) = cursor
    {
        cursor.visible = open.0;
    }
}

/// Slides the menu in from the left and fades the backdrop with it.
fn slide(time: Res<Time>, open: Res<ShopOpen>, root: Single<(&mut ShopRoot, &mut Node, &mut BackgroundGradient)>) {
    let (mut root, mut node, mut gradient) = root.into_inner();
    let step = time.delta_secs() / if open.0 { OPEN_TIME } else { -CLOSE_TIME };
    let t = (root.0 + step).clamp(0.0, 1.0);
    if t == root.0 {
        return;
    }
    root.0 = t;
    node.display = if t > 0.0 { Display::Flex } else { Display::None };
    *gradient = backdrop(ease(t));
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn fade(
    root: Single<(Entity, &ShopRoot)>,
    children: Query<&Children>,
    mut colors: Query<(Option<&mut TextColor>, Option<&mut BackgroundColor>, Option<&mut BorderColor>, Option<&mut TextShadow>)>,
) {
    let (entity, root) = *root;
    if root.0 > 0.0 && root.0 < 1.0 {
        crate::fade_tree(entity, ease(root.0), &children, &mut colors);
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
        to_server.write_batch(client_msgs(action).into_iter().map(ToServer));
    }
    act(world, me, action);
}

/// Keys that pick the primaries in order, and their labels.
const PICK_KEYS: [(KeyCode, &str); 11] = [
    (KeyCode::Digit1, "1"),
    (KeyCode::Digit2, "2"),
    (KeyCode::Digit3, "3"),
    (KeyCode::Digit4, "4"),
    (KeyCode::Digit5, "5"),
    (KeyCode::Digit6, "6"),
    (KeyCode::Digit7, "7"),
    (KeyCode::Digit8, "8"),
    (KeyCode::Digit9, "9"),
    (KeyCode::Digit0, "0"),
    (KeyCode::Minus, "-"),
];

/// Left and right arrows switch tabs. On the weapons tab 1 to 0 and minus pick a primary, Shift with a number a sidearm
/// or grenade.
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
    let Some(n) = PICK_KEYS.iter().position(|&(k, _)| keys.just_pressed(k)) else { return };
    let action = if keys.pressed(KeyCode::ShiftLeft) {
        let sidearms = WeaponKind::SECONDARIES;
        match sidearms.get(n) {
            Some(&kind) => Some(Action::BuyWeapon(kind)),
            None => GrenadeKind::ALL.get(n - sidearms.len()).map(|&kind| Action::BuyGrenade(kind)),
        }
    } else {
        WeaponKind::PRIMARIES.get(n).map(|&kind| Action::BuyWeapon(kind))
    };
    if let Some(action) = action {
        apply(&mut sim.0, me.0, action, online.is_some(), &mut to_server);
    }
}

fn buy_clock(sim: &World, s: &Soldier) -> &'static str {
    match () {
        _ if !s.alive => "PICK THE GEAR YOU COME BACK WITH",
        _ if kickback_sim::rules::can_buy(sim, s) => "YOU CAN CHANGE GEAR HERE",
        _ => "CHANGE GEAR IN YOUR BASE OR AT A FOB YOU HOLD",
    }
}

/// What the loadout menu shows of a soldier. It is rebuilt when this changes.
#[derive(Clone, PartialEq)]
struct Shown {
    tab: Tab,
    loadout: Loadout,
    spree: u32,
    team: Team,
    /// Gear can also be picked while dead, for the next spawn.
    can_pick: bool,
    primary: Option<WeaponKind>,
    secondary: WeaponKind,
    grenades: [u8; 3],
    /// Looks unlock with the player's rank.
    rank: u32,
}

impl Shown {
    fn of(tab: Tab, s: &Soldier, can_buy: bool, rank: u32) -> Shown {
        Shown {
            tab,
            rank,
            loadout: s.loadout.clone(),
            spree: s.spree,
            team: s.team,
            can_pick: can_buy || !s.alive,
            // A dead soldier sees the gear of the next spawn.
            primary: if s.alive { s.has_primary().then_some(s.weapon.kind) } else { (s.kit.primary != WeaponKind::Pistol).then_some(s.kit.primary) },
            secondary: if s.alive { s.secondary.kind } else { s.kit.secondary },
            grenades: if s.alive { s.grenades } else { s.kit.grenades },
        }
    }
}

/// Rebuilt on change, and every frame while it slides so the fade starts from fresh colours.
#[allow(clippy::too_many_arguments)]
fn rebuild(
    mut commands: Commands,
    tab: Res<Tab>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    profile: Res<Profile>,
    root: Single<(Entity, &ShopRoot)>,
    mut last: Local<Option<Shown>>,
) {
    let Some(s) = sim.0.soldier(me.0) else { return };
    let shown = Shown::of(*tab, s, kickback_sim::rules::can_buy(&sim.0, s), progress::rank(profile.xp).0);
    let (root, ShopRoot(t)) = *root;
    let sliding = *t > 0.0 && *t < 1.0;
    if *t == 0.0 || (!sliding && last.as_ref() == Some(&shown)) {
        return;
    }
    *last = Some(shown.clone());
    let tab = shown.tab;
    let accent = if shown.team == Team::Red { RUST } else { SLATE };
    let shift = -36.0 * (1.0 - ease(*t));

    let panel = Node { width: percent(100), max_width: px(1040), height: percent(100), flex_direction: FlexDirection::Column, ..default() };
    commands.entity(root).despawn_children().with_children(|p| {
        p.spawn((panel, UiTransform::from_translation(Val2::px(shift, 0.0)))).with_children(|p| {
            p.spawn((
                Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::FlexEnd, padding: UiRect::bottom(px(14)), border: UiRect::bottom(px(1)), ..default() },
                BorderColor::all(FAINT),
            ))
            .with_children(|p| {
                p.spawn(Node { align_items: AlignItems::FlexEnd, column_gap: px(24), ..default() }).with_children(|p| {
                    p.spawn((text("LOADOUT", 40.0, INK), LetterSpacing::Px(4.0), Node { margin: UiRect::right(px(20)), ..default() }));
                    for t in Tab::ALL {
                        let active = t == tab;
                        p.spawn((
                            ShopButton(Press::Tab(t), INK.with_alpha(0.06), Color::NONE),
                            Hovered::default(),
                            Node { padding: UiRect::new(px(4), px(4), px(6), px(8)), border: UiRect::bottom(px(2)), margin: UiRect::bottom(px(4)), ..default() },
                            BorderColor::all(if active { accent } else { Color::NONE }),
                            BackgroundColor(Color::NONE),
                        ))
                        .with_child(caps(t.name(), 14.0, if active { INK } else { DIM }));
                    }
                    p.spawn((caps("ARROWS SWITCH", 10.0, DIM), Node { margin: UiRect::bottom(px(14)), ..default() }));
                });
                spree_meter(p, shown.spree);
            });

            p.spawn(Node { flex_grow: 1.0, flex_direction: FlexDirection::Column, padding: UiRect::vertical(px(22)), ..default() })
                .with_children(|p| match tab {
                    Tab::Weapons => weapons(p, &shown, accent),
                    Tab::Cosmetics => cosmetics(p, &shown.loadout, shown.rank, accent),
                });

            p.spawn(Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Center, ..default() }).with_children(|p| {
                p.spawn(caps(buy_clock(&sim.0, s), 12.0, if shown.can_pick { GOLD } else { DIM }));
                p.spawn(Node { align_items: AlignItems::Center, column_gap: px(8), ..default() }).with_children(|p| {
                    p.spawn(keycap("B", DIM));
                    p.spawn(caps("CLOSE", 12.0, DIM));
                });
            });
        });
    });
}

/// Spree points as gold pips, as on the HUD.
fn spree_meter(p: &mut ChildSpawnerCommands, spree: u32) {
    p.spawn(Node { flex_direction: FlexDirection::Column, align_items: AlignItems::FlexEnd, row_gap: px(6), ..default() }).with_children(|p| {
        p.spawn(Node { align_items: AlignItems::Baseline, column_gap: px(10), ..default() }).with_children(|p| {
            p.spawn(caps("SPREE", 11.0, DIM));
            p.spawn(text(spree.to_string(), 26.0, GOLD));
        });
        p.spawn(Node { column_gap: px(3), ..default() }).with_children(|p| {
            for i in 0..MAX_SPREE {
                p.spawn((Node { width: px(12), height: px(6), ..default() }, BackgroundColor(if i < spree { GOLD } else { FAINT })));
            }
        });
    });
}

fn weapons(p: &mut ChildSpawnerCommands, shown: &Shown, accent: Color) {
    let all = WeaponKind::PRIMARIES.iter().chain(&WeaponKind::SECONDARIES).map(|k| k.stats());
    let top = all.fold([0.0f32; 3], |m, st| {
        let v = bars(&st);
        [m[0].max(v[0]), m[1].max(v[1]), m[2].max(v[2])]
    });
    let owned = |kind: WeaponKind| shown.primary == Some(kind) || shown.secondary == kind;
    p.spawn(Node { column_gap: px(28), ..default() }).with_children(|p| {
        p.spawn(column()).with_children(|p| {
            section_head(p, "PRIMARY", "FREE   1 TO 0, MINUS", accent, true);
            for (&kind, (_, key)) in WeaponKind::PRIMARIES.iter().zip(PICK_KEYS) {
                let pick = (shown.can_pick && !owned(kind)).then_some(Action::BuyWeapon(kind));
                weapon_row(p, kind, key.to_string(), owned(kind), pick, "FREE".into(), accent, top);
            }
        });
        p.spawn(column()).with_children(|p| {
            section_head(p, "SIDEARM", "FREE   SHIFT 1 TO 9", accent, true);
            let sidearms = WeaponKind::SECONDARIES;
            for (n, &kind) in sidearms.iter().enumerate() {
                let pick = (shown.can_pick && !owned(kind)).then_some(Action::BuyWeapon(kind));
                weapon_row(p, kind, format!("S{}", n + 1), owned(kind), pick, "FREE".into(), accent, top);
            }
            for (i, kind) in GrenadeKind::ALL.into_iter().enumerate() {
                let count = shown.grenades[i];
                let pick = (shown.can_pick && count < GRENADE_LIMIT).then_some(Action::BuyGrenade(kind));
                grenade_row(p, kind, format!("S{}", sidearms.len() + i + 1), count, pick);
            }
            p.spawn(Node { height: px(22), ..default() });
            section_head(p, "SPREE REWARD", "KILLS AND CAPTURES EARN POINTS", GOLD, false);
            let ready = shown.spree >= STRIKE_COST;
            shop_row(p, false, None, GOLD).with_children(|p| {
                p.spawn((Node { width: px(28), ..default() }, children![keycap("T", if ready { GOLD } else { DIM })]));
                p.spawn(Node { flex_grow: 1.0, flex_direction: FlexDirection::Column, row_gap: px(2), ..default() }).with_children(|p| {
                    p.spawn((text("ARTILLERY BARRAGE", 17.0, if ready { INK } else { DIM }), TextLayout::no_wrap()));
                    p.spawn(caps("SHELLS RAIN ON THE AREA UNDER YOUR CURSOR", 10.0, DIM));
                });
                p.spawn((Node { width: px(64), ..default() }, caps(format!("{STRIKE_COST} PTS"), 11.0, GOLD.with_alpha(if ready { 1.0 } else { 0.4 }))));
            });
        });
    });
}

fn column() -> Node {
    Node { flex_grow: 1.0, flex_basis: px(0), flex_direction: FlexDirection::Column, row_gap: px(2), ..default() }
}

/// A section title on a dark plate, with its accent line on top. Free sections show the stat column names.
fn section_head(p: &mut ChildSpawnerCommands, title: &str, keys: &str, accent: Color, stats: bool) {
    p.spawn((
        Node { align_items: AlignItems::Center, column_gap: px(14), padding: UiRect::new(px(12), px(10), px(9), px(9)), border: UiRect::top(px(2)), margin: UiRect::bottom(px(4)), ..default() },
        BackgroundColor(PANEL),
        BorderColor::all(accent),
    ))
    .with_children(|p| {
        p.spawn((text(title, 15.0, INK), LetterSpacing::Px(3.0), TextLayout::no_wrap()));
        p.spawn((caps(keys, 10.0, DIM), TextLayout::no_wrap(), Node { flex_grow: 1.0, ..default() }));
        p.spawn((Node { width: px(64), ..default() }, caps(if stats { "COST" } else { "" }, 10.0, DIM)));
        for label in ["DMG", "RATE", "MAG"] {
            p.spawn((Node { width: px(52), ..default() }, caps(if stats { label } else { "" }, 10.0, DIM)));
        }
    });
}

/// Damage per trigger pull, shots per minute and magazine size.
fn bars(stats: &WeaponStats) -> [f32; 3] {
    let damage = stats.blast.as_ref().map_or(stats.damage * stats.pellets as f32, |b| b.damage);
    [damage, 60.0 / stats.fire_interval, stats.mag as f32]
}

/// A row that can be picked is a button. An owned row is filled with the accent colour. Others are dimmed.
fn shop_row<'a>(p: &'a mut ChildSpawnerCommands, owned: bool, pick: Option<Action>, accent: Color) -> EntityCommands<'a> {
    let base = if owned { accent.with_alpha(0.12) } else { PANEL.with_alpha(0.35) };
    let node = Node {
        align_items: AlignItems::Center,
        column_gap: px(14),
        padding: UiRect::new(px(10), px(10), px(7), px(7)),
        border: UiRect::left(px(2)),
        ..default()
    };
    let mut row = p.spawn((node, BorderColor::all(if owned { accent } else { Color::NONE }), BackgroundColor(base)));
    if let Some(action) = pick {
        row.insert((ShopButton(Press::Act(action), INK.with_alpha(0.035), base), Hovered::default()));
    }
    row
}

#[allow(clippy::too_many_arguments)]
fn weapon_row(p: &mut ChildSpawnerCommands, kind: WeaponKind, key: String, owned: bool, pick: Option<Action>, cost: String, accent: Color, top: [f32; 3]) {
    let stats = kind.stats();
    let ink = if owned || pick.is_some() { INK } else { DIM };
    shop_row(p, owned, pick, accent).with_children(|p| {
        p.spawn((Node { width: px(28), ..default() }, children![keycap(&key, DIM)]));
        p.spawn((Node { flex_grow: 1.0, ..default() }, text(stats.name, 17.0, ink), TextLayout::no_wrap()));
        let cost_color = if owned { ink } else if cost == "FREE" { DIM } else { accent.with_alpha(if pick.is_some() { 1.0 } else { 0.4 }) };
        p.spawn((Node { width: px(64), ..default() }, caps(if owned { "IN KIT".to_string() } else { cost }, 11.0, cost_color)));
        for (value, max) in bars(&stats).into_iter().zip(top) {
            p.spawn((Node { width: px(52), height: px(3), ..default() }, BackgroundColor(FAINT))).with_child((
                Node { width: percent((value / max).max(0.06) * 100.0), height: percent(100), ..default() },
                BackgroundColor(if owned { accent } else { ink.with_alpha(0.75) }),
            ));
        }
    });
}

fn grenade_row(p: &mut ChildSpawnerCommands, kind: GrenadeKind, key: String, count: u8, pick: Option<Action>) {
    let ink = if pick.is_some() { INK } else { DIM };
    shop_row(p, false, pick, INK).with_children(|p| {
        p.spawn((Node { width: px(28), ..default() }, children![keycap(&key, DIM)]));
        p.spawn((Node { flex_grow: 1.0, ..default() }, text(kind.name(), 17.0, ink), TextLayout::no_wrap()));
        p.spawn((Node { width: px(64), ..default() }, caps("FREE", 11.0, DIM)));
        p.spawn(Node { width: px(184), column_gap: px(3), align_items: AlignItems::Center, ..default() }).with_children(|p| {
            for i in 0..GRENADE_LIMIT {
                p.spawn((Node { width: px(10), height: px(10), border: px(1).all(), ..default() }, BorderColor::all(ink), BackgroundColor(if i < count { ink } else { Color::NONE })));
            }
        });
    });
}

fn cosmetics(p: &mut ChildSpawnerCommands, loadout: &Loadout, rank: u32, accent: Color) {
    p.spawn(Node { column_gap: px(28), ..default() }).with_children(|p| {
        for slot in Slot::ALL {
            p.spawn(column()).with_children(|p| {
                p.spawn((
                    Node { padding: UiRect::new(px(12), px(10), px(9), px(9)), border: UiRect::top(px(2)), margin: UiRect::bottom(px(4)), ..default() },
                    BackgroundColor(PANEL),
                    BorderColor::all(accent),
                ))
                .with_child((text(slot_name(slot), 15.0, INK), LetterSpacing::Px(3.0)));
                for (style, (name, _)) in slot.styles().iter().enumerate() {
                    let cosmetic = Cosmetic { slot, style: style as u8 };
                    let worn = loadout.equipped(slot) == cosmetic;
                    let needs = progress::unlock_rank(cosmetic);
                    let open = needs <= rank;
                    let action = if loadout.owns(cosmetic) { Action::Equip(cosmetic) } else { Action::Wear(cosmetic) };
                    shop_row(p, worn, (!worn && open).then_some(action), accent).with_children(|p| {
                        p.spawn((Node { flex_grow: 1.0, ..default() }, text(*name, 17.0, if open { INK } else { DIM })));
                        let (label, color) = match (worn, open) {
                            (true, _) => ("WORN".to_string(), INK),
                            (false, true) => ("WEAR".to_string(), DIM),
                            (false, false) => (format!("RANK {needs}"), GOLD),
                        };
                        p.spawn(caps(label, 11.0, color));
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
    (Text::new(value), crate::ui_font(size), TextColor(color))
}

fn caps(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (text(value, size, color), LetterSpacing::Px(1.8))
}

fn keycap(key: &str, color: Color) -> impl Bundle {
    (
        Node { min_width: px(18), justify_content: JustifyContent::Center, padding: UiRect::axes(px(4), px(1)), border: px(1).all(), ..default() },
        BorderColor::all(color),
        children![(Text::new(key), crate::ui_font(11.0), TextColor(color))],
    )
}

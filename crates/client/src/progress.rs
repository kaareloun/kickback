//! The local player's XP, rank, daily challenges and best streak, kept on this device.
//! Turns what happens in a match into awards: XP lines for the ticker, sounds and a short hitstop.

use std::collections::HashMap;

use bevy::{prelude::*, text::LetterSpacing};
use kickback_sim::{
    Cause, Event, Fits, HitZone, MAX_HEALTH, Mods, PlayerId, WeaponKind,
    rules,
    shop::{Cosmetic, Slot},
};

use crate::{LocalPlayer, Sim, SimEvent};

const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.55);
const TRACK: Color = Color::srgba(0.93, 0.92, 0.88, 0.16);
const GOLD: Color = Color::srgb(0.93, 0.74, 0.36);
const SILVER: Color = Color::srgb(0.8, 0.84, 0.9);
const BRONZE: Color = Color::srgb(0.82, 0.53, 0.33);
const STEEL: Color = Color::srgb(0.55, 0.6, 0.66);
const PANEL: Color = Color::srgba(0.025, 0.03, 0.04, 0.72);

/// Kills closer together than this chain into a double kill, a triple kill and so on.
const CHAIN_SECONDS: f32 = 4.0;
const CHALLENGE_XP: u32 = 750;
const FIRST_WIN_XP: u32 = 1000;
/// A kill from farther than this is a longshot, from closer than POINT_BLANK a point-blank kill.
const LONGSHOT: f32 = 1000.0;
/// Kills with one gun that reach the next mastery level, and the XP each level pays.
const MASTERY: [u32; 6] = [10, 25, 50, 100, 250, 500];
const ROMAN: [&str; 6] = ["I", "II", "III", "IV", "V", "VI"];
const MASTERY_XP: u32 = 250;
/// A soldier is about 1.8 m tall.
const UNITS_PER_METRE: f32 = kickback_sim::STAND_HEIGHT / 1.8;
const POINT_BLANK: f32 = 90.0;
const RANK_UP_SECONDS: f32 = 3.4;
/// The XP bar stays bright this long after XP comes in.
const BAR_GLOW: f32 = 2.5;

/// Looks unlock one by one as the rank goes up. Style 0 of each slot is always open.
pub const UNLOCKS: [(u32, Slot, u8); 13] = [
    (2, Slot::Camo, 1),
    (3, Slot::Helmet, 1),
    (4, Slot::Finish, 1),
    (5, Slot::Camo, 2),
    (6, Slot::Helmet, 2),
    (7, Slot::Finish, 2),
    (8, Slot::Camo, 3),
    (9, Slot::Helmet, 3),
    (10, Slot::Camo, 4),
    (12, Slot::Finish, 3),
    (14, Slot::Camo, 5),
    (16, Slot::Helmet, 4),
    (20, Slot::Finish, 4),
];

/// The rank that opens a look.
pub fn unlock_rank(c: Cosmetic) -> u32 {
    UNLOCKS.iter().find(|u| u.1 == c.slot && u.2 == c.style).map_or(1, |u| u.0)
}

fn look_name(slot: Slot, style: u8) -> String {
    slot.styles()[style as usize].0.to_uppercase()
}

/// XP from one rank to the next. Each rank takes 250 more than the one before.
fn step(rank: u32) -> u64 {
    // The first ranks come fast, so a new player ranks up in the first match.
    (300 * rank as u64).min(1000 + 250 * (rank as u64 - 1))
}

/// The rank for this much XP, the XP into it, and the XP it takes.
pub fn rank(xp: u64) -> (u32, u64, u64) {
    let (mut r, mut left) = (1, xp);
    while left >= step(r) {
        left -= step(r);
        r += 1;
    }
    (r, left, step(r))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Goal {
    Kills,
    Headshots,
    Captures,
    Wins,
    MultiKills,
    GunKills,
    SidearmKills,
    Streak,
    Longshots,
    Suppressions,
}

const GOALS: [(Goal, u32, &str); 10] = [
    (Goal::Kills, 12, "KILL 12 ENEMIES"),
    (Goal::Headshots, 5, "GET 5 HEADSHOT KILLS"),
    (Goal::Captures, 3, "TAKE 3 FOBS"),
    (Goal::Wins, 2, "WIN 2 ROUNDS"),
    (Goal::MultiKills, 2, "GET 2 DOUBLE KILLS"),
    (Goal::GunKills, 4, "KILL 4 FROM A FOB GUN"),
    (Goal::SidearmKills, 5, "KILL 5 WITH A SIDEARM"),
    (Goal::Streak, 5, "GET A 5 KILL STREAK"),
    (Goal::Longshots, 3, "GET 3 LONGSHOTS"),
    (Goal::Suppressions, 8, "SUPPRESS 8 ENEMIES"),
];

/// Three different challenges for each day, the same for every player.
fn challenges(day: u32) -> [usize; 3] {
    let mut order: Vec<usize> = (0..GOALS.len()).collect();
    fastrand::Rng::with_seed(u64::from(day).wrapping_mul(0x9e37_79b9_7f4a_7c15)).shuffle(&mut order);
    [order[0], order[1], order[2]]
}

#[derive(Resource, Clone, Default, PartialEq)]
pub struct Profile {
    pub xp: u64,
    pub best_streak: u32,
    /// Most kills in one match.
    best_kills: u32,
    /// Longest kill in metres.
    longest: u32,
    /// Kills per gun, by the gun's name.
    mastery: HashMap<String, u32>,
    /// The day the challenge progress is for, in days since 1970.
    day: u32,
    progress: [u32; 3],
    /// The last day a round was won. The first win of a day pays extra.
    won_on: u32,
    /// The parts picked for each gun.
    pub fits: Fits,
}

impl Profile {
    fn load() -> Profile {
        let mut p = Profile::default();
        for line in read().unwrap_or_default().lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let n = |v: &str| v.trim().parse().unwrap_or(0);
            match key.trim() {
                "xp" => p.xp = n(value),
                "best_streak" => p.best_streak = n(value) as u32,
                "best_kills" => p.best_kills = n(value) as u32,
                "longest" => p.longest = n(value) as u32,
                "mastery" => {
                    for (gun, kills) in value.split(',').filter_map(|g| g.split_once(':')) {
                        p.mastery.insert(gun.trim().to_string(), n(kills) as u32);
                    }
                }
                "parts" => {
                    for (gun, mods) in value.split(',').filter_map(|g| g.split_once(':')) {
                        if let Some(k) = WeaponKind::EVERY.into_iter().find(|k| k.stats().name == gun.trim()) {
                            p.fits[k as usize] = Mods(n(mods) as u8);
                        }
                    }
                }
                "day" => p.day = n(value) as u32,
                "won_on" => p.won_on = n(value) as u32,
                "progress" => {
                    for (slot, v) in p.progress.iter_mut().zip(value.split(',')) {
                        *slot = n(v) as u32;
                    }
                }
                _ => {}
            }
        }
        p.roll_day();
        p
    }

    pub fn save(&self) {
        let [a, b, c] = self.progress;
        let mastery: Vec<String> = self.mastery.iter().map(|(gun, kills)| format!("{gun}:{kills}")).collect();
        let parts: Vec<String> = WeaponKind::EVERY.iter().map(|&k| (k, self.fits[k as usize].0)).filter(|p| p.1 != 0).map(|(k, mods)| format!("{}:{mods}", k.stats().name)).collect();
        write(&format!(
            "xp={}\nbest_streak={}\nbest_kills={}\nlongest={}\nmastery={}\nparts={}\nday={}\nwon_on={}\nprogress={a},{b},{c}\n",
            self.xp,
            self.best_streak,
            self.best_kills,
            self.longest,
            mastery.join(","),
            parts.join(","),
            self.day,
            self.won_on
        ));
    }

    /// New challenges each day.
    fn roll_day(&mut self) {
        let day = today();
        if self.day != day {
            self.day = day;
            self.progress = [0; 3];
        }
    }

    /// Today's challenges: name, progress, target.
    pub fn challenges(&self) -> [(&'static str, u32, u32); 3] {
        let picks = challenges(self.day);
        std::array::from_fn(|i| {
            let (_, target, name) = GOALS[picks[i]];
            (name, self.progress[i].min(target), target)
        })
    }

    /// Adds to the challenges for this goal. A streak counts its best length.
    fn count(&mut self, goal: Goal, value: u32) {
        let picks = challenges(self.day);
        for (i, &pick) in picks.iter().enumerate() {
            if GOALS[pick].0 == goal {
                self.progress[i] = if goal == Goal::Streak { self.progress[i].max(value) } else { self.progress[i] + value };
            }
        }
    }

    fn done(&self) -> [bool; 3] {
        let picks = challenges(self.day);
        std::array::from_fn(|i| self.progress[i] >= GOALS[picks[i]].1)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read() -> Option<String> {
    std::fs::read_to_string(crate::config_file("profile")?).ok()
}

#[cfg(not(target_arch = "wasm32"))]
fn write(text: &str) {
    let Some(file) = crate::config_file("profile") else { return };
    // Progress that cannot be saved is only lost when the game closes.
    let _ = file.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(file, text);
}

#[cfg(not(target_arch = "wasm32"))]
fn today() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| (d.as_secs() / 86_400) as u32)
}

#[cfg(target_arch = "wasm32")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

#[cfg(target_arch = "wasm32")]
fn read() -> Option<String> {
    storage()?.get_item("kickback-profile").ok()?
}

#[cfg(target_arch = "wasm32")]
fn write(text: &str) {
    if let Some(s) = storage() {
        let _ = s.set_item("kickback-profile", text);
    }
}

#[cfg(target_arch = "wasm32")]
fn today() -> u32 {
    (js_sys::Date::now() / 86_400_000.0) as u32
}

/// Something the local player earned.
#[derive(Message, Clone)]
pub struct Award {
    pub xp: u32,
    pub label: String,
    pub kind: AwardKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AwardKind {
    /// Shown small in the ticker.
    Plain,
    /// A kill: chain 1 for the first, 2 for a double kill and so on.
    Kill { chain: u32 },
    /// Shown big and gold in the ticker.
    Medal,
    Challenge,
    /// The label is the new rank's number.
    RankUp,
    /// An artillery strike can be called now.
    StrikeReady,
}

/// XP earned this round, for the card at the round's end.
#[derive(Resource, Default)]
pub struct Round {
    xp: u32,
    kills: u32,
    /// The card has been shown since the round ended.
    shown: bool,
    /// 0..1, how far the XP has counted up on the card.
    counted: f32,
}

pub struct ProgressPlugin;

impl Plugin for ProgressPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<Award>()
            .insert_resource(Profile::load())
            .init_resource::<Round>()
            .add_systems(Startup, setup)
            .add_systems(Update, (award, xp_bar, rank_up, round_card, share_rank).chain());
    }
}

/// Kill state that has no sim field.
#[derive(Default)]
struct Track {
    chain_age: f32,
    chain: u32,
    /// Kills since the last death, per player.
    streaks: HashMap<PlayerId, u32>,
    /// Who killed the local player last.
    nemesis: Option<PlayerId>,
    /// Someone has killed this round.
    blood: bool,
    /// The best streak was beaten this life and called out.
    best_told: bool,
    /// The match's kill record was called out.
    kills_told: bool,
    /// An artillery strike could be called last frame.
    strike_ready: bool,
}

#[allow(clippy::too_many_arguments)]
fn award(
    mut events: MessageReader<SimEvent>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    time: Res<Time>,
    mut profile: ResMut<Profile>,
    mut round: ResMut<Round>,
    mut out: MessageWriter<Award>,
    mut track: Local<Track>,
) {
    track.chain_age += time.delta_secs();
    let w = &sim.0;
    let mut new: Vec<Award> = Vec::new();
    let mut add = |xp: u32, label: &str, kind: AwardKind| new.push(Award { xp, label: label.to_string(), kind });
    let mut kills_now = 0;
    let before = profile.clone();
    profile.roll_day();
    for SimEvent(event) in events.read() {
        match *event {
            Event::Killed { victim, killer, weapon, zone, cause, pos, .. } => {
                let victim_streak = track.streaks.remove(&victim).unwrap_or(0);
                if victim == me.0 {
                    track.chain = 0;
                    track.best_told = false;
                    track.nemesis = killer.filter(|&k| k != victim);
                }
                let Some(by) = killer.filter(|&k| k != victim) else { continue };
                let first = !track.blood;
                track.blood = true;
                let streak = {
                    let s = track.streaks.entry(by).or_insert(0);
                    *s += 1;
                    *s
                };
                if by != me.0 {
                    continue;
                }
                let Some(s) = w.soldier(me.0) else { continue };
                kills_now += 1;
                round.kills += 1;
                track.chain = if track.chain_age < CHAIN_SECONDS { track.chain + 1 } else { 1 };
                track.chain_age = 0.0;
                let head = zone == Some(HitZone::Head);
                let label = match (cause, head) {
                    (Some(Cause::Artillery), _) => "ARTILLERY KILL",
                    (Some(Cause::Grenade), _) => "GRENADE KILL",
                    (Some(Cause::Butt), _) => "RIFLE BUTT KILL",
                    (Some(Cause::Knife), _) => "KNIFE KILL",
                    (Some(Cause::Crushed), _) => "BROUGHT THE HOUSE DOWN",
                    (_, true) => "HEADSHOT KILL",
                    _ => "ENEMY KILLED",
                };
                add(if head { 150 } else { 100 }, label, AwardKind::Kill { chain: track.chain });
                match track.chain {
                    2 => add(100, "DOUBLE KILL", AwardKind::Medal),
                    3 => add(200, "TRIPLE KILL", AwardKind::Medal),
                    n if n > 3 => add(300, "MULTI KILL", AwardKind::Medal),
                    _ => {}
                }
                match streak {
                    3 => add(150, "3 KILL STREAK", AwardKind::Medal),
                    5 => add(300, "5 KILL STREAK", AwardKind::Medal),
                    10 => add(600, "10 KILL STREAK", AwardKind::Medal),
                    _ => {}
                }
                if first {
                    add(150, "FIRST BLOOD", AwardKind::Medal);
                }
                if track.nemesis == Some(victim) {
                    track.nemesis = None;
                    add(100, "REVENGE", AwardKind::Medal);
                }
                if victim_streak >= 3 {
                    add(100, "STREAK ENDED", AwardKind::Medal);
                }
                let far = s.pos.distance(pos);
                if far > LONGSHOT {
                    add(100, "LONGSHOT", AwardKind::Medal);
                    profile.count(Goal::Longshots, 1);
                } else if far < POINT_BLANK {
                    add(50, "POINT BLANK", AwardKind::Plain);
                }
                if !s.grounded && s.mount.is_none() {
                    add(75, "MID AIR KILL", AwardKind::Medal);
                }
                if s.health < MAX_HEALTH * 0.25 {
                    add(75, "CLOSE CALL", AwardKind::Medal);
                }
                if let Some(kind) = weapon {
                    let gun = kind.stats().name;
                    let kills = profile.mastery.entry(gun.to_string()).or_default();
                    *kills += 1;
                    if let Some(level) = MASTERY.iter().position(|&m| m == *kills) {
                        add(MASTERY_XP * (level as u32 + 1), &format!("{} MASTERY {}", gun.to_uppercase(), ROMAN[level]), AwardKind::Medal);
                    }
                }
                // A record only counts once there is one to beat, so the first kills do not all call out.
                if s.kills <= 1 {
                    track.kills_told = false;
                }
                if s.kills > profile.best_kills {
                    if profile.best_kills >= 3 && !track.kills_told {
                        track.kills_told = true;
                        add(200, "NEW BEST: MOST KILLS IN A MATCH", AwardKind::Medal);
                    }
                    profile.best_kills = s.kills;
                }
                let metres = (far / UNITS_PER_METRE) as u32;
                if weapon.is_some() && metres > profile.longest {
                    if profile.longest >= 20 {
                        add(150, &format!("NEW LONGEST KILL {metres} M"), AwardKind::Medal);
                    }
                    profile.longest = metres;
                }
                if streak > profile.best_streak && streak >= 3 && !track.best_told {
                    track.best_told = true;
                    add(0, "NEW BEST STREAK", AwardKind::Medal);
                }
                profile.best_streak = profile.best_streak.max(streak);
                profile.count(Goal::Kills, 1);
                profile.count(Goal::Streak, streak);
                if head {
                    profile.count(Goal::Headshots, 1);
                }
                if track.chain == 2 {
                    profile.count(Goal::MultiKills, 1);
                }
                if matches!(weapon, Some(WeaponKind::Minigun | WeaponKind::Mortar)) {
                    profile.count(Goal::GunKills, 1);
                }
                if weapon.is_some_and(|k| WeaponKind::SECONDARIES.contains(&k)) {
                    profile.count(Goal::SidearmKills, 1);
                }
            }
            Event::Suppressed { by, .. } if by == me.0 => {
                add(25, "ENEMY SUPPRESSED", AwardKind::Plain);
                profile.count(Goal::Suppressions, 1);
            }
            Event::Captured { fob, team } => {
                let mine = w.soldier(me.0).is_some_and(|s| s.alive && s.team == team && rules::fob_at(&w.map, s.pos) == Some(fob as usize));
                if mine {
                    add(150, "FOB TAKEN", AwardKind::Plain);
                    profile.count(Goal::Captures, 1);
                }
            }
            Event::RoundOver { winner } => {
                track.blood = false;
                let Some(s) = w.soldier(me.0) else { continue };
                if s.team == winner {
                    add(500, "ROUND WON", AwardKind::Medal);
                    profile.count(Goal::Wins, 1);
                    if profile.won_on != profile.day {
                        profile.won_on = profile.day;
                        add(FIRST_WIN_XP, "FIRST WIN OF THE DAY", AwardKind::Medal);
                    }
                } else {
                    add(150, "ROUND PLAYED", AwardKind::Plain);
                }
            }
            _ => {}
        }
    }
    if kills_now >= 2 {
        add(150, "COLLATERAL", AwardKind::Medal);
    }
    let ready = match (w.soldier(me.0), w.spectator(me.0)) {
        (Some(s), _) => s.alive && s.spree >= rules::STRIKE_COST,
        (None, Some(eye)) => eye.strike_in <= 0.0,
        _ => false,
    };
    if ready && !track.strike_ready {
        add(0, "ARTILLERY READY", AwardKind::StrikeReady);
    }
    track.strike_ready = ready;
    let done = if before.day == profile.day { before.done() } else { [false; 3] };
    let picks = challenges(profile.day);
    for (i, now) in profile.done().into_iter().enumerate() {
        if now && !done[i] {
            add(CHALLENGE_XP, GOALS[picks[i]].2, AwardKind::Challenge);
        }
    }
    if new.is_empty() {
        if *profile != before {
            profile.save();
        }
        return;
    }
    let gained: u32 = new.iter().map(|a| a.xp).sum();
    let old_rank = rank(profile.xp).0;
    profile.xp += u64::from(gained);
    round.xp += gained;
    let new_rank = rank(profile.xp).0;
    if new_rank > old_rank {
        new.push(Award { xp: 0, label: new_rank.to_string(), kind: AwardKind::RankUp });
    }
    profile.save();
    out.write_batch(new);
}

#[derive(Component)]
struct XpBar;
#[derive(Component)]
struct XpFill;
#[derive(Component)]
struct XpRank;
#[derive(Component)]
struct XpCount;
#[derive(Component)]
struct RankUpBanner(f32, u32);
#[derive(Component)]
struct RoundCard;

fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(value), crate::ui_font(size), TextColor(color))
}

fn caps(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (text(value, size, color), LetterSpacing::Px(1.8))
}

fn setup(mut commands: Commands) {
    commands
        .spawn((
            XpBar,
            Node {
                position_type: PositionType::Absolute,
                bottom: px(6),
                width: percent(100),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: px(10),
                ..default()
            },
            // Over the loadout menu, where the rank decides which looks are open.
            GlobalZIndex(110),
            Visibility::Inherited,
        ))
        .with_children(|p| {
            p.spawn((XpRank, caps("", 10.0, DIM)));
            p.spawn((Node { width: px(300), height: px(3), ..default() }, BackgroundColor(TRACK))).with_child((
                XpFill,
                Node { width: percent(0), height: percent(100), ..default() },
                BackgroundColor(GOLD),
            ));
            p.spawn((XpCount, caps("", 10.0, DIM)));
        });
    commands.spawn((
        RoundCard,
        Node { position_type: PositionType::Absolute, top: percent(50), width: percent(100), justify_content: JustifyContent::Center, display: Display::None, ..default() },
        GlobalZIndex(5),
    ));
}

/// Rank and XP along the bottom edge. The fill counts up to the new XP and the bar lights up gold for a moment.
#[allow(clippy::type_complexity)]
fn xp_bar(
    #[cfg(feature = "menu")] menu: Res<crate::menu::MenuOpen>,
    mut bar: Single<&mut Visibility, With<XpBar>>,
    profile: Res<Profile>,
    time: Res<Time>,
    mut awards: MessageReader<Award>,
    mut fill: Single<(&mut Node, &mut BackgroundColor), With<XpFill>>,
    mut texts: Query<(&mut Text, &mut TextColor, Has<XpRank>), Or<(With<XpRank>, With<XpCount>)>>,
    mut shown: Local<Option<f64>>,
    mut glow: Local<f32>,
) {
    #[cfg(feature = "menu")]
    bar.set_if_neq(if menu.0 { Visibility::Hidden } else { Visibility::Inherited });
    if awards.read().any(|a| a.xp > 0) {
        *glow = BAR_GLOW;
    }
    *glow = (*glow - time.delta_secs()).max(0.0);
    let target = profile.xp as f64;
    let xp = shown.get_or_insert(target);
    // Counts up quickly when far behind, so a big award still lands within a second or so.
    *xp += (target - *xp) * (1.0 - (-6.0 * time.delta_secs_f64()).exp());
    if (target - *xp).abs() < 1.0 {
        *xp = target;
    }
    let (r, into, need) = rank(xp.round() as u64);
    let lit = (*glow / 0.6).min(1.0);
    fill.0.width = percent(100.0 * into as f32 / need as f32);
    fill.1.0 = GOLD.with_alpha(0.5 + 0.5 * lit);
    for (mut t, mut color, is_rank) in &mut texts {
        let value = if is_rank { format!("RANK {r}") } else { format!("{into} / {need} XP") };
        if t.0 != value {
            t.0 = value;
        }
        color.0 = if is_rank { GOLD.with_alpha(0.6 + 0.4 * lit) } else { INK.with_alpha(0.4 + 0.5 * lit) };
    }
}

/// A big "RANK UP" in the middle of the screen, with what the new rank unlocks. A death or the open loadout
/// holds it back until the player is in the fight again.
#[allow(clippy::too_many_arguments)]
fn rank_up(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    #[cfg(feature = "shop_ui")] shop: Res<crate::shop_ui::ShopOpen>,
    mut waiting: Local<Option<u32>>,
    mut awards: MessageReader<Award>,
    mut banners: Query<(Entity, &mut RankUpBanner, &mut UiTransform)>,
) {
    if let Some(a) = awards.read().filter(|a| a.kind == AwardKind::RankUp).last() {
        *waiting = a.label.parse().ok();
    }
    let away = sim.0.soldier(me.0).is_some_and(|s| !s.alive);
    #[cfg(feature = "shop_ui")]
    let away = away || shop.0;
    if !away && let Some(r) = waiting.take() {
        let unlocked: Vec<String> = UNLOCKS.iter().filter(|u| u.0 == r).map(|u| look_name(u.1, u.2)).collect();
        for (e, ..) in &banners {
            commands.entity(e).despawn();
        }
        commands
            .spawn((
                RankUpBanner(0.0, r),
                Node { position_type: PositionType::Absolute, top: percent(37), width: percent(100), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(2), ..default() },
                UiTransform::default(),
                GlobalZIndex(150),
            ))
            .with_children(|p| {
                p.spawn((text("RANK UP", 14.0, GOLD), LetterSpacing::Px(6.0)));
                p.spawn((text(format!("RANK {r}"), 64.0, INK), LetterSpacing::Px(3.0)));
                for name in unlocked {
                    p.spawn(caps(format!("UNLOCKED   {name}"), 13.0, GOLD));
                }
            });
    }
    for (e, mut banner, mut transform) in &mut banners {
        banner.0 += time.delta_secs();
        if away {
            // Shown again after that, unless it was nearly over.
            if banner.0 < 0.5 * RANK_UP_SECONDS {
                *waiting = Some(banner.1);
            }
            commands.entity(e).despawn();
            continue;
        }
        if banner.0 > RANK_UP_SECONDS {
            commands.entity(e).despawn();
            continue;
        }
        // Pops in big, settles, then shrinks away at the end.
        let t = banner.0;
        let pop = 1.0 + 0.35 * (-t * 9.0).exp() * (t * 30.0).cos();
        let out = ((RANK_UP_SECONDS - t) / 0.3).clamp(0.0, 1.0);
        transform.scale = Vec2::splat(pop * (0.8 + 0.2 * out));
    }
}

/// The rank badge: the number on a plate whose colour climbs from steel to bronze, silver and gold.
pub fn rank_badge(rank: u16, size: f32) -> impl Bundle {
    let tier = match rank {
        0..5 => STEEL,
        5..10 => BRONZE,
        10..20 => SILVER,
        _ => GOLD,
    };
    (
        Node {
            min_width: px(size * 1.9),
            padding: UiRect::axes(px(size * 0.35), px(1)),
            border_radius: BorderRadius::all(px(3)),
            justify_content: JustifyContent::Center,
            ..default()
        },
        BackgroundColor(tier.with_alpha(0.22)),
        children![text(rank.to_string(), size, tier)],
    )
}

/// Puts the local rank on the local soldier, for the scoreboard. `net_client` sends it to the server.
fn share_rank(profile: Res<Profile>, me: Res<LocalPlayer>, mut sim: ResMut<Sim>) {
    let r = rank(profile.xp).0 as u16;
    if sim.0.soldier(me.0).is_some_and(|s| s.rank != r)
        && let Some(s) = sim.0.soldier_mut(me.0)
    {
        s.rank = r;
    }
}

/// At the round's end: XP earned this round, counted up, the bar to the next rank, the next unlock and today's challenges.
/// While the scoreboard is open the card shows inside it instead, under the teams.
fn round_card(
    mut commands: Commands,
    sim: Res<Sim>,
    profile: Res<Profile>,
    time: Res<Time>,
    #[cfg(feature = "scoreboard")] board: Res<crate::scoreboard::ScoreboardOpen>,
    mut round: ResMut<Round>,
    card: Single<(Entity, &mut Node), With<RoundCard>>,
) {
    let (entity, mut node) = card.into_inner();
    let over = sim.0.round_over_in > 0.0;
    if !over {
        if round.shown {
            *round = Round::default();
        }
        node.display = Display::None;
        return;
    }
    if !round.shown {
        round.shown = true;
        round.counted = 0.0;
    }
    round.counted = (round.counted + time.delta_secs() / 1.4).min(1.0);
    #[cfg(feature = "scoreboard")]
    if board.0 {
        node.display = Display::None;
        return;
    }
    node.display = Display::Flex;
    commands.entity(entity).despawn_children().with_children(|p| round_summary(p, &profile, &round));
}

/// What the player is close to, for the screen while dead: the next rank, the nearest daily challenge,
/// and the next mastery level of the gun.
pub fn goals(profile: &Profile, gun: WeaponKind) -> String {
    let (r, into, need) = rank(profile.xp);
    let mut next = format!("{} XP TO RANK {}", need - into, r + 1);
    if let Some(&(_, slot, style)) = UNLOCKS.iter().find(|u| u.0 == r + 1) {
        next += &format!("   UNLOCKS {}", look_name(slot, style));
    }
    let mut lines = vec![next];
    let share = |c: &(&str, u32, u32)| c.1 as f32 / c.2 as f32;
    if let Some((name, have, target)) = profile.challenges().into_iter().filter(|c| c.1 < c.2).max_by(|a, b| share(a).total_cmp(&share(b))) {
        lines.push(format!("{name}   {have} / {target}"));
    }
    let name = gun.stats().name;
    let kills = profile.mastery.get(name).copied().unwrap_or(0);
    if let Some(level) = MASTERY.iter().position(|&m| m > kills) {
        lines.push(format!("{}   {kills} / {} KILLS TO MASTERY {}", name.to_uppercase(), MASTERY[level], ROMAN[level]));
    }
    lines.join("\n")
}

pub fn round_summary(p: &mut ChildSpawnerCommands, profile: &Profile, round: &Round) {
    let k = 1.0 - (1.0 - round.counted).powi(3);
    let xp = (round.xp as f32 * k).round() as u32;
    let (r, into, need) = rank(profile.xp);
    let next = UNLOCKS.iter().find(|u| u.0 > r);
    p.spawn((
        Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            min_width: px(360),
            padding: UiRect::new(px(32), px(32), px(12), px(14)),
            border: UiRect::top(px(2)),
            row_gap: px(6),
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(GOLD),
    ))
    .with_children(|p| {
        p.spawn(Node { column_gap: px(14), align_items: AlignItems::Center, ..default() }).with_children(|p| {
            p.spawn((text("ROUND XP", 11.0, GOLD), LetterSpacing::Px(3.0)));
            p.spawn(text(format!("+{xp}"), 30.0, INK));
        });
        p.spawn(Node { column_gap: px(10), align_items: AlignItems::Center, ..default() }).with_children(|p| {
            p.spawn(caps(format!("RANK {r}"), 11.0, GOLD));
            p.spawn((Node { width: px(220), height: px(4), ..default() }, BackgroundColor(TRACK)))
                .with_child((Node { width: percent(100.0 * into as f32 / need as f32), height: percent(100), ..default() }, BackgroundColor(GOLD)));
            p.spawn(caps(format!("{} XP TO GO", need - into), 10.0, DIM));
        });
        if let Some(&(at, slot, style)) = next {
            p.spawn(caps(format!("NEXT UNLOCK   {} AT RANK {at}", look_name(slot, style)), 10.0, DIM));
        }
        p.spawn((caps("DAILY CHALLENGES", 10.0, GOLD), Node { margin: UiRect::top(px(6)), ..default() }));
        for (name, have, target) in profile.challenges() {
            let done = have >= target;
            p.spawn(Node { column_gap: px(12), width: percent(100), justify_content: JustifyContent::SpaceBetween, ..default() }).with_children(|p| {
                p.spawn(caps(name, 11.0, if done { GOLD } else { INK }));
                p.spawn(caps(if done { "DONE".to_string() } else { format!("{have} / {target}") }, 11.0, if done { GOLD } else { DIM }));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_take_more_xp_each_time_and_unlocks_climb() {
        assert_eq!(rank(0), (1, 0, 300));
        assert_eq!(rank(300), (2, 0, 600));
        assert_eq!(rank(899), (2, 599, 600));
        assert_eq!(rank(1_000_000).2, 1000 + 250 * (rank(1_000_000).0 as u64 - 1));
        assert!(UNLOCKS.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(UNLOCKS.len(), Slot::ALL.iter().map(|s| s.styles().len() - 1).sum::<usize>());
    }

    #[test]
    fn each_day_has_three_different_challenges() {
        for day in 0..50 {
            let [a, b, c] = challenges(day);
            assert!(a != b && b != c && a != c);
        }
    }
}

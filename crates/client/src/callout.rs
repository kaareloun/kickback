//! Big callouts across the screen when the fight turns: FOBs taken, lost or under attack, a new round,
//! the lead changing hands, the clock running out, a team wiped out and artillery coming in.

use std::collections::VecDeque;

use bevy::{
    prelude::*,
    text::LetterSpacing,
    ui::{BackgroundGradient, ColorStop, Gradient, RadialGradient, RadialGradientShape, UiPosition},
};
use kickback_sim::{
    Event, Team, World,
    rules::{self, FOBS, ROUND_POINTS, ROUNDS_TO_WIN},
};

use crate::{LocalPlayer, Sim, SimEvent, camera::{FreeLook, Shake}};

pub const FOB_NAMES: [&str; FOBS] = ["A", "B", "C", "D", "E"];

// The HUD's colours.
const INK: Color = Color::srgb(0.93, 0.92, 0.88);
const RUST: Color = Color::srgb(0.84, 0.38, 0.27);
const SLATE: Color = Color::srgb(0.5, 0.62, 0.84);
const GOLD: Color = Color::srgb(0.93, 0.74, 0.36);
const AMBER: Color = Color::srgb(0.98, 0.6, 0.18);
const PANEL: Color = Color::srgba(0.025, 0.03, 0.04, 0.8);

/// Seconds a callout stays when nothing waits behind it, and when another one waits.
const SHOW: f32 = 2.8;
const SHOW_BUSY: f32 = 1.6;
const OUT: f32 = 0.35;
const MAX_WAITING: usize = 3;
/// The same kind of callout is not repeated sooner than this.
const ATTACK_QUIET: f32 = 20.0;
const LEAD_QUIET: f32 = 25.0;
const WIPE_QUIET: f32 = 10.0;
const STRIKE_QUIET: f32 = 6.0;
/// Artillery called this close to the player is called out.
const STRIKE_REACH: f32 = 1600.0;
/// Round points left when "near victory" is called out.
const NEAR_WIN: f32 = 50.0;

/// What the sound and the screen glow say: good for the player, bad, or a warning.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tone {
    Gain,
    Loss,
    Alert,
}

/// A callout as it goes up on screen. Written once, when it starts to show.
#[derive(Message, Clone)]
pub struct Callout {
    pub title: String,
    pub sub: String,
    pub tone: Tone,
    pub color: Color,
}

#[derive(Resource, Default)]
struct Waiting(VecDeque<Callout>);

#[derive(Component)]
struct Stage;

#[derive(Component)]
struct EdgeGlow;

pub struct CalloutPlugin;

impl Plugin for CalloutPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<Callout>().init_resource::<Waiting>().add_systems(Startup, setup).add_systems(Update, (watch, show).chain());
    }
}

fn setup(mut commands: Commands) {
    let full = Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() };
    commands.spawn((EdgeGlow, full, BackgroundGradient::default(), GlobalZIndex(119), Pickable::IGNORE));
    commands.spawn((
        Stage,
        Node {
            position_type: PositionType::Absolute,
            top: percent(17),
            width: percent(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            display: Display::None,
            ..default()
        },
        // Over the loadout screen, so a player who is shopping still sees the news.
        GlobalZIndex(120),
    ));
}

fn team_color(world: &World, team: Team) -> Color {
    if team == world.attackers { RUST } else { SLATE }
}

fn held(world: &World, team: Team) -> usize {
    (0..FOBS).filter(|&k| rules::owner(world, k) == Some(team)).count()
}

fn points(world: &World, team: Team) -> u32 {
    world.round_points[team.index()] as u32
}

/// Game state from the last frame, to see what changed.
#[derive(Default)]
struct Watch {
    /// Who held each FOB last frame, and who held it last at all this round.
    owner: [Option<Team>; FOBS],
    last_owner: [Option<Team>; FOBS],
    frozen: bool,
    round_left: f32,
    leader: Option<Team>,
    near_win: [bool; 2],
    alive: [usize; 2],
    /// When each kind was called out last.
    attack_at: [f32; FOBS],
    lead_at: f32,
    wipe_at: f32,
    strike_at: f32,
    /// The lamps were red, the train lay wrecked, and the dam had cracked and broken.
    red: bool,
    wrecked: bool,
    cracked: bool,
    broken: bool,
}

#[allow(clippy::too_many_arguments)]
fn watch(
    mut events: MessageReader<SimEvent>,
    sim: Res<Sim>,
    me: Res<LocalPlayer>,
    free: Res<FreeLook>,
    time: Res<Time>,
    mut waiting: ResMut<Waiting>,
    mut was: Local<Watch>,
) {
    let w = &sim.0;
    let now = time.elapsed_secs();
    let mine = w.soldier(me.0).map(|s| s.team);
    let live = w.round_over_in <= 0.0 && w.freeze_left <= 0.0;
    let mut say = |title: String, sub: String, tone: Tone, color: Color| {
        if waiting.0.len() >= MAX_WAITING {
            waiting.0.pop_front();
        }
        waiting.0.push_back(Callout { title, sub, tone, color });
    };

    if w.round_over_in > 0.0 {
        *was = Watch { attack_at: was.attack_at, ..default() };
    }
    if w.freeze_left > 0.0 {
        was.frozen = true;
    } else if was.frozen && w.round_over_in <= 0.0 {
        was.frozen = false;
        let round = w.score[0] + w.score[1] + 1;
        let point = |t: Team| w.score[t.index()] + 1 == ROUNDS_TO_WIN;
        let (title, sub, color) = match mine {
            _ if point(Team::Red) && point(Team::Blue) => ("FINAL ROUND".to_string(), "WINNER TAKES THE MATCH", GOLD),
            Some(t) if point(t) => ("MATCH POINT".to_string(), "WIN THIS ROUND TO WIN THE MATCH", GOLD),
            Some(t) if point(t.other()) => (format!("ROUND {round}"), "LOSE THIS ROUND AND THE MATCH IS OVER", INK),
            _ => (format!("ROUND {round}"), "TAKE THE FOBS", INK),
        };
        say(title, sub.into(), Tone::Gain, color);
    }

    let ear = w.soldier(me.0).filter(|s| s.alive).map(|s| s.pos).or(free.0);
    for SimEvent(event) in events.read() {
        match *event {
            Event::Captured { fob, team } => {
                let k = fob as usize;
                let name = FOB_NAMES[k];
                let before = was.last_owner[k];
                (was.owner[k], was.last_owner[k]) = (Some(team), Some(team));
                let count = held(w, team);
                let one_short = count == FOBS - 1;
                match mine {
                    Some(t) if t == team => {
                        let title = if before == Some(team.other()) { format!("FOB {name} SEIZED") } else { format!("FOB {name} TAKEN") };
                        let sub = if one_short { "ONE MORE FOB WINS THE ROUND".into() } else { format!("WE HOLD {count} OF {FOBS}") };
                        say(title, sub, Tone::Gain, team_color(w, team));
                    }
                    // The enemy taking its own far end of the map is only a line in the feed.
                    Some(t) if before != Some(t) && !one_short && ear.is_none_or(|e| (e.x - w.map.fobs[k].x).abs() > STRIKE_REACH) => {}
                    Some(t) => {
                        let title = if before == Some(t) { format!("FOB {name} LOST") } else { format!("ENEMY TOOK FOB {name}") };
                        let sub = if one_short { "ONE MORE AND THEY WIN THE ROUND".into() } else { format!("ENEMY HOLDS {count} OF {FOBS}") };
                        say(title, sub, Tone::Loss, team_color(w, team));
                    }
                    None => say(format!("{} TOOK FOB {name}", rules::team_name(w, team)), format!("{count} OF {FOBS} HELD"), Tone::Gain, team_color(w, team)),
                }
            }
            Event::StrikeCalled { pos } => {
                let near = ear.is_some_and(|e| (e.x - pos.x).abs() < STRIKE_REACH);
                let own = w.strikes.iter().any(|s| s.caller == Some(me.0) && (s.pos.x - pos.x).abs() < STRIKE_REACH);
                if live && near && !own && now - was.strike_at > STRIKE_QUIET {
                    was.strike_at = now;
                    say("INCOMING ARTILLERY".into(), "GET UNDER A ROOF OR GET CLEAR".into(), Tone::Alert, AMBER);
                }
            }
            _ => {}
        }
    }

    // An enemy stepping into one of our FOBs makes it neutral at once: it is under attack.
    for (k, name) in FOB_NAMES.iter().enumerate() {
        let owner = rules::owner(w, k);
        if live && mine.is_some() && was.owner[k] == mine && owner.is_none() && now - was.attack_at[k] > ATTACK_QUIET {
            was.attack_at[k] = now;
            say(format!("FOB {name} UNDER ATTACK"), "GET BACK AND HOLD IT".into(), Tone::Alert, AMBER);
        }
        was.owner[k] = owner;
        if owner.is_some() {
            was.last_owner[k] = owner;
        }
    }

    let (red, blue) = (w.round_points[0], w.round_points[1]);
    let leader = if red > blue + 1.0 { Some(Team::Red) } else if blue > red + 1.0 { Some(Team::Blue) } else { None };
    if let Some(lead) = leader.filter(|_| live) {
        if was.leader.is_some_and(|l| l != lead) && now - was.lead_at > LEAD_QUIET {
            was.lead_at = now;
            let score = format!("{} : {} ROUND POINTS", points(w, lead), points(w, lead.other()));
            match mine {
                Some(t) if t == lead => say("WE TAKE THE LEAD".into(), score, Tone::Gain, team_color(w, lead)),
                Some(_) => say("ENEMY TAKES THE LEAD".into(), score, Tone::Loss, team_color(w, lead)),
                None => say(format!("{} TAKES THE LEAD", rules::team_name(w, lead)), score, Tone::Gain, team_color(w, lead)),
            }
        }
        was.leader = Some(lead);
    }

    for team in [Team::Red, Team::Blue] {
        if !live || was.near_win[team.index()] || w.round_points[team.index()] < ROUND_POINTS - NEAR_WIN {
            continue;
        }
        was.near_win[team.index()] = true;
        let left = format!("{NEAR_WIN:.0} POINTS TO WIN THE ROUND");
        match mine {
            Some(t) if t == team => say("VICTORY IN SIGHT".into(), left, Tone::Gain, team_color(w, team)),
            Some(_) => say("ENEMY NEAR VICTORY".into(), "TAKE FOBS TO STOP THEIR POINTS".into(), Tone::Loss, team_color(w, team)),
            None => say(format!("{} NEAR VICTORY", rules::team_name(w, team)), left, Tone::Gain, team_color(w, team)),
        }
    }

    if let Some(train) = &w.train {
        let (red, wrecked) = (train.warns(), train.wreck.is_some());
        if live && red && !was.red {
            say("TRAIN COMING".into(), "GET OFF THE TRACK. IT STOPS OVER FOB C".into(), Tone::Alert, AMBER);
        }
        if live && train.wreck.is_some_and(|t| t < 1.0) && !was.wrecked {
            say("TRAIN WRECKED".into(), "NO MORE TRAINS THIS ROUND".into(), Tone::Alert, AMBER);
        }
        (was.red, was.wrecked) = (red, wrecked);
    }
    if let Some(dam) = &w.dam {
        let (cracked, broken) = (dam.burst.is_some(), dam.front().is_some());
        if live && dam.burst.is_some_and(|t| t < 1.0) && !was.cracked {
            say("THE DAM IS BREAKING".into(), "GET OUT OF THE VALLEY OR UP ON THE WALKWAYS".into(), Tone::Alert, AMBER);
        }
        if live && broken && was.cracked && !was.broken {
            say("FLOOD".into(), "THE WATER RISES OVER YOUR HEAD".into(), Tone::Loss, SLATE);
        }
        (was.cracked, was.broken) = (cracked, broken);
    }

    if live && was.round_left > 60.0 && w.round_left <= 60.0 {
        let sub = match mine {
            Some(t) => {
                let (a, b) = (points(w, t), points(w, t.other()));
                if a > b { format!("WE LEAD {a} : {b}") } else if a < b { format!("WE TRAIL {a} : {b}") } else { format!("DEAD EVEN {a} : {b}") }
            }
            None => format!("{} : {}", points(w, w.attackers), points(w, w.attackers.other())),
        };
        say("ONE MINUTE LEFT".into(), sub, Tone::Alert, AMBER);
    }
    if live && was.round_left > 0.0 && w.round_left <= 0.0 {
        say("OVERTIME".into(), "THE NEXT ROUND POINT WINS".into(), Tone::Alert, AMBER);
    }
    if w.freeze_left <= 0.0 {
        was.round_left = w.round_left;
    }

    for team in [Team::Red, Team::Blue] {
        let side = w.soldiers.iter().filter(|s| s.team == team && !s.new_joiner);
        let (size, alive) = side.fold((0, 0), |(n, a), s| (n + 1, a + s.alive as usize));
        let i = team.index();
        if live && size >= 2 && was.alive[i] > 0 && alive == 0 && now - was.wipe_at > WIPE_QUIET {
            was.wipe_at = now;
            match mine {
                Some(t) if t == team => say("TEAM WIPED OUT".into(), "HOLD ON UNTIL THE RESPAWN".into(), Tone::Loss, team_color(w, team.other())),
                Some(_) => say("ENEMY TEAM WIPED".into(), "PUSH NOW BEFORE THEY RESPAWN".into(), Tone::Gain, team_color(w, team.other())),
                None => say(format!("{} WIPED OUT", rules::team_name(w, team)), String::new(), Tone::Gain, team_color(w, team.other())),
            }
        }
        was.alive[i] = alive;
    }
}

/// The callout on screen, how long it has shown and how long it stays.
struct Current {
    callout: Callout,
    age: f32,
    life: f32,
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Overshoots a little past 1 before it settles.
fn back(t: f32) -> f32 {
    let (c1, x) = (1.9, t.clamp(0.0, 1.0) - 1.0);
    1.0 + (c1 + 1.0) * x * x * x + c1 * x * x
}

/// `color` across the screen, strongest at `peak` alpha in the middle and gone at both sides.
fn across(color: Color, peak: f32) -> BackgroundGradient {
    let fall = [(0.0, 0.0), (12.0, 0.2), (30.0, 0.75), (50.0, 1.0), (70.0, 0.75), (88.0, 0.2), (100.0, 0.0)];
    BackgroundGradient::from(LinearGradient::to_right(fall.into_iter().map(|(at, a)| ColorStop::percent(color.with_alpha(peak * a), at)).collect()))
}

/// Shows one callout at a time. A waiting one cuts the current one short. The band is rebuilt every frame while it shows.
#[allow(clippy::too_many_arguments)]
fn show(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<Sim>,
    mut waiting: ResMut<Waiting>,
    mut out: MessageWriter<Callout>,
    mut shake: ResMut<Shake>,
    #[cfg(feature = "shop_ui")] shop: Res<crate::shop_ui::ShopOpen>,
    stage: Single<(Entity, &mut Node), With<Stage>>,
    mut glow: Single<&mut BackgroundGradient, With<EdgeGlow>>,
    mut current: Local<Option<Current>>,
) {
    // The round banner takes over at the round's end.
    if sim.0.round_over_in > 0.0 {
        waiting.0.clear();
    }
    if let Some(c) = current.as_mut() {
        c.age += time.delta_secs();
        if !waiting.0.is_empty() {
            c.life = c.life.min(c.age.max(SHOW_BUSY - OUT) + OUT);
        }
        if c.age >= c.life {
            *current = None;
        }
    }
    if current.is_none()
        && let Some(next) = waiting.0.pop_front()
    {
        shake.trauma += match next.tone {
            Tone::Gain => 0.3,
            Tone::Loss => 0.4,
            Tone::Alert => 0.15,
        };
        out.write(next.clone());
        *current = Some(Current { callout: next, age: 0.0, life: SHOW });
    }

    let (entity, mut node) = stage.into_inner();
    let Some(Current { callout: c, age: t, life }) = current.as_ref() else {
        node.display = Display::None;
        if !glow.0.is_empty() {
            glow.0.clear();
        }
        return;
    };
    let t = *t;
    node.display = Display::Flex;
    #[cfg(feature = "shop_ui")]
    {
        // Clear of the weapon lists.
        node.top = percent(if shop.0 { 68 } else { 15 });
    }

    // A pulse from the screen edges in the callout's colour. Bad news throbs.
    let pulse = match c.tone {
        Tone::Gain => (-t * 3.0).exp(),
        Tone::Loss => (-t * 1.8).exp() * (0.55 + 0.45 * (t * 16.0).cos()),
        Tone::Alert => (-t * 2.0).exp() * (0.5 + 0.5 * (t * 12.0).cos()),
    };
    glow.0 = vec![Gradient::Radial(RadialGradient::new(
        UiPosition::CENTER,
        RadialGradientShape::FarthestCorner,
        vec![ColorStop::percent(c.color.with_alpha(0.0), 70.0), ColorStop::percent(c.color.with_alpha(0.2 * pulse), 100.0)],
    ))];

    let leave = ease((life - t) / OUT);
    let alpha = (t / 0.08).min(1.0) * leave;
    let wide = back(t / 0.3);
    // The title slams down from big and wide, and goes out wide again.
    let slam = 1.0 + 0.6 * (1.0 - ease(t / 0.2));
    let spacing = 3.0 + 30.0 * (1.0 - ease(t / 0.45)) + 14.0 * (1.0 - leave);
    let white = (1.0 - t / 0.35).max(0.0);
    let jolt = if c.tone == Tone::Loss { 8.0 * (t * 70.0).sin() * (-t * 7.0).exp() } else { 0.0 };
    let line = ease(t / 0.4);
    let glint = ((t - 0.1) / 0.55).clamp(0.0, 1.0);
    let rise = ((t - 0.2) / 0.3).clamp(0.0, 1.0);

    commands.entity(entity).despawn_children().with_children(|p| {
        p.spawn((
            Node { width: percent(100), height: px(96), justify_content: JustifyContent::Center, align_items: AlignItems::Center, overflow: Overflow::clip(), ..default() },
            UiTransform { translation: Val2::px(jolt, 0.0), scale: Vec2::new(wide, leave), ..default() },
        ))
        .with_children(|p| {
            let layer = Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() };
            p.spawn((layer.clone(), across(PANEL, 0.85 * alpha)));
            // A plain callout has a light colour, which would hide its white title.
            p.spawn((layer, across(c.color, if c.color == INK { 0.1 } else { 0.45 } * alpha)));
            for top in [true, false] {
                let edge = if top { Node { top: px(0), ..default() } } else { Node { bottom: px(0), ..default() } };
                p.spawn((
                    Node { position_type: PositionType::Absolute, left: percent(50.0 - 50.0 * line), width: percent(100.0 * line), height: px(2), ..edge },
                    across(c.color.mix(&Color::WHITE, 0.3), alpha),
                ));
            }
            if glint > 0.0 && glint < 1.0 {
                let shine = (glint * std::f32::consts::PI).sin() * 0.35;
                p.spawn((
                    Node { position_type: PositionType::Absolute, left: percent(15.0 + 70.0 * glint), width: px(140), height: percent(100), ..default() },
                    across(Color::WHITE, shine),
                    UiTransform { rotation: Rot2::degrees(14.0), scale: Vec2::new(1.0, 1.6), ..default() },
                ));
            }
            p.spawn((
                Text::new(c.title.clone()),
                crate::ui_font(62.0),
                TextColor(INK.mix(&Color::WHITE, white).with_alpha(alpha)),
                LetterSpacing::Px(spacing),
                TextShadow { offset: Vec2::new(0.0, 2.0), color: Color::srgba(0.0, 0.0, 0.0, 0.75 * alpha) },
                UiTransform::from_scale(Vec2::splat(slam)),
            ));
        });
        if !c.sub.is_empty() {
            p.spawn((
                Text::new(c.sub.clone()),
                crate::ui_font(15.0),
                TextColor(INK.with_alpha(0.85 * ease(rise) * leave)),
                LetterSpacing::Px(3.0),
                TextShadow { offset: Vec2::new(0.0, 1.5), color: Color::srgba(0.0, 0.0, 0.0, 0.75 * ease(rise) * leave) },
                Node { margin: UiRect::top(px(10)), ..default() },
                UiTransform::from_translation(Val2::px(0.0, 10.0 * (1.0 - ease(rise)))),
            ));
        }
    });
}

//! The clock of the train and of the flood: a line of text under the FOB strip, and where they are now on the strip.
//! Client only.

use bevy::{prelude::*, text::LetterSpacing};
use kickback_sim::{
    dam::POUR,
    place::Place,
    train::{CARS, PITCH},
};

use crate::{
    Sim,
    hud::{BADGE, HudRoot, STRIP_WIDTH},
};

const DIM: Color = Color::srgba(0.93, 0.92, 0.88, 0.7);
const AMBER: Color = Color::srgb(0.98, 0.6, 0.18);
const WATER: Color = Color::srgb(0.45, 0.72, 0.86);

pub struct SetPiecePlugin;

impl Plugin for SetPiecePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostStartup, setup).add_systems(Update, show);
    }
}

#[derive(Component)]
struct ClockLine;

/// The train, or the flooded part of the valley, on the FOB strip.
#[derive(Component)]
struct Reach;

fn setup(mut commands: Commands, root: Single<Entity, With<HudRoot>>) {
    commands.spawn((ChildOf(*root), Node { position_type: PositionType::Absolute, top: px(74), width: percent(100), justify_content: JustifyContent::Center, ..default() })).with_children(|p| {
        p.spawn(Node { width: px(STRIP_WIDTH), ..default() }).with_child((Reach, Node { position_type: PositionType::Absolute, top: px(BADGE + 6.0), height: px(4), ..default() }, BackgroundColor(Color::NONE)));
    });
    commands.spawn((ChildOf(*root), Node { position_type: PositionType::Absolute, top: px(74.0 + BADGE + 18.0), width: percent(100), justify_content: JustifyContent::Center, ..default() })).with_child((
        ClockLine,
        Text::new(""),
        crate::ui_font(14.0),
        TextColor(DIM),
        LetterSpacing::Px(1.8),
        TextShadow { offset: Vec2::splat(1.0), color: Color::srgba(0.0, 0.0, 0.0, 0.8) },
    ));
}

fn show(sim: Res<Sim>, time: Res<Time>, line: Single<(&mut Text, &mut TextColor), With<ClockLine>>, reach: Single<(&mut Node, &mut BackgroundColor), With<Reach>>) {
    let w = &sim.0;
    let clock = |t: f32| format!("{}:{:02}", t.ceil() as u32 / 60, t.ceil() as u32 % 60);
    let blink = (time.elapsed_secs() * 5.0).sin() > -0.3;
    let alarm = if blink { AMBER } else { AMBER.with_alpha(0.45) };
    let mut spot: Option<(f32, f32, Color)> = None;
    let (text, color) = if w.round_over_in > 0.0 {
        (String::new(), DIM)
    } else if let Some(train) = &w.train {
        let ride = train.ride();
        if let Some(r) = &ride {
            let half = CARS as f32 * PITCH * 0.5;
            spot = Some((r.x - half, r.x + half, AMBER));
        }
        let from = |dir: f32| if dir > 0.0 { "THE LEFT" } else { "THE RIGHT" };
        match (train.wreck, ride, train.next()) {
            (Some(_), ..) => ("THE LINE IS CUT".to_string(), DIM),
            (_, Some(r), _) => match train.leaves_in() {
                Some(t) => (format!("TRAIN LEAVES IN {}", clock(t)), if t < 6.0 { alarm } else { DIM }),
                None if r.x * r.dir < 0.0 => (format!("TRAIN COMING FROM {}", from(r.dir)), alarm),
                None => ("TRAIN LEAVING".to_string(), DIM),
            },
            (_, None, Some((t, dir))) if train.warns() => (format!("TRAIN FROM {} IN {}", from(dir), clock(t)), alarm),
            (_, None, Some((t, _))) => (format!("NEXT TRAIN {}", clock(t)), DIM),
            _ => (String::new(), DIM),
        }
    } else if let Some(t) = w.dam.and_then(|d| d.burst) {
        if let (Some(front), Some(valley)) = (w.dam.and_then(|d| d.front()), Place::of(w.map.seed).valley()) {
            let front = front.min(w.map.width * 0.5 - valley);
            spot = Some((-front, front, WATER));
        }
        if t < POUR { (format!("THE DAM BREAKS IN {}", clock(POUR - t)), alarm) } else { ("VALLEY FLOODED   STAY HIGH".to_string(), WATER) }
    } else {
        (String::new(), DIM)
    };
    let (mut words, mut tint) = line.into_inner();
    words.set_if_neq(Text::new(text));
    tint.set_if_neq(TextColor(color));
    let (mut node, mut fill) = reach.into_inner();
    let along = |x: f32| (x / w.map.width + 0.5).clamp(0.0, 1.0) * STRIP_WIDTH;
    let (a, b, color) = spot.map_or((0.0, 0.0, Color::NONE), |(a, b, c)| (along(a), along(b), c));
    (node.left, node.width) = (px(a), px(b - a));
    fill.set_if_neq(BackgroundColor(color));
}

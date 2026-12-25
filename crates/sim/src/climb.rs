//! Over, onto and up things with the hands: vaults, pull-ups onto a ledge and ladders.
//! During a climb the feet follow a fixed path from where it started and nothing collides.

use glam::Vec2;

use crate::map::Ladder;
use crate::movement::{BUMP, SPENT, STEP_UP, WALKABLE, has_room};
use crate::{BODY_RADIUS, CROUCH_HEIGHT, DT, Event, Map, STAND_HEIGHT, Soldier};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClimbKind {
    /// Over a low wall and down on its far side.
    Vault,
    /// Up onto something low and wide.
    Mount,
    /// Hands on a high edge, a hang, then the pull up onto it.
    PullUp,
    /// From the last rungs of a ladder over the edge, or in through a window.
    LadderTop,
    /// Backwards over the edge onto a ladder.
    LadderDown,
}

impl ClimbKind {
    pub const ALL: [ClimbKind; 5] = [ClimbKind::Vault, ClimbKind::Mount, ClimbKind::PullUp, ClimbKind::LadderTop, ClimbKind::LadderDown];

    pub fn seconds(self) -> f32 {
        match self {
            ClimbKind::Vault => 0.68,
            ClimbKind::Mount => 0.6,
            ClimbKind::PullUp => 1.15,
            ClimbKind::LadderTop => 0.9,
            ClimbKind::LadderDown => 0.8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Climb {
    pub kind: ClimbKind,
    pub from: Vec2,
    /// Where the hands go.
    pub edge: Vec2,
    pub to: Vec2,
    pub left: f32,
}

/// Hands above the head hold an edge this far over the feet.
pub const HANG: f32 = 50.0;
/// Highest edge a jump at the foot of a wall reaches.
const REACH: f32 = 118.0;
/// In the air the hands catch an edge this far over the feet.
const CATCH: std::ops::Range<f32> = 36.0..56.0;
const VAULT_MAX: f32 = 52.0;
/// Widest obstacle to vault over, and the deepest drop behind it.
const VAULT_WIDTH: f32 = 84.0;
const VAULT_DROP: f32 = 46.0;
/// The body must be this close to a face to climb it. Sprinting vaults start a little earlier.
const TOUCH: f32 = BODY_RADIUS + 5.0;
/// Only a near-upright face is climbed. Slopes and banks are walked or jumped.
const FACE: f32 = 0.2;

const LADDER_UP: f32 = 92.0;
const LADDER_DOWN: f32 = 125.0;
const LADDER_SLIDE: f32 = 300.0;
const LADDER_REACH: f32 = 15.0;

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Climb {
    fn new(kind: ClimbKind, from: Vec2, edge: Vec2, to: Vec2) -> Climb {
        Climb { kind, from, edge, to, left: kind.seconds() }
    }

    /// 0..1.
    pub fn progress(&self) -> f32 {
        (1.0 - self.left / self.kind.seconds()).clamp(0.0, 1.0)
    }

    /// The side of the soldier the obstacle is on.
    pub fn dir(&self) -> f32 {
        let across = (self.to.x - self.from.x).signum();
        if self.kind == ClimbKind::LadderDown { -across } else { across }
    }

    /// Where the feet are at `p`, 0..1 through the climb.
    pub fn feet_at(&self, p: f32) -> Vec2 {
        let (a, e, b) = (self.from, self.edge, self.to);
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        match self.kind {
            ClimbKind::Vault => {
                let top = e.y + 1.0;
                let up = mix(a.y, top, smooth(p / 0.36));
                Vec2::new(mix(a.x, b.x, 0.25 * smooth(p) + 0.75 * p), mix(up, b.y, ((p - 0.6) / 0.4).max(0.0).powi(2)))
            }
            ClimbKind::Mount => Vec2::new(mix(a.x, b.x, smooth((p - 0.25) / 0.75)), mix(a.y, b.y, smooth(p / 0.62))),
            ClimbKind::PullUp => {
                let wall = e.x - (b.x - a.x).signum() * (BODY_RADIUS + 1.0);
                let hang = a.y.max(e.y - HANG);
                // The weight drops into the arms before they pull.
                let sag = 4.0 * (smooth((p - 0.12) / 0.12) - smooth((p - 0.3) / 0.14));
                let y = mix(a.y, hang, smooth(p / 0.18)) - sag;
                let y = mix(y, e.y - 15.0, smooth((p - 0.36) / 0.38));
                let over = smooth((p - 0.7) / 0.3);
                Vec2::new(mix(mix(a.x, wall, smooth(p / 0.15)), b.x, over), mix(y, b.y, smooth((p - 0.7) / 0.24)))
            }
            ClimbKind::LadderTop => {
                let y = mix(a.y, e.y, smooth(p / 0.58));
                Vec2::new(mix(a.x, b.x, smooth((p - 0.4) / 0.6)), mix(y, b.y, smooth((p - 0.68) / 0.32)))
            }
            ClimbKind::LadderDown => Climb { kind: ClimbKind::LadderTop, from: b, to: a, ..*self }.feet_at(1.0 - p),
        }
    }
}

/// Starts the climb and tells the clients where the hands go down.
fn start(s: &mut Soldier, climb: Climb, events: &mut Vec<Event>) {
    events.push(Event::Vaulted { id: s.id, hand: climb.edge });
    s.climb = Some(climb);
    (s.crouching, s.prone, s.on_stairs, s.on_ladder) = (false, false, false, false);
    (s.roll_left, s.slide_left, s.jump_buffer, s.coyote_left) = (0.0, 0.0, 0.0, 0.0);
}

/// Moves a climbing soldier one tick along the path. Returns false when there is no climb.
pub(crate) fn step(map: &Map, s: &mut Soldier, run: f32) -> bool {
    let Some(mut c) = s.climb else { return false };
    c.left = (c.left - DT).max(0.0);
    let to = c.feet_at(c.progress());
    s.vel = (to - s.pos) / DT;
    s.pos = to;
    s.grounded = false;
    s.climb = Some(c).filter(|c| c.left > 1e-4);
    if s.climb.is_some() {
        return true;
    }
    s.jump_buffer = SPENT;
    let keep = s.input.move_x.signum() as f32 * c.dir() > 0.0;
    s.vel = match c.kind {
        ClimbKind::Vault => Vec2::new(c.dir() * run * if keep { 0.8 } else { 0.25 }, 0.0),
        ClimbKind::Mount if keep => Vec2::new(c.dir() * run * 0.45, 0.0),
        _ => Vec2::ZERO,
    };
    if c.kind == ClimbKind::LadderDown {
        s.on_ladder = true;
        s.grounded = true;
    } else {
        s.grounded = map.floor_ray(to + Vec2::Y * 4.0, to - Vec2::Y * 4.0).is_some();
        // Under a low roof the soldier comes up crouched.
        s.crouching = !has_room(map, to, STAND_HEIGHT);
    }
    true
}

/// The top edge of the wall in front of feet at `pos`, between `lo` and `hi` above them, with room to climb onto it.
fn ledge(map: &Map, pos: Vec2, dir: f32, lo: f32, hi: f32, reach: f32) -> Option<Vec2> {
    let mut at = lo;
    let mut best: Option<Vec2> = None;
    while at < hi {
        let from = pos + Vec2::new(0.0, at);
        if let Some(face) = map.raycast(from, from + Vec2::new(dir * reach, 0.0))
            && face.normal.y.abs() <= FACE
        {
            let x = face.point.x + dir * 4.0;
            if let Some(top) = map.raycast(Vec2::new(x, pos.y + hi + 4.0), Vec2::new(x, from.y))
                && top.normal.y > WALKABLE
                && best.is_none_or(|b| top.point.y > b.y)
            {
                best = Some(Vec2::new(face.point.x, top.point.y));
            }
        }
        at += 9.0;
    }
    let edge = best?;
    let over = Vec2::new(pos.x, edge.y + 5.0);
    let clear = map.raycast(pos + Vec2::Y * CROUCH_HEIGHT, over + Vec2::Y * 14.0).is_none() && map.raycast(over, over + Vec2::X * dir * (reach + 14.0)).is_none();
    (clear && has_room(map, edge + Vec2::new(dir * 12.0, 0.5), CROUCH_HEIGHT)).then_some(edge)
}

/// Down behind an obstacle with its near edge at `edge`: where the feet land after a vault over it.
fn far_side(map: &Map, from: Vec2, edge: Vec2, dir: f32) -> Option<Vec2> {
    let drop = |x: f32, to: f32| map.raycast(Vec2::new(x, edge.y + 5.0), Vec2::new(x, to));
    let steps = (VAULT_WIDTH / 4.0) as usize;
    let far = (2..=steps).map(|i| edge.x + dir * i as f32 * 4.0).find(|&x| drop(x, edge.y - 12.0).is_none())?;
    let x = far + dir * (BODY_RADIUS + 5.0);
    let land = drop(x, from.y - VAULT_DROP).filter(|h| h.normal.y > WALKABLE)?.point;
    let head = edge.y + CROUCH_HEIGHT - 6.0;
    let clear = map.raycast(Vec2::new(from.x, head), Vec2::new(x, head)).is_none();
    (clear && land.y < edge.y - 10.0 && has_room(map, land + Vec2::Y * 0.5, CROUCH_HEIGHT)).then_some(land)
}

/// Looks for something to climb in the way of the soldier and starts on it.
pub(crate) fn grab(map: &Map, s: &mut Soldier, events: &mut Vec<Event>) -> bool {
    let dir = s.input.move_x.signum() as f32;
    if dir == 0.0 || s.prone || s.roll_left > 0.0 || s.swing_left > 0.0 || s.stagger > 0.0 {
        return false;
    }
    let pos = s.pos;
    if s.grounded {
        let sprinting = s.input.sprint && s.vel.x * dir > BUMP;
        if s.jump_buffer <= 0.0 && !sprinting {
            return false;
        }
        let reach = TOUCH + if s.vel.x * dir > BUMP { 9.0 } else { 0.0 };
        if !s.crouching && let Some(edge) = ledge(map, pos, dir, STEP_UP + 1.0, VAULT_MAX, reach) {
            let climb = match far_side(map, pos, edge, dir) {
                Some(land) => Climb::new(ClimbKind::Vault, pos, edge, land),
                None => Climb::new(ClimbKind::Mount, pos, edge, edge + Vec2::X * dir * 12.0),
            };
            start(s, climb, events);
            return true;
        }
        if s.jump_buffer > 0.0 && let Some(edge) = ledge(map, pos, dir, VAULT_MAX, REACH, TOUCH) {
            start(s, Climb::new(ClimbKind::PullUp, pos, edge, edge + Vec2::X * dir * 12.0), events);
            return true;
        }
        return false;
    }
    // In the air the hands catch an edge the jump does not clear.
    if s.vel.y > 260.0 || s.vel.y < -520.0 {
        return false;
    }
    let Some(edge) = ledge(map, pos, dir, CATCH.start, CATCH.end, TOUCH) else { return false };
    let apex = pos.y + s.vel.y.max(0.0).powi(2) / (2.0 * crate::movement::GRAVITY);
    if apex > edge.y - 2.0 {
        return false;
    }
    start(s, Climb::new(ClimbKind::PullUp, pos, edge, edge + Vec2::X * dir * 12.0), events);
    true
}

/// The edge a ladder leads to and the spot behind it: the roof, or the floor inside a window.
fn ladder_top(map: &Map, l: &Ladder) -> Option<(Vec2, Vec2)> {
    let near = Vec2::new(l.foot.x, l.top - 14.0);
    let x = map.raycast(near, near + Vec2::X * l.wall * 24.0).map_or(l.foot.x + l.wall * (BODY_RADIUS + 1.0), |h| h.point.x);
    let down = |x: f32, depth: f32| map.floor_ray(Vec2::new(x, l.top + 10.0), Vec2::new(x, l.top - depth)).map(|h| h.point);
    let edge = Vec2::new(x, down(x + l.wall * 4.0, 16.0)?.y);
    let to = down(x + l.wall * 34.0, 48.0).or_else(|| down(x + l.wall * 10.0, 16.0))?;
    has_room(map, to + Vec2::Y * 0.5, CROUCH_HEIGHT).then_some((edge, to))
}

/// A door behind a ladder, maybe over a step, and not a wall.
fn way_in(map: &Map, pos: Vec2, wall: f32) -> bool {
    [VAULT_MAX + 8.0, REACH - 8.0].into_iter().any(|up| {
        let from = pos + Vec2::Y * up;
        map.raycast(from, from + Vec2::X * wall * 60.0).is_none()
    })
}

/// Ladders on outer walls. W at the foot steps on, W and S climb, S with Shift slides down, A or D away from the
/// wall lets go. With the key toward an open door W jumps as anywhere, and on the ladder that key steps off into the door.
/// At the top the soldier climbs over the edge. S with the key toward the ladder goes back down.
/// Returns true while on the ladder: this tick's move is done.
pub(crate) fn ladder(map: &Map, s: &mut Soldier, jump_pressed: bool, crouch_pressed: bool, events: &mut Vec<Event>) -> bool {
    let input = s.input;
    let move_x = input.move_x.signum() as f32;
    let near = |l: &&Ladder| (l.foot.x - s.pos.x).abs() < LADDER_REACH && (l.foot.y - 10.0..l.top - HANG + 8.0).contains(&s.pos.y);
    if !s.on_ladder {
        if s.prone || s.roll_left > 0.0 || s.slide_left > 0.0 || s.stagger > 0.0 || s.swing_left > 0.0 {
            return false;
        }
        if crouch_pressed && s.grounded && move_x != 0.0 {
            let down = map.ladders.iter().filter(|l| l.wall == -move_x && (l.top - 44.0..l.top + 8.0).contains(&s.pos.y) && ((s.pos.x - l.foot.x) * l.wall) > 4.0 && (s.pos.x - l.foot.x).abs() < 62.0);
            if let Some((l, (edge, _))) = down.filter_map(|l| ladder_top(map, l).map(|t| (l, t))).next() {
                let to = Vec2::new(l.foot.x, edge.y - HANG);
                start(s, Climb::new(ClimbKind::LadderDown, s.pos, edge, to), events);
                return step(map, s, 0.0);
            }
        }
        let on = if s.grounded { jump_pressed } else { input.jump && s.vel.y < 160.0 };
        if !on || !map.ladders.iter().any(|l| near(&l) && (move_x == 0.0 || (move_x == l.wall && !way_in(map, s.pos, l.wall)))) {
            return false;
        }
        s.on_ladder = true;
        (s.crouching, s.jump_buffer, s.coyote_left) = (false, 0.0, 0.0);
    }
    let Some(l) = map.ladders.iter().find(near) else {
        s.on_ladder = false;
        return false;
    };
    let turned = move_x != 0.0 && s.prev_input.move_x != input.move_x;
    if s.stagger > 0.0 || (turned && (move_x == -l.wall || way_in(map, s.pos, l.wall))) {
        s.on_ladder = false;
        s.grounded = false;
        s.vel = Vec2::new(if move_x == 0.0 { -l.wall } else { move_x } * 130.0, 60.0);
        return false;
    }
    let speed = match (input.jump, input.crouch) {
        (true, false) => LADDER_UP,
        (false, true) if input.sprint => -LADDER_SLIDE,
        (false, true) => -LADDER_DOWN,
        _ => 0.0,
    };
    if speed > 0.0 && s.pos.y + HANG + speed * DT >= l.top {
        if let Some((edge, to)) = ladder_top(map, l) {
            start(s, Climb::new(ClimbKind::LadderTop, s.pos, edge, to), events);
            return step(map, s, 0.0);
        }
        s.vel = Vec2::ZERO;
        return true;
    }
    let to = Vec2::new(l.foot.x + (s.pos.x - l.foot.x) * 0.75, (s.pos.y + speed * DT).max(l.foot.y));
    s.vel = (to - s.pos) / DT;
    s.pos = to;
    (s.grounded, s.ground_normal) = (true, Vec2::Y);
    if to.y <= l.foot.y && speed < 0.0 {
        s.on_ladder = false;
    }
    true
}

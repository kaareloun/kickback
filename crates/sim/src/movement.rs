use glam::Vec2;

use crate::{BODY_RADIUS, CROUCH_HEIGHT, DT, Event, HEAD_RADIUS, Map, PRONE_HEIGHT, PlayerId, STAND_HEIGHT, Soldier, World, climb, melee};

/// The whole game moves this much slower than Soldat. Speeds scale with it and accelerations with its
/// square, so every jump arc keeps its shape and only takes longer.
const PACE: f32 = 0.85;
pub(crate) const GRAVITY: f32 = 1300.0 * PACE * PACE;
const MAX_FALL: f32 = 1100.0 * PACE;
const RUN_SPEED: f32 = 300.0 * PACE;
const CROUCH_SPEED: f32 = 120.0 * PACE;
const PRONE_SPEED: f32 = 70.0 * PACE;
/// Holding sprint makes the run this much faster.
const SPRINT: f32 = 1.2;
/// With sprint held, a run this fast goes over low walls on its own and turns a crouch into a slide.
pub(crate) const BUMP: f32 = RUN_SPEED * 0.8;
/// A slide starts at least this fast and grinds to a stop, into a crouch.
const SLIDE_SPEED: f32 = 345.0 * PACE;
const SLIDE_EASE: f32 = 0.62;
pub const SLIDE_SECONDS: f32 = 0.75;
/// Slower than this, a slide is over: it hit cover or ran out.
const SLIDE_END: f32 = 60.0;
/// Getting down on the belly or up from it takes this long. Until then the soldier only shuffles.
pub const SETTLE_SECONDS: f32 = 0.6;
const SETTLE_SPEED: f32 = 0.3;
/// Reloading takes both hands and the eyes off the way.
const RELOAD_DRAG: f32 = 0.2;
/// Backwards, with a man in both hands.
const DRAG_SPEED: f32 = 95.0 * PACE;
/// A soldier knocked off balance stumbles on this way.
const STAGGER_EASE: f32 = 0.22;
/// Water up to the chest slows the run by this share, and the fall into it.
const WADE_DRAG: f32 = 0.3;
const WADE_SINK: f32 = 0.6;
/// The deepest mud slows the run by this share, and the jump by `MUD_JUMP`.
const MUD_DRAG: f32 = 0.5;
const MUD_JUMP: f32 = 0.25;
/// Barbed wire at the legs slows the walk by this share. A jump clears the belt.
const WIRE_DRAG: f32 = 0.65;
/// A hit in the legs slows the walk by this share while it lasts.
const LIMP_DRAG: f32 = 0.3;
/// Aiming down the sights slows the walk to this.
const AIM_SPEED: f32 = 150.0 * PACE;
/// A dive from a run: a low hop so the body goes flat in the air, then the belly stops it fast.
const DIVE_HOP: f32 = 110.0 * PACE;
const DIVE_STOP_EASE: f32 = 0.07;
// Speed eases toward its target. Each value is the time to close about 63% of the gap.
const RUN_EASE: f32 = 0.07;
const STOP_EASE: f32 = 0.045;
/// Faster than running (after a roll or a fall onto a slope) bleeds off slowly.
const OVERSPEED_EASE: f32 = 0.25;
const AIR_EASE: f32 = 0.22;
/// With no key held in the air the soldier keeps most of his momentum.
const AIR_DRIFT_EASE: f32 = 1.5;
const JUMP_SPEED: f32 = 480.0 * PACE;
/// Letting go of jump while rising keeps this much of the up speed, so a tap is a short hop.
const JUMP_CUT: f32 = 0.6;
/// A jump still works this long after running off a ledge.
const COYOTE_SECONDS: f32 = 0.1;
/// A jump pressed this long before landing fires on landing.
const JUMP_BUFFER_SECONDS: f32 = 0.12;
/// The value of `jump_buffer` after a climb: the held key does nothing until it is let go.
pub(crate) const SPENT: f32 = -1.0;
/// Sideways speed on the stairs. They are steep, so the climb is about twice as fast.
const STAIR_SPEED: f32 = 110.0 * PACE;
/// How far to the side, and how far above or below the feet, a step can be for a soldier to get onto the stairs.
const STAIR_REACH: f32 = 24.0;
const STAIR_RISE: f32 = 40.0;
/// Most a soldier moves per tick to get from the floor onto the steps, so getting on is a quick step, not a jump cut.
const STAIR_EASE: f32 = 8.0;
/// Most distance along a landing from the top of one flight to the foot of the next.
const LANDING: f32 = 70.0;
const ROLL_SPEED: f32 = 390.0 * PACE;
const ROLL_EASE: f32 = 0.3;
/// A roll needs at least this much speed along the move key.
const ROLL_MIN_SPEED: f32 = 100.0 * PACE;
pub const ROLL_SECONDS: f32 = 0.4 / PACE;
/// Counted from the start of a roll.
const ROLL_COOLDOWN: f32 = 0.8 / PACE;
/// Ground with a flatter normal than this is a wall you slide down.
pub(crate) const WALKABLE: f32 = 0.55;
/// How far a running soldier sticks down to the ground on a downhill or over a crest.
const SNAP: f32 = 10.0;
const MAX_SUBSTEP: f32 = 5.0;
/// Ledges up to this high are walked up without a jump.
pub(crate) const STEP_UP: f32 = 18.0;
/// The ground probes sit this far left and right of the feet.
const FOOT_SPREAD: f32 = 5.0;
const LANDED_EVENT_SPEED: f32 = 250.0 * PACE;
/// Rising slower than this still lands on ground under the feet.
const LAND_RISE_SPEED: f32 = 40.0;

/// Moves every living soldier one tick: run, jump, stairs, gravity and wall collision.
pub fn step(world: &mut World) {
    let World { soldiers, map, water, events, .. } = world;
    let load: Vec<bool> = soldiers.iter().map(|s| drags(soldiers, s)).collect();
    for (s, load) in soldiers.iter_mut().zip(load).filter(|(s, _)| s.alive && !s.input_missing) {
        let wade = wading(map, water, s);
        let ice = crate::water::ice_at(map, water, s.pos.x);
        move_soldier(map, s, events, wade, ice, load);
    }
    for i in 0..soldiers.len() {
        melee::hold_distance(soldiers, i);
    }
}

/// Pulls a fallen teammate along: E held on the move with a body in reach.
pub fn drags(soldiers: &[Soldier], s: &Soldier) -> bool {
    s.alive && s.grounded && s.input.use_key && s.input.move_x != 0 && s.mount.is_none() && soldiers.iter().any(|d| !d.alive && !d.new_joiner && d.team == s.team && d.pos.distance(s.pos) < crate::rules::REVIVE_REACH)
}

/// How deep the feet are in mud: 0 none, 1 the deepest. Only on the ground, not on floors or crates.
pub fn in_mud(map: &Map, s: &Soldier) -> f32 {
    if !s.grounded || (s.pos.y - map.ground_height(s.pos.x)).abs() > 4.0 {
        return 0.0;
    }
    map.mud_at(s.pos.x) / crate::map::MUD_DEPTH
}

/// True when the feet are in barbed wire.
pub fn in_wire(map: &Map, pos: Vec2) -> bool {
    map.wires.iter().any(|&(min, max)| pos.x > min.x && pos.x < max.x && (min.y - 20.0..max.y).contains(&pos.y))
}

/// How deep the soldier stands in water: 0 dry, 1 at standing height.
fn wading(map: &Map, water: &[f32], s: &Soldier) -> f32 {
    crate::water::water_at(map, water, s.pos.x).map_or(0.0, |level| ((level - s.pos.y) / STAND_HEIGHT).clamp(0.0, 1.0))
}

/// Carries another soldier on for the tick between two snapshots.
pub fn coast(s: &mut Soldier) {
    s.pos += s.vel * DT;
    for left in [&mut s.swing_left, &mut s.slide_left, &mut s.stagger, &mut s.settle].into_iter().chain(s.climb.as_mut().map(|c| &mut c.left)) {
        *left = (*left - DT).max(0.0);
    }
}

/// Moves one living soldier one tick. Clients use it to predict their own soldier.
pub fn step_one(world: &mut World, id: PlayerId) {
    let frozen = world.freeze_left > 0.0;
    let World { soldiers, map, water, events, .. } = world;
    if let Some(i) = soldiers.iter().position(|s| s.id == id && s.alive) {
        if frozen {
            soldiers[i].input = crate::frozen(soldiers[i].input);
        }
        let load = drags(soldiers, &soldiers[i]);
        let s = &mut soldiers[i];
        let wade = wading(map, water, s);
        let ice = crate::water::ice_at(map, water, s.pos.x);
        move_soldier(map, s, events, wade, ice, load);
        // World::step does this for everyone after combat. Prediction needs it to see new presses.
        s.prev_input = s.input;
        melee::hold_distance(soldiers, i);
    }
}

fn move_soldier(map: &Map, s: &mut Soldier, events: &mut Vec<Event>, wade: f32, ice: Option<f32>, load: bool) {
    let input = s.input;
    let to_aim = input.aim - s.shoulder();
    if to_aim.length_squared() > 1.0 {
        // The body does not turn in the middle of a swing.
        if s.swing_left == 0.0 {
            s.facing = if to_aim.x < 0.0 { -1.0 } else { 1.0 };
        }
        s.aim_angle = to_aim.to_angle() + s.recoil * s.facing;
    }
    // A soldier at a FOB gun only turns and aims.
    if s.mount.is_some() {
        s.vel = Vec2::ZERO;
        return;
    }

    s.limp = (s.limp - DT).max(0.0);
    s.settle = (s.settle - DT).max(0.0);
    s.stagger = (s.stagger - DT).max(0.0);
    melee::swing(s, events);
    let run = RUN_SPEED * s.held().stats().carry;
    if climb::step(map, s, run) {
        s.aiming = false;
        return;
    }
    s.aiming = input.aim_down && s.grounded && s.holding.is_none() && s.roll_left == 0.0 && s.slide_left == 0.0 && !s.on_stairs && !s.hands_busy();
    s.roll_left = (s.roll_left - DT).max(0.0);
    s.roll_cooldown = (s.roll_cooldown - DT).max(0.0);
    s.slide_left = if s.slide_left > DT && s.grounded && s.vel.length() > SLIDE_END { s.slide_left - DT } else { 0.0 };

    let was_grounded = s.grounded;
    let steady = s.stagger == 0.0;
    let move_x = if steady { input.move_x.signum() as f32 } else { 0.0 };
    let prone_pressed = input.prone && !s.prev_input.prone && steady && s.swing_left == 0.0;
    // A dive stays prone in the air. A real fall stands the soldier up.
    let get_up = prone_pressed || (input.jump && !s.prev_input.jump) || (!s.grounded && s.vel.y < -JUMP_SPEED * 0.75);
    let running = move_x != 0.0 && s.vel.x * move_x > ROLL_MIN_SPEED;
    let mut dove = false;
    if prone_pressed && !s.prone && s.grounded && s.roll_left == 0.0 && !s.on_stairs {
        s.prone = true;
        s.crouching = false;
        if running {
            s.vel.y = DIVE_HOP;
            s.grounded = false;
            dove = true;
        } else {
            s.settle = SETTLE_SECONDS;
        }
    } else if s.prone && get_up && has_room(map, s.pos, CROUCH_HEIGHT) {
        s.prone = false;
        s.crouching = true;
        if s.grounded {
            s.settle = SETTLE_SECONDS;
        }
    }
    let crouch_pressed = input.crouch && !s.prev_input.crouch;
    if crouch_pressed && input.sprint && s.grounded && !s.prone && !s.on_stairs && s.slide_left == 0.0 && s.swing_left == 0.0 && s.vel.x * move_x > BUMP {
        s.slide_left = SLIDE_SECONDS;
        s.vel = s.vel.normalize() * s.vel.length().max(SLIDE_SPEED);
        events.push(Event::Slid { id: s.id });
    } else if crouch_pressed && s.grounded && !s.prone && !s.on_stairs && s.slide_left == 0.0 && s.swing_left == 0.0 && s.roll_cooldown == 0.0 && move_x != 0.0 && s.vel.x * move_x > ROLL_MIN_SPEED {
        s.roll_left = ROLL_SECONDS;
        s.roll_cooldown = ROLL_COOLDOWN;
        s.vel = s.vel.normalize() * s.vel.length().max(ROLL_SPEED);
        events.push(Event::Rolled { id: s.id });
    }
    if s.roll_left > 0.0 || s.slide_left > 0.0 || (input.crouch && s.grounded && !s.prone) {
        s.crouching = true;
    } else if s.crouching {
        s.crouching = !has_room(map, s.pos, STAND_HEIGHT);
    }

    let jump_pressed = input.jump && !s.prev_input.jump && steady && s.settle == 0.0;
    s.jump_buffer = if jump_pressed {
        JUMP_BUFFER_SECONDS
    } else if s.jump_buffer < 0.0 && input.jump {
        SPENT
    } else {
        (s.jump_buffer - DT).max(0.0)
    };
    // Crouch and jump lets go of a walkway and drops through it.
    if jump_pressed && input.crouch && s.grounded && map.deck_under(s.pos.x, s.pos.y + 1.0).is_some_and(|y| s.pos.y - y < 1.0) {
        s.pos.y -= 4.0;
        s.grounded = false;
        (s.jump_buffer, s.coyote_left) = (0.0, 0.0);
    }
    s.coyote_left = if s.grounded { COYOTE_SECONDS } else { (s.coyote_left - DT).max(0.0) };
    let rolling = s.roll_left > 0.0;
    if stairs(map, s, jump_pressed, crouch_pressed) || climb::ladder(map, s, jump_pressed, crouch_pressed, events) {
        return;
    }
    if climb::grab(map, s, events) {
        climb::step(map, s, run);
        return;
    }

    // A heavy gun slows the run, also in the air.
    if s.grounded {
        let n = s.ground_normal;
        let tangent = Vec2::new(n.y, -n.x);
        let along = s.vel.dot(tangent);
        let speed = if s.prone {
            PRONE_SPEED
        } else if s.crouching && !rolling {
            CROUCH_SPEED
        } else if s.aiming {
            AIM_SPEED
        } else if load {
            DRAG_SPEED
        } else if input.sprint && !input.fire && s.holding.is_none() && s.held().reload_left <= 0.0 && s.swing_left == 0.0 {
            run * SPRINT
        } else {
            run * (1.0 - RELOAD_DRAG * (s.held().reload_left > 0.0) as u8 as f32) * melee::pace(s)
        } * if s.settle > 0.0 { SETTLE_SPEED } else { 1.0 } * (1.0 - WADE_DRAG * wade) * (1.0 - MUD_DRAG * in_mud(map, s)) * (1.0 - WIRE_DRAG * in_wire(map, s.pos) as u8 as f32) * (1.0 - LIMP_DRAG * (s.limp > 0.0) as u8 as f32);
        let (target, ease) = if !steady {
            (0.0, STAGGER_EASE)
        } else if s.slide_left > 0.0 {
            (0.0, SLIDE_EASE)
        } else if rolling {
            (along.signum() * run, ROLL_EASE)
        } else if move_x == 0.0 || along * move_x < 0.0 {
            (move_x * speed, STOP_EASE)
        } else if along.abs() > speed {
            (move_x * speed, if s.prone { DIVE_STOP_EASE } else { OVERSPEED_EASE })
        } else {
            (move_x * speed, RUN_EASE)
        };
        s.vel = tangent * approach(along, target, ease);
    } else {
        let (target, ease) = if move_x == 0.0 {
            (0.0, AIR_DRIFT_EASE)
        } else if s.vel.x * move_x < run {
            (move_x * run, AIR_EASE)
        } else {
            (s.vel.x, AIR_EASE)
        };
        s.vel.x = approach(s.vel.x, target, ease);
    }

    let mut lifted = dove;
    let can_jump = steady && s.settle == 0.0 && s.swing_left == 0.0 && !s.prone && (s.grounded || s.coyote_left > 0.0 || wedged(map, s));
    if can_jump && (s.jump_buffer > 0.0 || (input.jump && s.grounded && s.jump_buffer == 0.0)) {
        s.vel.y = JUMP_SPEED * (1.0 - MUD_JUMP * in_mud(map, s));
        events.push(Event::Jumped { id: s.id });
        lifted = true;
    } else if !input.jump && s.prev_input.jump && s.vel.y > 0.0 && s.vel.y <= JUMP_SPEED {
        s.vel.y *= JUMP_CUT;
    }
    if lifted {
        (s.jump_buffer, s.coyote_left) = (0.0, 0.0);
    }
    if lifted || !s.grounded {
        s.vel.y = (s.vel.y - GRAVITY * DT).max(-MAX_FALL * (1.0 - WADE_SINK * wade));
    }
    let fall_speed = -s.vel.y;

    let start_y = s.pos.y;
    let substeps = ((s.vel.length() * DT / MAX_SUBSTEP).ceil() as usize).max(2);
    let sub_dt = DT / substeps as f32;
    for _ in 0..substeps {
        s.pos += s.vel * sub_dt;
        let feet = s.pos + Vec2::new(0.0, BODY_RADIUS);
        if let Some((push, n)) = map.push_out_circle(feet, BODY_RADIUS) {
            // Walkable ground pushes straight up, so a soldier on a slope never creeps sideways.
            if n.y > WALKABLE {
                s.pos.y += push.length() / n.y;
            } else {
                s.pos += push;
            }
            remove_into(&mut s.vel, n);
        }
        if let Some((push, n)) = map.push_out_circle(s.head_center(), HEAD_RADIUS) {
            s.pos += push;
            remove_into(&mut s.vel, n);
        }
    }

    let ground = if was_grounded && !lifted {
        find_ground(map, s.pos, SNAP, start_y)
    // Sliding into a slope or a wall leaves a small upward speed. Only a real jump skips landing.
    } else if s.vel.y <= LAND_RISE_SPEED {
        find_ground(map, s.pos, 1.0, start_y)
    } else {
        None
    };
    // Ice is a floor too. It also lifts a soldier who walks in under it from a bank a blast dug lower.
    // A soldier in a tunnel under the pool stays there.
    let reach = if was_grounded && !lifted { SNAP } else { 1.0 };
    let above_terrain = start_y >= map.ground_height(s.pos.x) - 2.0;
    let on_ice = ice.filter(|&l| above_terrain && s.pos.y <= l + reach && s.vel.y <= LAND_RISE_SPEED);
    let ground = match (ground, on_ice) {
        (Some((y, _)), Some(l)) if l > y => Some((l, Vec2::Y)),
        (None, Some(l)) => Some((l, Vec2::Y)),
        (g, _) => g,
    };
    match ground {
        Some((y, n)) => {
            s.pos.y = y;
            remove_into(&mut s.vel, n);
            s.grounded = true;
            s.ground_normal = n;
            if !was_grounded && fall_speed > LANDED_EVENT_SPEED {
                events.push(Event::Landed { id: s.id, speed: fall_speed });
            }
        }
        None => {
            s.grounded = false;
            s.ground_normal = Vec2::Y;
        }
    }
}

/// The stairs along a back wall. W at the foot or S at the top steps on. On them W and S, or A and D, walk up
/// and down. A held W climbs flight after flight and stops at the last top, so it does not jump on the floor
/// above; A or D walks on off the stairs.
/// The feet follow the steps and nothing collides. Returns true while on the stairs: this tick's move is done.
fn stairs(map: &Map, s: &mut Soldier, jump_pressed: bool, crouch_pressed: bool) -> bool {
    let input = s.input;
    let move_x = input.move_x.signum() as f32;
    // W and S without A or D say which way the soldier wants to go.
    let way = if move_x == 0.0 { input.jump as u8 as f32 - input.crouch as u8 as f32 } else { 0.0 };
    let Some((st, step)) = map.stair_near(s.pos, way) else {
        s.on_stairs = false;
        return false;
    };
    let rise = step.y - s.pos.y;
    let reach = (step.x - s.pos.x).abs() < STAIR_REACH;
    if !s.on_stairs {
        if s.prone || s.roll_left > 0.0 || !reach {
            return false;
        }
        let on = if s.grounded {
            (jump_pressed && (-6.0..STAIR_RISE).contains(&rise)) || (crouch_pressed && move_x == 0.0 && (-STAIR_RISE..6.0).contains(&rise))
        } else {
            // Falling past the steps with W or S held lands on them, so a jump next to the stairs still gets on.
            (input.jump || input.crouch) && s.vel.y <= 0.0 && (s.vel.y * DT - 4.0..=2.0).contains(&rise)
        };
        if !on {
            return false;
        }
        (s.on_stairs, s.grounded) = (true, true);
    } else if (step.x - s.pos.x).abs() > LANDING || rise.abs() > STAIR_RISE + STAIR_EASE {
        // The building fell.
        s.on_stairs = false;
        return false;
    }
    (s.crouching, s.prone, s.jump_buffer) = (false, false, 0.0);
    let up_x = (st.top.x - st.foot.x).signum();
    let push = if move_x != 0.0 { move_x * up_x } else { input.jump as u8 as f32 - input.crouch as u8 as f32 };
    let x = s.pos.x + push * up_x * STAIR_SPEED * DT;
    let t = (x - st.foot.x) / (st.top.x - st.foot.x);
    // On a landing, W walks on to the foot of the next flight up and S to the top of the next flight down.
    if move_x == 0.0 && ((t >= 1.0 && push > 0.0) || (t <= 0.0 && push < 0.0)) {
        let end = if push > 0.0 { st.top } else { st.foot };
        let next = map
            .stairs
            .iter()
            .map(|n| if push > 0.0 { n.foot } else { n.top })
            .filter(|&p| (p.y - end.y).abs() < 1.0 && p.distance(end) > 1.0 && p.distance(end) < LANDING)
            .min_by(|a, b| a.distance(end).total_cmp(&b.distance(end)));
        if let Some(next) = next {
            let to = Vec2::new(s.pos.x + (next.x - s.pos.x).clamp(-STAIR_SPEED * DT, STAIR_SPEED * DT), end.y);
            s.vel = (to - s.pos) / DT;
            s.pos = to;
            s.ground_normal = Vec2::Y;
            return true;
        }
    }
    let off = if t <= 0.0 && push < 0.0 {
        Some(st.foot)
    } else if t >= 1.0 && push > 0.0 && move_x != 0.0 {
        Some(st.top + Vec2::X * up_x * 4.0)
    } else {
        None
    };
    if let Some(at) = off {
        s.on_stairs = false;
        s.pos = at;
        s.vel = Vec2::new(move_x * STAIR_SPEED, 0.0);
        s.ground_normal = Vec2::Y;
        return true;
    }
    let x = x.clamp(st.foot.x.min(st.top.x), st.foot.x.max(st.top.x));
    let to = s.pos + (Vec2::new(x, st.height_at(x).unwrap()) - s.pos).clamp_length_max(STAIR_EASE);
    s.vel = (to - s.pos) / DT;
    s.pos = to;
    // The steps' slope, so the legs stand on them.
    let along = (st.top - st.foot).normalize();
    s.ground_normal = Vec2::new(-along.y, along.x) * up_x;
    true
}

/// Highest walkable ground under the feet, from `STEP_UP` above them to `max_drop` below. Returns its y and normal.
/// Rays, not the feet circle: a wall beside the feet must not hide the floor under them.
/// A walkway counts only for feet that came from above it, at `start_y`.
fn find_ground(map: &Map, pos: Vec2, max_drop: f32, start_y: f32) -> Option<(f32, Vec2)> {
    let mut best: Option<(f32, Vec2)> = None;
    for dx in [-FOOT_SPREAD, 0.0, FOOT_SPREAD] {
        let from = pos + Vec2::new(dx, STEP_UP);
        let Some(hit) = map.raycast(from, from - Vec2::new(0.0, STEP_UP + max_drop)) else { continue };
        if hit.normal.y > WALKABLE && best.is_none_or(|(y, _)| hit.point.y > y) {
            best = Some((hit.point.y, hit.normal));
        }
    }
    let deck = map.deck_under(pos.x, start_y + 1.0).filter(|y| (-max_drop..STEP_UP).contains(&(y - pos.y)));
    if let Some(y) = deck.filter(|&y| best.is_none_or(|(b, _)| y > b)) {
        best = Some((y, Vec2::Y));
    }
    best
}

/// Resting on a corner or a steep slope that is not ground: still firm enough to jump off.
fn wedged(map: &Map, s: &Soldier) -> bool {
    s.vel.y <= 0.0 && map.push_out_circle(s.pos + Vec2::new(0.0, BODY_RADIUS - 1.0), BODY_RADIUS).is_some_and(|(_, n)| n.y > 0.2)
}

/// Moves `value` toward `target`, closing about 63% of the gap every `ease` seconds.
fn approach(value: f32, target: f32, ease: f32) -> f32 {
    target + (value - target) * (-DT / ease).exp()
}

/// The ray catches a ceiling the head circle is already past: the circle only collides from outside.
pub(crate) fn has_room(map: &Map, pos: Vec2, height: f32) -> bool {
    map.raycast(pos + Vec2::new(0.0, PRONE_HEIGHT * 0.5), pos + Vec2::new(0.0, height + 1.0)).is_none()
        && map.push_out_circle(pos + Vec2::new(0.0, height - HEAD_RADIUS), HEAD_RADIUS).is_none()
}

fn remove_into(vel: &mut Vec2, normal: Vec2) {
    let into = vel.dot(normal);
    if into < 0.0 {
        *vel -= normal * into;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Input;

    fn spawn(world: &mut World, pos: Vec2) -> usize {
        let id = world.add_player("test", false);
        let s = world.soldier_mut(id).unwrap();
        s.alive = true;
        s.health = 100.0;
        s.pos = pos;
        s.input.aim = pos + Vec2::new(200.0, 40.0);
        world.soldiers.len() - 1
    }

    fn run(world: &mut World, ticks: usize) {
        for _ in 0..ticks {
            step(world);
        }
    }

    fn slope(map: &Map, i: usize) -> f32 {
        (map.ground[i + 1] - map.ground[i]) / map.ground_step
    }

    /// True when nothing but the ground is below a point 400 units up, across the body width.
    fn clear_above(map: &Map, x: f32) -> bool {
        [-2.0 * BODY_RADIUS, 0.0, 2.0 * BODY_RADIUS].iter().all(|dx| {
            let x = x + dx;
            let g = map.ground_height(x);
            map.raycast(Vec2::new(x, g + 400.0), Vec2::new(x, g - 5.0)).is_some_and(|h| h.point.y - g < 0.1)
        })
    }

    /// An x on nearly flat ground with nothing overhead.
    fn open_x(map: &Map) -> f32 {
        (1..map.ground.len() - 2)
            .find(|&i| (i - 1..=i + 1).all(|j| slope(map, j).abs() < 0.1) && clear_above(map, (i as f32 + 0.5) * map.ground_step))
            .map(|i| (i as f32 + 0.5) * map.ground_step)
            .unwrap()
    }

    #[test]
    fn dropped_soldier_lands_and_stands_still() {
        let mut world = World::new(7);
        let x = open_x(&world.map);
        let pos = Vec2::new(x, world.map.ground_height(x) + 400.0);
        let i = spawn(&mut world, pos);
        run(&mut world, 200);
        let s = &world.soldiers[i];
        assert!(s.grounded);
        assert!((s.pos.y - world.map.ground_height(x)).abs() < 3.0);
        assert!(world.events.iter().any(|e| matches!(e, Event::Landed { .. })));
        let rest = s.pos;
        run(&mut world, 120);
        assert!(world.soldiers[i].pos.distance(rest) < 0.01);
    }

    #[test]
    fn sprint_runs_a_little_faster_until_firing() {
        let mut world = World::new(7);
        let x = open_x(&world.map);
        let pos = Vec2::new(x, world.map.ground_height(x) + 1.0);
        let sprinter = spawn(&mut world, pos);
        let firing = spawn(&mut world, pos);
        for i in [sprinter, firing] {
            world.soldiers[i].input.move_x = 1;
            world.soldiers[i].input.sprint = true;
        }
        world.soldiers[firing].input.fire = true;
        run(&mut world, 30);
        let ran = |i: usize| world.soldiers[i].vel.x;
        assert!(ran(sprinter) > RUN_SPEED * 1.15 && ran(firing) <= RUN_SPEED + 1.0, "sprinter {} firing {}", ran(sprinter), ran(firing));
    }

    #[test]
    fn step_one_moves_only_that_soldier_like_step() {
        let mut world = World::new(7);
        world.freeze_left = 0.0;
        let x = open_x(&world.map);
        let pos = Vec2::new(x, world.map.ground_height(x) + 80.0);
        let a = spawn(&mut world, pos);
        let b = spawn(&mut world, pos);
        world.soldiers[a].input.move_x = 1;
        let mut both = World::new(7);
        both.soldiers = world.soldiers.clone();
        let id = world.soldiers[a].id;
        for _ in 0..40 {
            step_one(&mut world, id);
            step(&mut both);
        }
        assert_eq!(world.soldiers[a].pos, both.soldiers[a].pos);
        assert_eq!(world.soldiers[b].pos, pos);

        // A tick without the player's input must not move the soldier, or the server runs ahead of the client's prediction.
        both.soldiers[a].input_missing = true;
        let held = both.soldiers[a].pos;
        step(&mut both);
        assert_eq!(both.soldiers[a].pos, held);
    }

    #[test]
    fn jump_leaves_the_ground() {
        let mut world = World::new(7);
        let x = open_x(&world.map);
        let pos = Vec2::new(x, world.map.ground_height(x) + 5.0);
        let i = spawn(&mut world, pos);
        run(&mut world, 30);
        let start_y = world.soldiers[i].pos.y;
        world.soldiers[i].input.jump = true;
        run(&mut world, 12);
        world.soldiers[i].input.jump = false;
        assert!(!world.soldiers[i].grounded);
        assert!(world.events.iter().any(|e| matches!(e, Event::Jumped { .. })));
        run(&mut world, 15);
        assert!(world.soldiers[i].pos.y > start_y + 40.0);
        run(&mut world, 150);
        assert!(world.soldiers[i].grounded);
    }

    #[test]
    fn fast_fall_does_not_pass_through_a_platform() {
        let mut world = World::new(7);
        let walk = world.map.platforms.iter().find(|p| p.material == crate::map::Material::Concrete && (p.points[1].x - p.points[0].x).abs() > 300.0);
        let p = &walk.expect("the base roof").points;
        let (x, top) = ((p[0].x + p[1].x) * 0.5, p.iter().fold(f32::MIN, |m, q| m.max(q.y)));
        let i = spawn(&mut world, Vec2::new(x, top + 600.0));
        world.soldiers[i].vel.y = -3000.0;
        run(&mut world, 120);
        let s = &world.soldiers[i];
        assert!(s.grounded);
        assert!((s.pos.y - top).abs() < 1.0);
    }

    #[test]
    fn deep_mud_slows_the_run() {
        let mut ran = Vec::new();
        for mud in [0.0, crate::map::MUD_DEPTH] {
            let mut world = World::new(7);
            world.map = crate::Map::flat(2000.0, 0.0);
            world.map.mud.fill(mud);
            world.water.fill(0.0);
            let i = spawn(&mut world, Vec2::new(500.0, 2.0));
            world.soldiers[i].input.move_x = 1;
            run(&mut world, 120);
            ran.push(world.soldiers[i].pos.x - 500.0);
        }
        assert!(ran[1] < ran[0] * 0.6, "{ran:?}");
    }

    #[test]
    fn a_soldier_lands_on_ice_and_wades_in_open_water() {
        let mut stood = Vec::new();
        for want_ice in [true, false] {
            let mut world = World::new(7);
            world.map = crate::Map::flat(2000.0, 0.0);
            world.map.seed = (0..64).find(|&s| {
                world.map.seed = s;
                crate::water::frozen(&world.map, 500.0) == want_ice
            }).unwrap();
            world.water.fill(30.0);
            let i = spawn(&mut world, Vec2::new(500.0, 60.0));
            run(&mut world, 90);
            stood.push(world.soldiers[i].pos.y);
        }
        assert!((stood[0] - 30.0).abs() < 1.0, "on the ice: {stood:?}");
        assert!(stood[1] < 1.0, "through the water to the bottom: {stood:?}");
    }

    #[test]
    fn crouch_while_running_rolls_and_jump_while_backing_off_is_a_plain_jump() {
        let mut world = World::new(7);
        world.map = crate::Map::flat(2000.0, 0.0);
        let i = spawn(&mut world, Vec2::new(1000.0, 2.0));
        world.soldiers[i].input.move_x = -1;
        run(&mut world, 40);
        world.soldiers[i].input.crouch = true;
        run(&mut world, 1);
        assert!(world.events.iter().any(|e| matches!(e, Event::Rolled { .. })));
        assert!(world.soldiers[i].roll_left > 0.0);

        world.soldiers[i].input.crouch = false;
        run(&mut world, 60);
        world.soldiers[i].input.jump = true;
        run(&mut world, 1);
        assert!(world.events.iter().any(|e| matches!(e, Event::Jumped { .. })));
    }

    #[test]
    fn a_jump_beside_the_stairs_gets_on_and_they_lead_to_the_roof() {
        let mut world = World::new(7);
        let st = *world.map.stairs.iter().find(|st| st.building == Some(0)).unwrap();
        // Under the stairs, where the step is higher than a stair can be stepped on from the floor.
        let i = spawn(&mut world, Vec2::new(st.foot.x + (st.top.x - st.foot.x).signum() * 30.0, st.foot.y + 2.0));
        run(&mut world, 20);
        world.soldiers[i].input.jump = true;
        run(&mut world, 300);
        let s = &world.soldiers[i];
        assert!(s.on_stairs, "held W stops at the top");
        assert!(s.pos.distance(st.top) < 1.0);
        world.soldiers[i].input.jump = false;
        world.soldiers[i].input.move_x = (st.top.x - st.foot.x).signum() as i8;
        // A short step: the hatch can be near the edge of the roof.
        run(&mut world, 8);
        world.soldiers[i].input.move_x = 0;
        run(&mut world, 30);
        let s = &world.soldiers[i];
        assert!(s.grounded && !s.on_stairs);
        assert!((s.pos.y - st.top.y).abs() < 2.0, "on the roof, not fallen through the hatch: {}", s.pos.y);
    }

    #[test]
    fn a_held_w_climbs_every_flight_of_the_tallest_house_and_s_comes_back_down() {
        let mut world = World::new(9);
        let flights = |b: u16| world.map.stairs.iter().filter(move |st| st.building == Some(b)).copied();
        let tall = (0..world.map.buildings.len() as u16).max_by_key(|&b| flights(b).count()).unwrap();
        let low = flights(tall).min_by(|a, b| a.foot.y.total_cmp(&b.foot.y)).unwrap();
        let high = flights(tall).max_by(|a, b| a.top.y.total_cmp(&b.top.y)).unwrap();
        assert!(flights(tall).count() >= 3);
        let i = spawn(&mut world, low.foot + Vec2::Y * 2.0);
        run(&mut world, 20);
        world.soldiers[i].input.jump = true;
        run(&mut world, 1200);
        assert!(world.soldiers[i].pos.distance(high.top) < 1.0, "at {}", world.soldiers[i].pos);
        world.soldiers[i].input = Input { crouch: true, ..world.soldiers[i].input };
        world.soldiers[i].input.jump = false;
        run(&mut world, 1200);
        assert!(world.soldiers[i].pos.distance(low.foot) < 1.0, "at {}", world.soldiers[i].pos);
    }

    #[test]
    fn prone_from_a_run_dives_low_and_stops_fast_on_the_belly() {
        let mut world = World::new(7);
        world.map = crate::Map::flat(2000.0, 0.0);
        let i = spawn(&mut world, Vec2::new(500.0, 2.0));
        world.soldiers[i].input.move_x = 1;
        run(&mut world, 60);
        let start = world.soldiers[i].pos.x;
        world.soldiers[i].input.prone = true;
        run(&mut world, 1);
        world.soldiers[i].input.prone = false;
        let mut top = 0.0f32;
        for _ in 0..16 {
            run(&mut world, 1);
            top = top.max(world.soldiers[i].pos.y);
        }
        let s = &world.soldiers[i];
        assert!(s.prone && s.grounded, "down on the belly within a quarter second");
        assert!(top < 10.0, "a low dive, not a jump: {top}");
        run(&mut world, 20);
        let s = &world.soldiers[i];
        assert!(s.vel.x < 70.0, "stopped to a crawl: {}", s.vel.x);
        let carried = s.pos.x - start;
        assert!((40.0..140.0).contains(&carried), "carried forward: {carried}");
    }

    #[test]
    fn a_tap_of_prone_lies_down_until_the_next_tap() {
        let mut world = World::new(7);
        world.map = crate::Map::flat(2000.0, 0.0);
        let i = spawn(&mut world, Vec2::new(1000.0, 2.0));
        run(&mut world, 10);
        for _ in 0..2 {
            world.soldiers[i].input.prone = true;
            run(&mut world, 1);
            world.soldiers[i].input.prone = false;
            run(&mut world, 30);
            assert!(world.soldiers[i].prone);
            world.soldiers[i].input.prone = true;
            run(&mut world, 1);
            world.soldiers[i].input.prone = false;
            run(&mut world, 30);
            assert!(!world.soldiers[i].prone);
        }
    }

    #[test]
    fn a_jump_against_a_waist_high_block_vaults_but_a_run_or_a_jump_at_a_bank_does_not() {
        let mut world = World::new(7);
        let mut map = crate::Map::flat(2000.0, 0.0);
        let block = vec![Vec2::new(1000.0, 0.0), Vec2::new(1040.0, 0.0), Vec2::new(1040.0, 40.0), Vec2::new(1000.0, 40.0)];
        map.platforms.push(crate::map::Platform { points: block, material: crate::map::Material::Concrete, hp: f32::INFINITY, broken: false, building: None, part: crate::map::Part::Loose });
        for (i, h) in map.ground.iter_mut().enumerate().skip(30).take(4) {
            *h = (i - 29) as f32 * 12.0;
        }
        map.build_segments();
        world.map = map;
        let i = spawn(&mut world, Vec2::new(900.0, 2.0));
        world.soldiers[i].input = Input { move_x: 1, aim: Vec2::new(2000.0, 30.0), ..Input::default() };
        run(&mut world, 60);
        assert!(world.soldiers[i].pos.x < 1000.0 && world.soldiers[i].climb.is_none(), "a run alone stops at the block");
        world.soldiers[i].input.jump = true;
        run(&mut world, 2);
        assert!(world.soldiers[i].climb.is_some(), "a jump against it vaults");
        world.soldiers[i].input.jump = false;
        run(&mut world, 60);
        assert!(world.soldiers[i].pos.x > 1040.0, "over it, at {}", world.soldiers[i].pos);

        let bank = world.map.ground_step * 30.0;
        let j = spawn(&mut world, Vec2::new(bank - 20.0, 2.0));
        world.soldiers[j].input = Input { move_x: 1, jump: true, aim: Vec2::new(2000.0, 30.0), ..Input::default() };
        run(&mut world, 2);
        assert!(world.soldiers[j].climb.is_none(), "a jump at a bank stays a jump");
    }

    #[test]
    fn hands_reach_a_high_wall_and_a_ladder_leads_in_through_the_window_and_back() {
        let mut world = World::new(7);
        let mut map = crate::Map::flat(2000.0, 0.0);
        let wall = |x0: f32, y0: f32, x1: f32, y1: f32| crate::map::Platform { points: vec![Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)], material: crate::map::Material::Concrete, hp: f32::INFINITY, broken: false, building: None, part: crate::map::Part::Loose };
        map.platforms.push(wall(300.0, 0.0, 318.0, 92.0));
        // A wall up to a sill, with the floor behind it a little lower.
        map.platforms.push(wall(1000.0, 0.0, 1020.0, 240.0));
        map.platforms.push(wall(1020.0, 194.0, 1200.0, 210.0));
        map.ladders.push(crate::map::Ladder { foot: Vec2::new(991.0, 0.0), top: 240.0, wall: 1.0 });
        map.build_segments();
        world.map = map;
        let i = spawn(&mut world, Vec2::new(270.0, 1.0));
        world.soldiers[i].input = Input { move_x: 1, jump: true, aim: Vec2::new(900.0, 30.0), ..Input::default() };
        run(&mut world, 60);
        world.soldiers[i].input = Input { move_x: 1, aim: Vec2::new(900.0, 30.0), ..Input::default() };
        run(&mut world, 50);
        assert!(world.soldiers[i].pos.x > 300.0 && world.soldiers[i].pos.y < 93.0, "over the wall, at {}", world.soldiers[i].pos);

        let i = spawn(&mut world, Vec2::new(988.0, 1.0));
        run(&mut world, 3);
        world.soldiers[i].input = Input { jump: true, aim: Vec2::new(1200.0, 30.0), ..Input::default() };
        run(&mut world, 30);
        assert!(world.soldiers[i].on_ladder);
        world.soldiers[i].prev_input = world.soldiers[i].input;
        run(&mut world, 240);
        let s = &mut world.soldiers[i];
        assert!((s.pos - Vec2::new(1034.0, 210.0)).length() < 3.0 && s.grounded, "inside the window, at {}", s.pos);
        s.input = Input { move_x: -1, crouch: true, aim: Vec2::new(1200.0, 30.0), ..Input::default() };
        run(&mut world, 1);
        world.soldiers[i].prev_input = world.soldiers[i].input;
        run(&mut world, 60);
        assert!(world.soldiers[i].on_ladder && world.soldiers[i].pos.x < 1000.0, "back on the ladder, at {}", world.soldiers[i].pos);
    }

    #[test]
    fn w_with_the_key_toward_a_door_goes_in_and_not_up_the_ladder() {
        let mut world = World::new(14);
        world.freeze_left = 0.0;
        for l in world.map.ladders.clone() {
            let lintel = l.foot + Vec2::Y * 100.0;
            if world.map.raycast(lintel, lintel + Vec2::X * l.wall * 60.0).is_some() {
                continue;
            }
            let start = crate::rules::resting_point(&world.map, l.foot + Vec2::new(-l.wall * 70.0, 90.0));
            let i = spawn(&mut world, start);
            let id = world.soldiers[i].id;
            let mut inside = false;
            for t in 0..240 {
                world.soldiers[i].input = Input { move_x: l.wall as i8, jump: t % 40 > 24, aim: l.foot + Vec2::X * l.wall * 900.0, ..Input::default() };
                step_one(&mut world, id);
                inside |= (world.soldiers[i].pos.x - l.foot.x) * l.wall > 45.0;
            }
            assert!(inside, "stuck at the ladder at {}", l.foot);
        }
    }

    #[test]
    fn standing_on_a_slope_does_not_drift() {
        let mut world = World::new(7);
        let mut ramp = crate::Map::flat(2000.0, 0.0);
        for (i, h) in ramp.ground.iter_mut().enumerate() {
            *h = i as f32 * 20.0 * 0.5;
        }
        ramp.build_segments();
        world.map = ramp;
        let x = 1000.0;
        let pos = Vec2::new(x, world.map.ground_height(x) + 2.0);
        let i = spawn(&mut world, pos);
        world.soldiers[i].input = Input { aim: Vec2::new(x - 300.0, 200.0), ..Input::default() };
        run(&mut world, 30);
        let rest = world.soldiers[i].pos;
        run(&mut world, 300);
        let s = &world.soldiers[i];
        assert!(s.grounded);
        assert!(s.ground_normal.x.abs() > 0.05);
        assert!(s.pos.distance(rest) < 0.01);
    }
}

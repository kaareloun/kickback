use glam::Vec2;

use crate::grenades;
use crate::map::Map;
use crate::squads::{self, Job, SIGHT_RANGE};
use crate::{BODY_RADIUS, Bounds, DT, GrenadeKind, Input, MAX_HEALTH, PlayerId, Soldier, WeaponKind, World, melee};

const SCAN_TICKS: u64 = 12;
/// Players up to this rank count as new. See `scan`.
const ROOKIE_RANKS: std::ops::RangeInclusive<u16> = 1..=3;

/// What one bot remembers between ticks.
#[derive(Clone, Debug, Default)]
pub struct Brain {
    /// What its squad wants from it. See `squads`.
    pub(crate) job: Job,
    /// Seconds at the place of the job.
    pub(crate) in_place: f32,
    target: Option<PlayerId>,
    /// An enemy in view that has not caught the eye yet, and how much it has, 0..1.
    noticing: Option<PlayerId>,
    notice: f32,
    aim_head: bool,
    seen_for: f32,
    reaction: f32,
    /// Radians off the target. Shrinks while the bot keeps the same target.
    aim_error: f32,
    /// How much of the recoil the bot pulls down, 0..1.
    recoil_control: f32,
    burst: f32,
    pause: f32,
    crouch: bool,
    strafe: i8,
    strafe_for: f32,
    /// Behind a low wall: up to look and shoot or down, and for how long.
    up: bool,
    peek_for: f32,
    /// Where the eyes wander while nothing happens: an angle off the watched point.
    gaze: f32,
    gaze_for: f32,
    progress_x: f32,
    stuck_for: f32,
    /// Seconds left walking away from a spot the bot could not get past.
    detour_for: f32,
    detour_dir: i8,
    /// How often it had to back off lately.
    balked: f32,
    /// The direction that lands bullets over the heads of a hidden enemy.
    cover_dir: Option<Vec2>,
    cover_wait: f32,
    throw: Option<Throw>,
    /// Knocks the enemy's swing aside, decided once per swing.
    guard: Option<bool>,
    melee_wait: f32,
    /// Seconds left lying down to shoot.
    prone_for: f32,
    /// Seconds since something over this bot began to give way.
    alarm: f32,
}

/// A grenade on its way out of the hand.
#[derive(Clone, Copy, Debug)]
struct Throw {
    kind: GrenadeKind,
    to: Vec2,
    at: f32,
}

impl Brain {
    pub(crate) fn set_job(&mut self, job: Job) {
        if (job.to - self.job.to).abs().max_element() > 30.0 {
            self.in_place = 0.0;
            self.peek_for = 0.0;
        }
        if job.suppress.is_none_or(|p| self.job.suppress.is_none_or(|o| o.distance(p) > 90.0)) {
            self.cover_dir = None;
        }
        self.job = job;
    }
}

/// Sets the input of every bot for this tick.
pub fn think(world: &mut World) {
    let World { soldiers, bot_brains, .. } = world;
    bot_brains.retain(|id, _| soldiers.iter().any(|s| s.id == *id));
    squads::update(world);
    // Who is down, and where: helpers walk up to them as they are dragged.
    let down: Vec<(PlayerId, Vec2)> = world.soldiers.iter().filter(|s| !s.alive).map(|s| (s.id, s.pos)).collect();
    let World { soldiers, map, smokes, strikes, rng, bounds, tick, bot_brains, emplacements, grenades, train, .. } = world;
    for i in 0..soldiers.len() {
        if !soldiers[i].is_bot {
            continue;
        }
        let brain = bot_brains.entry(soldiers[i].id).or_default();
        if !soldiers[i].alive {
            *brain = Brain::default();
            continue;
        }
        if (*tick + soldiers[i].id as u64 * 5).is_multiple_of(SCAN_TICKS) {
            scan(soldiers, map, smokes, rng, i, brain);
        }
        let at = soldiers[i].pos;
        // Out of a house that creaks, away from a chimney that leans, from where a stray shell comes down and from
        // a grenade at the feet.
        let shell = || strikes.iter().find(|s| s.caller.is_none() && s.pos.distance(at) < crate::artillery::STRAY_RADIUS + 60.0).map(|s| s.pos.x);
        let frag = || grenades.iter().find(|g| g.kind == GrenadeKind::Frag && g.weapon.is_none() && g.team != soldiers[i].team && g.fuse < 1.7 && g.pos.distance(at) < 170.0).map(|g| g.pos.x);
        let flee = map.flee(at).or_else(|| shell().or_else(frag).map(|x| if at.x < x { -1.0 } else { 1.0 }));
        let post = brain.job.man.map(|m| emplacements[m as usize].pos(map));
        let mut input = think_one(soldiers, map, rng, *bounds, i, brain, flee, &down, post);
        let track = (at.y - crate::train::RAIL).abs() < 8.0 && soldiers[i].grounded && map.on_track(at.x);
        if track && train.is_some_and(|t| t.threatens(map, at.x)) {
            input = Input { aim: input.aim, crouch: true, jump: !soldiers[i].prev_input.jump, ..Input::default() };
        }
        soldiers[i].input = input;
    }
}

fn torso(s: &Soldier) -> Vec2 {
    s.pos + Vec2::new(0.0, s.height() * 0.55)
}

/// Finds an enemy the way a person does: in front and in the open at once, far off, crouched or from the corner of
/// the eye only after a while, behind the back only by ear. A flashed bot sees nobody, and nobody sees through smoke.
fn scan(soldiers: &[Soldier], map: &Map, smokes: &[crate::Smoke], rng: &mut fastrand::Rng, i: usize, b: &mut Brain) {
    let me = &soldiers[i];
    let eye = me.shoulder();
    let sees = |p: Vec2| me.flashed < 0.5 && map.line_of_sight(eye, p) && !grenades::smoke_blocks(smokes, eye, p);
    let mut enemies: Vec<(f32, &Soldier)> = soldiers
        .iter()
        .filter(|s| s.alive && s.team != me.team)
        .map(|s| (s.pos.distance(me.pos), s))
        .filter(|(d, s)| *d < SIGHT_RANGE && ((s.pos.x - me.pos.x) * me.facing > 0.0 || *d < 170.0 || (s.input.fire && *d < if quiet(s) { HEARD_QUIET } else { HEARD }) || b.target == Some(s.id)))
        .collect();
    enemies.sort_by(|a, b| a.0.total_cmp(&b.0));
    let seen = enemies.iter().find_map(|&(d, e)| {
        if sees(torso(e)) {
            Some((d, e, false))
        } else if sees(e.head_center()) {
            Some((d, e, true))
        } else {
            None
        }
    });
    let Some((d, e, head_only)) = seen else {
        (b.target, b.noticing, b.notice) = (None, None, 0.0);
        return;
    };
    if b.target != Some(e.id) {
        if b.noticing != Some(e.id) {
            (b.noticing, b.notice) = (Some(e.id), 0.0);
        }
        let still = if e.vel.length() < 40.0 { 0.65 } else { 1.0 };
        let small = if e.prone || head_only { 0.5 } else if e.crouching { 0.75 } else { 1.0 };
        let called = if b.job.watch.is_some_and(|w| (w.x - e.pos.x).abs() < 260.0) { 2.0 } else { 1.0 };
        let loud = if e.input.fire && !quiet(e) { 2.5 } else { 1.0 };
        b.notice += SCAN_TICKS as f32 * DT * still * small * called * loud / (0.06 + 0.75 * (d / SIGHT_RANGE).powi(2));
        if b.notice < 1.0 {
            return;
        }
        b.target = Some(e.id);
        b.seen_for = 0.0;
        // New players get a slower, looser bot, so their first fights can be won.
        let rookie = !e.is_bot && ROOKIE_RANKS.contains(&e.rank);
        let (slow, loose) = if rookie { (0.3, 2.0) } else { (0.0, 1.0) };
        b.reaction = 0.22 + rng.f32() * 0.2 + slow;
        b.aim_error = (0.04 + rng.f32() * 0.1) * loose * if rng.bool() { 1.0 } else { -1.0 };
        b.recoil_control = 0.4 + rng.f32() * 0.4;
        b.aim_head = rng.f32() < 0.25;
    }
    b.aim_head |= head_only;
}

/// How far a gun that fires gives its shooter away, without and with a suppressor.
pub const HEARD: f32 = 900.0;
pub const HEARD_QUIET: f32 = 260.0;

fn quiet(s: &Soldier) -> bool {
    s.held().mods.has(crate::Mods::SUPPRESSOR)
}

#[allow(clippy::too_many_arguments)]
fn think_one(soldiers: &[Soldier], map: &Map, rng: &mut fastrand::Rng, bounds: Bounds, i: usize, b: &mut Brain, flee: Option<f32>, down: &[(PlayerId, Vec2)], post: Option<Vec2>) -> Input {
    let me = &soldiers[i];
    let mut input = Input { aim: me.shoulder() + Vec2::new(me.facing * 200.0, 0.0), ..Default::default() };
    if me.climb.is_some() || me.stagger > 0.0 {
        return input;
    }
    if me.on_ladder {
        let up = b.job.to.y > me.pos.y - 30.0 || (b.job.to.x - me.pos.x).abs() > 60.0;
        (input.jump, input.crouch) = (up, !up);
        return input;
    }
    let target = b.target.and_then(|t| soldiers.iter().find(|s| s.id == t && s.alive));
    if me.mount.is_some() {
        man_the_gun(me, target, rng, b, &mut input, flee.is_some());
        return input;
    }
    match target {
        Some(t) => fight(me, t, rng, b, &mut input),
        None => {
            b.target = None;
            (b.crouch, b.burst) = (false, 0.0);
            look_round(me, rng, b, &mut input);
        }
    }
    let help = b.job.help.and_then(|(id, at)| down.iter().find(|d| d.0 == id).map(|d| (d.1, at)));
    match help {
        Some((body, at)) => help_up(me, map, b, target, body, at, &mut input),
        None => carry_out(me, map, rng, b, target, post, &mut input),
    }
    if help.is_none() {
        toss(me, map, b, &mut input);
        lie_down(soldiers, rng, me, b, &mut input);
    }
    // Some need longer to notice.
    match flee {
        Some(dir) => {
            b.alarm += DT;
            if b.alarm > 0.25 + (me.id % 4) as f32 * 0.2 {
                (input.move_x, input.sprint, input.crouch, input.prone, input.fire) = (dir as i8, true, false, false, false);
                input.aim = me.shoulder() + Vec2::new(dir * 200.0, 0.0);
            }
        }
        None => b.alarm = 0.0,
    }

    // The foot of the base stairs is this close to the edge: bots walk off them first.
    if !me.on_stairs && me.pos.x < bounds.left + 40.0 {
        input.move_x = 1;
    } else if !me.on_stairs && me.pos.x > bounds.right - 40.0 {
        input.move_x = -1;
    }

    if input.move_x != 0 {
        let hits = |h: f32, far: f32| map.raycast(me.pos + Vec2::Y * h, me.pos + Vec2::new(input.move_x as f32 * far, h)).is_some();
        // A low roof ahead, like the mouth of a dugout: duck. If that was no way in, over it, from a step farther back.
        let roof = hits(34.0, 30.0) && !hits(14.0, 40.0) && !hits(24.0, 40.0);
        let over = b.balked > 0.4 && me.grounded && [14.0, 34.0, 43.0].iter().any(|&h| hits(h, 60.0));
        // Knee and chest: a crate on a slope can hang over the knee.
        let blocked = hits(14.0, 30.0) || (hits(34.0, 30.0) && !roof);
        if me.grounded && !blocked && !over && (roof || hits(43.0, 34.0) || (me.crouching && map.raycast(me.pos + Vec2::Y * 20.0, me.pos + Vec2::Y * 50.0).is_some())) {
            (input.crouch, input.sprint) = (true, false);
        }
        // Up to a wall the hands can reach and over it from close by. Else a jump, held through the rise: a tap
        // is a short hop that never clears a crate.
        if blocked && me.grounded && !hits(112.0, 40.0) {
            input.jump = (hits(20.0, BODY_RADIUS + 5.0) || hits(34.0, BODY_RADIUS + 5.0)) && !me.prev_input.jump;
        } else if (me.grounded || me.vel.y > 0.0) && blocked {
            input.jump = true;
        }
        input.jump |= over && !blocked;
        if me.grounded && !crate::movement::in_wire(map, me.pos) && crate::movement::in_wire(map, me.pos + Vec2::X * input.move_x as f32 * 30.0) {
            input.jump = true;
        }
        // A wall there is no way round: shoot a hole in it.
        b.balked = (b.balked - DT / 15.0).max(0.0);
        if b.balked > 1.2 && blocked && b.target.is_none() {
            input.aim = me.shoulder() + Vec2::new(input.move_x as f32 * 200.0, 0.0);
            (input.fire, input.sprint) = (true, false);
        }
        if (me.pos.x - b.progress_x).abs() > 24.0 {
            b.progress_x = me.pos.x;
            b.stuck_for = 0.0;
        } else {
            b.stuck_for += DT;
        }
        if b.stuck_for > 1.0 && (me.grounded || me.vel.y > 0.0) {
            input.jump = true;
        }
        // Jumping in place never ends on its own. Back off, then try again.
        if b.stuck_for > 3.0 {
            b.stuck_for = 0.0;
            b.balked += 1.0;
            b.detour_dir = -input.move_x;
            b.detour_for = 1.0 + rng.f32() * 1.5;
        }
    } else {
        b.progress_x = me.pos.x;
        b.stuck_for = 0.0;
    }
    if b.detour_for > 0.0 {
        b.detour_for -= DT;
        b.progress_x = me.pos.x;
        input.move_x = b.detour_dir;
        input.jump = false;
        input.use_key = false;
    }

    let w = me.held();
    let mag = w.kind.stats().mag;
    if w.reload_left <= 0.0 && !input.melee && w.ammo < mag && (w.ammo == 0 || (b.target.is_none() && !input.fire && w.ammo * 5 < mag * 2)) {
        input.reload = true;
        input.fire = false;
    }
    input
}

/// Moves the way the squad wants. Up close every man fights his own fight.
fn carry_out(me: &Soldier, map: &Map, rng: &mut fastrand::Rng, b: &mut Brain, target: Option<&Soldier>, post: Option<Vec2>, input: &mut Input) {
    let gap = target.map(|t| t.pos.distance(me.pos));
    let to = b.job.to - me.pos;
    let stands = b.job.wary && (target.is_some() || me.pinned >= 1.0);
    let run = b.job.run && !stands;
    let there = to.x.abs() < 16.0 && to.y.abs() < 45.0 && !me.on_stairs;
    if gap.is_some_and(|d| d < 330.0) && !(run && gap.is_some_and(|d| d > 190.0)) {
        return;
    }
    if let Some(gun) = post
        && me.pos.distance(gun) < crate::emplacements::MAN_REACH * 0.6
        && me.grounded
    {
        (input.move_x, input.fire, input.crouch) = (0, false, false);
        input.use_key = !me.prev_input.use_key;
        return;
    }
    if !there {
        b.in_place = 0.0;
        travel(me, map, b, b.job.to, input);
        let down = input.crouch && input.move_x == 0;
        if me.pinned >= 1.0 && !run && me.grounded {
            (input.move_x, input.crouch, input.jump) = (0, true, false);
        } else if (run || (me.pinned > 0.15 && !stands)) && gap.is_none_or(|d| d > 330.0) {
            (input.sprint, input.fire, input.aim_down, input.crouch) = (true, false, false, false);
            // A fresh press at speed is a slide: into cover on the seat of the trousers.
            input.crouch = down || b.job.low && to.x.abs() < 120.0 && to.y.abs() < 45.0 && (me.slide_left > 0.0 || me.vel.x.abs() > 215.0);
        } else if target.is_some() {
            // Shoots on the walk, and a gun that needs a steady hand stops for it.
            input.crouch = false;
            if input.aim_down && input.fire {
                input.move_x = 0;
            }
        }
        return;
    }
    b.in_place += DT;
    input.move_x = 0;
    let threat = target.is_some() || b.job.suppress.is_some();
    if b.job.low {
        b.peek_for -= DT;
        if b.peek_for <= 0.0 {
            b.up = !b.up && me.pinned < 1.0;
            b.peek_for = match (b.up, threat) {
                (true, true) => 1.3 + rng.f32() * 1.6,
                (false, true) => 0.5 + rng.f32() * 0.8,
                (true, false) => 2.5 + rng.f32() * 3.0,
                (false, false) => 1.0 + rng.f32() * 1.5,
            };
        }
        // Loads behind the wall, not over it.
        input.crouch = !b.up || me.pinned >= 1.0 || me.held().reload_left > 0.0;
    } else {
        input.crouch |= me.pinned >= 1.0 || (threat && me.id % 3 != 0);
        // In the open a man under fire does not stand like a post.
        if target.is_some() && !input.crouch {
            input.move_x = b.strafe;
        }
    }
    if target.is_none() && !input.crouch {
        suppress(me, map, rng, b, input);
    }
}

/// Looks where the squad needs eyes, and lets them wander.
fn look_round(me: &Soldier, rng: &mut fastrand::Rng, b: &mut Brain, input: &mut Input) {
    b.gaze_for -= DT;
    if b.gaze_for <= 0.0 {
        b.gaze_for = 0.9 + rng.f32() * 2.2;
        b.gaze = (rng.f32() - 0.4) * 0.5;
    }
    let shoulder = me.shoulder();
    let to = b.job.watch.filter(|w| (w.x - me.pos.x).abs() > 40.0).map_or(Vec2::new(me.facing * 300.0, 0.0), |w| w - shoulder);
    let side = to.x.signum();
    let up = (to.y.atan2(to.x.abs()) + b.gaze * 0.6).clamp(-0.6, 0.9);
    let want = Vec2::new(up.cos() * side, up.sin()) * 300.0;
    // The gun swings over, it does not jump.
    let now = me.prev_input.aim - shoulder;
    let eased = if now.x * side > 0.0 { now.normalize_or(want).lerp(want / 300.0, 0.12) * 300.0 } else { want };
    input.aim = shoulder + eased;
}

/// Runs to a fallen mate, pulls them behind something when the squad knows a place, and helps them up.
fn help_up(me: &Soldier, map: &Map, b: &mut Brain, target: Option<&Soldier>, body: Vec2, at: Vec2, input: &mut Input) {
    let to = body.x - me.pos.x;
    if to.abs() > 30.0 || (body.y - me.pos.y).abs() > 30.0 {
        travel(me, map, b, body, input);
        if target.is_none_or(|t| t.pos.distance(me.pos) > 400.0) {
            (input.sprint, input.fire, input.crouch) = (true, false, false);
        }
        return;
    }
    let rest = at.x - me.pos.x;
    (input.use_key, input.fire, input.jump, input.sprint, input.crouch) = (true, false, false, false, false);
    // Walks backwards and keeps the eyes on the enemy's side.
    input.move_x = if rest.abs() > 20.0 && (at.y - body.y).abs() < 45.0 { rest.signum() as i8 } else { 0 };
    input.crouch = input.move_x == 0;
}

/// At a FOB gun: fires at who it sees, sprays where the enemy was seen last, and lobs shells on what is far off.
fn man_the_gun(me: &Soldier, target: Option<&Soldier>, rng: &mut fastrand::Rng, b: &mut Brain, input: &mut Input, flee: bool) {
    let close = target.is_some_and(|t| t.pos.distance(me.pos) < 170.0);
    if b.job.man.is_none() || b.job.help.is_some() || close || flee {
        input.use_key = !me.prev_input.use_key;
        return;
    }
    let mortar = me.held().kind == WeaponKind::Mortar;
    let point = b.job.suppress.or(b.job.watch);
    if let (Some(t), false) = (target, mortar) {
        fight(me, t, rng, b, input);
        input.crouch = false;
    } else if let Some(p) = point {
        b.strafe_for -= DT;
        if b.strafe_for <= 0.0 {
            // Each salvo lands a little elsewhere.
            b.strafe_for = 0.8 + rng.f32() * 1.2;
            b.gaze = rng.f32() - 0.5;
        }
        let spread = if mortar { Vec2::new(b.gaze * 420.0, 0.0) } else { Vec2::new(0.0, b.gaze * 60.0) };
        input.aim = p + spread;
        input.fire = if mortar { b.job.watch.is_some() && b.in_place > 1.0 } else { b.job.suppress.is_some() && b.gaze > -0.2 };
    }
    b.in_place += DT;
    input.move_x = 0;
}

/// Throws the grenade the squad asked for, if an arc finds its way there.
fn toss(me: &Soldier, map: &Map, b: &mut Brain, input: &mut Input) {
    if let Some((kind, at)) = b.job.toss.take()
        && b.throw.is_none()
        && me.grounded
        && !me.on_stairs
        && grenades::path(map, me.shoulder(), grenades::launch(map, me.shoulder(), at)).iter().any(|p| (p.x - at.x).abs() < 45.0 && (p.y - at.y).abs() < 70.0)
    {
        b.throw = Some(Throw { kind, to: at, at: 0.0 });
    }
    let Some(t) = &mut b.throw else { return };
    if t.at > 0.7 || me.grenades[t.kind as usize] == 0 {
        b.throw = None;
        return;
    }
    (input.move_x, input.fire, input.crouch, input.sprint, input.jump, input.reload) = (0, false, false, false, false, false);
    input.aim = t.to;
    input.select = 3 + t.kind as u8;
    // Picks it first, then winds up, and lets go.
    input.throw = t.at > 0.05 && t.at < 0.35;
    t.at += DT;
}

fn fight(me: &Soldier, t: &Soldier, rng: &mut fastrand::Rng, b: &mut Brain, input: &mut Input) {
    let stats = me.held().kind.stats();
    let shoulder = me.shoulder();
    let mut point = if b.aim_head { t.head_center() } else { torso(t) };
    let dist = point.distance(shoulder).max(50.0);
    // Lead a moving target and aim over the drop.
    let time = crate::combat::flight_time(dist, stats.bullet_speed).unwrap_or(dist / stats.bullet_speed);
    point += t.vel * time + Vec2::Y * 0.5 * crate::combat::BULLET_GRAVITY * time * time;
    let facing = if point.x < shoulder.x { -1.0 } else { 1.0 };

    b.seen_for += DT;
    let pinned = me.pinned >= 1.0;
    // Pinned down, the aim shakes. A shaky aim holds back the trigger of a semi-automatic.
    let shake = if pinned { 0.03 } else { 0.004 };
    b.aim_error = b.aim_error * (-2.5 * DT).exp() + (rng.f32() - 0.5) * shake;
    let mut angle = (point - shoulder).to_angle() + b.aim_error;
    // Pull down only once the kick is felt, and never all of it.
    if me.recoil > stats.kick * 2.5 {
        angle -= me.recoil * facing * b.recoil_control;
    }
    input.aim = shoulder + Vec2::from_angle(angle) * dist;

    let max_error = if stats.automatic { 0.1 } else { 0.02 };
    let ready = b.seen_for >= b.reaction && me.held().reload_left <= 0.0 && me.held().ammo > 0;
    if b.pause > 0.0 {
        b.pause -= DT;
    } else if ready && b.aim_error.abs() < max_error {
        if b.burst <= 0.0 {
            b.burst = if stats.automatic { 0.2 + rng.f32() * 0.45 } else { DT };
            b.crouch = me.grounded && (me.held().kind == WeaponKind::Lmg || rng.f32() < 0.35);
        }
        input.fire = true;
        b.burst -= DT;
        if b.burst <= 0.0 {
            b.pause = if stats.automatic { 0.2 + rng.f32() * 0.4 } else { stats.fire_interval + 0.1 + rng.f32() * 0.35 };
        }
    }
    input.crouch = (b.crouch || pinned) && me.grounded;
    // Guns that hit little from the hip.
    input.aim_down = stats.aimed < 0.3;

    let keep = match me.held().kind {
        WeaponKind::Sniper => 900.0,
        WeaponKind::Dmr | WeaponKind::Rocket | WeaponKind::Mortar => 700.0,
        WeaponKind::Rifle | WeaponKind::Ak | WeaponKind::Aug | WeaponKind::Lmg | WeaponKind::Minigun | WeaponKind::GrenadeLauncher => 550.0,
        WeaponKind::Smg | WeaponKind::Vector | WeaponKind::Revolver => 350.0,
        WeaponKind::Pistol | WeaponKind::MachinePistol => 300.0,
        WeaponKind::Shotgun | WeaponKind::SawnOff => 160.0,
    };
    b.strafe_for -= DT;
    if b.strafe_for <= 0.0 {
        b.strafe = rng.i8(-1..=1);
        b.strafe_for = 0.4 + rng.f32() * 0.9;
    }
    let dx = t.pos.x - me.pos.x;
    input.move_x = if input.crouch {
        0
    } else if dx.abs() > keep * 1.3 {
        dx.signum() as i8
    } else if dx.abs() < keep * 0.7 {
        -dx.signum() as i8
    } else {
        b.strafe
    };
    close_fight(me, t, rng, b, input);
    // Now and then a jump, or a tap of crouch while running, which is a roll.
    if me.grounded && !input.melee && !input.crouch && rng.f32() < 0.004 {
        input.jump = true;
    } else if me.grounded && input.move_x != 0 && rng.f32() < 0.006 {
        input.crouch = true;
    }
}

/// Hand to hand: a bot with an empty gun or an enemy at arm's length swings, and some knock a swing aside in time.
fn close_fight(me: &Soldier, t: &Soldier, rng: &mut fastrand::Rng, b: &mut Brain, input: &mut Input) {
    b.melee_wait -= DT;
    let d = t.pos - me.pos;
    let side = d.x.signum() as i8;
    let reach = melee::blow(me).reach;
    if d.y.abs() > 30.0 || !me.grounded || me.prone {
        return;
    }
    // Steps in while the gun is no use. The shotgun crews and every fourth bot like it close anyway.
    let useless = me.held().ammo == 0 || me.held().reload_left > 0.0;
    let brave = me.id % 4 == 0 && me.health > MAX_HEALTH * 0.5;
    if d.x.abs() < if useless { 200.0 } else if brave { 260.0 } else { 90.0 } && d.x.abs() > reach * 0.75 {
        (input.move_x, input.crouch, input.sprint) = (side, false, useless || brave);
    }
    // Nobody fights chest to chest.
    if d.x.abs() < 27.0 {
        input.move_x = -side;
    }
    let coming = melee::swung_for(t).filter(|_| t.facing == -d.x.signum() && d.x.abs() < melee::blow(t).reach + 16.0);
    match coming {
        Some(age) => {
            let guard = *b.guard.get_or_insert_with(|| rng.f32() < 0.45);
            if guard && age > 0.17 {
                input.melee = !me.prev_input.melee;
            } else if !guard {
                input.move_x = -side;
            }
        }
        None => {
            b.guard = None;
            let open = t.stagger > 0.0;
            if d.x.abs() < reach * 0.85 && (open || b.melee_wait <= 0.0) {
                input.melee = !me.prev_input.melee;
                b.melee_wait = 1.0 + rng.f32() * 0.9;
            }
        }
    }
    input.fire &= !input.melee;
}

/// Bots with a long gun lie down for a far shot, and get up when the enemy is gone or close.
fn lie_down(soldiers: &[Soldier], rng: &mut fastrand::Rng, me: &Soldier, b: &mut Brain, input: &mut Input) {
    b.prone_for -= DT;
    let far = b.in_place > 0.0 && !b.job.low && b.target.and_then(|t| soldiers.iter().find(|s| s.id == t)).is_some_and(|t| t.pos.distance(me.pos) > 520.0);
    if me.prone {
        (input.move_x, input.crouch, input.jump) = (0, false, false);
        input.prone = (b.prone_for <= 0.0 || !far) && me.settle == 0.0 && !me.prev_input.prone;
    } else if far && me.grounded && matches!(me.held().kind, WeaponKind::Lmg | WeaponKind::Sniper | WeaponKind::Dmr) && b.prone_for < -4.0 && rng.f32() < 0.012 {
        input.prone = true;
        b.prone_for = 4.0 + rng.f32() * 5.0;
    }
}

/// Keeps heads down where the enemy was seen last: straight at the spot, or over the cover in front of it.
fn suppress(me: &Soldier, map: &Map, rng: &mut fastrand::Rng, b: &mut Brain, input: &mut Input) {
    let Some(at) = b.job.suppress else { return };
    let w = me.held();
    let stats = w.kind.stats();
    if stats.blast.is_some() || w.reload_left > 0.0 || w.ammo == 0 || !me.grounded {
        return;
    }
    b.cover_wait -= DT;
    let from = me.shoulder();
    if b.cover_dir.is_none() && b.cover_wait <= 0.0 {
        b.cover_wait = 0.5;
        b.cover_dir = if map.line_of_sight(from, at) { Some((at - from).normalize()) } else { lob(map, from, at, stats.bullet_speed) };
    }
    let Some(dir) = b.cover_dir else { return };
    let angle = dir.to_angle() - me.recoil * dir.x.signum() * 0.6 + b.gaze * 0.06;
    input.aim = from + Vec2::from_angle(angle) * 400.0;
    if b.pause > 0.0 {
        b.pause -= DT;
        return;
    }
    if b.burst <= 0.0 {
        b.burst = if stats.automatic { 0.3 + rng.f32() * 0.6 } else { DT };
    }
    input.fire = true;
    b.burst -= DT;
    if b.burst <= 0.0 {
        b.pause = if stats.automatic { 0.35 + rng.f32() * 0.7 } else { 0.7 + rng.f32() * 0.9 };
    }
}

/// The lowest firing direction whose bullets clear the cover on the way and pass a little over `head`.
fn lob(map: &Map, from: Vec2, head: Vec2, speed: f32) -> Option<Vec2> {
    const STEP: f32 = 1.0 / 30.0;
    let side = (head.x - from.x).signum();
    let flat = (head.y - from.y).atan2((head.x - from.x).abs());
    for k in 0..30 {
        let up = flat + k as f32 * 0.012;
        let dir = Vec2::new(side * up.cos(), up.sin());
        let (mut p, mut v) = (from, dir * speed);
        for _ in 0..120 {
            let next = p + v * STEP;
            v.y -= crate::combat::BULLET_GRAVITY * STEP;
            v *= 1.0 - crate::combat::BULLET_DRAG * STEP;
            if (next.x - head.x) * side >= -150.0 {
                let over = next.y - head.y;
                if over > 220.0 {
                    return None;
                }
                if over > 30.0 {
                    return Some(dir);
                }
                break;
            }
            if !map.line_of_sight(p, next) {
                break;
            }
            p = next;
        }
    }
    None
}

/// One tick of the way to a place, over stairs and ladders when it is on another floor.
fn travel(me: &Soldier, map: &Map, b: &Brain, goal: Vec2, input: &mut Input) {
    let dx = goal.x - me.pos.x;
    input.move_x = if dx.abs() > 12.0 { dx.signum() as i8 } else { 0 };
    if b.target.is_none() && b.job.watch.is_none_or(|w| (w.x - me.pos.x) * dx > 0.0 || dx.abs() > 200.0 && b.job.run) && dx.abs() > 40.0 {
        input.aim = me.shoulder() + Vec2::new(dx.signum() * 300.0, b.gaze * 90.0);
    }
    // On a walkway or on what stands on it.
    let walkway = map.deck_under(goal.x, goal.y + 2.0).is_some_and(|y| goal.y - y < 60.0);
    // On the stairs: walk up while the goal is higher, else back down.
    if me.on_stairs {
        if let Some((st, _)) = map.stair_near(me.pos, 0.0) {
            let up_x = (st.top.x - st.foot.x).signum() as i8;
            input.move_x = if goal.y > st.top.y - 60.0 && (goal.x - st.top.x).abs() < if walkway { 1400.0 } else { 700.0 } { up_x } else { -up_x };
        }
        (input.jump, input.crouch) = (false, false);
        return;
    }
    if !me.grounded {
        // Straight down through the hole in a floor. Steering would grab the far edge and climb up again.
        if me.vel.y < 0.0 && goal.y < me.pos.y - 60.0 && map.backdrops.iter().any(|(lo, hi)| me.pos.cmpgt(*lo).all() && me.pos.cmplt(*hi).all()) {
            input.move_x = 0;
        }
        return;
    }
    // A goal up on a floor: walk to the foot of the nearest stairs that lead up from here, or to a ladder.
    if goal.y > me.pos.y + 90.0 && dx.abs() < if walkway { 1400.0 } else { 420.0 } {
        let near = |a: &Vec2, c: &Vec2| (a.x - me.pos.x).abs().total_cmp(&(c.x - me.pos.x).abs());
        let stairs = map.stairs.iter().filter(|st| (st.foot.y - me.pos.y).abs() < 30.0 && st.top.y > me.pos.y + 60.0 && (st.foot.x - goal.x).abs() < if walkway { 1400.0 } else { 700.0 }).map(|st| st.foot).min_by(near);
        let ladder = || map.ladders.iter().filter(|l| (l.foot.y - me.pos.y).abs() < 40.0 && l.top > me.pos.y + 90.0 && (l.foot.x - goal.x).abs() < 420.0).map(|l| l.foot).min_by(near);
        if let Some(foot) = stairs.or_else(ladder) {
            let to = foot.x - me.pos.x;
            input.move_x = if to.abs() < 10.0 { 0 } else { to.signum() as i8 };
            // A fresh press steps onto them.
            input.jump = input.move_x == 0 && !me.prev_input.jump;
        }
    } else if goal.y < me.pos.y - 60.0 && dx.abs() < 260.0 && map.deck_under(me.pos.x, me.pos.y + 1.0).is_some_and(|y| me.pos.y - y < 1.0) {
        // Lets go of the walkway.
        (input.move_x, input.sprint, input.crouch, input.jump) = (0, false, true, !me.prev_input.jump);
    } else if walkway && goal.y > me.pos.y + 2.0 && map.deck_under(me.pos.x + dx.signum() * 40.0, goal.y + 2.0).is_some_and(|y| (2.0..70.0).contains(&(y - me.pos.y))) {
        // Up onto its end from the bank.
        input.jump = true;
    } else if goal.y < me.pos.y - 60.0
        && let Some((lo, hi)) = map.backdrops.iter().find(|(lo, hi)| me.pos.x > lo.x && me.pos.x < hi.x && me.pos.y > lo.y + 60.0)
        && (b.balked > 0.4 || (goal.x > lo.x - 40.0 && goal.x < hi.x + 40.0))
        && let Some(st) = map.stairs.iter().filter(|st| (st.top.y - me.pos.y).abs() < 30.0 && st.foot.y < me.pos.y - 60.0 && st.top.x > lo.x && st.top.x < hi.x).min_by(|a, c| (a.top.x - me.pos.x).abs().total_cmp(&(c.top.x - me.pos.x).abs()))
    {
        // Down through the house.
        let top = st.top;
        let to = top.x - me.pos.x;
        input.move_x = if to.abs() < 10.0 { 0 } else { to.signum() as i8 };
        input.crouch = input.move_x == 0 && !me.prev_input.crouch;
        input.sprint = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(world: &mut World, id: PlayerId, x: f32) {
        let y = world.map.ground_height(x);
        let s = world.soldier_mut(id).unwrap();
        s.pos = Vec2::new(x, y);
        s.alive = true;
        s.health = 100.0;
        s.grounded = true;
    }

    #[test]
    fn bot_aims_at_visible_enemy_and_fires() {
        let mut world = World::new(7);
        let bot = world.add_player("bot", true);
        let enemy = world.add_player("enemy", false);
        let mut x = 600.0;
        loop {
            place(&mut world, bot, x);
            place(&mut world, enemy, x + 400.0);
            let (b, e) = (world.soldier(bot).unwrap(), world.soldier(enemy).unwrap());
            if world.map.line_of_sight(b.shoulder(), torso(e)) {
                break;
            }
            x += 100.0;
        }

        let mut fired = None;
        for _ in 0..60 {
            think(&mut world);
            world.tick += 1;
            let b = world.soldier(bot).unwrap();
            if b.input.fire {
                fired = Some(b.input);
                break;
            }
        }
        let input = fired.expect("bot did not fire within 1 s");
        let b = world.soldier(bot).unwrap();
        let e = world.soldier(enemy).unwrap();
        let off = (input.aim - b.shoulder()).angle_to(torso(e) - b.shoulder()).abs();
        assert!(off < 0.12, "aim is {off} rad off the enemy");
    }

    #[test]
    fn pinned_bot_ducks_and_holds_its_ground() {
        let mut world = World::new(7);
        let bot = world.add_player("bot", true);
        place(&mut world, bot, 600.0);
        world.soldier_mut(bot).unwrap().pinned = 2.0;
        think(&mut world);
        let input = world.soldier(bot).unwrap().input;
        assert!(input.crouch && input.move_x == 0);
    }

    #[test]
    fn bot_without_enemy_heads_for_the_front() {
        let mut world = World::new(3);
        let bot = world.add_player("bot", true);
        let start = world.bounds.left + 300.0;
        place(&mut world, bot, start);
        for _ in 0..120 {
            think(&mut world);
            crate::movement::step(&mut world);
            world.tick += 1;
        }
        assert!(world.soldier(bot).unwrap().pos.x > start + 200.0);
    }

}

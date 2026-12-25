//! Squads: three to five soldiers of a team who fight together. About twice a second the squad looks at what it
//! knows of the enemy, picks a way to fight and gives every bot in it a job. The bots carry the jobs out in `bots`.
//! A human leads the squad they are in and can give it an order.

use glam::Vec2;

use crate::map::Map;
use crate::{DT, GrenadeKind, PlayerId, Soldier, Team, WeaponKind, World, rules};

pub const SQUAD_MAX: usize = 5;
const PLAN_TICKS: u64 = 24;
/// How far a soldier sees or hears the enemy at all.
pub(crate) const SIGHT_RANGE: f32 = 1700.0;
/// The squad forgets an enemy nobody has seen for this long.
const FORGET_SECONDS: f32 = 10.0;
/// Soldiers farther than this from the middle of the squad run to catch up.
const STRAGGLE: f32 = 850.0;
/// Mates this far ahead of their player, from near to far, turn and wave them on.
const WAVES: std::ops::Range<f32> = 300.0..1500.0;
const SIGNAL_SECONDS: f32 = 1.6;
/// A wounded bot waits this long for a mate who is on the way before it respawns.
const WAIT_FOR_HELP: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OrderKind {
    Follow,
    Hold,
    Attack,
}

impl OrderKind {
    pub const ALL: [OrderKind; 3] = [OrderKind::Follow, OrderKind::Hold, OrderKind::Attack];
}

/// What the squad's leader told it to do, and where.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Order {
    pub kind: OrderKind,
    pub at: Vec2,
}

/// A hand signal, seen by everyone.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Signal {
    #[default]
    None,
    /// An arm waving the others along.
    Come,
    /// A fist up: stop here.
    Halt,
    /// An arm pointing ahead: go there, or enemy there.
    Point,
    /// A flat hand pushing down: get into cover.
    Down,
    /// A thumb up: understood.
    Yes,
}

impl Signal {
    pub const ALL: [Signal; 6] = [Signal::None, Signal::Come, Signal::Halt, Signal::Point, Signal::Down, Signal::Yes];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Mode {
    /// Nobody known near: a loose column toward the goal.
    #[default]
    March,
    /// One half fires from cover, the other half runs to the next cover. Then they swap.
    Bound,
    /// Grenades, then everyone in.
    Assault,
    /// Cover, windows and guns round a place, facing both ways.
    Hold,
    /// Back to cover behind smoke, half by half.
    FallBack,
}

/// An enemy the squad knows about.
#[derive(Clone, Copy, Debug)]
struct Contact {
    id: PlayerId,
    pos: Vec2,
    age: f32,
}

#[derive(Clone, Debug)]
pub struct Squad {
    pub id: u8,
    pub team: Team,
    /// The human in it, else its first living bot.
    pub leader: PlayerId,
    pub members: Vec<PlayerId>,
    pub order: Option<Order>,
    mode: Mode,
    mode_for: f32,
    /// Which half moves in a bound, and for how long it has.
    turn: bool,
    turn_for: f32,
    bounds: u32,
    contacts: Vec<Contact>,
    smoke_wait: f32,
    nade_wait: f32,
    /// Seconds until it may fall back again.
    nerve: f32,
    /// The FOB it took last and how long it still digs in there.
    dig_in: f32,
}

impl Squad {
    pub fn new(id: u8, team: Team, leader: PlayerId, members: Vec<PlayerId>) -> Squad {
        Squad { id, team, leader, members, order: None, mode: Mode::March, mode_for: 0.0, turn: false, turn_for: 0.0, bounds: 0, contacts: Vec::new(), smoke_wait: 6.0, nade_wait: 4.0, nerve: 0.0, dig_in: 0.0 }
    }
}

/// What a bot does until the next plan.
#[derive(Clone, Debug, Default)]
pub(crate) struct Job {
    pub to: Vec2,
    pub run: bool,
    /// Runs only until it sees the enemy or takes fire, then fights from there.
    pub wary: bool,
    /// The spot has a low wall in front: down behind it, up to shoot.
    pub low: bool,
    pub watch: Option<Vec2>,
    /// Keep heads down here, seen or not.
    pub suppress: Option<Vec2>,
    pub toss: Option<(GrenadeKind, Vec2)>,
    /// A fallen mate to reach, and where to drag them before the revive.
    pub help: Option<(PlayerId, Vec2)>,
    /// The FOB gun to man.
    pub man: Option<u8>,
}

/// A place to stand and what it hides from, to the left and to the right.
#[derive(Clone, Copy, Debug)]
struct Spot {
    pos: Vec2,
    /// Hides a crouched soldier, and a standing one shoots over it.
    low: [bool; 2],
    /// Hides a standing soldier.
    tall: [bool; 2],
    /// Under a roof.
    inside: bool,
}

const COLUMN: f32 = 30.0;
/// Columns looked at again each tick, so shot-up cover is noticed within a second or two.
const REFRESH: usize = 6;

/// Every place on the map that gives cover, on the ground and on the floors.
#[derive(Clone, Debug, Default)]
pub struct Cover {
    seed: Option<u64>,
    next: usize,
    columns: Vec<Vec<Spot>>,
}

impl Cover {
    fn update(&mut self, map: &Map) {
        let n = (map.width / COLUMN) as usize;
        if self.seed != Some(map.seed) || self.columns.len() != n {
            self.seed = Some(map.seed);
            self.columns = (0..n).map(|c| spots_at(map, (c as f32 + 0.5) * COLUMN)).collect();
        }
        for _ in 0..REFRESH.min(n) {
            self.next = (self.next + 1) % n;
            self.columns[self.next] = spots_at(map, (self.next as f32 + 0.5) * COLUMN);
        }
    }

    fn between(&self, a: f32, b: f32) -> impl Iterator<Item = &Spot> {
        let col = |x: f32| ((x / COLUMN).max(0.0) as usize).min(self.columns.len());
        self.columns[col(a.min(b))..col(a.max(b))].iter().flatten()
    }
}

fn spots_at(map: &Map, x: f32) -> Vec<Spot> {
    let ground = map.ground_height(x);
    let floors = map.buildings.iter().filter(|b| x > b.backdrop.0.x + 20.0 && x < b.backdrop.1.x - 20.0).flat_map(|b| b.levels[1..=b.storeys as usize].iter().copied());
    let mut spots = Vec::new();
    let walks = map.decks.iter().filter(|d| !d.down && x > d.a && x < d.b).map(|d| d.y);
    for y in std::iter::once(ground).chain(floors).chain(walks) {
        let Some(hit) = map.floor_ray(Vec2::new(x, y + 24.0), Vec2::new(x, y - 24.0)) else { continue };
        let pos = hit.point;
        if hit.normal.y < 0.6 || map.raycast(pos + Vec2::Y * 4.0, pos + Vec2::Y * 50.0).is_some() {
            continue;
        }
        let hits = |side: f32, h: f32, far: f32| map.raycast(pos + Vec2::Y * h, pos + Vec2::new(side * far, h)).is_some();
        let side = |s: f32| {
            let knee = hits(s, 12.0, 46.0) || hits(s, 22.0, 46.0);
            let head = hits(s, 38.0, 70.0);
            (knee && !head, knee && head)
        };
        let (l, r) = (side(-1.0), side(1.0));
        spots.push(Spot { pos, low: [l.0, r.0], tall: [l.1, r.1], inside: map.roofed(pos + Vec2::Y * 20.0) });
    }
    spots
}

/// The order a player gives the squad they lead. None sends it back to its own plans.
pub fn give_order(world: &mut World, id: PlayerId, order: Option<Order>) {
    let Some(at) = world.squads.iter().position(|q| q.leader == id) else { return };
    let Some(s) = world.soldier_mut(id).filter(|s| s.alive && !s.is_bot) else { return };
    let (signal, pos) = match order.map(|o| o.kind) {
        Some(OrderKind::Follow) => (Signal::Come, s.pos),
        Some(OrderKind::Hold) => (Signal::Halt, s.pos),
        Some(OrderKind::Attack) => (Signal::Point, s.pos),
        None => (Signal::Yes, s.pos),
    };
    (s.signal, s.signal_left) = (signal, SIGNAL_SECONDS);
    let order = order.filter(|o| o.at.is_finite()).map(|o| {
        let x = o.at.x.clamp(60.0, world.map.width - 60.0);
        Order { at: Vec2::new(x, o.at.y.clamp(world.map.ground_height(x), world.map.ground_height(x) + 1200.0)), ..o }
    });
    let squad = &mut world.squads[at];
    (squad.order, squad.mode_for, squad.dig_in) = (order, 0.0, 0.0);
    // The nearest two show that they got it.
    let members = squad.members.clone();
    let mut near: Vec<&mut Soldier> = world.soldiers.iter_mut().filter(|m| m.is_bot && m.alive && members.contains(&m.id)).collect();
    near.sort_by(|a, b| a.pos.distance(pos).total_cmp(&b.pos.distance(pos)));
    for (k, m) in near.into_iter().take(2).enumerate() {
        (m.signal, m.signal_left) = (Signal::Yes, SIGNAL_SECONDS + 0.3 * k as f32);
    }
}

/// The squad of a soldier.
pub fn squad_of(world: &World, id: PlayerId) -> Option<&Squad> {
    world.squads.iter().find(|q| q.members.contains(&id))
}

/// Splits each team into squads of three to five. Players come first, one to a squad while there are enough of them.
fn muster(world: &mut World) {
    for team in [Team::Red, Team::Blue] {
        let mut ids: Vec<(bool, PlayerId)> = world.soldiers.iter().filter(|s| s.team == team).map(|s| (s.is_bot, s.id)).collect();
        ids.sort_unstable();
        let n = ids.len().div_ceil(SQUAD_MAX);
        let mut members = vec![Vec::new(); n];
        for (k, &(_, id)) in ids.iter().enumerate() {
            members[k % n].push(id);
        }
        let same = world.squads.iter().filter(|q| q.team == team).map(|q| &q.members).eq(members.iter());
        if !same {
            let old: Vec<Squad> = world.squads.extract_if(.., |q| q.team == team).collect();
            for (k, m) in members.into_iter().enumerate() {
                let mut q = Squad::new(k as u8, team, m[0], m);
                q.order = old.iter().find(|o| o.leader == q.leader).and_then(|o| o.order);
                world.squads.push(q);
            }
        }
    }
    let World { squads, soldiers, .. } = world;
    for q in squads {
        // The human leads also while down. A fallen bot hands over to the next one.
        let who = |id: &PlayerId| soldiers.iter().find(|s| s.id == *id);
        q.leader = q.members.iter().copied().find(|id| who(id).is_some_and(|s| !s.is_bot)).or_else(|| q.members.iter().copied().find(|id| who(id).is_some_and(|s| s.alive))).unwrap_or(q.members[0]);
    }
}

/// Called every tick before the bots think.
pub(crate) fn update(world: &mut World) {
    for s in &mut world.soldiers {
        s.signal_left = (s.signal_left - DT).max(0.0);
        if s.signal_left == 0.0 || !s.alive {
            s.signal = Signal::None;
        }
    }
    if world.squads.iter().map(|q| q.members.len()).sum::<usize>() != world.soldiers.len() || world.tick.is_multiple_of(PLAN_TICKS) {
        muster(world);
    }
    if !world.soldiers.iter().any(|s| s.is_bot) {
        return;
    }
    if world.cover.seed != Some(world.map.seed) {
        for q in &mut world.squads {
            *q = Squad::new(q.id, q.team, q.leader, std::mem::take(&mut q.members));
        }
    }
    let World { cover, map, .. } = world;
    cover.update(map);
    for k in 0..world.squads.len() {
        if (world.tick + k as u64 * 11).is_multiple_of(PLAN_TICKS) {
            let mut q = world.squads[k].clone();
            plan(world, &mut q);
            world.squads[k] = q;
        }
    }
}

fn chest(s: &Soldier) -> Vec2 {
    s.pos + Vec2::Y * (s.height() * 0.6)
}

/// What the squad's own eyes and ears tell it now.
fn look(world: &World, q: &mut Squad, crew: &[&Soldier]) -> bool {
    let quiet = q.contacts.iter().all(|c| c.age > 5.0);
    for c in &mut q.contacts {
        c.age += PLAN_TICKS as f32 * DT;
    }
    for e in world.soldiers.iter().filter(|e| e.alive && e.team != q.team) {
        let seen = crew.iter().any(|m| {
            let d = m.pos.distance(e.pos);
            let ahead = (e.pos.x - m.pos.x) * m.facing > 0.0 || d < 220.0;
            let loud = e.input.fire && d < 1300.0;
            m.flashed < 0.5 && ((ahead && d < SIGHT_RANGE && world.map.line_of_sight(m.head_center(), chest(e)) && !crate::grenades::smoke_blocks(&world.smokes, m.head_center(), chest(e))) || loud)
        });
        if seen {
            q.contacts.retain(|c| c.id != e.id);
            q.contacts.push(Contact { id: e.id, pos: e.pos, age: 0.0 });
        }
    }
    q.contacts.retain(|c| c.age < FORGET_SECONDS && world.soldier(c.id).is_some_and(|e| e.alive));
    quiet && q.contacts.iter().any(|c| c.age == 0.0)
}

/// Where the squad heads with no order: the nearest FOB its team does not hold, else the nearest one.
fn objective(world: &World, q: &Squad, from: f32) -> usize {
    let dist = |k: &usize| (world.map.fobs[*k].x - from).abs() as u32;
    (0..rules::FOBS).filter(|&k| rules::owner(world, k) != Some(q.team)).min_by_key(dist).or_else(|| (0..rules::FOBS).min_by_key(dist)).unwrap()
}

/// The best place for one soldier between two points, away from the places others already took.
fn best_spot(world: &World, a: f32, b: f32, taken: &[Vec2], score: impl Fn(&Spot) -> f32) -> Option<Spot> {
    let free = |s: &&Spot| taken.iter().all(|t| (t.x - s.pos.x).abs() > 42.0 || (t.y - s.pos.y).abs() > 60.0);
    world.cover.between(a, b).filter(free).filter(|s| crate::works::safe(world, s.pos)).map(|s| (score(s), s)).filter(|(v, _)| *v > 0.0).max_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, s)| *s)
}

/// How well a spot hides from something to one side.
fn hides(s: &Spot, side: f32) -> f32 {
    let k = (side > 0.0) as usize;
    if s.low[k] { 1.0 } else if s.tall[k] { 0.35 } else { 0.0 }
}

fn plan(world: &mut World, q: &mut Squad) {
    let step = PLAN_TICKS as f32 * DT;
    for t in [&mut q.smoke_wait, &mut q.nade_wait, &mut q.nerve, &mut q.dig_in, &mut q.turn_for] {
        *t = (*t - step).max(0.0);
    }
    q.mode_for += step;
    let w = &*world;
    let map = &w.map;
    let crew: Vec<&Soldier> = q.members.iter().filter_map(|&id| w.soldier(id)).filter(|s| s.alive).collect();
    if crew.is_empty() {
        (q.contacts, q.mode) = (Vec::new(), Mode::March);
        return;
    }
    let fresh = look(w, q, &crew);
    let human = crew.iter().find(|s| !s.is_bot).copied();
    let order = q.order.filter(|o| o.kind != OrderKind::Follow || human.is_some());
    let follow = order.is_some_and(|o| o.kind == OrderKind::Follow);
    let sent = order.filter(|_| !follow).map(|o| o.at);
    // The squad gathers round the pair farthest forward, or nearest to where it was sent. Who comes back from the
    // base runs up to them.
    let ahead = |s: &Soldier| sent.map_or(s.pos.x * home_side(w, q.team), |at| -(s.pos.x - at.x).abs());
    let paired = |s: &Soldier| crew.iter().any(|m| m.is_bot && m.id != s.id && (m.pos.x - s.pos.x).abs() < STRAGGLE);
    let front = crew.iter().filter(|s| s.is_bot).max_by(|a, b| (paired(a), ahead(a)).partial_cmp(&(paired(b), ahead(b))).unwrap());
    // It never waits for its player without the order to: the enemy would take every FOB.
    let heart = human.filter(|_| follow).or(front.copied()).or(human).unwrap().pos;
    let near: Vec<&Soldier> = crew.iter().copied().filter(|s| (s.pos.x - heart.x).abs() < STRAGGLE).collect();
    let middle = near.iter().map(|s| s.pos.x).sum::<f32>() / near.len() as f32;

    let fob = objective(w, q, heart.x);
    let goal = match order {
        Some(o) if o.kind == OrderKind::Follow => heart,
        Some(o) => o.at,
        None => map.fobs[fob],
    };
    let threats: Vec<Contact> = q.contacts.iter().copied().filter(|c| (c.pos.x - middle).abs() < SIGHT_RANGE).collect();
    let threat = threats.iter().min_by(|a, b| ((a.pos.x - middle).abs() + a.age * 60.0).total_cmp(&((b.pos.x - middle).abs() + b.age * 60.0))).copied();
    let known = threats.iter().filter(|c| c.age < 6.0).count();
    let at_goal = (middle - goal.x).abs() < rules::FOB_REACH * 0.75;

    // How to fight.
    let strength: f32 = near.iter().map(|s| 0.4 + 0.6 * s.health / crate::MAX_HEALTH).sum();
    let mode = match (threat, order.map(|o| o.kind)) {
        (_, Some(OrderKind::Hold)) => Mode::Hold,
        (None, _) if follow => Mode::March,
        (None, None) if at_goal && (rules::owner(w, fob) != Some(q.team) || q.dig_in > 0.0) => Mode::Hold,
        (None, Some(OrderKind::Attack)) if at_goal => Mode::Hold,
        (None, _) => Mode::March,
        (Some(t), kind) => {
            let gap = (t.pos.x - middle).abs();
            if q.mode == Mode::FallBack && q.mode_for < 6.0 {
                Mode::FallBack
            } else if kind.is_none() && known as f32 > strength * 2.0 && q.nerve == 0.0 && gap < 1100.0 {
                Mode::FallBack
            } else if q.mode == Mode::Assault && q.mode_for < 7.0 {
                Mode::Assault
            } else if !follow && gap < 1100.0 && strength >= known as f32 * 0.8 && (q.bounds >= 2 || known <= 1 || gap < 560.0) {
                Mode::Assault
            } else if kind.is_none() && at_goal && q.mode_for < 14.0 && q.mode == Mode::Hold {
                Mode::Hold
            } else {
                Mode::Bound
            }
        }
    };
    let changed = mode != q.mode;
    if changed {
        if q.mode == Mode::FallBack {
            q.nerve = 25.0;
        }
        (q.mode, q.mode_for, q.turn_for) = (mode, 0.0, 0.0);
        if mode == Mode::Bound || mode == Mode::March {
            q.bounds = 0;
        }
        if mode == Mode::Hold {
            q.dig_in = 1.5;
        }
    }
    if order.is_some_and(|o| o.kind == OrderKind::Attack) && mode == Mode::Hold && threat.is_none() && q.mode_for > 9.0 {
        q.order = None;
    }

    let way = threat.map_or((goal.x - middle).signum(), |t| (t.pos.x - middle).signum());
    let mut signals: Vec<(PlayerId, Signal)> = Vec::new();
    let caller = near.iter().find(|s| s.is_bot).map(|s| s.id);
    if let Some(id) = caller {
        let signal = match mode {
            _ if fresh => Signal::Point,
            _ if !changed => Signal::None,
            Mode::March | Mode::FallBack => Signal::Come,
            Mode::Hold => Signal::Halt,
            Mode::Bound => Signal::Down,
            Mode::Assault => Signal::Point,
        };
        if signal != Signal::None {
            signals.push((id, signal));
        }
    }

    // The two halves of the squad. In a bound one of them moves.
    let bots: Vec<&Soldier> = near.iter().copied().filter(|s| s.is_bot).collect();
    if matches!(mode, Mode::Bound | Mode::FallBack) {
        let arrived = bots.iter().enumerate().filter(|(k, _)| (k % 2 == 0) == q.turn).all(|(_, s)| w.bot_brains.get(&s.id).is_some_and(|b| (b.job.to.x - s.pos.x).abs() < 40.0));
        if q.turn_for == 0.0 || (arrived && q.turn_for < 3.6) {
            q.turn = !q.turn;
            q.turn_for = if mode == Mode::Bound { 3.8 } else { 2.8 };
            q.bounds += 1;
            if q.bounds > 1 && let Some((_, s)) = bots.iter().enumerate().find(|(k, _)| (k % 2 == 0) != q.turn) {
                signals.push((s.id, Signal::Point));
            }
        }
    }

    let mut taken: Vec<Vec2> = human.map(|h| h.pos).into_iter().collect();
    let mut jobs: Vec<(PlayerId, Job)> = Vec::new();
    let mut patients: Vec<PlayerId> = Vec::new();
    let mut smoke_out = false;
    let mut nade_out = false;
    for (k, s) in crew.iter().copied().filter(|s| s.is_bot).enumerate() {
        let old = w.bot_brains.get(&s.id);
        let mine = old.map(|b| b.job.clone()).unwrap_or_default();
        let straggler = !near.iter().any(|n| n.id == s.id);
        let eye = |p: Vec2| p + Vec2::Y * 36.0;
        let floor = |x: f32| Vec2::new(x, map.ground_height(x));
        let mut job = Job { to: goal, watch: threat.map(|t| t.pos + Vec2::Y * 28.0), ..Job::default() };

        // A fallen mate close by comes first, if the enemy is not right on top of them.
        let safe = |p: Vec2| threats.iter().all(|c| c.age > 4.0 || (c.pos.x - p.x).abs() > 330.0);
        let fallen = q.members.iter().filter(|id| !patients.contains(id)).filter_map(|&id| w.soldier(id)).filter(|d| !d.alive && !d.new_joiner && (d.revive > 0.0 || d.respawn_in > 1.0) && safe(d.pos) && (d.pos.x - s.pos.x).abs() < 620.0 && (d.pos.y - s.pos.y).abs() < 70.0);
        let already = mine.help.map(|h| h.0);
        if (mode != Mode::Assault || already.is_some())
            && let Some(d) = fallen.min_by(|a, b| (Some(a.id) != already, (a.pos.x - s.pos.x).abs() as i32).cmp(&(Some(b.id) != already, (b.pos.x - s.pos.x).abs() as i32)))
        {
            patients.push(d.id);
            // With the enemy about, behind something first.
            let open = threat.filter(|t| map.line_of_sight(eye(d.pos), t.pos + Vec2::Y * 30.0));
            let shelter = open.and_then(|t| {
                let side = (t.pos.x - d.pos.x).signum();
                best_spot(w, d.pos.x - 230.0, d.pos.x + 230.0, &[], |c| if (c.pos.y - d.pos.y).abs() > 40.0 { 0.0 } else { hides(c, side) - (c.pos.x - d.pos.x).abs() / 400.0 })
            });
            let at = mine.help.filter(|h| h.0 == d.id).map(|h| h.1).unwrap_or(shelter.map_or(d.pos, |c| c.pos));
            job = Job { to: d.pos, run: true, help: Some((d.id, at)), ..job };
            if already.is_none() {
                signals.push((s.id, Signal::Yes));
            }
            jobs.push((s.id, job));
            continue;
        }
        if straggler {
            job.to = if (heart.x - s.pos.x).abs() < 420.0 { heart } else { floor(heart.x) };
            (job.run, job.wary, job.watch) = (true, true, None);
            jobs.push((s.id, job));
            continue;
        }

        let half = (k % 2 == 0) == q.turn;
        let face = |x: f32| threat.map_or(way, |t| (t.pos.x - x).signum());
        let sees = |c: &Spot| threat.is_some_and(|t| map.line_of_sight(eye(c.pos), t.pos + Vec2::Y * 30.0));
        // Upstairs only where the bots can get to: their floor, or one with a way up from it.
        let reach = |c: &Spot| {
            let up = c.pos.y - s.pos.y;
            up.abs() < 70.0 || c.pos.y <= map.ground_height(c.pos.x) + 6.0 || map.stairs.iter().any(|st| (st.top.y - c.pos.y).abs() < 20.0 && (st.top.x - c.pos.x).abs() < 420.0)
        };
        match mode {
            Mode::March => {
                // A loose column with one man out in front. In front of a player nobody pushes ahead.
                let first = bots.iter().map(|b| b.pos.x * way).fold(f32::MIN, f32::max) * way;
                if follow {
                    let side = [-75.0, 85.0, -150.0, 165.0, -230.0][k % 5];
                    job.to = heart + Vec2::X * side;
                    job.run = (job.to.x - s.pos.x).abs() > 240.0;
                } else if k == 0 {
                    let last = bots.iter().map(|b| (b.pos.x - s.pos.x).abs()).fold(0.0, f32::max);
                    job.to = if last > 650.0 && (goal.x - s.pos.x).abs() > 300.0 && mine.to.distance(goal) < 1.0 && (w.tick / PLAN_TICKS) % 8 < 2 { s.pos } else { goal };
                } else {
                    // The place in the column moves on until the next plan.
                    let slot = first + way * (150.0 - 95.0 * k as f32);
                    job.to = if (goal.x - slot) * way < 100.0 { floor(goal.x + (k as f32 - 2.0) * 90.0) } else { floor(slot) };
                    job.run = (slot - s.pos.x) * way > 350.0;
                }
                // Far behind the front they jog the whole way.
                job.run |= !follow && (goal.x - s.pos.x).abs() > 500.0;
                job.wary = true;
                if human.is_some_and(|h| WAVES.contains(&((s.pos.x - h.pos.x) * way))) && order.is_none() && k < 2 && (w.tick / PLAN_TICKS + s.id as u64 * 5).is_multiple_of(14) {
                    signals.push((s.id, Signal::Come));
                }
                // The last one keeps an eye on the road behind.
                job.watch = (k > 1 && k + 1 == bots.len()).then(|| s.pos + Vec2::new(-way * 600.0, 30.0));
            }
            Mode::Bound => {
                let t = threat.unwrap();
                let gap = (t.pos.x - s.pos.x).abs();
                let base = if follow { heart.x } else { s.pos.x };
                if half && !follow {
                    // Every other bound the runners go up where they can shoot down, round the side of the enemy's cover.
                    let flank = q.bounds % 3 == 2;
                    let far = (gap - 260.0).clamp(80.0, 520.0);
                    let spot = best_spot(w, base + way * 60.0, base + way * far, &taken, |c| {
                        let high = ((c.pos.y - t.pos.y) / 200.0).clamp(0.0, 1.2);
                        if !reach(c) { 0.0 } else { 0.25 + hides(c, face(c.pos.x)) + (c.pos.x - base).abs() / 900.0 + 0.3 * sees(c) as u8 as f32 + high * if flank { 1.4 } else { 0.2 } }
                    });
                    let keep = (mine.run && q.turn_for < 3.3 && (mine.to.x - s.pos.x).abs() < 560.0).then_some(mine.to);
                    job.to = keep.unwrap_or(spot.map_or(floor(base + way * far), |c| c.pos));
                    job.low = spot.is_some_and(|c| hides(&c, face(c.pos.x)) == 1.0);
                    job.run = true;
                    // Smoke between the runners and the guns before they cross open ground.
                    let bare = hides_on_the_way(w, s.pos.x, job.to.x) == 0 && gap > 420.0;
                    if bare && q.smoke_wait == 0.0 && !smoke_out && s.grenades[GrenadeKind::Smoke as usize] > 0 && known > 0 {
                        smoke_out = true;
                        job.toss = Some((GrenadeKind::Smoke, s.pos + Vec2::new(way * (gap * 0.4).min(420.0), 20.0)));
                    }
                } else {
                    let settled = (mine.to.x - s.pos.x).abs() < 30.0 && mine.low && !follow;
                    let spot = if settled { None } else {
                        best_spot(w, base - 190.0, base + 190.0, &taken, |c| if !reach(c) { 0.0 } else { 0.1 + hides(c, face(c.pos.x)) + 0.5 * sees(c) as u8 as f32 - (c.pos.x - s.pos.x).abs() / 420.0 })
                    };
                    job.to = if settled { mine.to } else { spot.map_or(s.pos, |c| c.pos) };
                    job.low = settled || spot.is_some_and(|c| hides(&c, face(c.pos.x)) == 1.0);
                    job.run = (job.to.x - s.pos.x).abs() > 120.0;
                    job.suppress = (t.age < 7.0).then_some(t.pos + Vec2::Y * 34.0);
                }
            }
            Mode::Assault => {
                let t = threat.unwrap();
                let gap = (t.pos.x - s.pos.x).abs();
                // Some go past, so the enemy gets it from both sides.
                let beyond = [-30.0, 150.0, 40.0, 240.0, -90.0][k % 5];
                job.to = t.pos + Vec2::X * way * beyond;
                job.run = gap > 560.0;
                let kind = if s.id % 2 == 0 { GrenadeKind::Flash } else { GrenadeKind::Frag };
                let kind = if s.grenades[kind as usize] > 0 { kind } else { GrenadeKind::Frag };
                if q.nade_wait == 0.0 && !nade_out && (170.0..720.0).contains(&gap) && t.age < 3.0 && s.grenades[kind as usize] > 0 {
                    nade_out = true;
                    job.toss = Some((kind, t.pos + Vec2::Y * 8.0));
                }
                if k % 3 == 2 && gap > 260.0 {
                    job.suppress = Some(t.pos + Vec2::Y * 34.0);
                    job.run = false;
                }
            }
            Mode::Hold => {
                // While the others take a FOB, two men go on ahead and meet what comes.
                if order.is_none() && threat.is_none() && k >= 3 && near.len() > 3 {
                    job.to = floor(goal.x + home_side(w, q.team) * (560.0 + 110.0 * (k - 3) as f32));
                    job.run = (job.to.x - s.pos.x).abs() > 150.0;
                    jobs.push((s.id, job));
                    continue;
                }
                // Two thirds look where the enemy comes from, the rest watch the back door.
                let front = threat.map_or_else(|| home_side(w, q.team), |t| (t.pos.x - goal.x).signum());
                let side = if k % 3 == 2 && threat.is_none() { -front } else { front };
                let gun = w.emplacements.iter().enumerate().filter(|(_, e)| {
                    let near = if e.car.is_some() { (e.pos(map) - goal).abs().cmplt(Vec2::new(700.0, 400.0)).all() && w.train.is_some_and(|t| t.leaves_in().is_none_or(|s| s > 7.0)) } else { (e.x - goal.x).abs() < 480.0 } && (e.gun.is_some() || s.mount.as_ref().is_some_and(|m| w.emplacements[m.at as usize].x == e.x));
                    let range = threat.map(|t| (t.pos.x - e.x).abs());
                    near && match e.kind {
                        WeaponKind::Minigun => k == 0 && range.is_none_or(|r| r < 1500.0),
                        _ => k == 1 && threat.is_some_and(|t| t.age < 5.0) && range.is_some_and(|r| (650.0..2600.0).contains(&r)),
                    }
                });
                // The gun on the train is worth the climb while the train stands there.
                let gun = gun.min_by(|a, b| (a.1.car.is_none(), a.1.pos(map).distance(s.pos)).partial_cmp(&(b.1.car.is_none(), b.1.pos(map).distance(s.pos))).unwrap());
                if let Some((at, e)) = gun {
                    (job.man, job.to) = (Some(at as u8), e.pos(map));
                } else {
                    // A new place now and then: a post nobody ever leaves is easy to find.
                    let stay = 7.0 + (s.id % 5) as f32 * 1.7;
                    let settled = !changed && (mine.to.x - goal.x).abs() < 420.0 && mine.man.is_none() && mine.help.is_none() && old.is_some_and(|b| b.in_place < stay);
                    let phase = (w.tick / 60 + s.id as u64 * 7) as f32;
                    let spot = if settled { None } else {
                        best_spot(w, goal.x - 400.0, goal.x + 400.0, &taken, |c| {
                            let window = c.inside && c.low[(side > 0.0) as usize];
                            let fancy = ((c.pos.x * 0.37 + phase * 1.3).sin() + 1.0) * 0.35;
                            if !reach(c) { 0.0 } else { 0.15 + hides(c, side) + 0.5 * window as u8 as f32 + 0.5 * sees(c) as u8 as f32 + fancy - (c.pos.x - goal.x).abs() / 1300.0 - (c.pos.y - goal.y).abs() / 1500.0 }
                        })
                    };
                    job.to = if settled { mine.to } else { spot.map_or(floor(goal.x + (k as f32 - 2.0) * 80.0), |c| c.pos) };
                    job.low = if settled { mine.low } else { spot.is_some_and(|c| hides(&c, side) == 1.0) };
                    job.run = (job.to.x - s.pos.x).abs() > 200.0;
                }
                job.watch = job.watch.or(Some(job.to + Vec2::new(side * 700.0, 30.0)));
                job.suppress = threat.filter(|t| t.age < 5.0 && k % 2 == 0).map(|t| t.pos + Vec2::Y * 34.0);
            }
            Mode::FallBack => {
                let t = threat.map_or(middle + way * 600.0, |t| t.pos.x);
                let back = -way;
                if half {
                    let spot = best_spot(w, s.pos.x + back * 220.0, s.pos.x + back * 620.0, &taken, |c| if !reach(c) { 0.0 } else { 0.2 + hides(c, (t - c.pos.x).signum()) + (c.pos.x - s.pos.x).abs() / 1200.0 });
                    let keep = (mine.run && q.turn_for < 2.3).then_some(mine.to);
                    job.to = keep.unwrap_or(spot.map_or(floor(s.pos.x + back * 400.0), |c| c.pos));
                    job.low = spot.is_some_and(|c| hides(&c, way) == 1.0);
                    job.run = true;
                } else {
                    job.to = s.pos;
                    job.low = mine.low;
                    job.suppress = threat.map(|t| t.pos + Vec2::Y * 34.0);
                    if q.smoke_wait < 10.0 && !smoke_out && s.grenades[GrenadeKind::Smoke as usize] > 0 {
                        smoke_out = true;
                        job.toss = Some((GrenadeKind::Smoke, s.pos + Vec2::new(way * 190.0, 10.0)));
                    }
                }
            }
        }
        taken.push(job.to);
        jobs.push((s.id, job));
    }
    if smoke_out {
        q.smoke_wait = 22.0;
    }
    if nade_out {
        q.nade_wait = 5.0;
    }
    for (id, mut job) in jobs {
        job.to = crate::works::dry(world, job.to);
        world.bot_brains.entry(id).or_default().set_job(job);
    }
    for id in patients {
        if let Some(d) = world.soldier_mut(id).filter(|d| d.is_bot && d.waited < WAIT_FOR_HELP) {
            d.waited += step;
            d.respawn_in = d.respawn_in.max(1.5);
        }
    }
    for (id, signal) in signals {
        if let Some(s) = world.soldier_mut(id).filter(|s| s.signal == Signal::None) {
            (s.signal, s.signal_left) = (signal, SIGNAL_SECONDS);
        }
    }
}

/// The side the other team starts on.
fn home_side(world: &World, team: Team) -> f32 {
    if team == world.attackers { 1.0 } else { -1.0 }
}

/// How many covered columns lie between two points.
fn hides_on_the_way(world: &World, a: f32, b: f32) -> usize {
    let side = (b - a).signum();
    let (a, b) = (a + side * 50.0, b - side * 50.0);
    if (b - a) * side < 120.0 { return 1 }
    world.cover.between(a, b).filter(|c| hides(c, side) > 0.0).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_squad_goes_where_its_player_sends_it() {
        let mut world = World::new(7);
        let me = world.add_player("me", false);
        for _ in 0..9 {
            world.add_player("bot", true);
        }
        world.freeze_left = 0.0;
        world.step();
        // Inland from the base, long before the enemy can be there.
        let at = Vec2::new(world.soldier(me).unwrap().pos.x + 2200.0 * home_side(&world, world.soldier(me).unwrap().team), 0.0);
        give_order(&mut world, me, Some(Order { kind: OrderKind::Hold, at }));
        assert_eq!(squad_of(&world, me).unwrap().order.unwrap().kind, OrderKind::Hold);
        for _ in 0..60 * 20 {
            world.step();
        }
        let squad = squad_of(&world, me).unwrap().clone();
        let bots: Vec<PlayerId> = squad.members.iter().copied().filter(|&id| id != me).collect();
        let there = bots.iter().filter(|&&id| (world.soldier(id).unwrap().pos.x - at.x).abs() < 520.0).count();
        assert!(there >= 3, "{there} of 4 bots hold the place");
        let bot = bots[0];
        give_order(&mut world, bot, None);
        assert!(squad_of(&world, me).unwrap().order.is_some(), "only the leader gives orders");
    }
}

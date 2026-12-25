//! Wire protocol between client and server: messages and their compact binary form.

use std::f32::consts::TAU;

use crate::{Bounds, Cause, map::TerrainHit, Bullet, Event, Grenade, GrenadeKind, HitZone, Input, Mods, PlayerId, Smoke, Team, Vec2, WeaponKind, World};

pub const MAX_SOLDIERS: usize = 64;
pub const MAX_BULLETS: usize = 512;
pub const MAX_GRENADES: usize = 128;
pub const MAX_SMOKES: usize = 32;
use crate::artillery::{Spectator, Strike};
use crate::climb::{Climb, ClimbKind};
use crate::drops::{DroppedGun, MAX_DROPS};
use crate::squads::{self, Order, OrderKind, Signal, Squad};
pub const MAX_STRIKES: usize = 16;
/// Ground columns of the widest map.
const MAX_WATER: usize = 2048;
/// Snapshots on ticks that divide by this carry the water. Clients run the same water in between.
pub const WATER_EVERY: u64 = 30;
pub const MAX_EVENTS: usize = 256;
pub const MAX_HITS: usize = 256;
pub const MAX_NAME_CHARS: usize = 16;
pub const MAX_INPUTS: usize = 8;

const POS_SCALE: f32 = 8.0;
const VEL_SCALE: f32 = 4.0;
const DAMAGE_SCALE: f32 = 8.0;
const RECOIL_SCALE: f32 = 256.0;
/// Durations go as whole ticks.
const TIME_SCALE: f32 = 60.0;

/// Goes up whenever the wire format changes. The server turns away clients with another one.
pub const PROTOCOL: u16 = 25;

#[derive(Clone, Debug, PartialEq)]
pub enum ClientMsg {
    Join { name: String, protocol: u16 },
    /// The newest inputs, oldest first. Several per packet so one lost packet loses no input.
    Inputs { first_tick: u32, inputs: Vec<Input> },
    Buy { item: u16 },
    BuyWeapon { weapon: WeaponKind },
    /// The parts the player wants on this gun, kept on their device. Sent after joining and on each change.
    Fit { weapon: WeaponKind, mods: Mods },
    Ping { t: u32 },
    /// `slot` is the `shop::Slot` index, `style` the style number in that slot.
    Equip { slot: u8, style: u8 },
    /// Joins as a spectator, with no soldier.
    Spectate { name: String, protocol: u16 },
    /// A spectator calls artillery on this x.
    Strike { x: f32 },
    /// A round winner picks the team flag.
    Banner(crate::rules::Banner),
    /// The player's rank, kept on their device. Sent after joining and on each rank up.
    Rank { rank: u16 },
    /// A squad leader's order. None lets the squad go its own way.
    Order(Option<Order>),
}

#[derive(Clone, Debug)]
pub enum ServerMsg {
    Welcome { your_id: PlayerId, seed: u64, tick: u32 },
    Snapshot(Snapshot),
    Events { tick: u32, events: Vec<Event> },
    PlayerList(Vec<PlayerInfo>),
    Pong { t: u32 },
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub tick: u32,
    pub last_input_tick_for_you: u32,
    /// A new round brings a new map. Clients rebuild theirs when this changes.
    pub map_seed: u64,
    /// Terrain hits from this index on. The server sends each hit to each client once.
    pub hits_from: u32,
    pub hits: Vec<TerrainHit>,
    pub bounds: Bounds,
    pub score: [u32; 2],
    pub attackers: Team,
    pub freeze_left: f32,
    pub round_left: f32,
    pub round_points: [f32; 2],
    pub round_over_in: f32,
    pub territory: [f32; crate::rules::FOBS],
    pub soldiers: Vec<SoldierState>,
    pub bullets: Vec<BulletState>,
    pub grenades: Vec<GrenadeState>,
    pub smokes: Vec<Smoke>,
    pub drops: Vec<DroppedGun>,
    pub strikes: Vec<Strike>,
    /// Only the spectator of the player who gets this snapshot, if they spectate.
    pub spectators: Vec<Spectator>,
    /// Water depth per ground column in half units, or empty when this snapshot does not carry it.
    pub water: Vec<u8>,
    /// The team flags and who may pick one now. Sent with the water.
    pub banners: Option<BannerState>,
    /// The order the squad of the player who gets this snapshot is under.
    pub order: Option<Order>,
    pub train: Option<crate::train::Train>,
    pub dam: Option<crate::dam::Dam>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BannerState {
    pub banners: [crate::rules::Banner; 2],
    pub maker: Option<PlayerId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SoldierState {
    pub id: PlayerId,
    pub team: Team,
    pub pos: Vec2,
    pub vel: Vec2,
    pub aim_angle: f32,
    pub facing: f32,
    pub alive: bool,
    pub grounded: bool,
    pub crouching: bool,
    pub prone: bool,
    pub roll_left: f32,
    pub coyote_left: f32,
    pub jump_buffer: f32,
    pub on_stairs: bool,
    pub climb: Option<Climb>,
    pub on_ladder: bool,
    pub slide_left: f32,
    pub settle: f32,
    pub swing_left: f32,
    pub stagger: f32,
    pub is_bot: bool,
    pub health: f32,
    pub weapon: WeaponKind,
    pub mods: Mods,
    pub ammo: u16,
    pub reload_left: f32,
    /// Primary gun heat, 0..1.
    pub heat: f32,
    pub overheated: bool,
    pub using_secondary: bool,
    pub secondary: WeaponKind,
    pub secondary_mods: Mods,
    pub secondary_ammo: u16,
    pub spare: u16,
    pub secondary_spare: u16,
    /// Revive progress of a dead soldier, 0..1.
    pub revive: f32,
    /// Seconds until a dead soldier may respawn.
    pub respawn_in: f32,
    /// What a dead soldier will spawn with. Not sent for the living.
    pub kit: Option<crate::Kit>,
    pub secondary_reload_left: f32,
    pub grenades: [u8; 3],
    /// The FOB gun this soldier mans. The weapon fields then describe that gun.
    pub mount: Option<u8>,
    pub aiming: bool,
    pub holding: Option<GrenadeKind>,
    pub flashed: f32,
    pub recoil: f32,
    pub limp: f32,
    /// Only set for the soldier of the player who gets this snapshot.
    pub spree: Option<u32>,
    /// The number of its squad in the team, and whether it leads it.
    pub squad: u8,
    pub leads: bool,
    pub signal: Signal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BulletState {
    pub id: u32,
    pub kind: WeaponKind,
    pub pos: Vec2,
    pub vel: Vec2,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GrenadeState {
    pub id: u32,
    pub pos: Vec2,
    pub vel: Vec2,
    pub fuse: f32,
    pub weapon: Option<WeaponKind>,
    pub kind: GrenadeKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerInfo {
    pub id: PlayerId,
    pub name: String,
    pub team: Team,
    pub kills: u32,
    pub deaths: u32,
    pub score: u32,
    pub is_bot: bool,
    pub rank: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError;

type Res<T> = Result<T, DecodeError>;

pub fn make_snapshot(world: &World, you: PlayerId, last_input_tick_for_you: u32, hits_from: usize) -> Snapshot {
    fn gun(s: &crate::Soldier) -> &crate::WeaponState {
        s.mount.as_ref().map_or(&s.weapon, |m| &m.gun)
    }
    Snapshot {
        tick: world.tick as u32,
        last_input_tick_for_you,
        map_seed: world.map.seed,
        hits_from: hits_from as u32,
        hits: world.map.hits.iter().skip(hits_from).take(MAX_HITS).copied().collect(),
        bounds: world.bounds,
        score: world.score,
        attackers: world.attackers,
        freeze_left: world.freeze_left,
        round_left: world.round_left,
        round_points: world.round_points,
        round_over_in: world.round_over_in,
        territory: world.territory,
        soldiers: world
            .soldiers
            .iter()
            .map(|s| SoldierState {
                id: s.id,
                team: s.team,
                pos: s.pos,
                vel: s.vel,
                aim_angle: s.aim_angle,
                facing: s.facing,
                alive: s.alive,
                grounded: s.grounded,
                crouching: s.crouching,
                prone: s.prone,
                roll_left: s.roll_left,
                coyote_left: s.coyote_left,
                jump_buffer: s.jump_buffer,
                on_stairs: s.on_stairs,
                climb: s.climb,
                on_ladder: s.on_ladder,
                slide_left: s.slide_left,
                settle: s.settle,
                swing_left: s.swing_left,
                stagger: s.stagger,
                is_bot: s.is_bot,
                health: s.health,
                weapon: gun(s).kind,
                mods: gun(s).mods,
                secondary_mods: s.secondary.mods,
                ammo: gun(s).ammo,
                reload_left: gun(s).reload_left,
                heat: gun(s).heat,
                overheated: gun(s).overheated,
                using_secondary: s.using_secondary && s.mount.is_none(),
                mount: s.mount.as_ref().map(|m| m.at),
                aiming: s.aiming,
                secondary: s.secondary.kind,
                revive: s.revive,
                respawn_in: s.respawn_in,
                kit: (!s.alive).then_some(s.kit),
                secondary_ammo: s.secondary.ammo,
                spare: gun(s).spare,
                secondary_spare: s.secondary.spare,
                secondary_reload_left: s.secondary.reload_left,
                grenades: s.grenades,
                holding: s.holding,
                flashed: s.flashed,
                recoil: s.recoil,
                limp: s.limp,
                spree: (s.id == you).then_some(s.spree),
                squad: squads::squad_of(world, s.id).map_or(0, |q| q.id.min(15)),
                leads: world.squads.iter().any(|q| q.leader == s.id),
                signal: s.signal,
            })
            .collect(),
        bullets: world.bullets.iter().map(|b| BulletState { id: b.id, kind: b.kind, pos: b.pos, vel: b.vel }).collect(),
        grenades: world.grenades.iter().map(|g| GrenadeState { id: g.id, pos: g.pos, vel: g.vel, fuse: g.fuse, weapon: g.weapon, kind: g.kind }).collect(),
        smokes: world.smokes.iter().take(MAX_SMOKES).cloned().collect(),
        drops: world.drops.clone(),
        strikes: world.strikes.iter().take(MAX_STRIKES).cloned().collect(),
        spectators: world.spectator(you).into_iter().cloned().collect(),
        water: if world.tick % WATER_EVERY == 0 { world.water.iter().map(|d| (d * 2.0).round().clamp(0.0, 255.0) as u8).collect() } else { Vec::new() },
        banners: (world.tick % WATER_EVERY == 0).then(|| BannerState { banners: world.banners, maker: world.maker }),
        order: squads::squad_of(world, you).and_then(|q| q.order),
        train: world.train,
        dam: world.dam,
    }
}

/// Makes the client world match the snapshot. Soldiers missing from it are removed, new ones are created.
pub fn apply_snapshot(world: &mut World, snap: &Snapshot) {
    world.tick = snap.tick as u64;
    if world.map.seed != snap.map_seed {
        world.map = crate::Map::generate(snap.map_seed);
        world.emplacements = crate::emplacements::build(&world.map);
        world.water = crate::water::initial_depth(&world.map);
    }
    if snap.water.len() == world.water.len() {
        world.water = snap.water.iter().map(|&d| d as f32 * 0.5).collect();
    }
    if let Some(b) = &snap.banners {
        (world.banners, world.maker) = (b.banners, b.maker);
    }
    // Skips hits this client already has.
    let have = (world.map.hits.len() as u32).saturating_sub(snap.hits_from) as usize;
    if snap.hits_from as usize <= world.map.hits.len() {
        world.map.hit(&snap.hits[have.min(snap.hits.len())..]);
        // The server keeps the time of what must follow and sends it as more hits.
        world.map.structure.queue.clear();
    }
    (world.train, world.dam) = (snap.train.filter(|_| world.map.track.is_some()), snap.dam);
    if let Some(train) = &world.train {
        crate::train::place(&mut world.map, train);
    }
    world.bounds = snap.bounds;
    world.score = snap.score;
    world.attackers = snap.attackers;
    world.freeze_left = snap.freeze_left;
    world.round_left = snap.round_left;
    world.round_points = snap.round_points;
    world.round_over_in = snap.round_over_in;
    world.territory = snap.territory;
    let mut old = std::mem::take(&mut world.soldiers);
    let mut soldiers = Vec::with_capacity(snap.soldiers.len());
    for st in &snap.soldiers {
        let mut s = match old.iter().position(|s| s.id == st.id) {
            Some(i) => old.swap_remove(i),
            None => {
                // add_player builds a soldier with all defaults; world.soldiers is empty here.
                world.add_player("", st.is_bot);
                let mut s = world.soldiers.pop().expect("add_player pushes a soldier");
                s.id = st.id;
                s
            }
        };
        s.team = st.team;
        s.is_bot = st.is_bot;
        s.pos = st.pos;
        s.vel = st.vel;
        s.aim_angle = st.aim_angle;
        s.facing = st.facing;
        s.alive = st.alive;
        s.grounded = st.grounded;
        s.crouching = st.crouching;
        s.prone = st.prone;
        s.roll_left = st.roll_left;
        s.coyote_left = st.coyote_left;
        s.jump_buffer = st.jump_buffer;
        s.on_stairs = st.on_stairs;
        (s.climb, s.on_ladder) = (st.climb, st.on_ladder);
        (s.slide_left, s.settle, s.swing_left, s.stagger) = (st.slide_left, st.settle, st.swing_left, st.stagger);
        s.health = st.health;
        let gun = crate::WeaponState { kind: st.weapon, ammo: st.ammo, spare: st.spare, reload_left: st.reload_left, heat: st.heat, overheated: st.overheated, mods: st.mods, ..crate::WeaponState::new(st.weapon) };
        match st.mount {
            Some(at) => s.mount = Some(crate::emplacements::Mount { at, gun }),
            None => (s.mount, s.weapon) = (None, gun),
        }
        s.using_secondary = st.using_secondary;
        (s.secondary.kind, s.secondary.mods) = (st.secondary, st.secondary_mods);
        s.revive = st.revive;
        s.aiming = st.aiming;
        s.respawn_in = st.respawn_in;
        if let Some(kit) = st.kit {
            s.kit = kit;
        }
        s.secondary.ammo = st.secondary_ammo;
        s.secondary.spare = st.secondary_spare;
        s.secondary.reload_left = st.secondary_reload_left;
        s.grenades = st.grenades;
        s.holding = st.holding;
        s.flashed = st.flashed;
        s.recoil = st.recoil;
        s.limp = st.limp;
        if let Some(spree) = st.spree {
            s.spree = spree;
        }
        s.signal = st.signal;
        soldiers.push(s);
    }
    world.soldiers = soldiers;
    world.squads.clear();
    for st in &snap.soldiers {
        let at = world.squads.iter().position(|q| (q.team, q.id) == (st.team, st.squad)).unwrap_or_else(|| {
            world.squads.push(Squad::new(st.squad, st.team, st.id, Vec::new()));
            world.squads.len() - 1
        });
        let q = &mut world.squads[at];
        q.members.push(st.id);
        if st.leads {
            q.leader = st.id;
        }
        // Only the player's own soldier carries its spree points.
        if st.spree.is_some() {
            q.order = snap.order;
        }
    }

    let old = std::mem::take(&mut world.bullets);
    world.bullets = snap
        .bullets
        .iter()
        .map(|b| match old.iter().find(|o| o.id == b.id) {
            Some(o) => Bullet { pos: b.pos, vel: b.vel, kind: b.kind, ..o.clone() },
            None => Bullet {
                id: b.id,
                owner: 0,
                team: Team::Red,
                kind: b.kind,
                pos: b.pos,
                vel: b.vel,
                damage: b.kind.stats().damage,
                life: 1.0,
                view_delay_ticks: 0,
                full_for: 1.0,
            },
        })
        .collect();

    let old = std::mem::take(&mut world.grenades);
    world.grenades = snap
        .grenades
        .iter()
        .map(|g| match old.iter().find(|o| o.id == g.id) {
            Some(o) => Grenade { pos: g.pos, vel: g.vel, fuse: g.fuse, ..o.clone() },
            None => {
                // The snapshot does not name the thrower. A new grenade is still next to them.
                let thrower = world.soldiers.iter().min_by(|a, b| a.pos.distance(g.pos).total_cmp(&b.pos.distance(g.pos)));
                let (owner, team) = thrower.map_or((0, Team::Red), |s| (s.id, s.team));
                Grenade { id: g.id, owner, team, pos: g.pos, vel: g.vel, fuse: g.fuse, weapon: g.weapon, kind: g.kind }
            }
        })
        .collect();
    world.smokes = snap.smokes.clone();
    world.drops = snap.drops.clone();
    world.strikes = snap.strikes.clone();
    world.spectators = snap.spectators.clone();
}

pub fn encode_client(msg: &ClientMsg) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    match msg {
        ClientMsg::Join { name, protocol } => {
            w.u8(1);
            w.name(name);
            w.u16(*protocol);
        }
        ClientMsg::Inputs { first_tick, inputs } => {
            w.u8(2);
            w.u32(*first_tick);
            let n = w.len(inputs.len(), MAX_INPUTS);
            for i in &inputs[..n] {
                let mv = match i.move_x {
                    0 => 0,
                    x if x > 0 => 1,
                    _ => 2,
                };
                let flags = mv
                    | (i.jump as u8) << 2
                    | (i.aim_down as u8) << 3
                    | (i.crouch as u8) << 4
                    | (i.fire as u8) << 5
                    | (i.reload as u8) << 6
                    | (i.throw as u8) << 7;
                w.u8(flags);
                w.u8(i.prone as u8 | (i.switch_weapon as u8) << 1 | (i.sprint as u8) << 2 | (i.use_key as u8) << 3 | i.select.min(5) << 4 | (i.melee as u8) << 7);
                w.pos(i.aim);
            }
        }
        ClientMsg::Buy { item } => {
            w.u8(3);
            w.u16(*item);
        }
        ClientMsg::BuyWeapon { weapon } => {
            w.u8(4);
            w.weapon(*weapon);
        }
        ClientMsg::Fit { weapon, mods } => {
            w.u8(13);
            w.gun(*weapon, *mods);
        }
        ClientMsg::Ping { t } => {
            w.u8(5);
            w.u32(*t);
        }
        ClientMsg::Equip { slot, style } => {
            w.u8(6);
            w.u8(*slot);
            w.u8(*style);
        }
        ClientMsg::Spectate { name, protocol } => {
            w.u8(8);
            w.name(name);
            w.u16(*protocol);
        }
        ClientMsg::Strike { x } => {
            w.u8(9);
            w.pos(Vec2::new(*x, 0.0));
        }
        ClientMsg::Banner(banner) => {
            w.u8(10);
            w.u8(banner.style);
            w.u8(banner.color);
        }
        ClientMsg::Rank { rank } => {
            w.u8(11);
            w.u16(*rank);
        }
        ClientMsg::Order(order) => {
            w.u8(12);
            w.order(*order);
        }
    }
    w.0
}

pub fn decode_client(bytes: &[u8]) -> Res<ClientMsg> {
    let mut r = Reader { b: bytes, i: 0 };
    let msg = match r.u8()? {
        // Clients before the protocol number send none: they read as 0.
        1 => ClientMsg::Join { name: r.name()?, protocol: r.u16().unwrap_or(0) },
        2 => {
            let first_tick = r.u32()?;
            let n = r.len(MAX_INPUTS)?;
            let mut inputs = Vec::with_capacity(n);
            for _ in 0..n {
                let flags = r.u8()?;
                let move_x = match flags & 3 {
                    0 => 0,
                    1 => 1,
                    2 => -1,
                    _ => return Err(DecodeError),
                };
                let more = r.u8()?;
                if more >> 4 & 7 > 5 {
                    return Err(DecodeError);
                }
                inputs.push(Input {
                    move_x,
                    jump: flags & 1 << 2 != 0,
                    aim_down: flags & 1 << 3 != 0,
                    crouch: flags & 1 << 4 != 0,
                    fire: flags & 1 << 5 != 0,
                    reload: flags & 1 << 6 != 0,
                    throw: flags & 1 << 7 != 0,
                    prone: more & 1 != 0,
                    switch_weapon: more & 2 != 0,
                    sprint: more & 4 != 0,
                    select: more >> 4 & 7,
                    melee: more & 1 << 7 != 0,
                    use_key: more & 8 != 0,
                    aim: r.pos()?,
                });
            }
            ClientMsg::Inputs { first_tick, inputs }
        }
        3 => ClientMsg::Buy { item: r.u16()? },
        4 => ClientMsg::BuyWeapon { weapon: r.weapon()? },
        5 => ClientMsg::Ping { t: r.u32()? },
        6 => ClientMsg::Equip { slot: r.u8()?, style: r.u8()? },
        8 => ClientMsg::Spectate { name: r.name()?, protocol: r.u16().unwrap_or(0) },
        9 => ClientMsg::Strike { x: r.pos()?.x },
        10 => ClientMsg::Banner(crate::rules::Banner { style: r.u8()?, color: r.u8()? }),
        11 => ClientMsg::Rank { rank: r.u16()? },
        12 => ClientMsg::Order(r.order()?),
        13 => {
            let (weapon, mods) = r.gun()?;
            ClientMsg::Fit { weapon, mods }
        }
        _ => return Err(DecodeError),
    };
    r.end()?;
    Ok(msg)
}

pub fn encode_server(msg: &ServerMsg) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    match msg {
        ServerMsg::Welcome { your_id, seed, tick } => {
            w.u8(1);
            w.var(*your_id);
            w.0.extend_from_slice(&seed.to_le_bytes());
            w.u32(*tick);
        }
        ServerMsg::Snapshot(snap) => {
            w.u8(2);
            write_snapshot(&mut w, snap);
        }
        ServerMsg::Events { tick, events } => {
            w.u8(3);
            w.u32(*tick);
            let n = w.len(events.len(), MAX_EVENTS);
            for e in &events[..n] {
                write_event(&mut w, e);
            }
        }
        ServerMsg::PlayerList(players) => {
            w.u8(4);
            let n = w.len(players.len(), MAX_SOLDIERS);
            for p in &players[..n] {
                w.var(p.id);
                w.name(&p.name);
                w.u8((p.team == Team::Blue) as u8 | (p.is_bot as u8) << 1);
                w.var(p.kills);
                w.var(p.deaths);
                w.var(p.score);
                w.u16(p.rank);
            }
        }
        ServerMsg::Pong { t } => {
            w.u8(5);
            w.u32(*t);
        }
    }
    w.0
}

pub fn decode_server(bytes: &[u8]) -> Res<ServerMsg> {
    let mut r = Reader { b: bytes, i: 0 };
    let msg = match r.u8()? {
        1 => {
            let your_id = r.var()?;
            let seed = u64::from_le_bytes(r.take::<8>()?);
            ServerMsg::Welcome { your_id, seed, tick: r.u32()? }
        }
        2 => ServerMsg::Snapshot(read_snapshot(&mut r)?),
        3 => {
            let tick = r.u32()?;
            let n = r.len(MAX_EVENTS)?;
            let mut events = Vec::with_capacity(n);
            for _ in 0..n {
                events.push(read_event(&mut r)?);
            }
            ServerMsg::Events { tick, events }
        }
        4 => {
            let n = r.len(MAX_SOLDIERS)?;
            let mut players = Vec::with_capacity(n);
            for _ in 0..n {
                let id = r.var()?;
                let name = r.name()?;
                let flags = r.u8()?;
                if flags > 3 {
                    return Err(DecodeError);
                }
                players.push(PlayerInfo {
                    id,
                    name,
                    team: team(flags & 1 != 0),
                    is_bot: flags & 2 != 0,
                    kills: r.var()?,
                    deaths: r.var()?,
                    score: r.var()?,
                    rank: r.u16()?,
                });
            }
            ServerMsg::PlayerList(players)
        }
        5 => ServerMsg::Pong { t: r.u32()? },
        _ => return Err(DecodeError),
    };
    r.end()?;
    Ok(msg)
}

const ALIVE: u8 = 1;
const GROUNDED: u8 = 1 << 1;
const CROUCHING: u8 = 1 << 2;
const ON_STAIRS: u8 = 1 << 3;
const BOT: u8 = 1 << 4;
const BLUE: u8 = 1 << 5;
const FACING_LEFT: u8 = 1 << 6;
const HAS_SPREE: u8 = 1 << 7;
/// In the mount byte: aiming down the sights.
const AIMING: u8 = 1 << 7;

const PRONE: u8 = 1;
const SECONDARY: u8 = 1 << 1;
const ROLLING: u8 = 1 << 2;
/// Sliding, settling, swinging, staggering, climbing or on a ladder. Its own byte says which.
const MOVING: u8 = 1 << 3;
const RELOADING: u8 = 1 << 4;
const SECONDARY_RELOADING: u8 = 1 << 5;
const HOT: u8 = 1 << 6;
const OVERHEATED: u8 = 1 << 7;
/// Each grenade count takes two bits.
/// Flash time goes in fiftieths of a second, so one byte holds five seconds.
const FLASH_SCALE: f32 = 50.0;

fn ticks(secs: f32) -> u32 {
    (secs * TIME_SCALE).round() as u32
}

fn write_snapshot(w: &mut Writer, snap: &Snapshot) {
    w.u32(snap.tick);
    w.u32(snap.last_input_tick_for_you);
    w.0.extend_from_slice(&snap.map_seed.to_le_bytes());
    w.var(snap.hits_from);
    let n = w.len(snap.hits.len(), MAX_HITS);
    for h in &snap.hits[..n] {
        w.pos(h.pos);
        w.var((h.radius * POS_SCALE).round() as u32);
        w.var(h.power as u32);
    }
    let b = snap.bounds;
    for v in [b.left, b.right, b.target_left, b.target_right] {
        w.i32((v * POS_SCALE).round() as i32);
    }
    w.var(snap.score[0]);
    w.var(snap.score[1]);
    w.u8(snap.attackers.index() as u8);
    for t in [snap.freeze_left, snap.round_left, snap.round_over_in] {
        w.var(ticks(t));
    }
    for p in snap.round_points {
        w.var(p.floor() as u32);
    }
    for c in snap.territory {
        w.u8((c * 127.0).round() as i8 as u8);
    }
    let n = w.len(snap.soldiers.len(), MAX_SOLDIERS);
    for s in &snap.soldiers[..n] {
        w.var(s.id);
        let flags = if s.alive { ALIVE } else { 0 }
            | if s.grounded { GROUNDED } else { 0 }
            | if s.crouching { CROUCHING } else { 0 }
            | if s.on_stairs { ON_STAIRS } else { 0 }
            | if s.is_bot { BOT } else { 0 }
            | if s.team == Team::Blue { BLUE } else { 0 }
            | if s.facing < 0.0 { FACING_LEFT } else { 0 }
            | if s.spree.is_some() { HAS_SPREE } else { 0 };
        w.u8(flags);
        let (roll, reload, secondary_reload) = (ticks(s.roll_left), ticks(s.reload_left), ticks(s.secondary_reload_left));
        let moves = [s.slide_left, s.settle, s.swing_left, s.stagger].map(ticks);
        let more = if s.prone { PRONE } else { 0 }
            | if s.using_secondary { SECONDARY } else { 0 }
            | if roll > 0 { ROLLING } else { 0 }
            | if s.on_ladder || s.climb.is_some() || moves.iter().any(|&t| t > 0) { MOVING } else { 0 }
            | if reload > 0 { RELOADING } else { 0 }
            | if secondary_reload > 0 { SECONDARY_RELOADING } else { 0 }
            | if s.heat > 0.0 { HOT } else { 0 }
            | if s.overheated { OVERHEATED } else { 0 };
        w.u8(more);
        let [frag, flash, smoke] = s.grenades;
        w.u8(frag | flash << 2 | smoke << 4 | s.holding.map_or(0, |k| k as u8 + 1) << 6);
        w.u8((s.flashed * FLASH_SCALE).round().min(255.0) as u8);
        w.u8((ticks(s.coyote_left).min(15) | (if s.jump_buffer < 0.0 { 15 } else { ticks(s.jump_buffer).min(14) }) << 4) as u8);
        w.u8(s.mount.map_or(0, |at| at + 1) | if s.aiming { AIMING } else { 0 });
        w.u8(s.signal as u8 | (s.leads as u8) << 3 | s.squad << 4);
        w.pos(s.pos);
        w.vel(s.vel);
        w.angle(s.aim_angle);
        w.u8((s.recoil * RECOIL_SCALE).round() as u8);
        w.u8(ticks(s.limp) as u8);
        w.u8(s.health.round() as u8);
        w.gun(s.weapon, s.mods);
        w.gun(s.secondary, s.secondary_mods);
        w.var(s.ammo as u32);
        w.var(s.secondary_ammo as u32);
        w.var(s.spare as u32);
        w.var(s.secondary_spare as u32);
        for t in [roll, reload, secondary_reload] {
            if t > 0 {
                w.var(t);
            }
        }
        if s.heat > 0.0 {
            w.u8((s.heat * 255.0).round().clamp(1.0, 255.0) as u8);
        }
        if let Some(m) = s.spree {
            w.var(m);
        }
        if !s.alive {
            w.u8((s.revive * 255.0).round() as u8);
            w.var(ticks(s.respawn_in));
            let kit = s.kit.unwrap_or(crate::Kit { primary: WeaponKind::Pistol, secondary: WeaponKind::Pistol });
            w.weapon(kit.primary);
            w.weapon(kit.secondary);
        }
        if more & MOVING != 0 {
            w.u8(moves.iter().enumerate().map(|(i, &t)| ((t > 0) as u8) << i).sum::<u8>() | (s.on_ladder as u8) << 4 | (s.climb.is_some() as u8) << 5);
            for t in moves.into_iter().filter(|&t| t > 0) {
                w.var(t);
            }
            if let Some(c) = s.climb {
                w.u8(c.kind as u8);
                for p in [c.from, c.edge, c.to] {
                    w.pos(p);
                }
                w.var(ticks(c.left));
            }
        }
    }
    let n = w.len(snap.bullets.len(), MAX_BULLETS);
    for b in &snap.bullets[..n] {
        w.var(b.id);
        w.weapon(b.kind);
        w.pos(b.pos);
        w.vel(b.vel);
    }
    let n = w.len(snap.grenades.len(), MAX_GRENADES);
    for g in &snap.grenades[..n] {
        w.var(g.id);
        w.pos(g.pos);
        w.vel(g.vel);
        w.var(ticks(g.fuse));
        w.u8(g.weapon.map_or(0, |k| k as u8 + 1) | (g.kind as u8) << 5);
    }
    let n = w.len(snap.smokes.len(), MAX_SMOKES);
    for smoke in &snap.smokes[..n] {
        w.pos(smoke.pos);
        w.var(ticks(smoke.left));
    }
    let n = w.len(snap.drops.len(), MAX_DROPS);
    for d in &snap.drops[..n] {
        w.pos(d.pos);
        w.gun(d.weapon.kind, d.weapon.mods);
        w.u16(d.weapon.ammo);
        w.u16(d.weapon.spare);
    }
    let n = w.len(snap.strikes.len(), MAX_STRIKES);
    for strike in &snap.strikes[..n] {
        w.pos(strike.pos);
        w.var(ticks(strike.left));
    }
    let n = w.len(snap.spectators.len(), 1);
    for sp in &snap.spectators[..n] {
        w.var(sp.id);
        w.var(ticks(sp.strike_in));
    }
    // Most columns are dry, so runs of zeros go as one count: (dry run, wet run, wet depths) until the end.
    let n = w.len(snap.water.len(), MAX_WATER);
    let mut i = 0;
    while i < n {
        let dry = snap.water[i..n].iter().take_while(|&&d| d == 0).count();
        let wet = snap.water[i + dry..n].iter().take_while(|&&d| d != 0).count();
        w.var(dry as u32);
        w.var(wet as u32);
        w.0.extend_from_slice(&snap.water[i + dry..i + dry + wet]);
        i += dry + wet;
    }
    match &snap.banners {
        None => w.u8(0),
        Some(b) => {
            w.u8(1);
            for banner in &b.banners {
                w.u8(banner.style);
                w.u8(banner.color);
            }
            // Ids start at 1, so 0 means nobody.
            w.var(b.maker.unwrap_or(0));
        }
    }
    w.order(snap.order);
    w.moment(snap.train.map(|t| t.clock));
    w.moment(snap.train.and_then(|t| t.wreck));
    w.moment(snap.dam.and_then(|d| d.burst));
    w.u8(snap.dam.is_some() as u8);
}

fn read_snapshot(r: &mut Reader) -> Res<Snapshot> {
    let tick = r.u32()?;
    let last_input_tick_for_you = r.u32()?;
    let map_seed = u64::from_le_bytes(r.take::<8>()?);
    let hits_from = r.var()?;
    let n = r.len(MAX_HITS)?;
    let mut hits = Vec::with_capacity(n);
    for _ in 0..n {
        hits.push(TerrainHit { pos: r.pos()?, radius: r.var()? as f32 / POS_SCALE, power: r.var()? as f32 });
    }
    let mut b = [0.0; 4];
    for v in &mut b {
        *v = r.i32()? as f32 / POS_SCALE;
    }
    let bounds = Bounds { left: b[0], right: b[1], target_left: b[2], target_right: b[3] };
    let score = [r.var()?, r.var()?];
    let attackers = r.team()?;
    let (freeze_left, round_left, round_over_in) = (r.secs()?, r.secs()?, r.secs()?);
    let round_points = [r.var()? as f32, r.var()? as f32];
    let mut territory = [0.0; crate::rules::FOBS];
    for c in &mut territory {
        *c = (r.u8()? as i8 as f32 / 127.0).max(-1.0);
    }
    let n = r.len(MAX_SOLDIERS)?;
    let mut soldiers = Vec::with_capacity(n);
    for _ in 0..n {
        let id = r.var()?;
        let flags = r.u8()?;
        let more = r.u8()?;
        let kit = r.u8()?;
        let flashed = r.u8()? as f32 / FLASH_SCALE;
        let jump = r.u8()?;
        let mount = r.u8()?;
        let aiming = mount & AIMING != 0;
        let mount = match mount & !AIMING {
            0 => None,
            at if (at as usize) <= crate::emplacements::MOST => Some(at - 1),
            _ => return Err(DecodeError),
        };
        let bond = r.u8()?;
        let (pos, vel, aim_angle) = (r.pos()?, r.vel()?, r.angle()?);
        let (recoil, limp, health) = (r.u8()? as f32 / RECOIL_SCALE, r.u8()? as f32 / TIME_SCALE, r.u8()? as f32);
        let ((weapon, mods), (secondary, secondary_mods)) = (r.gun()?, r.gun()?);
        let mut soldier = SoldierState {
            id,
            signal: *Signal::ALL.get(bond as usize & 7).ok_or(DecodeError)?,
            leads: bond & 8 != 0,
            squad: bond >> 4,
            climb: None,
            on_ladder: false,
            slide_left: 0.0,
            settle: 0.0,
            swing_left: 0.0,
            stagger: 0.0,
            mount,
            aiming,
            coyote_left: (jump & 15) as f32 / TIME_SCALE,
            jump_buffer: if jump >> 4 == 15 { crate::movement::SPENT } else { (jump >> 4) as f32 / TIME_SCALE },
            team: team(flags & BLUE != 0),
            alive: flags & ALIVE != 0,
            grounded: flags & GROUNDED != 0,
            crouching: flags & CROUCHING != 0,
            prone: more & PRONE != 0,
            on_stairs: flags & ON_STAIRS != 0,
            is_bot: flags & BOT != 0,
            facing: if flags & FACING_LEFT != 0 { -1.0 } else { 1.0 },
            using_secondary: more & SECONDARY != 0,
            grenades: [kit & 3, kit >> 2 & 3, kit >> 4 & 3],
            holding: match kit >> 6 {
                0 => None,
                k => Some(GrenadeKind::ALL[k as usize - 1]),
            },
            flashed,
            pos,
            vel,
            aim_angle,
            recoil,
            limp,
            health,
            weapon,
            mods,
            secondary,
            secondary_mods,
            ammo: r.ammo()?,
            secondary_ammo: r.ammo()?,
            spare: r.ammo()?,
            secondary_spare: r.ammo()?,
            roll_left: r.secs_if(more & ROLLING)?,
            reload_left: r.secs_if(more & RELOADING)?,
            secondary_reload_left: r.secs_if(more & SECONDARY_RELOADING)?,
            heat: if more & HOT != 0 { r.u8()? as f32 / 255.0 } else { 0.0 },
            overheated: more & OVERHEATED != 0,
            spree: if flags & HAS_SPREE != 0 { Some(r.var()?) } else { None },
            revive: if flags & ALIVE == 0 { r.u8()? as f32 / 255.0 } else { 0.0 },
            respawn_in: if flags & ALIVE == 0 { r.secs()? } else { 0.0 },
            kit: if flags & ALIVE == 0 { Some(crate::Kit { primary: r.weapon()?, secondary: r.weapon()? }) } else { None },
        };
        if more & MOVING != 0 {
            let which = r.u8()?;
            let s = &mut soldier;
            for (i, left) in [&mut s.slide_left, &mut s.settle, &mut s.swing_left, &mut s.stagger].into_iter().enumerate() {
                *left = r.secs_if(which & 1 << i)?;
            }
            s.on_ladder = which & 1 << 4 != 0;
            if which & 1 << 5 != 0 {
                let kind = *ClimbKind::ALL.get(r.u8()? as usize).ok_or(DecodeError)?;
                s.climb = Some(Climb { kind, from: r.pos()?, edge: r.pos()?, to: r.pos()?, left: r.secs()? });
            }
        }
        soldiers.push(soldier);
    }
    let n = r.len(MAX_BULLETS)?;
    let mut bullets = Vec::with_capacity(n);
    for _ in 0..n {
        bullets.push(BulletState { id: r.var()?, kind: r.weapon()?, pos: r.pos()?, vel: r.vel()? });
    }
    let n = r.len(MAX_GRENADES)?;
    let mut grenades = Vec::with_capacity(n);
    for _ in 0..n {
        let (id, pos, vel, fuse) = (r.var()?, r.pos()?, r.vel()?, r.secs()?);
        let bits = r.u8()?;
        let weapon = match bits & 31 {
            0 => None,
            k => Some(*WeaponKind::EVERY.get(k as usize - 1).ok_or(DecodeError)?),
        };
        let kind = *GrenadeKind::ALL.get(bits as usize >> 5).ok_or(DecodeError)?;
        grenades.push(GrenadeState { id, pos, vel, fuse, weapon, kind });
    }
    let n = r.len(MAX_SMOKES)?;
    let mut smokes = Vec::with_capacity(n);
    for _ in 0..n {
        smokes.push(Smoke { pos: r.pos()?, left: r.secs()? });
    }
    let n = r.len(MAX_DROPS)?;
    let mut drops = Vec::with_capacity(n);
    for _ in 0..n {
        let pos = r.pos()?;
        let (kind, mods) = r.gun()?;
        let (ammo, spare) = (r.u16()?, r.u16()?);
        drops.push(DroppedGun { pos, vel: Vec2::ZERO, weapon: crate::WeaponState { ammo, spare, mods, ..crate::WeaponState::new(kind) } });
    }
    let n = r.len(MAX_STRIKES)?;
    let mut strikes = Vec::with_capacity(n);
    for _ in 0..n {
        strikes.push(Strike { pos: r.pos()?, left: r.secs()?, caller: None });
    }
    let n = r.len(1)?;
    let mut spectators = Vec::with_capacity(n);
    for _ in 0..n {
        spectators.push(Spectator { id: r.var()?, name: String::new(), strike_in: r.secs()? });
    }
    let n = r.len(MAX_WATER)?;
    let mut water = Vec::with_capacity(n);
    while water.len() < n {
        let dry = r.var()? as usize;
        let wet = r.var()? as usize;
        if dry + wet == 0 || water.len() + dry + wet > n {
            return Err(DecodeError);
        }
        water.resize(water.len() + dry, 0);
        for _ in 0..wet {
            water.push(r.u8()?);
        }
    }
    let banners = if r.u8()? == 0 {
        None
    } else {
        let mut banners: [crate::rules::Banner; 2] = Default::default();
        for b in &mut banners {
            *b = crate::rules::Banner { style: r.u8()?, color: r.u8()? };
        }
        Some(BannerState { banners, maker: Some(r.var()?).filter(|&id| id != 0) })
    };
    let order = r.order()?;
    let (clock, wreck, burst) = (r.moment()?, r.moment()?, r.moment()?);
    let train = clock.map(|clock| crate::train::Train { clock, wreck });
    let dam = (r.u8()? != 0).then_some(crate::dam::Dam { burst });
    Ok(Snapshot {
        tick,
        last_input_tick_for_you,
        map_seed,
        hits_from,
        hits,
        bounds,
        score,
        attackers,
        freeze_left,
        round_left,
        round_points,
        round_over_in,
        territory,
        soldiers,
        bullets,
        grenades,
        smokes,
        drops,
        strikes,
        spectators,
        water,
        banners,
        order,
        train,
        dam,
    })
}

fn write_event(w: &mut Writer, e: &Event) {
    match e {
        Event::Shot { shooter, muzzle, dir, weapon } => {
            w.u8(0);
            w.var(*shooter);
            w.pos(*muzzle);
            w.angle(dir.to_angle());
            w.weapon(*weapon);
        }
        Event::Impact { pos, normal, weapon } => {
            w.u8(1);
            w.pos(*pos);
            w.angle(normal.to_angle());
            w.weapon(*weapon);
        }
        Event::Hit { victim, attacker, pos, dir, zone, damage } => {
            w.u8(2);
            w.var(*victim);
            w.var(*attacker);
            w.pos(*pos);
            w.angle(dir.to_angle());
            w.u8(*zone as u8);
            w.u16((damage * DAMAGE_SCALE).round() as u16);
        }
        Event::Bleed { victim, pos } => {
            w.u8(3);
            w.var(*victim);
            w.pos(*pos);
        }
        Event::Killed { victim, killer, weapon, zone, cause, pos, vel } => {
            w.u8(4);
            w.var(*victim);
            w.u8(killer.is_some() as u8 | (weapon.is_some() as u8) << 1 | (zone.is_some() as u8) << 2 | (cause.is_some() as u8) << 3);
            if let Some(k) = killer {
                w.var(*k);
            }
            if let Some(k) = weapon {
                w.weapon(*k);
            }
            if let Some(z) = zone {
                w.u8(*z as u8);
            }
            if let Some(c) = cause {
                w.u8(*c as u8);
            }
            w.pos(*pos);
            w.vel(*vel);
        }
        Event::Spawned { id, pos } => {
            w.u8(5);
            w.var(*id);
            w.pos(*pos);
        }
        Event::ReloadStarted { id } => {
            w.u8(6);
            w.var(*id);
        }
        Event::Jumped { id } => {
            w.u8(7);
            w.var(*id);
        }
        Event::Landed { id, speed } => {
            w.u8(8);
            w.var(*id);
            w.u16(speed.round() as u16);
        }
        Event::Rolled { id } => {
            w.u8(9);
            w.var(*id);
        }
        Event::Vaulted { id, hand } => {
            w.u8(10);
            w.var(*id);
            w.pos(*hand);
        }
        Event::Slid { id } => {
            w.u8(25);
            w.var(*id);
        }
        Event::Swung { id } => {
            w.u8(26);
            w.var(*id);
        }
        Event::Struck { by, victim, pos, dir, knife } => {
            w.u8(27);
            w.var(*by);
            w.var(*victim);
            w.pos(*pos);
            w.u8((*dir < 0.0) as u8 | (*knife as u8) << 1);
        }
        Event::Clashed { pos } => {
            w.u8(28);
            w.pos(*pos);
        }
        Event::WeaponSwitched { id, secondary } => {
            w.u8(11);
            w.var(*id);
            w.u8(*secondary as u8);
        }
        Event::GrenadeThrown { id, pos } => {
            w.u8(12);
            w.var(*id);
            w.pos(*pos);
        }
        Event::GrenadeBounced { pos, speed } => {
            w.u8(13);
            w.pos(*pos);
            w.u16(speed.round() as u16);
        }
        Event::Explosion { owner, pos } => {
            w.u8(14);
            w.var(*owner);
            w.pos(*pos);
        }
        Event::Captured { fob, team } => {
            w.u8(15);
            w.u8(*fob);
            w.u8(team.index() as u8);
        }
        Event::StrikeCalled { pos } => {
            w.u8(16);
            w.pos(*pos);
        }
        Event::StrikeLanded { pos } => {
            w.u8(17);
            w.pos(*pos);
        }
        Event::Suppressed { by, victim } => {
            w.u8(18);
            w.var(*by);
            w.var(*victim);
        }
        Event::RoundOver { winner } => {
            w.u8(19);
            w.u8(winner.index() as u8);
        }
        Event::Flashbang { pos } => {
            w.u8(21);
            w.pos(*pos);
        }
        Event::SmokePopped { pos } => {
            w.u8(22);
            w.pos(*pos);
        }
        Event::GunPickedUp { id } => {
            w.u8(23);
            w.var(*id);
        }
        Event::Doused { pos, kind } => {
            w.u8(24);
            w.pos(*pos);
            w.u8(*kind as u8);
        }
    }
}

fn read_event(r: &mut Reader) -> Res<Event> {
    Ok(match r.u8()? {
        0 => Event::Shot { shooter: r.var()?, muzzle: r.pos()?, dir: r.dir()?, weapon: r.weapon()? },
        1 => Event::Impact { pos: r.pos()?, normal: r.dir()?, weapon: r.weapon()? },
        2 => Event::Hit {
            victim: r.var()?,
            attacker: r.var()?,
            pos: r.pos()?,
            dir: r.dir()?,
            zone: r.zone()?,
            damage: r.u16()? as f32 / DAMAGE_SCALE,
        },
        3 => Event::Bleed { victim: r.var()?, pos: r.pos()? },
        4 => {
            let victim = r.var()?;
            let has = r.u8()?;
            if has > 15 {
                return Err(DecodeError);
            }
            Event::Killed {
                victim,
                killer: if has & 1 != 0 { Some(r.var()?) } else { None },
                weapon: if has & 2 != 0 { Some(r.weapon()?) } else { None },
                zone: if has & 4 != 0 { Some(r.zone()?) } else { None },
                cause: if has & 8 != 0 { Some(r.cause()?) } else { None },
                pos: r.pos()?,
                vel: r.vel()?,
            }
        }
        5 => Event::Spawned { id: r.var()?, pos: r.pos()? },
        6 => Event::ReloadStarted { id: r.var()? },
        7 => Event::Jumped { id: r.var()? },
        8 => Event::Landed { id: r.var()?, speed: r.u16()? as f32 },
        9 => Event::Rolled { id: r.var()? },
        10 => Event::Vaulted { id: r.var()?, hand: r.pos()? },
        11 => Event::WeaponSwitched { id: r.var()?, secondary: r.u8()? != 0 },
        12 => Event::GrenadeThrown { id: r.var()?, pos: r.pos()? },
        13 => Event::GrenadeBounced { pos: r.pos()?, speed: r.u16()? as f32 },
        14 => Event::Explosion { owner: r.var()?, pos: r.pos()? },
        15 => Event::Captured { fob: r.u8()?, team: r.team()? },
        16 => Event::StrikeCalled { pos: r.pos()? },
        17 => Event::StrikeLanded { pos: r.pos()? },
        18 => Event::Suppressed { by: r.var()?, victim: r.var()? },
        19 => Event::RoundOver { winner: r.team()? },
        21 => Event::Flashbang { pos: r.pos()? },
        22 => Event::SmokePopped { pos: r.pos()? },
        23 => Event::GunPickedUp { id: r.var()? },
        24 => Event::Doused { pos: r.pos()?, kind: *GrenadeKind::ALL.get(r.u8()? as usize).ok_or(DecodeError)? },
        25 => Event::Slid { id: r.var()? },
        26 => Event::Swung { id: r.var()? },
        27 => {
            let (by, victim, pos, bits) = (r.var()?, r.var()?, r.pos()?, r.u8()?);
            Event::Struck { by, victim, pos, dir: if bits & 1 != 0 { -1.0 } else { 1.0 }, knife: bits & 2 != 0 }
        }
        28 => Event::Clashed { pos: r.pos()? },
        _ => return Err(DecodeError),
    })
}

fn team(blue: bool) -> Team {
    if blue { Team::Blue } else { Team::Red }
}

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    /// A time in the round to the full bit, so clients put the train on the same spot.
    fn moment(&mut self, v: Option<f32>) {
        self.u32(v.map_or(u32::MAX, f32::to_bits));
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn var(&mut self, mut v: u32) {
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    /// Writes the length capped at `max`, so the decoder always accepts it. Returns the capped length.
    fn len(&mut self, len: usize, max: usize) -> usize {
        let n = len.min(max);
        self.var(n as u32);
        n
    }
    fn name(&mut self, name: &str) {
        let end = name.char_indices().nth(MAX_NAME_CHARS).map_or(name.len(), |(i, _)| i);
        self.len(end, MAX_NAME_CHARS * 4);
        self.0.extend_from_slice(&name.as_bytes()[..end]);
    }
    fn pos(&mut self, p: Vec2) {
        self.i32((p.x * POS_SCALE).round() as i32);
        self.i32((p.y * POS_SCALE).round() as i32);
    }
    fn order(&mut self, order: Option<Order>) {
        self.u8(order.map_or(0, |o| o.kind as u8 + 1));
        if let Some(o) = order {
            self.pos(o.at);
        }
    }
    fn vel(&mut self, v: Vec2) {
        self.0.extend_from_slice(&((v.x * VEL_SCALE).round() as i16).to_le_bytes());
        self.0.extend_from_slice(&((v.y * VEL_SCALE).round() as i16).to_le_bytes());
    }
    fn angle(&mut self, a: f32) {
        self.u16(((a.rem_euclid(TAU) / TAU * 65536.0).round() as u32 & 0xFFFF) as u16);
    }
    fn weapon(&mut self, k: WeaponKind) {
        self.u8(k as u8);
    }
    /// The top bit says that a byte of parts follows.
    fn gun(&mut self, k: WeaponKind, mods: Mods) {
        if mods == Mods::NONE {
            self.weapon(k);
        } else {
            self.u8(k as u8 | 0x80);
            self.u8(mods.0);
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Res<[u8; N]> {
        let end = self.i.checked_add(N).ok_or(DecodeError)?;
        let bytes = self.b.get(self.i..end).ok_or(DecodeError)?;
        self.i = end;
        Ok(bytes.try_into().expect("slice has N bytes"))
    }
    fn u8(&mut self) -> Res<u8> {
        Ok(self.take::<1>()?[0])
    }
    fn u16(&mut self) -> Res<u16> {
        Ok(u16::from_le_bytes(self.take()?))
    }
    fn u32(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn moment(&mut self) -> Res<Option<f32>> {
        Ok(Some(self.u32()?).filter(|&v| v != u32::MAX).map(f32::from_bits).filter(|v| v.is_finite()))
    }
    fn i32(&mut self) -> Res<i32> {
        Ok(i32::from_le_bytes(self.take()?))
    }
    fn var(&mut self) -> Res<u32> {
        let mut v = 0u32;
        for i in 0..5 {
            let b = self.u8()?;
            if i == 4 && b > 0x0F {
                return Err(DecodeError);
            }
            v |= ((b & 0x7F) as u32) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(DecodeError)
    }
    fn len(&mut self, max: usize) -> Res<usize> {
        let n = self.var()? as usize;
        if n > max { Err(DecodeError) } else { Ok(n) }
    }
    fn name(&mut self) -> Res<String> {
        let n = self.len(MAX_NAME_CHARS * 4)?;
        let end = self.i.checked_add(n).ok_or(DecodeError)?;
        let bytes = self.b.get(self.i..end).ok_or(DecodeError)?;
        self.i = end;
        let name = std::str::from_utf8(bytes).map_err(|_| DecodeError)?;
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(DecodeError);
        }
        Ok(name.to_string())
    }
    fn pos(&mut self) -> Res<Vec2> {
        Ok(Vec2::new(self.i32()? as f32 / POS_SCALE, self.i32()? as f32 / POS_SCALE))
    }
    fn order(&mut self) -> Res<Option<Order>> {
        Ok(match self.u8()? {
            0 => None,
            k => Some(Order { kind: *OrderKind::ALL.get(k as usize - 1).ok_or(DecodeError)?, at: self.pos()? }),
        })
    }
    fn vel(&mut self) -> Res<Vec2> {
        let x = i16::from_le_bytes(self.take()?);
        let y = i16::from_le_bytes(self.take()?);
        Ok(Vec2::new(x as f32 / VEL_SCALE, y as f32 / VEL_SCALE))
    }
    fn angle(&mut self) -> Res<f32> {
        Ok(self.u16()? as f32 / 65536.0 * TAU)
    }
    fn ammo(&mut self) -> Res<u16> {
        u16::try_from(self.var()?).map_err(|_| DecodeError)
    }
    fn secs(&mut self) -> Res<f32> {
        Ok(self.var()? as f32 / TIME_SCALE)
    }
    /// A duration written only when `bit` is set, else 0.
    fn secs_if(&mut self, bit: u8) -> Res<f32> {
        if bit != 0 { self.secs() } else { Ok(0.0) }
    }
    fn dir(&mut self) -> Res<Vec2> {
        Ok(Vec2::from_angle(self.angle()?))
    }
    fn weapon(&mut self) -> Res<WeaponKind> {
        WeaponKind::EVERY.get(self.u8()? as usize).copied().ok_or(DecodeError)
    }
    fn gun(&mut self) -> Res<(WeaponKind, Mods)> {
        let k = self.u8()?;
        let kind = WeaponKind::EVERY.get(k as usize & 0x7F).copied().ok_or(DecodeError)?;
        Ok((kind, if k & 0x80 != 0 { Mods(self.u8()?) } else { Mods::NONE }))
    }
    fn team(&mut self) -> Res<Team> {
        match self.u8()? {
            0 => Ok(Team::Red),
            1 => Ok(Team::Blue),
            _ => Err(DecodeError),
        }
    }
    fn cause(&mut self) -> Res<Cause> {
        match self.u8()? {
            0 => Ok(Cause::Grenade),
            1 => Ok(Cause::Artillery),
            2 => Ok(Cause::Bleeding),
            3 => Ok(Cause::Drowned),
            4 => Ok(Cause::Butt),
            5 => Ok(Cause::Knife),
            6 => Ok(Cause::Crushed),
            7 => Ok(Cause::Train),
            _ => Err(DecodeError),
        }
    }
    fn zone(&mut self) -> Res<HitZone> {
        match self.u8()? {
            0 => Ok(HitZone::Head),
            1 => Ok(HitZone::Torso),
            2 => Ok(HitZone::Legs),
            _ => Err(DecodeError),
        }
    }
    fn end(&self) -> Res<()> {
        if self.i == self.b.len() { Ok(()) } else { Err(DecodeError) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn busy_world() -> World {
        let mut w = World::new(7);
        w.freeze_left = 0.0;
        for i in 0..32 {
            w.add_player(&format!("player{i}"), false);
        }
        for t in 0..240 {
            for s in &mut w.soldiers {
                let side = if s.id % 2 == 0 { 1.0 } else { -1.0 };
                s.input = Input { move_x: side as i8, fire: true, jump: t % 50 == 0, aim: s.pos + Vec2::new(400.0 * side, 60.0), ..Input::default() };
            }
            w.step();
        }
        w
    }

    /// Quantizing is lossy, so a round trip must give the same bytes the second time.
    fn server_round_trip(msg: &ServerMsg) -> ServerMsg {
        let bytes = encode_server(msg);
        let back = decode_server(&bytes).expect("decodes");
        assert_eq!(encode_server(&back), bytes);
        back
    }

    #[test]
    fn client_messages_round_trip() {
        let input = Input { move_x: -1, jump: true, crouch: true, fire: true, prone: true, sprint: true, aim_down: true, select: 4, use_key: true, throw: true, melee: true, aim: Vec2::new(1234.625, -80.5), ..Input::default() };
        let msgs = [
            ClientMsg::Join { name: "Kärt".into(), protocol: PROTOCOL },
            ClientMsg::Inputs { first_tick: 9001, inputs: vec![Input::default(), input, Input { move_x: 1, crouch: true, reload: true, ..input }] },
            ClientMsg::Buy { item: 513 },
            ClientMsg::BuyWeapon { weapon: WeaponKind::Sniper },
            ClientMsg::Fit { weapon: WeaponKind::Ak, mods: Mods::GRIP.toggle(Mods::SUPPRESSOR) },
            ClientMsg::Fit { weapon: WeaponKind::Vector, mods: Mods::NONE },
            ClientMsg::Ping { t: u32::MAX },
            ClientMsg::Equip { slot: 1, style: 4 },
            ClientMsg::Spectate { name: "eye".into(), protocol: PROTOCOL },
            ClientMsg::Strike { x: 7200.5 },
            ClientMsg::Banner(crate::rules::Banner { style: 5, color: 2 }),
            ClientMsg::Rank { rank: 23 },
            ClientMsg::Order(None),
            ClientMsg::Order(Some(Order { kind: OrderKind::Attack, at: Vec2::new(4210.5, 96.25) })),
        ];
        for m in msgs {
            assert_eq!(decode_client(&encode_client(&m)), Ok(m));
        }
        let long = ClientMsg::Join { name: "abcdefghijklmnopqrstuvwxyz".into(), protocol: PROTOCOL };
        assert_eq!(decode_client(&encode_client(&long)), Ok(ClientMsg::Join { name: "abcdefghijklmnop".into(), protocol: PROTOCOL }));
    }

    #[test]
    fn server_messages_round_trip() {
        let mut w = busy_world();
        let eye = w.add_spectator("eye");
        w.strikes.push(Strike { pos: Vec2::new(900.0, 40.0), left: 2.5, caller: None });
        let snap = make_snapshot(&w, 5, 1000, 0);
        assert!(snap.spectators.is_empty(), "a soldier gets no spectator");
        let ServerMsg::Snapshot(watcher) = server_round_trip(&ServerMsg::Snapshot(make_snapshot(&w, eye, 0, 0))) else { panic!() };
        assert_eq!((watcher.spectators[0].id, watcher.spectators[0].strike_in), (eye, crate::artillery::FIRST_STRIKE));
        assert_eq!(watcher.strikes, w.strikes);
        let ServerMsg::Snapshot(back) = server_round_trip(&ServerMsg::Snapshot(snap.clone())) else { panic!() };
        assert_eq!(back.soldiers.len(), 32);
        assert_eq!(back.bullets.len(), snap.bullets.len());
        for (a, b) in snap.soldiers.iter().zip(&back.soldiers) {
            assert_eq!((a.id, a.team, a.alive, a.weapon, a.ammo), (b.id, b.team, b.alive, b.weapon, b.ammo));
            assert!(a.pos.distance(b.pos) < 0.1);
            assert_eq!(b.spree.is_some(), a.id == 5);
        }

        let events = vec![
            Event::Shot { shooter: 3, muzzle: Vec2::new(10.0, 20.0), dir: Vec2::X, weapon: WeaponKind::Smg },
            Event::Impact { pos: Vec2::ZERO, normal: Vec2::Y, weapon: WeaponKind::Rifle },
            Event::Hit { victim: 1, attacker: 300, pos: Vec2::ONE, dir: Vec2::NEG_X, zone: HitZone::Legs, damage: 47.5 },
            Event::Bleed { victim: 1, pos: Vec2::ONE },
            Event::Killed { victim: 1, killer: Some(300), weapon: None, zone: Some(HitZone::Head), cause: Some(Cause::Grenade), pos: Vec2::ONE, vel: Vec2::new(-400.0, 250.0) },
            Event::Killed { victim: 2, killer: None, weapon: None, zone: None, cause: None, pos: Vec2::ONE, vel: Vec2::ZERO },
            Event::Spawned { id: 7, pos: Vec2::new(3000.0, 120.0) },
            Event::ReloadStarted { id: 7 },
            Event::Jumped { id: 7 },
            Event::Landed { id: 7, speed: 612.0 },
            Event::Captured { fob: 3, team: Team::Blue },
            Event::StrikeCalled { pos: Vec2::new(5.0, 6.0) },
            Event::StrikeLanded { pos: Vec2::new(5.0, 6.0) },
            Event::RoundOver { winner: Team::Blue },
            Event::Suppressed { by: 4, victim: 70001 },
        ];
        let ServerMsg::Events { tick, events: back } = server_round_trip(&ServerMsg::Events { tick: 77, events }) else { panic!() };
        assert_eq!((tick, back.len()), (77, 15));
        assert!(matches!(back[14], Event::Suppressed { by: 4, victim: 70001 }));
        assert!(matches!(back[11], Event::StrikeCalled { .. }));
        assert!(matches!(back[13], Event::RoundOver { winner: Team::Blue }));
        assert!(matches!(back[4], Event::Killed { killer: Some(300), weapon: None, zone: Some(HitZone::Head), cause: Some(Cause::Grenade), .. }));

        let players = vec![
            PlayerInfo { id: 1, name: "Ann".into(), team: Team::Blue, kills: 12, deaths: 3, score: 20, is_bot: false, rank: 14 },
            PlayerInfo { id: 70000, name: "Bot 2".into(), team: Team::Red, kills: 0, deaths: 999, score: 0, is_bot: true, rank: 0 },
        ];
        let ServerMsg::PlayerList(back) = server_round_trip(&ServerMsg::PlayerList(players.clone())) else { panic!() };
        assert_eq!(back, players);

        let ServerMsg::Welcome { your_id, seed, tick } = server_round_trip(&ServerMsg::Welcome { your_id: 42, seed: u64::MAX - 1, tick: 5 }) else { panic!() };
        assert_eq!((your_id, seed, tick), (42, u64::MAX - 1, 5));
        assert!(matches!(server_round_trip(&ServerMsg::Pong { t: 123 }), ServerMsg::Pong { t: 123 }));
    }

    #[test]
    fn snapshot_of_32_soldiers_is_small() {
        let w = busy_world();
        let mut snap = make_snapshot(&w, 1, 0, w.map.hits.len());
        let bullets = snap.bullets.len();
        let with_bullets = encode_server(&ServerMsg::Snapshot(snap.clone())).len();
        snap.bullets.clear();
        let with_water = encode_server(&ServerMsg::Snapshot(snap.clone())).len();
        let ServerMsg::Snapshot(back) = server_round_trip(&ServerMsg::Snapshot(snap.clone())) else { panic!() };
        assert_eq!(back.water, snap.water, "the water comes through whole");
        let red = crate::rules::Banner { style: 7, color: 4 };
        let banners = BannerState { banners: [red, Default::default()], maker: Some(70000) };
        snap.banners = Some(banners.clone());
        let ServerMsg::Snapshot(back) = server_round_trip(&ServerMsg::Snapshot(snap.clone())) else { panic!() };
        assert_eq!(back.banners, Some(banners));
        snap.banners = None;
        // Most snapshots carry no water.
        snap.water.clear();
        let size = encode_server(&ServerMsg::Snapshot(snap)).len();
        println!("32 soldiers: {size} bytes, with {bullets} bullets: {with_bullets} bytes, with water: {with_water} bytes");
        assert!(size < 1100, "{size} bytes");
        assert!(with_water < size + 600, "{with_water} bytes with water");
    }

    #[test]
    fn craters_reach_the_client_once_and_dig_the_same_hole() {
        let mut server = World::new(7);
        let x = 1000.0;
        let top = Vec2::new(x, server.map.ground_height(x));
        server.map.hit(&[TerrainHit { pos: top + Vec2::new(0.3, 4.1), radius: 39.0, power: 1000.0 }]);
        let mut client = World::new(7);
        for from in [0, 0, 1] {
            let ServerMsg::Snapshot(snap) = server_round_trip(&ServerMsg::Snapshot(make_snapshot(&server, 1, 0, from))) else { panic!() };
            apply_snapshot(&mut client, &snap);
        }
        assert_eq!(client.map.hits.len(), 1);
        assert_eq!(client.map.segments.len(), server.map.segments.len());
        assert!(client.map.segments.iter().zip(&server.map.segments).all(|(a, b)| a.a == b.a && a.b == b.b));
        assert!(client.map.ground_height(top.x) == server.map.ground_height(top.x));
        assert!(server.map.raycast(top + Vec2::new(0.0, 50.0), top - Vec2::new(0.0, 80.0)).is_some_and(|h| h.point.y < top.y - 4.0));
    }

    #[test]
    fn apply_snapshot_matches_server_world() {
        let mut server = busy_world();
        let gun = crate::WeaponState { ammo: 7, mods: Mods::BARREL, ..crate::WeaponState::new(WeaponKind::Sniper) };
        crate::drops::drop(&mut server, Vec2::new(300.0, 40.0), Vec2::ZERO, gun);
        let you = server.soldiers[3].id;
        let mut client = World::new(7);
        client.add_player("stale", false);
        client.soldier_mut(1).unwrap().pos = Vec2::new(-500.0, 0.0);
        let gone = client.add_player("gone", false);
        client.soldier_mut(gone).unwrap().id = 9999;

        let bytes = encode_server(&ServerMsg::Snapshot(make_snapshot(&server, you, 0, 0)));
        let Ok(ServerMsg::Snapshot(snap)) = decode_server(&bytes) else { panic!() };
        apply_snapshot(&mut client, &snap);

        assert_eq!(client.tick, server.tick);
        assert_eq!(client.soldiers.len(), 32);
        assert!(client.soldier(9999).is_none());
        for (s, c) in server.soldiers.iter().zip(&client.soldiers) {
            assert_eq!((s.id, s.team, s.alive, s.weapon.kind), (c.id, c.team, c.alive, c.weapon.kind));
            assert!(s.pos.distance(c.pos) < 0.1, "{} vs {}", s.pos, c.pos);
            assert!((s.health - c.health).abs() <= 0.5);
        }
        assert_eq!(client.soldier(you).unwrap().spree, server.soldier(you).unwrap().spree);
        let ids = |w: &World| w.bullets.iter().map(|b| b.id).collect::<Vec<_>>();
        assert_eq!(ids(&client), ids(&server));
        let drop = &client.drops[0];
        assert_eq!((drop.weapon.kind, drop.weapon.ammo, drop.weapon.mods), (WeaponKind::Sniper, 7, Mods::BARREL));
    }

    fn follow(client: &mut World, server: &World) {
        let bytes = encode_server(&ServerMsg::Snapshot(make_snapshot(server, 0, 0, 0)));
        let Ok(ServerMsg::Snapshot(snap)) = decode_server(&bytes) else { panic!() };
        apply_snapshot(client, &snap);
    }

    #[test]
    fn a_blown_bay_wrecks_the_train_on_the_same_spot_for_the_server_and_the_client() {
        let (mut server, mut client) = (World::new(6), World::new(6));
        server.freeze_left = 0.0;
        let mid = server.map.width * 0.5;
        server.map.hit(&[crate::map::TerrainHit { pos: Vec2::new(mid, crate::train::RAIL - 10.0), radius: 60.0, power: 5000.0 }]);
        client.map.hit(&[crate::map::TerrainHit { pos: Vec2::new(mid, crate::train::RAIL - 10.0), radius: 60.0, power: 5000.0 }]);
        for _ in 0..90 * crate::TICK_HZ {
            server.step();
        }
        let train = server.train.unwrap();
        assert!(server.map.decks.iter().any(|d| d.down));
        assert!(train.wreck.is_some() && train.next().is_none(), "it stops in the gap and no other comes");
        follow(&mut client, &server);
        assert_eq!(client.train, server.train);
        for (s, c) in server.map.movers.iter().zip(&client.map.movers) {
            assert!(s.on == c.on && s.at.distance(c.at) < 0.1, "{} vs {}", s.at, c.at);
        }
    }

    #[test]
    fn the_dam_breaks_late_in_the_round_and_the_client_sees_the_same_water() {
        let (mut server, mut client) = (World::new(7), World::new(7));
        (server.freeze_left, server.round_left) = (0.0, 164.0);
        for _ in 0..30 * crate::TICK_HZ {
            server.step();
        }
        follow(&mut client, &server);
        assert_eq!(client.dam, server.dam);
        let mid = server.map.width * 0.5;
        for x in [mid - 900.0, mid + 300.0, mid + 900.0] {
            let [s, c] = [&server, &client].map(|w| crate::water::water_at(&w.map, &w.water, x).expect("flooded"));
            assert!((s - c).abs() < 1.5, "{s} vs {c}");
        }
    }

    /// Server cost of a full 32-bot game. Run in release with `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn full_game_tick_cost() {
        use std::time::{Duration, Instant};
        let mut w = World::new(7);
        for i in 0..32 {
            w.add_player(&format!("bot{i}"), true);
        }
        let ticks = 60 * crate::TICK_HZ;
        let names = ["rules", "bots", "movement", "combat", "net"];
        let mut phase = [Duration::ZERO; 5];
        let (mut sim_max, mut tick_max, mut net_max) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        let (mut bullets_max, mut events, mut bytes) = (0, 0, 0);
        for _ in 0..ticks {
            let mut times = [Instant::now(); 6];
            w.events.clear();
            // rules::update keeps only 5 bots when nobody is human, so the bots count as humans there.
            w.soldiers.iter_mut().for_each(|s| s.is_bot = false);
            crate::rules::update(&mut w);
            w.soldiers.iter_mut().for_each(|s| s.is_bot = true);
            times[1] = Instant::now();
            crate::bots::think(&mut w);
            times[2] = Instant::now();
            crate::movement::step(&mut w);
            times[3] = Instant::now();
            crate::combat::step(&mut w);
            w.tick += 1;
            times[4] = Instant::now();

            let tick = w.tick as u32;
            let list: Vec<PlayerInfo> = w
                .soldiers
                .iter()
                .map(|s| PlayerInfo { id: s.id, name: s.name.clone(), team: s.team, kills: s.kills, deaths: s.deaths, score: s.score, is_bot: s.is_bot, rank: s.rank })
                .collect();
            bytes += encode_server(&ServerMsg::PlayerList(list)).len();
            if !w.events.is_empty() {
                bytes += encode_server(&ServerMsg::Events { tick, events: w.events.clone() }).len();
            }
            if tick.is_multiple_of(2) {
                for s in &w.soldiers {
                    bytes += encode_server(&ServerMsg::Snapshot(make_snapshot(&w, s.id, tick, 0))).len();
                }
            }
            times[5] = Instant::now();

            for p in 0..5 {
                phase[p] += times[p + 1] - times[p];
            }
            sim_max = sim_max.max(times[4] - times[0]);
            net_max = net_max.max(times[5] - times[4]);
            tick_max = tick_max.max(times[5] - times[0]);
            bullets_max = bullets_max.max(w.bullets.len());
            events += w.events.len();
        }
        assert_eq!(w.soldiers.len(), 32);
        let us = |d: Duration| d.as_secs_f64() * 1e6;
        let total: Duration = phase.iter().sum();
        for (name, d) in names.iter().zip(phase) {
            println!("{name:>9}: {:7.1} µs avg", us(d) / ticks as f64);
        }
        println!("sim avg {:.1} µs, max {:.1} µs", us(total - phase[4]) / ticks as f64, us(sim_max));
        println!("net avg {:.1} µs, max {:.1} µs, {} bytes/tick", us(phase[4]) / ticks as f64, us(net_max), bytes / ticks as usize);
        println!("tick avg {:.1} µs, max {:.1} µs", us(total) / ticks as f64, us(tick_max));
        println!("bullets alive max {bullets_max}, events/tick {:.2}, kills {}", events as f64 / ticks as f64, w.score[0] + w.score[1]);
    }

    #[test]
    fn bad_bytes_return_err_without_panic() {
        let w = busy_world();
        let valid = [
            encode_server(&ServerMsg::Snapshot(make_snapshot(&w, 1, 0, 0))),
            encode_server(&ServerMsg::Events { tick: 1, events: w.events.clone() }),
            encode_server(&ServerMsg::PlayerList(vec![PlayerInfo { id: 1, name: "x".into(), team: Team::Red, kills: 0, deaths: 0, score: 0, is_bot: false, rank: 1 }])),
            encode_client(&ClientMsg::Inputs { first_tick: 1, inputs: vec![Input::default(); 3] }),
            encode_client(&ClientMsg::Join { name: "name".into(), protocol: PROTOCOL }),
        ];
        for bytes in &valid {
            for n in 0..bytes.len() {
                assert!(decode_server(&bytes[..n]).is_err() || decode_client(&bytes[..n]).is_err());
            }
        }
        for n in 0..valid[0].len() {
            assert!(decode_server(&valid[0][..n]).is_err());
        }

        let mut rng = fastrand::Rng::with_seed(99);
        for _ in 0..5000 {
            let len = rng.usize(0..300);
            let junk: Vec<u8> = (0..len).map(|_| rng.u8(..)).collect();
            let _ = decode_server(&junk);
            let _ = decode_client(&junk);

            let mut bent = valid[rng.usize(..valid.len())].clone();
            for _ in 0..rng.usize(1..4) {
                let i = rng.usize(..bent.len());
                bent[i] = rng.u8(..);
            }
            let _ = decode_server(&bent);
            let _ = decode_client(&bent);
        }
        assert!(decode_server(&[4, 200, 1]).is_err());
        assert!(decode_server(&[3, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F]).is_err());
        assert!(decode_client(&[1, 3, 0xFF, 0xFE, 0xFD]).is_err());
    }
}

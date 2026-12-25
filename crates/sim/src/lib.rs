//! Game rules. Plain Rust, no engine: the server and the client run the same code.

pub mod artillery;
pub mod biome;
pub mod bots;
pub mod climb;
pub mod collapse;
pub mod combat;
pub mod dam;
pub mod decks;
pub mod drops;
pub mod emplacements;
pub mod grenades;
pub mod map;
pub mod melee;
pub mod movement;
pub mod net;
pub mod place;
pub mod rules;
pub mod shop;
pub mod squads;
pub mod train;
pub mod water;
pub mod weapons;
pub mod weather;
pub mod works;

pub use glam::Vec2;
pub use map::Map;
pub use weapons::{Mods, WeaponKind};

pub const TICK_HZ: u32 = 60;
pub const DT: f32 = 1.0 / TICK_HZ as f32;

pub type PlayerId = u32;

/// What one player wants this tick. This is all a client sends to the server.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Input {
    /// -1 left, 0 none, 1 right.
    pub move_x: i8,
    /// W: jump, or step onto stairs at their foot.
    pub jump: bool,
    pub crouch: bool,
    pub fire: bool,
    pub reload: bool,
    pub prone: bool,
    /// Shift held: run a little faster.
    pub sprint: bool,
    /// Right mouse held: aim down the sights. Tighter shots, a slow walk.
    pub aim_down: bool,
    /// Q: back to the last gun, or between primary and pistol. Acts on the press.
    pub switch_weapon: bool,
    /// Number key held: 1 primary, 2 pistol, 3 frag, 4 flashbang, 5 smoke. 0 for none. Acts on the press.
    /// A grenade key picks what Space throws.
    pub select: u8,
    /// Space held: wind up a grenade. Release throws it.
    pub throw: bool,
    /// V: hit with the rifle butt or the knife. In time with an enemy's swing it knocks the blow aside.
    pub melee: bool,
    /// E: hold next to a fallen teammate to revive, or press to take a gun from the ground.
    pub use_key: bool,
    /// World point the player aims at.
    pub aim: Vec2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Team {
    Red,
    Blue,
}

impl Team {
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn other(self) -> Team {
        match self {
            Team::Red => Team::Blue,
            Team::Blue => Team::Red,
        }
    }
}

/// What killed a soldier when no gun did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Grenade,
    Artillery,
    Bleeding,
    Drowned,
    /// A rifle butt.
    Butt,
    Knife,
    /// Under a falling house, chimney or tree.
    Crushed,
    /// Run over.
    Train,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitZone {
    Head,
    Torso,
    Legs,
}

#[derive(Clone, Debug)]
pub struct WeaponState {
    pub kind: WeaponKind,
    pub ammo: u16,
    /// Rounds carried outside the magazine. Supply points fill them up.
    pub spare: u16,
    /// Seconds left in the reload. 0 = not reloading.
    pub reload_left: f32,
    /// Seconds until the next shot.
    pub cooldown: f32,
    /// 0 cold, 1 overheated. Only guns with `heat_per_shot` get hot.
    pub heat: f32,
    /// Set at heat 1, cleared once cooled to `weapons::COOLED`. No shots while set.
    pub overheated: bool,
    /// Minigun barrel speed, 0 still, 1 fast enough to fire. Not sent to clients.
    pub spin: f32,
    pub mods: Mods,
}

impl WeaponState {
    pub fn new(kind: WeaponKind) -> Self {
        WeaponState { kind, ammo: kind.stats().mag, spare: kind.full_spare(), reload_left: 0.0, cooldown: 0.0, heat: 0.0, overheated: false, spin: 0.0, mods: Mods::NONE }
    }

    /// A full gun with the parts its owner picked for it.
    pub fn fitted(kind: WeaponKind, fits: &Fits) -> Self {
        WeaponState { mods: fits[kind as usize], ..WeaponState::new(kind) }
    }

    /// The numbers of the gun with its parts on.
    pub fn stats(&self) -> weapons::WeaponStats {
        let mut s = self.kind.stats();
        if self.mods.has(Mods::SIGHT) {
            s.spread *= 1.15;
            s.aimed *= 0.55;
        }
        if self.mods.has(Mods::BARREL) {
            s.range *= 1.35;
            s.bullet_speed *= 1.12;
            s.barrel += 5.0;
            s.carry -= 0.04;
        }
        if self.mods.has(Mods::GRIP) {
            s.kick *= 0.7;
            s.reload *= 1.1;
        }
        if self.mods.has(Mods::SUPPRESSOR) {
            s.range *= 0.75;
            s.barrel += 6.0;
        }
        s
    }

    /// Seconds a reload that starts now takes.
    pub fn reload_seconds(&self) -> f32 {
        let s = self.stats();
        if self.kind.shell_fed() {
            weapons::LOAD_OPEN + weapons::LOAD_CLOSE + self.shell_seconds() * (s.mag - self.ammo).min(self.spare) as f32
        } else if self.ammo > 0 && s.mag > 6 {
            s.reload * weapons::TOPPED_UP
        } else {
            s.reload
        }
    }

    pub fn shell_seconds(&self) -> f32 {
        let s = self.stats();
        (s.reload - weapons::LOAD_OPEN - weapons::LOAD_CLOSE) / s.mag as f32
    }

    /// Shells still to go in, with `reload_left` on the clock.
    pub fn shells_left(&self) -> u16 {
        ((self.reload_left - weapons::LOAD_CLOSE) / self.shell_seconds()).ceil().max(0.0) as u16
    }
}

/// The parts a player wants on each gun, indexed by `WeaponKind as usize`.
pub type Fits = [Mods; WeaponKind::EVERY.len()];

/// Enough that a fight takes several hits, so there is time to move to cover.
pub const MAX_HEALTH: f32 = 150.0;

/// Soldier body sizes. `pos` is the point between the feet.
pub const STAND_HEIGHT: f32 = 46.0;
pub const CROUCH_HEIGHT: f32 = 30.0;
pub const BODY_RADIUS: f32 = 9.0;
pub const HEAD_RADIUS: f32 = 7.0;
pub const PRONE_HEIGHT: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrenadeKind {
    Frag,
    Flash,
    Smoke,
}

impl GrenadeKind {
    /// In enum order, so `kind as usize` indexes it.
    pub const ALL: [GrenadeKind; 3] = [GrenadeKind::Frag, GrenadeKind::Flash, GrenadeKind::Smoke];

    pub fn name(self) -> &'static str {
        match self {
            GrenadeKind::Frag => "Frag grenade",
            GrenadeKind::Flash => "Flashbang",
            GrenadeKind::Smoke => "Smoke grenade",
        }
    }
}

/// A cloud from a smoke grenade. Nobody sees through it.
#[derive(Clone, Debug, PartialEq)]
pub struct Smoke {
    pub pos: Vec2,
    /// Seconds until it is gone.
    pub left: f32,
}

#[derive(Clone, Debug)]
pub struct Soldier {
    pub id: PlayerId,
    pub name: String,
    pub team: Team,
    pub is_bot: bool,
    pub pos: Vec2,
    pub vel: Vec2,
    pub grounded: bool,
    pub ground_normal: Vec2,
    pub crouching: bool,
    pub prone: bool,
    /// Seconds left of a roll. 0 = not rolling.
    pub roll_left: f32,
    /// Seconds until the next roll may start.
    pub roll_cooldown: f32,
    /// On the stairs along a back wall: no gravity and no walls, the feet follow the steps.
    pub on_stairs: bool,
    /// Aiming down the sights this tick. See `Input::aim_down`.
    pub aiming: bool,
    /// Climbing over or onto something. Hands and feet are busy until it ends.
    pub climb: Option<climb::Climb>,
    /// On a ladder: no gravity, no walls and no gun.
    pub on_ladder: bool,
    /// Seconds left of a slide. 0 = not sliding.
    pub slide_left: f32,
    /// Seconds left of getting down on the belly or up from it.
    pub settle: f32,
    /// Seconds left of a swing with the rifle butt or the knife. 0 = none.
    pub swing_left: f32,
    /// Seconds left off balance after a blow: no moves, no shots.
    pub stagger: f32,
    /// Seconds left in which a jump still works after leaving the ground.
    pub coyote_left: f32,
    /// Seconds left in which an early jump press fires on landing.
    pub jump_buffer: f32,
    /// +1 faces right, -1 faces left.
    pub facing: f32,
    /// Real aim angle in radians, recoil included.
    pub aim_angle: f32,
    /// Upward kick from recoil, in radians. Grows per shot, falls back over time.
    pub recoil: f32,
    pub health: f32,
    pub alive: bool,
    /// Joined and not spawned yet. Spawns on the next tick of a running round.
    pub new_joiner: bool,
    /// Seconds until a dead soldier may respawn.
    pub respawn_in: f32,
    /// The server has no input from this player for this tick. The soldier then waits instead of moving
    /// on an old input, so the client's prediction of its own soldier stays exact.
    pub input_missing: bool,
    pub weapon: WeaponState,
    /// The pistol. `weapon` stays the primary. A soldier without a primary has a pistol kind there too.
    pub secondary: WeaponState,
    /// True while the pistol is in hand.
    pub using_secondary: bool,
    /// The FOB gun this soldier mans. It stands in for the guns carried until the soldier leaves it.
    pub mount: Option<emplacements::Mount>,
    /// A grenade in hand in place of a gun, while Space winds it up.
    pub holding: Option<GrenadeKind>,
    /// The grenade Space throws, while the soldier has one.
    pub nade: GrenadeKind,
    /// Grenades carried, indexed by `GrenadeKind as usize`.
    pub grenades: [u8; 3],
    /// The free gear the player last picked. Every spawn hands it out again.
    pub kit: Kit,
    pub fits: Fits,
    /// Seconds the arm has been going back for a throw, up to `grenades::WINDUP_SECONDS`.
    pub grenade_charge: f32,
    /// Seconds the trigger has been held crouched with the LAW up. It fires at `weapons::LAW_AIM`.
    pub law_aim: f32,
    /// Seconds of blindness left from a flashbang.
    pub flashed: f32,
    /// Seconds the head has been under water, less while it is out.
    pub under_water: f32,
    /// The hand signal shown now and the seconds left of it.
    pub signal: squads::Signal,
    pub signal_left: f32,
    /// Seconds this fallen bot has waited for a mate on the way to it.
    pub waited: f32,
    /// Seconds of bleeding left.
    pub bleed: f32,
    /// Seconds left of limping from a hit in the legs.
    pub limp: f32,
    /// 0..1, how far a teammate got reviving this dead soldier.
    pub revive: f32,
    /// Kill-spree points, spent on artillery. See `rules::MAX_SPREE`.
    pub spree: u32,
    pub loadout: shop::Loadout,
    pub kills: u32,
    pub deaths: u32,
    /// Points for the scoreboard: kills, FOB captures and suppressed enemies.
    pub score: u32,
    /// The player's rank, sent by their own game. 0 for bots and unknown.
    pub rank: u16,
    /// How pinned down by near misses this soldier is. It pays the shooter at 1, then must fall below 1 to pay again.
    pub pinned: f32,
    pub last_attacker: Option<PlayerId>,
    pub input: Input,
    /// Input of the last tick, to find new presses.
    pub prev_input: Input,
    /// Set by the click that respawns. Fire is ignored until the button is let go, so that click does not shoot.
    pub fire_locked: bool,
    /// How many ticks in the past this player sees enemies. Its bullets hit them there. 0 offline and for bots.
    pub view_delay_ticks: u16,
}

impl Soldier {
    pub fn height(&self) -> f32 {
        if self.prone {
            PRONE_HEIGHT
        } else if self.crouching {
            CROUCH_HEIGHT
        } else {
            STAND_HEIGHT
        }
    }
    pub fn head_center(&self) -> Vec2 {
        if self.prone {
            return self.pos + Vec2::new(self.facing * 13.0, 8.0);
        }
        self.pos + Vec2::new(0.0, self.height() - HEAD_RADIUS)
    }
    /// Where the gun is held, the shoulder.
    pub fn shoulder(&self) -> Vec2 {
        if self.prone {
            return self.pos + Vec2::new(self.facing * 6.0, 8.0);
        }
        self.pos + Vec2::new(0.0, self.height() - 16.0)
    }
    pub fn aim_dir(&self) -> Vec2 {
        Vec2::from_angle(self.aim_angle)
    }
    pub fn muzzle(&self) -> Vec2 {
        self.shoulder() + self.aim_dir() * self.held().stats().barrel
    }
    /// The weapon in hand.
    pub fn held(&self) -> &WeaponState {
        if let Some(m) = &self.mount {
            &m.gun
        } else if self.using_secondary { &self.secondary } else { &self.weapon }
    }
    /// Both hands are on something else than the trigger.
    pub fn hands_busy(&self) -> bool {
        self.climb.is_some() || self.on_ladder || self.swing_left > 0.0 || self.stagger > 0.0
    }
    pub fn has_primary(&self) -> bool {
        !self.weapon.kind.is_secondary()
    }
    /// Drops the primary and grenades, as after a death.
    pub fn strip(&mut self) {
        self.weapon = WeaponState::new(WeaponKind::Pistol);
        self.secondary = WeaponState::new(WeaponKind::Pistol);
        self.using_secondary = true;
        self.holding = None;
        self.grenades = [0; 3];
    }
}

/// Free gear to spawn with. A pistol as primary means no primary, as in `Soldier::weapon`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kit {
    pub primary: WeaponKind,
    pub secondary: WeaponKind,
}

#[derive(Clone, Debug)]
pub struct Grenade {
    pub id: u32,
    pub owner: PlayerId,
    pub team: Team,
    pub pos: Vec2,
    pub vel: Vec2,
    /// Seconds until it explodes.
    pub fuse: f32,
    /// The launcher that fired it; `None` for a thrown hand grenade. Launched rounds burst on impact.
    pub weapon: Option<WeaponKind>,
    /// Launched rounds are frags.
    pub kind: GrenadeKind,
}

#[derive(Clone, Debug)]
pub struct Bullet {
    pub id: u32,
    pub owner: PlayerId,
    pub team: Team,
    pub kind: WeaponKind,
    pub pos: Vec2,
    pub vel: Vec2,
    pub damage: f32,
    /// Seconds left before it disappears.
    pub life: f32,
    /// The shooter's `view_delay_ticks` when it fired.
    pub view_delay_ticks: u16,
    /// Seconds of flight in which it hits in full.
    pub full_for: f32,
}

/// Things that happened this tick. Clients use them for effects and sounds.
#[derive(Clone, Debug)]
pub enum Event {
    Shot { shooter: PlayerId, muzzle: Vec2, dir: Vec2, weapon: WeaponKind },
    Impact { pos: Vec2, normal: Vec2, weapon: WeaponKind },
    Hit { victim: PlayerId, attacker: PlayerId, pos: Vec2, dir: Vec2, zone: HitZone, damage: f32 },
    Bleed { victim: PlayerId, pos: Vec2 },
    Killed { victim: PlayerId, killer: Option<PlayerId>, weapon: Option<WeaponKind>, zone: Option<HitZone>, cause: Option<Cause>, pos: Vec2, vel: Vec2 },
    Spawned { id: PlayerId, pos: Vec2 },
    ReloadStarted { id: PlayerId },
    Jumped { id: PlayerId },
    Landed { id: PlayerId, speed: f32 },
    Rolled { id: PlayerId },
    /// A climb started. `hand` is where the hands go down on the edge.
    Vaulted { id: PlayerId, hand: Vec2 },
    Slid { id: PlayerId },
    /// A swing with the rifle butt or the knife started.
    Swung { id: PlayerId },
    /// A blow landed.
    Struck { by: PlayerId, victim: PlayerId, pos: Vec2, dir: f32, knife: bool },
    /// A blow met another one and was knocked aside.
    Clashed { pos: Vec2 },
    WeaponSwitched { id: PlayerId, secondary: bool },
    GrenadeThrown { id: PlayerId, pos: Vec2 },
    GrenadeBounced { pos: Vec2, speed: f32 },
    Explosion { owner: PlayerId, pos: Vec2 },
    Flashbang { pos: Vec2 },
    SmokePopped { pos: Vec2 },
    /// A hand grenade went off under water: no blast, no flash, no cloud, only water thrown up.
    Doused { pos: Vec2, kind: GrenadeKind },
    GunPickedUp { id: PlayerId },
    /// A team took a FOB.
    Captured { fob: u8, team: Team },
    /// Enough near misses from `by` pinned `victim` down.
    Suppressed { by: PlayerId, victim: PlayerId },
    /// A spectator called artillery. It lands after `artillery::FALL_SECONDS`.
    StrikeCalled { pos: Vec2 },
    StrikeLanded { pos: Vec2 },
    RoundOver { winner: Team },
}

/// At the round start soldiers may only aim.
pub fn frozen(input: Input) -> Input {
    Input { aim: input.aim, ..Input::default() }
}

/// The playable part of the map. Always the whole map.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub left: f32,
    pub right: f32,
    pub target_left: f32,
    pub target_right: f32,
}

pub struct World {
    pub tick: u64,
    pub map: Map,
    /// Water depth over each column of `map.ground`.
    pub water: Vec<f32>,
    /// Only in the rail yard.
    pub train: Option<train::Train>,
    /// Only at the dam.
    pub dam: Option<dam::Dam>,
    /// The flag each team picked after its round wins. By `Team::index`.
    pub banners: [rules::Banner; 2],
    /// Who may pick the winners' flag now: from a round win until the next round starts.
    pub maker: Option<PlayerId>,
    pub soldiers: Vec<Soldier>,
    pub bullets: Vec<Bullet>,
    pub grenades: Vec<Grenade>,
    pub smokes: Vec<Smoke>,
    pub spectators: Vec<artillery::Spectator>,
    pub strikes: Vec<artillery::Strike>,
    /// Seconds until the next stray shell.
    pub stray_in: f32,
    /// Houses, chimneys and trees on their way down.
    pub pending: Vec<collapse::Pending>,
    pub drops: Vec<drops::DroppedGun>,
    /// The fixed guns of the FOBs, `emplacements::COUNT` of them.
    pub emplacements: Vec<emplacements::Emplacement>,
    pub events: Vec<Event>,
    pub bounds: Bounds,
    /// Rounds won this match per team, indexed by `Team::index`.
    pub score: [u32; 2],
    /// The team that starts on the left. The teams swap sides at the half.
    pub attackers: Team,
    /// Seconds left of the round start, when nobody can move or shoot.
    pub freeze_left: f32,
    /// Seconds left in the round. Then the team with more round points wins.
    pub round_left: f32,
    /// Red and Blue round points, from holding more FOBs than the enemy. `rules::ROUND_POINTS` wins the round.
    pub round_points: [f32; 2],
    /// Who holds each FOB, left to right: 1 Red, -1 Blue, between while it changes hands.
    pub territory: [f32; rules::FOBS],
    /// The team that last took each FOB, until the enemy makes it neutral.
    pub taken: [Option<Team>; rules::FOBS],
    /// Seconds left of the pause after a round. 0 = the round runs.
    pub round_over_in: f32,
    pub rng: fastrand::Rng,
    pub next_id: u32,
    pub bot_brains: std::collections::HashMap<PlayerId, bots::Brain>,
    pub squads: Vec<squads::Squad>,
    /// Where a soldier can hide, for the bots.
    pub cover: squads::Cover,
    /// Soldier poses of the last ticks, oldest first, for lag compensation.
    pub history: std::collections::VecDeque<(u64, Vec<combat::Pose>)>,
}

impl World {
    pub fn new(seed: u64) -> World {
        let map = Map::generate(seed);
        let guns = emplacements::build(&map);
        let bounds = Bounds { left: 0.0, right: map.width, target_left: 0.0, target_right: map.width };
        let rng = fastrand::Rng::with_seed(seed);
        World {
            tick: 0,
            water: water::initial_depth(&map),
            train: map.track.map(|_| train::Train::default()),
            dam: dam::of(&map),
            banners: Default::default(),
            maker: None,
            map,
            soldiers: Vec::new(),
            bullets: Vec::new(),
            grenades: Vec::new(),
            smokes: Vec::new(),
            spectators: Vec::new(),
            strikes: Vec::new(),
            stray_in: artillery::FIRST_STRAY,
            pending: Vec::new(),
            drops: Vec::new(),
            emplacements: guns,
            events: Vec::new(),
            bounds,
            score: [0, 0],
            attackers: Team::Red,
            freeze_left: rules::FREEZE_SECONDS,
            round_left: rules::ROUND_SECONDS,
            round_points: [0.0; 2],
            territory: [0.0; rules::FOBS],
            taken: [None; rules::FOBS],
            round_over_in: 0.0,
            rng,
            next_id: 1,
            bot_brains: std::collections::HashMap::new(),
            squads: Vec::new(),
            cover: squads::Cover::default(),
            history: std::collections::VecDeque::new(),
        }
    }

    pub fn soldier(&self, id: PlayerId) -> Option<&Soldier> {
        self.soldiers.iter().find(|s| s.id == id)
    }

    pub fn soldier_mut(&mut self, id: PlayerId) -> Option<&mut Soldier> {
        self.soldiers.iter_mut().find(|s| s.id == id)
    }

    /// Adds a player to the smaller team. They spawn on the next tick.
    pub fn add_player(&mut self, name: &str, is_bot: bool) -> PlayerId {
        let id = self.next_id;
        self.next_id += 1;
        let reds = self.soldiers.iter().filter(|s| s.team == Team::Red).count();
        let team = if reds * 2 <= self.soldiers.len() { Team::Red } else { Team::Blue };
        let loadout = if is_bot { shop::bot_loadout(id) } else { shop::Loadout::default() };
        let pistol = WeaponState::new(WeaponKind::Pistol);
        self.soldiers.push(Soldier {
            id,
            name: name.to_string(),
            team,
            is_bot,
            pos: Vec2::ZERO,
            vel: Vec2::ZERO,
            grounded: false,
            ground_normal: Vec2::Y,
            crouching: false,
            prone: false,
            roll_left: 0.0,
            roll_cooldown: 0.0,
            on_stairs: false,
            aiming: false,
            climb: None,
            on_ladder: false,
            slide_left: 0.0,
            settle: 0.0,
            swing_left: 0.0,
            stagger: 0.0,
            coyote_left: 0.0,
            jump_buffer: 0.0,
            facing: 1.0,
            aim_angle: 0.0,
            recoil: 0.0,
            health: 0.0,
            alive: false,
            new_joiner: true,
            respawn_in: 0.0,
            input_missing: false,
            weapon: pistol.clone(),
            secondary: pistol,
            using_secondary: true,
            mount: None,
            holding: None,
            nade: GrenadeKind::Frag,
            grenades: [0; 3],
            kit: Kit { primary: WeaponKind::Pistol, secondary: WeaponKind::Pistol },
            fits: Default::default(),
            grenade_charge: 0.0,
            law_aim: 0.0,
            flashed: 0.0,
            under_water: 0.0,
            signal: squads::Signal::None,
            signal_left: 0.0,
            waited: 0.0,
            bleed: 0.0,
            limp: 0.0,
            revive: 0.0,
            spree: 0,
            loadout,
            kills: 0,
            deaths: 0,
            score: 0,
            rank: 0,
            last_attacker: None,
            pinned: 0.0,
            input: Input::default(),
            prev_input: Input::default(),
            fire_locked: false,
            view_delay_ticks: 0,
        });
        id
    }

    pub fn remove_player(&mut self, id: PlayerId) {
        self.soldiers.retain(|s| s.id != id);
        self.spectators.retain(|s| s.id != id);
    }

    pub fn set_input(&mut self, id: PlayerId, input: Input) {
        if let Some(s) = self.soldier_mut(id) {
            s.input = input;
        }
    }

    /// Moves the train and the flood on for the tick between two snapshots.
    pub fn coast(&mut self) {
        if self.freeze_left <= 0.0 && self.round_over_in <= 0.0 {
            train::advance(self, DT);
            dam::advance(self, DT);
        }
    }

    /// Advances the game by one tick of `DT` seconds.
    pub fn step(&mut self) {
        self.events.clear();
        rules::update(self);
        bots::think(self);
        if self.freeze_left > 0.0 {
            for s in &mut self.soldiers {
                s.input = frozen(s.input);
            }
        }
        for s in &mut self.soldiers {
            s.fire_locked &= s.input.fire;
            s.input.fire &= !s.fire_locked;
        }
        train::step(self);
        movement::step(self);
        combat::step(self);
        melee::step(self);
        grenades::step(self);
        artillery::step(self);
        collapse::step(self);
        water::update(self);
        dam::step(self);
        drops::step(self);
        emplacements::step(self);
        for s in &mut self.soldiers {
            s.prev_input = s.input;
        }
        self.tick += 1;
    }
}

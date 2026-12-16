//! Game rules. Plain Rust, no engine: the server and the client run the same code.

pub mod bots;
pub mod combat;
pub mod grenades;
pub mod map;
pub mod movement;
pub mod net;
pub mod rules;
pub mod shop;
pub mod weapons;

pub use glam::Vec2;
pub use map::Map;
pub use weapons::WeaponKind;

pub const TICK_HZ: u32 = 60;
pub const DT: f32 = 1.0 / TICK_HZ as f32;

pub type PlayerId = u32;

/// What one player wants this tick. This is all a client sends to the server.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Input {
    /// -1 left, 0 none, 1 right.
    pub move_x: i8,
    pub jump: bool,
    pub jet: bool,
    pub crouch: bool,
    pub fire: bool,
    pub reload: bool,
    pub prone: bool,
    /// Q: swaps between primary and pistol. Acts on the press.
    pub switch_weapon: bool,
    /// Space: hold to wind up a grenade, release to throw it.
    pub grenade: bool,
    /// Enter or a click while dead: come back once the respawn timer is done.
    pub respawn: bool,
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
    /// Seconds left in the reload. 0 = not reloading.
    pub reload_left: f32,
    /// Seconds until the next shot.
    pub cooldown: f32,
}

impl WeaponState {
    pub fn new(kind: WeaponKind) -> Self {
        WeaponState { kind, ammo: kind.stats().mag, reload_left: 0.0, cooldown: 0.0 }
    }
}

/// Soldier body sizes. `pos` is the point between the feet.
pub const STAND_HEIGHT: f32 = 46.0;
pub const CROUCH_HEIGHT: f32 = 30.0;
pub const BODY_RADIUS: f32 = 9.0;
pub const HEAD_RADIUS: f32 = 7.0;
pub const PRONE_HEIGHT: f32 = 14.0;
pub const GRENADES_PER_LIFE: u8 = 2;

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
    /// Seconds left of a backflip. 0 = not flipping.
    pub flip_left: f32,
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
    pub respawn_in: f32,
    /// A killed player waits for their own respawn press. Bots and new rounds respawn at once.
    pub awaits_respawn_press: bool,
    /// The server has no input from this player for this tick. The soldier then waits instead of moving
    /// on an old input, so the client's prediction of its own soldier stays exact.
    pub input_missing: bool,
    pub jet_fuel: f32,
    pub weapon: WeaponState,
    /// The pistol. `weapon` stays the primary.
    pub secondary: WeaponState,
    /// True while the pistol is in hand.
    pub using_secondary: bool,
    pub grenades: u8,
    /// Seconds the grenade key has been held, up to `grenades::WINDUP_SECONDS`.
    pub grenade_charge: f32,
    /// Seconds of bleeding left.
    pub bleed: f32,
    pub money: u32,
    pub loadout: shop::Loadout,
    pub kills: u32,
    pub deaths: u32,
    pub last_attacker: Option<PlayerId>,
    pub input: Input,
    /// Input of the last tick, to find new presses.
    pub prev_input: Input,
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
        self.pos + Vec2::new(0.0, self.height() - HEAD_RADIUS)
    }
    /// Where the gun is held, the shoulder.
    pub fn shoulder(&self) -> Vec2 {
        self.pos + Vec2::new(0.0, self.height() - 16.0)
    }
    pub fn aim_dir(&self) -> Vec2 {
        Vec2::from_angle(self.aim_angle)
    }
    pub fn muzzle(&self) -> Vec2 {
        self.shoulder() + self.aim_dir() * self.held().kind.stats().barrel
    }
    /// The weapon in hand.
    pub fn held(&self) -> &WeaponState {
        if self.using_secondary { &self.secondary } else { &self.weapon }
    }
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
}

/// One capture flag. `flags[Team::index]` belongs to that team.
#[derive(Clone, Debug)]
pub struct Flag {
    pub team: Team,
    pub home: Vec2,
    pub pos: Vec2,
    pub carrier: Option<PlayerId>,
    /// Seconds a dropped flag still lies before it goes home. 0 = at home or carried.
    pub return_in: f32,
}

pub(crate) fn home_flags(map: &Map) -> [Flag; 2] {
    [Team::Red, Team::Blue].map(|team| {
        let home = map.flag_spots[team.index()];
        Flag { team, home, pos: home, carrier: None, return_in: 0.0 }
    })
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
}

/// Things that happened this tick. Clients use them for effects and sounds.
#[derive(Clone, Debug)]
pub enum Event {
    Shot { shooter: PlayerId, muzzle: Vec2, dir: Vec2, weapon: WeaponKind },
    Impact { pos: Vec2, normal: Vec2, weapon: WeaponKind },
    Hit { victim: PlayerId, attacker: PlayerId, pos: Vec2, dir: Vec2, zone: HitZone, damage: f32 },
    Bleed { victim: PlayerId, pos: Vec2 },
    Killed { victim: PlayerId, killer: Option<PlayerId>, weapon: Option<WeaponKind>, zone: Option<HitZone>, pos: Vec2, vel: Vec2 },
    Spawned { id: PlayerId, pos: Vec2 },
    ReloadStarted { id: PlayerId },
    Jumped { id: PlayerId },
    Landed { id: PlayerId, speed: f32 },
    Rolled { id: PlayerId },
    Flipped { id: PlayerId },
    WeaponSwitched { id: PlayerId, secondary: bool },
    GrenadeThrown { id: PlayerId, pos: Vec2 },
    GrenadeBounced { pos: Vec2, speed: f32 },
    Explosion { owner: PlayerId, pos: Vec2 },
    FlagTaken { flag: Team, by: PlayerId },
    FlagDropped { flag: Team, pos: Vec2 },
    FlagReturned { flag: Team },
    FlagCaptured { flag: Team, by: PlayerId },
    RoundOver { winner: Option<Team> },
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
    pub soldiers: Vec<Soldier>,
    pub bullets: Vec<Bullet>,
    pub grenades: Vec<Grenade>,
    pub flags: [Flag; 2],
    pub events: Vec<Event>,
    pub bounds: Bounds,
    /// Flag captures this round per team, indexed by `Team::index`.
    pub score: [u32; 2],
    /// Seconds left in the round.
    pub round_left: f32,
    /// Seconds left of the pause after a round. 0 = the round runs.
    pub round_over_in: f32,
    pub rng: fastrand::Rng,
    pub next_id: u32,
    pub bot_brains: std::collections::HashMap<PlayerId, bots::Brain>,
    /// Soldier poses of the last ticks, oldest first, for lag compensation.
    pub history: std::collections::VecDeque<(u64, Vec<combat::Pose>)>,
}

impl World {
    pub fn new(seed: u64) -> World {
        let map = Map::generate(seed);
        let bounds = Bounds { left: 0.0, right: map.width, target_left: 0.0, target_right: map.width };
        let flags = home_flags(&map);
        World {
            tick: 0,
            map,
            soldiers: Vec::new(),
            bullets: Vec::new(),
            grenades: Vec::new(),
            flags,
            events: Vec::new(),
            bounds,
            score: [0, 0],
            round_left: rules::ROUND_SECONDS,
            round_over_in: 0.0,
            rng: fastrand::Rng::with_seed(seed),
            next_id: 1,
            bot_brains: std::collections::HashMap::new(),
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
            flip_left: 0.0,
            coyote_left: 0.0,
            jump_buffer: 0.0,
            facing: 1.0,
            aim_angle: 0.0,
            recoil: 0.0,
            health: 0.0,
            alive: false,
            respawn_in: 0.0,
            awaits_respawn_press: false,
            input_missing: false,
            jet_fuel: 1.0,
            weapon: WeaponState::new(loadout.primary),
            secondary: WeaponState::new(loadout.secondary),
            using_secondary: false,
            grenades: 0,
            grenade_charge: 0.0,
            bleed: 0.0,
            money: 0,
            loadout,
            kills: 0,
            deaths: 0,
            last_attacker: None,
            input: Input::default(),
            prev_input: Input::default(),
            view_delay_ticks: 0,
        });
        id
    }

    pub fn remove_player(&mut self, id: PlayerId) {
        self.soldiers.retain(|s| s.id != id);
    }

    pub fn set_input(&mut self, id: PlayerId, input: Input) {
        if let Some(s) = self.soldier_mut(id) {
            s.input = input;
        }
    }

    /// Advances the game by one tick of `DT` seconds.
    pub fn step(&mut self) {
        self.events.clear();
        rules::update(self);
        bots::think(self);
        movement::step(self);
        combat::step(self);
        grenades::step(self);
        for s in &mut self.soldiers {
            s.prev_input = s.input;
        }
        self.tick += 1;
    }
}

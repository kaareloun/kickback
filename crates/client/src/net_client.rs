use std::collections::VecDeque;

use bevy::prelude::*;
use kickback_sim::net::{self, ClientMsg, PlayerInfo, ServerMsg};
use kickback_sim::{DT, Fits, Input, WeaponKind, World, movement};

use crate::{LocalPlayer, PrevPositions, Sim, SimEvent, TickSet};

/// Above this prediction error the local soldier jumps to the server's answer instead of easing there.
const SNAP_DISTANCE: f32 = 48.0;
/// Part of a small prediction error kept after each snapshot, so the soldier eases to the server's answer.
const KEEP_ERROR: f32 = 0.8;
const SENT_INPUTS: usize = 3;
const INPUT_HISTORY: usize = 128;

/// `--connect ws://host:7777 [--name Kaarel]` (in the browser: `?connect=ws://host:7777&name=Kaarel`)
/// plays on a server at once. Else the menu's Play joins `transport::server_url()`.
pub struct NetClientPlugin;

/// Exists only when playing online.
#[derive(Resource, Default)]
pub struct NetStatus {
    pub ping_ms: u32,
    pub connected: bool,
    pub spectating: bool,
}

/// A shop or menu message for the server. Ignored offline.
#[derive(Message, Clone, Debug)]
pub struct ToServer(pub ClientMsg);

enum Incoming {
    Msg(ServerMsg),
    Closed(String),
}

#[derive(Resource, Default)]
struct Net {
    next_seq: u32,
    /// Inputs by sequence number, oldest first. The server acks them in each snapshot.
    sent: VecDeque<(u32, Input)>,
    players: Vec<PlayerInfo>,
    last_ping: f32,
    /// The rank last told to the server.
    rank_sent: u16,
    fits_sent: Fits,
}

impl Plugin for NetClientPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<ToServer>()
            .add_systems(FixedUpdate, net_tick.in_set(TickSet::Step).run_if(resource_exists::<NetStatus>));
        #[cfg(feature = "menu")]
        app.add_systems(Update, join_from_menu.run_if(resource_exists_and_changed::<crate::menu::JoinRequest>));
        if let Some((url, name)) = transport::connect_args() {
            connect(app.world_mut(), &url, name, false);
        }
    }
}

fn connect(ecs: &mut bevy::ecs::world::World, url: &str, name: String, spectating: bool) {
    info!("connecting to {url}");
    let join = net::encode_client(&if spectating { ClientMsg::Spectate { name, protocol: net::PROTOCOL } } else { ClientMsg::Join { name, protocol: net::PROTOCOL } });
    ecs.insert_non_send(transport::open(url, join));
    ecs.insert_resource(NetStatus { spectating, ..default() });
    ecs.insert_resource(Net::default());
}

#[cfg(feature = "menu")]
fn join_from_menu(ecs: &mut bevy::ecs::world::World) {
    let request = ecs.resource::<crate::menu::JoinRequest>().clone();
    // Switching between playing and spectating joins again with a new connection.
    if ecs.get_resource::<NetStatus>().is_some_and(|s| s.spectating == request.spectate) {
        return;
    }
    let url = transport::connect_args().map_or_else(transport::server_url, |(url, _)| url);
    connect(ecs, &url, request.name, request.spectate);
}

/// Back to the offline game, and to the menu so the player sees why.
fn disconnect(ecs: &mut bevy::ecs::world::World) {
    ecs.remove_non_send::<transport::Conn>();
    ecs.remove_resource::<Net>();
    let was_joined = ecs.remove_resource::<NetStatus>().is_some_and(|s| s.connected);
    if was_joined {
        let mut world = World::new(fastrand::u64(..));
        let me = world.add_player("You", false);
        ecs.insert_resource(Sim(world));
        ecs.insert_resource(LocalPlayer(me));
    }
    #[cfg(feature = "menu")]
    {
        let notice = if was_joined { "Lost the server" } else { "Server not reachable" };
        ecs.insert_resource(crate::menu::MenuNotice(notice.into()));
        ecs.resource_mut::<crate::menu::MenuOpen>().0 = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn net_tick(
    conn: NonSend<transport::Conn>,
    mut net: ResMut<Net>,
    mut status: ResMut<NetStatus>,
    mut sim: ResMut<Sim>,
    mut me: ResMut<LocalPlayer>,
    mut prev: ResMut<PrevPositions>,
    mut events: MessageWriter<SimEvent>,
    mut outbox: MessageReader<ToServer>,
    profile: Res<crate::progress::Profile>,
    time: Res<Time<Real>>,
    mut commands: Commands,
) {
    let world = &mut sim.0;
    let now_ms = time.elapsed().as_millis() as u32;
    prev.0 = world.soldiers.iter().map(|s| (s.id, s.pos)).collect();

    let mut snapshot = None;
    while let Ok(msg) = conn.rx.try_recv() {
        match msg {
            Incoming::Msg(ServerMsg::Welcome { your_id, seed, .. }) => {
                info!("joined as player {your_id}");
                *world = World::new(seed);
                me.0 = your_id;
                status.connected = true;
            }
            Incoming::Msg(ServerMsg::Snapshot(mut snap)) => {
                // Only the newest snapshot is applied, but the server sends each terrain hit, water and banner
                // update once. The older one hands them on, or the ground here stops matching the server's.
                if let Some(old) = snapshot.take().filter(|old: &net::Snapshot| old.map_seed == snap.map_seed) {
                    let keep = (snap.hits_from.saturating_sub(old.hits_from) as usize).min(old.hits.len());
                    snap.hits = old.hits[..keep].iter().copied().chain(snap.hits).collect();
                    snap.hits_from = old.hits_from;
                    if snap.water.is_empty() {
                        snap.water = old.water;
                    }
                    if snap.banners.is_none() {
                        snap.banners = old.banners;
                    }
                }
                snapshot = Some(snap);
            }
            Incoming::Msg(ServerMsg::Events { events: list, .. }) => {
                events.write_batch(list.into_iter().map(SimEvent));
            }
            Incoming::Msg(ServerMsg::PlayerList(list)) => net.players = list,
            Incoming::Msg(ServerMsg::Pong { t }) => status.ping_ms = now_ms.wrapping_sub(t),
            Incoming::Closed(reason) => {
                warn!("disconnected: {reason}");
                commands.queue(disconnect);
                return;
            }
        }
    }
    if !status.connected {
        return;
    }

    world.coast();
    let id = me.0;
    // Read before the snapshot: apply_snapshot overwrites the soldier with the server's.
    let input = world.soldier(id).map(|s| s.input);
    if let Some(input) = input {
        net.next_seq += 1;
        let seq = net.next_seq;
        net.sent.push_back((seq, input));
        if net.sent.len() > INPUT_HISTORY {
            net.sent.pop_front();
        }
        let n = net.sent.len().min(SENT_INPUTS);
        let inputs = net.sent.iter().skip(net.sent.len() - n).map(|(_, i)| *i).collect();
        conn.send(net::encode_client(&ClientMsg::Inputs { first_tick: seq + 1 - n as u32, inputs }));
    }
    for msg in outbox.read() {
        conn.send(net::encode_client(&msg.0));
    }
    let rank = crate::progress::rank(profile.xp).0 as u16;
    if net.rank_sent != rank {
        net.rank_sent = rank;
        conn.send(net::encode_client(&ClientMsg::Rank { rank }));
    }
    for weapon in WeaponKind::EVERY {
        let mods = profile.fits[weapon as usize];
        if net.fits_sent[weapon as usize] != mods {
            net.fits_sent[weapon as usize] = mods;
            conn.send(net::encode_client(&ClientMsg::Fit { weapon, mods }));
        }
    }
    if time.elapsed_secs() - net.last_ping >= 1.0 {
        net.last_ping = time.elapsed_secs();
        conn.send(net::encode_client(&ClientMsg::Ping { t: now_ms }));
    }

    match snapshot {
        Some(snap) => {
            // The replay below ends on this tick's input, so the prediction to compare must include it too.
            if let Some(input) = input {
                world.set_input(id, input);
                movement::step_one(world, id);
            }
            let predicted = world.soldier(id).map(|s| s.pos);
            net::apply_snapshot(world, &snap);
            // The replay must see new key presses against the input before it, as the server did.
            let acked = net.sent.iter().find(|(seq, _)| *seq == snap.last_input_tick_for_you).map(|(_, i)| *i);
            if let (Some(acked), Some(s)) = (acked, world.soldier_mut(id)) {
                s.prev_input = acked;
            }
            for s in &mut world.soldiers {
                if let Some(p) = net.players.iter().find(|p| p.id == s.id) {
                    s.name.clone_from(&p.name);
                    (s.kills, s.deaths, s.score, s.rank) = (p.kills, p.deaths, p.score, p.rank);
                }
            }
            for (_, input) in net.sent.iter().filter(|(seq, _)| *seq > snap.last_input_tick_for_you) {
                world.set_input(id, *input);
                movement::step_one(world, id);
            }
            if let (Some(old), Some(s)) = (predicted, world.soldier_mut(id)) {
                let error = old - s.pos;
                if error.length() < SNAP_DISTANCE {
                    s.pos += error * KEEP_ERROR;
                }
            }
        }
        // Snapshots come every other tick. In between, others move on their last velocity.
        None => {
            for s in world.soldiers.iter_mut().filter(|s| s.alive && s.id != id) {
                movement::coast(s);
            }
            for b in &mut world.bullets {
                b.pos += b.vel * DT;
            }
            if let Some(input) = input {
                world.set_input(id, input);
                movement::step_one(world, id);
            }
        }
    }
    if let Some(input) = input {
        world.set_input(id, input);
    }
    // Only the server's events count; the prediction's own would play twice.
    world.events.clear();
}

/// Asks the server that Play joins for its leaderboard: one `table\tpoints\tkills\tname` line per row.
#[cfg(feature = "menu")]
pub fn fetch_board() -> std::sync::mpsc::Receiver<String> {
    let url = transport::connect_args().map_or_else(transport::server_url, |(url, _)| url);
    let base = url.strip_suffix("/ws").unwrap_or(url.trim_end_matches('/'));
    transport::fetch_text(&format!("{base}/leaderboard"))
}

#[cfg(not(target_arch = "wasm32"))]
mod transport {
    use std::sync::mpsc;

    use futures_util::{SinkExt, StreamExt};
    use kickback_sim::net;
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
    use tokio_tungstenite::tungstenite::Message;

    use super::Incoming;

    pub struct Conn {
        out: UnboundedSender<Vec<u8>>,
        pub rx: mpsc::Receiver<Incoming>,
    }

    impl Conn {
        pub fn send(&self, bytes: Vec<u8>) {
            let _ = self.out.send(bytes);
        }
    }

    pub fn connect_args() -> Option<(String, String)> {
        let args: Vec<String> = std::env::args().collect();
        let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
        Some((value("--connect")?, value("--name").unwrap_or_default()))
    }

    #[cfg(feature = "menu")]
    pub fn server_url() -> String {
        std::env::var("KICKBACK_SERVER").unwrap_or_else(|_| "wss://kickback.kaarel.dev/ws".into())
    }

    pub fn open(url: &str, join: Vec<u8>) -> Conn {
        let (out, out_rx) = unbounded_channel();
        let (tx, rx) = mpsc::channel();
        let url = url.to_string();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
            let reason = runtime.block_on(run(&url, join, out_rx, &tx));
            let _ = tx.send(Incoming::Closed(reason));
        });
        Conn { out, rx }
    }

    /// The first text message on a WebSocket, then it closes.
    #[cfg(feature = "menu")]
    pub fn fetch_text(url: &str) -> mpsc::Receiver<String> {
        let (tx, rx) = mpsc::channel();
        let url = url.to_string();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
            runtime.block_on(async {
                let Ok((mut ws, _)) = tokio_tungstenite::connect_async(&url).await else { return };
                while let Some(Ok(msg)) = ws.next().await {
                    if let Message::Text(text) = msg {
                        let _ = tx.send(text.to_string());
                        return;
                    }
                }
            });
        });
        rx
    }

    /// Returns why the connection ended.
    async fn run(url: &str, join: Vec<u8>, mut out: UnboundedReceiver<Vec<u8>>, tx: &mpsc::Sender<Incoming>) -> String {
        let ws = match tokio_tungstenite::connect_async(url).await {
            Ok((ws, _)) => ws,
            Err(e) => return format!("cannot connect to {url}: {e}"),
        };
        let (mut sink, mut stream) = ws.split();
        if let Err(e) = sink.send(Message::binary(join)).await {
            return e.to_string();
        }
        loop {
            tokio::select! {
                bytes = out.recv() => {
                    let Some(bytes) = bytes else { return "game closed".into() };
                    if let Err(e) = sink.send(Message::binary(bytes)).await {
                        return e.to_string();
                    }
                }
                msg = stream.next() => match msg {
                    Some(Ok(Message::Binary(bytes))) => match net::decode_server(&bytes) {
                        Ok(msg) => {
                            if tx.send(Incoming::Msg(msg)).is_err() {
                                return "game closed".into();
                            }
                        }
                        Err(_) => bevy::log::warn!("skipped a server message this client cannot read"),
                    },
                    Some(Ok(Message::Close(Some(frame)))) => return format!("server closed: {}", frame.reason),
                    Some(Ok(Message::Close(None))) | None => return "server closed the connection".into(),
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return e.to_string(),
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod transport {
    use std::sync::mpsc;

    use kickback_sim::net;
    use wasm_bindgen::{JsCast, closure::Closure};
    use web_sys::{BinaryType, CloseEvent, MessageEvent, UrlSearchParams, WebSocket};

    use super::Incoming;

    pub struct Conn {
        ws: Option<WebSocket>,
        pub rx: mpsc::Receiver<Incoming>,
    }

    impl Conn {
        pub fn send(&self, bytes: Vec<u8>) {
            if let Some(ws) = &self.ws
                && ws.ready_state() == WebSocket::OPEN
            {
                let _ = ws.send_with_u8_array(&bytes);
            }
        }
    }

    /// A new join replaces the connection. The old socket must close, or its soldier stays on the server.
    impl Drop for Conn {
        fn drop(&mut self) {
            if let Some(ws) = &self.ws {
                let _ = ws.close();
            }
        }
    }

    pub fn connect_args() -> Option<(String, String)> {
        let search = web_sys::window()?.location().search().ok()?;
        let params = UrlSearchParams::new_with_str(&search).ok()?;
        Some((params.get("connect")?, params.get("name").unwrap_or_default()))
    }

    /// A game server serves the page at /play/ and runs the game on the same host and port.
    /// Served from anywhere else (a game portal), the page plays on the live server.
    #[cfg(feature = "menu")]
    pub fn server_url() -> String {
        let location = web_sys::window().expect("browser window").location();
        if !location.pathname().is_ok_and(|p| p.starts_with("/play")) {
            return "wss://kickback.kaarel.dev/ws".into();
        }
        let scheme = if location.protocol().is_ok_and(|p| p == "https:") { "wss" } else { "ws" };
        format!("{scheme}://{}/ws", location.host().unwrap_or_default())
    }

    /// The first text message on a WebSocket, then it closes.
    #[cfg(feature = "menu")]
    pub fn fetch_text(url: &str) -> mpsc::Receiver<String> {
        let (tx, rx) = mpsc::channel();
        let Ok(ws) = WebSocket::new(url) else { return rx };
        let socket = ws.clone();
        let onmessage = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            if let Some(text) = e.data().as_string() {
                let _ = tx.send(text);
                let _ = socket.close();
            }
        });
        ws.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
        onmessage.forget();
        rx
    }

    pub fn open(url: &str, join: Vec<u8>) -> Conn {
        let (tx, rx) = mpsc::channel();
        let ws = match WebSocket::new(url) {
            Ok(ws) => ws,
            Err(e) => {
                let _ = tx.send(Incoming::Closed(format!("cannot connect to {url}: {e:?}")));
                return Conn { ws: None, rx };
            }
        };
        ws.set_binary_type(BinaryType::Arraybuffer);
        let opened = ws.clone();
        let onopen = Closure::<dyn FnMut()>::new(move || {
            let _ = opened.send_with_u8_array(&join);
        });
        let msg_tx = tx.clone();
        let onmessage = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            let Ok(buf) = e.data().dyn_into::<js_sys::ArrayBuffer>() else { return };
            match net::decode_server(&js_sys::Uint8Array::new(&buf).to_vec()) {
                Ok(msg) => {
                    let _ = msg_tx.send(Incoming::Msg(msg));
                }
                Err(_) => bevy::log::warn!("skipped a server message this client cannot read"),
            }
        });
        let onclose = Closure::<dyn FnMut(CloseEvent)>::new(move |e: CloseEvent| {
            let _ = tx.send(Incoming::Closed(format!("server closed ({}): {}", e.code(), e.reason())));
        });
        ws.set_onopen(Some(onopen.as_ref().unchecked_ref()));
        ws.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
        ws.set_onclose(Some(onclose.as_ref().unchecked_ref()));
        // The handlers live as long as the page: each join attempt leaks three small closures.
        onopen.forget();
        onmessage.forget();
        onclose.forget();
        Conn { ws: Some(ws), rx }
    }
}

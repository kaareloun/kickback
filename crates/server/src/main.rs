mod leaderboard;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use kickback_sim::net::{self, ClientMsg, PlayerInfo, ServerMsg};
use kickback_sim::{Input, PlayerId, TICK_HZ, World, artillery, combat, movement, rules, shop, squads};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{sleep_until, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};

const MAX_MESSAGE_BYTES: usize = 4096;
const OUT_QUEUE: usize = 64;
const IDLE_TIMEOUT: Duration = Duration::from_secs(10);
const FIRE_RELEASE: Duration = Duration::from_millis(100);
const STATUS_EVERY: Duration = Duration::from_secs(30);
/// Short, so a deploy that stops the server loses at most a few seconds of points.
const BOARD_SAVE_EVERY: Duration = Duration::from_secs(10);
/// Ranks come from the player's own game. Higher is surely made up, and too wide for the scoreboard.
const MAX_RANK: u16 = 999;
/// Inputs waiting for their tick. More than this adds lag, so the oldest are dropped.
/// The landing page. style.css is built from input.css and the classes in index.html with the Tailwind CLI:
/// `tailwindcss -i input.css -o style.css --minify`.
const LANDING: &[(&str, &str, &[u8])] = &[
    ("/", "text/html; charset=utf-8", include_bytes!("landing/index.html")),
    ("/style.css", "text/css", include_bytes!("landing/style.css")),
    ("/install.sh", "text/plain; charset=utf-8", include_bytes!("landing/install.sh")),
    ("/favicon.svg", "image/svg+xml", include_bytes!("landing/favicon.svg")),
    ("/og.jpg", "image/jpeg", include_bytes!("landing/og.jpg")),
    ("/reel.mp4", "video/mp4", include_bytes!("landing/reel.mp4")),
    ("/reel.jpg", "image/jpeg", include_bytes!("landing/reel.jpg")),
    ("/loop-brawl.mp4", "video/mp4", include_bytes!("landing/loop-brawl.mp4")),
    ("/loop-brawl.jpg", "image/jpeg", include_bytes!("landing/loop-brawl.jpg")),
    ("/loop-smoke.mp4", "video/mp4", include_bytes!("landing/loop-smoke.mp4")),
    ("/loop-smoke.jpg", "image/jpeg", include_bytes!("landing/loop-smoke.jpg")),
    ("/fob.jpg", "image/jpeg", include_bytes!("landing/fob.jpg")),
    ("/buy.jpg", "image/jpeg", include_bytes!("landing/buy.jpg")),
    ("/geist-400.woff2", "font/woff2", include_bytes!("landing/geist-400.woff2")),
    ("/geist-600.woff2", "font/woff2", include_bytes!("landing/geist-600.woff2")),
    ("/geist-700.woff2", "font/woff2", include_bytes!("landing/geist-700.woff2")),
    ("/geist-mono-400.woff2", "font/woff2", include_bytes!("landing/geist-mono-400.woff2")),
];
const MAX_QUEUED_INPUTS: usize = 6;
/// More queued inputs than this means the client is ahead of the server clock.
const CATCH_UP_QUEUE: usize = 2;
const SNAPSHOT_INTERVAL: Duration = Duration::from_nanos(2_000_000_000 / TICK_HZ as u64);

enum ToGame {
    Open { conn: u64, addr: SocketAddr, out: mpsc::Sender<Message> },
    Msg { conn: u64, msg: ClientMsg },
    Close { conn: u64 },
    Pong { conn: u64, sent_micros: u64 },
}

struct Client {
    out: mpsc::Sender<Message>,
    addr: SocketAddr,
    player: Option<PlayerId>,
    /// The newest input the game has applied. Snapshots ack it, so the client replays only later ones.
    last_input_tick: Option<u32>,
    /// One input per tick, in order, so no movement is lost when two messages arrive in one tick.
    queued_inputs: VecDeque<(u32, Input)>,
    last_input_at: Instant,
    needs_list: bool,
    /// Map seed and how many of its terrain hits this client has been sent.
    hits_sent: (u64, usize),
    /// Smoothed round trip time in seconds, from WebSocket pings.
    rtt: Option<f32>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    // Soroi Deploy sets PORT.
    let port: u16 = ["KICKBACK_PORT", "PORT"].iter().find_map(|k| std::env::var(k).ok()?.parse().ok()).unwrap_or(7777);
    let listener = TcpListener::bind(("0.0.0.0", port)).await.expect("bind the server port");
    let seed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64;
    println!("kickback-server listening on 0.0.0.0:{port}, seed {seed}");
    serve(listener, seed).await;
}

/// The leaderboard made by the game loop: JSON for the landing page, tab-separated lines for the game's menu.
type BoardJson = Arc<Mutex<(String, String)>>;

async fn serve(listener: TcpListener, seed: u64) {
    let (game_tx, game_rx) = mpsc::channel(4096);
    let board = BoardJson::default();
    tokio::spawn(game_loop(game_rx, seed, board.clone()));
    let mut next_conn = 0;
    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                next_conn += 1;
                tokio::spawn(connection(stream, addr, next_conn, game_tx.clone(), board.clone()));
            }
            Err(e) => {
                eprintln!("accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

async fn connection(mut stream: TcpStream, addr: SocketAddr, conn: u64, game: mpsc::Sender<ToGame>, board: BoardJson) {
    let _ = stream.set_nodelay(true);
    // The same port serves the landing page, so one domain carries both the page and the game.
    let Ok(Some(path)) = timeout(IDLE_TIMEOUT, websocket_path(&stream)).await else {
        let _ = timeout(IDLE_TIMEOUT, serve_page(&mut stream, &board)).await;
        return;
    };
    let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE_BYTES)).max_frame_size(Some(MAX_MESSAGE_BYTES));
    let Ok(Ok(mut ws)) = timeout(IDLE_TIMEOUT, tokio_tungstenite::accept_async_with_config(stream, Some(config))).await else {
        return;
    };
    // The game reads the leaderboard over a WebSocket: the desktop build has no HTTP client, only this one.
    if path.starts_with("/leaderboard") {
        let lines = board.lock().unwrap().1.clone();
        let _ = timeout(IDLE_TIMEOUT, async {
            let _ = ws.send(Message::Text(lines.into())).await;
            let _ = ws.close(None).await;
        })
        .await;
        return;
    }
    let (mut sink, mut stream) = ws.split();
    let (out, mut out_rx) = mpsc::channel(OUT_QUEUE);
    if game.send(ToGame::Open { conn, addr, out }).await.is_err() {
        return;
    }
    let read = async {
        loop {
            match timeout(IDLE_TIMEOUT, stream.next()).await {
                Ok(Some(Ok(Message::Binary(bytes)))) => {
                    let Ok(msg) = net::decode_client(&bytes) else { return };
                    if game.send(ToGame::Msg { conn, msg }).await.is_err() {
                        return;
                    }
                }
                Ok(Some(Ok(Message::Pong(bytes)))) => {
                    if let Ok(sent) = <[u8; 8]>::try_from(&bytes[..])
                        && game.send(ToGame::Pong { conn, sent_micros: u64::from_le_bytes(sent) }).await.is_err()
                    {
                        return;
                    }
                }
                Ok(Some(Ok(Message::Ping(_)))) => {}
                _ => return,
            }
        }
    };
    // Ends when the game loop drops this client's sender, after the queued messages (a close frame too) are sent.
    let write = async {
        while let Some(msg) = out_rx.recv().await {
            if sink.send(msg).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        _ = read => {}
        _ = write => {}
    }
    let _ = game.send(ToGame::Close { conn }).await;
}

/// The path of a WebSocket request, or None for a plain page request. Peeks at the request head without
/// reading it, so the WebSocket handshake still sees all of it.
async fn websocket_path(stream: &TcpStream) -> Option<String> {
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.peek(&mut buf).await.ok()?;
        let head = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
        if head.contains("\r\n\r\n") || n == buf.len() || n == 0 {
            return head.contains("upgrade: websocket").then(|| head.split_whitespace().nth(1).unwrap_or("/").to_string());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn serve_page(stream: &mut TcpStream, board: &BoardJson) {
    let mut buf = [0u8; 4096];
    let n = stream.read(&mut buf).await.unwrap_or(0);
    let request = String::from_utf8_lossy(&buf[..n]).to_string();
    let path = request.split_whitespace().nth(1).unwrap_or("/");
    let path = path.split('?').next().unwrap_or("/");
    if path == "/leaderboard.json" {
        let body = board.lock().unwrap().0.clone();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.write_all(body.as_bytes()).await;
        return;
    }
    if path == "/play" {
        let head = "HTTP/1.1 301 Moved Permanently\r\nLocation: /play/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes()).await;
        return;
    }
    let web = path.strip_prefix("/play/").and_then(|name| web_file(name, &request));
    let mut encoding = String::new();
    let (mut status, kind, mut body) = match (&web, LANDING.iter().find(|(p, ..)| *p == path)) {
        (Some((kind, raw, bytes)), _) => {
            if let Some(raw) = raw {
                // The loading screen shows download progress. It counts unzipped bytes, so it needs the unzipped size.
                encoding = format!("Content-Encoding: gzip\r\nVary: Accept-Encoding\r\nX-Raw-Length: {raw}\r\n");
            }
            ("200 OK", *kind, &bytes[..])
        }
        (None, Some(&(_, kind, body))) => ("200 OK", kind, body),
        (None, None) => ("404 Not Found", "text/plain", &b"not found"[..]),
    };
    // Safari plays a video only when the server answers byte range requests.
    let mut range = String::new();
    if let Some((start, end)) = byte_range(&request, body.len()) {
        range = format!("Content-Range: bytes {start}-{end}/{}\r\n", body.len());
        status = "206 Partial Content";
        body = &body[start..=end];
    }
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{encoding}{range}Accept-Ranges: bytes\r\nCache-Control: max-age=300\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.shutdown().await;
}

/// The browser build, read from `KICKBACK_WEB` (default `dist`). Only these files, so a path cannot leave the folder.
/// A `.gz` next to a file is sent instead when the browser takes gzip: the game is 35 MB raw.
/// Returns the kind, the unzipped size when it sends the `.gz`, and the bytes.
fn web_file(name: &str, request: &str) -> Option<(&'static str, Option<u64>, Vec<u8>)> {
    let name = if name.is_empty() { "index.html" } else { name };
    let kind = match name {
        "index.html" => "text/html; charset=utf-8",
        "kickback.js" => "text/javascript",
        "kickback_bg.wasm" => "application/wasm",
        _ => return None,
    };
    let dir = std::path::PathBuf::from(std::env::var("KICKBACK_WEB").unwrap_or_else(|_| "dist".into()));
    let gzip = request.lines().any(|l| l.to_ascii_lowercase().starts_with("accept-encoding:") && l.contains("gzip"));
    if gzip
        && let Ok(bytes) = std::fs::read(dir.join(format!("{name}.gz")))
        && let Ok(raw) = std::fs::metadata(dir.join(name))
    {
        return Some((kind, Some(raw.len()), bytes));
    }
    std::fs::read(dir.join(name)).ok().map(|bytes| (kind, None, bytes))
}

/// The first range of a `Range: bytes=a-b` header, clamped to the body. Open ends are allowed.
fn byte_range(request: &str, len: usize) -> Option<(usize, usize)> {
    let line = request.lines().find(|l| l.to_ascii_lowercase().starts_with("range:"))?;
    let spec = line.split_once("bytes=")?.1.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    let (start, end) = match (a.parse::<usize>().ok(), b.parse::<usize>().ok()) {
        (Some(a), Some(b)) => (a, b.min(len - 1)),
        (Some(a), None) => (a, len - 1),
        (None, Some(suffix)) => (len.saturating_sub(suffix), len - 1),
        (None, None) => return None,
    };
    (start <= end && end < len).then_some((start, end))
}

async fn game_loop(mut rx: mpsc::Receiver<ToGame>, seed: u64, board_json: BoardJson) {
    let mut world = World::new(seed);
    let mut board = leaderboard::Leaderboard::load(leaderboard::data_dir().map(|d| d.join("leaderboard.tsv")));
    let mut saved_at = Instant::now();
    let mut clients: HashMap<u64, Client> = HashMap::new();
    let mut last_list: Vec<PlayerInfo> = Vec::new();
    let start = tokio::time::Instant::now();
    let mut ticks: u64 = 0;
    let epoch = Instant::now();
    let (mut status_at, mut busy_sum, mut busy_max, mut busy_ticks) = (Instant::now(), 0u128, 0u128, 0u128);
    loop {
        ticks += 1;
        sleep_until(start + Duration::from_nanos(ticks * 1_000_000_000 / TICK_HZ as u64)).await;
        let now = Instant::now();

        while let Ok(msg) = rx.try_recv() {
            match msg {
                ToGame::Open { conn, addr, out } => {
                    let client = Client {
                        out,
                        addr,
                        player: None,
                        last_input_tick: None,
                        queued_inputs: VecDeque::new(),
                        last_input_at: now,
                        needs_list: false,
                        hits_sent: (0, 0),
                        rtt: None,
                    };
                    clients.insert(conn, client);
                }
                ToGame::Msg { conn, msg } => {
                    if let Some(client) = clients.get_mut(&conn)
                        && !handle_msg(&mut world, client, msg, seed, now) {
                            drop_client(&mut world, &mut clients, conn);
                        }
                }
                ToGame::Close { conn } => drop_client(&mut world, &mut clients, conn),
                ToGame::Pong { conn, sent_micros } => {
                    if let Some(client) = clients.get_mut(&conn) {
                        let sample = (epoch.elapsed().as_micros() as u64).saturating_sub(sent_micros) as f32 / 1e6;
                        client.rtt = Some(client.rtt.map_or(sample, |rtt| rtt * 0.8 + sample * 0.2));
                    }
                }
            }
        }

        for client in clients.values_mut() {
            let Some(id) = client.player else { continue };
            // A client running a little fast catches up one extra movement step per tick.
            if client.queued_inputs.len() > CATCH_UP_QUEUE
                && let Some((tick, input)) = client.queued_inputs.pop_front()
            {
                world.set_input(id, input);
                movement::step_one(&mut world, id);
                client.last_input_tick = Some(tick);
            }
            let next = client.queued_inputs.pop_front();
            if let Some((tick, input)) = next {
                world.set_input(id, input);
                client.last_input_tick = Some(tick);
            } else if now - client.last_input_at > FIRE_RELEASE
                && let Some(s) = world.soldier_mut(id) {
                    s.input.fire = false;
                }
            if let Some(s) = world.soldier_mut(id) {
                s.input_missing = next.is_none();
            }
        }

        if ticks.is_multiple_of(TICK_HZ as u64) {
            let ping = Message::Ping((epoch.elapsed().as_micros() as u64).to_le_bytes().to_vec().into());
            for client in clients.values() {
                let _ = client.out.try_send(ping.clone());
                // The input arrives one trip after the snapshot it reacts to left, so the view lags a full round trip.
                if let (Some(id), Some(rtt)) = (client.player, client.rtt)
                    && let Some(s) = world.soldier_mut(id)
                {
                    let delay = (rtt + 2.0 * SNAPSHOT_INTERVAL.as_secs_f32()) * TICK_HZ as f32;
                    s.view_delay_ticks = (delay.round() as u16).min(combat::MAX_VIEW_DELAY_TICKS);
                }
            }
        }

        world.step();

        let tick = world.tick as u32;
        let list: Vec<PlayerInfo> = world
            .soldiers
            .iter()
            .map(|s| PlayerInfo { id: s.id, name: s.name.clone(), team: s.team, kills: s.kills, deaths: s.deaths, score: s.score, is_bot: s.is_bot, rank: s.rank })
            .collect();
        let list_changed = list != last_list;
        let list_msg = net::encode_server(&ServerMsg::PlayerList(list.clone()));
        last_list = list;
        let events_msg = (!world.events.is_empty())
            .then(|| net::encode_server(&ServerMsg::Events { tick, events: world.events.clone() }));
        let mut slow = Vec::new();
        for (conn, client) in clients.iter_mut() {
            let Some(id) = client.player else { continue };
            if let Some(events) = &events_msg {
                let _ = client.out.try_send(Message::binary(events.clone()));
            }
            if tick.is_multiple_of(2) {
                let from = if client.hits_sent.0 == world.map.seed { client.hits_sent.1 } else { 0 };
                let snap = net::make_snapshot(&world, id, client.last_input_tick.unwrap_or(0), from);
                let sent = snap.hits.len();
                if client.out.try_send(Message::binary(net::encode_server(&ServerMsg::Snapshot(snap)))).is_ok() {
                    client.hits_sent = (world.map.seed, from + sent);
                }
            }
            if list_changed || client.needs_list {
                client.needs_list = false;
                if let Err(mpsc::error::TrySendError::Full(_)) = client.out.try_send(Message::binary(list_msg.clone())) {
                    slow.push(*conn);
                }
            }
        }
        for conn in slow {
            println!("dropping slow client {}", clients[&conn].addr);
            drop_client(&mut world, &mut clients, conn);
        }

        let busy = now.elapsed().as_micros();
        busy_sum += busy;
        busy_max = busy_max.max(busy);
        busy_ticks += 1;
        if ticks % TICK_HZ as u64 == 0 {
            let day = leaderboard::day_of(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs());
            board.observe(&world, day);
            *board_json.lock().unwrap() = (board.json(day), board.lines(day));
            if board.dirty && saved_at.elapsed() >= BOARD_SAVE_EVERY {
                board.save();
                saved_at = Instant::now();
            }
        }
        if status_at.elapsed() >= STATUS_EVERY {
            let bots = world.soldiers.iter().filter(|s| s.is_bot).count();
            println!(
                "status: {} players, {bots} bots, {} spectators, {} connections, tick avg {} us, max {busy_max} us",
                world.soldiers.len() - bots,
                world.spectators.len(),
                clients.len(),
                busy_sum / busy_ticks
            );
            (status_at, busy_sum, busy_max, busy_ticks) = (Instant::now(), 0, 0, 0);
        }
    }
}

/// Returns false when the client must be dropped.
fn handle_msg(world: &mut World, client: &mut Client, msg: ClientMsg, seed: u64, now: Instant) -> bool {
    match (msg, client.player) {
        (ClientMsg::Ping { t }, _) => {
            let _ = client.out.try_send(Message::binary(net::encode_server(&ServerMsg::Pong { t })));
        }
        (ClientMsg::Join { name, protocol }, None) => return join(world, client, &name, protocol, false, seed, now),
        (ClientMsg::Spectate { name, protocol }, None) => return join(world, client, &name, protocol, true, seed, now),
        (ClientMsg::Inputs { first_tick, inputs }, Some(_)) => {
            let newest = client.queued_inputs.back().map(|(tick, _)| *tick).or(client.last_input_tick);
            for (tick, input) in (first_tick..).zip(inputs) {
                if newest.is_none_or(|n| tick > n) {
                    client.queued_inputs.push_back((tick, input));
                    client.last_input_at = now;
                }
            }
            while client.queued_inputs.len() > MAX_QUEUED_INPUTS {
                client.queued_inputs.pop_front();
            }
        }
        (ClientMsg::Buy { item }, Some(id)) => {
            if let Some(item) = shop::catalog().get(item as usize) {
                let _ = shop::buy(world, id, item.cosmetic);
            }
        }
        (ClientMsg::BuyWeapon { weapon }, Some(id)) => {
            let _ = shop::buy_weapon(world, id, weapon);
        }
        (ClientMsg::Fit { weapon, mods }, Some(id)) => {
            let _ = shop::fit(world, id, weapon, mods);
        }
        (ClientMsg::Strike { x }, Some(id)) => {
            artillery::call(world, id, x);
        }
        (ClientMsg::Order(order), Some(id)) => squads::give_order(world, id, order),
        (ClientMsg::Banner(edit), Some(id)) => {
            rules::edit_banner(world, id, edit);
        }
        (ClientMsg::Rank { rank }, Some(id)) => {
            if let Some(s) = world.soldier_mut(id) {
                s.rank = rank.min(MAX_RANK);
            }
        }
        (ClientMsg::Equip { slot, style }, Some(id)) => {
            if let Some(&slot) = shop::Slot::ALL.get(slot as usize) {
                let _ = shop::equip(world, id, shop::Cosmetic { slot, style });
            }
        }
        _ => {}
    }
    true
}

/// Adds a soldier, or a spectator, for a new client. Returns false when the client must be dropped.
fn join(world: &mut World, client: &mut Client, name: &str, protocol: u16, spectate: bool, seed: u64, now: Instant) -> bool {
    // A client of another version would read the world wrong and show an empty map.
    if protocol != net::PROTOCOL {
        let reason = CloseFrame { code: CloseCode::Policy, reason: "This Kickback is out of date. Download the new version.".into() };
        let _ = client.out.try_send(Message::Close(Some(reason)));
        return false;
    }
    if !spectate && !rules::can_join(world) {
        let reason = CloseFrame { code: CloseCode::Again, reason: "Server is full, try again soon".into() };
        let _ = client.out.try_send(Message::Close(Some(reason)));
        return false;
    }
    let name: String = name.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(net::MAX_NAME_CHARS).collect();
    let name = if name.is_empty() { "Player".to_string() } else { name };
    let id = if spectate { world.add_spectator(&name) } else { world.add_player(&name, false) };
    println!("join: {id} {name:?} spectate={spectate} from {}", client.addr);
    client.player = Some(id);
    client.last_input_at = now;
    client.needs_list = true;
    let welcome = ServerMsg::Welcome { your_id: id, seed, tick: world.tick as u32 };
    client.out.try_send(Message::binary(net::encode_server(&welcome))).is_ok()
}

fn drop_client(world: &mut World, clients: &mut HashMap<u64, Client>, conn: u64) {
    let Some(client) = clients.remove(&conn) else { return };
    if let Some(id) = client.player {
        world.remove_player(id);
        println!("leave: {id} from {}", client.addr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

    #[test]
    fn byte_ranges_follow_the_header() {
        let ask = |range: &str| byte_range(&format!("GET /reel.mp4 HTTP/1.1\r\nRange: {range}\r\n\r\n"), 1000);
        assert_eq!(ask("bytes=0-1"), Some((0, 1)));
        assert_eq!(ask("bytes=900-"), Some((900, 999)));
        assert_eq!(ask("bytes=-100"), Some((900, 999)));
        assert_eq!(ask("bytes=500-5000"), Some((500, 999)));
        assert_eq!(ask("bytes=1000-"), None);
        assert_eq!(byte_range("GET / HTTP/1.1\r\n\r\n", 1000), None);
    }

    type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

    async fn send(ws: &mut Ws, msg: ClientMsg) {
        ws.send(Message::binary(net::encode_client(&msg))).await.unwrap();
    }

    async fn recv(ws: &mut Ws) -> ServerMsg {
        loop {
            let msg = timeout(Duration::from_secs(5), ws.next()).await.expect("server message in time").unwrap().unwrap();
            if let Message::Binary(bytes) = msg {
                return net::decode_server(&bytes).unwrap();
            }
        }
    }

    async fn join(addr: SocketAddr, name: &str) -> (Ws, PlayerId) {
        let (mut ws, _) = connect_async(format!("ws://{addr}")).await.unwrap();
        send(&mut ws, ClientMsg::Join { name: name.into(), protocol: net::PROTOCOL }).await;
        let ServerMsg::Welcome { your_id, .. } = recv(&mut ws).await else { panic!("first message must be Welcome") };
        (ws, your_id)
    }

    #[tokio::test]
    async fn an_old_client_is_told_to_update() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, 7));
        let (mut ws, _) = connect_async(format!("ws://{addr}")).await.unwrap();
        send(&mut ws, ClientMsg::Join { name: "old".into(), protocol: net::PROTOCOL - 1 }).await;
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(Some(frame)))) => break assert!(frame.reason.contains("out of date")),
                Some(Ok(Message::Binary(_) | Message::Ping(_))) => {}
                other => panic!("expected a close frame, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn two_clients_join_and_see_each_other() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, 7));

        let (mut a, a_id) = join(addr, "  Ann  ").await;
        let (mut b, b_id) = join(addr, "").await;
        assert_ne!(a_id, b_id);

        let input = Input { move_x: 1, fire: true, aim: kickback_sim::Vec2::new(100.0, 0.0), ..Input::default() };
        send(&mut a, ClientMsg::Inputs { first_tick: 1, inputs: vec![input; 3] }).await;
        send(&mut b, ClientMsg::Ping { t: 42 }).await;

        let mut names = Vec::new();
        let mut a_sees_both = false;
        while !a_sees_both || names.is_empty() {
            match recv(&mut a).await {
                ServerMsg::Snapshot(snap) => {
                    let ids: Vec<_> = snap.soldiers.iter().map(|s| s.id).collect();
                    a_sees_both = ids.contains(&a_id) && ids.contains(&b_id) && snap.last_input_tick_for_you == 3;
                    if a_sees_both {
                        assert!(snap.soldiers.iter().find(|s| s.id == a_id).unwrap().spree.is_some());
                        assert!(snap.soldiers.iter().find(|s| s.id == b_id).unwrap().spree.is_none());
                    }
                }
                ServerMsg::PlayerList(list) if list.iter().any(|p| p.id == b_id) => {
                    names = list.into_iter().filter(|p| !p.is_bot).map(|p| p.name).collect();
                }
                _ => {}
            }
        }
        names.sort();
        assert_eq!(names, ["Ann", "Player"]);

        loop {
            if let ServerMsg::Pong { t } = recv(&mut b).await {
                assert_eq!(t, 42);
                break;
            }
        }
    }

    #[tokio::test]
    async fn malformed_packet_drops_the_client() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, 7));

        let (mut ws, _) = join(addr, "Bad").await;
        ws.send(Message::binary(vec![99, 1, 2])).await.unwrap();
        let closed = timeout(Duration::from_secs(5), async {
            while let Some(Ok(msg)) = ws.next().await {
                if let Message::Close(_) = msg {
                    break;
                }
            }
        })
        .await;
        assert!(closed.is_ok());
    }
}

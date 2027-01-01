use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use anyhow::{Result, anyhow};

use tetris_adapter::adapter::server::MAX_INBOUND_LINE_BYTES;
use tetris_adapter_protocol::protocol::{
    CommandMode, ObservationMessage, PROTOCOL_VERSION, PieceKindLower, RequestedRole,
    RotationLower, create_hello,
};
use tetris_core::core::snapshot::{ActiveSnapshot, GameSnapshot, TimersSnapshot};
use tetris_core::types::{BOARD_HEIGHT, BOARD_WIDTH, PieceKind, Rotation};
use tetris_terminal::term::{HudOverlay, HudOverlayValue};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObserveConfig {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone)]
// Keeping observations inline avoids an extra heap allocation on every parsed frame.
#[allow(clippy::large_enum_variant)]
pub enum ObserveEvent {
    Welcome,
    Observation(ObservationMessage),
    Error(String),
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObserveReconnectPolicy {
    pub max_attempts: u32,
    pub retry_delay: Duration,
    pub welcome_timeout: Duration,
}

impl Default for ObserveReconnectPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 20,
            retry_delay: Duration::from_millis(300),
            welcome_timeout: Duration::from_secs(3),
        }
    }
}

pub fn parse_observe_args(args: &[String]) -> Result<Option<ObserveConfig>> {
    if args.is_empty() || args[0] != "observe" {
        return Ok(None);
    }

    let mut host = String::from("127.0.0.1");
    let mut port: u16 = 7777;
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--host" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| anyhow!("observe: missing value for --host"))?;
                host = v.clone();
            }
            "--port" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| anyhow!("observe: missing value for --port"))?;
                port = v
                    .parse::<u16>()
                    .map_err(|_| anyhow!("observe: invalid --port value: {}", v))?;
            }
            other => {
                return Err(anyhow!("observe: unknown argument: {}", other));
            }
        }
        i += 1;
    }

    Ok(Some(ObserveConfig { host, port }))
}

pub fn connect_observer(config: &ObserveConfig) -> Result<Observer> {
    let mut stream = TcpStream::connect((config.host.as_str(), config.port)).map_err(|e| {
        anyhow!(
            "observe: connect {}:{} failed: {}",
            config.host,
            config.port,
            e
        )
    })?;
    stream
        .set_nodelay(true)
        .map_err(|e| anyhow!("observe: set_nodelay failed: {}", e))?;

    let mut hello = create_hello(1, "tui-tetris-observe", PROTOCOL_VERSION);
    hello.requested.stream_observations = true;
    hello.requested.command_mode = CommandMode::Action;
    hello.requested.role = Some(RequestedRole::Observer);
    let line = serde_json::to_string(&hello)?;
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;

    let shutdown = stream.try_clone()?;
    // One welcome, one frame notification and one terminal signal can coexist.
    let (tx, signals) = mpsc::sync_channel(3);
    let latest = Arc::new(Mutex::new(None));
    let slot = latest.clone();
    let reader = thread::Builder::new()
        .name("observe".into())
        .spawn(move || {
            let mut input = BufReader::new(stream);
            let mut line = String::new();
            let mut welcomed = false;
            let mut require_active_id = false;
            let mut last_observation = None;
            let end = loop {
                line.clear();
                // One byte beyond the payload must be the newline terminator.
                match input
                    .by_ref()
                    .take((MAX_INBOUND_LINE_BYTES + 1) as u64)
                    .read_line(&mut line)
                {
                    Ok(0) => break Signal::Closed,
                    Err(e) => break Signal::Error(format!("observe: read error: {e}")),
                    Ok(_) if !line.ends_with('\n') => {
                        break Signal::Error("observe: oversized or incomplete frame".into());
                    }
                    Ok(_) => {}
                }
                if line.trim().is_empty() {
                    continue;
                }
                let signal = match decode_server_line(&line, &mut require_active_id) {
                    Some(ObserveEvent::Welcome) if !welcomed => {
                        welcomed = true;
                        Signal::Welcome
                    }
                    Some(ObserveEvent::Welcome) => {
                        break Signal::Error("observe: duplicate welcome".into());
                    }
                    Some(ObserveEvent::Observation(obs)) => {
                        if !welcomed {
                            break Signal::Error("observe: snapshot before welcome".into());
                        }
                        if let Some((seq, step, hash)) = last_observation {
                            if obs.seq <= seq {
                                continue;
                            }
                            if obs.logical_step < step
                                || (obs.logical_step == step && obs.state_hash != hash)
                            {
                                break Signal::Error(
                                    "observe: inconsistent logical step or hash".into(),
                                );
                            }
                        }
                        last_observation = Some((obs.seq, obs.logical_step, obs.state_hash));
                        if slot.lock().unwrap().replace(obs).is_some() {
                            continue;
                        }
                        Signal::Frame
                    }
                    Some(ObserveEvent::Error(e)) => break Signal::Error(e),
                    Some(ObserveEvent::Closed) => break Signal::Closed,
                    None => continue,
                };
                if tx.send(signal).is_err() {
                    return;
                }
            };
            let _ = input.get_ref().shutdown(std::net::Shutdown::Both);
            let _ = tx.send(end);
        })?;
    Ok(Observer {
        shutdown,
        reader: Some(reader),
        signals,
        latest,
    })
}

#[derive(Debug)]
enum Signal {
    Welcome,
    Frame,
    Error(String),
    Closed,
}

#[derive(Debug)]
pub struct Observer {
    shutdown: TcpStream,
    reader: Option<thread::JoinHandle<()>>,
    signals: mpsc::Receiver<Signal>,
    latest: Arc<Mutex<Option<ObservationMessage>>>,
}

impl Observer {
    fn event(&self, signal: Signal) -> ObserveEvent {
        match signal {
            Signal::Welcome => ObserveEvent::Welcome,
            Signal::Frame => ObserveEvent::Observation(
                self.latest
                    .lock()
                    .unwrap()
                    .take()
                    .expect("one notification per occupied slot"),
            ),
            Signal::Error(e) => ObserveEvent::Error(e),
            Signal::Closed => ObserveEvent::Closed,
        }
    }

    pub fn try_recv(&self) -> Result<ObserveEvent, mpsc::TryRecvError> {
        self.signals.try_recv().map(|signal| self.event(signal))
    }

    fn recv_timeout(&self, timeout: Duration) -> Result<ObserveEvent, mpsc::RecvTimeoutError> {
        self.signals
            .recv_timeout(timeout)
            .map(|signal| self.event(signal))
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        let _ = self.shutdown.shutdown(std::net::Shutdown::Both);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

pub fn connect_observer_with_retry(
    config: &ObserveConfig,
    policy: ObserveReconnectPolicy,
) -> Result<(Observer, Option<ObservationMessage>)> {
    let max_attempts = policy.max_attempts.max(1);
    let mut last_error = anyhow!("observe: reconnect attempts exhausted");

    for attempt in 1..=max_attempts {
        match connect_observer(config) {
            Ok(rx) => match wait_for_welcome(&rx, policy.welcome_timeout) {
                Ok(first_obs) => return Ok((rx, first_obs)),
                Err(e) => {
                    last_error = e;
                }
            },
            Err(e) => {
                last_error = e;
            }
        }

        if attempt < max_attempts {
            thread::sleep(policy.retry_delay);
        }
    }

    Err(anyhow!(
        "observe: reconnect failed after {} attempts: {}",
        max_attempts,
        last_error
    ))
}

pub fn observe_hud_overlay(config: &ObserveConfig, obs: Option<&ObservationMessage>) -> HudOverlay {
    let (state, ep, seed) = match obs {
        Some(o) => {
            let state = if o.game_over {
                "GAME_OVER"
            } else if o.paused {
                "PAUSED"
            } else if o.playable {
                "PLAY"
            } else {
                "IDLE"
            };
            let ep = format!(
                "{} PIECE {} STEP {}",
                o.episode_id, o.piece_id, o.step_in_piece
            );
            (
                state,
                HudOverlayValue::text(&ep),
                HudOverlayValue::U32(o.seed),
            )
        }
        None => ("WAITING", HudOverlayValue::Dash, HudOverlayValue::Dash),
    };
    let target = format!("{}:{}", config.host, config.port);
    HudOverlay::from_rows([
        ("MODE", HudOverlayValue::text("OBSERVE")),
        ("TARGET", HudOverlayValue::text(&target)),
        ("STATE", HudOverlayValue::text(state)),
        ("EP", ep),
        ("SEED", seed),
    ])
}

pub fn snapshot_from_observation(obs: &ObservationMessage) -> GameSnapshot {
    let mut board = [[0u8; BOARD_WIDTH as usize]; BOARD_HEIGHT as usize];
    board.copy_from_slice(&obs.board.cells);

    let active = obs.active.as_ref().map(|a| ActiveSnapshot {
        kind: piece_kind_from_lower(a.kind),
        rotation: rotation_from_lower(a.rotation),
        x: a.x,
        y: a.y,
    });

    let mut next_queue = [PieceKind::I; 5];
    for (i, k) in obs.next_queue.iter().copied().enumerate() {
        next_queue[i] = piece_kind_from_lower(k);
    }

    GameSnapshot {
        board,
        board_id: obs.board_id,
        board_hash: 0,
        active,
        ghost_y: obs.ghost_y,
        hold: obs.hold.map(piece_kind_from_lower),
        next_queue,
        can_hold: obs.can_hold,
        paused: obs.paused,
        game_over: obs.game_over,
        episode_id: obs.episode_id,
        seed: obs.seed,
        piece_id: obs.piece_id,
        active_id: obs.active_id.unwrap_or_default(),
        step_in_piece: obs.step_in_piece,
        score: obs.score,
        level: obs.level,
        lines: obs.lines,
        combo: obs.combo,
        back_to_back: obs.back_to_back,
        lock_reset_count: 0,
        timers: TimersSnapshot {
            drop_ms: obs.timers.drop_ms,
            lock_ms: obs.timers.lock_ms,
            line_clear_ms: obs.timers.line_clear_ms,
        },
    }
}

fn piece_kind_from_lower(value: PieceKindLower) -> PieceKind {
    match value {
        PieceKindLower::I => PieceKind::I,
        PieceKindLower::O => PieceKind::O,
        PieceKindLower::T => PieceKind::T,
        PieceKindLower::S => PieceKind::S,
        PieceKindLower::Z => PieceKind::Z,
        PieceKindLower::J => PieceKind::J,
        PieceKindLower::L => PieceKind::L,
    }
}

fn rotation_from_lower(value: RotationLower) -> Rotation {
    match value {
        RotationLower::North => Rotation::North,
        RotationLower::East => Rotation::East,
        RotationLower::South => Rotation::South,
        RotationLower::West => Rotation::West,
    }
}

pub fn wait_for_welcome(rx: &Observer, timeout: Duration) -> Result<Option<ObservationMessage>> {
    let deadline = std::time::Instant::now() + timeout;
    let mut got_welcome = false;
    let mut first_obs: Option<ObservationMessage> = None;

    while std::time::Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(ObserveEvent::Welcome) => {
                got_welcome = true;
                if first_obs.is_some() {
                    break;
                }
            }
            Ok(ObserveEvent::Observation(obs)) => {
                first_obs = Some(obs);
                if got_welcome {
                    break;
                }
            }
            Ok(ObserveEvent::Error(msg)) => return Err(anyhow!(msg)),
            Ok(ObserveEvent::Closed) => return Err(anyhow!("observe: connection closed")),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(anyhow!("observe: event channel disconnected"));
            }
        }
    }

    if !got_welcome {
        return Err(anyhow!("observe: did not receive welcome"));
    }
    Ok(first_obs)
}

#[cfg(test)]
fn parse_server_line(line: &str) -> Option<ObserveEvent> {
    decode_server_line(line, &mut false)
}

fn decode_server_line(line: &str, require_active_id: &mut bool) -> Option<ObserveEvent> {
    let value: serde_json::Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(ObserveEvent::Error(format!("observe: invalid json: {}", e))),
    };
    let msg_type = value.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match msg_type {
        "welcome" => {
            use tetris_adapter_protocol::protocol::{
                AssignedRole, WelcomeMessage, is_compatible_protocol_version,
            };
            if let Ok(w) = serde_json::from_str::<WelcomeMessage>(line)
                && w.seq == 1
                && w.capabilities.is_consistent()
                && w.role == AssignedRole::Observer
                && w.controller_id != Some(w.client_id)
                && !w.ruleset_id.is_empty()
                && is_compatible_protocol_version(&w.protocol_version)
            {
                *require_active_id =
                    w.capabilities.action_precondition || w.capabilities.include_before;
                Some(ObserveEvent::Welcome)
            } else {
                Some(ObserveEvent::Error(
                    "observe: invalid or incompatible welcome".into(),
                ))
            }
        }
        "observation" => match serde_json::from_str::<ObservationMessage>(line) {
            Ok(obs)
                if (!*require_active_id || obs.active_id.is_some())
                    && obs.next == obs.next_queue[0]
                    && (!obs.playable
                        || (obs.active.is_some() && !obs.paused && !obs.game_over))
                    && obs.board.width == 10
                    && obs.board.height == 20
                    && obs.board.cells.iter().flatten().all(|&cell| cell <= 7) =>
            {
                Some(ObserveEvent::Observation(obs))
            }
            Ok(_) => Some(ObserveEvent::Error(
                "observe: inconsistent observation".into(),
            )),
            Err(e) => Some(ObserveEvent::Error(format!(
                "observe: invalid observation: {}",
                e
            ))),
        },
        "error" => {
            use tetris_adapter_protocol::protocol::ErrorMessage;
            Some(ObserveEvent::Error(
                match serde_json::from_str::<ErrorMessage>(line) {
                    Ok(error) => format!(
                        "observe: server error {} {}",
                        value["code"].as_str().unwrap_or_default(),
                        error.message
                    ),
                    Err(e) => format!("observe: invalid error message: {e}"),
                },
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetris_adapter_protocol::protocol::{
        ActivePieceSnapshot, BoardSnapshot, ObservationType, PieceKindLower, StateHash,
    };

    #[test]
    fn parse_observe_args_parses_host_port() {
        let args = vec![
            "observe".to_string(),
            "--host".to_string(),
            "0.0.0.0".to_string(),
            "--port".to_string(),
            "9001".to_string(),
        ];
        let cfg = parse_observe_args(&args).unwrap().unwrap();
        assert_eq!(
            cfg,
            ObserveConfig {
                host: "0.0.0.0".to_string(),
                port: 9001
            }
        );
    }

    #[test]
    fn parse_observe_args_uses_defaults() {
        let args = vec!["observe".to_string()];
        let cfg = parse_observe_args(&args).unwrap().unwrap();
        assert_eq!(
            cfg,
            ObserveConfig {
                host: "127.0.0.1".to_string(),
                port: 7777
            }
        );
    }

    #[test]
    fn snapshot_from_observation_maps_fields() {
        let obs = ObservationMessage {
            msg_type: ObservationType::Observation,
            seq: 2,
            ts: 1,
            playable: true,
            paused: false,
            game_over: false,
            episode_id: 7,
            seed: 123,
            piece_id: 9,
            active_id: Some(12),
            step_in_piece: 1,
            board: BoardSnapshot {
                width: 10,
                height: 20,
                cells: [[0u8; 10]; 20],
            },
            board_id: 10,
            active: Some(ActivePieceSnapshot {
                kind: PieceKindLower::T,
                rotation: RotationLower::East,
                x: 4,
                y: 2,
            }),
            ghost_y: Some(18),
            next: PieceKindLower::I,
            next_queue: [
                PieceKindLower::I,
                PieceKindLower::O,
                PieceKindLower::T,
                PieceKindLower::S,
                PieceKindLower::Z,
            ],
            hold: Some(PieceKindLower::L),
            can_hold: true,
            logical_step: 0,
            events: tetris_adapter_protocol::protocol::EventList::default(),
            state_hash: StateHash(1),
            score: 300,
            level: 2,
            lines: 4,
            combo: 3,
            back_to_back: true,
            timers: tetris_adapter_protocol::protocol::TimersSnapshot {
                drop_ms: 1000,
                lock_ms: 500,
                line_clear_ms: 0,
            },
        };

        let snap = snapshot_from_observation(&obs);
        assert_eq!(snap.board_id, 10);
        assert_eq!(snap.episode_id, 7);
        assert_eq!(snap.seed, 123);
        assert_eq!(snap.piece_id, 9);
        assert_eq!(snap.active_id, 12);
        assert_eq!(snap.step_in_piece, 1);
        assert_eq!(snap.score, 300);
        assert_eq!(snap.level, 2);
        assert_eq!(snap.lines, 4);
        assert_eq!(snap.combo, 3);
        assert!(snap.back_to_back);
        assert_eq!(snap.hold, Some(PieceKind::L));
        assert_eq!(snap.next_queue[0], PieceKind::I);
        assert_eq!(snap.next_queue[1], PieceKind::O);
        assert!(snap.active.is_some());
        let active = snap.active.unwrap();
        assert_eq!(active.kind, PieceKind::T);
        assert_eq!(active.rotation, Rotation::East);
        assert_eq!(active.x, 4);
        assert_eq!(active.y, 2);
    }

    #[test]
    fn parse_server_line_accepts_observation_rotation_strings() {
        let line = r#"{"type":"observation","seq":1,"ts":1,"logical_step":1,"playable":true,"paused":false,"game_over":false,"episode_id":1,"seed":1,"piece_id":1,"step_in_piece":0,"board":{"width":10,"height":20,"cells":[[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0]]},"board_id":1,"active":{"kind":"t","rotation":"north","x":4,"y":0},"ghost_y":18,"next":"i","next_queue":["i","o","t","s","z"],"hold":null,"can_hold":true,"events":[],"state_hash":"0000000000000001","score":0,"level":0,"lines":0,"combo":-1,"back_to_back":false,"timers":{"drop_ms":1000,"lock_ms":500,"line_clear_ms":0}}"#;
        for flag in ["paused", "game_over"] {
            let mut frame: serde_json::Value = serde_json::from_str(line).unwrap();
            frame[flag] = true.into();
            assert!(matches!(
                parse_server_line(&frame.to_string()),
                Some(ObserveEvent::Error(_))
            ));
            frame["playable"] = false.into();
            assert!(matches!(
                parse_server_line(&frame.to_string()),
                Some(ObserveEvent::Observation(_))
            ));
        }
        let event = parse_server_line(line).expect("event");
        match event {
            ObserveEvent::Observation(obs) => {
                assert_eq!(obs.active.unwrap().rotation, RotationLower::North);
                assert_eq!(obs.combo, -1);
                assert!(!obs.back_to_back);
            }
            _ => panic!("expected observation"),
        }
    }

    #[test]
    fn observe_hud_overlay_includes_mode_target_and_episode_fields() {
        let cfg = ObserveConfig {
            host: "127.0.0.1".to_string(),
            port: 7780,
        };
        let obs = ObservationMessage {
            msg_type: ObservationType::Observation,
            seq: 2,
            ts: 1,
            playable: true,
            paused: false,
            game_over: false,
            episode_id: 7,
            seed: 123,
            piece_id: 9,
            active_id: Some(12),
            step_in_piece: 1,
            board: BoardSnapshot {
                width: 10,
                height: 20,
                cells: [[0u8; 10]; 20],
            },
            board_id: 10,
            active: None,
            ghost_y: None,
            next: PieceKindLower::I,
            next_queue: [
                PieceKindLower::I,
                PieceKindLower::O,
                PieceKindLower::T,
                PieceKindLower::S,
                PieceKindLower::Z,
            ],
            hold: None,
            can_hold: true,
            logical_step: 0,
            events: tetris_adapter_protocol::protocol::EventList::default(),
            state_hash: StateHash(1),
            score: 0,
            level: 0,
            lines: 0,
            combo: -1,
            back_to_back: false,
            timers: tetris_adapter_protocol::protocol::TimersSnapshot {
                drop_ms: 1000,
                lock_ms: 500,
                line_clear_ms: 0,
            },
        };

        let overlay = observe_hud_overlay(&cfg, Some(&obs));
        assert_eq!(overlay.label(0), "MODE");
        assert_eq!(overlay.value(0).as_text(), Some("OBSERVE"));
        assert_eq!(overlay.label(1), "TARGET");
        assert_eq!(overlay.value(1).as_text(), Some("127.0.0.1:7780"));
        assert_eq!(overlay.label(2), "STATE");
        assert_eq!(overlay.value(2).as_text(), Some("PLAY"));
        assert_eq!(overlay.label(3), "EP");
        assert_eq!(overlay.value(3).as_text(), Some("7 PIECE 9 STEP 1"));
        assert_eq!(overlay.label(4), "SEED");
        assert_eq!(overlay.value(4).as_u32(), Some(123));
    }

    #[test]
    fn connect_observer_with_retry_stops_after_max_attempts() {
        let cfg = ObserveConfig {
            host: "127.0.0.1".to_string(),
            port: 1,
        };
        let policy = ObserveReconnectPolicy {
            max_attempts: 2,
            retry_delay: Duration::from_millis(1),
            welcome_timeout: Duration::from_millis(50),
        };
        let err = connect_observer_with_retry(&cfg, policy).unwrap_err();
        assert!(err.to_string().contains("after 2 attempts"));
    }
}

#[cfg(test)]
mod lifecycle {
    use super::*;

    fn pair() -> (std::net::TcpListener, ObserveConfig) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        (
            listener,
            ObserveConfig {
                host: "127.0.0.1".into(),
                port,
            },
        )
    }

    #[test]
    fn dropping_idle_observer_closes_tcp_reader() {
        let (listener, config) = pair();
        let rx = connect_observer(&config).unwrap();
        let mut peer = BufReader::new(listener.accept().unwrap().0);
        peer.get_ref()
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        peer.read_line(&mut String::new()).unwrap();
        drop(rx);
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn observer_negotiates_portable_welcomes_over_tcp() {
        for line in include_str!("../protocol/adapter/conformance/welcomes.jsonl").lines() {
            let case: serde_json::Value = serde_json::from_str(line).unwrap();
            let (listener, config) = pair();
            let rx = connect_observer(&config).unwrap();
            let mut peer = listener.accept().unwrap().0;
            writeln!(peer, "{}", case["message"]).unwrap();
            let received = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            match received {
                ObserveEvent::Welcome => assert_eq!(case["valid"], true, "{line}"),
                ObserveEvent::Error(_) => assert_eq!(case["valid"], false, "{line}"),
                _ => panic!("expected a handshake result for {line}"),
            }
        }
    }

    #[test]
    fn observer_rejects_inconsistent_steps_before_coalescing() {
        for step in [9, 10] {
            let (listener, config) = pair();
            let rx = connect_observer(&config).unwrap();
            let mut peer = listener.accept().unwrap().0;
            writeln!(peer, "{}", test_welcome()).unwrap();
            let session = tetris_session::engine::session::SessionRuntime::new(1);
            let mut obs = tetris_adapter::adapter::observation::build_observation(
                1,
                10,
                session.snapshot(),
                &[],
            );
            for seq in 1..=3 {
                obs.seq = seq;
                if seq == 3 {
                    obs.logical_step = step;
                    obs.state_hash.0 ^= 1;
                }
                writeln!(peer, "{}", serde_json::to_string(&obs).unwrap()).unwrap();
            }
            peer.shutdown(std::net::Shutdown::Write).unwrap();
            loop {
                match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
                    ObserveEvent::Welcome => (),
                    ObserveEvent::Observation(o) => assert!(o.seq < 3),
                    ObserveEvent::Error(e) => {
                        assert!(e.contains("step"), "{e}");
                        break;
                    }
                    ObserveEvent::Closed => panic!("invalid step accepted"),
                }
            }
        }
    }

    #[test]
    fn negotiated_identity_is_required_only_when_advertised() {
        for required in [true, false] {
            let (listener, config) = pair();
            let rx = connect_observer(&config).unwrap();
            let mut peer = listener.accept().unwrap().0;
            let mut w: serde_json::Value = serde_json::from_str(&test_welcome()).unwrap();
            for key in ["action_precondition", "include_before", "action_y_range"] {
                w["capabilities"][key] = required.into();
            }
            writeln!(peer, "{w}").unwrap();
            let session = tetris_session::engine::session::SessionRuntime::new(1);
            let mut obs = tetris_adapter::adapter::observation::build_observation(
                1,
                1,
                session.snapshot(),
                &[],
            );
            obs.active_id = None;
            writeln!(peer, "{}", serde_json::to_string(&obs).unwrap()).unwrap();
            assert!(matches!(
                rx.recv_timeout(Duration::from_secs(1)),
                Ok(ObserveEvent::Welcome)
            ));
            let event = rx.recv_timeout(Duration::from_secs(1)).unwrap();
            assert!(matches!(
                (required, event),
                (true, ObserveEvent::Error(_)) | (false, ObserveEvent::Observation(_))
            ));
        }
    }

    #[test]
    fn accepts_maximum_payload_before_newline() {
        let (listener, config) = pair();
        let rx = connect_observer(&config).unwrap();
        let mut peer = listener.accept().unwrap().0;
        let mut frame = test_welcome().into_bytes();
        frame.resize(65536, b' ');
        frame.push(b'\n');
        peer.write_all(&frame).unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(1)),
            Ok(ObserveEvent::Welcome)
        ));
    }

    #[test]
    fn rejects_oversized_unterminated_frame() {
        let (listener, config) = pair();
        let rx = connect_observer(&config).unwrap();
        let mut peer = listener.accept().unwrap().0;
        peer.write_all(&vec![b'x'; 65537]).unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(1)),
            Ok(ObserveEvent::Error(_))
        ));
    }
}

#[cfg(test)]
#[test]
fn slow_observer_receives_only_latest_frame_before_close() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ObserveConfig {
        host: "127.0.0.1".into(),
        port: listener.local_addr().unwrap().port(),
    };
    let mut rx = connect_observer(&config).unwrap();
    let mut peer = BufReader::new(listener.accept().unwrap().0);
    peer.read_line(&mut String::new()).unwrap();
    let session = tetris_session::engine::session::SessionRuntime::new(1);
    writeln!(peer.get_mut(), "{}", test_welcome()).unwrap();
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(1)),
        Ok(ObserveEvent::Welcome)
    ));
    for seq in (1..=32).chain([2]) {
        let obs = tetris_adapter::adapter::observation::build_observation(
            seq,
            seq,
            session.snapshot(),
            &[],
        );
        writeln!(peer.get_mut(), "{}", serde_json::to_string(&obs).unwrap()).unwrap();
    }
    peer.get_ref().shutdown(std::net::Shutdown::Write).unwrap();
    rx.reader.take().unwrap().join().unwrap();
    assert!(matches!(rx.try_recv(),Ok(ObserveEvent::Observation(obs)) if obs.logical_step==32));
    assert!(matches!(rx.try_recv(), Ok(ObserveEvent::Closed)));
}

#[cfg(test)]
fn test_welcome() -> String {
    use tetris_adapter_protocol::protocol::{AssignedRole, create_welcome};
    serde_json::to_string(&create_welcome(
        1,
        PROTOCOL_VERSION,
        "rules",
        1,
        AssignedRole::Observer,
        None,
    ))
    .unwrap()
}

#[cfg(test)]
#[test]
fn invalid_welcome_is_rejected() {
    for raw in [
        r#"{"type":"welcome"}"#.to_string(),
        test_welcome().replace(PROTOCOL_VERSION, "4.0.0"),
        test_welcome().replace("\"seq\":1,", r#""seq":1,"s\u0065q":1,"#),
    ] {
        assert!(matches!(
            parse_server_line(&raw),
            Some(ObserveEvent::Error(_))
        ));
    }
}

#[cfg(test)]
#[test]
fn observer_checks_capability_union_and_required_fields() {
    for field in ["features_always", "features_optional", "features"] {
        let mut w: serde_json::Value = serde_json::from_str(&test_welcome()).unwrap();
        w["capabilities"][field] = serde_json::json!([]);
        assert!(matches!(
            parse_server_line(&w.to_string()),
            Some(ObserveEvent::Error(_))
        ));
    }
    let session = tetris_session::engine::session::SessionRuntime::new(1);
    let mut obs = serde_json::to_value(tetris_adapter::adapter::observation::build_observation(
        1,
        1,
        session.snapshot(),
        &[],
    ))
    .unwrap();
    obs.as_object_mut().unwrap().remove("combo");
    assert!(matches!(
        parse_server_line(&obs.to_string()),
        Some(ObserveEvent::Error(_))
    ));
}

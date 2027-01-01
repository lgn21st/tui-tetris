#![allow(clippy::field_reassign_with_default)] // Stepwise fixtures keep changed fields visible.

use std::io::{BufRead as _, Write as _};
use std::sync::Arc;
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};

use tetris_adapter::adapter::observation_schedule::ObservationSchedule;
use tetris_adapter::adapter::runtime::AdapterStatus;
use tetris_adapter::adapter::runtime::InboundPayload;
use tetris_adapter::adapter::server::{
    MAX_INBOUND_LINE_BYTES, ServerConfig, build_observation, run_server,
};
use tetris_adapter::adapter::{Adapter, ClientCommand, InboundCommand, OutboundMessage};
use tetris_adapter_protocol::protocol::TransitionEvent;
use tetris_adapter_protocol::protocol::create_hello;
use tetris_core::core::GameSnapshot;
use tetris_core::core::GameState;
use tetris_core::types::{CoreLastEvent, GameAction, TSpinKind};
use tetris_session::engine::session::SessionRuntime;
use tui_tetris::runtime::step_session;

mod support;
use support::{read_json_line, spawn_server};

async fn recv_next_command(rx: &mut mpsc::Receiver<InboundCommand>) -> InboundCommand {
    loop {
        let inbound = rx.recv().await.expect("expected inbound message");
        if matches!(inbound.payload, InboundPayload::Command(_)) {
            return inbound;
        }
    }
}

fn read_std_json_line(reader: &mut std::io::BufReader<std::net::TcpStream>) -> serde_json::Value {
    let mut line = String::new();
    reader.read_line(&mut line).expect("adapter read failed");
    serde_json::from_str(&line).expect("adapter returned invalid JSON")
}

#[test]
fn adapter_start_reports_the_authoritative_bind_failure() {
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let config = ServerConfig {
        host: "127.0.0.1".to_string(),
        port,
        ..ServerConfig::default()
    };

    let error = match Adapter::start(config) {
        Ok(_) => panic!("adapter unexpectedly bound an occupied port"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("failed to bind AI adapter"));
}

#[test]
fn adapter_start_returns_the_actual_ephemeral_address() {
    let adapter = Adapter::start(ServerConfig {
        host: "127.0.0.1".to_string(),
        port: 0,
        ..ServerConfig::default()
    })
    .unwrap();

    let address = adapter.listen_addr();
    assert_ne!(address.port(), 0);
}

#[test]
fn adapter_observation_event_scoring_fields_match_core_semantics() {
    // Case 1: combo=-1 must roundtrip ("no active combo chain").
    let mut snap = GameSnapshot::default();
    snap.score = 0;
    let event = CoreLastEvent {
        locked: true,
        lines_cleared: 0,
        line_clear_score: 0,
        tspin: None,
        combo: -1,
        back_to_back: false,
    };
    let obs = build_observation(1, 0, &snap, &[TransitionEvent::from(event)]);
    let v: serde_json::Value = serde_json::from_str(&serde_json::to_string(&obs).unwrap()).unwrap();
    assert_eq!(v["type"], "observation");
    assert_eq!(v["events"][0]["combo"], -1);
    assert_eq!(v["events"][0]["line_clear_score"], 0);
    assert_eq!(v["events"][0]["back_to_back"], false);

    // Case 2: line_clear_score is base-only (includes B2B; excludes combo + drop points).
    let mut snap = GameSnapshot::default();
    snap.score = 5450; // base (5400) + combo bonus (50)
    let event = CoreLastEvent {
        locked: true,
        lines_cleared: 4,
        line_clear_score: 5400,
        tspin: Some(TSpinKind::Full),
        combo: 1,
        back_to_back: true,
    };
    let obs = build_observation(2, 0, &snap, &[TransitionEvent::from(event)]);
    let v: serde_json::Value = serde_json::from_str(&serde_json::to_string(&obs).unwrap()).unwrap();
    assert_eq!(v["type"], "observation");
    assert_eq!(v["seq"], 2);
    assert_eq!(v["score"], 5450);
    assert_eq!(v["events"][0]["locked"], true);
    assert_eq!(v["events"][0]["lines_cleared"], 4);
    assert_eq!(v["events"][0]["line_clear_score"], 5400);
    assert_eq!(v["events"][0]["tspin"], "full");
    assert_eq!(v["events"][0]["combo"], 1);
    assert_eq!(v["events"][0]["back_to_back"], true);
}

#[test]
fn adapter_observation_tspin_no_line_clear_updates_score_without_event_tspin() {
    // T-Spin no-line points are awarded but not reported as a transition-event T-Spin.
    let mut snap = GameSnapshot::default();
    snap.score = 400 * (2 + 1);

    let event = CoreLastEvent {
        locked: true,
        lines_cleared: 0,
        line_clear_score: 0,
        tspin: None,
        combo: -1,
        back_to_back: false,
    };

    let obs = build_observation(3, 0, &snap, &[TransitionEvent::from(event)]);
    let v: serde_json::Value = serde_json::from_str(&serde_json::to_string(&obs).unwrap()).unwrap();
    assert_eq!(v["type"], "observation");
    assert_eq!(v["seq"], 3);
    assert_eq!(v["score"], 400 * 3);
    assert_eq!(v["events"][0]["lines_cleared"], 0);
    assert_eq!(v["events"][0]["line_clear_score"], 0);
    assert_eq!(v["events"][0]["combo"], -1);
    assert_eq!(v["events"][0]["back_to_back"], false);
    assert!(v["events"][0].get("tspin").is_none() || v["events"][0]["tspin"].is_null());
}

#[tokio::test]
async fn adapter_wire_logging_writes_raw_frames() {
    let mut log_path = std::env::temp_dir();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    log_path.push(format!(
        "tui-tetris-wire-{}-{}.log",
        std::process::id(),
        stamp
    ));

    let _ = tokio::fs::remove_file(&log_path).await;

    let config = ServerConfig {
        host: "127.0.0.1".to_string(),
        port: 0,
        protocol_version: "3.0.0".to_string(),
        max_pending_commands: 8,
        log_path: Some(log_path.to_string_lossy().to_string()),
        ..ServerConfig::default()
    };

    let (cmd_tx, _cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .expect("server did not signal ready")
        .expect("ready channel dropped");

    let (mut lines, mut write_half) = support::connect(addr).await;

    // hello
    let hello = create_hello(1, "wire-log-test", "3.0.0");
    let hello_line = serde_json::to_string(&hello).unwrap();
    support::write_raw_line(&mut write_half, hello_line).await;

    let welcome_line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("expected welcome line");
    let welcome_v: serde_json::Value = serde_json::from_str(&welcome_line).unwrap();
    assert_eq!(welcome_v["type"], "welcome");
    assert_eq!(welcome_v["seq"], 1);

    drop(write_half);

    // Wait until the wire log contains both frames.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        if let Ok(contents) = tokio::fs::read_to_string(&log_path).await
            && contents.contains("\"type\":\"hello\"")
            && contents.contains("\"type\":\"welcome\"")
        {
            // Ensure raw JSON lines only (no prefixes).
            for line in contents.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                assert!(line.starts_with('{'));
                assert!(line.ends_with('}'));
            }
            break;
        }

        if tokio::time::Instant::now() >= deadline {
            let contents = tokio::fs::read_to_string(&log_path)
                .await
                .unwrap_or_default();
            panic!("wire log did not contain expected frames: {}", contents);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let _ = tokio::fs::remove_file(&log_path).await;
    server_handle.abort();
}

#[tokio::test]
async fn adapter_hello_command_ack_and_observation() {
    let config = support::server_config();

    let (cmd_tx, mut cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .expect("server did not signal ready")
        .expect("ready channel dropped");

    let (mut lines, mut write_half) = support::connect(addr).await;

    // hello
    let hello = create_hello(1, "e2e-test", "3.0.0");
    let hello_line = serde_json::to_string(&hello).unwrap();
    support::write_raw_line(&mut write_half, hello_line).await;

    let welcome_line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("expected welcome line");
    let welcome_v: serde_json::Value = serde_json::from_str(&welcome_line).unwrap();
    assert_eq!(welcome_v["type"], "welcome");
    assert_eq!(welcome_v["seq"], 1);

    // command
    let cmd_line = r#"{"type":"command","seq":2,"ts":1,"mode":"action","actions":["moveLeft"]}"#;
    support::write_raw_line(&mut write_half, cmd_line).await;

    let inbound = tokio::time::timeout(Duration::from_secs(2), recv_next_command(&mut cmd_rx))
        .await
        .unwrap();
    assert_eq!(inbound.seq, 2);
    match &inbound.payload {
        InboundPayload::Command(ClientCommand::Actions {
            actions,
            restart_seed,
            ..
        }) => {
            assert_eq!(actions.as_slice(), [GameAction::MoveLeft]);
            assert_eq!(*restart_seed, None);
        }
        _ => panic!("unexpected inbound payload"),
    }

    // Apply through the production protocol/session driver.
    let mut driver = support::TestClock::new(1, 20);
    driver.handle(inbound);

    let ack_line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("expected ack line");
    let ack_v: serde_json::Value = serde_json::from_str(&ack_line).unwrap();
    assert_eq!(ack_v["type"], "ack");
    assert_eq!(ack_v["seq"], 2);

    let obs_line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("expected observation line");
    let obs_v: serde_json::Value = serde_json::from_str(&obs_line).unwrap();
    assert_eq!(obs_v["type"], "observation");
    assert_eq!(obs_v["type"], "observation");

    server_handle.abort();
}

#[tokio::test]
async fn adapter_broadcast_observation_arc_fanout() {
    let config = support::server_config();

    let (cmd_tx, _cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .expect("server did not signal ready")
        .expect("ready channel dropped");

    async fn connect_and_handshake(
        addr: std::net::SocketAddr,
        name: &str,
    ) -> (
        tokio::io::Lines<BufReader<tokio::net::tcp::OwnedReadHalf>>,
        tokio::net::tcp::OwnedWriteHalf,
    ) {
        let (mut lines, mut write_half) = support::connect(addr).await;

        let hello = create_hello(1, name, "3.0.0");
        let hello_line = serde_json::to_string(&hello).unwrap();
        support::write_raw_line(&mut write_half, hello_line).await;

        // welcome
        let welcome_line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .expect("expected welcome line");
        let welcome_v: serde_json::Value = serde_json::from_str(&welcome_line).unwrap();
        assert_eq!(welcome_v["type"], "welcome");

        (lines, write_half)
    }

    let (mut lines_a, _write_a) = connect_and_handshake(addr, "fanout-a").await;
    let (mut lines_b, _write_b) = connect_and_handshake(addr, "fanout-b").await;

    let mut gs = GameState::new(1);
    gs.start();
    let snap = gs.snapshot();
    let obs = build_observation(123, 0, &snap, &[]);

    out_tx
        .send(OutboundMessage::BroadcastObservationArc { obs: Arc::new(obs) })
        .unwrap();

    let line_a = tokio::time::timeout(Duration::from_secs(2), lines_a.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("expected broadcast observation for a");
    let v_a: serde_json::Value = serde_json::from_str(&line_a).unwrap();
    assert_eq!(v_a["type"], "observation");

    let line_b = tokio::time::timeout(Duration::from_secs(2), lines_b.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("expected broadcast observation for b");
    let v_b: serde_json::Value = serde_json::from_str(&line_b).unwrap();
    assert_eq!(v_b["type"], "observation");

    server_handle.abort();
}

#[tokio::test]
async fn adapter_does_not_ack_until_game_loop_applies() {
    let config = support::server_config();

    let (cmd_tx, mut cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .unwrap()
        .unwrap();

    let (mut lines, mut write_half) = support::connect(addr).await;

    // hello (disable snapshot request to keep cmd_rx predictable)
    let mut hello = create_hello(1, "ack-test", "3.0.0");
    hello.requested.stream_observations = false;
    support::write_json_line(&mut write_half, &hello).await;

    let _welcome = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    // command
    let cmd_line = r#"{"type":"command","seq":2,"ts":1,"mode":"action","actions":["moveLeft"]}"#;
    support::write_raw_line(&mut write_half, cmd_line).await;

    let inbound = tokio::time::timeout(Duration::from_secs(2), recv_next_command(&mut cmd_rx))
        .await
        .unwrap();
    assert_eq!(inbound.seq, 2);

    // No ack should be emitted until the game loop applies and sends it.
    assert!(
        tokio::time::timeout(Duration::from_millis(150), lines.next_line())
            .await
            .is_err()
    );

    let mut driver = support::TestClock::new(1, 20);
    driver.handle(inbound);

    let ack_line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&ack_line).unwrap();
    assert_eq!(v["type"], "ack");
    assert_eq!(v["seq"], 2);

    server_handle.abort();
}

#[tokio::test]
async fn adapter_emits_status_updates_on_connect_and_controller() {
    let config = support::server_config();

    let (cmd_tx, _cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();
    let (status_tx, mut status_rx) = watch::channel(AdapterStatus {
        client_count: 0,
        controller_id: None,
        streaming_count: 0,
    });

    let server_handle = tokio::spawn(async move {
        run_server(config, cmd_tx, out_rx, Some(ready_tx), Some(status_tx))
            .await
            .expect("adapter status test server failed");
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .unwrap()
        .unwrap();

    // Initial status (0 clients).
    tokio::time::timeout(Duration::from_secs(2), status_rx.changed())
        .await
        .unwrap()
        .expect("status channel closed");
    let st0 = *status_rx.borrow_and_update();
    assert_eq!(st0.client_count, 0);
    assert_eq!(st0.streaming_count, 0);

    let (mut lines, mut write_half) = support::connect(addr).await;

    // Wait until we see client_count >= 1.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        if let Ok(Ok(())) =
            tokio::time::timeout(Duration::from_millis(50), status_rx.changed()).await
        {
            let st = *status_rx.borrow_and_update();
            if st.client_count >= 1 {
                break;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("did not observe client_count >= 1");
        }
    }

    // hello makes this client controller.
    let hello = create_hello(1, "status-test", "3.0.0");
    support::write_json_line(&mut write_half, &hello).await;

    let _welcome_line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    // Status should eventually show controller_id set and stream_observations enabled.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        if let Ok(Ok(())) =
            tokio::time::timeout(Duration::from_millis(50), status_rx.changed()).await
        {
            let st = *status_rx.borrow_and_update();
            if st.controller_id.is_some() && st.streaming_count >= 1 {
                break;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("did not observe controller_id set and streaming_count >= 1");
        }
    }

    server_handle.abort();
}

#[tokio::test]
async fn adapter_hello_enqueues_snapshot_request() {
    let config = support::server_config();

    let (cmd_tx, mut cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .expect("server did not signal ready")
        .expect("ready channel dropped");

    let stream = TcpStream::connect(addr).await.expect("connect failed");
    let (_read_half, mut write_half) = stream.into_split();

    let hello = create_hello(1, "snapshot-test", "3.0.0");
    support::write_json_line(&mut write_half, &hello).await;

    let inbound = tokio::time::timeout(Duration::from_secs(2), cmd_rx.recv())
        .await
        .unwrap()
        .expect("expected inbound message");
    assert_eq!(inbound.seq, 1);
    assert!(matches!(inbound.payload, InboundPayload::SnapshotRequest));

    server_handle.abort();
}

#[tokio::test]
async fn adapter_hello_snapshot_request_waits_for_bounded_queue_capacity() {
    let config = support::server_config_with_capacity(1);
    let (server, addr, mut cmd_rx, _out_tx) = spawn_server(config, 1).await;

    let mut clients = Vec::new();
    for name in ["snapshot-a", "snapshot-b"] {
        let (mut lines, mut write_half) = support::connect(addr).await;
        let hello = create_hello(1, name, "3.0.0");
        support::write_json_line(&mut write_half, &hello).await;
        let welcome = read_json_line(&mut lines).await;
        assert_eq!(welcome["type"], "welcome");
        clients.push((write_half, lines));
    }

    let first = tokio::time::timeout(Duration::from_secs(2), cmd_rx.recv())
        .await
        .unwrap()
        .expect("first snapshot request");
    assert!(matches!(first.payload, InboundPayload::SnapshotRequest));

    let second = tokio::time::timeout(Duration::from_secs(2), cmd_rx.recv())
        .await
        .unwrap()
        .expect("second snapshot request");
    assert!(matches!(second.payload, InboundPayload::SnapshotRequest));

    drop(clients);
    server.abort();
}

#[test]
fn production_session_replies_through_the_originating_client_mailbox() {
    let config = support::server_config_with_capacity(8);
    let mut adapter = Some(Adapter::start(config).unwrap());
    let addr = adapter.as_ref().unwrap().listen_addr();
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());

    let hello = create_hello(1, "production-session", "3.0.0");
    stream
        .write_all(serde_json::to_string(&hello).unwrap().as_bytes())
        .unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
    assert_eq!(read_std_json_line(&mut reader)["type"], "welcome");

    std::thread::sleep(Duration::from_millis(10));
    let mut session = SessionRuntime::new(1);
    let mut observations = ObservationSchedule::new(session.snapshot(), 20);
    step_session(&mut adapter, &mut session, &mut observations, &[], true);
    assert_eq!(read_std_json_line(&mut reader)["type"], "observation");

    stream
        .write_all(br#"{"type":"command","seq":2,"ts":1,"mode":"action","actions":["moveLeft"]}"#)
        .unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
    std::thread::sleep(Duration::from_millis(10));
    step_session(&mut adapter, &mut session, &mut observations, &[], true);

    let ack = read_std_json_line(&mut reader);
    assert_eq!(ack["type"], "ack");
    assert_eq!(ack["seq"], 2);
}

#[tokio::test]
async fn adapter_place_maps_to_place_command() {
    let config = support::server_config_with_capacity(8);

    let (cmd_tx, mut cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .unwrap()
        .unwrap();

    let (mut lines, mut write_half) = support::connect(addr).await;

    let hello = create_hello(1, "place-test", "3.0.0");
    support::write_json_line(&mut write_half, &hello).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap();

    let cmd = r#"{"type":"command","seq":2,"ts":1,"mode":"place","place":{"x":3,"rotation":"east","useHold":false}}"#;
    support::write_raw_line(&mut write_half, cmd).await;

    let inbound = tokio::time::timeout(Duration::from_secs(2), recv_next_command(&mut cmd_rx))
        .await
        .unwrap();
    assert_eq!(inbound.seq, 2);
    match inbound.payload {
        InboundPayload::Command(ClientCommand::Place {
            x,
            rotation,
            use_hold,
        }) => {
            assert_eq!(x, 3);
            assert_eq!(rotation, tetris_core::types::Rotation::East);
            assert!(!use_hold);
        }
        _ => panic!("expected place command"),
    }

    server_handle.abort();
}

#[tokio::test]
async fn adapter_backpressure_returns_error() {
    let config = support::server_config_with_capacity(1);

    let (cmd_tx, mut cmd_rx) = mpsc::channel::<InboundCommand>(1);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .unwrap()
        .unwrap();

    let (mut lines, mut write_half) = support::connect(addr).await;

    let mut hello = create_hello(1, "e2e-test", "3.0.0");
    // Keep the inbound command queue empty (hello snapshot would fill it).
    hello.requested.stream_observations = false;
    support::write_json_line(&mut write_half, &hello).await;
    // welcome
    let _ = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap();

    // Send two commands without draining cmd_rx; second should backpressure.
    let cmd1 = r#"{"type":"command","seq":2,"ts":1,"mode":"action","actions":["moveLeft"]}"#;
    let cmd2 = r#"{"type":"command","seq":3,"ts":1,"mode":"action","actions":["moveRight"]}"#;
    write_half.write_all(cmd1.as_bytes()).await.unwrap();
    write_half.write_all(b"\n").await.unwrap();
    support::write_raw_line(&mut write_half, cmd2).await;

    // Read the error before draining the queue, keeping the backpressure state deterministic.
    let mut got_backpressure = false;
    let mut got_retry_after = false;
    for _ in 0..10 {
        let next = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
            .await
            .unwrap();
        let line = next.unwrap().unwrap();
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        if v["type"] == "error" && v["seq"] == 3 && v["code"] == "backpressure" {
            got_backpressure = true;
            got_retry_after = v
                .get("retry_after_ms")
                .and_then(|x| x.as_u64())
                .is_some_and(|n| n >= 1);
            break;
        }
    }
    assert!(got_backpressure);
    assert!(got_retry_after);

    // First should be queued.
    let first = tokio::time::timeout(Duration::from_secs(2), recv_next_command(&mut cmd_rx))
        .await
        .unwrap();
    assert_eq!(first.seq, 2);

    // Ensure the backpressured command was NOT enqueued.
    assert!(
        tokio::time::timeout(Duration::from_millis(100), recv_next_command(&mut cmd_rx))
            .await
            .is_err()
    );

    // Retry with a new, larger seq after draining the queue should succeed.
    let cmd3 = r#"{"type":"command","seq":4,"ts":1,"mode":"action","actions":["moveRight"]}"#;
    support::write_raw_line(&mut write_half, cmd3).await;

    let retried = tokio::time::timeout(Duration::from_secs(2), recv_next_command(&mut cmd_rx))
        .await
        .unwrap();
    assert_eq!(retried.seq, 4);

    server_handle.abort();
}

#[tokio::test]
async fn adapter_observation_timers_roundtrip_over_tcp() {
    let config = support::server_config();

    let (cmd_tx, _cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .expect("server did not signal ready")
        .expect("ready channel dropped");

    let (mut lines, mut write_half) = support::connect(addr).await;

    let hello = create_hello(1, "timers-roundtrip", "3.0.0");
    support::write_json_line(&mut write_half, &hello).await;

    // welcome
    let welcome_line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("expected welcome line");
    let welcome_v: serde_json::Value = serde_json::from_str(&welcome_line).unwrap();
    assert_eq!(welcome_v["type"], "welcome");

    let mut snap = GameSnapshot::default();
    snap.timers.drop_ms = 12;
    snap.timers.lock_ms = 34;
    snap.timers.line_clear_ms = 56;
    let obs = build_observation(200, 0, &snap, &[]);

    out_tx
        .send(OutboundMessage::BroadcastObservationArc { obs: Arc::new(obs) })
        .unwrap();

    let obs_line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("expected observation line");
    let obs_v: serde_json::Value = serde_json::from_str(&obs_line).unwrap();
    assert_eq!(obs_v["type"], "observation");
    assert_eq!(obs_v["seq"], 200);
    assert_eq!(obs_v["timers"]["drop_ms"], 12);
    assert_eq!(obs_v["timers"]["lock_ms"], 34);
    assert_eq!(obs_v["timers"]["line_clear_ms"], 56);

    server_handle.abort();
}

#[tokio::test]
async fn unparseable_json_has_no_trustworthy_correlation() {
    let config = support::server_config_with_capacity(8);

    let (cmd_tx, _cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .unwrap()
        .unwrap();

    let (mut lines, mut write_half) = support::connect(addr).await;

    // Invalid JSON but includes seq=9.
    let bad = r#"{"type":"command","seq":9,"ts":1,"mode":"action","actions":["moveLeft"]"#;
    support::write_raw_line(&mut write_half, bad).await;

    let line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["type"], "error");
    assert_eq!(v["code"], "invalid_command");
    assert_eq!(v["seq"], 0);

    server_handle.abort();
}

#[tokio::test]
async fn controller_disconnect_promotes_next_client() {
    let config = support::server_config();

    let (cmd_tx, mut cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();
    let (status_tx, mut status_rx) = watch::channel(AdapterStatus {
        client_count: 0,
        controller_id: None,
        streaming_count: 0,
    });

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), Some(status_tx)).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .unwrap()
        .unwrap();

    // Client 1 (becomes controller)
    let (mut l1, mut w1) = support::connect(addr).await;
    let hello1 = create_hello(1, "c1", "3.0.0");
    support::write_json_line(&mut w1, &hello1).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), l1.next_line())
        .await
        .unwrap();

    // Client 2 (observer initially)
    let (mut l2, mut w2) = support::connect(addr).await;
    let hello2 = create_hello(1, "c2", "3.0.0");
    support::write_json_line(&mut w2, &hello2).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), l2.next_line())
        .await
        .unwrap();

    // Invalid UTF-8 exercises the error cleanup path, not only clean EOF.
    w1.write_all(&[0xff, b'\n']).await.unwrap();
    w1.flush().await.unwrap();
    drop(w1);
    drop(l1);

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if status_rx.borrow().controller_id == Some(2) {
                break;
            }
            status_rx.changed().await.unwrap();
        }
    })
    .await
    .expect("controller promotion timed out");

    // Client2 sends a command; should now be accepted and queued.
    let cmd = r#"{"type":"command","seq":2,"ts":1,"mode":"action","actions":["moveLeft"]}"#;
    support::write_raw_line(&mut w2, cmd).await;

    let inbound = tokio::time::timeout(Duration::from_secs(2), recv_next_command(&mut cmd_rx))
        .await
        .unwrap();
    assert_eq!(inbound.seq, 2);

    server_handle.abort();
}

#[tokio::test]
async fn unhandshaken_client_is_not_promoted_on_controller_disconnect() {
    let config = support::server_config();

    let (cmd_tx, _cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();
    let (status_tx, mut status_rx) = watch::channel(AdapterStatus {
        client_count: 0,
        controller_id: None,
        streaming_count: 0,
    });

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), Some(status_tx)).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .unwrap()
        .unwrap();

    let (mut l1, mut w1) = support::connect(addr).await;
    support::write_json_line(&mut w1, &create_hello(1, "controller", "3.0.0")).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), l1.next_line())
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if status_rx.borrow().controller_id == Some(1) {
                break;
            }
            status_rx.changed().await.unwrap();
        }
    })
    .await
    .expect("controller hello timed out");

    let (_l2, _w2) = support::connect(addr).await;
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if status_rx.borrow().client_count == 2 {
                break;
            }
            status_rx.changed().await.unwrap();
        }
    })
    .await
    .expect("second connect timed out");

    drop(w1);
    drop(l1);

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let status = *status_rx.borrow();
            if status.client_count == 1 && status.controller_id.is_none() {
                break;
            }
            status_rx.changed().await.unwrap();
        }
    })
    .await
    .expect("unhandshaken client was promoted or controller lingered");

    server_handle.abort();
}

#[tokio::test]
async fn adapter_unknown_message_type_echoes_seq() {
    let config = support::server_config();

    let (cmd_tx, _cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();

    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });

    let addr = tokio::time::timeout(Duration::from_secs(2), ready_rx)
        .await
        .unwrap()
        .unwrap();

    let (mut lines, mut write_half) = support::connect(addr).await;

    let hello = create_hello(1, "unknown-test", "3.0.0");
    support::write_json_line(&mut write_half, &hello).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap();

    // Unknown type with seq=9 should return invalid_command and echo seq.
    let msg = r#"{"type":"wat","seq":9,"ts":1}"#;
    support::write_raw_line(&mut write_half, msg).await;

    let line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["type"], "error");
    assert_eq!(v["seq"], 9);
    assert_eq!(v["code"], "invalid_command");

    server_handle.abort();
}

#[tokio::test]
async fn adapter_disconnects_frames_that_exceed_the_inbound_limit() {
    let config = support::server_config();
    let (cmd_tx, _cmd_rx) = mpsc::channel::<InboundCommand>(8);
    let (_out_tx, out_rx) = mpsc::unbounded_channel::<OutboundMessage>();
    let (ready_tx, ready_rx) = oneshot::channel();
    let server_handle = tokio::spawn(async move {
        let _ = run_server(config, cmd_tx, out_rx, Some(ready_tx), None).await;
    });
    let addr = ready_rx.await.expect("server ready");

    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let oversized = vec![b' '; MAX_INBOUND_LINE_BYTES + 1];
    let _ = stream.write_all(&oversized).await;
    let _ = stream.shutdown().await;

    let mut byte = [0u8; 1];
    match tokio::time::timeout(Duration::from_secs(2), stream.read(&mut byte)).await {
        Ok(Ok(0)) | Ok(Err(_)) => {}
        Ok(Ok(count)) => panic!("server wrote {count} bytes instead of closing oversized frame"),
        Err(_) => panic!("server did not close oversized frame"),
    }

    server_handle.abort();
}

#[test]
fn same_step_snapshot_repeats_lock_events_and_ack_identity() {
    let mut adapter = Some(Adapter::start(support::server_config_with_capacity(8)).unwrap());
    let addr = adapter.as_ref().unwrap().listen_addr();
    let mut session = SessionRuntime::new(1);
    let mut schedule = ObservationSchedule::new(session.snapshot(), 20);
    // Keep the first broadcast off the socket so it cannot race the hello reply.
    let (_, first) = tui_tetris::runtime::advance(
        &mut session,
        &mut schedule,
        std::iter::empty(),
        &[tetris_core::types::GameAction::HardDrop],
        true,
    );
    let OutboundMessage::BroadcastObservationArc { obs: first } = first.unwrap();
    let first = serde_json::to_value(first.as_ref()).unwrap();
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    writeln!(
        stream,
        "{}",
        serde_json::to_string(&create_hello(1, "late", "3.2.0")).unwrap()
    )
    .unwrap();
    let mut reader = std::io::BufReader::new(stream);
    assert_eq!(read_std_json_line(&mut reader)["type"], "welcome");
    // Wait for actual queue entries so the test controls the exact tick boundary.
    let mut receive = || {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(msg) = adapter.as_mut().unwrap().try_recv() {
                break msg;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "missing queued message"
            );
            std::thread::yield_now();
        }
    };
    let request = receive();
    assert!(matches!(request.payload, InboundPayload::SnapshotRequest));
    let (_, broadcast) = tui_tetris::runtime::advance(
        &mut session,
        &mut schedule,
        std::iter::once(request),
        &[],
        true,
    );
    assert!(broadcast.is_none());
    let obs = read_std_json_line(&mut reader);
    assert_eq!(obs["logical_step"], 1);
    assert_eq!(obs["events"].as_array().unwrap().len(), 1);

    assert_eq!(obs["events"], first["events"]);
    assert_eq!(obs["state_hash"], first["state_hash"]);
    assert_ne!(obs["seq"], first["seq"]);

    for (seq, action) in [(2, "moveLeft"), (3, "hardDrop")] {
        let command = serde_json::json!({
            "type": "command", "seq": seq, "ts": 1,
            "mode": "action", "actions": [action]
        });
        writeln!(reader.get_mut(), "{command}").unwrap();
    }
    let commands = [receive(), receive()];
    let (transition, broadcast) = tui_tetris::runtime::advance(
        &mut session,
        &mut schedule,
        commands.into_iter(),
        &[tetris_core::types::GameAction::MoveRight],
        true,
    );
    assert_eq!(transition.command_outcomes.len(), 2);
    assert!(transition.command_outcomes.iter().all(Result::is_ok));
    assert_eq!(session.logical_step(), 3);
    assert_eq!(session.snapshot().active.unwrap().x, 4);
    assert!(adapter.as_ref().unwrap().send(broadcast.unwrap()));
    let mut acks = Vec::new();
    let mut frame = None;
    for _ in 0..3 {
        let msg = read_std_json_line(&mut reader);
        match msg["type"].as_str() {
            Some("ack") => acks.push(msg),
            Some("observation") => frame = Some(msg),
            _ => panic!("unexpected message {msg}"),
        }
    }
    let frame = frame.unwrap();
    assert_eq!(frame["logical_step"], 3);
    assert_eq!(frame["events"].as_array().unwrap().len(), 1);
    assert_eq!(acks.len(), 2);
    for (seq, ack) in (2..=3).zip(acks) {
        assert_eq!(ack["seq"], seq);
        assert_eq!(ack["applied_step"], 3);
        assert_eq!(ack["state_hash"], frame["state_hash"]);
    }
}

#[test]
fn automatic_top_out_flushes_even_with_initial_request_pending() {
    let adapter = Adapter::start(support::server_config_with_capacity(8)).unwrap();
    let mut session = SessionRuntime::new(3);
    let mut schedule = ObservationSchedule::new(session.snapshot(), 1);
    let mut socket = std::net::TcpStream::connect(adapter.listen_addr()).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let hello = serde_json::to_string(&create_hello(1, "drain", "3.2.1")).unwrap();
    writeln!(socket, "{hello}").unwrap();
    let mut reader = std::io::BufReader::new(socket);
    assert_eq!(read_std_json_line(&mut reader)["protocol_version"], "3.6.4");
    // Advance gravity alone. Leave the hello request queued and suppress broadcasts.
    for _ in 0..50_000 {
        tui_tetris::runtime::advance(&mut session, &mut schedule, std::iter::empty(), &[], false);
        if session.game().game_over() {
            break;
        }
    }
    assert!(session.game().game_over());
    adapter.shutdown(&session, &mut schedule).unwrap();
    let obs = read_std_json_line(&mut reader);
    assert_eq!(obs["type"], "observation");
    assert_eq!(obs["logical_step"], session.logical_step());
    assert_eq!(obs["game_over"], true);
    assert_eq!(reader.read_line(&mut String::new()).unwrap(), 0);
}

#[test]
fn live_budget_exit_flushes_five_lock_result_before_eof() {
    use std::process::{Child, Command, Stdio};
    struct Guard(Child);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let addr = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut child = Guard(
        Command::new(env!("CARGO_BIN_EXE_tui-tetris"))
            .args(["headless", "--seed", "3", "--budget-pieces", "6"])
            .env("TETRIS_AI_HOST", "127.0.0.1")
            .env("TETRIS_AI_PORT", addr.port().to_string())
            .env_remove("TETRIS_AI_LOG_PATH")
            .env_remove("TETRIS_AI_DISABLED")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut socket = loop {
        if let Ok(socket) = std::net::TcpStream::connect(addr) {
            break socket;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    };
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let hello = serde_json::to_string(&create_hello(1, "budget", "3.5.0")).unwrap();
    let command = serde_json::json!({
        "type":"command","seq":2,"ts":1,"mode":"action","actions":vec!["hardDrop";5]
    });
    writeln!(socket, "{hello}\n{command}").unwrap();
    let mut ack = None;
    let mut last = None;
    let mut reader = std::io::BufReader::new(socket);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 {
            break;
        }
        assert!(line.ends_with('\n'));
        let frame: serde_json::Value = serde_json::from_str(&line).unwrap();
        match frame["type"].as_str().unwrap() {
            "welcome" => assert_eq!(frame["role"], "controller"),
            "ack" => {
                assert!(ack.replace(frame).is_none());
                last = None;
            }
            "observation" => last = Some(frame),
            _ => panic!("unexpected frame {frame}"),
        }
    }
    let ack = ack.unwrap();
    let obs = last.unwrap();
    assert_eq!(ack["correlation_seq"], 2);
    assert_eq!(ack["applied_step"], obs["logical_step"]);
    assert_eq!(ack["state_hash"], obs["state_hash"]);
    assert_eq!(obs["game_over"], false);
    assert_eq!(obs["piece_id"], 6);
    assert_eq!(obs["board_id"], 5);
    assert_eq!(obs["events"].as_array().unwrap().len(), 4);
    assert!(child.0.wait().unwrap().success());
    let report = std::io::read_to_string(child.0.stdout.take().unwrap()).unwrap();
    assert!(report.contains("budget_reached=1"));
    assert!(report.contains("topped_out=0"));
}

#[test]
fn shutdown_without_subscribers() {
    let adapter = Adapter::start(support::server_config_with_capacity(1)).unwrap();
    let session = SessionRuntime::new(1);
    let mut schedule = ObservationSchedule::new(session.snapshot(), 1);
    adapter.shutdown(&session, &mut schedule).unwrap();
}

#[cfg(unix)]
#[test]
fn closed_report_pipe_returns_an_io_error_without_panicking() {
    use std::process::{Command, Stdio};
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = Command::new(env!("CARGO_BIN_EXE_tui-tetris"))
        .args(["headless", "--budget-pieces", "1"])
        .env("TETRIS_AI_PORT", "0")
        .env("TETRIS_AI_HOST", "127.0.0.1")
        .env_remove("TETRIS_AI_LOG_PATH")
        .env_remove("TETRIS_AI_DISABLED")
        .stdout(Stdio::from(writer))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("panicked"));
}

#[tokio::test]
async fn guarded_tcp_batch_checks_each_pose_and_acks_blocked_movement() {
    use serde_json::json;
    let (server, addr, mut inbound, _out) = spawn_server(support::server_config(), 8).await;
    let (mut lines, mut writer) = support::connect(addr).await;
    let mut hello = create_hello(1, "guards", "3.6.4");
    hello.requested.stream_observations = false;
    support::write_json_line(&mut writer, &hello).await;
    let welcome = read_json_line(&mut lines).await;
    assert_eq!(welcome["capabilities"]["action_precondition"], true);
    assert_eq!(welcome["capabilities"]["action_y_range"], true);
    assert_eq!(welcome["capabilities"]["include_before"], true);
    let mut session = SessionRuntime::new(3);
    let mut schedule = ObservationSchedule::new(session.snapshot(), 20);
    let initial = build_observation(1, 0, session.snapshot(), &[]);
    let id = json!({"episode_id":initial.episode_id,"active_id":initial.active_id.unwrap()});
    let mut strict = id.clone();
    strict["y"] = json!(initial.active.unwrap().y);
    // No stream: the client misses a gravity step before its batch executes.
    for _ in 0..100 {
        session.transition(&Default::default());
        if json!(session.game().active().unwrap().y) != strict["y"] {
            break;
        }
    }
    let actual = session.game().active().unwrap();
    let mut range = id.clone();
    range["y_range"] = json!({"min": strict["y"], "max":actual.y});
    let mut old_x = id.clone();
    old_x["y_range"] = json!({"min":-128,"max":-100});
    old_x["x"] = json!(actual.x);
    let mut commands = Vec::new();
    for (seq, guard, actions) in [
        (2, strict, vec!["hardDrop"]),
        (3, range, vec!["moveLeft"; 10]),
        (4, old_x, vec!["hardDrop"]),
        (5, id.clone(), vec!["moveLeft"]),
        (6, id.clone(), vec![]),
        (7, id, vec![]),
    ] {
        let mut request = json!({"type":"command","seq":seq,"ts":0,"mode":"action","actions":actions,
            "include_before":seq!=7});
        if seq != 6 {
            request["precondition"] = guard;
        }
        support::write_json_line(&mut writer, &request).await;
        commands.push(
            tokio::time::timeout(Duration::from_secs(2), inbound.recv())
                .await
                .unwrap()
                .unwrap(),
        );
    }
    tui_tetris::runtime::advance(
        &mut session,
        &mut schedule,
        commands.into_iter(),
        &[],
        false,
    );
    let mut replies = Vec::new();
    for seq in 2..=7 {
        let reply = read_json_line(&mut lines).await;
        assert_eq!(reply["seq"], seq);
        if seq == 2 || seq == 4 {
            assert_eq!(reply["code"], "precondition_failed");
            assert_eq!(reply["decision_step"], session.logical_step());
            assert_eq!(
                reply["reason"],
                if seq == 2 { "y_mismatch" } else { "x_mismatch" }
            );
            for key in ["applied_step", "state_hash", "before"] {
                assert!(reply.get(key).is_none());
            }
        } else {
            assert!(reply.get("decision_step").is_none());
            assert_eq!(reply["type"], "ack");
            if seq == 7 {
                assert!(reply.get("before").is_none());
            } else {
                assert_eq!(reply["before"]["active"]["y"], actual.y);
            }
            assert_eq!(reply["applied_step"], session.logical_step());
        }
        replies.push(reply);
    }
    assert_eq!(replies[1]["before"]["active"]["x"], actual.x);
    assert_ne!(replies[1]["before"], replies[3]["before"]);
    assert_eq!(replies[3]["before"], replies[4]["before"]);
    assert_eq!(replies[1]["state_hash"], replies[4]["state_hash"]);
    assert_eq!(session.game().piece_id(), 1);
    server.abort();
}

#[tokio::test]
async fn rejected_guard_refresh_uses_the_decision_step_even_when_frames_coalesce() {
    use serde_json::json;
    let (server, addr, mut inbound, out) = spawn_server(support::server_config(), 8).await;
    let (mut lines, mut writer) = support::connect(addr).await;
    // 3.4 clients can keep using their existing guard shape.
    support::write_json_line(&mut writer, &create_hello(1, "refresh", "3.4.0")).await;
    assert_eq!(read_json_line(&mut lines).await["type"], "welcome");
    let mut session = SessionRuntime::new(3);
    let mut schedule = ObservationSchedule::new(session.snapshot(), 1);
    let mut receive = async || {
        tokio::time::timeout(Duration::from_secs(2), inbound.recv())
            .await
            .unwrap()
            .unwrap()
    };
    receive().await.reply_snapshot(&session, &mut schedule);
    let old = read_json_line(&mut lines).await;
    let mut batch = Vec::new();
    for seq in 2..=3 {
        let request = json!({"type":"command","seq":seq,"ts":0,"mode":"action","actions":["hardDrop"],
            "precondition":{"episode_id":old["episode_id"],"active_id":old["active_id"]}});
        support::write_json_line(&mut writer, &request).await;
        batch.push(receive().await);
    }
    let (_, skipped) =
        tui_tetris::runtime::advance(&mut session, &mut schedule, batch.into_iter(), &[], true);
    assert!(skipped.is_some());
    let ack = read_json_line(&mut lines).await;
    let rejection = read_json_line(&mut lines).await;
    assert_eq!(ack["seq"], 2);
    assert_eq!(rejection["seq"], 3);
    assert_eq!(rejection["code"], "precondition_failed");
    assert_eq!(rejection["reason"], "active_id_mismatch");
    let decision = rejection["decision_step"].as_u64().unwrap();
    assert_eq!(decision, session.logical_step());
    assert_eq!(ack["applied_step"], decision);
    assert!(old["logical_step"].as_u64().unwrap() < decision);
    // Discard the exact-step broadcast. Wait for normal 1 Hz cadence.
    for _ in 0..64 {
        let (_, next) = tui_tetris::runtime::advance(
            &mut session,
            &mut schedule,
            std::iter::empty(),
            &[],
            true,
        );
        if let Some(frame) = next {
            out.send(frame).unwrap();
            break;
        }
    }
    let fresh = read_json_line(&mut lines).await;
    assert!(fresh["logical_step"].as_u64().unwrap() > decision);
    assert_ne!(fresh["active_id"], old["active_id"]);
    assert_eq!(fresh["piece_id"], 2);
    server.abort();
}

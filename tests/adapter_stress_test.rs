use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use tetris_adapter::adapter::OutboundMessage;
use tetris_adapter::adapter::server::build_observation;
use tetris_adapter_protocol::protocol::{RequestedRole, create_hello};
use tetris_core::core::GameState;

mod support;
use support::{read_json_line, spawn_server};

async fn hello(addr: std::net::SocketAddr, name: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let mut hello = create_hello(1, name, "3.0.0");
    hello.requested.role = Some(RequestedRole::Observer);
    stream
        .write_all(serde_json::to_string(&hello).unwrap().as_bytes())
        .await
        .unwrap();
    stream.write_all(b"\n").await.unwrap();
    stream.flush().await.unwrap();
    stream
}

#[tokio::test]
async fn disconnect_storm_leaves_broker_responsive() {
    let config = support::server_config();
    let (server, addr, mut commands, _outbound) = spawn_server(config, 512).await;
    let drain = tokio::spawn(async move { while commands.recv().await.is_some() {} });

    for index in 0..200 {
        let stream = hello(addr, &format!("storm-{index}")).await;
        let (read, _) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        assert_eq!(read_json_line(&mut lines).await["type"], "welcome");
    }

    let stream = hello(addr, "healthy-after-storm").await;
    let (read, _) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let welcome = read_json_line(&mut lines).await;
    assert_eq!(welcome["type"], "welcome");
    assert_eq!(welcome["role"], "observer");

    server.abort();
    drain.abort();
}

#[tokio::test]
async fn stalled_client_does_not_block_a_new_healthy_client() {
    let config = support::server_config();
    let (server, addr, mut commands, _outbound) = spawn_server(config, 512).await;
    let drain = tokio::spawn(async move { while commands.recv().await.is_some() {} });

    let slow = hello(addr, "slow").await;
    let (slow_read, mut slow_write) = slow.into_split();
    let mut slow_lines = BufReader::new(slow_read).lines();
    assert_eq!(read_json_line(&mut slow_lines).await["type"], "welcome");
    let flood = tokio::spawn(async move {
        for seq in 2..50_000u64 {
            let line = format!(
                "{{\"type\":\"command\",\"seq\":{seq},\"ts\":1,\"mode\":\"action\",\"actions\":[\"moveLeft\"]}}\n"
            );
            if slow_write.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });

    let healthy = tokio::time::timeout(Duration::from_secs(2), hello(addr, "healthy"))
        .await
        .expect("healthy client connect blocked");
    let (read, _) = healthy.into_split();
    let mut lines = BufReader::new(read).lines();
    assert_eq!(read_json_line(&mut lines).await["type"], "welcome");

    flood.abort();
    server.abort();
    drain.abort();
}

#[tokio::test]
async fn reliable_overflow_closes_only_the_slow_client() {
    let config = support::server_config();
    let (server, addr, mut commands, _outbound) = spawn_server(config, 512).await;
    let drain = tokio::spawn(async move { while commands.recv().await.is_some() {} });

    let slow = hello(addr, "slow-reader").await;
    let (slow_read, mut slow_write) = slow.into_split();
    let mut slow_lines = BufReader::new(slow_read).lines();
    assert_eq!(read_json_line(&mut slow_lines).await["type"], "welcome");

    for _ in 0..4_000 {
        if slow_write.write_all(b"{not-json\n").await.is_err() {
            break;
        }
    }
    let _ = slow_write.flush().await;

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match slow_lines.next_line().await {
                Ok(None) => break,
                Ok(Some(_)) => {}
                Err(_) => break,
            }
        }
    })
    .await
    .expect("slow client was not closed after reliable overflow");

    let healthy = hello(addr, "healthy-after-overflow").await;
    let (read, _) = healthy.into_split();
    let mut lines = BufReader::new(read).lines();
    assert_eq!(read_json_line(&mut lines).await["type"], "welcome");

    server.abort();
    drain.abort();
}

#[tokio::test]
async fn latest_observation_fans_out_to_32_observers() {
    let config = support::server_config();
    let (server, addr, mut commands, outbound) = spawn_server(config, 512).await;
    let drain = tokio::spawn(async move { while commands.recv().await.is_some() {} });
    let mut clients = Vec::new();

    for index in 0..32 {
        let stream = hello(addr, &format!("observer-{index}")).await;
        let (read, write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        assert_eq!(read_json_line(&mut lines).await["type"], "welcome");
        clients.push((lines, write));
    }

    let mut game = GameState::new(1);
    game.start();
    let observation = build_observation(77, 0, &game.snapshot(), &[]);
    outbound
        .send(OutboundMessage::BroadcastObservationArc {
            obs: std::sync::Arc::new(observation),
        })
        .unwrap();

    for (lines, _) in &mut clients {
        let observation = read_json_line(lines).await;
        assert_eq!(observation["type"], "observation");
        assert_eq!(observation["seq"], 77);
    }

    server.abort();
    drain.abort();
}

#[tokio::test]
async fn idle_handshake_expires_but_established_peer_survives() {
    let (_server, addr, _commands, _outbound) = spawn_server(support::server_config(), 8).await;
    let (mut idle, _pending) = support::connect(addr).await;
    let (mut lines, mut writer) = support::connect(addr).await;
    let mut request = create_hello(1, "healthy", "3.2.0");
    request.requested.stream_observations = false;
    support::write_json_line(&mut writer, &request).await;
    assert_eq!(read_json_line(&mut lines).await["type"], "welcome");
    assert!(
        tokio::time::timeout(Duration::from_secs(7), idle.next_line())
            .await
            .expect("handshake deadline")
            .unwrap()
            .is_none()
    );
    support::write_raw_line(
        &mut writer,
        r#"{"type":"control","action":"claim","seq":2,"ts":0}"#,
    )
    .await;
    assert_eq!(read_json_line(&mut lines).await["type"], "ack");
}

#[tokio::test]
async fn admission_limit_and_partial_frame_deadline() {
    let (_server, addr, _commands, _outbound) = spawn_server(support::server_config(), 8).await;
    let mut held = Vec::new();
    for _ in 0..128 {
        let (mut lines, mut writer) = support::connect(addr).await;
        let mut hello = create_hello(1, "idle", "3.2.0");
        hello.requested.stream_observations = false;
        support::write_json_line(&mut writer, &hello).await;
        assert_eq!(read_json_line(&mut lines).await["type"], "welcome");
        held.push((lines, writer));
    }
    let (mut overflow, _writer) = support::connect(addr).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(1), overflow.next_line())
            .await
            .expect("over-capacity connection stayed open")
            .unwrap()
            .is_none()
    );
    let (lines, writer) = &mut held[0];
    writer.write_all(b"{").await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(7), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .is_none()
    );
}

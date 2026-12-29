//! Own one connection from handshake through bounded writer shutdown.
use super::{ServerState, broker::ClientHandle, emit_status};
use crate::adapter::{
    client_mailbox::{
        CLIENT_RELIABLE_QUEUE_CAPACITY, ClientOutbound, ClientOutboundSender,
        client_outbound_channel,
    },
    command_apply::map_command,
    framing::{BoundedLineRead, IO_TIMEOUT, read_bounded_line, run_client_writer},
    runtime::{ClientResponder, InboundCommand, InboundPayload},
    wire_log::{WireRecord, try_log as log_wire_record},
};
use std::sync::Arc;
use tetris_adapter_protocol::protocol::*;
use tokio::{
    io::{BufReader, BufWriter},
    net::TcpStream,
    sync::mpsc,
};
const BACKPRESSURE_RETRY_AFTER_MS: u64 = 50;
const CLIENT_WRITER_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(100);

fn send_client_error(
    outbound: &ClientOutboundSender,
    seq: u64,
    code: ErrorCode,
    message: impl AsRef<str>,
) {
    outbound.try_send_reliable(ClientOutbound::Error(create_error(
        seq,
        code,
        message.as_ref(),
    )));
}

/// Handle a single client connection
pub(super) async fn handle_client(
    socket: TcpStream,
    client_id: usize,
    state: Arc<ServerState>,
    command_tx: mpsc::Sender<InboundCommand>,
    wire_log_tx: Option<mpsc::Sender<WireRecord>>,
    mut finish: tokio::sync::watch::Receiver<Option<Arc<ObservationMessage>>>,
) -> bool {
    let (reader, writer) = tokio::io::split(socket);
    let writer = BufWriter::with_capacity(16 * 1024, writer);
    let mut reader = BufReader::new(reader);

    let (outbound, reliable_rx, observation_rx, mut shutdown_rx) =
        client_outbound_channel(CLIENT_RELIABLE_QUEUE_CAPACITY);

    // Add client to list
    let client_handle = ClientHandle {
        id: client_id,
        requested_role: RequestedRole::Observer,
        stream_observations: false,
        handshaken: false,
        outbound: outbound.clone(),
    };

    {
        let mut broker = state.broker.write().await;
        broker.clients.push(client_handle);
    }

    emit_status(&state).await;

    let wire_log_tx_out = wire_log_tx.clone();
    let mut write_task = tokio::spawn(async move {
        run_client_writer(writer, reliable_rx, observation_rx, wire_log_tx_out).await
    });

    // Handle incoming messages
    let mut line = Vec::with_capacity(4096);
    let mut last_seq = None;

    let handshake_deadline = tokio::time::Instant::now() + IO_TIMEOUT;
    let mut streaming = false;
    let mut writer_finished = false;
    loop {
        let read = tokio::select! {
            biased;
            _ = finish.changed() => break,
            _ = shutdown_rx.changed() => break,
            _ = &mut write_task => {
                writer_finished = true;
                break;
            }
            _ = tokio::time::sleep_until(handshake_deadline), if last_seq.is_none() => break,
            result = read_bounded_line(&mut reader, &mut line) => result,
        };
        if !matches!(read, Ok(BoundedLineRead::Line)) {
            break;
        }

        let Ok(line) = std::str::from_utf8(&line) else {
            break;
        };
        let raw_line = line.trim_end_matches(['\n', '\r']);
        let trimmed = raw_line.trim_matches([' ', '\t', '\r']);
        if trimmed.is_empty() {
            continue;
        }

        if let Some(tx) = wire_log_tx.as_ref() {
            log_wire_record(Some(tx), WireRecord::LineArc(Arc::from(raw_line)));
        }

        // One reader owns the sequence. Consume a valid envelope even when
        // its payload fails validation or admission.
        let message = parse_message(trimmed);
        let envelope = match &message {
            Ok(msg) => msg.envelope(),
            Err(InvalidMessage {
                envelope: Some(env),
                ..
            }) => *env,
            Err(_) => {
                send_client_error(
                    &outbound,
                    0,
                    ErrorCode::InvalidCommand,
                    "Invalid message envelope",
                );
                continue;
            }
        };
        let seq = envelope.seq;
        if envelope.kind != MessageKind::Hello {
            if let Some(previous) = last_seq {
                if seq <= previous {
                    send_client_error(
                        &outbound,
                        seq,
                        ErrorCode::InvalidCommand,
                        "seq must be strictly increasing",
                    );
                    continue;
                }
                last_seq = Some(seq);
            } else if envelope.kind != MessageKind::Unknown {
                send_client_error(
                    &outbound,
                    seq,
                    ErrorCode::HandshakeRequired,
                    "Send hello first",
                );
                continue;
            }
        }

        match message {
            Ok(ParsedMessage::Hello(hello)) => {
                // Require hello to start the per-sender sequence at 1.
                if hello.seq != 1 {
                    send_client_error(
                        &outbound,
                        hello.seq,
                        ErrorCode::InvalidCommand,
                        "hello seq must be 1",
                    );
                    continue;
                }

                if last_seq.is_some() {
                    send_client_error(&outbound, seq, ErrorCode::InvalidCommand, "duplicate hello");
                    continue;
                }

                // Validate protocol version
                if !is_compatible_protocol_version(&hello.protocol_version) {
                    let error = create_error(
                        hello.seq,
                        ErrorCode::ProtocolMismatch,
                        "Unsupported protocol version",
                    );
                    outbound.try_send_reliable(ClientOutbound::Error(error));
                    break;
                }

                if !hello.formats.json {
                    let error = create_error(
                        hello.seq,
                        ErrorCode::InvalidCommand,
                        "formats must include json",
                    );
                    outbound.try_send_reliable(ClientOutbound::Error(error));
                    continue;
                }

                last_seq = Some(seq);
                // Install the welcome before the first broadcast can see the subscriber.
                {
                    let mut broker = state.broker.write().await;
                    let (assigned, controller) = broker.handshake(client_id, &hello);
                    let welcome = create_welcome(
                        seq,
                        &state.config.protocol_version,
                        &state.config.ruleset_id,
                        client_id as u64,
                        assigned,
                        controller.map(|id| id as u64),
                    );
                    if !outbound.try_send_reliable(ClientOutbound::Welcome(welcome)) {
                        break;
                    }
                }

                // Request an immediate snapshot for this client if desired.
                streaming = hello.requested.stream_observations;
                if streaming {
                    // This is a required handshake consequence, not a best-effort
                    // gameplay command. Waiting here backpressures only this client
                    // task and preserves the bounded game-loop queue.
                    let request = InboundCommand {
                        client_id,
                        seq,
                        payload: InboundPayload::SnapshotRequest,
                        responder: ClientResponder::new(outbound.clone()),
                    };
                    tokio::select! {
                        biased;
                        _ = finish.changed() => break,
                        _ = shutdown_rx.changed() => break,
                        _ = &mut write_task => {
                            writer_finished = true;
                            break;
                        }
                        result = tokio::time::timeout(IO_TIMEOUT, command_tx.send(request)) => {
                            if !matches!(result, Ok(Ok(()))) {
                                break;
                            }
                        }
                    }
                }

                emit_status(&state).await;
            }

            Ok(ParsedMessage::Command { command: cmd, .. }) => {
                // Check if client is controller
                let is_controller = {
                    let broker = state.broker.read().await;
                    broker.is_controller(client_id)
                };

                if !is_controller {
                    send_client_error(
                        &outbound,
                        seq,
                        ErrorCode::NotController,
                        "Only controller may send commands",
                    );
                    continue;
                }

                // Map command into an inbound command for the game loop.
                let mapped = map_command(&cmd);
                let mut responder = ClientResponder::new(outbound.clone());
                responder.include_before = matches!(
                    cmd,
                    CommandMessage::Action {
                        include_before: true,
                        ..
                    }
                );
                // Backpressure: bounded queue.
                match command_tx.try_send(InboundCommand {
                    client_id,
                    seq,
                    payload: InboundPayload::Command(mapped),
                    responder,
                }) {
                    Ok(()) => {
                        // Ack will be sent by the game loop after the command is applied.
                    }
                    Err(_) => {
                        outbound.try_send_reliable(ClientOutbound::Error(
                            create_backpressure_error(
                                seq,
                                "Command queue is full",
                                BACKPRESSURE_RETRY_AFTER_MS,
                            ),
                        ));
                    }
                }
            }

            Ok(ParsedMessage::Control(ctrl)) => {
                let result = state.broker.write().await.control(client_id, ctrl.action);
                match result {
                    Ok(()) => {
                        outbound.try_send_reliable(ClientOutbound::Ack(create_ack(seq, seq)));
                    }
                    Err((code, message)) => send_client_error(&outbound, seq, code, message),
                }
                emit_status(&state).await;
            }
            Err(InvalidMessage { code, .. }) => {
                send_client_error(&outbound, seq, code, "Invalid message payload");
            }
        }
    }

    let final_obs = finish.borrow().clone();
    if let Some(obs) = final_obs {
        return !writer_finished
            && outbound.is_live()
            && outbound.finish(streaming.then_some(obs)).await
            && write_task.await.unwrap_or(false);
    }

    // Clean up: remove client and release/promote controller if needed.
    {
        let mut broker = state.broker.write().await;
        broker.remove_and_promote(client_id);
    }

    emit_status(&state).await;

    // Cancel write task
    drop(outbound);
    if writer_finished {
        return true;
    }
    if tokio::time::timeout(CLIENT_WRITER_SHUTDOWN_TIMEOUT, &mut write_task)
        .await
        .is_err()
    {
        write_task.abort();
        let _ = write_task.await;
    }
    true
}

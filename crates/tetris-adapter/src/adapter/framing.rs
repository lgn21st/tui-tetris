//! TCP JSON-lines framing and per-client writer.

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufWriter};
use tokio::sync::{mpsc, watch};
use tokio::time::{Duration, MissedTickBehavior};

use crate::adapter::client_mailbox::ClientOutbound;
use crate::adapter::wire_log::{WireRecord, try_log as log_wire_record};

pub(super) const IO_TIMEOUT: Duration = Duration::from_secs(5);

async fn bounded_write(future: impl Future<Output = std::io::Result<()>>) -> std::io::Result<()> {
    tokio::time::timeout(IO_TIMEOUT, future)
        .await
        .map_err(|_| std::io::ErrorKind::TimedOut)?
}

pub const MAX_INBOUND_LINE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BoundedLineRead {
    Eof,
    Line,
    TooLong,
}

pub(super) async fn read_bounded_line<R>(
    reader: &mut R,
    line: &mut Vec<u8>,
) -> std::io::Result<BoundedLineRead>
where
    R: AsyncBufRead + Unpin,
{
    line.clear();
    // Idle established clients have no deadline. Bound the entire frame
    // once its first byte arrives, including every subsequent fragment.
    reader.fill_buf().await?;
    let deadline = tokio::time::Instant::now() + IO_TIMEOUT;
    loop {
        let available = tokio::time::timeout_at(deadline, reader.fill_buf())
            .await
            .map_err(|_| std::io::ErrorKind::TimedOut)??;
        if available.is_empty() {
            // EOF never terminates a JSON-Lines frame.
            return Ok(BoundedLineRead::Eof);
        }

        let newline = available.iter().position(|byte| *byte == b'\n');
        let payload_len = newline.unwrap_or(available.len());
        if line.len().saturating_add(payload_len) > MAX_INBOUND_LINE_BYTES {
            return Ok(BoundedLineRead::TooLong);
        }

        let consumed = newline.map_or(available.len(), |index| index + 1);
        line.extend_from_slice(&available[..consumed]);
        reader.consume(consumed);
        if newline.is_some() {
            return Ok(BoundedLineRead::Line);
        }
    }
}

pub(crate) fn encode_json_into_buf<T: serde::Serialize>(buf: &mut Vec<u8>, value: &T) -> bool {
    buf.clear();
    serde_json::to_writer(&mut *buf, value).is_ok()
}

async fn write_json_and_log<W, T, F>(
    writer: &mut BufWriter<W>,
    buf: &mut Vec<u8>,
    value: T,
    log_tx: Option<&mpsc::Sender<WireRecord>>,
    wrap: F,
) -> std::io::Result<()>
where
    W: AsyncWrite + Unpin,
    T: serde::Serialize,
    F: FnOnce(T) -> WireRecord,
{
    if !encode_json_into_buf(buf, &value) {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    bounded_write(writer.write_all(buf)).await?;
    log_wire_record(log_tx, wrap(value));
    Ok(())
}

pub(super) async fn run_client_writer<W>(
    mut writer: BufWriter<W>,
    mut reliable_rx: mpsc::Receiver<ClientOutbound>,
    mut observation_rx: watch::Receiver<Option<ClientOutbound>>,
    log_tx: Option<mpsc::Sender<WireRecord>>,
) -> bool
where
    W: AsyncWrite + Unpin,
{
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut dirty = false;
    let mut flush_tick = tokio::time::interval(Duration::from_millis(16));
    flush_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        let msg = tokio::select! {
            biased;
            msg = reliable_rx.recv() => msg,
            changed = observation_rx.changed() => {
                if changed.is_err() {
                    None
                } else {
                    observation_rx.borrow_and_update().clone()
                }
            }
            _ = flush_tick.tick(), if dirty => {
                if bounded_write(writer.flush()).await.is_err() {
                    return false;
                }
                dirty = false;
                continue;
            }
        };

        let Some(msg) = msg else {
            break;
        };

        let finishing = matches!(msg, ClientOutbound::Finish(_));
        let flush_after = matches!(
            msg,
            ClientOutbound::Ack(_) | ClientOutbound::Error(_) | ClientOutbound::Welcome(_)
        );

        match msg {
            ClientOutbound::Ack(ack) => {
                if write_json_and_log(&mut writer, &mut buf, ack, log_tx.as_ref(), WireRecord::Ack)
                    .await
                    .is_err()
                {
                    break;
                }
            }
            ClientOutbound::Error(err) => {
                if write_json_and_log(
                    &mut writer,
                    &mut buf,
                    err,
                    log_tx.as_ref(),
                    WireRecord::Error,
                )
                .await
                .is_err()
                {
                    break;
                }
            }
            ClientOutbound::Welcome(welcome) => {
                if write_json_and_log(
                    &mut writer,
                    &mut buf,
                    welcome,
                    log_tx.as_ref(),
                    WireRecord::Welcome,
                )
                .await
                .is_err()
                {
                    break;
                }
            }
            ClientOutbound::Finish(None) => return bounded_write(writer.flush()).await.is_ok(),
            ClientOutbound::Finish(Some(obs)) | ClientOutbound::ObservationArc(obs) => {
                if !encode_json_into_buf(&mut buf, obs.as_ref()) {
                    return false;
                }
                if bounded_write(writer.write_all(&buf)).await.is_err() {
                    break;
                }
                log_wire_record(log_tx.as_ref(), WireRecord::ObservationArc(obs));
            }
        }

        if bounded_write(writer.write_all(b"\n")).await.is_err() {
            break;
        }

        if finishing {
            return bounded_write(writer.flush()).await.is_ok();
        }
        dirty = true;
        if flush_after {
            if bounded_write(writer.flush()).await.is_err() {
                return false;
            }
            dirty = false;
        }
    }
    if dirty {
        let _ = bounded_write(writer.flush()).await;
    }
    false
}

#[tokio::test]
async fn eof_never_commits_an_unterminated_frame() {
    let mut input = &b"{}"[..];
    assert_eq!(
        read_bounded_line(&mut input, &mut Vec::new())
            .await
            .unwrap(),
        BoundedLineRead::Eof
    );
}

#[tokio::test]
async fn stalled_write_has_a_deadline() {
    use crate::adapter::client_mailbox::client_outbound_channel;
    use tetris_adapter_protocol::protocol::create_ack;
    let (socket, _stalled) = tokio::io::duplex(1);
    let (sender, reliable, obs, _shutdown) = client_outbound_channel(1);
    sender.try_send_reliable(ClientOutbound::Ack(create_ack(2, 2)));
    tokio::time::timeout(
        Duration::from_secs(7),
        run_client_writer(BufWriter::new(socket), reliable, obs, None),
    )
    .await
    .expect("writer deadline");
}

#[tokio::test]
async fn finish_waits_for_local_flush_and_detects_broken_peer() {
    use crate::adapter::client_mailbox::client_outbound_channel;
    use tokio::io::AsyncReadExt;
    for disconnect in [true, false] {
        let (socket, mut peer) = tokio::io::duplex(1);
        let (tx, reliable, obs, _shutdown) = client_outbound_channel(1);
        let snapshot = std::sync::Arc::new(crate::adapter::observation::build_observation(
            9,
            42,
            &Default::default(),
            &[],
        ));
        let task = tokio::spawn(run_client_writer(
            BufWriter::new(socket),
            reliable,
            obs,
            None,
        ));
        assert!(tx.finish(Some(snapshot)).await);
        let mut data = vec![peer.read_u8().await.unwrap()];
        assert!(!task.is_finished());
        if !disconnect {
            peer.read_to_end(&mut data).await.unwrap();
            assert!(data.ends_with(b"\n"));
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&data).unwrap()["logical_step"],
                42
            );
        }
        drop(peer);
        assert_eq!(task.await.unwrap(), !disconnect);
    }
}

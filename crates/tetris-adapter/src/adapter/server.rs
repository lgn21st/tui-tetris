//! Bind the TCP endpoint, admit clients and fan out immutable observations.
mod broker;
mod connection;
use crate::adapter::client_mailbox::ClientOutbound;
use crate::adapter::runtime::{AdapterStatus, InboundCommand, OutboundMessage};
use crate::adapter::wire_log::spawn_wire_logger;
use broker::BrokerState;
use connection::handle_client;
use std::net::SocketAddr;
use std::sync::Arc;
use tetris_adapter_protocol::protocol::ObservationMessage;
use tokio::net::TcpListener;
use tokio::sync::{RwLock, mpsc, oneshot, watch};

pub use crate::adapter::client_mailbox::CLIENT_RELIABLE_QUEUE_CAPACITY;
pub use crate::adapter::framing::MAX_INBOUND_LINE_BYTES;
pub use crate::adapter::observation::build_observation;
pub use crate::adapter::server_config::ServerConfig;
pub use crate::adapter::wire_log::WIRE_LOG_QUEUE_CAPACITY;

/// Shared server state
pub struct ServerState {
    config: ServerConfig,
    broker: RwLock<BrokerState>,
    status_tx: Option<watch::Sender<AdapterStatus>>,
}

impl ServerState {
    pub fn new(config: ServerConfig, status_tx: Option<watch::Sender<AdapterStatus>>) -> Self {
        Self {
            config,
            broker: RwLock::new(BrokerState::default()),
            status_tx,
        }
    }

    /// Check if AI is disabled via environment
    pub fn is_disabled() -> bool {
        std::env::var("TETRIS_AI_DISABLED")
            .map(|v| {
                let v = v.trim();
                v == "1" || v.eq_ignore_ascii_case("true")
            })
            .unwrap_or(false)
    }
}

async fn emit_status(state: &Arc<ServerState>) {
    let Some(tx) = state.status_tx.as_ref() else {
        return;
    };
    let broker = state.broker.read().await;
    let live_client_count = broker
        .clients
        .iter()
        .filter(|c| c.outbound.is_live())
        .count()
        .min(u16::MAX as usize) as u16;
    let controller_id = broker.controller_id.and_then(|id| {
        broker
            .clients
            .iter()
            .any(|c| c.id == id && c.outbound.is_live())
            .then_some(id)
    });
    let streaming_count = broker
        .clients
        .iter()
        .filter(|c| c.stream_observations && c.outbound.is_live())
        .count()
        .min(u16::MAX as usize) as u16;
    tx.send_replace(AdapterStatus {
        client_count: live_client_count,
        controller_id,
        streaming_count,
    });
}

enum StartupNotifier {
    Address(Option<oneshot::Sender<SocketAddr>>),
    Result(oneshot::Sender<Result<SocketAddr, String>>),
}

enum OutboundReceiverKind {
    Channel(mpsc::UnboundedReceiver<OutboundMessage>),
    Latest(watch::Receiver<Option<Arc<ObservationMessage>>>),
}

/// Adapter server observation source. Production uses a latest-only slot;
/// the channel conversion supports transport tests and carries the same single
/// coalescible observation type.
pub struct OutboundReceiver(OutboundReceiverKind);

impl From<mpsc::UnboundedReceiver<OutboundMessage>> for OutboundReceiver {
    fn from(value: mpsc::UnboundedReceiver<OutboundMessage>) -> Self {
        Self(OutboundReceiverKind::Channel(value))
    }
}

impl OutboundReceiver {
    fn latest(observations: watch::Receiver<Option<Arc<ObservationMessage>>>) -> Self {
        Self(OutboundReceiverKind::Latest(observations))
    }

    async fn recv(&mut self) -> Option<OutboundMessage> {
        match &mut self.0 {
            OutboundReceiverKind::Channel(receiver) => receiver.recv().await,
            OutboundReceiverKind::Latest(observations) => {
                if observations.changed().await.is_err() {
                    None
                } else {
                    observations
                        .borrow_and_update()
                        .clone()
                        .map(|obs| OutboundMessage::BroadcastObservationArc { obs })
                }
            }
        }
    }
}

impl StartupNotifier {
    fn success(self, address: SocketAddr) {
        match self {
            Self::Address(Some(tx)) => {
                let _ = tx.send(address);
            }
            Self::Address(None) => {}
            Self::Result(tx) => {
                let _ = tx.send(Ok(address));
            }
        }
    }

    fn failure(self, error: &anyhow::Error) {
        if let Self::Result(tx) = self {
            let _ = tx.send(Err(error.to_string()));
        }
    }
}

/// Start the TCP server.
///
/// The optional readiness channel is retained for callers that only need the
/// bound address. [`run_server_with_startup`] is used by [`crate::adapter::Adapter`]
/// when startup errors must be propagated synchronously.
pub async fn run_server<R>(
    config: ServerConfig,
    command_tx: mpsc::Sender<InboundCommand>,
    out_rx: R,
    ready_tx: Option<oneshot::Sender<SocketAddr>>,
    status_tx: Option<watch::Sender<AdapterStatus>>,
) -> anyhow::Result<()>
where
    R: Into<OutboundReceiver>,
{
    let (_keep_open, finish_rx) = watch::channel(None);
    run_server_inner(
        config,
        command_tx,
        out_rx.into(),
        StartupNotifier::Address(ready_tx),
        status_tx,
        finish_rx,
    )
    .await
}

pub(crate) async fn run_server_with_startup(
    config: ServerConfig,
    command_tx: mpsc::Sender<InboundCommand>,
    observation_rx: watch::Receiver<Option<Arc<ObservationMessage>>>,
    startup_tx: oneshot::Sender<Result<SocketAddr, String>>,
    status_tx: Option<watch::Sender<AdapterStatus>>,
    finish_rx: watch::Receiver<Option<Arc<ObservationMessage>>>,
) -> anyhow::Result<()> {
    run_server_inner(
        config,
        command_tx,
        OutboundReceiver::latest(observation_rx),
        StartupNotifier::Result(startup_tx),
        status_tx,
        finish_rx,
    )
    .await
}

async fn run_server_inner(
    config: ServerConfig,
    command_tx: mpsc::Sender<InboundCommand>,
    mut out_rx: OutboundReceiver,
    startup: StartupNotifier,
    status_tx: Option<watch::Sender<AdapterStatus>>,
    finish_rx: watch::Receiver<Option<Arc<ObservationMessage>>>,
) -> anyhow::Result<()> {
    let mut finish_rx = finish_rx;
    if ServerState::is_disabled() {
        let error = anyhow::anyhow!("AI adapter is disabled");
        startup.failure(&error);
        return Err(error);
    }

    let addr = match config.socket_addr() {
        Ok(address) => address,
        Err(error) => {
            startup.failure(&error);
            return Err(error);
        }
    };
    let listener = match TcpListener::bind(&addr).await {
        Ok(listener) => listener,
        Err(source) => {
            let error = anyhow::anyhow!("failed to bind AI adapter at {addr}: {source}");
            startup.failure(&error);
            return Err(error);
        }
    };
    let bound = match listener.local_addr() {
        Ok(address) => address,
        Err(source) => {
            let error = anyhow::anyhow!("failed to read AI adapter address: {source}");
            startup.failure(&error);
            return Err(error);
        }
    };
    let wire_log_tx = config
        .log_path
        .clone()
        .map(|path| spawn_wire_logger(path, config.log_every_n, config.log_max_lines));
    // Emit initial status (0 clients).
    if let Some(tx) = status_tx.as_ref() {
        tx.send_replace(AdapterStatus {
            client_count: 0,
            controller_id: None,
            streaming_count: 0,
        });
    }
    startup.success(bound);

    let state = Arc::new(ServerState::new(config, status_tx));
    let mut client_id_counter = 0usize;

    // Outbound dispatcher.
    {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            while let Some(msg) = out_rx.recv().await {
                match msg {
                    OutboundMessage::BroadcastObservationArc { obs } => {
                        let broker = state.broker.read().await;
                        let clients = &broker.clients;
                        for c in clients.iter() {
                            if c.stream_observations {
                                c.outbound
                                    .publish_observation(ClientOutbound::ObservationArc(
                                        Arc::clone(&obs),
                                    ));
                            }
                        }
                    }
                }
            }
        });
    }

    let mut clients = tokio::task::JoinSet::new();
    let mut failures = Vec::new();
    let mut ids = std::collections::HashMap::new();
    loop {
        let (socket, _) = tokio::select! {
            biased;
            _ = finish_rx.changed() => break,
            Some(result) = clients.join_next_with_id(), if !clients.is_empty() => {
                // A writer can finish between polling the signal and polling the join.
                record_completion(result, &mut ids, &mut failures);
                if finish_rx.borrow().is_some() {
                    break;
                }
                // A task panic during normal service must stay local to that connection.
                failures.clear();
                continue;
            }
            accepted = listener.accept() => accepted?,
        };
        if clients.len() >= 128 {
            continue;
        }
        client_id_counter += 1;
        let handle = clients.spawn(handle_client(
            socket,
            client_id_counter,
            state.clone(),
            command_tx.clone(),
            wire_log_tx.clone(),
            finish_rx.clone(),
        ));
        ids.insert(handle.id(), client_id_counter);
    }
    drop(listener);
    drain_clients(clients, ids, failures).await
}

fn record_completion(
    result: Result<(tokio::task::Id, bool), tokio::task::JoinError>,
    ids: &mut std::collections::HashMap<tokio::task::Id, usize>,
    failures: &mut Vec<String>,
) {
    let (id, ok) = match result {
        Ok(pair) => pair,
        Err(err) => (err.id(), false),
    };
    let client = ids.remove(&id).expect("registered connection");
    if !ok {
        failures.push(format!("client {client}: writer failed"));
    }
}

// Every reader stops independently and appends a barrier to its own FIFO.
// One deadline covers both queue admission and all socket flushes.
async fn drain_clients(
    mut clients: tokio::task::JoinSet<bool>,
    mut ids: std::collections::HashMap<tokio::task::Id, usize>,
    mut failures: Vec<String>,
) -> anyhow::Result<()> {
    use tokio::time::{Duration, Instant, timeout_at};
    let deadline = Instant::now() + Duration::from_secs(1);
    while let Ok(Some(result)) = timeout_at(deadline, clients.join_next_with_id()).await {
        record_completion(result, &mut ids, &mut failures);
    }
    for client in ids.values() {
        failures.push(format!("client {client}: flush deadline exceeded"));
    }
    anyhow::ensure!(
        failures.is_empty(),
        "Adapter shutdown: {}",
        failures.join(", ")
    );
    Ok(())
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;

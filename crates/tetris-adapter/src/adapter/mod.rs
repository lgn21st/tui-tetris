//! TCP transport, controller lifecycle and observation delivery.
//!
//! [`runtime`] bridges the synchronous application and the async [`server`].
//! Each client has bounded reliable replies and one replaceable observation.
//! See `docs/adapter.md` for the wire contract and local configuration.

mod client_mailbox;
pub mod command_apply;
mod framing;
pub mod observation;
pub mod observation_schedule;
pub mod replies;
pub mod runtime;
pub mod server;
pub mod server_config;
mod wire_log;

// Keep the adapter root intentionally small. Wire types and server internals stay
// available through their named modules so adding a helper does not accidentally
// expand the crate's convenience API.
pub use runtime::{Adapter, ClientCommand, InboundCommand, OutboundMessage};

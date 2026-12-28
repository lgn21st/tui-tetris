//! Application runners, graphics setup, replay commands and the observer client.
//! The live modes share [`runtime`]. A deterministic session can also run offline.
//!
//! ```no_run
//! use tetris_session::engine::session::{SessionRuntime, StepInput};
//!
//! let mut session = SessionRuntime::new(42);
//! session.transition(&StepInput::default());
//! assert_eq!(session.logical_step(), 1);
//! ```

pub mod app_cli;
pub mod graphics;
pub mod observe;
pub mod replay_cli;
pub mod runtime;

//! rustmule engine.
//!
//! [`Engine`] owns the state of one client: the server list, the connection to
//! the current server, searches, shared files and the download queue. It is a
//! cheap-to-clone handle; every change is announced on an event channel
//! ([`Engine::subscribe`]) so front ends can stay in sync.

mod config;
mod engine;
mod error;
mod listener;
pub mod model;
mod persist;
mod server_conn;
mod shared;

pub use config::Config;
pub use engine::Engine;
pub use error::{EngineError, Result};

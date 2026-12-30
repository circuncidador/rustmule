//! rustmule engine.
//!
//! [`Engine`] owns the state of one client: the server list, the connection to
//! the current server, searches, shared files and the download queue. It is a
//! cheap-to-clone handle; every change is announced on an event channel
//! ([`Engine::subscribe`]) so front ends can stay in sync.

mod config;
mod crypt_stream;
mod downloads;
mod engine;
mod error;
mod global_search;
mod kad;
mod listener;
pub mod model;
mod netguard;
mod notes;
mod partmap;
mod peer_session;
mod persist;
mod server_conn;
pub mod settings;
mod shared;
mod storage;
mod upload;
pub mod upnp;

pub use config::{Config, ObfuscationMode};
pub use engine::{CompletedFile, Engine};
pub use error::{EngineError, Result};
pub use netguard::{BanInfo, is_public_unicast};

#[cfg(test)]
mod e2e_tests;

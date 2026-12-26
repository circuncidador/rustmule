//! eDonkey2000 (eD2k) wire protocol.
//!
//! This crate is sans-IO: it turns bytes into typed messages and back, and
//! leaves sockets to the caller. [`codec::Ed2kCodec`] plugs into
//! `tokio_util::codec::Framed` for TCP streams.
//!
//! Covered so far:
//! - packet framing, including zlib-packed packets ([`codec`])
//! - old-style and compact tags ([`tag`])
//! - client ⇄ server messages ([`server`]) and the client ⇄ client download
//!   protocol ([`peer`])
//! - eMule protocol obfuscation ([`obfuscation`])
//! - the eD2k MD4 file hash ([`hash`])
//! - `ed2k://` links ([`link`]) and `server.met` files ([`server_met`])
#![warn(missing_docs)]

pub mod codec;
pub mod error;
pub mod hash;
pub mod kad;
pub mod link;
pub mod obfuscation;
pub mod opcodes;
pub mod peer;
pub mod server;
pub mod server_met;
pub mod tag;
pub mod types;
mod wire;

pub use error::{Error, Result};
pub use types::{ClientId, FileHash, UserHash};

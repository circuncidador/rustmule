//! Client ⇄ client messages (only the handshake so far).
//!
//! When we log in, the server connects back to our TCP port and sends a
//! `Hello`. Answering it with a `HelloAnswer` is what earns a HighID. The rest
//! of the peer protocol (file requests, upload queue, part transfer) builds on
//! the same handshake.

use std::net::SocketAddrV4;

use bytes::{BufMut, BytesMut};

use crate::codec::RawPacket;
use crate::error::Result;
use crate::opcodes::{EDONKEY_VERSION, ct};
use crate::tag::{self, Tag, TagValue};
use crate::types::{ClientId, UserHash};
use crate::wire::ReadExt;

/// Peer opcodes used so far.
pub mod op {
    /// First message on a new peer connection.
    pub const HELLO: u8 = 0x01;
    /// Reply to [`HELLO`].
    pub const HELLO_ANSWER: u8 = 0x4C;
}

/// Contents of a `Hello` or `HelloAnswer`.
#[derive(Clone, Debug, PartialEq)]
pub struct HelloInfo {
    /// Sender's user hash.
    pub user_hash: UserHash,
    /// Sender's client ID.
    pub client_id: ClientId,
    /// Sender's TCP port.
    pub port: u16,
    /// Sender's nickname, if tagged.
    pub nickname: Option<String>,
    /// Server the sender is connected to (`0.0.0.0:0` if none).
    pub server: SocketAddrV4,
}

impl HelloInfo {
    /// Parses a `Hello` payload (it starts with a hash-length byte).
    ///
    /// # Errors
    ///
    /// Returns an error on truncated input.
    pub fn decode_hello(payload: &[u8]) -> Result<Self> {
        let mut p = payload;
        let _hash_len = p.read_u8("hello hash length")?;
        Self::decode_body(p)
    }

    /// Parses a `HelloAnswer` payload.
    ///
    /// # Errors
    ///
    /// Returns an error on truncated input.
    pub fn decode_answer(payload: &[u8]) -> Result<Self> {
        Self::decode_body(payload)
    }

    fn decode_body(mut p: &[u8]) -> Result<Self> {
        let user_hash = UserHash(p.read_array16("peer user hash")?);
        let client_id = ClientId(p.read_u32("peer client id")?);
        let port = p.read_u16("peer port")?;
        let tags = tag::decode_list(&mut p)?;
        let nickname = tags
            .iter()
            .find(|t| t.is(ct::NAME))
            .and_then(|t| t.as_str())
            .map(str::to_owned);
        let ip = p.read_u32("peer server ip").unwrap_or(0);
        let sport = p.read_u16("peer server port").unwrap_or(0);
        Ok(Self {
            user_hash,
            client_id,
            port,
            nickname,
            server: SocketAddrV4::new(ip.to_le_bytes().into(), sport),
        })
    }

    fn encode_body(&self, b: &mut BytesMut) {
        b.put_slice(&self.user_hash.0);
        b.put_u32_le(self.client_id.0);
        b.put_u16_le(self.port);
        tag::encode_list(
            &[
                Tag::id(
                    ct::NAME,
                    TagValue::Str(self.nickname.clone().unwrap_or_default()),
                ),
                Tag::id(ct::VERSION, TagValue::U32(EDONKEY_VERSION)),
            ],
            b,
        );
        b.put_u32_le(u32::from_le_bytes(self.server.ip().octets()));
        b.put_u16_le(self.server.port());
    }

    /// Builds a `Hello` packet.
    #[must_use]
    pub fn to_hello(&self) -> RawPacket {
        let mut b = BytesMut::new();
        b.put_u8(16);
        self.encode_body(&mut b);
        RawPacket::edonkey(op::HELLO, b.freeze())
    }

    /// Builds a `HelloAnswer` packet.
    #[must_use]
    pub fn to_answer(&self) -> RawPacket {
        let mut b = BytesMut::new();
        self.encode_body(&mut b);
        RawPacket::edonkey(op::HELLO_ANSWER, b.freeze())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_round_trip() {
        let info = HelloInfo {
            user_hash: UserHash([5; 16]),
            client_id: ClientId(0x0403_0201),
            port: 4662,
            nickname: Some("peer".into()),
            server: "1.2.3.4:4661".parse().unwrap(),
        };
        let hello = info.to_hello();
        assert_eq!(HelloInfo::decode_hello(&hello.payload).unwrap(), info);
        let answer = info.to_answer();
        assert_eq!(HelloInfo::decode_answer(&answer.payload).unwrap(), info);
    }
}

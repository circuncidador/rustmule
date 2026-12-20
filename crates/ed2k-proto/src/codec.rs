//! Packet framing for TCP streams.
//!
//! Every packet is `protocol: u8`, `size: u32` (opcode + payload) and
//! `opcode: u8`, followed by the payload. Packets with the `Packed` protocol
//! carry a zlib stream as payload; the decoder inflates it and hands back an
//! ordinary `Edonkey` packet.

use std::io::Read;

use bytes::{Buf, BufMut, Bytes, BytesMut};
use flate2::read::ZlibDecoder;
use tokio_util::codec::{Decoder, Encoder};

use crate::error::Error;
use crate::opcodes::Protocol;

/// A framed packet before its payload is interpreted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawPacket {
    /// Protocol family. Never `Packed` after decoding.
    pub protocol: Protocol,
    /// Opcode.
    pub opcode: u8,
    /// Payload after the opcode.
    pub payload: Bytes,
}

impl RawPacket {
    /// Builds an eDonkey-protocol packet.
    #[must_use]
    pub fn edonkey(opcode: u8, payload: impl Into<Bytes>) -> Self {
        Self {
            protocol: Protocol::Edonkey,
            opcode,
            payload: payload.into(),
        }
    }
}

const HEADER_LEN: usize = 5;

/// Default packet size limit: generous for search results, far below what a
/// hostile server would need to exhaust memory.
pub const DEFAULT_MAX_PACKET: usize = 2 * 1024 * 1024;

/// Absolute cap on the inflated size of a packed packet (zip-bomb guard).
const MAX_INFLATED: u64 = 8 * 1024 * 1024;
/// A packed packet may inflate to at most this many times the packet limit.
const MAX_INFLATE_RATIO: u64 = 4;

/// `tokio_util` codec for eD2k TCP streams.
#[derive(Clone, Debug)]
pub struct Ed2kCodec {
    max_packet: usize,
}

impl Ed2kCodec {
    /// Codec with a custom size limit.
    #[must_use]
    pub const fn with_max_packet(max_packet: usize) -> Self {
        Self { max_packet }
    }
}

impl Default for Ed2kCodec {
    fn default() -> Self {
        Self::with_max_packet(DEFAULT_MAX_PACKET)
    }
}

impl Decoder for Ed2kCodec {
    type Item = RawPacket;
    type Error = Error;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        if src.len() < HEADER_LEN {
            return Ok(None);
        }
        let proto_byte = src[0];
        let protocol = Protocol::from_byte(proto_byte).ok_or(Error::UnknownProtocol(proto_byte))?;
        let size = u32::from_le_bytes([src[1], src[2], src[3], src[4]]) as usize;
        if size == 0 {
            return Err(Error::EmptyPacket);
        }
        if size > self.max_packet {
            return Err(Error::PacketTooLarge {
                size,
                limit: self.max_packet,
            });
        }
        if src.len() < HEADER_LEN + size {
            src.reserve(HEADER_LEN + size - src.len());
            return Ok(None);
        }

        src.advance(HEADER_LEN);
        let mut body = src.split_to(size).freeze();
        let opcode = body.get_u8();

        if protocol == Protocol::Packed {
            let limit = (self.max_packet as u64)
                .saturating_mul(MAX_INFLATE_RATIO)
                .min(MAX_INFLATED);
            let mut inflated = Vec::new();
            ZlibDecoder::new(&body[..])
                .take(limit + 1)
                .read_to_end(&mut inflated)
                .map_err(Error::Inflate)?;
            if inflated.len() as u64 > limit {
                return Err(Error::PacketTooLarge {
                    size: inflated.len(),
                    limit: usize::try_from(limit).unwrap_or(usize::MAX),
                });
            }
            return Ok(Some(RawPacket {
                protocol: Protocol::Edonkey,
                opcode,
                payload: Bytes::from(inflated),
            }));
        }

        Ok(Some(RawPacket {
            protocol,
            opcode,
            payload: body,
        }))
    }
}

impl Encoder<RawPacket> for Ed2kCodec {
    type Error = Error;

    fn encode(&mut self, item: RawPacket, dst: &mut BytesMut) -> Result<(), Self::Error> {
        let size = item.payload.len() + 1;
        let size_u32 = u32::try_from(size).map_err(|_| Error::PacketTooLarge {
            size,
            limit: u32::MAX as usize,
        })?;
        dst.reserve(HEADER_LEN + size);
        dst.put_u8(item.protocol.byte());
        dst.put_u32_le(size_u32);
        dst.put_u8(item.opcode);
        dst.put_slice(&item.payload);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::ZlibEncoder;

    use super::*;

    #[test]
    fn round_trip() {
        let mut codec = Ed2kCodec::default();
        let mut buf = BytesMut::new();
        let pkt = RawPacket::edonkey(0x38, Bytes::from_static(b"hello"));
        codec.encode(pkt.clone(), &mut buf).unwrap();
        assert_eq!(&buf[..5], &[0xE3, 6, 0, 0, 0]);
        assert_eq!(codec.decode(&mut buf).unwrap(), Some(pkt));
        assert!(buf.is_empty());
    }

    #[test]
    fn waits_for_full_packet() {
        let mut codec = Ed2kCodec::default();
        let mut buf = BytesMut::from(&[0xE3, 3, 0, 0, 0, 0x38][..]);
        assert_eq!(codec.decode(&mut buf).unwrap(), None);
        buf.put_slice(&[1, 2]);
        assert!(codec.decode(&mut buf).unwrap().is_some());
    }

    #[test]
    fn inflates_packed_packets() {
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(b"payload").unwrap();
        let compressed = z.finish().unwrap();

        let mut buf = BytesMut::new();
        buf.put_u8(0xD4);
        buf.put_u32_le(u32::try_from(compressed.len() + 1).unwrap());
        buf.put_u8(0x33);
        buf.put_slice(&compressed);

        let pkt = Ed2kCodec::default().decode(&mut buf).unwrap().unwrap();
        assert_eq!(pkt.protocol, Protocol::Edonkey);
        assert_eq!(pkt.opcode, 0x33);
        assert_eq!(&pkt.payload[..], b"payload");
    }

    #[test]
    fn rejects_zip_bombs() {
        // 1 MiB of zeros compresses to about 1 KiB.
        let mut z = ZlibEncoder::new(Vec::new(), Compression::best());
        z.write_all(&vec![0u8; 1 << 20]).unwrap();
        let compressed = z.finish().unwrap();
        let mut buf = BytesMut::new();
        buf.put_u8(0xD4);
        buf.put_u32_le(u32::try_from(compressed.len() + 1).unwrap());
        buf.put_u8(0x46);
        buf.put_slice(&compressed);
        // Limit 64 KiB → may inflate to 256 KiB at most.
        let err = Ed2kCodec::with_max_packet(64 * 1024)
            .decode(&mut buf)
            .unwrap_err();
        assert!(matches!(err, Error::PacketTooLarge { .. }));
    }

    #[test]
    fn rejects_oversized_and_unknown() {
        let mut codec = Ed2kCodec::with_max_packet(10);
        let mut buf = BytesMut::from(&[0xE3, 100, 0, 0, 0][..]);
        assert!(matches!(
            codec.decode(&mut buf),
            Err(Error::PacketTooLarge { .. })
        ));
        let mut buf = BytesMut::from(&[0x00, 1, 0, 0, 0, 0][..]);
        assert!(matches!(
            codec.decode(&mut buf),
            Err(Error::UnknownProtocol(0))
        ));
    }
}

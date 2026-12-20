//! `server.met`: eMule's binary list of known servers.

use std::net::{Ipv4Addr, SocketAddrV4};

use crate::error::{Error, Result};
use crate::opcodes::st;
use crate::tag;
use crate::wire::ReadExt;

/// One server from a `server.met` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerMetEntry {
    /// Address.
    pub addr: SocketAddrV4,
    /// Name, if present.
    pub name: Option<String>,
    /// Description, if present.
    pub description: Option<String>,
    /// Users at the time the file was written.
    pub users: Option<u32>,
    /// Files at the time the file was written.
    pub files: Option<u32>,
    /// Port for obfuscated TCP connections, if known.
    pub obfuscation_port: Option<u16>,
}

const HEADER_OLD: u8 = 0x0E;
const HEADER_NEW: u8 = 0xE0;

/// Parses a `server.met` file.
///
/// # Errors
///
/// Returns an error when the header byte is wrong or the file is truncated.
pub fn parse(data: &[u8]) -> Result<Vec<ServerMetEntry>> {
    let mut p = data;
    let header = p.read_u8("server.met header")?;
    if header != HEADER_OLD && header != HEADER_NEW {
        return Err(Error::invalid(
            "server.met",
            format!("unexpected header byte 0x{header:02x}"),
        ));
    }
    let count = p.read_u32("server count")?;
    let mut out = Vec::with_capacity((count as usize).min(p.len() / 10));
    for _ in 0..count {
        let ip = p.read_u32("server ip")?;
        let port = p.read_u16("server port")?;
        let tags = tag::decode_list(&mut p)?;
        let text = |id| {
            tags.iter()
                .find(|t| t.is(id))
                .and_then(|t| t.as_str())
                .map(str::to_owned)
        };
        let num = |name: &str| {
            tags.iter()
                .find(|t| t.is_named(name))
                .and_then(tag::Tag::as_u64)
                .and_then(|v| u32::try_from(v).ok())
        };
        out.push(ServerMetEntry {
            addr: SocketAddrV4::new(Ipv4Addr::from(ip.to_le_bytes()), port),
            name: text(st::SERVER_NAME),
            description: text(st::DESCRIPTION),
            users: num("users"),
            files: num("files"),
            obfuscation_port: tags
                .iter()
                .find(|t| t.is(st::TCP_PORT_OBFUSCATION))
                .and_then(tag::Tag::as_u64)
                .and_then(|v| u16::try_from(v).ok())
                .filter(|v| *v != 0),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use bytes::BufMut;

    use super::*;
    use crate::tag::{Tag, TagName, TagValue};

    #[test]
    fn parses_one_server() {
        let mut b = Vec::new();
        b.put_u8(HEADER_NEW);
        b.put_u32_le(1);
        b.put_slice(&[45, 82, 80, 155]);
        b.put_u16_le(5687);
        tag::encode_list(
            &[
                Tag::id(st::SERVER_NAME, TagValue::Str("eMule Security".into())),
                Tag {
                    name: TagName::Str("users".into()),
                    value: TagValue::U32(100_000),
                },
                Tag::id(st::TCP_PORT_OBFUSCATION, TagValue::U16(5688)),
            ],
            &mut b,
        );
        let list = parse(&b).unwrap();
        assert_eq!(list[0].addr, "45.82.80.155:5687".parse().unwrap());
        assert_eq!(list[0].name.as_deref(), Some("eMule Security"));
        assert_eq!(list[0].users, Some(100_000));
        assert_eq!(list[0].obfuscation_port, Some(5688));
    }

    #[test]
    fn rejects_bad_header() {
        assert!(parse(&[0x42, 0, 0, 0, 0]).is_err());
    }
}

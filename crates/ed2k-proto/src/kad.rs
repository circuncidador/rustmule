//! Kademlia (Kad 2), eMule's serverless network: IDs, packets, `nodes.dat`
//! and the UDP obfuscation Kad uses.
//!
//! Sans-IO like the rest of the crate: this module builds and parses
//! datagrams; `rustmule-core` decides whom to send them to.
//!
//! # Byte order, the one trap in Kad
//!
//! A Kad ID is a 128-bit number. On the wire (and in the crypt keys) it is
//! four little-endian `u32`s, most significant first. A file hash or a
//! keyword hash, on the other hand, becomes a Kad ID by reading its 16 bytes
//! as a big-endian number. [`KadId::from_hash`] and [`KadId::to_wire`] keep
//! the two apart; getting this wrong sends every search to the wrong nodes.
//!
//! IPv4 addresses in Kad packets are also little-endian (`1.2.3.4` travels as
//! `04 03 02 01`), unlike eD2k's client IDs.

use std::net::Ipv4Addr;

use bytes::{Buf, BufMut, BytesMut};
use md4::Md4;
use md5::{Digest, Md5};

use crate::error::{Error, Result};
use crate::obfuscation::Rc4;
use crate::opcodes::ft;
use crate::server::{FileType, SearchQuery, SearchResult, result_from_tags, search_terms};
use crate::tag::{self, Tag, TagValue};
use crate::types::{ClientId, FileHash, UserHash};
use crate::wire::ReadExt;

/// Protocol byte of Kad packets.
pub const OP_KADEMLIA: u8 = 0xE4;
/// Protocol byte of zlib-packed Kad packets.
pub const OP_KADEMLIA_PACKED: u8 = 0xE5;
/// Kad protocol version we speak (eMule 0.49b).
pub const KADEMLIA_VERSION: u8 = 8;
/// Oldest version that supports obfuscation. Older nodes are never used.
pub const MIN_OBFUSCATED_VERSION: u8 = 6;
/// Contacts per bucket in eMule's routing table.
pub const K: usize = 10;
/// Search and source requests go only to nodes this close to the target:
/// the top 32 bits of the distance must not exceed it.
pub const SEARCH_TOLERANCE: u32 = 16_777_216;
/// Largest inflated Kad packet we accept (eMule's own are far smaller).
const MAX_INFLATED: usize = 256 * 1024;

/// Kad 2 opcodes.
pub mod op {
    /// Ask a node for some contacts to start from.
    pub const BOOTSTRAP_REQ: u8 = 0x01;
    /// Contacts to start from.
    pub const BOOTSTRAP_RES: u8 = 0x09;
    /// Introduce ourselves.
    pub const HELLO_REQ: u8 = 0x11;
    /// Reply to a hello.
    pub const HELLO_RES: u8 = 0x19;
    /// Ask for contacts close to a target.
    pub const REQ: u8 = 0x21;
    /// Acknowledge a hello reply.
    pub const HELLO_RES_ACK: u8 = 0x22;
    /// Contacts close to a target.
    pub const RES: u8 = 0x29;
    /// Keyword search.
    pub const SEARCH_KEY_REQ: u8 = 0x33;
    /// Source search.
    pub const SEARCH_SOURCE_REQ: u8 = 0x34;
    /// Comments search.
    pub const SEARCH_NOTES_REQ: u8 = 0x35;
    /// Search results.
    pub const SEARCH_RES: u8 = 0x3B;
    /// Publish a keyword.
    pub const PUBLISH_KEY_REQ: u8 = 0x43;
    /// Publish a source.
    pub const PUBLISH_SOURCE_REQ: u8 = 0x44;
    /// Publish our rating and comment of a file.
    pub const PUBLISH_NOTES_REQ: u8 = 0x45;
    /// A node stored what we published.
    pub const PUBLISH_RES: u8 = 0x4B;
    /// Ping.
    pub const PING: u8 = 0x60;
    /// Pong, carrying the port the sender saw.
    pub const PONG: u8 = 0x61;
}

/// What a [`op::REQ`] asks for: how many contacts to return.
pub mod req_kind {
    /// While looking for a value (keyword or source): 2 contacts.
    pub const FIND_VALUE: u8 = 0x02;
    /// While looking for nodes to store a value on: 4 contacts.
    pub const STORE: u8 = 0x04;
    /// While looking for a node: 11 contacts.
    pub const FIND_NODE: u8 = 0x0B;
}

/// Tag IDs used in Kad results and hellos.
pub mod tag_id {
    /// Source type (1 and 4: directly reachable).
    pub const SOURCE_TYPE: u8 = 0xFF;
    /// Source IP (Kad byte order).
    pub const SOURCE_IP: u8 = 0xFE;
    /// Source TCP port.
    pub const SOURCE_PORT: u8 = 0xFD;
    /// Source or node UDP port.
    pub const SOURCE_UPORT: u8 = 0xFC;
    /// Crypt-layer bits of a source.
    pub const ENCRYPTION: u8 = 0xF3;
    /// File comment (notes).
    pub const DESCRIPTION: u8 = 0x0B;
    /// File rating, 1–5 (notes).
    pub const FILE_RATING: u8 = 0xF7;
    /// Hello options: UDP firewalled, TCP firewalled, ack requested.
    pub const KAD_MISC_OPTIONS: u8 = 0xF2;
}

// ---------------------------------------------------------------------------
// IDs
// ---------------------------------------------------------------------------

/// A 128-bit Kad ID: a node, a keyword hash or a file hash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KadId(pub u128);

impl KadId {
    /// Reads an ID in wire order (four little-endian `u32`, high first).
    #[must_use]
    pub fn from_wire(b: [u8; 16]) -> Self {
        let mut v: u128 = 0;
        for chunk in b.as_chunks::<4>().0 {
            let word = u32::from_le_bytes(*chunk);
            v = (v << 32) | u128::from(word);
        }
        Self(v)
    }

    /// Writes the ID in wire order. Also the form used in crypt keys.
    #[must_use]
    pub fn to_wire(self) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (i, chunk) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let shift = 96 - 32 * i;
            let word = u32::try_from((self.0 >> shift) & 0xFFFF_FFFF).unwrap_or(0);
            chunk.copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    /// A file hash or MD4 digest as a Kad ID (big-endian reading).
    #[must_use]
    pub fn from_hash(h: [u8; 16]) -> Self {
        Self(u128::from_be_bytes(h))
    }

    /// The ID as hash bytes, the inverse of [`KadId::from_hash`].
    #[must_use]
    pub fn to_hash(self) -> [u8; 16] {
        self.0.to_be_bytes()
    }

    /// The target of a keyword search: MD4 of the lowercase UTF-8 word.
    #[must_use]
    pub fn keyword(word: &str) -> Self {
        Self::from_hash(Md4::digest(word.to_lowercase().as_bytes()).into())
    }

    /// XOR distance to `other`.
    #[must_use]
    pub fn distance(self, other: Self) -> u128 {
        self.0 ^ other.0
    }

    /// True when a node with this ID is close enough to `target` to be
    /// asked for values (eMule's `SEARCHTOLERANCE`).
    #[must_use]
    pub fn within_tolerance(self, target: Self) -> bool {
        let top = self.distance(target) >> 96;
        top <= u128::from(SEARCH_TOLERANCE)
    }
}

/// Splits search text into Kad keywords as eMule does: separators are
/// whitespace and ` ()[]{}<>,._-!?:;\/"`, words shorter than 3 bytes are
/// dropped, the rest lowercased. The first word is the search target.
#[must_use]
pub fn keywords(text: &str) -> Vec<String> {
    const SEPARATORS: &str = " ()[]{}<>,._-!?:;\\/\"";
    text.split(|c: char| c.is_whitespace() || SEPARATORS.contains(c))
        .filter(|w| w.len() >= 3)
        .map(str::to_lowercase)
        .collect()
}

// ---------------------------------------------------------------------------
// Contacts and nodes.dat
// ---------------------------------------------------------------------------

/// A Kad node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KadContact {
    /// Node ID.
    pub id: KadId,
    /// IP address.
    pub ip: Ipv4Addr,
    /// UDP port (where Kad listens).
    pub udp_port: u16,
    /// TCP port.
    pub tcp_port: u16,
    /// Kad version.
    pub version: u8,
}

impl KadContact {
    /// True when the node can be spoken to obfuscated.
    #[must_use]
    pub fn supports_obfuscation(&self) -> bool {
        self.version >= MIN_OBFUSCATED_VERSION
    }

    fn read(p: &mut &[u8]) -> Result<Self> {
        let id = KadId::from_wire(p.read_array16("contact id")?);
        let ip = Ipv4Addr::from(p.read_u32("contact ip")?);
        let udp_port = p.read_u16("contact udp port")?;
        let tcp_port = p.read_u16("contact tcp port")?;
        let version = p.read_u8("contact version")?;
        Ok(Self {
            id,
            ip,
            udp_port,
            tcp_port,
            version,
        })
    }

    fn write(&self, out: &mut BytesMut) {
        out.put_slice(&self.id.to_wire());
        out.put_u32_le(u32::from(self.ip));
        out.put_u16_le(self.udp_port);
        out.put_u16_le(self.tcp_port);
        out.put_u8(self.version);
    }
}

/// Bytes per contact in `nodes.dat` versions 0 and 1 and in packets.
const CONTACT_LEN: usize = 25;
/// Most contacts we read from one `nodes.dat`.
const MAX_NODES_DAT: usize = 20_000;

/// Parses a `nodes.dat` (versions 1, 2 and 3, including bootstrap files).
///
/// # Errors
///
/// [`Error`] for the obsolete version-0 format or a truncated file.
pub fn parse_nodes_dat(data: &[u8]) -> Result<Vec<KadContact>> {
    let mut p = data;
    let first = p.read_u32("nodes.dat header")?;
    if first != 0 {
        return Err(Error::invalid("nodes.dat", "version 0 is too old"));
    }
    let version = p.read_u32("nodes.dat version")?;
    if !(1..=3).contains(&version) {
        return Err(Error::invalid(
            "nodes.dat",
            format!("unknown version {version}"),
        ));
    }
    let mut entry_len = CONTACT_LEN;
    if version == 3 {
        let edition = p.read_u32("nodes.dat bootstrap edition")?;
        if edition != 1 && edition != 0 {
            return Err(Error::invalid("nodes.dat", "unknown bootstrap edition"));
        }
        if edition == 0 {
            entry_len = CONTACT_LEN + 9;
        }
    } else if version >= 2 {
        entry_len = CONTACT_LEN + 9;
    }
    let count = p.read_u32("nodes.dat count")? as usize;
    if count > MAX_NODES_DAT || count.saturating_mul(entry_len) > p.remaining() {
        return Err(Error::Truncated("nodes.dat contacts"));
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let c = KadContact::read(&mut p)?;
        if entry_len > CONTACT_LEN {
            // Stored UDP key (tied to the IP we had then) and verified flag:
            // useless to a new session.
            p.advance(entry_len - CONTACT_LEN);
        }
        out.push(c);
    }
    Ok(out)
}

/// Writes contacts as a version-2 `nodes.dat`, readable by eMule and aMule.
#[must_use]
pub fn write_nodes_dat(contacts: &[KadContact]) -> Vec<u8> {
    let mut b = BytesMut::new();
    b.put_u32_le(0);
    b.put_u32_le(2);
    b.put_u32_le(u32::try_from(contacts.len()).unwrap_or(u32::MAX));
    for c in contacts {
        c.write(&mut b);
        b.put_u32_le(0); // UDP key
        b.put_u32_le(0); // IP the key was for
        b.put_u8(0); // verified
    }
    b.to_vec()
}

// ---------------------------------------------------------------------------
// Packets
// ---------------------------------------------------------------------------

/// A plain (not yet obfuscated) Kad datagram: `E4 <opcode> <payload>`.
#[must_use]
pub fn packet(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(payload.len() + 2);
    b.push(OP_KADEMLIA);
    b.push(opcode);
    b.extend_from_slice(payload);
    b
}

/// `BOOTSTRAP_REQ`: empty.
#[must_use]
pub fn bootstrap_req() -> Vec<u8> {
    packet(op::BOOTSTRAP_REQ, &[])
}

/// `REQ`: ask `receiver` for contacts close to `target`.
#[must_use]
pub fn req(kind: u8, target: KadId, receiver: KadId) -> Vec<u8> {
    let mut b = BytesMut::with_capacity(33);
    b.put_u8(kind);
    b.put_slice(&target.to_wire());
    b.put_slice(&receiver.to_wire());
    packet(op::REQ, &b)
}

/// `SEARCH_KEY_REQ` for the first keyword of `query`, with the whole query
/// as search terms when there is more to it than one word.
///
/// Returns `None` when the query has no word of 3 bytes or more.
#[must_use]
pub fn search_key_req(query: &SearchQuery) -> Option<(KadId, Vec<u8>)> {
    let words = keywords(&query.text);
    let first = words.first()?;
    let target = KadId::keyword(first);
    let plain = words.len() == 1
        && query.file_type.is_none()
        && query.min_size.is_none()
        && query.max_size.is_none()
        && query.extension.is_none();
    let mut b = BytesMut::new();
    b.put_slice(&target.to_wire());
    if plain {
        b.put_u16_le(0);
    } else {
        b.put_u16_le(0x8000);
        b.put_slice(&search_terms(query));
    }
    Some((target, packet(op::SEARCH_KEY_REQ, &b)))
}

/// `SEARCH_SOURCE_REQ`: who has the file `hash` of `size` bytes.
#[must_use]
pub fn search_source_req(hash: FileHash, size: u64) -> (KadId, Vec<u8>) {
    let target = KadId::from_hash(hash.0);
    let mut b = BytesMut::with_capacity(26);
    b.put_slice(&target.to_wire());
    b.put_u16_le(0);
    b.put_u64_le(size);
    (target, packet(op::SEARCH_SOURCE_REQ, &b))
}

/// Most files in one `PUBLISH_KEY_REQ` (eMule's limit).
pub const MAX_FILES_PER_KEY_PUBLISH: usize = 50;

/// A tag with the smallest integer type that holds `v`, as eMule's
/// `CTagVarInt` writes it.
fn var_int(id: u8, v: u64) -> Tag {
    let value = if let Ok(v) = u8::try_from(v) {
        TagValue::U8(v)
    } else if let Ok(v) = u16::try_from(v) {
        TagValue::U16(v)
    } else if let Ok(v) = u32::try_from(v) {
        TagValue::U32(v)
    } else {
        TagValue::U64(v)
    };
    Tag::id(id, value)
}

fn put_tags(b: &mut BytesMut, tags: &[Tag]) {
    b.put_u8(u8::try_from(tags.len()).unwrap_or(u8::MAX));
    for t in tags {
        t.encode(b);
    }
}

/// `PUBLISH_SOURCE_REQ`: we have the complete file `hash` of `size` bytes
/// and accept connections on `tcp_port`. `user_hash` is our eD2k user hash
/// (the key a downloader needs to obfuscate the connection) and `crypt`
/// our crypt bits (supported, requested, required).
///
/// Only for a reachable client: the source type says "HighID" (1, or 4
/// above 4 GiB).
#[must_use]
pub fn publish_source_req(
    hash: FileHash,
    user_hash: [u8; 16],
    tcp_port: u16,
    size: u64,
    crypt: u8,
) -> (KadId, Vec<u8>) {
    let target = KadId::from_hash(hash.0);
    let large = size > u64::from(u32::MAX);
    let mut b = BytesMut::with_capacity(64);
    b.put_slice(&target.to_wire());
    b.put_slice(&KadId::from_hash(user_hash).to_wire());
    put_tags(
        &mut b,
        &[
            Tag::id(tag_id::SOURCE_TYPE, TagValue::U8(if large { 4 } else { 1 })),
            var_int(tag_id::SOURCE_PORT, u64::from(tcp_port)),
            var_int(ft::FILESIZE, size),
            Tag::id(tag_id::ENCRYPTION, TagValue::U8(crypt & 0x07)),
        ],
    );
    (target, packet(op::PUBLISH_SOURCE_REQ, &b))
}

/// A file to publish under a keyword.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedFile {
    /// File hash.
    pub hash: FileHash,
    /// Name it is shared under.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
}

/// `PUBLISH_KEY_REQ` packets announcing `files` under `keyword`: name,
/// size, one complete source (us) and the eD2k file type when known. At
/// most [`MAX_FILES_PER_KEY_PUBLISH`] files per packet.
#[must_use]
pub fn publish_key_req(keyword: KadId, files: &[PublishedFile]) -> Vec<Vec<u8>> {
    files
        .chunks(MAX_FILES_PER_KEY_PUBLISH)
        .map(|chunk| {
            let mut b = BytesMut::new();
            b.put_slice(&keyword.to_wire());
            b.put_u16_le(u16::try_from(chunk.len()).unwrap_or(0));
            for f in chunk {
                b.put_slice(&KadId::from_hash(f.hash.0).to_wire());
                let mut tags = vec![
                    Tag::id(ft::FILENAME, TagValue::Str(f.name.clone())),
                    var_int(ft::FILESIZE, f.size),
                    var_int(ft::SOURCES, 1),
                ];
                if let Some(t) = FileType::from_name(&f.name) {
                    // eMule publishes archives and CD images as programs.
                    let t = match t {
                        FileType::Archive | FileType::CdImage => FileType::Program,
                        other => other,
                    };
                    tags.push(Tag::id(ft::FILETYPE, TagValue::Str(t.as_ed2k().into())));
                }
                put_tags(&mut b, &tags);
            }
            packet(op::PUBLISH_KEY_REQ, &b)
        })
        .collect()
}

/// `PONG`: tell the pinger which UDP port we saw it on.
#[must_use]
pub fn pong(port: u16) -> Vec<u8> {
    packet(op::PONG, &port.to_le_bytes())
}

/// One answer in a search reply: the answer ID and its tags.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchAnswer {
    /// File hash (keyword search) or source user hash (source search).
    pub answer: KadId,
    /// Tags describing it.
    pub tags: Vec<Tag>,
}

/// A parsed Kad message.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum KadMessage {
    /// Contacts to start from, and the sender's own details.
    BootstrapRes {
        /// Sender's node ID.
        sender: KadId,
        /// Sender's TCP port.
        tcp_port: u16,
        /// Sender's Kad version.
        version: u8,
        /// Contacts.
        contacts: Vec<KadContact>,
    },
    /// Contacts close to `target`.
    Res {
        /// The target asked for.
        target: KadId,
        /// Contacts.
        contacts: Vec<KadContact>,
    },
    /// Search results for `target`.
    SearchRes {
        /// Who answered.
        sender: KadId,
        /// The search target.
        target: KadId,
        /// Answers.
        answers: Vec<SearchAnswer>,
    },
    /// Ping.
    Ping,
    /// Pong with the port the other side saw.
    Pong(u16),
    /// A node stored what we published under `target`.
    PublishRes {
        /// Keyword or file published.
        target: KadId,
        /// How full the node is for that target, 0–100.
        load: u8,
    },
    /// Anything else: requests we do not serve, hellos, publishing.
    Other(u8),
}

/// Most contacts accepted in one reply (eMule sends at most 32).
const MAX_CONTACTS_PER_REPLY: usize = 64;
/// Most answers accepted in one search reply.
const MAX_ANSWERS_PER_REPLY: usize = 300;

/// Parses a plain Kad datagram (`E4`, or `E5` packed).
///
/// # Errors
///
/// [`Error`] for a datagram that is not Kad, inflates past the limit, or is
/// truncated.
pub fn parse(datagram: &[u8]) -> Result<KadMessage> {
    let mut p = datagram;
    let proto = p.read_u8("kad protocol")?;
    let opcode = p.read_u8("kad opcode")?;
    let inflated;
    let mut body: &[u8] = match proto {
        OP_KADEMLIA => p,
        OP_KADEMLIA_PACKED => {
            inflated = inflate(p)?;
            &inflated
        }
        other => {
            return Err(Error::invalid(
                "kad packet",
                format!("protocol {other:#04x}"),
            ));
        }
    };
    let p = &mut body;
    Ok(match opcode {
        op::BOOTSTRAP_RES => {
            let sender = KadId::from_wire(p.read_array16("bootstrap sender")?);
            let tcp_port = p.read_u16("bootstrap tcp port")?;
            let version = p.read_u8("bootstrap version")?;
            let n = usize::from(p.read_u16("bootstrap count")?);
            KadMessage::BootstrapRes {
                sender,
                tcp_port,
                version,
                contacts: read_contacts(p, n)?,
            }
        }
        op::RES => {
            let target = KadId::from_wire(p.read_array16("res target")?);
            let n = usize::from(p.read_u8("res count")?);
            KadMessage::Res {
                target,
                contacts: read_contacts(p, n)?,
            }
        }
        op::SEARCH_RES => {
            let sender = KadId::from_wire(p.read_array16("search sender")?);
            let target = KadId::from_wire(p.read_array16("search target")?);
            let n = usize::from(p.read_u16("search count")?);
            if n > MAX_ANSWERS_PER_REPLY {
                return Err(Error::invalid("kad search reply", "too many answers"));
            }
            let mut answers = Vec::with_capacity(n);
            for _ in 0..n {
                let answer = KadId::from_wire(p.read_array16("search answer")?);
                let count = usize::from(p.read_u8("answer tag count")?);
                let mut tags = Vec::with_capacity(count);
                for _ in 0..count {
                    tags.push(Tag::decode(p)?);
                }
                answers.push(SearchAnswer { answer, tags });
            }
            KadMessage::SearchRes {
                sender,
                target,
                answers,
            }
        }
        op::PING => KadMessage::Ping,
        op::PONG => KadMessage::Pong(p.read_u16("pong port")?),
        op::PUBLISH_RES => KadMessage::PublishRes {
            target: KadId::from_wire(p.read_array16("publish target")?),
            load: p.read_u8("publish load")?,
        },
        other => KadMessage::Other(other),
    })
}

fn read_contacts(p: &mut &[u8], n: usize) -> Result<Vec<KadContact>> {
    if n > MAX_CONTACTS_PER_REPLY {
        return Err(Error::invalid("kad contacts", "too many"));
    }
    if n.saturating_mul(CONTACT_LEN) > p.remaining() {
        return Err(Error::Truncated("kad contacts"));
    }
    (0..n).map(|_| KadContact::read(p)).collect()
}

fn inflate(data: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .take(MAX_INFLATED as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| Error::invalid("kad packet", "bad zlib data"))?;
    if out.len() > MAX_INFLATED {
        return Err(Error::invalid("kad packet", "inflates too large"));
    }
    Ok(out)
}

/// A keyword search answer as a search result (`None` without name or size).
#[must_use]
pub fn keyword_result(a: &SearchAnswer) -> Option<SearchResult> {
    result_from_tags(FileHash(a.answer.to_hash()), ClientId(0), 0, &a.tags)
        .ok()
        .filter(|r| r.name.is_some() && r.size.is_some())
}

/// A directly reachable source from a source search answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KadSource {
    /// The source's user hash (needed to connect obfuscated).
    pub user_hash: UserHash,
    /// IP address.
    pub ip: Ipv4Addr,
    /// TCP port.
    pub tcp_port: u16,
    /// Crypt-layer bits it announced.
    pub crypt: u8,
}

/// A source search answer as a reachable source. `None` for sources that
/// need a buddy to call back (types 3, 5, 6) or lack an address.
#[must_use]
pub fn source_result(a: &SearchAnswer) -> Option<KadSource> {
    let mut kind = 0u64;
    let mut ip = 0u64;
    let mut port = 0u64;
    let mut crypt = 0u64;
    for t in &a.tags {
        let tag::TagName::Id(id) = t.name else {
            continue;
        };
        let v = t.as_u64().unwrap_or(0);
        match id {
            tag_id::SOURCE_TYPE => kind = v,
            tag_id::SOURCE_IP => ip = v,
            tag_id::SOURCE_PORT => port = v,
            tag_id::ENCRYPTION => crypt = v,
            _ => {}
        }
    }
    if kind != 1 && kind != 4 {
        return None;
    }
    let ip = Ipv4Addr::from(u32::try_from(ip).ok()?);
    let tcp_port = u16::try_from(port).ok().filter(|p| *p != 0)?;
    Some(KadSource {
        user_hash: UserHash(a.answer.to_hash()),
        ip,
        tcp_port,
        crypt: u8::try_from(crypt & 0xFF).unwrap_or(0),
    })
}

/// Someone's rating and comment of a file, from a Kad notes search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KadNote {
    /// Kad ID of who published it.
    pub publisher: KadId,
    /// File name as they have it (untrusted).
    pub name: String,
    /// 0 not rated, 1 fake … 5 excellent.
    pub rating: u8,
    /// Comment, cleaned.
    pub comment: String,
}

/// `SEARCH_NOTES_REQ`: ratings and comments others published for the file.
#[must_use]
pub fn search_notes_req(hash: FileHash, size: u64) -> (KadId, Vec<u8>) {
    let target = KadId::from_hash(hash.0);
    let mut b = BytesMut::with_capacity(24);
    b.put_slice(&target.to_wire());
    b.put_u64_le(size);
    (target, packet(op::SEARCH_NOTES_REQ, &b))
}

/// `PUBLISH_NOTES_REQ`: our rating (0–5) and comment of a shared file, under
/// our Kad ID, like eMule.
#[must_use]
pub fn publish_notes_req(
    file: &PublishedFile,
    publisher: KadId,
    rating: u8,
    comment: &str,
) -> (KadId, Vec<u8>) {
    let target = KadId::from_hash(file.hash.0);
    let mut b = BytesMut::new();
    b.put_slice(&target.to_wire());
    b.put_slice(&publisher.to_wire());
    let mut tags = vec![Tag::id(ft::FILENAME, TagValue::Str(file.name.clone()))];
    if (1..=crate::peer::MAX_RATING).contains(&rating) {
        tags.push(var_int(tag_id::FILE_RATING, u64::from(rating)));
    }
    let comment = crate::peer::clean_comment(comment);
    if !comment.is_empty() {
        tags.push(Tag::id(tag_id::DESCRIPTION, TagValue::Str(comment)));
    }
    tags.push(var_int(ft::FILESIZE, file.size));
    put_tags(&mut b, &tags);
    (target, packet(op::PUBLISH_NOTES_REQ, &b))
}

/// A notes search answer as a [`KadNote`] (`None` when it has neither a
/// rating nor a comment, e.g. a source answer for the same file).
#[must_use]
pub fn note_result(a: &SearchAnswer) -> Option<KadNote> {
    let mut name = String::new();
    let mut rating = 0u8;
    let mut comment = String::new();
    for t in &a.tags {
        let tag::TagName::Id(id) = t.name else {
            continue;
        };
        match id {
            ft::FILENAME => {
                name = t
                    .as_str()
                    .map(|s| s.chars().take(255).collect())
                    .unwrap_or_default();
            }
            tag_id::FILE_RATING => {
                rating = t
                    .as_u64()
                    .and_then(|v| u8::try_from(v).ok())
                    .filter(|v| *v <= crate::peer::MAX_RATING)
                    .unwrap_or(0);
            }
            tag_id::DESCRIPTION => {
                comment = t
                    .as_str()
                    .map(crate::peer::clean_comment)
                    .unwrap_or_default();
            }
            _ => {}
        }
    }
    (rating != 0 || !comment.is_empty()).then_some(KadNote {
        publisher: a.answer,
        name,
        rating,
        comment,
    })
}

// ---------------------------------------------------------------------------
// Obfuscation
// ---------------------------------------------------------------------------

const UDP_SYNC_CLIENT: u32 = 0x395F_2EC1;
/// Marker, random key part (2), magic (4), padding length (1).
const CRYPT_HEADER: usize = 8;
/// Plain protocol bytes the first byte of an obfuscated datagram must avoid.
const RESERVED_MARKERS: [u8; 6] = [0xC5, 0xE5, 0xE4, 0xA3, 0xB2, 0xD4];

/// Which key a Kad datagram is obfuscated with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KadKey {
    /// The receiver's node ID (known from its contact details).
    NodeId(KadId),
    /// A verify key the receiver handed us earlier for our IP.
    ReceiverKey(u32),
}

fn keystream(key: KadKey, random: [u8; 2]) -> Rc4 {
    let mut md5 = Md5::new();
    match key {
        KadKey::NodeId(id) => md5.update(id.to_wire()),
        KadKey::ReceiverKey(k) => md5.update(k.to_le_bytes()),
    }
    md5.update(random);
    Rc4::new_without_discard(&md5.finalize().into())
}

/// Obfuscates a Kad datagram.
///
/// `receiver_verify_key` is the key the receiver gave us (0 if none yet);
/// `sender_verify_key` is ours for the receiver's IP, which it will echo
/// back so we can tell its replies from forgeries. `random` and `marker`
/// should come from a random source.
#[must_use]
pub fn encrypt(
    datagram: &[u8],
    key: KadKey,
    receiver_verify_key: u32,
    sender_verify_key: u32,
    random: u16,
    marker: u8,
) -> Vec<u8> {
    let mut marker = match key {
        KadKey::NodeId(_) => marker & 0xFC,
        KadKey::ReceiverKey(_) => (marker & 0xFC) | 0x02,
    };
    if RESERVED_MARKERS.contains(&marker) {
        marker = match key {
            KadKey::NodeId(_) => 0x00,
            KadKey::ReceiverKey(_) => 0x02,
        };
    }
    let random = random.to_le_bytes();
    let mut rc4 = keystream(key, random);
    let mut out = Vec::with_capacity(datagram.len() + CRYPT_HEADER + 8);
    out.push(marker);
    out.extend_from_slice(&random);
    out.extend_from_slice(&UDP_SYNC_CLIENT.to_le_bytes());
    out.push(0); // no padding, like eMule
    out.extend_from_slice(&receiver_verify_key.to_le_bytes());
    out.extend_from_slice(&sender_verify_key.to_le_bytes());
    out.extend_from_slice(datagram);
    rc4.apply(&mut out[3..]);
    out
}

/// A decrypted Kad datagram.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decrypted {
    /// The plain datagram (`E4`/`E5 …`).
    pub datagram: Vec<u8>,
    /// The key the sender echoed back to us. Equal to ours for its IP when
    /// the packet answers something we sent.
    pub receiver_verify_key: u32,
    /// The sender's key for our IP: use it when writing back.
    pub sender_verify_key: u32,
}

/// Undoes Kad obfuscation, trying our node ID and our verify key for the
/// sender's IP. `None` when `buf` is not a Kad datagram obfuscated for us.
#[must_use]
pub fn decrypt(buf: &[u8], our_id: KadId, our_key_for_sender: u32) -> Option<Decrypted> {
    if buf.len() <= CRYPT_HEADER + 8 || RESERVED_MARKERS.contains(&buf[0]) {
        return None;
    }
    let random = [buf[1], buf[2]];
    // Kad markers have bit 0 clear; bit 1 says which key, but old clients set
    // it at random, so try both.
    let order = if buf[0] & 0x02 != 0 {
        [
            KadKey::ReceiverKey(our_key_for_sender),
            KadKey::NodeId(our_id),
        ]
    } else {
        [
            KadKey::NodeId(our_id),
            KadKey::ReceiverKey(our_key_for_sender),
        ]
    };
    for key in order {
        if matches!(key, KadKey::ReceiverKey(0)) {
            continue;
        }
        let mut rc4 = keystream(key, random);
        let mut rest = buf[3..].to_vec();
        rc4.apply(&mut rest);
        if u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) != UDP_SYNC_CLIENT {
            continue;
        }
        let pad = usize::from(rest[4]);
        let start = 5 + pad;
        let keys = rest.get(start..start + 8)?;
        let receiver_verify_key = u32::from_le_bytes([keys[0], keys[1], keys[2], keys[3]]);
        let sender_verify_key = u32::from_le_bytes([keys[4], keys[5], keys[6], keys[7]]);
        let datagram = rest.get(start + 8..)?.to_vec();
        if datagram.len() < 2 {
            return None;
        }
        return Some(Decrypted {
            datagram,
            receiver_verify_key,
            sender_verify_key,
        });
    }
    None
}

/// Our verify key for a peer's IP: a keyed hash, never 0, so replies can be
/// told apart from packets forged by others.
#[must_use]
pub fn verify_key(secret: u32, ip: Ipv4Addr) -> u32 {
    let mut md5 = Md5::new();
    md5.update(secret.to_le_bytes());
    md5.update(ip.octets());
    let d: [u8; 16] = md5.finalize().into();
    let folded = d
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .fold(0, |a, b| a ^ b);
    folded % 0xFFFF_FFFE + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opcodes::ft;
    use crate::tag::TagValue;

    #[test]
    fn ids_keep_wire_and_hash_order_apart() {
        let h: [u8; 16] = core::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
        let id = KadId::from_hash(h);
        assert_eq!(id.to_hash(), h);
        // Each 4-byte group is reversed on the wire.
        assert_eq!(
            id.to_wire(),
            [3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12]
        );
        assert_eq!(KadId::from_wire(id.to_wire()), id);
    }

    #[test]
    fn keyword_split_and_hash_follow_emule() {
        assert_eq!(
            keywords("La Senda de los Dragones 10) Aliados-peligrosos.epub"),
            ["senda", "los", "dragones", "aliados", "peligrosos", "epub"]
        );
        assert!(keywords("a bc de").is_empty());
        // MD4("ubuntu") read big-endian.
        let digest: [u8; 16] = Md4::digest(b"ubuntu").into();
        assert_eq!(KadId::keyword("Ubuntu"), KadId::from_hash(digest));
    }

    #[test]
    fn tolerance_is_on_the_top_32_bits() {
        let t = KadId(0xABCD_0000_0000_0000_0000_0000_0000_0000);
        assert!(KadId(t.0 ^ (1u128 << 100)).within_tolerance(t));
        assert!(!KadId(t.0 ^ (1u128 << 127)).within_tolerance(t));
    }

    #[test]
    fn nodes_dat_round_trip_and_versions() {
        let c = KadContact {
            id: KadId(42),
            ip: Ipv4Addr::new(1, 2, 3, 4),
            udp_port: 4672,
            tcp_port: 4662,
            version: 8,
        };
        let file = write_nodes_dat(&[c, c]);
        assert_eq!(parse_nodes_dat(&file).unwrap(), vec![c, c]);
        // IPs travel little-endian.
        assert_eq!(&file[12 + 16..12 + 20], &[4, 3, 2, 1]);
        // Version-3 bootstrap file: 25-byte entries.
        let mut v3 = vec![0, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
        let mut b = BytesMut::new();
        c.write(&mut b);
        v3.extend_from_slice(&b);
        assert_eq!(parse_nodes_dat(&v3).unwrap(), vec![c]);
        assert!(parse_nodes_dat(&[5, 0, 0, 0]).is_err(), "version 0 refused");
        let mut lying = file;
        lying[8] = 0xFF; // count far beyond the data
        assert!(parse_nodes_dat(&lying).is_err());
    }

    #[test]
    fn obfuscation_round_trip_with_both_keys() {
        let plain = bootstrap_req();
        let node = KadId(0x1234_5678_9ABC_DEF0_1122_3344_5566_7788);
        let by_id = encrypt(&plain, KadKey::NodeId(node), 0, 777, 0xBEEF, 0x55);
        assert_eq!(by_id[0] & 0x03, 0);
        let d = decrypt(&by_id, node, 999).unwrap();
        assert_eq!(d.datagram, plain);
        assert_eq!((d.receiver_verify_key, d.sender_verify_key), (0, 777));
        // Wrong node ID and no receiver key: not for us.
        assert_eq!(decrypt(&by_id, KadId(1), 0), None);

        let by_key = encrypt(&plain, KadKey::ReceiverKey(999), 999, 5, 7, 0xFF);
        assert_eq!(by_key[0] & 0x03, 0x02);
        let d = decrypt(&by_key, KadId(1), 999).unwrap();
        assert_eq!((d.datagram, d.receiver_verify_key), (plain, 999));
        assert_eq!(decrypt(&by_key, KadId(1), 998), None);
        // Plain Kad is never taken for obfuscated.
        assert_eq!(decrypt(&bootstrap_req(), node, 999), None);
    }

    #[test]
    fn verify_keys_are_per_ip_and_never_zero() {
        let a = verify_key(1, Ipv4Addr::new(1, 1, 1, 1));
        assert_ne!(a, verify_key(1, Ipv4Addr::new(1, 1, 1, 2)));
        assert_ne!(a, verify_key(2, Ipv4Addr::new(1, 1, 1, 1)));
        assert_ne!(a, 0);
    }

    #[test]
    fn parses_replies_and_results() {
        let c = KadContact {
            id: KadId(7),
            ip: Ipv4Addr::new(8, 8, 4, 4),
            udp_port: 1000,
            tcp_port: 2000,
            version: 9,
        };
        let mut b = BytesMut::new();
        b.put_slice(&KadId(5).to_wire());
        b.put_u8(1);
        c.write(&mut b);
        assert_eq!(
            parse(&packet(op::RES, &b)).unwrap(),
            KadMessage::Res {
                target: KadId(5),
                contacts: vec![c]
            }
        );

        // A packed (E5) source reply: one reachable source, one buddy source.
        let user = [9u8; 16];
        let mut b = BytesMut::new();
        b.put_slice(&KadId(1).to_wire());
        b.put_slice(&KadId(2).to_wire());
        b.put_u16_le(2);
        for kind in [1u8, 3] {
            b.put_slice(&KadId::from_hash(user).to_wire());
            b.put_u8(4);
            Tag::id(tag_id::SOURCE_TYPE, TagValue::U8(kind)).encode(&mut b);
            Tag::id(
                tag_id::SOURCE_IP,
                TagValue::U32(u32::from(Ipv4Addr::new(5, 6, 7, 8))),
            )
            .encode(&mut b);
            Tag::id(tag_id::SOURCE_PORT, TagValue::U16(4662)).encode(&mut b);
            Tag::id(tag_id::ENCRYPTION, TagValue::U8(0x03)).encode(&mut b);
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut z, &b).unwrap();
        let mut packed = vec![OP_KADEMLIA_PACKED, op::SEARCH_RES];
        packed.extend_from_slice(&z.finish().unwrap());
        let KadMessage::SearchRes { answers, .. } = parse(&packed).unwrap() else {
            panic!("not a search reply");
        };
        let sources: Vec<_> = answers.iter().filter_map(source_result).collect();
        assert_eq!(
            sources,
            vec![KadSource {
                user_hash: UserHash(user),
                ip: Ipv4Addr::new(5, 6, 7, 8),
                tcp_port: 4662,
                crypt: 3
            }]
        );

        // Keyword answer with a 64-bit size as BSOB.
        let a = SearchAnswer {
            answer: KadId::from_hash([1; 16]),
            tags: vec![
                Tag::id(ft::FILENAME, TagValue::Str("libro.epub".into())),
                Tag::id(
                    ft::FILESIZE,
                    TagValue::Bytes(5_684_479u64.to_le_bytes().to_vec()),
                ),
            ],
        };
        let r = keyword_result(&a).unwrap();
        assert_eq!((r.hash, r.size), (FileHash([1; 16]), Some(5_684_479)));
    }

    #[test]
    fn search_requests_target_the_first_keyword() {
        let q = SearchQuery {
            text: "aliados peligrosos".into(),
            file_type: None,
            min_size: None,
            max_size: None,
            extension: None,
        };
        let (target, p) = search_key_req(&q).unwrap();
        assert_eq!(target, KadId::keyword("aliados"));
        assert_eq!(&p[2..18], &target.to_wire());
        assert_eq!(
            &p[18..20],
            &0x8000u16.to_le_bytes(),
            "more words: terms follow"
        );
        let one = SearchQuery {
            text: "aliados".into(),
            ..q
        };
        assert_eq!(search_key_req(&one).unwrap().1.len(), 2 + 16 + 2);
        assert!(
            search_key_req(&SearchQuery {
                text: "a b".into(),
                ..one
            })
            .is_none()
        );

        let (t, p) = search_source_req(FileHash([3; 16]), 99);
        assert_eq!(t, KadId::from_hash([3; 16]));
        assert_eq!(p.len(), 2 + 16 + 2 + 8);
    }

    #[test]
    fn publish_packets_carry_what_a_node_stores() {
        let file = FileHash([0x11; 16]);
        let user = [0x22; 16];
        let (target, pkt) = publish_source_req(file, user, 50_000, 5 << 30, 0x07);
        assert_eq!(target, KadId::from_hash(file.0));
        assert_eq!(&pkt[..2], &[OP_KADEMLIA, op::PUBLISH_SOURCE_REQ]);
        let mut p = &pkt[2..];
        assert_eq!(KadId::from_wire(p.read_array16("t").unwrap()), target);
        assert_eq!(
            KadId::from_wire(p.read_array16("u").unwrap()),
            KadId::from_hash(user)
        );
        let n = p.read_u8("n").unwrap();
        let tags: Vec<Tag> = (0..n).map(|_| Tag::decode(&mut p).unwrap()).collect();
        let get = |id| tags.iter().find(|t| t.is(id)).and_then(Tag::as_u64);
        // Above 4 GiB: source type 4, and the size needs 64 bits.
        assert_eq!(get(tag_id::SOURCE_TYPE), Some(4));
        assert_eq!(get(tag_id::SOURCE_PORT), Some(50_000));
        assert_eq!(get(ft::FILESIZE), Some(5 << 30));
        assert_eq!(get(tag_id::ENCRYPTION), Some(0x07));
        assert!(p.is_empty());

        let files: Vec<PublishedFile> = (0..120u8)
            .map(|i| PublishedFile {
                hash: FileHash([i; 16]),
                name: format!("libro {i}.epub"),
                size: 1000 + u64::from(i),
            })
            .collect();
        let kw = KadId::keyword("libro");
        let packets = publish_key_req(kw, &files);
        assert_eq!(packets.len(), 3, "50 + 50 + 20");
        let mut p = &packets[2][2..];
        assert_eq!(KadId::from_wire(p.read_array16("k").unwrap()), kw);
        assert_eq!(p.read_u16("c").unwrap(), 20);
        assert_eq!(
            KadId::from_wire(p.read_array16("f").unwrap()),
            KadId::from_hash([100; 16])
        );
        let n = p.read_u8("n").unwrap();
        let tags: Vec<Tag> = (0..n).map(|_| Tag::decode(&mut p).unwrap()).collect();
        assert_eq!(
            tags.iter()
                .find(|t| t.is(ft::FILENAME))
                .and_then(|t| t.as_str()),
            Some("libro 100.epub")
        );
        assert_eq!(
            tags.iter()
                .find(|t| t.is(ft::FILETYPE))
                .and_then(|t| t.as_str()),
            Some("Doc")
        );

        let mut res = BytesMut::new();
        res.put_slice(&kw.to_wire());
        res.put_u8(40);
        assert_eq!(
            parse(&packet(op::PUBLISH_RES, &res)).unwrap(),
            KadMessage::PublishRes {
                target: kw,
                load: 40
            }
        );
    }

    #[test]
    fn notes_publish_and_parse() {
        let f = PublishedFile {
            hash: FileHash([0x31; 16]),
            name: "peli.avi".into(),
            size: 700_000_000,
        };
        let me = KadId(42);
        let (target, pkt) = publish_notes_req(&f, me, 1, "fake: es otra cosa");
        assert_eq!(target, KadId::from_hash(f.hash.0));
        assert_eq!(&pkt[..2], &[OP_KADEMLIA, op::PUBLISH_NOTES_REQ]);
        let mut p = &pkt[2..];
        assert_eq!(KadId::from_wire(p.read_array16("t").unwrap()), target);
        assert_eq!(KadId::from_wire(p.read_array16("p").unwrap()), me);
        let n = p.read_u8("n").unwrap();
        let tags: Vec<Tag> = (0..n).map(|_| Tag::decode(&mut p).unwrap()).collect();
        // A node answers a notes search with those same tags.
        let note = note_result(&SearchAnswer { answer: me, tags }).unwrap();
        assert_eq!(
            note,
            KadNote {
                publisher: me,
                name: "peli.avi".into(),
                rating: 1,
                comment: "fake: es otra cosa".into()
            }
        );
        // A source answer for the same file is not a note.
        let src = SearchAnswer {
            answer: me,
            tags: vec![Tag::id(tag_id::SOURCE_TYPE, TagValue::U8(1))],
        };
        assert!(note_result(&src).is_none());
        let (_, q) = search_notes_req(f.hash, f.size);
        assert_eq!(&q[..2], &[OP_KADEMLIA, op::SEARCH_NOTES_REQ]);
        assert_eq!(q.len(), 2 + 16 + 8);
    }
}

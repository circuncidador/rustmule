//! Client ⇄ client messages: handshake and both sides of the transfer
//! protocol (asking for files and serving them).
//!
//! Privacy choices baked into what we announce in our `Hello` (we do
//! accept file comments and ratings, like eMule):
//! - no extended file requests, so we never tell a peer which parts of a file
//!   we already hold;
//! - "no view shared files", so peers do not even try to list our shares;
//! - no secure identification, source exchange or comments.

use std::net::SocketAddrV4;

use bytes::{Buf, BufMut, Bytes, BytesMut};

use crate::codec::RawPacket;
use crate::error::{Error, Result};
use crate::hash::PART_SIZE;
use crate::opcodes::{EDONKEY_VERSION, EMULE_VERSION, Protocol, ct};
use crate::tag::{self, Tag, TagValue};
use crate::types::{ClientId, FileHash, UserHash};
use crate::wire::{ReadExt, WriteExt};

/// Size of one request block (eMule's `EMBLOCKSIZE`).
pub const BLOCK_SIZE: u64 = 184_320;
/// Blocks per `REQUESTPARTS` packet.
pub const BLOCKS_PER_REQUEST: usize = 3;
/// Data bytes per `SENDINGPART` packet when we upload (eMule's 10 KiB).
pub const UPLOAD_CHUNK: usize = 10_240;

/// Peer opcodes.
pub mod op {
    /// First message on a new peer connection.
    pub const HELLO: u8 = 0x01;
    /// Reply to [`HELLO`].
    pub const HELLO_ANSWER: u8 = 0x4C;
    /// Ask for parts.
    pub const REQUEST_PARTS: u8 = 0x47;
    /// Data block.
    pub const SENDING_PART: u8 = 0x46;
    /// Peer does not have the file.
    pub const FILE_REQ_ANS_NO_FIL: u8 = 0x48;
    /// We are done downloading from the peer.
    pub const END_OF_DOWNLOAD: u8 = 0x49;
    /// Someone wants to list our shared files.
    pub const ASK_SHARED_FILES: u8 = 0x4A;
    /// Select the file for the following requests.
    pub const SET_REQ_FILE_ID: u8 = 0x4F;
    /// Which parts the peer has.
    pub const FILE_STATUS: u8 = 0x50;
    /// Ask for part hashes.
    pub const HASHSET_REQUEST: u8 = 0x51;
    /// Part hashes.
    pub const HASHSET_ANSWER: u8 = 0x52;
    /// Ask for an upload slot.
    pub const START_UPLOAD_REQ: u8 = 0x54;
    /// Upload slot granted.
    pub const ACCEPT_UPLOAD_REQ: u8 = 0x55;
    /// Stop transferring.
    pub const CANCEL_TRANSFER: u8 = 0x56;
    /// Peer will not serve more requests now.
    pub const OUT_OF_PART_REQS: u8 = 0x57;
    /// Ask for the file name (also selects the file).
    pub const REQUEST_FILENAME: u8 = 0x58;
    /// File name.
    pub const REQ_FILENAME_ANSWER: u8 = 0x59;
    /// Queue position (classic).
    pub const QUEUE_RANK: u8 = 0x5C;
    /// "You may not list my files".
    pub const ASK_SHARED_DENIED: u8 = 0x61;
    /// eMule: queue position.
    pub const QUEUE_RANKING: u8 = 0x60;
    /// eMule: client info (old clients).
    pub const EMULE_INFO: u8 = 0x01;
    /// eMule: answer to client info.
    pub const EMULE_INFO_ANSWER: u8 = 0x02;
    /// eMule: compressed data block.
    pub const COMPRESSED_PART: u8 = 0x40;
    /// eMule: compressed data block, 64-bit offsets.
    pub const COMPRESSED_PART_I64: u8 = 0xA1;
    /// eMule: data block, 64-bit offsets.
    pub const SENDING_PART_I64: u8 = 0xA2;
    /// eMule: ask for parts, 64-bit offsets.
    pub const REQUEST_PARTS_I64: u8 = 0xA3;
    /// eMule: the sender's rating and comment of the requested file.
    pub const FILE_DESC: u8 = 0x61;
}

/// Longest file comment eMule sends or shows (`MAXFILECOMMENTLEN`).
pub const MAX_COMMENT_CHARS: usize = 50;
/// Highest rating: 1 fake/corrupt, 2 poor, 3 fair, 4 good, 5 excellent.
pub const MAX_RATING: u8 = 5;

/// Cleans a comment from the network or the user: no control characters,
/// trimmed, at most [`MAX_COMMENT_CHARS`].
#[must_use]
pub fn clean_comment(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_COMMENT_CHARS)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// Hello tag identifiers beyond the basic ones.
mod hello_tag {
    pub const UDP_PORTS: u8 = 0xF9;
    pub const MISC_OPTIONS1: u8 = 0xFA;
    pub const MISC_OPTIONS2: u8 = 0xFE;
}

/// Crypt-layer bits in misc options 2 and in obfuscated source lists.
pub mod crypt_flags {
    /// Supports obfuscation.
    pub const SUPPORTED: u8 = 0x01;
    /// Prefers obfuscation.
    pub const REQUESTED: u8 = 0x02;
    /// Requires obfuscation.
    pub const REQUIRED: u8 = 0x04;
    /// (Source lists only) a user hash follows.
    pub const HAS_HASH: u8 = 0x80;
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
    /// Crypt-layer bits ([`crypt_flags`]).
    pub crypt: u8,
    /// Supports files above 4 GiB.
    pub large_files: bool,
    /// Accepts file comments (`OP_FILEDESC`).
    pub accepts_comments: bool,
}

impl HelloInfo {
    /// Our hello. `crypt` should be [`crypt_flags`] bits.
    #[must_use]
    pub fn ours(
        user_hash: UserHash,
        client_id: ClientId,
        port: u16,
        nickname: &str,
        server: SocketAddrV4,
        crypt: u8,
    ) -> Self {
        Self {
            user_hash,
            client_id,
            port,
            nickname: Some(nickname.to_owned()),
            server,
            crypt,
            large_files: true,
            accepts_comments: true,
        }
    }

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
            .map(|s| s.chars().take(64).collect());
        let misc1 = tags
            .iter()
            .find(|t| t.is(hello_tag::MISC_OPTIONS1))
            .and_then(Tag::as_u64)
            .unwrap_or(0);
        let misc2 = tags
            .iter()
            .find(|t| t.is(hello_tag::MISC_OPTIONS2))
            .and_then(Tag::as_u64)
            .unwrap_or(0);
        let crypt = u8::try_from((misc2 >> 7) & 0x07).unwrap_or(0);
        let large_files = (misc2 >> 4) & 1 == 1;
        let ip = p.read_u32("peer server ip").unwrap_or(0);
        let sport = p.read_u16("peer server port").unwrap_or(0);
        Ok(Self {
            user_hash,
            client_id,
            port,
            nickname,
            server: SocketAddrV4::new(ip.to_le_bytes().into(), sport),
            crypt,
            large_files,
            accepts_comments: (misc1 >> 4) & 0x0F >= 1,
        })
    }

    fn encode_body(&self, b: &mut BytesMut) {
        b.put_slice(&self.user_hash.0);
        b.put_u32_le(self.client_id.0);
        b.put_u16_le(self.port);

        // Misc options 1: unicode(28)=1, accept comments version(4..7)=1,
        // "no view shared files"(2) = 1, everything else we do not offer = 0.
        let comments = u32::from(self.accepts_comments);
        let misc1: u32 = (1 << 28) | (comments << 4) | (1 << 2);
        // Misc options 2: large files(4) and the crypt bits(7..9).
        let misc2: u32 = (1 << 4) | (u32::from(self.crypt & 0x07) << 7);
        tag::encode_list(
            &[
                Tag::id(
                    ct::NAME,
                    TagValue::Str(self.nickname.clone().unwrap_or_default()),
                ),
                Tag::id(ct::VERSION, TagValue::U32(EDONKEY_VERSION)),
                Tag::id(hello_tag::UDP_PORTS, TagValue::U32(0)),
                Tag::id(ct::EMULE_VERSION, TagValue::U32(EMULE_VERSION)),
                Tag::id(hello_tag::MISC_OPTIONS1, TagValue::U32(misc1)),
                Tag::id(hello_tag::MISC_OPTIONS2, TagValue::U32(misc2)),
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

// ---------------------------------------------------------------------------
// Requests we send
// ---------------------------------------------------------------------------

fn hash_only(opcode: u8, hash: &FileHash) -> RawPacket {
    RawPacket::edonkey(opcode, Bytes::copy_from_slice(&hash.0))
}

/// `REQUESTFILENAME` (plain form: hash only, no part status).
#[must_use]
pub fn request_filename(hash: &FileHash) -> RawPacket {
    hash_only(op::REQUEST_FILENAME, hash)
}

/// `SETREQFILEID`.
#[must_use]
pub fn set_req_file_id(hash: &FileHash) -> RawPacket {
    hash_only(op::SET_REQ_FILE_ID, hash)
}

/// `HASHSETREQUEST`.
#[must_use]
pub fn hashset_request(hash: &FileHash) -> RawPacket {
    hash_only(op::HASHSET_REQUEST, hash)
}

/// `STARTUPLOADREQ`.
#[must_use]
pub fn start_upload_req(hash: &FileHash) -> RawPacket {
    hash_only(op::START_UPLOAD_REQ, hash)
}

/// `CANCELTRANSFER`.
#[must_use]
pub fn cancel_transfer() -> RawPacket {
    RawPacket::edonkey(op::CANCEL_TRANSFER, Bytes::new())
}

/// `ASKSHAREDDENIEDANS`.
#[must_use]
pub fn ask_shared_denied() -> RawPacket {
    RawPacket::edonkey(op::ASK_SHARED_DENIED, Bytes::new())
}

/// `FILEREQANSNOFIL`: we do not serve that file.
#[must_use]
pub fn file_not_found(hash: &FileHash) -> RawPacket {
    hash_only(op::FILE_REQ_ANS_NO_FIL, hash)
}

/// `REQUESTPARTS`. Ranges are `[start, end)`; at most three, padded with
/// zero ranges. Uses 64-bit offsets when any offset needs them.
///
/// # Panics
///
/// Never in practice; debug-asserts that at most three ranges are given.
#[must_use]
pub fn request_parts(hash: &FileHash, ranges: &[(u64, u64)]) -> RawPacket {
    debug_assert!(ranges.len() <= BLOCKS_PER_REQUEST);
    let large = ranges.iter().any(|&(_, e)| e > u64::from(u32::MAX));
    let mut starts = [0u64; BLOCKS_PER_REQUEST];
    let mut ends = [0u64; BLOCKS_PER_REQUEST];
    for (i, &(s, e)) in ranges.iter().take(BLOCKS_PER_REQUEST).enumerate() {
        starts[i] = s;
        ends[i] = e;
    }
    let mut b = BytesMut::with_capacity(16 + 6 * 8);
    b.put_slice(&hash.0);
    for v in starts.iter().chain(ends.iter()) {
        if large {
            b.put_u64_le(*v);
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "checked: all offsets fit in u32"
            )]
            b.put_u32_le(*v as u32);
        }
    }
    if large {
        RawPacket {
            protocol: Protocol::Emule,
            opcode: op::REQUEST_PARTS_I64,
            payload: b.freeze(),
        }
    } else {
        RawPacket::edonkey(op::REQUEST_PARTS, b.freeze())
    }
}

// ---------------------------------------------------------------------------
// Answers we send when serving a file
// ---------------------------------------------------------------------------

/// `REQFILENAMEANSWER`: the name we share the file under.
#[must_use]
pub fn filename_answer(hash: &FileHash, name: &str) -> RawPacket {
    let mut b = BytesMut::with_capacity(18 + name.len());
    b.put_slice(&hash.0);
    b.put_str16(name);
    RawPacket::edonkey(op::REQ_FILENAME_ANSWER, b.freeze())
}

/// `FILESTATUS` for a complete file (part count 0 means "all of it").
#[must_use]
pub fn file_status_complete(hash: &FileHash) -> RawPacket {
    let mut b = BytesMut::with_capacity(18);
    b.put_slice(&hash.0);
    b.put_u16_le(0);
    RawPacket::edonkey(op::FILE_STATUS, b.freeze())
}

/// `HASHSETANSWER`: the part hashes (empty for single-part files).
#[must_use]
pub fn hashset_answer(hash: &FileHash, parts: &[FileHash]) -> RawPacket {
    let count = u16::try_from(parts.len()).unwrap_or(0);
    let mut b = BytesMut::with_capacity(18 + 16 * usize::from(count));
    b.put_slice(&hash.0);
    b.put_u16_le(count);
    for p in parts.iter().take(usize::from(count)) {
        b.put_slice(&p.0);
    }
    RawPacket::edonkey(op::HASHSET_ANSWER, b.freeze())
}

/// `ACCEPTUPLOADREQ`: the peer has an upload slot.
#[must_use]
pub fn accept_upload() -> RawPacket {
    RawPacket::edonkey(op::ACCEPT_UPLOAD_REQ, Bytes::new())
}

/// `QUEUERANKING` (eMule): the peer's position in our queue, 1-based.
#[must_use]
pub fn queue_ranking(rank: u16) -> RawPacket {
    let mut b = BytesMut::with_capacity(12);
    b.put_u16_le(rank);
    b.put_slice(&[0; 10]);
    RawPacket {
        protocol: Protocol::Emule,
        opcode: op::QUEUE_RANKING,
        payload: b.freeze(),
    }
}

/// `FILEDESC` (eMule): our rating (0–5) and comment of the file the peer
/// asked for.
#[must_use]
pub fn file_desc(rating: u8, comment: &str) -> RawPacket {
    let comment = clean_comment(comment);
    let mut b = BytesMut::with_capacity(5 + comment.len());
    b.put_u8(rating.min(MAX_RATING));
    b.put_u32_le(u32::try_from(comment.len()).unwrap_or(0));
    b.put_slice(comment.as_bytes());
    RawPacket {
        protocol: Protocol::Emule,
        opcode: op::FILE_DESC,
        payload: b.freeze(),
    }
}

/// `OUTOFPARTREQS`: the slot is over; the peer goes back to the queue.
#[must_use]
pub fn out_of_part_reqs() -> RawPacket {
    RawPacket::edonkey(op::OUT_OF_PART_REQS, Bytes::new())
}

/// `SENDINGPART` with the bytes at `start`; the 64-bit form when the end
/// does not fit in 32 bits.
#[must_use]
pub fn sending_part(hash: &FileHash, start: u64, data: &[u8]) -> RawPacket {
    let end = start + data.len() as u64;
    let large = end > u64::from(u32::MAX);
    let mut b = BytesMut::with_capacity(16 + 16 + data.len());
    b.put_slice(&hash.0);
    if large {
        b.put_u64_le(start);
        b.put_u64_le(end);
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "checked: the end fits in u32"
        )]
        {
            b.put_u32_le(start as u32);
            b.put_u32_le(end as u32);
        }
    }
    b.put_slice(data);
    if large {
        RawPacket {
            protocol: Protocol::Emule,
            opcode: op::SENDING_PART_I64,
            payload: b.freeze(),
        }
    } else {
        RawPacket::edonkey(op::SENDING_PART, b.freeze())
    }
}

// ---------------------------------------------------------------------------
// Messages we receive
// ---------------------------------------------------------------------------

/// A data block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataBlock {
    /// File hash.
    pub hash: FileHash,
    /// First byte offset.
    pub start: u64,
    /// One past the last byte.
    pub end: u64,
    /// The bytes; `end - start` long.
    pub data: Bytes,
}

/// Messages a peer sends us.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PeerMessage {
    /// Incoming hello.
    Hello(HelloInfo),
    /// Answer to our hello.
    HelloAnswer(HelloInfo),
    /// File name.
    FileName {
        /// File hash.
        hash: FileHash,
        /// Name as the peer has it (untrusted; never used for paths).
        name: String,
    },
    /// Peer does not have the file.
    NoFile(FileHash),
    /// Which parts the peer has; `None` means the complete file.
    FileStatus {
        /// File hash.
        hash: FileHash,
        /// One flag per eD2k part.
        parts: Option<Vec<bool>>,
    },
    /// Part hashes.
    HashSet {
        /// File hash.
        hash: FileHash,
        /// Hashes.
        parts: Vec<FileHash>,
    },
    /// Upload slot granted.
    AcceptUpload,
    /// Position in the peer's queue.
    QueueRank(u32),
    /// A data block.
    Data(DataBlock),
    /// Peer stops serving requests.
    OutOfParts,
    /// Peer cancels the transfer.
    Cancel,
    /// Peer wants our shared file list.
    AskSharedFiles,
    /// Peer asks for the name of a file (`REQUESTFILENAME`).
    FileNameRequest(FileHash),
    /// Peer selects a file and asks which parts we have (`SETREQFILEID`).
    SetFileId(FileHash),
    /// Peer asks for a file's part hashes.
    HashSetRequest(FileHash),
    /// Peer asks for an upload slot (hash all zeros when not given).
    UploadRequest(FileHash),
    /// Peer asks for data: up to three `[start, end)` ranges.
    PartsRequest {
        /// File hash.
        hash: FileHash,
        /// Non-empty ranges, as sent.
        ranges: Vec<(u64, u64)>,
    },
    /// Peer is done downloading a file from us.
    EndOfDownload,
    /// The source's rating and comment of the file we asked for
    /// (untrusted text, already cleaned).
    FileDesc {
        /// 0 not rated, 1 fake … 5 excellent.
        rating: u8,
        /// Comment.
        comment: String,
    },
    /// Anything else.
    Other {
        /// Protocol byte.
        protocol: Protocol,
        /// Opcode.
        opcode: u8,
    },
}

/// eD2k part count used by `FILESTATUS` for a file size.
#[must_use]
pub fn ed2k_part_count(size: u64) -> u64 {
    size / PART_SIZE + 1
}

/// Number of part hashes in a hashset (0 for single-part files).
#[must_use]
pub fn hashset_len(size: u64) -> u64 {
    match size / PART_SIZE {
        0 => 0,
        n => n + 1,
    }
}

impl PeerMessage {
    /// Interprets a peer packet.
    ///
    /// # Errors
    ///
    /// Returns an error when a known message is malformed or larger than
    /// allowed.
    pub fn from_packet(pkt: &RawPacket) -> Result<Self> {
        let mut p = &pkt.payload[..];
        let msg = match (pkt.protocol, pkt.opcode) {
            (Protocol::Edonkey, op::HELLO) => Self::Hello(HelloInfo::decode_hello(p)?),
            (Protocol::Edonkey, op::HELLO_ANSWER) => {
                Self::HelloAnswer(HelloInfo::decode_answer(p)?)
            }
            (Protocol::Edonkey, op::REQ_FILENAME_ANSWER) => {
                let hash = FileHash(p.read_array16("file hash")?);
                let name = p.read_str16("file name")?;
                Self::FileName { hash, name }
            }
            (Protocol::Edonkey, op::FILE_REQ_ANS_NO_FIL) => {
                Self::NoFile(FileHash(p.read_array16("file hash")?))
            }
            (Protocol::Edonkey, op::FILE_STATUS) => {
                let hash = FileHash(p.read_array16("file hash")?);
                let count = p.read_u16("part count")?;
                let parts = if count == 0 {
                    None
                } else {
                    let bytes = p.read_bytes(usize::from(count).div_ceil(8), "part bitmap")?;
                    Some(
                        (0..usize::from(count))
                            .map(|i| (bytes[i / 8] >> (i % 8)) & 1 == 1)
                            .collect(),
                    )
                };
                Self::FileStatus { hash, parts }
            }
            (Protocol::Edonkey, op::HASHSET_ANSWER) => {
                let hash = FileHash(p.read_array16("file hash")?);
                let count = p.read_u16("hash count")?;
                let mut parts = Vec::with_capacity(usize::from(count));
                for _ in 0..count {
                    parts.push(FileHash(p.read_array16("part hash")?));
                }
                Self::HashSet { hash, parts }
            }
            (Protocol::Edonkey, op::ACCEPT_UPLOAD_REQ) => Self::AcceptUpload,
            (Protocol::Edonkey, op::QUEUE_RANK) => Self::QueueRank(p.read_u32("queue rank")?),
            (Protocol::Emule, op::QUEUE_RANKING) => {
                Self::QueueRank(u32::from(p.read_u16("queue rank")?))
            }
            (Protocol::Edonkey, op::SENDING_PART) => Self::Data(decode_block(&pkt.payload, false)?),
            (Protocol::Emule, op::SENDING_PART_I64) => {
                Self::Data(decode_block(&pkt.payload, true)?)
            }
            (Protocol::Edonkey, op::OUT_OF_PART_REQS) => Self::OutOfParts,
            (Protocol::Edonkey, op::CANCEL_TRANSFER) => Self::Cancel,
            (Protocol::Edonkey, op::ASK_SHARED_FILES) => Self::AskSharedFiles,
            (Protocol::Edonkey, op::REQUEST_FILENAME) => {
                // Extended requests may append part status; we ignore it.
                Self::FileNameRequest(FileHash(p.read_array16("file hash")?))
            }
            (Protocol::Edonkey, op::SET_REQ_FILE_ID) => {
                Self::SetFileId(FileHash(p.read_array16("file hash")?))
            }
            (Protocol::Edonkey, op::HASHSET_REQUEST) => {
                Self::HashSetRequest(FileHash(p.read_array16("file hash")?))
            }
            (Protocol::Edonkey, op::END_OF_DOWNLOAD) => Self::EndOfDownload,
            (Protocol::Emule, op::FILE_DESC) => {
                let rating = p.read_u8("comment rating")?;
                let len = usize::try_from(p.read_u32("comment length")?).unwrap_or(usize::MAX);
                // eMule reads it safely when shorter than announced.
                let text = &p[..len.min(p.len()).min(4096)];
                Self::FileDesc {
                    rating: if rating > MAX_RATING { 0 } else { rating },
                    comment: clean_comment(&String::from_utf8_lossy(text)),
                }
            }
            (Protocol::Edonkey, op::START_UPLOAD_REQ) => {
                // Hash is optional in old clients.
                let hash = p
                    .read_array16("file hash")
                    .map(FileHash)
                    .unwrap_or_default();
                Self::UploadRequest(hash)
            }
            (Protocol::Edonkey, op::REQUEST_PARTS) => decode_parts_request(p, false)?,
            (Protocol::Emule, op::REQUEST_PARTS_I64) => decode_parts_request(p, true)?,
            (protocol, opcode) => Self::Other { protocol, opcode },
        };
        Ok(msg)
    }
}

fn decode_parts_request(mut p: &[u8], large: bool) -> Result<PeerMessage> {
    let hash = FileHash(p.read_array16("file hash")?);
    let mut offsets = [0u64; 2 * BLOCKS_PER_REQUEST];
    for o in &mut offsets {
        *o = if large {
            p.read_u64("part offset")?
        } else {
            u64::from(p.read_u32("part offset")?)
        };
    }
    let (starts, ends) = offsets.split_at(BLOCKS_PER_REQUEST);
    let mut ranges = Vec::with_capacity(BLOCKS_PER_REQUEST);
    for (&s, &e) in starts.iter().zip(ends) {
        match e.cmp(&s) {
            std::cmp::Ordering::Greater => ranges.push((s, e)),
            std::cmp::Ordering::Equal => {}
            std::cmp::Ordering::Less => {
                return Err(Error::invalid("part request", "end before start"));
            }
        }
    }
    Ok(PeerMessage::PartsRequest { hash, ranges })
}

fn decode_block(payload: &Bytes, large: bool) -> Result<DataBlock> {
    let mut p = &payload[..];
    let hash = FileHash(p.read_array16("file hash")?);
    let (start, end) = if large {
        (p.read_u64("block start")?, p.read_u64("block end")?)
    } else {
        (
            u64::from(p.read_u32("block start")?),
            u64::from(p.read_u32("block end")?),
        )
    };
    let header = payload.len() - p.remaining();
    let len = end
        .checked_sub(start)
        .ok_or_else(|| Error::invalid("data block", "end before start"))?;
    if len == 0 || len != p.remaining() as u64 {
        return Err(Error::invalid(
            "data block",
            "length does not match the declared range",
        ));
    }
    Ok(DataBlock {
        hash,
        start,
        end,
        data: payload.slice(header..),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(crypt: u8) -> HelloInfo {
        HelloInfo {
            user_hash: UserHash([5; 16]),
            client_id: ClientId(0x0403_0201),
            port: 4662,
            nickname: Some("peer".into()),
            server: "1.2.3.4:4661".parse().unwrap(),
            crypt,
            large_files: true,
            accepts_comments: true,
        }
    }

    #[test]
    fn comments_round_trip_and_are_cleaned() {
        let pkt = file_desc(
            1,
            "  ¡Es un fake!\n\tno lo bajes, es un virus de verdad, cuidado con él, de verdad  ",
        );
        let PeerMessage::FileDesc { rating, comment } = PeerMessage::from_packet(&pkt).unwrap()
        else {
            panic!("not a comment")
        };
        assert_eq!(rating, 1);
        assert!(!comment.contains('\n') && comment.chars().count() <= MAX_COMMENT_CHARS);
        assert!(comment.starts_with("¡Es un fake!"));
        // Out-of-range rating and a length longer than the payload.
        let mut b = BytesMut::new();
        b.put_u8(9);
        b.put_u32_le(1000);
        b.put_slice(b"hola");
        let pkt = RawPacket {
            protocol: Protocol::Emule,
            opcode: op::FILE_DESC,
            payload: b.freeze(),
        };
        assert_eq!(
            PeerMessage::from_packet(&pkt).unwrap(),
            PeerMessage::FileDesc {
                rating: 0,
                comment: "hola".into()
            }
        );
        let mut i = info(0);
        i.accepts_comments = false;
        assert!(
            !HelloInfo::decode_hello(&i.to_hello().payload)
                .unwrap()
                .accepts_comments
        );
    }

    #[test]
    fn hello_round_trip_keeps_crypt_bits() {
        let i = info(crypt_flags::SUPPORTED | crypt_flags::REQUESTED | crypt_flags::REQUIRED);
        assert_eq!(HelloInfo::decode_hello(&i.to_hello().payload).unwrap(), i);
        assert_eq!(HelloInfo::decode_answer(&i.to_answer().payload).unwrap(), i);
    }

    #[test]
    fn request_parts_layout() {
        let h = FileHash([1; 16]);
        let pkt = request_parts(&h, &[(0, 100), (100, 200)]);
        assert_eq!(pkt.opcode, op::REQUEST_PARTS);
        assert_eq!(pkt.payload.len(), 16 + 24);
        let mut p = &pkt.payload[16..];
        let v: Vec<u32> = (0..6).map(|_| p.read_u32("x").unwrap()).collect();
        assert_eq!(v, [0, 100, 0, 100, 200, 0]);

        let big = request_parts(&h, &[(5 << 30, (5 << 30) + 10)]);
        assert_eq!(big.protocol, Protocol::Emule);
        assert_eq!(big.opcode, op::REQUEST_PARTS_I64);
        assert_eq!(big.payload.len(), 16 + 48);
    }

    #[test]
    fn decodes_data_block_and_rejects_lies() {
        let mut b = BytesMut::new();
        b.put_slice(&[2; 16]);
        b.put_u32_le(10);
        b.put_u32_le(14);
        b.put_slice(b"abcd");
        let pkt = RawPacket::edonkey(op::SENDING_PART, b.clone().freeze());
        let PeerMessage::Data(d) = PeerMessage::from_packet(&pkt).unwrap() else {
            panic!("wrong variant")
        };
        assert_eq!((d.start, d.end, &d.data[..]), (10, 14, &b"abcd"[..]));

        // Declared range longer than the payload.
        let mut bad = BytesMut::new();
        bad.put_slice(&[2; 16]);
        bad.put_u32_le(10);
        bad.put_u32_le(99);
        bad.put_slice(b"abcd");
        assert!(
            PeerMessage::from_packet(&RawPacket::edonkey(op::SENDING_PART, bad.freeze())).is_err()
        );

        // End before start.
        let mut bad = BytesMut::new();
        bad.put_slice(&[2; 16]);
        bad.put_u32_le(14);
        bad.put_u32_le(10);
        assert!(
            PeerMessage::from_packet(&RawPacket::edonkey(op::SENDING_PART, bad.freeze())).is_err()
        );
    }

    #[test]
    fn file_status_bitmap() {
        let mut b = BytesMut::new();
        b.put_slice(&[3; 16]);
        b.put_u16_le(10);
        b.put_slice(&[0b0000_0101, 0b0000_0010]);
        let pkt = RawPacket::edonkey(op::FILE_STATUS, b.freeze());
        let PeerMessage::FileStatus {
            parts: Some(parts), ..
        } = PeerMessage::from_packet(&pkt).unwrap()
        else {
            panic!("wrong variant")
        };
        assert_eq!(
            parts,
            [
                true, false, true, false, false, false, false, false, false, true
            ]
        );
    }

    #[test]
    fn parts_request_round_trip() {
        let h = FileHash([4; 16]);
        let pkt = request_parts(&h, &[(0, 100), (200, 300)]);
        assert_eq!(
            PeerMessage::from_packet(&pkt).unwrap(),
            PeerMessage::PartsRequest {
                hash: h,
                ranges: vec![(0, 100), (200, 300)]
            }
        );
        let big = request_parts(&h, &[(5 << 30, (5 << 30) + 10)]);
        assert_eq!(
            PeerMessage::from_packet(&big).unwrap(),
            PeerMessage::PartsRequest {
                hash: h,
                ranges: vec![(5 << 30, (5 << 30) + 10)]
            }
        );
        // A range that ends before it starts is a protocol error.
        let mut b = BytesMut::new();
        b.put_slice(&h.0);
        for v in [50u32, 0, 0, 10, 0, 0] {
            b.put_u32_le(v);
        }
        assert!(
            PeerMessage::from_packet(&RawPacket::edonkey(op::REQUEST_PARTS, b.freeze())).is_err()
        );
    }

    #[test]
    fn upload_answers_decode_as_the_downloader_expects() {
        let h = FileHash([6; 16]);
        assert_eq!(
            PeerMessage::from_packet(&filename_answer(&h, "ñandú.epub")).unwrap(),
            PeerMessage::FileName {
                hash: h,
                name: "ñandú.epub".into()
            }
        );
        assert_eq!(
            PeerMessage::from_packet(&file_status_complete(&h)).unwrap(),
            PeerMessage::FileStatus {
                hash: h,
                parts: None
            }
        );
        let parts = vec![FileHash([1; 16]), FileHash([2; 16])];
        assert_eq!(
            PeerMessage::from_packet(&hashset_answer(&h, &parts)).unwrap(),
            PeerMessage::HashSet {
                hash: h,
                parts: parts.clone()
            }
        );
        assert_eq!(
            PeerMessage::from_packet(&accept_upload()).unwrap(),
            PeerMessage::AcceptUpload
        );
        assert_eq!(
            PeerMessage::from_packet(&queue_ranking(7)).unwrap(),
            PeerMessage::QueueRank(7)
        );
        let PeerMessage::Data(d) = PeerMessage::from_packet(&sending_part(&h, 10, b"abc")).unwrap()
        else {
            panic!("not data")
        };
        assert_eq!((d.start, d.end, &d.data[..]), (10, 13, &b"abc"[..]));
        let big = sending_part(&h, u64::from(u32::MAX) - 1, b"abcd");
        assert_eq!(big.opcode, op::SENDING_PART_I64);
        let PeerMessage::Data(d) = PeerMessage::from_packet(&big).unwrap() else {
            panic!("not data")
        };
        assert_eq!(d.end, u64::from(u32::MAX) + 3);
    }

    #[test]
    fn part_counts_match_emule() {
        assert_eq!(ed2k_part_count(1), 1);
        assert_eq!(hashset_len(1), 0);
        assert_eq!(ed2k_part_count(PART_SIZE), 2);
        assert_eq!(hashset_len(PART_SIZE), 2);
        assert_eq!(hashset_len(PART_SIZE + 1), 2);
        assert_eq!(hashset_len(3 * PART_SIZE), 4);
    }
}

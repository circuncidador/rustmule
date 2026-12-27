//! Messages exchanged between a client and an eD2k server over TCP.

use std::net::{Ipv4Addr, SocketAddrV4};

use bytes::{Buf, BufMut, BytesMut};

use crate::codec::RawPacket;
use crate::error::{Error, Result};
use crate::opcodes::{
    EDONKEY_VERSION, EMULE_VERSION, client_server as cs, ct, ft, server_client as sc, server_udp,
    srv_cap,
};
use crate::peer::crypt_flags;
use crate::tag::{self, Tag, TagValue};
use crate::types::{ClientId, FileHash, UserHash};
use crate::wire::{ReadExt, WriteExt};

/// Protocol byte of classic eDonkey packets.
const OP_EDONKEY: u8 = 0xE3;

/// Capabilities we always announce at login.
pub const CLIENT_CAPABILITIES: u32 =
    srv_cap::ZLIB | srv_cap::NEW_TAGS | srv_cap::UNICODE | srv_cap::LARGE_FILES;

/// Login capability bits for a set of [`crypt_flags`].
#[must_use]
pub fn login_capabilities(crypt: u8) -> u32 {
    let mut caps = CLIENT_CAPABILITIES;
    if crypt & crypt_flags::SUPPORTED != 0 {
        caps |= srv_cap::SUPPORT_CRYPT;
    }
    if crypt & crypt_flags::REQUESTED != 0 {
        caps |= srv_cap::REQUEST_CRYPT;
    }
    if crypt & crypt_flags::REQUIRED != 0 {
        caps |= srv_cap::REQUIRE_CRYPT;
    }
    caps
}

/// File categories understood by eD2k servers' search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum FileType {
    /// Music and other audio.
    Audio,
    /// Video.
    Video,
    /// Pictures.
    Image,
    /// Programs.
    Program,
    /// Documents.
    Document,
    /// Archives.
    Archive,
    /// CD/DVD images.
    CdImage,
}

impl FileType {
    /// Guesses the category from a file name's extension, like eMule does
    /// when it publishes a file.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        Some(match ext.as_str() {
            "mp3" | "ogg" | "oga" | "flac" | "wav" | "m4a" | "aac" | "wma" | "opus" | "ape"
            | "mka" | "mid" | "midi" => Self::Audio,
            "avi" | "mkv" | "mp4" | "m4v" | "mpg" | "mpeg" | "mov" | "wmv" | "webm" | "ogm"
            | "ogv" | "divx" | "xvid" | "flv" | "vob" | "ts" | "3gp" | "rm" | "rmvb" => Self::Video,
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "svg" | "psd" => {
                Self::Image
            }
            "exe" | "msi" | "apk" | "deb" | "rpm" | "dmg" | "appimage" | "bin" => Self::Program,
            "pdf" | "epub" | "mobi" | "azw3" | "doc" | "docx" | "odt" | "rtf" | "txt" | "djvu"
            | "cbr" | "cbz" | "chm" | "xls" | "xlsx" | "ppt" | "pptx" => Self::Document,
            "zip" | "rar" | "7z" | "gz" | "bz2" | "xz" | "tar" | "tgz" => Self::Archive,
            "iso" | "img" | "nrg" | "mdf" | "cue" | "ccd" => Self::CdImage,
            _ => return None,
        })
    }

    /// The string servers expect in a search.
    #[must_use]
    pub const fn as_ed2k(self) -> &'static str {
        match self {
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::Image => "Image",
            Self::Program => "Pro",
            Self::Document => "Doc",
            Self::Archive => "Arc",
            Self::CdImage => "Iso",
        }
    }
}

/// A search sent to a server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// Keywords.
    pub text: String,
    /// Restrict to one file category.
    pub file_type: Option<FileType>,
    /// Minimum size in bytes.
    pub min_size: Option<u64>,
    /// Maximum size in bytes.
    pub max_size: Option<u64>,
    /// File extension without the dot.
    pub extension: Option<String>,
}

/// A file we publish to the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferedFile {
    /// eD2k hash.
    pub hash: FileHash,
    /// File name.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// Our rating of it, 1–5 (0 = not rated), sent like eMule does.
    pub rating: u8,
}

/// Messages a client sends to a server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClientToServer {
    /// Log in.
    Login {
        /// Our identity.
        user_hash: UserHash,
        /// TCP port peers should connect to.
        port: u16,
        /// Nickname shown to others.
        nickname: String,
        /// Crypt-layer bits ([`crypt_flags`]).
        crypt: u8,
    },
    /// Ask for the server's list of servers.
    GetServerList,
    /// Publish shared files.
    OfferFiles {
        /// Our client ID (used as the source address).
        client_id: ClientId,
        /// Our TCP port.
        port: u16,
        /// The files.
        files: Vec<OfferedFile>,
    },
    /// Run a search.
    Search(SearchQuery),
    /// Next page of results for the last search.
    QueryMoreResults,
    /// Ask for sources of a file.
    GetSources {
        /// File hash.
        hash: FileHash,
        /// File size.
        size: u64,
        /// Ask for crypt options and user hashes too (`GETSOURCES_OBFU`),
        /// which a client that requires obfuscation needs to reach sources.
        obfuscated: bool,
    },
    /// Ask a LowID client (by its ID) to connect to us.
    CallbackRequest(ClientId),
}

/// A single search result.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    /// File hash.
    pub hash: FileHash,
    /// Client ID of one source (often zero).
    pub client_id: ClientId,
    /// Port of that source.
    pub port: u16,
    /// File name.
    pub name: Option<String>,
    /// Size in bytes.
    pub size: Option<u64>,
    /// eD2k file type string.
    pub file_type: Option<String>,
    /// Number of sources the server knows.
    pub sources: Option<u32>,
    /// Number of complete sources.
    pub complete_sources: Option<u32>,
    /// Media artist, if tagged.
    pub artist: Option<String>,
    /// Media length in seconds, if tagged.
    pub length_secs: Option<u32>,
    /// Bitrate, if tagged.
    pub bitrate: Option<u32>,
    /// Codec, if tagged.
    pub codec: Option<String>,
    /// Media album, if tagged.
    pub album: Option<String>,
    /// Media title, if tagged.
    pub title: Option<String>,
    /// Users' rating, 1 (fake) to 5 (excellent), if any.
    pub rating: Option<u8>,
    /// File format (extension) as the publisher tagged it.
    pub format: Option<String>,
}

/// A peer that has (part of) a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Source {
    /// Client ID: its IP for a HighID, a server-local number for a LowID.
    pub client_id: ClientId,
    /// TCP port.
    pub port: u16,
    /// Crypt-layer bits ([`crypt_flags`]); 0 when the server did not say.
    pub crypt: u8,
    /// The source's user hash, needed to open an obfuscated connection.
    pub user_hash: Option<UserHash>,
}

/// Messages a server sends to a client.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ServerToClient {
    /// Free-text message.
    ServerMessage(String),
    /// Login accepted.
    IdChange {
        /// Our client ID.
        client_id: ClientId,
        /// Server TCP capability flags, when sent.
        tcp_flags: Option<u32>,
        /// Port for obfuscated connections, when sent.
        obfuscation_port: Option<u16>,
    },
    /// User and file counts.
    ServerStatus {
        /// Users online.
        users: u32,
        /// Files indexed.
        files: u32,
    },
    /// Server's own description.
    ServerIdent {
        /// Server hash.
        hash: [u8; 16],
        /// Server address.
        addr: SocketAddrV4,
        /// Name.
        name: Option<String>,
        /// Description.
        description: Option<String>,
    },
    /// Other servers.
    ServerList(Vec<SocketAddrV4>),
    /// Search results.
    SearchResults {
        /// The results.
        results: Vec<SearchResult>,
        /// True when more can be fetched with [`ClientToServer::QueryMoreResults`].
        more_available: bool,
    },
    /// Sources for a file.
    FoundSources {
        /// File hash.
        hash: FileHash,
        /// Sources.
        sources: Vec<Source>,
    },
    /// A LowID client asks us to connect to it.
    CallbackRequested(SocketAddrV4),
    /// Server rejected the last command.
    Reject,
    /// Something we do not interpret yet.
    Unknown {
        /// Opcode.
        opcode: u8,
        /// Payload length.
        len: usize,
    },
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

impl ClientToServer {
    /// Serialises the message into a packet.
    #[must_use]
    pub fn to_packet(&self) -> RawPacket {
        let mut b = BytesMut::new();
        let opcode = match self {
            Self::Login {
                user_hash,
                port,
                nickname,
                crypt,
            } => {
                b.put_slice(&user_hash.0);
                b.put_u32_le(0); // client id: assigned by the server
                b.put_u16_le(*port);
                tag::encode_list(
                    &[
                        Tag::id(ct::NAME, TagValue::Str(nickname.clone())),
                        Tag::id(ct::VERSION, TagValue::U32(EDONKEY_VERSION)),
                        Tag::id(ct::SERVER_FLAGS, TagValue::U32(login_capabilities(*crypt))),
                        Tag::id(ct::EMULE_VERSION, TagValue::U32(EMULE_VERSION)),
                    ],
                    &mut b,
                );
                cs::LOGIN_REQUEST
            }
            Self::GetServerList => cs::GET_SERVER_LIST,
            Self::OfferFiles {
                client_id,
                port,
                files,
            } => {
                b.put_u32_le(u32::try_from(files.len()).unwrap_or(u32::MAX));
                for f in files {
                    b.put_slice(&f.hash.0);
                    b.put_u32_le(client_id.0);
                    b.put_u16_le(*port);
                    let mut tags = vec![Tag::id(ft::FILENAME, TagValue::Str(f.name.clone()))];
                    push_size_tags(&mut tags, f.size);
                    if (1..=5).contains(&f.rating) {
                        tags.push(Tag::id(ft::FILERATING, TagValue::U8(f.rating)));
                    }
                    tag::encode_list(&tags, &mut b);
                }
                cs::OFFER_FILES
            }
            Self::Search(q) => {
                encode_search(q, &mut b);
                cs::SEARCH_REQUEST
            }
            Self::QueryMoreResults => cs::QUERY_MORE_RESULTS,
            Self::GetSources {
                hash,
                size,
                obfuscated,
            } => {
                b.put_slice(&hash.0);
                match u32::try_from(*size) {
                    Ok(small) => b.put_u32_le(small),
                    Err(_) => {
                        b.put_u32_le(0);
                        b.put_u64_le(*size);
                    }
                }
                if *obfuscated {
                    cs::GET_SOURCES_OBFU
                } else {
                    cs::GET_SOURCES
                }
            }
            Self::CallbackRequest(id) => {
                b.put_u32_le(id.0);
                cs::CALLBACK_REQUEST
            }
        };
        RawPacket::edonkey(opcode, b.freeze())
    }
}

fn push_size_tags(tags: &mut Vec<Tag>, size: u64) {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "split into low and high halves"
    )]
    let low = size as u32;
    let high = (size >> 32) as u32;
    tags.push(Tag::id(ft::FILESIZE, TagValue::U32(low)));
    if high != 0 {
        tags.push(Tag::id(ft::FILESIZE_HI, TagValue::U32(high)));
    }
}

// Search expressions are prefix trees: an AND node (0x00 0x00) is followed by
// its two operands.
const SEARCH_AND: [u8; 2] = [0x00, 0x00];
const SEARCH_KEYWORD: u8 = 0x01;
const SEARCH_META_STR: u8 = 0x02;
const SEARCH_META_U32: u8 = 0x03;
const SEARCH_META_U64: u8 = 0x08;
const CMP_GREATER_EQUAL: u8 = 0x03;
const CMP_LESS_EQUAL: u8 = 0x04;

/// Splits search text into keywords the way eMule does: words separated by
/// whitespace, all required, with `"quoted phrases"` kept together.
///
/// Servers index single words. Sending `ubuntu linux` as one keyword makes
/// many of them look for that exact string and find nothing.
#[must_use]
pub fn search_keywords(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, chunk) in text.split('"').enumerate() {
        if i % 2 == 1 {
            let phrase = chunk.split_whitespace().collect::<Vec<_>>().join(" ");
            if !phrase.is_empty() {
                out.push(phrase);
            }
        } else {
            out.extend(chunk.split_whitespace().map(str::to_owned));
        }
    }
    out
}

/// The search expression alone (no opcode), as Kad keyword searches carry it.
#[must_use]
pub fn search_terms(q: &SearchQuery) -> Vec<u8> {
    let mut b = BytesMut::new();
    encode_search(q, &mut b);
    b.to_vec()
}

fn encode_search(q: &SearchQuery, out: &mut BytesMut) {
    let mut terms: Vec<BytesMut> = Vec::new();

    let mut keywords = search_keywords(&q.text);
    if keywords.is_empty() {
        keywords.push(q.text.trim().to_owned());
    }
    for word in keywords {
        let mut t = BytesMut::new();
        t.put_u8(SEARCH_KEYWORD);
        t.put_str16(&word);
        terms.push(t);
    }

    if let Some(ty) = q.file_type {
        terms.push(meta_str(ty.as_ed2k(), ft::FILETYPE));
    }
    if let Some(ext) = q
        .extension
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        terms.push(meta_str(ext.trim_start_matches('.'), ft::FILEFORMAT));
    }
    if let Some(min) = q.min_size {
        terms.push(meta_num(min, CMP_GREATER_EQUAL, ft::FILESIZE));
    }
    if let Some(max) = q.max_size {
        terms.push(meta_num(max, CMP_LESS_EQUAL, ft::FILESIZE));
    }

    let last = terms.len() - 1;
    for (i, term) in terms.iter().enumerate() {
        if i < last {
            out.put_slice(&SEARCH_AND);
        }
        out.put_slice(term);
    }
}

fn meta_str(value: &str, tag_id: u8) -> BytesMut {
    let mut t = BytesMut::new();
    t.put_u8(SEARCH_META_STR);
    t.put_str16(value);
    t.put_u16_le(1);
    t.put_u8(tag_id);
    t
}

fn meta_num(value: u64, cmp: u8, tag_id: u8) -> BytesMut {
    let mut t = BytesMut::new();
    match u32::try_from(value) {
        Ok(v) => {
            t.put_u8(SEARCH_META_U32);
            t.put_u32_le(v);
        }
        Err(_) => {
            t.put_u8(SEARCH_META_U64);
            t.put_u64_le(value);
        }
    }
    t.put_u8(cmp);
    t.put_u16_le(1);
    t.put_u8(tag_id);
    t
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

impl ServerToClient {
    /// Interprets a packet received from a server.
    ///
    /// # Errors
    ///
    /// Returns an error when a known message is malformed. Unknown opcodes are
    /// not an error; they come back as [`ServerToClient::Unknown`].
    pub fn from_packet(pkt: &RawPacket) -> Result<Self> {
        let mut p = &pkt.payload[..];
        let msg = match pkt.opcode {
            sc::SERVER_MESSAGE => Self::ServerMessage(p.read_str16("server message")?),
            sc::ID_CHANGE => {
                let client_id = ClientId(p.read_u32("client id")?);
                let tcp_flags = (p.remaining() >= 4).then(|| p.get_u32_le());
                // Optional: aux port, reported IP, obfuscation port (all u32).
                let obfuscation_port = (p.remaining() >= 12).then(|| {
                    p.advance(8);
                    p.get_u32_le()
                });
                Self::IdChange {
                    client_id,
                    tcp_flags,
                    obfuscation_port: obfuscation_port
                        .and_then(|v| u16::try_from(v).ok())
                        .filter(|v| *v != 0),
                }
            }
            sc::SERVER_STATUS => Self::ServerStatus {
                users: p.read_u32("users")?,
                files: p.read_u32("files")?,
            },
            sc::SERVER_IDENT => {
                let hash = p.read_array16("server hash")?;
                let addr = read_addr(&mut p)?;
                let tags = tag::decode_list(&mut p).unwrap_or_default();
                let find = |id| {
                    tags.iter()
                        .find(|t| t.is(id))
                        .and_then(|t| t.as_str())
                        .map(str::to_owned)
                };
                Self::ServerIdent {
                    hash,
                    addr,
                    name: find(0x01),
                    description: find(0x0B),
                }
            }
            sc::SERVER_LIST => {
                let n = p.read_u8("server count")?;
                let mut list = Vec::with_capacity(usize::from(n));
                for _ in 0..n {
                    list.push(read_addr(&mut p)?);
                }
                Self::ServerList(list)
            }
            sc::SEARCH_RESULT => {
                let n = p.read_u32("result count")?;
                // A result is at least 26 bytes; cap the pre-allocation.
                let cap = (n as usize).min(p.remaining() / 26);
                let mut results = Vec::with_capacity(cap);
                for _ in 0..n {
                    results.push(decode_result(&mut p)?);
                }
                let more_available = p.remaining() >= 1 && p.get_u8() != 0;
                Self::SearchResults {
                    results,
                    more_available,
                }
            }
            sc::FOUND_SOURCES | sc::FOUND_SOURCES_OBFU => {
                let obfuscated = pkt.opcode == sc::FOUND_SOURCES_OBFU;
                let hash = FileHash(p.read_array16("file hash")?);
                let n = p.read_u8("source count")?;
                let mut sources = Vec::with_capacity(usize::from(n));
                for _ in 0..n {
                    let client_id = ClientId(p.read_u32("source id")?);
                    let port = p.read_u16("source port")?;
                    let (crypt, user_hash) = if obfuscated {
                        let opts = p.read_u8("crypt options")?;
                        let hash = if opts & crypt_flags::HAS_HASH != 0 {
                            Some(UserHash(p.read_array16("source user hash")?))
                        } else {
                            None
                        };
                        (opts & 0x07, hash)
                    } else {
                        (0, None)
                    };
                    sources.push(Source {
                        client_id,
                        port,
                        crypt,
                        user_hash,
                    });
                }
                Self::FoundSources { hash, sources }
            }
            sc::CALLBACK_REQUESTED => Self::CallbackRequested(read_addr(&mut p)?),
            sc::REJECT => Self::Reject,
            opcode => Self::Unknown {
                opcode,
                len: pkt.payload.len(),
            },
        };
        Ok(msg)
    }
}

fn read_addr(p: &mut &[u8]) -> Result<SocketAddrV4> {
    let ip = p.read_u32("ip")?;
    let port = p.read_u16("port")?;
    Ok(SocketAddrV4::new(Ipv4Addr::from(ip.to_le_bytes()), port))
}

/// Builds a global (UDP) search request for a server with the given UDP
/// flags, as a full datagram (`E3 <opcode> <payload>`), choosing the opcode
/// as eMule does. `None` when the query needs 64-bit sizes the server cannot
/// handle.
#[must_use]
pub fn global_search_request(q: &SearchQuery, udp_flags: u32) -> Option<Vec<u8>> {
    use crate::opcodes::srv_flag;
    let large = srv_flag::UDP_LARGEFILES & udp_flags != 0;
    let needs_64 = [q.min_size, q.max_size]
        .into_iter()
        .flatten()
        .any(|v| u32::try_from(v).is_err());
    if needs_64 && !large {
        return None;
    }
    let mut b = BytesMut::new();
    b.put_u8(OP_EDONKEY);
    if large && udp_flags & srv_flag::UDP_EXT_GETFILES != 0 {
        b.put_u8(server_udp::GLOB_SEARCH_REQ3);
        // One tag: CT_SERVER_UDPSEARCH_FLAGS = SRVCAP_UDP_NEWTAGS_LARGEFILES,
        // in the compact "new" form (uint8 type | 0x80, id, value).
        b.put_u32_le(1);
        b.put_slice(&[0x89, 0x0E, 0x01]);
    } else if udp_flags & srv_flag::UDP_EXT_GETFILES != 0 {
        b.put_u8(server_udp::GLOB_SEARCH_REQ2);
    } else {
        b.put_u8(server_udp::GLOB_SEARCH_REQ);
    }
    encode_search(q, &mut b);
    Some(b.to_vec())
}

/// Parses a global search reply: one or more `E3 99 <result>` chained in
/// one datagram.
///
/// # Errors
///
/// [`Error`] when the datagram is not a search reply or is truncated.
pub fn parse_global_search_results(datagram: &[u8]) -> Result<Vec<SearchResult>> {
    let mut p = datagram;
    let mut results = Vec::new();
    loop {
        let proto = p.read_u8("protocol")?;
        let op = p.read_u8("opcode")?;
        if proto != OP_EDONKEY || op != server_udp::GLOB_SEARCH_RES {
            if results.is_empty() {
                return Err(Error::Invalid {
                    field: "global search reply",
                    reason: format!("unexpected packet {proto:#04x} {op:#04x}"),
                });
            }
            break;
        }
        results.push(decode_result(&mut p)?);
        if p.remaining() <= 2 || results.len() >= 1000 {
            break;
        }
    }
    Ok(results)
}

fn decode_result(p: &mut &[u8]) -> Result<SearchResult> {
    let hash = FileHash(p.read_array16("result hash")?);
    let client_id = ClientId(p.read_u32("result client id")?);
    let port = p.read_u16("result port")?;
    let tags = tag::decode_list(p)?;
    result_from_tags(hash, client_id, port, &tags)
}

/// Builds a search result from its tags (shared by server and Kad results).
pub(crate) fn result_from_tags(
    hash: FileHash,
    client_id: ClientId,
    port: u16,
    tags: &[Tag],
) -> Result<SearchResult> {
    let mut r = SearchResult {
        hash,
        client_id,
        port,
        name: None,
        size: None,
        file_type: None,
        sources: None,
        complete_sources: None,
        artist: None,
        length_secs: None,
        bitrate: None,
        codec: None,
        album: None,
        title: None,
        rating: None,
        format: None,
    };
    let mut size_lo: Option<u64> = None;
    let mut size_hi: Option<u64> = None;
    let as_u32 = |t: &Tag| t.as_u64().and_then(|v| u32::try_from(v).ok());

    for t in tags {
        let tag::TagName::Id(id) = t.name else {
            continue;
        };
        match id {
            ft::FILENAME => r.name = t.as_str().map(str::to_owned),
            // Kad 1 nodes still send 64-bit sizes as an 8-byte BSOB.
            ft::FILESIZE => {
                size_lo = match &t.value {
                    TagValue::Bytes(b) if b.len() == 8 => {
                        let mut le = [0u8; 8];
                        le.copy_from_slice(b);
                        Some(u64::from_le_bytes(le))
                    }
                    _ => t.as_u64(),
                }
            }
            ft::FILESIZE_HI => size_hi = t.as_u64(),
            ft::FILETYPE => r.file_type = t.as_str().map(str::to_owned),
            ft::SOURCES => r.sources = as_u32(t),
            ft::COMPLETE_SOURCES => r.complete_sources = as_u32(t),
            ft::MEDIA_ARTIST => r.artist = t.as_str().map(str::to_owned),
            ft::MEDIA_LENGTH => r.length_secs = as_u32(t),
            ft::MEDIA_BITRATE => r.bitrate = as_u32(t),
            ft::MEDIA_CODEC => r.codec = t.as_str().map(str::to_owned),
            ft::MEDIA_ALBUM => r.album = t.as_str().map(str::to_owned),
            ft::MEDIA_TITLE => r.title = t.as_str().map(str::to_owned),
            ft::FILEFORMAT => r.format = t.as_str().map(str::to_owned),
            // Servers send the average as eMule reads it: low nibble / 3.
            ft::FILERATING => {
                r.rating = t
                    .as_u64()
                    .and_then(|v| u8::try_from((v & 0xF) / 3).ok())
                    .filter(|v| (1..=5).contains(v));
            }
            _ => {}
        }
    }
    r.size = match (size_lo, size_hi) {
        // A UINT64 FILESIZE tag already holds the full size.
        (Some(lo), None) => Some(lo),
        (Some(lo), Some(hi)) => Some((hi << 32) | (lo & 0xFFFF_FFFF)),
        (None, _) => None,
    };
    if r.name.is_none() && r.size.is_none() {
        return Err(Error::invalid("search result", "no name or size tag"));
    }
    Ok(r)
}

// ---------------------------------------------------------------------------
// Server UDP status ping
// ---------------------------------------------------------------------------

/// What a server's UDP status reply tells us.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServerUdpStatus {
    /// Users online.
    pub users: u32,
    /// Files indexed.
    pub files: u32,
    /// User limit (0 = not reported).
    pub max_users: u32,
    /// UDP capability flags.
    pub udp_flags: u32,
    /// Port for obfuscated TCP connections (0 = none).
    pub tcp_obfuscation_port: u16,
    /// Port for obfuscated UDP (0 = none).
    pub udp_obfuscation_port: u16,
    /// Key for obfuscated UDP with this server, specific to our IP
    /// (0 = none).
    pub udp_key: u32,
}

/// Builds a UDP status request datagram (`0xE3 0x96 challenge`).
#[must_use]
pub fn udp_status_request(challenge: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(6);
    b.push(crate::opcodes::Protocol::Edonkey.byte());
    b.push(server_udp::GLOB_SERV_STAT_REQ);
    b.extend_from_slice(&challenge.to_le_bytes());
    b
}

/// Parses a UDP status reply, checking the challenge.
///
/// # Errors
///
/// Returns an error for anything but a well-formed reply to `challenge`.
pub fn parse_udp_status(datagram: &[u8], challenge: u32) -> Result<ServerUdpStatus> {
    let mut p = datagram;
    if p.read_u8("protocol")? != crate::opcodes::Protocol::Edonkey.byte()
        || p.read_u8("opcode")? != server_udp::GLOB_SERV_STAT_RES
    {
        return Err(Error::invalid("udp status", "not a status reply"));
    }
    if p.read_u32("challenge")? != challenge {
        return Err(Error::invalid("udp status", "challenge mismatch"));
    }
    let mut s = ServerUdpStatus {
        users: p.read_u32("users")?,
        files: p.read_u32("files")?,
        ..ServerUdpStatus::default()
    };
    // maxusers(4) softfiles(4) hardfiles(4) udpflags(4) lowid(4) udpobfu(2) tcpobfu(2) key(4)
    if p.remaining() >= 4 {
        s.max_users = p.get_u32_le();
    }
    if p.remaining() >= 12 {
        p.advance(8);
        s.udp_flags = p.get_u32_le();
        if p.remaining() >= 8 {
            p.advance(4); // low-ID users
            s.udp_obfuscation_port = p.get_u16_le();
            s.tcp_obfuscation_port = p.get_u16_le();
            if p.remaining() >= 4 {
                s.udp_key = p.get_u32_le();
            }
        }
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opcodes::Protocol;

    fn packet(opcode: u8, payload: Vec<u8>) -> RawPacket {
        RawPacket::edonkey(opcode, payload)
    }

    #[test]
    fn login_layout() {
        let pkt = ClientToServer::Login {
            user_hash: UserHash([7; 16]),
            port: 4662,
            nickname: "rustmule".into(),
            crypt: crypt_flags::SUPPORTED | crypt_flags::REQUESTED | crypt_flags::REQUIRED,
        }
        .to_packet();
        assert_eq!(pkt.protocol, Protocol::Edonkey);
        assert_eq!(pkt.opcode, cs::LOGIN_REQUEST);
        let mut p = &pkt.payload[..];
        assert_eq!(p.read_array16("h").unwrap(), [7; 16]);
        assert_eq!(p.read_u32("id").unwrap(), 0);
        assert_eq!(p.read_u16("port").unwrap(), 4662);
        let tags = tag::decode_list(&mut p).unwrap();
        assert_eq!(tags[0].as_str(), Some("rustmule"));
        assert_eq!(tags.len(), 4);
        let flags = tags
            .iter()
            .find(|t| t.is(ct::SERVER_FLAGS))
            .and_then(Tag::as_u64)
            .unwrap();
        assert_eq!(flags & 0x0E00, 0x0E00, "support+request+require crypt");
    }

    #[test]
    fn simple_search_is_a_single_keyword() {
        let pkt = ClientToServer::Search(SearchQuery {
            text: "debian".into(),
            ..SearchQuery::default()
        })
        .to_packet();
        assert_eq!(
            &pkt.payload[..],
            &[0x01, 6, 0, b'd', b'e', b'b', b'i', b'a', b'n']
        );
    }

    #[test]
    fn search_with_type_uses_and_prefix() {
        let pkt = ClientToServer::Search(SearchQuery {
            text: "x".into(),
            file_type: Some(FileType::Audio),
            ..SearchQuery::default()
        })
        .to_packet();
        let expected: Vec<u8> = [
            &[0x00, 0x00][..],
            &[0x01, 1, 0, b'x'],
            &[0x02, 5, 0],
            b"Audio",
            &[1, 0, ft::FILETYPE],
        ]
        .concat();
        assert_eq!(&pkt.payload[..], &expected[..]);
    }

    #[test]
    fn get_sources_large_file() {
        let pkt = ClientToServer::GetSources {
            hash: FileHash([1; 16]),
            size: 5 << 30,
            obfuscated: false,
        }
        .to_packet();
        assert_eq!(pkt.payload.len(), 16 + 4 + 8);
    }

    #[test]
    fn decodes_id_change_and_status() {
        let msg = ServerToClient::from_packet(&packet(sc::ID_CHANGE, vec![1, 2, 3, 4])).unwrap();
        assert_eq!(
            msg,
            ServerToClient::IdChange {
                client_id: ClientId(0x0403_0201),
                tcp_flags: None,
                obfuscation_port: None,
            }
        );
        let msg =
            ServerToClient::from_packet(&packet(sc::SERVER_STATUS, vec![10, 0, 0, 0, 20, 0, 0, 0]))
                .unwrap();
        assert_eq!(
            msg,
            ServerToClient::ServerStatus {
                users: 10,
                files: 20
            }
        );
    }

    #[test]
    fn decodes_search_result() {
        let mut b = BytesMut::new();
        b.put_u32_le(1);
        b.put_slice(&[9; 16]);
        b.put_u32_le(0);
        b.put_u16_le(0);
        let tags = vec![
            Tag::id(ft::FILENAME, TagValue::Str("song.mp3".into())),
            Tag::id(ft::FILESIZE, TagValue::U32(1000)),
            Tag::id(ft::SOURCES, TagValue::U32(12)),
        ];
        tag::encode_list(&tags, &mut b);
        b.put_u8(1);
        let msg = ServerToClient::from_packet(&packet(sc::SEARCH_RESULT, b.to_vec())).unwrap();
        let ServerToClient::SearchResults {
            results,
            more_available,
        } = msg
        else {
            panic!("wrong variant");
        };
        assert!(more_available);
        assert_eq!(results[0].name.as_deref(), Some("song.mp3"));
        assert_eq!(results[0].size, Some(1000));
        assert_eq!(results[0].sources, Some(12));
    }

    #[test]
    fn decodes_found_sources() {
        let mut b = BytesMut::new();
        b.put_slice(&[3; 16]);
        b.put_u8(2);
        b.put_u32_le(0x0403_0201);
        b.put_u16_le(4662);
        b.put_u32_le(42);
        b.put_u16_le(4663);
        let msg = ServerToClient::from_packet(&packet(sc::FOUND_SOURCES, b.to_vec())).unwrap();
        let ServerToClient::FoundSources { sources, .. } = msg else {
            panic!("wrong variant");
        };
        assert_eq!(sources.len(), 2);
        assert!(sources[1].client_id.is_low_id());
    }

    #[test]
    fn decodes_obfuscated_sources_with_hash() {
        let mut b = BytesMut::new();
        b.put_slice(&[3; 16]);
        b.put_u8(2);
        b.put_u32_le(0x0403_0201);
        b.put_u16_le(4662);
        b.put_u8(0x80 | 0x07);
        b.put_slice(&[0xAB; 16]);
        b.put_u32_le(0x0807_0605);
        b.put_u16_le(4663);
        b.put_u8(0x00);
        let msg = ServerToClient::from_packet(&packet(sc::FOUND_SOURCES_OBFU, b.to_vec())).unwrap();
        let ServerToClient::FoundSources { sources, .. } = msg else {
            panic!("wrong variant");
        };
        assert_eq!(sources[0].crypt, 0x07);
        assert_eq!(sources[0].user_hash, Some(UserHash([0xAB; 16])));
        assert_eq!(sources[1].user_hash, None);
    }

    #[test]
    fn id_change_with_obfuscation_port() {
        let mut b = BytesMut::new();
        for v in [0x0403_0201u32, 0x0400, 4661, 0x0403_0201, 4662] {
            b.put_u32_le(v);
        }
        let msg = ServerToClient::from_packet(&packet(sc::ID_CHANGE, b.to_vec())).unwrap();
        let ServerToClient::IdChange {
            obfuscation_port,
            tcp_flags,
            ..
        } = msg
        else {
            panic!("wrong variant");
        };
        assert_eq!(obfuscation_port, Some(4662));
        assert_eq!(tcp_flags, Some(0x0400));
    }

    #[test]
    fn udp_status_round_trip() {
        let req = udp_status_request(0x55AA_1234);
        assert_eq!(&req[..2], &[0xE3, 0x96]);
        let mut r = vec![0xE3, 0x97];
        r.extend_from_slice(&0x55AA_1234u32.to_le_bytes());
        for v in [100u32, 200, 300, 0, 0, 0x0400, 0] {
            r.extend_from_slice(&v.to_le_bytes());
        }
        r.extend_from_slice(&5000u16.to_le_bytes());
        r.extend_from_slice(&5001u16.to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        let s = parse_udp_status(&r, 0x55AA_1234).unwrap();
        assert_eq!(
            (
                s.users,
                s.files,
                s.max_users,
                s.udp_flags,
                s.tcp_obfuscation_port
            ),
            (100, 200, 300, 0x0400, 5001)
        );
        assert!(parse_udp_status(&r, 1).is_err());
    }

    #[test]
    fn truncated_message_is_an_error() {
        assert!(ServerToClient::from_packet(&packet(sc::SERVER_STATUS, vec![1, 2])).is_err());
    }

    #[test]
    fn unknown_opcode_is_not_an_error() {
        let msg = ServerToClient::from_packet(&packet(0x99, vec![1, 2, 3])).unwrap();
        assert_eq!(
            msg,
            ServerToClient::Unknown {
                opcode: 0x99,
                len: 3
            }
        );
    }

    #[test]
    fn keywords_split_like_emule() {
        assert_eq!(
            search_keywords("  aliados   peligrosos "),
            ["aliados", "peligrosos"]
        );
        assert_eq!(
            search_keywords(r#"senda "los  dragones" epub"#),
            ["senda", "los dragones", "epub"]
        );
        assert!(search_keywords("  ").is_empty());
    }

    #[test]
    fn multi_word_search_is_an_and_of_keywords() {
        let q = SearchQuery {
            text: "aliados peligrosos".into(),
            file_type: None,
            min_size: None,
            max_size: None,
            extension: None,
        };
        let mut b = BytesMut::new();
        encode_search(&q, &mut b);
        let mut want = BytesMut::new();
        want.put_slice(&SEARCH_AND);
        want.put_u8(SEARCH_KEYWORD);
        want.put_str16("aliados");
        want.put_u8(SEARCH_KEYWORD);
        want.put_str16("peligrosos");
        assert_eq!(b, want);
    }

    #[test]
    fn global_search_opcode_follows_server_flags() {
        use crate::opcodes::srv_flag;
        let q = SearchQuery {
            text: "x".into(),
            file_type: None,
            min_size: Some(5 << 30),
            max_size: None,
            extension: None,
        };
        let r3 = global_search_request(&q, srv_flag::UDP_EXT_GETFILES | srv_flag::UDP_LARGEFILES)
            .unwrap();
        assert_eq!(&r3[..9], &[0xE3, 0x90, 1, 0, 0, 0, 0x89, 0x0E, 0x01]);
        // 64-bit size, server without large-file support: not sent.
        assert!(global_search_request(&q, srv_flag::UDP_EXT_GETFILES).is_none());
        let small = SearchQuery {
            min_size: None,
            ..q
        };
        assert_eq!(
            global_search_request(&small, srv_flag::UDP_EXT_GETFILES).unwrap()[1],
            0x92
        );
        assert_eq!(global_search_request(&small, 0).unwrap()[1], 0x98);
    }

    #[test]
    fn parses_chained_global_results() {
        let one = |h: u8| {
            let mut b = BytesMut::new();
            b.put_slice(&[0xE3, 0x99]);
            b.put_slice(&[h; 16]);
            b.put_u32_le(0);
            b.put_u16_le(0);
            b.put_u32_le(2);
            Tag::id(ct::NAME, TagValue::Str(format!("f{h}.epub"))).encode(&mut b);
            Tag::id(ft::FILESIZE, TagValue::U32(5_684_479)).encode(&mut b);
            b
        };
        let mut d = one(1);
        d.extend_from_slice(&one(2));
        let r = parse_global_search_results(&d).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[1].name.as_deref(), Some("f2.epub"));
        assert_eq!(r[0].size, Some(5_684_479));
        assert!(parse_global_search_results(&[0xE3, 0x97, 0, 0]).is_err());
    }
}

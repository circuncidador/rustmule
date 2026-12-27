//! Protocol bytes, opcodes and tag identifiers (values from eMule's `opcodes.h`).

/// First byte of every packet: which protocol family it belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum Protocol {
    /// Classic eDonkey packets (`0xE3`).
    Edonkey,
    /// eMule extended packets (`0xC5`).
    Emule,
    /// zlib-packed packets (`0xD4`); the codec inflates them before returning.
    Packed,
}

impl Protocol {
    /// Wire value.
    #[must_use]
    pub const fn byte(self) -> u8 {
        match self {
            Self::Edonkey => 0xE3,
            Self::Emule => 0xC5,
            Self::Packed => 0xD4,
        }
    }

    /// Parses a wire value.
    #[must_use]
    pub const fn from_byte(b: u8) -> Option<Self> {
        match b {
            0xE3 => Some(Self::Edonkey),
            0xC5 => Some(Self::Emule),
            0xD4 => Some(Self::Packed),
            _ => None,
        }
    }
}

/// Client → server opcodes.
pub mod client_server {
    /// Log in to a server.
    pub const LOGIN_REQUEST: u8 = 0x01;
    /// Ask for the server's list of other servers.
    pub const GET_SERVER_LIST: u8 = 0x14;
    /// Publish the files we share.
    pub const OFFER_FILES: u8 = 0x15;
    /// Run a search.
    pub const SEARCH_REQUEST: u8 = 0x16;
    /// Ask for sources of a file.
    pub const GET_SOURCES: u8 = 0x19;
    /// Ask for sources with their crypt options and user hashes (servers
    /// with [`super::srv_flag::TCP_OBFUSCATION`]).
    pub const GET_SOURCES_OBFU: u8 = 0x23;
    /// Ask a LowID client to connect to us.
    pub const CALLBACK_REQUEST: u8 = 0x1C;
    /// Ask for the next page of search results.
    pub const QUERY_MORE_RESULTS: u8 = 0x21;
}

/// Server → client opcodes.
pub mod server_client {
    /// Server refused the last request.
    pub const REJECT: u8 = 0x05;
    /// List of other servers.
    pub const SERVER_LIST: u8 = 0x32;
    /// Search results.
    pub const SEARCH_RESULT: u8 = 0x33;
    /// User and file counts.
    pub const SERVER_STATUS: u8 = 0x34;
    /// A LowID client wants us to connect to it.
    pub const CALLBACK_REQUESTED: u8 = 0x35;
    /// Callback could not be delivered.
    pub const CALLBACK_FAILED: u8 = 0x36;
    /// Text message (MOTD, warnings).
    pub const SERVER_MESSAGE: u8 = 0x38;
    /// Login accepted; carries our client ID.
    pub const ID_CHANGE: u8 = 0x40;
    /// Server name, description and address.
    pub const SERVER_IDENT: u8 = 0x41;
    /// Sources for a file.
    pub const FOUND_SOURCES: u8 = 0x42;
    /// Sources for a file, with obfuscation info.
    pub const FOUND_SOURCES_OBFU: u8 = 0x44;
}

/// Tag type bytes.
pub mod tag_type {
    /// 16-byte hash.
    pub const HASH16: u8 = 0x01;
    /// String with a `u16` length.
    pub const STRING: u8 = 0x02;
    /// `u32`.
    pub const UINT32: u8 = 0x03;
    /// `f32`.
    pub const FLOAT32: u8 = 0x04;
    /// Boolean (one byte).
    pub const BOOL: u8 = 0x05;
    /// Boolean array.
    pub const BOOL_ARRAY: u8 = 0x06;
    /// Blob with a `u32` length.
    pub const BLOB: u8 = 0x07;
    /// `u16`.
    pub const UINT16: u8 = 0x08;
    /// `u8`.
    pub const UINT8: u8 = 0x09;
    /// Blob with a `u8` length.
    pub const BSOB: u8 = 0x0A;
    /// `u64`.
    pub const UINT64: u8 = 0x0B;
    /// First compact string type: `STR1` holds 1 byte … `STR16` holds 16.
    pub const STR1: u8 = 0x11;
    /// Last compact string type.
    pub const STR16: u8 = 0x20;
}

/// Tag identifiers used in login and server messages.
pub mod ct {
    /// Nickname.
    pub const NAME: u8 = 0x01;
    /// eDonkey protocol version.
    pub const VERSION: u8 = 0x11;
    /// Capabilities we announce to the server.
    pub const SERVER_FLAGS: u8 = 0x20;
    /// eMule version.
    pub const EMULE_VERSION: u8 = 0xFB;
}

/// Capability bits for [`ct::SERVER_FLAGS`].
pub mod srv_cap {
    /// We accept zlib-packed packets.
    pub const ZLIB: u32 = 0x0001;
    /// We send our IP in the login.
    pub const IP_IN_LOGIN: u32 = 0x0002;
    /// We use an auxiliary port.
    pub const AUX_PORT: u32 = 0x0004;
    /// We understand compact tags.
    pub const NEW_TAGS: u32 = 0x0008;
    /// We use UTF-8 strings.
    pub const UNICODE: u32 = 0x0010;
    /// We support files above 4 GiB.
    pub const LARGE_FILES: u32 = 0x0100;
    /// We support obfuscation.
    pub const SUPPORT_CRYPT: u32 = 0x0200;
    /// We prefer obfuscation.
    pub const REQUEST_CRYPT: u32 = 0x0400;
    /// We require obfuscation (server should only give us obfuscation-capable sources).
    pub const REQUIRE_CRYPT: u32 = 0x0800;
}

/// Server capability bits in `ID_CHANGE` (TCP) and UDP status replies.
pub mod srv_flag {
    /// TCP flag: the server accepts obfuscated TCP connections.
    pub const TCP_OBFUSCATION: u32 = 0x0400;
    /// UDP flag: the server accepts obfuscated TCP connections.
    pub const UDP_TCP_OBFUSCATION: u32 = 0x0400;
    /// UDP flag: extended search requests (`GLOBSEARCHREQ2`).
    pub const UDP_EXT_GETFILES: u32 = 0x0002;
    /// UDP flag: 64-bit file sizes over UDP.
    pub const UDP_LARGEFILES: u32 = 0x0100;
    /// UDP flag: the server accepts obfuscated UDP (with its UDP key).
    pub const UDP_OBFUSCATION: u32 = 0x0200;
}

/// Server UDP opcodes (UDP port = TCP port + 4).
pub mod server_udp {
    /// Status request with a challenge.
    pub const GLOB_SERV_STAT_REQ: u8 = 0x96;
    /// Status reply.
    pub const GLOB_SERV_STAT_RES: u8 = 0x97;
    /// Global search with a tag set (servers with large-file UDP support).
    pub const GLOB_SEARCH_REQ3: u8 = 0x90;
    /// Global search, extended.
    pub const GLOB_SEARCH_REQ2: u8 = 0x92;
    /// Global search, original form.
    pub const GLOB_SEARCH_REQ: u8 = 0x98;
    /// Global search results (several may be chained in one datagram).
    pub const GLOB_SEARCH_RES: u8 = 0x99;
}

/// File tag identifiers (search results, offers).
pub mod ft {
    /// File name.
    pub const FILENAME: u8 = 0x01;
    /// File size (low 32 bits, or all 64 as a `UINT64` tag).
    pub const FILESIZE: u8 = 0x02;
    /// File type ("Audio", "Video", …).
    pub const FILETYPE: u8 = 0x03;
    /// File format / extension.
    pub const FILEFORMAT: u8 = 0x04;
    /// Number of sources.
    pub const SOURCES: u8 = 0x15;
    /// Number of complete sources.
    pub const COMPLETE_SOURCES: u8 = 0x30;
    /// High 32 bits of the file size.
    pub const FILESIZE_HI: u8 = 0x3A;
    /// Media artist.
    pub const MEDIA_ARTIST: u8 = 0xD0;
    /// Media album.
    pub const MEDIA_ALBUM: u8 = 0xD1;
    /// Media title.
    pub const MEDIA_TITLE: u8 = 0xD2;
    /// Media length in seconds.
    pub const MEDIA_LENGTH: u8 = 0xD3;
    /// Media bitrate.
    pub const MEDIA_BITRATE: u8 = 0xD4;
    /// Media codec.
    pub const MEDIA_CODEC: u8 = 0xD5;
    /// User rating: 1 (fake) to 5 (excellent).
    pub const FILERATING: u8 = 0xF7;
}

/// `server.met` tag identifiers.
pub mod st {
    /// Server name.
    pub const SERVER_NAME: u8 = 0x01;
    /// Server description.
    pub const DESCRIPTION: u8 = 0x0B;
    /// Server preference.
    pub const PREFERENCE: u8 = 0x0E;
    /// Maximum users.
    pub const MAX_USERS: u8 = 0x87;
    /// Server software version.
    pub const VERSION: u8 = 0x91;
    /// UDP flags.
    pub const UDP_FLAGS: u8 = 0x92;
    /// TCP port for obfuscated connections.
    pub const TCP_PORT_OBFUSCATION: u8 = 0x97;
}

/// eD2k protocol version we announce.
pub const EDONKEY_VERSION: u32 = 0x3C;

/// eMule version we announce: 0.50.0 packed as `major << 17 | minor << 10 | update << 7`.
pub const EMULE_VERSION: u32 = 50 << 10;

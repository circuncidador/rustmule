//! Error type for decoding and encoding eD2k data.

use std::io;

/// Errors produced while reading or writing eD2k data.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The input ended before a complete field could be read.
    #[error("unexpected end of data while reading {0}")]
    Truncated(&'static str),

    /// The packet started with a protocol byte this crate does not know.
    #[error("unknown protocol byte 0x{0:02x}")]
    UnknownProtocol(u8),

    /// A packet declared a size above the configured limit.
    #[error("packet of {size} bytes exceeds the limit of {limit} bytes")]
    PacketTooLarge {
        /// Declared size.
        size: usize,
        /// Configured limit.
        limit: usize,
    },

    /// A packet declared a size of zero, so it has no opcode.
    #[error("packet has no opcode")]
    EmptyPacket,

    /// A tag used a type byte this crate does not know.
    #[error("unknown tag type 0x{0:02x}")]
    UnknownTagType(u8),

    /// A field held a value outside its allowed range.
    #[error("invalid {field}: {reason}")]
    Invalid {
        /// Which field.
        field: &'static str,
        /// What was wrong with it.
        reason: String,
    },

    /// A zlib-packed packet could not be inflated.
    #[error("failed to inflate packed packet")]
    Inflate(#[source] io::Error),

    /// Underlying I/O failure (from the codec).
    #[error("i/o error")]
    Io(#[from] io::Error),
}

/// Result alias for this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub(crate) fn invalid(field: &'static str, reason: impl Into<String>) -> Self {
        Self::Invalid {
            field,
            reason: reason.into(),
        }
    }
}

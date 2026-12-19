//! Identifier newtypes used across the protocol.

use std::fmt;
use std::net::Ipv4Addr;
use std::str::FromStr;

use crate::error::Error;

/// MD4-based eD2k hash of a file (16 bytes).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct FileHash(pub [u8; 16]);

/// 16-byte identity a client presents to servers and peers.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct UserHash(pub [u8; 16]);

/// Client ID assigned by a server.
///
/// For a HighID it is the client's IPv4 address in network byte order read as
/// a little-endian `u32`; any value below `0x0100_0000` is a LowID, meaning the
/// client cannot accept incoming connections.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ClientId(pub u32);

impl FileHash {
    /// Formats the hash as 32 uppercase hex characters, as eMule shows it.
    #[must_use]
    pub fn to_hex(&self) -> String {
        to_hex(&self.0)
    }
}

impl UserHash {
    /// Builds a user hash from random bytes and sets the two marker bytes
    /// eMule uses to recognise eMule-compatible clients.
    #[must_use]
    pub fn new_emule(mut random: [u8; 16]) -> Self {
        random[5] = 14;
        random[14] = 111;
        Self(random)
    }

    /// Formats the hash as 32 uppercase hex characters.
    #[must_use]
    pub fn to_hex(&self) -> String {
        to_hex(&self.0)
    }
}

impl ClientId {
    /// Highest value that is still a LowID.
    pub const LOW_ID_LIMIT: u32 = 0x0100_0000;

    /// Returns true when the server could not connect back to us.
    #[must_use]
    pub const fn is_low_id(self) -> bool {
        self.0 < Self::LOW_ID_LIMIT
    }

    /// The IPv4 address encoded in a HighID, or `None` for a LowID.
    #[must_use]
    pub fn ip(self) -> Option<Ipv4Addr> {
        (!self.is_low_id()).then(|| Ipv4Addr::from(self.0.to_le_bytes()))
    }

    /// Builds the HighID for an IPv4 address.
    #[must_use]
    pub fn from_ip(ip: Ipv4Addr) -> Self {
        Self(u32::from_le_bytes(ip.octets()))
    }
}

fn to_hex(bytes: &[u8; 16]) -> String {
    use fmt::Write;
    let mut s = String::with_capacity(32);
    for b in bytes {
        let _ = write!(s, "{b:02X}");
    }
    s
}

fn from_hex(s: &str, field: &'static str) -> Result<[u8; 16], Error> {
    let s = s.trim();
    if s.len() != 32 || !s.is_ascii() {
        return Err(Error::invalid(field, "expected 32 hex characters"));
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        let pair = &s[i * 2..i * 2 + 2];
        *byte = u8::from_str_radix(pair, 16)
            .map_err(|_| Error::invalid(field, format!("bad hex pair {pair:?}")))?;
    }
    Ok(out)
}

impl FromStr for FileHash {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        from_hex(s, "file hash").map(Self)
    }
}

impl FromStr for UserHash {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        from_hex(s, "user hash").map(Self)
    }
}

impl fmt::Display for FileHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for FileHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FileHash({})", self.to_hex())
    }
}

impl fmt::Display for UserHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for UserHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "UserHash({})", self.to_hex())
    }
}

#[cfg(feature = "serde")]
mod serde_impls {
    use super::{FileHash, UserHash};
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

    macro_rules! hex_serde {
        ($t:ty) => {
            impl Serialize for $t {
                fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                    s.serialize_str(&self.to_hex())
                }
            }
            impl<'de> Deserialize<'de> for $t {
                fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                    let s = String::deserialize(d)?;
                    s.parse().map_err(de::Error::custom)
                }
            }
        };
    }

    hex_serde!(FileHash);
    hex_serde!(UserHash);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_hex_round_trip() {
        let h: FileHash = "31d6cfe0d16ae931b73c59d7e0c089c0".parse().unwrap();
        assert_eq!(h.to_hex(), "31D6CFE0D16AE931B73C59D7E0C089C0");
    }

    #[test]
    fn rejects_bad_hex() {
        assert!("zz".parse::<FileHash>().is_err());
        assert!("ññññññññññññññññ".parse::<FileHash>().is_err());
    }

    #[test]
    fn client_id_ip_is_little_endian() {
        let id = ClientId::from_ip(Ipv4Addr::new(80, 1, 2, 3));
        assert!(!id.is_low_id());
        assert_eq!(id.ip(), Some(Ipv4Addr::new(80, 1, 2, 3)));
        assert!(ClientId(1234).is_low_id());
        assert_eq!(ClientId(1234).ip(), None);
    }

    #[test]
    fn user_hash_has_emule_markers() {
        let h = UserHash::new_emule([0xAA; 16]);
        assert_eq!(h.0[5], 14);
        assert_eq!(h.0[14], 111);
    }
}

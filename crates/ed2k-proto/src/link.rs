//! `ed2k://` links.
//!
//! ```
//! use ed2k_proto::link::Ed2kLink;
//!
//! let link: Ed2kLink = "ed2k://|file|ubuntu%20desktop.iso|1234|31D6CFE0D16AE931B73C59D7E0C089C0|/".parse()?;
//! let Ed2kLink::File { name, size, .. } = &link else { unreachable!() };
//! assert_eq!(name, "ubuntu desktop.iso");
//! assert_eq!(*size, 1234);
//! # Ok::<(), ed2k_proto::Error>(())
//! ```

use std::fmt;
use std::str::FromStr;

use crate::error::Error;
use crate::types::FileHash;

/// A parsed `ed2k://` link.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Ed2kLink {
    /// `ed2k://|file|<name>|<size>|<hash>|/`
    File {
        /// File name (percent-decoded).
        name: String,
        /// Size in bytes.
        size: u64,
        /// eD2k hash.
        hash: FileHash,
    },
    /// `ed2k://|server|<host>|<port>|/`
    Server {
        /// Host name or IPv4 address.
        host: String,
        /// TCP port.
        port: u16,
    },
}

impl FromStr for Ed2kLink {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        let rest = s
            .get(..7)
            .filter(|p| p.eq_ignore_ascii_case("ed2k://"))
            .map(|_| &s[7..])
            .ok_or_else(|| Error::invalid("ed2k link", "must start with ed2k://|"))?;
        // A browser handing the link to rustmule may have encoded the
        // separators (`ed2k://%7Cfile%7C…`). No field can contain a `|`.
        let rest = if rest.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("%7C")) {
            rest.replace("%7C", "|").replace("%7c", "|")
        } else {
            rest.to_owned()
        };
        let rest = rest
            .strip_prefix('|')
            .ok_or_else(|| Error::invalid("ed2k link", "must start with ed2k://|"))?;
        let parts: Vec<&str> = rest.split('|').collect();
        match parts.as_slice() {
            ["file", name, size, hash, ..] => Ok(Self::File {
                name: percent_decode(name),
                size: size
                    .parse()
                    .map_err(|_| Error::invalid("ed2k link", "size is not a number"))?,
                hash: hash.parse()?,
            }),
            ["server", host, port, ..] => Ok(Self::Server {
                host: (*host).to_owned(),
                port: port
                    .parse()
                    .map_err(|_| Error::invalid("ed2k link", "port is not a number"))?,
            }),
            _ => Err(Error::invalid("ed2k link", "unsupported link type")),
        }
    }
}

impl fmt::Display for Ed2kLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File { name, size, hash } => {
                write!(f, "ed2k://|file|{}|{size}|{hash}|/", percent_encode(name))
            }
            Self::Server { host, port } => write!(f, "ed2k://|server|{host}|{port}|/"),
        }
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(v) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    use fmt::Write;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.()[]~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_link_round_trip() {
        let link = Ed2kLink::File {
            name: "mi canción [1].mp3".into(),
            size: 5_000_000_000,
            hash: "A448017AAF21D8525FC10AE87AA6729D".parse().unwrap(),
        };
        let text = link.to_string();
        assert_eq!(text.parse::<Ed2kLink>().unwrap(), link);
    }

    #[test]
    fn server_link() {
        let link: Ed2kLink = "ed2k://|server|45.82.80.155|5687|/".parse().unwrap();
        assert_eq!(
            link,
            Ed2kLink::Server {
                host: "45.82.80.155".into(),
                port: 5687
            }
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!("http://example.com".parse::<Ed2kLink>().is_err());
        assert!(
            "ed2k://|file|x|notanumber|00|/"
                .parse::<Ed2kLink>()
                .is_err()
        );
    }

    #[test]
    fn link_with_encoded_separators_from_a_browser() {
        let plain: Ed2kLink =
            "ed2k://|file|Pel%C3%ADcula.mkv|1234|31D6CFE0D16AE931B73C59D7E0C089C0|/"
                .parse()
                .unwrap();
        for given in [
            "ed2k://%7Cfile%7CPel%C3%ADcula.mkv%7C1234%7C31D6CFE0D16AE931B73C59D7E0C089C0%7C/",
            "ED2K://%7cfile%7cPel%C3%ADcula.mkv%7c1234%7c31D6CFE0D16AE931B73C59D7E0C089C0%7c/",
            "Ed2k://|file|Pel%C3%ADcula.mkv|1234|31D6CFE0D16AE931B73C59D7E0C089C0|/",
        ] {
            assert_eq!(given.parse::<Ed2kLink>().unwrap(), plain, "{given}");
        }
        let Ed2kLink::File { name, .. } = plain else {
            unreachable!()
        };
        assert_eq!(name, "Película.mkv");
        assert!(
            "ed2k:/|file|a|1|31D6CFE0D16AE931B73C59D7E0C089C0|/"
                .parse::<Ed2kLink>()
                .is_err()
        );
        assert!("ed2k://file|a".parse::<Ed2kLink>().is_err());
    }

    #[test]
    fn trailing_percent_is_kept() {
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%2"), "a%2");
    }
}

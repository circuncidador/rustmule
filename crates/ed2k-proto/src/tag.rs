//! Tags: the typed key/value pairs eD2k attaches to logins, files and servers.
//!
//! Two encodings exist. The old one writes the type byte, a `u16` name length
//! and the name. The compact one (servers that negotiated `NEW_TAGS`) sets the
//! high bit of the type byte and follows it with a one-byte ID, and packs
//! short strings into types `STR1`..`STR16`. [`Tag::decode`] reads both;
//! [`Tag::encode`] always writes the old form, which every server accepts.

use bytes::{Buf, BufMut};

use crate::error::{Error, Result};
use crate::opcodes::tag_type;
use crate::wire::{ReadExt, WriteExt};

/// A tag's name: a one-byte ID (the usual case) or a string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagName {
    /// Numeric ID such as [`crate::opcodes::ft::FILENAME`].
    Id(u8),
    /// Free-form name, used by `server.met` ("users", "files").
    Str(String),
}

/// A tag's value.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TagValue {
    /// Text.
    Str(String),
    /// 8-bit integer.
    U8(u8),
    /// 16-bit integer.
    U16(u16),
    /// 32-bit integer.
    U32(u32),
    /// 64-bit integer.
    U64(u64),
    /// 32-bit float.
    F32(f32),
    /// Boolean.
    Bool(bool),
    /// 16-byte hash.
    Hash([u8; 16]),
    /// Raw bytes (`BLOB`, `BSOB` and boolean arrays).
    Bytes(Vec<u8>),
}

/// One tag.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    /// Name.
    pub name: TagName,
    /// Value.
    pub value: TagValue,
}

impl Tag {
    /// Builds a tag with a numeric ID.
    #[must_use]
    pub fn id(id: u8, value: TagValue) -> Self {
        Self {
            name: TagName::Id(id),
            value,
        }
    }

    /// True when the tag's name is the numeric ID `id`.
    #[must_use]
    pub fn is(&self, id: u8) -> bool {
        self.name == TagName::Id(id)
    }

    /// True when the tag's name is the string `name`.
    #[must_use]
    pub fn is_named(&self, name: &str) -> bool {
        matches!(&self.name, TagName::Str(s) if s.eq_ignore_ascii_case(name))
    }

    /// The value as text, if it is a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match &self.value {
            TagValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The value as an unsigned integer, whatever its width.
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        match self.value {
            TagValue::U8(v) => Some(u64::from(v)),
            TagValue::U16(v) => Some(u64::from(v)),
            TagValue::U32(v) => Some(u64::from(v)),
            TagValue::U64(v) => Some(v),
            _ => None,
        }
    }

    /// Reads one tag in either encoding.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Truncated`] on short input and
    /// [`Error::UnknownTagType`] for a type byte this crate does not know.
    pub fn decode(buf: &mut impl Buf) -> Result<Self> {
        let raw_type = buf.read_u8("tag type")?;
        let (ty, name) = if raw_type & 0x80 != 0 {
            (raw_type & 0x7F, TagName::Id(buf.read_u8("tag id")?))
        } else {
            let len = buf.read_u16("tag name length")?;
            let name = if len == 1 {
                TagName::Id(buf.read_u8("tag id")?)
            } else {
                TagName::Str(buf.read_str_n(usize::from(len), "tag name")?)
            };
            (raw_type, name)
        };

        let value = match ty {
            tag_type::HASH16 => TagValue::Hash(buf.read_array16("hash tag")?),
            tag_type::STRING => TagValue::Str(buf.read_str16("string tag")?),
            tag_type::UINT32 => TagValue::U32(buf.read_u32("u32 tag")?),
            tag_type::FLOAT32 => TagValue::F32(buf.read_f32("float tag")?),
            tag_type::BOOL => TagValue::Bool(buf.read_u8("bool tag")? != 0),
            tag_type::BOOL_ARRAY => {
                let bits = buf.read_u16("bool array length")?;
                let n = usize::from(bits).div_ceil(8);
                TagValue::Bytes(buf.read_bytes(n, "bool array")?)
            }
            tag_type::BLOB => {
                let n = buf.read_u32("blob length")?;
                let n = usize::try_from(n).map_err(|_| Error::invalid("blob", "too large"))?;
                TagValue::Bytes(buf.read_bytes(n, "blob")?)
            }
            tag_type::UINT16 => TagValue::U16(buf.read_u16("u16 tag")?),
            tag_type::UINT8 => TagValue::U8(buf.read_u8("u8 tag")?),
            tag_type::BSOB => {
                let n = buf.read_u8("bsob length")?;
                TagValue::Bytes(buf.read_bytes(usize::from(n), "bsob")?)
            }
            tag_type::UINT64 => TagValue::U64(buf.read_u64("u64 tag")?),
            t @ tag_type::STR1..=tag_type::STR16 => {
                let n = usize::from(t - tag_type::STR1 + 1);
                TagValue::Str(buf.read_str_n(n, "short string tag")?)
            }
            other => return Err(Error::UnknownTagType(other)),
        };
        Ok(Self { name, value })
    }

    /// Writes the tag in the old encoding.
    pub fn encode(&self, buf: &mut impl BufMut) {
        let ty = match &self.value {
            TagValue::Str(_) => tag_type::STRING,
            TagValue::U8(_) => tag_type::UINT8,
            TagValue::U16(_) => tag_type::UINT16,
            TagValue::U32(_) => tag_type::UINT32,
            TagValue::U64(_) => tag_type::UINT64,
            TagValue::F32(_) => tag_type::FLOAT32,
            TagValue::Bool(_) => tag_type::BOOL,
            TagValue::Hash(_) => tag_type::HASH16,
            TagValue::Bytes(_) => tag_type::BLOB,
        };
        buf.put_u8(ty);
        match &self.name {
            TagName::Id(id) => {
                buf.put_u16_le(1);
                buf.put_u8(*id);
            }
            TagName::Str(s) => buf.put_str16(s),
        }
        match &self.value {
            TagValue::Str(s) => buf.put_str16(s),
            TagValue::U8(v) => buf.put_u8(*v),
            TagValue::U16(v) => buf.put_u16_le(*v),
            TagValue::U32(v) => buf.put_u32_le(*v),
            TagValue::U64(v) => buf.put_u64_le(*v),
            TagValue::F32(v) => buf.put_f32_le(*v),
            TagValue::Bool(v) => buf.put_u8(u8::from(*v)),
            TagValue::Hash(h) => buf.put_slice(h),
            TagValue::Bytes(b) => {
                buf.put_u32_le(u32::try_from(b.len()).unwrap_or(u32::MAX));
                buf.put_slice(b);
            }
        }
    }
}

/// Reads a `u32` count followed by that many tags.
///
/// # Errors
///
/// Propagates any error from [`Tag::decode`].
pub fn decode_list(buf: &mut impl Buf) -> Result<Vec<Tag>> {
    let count = buf.read_u32("tag count")?;
    // Each tag takes at least 4 bytes; refuse counts the buffer cannot hold so
    // a hostile peer cannot make us pre-allocate gigabytes.
    if u64::from(count) * 4 > buf.remaining() as u64 {
        return Err(Error::Truncated("tag list"));
    }
    let mut tags = Vec::with_capacity(count as usize);
    for _ in 0..count {
        tags.push(Tag::decode(buf)?);
    }
    Ok(tags)
}

/// Writes a `u32` count followed by the tags.
pub fn encode_list(tags: &[Tag], buf: &mut impl BufMut) {
    buf.put_u32_le(u32::try_from(tags.len()).unwrap_or(u32::MAX));
    for t in tags {
        t.encode(buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_style_round_trip() {
        let tags = vec![
            Tag::id(0x01, TagValue::Str("ubuntu.iso".into())),
            Tag::id(0x02, TagValue::U32(1234)),
            Tag::id(0x3A, TagValue::U64(u64::MAX)),
            Tag {
                name: TagName::Str("users".into()),
                value: TagValue::U32(7),
            },
        ];
        let mut out = Vec::new();
        encode_list(&tags, &mut out);
        let mut r: &[u8] = &out;
        assert_eq!(decode_list(&mut r).unwrap(), tags);
        assert!(r.is_empty());
    }

    #[test]
    fn compact_short_string() {
        // type STR3 | 0x80, id 0x01, "abc"
        let mut r: &[u8] = &[0x80 | 0x13, 0x01, b'a', b'b', b'c'];
        let t = Tag::decode(&mut r).unwrap();
        assert!(t.is(0x01));
        assert_eq!(t.as_str(), Some("abc"));
    }

    #[test]
    fn compact_u8() {
        let mut r: &[u8] = &[0x80 | 0x09, 0x15, 42];
        let t = Tag::decode(&mut r).unwrap();
        assert!(t.is(0x15));
        assert_eq!(t.as_u64(), Some(42));
    }

    #[test]
    fn hostile_count_is_rejected() {
        let mut r: &[u8] = &[0xFF, 0xFF, 0xFF, 0xFF, 0x00];
        assert!(decode_list(&mut r).is_err());
    }
}

//! Bounds-checked little-endian readers and writers.
//!
//! `bytes::Buf` panics on short input; network data must never panic, so every
//! read here returns [`Error::Truncated`] instead.

use bytes::{Buf, BufMut};

use crate::error::{Error, Result};

pub(crate) trait ReadExt: Buf {
    fn need(&self, n: usize, what: &'static str) -> Result<()> {
        if self.remaining() < n {
            Err(Error::Truncated(what))
        } else {
            Ok(())
        }
    }

    fn read_u8(&mut self, what: &'static str) -> Result<u8> {
        self.need(1, what)?;
        Ok(self.get_u8())
    }

    fn read_u16(&mut self, what: &'static str) -> Result<u16> {
        self.need(2, what)?;
        Ok(self.get_u16_le())
    }

    fn read_u32(&mut self, what: &'static str) -> Result<u32> {
        self.need(4, what)?;
        Ok(self.get_u32_le())
    }

    fn read_u64(&mut self, what: &'static str) -> Result<u64> {
        self.need(8, what)?;
        Ok(self.get_u64_le())
    }

    fn read_f32(&mut self, what: &'static str) -> Result<f32> {
        self.need(4, what)?;
        Ok(self.get_f32_le())
    }

    fn read_array16(&mut self, what: &'static str) -> Result<[u8; 16]> {
        self.need(16, what)?;
        let mut out = [0u8; 16];
        self.copy_to_slice(&mut out);
        Ok(out)
    }

    fn read_bytes(&mut self, n: usize, what: &'static str) -> Result<Vec<u8>> {
        self.need(n, what)?;
        let mut out = vec![0u8; n];
        self.copy_to_slice(&mut out);
        Ok(out)
    }

    /// Reads `n` bytes as text. eMule sends UTF-8 when the unicode flag is
    /// negotiated; older peers send Latin-1, which lossy decoding tolerates.
    fn read_str_n(&mut self, n: usize, what: &'static str) -> Result<String> {
        let raw = self.read_bytes(n, what)?;
        Ok(String::from_utf8(raw)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
    }

    /// Reads a string prefixed by a `u16` length.
    fn read_str16(&mut self, what: &'static str) -> Result<String> {
        let n = self.read_u16(what)?;
        self.read_str_n(usize::from(n), what)
    }
}

impl<B: Buf + ?Sized> ReadExt for B {}

pub(crate) trait WriteExt: BufMut {
    /// Writes a string prefixed by a `u16` length, truncating to `u16::MAX`
    /// bytes on a character boundary.
    fn put_str16(&mut self, s: &str) {
        let s = truncate_utf8(s, usize::from(u16::MAX));
        let len = u16::try_from(s.len()).unwrap_or(u16::MAX);
        self.put_u16_le(len);
        self.put_slice(s.as_bytes());
    }
}

impl<B: BufMut + ?Sized> WriteExt for B {}

fn truncate_utf8(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_input_is_an_error_not_a_panic() {
        let mut buf: &[u8] = &[1, 2, 3];
        assert!(matches!(buf.read_u32("x"), Err(Error::Truncated("x"))));
    }

    #[test]
    fn str16_round_trips() {
        let mut out = Vec::new();
        out.put_str16("héllo");
        let mut r: &[u8] = &out;
        assert_eq!(r.read_str16("s").unwrap(), "héllo");
        assert!(r.is_empty());
    }
}

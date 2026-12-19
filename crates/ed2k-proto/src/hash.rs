//! The eD2k file hash.
//!
//! A file is cut into parts of [`PART_SIZE`] bytes and each part is hashed
//! with MD4. A file of a single part uses that part's hash directly; otherwise
//! the file hash is the MD4 of the concatenated part hashes.
//!
//! Like eMule, the hasher always finishes with the (possibly empty) trailing
//! part, so a file whose size is an exact multiple of `PART_SIZE` gets an
//! extra hash of zero bytes. That keeps our hashes identical to eMule's.

use md4::{Digest, Md4};

use crate::types::FileHash;

/// Size of one eD2k part: 9 500 KiB.
pub const PART_SIZE: u64 = 9_728_000;

/// Incremental eD2k hasher. Feed it with [`update`](Self::update) and call
/// [`finalize`](Self::finalize) once.
#[derive(Clone, Default)]
pub struct Ed2kHasher {
    current: Md4,
    in_part: u64,
    parts: Vec<FileHash>,
}

/// Result of hashing a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ed2kDigest {
    /// The file hash.
    pub file: FileHash,
    /// One hash per part (eMule's "part hashset").
    pub parts: Vec<FileHash>,
}

impl Ed2kHasher {
    /// New hasher.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds more data.
    pub fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let room = PART_SIZE - self.in_part;
            let take = usize::try_from(room).map_or(data.len(), |r| r.min(data.len()));
            let (head, tail) = data.split_at(take);
            self.current.update(head);
            self.in_part += head.len() as u64;
            data = tail;
            if self.in_part == PART_SIZE {
                let digest = std::mem::take(&mut self.current).finalize();
                self.parts.push(FileHash(digest.into()));
                self.in_part = 0;
            }
        }
    }

    /// Finishes and returns the file hash and part hashes.
    #[must_use]
    pub fn finalize(mut self) -> Ed2kDigest {
        self.parts.push(FileHash(self.current.finalize().into()));
        let file = if self.parts.len() == 1 {
            self.parts[0]
        } else {
            let mut root = Md4::new();
            for p in &self.parts {
                root.update(p.0);
            }
            FileHash(root.finalize().into())
        };
        Ed2kDigest {
            file,
            parts: self.parts,
        }
    }
}

/// Hashes an in-memory buffer.
#[must_use]
pub fn hash_bytes(data: &[u8]) -> Ed2kDigest {
    let mut h = Ed2kHasher::new();
    h.update(data);
    h.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_matches_md4_of_nothing() {
        assert_eq!(
            hash_bytes(b"").file.to_hex(),
            "31D6CFE0D16AE931B73C59D7E0C089C0"
        );
    }

    #[test]
    fn small_file_is_plain_md4() {
        assert_eq!(
            hash_bytes(b"abc").file.to_hex(),
            "A448017AAF21D8525FC10AE87AA6729D"
        );
    }

    #[test]
    fn exact_part_gets_trailing_empty_hash() {
        let data = vec![0u8; usize::try_from(PART_SIZE).unwrap()];
        let d = hash_bytes(&data);
        assert_eq!(d.parts.len(), 2);
        assert_eq!(d.parts[1].to_hex(), "31D6CFE0D16AE931B73C59D7E0C089C0");
        let mut root = Md4::new();
        root.update(d.parts[0].0);
        root.update(d.parts[1].0);
        assert_eq!(d.file.0, <[u8; 16]>::from(root.finalize()));
    }

    #[test]
    fn chunked_updates_match_single_update() {
        let data: Vec<u8> = (0..20_000_000u32).map(|i| (i % 251) as u8).collect();
        let mut h = Ed2kHasher::new();
        for chunk in data.chunks(65_537) {
            h.update(chunk);
        }
        assert_eq!(h.finalize(), hash_bytes(&data));
    }
}

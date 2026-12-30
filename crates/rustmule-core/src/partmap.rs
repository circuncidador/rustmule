//! Which parts of a download we have, which are in flight, and from whom.
//!
//! Pure bookkeeping, no I/O. The rules that keep hostile peers from
//! corrupting a download live here:
//! - a peer may only fill blocks that were assigned to *its* session;
//! - data must fall inside one block and must not overlap what that block
//!   already received;
//! - verified parts are frozen;
//! - a part that fails its MD4 check is wiped and everyone who contributed to
//!   it is reported, so they can be banned.

use std::collections::HashSet;
use std::net::Ipv4Addr;

use ed2k_proto::hash::PART_SIZE;
use ed2k_proto::peer::BLOCK_SIZE;
use serde::{Deserialize, Serialize};

/// Identifies one peer session.
pub(crate) type SessionId = u64;

#[derive(Clone, Debug)]
struct Block {
    start: u64,
    end: u64,
    owner: Option<SessionId>,
    /// Received sub-ranges (absolute offsets), kept sorted and disjoint.
    covered: Vec<(u64, u64)>,
    done: bool,
}

impl Block {
    fn covered_bytes(&self) -> u64 {
        self.covered.iter().map(|(s, e)| e - s).sum()
    }
}

#[derive(Clone, Debug)]
struct Part {
    start: u64,
    end: u64,
    verified: bool,
    blocks: Vec<Block>,
    contributors: HashSet<Ipv4Addr>,
}

impl Part {
    fn all_blocks_done(&self) -> bool {
        self.blocks.iter().all(|b| b.done)
    }
    fn in_progress(&self) -> bool {
        self.blocks
            .iter()
            .any(|b| b.done || b.owner.is_some() || !b.covered.is_empty())
    }
}

/// Saved progress, enough to resume after a restart.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct SavedProgress {
    /// Parts that passed their hash check.
    pub verified: Vec<u32>,
    /// Completed blocks of unverified parts, as `(part, block)`.
    pub done_blocks: Vec<(u32, u32)>,
}

/// Why data from a peer was refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum DataError {
    /// The range is not inside any single block.
    #[error("data outside block boundaries")]
    OutsideBlock,
    /// The block is not assigned to this session (anymore).
    #[error("block not assigned to this session")]
    NotAssigned,
    /// The range overlaps bytes this block already received.
    #[error("overlapping data")]
    Overlap,
}

/// Effect of accepted data.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Accepted {
    /// The block this data belonged to is now complete.
    pub block_done: bool,
    /// All blocks of this part are done and it needs hashing.
    pub part_ready: Option<usize>,
}

/// Progress tracker for one file.
#[derive(Clone, Debug)]
pub(crate) struct PartMap {
    size: u64,
    parts: Vec<Part>,
}

impl PartMap {
    /// Fresh map for a file of `size` bytes.
    pub(crate) fn new(size: u64) -> Self {
        let mut parts = Vec::new();
        let mut start = 0;
        while start < size {
            let end = (start + PART_SIZE).min(size);
            let mut blocks = Vec::new();
            let mut b = start;
            while b < end {
                let be = (b + BLOCK_SIZE).min(end);
                blocks.push(Block {
                    start: b,
                    end: be,
                    owner: None,
                    covered: Vec::new(),
                    done: false,
                });
                b = be;
            }
            parts.push(Part {
                start,
                end,
                verified: false,
                blocks,
                contributors: HashSet::new(),
            });
            start = end;
        }
        Self { size, parts }
    }

    /// Rebuilds a map from saved progress, ignoring entries that do not fit.
    pub(crate) fn from_saved(size: u64, saved: &SavedProgress) -> Self {
        let mut m = Self::new(size);
        for &p in &saved.verified {
            if let Some(part) = m.parts.get_mut(p as usize) {
                part.verified = true;
                for b in &mut part.blocks {
                    b.done = true;
                }
            }
        }
        for &(p, b) in &saved.done_blocks {
            if let Some(block) = m
                .parts
                .get_mut(p as usize)
                .and_then(|part| part.blocks.get_mut(b as usize))
            {
                block.done = true;
            }
        }
        m
    }

    /// Progress to persist. In-flight and partial blocks are dropped: they are
    /// fetched again after a restart.
    pub(crate) fn saved(&self) -> SavedProgress {
        let mut s = SavedProgress::default();
        for (pi, part) in self.parts.iter().enumerate() {
            let pi = u32::try_from(pi).unwrap_or(u32::MAX);
            if part.verified {
                s.verified.push(pi);
                continue;
            }
            for (bi, b) in part.blocks.iter().enumerate() {
                if b.done {
                    s.done_blocks
                        .push((pi, u32::try_from(bi).unwrap_or(u32::MAX)));
                }
            }
        }
        s
    }

    /// File size.
    #[cfg(test)]
    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    /// Number of data parts.
    #[cfg(test)]
    pub(crate) fn part_count(&self) -> usize {
        self.parts.len()
    }

    /// Byte range of a part.
    pub(crate) fn part_range(&self, part: usize) -> Option<(u64, u64)> {
        self.parts.get(part).map(|p| (p.start, p.end))
    }

    /// Bytes received so far (complete blocks plus partial ones).
    pub(crate) fn completed_bytes(&self) -> u64 {
        self.parts
            .iter()
            .flat_map(|p| &p.blocks)
            .map(|b| {
                if b.done {
                    b.end - b.start
                } else {
                    b.covered_bytes()
                }
            })
            .sum()
    }

    /// One character per part: `0` missing, `1` partial, `2` downloaded
    /// (awaiting check), `3` verified.
    pub(crate) fn part_status(&self) -> String {
        self.parts
            .iter()
            .map(|p| {
                if p.verified {
                    '3'
                } else if p.all_blocks_done() {
                    '2'
                } else if p.in_progress() {
                    '1'
                } else {
                    '0'
                }
            })
            .collect()
    }

    /// How much of each part has arrived, 0–100: the bar fills as data
    /// comes in, not only when a whole 9.28 MB part is verified.
    pub(crate) fn part_fill(&self) -> Vec<u8> {
        self.parts
            .iter()
            .map(|p| {
                if p.verified {
                    return 100;
                }
                let len = (p.end - p.start).max(1);
                let got: u64 = p
                    .blocks
                    .iter()
                    .map(|b| {
                        if b.done {
                            b.end - b.start
                        } else {
                            b.covered_bytes()
                        }
                    })
                    .sum();
                // All data in but not hashed yet also reads 100: the state
                // (part_status) says it is waiting for the check.
                u8::try_from((got * 100 / len).min(100)).unwrap_or(100)
            })
            .collect()
    }

    /// Every part verified.
    pub(crate) fn is_complete(&self) -> bool {
        self.parts.iter().all(|p| p.verified)
    }

    fn peer_has(peer_parts: Option<&[bool]>, part: usize) -> bool {
        peer_parts.is_none_or(|bits| bits.get(part).copied().unwrap_or(false))
    }

    /// Does the peer (with these parts; `None` = complete) have anything we
    /// still need and nobody is fetching?
    pub(crate) fn wants_from(&self, peer_parts: Option<&[bool]>) -> bool {
        self.parts.iter().enumerate().any(|(i, p)| {
            !p.verified
                && Self::peer_has(peer_parts, i)
                && p.blocks.iter().any(|b| !b.done && b.owner.is_none())
        })
    }

    /// Assigns up to `max` free blocks to `session`, preferring parts that
    /// are already under way so they complete (and become verifiable) sooner.
    pub(crate) fn assign(
        &mut self,
        session: SessionId,
        peer_parts: Option<&[bool]>,
        max: usize,
    ) -> Vec<(u64, u64)> {
        let mut order: Vec<usize> = (0..self.parts.len())
            .filter(|&i| !self.parts[i].verified && Self::peer_has(peer_parts, i))
            .collect();
        order.sort_by_key(|&i| !self.parts[i].in_progress());
        let mut out = Vec::new();
        for i in order {
            for b in &mut self.parts[i].blocks {
                if out.len() == max {
                    return out;
                }
                if !b.done && b.owner.is_none() {
                    b.owner = Some(session);
                    b.covered.clear();
                    out.push((b.start, b.end));
                }
            }
        }
        out
    }

    /// Records data `[start, end)` received by `session` from `peer`.
    pub(crate) fn accept(
        &mut self,
        session: SessionId,
        peer: Ipv4Addr,
        start: u64,
        end: u64,
    ) -> Result<Accepted, DataError> {
        if start >= end || end > self.size {
            return Err(DataError::OutsideBlock);
        }
        let pi = usize::try_from(start / PART_SIZE).map_err(|_| DataError::OutsideBlock)?;
        let part = self.parts.get_mut(pi).ok_or(DataError::OutsideBlock)?;
        let block = part
            .blocks
            .iter_mut()
            .find(|b| b.start <= start && end <= b.end)
            .ok_or(DataError::OutsideBlock)?;
        if part.verified || block.done || block.owner != Some(session) {
            return Err(DataError::NotAssigned);
        }
        if block.covered.iter().any(|&(s, e)| start < e && s < end) {
            return Err(DataError::Overlap);
        }
        block.covered.push((start, end));
        block.covered.sort_unstable();
        // Merge adjacent ranges.
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(block.covered.len());
        for &(s, e) in &block.covered {
            match merged.last_mut() {
                Some(last) if last.1 == s => last.1 = e,
                _ => merged.push((s, e)),
            }
        }
        block.covered = merged;
        part.contributors.insert(peer);

        let block_done = block.covered.as_slice() == [(block.start, block.end)];
        if block_done {
            block.done = true;
            block.owner = None;
            block.covered.clear();
        }
        let part_ready = (block_done && part.all_blocks_done()).then_some(pi);
        Ok(Accepted {
            block_done,
            part_ready,
        })
    }

    /// Returns a session's unfinished blocks to the pool.
    pub(crate) fn release(&mut self, session: SessionId) {
        for b in self.parts.iter_mut().flat_map(|p| p.blocks.iter_mut()) {
            if b.owner == Some(session) {
                b.owner = None;
                b.covered.clear();
            }
        }
    }

    /// Records the hash check of a part. On failure the part is wiped and the
    /// peers that supplied its data are returned.
    pub(crate) fn verified(&mut self, part: usize, ok: bool) -> Vec<Ipv4Addr> {
        let Some(p) = self.parts.get_mut(part) else {
            return Vec::new();
        };
        let contributors: Vec<Ipv4Addr> = p.contributors.drain().collect();
        if ok {
            p.verified = true;
            Vec::new()
        } else {
            for b in &mut p.blocks {
                b.done = false;
                b.owner = None;
                b.covered.clear();
            }
            contributors
        }
    }

    /// Parts whose blocks are all done but which are not yet verified
    /// (e.g. after a restart).
    pub(crate) fn unverified_ready_parts(&self) -> Vec<usize> {
        self.parts
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.verified && p.all_blocks_done())
            .map(|(i, _)| i)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: Ipv4Addr = Ipv4Addr::new(9, 9, 9, 9);

    #[test]
    fn layout_follows_parts_and_blocks() {
        let m = PartMap::new(PART_SIZE + 10);
        assert_eq!(m.part_count(), 2);
        assert_eq!(m.part_range(1), Some((PART_SIZE, PART_SIZE + 10)));
        // 9 728 000 / 184 320 = 52.78 → 53 blocks in a full part.
        assert_eq!(m.parts[0].blocks.len(), 53);
        assert_eq!(m.parts[0].blocks[52].end, PART_SIZE);
    }

    #[test]
    fn happy_path_completes_a_small_file() {
        let mut m = PartMap::new(1000);
        let got = m.assign(1, None, 3);
        assert_eq!(got, [(0, 1000)]);
        assert_eq!(
            m.accept(1, IP, 0, 400).unwrap(),
            Accepted {
                block_done: false,
                part_ready: None
            }
        );
        assert_eq!(m.part_fill(), [40], "fills with the data, before verifying");
        assert_eq!(m.completed_bytes(), 400);
        let a = m.accept(1, IP, 400, 1000).unwrap();
        assert_eq!(
            a,
            Accepted {
                block_done: true,
                part_ready: Some(0)
            }
        );
        assert!(!m.is_complete());
        assert!(m.verified(0, true).is_empty());
        assert!(m.is_complete());
        assert_eq!(m.part_status(), "3");
    }

    #[test]
    fn refuses_unrequested_and_foreign_data() {
        let mut m = PartMap::new(2 * BLOCK_SIZE);
        m.assign(1, None, 1); // session 1 gets block 0
        assert_eq!(
            m.accept(2, IP, 0, 10),
            Err(DataError::NotAssigned),
            "other session"
        );
        assert_eq!(
            m.accept(1, IP, BLOCK_SIZE, BLOCK_SIZE + 10),
            Err(DataError::NotAssigned),
            "unassigned block"
        );
        assert_eq!(
            m.accept(1, IP, BLOCK_SIZE - 5, BLOCK_SIZE + 5),
            Err(DataError::OutsideBlock),
            "spans blocks"
        );
        assert_eq!(m.accept(1, IP, 0, 0), Err(DataError::OutsideBlock));
        assert_eq!(
            m.accept(1, IP, 0, 10 * BLOCK_SIZE),
            Err(DataError::OutsideBlock),
            "past the end"
        );
        m.accept(1, IP, 0, 100).unwrap();
        assert_eq!(m.accept(1, IP, 50, 150), Err(DataError::Overlap));
    }

    #[test]
    fn verified_parts_are_frozen() {
        let mut m = PartMap::new(100);
        m.assign(1, None, 1);
        m.accept(1, IP, 0, 100).unwrap();
        m.verified(0, true);
        assert_eq!(m.accept(1, IP, 0, 10), Err(DataError::NotAssigned));
        assert!(m.assign(2, None, 3).is_empty());
    }

    #[test]
    fn failed_check_wipes_part_and_names_contributors() {
        let mut m = PartMap::new(2 * BLOCK_SIZE);
        let other = Ipv4Addr::new(8, 8, 8, 8);
        m.assign(1, None, 1);
        m.assign(2, None, 1);
        m.accept(1, IP, 0, BLOCK_SIZE).unwrap();
        let a = m.accept(2, other, BLOCK_SIZE, 2 * BLOCK_SIZE).unwrap();
        assert_eq!(a.part_ready, Some(0));
        let mut bad = m.verified(0, false);
        bad.sort();
        assert_eq!(bad, [other, IP]);
        assert_eq!(m.completed_bytes(), 0);
        assert_eq!(
            m.assign(3, None, 5).len(),
            2,
            "everything is up for grabs again"
        );
    }

    #[test]
    fn release_returns_blocks() {
        let mut m = PartMap::new(3 * BLOCK_SIZE);
        assert_eq!(m.assign(1, None, 3).len(), 3);
        m.accept(1, IP, 0, 10).unwrap();
        m.release(1);
        assert_eq!(m.completed_bytes(), 0);
        assert_eq!(m.accept(1, IP, 10, 20), Err(DataError::NotAssigned));
        assert_eq!(m.assign(2, None, 3).len(), 3);
    }

    #[test]
    fn respects_peer_parts_and_prefers_started_parts() {
        let mut m = PartMap::new(3 * PART_SIZE);
        // Peer only has part 2.
        let got = m.assign(1, Some(&[false, false, true, false]), 2);
        assert!(got.iter().all(|&(s, _)| s >= 2 * PART_SIZE));
        // Next peer has everything: part 2 is under way, so it continues there.
        let got = m.assign(2, None, 1);
        assert!(got[0].0 >= 2 * PART_SIZE);
        assert!(!m.wants_from(Some(&[false, false, false, false])));
        assert!(m.wants_from(Some(&[true, false, false, false])));
    }

    #[test]
    fn saved_progress_round_trip() {
        let mut m = PartMap::new(PART_SIZE + BLOCK_SIZE);
        m.assign(1, None, 100);
        // Finish part 1 (single block) and verify it.
        m.accept(1, IP, PART_SIZE, PART_SIZE + BLOCK_SIZE).unwrap();
        m.verified(1, true);
        // Finish one block of part 0 without verifying.
        m.accept(1, IP, 0, BLOCK_SIZE).unwrap();
        let saved = m.saved();
        assert_eq!(saved.verified, [1]);
        assert_eq!(saved.done_blocks, [(0, 0)]);
        let r = PartMap::from_saved(m.size(), &saved);
        assert_eq!(r.completed_bytes(), 2 * BLOCK_SIZE);
        assert_eq!(r.part_status(), "13");
    }
}

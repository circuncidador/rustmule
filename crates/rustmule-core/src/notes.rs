//! File comments and ratings, like eMule's.
//!
//! Ours are saved in `comments.json`, sent to whoever downloads the file
//! from us (`OP_FILEDESC`), published in Kad as notes and given to the
//! server as the file's rating. Other people's arrive from the sources we
//! download from and from Kad notes searches; they are kept in memory only,
//! with caps, and are always treated as untrusted text.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use ed2k_proto::FileHash;
use ed2k_proto::peer::{MAX_RATING, clean_comment};

use crate::model::{FileComments, FileNote, NoteOrigin, RemoteNote};
use crate::persist;

/// Saved in the data folder.
pub(crate) const COMMENTS_FILE: &str = "comments.json";
/// Other people's notes kept per file.
const MAX_REMOTE_PER_FILE: usize = 100;
/// Files with other people's notes kept.
const MAX_REMOTE_FILES: usize = 5_000;
/// Files with our own notes.
const MAX_OWN: usize = 20_000;

pub(crate) struct Notes {
    data_dir: PathBuf,
    mine: Mutex<HashMap<FileHash, FileNote>>,
    /// Notes by file, each with the key that identifies its author (user
    /// hash or Kad ID), so a repeat replaces the earlier one.
    others: Mutex<HashMap<FileHash, Vec<(String, RemoteNote)>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Notes {
    pub(crate) fn load(data_dir: PathBuf) -> Self {
        let mine: HashMap<FileHash, FileNote> =
            persist::load(&data_dir, COMMENTS_FILE).unwrap_or_default();
        Self {
            data_dir,
            mine: Mutex::new(mine),
            others: Mutex::new(HashMap::new()),
        }
    }

    /// Our note, if we wrote one.
    pub(crate) fn mine(&self, hash: &FileHash) -> Option<FileNote> {
        lock(&self.mine).get(hash).cloned()
    }

    /// Every file we rated or commented, with our note.
    pub(crate) fn all_mine(&self) -> HashMap<FileHash, FileNote> {
        lock(&self.mine).clone()
    }

    /// Sets (or clears, with rating 0 and no text) our note. Returns the
    /// cleaned note.
    pub(crate) fn set_mine(
        &self,
        hash: FileHash,
        rating: u8,
        comment: &str,
    ) -> Result<Option<FileNote>, String> {
        if rating > MAX_RATING {
            return Err(format!("la valoración va de 0 a {MAX_RATING}"));
        }
        let comment = clean_comment(comment);
        let note = (rating != 0 || !comment.is_empty()).then_some(FileNote { rating, comment });
        let snapshot = {
            let mut mine = lock(&self.mine);
            match &note {
                Some(n) => {
                    if mine.len() >= MAX_OWN && !mine.contains_key(&hash) {
                        return Err("demasiados ficheros comentados".into());
                    }
                    mine.insert(hash, n.clone());
                }
                None => {
                    mine.remove(&hash);
                }
            }
            mine.clone()
        };
        persist::save_in_background(&self.data_dir, COMMENTS_FILE, snapshot);
        Ok(note)
    }

    /// Records someone else's note. Empty notes are ignored. Returns true
    /// when something changed.
    pub(crate) fn add_remote(&self, hash: FileHash, key: String, note: RemoteNote) -> bool {
        if note.rating == 0 && note.comment.is_empty() {
            return false;
        }
        let mut others = lock(&self.others);
        if others.len() >= MAX_REMOTE_FILES && !others.contains_key(&hash) {
            return false;
        }
        let list = others.entry(hash).or_default();
        if let Some(existing) = list.iter_mut().find(|(k, _)| *k == key) {
            if existing.1.rating == note.rating && existing.1.comment == note.comment {
                return false;
            }
            existing.1 = note;
            return true;
        }
        if list.len() >= MAX_REMOTE_PER_FILE {
            return false;
        }
        list.push((key, note));
        true
    }

    /// How many other people commented or rated the file.
    pub(crate) fn remote_count(&self, hash: &FileHash) -> usize {
        lock(&self.others).get(hash).map_or(0, Vec::len)
    }

    /// Everything known about a file's notes.
    pub(crate) fn comments(&self, hash: FileHash, searching: bool) -> FileComments {
        let others: Vec<RemoteNote> = lock(&self.others)
            .get(&hash)
            .map(|l| l.iter().map(|(_, n)| n.clone()).collect())
            .unwrap_or_default();
        let rated: Vec<u8> = others.iter().map(|n| n.rating).filter(|r| *r > 0).collect();
        #[expect(clippy::cast_precision_loss, reason = "a handful of ratings")]
        let average = (!rated.is_empty())
            .then(|| rated.iter().map(|r| f32::from(*r)).sum::<f32>() / rated.len() as f32);
        FileComments {
            hash,
            mine: self.mine(&hash),
            others,
            average,
            searching,
        }
    }
}

/// A note from a source we download from.
pub(crate) fn from_peer(
    nick: Option<&str>,
    name: String,
    rating: u8,
    comment: String,
    at: u64,
) -> RemoteNote {
    RemoteNote {
        origin: NoteOrigin::Peer,
        from: nick.map(str::trim).filter(|n| !n.is_empty()).map_or_else(
            || "(sin nombre)".to_owned(),
            |n| n.chars().take(64).collect(),
        ),
        name,
        rating,
        comment,
        at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rustmule-notes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn own_notes_are_validated_cleaned_and_cleared() {
        let n = Notes::load(dir("own"));
        let h = FileHash([1; 16]);
        assert!(n.set_mine(h, 6, "x").is_err());
        let note = n
            .set_mine(h, 1, "  falso\n\tno es lo que dice  ")
            .unwrap()
            .unwrap();
        assert_eq!(note.comment, "falso  no es lo que dice");
        assert_eq!(n.mine(&h), Some(note));
        assert_eq!(n.set_mine(h, 0, "   ").unwrap(), None);
        assert_eq!(n.mine(&h), None);
    }

    #[test]
    fn remote_notes_dedupe_by_author_and_average() {
        let n = Notes::load(dir("remote"));
        let h = FileHash([2; 16]);
        let note = |r, c: &str| from_peer(Some("ana"), "f".into(), r, c.into(), 0);
        assert!(n.add_remote(h, "a".into(), note(1, "fake")));
        assert!(
            !n.add_remote(h, "a".into(), note(1, "fake")),
            "same note again"
        );
        assert!(n.add_remote(h, "a".into(), note(2, "malo")), "updated");
        assert!(n.add_remote(h, "b".into(), note(4, "")));
        assert!(
            !n.add_remote(h, "c".into(), note(0, "")),
            "empty notes are ignored"
        );
        let c = n.comments(h, false);
        assert_eq!(c.others.len(), 2);
        assert_eq!(c.average, Some(3.0));
        assert_eq!(n.remote_count(&h), 2);
    }
}

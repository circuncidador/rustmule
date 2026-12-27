//! Scanning and hashing shared folders.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use ed2k_proto::FileHash;
use ed2k_proto::hash::{Ed2kDigest, Ed2kHasher};
use ed2k_proto::link::Ed2kLink;
use ed2k_proto::peer::hashset_len;
use serde::{Deserialize, Serialize};

use crate::engine::Engine;
use crate::model::{HashingProgress, SharedFileInfo};
use crate::persist;

const MAX_DEPTH: usize = 16;
const READ_BUF: usize = 1 << 20;

#[derive(Clone, Serialize, Deserialize)]
struct KnownFile {
    size: u64,
    mtime: u64,
    hash: FileHash,
    /// Part hashes, for files of more than one part. Missing in caches
    /// written before uploads: such files are hashed again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parts: Vec<FileHash>,
}

impl KnownFile {
    fn matches(&self, f: &FoundFile) -> bool {
        self.size == f.size
            && self.mtime == f.mtime
            && self.parts.len() as u64 == hashset_len(self.size)
    }
}

/// What the uploader needs to serve one shared file. Built by our own
/// scan; nothing in it comes from a peer.
#[derive(Debug)]
pub(crate) struct ServedFile {
    pub(crate) hash: FileHash,
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) mtime: u64,
    /// Part hashes (empty for single-part files).
    pub(crate) parts: Vec<FileHash>,
}

/// Shared files by hash.
pub(crate) type ServedIndex = HashMap<FileHash, Arc<ServedFile>>;

struct FoundFile {
    path: PathBuf,
    size: u64,
    mtime: u64,
}

/// Walks the shared folders, hashes new or changed files and publishes the
/// result. Runs on the blocking pool.
pub(crate) fn scan_blocking(engine: &Engine) {
    let cfg = engine.config();
    let mut roots = vec![cfg.incoming_dir.clone()];
    roots.extend(cfg.shared_dirs.iter().cloned());

    let mut found = Vec::new();
    let mut seen_roots = HashSet::new();
    for root in &roots {
        if seen_roots.insert(root.clone()) {
            walk(root, 0, &mut found);
        }
    }

    let mut known: HashMap<String, KnownFile> =
        persist::load(&cfg.data_dir, persist::KNOWN_FILES).unwrap_or_default();

    let pending: Vec<&FoundFile> = found
        .iter()
        .filter(|f| known.get(&path_key(&f.path)).is_none_or(|k| !k.matches(f)))
        .collect();

    let total = pending.len();
    for (done, f) in pending.iter().enumerate() {
        engine.set_hashing(Some(HashingProgress {
            file: display_name(&f.path),
            done,
            total,
        }));
        match hash_file(&f.path) {
            Ok(digest) => {
                let parts = if hashset_len(f.size) == 0 {
                    Vec::new()
                } else {
                    digest.parts
                };
                known.insert(
                    path_key(&f.path),
                    KnownFile {
                        size: f.size,
                        mtime: f.mtime,
                        hash: digest.file,
                        parts,
                    },
                );
            }
            Err(e) => engine.log("warn", format!("cannot hash {}: {e}", f.path.display())),
        }
    }
    if total > 0 {
        engine.set_hashing(None);
    }

    let present: HashSet<String> = found.iter().map(|f| path_key(&f.path)).collect();
    known.retain(|k, _| present.contains(k));
    persist::save_blocking(&cfg.data_dir, persist::KNOWN_FILES, &known);

    let mut seen_hashes = HashSet::new();
    let mut served = ServedIndex::new();
    let mut shared: Vec<SharedFileInfo> = found
        .iter()
        .filter_map(|f| {
            let k = known.get(&path_key(&f.path))?;
            // The same content in two places is one shared file.
            seen_hashes.insert(k.hash).then(|| {
                let name = display_name(&f.path);
                served.insert(
                    k.hash,
                    Arc::new(ServedFile {
                        hash: k.hash,
                        name: name.clone(),
                        path: f.path.clone(),
                        size: f.size,
                        mtime: f.mtime,
                        parts: k.parts.clone(),
                    }),
                );
                SharedFileInfo {
                    hash: k.hash,
                    link: Ed2kLink::File {
                        name: name.clone(),
                        size: f.size,
                        hash: k.hash,
                    }
                    .to_string(),
                    name,
                    path: f.path.display().to_string(),
                    size: f.size,
                    uploaded: 0,
                    requests: 0,
                    my_rating: 0,
                    comments: 0,
                }
            })
        })
        .collect();
    shared.sort_by_cached_key(|f| f.name.to_lowercase());
    engine.set_shared(shared, served);
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<FoundFile>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            walk(&path, depth + 1, out);
        } else if ft.is_file()
            && let Ok(meta) = entry.metadata()
            && meta.len() > 0
        {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            out.push(FoundFile {
                path,
                size: meta.len(),
                mtime,
            });
        }
    }
}

fn hash_file(path: &Path) -> io::Result<Ed2kDigest> {
    let mut file = File::open(path)?;
    let mut hasher = Ed2kHasher::new();
    let mut buf = vec![0u8; READ_BUF];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize())
}

/// Splits `path` into one of `roots` and a plain relative path (no `..`,
/// no root or prefix components).
fn under_root<'a>(roots: &'a [PathBuf], path: &'a Path) -> Option<(&'a PathBuf, &'a Path)> {
    use std::path::Component;
    let (root, rel) = roots
        .iter()
        .find_map(|r| path.strip_prefix(r).ok().map(|rel| (r, rel)))?;
    (!rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_))))
        .then_some((root, rel))
}

/// Opens a shared file to serve it.
///
/// Like deleting, the path comes from our scan and is checked again: it must
/// lie under one of `roots` and is opened through a capability handle on
/// that root, which cannot step outside it. The file must still be a regular
/// file of the size and date we hashed; otherwise we would send data that
/// does not match its hash, so it is refused (and the caller rescans).
pub(crate) fn open_for_upload(roots: &[PathBuf], file: &ServedFile) -> io::Result<File> {
    let (root, rel) = under_root(roots, &file.path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "outside shared folders"))?;
    let dir = cap_std::fs::Dir::open_ambient_dir(root, cap_std::ambient_authority())?;
    if !dir.symlink_metadata(rel)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let handle = dir.open(rel)?.into_std();
    let meta = handle.metadata()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    if !meta.is_file() || meta.len() != file.size || mtime != file.mtime {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "changed since it was hashed",
        ));
    }
    Ok(handle)
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Why a shared file could not be deleted.
#[derive(Debug)]
pub(crate) enum DeleteError {
    /// The path is not a regular file inside a shared folder.
    Outside,
    /// The folder is mounted read-only.
    ReadOnly,
    /// Any other file-system error.
    Io(io::Error),
}

/// Deletes one shared file from disk.
///
/// The path must come from our own scan, never from a request, and is
/// still checked: it has to lie under one of `roots`, be reached without
/// `..` or symlinks (the removal goes through a capability handle on the
/// root, which cannot step outside it), and be a regular file.
pub(crate) fn delete_blocking(roots: &[PathBuf], path: &Path) -> Result<(), DeleteError> {
    let (root, rel) = under_root(roots, path).ok_or(DeleteError::Outside)?;
    let dir = cap_std::fs::Dir::open_ambient_dir(root, cap_std::ambient_authority())
        .map_err(DeleteError::Io)?;
    let meta = dir.symlink_metadata(rel).map_err(DeleteError::Io)?;
    if !meta.is_file() {
        return Err(DeleteError::Outside);
    }
    dir.remove_file(rel).map_err(|e| {
        // EROFS: a folder mounted with `:ro` in docker-compose.
        if e.raw_os_error() == Some(30) {
            DeleteError::ReadOnly
        } else {
            DeleteError::Io(e)
        }
    })
}

#[cfg(test)]
mod delete_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rustmule-del-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn deletes_only_regular_files_inside_a_root() {
        let root = tmp("root");
        let outside = tmp("outside");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a.epub"), b"x").unwrap();
        std::fs::write(outside.join("victim"), b"keep").unwrap();
        let roots = vec![root.clone()];

        delete_blocking(&roots, &root.join("sub/a.epub")).unwrap();
        assert!(!root.join("sub/a.epub").exists());

        // Outside every root, through `..`, or a folder: refused.
        assert!(matches!(
            delete_blocking(&roots, &outside.join("victim")),
            Err(DeleteError::Outside)
        ));
        let sneaky = root
            .join("sub/../../")
            .join(outside.file_name().unwrap())
            .join("victim");
        assert!(matches!(
            delete_blocking(&roots, &sneaky),
            Err(DeleteError::Outside)
        ));
        assert!(matches!(
            delete_blocking(&roots, &root.join("sub")),
            Err(DeleteError::Outside)
        ));

        // A symlink inside the root pointing out: cap-std will not follow it.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
            assert!(delete_blocking(&roots, &root.join("link/victim")).is_err());
        }
        assert!(
            outside.join("victim").exists(),
            "nothing outside was touched"
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}

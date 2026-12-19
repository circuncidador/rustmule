//! Scanning and hashing shared folders.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ed2k_proto::FileHash;
use ed2k_proto::hash::Ed2kHasher;
use ed2k_proto::link::Ed2kLink;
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
}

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
        .filter(|f| {
            known
                .get(&path_key(&f.path))
                .is_none_or(|k| k.size != f.size || k.mtime != f.mtime)
        })
        .collect();

    let total = pending.len();
    for (done, f) in pending.iter().enumerate() {
        engine.set_hashing(Some(HashingProgress {
            file: display_name(&f.path),
            done,
            total,
        }));
        match hash_file(&f.path) {
            Ok(hash) => {
                known.insert(
                    path_key(&f.path),
                    KnownFile {
                        size: f.size,
                        mtime: f.mtime,
                        hash,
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
    let mut shared: Vec<SharedFileInfo> = found
        .iter()
        .filter_map(|f| {
            let k = known.get(&path_key(&f.path))?;
            // The same content in two places is one shared file.
            seen_hashes.insert(k.hash).then(|| {
                let name = display_name(&f.path);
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
                }
            })
        })
        .collect();
    shared.sort_by_cached_key(|f| f.name.to_lowercase());
    engine.set_shared(shared);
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

fn hash_file(path: &Path) -> io::Result<FileHash> {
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
    Ok(hasher.finalize().file)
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

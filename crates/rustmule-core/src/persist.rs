//! JSON files under the data folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use serde::de::DeserializeOwned;

pub(crate) const IDENTITY: &str = "identity.json";
pub(crate) const SERVERS: &str = "servers.json";
pub(crate) const DOWNLOADS: &str = "downloads.json";
pub(crate) const KNOWN_FILES: &str = "known_files.json";
pub(crate) const HISTORY: &str = "history.json";

/// Reads a JSON file; a missing or corrupt file yields `None` and a warning.
pub(crate) fn load<T: DeserializeOwned>(dir: &Path, name: &str) -> Option<T> {
    let path = dir.join(name);
    let data = match std::fs::read(&path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "could not read state file");
            return None;
        }
    };
    match serde_json::from_slice(&data) {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "ignoring corrupt state file");
            None
        }
    }
}

/// Generation counter per file: a background save that was queued earlier
/// never overwrites one queued later.
static GENERATIONS: Mutex<BTreeMap<String, (u64, u64)>> = Mutex::new(BTreeMap::new());

fn lock_generations() -> MutexGuard<'static, BTreeMap<String, (u64, u64)>> {
    GENERATIONS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reserves the next generation for `path`.
fn next_generation(path: &Path) -> u64 {
    let mut g = lock_generations();
    let entry = g.entry(path.display().to_string()).or_insert((0, 0));
    entry.0 += 1;
    entry.0
}

/// Writes a JSON file atomically (unique temp file + rename), blocking.
pub(crate) fn save_blocking<T: Serialize>(dir: &Path, name: &str, value: &T) {
    let path = dir.join(name);
    let generation = next_generation(&path);
    write_generation(&path, generation, value);
}

fn write_generation<T: Serialize>(path: &Path, generation: u64, value: &T) {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return;
    };
    let tmp: PathBuf = path.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let data = match serde_json::to_vec_pretty(value) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "could not serialise state file");
            return;
        }
    };
    if let Err(e) = std::fs::write(&tmp, data) {
        tracing::warn!(path = %path.display(), error = %e, "could not save state file");
        return;
    }
    // Rename under the lock so the newest generation always lands last.
    let mut g = lock_generations();
    let entry = g.entry(path.display().to_string()).or_insert((0, 0));
    if generation < entry.1 {
        drop(g);
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    match std::fs::rename(&tmp, path) {
        Ok(()) => entry.1 = generation,
        Err(e) => {
            drop(g);
            let _ = std::fs::remove_file(&tmp);
            tracing::warn!(path = %path.display(), error = %e, "could not save state file");
        }
    }
}

/// Serialises now and writes on the blocking pool, so callers holding no
/// lock can fire and forget.
pub(crate) fn save_in_background<T: Serialize + Send + 'static>(
    dir: &Path,
    name: &'static str,
    value: T,
) {
    let path = dir.join(name);
    let generation = next_generation(&path);
    tokio::task::spawn_blocking(move || write_generation(&path, generation, &value));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_generation_never_overwrites_newer() {
        let dir = std::env::temp_dir().join(format!("rustmule-persist-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.json");
        let old = next_generation(&path);
        let new = next_generation(&path);
        write_generation(&path, new, &2);
        write_generation(&path, old, &1);
        assert_eq!(load::<i32>(&dir, "x.json"), Some(2));
        let leftovers = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(leftovers, 1, "temp files are cleaned up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_saves_all_succeed() {
        let dir = std::env::temp_dir().join(format!("rustmule-persist-c-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::thread::scope(|s| {
            for i in 0..16 {
                let dir = &dir;
                s.spawn(move || save_blocking(dir, "y.json", &i));
            }
        });
        assert!(load::<i32>(&dir, "y.json").is_some());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

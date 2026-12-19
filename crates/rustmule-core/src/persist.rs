//! JSON files under the data folder.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

pub(crate) const IDENTITY: &str = "identity.json";
pub(crate) const SERVERS: &str = "servers.json";
pub(crate) const DOWNLOADS: &str = "downloads.json";
pub(crate) const KNOWN_FILES: &str = "known_files.json";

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

/// Writes a JSON file atomically (temp file + rename), blocking.
pub(crate) fn save_blocking<T: Serialize>(dir: &Path, name: &str, value: &T) {
    let path = dir.join(name);
    let tmp: PathBuf = dir.join(format!(".{name}.tmp"));
    let result = serde_json::to_vec_pretty(value)
        .map_err(std::io::Error::other)
        .and_then(|data| std::fs::write(&tmp, data))
        .and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(e) = result {
        tracing::warn!(path = %path.display(), error = %e, "could not save state file");
    }
}

/// Serialises now and writes on the blocking pool, so callers holding no
/// lock can fire and forget.
pub(crate) fn save_in_background<T: Serialize + Send + 'static>(
    dir: PathBuf,
    name: &'static str,
    value: T,
) {
    tokio::task::spawn_blocking(move || save_blocking(&dir, name, &value));
}

//! Folder browser for Configuración: the folders of the computer (or
//! container) where rustmule runs, so the downloads and shared folders can
//! be chosen by clicking instead of typing their path. The browser cannot do
//! it itself: it never gives a web page the real path of a folder, and
//! rustmule may be running somewhere else (Docker, another computer).
//!
//! Only folder names are listed, never files. Like the rest of the API, it
//! answers only the local network and needs the password when there is one.

use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::{Query, State};
use rustmule_core::settings::plain_path;
use rustmule_core::{Engine, EngineError};
use serde::{Deserialize, Serialize};

use crate::api::{ApiError, ApiResult};

/// Most folders returned for one folder.
const MAX_ENTRIES: usize = 2000;

#[derive(Deserialize)]
pub(crate) struct FolderQuery {
    path: Option<String>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct Folder {
    name: String,
    path: String,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FolderList {
    /// The folder listed; `None` for the starting places.
    path: Option<String>,
    /// One level up; `None` at the top (go back to the starting places).
    parent: Option<String>,
    folders: Vec<Folder>,
    /// More than [`MAX_ENTRIES`] folders: the rest were left out.
    truncated: bool,
}

/// `GET /api/folders[?path=…]`: the starting places, or the subfolders of
/// `path`.
pub(crate) async fn list(
    State(engine): State<Engine>,
    Query(q): Query<FolderQuery>,
) -> ApiResult<Json<FolderList>> {
    let incoming = engine.incoming_dir();
    let result =
        tokio::task::spawn_blocking(move || match q.path.filter(|p| !p.trim().is_empty()) {
            None => Ok(places(&incoming)),
            Some(p) => subfolders(Path::new(p.trim())),
        })
        .await
        .map_err(|e| ApiError(EngineError::InvalidInput(e.to_string())))?;
    result
        .map(Json)
        .map_err(|e| ApiError(EngineError::InvalidInput(e)))
}

fn folder(name: impl Into<String>, path: &Path) -> Folder {
    Folder {
        name: name.into(),
        path: plain_path(path).display().to_string(),
    }
}

/// Where to start: the disks on Windows; elsewhere the root, the usual
/// mount points that exist (Docker volumes, removable disks) and home. The
/// current downloads folder first, everywhere.
fn places(incoming: &Path) -> FolderList {
    let mut folders = Vec::new();
    if incoming.is_dir() {
        folders.push(folder("Carpeta de descargas actual", incoming));
    }
    if cfg!(windows) {
        // C: to Z:. A: and B: are floppy drives, slow to ask.
        for letter in b'C'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if root.is_dir() {
                folders.push(folder(format!("Disco {}:", letter as char), &root));
            }
        }
    } else {
        folders.push(folder("/", Path::new("/")));
        let home = std::env::var_os("HOME").map(PathBuf::from);
        for p in ["/data", "/shared", "/media", "/mnt", "/srv"]
            .into_iter()
            .map(PathBuf::from)
            .chain(home)
        {
            if p.is_dir() && p != Path::new("/") {
                let name = p.display().to_string();
                folders.push(folder(name, &p));
            }
        }
    }
    FolderList {
        path: None,
        parent: None,
        folders,
        truncated: false,
    }
}

/// Hidden and system folders are left out ("$RECYCLE.BIN", ".cache"…).
fn hidden(name: &str, meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        if meta.file_attributes() & (HIDDEN | SYSTEM) != 0 {
            return true;
        }
    }
    #[cfg(not(windows))]
    let _ = meta;
    name.starts_with('.') || name.starts_with('$')
}

fn subfolders(raw: &Path) -> Result<FolderList, String> {
    if !raw.is_absolute() {
        return Err(format!("«{}» no es una ruta completa", raw.display()));
    }
    let dir = raw
        .canonicalize()
        .map_err(|_| format!("«{}» no existe", raw.display()))?;
    let entries = std::fs::read_dir(&dir).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            format!("rustmule no tiene permiso para ver «{}»", raw.display())
        } else {
            format!("no se puede abrir «{}»: {e}", raw.display())
        }
    })?;
    let mut folders = Vec::new();
    let mut truncated = false;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // Follows links: a link to a folder is a folder here.
        let Ok(meta) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if !meta.is_dir() || hidden(&name, &meta) {
            continue;
        }
        if folders.len() == MAX_ENTRIES {
            truncated = true;
            break;
        }
        folders.push(folder(name, &entry.path()));
    }
    folders.sort_by_key(|f| f.name.to_lowercase());
    Ok(FolderList {
        path: Some(plain_path(&dir).display().to_string()),
        parent: dir.parent().map(|p| plain_path(p).display().to_string()),
        folders,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_visible_folders_sorted() {
        let root = std::env::temp_dir().join(format!("rustmule-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["beta", "Alfa", ".oculta", "gamma"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("fichero.txt"), b"x").unwrap();

        let list = subfolders(&root).unwrap();
        let names: Vec<_> = list.folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Alfa", "beta", "gamma"]);
        let canon = root.canonicalize().unwrap();
        assert_eq!(list.path.as_deref(), Some(&*canon.display().to_string()));
        assert_eq!(
            list.parent.as_deref(),
            Some(&*canon.parent().unwrap().display().to_string())
        );
        assert_eq!(
            list.folders[0].path,
            canon.join("Alfa").display().to_string()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_relative_and_missing_paths() {
        assert!(subfolders(Path::new("relativa")).is_err());
        assert!(subfolders(Path::new("/no/existe/rustmule")).is_err());
    }

    #[test]
    fn starts_with_the_downloads_folder() {
        let dir = std::env::temp_dir();
        let p = places(&dir);
        assert_eq!(p.folders[0].name, "Carpeta de descargas actual");
        assert!(p.path.is_none() && p.parent.is_none());
    }
}

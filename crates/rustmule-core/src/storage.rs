//! Confined file storage for downloads.
//!
//! Every file operation goes through a [`cap_std::fs::Dir`] opened once at
//! start for the temp and incoming folders. A `Dir` is a capability: paths are
//! resolved inside it and the OS-level lookup refuses `..`, absolute paths and
//! symlinks that lead outside, so no name — ours or a peer's — can touch
//! anything beyond those two folders.
//!
//! On top of that, names from the network never become paths directly:
//! - partial downloads are `<HASH>.part` (hex from a typed 16-byte hash);
//! - the final name is sanitised by [`safe_file_name`] and must be a single
//!   path component, else we fall back to the hash.
//! - files are created with owner read/write only, never executable.

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use ed2k_proto::FileHash;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Longest final file name in bytes (most file systems allow 255).
const MAX_NAME_BYTES: usize = 200;

/// Windows device names that cannot be used as file names (with any
/// extension). We avoid them everywhere so files stay portable.
const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Handles to the two folders downloads may touch. The downloads folder
/// can be changed while running ([`Storage::set_incoming`]).
pub(crate) struct Storage {
    temp: Dir,
    incoming: std::sync::RwLock<Dir>,
}

impl std::fmt::Debug for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Storage(..)")
    }
}

/// Turns an untrusted name into a safe single path component, or `None` if
/// nothing usable is left.
#[must_use]
pub(crate) fn safe_file_name(name: &str) -> Option<String> {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            // Bidi overrides can disguise extensions ("txt.exe" shown as "exe.txt").
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => '_',
            c => c,
        })
        .collect();
    out = out
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .trim()
        .to_owned();
    if out.is_empty() || out == "." || out == ".." {
        return None;
    }
    let stem = out
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    if RESERVED_NAMES.contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    if out.len() > MAX_NAME_BYTES {
        // Keep the extension when shortening.
        let ext = out
            .rfind('.')
            .map(|i| out[i..].to_owned())
            .filter(|e| e.len() <= 16);
        let keep = MAX_NAME_BYTES - ext.as_ref().map_or(0, String::len);
        let mut cut = keep;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        if let Some(ext) = ext {
            out.push_str(&ext);
        }
    }
    // Belt and braces: a single, normal component.
    let mut comps = Path::new(&out).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Some(out),
        _ => None,
    }
}

fn part_name(hash: &FileHash) -> String {
    format!("{}.part", hash.to_hex())
}

fn meta_name(hash: &FileHash) -> String {
    format!("{}.part.json", hash.to_hex())
}

fn private_file() -> OpenOptions {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut o = OpenOptions::new();
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o
}

impl Storage {
    /// Opens (creating if needed) the temp and incoming folders.
    pub(crate) fn open(temp: &Path, incoming: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(temp)?;
        std::fs::create_dir_all(incoming)?;
        Ok(Self {
            temp: Dir::open_ambient_dir(temp, ambient_authority())?,
            incoming: std::sync::RwLock::new(Dir::open_ambient_dir(incoming, ambient_authority())?),
        })
    }

    /// Opens a new downloads folder. Use it with [`Storage::set_incoming`].
    pub(crate) fn open_incoming(path: &Path) -> io::Result<Dir> {
        std::fs::create_dir_all(path)?;
        Dir::open_ambient_dir(path, ambient_authority())
    }

    /// From now on, finished downloads go to `dir`. What was already there
    /// stays in the old folder.
    pub(crate) fn set_incoming(&self, dir: Dir) {
        *self
            .incoming
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = dir;
    }

    /// The current downloads folder. A copy of the handle, so a long copy
    /// never holds the lock.
    fn incoming(&self) -> io::Result<Dir> {
        self.incoming
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .try_clone()
    }

    /// Opens the partial file for a download, creating it with `size` bytes
    /// (sparse) if it does not exist.
    pub(crate) fn open_part(&self, hash: &FileHash, size: u64) -> io::Result<std::fs::File> {
        let name = part_name(hash);
        let mut opts = private_file();
        opts.read(true).write(true).create(true);
        let file = self.temp.open_with(&name, &opts)?;
        // Refuse anything that is not a regular file (e.g. a planted FIFO).
        let meta = self.temp.symlink_metadata(&name)?;
        if !meta.is_file() {
            return Err(io::Error::other("partial file is not a regular file"));
        }
        let file = file.into_std();
        if file.metadata()?.len() != size {
            file.set_len(size)?;
        }
        Ok(file)
    }

    /// Writes `data` at `offset` into an open partial file.
    pub(crate) fn write_at(file: &mut std::fs::File, offset: u64, data: &[u8]) -> io::Result<()> {
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(data)
    }

    /// Reads `len` bytes at `offset`.
    pub(crate) fn read_at(
        file: &mut std::fs::File,
        offset: u64,
        len: usize,
    ) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; len];
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// Saves download metadata next to the partial file.
    pub(crate) fn save_meta<T: Serialize>(&self, hash: &FileHash, meta: &T) -> io::Result<()> {
        let data = serde_json::to_vec(meta).map_err(io::Error::other)?;
        let tmp = format!(".{}.tmp", meta_name(hash));
        let mut opts = private_file();
        opts.write(true).create(true).truncate(true);
        let mut f = self.temp.open_with(&tmp, &opts)?;
        f.write_all(&data)?;
        f.sync_data()?;
        self.temp.rename(&tmp, &self.temp, meta_name(hash))
    }

    /// Loads download metadata, if any.
    pub(crate) fn load_meta<T: DeserializeOwned>(&self, hash: &FileHash) -> Option<T> {
        let data = self.temp.read(meta_name(hash)).ok()?;
        serde_json::from_slice(&data).ok()
    }

    /// Deletes the partial file and its metadata (cancelled download).
    pub(crate) fn remove_part(&self, hash: &FileHash) {
        let _ = self.temp.remove_file(part_name(hash));
        let _ = self.temp.remove_file(meta_name(hash));
    }

    /// Moves a finished download into incoming under a safe, unused name and
    /// returns that name.
    pub(crate) fn finalize(&self, hash: &FileHash, wanted_name: &str) -> io::Result<String> {
        let base = safe_file_name(wanted_name).unwrap_or_else(|| hash.to_hex());
        let (stem, ext) = match base.rfind('.') {
            Some(i) if i > 0 => (base[..i].to_owned(), base[i..].to_owned()),
            _ => (base.clone(), String::new()),
        };

        let incoming = self.incoming()?;
        for n in 0..1000u32 {
            let candidate = if n == 0 {
                base.clone()
            } else {
                format!("{stem} ({n}){ext}")
            };
            if incoming.symlink_metadata(&candidate).is_ok() {
                continue;
            }
            match self.temp.rename(part_name(hash), &incoming, &candidate) {
                Ok(()) => {
                    let _ = self.temp.remove_file(meta_name(hash));
                    return Ok(candidate);
                }
                // Different file systems (separate Docker volumes): copy.
                Err(e) if is_cross_device(&e) => {
                    self.copy_into(&incoming, hash, &candidate)?;
                    self.remove_part(hash);
                    return Ok(candidate);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("no free file name in incoming"))
    }

    /// Opens a finished file in incoming for reading. Only a plain file
    /// directly in incoming: no subfolders, nothing outside it, no links.
    pub(crate) fn open_completed(&self, name: &str) -> io::Result<std::fs::File> {
        if safe_file_name(name).as_deref() != Some(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a plain file name",
            ));
        }
        let incoming = self.incoming()?;
        if !incoming.symlink_metadata(name)?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "not a regular file",
            ));
        }
        Ok(incoming.open(name)?.into_std())
    }

    fn copy_into(&self, incoming: &Dir, hash: &FileHash, name: &str) -> io::Result<()> {
        let mut src = self.temp.open(part_name(hash))?;
        let mut opts = private_file();
        opts.write(true).create_new(true);
        let mut dst = incoming.open_with(name, &opts)?;
        io::copy(&mut src, &mut dst)?;
        dst.sync_all()
    }

    /// Free space in the temp folder, in bytes, if the platform tells us.
    pub(crate) fn temp_free_space(temp_path: &Path) -> Option<u64> {
        free_space(temp_path)
    }
}

fn is_cross_device(e: &io::Error) -> bool {
    // EXDEV on Unix, ERROR_NOT_SAME_DEVICE on Windows.
    e.kind() == io::ErrorKind::CrossesDevices
}

#[cfg(unix)]
fn free_space(path: &Path) -> Option<u64> {
    let st = rustix::fs::statvfs(path).ok()?;
    st.f_bavail.checked_mul(st.f_frsize)
}

#[cfg(not(unix))]
fn free_space(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rustmule-storage-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn sanitizes_hostile_names() {
        assert_eq!(
            safe_file_name("../../etc/passwd").as_deref(),
            Some("_.._etc_passwd")
        );
        assert_eq!(
            safe_file_name("/etc/shadow").as_deref(),
            Some("_etc_shadow")
        );
        assert_eq!(
            safe_file_name("..\\..\\Windows\\win.ini").as_deref(),
            Some("_.._Windows_win.ini")
        );
        assert_eq!(
            safe_file_name("C:\\boot.ini").as_deref(),
            Some("C__boot.ini")
        );
        assert_eq!(safe_file_name(".bashrc").as_deref(), Some("bashrc"));
        assert_eq!(safe_file_name("..").as_deref(), None);
        assert_eq!(safe_file_name("   ").as_deref(), None);
        assert_eq!(safe_file_name("CON.txt").as_deref(), Some("_CON.txt"));
        assert_eq!(
            safe_file_name("song\u{202E}3pm.exe").as_deref(),
            Some("song_3pm.exe")
        );
        assert_eq!(safe_file_name("a\nb\0c").as_deref(), Some("a_b_c"));
        let long = format!("{}.mkv", "x".repeat(400));
        let s = safe_file_name(&long).unwrap();
        assert!(s.len() <= MAX_NAME_BYTES && s.ends_with(".mkv"));
    }

    #[test]
    fn part_write_finalize_and_collisions() {
        let root = temp_root("finalize");
        let st = Storage::open(&root.join("temp"), &root.join("incoming")).unwrap();
        let hash = FileHash([0xAA; 16]);
        let mut f = st.open_part(&hash, 10).unwrap();
        Storage::write_at(&mut f, 0, b"0123456789").unwrap();
        drop(f);
        let name = st.finalize(&hash, "../evil.txt").unwrap();
        assert_eq!(name, "_evil.txt");
        assert_eq!(
            std::fs::read(root.join("incoming").join(&name)).unwrap(),
            b"0123456789"
        );
        assert!(!root.join("evil.txt").exists());

        // Same name again gets a counter.
        let mut f = st.open_part(&hash, 3).unwrap();
        Storage::write_at(&mut f, 0, b"abc").unwrap();
        drop(f);
        assert_eq!(st.finalize(&hash, "../evil.txt").unwrap(), "_evil (1).txt");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn open_completed_reads_only_plain_files_in_incoming() {
        use std::io::Read;
        let root = temp_root("completed");
        let st = Storage::open(&root.join("temp"), &root.join("incoming")).unwrap();
        std::fs::write(root.join("incoming").join("vídeo & 100%.mkv"), b"film").unwrap();
        std::fs::write(root.join("secret.txt"), b"secret").unwrap();
        std::fs::create_dir_all(root.join("incoming").join("dir")).unwrap();

        let mut s = String::new();
        st.open_completed("vídeo & 100%.mkv")
            .unwrap()
            .read_to_string(&mut s)
            .unwrap();
        assert_eq!(s, "film");
        for bad in ["../secret.txt", "dir", "dir/x", "", "missing.mkv"] {
            assert!(st.open_completed(bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                root.join("secret.txt"),
                root.join("incoming").join("link.txt"),
            )
            .unwrap();
            assert!(
                st.open_completed("link.txt").is_err(),
                "must not follow links"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn planted_symlink_cannot_escape() {
        let root = temp_root("symlink");
        let outside = root.join("outside.txt");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&outside, b"secret").unwrap();
        let st = Storage::open(&root.join("temp"), &root.join("incoming")).unwrap();
        let hash = FileHash([0xBB; 16]);
        // Someone with access to temp plants a symlink where our part file goes.
        std::os::unix::fs::symlink(&outside, root.join("temp").join(part_name(&hash))).unwrap();
        assert!(
            st.open_part(&hash, 100).is_err(),
            "must not follow the symlink"
        );
        assert_eq!(
            std::fs::read(&outside).unwrap(),
            b"secret",
            "outside file untouched"
        );

        // A symlinked directory inside incoming must not be followed either.
        std::os::unix::fs::symlink(&root, root.join("incoming").join("link")).unwrap();
        assert!(st.incoming().unwrap().open("link/outside.txt").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn meta_round_trip() {
        let root = temp_root("meta");
        let st = Storage::open(&root.join("temp"), &root.join("incoming")).unwrap();
        let hash = FileHash([0xCC; 16]);
        st.save_meta(&hash, &vec![1u32, 2, 3]).unwrap();
        assert_eq!(st.load_meta::<Vec<u32>>(&hash), Some(vec![1, 2, 3]));
        st.remove_part(&hash);
        assert_eq!(st.load_meta::<Vec<u32>>(&hash), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}

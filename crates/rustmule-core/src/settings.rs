//! Settings the user can change from the web UI.
//!
//! Precedence: built-in defaults < `settings.json` (saved from the UI) <
//! environment variables. Anything the environment sets is *locked*: the UI
//! shows it but cannot change it, so the security policy in
//! `docker-compose.yml` (mandatory obfuscation, the VPN-forwarded port) cannot
//! be weakened from a browser.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{Config, ObfuscationMode};

/// File under the data folder.
pub(crate) const SETTINGS_FILE: &str = "settings.json";

/// Allowed ranges, also sent to the UI.
pub const NICK_MAX_CHARS: usize = 32;
/// Lowest peer port (no privileged ports).
pub const PORT_MIN: u16 = 1024;
/// Outgoing peer connections.
pub const MAX_CONNECTIONS_RANGE: (usize, usize) = (1, 200);
/// Sessions per download.
pub const SESSIONS_PER_FILE_RANGE: (usize, usize) = (1, 20);
/// Extra shared folders.
pub const MAX_SHARED_DIRS: usize = 20;
/// Upload limit in KiB/s (0 = no limit).
pub const UPLOAD_LIMIT_RANGE: (u32, u32) = (0, 100_000);
/// Upload slots.
pub const UPLOAD_SLOTS_RANGE: (usize, usize) = (1, 20);

/// Places we never share, even if mounted.
const FORBIDDEN_ROOTS: &[&str] = &[
    "/", "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/root", "/run", "/sbin",
    "/sys", "/usr", "/var",
];

/// Current values of the editable settings.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Nickname.
    pub nickname: String,
    /// Connect on start and reconnect when the server drops us.
    pub auto_connect: bool,
    /// Peer TCP port.
    pub tcp_port: u16,
    /// Obfuscation policy.
    pub obfuscation: ObfuscationMode,
    /// New user hash on every start.
    pub rotate_user_hash: bool,
    /// Share completed files (announce and serve them).
    pub share_files: bool,
    /// Upload limit in KiB/s, 0 for none.
    pub upload_limit_kbps: u32,
    /// Clients uploading at once.
    pub upload_slots: usize,
    /// Extra shared folders.
    pub shared_dirs: Vec<String>,
    /// Finished downloads.
    pub incoming_dir: String,
    /// Outgoing peer connections.
    pub max_peer_connections: usize,
    /// Sessions per download.
    pub max_sessions_per_file: usize,
    /// Keep an audit log.
    pub audit_log: bool,
    /// Verbose audit log.
    pub audit_verbose: bool,
    /// Join the Kad network.
    pub kad_enabled: bool,
    /// Open the ports on the router with UPnP.
    pub upnp: bool,
}

/// A change request: only the fields present are touched. Also the format of
/// `settings.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsUpdate {
    /// Nickname.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    /// Auto-connect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_connect: Option<bool>,
    /// Peer port.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tcp_port: Option<u16>,
    /// Obfuscation policy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obfuscation: Option<ObfuscationMode>,
    /// Rotate user hash.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotate_user_hash: Option<bool>,
    /// Share completed files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_files: Option<bool>,
    /// Before uploads existed: "announce to the server", off by default.
    /// Still accepted so an old `settings.json` loads, and ignored so that
    /// sharing starts on as the new default.
    #[serde(default, skip_serializing)]
    pub announce_shared: Option<bool>,
    /// Upload limit in KiB/s.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upload_limit_kbps: Option<u32>,
    /// Upload slots.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upload_slots: Option<usize>,
    /// Extra shared folders.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_dirs: Option<Vec<String>>,
    /// Finished downloads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incoming_dir: Option<String>,
    /// Outgoing peer connections.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_peer_connections: Option<usize>,
    /// Sessions per download.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_sessions_per_file: Option<usize>,
    /// Keep an audit log.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audit_log: Option<bool>,
    /// Verbose audit log.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audit_verbose: Option<bool>,
    /// Join the Kad network.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kad_enabled: Option<bool>,
    /// Open the ports on the router with UPnP.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upnp: Option<bool>,
}

/// Fixed paths, shown read-only.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FixedSettings {
    /// Data folder.
    pub data_dir: String,
    /// Incoming folder.
    pub incoming_dir: String,
    /// Temp folder.
    pub temp_dir: String,
    /// Interface that must be up.
    pub require_interface: Option<String>,
    /// The peer port comes from the VPN.
    pub port_from_vpn: bool,
}

/// Limits for the UI's inputs.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsLimits {
    /// Longest nickname.
    pub nick_max_chars: usize,
    /// Lowest port.
    pub port_min: u16,
    /// Connection range.
    pub max_connections: (usize, usize),
    /// Sessions-per-file range.
    pub sessions_per_file: (usize, usize),
    /// Most shared folders.
    pub max_shared_dirs: usize,
    /// Upload limit range, KiB/s.
    pub upload_limit: (u32, u32),
    /// Upload slots range.
    pub upload_slots: (usize, usize),
}

/// What `GET /api/settings` returns.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    /// Current values.
    pub values: Settings,
    /// Fields fixed by the environment.
    pub locked: Vec<&'static str>,
    /// Fields whose new value applies after a restart.
    pub restart_required: Vec<&'static str>,
    /// Read-only values.
    pub fixed: FixedSettings,
    /// Input limits.
    pub limits: SettingsLimits,
}

impl Settings {
    pub(crate) fn from_config(c: &Config) -> Self {
        Self {
            nickname: c.nickname.clone(),
            auto_connect: c.auto_connect,
            tcp_port: c.tcp_port,
            obfuscation: c.obfuscation,
            rotate_user_hash: c.rotate_user_hash,
            share_files: c.share_files,
            upload_limit_kbps: c.upload_limit_kbps,
            upload_slots: c.upload_slots,
            shared_dirs: c
                .shared_dirs
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
            incoming_dir: c.incoming_dir.display().to_string(),
            max_peer_connections: c.max_peer_connections,
            max_sessions_per_file: c.max_sessions_per_file,
            audit_log: c.audit_log,
            audit_verbose: c.audit_verbose,
            kad_enabled: c.kad_enabled,
            upnp: c.upnp,
        }
    }
}

impl SettingsUpdate {
    /// Names of the fields present.
    pub(crate) fn fields(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        let mut push = |present: bool, name| {
            if present {
                v.push(name);
            }
        };
        push(self.nickname.is_some(), "nickname");
        push(self.auto_connect.is_some(), "autoConnect");
        push(self.tcp_port.is_some(), "tcpPort");
        push(self.obfuscation.is_some(), "obfuscation");
        push(self.rotate_user_hash.is_some(), "rotateUserHash");
        push(self.share_files.is_some(), "shareFiles");
        push(self.upload_limit_kbps.is_some(), "uploadLimitKbps");
        push(self.upload_slots.is_some(), "uploadSlots");
        push(self.shared_dirs.is_some(), "sharedDirs");
        push(self.incoming_dir.is_some(), "incomingDir");
        push(self.max_peer_connections.is_some(), "maxPeerConnections");
        push(self.max_sessions_per_file.is_some(), "maxSessionsPerFile");
        push(self.audit_log.is_some(), "auditLog");
        push(self.audit_verbose.is_some(), "auditVerbose");
        push(self.kad_enabled.is_some(), "kadEnabled");
        push(self.upnp.is_some(), "upnp");
        v
    }

    /// Drops the fields `cfg` locks (used when loading `settings.json`).
    pub(crate) fn without_locked(mut self, cfg: &Config) -> Self {
        let l = |f: &str| cfg.locked.contains(f);
        if l("nickname") {
            self.nickname = None;
        }
        if l("autoConnect") {
            self.auto_connect = None;
        }
        if l("tcpPort") {
            self.tcp_port = None;
        }
        if l("obfuscation") {
            self.obfuscation = None;
        }
        if l("rotateUserHash") {
            self.rotate_user_hash = None;
        }
        if l("shareFiles") {
            self.share_files = None;
        }
        if l("uploadLimitKbps") {
            self.upload_limit_kbps = None;
        }
        if l("uploadSlots") {
            self.upload_slots = None;
        }
        if l("sharedDirs") {
            self.shared_dirs = None;
        }
        if l("incomingDir") {
            self.incoming_dir = None;
        }
        if l("maxPeerConnections") {
            self.max_peer_connections = None;
        }
        if l("maxSessionsPerFile") {
            self.max_sessions_per_file = None;
        }
        if l("auditLog") {
            self.audit_log = None;
        }
        if l("auditVerbose") {
            self.audit_verbose = None;
        }
        if l("kadEnabled") {
            self.kad_enabled = None;
        }
        if l("upnp") {
            self.upnp = None;
        }
        self
    }

    /// Checks every present field and normalises it (trimmed nickname,
    /// canonical folder paths).
    pub(crate) fn validate(mut self, cfg: &Config) -> Result<Self, String> {
        if let Some(n) = &self.nickname {
            let n = n.trim();
            if n.is_empty() || n.chars().count() > NICK_MAX_CHARS {
                return Err(format!(
                    "el nick debe tener entre 1 y {NICK_MAX_CHARS} caracteres"
                ));
            }
            if n.chars().any(char::is_control) {
                return Err("el nick no puede tener caracteres de control".into());
            }
            self.nickname = Some(n.to_owned());
        }
        if let Some(p) = self.tcp_port
            && p < PORT_MIN
        {
            return Err(format!("el puerto debe estar entre {PORT_MIN} y 65535"));
        }
        if let Some(n) = self.max_peer_connections
            && !(MAX_CONNECTIONS_RANGE.0..=MAX_CONNECTIONS_RANGE.1).contains(&n)
        {
            return Err(format!(
                "las conexiones deben estar entre {} y {}",
                MAX_CONNECTIONS_RANGE.0, MAX_CONNECTIONS_RANGE.1
            ));
        }
        if let Some(n) = self.max_sessions_per_file
            && !(SESSIONS_PER_FILE_RANGE.0..=SESSIONS_PER_FILE_RANGE.1).contains(&n)
        {
            return Err(format!(
                "las fuentes simultáneas por descarga deben estar entre {} y {}",
                SESSIONS_PER_FILE_RANGE.0, SESSIONS_PER_FILE_RANGE.1
            ));
        }
        if let Some(n) = self.upload_limit_kbps
            && !(UPLOAD_LIMIT_RANGE.0..=UPLOAD_LIMIT_RANGE.1).contains(&n)
        {
            return Err(format!(
                "el límite de subida debe estar entre {} y {} KB/s (0 = sin límite)",
                UPLOAD_LIMIT_RANGE.0, UPLOAD_LIMIT_RANGE.1
            ));
        }
        if let Some(n) = self.upload_slots
            && !(UPLOAD_SLOTS_RANGE.0..=UPLOAD_SLOTS_RANGE.1).contains(&n)
        {
            return Err(format!(
                "las conexiones de subida deben estar entre {} y {}",
                UPLOAD_SLOTS_RANGE.0, UPLOAD_SLOTS_RANGE.1
            ));
        }
        if let Some(dirs) = &self.shared_dirs {
            if dirs.len() > MAX_SHARED_DIRS {
                return Err(format!("como mucho {MAX_SHARED_DIRS} carpetas compartidas"));
            }
            let mut out: Vec<String> = Vec::new();
            for d in dirs {
                let canon = validate_shared_dir(d, cfg)?;
                if !out.contains(&canon) {
                    out.push(canon);
                }
            }
            self.shared_dirs = Some(out);
        }
        if let Some(d) = &self.incoming_dir {
            self.incoming_dir = Some(validate_incoming_dir(d, cfg)?);
        }
        Ok(self)
    }

    /// Writes the present fields into `cfg`.
    pub(crate) fn apply(&self, cfg: &mut Config) {
        if let Some(v) = &self.nickname {
            cfg.nickname.clone_from(v);
        }
        if let Some(v) = self.auto_connect {
            cfg.auto_connect = v;
        }
        if let Some(v) = self.tcp_port {
            cfg.tcp_port = v;
        }
        if let Some(v) = self.obfuscation {
            cfg.obfuscation = v;
        }
        if let Some(v) = self.rotate_user_hash {
            cfg.rotate_user_hash = v;
        }
        if let Some(v) = self.share_files {
            cfg.share_files = v;
        }
        if let Some(v) = self.upload_limit_kbps {
            cfg.upload_limit_kbps = v;
        }
        if let Some(v) = self.upload_slots {
            cfg.upload_slots = v;
        }
        if let Some(v) = &self.shared_dirs {
            cfg.shared_dirs = v.iter().map(PathBuf::from).collect();
        }
        if let Some(v) = &self.incoming_dir {
            cfg.incoming_dir = PathBuf::from(v);
        }
        if let Some(v) = self.max_peer_connections {
            cfg.max_peer_connections = v;
        }
        if let Some(v) = self.max_sessions_per_file {
            cfg.max_sessions_per_file = v;
        }
        if let Some(v) = self.audit_log {
            cfg.audit_log = v;
        }
        if let Some(v) = self.audit_verbose {
            cfg.audit_verbose = v;
        }
        if let Some(v) = self.kad_enabled {
            cfg.kad_enabled = v;
        }
        if let Some(v) = self.upnp {
            cfg.upnp = v;
        }
    }

    /// Fills absent fields from `other` (newer wins).
    pub(crate) fn merged_over(self, base: Self) -> Self {
        Self {
            nickname: self.nickname.or(base.nickname),
            auto_connect: self.auto_connect.or(base.auto_connect),
            tcp_port: self.tcp_port.or(base.tcp_port),
            obfuscation: self.obfuscation.or(base.obfuscation),
            rotate_user_hash: self.rotate_user_hash.or(base.rotate_user_hash),
            share_files: self.share_files.or(base.share_files),
            announce_shared: None,
            upload_limit_kbps: self.upload_limit_kbps.or(base.upload_limit_kbps),
            upload_slots: self.upload_slots.or(base.upload_slots),
            shared_dirs: self.shared_dirs.or(base.shared_dirs),
            incoming_dir: self.incoming_dir.or(base.incoming_dir),
            max_peer_connections: self.max_peer_connections.or(base.max_peer_connections),
            max_sessions_per_file: self.max_sessions_per_file.or(base.max_sessions_per_file),
            audit_log: self.audit_log.or(base.audit_log),
            audit_verbose: self.audit_verbose.or(base.audit_verbose),
            kad_enabled: self.kad_enabled.or(base.kad_enabled),
            upnp: self.upnp.or(base.upnp),
        }
    }
}

/// Without Windows' `\\?\` prefix, which `canonicalize` adds there: the
/// same folder, written the way people know it.
#[must_use]
pub fn plain_path(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// An existing folder, as an absolute canonical path without `\\?\`.
fn existing_dir(raw: &str) -> Result<PathBuf, String> {
    let path = Path::new(raw);
    if raw.is_empty() || !path.is_absolute() {
        return Err(format!(
            "«{raw}»: usa una ruta completa (pulsa «Elegir» para buscar la carpeta)"
        ));
    }
    let canon = path.canonicalize().map_err(|_| {
        if cfg!(windows) {
            format!("«{raw}»: la carpeta no existe")
        } else {
            format!(
                "«{raw}»: la carpeta no existe (con Docker, ¿la has montado en docker-compose?)"
            )
        }
    })?;
    if !canon.is_dir() {
        return Err(format!("«{raw}» no es una carpeta"));
    }
    Ok(plain_path(&canon))
}

/// System locations: never shared nor used for downloads.
fn is_system_dir(p: &Path) -> bool {
    // A whole drive or the root of the file system.
    if p.parent().is_none() {
        return true;
    }
    if FORBIDDEN_ROOTS.iter().any(|r| p == Path::new(r))
        || ["/proc", "/sys", "/dev", "/etc", "/root", "/boot"]
            .iter()
            .any(|r| p.starts_with(r))
    {
        return true;
    }
    if cfg!(windows) {
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        let here = lower(p);
        return [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
        ]
        .iter()
        .filter_map(std::env::var_os)
        .map(|v| lower(Path::new(&v)))
        .any(|sys| here == sys || here.starts_with(&format!("{sys}\\")));
    }
    false
}

/// `canon` must not contain, nor be inside, the data or temp folders:
/// that would expose settings or half-downloaded files.
fn clear_of_private_dirs(raw: &str, canon: &Path, cfg: &Config) -> Result<(), String> {
    for (what, p) in [
        ("de configuración", &cfg.data_dir),
        ("temporal", &cfg.temp_dir),
    ] {
        let p = plain_path(&p.canonicalize().unwrap_or_else(|_| p.clone()));
        if p.starts_with(canon) || canon.starts_with(&p) {
            return Err(format!(
                "«{raw}» incluye la carpeta {what} de rustmule o está dentro de ella"
            ));
        }
    }
    Ok(())
}

/// A shared folder must exist, be a directory, not be a system location,
/// and stay clear of the data and temp folders.
fn validate_shared_dir(raw: &str, cfg: &Config) -> Result<String, String> {
    let raw = raw.trim();
    let canon = existing_dir(raw)?;
    if is_system_dir(&canon) {
        return Err(format!("«{raw}» es una carpeta del sistema"));
    }
    clear_of_private_dirs(raw, &canon, cfg)?;
    Ok(canon.display().to_string())
}

/// The downloads folder: like a shared folder (it is shared), and rustmule
/// must be able to write in it. On Windows the service runs as "Local
/// Service", which cannot write in, for example, your user folder.
pub(crate) fn validate_incoming_dir(raw: &str, cfg: &Config) -> Result<String, String> {
    let raw = raw.trim();
    let canon = existing_dir(raw)?;
    if is_system_dir(&canon) {
        return Err(format!("«{raw}» es una carpeta del sistema"));
    }
    clear_of_private_dirs(raw, &canon, cfg)?;
    let probe = canon.join(".rustmule-prueba-de-escritura");
    let writable = std::fs::write(&probe, b"").and_then(|()| std::fs::remove_file(&probe));
    if writable.is_err() {
        return Err(if cfg!(windows) {
            format!(
                "rustmule no puede escribir en «{raw}». Si está instalado como servicio, elige \
                 una carpeta fuera de tu carpeta de usuario (por ejemplo, en otro disco) o da \
                 permiso de modificar a «SERVICIO LOCAL» en sus propiedades"
            )
        } else {
            format!(
                "rustmule no puede escribir en «{raw}» (con Docker, comprueba que es del usuario 1000)"
            )
        });
    }
    Ok(canon.display().to_string())
}

/// Limits for the UI.
pub(crate) fn limits() -> SettingsLimits {
    SettingsLimits {
        nick_max_chars: NICK_MAX_CHARS,
        port_min: PORT_MIN,
        max_connections: MAX_CONNECTIONS_RANGE,
        sessions_per_file: SESSIONS_PER_FILE_RANGE,
        max_shared_dirs: MAX_SHARED_DIRS,
        upload_limit: UPLOAD_LIMIT_RANGE,
        upload_slots: UPLOAD_SLOTS_RANGE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(root: &Path) -> Config {
        Config {
            data_dir: root.join("config"),
            incoming_dir: root.join("downloads/incoming"),
            temp_dir: root.join("downloads/temp"),
            ..Config::default()
        }
    }

    fn root(name: &str) -> PathBuf {
        let r =
            std::env::temp_dir().join(format!("rustmule-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        for d in ["config", "downloads/incoming", "downloads/temp", "music"] {
            std::fs::create_dir_all(r.join(d)).unwrap();
        }
        r
    }

    #[test]
    fn validates_scalars() {
        let c = Config::default();
        let ok = SettingsUpdate {
            nickname: Some("  pepe  ".into()),
            tcp_port: Some(34423),
            max_peer_connections: Some(50),
            ..SettingsUpdate::default()
        }
        .validate(&c)
        .unwrap();
        assert_eq!(ok.nickname.as_deref(), Some("pepe"));
        for bad in [
            SettingsUpdate {
                nickname: Some(String::new()),
                ..Default::default()
            },
            SettingsUpdate {
                nickname: Some("x".repeat(33)),
                ..Default::default()
            },
            SettingsUpdate {
                nickname: Some("a\nb".into()),
                ..Default::default()
            },
            SettingsUpdate {
                tcp_port: Some(80),
                ..Default::default()
            },
            SettingsUpdate {
                max_peer_connections: Some(0),
                ..Default::default()
            },
            SettingsUpdate {
                max_sessions_per_file: Some(99),
                ..Default::default()
            },
        ] {
            assert!(bad.validate(&c).is_err());
        }
    }

    #[test]
    fn windows_long_path_prefix_is_dropped() {
        assert_eq!(
            plain_path(Path::new(r"\\?\F:\Downloads Emule\Incoming")),
            PathBuf::from(r"F:\Downloads Emule\Incoming")
        );
        assert_eq!(
            plain_path(Path::new(r"\\?\UNC\nas\musica")),
            PathBuf::from(r"\\nas\musica")
        );
        // Anything else is left alone.
        for p in ["/data/downloads", r"\\?\Volume{1234}\x"] {
            assert_eq!(plain_path(Path::new(p)), PathBuf::from(p));
        }
    }

    #[test]
    fn downloads_folder_is_checked() {
        let r = root("incoming");
        let c = cfg(&r);
        let music = r.join("music");
        let ok = SettingsUpdate {
            incoming_dir: Some(format!("{}/", music.display())),
            ..Default::default()
        }
        .validate(&c)
        .unwrap();
        assert_eq!(
            ok.incoming_dir.as_deref(),
            Some(&*music.canonicalize().unwrap().display().to_string())
        );
        assert!(!music.join(".rustmule-prueba-de-escritura").exists());

        for bad in [
            "relativa".to_owned(),
            r.join("no-existe").display().to_string(),
            "/".to_owned(),
            "/etc".to_owned(),
            r.join("config").display().to_string(),
            r.join("downloads").display().to_string(),
        ] {
            let res = SettingsUpdate {
                incoming_dir: Some(bad.clone()),
                ..Default::default()
            }
            .validate(&c);
            assert!(res.is_err(), "{bad} should be refused");
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro = r.join("solo-lectura");
            std::fs::create_dir_all(&ro).unwrap();
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
            // root can write anywhere: only meaningful as a normal user.
            if std::fs::write(ro.join("x"), b"").is_err() {
                let err = SettingsUpdate {
                    incoming_dir: Some(ro.display().to_string()),
                    ..Default::default()
                }
                .validate(&c)
                .unwrap_err();
                assert!(err.contains("no puede escribir"), "{err}");
            }
        }
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn shared_dirs_are_checked() {
        let r = root("dirs");
        let c = cfg(&r);
        let music = r.join("music").display().to_string();
        let v = SettingsUpdate {
            shared_dirs: Some(vec![music.clone(), format!("{music}/")]),
            ..Default::default()
        }
        .validate(&c)
        .unwrap();
        assert_eq!(v.shared_dirs.unwrap().len(), 1, "duplicates collapse");

        for bad in [
            "relative/path".to_owned(),
            r.join("nope").display().to_string(),
            r.display().to_string(), // contains config and temp
            r.join("downloads").display().to_string(), // contains temp
            r.join("downloads/temp").display().to_string(), // temp itself
            r.join("config").display().to_string(), // config itself
            format!("{}/../{}", r.join("music").display(), "config"), // traversal to config
        ] {
            let res = SettingsUpdate {
                shared_dirs: Some(vec![bad.clone()]),
                ..Default::default()
            }
            .validate(&c);
            assert!(res.is_err(), "{bad} should be refused");
        }
        #[cfg(unix)]
        for sys in ["/", "/etc", "/proc/self"] {
            let res = SettingsUpdate {
                shared_dirs: Some(vec![sys.into()]),
                ..Default::default()
            }
            .validate(&c);
            assert!(res.is_err(), "{sys} should be refused");
        }
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn locked_fields_are_dropped_from_the_file() {
        let mut c = Config::default();
        c.locked.insert("obfuscation");
        let u = SettingsUpdate {
            obfuscation: Some(ObfuscationMode::Preferred),
            nickname: Some("x".into()),
            ..Default::default()
        }
        .without_locked(&c);
        assert!(u.obfuscation.is_none());
        assert_eq!(u.nickname.as_deref(), Some("x"));
    }
}

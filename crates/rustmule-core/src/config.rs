use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Whether connections must be obfuscated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ObfuscationMode {
    /// Only obfuscated connections, to servers and peers alike.
    Required,
    /// Obfuscate when the other side can; fall back to plain otherwise.
    Preferred,
}

impl ObfuscationMode {
    /// Crypt-layer bits we announce.
    #[must_use]
    pub fn crypt_flags(self) -> u8 {
        use ed2k_proto::peer::crypt_flags::{REQUESTED, REQUIRED, SUPPORTED};
        match self {
            Self::Required => SUPPORTED | REQUESTED | REQUIRED,
            Self::Preferred => SUPPORTED | REQUESTED,
        }
    }
}

/// Engine configuration.
#[derive(Clone, Debug)]
pub struct Config {
    /// Nickname shown to servers and peers.
    pub nickname: String,
    /// TCP port for peer connections (must be reachable from outside for HighID).
    pub tcp_port: u16,
    /// UDP port (reserved for Kad and server UDP; not used yet).
    pub udp_port: u16,
    /// Where identity, server list, download queue and hash cache live.
    pub data_dir: PathBuf,
    /// Finished downloads; always shared.
    pub incoming_dir: PathBuf,
    /// Partial downloads.
    pub temp_dir: PathBuf,
    /// Extra folders to share.
    pub shared_dirs: Vec<PathBuf>,
    /// Servers added on first start, as `host:port`.
    pub bootstrap_servers: Vec<String>,
    /// Connect to the first server on start.
    pub auto_connect: bool,
    /// Obfuscation policy.
    pub obfuscation: ObfuscationMode,
    /// Network interface that must exist before any eD2k traffic (e.g. the
    /// VPN's `tun0`). `None` disables the check.
    pub require_interface: Option<String>,
    /// File holding the port forwarded by the VPN (gluetun writes one).
    pub port_file: Option<PathBuf>,
    /// Use a fresh user hash on every start so peers cannot link sessions.
    pub rotate_user_hash: bool,
    /// Share completed files: announce them to the server and Kad, and
    /// serve them to encrypted clients.
    pub share_files: bool,
    /// Total upload speed limit in KiB/s; 0 means no limit.
    pub upload_limit_kbps: u32,
    /// Clients uploading from us at once.
    pub upload_slots: usize,
    /// Allow LAN/loopback peers (tests and private networks only).
    pub allow_private_peers: bool,
    /// Concurrent outgoing peer connections.
    pub max_peer_connections: usize,
    /// Concurrent sessions per download.
    pub max_sessions_per_file: usize,
    /// Keep an audit log (UI log window and `audit.log`).
    pub audit_log: bool,
    /// Include debug-level protocol detail in the audit log.
    pub audit_verbose: bool,
    /// Join the Kad network (client only, obfuscated).
    pub kad_enabled: bool,
    /// Ask the router (UPnP IGD) to forward the peer TCP and Kad UDP ports.
    /// Off by default, and never with a VPN (see [`Config::from_env`]).
    pub upnp: bool,
    /// Settings fixed by environment variables ([`crate::model::Settings`]
    /// field names). The web UI cannot change them.
    pub locked: BTreeSet<&'static str>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            nickname: "rustmule".to_owned(),
            tcp_port: 4662,
            udp_port: 4672,
            data_dir: PathBuf::from("/data/config"),
            incoming_dir: PathBuf::from("/data/incoming"),
            temp_dir: PathBuf::from("/data/temp"),
            shared_dirs: Vec::new(),
            bootstrap_servers: Vec::new(),
            auto_connect: false,
            obfuscation: ObfuscationMode::Required,
            require_interface: None,
            port_file: None,
            rotate_user_hash: true,
            share_files: true,
            upload_limit_kbps: 50,
            upload_slots: 3,
            allow_private_peers: false,
            max_peer_connections: 40,
            max_sessions_per_file: 6,
            audit_log: false,
            audit_verbose: false,
            kad_enabled: true,
            upnp: false,
            locked: BTreeSet::new(),
        }
    }
}

impl Config {
    /// Reads `RUSTMULE_*` environment variables on top of the defaults.
    ///
    /// | Variable | Meaning |
    /// |---|---|
    /// | `RUSTMULE_NICK` | nickname |
    /// | `RUSTMULE_TCP_PORT` / `RUSTMULE_UDP_PORT` | peer ports |
    /// | `RUSTMULE_DATA_DIR` / `RUSTMULE_INCOMING_DIR` / `RUSTMULE_TEMP_DIR` | folders |
    /// | `RUSTMULE_SHARED_DIRS` | extra shared folders, comma-separated |
    /// | `RUSTMULE_SERVERS` | bootstrap servers, `host:port`, comma-separated |
    /// | `RUSTMULE_AUTO_CONNECT` | `true` to connect on start |
    /// | `RUSTMULE_OBFUSCATION` | `required` (default) or `preferred` |
    /// | `RUSTMULE_REQUIRE_INTERFACE` | interface that must be up, e.g. `tun0` |
    /// | `RUSTMULE_PORT_FILE` | file with the VPN-forwarded port |
    /// | `RUSTMULE_ROTATE_USERHASH` | `false` to keep one identity |
    /// | `RUSTMULE_SHARE_FILES` | `false` to stop sharing (old name: `RUSTMULE_ANNOUNCE_SHARED`) |
    /// | `RUSTMULE_UPLOAD_LIMIT` | upload limit in KiB/s, 0 for none |
    /// | `RUSTMULE_UPLOAD_SLOTS` | clients uploading at once |
    /// | `RUSTMULE_ALLOW_PRIVATE_PEERS` | `true` for LAN/loopback peers |
    /// | `RUSTMULE_MAX_CONNECTIONS` | outgoing peer connections |
    /// | `RUSTMULE_UPNP` | `true` to open the ports on the router with UPnP (never with a VPN) |
    #[must_use]
    pub fn from_env() -> Self {
        Self::from_vars(|k| std::env::var(k).ok())
    }

    /// [`Config::from_env`] with the variables given by `get`.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Self {
        let mut c = Self::default();
        let var = |k: &str| get(k).filter(|v| !v.trim().is_empty());
        // Each setting the environment fixes is locked against UI changes.
        for (env, field) in [
            ("RUSTMULE_NICK", "nickname"),
            ("RUSTMULE_AUTO_CONNECT", "autoConnect"),
            ("RUSTMULE_TCP_PORT", "tcpPort"),
            ("RUSTMULE_PORT_FILE", "tcpPort"),
            ("RUSTMULE_OBFUSCATION", "obfuscation"),
            ("RUSTMULE_ROTATE_USERHASH", "rotateUserHash"),
            ("RUSTMULE_SHARE_FILES", "shareFiles"),
            ("RUSTMULE_ANNOUNCE_SHARED", "shareFiles"),
            ("RUSTMULE_UPLOAD_LIMIT", "uploadLimitKbps"),
            ("RUSTMULE_UPLOAD_SLOTS", "uploadSlots"),
            ("RUSTMULE_SHARED_DIRS", "sharedDirs"),
            ("RUSTMULE_INCOMING_DIR", "incomingDir"),
            ("RUSTMULE_MAX_CONNECTIONS", "maxPeerConnections"),
            ("RUSTMULE_MAX_SESSIONS_PER_FILE", "maxSessionsPerFile"),
            ("RUSTMULE_AUDIT_LOG", "auditLog"),
            ("RUSTMULE_AUDIT_VERBOSE", "auditVerbose"),
            ("RUSTMULE_KAD", "kadEnabled"),
            ("RUSTMULE_UPNP", "upnp"),
        ] {
            if var(env).is_some() {
                c.locked.insert(field);
            }
        }
        let list = |v: String| {
            v.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };

        if let Some(v) = var("RUSTMULE_NICK") {
            c.nickname = v;
        }
        if let Some(v) = var("RUSTMULE_TCP_PORT").and_then(|v| v.parse().ok()) {
            c.tcp_port = v;
        }
        if let Some(v) = var("RUSTMULE_UDP_PORT").and_then(|v| v.parse().ok()) {
            c.udp_port = v;
        }
        if let Some(v) = var("RUSTMULE_DATA_DIR") {
            c.data_dir = v.into();
        }
        if let Some(v) = var("RUSTMULE_INCOMING_DIR") {
            c.incoming_dir = v.into();
        }
        if let Some(v) = var("RUSTMULE_TEMP_DIR") {
            c.temp_dir = v.into();
        }
        if let Some(v) = var("RUSTMULE_SHARED_DIRS") {
            c.shared_dirs = list(v).into_iter().map(PathBuf::from).collect();
        }
        if let Some(v) = var("RUSTMULE_SERVERS") {
            c.bootstrap_servers = list(v);
        }
        let flag =
            |v: String| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on");
        if let Some(v) = var("RUSTMULE_AUTO_CONNECT") {
            c.auto_connect = flag(v);
        }
        if let Some(v) = var("RUSTMULE_OBFUSCATION") {
            c.obfuscation = if v.eq_ignore_ascii_case("preferred") {
                ObfuscationMode::Preferred
            } else {
                ObfuscationMode::Required
            };
        }
        c.require_interface = var("RUSTMULE_REQUIRE_INTERFACE");
        c.port_file = var("RUSTMULE_PORT_FILE").map(PathBuf::from);
        if let Some(v) = var("RUSTMULE_ROTATE_USERHASH") {
            c.rotate_user_hash = flag(v);
        }
        if let Some(v) = var("RUSTMULE_SHARE_FILES").or_else(|| var("RUSTMULE_ANNOUNCE_SHARED")) {
            c.share_files = flag(v);
        }
        if let Some(v) = var("RUSTMULE_UPLOAD_LIMIT").and_then(|v| v.parse().ok()) {
            c.upload_limit_kbps = v;
        }
        if let Some(v) = var("RUSTMULE_UPLOAD_SLOTS").and_then(|v| v.parse().ok()) {
            c.upload_slots = v;
        }
        if let Some(v) = var("RUSTMULE_ALLOW_PRIVATE_PEERS") {
            c.allow_private_peers = flag(v);
        }
        if let Some(v) = var("RUSTMULE_MAX_CONNECTIONS").and_then(|v| v.parse().ok()) {
            c.max_peer_connections = v;
        }
        if let Some(v) = var("RUSTMULE_MAX_SESSIONS_PER_FILE").and_then(|v| v.parse().ok()) {
            c.max_sessions_per_file = v;
        }
        if let Some(v) = var("RUSTMULE_AUDIT_LOG") {
            c.audit_log = flag(v);
        }
        if let Some(v) = var("RUSTMULE_AUDIT_VERBOSE") {
            c.audit_verbose = flag(v);
        }
        if let Some(v) = var("RUSTMULE_KAD") {
            c.kad_enabled = flag(v);
        }
        if let Some(v) = var("RUSTMULE_UPNP") {
            c.upnp = flag(v);
        }
        // Behind a VPN the peer port is the VPN's (it forwards it); opening
        // the home router would route around the tunnel and its kill switch.
        if c.require_interface.is_some() || c.port_file.is_some() {
            c.upnp = false;
            c.locked.insert("upnp");
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(vars: &[(&str, &str)]) -> Config {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        Config::from_vars(|k| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()))
    }

    #[test]
    fn upnp_is_off_by_default_and_can_be_turned_on() {
        assert!(!with(&[]).upnp);
        assert!(!with(&[]).locked.contains("upnp"));
        let c = with(&[("RUSTMULE_UPNP", "true")]);
        assert!(c.upnp && c.locked.contains("upnp"));
    }

    #[test]
    fn a_vpn_locks_upnp_off() {
        for vpn in [
            ("RUSTMULE_REQUIRE_INTERFACE", "tun0"),
            ("RUSTMULE_PORT_FILE", "/tmp/forwarded_port"),
        ] {
            let c = with(&[vpn, ("RUSTMULE_UPNP", "true")]);
            assert!(!c.upnp, "{vpn:?}");
            assert!(c.locked.contains("upnp"), "{vpn:?}");
        }
    }
}

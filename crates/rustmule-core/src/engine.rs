use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ed2k_proto::link::Ed2kLink;
use ed2k_proto::peer::HelloInfo;
use ed2k_proto::server::{ClientToServer, OfferedFile, SearchQuery, SearchResult, Source};
use ed2k_proto::{ClientId, FileHash, UserHash, server_met};
use tokio::sync::{broadcast, mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::downloads::DownloadManager;
use crate::error::{EngineError, Result};
use crate::model::{
    AddDownload, ConnectionStatus, DownloadInfo, DownloadState, Event, FileComments, FileNote,
    HashingProgress, HistoryEntry, KadStatus, NoteOrigin, RemoteNote, SearchEntry, SearchInfo,
    SearchRequest, SearchState, SecurityCounters, SecurityStatus, ServerInfo, ServerMessage,
    SharedFileInfo, Status, TunnelStatus, UploadsView,
};
use crate::netguard::NetGuard;
use crate::settings::{self, FixedSettings, SETTINGS_FILE, Settings, SettingsUpdate, SettingsView};
use crate::storage::Storage;
use crate::{kad, listener, notes, persist, server_conn, shared, upload};

const MAX_SERVER_MESSAGES: usize = 200;
const MAX_SEARCHES: usize = 20;
const MAX_SERVERS: usize = 500;
const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);
/// Results kept per search (local and global together).
const MAX_SEARCH_RESULTS: usize = 5000;
const RECONNECT_DELAY: Duration = Duration::from_secs(30);
/// eD2k servers penalise clients that ask for sources too often.
const SOURCE_REQUERY_INTERVAL: Duration = Duration::from_secs(20 * 60);
const SOURCE_REQUEST_SPACING: Duration = Duration::from_secs(2);
/// Files offered right after login; servers cap this anyway.
const MAX_OFFERED_FILES: usize = 300;
/// Finished downloads kept in the history.
const MAX_HISTORY: usize = 10_000;
/// Sources asked for right after login.
const MAX_SOURCE_REQUESTS_AT_LOGIN: usize = 15;
const SCHEDULE_INTERVAL: Duration = Duration::from_secs(2);
const SAVE_EVERY_TICKS: u32 = 15;
const PORT_FILE_POLL: Duration = Duration::from_secs(10);

/// Handle to a running client. Clone it freely.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    config: RwLock<Config>,
    /// Rotation policy in force when this process started.
    rotate_at_start: bool,
    user_hash: UserHash,
    state: Mutex<State>,
    conn: Mutex<Option<ConnHandle>>,
    events: broadcast::Sender<Event>,
    scan_running: AtomicBool,
    guard: Arc<NetGuard>,
    downloads: DownloadManager,
    tcp_port: AtomicU16,
    port_tx: watch::Sender<u16>,
    forwarded_port: AtomicU16,
    /// The UPnP option, for [`crate::upnp::run`].
    upnp_tx: watch::Sender<bool>,
    upnp_status: Mutex<crate::upnp::UpnpStatus>,
    skipped_plain_sources: AtomicU64,
    tunnel_warned: AtomicBool,
    /// Kad client.
    kad: kad::Kad,
    /// Upload slots, queue and speed limit.
    uploads: upload::Uploads,
    /// File comments and ratings.
    notes: notes::Notes,
}

/// A finished file, open for reading (see [`Engine::completed_file`]).
#[derive(Debug)]
pub struct CompletedFile {
    /// Its name in the downloads folder.
    pub name: String,
    /// Its full path, to hand to the operating system (open, show in folder).
    pub path: std::path::PathBuf,
    /// The open file.
    pub file: std::fs::File,
}

struct ConnHandle {
    cmd_tx: mpsc::Sender<ClientToServer>,
    cancel: CancellationToken,
}

#[derive(Default)]
struct State {
    servers: Vec<ServerInfo>,
    connection: ConnectionStatus,
    /// Bumped on every connect/disconnect so a stale connection task cannot
    /// overwrite the state of a newer one.
    conn_generation: u64,
    server_addr: Option<SocketAddrV4>,
    server_messages: VecDeque<ServerMessage>,
    searches: HashMap<u32, SearchInfo>,
    search_order: VecDeque<u32>,
    next_search_id: u32,
    active_search: Option<u32>,
    /// Server status replies (UDP flags and key), by server address.
    udp_status: HashMap<SocketAddrV4, crate::global_search::CachedStatus>,
    downloads: Vec<DownloadInfo>,
    shared: Vec<SharedFileInfo>,
    /// Finished downloads, newest first.
    history: Vec<HistoryEntry>,
    /// Shared files by hash, for the uploader.
    served: Arc<shared::ServedIndex>,
    hashing: Option<HashingProgress>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Identity {
    user_hash: UserHash,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Engine {
    /// Loads saved state, starts the peer listener and background tasks, and
    /// begins hashing shared folders.
    ///
    /// # Errors
    ///
    /// Fails when the data, incoming or temp folders cannot be created.
    pub async fn start(mut config: Config) -> Result<Self> {
        for dir in [&config.data_dir, &config.incoming_dir, &config.temp_dir] {
            tokio::fs::create_dir_all(dir).await?;
        }
        // Settings saved from the UI, except what the environment locks.
        if let Some(saved) = persist::load::<SettingsUpdate>(&config.data_dir, SETTINGS_FILE) {
            let mut saved = saved.without_locked(&config);
            // A downloads folder that is gone (an unplugged disk) falls back
            // to the default instead of discarding every other setting.
            if let Some(d) = saved.incoming_dir.take() {
                match crate::settings::validate_incoming_dir(&d, &config) {
                    Ok(d) => saved.incoming_dir = Some(d),
                    Err(e) => tracing::warn!(error = %e, "using the default downloads folder"),
                }
            }
            match saved.validate(&config) {
                Ok(u) => u.apply(&mut config),
                Err(e) => tracing::warn!(error = %e, "ignoring invalid settings.json"),
            }
        }

        let data_dir = config.data_dir.clone();
        let user_hash = if config.rotate_user_hash {
            // A fresh identity each run: peers cannot link this session to
            // the previous one, even across IP changes.
            UserHash::new_emule(rand::random())
        } else {
            match persist::load::<Identity>(&data_dir, persist::IDENTITY) {
                Some(id) => id.user_hash,
                None => {
                    let hash = UserHash::new_emule(rand::random());
                    persist::save_blocking(
                        &data_dir,
                        persist::IDENTITY,
                        &Identity { user_hash: hash },
                    );
                    hash
                }
            }
        };

        let guard = Arc::new(NetGuard::new(config.allow_private_peers));
        if let Ok(text) = std::fs::read_to_string(data_dir.join("ipfilter.dat")) {
            let n = guard.load_ipfilter(&text);
            tracing::info!(ranges = n, "ipfilter loaded");
        }
        let storage = Storage::open(&config.temp_dir, &config.incoming_dir)?;
        let manager = DownloadManager::new(
            storage,
            config.max_peer_connections,
            config.max_sessions_per_file,
        );

        let mut servers: Vec<ServerInfo> =
            persist::load(&data_dir, persist::SERVERS).unwrap_or_default();
        for entry in &config.bootstrap_servers {
            match parse_host_port(entry) {
                Some((host, port)) => {
                    let s = ServerInfo::new(host, port);
                    if !servers.iter().any(|x| x.id == s.id) {
                        servers.push(s);
                    }
                }
                None => tracing::warn!(entry, "ignoring bad RUSTMULE_SERVERS entry"),
            }
        }
        let downloads: Vec<DownloadInfo> =
            persist::load(&data_dir, persist::DOWNLOADS).unwrap_or_default();
        let mut history: Vec<HistoryEntry> =
            persist::load(&data_dir, persist::HISTORY).unwrap_or_default();
        // Downloads that finished before the history existed.
        for d in downloads
            .iter()
            .filter(|d| d.state == DownloadState::Complete)
        {
            if !history.iter().any(|h| h.hash == d.hash) {
                history.push(history_entry(d, d.added_at));
            }
        }
        history.sort_by_key(|h| std::cmp::Reverse(h.completed_at));
        history.truncate(MAX_HISTORY);
        let notes = notes::Notes::load(data_dir.clone());

        // Kad: contacts saved last time, checked like any other address. The
        // node ID is new every run: nothing ties two sessions together.
        let kad_contacts: Vec<ed2k_proto::kad::KadContact> =
            std::fs::read(data_dir.join(kad::NODES_FILE))
                .ok()
                .and_then(|b| ed2k_proto::kad::parse_nodes_dat(&b).ok())
                .unwrap_or_default()
                .into_iter()
                .filter(|c| guard.check(c.ip).is_ok())
                .collect();
        let kad = kad::Kad::new(
            ed2k_proto::kad::KadId(rand::random()),
            config.kad_enabled,
            kad_contacts,
        );

        let uploads = upload::Uploads::new(
            config.share_files,
            config.upload_slots,
            config.upload_limit_kbps,
        );

        let (events, _) = broadcast::channel(256);
        let (port_tx, _) = watch::channel(config.tcp_port);
        let (upnp_tx, _) = watch::channel(config.upnp);
        let tcp_port = AtomicU16::new(config.tcp_port);
        let engine = Self {
            inner: Arc::new(Inner {
                rotate_at_start: config.rotate_user_hash,
                config: RwLock::new(config),
                user_hash,
                guard,
                downloads: manager,
                tcp_port,
                port_tx,
                forwarded_port: AtomicU16::new(0),
                upnp_tx,
                upnp_status: Mutex::new(crate::upnp::UpnpStatus::Off),
                skipped_plain_sources: AtomicU64::new(0),
                tunnel_warned: AtomicBool::new(false),
                state: Mutex::new(State {
                    servers,
                    downloads,
                    history,
                    next_search_id: 1,
                    ..State::default()
                }),
                conn: Mutex::new(None),
                events,
                scan_running: AtomicBool::new(false),
                kad,
                uploads,
                notes,
            }),
        };
        engine.save_servers();

        // Resume queued downloads.
        let resumable: Vec<DownloadInfo> = engine
            .state()
            .downloads
            .iter()
            .filter(|d| matches!(d.state, DownloadState::Queued | DownloadState::Downloading))
            .cloned()
            .collect();
        for d in resumable {
            if let Err(e) = engine.inner.downloads.activate(&engine, &d) {
                engine.mark_download_error(d.hash, &format!("cannot open partial file: {e}"));
            }
        }

        if let Some(path) = engine.config().port_file {
            tokio::spawn(engine.clone().port_file_loop(path));
        }
        tokio::spawn(listener::run(engine.clone()));
        tokio::spawn(engine.clone().source_requery_loop());
        tokio::spawn(engine.clone().scheduler_loop());
        tokio::spawn(kad::run(engine.clone()));
        tokio::spawn(crate::upnp::run(engine.clone()));
        engine.rescan_shared();

        if engine.config().auto_connect && !engine.state().servers.is_empty() {
            engine.connect(None)?;
        }

        tracing::info!(user_hash = %user_hash, "engine started");
        Ok(engine)
    }

    // -- plumbing ----------------------------------------------------------

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn conn_slot(&self) -> MutexGuard<'_, Option<ConnHandle>> {
        self.inner
            .conn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// A snapshot of the current configuration.
    /// Folder finished downloads go to.
    pub fn incoming_dir(&self) -> std::path::PathBuf {
        self.config().incoming_dir
    }

    pub(crate) fn config(&self) -> Config {
        self.inner
            .config
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn user_hash(&self) -> UserHash {
        self.inner.user_hash
    }

    pub(crate) fn guard(&self) -> &Arc<NetGuard> {
        &self.inner.guard
    }

    pub(crate) fn downloads_manager(&self) -> &DownloadManager {
        &self.inner.downloads
    }

    /// Peer port in use (may change when the VPN forwards a new one).
    pub(crate) fn tcp_port(&self) -> u16 {
        self.inner.tcp_port.load(Ordering::Acquire)
    }

    pub(crate) fn port_watch(&self) -> watch::Receiver<u16> {
        self.inner.port_tx.subscribe()
    }

    pub(crate) fn upnp_watch(&self) -> watch::Receiver<bool> {
        self.inner.upnp_tx.subscribe()
    }

    pub(crate) fn set_upnp_status(&self, status: crate::upnp::UpnpStatus) {
        let changed = {
            let mut cur = self
                .inner
                .upnp_status
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let changed = *cur != status;
            *cur = status;
            changed
        };
        if changed {
            self.emit(Event::SecurityChanged);
        }
    }

    /// Closes the ports opened with UPnP before rustmule exits (a few
    /// seconds at most: the router may not answer).
    pub async fn release_upnp(&self) {
        let _ = self.inner.upnp_tx.send(false);
        let wait = async {
            loop {
                let open = matches!(
                    *self
                        .inner
                        .upnp_status
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                    crate::upnp::UpnpStatus::Open { .. }
                );
                if !open {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(3), wait).await;
    }

    /// Our address as peers see it (HighID only).
    pub(crate) fn public_addr(&self) -> Option<SocketAddrV4> {
        let (id, _) = self.current_client_id_and_server();
        id.ip().map(|ip| SocketAddrV4::new(ip, self.tcp_port()))
    }

    /// Our hello for peers.
    pub(crate) fn our_hello(&self) -> HelloInfo {
        let (id, server) = self.current_client_id_and_server();
        HelloInfo::ours(
            self.inner.user_hash,
            id,
            self.tcp_port(),
            &self.config().nickname,
            server,
            self.config().obfuscation.crypt_flags(),
        )
    }

    /// Refuses network activity when the required interface (VPN tunnel)
    /// is missing. Defence in depth on top of the VPN container's kill switch.
    pub(crate) fn ensure_tunnel(&self) -> std::result::Result<(), String> {
        let Some(iface) = &self.config().require_interface else {
            return Ok(());
        };
        if interface_up(iface) {
            if self.inner.tunnel_warned.swap(false, Ordering::AcqRel) {
                self.log("info", format!("interface {iface} is up again"));
                self.emit(Event::SecurityChanged);
            }
            Ok(())
        } else {
            if !self.inner.tunnel_warned.swap(true, Ordering::AcqRel) {
                self.log(
                    "error",
                    format!("interface {iface} is down: all eD2k traffic is blocked"),
                );
                self.emit(Event::SecurityChanged);
            }
            Err(format!("interface {iface} is down"))
        }
    }

    pub(crate) fn send_to_server(&self, msg: ClientToServer) -> Result<()> {
        self.send_now(msg)
    }

    fn emit(&self, event: Event) {
        // No subscribers is fine.
        let _ = self.inner.events.send(event);
    }

    fn emit_status(&self) {
        self.emit(Event::Status(self.status()));
    }

    pub(crate) fn log(&self, level: &'static str, message: impl Into<String>) {
        let message = message.into();
        match level {
            "error" => tracing::error!("{message}"),
            "warn" => tracing::warn!("{message}"),
            _ => tracing::info!("{message}"),
        }
        self.emit(Event::Log { level, message });
    }

    fn cmd_sender(&self) -> Option<mpsc::Sender<ClientToServer>> {
        self.conn_slot().as_ref().map(|c| c.cmd_tx.clone())
    }

    pub(crate) fn is_logged_in(&self) -> bool {
        matches!(self.state().connection, ConnectionStatus::Connected { .. })
    }

    /// Queues a message for the server without waiting.
    fn send_now(&self, msg: ClientToServer) -> Result<()> {
        if !self.is_logged_in() {
            return Err(EngineError::NotConnected);
        }
        let tx = self.cmd_sender().ok_or(EngineError::NotConnected)?;
        tx.try_send(msg).map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => {
                EngineError::InvalidInput("server connection is busy, try again".into())
            }
            mpsc::error::TrySendError::Closed(_) => EngineError::NotConnected,
        })
    }

    fn save_servers(&self) {
        let servers = self.state().servers.clone();
        persist::save_in_background(&self.config().data_dir, persist::SERVERS, servers);
    }

    fn save_downloads(&self) {
        let downloads = self.state().downloads.clone();
        persist::save_in_background(&self.config().data_dir, persist::DOWNLOADS, downloads);
    }

    /// Receives every [`Event`] from now on.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    // -- status ------------------------------------------------------------

    /// Current status.
    #[must_use]
    pub fn status(&self) -> Status {
        // Live speeds come from the download manager, not the saved list.
        let download_speed = self.downloads().iter().map(|d| d.speed).sum();
        let st = self.state();
        Status {
            nickname: self.config().nickname,
            user_hash: self.inner.user_hash.to_hex(),
            connection: st.connection.clone(),
            shared_files: st.shared.len(),
            downloads: st.downloads.len(),
            hashing: st.hashing.clone(),
            tcp_port: self.tcp_port(),
            download_speed,
            upload_speed: self.inner.uploads.speed(),
            version: env!("CARGO_PKG_VERSION"),
            kad: self.inner.kad.status(),
        }
    }

    // -- servers -----------------------------------------------------------

    /// Known servers.
    #[must_use]
    pub fn servers(&self) -> Vec<ServerInfo> {
        self.state().servers.clone()
    }

    /// Adds a server.
    ///
    /// # Errors
    ///
    /// [`EngineError::AlreadyExists`] when it is already in the list, or
    /// [`EngineError::InvalidInput`] for an empty host or port 0.
    pub fn add_server(&self, host: &str, port: u16, name: Option<String>) -> Result<ServerInfo> {
        let host = host.trim();
        if host.is_empty() || port == 0 {
            return Err(EngineError::InvalidInput(
                "host and port are required".into(),
            ));
        }
        let mut info = ServerInfo::new(host, port);
        info.name = name.filter(|n| !n.trim().is_empty());
        {
            let mut st = self.state();
            if st.servers.iter().any(|s| s.id == info.id) {
                return Err(EngineError::AlreadyExists(format!("server {}", info.id)));
            }
            st.servers.push(info.clone());
        }
        self.save_servers();
        self.emit(Event::ServersChanged);
        Ok(info)
    }

    /// Removes a server.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] when no server has that ID.
    pub fn remove_server(&self, id: &str) -> Result<()> {
        {
            let mut st = self.state();
            let before = st.servers.len();
            st.servers.retain(|s| s.id != id);
            if st.servers.len() == before {
                return Err(EngineError::NotFound(format!("server {id}")));
            }
        }
        self.save_servers();
        self.emit(Event::ServersChanged);
        Ok(())
    }

    /// Merges the servers of a `server.met` file. Returns how many were new.
    ///
    /// # Errors
    ///
    /// Returns the parse error when the file is not a valid `server.met`.
    pub fn import_server_met(&self, data: &[u8]) -> Result<usize> {
        let entries = server_met::parse(data)?;
        let mut added = 0;
        {
            let mut st = self.state();
            for e in entries {
                let id = format!("{}:{}", e.addr.ip(), e.addr.port());
                if let Some(s) = st.servers.iter_mut().find(|s| s.id == id) {
                    s.name = e.name.or(s.name.take());
                    s.description = e.description.or(s.description.take());
                    s.users = e.users.or(s.users);
                    s.files = e.files.or(s.files);
                    s.obfuscation_port = e.obfuscation_port.or(s.obfuscation_port);
                } else if st.servers.len() < MAX_SERVERS {
                    let mut s = ServerInfo::new(e.addr.ip().to_string(), e.addr.port());
                    s.name = e.name;
                    s.description = e.description;
                    s.users = e.users;
                    s.files = e.files;
                    s.obfuscation_port = e.obfuscation_port;
                    st.servers.push(s);
                    added += 1;
                }
            }
        }
        self.save_servers();
        self.emit(Event::ServersChanged);
        Ok(added)
    }

    /// Recent server messages, oldest first.
    #[must_use]
    pub fn server_messages(&self) -> Vec<ServerMessage> {
        self.state().server_messages.iter().cloned().collect()
    }

    // -- connection --------------------------------------------------------

    /// Connects to a server: the given one, or the best candidate when `None`.
    /// Any existing connection is closed first.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] when the ID is unknown or the list is empty.
    pub fn connect(&self, server_id: Option<&str>) -> Result<()> {
        let server = {
            let st = self.state();
            match server_id {
                Some(id) => st.servers.iter().find(|s| s.id == id).cloned(),
                None => st
                    .servers
                    .iter()
                    .min_by_key(|s| (s.failures, std::cmp::Reverse(s.users.unwrap_or(0))))
                    .cloned(),
            }
        }
        .ok_or_else(|| {
            EngineError::NotFound(
                server_id.map_or_else(|| "any server".into(), |id| format!("server {id}")),
            )
        })?;

        self.disconnect();

        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let cancel = CancellationToken::new();
        let generation = {
            let mut st = self.state();
            st.conn_generation += 1;
            st.connection = ConnectionStatus::Connecting {
                server_id: server.id.clone(),
            };
            st.conn_generation
        };
        *self.conn_slot() = Some(ConnHandle {
            cmd_tx,
            cancel: cancel.clone(),
        });
        self.log("info", format!("connecting to {}", server.id));
        self.emit_status();
        tokio::spawn(server_conn::run(
            self.clone(),
            server,
            generation,
            cmd_rx,
            cancel,
        ));
        Ok(())
    }

    /// Closes the server connection, if any.
    pub fn disconnect(&self) {
        let handle = self.conn_slot().take();
        let Some(handle) = handle else { return };
        handle.cancel.cancel();
        {
            let mut st = self.state();
            st.conn_generation += 1;
            st.connection = ConnectionStatus::Disconnected;
            st.server_addr = None;
        }
        self.emit_status();
    }

    fn is_current(&self, generation: u64) -> bool {
        self.state().conn_generation == generation
    }

    pub(crate) fn current_client_id_and_server(&self) -> (ClientId, SocketAddrV4) {
        let st = self.state();
        let none = SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, 0);
        // Like eMule/aMule: the server goes in hellos only once logged in.
        // During the login's HighID test the answer carries 0.0.0.0:0.
        match st.connection {
            ConnectionStatus::Connected { client_id, .. } => {
                (ClientId(client_id), st.server_addr.unwrap_or(none))
            }
            _ => (ClientId(0), none),
        }
    }

    /// Records an obfuscation port learnt from a UDP status reply.
    pub(crate) fn set_server_obfuscation_port(&self, server_id: &str, port: u16) {
        if let Some(s) = self.state().servers.iter_mut().find(|s| s.id == server_id) {
            s.obfuscation_port = Some(port);
        }
        self.save_servers();
        self.emit(Event::ServersChanged);
    }

    /// IP of the server we are connected or connecting to.
    pub(crate) fn server_ip(&self) -> Option<Ipv4Addr> {
        self.state().server_addr.map(|a| *a.ip())
    }

    pub(crate) fn on_tcp_connected(&self, generation: u64, addr: SocketAddrV4) {
        let mut st = self.state();
        if st.conn_generation == generation {
            st.server_addr = Some(addr);
        }
    }

    pub(crate) fn on_logged_in(
        &self,
        generation: u64,
        client_id: ClientId,
        obfuscated: bool,
        obfuscation_port: Option<u16>,
    ) {
        {
            let mut st = self.state();
            if st.conn_generation != generation {
                return;
            }
            let server_id = match &st.connection {
                ConnectionStatus::Connecting { server_id } => server_id.clone(),
                ConnectionStatus::Connected { server_id, .. } => server_id.clone(),
                ConnectionStatus::Disconnected => return,
            };
            let server_name = st
                .servers
                .iter_mut()
                .find(|s| s.id == server_id)
                .and_then(|s| {
                    s.failures = 0;
                    if obfuscation_port.is_some() {
                        s.obfuscation_port = obfuscation_port;
                    }
                    s.name.clone()
                });
            st.connection = ConnectionStatus::Connected {
                server_id,
                server_name,
                client_id: client_id.0,
                low_id: client_id.is_low_id(),
                users: 0,
                files: 0,
                obfuscated,
            };
        }
        if client_id.is_low_id() {
            self.log(
                "warn",
                format!(
                    "connected with LowID {} — TCP port {} is not reachable from the internet",
                    client_id.0,
                    self.tcp_port()
                ),
            );
        } else {
            self.log("info", format!("connected with HighID {}", client_id.0));
        }
        self.save_servers();
        self.emit_status();
    }

    pub(crate) fn on_disconnected(&self, generation: u64, server_id: &str, error: Option<String>) {
        let was_current = {
            let mut st = self.state();
            if st.conn_generation != generation {
                false
            } else {
                if !matches!(st.connection, ConnectionStatus::Connected { .. })
                    && let Some(s) = st.servers.iter_mut().find(|s| s.id == server_id)
                {
                    s.failures = s.failures.saturating_add(1);
                }
                st.connection = ConnectionStatus::Disconnected;
                st.server_addr = None;
                if let Some(id) = st.active_search.take()
                    && let Some(s) = st.searches.get_mut(&id)
                {
                    s.state = SearchState::Finished;
                }
                true
            }
        };
        if !was_current {
            return;
        }
        *self.conn_slot() = None;
        match error {
            Some(e) => self.log("warn", format!("disconnected from {server_id}: {e}")),
            None => self.log("info", format!("disconnected from {server_id}")),
        }
        self.save_servers();
        self.emit_status();

        if self.config().auto_connect {
            let engine = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep(RECONNECT_DELAY).await;
                let idle = matches!(engine.state().connection, ConnectionStatus::Disconnected);
                if idle && let Err(e) = engine.connect(None) {
                    engine.log("warn", format!("reconnect failed: {e}"));
                }
            });
        }
    }

    pub(crate) fn on_server_message(&self, text: &str) {
        let at = now_secs();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            tracing::info!("server message: {line}");
            let msg = ServerMessage {
                at,
                text: line.to_owned(),
            };
            {
                let mut st = self.state();
                if st.server_messages.len() == MAX_SERVER_MESSAGES {
                    st.server_messages.pop_front();
                }
                st.server_messages.push_back(msg.clone());
            }
            self.emit(Event::ServerMessage(msg));
        }
    }

    pub(crate) fn on_server_status(&self, generation: u64, new_users: u32, new_files: u32) {
        {
            let mut st = self.state();
            if st.conn_generation != generation {
                return;
            }
            let ConnectionStatus::Connected {
                server_id,
                users,
                files,
                ..
            } = &mut st.connection
            else {
                return;
            };
            *users = new_users;
            *files = new_files;
            let id = server_id.clone();
            if let Some(s) = st.servers.iter_mut().find(|s| s.id == id) {
                s.users = Some(new_users);
                s.files = Some(new_files);
            }
        }
        self.emit_status();
    }

    pub(crate) fn on_server_ident(
        &self,
        generation: u64,
        name: Option<String>,
        description: Option<String>,
    ) {
        {
            let mut st = self.state();
            if st.conn_generation != generation {
                return;
            }
            let (ConnectionStatus::Connecting { server_id }
            | ConnectionStatus::Connected { server_id, .. }) = &st.connection
            else {
                return;
            };
            let id = server_id.clone();
            if let ConnectionStatus::Connected { server_name, .. } = &mut st.connection
                && name.is_some()
            {
                server_name.clone_from(&name);
            }
            if let Some(s) = st.servers.iter_mut().find(|s| s.id == id) {
                if name.is_some() {
                    s.name = name;
                }
                if description.is_some() {
                    s.description = description;
                }
            }
        }
        self.save_servers();
        self.emit(Event::ServersChanged);
        self.emit_status();
    }

    pub(crate) fn on_server_list(&self, addrs: &[SocketAddrV4]) {
        let mut added = 0;
        {
            let mut st = self.state();
            for a in addrs {
                if st.servers.len() >= MAX_SERVERS {
                    break;
                }
                let s = ServerInfo::new(a.ip().to_string(), a.port());
                if !st.servers.iter().any(|x| x.id == s.id) {
                    st.servers.push(s);
                    added += 1;
                }
            }
        }
        if added > 0 {
            self.log("info", format!("server list: {added} new servers"));
            self.save_servers();
            self.emit(Event::ServersChanged);
        }
    }

    /// Messages to send right after login: offer our files, ask for the
    /// server list, ask for sources of queued downloads.
    pub(crate) fn after_login_messages(&self, client_id: ClientId) -> Vec<ClientToServer> {
        let st = self.state();
        let mut msgs = vec![
            ClientToServer::OfferFiles {
                client_id,
                port: self.tcp_port(),
                files: self.offer_list(&st.shared),
            },
            ClientToServer::GetServerList,
        ];
        msgs.extend(
            st.downloads
                .iter()
                .filter(|d| matches!(d.state, DownloadState::Queued | DownloadState::Downloading))
                .take(MAX_SOURCE_REQUESTS_AT_LOGIN)
                .map(|d| ClientToServer::GetSources {
                    hash: d.hash,
                    size: d.size,
                    obfuscated: false,
                }),
        );
        msgs
    }

    // -- search ------------------------------------------------------------

    /// Starts a search on the current server and returns its ID.
    ///
    /// eD2k servers answer one search at a time, so a new search replaces the
    /// previous one as the target for incoming results.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotConnected`] when not logged in;
    /// [`EngineError::InvalidInput`] for empty keywords.
    pub fn search(&self, req: SearchRequest) -> Result<u32> {
        let text = req.text.trim().to_owned();
        if text.is_empty() {
            return Err(EngineError::InvalidInput("search text is empty".into()));
        }
        if req.min_size.zip(req.max_size).is_some_and(|(a, b)| a > b) {
            return Err(EngineError::InvalidInput(
                "minimum size is above maximum".into(),
            ));
        }
        let query = SearchQuery {
            text: text.clone(),
            file_type: req.file_type,
            min_size: req.min_size,
            max_size: req.max_size,
            extension: req.extension,
        };
        // The connected server first; without one, a global search still
        // works on its own.
        let local = self.send_now(ClientToServer::Search(query.clone()));
        let global = req.global && !self.global_search_targets(1).is_empty();
        let kad = req.kad
            && self.inner.kad.is_connected()
            && !ed2k_proto::kad::keywords(&query.text).is_empty();
        if let Err(e) = local
            && !global
            && !kad
        {
            return Err(e);
        }

        let id = {
            let mut st = self.state();
            let id = st.next_search_id;
            st.next_search_id = st.next_search_id.wrapping_add(1).max(1);
            st.searches.insert(
                id,
                SearchInfo {
                    id,
                    text,
                    state: SearchState::Running,
                    more_available: false,
                    results: Vec::new(),
                    global_servers: 0,
                    global_skipped: 0,
                    global_running: global,
                    kad_running: kad,
                    kad_results: 0,
                },
            );
            st.search_order.push_back(id);
            while st.search_order.len() > MAX_SEARCHES {
                if let Some(old) = st.search_order.pop_front() {
                    st.searches.remove(&old);
                }
            }
            st.active_search = Some(id);
            id
        };
        self.emit(Event::SearchUpdated {
            id,
            result_count: 0,
            state: SearchState::Running,
        });
        self.spawn_search_timeout(id);
        if kad && !self.inner.kad.search_keyword(id, &query) {
            self.on_kad_search_done(id);
        }
        if global {
            tokio::spawn(crate::global_search::run(self.clone(), id, query));
        }
        Ok(id)
    }

    // -- Kad -----------------------------------------------------------------

    pub(crate) fn kad(&self) -> &kad::Kad {
        &self.inner.kad
    }

    /// Kad client summary.
    pub fn kad_status(&self) -> KadStatus {
        self.inner.kad.status()
    }

    /// Adds the contacts of a `nodes.dat` to the Kad client.
    ///
    /// # Errors
    ///
    /// [`EngineError::InvalidInput`] when the file cannot be read as a
    /// `nodes.dat` or holds no usable contact.
    pub fn import_nodes_dat(&self, data: &[u8]) -> Result<usize> {
        let contacts = ed2k_proto::kad::parse_nodes_dat(data)
            .map_err(|e| EngineError::InvalidInput(format!("no es un nodes.dat válido: {e}")))?;
        let total = contacts.len();
        let usable: Vec<_> = contacts
            .into_iter()
            .filter(|c| c.supports_obfuscation() && self.guard().check(c.ip).is_ok())
            .collect();
        if usable.is_empty() {
            return Err(EngineError::InvalidInput(format!(
                "no se puede usar ninguno de los {total} contactos (los nodos Kad deben admitir cifrado)"
            )));
        }
        let added = self.inner.kad.add_contacts(usable);
        tracing::info!(total, added, "imported nodes.dat");
        self.save_kad_nodes();
        self.on_kad_status_changed();
        Ok(added)
    }

    pub(crate) fn save_kad_nodes(&self) {
        let data = ed2k_proto::kad::write_nodes_dat(&self.inner.kad.contacts_to_save());
        let path = self.config().data_dir.join(kad::NODES_FILE);
        tokio::task::spawn_blocking(move || {
            let tmp = path.with_extension("dat.tmp");
            let result = std::fs::write(&tmp, data).and_then(|()| std::fs::rename(&tmp, &path));
            if let Err(e) = result {
                tracing::warn!(error = %e, "could not save Kad contacts");
            }
        });
    }

    pub(crate) fn on_kad_status_changed(&self) {
        self.emit(Event::KadChanged);
        self.emit_status();
    }

    /// Active downloads, for periodic Kad source searches.
    /// What Kad may publish: our shared files, while sharing is on and our
    /// TCP port is reachable (HighID on the server, or a port forwarded by
    /// the VPN). A LowID client would need a buddy, which we do not do.
    pub(crate) fn kad_publishing(&self) -> Option<kad::Publishing> {
        let cfg = self.config();
        if !cfg.share_files {
            return None;
        }
        let forwarded = self.inner.forwarded_port.load(Ordering::Acquire) != 0;
        let reachable = self.public_addr().is_some() || forwarded;
        let shared: Vec<ed2k_proto::kad::PublishedFile> = self
            .state()
            .shared
            .iter()
            .map(|f| ed2k_proto::kad::PublishedFile {
                hash: f.hash,
                name: f.name.clone(),
                size: f.size,
            })
            .collect();
        // Notes need no reachable port: they are not a source.
        let mine = self.inner.notes.all_mine();
        let notes: Vec<(ed2k_proto::kad::PublishedFile, u8, String)> = shared
            .iter()
            .filter_map(|f| {
                mine.get(&f.hash)
                    .map(|n| (f.clone(), n.rating, n.comment.clone()))
            })
            .collect();
        let files = if reachable { shared } else { Vec::new() };
        (!files.is_empty() || !notes.is_empty()).then(|| kad::Publishing {
            files,
            notes,
            user_hash: self.inner.user_hash.0,
            tcp_port: self.tcp_port(),
            crypt: cfg.obfuscation.crypt_flags(),
        })
    }

    pub(crate) fn downloads_needing_sources(&self) -> Vec<(FileHash, u64)> {
        self.state()
            .downloads
            .iter()
            .filter(|d| matches!(d.state, DownloadState::Queued | DownloadState::Downloading))
            .map(|d| (d.hash, d.size))
            .collect()
    }

    pub(crate) fn on_kad_results(&self, id: u32, results: Vec<SearchResult>) {
        let update = {
            let mut st = self.state();
            let Some(search) = st.searches.get_mut(&id) else {
                return;
            };
            search.kad_results = search
                .kad_results
                .saturating_add(u32::try_from(results.len()).unwrap_or(u32::MAX));
            merge_results(search, results);
            (search.results.len(), search.state)
        };
        self.emit(Event::SearchUpdated {
            id,
            result_count: update.0,
            state: update.1,
        });
    }

    pub(crate) fn on_kad_search_done(&self, id: u32) {
        let update = {
            let mut st = self.state();
            let Some(search) = st.searches.get_mut(&id) else {
                return;
            };
            search.kad_running = false;
            if !search.global_running {
                search.state = SearchState::Finished;
            }
            (search.results.len(), search.state, search.kad_results)
        };
        tracing::info!(search = id, results = update.2, "Kad search finished");
        self.emit(Event::SearchUpdated {
            id,
            result_count: update.0,
            state: update.1,
        });
    }

    pub(crate) fn on_kad_sources(&self, hash: FileHash, sources: Vec<ed2k_proto::kad::KadSource>) {
        let found = sources.len();
        let sources: Vec<Source> = sources
            .into_iter()
            .map(|s| Source {
                client_id: ClientId::from_ip(s.ip),
                port: s.tcp_port,
                crypt: s.crypt,
                user_hash: Some(s.user_hash),
            })
            .collect();
        // Kad sources are HighID only, so no server is involved.
        let none = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);
        let (added, skipped) = self.inner.downloads.add_sources(self, &hash, sources, none);
        tracing::info!(file = %hash, found, added, skipped, "sources from Kad");
        if skipped > 0 {
            self.inner
                .skipped_plain_sources
                .fetch_add(skipped as u64, Ordering::Relaxed);
        }
        if added > 0 {
            self.emit(Event::DownloadsChanged);
        }
    }

    /// Servers for a global search: the list without the connected one,
    /// the most reliable and busiest first.
    pub(crate) fn global_search_targets(&self, max: usize) -> Vec<(String, String, u16)> {
        let st = self.state();
        let current = match &st.connection {
            ConnectionStatus::Connected { server_id, .. } => Some(server_id.clone()),
            _ => None,
        };
        let mut list: Vec<&ServerInfo> = st
            .servers
            .iter()
            .filter(|s| current.as_deref() != Some(s.id.as_str()))
            .collect();
        list.sort_by_key(|s| (s.failures.min(3), std::cmp::Reverse(s.users.unwrap_or(0))));
        list.into_iter()
            .take(max)
            .map(|s| {
                (
                    s.name.clone().unwrap_or_else(|| s.id.clone()),
                    s.host.clone(),
                    s.port,
                )
            })
            .collect()
    }

    /// A server's UDP status (flags, UDP key), cached for a while.
    pub(crate) async fn server_udp_status(
        &self,
        addr: SocketAddrV4,
    ) -> Option<ed2k_proto::server::ServerUdpStatus> {
        if let Some((status, at)) = self.state().udp_status.get(&addr).copied()
            && crate::global_search::status_is_fresh(at)
        {
            return Some(status);
        }
        let status = crate::server_conn::udp_status(*addr.ip(), addr.port()).await?;
        let mut st = self.state();
        if st.udp_status.len() > 1000 {
            st.udp_status
                .retain(|_, (_, at)| crate::global_search::status_is_fresh(*at));
        }
        st.udp_status
            .insert(addr, (status, std::time::Instant::now()));
        Some(status)
    }

    pub(crate) fn on_global_results(&self, id: u32, results: Vec<SearchResult>) {
        let count = {
            let mut st = self.state();
            let Some(search) = st.searches.get_mut(&id) else {
                return;
            };
            merge_results(search, results);
            search.results.len()
        };
        self.emit(Event::SearchUpdated {
            id,
            result_count: count,
            state: SearchState::Running,
        });
    }

    pub(crate) fn on_global_progress(&self, id: u32, asked: u32, skipped: u32) {
        let mut st = self.state();
        if let Some(search) = st.searches.get_mut(&id) {
            search.global_servers = asked;
            search.global_skipped = skipped;
        }
    }

    pub(crate) fn on_global_done(&self, id: u32) {
        let update = {
            let mut st = self.state();
            let Some(search) = st.searches.get_mut(&id) else {
                return;
            };
            search.global_running = false;
            if !search.kad_running {
                search.state = SearchState::Finished;
            }
            (search.results.len(), search.state)
        };
        self.emit(Event::SearchUpdated {
            id,
            result_count: update.0,
            state: update.1,
        });
    }

    /// Asks the server for the next page of the given search.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] if the search is gone,
    /// [`EngineError::InvalidInput`] if it is not the latest search or has no
    /// more pages, [`EngineError::NotConnected`] when not logged in.
    pub fn search_more(&self, id: u32) -> Result<()> {
        {
            let st = self.state();
            let s = st
                .searches
                .get(&id)
                .ok_or_else(|| EngineError::NotFound(format!("search {id}")))?;
            if st.active_search != Some(id) {
                return Err(EngineError::InvalidInput(
                    "only the latest search can load more results".into(),
                ));
            }
            if !s.more_available {
                return Err(EngineError::InvalidInput(
                    "the server has no more results".into(),
                ));
            }
        }
        self.send_now(ClientToServer::QueryMoreResults)?;
        if let Some(s) = self.state().searches.get_mut(&id) {
            s.state = SearchState::Running;
            s.more_available = false;
        }
        self.spawn_search_timeout(id);
        Ok(())
    }

    fn spawn_search_timeout(&self, id: u32) {
        let engine = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(SEARCH_TIMEOUT).await;
            let count = {
                let mut st = engine.state();
                match st.searches.get_mut(&id) {
                    // Global and Kad parts end on their own.
                    Some(s)
                        if s.state == SearchState::Running
                            && !s.global_running
                            && !s.kad_running =>
                    {
                        s.state = SearchState::Finished;
                        Some(s.results.len())
                    }
                    _ => None,
                }
            };
            if let Some(result_count) = count {
                engine.emit(Event::SearchUpdated {
                    id,
                    result_count,
                    state: SearchState::Finished,
                });
            }
        });
    }

    /// A search with its results.
    #[must_use]
    pub fn search_info(&self, id: u32) -> Option<SearchInfo> {
        let st = self.state();
        let known = known_hashes(&st);
        let downloaded: std::collections::HashSet<FileHash> =
            st.history.iter().map(|h| h.hash).collect();
        st.searches.get(&id).cloned().map(|mut s| {
            for r in &mut s.results {
                r.known = known.contains(&r.hash);
                r.downloaded = downloaded.contains(&r.hash);
                r.comments = self.inner.notes.remote_count(&r.hash);
            }
            s
        })
    }

    pub(crate) fn on_search_results(&self, results: Vec<SearchResult>, more_available: bool) {
        let update = {
            let mut st = self.state();
            let Some(id) = st.active_search else { return };
            let Some(search) = st.searches.get_mut(&id) else {
                return;
            };
            merge_results(search, results);
            // The global and Kad parts may still be bringing results in.
            if !search.global_running && !search.kad_running {
                search.state = SearchState::Finished;
            }
            search.more_available = more_available;
            (id, search.results.len(), search.state)
        };
        self.emit(Event::SearchUpdated {
            id: update.0,
            result_count: update.1,
            state: update.2,
        });
    }

    // -- downloads ---------------------------------------------------------

    /// The download queue with live progress.
    #[must_use]
    pub fn downloads(&self) -> Vec<DownloadInfo> {
        let list = self.state().downloads.clone();
        list.into_iter()
            .map(|mut d| {
                if let Some(live) = self.inner.downloads.live(&d.hash) {
                    d.transferred = live.transferred;
                    d.speed = live.speed;
                    d.sources = live.sources;
                    d.queued_sources = live.queued;
                    d.active_sources = live.active;
                    d.parts = live.parts;
                    d.part_fill = live.part_fill;
                    if live.error.is_some() {
                        d.error = live.error;
                    }
                    if d.state == DownloadState::Queued && live.speed > 0 {
                        d.state = DownloadState::Downloading;
                    }
                } else if d.state == DownloadState::Complete {
                    d.transferred = d.size;
                }
                d.my_rating = self.inner.notes.mine(&d.hash).map_or(0, |n| n.rating);
                d.comments = self.inner.notes.remote_count(&d.hash);
                d
            })
            .collect()
    }

    // -- history -------------------------------------------------------------

    /// Removes finished downloads from the transfer list. Their files stay
    /// in incoming and they stay in the history. Returns how many.
    pub fn clear_completed(&self) -> usize {
        let removed = {
            let mut st = self.state();
            let before = st.downloads.len();
            st.downloads.retain(|d| d.state != DownloadState::Complete);
            before - st.downloads.len()
        };
        if removed > 0 {
            self.save_downloads();
            self.emit(Event::DownloadsChanged);
            self.emit_status();
        }
        removed
    }

    /// Finished downloads, newest first.
    #[must_use]
    pub fn history(&self) -> Vec<HistoryEntry> {
        let mut list = self.state().history.clone();
        for h in &mut list {
            h.my_rating = self.inner.notes.mine(&h.hash).map_or(0, |n| n.rating);
            h.comments = self.inner.notes.remote_count(&h.hash);
        }
        list
    }

    /// A finished file still in incoming: a completed download, or one in the
    /// history. Opened through the incoming capability, so neither a crafted
    /// name nor a link swapped in afterwards can lead outside it.
    pub fn completed_file(&self, hash: &FileHash) -> Result<CompletedFile> {
        let name = {
            let st = self.state();
            st.downloads
                .iter()
                .find(|d| d.hash == *hash && d.state == DownloadState::Complete)
                .and_then(|d| d.file_name.clone())
                .or_else(|| {
                    st.history
                        .iter()
                        .find(|h| h.hash == *hash)
                        .map(|h| h.name.clone())
                })
        }
        .ok_or_else(|| EngineError::NotFound("completed file".into()))?;
        let file = self
            .inner
            .downloads
            .storage
            .open_completed(&name)
            .map_err(|e| match e.kind() {
                // Gone, or a name that is not a plain file in incoming.
                std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput => {
                    EngineError::NotFound("file in the downloads folder".into())
                }
                _ => EngineError::Io(e),
            })?;
        let path = self.config().incoming_dir.join(&name);
        Ok(CompletedFile { name, path, file })
    }

    /// Tests: puts an entry in the history as if it had been downloaded.
    #[cfg(test)]
    pub(crate) fn add_history_for_test(&self, entry: HistoryEntry) {
        self.state().history.push(entry);
    }

    /// Removes entries from the history (the files are not touched). Returns
    /// how many were removed.
    pub fn remove_history(&self, hashes: &[FileHash]) -> usize {
        let removed = {
            let mut st = self.state();
            let before = st.history.len();
            st.history.retain(|h| !hashes.contains(&h.hash));
            before - st.history.len()
        };
        if removed > 0 {
            self.save_history();
            self.emit(Event::HistoryChanged);
        }
        removed
    }

    /// Empties the history. Returns how many entries it had.
    pub fn clear_history(&self) -> usize {
        let removed = std::mem::take(&mut self.state().history).len();
        self.save_history();
        self.emit(Event::HistoryChanged);
        removed
    }

    fn save_history(&self) {
        let history = self.state().history.clone();
        persist::save_in_background(&self.config().data_dir, persist::HISTORY, history);
    }

    // -- comments ------------------------------------------------------------

    /// Comments and ratings of a file: ours and other people's.
    #[must_use]
    pub fn comments(&self, hash: FileHash) -> FileComments {
        self.inner
            .notes
            .comments(hash, self.inner.kad.searching_notes(&hash))
    }

    /// Sets (rating 0–5, comment up to 50 characters) or clears our note of
    /// a file. It is sent to whoever downloads it from us, published in Kad
    /// and given to the server as the file's rating.
    ///
    /// # Errors
    ///
    /// [`EngineError::InvalidInput`] for a rating above 5.
    pub fn set_comment(&self, hash: FileHash, rating: u8, comment: &str) -> Result<FileComments> {
        self.inner
            .notes
            .set_mine(hash, rating, comment)
            .map_err(EngineError::InvalidInput)?;
        self.inner.kad.note_changed(&hash);
        if self.state().shared.iter().any(|f| f.hash == hash) {
            self.offer_shared_now();
        }
        self.emit(Event::CommentsChanged { hash });
        self.emit(Event::DownloadsChanged);
        self.emit(Event::SharedChanged);
        self.emit(Event::HistoryChanged);
        Ok(self.comments(hash))
    }

    /// Searches Kad for other people's notes of a file.
    ///
    /// # Errors
    ///
    /// [`EngineError::InvalidInput`] when Kad is not connected or a search
    /// for it is already running.
    pub fn search_comments(&self, hash: FileHash, size: u64) -> Result<()> {
        if size == 0 {
            return Err(EngineError::InvalidInput("tamaño no válido".into()));
        }
        if !self.inner.kad.is_connected() {
            return Err(EngineError::InvalidInput(
                "Kad no está conectado: conéctalo para buscar comentarios".into(),
            ));
        }
        if !self.inner.kad.search_notes(hash, size, true) {
            return Err(EngineError::InvalidInput(
                "ya se están buscando comentarios; espera unos segundos".into(),
            ));
        }
        self.emit(Event::CommentsChanged { hash });
        Ok(())
    }

    /// Our note of a file, for the uploader.
    pub(crate) fn my_note(&self, hash: &FileHash) -> Option<FileNote> {
        self.inner.notes.mine(hash)
    }

    /// A source sent its rating and comment of the file we download from it.
    pub(crate) fn on_peer_note(
        &self,
        hash: FileHash,
        user: ed2k_proto::UserHash,
        nick: Option<&str>,
        rating: u8,
        comment: String,
    ) {
        let name = self
            .state()
            .downloads
            .iter()
            .find(|d| d.hash == hash)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        let note = notes::from_peer(nick, name, rating, comment, now_secs());
        if self
            .inner
            .notes
            .add_remote(hash, format!("peer:{user}"), note)
        {
            tracing::info!(%hash, rating, "comment received from a source");
            self.emit(Event::CommentsChanged { hash });
            self.emit(Event::DownloadsChanged);
        }
    }

    pub(crate) fn on_kad_notes(&self, hash: FileHash, notes: Vec<ed2k_proto::kad::KadNote>) {
        let mut changed = false;
        for n in notes {
            let note = RemoteNote {
                origin: NoteOrigin::Kad,
                from: "Kad".to_owned(),
                name: n.name,
                rating: n.rating,
                comment: n.comment,
                at: now_secs(),
            };
            changed |=
                self.inner
                    .notes
                    .add_remote(hash, format!("kad:{:032x}", n.publisher.0), note);
        }
        if changed {
            self.emit(Event::CommentsChanged { hash });
            self.emit(Event::DownloadsChanged);
            self.emit(Event::HistoryChanged);
        }
    }

    /// Adds a file to the download queue and starts looking for it.
    ///
    /// # Errors
    ///
    /// [`EngineError::InvalidInput`] for a bad link, empty name, zero size or
    /// not enough free space; [`EngineError::AlreadyExists`] when the file is
    /// queued or shared; [`EngineError::Io`] when the partial file cannot be
    /// created.
    pub fn add_download(&self, req: AddDownload) -> Result<DownloadInfo> {
        let (hash, name, size) = match req {
            AddDownload::Link { link } => match link.parse::<Ed2kLink>()? {
                Ed2kLink::File { name, size, hash } => (hash, name, size),
                _ => return Err(EngineError::InvalidInput("not a file link".into())),
            },
            AddDownload::File { hash, name, size } => (hash, name, size),
        };
        // The display name; the on-disk name is sanitised again at the end.
        let name = sanitize_file_name(&name);
        if name.is_empty() || size == 0 {
            return Err(EngineError::InvalidInput(
                "file name and size are required".into(),
            ));
        }
        if let Some(free) = Storage::temp_free_space(&self.config().temp_dir)
            && free < size
        {
            return Err(EngineError::InvalidInput(format!(
                "not enough free space in temp ({free} bytes free, {size} needed)"
            )));
        }

        let info = {
            let mut st = self.state();
            if st.downloads.iter().any(|d| d.hash == hash) {
                return Err(EngineError::AlreadyExists(format!("download {hash}")));
            }
            if st.shared.iter().any(|f| f.hash == hash) {
                return Err(EngineError::AlreadyExists(format!("shared file {hash}")));
            }
            let info = DownloadInfo {
                hash,
                link: Ed2kLink::File {
                    name: name.clone(),
                    size,
                    hash,
                }
                .to_string(),
                name,
                size,
                state: DownloadState::Queued,
                transferred: 0,
                speed: 0,
                sources: 0,
                queued_sources: 0,
                active_sources: 0,
                parts: String::new(),
                part_fill: Vec::new(),
                file_name: None,
                error: None,
                added_at: now_secs(),
                my_rating: 0,
                comments: 0,
            };
            st.downloads.push(info.clone());
            info
        };
        if let Err(e) = self.inner.downloads.activate(self, &info) {
            self.state().downloads.retain(|d| d.hash != hash);
            return Err(EngineError::Io(e));
        }
        self.save_downloads();
        self.emit(Event::DownloadsChanged);
        self.emit_status();
        self.inner.kad.search_sources(info.hash, info.size, true);
        self.inner.kad.search_notes(info.hash, info.size, false);
        // Best effort: periodic requery covers the disconnected case.
        let _ = self.send_now(ClientToServer::GetSources {
            hash,
            size,
            obfuscated: false,
        });
        Ok(info)
    }

    /// Removes a download from the queue and deletes its partial data.
    /// Completed files in incoming are never touched.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] when it is not queued.
    pub fn remove_download(&self, hash: FileHash) -> Result<()> {
        let was_complete = {
            let mut st = self.state();
            let Some(pos) = st.downloads.iter().position(|d| d.hash == hash) else {
                return Err(EngineError::NotFound(format!("download {hash}")));
            };
            st.downloads.remove(pos).state == DownloadState::Complete
        };
        if !was_complete {
            self.inner.downloads.remove(&hash);
        }
        self.save_downloads();
        self.emit(Event::DownloadsChanged);
        self.emit_status();
        Ok(())
    }

    /// Pauses (`true`) or resumes (`false`) a download.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] when it is not queued; [`EngineError::Io`]
    /// when the partial file cannot be reopened.
    pub fn set_paused(&self, hash: FileHash, paused: bool) -> Result<()> {
        let info = {
            let mut st = self.state();
            let d = st
                .downloads
                .iter_mut()
                .find(|d| d.hash == hash)
                .ok_or_else(|| EngineError::NotFound(format!("download {hash}")))?;
            if d.state == DownloadState::Complete {
                return Ok(());
            }
            d.state = if paused {
                DownloadState::Paused
            } else {
                DownloadState::Queued
            };
            if !paused {
                d.error = None;
            }
            d.clone()
        };
        if paused {
            self.inner.downloads.deactivate(&hash);
        } else {
            self.inner.downloads.activate(self, &info)?;
            let _ = self.send_now(ClientToServer::GetSources {
                hash,
                size: info.size,
                obfuscated: false,
            });
        }
        self.save_downloads();
        self.emit(Event::DownloadsChanged);
        Ok(())
    }

    pub(crate) fn on_found_sources(&self, hash: FileHash, sources: Vec<Source>) {
        let Some(server) = self.state().server_addr else {
            return;
        };
        let total = sources.len();
        let (added, skipped) = self
            .inner
            .downloads
            .add_sources(self, &hash, sources, server);
        tracing::info!(file = %hash, total, added, skipped, "sources from the server");
        if skipped > 0 {
            self.inner
                .skipped_plain_sources
                .fetch_add(skipped as u64, Ordering::Relaxed);
            if skipped == total {
                tracing::warn!(
                    file = %hash,
                    "all {skipped} sources were skipped: none can be reached with obfuscation \
                     (the server sent no crypt data for them)"
                );
            }
        }
        if added > 0 {
            self.emit(Event::DownloadsChanged);
        }
    }

    pub(crate) fn on_corrupt_part(&self, name: &str, part: usize, bad: &[Ipv4Addr]) {
        self.log(
            "warn",
            format!("part {part} of \"{name}\" failed its hash check; downloading it again"),
        );
        DownloadManager::corrupt_contributors(self, bad);
        self.emit(Event::SecurityChanged);
    }

    fn mark_download_error(&self, hash: FileHash, error: &str) {
        {
            let mut st = self.state();
            if let Some(d) = st.downloads.iter_mut().find(|d| d.hash == hash) {
                d.state = DownloadState::Error;
                d.error = Some(error.to_owned());
            }
        }
        self.log("error", error.to_owned());
        self.save_downloads();
        self.emit(Event::DownloadsChanged);
    }

    /// Every part verified: move the file into incoming.
    pub(crate) fn on_download_finished(&self, hash: FileHash) {
        let engine = self.clone();
        tokio::task::spawn_blocking(move || match engine.inner.downloads.finalize(&hash) {
            Ok(file_name) => {
                {
                    let mut st = engine.state();
                    if let Some(d) = st.downloads.iter_mut().find(|d| d.hash == hash) {
                        d.state = DownloadState::Complete;
                        d.transferred = d.size;
                        d.file_name = Some(file_name.clone());
                        d.error = None;
                    }
                    if let Some(d) = st.downloads.iter().find(|d| d.hash == hash).cloned() {
                        st.history.retain(|h| h.hash != hash);
                        st.history.insert(0, history_entry(&d, now_secs()));
                        st.history.truncate(MAX_HISTORY);
                    }
                }
                engine.save_history();
                engine.emit(Event::HistoryChanged);
                engine.log("info", format!("download complete: {file_name}"));
                engine.save_downloads();
                engine.emit(Event::DownloadsChanged);
                engine.rescan_shared();
            }
            Err(e) => engine
                .mark_download_error(hash, &format!("cannot move finished file to incoming: {e}")),
        });
    }

    async fn scheduler_loop(self) {
        let mut tick = tokio::time::interval(SCHEDULE_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut n: u32 = 0;
        let mut last_live = String::new();
        let mut last_up = String::new();
        loop {
            tick.tick().await;
            n = n.wrapping_add(1);
            if self.ensure_tunnel().is_ok() {
                self.inner.downloads.schedule(&self);
            }
            if n.is_multiple_of(SAVE_EVERY_TICKS) {
                self.inner.downloads.save_dirty();
            }
            if self.ensure_tunnel().is_ok() {
                let callbacks = self.inner.uploads.tick();
                self.spawn_upload_callbacks(callbacks);
            }
            let up = self.inner.uploads.view(0);
            let up_live: String = up
                .active
                .iter()
                .map(|u| format!("{}:{}:{};", u.id, u.sent, u.speed))
                .chain(std::iter::once(format!("q{}", up.queue.len())))
                .collect();
            if up_live != last_up {
                last_up = up_live;
                self.emit(Event::UploadsChanged);
                self.emit_status();
            }
            // Push progress to the UI only when something moved.
            let live: String = self
                .downloads()
                .iter()
                .map(|d| {
                    format!(
                        "{}:{}:{}:{};",
                        d.transferred, d.speed, d.sources, d.active_sources
                    )
                })
                .collect();
            if live != last_live {
                last_live = live;
                self.emit(Event::DownloadsChanged);
                // Carries the total speed shown in the status bar.
                self.emit_status();
            }
        }
    }

    async fn source_requery_loop(self) {
        let mut tick = tokio::time::interval(SOURCE_REQUERY_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await; // first tick fires immediately; login already asks.
        loop {
            tick.tick().await;
            if !self.is_logged_in() {
                continue;
            }
            let wanted: Vec<(FileHash, u64)> = self
                .state()
                .downloads
                .iter()
                .filter(|d| matches!(d.state, DownloadState::Queued | DownloadState::Downloading))
                .map(|d| (d.hash, d.size))
                .collect();
            for (hash, size) in wanted {
                let Some(tx) = self.cmd_sender() else { break };
                if tx
                    .send(ClientToServer::GetSources {
                        hash,
                        size,
                        obfuscated: false,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
                tokio::time::sleep(SOURCE_REQUEST_SPACING).await;
            }
        }
    }

    /// Follows the port the VPN forwards (gluetun rewrites the file when the
    /// lease changes). On change the listener rebinds and we log in again so
    /// the server learns the new port.
    async fn port_file_loop(self, path: std::path::PathBuf) {
        let mut tick = tokio::time::interval(PORT_FILE_POLL);
        loop {
            tick.tick().await;
            let Ok(text) = tokio::fs::read_to_string(&path).await else {
                continue;
            };
            let Some(port) = text.trim().parse::<u16>().ok().filter(|p| *p >= 1024) else {
                continue;
            };
            self.inner.forwarded_port.store(port, Ordering::Release);
            if port == self.tcp_port() {
                continue;
            }
            self.inner.tcp_port.store(port, Ordering::Release);
            let _ = self.inner.port_tx.send(port);
            self.log("info", format!("VPN forwarded port is now {port}"));
            self.emit(Event::SecurityChanged);
            let reconnect = match &self.state().connection {
                ConnectionStatus::Connected { server_id, .. }
                | ConnectionStatus::Connecting { server_id } => Some(server_id.clone()),
                ConnectionStatus::Disconnected => None,
            };
            if let Some(id) = reconnect
                && let Err(e) = self.connect(Some(&id))
            {
                self.log("warn", format!("reconnect after port change failed: {e}"));
            }
        }
    }

    // -- settings ----------------------------------------------------------

    /// Editable settings with their locks and limits.
    #[must_use]
    pub fn settings(&self) -> SettingsView {
        let c = self.config();
        let mut restart_required = Vec::new();
        if c.rotate_user_hash != self.inner.rotate_at_start {
            restart_required.push("rotateUserHash");
        }
        SettingsView {
            values: Settings::from_config(&c),
            locked: c.locked.iter().copied().collect(),
            restart_required,
            fixed: FixedSettings {
                data_dir: c.data_dir.display().to_string(),
                incoming_dir: c.incoming_dir.display().to_string(),
                temp_dir: c.temp_dir.display().to_string(),
                require_interface: c.require_interface.clone(),
                port_from_vpn: c.port_file.is_some(),
            },
            limits: settings::limits(),
        }
    }

    /// Changes settings, saves them and applies what can be applied live.
    ///
    /// # Errors
    ///
    /// [`EngineError::InvalidInput`] when a field is locked by the
    /// environment or a value is out of range.
    pub fn update_settings(&self, update: SettingsUpdate) -> Result<SettingsView> {
        let before = self.config();
        if let Some(f) = update
            .fields()
            .into_iter()
            .find(|f| before.locked.contains(f))
        {
            let vpn = before.require_interface.is_some() || before.port_file.is_some();
            return Err(EngineError::InvalidInput(if f == "upnp" && vpn {
                "Con la VPN no se usa UPnP: el puerto lo abre la VPN, y UPnP abriría el router \
                 de casa fuera del túnel."
                    .to_owned()
            } else {
                format!(
                    "«{f}» lo fija una variable de entorno (docker-compose.yml, rustmule.env o \
                     la app); quítala para gestionarlo desde aquí"
                )
            }));
        }
        let update = update
            .validate(&before)
            .map_err(EngineError::InvalidInput)?;
        // Open the new downloads folder first: if that fails, nothing changes.
        let new_incoming = match &update.incoming_dir {
            Some(d) if std::path::Path::new(d) != before.incoming_dir => Some(
                crate::storage::Storage::open_incoming(std::path::Path::new(d)).map_err(|e| {
                    EngineError::InvalidInput(format!("no se puede usar «{d}»: {e}"))
                })?,
            ),
            _ => None,
        };
        let after = {
            let mut c = self
                .inner
                .config
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            update.apply(&mut c);
            c.clone()
        };

        // Persist on top of what was saved before.
        let saved =
            persist::load::<SettingsUpdate>(&after.data_dir, SETTINGS_FILE).unwrap_or_default();
        let merged = update.merged_over(saved).without_locked(&after);
        persist::save_in_background(&after.data_dir, SETTINGS_FILE, merged);

        // Live effects.
        if let Some(dir) = new_incoming {
            self.inner.downloads.storage.set_incoming(dir);
            self.log(
                "info",
                format!(
                    "downloads folder is now {}; files already downloaded stay in {}",
                    after.incoming_dir.display(),
                    before.incoming_dir.display()
                ),
            );
        }
        if after.max_sessions_per_file != before.max_sessions_per_file {
            self.inner
                .downloads
                .set_per_file(after.max_sessions_per_file);
        }
        if after.max_peer_connections != before.max_peer_connections {
            self.inner
                .downloads
                .set_max_connections(after.max_peer_connections);
        }
        if after.share_files != before.share_files {
            self.inner.uploads.set_enabled(after.share_files);
            self.log(
                "info",
                if after.share_files {
                    "sharing on: completed files are announced and served"
                } else {
                    "sharing off: uploads stopped and files no longer announced"
                },
            );
            self.emit(Event::UploadsChanged);
        }
        if after.upload_slots != before.upload_slots {
            let callbacks = self.inner.uploads.set_slots(after.upload_slots);
            self.spawn_upload_callbacks(callbacks);
        }
        if after.upload_limit_kbps != before.upload_limit_kbps {
            self.inner
                .uploads
                .throttle
                .set_kbps(after.upload_limit_kbps);
        }
        if after.shared_dirs != before.shared_dirs
            || after.share_files != before.share_files
            || after.incoming_dir != before.incoming_dir
        {
            // Rescanning also re-announces the list (or an empty one).
            self.rescan_shared();
        }
        if after.kad_enabled != before.kad_enabled {
            self.inner.kad.set_enabled(after.kad_enabled);
            self.on_kad_status_changed();
        }
        if after.upnp != before.upnp {
            let _ = self.inner.upnp_tx.send(after.upnp);
        }
        if !after.rotate_user_hash && self.inner.rotate_at_start {
            // Keep this session's identity from now on.
            persist::save_in_background(
                &after.data_dir,
                persist::IDENTITY,
                Identity {
                    user_hash: self.inner.user_hash,
                },
            );
        }
        let port_changed = after.tcp_port != before.tcp_port && after.port_file.is_none();
        if port_changed {
            self.inner.tcp_port.store(after.tcp_port, Ordering::Release);
            let _ = self.inner.port_tx.send(after.tcp_port);
        }
        // A new nickname, port or obfuscation policy reaches the server on
        // the next login.
        let relogin = port_changed
            || after.nickname != before.nickname
            || after.obfuscation != before.obfuscation;
        if relogin {
            let current = match &self.state().connection {
                ConnectionStatus::Connected { server_id, .. }
                | ConnectionStatus::Connecting { server_id } => Some(server_id.clone()),
                ConnectionStatus::Disconnected => None,
            };
            if let Some(id) = current {
                let _ = self.connect(Some(&id));
            }
        }

        self.log("info", "settings saved");
        self.emit(Event::SettingsChanged);
        self.emit(Event::SecurityChanged);
        self.emit_status();
        Ok(self.settings())
    }

    // -- security ----------------------------------------------------------

    /// Security and privacy status.
    #[must_use]
    pub fn security_status(&self) -> SecurityStatus {
        let g = &self.inner.guard;
        let load = |c: &AtomicU64| c.load(Ordering::Relaxed);
        let fwd = self.inner.forwarded_port.load(Ordering::Acquire);
        SecurityStatus {
            obfuscation: self.config().obfuscation,
            tunnel: self
                .config()
                .require_interface
                .as_ref()
                .map(|i| TunnelStatus {
                    interface: i.clone(),
                    up: interface_up(i),
                }),
            tcp_port: self.tcp_port(),
            forwarded_port: (fwd != 0).then_some(fwd),
            upnp: self
                .inner
                .upnp_status
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
            rotate_user_hash: self.config().rotate_user_hash,
            share_files: self.config().share_files,
            ipfilter_ranges: g.filter_len(),
            bans: g.bans(),
            counters: SecurityCounters {
                rejected_not_public: load(&g.stats.rejected_not_public),
                rejected_filtered: load(&g.stats.rejected_filtered),
                rejected_banned: load(&g.stats.rejected_banned),
                rejected_plain: load(&g.stats.rejected_plain),
                rejected_limit: load(&g.stats.rejected_limit),
                handshake_failures: load(&g.stats.handshake_failures),
                protocol_violations: load(&g.stats.protocol_violations),
                corrupt_parts: load(&g.stats.corrupt_parts),
                skipped_plain_sources: load(&self.inner.skipped_plain_sources),
            },
            incoming_dir: self.config().incoming_dir.display().to_string(),
        }
    }

    /// Lifts a ban.
    ///
    /// # Errors
    ///
    /// [`EngineError::InvalidInput`] for a bad address,
    /// [`EngineError::NotFound`] when it is not banned.
    pub fn unban(&self, ip: &str) -> Result<()> {
        let ip: Ipv4Addr = ip
            .parse()
            .map_err(|_| EngineError::InvalidInput("not an IPv4 address".into()))?;
        if self.inner.guard.unban(ip) {
            self.emit(Event::SecurityChanged);
            Ok(())
        } else {
            Err(EngineError::NotFound(format!("ban for {ip}")))
        }
    }

    /// Saves download progress (call on shutdown).
    pub fn shutdown(&self) {
        self.disconnect();
        self.inner.downloads.save_all();
    }

    // -- shared files ------------------------------------------------------

    /// Shared files.
    #[must_use]
    pub fn shared(&self) -> Vec<SharedFileInfo> {
        let mut files = self.state().shared.clone();
        for f in &mut files {
            (f.uploaded, f.requests) = self.inner.uploads.file_stats(&f.hash);
            f.my_rating = self.inner.notes.mine(&f.hash).map_or(0, |n| n.rating);
            f.comments = self.inner.notes.remote_count(&f.hash);
        }
        files
    }

    /// Uploads in progress and the queue.
    #[must_use]
    pub fn uploads_view(&self) -> UploadsView {
        self.inner.uploads.view(self.config().upload_limit_kbps)
    }

    pub(crate) fn uploads(&self) -> &upload::Uploads {
        &self.inner.uploads
    }

    /// A shared file to serve, if sharing is on.
    pub(crate) fn served_file(&self, hash: &FileHash) -> Option<Arc<shared::ServedFile>> {
        if !self.config().share_files {
            return None;
        }
        self.state().served.get(hash).cloned()
    }

    /// Folders whose files we share: incoming plus the extra ones.
    pub(crate) fn share_roots(&self) -> Vec<std::path::PathBuf> {
        let cfg = self.config();
        let mut roots = vec![cfg.incoming_dir.clone()];
        roots.extend(cfg.shared_dirs.iter().cloned());
        roots
    }

    /// An upload slot ended: give it to the next waiter.
    pub(crate) fn end_upload_slot(&self, id: u64) {
        let callbacks = self.inner.uploads.release(id);
        self.spawn_upload_callbacks(callbacks);
        self.emit(Event::UploadsChanged);
    }

    fn spawn_upload_callbacks(&self, callbacks: Vec<upload::Callback>) {
        for cb in callbacks {
            tokio::spawn(upload::callback(self.clone(), cb));
        }
    }

    /// Deletes a shared file from disk, by hash, and rescans.
    ///
    /// Only files our own scan found, inside the incoming folder or a shared
    /// folder, can be deleted.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] for an unknown hash,
    /// [`EngineError::InvalidInput`] when the file cannot be deleted (read-only
    /// folder, not a regular file), [`EngineError::Io`] otherwise.
    pub async fn delete_shared(&self, hash: FileHash) -> Result<()> {
        let file = self
            .state()
            .shared
            .iter()
            .find(|f| f.hash == hash)
            .cloned()
            .ok_or_else(|| EngineError::NotFound("shared file".into()))?;
        let cfg = self.config();
        let mut roots = vec![cfg.incoming_dir.clone()];
        roots.extend(cfg.shared_dirs.iter().cloned());
        let path = std::path::PathBuf::from(&file.path);
        let result = tokio::task::spawn_blocking(move || shared::delete_blocking(&roots, &path))
            .await
            .map_err(|_| EngineError::InvalidInput("delete was interrupted".into()))?;
        match result {
            Ok(()) => {
                tracing::info!(file = %file.name, hash = %hash, "deleted shared file from disk");
                {
                    let mut st = self.state();
                    st.shared.retain(|f| f.hash != hash);
                    let mut served = (*st.served).clone();
                    served.remove(&hash);
                    st.served = Arc::new(served);
                }
                self.emit(Event::SharedChanged);
                self.emit_status();
                self.rescan_shared();
                Ok(())
            }
            Err(shared::DeleteError::ReadOnly) => Err(EngineError::InvalidInput(
                "the folder is mounted read-only; remove the file from the host or mount it without :ro".into(),
            )),
            Err(shared::DeleteError::Outside) => Err(EngineError::InvalidInput(
                "only regular files inside the shared folders can be deleted".into(),
            )),
            Err(shared::DeleteError::Io(e)) => {
                tracing::warn!(file = %file.name, error = %e, "could not delete shared file");
                Err(EngineError::Io(e))
            }
        }
    }

    /// Rescans shared folders in the background. Does nothing if a scan is
    /// already running.
    pub fn rescan_shared(&self) {
        if self.inner.scan_running.swap(true, Ordering::AcqRel) {
            return;
        }
        let engine = self.clone();
        tokio::task::spawn_blocking(move || {
            shared::scan_blocking(&engine);
            engine.inner.scan_running.store(false, Ordering::Release);
        });
    }

    pub(crate) fn set_hashing(&self, progress: Option<HashingProgress>) {
        self.state().hashing = progress;
        self.emit_status();
    }

    pub(crate) fn set_shared(&self, files: Vec<SharedFileInfo>, served: shared::ServedIndex) {
        let count = files.len();
        let (client_id, _) = self.current_client_id_and_server();
        let offer = self.offer_list(&files);
        {
            let mut st = self.state();
            st.shared = files;
            st.served = Arc::new(served);
        }
        self.emit(Event::SharedChanged);
        self.emit_status();
        self.log("info", format!("{count} files in shared folders"));
        let _ = self.send_now(ClientToServer::OfferFiles {
            client_id,
            port: self.tcp_port(),
            files: offer,
        });
    }

    /// Files we announce to the server, with our ratings: none while sharing
    /// is off.
    fn offer_list(&self, shared: &[SharedFileInfo]) -> Vec<OfferedFile> {
        if self.config().share_files {
            offer_list(shared, &self.inner.notes.all_mine())
        } else {
            Vec::new()
        }
    }

    /// Sends the server our current list again (a rating changed).
    fn offer_shared_now(&self) {
        let (client_id, _) = self.current_client_id_and_server();
        let offer = {
            let st = self.state();
            self.offer_list(&st.shared)
        };
        let _ = self.send_now(ClientToServer::OfferFiles {
            client_id,
            port: self.tcp_port(),
            files: offer,
        });
    }

    pub(crate) fn is_current_connection(&self, generation: u64) -> bool {
        self.is_current(generation)
    }
}

/// True when a network interface exists and is not administratively down.
fn interface_up(name: &str) -> bool {
    // Interface names are short alphanumerics; refuse anything else so the
    // value cannot steer the path.
    if name.is_empty()
        || name.len() > 15
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return false;
    }
    let base = std::path::Path::new("/sys/class/net").join(name);
    if !base.exists() {
        return false;
    }
    std::fs::read_to_string(base.join("operstate")).map_or(true, |s| s.trim() != "down")
}

fn offer_list(shared: &[SharedFileInfo], notes: &HashMap<FileHash, FileNote>) -> Vec<OfferedFile> {
    shared
        .iter()
        .take(MAX_OFFERED_FILES)
        .map(|f| OfferedFile {
            hash: f.hash,
            name: f.name.clone(),
            size: f.size,
            rating: notes.get(&f.hash).map_or(0, |n| n.rating),
        })
        .collect()
}

/// Adds results to a search, deduplicated by hash, most sources first.
fn merge_results(search: &mut SearchInfo, results: Vec<SearchResult>) {
    for r in results {
        let (Some(name), Some(size)) = (r.name, r.size) else {
            continue;
        };
        let sources = r.sources.unwrap_or(0);
        if let Some(existing) = search.results.iter_mut().find(|e| e.hash == r.hash) {
            existing.sources = existing.sources.max(sources);
            // Keep whatever extra information any of the answers carried.
            existing.artist = existing.artist.take().or(r.artist);
            existing.album = existing.album.take().or(r.album);
            existing.title = existing.title.take().or(r.title);
            existing.length_secs = existing.length_secs.or(r.length_secs);
            existing.bitrate = existing.bitrate.or(r.bitrate);
            existing.codec = existing.codec.take().or(r.codec);
            existing.rating = existing.rating.or(r.rating);
            existing.format = existing.format.take().or(r.format);
            continue;
        }
        if search.results.len() >= MAX_SEARCH_RESULTS {
            continue;
        }
        let link = Ed2kLink::File {
            name: name.clone(),
            size,
            hash: r.hash,
        }
        .to_string();
        search.results.push(SearchEntry {
            hash: r.hash,
            name,
            size,
            file_type: r.file_type,
            sources,
            complete_sources: r.complete_sources.unwrap_or(0),
            artist: r.artist,
            length_secs: r.length_secs,
            bitrate: r.bitrate,
            codec: r.codec,
            album: r.album,
            title: r.title,
            rating: r.rating,
            format: r.format,
            comments: 0,
            link,
            known: false,
            downloaded: false,
        });
    }
    search.results.sort_by_key(|r| std::cmp::Reverse(r.sources));
}

fn history_entry(d: &DownloadInfo, completed_at: u64) -> HistoryEntry {
    HistoryEntry {
        hash: d.hash,
        name: d.file_name.clone().unwrap_or_else(|| d.name.clone()),
        size: d.size,
        added_at: d.added_at,
        completed_at,
        link: d.link.clone(),
        my_rating: 0,
        comments: 0,
    }
}

fn known_hashes(st: &State) -> HashSet<FileHash> {
    st.downloads
        .iter()
        .map(|d| d.hash)
        .chain(st.shared.iter().map(|f| f.hash))
        .collect()
}

/// Strips path separators and control characters so a hostile name cannot
/// escape the incoming folder.
fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    cleaned.trim().trim_matches('.').trim().to_owned()
}

fn parse_host_port(s: &str) -> Option<(String, u16)> {
    let (host, port) = s.trim().rsplit_once(':')?;
    let port = port.parse().ok().filter(|p| *p != 0)?;
    (!host.is_empty()).then(|| (host.to_owned(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(sanitize_file_name("  ok name.mp3 "), "ok name.mp3");
        assert_eq!(sanitize_file_name(".."), "");
    }

    #[test]
    fn parses_host_port() {
        assert_eq!(
            parse_host_port("1.2.3.4:4661"),
            Some(("1.2.3.4".into(), 4661))
        );
        assert_eq!(parse_host_port("example.org:0"), None);
        assert_eq!(parse_host_port("nope"), None);
    }

    fn test_config(dir: &std::path::Path) -> Config {
        Config {
            tcp_port: 0,
            data_dir: dir.join("config"),
            incoming_dir: dir.join("incoming"),
            temp_dir: dir.join("temp"),
            ..Config::default()
        }
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rustmule-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[tokio::test]
    async fn download_queue_round_trip() {
        let dir = temp_dir("queue");
        let engine = Engine::start(test_config(&dir)).await.unwrap();
        let link = "ed2k://|file|test.iso|1000|A448017AAF21D8525FC10AE87AA6729D|/".to_owned();
        let d = engine
            .add_download(AddDownload::Link { link: link.clone() })
            .unwrap();
        assert_eq!(d.name, "test.iso");
        assert!(matches!(
            engine.add_download(AddDownload::Link { link }),
            Err(EngineError::AlreadyExists(_))
        ));
        engine.set_paused(d.hash, true).unwrap();
        assert_eq!(engine.downloads()[0].state, DownloadState::Paused);
        engine.remove_download(d.hash).unwrap();
        assert!(engine.downloads().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn search_needs_connection() {
        let dir = temp_dir("search");
        let engine = Engine::start(test_config(&dir)).await.unwrap();
        let err = engine
            .search(SearchRequest {
                text: "debian".into(),
                file_type: None,
                min_size: None,
                max_size: None,
                extension: None,
                global: false,
                kad: false,
            })
            .unwrap_err();
        assert!(matches!(err, EngineError::NotConnected));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn servers_add_and_remove() {
        let dir = temp_dir("servers");
        let engine = Engine::start(test_config(&dir)).await.unwrap();
        let s = engine
            .add_server("10.0.0.1", 4661, Some("test".into()))
            .unwrap();
        assert!(engine.add_server("10.0.0.1", 4661, None).is_err());
        assert_eq!(engine.servers().len(), 1);
        engine.remove_server(&s.id).unwrap();
        assert!(engine.servers().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[tokio::test]
    async fn downloads_folder_changes_live_and_survives_a_missing_disk() {
        let dir = temp_dir("incoming-live");
        let new = dir.join("otra carpeta");
        std::fs::create_dir_all(&new).unwrap();
        let engine = Engine::start(test_config(&dir)).await.unwrap();
        let view = engine
            .update_settings(SettingsUpdate {
                incoming_dir: Some(new.display().to_string()),
                nickname: Some("pepe".into()),
                ..SettingsUpdate::default()
            })
            .unwrap();
        let canon = new.canonicalize().unwrap();
        assert_eq!(view.values.incoming_dir, canon.display().to_string());

        // The next finished download lands in the new folder, no restart.
        let hash: FileHash = "A448017AAF21D8525FC10AE87AA6729D".parse().unwrap();
        let storage = &engine.inner.downloads.storage;
        drop(storage.open_part(&hash, 3).unwrap());
        let name = storage.finalize(&hash, "hola.txt").unwrap();
        assert!(canon.join(&name).is_file());
        assert!(!dir.join("incoming").join(&name).exists());
        drop(engine);

        // Saved: used on the next start.
        let engine = Engine::start(test_config(&dir)).await.unwrap();
        assert_eq!(engine.incoming_dir(), canon);
        drop(engine);

        // The disk is gone: back to the default, the other settings kept.
        std::fs::remove_dir_all(&new).unwrap();
        let engine = Engine::start(test_config(&dir)).await.unwrap();
        assert_eq!(engine.incoming_dir(), dir.join("incoming"));
        assert_eq!(engine.settings().values.nickname, "pepe");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_locked_downloads_folder_cannot_be_changed() {
        let dir = temp_dir("incoming-locked");
        let mut config = test_config(&dir);
        config.locked.insert("incomingDir");
        let engine = Engine::start(config).await.unwrap();
        let err = engine
            .update_settings(SettingsUpdate {
                incoming_dir: Some(dir.display().to_string()),
                ..SettingsUpdate::default()
            })
            .unwrap_err();
        assert!(matches!(err, EngineError::InvalidInput(_)));
        assert_eq!(engine.incoming_dir(), dir.join("incoming"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

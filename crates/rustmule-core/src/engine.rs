use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddrV4;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ed2k_proto::link::Ed2kLink;
use ed2k_proto::server::{ClientToServer, OfferedFile, SearchQuery, SearchResult, Source};
use ed2k_proto::{ClientId, FileHash, UserHash, server_met};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::error::{EngineError, Result};
use crate::model::{
    AddDownload, ConnectionStatus, DownloadInfo, DownloadState, Event, HashingProgress,
    SearchEntry, SearchInfo, SearchRequest, SearchState, ServerInfo, ServerMessage, SharedFileInfo,
    Status,
};
use crate::{listener, persist, server_conn, shared};

const MAX_SERVER_MESSAGES: usize = 200;
const MAX_SEARCHES: usize = 20;
const MAX_SERVERS: usize = 500;
const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);
const RECONNECT_DELAY: Duration = Duration::from_secs(30);
/// eD2k servers penalise clients that ask for sources too often.
const SOURCE_REQUERY_INTERVAL: Duration = Duration::from_secs(20 * 60);
const SOURCE_REQUEST_SPACING: Duration = Duration::from_secs(2);
/// Files offered right after login; servers cap this anyway.
const MAX_OFFERED_FILES: usize = 300;
/// Sources asked for right after login.
const MAX_SOURCE_REQUESTS_AT_LOGIN: usize = 15;

/// Handle to a running client. Clone it freely.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    config: Config,
    user_hash: UserHash,
    state: Mutex<State>,
    conn: Mutex<Option<ConnHandle>>,
    events: broadcast::Sender<Event>,
    scan_running: AtomicBool,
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
    downloads: Vec<DownloadInfo>,
    download_sources: HashMap<FileHash, HashSet<Source>>,
    shared: Vec<SharedFileInfo>,
    hashing: Option<HashingProgress>,
}

#[derive(serde::Serialize, serde::Deserialize)]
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
    pub async fn start(config: Config) -> Result<Self> {
        for dir in [&config.data_dir, &config.incoming_dir, &config.temp_dir] {
            tokio::fs::create_dir_all(dir).await?;
        }

        let data_dir = config.data_dir.clone();
        let user_hash = match persist::load::<Identity>(&data_dir, persist::IDENTITY) {
            Some(id) => id.user_hash,
            None => {
                let hash = UserHash::new_emule(rand::random());
                persist::save_blocking(&data_dir, persist::IDENTITY, &Identity { user_hash: hash });
                hash
            }
        };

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

        let (events, _) = broadcast::channel(256);
        let engine = Self {
            inner: Arc::new(Inner {
                config,
                user_hash,
                state: Mutex::new(State {
                    servers,
                    downloads,
                    next_search_id: 1,
                    ..State::default()
                }),
                conn: Mutex::new(None),
                events,
                scan_running: AtomicBool::new(false),
            }),
        };
        engine.save_servers();

        tokio::spawn(listener::run(engine.clone()));
        tokio::spawn(engine.clone().source_requery_loop());
        engine.rescan_shared();

        if engine.inner.config.auto_connect && !engine.state().servers.is_empty() {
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

    pub(crate) fn config(&self) -> &Config {
        &self.inner.config
    }

    pub(crate) fn user_hash(&self) -> UserHash {
        self.inner.user_hash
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

    fn is_logged_in(&self) -> bool {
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
        persist::save_in_background(
            self.inner.config.data_dir.clone(),
            persist::SERVERS,
            servers,
        );
    }

    fn save_downloads(&self) {
        let downloads = self.state().downloads.clone();
        persist::save_in_background(
            self.inner.config.data_dir.clone(),
            persist::DOWNLOADS,
            downloads,
        );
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
        let st = self.state();
        Status {
            nickname: self.inner.config.nickname.clone(),
            user_hash: self.inner.user_hash.to_hex(),
            connection: st.connection.clone(),
            shared_files: st.shared.len(),
            downloads: st.downloads.len(),
            hashing: st.hashing.clone(),
            tcp_port: self.inner.config.tcp_port,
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
                } else if st.servers.len() < MAX_SERVERS {
                    let mut s = ServerInfo::new(e.addr.ip().to_string(), e.addr.port());
                    s.name = e.name;
                    s.description = e.description;
                    s.users = e.users;
                    s.files = e.files;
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
        let id = match st.connection {
            ConnectionStatus::Connected { client_id, .. } => ClientId(client_id),
            _ => ClientId(0),
        };
        let addr = st
            .server_addr
            .unwrap_or_else(|| SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, 0));
        (id, addr)
    }

    pub(crate) fn on_tcp_connected(&self, generation: u64, addr: SocketAddrV4) {
        let mut st = self.state();
        if st.conn_generation == generation {
            st.server_addr = Some(addr);
        }
    }

    pub(crate) fn on_logged_in(&self, generation: u64, client_id: ClientId) {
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
                    s.name.clone()
                });
            st.connection = ConnectionStatus::Connected {
                server_id,
                server_name,
                client_id: client_id.0,
                low_id: client_id.is_low_id(),
                users: 0,
                files: 0,
            };
        }
        if client_id.is_low_id() {
            self.log(
                "warn",
                format!(
                    "connected with LowID {} — TCP port {} is not reachable from the internet",
                    client_id.0, self.inner.config.tcp_port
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

        if self.inner.config.auto_connect {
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
                port: self.inner.config.tcp_port,
                files: offer_list(&st.shared),
            },
            ClientToServer::GetServerList,
        ];
        msgs.extend(
            st.downloads
                .iter()
                .filter(|d| d.state == DownloadState::Queued)
                .take(MAX_SOURCE_REQUESTS_AT_LOGIN)
                .map(|d| ClientToServer::GetSources {
                    hash: d.hash,
                    size: d.size,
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
        self.send_now(ClientToServer::Search(query))?;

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
        Ok(id)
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
                    Some(s) if s.state == SearchState::Running => {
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
        st.searches.get(&id).cloned().map(|mut s| {
            for r in &mut s.results {
                r.known = known.contains(&r.hash);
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
            for r in results {
                let (Some(name), Some(size)) = (r.name, r.size) else {
                    continue;
                };
                let sources = r.sources.unwrap_or(0);
                if let Some(existing) = search.results.iter_mut().find(|e| e.hash == r.hash) {
                    existing.sources = existing.sources.max(sources);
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
                    link,
                    known: false,
                });
            }
            search.results.sort_by_key(|r| std::cmp::Reverse(r.sources));
            search.state = SearchState::Finished;
            search.more_available = more_available;
            (id, search.results.len())
        };
        self.emit(Event::SearchUpdated {
            id: update.0,
            result_count: update.1,
            state: SearchState::Finished,
        });
    }

    // -- downloads ---------------------------------------------------------

    /// The download queue.
    #[must_use]
    pub fn downloads(&self) -> Vec<DownloadInfo> {
        let st = self.state();
        st.downloads
            .iter()
            .map(|d| {
                let mut d = d.clone();
                d.sources = st
                    .download_sources
                    .get(&d.hash)
                    .map_or(0, |s| u32::try_from(s.len()).unwrap_or(u32::MAX));
                d
            })
            .collect()
    }

    /// Adds a file to the download queue.
    ///
    /// # Errors
    ///
    /// [`EngineError::InvalidInput`] for a bad link, empty name or zero size;
    /// [`EngineError::AlreadyExists`] when the file is queued or shared.
    pub fn add_download(&self, req: AddDownload) -> Result<DownloadInfo> {
        let (hash, name, size) = match req {
            AddDownload::Link { link } => match link.parse::<Ed2kLink>()? {
                Ed2kLink::File { name, size, hash } => (hash, name, size),
                _ => return Err(EngineError::InvalidInput("not a file link".into())),
            },
            AddDownload::File { hash, name, size } => (hash, name, size),
        };
        let name = sanitize_file_name(&name);
        if name.is_empty() || size == 0 {
            return Err(EngineError::InvalidInput(
                "file name and size are required".into(),
            ));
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
                added_at: now_secs(),
            };
            st.downloads.push(info.clone());
            info
        };
        self.save_downloads();
        self.emit(Event::DownloadsChanged);
        self.emit_status();
        // Best effort: periodic requery covers the disconnected case.
        let _ = self.send_now(ClientToServer::GetSources { hash, size });
        Ok(info)
    }

    /// Removes a download from the queue.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] when it is not queued.
    pub fn remove_download(&self, hash: FileHash) -> Result<()> {
        {
            let mut st = self.state();
            let before = st.downloads.len();
            st.downloads.retain(|d| d.hash != hash);
            if st.downloads.len() == before {
                return Err(EngineError::NotFound(format!("download {hash}")));
            }
            st.download_sources.remove(&hash);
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
    /// [`EngineError::NotFound`] when it is not queued.
    pub fn set_paused(&self, hash: FileHash, paused: bool) -> Result<()> {
        let resumed_size = {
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
            (!paused).then_some(d.size)
        };
        self.save_downloads();
        self.emit(Event::DownloadsChanged);
        if let Some(size) = resumed_size {
            let _ = self.send_now(ClientToServer::GetSources { hash, size });
        }
        Ok(())
    }

    pub(crate) fn on_found_sources(&self, hash: FileHash, sources: Vec<Source>) {
        let changed = {
            let mut st = self.state();
            if !st.downloads.iter().any(|d| d.hash == hash) {
                return;
            }
            let set = st.download_sources.entry(hash).or_default();
            let before = set.len();
            set.extend(sources);
            set.len() != before
        };
        if changed {
            self.emit(Event::DownloadsChanged);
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
                .filter(|d| d.state == DownloadState::Queued)
                .map(|d| (d.hash, d.size))
                .collect();
            for (hash, size) in wanted {
                let Some(tx) = self.cmd_sender() else { break };
                if tx
                    .send(ClientToServer::GetSources { hash, size })
                    .await
                    .is_err()
                {
                    break;
                }
                tokio::time::sleep(SOURCE_REQUEST_SPACING).await;
            }
        }
    }

    // -- shared files ------------------------------------------------------

    /// Shared files.
    #[must_use]
    pub fn shared(&self) -> Vec<SharedFileInfo> {
        self.state().shared.clone()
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

    pub(crate) fn set_shared(&self, files: Vec<SharedFileInfo>) {
        let count = files.len();
        let (client_id, _) = self.current_client_id_and_server();
        let offer = offer_list(&files);
        self.state().shared = files;
        self.emit(Event::SharedChanged);
        self.emit_status();
        self.log("info", format!("sharing {count} files"));
        let _ = self.send_now(ClientToServer::OfferFiles {
            client_id,
            port: self.inner.config.tcp_port,
            files: offer,
        });
    }

    pub(crate) fn is_current_connection(&self, generation: u64) -> bool {
        self.is_current(generation)
    }
}

fn offer_list(shared: &[SharedFileInfo]) -> Vec<OfferedFile> {
    shared
        .iter()
        .take(MAX_OFFERED_FILES)
        .map(|f| OfferedFile {
            hash: f.hash,
            name: f.name.clone(),
            size: f.size,
        })
        .collect()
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
}

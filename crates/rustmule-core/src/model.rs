//! Data the engine exposes to front ends. Everything here serialises to the
//! camelCase JSON the web UI consumes.

use ed2k_proto::FileHash;
use ed2k_proto::server::FileType;
use serde::{Deserialize, Serialize};

/// Overall client status.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Nickname.
    pub nickname: String,
    /// Our user hash in hex.
    pub user_hash: String,
    /// Connection state.
    pub connection: ConnectionStatus,
    /// Number of shared files.
    pub shared_files: usize,
    /// Number of downloads in the queue.
    pub downloads: usize,
    /// Hashing in progress, if any.
    pub hashing: Option<HashingProgress>,
    /// Peer TCP port.
    pub tcp_port: u16,
    /// Total download speed, bytes per second.
    pub download_speed: u64,
    /// Total upload speed, bytes per second.
    pub upload_speed: u64,
    /// rustmule version (set by each release).
    pub version: &'static str,
    /// Kad network.
    pub kad: KadStatus,
}

/// Where the Kad client stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KadState {
    /// Turned off in the settings.
    Disabled,
    /// No contacts: import a `nodes.dat`.
    NoNodes,
    /// Contacting nodes.
    Connecting,
    /// Enough nodes answer to search.
    Connected,
}

/// State of an upload slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UploadState {
    /// Calling the client back to give it the slot.
    Connecting,
    /// Sending data.
    Uploading,
}

/// A client downloading from us.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadInfo {
    /// Slot ID.
    pub id: u64,
    /// The client's nickname (untrusted text).
    pub peer: String,
    /// File it is getting.
    pub file_name: String,
    /// File hash.
    pub file_hash: FileHash,
    /// Slot state.
    pub state: UploadState,
    /// Bytes sent in this slot.
    pub sent: u64,
    /// Current speed, bytes per second.
    pub speed: u64,
    /// Seconds since the slot was given.
    pub seconds: u64,
}

/// A client waiting for a slot.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedUpload {
    /// Position, 1-based.
    pub rank: usize,
    /// The client's nickname (untrusted text).
    pub peer: String,
    /// File it wants.
    pub file_name: String,
    /// File hash.
    pub file_hash: FileHash,
    /// Seconds waiting.
    pub waiting: u64,
    /// We can call it back when its turn comes (HighID, obfuscation).
    pub reachable: bool,
}

/// What `GET /api/uploads` returns.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadsView {
    /// Sharing is on.
    pub sharing: bool,
    /// Upload slots.
    pub slots: usize,
    /// Upload limit, KiB/s (0 = none).
    pub limit_kbps: u32,
    /// Bytes uploaded since rustmule started.
    pub total_uploaded: u64,
    /// Clients downloading from us.
    pub active: Vec<UploadInfo>,
    /// Clients waiting.
    pub queue: Vec<QueuedUpload>,
}

/// Kad client summary.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KadStatus {
    /// State.
    pub state: KadState,
    /// Contacts known.
    pub contacts: usize,
    /// Contacts that answered recently.
    pub responsive: usize,
    /// Lookups running.
    pub lookups: usize,
}

/// Server connection state.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum ConnectionStatus {
    /// Not connected.
    #[default]
    Disconnected,
    /// TCP connect or login in progress.
    #[serde(rename_all = "camelCase")]
    Connecting {
        /// Server ID.
        server_id: String,
    },
    /// Logged in.
    #[serde(rename_all = "camelCase")]
    Connected {
        /// Server ID.
        server_id: String,
        /// Server name, when known.
        server_name: Option<String>,
        /// Our client ID.
        client_id: u32,
        /// True when the server could not reach our TCP port.
        low_id: bool,
        /// Users on the server.
        users: u32,
        /// Files on the server.
        files: u32,
        /// The server connection is obfuscated.
        obfuscated: bool,
    },
}

/// Progress of the shared-file hasher.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HashingProgress {
    /// File being hashed.
    pub file: String,
    /// Files done so far.
    pub done: usize,
    /// Files to hash in this pass.
    pub total: usize,
}

/// A known server.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    /// Stable ID: `host:port`.
    pub id: String,
    /// Host name or IPv4 address.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// Display name.
    pub name: Option<String>,
    /// Description.
    pub description: Option<String>,
    /// Users at last contact.
    pub users: Option<u32>,
    /// Files at last contact.
    pub files: Option<u32>,
    /// Failed connection attempts in a row.
    #[serde(default)]
    pub failures: u32,
    /// TCP port for obfuscated connections, when known.
    #[serde(default)]
    pub obfuscation_port: Option<u16>,
}

impl ServerInfo {
    /// New entry with no metadata.
    #[must_use]
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        let host = host.into();
        Self {
            id: format!("{host}:{port}"),
            host,
            port,
            name: None,
            description: None,
            users: None,
            files: None,
            failures: 0,
            obfuscation_port: None,
        }
    }
}

/// One line received from the server.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerMessage {
    /// Unix time in seconds.
    pub at: u64,
    /// Text.
    pub text: String,
}

/// Parameters of a new search.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    /// Keywords.
    pub text: String,
    /// Optional category.
    pub file_type: Option<FileType>,
    /// Minimum size in bytes.
    pub min_size: Option<u64>,
    /// Maximum size in bytes.
    pub max_size: Option<u64>,
    /// Extension without the dot.
    pub extension: Option<String>,
    /// Also ask the other servers in the list over UDP.
    #[serde(default = "yes")]
    pub global: bool,
    /// Also search the Kad network.
    #[serde(default = "yes")]
    pub kad: bool,
}

fn yes() -> bool {
    true
}

/// State of a search.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchState {
    /// Waiting for the server.
    Running,
    /// Server answered (or timed out).
    Finished,
}

/// A search and its results.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchInfo {
    /// ID.
    pub id: u32,
    /// Keywords.
    pub text: String,
    /// State.
    pub state: SearchState,
    /// True when the server has more pages.
    pub more_available: bool,
    /// Results, deduplicated by hash.
    pub results: Vec<SearchEntry>,
    /// Other servers asked over UDP so far.
    pub global_servers: u32,
    /// Servers left out because they offer no obfuscated UDP.
    pub global_skipped: u32,
    /// True while the global part is still running.
    pub global_running: bool,
    /// True while the Kad part is still running.
    pub kad_running: bool,
    /// Results that came from Kad.
    pub kad_results: u32,
}

/// A search result as shown to the user.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchEntry {
    /// File hash.
    pub hash: FileHash,
    /// File name.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// eD2k file type.
    pub file_type: Option<String>,
    /// Sources.
    pub sources: u32,
    /// Complete sources.
    pub complete_sources: u32,
    /// Media artist.
    pub artist: Option<String>,
    /// Media length in seconds.
    pub length_secs: Option<u32>,
    /// Bitrate.
    pub bitrate: Option<u32>,
    /// Codec.
    pub codec: Option<String>,
    /// Media album.
    #[serde(default)]
    pub album: Option<String>,
    /// Media title.
    #[serde(default)]
    pub title: Option<String>,
    /// Users' rating from the server, 1 (fake) to 5 (excellent).
    #[serde(default)]
    pub rating: Option<u8>,
    /// File format the publisher tagged.
    #[serde(default)]
    pub format: Option<String>,
    /// Comments and ratings we have from other people for this file.
    #[serde(default)]
    pub comments: usize,
    /// `ed2k://` link.
    pub link: String,
    /// True when it is already in the queue or shared.
    pub known: bool,
    /// True when the history says we downloaded it before.
    #[serde(default)]
    pub downloaded: bool,
}

/// Download state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadState {
    /// Looking for sources and waiting for a slot.
    Queued,
    /// Receiving data from at least one source.
    Downloading,
    /// Stopped by the user.
    Paused,
    /// Finished and moved to incoming.
    Complete,
    /// Stopped by an error (see `error`).
    Error,
}

/// A file in the download queue.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadInfo {
    /// File hash.
    pub hash: FileHash,
    /// File name.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// State.
    pub state: DownloadState,
    /// Bytes received.
    pub transferred: u64,
    /// Current speed in bytes per second.
    #[serde(default)]
    pub speed: u64,
    /// Sources known (not persisted).
    #[serde(default, skip_deserializing)]
    pub sources: u32,
    /// Sources that queued us (not persisted).
    #[serde(default, skip_deserializing)]
    pub queued_sources: u32,
    /// Sources connected right now (not persisted).
    #[serde(default, skip_deserializing)]
    pub active_sources: u32,
    /// One character per part: 0 missing, 1 partial, 2 downloaded, 3 verified.
    #[serde(default, skip_deserializing)]
    pub parts: String,
    /// How much of each part has arrived, 0–100 (not persisted).
    #[serde(default, skip_deserializing)]
    pub part_fill: Vec<u8>,
    /// Name in incoming once complete.
    #[serde(default)]
    pub file_name: Option<String>,
    /// Last error, if any.
    #[serde(default)]
    pub error: Option<String>,
    /// Unix time when added.
    pub added_at: u64,
    /// `ed2k://` link.
    #[serde(default)]
    pub link: String,
    /// Our rating, 0 if none (not persisted here: see `comments.json`).
    #[serde(default, skip_deserializing)]
    pub my_rating: u8,
    /// Other people's comments and ratings known (not persisted).
    #[serde(default, skip_deserializing)]
    pub comments: usize,
}

/// A finished download, kept after it leaves the transfer list.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    /// File hash.
    pub hash: FileHash,
    /// Name it was saved under in incoming.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// Unix time it was added.
    pub added_at: u64,
    /// Unix time it finished.
    pub completed_at: u64,
    /// `ed2k://` link.
    pub link: String,
    /// Our rating, 0 if none (computed).
    #[serde(default, skip_deserializing)]
    pub my_rating: u8,
    /// Other people's comments known (computed).
    #[serde(default, skip_deserializing)]
    pub comments: usize,
}

/// Our rating and comment of a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileNote {
    /// 0 not rated, 1 fake or corrupt, 2 poor, 3 fair, 4 good, 5 excellent.
    pub rating: u8,
    /// Comment, at most 50 characters.
    pub comment: String,
}

/// Where someone else's note came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteOrigin {
    /// A source we downloaded from sent it.
    Peer,
    /// A Kad notes search found it.
    Kad,
}

/// Someone else's rating and comment (untrusted text).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteNote {
    /// Where it came from.
    pub origin: NoteOrigin,
    /// The sender's nickname, or "Kad".
    pub from: String,
    /// File name as they have it.
    pub name: String,
    /// 0 not rated … 5 excellent.
    pub rating: u8,
    /// Comment.
    pub comment: String,
    /// Unix time it arrived.
    pub at: u64,
}

/// Comments and ratings of one file.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileComments {
    /// File hash.
    pub hash: FileHash,
    /// Ours, if any.
    pub mine: Option<FileNote>,
    /// Other people's.
    pub others: Vec<RemoteNote>,
    /// Their average rating, if any of them rated it.
    pub average: Option<f32>,
    /// A Kad notes search for it is running.
    pub searching: bool,
}

/// A file we share.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedFileInfo {
    /// File hash.
    pub hash: FileHash,
    /// File name.
    pub name: String,
    /// Full path inside the container.
    pub path: String,
    /// Size in bytes.
    pub size: u64,
    /// `ed2k://` link.
    pub link: String,
    /// Bytes uploaded from this file since rustmule started.
    pub uploaded: u64,
    /// Upload requests for this file since rustmule started.
    pub requests: u64,
    /// Our rating, 0 if none.
    pub my_rating: u8,
    /// Other people's comments known.
    pub comments: usize,
}

/// Body for adding a download.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum AddDownload {
    /// From an `ed2k://` link.
    Link {
        /// The link.
        link: String,
    },
    /// From explicit fields (e.g. a search result).
    File {
        /// File hash.
        hash: FileHash,
        /// File name.
        name: String,
        /// Size in bytes.
        size: u64,
    },
}

/// Security and privacy status.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityStatus {
    /// Obfuscation policy.
    pub obfuscation: crate::config::ObfuscationMode,
    /// Required network interface and whether it is up.
    pub tunnel: Option<TunnelStatus>,
    /// Peer port in use.
    pub tcp_port: u16,
    /// Port read from the VPN's port file, if configured.
    pub forwarded_port: Option<u16>,
    /// Ports opened on the router with UPnP.
    pub upnp: crate::upnp::UpnpStatus,
    /// A new user hash is generated on every start.
    pub rotate_user_hash: bool,
    /// Completed files are shared (announced and served).
    pub share_files: bool,
    /// Ranges loaded from ipfilter.dat.
    pub ipfilter_ranges: usize,
    /// Active bans.
    pub bans: Vec<crate::netguard::BanInfo>,
    /// Counters.
    pub counters: SecurityCounters,
    /// Incoming folder (the only place finished files go).
    pub incoming_dir: String,
}

/// Required interface status.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStatus {
    /// Interface name.
    pub interface: String,
    /// Present and not down.
    pub up: bool,
}

/// Rejection and incident counters since start.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityCounters {
    /// Non-public addresses refused.
    pub rejected_not_public: u64,
    /// Addresses blocked by ipfilter.
    pub rejected_filtered: u64,
    /// Banned addresses refused.
    pub rejected_banned: u64,
    /// Plain (unobfuscated) connections refused.
    pub rejected_plain: u64,
    /// Connections over the per-address limit.
    pub rejected_limit: u64,
    /// Failed obfuscation handshakes.
    pub handshake_failures: u64,
    /// Protocol violations by peers.
    pub protocol_violations: u64,
    /// Parts that failed their hash check.
    pub corrupt_parts: u64,
    /// Sources skipped because they cannot obfuscate.
    pub skipped_plain_sources: u64,
}

/// Events pushed to front ends over the WebSocket.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
#[non_exhaustive]
pub enum Event {
    /// Status changed; carries the new status.
    Status(Status),
    /// Server list changed.
    ServersChanged,
    /// New server message.
    ServerMessage(ServerMessage),
    /// A search got results or finished.
    #[serde(rename_all = "camelCase")]
    SearchUpdated {
        /// Search ID.
        id: u32,
        /// Results so far.
        result_count: usize,
        /// State.
        state: SearchState,
    },
    /// Download queue changed.
    DownloadsChanged,
    /// Shared files changed.
    SharedChanged,
    /// Security status changed (bans, tunnel, port).
    SecurityChanged,
    /// Settings were changed.
    SettingsChanged,
    /// The Kad client changed state or size.
    KadChanged,
    /// Uploads or the upload queue changed.
    UploadsChanged,
    /// The download history changed.
    HistoryChanged,
    /// Comments or ratings of a file changed.
    CommentsChanged {
        /// File hash.
        hash: FileHash,
    },
    /// Log line worth showing in the UI.
    #[serde(rename_all = "camelCase")]
    Log {
        /// `info`, `warn` or `error`.
        level: &'static str,
        /// Text.
        message: String,
    },
}

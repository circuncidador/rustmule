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
    /// `ed2k://` link.
    pub link: String,
    /// True when it is already in the queue or shared.
    pub known: bool,
}

/// Download state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadState {
    /// Looking for sources and waiting for a slot.
    Queued,
    /// Stopped by the user.
    Paused,
    /// Finished and moved to incoming.
    Complete,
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
    /// Unix time when added.
    pub added_at: u64,
    /// `ed2k://` link.
    #[serde(default)]
    pub link: String,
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
    /// Log line worth showing in the UI.
    #[serde(rename_all = "camelCase")]
    Log {
        /// `info`, `warn` or `error`.
        level: &'static str,
        /// Text.
        message: String,
    },
}

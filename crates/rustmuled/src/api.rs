//! REST + WebSocket API.
//!
//! All routes live under `/api`. Errors come back as `{"error": "..."}` with a
//! matching status code. `/api/ws` streams [`rustmule_core::model::Event`]s as
//! JSON text frames.

use anyhow::Context;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};

use crate::audit::{AUDIT_FILE, Audit, LogEntry};
use bytes::Bytes;
use ed2k_proto::FileHash;
use rustmule_core::model::{
    AddDownload, DownloadInfo, Event, SearchInfo, SearchRequest, SecurityStatus, ServerInfo,
    ServerMessage, SharedFileInfo, Status,
};
use rustmule_core::settings::{SettingsUpdate, SettingsView};
use rustmule_core::{Engine, EngineError};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;

const SERVER_MET_LIMIT: usize = 4 * 1024 * 1024;

pub(crate) fn router(
    engine: Engine,
    audit: Audit,
    cors_origin: Option<&str>,
    api_token: Option<String>,
    web_dir: Option<&std::path::Path>,
    mode: crate::Mode,
) -> anyhow::Result<Router> {
    let api = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/status", get(status))
        .route("/servers", get(servers).post(add_server))
        .route("/servers/import", post(import_server_met))
        .route("/servers/import/url", post(import_server_met_url))
        .route("/kad", get(kad_status))
        .route("/kad/nodes", post(import_nodes_dat))
        .route("/kad/nodes/url", post(import_nodes_dat_url))
        .route("/servers/{id}", delete(remove_server))
        .route("/servers/{id}/connect", post(connect_to))
        .route("/connect", post(connect_best))
        .route("/disconnect", post(disconnect))
        .route("/server-messages", get(server_messages))
        .route("/searches", post(start_search))
        .route("/searches/{id}", get(get_search))
        .route("/searches/{id}/more", post(search_more))
        .route("/downloads", get(downloads).post(add_download))
        .route("/downloads/clear-completed", post(clear_completed))
        .route("/downloads/{hash}", delete(remove_download))
        .route("/history", get(history).delete(clear_history))
        .route("/history/remove", post(remove_history))
        .route("/comments/{hash}", get(comments).put(set_comment))
        .route("/comments/{hash}/search", post(search_comments))
        .route("/downloads/{hash}/pause", post(pause_download))
        .route("/client", get(crate::files::client))
        .route("/files/{hash}", get(crate::files::get_file))
        .route("/files/{hash}/open", post(crate::files::open_file))
        .route("/files/{hash}/reveal", post(crate::files::reveal_file))
        .route("/folder/open", post(crate::files::open_folder))
        .route("/files/{hash}/ticket", post(crate::files::file_ticket))
        .route("/folder/ticket", post(crate::files::folder_ticket))
        .route("/open-ticket/{ticket}", get(crate::files::redeem_ticket))
        .route("/link-handler", post(crate::files::set_link_handler))
        .route("/downloads/{hash}/resume", post(resume_download))
        .route("/shared", get(shared))
        .route("/shared/rescan", post(rescan_shared))
        .route("/shared/{hash}", delete(delete_shared))
        .route("/uploads", get(uploads))
        .route("/security", get(security))
        .route("/settings", get(settings).put(update_settings))
        .route("/folders", get(crate::folders::list))
        .route("/security/bans/{ip}", delete(unban))
        .route("/logs", get(logs))
        .route("/logs/download", get(download_logs))
        .route("/ws", get(ws))
        .layer(DefaultBodyLimit::max(SERVER_MET_LIMIT))
        .layer(Extension(audit))
        .layer(Extension(mode))
        .layer(Extension(crate::files::Tickets::default()))
        .with_state(engine);

    let token = ApiToken(api_token.filter(|t| !t.is_empty()).map(Into::into));
    // The token guards the API only: the page itself has to load to ask for it.
    let api = api
        .layer(middleware::from_fn(local_only))
        .layer(Extension(token));
    let mut app = Router::new().nest("/api", api);
    if let Some(dir) = web_dir {
        let index = dir.join("index.html");
        let web = tower_http::services::ServeDir::new(dir)
            .fallback(tower_http::services::ServeFile::new(index));
        app = app.fallback_service(
            Router::new()
                .fallback_service(web)
                .layer(middleware::from_fn(local_peers_only)),
        );
    }
    let mut app = app.layer(TraceLayer::new_for_http());

    if let Some(origin) = cors_origin {
        let cors = CorsLayer::new()
            .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
            .allow_headers(Any);
        let cors = if origin == "*" {
            cors.allow_origin(Any)
        } else {
            cors.allow_origin(
                origin
                    .parse::<HeaderValue>()
                    .context("RUSTMULE_CORS_ORIGIN is not a valid origin")?,
            )
        };
        app = app.layer(cors);
    }
    Ok(app)
}

/// True for loopback, private (RFC 1918, ULA), link-local and CGNAT
/// addresses: the web UI container, this machine, your LAN, your tailnet.
fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (o[0] == 100 && (o[1] & 0xC0) == 64)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            v6.is_loopback() || (seg[0] & 0xFE00) == 0xFC00 || (seg[0] & 0xFFC0) == 0xFE80
        }
    }
}

/// The API has no login yet, so it refuses anything that does not come from a
/// local or private network. With the VPN this matters: a request arriving
/// through the tunnel (e.g. if the VPN ever forwarded the API port) comes
/// from a public address and is rejected.
async fn local_only(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(token): Extension<ApiToken>,
    req: Request,
    next: Next,
) -> Response {
    if !is_local(peer.ip()) {
        tracing::warn!(%peer, "refused API request from a public address");
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
    }
    // rustmule-abrir.exe has no password: its ticket is the proof (and the
    // handler only answers this computer).
    let path = req.uri().path();
    let ticket = path.starts_with("/open-ticket/") || path.starts_with("/api/open-ticket/");
    if let Some(expected) = &token.0
        && !ticket
        && !request_has_token(&req, expected)
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    }
    next.run(req).await
}

/// The web interface's files: no secrets in them, but still not for the
/// public internet.
async fn local_peers_only(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    if !is_local(peer.ip()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

/// Optional secret every API request must carry (`RUSTMULE_API_TOKEN`).
/// Unset in Docker. The Android app sets a random one on every start, since
/// any other app on the phone can reach 127.0.0.1.
#[derive(Clone)]
struct ApiToken(Option<std::sync::Arc<str>>);

/// `Authorization: Bearer <token>`, or `?token=<token>` where a header cannot
/// be set (WebSocket, download links). Both may be percent-encoded, since a
/// password chosen by a person can have spaces or accents that a header
/// cannot carry.
fn request_has_token(req: &Request, expected: &str) -> bool {
    let header = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let query = req
        .uri()
        .query()
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("token=")));
    header
        .into_iter()
        .chain(query)
        .any(|given| same(&percent_decode(given), expected.as_bytes()))
}

/// `%XX` to bytes; anything malformed is kept as it is.
fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        };
        if b[i] == b'%'
            && let (Some(&h), Some(&l)) = (b.get(i + 1), b.get(i + 2))
            && let (Some(h), Some(l)) = (hex(h), hex(l))
        {
            out.push(h * 16 + l);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

/// Compares without leaking where the first difference is.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// -- errors ----------------------------------------------------------------

pub(crate) struct ApiError(pub(crate) EngineError);

impl From<EngineError> for ApiError {
    fn from(e: EngineError) -> Self {
        Self(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            EngineError::NotConnected => StatusCode::CONFLICT,
            EngineError::NotFound(_) => StatusCode::NOT_FOUND,
            EngineError::AlreadyExists(_) => StatusCode::CONFLICT,
            EngineError::InvalidInput(_) | EngineError::Proto(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        if status.is_server_error() {
            tracing::error!(error = ?self.0, "request failed");
        }
        (status, Json(json!({ "error": self.0.to_string() }))).into_response()
    }
}

pub(crate) type ApiResult<T> = Result<T, ApiError>;

pub(crate) fn parse_hash(s: &str) -> ApiResult<FileHash> {
    s.parse()
        .map_err(|e: ed2k_proto::Error| ApiError(EngineError::InvalidInput(e.to_string())))
}

// -- handlers --------------------------------------------------------------

async fn status(State(e): State<Engine>) -> Json<Status> {
    Json(e.status())
}

async fn servers(State(e): State<Engine>) -> Json<Vec<ServerInfo>> {
    Json(e.servers())
}

#[derive(Deserialize)]
struct NewServer {
    host: String,
    port: u16,
    name: Option<String>,
}

async fn add_server(
    State(e): State<Engine>,
    Json(body): Json<NewServer>,
) -> ApiResult<(StatusCode, Json<ServerInfo>)> {
    let s = e.add_server(&body.host, body.port, body.name)?;
    Ok((StatusCode::CREATED, Json(s)))
}

#[derive(Serialize)]
struct Imported {
    added: usize,
}

async fn kad_status(State(e): State<Engine>) -> Json<rustmule_core::model::KadStatus> {
    Json(e.kad_status())
}

async fn import_nodes_dat(State(e): State<Engine>, body: Bytes) -> ApiResult<Json<Imported>> {
    let added = e.import_nodes_dat(&body)?;
    Ok(Json(Imported { added }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NodesUrl {
    url: String,
}

async fn import_nodes_dat_url(
    State(e): State<Engine>,
    Json(req): Json<NodesUrl>,
) -> ApiResult<Json<Imported>> {
    let data = crate::fetch::nodes_dat(&req.url)
        .await
        .map_err(|msg| ApiError(EngineError::InvalidInput(msg)))?;
    let added = e.import_nodes_dat(&data)?;
    Ok(Json(Imported { added }))
}

async fn import_server_met_url(
    State(e): State<Engine>,
    Json(req): Json<NodesUrl>,
) -> ApiResult<Json<Imported>> {
    let data = crate::fetch::server_met(&req.url)
        .await
        .map_err(|msg| ApiError(EngineError::InvalidInput(msg)))?;
    let added = e.import_server_met(&data)?;
    Ok(Json(Imported { added }))
}

async fn import_server_met(State(e): State<Engine>, body: Bytes) -> ApiResult<Json<Imported>> {
    let added = e.import_server_met(&body)?;
    Ok(Json(Imported { added }))
}

async fn remove_server(State(e): State<Engine>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    e.remove_server(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn connect_to(State(e): State<Engine>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    e.connect(Some(&id))?;
    Ok(StatusCode::ACCEPTED)
}

async fn connect_best(State(e): State<Engine>) -> ApiResult<StatusCode> {
    e.connect(None)?;
    Ok(StatusCode::ACCEPTED)
}

async fn disconnect(State(e): State<Engine>) -> StatusCode {
    e.disconnect();
    StatusCode::NO_CONTENT
}

async fn server_messages(State(e): State<Engine>) -> Json<Vec<ServerMessage>> {
    Json(e.server_messages())
}

#[derive(Serialize)]
struct Created {
    id: u32,
}

async fn start_search(
    State(e): State<Engine>,
    Json(req): Json<SearchRequest>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    let id = e.search(req)?;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

async fn get_search(State(e): State<Engine>, Path(id): Path<u32>) -> ApiResult<Json<SearchInfo>> {
    e.search_info(id)
        .map(Json)
        .ok_or_else(|| ApiError(EngineError::NotFound(format!("search {id}"))))
}

async fn search_more(State(e): State<Engine>, Path(id): Path<u32>) -> ApiResult<StatusCode> {
    e.search_more(id)?;
    Ok(StatusCode::ACCEPTED)
}

async fn downloads(State(e): State<Engine>) -> Json<Vec<DownloadInfo>> {
    Json(e.downloads())
}

async fn add_download(
    State(e): State<Engine>,
    Json(req): Json<AddDownload>,
) -> ApiResult<(StatusCode, Json<DownloadInfo>)> {
    let d = e.add_download(req)?;
    Ok((StatusCode::CREATED, Json(d)))
}

async fn clear_completed(State(e): State<Engine>) -> Json<serde_json::Value> {
    Json(json!({ "removed": e.clear_completed() }))
}

async fn history(State(e): State<Engine>) -> Json<Vec<rustmule_core::model::HistoryEntry>> {
    Json(e.history())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hashes {
    hashes: Vec<String>,
}

async fn remove_history(
    State(e): State<Engine>,
    Json(body): Json<Hashes>,
) -> ApiResult<Json<serde_json::Value>> {
    if body.hashes.len() > 10_000 {
        return Err(ApiError(EngineError::InvalidInput(
            "demasiados elementos".into(),
        )));
    }
    let hashes = body
        .hashes
        .iter()
        .map(|h| parse_hash(h))
        .collect::<ApiResult<Vec<FileHash>>>()?;
    Ok(Json(json!({ "removed": e.remove_history(&hashes) })))
}

async fn clear_history(State(e): State<Engine>) -> Json<serde_json::Value> {
    Json(json!({ "removed": e.clear_history() }))
}

async fn comments(
    State(e): State<Engine>,
    Path(hash): Path<String>,
) -> ApiResult<Json<rustmule_core::model::FileComments>> {
    Ok(Json(e.comments(parse_hash(&hash)?)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommentBody {
    rating: u8,
    #[serde(default)]
    comment: String,
}

async fn set_comment(
    State(e): State<Engine>,
    Path(hash): Path<String>,
    Json(body): Json<CommentBody>,
) -> ApiResult<Json<rustmule_core::model::FileComments>> {
    if body.comment.len() > 1024 {
        return Err(ApiError(EngineError::InvalidInput(
            "el comentario es demasiado largo".into(),
        )));
    }
    Ok(Json(e.set_comment(
        parse_hash(&hash)?,
        body.rating,
        &body.comment,
    )?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SizeBody {
    size: u64,
}

async fn search_comments(
    State(e): State<Engine>,
    Path(hash): Path<String>,
    Json(body): Json<SizeBody>,
) -> ApiResult<StatusCode> {
    e.search_comments(parse_hash(&hash)?, body.size)?;
    Ok(StatusCode::ACCEPTED)
}

async fn remove_download(
    State(e): State<Engine>,
    Path(hash): Path<String>,
) -> ApiResult<StatusCode> {
    e.remove_download(parse_hash(&hash)?)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn pause_download(
    State(e): State<Engine>,
    Path(hash): Path<String>,
) -> ApiResult<StatusCode> {
    e.set_paused(parse_hash(&hash)?, true)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn resume_download(
    State(e): State<Engine>,
    Path(hash): Path<String>,
) -> ApiResult<StatusCode> {
    e.set_paused(parse_hash(&hash)?, false)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn shared(State(e): State<Engine>) -> Json<Vec<SharedFileInfo>> {
    Json(e.shared())
}

async fn uploads(State(e): State<Engine>) -> Json<rustmule_core::model::UploadsView> {
    Json(e.uploads_view())
}

async fn rescan_shared(State(e): State<Engine>) -> StatusCode {
    e.rescan_shared();
    StatusCode::ACCEPTED
}

async fn delete_shared(State(e): State<Engine>, Path(hash): Path<String>) -> ApiResult<StatusCode> {
    e.delete_shared(parse_hash(&hash)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn settings(State(e): State<Engine>) -> Json<SettingsView> {
    Json(e.settings())
}

async fn update_settings(
    State(e): State<Engine>,
    Extension(audit): Extension<Audit>,
    Json(update): Json<SettingsUpdate>,
) -> ApiResult<Json<SettingsView>> {
    let view = e.update_settings(update)?;
    audit.configure(view.values.audit_log, view.values.audit_verbose);
    Ok(Json(view))
}

// -- audit log -------------------------------------------------------------

#[derive(Deserialize)]
struct LogQuery {
    #[serde(default)]
    after: u64,
    limit: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LogPage {
    enabled: bool,
    verbose: bool,
    entries: Vec<LogEntry>,
}

/// Recent log lines. Empty while auditing is off: nothing is shown that the
/// user did not ask to keep.
async fn logs(Extension(audit): Extension<Audit>, Query(q): Query<LogQuery>) -> Json<LogPage> {
    let enabled = audit.enabled();
    let entries = if enabled {
        audit.entries_after(q.after, q.limit.unwrap_or(1000).min(3000))
    } else {
        Vec::new()
    };
    Json(LogPage {
        enabled,
        verbose: audit.verbose(),
        entries,
    })
}

async fn download_logs(Extension(audit): Extension<Audit>) -> Response {
    if !audit.enabled() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "audit log is disabled"})),
        )
            .into_response();
    }
    match audit.read_files() {
        Ok(body) => (
            [
                (
                    axum::http::header::CONTENT_TYPE,
                    "text/plain; charset=utf-8".to_owned(),
                ),
                (
                    axum::http::header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"rustmule-{AUDIT_FILE}\""),
                ),
            ],
            body,
        )
            .into_response(),
        Err(e) => {
            tracing::warn!(error = %e, "cannot read audit log");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "cannot read audit log"})),
            )
                .into_response()
        }
    }
}

async fn security(State(e): State<Engine>) -> Json<SecurityStatus> {
    Json(e.security_status())
}

async fn unban(State(e): State<Engine>, Path(ip): Path<String>) -> ApiResult<StatusCode> {
    e.unban(&ip)?;
    Ok(StatusCode::NO_CONTENT)
}

// -- websocket -------------------------------------------------------------

async fn ws(
    State(e): State<Engine>,
    Extension(audit): Extension<Audit>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.on_upgrade(move |socket| ws_session(e, audit, socket))
}

async fn ws_session(engine: Engine, audit: Audit, mut socket: WebSocket) {
    let mut events = engine.subscribe();
    let mut log_lines = audit.subscribe();

    // Send the current status first so the UI has something to render.
    if let Ok(hello) = serde_json::to_string(&Event::Status(engine.status()))
        && socket.send(Message::Text(hello.into())).await.is_err()
    {
        return;
    }

    loop {
        tokio::select! {
            ev = events.recv() => {
                let text = match ev {
                    Ok(ev) => match serde_json::to_string(&ev) {
                        Ok(t) => t,
                        Err(err) => {
                            tracing::warn!(error = %err, "cannot serialise event");
                            continue;
                        }
                    },
                    // The client fell behind: tell it to refetch everything.
                    Err(RecvError::Lagged(_)) => r#"{"type":"resync"}"#.to_owned(),
                    Err(RecvError::Closed) => return,
                };
                if socket.send(Message::Text(text.into())).await.is_err() {
                    return;
                }
            }
            line = log_lines.recv() => {
                let text = match line {
                    Ok(entry) => match serde_json::to_string(&json!({"type": "logLine", "data": entry})) {
                        Ok(t) => t,
                        Err(_) => continue,
                    },
                    // Missed lines: the UI refetches /api/logs.
                    Err(RecvError::Lagged(_)) => r#"{"type":"logResync"}"#.to_owned(),
                    Err(RecvError::Closed) => return,
                };
                if socket.send(Message::Text(text.into())).await.is_err() {
                    return;
                }
            }
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_networks_are_allowed() {
        for ok in [
            "127.0.0.1",
            "10.0.0.2",
            "172.18.0.3",
            "192.168.1.5",
            "100.101.102.103",
            "::1",
            "fd00::1",
            "::ffff:172.18.0.3",
        ] {
            assert!(is_local(ok.parse().unwrap()), "{ok}");
        }
        for bad in [
            "8.8.8.8",
            "45.82.80.155",
            "2001:4860::8888",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_local(bad.parse().unwrap()), "{bad}");
        }
    }

    #[test]
    fn api_token_by_header_or_query_only() {
        let req = |uri: &str, auth: Option<&str>| {
            let mut b = axum::http::Request::builder().uri(uri);
            if let Some(a) = auth {
                b = b.header(axum::http::header::AUTHORIZATION, a);
            }
            b.body(axum::body::Body::empty()).unwrap()
        };
        let t = "a1b2c3d4";
        assert!(request_has_token(
            &req("/api/status", Some("Bearer a1b2c3d4")),
            t
        ));
        assert!(request_has_token(&req("/api/ws?token=a1b2c3d4", None), t));
        assert!(request_has_token(
            &req("/api/logs/download?x=1&token=a1b2c3d4", None),
            t
        ));
        assert!(!request_has_token(&req("/api/status", None), t));
        assert!(!request_has_token(
            &req("/api/status", Some("Bearer a1b2c3d")),
            t
        ));
        assert!(!request_has_token(
            &req("/api/status?token=a1b2c3d4x", None),
            t
        ));
        assert!(!request_has_token(&req("/api/status", Some("a1b2c3d4")), t));

        // A person's password: spaces and accents arrive percent-encoded.
        let p = "mi clave ñ";
        assert!(request_has_token(
            &req("/api/ws?token=mi%20clave%20%C3%B1", None),
            p
        ));
        assert!(request_has_token(
            &req("/api/status", Some("Bearer mi%20clave%20%C3%B1")),
            p
        ));
        assert!(!request_has_token(
            &req("/api/ws?token=mi%20clave", None),
            p
        ));
        assert_eq!(percent_decode("100%"), b"100%");
        assert_eq!(percent_decode("%zz%41"), b"%zzA");
    }
}

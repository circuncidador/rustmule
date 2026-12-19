//! REST + WebSocket API.
//!
//! All routes live under `/api`. Errors come back as `{"error": "..."}` with a
//! matching status code. `/api/ws` streams [`rustmule_core::model::Event`]s as
//! JSON text frames.

use anyhow::Context;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use bytes::Bytes;
use ed2k_proto::FileHash;
use rustmule_core::model::{
    AddDownload, DownloadInfo, Event, SearchInfo, SearchRequest, ServerInfo, ServerMessage,
    SharedFileInfo, Status,
};
use rustmule_core::{Engine, EngineError};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;

const SERVER_MET_LIMIT: usize = 4 * 1024 * 1024;

pub(crate) fn router(engine: Engine, cors_origin: Option<&str>) -> anyhow::Result<Router> {
    let api = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/status", get(status))
        .route("/servers", get(servers).post(add_server))
        .route("/servers/import", post(import_server_met))
        .route("/servers/{id}", delete(remove_server))
        .route("/servers/{id}/connect", post(connect_to))
        .route("/connect", post(connect_best))
        .route("/disconnect", post(disconnect))
        .route("/server-messages", get(server_messages))
        .route("/searches", post(start_search))
        .route("/searches/{id}", get(get_search))
        .route("/searches/{id}/more", post(search_more))
        .route("/downloads", get(downloads).post(add_download))
        .route("/downloads/{hash}", delete(remove_download))
        .route("/downloads/{hash}/pause", post(pause_download))
        .route("/downloads/{hash}/resume", post(resume_download))
        .route("/shared", get(shared))
        .route("/shared/rescan", post(rescan_shared))
        .route("/ws", get(ws))
        .layer(DefaultBodyLimit::max(SERVER_MET_LIMIT))
        .with_state(engine);

    let mut app = Router::new()
        .nest("/api", api)
        .layer(TraceLayer::new_for_http());

    if let Some(origin) = cors_origin {
        let cors = CorsLayer::new()
            .allow_methods([Method::GET, Method::POST, Method::DELETE])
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

// -- errors ----------------------------------------------------------------

struct ApiError(EngineError);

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

type ApiResult<T> = Result<T, ApiError>;

fn parse_hash(s: &str) -> ApiResult<FileHash> {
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

async fn rescan_shared(State(e): State<Engine>) -> StatusCode {
    e.rescan_shared();
    StatusCode::ACCEPTED
}

// -- websocket -------------------------------------------------------------

async fn ws(State(e): State<Engine>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| ws_session(e, socket))
}

async fn ws_session(engine: Engine, mut socket: WebSocket) {
    let mut events = engine.subscribe();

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
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            }
        }
    }
}

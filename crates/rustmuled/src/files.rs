//! Finished downloads: handing them to the browser, or opening them on this
//! computer.
//!
//! A downloaded file is whatever a stranger chose to send, served from the
//! same origin as the web interface. If an HTML or SVG file ran there, it
//! could read the password and control rustmule. So only images, audio,
//! video, plain text and PDF are shown in the browser, every response carries
//! `nosniff` and a `sandbox` policy, and everything else is a download.

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use rustmule_core::{CompletedFile, Engine, EngineError};
use serde::{Deserialize, Serialize};
use tokio_util::io::ReaderStream;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Mode;
use crate::api::{ApiError, ApiResult, parse_hash};

/// How long a ticket for rustmule-abrir.exe is valid.
const TICKET_TTL: Duration = Duration::from_secs(60);

/// What rustmule-abrir.exe is asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    /// Open the file with its program.
    Open,
    /// Show it selected in its folder.
    Reveal,
    /// Open the downloads folder.
    Folder,
}

/// One-use tickets for rustmule-abrir.exe.
///
/// A service cannot open programs on the user's desktop, so the web asks for
/// a ticket and hands it to `rustmule-abrir:<ticket>`, which Windows runs in
/// the user's session. A web page could open that address too, but cannot
/// get a ticket: creating one is an API call whose answer the browser does
/// not let another site read (and it needs the password, when there is
/// one). A ticket names a file already checked to be in the downloads
/// folder, is random, lasts a minute and works once.
#[derive(Clone, Default)]
pub(crate) struct Tickets(Arc<Mutex<HashMap<String, Issued>>>);

/// When a ticket was issued, and what it opens.
type Issued = (Instant, Action, PathBuf);

impl Tickets {
    fn issue(&self, action: Action, path: PathBuf) -> String {
        let ticket: String = rand::random::<[u8; 16]>()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut map = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.retain(|_, (at, ..)| at.elapsed() < TICKET_TTL);
        map.insert(ticket.clone(), (Instant::now(), action, path));
        ticket
    }

    fn redeem(&self, ticket: &str) -> Option<(Action, PathBuf)> {
        let mut map = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (at, action, path) = map.remove(ticket)?;
        (at.elapsed() < TICKET_TTL).then_some((action, path))
    }
}

/// What the client asking can do with a finished file.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientView {
    /// Open it with this computer's programs: desktop mode, and the request
    /// comes from this same computer.
    open_here: bool,
    /// Same, through rustmule-abrir.exe: installed as a service, and the
    /// request comes from this same computer.
    open_with_helper: bool,
    /// Whether browsers send `ed2k://` links to this rustmule; absent where
    /// it cannot register for them (only on Windows, from this computer).
    #[serde(skip_serializing_if = "Option::is_none")]
    link_handler: Option<bool>,
}

pub(crate) async fn client(
    Extension(mode): Extension<Mode>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Json<ClientView> {
    let here = open_here(mode, peer);
    let link_handler = if here {
        tokio::task::spawn_blocking(crate::desktop::link_handler)
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    Json(ClientView {
        open_here: here,
        open_with_helper: with_helper(mode, peer),
        link_handler,
    })
}

#[derive(Deserialize)]
pub(crate) struct LinkHandlerReq {
    enabled: bool,
}

/// Makes browsers open `ed2k://` links with this rustmule (Windows).
pub(crate) async fn set_link_handler(
    Extension(mode): Extension<Mode>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(req): Json<LinkHandlerReq>,
) -> ApiResult<StatusCode> {
    if !open_here(mode, peer) {
        return Ok(StatusCode::FORBIDDEN);
    }
    tokio::task::spawn_blocking(move || crate::desktop::set_link_handler(req.enabled))
        .await
        .map_err(|_| ApiError(EngineError::InvalidInput("interrupted".into())))?
        .map_err(|e| ApiError(EngineError::Io(e)))?;
    Ok(StatusCode::NO_CONTENT)
}

fn open_here(mode: Mode, peer: SocketAddr) -> bool {
    mode == Mode::Desktop && peer.ip().is_loopback()
}

fn with_helper(mode: Mode, peer: SocketAddr) -> bool {
    mode == Mode::Service && peer.ip().is_loopback()
}

#[derive(Deserialize)]
pub(crate) struct TicketReq {
    action: Action,
}

#[derive(Serialize)]
pub(crate) struct TicketView {
    /// What the web opens: Windows hands it to rustmule-abrir.exe.
    url: String,
}

/// A ticket to open (or show) a finished file through rustmule-abrir.exe.
pub(crate) async fn file_ticket(
    State(e): State<Engine>,
    Extension(mode): Extension<Mode>,
    Extension(tickets): Extension<Tickets>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(hash): Path<String>,
    Json(req): Json<TicketReq>,
) -> ApiResult<Response> {
    if !with_helper(mode, peer) || req.action == Action::Folder {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let hash = parse_hash(&hash)?;
    let CompletedFile { path, .. } = blocking(move || e.completed_file(&hash)).await?;
    let ticket = tickets.issue(req.action, path);
    Ok(Json(TicketView {
        url: format!("rustmule-abrir:{ticket}"),
    })
    .into_response())
}

/// A ticket to open the downloads folder through rustmule-abrir.exe.
pub(crate) async fn folder_ticket(
    State(e): State<Engine>,
    Extension(mode): Extension<Mode>,
    Extension(tickets): Extension<Tickets>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Response {
    if !with_helper(mode, peer) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let ticket = tickets.issue(Action::Folder, e.incoming_dir());
    Json(TicketView {
        url: format!("rustmule-abrir:{ticket}"),
    })
    .into_response()
}

#[derive(Serialize)]
pub(crate) struct Redeemed {
    action: Action,
    path: PathBuf,
}

/// rustmule-abrir.exe exchanges its ticket for what to open. Only from this
/// computer; no password needed: the ticket is the proof.
pub(crate) async fn redeem_ticket(
    Extension(tickets): Extension<Tickets>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(ticket): Path<String>,
) -> Response {
    if !peer.ip().is_loopback() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match tickets.redeem(&ticket) {
        Some((action, path)) => Json(Redeemed { action, path }).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct FileQuery {
    /// Always as a download (the Android app in remote mode asks so).
    #[serde(default)]
    download: Option<String>,
}

pub(crate) async fn get_file(
    State(e): State<Engine>,
    Path(hash): Path<String>,
    Query(q): Query<FileQuery>,
) -> ApiResult<Response> {
    let hash = parse_hash(&hash)?;
    let CompletedFile { name, file, .. } = blocking(move || e.completed_file(&hash)).await?;
    let len = file.metadata().map_err(EngineError::Io)?.len();
    let mime = mime_guess::from_path(&name).first_or_octet_stream();
    let inline = q.download.is_none() && shown_in_browser(&mime);

    let mut res =
        Body::from_stream(ReaderStream::new(tokio::fs::File::from_std(file))).into_response();
    let h = res.headers_mut();
    let content_type = if inline {
        mime.essence_str()
    } else {
        "application/octet-stream"
    };
    h.insert(header::CONTENT_TYPE, header_value(content_type));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(
        header::CONTENT_DISPOSITION,
        header_value(&content_disposition(inline, &name)),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // A PDF viewer will not run under `sandbox`; it does not run the page's
    // scripts with our origin either.
    if mime.essence_str() != "application/pdf" {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "sandbox; default-src 'none'; img-src 'self'; media-src 'self'",
            ),
        );
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

/// Types a browser shows without running anything of ours.
fn shown_in_browser(mime: &mime_guess::Mime) -> bool {
    let essence = mime.essence_str();
    match mime.type_().as_str() {
        "image" => essence != "image/svg+xml",
        "audio" | "video" => true,
        "text" => essence == "text/plain",
        _ => essence == "application/pdf",
    }
}

/// `filename*` (RFC 6266/5987) for any name, plus an ASCII fallback.
fn content_disposition(inline: bool, name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    let kind = if inline { "inline" } else { "attachment" };
    format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

fn header_value(s: &str) -> HeaderValue {
    HeaderValue::from_str(s)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"))
}

/// Opens the file with this computer's default program.
pub(crate) async fn open_file(
    State(e): State<Engine>,
    Extension(mode): Extension<Mode>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(hash): Path<String>,
) -> ApiResult<StatusCode> {
    on_this_computer(&e, mode, peer, &hash, Action::Open).await
}

/// Shows the file selected in its folder.
pub(crate) async fn reveal_file(
    State(e): State<Engine>,
    Extension(mode): Extension<Mode>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(hash): Path<String>,
) -> ApiResult<StatusCode> {
    on_this_computer(&e, mode, peer, &hash, Action::Reveal).await
}

/// Opens the downloads folder in the file manager.
pub(crate) async fn open_folder(
    State(e): State<Engine>,
    Extension(mode): Extension<Mode>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> ApiResult<StatusCode> {
    if !open_here(mode, peer) {
        return Ok(StatusCode::FORBIDDEN);
    }
    crate::desktop::open_path(&e.incoming_dir()).map_err(|err| ApiError(EngineError::Io(err)))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn on_this_computer(
    e: &Engine,
    mode: Mode,
    peer: SocketAddr,
    hash: &str,
    action: Action,
) -> ApiResult<StatusCode> {
    if !open_here(mode, peer) {
        // From the phone, the file would open on the computer: no one would
        // see it. The web downloads it instead.
        return Ok(StatusCode::FORBIDDEN);
    }
    let hash = parse_hash(hash)?;
    let e = e.clone();
    let CompletedFile { path, .. } = blocking(move || e.completed_file(&hash)).await?;
    let result = match action {
        Action::Reveal => crate::desktop::reveal_path(&path),
        Action::Open | Action::Folder => crate::desktop::open_path(&path),
    };
    result.map_err(|err| ApiError(EngineError::Io(err)))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> rustmule_core::Result<T> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| ApiError(EngineError::InvalidInput("interrupted".into())))?
        .map_err(ApiError)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mime(name: &str) -> mime_guess::Mime {
        mime_guess::from_path(name).first_or_octet_stream()
    }

    #[test]
    fn only_harmless_types_are_shown_in_the_browser() {
        for name in [
            "a.mkv", "a.mp4", "a.mp3", "a.jpg", "a.png", "a.txt", "a.pdf",
        ] {
            assert!(shown_in_browser(&mime(name)), "{name}");
        }
        for name in [
            "a.html",
            "a.htm",
            "a.svg",
            "a.xhtml",
            "a.js",
            "a.exe",
            "a.zip",
            "sin_extension",
        ] {
            assert!(!shown_in_browser(&mime(name)), "{name}");
        }
    }

    #[test]
    fn content_disposition_survives_any_name() {
        let d = content_disposition(false, "Película \"rara\"\\ñ.mkv");
        assert!(
            d.starts_with("attachment; filename=\"Pel_cula _rara___.mkv\""),
            "{d}"
        );
        assert!(
            d.ends_with("filename*=UTF-8''Pel%C3%ADcula%20%22rara%22%5C%C3%B1.mkv"),
            "{d}"
        );
        assert!(HeaderValue::from_str(&d).is_ok());
        assert!(content_disposition(true, "a.mp4").starts_with("inline;"));
    }

    #[test]
    fn opening_here_needs_desktop_and_this_computer() {
        let local: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let lan: SocketAddr = "192.168.1.30:5000".parse().unwrap();
        assert!(open_here(Mode::Desktop, local));
        assert!(!open_here(Mode::Desktop, lan));
        assert!(!open_here(Mode::Server, local));
        assert!(
            !open_here(Mode::Service, local),
            "a service cannot open windows"
        );
        assert!(with_helper(Mode::Service, local));
        assert!(!with_helper(Mode::Service, lan));
        assert!(!with_helper(Mode::Desktop, local));
    }

    #[test]
    fn tickets_work_once_and_only_the_one_issued() {
        let t = Tickets::default();
        let a = t.issue(Action::Open, PathBuf::from("/d/a.mkv"));
        assert_eq!(a.len(), 32);
        assert_ne!(a, t.issue(Action::Open, PathBuf::from("/d/a.mkv")));
        assert_eq!(t.redeem("nope"), None);
        assert_eq!(
            t.redeem(&a),
            Some((Action::Open, PathBuf::from("/d/a.mkv")))
        );
        assert_eq!(t.redeem(&a), None, "used once");
    }

    #[test]
    fn tickets_expire() {
        let t = Tickets::default();
        let a = t.issue(Action::Folder, PathBuf::from("/d"));
        t.0.lock().unwrap().get_mut(&a).unwrap().0 -= TICKET_TTL;
        assert_eq!(t.redeem(&a), None);
    }
}

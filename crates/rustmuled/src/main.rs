//! rustmule daemon: starts the engine and serves the HTTP API.

mod api;
mod audit;
mod common;
mod desktop;
mod fetch;
mod files;
mod folders;
mod service;

use std::net::SocketAddr;

use anyhow::Context;
use rustmule_core::{Config, Engine};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

/// How this process runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Docker or a plain Linux install: environment variables, web by nginx.
    Server,
    /// The Windows zip (or `RUSTMULE_DESKTOP=1`): double-click, console
    /// window, folders next to the program, browser opened.
    Desktop,
    /// Installed as a Windows service: no console, settings and data in
    /// `%ProgramData%\rustmule`, files opened through rustmule-abrir.exe.
    Service,
}

/// The `RUSTMULE_*` variables: given ones first (a service's settings
/// files), then the process environment.
#[derive(Clone, Debug, Default)]
pub(crate) struct Vars(Vec<(String, String)>);

impl Vars {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn with(values: Vec<(String, String)>) -> Self {
        Self(values)
    }

    /// The value, if set and not blank.
    pub(crate) fn get(&self, k: &str) -> Option<String> {
        self.0
            .iter()
            .find(|(name, _)| name == k)
            .map(|(_, v)| v.clone())
            .or_else(|| std::env::var(k).ok())
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // `rustmuled hash <file>...` prints eD2k links and exits.
        Some("hash") => return hash_files(&args[1..]),
        // `rustmule service <install|uninstall|run>` (Windows).
        Some("service") => return service::command(&args[1..]),
        _ => {}
    }
    let mode = if desktop::enabled() {
        Mode::Desktop
    } else {
        Mode::Server
    };
    runtime()?.block_on(run(mode, Vars::default(), shutdown_signal()))
}

pub(crate) fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")
}

/// Runs rustmule until `shutdown` resolves.
pub(crate) async fn run(
    mode: Mode,
    vars: Vars,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let desktop = mode == Mode::Desktop;
    let local_app = mode != Mode::Server;
    let base = desktop::base_dir();
    let mut config = Config::from_vars(|k| vars.get(k));
    match mode {
        Mode::Desktop => desktop::apply(&mut config, &vars, &base),
        Mode::Service => service::apply(&mut config, &vars, &service::data_root()),
        Mode::Server => {}
    }
    if local_app {
        // Engine::start expects the data folder to exist.
        let _ = std::fs::create_dir_all(&config.data_dir);
    }

    // Console output follows RUST_LOG; the audit layer has its own filter so
    // the UI log window works whatever RUST_LOG says.
    let audit = audit::Audit::new(&config.data_dir);
    let audit_filter = audit.clone();
    // On a desktop the console is the window the user looks at: only
    // problems there, so the welcome text stays visible. The full log is in
    // the web interface (Registro) when the audit log is on. A service has
    // no console: its log goes to a file.
    let level = vars
        .get("RUST_LOG")
        .unwrap_or_else(|| if desktop { "warn" } else { "info" }.to_owned());
    let log_file = if mode == Mode::Service {
        service::open_log(&service::data_root()).ok()
    } else {
        None
    };
    let output = tracing_subscriber::fmt::layer()
        // The classic Windows console shows escape codes as junk.
        .with_ansi(!cfg!(windows) && log_file.is_none());
    let output = match log_file {
        Some(f) => output
            .with_writer(std::sync::Mutex::new(f))
            .with_filter(EnvFilter::new(&level))
            .boxed(),
        None => output.with_filter(EnvFilter::new(&level)).boxed(),
    };
    tracing_subscriber::registry()
        .with(output)
        .with(
            audit
                .layer()
                .with_filter(filter_fn(move |meta| audit_filter.wants(meta))),
        )
        .init();
    let api_addr: SocketAddr = match vars.get("RUSTMULE_API_ADDR") {
        Some(v) => v
            .parse()
            .context("RUSTMULE_API_ADDR must be an address like 0.0.0.0:8080")?,
        None if local_app => desktop::default_api_addr(),
        None => SocketAddr::from(([0, 0, 0, 0], 8080)),
    };
    let cors_origin = vars.get("RUSTMULE_CORS_ORIGIN");
    // The Android app sets a random one; on a desktop, the "for the phone"
    // launcher asks the user for it. See api::ApiToken.
    let api_token = vars.get("RUSTMULE_API_TOKEN");
    // The web interface, when the daemon serves it itself (no nginx).
    let web_dir = match vars.get("RUSTMULE_WEB_DIR") {
        Some(v) => Some(std::path::PathBuf::from(v)),
        None if local_app => desktop::default_web_dir(&base),
        None => None,
    };
    // A browser handed us an ed2k:// link. If rustmule is already open, it
    // gets the link through its web (which knows the password) and we are
    // done; if not, we start and open the web with it.
    let link = if desktop {
        desktop::link_argument()
    } else {
        None
    };
    if let Some(l) = &link
        && desktop::already_running(api_addr.port())
    {
        desktop::open_browser(&desktop::web_url(api_addr.port(), None, Some(l)));
        return Ok(());
    }
    if desktop {
        desktop::refresh_link_handler();
    }
    if local_app && desktop::listens_beyond_this_computer(api_addr) && api_token.is_none() {
        anyhow::bail!(
            "para abrir rustmule a otros dispositivos hace falta una contraseña \
             (RUSTMULE_API_TOKEN); abre «rustmule para el movil»"
        );
    }

    tracing::info!(?config, %api_addr, ?mode, "starting rustmule");
    check_writable(&config.data_dir);
    let engine = Engine::start(config)
        .await
        .context("failed to start engine")?;

    let current = engine.settings().values;
    audit.configure(current.audit_log, current.audit_verbose);

    let token_set = api_token.is_some();
    let app = api::router(
        engine.clone(),
        audit,
        cors_origin.as_deref(),
        api_token.clone(),
        web_dir.as_deref(),
        mode,
    )?;
    let listener = tokio::net::TcpListener::bind(api_addr)
        .await
        .with_context(|| format!("cannot bind API to {api_addr}"))?;
    tracing::info!(%api_addr, web = ?web_dir, "API listening");
    if desktop {
        println!("{}", desktop::banner(api_addr, token_set));
        if web_dir.is_some() {
            // The token goes in the address so this browser does not ask for
            // it; the page stores it and removes it from the address bar.
            let url = desktop::web_url(api_addr.port(), api_token.as_deref(), link.as_deref());
            desktop::open_browser(&url);
        } else {
            tracing::warn!("no web folder next to the program: only the API is available");
        }
    }

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown.await;
        tracing::info!("shutting down");
    })
    .await
    .context("API server failed")?;

    // Ports opened on the router are closed again, not left to their lease.
    engine.release_upnp().await;
    engine.shutdown();
    tracing::info!("bye");
    Ok(())
}

fn hash_files(paths: &[String]) -> anyhow::Result<()> {
    use std::io::Read;
    if paths.is_empty() {
        anyhow::bail!("usage: rustmuled hash <file>...");
    }
    for path in paths {
        let mut f = std::fs::File::open(path).with_context(|| format!("cannot open {path}"))?;
        let mut hasher = ed2k_proto::hash::Ed2kHasher::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut size = 0u64;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            hasher.update(&buf[..n]);
        }
        let name = std::path::Path::new(path)
            .file_name()
            .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
        let link = ed2k_proto::link::Ed2kLink::File {
            name,
            size,
            hash: hasher.finalize().file,
        };
        println!("{link}");
    }
    Ok(())
}

/// Warns loudly when the data folder cannot be written: settings, server list
/// and downloads would silently be lost on restart.
fn check_writable(dir: &std::path::Path) {
    let probe = dir.join(".rustmule-write-test");
    let result = std::fs::write(&probe, b"").and_then(|()| std::fs::remove_file(&probe));
    if let Err(e) = result {
        tracing::error!(
            dir = %dir.display(),
            error = %e,
            "the data folder is not writable: settings and server list will not be saved. \
             With Docker, give it to the container user: sudo chown -R 1000:1000 data"
        );
    }
}

pub(crate) async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %e, "cannot listen for Ctrl-C");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(e) => {
                tracing::error!(error = %e, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}

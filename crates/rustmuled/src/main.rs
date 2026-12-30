//! rustmule daemon: starts the engine and serves the HTTP API.

mod api;
mod audit;
mod desktop;
mod fetch;
mod files;

use std::net::SocketAddr;

use anyhow::Context;
use rustmule_core::{Config, Engine};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `rustmuled hash <file>...` prints eD2k links and exits.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("hash") {
        return hash_files(&args[1..]);
    }

    let desktop = desktop::enabled();
    let mut config = Config::from_env();
    if desktop {
        desktop::apply(&mut config, &desktop::base_dir());
        // Engine::start expects the data folder to exist.
        let _ = std::fs::create_dir_all(&config.data_dir);
    }

    // Console output follows RUST_LOG; the audit layer has its own filter so
    // the UI log window works whatever RUST_LOG says.
    let audit = audit::Audit::new(&config.data_dir);
    let audit_filter = audit.clone();
    // On a desktop the console is the window the user looks at: only
    // problems there, so the welcome text stays visible. The full log is in
    // the web interface (Registro) when the audit log is on.
    let console_level = if desktop { "warn" } else { "info" };
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                // The classic Windows console shows escape codes as junk.
                .with_ansi(!cfg!(windows))
                .with_filter(
                    EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| EnvFilter::new(console_level)),
                ),
        )
        .with(
            audit
                .layer()
                .with_filter(filter_fn(move |meta| audit_filter.wants(meta))),
        )
        .init();
    let api_addr: SocketAddr = match std::env::var("RUSTMULE_API_ADDR") {
        Ok(v) if !v.trim().is_empty() => v
            .trim()
            .parse()
            .context("RUSTMULE_API_ADDR must be an address like 0.0.0.0:8080")?,
        _ if desktop => desktop::default_api_addr(),
        _ => SocketAddr::from(([0, 0, 0, 0], 8080)),
    };
    let cors_origin = std::env::var("RUSTMULE_CORS_ORIGIN").ok();
    // The Android app sets a random one; on a desktop, the "for the phone"
    // launcher asks the user for it. See api::ApiToken.
    let api_token = std::env::var("RUSTMULE_API_TOKEN")
        .ok()
        .filter(|t| !t.trim().is_empty());
    // The web interface, when the daemon serves it itself (desktop, no nginx).
    let web_dir = match std::env::var("RUSTMULE_WEB_DIR") {
        Ok(v) if !v.trim().is_empty() => Some(std::path::PathBuf::from(v)),
        _ if desktop => desktop::default_web_dir(&desktop::base_dir()),
        _ => None,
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
    if desktop && desktop::listens_beyond_this_computer(api_addr) && api_token.is_none() {
        anyhow::bail!(
            "para abrir rustmule a otros dispositivos hace falta una contraseña \
             (RUSTMULE_API_TOKEN); abre «rustmule para el movil»"
        );
    }

    tracing::info!(?config, %api_addr, "starting rustmule");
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
        desktop,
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
    .with_graceful_shutdown(shutdown_signal())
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

async fn shutdown_signal() {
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
    tracing::info!("shutting down");
}

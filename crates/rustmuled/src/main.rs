//! rustmule daemon: starts the engine and serves the HTTP API.

mod api;

use std::net::SocketAddr;

use anyhow::Context;
use rustmule_core::{Config, Engine};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = Config::from_env();
    let api_addr: SocketAddr = std::env::var("RUSTMULE_API_ADDR")
        .unwrap_or_else(|_| "0.0.0.0:8080".to_owned())
        .parse()
        .context("RUSTMULE_API_ADDR must be an address like 0.0.0.0:8080")?;
    let cors_origin = std::env::var("RUSTMULE_CORS_ORIGIN").ok();

    tracing::info!(?config, %api_addr, "starting rustmule");
    let engine = Engine::start(config)
        .await
        .context("failed to start engine")?;

    let app = api::router(engine.clone(), cors_origin.as_deref())?;
    let listener = tokio::net::TcpListener::bind(api_addr)
        .await
        .with_context(|| format!("cannot bind API to {api_addr}"))?;
    tracing::info!(%api_addr, "API listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("API server failed")?;

    engine.disconnect();
    tracing::info!("bye");
    Ok(())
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

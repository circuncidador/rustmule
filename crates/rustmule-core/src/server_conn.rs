//! One TCP session with an eD2k server.

use std::net::{SocketAddr, SocketAddrV4};
use std::time::Duration;

use ed2k_proto::codec::{Ed2kCodec, RawPacket};
use ed2k_proto::server::{ClientToServer, ServerToClient};
use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::codec::Framed;
use tokio_util::sync::CancellationToken;

use crate::engine::Engine;
use crate::model::ServerInfo;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
enum SessionError {
    #[error("could not resolve {0}")]
    Resolve(String),
    #[error("connection timed out")]
    ConnectTimeout,
    #[error("login timed out")]
    LoginTimeout,
    #[error("server closed the connection")]
    Closed,
    #[error("network error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Proto(#[from] ed2k_proto::Error),
}

type Conn = Framed<TcpStream, Ed2kCodec>;

/// Runs a session until it ends or `cancel` fires, then reports back.
pub(crate) async fn run(
    engine: Engine,
    server: ServerInfo,
    generation: u64,
    mut cmds: mpsc::Receiver<ClientToServer>,
    cancel: CancellationToken,
) {
    let result = tokio::select! {
        () = cancel.cancelled() => Ok(()),
        r = session(&engine, &server, generation, &mut cmds) => r,
    };
    engine.on_disconnected(generation, &server.id, result.err().map(|e| e.to_string()));
}

async fn resolve(host: &str, port: u16) -> Result<SocketAddrV4, SessionError> {
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| SessionError::Resolve(host.to_owned()))?;
    addrs
        .into_iter()
        .find_map(|a| match a {
            SocketAddr::V4(v4) => Some(v4),
            SocketAddr::V6(_) => None,
        })
        .ok_or_else(|| SessionError::Resolve(host.to_owned()))
}

async fn session(
    engine: &Engine,
    server: &ServerInfo,
    generation: u64,
    cmds: &mut mpsc::Receiver<ClientToServer>,
) -> Result<(), SessionError> {
    let addr = resolve(&server.host, server.port).await?;
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| SessionError::ConnectTimeout)??;
    stream.set_nodelay(true)?;
    engine.on_tcp_connected(generation, addr);

    let mut conn: Conn = Framed::new(stream, Ed2kCodec::default());
    let login = ClientToServer::Login {
        user_hash: engine.user_hash(),
        port: engine.config().tcp_port,
        nickname: engine.config().nickname.clone(),
    };
    conn.send(login.to_packet()).await?;

    let login_deadline = tokio::time::sleep(LOGIN_TIMEOUT);
    tokio::pin!(login_deadline);
    let mut logged_in = false;

    loop {
        tokio::select! {
            () = &mut login_deadline, if !logged_in => return Err(SessionError::LoginTimeout),
            cmd = cmds.recv() => match cmd {
                Some(msg) => conn.send(msg.to_packet()).await?,
                None => return Ok(()),
            },
            frame = conn.next() => {
                let pkt = match frame {
                    Some(Ok(pkt)) => pkt,
                    Some(Err(e)) => return Err(e.into()),
                    None => return Err(SessionError::Closed),
                };
                handle_packet(engine, generation, &pkt, &mut conn, &mut logged_in).await?;
            }
        }
    }
}

async fn handle_packet(
    engine: &Engine,
    generation: u64,
    pkt: &RawPacket,
    conn: &mut Conn,
    logged_in: &mut bool,
) -> Result<(), SessionError> {
    let msg = match ServerToClient::from_packet(pkt) {
        Ok(msg) => msg,
        Err(e) => {
            // One malformed message is not worth dropping the session.
            tracing::warn!(opcode = pkt.opcode, error = %e, "ignoring malformed server message");
            return Ok(());
        }
    };

    match msg {
        ServerToClient::IdChange { client_id, .. } => {
            if !engine.is_current_connection(generation) {
                return Ok(());
            }
            *logged_in = true;
            engine.on_logged_in(generation, client_id);
            for m in engine.after_login_messages(client_id) {
                conn.send(m.to_packet()).await?;
            }
        }
        ServerToClient::ServerMessage(text) => engine.on_server_message(&text),
        ServerToClient::ServerStatus { users, files } => {
            engine.on_server_status(generation, users, files);
        }
        ServerToClient::ServerIdent {
            name, description, ..
        } => engine.on_server_ident(generation, name, description),
        ServerToClient::ServerList(addrs) => engine.on_server_list(&addrs),
        ServerToClient::SearchResults {
            results,
            more_available,
        } => engine.on_search_results(results, more_available),
        ServerToClient::FoundSources { hash, sources } => engine.on_found_sources(hash, sources),
        ServerToClient::Reject => engine.log("warn", "server rejected the last command"),
        ServerToClient::CallbackRequested(addr) => {
            tracing::debug!(%addr, "callback requested (peer protocol not implemented yet)");
        }
        other => tracing::debug!(?other, "unhandled server message"),
    }
    Ok(())
}

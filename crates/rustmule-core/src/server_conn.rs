//! One TCP session with an eD2k server.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use ed2k_proto::codec::{Ed2kCodec, RawPacket};
use ed2k_proto::opcodes::srv_flag;
use ed2k_proto::server::{
    ClientToServer, ServerToClient, ServerUdpStatus, parse_udp_status, udp_status_request,
};
use futures::{SinkExt, StreamExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio_util::codec::Framed;
use tokio_util::sync::CancellationToken;

use crate::config::ObfuscationMode;
use crate::crypt_stream::{self, CryptStream};
use crate::engine::Engine;
use crate::model::ServerInfo;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(30);
const UDP_PING_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, thiserror::Error)]
enum SessionError {
    #[error("could not resolve {0}")]
    Resolve(String),
    #[error("connection timed out")]
    ConnectTimeout,
    #[error("login timed out")]
    LoginTimeout,
    #[error("server closed the connection {stage} ({received} packets received{})", last_message.as_ref().map(|m| format!("; last message: \"{m}\"")).unwrap_or_default())]
    Closed {
        stage: &'static str,
        received: usize,
        last_message: Option<String>,
    },
    #[error("network error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Proto(#[from] ed2k_proto::Error),
    #[error("{0}")]
    Blocked(String),
    #[error("server does not accept obfuscated connections ({0})")]
    NoObfuscation(String),
}

type Conn = Framed<CryptStream<TcpStream>, Ed2kCodec>;

const STAGE_BEFORE_LOGIN: &str = "before accepting the login";
const STAGE_SERVER_FULL: &str =
    "before accepting the login: the server is full, try again later or use another one";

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
    // Refused before the login was accepted: full servers do exactly this,
    // so ask the server how busy it is and say so.
    let result = match result {
        Err(SessionError::Closed {
            stage,
            received,
            last_message,
        }) if stage == STAGE_BEFORE_LOGIN => {
            let load = match resolve(&server.host, server.port).await {
                Ok(addr) => udp_status(*addr.ip(), server.port).await,
                Err(_) => None,
            };
            if let Some(s) = load {
                tracing::info!(
                    server = %server.id,
                    users = s.users,
                    max_users = s.max_users,
                    "server load after the refusal"
                );
            }
            Err(SessionError::Closed {
                stage: match load {
                    Some(s)
                        if s.max_users > 0
                            && u64::from(s.users) * 100 >= u64::from(s.max_users) * 98 =>
                    {
                        STAGE_SERVER_FULL
                    }
                    _ => stage,
                },
                received,
                last_message,
            })
        }
        other => other,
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
    engine.ensure_tunnel().map_err(SessionError::Blocked)?;
    let addr = resolve(&server.host, server.port).await?;
    engine
        .guard()
        .check(*addr.ip())
        .map_err(|r| SessionError::Blocked(format!("server address refused: {r}")))?;

    let stream = open_stream(engine, server, addr).await?;
    engine.on_tcp_connected(generation, addr);

    let mut conn: Conn = Framed::new(stream, Ed2kCodec::default());
    let login = ClientToServer::Login {
        user_hash: engine.user_hash(),
        port: engine.tcp_port(),
        nickname: engine.config().nickname,
        crypt: engine.config().obfuscation.crypt_flags(),
    };
    conn.send(login.to_packet()).await?;

    let login_deadline = tokio::time::sleep(LOGIN_TIMEOUT);
    tokio::pin!(login_deadline);
    let mut logged_in = false;
    let mut obfu_sources = false;
    let mut received = 0usize;
    let mut last_message: Option<String> = None;

    loop {
        tokio::select! {
            () = &mut login_deadline, if !logged_in => return Err(SessionError::LoginTimeout),
            cmd = cmds.recv() => match cmd {
                Some(msg) => conn.send(adapt(msg, obfu_sources).to_packet()).await?,
                None => return Ok(()),
            },
            frame = conn.next() => {
                let pkt = match frame {
                    Some(Ok(pkt)) => pkt,
                    Some(Err(e)) => return Err(e.into()),
                    None => {
                        return Err(SessionError::Closed {
                            stage: if logged_in { "after login" } else { STAGE_BEFORE_LOGIN },
                            received,
                            last_message,
                        });
                    }
                };
                received += 1;
                if pkt.opcode == ed2k_proto::opcodes::server_client::SERVER_MESSAGE
                    && let Ok(ServerToClient::ServerMessage(text)) = ServerToClient::from_packet(&pkt)
                {
                    last_message = Some(text.trim().chars().take(200).collect());
                }
                handle_packet(engine, generation, &pkt, &mut conn, &mut logged_in, &mut obfu_sources).await?;
            }
        }
    }
}

async fn tcp_connect(addr: SocketAddrV4) -> Result<TcpStream, SessionError> {
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| SessionError::ConnectTimeout)??;
    stream.set_nodelay(true)?;
    Ok(stream)
}

/// Opens the TCP stream to a server, obfuscated according to the policy.
async fn open_stream(
    engine: &Engine,
    server: &ServerInfo,
    addr: SocketAddrV4,
) -> Result<CryptStream<TcpStream>, SessionError> {
    let mode = engine.config().obfuscation;
    let mut obfu_port = server.obfuscation_port;
    if obfu_port.is_none() {
        obfu_port = udp_obfuscation_port(*addr.ip(), server.port).await;
        tracing::info!(server = %server.id, ?obfu_port, "UDP probe for the obfuscated port");
        if let Some(p) = obfu_port {
            engine.set_server_obfuscation_port(&server.id, p);
        }
    }

    // Obfuscated attempts: the advertised port first, then the main port
    // (some servers accept both).
    let mut ports = Vec::new();
    if let Some(p) = obfu_port {
        ports.push(p);
    }
    if !ports.contains(&server.port) {
        ports.push(server.port);
    }
    let mut last_error = String::from("no port to try");
    for port in ports {
        let target = SocketAddrV4::new(*addr.ip(), port);
        match tcp_connect(target).await {
            Ok(tcp) => match crypt_stream::connect_server(tcp).await {
                Ok(s) => {
                    tracing::info!(server = %server.id, port, "obfuscated connection established");
                    return Ok(s);
                }
                Err(e) => {
                    engine
                        .guard()
                        .stats
                        .handshake_failures
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    last_error = format!("port {port}: {e}");
                }
            },
            Err(e) => last_error = format!("port {port}: {e}"),
        }
    }

    match mode {
        ObfuscationMode::Required => Err(SessionError::NoObfuscation(last_error)),
        ObfuscationMode::Preferred => {
            tracing::info!(server = %server.id, "falling back to an unobfuscated server connection");
            Ok(CryptStream::plain(tcp_connect(addr).await?, Vec::new()))
        }
    }
}

/// Asks a server over UDP which port it uses for obfuscated TCP.
async fn udp_obfuscation_port(ip: Ipv4Addr, tcp_port: u16) -> Option<u16> {
    let status = udp_status(ip, tcp_port).await?;
    tracing::info!(%ip, users = status.users, max_users = status.max_users, "server status");
    let supports = status.udp_flags & srv_flag::UDP_TCP_OBFUSCATION != 0;
    (supports && status.tcp_obfuscation_port != 0).then_some(status.tcp_obfuscation_port)
}

/// Sends a UDP status request (to the TCP port + 4) and waits for the reply.
pub(crate) async fn udp_status(ip: Ipv4Addr, tcp_port: u16) -> Option<ServerUdpStatus> {
    let udp_port = tcp_port.checked_add(4)?;
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    let challenge = 0x55AA_0000 | u32::from(rand::random::<u16>());
    let request = udp_status_request(challenge);
    for _ in 0..2 {
        sock.send_to(&request, (ip, udp_port)).await.ok()?;
        let mut buf = [0u8; 512];
        let Ok(Ok((n, from))) =
            tokio::time::timeout(UDP_PING_TIMEOUT, sock.recv_from(&mut buf)).await
        else {
            continue;
        };
        if from.ip() != std::net::IpAddr::V4(ip) {
            continue;
        }
        if let Ok(status) = parse_udp_status(&buf[..n], challenge) {
            return Some(status);
        }
    }
    None
}

/// Source requests go out as `GETSOURCES_OBFU` when the server supports it,
/// like eMule: only that answer carries what we need to reach sources over
/// an obfuscated connection.
fn adapt(msg: ClientToServer, obfu_sources: bool) -> ClientToServer {
    match msg {
        ClientToServer::GetSources { hash, size, .. } => ClientToServer::GetSources {
            hash,
            size,
            obfuscated: obfu_sources,
        },
        other => other,
    }
}

async fn handle_packet(
    engine: &Engine,
    generation: u64,
    pkt: &RawPacket,
    conn: &mut Conn,
    logged_in: &mut bool,
    obfu_sources: &mut bool,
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
        ServerToClient::IdChange {
            client_id,
            obfuscation_port,
            tcp_flags,
            ..
        } => {
            if !engine.is_current_connection(generation) {
                return Ok(());
            }
            *logged_in = true;
            *obfu_sources = tcp_flags.is_some_and(|f| f & srv_flag::TCP_OBFUSCATION != 0);
            tracing::info!(
                tcp_flags = format!("{:#x}", tcp_flags.unwrap_or(0)),
                obfuscated_sources = *obfu_sources,
                "server capabilities"
            );
            let obfuscated = conn.get_ref().is_obfuscated();
            engine.on_logged_in(generation, client_id, obfuscated, obfuscation_port);
            for m in engine.after_login_messages(client_id) {
                conn.send(adapt(m, *obfu_sources).to_packet()).await?;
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

//! Incoming peer connections.
//!
//! For now this only answers the `Hello` handshake. That is enough for the
//! server's reachability check (which decides HighID vs LowID); the transfer
//! protocol comes next.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use ed2k_proto::codec::Ed2kCodec;
use ed2k_proto::peer::{HelloInfo, op};
use futures::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::codec::Framed;

use crate::engine::Engine;

const PEER_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const PEER_MAX_PACKET: usize = 256 * 1024;

pub(crate) async fn run(engine: Engine) {
    let port = engine.config().tcp_port;
    if port == 0 {
        return;
    }
    let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
        Ok(l) => l,
        Err(e) => {
            engine.log("error", format!("cannot listen on TCP port {port}: {e}"));
            return;
        }
    };
    tracing::info!(port, "listening for peers");
    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                tokio::spawn(handle_peer(engine.clone(), stream, addr));
            }
            Err(e) => {
                tracing::warn!(error = %e, "accept failed");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

async fn handle_peer(engine: Engine, stream: TcpStream, addr: SocketAddr) {
    let mut conn = Framed::new(stream, Ed2kCodec::with_max_packet(PEER_MAX_PACKET));
    loop {
        let frame = match tokio::time::timeout(PEER_IDLE_TIMEOUT, conn.next()).await {
            Ok(Some(Ok(pkt))) => pkt,
            Ok(Some(Err(e))) => {
                tracing::debug!(%addr, error = %e, "peer sent bad data");
                return;
            }
            Ok(None) | Err(_) => return,
        };
        if frame.opcode == op::HELLO {
            match HelloInfo::decode_hello(&frame.payload) {
                Ok(hello) => {
                    tracing::debug!(%addr, nick = ?hello.nickname, "peer hello");
                    let (client_id, server) = engine.current_client_id_and_server();
                    let answer = HelloInfo {
                        user_hash: engine.user_hash(),
                        client_id,
                        port: engine.config().tcp_port,
                        nickname: Some(engine.config().nickname.clone()),
                        server,
                    };
                    if conn.send(answer.to_answer()).await.is_err() {
                        return;
                    }
                }
                Err(e) => {
                    tracing::debug!(%addr, error = %e, "bad hello");
                    return;
                }
            }
        } else {
            tracing::debug!(%addr, opcode = frame.opcode, "peer opcode not implemented yet");
        }
    }
}

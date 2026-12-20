//! Incoming peer connections.
//!
//! Every connection passes the [`NetGuard`](crate::netguard::NetGuard)
//! (public address, ipfilter, bans, per-IP limit) before a byte is read.
//! Obfuscation is mandatory unless the policy says otherwise; the only plain
//! connection we accept in "required" mode is the server's HighID test, from
//! the server's own address, and it is closed right after the hello.
//!
//! A peer whose user hash matches one of our sources (it kept us in its
//! queue, or answered a callback) is handed to the download session. Anyone
//! else is told we have no files and shown nothing.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ed2k_proto::codec::Ed2kCodec;
use ed2k_proto::peer::{self, PeerMessage};
use futures::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_util::codec::Framed;

use crate::config::ObfuscationMode;
use crate::crypt_stream::{self, HandshakeError};
use crate::downloads::SourceKey;
use crate::engine::Engine;
use crate::peer_session::{self, PEER_MAX_PACKET, PeerConn};

const HELLO_TIMEOUT: Duration = Duration::from_secs(30);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_HANDSHAKES: usize = 64;
/// Incoming connections alive at once, from all addresses together.
const MAX_INCOMING: usize = 128;
const MAX_IDLE_MESSAGES: u32 = 20;
const REBIND_RETRY: Duration = Duration::from_secs(30);

pub(crate) async fn run(engine: Engine) {
    let mut port_rx = engine.port_watch();
    let handshakes = Arc::new(Semaphore::new(MAX_HANDSHAKES));
    let connections = Arc::new(Semaphore::new(MAX_INCOMING));
    loop {
        let port = *port_rx.borrow_and_update();
        if port == 0 {
            if port_rx.changed().await.is_err() {
                return;
            }
            continue;
        }
        let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
            Ok(l) => l,
            Err(e) => {
                engine.log("error", format!("cannot listen on TCP port {port}: {e}"));
                tokio::select! {
                    r = port_rx.changed() => if r.is_err() { return },
                    () = tokio::time::sleep(REBIND_RETRY) => {}
                }
                continue;
            }
        };
        tracing::info!(port, "listening for peers");
        loop {
            tokio::select! {
                r = port_rx.changed() => {
                    if r.is_err() {
                        return;
                    }
                    break; // rebind on the new port
                }
                accepted = listener.accept() => match accepted {
                    Ok((stream, addr)) => {
                        let (Ok(conn_permit), Ok(permit)) = (
                            Arc::clone(&connections).try_acquire_owned(),
                            Arc::clone(&handshakes).try_acquire_owned(),
                        ) else {
                            engine.guard().stats.rejected_limit.fetch_add(1, Ordering::Relaxed);
                            continue; // dropping the stream closes it
                        };
                        let engine = engine.clone();
                        tokio::spawn(async move {
                            handle_peer(engine, stream, addr, permit).await;
                            drop(conn_permit);
                        });
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "accept failed");
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
            }
        }
    }
}

async fn handle_peer(
    engine: Engine,
    stream: TcpStream,
    addr: SocketAddr,
    permit: tokio::sync::OwnedSemaphorePermit,
) {
    let SocketAddr::V4(v4) = addr else { return };
    let ip = *v4.ip();
    if engine.ensure_tunnel().is_err() {
        return;
    }
    let from_server = engine.server_ip() == Some(ip);
    if from_server {
        tracing::info!(%ip, "incoming connection from the server (HighID reachability test)");
    }
    // The server's reachability test may come from a "private" address in
    // tests; everything else must pass the guard.
    if !from_server && engine.guard().check(ip).is_err() {
        return;
    }
    let Ok(_slot) = engine.guard().incoming_slot(ip) else {
        return;
    };

    let allow_plain = engine.config().obfuscation == ObfuscationMode::Preferred || from_server;
    let stream = match crypt_stream::accept(stream, &engine.user_hash(), allow_plain).await {
        Ok(s) => s,
        Err(HandshakeError::PlainRefused) => {
            tracing::debug!(%ip, "refused unencrypted incoming connection");
            engine
                .guard()
                .stats
                .rejected_plain
                .fetch_add(1, Ordering::Relaxed);
            return;
        }
        Err(e) => {
            tracing::debug!(%ip, error = %e, "incoming handshake failed");
            engine
                .guard()
                .stats
                .handshake_failures
                .fetch_add(1, Ordering::Relaxed);
            return;
        }
    };
    let plain_server_test =
        !stream.is_obfuscated() && engine.config().obfuscation == ObfuscationMode::Required;
    let mut conn: PeerConn = Framed::new(stream, Ed2kCodec::with_max_packet(PEER_MAX_PACKET));

    let hello = match tokio::time::timeout(HELLO_TIMEOUT, conn.next()).await {
        Ok(Some(Ok(pkt))) => match PeerMessage::from_packet(&pkt) {
            Ok(PeerMessage::Hello(h)) => h,
            _ => return,
        },
        _ => return,
    };
    if conn.send(engine.our_hello().to_answer()).await.is_err() {
        return;
    }
    // The handshake is done; free the slot for the next newcomer.
    drop(permit);

    if from_server {
        tracing::info!(%ip, "answered the server's reachability test");
    }
    if plain_server_test {
        // HighID check from the server: nothing else to say over plain TCP.
        let _ = tokio::time::timeout(Duration::from_secs(5), conn.next()).await;
        return;
    }

    if let Some((active, key, session)) =
        engine.downloads_manager().claim_incoming(&hello.user_hash)
    {
        let ip_ok = match key {
            SourceKey::High(a) => *a.ip() == ip,
            SourceKey::Low { .. } => true,
        };
        if ip_ok {
            peer_session::incoming(engine, active, key, session, ip, conn, hello).await;
            return;
        }
        // Someone else claiming a source's identity: give the slot back.
        engine.downloads_manager().session_ended(
            &engine,
            &active,
            key,
            session,
            ip,
            crate::downloads::Outcome::Failed("ip mismatch".into()),
        );
    }
    serve_nothing(conn).await;
}

/// A peer that wants something from us. We do not upload yet and never list
/// our files: answer politely, then hang up.
async fn serve_nothing(mut conn: PeerConn) {
    for _ in 0..MAX_IDLE_MESSAGES {
        let Ok(Some(Ok(pkt))) = tokio::time::timeout(IDLE_TIMEOUT, conn.next()).await else {
            return;
        };
        let reply = match PeerMessage::from_packet(&pkt) {
            Ok(PeerMessage::AskSharedFiles) => Some(peer::ask_shared_denied()),
            Ok(PeerMessage::FileRequest(h) | PeerMessage::UploadRequest(h)) => {
                Some(peer::file_not_found(&h))
            }
            Ok(_) => None,
            Err(_) => return,
        };
        if let Some(r) = reply
            && conn.send(r).await.is_err()
        {
            return;
        }
    }
}

//! Global search: the same query, over UDP, to the other servers in the list,
//! as eMule's "Global (Server)" search does.
//!
//! Privacy: a query sent in clear over UDP shows anyone on the path what you
//! are looking for. Requests go obfuscated with the key each server hands out
//! in its status reply. Servers without obfuscated UDP are skipped when
//! obfuscation is required, and only asked in clear when it is merely
//! preferred.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ed2k_proto::obfuscation::{decrypt_server_udp, encrypt_server_udp};
use ed2k_proto::opcodes::srv_flag;
use ed2k_proto::server::{
    SearchQuery, SearchResult, ServerUdpStatus, global_search_request, parse_global_search_results,
};
use tokio::net::UdpSocket;
use tokio::sync::Semaphore;

use crate::config::ObfuscationMode;
use crate::engine::Engine;

/// Servers asked per search.
const MAX_SERVERS: usize = 60;
/// Servers asked at the same time; servers flag clients that flood them.
const PARALLEL: usize = 4;
/// How long to collect replies from one server.
const REPLY_WINDOW: Duration = Duration::from_secs(4);
/// How long a status reply (flags and UDP key) stays valid.
pub(crate) const STATUS_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_DATAGRAM: usize = 64 * 1024;

/// What happened with one server.
enum Outcome {
    Asked { encrypted: bool, results: usize },
    SkippedNoCrypt,
    Unreachable,
}

/// Summary of a global search.
#[derive(Default)]
struct Totals {
    asked_encrypted: u32,
    asked_plain: u32,
    skipped_no_crypt: u32,
    unreachable: u32,
    results: usize,
}

/// Runs the global part of search `id` and marks it done.
pub(crate) async fn run(engine: Engine, id: u32, query: SearchQuery) {
    let servers = engine.global_search_targets(MAX_SERVERS);
    let mode = engine.config().obfuscation;
    let gate = Arc::new(Semaphore::new(PARALLEL));
    let mut tasks = tokio::task::JoinSet::new();
    for (name, host, port) in servers {
        let engine = engine.clone();
        let query = query.clone();
        let gate = gate.clone();
        tasks.spawn(async move {
            let _permit = gate.acquire_owned().await.ok()?;
            Some((
                name,
                ask_server(&engine, id, &query, &host, port, mode).await,
            ))
        });
    }
    let mut totals = Totals::default();
    while let Some(done) = tasks.join_next().await {
        let Ok(Some((name, outcome))) = done else {
            continue;
        };
        match outcome {
            Outcome::Asked { encrypted, results } => {
                if encrypted {
                    totals.asked_encrypted += 1;
                } else {
                    totals.asked_plain += 1;
                }
                totals.results += results;
                if results > 0 {
                    tracing::debug!(server = %name, results, encrypted, "global search results");
                }
            }
            Outcome::SkippedNoCrypt => totals.skipped_no_crypt += 1,
            Outcome::Unreachable => totals.unreachable += 1,
        }
        engine.on_global_progress(
            id,
            totals.asked_encrypted + totals.asked_plain,
            totals.skipped_no_crypt,
        );
    }
    tracing::info!(
        search = id,
        asked_encrypted = totals.asked_encrypted,
        asked_plain = totals.asked_plain,
        skipped_without_udp_obfuscation = totals.skipped_no_crypt,
        unreachable = totals.unreachable,
        results = totals.results,
        "global search finished"
    );
    engine.on_global_done(id);
}

async fn ask_server(
    engine: &Engine,
    id: u32,
    query: &SearchQuery,
    host: &str,
    port: u16,
    mode: ObfuscationMode,
) -> Outcome {
    let Some(ip) = resolve(host, port).await else {
        return Outcome::Unreachable;
    };
    if engine.guard().check(ip).is_err() {
        return Outcome::Unreachable;
    }
    let addr = SocketAddrV4::new(ip, port);
    let Some(status) = engine.server_udp_status(addr).await else {
        return Outcome::Unreachable;
    };
    let crypt = status.udp_flags & srv_flag::UDP_OBFUSCATION != 0
        && status.udp_key != 0
        && status.udp_obfuscation_port != 0;
    if !crypt && mode == ObfuscationMode::Required {
        return Outcome::SkippedNoCrypt;
    }
    let Some(request) = global_search_request(query, status.udp_flags) else {
        return Outcome::Unreachable;
    };
    let (datagram, target) = if crypt {
        let datagram = encrypt_server_udp(status.udp_key, &request, rand::random(), rand::random());
        (datagram, SocketAddrV4::new(ip, status.udp_obfuscation_port))
    } else {
        let Some(udp_port) = port.checked_add(4) else {
            return Outcome::Unreachable;
        };
        (request, SocketAddrV4::new(ip, udp_port))
    };
    let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await else {
        return Outcome::Unreachable;
    };
    if sock.send_to(&datagram, target).await.is_err() {
        return Outcome::Unreachable;
    }

    let mut found = 0;
    let deadline = Instant::now() + REPLY_WINDOW;
    let mut buf = vec![0u8; MAX_DATAGRAM];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let Ok(Ok((n, from))) = tokio::time::timeout(left, sock.recv_from(&mut buf)).await else {
            break;
        };
        // Only the server we asked.
        if !matches!(from, SocketAddr::V4(v4) if *v4.ip() == ip) {
            continue;
        }
        let data = &buf[..n];
        let plain = if crypt {
            decrypt_server_udp(status.udp_key, data).unwrap_or_else(|| data.to_vec())
        } else {
            data.to_vec()
        };
        let results: Vec<SearchResult> = match parse_global_search_results(&plain) {
            Ok(r) => r,
            Err(_) => continue,
        };
        found += results.len();
        engine.on_global_results(id, results);
    }
    Outcome::Asked {
        encrypted: crypt,
        results: found,
    }
}

async fn resolve(host: &str, port: u16) -> Option<Ipv4Addr> {
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return Some(ip);
    }
    tokio::net::lookup_host((host, port))
        .await
        .ok()?
        .find_map(|a| match a {
            SocketAddr::V4(v4) => Some(*v4.ip()),
            SocketAddr::V6(_) => None,
        })
}

/// Fresh enough to reuse.
pub(crate) fn status_is_fresh(at: Instant) -> bool {
    at.elapsed() < STATUS_TTL
}

/// Copy so callers can keep it after the lock is gone.
pub(crate) type CachedStatus = (ServerUdpStatus, Instant);

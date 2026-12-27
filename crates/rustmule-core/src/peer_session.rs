//! One connection to one source, downloading one file.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use ed2k_proto::UserHash;
use ed2k_proto::codec::{Ed2kCodec, RawPacket};
use ed2k_proto::peer::{
    self, BLOCKS_PER_REQUEST, DataBlock, HelloInfo, PeerMessage, crypt_flags, ed2k_part_count,
};
use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::codec::Framed;

use crate::config::ObfuscationMode;
use crate::crypt_stream::{self, CryptStream};
use crate::downloads::{Active, Outcome, PeerParts, SourceKey};
use crate::engine::Engine;
use crate::partmap::{DataError, SessionId};
use crate::storage::Storage;

pub(crate) type PeerConn = Framed<CryptStream<TcpStream>, Ed2kCodec>;

/// Largest packet a peer may send (data packets are about 10 KiB).
pub(crate) const PEER_MAX_PACKET: usize = 256 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);
const QUEUE_WAIT: Duration = Duration::from_secs(180);
const DATA_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_NOISE: u32 = 200;

/// Connects to a HighID source and downloads what it can.
#[expect(clippy::too_many_arguments, reason = "spawned task entry point")]
pub(crate) async fn outgoing(
    engine: Engine,
    active: Arc<Active>,
    key: SourceKey,
    addr: SocketAddrV4,
    user_hash: Option<UserHash>,
    crypt: u8,
    session: SessionId,
    _permit: OwnedSemaphorePermit,
) {
    let ip = *addr.ip();
    let outcome = tokio::select! {
        () = active.cancel.cancelled() => Outcome::Done,
        o = async {
            match connect(&engine, addr, user_hash, crypt).await {
                Ok((conn, hello)) => Session::new(&engine, &active, key, session, ip, hello).run(conn).await,
                Err(o) => o,
            }
        } => o,
    };
    engine
        .downloads_manager()
        .session_ended(&engine, &active, key, session, ip, outcome);
}

/// Continues on a connection the source opened to us (after the hello).
pub(crate) async fn incoming(
    engine: Engine,
    active: Arc<Active>,
    key: SourceKey,
    session: SessionId,
    ip: Ipv4Addr,
    conn: PeerConn,
    hello: HelloInfo,
) {
    let outcome = tokio::select! {
        () = active.cancel.cancelled() => Outcome::Done,
        o = Session::new(&engine, &active, key, session, ip, hello).run(conn) => o,
    };
    engine
        .downloads_manager()
        .session_ended(&engine, &active, key, session, ip, outcome);
}

pub(crate) async fn connect(
    engine: &Engine,
    addr: SocketAddrV4,
    user_hash: Option<UserHash>,
    crypt: u8,
) -> Result<(PeerConn, HelloInfo), Outcome> {
    engine.ensure_tunnel().map_err(Outcome::Failed)?;
    engine
        .guard()
        .check_outgoing_peer(addr)
        .map_err(|r| Outcome::Failed(r.to_string()))?;

    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| Outcome::Failed("connect timeout".into()))?
        .map_err(|e| Outcome::Failed(format!("connect: {e}")))?;
    let _ = tcp.set_nodelay(true);

    let stream = match user_hash {
        Some(h) if crypt & crypt_flags::SUPPORTED != 0 => {
            crypt_stream::connect_peer(tcp, &h).await.map_err(|e| {
                engine
                    .guard()
                    .stats
                    .handshake_failures
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Outcome::Failed(e.to_string())
            })?
        }
        _ if engine.config().obfuscation == ObfuscationMode::Required => {
            return Err(Outcome::Failed("source cannot obfuscate".into()));
        }
        _ => CryptStream::plain(tcp, Vec::new()),
    };
    let mut conn = Framed::new(stream, Ed2kCodec::with_max_packet(PEER_MAX_PACKET));

    conn.send(engine.our_hello().to_hello())
        .await
        .map_err(|e| Outcome::Failed(e.to_string()))?;
    let deadline = tokio::time::Instant::now() + REPLY_TIMEOUT;
    loop {
        let pkt = tokio::time::timeout_at(deadline, conn.next())
            .await
            .map_err(|_| Outcome::Failed("no hello answer".into()))?
            .ok_or_else(|| Outcome::Failed("closed before hello answer".into()))?
            .map_err(|e| Outcome::Violation(format!("bad packet: {e}")))?;
        match PeerMessage::from_packet(&pkt) {
            Ok(PeerMessage::HelloAnswer(h)) => {
                if user_hash.is_some_and(|expected| expected != h.user_hash) {
                    return Err(Outcome::Failed("user hash mismatch".into()));
                }
                return Ok((conn, h));
            }
            Ok(_) => {}
            Err(e) => return Err(Outcome::Violation(format!("bad hello answer: {e}"))),
        }
    }
}

struct Session<'a> {
    engine: &'a Engine,
    active: &'a Arc<Active>,
    key: SourceKey,
    id: SessionId,
    ip: Ipv4Addr,
    hello: HelloInfo,
    parts: PeerParts,
    in_flight: Vec<(u64, u64)>,
    asked_upload: bool,
    queued: Option<u32>,
    downloading: bool,
    awaiting_hashset: bool,
    noise: u32,
}

impl<'a> Session<'a> {
    fn new(
        engine: &'a Engine,
        active: &'a Arc<Active>,
        key: SourceKey,
        id: SessionId,
        ip: Ipv4Addr,
        hello: HelloInfo,
    ) -> Self {
        // What we learnt about this source last time, in case it grants a
        // slot before re-sending its part status.
        let parts = active
            .sources
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            .map(|s| s.parts.clone())
            .unwrap_or_default();
        Self {
            engine,
            active,
            key,
            id,
            ip,
            hello,
            parts,
            in_flight: Vec::new(),
            asked_upload: false,
            queued: None,
            downloading: false,
            awaiting_hashset: false,
            noise: 0,
        }
    }

    async fn send(conn: &mut PeerConn, pkt: RawPacket) -> Result<(), Outcome> {
        conn.send(pkt)
            .await
            .map_err(|e| Outcome::Failed(e.to_string()))
    }

    async fn run(mut self, mut conn: PeerConn) -> Outcome {
        match self.drive(&mut conn).await {
            Ok(o) | Err(o) => {
                if matches!(o, Outcome::Done) {
                    let _ = conn.send(peer::cancel_transfer()).await;
                }
                o
            }
        }
    }

    async fn drive(&mut self, conn: &mut PeerConn) -> Result<Outcome, Outcome> {
        let hash = self.active.hash;
        Self::send(conn, peer::request_filename(&hash)).await?;
        Self::send(conn, peer::set_req_file_id(&hash)).await?;

        loop {
            let wait = if self.downloading {
                DATA_TIMEOUT
            } else if self.queued.is_some() {
                QUEUE_WAIT
            } else {
                REPLY_TIMEOUT
            };
            let pkt = match tokio::time::timeout(wait, conn.next()).await {
                Err(_) if self.queued.is_some() && !self.downloading => {
                    return Ok(Outcome::Queued(self.queued));
                }
                Err(_) => return Err(Outcome::Failed("peer went quiet".into())),
                Ok(None) if self.queued.is_some() && !self.downloading => {
                    return Ok(Outcome::Queued(self.queued));
                }
                Ok(None) => return Err(Outcome::Failed("connection closed".into())),
                Ok(Some(Err(e))) => return Err(Outcome::Violation(format!("bad packet: {e}"))),
                Ok(Some(Ok(p))) => p,
            };
            let msg = PeerMessage::from_packet(&pkt)
                .map_err(|e| Outcome::Violation(format!("malformed message: {e}")))?;

            match msg {
                PeerMessage::NoFile(h) if h == hash => return Ok(Outcome::NoFile),
                PeerMessage::FileStatus { hash: h, parts } if h == hash => {
                    self.parts = match parts {
                        None => PeerParts::Complete,
                        Some(bits) if bits.len() as u64 == ed2k_part_count(self.active.size) => {
                            PeerParts::Some(bits)
                        }
                        Some(_) => {
                            return Err(Outcome::Failed("part status has the wrong length".into()));
                        }
                    };
                    if let Some(src) = self
                        .active
                        .sources
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .get_mut(&self.key)
                    {
                        src.parts = self.parts.clone();
                    }
                    if !self
                        .active
                        .map
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .wants_from(self.parts.as_option())
                    {
                        return Ok(Outcome::NothingNeeded);
                    }
                    if self.active.needs_hashset() {
                        self.awaiting_hashset = true;
                        Self::send(conn, peer::hashset_request(&hash)).await?;
                    } else {
                        self.ask_upload(conn).await?;
                    }
                }
                PeerMessage::HashSet { hash: h, parts } if h == hash => {
                    if self.awaiting_hashset {
                        self.awaiting_hashset = false;
                        self.active
                            .set_hashset(self.engine, parts)
                            .map_err(Outcome::Violation)?;
                        self.ask_upload(conn).await?;
                    }
                }
                PeerMessage::QueueRank(rank) => {
                    if !self.downloading {
                        self.queued = Some(rank);
                    }
                }
                PeerMessage::AcceptUpload => {
                    if !self.downloading {
                        self.downloading = true;
                        self.queued = None;
                        if !self.refill(conn).await? {
                            return Ok(Outcome::Done);
                        }
                    }
                }
                PeerMessage::Data(block) => {
                    if !self.downloading {
                        return Err(Outcome::Violation("data before an upload slot".into()));
                    }
                    self.on_data(block).await?;
                    if !self.refill(conn).await? {
                        return Ok(Outcome::Done);
                    }
                }
                PeerMessage::OutOfParts | PeerMessage::Cancel => return Ok(Outcome::Queued(None)),
                // Uploads go through their own connections (upload.rs); on a
                // download session we never show our shared files.
                PeerMessage::AskSharedFiles => Self::send(conn, peer::ask_shared_denied()).await?,
                PeerMessage::FileDesc { rating, comment } => self.engine.on_peer_note(
                    self.active.hash,
                    self.hello.user_hash,
                    self.hello.nickname.as_deref(),
                    rating,
                    comment,
                ),
                PeerMessage::FileNameRequest(h)
                | PeerMessage::SetFileId(h)
                | PeerMessage::HashSetRequest(h)
                | PeerMessage::UploadRequest(h) => {
                    Self::send(conn, peer::file_not_found(&h)).await?;
                }
                _ => {
                    self.noise += 1;
                    if self.noise > MAX_NOISE {
                        return Err(Outcome::Failed("too many unexpected messages".into()));
                    }
                }
            }
        }
    }

    async fn ask_upload(&mut self, conn: &mut PeerConn) -> Result<(), Outcome> {
        if !self.asked_upload {
            self.asked_upload = true;
            Self::send(conn, peer::start_upload_req(&self.active.hash)).await?;
        }
        Ok(())
    }

    /// Keeps up to three blocks requested. Returns false when there is
    /// nothing left to get from this peer.
    async fn refill(&mut self, conn: &mut PeerConn) -> Result<bool, Outcome> {
        let free = BLOCKS_PER_REQUEST.saturating_sub(self.in_flight.len());
        if free > 0 {
            let new = self
                .active
                .map
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .assign(self.id, self.parts.as_option(), free);
            if !new.is_empty() {
                Self::send(conn, peer::request_parts(&self.active.hash, &new)).await?;
                self.in_flight.extend(new);
            }
        }
        Ok(!self.in_flight.is_empty())
    }

    async fn on_data(&mut self, block: DataBlock) -> Result<(), Outcome> {
        if block.hash != self.active.hash {
            return Err(Outcome::Violation("data for another file".into()));
        }
        // Must fall inside a block we asked this peer for.
        let Some(slot) = self
            .in_flight
            .iter()
            .position(|&(s, e)| s <= block.start && block.end <= e)
        else {
            return Err(Outcome::Violation("data we did not request".into()));
        };

        let accepted = {
            let mut map = self
                .active
                .map
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            map.accept(self.id, self.ip, block.start, block.end)
        };
        let accepted = match accepted {
            Ok(a) => a,
            // Our own timeout released the block; drop the data quietly.
            Err(DataError::NotAssigned) => {
                self.in_flight.remove(slot);
                return Ok(());
            }
            Err(e) => return Err(Outcome::Violation(e.to_string())),
        };

        let active = Arc::clone(self.active);
        let start = block.start;
        let data = block.data;
        let len = data.len() as u64;
        let write = tokio::task::spawn_blocking(move || {
            let mut f = active
                .file
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            Storage::write_at(&mut f, start, &data)
        })
        .await;
        match write {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                self.active.set_error(format!("cannot write: {e}"));
                return Err(Outcome::Failed(format!("disk write failed: {e}")));
            }
            Err(e) => return Err(Outcome::Failed(format!("write task failed: {e}"))),
        }
        self.active.add_bytes(len);

        if accepted.block_done {
            self.in_flight.remove(slot);
        }
        if let Some(part) = accepted.part_ready {
            self.active.verify_part(self.engine, part);
        }
        Ok(())
    }
}

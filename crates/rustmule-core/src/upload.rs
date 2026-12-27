//! Serving shared files to other clients.
//!
//! Rules, enforced here:
//! - Only files our own scan found (completed files in the incoming and
//!   shared folders), opened through a capability handle on their folder
//!   and checked against the size and date they were hashed with.
//! - Only over obfuscated connections: a peer that connected in the clear
//!   is told we do not have the file, whatever the obfuscation policy.
//! - A fixed number of upload slots; everyone else waits in a queue, first
//!   come first served. One slot and a few queue places per IP, so one
//!   address cannot take everything with made-up user hashes.
//! - One speed limit shared by every upload.
//! - Peers still cannot list our files, and nothing we send says which other
//!   files we have: each file is only confirmed to whoever asks for it by hash.
//!
//! eMule's flow: the downloader asks for the file name and status, the part
//! hashes, then an upload slot. With a free slot we accept; otherwise we send
//! its queue rank and it hangs up. When a slot frees we call the first waiter
//! back (HighID, obfuscation supported) and accept on that connection; a
//! LowID waiter gets it when it asks again. After about one part or half an
//! hour, if someone else is waiting, the slot goes back to the queue.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ed2k_proto::FileHash;
use ed2k_proto::UserHash;
use ed2k_proto::codec::RawPacket;
use ed2k_proto::hash::PART_SIZE;
use ed2k_proto::peer::{self, BLOCK_SIZE, HelloInfo, PeerMessage, UPLOAD_CHUNK, crypt_flags};
use futures::{FutureExt, SinkExt, StreamExt};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::engine::Engine;
use crate::model::{QueuedUpload, UploadInfo, UploadState, UploadsView};
use crate::peer_session::{self, PeerConn};
use crate::shared::{self, ServedFile};

/// Waiting for the next request while not uploading.
const IDLE_TIMEOUT: Duration = Duration::from_secs(40);
/// Uploading, but the peer stopped asking for data.
const DATA_IDLE: Duration = Duration::from_secs(60);
/// Most clients waiting at once.
const MAX_QUEUE: usize = 500;
/// Queue places per IP.
const MAX_QUEUED_PER_IP: usize = 3;
/// A waiter that has not asked again in this long is dropped (eMule
/// re-asks about every 29 minutes).
const QUEUE_EXPIRY: Duration = Duration::from_secs(60 * 60);
/// After this much in one slot, give it to the next waiter.
const SESSION_BYTES: u64 = PART_SIZE;
/// Or after this long.
const SESSION_TIME: Duration = Duration::from_secs(30 * 60);
/// Requested ranges kept per slot (eMule asks for three at a time).
const MAX_PENDING_RANGES: usize = 9;
/// Ranges remembered as sent, to skip repeated requests.
const DONE_MEMORY: usize = 32;
/// Largest range accepted in a request (eMule asks for 180 KiB blocks).
const MAX_RANGE: u64 = 4 * BLOCK_SIZE;
/// Bytes read from disk at a time.
const READ_SIZE: u64 = BLOCK_SIZE;
/// Unexpected messages tolerated per connection.
const MAX_NOISE: u32 = 100;
/// Window for the speed shown in the UI.
const SPEED_WINDOW: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// Speed limit and measurement
// ---------------------------------------------------------------------------

/// Token bucket shared by every upload. Rate 0 means no limit.
pub(crate) struct Throttle {
    rate: AtomicU64,
    bucket: Mutex<(f64, Instant)>,
}

impl Throttle {
    pub(crate) fn new(kbps: u32) -> Self {
        Self {
            rate: AtomicU64::new(u64::from(kbps) * 1024),
            bucket: Mutex::new((0.0, Instant::now())),
        }
    }

    pub(crate) fn set_kbps(&self, kbps: u32) {
        self.rate.store(u64::from(kbps) * 1024, Ordering::Relaxed);
    }

    /// Waits until `n` bytes may be sent.
    pub(crate) async fn take(&self, n: usize) {
        #[expect(clippy::cast_precision_loss, reason = "rates and sizes are small")]
        let n = n as f64;
        loop {
            let rate = self.rate.load(Ordering::Relaxed);
            if rate == 0 {
                return;
            }
            #[expect(clippy::cast_precision_loss, reason = "rates are small")]
            let rate = rate as f64;
            let wait = {
                let mut b = self.bucket.lock().unwrap_or_else(PoisonError::into_inner);
                let now = Instant::now();
                // A steady stream like eMule's: at most a tenth of a second of
                // burst (and always room for one chunk). Long bursts make
                // some clients stop reading the socket.
                let cap = (rate / 10.0).max(n);
                b.0 = (b.0 + now.duration_since(b.1).as_secs_f64() * rate).min(cap);
                b.1 = now;
                if b.0 >= n {
                    b.0 -= n;
                    return;
                }
                (n - b.0) / rate
            };
            tokio::time::sleep(Duration::from_secs_f64(wait.min(1.0))).await;
        }
    }
}

/// Bytes sent over the last few seconds.
#[derive(Default)]
struct Meter {
    samples: VecDeque<(Instant, u64)>,
}

impl Meter {
    fn add(&mut self, n: u64) {
        let now = Instant::now();
        self.samples.push_back((now, n));
        self.trim(now);
    }

    fn trim(&mut self, now: Instant) {
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) > SPEED_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    fn rate(&mut self) -> u64 {
        self.trim(Instant::now());
        self.samples.iter().map(|(_, n)| n).sum::<u64>() / SPEED_WINDOW.as_secs()
    }
}

// ---------------------------------------------------------------------------
// Slots and queue
// ---------------------------------------------------------------------------

/// Who is asking, from its hello.
#[derive(Clone)]
pub(crate) struct Peer {
    pub(crate) user: UserHash,
    pub(crate) nick: String,
    pub(crate) ip: Ipv4Addr,
    /// TCP port for a callback; 0 if it cannot be called back.
    pub(crate) port: u16,
    pub(crate) crypt: u8,
    /// Takes our rating and comment of the file (`OP_FILEDESC`).
    pub(crate) accepts_comments: bool,
}

impl Peer {
    fn from_hello(hello: &HelloInfo, ip: Ipv4Addr) -> Self {
        // A LowID client cannot be reached: no callback.
        let reachable = !hello.client_id.is_low_id() && hello.port != 0;
        Self {
            user: hello.user_hash,
            nick: hello
                .nickname
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| "(sin nombre)".to_owned()),
            ip,
            port: if reachable { hello.port } else { 0 },
            crypt: hello.crypt,
            accepts_comments: hello.accepts_comments,
        }
    }

    fn callable(&self) -> bool {
        self.port != 0 && self.crypt & crypt_flags::SUPPORTED != 0
    }
}

struct Slot {
    id: u64,
    peer: Peer,
    file: FileHash,
    file_name: String,
    sent: u64,
    started: Instant,
    meter: Meter,
    connecting: bool,
    cancel: CancellationToken,
}

struct Waiter {
    peer: Peer,
    file: FileHash,
    file_name: String,
    since: Instant,
    last_seen: Instant,
    /// The connection that asked, while it is still open.
    live: Option<oneshot::Sender<Grant>>,
}

/// A slot given to a connection.
pub(crate) struct Grant {
    id: u64,
    cancel: CancellationToken,
}

/// A waiter to call back, for the engine to spawn.
pub(crate) struct Callback {
    peer: Peer,
    file: FileHash,
    grant: Grant,
}

/// Answer to a slot request.
pub(crate) enum Ask {
    Granted(Grant),
    Queued(u16, oneshot::Receiver<Grant>),
    Refused,
}

#[derive(Default)]
struct FileStats {
    uploaded: u64,
    requests: u64,
}

struct State {
    enabled: bool,
    slots: usize,
    next_id: u64,
    active: Vec<Slot>,
    queue: Vec<Waiter>,
    stats: HashMap<FileHash, FileStats>,
    total: u64,
}

/// Upload slots, queue and speed limit.
pub(crate) struct Uploads {
    st: Mutex<State>,
    pub(crate) throttle: Throttle,
}

impl Uploads {
    pub(crate) fn new(enabled: bool, slots: usize, kbps: u32) -> Self {
        Self {
            st: Mutex::new(State {
                enabled,
                slots: slots.max(1),
                next_id: 1,
                active: Vec::new(),
                queue: Vec::new(),
                stats: HashMap::new(),
                total: 0,
            }),
            throttle: Throttle::new(kbps),
        }
    }

    fn st(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn new_slot(
        st: &mut State,
        peer: Peer,
        file: FileHash,
        file_name: String,
        connecting: bool,
    ) -> Grant {
        let id = st.next_id;
        st.next_id += 1;
        let cancel = CancellationToken::new();
        st.active.push(Slot {
            id,
            peer,
            file,
            file_name,
            sent: 0,
            started: Instant::now(),
            meter: Meter::default(),
            connecting,
            cancel: cancel.clone(),
        });
        Grant { id, cancel }
    }

    /// A peer asks for a slot to download `file`.
    pub(crate) fn request(&self, peer: Peer, file: &ServedFile) -> Ask {
        let mut st = self.st();
        if !st.enabled {
            return Ask::Refused;
        }
        st.stats.entry(file.hash).or_default().requests += 1;

        // Already has a slot (another file on a second connection, or a
        // reconnect while the old session times out): it waits in the queue
        // like anyone else. Never cancel the running slot for it.
        if st
            .active
            .iter()
            .any(|s| s.peer.user == peer.user && s.peer.ip != peer.ip)
        {
            return Ask::Refused; // someone else using its user hash
        }
        let existing = st.queue.iter().position(|w| w.peer.user == peer.user);
        if let Some(pos) = existing
            && st.queue[pos].peer.ip != peer.ip
        {
            return Ask::Refused;
        }
        let slot_on_ip = st.active.iter().any(|s| s.peer.ip == peer.ip);

        // A free slot and nobody reachable waiting ahead: take it now.
        let ahead = st.queue[..existing.unwrap_or(st.queue.len())]
            .iter()
            .any(|w| w.live.is_some() || w.peer.callable());
        if st.active.len() < st.slots && !slot_on_ip && !ahead {
            if let Some(pos) = existing {
                st.queue.remove(pos);
            }
            return Ask::Granted(Self::new_slot(
                &mut st,
                peer,
                file.hash,
                file.name.clone(),
                false,
            ));
        }

        // Otherwise wait in the queue, keeping the place it already had.
        let (tx, rx) = oneshot::channel();
        let now = Instant::now();
        let pos = match existing {
            Some(pos) => {
                let w = &mut st.queue[pos];
                w.peer = peer;
                w.file = file.hash;
                w.file_name.clone_from(&file.name);
                w.last_seen = now;
                w.live = Some(tx);
                pos
            }
            None => {
                let on_ip = st.queue.iter().filter(|w| w.peer.ip == peer.ip).count();
                if st.queue.len() >= MAX_QUEUE || on_ip >= MAX_QUEUED_PER_IP {
                    return Ask::Refused;
                }
                st.queue.push(Waiter {
                    peer,
                    file: file.hash,
                    file_name: file.name.clone(),
                    since: now,
                    last_seen: now,
                    live: Some(tx),
                });
                st.queue.len() - 1
            }
        };
        Ask::Queued(u16::try_from(pos + 1).unwrap_or(u16::MAX), rx)
    }

    /// Frees a slot. Returns waiters to call back.
    pub(crate) fn release(&self, id: u64) -> Vec<Callback> {
        let mut st = self.st();
        st.active.retain(|s| s.id != id);
        Self::fill(&mut st)
    }

    /// Gives free slots to the first reachable waiters.
    fn fill(st: &mut State) -> Vec<Callback> {
        let mut callbacks = Vec::new();
        if !st.enabled {
            return callbacks;
        }
        let mut i = 0;
        while st.active.len() < st.slots && i < st.queue.len() {
            if st.active.iter().any(|s| s.peer.ip == st.queue[i].peer.ip) {
                i += 1;
                continue;
            }
            // Its connection is still open: grant it there.
            if let Some(live) = st.queue[i].live.take() {
                let w = st.queue.remove(i);
                let grant = Self::new_slot(st, w.peer.clone(), w.file, w.file_name.clone(), false);
                let id = grant.id;
                match live.send(grant) {
                    Ok(()) => continue,
                    Err(_) => {
                        // It hung up meanwhile: back in its place, not live.
                        st.active.retain(|s| s.id != id);
                        st.queue.insert(i, Waiter { live: None, ..w });
                    }
                }
            }
            if st.queue[i].peer.callable() {
                let w = st.queue.remove(i);
                let grant = Self::new_slot(st, w.peer.clone(), w.file, w.file_name.clone(), true);
                callbacks.push(Callback {
                    peer: w.peer,
                    file: w.file,
                    grant,
                });
                continue;
            }
            // A LowID waiter: it gets a slot when it asks again.
            i += 1;
        }
        callbacks
    }

    /// Housekeeping: drop waiters that stopped asking, fill free slots.
    pub(crate) fn tick(&self) -> Vec<Callback> {
        let mut st = self.st();
        st.queue.retain(|w| w.last_seen.elapsed() < QUEUE_EXPIRY);
        Self::fill(&mut st)
    }

    /// The callback connected: the slot is now uploading.
    fn connected(&self, id: u64) {
        if let Some(s) = self.st().active.iter_mut().find(|s| s.id == id) {
            s.connecting = false;
        }
    }

    fn add_sent(&self, id: u64, file: FileHash, n: u64) {
        let mut st = self.st();
        st.total += n;
        st.stats.entry(file).or_default().uploaded += n;
        if let Some(s) = st.active.iter_mut().find(|s| s.id == id) {
            s.sent += n;
            s.meter.add(n);
            if s.file != file {
                s.file = file;
            }
        }
    }

    fn set_file(&self, id: u64, file: &ServedFile) {
        if let Some(s) = self.st().active.iter_mut().find(|s| s.id == id) {
            s.file = file.hash;
            s.file_name.clone_from(&file.name);
        }
    }

    /// The slot had its share and someone reachable is waiting.
    fn should_rotate(&self, id: u64) -> bool {
        let st = self.st();
        let Some(s) = st.active.iter().find(|s| s.id == id) else {
            return true;
        };
        let used = s.sent >= SESSION_BYTES || s.started.elapsed() >= SESSION_TIME;
        used && st
            .queue
            .iter()
            .any(|w| (w.live.is_some() || w.peer.callable()) && w.peer.ip != s.peer.ip)
    }

    pub(crate) fn set_slots(&self, n: usize) -> Vec<Callback> {
        let mut st = self.st();
        st.slots = n.max(1);
        Self::fill(&mut st)
    }

    /// Turns sharing on or off. Off ends every upload and empties the queue.
    pub(crate) fn set_enabled(&self, enabled: bool) {
        let mut st = self.st();
        st.enabled = enabled;
        if !enabled {
            for s in st.active.drain(..) {
                s.cancel.cancel();
            }
            st.queue.clear();
        }
    }

    pub(crate) fn speed(&self) -> u64 {
        self.st().active.iter_mut().map(|s| s.meter.rate()).sum()
    }

    /// Uploaded bytes and requests for a file since start.
    pub(crate) fn file_stats(&self, hash: &FileHash) -> (u64, u64) {
        self.st()
            .stats
            .get(hash)
            .map_or((0, 0), |s| (s.uploaded, s.requests))
    }

    pub(crate) fn view(&self, limit_kbps: u32) -> UploadsView {
        let mut st = self.st();
        let st = &mut *st;
        let active = st
            .active
            .iter_mut()
            .map(|s| UploadInfo {
                id: s.id,
                peer: s.peer.nick.clone(),
                file_name: s.file_name.clone(),
                file_hash: s.file,
                state: if s.connecting {
                    UploadState::Connecting
                } else {
                    UploadState::Uploading
                },
                sent: s.sent,
                speed: s.meter.rate(),
                seconds: s.started.elapsed().as_secs(),
            })
            .collect();
        let queue = st
            .queue
            .iter()
            .enumerate()
            .map(|(i, w)| QueuedUpload {
                rank: i + 1,
                peer: w.peer.nick.clone(),
                file_name: w.file_name.clone(),
                file_hash: w.file,
                waiting: w.since.elapsed().as_secs(),
                reachable: w.peer.callable(),
            })
            .collect();
        UploadsView {
            sharing: st.enabled,
            slots: st.slots,
            limit_kbps,
            total_uploaded: st.total,
            active,
            queue,
        }
    }
}

// ---------------------------------------------------------------------------
// Connections
// ---------------------------------------------------------------------------

/// Why an upload connection ended.
enum End {
    Closed,
    Violation(String),
}

struct Running {
    id: u64,
    cancel: CancellationToken,
    file: Arc<ServedFile>,
    handle: Arc<Mutex<std::fs::File>>,
    pending: VecDeque<(u64, u64)>,
    done: VecDeque<(u64, u64)>,
}

struct Conn {
    engine: Engine,
    peer: Peer,
    obfuscated: bool,
    /// File selected with `SETREQFILEID` / `REQUESTFILENAME`.
    selected: Option<Arc<ServedFile>>,
    slot: Option<Running>,
    grant_rx: Option<oneshot::Receiver<Grant>>,
    noise: u32,
}

/// Serves a peer that connected to us, after the hello exchange.
pub(crate) async fn serve_incoming(engine: Engine, conn: PeerConn, hello: HelloInfo, ip: Ipv4Addr) {
    let obfuscated = conn.get_ref().is_obfuscated();
    let c = Conn {
        engine,
        peer: Peer::from_hello(&hello, ip),
        obfuscated,
        selected: None,
        slot: None,
        grant_rx: None,
        noise: 0,
    };
    c.run(conn, None).await;
}

/// Calls a waiter back to give it its slot.
pub(crate) async fn callback(engine: Engine, cb: Callback) {
    let addr = SocketAddrV4::new(cb.peer.ip, cb.peer.port);
    let id = cb.grant.id;
    let file = engine.served_file(&cb.file);
    let connected = match file {
        None => None,
        Some(_) => tokio::select! {
            () = cb.grant.cancel.cancelled() => None,
            r = peer_session::connect(&engine, addr, Some(cb.peer.user), cb.peer.crypt) => r.ok(),
        },
    };
    let Some((conn, hello)) = connected else {
        tracing::debug!(%addr, "upload callback failed");
        engine.end_upload_slot(id);
        return;
    };
    engine.uploads().connected(id);
    let c = Conn {
        peer: Peer::from_hello(&hello, cb.peer.ip),
        obfuscated: conn.get_ref().is_obfuscated(),
        engine,
        selected: file,
        slot: None,
        grant_rx: None,
        noise: 0,
    };
    c.run(conn, Some(cb.grant)).await;
}

impl Conn {
    async fn run(mut self, mut conn: PeerConn, granted: Option<Grant>) {
        let outcome = async {
            if let Some(g) = granted {
                self.start_slot(&mut conn, g).await?;
            }
            self.serve(&mut conn).await
        }
        .await;
        if let Err(End::Violation(why)) = outcome {
            tracing::debug!(ip = %self.peer.ip, %why, "upload peer misbehaved");
            self.engine.guard().strike(self.peer.ip, &why);
        }
        if let Some(run) = self.slot.take() {
            self.engine.end_upload_slot(run.id);
        }
    }

    async fn send(conn: &mut PeerConn, pkt: RawPacket) -> Result<(), End> {
        conn.send(pkt).await.map_err(|_| End::Closed)
    }

    async fn serve(&mut self, conn: &mut PeerConn) -> Result<(), End> {
        loop {
            // Uploading with data to send: answer whatever came in, then the
            // next block.
            if self.slot.as_ref().is_some_and(|r| !r.pending.is_empty()) {
                while let Some(next) = conn.next().now_or_never() {
                    match next {
                        Some(Ok(pkt)) => self.handle(conn, &pkt).await?,
                        Some(Err(e)) => return Err(End::Violation(format!("bad packet: {e}"))),
                        None => return Err(End::Closed),
                    }
                }
                if self.slot.as_ref().is_some_and(|r| r.cancel.is_cancelled()) {
                    self.stop_slot();
                    continue;
                }
                if self.slot.as_ref().is_some_and(|r| !r.pending.is_empty()) {
                    self.send_block(conn).await?;
                }
                continue;
            }

            let wait = if self.slot.is_some() {
                DATA_IDLE
            } else {
                IDLE_TIMEOUT
            };
            let cancel = self.slot.as_ref().map(|r| r.cancel.clone());
            tokio::select! {
                r = tokio::time::timeout(wait, conn.next()) => match r {
                    Ok(Some(Ok(pkt))) => self.handle(conn, &pkt).await?,
                    Ok(Some(Err(e))) => return Err(End::Violation(format!("bad packet: {e}"))),
                    Ok(None) | Err(_) => return Err(End::Closed),
                },
                g = async { self.grant_rx.as_mut().expect("checked").await }, if self.grant_rx.is_some() => {
                    self.grant_rx = None;
                    if let Ok(g) = g {
                        self.start_slot(conn, g).await?;
                    }
                },
                () = async { cancel.as_ref().expect("checked").cancelled().await }, if cancel.is_some() => {
                    self.stop_slot();
                    let _ = Self::send(conn, peer::out_of_part_reqs()).await;
                },
            }
        }
    }

    fn lookup(&self, hash: &FileHash) -> Option<Arc<ServedFile>> {
        if !self.obfuscated {
            return None;
        }
        self.engine.served_file(hash)
    }

    async fn handle(&mut self, conn: &mut PeerConn, pkt: &RawPacket) -> Result<(), End> {
        let msg = PeerMessage::from_packet(pkt).map_err(|e| End::Violation(e.to_string()))?;
        tracing::trace!(peer = %self.peer.nick, ?msg, "upload peer message");
        match msg {
            PeerMessage::FileNameRequest(h) => match self.lookup(&h) {
                Some(f) => {
                    Self::send(conn, peer::filename_answer(&h, &f.name)).await?;
                    // Like eMule: our rating and comment right after the name.
                    if self.peer.accepts_comments
                        && let Some(note) = self.engine.my_note(&h)
                    {
                        Self::send(conn, peer::file_desc(note.rating, &note.comment)).await?;
                    }
                    self.selected = Some(f);
                }
                None => Self::send(conn, peer::file_not_found(&h)).await?,
            },
            PeerMessage::SetFileId(h) => match self.lookup(&h) {
                Some(f) => {
                    Self::send(conn, peer::file_status_complete(&h)).await?;
                    self.selected = Some(f);
                }
                None => Self::send(conn, peer::file_not_found(&h)).await?,
            },
            PeerMessage::HashSetRequest(h) => match self.lookup(&h) {
                Some(f) => Self::send(conn, peer::hashset_answer(&h, &f.parts)).await?,
                None => Self::send(conn, peer::file_not_found(&h)).await?,
            },
            PeerMessage::UploadRequest(h) => {
                let file = if h == FileHash::default() {
                    self.selected.as_ref().and_then(|f| self.lookup(&f.hash))
                } else {
                    self.lookup(&h)
                };
                let Some(file) = file else {
                    return Self::send(conn, peer::file_not_found(&h)).await;
                };
                self.selected = Some(Arc::clone(&file));
                if let Some(run) = &self.slot {
                    // Already has a slot: confirm it, maybe for another file.
                    if run.file.hash != file.hash {
                        self.switch_file(&file).await?;
                    }
                    return Self::send(conn, peer::accept_upload()).await;
                }
                self.ask_slot(conn, &file).await?;
            }
            PeerMessage::PartsRequest { hash, ranges } => {
                let Some(run) = &self.slot else {
                    // No slot: eMule clients sometimes ask early; ignore.
                    return self.noise();
                };
                if run.file.hash != hash {
                    let Some(file) = self.lookup(&hash) else {
                        return Self::send(conn, peer::file_not_found(&hash)).await;
                    };
                    self.switch_file(&file).await?;
                }
                let run = self.slot.as_mut().expect("checked");
                for (s, e) in ranges {
                    if e > run.file.size || e - s > MAX_RANGE {
                        return Err(End::Violation(format!("bad range {s}..{e}")));
                    }
                    let repeated = run.pending.contains(&(s, e)) || run.done.contains(&(s, e));
                    if !repeated && run.pending.len() < MAX_PENDING_RANGES {
                        run.pending.push_back((s, e));
                    }
                }
            }
            PeerMessage::EndOfDownload | PeerMessage::Cancel => self.stop_slot(),
            PeerMessage::AskSharedFiles => Self::send(conn, peer::ask_shared_denied()).await?,
            _ => self.noise()?,
        }
        Ok(())
    }

    fn noise(&mut self) -> Result<(), End> {
        self.noise += 1;
        if self.noise > MAX_NOISE {
            return Err(End::Violation("too many unexpected messages".into()));
        }
        Ok(())
    }

    async fn ask_slot(&mut self, conn: &mut PeerConn, file: &Arc<ServedFile>) -> Result<(), End> {
        match self.engine.uploads().request(self.peer.clone(), file) {
            Ask::Granted(g) => self.start_slot(conn, g).await,
            Ask::Queued(rank, rx) => {
                self.grant_rx = Some(rx);
                Self::send(conn, peer::queue_ranking(rank)).await
            }
            // Queue full, sharing off or an identity clash: say nothing more.
            Ask::Refused => Ok(()),
        }
    }

    async fn open(&self, file: &ServedFile) -> Option<std::fs::File> {
        let roots = self.engine.share_roots();
        let path = file.path.clone();
        let probe = ServedFile {
            hash: file.hash,
            name: String::new(),
            path,
            size: file.size,
            mtime: file.mtime,
            parts: Vec::new(),
        };
        let result = tokio::task::spawn_blocking(move || shared::open_for_upload(&roots, &probe))
            .await
            .ok()?;
        match result {
            Ok(f) => Some(f),
            Err(e) => {
                tracing::warn!(file = %file.name, error = %e, "cannot upload shared file");
                // Moved, deleted or changed: the next scan updates the list.
                self.engine.rescan_shared();
                None
            }
        }
    }

    async fn start_slot(&mut self, conn: &mut PeerConn, g: Grant) -> Result<(), End> {
        let Some(file) = self.selected.clone() else {
            self.engine.end_upload_slot(g.id);
            return Ok(());
        };
        let Some(handle) = self.open(&file).await else {
            self.engine.end_upload_slot(g.id);
            return Self::send(conn, peer::file_not_found(&file.hash)).await;
        };
        self.engine.uploads().set_file(g.id, &file);
        tracing::info!(peer = %self.peer.nick, file = %file.name, "upload slot granted");
        self.slot = Some(Running {
            id: g.id,
            cancel: g.cancel,
            file,
            handle: Arc::new(Mutex::new(handle)),
            pending: VecDeque::new(),
            done: VecDeque::new(),
        });
        Self::send(conn, peer::accept_upload()).await
    }

    async fn switch_file(&mut self, file: &Arc<ServedFile>) -> Result<(), End> {
        let Some(handle) = self.open(file).await else {
            self.stop_slot();
            return Ok(());
        };
        if let Some(run) = &mut self.slot {
            self.engine.uploads().set_file(run.id, file);
            run.file = Arc::clone(file);
            run.handle = Arc::new(Mutex::new(handle));
            run.pending.clear();
            run.done.clear();
        }
        Ok(())
    }

    fn stop_slot(&mut self) {
        if let Some(run) = self.slot.take() {
            self.engine.end_upload_slot(run.id);
        }
    }

    /// Sends the next piece of the first requested range.
    async fn send_block(&mut self, conn: &mut PeerConn) -> Result<(), End> {
        let run = self.slot.as_mut().expect("caller checked");
        let (start, end) = *run.pending.front().expect("caller checked");
        let stop = end.min(start + READ_SIZE);
        let handle = Arc::clone(&run.handle);
        let len = usize::try_from(stop - start).unwrap_or(0);
        let data = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
            let mut f = handle.lock().unwrap_or_else(PoisonError::into_inner);
            f.seek(SeekFrom::Start(start))?;
            let mut buf = vec![0u8; len];
            f.read_exact(&mut buf)?;
            Ok(buf)
        })
        .await
        .map_err(|_| End::Closed)?;
        let Ok(data) = data else {
            tracing::warn!(file = %run.file.name, "read error while uploading");
            self.engine.rescan_shared();
            self.stop_slot();
            return Ok(());
        };

        let id = run.id;
        let hash = run.file.hash;
        let cancel = run.cancel.clone();
        let mut pos = start;
        for piece in data.chunks(UPLOAD_CHUNK) {
            self.engine.uploads().throttle.take(piece.len()).await;
            if cancel.is_cancelled() {
                break;
            }
            Self::send(conn, peer::sending_part(&hash, pos, piece)).await?;
            pos += piece.len() as u64;
            self.engine.uploads().add_sent(id, hash, piece.len() as u64);
        }

        let Some(run) = self.slot.as_mut() else {
            return Ok(());
        };
        if let Some(front) = run.pending.front_mut()
            && *front == (start, end)
        {
            if pos >= end {
                run.pending.pop_front();
                run.done.push_back((start, end));
                if run.done.len() > DONE_MEMORY {
                    run.done.pop_front();
                }
            } else {
                front.0 = pos;
            }
        }

        // Its share is used up and someone is waiting: back to the queue.
        if self.engine.uploads().should_rotate(id) {
            tracing::info!(peer = %self.peer.nick, "upload slot rotated to the next in queue");
            Self::send(conn, peer::out_of_part_reqs()).await?;
            self.stop_slot();
            if let Some(file) = self.selected.clone() {
                self.ask_slot(conn, &file).await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(n: u8, port: u16) -> Peer {
        Peer {
            user: UserHash([n; 16]),
            nick: format!("p{n}"),
            ip: Ipv4Addr::new(10, 0, 0, n),
            port,
            crypt: crypt_flags::SUPPORTED,
            accepts_comments: true,
        }
    }

    fn file() -> ServedFile {
        ServedFile {
            hash: FileHash([9; 16]),
            name: "f".into(),
            path: "/x/f".into(),
            size: 10,
            mtime: 0,
            parts: Vec::new(),
        }
    }

    #[test]
    fn slots_then_queue_then_callback_in_order() {
        let up = Uploads::new(true, 2, 0);
        let f = file();
        let Ask::Granted(a) = up.request(peer(1, 4662), &f) else {
            panic!("first gets a slot")
        };
        let Ask::Granted(_b) = up.request(peer(2, 4662), &f) else {
            panic!("second gets a slot")
        };
        let Ask::Queued(1, rx3) = up.request(peer(3, 4662), &f) else {
            panic!("third waits first")
        };
        let Ask::Queued(2, _rx4) = up.request(peer(4, 0), &f) else {
            panic!("fourth waits second")
        };
        // Asking again keeps the place.
        drop(rx3);
        let Ask::Queued(1, rx3) = up.request(peer(3, 4662), &f) else {
            panic!("keeps its place")
        };

        // A slot frees: the live connection of #3 gets it.
        assert!(up.release(a.id).is_empty());
        let mut rx3 = rx3;
        assert!(rx3.try_recv().is_ok());
        assert_eq!(up.view(0).queue.len(), 1);

        // #4 is LowID and hung up: no callback, it waits for its next ask.
        let v = up.view(0);
        let id = v.active[0].id;
        drop(_rx4);
        assert!(up.release(id).is_empty());
        let Ask::Granted(_) = up.request(peer(4, 0), &f) else {
            panic!("a LowID waiter gets a free slot when it asks again")
        };
    }

    #[test]
    fn a_second_file_from_the_same_client_waits_without_cancelling_the_first() {
        let up = Uploads::new(true, 3, 0);
        let f = file();
        let Ask::Granted(first) = up.request(peer(1, 4662), &f) else {
            panic!()
        };
        // Same client, another connection: queued, the first slot untouched.
        let Ask::Queued(1, rx) = up.request(peer(1, 4662), &f) else {
            panic!("waits for its turn")
        };
        assert!(!first.cancel.is_cancelled());
        assert_eq!(up.view(0).active.len(), 1);
        // When the first ends, the second gets it (its connection is still open).
        assert!(up.release(first.id).is_empty());
        let mut rx = rx;
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn hung_up_highid_waiter_is_called_back() {
        let up = Uploads::new(true, 1, 0);
        let f = file();
        let Ask::Granted(a) = up.request(peer(1, 4662), &f) else {
            panic!()
        };
        let Ask::Queued(1, rx) = up.request(peer(2, 4662), &f) else {
            panic!()
        };
        drop(rx);
        let cbs = up.release(a.id);
        assert_eq!(cbs.len(), 1);
        assert_eq!(cbs[0].peer.ip, Ipv4Addr::new(10, 0, 0, 2));
        assert_eq!(up.view(0).active[0].state, UploadState::Connecting);
    }

    #[test]
    fn one_slot_per_ip_and_no_identity_theft() {
        let up = Uploads::new(true, 3, 0);
        let f = file();
        let Ask::Granted(_) = up.request(peer(1, 4662), &f) else {
            panic!()
        };
        // Same IP, another user hash: waits, even with free slots.
        let mut other = peer(2, 4662);
        other.ip = Ipv4Addr::new(10, 0, 0, 1);
        assert!(matches!(up.request(other, &f), Ask::Queued(..)));
        // Same user hash from another IP: refused.
        let mut thief = peer(1, 4662);
        thief.ip = Ipv4Addr::new(10, 9, 9, 9);
        assert!(matches!(up.request(thief, &f), Ask::Refused));
        // Sharing off: refused, and the queue is gone.
        up.set_enabled(false);
        assert!(matches!(up.request(peer(5, 4662), &f), Ask::Refused));
        assert!(up.view(0).active.is_empty());
    }

    #[tokio::test]
    async fn throttle_limits_the_rate() {
        let t = Throttle::new(100); // 100 KiB/s
        let start = Instant::now();
        // It starts empty: 150 KiB need about 1.5 s.
        for _ in 0..15 {
            t.take(10_240).await;
        }
        let took = start.elapsed();
        assert!(took >= Duration::from_millis(1300), "{took:?}");
        assert!(took < Duration::from_secs(3), "{took:?}");
        t.set_kbps(0);
        let start = Instant::now();
        for _ in 0..1000 {
            t.take(10_240).await;
        }
        assert!(start.elapsed() < Duration::from_millis(100));
    }
}

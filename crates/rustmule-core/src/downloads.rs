//! Running downloads: part files, sources and the scheduler that decides
//! whom to connect to.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ed2k_proto::hash::PART_SIZE;
use ed2k_proto::peer::{crypt_flags, hashset_len};
use ed2k_proto::server::{ClientToServer, Source as ServerSource};
use ed2k_proto::{ClientId, FileHash, UserHash};
use md4_root::root_hash;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::config::ObfuscationMode;
use crate::engine::Engine;
use crate::model::DownloadInfo;
use crate::netguard::BAN_CORRUPT;
use crate::partmap::{PartMap, SavedProgress, SessionId};
use crate::peer_session;
use crate::storage::Storage;

/// Retry delay after an eD2k queue answer (eMule bans clients that ask more
/// often than about every 30 minutes).
const REASK_QUEUED: Duration = Duration::from_secs(29 * 60);
const REASK_NOTHING_NEEDED: Duration = Duration::from_secs(30 * 60);
const RETRY_BASE: Duration = Duration::from_secs(120);
const RETRY_MAX: Duration = Duration::from_secs(60 * 60);
const MAX_FAILURES: u32 = 5;
const CALLBACK_WAIT: Duration = Duration::from_secs(45);
const MAX_CALLBACKS_PER_TICK: usize = 3;
/// Sources kept per file.
pub(crate) const MAX_SOURCES_PER_FILE: usize = 300;
const SPEED_WINDOW: Duration = Duration::from_secs(10);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How to reach a source.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum SourceKey {
    /// Reachable directly.
    High(SocketAddrV4),
    /// Firewalled: only reachable through a callback from its server.
    Low {
        id: u32,
        port: u16,
        server: SocketAddrV4,
    },
}

/// What we know about the parts a source has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum PeerParts {
    #[default]
    Unknown,
    Complete,
    Some(Vec<bool>),
}

impl PeerParts {
    pub(crate) fn as_option(&self) -> Option<&[bool]> {
        match self {
            Self::Some(v) => Some(v),
            Self::Unknown | Self::Complete => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceState {
    Idle,
    Active(SessionId),
    Queued,
    AwaitingCallback(Instant),
    Dead,
}

#[derive(Clone, Debug)]
pub(crate) struct SourceEntry {
    pub user_hash: Option<UserHash>,
    pub crypt: u8,
    pub state: SourceState,
    pub failures: u32,
    pub next_attempt: Instant,
    pub parts: PeerParts,
    pub rank: Option<u32>,
}

/// How a session ended.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// Nothing more to get from this peer right now.
    Done,
    /// Waiting in the peer's queue.
    Queued(Option<u32>),
    /// The peer has nothing we need.
    NothingNeeded,
    /// The peer does not have the file.
    NoFile,
    /// Network or handshake trouble.
    Failed(String),
    /// The peer broke the protocol.
    Violation(String),
}

#[derive(Default)]
struct Speed {
    samples: VecDeque<(Instant, u64)>,
}

impl Speed {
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

#[derive(Serialize, Deserialize, Default)]
struct PartMeta {
    progress: SavedProgress,
    hashset: Option<Vec<FileHash>>,
}

/// One download being worked on.
pub(crate) struct Active {
    pub hash: FileHash,
    pub name: String,
    pub size: u64,
    pub file: Mutex<std::fs::File>,
    pub map: Mutex<PartMap>,
    hashset: Mutex<Option<Vec<FileHash>>>,
    pub sources: Mutex<HashMap<SourceKey, SourceEntry>>,
    pub cancel: CancellationToken,
    speed: Mutex<Speed>,
    dirty: AtomicBool,
    finishing: AtomicBool,
    error: Mutex<Option<String>>,
}

/// Live figures for one download.
#[derive(Debug, Default, Clone)]
pub(crate) struct Live {
    pub transferred: u64,
    pub speed: u64,
    pub sources: u32,
    pub queued: u32,
    pub active: u32,
    pub parts: String,
    pub part_fill: Vec<u8>,
    pub error: Option<String>,
}

mod md4_root {
    use ed2k_proto::FileHash;
    use md4::{Digest, Md4};

    /// Plain MD4 of a buffer.
    pub(crate) fn md4(data: &[u8]) -> FileHash {
        FileHash(Md4::digest(data).into())
    }

    /// eD2k root hash of a hashset.
    pub(crate) fn root_hash(parts: &[FileHash]) -> FileHash {
        let mut h = Md4::new();
        for p in parts {
            h.update(p.0);
        }
        FileHash(h.finalize().into())
    }
}

impl Active {
    pub(crate) fn needs_hashset(&self) -> bool {
        self.size >= PART_SIZE && lock(&self.hashset).is_none()
    }

    fn expected_part_hash(&self, part: usize) -> Option<FileHash> {
        if self.size < PART_SIZE {
            return (part == 0).then_some(self.hash);
        }
        lock(&self.hashset)
            .as_ref()
            .and_then(|h| h.get(part).copied())
    }

    /// Checks and stores a hashset received from a peer.
    ///
    /// # Errors
    ///
    /// Returns a description when it does not belong to this file.
    pub(crate) fn set_hashset(
        self: &Arc<Self>,
        engine: &Engine,
        parts: Vec<FileHash>,
    ) -> Result<(), String> {
        if parts.len() as u64 != hashset_len(self.size) {
            return Err("hashset has the wrong number of parts".into());
        }
        if root_hash(&parts) != self.hash {
            return Err("hashset does not match the file hash".into());
        }
        *lock(&self.hashset) = Some(parts);
        self.dirty.store(true, Ordering::Release);
        let ready = lock(&self.map).unverified_ready_parts();
        for p in ready {
            self.verify_part(engine, p);
        }
        Ok(())
    }

    pub(crate) fn add_bytes(&self, n: u64) {
        lock(&self.speed).add(n);
        self.dirty.store(true, Ordering::Release);
    }

    pub(crate) fn set_error(&self, e: impl Into<String>) {
        *lock(&self.error) = Some(e.into());
    }

    /// Hashes a finished part in the background and acts on the result.
    pub(crate) fn verify_part(self: &Arc<Self>, engine: &Engine, part: usize) {
        let Some(expected) = self.expected_part_hash(part) else {
            // No hashset yet; checked again when it arrives.
            return;
        };
        let Some((start, end)) = lock(&self.map).part_range(part) else {
            return;
        };
        let this = Arc::clone(self);
        let engine = engine.clone();
        tokio::task::spawn_blocking(move || {
            let len = usize::try_from(end - start).unwrap_or(0);
            let data = {
                let mut f = lock(&this.file);
                Storage::read_at(&mut f, start, len)
            };
            let ok = match data {
                // A part hash is the plain MD4 of the part (not the whole-file
                // rule, which appends an empty hash at exact part sizes).
                Ok(d) => md4_root::md4(&d) == expected,
                Err(e) => {
                    this.set_error(format!("cannot read part file: {e}"));
                    return;
                }
            };
            let (bad, complete) = {
                let mut m = lock(&this.map);
                let bad = m.verified(part, ok);
                (bad, m.is_complete())
            };
            this.dirty.store(true, Ordering::Release);
            if ok {
                tracing::debug!(file = %this.hash, part, "part verified");
            } else {
                engine.on_corrupt_part(&this.name, part, &bad);
            }
            if complete {
                this.finish(&engine);
            }
        });
    }

    fn finish(self: &Arc<Self>, engine: &Engine) {
        if self.finishing.swap(true, Ordering::AcqRel) {
            return;
        }
        self.cancel.cancel();
        engine.on_download_finished(self.hash);
    }

    fn meta(&self) -> PartMeta {
        PartMeta {
            progress: lock(&self.map).saved(),
            hashset: lock(&self.hashset).clone(),
        }
    }

    fn live(&self) -> Live {
        let sources = lock(&self.sources);
        let map = lock(&self.map);
        let count = |f: fn(&SourceState) -> bool| {
            u32::try_from(sources.values().filter(|s| f(&s.state)).count()).unwrap_or(u32::MAX)
        };
        Live {
            transferred: map.completed_bytes(),
            speed: lock(&self.speed).rate(),
            sources: count(|s| !matches!(s, SourceState::Dead)),
            queued: count(|s| matches!(s, SourceState::Queued)),
            active: count(|s| matches!(s, SourceState::Active(_))),
            parts: map.part_status(),
            part_fill: map.part_fill(),
            error: lock(&self.error).clone(),
        }
    }
}

/// All running downloads.
pub(crate) struct DownloadManager {
    active: Mutex<HashMap<FileHash, Arc<Active>>>,
    permits: Arc<Semaphore>,
    max_connections: AtomicUsize,
    /// Permits still to remove after lowering the limit while busy.
    permit_debt: AtomicUsize,
    next_session: AtomicU64,
    per_file: AtomicUsize,
    pub(crate) storage: Storage,
}

impl DownloadManager {
    pub(crate) fn new(storage: Storage, max_connections: usize, per_file: usize) -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
            permits: Arc::new(Semaphore::new(max_connections)),
            max_connections: AtomicUsize::new(max_connections),
            permit_debt: AtomicUsize::new(0),
            next_session: AtomicU64::new(1),
            per_file: AtomicUsize::new(per_file),
            storage,
        }
    }

    pub(crate) fn set_per_file(&self, n: usize) {
        self.per_file.store(n, Ordering::Release);
    }

    /// Changes the outgoing connection limit. Lowering it while sessions run
    /// takes effect as they finish.
    pub(crate) fn set_max_connections(&self, n: usize) {
        let old = self.max_connections.swap(n, Ordering::AcqRel);
        if n > old {
            let mut add = n - old;
            // Cancel pending debt first.
            let debt = self.permit_debt.load(Ordering::Acquire);
            let paid = debt.min(add);
            self.permit_debt.fetch_sub(paid, Ordering::AcqRel);
            add -= paid;
            self.permits.add_permits(add);
        } else {
            self.permit_debt.fetch_add(old - n, Ordering::AcqRel);
            self.pay_permit_debt();
        }
    }

    fn pay_permit_debt(&self) {
        let debt = self.permit_debt.load(Ordering::Acquire);
        if debt > 0 {
            let forgotten = self.permits.forget_permits(debt);
            self.permit_debt.fetch_sub(forgotten, Ordering::AcqRel);
        }
    }

    pub(crate) fn session_id(&self) -> SessionId {
        self.next_session.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn get(&self, hash: &FileHash) -> Option<Arc<Active>> {
        lock(&self.active).get(hash).cloned()
    }

    /// Starts (or resumes) work on a download.
    pub(crate) fn activate(&self, engine: &Engine, info: &DownloadInfo) -> io::Result<()> {
        if lock(&self.active).contains_key(&info.hash) {
            return Ok(());
        }
        let file = self.storage.open_part(&info.hash, info.size)?;
        let meta: PartMeta = self.storage.load_meta(&info.hash).unwrap_or_default();
        let hashset = meta
            .hashset
            .filter(|h| h.len() as u64 == hashset_len(info.size) && root_hash(h) == info.hash);
        let active = Arc::new(Active {
            hash: info.hash,
            name: info.name.clone(),
            size: info.size,
            file: Mutex::new(file),
            map: Mutex::new(PartMap::from_saved(info.size, &meta.progress)),
            hashset: Mutex::new(hashset),
            sources: Mutex::new(HashMap::new()),
            cancel: CancellationToken::new(),
            speed: Mutex::new(Speed::default()),
            dirty: AtomicBool::new(false),
            finishing: AtomicBool::new(false),
            error: Mutex::new(None),
        });
        lock(&self.active).insert(info.hash, Arc::clone(&active));
        // Parts completed before a restart but not yet checked.
        let ready = lock(&active.map).unverified_ready_parts();
        for p in ready {
            active.verify_part(engine, p);
        }
        if lock(&active.map).is_complete() {
            active.finish(engine);
        }
        Ok(())
    }

    /// Stops work on a download, keeping its data.
    pub(crate) fn deactivate(&self, hash: &FileHash) -> Option<Arc<Active>> {
        let a = lock(&self.active).remove(hash)?;
        a.cancel.cancel();
        if let Err(e) = self.storage.save_meta(hash, &a.meta()) {
            tracing::warn!(error = %e, "cannot save download progress");
        }
        Some(a)
    }

    /// Stops work and deletes the partial data.
    pub(crate) fn remove(&self, hash: &FileHash) {
        if let Some(a) = lock(&self.active).remove(hash) {
            a.cancel.cancel();
        }
        self.storage.remove_part(hash);
    }

    /// Finishes a download: moves it into incoming. Returns the final name.
    pub(crate) fn finalize(&self, hash: &FileHash) -> io::Result<String> {
        let a = lock(&self.active)
            .remove(hash)
            .ok_or_else(|| io::Error::other("download not active"))?;
        a.cancel.cancel();
        lock(&a.file).sync_all()?;
        self.storage.finalize(hash, &a.name)
    }

    pub(crate) fn live(&self, hash: &FileHash) -> Option<Live> {
        self.get(hash).map(|a| a.live())
    }

    /// Adds sources from a server answer. Returns `(added, skipped_without_obfuscation)`.
    pub(crate) fn add_sources(
        &self,
        engine: &Engine,
        hash: &FileHash,
        sources: Vec<ServerSource>,
        server: SocketAddrV4,
    ) -> (usize, usize) {
        let Some(active) = self.get(hash) else {
            return (0, 0);
        };
        let mode = engine.config().obfuscation;
        let own = engine.public_addr();
        let mut added = 0;
        let mut skipped = 0;
        let mut map = lock(&active.sources);
        for s in sources {
            if map.len() >= MAX_SOURCES_PER_FILE {
                break;
            }
            let can_obfuscate = s.user_hash.is_some() && s.crypt & crypt_flags::SUPPORTED != 0;
            if mode == ObfuscationMode::Required && !can_obfuscate {
                skipped += 1;
                continue;
            }
            let key = if s.client_id.is_low_id() {
                SourceKey::Low {
                    id: s.client_id.0,
                    port: s.port,
                    server,
                }
            } else {
                let Some(ip) = s.client_id.ip() else { continue };
                let addr = SocketAddrV4::new(ip, s.port);
                if Some(addr) == own || engine.guard().check_outgoing_peer(addr).is_err() {
                    continue;
                }
                SourceKey::High(addr)
            };
            map.entry(key).or_insert_with(|| {
                added += 1;
                SourceEntry {
                    user_hash: s.user_hash,
                    crypt: s.crypt,
                    state: SourceState::Idle,
                    failures: 0,
                    next_attempt: Instant::now(),
                    parts: PeerParts::Unknown,
                    rank: None,
                }
            });
        }
        (added, skipped)
    }

    /// Finds a download whose source has this user hash, for a connection
    /// the source opened to us (queue slot or callback).
    pub(crate) fn claim_incoming(
        &self,
        user_hash: &UserHash,
    ) -> Option<(Arc<Active>, SourceKey, SessionId)> {
        let actives: Vec<Arc<Active>> = lock(&self.active).values().cloned().collect();
        for a in actives {
            let mut sources = lock(&a.sources);
            let found = sources.iter_mut().find(|(_, s)| {
                s.user_hash.as_ref() == Some(user_hash)
                    && matches!(
                        s.state,
                        SourceState::Queued | SourceState::AwaitingCallback(_) | SourceState::Idle
                    )
            });
            if let Some((key, entry)) = found {
                let id = self.session_id();
                entry.state = SourceState::Active(id);
                let key = *key;
                drop(sources);
                return Some((a, key, id));
            }
        }
        None
    }

    /// Updates a source after its session ended.
    pub(crate) fn session_ended(
        &self,
        engine: &Engine,
        active: &Active,
        key: SourceKey,
        session: SessionId,
        ip: Ipv4Addr,
        outcome: Outcome,
    ) {
        lock(&active.map).release(session);
        let now = Instant::now();
        let mut sources = lock(&active.sources);
        let Some(src) = sources.get_mut(&key) else {
            return;
        };
        if src.state != SourceState::Active(session) {
            return;
        }
        match outcome {
            Outcome::Done => {
                src.state = SourceState::Idle;
                src.failures = 0;
                src.next_attempt = now + REASK_NOTHING_NEEDED;
            }
            Outcome::Queued(rank) => {
                src.state = SourceState::Queued;
                src.failures = 0;
                src.rank = rank;
                src.next_attempt = now + REASK_QUEUED;
            }
            Outcome::NothingNeeded => {
                src.state = SourceState::Idle;
                src.failures = 0;
                src.next_attempt = now + REASK_NOTHING_NEEDED;
            }
            Outcome::NoFile => src.state = SourceState::Dead,
            Outcome::Failed(reason) => {
                tracing::debug!(%ip, reason, "source failed");
                src.failures += 1;
                if src.failures >= MAX_FAILURES {
                    src.state = SourceState::Dead;
                } else {
                    src.state = SourceState::Idle;
                    let backoff = RETRY_BASE
                        .saturating_mul(1 << (src.failures - 1))
                        .min(RETRY_MAX);
                    src.next_attempt = now + backoff;
                }
            }
            Outcome::Violation(reason) => {
                tracing::info!(%ip, reason, "protocol violation");
                src.state = SourceState::Dead;
                drop(sources);
                engine.guard().strike(ip, &reason);
            }
        }
    }

    /// One scheduling round: start sessions, request callbacks, expire waits.
    pub(crate) fn schedule(&self, engine: &Engine) {
        let now = Instant::now();
        let (our_id, server) = engine.current_client_id_and_server();
        let can_callback = engine.is_logged_in() && !our_id.is_low_id() && our_id.0 != 0;
        let mut callbacks = 0;
        self.pay_permit_debt();
        let per_file = self.per_file.load(Ordering::Acquire);
        let actives: Vec<Arc<Active>> = lock(&self.active).values().cloned().collect();

        for a in actives {
            if a.finishing.load(Ordering::Acquire) || a.cancel.is_cancelled() {
                continue;
            }
            let mut to_spawn = Vec::new();
            {
                let mut sources = lock(&a.sources);
                for s in sources.values_mut() {
                    if let SourceState::AwaitingCallback(until) = s.state
                        && until <= now
                    {
                        s.state = SourceState::Idle;
                        s.failures += 1;
                        s.next_attempt = now + RETRY_BASE;
                    }
                }
                let busy = sources
                    .values()
                    .filter(|s| {
                        matches!(
                            s.state,
                            SourceState::Active(_) | SourceState::AwaitingCallback(_)
                        )
                    })
                    .count();
                let mut free = per_file.saturating_sub(busy);
                if free == 0 {
                    continue;
                }
                let mut candidates: Vec<SourceKey> = sources
                    .iter()
                    .filter(|(_, s)| {
                        matches!(s.state, SourceState::Idle | SourceState::Queued)
                            && s.next_attempt <= now
                    })
                    .map(|(k, _)| *k)
                    .collect();
                candidates.sort_by_key(|k| {
                    let s = &sources[k];
                    (s.state != SourceState::Queued, s.failures)
                });
                for key in candidates {
                    if free == 0 {
                        break;
                    }
                    match key {
                        SourceKey::High(_) => {
                            let Ok(permit) = Arc::clone(&self.permits).try_acquire_owned() else {
                                break;
                            };
                            let id = self.session_id();
                            let Some(s) = sources.get_mut(&key) else {
                                continue;
                            };
                            s.state = SourceState::Active(id);
                            to_spawn.push((key, s.user_hash, s.crypt, id, permit));
                            free -= 1;
                        }
                        SourceKey::Low {
                            id,
                            server: src_server,
                            ..
                        } => {
                            let Some(s) = sources.get_mut(&key) else {
                                continue;
                            };
                            if can_callback
                                && src_server == server
                                && callbacks < MAX_CALLBACKS_PER_TICK
                            {
                                if engine
                                    .send_to_server(ClientToServer::CallbackRequest(ClientId(id)))
                                    .is_ok()
                                {
                                    s.state = SourceState::AwaitingCallback(now + CALLBACK_WAIT);
                                    callbacks += 1;
                                    free -= 1;
                                }
                            } else {
                                // Cannot reach it right now (we are LowID or on another server).
                                s.next_attempt = now + REASK_NOTHING_NEEDED;
                            }
                        }
                    }
                }
            }
            for (key, user_hash, crypt, id, permit) in to_spawn {
                let SourceKey::High(addr) = key else { continue };
                tokio::spawn(peer_session::outgoing(
                    engine.clone(),
                    Arc::clone(&a),
                    key,
                    addr,
                    user_hash,
                    crypt,
                    id,
                    permit,
                ));
            }
        }
    }

    /// Saves progress of downloads that changed.
    pub(crate) fn save_dirty(&self) {
        let actives: Vec<Arc<Active>> = lock(&self.active).values().cloned().collect();
        for a in actives {
            if a.dirty.swap(false, Ordering::AcqRel)
                && let Err(e) = self.storage.save_meta(&a.hash, &a.meta())
            {
                tracing::warn!(error = %e, file = %a.hash, "cannot save download progress");
            }
        }
    }

    /// Saves everything (shutdown).
    pub(crate) fn save_all(&self) {
        let actives: Vec<Arc<Active>> = lock(&self.active).values().cloned().collect();
        for a in actives {
            let _ = self.storage.save_meta(&a.hash, &a.meta());
        }
    }

    pub(crate) fn corrupt_contributors(engine: &Engine, bad: &[Ipv4Addr]) {
        // A part with a single contributor that fails its check was sent
        // corrupt on purpose or by a broken client: ban straight away.
        // With several contributors we cannot tell who lied, so each gets a
        // strike.
        engine
            .guard()
            .stats
            .corrupt_parts
            .fetch_add(1, Ordering::Relaxed);
        if let [only] = bad {
            engine.guard().ban(*only, BAN_CORRUPT, "sent corrupt data");
        } else {
            for ip in bad {
                engine.guard().strike(*ip, "contributed to a corrupt part");
            }
        }
    }
}

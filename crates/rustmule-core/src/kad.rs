//! Kad client: joins the network, finds keywords and sources, and publishes
//! what we share.
//!
//! Client-only by design: rustmule never introduces itself with a hello, so
//! no node adds it to its routing table, routes searches through it or
//! stores anything on it. It asks, and while sharing is on and our TCP port
//! is reachable it stores on the closest nodes that it has each shared file
//! (as a source) and under which keywords it can be found, like eMule. Our
//! ratings and comments of shared files are published as notes, and other
//! people's notes are searched for downloads and on request.
//!
//! Privacy and safety rules, enforced here:
//! - Only nodes that support obfuscation (Kad version 6+) are used, and
//!   every datagram goes out obfuscated. Unobfuscated datagrams are dropped.
//! - Only replies to something we asked are accepted: the sender must echo
//!   our verify key for its IP and match a pending request (address and
//!   opcode). Unsolicited packets, pings included, are ignored.
//! - Contacts and sources pass the network guard (public unicast, IP filter,
//!   bans) and every list has a cap.
//! - The node ID is random per run when user-hash rotation is on.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ed2k_proto::kad::{self, KadContact, KadId, KadKey, KadMessage, KadSource, op, req_kind};
use ed2k_proto::server::{SearchQuery, SearchResult};
use ed2k_proto::types::FileHash;
use tokio::net::UdpSocket;

use crate::engine::Engine;
use crate::model::{KadState, KadStatus};

/// Most contacts kept in the routing table.
const MAX_CONTACTS: usize = 2_000;
/// Requests in flight per lookup.
const ALPHA: usize = 3;
/// How often lookups advance.
const TICK: Duration = Duration::from_millis(500);
/// A request with no answer by then counts as a failure.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Keyword and source lookups end after this.
const VALUE_LOOKUP_LIFETIME: Duration = Duration::from_secs(40);
/// Node lookups (filling the routing table) end after this.
const NODE_LOOKUP_LIFETIME: Duration = Duration::from_secs(25);
/// Results kept per lookup.
const MAX_RESULTS: usize = 300;
/// Nodes asked for values per lookup.
const MAX_VALUE_REQUESTS: usize = 12;
/// Candidates kept per lookup.
const MAX_CANDIDATES: usize = 200;
/// Nodes asked to bootstrap us at once.
const BOOTSTRAP_BATCH: usize = 20;
/// Time between bootstrap rounds while not connected.
const BOOTSTRAP_EVERY: Duration = Duration::from_secs(30);
/// Time between routing-table refreshes once connected.
const REFRESH_EVERY: Duration = Duration::from_secs(10 * 60);
/// Time between source searches for each download.
const SOURCES_EVERY: Duration = Duration::from_secs(20 * 60);
/// Source lookups running at once.
const MAX_SOURCE_LOOKUPS: usize = 5;
/// A contact that answered within this window counts as responsive.
const RESPONSIVE_WINDOW: Duration = Duration::from_secs(30 * 60);
/// Responsive contacts needed to call ourselves connected.
const CONNECTED_MIN: usize = 5;
/// Datagrams sent per tick at most.
const MAX_SENDS_PER_TICK: usize = 30;
/// Sources are published again after this (eMule: 5 h).
const REPUBLISH_SOURCES: Duration = Duration::from_secs(5 * 60 * 60);
/// Keywords are published again after this (eMule: 24 h).
const REPUBLISH_KEYWORDS: Duration = Duration::from_secs(24 * 60 * 60);
/// Publishing lookups running at once.
const MAX_PUBLISH_LOOKUPS: usize = 2;
/// A publish lookup ends after this…
const PUBLISH_LOOKUP_LIFETIME: Duration = Duration::from_secs(60);
/// …or once this many nodes stored it (eMule's `SEARCHSTORE*_TOTAL`).
const PUBLISH_NODES: usize = 10;
/// Files published under one keyword (eMule's limit).
const MAX_FILES_PER_KEYWORD: usize = 150;
/// Notes are published again after this (eMule: 24 h).
const REPUBLISH_NOTES: Duration = Duration::from_secs(24 * 60 * 60);
/// Notes searches running at once.
const MAX_NOTE_LOOKUPS: usize = 3;
/// The same file's notes are not searched again before this.
const NOTES_EVERY: Duration = Duration::from_secs(10 * 60);
/// Name of our saved contacts, in the data folder.
pub(crate) const NODES_FILE: &str = "nodes.dat";
/// Contacts written to it.
const SAVED_CONTACTS: usize = 500;

struct Entry {
    contact: KadContact,
    seen: Option<Instant>,
    failures: u8,
    bootstrap_sent: bool,
}

enum Purpose {
    /// Fill the routing table around a target.
    Node,
    /// Keyword search for search `search`.
    Keyword { search: u32, packet: Vec<u8> },
    /// Sources for a download.
    Source { hash: FileHash, packet: Vec<u8> },
    /// Store our source or keyword entries on the closest nodes.
    Publish {
        what: Published,
        packets: Vec<Vec<u8>>,
    },
    /// Other people's ratings and comments of a file.
    Notes { hash: FileHash, packet: Vec<u8> },
}

/// What a publish lookup stores.
#[derive(Clone, PartialEq, Eq)]
enum Published {
    Source(FileHash),
    Keyword(String),
    Notes(FileHash),
}

/// What we may publish, from the engine, while sharing is on. `files` (as
/// sources and keywords) is empty unless our TCP port is reachable; notes
/// do not need that.
pub(crate) struct Publishing {
    pub(crate) files: Vec<kad::PublishedFile>,
    /// Shared files we rated or commented: the file, rating and comment.
    pub(crate) notes: Vec<(kad::PublishedFile, u8, String)>,
    pub(crate) user_hash: [u8; 16],
    pub(crate) tcp_port: u16,
    pub(crate) crypt: u8,
}

struct Lookup {
    purpose: Purpose,
    target: KadId,
    started: Instant,
    candidates: BTreeMap<u128, KadContact>,
    asked: HashSet<KadId>,
    responded: Vec<KadContact>,
    value_asked: HashSet<KadId>,
    answers: HashSet<KadId>,
}

impl Lookup {
    fn new(purpose: Purpose, target: KadId, seeds: Vec<KadContact>) -> Self {
        let candidates = seeds
            .into_iter()
            .map(|c| (c.id.distance(target), c))
            .collect();
        Self {
            purpose,
            target,
            started: Instant::now(),
            candidates,
            asked: HashSet::new(),
            responded: Vec::new(),
            value_asked: HashSet::new(),
            answers: HashSet::new(),
        }
    }

    fn lifetime(&self) -> Duration {
        match self.purpose {
            Purpose::Node => NODE_LOOKUP_LIFETIME,
            Purpose::Publish { .. } => PUBLISH_LOOKUP_LIFETIME,
            _ => VALUE_LOOKUP_LIFETIME,
        }
    }

    fn finished(&self) -> bool {
        let enough = match self.purpose {
            Purpose::Publish { .. } => PUBLISH_NODES,
            _ => MAX_RESULTS,
        };
        self.started.elapsed() > self.lifetime() || self.answers.len() >= enough
    }

    fn in_flight(&self) -> usize {
        self.asked.len().saturating_sub(self.responded.len())
    }
}

/// A request waiting for its answer.
struct Pending {
    addr: SocketAddrV4,
    /// Opcode of the answer we expect.
    answer: u8,
    contact: KadId,
    target: Option<KadId>,
    at: Instant,
    /// Search replies may come in several datagrams.
    multi: bool,
}

/// Something to hand to the engine once the lock is released.
pub(crate) enum Delivery {
    Keyword(u32, Vec<SearchResult>),
    KeywordDone(u32),
    Sources(FileHash, Vec<KadSource>),
    /// A publish lookup ended: what, and on how many nodes it was stored.
    Published(String, usize),
    /// Notes found for a file.
    Notes(FileHash, Vec<kad::KadNote>),
}

#[derive(Default)]
struct State {
    enabled: bool,
    contacts: HashMap<KadId, Entry>,
    lookups: Vec<Lookup>,
    pending: Vec<Pending>,
    /// Verify keys nodes gave us for our IP, by their IP.
    their_keys: HashMap<Ipv4Addr, u32>,
    last_bootstrap: Option<Instant>,
    last_refresh: Option<Instant>,
    source_rounds: HashMap<FileHash, Instant>,
    sources_published: HashMap<FileHash, Instant>,
    keywords_published: HashMap<String, Instant>,
    notes_published: HashMap<FileHash, Instant>,
    note_rounds: HashMap<FileHash, Instant>,
    outbox: Vec<(SocketAddrV4, Vec<u8>)>,
    deliveries: Vec<Delivery>,
    dirty: bool,
    last_status: Option<(KadState, usize, usize)>,
}

/// The Kad client.
pub(crate) struct Kad {
    id: KadId,
    secret: u32,
    state: Mutex<State>,
}

impl Kad {
    pub(crate) fn new(id: KadId, enabled: bool, contacts: Vec<KadContact>) -> Self {
        let kad = Self {
            id,
            secret: rand::random::<u32>() | 1,
            state: Mutex::new(State {
                enabled,
                ..State::default()
            }),
        };
        kad.add_contacts(contacts);
        kad
    }

    fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds contacts (already checked by the caller). Returns how many were new.
    pub(crate) fn add_contacts(&self, contacts: Vec<KadContact>) -> usize {
        let mut st = self.st();
        let mut added = 0;
        for c in contacts {
            if c.id == self.id || !c.supports_obfuscation() || c.udp_port == 0 {
                continue;
            }
            if st.contacts.len() >= MAX_CONTACTS && !st.contacts.contains_key(&c.id) {
                break;
            }
            st.contacts.entry(c.id).or_insert_with(|| {
                added += 1;
                Entry {
                    contact: c,
                    seen: None,
                    failures: 0,
                    bootstrap_sent: false,
                }
            });
        }
        if added > 0 {
            st.dirty = true;
            // Try the new nodes now rather than at the next round.
            st.last_bootstrap = None;
        }
        added
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        let mut st = self.st();
        st.enabled = enabled;
        if !enabled {
            st.lookups.clear();
            st.pending.clear();
        }
    }

    fn responsive(st: &State) -> usize {
        st.contacts
            .values()
            .filter(|e| e.seen.is_some_and(|t| t.elapsed() < RESPONSIVE_WINDOW))
            .count()
    }

    fn state_of(st: &State) -> KadState {
        if !st.enabled {
            KadState::Disabled
        } else if st.contacts.is_empty() {
            KadState::NoNodes
        } else if Self::responsive(st) >= CONNECTED_MIN {
            KadState::Connected
        } else {
            KadState::Connecting
        }
    }

    pub(crate) fn status(&self) -> KadStatus {
        let st = self.st();
        KadStatus {
            state: Self::state_of(&st),
            contacts: st.contacts.len(),
            responsive: Self::responsive(&st),
            lookups: st.lookups.len(),
        }
    }

    pub(crate) fn is_connected(&self) -> bool {
        Self::state_of(&self.st()) == KadState::Connected
    }

    /// Starts a keyword search. False when not connected or no keyword.
    pub(crate) fn search_keyword(&self, search: u32, query: &SearchQuery) -> bool {
        let Some((target, packet)) = kad::search_key_req(query) else {
            return false;
        };
        let mut st = self.st();
        if Self::state_of(&st) != KadState::Connected {
            return false;
        }
        let seeds = Self::closest(&st, target, 50);
        st.lookups.push(Lookup::new(
            Purpose::Keyword { search, packet },
            target,
            seeds,
        ));
        true
    }

    /// Starts a source search for a download, unless one ran recently.
    pub(crate) fn search_sources(&self, hash: FileHash, size: u64, force: bool) -> bool {
        let mut st = self.st();
        if Self::state_of(&st) != KadState::Connected {
            return false;
        }
        let running = st
            .lookups
            .iter()
            .filter(|l| matches!(l.purpose, Purpose::Source { .. }))
            .count();
        let recent = st
            .source_rounds
            .get(&hash)
            .is_some_and(|t| t.elapsed() < SOURCES_EVERY);
        let busy = st
            .lookups
            .iter()
            .any(|l| matches!(&l.purpose, Purpose::Source { hash: h, .. } if *h == hash));
        if busy || running >= MAX_SOURCE_LOOKUPS || (recent && !force) {
            return false;
        }
        let (target, packet) = kad::search_source_req(hash, size);
        let seeds = Self::closest(&st, target, 50);
        st.source_rounds.insert(hash, Instant::now());
        st.lookups
            .push(Lookup::new(Purpose::Source { hash, packet }, target, seeds));
        true
    }

    /// Starts a search for other people's notes of a file, unless one ran
    /// recently (or `force`, when the user asks). False when not connected
    /// or busy.
    pub(crate) fn search_notes(&self, hash: FileHash, size: u64, force: bool) -> bool {
        let mut st = self.st();
        if Self::state_of(&st) != KadState::Connected {
            return false;
        }
        let running = st
            .lookups
            .iter()
            .filter(|l| matches!(l.purpose, Purpose::Notes { .. }))
            .count();
        let busy = st
            .lookups
            .iter()
            .any(|l| matches!(&l.purpose, Purpose::Notes { hash: h, .. } if *h == hash));
        let recent = st
            .note_rounds
            .get(&hash)
            .is_some_and(|t| t.elapsed() < NOTES_EVERY);
        if busy || running >= MAX_NOTE_LOOKUPS || (recent && !force) {
            return false;
        }
        if st.note_rounds.len() > 10_000 {
            st.note_rounds.clear();
        }
        st.note_rounds.insert(hash, Instant::now());
        let (target, packet) = kad::search_notes_req(hash, size);
        let seeds = Self::closest(&st, target, 50);
        st.lookups
            .push(Lookup::new(Purpose::Notes { hash, packet }, target, seeds));
        true
    }

    /// A notes search for the file is running.
    pub(crate) fn searching_notes(&self, hash: &FileHash) -> bool {
        self.st()
            .lookups
            .iter()
            .any(|l| matches!(&l.purpose, Purpose::Notes { hash: h, .. } if h == hash))
    }

    /// Our note of the file changed: publish it again soon.
    pub(crate) fn note_changed(&self, hash: &FileHash) {
        self.st().notes_published.remove(hash);
    }

    /// Contacts to save: responsive ones first, closest to us within each group.
    pub(crate) fn contacts_to_save(&self) -> Vec<KadContact> {
        let st = self.st();
        let mut all: Vec<&Entry> = st.contacts.values().filter(|e| e.failures < 3).collect();
        all.sort_by_key(|e| (e.seen.is_none(), e.contact.id.distance(self.id)));
        all.into_iter()
            .take(SAVED_CONTACTS)
            .map(|e| e.contact)
            .collect()
    }

    fn closest(st: &State, target: KadId, n: usize) -> Vec<KadContact> {
        let mut v: Vec<&Entry> = st.contacts.values().filter(|e| e.failures < 3).collect();
        v.sort_by_key(|e| e.contact.id.distance(target));
        v.into_iter().take(n).map(|e| e.contact).collect()
    }

    fn send(&self, st: &mut State, to: &KadContact, datagram: &[u8]) {
        let receiver_key = st.their_keys.get(&to.ip).copied().unwrap_or(0);
        let ours = kad::verify_key(self.secret, to.ip);
        let wire = kad::encrypt(
            datagram,
            KadKey::NodeId(to.id),
            receiver_key,
            ours,
            rand::random(),
            rand::random(),
        );
        st.outbox
            .push((SocketAddrV4::new(to.ip, to.udp_port), wire));
    }

    fn track(st: &mut State, to: &KadContact, answer: u8, target: Option<KadId>, multi: bool) {
        st.pending.push(Pending {
            addr: SocketAddrV4::new(to.ip, to.udp_port),
            answer,
            contact: to.id,
            target,
            at: Instant::now(),
            multi,
        });
    }

    /// One step: time out requests, bootstrap, advance lookups. Returns the
    /// datagrams to send and the results for the engine.
    fn tick(
        &self,
        downloads: impl FnOnce() -> Vec<(FileHash, u64)>,
        publishing: impl FnOnce() -> Option<Publishing>,
    ) -> Tick {
        let mut st = self.st();
        let mut out = Tick::default();
        if !st.enabled {
            return out;
        }
        let now = Instant::now();

        // Expired requests: the contact did not answer.
        let mut failed = Vec::new();
        st.pending.retain(|p| {
            let alive = now.duration_since(p.at) < REQUEST_TIMEOUT;
            if !alive && !p.multi {
                failed.push(p.contact);
            }
            alive
        });
        for id in failed {
            let drop = match st.contacts.get_mut(&id) {
                Some(e) => {
                    e.failures = e.failures.saturating_add(1);
                    e.failures >= 3 && e.seen.is_none_or(|t| t.elapsed() > RESPONSIVE_WINDOW)
                }
                None => false,
            };
            if drop {
                st.contacts.remove(&id);
                st.dirty = true;
            }
        }

        let state = Self::state_of(&st);
        // Bootstrap: ask nodes we have not asked yet, closest to us first.
        if state == KadState::Connecting
            && st
                .last_bootstrap
                .is_none_or(|t| t.elapsed() > BOOTSTRAP_EVERY)
        {
            st.last_bootstrap = Some(now);
            let mut fresh: Vec<KadContact> = st
                .contacts
                .values()
                .filter(|e| !e.bootstrap_sent && e.failures < 3)
                .map(|e| e.contact)
                .collect();
            if fresh.is_empty() {
                // Everyone was asked once: start over.
                for e in st.contacts.values_mut() {
                    e.bootstrap_sent = false;
                }
                fresh = st.contacts.values().map(|e| e.contact).collect();
            }
            fresh.sort_by_key(|c| c.id.distance(self.id));
            for c in fresh.into_iter().take(BOOTSTRAP_BATCH) {
                if let Some(e) = st.contacts.get_mut(&c.id) {
                    e.bootstrap_sent = true;
                }
                self.send(&mut st, &c, &kad::bootstrap_req());
                Self::track(&mut st, &c, op::BOOTSTRAP_RES, None, false);
            }
            self.start_node_lookup(&mut st, self.id);
        }

        if state == KadState::Connected {
            if st.last_refresh.is_none_or(|t| t.elapsed() > REFRESH_EVERY) {
                st.last_refresh = Some(now);
                self.start_node_lookup(&mut st, self.id);
                self.start_node_lookup(&mut st, KadId(rand::random()));
            }
            // Periodic source searches for active downloads.
            drop(st);
            for (hash, size) in downloads() {
                self.search_sources(hash, size, false);
            }
            let publishing = publishing();
            st = self.st();
            if let Some(p) = publishing {
                self.schedule_publish(&mut st, &p);
            }
        }

        // Advance lookups.
        let mut lookups = std::mem::take(&mut st.lookups);
        lookups.retain(|l| {
            let done = l.finished();
            if done {
                match &l.purpose {
                    Purpose::Keyword { search, .. } => {
                        st.deliveries.push(Delivery::KeywordDone(*search));
                    }
                    Purpose::Publish { what, .. } => {
                        let what = match what {
                            Published::Source(h) => format!("source {h}"),
                            Published::Keyword(k) => format!("keyword «{k}»"),
                            Published::Notes(h) => format!("notes {h}"),
                        };
                        st.deliveries
                            .push(Delivery::Published(what, l.answers.len()));
                    }
                    _ => {}
                }
            }
            !done
        });
        for l in &mut lookups {
            if st.outbox.len() >= MAX_SENDS_PER_TICK {
                break;
            }
            // Ask the closest candidates not asked yet for closer contacts.
            let kind = match l.purpose {
                Purpose::Node => req_kind::FIND_NODE,
                Purpose::Publish { .. } => req_kind::STORE,
                _ => req_kind::FIND_VALUE,
            };
            let next: Vec<KadContact> = l
                .candidates
                .values()
                .filter(|c| !l.asked.contains(&c.id))
                .take(ALPHA.saturating_sub(l.in_flight()))
                .copied()
                .collect();
            for c in next {
                l.asked.insert(c.id);
                self.send(&mut st, &c, &kad::req(kind, l.target, c.id));
                Self::track(&mut st, &c, op::RES, Some(l.target), false);
            }
            // Ask the nodes close enough to hold the value, or store on them.
            let (packets, answer): (&[Vec<u8>], u8) = match &l.purpose {
                Purpose::Node => (&[], 0),
                Purpose::Keyword { packet, .. }
                | Purpose::Source { packet, .. }
                | Purpose::Notes { packet, .. } => (std::slice::from_ref(packet), op::SEARCH_RES),
                Purpose::Publish { packets, .. } => (packets, op::PUBLISH_RES),
            };
            if !packets.is_empty() {
                let holders: Vec<KadContact> = l
                    .responded
                    .iter()
                    .filter(|c| c.id.within_tolerance(l.target) && !l.value_asked.contains(&c.id))
                    .take(MAX_VALUE_REQUESTS.saturating_sub(l.value_asked.len()))
                    .copied()
                    .collect();
                for c in holders {
                    l.value_asked.insert(c.id);
                    for packet in packets {
                        self.send(&mut st, &c, packet);
                    }
                    Self::track(&mut st, &c, answer, Some(l.target), true);
                }
            }
        }
        st.lookups.append(&mut lookups);

        out.datagrams = std::mem::take(&mut st.outbox);
        out.deliveries = std::mem::take(&mut st.deliveries);
        out.save = std::mem::take(&mut st.dirty);
        let status = (
            Self::state_of(&st),
            st.contacts.len(),
            Self::responsive(&st),
        );
        if st.last_status != Some(status) {
            st.last_status = Some(status);
            out.status_changed = true;
        }
        out
    }

    /// Starts the next publish that is due, if few are running.
    fn schedule_publish(&self, st: &mut State, p: &Publishing) {
        let running = st
            .lookups
            .iter()
            .filter(|l| {
                matches!(&l.purpose, Purpose::Publish { what, .. } if !matches!(what, Published::Notes(_)))
            })
            .count();
        // Forget files and keywords we no longer share.
        let shared: HashSet<FileHash> = p.files.iter().map(|f| f.hash).collect();
        st.sources_published.retain(|h, _| shared.contains(h));
        let noted: HashSet<FileHash> = p.notes.iter().map(|(f, ..)| f.hash).collect();
        st.notes_published.retain(|h, _| noted.contains(h));
        // Notes go on their own: a slow keyword must not hold them back.
        self.schedule_notes(st, p);
        if running >= MAX_PUBLISH_LOOKUPS {
            return;
        }

        let busy = |st: &State, what: &Published| {
            st.lookups
                .iter()
                .any(|l| matches!(&l.purpose, Purpose::Publish { what: w, .. } if w == what))
        };

        // Sources first: they are what lets people download from us.
        if let Some(f) = p.files.iter().find(|f| {
            st.sources_published
                .get(&f.hash)
                .is_none_or(|t| t.elapsed() > REPUBLISH_SOURCES)
                && !busy(st, &Published::Source(f.hash))
        }) {
            let (target, packet) =
                kad::publish_source_req(f.hash, p.user_hash, p.tcp_port, f.size, p.crypt);
            st.sources_published.insert(f.hash, Instant::now());
            let seeds = Self::closest(st, target, 50);
            st.lookups.push(Lookup::new(
                Purpose::Publish {
                    what: Published::Source(f.hash),
                    packets: vec![packet],
                },
                target,
                seeds,
            ));
            return;
        }

        // Then keywords: each word of each file name, with every file it is in.
        let mut by_word: BTreeMap<String, Vec<kad::PublishedFile>> = BTreeMap::new();
        for f in &p.files {
            for w in kad::keywords(&f.name) {
                let files = by_word.entry(w).or_default();
                if files.len() < MAX_FILES_PER_KEYWORD && !files.iter().any(|x| x.hash == f.hash) {
                    files.push(f.clone());
                }
            }
        }
        st.keywords_published.retain(|k, _| by_word.contains_key(k));
        let due = by_word.into_iter().find(|(w, _)| {
            st.keywords_published
                .get(w)
                .is_none_or(|t| t.elapsed() > REPUBLISH_KEYWORDS)
                && !busy(st, &Published::Keyword(w.clone()))
        });
        if let Some((word, files)) = due {
            let target = KadId::keyword(&word);
            st.keywords_published.insert(word.clone(), Instant::now());
            let seeds = Self::closest(st, target, 50);
            st.lookups.push(Lookup::new(
                Purpose::Publish {
                    what: Published::Keyword(word),
                    packets: kad::publish_key_req(target, &files),
                },
                target,
                seeds,
            ));
        }
    }

    /// Publishes our next rating and comment that is due, one at a time.
    fn schedule_notes(&self, st: &mut State, p: &Publishing) {
        let running = st.lookups.iter().any(|l| {
            matches!(
                &l.purpose,
                Purpose::Publish {
                    what: Published::Notes(_),
                    ..
                }
            )
        });
        if running {
            return;
        }
        if let Some((f, rating, comment)) = p.notes.iter().find(|(f, ..)| {
            st.notes_published
                .get(&f.hash)
                .is_none_or(|t| t.elapsed() > REPUBLISH_NOTES)
        }) {
            let (target, packet) = kad::publish_notes_req(f, self.id, *rating, comment);
            st.notes_published.insert(f.hash, Instant::now());
            let seeds = Self::closest(st, target, 50);
            st.lookups.push(Lookup::new(
                Purpose::Publish {
                    what: Published::Notes(f.hash),
                    packets: vec![packet],
                },
                target,
                seeds,
            ));
        }
    }

    fn start_node_lookup(&self, st: &mut State, target: KadId) {
        if st
            .lookups
            .iter()
            .any(|l| matches!(l.purpose, Purpose::Node) && l.target == target)
        {
            return;
        }
        let seeds = Self::closest(st, target, 50);
        if !seeds.is_empty() {
            st.lookups.push(Lookup::new(Purpose::Node, target, seeds));
        }
    }

    /// Handles a datagram. `accept` vets contact and source addresses.
    fn receive(
        &self,
        buf: &[u8],
        from: SocketAddrV4,
        accept: &dyn Fn(Ipv4Addr) -> bool,
    ) -> Vec<Delivery> {
        let ip = *from.ip();
        let ours = kad::verify_key(self.secret, ip);
        // Obfuscated for us, answering something we sent: anything else is
        // dropped without a word.
        let Some(d) = kad::decrypt(buf, self.id, ours) else {
            return Vec::new();
        };
        if d.receiver_verify_key != ours {
            return Vec::new();
        }
        let Ok(msg) = kad::parse(&d.datagram) else {
            return Vec::new();
        };
        let mut st = self.st();
        if !st.enabled {
            return Vec::new();
        }
        if d.sender_verify_key != 0 && st.their_keys.len() < MAX_CONTACTS * 2 {
            st.their_keys.insert(ip, d.sender_verify_key);
        }
        let (answer, target) = match &msg {
            KadMessage::BootstrapRes { .. } => (op::BOOTSTRAP_RES, None),
            KadMessage::Res { target, .. } => (op::RES, Some(*target)),
            KadMessage::SearchRes { target, .. } => (op::SEARCH_RES, Some(*target)),
            KadMessage::PublishRes { target, .. } => (op::PUBLISH_RES, Some(*target)),
            _ => return Vec::new(),
        };
        let Some(pos) = st.pending.iter().position(|p| {
            p.addr == from && p.answer == answer && (target.is_none() || p.target == target)
        }) else {
            return Vec::new();
        };
        let responder = if st.pending[pos].multi {
            st.pending[pos].contact
        } else {
            st.pending.swap_remove(pos).contact
        };
        if let Some(e) = st.contacts.get_mut(&responder) {
            e.seen = Some(Instant::now());
            e.failures = 0;
        }

        let usable = |c: &KadContact| {
            c.supports_obfuscation() && c.udp_port != 0 && c.id != self.id && accept(c.ip)
        };
        match msg {
            KadMessage::BootstrapRes { contacts, .. } => {
                let good: Vec<KadContact> = contacts.into_iter().filter(usable).collect();
                drop(st);
                self.add_contacts(good);
                Vec::new()
            }
            KadMessage::Res { target, contacts } => {
                let good: Vec<KadContact> = contacts.into_iter().filter(usable).collect();
                let responder_contact = st.contacts.get(&responder).map(|e| e.contact);
                for l in st.lookups.iter_mut().filter(|l| l.target == target) {
                    if let Some(c) = responder_contact
                        && !l.responded.iter().any(|r| r.id == c.id)
                    {
                        l.responded.push(c);
                    }
                    for c in &good {
                        if !l.asked.contains(&c.id) {
                            l.candidates.insert(c.id.distance(target), *c);
                        }
                    }
                    while l.candidates.len() > MAX_CANDIDATES {
                        l.candidates.pop_last();
                    }
                }
                drop(st);
                self.add_contacts(good);
                Vec::new()
            }
            KadMessage::SearchRes {
                target, answers, ..
            } => {
                let mut out = Vec::new();
                for l in st.lookups.iter_mut().filter(|l| l.target == target) {
                    let room = MAX_RESULTS.saturating_sub(l.answers.len());
                    let fresh: Vec<&kad::SearchAnswer> = answers
                        .iter()
                        .filter(|a| !l.answers.contains(&a.answer))
                        .take(room)
                        .collect();
                    for a in &fresh {
                        l.answers.insert(a.answer);
                    }
                    match &l.purpose {
                        Purpose::Publish { .. } => {}
                        Purpose::Notes { hash, .. } => {
                            let notes: Vec<kad::KadNote> =
                                fresh.into_iter().filter_map(kad::note_result).collect();
                            if !notes.is_empty() {
                                out.push(Delivery::Notes(*hash, notes));
                            }
                        }
                        Purpose::Keyword { search, .. } => {
                            let results: Vec<SearchResult> =
                                fresh.into_iter().filter_map(kad::keyword_result).collect();
                            if !results.is_empty() {
                                out.push(Delivery::Keyword(*search, results));
                            }
                        }
                        Purpose::Source { hash, .. } => {
                            let sources: Vec<KadSource> = fresh
                                .into_iter()
                                .filter_map(kad::source_result)
                                .filter(|s| accept(s.ip))
                                .collect();
                            if !sources.is_empty() {
                                out.push(Delivery::Sources(*hash, sources));
                            }
                        }
                        Purpose::Node => {}
                    }
                }
                out
            }
            KadMessage::PublishRes { target, load } => {
                for l in st
                    .lookups
                    .iter_mut()
                    .filter(|l| l.target == target && matches!(l.purpose, Purpose::Publish { .. }))
                {
                    l.answers.insert(responder);
                }
                tracing::debug!(%ip, load, "Kad node stored our publish");
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

#[derive(Default)]
struct Tick {
    datagrams: Vec<(SocketAddrV4, Vec<u8>)>,
    deliveries: Vec<Delivery>,
    save: bool,
    status_changed: bool,
}

/// Runs the Kad client on the UDP port until the engine shuts down.
pub(crate) async fn run(engine: Engine) {
    let port = engine.config().udp_port;
    let socket = loop {
        match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).await {
            Ok(s) => break s,
            Err(e) => {
                tracing::warn!(port, error = %e, "cannot open the Kad UDP port, retrying in 60 s");
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        }
    };
    tracing::info!(port, "Kad listening (client only, obfuscated)");
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        tokio::select! {
            r = socket.recv_from(&mut buf) => {
                let Ok((n, SocketAddr::V4(from))) = r else { continue };
                let guard = engine.guard().clone();
                let accept = move |ip: Ipv4Addr| guard.check(ip).is_ok();
                let deliveries = engine.kad().receive(&buf[..n], from, &accept);
                deliver(&engine, deliveries);
            }
            _ = tick.tick() => {
                let t = engine
                    .kad()
                    .tick(|| engine.downloads_needing_sources(), || engine.kad_publishing());
                for (addr, datagram) in &t.datagrams {
                    let _ = socket.send_to(datagram, *addr).await;
                }
                deliver(&engine, t.deliveries);
                if t.save {
                    engine.save_kad_nodes();
                }
                if t.status_changed {
                    engine.on_kad_status_changed();
                }
            }
        }
    }
}

fn deliver(engine: &Engine, deliveries: Vec<Delivery>) {
    for d in deliveries {
        match d {
            Delivery::Keyword(search, results) => engine.on_kad_results(search, results),
            Delivery::KeywordDone(search) => engine.on_kad_search_done(search),
            Delivery::Sources(hash, sources) => engine.on_kad_sources(hash, sources),
            Delivery::Published(what, nodes) => {
                engine.log("info", format!("Kad: published {what} on {nodes} nodes"));
            }
            Delivery::Notes(hash, notes) => engine.on_kad_notes(hash, notes),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(n: u8, id: u128) -> KadContact {
        KadContact {
            id: KadId(id),
            ip: Ipv4Addr::new(8, 8, 8, n),
            udp_port: 4672,
            tcp_port: 4662,
            version: 8,
        }
    }

    #[test]
    fn keeps_only_obfuscation_capable_contacts_and_caps_the_table() {
        let kad = Kad::new(KadId(1), true, Vec::new());
        let old = KadContact {
            version: 5,
            ..contact(1, 10)
        };
        let me = contact(2, 1);
        let no_port = KadContact {
            udp_port: 0,
            ..contact(3, 11)
        };
        assert_eq!(kad.add_contacts(vec![old, me, no_port, contact(4, 12)]), 1);
        let many: Vec<KadContact> = (0..3000u128).map(|i| contact(5, 100 + i)).collect();
        kad.add_contacts(many);
        assert_eq!(kad.status().contacts, MAX_CONTACTS);
    }

    #[test]
    fn drops_unsolicited_and_forged_packets() {
        let kad = Kad::new(KadId(1), true, vec![contact(9, 99)]);
        let from = SocketAddrV4::new(Ipv4Addr::new(8, 8, 8, 9), 4672);
        let accept = |_: Ipv4Addr| true;
        let reply = kad::packet(op::RES, &{
            let mut b = KadId(5).to_wire().to_vec();
            b.push(0);
            b
        });
        // Plain packet: dropped.
        kad.receive(&reply, from, &accept);
        // Obfuscated but no pending request: dropped.
        let ours = kad::verify_key(kad.secret, *from.ip());
        let wire = kad::encrypt(&reply, KadKey::ReceiverKey(ours), ours, 7, 1, 2);
        kad.receive(&wire, from, &accept);
        // Wrong echoed key (a forgery): dropped even with a request pending.
        Kad::track(
            &mut kad.st(),
            &contact(9, 99),
            op::RES,
            Some(KadId(5)),
            false,
        );
        let forged = kad::encrypt(&reply, KadKey::NodeId(KadId(1)), ours ^ 1, 7, 1, 2);
        kad.receive(&forged, from, &accept);
        assert_eq!(
            kad.st().pending.len(),
            1,
            "forgery did not consume the request"
        );
        // The genuine reply consumes it and marks the node as seen.
        kad.receive(&wire, from, &accept);
        assert!(kad.st().pending.is_empty());
        assert!(kad.st().contacts[&KadId(99)].seen.is_some());
    }
}

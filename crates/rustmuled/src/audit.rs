//! Audit log: what rustmule did, for the UI log window and `audit.log`.
//!
//! A `tracing` layer copies events into a ring buffer and, when auditing is
//! on, into `<data>/audit.log` (owner-only, rotated at 5 MiB, one old file
//! kept). The ring buffer only lives in memory; the API serves it only while
//! auditing is on. Verbose mode adds debug-level detail from rustmule's own
//! crates (protocol steps, peer sessions), never from third-party libraries.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::sync::broadcast;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

const RING_CAPACITY: usize = 3000;
const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_MESSAGE_CHARS: usize = 2000;
/// Name of the audit file inside the data folder.
pub(crate) const AUDIT_FILE: &str = "audit.log";

/// One log line.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LogEntry {
    pub id: u64,
    /// Unix time in milliseconds.
    pub ts: u64,
    pub level: &'static str,
    pub target: String,
    pub message: String,
}

struct FileSink {
    file: File,
    written: u64,
}

struct Inner {
    enabled: AtomicBool,
    verbose: AtomicBool,
    next_id: AtomicU64,
    ring: Mutex<VecDeque<LogEntry>>,
    tx: broadcast::Sender<LogEntry>,
    path: PathBuf,
    file: Mutex<Option<FileSink>>,
}

/// Shared handle to the audit log.
#[derive(Clone)]
pub(crate) struct Audit {
    inner: Arc<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn level_name(l: Level) -> &'static str {
    match l {
        Level::ERROR => "error",
        Level::WARN => "warn",
        Level::INFO => "info",
        Level::DEBUG => "debug",
        Level::TRACE => "trace",
    }
}

fn open_file(path: &Path) -> std::io::Result<FileSink> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    let written = file.metadata().map_or(0, |m| m.len());
    Ok(FileSink { file, written })
}

impl Audit {
    pub(crate) fn new(data_dir: &Path) -> Self {
        let (tx, _) = broadcast::channel(512);
        Self {
            inner: Arc::new(Inner {
                enabled: AtomicBool::new(false),
                verbose: AtomicBool::new(false),
                next_id: AtomicU64::new(1),
                ring: Mutex::new(VecDeque::with_capacity(RING_CAPACITY)),
                tx,
                path: data_dir.join(AUDIT_FILE),
                file: Mutex::new(None),
            }),
        }
    }

    /// The `tracing` layer feeding this log.
    pub(crate) fn layer(&self) -> AuditLayer {
        AuditLayer {
            audit: self.clone(),
        }
    }

    /// Decides which events the layer sees (evaluated on every event, so
    /// turning verbose mode on or off takes effect at once).
    pub(crate) fn wants(&self, meta: &Metadata<'_>) -> bool {
        let level = *meta.level();
        if level <= Level::INFO {
            return true;
        }
        level == Level::DEBUG
            && self.inner.verbose.load(Ordering::Relaxed)
            && (meta.target().starts_with("rustmule") || meta.target().starts_with("ed2k_proto"))
    }

    /// Applies the settings.
    pub(crate) fn configure(&self, enabled: bool, verbose: bool) {
        self.inner
            .verbose
            .store(verbose && enabled, Ordering::Relaxed);
        let was = self.inner.enabled.swap(enabled, Ordering::AcqRel);
        let mut file = lock(&self.inner.file);
        if enabled && file.is_none() {
            match open_file(&self.inner.path) {
                Ok(f) => *file = Some(f),
                Err(e) => tracing::error!(
                    file = %self.inner.path.display(),
                    error = %e,
                    "cannot write the audit log file; lines are only shown in the UI"
                ),
            }
        } else if !enabled {
            *file = None;
        }
        drop(file);
        if enabled && !was {
            tracing::info!(file = %self.inner.path.display(), verbose, "audit log enabled");
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.inner.enabled.load(Ordering::Acquire)
    }

    pub(crate) fn verbose(&self) -> bool {
        self.inner.verbose.load(Ordering::Acquire)
    }

    /// Entries with an id above `after`, oldest first.
    pub(crate) fn entries_after(&self, after: u64, limit: usize) -> Vec<LogEntry> {
        let ring = lock(&self.inner.ring);
        let mut v: Vec<LogEntry> = ring.iter().filter(|e| e.id > after).cloned().collect();
        if v.len() > limit {
            v.drain(..v.len() - limit);
        }
        v
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<LogEntry> {
        self.inner.tx.subscribe()
    }

    /// Current file plus the rotated one, oldest first.
    pub(crate) fn read_files(&self) -> std::io::Result<Vec<u8>> {
        if let Some(sink) = lock(&self.inner.file).as_mut() {
            let _ = sink.file.flush();
        }
        let mut out = std::fs::read(rotated(&self.inner.path)).unwrap_or_default();
        out.extend(std::fs::read(&self.inner.path)?);
        Ok(out)
    }

    fn record(&self, level: &'static str, target: &str, message: String) {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let entry = LogEntry {
            id: self.inner.next_id.fetch_add(1, Ordering::Relaxed),
            ts,
            level,
            target: target.to_owned(),
            message,
        };
        {
            let mut ring = lock(&self.inner.ring);
            if ring.len() == RING_CAPACITY {
                ring.pop_front();
            }
            ring.push_back(entry.clone());
        }
        if !self.enabled() {
            return;
        }
        self.write_file(&entry);
        let _ = self.inner.tx.send(entry);
    }

    fn write_file(&self, e: &LogEntry) {
        let mut guard = lock(&self.inner.file);
        let Some(sink) = guard.as_mut() else { return };
        let line = format!(
            "{} {:5} {} {}\n",
            format_ts(e.ts),
            e.level.to_uppercase(),
            e.target,
            e.message
        );
        if sink.written + line.len() as u64 > MAX_FILE_BYTES {
            let _ = std::fs::rename(&self.inner.path, rotated(&self.inner.path));
            match open_file(&self.inner.path) {
                Ok(f) => {
                    *sink = FileSink {
                        file: f.file,
                        written: 0,
                    }
                }
                Err(_) => {
                    *guard = None;
                    return;
                }
            }
        }
        if sink.file.write_all(line.as_bytes()).is_ok() {
            sink.written += line.len() as u64;
        }
    }
}

fn rotated(path: &Path) -> PathBuf {
    path.with_extension("log.1")
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` without pulling in a date crate.
fn format_ts(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!(
        "{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}.{:03}Z",
        ms % 1000
    )
}

/// Collects an event's message and fields into one line.
#[derive(Default)]
struct LineVisitor {
    message: String,
    fields: String,
}

impl Visit for LineVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            let _ = write!(self.fields, " {}={value}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }
}

/// The `tracing` layer.
pub(crate) struct AuditLayer {
    audit: Audit,
}

impl<S: Subscriber> Layer<S> for AuditLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut v = LineVisitor::default();
        event.record(&mut v);
        let mut message = v.message;
        message.push_str(&v.fields);
        if message.chars().count() > MAX_MESSAGE_CHARS {
            message = message.chars().take(MAX_MESSAGE_CHARS).collect::<String>() + "…";
        }
        // Keep log lines on one line.
        let message = message.replace(['\n', '\r'], " ");
        self.audit
            .record(level_name(*meta.level()), meta.target(), message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_timestamps() {
        assert_eq!(format_ts(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(format_ts(1_797_805_114_361), "2026-12-20T22:18:34.361Z");
    }

    #[test]
    fn ring_is_bounded_and_file_only_when_enabled() {
        let dir = std::env::temp_dir().join(format!("rustmule-audit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = Audit::new(&dir);
        a.record("info", "t", "before".into());
        assert!(
            !dir.join(AUDIT_FILE).exists(),
            "nothing on disk while disabled"
        );
        a.configure(true, false);
        a.record("warn", "t", "after".into());
        let text = String::from_utf8(a.read_files().unwrap()).unwrap();
        assert!(text.contains("WARN  t after"));
        assert!(!text.contains("before"));
        for i in 0..RING_CAPACITY + 10 {
            a.record("info", "t", format!("{i}"));
        }
        assert_eq!(a.entries_after(0, usize::MAX).len(), RING_CAPACITY);
        assert_eq!(a.entries_after(0, 5).len(), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

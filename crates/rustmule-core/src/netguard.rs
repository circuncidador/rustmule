//! Who we talk to, and how much.
//!
//! - Refuses addresses that are not public unicast: loopback, private LANs,
//!   link-local, CGNAT (which includes Tailscale's 100.64/10), multicast,
//!   reserved ranges. A hostile server cannot make us connect into your home
//!   network or into other containers by handing out such "sources".
//! - Refuses low ports for outgoing peer connections (no poking at SMTP, SSH…).
//! - Honours an eMule-style `ipfilter.dat`.
//! - Keeps a strike count per IP and temporary bans for peers that break the
//!   protocol, send corrupt data or fail obfuscation.
//! - Caps concurrent incoming connections per IP.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

const STRIKE_WINDOW: Duration = Duration::from_secs(60 * 60);
const STRIKES_TO_BAN: u32 = 3;
/// Default ban length.
pub(crate) const BAN_DEFAULT: Duration = Duration::from_secs(6 * 60 * 60);
/// Ban for sending data that failed a hash check on its own.
pub(crate) const BAN_CORRUPT: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_INCOMING_PER_IP: u32 = 3;
const MIN_PEER_PORT: u16 = 1024;
const MAX_BANS: usize = 10_000;

/// Why a connection is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Reject {
    #[error("non-public address")]
    NotPublic,
    #[error("port not allowed")]
    Port,
    #[error("blocked by ipfilter")]
    Filtered,
    #[error("banned")]
    Banned,
    #[error("too many connections from this address")]
    Limit,
}

#[derive(Debug, Clone)]
struct Ban {
    until: Instant,
    until_unix: u64,
    reason: String,
}

/// Counters shown in the UI.
#[derive(Debug, Default)]
pub(crate) struct GuardStats {
    pub rejected_not_public: AtomicU64,
    pub rejected_filtered: AtomicU64,
    pub rejected_banned: AtomicU64,
    pub rejected_plain: AtomicU64,
    pub rejected_limit: AtomicU64,
    pub handshake_failures: AtomicU64,
    pub protocol_violations: AtomicU64,
    pub corrupt_parts: AtomicU64,
}

/// One active ban, for the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BanInfo {
    /// Address.
    pub ip: String,
    /// Unix time when it expires.
    pub until: u64,
    /// Why.
    pub reason: String,
}

/// Connection policy shared by the listener, the server connection and the
/// download sessions.
#[derive(Debug, Default)]
pub(crate) struct NetGuard {
    allow_private: bool,
    filter: RwLock<Vec<(u32, u32)>>,
    bans: Mutex<HashMap<Ipv4Addr, Ban>>,
    strikes: Mutex<HashMap<Ipv4Addr, (u32, Instant)>>,
    incoming: Mutex<HashMap<Ipv4Addr, u32>>,
    pub stats: GuardStats,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// True for addresses that belong to the public internet.
pub(crate) fn is_public_unicast(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xC0) == 64) // 100.64.0.0/10 CGNAT, Tailscale
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
        || (o[0] == 198 && (o[1] & 0xFE) == 18) // 198.18.0.0/15 benchmarking
        || o[0] >= 240) // reserved
}

impl NetGuard {
    pub(crate) fn new(allow_private: bool) -> Self {
        Self {
            allow_private,
            ..Self::default()
        }
    }

    /// Loads an `ipfilter.dat` (eMule format: `a.b.c.d - e.f.g.h , level , desc`,
    /// levels below 127 block) or a P2P list (`desc:a.b.c.d-e.f.g.h`).
    /// Returns how many ranges were loaded.
    pub(crate) fn load_ipfilter(&self, text: &str) -> usize {
        let mut ranges: Vec<(u32, u32)> = text.lines().filter_map(parse_filter_line).collect();
        ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (s, e) in ranges {
            match merged.last_mut() {
                Some(last) if s <= last.1.saturating_add(1) => last.1 = last.1.max(e),
                _ => merged.push((s, e)),
            }
        }
        let n = merged.len();
        *self.filter.write().unwrap_or_else(PoisonError::into_inner) = merged;
        n
    }

    pub(crate) fn filter_len(&self) -> usize {
        self.filter
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn is_filtered(&self, ip: Ipv4Addr) -> bool {
        let v = u32::from(ip);
        let f = self.filter.read().unwrap_or_else(PoisonError::into_inner);
        // Last range starting at or before v.
        let idx = f.partition_point(|&(s, _)| s <= v);
        idx > 0 && f[idx - 1].1 >= v
    }

    fn is_banned(&self, ip: Ipv4Addr) -> bool {
        let mut bans = lock(&self.bans);
        match bans.get(&ip) {
            Some(b) if b.until > Instant::now() => true,
            Some(_) => {
                bans.remove(&ip);
                false
            }
            None => false,
        }
    }

    /// Checks an address we are about to connect to, or that connected to us.
    pub(crate) fn check(&self, ip: Ipv4Addr) -> Result<(), Reject> {
        if !self.allow_private && !is_public_unicast(ip) {
            self.stats
                .rejected_not_public
                .fetch_add(1, Ordering::Relaxed);
            return Err(Reject::NotPublic);
        }
        if self.is_filtered(ip) {
            self.stats.rejected_filtered.fetch_add(1, Ordering::Relaxed);
            return Err(Reject::Filtered);
        }
        if self.is_banned(ip) {
            self.stats.rejected_banned.fetch_add(1, Ordering::Relaxed);
            return Err(Reject::Banned);
        }
        Ok(())
    }

    /// [`check`](Self::check) plus port rules for outgoing peer connections.
    pub(crate) fn check_outgoing_peer(&self, addr: SocketAddrV4) -> Result<(), Reject> {
        if addr.port() < MIN_PEER_PORT && !self.allow_private {
            return Err(Reject::Port);
        }
        self.check(addr.ip().to_owned())
    }

    /// Bans an address.
    pub(crate) fn ban(&self, ip: Ipv4Addr, duration: Duration, reason: &str) {
        let until_unix = SystemTime::now()
            .checked_add(duration)
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let mut bans = lock(&self.bans);
        if bans.len() >= MAX_BANS {
            let now = Instant::now();
            bans.retain(|_, b| b.until > now);
        }
        if bans.len() < MAX_BANS {
            bans.insert(
                ip,
                Ban {
                    until: Instant::now() + duration,
                    until_unix,
                    reason: reason.to_owned(),
                },
            );
        }
        tracing::info!(%ip, reason, "banned");
    }

    /// Records misbehaviour; bans after repeated strikes. Returns true when
    /// the address is now banned.
    pub(crate) fn strike(&self, ip: Ipv4Addr, reason: &str) -> bool {
        self.stats
            .protocol_violations
            .fetch_add(1, Ordering::Relaxed);
        let count = {
            let mut s = lock(&self.strikes);
            let now = Instant::now();
            s.retain(|_, (_, t)| now.duration_since(*t) < STRIKE_WINDOW);
            let e = s.entry(ip).or_insert((0, now));
            e.0 += 1;
            e.1 = now;
            e.0
        };
        if count >= STRIKES_TO_BAN {
            self.ban(ip, BAN_DEFAULT, reason);
            true
        } else {
            false
        }
    }

    /// Active bans.
    pub(crate) fn bans(&self) -> Vec<BanInfo> {
        let now = Instant::now();
        let mut v: Vec<BanInfo> = lock(&self.bans)
            .iter()
            .filter(|(_, b)| b.until > now)
            .map(|(ip, b)| BanInfo {
                ip: ip.to_string(),
                until: b.until_unix,
                reason: b.reason.clone(),
            })
            .collect();
        v.sort_by_key(|b| std::cmp::Reverse(b.until));
        v
    }

    /// Lifts a ban.
    pub(crate) fn unban(&self, ip: Ipv4Addr) -> bool {
        lock(&self.strikes).remove(&ip);
        lock(&self.bans).remove(&ip).is_some()
    }

    /// Reserves an incoming slot for `ip`; released when the guard drops.
    pub(crate) fn incoming_slot(self: &Arc<Self>, ip: Ipv4Addr) -> Result<IncomingSlot, Reject> {
        let mut m = lock(&self.incoming);
        let n = m.entry(ip).or_insert(0);
        if *n >= MAX_INCOMING_PER_IP {
            self.stats.rejected_limit.fetch_add(1, Ordering::Relaxed);
            return Err(Reject::Limit);
        }
        *n += 1;
        Ok(IncomingSlot {
            guard: Arc::clone(self),
            ip,
        })
    }
}

/// RAII handle for an incoming connection slot.
#[derive(Debug)]
pub(crate) struct IncomingSlot {
    guard: Arc<NetGuard>,
    ip: Ipv4Addr,
}

impl Drop for IncomingSlot {
    fn drop(&mut self) {
        let mut m = lock(&self.guard.incoming);
        if let Some(n) = m.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.ip);
            }
        }
    }
}

fn parse_ip(s: &str) -> Option<u32> {
    // ipfilter.dat pads with zeros ("001.002.003.004"), which Ipv4Addr
    // rejects, so parse the octets by hand.
    let mut out = 0u32;
    let mut n = 0;
    for part in s.trim().split('.') {
        let v: u8 = part.trim().parse().ok()?;
        out = (out << 8) | u32::from(v);
        n += 1;
    }
    (n == 4).then_some(out)
}

fn parse_filter_line(line: &str) -> Option<(u32, u32)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
        return None;
    }
    // eMule format.
    if let Some((range, rest)) = line.split_once(',') {
        let level: u32 = rest.split(',').next()?.trim().parse().ok()?;
        if level >= 127 {
            return None;
        }
        let (a, b) = range.split_once('-')?;
        let (a, b) = (parse_ip(a)?, parse_ip(b)?);
        return (a <= b).then_some((a, b));
    }
    // P2P format: description:start-end
    let (_, range) = line.rsplit_once(':')?;
    let (a, b) = range.split_once('-')?;
    let (a, b) = (parse_ip(a)?, parse_ip(b)?);
    (a <= b).then_some((a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_addresses() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.20.0.5",
            "192.168.1.1",
            "169.254.1.1",
            "100.100.100.100",
            "0.1.2.3",
            "224.0.0.1",
            "255.255.255.255",
            "240.0.0.1",
            "192.0.2.10",
        ] {
            assert!(!is_public_unicast(bad.parse().unwrap()), "{bad}");
        }
        for good in ["8.8.8.8", "45.82.80.155", "100.128.0.1", "172.32.0.1"] {
            assert!(is_public_unicast(good.parse().unwrap()), "{good}");
        }
    }

    #[test]
    fn outgoing_rules() {
        let g = NetGuard::new(false);
        assert_eq!(
            g.check_outgoing_peer("192.168.1.10:4662".parse().unwrap()),
            Err(Reject::NotPublic)
        );
        assert_eq!(
            g.check_outgoing_peer("8.8.8.8:25".parse().unwrap()),
            Err(Reject::Port)
        );
        assert_eq!(
            g.check_outgoing_peer("8.8.8.8:4662".parse().unwrap()),
            Ok(())
        );
    }

    #[test]
    fn ipfilter_formats() {
        let g = NetGuard::new(false);
        let n = g.load_ipfilter(
            "# comment\n\
             001.002.003.000 - 001.002.003.255 , 000 , Some range\n\
             001.002.004.000 - 001.002.004.255 , 100 , adjacent, merges\n\
             009.009.009.000 - 009.009.009.255 , 200 , allowed level\n\
             Bad guys:5.6.7.0-5.6.7.255\n\
             garbage line\n",
        );
        assert_eq!(n, 2);
        assert_eq!(g.check("1.2.3.4".parse().unwrap()), Err(Reject::Filtered));
        assert_eq!(g.check("1.2.4.200".parse().unwrap()), Err(Reject::Filtered));
        assert_eq!(g.check("1.2.5.0".parse().unwrap()), Ok(()));
        assert_eq!(g.check("5.6.7.8".parse().unwrap()), Err(Reject::Filtered));
        assert_eq!(g.check("9.9.9.9".parse().unwrap()), Ok(()));
    }

    #[test]
    fn strikes_lead_to_ban_and_unban_works() {
        let g = NetGuard::new(false);
        let ip: Ipv4Addr = "8.8.4.4".parse().unwrap();
        assert!(!g.strike(ip, "x"));
        assert!(!g.strike(ip, "x"));
        assert!(g.strike(ip, "x"));
        assert_eq!(g.check(ip), Err(Reject::Banned));
        assert_eq!(g.bans().len(), 1);
        assert!(g.unban(ip));
        assert_eq!(g.check(ip), Ok(()));
    }

    #[test]
    fn incoming_slots_are_capped_and_released() {
        let g = Arc::new(NetGuard::new(false));
        let ip: Ipv4Addr = "8.8.8.8".parse().unwrap();
        let a = g.incoming_slot(ip).unwrap();
        let _b = g.incoming_slot(ip).unwrap();
        let _c = g.incoming_slot(ip).unwrap();
        assert_eq!(g.incoming_slot(ip).unwrap_err(), Reject::Limit);
        drop(a);
        assert!(g.incoming_slot(ip).is_ok());
    }
}

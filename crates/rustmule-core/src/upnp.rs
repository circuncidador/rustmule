//! Opening the peer ports on the home router with UPnP (IGD), as eMule's
//! "Use UPnP to set up ports".
//!
//! Off by default and never with a VPN ([`crate::Config::from_env`] locks
//! it). Only the peer TCP port and, with Kad on, the Kad UDP port are
//! forwarded, each to the same port on this machine: never the web or API
//! port. Mappings carry a lease that is renewed while the option is on, and
//! are removed when it is turned off or rustmule stops, so a crash leaves
//! them at most for one lease.
//!
//! The router is reached through [`Router`], so the logic can be tested with
//! a fake one; [`IgdRouter`] is the real one (`igd-next`). By default
//! `igd-next` only trusts control URLs on the address that answered the
//! discovery, so a device on the LAN cannot point it elsewhere.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::watch;

use crate::engine::Engine;

/// How long the router keeps a mapping without renewal.
const LEASE_SECS: u32 = 3600;
/// Renewal well before the lease ends.
const RENEW_EVERY: Duration = Duration::from_secs(30 * 60);
/// Next attempt after a failure (no router, refused…).
const RETRY_EVERY: Duration = Duration::from_secs(10 * 60);
/// What the router lists the mappings as.
const DESCRIPTION_TCP: &str = "rustmule TCP";
const DESCRIPTION_UDP: &str = "rustmule UDP (Kad)";

/// What the user sees in Configuración and Seguridad.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum UpnpStatus {
    /// Option off (or not available, see `locked` in the settings).
    #[default]
    Off,
    /// Looking for the router and asking it.
    Searching,
    /// The router forwards the ports.
    #[serde(rename_all = "camelCase")]
    Open {
        /// Public address the router reports, if it says.
        external_ip: Option<String>,
        /// Forwarded TCP port.
        tcp_port: u16,
        /// Forwarded UDP port (Kad), if Kad is on.
        udp_port: Option<u16>,
        /// The router's address on the LAN.
        router: String,
    },
    /// It could not be done; retried later while the option is on.
    Failed {
        /// Why, for a person.
        error: String,
    },
}

/// Transport protocol of a mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Proto {
    Tcp,
    Udp,
}

/// Why the router refused a mapping.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MapError {
    /// Another device already uses that external port.
    InUse,
    /// Only leases of 0 (permanent) are accepted.
    PermanentOnly,
    /// UPnP is off or locked down on the router.
    NotAuthorized,
    /// Anything else, as the router said it.
    Other(String),
}

/// A UPnP router, or a fake one in tests.
pub(crate) trait Router: Send + Sync {
    /// The router's own address, to show and to pick our local address.
    fn addr(&self) -> SocketAddr;
    /// Forwards `port` on the router to `local:port`.
    fn add(
        &self,
        proto: Proto,
        port: u16,
        local: SocketAddr,
        lease: u32,
        description: &str,
    ) -> impl Future<Output = Result<(), MapError>> + Send;
    /// Stops forwarding `port`.
    fn remove(&self, proto: Proto, port: u16) -> impl Future<Output = Result<(), String>> + Send;
    /// The public address, if the router says it.
    fn external_ip(&self) -> impl Future<Output = Option<IpAddr>> + Send;
}

/// The real router, found with SSDP.
pub(crate) struct IgdRouter(igd_next::aio::Gateway<igd_next::aio::tokio::Tokio>);

impl IgdRouter {
    /// Looks for the router on the LAN (a few seconds at most).
    pub(crate) async fn find() -> Result<Self, String> {
        let mut options = igd_next::SearchOptions::default();
        options.timeout = Some(Duration::from_secs(5));
        igd_next::aio::tokio::search_gateway(options)
            .await
            .map(Self)
            .map_err(|e| {
                tracing::info!(error = %e, "no UPnP router found");
                "No se ha encontrado ningún router con UPnP en la red. Actívalo en el router, \
                 o abre el puerto a mano."
                    .to_owned()
            })
    }
}

fn igd_proto(p: Proto) -> igd_next::PortMappingProtocol {
    match p {
        Proto::Tcp => igd_next::PortMappingProtocol::TCP,
        Proto::Udp => igd_next::PortMappingProtocol::UDP,
    }
}

impl Router for IgdRouter {
    fn addr(&self) -> SocketAddr {
        self.0.addr
    }

    async fn add(
        &self,
        proto: Proto,
        port: u16,
        local: SocketAddr,
        lease: u32,
        description: &str,
    ) -> Result<(), MapError> {
        use igd_next::AddPortError as E;
        self.0
            .add_port(igd_proto(proto), port, local, lease, description)
            .await
            .map_err(|e| match e {
                E::PortInUse => MapError::InUse,
                E::OnlyPermanentLeasesSupported => MapError::PermanentOnly,
                E::ActionNotAuthorized => MapError::NotAuthorized,
                other => MapError::Other(other.to_string()),
            })
    }

    async fn remove(&self, proto: Proto, port: u16) -> Result<(), String> {
        self.0
            .remove_port(igd_proto(proto), port)
            .await
            .map_err(|e| e.to_string())
    }

    async fn external_ip(&self) -> Option<IpAddr> {
        self.0.get_external_ip().await.ok()
    }
}

/// Our address on the LAN, as the router sees it: the one the system uses
/// to reach it. A UDP "connect" sends nothing.
fn local_ip_towards(router: SocketAddr) -> Option<IpAddr> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect(router).ok()?;
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

/// The ports to forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub tcp: u16,
    /// Kad's, when Kad is on.
    pub udp: Option<u16>,
}

/// What is forwarded now, to renew or remove it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mapped {
    tcp: Option<u16>,
    udp: Option<u16>,
    /// The router only took a lease of 0: nothing to renew.
    permanent: bool,
}

/// Forwards `wanted` (dropping what changed since `mapped`), and says how it
/// went. On failure nothing stays half-done: what was added is removed.
pub(crate) async fn map<R: Router>(
    router: &R,
    local: IpAddr,
    wanted: Wanted,
    mapped: Mapped,
) -> Result<(Mapped, UpnpStatus), (Mapped, String)> {
    // A port that changed: the old one is no longer ours to keep open.
    if let Some(old) = mapped.tcp.filter(|&p| p != wanted.tcp) {
        let _ = router.remove(Proto::Tcp, old).await;
    }
    if let Some(old) = mapped.udp.filter(|&p| Some(p) != wanted.udp) {
        let _ = router.remove(Proto::Udp, old).await;
    }
    let mut lease = if mapped.permanent { 0 } else { LEASE_SECS };
    let mut done = Mapped {
        permanent: lease == 0,
        ..Mapped::default()
    };
    let mut todo = vec![(Proto::Tcp, wanted.tcp, DESCRIPTION_TCP)];
    if let Some(udp) = wanted.udp {
        todo.push((Proto::Udp, udp, DESCRIPTION_UDP));
    }
    for (proto, port, description) in todo {
        let target = SocketAddr::new(local, port);
        let mut result = router.add(proto, port, target, lease, description).await;
        if result == Err(MapError::PermanentOnly) && lease != 0 {
            // Some routers take only permanent mappings; we remove them on
            // exit ourselves.
            lease = 0;
            done.permanent = true;
            result = router.add(proto, port, target, lease, description).await;
        }
        if let Err(e) = result {
            undo(router, done).await;
            let name = if proto == Proto::Tcp { "TCP" } else { "UDP" };
            let msg = match e {
                MapError::InUse => format!(
                    "El router ya tiene el puerto {name} {port} abierto para otro equipo. \
                     Cambia el puerto en Configuración o quítalo en el router."
                ),
                MapError::NotAuthorized => {
                    "El router no deja abrir puertos por UPnP: actívalo en su configuración."
                        .to_owned()
                }
                MapError::PermanentOnly => format!(
                    "El router no ha abierto el puerto {name} {port} (no acepta aperturas \
                     temporales ni permanentes)."
                ),
                MapError::Other(why) => {
                    format!("El router no ha abierto el puerto {name} {port}: {why}")
                }
            };
            return Err((Mapped::default(), msg));
        }
        match proto {
            Proto::Tcp => done.tcp = Some(port),
            Proto::Udp => done.udp = Some(port),
        }
    }
    let status = UpnpStatus::Open {
        external_ip: router.external_ip().await.map(|ip| ip.to_string()),
        tcp_port: wanted.tcp,
        udp_port: wanted.udp,
        router: router.addr().ip().to_string(),
    };
    Ok((done, status))
}

/// Removes what we forwarded.
pub(crate) async fn undo<R: Router>(router: &R, mapped: Mapped) {
    if let Some(p) = mapped.tcp
        && let Err(e) = router.remove(Proto::Tcp, p).await
    {
        tracing::info!(port = p, error = %e, "could not remove the UPnP TCP mapping");
    }
    if let Some(p) = mapped.udp
        && let Err(e) = router.remove(Proto::Udp, p).await
    {
        tracing::info!(port = p, error = %e, "could not remove the UPnP UDP mapping");
    }
}

/// Keeps the ports forwarded while the option is on, for the engine's life.
pub(crate) async fn run(engine: Engine) {
    let mut enabled = engine.upnp_watch();
    let mut ports = engine.port_watch();
    loop {
        // Off: wait until it is turned on.
        while !*enabled.borrow_and_update() {
            engine.set_upnp_status(UpnpStatus::Off);
            if enabled.changed().await.is_err() {
                return;
            }
        }
        engine.set_upnp_status(UpnpStatus::Searching);
        let router = match IgdRouter::find().await {
            Ok(r) => r,
            Err(msg) => {
                engine.set_upnp_status(UpnpStatus::Failed { error: msg });
                wait_or_off(&mut enabled, RETRY_EVERY).await;
                continue;
            }
        };
        let Some(local) = local_ip_towards(router.addr()) else {
            engine.set_upnp_status(UpnpStatus::Failed {
                error: "No se sabe qué dirección tiene este equipo en la red del router.".into(),
            });
            wait_or_off(&mut enabled, RETRY_EVERY).await;
            continue;
        };
        tracing::info!(router = %router.addr(), %local, "UPnP router found");
        let mut mapped = Mapped::default();
        loop {
            let wanted = Wanted {
                tcp: engine.tcp_port(),
                udp: engine
                    .config()
                    .kad_enabled
                    .then(|| engine.config().udp_port),
            };
            match map(&router, local, wanted, mapped).await {
                Ok((now, status)) => {
                    tracing::info!(?wanted, "UPnP ports open");
                    mapped = now;
                    engine.set_upnp_status(status);
                }
                Err((now, msg)) => {
                    tracing::warn!(error = %msg, "UPnP mapping failed");
                    mapped = now;
                    engine.set_upnp_status(UpnpStatus::Failed { error: msg });
                    wait_or_off(&mut enabled, RETRY_EVERY).await;
                    break;
                }
            }
            tokio::select! {
                () = tokio::time::sleep(RENEW_EVERY) => {}
                r = ports.changed() => if r.is_err() { break },
                r = enabled.changed() => {
                    if r.is_err() || !*enabled.borrow() {
                        undo(&router, mapped).await;
                        tracing::info!("UPnP ports closed");
                        break;
                    }
                }
            }
        }
    }
}

async fn wait_or_off(enabled: &mut watch::Receiver<bool>, d: Duration) {
    tokio::select! {
        () = tokio::time::sleep(d) => {}
        _ = enabled.changed() => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Records what it is asked; refuses what `refuse` says.
    #[derive(Default)]
    struct Fake {
        log: Mutex<Vec<String>>,
        refuse: Mutex<Vec<(Proto, u16, u32, MapError)>>,
    }

    impl Fake {
        fn log(&self) -> Vec<String> {
            std::mem::take(&mut *self.log.lock().unwrap())
        }
    }

    impl Router for Fake {
        fn addr(&self) -> SocketAddr {
            "192.168.1.1:5000".parse().unwrap()
        }
        async fn add(
            &self,
            p: Proto,
            port: u16,
            local: SocketAddr,
            lease: u32,
            _: &str,
        ) -> Result<(), MapError> {
            self.log
                .lock()
                .unwrap()
                .push(format!("add {p:?} {port} -> {local} lease {lease}"));
            let mut refuse = self.refuse.lock().unwrap();
            if let Some(i) = refuse
                .iter()
                .position(|r| r.0 == p && r.1 == port && r.2 == lease)
            {
                return Err(refuse.remove(i).3);
            }
            Ok(())
        }
        async fn remove(&self, p: Proto, port: u16) -> Result<(), String> {
            self.log
                .lock()
                .unwrap()
                .push(format!("remove {p:?} {port}"));
            Ok(())
        }
        async fn external_ip(&self) -> Option<IpAddr> {
            Some("203.0.113.7".parse().unwrap())
        }
    }

    const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));

    #[tokio::test]
    async fn opens_tcp_and_kad_udp_to_this_machine() {
        let r = Fake::default();
        let (m, status) = map(
            &r,
            LOCAL,
            Wanted {
                tcp: 4662,
                udp: Some(4672),
            },
            Mapped::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            r.log(),
            [
                "add Tcp 4662 -> 192.168.1.20:4662 lease 3600",
                "add Udp 4672 -> 192.168.1.20:4672 lease 3600"
            ]
        );
        assert_eq!(
            status,
            UpnpStatus::Open {
                external_ip: Some("203.0.113.7".into()),
                tcp_port: 4662,
                udp_port: Some(4672),
                router: "192.168.1.1".into()
            }
        );
        // Renewal asks again; turning off removes both.
        map(
            &r,
            LOCAL,
            Wanted {
                tcp: 4662,
                udp: Some(4672),
            },
            m,
        )
        .await
        .unwrap();
        assert_eq!(r.log().len(), 2);
        undo(&r, m).await;
        assert_eq!(r.log(), ["remove Tcp 4662", "remove Udp 4672"]);
    }

    #[tokio::test]
    async fn a_new_port_closes_the_old_one_and_without_kad_no_udp() {
        let r = Fake::default();
        let (m, _) = map(
            &r,
            LOCAL,
            Wanted {
                tcp: 4662,
                udp: Some(4672),
            },
            Mapped::default(),
        )
        .await
        .unwrap();
        r.log();
        let (m, _) = map(
            &r,
            LOCAL,
            Wanted {
                tcp: 5000,
                udp: None,
            },
            m,
        )
        .await
        .unwrap();
        assert_eq!(
            r.log(),
            [
                "remove Tcp 4662",
                "remove Udp 4672",
                "add Tcp 5000 -> 192.168.1.20:5000 lease 3600"
            ]
        );
        assert_eq!(m.udp, None);
    }

    #[tokio::test]
    async fn routers_that_only_take_permanent_mappings() {
        let r = Fake::default();
        r.refuse
            .lock()
            .unwrap()
            .push((Proto::Tcp, 4662, 3600, MapError::PermanentOnly));
        let (m, _) = map(
            &r,
            LOCAL,
            Wanted {
                tcp: 4662,
                udp: Some(4672),
            },
            Mapped::default(),
        )
        .await
        .unwrap();
        assert!(m.permanent);
        assert_eq!(
            r.log(),
            [
                "add Tcp 4662 -> 192.168.1.20:4662 lease 3600",
                "add Tcp 4662 -> 192.168.1.20:4662 lease 0",
                "add Udp 4672 -> 192.168.1.20:4672 lease 0"
            ]
        );
    }

    #[tokio::test]
    async fn a_refused_port_leaves_nothing_open_and_says_why() {
        let r = Fake::default();
        r.refuse
            .lock()
            .unwrap()
            .push((Proto::Udp, 4672, 3600, MapError::InUse));
        let (m, msg) = map(
            &r,
            LOCAL,
            Wanted {
                tcp: 4662,
                udp: Some(4672),
            },
            Mapped::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(m, Mapped::default());
        assert!(
            msg.contains("UDP 4672") && msg.contains("otro equipo"),
            "{msg}"
        );
        // The TCP mapping it had made is removed again.
        assert_eq!(r.log().last().map(String::as_str), Some("remove Tcp 4662"));

        r.refuse
            .lock()
            .unwrap()
            .push((Proto::Tcp, 4662, 3600, MapError::NotAuthorized));
        let (_, msg) = map(
            &r,
            LOCAL,
            Wanted {
                tcp: 4662,
                udp: None,
            },
            Mapped::default(),
        )
        .await
        .unwrap_err();
        assert!(msg.contains("no deja abrir puertos"), "{msg}");
    }
}

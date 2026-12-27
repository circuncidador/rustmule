//! Downloading a `nodes.dat` or a `server.met` from a URL, without letting
//! the URL reach anything but the public internet.
//!
//! The URL comes from the web UI, so it is treated as hostile: only http and
//! https, every address (DNS answers, IP literals, redirect targets) must be
//! public IPv4, at most a few redirects, a short timeout and a size cap. That
//! stops it from probing the local network, the Docker host or the VPN
//! container's control port.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Url, redirect};
use rustmule_core::is_public_unicast;

/// Largest file accepted (real `nodes.dat` and `server.met` files are well
/// under 1 MiB).
pub(crate) const MAX_DOWNLOAD: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REDIRECTS: usize = 3;

/// Resolves names to public IPv4 addresses only.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<SocketAddr> = found
                .filter(|a| matches!(a.ip(), IpAddr::V4(ip) if is_public_unicast(ip)))
                .collect();
            if public.is_empty() {
                return Err(format!("{} no apunta a una dirección pública", name.as_str()).into());
            }
            let addrs: Addrs = Box::new(public.into_iter());
            Ok(addrs)
        })
    }
}

/// Checks the scheme and, for IP literals, the address.
fn check_url(url: &Url) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("solo se admiten URLs http y https".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("no se admiten URLs con usuario y contraseña".into());
    }
    let Some(host) = url.host_str() else {
        return Err("la URL no tiene servidor".into());
    };
    if host.starts_with('[') {
        return Err("las direcciones IPv6 no están soportadas".into());
    }
    match host.parse::<Ipv4Addr>() {
        Ok(ip) if !is_public_unicast(ip) => {
            Err("la URL apunta a una dirección privada o local".into())
        }
        _ => Ok(()),
    }
}

/// Root certificates: the system's, except on Android, where they are not
/// reachable from a plain process and Mozilla's bundled list is used.
#[cfg(not(target_os = "android"))]
fn with_root_certs(b: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    b
}

#[cfg(target_os = "android")]
fn with_root_certs(b: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    b.tls_certs_only(
        webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .filter_map(|c| reqwest::Certificate::from_der(c).ok()),
    )
}

/// An error and its causes, so the user sees why it failed and not just
/// reqwest's generic "builder error" or "error sending request".
fn chain(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Downloads a `nodes.dat`.
pub(crate) async fn nodes_dat(raw: &str) -> Result<Vec<u8>, String> {
    download(raw, "nodes.dat").await
}

/// Downloads a `server.met`.
pub(crate) async fn server_met(raw: &str) -> Result<Vec<u8>, String> {
    download(raw, "server.met").await
}

/// Downloads a small file (`what` names it in error messages).
async fn download(raw: &str, what: &str) -> Result<Vec<u8>, String> {
    let url = Url::parse(raw.trim()).map_err(|e| format!("URL no válida: {e}"))?;
    check_url(&url)?;
    let client = with_root_certs(reqwest::Client::builder())
        .dns_resolver(Arc::new(PublicOnly))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= MAX_REDIRECTS {
                attempt.error("demasiadas redirecciones")
            } else if let Err(e) = check_url(attempt.url()) {
                attempt.error(e)
            } else {
                attempt.follow()
            }
        }))
        .timeout(TIMEOUT)
        .connect_timeout(Duration::from_secs(10))
        .user_agent(concat!("rustmule/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| {
            format!(
                "no se pudo iniciar la descarga ({}); en Docker, la imagen necesita el paquete ca-certificates",
                chain(&e)
            )
        })?;
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("falló la descarga: {}", chain(&e)))?;
    if !response.status().is_success() {
        return Err(format!("falló la descarga: HTTP {}", response.status()));
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_DOWNLOAD as u64)
    {
        return Err(format!("el archivo es demasiado grande para ser un {what}"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("falló la descarga: {}", chain(&e)))?
    {
        if body.len() + chunk.len() > MAX_DOWNLOAD {
            return Err(format!("el archivo es demasiado grande para ser un {what}"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_local_and_odd_urls() {
        for bad in [
            "file:///etc/passwd",
            "ftp://example.com/nodes.dat",
            "http://127.0.0.1:8000/control/v1/openvpn/status",
            "http://192.168.1.1/nodes.dat",
            "http://10.0.0.5/nodes.dat",
            "http://100.100.100.100/",
            "http://[::1]/nodes.dat",
            "http://user:pw@example.com/nodes.dat",
        ] {
            let url = Url::parse(bad).unwrap();
            assert!(check_url(&url).is_err(), "{bad} must be refused");
        }
        assert!(check_url(&Url::parse("http://upd.emule-security.org/nodes.dat").unwrap()).is_ok());
        assert!(
            check_url(
                &Url::parse(&format!("https://{}/nodes.dat", Ipv4Addr::new(8, 8, 8, 8))).unwrap()
            )
            .is_ok()
        );
    }

    #[tokio::test]
    async fn names_resolving_to_local_addresses_are_refused() {
        let err = nodes_dat("http://localhost:9/nodes.dat").await.unwrap_err();
        assert!(err.contains("pública") || err.contains("falló"), "{err}");
    }
}

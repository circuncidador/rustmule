//! Desktop mode: double-click `rustmule.exe` and it works.
//!
//! On Windows (or with `RUSTMULE_DESKTOP=1` anywhere) rustmule does not
//! expect Docker paths: data and downloads go in folders next to the program,
//! the web interface is served by the daemon itself from the `web` folder, the
//! API listens only on this computer, and the browser opens by itself. Every
//! environment variable still wins over these defaults.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};

use rustmule_core::Config;

/// Port of the web interface in desktop mode. Not eMule's 4662/4711, so both
/// can run on the same computer.
pub(crate) const DESKTOP_PORT: u16 = 18080;

/// Whether desktop defaults apply.
pub(crate) fn enabled() -> bool {
    cfg!(windows) || env_flag("RUSTMULE_DESKTOP")
}

fn env_flag(k: &str) -> bool {
    std::env::var(k)
        .is_ok_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

fn unset(k: &str) -> bool {
    std::env::var(k).map_or(true, |v| v.trim().is_empty())
}

/// Folder that holds the program (or the current folder if unknown).
pub(crate) fn base_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Folders next to the program, for whatever the environment left unset.
pub(crate) fn apply(config: &mut Config, base: &Path) {
    if unset("RUSTMULE_DATA_DIR") {
        config.data_dir = base.join("datos");
    }
    if unset("RUSTMULE_INCOMING_DIR") {
        config.incoming_dir = base.join("Descargas");
    }
    if unset("RUSTMULE_TEMP_DIR") {
        config.temp_dir = base.join("datos").join("temporales");
    }
}

/// Default API address: this computer only.
pub(crate) fn default_api_addr() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, DESKTOP_PORT))
}

/// Folder with the built web interface.
pub(crate) fn default_web_dir(base: &Path) -> Option<PathBuf> {
    let dir = base.join("web");
    dir.join("index.html").is_file().then_some(dir)
}

/// Whether the API would be reachable from other devices.
pub(crate) fn listens_beyond_this_computer(addr: SocketAddr) -> bool {
    !addr.ip().is_loopback()
}

/// The address another device on the home network should use: the one the
/// system would pick to go out. A UDP "connect" sends nothing.
pub(crate) fn lan_address() -> Option<IpAddr> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// What the user reads in the black window.
pub(crate) fn banner(api_addr: SocketAddr, token_set: bool) -> String {
    let mut text = String::from(
        "\n  rustmule está funcionando.\n\
         \n  Abre en el navegador:  ",
    );
    text.push_str(&format!("http://127.0.0.1:{}\n", api_addr.port()));
    if listens_beyond_this_computer(api_addr) {
        match lan_address() {
            Some(ip) => text.push_str(&format!(
                "\n  Desde el móvil (en la misma wifi), en la app elige «Conectar a mi\n  \
                 ordenador» y escribe:  http://{ip}:{}\n",
                api_addr.port()
            )),
            None => {
                text.push_str("\n  No he encontrado la dirección de este ordenador en tu red.\n")
            }
        }
        if token_set {
            text.push_str("  Te pedirá la contraseña que acabas de elegir.\n");
        }
    }
    text.push_str(
        "\n  Las descargas terminadas aparecen en la carpeta «Descargas»\n  \
         junto a este programa.\n\
         \n  NO cierres esta ventana mientras uses rustmule: al cerrarla, se para.\n",
    );
    text
}

/// Opens the web interface in the default browser. Failure only means the
/// user has to open it by hand, which the banner explains.
pub(crate) fn open_browser(url: &str) {
    if env_flag("RUSTMULE_NO_BROWSER") {
        return;
    }
    #[cfg(windows)]
    let result = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = result {
        tracing::info!(error = %e, "could not open the browser");
    }
}

/// Opens a file with its default program, as a double click in the file
/// manager would.
pub(crate) fn open_path(path: &Path) -> std::io::Result<()> {
    // explorer.exe, not `cmd /C start`: cmd would interpret & ^ % in names
    // that come from the network.
    #[cfg(windows)]
    let mut cmd = std::process::Command::new("explorer.exe");
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(path).spawn().map(drop)
}

/// Opens the file's folder with the file selected (where the system can).
pub(crate) fn reveal_path(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // explorer wants `/select,"C:\a b\c"` as one raw argument; Windows
        // names cannot contain the quote.
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .map(drop)
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map(drop)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let dir = path.parent().unwrap_or(path);
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_dir_needs_an_index() {
        let dir = std::env::temp_dir().join(format!("rustmule-desktop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("web")).unwrap();
        assert_eq!(default_web_dir(&dir), None);
        std::fs::write(dir.join("web").join("index.html"), "<html>").unwrap();
        assert_eq!(default_web_dir(&dir), Some(dir.join("web")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_loopback_stays_on_this_computer() {
        assert!(!listens_beyond_this_computer(default_api_addr()));
        assert!(listens_beyond_this_computer(
            "0.0.0.0:18080".parse().unwrap()
        ));
        assert!(listens_beyond_this_computer(
            "192.168.1.5:18080".parse().unwrap()
        ));
    }

    #[test]
    fn banner_mentions_the_phone_only_when_reachable() {
        assert!(!banner(default_api_addr(), false).contains("móvil"));
        assert!(banner("0.0.0.0:18080".parse().unwrap(), true).contains("contraseña"));
    }
}

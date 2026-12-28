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

/// An `ed2k://` link among the program's arguments: what Windows passes when
/// a browser hands rustmule a link (see [`set_link_handler`]).
pub(crate) fn link_argument() -> Option<String> {
    std::env::args().skip(1).find(|a| {
        a.get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("ed2k://"))
    })
}

/// Whether a rustmule already answers on this computer at `port`.
pub(crate) fn already_running(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        std::time::Duration::from_millis(500),
    )
    .is_ok()
}

/// The address that opens the web, adding `link` if there is one.
pub(crate) fn web_url(port: u16, token: Option<&str>, link: Option<&str>) -> String {
    let mut params = Vec::new();
    if let Some(t) = token {
        params.push(format!("token={}", percent_encode(t)));
    }
    if let Some(l) = link {
        params.push(format!("ed2k={}", percent_encode(l)));
    }
    let mut url = format!("http://127.0.0.1:{port}/");
    if !params.is_empty() {
        url.push('?');
        url.push_str(&params.join("&"));
    }
    url
}

/// Percent-encodes everything but unreserved characters.
pub(crate) fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Where Windows looks up the program for `ed2k://` links, for this user
/// only (no administrator needed).
#[cfg(windows)]
const ED2K_KEY: &str = r"Software\Classes\ed2k";

/// The command Windows runs for an `ed2k://` link.
#[cfg(windows)]
fn link_command() -> std::io::Result<String> {
    let exe = std::env::current_exe()?;
    Ok(format!("\"{}\" \"%1\"", exe.display()))
}

/// Whether `ed2k://` links open with this rustmule. `None` where rustmule
/// cannot register for them (not Windows).
pub(crate) fn link_handler() -> Option<bool> {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let current = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(format!(r"{ED2K_KEY}\shell\open\command"))
            .and_then(|k| k.get_value::<String, _>(""));
        Some(
            matches!((current, link_command()), (Ok(c), Ok(ours)) if c.eq_ignore_ascii_case(&ours)),
        )
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Makes `ed2k://` links open with this rustmule, or stops it. Stopping only
/// removes the registration if it is ours (eMule's is left alone).
pub(crate) fn set_link_handler(on: bool) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if on {
            let exe = std::env::current_exe()?;
            let (key, _) = hkcu.create_subkey(ED2K_KEY)?;
            key.set_value("", &"URL:ed2k Protocol")?;
            key.set_value("URL Protocol", &"")?;
            let (icon, _) = key.create_subkey("DefaultIcon")?;
            icon.set_value("", &format!("\"{}\",0", exe.display()))?;
            let (cmd, _) = key.create_subkey(r"shell\open\command")?;
            cmd.set_value("", &link_command()?)?;
        } else if link_handler() == Some(true) {
            hkcu.delete_subkey_all(ED2K_KEY)?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "solo en Windows",
        ))
    }
}

/// If links were registered for a rustmule.exe that has since moved (the
/// folder was moved or a new version unzipped elsewhere), point them here.
pub(crate) fn refresh_link_handler() {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let current = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(format!(r"{ED2K_KEY}\shell\open\command"))
            .and_then(|k| k.get_value::<String, _>(""));
        if let Ok(c) = current
            && c.to_ascii_lowercase().contains("rustmule.exe")
            && link_handler() == Some(false)
            && let Err(e) = set_link_handler(true)
        {
            tracing::warn!(error = %e, "could not update the ed2k link registration");
        }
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
    fn web_url_carries_token_and_link() {
        assert_eq!(web_url(18080, None, None), "http://127.0.0.1:18080/");
        let link = "ed2k://|file|Película & co.mkv|1000|0123456789ABCDEF0123456789ABCDEF|/";
        let url = web_url(18080, Some("mi clave"), Some(link));
        assert_eq!(
            url,
            "http://127.0.0.1:18080/?token=mi%20clave&ed2k=ed2k%3A%2F%2F%7Cfile%7CPel%C3%ADcula%20%26%20co.mkv%7C1000%7C0123456789ABCDEF0123456789ABCDEF%7C%2F"
        );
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

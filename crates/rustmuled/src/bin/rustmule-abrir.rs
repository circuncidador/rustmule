//! rustmule-abrir.exe: does on the user's desktop what the rustmule service
//! cannot (a service has no access to it).
//!
//! The installer registers it for two kinds of address, which Windows (or a
//! browser) hands to it:
//!
//! - `rustmule-abrir:<ticket>`: opens a finished download, shows it in its
//!   folder or opens the downloads folder. The ticket comes from the
//!   service's web, after the user's double click; this program exchanges it
//!   (once, from this computer) for what to open. A web page cannot make one.
//! - `ed2k://…`: opens rustmule's web with the link, which adds the
//!   download.
//!
//! No console window (it would flash on every click): errors are shown in a
//! message box.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[path = "../common.rs"]
mod common;

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let port = common::web_port(&common::data_root());
    if let Err(msg) = handle(&arg, port) {
        show_error(&msg);
    }
}

fn handle(arg: &str, port: u16) -> Result<(), String> {
    if arg
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("ed2k://"))
    {
        return open(&format!(
            "http://127.0.0.1:{port}/?ed2k={}",
            percent_encode(arg)
        ));
    }
    let ticket = ticket(arg).ok_or("Esta dirección no es de rustmule.")?;
    let (action, path) = redeem(port, &ticket)?;
    if !path.is_absolute() || !path.exists() {
        return Err(format!("«{}» ya no está.", path.display()));
    }
    match action.as_str() {
        "open" | "folder" => open(&path.to_string_lossy()),
        "reveal" => reveal(&path),
        other => Err(format!("No sé hacer «{other}».")),
    }
}

/// The ticket in `rustmule-abrir:<ticket>` (browsers may add `//` or a
/// trailing `/`): 32 hex digits, nothing else.
fn ticket(arg: &str) -> Option<String> {
    let rest = arg.strip_prefix("rustmule-abrir:")?;
    let t = rest.trim_matches('/');
    (t.len() == 32 && t.bytes().all(|b| b.is_ascii_hexdigit())).then(|| t.to_ascii_lowercase())
}

/// Exchanges the ticket with the service for `(action, path)`.
fn redeem(port: u16, ticket: &str) -> Result<(String, PathBuf), String> {
    const UNREACHABLE: &str =
        "No se puede hablar con rustmule. Comprueba que el servicio está en marcha.";
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s =
        TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|_| UNREACHABLE)?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    write!(
        s,
        "GET /api/open-ticket/{ticket} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .map_err(|_| UNREACHABLE)?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(|_| UNREACHABLE)?;
    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> Result<(String, PathBuf), String> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or("Respuesta rara de rustmule.")?;
    let ok = head
        .lines()
        .next()
        .is_some_and(|l| l.split_whitespace().nth(1) == Some("200"));
    if !ok {
        return Err(
            "Ese enlace ya se usó o ha caducado. Vuelve a hacer doble clic en rustmule.".into(),
        );
    }
    let v: serde_json::Value =
        serde_json::from_str(body.trim()).map_err(|_| "Respuesta rara de rustmule.")?;
    let action = v["action"].as_str().ok_or("Respuesta rara de rustmule.")?;
    let path = v["path"].as_str().ok_or("Respuesta rara de rustmule.")?;
    Ok((action.to_owned(), PathBuf::from(path)))
}

fn percent_encode(s: &str) -> String {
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

/// A file, folder or web address, as a double click would open it.
fn open(target: &str) -> Result<(), String> {
    // explorer.exe, not `cmd /C start`: cmd would interpret & ^ % in names
    // that come from the network.
    #[cfg(windows)]
    let mut cmd = std::process::Command::new("explorer.exe");
    #[cfg(not(windows))]
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(target)
        .spawn()
        .map(drop)
        .map_err(|e| format!("No se pudo abrir: {e}"))
}

/// The file's folder, with the file selected.
fn reveal(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // explorer wants `/select,"C:\a b\c"` as one raw argument; Windows
        // names cannot contain the quote.
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .map(drop)
            .map_err(|e| format!("No se pudo abrir la carpeta: {e}"))
    }
    #[cfg(not(windows))]
    {
        open(&path.parent().unwrap_or(path).to_string_lossy())
    }
}

/// A warning window. The project forbids `unsafe` code, so instead of
/// calling the Windows API it asks PowerShell, without a console window. The
/// text goes in an environment variable, never inside the command, so
/// nothing in it can run as code.
fn show_error(msg: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let shown = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName PresentationFramework; \
                 [void][System.Windows.MessageBox]::Show($env:RUSTMULE_ABRIR_MENSAJE, 'rustmule', 'OK', 'Warning')",
            ])
            .env("RUSTMULE_ABRIR_MENSAJE", msg)
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        if shown.is_ok() {
            return;
        }
    }
    eprintln!("rustmule-abrir: {msg}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_well_formed_tickets() {
        let t = "0123456789abcdef0123456789ABCDEF";
        assert_eq!(
            ticket(&format!("rustmule-abrir:{t}")).as_deref(),
            Some(&*t.to_ascii_lowercase())
        );
        assert_eq!(
            ticket(&format!("rustmule-abrir://{t}/")).as_deref(),
            Some(&*t.to_ascii_lowercase())
        );
        assert_eq!(ticket("rustmule-abrir:corto"), None);
        assert_eq!(ticket(&format!("rustmule-abrir:{t}&x=1")), None);
        assert_eq!(ticket(&format!("otra:{t}")), None);
        assert_eq!(ticket(&format!("rustmule-abrir:../{}", &t[..29])), None);
    }

    #[test]
    fn reads_the_services_answer() {
        let ok = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{\"action\":\"reveal\",\"path\":\"C:\\\\Users\\\\Public\\\\a b.mkv\"}";
        assert_eq!(
            parse_response(ok).unwrap(),
            ("reveal".into(), PathBuf::from(r"C:\Users\Public\a b.mkv"))
        );
        let used = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n";
        assert!(parse_response(used).unwrap_err().contains("caducado"));
    }

    #[test]
    fn ed2k_links_go_to_the_web_encoded() {
        assert_eq!(
            percent_encode("ed2k://|file|a b&c.mkv|1|0123456789ABCDEF0123456789ABCDEF|/"),
            "ed2k%3A%2F%2F%7Cfile%7Ca%20b%26c.mkv%7C1%7C0123456789ABCDEF0123456789ABCDEF%7C%2F"
        );
    }
}

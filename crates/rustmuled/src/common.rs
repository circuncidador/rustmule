//! Paths and settings files of an installed rustmule, shared by the daemon
//! (service mode) and rustmule-abrir.exe.

// Each program (the daemon, rustmule-abrir.exe) uses its own part.
#![allow(dead_code)]

use std::path::PathBuf;

/// Written by the installer on every installation.
pub(crate) const INSTALLER_ENV: &str = "instalador.env";
/// The user's own settings; never touched by the installer.
pub(crate) const USER_ENV: &str = "rustmule.env";

/// `%ProgramData%\rustmule`: data, settings files and log.
pub(crate) fn data_root() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    base.join("rustmule")
}

/// Where downloads go unless the installer or the user said otherwise:
/// `C:\Users\Public\Downloads\rustmule`, which every user of the computer
/// can open.
pub(crate) fn default_downloads() -> PathBuf {
    let public = std::env::var_os("PUBLIC")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(r"C:\Users\Public"), PathBuf::from);
    public.join("Downloads").join("rustmule")
}

/// `KEY=VALUE` lines; blank lines and `#` comments are skipped, and only
/// rustmule's variables count (a settings file is no way to set PATH).
pub(crate) fn parse_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(|l| l.trim_start_matches('\u{feff}').trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().trim_matches('"').to_owned()))
        .filter(|(k, _)| k.starts_with("RUSTMULE_") || k == "RUST_LOG")
        .collect()
}

/// A variable from the settings files (the user's wins).
pub(crate) fn setting(root: &std::path::Path, key: &str) -> Option<String> {
    [USER_ENV, INSTALLER_ENV].iter().find_map(|name| {
        let text = std::fs::read_to_string(root.join(name)).ok()?;
        parse_env(&text)
            .into_iter()
            .find(|(k, v)| k == key && !v.is_empty())
            .map(|(_, v)| v)
    })
}

/// The port of the installed rustmule's web.
pub(crate) fn web_port(root: &std::path::Path) -> u16 {
    setting(root, "RUSTMULE_API_ADDR")
        .and_then(|a| a.rsplit(':').next()?.parse().ok())
        .unwrap_or(18080)
}

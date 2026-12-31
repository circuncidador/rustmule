//! rustmule as a Windows service, installed by the Windows installer.
//!
//! - `rustmule.exe service install` creates the service, or updates it when
//!   it already exists (every new installation runs it): start with Windows,
//!   the restricted *Local Service* account, restart after a crash. It also
//!   lets that account write in the data and downloads folders.
//! - `rustmule.exe service uninstall` stops and removes it.
//! - `rustmule.exe service run` is what Windows starts.
//!
//! A service has no console and no environment of its own, so its settings
//! come from two files in `%ProgramData%\rustmule`: `instalador.env`, written
//! by the installer on every installation, and `rustmule.env`, the user's,
//! which the installer never touches and which wins. Same `RUSTMULE_*`
//! variables as everywhere else.

// What only the Windows service uses is still compiled (and tested) here.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::Path;

use rustmule_core::Config;

use crate::Vars;
pub(crate) use crate::common::{INSTALLER_ENV, USER_ENV, data_root, default_downloads, parse_env};

/// Name of the service for Windows (`net start rustmule`).
pub(crate) const NAME: &str = "rustmule";
/// The service's log, next to its data.
pub(crate) const LOG_FILE: &str = "rustmule.log";
/// The log starts over beyond this size.
pub(crate) const LOG_MAX: u64 = 5 * 1024 * 1024;

/// The downloads folder chosen in the installer. It is where rustmule
/// starts, not a lock: it can be changed from Configuración.
const INCOMING: &str = "RUSTMULE_INCOMING_DIR";

fn read_env(root: &Path, name: &str) -> Vec<(String, String)> {
    std::fs::read_to_string(root.join(name))
        .map(|t| parse_env(&t))
        .unwrap_or_default()
}

/// The service's variables: the user's file over the installer's. A
/// variable fixes its setting; the installer's downloads folder does not
/// (see [`installer_downloads`]).
pub(crate) fn vars(root: &Path) -> Vars {
    let mut values = read_env(root, USER_ENV);
    values.extend(
        read_env(root, INSTALLER_ENV)
            .into_iter()
            .filter(|(k, _)| k != INCOMING),
    );
    Vars::with(values)
}

/// The downloads folder of an installed rustmule unless Configuración or
/// `rustmule.env` says otherwise: the installer's choice, else the default.
pub(crate) fn installer_downloads(root: &Path) -> std::path::PathBuf {
    read_env(root, INSTALLER_ENV)
        .into_iter()
        .find(|(k, v)| k == INCOMING && !v.is_empty())
        .map_or_else(default_downloads, |(_, v)| v.into())
}

/// Folders of an installed rustmule, for whatever the variables left unset.
pub(crate) fn apply(config: &mut Config, vars: &Vars, root: &Path) {
    let data = root.join("datos");
    if vars.get("RUSTMULE_DATA_DIR").is_none() {
        config.data_dir.clone_from(&data);
    }
    if vars.get(INCOMING).is_none() {
        config.incoming_dir = installer_downloads(root);
    }
    if vars.get("RUSTMULE_TEMP_DIR").is_none() {
        config.temp_dir = data.join("temporales");
    }
}

/// Opens the log for appending, starting over when it has grown too big.
pub(crate) fn open_log(root: &Path) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(root)?;
    let path = root.join(LOG_FILE);
    let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX);
    std::fs::OpenOptions::new()
        .create(true)
        .append(!big)
        .write(true)
        .truncate(big)
        .open(path)
}

/// `rustmule.exe service <install|uninstall|run>`.
pub(crate) fn command(args: &[String]) -> anyhow::Result<()> {
    match args.first().map(String::as_str) {
        Some("install") => windows::install(),
        Some("uninstall") => windows::uninstall(),
        // Same as the service, in this window (to see why it fails), on
        // any system.
        Some("run") if args.get(1).map(String::as_str) == Some("--foreground") => crate::runtime()?
            .block_on(crate::run(
                crate::Mode::Service,
                vars(&data_root()),
                crate::shutdown_signal(),
            )),
        Some("run") => windows::run(),
        _ => anyhow::bail!("uso: rustmule service <install|uninstall|run [--foreground]>"),
    }
}

#[cfg(not(windows))]
mod windows {
    pub(super) fn install() -> anyhow::Result<()> {
        anyhow::bail!("el servicio solo existe en Windows")
    }
    pub(super) fn uninstall() -> anyhow::Result<()> {
        install()
    }
    pub(super) fn run() -> anyhow::Result<()> {
        install()
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::OsString;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use anyhow::Context;
    use windows_service::service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
        ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    use windows_service::{define_windows_service, service_dispatcher};

    use super::{NAME, data_root, vars};
    use crate::Mode;

    /// Local Service: no admin rights, anonymous on the network, can only
    /// write where it is allowed (granted below).
    const ACCOUNT: &str = r"NT AUTHORITY\LocalService";
    /// Its well-known SID, for icacls (works in any Windows language).
    const ACCOUNT_SID: &str = "*S-1-5-19";

    fn info() -> anyhow::Result<ServiceInfo> {
        Ok(ServiceInfo {
            name: OsString::from(NAME),
            display_name: OsString::from("rustmule"),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: std::env::current_exe()
                .context("no se sabe dónde está rustmule.exe")?,
            launch_arguments: vec![OsString::from("service"), OsString::from("run")],
            dependencies: vec![],
            account_name: Some(OsString::from(ACCOUNT)),
            account_password: None,
        })
    }

    /// Lets the service account create and change files in `dir` (and what
    /// is created inside it from now on).
    fn grant(dir: &std::path::Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("no se puede crear {}", dir.display()))?;
        let status = std::process::Command::new("icacls")
            .arg(dir)
            .args(["/grant", &format!("{ACCOUNT_SID}:(OI)(CI)M"), "/Q"])
            .status()
            .context("no se puede ejecutar icacls")?;
        anyhow::ensure!(
            status.success(),
            "icacls no pudo dar permisos en {}",
            dir.display()
        );
        Ok(())
    }

    pub(super) fn install() -> anyhow::Result<()> {
        let root = data_root();
        let v = vars(&root);
        grant(&root)?;
        let downloads = v.get(super::INCOMING).map_or_else(
            || super::installer_downloads(&root),
            std::path::PathBuf::from,
        );
        grant(&downloads)?;

        let manager = ServiceManager::local_computer(
            None::<&str>,
            ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
        )?;
        let access = ServiceAccess::QUERY_CONFIG
            | ServiceAccess::CHANGE_CONFIG
            | ServiceAccess::QUERY_STATUS
            | ServiceAccess::START;
        let info = info()?;
        // A new installation updates the existing service (path, account).
        let service = match manager.open_service(NAME, access) {
            Ok(s) => {
                s.change_config(&info)?;
                s
            }
            Err(_) => manager.create_service(&info, access)?,
        };
        service.set_description(
            "Cliente eD2k y Kad. Su web está en http://127.0.0.1:18080 (acceso «rustmule» del menú Inicio).",
        )?;
        // Started again after a crash: soon, then later, then every 5 min.
        service.update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 3600)),
            reboot_msg: None,
            command: None,
            actions: Some(vec![
                ServiceAction {
                    action_type: ServiceActionType::Restart,
                    delay: Duration::from_secs(10),
                },
                ServiceAction {
                    action_type: ServiceActionType::Restart,
                    delay: Duration::from_secs(60),
                },
                ServiceAction {
                    action_type: ServiceActionType::Restart,
                    delay: Duration::from_secs(300),
                },
            ]),
        })?;
        service.set_failure_actions_on_non_crash_failures(true)?;
        println!("Servicio «{NAME}» instalado. Arráncalo con: net start {NAME}");
        Ok(())
    }

    pub(super) fn uninstall() -> anyhow::Result<()> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let Ok(service) = manager.open_service(
            NAME,
            ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
        ) else {
            println!("El servicio «{NAME}» no estaba instalado.");
            return Ok(());
        };
        if service.query_status()?.current_state != ServiceState::Stopped {
            let _ = service.stop();
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline
                && service.query_status()?.current_state != ServiceState::Stopped
            {
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        service.delete()?;
        println!("Servicio «{NAME}» quitado. Tus datos y descargas siguen en su sitio.");
        Ok(())
    }

    pub(super) fn run() -> anyhow::Result<()> {
        service_dispatcher::start(NAME, ffi_service_main)
            .context("«service run» solo lo arranca Windows (net start rustmule)")
    }

    define_windows_service!(ffi_service_main, service_main);

    fn status(state: ServiceState, code: u32, wait: Duration) -> ServiceStatus {
        ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running {
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: 0,
            wait_hint: wait,
            process_id: None,
        }
    }

    fn service_main(_args: Vec<OsString>) {
        let stop = Arc::new(tokio::sync::Notify::new());
        let notify = Arc::clone(&stop);
        let handler = move |event| match event {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                notify.notify_one();
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        };
        let Ok(handle) = service_control_handler::register(NAME, handler) else {
            return;
        };
        let _ = handle.set_service_status(status(ServiceState::Running, 0, Duration::ZERO));

        let root = data_root();
        let v = vars(&root);
        let stopped = {
            let handle = handle.clone();
            async move {
                stop.notified().await;
                // Saving and closing the router's ports takes a few seconds.
                let _ = handle.set_service_status(status(
                    ServiceState::StopPending,
                    0,
                    Duration::from_secs(20),
                ));
            }
        };
        let result =
            crate::runtime().and_then(|rt| rt.block_on(crate::run(Mode::Service, v, stopped)));
        let code = match &result {
            Ok(()) => 0,
            Err(e) => {
                tracing::error!(error = %format!("{e:#}"), "rustmule stopped with an error");
                1
            }
        };
        let _ = handle.set_service_status(status(ServiceState::Stopped, code, Duration::ZERO));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_files_only_set_rustmule_variables() {
        let text = "\u{feff}# carpeta elegida al instalar\r\nRUSTMULE_INCOMING_DIR=D:\\Pelis\\rustmule\r\n\r\n\
                    RUSTMULE_API_TOKEN = \"mi clave\"\nPATH=C:\\malo\nRUST_LOG=debug\nsin igual\n";
        assert_eq!(
            parse_env(text),
            [
                ("RUSTMULE_INCOMING_DIR".into(), r"D:\Pelis\rustmule".into()),
                ("RUSTMULE_API_TOKEN".into(), "mi clave".into()),
                ("RUST_LOG".into(), "debug".into()),
            ]
        );
    }

    #[test]
    fn the_users_file_wins_over_the_installers() {
        let root = std::env::temp_dir().join(format!("rustmule-svc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join(INSTALLER_ENV),
            "RUSTMULE_INCOMING_DIR=D:\\Instalador\nRUSTMULE_NICK=del-instalador\n",
        )
        .unwrap();
        std::fs::write(root.join(USER_ENV), "RUSTMULE_NICK=mio\n").unwrap();
        let v = vars(&root);
        assert_eq!(v.get("RUSTMULE_NICK").as_deref(), Some("mio"));
        // The installer's folder is where it starts, not a lock.
        assert_eq!(v.get("RUSTMULE_INCOMING_DIR"), None);
        let mut c = Config::from_vars(|k| v.get(k));
        assert!(!c.locked.contains("incomingDir"));
        apply(&mut c, &v, &root);
        assert_eq!(c.incoming_dir, std::path::PathBuf::from(r"D:\Instalador"));
        assert_eq!(c.data_dir, root.join("datos"));
        assert_eq!(c.temp_dir, root.join("datos").join("temporales"));

        // In the user's file it is a lock, as everywhere else.
        std::fs::write(root.join(USER_ENV), "RUSTMULE_INCOMING_DIR=E:\\Mia\n").unwrap();
        let v = vars(&root);
        let mut c = Config::from_vars(|k| v.get(k));
        assert!(c.locked.contains("incomingDir"));
        apply(&mut c, &v, &root);
        assert_eq!(c.incoming_dir, std::path::PathBuf::from(r"E:\Mia"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_log_starts_over_when_too_big() {
        use std::io::Write;
        let root = std::env::temp_dir().join(format!("rustmule-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        open_log(&root).unwrap().write_all(b"hola\n").unwrap();
        open_log(&root).unwrap().write_all(b"adios\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join(LOG_FILE)).unwrap(),
            "hola\nadios\n"
        );
        std::fs::write(
            root.join(LOG_FILE),
            vec![b'x'; usize::try_from(LOG_MAX).unwrap() + 1],
        )
        .unwrap();
        open_log(&root).unwrap().write_all(b"nuevo\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join(LOG_FILE)).unwrap(),
            "nuevo\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

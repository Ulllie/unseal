//! Unseal agent: the app in the menu bar or system tray. Start-up and wiring only; the parts are in `agent`,
//! `browser_socket`, `ctl` and `ui`, the operating system behind `os`.
// no console window; the log goes to a file, see `start_log`
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(all(feature = "insecure-dev", not(debug_assertions)))]
compile_error!("`insecure-dev` weakens every protection and must never be in a release build");

mod agent;
mod browser_socket;
mod browsers;
mod cli;
mod ctl;
#[cfg(feature = "insecure-dev")]
mod dev;
mod ipc;
mod os;
mod ui;

use std::sync::Arc;

use unseal_bw::{BiometricsProvider, Bridge, HostBackend};
use unseal_core::{saved_hw_mode, Approver, BiometricApprover, Storage, UnlockCoordinator};
use unseal_phone::{PhoneApprover, PhoneService};
use unseal_localipc::Endpoint;
use unseal_platform::{words::COMPUTER, BiometricKey, Notifier, OwnerCheck};

/// Unseal cannot work: say so and end.
fn fail(why: impl std::fmt::Display) -> ! {
    tracing::error!(%why, "cannot start");
    os::show_error(&why.to_string());
    std::process::exit(1)
}

/// stderr; on Windows, where an app has none, `unseal.log` in the data folder, started anew when it gets long.
fn start_log() {
    // RUST_LOG only in dev builds: the details of libraries are not made for a program that handles keys
    let filter = if cfg!(feature = "insecure-dev") { tracing_subscriber::EnvFilter::from_default_env().add_directive("info".parse().unwrap()) } else { tracing_subscriber::EnvFilter::new("info") };
    let log = tracing_subscriber::fmt().with_env_filter(filter);
    if !cfg!(windows) {
        return log.with_writer(std::io::stderr).init();
    }
    let dir = unseal_localipc::data_dir();
    let path = dir.join("unseal.log");
    let long = std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000);
    let open = || {
        unseal_platform::files::private_dir(&dir)?;
        std::fs::OpenOptions::new().create(true).write(true).append(!long).truncate(long).open(&path)
    };
    match open() {
        Ok(f) => log.with_ansi(false).with_writer(std::sync::Mutex::new(f)).init(),
        Err(_) => log.with_writer(std::io::stderr).init(),
    }
    std::panic::set_hook(Box::new(|p| tracing::error!("{p}")));
}

fn main() {
    let command = std::env::args().nth(1);
    #[cfg(windows)]
    if command.as_deref().is_some_and(|c| !c.starts_with('-')) {
        os::attach_console();
    }
    match command.as_deref() {
        #[cfg(windows)]
        Some("uninstall") => std::process::exit(cli::uninstall()),
        Some("ctl") => std::process::exit(ctl::client(std::env::args().skip(2).collect())),
        Some("manifests") => std::process::exit(cli::manifests()),
        _ => {}
    }
    os::protect_process();
    let [file_store, keychain_fallback, loopback, fake_touch, dev_unlock, any_browser] =
        ["--insecure-file-store", "--allow-keychain-fallback", "--dev-allow-loopback", "--insecure-fake-touch-id", "--insecure-dev-unlock", "--insecure-any-browser"].map(cli::dev_flag);
    #[cfg(not(feature = "insecure-dev"))]
    let _ = (file_store, fake_touch, dev_unlock);

    start_log();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let _guard = rt.enter();

    let listener = match ipc::Listener::bind(Endpoint::Browser) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // started by the user again: the running one shows its window
            if cli::flag("--background") || ctl::show_running() {
                return;
            }
            fail("Another copy of Unseal is running. Quit it first: its icon has a menu.")
        }
        Err(e) => fail(e),
    };
    let backend = HostBackend::new();
    let dir = unseal_localipc::data_dir();

    // --- secrets: the store of the system unless the explicit INSECURE dev flag is given
    #[allow(unused_mut)]
    let (mut keys, mut store_desc) = os::key_store(&dir).unwrap_or_else(|e| fail(e));
    #[cfg(feature = "insecure-dev")]
    if file_store {
        tracing::warn!("INSECURE DEV: secrets in plain files, not in the key store of the system");
        (keys, store_desc) = (Arc::new(unseal_platform::FileStore::new(dir.join("keys-INSECURE")).expect("file store")), "INSECURE dev file store");
    }
    // --- the key of this computer: in its security chip, or an explicit, loudly reported fallback
    let (hw, hw_desc) = os::hardware_key(saved_hw_mode(&dir).as_deref(), keychain_fallback).unwrap_or_else(|e| fail(e));
    tracing::info!(key_binding = %hw_desc, secrets = store_desc, "key binding mode");

    #[allow(unused_mut)]
    let (mut bio, mut owner): (Option<Arc<dyn BiometricKey>>, Arc<dyn OwnerCheck>) = (os::biometrics(), Arc::new(os::OwnerDialog));
    #[cfg(feature = "insecure-dev")]
    if fake_touch {
        tracing::warn!("INSECURE DEV: fake biometrics and owner check");
        bio = Some(Arc::new(dev::FakeBiometrics));
        owner = Arc::new(dev::FakeBiometrics);
    }
    let mut storage = Storage::open(dir, keys, hw).unwrap_or_else(|e| fail(e));
    if let Some(bio) = bio {
        storage = storage.with_biometrics(bio);
    }
    let storage = Arc::new(storage);
    if let Err(e) = storage.identity(&os::computer_name().unwrap_or_else(|| COMPUTER.into())) {
        fail(e);
    }
    let notifier: Arc<dyn Notifier> = Arc::new(os::Notifications);
    let phone = PhoneService::new(storage.clone(), Arc::new(os::DnsSd), notifier, loopback);
    let mut approvers: Vec<Arc<dyn Approver>> = vec![Arc::new(PhoneApprover::new(phone.clone()))];
    if let Some(a) = BiometricApprover::new(storage.clone()) {
        approvers.push(Arc::new(a));
    }
    let coordinator = Arc::new(UnlockCoordinator::new(storage.clone(), approvers, owner));
    let agent = agent::Agent::new(storage, coordinator, phone, hw_desc, store_desc);

    #[allow(unused_mut)]
    let mut provider: Arc<dyn BiometricsProvider> = agent.clone();
    #[cfg(feature = "insecure-dev")]
    if dev_unlock {
        tracing::warn!("INSECURE DEV UNLOCK ENABLED: fixed key, no phone");
        provider = Arc::new(dev::DevProvider { key: cli::arg("--dev-key").expect("--dev-key"), delay_ms: cli::arg("--dev-delay-ms").and_then(|s| s.parse().ok()).unwrap_or(0) });
    }

    rt.block_on(async {
        Bridge::start(backend.clone(), provider.clone(), format!("unseal/{}", env!("CARGO_PKG_VERSION"))).await.map(|b| Box::leak(Box::new(b))).expect("bridge");
    });
    let ag = agent.clone();
    rt.spawn(ctl::serve(ag));
    rt.spawn(browser_socket::serve(listener, backend, provider, any_browser));
    tracing::info!(at = %Endpoint::Browser.address().display(), "agent ready");

    #[cfg(feature = "insecure-dev")]
    if let Some(dir) = cli::arg("--ui-shots") {
        return ui::shots(agent, rt.handle().clone(), dir.into());
    }
    if cli::flag("--headless") {
        rt.block_on(async { let _ = tokio::signal::ctrl_c().await; });
        return;
    }
    browsers::repair();
    if browsers::installed() && os::login_item::is_enabled() {
        os::login_item::set_enabled(true); // with the present place
    }
    if let Err(e) = ui::run(agent, rt.handle().clone()) {
        fail(e);
    }
}

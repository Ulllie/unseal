//! Unseal agent: the menu bar app. Start-up and wiring only; the parts are in `agent`, `browser_socket`, `ctl` and `ui`.
#[cfg(all(feature = "insecure-dev", not(debug_assertions)))]
compile_error!("`insecure-dev` weakens every protection and must never be in a release build");

mod agent;
mod browser_socket;
mod cli;
mod ctl;
#[cfg(feature = "insecure-dev")]
mod dev;
#[cfg(target_os = "macos")]
mod ui;

use std::sync::Arc;

use unseal_bw::{BiometricsProvider, Bridge, HostBackend};
use unseal_core::{Approver, BiometricApprover, Storage, UnlockCoordinator};
use unseal_phone::{PhoneApprover, PhoneService};
use unseal_platform::{BiometricKey, HardwareKey, Notifier, OwnerCheck, SecureKeyStore};
use unseal_platform_macos::{DnsSd, KeychainStore, MacOwner, OsaNotifier, TouchIdKey};

fn computer_name() -> String {
    std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Mac".into())
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("ctl") {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        std::process::exit(rt.block_on(ctl::client(std::env::args().skip(2).collect())));
    }
    if std::env::args().nth(1).as_deref() == Some("manifests") {
        std::process::exit(cli::manifests());
    }
    // RUST_LOG only in dev builds: the details of libraries are not made for a program that handles keys
    let filter = if cfg!(feature = "insecure-dev") { tracing_subscriber::EnvFilter::from_default_env().add_directive("info".parse().unwrap()) } else { tracing_subscriber::EnvFilter::new("info") };
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &libc::rlimit { rlim_cur: 0, rlim_max: 0 }) };

    let [file_store, keychain_fallback, loopback, fake_touch, dev_unlock, any_browser] =
        ["--insecure-file-store", "--allow-keychain-fallback", "--dev-allow-loopback", "--insecure-fake-touch-id", "--insecure-dev-unlock", "--insecure-any-browser"].map(cli::dev_flag);
    #[cfg(not(feature = "insecure-dev"))]
    let _ = (file_store, fake_touch, dev_unlock);

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let _guard = rt.enter();

    let listener = match browser_socket::bind() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("unseal-agent: {e}");
            std::process::exit(1);
        }
    };
    let backend = HostBackend::new();
    let dir = unseal_localipc::data_dir();

    // --- secrets store: Keychain unless the explicit INSECURE dev flag is given
    #[allow(unused_mut)]
    let (mut keys, mut store_desc): (Arc<dyn SecureKeyStore>, &'static str) = (Arc::new(KeychainStore::default()), "macOS Keychain (file-based)");
    #[cfg(feature = "insecure-dev")]
    if file_store {
        tracing::warn!("INSECURE DEV: secrets in plain files, not in the Keychain");
        (keys, store_desc) = (Arc::new(unseal_platform_macos::FileStore::new(dir.join("keys-INSECURE")).expect("file store")), "INSECURE dev file store");
    }
    // --- Mac key binding: Secure Enclave, or an explicit, loudly reported fallback
    let (hw, hw_desc) = unseal_platform_macos::select_hardware_key(keychain_fallback);
    tracing::info!(mac_key_binding = %hw_desc, secrets = store_desc, "key binding mode");
    let hw: Arc<dyn HardwareKey> = Arc::from(hw);

    #[allow(unused_mut)]
    let (mut bio, mut owner): (Arc<dyn BiometricKey>, Arc<dyn OwnerCheck>) = (Arc::new(TouchIdKey), Arc::new(MacOwner));
    #[cfg(feature = "insecure-dev")]
    if fake_touch {
        tracing::warn!("INSECURE DEV: fake Touch ID and owner check");
        (bio, owner) = (Arc::new(dev::FakeTouchId), Arc::new(dev::FakeTouchId));
    }
    let storage = Arc::new(Storage::open(dir.clone(), keys, hw).expect("storage").with_biometrics(bio));
    if let Err(e) = storage.identity(&computer_name()) {
        eprintln!("unseal-agent: {e}");
        std::process::exit(1);
    }
    let notifier: Arc<dyn Notifier> = Arc::new(OsaNotifier);
    let phone = PhoneService::new(storage.clone(), Arc::new(DnsSd), notifier, loopback);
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
    tracing::info!(socket = %unseal_localipc::socket_path().display(), "agent ready");

    if cli::flag("--headless") {
        rt.block_on(async { let _ = tokio::signal::ctrl_c().await; });
        return;
    }
    #[cfg(target_os = "macos")]
    ui::run(agent, rt.handle().clone());
}

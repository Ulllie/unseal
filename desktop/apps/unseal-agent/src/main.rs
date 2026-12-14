#[cfg(all(feature = "insecure-dev", not(debug_assertions)))]
compile_error!("`insecure-dev` weakens every protection and must never be in a release build");

mod core;
mod ctl;
mod server;
#[cfg(target_os = "macos")]
mod ui;
#[cfg(target_os = "macos")]
mod welcome;

use std::sync::Arc;

use unseal_bw::{BiometricsProvider, Bridge, HostBackend};
use unseal_core::{Approver, BiometricApprover, Storage, UnlockCoordinator};
use unseal_phone::{PhoneApprover, PhoneService};
use unseal_platform::{BiometricKey, HardwareKey, Notifier, OwnerCheck, SecureKeyStore};
use unseal_platform_macos::{DnsSd, KeychainStore, MacOwner, OsaNotifier, TouchIdKey};

#[cfg(feature = "insecure-dev")]
mod dev {
    use unseal_bw::{BiometricsProvider, BiometricsStatus, RequestCtx, SyncEvent};
    use zeroize::Zeroizing;
    use unseal_platform::{BiometricKey, BiometricState, HardwareKey, OwnerCheck, PlatformError};
    use unseal_platform_macos::KeychainFallbackKey;

    /// DEV ONLY (feature `insecure-dev` + explicit flag): software key, every prompt is "touched" after 300 ms.
    pub struct FakeTouchId;
    impl BiometricKey for FakeTouchId {
        fn state(&self) -> BiometricState {
            BiometricState::Ready
        }
        fn enrolled_set(&self) -> Option<Vec<u8>> {
            Some(vec![1])
        }
        fn create(&self) -> Result<(Vec<u8>, Vec<u8>), PlatformError> {
            KeychainFallbackKey.create()
        }
        fn ecdh(&self, handle: &[u8], peer_pub: &[u8], reason: &str, _prompt: u64) -> Result<Zeroizing<[u8; 32]>, PlatformError> {
            tracing::warn!(reason, "fake Touch ID: confirmed");
            std::thread::sleep(std::time::Duration::from_millis(300));
            KeychainFallbackKey.ecdh(handle, peer_pub)
        }
        fn cancel(&self, _prompt: u64) {}
    }

    impl OwnerCheck for FakeTouchId {
        fn confirm(&self, reason: &str) -> Result<(), PlatformError> {
            tracing::warn!(reason, "fake owner check: confirmed");
            Ok(())
        }
    }

    /// DEV ONLY (feature `insecure-dev` + explicit flag): fixed key after a delay, no phone.
    pub struct DevProvider {
        pub key: String,
        pub delay_ms: u64,
    }
    #[async_trait::async_trait]
    impl BiometricsProvider for DevProvider {
        async fn status(&self, _u: &str, _c: RequestCtx) -> BiometricsStatus {
            BiometricsStatus::Available
        }
        async fn unlock(&self, _u: &str, _c: RequestCtx) -> Option<Zeroizing<String>> {
            tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)).await;
            Some(Zeroizing::new(self.key.clone()))
        }
        async fn on_sync(&self, e: SyncEvent) {
            tracing::info!(user = %e.user_id, "dev: sync received (key dropped)");
        }
    }
}

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1).cloned())
}
fn flag(name: &str) -> bool {
    std::env::args().any(|x| x == name)
}

/// Flags that weaken protection: unknown to builds without `insecure-dev`.
fn dev_flag(name: &str) -> bool {
    let given = flag(name);
    if given && !cfg!(feature = "insecure-dev") {
        eprintln!("unseal-agent: {name} does not exist in this build");
        std::process::exit(2);
    }
    given
}

fn computer_name() -> String {
    std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Mac".into())
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("ctl") {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        std::process::exit(rt.block_on(ctl::client(std::env::args().skip(2).collect())));
    }
    if std::env::args().nth(1).as_deref() == Some("manifests") {
        std::process::exit(manifests_cmd());
    }
    // RUST_LOG only in dev builds: the details of libraries are not made for a program that handles keys
    let filter = if cfg!(feature = "insecure-dev") { tracing_subscriber::EnvFilter::from_default_env().add_directive("info".parse().unwrap()) } else { tracing_subscriber::EnvFilter::new("info") };
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &libc::rlimit { rlim_cur: 0, rlim_max: 0 }) };

    let [file_store, keychain_fallback, loopback, fake_touch, dev_unlock, any_browser] =
        ["--insecure-file-store", "--allow-keychain-fallback", "--dev-allow-loopback", "--insecure-fake-touch-id", "--insecure-dev-unlock", "--insecure-any-browser"].map(dev_flag);
    #[cfg(not(feature = "insecure-dev"))]
    let _ = (file_store, fake_touch, dev_unlock);

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let _guard = rt.enter();

    let listener = match server::bind() {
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
    let agent = core::Agent::new(storage, coordinator, phone, hw_desc, store_desc);

    #[allow(unused_mut)]
    let mut provider: Arc<dyn BiometricsProvider> = agent.clone();
    #[cfg(feature = "insecure-dev")]
    if dev_unlock {
        tracing::warn!("INSECURE DEV UNLOCK ENABLED: fixed key, no phone");
        provider = Arc::new(dev::DevProvider { key: arg("--dev-key").expect("--dev-key"), delay_ms: arg("--dev-delay-ms").and_then(|s| s.parse().ok()).unwrap_or(0) });
    }
    let _ = arg;

    rt.block_on(async {
        Bridge::start(backend.clone(), provider.clone(), format!("unseal/{}", env!("CARGO_PKG_VERSION"))).await.map(|b| Box::leak(Box::new(b))).expect("bridge");
    });
    let ag = agent.clone();
    rt.spawn(ctl::serve(ag));
    rt.spawn(server::serve(listener, backend, provider, any_browser));
    tracing::info!(socket = %unseal_localipc::socket_path().display(), "agent ready");

    if flag("--headless") {
        rt.block_on(async { let _ = tokio::signal::ctrl_c().await; });
        return;
    }
    #[cfg(target_os = "macos")]
    ui::run(agent, rt.handle().clone());
}

/// `unseal-agent manifests plan|install|rollback [--home DIR] [--host PATH] [--overwrite-foreign] [--write]`
/// Dry-run by default; `install` writes only with `--write` (the UI/user must confirm first).
fn manifests_cmd() -> i32 {
    use unseal_manifests as m;
    let sub = std::env::args().nth(2).unwrap_or_default();
    let home = std::path::PathBuf::from(arg("--home").or_else(|| std::env::var("HOME").ok()).unwrap_or_default());
    let host = std::path::PathBuf::from(arg("--host").unwrap_or_else(|| "/Applications/Unseal.app/Contents/MacOS/unseal-nm-host".into()));
    let backups = unseal_localipc::data_dir().join("manifest-backups");
    let targets = m::macos_targets(&home);
    match sub.as_str() {
        "plan" => {
            for (t, a) in m::plan(&targets, &host) {
                println!("{:8} {:?}  {}", t.id, a, m::file_of(&t).display());
            }
            0
        }
        "install" => {
            if !flag("--write") {
                println!("dry run (add --write to modify {}):", home.display());
                for (t, a) in m::plan(&targets, &host) {
                    println!("{:8} {:?}  {}", t.id, a, m::file_of(&t).display());
                }
                return 0;
            }
            match m::install(&targets, &host, &backups, flag("--overwrite-foreign")) {
                Ok(d) => { for (id, a) in d { println!("{id}: {a:?}"); } 0 }
                Err(e) => { eprintln!("{e}"); 1 }
            }
        }
        "rollback" => match m::rollback(&backups) { Ok(n) => { println!("restored {n} manifest(s)"); 0 } Err(e) => { eprintln!("{e}"); 1 } },
        _ => { eprintln!("usage: unseal-agent manifests plan|install|rollback"); 2 }
    }
}

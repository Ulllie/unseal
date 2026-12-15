//! Stand-ins for the sensor and the phone. Compiled only with the feature `insecure-dev`, for the e2e scripts.
use unseal_bw::{BiometricsProvider, BiometricsStatus, RequestCtx, SyncEvent};
use zeroize::Zeroizing;
use unseal_platform::{BiometricKey, BiometricState, HardwareKey, HardwareKeyMode, OwnerCheck, PlatformError, SoftwareKey};

const KEY: SoftwareKey = SoftwareKey(HardwareKeyMode::KeychainFallback);

/// DEV ONLY (feature `insecure-dev` + explicit flag): software key, every prompt is "touched" after 300 ms.
pub struct FakeBiometrics;
impl BiometricKey for FakeBiometrics {
    fn state(&self) -> BiometricState {
        BiometricState::Ready
    }
    fn enrolled_set(&self) -> Option<Vec<u8>> {
        Some(vec![1])
    }
    fn create(&self) -> Result<(Vec<u8>, Vec<u8>), PlatformError> {
        KEY.create()
    }
    fn ecdh(&self, handle: &[u8], peer_pub: &[u8], reason: &str, _prompt: u64) -> Result<Zeroizing<[u8; 32]>, PlatformError> {
        tracing::warn!(reason, "fake biometrics: confirmed");
        std::thread::sleep(std::time::Duration::from_millis(300));
        KEY.ecdh(handle, peer_pub)
    }
    fn cancel(&self, _prompt: u64) {}
}

impl OwnerCheck for FakeBiometrics {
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

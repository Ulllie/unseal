//! Agent core: wires coordinator, phone service and bridge provider; control surface shared by menu and `ctl`.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use unseal_bw::{BiometricsProvider, BiometricsStatus, RequestCtx, SyncEvent, SyncState};
use unseal_core::{short_account, ApproverKind, Enrollment, NewOwner, StatusKind, Storage, UnlockCoordinator};
use unseal_phone::{PairingControl, PairingSession, PhoneService};
use zeroize::Zeroizing;

pub struct Agent {
    pub storage: Arc<Storage>,
    pub coordinator: Arc<UnlockCoordinator>,
    pub phone: Arc<PhoneService>,
    pub hw_description: String,
    pub store_description: &'static str,
    hosts: Mutex<HashMap<i32, String>>,
    /// Names of the browsers whose extension is connected right now.
    browsers: tokio::sync::watch::Sender<Vec<String>>,
    pub pairing: Mutex<Option<PairingControl>>,
}

impl Agent {
    pub fn new(storage: Arc<Storage>, coordinator: Arc<UnlockCoordinator>, phone: Arc<PhoneService>, hw_description: String, store_description: &'static str) -> Arc<Self> {
        Arc::new(Self { storage, coordinator, phone, hw_description, store_description, hosts: Mutex::new(HashMap::new()), browsers: tokio::sync::watch::channel(vec![]).0, pairing: Mutex::new(None) })
    }

    pub fn status_line(&self) -> String {
        let method = match self.storage.method() {
            None => return "choose how to unlock to finish setup".into(),
            Some(ApproverKind::LocalBiometric) => "Touch ID".to_string(),
            Some(ApproverKind::Phone) => match self.storage.load_pairing() {
                Ok(Some(p)) => format!("phone \"{}\"", p.name),
                _ => return "the paired phone cannot be read".into(),
            },
        };
        let accounts = self.storage.vault_list().len();
        if accounts == 0 {
            return format!("{method} | unlock the Bitwarden extension to finish setup");
        }
        let enroll = self.coordinator.enrollment_remaining().map(|_| " | waiting for an account".to_string()).unwrap_or_default();
        format!("{method} | {accounts} account(s){enroll}")
    }

    /// "iPhone “Anna’s iPhone”"
    pub fn phone_name(&self) -> String {
        self.storage.load_pairing().ok().flatten().map(|p| format!("iPhone \u{201c}{}\u{201d}", p.name)).unwrap_or_else(|| "your iPhone".into())
    }

    pub fn about(&self) -> String {
        format!("Unseal {} | Mac key binding: {} | secrets: {} | license GPL-3.0-only", env!("CARGO_PKG_VERSION"), self.hw_description, self.store_description)
    }

    pub async fn start_pairing(&self) -> Result<PairingSession, String> {
        self.cancel_pairing(); // at most one QR is valid
        let s = self.phone.start_pairing(self.coordinator.clone()).await?;
        self.coordinator.reset_offers();
        *self.pairing.lock().unwrap() = Some(s.control.clone());
        Ok(s)
    }

    /// Use Touch ID from now on. Asks for approval, see `UnlockCoordinator::change_owner`.
    pub async fn choose_touch_id(&self) -> Result<(), String> {
        self.coordinator.change_owner(NewOwner::TouchId).await
    }

    /// Back to the phone that is already paired.
    pub async fn choose_paired_phone(&self) -> Result<(), String> {
        self.coordinator.change_owner(NewOwner::PairedPhone).await
    }

    /// The user says the phone shows `sas`, the code that was on this screen.
    pub fn confirm_pairing(&self, sas: &str) -> bool {
        self.pairing.lock().unwrap().as_ref().is_some_and(|c| c.confirm(sas))
    }

    pub fn cancel_pairing(&self) {
        if let Some(c) = self.pairing.lock().unwrap().take() {
            c.cancel();
        }
    }

    pub fn browsers(&self) -> tokio::sync::watch::Receiver<Vec<String>> {
        self.browsers.subscribe()
    }

    fn browser_of(&self, host_id: i32) -> String {
        self.hosts.lock().unwrap().get(&host_id).cloned().unwrap_or_else(|| "Browser".into())
    }

    fn publish_browsers(&self) {
        let mut names: Vec<String> = self.hosts.lock().unwrap().values().cloned().collect();
        names.sort();
        names.dedup();
        self.browsers.send_replace(names);
    }

    pub fn open_enrollment(&self) {
        self.coordinator.open_enrollment();
    }

    /// Dev: manual import (variant B). Key arrives from a protected field / stdin, never argv.
    #[cfg(feature = "insecure-dev")]
    pub fn import_key(&self, user_id: &str, key: Zeroizing<String>) -> bool {
        self.coordinator.offer_key(user_id, key, "", true) == Enrollment::Enrolled
    }

    #[cfg(feature = "insecure-dev")]
    pub fn unpair(&self) -> Result<(), String> {
        self.withdraw();
        self.coordinator.reset_offers();
        self.storage.clear_pairing().map_err(|e| e.to_string())
    }

    /// Take everything off the screen before deleting what it is about.
    pub fn withdraw(&self) {
        self.cancel_pairing();
        self.coordinator.cancel_requests();
    }

    pub fn turn_off(&self) -> Result<(), String> {
        self.withdraw();
        self.coordinator.reset_offers();
        self.storage.turn_off().map_err(|e| e.to_string())
    }

    #[cfg(feature = "insecure-dev")]
    pub fn forget_all(&self) -> Result<(), String> {
        self.withdraw();
        self.storage.forget_all().map_err(|e| e.to_string())
    }
}

#[async_trait::async_trait]
impl BiometricsProvider for Agent {
    async fn status(&self, user_id: &str, _ctx: RequestCtx) -> BiometricsStatus {
        match self.coordinator.status(user_id) {
            StatusKind::Available => BiometricsStatus::Available,
            StatusKind::HardwareUnavailable => BiometricsStatus::HardwareUnavailable,
            StatusKind::NotEnabled => BiometricsStatus::NotEnabled,
        }
    }

    async fn unlock(&self, user_id: &str, ctx: RequestCtx) -> Option<Zeroizing<String>> {
        let browser = self.browser_of(ctx.host_id);
        let label = short_account(user_id);
        self.coordinator.unlock(ctx.host_id, user_id, &browser, &label).await
    }

    async fn on_sync(&self, e: SyncEvent) {
        match e.state {
            SyncState::Unlocked(key) => {
                // Saved only with the user's consent; the open key itself is zeroized in offer_key.
                match self.coordinator.offer_key(&e.user_id, key, &self.browser_of(e.ctx.host_id), false) {
                    Enrollment::Enrolled => tracing::info!(user = %e.user_id, "account enrolled via shared-unlock sync"),
                    Enrollment::Offered => tracing::info!(user = %e.user_id, "new account: asking the user"),
                    Enrollment::Dropped => {}
                }
            }
            SyncState::Locked => {}
        }
    }

    async fn on_host_connected(&self, id: i32, name: String) {
        self.hosts.lock().unwrap().insert(id, name);
        self.publish_browsers();
    }

    async fn on_host_disconnected(&self, id: i32) {
        self.coordinator.cancel_conn(id);
        self.hosts.lock().unwrap().remove(&id);
        self.publish_browsers();
    }
}

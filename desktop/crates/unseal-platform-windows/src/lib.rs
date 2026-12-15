//! Windows: the key of the computer in the TPM, secrets encrypted by DPAPI, the owner check with Windows Hello or
//! the password, mDNS of the system. The public names are the same in every platform crate.
//!
//! What Windows does not give: programs of the same user are not separated from each other. Any of them can read the
//! secrets here and use the key in the TPM. The share of the phone is what keeps the saved key closed.
#![cfg(windows)]
mod dnssd;
mod dpapi;
pub mod login_item;
mod notify;
mod owner;
mod peer;
mod pipe;
mod tpm;

use std::{path::Path, sync::Arc};

use unseal_platform::{BiometricKey, HardwareKey, HardwareKeyMode, PlatformError, SecureKeyStore, SoftwareKey};
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{
        System::{
            Console::{AttachConsole, ATTACH_PARENT_PROCESS},
            ErrorReporting::{WerSetFlags, WER_FAULT_REPORTING_FLAG_NOHEAP},
            SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW},
        },
        UI::WindowsAndMessaging::{MessageBoxW, SystemParametersInfoW, MB_ICONERROR, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS},
    },
};

pub use dnssd::DnsSd;
pub use dpapi::DpapiStore;
pub use notify::Notifications;
pub use owner::OwnerDialog;
pub use peer::{browser_behind, Peer};
pub use pipe::{pipe_client, OnlyThisUser};
pub use tpm::TpmKey;

fn other(e: impl std::fmt::Display) -> PlatformError {
    PlatformError::Other(e.to_string())
}

/// Where the secrets are, and what to call that place in About.
pub fn key_store(dir: &Path) -> Result<(Arc<dyn SecureKeyStore>, &'static str), PlatformError> {
    Ok((Arc::new(DpapiStore::new(dir.join("keys"))?), "encrypted by Windows for this user (DPAPI)"))
}

/// The key of this PC and how it is bound: the TPM, or a software key on a PC without a usable one. About says
/// which. `saved_mode`: an existing installation keeps what it has, whatever the TPM does today.
pub fn hardware_key(saved_mode: Option<&str>, _allow_fallback: bool) -> Result<(Arc<dyn HardwareKey>, String), PlatformError> {
    let software = |why: String| {
        tracing::warn!(reason = why, "the key of this PC is not in a TPM (weaker binding to this PC)");
        Ok((Arc::new(SoftwareKey(HardwareKeyMode::DpapiFallback)) as Arc<dyn HardwareKey>, format!("software key encrypted by Windows ({why})")))
    };
    if saved_mode == Some(HardwareKeyMode::DpapiFallback.as_str()) {
        return software("chosen when Unseal was set up".into());
    }
    match TpmKey::probe() {
        Ok(()) => Ok((Arc::new(TpmKey), "TPM".into())),
        Err(e) if saved_mode.is_none() => software(format!("TPM: {e}")),
        Err(e) => Err(PlatformError::Unavailable(format!("the TPM of this PC, which has the key of Unseal, does not work now: {e}"))),
    }
}

/// `None`: unlocking with Windows Hello is in development.
pub fn biometrics() -> Option<Arc<dyn BiometricKey>> {
    None
}

/// Unseal is being removed: takes back the entries in the registry, and with `data` every secret of this user.
pub fn forget_user(dir: &Path, data: bool) -> Result<(), PlatformError> {
    login_item::set_enabled(false);
    notify::forget();
    if !data || !dir.exists() {
        return Ok(());
    }
    if let Some(key) = DpapiStore::new(dir.join("keys"))?.get("m_se_handle").ok().flatten() {
        // only ours; a software key is no name in the TPM
        if key.starts_with(b"unseal-") {
            TpmKey::delete(&key);
        }
    }
    std::fs::remove_dir_all(dir).map_err(other)
}

pub fn computer_name() -> Option<String> {
    let mut len = 0;
    // SAFETY: the first call only asks for the length, the second gets a buffer of that length.
    unsafe {
        let _ = GetComputerNameExW(ComputerNamePhysicalDnsHostname, None, &mut len);
        let mut buf = vec![0u16; len as usize + 1];
        len = buf.len() as u32;
        GetComputerNameExW(ComputerNamePhysicalDnsHostname, Some(PWSTR(buf.as_mut_ptr())), &mut len).ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize])).filter(|s| !s.is_empty())
    }
}

/// No heap of this process in crash reports.
pub fn protect_process() {
    // SAFETY: changes a flag of this process.
    let _ = unsafe { WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP) };
}

/// A Windows app has no console. `ctl` and `manifests` write to the one they were started from.
pub fn attach_console() {
    // SAFETY: no pointers; fails if there is none.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// "Animation effects" is off in the accessibility settings.
pub fn reduce_motion() -> bool {
    let mut on = windows::core::BOOL(1);
    // SAFETY: the setting is a BOOL, written to a local.
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    !on.as_bool()
}

/// Unseal cannot start. Nobody sees stderr of a Windows app.
pub fn show_error(text: &str) {
    // SAFETY: both strings live during the call.
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Unseal"), MB_ICONERROR) };
}

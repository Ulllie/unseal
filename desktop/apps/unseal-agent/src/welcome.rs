//! The "how do you want to unlock?" view (SwiftUI, `swift/Welcome.swift`).
use std::{ffi::c_void, sync::OnceLock};

use objc2::{rc::Retained, MainThreadMarker};
use objc2_app_kit::NSView;
use unseal_core::ApproverKind;
use unseal_platform::{BiometricKey, BiometricState};

extern "C" {
    fn unseal_welcome_view(current: i32, phone_paired: bool, sensor: extern "C" fn() -> i32, choose: extern "C" fn(i32)) -> *mut c_void;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Choice {
    Close,
    TouchId,
    PairedPhone,
    PairPhone,
}

static SENSOR: OnceLock<std::sync::Arc<dyn BiometricKey>> = OnceLock::new();

extern "C" fn sensor() -> i32 {
    match SENSOR.get().map(|s| s.state()) {
        Some(BiometricState::Ready) => 0,
        Some(BiometricState::NoSensor) | None => 1,
        Some(BiometricState::NotEnrolled) => 2,
        Some(BiometricState::Unavailable) => 3,
    }
}

extern "C" fn choose(raw: i32) {
    super::ui::chosen(match raw {
        1 => Choice::TouchId,
        2 => Choice::PairedPhone,
        3 => Choice::PairPhone,
        _ => Choice::Close,
    });
}

pub fn view(storage: &unseal_core::Storage, _mtm: MainThreadMarker) -> Retained<NSView> {
    if let Some(b) = &storage.bio {
        let _ = SENSOR.set(b.clone());
    }
    let current = match storage.method() {
        None => 0,
        Some(ApproverKind::LocalBiometric) => 1,
        Some(ApproverKind::Phone) => 2,
    };
    let paired = matches!(storage.load_pairing(), Ok(Some(_)));
    // SAFETY: called on the main thread; returns a +1 retained NSView.
    unsafe { Retained::from_raw(unseal_welcome_view(current, paired, sensor, choose).cast()).expect("welcome view") }
}

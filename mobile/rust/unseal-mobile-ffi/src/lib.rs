//! Thin wrapper: links `unseal-proto` (with its UniFFI attributes) into one static library and completes
//! the scaffolding. All protocol logic is in `unseal-proto`.

uniffi::setup_scaffolding!();

// Makes sure the symbols of unseal-proto end up in the library.
pub use unseal_proto::*;

/// Version of this wrapper (diagnostics).
#[uniffi::export]
pub fn mobile_ffi_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

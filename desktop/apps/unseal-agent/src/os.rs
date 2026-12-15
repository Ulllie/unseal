//! The operating system. Every platform crate has the same public names, so this is the only place that knows
//! which ones there are. A new system needs its crate, a line here and its words in `unseal_platform::words`.
#[cfg(target_os = "macos")]
pub use unseal_platform_macos::*;
#[cfg(target_os = "windows")]
pub use unseal_platform_windows::*;

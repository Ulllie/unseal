//! Which browsers know Unseal. They find `unseal-nm-host` through a manifest, see `unseal_manifests`.
use std::path::PathBuf;

use unseal_manifests::{self as m, State, Target};

pub fn host_path() -> PathBuf {
    std::env::current_exe().unwrap_or_default().with_file_name(format!("unseal-nm-host{}", std::env::consts::EXE_SUFFIX))
}

pub fn backup_dir() -> PathBuf {
    unseal_localipc::data_dir().join("manifest-backups")
}

pub fn targets() -> Vec<Target> {
    m::targets(&unseal_localipc::data_dir().join("manifests"))
}

fn any(wanted: impl Fn(&State) -> bool) -> bool {
    targets().iter().any(|t| wanted(&m::inspect(t, &host_path())))
}

/// At least one browser would start Unseal.
pub fn connected() -> bool {
    any(|s| *s == State::Ours)
}

/// A browser works with another program now, usually the desktop app of Bitwarden.
pub fn foreign() -> bool {
    any(|s| matches!(s, State::Foreign(_)))
}

/// After the user has agreed. What was there is kept, see `m::rollback`.
pub fn connect() -> Result<(), String> {
    let host = host_path();
    if !host.exists() {
        return Err(format!("{} is missing.", host.display()));
    }
    m::install(&targets(), &host, &backup_dir(), true).map(|_| ()).map_err(|e| e.to_string())
}

/// Was this copy put into Program Files by the installer? It goes before any other copy on the PC.
pub fn installed() -> bool {
    let folder = std::env::var_os("ProgramFiles").filter(|_| cfg!(windows));
    folder.is_some_and(|f| host_path().starts_with(f))
}

/// The app has been moved or installed: manifests the user agreed to still lead to the old place.
pub fn repair() {
    let host = host_path();
    let stale: Vec<Target> = targets().into_iter().filter(|t| m::points_to_missing_host(t) || (installed() && m::points_elsewhere(t, &host))).collect();
    if host.exists() && !stale.is_empty() {
        match m::install(&stale, &host, &backup_dir(), false) {
            Ok(_) => tracing::info!("the browsers know the new place of Unseal"),
            Err(e) => tracing::warn!(error = %e, "the browsers look for Unseal in its old place"),
        }
    }
}

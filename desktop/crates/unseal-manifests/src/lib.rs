//! Installer for `com.8bit.bitwarden.json` in browser NativeMessagingHosts directories.
//!
//! Safety rules: `plan()` never touches disk. `install()` takes a *foreign* manifest (e.g. Bitwarden
//! Desktop) into a backup first and records it in `state.json`; `rollback()` restores it. Nothing
//! here runs automatically: callers must ask the user.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const HOST_NAME: &str = "com.8bit.bitwarden";
pub const DESCRIPTION: &str = "Unseal - biometric unlock bridge";
pub const CHROME_IDS: [&str; 4] = ["nngceckbapebfimnlniiiahkandclblb", "hccnnhgbibccigepcmlgppchkpfdophk", "jbkfoedolllekgbhcbcoahefnbanhhlh", "ccnckbpmaceehanjmeomladnmlffdjgn"];
pub const FIREFOX_ID: &str = "{446900e4-71c2-419f-a6a7-df9c091e268b}";

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("io: {0}")]
    Io(String),
    #[error("{0}")]
    Other(String),
}
impl From<std::io::Error> for ManifestError {
    fn from(e: std::io::Error) -> Self {
        ManifestError::Io(e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Family {
    Chromium,
    Firefox,
}

#[derive(Clone, Debug)]
pub struct Target {
    pub id: &'static str,
    pub name: &'static str,
    pub family: Family,
    /// the NativeMessagingHosts directory
    pub dir: PathBuf,
}

/// Known macOS targets under `home` (tests pass a temp dir). Zen reads the Mozilla directory
/// (Firefox forks hard-code it on macOS); to be confirmed in the live test.
pub fn macos_targets(home: &Path) -> Vec<Target> {
    let a = home.join("Library/Application Support");
    vec![
        Target { id: "chrome", name: "Google Chrome", family: Family::Chromium, dir: a.join("Google/Chrome/NativeMessagingHosts") },
        Target { id: "helium", name: "Helium", family: Family::Chromium, dir: a.join("net.imput.helium/NativeMessagingHosts") },
        Target { id: "firefox", name: "Firefox", family: Family::Firefox, dir: a.join("Mozilla/NativeMessagingHosts") },
        Target { id: "zen", name: "Zen (uses the Mozilla directory)", family: Family::Firefox, dir: a.join("Mozilla/NativeMessagingHosts") },
    ]
}

pub fn manifest_json(family: Family, host_path: &Path) -> String {
    let mut v = serde_json::json!({
        "name": HOST_NAME,
        "description": DESCRIPTION,
        "path": host_path.to_string_lossy(),
        "type": "stdio",
    });
    match family {
        Family::Chromium => v["allowed_origins"] = CHROME_IDS.iter().map(|i| format!("chrome-extension://{i}/")).collect::<Vec<_>>().into(),
        Family::Firefox => v["allowed_extensions"] = serde_json::json!([FIREFOX_ID]),
    }
    serde_json::to_string_pretty(&v).unwrap() + "\n"
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Missing,
    Ours,
    /// someone else's manifest (e.g. Bitwarden Desktop); `path` field of it
    Foreign(String),
    Unreadable,
}

pub fn file_of(t: &Target) -> PathBuf {
    t.dir.join(format!("{HOST_NAME}.json"))
}

pub fn inspect(t: &Target, host_path: &Path) -> State {
    match std::fs::read(file_of(t)) {
        Err(_) => State::Missing,
        Ok(b) => match serde_json::from_slice::<serde_json::Value>(&b) {
            Ok(v) => {
                let p = v["path"].as_str().unwrap_or("").to_string();
                if Path::new(&p) == host_path {
                    State::Ours
                } else {
                    State::Foreign(p)
                }
            }
            Err(_) => State::Unreadable,
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Create,
    Update,
    BackupForeignThenReplace { foreign_path: String },
    Nothing,
}

/// What `install` would do. Pure inspection.
pub fn plan(targets: &[Target], host_path: &Path) -> Vec<(Target, Action)> {
    // Firefox and Zen share a file: plan it once
    let mut seen: Vec<PathBuf> = vec![];
    let mut out = vec![];
    for t in targets {
        let f = file_of(t);
        if seen.contains(&f) {
            continue;
        }
        seen.push(f);
        let a = match inspect(t, host_path) {
            State::Missing => Action::Create,
            State::Ours => Action::Update,
            State::Foreign(p) => Action::BackupForeignThenReplace { foreign_path: p },
            State::Unreadable => Action::BackupForeignThenReplace { foreign_path: "<unreadable>".into() },
        };
        out.push((t.clone(), a));
    }
    out
}

#[derive(Serialize, Deserialize, Default)]
struct StateFile {
    /// manifest file path -> backup file path (None = nothing existed before)
    entries: Vec<Entry>,
}
#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    manifest: PathBuf,
    backup: Option<PathBuf>,
}

fn load_state(dir: &Path) -> StateFile {
    std::fs::read(dir.join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn save_state(dir: &Path, s: &StateFile) -> Result<(), ManifestError> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("state.json"), serde_json::to_vec_pretty(s).unwrap())?;
    Ok(())
}

/// Writes manifests. `backup_dir` = e.g. `~/Library/Application Support/Unseal/manifest-backups`.
/// `overwrite_foreign` must be true to replace a foreign manifest (the UI asks the user first).
pub fn install(targets: &[Target], host_path: &Path, backup_dir: &Path, overwrite_foreign: bool) -> Result<Vec<(String, Action)>, ManifestError> {
    let mut st = load_state(backup_dir);
    let mut done = vec![];
    for (t, action) in plan(targets, host_path) {
        let f = file_of(&t);
        if matches!(action, Action::BackupForeignThenReplace { .. }) && !overwrite_foreign {
            return Err(ManifestError::Other(format!("{}: foreign manifest present, user confirmation required", t.name)));
        }
        let mut backup = None;
        if matches!(action, Action::BackupForeignThenReplace { .. }) {
            std::fs::create_dir_all(backup_dir.join(t.id))?;
            let b = backup_dir.join(t.id).join(format!("{HOST_NAME}.json.orig"));
            std::fs::copy(&f, &b)?;
            backup = Some(b);
        }
        if action != Action::Nothing {
            std::fs::create_dir_all(&t.dir)?;
            let tmp = f.with_extension("json.tmp");
            std::fs::write(&tmp, manifest_json(t.family, host_path))?;
            std::fs::rename(&tmp, &f)?;
        }
        if !st.entries.iter().any(|e| e.manifest == f) {
            st.entries.push(Entry { manifest: f.clone(), backup });
        } else if backup.is_some() {
            for e in st.entries.iter_mut().filter(|e| e.manifest == f) {
                e.backup = backup.clone();
            }
        }
        done.push((t.id.to_string(), action));
    }
    save_state(backup_dir, &st)?;
    Ok(done)
}

/// Restores backups and removes manifests we created.
pub fn rollback(backup_dir: &Path) -> Result<usize, ManifestError> {
    let st = load_state(backup_dir);
    let mut n = 0;
    for e in &st.entries {
        match &e.backup {
            Some(b) => {
                std::fs::copy(b, &e.manifest)?;
            }
            None => {
                let _ = std::fs::remove_file(&e.manifest);
            }
        }
        n += 1;
    }
    save_state(backup_dir, &StateFile::default())?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!("unseal-mf-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn install_backup_rollback() {
        let home = tmp();
        let host = Path::new("/Applications/Unseal.app/Contents/MacOS/unseal-nm-host");
        let targets = macos_targets(&home);
        let bw = &targets[0]; // chrome: foreign Bitwarden Desktop manifest
        std::fs::create_dir_all(&bw.dir).unwrap();
        std::fs::write(file_of(bw), r#"{"name":"com.8bit.bitwarden","path":"/Applications/Bitwarden.app/Contents/MacOS/desktop_proxy"}"#).unwrap();
        let p = plan(&targets, host);
        assert_eq!(p.len(), 3, "firefox+zen share one file");
        assert!(matches!(p[0].1, Action::BackupForeignThenReplace { .. }));
        assert!(!file_of(&targets[1]).exists(), "plan() writes nothing");
        let backups = home.join("backups");
        assert!(install(&targets, host, &backups, false).is_err(), "foreign needs confirmation");
        install(&targets, host, &backups, true).unwrap();
        assert_eq!(inspect(bw, host), State::Ours);
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(file_of(&targets[2])).unwrap()).unwrap();
        assert_eq!(v["allowed_extensions"][0], FIREFOX_ID);
        let c: serde_json::Value = serde_json::from_slice(&std::fs::read(file_of(bw)).unwrap()).unwrap();
        assert!(c["allowed_origins"][0].as_str().unwrap().starts_with("chrome-extension://nngceck"));
        rollback(&backups).unwrap();
        assert!(matches!(inspect(bw, host), State::Foreign(_)), "foreign manifest restored");
        assert_eq!(inspect(&targets[1], host), State::Missing, "created manifests removed");
        std::fs::remove_dir_all(home).ok();
    }
}

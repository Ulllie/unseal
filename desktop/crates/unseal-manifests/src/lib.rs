//! Tells browsers about Unseal: installs the manifest `com.8bit.bitwarden`. On a Mac browsers look for it in their
//! NativeMessagingHosts folder, on Windows a registry key of the browser says where it is.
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
    /// The folder of our manifest. Without `key` it is the NativeMessagingHosts folder of the browser.
    pub dir: PathBuf,
    /// Windows: the key under HKEY_CURRENT_USER whose default value is the path of the manifest.
    pub key: Option<String>,
}

impl Target {
    /// Where the browser looks, for people.
    pub fn place(&self) -> String {
        self.key.as_ref().map_or_else(|| file_of(self).display().to_string(), |k| format!("HKCU\\{k}"))
    }
    /// The manifest the browser would use now.
    fn current(&self) -> Option<PathBuf> {
        match &self.key {
            Some(k) => registry::get(k),
            None => Some(file_of(self)).filter(|f| f.exists()),
        }
    }
}

/// The browsers of this system. `own_dir`: a folder of Unseal, for systems where its manifests are there.
pub fn targets(own_dir: &Path) -> Vec<Target> {
    if cfg!(windows) {
        return windows_targets(own_dir);
    }
    macos_targets(&std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default())
}

/// Firefox and its forks (Zen) share a key. Chromium stands for browsers that have kept its name there.
pub fn windows_targets(own_dir: &Path) -> Vec<Target> {
    let t = |id, name, family, vendor: &str| Target {
        id,
        name,
        family,
        dir: own_dir.join(if family == Family::Firefox { "firefox" } else { "chromium" }),
        key: Some(format!("Software\\{vendor}\\NativeMessagingHosts\\{HOST_NAME}")),
    };
    vec![
        t("chrome", "Google Chrome", Family::Chromium, "Google\\Chrome"),
        t("edge", "Microsoft Edge", Family::Chromium, "Microsoft\\Edge"),
        t("brave", "Brave", Family::Chromium, "BraveSoftware\\Brave-Browser"),
        t("vivaldi", "Vivaldi", Family::Chromium, "Vivaldi"),
        t("chromium", "Chromium", Family::Chromium, "Chromium"),
        t("firefox", "Firefox, Zen", Family::Firefox, "Mozilla"),
    ]
}

/// Known macOS targets under `home` (tests pass a temp dir). Zen reads the Mozilla directory
/// (Firefox forks hard-code it on macOS); to be confirmed in the live test.
pub fn macos_targets(home: &Path) -> Vec<Target> {
    let a = home.join("Library/Application Support");
    vec![
        Target { id: "chrome", name: "Google Chrome", family: Family::Chromium, dir: a.join("Google/Chrome/NativeMessagingHosts"), key: None },
        Target { id: "helium", name: "Helium", family: Family::Chromium, dir: a.join("net.imput.helium/NativeMessagingHosts"), key: None },
        Target { id: "firefox", name: "Firefox", family: Family::Firefox, dir: a.join("Mozilla/NativeMessagingHosts"), key: None },
        Target { id: "zen", name: "Zen (uses the Mozilla directory)", family: Family::Firefox, dir: a.join("Mozilla/NativeMessagingHosts"), key: None },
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
    let Some(file) = t.current() else { return State::Missing };
    match std::fs::read(file) {
        Err(_) => State::Missing,
        Ok(b) => match serde_json::from_slice::<serde_json::Value>(&b) {
            Ok(v) => {
                let p = v["path"].as_str().unwrap_or("").to_string();
                // also one that points to an earlier place of Unseal: it must never end up as "the original"
                if Path::new(&p) == host_path || v["description"] == DESCRIPTION {
                    State::Ours
                } else {
                    State::Foreign(p)
                }
            }
            Err(_) => State::Unreadable,
        },
    }
}

/// The host in our own manifest; `None` if there is none or it is someone else's.
fn our_host(t: &Target) -> Option<PathBuf> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(t.current()?).ok()?).ok()?;
    (v["description"] == DESCRIPTION).then(|| v["path"].as_str().unwrap_or_default().into())
}

/// Is it our manifest, but for a host that is no longer there?
pub fn points_to_missing_host(t: &Target) -> bool {
    our_host(t).is_some_and(|p| !p.exists())
}

/// Is it our manifest, but for another copy of Unseal?
pub fn points_elsewhere(t: &Target, host_path: &Path) -> bool {
    our_host(t).is_some_and(|p| p != host_path)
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
    let mut seen: Vec<String> = vec![];
    let mut out = vec![];
    for t in targets {
        let f = t.place();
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
    /// The original: a copy of the file, or on Windows the file itself, which stays where it is.
    backup: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
}

/// Only a missing file means "nothing changed yet". Going on without the state would lose the way back.
fn load_state(dir: &Path) -> Result<StateFile, ManifestError> {
    let p = dir.join("state.json");
    match std::fs::read(&p) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| ManifestError::Other(format!("{} is damaged: {e}", p.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(StateFile::default()),
        Err(e) => Err(e.into()),
    }
}
fn save_state(dir: &Path, s: &StateFile) -> Result<(), ManifestError> {
    std::fs::create_dir_all(dir)?;
    replace_file(&dir.join("state.json"), &serde_json::to_vec_pretty(s).unwrap())
}
fn replace_file(path: &Path, data: &[u8]) -> Result<(), ManifestError> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Writes manifests. `backup_dir` = e.g. `~/Library/Application Support/Unseal/manifest-backups`.
/// `overwrite_foreign` must be true to replace a foreign manifest (the UI asks the user first).
pub fn install(targets: &[Target], host_path: &Path, backup_dir: &Path, overwrite_foreign: bool) -> Result<Vec<(String, Action)>, ManifestError> {
    let mut st = load_state(backup_dir)?;
    let steps = plan(targets, host_path);
    if let Some((t, _)) = steps.iter().find(|(_, a)| matches!(a, Action::BackupForeignThenReplace { .. })).filter(|_| !overwrite_foreign) {
        return Err(ManifestError::Other(format!("{}: foreign manifest present, user confirmation required", t.name)));
    }
    let mut done = vec![];
    for (t, action) in steps {
        let f = file_of(&t);
        let mut backup = None;
        if matches!(action, Action::BackupForeignThenReplace { .. }) {
            backup = match &t.key {
                Some(k) => registry::get(k),
                None => {
                    std::fs::create_dir_all(backup_dir.join(t.id))?;
                    let b = backup_dir.join(t.id).join(format!("{HOST_NAME}.json.orig"));
                    replace_file(&b, &std::fs::read(&f)?)?;
                    Some(b)
                }
            };
        }
        // Recorded before the file is touched: if anything fails from here on, `rollback` knows about it.
        match st.entries.iter_mut().find(|e| e.manifest == f && e.key == t.key) {
            Some(e) if backup.is_some() => e.backup = backup,
            Some(_) => {}
            None => st.entries.push(Entry { manifest: f.clone(), backup, key: t.key.clone() }),
        }
        save_state(backup_dir, &st)?;
        if action != Action::Nothing {
            std::fs::create_dir_all(&t.dir)?;
            replace_file(&f, manifest_json(t.family, host_path).as_bytes())?;
            if let Some(k) = &t.key {
                registry::set(k, &f)?;
            }
        }
        done.push((t.id.to_string(), action));
    }
    Ok(done)
}

fn is_ours(manifest: &Path) -> bool {
    std::fs::read(manifest).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).is_some_and(|v| v["description"] == DESCRIPTION)
}

/// Restores backups and removes manifests we created. A manifest that someone else has written since is
/// left alone. What fails stays recorded and can be tried again.
pub fn rollback(backup_dir: &Path) -> Result<usize, ManifestError> {
    let mut st = load_state(backup_dir)?;
    let (mut n, mut failed) = (0, None);
    st.entries.retain(|e| {
        if let Some(k) = &e.key {
            // ours only if the browser still comes to our manifest
            let r = match &e.backup {
                _ if registry::get(k).as_ref() != Some(&e.manifest) => return false,
                Some(theirs) => registry::set(k, theirs),
                None => registry::remove(k),
            };
            return match r {
                Ok(()) => {
                    n += 1;
                    false
                }
                Err(err) => {
                    failed = Some(err);
                    true
                }
            };
        }
        if e.manifest.exists() && !is_ours(&e.manifest) {
            return false;
        }
        let r = match &e.backup {
            Some(b) => std::fs::read(b).map_err(ManifestError::from).and_then(|d| replace_file(&e.manifest, &d)),
            None => match std::fs::remove_file(&e.manifest) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            },
        };
        match r {
            Ok(()) => n += 1,
            Err(err) => {
                failed = Some(err);
                return true;
            }
        }
        false
    });
    save_state(backup_dir, &st)?;
    failed.map_or(Ok(n), Err)
}

/// The default values of keys under HKEY_CURRENT_USER.
#[cfg(windows)]
mod registry {
    use std::path::{Path, PathBuf};

    use windows_registry::CURRENT_USER;

    use super::ManifestError;

    fn err(e: impl std::fmt::Display) -> ManifestError {
        ManifestError::Io(e.to_string())
    }

    pub fn get(key: &str) -> Option<PathBuf> {
        CURRENT_USER.open(key).and_then(|k| k.get_string("")).ok().map(PathBuf::from)
    }
    pub fn set(key: &str, value: &Path) -> Result<(), ManifestError> {
        CURRENT_USER.create(key).and_then(|k| k.set_string("", value.to_string_lossy())).map_err(err)
    }
    pub fn remove(key: &str) -> Result<(), ManifestError> {
        CURRENT_USER.remove_tree(key).map_err(err)
    }
}

/// Other systems have no registry; the tests of the Windows side run with this one.
#[cfg(not(windows))]
mod registry {
    use std::{
        cell::RefCell,
        collections::HashMap,
        path::{Path, PathBuf},
    };

    use super::ManifestError;

    thread_local! { static KEYS: RefCell<HashMap<String, PathBuf>> = RefCell::default(); }

    pub fn get(key: &str) -> Option<PathBuf> {
        KEYS.with(|k| k.borrow().get(key).cloned())
    }
    pub fn set(key: &str, value: &Path) -> Result<(), ManifestError> {
        KEYS.with(|k| k.borrow_mut().insert(key.into(), value.into()));
        Ok(())
    }
    pub fn remove(key: &str) -> Result<(), ManifestError> {
        KEYS.with(|k| k.borrow_mut().remove(key));
        Ok(())
    }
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

    #[test]
    fn the_way_back_survives_failures_and_moves() {
        let home = tmp();
        let (old, new) = (Path::new("/Applications/Unseal.app/host"), Path::new("/Users/x/Applications/Unseal.app/host"));
        let targets = macos_targets(&home);
        let backups = home.join("backups");
        let theirs = r#"{"name":"com.8bit.bitwarden","path":"/Applications/Bitwarden.app/desktop_proxy"}"#;
        std::fs::create_dir_all(&targets[0].dir).unwrap();
        std::fs::write(file_of(&targets[0]), theirs).unwrap();
        // the second browser cannot be written: a file is in the way of its directory
        let blocker = targets[1].dir.parent().unwrap().to_path_buf();
        std::fs::write(&blocker, "x").unwrap();
        assert!(install(&targets, old, &backups, true).is_err());
        std::fs::remove_file(&blocker).unwrap();

        // Unseal has moved: its own manifest is not taken for the original
        assert_eq!(inspect(&targets[0], new), State::Ours);
        install(&targets, new, &backups, true).unwrap();
        // the user has installed Bitwarden Desktop again for Firefox meanwhile
        std::fs::write(file_of(&targets[2]), theirs).unwrap();
        assert_eq!(rollback(&backups).unwrap(), 2);
        assert_eq!(std::fs::read_to_string(file_of(&targets[0])).unwrap(), theirs);
        assert_eq!(std::fs::read_to_string(file_of(&targets[2])).unwrap(), theirs);
        assert!(!file_of(&targets[1]).exists());

        std::fs::write(backups.join("state.json"), "{").unwrap();
        assert!(install(&targets, new, &backups, true).is_err(), "a damaged record is not overwritten");
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn the_registry_of_windows() {
        let home = tmp();
        let host = home.join("unseal-nm-host.exe");
        std::fs::write(&host, "x").unwrap();
        let targets = windows_targets(&home.join("manifests"));
        let theirs = home.join("bitwarden-chrome.json");
        std::fs::write(&theirs, r#"{"name":"com.8bit.bitwarden","path":"C:\\Bitwarden\\desktop_proxy.exe"}"#).unwrap();
        let key = |i: usize| targets[i].key.clone().unwrap();
        registry::set(&key(0), &theirs).unwrap();
        let backups = home.join("backups");
        assert_eq!(plan(&targets, &host).len(), targets.len(), "one key per browser, though they share a file");
        assert!(install(&targets, &host, &backups, false).is_err(), "foreign needs confirmation");
        install(&targets, &host, &backups, true).unwrap();
        install(&targets, &host, &backups, true).unwrap();
        assert!(targets.iter().all(|t| inspect(t, &host) == State::Ours && !points_to_missing_host(t)));
        let json = |t: &Target| std::fs::read_to_string(t.current().unwrap()).unwrap();
        assert!(json(&targets[1]).contains("allowed_origins") && json(&targets[5]).contains("allowed_extensions"));
        std::fs::remove_file(&host).unwrap();
        assert!(points_to_missing_host(&targets[0]), "the folder of Unseal has moved");
        let other = home.join("installed.exe");
        assert!(points_elsewhere(&targets[0], &other) && !points_elsewhere(&targets[0], &host));
        // Bitwarden Desktop has taken Edge back meanwhile
        registry::set(&key(1), &theirs).unwrap();
        rollback(&backups).unwrap();
        assert_eq!((registry::get(&key(0)), registry::get(&key(1)), registry::get(&key(2))), (Some(theirs.clone()), Some(theirs), None));
        std::fs::remove_dir_all(home).ok();
    }
}

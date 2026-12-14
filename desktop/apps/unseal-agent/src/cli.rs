//! Command line of the agent: flags, and the `manifests` command. `ctl` has a file of its own.

pub fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1).cloned())
}
pub fn flag(name: &str) -> bool {
    std::env::args().any(|x| x == name)
}

/// Flags that weaken protection: unknown to builds without `insecure-dev`.
pub fn dev_flag(name: &str) -> bool {
    let given = flag(name);
    if given && !cfg!(feature = "insecure-dev") {
        eprintln!("unseal-agent: {name} does not exist in this build");
        std::process::exit(2);
    }
    given
}

/// `unseal-agent manifests plan|install|rollback [--home DIR] [--host PATH] [--overwrite-foreign] [--write]`
/// Dry-run by default; `install` writes only with `--write` (the UI/user must confirm first).
pub fn manifests() -> i32 {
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

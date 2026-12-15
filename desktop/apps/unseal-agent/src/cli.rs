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

/// `unseal-agent manifests plan|install|rollback [--host PATH] [--overwrite-foreign] [--write]`
/// Dry-run by default; `install` writes only with `--write`. The menu does the same after asking.
pub fn manifests() -> i32 {
    use unseal_manifests as m;

    use crate::browsers;
    let host = arg("--host").map(Into::into).unwrap_or_else(browsers::host_path);
    let (backups, targets) = (browsers::backup_dir(), browsers::targets());
    let plan = || {
        for (t, a) in m::plan(&targets, &host) {
            println!("{:8} {:?}  {}", t.id, a, t.place());
        }
        0
    };
    match std::env::args().nth(2).as_deref() {
        Some("plan") => plan(),
        Some("install") if !flag("--write") => {
            println!("dry run (add --write to change anything):");
            plan()
        }
        Some("install") => match m::install(&targets, &host, &backups, flag("--overwrite-foreign")) {
            Ok(done) => {
                done.iter().for_each(|(id, a)| println!("{id}: {a:?}"));
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        Some("rollback") => match m::rollback(&backups) {
            Ok(n) => {
                println!("restored {n} manifest(s)");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        _ => {
            eprintln!("usage: unseal-agent manifests plan|install|rollback");
            2
        }
    }
}

/// `unseal-agent uninstall [--data]`, for the uninstaller: undoes what Unseal has entered for this user.
/// With `--data` also the saved keys, the pairing and the key in the TPM.
#[cfg(windows)]
pub fn uninstall() -> i32 {
    use crate::{browsers, os};
    let mut code = 0;
    if let Err(e) = unseal_manifests::rollback(&browsers::backup_dir()) {
        eprintln!("browsers: {e}");
        code = 1;
    }
    if let Err(e) = os::forget_user(&unseal_localipc::data_dir(), flag("--data")) {
        eprintln!("data: {e}");
        code = 1;
    }
    code
}

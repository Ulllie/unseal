//! "Launch at login": a launchd agent in the home folder of the user.
use std::path::PathBuf;

pub(super) fn is_enabled() -> bool {
    launch_agent_path().exists()
}

fn launch_agent_path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/LaunchAgents/com.unseal.desktop.plist")
}

pub(super) fn set_enabled(on: bool) {
    let p = launch_agent_path();
    if on {
        let exe = std::env::current_exe().unwrap_or_default();
        let plist = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>com.unseal.desktop</string><key>ProgramArguments</key><array><string>{}</string></array><key>RunAtLoad</key><true/></dict></plist>\n", exe.display());
        let _ = std::fs::write(&p, plist);
    } else {
        let _ = std::fs::remove_file(&p);
    }
}

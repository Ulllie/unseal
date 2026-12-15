use std::process::Command;
use unseal_platform::Notifier;

/// Local notification through `osascript` (no entitlements, works for an unsigned bundle-less binary).
/// UNUserNotificationCenter needs a signed bundle; osascript works without one.
pub struct Notifications;

impl Notifier for Notifications {
    fn notify(&self, title: &str, body: &str) {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("display notification \"{}\" with title \"{}\"", esc(body), esc(title));
        let _ = Command::new("/usr/bin/osascript").args(["-e", &script]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    }
}

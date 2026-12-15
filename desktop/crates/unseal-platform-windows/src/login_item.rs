//! "Launch at login": the Run key of the user.
use windows_registry::CURRENT_USER;

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Unseal";

pub fn is_enabled() -> bool {
    CURRENT_USER.open(KEY).and_then(|k| k.get_string(NAME)).is_ok()
}

pub fn set_enabled(on: bool) {
    if !on && !is_enabled() {
        return;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let r = CURRENT_USER.create(KEY).and_then(|k| if on { k.set_string(NAME, format!("\"{}\"", exe.display())) } else { k.remove_value(NAME) });
    if let Err(e) = r {
        tracing::warn!(error = %e, "launch at login not changed");
    }
}

//! What things are called on this system. Only words; what the system can do is in the traits.

#[cfg(target_os = "macos")]
mod here {
    pub const COMPUTER: &str = "Mac";
    pub const BIOMETRICS: &str = "Touch ID";
    pub const OWNER_PROOF: &str = "Touch ID or the password of this Mac";
    pub const FINGERPRINT_SETTINGS: &str = "Touch ID in System Settings";
    pub const TRAY: &str = "menu bar";
    /// What the user does with the sensor: on the card, and after "choose Unlock with biometrics and".
    pub const BIOMETRICS_USE: &str = "Touch your keyboard";
    pub const BIOMETRICS_STEP: &str = "touch the sensor";
    pub const NO_SENSOR: &str = "No Touch ID here right now. Connect a Magic Keyboard with Touch ID, or use your phone.";
    pub const NOT_ENROLLED: &str = "Add a fingerprint in System Settings \u{2192} Touch ID & Password first.";
    pub const SENSOR_UNAVAILABLE: &str = "Touch ID is unavailable right now. Open the lid or unlock the Mac with your password, then try again.";
}

#[cfg(target_os = "windows")]
mod here {
    pub const COMPUTER: &str = "PC";
    pub const BIOMETRICS: &str = "Windows Hello";
    pub const OWNER_PROOF: &str = "your Windows PIN or password";
    pub const FINGERPRINT_SETTINGS: &str = "Windows Hello in Settings";
    pub const TRAY: &str = "taskbar, next to the clock";
    pub const BIOMETRICS_USE: &str = "Use your fingerprint";
    pub const BIOMETRICS_STEP: &str = "confirm with Windows Hello";
    pub const NO_SENSOR: &str = "No fingerprint reader found. Connect one, or use your phone.";
    pub const NOT_ENROLLED: &str = "Add a fingerprint in Settings \u{2192} Accounts \u{2192} Sign-in options first.";
    pub const SENSOR_UNAVAILABLE: &str = "Windows Hello is unavailable right now. Try again later, or use your phone.";
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod here {
    pub const COMPUTER: &str = "computer";
    pub const BIOMETRICS: &str = "the fingerprint reader";
    pub const OWNER_PROOF: &str = "your password";
    pub const FINGERPRINT_SETTINGS: &str = "the fingerprint settings";
    pub const TRAY: &str = "system tray";
    pub const BIOMETRICS_USE: &str = "Use your fingerprint";
    pub const BIOMETRICS_STEP: &str = "touch the sensor";
    pub const NO_SENSOR: &str = "No fingerprint reader found. Connect one, or use your phone.";
    pub const NOT_ENROLLED: &str = "Add a fingerprint in the system settings first.";
    pub const SENSOR_UNAVAILABLE: &str = "The fingerprint reader is unavailable right now. Try again later, or use your phone.";
}

pub use here::*;

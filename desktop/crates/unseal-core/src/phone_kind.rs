//! iPhone, Android or something else: only for the words in windows and questions.

/// What the phone says it is, inside the encrypted channel. Only for the texts: nothing is decided by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneKind {
    Iphone,
    Android,
    Other,
}

impl PhoneKind {
    /// `platform` of `hello`.
    pub fn from_platform(s: &str) -> Self {
        match s {
            "ios" => PhoneKind::Iphone,
            "android" => PhoneKind::Android,
            _ => PhoneKind::Other,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            PhoneKind::Iphone => "ios",
            PhoneKind::Android => "android",
            PhoneKind::Other => "other",
        }
    }
    /// "your iPhone", "your Android phone"
    pub fn noun(self) -> &'static str {
        match self {
            PhoneKind::Iphone => "iPhone",
            PhoneKind::Android => "Android phone",
            PhoneKind::Other => "phone",
        }
    }
    pub fn biometrics(self) -> &'static str {
        match self {
            PhoneKind::Iphone => "Face ID",
            PhoneKind::Android => "a fingerprint",
            PhoneKind::Other => "biometrics",
        }
    }
    /// "iPhone “Anna's iPhone”"; the name comes from the phone.
    pub fn label(self, name: &str) -> String {
        format!("{} \u{201c}{name}\u{201d}", self.noun())
    }
}

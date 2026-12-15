//! A toast. Windows shows toasts only of apps it knows, so Unseal enters its name in the registry of the user.
use unseal_platform::Notifier;
use windows::{
    core::{h, HSTRING},
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager, ToastTemplateType},
};
use windows_registry::CURRENT_USER;

const APP_ID: &HSTRING = h!("Unseal.Desktop");

pub struct Notifications;

/// The entry that `toast` makes.
pub(crate) fn forget() {
    let _ = CURRENT_USER.remove_tree(format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
}

fn toast(title: &str, body: &str) -> windows::core::Result<()> {
    if let Ok(k) = CURRENT_USER.create(format!(r"Software\Classes\AppUserModelId\{APP_ID}")) {
        let _ = k.set_string("DisplayName", "Unseal");
    }
    let xml: XmlDocument = ToastNotificationManager::GetTemplateContent(ToastTemplateType::ToastText02)?;
    let texts = xml.GetElementsByTagName(h!("text"))?;
    for (i, s) in [title, body].into_iter().enumerate() {
        texts.Item(i as u32)?.AppendChild(&xml.CreateTextNode(&HSTRING::from(s))?)?;
    }
    ToastNotificationManager::CreateToastNotifierWithId(APP_ID)?.Show(&ToastNotification::CreateToastNotification(&xml)?)
}

impl Notifier for Notifications {
    fn notify(&self, title: &str, body: &str) {
        if let Err(e) = toast(title, body) {
            tracing::warn!(error = %e, "notification not shown");
        }
    }
}

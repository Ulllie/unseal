//! Is the owner of this PC in front of it? Windows Hello (PIN, face or finger), or the password where Hello is off.
use unseal_platform::{OwnerCheck, PlatformError};
use windows::{
    core::{factory, Owned, HSTRING, PCWSTR, PSTR, PWSTR},
    Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability},
    Win32::{
        Foundation::{ERROR_ACCOUNT_RESTRICTION, ERROR_CANCELLED, ERROR_LOGON_FAILURE, ERROR_SUCCESS, HANDLE, LUID, NTSTATUS, WIN32_ERROR},
        Security::{
            Authentication::Identity::{LsaConnectUntrusted, LsaDeregisterLogonProcess, LsaFreeReturnBuffer, LsaLogonUser, LsaNtStatusToWinError, LSA_STRING, SECURITY_LOGON_TYPE},
            Credentials::{CredUIPromptForWindowsCredentialsW, CredUnPackAuthenticationBufferW, CREDUIWIN_ENUMERATE_CURRENT_USER, CREDUI_INFOW, CRED_PACK_PROTECTED_CREDENTIALS},
            LogonUserW, LookupAccountNameW, LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, PSID, QUOTA_LIMITS, SID_NAME_USE, TOKEN_SOURCE,
        },
        System::{Com::CoTaskMemFree, WinRT::IUserConsentVerifierInterop},
        UI::WindowsAndMessaging::GetForegroundWindow,
    },
};
use windows_future::IAsyncOperation;
use zeroize::{Zeroize, Zeroizing};

use crate::pipe::{current_user, sid_string, user_of};

pub struct OwnerDialog;

impl OwnerCheck for OwnerDialog {
    fn confirm(&self, reason: &str) -> Result<(), PlatformError> {
        let text = HSTRING::from(format!("Unseal is trying to {reason}."));
        match hello(&text) {
            Ok(Some(true)) => Ok(()),
            Ok(Some(false)) => Err(PlatformError::Unavailable("not confirmed".into())),
            Ok(None) => password(&text),
            Err(e) => {
                tracing::warn!(error = %e, "Windows Hello failed, asking for the password");
                password(&text)
            }
        }
    }
}

/// `None`: Windows Hello is not set up or cannot be used now.
fn hello(text: &HSTRING) -> windows::core::Result<Option<bool>> {
    let availability = UserConsentVerifier::CheckAvailabilityAsync()?.join()?;
    if availability != UserConsentVerifierAvailability::Available {
        tracing::info!(availability = availability.0, "no Windows Hello, asking for the password");
        return Ok(None);
    }
    let dialog: IUserConsentVerifierInterop = factory::<UserConsentVerifier, _>()?;
    // SAFETY: the dialog belongs to the window in front, which is the one of Unseal the user has just used.
    let answer: IAsyncOperation<UserConsentVerificationResult> = unsafe { dialog.RequestVerificationForWindowAsync(GetForegroundWindow(), text)? };
    Ok(match answer.join()? {
        UserConsentVerificationResult::Verified => Some(true),
        UserConsentVerificationResult::DeviceNotPresent | UserConsentVerificationResult::NotConfiguredForUser | UserConsentVerificationResult::DisabledByPolicy => None,
        _ => Some(false),
    })
}

fn wide(s: &HSTRING) -> PCWSTR {
    PCWSTR(s.as_ptr())
}

/// The sign-in dialog of Windows; counts only for the user this process runs as.
fn password(text: &HSTRING) -> Result<(), PlatformError> {
    let no = |why: &str| PlatformError::Unavailable(why.to_string());
    let title = HSTRING::from("Unseal");
    let mut error = 0;
    loop {
        // SAFETY: the strings live during the call; the buffer is wiped and freed below.
        let (packed, package) = unsafe {
            let info = CREDUI_INFOW { cbSize: size_of::<CREDUI_INFOW>() as u32, hwndParent: GetForegroundWindow(), pszMessageText: wide(text), pszCaptionText: wide(&title), ..Default::default() };
            let (mut package, mut out, mut len) = (0, std::ptr::null_mut(), 0);
            let rc = CredUIPromptForWindowsCredentialsW(Some(&info), error, &mut package, None, 0, &mut out, &mut len, None, CREDUIWIN_ENUMERATE_CURRENT_USER);
            if rc == ERROR_CANCELLED.0 {
                return Err(no("not confirmed"));
            }
            if rc != ERROR_SUCCESS.0 {
                return Err(no(&format!("Windows cannot ask for the password ({rc})")));
            }
            let mem = std::slice::from_raw_parts_mut(out.cast::<u8>(), len as usize);
            let copy = Zeroizing::new(mem.to_vec());
            mem.zeroize();
            CoTaskMemFree(Some(out));
            (copy, package)
        };
        match check(&packed, package) {
            Ok(()) => return Ok(()),
            Err(e) => error = (e.code().0 as u32) & 0xFFFF, // shown in the next dialog
        }
    }
}

/// Signs in with what the dialog returned and throws the session away. The session must be one of this user.
fn check(packed: &[u8], package: u32) -> windows::core::Result<()> {
    let token = match with_password(packed) {
        Ok(Some(token)) => token,
        Ok(None) => return Ok(()),
        // a PIN is no name and password; and Windows itself may understand an account that we do not
        Err(e) => {
            tracing::warn!(error = %e, "owner check: not accepted as name and password");
            with_package(packed, package).inspect_err(|e| tracing::warn!(error = %e, package, "owner check: not accepted as it is either"))?
        }
    };
    if user_of(&token)? != current_user()? {
        tracing::warn!("owner check: this is another user of the PC");
        return Err(ERROR_LOGON_FAILURE.into());
    }
    Ok(())
}

fn until_zero(s: &[u16]) -> &[u16] {
    &s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]
}

/// `LogonUserW` wants the PC or domain apart from the name; only "anna@example.com" goes without.
fn account(user: &[u16], domain: &[u16]) -> (HSTRING, Option<HSTRING>) {
    let (user, domain) = (until_zero(user), until_zero(domain));
    if let Some(i) = user.iter().position(|c| *c == u16::from(b'\\')) {
        return (HSTRING::from_wide(&user[i + 1..]), Some(HSTRING::from_wide(&user[..i])));
    }
    let domain = match domain {
        [] if user.contains(&u16::from(b'@')) => None,
        [] => Some(HSTRING::from(".")), // this PC
        d => Some(HSTRING::from_wide(d)),
    };
    (HSTRING::from_wide(user), domain)
}

/// `None`: the account of this user has no password, which is right but gives no session.
fn with_password(packed: &[u8]) -> windows::core::Result<Option<Owned<HANDLE>>> {
    let (mut user, mut domain, mut pass) = ([0u16; 514], [0u16; 338], Zeroizing::new([0u16; 514]));
    let (mut lu, mut ld, mut lp) = (user.len() as u32, domain.len() as u32, pass.len() as u32);
    // SAFETY: all buffers carry their length, and the strings in them end with a zero.
    unsafe {
        CredUnPackAuthenticationBufferW(CRED_PACK_PROTECTED_CREDENTIALS, packed.as_ptr().cast(), packed.len() as u32, Some(PWSTR(user.as_mut_ptr())), &mut lu, Some(PWSTR(domain.as_mut_ptr())), Some(&mut ld), Some(PWSTR(pass.as_mut_ptr())), &mut lp)?;
        let (name, domain) = account(&user, &domain);
        let place = domain.as_ref().map_or(PCWSTR::null(), wide);
        let mut token = HANDLE::default();
        match LogonUserW(&name, place, PCWSTR(pass.as_ptr()), LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, &mut token) {
            Ok(()) => Ok(Some(Owned::new(token))),
            // Windows has checked an account without a password, but lets it in only at the sign-in screen
            Err(e) if pass[0] == 0 && e.code() == ERROR_ACCOUNT_RESTRICTION.to_hresult() && sid_of(&name, domain.as_ref())? == current_user()? => Ok(None),
            Err(e) => Err(e),
        }
    }
}

const INTERACTIVE: SECURITY_LOGON_TYPE = SECURITY_LOGON_TYPE(2);

/// Gives the answer of the dialog to Windows unopened. Understands every way to sign in that the dialog offers.
fn with_package(packed: &[u8], package: u32) -> windows::core::Result<Owned<HANDLE>> {
    let check = |s: NTSTATUS| if s.is_ok() { Ok(()) } else { Err(windows::core::Error::from(WIN32_ERROR(unsafe { LsaNtStatusToWinError(s) }))) };
    let mut name = *b"Unseal";
    let origin = LSA_STRING { Length: name.len() as u16, MaximumLength: name.len() as u16, Buffer: PSTR(name.as_mut_ptr()) };
    let source = TOKEN_SOURCE { SourceName: b"Unseal\0\0".map(|b| b as i8), SourceIdentifier: LUID::default() };
    let (mut lsa, mut token, mut profile, mut len) = (HANDLE::default(), HANDLE::default(), std::ptr::null_mut(), 0);
    let (mut session, mut quotas, mut detail) = (LUID::default(), QUOTA_LIMITS::default(), 0);
    // SAFETY: the inputs live during the call, the outputs are locals; connection and profile are given back.
    unsafe {
        check(LsaConnectUntrusted(&mut lsa))?;
        let status = LsaLogonUser(lsa, &origin, INTERACTIVE, package, packed.as_ptr().cast(), packed.len() as u32, None, &source, &mut profile, &mut len, &mut session, &mut token, &mut quotas, &mut detail);
        let _ = LsaDeregisterLogonProcess(lsa);
        if !profile.is_null() {
            let _ = LsaFreeReturnBuffer(profile);
        }
        check(status)?;
        Ok(Owned::new(token))
    }
}

/// The SID of an account by its name.
unsafe fn sid_of(user: &HSTRING, place: Option<&HSTRING>) -> windows::core::Result<String> {
    let full = match place {
        Some(p) if p != "." => HSTRING::from(format!("{p}\\{user}")),
        _ => user.clone(),
    };
    let (mut sid, mut domain) = ([0u64; 16], [0u16; 256]);
    let (mut ls, mut ld, mut kind) = (size_of_val(&sid) as u32, domain.len() as u32, SID_NAME_USE::default());
    let sid = PSID(sid.as_mut_ptr().cast());
    LookupAccountNameW(PCWSTR::null(), &full, Some(sid), &mut ls, Some(PWSTR(domain.as_mut_ptr())), &mut ld, &mut kind)?;
    sid_string(sid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_goes_apart_from_the_name() {
        let w = |s: &str| format!("{s}\0").encode_utf16().collect::<Vec<_>>();
        let a = |u: &str, d: &str| {
            let (u, d) = account(&w(u), &w(d));
            (u.to_string(), d.map(|d| d.to_string()))
        };
        assert_eq!(a(r"PC\anna", ""), ("anna".into(), Some("PC".into())));
        assert_eq!(a(r"MicrosoftAccount\a@example.com", ""), ("a@example.com".into(), Some("MicrosoftAccount".into())));
        assert_eq!(a("anna", "PC"), ("anna".into(), Some("PC".into())));
        assert_eq!(a("anna", ""), ("anna".into(), Some(".".into())));
        assert_eq!(a("a@example.com", ""), ("a@example.com".into(), None));
    }
}

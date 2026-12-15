//! Named pipes of the agent: who may connect, and who has.
use std::{ffi::c_void, io, os::windows::io::RawHandle};

use windows::{
    core::{Owned, HSTRING, PWSTR},
    Win32::{
        Foundation::{LocalFree, HANDLE, HLOCAL},
        Security::{
            Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
            GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        },
        System::{
            Pipes::GetNamedPipeClientProcessId,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
};

/// The SID of the user this process runs as, "S-1-5-21-…".
pub(crate) fn current_user() -> windows::core::Result<String> {
    let mut token = HANDLE::default();
    // SAFETY: out pointer to a local; the handle has one owner.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        user_of(&Owned::new(token))
    }
}

/// The SID of the user a token belongs to.
pub(crate) fn user_of(token: &Owned<HANDLE>) -> windows::core::Result<String> {
    // SAFETY: buffers carry their length; the string is copied before it is freed.
    unsafe {
        // u64: the structure at the start of the buffer has pointers
        let (mut buf, mut n) = ([0u64; 32], 0);
        GetTokenInformation(**token, TokenUser, Some(buf.as_mut_ptr().cast()), size_of_val(&buf) as u32, &mut n)?;
        sid_string((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// # Safety
/// `sid` must point to a valid SID.
pub(crate) unsafe fn sid_string(sid: windows::Win32::Security::PSID) -> windows::core::Result<String> {
    let mut s = PWSTR::null();
    ConvertSidToStringSidW(sid, &mut s)?;
    let text = s.to_string();
    LocalFree(Some(HLOCAL(s.0.cast())));
    Ok(text?)
}

/// Access for this user and nobody else.
pub struct OnlyThisUser(PSECURITY_DESCRIPTOR);
// SAFETY: the descriptor is never changed after `new`.
unsafe impl Send for OnlyThisUser {}
unsafe impl Sync for OnlyThisUser {}

impl OnlyThisUser {
    pub fn new() -> io::Result<Self> {
        let rule = HSTRING::from(format!("D:P(A;;GA;;;{})", current_user()?));
        let mut d = PSECURITY_DESCRIPTOR::default();
        // SAFETY: out pointer to a local; freed in `drop`.
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&rule, SDDL_REVISION_1, &mut d, None)? };
        Ok(Self(d))
    }

    /// `f` gets a pointer to security attributes that are valid until it returns.
    pub fn with<T>(&self, f: impl FnOnce(*mut c_void) -> T) -> T {
        let mut a = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.0 .0, bInheritHandle: false.into() };
        f((&raw mut a).cast())
    }
}

impl Drop for OnlyThisUser {
    fn drop(&mut self) {
        // SAFETY: allocated by Windows in `new`, freed once.
        unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
    }
}

/// The process at the other end.
pub fn pipe_client(pipe: RawHandle) -> io::Result<u32> {
    let mut pid = 0;
    // SAFETY: the caller has the pipe open.
    unsafe { GetNamedPipeClientProcessId(HANDLE(pipe), &mut pid)? };
    Ok(pid)
}

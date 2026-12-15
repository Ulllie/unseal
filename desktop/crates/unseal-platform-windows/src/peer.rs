//! Which browser is on the other end of the agent's pipe. Everything comes from Windows and the signatures of the
//! programs; nothing the client says about itself is used.
use std::{
    ffi::c_void,
    path::{Path, PathBuf},
};

use unseal_localipc::exe_of;
use unseal_platform::PlatformError;
use windows::{
    core::{Owned, HSTRING, PCWSTR},
    Win32::{
        Foundation::{FILETIME, HANDLE, HWND},
        Security::{
            Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE},
            WinTrust::{
                WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CHOICE_FILE,
                WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
            },
        },
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS},
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    },
};

/// Process id of the client.
pub type Peer = u32;

/// Program and signer of the browsers Unseal installs its manifest for.
const BROWSERS: [(&str, &str, &str); 6] = [
    ("chrome.exe", "Google LLC", "Google Chrome"),
    ("msedge.exe", "Microsoft Corporation", "Microsoft Edge"),
    ("firefox.exe", "Mozilla Corporation", "Firefox"),
    ("brave.exe", "Brave Software, Inc.", "Brave"),
    ("vivaldi.exe", "Vivaldi Technologies AS", "Vivaldi"),
    ("opera.exe", "Opera Norway AS", "Opera"),
];

fn err(s: impl Into<String>) -> PlatformError {
    PlatformError::Other(s.into())
}

fn started(pid: u32) -> Option<u64> {
    let mut t = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut t;
    // SAFETY: out pointers to locals, the handle has one owner.
    unsafe {
        let p = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        GetProcessTimes(*p, created, exited, kernel, user).ok()?;
    }
    Some((created.dwHighDateTime as u64) << 32 | created.dwLowDateTime as u64)
}

/// `None` if the parent has ended. Windows keeps only its number, which another process may have by now: that one
/// would be younger than its supposed child.
fn parent_of(pid: u32) -> Option<u32> {
    let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: `dwSize` is set, the handle has one owner.
    let parent = unsafe {
        let all: Owned<HANDLE> = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?);
        let mut more = Process32FirstW(*all, &mut e);
        while more.is_ok() && e.th32ProcessID != pid {
            more = Process32NextW(*all, &mut e);
        }
        more.ok()?;
        e.th32ParentProcessID
    };
    (started(parent)? <= started(pid)?).then_some(parent)
}

/// Who signed the program, if the signature in the file is intact and trusted by Windows.
fn signer(exe: &Path) -> Option<String> {
    let path = HSTRING::from(exe);
    let mut file = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(path.as_ptr()), ..Default::default() };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let nobody = HWND(-1isize as *mut c_void);
    // SAFETY: the structures live until the state is closed; the pointers of the state are checked and only
    // used before that.
    unsafe {
        let trusted = WinVerifyTrust(nobody, &mut action, (&raw mut data).cast()) == 0;
        let mut name = None;
        if trusted {
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            let signer = if provider.is_null() { std::ptr::null_mut() } else { WTHelperGetProvSignerFromChain(provider, 0, false, 0) };
            let cert = if signer.is_null() { std::ptr::null_mut() } else { WTHelperGetProvCertFromChain(signer, 0) };
            if !cert.is_null() {
                let mut buf = [0u16; 256];
                let n = CertGetNameStringW((*cert).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut buf));
                name = Some(String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]));
            }
        }
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(nobody, &mut action, (&raw mut data).cast());
        name
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Some versions of Chromium start hosts through `cmd.exe /c`.
fn is_shell(exe: &Path) -> bool {
    file_name(exe) == "cmd.exe"
}

/// Name of the browser behind a connection to the agent. The peer must be `host`, our native messaging host.
/// A browser that Unseal does not know is let through, as on Windows any program of the user could speak through a
/// known one anyway; but the name says so, here and on the phone. `_any_parent`: for systems that refuse it.
pub fn browser_behind(peer: Peer, host: &Path, _any_parent: bool) -> Result<String, PlatformError> {
    let exe = exe_of(peer).map_err(|e| err(e.to_string()))?;
    if !host.exists() || exe.canonicalize().ok() != host.canonicalize().ok() {
        return Err(err(format!("{} is not the Unseal host", exe.display())));
    }
    let with_exe = |pid: u32| Some((pid, exe_of(pid).ok()?));
    let mut browser: Option<(u32, PathBuf)> = parent_of(peer).and_then(with_exe);
    if let Some((pid, _)) = browser.as_ref().filter(|(_, exe)| is_shell(exe)) {
        browser = parent_of(*pid).and_then(with_exe);
    }
    let Some((_, exe)) = browser else { return Ok("Unrecognized app".into()) };
    let (file, signer) = (file_name(&exe), signer(&exe));
    if let Some((_, _, name)) = BROWSERS.iter().find(|(f, s, _)| *f == file && signer.as_deref() == Some(*s)) {
        return Ok(name.to_string());
    }
    tracing::info!(program = file, signer, "a browser Unseal does not know");
    Ok(format!("{} (unrecognized app)", file.trim_end_matches(".exe")))
}

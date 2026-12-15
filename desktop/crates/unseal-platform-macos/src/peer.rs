//! Which browser is on the other end of the agent socket. Everything comes from the kernel and the code
//! signatures; nothing the client says about itself is used.
use std::{
    os::fd::RawFd,
    path::{Path, PathBuf},
    str::FromStr,
};

use core_foundation::{base::TCFType, data::CFData};
use security_framework::os::macos::code_signing::{Flags, GuestAttributes, SecCode, SecRequirement};
use unseal_platform::PlatformError;

/// Developer ID or Mac App Store certificate. Apple's own tools (shells, interpreters) do not match.
const THIRD_PARTY_APP: &str = "anchor apple generic and (certificate leaf[field.1.2.840.113635.100.6.1.13] exists or certificate leaf[field.1.2.840.113635.100.6.1.9] exists)";
/// Team ids of the browsers Unseal installs its manifest for: Chrome, Firefox, Zen, Helium.
const BROWSER_TEAMS: [&str; 4] = ["EQHXZ8M8AV", "43AQ936H96", "9V5K9TP787", "S4Q33XPHB4"];

/// The socket of the connection.
pub type Peer = RawFd;

fn err(s: impl Into<String>) -> PlatformError {
    PlatformError::Other(s.into())
}

fn audit_token(sock: RawFd) -> Result<[u32; 8], PlatformError> {
    let mut token = [0u32; 8];
    let mut len = std::mem::size_of_val(&token) as libc::socklen_t;
    // SAFETY: `token` is as large as `audit_token_t` and `len` says so.
    let rc = unsafe { libc::getsockopt(sock, libc::SOL_LOCAL, libc::LOCAL_PEERTOKEN, token.as_mut_ptr().cast(), &mut len) };
    if rc != 0 || len as usize != std::mem::size_of_val(&token) {
        return Err(err("the peer process is unknown"));
    }
    Ok(token)
}

fn exe_of(pid: i32) -> Result<PathBuf, PlatformError> {
    let mut buf = vec![0u8; 4096];
    // SAFETY: the buffer length is passed along.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return Err(err(format!("process {pid} is gone")));
    }
    buf.truncate(n as usize);
    Ok(PathBuf::from(String::from_utf8(buf).map_err(|_| err("bad process path"))?))
}

fn parent_of(pid: i32) -> Result<i32, PlatformError> {
    // SAFETY: plain data, filled by the kernel up to `size`.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as i32;
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size) };
    match info.pbi_ppid as i32 {
        ppid if n == size && ppid > 1 => Ok(ppid),
        _ => Err(err("the program that started the host is gone")),
    }
}

fn satisfies(code: &SecCode, requirement: &str) -> bool {
    SecRequirement::from_str(requirement).is_ok_and(|r| code.check_validity(Flags::NONE, &r).is_ok())
}

/// "/Applications/Zen.app/Contents/MacOS/zen" -> "Zen"
fn app_name(exe: &Path) -> String {
    let bundle = exe.components().filter_map(|c| c.as_os_str().to_str()).find_map(|c| c.strip_suffix(".app"));
    bundle.map(str::to_string).or_else(|| exe.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default()
}

/// Name of the browser behind a connection to the agent. The peer must be `host` (our native messaging
/// host) with an intact signature, started by an app with a valid Developer ID signature.
/// `any_parent`: dev only, skips the check of the browser itself.
pub fn browser_behind(sock: Peer, host: &Path, any_parent: bool) -> Result<String, PlatformError> {
    let token = audit_token(sock)?;
    let pid = token[5] as i32;
    let exe = exe_of(pid)?;
    if exe.canonicalize().ok() != host.canonicalize().ok() || !host.exists() {
        return Err(err(format!("{} is not the Unseal host", exe.display())));
    }
    // the token names this very process, even if its pid were reused
    let bytes: Vec<u8> = token.iter().flat_map(|w| w.to_ne_bytes()).collect();
    let data = CFData::from_buffer(&bytes);
    let mut attrs = GuestAttributes::new();
    attrs.set_audit_token(data.as_concrete_TypeRef());
    let code = SecCode::copy_guest_with_attribues(None, &attrs, Flags::NONE).map_err(|e| err(e.to_string()))?;
    if !satisfies(&code, "anchor apple or !anchor apple") {
        return Err(err("the Unseal host has a broken signature"));
    }

    let parent = parent_of(pid)?;
    let name = app_name(&exe_of(parent)?);
    if any_parent {
        return Ok(name);
    }
    let mut attrs = GuestAttributes::new();
    attrs.set_pid(parent);
    let browser = SecCode::copy_guest_with_attribues(None, &attrs, Flags::NONE).map_err(|e| err(e.to_string()))?;
    if !satisfies(&browser, THIRD_PARTY_APP) {
        return Err(err(format!("{name} has no valid Developer ID signature")));
    }
    if parent_of(pid)? != parent {
        return Err(err("the browser has quit"));
    }
    let known = BROWSER_TEAMS.iter().map(|t| format!("certificate leaf[subject.OU] = \"{t}\"")).collect::<Vec<_>>().join(" or ");
    Ok(if satisfies(&browser, &known) { name } else { format!("{name} (unrecognized app)") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requirements_parse() {
        for r in [THIRD_PARTY_APP, "anchor apple or !anchor apple", "certificate leaf[subject.OU] = \"EQHXZ8M8AV\""] {
            assert!(SecRequirement::from_str(r).is_ok(), "{r}");
        }
    }

    #[test]
    fn names() {
        assert_eq!(app_name(Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")), "Google Chrome");
        assert_eq!(app_name(Path::new("/bin/zsh")), "zsh");
    }

    #[test]
    fn a_foreign_process_is_refused() {
        use std::os::fd::AsRawFd;
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let me = std::env::current_exe().unwrap();
        let e = browser_behind(a.as_raw_fd(), Path::new("/bin/ls"), true).unwrap_err().to_string();
        assert!(e.contains("is not the Unseal host"), "{e}");
        assert!(browser_behind(a.as_raw_fd(), &me, true).is_ok(), "right host, parent not checked");
        let e = browser_behind(a.as_raw_fd(), &me, false).unwrap_err().to_string();
        assert!(e.contains("Developer ID"), "cargo is not a signed browser: {e}");
    }
}

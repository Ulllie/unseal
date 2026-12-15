//! Named pipes. Their names are shared by all users of the computer, so the client checks who listens.
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::PathBuf,
    sync::Arc,
};

use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, HANDLE},
    Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_OVERLAPPED},
    System::{
        Pipes::GetNamedPipeServerProcessId,
        Threading::{CreateEventW, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
        IO::{GetOverlappedResult, OVERLAPPED},
    },
};

use crate::{data_dir, Endpoint};

impl Endpoint {
    /// One pipe per data folder, and so per user.
    pub fn address(self) -> PathBuf {
        let folder: String = data_dir().to_string_lossy().to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
        let kind = match self {
            Endpoint::Browser => "ipc",
            Endpoint::Control => "ctl",
        };
        // pipe names end at 256 characters
        let tail: Vec<char> = folder.chars().rev().take(200).collect();
        PathBuf::from(format!(r"\\.\pipe\unseal-{kind}-{}", tail.into_iter().rev().collect::<String>()))
    }
}

pub struct Reader(Arc<File>);
pub struct Writer(Arc<File>);

/// Connects only to the agent in the folder of this program. Another user could have taken the name of the
/// pipe first; the process of another user cannot be opened, so that is refused too.
pub fn connect(to: Endpoint) -> io::Result<(Reader, Writer)> {
    let pipe = Arc::new(OpenOptions::new().read(true).write(true).custom_flags(FILE_FLAG_OVERLAPPED).open(to.address())?);
    let mut pid = 0;
    // SAFETY: the handle is open, `pid` is a local.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle() as HANDLE, &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let agent = std::env::current_exe()?.with_file_name("unseal-agent.exe");
    if exe_of(pid)?.canonicalize()? != agent.canonicalize()? {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "another program listens in the place of Unseal"));
    }
    Ok((Reader(pipe.clone()), Writer(pipe)))
}

/// The program of a running process.
pub fn exe_of(pid: u32) -> io::Result<PathBuf> {
    // SAFETY: the buffer length is passed along, the handle is closed.
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u16; 32_768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len);
        let error = io::Error::last_os_error();
        CloseHandle(p);
        if ok == 0 {
            return Err(error);
        }
        Ok(PathBuf::from(OsString::from_wide(&buf[..len as usize])))
    }
}

/// Runs one overlapped operation to its end. An ordinary pipe handle does one thing at a time: a thread that
/// waits for data would keep the other one from writing.
fn complete(pipe: &File, start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32) -> io::Result<usize> {
    let handle = pipe.as_raw_handle() as HANDLE;
    // SAFETY: `o` and its event live until the operation has ended, because of the wait below.
    unsafe {
        let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut o: OVERLAPPED = std::mem::zeroed();
        o.hEvent = event;
        let mut n = 0;
        let mut r = Ok(());
        if start(handle, &mut o) == 0 {
            r = Err(io::Error::last_os_error());
        }
        if r.as_ref().is_ok() || r.as_ref().is_err_and(|e| e.raw_os_error() == Some(ERROR_IO_PENDING as i32)) {
            r = if GetOverlappedResult(handle, &o, &mut n, 1) == 0 { Err(io::Error::last_os_error()) } else { Ok(()) };
        }
        CloseHandle(event);
        r.map(|_| n as usize)
    }
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buf` outlives the operation, see `complete`.
        match complete(&self.0, |h, o| unsafe { ReadFile(h, buf.as_mut_ptr(), len, std::ptr::null_mut(), o) }) {
            Err(e) if e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => Ok(0),
            r => r,
        }
    }
}

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buf` outlives the operation, see `complete`.
        complete(&self.0, |h, o| unsafe { WriteFile(h, buf.as_ptr(), len, std::ptr::null_mut(), o) })
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

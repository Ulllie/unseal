//! Thin relay: browser stdio (Native Messaging) <-> agent socket. No crypto, no Noise, no tokio.
//!
//! Must send `{"command":"connected"}` within 5 s of spawn (extension timeout), so agent launch is
//! limited to ~3 s. The host exits when either side closes.
use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use unseal_localipc as lipc;

/// Starts the agent this host belongs to. `UNSEAL_AGENT_APP` overrides the app on a Mac (dev).
#[cfg(target_os = "macos")]
fn launch_agent() {
    let app = std::env::var("UNSEAL_AGENT_APP").unwrap_or_else(|_| "/Applications/Unseal.app".into());
    let _ = Command::new("/usr/bin/open").args(["-g", "-a", &app]).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

#[cfg(not(target_os = "macos"))]
fn launch_agent() {
    let Ok(me) = std::env::current_exe() else { return };
    let mut agent = Command::new(me.with_file_name(format!("unseal-agent{}", std::env::consts::EXE_SUFFIX)));
    // nobody has asked for a window
    agent.arg("--background").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::{
            Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT},
            System::{
                Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
                Threading::{CREATE_BREAKAWAY_FROM_JOB, DETACHED_PROCESS},
            },
        };
        // the agent must not keep the pipes of the browser open after this host has ended
        for h in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: changes a flag of a handle of this process; a missing one is only an error code.
            unsafe { SetHandleInformation(GetStdHandle(h), HANDLE_FLAG_INHERIT, 0) };
        }
        // browsers end everything in the job of the host together with it
        agent.creation_flags(CREATE_BREAKAWAY_FROM_JOB | DETACHED_PROCESS);
        if agent.spawn().is_ok() {
            return;
        }
        agent.creation_flags(DETACHED_PROCESS);
    }
    let _ = agent.spawn();
}

fn connect_or_launch() -> io::Result<(lipc::Reader, lipc::Writer)> {
    if let Ok(s) = lipc::connect(lipc::Endpoint::Browser) {
        return Ok(s);
    }
    launch_agent();
    let deadline = Instant::now() + Duration::from_millis(3000);
    loop {
        match lipc::connect(lipc::Endpoint::Browser) {
            Ok(s) => return Ok(s),
            Err(e) if Instant::now() >= deadline => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut rd, mut wr) = match connect_or_launch() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("unseal-nm-host: agent unreachable: {e}");
            std::process::exit(1);
        }
    };

    let hello = serde_json::to_vec(&lipc::Hello { args }).unwrap();
    if lipc::write_frame(&mut wr, &hello).is_err() {
        std::process::exit(1);
    }
    let ack: lipc::HelloAck = match lipc::read_frame(&mut rd) {
        Ok(Some(b)) => match serde_json::from_slice(&b) {
            Ok(a) => a,
            Err(_) => std::process::exit(1),
        },
        _ => std::process::exit(1),
    };
    if !ack.ok {
        eprintln!("unseal-nm-host: agent refused: {:?}", ack.error);
        std::process::exit(1);
    }

    let stdout = Arc::new(Mutex::new(io::stdout()));
    {
        let mut o = stdout.lock().unwrap();
        if lipc::nm_write(&mut *o, br#"{"command":"connected"}"#).is_err() {
            std::process::exit(0);
        }
    }

    // agent -> browser
    let out = stdout.clone();
    std::thread::spawn(move || {
        while let Ok(Some(frame)) = lipc::read_frame(&mut rd) {
            let mut o = out.lock().unwrap();
            if lipc::nm_write(&mut *o, &frame).is_err() {
                break;
            }
        }
        std::process::exit(0);
    });

    // browser -> agent
    let mut stdin = io::stdin().lock();
    while let Ok(Some(msg)) = lipc::nm_read(&mut stdin) {
        if lipc::write_frame(&mut wr, &msg).is_err() {
            break;
        }
    }
    let _ = wr.flush();
    drop(wr);
    std::process::exit(0);
}

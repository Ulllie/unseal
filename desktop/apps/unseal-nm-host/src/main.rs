//! Thin relay: browser stdio (Native Messaging) <-> agent UDS. No crypto, no Noise, no tokio.
//!
//! Must send `{"command":"connected"}` within 5 s of spawn (extension timeout), so agent launch is
//! limited to ~3 s. The host exits when either side closes.
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use unseal_localipc as lipc;

fn connect_or_launch() -> io::Result<UnixStream> {
    let path = lipc::socket_path();
    if let Ok(s) = UnixStream::connect(&path) {
        return Ok(s);
    }
    // Launch the agent via LaunchServices (UNSEAL_AGENT_APP, else /Applications/Unseal.app).
    let app = std::env::var("UNSEAL_AGENT_APP").unwrap_or_else(|_| "/Applications/Unseal.app".into());
    let _ = Command::new("/usr/bin/open").args(["-g", "-a", &app]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let deadline = Instant::now() + Duration::from_millis(3000);
    loop {
        match UnixStream::connect(&path) {
            Ok(s) => return Ok(s),
            Err(e) if Instant::now() >= deadline => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ppid = std::os::unix::process::parent_id();
    let sock = match connect_or_launch() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("unseal-nm-host: agent unreachable: {e}");
            std::process::exit(1);
        }
    };
    let mut rd = sock.try_clone().expect("clone");
    let mut wr = sock;

    let hello = serde_json::to_vec(&lipc::Hello { args, ppid }).unwrap();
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
    let t = std::thread::spawn(move || {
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

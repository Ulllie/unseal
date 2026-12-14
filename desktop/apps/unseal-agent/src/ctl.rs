//! Control socket (`ctl.sock`, 0600, same uid): line commands used by `unseal-agent ctl ...`.
//! Any program of the user can connect, so a normal build only answers `status`. Everything that changes
//! something or stands in for the user's click exists only with the `insecure-dev` feature (tests).
use std::{os::unix::fs::PermissionsExt, sync::Arc};

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
};

use crate::core::Agent;

pub fn ctl_path() -> std::path::PathBuf {
    unseal_localipc::data_dir().join("ctl.sock")
}

pub async fn serve(agent: Arc<Agent>) {
    let path = ctl_path();
    let _ = std::fs::remove_file(&path);
    let l = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(error = %e, "ctl bind failed");
            return;
        }
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    loop {
        let Ok((s, _)) = l.accept().await else {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            continue;
        };
        if s.peer_cred().map(|c| c.uid() != unsafe { libc::geteuid() }).unwrap_or(true) {
            continue;
        }
        let a = agent.clone();
        tokio::spawn(async move {
            let _ = handle(s, a).await;
        });
    }
}

async fn handle(s: UnixStream, agent: Arc<Agent>) -> std::io::Result<()> {
    let (rd, mut wr) = s.into_split();
    let mut lines = BufReader::new(rd).lines();
    let Some(line) = lines.next_line().await? else { return Ok(()) };
    #[cfg_attr(not(feature = "insecure-dev"), allow(unused_mut))]
    let mut parts = line.splitn(3, ' ');
    let cmd = parts.next().unwrap_or("");
    match cmd {
        "status" => wr.write_all(format!("{}\n{}\n", agent.status_line(), agent.about()).as_bytes()).await?,
        #[cfg(feature = "insecure-dev")]
        _ => return dev::handle(cmd, parts.next(), lines, wr, agent).await,
        #[cfg(not(feature = "insecure-dev"))]
        _ => wr.write_all(b"ERR unknown command\n").await?,
    }
    wr.shutdown().await
}

#[cfg(feature = "insecure-dev")]
mod dev {
    use std::sync::Arc;

    use tokio::{
        io::{AsyncWriteExt, BufReader, Lines},
        net::unix::{OwnedReadHalf, OwnedWriteHalf},
    };
    use unseal_phone::PairingEvent;
    use zeroize::Zeroizing;

    use crate::core::Agent;

    pub async fn handle(cmd: &str, arg: Option<&str>, mut lines: Lines<BufReader<OwnedReadHalf>>, mut wr: OwnedWriteHalf, agent: Arc<Agent>) -> std::io::Result<()> {
        match cmd {
            "pair" => match agent.start_pairing().await {
                Err(e) => wr.write_all(format!("ERR {e}\n").as_bytes()).await?,
                Ok(mut s) => {
                    wr.write_all(format!("QR {}\n", s.qr).as_bytes()).await?;
                    while let Some(ev) = s.events.recv().await {
                        let done = matches!(ev, PairingEvent::Paired { .. } | PairingEvent::Failed(_) | PairingEvent::Expired);
                        let line = match ev {
                            PairingEvent::SasReady { sas, phone_name } => format!("SAS {sas} {phone_name}\n"),
                            PairingEvent::Approving { .. } => continue,
                            PairingEvent::Paired { phone_name } => format!("PAIRED {phone_name}\n"),
                            PairingEvent::Failed(e) => format!("FAILED {e}\n"),
                            PairingEvent::Expired => "EXPIRED\n".into(),
                        };
                        wr.write_all(line.as_bytes()).await?;
                        if done {
                            break;
                        }
                    }
                }
            },
            "touch-id" => wr.write_all(format!("{}\n", agent.choose_touch_id().await.map(|_| "OK".into()).unwrap_or_else(|e| format!("ERR {e}"))).as_bytes()).await?,
            "phone" => wr.write_all(format!("{}\n", agent.choose_paired_phone().await.map(|_| "OK".into()).unwrap_or_else(|e| format!("ERR {e}"))).as_bytes()).await?,
            "confirm" => wr.write_all(if agent.confirm_pairing(&arg.unwrap_or("").replace('-', " ")) { b"OK\n" } else { b"ERR no pairing\n" }).await?,
            "cancel-pairing" => {
                agent.cancel_pairing();
                wr.write_all(b"OK\n").await?
            }
            "enroll" => {
                agent.open_enrollment();
                wr.write_all(b"OK enrollment window open (120 s)\n").await?
            }
            "offer" => wr.write_all(format!("{}\n", agent.coordinator.pending_offer().map(|o| format!("{} {}", o.user_id, o.browser)).unwrap_or_else(|| "none".into())).as_bytes()).await?,
            "accept" => {
                let r = agent.coordinator.accept_offer(arg.unwrap_or("")).await;
                wr.write_all(format!("{}\n", r.map(|_| "OK".into()).unwrap_or_else(|e| format!("ERR {e}"))).as_bytes()).await?
            }
            // advanced/dev: `import <user_id>` then the key on the NEXT line (never argv)
            "import" => {
                let uid = arg.unwrap_or("").to_string();
                let key = lines.next_line().await?.unwrap_or_default();
                let ok = !uid.is_empty() && !key.is_empty() && agent.import_key(&uid, Zeroizing::new(key));
                wr.write_all(if ok { b"OK\n" } else { b"ERR\n" }).await?
            }
            "unpair" => wr.write_all(format!("{}\n", agent.unpair().map(|_| "OK".into()).unwrap_or_else(|e| format!("ERR {e}"))).as_bytes()).await?,
            "forget-all" => wr.write_all(format!("{}\n", agent.forget_all().map(|_| "OK".into()).unwrap_or_else(|e| format!("ERR {e}"))).as_bytes()).await?,
            "port" => wr.write_all(format!("{}\n", agent.phone.session_port().map(|p| p.to_string()).unwrap_or_else(|| "closed".into())).as_bytes()).await?,
            _ => wr.write_all(b"ERR unknown command\n").await?,
        }
        wr.shutdown().await
    }
}

/// Client side: `unseal-agent ctl <cmd...>`; stdin is forwarded for `import`.
pub async fn client(args: Vec<String>) -> i32 {
    let mut s = match UnixStream::connect(ctl_path()).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("agent not running: {e}");
            return 1;
        }
    };
    let _ = s.write_all(format!("{}\n", args.join(" ")).as_bytes()).await;
    if args.first().map(|s| s.as_str()) == Some("import") {
        let mut key = String::new();
        let _ = std::io::stdin().read_line(&mut key);
        let _ = s.write_all(key.as_bytes()).await;
    }
    let (rd, _wr) = s.into_split();
    let mut lines = BufReader::new(rd).lines();
    let mut code = 0;
    while let Ok(Some(l)) = lines.next_line().await {
        println!("{l}");
        if l.starts_with("ERR") || l.starts_with("FAILED") || l.starts_with("EXPIRED") {
            code = 1;
        }
    }
    code
}

//! Control endpoint (this user only): line commands used by `unseal-agent ctl ...`.
//! Any program of the user can connect, so a normal build only answers `status` and `show`. Everything that changes
//! something or stands in for the user's click exists only with the `insecure-dev` feature (tests).
use std::{
    io::{BufRead, Write},
    sync::Arc,
};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use unseal_localipc::Endpoint;

use crate::{
    agent::Agent,
    ipc::{Listener, Stream},
};

pub async fn serve(agent: Arc<Agent>) {
    let mut l = match Listener::bind(Endpoint::Control) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(error = %e, "ctl bind failed");
            return;
        }
    };
    loop {
        let Ok(c) = l.accept().await else {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            continue;
        };
        let a = agent.clone();
        tokio::spawn(async move {
            let _ = handle(c.stream, a).await;
        });
    }
}

async fn handle(s: Box<dyn Stream>, agent: Arc<Agent>) -> std::io::Result<()> {
    let (rd, mut wr) = tokio::io::split(s);
    let mut lines = BufReader::new(rd).lines();
    let Some(line) = lines.next_line().await? else { return Ok(()) };
    #[cfg_attr(not(feature = "insecure-dev"), allow(unused_mut))]
    let mut parts = line.splitn(3, ' ');
    let cmd = parts.next().unwrap_or("");
    match cmd {
        "status" => wr.write_all(format!("{}\n{}\n", agent.status_line(), agent.about()).as_bytes()).await?,
        "show" => {
            crate::ui::bring_up();
            wr.write_all(b"OK\n").await?
        }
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
        io::{AsyncWriteExt, BufReader, Lines, ReadHalf, WriteHalf},
    };
    use unseal_phone::PairingEvent;
    use zeroize::Zeroizing;

    use crate::{agent::Agent, ipc::Stream};

    pub async fn handle(cmd: &str, arg: Option<&str>, mut lines: Lines<BufReader<ReadHalf<Box<dyn Stream>>>>, mut wr: WriteHalf<Box<dyn Stream>>, agent: Arc<Agent>) -> std::io::Result<()> {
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
            "touch-id" => wr.write_all(format!("{}\n", agent.choose_biometrics().await.map(|_| "OK".into()).unwrap_or_else(|e| format!("ERR {e}"))).as_bytes()).await?,
            "phone" => wr.write_all(format!("{}\n", agent.choose_paired_phone().await.map(|_| "OK".into()).unwrap_or_else(|e| format!("ERR {e}"))).as_bytes()).await?,
            "confirm" => wr.write_all(if agent.confirm_pairing(&arg.unwrap_or("").replace('-', " ")) { b"OK\n" } else { b"ERR no pairing\n" }).await?,
            "cancel-pairing" => {
                agent.cancel_pairing();
                wr.write_all(b"OK\n").await?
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

/// Asks the running agent of this copy of Unseal to show its window. It may be starting itself.
pub fn show_running() -> bool {
    for _ in 0..20 {
        if let Ok((rd, mut wr)) = unseal_localipc::connect(Endpoint::Control) {
            let _ = wr.write_all(b"show\n");
            return std::io::BufReader::new(rd).lines().next().is_some_and(|l| l.is_ok_and(|l| l == "OK"));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

/// Client side: `unseal-agent ctl <cmd...>`; stdin is forwarded for `import`.
pub fn client(args: Vec<String>) -> i32 {
    let (rd, mut wr) = match unseal_localipc::connect(Endpoint::Control) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("agent not running: {e}");
            return 1;
        }
    };
    let _ = wr.write_all(format!("{}\n", args.join(" ")).as_bytes());
    if args.first().map(|s| s.as_str()) == Some("import") {
        let mut key = String::new();
        let _ = std::io::stdin().read_line(&mut key);
        let _ = wr.write_all(key.as_bytes());
    }
    let mut code = 0;
    for l in std::io::BufReader::new(rd).lines().map_while(Result::ok) {
        println!("{l}");
        if l.starts_with("ERR") || l.starts_with("FAILED") || l.starts_with("EXPIRED") {
            code = 1;
        }
    }
    code
}

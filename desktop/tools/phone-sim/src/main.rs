//! DEV ONLY. phone-sim pair --state F --qr 'unseal://...' [--auto-confirm]
//!           phone-sim unlock --state F --addr 127.0.0.1:PORT [--deny] [--desktop HEX] [--wait SECS]
use std::{net::SocketAddr, path::PathBuf, time::Duration};

use phone_sim::SimPhone;

fn arg(n: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter().position(|x| x == n).and_then(|i| a.get(i + 1).cloned())
}

#[tokio::main]
async fn main() {
    eprintln!("phone-sim: DEV ONLY software phone (software P_unlock, no biometrics)");
    let cmd = std::env::args().nth(1).unwrap_or_default();
    let state = PathBuf::from(arg("--state").unwrap_or_else(|| "phone-sim.json".into()));
    let mut p = SimPhone::load_or_create(&state, "Sim iPhone");
    match cmd.as_str() {
        "pair" => {
            let qr = arg("--qr").expect("--qr");
            let auto = std::env::args().any(|a| a == "--auto-confirm");
            match p.pair(&qr, |sas| {
                println!("SAS {sas}");
                if auto { return true; }
                println!("Codes match? [y/N]");
                let mut l = String::new();
                std::io::stdin().read_line(&mut l).ok();
                l.trim().eq_ignore_ascii_case("y")
            }).await {
                Ok(sas) => { p.save(&state); println!("PAIRED (SAS {sas})"); }
                Err(e) => { println!("PAIR FAILED: {e}"); std::process::exit(1); }
            }
        }
        "unlock" => {
            let addr: SocketAddr = arg("--addr").expect("--addr").parse().expect("addr");
            let desktop = arg("--desktop").or_else(|| p.desktops.keys().next().cloned()).expect("not paired");
            let wait = arg("--wait").and_then(|s| s.parse().ok()).unwrap_or(10u64);
            let deny = std::env::args().any(|a| a == "--deny");
            match p.unlock(&desktop, addr, !deny, Duration::from_secs(wait)).await {
                Ok(r) => println!("RESULT {}", r.join(",")),
                Err(e) => { println!("UNLOCK FAILED: {e}"); std::process::exit(1); }
            }
        }
        _ => { eprintln!("usage: phone-sim pair|unlock ..."); std::process::exit(2); }
    }
}

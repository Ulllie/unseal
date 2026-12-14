//! The socket `unseal-nm-host` connects to: one connection per browser whose extension is running.
use std::{
    os::{fd::AsRawFd, unix::fs::PermissionsExt},
    sync::{
        atomic::{AtomicI32, Ordering},
        Arc,
    },
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};
use unseal_bw::{BiometricsProvider, HostBackend};
use unseal_localipc as lipc;

static NEXT_ID: AtomicI32 = AtomicI32::new(1);

async fn read_frame(s: &mut (impl AsyncReadExt + Unpin)) -> std::io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match s.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_be_bytes(len) as usize;
    if n > lipc::MAX_FRAME {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf).await?;
    Ok(Some(buf))
}

async fn write_frame(s: &mut (impl AsyncWriteExt + Unpin), p: &[u8]) -> std::io::Result<()> {
    s.write_all(&(p.len() as u32).to_be_bytes()).await?;
    s.write_all(p).await?;
    s.flush().await
}

pub fn bind() -> std::io::Result<UnixListener> {
    let dir = lipc::data_dir();
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let path = lipc::socket_path();
    // another agent running?
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "agent already running"));
    }
    let _ = std::fs::remove_file(&path);
    let l = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok(l)
}

pub async fn serve(listener: UnixListener, backend: HostBackend, provider: Arc<dyn BiometricsProvider>, any_browser: bool) {
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                tracing::error!(error = %e, "accept failed");
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                continue;
            }
        };
        let backend = backend.clone();
        let provider = provider.clone();
        tokio::spawn(async move {
            if let Err(e) = handle(stream, backend, provider, any_browser).await {
                tracing::warn!(error = %e, "host connection ended");
            }
        });
    }
}

async fn handle(mut s: UnixStream, backend: HostBackend, provider: Arc<dyn BiometricsProvider>, any_browser: bool) -> std::io::Result<()> {
    let cred = s.peer_cred()?;
    if cred.uid() != unsafe { libc::geteuid() } {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "foreign uid"));
    }
    // Only our own nm-host, started by a properly signed app. What the client says about itself is not used.
    let fd = s.as_raw_fd();
    let browser = tokio::task::spawn_blocking(move || {
        let host = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("unseal-nm-host");
        unseal_platform_macos::browser_behind(fd, &host, any_browser).map_err(|e| e.to_string())
    })
    .await
    .map_err(std::io::Error::other)?
    .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    let hello = read_frame(&mut s).await?.ok_or_else(|| std::io::ErrorKind::UnexpectedEof)?;
    let hello: lipc::Hello = serde_json::from_slice(&hello).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    tracing::info!(id, args = ?hello.args, browser, "nm-host connected");
    let mut rx = backend.register_host(id);
    provider.on_host_connected(id, browser).await;
    let ack = serde_json::to_vec(&lipc::HelloAck { ok: true, id, error: None }).unwrap();
    write_frame(&mut s, &ack).await?;

    let (mut rd, mut wr) = s.into_split();
    let writer = tokio::spawn(async move {
        while let Some(json) = rx.recv().await {
            if write_frame(&mut wr, json.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    let res = async {
        while let Some(frame) = read_frame(&mut rd).await? {
            match std::str::from_utf8(&frame) {
                Ok(t) => backend.deliver_from_host(id, t),
                Err(_) => tracing::warn!("non-utf8 native message dropped"),
            }
        }
        Ok::<_, std::io::Error>(())
    }
    .await;
    backend.unregister_host(id);
    writer.abort();
    provider.on_host_disconnected(id).await;
    tracing::info!(id, "nm-host disconnected");
    res
}

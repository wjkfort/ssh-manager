use crate::models::Server;
use anyhow::{Context, Result};
use russh::client::{self, Handler};
use russh::ChannelMsg;
use std::future::Future;
use std::io::Read as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;

struct ClientHandler;

impl Handler for ClientHandler {
    type Error = anyhow::Error;

    fn check_server_key(
        &mut self,
        _server_public_key: &russh::keys::PublicKey,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        async move { Ok(true) }
    }
}

/// Connect to a server, allocate a PTY, start an interactive shell,
/// and forward terminal I/O bi-directionally.
///
/// Caller must already have the terminal in raw mode.
pub async fn connect_and_shell(server: &Server) -> Result<()> {
    let config = Arc::new(client::Config::default());
    let handler = ClientHandler;

    let addr = format!("{}:{}", server.ip, server.port);
    let mut session = client::connect(config, addr.as_str(), handler)
        .await
        .context("SSH 连接失败")?;

    session
        .authenticate_password(server.username.clone(), server.password.clone())
        .await
        .context("密码认证失败")?;

    let mut channel = session
        .channel_open_session()
        .await
        .context("无法打开 SSH 会话")?;

    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let term = std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into());
    channel
        .request_pty(false, &term, cols as u32, rows as u32, 0, 0, &[])
        .await
        .context("PTY 分配失败")?;

    channel
        .request_shell(true)
        .await
        .context("无法启动 Shell")?;

    let mut stdout = tokio::io::stdout();
    let cancel = Arc::new(AtomicBool::new(false));

    // We use spawn_blocking with poll(2) + 100ms timeout so the thread
    // can detect cancellation within 100ms of the select! loop exiting.
    //
    // Why not tokio::io::stdin()? Its internal spawn_blocking thread has
    // no cancellation handle — it keeps blocking on read(fd=0) after the
    // SSH session ends, stealing the first keypress from crossterm.
    //
    // Why not AsyncFd on /dev/tty? macOS kqueue does not support
    // EVFILT_READ on /dev/tty (returns EINVAL).
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let cancel_tx = cancel.clone();
    let join = tokio::task::spawn_blocking(move || {
        use std::os::unix::io::AsRawFd;
        let mut stdin = std::io::stdin();
        let fd = stdin.as_raw_fd();
        let mut buf = [0u8; 4096];
        loop {
            if cancel_tx.load(Ordering::SeqCst) {
                break;
            }
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ret = unsafe { libc::poll(&mut pfd, 1, 100) };
            if ret < 0 {
                break;
            }
            if ret == 0 {
                continue; // timeout, check cancel flag
            }
            if pfd.revents & libc::POLLIN != 0 {
                match stdin.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    });

    loop {
        tokio::select! {
            msg = channel.wait() => {
                match msg {
                    Some(ChannelMsg::Data { data }) => {
                        stdout.write_all(&data).await?;
                        stdout.flush().await?;
                    }
                    Some(ChannelMsg::ExitStatus { .. }) | None => break,
                    _ => {}
                }
            }
            input = rx.recv() => {
                match input {
                    Some(data) => {
                        channel.data(&data[..]).await?;
                    }
                    None => {
                        let _ = channel.eof().await;
                        break;
                    }
                }
            }
        }
    }

    // Signal the blocking thread to stop; it will exit within ~100ms.
    cancel.store(true, Ordering::SeqCst);
    let _ = join.await;

    Ok(())
}

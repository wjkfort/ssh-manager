//! SFTP file transfer through russh-sftp.
//!
//! Each TransferSession wraps a live SSH handle + SFTP session opened
//! via the "sftp" subsystem. Public methods provide the building blocks
//! for the TUI file browser: list directory, upload, download, mkdir, rm.

use crate::handler;
use crate::models::Server;
use anyhow::{Context, Result};
use russh::client;
use russh_sftp::client::SftpSession;
use std::sync::Arc;

// ------------------------------------------------------------------
// Helpers
// ------------------------------------------------------------------

/// Create all ancestor directories of `path` recursively (mkdir -p).
/// SFTP's `create_dir` only creates a single leaf, so we split the path
/// and create each segment in order. Already-existing dirs are ignored.
async fn ensure_parent_dirs(sftp: &SftpSession, path: &str) -> Result<()> {
    let clean = path.trim_end_matches('/');
    if clean.is_empty() || clean == "." || !clean.contains('/') {
        return Ok(());
    }
    // Extract the parent directory path
    let parent = match clean.rsplit_once('/') {
        Some((p, _)) => p,
        None => return Ok(()),
    };
    if parent.is_empty() || parent == "." || parent == "/" {
        return Ok(()); // root always exists
    }

    // Walk each component, building the path incrementally
    let is_abs = parent.starts_with('/');
    let parts: Vec<&str> = parent.split('/').filter(|s| !s.is_empty()).collect();
    let mut acc = if is_abs { String::from("/") } else { String::new() };
    for part in parts {
        if !acc.ends_with('/') {
            acc.push('/');
        }
        acc.push_str(part);
        let _ = sftp.create_dir(&acc).await;
    }
    Ok(())
}

/// An active SSH + SFTP session for a remote server.
pub struct TransferSession {
    /// Held to keep the SSH connection alive.
    _handle: client::Handle<handler::Handler>,
    pub sftp: Arc<SftpSession>,
    /// Default home path on the remote server.
    pub home: String,
}

/// Connect to `server`, authenticate, open SFTP subsystem.
pub async fn connect(server: &Server) -> Result<TransferSession> {
    let config = Arc::new(client::Config::default());
    let addr = format!("{}:{}", server.ip, server.port);

    let mut handle = client::connect(config, addr.as_str(), handler::Handler)
        .await
        .context("SFTP — 连接失败")?;

    handle
        .authenticate_password(server.username.clone(), server.password.clone())
        .await
        .context("SFTP — 密码认证失败")?;

    let channel = handle
        .channel_open_session()
        .await
        .context("SFTP — 无法打开通道")?;

    channel
        .request_subsystem(true, "sftp")
        .await
        .context("SFTP — 子系统请求失败 (服务器可能未开启 SFTP)")?;

    let sftp = Arc::new(
        SftpSession::new(channel.into_stream())
            .await
            .context("SFTP — 会话初始化失败")?
    );

    let home = sftp
        .canonicalize(".")
        .await
        .unwrap_or_else(|_| "/".into());

    Ok(TransferSession {
        _handle: handle,
        sftp,
        home,
    })
}

/// A file entry visible in the panel.
#[derive(Debug, Clone)]
pub struct RemoteEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: i64,
}

/// List remote directory contents.
pub async fn read_dir(sftp: &SftpSession, path: &str) -> Result<Vec<RemoteEntry>> {
    let mut entries = Vec::new();
    for e in sftp
        .read_dir(path)
        .await
        .context("SFTP — 读取目录失败")?
    {
        let name = e.file_name().to_string();
        if name == "." || name == ".." {
            continue;
        }
        let is_dir = e.file_type().is_dir();
        let size = if is_dir {
            0
        } else {
            e.metadata().len()
        };
        let mtime = e.metadata().mtime.unwrap_or(0) as i64;
        entries.push(RemoteEntry { name, is_dir, size, mtime });
    }
    entries.sort_by(|a, b| {
        a.is_dir
            .cmp(&b.is_dir)
            .reverse()
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

fn path_basename(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

fn is_cancelled(cancel: &tokio::sync::watch::Receiver<bool>) -> bool {
    *cancel.borrow()
}

fn cancel_err() -> anyhow::Error {
    anyhow::anyhow!("已取消")
}

/// Upload a local file to the remote server.
pub async fn upload_file(
    sftp: &SftpSession,
    local_path: &str,
    remote_path: &str,
    progress: tokio::sync::watch::Sender<(String, u64, u64)>,
    cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<u64> {
    use russh_sftp::protocol::OpenFlags;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    if is_cancelled(&cancel) {
        return Err(cancel_err());
    }

    // Ensure remote parent directory exists
    ensure_parent_dirs(sftp, remote_path).await
        .with_context(|| format!("无法创建远程父目录: {}", remote_path))?;

    let meta = tokio::fs::metadata(local_path)
        .await
        .with_context(|| format!("无法读取本地文件: {}", local_path))?;
    let total = meta.len();
    let label = path_basename(local_path).to_string();
    let _ = progress.send((label.clone(), 0, total));

    let mut local = tokio::fs::File::open(local_path)
        .await
        .with_context(|| format!("无法打开本地文件: {}", local_path))?;

    let mut remote = sftp
        .open_with_flags(
            remote_path,
            OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
        )
        .await
        .with_context(|| format!("无法在远程创建: {}", remote_path))?;

    let mut buf = vec![0u8; 32768];
    let mut sent: u64 = 0;
    loop {
        if is_cancelled(&cancel) {
            return Err(cancel_err());
        }
        let n = local.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        remote.write_all(&buf[..n]).await?;
        sent += n as u64;
        let _ = progress.send((label.clone(), sent, total));
    }
    remote.flush().await?;
    remote.shutdown().await?;
    Ok(sent)
}

/// Download a remote file to local disk.
pub async fn download_file(
    sftp: &SftpSession,
    remote_path: &str,
    local_path: &str,
    progress: tokio::sync::watch::Sender<(String, u64, u64)>,
    cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<u64> {
    use russh_sftp::protocol::OpenFlags;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    if is_cancelled(&cancel) {
        return Err(cancel_err());
    }

    let mut remote = sftp
        .open_with_flags(remote_path, OpenFlags::READ)
        .await
        .with_context(|| format!("无法打开远程文件: {}", remote_path))?;
    let total = remote.metadata().await.ok().map(|m| m.len()).unwrap_or(0);
    let label = path_basename(remote_path).to_string();
    let _ = progress.send((label.clone(), 0, total));

    let mut local = tokio::fs::File::create(local_path)
        .await
        .with_context(|| format!("无法创建本地文件: {}", local_path))?;

    let mut buf = vec![0u8; 32768];
    let mut received: u64 = 0;
    loop {
        if is_cancelled(&cancel) {
            return Err(cancel_err());
        }
        let n = remote.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        local.write_all(&buf[..n]).await?;
        received += n as u64;
        let _ = progress.send((label.clone(), received, total));
    }
    local.flush().await?;
    remote.shutdown().await?;
    Ok(received)
}

/// Upload a local directory recursively to the remote server.
pub async fn upload_dir(
    sftp: &SftpSession,
    local_dir: &str,
    remote_dir: &str,
    progress: tokio::sync::watch::Sender<(String, u64, u64)>,
    cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<u64> {
    if is_cancelled(&cancel) {
        return Err(cancel_err());
    }

    let mut total_bytes: u64 = 0;

    // Ensure remote parent dirs exist, then create the target dir
    ensure_parent_dirs(sftp, remote_dir).await
        .with_context(|| format!("无法创建远程目录: {}", remote_dir))?;
    let _ = sftp.create_dir(remote_dir).await;

    let mut entries = tokio::fs::read_dir(local_dir)
        .await
        .with_context(|| format!("无法读取本地目录: {}", local_dir))?;

    while let Some(entry) = entries.next_entry().await? {
        if is_cancelled(&cancel) {
            return Err(cancel_err());
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let local_path = format!("{}/{}", local_dir.trim_end_matches('/'), name);
        let remote_path = format!("{}/{}", remote_dir.trim_end_matches('/'), name);
        let file_type = entry.file_type().await?;

        if file_type.is_dir() {
            let bytes = Box::pin(upload_dir(
                sftp,
                &local_path,
                &remote_path,
                progress.clone(),
                cancel.clone(),
            ))
            .await?;
            total_bytes += bytes;
        } else if file_type.is_file() {
            let bytes = upload_file(
                sftp,
                &local_path,
                &remote_path,
                progress.clone(),
                cancel.clone(),
            )
            .await?;
            total_bytes += bytes;
        }
    }

    Ok(total_bytes)
}

/// Download a remote directory recursively to local disk.
pub async fn download_dir(
    sftp: &SftpSession,
    remote_dir: &str,
    local_dir: &str,
    progress: tokio::sync::watch::Sender<(String, u64, u64)>,
    cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<u64> {
    if is_cancelled(&cancel) {
        return Err(cancel_err());
    }

    let mut total_bytes: u64 = 0;

    // Create local directory
    tokio::fs::create_dir_all(local_dir)
        .await
        .with_context(|| format!("无法创建本地目录: {}", local_dir))?;

    let entries = read_dir(sftp, remote_dir).await?;

    for entry in entries {
        if is_cancelled(&cancel) {
            return Err(cancel_err());
        }
        let remote_path = format!("{}/{}", remote_dir.trim_end_matches('/'), entry.name);
        let local_path = format!("{}/{}", local_dir.trim_end_matches('/'), entry.name);

        if entry.is_dir {
            let bytes = Box::pin(download_dir(
                sftp,
                &remote_path,
                &local_path,
                progress.clone(),
                cancel.clone(),
            ))
            .await?;
            total_bytes += bytes;
        } else {
            let bytes = download_file(
                sftp,
                &remote_path,
                &local_path,
                progress.clone(),
                cancel.clone(),
            )
            .await?;
            total_bytes += bytes;
        }
    }

    Ok(total_bytes)
}
#[allow(dead_code)]
pub async fn create_dir(sftp: &SftpSession, path: &str) -> Result<()> {
    sftp.create_dir(path)
        .await
        .with_context(|| format!("创建目录失败: {}", path))
}

/// Delete a remote file.
pub async fn remove_file(sftp: &SftpSession, path: &str) -> Result<()> {
    sftp.remove_file(path)
        .await
        .with_context(|| format!("删除文件失败: {}", path))
}

/// Delete a remote directory.
pub async fn remove_dir(sftp: &SftpSession, path: &str) -> Result<()> {
    sftp.remove_dir(path)
        .await
        .with_context(|| format!("删除目录失败: {}", path))
}

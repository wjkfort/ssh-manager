use crate::models::{FileEntry, Server};
use crate::transfer;
use anyhow::{Context, Result};
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;

// ------------------------------------------------------------------
// Data structures
// ------------------------------------------------------------------

/// Which panel currently has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Local,
    Remote,
}

/// State of one file-browser panel.
#[derive(Debug, Clone)]
pub struct TransferPanel {
    pub path: String,
    pub entries: Vec<FileEntry>,
    /// Unfiltered snapshot from the last directory load.
    pub base_entries: Vec<FileEntry>,
    pub selected: usize,
}

/// Progress tracking for a transfer.
pub struct TransferProgress {
    pub filename: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// File transfer mode state.
pub struct TransferState {
    pub server_name: String,
    pub session: Option<transfer::TransferSession>,
    pub local: TransferPanel,
    pub remote: TransferPanel,
    pub active_panel: Panel,
    pub progress: Option<TransferProgress>,
    /// Latest progress from the worker (`filename`, `bytes_done`, `bytes_total`).
    progress_rx: Option<tokio::sync::watch::Receiver<(String, u64, u64)>>,
    pub confirm_delete: Option<(Panel, String, bool)>,
    pub transfer_task: Option<tokio::task::JoinHandle<Result<String, anyhow::Error>>>,
    pub cancel: Option<tokio::sync::watch::Sender<bool>>,
    /// Fuzzy-filter string for file search (empty = no filter).
    pub filter: String,
    /// Whether the user is currently typing a filter (/ mode).
    pub search_mode: bool,
}

// ------------------------------------------------------------------
// Public API — called from App event loop
// ------------------------------------------------------------------

impl TransferState {
    /// Connect to a server over SFTP and initialise both panels.
    pub async fn connect(server: &Server) -> Result<Self> {
        let session = transfer::connect(server).await?;
        let home = session.home.clone();
        let sftp_home = home.clone();

        let local_entries: Vec<FileEntry> = tokio::task::spawn_blocking(|| list_local_dir("."))
            .await
            .context("读取本地目录失败")?
            .unwrap_or_default();

        let remote_entries: Vec<FileEntry> = transfer::read_dir(&session.sftp, &sftp_home)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|e| FileEntry {
                name: e.name,
                is_dir: e.is_dir,
                size: e.size,
                mtime: e.mtime,
            })
            .collect();

        let local_path = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "/".into());

        Ok(Self {
            server_name: server.name.clone(),
            session: Some(session),
            local: TransferPanel {
                path: local_path,
                entries: local_entries.clone(),
                base_entries: local_entries,
                selected: 0,
            },
            remote: TransferPanel {
                path: home,
                entries: remote_entries.clone(),
                base_entries: remote_entries,
                selected: 0,
            },
            active_panel: Panel::Remote,
            progress: None,
            progress_rx: None,
            confirm_delete: None,
            transfer_task: None,
            cancel: None,
            filter: String::new(),
            search_mode: false,
        })
    }

    /// Per-frame async maintenance: refresh empty panels, handle remote deletes,
    /// poll transfer task completion.
    pub async fn tick(&mut self, status: &mut String) {
        // Refresh local panel if base_entries is empty
        if self.local.base_entries.is_empty() {
            if let Ok(entries) = list_local_dir(&self.local.path) {
                self.local.base_entries = entries;
                self.local.entries = Self::apply_filter_to(&self.filter, &self.local.base_entries);
                if self.local.selected >= self.local.entries.len()
                    && !self.local.entries.is_empty()
                {
                    self.local.selected = self.local.entries.len() - 1;
                }
            }
        }

        // Refresh remote panel if base_entries is empty
        if self.remote.base_entries.is_empty() {
            if let Some(ref session) = self.session {
                if let Ok(entries) = transfer::read_dir(&session.sftp, &self.remote.path).await {
                    let mapped: Vec<FileEntry> = entries
                        .into_iter()
                        .map(|e| FileEntry {
                            name: e.name,
                            is_dir: e.is_dir,
                            size: e.size,
                            mtime: e.mtime,
                        })
                        .collect();
                    self.remote.base_entries = mapped;
                    self.remote.entries = Self::apply_filter_to(&self.filter, &self.remote.base_entries);
                    if self.remote.selected >= self.remote.entries.len()
                        && !self.remote.entries.is_empty()
                    {
                        self.remote.selected = self.remote.entries.len() - 1;
                    }
                }
            }
        }

        // Re-apply filter if the active panel has base_entries but empty entries
        // (triggered after an async remote delete clears entries)
        {
            let panel = match self.active_panel {
                Panel::Local => &mut self.local,
                Panel::Remote => &mut self.remote,
            };
            if panel.entries.is_empty() && !panel.base_entries.is_empty() {
                panel.entries = Self::apply_filter_to(&self.filter, &panel.base_entries);
                if panel.selected >= panel.entries.len() && !panel.entries.is_empty() {
                    panel.selected = panel.entries.len() - 1;
                }
            }
        }

        // Handle remote delete (local is synchronous in handle_key)
        if let Some((Panel::Remote, ref path, is_dir)) = self.confirm_delete {
            if let Some(ref session) = self.session {
                let result = if is_dir {
                    transfer::remove_dir(&session.sftp, path).await
                } else {
                    transfer::remove_file(&session.sftp, path).await
                };
                match result {
                    Ok(()) => {
                        self.remote.entries.clear();
                        self.remote.base_entries.clear();
                        *status = "已删除".into();
                    }
                    Err(e) => {
                        *status = format!("删除失败: {:#}", e);
                    }
                }
            }
            self.confirm_delete = None;
        }

        // Sync live progress from the worker into UI state
        if let Some(ref rx) = self.progress_rx {
            let (name, done, total) = rx.borrow().clone();
            if let Some(ref mut prog) = self.progress {
                prog.filename = name;
                prog.bytes_done = done;
                prog.bytes_total = total;
            }
        }

        // Poll transfer task — check if completed
        let transfer_done = self
            .transfer_task
            .as_ref()
            .map(|t| t.is_finished())
            .unwrap_or(false);

        if transfer_done {
            if let Some(task) = self.transfer_task.take() {
                match task.await {
                    Ok(Ok(msg)) => *status = msg,
                    Ok(Err(e)) => {
                        let msg = format!("{:#}", e);
                        *status = if msg.contains("已取消") {
                            "传输已取消".into()
                        } else {
                            format!("传输失败: {}", msg)
                        };
                    }
                    Err(_) => *status = "传输任务异常".into(),
                }
            }
            self.progress = None;
            self.progress_rx = None;
            self.cancel = None;
            self.local.entries.clear();
            self.local.base_entries.clear();
            self.remote.entries.clear();
            self.remote.base_entries.clear();
        }
    }

    /// Handle a key press while in transfer mode.
    /// Returns `true` when the user wants to exit transfer mode (Esc).
    pub fn handle_key(&mut self, key: KeyEvent, status: &mut String) -> bool {
        // Borrow-checker workaround: extract action before calling methods on self
        struct Action {
            kind: String, // "upload" | "download" | "delete" | "exit"
            source: String,
            dest: String,
            name: String,
            is_dir: bool,
        }

        let action = {
            // --- Search mode ---
            if self.search_mode {
                match key.code {
                    KeyCode::Esc => {
                        self.filter.clear();
                        self.search_mode = false;
                        self.reapply_filter_to_active();
                    }
                    KeyCode::Enter => {
                        self.search_mode = false;
                    }
                    KeyCode::Backspace => {
                        self.filter.pop();
                        self.reapply_filter_to_active();
                    }
                    KeyCode::Char(ch) => {
                        self.filter.push(ch);
                        self.reapply_filter_to_active();
                    }
                    _ => {}
                }
                return false;
            }

            // Handle confirm-delete sub-mode first
            if self.confirm_delete.is_some() {
                match key.code {
                    KeyCode::Char('y') | KeyCode::Char('Y') => {
                        let (panel, path, is_dir) =
                            self.confirm_delete.as_ref().map(|(p, path, d)| (*p, path.clone(), *d)).unwrap();
                        if panel == Panel::Local {
                            // Synchronous local delete
                            let result = if is_dir {
                                std::fs::remove_dir_all(&path)
                            } else {
                                std::fs::remove_file(&path)
                            };
                            match result {
                                Ok(()) => {
                                    self.local.entries.clear();
                                    self.local.base_entries.clear();
                                    *status = "已删除".into();
                                }
                                Err(e) => {
                                    *status = format!("删除失败: {}", e);
                                }
                            }
                            self.confirm_delete = None;
                        }
                        // Remote delete is left for tick() to handle asynchronously
                    }
                    KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                        self.confirm_delete = None;
                    }
                    _ => {}
                }
                return false;
            }

            let panel = match self.active_panel {
                Panel::Local => &mut self.local,
                Panel::Remote => &mut self.remote,
            };

            match key.code {
                KeyCode::Esc => {
                    // Cancel in-flight transfer instead of leaving the mode
                    if self.transfer_task.is_some() {
                        if let Some(ref cancel) = self.cancel {
                            let _ = cancel.send(true);
                        }
                        *status = "正在取消传输...".into();
                        return false;
                    }
                    *status = "已退出文件传输".into();
                    return true;
                }
                KeyCode::Tab => {
                    self.filter.clear();
                    self.search_mode = false;
                    self.reapply_filter_to_active();
                    self.active_panel = match self.active_panel {
                        Panel::Local => Panel::Remote,
                        Panel::Remote => Panel::Local,
                    };
                    return false;
                }
                KeyCode::Char('/') => {
                    self.filter.clear();
                    self.search_mode = true;
                    return false;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if panel.selected > 0 {
                        panel.selected -= 1;
                    }
                    return false;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if panel.selected + 1 < panel.entries.len() {
                        panel.selected += 1;
                    }
                    return false;
                }
                KeyCode::Enter => {
                    if !panel.entries.is_empty() && panel.entries[panel.selected].is_dir {
                        self.navigate_into();
                    }
                    return false;
                }
                KeyCode::Backspace => {
                    self.navigate_up();
                    return false;
                }
                KeyCode::Char('u') => {
                    if self.active_panel == Panel::Local && !self.local.entries.is_empty() {
                        let e = &self.local.entries[self.local.selected];
                        let local_path =
                            format!("{}/{}", self.local.path.trim_end_matches('/'), e.name);
                        let remote_path =
                            format!("{}/{}", self.remote.path.trim_end_matches('/'), e.name);
                        Some(Action {
                            kind: "upload".into(),
                            source: local_path,
                            dest: remote_path,
                            name: e.name.clone(),
                            is_dir: e.is_dir,
                        })
                    } else {
                        None
                    }
                }
                KeyCode::Char('w') => {
                    if self.active_panel == Panel::Remote && !self.remote.entries.is_empty() {
                        let e = &self.remote.entries[self.remote.selected];
                        let remote_path =
                            format!("{}/{}", self.remote.path.trim_end_matches('/'), e.name);
                        let local_path =
                            format!("{}/{}", self.local.path.trim_end_matches('/'), e.name);
                        Some(Action {
                            kind: "download".into(),
                            source: remote_path,
                            dest: local_path,
                            name: e.name.clone(),
                            is_dir: e.is_dir,
                        })
                    } else {
                        None
                    }
                }
                KeyCode::Delete => {
                    if !panel.entries.is_empty() {
                        let e = &panel.entries[panel.selected];
                        let full_path =
                            format!("{}/{}", panel.path.trim_end_matches('/'), e.name);
                        self.confirm_delete =
                            Some((self.active_panel, full_path, e.is_dir));
                    }
                    None
                }
                _ => None,
            }
        }; // borrows end here

        if let Some(a) = action {
            self.start_transfer(&a.kind, a.source, a.dest, a.name, a.is_dir, status);
        }

        false
    }
}

// ------------------------------------------------------------------
// Private helpers
// ------------------------------------------------------------------

impl TransferState {
    /// Apply the current filter to a base-entries snapshot.
    fn apply_filter_to(filter: &str, base: &[FileEntry]) -> Vec<FileEntry> {
        if filter.is_empty() {
            base.to_vec()
        } else {
            base.iter()
                .filter(|e| fuzzy_match(filter, &e.name))
                .cloned()
                .collect()
        }
    }

    /// Re-apply filter to the currently active panel's entries from base_entries.
    fn reapply_filter_to_active(&mut self) {
        let panel = match self.active_panel {
            Panel::Local => &mut self.local,
            Panel::Remote => &mut self.remote,
        };
        let filtered = Self::apply_filter_to(&self.filter, &panel.base_entries);
        panel.entries = filtered;
        if panel.selected >= panel.entries.len() && !panel.entries.is_empty() {
            panel.selected = panel.entries.len() - 1;
        } else if panel.entries.is_empty() {
            panel.selected = 0;
        }
    }

    /// Navigate into the selected directory.
    fn navigate_into(&mut self) {
        let panel = match self.active_panel {
            Panel::Local => &mut self.local,
            Panel::Remote => &mut self.remote,
        };
        if panel.entries.is_empty() {
            return;
        }
        let entry = &panel.entries[panel.selected];
        if !entry.is_dir {
            return;
        }
        let new_path = format!("{}/{}", panel.path.trim_end_matches('/'), entry.name);
        panel.path = new_path;
        panel.selected = 0;
        panel.entries.clear();
        panel.base_entries.clear();
        self.filter.clear();
        self.search_mode = false;
    }

    /// Navigate up one directory level.
    fn navigate_up(&mut self) {
        let panel = match self.active_panel {
            Panel::Local => &mut self.local,
            Panel::Remote => &mut self.remote,
        };
        if let Some(parent) = panel.path.trim_end_matches('/').rsplit_once('/') {
            panel.path = if parent.0.is_empty() {
                "/".into()
            } else {
                parent.0.into()
            };
            panel.selected = 0;
            panel.entries.clear();
            panel.base_entries.clear();
            self.filter.clear();
            self.search_mode = false;
        }
    }

    /// Start an async upload or download.
    fn start_transfer(
        &mut self,
        direction: &str,
        source: String,
        dest: String,
        filename: String,
        is_dir: bool,
        status: &mut String,
    ) {
        if self.transfer_task.is_some() {
            *status = "已有传输进行中，请等待完成或按 Esc 取消".into();
            return;
        }

        let sftp = match self.session {
            Some(ref session) => session.sftp.clone(),
            None => {
                *status = "SFTP 会话未建立".into();
                return;
            }
        };

        // Seed total for single-file upload so the bar isn't stuck at 0% before the first chunk.
        let initial_total = if direction == "upload" && !is_dir {
            std::fs::metadata(&source).map(|m| m.len()).unwrap_or(0)
        } else if direction == "download" && !is_dir {
            // Prefer the size already listed in the remote panel.
            self.remote
                .entries
                .iter()
                .find(|e| e.name == filename)
                .map(|e| e.size)
                .unwrap_or(0)
        } else {
            0
        };

        let (progress_tx, progress_rx) =
            tokio::sync::watch::channel((filename.clone(), 0u64, initial_total));
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);

        let handle: tokio::task::JoinHandle<Result<String, anyhow::Error>> =
            match (direction, is_dir) {
                ("upload", false) => {
                    let src = source.clone();
                    let dst = dest.clone();
                    let name = filename.clone();
                    tokio::spawn(async move {
                        let res =
                            transfer::upload_file(&sftp, &src, &dst, progress_tx, cancel_rx)
                                .await;
                        match res {
                            Ok(n) => Ok(format!("上传完成: {} ({})", name, human_size_str(n))),
                            Err(e) => Err(e),
                        }
                    })
                }
                ("upload", true) => {
                    let src = source.clone();
                    let dst = dest.clone();
                    let name = filename.clone();
                    tokio::spawn(async move {
                        let res =
                            transfer::upload_dir(&sftp, &src, &dst, progress_tx, cancel_rx)
                                .await;
                        match res {
                            Ok(n) => {
                                Ok(format!("目录上传完成: {} ({})", name, human_size_str(n)))
                            }
                            Err(e) => Err(e),
                        }
                    })
                }
                ("download", false) => {
                    let src = source.clone();
                    let dst = dest.clone();
                    let name = filename.clone();
                    tokio::spawn(async move {
                        let res = transfer::download_file(
                            &sftp,
                            &src,
                            &dst,
                            progress_tx,
                            cancel_rx,
                        )
                        .await;
                        match res {
                            Ok(n) => {
                                Ok(format!("下载完成: {} ({})", name, human_size_str(n)))
                            }
                            Err(e) => Err(e),
                        }
                    })
                }
                ("download", true) => {
                    let src = source.clone();
                    let dst = dest.clone();
                    let name = filename.clone();
                    tokio::spawn(async move {
                        let res = transfer::download_dir(
                            &sftp,
                            &src,
                            &dst,
                            progress_tx,
                            cancel_rx,
                        )
                        .await;
                        match res {
                            Ok(n) => {
                                Ok(format!("目录下载完成: {} ({})", name, human_size_str(n)))
                            }
                            Err(e) => Err(e),
                        }
                    })
                }
                _ => return,
            };

        self.transfer_task = Some(handle);
        self.cancel = Some(cancel_tx);
        self.progress_rx = Some(progress_rx);
        self.progress = Some(TransferProgress {
            filename,
            bytes_done: 0,
            bytes_total: initial_total,
        });
        *status = "传输中… Esc 取消".into();
    }
}

// ------------------------------------------------------------------
// Free helpers
// ------------------------------------------------------------------

/// Fuzzy match: every char of `pattern` must appear in `name` in order.
/// Case-insensitive.  "fz" matches "FuzzySearch", ".gi" matches ".gitignore".
fn fuzzy_match(pattern: &str, name: &str) -> bool {
    let pattern = pattern.to_lowercase();
    let mut chars = pattern.chars();
    let mut target = chars.next();
    for c in name.chars().flat_map(|c| c.to_lowercase()) {
        match target {
            Some(t) if t == c => target = chars.next(),
            Some(_) => {}
            None => return true,
        }
    }
    target.is_none()
}

fn human_size_str(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{}B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1}K", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1}M", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2}G", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

fn list_local_dir(path: &str) -> Result<Vec<FileEntry>> {
    let mut entries = Vec::new();
    let dir = std::fs::read_dir(path)
        .with_context(|| format!("无法读取本地目录: {}", path))?;
    for entry in dir {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "." || name == ".." {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let size = if is_dir {
            0
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        entries.push(FileEntry {
            name,
            is_dir,
            size,
            mtime,
        });
    }
    entries.sort_by(|a, b| {
        a.is_dir
            .cmp(&b.is_dir)
            .reverse()
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

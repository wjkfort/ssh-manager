use crate::models::{FileEntry, FormField, Server};
use crate::{ssh, storage, transfer, ui};
use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::CrosstermBackend;
use ratatui::widgets::ListState;
use ratatui::Terminal;
use std::io::{self, stdout};
use std::os::unix::io::AsRawFd;
use std::time::Duration;

pub struct App {
    pub servers: Vec<Server>,
    pub state: AppState,
    pub status_message: String,
    pub list_state: ListState,
    selected_index: usize,
}

pub enum AppState {
    List,
    Form(FormState),
    DeleteConfirm { index: usize },
    Connecting { index: usize },
    TransferConnecting { index: usize },
    Transfer(Box<TransferState>),
}

#[derive(Debug, Clone)]
pub struct FormState {
    pub title: String,
    pub fields: Vec<FormField>,
    pub active_field: usize,
    pub editing_index: Option<usize>,
}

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
    pub confirm_delete: Option<(Panel, String, bool)>,
    pub transfer_task: Option<tokio::task::JoinHandle<Result<String, anyhow::Error>>>,
    pub cancel: Option<tokio::sync::watch::Sender<bool>>,
}

impl App {
    pub fn new() -> Result<Self> {
        let mut servers = storage::load_servers().unwrap_or_default();
        servers.sort_by(|a, b| a.name.cmp(&b.name));
        let mut list_state = ListState::default();
        if !servers.is_empty() {
            list_state.select(Some(0));
        }
        Ok(Self {
            servers,
            state: AppState::List,
            status_message: String::new(),
            list_state,
            selected_index: 0,
        })
    }

    pub fn selected_index(&self) -> usize {
        if self.servers.is_empty() {
            0
        } else {
            self.selected_index.min(self.servers.len() - 1)
        }
    }

    fn next_server(&mut self) {
        if self.servers.is_empty() {
            return;
        }
        self.selected_index = (self.selected_index + 1) % self.servers.len();
        self.list_state.select(Some(self.selected_index));
    }

    fn prev_server(&mut self) {
        if self.servers.is_empty() {
            return;
        }
        self.selected_index = self
            .selected_index
            .checked_sub(1)
            .unwrap_or(self.servers.len() - 1);
        self.list_state.select(Some(self.selected_index));
    }

    fn start_add(&mut self) {
        self.state = AppState::Form(FormState {
            title: "新增服务器".into(),
            fields: vec![
                FormField::new("名称", "", false),
                FormField::new("IP  ", "", false),
                FormField::new("端口", "22", false),
                FormField::new("用户", "", false),
                FormField::new("密码", "", true),
            ],
            active_field: 0,
            editing_index: None,
        });
    }

    fn start_edit(&mut self) {
        if self.servers.is_empty() {
            self.status_message = "没有可编辑的服务器".into();
            return;
        }
        let idx = self.selected_index();
        let s = &self.servers[idx];
        self.state = AppState::Form(FormState {
            title: format!("编辑: {}", s.name),
            fields: vec![
                FormField::new("名称", &s.name, false),
                FormField::new("IP  ", &s.ip, false),
                FormField::new("端口", &s.port.to_string(), false),
                FormField::new("用户", &s.username, false),
                FormField::new("密码", &s.password, true),
            ],
            active_field: 0,
            editing_index: Some(idx),
        });
    }

    fn start_delete_confirm(&mut self) {
        if self.servers.is_empty() {
            self.status_message = "没有可删除的服务器".into();
            return;
        }
        self.state = AppState::DeleteConfirm {
            index: self.selected_index(),
        };
    }

    fn confirm_delete(&mut self, index: usize) {
        let name = self.servers[index].name.clone();
        self.servers.remove(index);
        if self.selected_index >= self.servers.len() && !self.servers.is_empty() {
            self.selected_index = self.servers.len() - 1;
        }
        self.list_state.select(if self.servers.is_empty() {
            None
        } else {
            Some(self.selected_index)
        });

        if let Err(e) = storage::save_servers(&self.servers) {
            self.status_message = format!("保存失败: {}", e);
        } else {
            self.status_message = format!("已删除 '{}'", name);
        }
        self.state = AppState::List;
    }

    fn save_form(&mut self, form: &FormState) {
        let server = Server {
            name: form.fields[0].content.clone(),
            ip: form.fields[1].content.clone(),
            port: form.fields[2].content.parse().unwrap_or(22),
            username: form.fields[3].content.clone(),
            password: form.fields[4].content.clone(),
        };

        let existing_names: Vec<String> = self
            .servers
            .iter()
            .enumerate()
            .filter(|&(i, _)| Some(i) != form.editing_index)
            .map(|(_, s)| s.name.clone())
            .collect();

        if let Err(e) = server.validate(&existing_names) {
            self.status_message = format!("校验失败: {}", e);
            return;
        }

        if let Some(idx) = form.editing_index {
            self.servers[idx] = server;
            self.status_message = "服务器已更新".into();
        } else {
            self.servers.push(server);
            self.status_message = "服务器已添加".into();
        }

        self.servers.sort_by(|a, b| a.name.cmp(&b.name));

        if let Err(e) = storage::save_servers(&self.servers) {
            self.status_message = format!("保存失败: {}", e);
        }

        self.list_state.select(if self.servers.is_empty() {
            None
        } else {
            Some(0)
        });
        self.selected_index = 0;
        self.state = AppState::List;
    }

    fn handle_list_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.next_server(),
            KeyCode::Char('k') | KeyCode::Up => self.prev_server(),
            KeyCode::Char('n') => self.start_add(),
            KeyCode::Char('e') => self.start_edit(),
            KeyCode::Char('d') => self.start_delete_confirm(),
            KeyCode::Char('t') if key.modifiers == KeyModifiers::CONTROL => {
                if !self.servers.is_empty() {
                    self.state = AppState::TransferConnecting {
                        index: self.selected_index(),
                    };
                }
            }
            KeyCode::Enter => {
                if !self.servers.is_empty() {
                    self.state = AppState::Connecting {
                        index: self.selected_index(),
                    };
                }
            }
            _ => {}
        }
    }

    fn handle_form_key(&mut self, key: KeyEvent) {
        let form = match &mut self.state {
            AppState::Form(f) => f,
            _ => return,
        };
        match key.code {
            KeyCode::Esc => {
                self.state = AppState::List;
                self.status_message = "已取消".into();
            }
            KeyCode::Tab => form.active_field = (form.active_field + 1) % form.fields.len(),
            KeyCode::BackTab => {
                form.active_field = form
                    .active_field
                    .checked_sub(1)
                    .unwrap_or(form.fields.len() - 1);
            }
            KeyCode::Enter => {
                let f = form.clone();
                self.save_form(&f);
            }
            KeyCode::Char(ch) => form.active_mut().insert_char(ch),
            KeyCode::Backspace => form.active_mut().backspace(),
            KeyCode::Delete => form.active_mut().delete(),
            KeyCode::Left => form.active_mut().cursor_left(),
            KeyCode::Right => form.active_mut().cursor_right(),
            KeyCode::Home => form.active_mut().cursor_home(),
            KeyCode::End => form.active_mut().cursor_end(),
            _ => {}
        }
    }

    fn handle_delete_key(&mut self, key: KeyEvent) {
        let index = match self.state {
            AppState::DeleteConfirm { index } => index,
            _ => return,
        };
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => self.confirm_delete(index),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                self.state = AppState::List;
                self.status_message = "已取消".into();
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Transfer mode keyboard handling
    // ------------------------------------------------------------------

    fn handle_transfer_key(&mut self, key: KeyEvent) {
        // Extract transfer action before borrowing self again
        struct Action {
            kind: String, // "upload" | "download" | "delete" | "nav_in" | "nav_up" | "exit" | "switch"
            source: String,
            dest: String,
            name: String,
            is_dir: bool,
        }

        let action = {
            let ts = match &mut self.state {
                AppState::Transfer(ts) => ts,
                _ => return,
            };

            if ts.confirm_delete.is_some() {
                match key.code {
                    KeyCode::Char('y') | KeyCode::Char('Y') => {
                        let (panel, path, is_dir) = ts.confirm_delete.take().unwrap();
                        self.do_transfer_delete(panel, &path, is_dir);
                    }
                    KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                        ts.confirm_delete = None;
                    }
                    _ => {}
                }
                return;
            }

            let panel = match ts.active_panel {
                Panel::Local => &mut ts.local,
                Panel::Remote => &mut ts.remote,
            };

            match key.code {
                KeyCode::Esc => {
                    self.state = AppState::List;
                    self.status_message = "已退出文件传输".into();
                    return;
                }
                KeyCode::Tab => {
                    ts.active_panel = match ts.active_panel {
                        Panel::Local => Panel::Remote,
                        Panel::Remote => Panel::Local,
                    };
                    return;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if panel.selected > 0 {
                        panel.selected -= 1;
                    }
                    return;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if panel.selected + 1 < panel.entries.len() {
                        panel.selected += 1;
                    }
                    return;
                }
                KeyCode::Enter => {
                    if !panel.entries.is_empty() && panel.entries[panel.selected].is_dir {
                        self.navigate_into();
                    }
                    return;
                }
                KeyCode::Backspace => {
                    self.navigate_up();
                    return;
                }
                KeyCode::Char('u') => {
                    if ts.active_panel == Panel::Local && !ts.local.entries.is_empty() {
                        let e = &ts.local.entries[ts.local.selected];
                        let local_path = format!("{}/{}", ts.local.path.trim_end_matches('/'), e.name);
                        let remote_path = format!("{}/{}", ts.remote.path.trim_end_matches('/'), e.name);
                        Some(Action { kind: "upload".into(), source: local_path, dest: remote_path, name: e.name.clone(), is_dir: e.is_dir })
                    } else { None }
                }
                KeyCode::Char('w') => {
                    if ts.active_panel == Panel::Remote && !ts.remote.entries.is_empty() {
                        let e = &ts.remote.entries[ts.remote.selected];
                        let remote_path = format!("{}/{}", ts.remote.path.trim_end_matches('/'), e.name);
                        let local_path = format!("{}/{}", ts.local.path.trim_end_matches('/'), e.name);
                        Some(Action { kind: "download".into(), source: remote_path, dest: local_path, name: e.name.clone(), is_dir: e.is_dir })
                    } else { None }
                }
                KeyCode::Delete => {
                    if !panel.entries.is_empty() {
                        let e = &panel.entries[panel.selected];
                        let full_path = format!("{}/{}", panel.path.trim_end_matches('/'), e.name);
                        ts.confirm_delete = Some((ts.active_panel, full_path, e.is_dir));
                    }
                    None
                }
                _ => None,
            }
        }; // ts borrow ends here

        if let Some(a) = action {
            self.start_transfer(&a.kind, a.source, a.dest, a.name, a.is_dir);
        }
    }

    /// Navigate into the selected directory.
    fn navigate_into(&mut self) {
        let ts = match &mut self.state {
            AppState::Transfer(ts) => ts,
            _ => return,
        };
        let panel = match ts.active_panel {
            Panel::Local => &mut ts.local,
            Panel::Remote => &mut ts.remote,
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
        // Actual refresh happens in event_loop
    }

    /// Navigate up one directory level.
    fn navigate_up(&mut self) {
        let ts = match &mut self.state {
            AppState::Transfer(ts) => ts,
            _ => return,
        };
        let panel = match ts.active_panel {
            Panel::Local => &mut ts.local,
            Panel::Remote => &mut ts.remote,
        };
        if let Some(parent) = panel.path.trim_end_matches('/').rsplit_once('/') {
            panel.path = if parent.0.is_empty() { "/".into() } else { parent.0.into() };
            panel.selected = 0;
            panel.entries.clear();
        }
    }

    /// Start an async upload or download.
    fn start_transfer(&mut self, direction: &str, source: String, dest: String, filename: String, is_dir: bool) {
        let ts = match &mut self.state {
            AppState::Transfer(ts) => ts,
            _ => return,
        };
        let sftp = match ts.session {
            Some(ref session) => session.sftp.clone(),
            None => {
                self.status_message = "SFTP 会话未建立".into();
                return;
            }
        };
        let (progress_tx, _progress_rx) = tokio::sync::watch::channel(("准备传输".into(), 0u64, 0u64));
        let (cancel_tx, _cancel_rx) = tokio::sync::watch::channel(false);

        let handle: tokio::task::JoinHandle<Result<String, anyhow::Error>> = match (direction, is_dir) {
            ("upload", false) => {
                let src = source.clone();
                let dst = dest.clone();
                let name = filename.clone();
                tokio::spawn(async move {
                    let res = transfer::upload_file(&sftp, &src, &dst, progress_tx).await;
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
                    let res = transfer::upload_dir(&sftp, &src, &dst, progress_tx).await;
                    match res {
                        Ok(n) => Ok(format!("目录上传完成: {} ({})", name, human_size_str(n))),
                        Err(e) => Err(e),
                    }
                })
            }
            ("download", false) => {
                let src = source.clone();
                let dst = dest.clone();
                let name = filename.clone();
                tokio::spawn(async move {
                    let res = transfer::download_file(&sftp, &src, &dst, progress_tx).await;
                    match res {
                        Ok(n) => Ok(format!("下载完成: {} ({})", name, human_size_str(n))),
                        Err(e) => Err(e),
                    }
                })
            }
            ("download", true) => {
                let src = source.clone();
                let dst = dest.clone();
                let name = filename.clone();
                tokio::spawn(async move {
                    let res = transfer::download_dir(&sftp, &src, &dst, progress_tx).await;
                    match res {
                        Ok(n) => Ok(format!("目录下载完成: {} ({})", name, human_size_str(n))),
                        Err(e) => Err(e),
                    }
                })
            }
            _ => return,
        };

        ts.transfer_task = Some(handle);
        ts.cancel = Some(cancel_tx);
        ts.progress = Some(TransferProgress {
            filename,
            bytes_done: 0,
            bytes_total: 0,
        });
    }

    /// Execute a delete on the transfer panel.
    fn do_transfer_delete(&mut self, panel: Panel, path: &str, is_dir: bool) {
        let ts = match &mut self.state {
            AppState::Transfer(ts) => ts,
            _ => return,
        };
        // Local delete
        if panel == Panel::Local {
            let result = if is_dir {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            };
            match result {
                Ok(()) => {
                    ts.local.entries.clear(); // trigger refresh
                    self.status_message = "已删除".into();
                }
                Err(e) => {
                    self.status_message = format!("删除失败: {}", e);
                }
            }
            return;
        }
        // Remote delete is async — handled in event_loop
    }

    // ------------------------------------------------------------------
    // Event loop
    // ------------------------------------------------------------------

    pub async fn run(&mut self) -> Result<()> {
        let mut stdout = stdout();
        crossterm::terminal::enable_raw_mode()?;
        crossterm::execute!(
            stdout,
            crossterm::terminal::EnterAlternateScreen,
            crossterm::event::EnableMouseCapture
        )?;

        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;

        let result = self.event_loop(&mut terminal).await;

        // Cleanup
        let _ = terminal.clear();
        drop(terminal);
        crossterm::terminal::disable_raw_mode()?;
        crossterm::execute!(
            io::stdout(),
            crossterm::terminal::LeaveAlternateScreen,
            crossterm::event::DisableMouseCapture
        )?;

        result
    }

    async fn event_loop(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    ) -> Result<()> {
        loop {
            terminal
                .draw(|f| ui::render(f, self))
                .context("渲染失败")?;

            if event::poll(Duration::from_millis(50))? {
                match event::read()? {
                    Event::Key(key) => {
                        if key.code == KeyCode::Char('c')
                            && key.modifiers == KeyModifiers::CONTROL
                        {
                            break;
                        }
                        match &self.state {
                            AppState::List => self.handle_list_key(key),
                            AppState::Form(_) => self.handle_form_key(key),
                            AppState::DeleteConfirm { .. } => self.handle_delete_key(key),
                            AppState::Transfer(_) => self.handle_transfer_key(key),
                            AppState::Connecting { .. } | AppState::TransferConnecting { .. } => {}
                        }
                    }
                    Event::Resize(_, _) => {}
                    _ => {}
                }
            }

            // --- SSH interactive connect (existing) ---
            if let AppState::Connecting { index } = self.state {
                let server = self.servers[index].clone();
                self.status_message = format!("正在连接 {}...", server.name);

                terminal.clear()?;
                crossterm::execute!(
                    io::stdout(),
                    crossterm::terminal::LeaveAlternateScreen,
                    crossterm::event::DisableMouseCapture
                )?;

                let ssh_result = ssh::connect_and_shell(&server).await;

                // Clear main screen + reset cursor before re-entering alt-screen
                crossterm::execute!(
                    io::stdout(),
                    crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
                    crossterm::cursor::MoveTo(0, 0),
                )?;

                let mut new_stdout = stdout();
                crossterm::execute!(
                    new_stdout,
                    crossterm::terminal::EnterAlternateScreen,
                    crossterm::event::EnableMouseCapture
                )?;

                let backend = CrosstermBackend::new(new_stdout);
                *terminal = Terminal::new(backend)?;
                terminal.clear()?;
                crossterm::execute!(io::stdout(), crossterm::cursor::MoveTo(0, 0))?;

                tokio::time::sleep(Duration::from_millis(50)).await;
                unsafe { libc::tcflush(std::io::stdin().as_raw_fd(), libc::TCIFLUSH); }
                while event::poll(Duration::from_millis(20))? {
                    let _ = event::read()?;
                }

                self.state = AppState::List;
                match ssh_result {
                    Ok(()) => self.status_message = "SSH 连接已断开".into(),
                    Err(e) => self.status_message = format!("连接失败: {:#}", e),
                }
            }

            // --- SFTP transfer connect ---
            if let AppState::TransferConnecting { index } = self.state {
                let server = self.servers[index].clone();
                self.status_message = format!("正在连接 SFTP: {}...", server.name);

                match transfer::connect(&server).await {
                    Ok(session) => {
                        let home = session.home.clone();
                        let sftp_home = home.clone();
                        // List initial directories
                        let local_entries = tokio::task::spawn_blocking(|| list_local_dir("."))
                            .await
                            .context("读取本地目录失败")?
                            .unwrap_or_default();
                        let remote_entries = transfer::read_dir(&session.sftp, &sftp_home)
                            .await
                            .unwrap_or_default()
                            .into_iter()
                            .map(|e| FileEntry { name: e.name, is_dir: e.is_dir, size: e.size, mtime: e.mtime })
                            .collect::<Vec<_>>();
                        let local_path = std::env::current_dir()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|_| "/".into());

                        self.state = AppState::Transfer(Box::new(TransferState {
                            server_name: server.name,
                            session: Some(session),
                            local: TransferPanel {
                                path: local_path,
                                entries: local_entries,
                                selected: 0,
                            },
                            remote: TransferPanel {
                                path: home,
                                entries: remote_entries,
                                selected: 0,
                            },
                            active_panel: Panel::Remote,
                            progress: None,
                            confirm_delete: None,
                            transfer_task: None,
                            cancel: None,
                        }));
                        self.status_message = "文件传输模式 | Tab 切换面板 | ↑↓ 导航 | u 上传 | w 下载 | Del 删除".into();
                    }
                    Err(e) => {
                        self.state = AppState::List;
                        self.status_message = format!("SFTP 连接失败: {:#}", e);
                    }
                }
            }

            // --- Transfer mode: refresh panels + handle async operations ---
            if let AppState::Transfer(ts) = &mut self.state {
                // Refresh local panel if empty
                if ts.local.entries.is_empty() {
                    if let Ok(entries) = list_local_dir(&ts.local.path) {
                        ts.local.entries = entries;
                        if ts.local.selected >= ts.local.entries.len() && !ts.local.entries.is_empty() {
                            ts.local.selected = ts.local.entries.len() - 1;
                        }
                    }
                }
                // Refresh remote panel if empty
                if ts.remote.entries.is_empty() {
                    if let Some(ref session) = ts.session {
                        if let Ok(entries) = transfer::read_dir(&session.sftp, &ts.remote.path).await {
                            ts.remote.entries = entries.into_iter()
                                .map(|e| FileEntry { name: e.name, is_dir: e.is_dir, size: e.size, mtime: e.mtime })
                                .collect();
                            if ts.remote.selected >= ts.remote.entries.len() && !ts.remote.entries.is_empty() {
                                ts.remote.selected = ts.remote.entries.len() - 1;
                            }
                        }
                    }
                }
                // Handle remote delete
                if let Some((panel, ref path, is_dir)) = ts.confirm_delete.clone() {
                    if panel == Panel::Remote {
                        if let Some(ref session) = ts.session {
                            let result = if is_dir {
                                transfer::remove_dir(&session.sftp, path).await
                            } else {
                                transfer::remove_file(&session.sftp, path).await
                            };
                            match result {
                                Ok(()) => {
                                    ts.remote.entries.clear(); // trigger refresh
                                    self.status_message = "已删除".into();
                                }
                                Err(e) => {
                                    self.status_message = format!("删除失败: {:#}", e);
                                }
                            }
                            ts.confirm_delete = None;
                        }
                    }
                }

                // Poll transfer task — check if completed
                let mut transfer_done = false;
                if let Some(ref task) = ts.transfer_task {
                    if task.is_finished() {
                        transfer_done = true;
                    }
                }
                if transfer_done {
                    if let Some(task) = ts.transfer_task.take() {
                        match task.await {
                            Ok(Ok(msg)) => {
                                self.status_message = msg;
                            }
                            Ok(Err(e)) => {
                                self.status_message = format!("传输失败: {:#}", e);
                            }
                            Err(_) => {
                                self.status_message = "传输任务异常".into();
                            }
                        }
                    }
                    ts.progress = None;
                    ts.local.entries.clear();
                    ts.remote.entries.clear();
                }
                if let Some((panel, ref path, is_dir)) = ts.confirm_delete.clone() {
                    if panel == Panel::Remote {
                        if let Some(ref session) = ts.session {
                            let result = if is_dir {
                                transfer::remove_dir(&session.sftp, path).await
                            } else {
                                transfer::remove_file(&session.sftp, path).await
                            };
                            match result {
                                Ok(()) => {
                                    ts.remote.entries.clear(); // trigger refresh
                                    self.status_message = "已删除".into();
                                }
                                Err(e) => {
                                    self.status_message = format!("删除失败: {:#}", e);
                                }
                            }
                            ts.confirm_delete = None;
                        }
                    }
                }
                if let Some((panel, ref path, is_dir)) = ts.confirm_delete.clone() {
                    if panel == Panel::Remote {
                        if let Some(ref session) = ts.session {
                            let result = if is_dir {
                                transfer::remove_dir(&session.sftp, path).await
                            } else {
                                transfer::remove_file(&session.sftp, path).await
                            };
                            match result {
                                Ok(()) => {
                                    ts.remote.entries.clear(); // trigger refresh
                                    self.status_message = "已删除".into();
                                }
                                Err(e) => {
                                    self.status_message = format!("删除失败: {:#}", e);
                                }
                            }
                            ts.confirm_delete = None;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

impl FormState {
    pub fn active_mut(&mut self) -> &mut FormField {
        &mut self.fields[self.active_field]
    }
}

// ------------------------------------------------------------------
// Helpers
// ------------------------------------------------------------------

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
        if name.starts_with('.') {
            continue; // skip hidden files
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let size = if is_dir {
            0
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        let mtime = entry.metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        entries.push(FileEntry { name, is_dir, size, mtime });
    }
    entries.sort_by(|a, b| {
        a.is_dir
            .cmp(&b.is_dir)
            .reverse()
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

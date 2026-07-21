use crate::app_transfer::TransferState;
use crate::models::{FormField, Server};
use crate::{ssh, storage, ui};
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
            KeyCode::Char('t')
                if key.modifiers == KeyModifiers::CONTROL && !self.servers.is_empty() =>
            {
                self.state = AppState::TransferConnecting {
                    index: self.selected_index(),
                };
            }
            KeyCode::Enter if !self.servers.is_empty() => {
                self.state = AppState::Connecting {
                    index: self.selected_index(),
                };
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
            terminal.draw(|f| ui::render(f, self)).context("渲染失败")?;

            if event::poll(Duration::from_millis(50))? {
                match event::read()? {
                    Event::Key(key) => {
                        if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL
                        {
                            break;
                        }
                        if matches!(&self.state, AppState::Transfer(_)) {
                            if let AppState::Transfer(ts) = &mut self.state {
                                if ts.handle_key(key, &mut self.status_message) {
                                    self.state = AppState::List;
                                }
                            }
                        } else {
                            match &self.state {
                                AppState::List => self.handle_list_key(key),
                                AppState::Form(_) => self.handle_form_key(key),
                                AppState::DeleteConfirm { .. } => self.handle_delete_key(key),
                                _ => {}
                            }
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
                    crossterm::event::DisableMouseCapture,
                    crossterm::cursor::Show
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
                unsafe {
                    libc::tcflush(std::io::stdin().as_raw_fd(), libc::TCIFLUSH);
                }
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

                match TransferState::connect(&server).await {
                    Ok(ts) => {
                        self.state = AppState::Transfer(Box::new(ts));
                        self.status_message =
                            "文件传输 | Tab 面板 | ↑↓ 导航 | u 上传 | w 下载 | Del 删除 | / 搜索 | Esc 退出"
                                .into();
                    }
                    Err(e) => {
                        self.state = AppState::List;
                        self.status_message = format!("SFTP 连接失败: {:#}", e);
                    }
                }
            }

            // --- Transfer mode: refresh panels + handle async operations ---
            if let AppState::Transfer(ts) = &mut self.state {
                ts.tick(&mut self.status_message).await;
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

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    pub ip: String,
    pub port: u16,
    pub username: String,
    pub password: String,
}

impl Server {
    /// Validate a server entry.
    /// `existing_names`: all server names (excluding self when editing).
    pub fn validate(&self, existing_names: &[String]) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("名称不能为空".into());
        }
        if existing_names.contains(&self.name) {
            return Err(format!("名称 '{}' 已存在", self.name));
        }
        if self.ip.trim().parse::<IpAddr>().is_err() {
            return Err(format!("IP 地址 '{}' 格式不合法", self.ip));
        }
        if self.port == 0 {
            return Err("端口范围 1-65535".into());
        }
        if self.username.trim().is_empty() {
            return Err("用户名不能为空".into());
        }
        if self.password.is_empty() {
            return Err("密码不能为空".into());
        }
        Ok(())
    }
}

/// A single field in the add/edit form.
#[derive(Debug, Clone)]
pub struct FormField {
    pub label: String,
    pub content: String,
    pub masked: bool,
    pub cursor: usize,
}

impl FormField {
    pub fn new(label: &str, initial: &str, masked: bool) -> Self {
        let cursor = initial.len();
        Self { label: label.into(), content: initial.into(), masked, cursor }
    }

    pub fn display(&self) -> String {
        if self.masked { "*".repeat(self.content.len()) } else { self.content.clone() }
    }

    pub fn insert_char(&mut self, ch: char) {
        self.content.insert(self.cursor, ch);
        self.cursor = (self.cursor + 1).min(self.content.len());
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.content.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.content.len() {
            self.content.remove(self.cursor);
        }
    }

    pub fn cursor_left(&mut self) { self.cursor = self.cursor.saturating_sub(1); }
    pub fn cursor_right(&mut self) { self.cursor = (self.cursor + 1).min(self.content.len()); }
    pub fn cursor_home(&mut self) { self.cursor = 0; }
    pub fn cursor_end(&mut self) { self.cursor = self.content.len(); }
}

/// A single file entry in the transfer panel.
#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: i64, // Unix timestamp, 0 = unknown
}

impl FileEntry {
    pub fn display_size(&self) -> String {
        if self.is_dir {
            return "<DIR>".into();
        }
        let s = self.size;
        if s < 1024 {
            format!("{} B", s)
        } else if s < 1024 * 1024 {
            format!("{:.1} KB", s as f64 / 1024.0)
        } else if s < 1024 * 1024 * 1024 {
            format!("{:.1} MB", s as f64 / (1024.0 * 1024.0))
        } else {
            format!("{:.2} GB", s as f64 / (1024.0 * 1024.0 * 1024.0))
        }
    }

    /// Format mtime as "2026-05-19 10:30" in local timezone, or "" if unknown.
    pub fn display_time(&self) -> String {
        if self.mtime == 0 {
            return String::new();
        }
        // Use libc::localtime_r to convert to local time zone
        let ts = self.mtime;
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&ts, &mut tm);
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
            )
        }
    }
}

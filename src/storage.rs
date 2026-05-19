use crate::models::Server;
use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;

#[derive(serde::Serialize, serde::Deserialize)]
struct DataFile {
    servers: Vec<Server>,
}

fn config_file_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("ssh-manager")
        .join("servers.toml")
}

pub fn load_servers() -> Result<Vec<Server>> {
    let path = config_file_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path)
        .with_context(|| format!("无法读取 {}", path.display()))?;
    let data: DataFile = toml::from_str(&content)
        .with_context(|| format!("解析错误: {}", path.display()))?;
    Ok(data.servers)
}

pub fn save_servers(servers: &[Server]) -> Result<()> {
    let path = config_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("无法创建目录 {}", parent.display()))?;
    }
    let mut sorted: Vec<Server> = servers.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let data = DataFile { servers: sorted };
    let toml_str = toml::to_string_pretty(&data).context("序列化失败")?;
    fs::write(&path, toml_str).with_context(|| format!("无法写入 {}", path.display()))?;
    Ok(())
}

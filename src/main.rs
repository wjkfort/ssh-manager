mod app;
mod app_transfer;
mod handler;
mod models;
mod ssh;
mod storage;
mod transfer;
mod ui;

use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    let mut app = app::App::new()?;
    app.run().await
}

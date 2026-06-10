use anyhow::Result;
use russh::client;

/// Shared SSH handler that accepts any server key.
pub struct Handler;

impl client::Handler for Handler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &russh::keys::PublicKey,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

// Mirrors tauri-plugin-mihomo's private REST/WS transport. Each instance has
// a separate pool and a unique IPC address. No fallback to loopback TCP.
use super::client::MihomoRestClient;
use super::stream::build_ws_url;
use futures_util::Stream;
use std::{path::PathBuf, pin::Pin, time::Duration};
use tokio_tungstenite::{client_async_with_config, connect_async_with_config, tungstenite};
use tungstenite::protocol::WebSocketConfig;

pub const LOCAL: &str = "http://localhost";
pub type Frames = Pin<Box<dyn Stream<Item = tungstenite::Result<tungstenite::Message>> + Send>>;

#[derive(Clone)]
pub struct Endpoint {
    pub client: MihomoRestClient,
    pub url: String,
    pub secret: String,
    pub ipc: Option<PathBuf>,
}
impl Endpoint {
    pub fn external(url: String, secret: String) -> Result<Self, String> {
        Ok(Self {
            client: MihomoRestClient::new(None)?,
            url,
            secret,
            ipc: None,
        })
    }
    pub fn local(path: PathBuf) -> Result<Self, String> {
        Ok(Self {
            client: MihomoRestClient::new(Some(&path))?,
            url: LOCAL.into(),
            secret: String::new(),
            ipc: Some(path),
        })
    }
    pub async fn connections(&self) -> Result<Frames, String> {
        self.stream("connections", None).await
    }
    pub async fn logs(&self) -> Result<Frames, String> {
        let config = WebSocketConfig {
            max_message_size: Some(256 * 1024),
            max_frame_size: Some(256 * 1024),
            ..Default::default()
        };
        self.stream("logs?level=debug", Some(config)).await
    }
    async fn stream(&self, path: &str, config: Option<WebSocketConfig>) -> Result<Frames, String> {
        let url = build_ws_url(&self.url, path, &self.secret)?;
        tokio::time::timeout(Duration::from_secs(5), async {
            if let Some(path) = &self.ipc {
                #[cfg(unix)]
                let stream = tokio::net::UnixStream::connect(path)
                    .await
                    .map_err(|_| "ipc_unavailable")?;
                #[cfg(windows)]
                let stream = loop {
                    match tokio::net::windows::named_pipe::ClientOptions::new().open(path) {
                        Ok(pipe) => break pipe,
                        // ERROR_PIPE_BUSY (231): wait briefly inside the outer 5s timeout.
                        Err(e) if e.raw_os_error() == Some(231) => {
                            tokio::time::sleep(Duration::from_millis(25)).await;
                        }
                        Err(_) => return Err("ipc_unavailable".to_string()),
                    }
                };
                let (ws, _) = client_async_with_config(url, stream, config)
                    .await
                    .map_err(|_| "ipc_handshake")?;
                Ok(Box::pin(ws) as Frames)
            } else {
                let (ws, _) = connect_async_with_config(url, config, false)
                    .await
                    .map_err(|_| "external_unavailable")?;
                Ok(Box::pin(ws) as Frames)
            }
        })
        .await
        .map_err(|_| "connection_timeout".to_string())?
    }
}

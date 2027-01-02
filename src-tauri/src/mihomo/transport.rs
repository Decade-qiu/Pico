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
                let stream = {
                    #[cfg(target_os = "macos")]
                    if let Some(session) = &self.client.service {
                        session.connect().await?
                    } else {
                        tokio::net::UnixStream::connect(path)
                            .await
                            .map_err(|_| "ipc_unavailable")?
                    }
                    #[cfg(not(target_os = "macos"))]
                    tokio::net::UnixStream::connect(path)
                        .await
                        .map_err(|_| "ipc_unavailable")?
                };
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

// The root-only socket is never exposed via a filesystem ACL. Each connection
// is made by the daemon and handed to the signed owner via XPC. Use the same
// request builders as external mode, but never resolve a host or follow redirects.
#[cfg(target_os = "macos")]
pub(super) async fn service_request(
    session: &std::sync::Arc<crate::core_manager::service::Session>,
    builder: reqwest::RequestBuilder,
) -> Result<reqwest::Response, String> {
    let req = builder.build().map_err(|_| "ipc_request")?;
    let timeout = req.timeout().copied().unwrap_or_else(|| {
        Duration::from_secs(if req.method() == reqwest::Method::GET {
            3
        } else {
            18
        })
    });
    tokio::time::timeout(timeout, async {
        let stream = session.connect().await?;
        send_on_stream(stream, req).await
    })
    .await
    .map_err(|_| "connection_timeout")?
}

#[cfg(target_os = "macos")]
async fn send_on_stream(
    stream: tokio::net::UnixStream,
    req: reqwest::Request,
) -> Result<reqwest::Response, String> {
    use http_body_util::{BodyExt, Full, Limited};
    use hyper::{body::Bytes, client::conn::http1, Request, Response};
    use hyper_util::rt::TokioIo;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|_| "ipc_unavailable")?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let mut request = Request::builder()
        .method(req.method())
        .uri(&req.url()[url::Position::BeforePath..])
        .header("host", "localhost")
        .header("connection", "close");
    for (name, value) in req.headers() {
        request = request.header(name, value);
    }
    let bytes = match req.body() {
        Some(body) => body.as_bytes().ok_or("ipc_request")?,
        None => &[],
    };
    let request = request
        .body(Full::new(Bytes::copy_from_slice(bytes)))
        .map_err(|_| "ipc_request")?;
    let response = sender
        .send_request(request)
        .await
        .map_err(|_| "ipc_unavailable")?;
    let (parts, body) = response.into_parts();
    let bytes = Limited::new(body, 64 * 1024 * 1024)
        .collect()
        .await
        .map_err(|_| "ipc_response")?
        .to_bytes();
    Ok(Response::from_parts(parts, bytes).into())
}

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
async fn service_http_preserves_origin_form_and_payload() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (stream, mut server) = tokio::net::UnixStream::pair().unwrap();
    let req = reqwest::Client::new()
        .put("http://localhost/configs?force=true")
        .json(&serde_json::json!({"payload":"rules: []"}))
        .build()
        .unwrap();
    let peer = tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        let mut len = 0;
        while !buf[..len].ends_with(br#"{"payload":"rules: []"}"#) {
            let n = server.read(&mut buf[len..]).await.unwrap();
            assert!(n > 0);
            len += n;
        }
        let text = std::str::from_utf8(&buf[..len]).unwrap();
        assert!(text.starts_with("PUT /configs?force=true HTTP/1.1\r\n"));
        assert!(text.contains("content-type: application/json"));
        server
            .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
            .await
            .unwrap();
    });
    let response = tokio::time::timeout(Duration::from_secs(3), send_on_stream(stream, req))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response.status(), 204);
    peer.await.unwrap();
}

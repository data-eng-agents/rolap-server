//! Management IPC client for rolap-server (ADR-0006).
//!
//! Protocol: one JSON request per line (`{"id":N,"method":"...","params":{...}}`),
//! one JSON response per line (`{"id":N,"result":...}` or `{"id":N,"error":"..."}`).
//! Newline-delimited JSON is framing enough for local IPC and trivial to debug.
//!
//! Transport: Unix domain socket on Unix, TCP loopback on Windows.

use serde::{Deserialize, Serialize};

/// A management request to the server.
#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

/// A management response from the server.
#[derive(Debug, Clone, Deserialize)]
pub struct Response {
    #[allow(dead_code)]
    pub id: u64,
    #[serde(default)]
    pub result: Option<serde_json::Value>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Send one request and await the matching response (by id).
pub async fn call(
    socket_path: &str,
    method: &str,
    params: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let mut stream = connect(socket_path).await?;
    let req = Request {
        id: 1,
        method: method.to_string(),
        params,
    };
    let line = serde_json::to_string(&req).map_err(|e| e.to_string())?;
    tokio::io::AsyncWriteExt::write_all(&mut stream, line.as_bytes())
        .await
        .map_err(|e| format!("write failed: {e}"))?;
    tokio::io::AsyncWriteExt::write_all(&mut stream, b"\n")
        .await
        .map_err(|e| format!("write failed: {e}"))?;
    tokio::io::AsyncWriteExt::flush(&mut stream)
        .await
        .map_err(|e| format!("write failed: {e}"))?;

    // Read response line manually (no BufReader to avoid std::io::Read requirement)
    let mut buf = vec![0u8; 1024];
    let mut line_buf = String::new();
    loop {
        let n = match tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => return Err(format!("read failed: {e}")),
        };
        let chunk = std::str::from_utf8(&buf[..n]).unwrap_or("");
        line_buf.push_str(chunk);
        if let Some(nl_pos) = line_buf.find('\n') {
            let line = line_buf[..nl_pos].trim_end_matches('\r');
            let resp: Response =
                serde_json::from_str(line).map_err(|e| format!("bad response: {e}"))?;
            if let Some(err) = resp.error {
                return Err(err);
            }
            return Ok(resp.result.unwrap_or(serde_json::Value::Null));
        }
    }
    Err("incomplete response".to_string())
}

#[cfg(unix)]
async fn connect(path: &str) -> Result<tokio::net::UnixStream, String> {
    tokio::net::UnixStream::connect(path)
        .await
        .map_err(|e| format!("cannot connect to {path}: {e}"))
}

#[cfg(windows)]
async fn connect(_path: &str) -> Result<tokio::net::TcpStream, String> {
    let port = 18081;
    tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .map_err(|e| format!("cannot connect to 127.0.0.1:{port}: {e}"))
}

/// Default socket path: platform-appropriate.
pub fn default_socket_path() -> String {
    if cfg!(windows) {
        "127.0.0.1:18081".to_string()
    } else {
        let base = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
        format!("{base}/rolap-management.sock")
    }
}

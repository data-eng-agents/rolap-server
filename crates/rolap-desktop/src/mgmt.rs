//! Management IPC server (ADR-0006).
//!
//! Listens on a Unix domain socket (Windows: TCP loopback) for JSON-RPC-style
//! management requests from the desktop app. Protocol: one JSON request per
//! line (`{"id":N,"method":"...","params":{...}}`), one JSON response per
//! line. Newline-delimited JSON is framing enough for local IPC.
//!
//! Methods: `health`, `schema.list`, `schema.load`, `schema.reload`,
//! `server.info`.

use tracing::warn;

/// Spawn the management server as a background task.
pub fn spawn(socket_path: String) {
    tauri::async_runtime::spawn(async move {
        if let Err(e) = serve(&socket_path).await {
            tracing::error!(error = %e, "management IPC server exited");
        }
    });
}

#[cfg(unix)]
async fn serve(socket_path: &str) -> anyhow::Result<()> {
    use std::path::Path;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    if Path::new(socket_path).exists() {
        std::fs::remove_file(socket_path)?;
    }
    let listener = UnixListener::bind(socket_path)?;
    tracing::info!(socket = %socket_path, "management IPC listening");
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(async move {
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) => break,
                    Ok(_) => {
                        let resp = handle_request(line.trim());
                        if let Err(e) = write_half.write_all(resp.as_bytes()).await {
                            warn!(error = %e, "write failed");
                            break;
                        }
                        if let Err(e) = write_half.flush().await {
                            warn!(error = %e, "flush failed");
                            break;
                        }
                    }
                    Err(e) => {
                        warn!(error = %e, "read failed");
                        break;
                    }
                }
            }
        });
    }
}

#[cfg(windows)]
async fn serve(addr: &str) -> anyhow::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind(addr).await?;
    tracing::info!(addr = %addr, "management IPC listening (TCP)");
    loop {
        let (mut stream, _) = listener.accept().await?;
        tokio::spawn(async move {
            let mut buf = vec![0u8; 1024];
            let mut line_buf = String::new();
            loop {
                // Read a chunk
                let n = match stream.read(&mut buf).await {
                    Ok(0) => break, // EOF
                    Ok(n) => n,
                    Err(e) => {
                        warn!(error = %e, "read failed");
                        break;
                    }
                };
                // Process the chunk, looking for newlines
                let chunk = std::str::from_utf8(&buf[..n]).unwrap_or("");
                line_buf.push_str(chunk);
                while let Some(nl_pos) = line_buf.find('\n') {
                    let line = line_buf[..nl_pos].trim_end_matches('\r').to_string();
                    line_buf.drain(..=nl_pos);
                    let resp = handle_request(&line);
                    if let Err(e) = stream.write_all(resp.as_bytes()).await {
                        warn!(error = %e, "write failed");
                        return;
                    }
                }
            }
        });
    }
}

/// Handle one JSON request line, return the JSON response line.
fn handle_request(line: &str) -> String {
    let req: serde_json::Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return format!("{{\"error\":\"bad request: {e}\"}}\n"),
    };
    let id = req.get("id").cloned().unwrap_or(serde_json::Value::Null);
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = req.get("params").cloned();
    let result = dispatch(method, params);
    let response = match result {
        Ok(v) => serde_json::json!({ "id": id, "result": v }),
        Err(e) => serde_json::json!({ "id": id, "error": e }),
    };
    format!("{}\n", serde_json::to_string(&response).unwrap_or_default())
}

fn dispatch(method: &str, _params: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    match method {
        "health" => Ok(serde_json::json!({ "status": "ok" })),
        "schema.list" => Ok(serde_json::json!({ "schemas": [] })),
        "schema.load" => Err("schema.load not yet wired".to_string()),
        "schema.reload" => Err("schema.reload not yet wired".to_string()),
        "server.info" => Ok(serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "backend": "clickhouse",
            "uptime": "0s",
        })),
        other => Err(format!("unknown method '{other}'")),
    }
}

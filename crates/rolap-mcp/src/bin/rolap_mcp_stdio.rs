//! Line-delimited JSON-RPC 2.0 stdio bridge (`rolap-mcp-stdio`) for AI desktop
//! clients (Claude Desktop, Cursor, VS Code Copilot).
//!
//! Forwards every MCP request to `ROLAP_URL/mcp` (default `http://127.0.0.1:8081/mcp`)
//! using `ROLAP_USERNAME` / `ROLAP_PASSWORD` Basic Auth so the running server's
//! semantic catalogs, ADR-0001 RLS policies, governor, and Turso audit trail
//! govern every agent call identically to HTTP.

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let base_url = std::env::var("ROLAP_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8081".to_string());
    let endpoint = if base_url.ends_with("/mcp") {
        base_url
    } else {
        format!("{base_url}/mcp")
    };
    let username = std::env::var("ROLAP_USERNAME").ok();
    let password = std::env::var("ROLAP_PASSWORD").ok();

    let client = reqwest::Client::builder().no_proxy().build()?;
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin).lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = reader.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(payload) = serde_json::from_str::<Value>(trimmed) else {
            let err = serde_json::json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error" }
            });
            stdout.write_all(err.to_string().as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
            continue;
        };

        let is_notification = payload
            .get("method")
            .and_then(Value::as_str)
            .is_some_and(|m| m.starts_with("notifications/"))
            && payload.get("id").is_none();

        let mut req = client.post(&endpoint).json(&payload);
        if let Some(ref user) = username {
            req = req.basic_auth(user, password.as_deref());
        }
        let resp_val = match req.send().await {
            Ok(resp) => match resp.json::<Value>().await {
                Ok(v) => v,
                Err(e) => serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": payload.get("id").cloned().unwrap_or(Value::Null),
                    "error": { "code": -32603, "message": format!("invalid server response: {e}") }
                }),
            },
            Err(e) => serde_json::json!({
                "jsonrpc": "2.0",
                "id": payload.get("id").cloned().unwrap_or(Value::Null),
                "error": { "code": -32000, "message": format!("failed to reach {endpoint}: {e}") }
            }),
        };

        if !is_notification {
            stdout.write_all(resp_val.to_string().as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }

    Ok(())
}

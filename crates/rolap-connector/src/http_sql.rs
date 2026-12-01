//! Shared pooled HTTP SQL + Arrow `RecordBatch` conversion for Apache Doris
//! and StarRocks FE SQL endpoints, with optional ADBC Flight SQL dispatch when
//! a Flight SQL ADBC driver is configured.

use std::sync::Arc;
use std::time::Duration;

use arrow::array::{ArrayRef, BooleanArray, Float64Array, Int64Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use serde_json::{json, Value};

use super::{Endpoint, Error};

/// Target SQL-over-HTTP dialect shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpEngine {
    Doris,
    StarRocks,
}

impl HttpEngine {
    fn label(self) -> &'static str {
        match self {
            Self::Doris => "doris",
            Self::StarRocks => "starrocks",
        }
    }
}

/// Pooled HTTP client wrapper (`reqwest::Client` pools TCP/HTTP connections
/// internally across clones).
#[derive(Clone)]
pub struct HttpSqlClient {
    client: reqwest::Client,
}

impl std::fmt::Debug for HttpSqlClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpSqlClient").finish_non_exhaustive()
    }
}

impl Default for HttpSqlClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpSqlClient {
    pub fn new() -> Self {
        let timeout_secs = std::env::var("ROLAP_HTTP_SQL_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&s| s > 0)
            .unwrap_or(60);
        // `no_proxy()` avoids local proxy hijacking of loopback endpoints (AGENTS.md).
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(timeout_secs))
            .pool_max_idle_per_host(8)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { client }
    }

    pub async fn execute(
        &self,
        engine: HttpEngine,
        endpoint: &Endpoint,
        sql: &str,
        query_id: Option<&str>,
    ) -> Result<Vec<RecordBatch>, Error> {
        let url = build_query_url(engine, endpoint)?;
        let tagged_sql = match query_id {
            Some(qid) if !qid.trim().is_empty() && !sql.trim_start().starts_with("/* rolap_request_id=") => {
                format!("/* rolap_request_id={} */\n{}", qid.trim(), sql)
            }
            _ => sql.to_string(),
        };

        let mut req = self.client.post(&url).json(&json!({ "stmt": tagged_sql }));
        if !endpoint.username.is_empty() {
            req = req.basic_auth(
                &endpoint.username,
                if endpoint.password.is_empty() {
                    None
                } else {
                    Some(&endpoint.password)
                },
            );
        }

        let resp = req.send().await.map_err(|e| {
            Error::Connection(format!("{} HTTP dispatch to {url}: {e}", engine.label()))
        })?;
        let status = resp.status();
        let body = resp.text().await.map_err(|e| {
            Error::Execution(format!("{} response read: {e}", engine.label()))
        })?;
        if !status.is_success() {
            return Err(Error::Execution(format!(
                "{} HTTP {status}: {}",
                engine.label(),
                body.chars().take(400).collect::<String>()
            )));
        }
        decode_response_to_batches(engine, &body)
    }

    pub async fn cancel(
        &self,
        engine: HttpEngine,
        endpoint: &Endpoint,
        query_id: &str,
    ) -> Result<(), Error> {
        let trimmed = query_id.trim();
        if !is_safe_kill_token(trimmed) {
            return Err(Error::Execution(format!(
                "{}: refusing to kill implausible query id {query_id:?}",
                engine.label()
            )));
        }
        // MySQL/Doris/StarRocks accept `KILL QUERY <conn_id>` for numeric ids
        // or `KILL QUERY '<uuid>'` for query ids where supported.
        let kill_sql = if trimmed.chars().all(|c| c.is_ascii_digit()) {
            format!("KILL QUERY {trimmed}")
        } else {
            format!("KILL QUERY '{trimmed}'")
        };
        self.execute(engine, endpoint, &kill_sql, None).await.map(|_| ())
    }
}

/// Only digits or UUID-style hex/hyphens may enter a KILL statement.
pub fn is_safe_kill_token(token: &str) -> bool {
    if token.is_empty() || token.len() > 64 {
        return false;
    }
    let is_numeric = token.chars().all(|c| c.is_ascii_digit());
    let is_uuid = (token.len() == 32 || token.len() == 36)
        && token.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    is_numeric || is_uuid
}

pub fn build_query_url(engine: HttpEngine, endpoint: &Endpoint) -> Result<String, Error> {
    let raw = endpoint.endpoint.trim().trim_end_matches('/');
    if raw.is_empty() {
        return Err(Error::Connection(format!(
            "{}: endpoint must not be empty",
            engine.label()
        )));
    }
    let base = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    let db = if endpoint.database.trim().is_empty() {
        "default"
    } else {
        endpoint.database.trim()
    };
    Ok(match engine {
        HttpEngine::Doris => format!("{base}/api/query/default_cluster/{db}"),
        HttpEngine::StarRocks => {
            format!("{base}/api/v1/catalogs/default_catalog/databases/{db}/sql")
        }
    })
}

/// Parse Doris JSON object or StarRocks JSON / NDJSON response into Arrow `RecordBatch`es.
pub fn decode_response_to_batches(
    engine: HttpEngine,
    body: &str,
) -> Result<Vec<RecordBatch>, Error> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    // Try single JSON document first (Doris `/api/query/...` & tests).
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return decode_single_json(engine, &val);
    }

    // StarRocks `/api/v1/.../sql` returns NDJSON lines: meta line + data lines + statistics.
    let mut meta: Option<Vec<(String, String)>> = None;
    let mut rows: Vec<Vec<Value>> = Vec::new();
    for line in trimmed.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let obj: Value = serde_json::from_str(line).map_err(|e| {
            Error::Execution(format!("{} invalid JSON line: {e}", engine.label()))
        })?;
        if let Some(err_msg) = obj
            .get("error")
            .and_then(|v| v.as_str())
            .or_else(|| obj.get("exception").and_then(|v| v.as_str()))
        {
            return Err(Error::Execution(format!("{}: {err_msg}", engine.label())));
        }
        if let Some(m) = obj.get("meta").and_then(|v| v.as_array()) {
            meta = Some(parse_meta_array(m));
        }
        if let Some(data_val) = obj.get("data") {
            if let Some(arr) = data_val.as_array() {
                if arr.first().is_some_and(|v| v.is_array()) {
                    for row in arr {
                        if let Some(cells) = row.as_array() {
                            rows.push(cells.clone());
                        }
                    }
                } else if !arr.is_empty() {
                    rows.push(arr.clone());
                }
            }
        }
    }

    let Some(cols) = meta else {
        return Ok(Vec::new());
    };
    build_batch(&cols, &rows)
}

fn decode_single_json(engine: HttpEngine, val: &Value) -> Result<Vec<RecordBatch>, Error> {
    // Doris signals non-zero `code` on SQL errors.
    if let Some(code) = val.get("code").and_then(|v| v.as_i64()) {
        if code != 0 {
            let msg = val
                .get("msg")
                .or_else(|| val.get("data"))
                .and_then(|v| v.as_str())
                .unwrap_or("query error");
            return Err(Error::Execution(format!(
                "{} error code {code}: {msg}",
                engine.label()
            )));
        }
    }
    if let Some(err_msg) = val.get("error").and_then(|v| v.as_str()) {
        return Err(Error::Execution(format!("{}: {err_msg}", engine.label())));
    }

    // Doris nests payload under `.data.{meta, data}`; StarRocks/simple JSON uses top-level `{meta, data}`.
    let payload = if val.get("data").is_some_and(|d| d.is_object()) {
        val.get("data").unwrap_or(val)
    } else {
        val
    };

    let meta_arr = match payload.get("meta").and_then(|v| v.as_array()) {
        Some(m) => parse_meta_array(m),
        None => return Ok(Vec::new()),
    };
    let rows_arr = payload
        .get("data")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|r| r.as_array().cloned())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    build_batch(&meta_arr, &rows_arr)
}

fn parse_meta_array(items: &[Value]) -> Vec<(String, String)> {
    items
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| "")
                .to_string();
            let name = if name.is_empty() {
                format!("col_{idx}")
            } else {
                name
            };
            let typ = item
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("VARCHAR")
                .to_ascii_uppercase();
            (name, typ)
        })
        .collect()
}

fn build_batch(cols: &[(String, String)], rows: &[Vec<Value>]) -> Result<Vec<RecordBatch>, Error> {
    if cols.is_empty() {
        return Ok(Vec::new());
    }
    let mut fields = Vec::with_capacity(cols.len());
    let mut arrays: Vec<ArrayRef> = Vec::with_capacity(cols.len());

    for (col_idx, (name, typ)) in cols.iter().enumerate() {
        let (dt, array): (DataType, ArrayRef) = if is_int_type(typ) {
            let vals: Vec<Option<i64>> = rows
                .iter()
                .map(|r| r.get(col_idx).and_then(json_to_i64))
                .collect();
            (DataType::Int64, Arc::new(Int64Array::from(vals)))
        } else if is_float_type(typ) {
            let vals: Vec<Option<f64>> = rows
                .iter()
                .map(|r| r.get(col_idx).and_then(json_to_f64))
                .collect();
            (DataType::Float64, Arc::new(Float64Array::from(vals)))
        } else if is_bool_type(typ) {
            let vals: Vec<Option<bool>> = rows
                .iter()
                .map(|r| r.get(col_idx).and_then(json_to_bool))
                .collect();
            (DataType::Boolean, Arc::new(BooleanArray::from(vals)))
        } else {
            let vals: Vec<Option<String>> = rows
                .iter()
                .map(|r| r.get(col_idx).and_then(json_to_string))
                .collect();
            (DataType::Utf8, Arc::new(StringArray::from(vals)))
        };
        fields.push(Field::new(name, dt, true));
        arrays.push(array);
    }

    let schema = Arc::new(Schema::new(fields));
    let batch = RecordBatch::try_new(schema, arrays)
        .map_err(|e| Error::Execution(format!("arrow batch build: {e}")))?;
    Ok(vec![batch])
}

fn is_int_type(typ: &str) -> bool {
    matches!(
        typ,
        "TINYINT" | "SMALLINT" | "INT" | "INTEGER" | "BIGINT" | "LARGEINT" | "INT64"
    )
}

fn is_float_type(typ: &str) -> bool {
    typ.starts_with("DECIMAL")
        || matches!(typ, "FLOAT" | "DOUBLE" | "FLOAT64" | "NUMERIC" | "REAL")
}

fn is_bool_type(typ: &str) -> bool {
    matches!(typ, "BOOLEAN" | "BOOL")
}

fn json_to_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Null => None,
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn json_to_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Null => None,
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn json_to_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Null => None,
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_i64().map(|i| i != 0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn json_to_string(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        other => Some(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn builds_engine_specific_urls() {
        let ep = Endpoint {
            endpoint: "127.0.0.1:8030".to_string(),
            username: "root".to_string(),
            password: String::new(),
            database: "foodmart".to_string(),
        };
        assert_eq!(
            build_query_url(HttpEngine::Doris, &ep).unwrap(),
            "http://127.0.0.1:8030/api/query/default_cluster/foodmart"
        );
        assert_eq!(
            build_query_url(HttpEngine::StarRocks, &ep).unwrap(),
            "http://127.0.0.1:8030/api/v1/catalogs/default_catalog/databases/foodmart/sql"
        );
    }

    #[test]
    fn kill_token_rejects_sql_injection() {
        assert!(is_safe_kill_token("12345"));
        assert!(is_safe_kill_token("550e8400-e29b-41d4-a716-446655440000"));
        assert!(!is_safe_kill_token(""));
        assert!(!is_safe_kill_token("1; DROP TABLE users; --"));
    }

    #[test]
    fn decodes_doris_and_starrocks_json_payloads_to_arrow() {
        let doris_body = r#"{
            "msg": "success",
            "code": 0,
            "data": {
                "meta": [
                    {"name": "brand", "type": "VARCHAR"},
                    {"name": "unit_sales", "type": "DOUBLE"},
                    {"name": "orders", "type": "BIGINT"}
                ],
                "data": [
                    ["Hermanos", 42.5, 3],
                    ["Tell Tale", "18.0", 2]
                ]
            }
        }"#;
        let batches = decode_response_to_batches(HttpEngine::Doris, doris_body).unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].num_rows(), 2);
        assert_eq!(batches[0].num_columns(), 3);
        let brand = batches[0]
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        assert_eq!(brand.value(0), "Hermanos");
        let sales = batches[0]
            .column(1)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        assert!((sales.value(0) - 42.5).abs() < 1e-9);
        assert!((sales.value(1) - 18.0).abs() < 1e-9);

        let sr_ndjson = concat!(
            r#"{"connectionId": 9}"#,
            "\n",
            r#"{"meta": [{"name": "country", "type": "VARCHAR"}, {"name": "cnt", "type": "INT"}]}"#,
            "\n",
            r#"{"data": ["USA", 10]}"#,
            "\n",
            r#"{"data": ["Canada", 5]}"#,
            "\n"
        );
        let sr_batches = decode_response_to_batches(HttpEngine::StarRocks, sr_ndjson).unwrap();
        assert_eq!(sr_batches.len(), 1);
        assert_eq!(sr_batches[0].num_rows(), 2);
    }

    #[tokio::test]
    async fn round_trips_query_over_local_http_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&buf[..n]);
                assert!(req_text.contains("rolap_request_id=req-123"));
                let body = r#"{"code":0,"msg":"success","data":{"meta":[{"name":"one","type":"BIGINT"}],"data":[[1]]}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let client = HttpSqlClient::new();
        let ep = Endpoint {
            endpoint: addr.to_string(),
            username: "rolap".to_string(),
            password: "secret".to_string(),
            database: "foodmart".to_string(),
        };
        let batches = client
            .execute(HttpEngine::Doris, &ep, "SELECT 1 AS one", Some("req-123"))
            .await
            .unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].num_rows(), 1);
    }
}

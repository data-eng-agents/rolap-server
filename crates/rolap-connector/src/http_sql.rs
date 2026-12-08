//! Shared pooled HTTP SQL + Arrow `RecordBatch` conversion for Apache Doris
//! and StarRocks FE SQL endpoints, with optional ADBC Flight SQL dispatch when
//! a Flight SQL ADBC driver is configured.

use std::sync::Arc;
use std::time::Duration;

use arrow::array::{
    ArrayRef, BooleanArray, Date32Array, Decimal128Array, Float64Array, Int64Array, StringArray,
    TimestampMicrosecondArray,
};
use arrow::datatypes::{DataType, Field, Schema, TimeUnit};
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
        } else if let Some((precision, scale)) = parse_decimal_type(typ, rows, col_idx) {
            let vals: Vec<Option<i128>> = rows
                .iter()
                .map(|r| r.get(col_idx).and_then(|v| json_to_decimal128(v, scale)))
                .collect();
            let arr = Decimal128Array::from(vals)
                .with_precision_and_scale(precision, scale)
                .map_err(|e| Error::Execution(format!("arrow decimal array ({name}): {e}")))?;
            (DataType::Decimal128(precision, scale), Arc::new(arr))
        } else if is_float_type(typ) {
            let vals: Vec<Option<f64>> = rows
                .iter()
                .map(|r| r.get(col_idx).and_then(json_to_f64))
                .collect();
            (DataType::Float64, Arc::new(Float64Array::from(vals)))
        } else if is_date_type(typ) {
            let vals: Vec<Option<i32>> = rows
                .iter()
                .map(|r| r.get(col_idx).and_then(json_to_date32))
                .collect();
            (DataType::Date32, Arc::new(Date32Array::from(vals)))
        } else if is_timestamp_type(typ) {
            let vals: Vec<Option<i64>> = rows
                .iter()
                .map(|r| r.get(col_idx).and_then(json_to_timestamp_micros))
                .collect();
            (
                DataType::Timestamp(TimeUnit::Microsecond, None),
                Arc::new(TimestampMicrosecondArray::from(vals)),
            )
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

fn parse_decimal_type(typ: &str, rows: &[Vec<Value>], col_idx: usize) -> Option<(u8, i8)> {
    let base = typ.split('(').next().unwrap_or(typ).trim();
    let is_decimal = base == "DECIMAL"
        || base == "NUMERIC"
        || base == "DECIMALV2"
        || base == "DECIMALV3"
        || base == "DECIMAL32"
        || base == "DECIMAL64"
        || base == "DECIMAL128";
    if !is_decimal {
        return None;
    }

    if let (Some(open), Some(close)) = (typ.find('('), typ.rfind(')')) {
        if close > open {
            let inner = &typ[open + 1..close];
            let mut parts = inner.split(',').map(|p| p.trim());
            if let Some(p_str) = parts.next() {
                if let Ok(raw_p) = p_str.parse::<i32>() {
                    let precision = raw_p.clamp(1, 38) as u8;
                    let raw_s = parts
                        .next()
                        .and_then(|s| s.parse::<i32>().ok())
                        .unwrap_or(0);
                    let scale = raw_s.clamp(0, precision as i32) as i8;
                    return Some((precision, scale));
                }
            }
        }
    }

    // Bare DECIMAL/NUMERIC without parameters: infer max fractional digits from rows.
    let mut max_frac = 0usize;
    for row in rows {
        if let Some(val) = row.get(col_idx) {
            let text = match val {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            let mantissa = text.split(['e', 'E']).next().unwrap_or("");
            if let Some(dot) = mantissa.find('.') {
                let frac = mantissa[dot + 1..].trim_end_matches('0');
                max_frac = max_frac.max(frac.len());
            }
        }
    }
    let scale = max_frac.min(18) as i8;
    Some((38, scale))
}

fn is_float_type(typ: &str) -> bool {
    matches!(
        typ,
        "FLOAT" | "DOUBLE" | "FLOAT32" | "FLOAT64" | "REAL" | "BINARY_FLOAT" | "BINARY_DOUBLE"
    )
}

fn is_date_type(typ: &str) -> bool {
    let base = typ.split('(').next().unwrap_or(typ).trim();
    matches!(base, "DATE" | "DATEV2")
}

fn is_timestamp_type(typ: &str) -> bool {
    let base = typ.split('(').next().unwrap_or(typ).trim();
    matches!(
        base,
        "DATETIME" | "DATETIMEV2" | "DATETIME2" | "TIMESTAMP" | "TIMESTAMP_NTZ" | "TIMESTAMPTZ"
    )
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

fn json_to_decimal128(v: &Value, scale: i8) -> Option<i128> {
    match v {
        Value::Null => None,
        Value::String(s) => parse_decimal_str_i128(s, scale),
        Value::Number(n) => parse_decimal_str_i128(&n.to_string(), scale),
        _ => None,
    }
}

fn parse_decimal_str_i128(raw: &str, scale: i8) -> Option<i128> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (neg, unsigned) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else {
        (false, trimmed)
    };
    let (mantissa, exp) = if let Some(pos) = unsigned.find(['e', 'E']) {
        let e = unsigned[pos + 1..].parse::<i32>().ok()?;
        (&unsigned[..pos], e)
    } else {
        (unsigned, 0)
    };
    let mut parts = mantissa.split('.');
    let int_part = parts.next().unwrap_or("");
    let frac_part = parts.next().unwrap_or("");
    if parts.next().is_some() {
        return None;
    }
    if (int_part.is_empty() && frac_part.is_empty())
        || !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let digits = format!("{int_part}{frac_part}");
    let cur_frac = (frac_part.len() as i32).checked_sub(exp)?;
    let shift = (scale as i32).checked_sub(cur_frac)?;

    let mag: u128 = if shift >= 0 {
        let base: u128 = digits.parse().ok()?;
        let factor = 10_u128.checked_pow(shift as u32)?;
        base.checked_mul(factor)?
    } else {
        let drop = (-shift) as usize;
        if drop > digits.len() {
            0
        } else if drop == digits.len() {
            let round_up = digits.as_bytes().first().is_some_and(|&b| b >= b'5');
            u128::from(round_up)
        } else {
            let keep = digits.len() - drop;
            let mut base: u128 = digits[..keep].parse().ok()?;
            if digits.as_bytes().get(keep).is_some_and(|&b| b >= b'5') {
                base = base.checked_add(1)?;
            }
            base
        }
    };

    if neg {
        if mag == 0 {
            Some(0)
        } else if mag == (i128::MAX as u128) + 1 {
            Some(i128::MIN)
        } else {
            i128::try_from(mag).ok().map(|v| -v)
        }
    } else {
        i128::try_from(mag).ok()
    }
}

fn is_leap_year(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Exact Gregorian calendar date -> UNIX days since `1970-01-01` (Howard Hinnant algorithm).
fn days_from_civil(y: i64, m: u32, d: u32) -> Option<i32> {
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m_i = m as i64;
    let doy = (153 * (m_i + if m_i > 2 { -3 } else { 9 }) + 2) / 5 + (d as i64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    i32::try_from(days).ok()
}

fn parse_ymd_prefix(s: &str) -> Option<(i32, &str)> {
    let s = s.trim();
    if s.len() < 10 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    let days = days_from_civil(year, month, day)?;
    Some((days, &s[10..]))
}

fn json_to_date32(v: &Value) -> Option<i32> {
    match v {
        Value::Null => None,
        Value::Number(n) => n.as_i64().and_then(|d| i32::try_from(d).ok()),
        Value::String(s) => parse_ymd_prefix(s).map(|(days, _)| days),
        _ => None,
    }
}

fn json_to_timestamp_micros(v: &Value) -> Option<i64> {
    match v {
        Value::Null => None,
        Value::Number(n) => n.as_i64(),
        Value::String(s) => parse_timestamp_str_micros(s),
        _ => None,
    }
}

fn parse_timestamp_str_micros(raw: &str) -> Option<i64> {
    let (days, rest) = parse_ymd_prefix(raw)?;
    let mut tail = rest.trim_start();
    if tail.is_empty() {
        return (days as i64).checked_mul(86_400_000_000);
    }
    if tail.starts_with(['T', 't']) {
        tail = &tail[1..];
    }

    // Separate optional trailing Z or +HH:MM / -HH:MM offset from time-of-day.
    let (tod_part, tz_offset_secs) = if let Some(prefix) = tail.strip_suffix(['Z', 'z']) {
        (prefix, 0_i64)
    } else if let Some(sign_idx) = tail.rfind(['+', '-']) {
        let tz_str = &tail[sign_idx..];
        let sign = if tz_str.starts_with('-') { -1_i64 } else { 1_i64 };
        let digits: String = tz_str[1..].chars().filter(|c| *c != ':').collect();
        if digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit()) {
            let tz_h: i64 = digits[0..2].parse().ok()?;
            let tz_m: i64 = digits[2..4].parse().ok()?;
            if tz_h > 23 || tz_m > 59 {
                return None;
            }
            (&tail[..sign_idx], sign * (tz_h * 3600 + tz_m * 60))
        } else {
            return None;
        }
    } else {
        (tail, 0_i64)
    };

    let (hms, frac) = match tod_part.split_once('.') {
        Some((l, r)) => (l, Some(r)),
        None => (tod_part, None),
    };
    let mut parts = hms.split(':');
    let hh: i64 = parts.next()?.parse().ok()?;
    let mm: i64 = parts.next()?.parse().ok()?;
    let ss: i64 = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() || !(0..24).contains(&hh) || !(0..60).contains(&mm) || !(0..60).contains(&ss) {
        return None;
    }

    let micros: i64 = if let Some(frac_str) = frac {
        if frac_str.is_empty() || !frac_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut padded = [b'0'; 6];
        for (dst, src) in padded.iter_mut().zip(frac_str.bytes().take(6)) {
            *dst = src;
        }
        std::str::from_utf8(&padded).ok()?.parse::<i64>().ok()?
    } else {
        0
    };

    let day_secs = (days as i64).checked_mul(86_400)?;
    let tod_secs = hh * 3600 + mm * 60 + ss;
    let utc_secs = day_secs.checked_add(tod_secs)?.checked_sub(tz_offset_secs)?;
    utc_secs.checked_mul(1_000_000)?.checked_add(micros)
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

    #[test]
    fn preserves_exact_decimal128_date32_and_timestamp_types() {
        let body = r#"{
            "code": 0,
            "msg": "success",
            "data": {
                "meta": [
                    {"name": "exact_amount", "type": "DECIMALV3(18, 4)"},
                    {"name": "bare_numeric", "type": "NUMERIC"},
                    {"name": "order_date", "type": "DATE"},
                    {"name": "event_ts", "type": "DATETIME(6)"}
                ],
                "data": [
                    ["12345678901234.5678", "42.125", "2024-02-29", "2024-02-29 13:45:09.123456"],
                    ["-0.0005", null, "1970-01-01", "1970-01-01T00:00:01Z"],
                    [null, "1e-2", "1969-12-31", "2024-03-01T02:00:00+02:00"]
                ]
            }
        }"#;

        let batches = decode_response_to_batches(HttpEngine::Doris, body).unwrap();
        assert_eq!(batches.len(), 1);
        let b = &batches[0];
        assert_eq!(b.num_rows(), 3);

        // Exact 18-digit DECIMALV3(18, 4): impossible to represent without loss in f64.
        assert_eq!(
            b.schema().field(0).data_type(),
            &DataType::Decimal128(18, 4)
        );
        let dec = b
            .column(0)
            .as_any()
            .downcast_ref::<Decimal128Array>()
            .unwrap();
        assert_eq!(dec.value(0), 123_456_789_012_345_678_i128);
        assert_eq!(dec.value(1), -5_i128);
        assert!(arrow::array::Array::is_null(dec, 2));

        // Bare NUMERIC infers max fractional scale across non-null cells (scale 3 -> 42.125 = 42125, 1e-2 = 10).
        assert_eq!(
            b.schema().field(1).data_type(),
            &DataType::Decimal128(38, 3)
        );
        let bare = b
            .column(1)
            .as_any()
            .downcast_ref::<Decimal128Array>()
            .unwrap();
        assert_eq!(bare.value(0), 42_125);
        assert!(arrow::array::Array::is_null(bare, 1));
        assert_eq!(bare.value(2), 10);

        // Date32 (leap day 2024-02-29 = 19782, epoch = 0, day before epoch = -1).
        assert_eq!(b.schema().field(2).data_type(), &DataType::Date32);
        let dates = b.column(2).as_any().downcast_ref::<Date32Array>().unwrap();
        assert_eq!(dates.value(0), 19_782);
        assert_eq!(dates.value(1), 0);
        assert_eq!(dates.value(2), -1);

        // Timestamp(Microsecond, None) with fractional micros & timezone normalization.
        assert_eq!(
            b.schema().field(3).data_type(),
            &DataType::Timestamp(TimeUnit::Microsecond, None)
        );
        let ts = b
            .column(3)
            .as_any()
            .downcast_ref::<TimestampMicrosecondArray>()
            .unwrap();
        let expected_r0 = (19_782_i64 * 86_400 + 13 * 3600 + 45 * 60 + 9) * 1_000_000 + 123_456;
        assert_eq!(ts.value(0), expected_r0);
        assert_eq!(ts.value(1), 1_000_000);
        // 2024-03-01 (day 19783) at 02:00:00+02:00 normalizes to 2024-03-01T00:00:00Z.
        assert_eq!(ts.value(2), 19_783_i64 * 86_400 * 1_000_000);
    }
}

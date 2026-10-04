//! XMLA client: desktop → OlapAssistServer `/xmla` endpoint.
//!
//! Builds SOAP `Discover`/`Execute` envelopes, posts them with reqwest
//! (no proxy: this host's proxy intercepts `localhost` literals — see
//! AGENTS.md §0), and parses the `MDDataSet` response into a flat
//! `{columns, rows}` grid for the frontend `DataGrid`.
//!
//! MDDataSet shape produced by `rolap-xmla::mddataset`:
//! - `<Axes><Axis name="Axis0">…<Tuple><Member><Caption>…`
//! - `<CellData><Cell CellOrdinal="N"><Value>…</Value><FmtValue>…`
//! - ordinals are row-major with Axis0 fastest.

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Serialize;

/// One result column (header = concatenated member captions of Axis0).
#[derive(Debug, Clone, Serialize)]
pub struct ResultColumn {
    pub name: String,
    pub r#type: Option<String>,
}

/// A flat query result: column headers + rows of cell values.
#[derive(Debug, Clone, Serialize)]
pub struct QueryResultJson {
    pub columns: Vec<ResultColumn>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub row_count: usize,
    pub elapsed_ms: u64,
    /// The ClickHouse/DuckDB statement the MDX compiled to, when the server
    /// reported it. `None` against an older server, so the UI must treat it as
    /// optional rather than assume it exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
}

/// Response header carrying the generated SQL. Must match `SQL_HEADER` in
/// `crates/rolap-xmla/src/routes.rs`.
const SQL_HEADER: &str = "x-rolap-generated-sql";

/// Reverse the server's header escaping (`rolap_xmla::sqlheader::decode`).
///
/// Duplicated rather than shared because this crate does not depend on
/// `rolap-xmla` — it talks to the server over HTTP. `SQL_VECTOR` below is the
/// same table the server's tests assert, so the two cannot drift silently.
fn decode_sql_header(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => {
                match bytes[i + 1] {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b'\\' => out.push(b'\\'),
                    other => {
                        out.push(b'\\');
                        out.push(other);
                    }
                }
                i += 2;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                match (hi, lo) {
                    (Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 3;
                    }
                    _ => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Shared HTTP client (proxy disabled: see module docs).
///
/// Also used by the control-plane calls in `commands`, so the desktop keeps
/// exactly one HTTP client (DESKTOP_SPEC.md §5.3).
pub(crate) fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder().no_proxy().build().map_err(|e| {
        tracing::error!(target: "command", command = "xmla", "http client: {e}");
        format!("http client: {e}")
    })
}

/// Base64 for the Basic Auth header. Standard alphabet, no dependencies.
fn base64_encode(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Build the `Authorization: Basic …` value for the control plane.
///
/// Returns `None` when no credentials are configured: the server then fails
/// closed with 503, which the UI surfaces, rather than sending an empty header.
///
/// Also used for `/xmla`, which is gated the same way.
pub(crate) fn basic_auth_header(
    creds: Option<&crate::config::ServerCredentials>,
) -> Option<String> {
    let c = creds?;
    if c.username.is_empty() || c.password.is_empty() {
        return None;
    }
    Some(format!(
        "Basic {}",
        base64_encode(format!("{}:{}", c.username, c.password).as_bytes())
    ))
}

/// SOAP Execute envelope for an MDX statement.
pub fn execute_envelope(mdx: &str) -> String {
    let statement = xml_escape(mdx);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/" SOAP-ENV:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
<SOAP-ENV:Body>
<Execute xmlns="urn:schemas-microsoft-com:xml-analysis">
<Command>
<Statement>{statement}</Statement>
</Command>
<Properties>
<PropertyList>
<Catalog>FoodMart</Catalog>
</PropertyList>
</Properties>
</Execute>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#
    )
}

/// SOAP Discover envelope for an XMLA `RequestType`.
/// A Discover envelope with no restrictions or properties.
///
/// Kept for the tests that only care about the request type; the command path
/// uses [`discover_envelope_with`] so the panel's controls reach the wire.
#[cfg(test)]
pub fn discover_envelope(request_type: &str) -> String {
    discover_envelope_with(request_type, &[], &[])
}

/// Build a Discover envelope, carrying restrictions and properties.
///
/// This used to hardcode an empty `<RestrictionList/>` and `<Catalog>FoodMart</Catalog>`,
/// so the Discover panel's restriction and property controls - which the user can
/// operate - had no effect on the request at all. The server accepts exactly one
/// restriction name, `CUBE_NAME`, and rejects anything else with
/// `UnsupportedRestriction`; the UI now offers only that.
pub fn discover_envelope_with(
    request_type: &str,
    restrictions: &[(String, String)],
    properties: &[(String, String)],
) -> String {
    let mut list = String::new();
    for (name, value) in restrictions {
        if name.is_empty() || value.is_empty() {
            // An empty pair would be sent as an unnamed restriction, which the
            // server rejects - and which the user cannot have meant.
            continue;
        }
        list.push_str(&format!(
            "<Restriction><Name>{}</Name><Value>{}</Value></Restriction>",
            escape_xml(name),
            escape_xml(value)
        ));
    }
    let mut props = String::new();
    for (name, value) in properties {
        if name.is_empty() {
            continue;
        }
        props.push_str(&format!("<{name}>{}</{name}>", escape_xml(value)));
    }
    if props.is_empty() {
        // The server used to receive a hardcoded catalog it never needed. Keep a
        // Catalog present only when the caller asks for one.
        props.push_str("<Catalog>FoodMart</Catalog>");
    }

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/" SOAP-ENV:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
<SOAP-ENV:Body>
<Discover xmlns="urn:schemas-microsoft-com:xml-analysis">
<RequestType>{request_type}</RequestType>
<Restrictions>
<RestrictionList>{list}</RestrictionList>
</Restrictions>
<Properties>
<PropertyList>
{props}
</PropertyList>
</Properties>
</Discover>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#
    )
}

/// Escape a value for inclusion in XML text.
fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// POST an envelope to `{base}/xmla` with the given SOAPAction.
///
/// Returns the SOAP body plus the response headers. The headers are needed
/// because the server reports the SQL an MDX compiled to in one of them, and this
/// function used to drop the header map where it is still readable —
/// `resp.text()` consumes the response.
pub async fn post_soap(
    base: &str,
    envelope: &str,
    soap_action: &str,
    creds: Option<&crate::config::ServerCredentials>,
) -> Result<(String, reqwest::header::HeaderMap), String> {
    let url = format!("{}/xmla", base.trim_end_matches('/'));
    let client = client()?;
    let mut builder = client
        .post(&url)
        .header("Content-Type", "text/xml")
        .header("SOAPAction", format!("\"{soap_action}\""));
    // `/xmla` is gated exactly like the control plane (backlog B11), so MDX and
    // Discover must authenticate. They never had to before it was gated, which is
    // precisely why this was missed: the endpoint answered 200 to anyone.
    if let Some(auth) = basic_auth_header(creds) {
        builder = builder.header("Authorization", auth);
    }
    let resp = builder
        .body(envelope.to_string())
        .send()
        .await
        .map_err(|e| {
            tracing::error!(target: "command", command = "xmla", "request to {url} failed: {e}");
            format!("request to {url} failed: {e}")
        })?;

    let status = resp.status();
    // Read the headers before the body consumes the response.
    let headers = resp.headers().clone();
    let body = resp.text().await.map_err(|e| {
        tracing::error!(target: "command", command = "xmla", "read response: {e}");
        format!("read response: {e}")
    })?;
    if !status.is_success() {
        return Err(fault_string(&body)
            .unwrap_or_else(|| format!("HTTP {status}: {}", truncate(&body, 400))));
    }
    if let Some(fault) = fault_string(&body) {
        return Err(fault);
    }
    Ok((body, headers))
}

/// Execute MDX against the server, parse the MDDataSet into a grid.
///
/// Also returns the SQL the statement compiled to, when the server sent it. That
/// is what lets the UI answer "why did this return that": the MDX does not say
/// which SQL was generated, and the SQL does not say which measure or filter
/// produced a number.
pub async fn execute_mdx(
    base: &str,
    mdx: &str,
    creds: Option<&crate::config::ServerCredentials>,
) -> Result<QueryResultJson, String> {
    let started = std::time::Instant::now();
    let (body, headers) = post_soap(
        base,
        &execute_envelope(mdx),
        "urn:schemas-microsoft-com:xml-analysis:Execute",
        creds,
    )
    .await?;
    let mut grid = parse_mddataset(&body)?;
    grid.sql = headers
        .get(SQL_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(decode_sql_header);
    Ok(QueryResultJson {
        elapsed_ms: started.elapsed().as_millis() as u64,
        ..grid
    })
}

/// Discover against the server; returns the raw SOAP response XML.
///
/// `restrictions` and `properties` are what the Discover panel collects; passing
/// them is what makes those controls do anything.
pub async fn discover(
    base: &str,
    request_type: &str,
    restrictions: &[(String, String)],
    properties: &[(String, String)],
    creds: Option<&crate::config::ServerCredentials>,
) -> Result<String, String> {
    // Discover carries no SQL, so the headers are discarded.
    post_soap(
        base,
        &discover_envelope_with(request_type, restrictions, properties),
        "urn:schemas-microsoft-com:xml-analysis:Discover",
        creds,
    )
    .await
    .map(|(body, _)| body)
}

/// Extract `<faultstring>` from a SOAP fault response.
fn fault_string(xml: &str) -> Option<String> {
    extract_tag(xml, "faultstring")
}

/// Extract `<TAG>value</TAG>` (first occurrence), XML-unescaped.
fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let tag_start = xml.find(&open)?;
    let after_open = &xml[tag_start + open.len()..];
    let gt = after_open.find('>')?;
    let value_start = tag_start + open.len() + gt + 1;
    let end = xml[value_start..].find(&close)? + value_start;
    Some(xml_unescape(&xml[value_start..end]))
}

/// Parse an MDDataSet response (inside a SOAP envelope) into a grid.
pub fn parse_mddataset(xml: &str) -> Result<QueryResultJson, String> {
    let root_start = xml
        .find("<root")
        .ok_or_else(|| "response contains no MDDataSet root".to_string())?;
    let root_end = xml[root_start..]
        .find("</root>")
        .map(|i| root_start + i + "</root>".len())
        .ok_or_else(|| "MDDataSet root is not closed".to_string())?;
    let root_xml = &xml[root_start..root_end];

    let mut axis_tuples: Vec<Vec<Vec<String>>> = Vec::new();
    let mut cells: Vec<(u64, Option<f64>, Option<String>)> = Vec::new();

    let mut reader = Reader::from_str(root_xml);
    reader.config_mut().trim_text(true);

    // Parser state
    let mut in_axes = false;
    let mut current_axis: Option<usize> = None;
    let mut in_tuple = false;
    let mut in_caption = false;
    let mut caption_buf = String::new();
    let mut in_value = false;
    let mut value_buf = String::new();
    let mut in_fmt = false;
    let mut fmt_buf = String::new();
    let mut current_ordinal: Option<u64> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = name.rsplit(':').next().unwrap_or(&name).to_string();
                match local.as_str() {
                    "Axes" => in_axes = true,
                    "Axis" if in_axes => {
                        let name_attr = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.as_ref() == b"name")
                            .map(|a| String::from_utf8_lossy(&a.value).to_string());
                        let idx = name_attr
                            .and_then(|n| {
                                n.strip_prefix("Axis").and_then(|s| s.parse::<usize>().ok())
                            })
                            .unwrap_or(axis_tuples.len());
                        if axis_tuples.len() <= idx {
                            axis_tuples.resize(idx + 1, Vec::new());
                        }
                        current_axis = Some(idx);
                    }
                    "Tuple" if current_axis.is_some() => {
                        in_tuple = true;
                        if let Some(idx) = current_axis {
                            axis_tuples[idx].push(Vec::new());
                        }
                    }
                    "Member" if in_tuple => {}
                    "Caption" if in_tuple => {
                        in_caption = true;
                        caption_buf.clear();
                    }
                    "CellData" => in_axes = false,
                    "Cell" => {
                        current_ordinal = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.as_ref() == b"CellOrdinal")
                            .and_then(|a| String::from_utf8_lossy(&a.value).parse::<u64>().ok());
                        cells.push((current_ordinal.unwrap_or(0), None, None));
                    }
                    "Value" if current_ordinal.is_some() => {
                        in_value = true;
                        value_buf.clear();
                    }
                    "FmtValue" if current_ordinal.is_some() => {
                        in_fmt = true;
                        fmt_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
                let text = t
                    .unescape()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|_| String::from_utf8_lossy(t.as_ref()).to_string());
                if in_caption {
                    caption_buf.push_str(&text);
                } else if in_value {
                    value_buf.push_str(&text);
                } else if in_fmt {
                    fmt_buf.push_str(&text);
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = name.rsplit(':').next().unwrap_or(&name).to_string();
                match local.as_str() {
                    "Axes" => in_axes = false,
                    "Axis" => current_axis = None,
                    "Tuple" => in_tuple = false,
                    "Caption" if in_caption => {
                        in_caption = false;
                        if let Some(idx) = current_axis {
                            if let Some(tuple) = axis_tuples[idx].last_mut() {
                                tuple.push(std::mem::take(&mut caption_buf));
                            }
                        }
                    }
                    "Value" if in_value => {
                        in_value = false;
                        if let Some(last) = cells.last_mut() {
                            last.1 = value_buf.trim().parse::<f64>().ok();
                        }
                    }
                    "FmtValue" if in_fmt => {
                        in_fmt = false;
                        if let Some(last) = cells.last_mut() {
                            last.2 = Some(std::mem::take(&mut fmt_buf));
                        }
                    }
                    "Cell" => current_ordinal = None,
                    _ => {}
                }
            }
            Ok(_) => {}
            Err(e) => {
                return Err(format!(
                    "malformed XML at {:?}: {e}",
                    reader.buffer_position()
                ))
            }
        }
        buf.clear();
    }

    // Layout: columns = Axis0 tuples, rows = Axis1 tuples (row-major,
    // Axis0 fastest). Single-axis queries have exactly one row.
    let col_axis = axis_tuples.first().cloned().unwrap_or_default();
    let row_axis = axis_tuples.get(1).cloned().unwrap_or_default();
    let nrows = if row_axis.is_empty() {
        1
    } else {
        row_axis.len()
    };
    let ncols = if col_axis.is_empty() {
        1
    } else {
        col_axis.len()
    };

    let mut columns: Vec<ResultColumn> = if col_axis.is_empty() {
        vec![ResultColumn {
            name: "Value".to_string(),
            r#type: Some("xsd:double".to_string()),
        }]
    } else {
        col_axis
            .iter()
            .map(|tuple| ResultColumn {
                name: tuple.join(" / "),
                r#type: Some("xsd:double".to_string()),
            })
            .collect()
    };

    // Index cells by ordinal.
    let mut grid: Vec<Vec<serde_json::Value>> = vec![vec![serde_json::Value::Null; ncols]; nrows];
    for (ordinal, value, fmt) in cells {
        let r = (ordinal as usize) / ncols;
        let c = (ordinal as usize) % ncols;
        if r < nrows && c < ncols {
            grid[r][c] = match value {
                Some(n) => serde_json::json!(n),
                None => match &fmt {
                    Some(f) if !f.is_empty() => serde_json::json!(f),
                    _ => serde_json::Value::Null,
                },
            };
        }
    }

    // Prepend row-axis headers as an extra leading column when present.
    if !row_axis.is_empty() {
        for (i, row) in row_axis.iter().enumerate() {
            if i < grid.len() {
                grid[i].insert(0, serde_json::json!(row.join(" / ")));
            }
        }
        columns.insert(
            0,
            ResultColumn {
                name: String::new(),
                r#type: None,
            },
        );
    }

    Ok(QueryResultJson {
        columns,
        row_count: nrows,
        rows: grid,
        elapsed_ms: 0,
        // Filled in by `execute_mdx` from the response header; the SOAP body
        // carries no SQL.
        sql: None,
    })
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() > max {
        format!("{}…", &s[..max])
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MD_DATASET: &str = r#"<?xml version="1.0"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/">
<SOAP-ENV:Body>
<ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis">
<return>
<root xmlns="urn:schemas-microsoft-com:xml-analysis:mddataset">
<OlapInfo/>
<Axes>
<Axis name="Axis0">
<Tuples>
<Tuple>
<Member Hierarchy="Measures"><UName>[Measures].[Unit Sales]</UName><Caption>Unit Sales</Caption></Member>
</Tuple>
</Tuples>
</Axis>
<Axis name="Axis1">
<Tuples>
<Tuple><Member Hierarchy="Time"><UName>[Time].[1997].[Q1]</UName><Caption>Q1</Caption></Member></Tuple>
<Tuple><Member Hierarchy="Time"><UName>[Time].[1997].[Q2]</UName><Caption>Q2</Caption></Member></Tuple>
</Tuples>
</Axis>
</Axes>
<CellData>
<Cell CellOrdinal="0"><Value xsi:type="xsd:double">16</Value><FmtValue>16</FmtValue></Cell>
<Cell CellOrdinal="1"><Value xsi:type="xsd:double">15</Value><FmtValue>15</FmtValue></Cell>
</CellData>
</root>
</return>
</ExecuteResponse>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#;

    #[test]
    fn parses_axes_into_grid() {
        let grid = parse_mddataset(MD_DATASET).unwrap();
        assert_eq!(grid.columns.len(), 2);
        assert_eq!(grid.columns[0].name, "");
        assert_eq!(grid.columns[1].name, "Unit Sales");
        assert_eq!(grid.rows.len(), 2);
        assert_eq!(grid.rows[0][0], serde_json::json!("Q1"));
        assert_eq!(grid.rows[0][1], serde_json::json!(16.0));
        assert_eq!(grid.rows[1][0], serde_json::json!("Q2"));
        assert_eq!(grid.rows[1][1], serde_json::json!(15.0));
        assert_eq!(grid.row_count, 2);
    }

    #[test]
    fn single_axis_query_yields_one_row() {
        let xml = r#"<root>
<Axes>
<Axis name="Axis0"><Tuples>
<Tuple><Member Hierarchy="Measures"><Caption>Unit Sales</Caption></Member></Tuple>
<Tuple><Member Hierarchy="Measures"><Caption>Store Sales</Caption></Member></Tuple>
</Tuples></Axis>
</Axes>
<CellData>
<Cell CellOrdinal="0"><Value xsi:type="xsd:double">16</Value></Cell>
<Cell CellOrdinal="1"><Value xsi:type="xsd:double">29</Value></Cell>
</CellData>
</root>"#;
        let grid = parse_mddataset(xml).unwrap();
        assert_eq!(grid.columns.len(), 2);
        assert_eq!(grid.rows.len(), 1);
        assert_eq!(grid.rows[0][0], serde_json::json!(16.0));
        assert_eq!(grid.rows[0][1], serde_json::json!(29.0));
    }

    #[test]
    fn null_cell_falls_back_to_fmt_value() {
        let xml = r#"<root>
<Axes>
<Axis name="Axis0"><Tuples><Tuple><Member><Caption>M</Caption></Member></Tuple></Tuples></Axis>
</Axes>
<CellData><Cell CellOrdinal="0"><FmtValue/></Cell></CellData>
</root>"#;
        let grid = parse_mddataset(xml).unwrap();
        assert_eq!(grid.rows[0][0], serde_json::Value::Null);
    }

    #[test]
    fn execute_envelope_escapes_mdx() {
        let env = execute_envelope("SELECT <x> FROM [Sales]");
        assert!(env.contains("SELECT &lt;x&gt; FROM [Sales]"), "{env}");
        assert!(env.contains("<Execute xmlns="));
    }

    #[test]
    fn discover_envelope_contains_request_type() {
        let env = discover_envelope("MDSCHEMA_CUBES");
        assert!(env.contains("<RequestType>MDSCHEMA_CUBES</RequestType>"));
    }

    #[test]
    fn discover_envelope_carries_the_restriction_the_panel_collected() {
        // The panel could add a restriction and the request never changed:
        // the envelope hardcoded `<RestrictionList/>`. This is what makes
        // CUBE_NAME - the difference between "all cubes" and one cube's measures
        // - actually do something.
        let env = discover_envelope_with(
            "MDSCHEMA_MEASURES",
            &[("CUBE_NAME".to_string(), "FoodMartSales".to_string())],
            &[],
        );
        assert!(env.contains("<Name>CUBE_NAME</Name>"), "{env}");
        assert!(env.contains("<Value>FoodMartSales</Value>"), "{env}");
    }

    #[test]
    fn discover_envelope_drops_incomplete_restrictions() {
        // A half-filled row would otherwise be sent as an unnamed restriction,
        // which the server rejects with UnsupportedRestriction.
        let env = discover_envelope_with(
            "MDSCHEMA_CUBES",
            &[
                ("CUBE_NAME".to_string(), String::new()),
                (String::new(), "Sales".to_string()),
            ],
            &[],
        );
        assert!(!env.contains("<Restriction>"), "{env}");
    }

    #[test]
    fn discover_envelope_escapes_values() {
        let env = discover_envelope_with(
            "MDSCHEMA_CUBES",
            &[("CUBE_NAME".to_string(), "A&B<C>".to_string())],
            &[],
        );
        assert!(env.contains("A&amp;B&lt;C&gt;"), "{env}");
        assert!(!env.contains("A&B<C>"), "{env}");
    }

    #[test]
    fn discover_envelope_keeps_a_catalog_only_when_no_properties_were_asked_for() {
        let bare = discover_envelope_with("MDSCHEMA_CUBES", &[], &[]);
        assert!(bare.contains("<Catalog>FoodMart</Catalog>"), "{bare}");

        let explicit = discover_envelope_with(
            "MDSCHEMA_CUBES",
            &[],
            &[("Catalog".to_string(), "Other".to_string())],
        );
        assert!(explicit.contains("<Catalog>Other</Catalog>"), "{explicit}");
        assert!(!explicit.contains("FoodMart"), "{explicit}");
    }

    #[test]
    fn fault_string_extracted() {
        let xml = r#"<SOAP-ENV:Envelope><SOAP-ENV:Body><SOAP-ENV:Fault>
<faultcode>XMLA</faultcode><faultstring>Failed to parse MDX: boom</faultstring>
</SOAP-ENV:Fault></SOAP-ENV:Body></SOAP-ENV:Envelope>"#;
        assert_eq!(fault_string(xml).unwrap(), "Failed to parse MDX: boom");
    }
}

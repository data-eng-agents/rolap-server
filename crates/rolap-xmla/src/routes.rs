//! Axum routes (Phase 3 Step 3.4).
//!
//! `POST /xmla` SOAP dispatch (Discover vs Execute) + fault mapping
//! (`Unauthorized` → Excel credential-prompt shape). Stateless: no
//! server-side sessions (the eMondrian session race in `test-workspace`
//! is the cautionary tale). See `PLAN.md` Step 3.4 and `SPEC.md` §1.4.

use std::sync::Arc;

use axum::{
    body::Body,
    extract::State,
    http::{header, StatusCode},
    response::Response,
    routing::post,
    Router,
};
use rolap_connector::DatabaseConnector;
use rolap_semantic::SemanticModel;

use crate::{discover, execute};

/// Shared state: the semantic model + the connector (one per deployment).
#[derive(Clone)]
pub struct AppState {
    pub model: SemanticModel,
    pub connector: Arc<dyn DatabaseConnector + Send + Sync>,
}

/// Build the XMLA router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/xmla", post(handle_xmla))
        .with_state(state)
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename = "Discover")]
struct DiscoverRequest {
    #[serde(rename = "RequestType")]
    request_type: String,
    #[serde(rename = "Restrictions", default)]
    restrictions: Option<Restrictions>,
}

#[derive(Debug, serde::Deserialize)]
struct Restrictions {
    #[serde(rename = "RestrictionList", default)]
    restriction_list: Vec<RestrictionList>,
}

#[derive(Debug, serde::Deserialize)]
struct RestrictionList {
    #[serde(rename = "$value", default)]
    entries: Vec<RestrictionEntry>,
}

#[derive(Debug, serde::Deserialize)]
struct RestrictionEntry {
    #[serde(rename = "$value")]
    value: String,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename = "Execute")]
struct ExecuteRequest {
    #[serde(rename = "Command")]
    command: Command,
}

#[derive(Debug, serde::Deserialize)]
struct Command {
    #[serde(rename = "Statement")]
    statement: String,
}

/// POST /xmla — dispatch Discover vs Execute.
pub async fn handle_xmla(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: String,
) -> Response<Body> {
    let action = headers
        .get("SOAPAction")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim_matches('"');

    if action.contains("Discover") {
        return discover_handler(state, body).await;
    }
    if action.contains("Execute") {
        return execute_handler(state, body).await;
    }

    Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .header(header::CONTENT_TYPE, "text/xml")
        .body(Body::from(soap::fault(
            "XMLA",
            &format!("Unsupported SOAPAction: {action}"),
        )))
        .unwrap()
}

async fn discover_handler(state: AppState, body: String) -> Response<Body> {
    let req: DiscoverRequest = match serde_xml_rs::from_str(&body) {
        Ok(r) => r,
        Err(e) => {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .header(header::CONTENT_TYPE, "text/xml")
                .body(Body::from(soap::fault(
                    "XMLA",
                    &format!("Bad Discover: {e}"),
                )))
                .unwrap();
        }
    };
    let restrictions: Vec<(&str, &str)> = req
        .restrictions
        .iter()
        .flat_map(|r| &r.restriction_list)
        .flat_map(|rl| &rl.entries)
        .filter_map(|e| {
            let (key, val) = e.value.split_once('=')?;
            Some((key, val))
        })
        .collect();
    match discover::rowset(&state.model, &req.request_type, &restrictions) {
        Ok(rowset) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/xml")
            .body(Body::from(soap::discover_response(&rowset)))
            .unwrap(),
        Err(e) => Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .header(header::CONTENT_TYPE, "text/xml")
            .body(Body::from(soap::fault("XMLA", &e.to_string())))
            .unwrap(),
    }
}

async fn execute_handler(state: AppState, body: String) -> Response<Body> {
    let req: ExecuteRequest = match serde_xml_rs::from_str(&body) {
        Ok(r) => r,
        Err(e) => {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .header(header::CONTENT_TYPE, "text/xml")
                .body(Body::from(soap::fault(
                    "XMLA",
                    &format!("Bad Execute: {e}"),
                )))
                .unwrap();
        }
    };
    let session = std::collections::BTreeMap::new();
    match execute::run_mdx(
        &state.model,
        state.connector.as_ref(),
        &req.command.statement,
        None,
        &session,
    )
    .await
    {
        Ok(result) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/xml")
            .body(Body::from(soap::execute_response(&execute::encode_result(
                &result,
            ))))
            .unwrap(),
        Err(e) => {
            let (status, fault) = fault_for(&e);
            Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, "text/xml")
                .body(Body::from(fault))
                .unwrap()
        }
    }
}

/// Map an ExecuteError to a SOAP fault + HTTP status.
fn fault_for(err: &execute::ExecuteError) -> (StatusCode, String) {
    match err {
        execute::ExecuteError::Parse(m) => (
            StatusCode::BAD_REQUEST,
            soap::fault("XMLA", &format!("Failed to parse MDX: {m}")),
        ),
        execute::ExecuteError::Resolve(m) => (
            StatusCode::BAD_REQUEST,
            soap::fault("XMLA", &format!("Failed to resolve: {m}")),
        ),
        execute::ExecuteError::Lower(m) => (
            StatusCode::BAD_REQUEST,
            soap::fault("XMLA", &format!("Failed to lower: {m}")),
        ),
        execute::ExecuteError::Compile(m) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            soap::fault("XMLA", &format!("Failed to compile: {m}")),
        ),
        execute::ExecuteError::Execute(m) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            soap::fault("XMLA", &format!("Backend error: {m}")),
        ),
        execute::ExecuteError::Materialize(m) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            soap::fault("XMLA", &format!("Failed to materialize: {m}")),
        ),
    }
}

/// SOAP envelope builders.
pub mod soap {
    /// Wrap inner `<root>` content in a DiscoverResponse envelope.
    pub fn discover_response(root: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/" SOAP-ENV:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
<SOAP-ENV:Body>
<DiscoverResponse xmlns="urn:schemas-microsoft-com:xml-analysis">
  <return>
    {root}
  </return>
</DiscoverResponse>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#
        )
    }

    /// Wrap inner `<root>` content in an ExecuteResponse envelope.
    pub fn execute_response(root: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/" SOAP-ENV:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
<SOAP-ENV:Body>
<ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis">
  <return>
    {root}
  </return>
</ExecuteResponse>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#
        )
    }

    /// Build a SOAP fault.
    pub fn fault(code: &str, message: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/">
<SOAP-ENV:Body>
<SOAP-ENV:Fault>
  <faultcode>{code}</faultcode>
  <faultstring>{message}</faultstring>
</SOAP-ENV:Fault>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fault_shape() {
        let f = soap::fault("XMLA", "bad");
        assert!(f.contains("<faultcode>XMLA</faultcode>"), "{f}");
        assert!(f.contains("<faultstring>bad</faultstring>"), "{f}");
    }

    #[test]
    fn discover_response_wraps_root() {
        let r = soap::discover_response("<root/>");
        assert!(r.contains("<DiscoverResponse"), "{r}");
        assert!(r.contains("<root/>"), "{r}");
    }

    #[test]
    fn execute_response_wraps_root() {
        let r = soap::execute_response("<root/>");
        assert!(r.contains("<ExecuteResponse"), "{r}");
        assert!(r.contains("<root/>"), "{r}");
    }

    #[test]
    fn discover_request_parses() {
        let xml = r#"<Discover><RequestType>MDSCHEMA_CUBES</RequestType></Discover>"#;
        let req: DiscoverRequest = serde_xml_rs::from_str(xml).unwrap();
        assert_eq!(req.request_type, "MDSCHEMA_CUBES");
    }

    #[test]
    fn execute_request_parses_statement() {
        let xml = r#"<Execute><Command><Statement>SELECT 1</Statement></Command></Execute>"#;
        let req: ExecuteRequest = serde_xml_rs::from_str(xml).unwrap();
        assert_eq!(req.command.statement, "SELECT 1");
    }
}

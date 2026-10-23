//! HTTP Basic Auth for the server's XMLA and control planes (DESKTOP_SPEC.md §3.1).
//!
//! Both the XMLA data plane and the schema control plane must never be
//! accidentally open. Credentials come from `ROLAP_USERNAME` /
//! `ROLAP_PASSWORD`; when they are absent both planes **fail closed**
//! with 503 rather than serving unauthenticated.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{HeaderValue, AUTHORIZATION};
use axum::http::{HeaderMap, Response, StatusCode};
use axum::middleware::Next;

/// Outcome of checking one request's credentials.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthOutcome {
    /// Credentials matched.
    Ok,
    /// Credentials were absent or wrong.
    Unauthorized,
    /// The server has no credentials configured, so the plane stays closed.
    NotConfigured,
}

/// Configured credentials, if the environment provides them.
pub fn configured() -> Option<(String, String)> {
    let user = std::env::var("ROLAP_USERNAME").ok()?;
    let pass = std::env::var("ROLAP_PASSWORD").ok()?;
    if user.is_empty() || pass.is_empty() {
        return None;
    }
    Some((user, pass))
}

/// Length-independent, value-constant-time byte comparison.
///
/// Early-returning comparisons leak the matching prefix length through timing.
/// This accumulates differences over the full length instead. The `max` is
/// folded in so different lengths cost the same too.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u8;
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= x ^ y;
    }
    diff == 0
}

/// Decode `Authorization: Basic base64(user:pass)` and compare.
pub fn check(headers: &HeaderMap, creds: Option<&(String, String)>) -> AuthOutcome {
    let Some((expected_user, expected_pass)) = creds else {
        return AuthOutcome::NotConfigured;
    };
    let Some(value) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return AuthOutcome::Unauthorized;
    };
    let Some(encoded) = value
        .strip_prefix("Basic ")
        .or_else(|| value.strip_prefix("basic "))
    else {
        return AuthOutcome::Unauthorized;
    };
    let decoded = match base64_decode(encoded.trim()) {
        Some(d) => d,
        None => return AuthOutcome::Unauthorized,
    };
    let decoded = match String::from_utf8(decoded) {
        Ok(s) => s,
        Err(_) => return AuthOutcome::Unauthorized,
    };
    let Some((user, pass)) = decoded.split_once(':') else {
        return AuthOutcome::Unauthorized;
    };
    // Compare both parts; do not short-circuit on the username.
    let user_ok = constant_time_eq(user.as_bytes(), expected_user.as_bytes());
    let pass_ok = constant_time_eq(pass.as_bytes(), expected_pass.as_bytes());
    if user_ok & pass_ok {
        AuthOutcome::Ok
    } else {
        AuthOutcome::Unauthorized
    }
}

/// Response for a rejected request: 401 with a challenge, or 503 explaining
/// that the server has no credentials configured.
///
/// Kept for the control plane, which is JSON. XMLA callers should use
/// [`rejection_for`] so the same outcome is rendered as SOAP on that route.
pub fn rejection(outcome: &AuthOutcome) -> (StatusCode, String, Option<HeaderValue>) {
    rejection_for(outcome.clone(), false)
}

/// Render a rejection in the wire format the route's clients actually speak.
///
/// `xmla` selects SOAP. This matters because a SOAP client cannot parse a JSON
/// body: MSOLAP received `401 application/json`, failed to read the challenge,
/// and reported a generic "Bad Request" while never sending credentials. The
/// control plane stays JSON because that is what the desktop client unmarshals.
pub fn rejection_for(
    outcome: AuthOutcome,
    xmla: bool,
) -> (StatusCode, String, Option<HeaderValue>) {
    let (status, message, challenge) = rejection_message(&outcome);
    if xmla {
        (status, soap_fault(&message), challenge)
    } else {
        (
            status,
            format!("{{\"error\":{}}}", json_string(&message)),
            challenge,
        )
    }
}

fn rejection_message(outcome: &AuthOutcome) -> (StatusCode, String, Option<HeaderValue>) {
    match outcome {
        AuthOutcome::Ok => unreachable!("rejection() called for an accepted request"),
        AuthOutcome::NotConfigured => (
            StatusCode::SERVICE_UNAVAILABLE,
            "server is disabled: set ROLAP_USERNAME and ROLAP_PASSWORD on the server".to_string(),
            None,
        ),
        AuthOutcome::Unauthorized => (
            StatusCode::UNAUTHORIZED,
            "authentication required".to_string(),
            Some(HeaderValue::from_static("Basic realm=\"rolap\"")),
        ),
    }
}

/// Axum middleware enforcing [`check`], applied with
/// `from_fn_with_state(creds, auth::verify)`.
///
/// Credentials are captured once at startup rather than read per request, which
/// has two payoffs: the startup warning in `main` and the gate that enforces it
/// cannot disagree, and the middleware is testable without mutating process-global
/// environment variables (which is racy under `cargo test`'s threads).
///
/// Both planes enforce the same gate, so both reject on the same conditions:
/// 503 when the server has no credentials configured, 401 with a
/// `WWW-Authenticate` challenge when they are wrong or absent. They differ only
/// in the body format, chosen per route below.
pub async fn verify(
    State(creds): State<Option<(String, String)>>,
    request: Request,
    next: Next,
) -> Response<Body> {
    // Log only the scheme, never the header value: a Basic header carries the
    // base64 credentials. This distinguishes "no Authorization header" from "a
    // scheme we do not accept", which the rejection message alone cannot.
    let auth_scheme = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split_whitespace().next().unwrap_or("<empty>"))
        .unwrap_or("none");
    tracing::info!(
        target: "auth",
        auth_scheme = %auth_scheme,
        method = %request.method(),
        path = %request.uri().path(),
        "authentication attempt"
    );

    let outcome = check(request.headers(), creds.as_ref());
    if outcome == AuthOutcome::Ok {
        return next.run(request).await;
    }
    // The XMLA data plane speaks SOAP; the control plane speaks JSON. Answering
    // a rejected MSOLAP request with JSON left it unable to read the challenge.
    let xmla = request.uri().path() == "/xmla";
    let (status, body, challenge) = rejection_for(outcome, xmla);
    tracing::warn!(
        target: "auth",
        status = status.as_u16(),
        path = %request.uri().path(),
        "rejected unauthenticated request"
    );
    let content_type = if xmla {
        "application/soap+xml"
    } else {
        "application/json"
    };
    let mut resp = Response::builder()
        .status(status)
        .header(axum::http::header::CONTENT_TYPE, content_type);
    if let Some(c) = challenge {
        resp = resp.header("www-authenticate", c);
    }
    resp.body(Body::from(body))
        .expect("static response is well formed")
}

/// A SOAP 1.1 Fault carrying the same message the JSON body would have used.
fn soap_fault(message: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<soap:Body><soap:Fault>\
<faultcode>soap:Client</faultcode>\
<faultstring>{}</faultstring>\
<detail>{}</detail>\
</soap:Fault></soap:Body></soap:Envelope>",
        xml_escape(message),
        xml_escape(message)
    )
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Minimal JSON string escaping for the one field we emit.
fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Minimal standard-alphabet base64 decoder.
///
/// Avoids pulling in a dependency for ~30 lines: the control plane only ever
/// decodes short `user:pass` blobs.
fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &c in input.as_bytes() {
        if c == b'=' {
            break;
        }
        // Whitespace is legal in base64 bodies.
        if c.is_ascii_whitespace() {
            continue;
        }
        let v = val(c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    fn basic(user: &str, pass: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        // "user:pass" base64-encoded, with padding.
        let raw = format!("{user}:{pass}");
        let encoded = base64_encode(raw.as_bytes());
        h.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Basic {encoded}")).unwrap(),
        );
        h
    }

    /// Encode helper for tests (the server never encodes).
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

    #[test]
    fn base64_roundtrips_including_padding() {
        for s in ["a:b", "user:pass", "u:p", "rolap:rolap", "x:"] {
            let enc = base64_encode(s.as_bytes());
            assert_eq!(base64_decode(&enc).unwrap(), s.as_bytes(), "{s}");
        }
    }

    #[test]
    fn accepts_correct_credentials() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        let h = basic("rolap", "s3cret");
        assert_eq!(check(&h, Some(&creds)), AuthOutcome::Ok);
    }

    #[test]
    fn rejects_wrong_password() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        assert_eq!(
            check(&basic("rolap", "wrong"), Some(&creds)),
            AuthOutcome::Unauthorized
        );
    }

    #[test]
    fn rejects_wrong_user() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        assert_eq!(
            check(&basic("mallory", "s3cret"), Some(&creds)),
            AuthOutcome::Unauthorized
        );
    }

    #[test]
    fn rejects_missing_header() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        assert_eq!(
            check(&HeaderMap::new(), Some(&creds)),
            AuthOutcome::Unauthorized
        );
    }

    #[test]
    fn rejects_non_basic_scheme() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        let mut h = HeaderMap::new();
        h.insert(AUTHORIZATION, HeaderValue::from_static("Bearer abc"));
        assert_eq!(check(&h, Some(&creds)), AuthOutcome::Unauthorized);
    }

    #[test]
    fn rejects_when_no_credentials_configured() {
        // Fail closed: a state-mutating plane must not be open by accident.
        let h = basic("anyone", "anything");
        assert_eq!(check(&h, None), AuthOutcome::NotConfigured);
    }

    #[test]
    fn rejection_for_unconfigured_is_503_not_401() {
        let (status, body, challenge) = rejection(&AuthOutcome::NotConfigured);
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("ROLAP_USERNAME"));
        assert!(challenge.is_none());
    }

    #[test]
    fn rejection_for_bad_credentials_is_401_with_challenge() {
        let (status, _, challenge) = rejection(&AuthOutcome::Unauthorized);
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(challenge.is_some(), "must send WWW-Authenticate");
    }

    #[test]
    fn constant_time_eq_matches_semantics() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(!constant_time_eq(b"", b"a"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn password_containing_a_colon_still_works() {
        let creds = ("u".to_string(), "pa:ss:word".to_string());
        assert_eq!(
            check(&basic("u", "pa:ss:word"), Some(&creds)),
            AuthOutcome::Ok
        );
    }

    // The XMLA data plane is SOAP. Answering a rejected MSOLAP request with
    // `application/json` left MSOLAP unable to parse the 401, so it never acted
    // on the WWW-Authenticate challenge and reported a generic "Bad Request"
    // instead. The response has to be SOAP on the SOAP route and JSON on the
    // control plane; these tests pin both so the two cannot drift again.
    #[test]
    fn xmla_rejection_is_a_soap_fault_not_json() {
        let (status, body, challenge) = rejection_for(AuthOutcome::Unauthorized, true);
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(challenge.is_some(), "must send WWW-Authenticate");
        assert!(
            body.contains("Fault"),
            "an XMLA client cannot parse a JSON body; got: {body}"
        );
        assert!(
            !body.trim_start().starts_with('{'),
            "SOAP route must not answer with JSON: {body}"
        );
    }

    #[test]
    fn control_plane_rejection_stays_json() {
        let (status, body, _) = rejection_for(AuthOutcome::Unauthorized, false);
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(body.contains("authentication required"));
        assert!(
            body.trim_start().starts_with('{'),
            "control plane is JSON: {body}"
        );
    }

    #[test]
    fn xmla_not_configured_is_also_a_soap_fault() {
        let (status, body, _) = rejection_for(AuthOutcome::NotConfigured, true);
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            body.contains("Fault"),
            "a 503 on the XMLA route must still be SOAP: {body}"
        );
        assert!(body.contains("ROLAP_USERNAME"), "must name the variable");
    }
}

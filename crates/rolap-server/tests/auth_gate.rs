//! The authentication gate as the HTTP client actually experiences it.
//!
//! This exists because the gate was wrong in a way only a real request would show.
//! `/xmla` - the endpoint Excel and Power BI connect to - was left unauthenticated
//! while the control plane was gated, so anyone who could reach the port could run
//! arbitrary MDX against the warehouse. Tracked as backlog B11 (SPEC A2.9).
//!
//! These drive a real `Router` through `oneshot` rather than calling `check`
//! directly, so they cover the part that is easy to regress: a route mounted
//! without the layer, or a middleware that returns the right outcome but the wrong
//! status/header. Both produce a `200` from the data plane to an anonymous caller.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use rolap_server::auth;
use tower::ServiceExt;

const USER: &str = "studio";
const PASS: &str = "s3cret";

/// A stand-in for the real server: one public health route and one gated data
/// route, mirroring how `main` composes `/healthz` + `/xmla`.
fn test_app(creds: Option<(&str, &str)>) -> Router {
    let creds = creds.map(|(u, p)| (u.to_string(), p.to_string()));
    let gate = axum::middleware::from_fn_with_state(creds, auth::verify);
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .merge(
            Router::new()
                .route("/xmla", get(|| async { "executed" }))
                .layer(gate),
        )
}

async fn get_xmla(creds: Option<(&str, &str)>, auth_header: Option<&str>) -> (StatusCode, String) {
    let mut req = Request::builder().uri("/xmla").method("GET");
    if let Some(a) = auth_header {
        req = req.header(header::AUTHORIZATION, a);
    }
    let resp = test_app(creds)
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 64 * 1024)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

fn basic(user: &str, pass: &str) -> String {
    // A local encoder rather than reaching into the crate: the header format is
    // the thing under test, so it should be written out here independently. If
    // `std::env::var("x").ok()?` semantics ever changed, this stays fixed.
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let raw = format!("{user}:{pass}").into_bytes();
    let mut out = String::new();
    for chunk in raw.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            A[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            A[n as usize & 63] as char
        } else {
            '='
        });
    }
    format!("Basic {out}")
}

/// Guards the encoder above against a silently wrong implementation, which would
/// otherwise make every other test in this file pass for the wrong reason.
/// This is the exact header Excel sends for `studio:s3cret`.
#[test]
fn the_test_encoder_matches_the_header_excel_sends() {
    assert_eq!(basic(USER, PASS), "Basic c3R1ZGlvOnMzY3JldA==");
}

#[tokio::test]
async fn correct_credentials_reach_the_data_plane() {
    let (status, body) = get_xmla(Some((USER, PASS)), Some(&basic(USER, PASS))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "executed");
}

#[tokio::test]
async fn anonymous_is_challenged_not_served() {
    // The regression this file exists for: this used to be 200 "executed".
    let (status, body) = get_xmla(Some((USER, PASS)), None).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "an anonymous caller must not execute MDX"
    );
    assert!(
        !body.contains("executed"),
        "the handler ran despite the rejection: {body}"
    );
    assert!(
        body.contains("authentication required"),
        "the 401 must say what went wrong, got: {body}"
    );
}

#[tokio::test]
async fn rejection_carries_a_www_authenticate_challenge() {
    // Excel and Power BI prompt for credentials from this header. Without it a
    // 401 surfaces as a generic connection error instead of a login prompt.
    let resp = test_app(Some((USER, PASS)))
        .oneshot(Request::builder().uri("/xmla").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let challenge = resp
        .headers()
        .get(header::WWW_AUTHENTICATE)
        .expect("401 without a challenge header");
    let challenge = challenge.to_str().unwrap();
    assert!(
        challenge.starts_with("Basic"),
        "unexpected challenge: {challenge}"
    );
    assert!(
        challenge.contains("realm=\"rolap\""),
        "the realm must be stable for clients to cache credentials, got: {challenge}"
    );
}

#[tokio::test]
async fn wrong_password_is_rejected() {
    let (status, _) = get_xmla(Some((USER, PASS)), Some(&basic(USER, "wrong"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn wrong_username_is_rejected() {
    let (status, _) = get_xmla(Some((USER, PASS)), Some(&basic("someone-else", PASS))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn unconfigured_server_fails_closed_rather_than_serving_open() {
    // The dangerous failure mode: "I forgot to set the env vars" silently
    // becoming an unauthenticated warehouse. 503 is the deliberate answer.
    let (status, body) = get_xmla(None, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        !body.contains("executed"),
        "an unconfigured server served the data plane: {body}"
    );
    assert!(
        body.contains("ROLAP_USERNAME"),
        "the 503 must name the env vars to set, got: {body}"
    );
}

#[tokio::test]
async fn unconfigured_server_does_not_accept_arbitrary_credentials() {
    // Guard against a future "if no creds configured, skip the check" shortcut.
    let (status, _) = get_xmla(None, Some(&basic("anything", "at-all"))).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn health_check_stays_open_for_orchestration() {
    // Compose, Docker and any uptime probe have no credentials. Gating this would
    // report the container unhealthy while it is serving perfectly well, so the
    // gate must never be applied to the whole router.
    let resp = test_app(Some((USER, PASS)))
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn prefix_of_a_valid_password_is_not_enough() {
    // Guards a plausible refactor: `starts_with` on the decoded secret instead of
    // a constant-time comparison of the whole thing.
    let (status, _) = get_xmla(Some((USER, PASS)), Some(&basic(USER, "s3c"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn malformed_authorization_header_is_rejected_not_panicking() {
    for header in [
        "Basic",
        "Basic ",
        "Basic !!!!not-base64!!!!",
        "Bearer studio:s3cret",
        "",
    ] {
        let (status, body) = get_xmla(Some((USER, PASS)), Some(header)).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "header {header:?} should be rejected"
        );
        assert!(!body.contains("executed"), "header {header:?} executed MDX");
    }
}

//! The compatibility acceptance suite — see `docs/TESTING.md §4` and
//! `docs/SPEC.md §7`. Two kinds of test live here:
//!
//! 1. `capture_*` — run against eMondrian only, to establish/update golden
//!    files. These always run.
//! 2. `compat_*` — run the same MDX against **both** eMondrian and
//!    `rolap-server`, normalize both, and assert equality. These are
//!    `#[ignore]`d until `rolap-xmla` implements `Execute` (see
//!    `crates/rolap-xmla`), so CI stays green on a still-scaffolded server
//!    instead of failing on work not yet done — un-ignore them as each
//!    piece of MDX grammar lands, per `docs/ROADMAP.md` Phase 2/3.

mod common;
use common::*;
use insta::assert_snapshot;
use rolap_connector::DatabaseConnector;

#[tokio::test]
async fn capture_discover_cubes() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env.discover_emondrian("MDSCHEMA_CUBES", &[]).await.unwrap();
    assert_snapshot!(
        "emondrian_discover_cubes",
        normalize_xmla_response(&response)
    );
}

#[tokio::test]
async fn capture_discover_measures() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env
        .discover_emondrian("MDSCHEMA_MEASURES", &[("CUBE_NAME", "Sales")])
        .await
        .unwrap();
    assert_snapshot!(
        "emondrian_discover_measures",
        normalize_xmla_response(&response)
    );
}

/// Macro for the "capture a golden from eMondrian" half of a corpus case.
macro_rules! capture_mdx {
    ($name:ident, $mdx:expr) => {
        #[tokio::test]
        async fn $name() {
            let env = TestEnvironment::start().await.expect("env start failed");
            let response = env
                .execute_mdx_emondrian($mdx, "FoodMart")
                .await
                .expect("MDX execute against eMondrian failed");
            assert_snapshot!(
                concat!("emondrian_", stringify!($name)),
                normalize_xmla_response(&response)
            );
        }
    };
}

/// Macro for the real acceptance test: run the same MDX against eMondrian
/// AND rolap-server, normalize both, and diff.
///
/// A case moves from [`compat_mdx_pending`] to this macro as soon as the
/// query shape is implemented — one case at a time, not the whole corpus at
/// once (`docs/TESTING.md §2`).
macro_rules! compat_mdx {
    ($name:ident, $mdx:expr) => {
        #[tokio::test]
        async fn $name() {
            compat_mdx_body!($name, $mdx);
        }
    };
}

/// The still-unimplemented variant: same test, parked with a reason so it is
/// visible in `cargo test -- --ignored` and in the ignore list. The reason is
/// part of the record: a parked case must say *what* is missing, not just
/// that something is.
macro_rules! compat_mdx_pending {
    ($name:ident, $mdx:expr) => {
        compat_mdx_pending!(
            $name,
            $mdx,
            "enable once rolap-xmla implements Execute for this query shape"
        );
    };
    ($name:ident, $mdx:expr, $reason:literal) => {
        #[tokio::test]
        #[ignore = $reason]
        async fn $name() {
            compat_mdx_body!($name, $mdx);
        }
    };
}

macro_rules! compat_mdx_body {
    ($name:ident, $mdx:expr) => {
        let env = TestEnvironment::start().await.expect("env start failed");
        let reference = env
            .execute_mdx_emondrian($mdx, "FoodMart")
            .await
            .expect("MDX execute against eMondrian failed");
        let under_test = env
            .execute_mdx_rolap($mdx, "FoodMart")
            .await
            .expect("MDX execute against rolap-server failed");
        pretty_assertions::assert_eq!(
            normalize_cell_values(&normalize_xmla_response(&reference)),
            normalize_cell_values(&normalize_xmla_response(&under_test)),
            "rolap-server's MDDataSet must match eMondrian's for: {}",
            $mdx
        );
    };
}

capture_mdx!(
    basic_measure_on_columns,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     {[Time].[1997].Children} ON ROWS FROM [Sales]"
);
#[tokio::test]
async fn rolap_execute_sends_configured_basic_auth() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("auth assertion server must bind");
    let address = listener
        .local_addr()
        .expect("listener must have an address");
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("client must connect");
        let mut raw = Vec::new();
        let mut chunk = [0u8; 1024];
        let header_end = loop {
            let read = socket
                .read(&mut chunk)
                .await
                .expect("request must be readable");
            assert!(read > 0, "client closed connection before sending headers");
            raw.extend_from_slice(&chunk[..read]);
            if let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                break end + 4;
            }
            assert!(raw.len() <= 8192, "request headers are unexpectedly large");
        };
        let headers = String::from_utf8_lossy(&raw[..header_end]).into_owned();
        let content_length = headers
            .lines()
            .filter_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .next()
            .unwrap_or(0);
        while raw.len() < header_end + content_length {
            let read = socket
                .read(&mut chunk)
                .await
                .expect("body must be readable");
            assert!(read > 0, "client closed connection before sending body");
            raw.extend_from_slice(&chunk[..read]);
        }

        let authorization = headers
            .lines()
            .filter_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("authorization")
                    .then(|| value.trim().to_string())
            })
            .next()
            .expect("rolap request must include an Authorization header");
        assert_eq!(authorization, "Basic c3R1ZGlvOnMzY3JldA==");

        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .expect("assertion server must respond");
    });

    let env = TestEnvironment::for_auth_test(
        format!("http://{address}/xmla"),
        Some("studio".to_string()),
        Some("s3cret".to_string()),
    );
    let body = env
        .execute_mdx_rolap("SELECT {} ON COLUMNS FROM [Sales]", "FoodMart")
        .await
        .expect("authenticated test request must succeed");
    assert_eq!(body, "ok");
    server.await.expect("assertion server must complete");
}

#[tokio::test]
async fn compat_basic_measure_on_columns() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let reference = env
        .execute_mdx_emondrian(
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
             {[Time].[1997].Children} ON ROWS FROM [Sales]",
            "FoodMart",
        )
        .await
        .expect("MDX execute against eMondrian failed");
    let under_test = env
        .execute_mdx_rolap(
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
             {[Time].[1997].Children} ON ROWS FROM [Sales]",
            "FoodMart",
        )
        .await
        .expect("MDX execute against rolap-server failed");
    pretty_assertions::assert_eq!(
        normalize_xmla_response(&reference),
        normalize_xmla_response(&under_test),
        "rolap-server's MDDataSet must match eMondrian's for: basic measure on columns"
    );
}

capture_mdx!(
    crossjoin_year_product,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     NON EMPTY CrossJoin({[Product].[Product Family].Members}, \
       {[Time].[1997].[Q1], [Time].[1997].[Q2]}) ON ROWS FROM [Sales]"
);
compat_mdx!(
    compat_crossjoin_year_product,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     NON EMPTY CrossJoin({[Product].[Product Family].Members}, \
       {[Time].[1997].[Q1], [Time].[1997].[Q2]}) ON ROWS FROM [Sales]"
);

capture_mdx!(
    topcount_products,
    "SELECT {[Measures].[Store Sales]} ON COLUMNS, \
     TopCount([Product].[Product Name].Members, 10, [Measures].[Store Sales]) \
     ON ROWS FROM [Sales]"
);
compat_mdx_pending!(
    compat_topcount_products,
    "SELECT {[Measures].[Store Sales]} ON COLUMNS, \
     TopCount([Product].[Product Name].Members, 10, [Measures].[Store Sales]) \
     ON ROWS FROM [Sales]",
    "eMondrian's own answer is corrupt: it returns 10 tuples for 5 product names, \
     five of them carrying the measure value as the first level key \
     ([Product].[1499.97].[Non-Consumable]...) and empty cells. rolap-server \
     returns the correct 5 tuples in descending sales order. Never match the \
     oracle's bug — see docs/PHASE3-T4-MDXDATASET-PARITY.md §6."
);

capture_mdx!(
    calculated_member_profit,
    "WITH MEMBER [Measures].[Profit] AS \
       [Measures].[Store Sales] - [Measures].[Store Cost] \
     SELECT {[Measures].[Store Sales], [Measures].[Store Cost], [Measures].[Profit]} \
     ON COLUMNS, {[Time].[1997].[Q1]} ON ROWS FROM [Sales]"
);
compat_mdx!(
    compat_calculated_member_profit,
    "WITH MEMBER [Measures].[Profit] AS \
       [Measures].[Store Sales] - [Measures].[Store Cost] \
     SELECT {[Measures].[Store Sales], [Measures].[Store Cost], [Measures].[Profit]} \
     ON COLUMNS, {[Time].[1997].[Q1]} ON ROWS FROM [Sales]"
);

// ── DuckDB corpus run (Phase 3 Step 3.6) ─────────────────────────────
//
// All 16 seed queries compile against DuckDB — the backend-agnosticism
// proof (ADR-0002: DuckDB is CI/test-only, never a product target).
// Execution against the synthetic DuckDB sample is not possible (different
// schema: db.sales vs foodmart.sales_fact_1997); a FoodMart-shaped DuckDB
// database would be needed for that.

fn foodmart_model() -> rolap_semantic::SemanticModel {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../rolap-ir/tests/fixtures/foodmart.yaml"
    );
    let text = std::fs::read_to_string(path).expect("foodmart fixture must exist");
    rolap_semantic::SemanticModel::load_str(&text, "foodmart.yaml").expect("fixture must validate")
}

/// All 16 seeds compile against DuckDB (backend-agnostic compilation).
#[tokio::test]
async fn duckdb_corpus_all_seeds_compile() {
    let model = foodmart_model();
    let connector = rolap_connector::DuckDBConnector::connect(
        &std::env::var("ROLAP_DUCKDB_SAMPLE").unwrap_or_else(|_| {
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../test-workspace/sample-data/duckdb/sample.duckdb"
            )
            .to_string()
        }),
        "",
        "",
        "",
    )
    .expect("duckdb connector");
    let session =
        std::collections::BTreeMap::from([("$user.store_country".to_string(), "USA".to_string())]);

    for path in SEED_PATHS {
        let mdx_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test-workspace/tests/mdx/"
        );
        let text = std::fs::read_to_string(format!("{mdx_path}{path}"))
            .unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
        let ast = rolap_mdx::parse_mdx(text.trim())
            .unwrap_or_else(|e| panic!("parse failed for {path}: {e:?}"));
        let ir = rolap_ir::Resolver::new(&model)
            .resolve(&ast, Some("RegionalManager"))
            .unwrap_or_else(|e| panic!("resolve failed for {path}: {e}"));
        let plan = rolap_ir::lower(&ir, &model, &session)
            .unwrap_or_else(|e| panic!("lower failed for {path}: {e}"));
        let caps = connector.capabilities();
        let sql = rolap_sql::compile(&plan.root, "duckdb", &caps)
            .unwrap_or_else(|e| panic!("compile failed for {path}: {e}"));
        assert!(sql.contains("SELECT"), "{path}: {sql}");
    }
}

const SEED_PATHS: &[&str] = &[
    "01-basic/select-measure-on-columns.mdx",
    "01-basic/select-measure-on-rows.mdx",
    "01-basic/select-two-measures.mdx",
    "02-dimensions/crossjoin-year-product.mdx",
    "02-dimensions/crossjoin-measures.mdx",
    "02-dimensions/crossjoin-two-drilldowns.mdx",
    "02-dimensions/product-category-members.mdx",
    "03-filters/where-country-usa.mdx",
    "03-filters/where-year-1997.mdx",
    "03-filters/where-measure.mdx",
    "04-functions/nonempty.mdx",
    "04-functions/topcount.mdx",
    "04-functions/order.mdx",
    "04-functions/hierarchize-addcalculatedmembers.mdx",
    "05-calculated-members/simple-arithmetic.mdx",
    "05-calculated-members/ratio.mdx",
    "06-subtotals/subtotal-by-year.mdx",
    "06-subtotals/grand-total.mdx",
    "07-drilldown/drilldown-year-quarter.mdx",
    "07-drilldown/drilldown-product-family.mdx",
];

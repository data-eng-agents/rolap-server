//! Backend connectors (Phase 1 Step 1.6 scaffolding; ClickHouse + DuckDB
//! query paths landed in Phase 3 Step 3.3).
//!
//! Each backend gets a config-holding struct with a real [`Capabilities`]
//! profile. ClickHouse executes over the native protocol
//! (`clickhouse_arrow`), DuckDB embedded via ADBC; Doris stays
//! `NotImplemented` until Phase 4 and StarRocks post-v1 (see
//! `docs/ARCHITECTURE.md` §3.6). Capability values below are the starting
//! point `rolap-sql` consults; correcting one is a compiler-behavior change
//! and needs its test updated alongside.

use super::{Capabilities, DatabaseConnector, Error};
use async_trait::async_trait;

/// Shared connection parameters.
#[derive(Debug, Clone)]
pub struct Endpoint {
    /// `host:port` of the backend's primary protocol.
    pub endpoint: String,
    pub username: String,
    pub password: String,
    pub database: String,
}

impl Endpoint {
    fn validated(
        backend: &'static str,
        endpoint: &str,
        username: &str,
        password: &str,
        database: &str,
    ) -> Result<Self, Error> {
        if endpoint.trim().is_empty() {
            return Err(Error::Connection(format!(
                "{backend}: endpoint must not be empty"
            )));
        }
        Ok(Self {
            endpoint: endpoint.to_string(),
            username: username.to_string(),
            password: password.to_string(),
            database: database.to_string(),
        })
    }
}

macro_rules! backend {
    ($name:ident, $doc:expr, $dialect:expr, $caps:expr) => {
        #[doc = $doc]
        #[derive(Debug, Clone)]
        pub struct $name {
            pub endpoint: Endpoint,
        }

        impl $name {
            /// Build the connector config. Does not dial — the query path
            /// lands with the backend's phase (see module docs).
            pub fn connect(
                endpoint: &str,
                username: &str,
                password: &str,
                database: &str,
            ) -> Result<Self, Error> {
                Ok(Self {
                    endpoint: Endpoint::validated(
                        stringify!($name),
                        endpoint,
                        username,
                        password,
                        database,
                    )?,
                })
            }

            /// The capability profile (also returned by the trait method).
            pub fn profile() -> Capabilities {
                $caps
            }

            /// Backend dialect key for the SQL compiler.
            pub fn dialect() -> &'static str {
                $dialect
            }
        }
    };
}

backend!(
    ClickHouseConnector,
    "ClickHouse (v1 production target). ADBC-first, native fallback.",
    "clickhouse",
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: true,
        approx_aggregations: true,
    }
);

backend!(
    DorisConnector,
    "Apache Doris (Phase 4). Flight SQL/ADBC with mandatory MySQL-protocol fallback.",
    "doris",
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: false,
        approx_aggregations: true,
    }
);

backend!(
    StarRocksConnector,
    "StarRocks (post-v1). Flight SQL/ADBC with MySQL-protocol fallback.",
    "starrocks",
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: true,
        approx_aggregations: true,
    }
);

backend!(
    DuckDBConnector,
    "DuckDB (CI/test-only second backend — ADR-0002, never a product target). Embedded/ADBC, no server process.",
    "duckdb",
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: false,
        approx_aggregations: true,
    }
);

// ── Query paths ──────────────────────────────────────────────────────

#[async_trait]
impl DatabaseConnector for ClickHouseConnector {
    async fn execute(&self, sql: &str) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        super::clickhouse::execute(&self.endpoint, sql).await
    }

    /// Pass the caller's id through to the native client. The id has to be a
    /// UUID (or 32-hex) for `KILL QUERY` to accept it, so an implausible id
    /// falls back to a freshly minted one rather than becoming unkillable.
    async fn execute_with_id(
        &self,
        sql: &str,
        query_id: &str,
    ) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        match uuid::Uuid::parse_str(query_id) {
            Ok(id) => super::clickhouse::execute_with_qid(&self.endpoint, sql, Some(id)).await,
            Err(_) => super::clickhouse::execute(&self.endpoint, sql).await,
        }
    }

    fn capabilities(&self) -> Capabilities {
        Self::profile()
    }

    fn name(&self) -> &'static str {
        Self::dialect()
    }

    async fn cancel(&self, query_id: &str) -> Result<(), Error> {
        super::clickhouse::cancel(&self.endpoint, query_id).await
    }
}

#[async_trait]
impl DatabaseConnector for DuckDBConnector {
    async fn execute(&self, sql: &str) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        super::duckdb::execute(&self.endpoint, sql).await
    }

    fn capabilities(&self) -> Capabilities {
        Self::profile()
    }

    fn name(&self) -> &'static str {
        Self::dialect()
    }

    async fn cancel(&self, query_id: &str) -> Result<(), Error> {
        super::duckdb::cancel(query_id).await
    }
}

macro_rules! stubbed_backend {
    ($name:ident) => {
        #[async_trait]
        impl DatabaseConnector for $name {
            async fn execute(
                &self,
                _sql: &str,
            ) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
                Err(Error::NotImplemented(stringify!($name)))
            }

            fn capabilities(&self) -> Capabilities {
                Self::profile()
            }

            fn name(&self) -> &'static str {
                Self::dialect()
            }

            async fn cancel(&self, _query_id: &str) -> Result<(), Error> {
                Err(Error::NotImplemented(stringify!($name)))
            }
        }
    };
}

// Doris lands in Phase 4, StarRocks post-v1 — stubs until then.
stubbed_backend!(DorisConnector);
stubbed_backend!(StarRocksConnector);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_endpoint_is_rejected() {
        assert!(ClickHouseConnector::connect("", "u", "p", "db").is_err());
        assert!(DuckDBConnector::connect("  ", "u", "p", "db").is_err());
    }

    #[test]
    fn backends_are_not_interchangeable() {
        // Guardrail for the hard rule: capability profiles differ, so the
        // SQL compiler must consult them per backend (ARCHITECTURE §3.6).
        let ch = ClickHouseConnector::connect("h:9000", "u", "p", "db").unwrap();
        let dd = DuckDBConnector::connect("h:0000", "u", "p", "db").unwrap();
        let doris = DorisConnector::connect("h:9030", "u", "p", "db").unwrap();
        assert!(ch.capabilities().materialized_view_rewrite);
        assert!(!dd.capabilities().materialized_view_rewrite);
        assert!(!doris.capabilities().materialized_view_rewrite);
        assert!(ch.capabilities().exact_distinct_count);
    }

    #[test]
    fn future_backends_stay_stubbed() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            // Doris (Phase 4) and StarRocks (post-v1): query path untouched.
            let doris = DorisConnector::connect("h:9030", "u", "p", "db").unwrap();
            assert!(matches!(
                doris.execute("SELECT 1").await,
                Err(Error::NotImplemented(_))
            ));
            let sr = StarRocksConnector::connect("h:9030", "u", "p", "db").unwrap();
            assert!(matches!(
                sr.execute("SELECT 1").await,
                Err(Error::NotImplemented(_))
            ));
            // DuckDB cancel has no server-side kill endpoint (embedded).
            let dd = DuckDBConnector::connect("dummy.duckdb", "", "", "").unwrap();
            assert!(matches!(
                dd.cancel("anything").await,
                Err(Error::NotImplemented(_))
            ));
        });
    }

    #[test]
    fn unreachable_clickhouse_fails_closed() {
        // A listener that accepts and immediately drops: the driver fails
        // during the handshake instead of TCP-retrying a dead port (which
        // costs ~21s per run — too slow for a unit suite).
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                loop {
                    let _ = listener.accept().await;
                }
            });
            let ch =
                ClickHouseConnector::connect(&format!("127.0.0.1:{port}"), "u", "p", "db").unwrap();
            assert!(ch.execute("SELECT 1").await.is_err());
            // Implausible ids are refused without dialing.
            assert!(ch.cancel("'; DROP TABLE t; --").await.is_err());
        });
    }

    /// Live smoke: ClickHouse native round trip. Ignored by default; run
    /// manually against the test-workspace cluster (Step 3.3 exit gate):
    /// `docker compose -f test-workspace/docker-compose.test.yml up -d clickhouse`
    /// then `cargo test -p rolap-connector -- --ignored`.
    /// Env mirrors the harness (`CLICKHOUSE_NATIVE_PORT`, `CLICKHOUSE_USER`,
    /// `CLICKHOUSE_PASSWORD`). Defaults match the live cluster's `rolap`
    /// user (04-rolap-user.sql, AGENTS.md §0); the scaffold compose uses
    /// passwordless `default`.
    #[ignore]
    #[tokio::test]
    async fn live_clickhouse_select_1() {
        let port = std::env::var("CLICKHOUSE_NATIVE_PORT").unwrap_or_else(|_| "9000".to_string());
        let user = std::env::var("CLICKHOUSE_USER").unwrap_or_else(|_| "rolap".to_string());
        let password = std::env::var("CLICKHOUSE_PASSWORD").unwrap_or_else(|_| "rolap".to_string());
        let ch = ClickHouseConnector::connect(
            &format!("localhost:{port}"),
            &user,
            &password,
            "foodmart",
        )
        .unwrap();
        let batches = ch.execute("SELECT 1 AS one").await.unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].num_rows(), 1);
    }

    /// Live smoke: DuckDB ADBC round trip. Ignored by default; needs the
    /// driver (`ROLAP_DUCKDB_DRIVER`, see AGENTS.md) and a sample db
    /// (`ROLAP_DUCKDB_SAMPLE`, defaults to the test-workspace sample).
    #[ignore]
    #[tokio::test]
    async fn live_duckdb_select_1() {
        let path = std::env::var("ROLAP_DUCKDB_SAMPLE").unwrap_or_else(|_| {
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../test-workspace/sample-data/duckdb/sample.duckdb"
            )
            .to_string()
        });
        let dd = DuckDBConnector::connect(&path, "", "", "").unwrap();
        let batches = dd.execute("SELECT 1 AS one").await.unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].num_rows(), 1);
    }
}

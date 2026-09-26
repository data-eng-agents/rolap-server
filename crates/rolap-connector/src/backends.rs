//! Backend connectors (Phase 1 Step 1.6: scaffolding).
//!
//! Each backend gets a config-holding struct with real [`Capabilities`]
//! and a [`DatabaseConnector`] impl whose query path returns
//! [`Error::NotImplemented`] until its phase lands (ClickHouse: Phase 3,
//! Doris: Phase 4, StarRocks: post-v1, DuckDB: CI-only — see
//! `docs/ARCHITECTURE.md` §3.6). Capability values below are the starting
//! point `rolap-sql` will consult; correcting one is a compiler-behavior
//! change and needs its test updated alongside.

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
    ($name:ident, $doc:expr, $caps:expr) => {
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
        }

        #[async_trait]
        impl DatabaseConnector for $name {
            async fn execute(
                &self,
                _sql: &str,
            ) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
                Err(Error::NotImplemented(stringify!($name)))
            }

            fn capabilities(&self) -> Capabilities {
                $caps
            }

            async fn cancel(&self, _query_id: &str) -> Result<(), Error> {
                Err(Error::NotImplemented(stringify!($name)))
            }
        }
    };
}

backend!(
    ClickHouseConnector,
    "ClickHouse (v1 production target). ADBC-first, native fallback.",
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: true,
        approx_aggregations: true,
    }
);

backend!(
    DorisConnector,
    "Apache Doris (Phase 4). Flight SQL/ADBC with mandatory MySQL-protocol fallback.",
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: false,
        approx_aggregations: true,
    }
);

backend!(
    StarRocksConnector,
    "StarRocks (post-v1). Flight SQL/ADBC with MySQL-protocol fallback.",
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: true,
        approx_aggregations: true,
    }
);

backend!(
    DuckDBConnector,
    "DuckDB (CI/test-only second backend — ADR-0002, never a product target). Embedded/ADBC, no server process.",
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: false,
        approx_aggregations: true,
    }
);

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
    fn query_path_is_stubbed_until_backend_phase() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ch = ClickHouseConnector::connect("h:9000", "u", "p", "db").unwrap();
            assert!(matches!(
                ch.execute("SELECT 1").await,
                Err(Error::NotImplemented(_))
            ));
        });
    }
}

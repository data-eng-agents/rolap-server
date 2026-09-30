# OlapAssist Documentation Index

Welcome to the OlapAssist documentation. This index provides a quick navigation to all documentation resources.

## Getting Started

- [Quick Start](#quick-start)
- [Development Setup](#development-setup)
- [Running Tests](#running-tests)

## Architecture & Design

- [Architecture Overview](ARCHITECTURE.md) — System topology, component design, data flow
- [Specification](SPEC.md) — v1 scope, features, and explicit non-goals
- [Roadmap](ROADMAP.md) — Milestones and delivery timeline

## Component Reference

| Crate | Description | Documentation |
|-------|-------------|---------------|
| `rolap-xmla` | XMLA/SOAP endpoint, Discover/Execute, MDDataSet | [API Docs](../target/doc/rolap_xmla/) |
| `rolap-mdx` | MDX lexer/parser (logos + chumsky) | [API Docs](../target/doc/rolap_mdx/) |
| `rolap-ir` | OLAP IR + Relational IR core | [API Docs](../target/doc/rolap_ir/) |
| `rolap-semantic` | Schema model (YAML loader, RBAC) | [API Docs](../target/doc/rolap_semantic/) |
| `rolap-sql` | Relational IR → ClickHouse/DuckDB SQL | [API Docs](../target/doc/rolap_sql/) |
| `rolap-connector` | DatabaseConnector trait + backends | [API Docs](../target/doc/rolap_connector/) |
| `rolap-governor` | Query governance (timeouts, caps) | [API Docs](../target/doc/rolap_governor/) |
| `rolap-audit` | Query log types + sinks | [API Docs](../target/doc/rolap_audit/) |
| `rolap-license` | Ed25519 entitlement verification | [API Docs](../target/doc/rolap_license/) |
| `rolap-cli` | CLI binary (`rolap` command) | [CLI.md](CLI.md) |
| `rolap-server` | Composition root binary | — |
| `rolap-desktop` | Tauri desktop management app | — |

## Desktop Application

- [OlapAssist Studio Guide](desktop-guide.md) — Managing servers, schemas, queries
- [Configuration](configuration.md) — `OlapAssist.yaml` reference
- [Desktop Architecture](../crates/rolap-desktop/src/) — Tauri backend modules (config, xmla, commands, ipc)

## Testing & Compatibility

- [Testing Strategy](TESTING.md) — Corpus-driven, golden-file approach
- [How to Test](crates/rolap-test-harness/How-To-Test.md) — Step-by-step test execution
- [Compatibility Corpus](crates/rolap-test-harness/PLAN.md) — eMondrian/Excel golden files

## Operations & Observability

- [Observability](OBSERVABILITY.md) — Logging, metrics, tracing
- [CLI Reference](CLI.md) — Command reference for `olapassist` binary
- [Licensing](LICENSING.md) — Community vs. Enterprise tiers

## Architecture Decisions

| ADR | Title | Status |
|-----|-------|--------|
| [ADR-0001](adr/0001-security-predicate-injection.md) | Security predicates in OLAP IR | Accepted |
| [ADR-0002](adr/0002-duckdb-ci-only.md) | DuckDB is CI/test-only | Accepted |
| [ADR-0003](adr/0003-control-plane-db.md) | Turso for control plane | Accepted |
| [ADR-0004](adr/0004-query-cache-layer.md) | Query cache layer design | Accepted |
| [ADR-0005](adr/0005-test-cluster-consolidation.md) | Test cluster consolidation | Accepted |
| [ADR-0006](adr/0006-tauri-desktop-app.md) | Tauri desktop app | Accepted |
| [ADR-0007](adr/0007-desktop-queries-over-public-xmla.md) | Desktop queries over public XMLA | Accepted |
| [ADR-0008](adr/0008-vue3-component-stack.md) | Vue 3 component stack | Accepted |
| [ADR-0009](adr/0009-mddataset-parsing-in-rust-backend.md) | MDDataSet parsing in Rust backend | Accepted |
| [ADR-0010](adr/0010-clickhouse-endpoint-127001.md) | ClickHouse endpoint `127.0.0.1` | Accepted |

## Contributing

- [Contributing Guide](CONTRIBUTING.md)
- [Agent Rules](AGENTS.md) — Rules for AI agents and contributors
- [Code of Conduct](CODE_OF_CONDUCT.md)

## License

Apache 2.0 — see [LICENSE](../LICENSE) for details.
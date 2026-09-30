# ADR-0010: Use `127.0.0.1`, never `localhost`, for ClickHouse native endpoints

**Status:** Accepted
**Date:** 2026-09-29

## Context

On Windows, `localhost` resolves to `::1` (IPv6) first. The
`clickhouse-arrow` native-protocol client fails against that resolution —
surfacing as `Could not resolve destination` or `os error 10060`
(connection timeout) — even though ClickHouse is healthy and its HTTP
port (8123) answers fine. The failure is silent at config time
(`ClickHouseConnector::connect` only validates the string; the dial
happens per query in `clickhouse.rs::build_client`), so a bad endpoint
looks configured until the first query fails. The test harness already
worked around this by rewriting `localhost` to `127.0.0.1`
(`crates/rolap-test-harness/tests/common/mod.rs`,
`test-workspace/tests/common/mod.rs`); the server default
(`ROLAP_CLICKHOUSE_ENDPOINT=localhost:9000`) still carries the trap.

## Decision

Every ClickHouse **native-protocol** endpoint in config, env vars, docs,
and sample files uses the literal `127.0.0.1` (e.g.
`ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000`), never `localhost`. HTTP
URLs (8123, curl, browser) are unaffected — only the native driver path.

## Consequences

- **Queries work on Windows out of the box**: no per-machine hosts-file
  or IPv6 fiddling for developers or desktop-app users.
- **Cost**: configs are slightly less readable, and anyone copy-pasting a
  `localhost:9000` endpoint from ClickHouse docs into
  `ROLAP_CLICKHOUSE_ENDPOINT` re-introduces the failure. The server
  should eventually normalize this itself (rewrite or warn on
  `localhost` at startup) rather than relying on convention.
- **Revisit if**: `clickhouse-arrow` fixes IPv6/hostname resolution, or
  the connector gains a startup dial check that fails fast with a clear
  message instead of failing on first query.

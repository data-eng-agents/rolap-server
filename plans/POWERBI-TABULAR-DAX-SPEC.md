# Power BI Dual-Track (Flight SQL DirectQuery & XMLA Tabular/DAX) — Spec

**Version:** 1.0 (2026-12-01)
**Applies to:** `rolap-flight`, `rolap-dax`, `rolap-xmla`, `rolap-server`, `rolap-ir`, `packaging/powerbi/`
**Normative companion:** [`POWERBI-TABULAR-DAX-PLAN.md`](POWERBI-TABULAR-DAX-PLAN.md)
**ADR:** [`docs/adr/0018-power-bi-tabular-and-flight-sql.md`](../docs/adr/0018-power-bi-tabular-and-flight-sql.md)

---

## 1. Track 1 — Arrow Flight SQL & Power BI DirectQuery

1. `rolap-flight` serves Arrow Flight SQL over TLS with Basic and OIDC/JWT auth, returning catalog/cube metadata and streaming Arrow `RecordBatch` query results.
2. Generating a `.pbids` or connecting via the Power BI `.mez` connector opens a live DirectQuery model in Power BI Desktop across ClickHouse, Doris, StarRocks, and DuckDB Lakehouse cubes.
3. Queries arriving via Flight SQL apply the same `rolap-ir` security predicates and emit `query_log` audit entries identically to XMLA queries.

## 2. Enterprise OIDC / Dynamic RLS

1. Bearer JWTs are validated against configured JWKS endpoints; expired or tampered tokens reject with HTTP `401` / gRPC `UNAUTHENTICATED`.
2. Role claims extracted from tokens dynamically bind to cube RLS rules and never cross-contaminate `rolap-cache` L1–L3 entries across distinct security roles.

## 3. Track 2 — XMLA Level 3 Tabular & `rolap-dax`

1. Connecting Power BI Desktop via Analysis Services Live Connection discovers Tabular models (`TMSCHEMA_*` / CSDL) cleanly without unhandled rowset faults.
2. Captured corpus DAX statements (`SUMMARIZECOLUMNS`, `TOPN`, `FILTER`, `CALCULATETABLE`, `TREATAS`) lower into `rolap-ir`, execute on Path A or Path B, and pass golden comparison tests.

## 4. Verification Gates

```powershell
scripts/cargo.ps1 test -p rolap-flight
scripts/cargo.ps1 test -p rolap-dax
scripts/cargo.ps1 test -p rolap-xmla --lib
scripts/cargo.ps1 test -p rolap-server --lib
```

## 5. Explicit Non-Goals

1. XMLA Write / TMSL cube processing / VertiPaq in-memory import engine (ROLAP remains zero-duplication live query execution).
2. Supporting every niche Excel-style DAX financial/statistical function outside the captured Power BI visual query corpus.

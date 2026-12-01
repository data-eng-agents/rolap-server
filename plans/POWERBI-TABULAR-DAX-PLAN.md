# Power BI Dual-Track (Flight SQL DirectQuery & XMLA Tabular/DAX) — Plan

**Status:** planned (P3)
**ADR:** [`docs/adr/0018-power-bi-tabular-and-flight-sql.md`](../docs/adr/0018-power-bi-tabular-and-flight-sql.md)
**Scope:** `crates/rolap-flight` (new), `crates/rolap-dax` (new), `crates/rolap-xmla` (Tabular Level 3 extensions), `crates/rolap-server` (OIDC/JWT auth + Flight listener), `packaging/powerbi/`.
**Companions:** [`POWERBI-TABULAR-DAX-SPEC.md`](POWERBI-TABULAR-DAX-SPEC.md).

---

## 1. Problem

Power BI Desktop and Power BI Service have two distinct connectivity expectations that Level 2 Multidimensional XMLA (built for Excel) cannot satisfy:
1. High-throughput tabular DirectQuery (columnar Arrow streams without XML serialization overhead).
2. Analysis Services Live Connection / Tabular Object Model (`TMSCHEMA_*` DMVs, CSDL `$metadata`, `ms-binxml` transport, and DAX `EVALUATE`/`SUMMARIZECOLUMNS`/`CALCULATETABLE` queries).
3. Enterprise Power BI Service deployments also require OIDC/JWT bearer authentication forwarding user/role claims dynamically into `rolap-ir` RLS rules rather than static Basic Auth credentials.

## 2. Principle

> Deliver fast Power BI DirectQuery first via Arrow Flight SQL (**Track 1**), then full Live Connection Tabular/DAX compatibility (**Track 2**) — both sharing the exact same `rolap-semantic` + `rolap-ir` security boundary.

## 3. Phases

### P3.1 — Track 1: Semantic Arrow Flight SQL + Power BI DirectQuery Connector
- Create `crates/rolap-flight` implementing `arrow-flight` FlightSqlService (`GetCatalogs`, `GetDbSchemas`, `GetTables`, `GetSqlInfo`, `CommandStatementQuery`, `DoGet`).
- Expose cube logical star tables/columns over Flight SQL so Power BI DirectQuery / BI SQL tools read live Arrow `RecordBatch` streams directly through `rolap-ir` (preserving RLS and Path A/B routing).
- Ship Power Query `.mez` custom connector + Studio `.pbids` generator for one-click Power BI Desktop onboarding.

### P3.2 — Enterprise Auth (OIDC/JWT) & Dynamic RLS Claim Binding
- Extend auth layer (`rolap-server` + `rolap-flight`) with OIDC/JWKS bearer token validation (`Microsoft Entra ID`, `Keycloak`, `Okta`) alongside Basic Auth.
- Map validated token claims (`sub`, `groups`, custom claims) into `SecurityContext` passed into `rolap-ir` RLS predicates and recorded in `CentralAuditManager` (`query_log.user_id`).

### P3.3 — Track 2: XMLA Level 3 Tabular (`TMSCHEMA_*`, `ms-binxml`) & `rolap-dax`
- Extend `rolap-xmla` with Tabular discovery (`DISCOVER_XML_METADATA` / CSDL `$metadata`, `TMSCHEMA_MODELS`, `TMSCHEMA_TABLES`, `TMSCHEMA_COLUMNS`, `TMSCHEMA_MEASURES`, `TMSCHEMA_RELATIONSHIPS`).
- Implement `ms-binxml` codec support alongside text XMLA negotiation.
- Create `crates/rolap-dax` (`logos` + `chumsky`) covering Power BI Desktop's real-world DAX DirectQuery/Live trace subset (`DEFINE VAR`, `EVALUATE`, `SUMMARIZECOLUMNS`, `TOPN`, `FILTER`, `CALCULATETABLE`, `TREATAS`, basic time-intelligence) lowering cleanly into `rolap-ir`.

## 4. Risks and mitigations

| Risk | Mitigation |
|---|---|
| `ms-binxml` and `TMSCHEMA_*` wire quirks require live Power BI traces | Capture real Power BI Desktop → SSAS/PBI Premium XMLA traces into `test-workspace/tests/dax/` corpus before implementing |
| Power BI `.mez` signing requirements on Windows | Document dev-mode custom connector setup + provide Flight SQL ODBC/ADBC bridge option |
| RLS bypass between Flight SQL and XMLA paths | Shared `SemanticContext` + `rolap-ir` predicate gate verified by cross-protocol security tests |

## 5. Rollback

Keep Flight SQL (`:8815`) and Tabular discovery behind explicit config flags (`[flight].enabled`, `[xmla].tabular_enabled`) so Excel Level 2 XMLA continues unaffected.

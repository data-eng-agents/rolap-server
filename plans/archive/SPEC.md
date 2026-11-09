# SPEC.md — What "done" means for Phase 3 (ClickHouse execution, the MVP)

> **Archived 2026-11-09.** Remaining acceptance work lives in
> [`Task-List.md`](../../Task-List.md). This file is kept for the acceptance
> criteria and the historical status table; §3.1 has not been re-verified since
> 2026-10-23.

Scope: Phase 3 of `docs/ROADMAP.md` — the full query path from MDX to a
live Excel PivotTable over ClickHouse, plus DuckDB as second compiler
target. It does **not** redefine v1 — see [`docs/SPEC.md`](../../docs/SPEC.md)
for the product scope. Companion plan: [`PLAN.md`](PLAN.md).

## 1. Functional requirements

### 1.1 Relational IR + lowering (`rolap-ir`)

1. `RelNode` replaces the `String` placeholders with real expression
   types: `Scan`, `Join { left, right, keys }`, `Filter { predicate }`,
   `Aggregate { group_by, measures }`, `Project`, `Sort`, `Limit`, plus
   `Expr` (column refs, literals, binary ops, aggregate calls).
2. `lower(olap, model)` maps every OLAP IR node: `CubeScan` → fact `Scan`;
   `MemberSet` → dimension joins on `join` metadata + member-equality
   filters on level columns + per-axis grouping; `TopK`/`Order` →
   `Sort` + `Limit`; `CalculatedMember` → expressions over lowered
   measures only; security `Filter` → outermost `Filter` (ADR-0001
   preserved through lowering — a calculated member can never observe
   rows the predicate removed).
3. Lowering is backend-agnostic: no ClickHouse/DuckDB/Doris names in
   `rolap-ir`.

### 1.2 SQL compiler (`rolap-sql`)

4. `compile(rel, backend, caps) -> String` for `backend` in
   `{"clickhouse", "duckdb"}`. Unknown backends are an error (Doris
   arrives in Phase 4, not as a surprise string).
5. ClickHouse dialect: quoted identifiers, `uniqExact` iff
   `caps.exact_distinct_count` else `uniq`, `LIMIT`/`ORDER BY` placement,
   JOIN syntax, Decimal/Date literals.
6. DuckDB dialect: same `RelNode` in, standard-SQL equivalents out
   (`count(DISTINCT ...)`, double-quoted idents). Divergence lives in
   dialect rules, never in IR forks.
7. `EXPLAIN` shape (compiled SQL + backend + capabilities consulted),
   consumed by `rolap explain`.

### 1.3 Connectors (`rolap-connector`)

8. `ClickHouseConnector::execute` runs SQL over native protocol and
   returns Arrow `RecordBatch`es; `cancel` aborts in-flight queries.
9. `DuckDBConnector::execute` runs SQL via ADBC (`duckdb_adbc_init`
   entrypoint, serialized access like the harness).
10. Doris/StarRocks remain `NotImplemented`.

### 1.4 Cellset + MDDataSet (`rolap-xmla`)

11. Cellset materializer: Arrow batches + resolved axes → axis tuples ×
    cell ordinals; `NON EMPTY` omits empty cells exactly as eMondrian
    emits (ordinal bugs are Excel-compat killers — golden-tested).
12. MDDataSet encoder: strict XML shape (axes, slicer, `FmtValue`/`Value`
    typing) matching eMondrian byte-shape where Excel is picky.
13. `Discover` (`MDSCHEMA_CUBES`/`MEASURES`/`DIMENSIONS`/`HIERARCHIES`/
    `LEVELS`/`MEMBERS`) served from `SemanticModel`.
14. `Execute` runs the full pipeline; errors map to XMLA SOAP faults
    (`Unauthorized` → Excel credential-prompt shape).
15. `POST /xmla` axum route; stateless (no server-side sessions — the
    eMondrian session race in `test-workspace` is the cautionary tale).
    The Microsoft session extension MSOLAP opens with is answered
    (`<SessionToken>`, `<Session SessionId=…>`) but not stored: ids are minted
    or echoed per request, so the statelessness guarantee holds.

### 1.5 Server, CLI, governance, cache

16. `POST /xmla` end-to-end: `parse → resolve(role) → lower → compile →
    execute → cellset → MDDataSet`, sharing one `pipeline::run_mdx`
    function with the CLI and tests.
17. `rolap explain <mdx>`: prints compiled SQL without executing
    (`docs/SPEC.md` §2.12). `rolap query <mdx>`: runs, prints cell table.
18. Governance minimum (v1 per ARCHITECTURE risk table): max execution
    time, max crossjoin cardinality (checked at lowering/materialization),
    cancellation plumbed through `execute`/`cancel`. Resource pools → Phase 5.
19. Cache: L0 process-local schema cache. L1 members only if free;
    otherwise Phase 5 (record the call in code, not silence).

### 1.6 Compatibility proof

20. `compat_*` tests un-ignored case by case (`How-To-Test.md` §4); each
    asserts normalized MDDataSet equality vs eMondrian goldens.
21. All 16 seed queries compile + execute against DuckDB (structural
    assertions where fixtures differ — `docs/TESTING.md` §3).
22. A human-built Excel PivotTable against `rolap-server` shows correct,
    ClickHouse-verified numbers (recorded values in the merge commit).

## 2. Non-functional requirements

- **Test-first** per `AGENTS.md`: compiler rule per test; ordinal/layout
  decision per golden; un-ignore per passing case. No bulk changes.
- **Fail-safe security**: unresolved role → deny; unprovable predicate →
  deny; governor trip → error, never silent truncation.
- **No backend leakage upward**: dialect differences live in `rolap-sql`
  rules + `Capabilities`, never in IR or the cellset layer.
- **Observability minimum**: every query logs MDX in → SQL out → timing
  at `info` via `tracing` (the `rolap diagnose` surface grows in Phase 5).
- **Snapshot discipline**: golden mismatches fail CI; `cargo insta review`
  stays local/manual (`docs/TESTING.md` §5).

## 3. Acceptance criteria for "Phase 3 is done"

All of the following, together:

1. Every exit criterion in `PLAN.md` (Steps 3.0–3.7) is met.
2. `cargo test -p rolap-sql`, `-p rolap-xmla` (incl. MDDataSet goldens),
   `-p rolap-connector`, `-p rolap-governor` (cap tests) green; fmt +
   clippy clean (turso-gated crates via CI).
3. The TESTING.md acceptance test passes: corpus MDX → … → MDDataSet
   matches eMondrian post-normalization — unmodified test, both backends.
4. `rolap explain` prints the actual SQL for a seed query; `rolap query`
   returns its cells.
5. Row-level security enforced for a non-admin role end-to-end
   (`docs/SPEC.md` §7 item 4): RegionalManager's PivotTable omits
   other-region rows while the query succeeds.
6. Governor caps demonstrably trip on an adversarial crossjoin (test).
7. No Phase-4+ code (Doris, DAX/Tabular, HA/SSO, UI) beyond existing stubs.

### 3.1 Acceptance status (2026-10-23)

Status is re-verified against the branch `phase3-excel-clickhouse-closeout`;
where a criterion has unmet parts they are listed, with the owning task from
[`PLAN.md`](PLAN.md).

| # | Criterion | Status |
|---|---|---|
| 1 | Every `PLAN.md` exit criterion met | **No** — T2–T7 open |
| 2 | Unit suites + fmt/clippy clean | **Partial** — `rolap-xmla` 67, `rolap-server` 58 green; fmt was dirty at plan time (T1) |
| 3 | Corpus acceptance test, both backends | **No** — 1 `compat_*` un-ignored; DuckDB compile-only (T4, T5) |
| 4 | `rolap explain` / `rolap query` work | **Yes** |
| 5 | RLS end-to-end for a non-admin role | **No** — proven at IR/compile level only (T3) |
| 6 | Governor caps demonstrably trip | **No** — crate exists, unused by the request path (T2) |
| 7 | No Phase-4+ code | **Yes** |

The Excel PivotTable (item 22 / §1.6) is **not met**: the MSOLAP provider on
the development machine fails COM activation (`0xC1030001`,
`docs/EXCEL-PROVIDER-0xC1030001.md`). The server side of the conversation is
implemented; T6/T7 in `PLAN.md` are the path from "implemented" to "seen
working".

## 4. Explicit non-goals

Same list as `PLAN.md`'s "Explicitly not in this phase" — plus: no
`tests/compat_corpus/` mitmproxy program beyond Step 3.7's Excel session,
no query-result (L3) caching, no multi-tenant anything.

# Testing Strategy

The central idea: **the acceptance bar for compatibility is "does the real
Excel client stack behave correctly," not "does our XML validate against the
XMLA schema."** Everything below exists in service of that.

The suite lives in `crates/rolap-test-harness/` — a workspace member so its
dependency versions (arrow, quick-xml, thiserror, etc.) stay pinned to the
same versions as the rest of the workspace, rather than drifting as a
separately-versioned external harness would.

## 1. Local compatibility environment

**Start here if you're actually setting this environment up:**
`crates/rolap-test-harness/PLAN.md` (build order), `SPEC.md` (what "done"
means), and `How-To-Test.md` (hands-on commands) are the operational
companions to this section.

> **Live layout note (ADR-0005):** the paths below describe the target
> layout. The actually-running implementation today is `test-workspace/`
> (see `test-workspace/README.md`): same services, same fixtures, ports
> 8080/3306/8123/9000. The workspace member (`crates/rolap-test-harness`)
> runs against it via env overrides. Root `docker/`, `sample-data/`,
> `emondrian-config/` stay frozen until a later ADR consolidates them.

`docker/docker-compose.test.yml` is the **single** source of truth for every
container the test harness uses. It brings up:

- **eMondrian + FoodMart** (MySQL-backed) — the known-good reference
  implementation we diff against.
- **ClickHouse**, seeded with an equivalent FoodMart-derived schema, as our
  v1 production target backend.
- **A DuckDB loader** that materializes a `sample.duckdb` file (DuckDB has
  no server process — the file is opened directly via ADBC from the test
  process). This is a **CI/test-only second backend**, used to prove the
  `DatabaseConnector`/SQL-compiler abstraction actually varies by backend,
  cheaply, before Doris's heavier FE/BE cluster is worth standing up in CI.
  It is not a supported deployment target (see `docs/ARCHITECTURE.md §3.6`).
- (Phase 4) **Apache Doris**, same schema, once the Doris connector lands.

Provision ClickHouse (and every other container) through this compose file
only. An earlier draft of this harness also spun up a second, independent
ClickHouse via `testcontainers-modules` inside the Rust test process — don't
do that: two independently-provisioned ClickHouse instances can collide on
host ports, and a relative-path volume mount inside the test binary is
fragile because it depends on the working directory `cargo test` happens to
run from. One environment, one way to start it.

Running the real reference server side-by-side with our target lets us
capture *what a correct XMLA response looks like* and, once `rolap-server`
exists, diff *what our server actually returns* for the same MDX query.
**Capturing the eMondrian golden and diffing our server against it are two
different steps — see §4 — and a harness that only does the former isn't
testing rolap yet, only the reference implementation.**

## 2. The compatibility corpus

The live corpus is `test-workspace/tests/mdx/`: 20 named `.mdx` seeds in seven
groups (`01-basic` … `07-drilldown`), each a statement a real XMLA client would
send — including the pivot-cache refresh statements Excel actually issues
(`02-dimensions/crossjoin-measures.mdx`, `03-filters/where-measure.mdx`,
`04-functions/hierarchize-addcalculatedmembers.mdx`), with their
`DIMENSION PROPERTIES` and `CELL PROPERTIES` clauses. This corpus is what
defines the v1 MDX grammar scope: a grammar change that no seed needs is not
evidence that it is wanted.

`crates/rolap-test-harness/tests/xmla_compat.rs` turns each seed into cases:

- `capture_seed!` runs the seed against **eMondrian only** and pins the answer
  as an `insta` golden (`snapshots/xmla_compat__emondrian_<seed>.snap`).
  These are the oracle's record: they run even when no `rolap-server` is up.
- `compat_seed!` runs the **same file** against both servers, normalizes both
  MDDataSets, and asserts parity. A seed that cannot pass yet moves to
  `compat_seed_pending!` **with the reason it failed**, so
  `cargo test -- --ignored` is a to-do list rather than a junk drawer.

Both read the seed **file**, not an inline copy of the statement. An inline
copy drifts silently — the test keeps passing while the shipped example it
claims to cover no longer matches — and a drifted corpus proves nothing.

Three kinds of coverage together say something useful about every seed:

| Coverage | What it proves |
|---|---|
| `capture_seed!` | eMondrian answers this seed, and here is its exact answer |
| `compat_seed!` / `compat_seed_pending!` | our server matches the oracle (or the named reason it cannot) |
| `duckdb_corpus_all_seeds_compile` | every seed at least reaches SQL on the second backend (ADR-0002: CI/test-only) |

The parity half was promoted in bulk on 2026-11-13 and then verified live
against the Compose stack; each case that could not match the oracle went back
to `compat_seed_pending!` with the reason that run produced.

## 3. Test harness

- **`docker compose -f docker/docker-compose.test.yml`** manages
  ClickHouse/DuckDB-loader/eMondrian for integration tests — one
  environment, started one way (see §1). Doris joins this file in Phase 4.
- **Golden-file testing** (`insta`) for XMLA response snapshots: run a
  corpus request against eMondrian (today) and against our server (once it
  exists), normalize (timestamps, session IDs, whitespace), and diff.
- **Response normalization** is a first-class concern: raw XML diffing is
  too brittle (ordering, whitespace, non-deterministic IDs). Prefer `insta`'s
  built-in `redactions` over hand-rolled `String::find`/`replace_range`
  loops — the latter breaks silently on repeated or nested tags and doesn't
  scale past a couple of fields; a redaction filter list is easier to audit
  and extend as the corpus grows.
- **Direct SQL tests**: for a given MDX input, assert on the *compiled SQL*
  independent of the XMLA layer — faster feedback for the semantic
  layer/SQL compiler than a full round trip. These should assert on SQL
  **produced by `rolap-sql`**, not hand-written reference SQL strings —
  hand-written SQL proves the backend can run a query shaped like the one
  we'd generate, not that our compiler generates it. Keep a small number of
  hand-written "does this backend even support this function" smoke tests
  (see §3.1), but don't let those stand in for compiler tests once
  `rolap-sql` exists.
- **Cross-backend comparisons only mean something over identical data.** A
  test that runs different synthetic data through ClickHouse and DuckDB and
  asserts they both return two columns confirms shape parity, not numeric
  correctness — it can pass even if the aggregation logic is wrong on one
  side. If cross-backend value equality matters, generate the DuckDB fixture
  from the same FoodMart data (or a shared generator) the ClickHouse fixture
  uses, not an independent synthetic dataset.

### 3.1 What each backend's tests are actually for

| Test file | Asserts against | Purpose |
|---|---|---|
| `xmla_compat.rs` | eMondrian today; **our server's `/xmla` once it exists** | The compatibility acceptance bar — see §4 |
| `sql_compiler.rs` | `rolap-sql`'s compiled SQL output (string/AST assertions) | SQL compiler correctness, backend-independent |
| `clickhouse_smoke.rs` | Raw ClickHouse connectivity + FoodMart fixture load | "Is the environment healthy," not compiler correctness |
| `duckdb_smoke.rs` | Raw DuckDB connectivity + fixture load | Same, for the CI-only second backend |

## 4. Test levels

| Level | What it covers | Tooling |
|---|---|---|
| Unit | MDX parser, OLAP IR construction, SQL compiler per-dialect rules | `cargo test` |
| Integration | Connector ↔ real ClickHouse/Doris via Testcontainers | `cargo test --features integration` |
| Compatibility (E2E) | Corpus request → our XMLA response, golden-file diffed | `insta`, Testcontainers |
| Performance | High-cardinality crossjoins, concurrent query load | `criterion` / load-test scripts |

## Phase 3 acceptance test

This is the MVP gate (see `docs/ROADMAP.md#phase-3`): a corpus-derived test
that runs a real Excel-generated MDX query end-to-end —

```
MDX in → OLAP IR → Relational IR → ClickHouse SQL → Arrow → Cellset → MDDataSet
```

— and asserts the MDDataSet matches (post-normalization) what eMondrian
returned for the equivalent FoodMart-on-MySQL query. Passing this test is
the definition of "the MVP works," not a subjective demo.

### Baseline

The `crates/rolap-test-harness/tests/xmla_compat.rs` suite runs every seed in
`SEED_PATHS` against eMondrian and `rolap-server`, normalizes both, and asserts
parity of the MDDataSet. Live baseline (2026-11-13, against the Compose stack):
**43 passed, 0 failed, 4 ignored**.

Each ignored case states its reason, so `cargo test -- --ignored` is a to-do
list rather than a junk drawer:

| Case | Why it is parked |
|---|---|
| `compat_topcount_products` | eMondrian's own answer is corrupt (returns 10 tuples for 5 product names; see `docs/PHASE3-T4-MDXDATASET-PARITY.md` §"The one case that must stay parked") |
| `compat_ratio` | a calculated member built from another calculated member: `rolap-ir` resolves one level deep |
| `compat_where_country_usa` | the slicer's fact-side filter drops a member's row, so its *tuple* disappears (eMondrian enumerates it with an empty cell) |
| `compat_order` | the oracle does not order by the measure it was given (its tail runs 34.95, 49.9, 34.9, 38.97 for a `DESC` on Store Sales) |

Two engine-specific rendering differences are absorbed by `normalize_cell_values`
in `tests/common/mod.rs`, which canonicalizes numeric payloads in both
`<Value>` and `<FmtValue>` (e.g. ClickHouse `16.00` vs eMondrian `16` for the
same `Decimal(12,2)` cell) so they compare equal.

What moved from failing to green on 2026-11-13, all found by this suite:

| Bug | Fix |
|---|---|
| every cell carried one measure's `FormatString` | per-measure formats in the schema (Unit Sales `#,###`, Store Sales/Store Cost `#,###.00`), matching eMondrian's `MDSCHEMA_MEASURES` |
| a query naming no measure answered with the wrong one | `Cube::default_measure` (Mondrian's `defaultMeasure`), set to `Unit Sales` in the example cube |
| `DrilldownLevel(set, level)` turned parents into children | only members **at** the named level drill; the rest are returned unchanged (the oracle's rule) |
| a mixed-level union put the parent row first | axis tuple order follows the per-hierarchy branch order (`row_sort_key`), last hierarchy fastest |
| a crossjoin of two drilled hierarchies grouped by branch instead of nesting | same key: for each member of the first hierarchy, every member of the second |
| the shipped MDX examples named a cube that no longer exists | `scripts/test-examples.ps1` and `Query.vue` now say `[Sales]`, matching the loaded schema |

## 5. CI

GitHub Actions (`.github/workflows/ci.yml`) runs `cargo test --workspace
--exclude rolap-test-harness` on every push: the unit suites, without the
live-stack tests.

The compatibility suite is **not** in CI yet — deliberately, and the workflow
says so in a comment where the job would go. It needs the Compose stack
(eMondrian + FoodMart MySQL + ClickHouse) *and* a running `rolap-server`, and
pointing a CI job at it before that is reproducible would turn a healthy tree
red for an infrastructure reason. Until then it runs locally:

```powershell
scripts/rolap-start.ps1 -SkipInfra -SkipServerBuild -NoClient   # the stack + server
scripts/test-harness.ps1                                        # every harness target
```

Because those tests compare against a *live* oracle, goldens are produced with
`cargo insta accept` and reviewed in the diff — a mismatch is a finding, never
something a CI step silently re-baselines. That rule is also why the seeded
goldens in `crates/rolap-test-harness/tests/snapshots/` are reviewed before
they are committed.

**Pin the DuckDB ADBC driver deliberately.** Don't `curl | sh` an installer
from a third-party URL in CI — pin an exact driver version/checksum (or
vendor the driver binary) so a compromised or moved install script can't
land in the pipeline unnoticed.

## 6. What we deliberately do *not* test against

Power BI's client stack (Tabular/DAX-oriented) is out of scope for v1
testing entirely — see `docs/ARCHITECTURE.md#4-compatibility-strategy`. Don't
add Power BI corpus cases until Phase 6 is actually scheduled.

Doris is deliberately **not** in the Phase 3 test matrix — it joins in
Phase 4, once the connector exists — but `crates/rolap-test-harness` reserves
an empty `doris_smoke.rs` (marked `#[ignore]`) from the start, so Phase 4
starts by un-ignoring a test that already knows the shape of the harness,
not by inventing the harness pattern from scratch under deadline.

## 7. Why eMondrian feels slow, and what to do about it

eMondrian is a Tomcat/JVM app fronting a MySQL JDBC connection — real
cold-start latency (JVM warm-up, first-query metadata load) is expected,
especially the first request after container start. Three things make it
*worse* than it needs to be, and are worth fixing before assuming eMondrian
itself is the bottleneck:

1. **Don't re-verify reachability per test.** The harness's
   `TestEnvironment::start()` used to make a fresh HTTP round trip to
   eMondrian on every single `#[tokio::test]` function — with dozens of
   tests, that's dozens of redundant network calls before any actual work
   happens. `common/mod.rs` now does this check once per test **binary**
   (via `tokio::sync::OnceCell`), not once per test function.
2. **Don't rebuild the eMondrian image every run.** `docker compose build`
   only needs to re-run when `docker/emondrian/Dockerfile` or its WAR
   changes — in CI, cache the Docker layer (`docker/build-push-action`'s
   cache, or `actions/cache` keyed on the Dockerfile hash) rather than
   rebuilding from scratch on every job.
3. **Keep the container warm across a local test session.** Running
   `docker compose ... up -d` once and leaving it running while iterating
   with `cargo test -p rolap-test-harness` repeatedly avoids paying JVM
   cold-start on every invocation — only `down` it when you're done for the
   session, not between test runs.

If eMondrian is still slow after those three, it's likely a genuinely large
MDX query (e.g. an unbounded crossjoin) — which is a useful signal in its
own right, since it's exactly the kind of query `rolap-governor`'s
cardinality caps exist to catch on the rolap side (`docs/ARCHITECTURE.md
§3.8`).

## 8. MDX corpus layout

```
crates/rolap-test-harness/mdx/
├── 01-basic/            select-measure-on-columns.mdx, two-measures.mdx
├── 02-dimensions/       crossjoin-year-product.mdx, product-members.mdx
├── 03-filters/          where-country-usa.mdx
├── 04-functions/        nonempty.mdx, topcount.mdx, order.mdx
├── 05-calculated-members/ simple-arithmetic.mdx
├── 06-subtotals/        subtotal-by-year.mdx
└── 07-drilldown/        drilldown-year-quarter.mdx
```

**This seed corpus is hand-authored, not captured.** It's useful to get the
harness running end-to-end, but per §Phase 0 in `docs/ROADMAP.md` it is not
a substitute for the real mitmproxy-captured Excel↔eMondrian corpus — label
hand-authored cases clearly (e.g. a `# seed` comment at the top of each
`.mdx` file) so nobody mistakes coverage-by-construction for
coverage-by-observed-client-behavior when Phase 0 delivers the real corpus.

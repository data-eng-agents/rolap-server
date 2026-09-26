# PLAN.md — Building the eMondrian-backed test suite (Step 0)

This is the actionable build plan for `crates/rolap-test-harness`'s Step 0:
get a real eMondrian reference environment running under Docker, confirm it
behaves, and get the harness executing real MDX against it — **before**
`rolap-server` exists to compare against. It's the concrete, task-level
version of `docs/ROADMAP.md`'s Phase 0; that doc says *why* this order
matters, this one says *what to actually do, in what order, and how you'll
know each step is done*.

See also: `SPEC.md` (what "done" means for this environment) and
`How-To-Test.md` (the operational guide once it's running).

## Current state (honest inventory)

As of this plan, the harness *scaffold* exists but two pieces it depends on
are still placeholders, not working fixtures:

| Piece | Status |
|---|---|
| `docker/docker-compose.test.yml` | Written, wires eMondrian + MySQL + ClickHouse + DuckDB-loader together | 
| `docker/emondrian/Dockerfile` | Skeleton only — doesn't actually fetch/deploy the eMondrian WAR yet |
| `emondrian-config/FoodMart.xml` | **Placeholder** — empty `<Schema>`, no cubes defined |
| `emondrian-config/datasources.xml`, `mondrian.properties` | Best-guess starting points, unverified against a running eMondrian |
| `sample-data/foodmart/mysql/*.sql` | **Missing** — directory has a README TODO, no actual schema/data SQL |
| `crates/rolap-test-harness/tests/*.rs` | Written, but every test will fail until the two rows above are filled in |
| `crates/rolap-test-harness/mdx/**/*.mdx` | Seed corpus exists (9 hand-authored cases), explicitly labeled as seed, not captured |

**Step 0 is exactly the work of turning the first four rows from
placeholder to real**, so the last three rows start passing/being useful.

## Steps

### Step 0.1 — Source real FoodMart data
Get an actual FoodMart schema + dataset — don't hand-write one. The
standard source is the Pentaho/Mondrian project's FoodMart data loader
(MySQL DDL + data dump); Julian Hyde's `mondrian-data-foodmart-mysql`
artifact (published to Maven Central as a jar containing the SQL) is the
common way people vendor it into their own repos without depending on a
half-maintained project staying online.

- Drop the schema as `sample-data/foodmart/mysql/01-schema.sql` and the
  data as `02-data.sql` (numeric prefixes matter — see the README already
  in that directory for why).
- **Exit criterion:** `docker compose -f docker/docker-compose.test.yml up -d foodmart-db`,
  then `mysql -h 127.0.0.1 -P 3307 -u mondrian -pmondrian foodmart -e "SHOW TABLES;"`
  lists the standard FoodMart tables (`sales_fact_1997`, `product`,
  `time_by_day`, `store`, …) with non-zero row counts.

### Step 0.2 — Get eMondrian actually running
Fill in `docker/emondrian/Dockerfile`'s TODO: fetch a real eMondrian WAR
release, deploy it into Tomcat, bundle the MySQL JDBC driver.

- **Exit criterion:** `docker compose -f docker/docker-compose.test.yml up -d emondrian`
  and `curl http://localhost:8080/emondrian/xmla` returns a SOAP response
  (even a fault — a fault means it's alive and parsing SOAP, which is the
  bar for this step) rather than a connection error.

### Step 0.3 — Write the real FoodMart Mondrian schema
Replace the empty `<Schema name="FoodMart">` placeholder in
`emondrian-config/FoodMart.xml` with the actual Sales cube definition
(measures, Time/Product/Store/Customer dimensions and hierarchies) matching
the data loaded in Step 0.1. This is the schema eMondrian reads to know
what `[Sales]`, `[Measures].[Unit Sales]`, `[Time].[1997]` etc. even mean —
every MDX in the seed corpus (`crates/rolap-test-harness/mdx/`) depends on
this matching.

- **Exit criterion:** `discover_emondrian("MDSCHEMA_CUBES", &[])` (already
  written in `tests/xmla_compat.rs` as `capture_discover_cubes`) returns a
  `Sales` cube, and `capture_discover_measures` returns `Unit Sales`,
  `Store Sales`, `Store Cost`.

### Step 0.4 — Verify manually before trusting the harness
Before running the automated suite, sanity-check a couple of queries by
hand — see `How-To-Test.md §3` for the exact `curl` commands. This step
exists because a harness bug and an environment bug produce the same
symptom (a failing test), and it's much faster to tell them apart with one
manual request than by debugging through `cargo test`.

- **Exit criterion:** a hand-sent `Execute` request for
  `SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Time].[1997].Children} ON ROWS FROM [Sales]`
  returns a populated `MDDataSet`, viewed and sanity-checked by eye.

### Step 0.5 — Turn the harness on
Run `cargo test -p rolap-test-harness -- --nocapture` (only the
`capture_*` tests will run meaningfully — `compat_*` stay `#[ignore]`d,
there's no `rolap-server` yet). First run generates snapshots; review them
with `cargo insta review` and commit the accepted ones.

- **Exit criterion:** every `capture_*` test in `tests/xmla_compat.rs`
  passes and has a committed snapshot under
  `crates/rolap-test-harness/tests/snapshots/`.

### Step 0.6 — Expand the corpus from captured, not hand-authored, traffic
The 9 seed `.mdx` files were hand-authored to get the harness running
end-to-end (each is labeled `-- seed` per `docs/TESTING.md §8`). Once Step
0.5 passes, capture real Excel↔eMondrian traffic (mitmproxy, per
`docs/ROADMAP.md` Phase 0) and add curated cases alongside the seed ones,
so grammar/coverage priority in Phase 2 is driven by what Excel actually
sends, not by what looked reasonable to write by hand.

- **Exit criterion:** at least one corpus case per `mdx/0X-*/` category is
  captured (not hand-authored), with the raw capture archived (see
  `SPEC.md §4` for where).

### Step 0.7 — Wire into CI
`.github/workflows/ci.yml`'s `compatibility` job already targets this
setup; once Steps 0.1–0.5 are done, un-comment/confirm the job actually
runs green on a PR, not just locally.

- **Exit criterion:** a PR that touches `crates/rolap-test-harness/`
  triggers the `compatibility` job and it passes.

## Explicitly not in this plan

- Anything involving `rolap-server`/`rolap-xmla` actually running —
  `compat_*` tests exist and are correctly `#[ignore]`d until Phase 2/3
  land real MDX execution (`docs/ROADMAP.md`).
- Doris (`tests/doris_smoke.rs` stays a reserved stub — Phase 4).
- DuckDB SQL-compiler correctness (`tests/sql_compiler.rs` — depends on
  `rolap-sql` existing, also later).
- Power BI compatibility (out of scope until Phase 6, see
  `docs/ARCHITECTURE.md §4`).

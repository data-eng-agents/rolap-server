# SPEC.md — What "done" means for the eMondrian test environment

Scope: this spec covers `crates/rolap-test-harness` and the Docker
environment it depends on (`docker/docker-compose.test.yml`,
`docker/emondrian/`, `emondrian-config/`, `sample-data/foodmart/`). It does
**not** redefine the product's own v1 scope — see the top-level
[`docs/SPEC.md`](../../docs/SPEC.md) for that. This is the spec for the
*tool that validates* the product, scoped to Step 0 (`PLAN.md`).

## 1. Functional requirements

1. `docker compose -f docker/docker-compose.test.yml up -d emondrian foodmart-db`
   brings up a working eMondrian instance backed by a real, populated
   FoodMart MySQL database, from a clean checkout, with no manual steps.
2. eMondrian's `/emondrian/xmla` endpoint responds to `Discover`
   (`MDSCHEMA_CUBES`, `MDSCHEMA_MEASURES`, `MDSCHEMA_DIMENSIONS`,
   `MDSCHEMA_HIERARCHIES`, `MDSCHEMA_LEVELS`, `MDSCHEMA_MEMBERS`) for the
   `Sales` cube.
3. eMondrian's `/emondrian/xmla` endpoint responds to `Execute` for every
   MDX query in `crates/rolap-test-harness/mdx/**/*.mdx`, returning a
   well-formed `MDDataSet`.
4. `docker compose -f docker/docker-compose.test.yml run --rm duckdb-loader`
   produces `sample-data/duckdb/sample.duckdb` from
   `sample-data/duckdb/duckdb_sample.sql`, from a clean checkout, with no
   manual steps.
5. `cargo test -p rolap-test-harness` runs the `capture_*` suite in
   `tests/xmla_compat.rs` against the environment from (1)–(3), producing
   `insta` snapshots that are stable across repeated runs against the same
   data (no non-deterministic content leaking into the golden files —
   session IDs, timestamps, etc. must be normalized, see
   `docs/TESTING.md §3`).
6. Every `.mdx` file under `crates/rolap-test-harness/mdx/` has a
   corresponding `capture_*` test exercising it and a committed snapshot.
7. The environment tears down cleanly:
   `docker compose -f docker/docker-compose.test.yml down -v` leaves no
   orphaned containers, networks, or volumes.

## 2. Non-functional requirements

- **Reproducible from a clean checkout.** No step in bringing the
  environment up depends on state left over from a previous run, or on
  manual clicking in eMondrian's own web UI. If a human has to do something
  that isn't a documented command, it's not done — see `How-To-Test.md`.
- **Fails loud, not silent.** If FoodMart data isn't loaded, or the
  Mondrian schema doesn't match the data, tests should fail with a message
  that says *that*, not a generic connection or XML-parsing error. (The
  harness's `TestEnvironment::start()` already does this for the
  eMondrian-unreachable case — extend the same standard to
  schema/data-mismatch failure modes as they're discovered.)
- **Bounded startup time.** `docker compose up -d emondrian foodmart-db`
  to first successful `Discover` response should be under ~90 seconds on a
  clean pull (JVM cold start is the dominant cost — see
  `docs/TESTING.md §7` for what's already been done to avoid paying it
  more than once per test run).
- **Golden files are reviewed, not auto-accepted.** `cargo insta review`
  is a manual step; CI fails on a snapshot mismatch rather than silently
  updating it (already specified in `docs/TESTING.md §5`).

## 3. Acceptance criteria for "Step 0 is done"

All of the following, together:

1. Every exit criterion in `PLAN.md` (Steps 0.1–0.7) is met.
2. `cargo test -p rolap-test-harness` passes cleanly on a fresh clone plus
   the documented `docker compose` commands — no undocumented local setup.
3. The `compatibility` CI job (`.github/workflows/ci.yml`) is green on a
   real PR, not just locally.
4. At least one MDX corpus case per category under `mdx/` traces back to a
   real captured Excel↔eMondrian request (not solely the hand-authored
   seed set) — see `PLAN.md` Step 0.6.

## 4. Where captured traffic and fixtures live

- Raw captures (mitmproxy sessions or equivalent) used to derive corpus
  cases: `crates/rolap-test-harness/mdx/captures/` (create on first use;
  gitignored by default if capture files are large — commit the *derived*
  `.mdx` case, not necessarily the raw capture, unless it's small).
- Curated corpus cases: `crates/rolap-test-harness/mdx/0X-*/*.mdx`, one
  file per case, labeled `-- seed` if hand-authored or `-- captured
  <date>` if derived from real traffic (extend the convention from
  `docs/TESTING.md §8`).
- Golden snapshots: `crates/rolap-test-harness/tests/snapshots/` (managed
  by `insta`, do not hand-edit).

## 5. Explicit non-goals

Same list as `PLAN.md`'s "Explicitly not in this plan" — this spec doesn't
duplicate it, see that section. In addition:

- This spec does not define what eMondrian *should* return for edge cases
  the real MDX spec leaves ambiguous — eMondrian's actual behavior **is**
  the oracle for Step 0 (`docs/ARCHITECTURE.md §4`: compatibility is
  defined by client-observed behavior, not spec reading). If eMondrian's
  behavior looks wrong, that's a note for later Excel-vs-eMondrian
  cross-checking (Phase 0's mitmproxy captures against the *real* Excel
  client are the actual tiebreaker), not something this harness tries to
  correct on its own.

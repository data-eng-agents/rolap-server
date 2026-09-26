# Contributing

Thanks for looking at `rolap`. This project is pre-MVP — before writing code,
read [`AGENTS.md`](AGENTS.md) first: it covers the working rules this repo
expects (when to write an ADR, the test-first discipline, and local
environment setup) and is kept current for both human contributors and AI
coding agents. Then read (in order):

1. [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — the current design and,
   importantly, the mistakes earlier drafts made that this corrects
   (XMLA-compliance ≠ Power BI-compatibility; MDX/SQL translation is not the
   architectural center, the OLAP IR is).
2. [`docs/SPEC.md`](docs/SPEC.md) — what v1 actually needs to do, and
   explicitly does *not* need to do.
3. [`docs/ROADMAP.md`](docs/ROADMAP.md) — the phase we're in, and what
   "done" means for that phase.

## Ground rules

- **The compatibility corpus drives scope, not the MDX spec.** If you're
  adding MDX grammar support, it should be because a real captured Excel
  query needs it (`tests/compat_corpus/`), not because the spec allows it.
- **Security predicate injection happens in the OLAP IR, before lowering to
  Relational IR.** Don't add row-security filtering at the SQL-generation
  layer — see `docs/ARCHITECTURE.md#33` for why that's unsafe with
  calculated members.
- **ClickHouse and Doris are not interchangeable.** Don't add a code path
  that assumes dialect parity without checking `rolap-connector::Capabilities`
  for the backend in question.
- **New backend features check licensing at their entry point, not deep in
  the query engine.** The core XMLA/MDX/ClickHouse/Doris path must never
  gain a license check — see `docs/LICENSING.md`.

## Dev workflow

```bash
git clone <repo> && cd rolap
docker compose -f docker/docker-compose.dev.yml up -d   # ClickHouse (+ Doris later)
cargo build
cargo test --workspace
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

For compatibility-suite work (touching `rolap-xmla`, `rolap-mdx`, or the
result formatter), also bring up the eMondrian diffing environment:

```bash
docker compose -f docker/docker-compose.test.yml up -d
```

See [`docs/TESTING.md`](docs/TESTING.md) for how the golden-file corpus
tests work and how to capture/curate new corpus cases.

## Crate boundaries

Each crate under `crates/` has a one-line description in its `Cargo.toml`
and a matching doc comment in `src/lib.rs`. If a change doesn't obviously
belong in the crate you're editing, check `docs/ARCHITECTURE.md#3-components`
before adding it there anyway — crate boundaries here map to specific
architectural responsibilities (e.g. `rolap-ir` is deliberately the only
place security predicates get injected).

## Commit / PR expectations

- Reference the roadmap phase (`docs/ROADMAP.md`) a change belongs to in the
  PR description.
- New MDX grammar support: include the corpus case it's derived from.
- New connector capability handling: include a test against a real (or
  Testcontainers-managed) instance of the backend, not just a unit test on
  the SQL string.

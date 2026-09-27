# PLAN.md — Phase 2: MDX + OLAP IR

This is the actionable build plan for Phase 2 (`docs/ROADMAP.md`):
MDX lexer/parser → semantic resolver → OLAP IR → security predicate injection.
For what "done" means, see [`SPEC.md`](SPEC.md).

Read first: `AGENTS.md` (§0 for this machine's verified environment),
`docs/ARCHITECTURE.md` §3.2–§3.3, `docs/SPEC.md` §4–§5,
`docs/TESTING.md` §2–§4, `crates/rolap-test-harness/PLAN.md`.

> ** Gianluca: MDX grammar reference only — [`dax-rs`](https://github.com/daxrs/dax-rs)
> `mdx.pest` informed our grammar scope. Do not copy (AGPL-3.0 vs our
> Apache-2.0). Our parser is `chumsky` + `logos` with its own AST/IR.

## Current state (honest inventory, 2026-09-27)

| Piece | Status |
|-------|--------|
| `crates/rolap-mdx` | Lexer (`logos`, 40+ tokens) + AST types + minimal parser compile; 11 tests green. Full v1 grammar NOT yet parsed |
| `crates/rolap-ir` | Stub (`lib.rs` with `NotImplemented` error) |
| `crates/rolap-semantic` | **Complete** — types, loader, validator, query API, RBAC predicate AST + default-deny access. 23 tests green |
| `crates/rolap-sql` | Stub (Phase 3) |
| `crates/rolap-test-harness` | Scaffold with `capture_*`/`compat_*`; compiles, smoke tests need scaffold stack |
| `test-workspace/` | Live Step-0 env: 20 green tests, 9 golden snapshots |
| MDX corpus | **16** hand-authored seed cases in `test-workspace/tests/mdx/` (labeled `# seed`) — the single source of truth for Phase 2. Scaffold's 9 older copies stay frozen (ADR-0004) |

## Step 2.0 — Cargo + module setup (do first)

1. Root `Cargo.toml`: `rolap-mdx`, `rolap-ir` already in workspace `members` ✓ (verify).
2. `crates/rolap-mdx/Cargo.toml`: `logos`, `chumsky`, `thiserror`, `serde`, `serde_json`, `ordered-float` (for `Hash` on float tokens), `insta` (dev), `rolap-semantic` (dev).
3. `crates/rolap-ir/Cargo.toml`: `rolap-mdx` (path), `rolap-semantic` (path), `thiserror`, `serde`, `serde_json`, `insta`.
4. `test-workspace/Cargo.toml` dev-deps: add `rolap-mdx`, `rolap-ir` (path `../crates/...`) for the integration test.
5. Module layout:
   - `rolap-mdx`: `lib.rs` (re-exports + `parse_mdx`), `lexer.rs`, `ast.rs`, `error.rs` (`Span`, `MdxError`), `parser.rs`.
   - `rolap-ir`: `lib.rs` (re-exports), `olap.rs` (OLAP IR types), `resolver.rs` (`Resolver`, `ResolverError`), `normalize.rs` (`normalize_ir` for snapshots).

- **Exit criterion:** `cargo check --workspace` (minus turso-gated crates) green with new deps resolved.

## Step 2.1 — `rolap-mdx`: full v1 grammar parser

**Scope** (per `docs/SPEC.md` §4):
```
SELECT <axis_spec> [, <axis_spec>...] FROM <cube> [WHERE <slicer>]
Members, Children
CrossJoin, Filter, Order, TopCount, NonEmpty
WITH MEMBER (basic calculated measures)
NON EMPTY
```

**Out of scope** (`docs/SPEC.md` §6): named sets beyond trivial, MDX scripting, complex recursive calculated members, DAX.

**Deliverables**:
- AST nodes per `SPEC.md` §1.1 (no redundant `FunctionCall` node — functions ARE `SetExpr` variants; `Member` carries `unique_name`; `Tuple` holds members + calculated refs).
- `chumsky` parser: recursive `set_expr` with correct precedence (functions → member refs → tuples → set literals), axis specs with `non_empty` flag, `WITH MEMBER`/`WITH SET`, `WHERE` slicer, `CELL PROPERTIES` (parsed, stored).
- `Span` on every AST node (byte offset + line/col) for resolver errors.
- `Display` (pretty-printer) for round-trip tests.
- Unit tests: one parser test per seed MDX file (16 files) + negative tests (unclosed brace, unknown axis, bad TopCount arity).

**Test-first**: parser test per seed file before extending grammar to cover it.

**Exit criterion**: all 16 seed MDX files parse without error; AST round-trips (`parse → Display → parse` identical); `cargo test -p rolap-mdx` green.

## Step 2.2 — `rolap-ir`: OLAP IR types + semantic resolver

**OLAP IR** (per `docs/ARCHITECTURE.md` §3.3): the multidimensional query as the client meant it. No backend knowledge.

**Resolver**: MDX AST → OLAP IR against `SemanticModel` (see `SPEC.md` §1.2–§1.3):
- Cube → `SemanticModel::cube()`; unknown cube is `ResolverError::UnknownCube` with span.
- Axes in order (COLUMNS=0, ROWS=1…); `NON EMPTY` → `Axis.non_empty` flag (not a set op).
- `WHERE` → `Slice` node wrapping the query.
- `WITH MEMBER` → `CalculatedMember` stored in `With` node AND visible to axis resolution by name.
- Functions → `MemberSet` kinds (Members/Children/CrossJoin/Filter/Order/TopCount/NonEmpty/Explicit/Tuple).
- **Security injection (ADR-0001)**: `cube.access(role)` → `Restricted(pred)` wraps root in `Filter`; `Deny` → `ResolverError::AccessDenied`; `Unrestricted` → no-op.
- Errors carry the AST `Span` that caused them.

**Deliverables**:
- `olap.rs`: `OlapIr`, `Axis`, `AxisName`, `MemberSet`, `MemberSetKind`, `MemberSetParams`, `CalculatedMember`, `ResolverError` (all variants with `Span`).
- `resolver.rs`: `Resolver::resolve(ast, model, role)`.
- `normalize.rs`: `normalize_ir` (redact generated IDs/timestamps for snapshots).
- Snapshot tests (`insta`): each seed MDX → OLAP IR with `RegionalManager` role, asserting root `Filter` node present.

**Exit criterion**: `cargo test -p rolap-ir` green; every seed MDX resolves with a root `Filter` (proving injection); snapshots committed.

## Step 2.3 — Integration tests in `test-workspace`

New test file `tests/mdx_ir.rs` (or extend harness):
1. Load `schemas/examples/sales_cube.yaml` (path relative to workspace root — note CWD!).
2. For each `test-workspace/tests/mdx/**/*.mdx`: parse → resolve (`RegionalManager`) → normalize → `insta` snapshot.
3. Assert root node is `Filter` for every case (injection proof).

**Exit criterion**: `cargo test --manifest-path test-workspace/Cargo.toml --test mdx_ir` green with committed snapshots.

## Explicitly not in this phase

- SQL compiler (`rolap-sql`), Relational IR lowering → Phase 3.
- Cellset materializer / MDDataSet encoder (`rolap-xmla`) → Phase 3.
- `rolap-server` `/xmla` endpoint → Phase 3.
- Real mitmproxy captures (Phase 0, parallel track — seed corpus only here).
- Doris connector → Phase 4. Power BI / DAX → Phase 6.

## Ordering risks

- **Parser scope creep** — corpus-driven, not spec-driven (`docs/TESTING.md` §2). Out-of-scope syntax gets a documented skip, not a silent extension.
- **Resolver vs parser boundary** — syntax errors in parser (with spans); semantic errors (unknown cube/member, bad arity, denied role) in resolver. Never validate names in the parser.
- **Security injection placement** — OLAP IR root wrap in the resolver (ADR-0001). Never in SQL lowering (Phase 3 must receive an already-secured tree).
- **`chumsky` combinator pitfalls** — no `.clone()` on parsers; `filter::<Token, _, E>` needs explicit error type; `TokenKind::Float` must stay `Hash` (keep `ordered-float`).

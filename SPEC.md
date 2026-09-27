# SPEC.md — What "done" means for Phase 2 (MDX + OLAP IR)

Scope: Phase 2 of `docs/ROADMAP.md` — `rolap-mdx` (lexer/parser) and `rolap-ir`
(OLAP IR types + semantic resolver). It does **not** redefine v1 — see
[`docs/SPEC.md`](docs/SPEC.md) for the product scope. Companion plan:
[`PLAN.md`](PLAN.md).

## 1. Functional requirements

### 1.1 MDX lexer (`rolap-mdx::lexer`, `logos`)

Tokenizes the v1 grammar (`docs/SPEC.md` §4): statement keywords
(`SELECT`/`FROM`/`WHERE`/`WITH`/`MEMBER`/`SET`/`AS`/`ON`/`CELL`/`PROPERTIES`),
axis keywords (`COLUMNS`/`ROWS`/`PAGE`/`CHAPTER`/`SECTIONS`), set functions
(`MEMBERS`/`CHILDREN`/`CROSSJOIN`/`FILTER`/`ORDER`/`TOPCOUNT`/`NON`/`EMPTY`),
modifiers (`ASC`/`DESC`/`BASC`/`BDESC`, `FORMAT_STRING`, `SOLVE_ORDER`),
arithmetic/comparison operators, punctuation, string/number literals,
identifiers, `$` session variables. All keyword tokens are
case-insensitive (`ignore(case)`).

Constraint: every token kind must derive `Hash + Eq` (required by
chumsky's error type) — float literals use `ordered_float::NotNan<f64>`.

### 1.2 MDX AST (`rolap-mdx::ast`)

```rust
struct SelectStatement { with_clause: Option<WithClause>, select: SelectBody }
struct WithClause { items: Vec<WithItem> }
enum WithItem {
    Member { name: MemberName, expression: String, format_string: Option<String>, solve_order: Option<i32> },
    Set { name: MemberName, expression: String },
}
struct SelectBody { axes: Vec<AxisSpec>, from: FromClause, where_clause: Option<WhereClause>, cell_properties: Option<CellProperties> }
struct AxisSpec { non_empty: bool, set_expression: SetExpression, axis_name: AxisName }
enum AxisName { Columns, Rows, Page, Chapter, Sections, Number(u32) } // + ordinal()
enum FromClause { Cube { name: String, span: Span }, Subquery(Box<SelectStatement>) }
struct WhereClause { set_expression: SetExpression }
struct CellProperties { properties: Vec<String> }
struct MemberName { segments: Vec<String> } // Display renders canonical [a].[b]
enum SetExpression {
    Members { dimension: String, hierarchy: Option<String>, level: Option<String> },
    Children { dimension: String, hierarchy: Option<String>, level: Option<String>, member: MemberReference },
    CrossJoin(Vec<SetExpression>),
    Filter { set: Box<SetExpression>, predicate: FilterPredicate },
    Order { set: Box<SetExpression>, expression: String, direction: OrderDirection, numeric: bool },
    TopCount { set: Box<SetExpression>, count: u32, measure: String },
    NonEmpty { set: Box<SetExpression>, measure: Option<String> },
    Member(MemberReference),
    Tuple(Vec<TupleMember>), // TupleMember::{Member, Calculated}
    SetLiteral(Vec<SetExpression>),
    NamedSet(String),
    CalculatedMember(String),
    DrilldownLevel { set: Box<SetExpression>, level: MemberReference }, // corpus-driven (drilldown-*.mdx), absent from SPEC §4
}
struct MemberReference { unique_name: String, dimension: Option<String>, hierarchy: Option<String>, level: Option<String>, name: String, span: Span }
enum OrderDirection { Asc, Desc, BAsc, BDesc }
struct FilterPredicate { expression: String } // opaque in Phase 2; parsed in rolap-ir/rbac style later if needed
```

Notes:
- No separate `FunctionCall` node — functions ARE `SetExpression` variants.
- `Member.unique_name` is the MDX unique-name form (`[Time].[1997].[Q1]`).
- `WITH MEMBER` expressions are stored opaquely (parsed in a later phase).
- Every member ref and cube name carries a byte-offset `Span`
  (`rolap-mdx::error::Span`; line/col reserved as 0) — see
  `rolap-mdx::error::Span`.

### 1.3 MDX parser (`rolap-mdx::parser`, `chumsky`)

- Recursive `set_expr` with priority: functions → member refs → tuples → set literals.
- Axis specs: optional `NON EMPTY` + set + `ON` + axis name.
- `WHERE` slicer, `CELL PROPERTIES` (parsed and stored).
- Errors: `MdxError { kind, span }`, recovery at SELECT/FROM/WHERE/WITH boundaries.
- `Display` (pretty-printer) for round-trip tests: `parse → Display → parse` must be identical.
- Public entry: `parse_mdx(&str) -> Result<SelectStatement, Vec<MdxError>>` (chumsky errors converted).

### 1.4 OLAP IR (`rolap-ir::olap`)

The multidimensional query as the client meant it — zero backend knowledge.

```rust
enum OlapIr {
    CubeScan { cube: String, role: Option<String> },
    Slice { source: Box<OlapIr>, slicer: MemberSet },
    Project { source: Box<OlapIr>, axes: Vec<Axis> },
    Filter { source: Box<OlapIr>, predicate: rolap_semantic::rbac::Predicate },
    With { members: Vec<CalculatedMember>, body: Box<OlapIr> },
}
struct Axis { name: AxisName, set: MemberSet, non_empty: bool }
enum MemberSetKind { Members, Children, CrossJoin, Filter, Order, TopCount, NonEmpty, Explicit, Tuple, Drilldown }
struct MemberSet { kind: MemberSetKind, dimension: Option<String>, hierarchy: Option<String>, level: Option<String>, member: Option<MemberRef>, children: Vec<MemberSet>, top_n: Option<u32>, measure: Option<String>, order_dir: Option<OrderDirection>, filter_expr: Option<String> }
struct CalculatedMember { name: String, expression: String, format_string: Option<String> }
struct MemberRef { unique_name: String, dimension: Option<String>, name: String }
```

Security predicates reuse `rolap_semantic::rbac::Predicate` (no second predicate type).

### 1.5 Semantic resolver (`rolap-ir::resolver`)

`Resolver::resolve(ast: &SelectStatement, model: &SemanticModel, role: Option<&str>) -> Result<OlapIr, ResolverError>`

Rules:
1. **Cube**: `model.cube(name)` else `UnknownCube { name, span }`.
2. **Axes** in source order; `NON EMPTY` → `Axis.non_empty`.
3. **Slicer**: `WHERE` set → wrap query in `Slice`.
4. **WITH MEMBER/SET**: collect into `With`; calculated names visible to axis resolution.
5. **Set exprs** (recursive): `Members/Children/CrossJoin/Filter/Order/TopCount/NonEmpty/Member/Tuple/SetLiteral/NamedSet` → matching `MemberSetKind`; unknown names resolved against model dimensions/members else `UnknownMember { name, span }`; wrong arity → `InvalidArgCount { function, expected, found, span }`.
6. **Security injection (ADR-0001)**: `cube.access(role)` → `Restricted(pred)` wraps root in `Filter`; `Deny` → `AccessDenied { role, span }`; `Unrestricted`/None → no-op.
7. **Errors** (`ResolverError`, all with `Span`): `UnknownCube`, `UnknownMember`, `UnknownFunction`, `TypeMismatch`, `AccessDenied`, `InvalidArgCount`, `InvalidPredicate`.

### 1.6 Snapshots (`rolap-ir::normalize`)

`normalize_ir(&OlapIr) -> String` (or serde JSON): redact generated IDs/timestamps; deterministic member ordering. `insta` snapshots per seed case.

### 1.7 Integration (`test-workspace/tests/mdx_ir.rs`)

For each `test-workspace/tests/mdx/**/*.mdx`: parse → resolve (`RegionalManager`) → assert root node is `Filter` (injection proof). Canonical IR golden files live in `crates/rolap-ir/tests/snapshots/` (single source, ADR-0004) — this suite asserts structure, not snapshots.

## 2. Non-functional requirements

- **Test-first** per `AGENTS.md`: parser test per seed file before grammar work; resolver rule per test.
- **Corpus-driven grammar** — out-of-scope syntax gets a documented skip, never a silent extension.
- **Parser/resolver split** — syntax in parser (spans), semantics in resolver. No name validation in the parser.
- **No backend leakage** — OLAP IR mentions no ClickHouse/Doris/DuckDB.
- **Snapshot stability** — `normalize_ir` before `insta`; no hand-edited snapshots.

## 3. Acceptance criteria for "Phase 2 is done"

1. Every exit criterion in `PLAN.md` (Steps 2.0–2.3) is met.
2. `cargo test -p rolap-mdx` green (lexer + AST + ≥16 parser tests + round-trips).
3. `cargo test -p rolap-ir` green (IR unit + resolver + snapshot tests).
4. `cargo test --manifest-path test-workspace/Cargo.toml --test mdx_ir` green (16 structural cases; IR snapshots canonical in `rolap-ir`).
5. For every seed MDX: parses, resolves with `RegionalManager`, root node is `Filter`, snapshot matches.
6. `cargo test --workspace --exclude rolap-server --exclude rolap-audit` green; fmt + clippy clean (same scope).
7. No Phase-3+ code (SQL, cellset, `/xmla`) beyond existing stubs.

## 4. Explicit non-goals

- SQL generation, Relational IR lowering, cellsets, MDDataSet, `/xmla` → Phase 3.
- Real mitmproxy captures (Phase 0 parallel track; seed corpus only here).
- Power BI / DAX → Phase 6. Doris/StarRocks specifics → Phase 4+.

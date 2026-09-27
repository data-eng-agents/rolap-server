# SPEC.md — What "done" means for Phase 2 (MDX + OLAP IR)

Scope: Phase 2 of `docs/ROADMAP.md` — `rolap-mdx` (lexer/parser) and `rolap-ir`
(OLAP IR types + semantic resolver). It does **not** redefine v1 — see
[`docs/SPEC.md`](docs/SPEC.md) for the product scope. Companion plan:
[`PLAN.md`](PLAN_PHASE2.md).

## 1. Functional requirements

### 1.1 MDX lexer/parser (`rolap-mdx`)

1. **Lexer** (`logos`): tokenizes v1 grammar (see `docs/SPEC.md` §4). Tokens for
   keywords (`SELECT`, `FROM`, `WHERE`, `WITH`, `MEMBER`, `ON`, `COLUMNS`, `ROWS`,
   `PAGE`, `CHAPTER`, `SECTIONS`), functions (`MEMBERS`, `CHILDREN`, `CROSSJOIN`,
   `FILTER`, `ORDER`, `TOPCOUNT`, `NON EMPTY`, `ORDER`), punctuation,
   identifiers, strings, numbers.

2. **Parser** (`chumsky`): produces a typed AST with these node types:
   - `Select` { axes: `Vec<Axis>`, from: `From`, where: `Option<Slicer>`, with: `Vec<WithMember>` }
   - `Axis` { name: `AxisName` (COLUMNS/ROWS/PAGE/CHAPTER/SECTIONS), set: `SetExpr` }
   - `From` { cube: `String` }
   - `Slicer` { set: `SetExpr` }
   - `WithMember` { name: `String`, expression: `String` (opaque), format_string: `Option<String>` }
   - `SetExpr` enum: `Members`, `Children`, `CrossJoin`, `Filter`, `Order`, `TopCount`, `NonEmpty`, `Member`, `Tuple`, `SetLiteral`
   - `FunctionCall` { name: `String`, args: `Vec<SetExpr>` }
   - `Member` { dimension: `String`, hierarchy: `Option<String>`, level: `Option<String>`, name: `String` }
   - `Tuple` { members: `Vec<Member>` }

3. **Error handling**: each parse error includes byte offset, line/column,
   expected tokens, and a snippet. Parser recovers at top-level boundaries
   (SELECT, FROM, WHERE, WITH) to report multiple errors per query.

4. **Pretty-printer**: `impl Display for MdxAst` for debugging and round-trip tests.

### 1.2 OLAP IR (`rolap-ir`)

The OLAP IR is the multidimensional query as the client meant it —
no backend-specific logic.

Node types (minimum for v1):
```rust
enum OlapIr {
    CubeScan { cube: String, role: Option<String> },
    Slice { source: Box<OlapIr>, slicer: MemberSet },
    Project { source: Box<OlapIr>, axes: Vec<Axis> }, // COLUMNS, ROWS, PAGE...
    Axis { name: AxisName, set: MemberSet },
    MemberSet { 
        kind: MemberSetKind,  // Members, Children, CrossJoin, Filter, Order, TopCount, NonEmpty, Explicit
        base: Option<Box<MemberSet>>,
        args: Vec<MemberSet>,
        params: MemberSetParams, // e.g., TopCount n, Order direction, Filter predicate
    },
    CalculatedMember { name: String, expression: String, format_string: Option<String> },
    Filter { source: Box<OlapIr>, predicate: Predicate }, // injected security predicates
    With { members: Vec<CalculatedMember>, body: Box<OlapIr> },
}
```

### 1.3 Semantic resolver (`rolap-ir::Resolver`)

`Resolver::resolve(ast: &MdxAst, model: &SemanticModel, role: Option<&str>) -> Result<OlapIr>`

Resolution rules:
1. **Cube**: `model.cube(ast.from.cube)` → must exist.
2. **Axes**: for each `Axis` in `ast.axes`, resolve `set_expr` → `MemberSet`.
3. **Slicer**: if `ast.where` exists, resolve `slicer.set_expr` → `MemberSet`, wrap in `Slice`.
4. **WITH MEMBER**: collect `CalculatedMember` (expression stored opaquely), wrap in `With`.
5. **Set expressions** (recursive):
   - `Members` → `MemberSet::Members(dimension, hierarchy, level)`
   - `Children(member)` → `MemberSet::Children(member)`
   - `CrossJoin(a, b)` → `MemberSet::CrossJoin(Box::new(a), Box::new(b))`
   - `Filter(set, predicate)` → `MemberSet::Filter(Box::new(set), predicate)`
   - `Order(set, expr, direction)` → `MemberSet::Order(Box::new(set), expr, direction)`
   - `TopCount(set, n, measure)` → `MemberSet::TopCount(Box::new(set), n, measure)`
   - `NonEmpty(set)` → `MemberSet::NonEmpty(Box::new(set))`
   - `Member` → `MemberSet::Explicit(member)`
6. **Security predicate injection** (ADR-0001):
   - Call `cube.access(role)` for the resolved cube.
   - `Access::Unrestricted` → no predicate.
   - `Access::Restricted(pred)` → wrap the root `OlapIr` in `Filter { predicate }`.
   - `Access::Deny` → `Err(ResolverError::AccessDenied)`.
7. **Error types**: `ResolverError` with variants for each failure mode (unknown cube/member/function, type mismatch, access denied, invalid argument count, etc.), each carrying span/position from AST.

### 1.4 Integration with test harness

`crates/rolap-test-harness` gets new test module:
```rust
#[test]
fn seed_mdx_corpus_parses_and_resolves() {
    let model = SemanticModel::load_file("schemas/examples/sales_cube.yaml").unwrap();
    for entry in std::fs::read_dir("test-workspace/tests/mdx").unwrap() {
        let mdx = std::fs::read_to_string(entry.path()).unwrap();
        let ast = rolap_mdx::parse(&mdx).unwrap();
        let ir = rolap_ir::Resolver::resolve(&ast, &model, Some("RegionalManager")).unwrap();
        insta::assert_snapshot!(format!("ir_{}", entry.file_name()), normalize_ir(&ir));
    }
}
```

## 2. Non-functional requirements

- **Test-first** per `AGENTS.md`: every parser production, resolver rule, and IR node
  has its unit test written before/with the implementation.
- **Corpus-driven grammar** — if a seed MDX doesn't parse, either it's out of v1 scope
  (document why) or extend grammar minimally.
- **No backend leakage** — OLAP IR has zero knowledge of ClickHouse/Doris/DuckDB.
- **Snapshot stability** — OLAP IR normalization redacts non-deterministic fields
  (timestamps, UUIDs, generated IDs) before `insta` comparison.

## 3. Acceptance criteria for "Phase 2 is done"

All of the following, together:

1. Every exit criterion in `PLAN_PHASE2.md` (Steps 2.1–2.4) is met.
2. `cargo test -p rolap-mdx` and `cargo test -p rolap-ir` pass.
3. `cargo test -p rolap-test-harness` (compatibility suite) passes with new IR snapshot tests.
4. For every seed MDX in `test-workspace/tests/mdx/`:
   - Parse succeeds
   - Resolve with `role = Some("RegionalManager")` succeeds
   - Resulting OLAP IR has a `Filter` node at root wrapping the query (proving security injection worked)
   - Snapshot matches committed golden file
5. `cargo test --workspace --exclude rolap-server --exclude rolap-audit` passes.
6. No Phase-3+ code (SQL compiler, cellset, `/xmla`) beyond existing stubs.

## 4. Explicit non-goals

Same list as `PLAN_PHASE2.md`'s "Explicitly not in this phase" — plus:
- No SQL generation, no cellset materialization, no XMLA encoding.
- No Power BI / DAX compatibility.
- No Doris / StarRocks specific logic.
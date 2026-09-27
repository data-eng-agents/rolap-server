# Phase 2 Plan/Spec Review (Expert Rust/Data Eng)

## Critical Issues Found

### 1. Missing Cargo Workspace Integration
- **PLAN/ SPEC don't mention** adding `rolap-mdx` and `rolap-ir` to root `Cargo.toml` workspace members
- **No dependencies declared** for new crates: `logos`, `chumsky`, `thiserror`, `serde`, `insta`, `rolap-semantic`
- **Test-workspace harness** (`test-workspace/Cargo.toml`) needs `rolap-mdx` + `rolap-ir` as dev-deps

### 2. AST Design Issues (SPEC §1.1-1.2)
| Issue | Problem | Fix |
|-------|---------|-----|
| `FunctionCall` node | Redundant — `SetExpr::CrossJoin`/`Filter`/etc. already cover functions | Remove `FunctionCall`; functions are `SetExpr` variants |
| `Member` representation | No qualified name support (`[Time].[1997].[Q1]`) | Add `unique_name: String` (MDX unique name format) + optional components |
| `Tuple` as `Vec<Member>` | Correct for crossjoin, but needs to handle calculated members | Add `CalculatedMember` to tuple members |
| `MemberSetParams` | Vague — "e.g., TopCount n, Order direction" | Replace with explicit per-kind payloads |
| `Predicate` in IR | Referenced but not defined | Define `Predicate` enum matching `rbac::Predicate` (or reuse) |
| `Filter` in IR | Wraps `Predicate` but `Predicate` undefined | Define `Predicate` or embed `rbac::Predicate` |
| Axis naming | SPEC lists 5 axes (COLUMNS/ROWS/PAGE/CHAPTER/SECTIONS) | v1 only needs COLUMNS/ROWS; others are Phase 6 |

### 3. Missing Resolver Details
| Missing | Why it matters |
|---------|----------------|
| `ResolverError` variants | Need: `UnknownCube`, `UnknownMember`, `UnknownFunction`, `TypeMismatch`, `AccessDenied`, `InvalidArgCount`, `InvalidPredicate`, each with `span: Span` |
| Span tracking | Parser must produce `Span` (byte offset + line/col); resolver must propagate to errors |
| Calculated member handling | `WITH MEMBER` creates calculated measures; must be available in axis resolution |
| `NON EMPTY` handling | It's an axis modifier, not a set op — resolver should mark axis as `non_empty: true` |
| Axis order | MDX axes have order (COLUMNS=0, ROWS=1, PAGE=2...); resolver must preserve |

### 4. Missing Cargo/Workspace Setup
- Root `Cargo.toml` needs `rolap-mdx`, `rolap-ir` in `members`
- `rolap-mdx/Cargo.toml`: `logos`, `chumsky`, `thiserror`, `serde`, `rolap-semantic` (dev)
- `rolap-ir/Cargo.toml`: `rolap-mdx`, `rolap-semantic`, `insta`, `thiserror`, `serde`
- `test-workspace/Cargo.toml` dev-deps: add `rolap-mdx`, `rolap-ir`

### 5. Test Corpus Clarification
- `test-workspace/tests/mdx/` has **16** files (labeled `# seed`)
- `crates/rolap-test-harness/mdx/` has **9** files (older scaffold)
- **Decision**: Use `test-workspace/tests/mdx/` as single source of truth; remove scaffold copies

### 6. Phase 0 vs Phase 2 Boundary
- Step 2.4 "Expand MDX corpus from real captures" is **Phase 0 work** — move to Phase 0 doc
- Phase 2 should only work with existing seed corpus (16 files)

---

## Refined PLAN_PHASE2.md (Condensed)

```markdown
# PLAN.md — Phase 2: MDX + OLAP IR (refined)

## Cargo Setup (do first)
1. Add `rolap-mdx`, `rolap-ir` to root `Cargo.toml` workspace `members`
2. Create `crates/rolap-mdx/Cargo.toml` with: `logos`, `chumsky`, `thiserror`, `serde`, `serde_json`, `rolap-semantic`
3. Create `crates/rolap-ir/Cargo.toml` with: `rolap-mdx`, `rolap-semantic`, `insta`, `thiserror`, `serde`, `serde_json`
4. Update `test-workspace/Cargo.toml` dev-deps: add `rolap-mdx`, `rolap-ir`

## Step 2.1 — rolap-mdx: lexer + parser (v1 grammar)
- logos lexer + chumsky parser → typed AST
- Token set per SPEC.md §4 (keywords, functions, punctuation, identifiers, strings, numbers)
- AST nodes: Select, Axis, From, Where, WithMember, SetExpr enum, Member, Tuple, CalculatedMember
- Member: { unique_name, dimension, hierarchy?, level?, name }
- Tuple: Vec<Member | CalculatedMember>
- SetExpr enum: Members, Children, CrossJoin, Filter, Order, TopCount, NonEmpty, Member, Tuple, SetLiteral
- Error type with Span (byte offset, line, col), recovery at SELECT/FROM/WHERE/WITH
- Pretty-printer (Display) for round-trip tests
- Unit test per seed MDX file (16 files in test-workspace/tests/mdx/)

## Step 2.2 — rolap-ir: OLAP IR + Resolver
- OlapIr enum (see refined spec below)
- Resolver with Span-tracking errors
- Security injection via cube.access(role) → Filter node at root
- Calculated members: stored in With node, available in axis resolution
- NON EMPTY → axis.non_empty flag
- Snapshot tests via insta

## Step 2.3 — Integration in test-workspace
- Add rolap-mdx, rolap-ir as dev-deps
- New test: seed_mdx_corpus_parses_and_resolves (snapshot OLAP IR)

## Refined OLAP IR (Phase 2 scope)
enum OlapIr {
    CubeScan { cube: String, role: Option<String> },
    Slice { source: Box<OlapIr>, slicer: MemberSet },
    Project { source: Box<OlapIr>, axes: Vec<Axis> },
    Axis { name: AxisName, set: MemberSet, non_empty: bool },
    MemberSet {
        kind: MemberSetKind,
        base: Option<Box<MemberSet>>,
        args: Vec<MemberSet>,
        params: MemberSetParams, // specific per kind
    },
    CalculatedMember { name: String, expression: String, format_string: Option<String> },
    Filter { source: Box<OlapIr>, predicate: rbac::Predicate },
    With { members: Vec<CalculatedMember>, body: Box<OlapIr> },
}
enum MemberSetKind { Members, Children, CrossJoin, Filter, Order, TopCount, NonEmpty, Explicit, Tuple }
struct MemberSetParams { top_count_n: Option<u32>, order_dir: Option<OrderDir>, filter_pred: Option<rbac::Predicate>, ... }
```

---

## Refined SPEC_PHASE2.md (Key Changes)

1. **AST** — Remove `FunctionCall`; add `unique_name` to `Member`; `CalculatedMember` in `Tuple`
2. **IR** — Define `Predicate = rbac::Predicate` (reuse); add `non_empty: bool` to `Axis`
3. **Resolver** — Full `ResolverError` variants with `Span`; `NON EMPTY` → `Axis.non_empty`; calculated members available in axes
4. **Snapshots** — Define `normalize_ir` redacting: generated IDs, timestamps, spans
5. **Acceptance** — All 16 seed MDX parse + resolve + snapshot match; root `Filter` present for RegionalManager

---

## Action Items

1. Update `PLAN_PHASE2.md` and `SPEC_PHASE2.md` with above refinements
2. Add crates to workspace Cargo.toml
3. Create crate skeletons with correct Cargo.toml
4. Start implementing Step 2.1 (rolap-mdx lexer + parser)
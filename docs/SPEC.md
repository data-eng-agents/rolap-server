# Product & Technical Spec — v1

## 1. One-line definition of v1 (the MVP)

> **Excel PivotTables, live, against a semantic model backed by ClickHouse,
> over XMLA/MDX.**

If it doesn't serve that sentence, it's not in v1.

## 2. Functional requirements

1. Accept XMLA/SOAP requests from Excel over HTTP at `/xmla`.
2. Handle `Discover` requests: return cubes, dimensions, hierarchies, levels,
   members in the shape Excel's Analysis Services connector expects.
3. Parse MDX `SELECT`/`FROM`/`WHERE` queries (v1 grammar, see §4) into an AST.
4. Resolve the AST against the semantic model (cube, dimension, hierarchy,
   member references) and build the OLAP IR.
5. Inject role-based row-security predicates into the OLAP IR before
   lowering to Relational IR.
6. Lower Relational IR to ClickHouse SQL via the capability-aware compiler.
7. Execute against ClickHouse (ADBC-first, native fallback), streaming
   results back as Arrow `RecordBatch`es.
8. Materialize the Arrow result into a cellset and encode it as an XMLA
   `MDDataSet` response.
9. Support Basic Auth (v1); pluggable auth is a post-v1 concern.
10. Enforce query governance: max execution time, max crossjoin
    cardinality, cancellation.
11. Cache schema metadata (L0) and dimension members (L1) at minimum;
    compiled-plan (L2) and result (L3) caches are v1-desirable, not
    v1-blocking.
12. Provide `rolap explain <mdx>` to print the compiled SQL without running
    it.
13. Load semantic model definitions from YAML files (GitOps-first).

## 3. Non-functional requirements

- **Correctness over completeness.** A smaller MDX grammar that matches real
  Excel behavior beats a larger one that's spec-correct but untested against
  a real client.
- **No data duplication.** Every query hits ClickHouse live; there is no
  cube-processing step and no persisted OLAP storage (result caching is a
  performance optimization, not a storage model).
- **Fails safe on security.** A query that can't be proven to satisfy its
  role's row-security predicate must fail, not silently return unfiltered
  data.
- **Observable.** Every query is traceable end-to-end (MDX in → SQL out →
  timing) via structured tracing, visible through `rolap query` /
  `rolap diagnose` and the Management UI's live query monitor.
- **Single binary.** The full product (server + CLI + licensing) ships as one
  `rolap` binary; commercial tiers are feature-gated, not separately built.

## 4. MDX grammar scope for v1

**Supported:**
```
SELECT <axis_spec> [, <axis_spec>...] FROM <cube> [WHERE <slicer>]
Members, Children
CrossJoin, Filter, Order, TopCount, NonEmpty
WITH MEMBER (basic calculated measures)
NON EMPTY
```

**Not supported in v1** (see §6 non-goals): named sets beyond trivial cases,
MDX scripting, arbitrary recursive calculated members, DAX.

## 5. Client/protocol compatibility targets

| Level | Scope | v1 status |
|---|---|---|
| 1 — XMLA protocol | `Discover`/`Execute` over SOAP | Required |
| 2 — SSAS Multidimensional compatibility | What Excel PivotTables exercise | Required — this is the v1 acceptance bar |
| 3 — SSAS Tabular / Power BI / DAX compatibility | What Power BI's XMLA endpoint expects | Out of scope for v1 |

**Acceptance criterion for v1 is Excel client compatibility, not abstract MDX
grammar completeness or XMLA schema validation.** Tests are golden-file diffs
against real Excel↔eMondrian traffic (see `docs/TESTING.md`), not just
schema-conformance checks.

Compatibility corpus status (live, 2026-11-13): **43 passed, 0 failed,
4 ignored** across every seed in `test-workspace/tests/mdx/`. The four ignored
cases each carry the reason they are parked (see
`docs/PHASE3-T4-MDXDATASET-PARITY.md` § T4h and `docs/TESTING.md` § Phase 3
acceptance test → Baseline): eMondrian's corrupt topcount answer, a
calculated member built from another calculated member, the slicer's
INNER-JOIN-drops-a-tuple gap, and the oracle's non-descending `Order` answer.
The Product hierarchy is FoodMart's real six-level structure (`Product Family →
Department → Category → Subcategory → Brand → Product Name`), and a `Store`
dimension was added so `[Store].[Store Country].[USA]` resolves.

## 6. Non-goals for v1

Explicitly deferred, in priority order for post-v1 milestones:

1. **Power BI / Tabular / DAX compatibility** — separate milestone (Phase 6).
2. **Apache Doris connector** — planned Phase 4, immediately after the
   ClickHouse MVP; not blocking v1.
3. **Full MDX surface** — named sets, MDX scripting, complex recursive
   calculated members.
4. **XMLA write operations** — processing, partitions, TMSL. This server is
   read-only against the warehouse by design.
5. **Multi-tenant HA / SSO / advanced RLS / audit logging** — these are
   paid-tier operational features (see `docs/LICENSING.md`), not v1 OSS
   scope.
6. **Query result caching (L3)** — desirable, not blocking.

## 7. Success metric for v1

A user can:
1. `rolap init`, connect a ClickHouse instance, define one cube via YAML
   (or the minimal schema UI).
2. Point Excel at `http://<host>:8080/xmla`.
3. Build a working PivotTable: drag measures and dimension levels onto rows/
   columns/filters, see live, correct, `NON EMPTY`-respecting data from
   ClickHouse.
4. Have row-level security enforced for a non-admin role.
5. Run `rolap explain` on the query Excel generated and get the actual SQL
   that ran.

If all five work reliably against the compatibility corpus, v1 is done.

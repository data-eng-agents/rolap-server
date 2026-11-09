# Excel cellset parity (second measure) — Spec (acceptance)

**Version:** 1.0 (2026-11-09)
**Applies to:** `crates/rolap-ir`, `crates/rolap-xmla`, `rolap-server` on
`:8081`, corpus under `test-workspace/tests/mdx/`.
**Normative companion:** [`EXCEL-CELLSET-PARITY-PLAN.md`](EXCEL-CELLSET-PARITY-PLAN.md).
The oracle is eMondrian; its captures (`%TEMP%\x-crash3-ref.xml`,
`%TEMP%\x-slicer2-ref.xml`) define correct shape.

A phase from the plan is done when every criterion below holds **and** the
gates in §6 are green.

---

## 1. Axis tuples

1. For any axis, the number of tuples equals the number of **distinct**
   hierarchy-value combinations in the result — never one per SQL row. With
   two axes, a member of axis 1 appears exactly once regardless of how many
   rows axis 0 contributes.
2. Each tuple carries exactly one `<Member>` per hierarchy declared in that
   axis's `HierarchyInfo`, in tuple order.
3. A measures set on an axis (`{[Measures].[A], [Measures].[B]}`) is a tuple
   member: `HierarchyInfo` declares `[Measures]` at the position the MDX
   `CrossJoin` gives it, and every tuple carries the corresponding measure
   member with `LName = [Measures].[MeasuresLevel]`, `LNum = 0`, `DisplayInfo =
   0`, and no `PARENT_UNIQUE_NAME`.
4. A measures-only axis (`{[Measures].[A], [Measures].[B]} ON COLUMNS`) has one
   tuple per measure and declares `[Measures]`.

## 2. Cell ordinals

1. `CellOrdinal` is the mixed-radix index over the axis tuples with **axis 0
   varying fastest**; it does not depend on the SQL row order.
2. Every tuple combination has exactly one `<Cell>`; a combination the query
   did not return is an empty cell (no `<Value>`), so a later ordinal never
   shifts.
3. The number of `<Cell>` elements equals the product of the axis tuple counts.
4. Each cell's number format comes from the measure that cell belongs to, not
   from a fixed measure 0.

## 3. Slicer axis

1. A `WHERE` clause with members produces one `<Axis name="SlicerAxis">` tuple
   carrying those members, and `AxesInfo` declares the slicer hierarchy.
2. With no `WHERE`, `AxesInfo` contains an empty `<AxisInfo name="SlicerAxis"/>`
   and `Axes` contains **no** `SlicerAxis` element.
3. `WHERE ([Measures].[X])` makes `X` the projected measure: the lowered plan's
   `measure_columns` is exactly `[X]`, and cells carry `X`'s values, not the
   cube default measure's.

## 4. Lowered plan

1. `RelPlan.axis_measure_position[i]` is `Some(position)` exactly when axis `i`
   names a measures set, and `None` otherwise.
2. `RelPlan.slicer_members` lists every `WHERE` member in client order, with a
   bracketed `hierarchy`, full `unique_name`, `caption`, `level_name` and
   `level_number`; a measures member uses
   `[Measures].[MeasuresLevel]` / `0`.
3. The security predicate remains the outermost `Filter` in the plan
   (`security_filter_is_outermost` still passes).

## 5. Corpus and unit tests

1. `test-workspace/tests/mdx/02-dimensions/crossjoin-measures.mdx` exists and is
   byte-identical to the statement Excel sends (including the trailing `CELL
   PROPERTIES` list).
2. `test-workspace/tests/mdx/03-filters/where-measure.mdx` exists and selects a
   non-default measure.
3. Both paths are registered in `crates/rolap-test-harness/tests/sql_compiler.rs`
   (`SEEDS`) and `crates/rolap-test-harness/tests/xmla_compat.rs`
   (`SEED_PATHS`).
4. `rolap-xmla` unit tests cover: measures as tuple members, axis-0-fastest
   ordinals, and the slicer axis.
5. `rolap-ir` tests cover: `axis_measure_position`, `measure_columns` from a
   slicer measure, and `slicer_members`.

## 6. Gates (exact commands)

Run from the repository root on Windows:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-xmla --lib
# expect: 117 passed, 0 failed

powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-ir
# expect: lower_seed 18 passed, plus the resolver/other suites green

powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 check --workspace --all-targets
# expect: exit 0
```

Live gate (server restarted with `studio`/`s3cret` and
`ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000`). `execute-probe.ps1` takes the
statement and the full XML property fragment, not a file path:

```powershell
$mdx = Get-Content test-workspace/tests/mdx/02-dimensions/crossjoin-measures.mdx -Raw
powershell -ExecutionPolicy Bypass -File test-workspace/scripts/execute-probe.ps1 `
  -Name crash3 `
  -Statement $mdx `
  -ExtraProperties "<Format>Native</Format><Dialect>MDX</Dialect>"
# writes %TEMP%\crash3-ref.xml (eMondrian) and %TEMP%\crash3-ours.xml
```

Accept only if the answer matches the oracle shape:

| Check | Expected |
|---|---|
| `HierarchyInfo` on axis 0 | `[Time]`, `[Measures]` (in that order) |
| Axis 0 tuples | 4, each with 2 members |
| Axis 1 tuples | 4 (each product once) |
| `<Cell>` count | 16 |
| Measure members | `[Measures].[Unit Sales]`, `[Measures].[Store Sales]` alternating per time tuple |

Slicer statement (`03-filters/where-measure.mdx`):

| Check | Expected |
|---|---|
| `SlicerAxis` | present, one tuple, `[Measures].[Store Sales]` |
| `AxesInfo` | declares `[Measures]` on the slicer |
| Cells | one per tuple; values are Store Sales |

Excel gate (user-driven, not automated):

1. Connect to `http://localhost:8081/xmla`, Basic `studio`/`s3cret`, catalog
   `FoodMart`.
2. Brand → Rows.
3. Unit Sales **and** Store Sales → Values.
4. The pivot renders both columns; Excel does not crash or hang; no retry
   storm appears in `~/OlapAssistant/logs/app.log.<date>`.

## 7. Documentation gate

1. `AGENTS.md` § Desktop UI milestones records the second-measure cause and the
   cellset contract.
2. `test-workspace/README.md` § Diagnostics names the replay/diff commands.
3. `docs/PHASE3-T4-MDXDATASET-PARITY.md` has a second-measure section.
4. `Task-List.md` marks S2–S8 as they complete and links this pair.

## 8. Explicit non-goals

1. `DisplayInfo` parity with the oracle (`65539`/`1`/`131074`) — stays `0`.
2. `DBSCHEMA_COLUMNS` reconciliation (13 vs 28 columns).
3. True `NON EMPTY` suppression and axis enumeration from dimension tables
   beyond what the corpus covers.
4. Server-side query cancellation or workspace persistence.

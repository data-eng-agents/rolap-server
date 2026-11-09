# Excel cellset parity (second measure) — Plan

**Status:** in progress (2026-11-09)
**Scope:** `crates/rolap-ir` (lowering), `crates/rolap-xmla` (`cellset`,
`mddataset`), corpus cases under `test-workspace/tests/mdx/`, harness
registrations. No connector, SQL-compiler or schema-model changes.
**Companions:** [`EXCEL-CELLSET-PARITY-SPEC.md`](EXCEL-CELLSET-PARITY-SPEC.md)
is the acceptance spec. The archived Phase 3 pair
([`plans/archive/PLAN.md`](archive/PLAN.md) / [`SPEC.md`](archive/SPEC.md))
remains the umbrella;
this pair exists because the fix spans more than one crate and more than one
session, and because the cellset layout is a contract a future change can
silently break.

---

## 1. Problem

Excel connects to `rolap-server` on `:8081` and shows a one-measure pivot, but
adding a second measure to **Values** crashes Excel. The server answered
**HTTP 200 with a well-formed SOAP body** in every captured run, so "the server
answered" is not a diagnosis: MSOLAP reads the MDDataSet positionally and dies
on a cellset whose tuple space does not match its cell count.

The crashing statement (captured from `app.log.2026-11-07`) is:

```mdx
SELECT NON EMPTY
  CrossJoin(
    Hierarchize(AddCalculatedMembers({DrilldownLevel({[Time].[All Times]})})),
    {[Measures].[Unit Sales], [Measures].[Store Sales]})
  DIMENSION PROPERTIES PARENT_UNIQUE_NAME ON COLUMNS,
  NON EMPTY
  Hierarchize(AddCalculatedMembers({DrilldownLevel({[Product].[All Products]})}))
  DIMENSION PROPERTIES PARENT_UNIQUE_NAME ON ROWS
FROM [Sales]
CELL PROPERTIES VALUE, FORMAT_STRING, LANGUAGE, BACK_COLOR, FORE_COLOR, FONT_FLAGS
```

Oracle capture: `%TEMP%\x-crash3-ref.xml`. Ours before the fix:
`%TEMP%\x-crash3-ours.xml`. The second capture used for the ordinal contract is
`%TEMP%\x-slicer2-ref.xml` (Time × Product with `WHERE ([Measures].[Unit
Sales])`).

### What the oracle says

| Part | eMondrian | Ours before the fix |
|---|---|---|
| `HierarchyInfo` | `[Time]`, `[Measures]`, `[Product]` | `[Time]`, `[Product]` |
| Axis 0 | 4 tuples × 2 members (Time + Measures) | 2 tuples × 1 member |
| Axis 1 | 4 tuples (each product once) | 12 tuples (products repeated per time row) |
| Cells | 16 | 24 |
| `SlicerAxis` (slicer statement) | one tuple carrying `[Measures].[Unit Sales]` | absent, and the measure was ignored |

The slicer capture also pins the ordinal direction: with two time tuples × four
product tuples the cells are `31,31,3,3,20,20,8,8` — equal in pairs, i.e.
**axis 0 varies fastest**.

---

## 2. Principle

> The MDDataSet is a positional contract, not a document.

1. Axis tuples are the distinct tuple combinations, in result order; each tuple
   has one `<Member>` per hierarchy.
2. `CellOrdinal` is the mixed-radix index over the axis tuples with **axis 0
   fastest** — independent of SQL row order.
3. A hierarchy the query names on an axis (including `[Measures]`) is a tuple
   member, never folded into the cell values.
4. A `WHERE` member is a `SlicerAxis` tuple and is declared in `AxesInfo`; a
   `WHERE` measure also **selects** the measure the query evaluates.
5. When in doubt, copy the oracle's byte shape. Nothing is invented.

---

## 3. Constraints

1. **Oracle = eMondrian.** Every shape claim points at a capture, not at the
   MDX specification.
2. **Corpus-driven grammar scope.** The statements Excel sends become corpus
   cases under `test-workspace/tests/mdx/`, registered in both harness suites
   (`sql_compiler.rs` `SEEDS`, `xmla_compat.rs` `SEED_PATHS`).
3. **Security predicate stays in `rolap-ir`** (ADR-0001). A calculated member
   must not reconstruct restricted values; this change does not touch predicate
   injection, and the existing `security_filter_is_outermost` test stays green.
4. **`DisplayInfo` stays `0`** — the one documented gap versus the oracle's
   `65539`/`1`/`131074` (see `docs/PHASE3-T4-MDXDATASET-PARITY.md` item 4).
5. **No `cargo fmt` on `discover.rs`** (not fmt-clean at HEAD) and no unrelated
   formatting churn in the touched files.
6. **The running server is the user's.** Rebuild only after stopping
   `rolap-server.exe`; restart with `studio`/`s3cret` and
   `ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000`.

---

## 4. Phases

### P1 — Capture and diff (`[x]`)

- Capture the oracle and our answer for the crashing statement and for the
  slicer statement.
- Record the five defects (D1–D5) in `Task-List.md`.

### P2 — OLAP IR → Relational IR (`[x]`)

`crates/rolap-ir/src/lower.rs`, `rel.rs`:

- `RelPlan.axis_measure_position: Vec<Option<usize>>` — where `[Measures]` sits
  in each axis's tuple (`set_legs` / `measure_leg_position`).
- `RelPlan.slicer_members: Vec<SlicerMember>` — hierarchy, unique name, caption,
  level name, level number for each `WHERE` member
  (`collect_slicer_members`).
- `lower()` collects measures from the slicer as well as from the axes, so a
  `WHERE ([Measures].[X])` selects `X` instead of the cube default.

### P3 — Cellset (`[x]`)

`crates/rolap-xmla/src/cellset.rs`:

- `build_axes` keeps **distinct** hierarchy tuples (not just consecutive
  duplicates) and expands the measures leg with `expand_measures`.
- `build_cells` allocates the dense ordinal space and assigns each row's
  measure values by mixed-radix index (axis 0 fastest). Missing combinations
  remain empty cells, so later ordinals never shift.
- `Cell { value, measure }` replaces `Vec<Option<f64>>`: the measure index
  selects the number format and is not always `0`.
- `build_slicer` turns `slicer_members` into the `SlicerAxis`.

### P4 — MDDataSet (`[x]`)

`crates/rolap-xmla/src/mddataset.rs`:

- `encode_axes` appends the slicer axis when present; `AxesInfo` declares its
  hierarchy (and stays an empty `AxisInfo` when there is no `WHERE`).
- `encode_cells` emits one `<Cell>` per ordinal, using the cell's measure
  format.

### P5 — Tests and corpus (`[x]`)

- `test-workspace/tests/mdx/02-dimensions/crossjoin-measures.mdx` — Excel's
  crashing statement.
- `test-workspace/tests/mdx/03-filters/where-measure.mdx` — slicer measure
  selection.
- Unit tests: `cellset::tests::measures_on_an_axis_are_tuple_members`,
  `two_axes_place_cells_with_axis_zero_fastest`,
  `slicer_member_becomes_the_slicer_axis`;
  `lower_seed::measures_crossjoin_is_a_tuple_member`,
  `lower_seed::slicer_measure_selects_the_measure`.
- Existing lower-seed snapshots updated for the two new render lines.

### P6 — Live verification (`[ ]`)

- `cargo check --workspace --all-targets`.
- Rebuild `rolap-server`, restart on `:8081`.
- Replay both statements with `test-workspace/scripts/execute-probe.ps1` and
  diff against the oracle captures.
- User retest in Excel: Brand → Rows, Unit Sales + Store Sales → Values.

### P7 — Documentation and commit (`[ ]`)

- `AGENTS.md` § Desktop UI milestones: the cellset/tuple/ordinal contract and
  D1–D5.
- `test-workspace/README.md` § Diagnostics: how to replay and diff.
- `docs/PHASE3-T4-MDXDATASET-PARITY.md`: the second-measure section.
- `Task-List.md`: move S2–S8 as they complete.
- Commit code, corpus cases and docs together.

---

## 5. Risks and mitigations

| Risk | Mitigation |
|---|---|
| Ordinal direction regresses (axis 0 slowest) | `two_axes_place_cells_with_axis_zero_fastest` + oracle cell pairs |
| Measures folded back into cells | `measures_on_an_axis_are_tuple_members` asserts the tuple member and 4 cells |
| Hand-built `RelPlan`/`Cellset` tests miss the new fields | `plan()` helper sets `axis_measure_position`/`slicer_members`; compiler catches the rest |
| Slicer measure silently ignored | `slicer_measure_selects_the_measure` asserts `measure_columns` |
| A 200 OK is mistaken for correctness | Spec requires the oracle diff, not a status code |
| Rebuilding while the user's server runs | Stop the process first; restart via the documented batch |

---

## 6. Rollback

Revert `crates/rolap-ir/src/{lower,rel,lib}.rs`,
`crates/rolap-xmla/src/{cellset,mddataset,audit}.rs`, the snapshot updates and
the two corpus registrations. The corpus `.mdx` files can stay: they document
the statements Excel sends and are harmless when unregistered.

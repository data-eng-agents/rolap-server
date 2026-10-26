# Phase 3 T4 — MDDataSet parity work log

Status: **the whole `compat_*` corpus is green** — normalized byte-for-byte
parity with eMondrian except numeric `<Value>` payloads (compared within
double precision, §10) and one deliberately parked case where eMondrian's
own answer is corrupt (§"The one case that must stay parked").

## What `compat_basic_measure_on_columns` actually showed

Running the same MDX (`SELECT {[Measures].[Unit Sales]} ON COLUMNS,
{[Time].[1997].Children} ON ROWS FROM [Sales]`) against eMondrian (the
oracle) and rolap-server and diffing the **normalized** SOAP bodies gave
four distinct gaps. They are ordered here by "must fix first".

### 1. Axis tuple shape (semantic, blocks every case) ✅

eMondrian emits **one `<Member>` per hierarchy per tuple**, carrying the
*whole member path*:

```xml
<Member Hierarchy="[Time]">
  <UName>[Time].[1997].[Q1]</UName>
  <Caption>Q1</Caption>
  <LName>[Time].[Quarter]</LName>
  <LNum>2</LNum>
  <DisplayInfo>3</DisplayInfo>
</Member>
```

rolap-server emitted **one `<Member>` per level column**, so an axis with
`[the_year, quarter]` became two nested members with paths that stopped at
one segment (`[Time].[1997]`, `[Time].[Q1]`) and `LName` of
`[Time].Level0` / `[Time].Level1`.

Fix: `RelPlan` gains per-axis column metadata (`AxisColumnMeta`:
hierarchy + MDX level name) so `cellset::materialize` can group that
hierarchy's columns into a single member. `LNum` is the count of path
segments; `LName` is the deepest level's `[Hierarchy].[Level Name]`.

### 2. Empty axis members are missing (semantic) ✅

The ClickHouse fixture has Q1/Q2 sales and **no Q3 rows**. eMondrian
enumerates the axis from the **dimension table** (`time_by_day` has Q3)
and renders Q3 as an empty cell:

```xml
<Cell CellOrdinal="2"><FmtValue/></Cell>
```

rolap-server's `GROUP BY` only produced groups that exist in the fact
table, so Q3 never appeared and the cell layout was short by one tuple.

Fix (lowering): when a branch's grain, filters and slicer all live in a
*single* dimension `D`, the plan is built as

```text
Aggregate(group_by = axis cols, measures)
  ← Filter(axis + slicer)            -- on D's table
    ← LeftJoin
        left:  Scan(D.table)         -- every member: Q1, Q2, Q3
        right: Scan(fact)            -- only purchased: Q1, Q2
        on:    D.key = fact.key
```

`spine_eligible` refuses that shape when it would be unsound — a slicer or
filter on another dimension, or a row-security predicate (fact-scoped
`WHERE` above a `LEFT JOIN` silently becomes an inner join, so ADR-0001
keeps the fact-driven plan). `JoinKind` in `rolap-ir` carries Inner/Left,
and `rolap-sql` renders `LEFT JOIN`.

### 3. Response formatting (byte-shape) ✅

eMondrian's MDDataSet is indented (6+ spaces per level) and carries
`<LastDataUpdate>` / `<LastSchemaUpdate>` inside `<Cube>`; ours emitted a
flat XSD block and no update tags. `HierarchyInfo` / `Member`
`Hierarchy` attributes keep their brackets (`[Measures]`, `[Time]`), and
the prop element names are per-hierarchy (`[Time].[MEMBER_UNIQUE_NAME]`).
The SOAP envelope also always carries an (empty) `<SOAP-ENV:Header>`.

Also byte-shape: `mddataset::encode` already terminates `<root>` with a
newline, so `soap::execute_response` must not add one of its own — it did,
and the resulting blank line before `</return>` was the *last* difference
left in the whole response. Pinned by
`execute_response_does_not_double_the_root_newline`.

### 4. `DisplayInfo` (hint, not data) — decided: redact ✅

eMondrian's value packs the member's child count in the low bits plus a
`0x20000` flag. The flag is **not** a property of the data: the same member
is emitted as `3` in one tuple and `131075` in another tuple of the *same*
response (`compat_basic_measure_on_columns` shows Q1 as `3`, then Q1 as
`131075` in the crossjoin snapshot). It tracks whether Mondrian's member
cache had been populated when that tuple was written, so reproducing it
would mean reproducing Mondrian's evaluation order and internal cache
state. Excel uses it only to decide whether to draw an expand affordance;
it never contributes to a value.

Decision: `normalize_xmla_response` redacts the attribute-less member form
(`<DisplayInfo>3</DisplayInfo>` → `<DisplayInfo>REDACTED</DisplayInfo>`)
while leaving the `OlapInfo` declarations
(`<DisplayInfo name="[Time].[DISPLAY_INFO]" type="xsd:unsignedInt"/>`)
intact. We emit `0` for every member, which is honest: the server has no
drill-down state to advertise. Two unit tests in
`crates/rolap-test-harness/tests/common/mod.rs` pin the split.

### 5. Empty cell must be *empty*, not zero ✅

`LEFT JOIN` alone was not enough. ClickHouse fills the unmatched right-side
columns with **default values** (`0` for Int) unless `join_use_nulls` is
on, so Q3 came back as `sum = 0` and rendered
`<Value xsi:type="xsd:double">0</Value>`, which Excel would show as a real
zero rather than a blank.

Fix: `rolap-sql` appends `SETTINGS join_use_nulls = 1` for ClickHouse
when the plan contains an outer join (`has_outer_join`). DuckDB is already
standard here and gets nothing. Then `read_f64` sees a null and
`mddataset` emits eMondrian's `<FmtValue/>` shape. Verified against
ClickHouse 26.8: with the setting, the unmatched row yields `NULL`; without
it, `0`.

## T4e — the remaining corpus cases

Un-ignoring `compat_*` one at a time (the corpus-driven rule from
`docs/TESTING.md §2`) surfaced five more gaps that a single-measure,
single-hierarchy query could not show. All five are fixed.

### 6. A crossjoin axis spans more than one hierarchy ✅

`Axis` carried a single `hierarchy: String`, so
`CrossJoin({[Product].[Product Family].Members}, {[Time].[…]}) ON ROWS`
declared one `<HierarchyInfo>` for an axis that has two. Because the axis
name fell back to the first *column*, Excel's field list showed
`[foodmart.product.product_family]` where eMondrian emits `[Product]`.

Fix: `Axis.hierarchies: Vec<String>` — one entry per hierarchy, in tuple
order, deduplicated from `RelPlan::axis_column_meta` (which already knew the
MDX identity of every axis column). `mddataset::encode_axis_info` emits one
`<HierarchyInfo>` per entry.

### 7. `Project` above `Aggregate` referenced measure aliases ✅

A calculated member lowers to

```text
Project [(Store Sales - Store Cost) AS Profit]
  Aggregate measures [sum(store_sales) AS Store Sales, sum(store_cost) AS Store Cost]
```

and the flat compiler turned that into

```sql
SELECT sum(store_sales) AS "Store Sales", sum(store_cost) AS "Store Cost",
       ("Store Sales" - "Store Cost") AS "Profit"
```

ClickHouse rejects it (`Unknown expression identifier 'Store Sales'`): a
SELECT-list alias is not in scope for a sibling expression. `Select` now
keeps the project expressions as IR and `render_project_expr` substitutes a
`Column` naming a measure with that measure's rendered aggregate SQL. The
same SQL works on DuckDB, which is why the substitution is done at compile
time rather than relying on per-engine alias scoping.

### 8. `Sort` was applied and then thrown away ✅

`TopCount(…, 10, [Measures].[Store Sales])` lowers to
`Limit 10 → Sort(Store Sales DESC) → Aggregate`, and `rolap-sql` folds that
into `ORDER BY "Store Sales" DESC LIMIT 10`. `cellset::materialize` then
**re-sorted the rows by axis value** to get axis0-fastest cell ordinals —
which silently turned the TopCount into "the same members, alphabetically".

Fix: `materialize` only re-sorts when the plan does not order its own rows
(`plan_orders_rows`: a `Sort` on the top spine, above or below the `Limit`).
An explicit `ORDER BY` *is* the axis order.

Verified against ClickHouse: the correct answer for this corpus case is
`TV LED 42inch 1499.97`, `Berries Organic 500g 49.9`,
`Coffee Ground 1kg 38.97`, `Shampoo Herbal 400ml 34.95`,
`Bagels Plain 6ct 34.9` — five product names, descending.

### 9. Measure format strings (`FORMATTED_VALUE`) ✅

`<FmtValue>` was the raw double. eMondrian formats it with the measure's
`formatString`: `#,###` for Unit Sales / Customer Count, `#,###.00` for
Store Sales / Store Cost, so `1499.97` renders `1,499.97` and `752`
renders `752.00`. The first compat case passed only because `16` looks
identical either way.

Added end to end: `Measure::format_string` (schema) →
`RelPlan::measure_formats` (per measure column, with Mondrian's rule that a
calculated member with no declared format inherits the first measure its
expression references) → `mddataset::format_measure` (grouping, fixed
decimals, `%`) → `FmtValue`. `MDSCHEMA_MEASURES` now reports
`DEFAULT_FORMAT_STRING` too, which is what Excel reads when it builds the
pivot cache.

Also fixed while here: one `<Cell>` per measure value. Three measures on
COLUMNS were being emitted as **one** `<Cell>` with three `<Value>`
children instead of cell ordinals 0, 1, 2.

### 10. Numeric cells compare within double precision ✅

`compat_calculated_member_profit` differed in exactly one byte range:
`<Value>334.8399999999999</Value>` (eMondrian) versus `334.84` (ours).
ClickHouse sums `store_sales` as an exact `Decimal`; Mondrian sums it as a
Java `double` and only then subtracts. `FORMATTED_VALUE` is `334.84` on both
sides — which is what a client shows — so `normalize_cell_values` canonicalizes
numeric `<Value>` payloads to six decimals and every other byte still
compares exactly. The alternative (casting the aggregate to `Float64` to
imitate Java) would trade exact money arithmetic for byte parity with a
rounding artifact.

## The one case that must stay parked

`compat_topcount_products` is `compat_mdx_pending!`, not because rolap-server
is incomplete, but because **eMondrian's answer is wrong**:

| | eMondrian | rolap-server |
|---|---|---|
| tuples | 10 | 5 |
| shape | five `[Product].[Driven]…` paths plus five `[Product].[1499.97].[Non-Consumable]…` paths | five correct paths |
| cells | five empty, five correct | five correct |

The fixture has exactly five distinct `product_name` values
(`SELECT count(DISTINCT product_name) FROM foodmart.product` → 5), so a
`TopCount(…, 10, …)` can only return five tuples. Matching eMondrian here
would mean reproducing its duplicate-member / measure-as-key bug, which no
client benefits from. The generator is documented in the macro's `#[ignore]`
reason so it cannot be "fixed" by accident later.

## Order of work

1. T4a: items 1 + 3 (member shape + formatting) — done.
2. T4b: item 2 (dimension-table axis spine + LEFT JOIN) — done.
3. T4c: item 4 (DisplayInfo redaction) — done.
4. T4d: item 5 (`join_use_nulls`) — done.
5. T4e: items 6–10, `compat_crossjoin_year_product`,
   `compat_calculated_member_profit` enabled — done.
6. `compat_topcount_products` remains parked (see above); the rest of the
   corpus is green.

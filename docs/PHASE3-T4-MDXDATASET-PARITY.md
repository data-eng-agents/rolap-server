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

## T4f — the Excel pivot-cache refresh statement

Dragging a dimension field onto a PivotTable sends exactly one statement, and it
exercises four things a single-measure corpus case cannot. It is now the corpus
case `test-workspace/tests/mdx/04-functions/hierarchize-addcalculatedmembers.mdx`:

```
SELECT NON EMPTY Hierarchize(AddCalculatedMembers({DrilldownLevel({[Product].[All Products]})}))
DIMENSION PROPERTIES PARENT_UNIQUE_NAME ON COLUMNS FROM [Sales]
CELL PROPERTIES VALUE, FORMAT_STRING, LANGUAGE, BACK_COLOR, FORE_COLOR, FONT_FLAGS
```

The oracle capture for that statement (eMondrian, 12982 bytes, 2026-11-07) is
the reference; each item below is what our answer had to be changed into.

### 11. The parse itself

Three grammar gaps surfaced, in this order:

- `FormatString` is a **keyword** token (so `WITH MEMBER … FORMAT_STRING =
  '…'` can be parsed), so `CELL PROPERTIES … FORMAT_STRING …` lexed into
  something the parser rejected and the whole query failed with
  `Failed to parse MDX: … Hierarchize`. Cell/dimension property names now accept
  identifiers *and* the keyword tokens that spell property names
  (`parser::property_name`); a property name is not a reason to fail the query.
- `DrilldownLevel` accepted only the two-argument form. The one-argument form
  drills one level below every member's own level.
- `Hierarchize` and `AddCalculatedMembers` had no production at all. Both are
  identity wrappers in this schema (no calculated members exist, and the sets
  are already hierarchical): `SetExpression::Identity { function, set }`.

### 12. `DrilldownLevel({[Product].[All Products]})` must include the parent

`{[Product].[All Products]}` resolves to a `Tuple` (set literals collapse that
way) that carries no dimension of its own. Two consequences, both of which the
one-argument drilldown has to handle:

- the target level is computed by `Resolver::next_level_name` from the *resolved*
  set (depth `-1` is the `(All)` level, so `next = depth + 1` is the first real
  level), with `drill_dimension`/`drill_hierarchy`/`drill_depth` deriving the
  dimension, hierarchy and depth through those collapsed tuples;
- lowering then has to read the collapsed tuple as a **union** rather than a
  cross product, or the `(All)` branch is silently crossed away. `child_dim` is
  recursive for exactly this reason: a `Tuple` that owns no dimension takes the
  one dimension all of its children agree on.

The answer is the `(All)` tuple first, then the level-1 members — the shape
`materialize` renders as `Member::all(hierarchy)` for a row whose path for the
axis's only hierarchy is empty.

### 13. `DIMENSION PROPERTIES PARENT_UNIQUE_NAME`

Read positionally, exactly like a rowset schema (item 3 of this document):

- declared in `HierarchyInfo` **after** `DisplayInfo` — the oracle capture puts
  `[Product].[PARENT_UNIQUE_NAME]` last, and `Asc`/`Desktop` readers take the
  Nth property from the Nth slot;
- carried on every member that has a parent. A level-1 member's parent is the
  hierarchy's `(All)` member; the `(All)` member itself has none and omits the
  element.

Plumbed end to end: `AxisSpec.dimension_properties` (MDX) → `Axis.
dimension_properties` (OLAP IR) → `RelPlan::axis_properties` (plan) →
`Axis::properties` (cellset) → `requests_parent` (encoder).

### 14. `CELL PROPERTIES` — and a query that names no measure

`CellInfo` declares the properties the client asked for, in the order it asked
(`VALUE`, `FORMAT_STRING`, `LANGUAGE`, `BACK_COLOR`, `FORE_COLOR`, `FONT_FLAGS`),
and only three are materialized per cell: `<Value xsi:type="xsd:double">`,
`<FormatString>` — the measure's number format, *not* the formatted value — and
`<FontFlags>0</FontFlags>`. `Language`/`Back_COLOR`/`ForeColor` stay
declared-only. With no `CELL PROPERTIES` clause the answer is Mondrian's own
default, `VALUE` + `FORMATTED_VALUE`, which is what the rest of the corpus was
captured against.

The same statement names **no measure on any axis**, which is legal MDX: the
query evaluates the cube's default measure. `Cube::default_measure` is the first
aggregatable measure (a calculated one is skipped — it derives from the others),
and `lower()` falls back to it when no axis names one. Before that fallback the
answer had correct tuples and an empty `<CellData>`, which renders as a pivot
with rows and no numbers.

`DisplayInfo` stays `0` as decided in item 4.

## T4g — the second measure: tuple space must equal cell count

Adding `[Measures].[Store Sales]` beside `[Measures].[Unit Sales]` crashed Excel
while every captured response was **HTTP 200 with a well-formed SOAP body**.
That is the whole difficulty of this section: MSOLAP reads the `MDDataSet`
positionally and rejects a cellset whose tuple space and cell count disagree,
without saying so in the HTTP status. The failing statement is now the corpus
case `test-workspace/tests/mdx/02-dimensions/crossjoin-measures.mdx`; the
oracle capture is `%TEMP%\x-crash3-ref.xml`.

| Part | eMondrian | Ours before the fix |
|---|---|---|
| `HierarchyInfo` on axis 0 | `[Time]`, `[Measures]` | `[Time]` |
| Axis 0 tuples | 4 × (Time + Measures) | 2 × (Time only) |
| Axis 1 tuples | 4 (each product once) | 12 (product repeated per time row) |
| `<Cell>` count | 16 | 24 |

### 15.1 Distinct tuples, not consecutive ones

`build_axes` deduped only *adjacent* identical tuples. With one axis that looks
correct; with two, each outer tuple repeats once per row of the other axis.
It now keeps the distinct hierarchy-value combinations in first-seen order.

### 15.2 Ordinals: axis 0 varies fastest

`CellOrdinal` was assigned in SQL row order, which makes axis 0 the slowest —
the opposite of the MDDataSet contract. The slicer capture settles the
direction: two time tuples × four product tuples produce
`31,31,3,3,20,20,8,8`, equal in pairs, i.e. axis 0 changes fastest.
`build_cells` allocates the dense mixed-radix space over the axis tuples and
places each row's values by index. A combination the query did not return stays
an empty cell with no `<Value>`, so it never shifts a later ordinal, and the
cell count equals the product of the tuple counts.

### 15.3 A measures set is a tuple member

The measures leg was dropped from the tuple while its values were still
multiplied into the cells — the 2×12 tuple space with 12 cells that Excel
crashed on. `RelPlan::axis_measure_position[i]` now records where `[Measures]`
sits in axis `i`'s tuple (`Some` exactly when that axis names a measures set),
and `expand_measures` emits the corresponding measure member per tuple:
`LName = [Measures].[MeasuresLevel]`, `LNum = 0`, `DisplayInfo = 0`, no
`PARENT_UNIQUE_NAME`. `Cell { value, measure }` replaces
`Vec<Option<f64>>`, so a cell's number format comes from its own measure.

### 15.4 The slicer axis

`WHERE ([Measures].[Unit Sales])` used to produce no `SlicerAxis` and to leave
the measure unselected. `lower()` now collects `WHERE` members into
`RelPlan::slicer_members` (hierarchy, unique name, caption, level name, level
number) in client order; `build_slicer` turns them into one `SlicerAxis` tuple
and `AxesInfo` declares its hierarchy. Without a `WHERE`, `AxesInfo` still
carries an empty `<AxisInfo name="SlicerAxis"/>` and `Axes` carries no element.
A `WHERE` measure also **selects** the measure: `measure_columns` is exactly
`[X]`, and the cells carry its values rather than the cube default's. The case
is `test-workspace/tests/mdx/03-filters/where-measure.mdx`.

### 15.5 What a live replay must show

`execute-probe.ps1` writes both answers (`-Name crash3` →
`%TEMP%\crash3-ref.xml` and `%TEMP%\crash3-ours.xml`); compare
`HierarchyInfo`, tuple counts per axis, member order and `<Cell>` count. A 200
OK is not evidence of parity. The Excel gate is the user's: Brand on Rows,
Unit Sales **and** Store Sales in Values, and no retry storm in
`~/OlapAssistant/logs/app.log.<date>`.

Replayed 2026-11-09 against the live stack (eMondrian healthy, `rolap-server`
on `:8081`). The **cellset contract holds**: axis 0 is
`[Time].[All Times]`/`[Time].[1997]` crossed with
`[Measures].[Unit Sales]`/`[Measures].[Store Sales]` (4 tuples), each tuple
carries both members, and the cell count is exactly the product of the axis
tuple counts (4 × 6 = 24 with `<Value>` on every ordinal). The slicer replay
also holds: one `SlicerAxis` tuple carrying `[Measures].[Store Sales]`,
declared in `AxesInfo`, and the cells are Store Sales
(`1658.69, 49.9, 34.9, 34.95, 1499.97, 38.97`).

The **remaining difference is the drilled level, not the cellset**. eMondrian's
FoodMart schema has `Product Family → Department → Category → Brand`, so
`DrilldownLevel({[Product].[All Products]})` yields
`Drink`/`Food`/`Non-Consumable` (4 axis tuples, 16 cells). This repository's
`schemas/examples/foodmart_cube.yaml` now declares FoodMart's real six-level
Product hierarchy (`Product Family → Department → Category → Subcategory → Brand
→ Product Name`; all columns exist in `foodmart.product` on the test cluster),
so `compat_crossjoin_year_product` resolves and passes. The level count differs
from eMondrian's capture (six vs four below `(All)`) because our model mirrors
the warehouse's actual grain rather than eMondrian's compressed one; that is a
deliberate model choice, not a cellset defect. Shape parity at the cellset
level holds: tuple counts per axis, member order, `<Cell>` count, and ordinal
assignment all match the oracle for the same statement shape.

### 15.6 A second hierarchy on an axis, and the Values columns

Dragging a second field into Rows (`Brand`, then `Year`) brought back the same
null-column failure through a different door, and the first fix then exposed a
second, independent defect in the Values columns.

**An empty group path is the hierarchy's `(All)` member — always.** Excel's
two-drilldown statement is
`CrossJoin(Hierarchize(AddCalculatedMembers({DrilldownLevel({[Product].[All
Products]})})), Hierarchize(AddCalculatedMembers({DrilldownLevel({[Time].[All
Times]})})))`. The row that groups nothing on Product still names a member of
Product — its root — and the oracle emits exactly that
(`[Product].[All Products]` + `[Time].[All Times]`). The server instead emitted
a **blank** member for the empty leg, with an unbracketed `Hierarchy="Time"`
that bound to no `<HierarchyInfo>`. MSOLAP reports the consequences as
"the schema of the store declared that a column never contain null values, but
a null value was specified", names no rowset, and drops the connection. A
single-hierarchy axis never showed it because `all_when_empty` chose `(All)`
when `hierarchies.len() == 1`; the second hierarchy took that branch away.

The rule is therefore not conditional on the axis width: `member_from_path`
returns `Member::all(dimension)` for an empty path, `Member::empty` brackets the
hierarchy it carries, and `encode_member` brackets `Hierarchy` so a member can
never name a hierarchy that no `HierarchyInfo` declares. Pinned by
`cellset::tests::every_all_member_of_a_crossjoin_is_named_not_blank`.

**Axis order is the MDX CrossJoin order, not first-seen order.** Deriving the
axis columns from the first branch that mentioned them put the `(All)` branch
first, so the axis declared `[Time]` before `[Product]` for a statement whose
CrossJoin says Product then Time. `union_group_cols` now takes the widest
branch's columns first and appends only the narrower branch's extra ones.

**A measures-only axis gives each measure its own cell.** With
`{[Measures].[Store Sales], [Measures].[Unit Sales], [Measures].[Avg Store
Sales]} ON COLUMNS` the axis has no group columns, so every row maps to the same
*empty* hierarchy tuple and only the measure index distinguishes the axis
tuples. `build_axes` built `tuple_index` as one entry per measure (`[[0],[1],
[2]]`) although it is keyed by hierarchy tuple, so `build_cells` read `[0]` for
every measure, wrote ordinal 0 three times and kept the last — one populated
Values column, carrying **Avg Store Sales** under the *Store Sales* header, the
other two empty. It is a single entry whose values are the measure tuple
indexes: `[[0, 1, 2]]`. Pinned by
`cellset::tests::measures_only_axis_gives_each_measure_its_own_cell`, which is
also the cheapest reproduction of the live symptom.

**`MDSCHEMA_PROPERTIES` honours `PROPERTY_TYPE`.** Excel asks once per hierarchy
with `PROPERTY_TYPE=1` (`MD_PROPERTY_TYPE_MEMBER`) and once with type 2 (cell
properties). The intrinsic list this server reports is type 2 only, so the
type-1 request and an unrestricted request are **empty** rowsets — which is what
eMondrian answers. Returning the 16 rows regardless handed a client that asked
for member properties a set of cell properties it cannot bind.

Verified after rebuild on the exact statements from `app.log.2026-11-09`: the
two-drilldown crossjoin answers 12 tuples with zero blank members, and the
three-measure statement answers 36 cells with all 36 valued
(`0=1658.69`, `1=31`, `2=829.34` — Store Sales, Unit Sales, Avg). `AxesInfo` and
`CellInfo` remain byte-identical to the oracle.

## T4h — the full-corpus pass (2026-11-13)

Every seed in `test-workspace/tests/mdx/` was promoted to a `compat_*` case and
run against eMondrian and `rolap-server` together. Live baseline: **43 passed,
0 failed, 4 ignored**. Six real defects came out of it, all fixed:

| # | What was wrong | Fix |
|---|---|---|
| H1 | every cell carried one measure's `FormatString` — the axis's measure, not its own | per-measure `format_string` in the schema (Unit Sales `#,###`, Store Sales / Store Cost `#,###.00`), captured from eMondrian's `MDSCHEMA_MEASURES` |
| H2 | a query naming no measure answered with the first one (Store Sales) instead of the cube's default (Unit Sales) | `Cube::default_measure` — Mondrian's `defaultMeasure` attribute, honoured by `default_measure()` |
| H3 | `DrilldownLevel(set, level)` turned parents into their children | only members **at** the named level drill; the oracle returns the rest unchanged |
| H4 | a mixed-level union sorted its parent row first (NULLs sort first) | axis tuples follow the per-hierarchy **branch** order (`row_sort_key`), values only inside a branch |
| H5 | a crossjoin of two drilled hierarchies grouped the axis by branch instead of nesting | the same key: for each member of the first hierarchy, every member of the second |
| H6 | `WHERE [Store].[Store Country].[USA]` could not resolve at all | the `Store` dimension in the example cube (Country → State → City → Name); `foodmart.store` and `sales_fact_1997.store_id` already existed |

H3 deserves emphasis because the *previous* behaviour looked right: it is the
shape Mondrian documents, and it is what a reader of the MDX spec expects. The
oracle's answer for
`DrilldownLevel({[Product].[Product Family].Members}, [Product].[Product Department])`
is the three Product Family members themselves — so the corpus case compares
member counts, and matching the spec instead of the oracle would have "fixed" a
passing query into a failing one.

Two cases are parked with the reasons the runs produced, never silenced:

- `compat_where_country_usa` — the slicer's fact-side filter is an INNER JOIN,
  so a member whose data the slicer excludes loses its **tuple** (Q3 has no USA
  sales: eMondrian enumerates it with an empty cell). Fixing it means
  generating the axis members from the model and joining the facts left of
  them, which is a design change rather than a patch.
- `compat_order` — the oracle does not order by the measure it was given
  (`Order(..., [Store Sales], DESC)`'s tail runs 34.95, 49.9, 34.9, 38.97), so
  matching it would mean matching a Mondrian anomaly.

The examples were also wrong: `scripts/test-examples.ps1` and `Query.vue`
named `[FoodMartSales]` while the loaded cube is `[Sales]`, so all three
shipped examples faulted with "unknown cube". That is the failure mode this
corpus exists to catch — the app and the model drifting apart silently.



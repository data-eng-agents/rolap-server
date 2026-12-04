in XLTables site we have these docs - analyze them carefully and tell me what can we add to our repo and with what  pricing plan :`ta

Self-service analytics on big data — governed by IT, loved by users.
XLTable is an XMLA-compatible OLAP semantic layer for ClickHouse, Snowflake, BigQuery, Databricks, StarRocks, Trino, Greenplum, and DuckDB. Define your metrics once, under IT control with fine-grained access — then let thousands of users explore them in Excel PivotTables or ask questions in plain language through AI. No SQL for end users. No data copies. Deploys inside your perimeter.

Request a demo
Coming from SSAS? See how →
Download XLTable Desktop — free
Try the live demo →
Coming from Microsoft Analysis Services? XLTable is a drop-in replacement. Keep Excel. Bring your warehouse — or we'll set one up.

SELECT region, quarter, SUM(sales_amount)
2.0B rows
·
ClickHouse
·
0.3s

Excel PivotTable · live over XMLA
no data copies · on-prem

The Reality

Your users end up in Excel anyway
You rolled out dashboards. You bought licenses, ran trainings, built self-service portals. And still — every report ends its life as an Excel export on someone's desktop.

That's not a failure of your team. It's how people actually work. XLTable stops fighting it: instead of pulling users out of Excel, it connects Excel — live — to the big data in your warehouse, through one governed semantic layer.

Excel becomes the front end. Your warehouse stays the single source of truth.

Semantic Layer

What is XLTable?
XLTable is an XMLA-compatible OLAP semantic layer built for modern data warehouses. It exposes your data through the XMLA protocol, so Excel sees it as a familiar OLAP cube: MDX queries, PivotTables, hierarchies — everything works as expected. Define your metrics and dimensions once in the semantic layer, and users explore them freely. No SQL for end users, no data duplication. Backends include ClickHouse, Snowflake, BigQuery, Databricks, StarRocks, Trino, Greenplum, and DuckDB. Coming from Microsoft Analysis Services? XLTable is a drop-in replacement.

Three Interfaces

One model, three ways to explore
Excel · main interface

Excel for business users
Native PivotTables over XMLA. Drag-and-drop, no SQL, no retraining. Excel connects like it would to Analysis Services — but the data lives in your warehouse.

Browser · new

A pivot table in the browser
The same cubes as a pivot table on a web page — nothing to install, so it works on macOS too. It looks and behaves like an Excel PivotTable: the field list, drag-and-drop areas, hierarchies, subtotals and filters. Save a report on the server and share it by link — everyone who opens it sees the data their own access rights allow.

AI

AI for questions
Ask your data in plain language. XLTable ships an MCP server that connects Claude and other AI assistants straight to your cubes. The assistant sees what you're doing in Excel — same session, one continuous analysis. And because all three interfaces read the same semantic layer, the numbers always agree: ask the chat for Q4 margin and you'll get the exact figure your PivotTable shows.

Excel · Margin % · Q4
Excel PivotTable showing Margin % for 2025 Q4 = 24.28%
Browser · same cube
Pivot table in the browser showing Margin % for 2025 Q4 = 24.28%
Row Labels	Margin %
2025 Q4	24.28%
Grand Total	24.28%
AI chat · same cube
AI chat answering “What was Q4 margin?” with the same 24.28% from the same cube
= 24.28% One semantic layer — Excel, the browser and AI answer with the same number.

BI tools · server edition

Your BI tool reads the same cubes
The SQL endpoint speaks the PostgreSQL protocol: a BI tool with a PostgreSQL driver connects to XLTable as to a regular PostgreSQL database and sees each cube as a table — hierarchy levels and measures are columns. A SELECT … GROUP BY becomes a query to the cube, with the same users, roles, row-level security and cache as Excel, the browser and AI. Raw SQL never reaches the warehouse. Tested with DataLens and DBeaver. A licensed feature of the server edition; not part of XLTable Desktop.

SQL endpoint in the documentation →
In the Browser · New

The pivot table your Excel users already know — in the browser
Next to Excel, the same cubes open as a pivot table on a web page of the XLTable server. Nothing is installed on the user's machine, and nobody has to learn a new tool.

Works like Excel. The field list on the right, four areas — Filters, Columns, Rows, Values — with drag-and-drop, hierarchies that expand and collapse, subtotals, sorting and report filters.
Reports shared by link. A report is saved on the server and opened by its link. Everyone who opens it sees the data their own access rights allow.
Same engine, same numbers. The same roles, row-level security and query cache as Excel. A layout in the browser sends the same SQL Excel sends for it, so the numbers match.
Back to Excel in one click. Download the table as an Excel workbook, laid out as it is on the screen.
Web pivot table in the documentation →
XLTable pivot table in the browser: sales by model and region with the PivotTable Fields list and the Filters, Columns, Rows and Values areas
Pivot table in the browser
same cube · same access rights
For Engineers

A semantic layer engineers actually want
Semantic layer as code
Cube definitions are plain SQL files. Keep them in Git, review changes in pull requests, deploy through the CI/CD flow your team already uses. No black-box UI — your semantic layer lives in the repo.

AI-authored models
Don't just query the layer with AI — build it with AI. XLTable generates cube definitions from your tables automatically, so you go from raw schema to a working model in minutes, then refine it in Git like any other code.

Architecture

How XLTable works
XLTable sits between Excel, the browser and AI assistants and your analytical databases, translating every request into SQL and returning aggregated results from one semantic layer.

01
Define data sources. Connect ClickHouse, Snowflake, BigQuery, Databricks, StarRocks, Trino, Greenplum, DuckDB or other SQL engines.
02
Model measures & dimensions. Use SQL to define cubes.
03
Connect your tools. Excel via XMLA with no plugins, the browser pivot over HTTP with nothing to install, AI assistants via MCP, BI tools via the SQL endpoint.
04
Explore. Drag-and-drop in PivotTables or the browser, or just ask in plain language; XLTable handles SQL.
Data Flow


Excel

XMLA

Web

HTTP

AI

MCP

XLTable
XLTable
SQL
⇄
ClickHouse
ClickHouse
Excel
SELECT {[Measures].[Sales Amount]} ON 0, [Region].Members ON 1 FROM [Sales]
Web
Rows: Region · Values: Sales Amount
AI
"What are sales by region?"
SQL
SELECT region, SUM(sales_amount) FROM sales GROUP BY region
Capabilities

Features & benefits
Excel-native analytics
Users stay in Excel. No retraining.

Big Data backends
ClickHouse, Snowflake, BigQuery, Databricks, StarRocks, Trino, Greenplum, DuckDB and others.

No SQL for end users
Model once; explore everywhere.

XMLA compatible
Works like Microsoft Analysis Services.

Flexible cube modeling
Define measures, hierarchies, and attributes.

Secure by design
Keep data inside your infrastructure.

Multiple measure groups, hierarchies, and dimensions
Combine multiple fact and reference tables into a unified analytical model.

LDAP / Active Directory integration
Manage authorization through enterprise AD groups with seamless role mapping.

Fine-grained access control
Restrict user access to specific measures, dimensions, or individual members.

Backends

Supported databases
Any SQL backend that supports aggregation can be used as a data source.

ClickHouse
ClickHouse

Snowflake

BigQuery

Databricks
Databricks

StarRocks
StarRocks

Trino
Trino

Greenplum
Greenplum

DuckDB
DuckDB

or XLTable Engine — StarRocks set up by us →

XLTable Engine

No warehouse yet? We'll set one up.
XLTable runs on your warehouse — ClickHouse, Greenplum, BigQuery, Snowflake and more. If you don't have one, XLTable Engine is StarRocks, turnkey: we install it next to XLTable, load your data from SQL Server, PostgreSQL or ERP on a schedule, set up materialized views for your cubes and support it.

One package — XLTable and a tuned StarRocks, installed and supported by one team.
Scheduled loads — from SQL Server, PostgreSQL and ERP, like SSAS processing.
Open engine — StarRocks, Apache 2.0: no lock-in to a proprietary store.
Replacing SSAS? See how
Ask about XLTable Engine
Load path

SQL Server
PostgreSQL
ERP
SCHEDULED LOADS
↓
StarRocks

XLTable Engine · materialized views

SQL
⇅

XLTable

XMLA · HTTP · MCP
⇅
Excel
Web
AI
Deployment & Security

Built for corporate and banking environments
Your data never leaves.
XLTable pushes queries down to your warehouse — it keeps no extracts or in-memory copies of its own, and no data is shipped to anyone's cloud. Deploy on-premises or fully air-gapped. Even the AI interface can run on locally hosted models — no cloud APIs required.

Self-service, governed.
Fine-grained access control down to rows and members, LDAP / Active Directory integration, one set of metric definitions for everyone. Users get freedom; IT keeps control.

Light footprint.
One service in front of your warehouse — live in a day, not a six-month rollout. No cube storage layer, no heavy infrastructure to babysit.

Licensing

Pricing
Per user, billed annually. Prices in USD for international customers; updates and support are included for the term of the license.

Kazakhstan and CIS: separate price list in local currency — request a quote.

XLTable Desktop

Free
Excel PivotTables, a pivot table in the browser and AI chat over your warehouse, on your own machine.

Single user, runs locally
AI chat over your data (MCP) included
Pivot table in the browser included
Unlimited data sources
Cube files work unchanged on the server
Email support
Download
Server Evaluation

Free
for 90 days
10 users · all features

The full XLTable Server on your own machine, for your team. No demo call needed.

10 named users for 90 days
Excel PivotTables over XMLA
Web pivot table included
MCP for AI assistants included
Active Directory sign-in and roles
Open documentation, answers in Telegram
Get Server Evaluation
Popular
Business

$30
per user / month
billed annually · from 50 users, $18,000 / year

Production-grade deployment for a department or a company.

From 50 users, one price per user
Unlimited data sources
Dev + prod environments
LDAP / AD + single sign-on
Priority support with SLA
MCP for AI assistants: optional add-on
Web pivot table: optional add-on
Request quote
Enterprise

Contact us
Hundreds to thousands of users across the company.

Volume discounts per user
Large deployments: per-server licensing, unlimited users
Multiple environments
Dedicated support + SLA
MCP for AI assistants included
Web pivot table included
Get in touch
All plans: on-premises or in your own cloud, air-gapped deployments supported. Perpetual licenses available on request.

Server Evaluation is for evaluation use. After 90 days the server stops answering queries until a paid license is uploaded.

How XLTable compares with SSAS, Power BI, Cube and others →

Customers

What our customers say
"Before XLTable, our users hit serious limits working with large datasets in Excel. XLTable let us connect Excel directly to ClickHouse — no data duplication, no change to the familiar Pivot Table experience. We cut total cost of ownership by eliminating extra servers and simplifying development for analysts. Deployment took one working day with no lengthy training. The ClickHouse integration removes the need for additional BI servers, and the vendor support has been responsive and practical — exactly what you want when rolling out new tooling."
Lenta
Stanislav Vilkov

Head of Analytics Tools · Lenta

Read the full case study →
Resources

Documentation
Full documentation is available on Read the Docs, including installation, configuration, cube modeling, and Excel integration.

• Installation & deployment
• Data source configuration
• Cube modeling (measures & dimensions)
• Jinja templates
• Security & permissions
Open Documentation
Read the white paper
Blog

Latest articles
All articles →
Last Year, Share of Total, Stock at a Date: One Line Each in an XLTable Cube
Year over year, percent of total and closing stock as one tag on the measure line, in Excel PivotTables on BigQuery, StarRocks and six more databases.

Nov 23, 2026
•
9 min read
A Semantic Layer That Reads as SQL
Why a cube definition should be an executable SQL query, not a YAML description of one — and why that matters for your database, your team, and AI assistants.

Jul 12, 2026
•
13 min read
Contact

Ready to bring Big Data into Excel?
Contact us for a demo, integration guidance, or support.

Contact sales
Support in Telegram
BR Systems LLP

Kazakhstan, Astana, Rakhymzhan Koshkarbayev Ave. 10/1, Unit 18, Z01F7K6` and `Last Year, Share of Total, Stock at a Date: One Line Each in an XLTable Cube
Nov 23, 2026
•
9 min read
Three calculations nearly every cube needs, written as a tag on the measure line. With notes for BigQuery and StarRocks.

A cube definition with three tagged measure lines and the Excel PivotTable columns they produce

Almost every cube has the same three calculations: the measure a year ago, the share of a total, and the stock at the end of the period. They take MDX in Analysis Services, DAX in Power BI, and a second measure group or a Jinja script in a hand-written XLTable cube.

Since version 2.1.4 each of them is a tag on the measure line. The server expands the tag into the cube you would otherwise write by hand, so filters, roles, drillthrough and the cache keep working. The few exceptions are listed under Limits at the end.

Three calculations every cube needs
If you build cubes for Excel, these requests come back on every project.

The same measure a period ago. Sales next to sales last year, month by month, with a growth column.

A share of a total. A model's share of its region's sales. The numerator respects every filter in the pivot. The denominator has to ignore one dimension and respect all the others.

A value at a date. Stock, prices, headcount, account balances. Adding up thirty daily stock levels gives a number that means nothing. A month needs the stock on its last day, and a year needs the stock on December 31.

All three are easy to explain to a business user and awkward to model, because each one breaks the default rule of a pivot table: filter the rows, then aggregate them. Last year needs different rows from the ones in the cell. A share needs fewer filters in the denominator. Stock needs a different aggregation along one dimension only.

Before and after: "last year"
An XLTable cube is SQL with comment tags. Written by hand, "last year" is a second measure group that repeats every join, plus a Jinja script that shifts the date:

--olap_jinja
{{ sql_text | replace("salesly.date_sale",
     "(salesly.date_sale::date + INTERVAL `1 year`)::date::text") }}

--olap_source Sales last year
SELECT
--olap_measures
 sum(salesly.qty) as salesly_sum_qty --translation=`Sales last year Quantity`
,sum(salesly.sum) as salesly_sum_sum --translation=`Sales last year Amount`
FROM demo.Sales salesly
LEFT JOIN demo.Stores stores ON salesly.store = stores.id
LEFT JOIN demo.Models models ON salesly.model = models.id
LEFT JOIN calendar times ON salesly.date_sale = times.day_str
This form still works, and it is what the tag expands to. With the tag, the same measure is one more line in the existing group:

--olap_source Sales
SELECT
--olap_measures
 sum(sales.qty) as sales_qty    --translation=`Sales`
,sum(sales.qty) as sales_py_qty --translation=`Sales LY` --offset=`-1 year`
FROM db.sales sales
LEFT JOIN calendar times ON sales.date_sale = times.day_d
Each derived measure is still declared explicitly, on its own line, with its own name and format, the way Databricks metric views and Cube do it. Nothing appears in the field list that you did not write.

The calendar: --date
The server has to know which dimension is the calendar and what grain each level has. Mark the levels with --date (year, quarter, month, week or day):

--olap_source Dates
SELECT
--olap_dimensions
 times.year_str  as year_str  --hierarchy=`Dates` --date=`year`
,times.month_str as month_str --hierarchy=`Dates` --date=`month`
,times.day_str   as day_str   --hierarchy=`Dates` --date=`day`
FROM calendar times
A cube has one calendar. Mark every level of its hierarchy: the syntax checker warns about the ones you missed.

Previous period: --offset
The interval is <±N> year|quarter|month|week|day. With --offset=`-1 year`:

with Year = 2025 in the report filter, the measure shows 2024;
with months on rows, March 2025 shows March 2024;
a slicer by store applies to both measures.
Growth is an ordinary calculated field:

(sales_qty - sales_py_qty) / nullif(sales_py_qty, 0) as yoy --translation=`YoY %`
Excel PivotTable with the months of 2025 on rows and three columns: Sales Amount, Sales last year Amount and YoY %

An Excel PivotTable on the demo cube: each month of 2025 next to the same month of 2024.

For string dates, 52/53-week retail calendars and fiscal calendars, give the tag a key column of the calendar instead of an interval: --offset=`times.py_day`. It holds "the matching day a year ago", and what counts as matching is your decision as the cube author. The join becomes ON sales.date_sale = times.py_day.

One thing to check when you define that column: no two calendar days should point at the same day. A plain day - 1 year breaks this around leap years. February 28 and 29, 2024 both map to February 28, 2023, so that day's sales count twice in February 2024, and February 29, 2024 never shows up as last year's value for 2025. If you want calendar dates, use the interval form: it shifts the fact date, so every fact row lands on exactly one calendar day. If you want a retail comparison, 364 days back is one-to-one and keeps Monday aligned with Monday.

The same tag on BigQuery and StarRocks
The measure line does not depend on the warehouse. With the interval form, the server shifts the date with the warehouse's own function and your cube contains nothing dialect-specific. With a key column, the only dialect-specific part is one column in the calendar. Here is the 364-day retail comparison on both:

-- BigQuery
SELECT *, DATE_SUB(day_d, INTERVAL 364 DAY) AS py_day FROM db.times

-- StarRocks
SELECT *, CAST(days_sub(day_d, 364) AS DATE) AS py_day FROM db.times

-- the measure line, identical on both
,sum(sales.qty) as sales_py_qty --translation=`Sales LY` --offset=`times.py_day`
BigQuery. For the interval form the fact column must be of type DATE; for TIMESTAMP or DATETIME, use a key column. The choice also affects cost. The interval form joins on an expression, so the fact table gets no partition pruning, while the key-column form keeps a plain equality join. BigQuery's on-demand model bills for the data a query scans, and pruned partitions are not counted, so on a large partitioned fact prefer the key column.

StarRocks. days_sub returns a DATETIME, hence the cast. --semi, described below, runs as a window function inside StarRocks, so no data is copied out of the warehouse.

The tags work the same way on all eight supported databases: ClickHouse, Snowflake, BigQuery, Databricks, StarRocks, Trino, Greenplum and DuckDB. Ready-made sample cubes are in the docs, including BigQuery and StarRocks.

Share without a dimension: --exclude
--exclude=`Models` gives the measure without the dimensions of the named source. That is the denominator of a share:

--olap_source Sales
SELECT
--olap_measures
 sum(sales.qty) as sales_qty --translation=`Sales`
,sum(sales.qty) as sales_all --translation=`All models` --exclude=`Models` --hide
FROM db.sales sales
LEFT JOIN db.models models ON sales.model = models.id
LEFT JOIN calendar times ON sales.date_sale = times.day_str

--olap_cube
--olap_calculated_fields Calculated fields
 sales_qty / nullif(sales_all, 0) as share --translation=`Share` --format=`0.0%`
With models on rows, every row of the denominator holds the total over all models, under the other filters. With region on rows above a level of the same source (category, brand or model), the denominator is the region subtotal, so the shares inside each region add up to 100%. The denominator is hidden with --hide, and the user sees only the share.

Excel PivotTable with regions and product categories on rows: Sales Quantity and Share, where the shares inside each region add up to 100%

Region and category on rows: the shares inside each region add up to 100%.

Value at a date: --semi
--semi=`last` (or first) makes the measure show its aggregate over the last (first) day with data inside the period of the cell:

--olap_source Stock
SELECT
--olap_measures
 sum(stock.qty) as stock_qty --translation=`Stock Quantity` --semi=`last`
FROM db.stock_daily stock
LEFT JOIN db.stores stores ON stock.store = stores.id
LEFT JOIN calendar times ON stock.day_d = times.day_d
Pivot table	What the measure shows
Months on rows	Stock on the last day of each month. The year total is the stock on December 31, not the sum of twelve months
Year in the filter, stores on rows	Each store on December 31. The total is the sum of the stores on that date
Days on rows	The ordinary sum for the day
The aggregate can be anything (sum, count, avg, max), and the tag combines with --offset: --semi=`last` --offset=`-1 year` is the stock at the end of the same month a year ago.

Excel PivotTable with the months of 2025 on rows: the sum of daily stock next to the stock at the end of the period, whose total equals December

Demo data. The same column twice: without the tag the total adds up 365 daily levels; with --semi it is the stock on December 31.

If you are moving from Analysis Services, you know this as LastChild and LastNonEmpty. In multidimensional models, Standard edition supports only LastChild; LastNonEmpty, FirstChild, AverageOfChildren and ByAccount require Enterprise. In Power BI the closest functions are LASTDATE and LASTNONBLANK. Note one difference from LastNonEmpty: --semi finds the last day once for the whole measure group, not separately for each store or product (more under Limits).

What the tag does inside
--offset and --exclude are shorthand for the cube you could write by hand. Before parsing, the server makes a copy of the measure group and rewrites its joins: the calendar join gets the date shift, in each warehouse's own SQL (INTERVAL in DuckDB, addYears in ClickHouse, DATEADD in Snowflake), and joins to excluded sources are dropped. The copy is an ordinary measure group, so the engine treats it like any other. In the field list a tagged measure gets a folder named after the copy (Sales__offset_m1y); add --folder=`Sales` to the line to keep it next to the original. You can read the resulting SQL on the Preview tab of the Cubes page.

--semi makes no copy. The value at a date is computed by a window function inside the same SQL, over the rows left after WHERE, so date filters and slicers are taken into account.

Preview tab of the Cubes page in XLTable: a pivot by year and the generated SQL with the calendar join shifted by one year

The Preview tab on DuckDB: the second measure group is the copy, joined to the calendar through date_sale_d + INTERVAL '1 year'.

The built-in syntax checker validates the tags, so a typo in a value or a missing calendar can be caught before a user opens the report.

How other tools write the same thing
The idea is common, and the syntax differs:

Tool	How it is written
Analysis Services, AtScale, Mondrian, icCube	MDX calculated members: ParallelPeriod, PrevMember
Power BI	DAX: SAMEPERIODLASTYEAR, CALCULATE + ALL, LASTDATE
Cube	Multi-stage measures: time_shift, grain: exclude
dbt MetricFlow	Derived metric with offset_window
Looker	Measure of type: period_over_period
Holistics	AQL: relative_period, of_all
Databricks metric views	window with offset and semiadditive
XLTable's tags follow the declarative approach of the modern layers. What differs is where the result lands: an ordinary Excel PivotTable over XMLA. Few declarative layers go there. As of November 2026, Cube's MDX API does give a native PivotTable, but it is in preview, on the Enterprise plan, and only for Excel on Windows. Looker's Excel connector opens a single Explore query as a PivotTable over ODBC, also on Windows. dbt's Excel add-in returns query results into cells.

Limits
No calendar level in the query. If there is no calendar level on the axes, in filters or in slicers, --offset shows 0: there is nothing to compare with.
One equality. The measure group and the calendar must be joined by a single fact.column = calendar.column.
--exclude takes a whole source. To exclude one attribute, move it into its own source.
Access filters and --exclude. An access filter on a dimension does not restrict a measure that excludes that dimension, because the copy has no join to it. If a role must not see the total across that dimension, grant the rights through a table joined to the measure source.
--semi finds the last day per measure group. For complete daily snapshots this makes no difference. For sparse data, such as a price that changes once a quarter, a store without a row on that day shows 0. Keep a daily snapshot or expand the table over the calendar.
Drillthrough. On a --semi measure it returns the rows of the whole period of the cell, not only the last day. On a visible --exclude measure it fails when the excluded dimension is in the cell, so keep the denominator hidden and expose the share.
Large facts. The interval form gets no partition pruning. Prefer a key column, built one-to-one.
One more: many-to-many totals
A classic trap in cube modeling: two managers are assigned to one region, the join produces two copies of each fact row, and a subtotal that simply adds them up counts the region twice.

In the same version, the region subtotal and the grand total count each fact row once, while each manager's row still shows the whole region. No Jinja is needed. For counts, use count(fact.id) rather than count(*).

Excel PivotTable with two regions and their managers: each manager row shows the whole region, the region subtotal and the grand total count it once

Every manager row shows the whole region; the region and the grand total count it once.

The tags are available from version 2.1.4. To try them on your own warehouse, install the free XLTable Desktop; the full reference is in the docs under Smart measures and Value at a date.` and `XLTable Blog

A Semantic Layer That Reads as SQL
Jul 12, 2026
•
13 min read
Why a cube definition should be an executable query — not a YAML description of one. And what AI has to do with it.

One cube definition, three readers: the database runs it, the team reviews it in Git, AI assistants query it via MCP

Ten versions of the truth
Every sufficiently large company has lived through the same conversation. The CFO asks, "What was our revenue this quarter?" — and gets three different answers from three different analysts. Not because anyone made a mistake. One counted revenue with VAT, another without, a third excluded returns but included intercompany sales.

The data, meanwhile, sits in one place — ClickHouse, BigQuery, Snowflake, or another analytical warehouse. The problem isn't the data. The problem is that the definition of a metric — what "revenue" means, how sales relate to stores, who is allowed to see which regions — doesn't live in one place. It lives in analysts' heads and in hundreds of scattered SQL queries.

And business users end up in Excel anyway. You rolled out dashboards, bought licenses, ran trainings, built self-service portals — and still, every report ends its life as an Excel export on someone's desktop. That's not a failure of your team; it's how people actually work. Meanwhile, between Excel and the warehouse grows a pipeline of CSV exports and "intermediate" files, each one another opportunity for the numbers to drift apart.

This is exactly the problem a semantic layer solves: define your metrics once, under IT control with fine-grained access — then let thousands of users explore them and get the same numbers. Excel becomes the front end. Your warehouse stays the single source of truth.

A beautiful idea. So why do so many semantic layer projects stall at the pilot stage?

Why data teams struggle with semantic layers
Ask a data engineer what a semantic layer is, and the answer will depend on whose documentation they read last. The term is overloaded: metrics layer, headless BI, semantic layer, universal semantic layer — every vendor defines it differently and draws its own architecture diagram. A team reads three articles and comes away with three different pictures of the world.

Then it turns out that a semantic layer is, as a rule, a separate system with its own lifecycle. Its own modeling language to learn. Its own compiler to run. Its own deployment process, its own versions, its own breaking changes. The "warehouse + orchestrator + BI" stack gains yet another moving part that has to be studied, upgraded, and fixed.

The cost of entry before the first result turns out to be high. Before the business sees a single number, someone has to design the model, absorb a new vocabulary — semantic models, entities, measures, metrics, with metrics further split into types: simple, ratio, derived, cumulative — wire up integrations, and explain to everyone why any of this was necessary. That's weeks of work before the first "wow," and an organization's budget of patience is not unlimited.

Finally, the layer often has no obvious owner. Analysts consider it infrastructure ("that's for the engineers"), engineers consider it analytics ("that's about business metrics"). The layer hangs between teams, and once the enthusiasm of the first sprint wears off, nobody is left to maintain it.

None of this says the idea of a semantic layer is bad. All of it says one thing: the cost of adoption of a typical implementation is too high. Let's see where that cost comes from.

How it's done today: YAML on top of SQL
The dominant approach in modern semantic layers is declarative metadata. The model is described in YAML files: here are the entities, here are the dimensions, here are the measures, here are the metrics built on top of the measures. A dedicated engine reads these files and generates SQL at query time.

It looks roughly like this. Suppose we need one single metric — the number of units sold:

semantic_models:
  - name: sales
    description: One row per sale
    model: ref('fct_sales')
    defaults:
      agg_time_dimension: sale_date
    entities:
      - name: sale
        type: primary
        expr: sale_id
      - name: store
        type: foreign
        expr: store_id
    dimensions:
      - name: sale_date
        type: time
        type_params:
          time_granularity: day
    measures:
      - name: qty
        agg: sum

metrics:
  - name: sales_quantity
    label: Sales Quantity
    type: simple
    type_params:
      measure: qty
Almost thirty lines, two sections, four levels of nesting — and notice: the measure qty is not yet a metric by itself. For the user to see a number, a metric of type simple must be declared on top of the measure — one that "simply uses the measure as is."

This approach has real strengths, and they deserve an honest mention. YAML is machine-readable — convenient for building APIs and code generation on top of. A declarative model isn't tied to any particular SQL dialect. The files live happily in git. All true.

But there is a price, and here it is.

YAML cannot be executed. It is a description of a query, not a query. The debugging loop looks like this: edit the YAML → run the compiler → the engine generates SQL → execute it → get an error in the generated SQL → mentally translate it back to lines of YAML that don't exist in that SQL. Every iteration passes through a layer of indirection. The engineer debugs something other than what they wrote.

The SQL never went away — it just moved into string literals. As soon as an expression gets any more complex than a sum over a column, an expr field appears in the YAML with a chunk of SQL inside: expr: case when status = 'closed' then amount end. You get the worst of both worlds: expressions are still written in SQL, but now they live inside YAML strings — no syntax highlighting, no validation, with escaping rules and multi-line blocks via |. Some systems add a templating engine on top — and now you have Jinja inside YAML inside SQL.

Every tool is a new system of concepts. Entities with types primary/foreign/unique/natural, dimensions with type_params, metrics of four kinds — each vendor has its own ontology, and none of it transfers between tools. Unlike SQL, which every person on a data team already knows.

Join semantics are declared abstractly. You write type: foreign — but which JOIN the engine will actually build, and which path it will take through the model graph, only becomes visible after compilation. When the engine picks an unexpected join path, debugging turns into a study of the generator's internals.

A definition can only be validated through the toolchain. Validating a model means running the vendor's compiler with its own error messages. Without the tool installed and configured, a YAML file is just text.

Add it all up and you get exactly that high cost of adoption from the previous section. It isn't accidental — it's built into the architecture of the approach: between the engineer and their data stands a layer of abstraction that must be learned before it starts to help.

Before building XLTable, we spent years implementing and operating Microsoft Analysis Services in large retail companies — watching the business live in PivotTables while IT lived in cube definitions. XLTable grew out of that experience, not out of a desire to invent a new format. And so we took a different path.

A typical YAML semantic layer takes 27 lines that describe a query; XLTable takes 5 lines that are one

The XLTable principle: the executable SELECT
XLTable is an XMLA-compatible OLAP semantic layer for ClickHouse, Snowflake, BigQuery, Databricks, StarRocks, Trino, Greenplum, and DuckDB. Excel sees it as a familiar OLAP cube: MDX queries, PivotTables, hierarchies — everything works just as it does with Microsoft Analysis Services (for which XLTable is a drop-in replacement). What reaches the database is already optimized SQL. No SQL for end users, no data copies. The semantic layer here is the cube definition: measures, dimensions, hierarchies, relationships, and permissions.

And that cube is defined not in YAML and not in a graphical designer, but in SQL. Here is the equivalent of those thirty lines of YAML from the previous section:

--olap_source Sales
SELECT
--olap_measures
    sum(sales.qty) as sales_sum_qty --translation=`Sales Quantity` --format=`#,##0`
FROM db.Sales sales
Five lines. But the key property isn't brevity — it's this: this is a working query. Mentally strip the comments and you're left with an ordinary SELECT that can be copied into any database client, executed, and it returns real rows. The tags in the comments (--olap_source, --olap_measures, --translation) merely tell XLTable how to assemble such queries into a cube.

We call this the executable SELECT principle, and it is not a syntactic quirk — it is the foundation of the whole system. Several things follow from it:

Debugging is execution. "Does the model compile?" is not a question that exists. The question is "does the query run" — and the database itself answers it, with an ordinary SQL error, in the dialect you write every day.

The barrier to entry is knowing SELECT. There is no ontology of entities and metric types to absorb. If an engineer can write SELECT ... FROM ... LEFT JOIN, they can define cubes. A first cube is realistically an evening's work, and the full path from installing the server to the first PivotTable in Excel takes about an hour.

Reviews work like regular code reviews. The diff of a definition reads at a glance; the reviewer sees actual SQL, not a description of SQL.

No hidden magic. The queries XLTable sends to the database are exactly the ones written in the definition, plus aggregation over the fields the user selected. Turn on logging — and you see every generated query.

A fair objection at this point: aren't the comment tags themselves a DSL? They are — any convention is. The difference is where that DSL lives. Strip every tag from an XLTable definition and the host language still executes: what remains is a valid SELECT. The surface area is a dozen tags, not an ontology of entities and four kinds of metrics. And validation doesn't depend on a proprietary compiler — the database checks the query, and XLTable checks the tags.

Anatomy of a cube
Let's walk through what a definition consists of — with examples, each of which, remember, can be executed as is.

Measures are the numbers the business wants to count. A measure is an aggregate function, an alias, and optional display tags:

--olap_source Sales
SELECT
--olap_measures
 sum(sales.qty) as sales_sum_qty --translation=`Sales Quantity` --format=`#,##0;-#,##0`
,sum(sales.sum) as sales_sum_sum --translation=`Sales Amount`   --format=`#,##0.00;-#,##0.00`
FROM db.Sales sales
LEFT JOIN db.Stores stores ON sales.store_id = stores.id
The translation tag sets the name the user sees in the Excel field list; format sets the numeric format in the PivotTable. Everything sits on the same line as the measure itself — the definition and its metadata never drift apart into separate files.

Dimensions are the context of analysis: stores, regions, products, time. Syntactically they mirror measure groups:

--olap_source Stores
SELECT
--olap_dimensions
 stores.id as stores_id
,stores.store_name as stores_name --translation=`Store`
FROM db.Stores stores
Hierarchies are parent-child relationships between attributes, so a user can drill from year to day in one click. Four tags — and the hierarchy is done:

 times.year    as times_year    --hierarchy=`Dates`
,times.quarter as times_quarter --hierarchy=`Dates`
,times.month   as times_month   --hierarchy=`Dates`
,times.day     as times_day     --hierarchy=`Dates`
Relationships between measures and dimensions are not described with abstract types — they are written as ordinary, explicit LEFT JOINs. A dimension links to a measure group through a shared table alias: if the measure group contains LEFT JOIN db.Stores stores and the dimension's source is FROM db.Stores stores, XLTable connects them on that alias. The JOIN is visible to the naked eye — what is written is what runs.

Special cases get clarifying tags. The most popular one in the ClickHouse world is one-table, for denormalized tables where measures and dimensions live in one wide table and no real JOIN is needed. There is many-to-many for classic many-to-many relationships (several managers assigned to one store) and part-source for helper lookup tables that are needed inside a single source but should not become part of the cube.

Calculated fields are virtual measures built on top of other measures — including measures from different measure groups:

--olap_cube
--olap_calculated_fields Calculated fields
(sales_sum_qty / nullIf(stock_avg_qty, 0)) as turnover --translation=`Turnover`
Here inventory turnover is computed from sales and average stock — two different fact tables. XLTable merges the per-group results with a FULL JOIN on its own; all the expression has to do is guard against division by zero.

Security — in the same file, in the same syntax
In a typical architecture, access rights live apart from the data model — in an admin panel, in separate configs, in the BI tool. In XLTable, a role is just another block of the same definition:

--olap_user_role
--olap_user_groups
finance_users
--olap_measures_visible
sales_sum_sum
--olap_dimensions_visible
Stores, Regions
--olap_access_filters
region in (`EU`, `NA`)
A role defines which measures and dimensions a user group can see, and olap_access_filters sets row-level security: the finance users in this example physically receive only rows for the EU and NA regions — the filter is baked into every SQL query the server generates for them. Groups come from Active Directory, so access is granted to directory roles rather than individuals — as it should be in the enterprise.

Crucially, all of this is part of the same text definition. Permissions go through the same code review and live in the same git history as the model itself.

When static isn't enough: Jinja
Honesty requires an admission: we have templating too. Cube definitions support Jinja — for the cases where SQL has to change dynamically: relative dates ("last 30 days" from the current moment), conditional logic, swapping a table for a pre-computed aggregate for performance.

The difference from the YAML approaches lies in the role the templating engine plays. There, the declarative layer is mandatory for every metric; here, Jinja is an optional add-on for the five percent of cases where plain SQL falls short. Our own documentation puts the recommendation plainly: use Jinja for small SQL adjustments and avoid complex logic. The core of the cube remains an executable SELECT.

What the business gets
The user-facing side of the story fits in one sentence: business users stay in Excel, and there is nothing to retrain them on. No add-ins, no plugins, no "new, more convenient interface." A native PivotTable connects to XLTable the same way it has connected to Analysis Services for twenty years — while the data lives in ClickHouse, billions of rows deep.

Two details users appreciate most.

Drillthrough. Double-click any cell in the PivotTable — and Excel shows the underlying rows that produced that number: the individual receipts, dates, stores. All of the cell's filters and slicers apply, including row-level security — a user sees only the detail rows they are entitled to. For trust in the numbers, this beats any written policy: every figure can be opened up down to the raw records.

Speed. Query results are cached, so typical PivotTable work — rearranging fields, filtering, slicing — feels instant. The heavy lifting is done by the database itself: XLTable never copies data to its side; it translates Excel's MDX into optimized SQL. A read-only service account is all the server needs.

What IT gets
The engineering side of the story is about transparency and control.

Semantic layer as code. Cube definitions are plain SQL files. They live in Git, changes are reviewed in pull requests and deployed through the CI/CD flow your team already uses. No black-box UI with a graphical designer — the semantic layer lives in the repo.

Everything is visible. The WRITE_LOG setting turns on logging of every SQL query the server generates for a user's specific field selection. An unexpected result or a slow query stops being a mystery: open the log and read the actual SQL.

Broken definitions never reach users. The definition_check_on tag enables mandatory validation of the definition before connecting to data: if the definition contains an error, the connection is refused and an error is returned — users never see a half-working cube.

The practical workflow: run each block of the definition by hand in a database client (every block is an executable SELECT), enable definition checking, review the final queries in the log. Three steps, zero new tools.

Light footprint. XLTable is a single service in front of your warehouse — no cube storage layer, no heavy infrastructure to babysit. It goes live in a day, not a six-month rollout — a direct answer to the "cost of adoption" from the beginning of this article.

And finally, the perimeter: your data never leaves. Most managed semantic layer offerings are cloud services: metadata, queries, and results pass through someone else's infrastructure. For a bank, a retailer handling personal data, or the public sector, that is often not a "downside" but a hard stop — compliance and data-residency requirements are not negotiable. XLTable pushes queries down to your warehouse — no extracts, no in-memory copies, no data shipped to anyone's cloud. It deploys on-premises, up to and including fully air-gapped environments.

The semantic layer in the age of AI
So far we've talked about two readers of a cube definition: the database that executes it and the human who writes and reviews it. In the last couple of years a third reader has appeared — the large language model. And for that reader, the executable SELECT principle turned out to matter more than we could have planned.

AI writes cube definitions — because they are just SQL. Language models are trained on colossal amounts of SQL; for them, SQL is close to a native tongue. Ask an assistant to write an XLTable definition block and it will manage, because it's an ordinary SELECT with comments. Ask it to write a model in a proprietary YAML dialect and it will start hallucinating fields of a schema it saw a thousand times less often in training. A proprietary DSL is a barrier not only for humans, but for models too.

The feedback loop works as well: the AI writes a block → the block is executed in the database → the error comes back as an ordinary SQL error → the AI understands it and fixes it. The loop closes using standard tools. With a YAML layer the loop breaks: the error comes from a vendor's compiler whose quirks the model somehow has to know.

XLTable takes this a step further: it can generate a cube definition from your tables automatically — from raw schema to a working model in minutes — which you then refine in Git like any other code. And for hands-on work there's a practical trick: hand the assistant the entire XLTable documentation as a single file, and you get a genuine pair-designer for your cubes.

AI reads data through the semantic layer. XLTable supports MCP (Model Context Protocol) — the open standard for connecting AI assistants to data. The assistant sees the same cube the Excel user sees: the same measures with human-readable names, the same dimensions, the same hierarchies. Instead of dragging fields with a mouse — a question in plain language: "show me sales by region for the last quarter versus a year ago."

And because every interface reads the same semantic layer, the numbers always agree: ask the chat for Q4 margin and you get exactly the figure your PivotTable shows. Since version 2.1.3 the same cube also opens as a pivot table in the browser. One model, three ways to explore, one number in the answer.

This is where the semantic layer solves the central problem of the text-to-SQL approach. When a model writes SQL against a raw database schema, it is forced to guess: which column is revenue with VAT and which without, how to join facts to reference tables, what amt_2 means in table t_sales_f. Every guess is a potentially confident wrong number. The semantic layer removes the guessing: metrics are already defined and named, relationships are already spelled out. The AI picks from a ready menu instead of inventing a recipe.

And — the decisive point for the enterprise — security does not break. The assistant goes through the same layer Excel does: the same roles, the same row-level security, the same read-only database access. The AI physically cannot show a user data they are not entitled to. And since XLTable lives inside your perimeter, the entire AI scenario runs without data leaving the boundary — even the AI interface can run on locally hosted models, no cloud APIs required.

One file, three readers
Let's sum up. A semantic layer does not have to be a separate platform with its own modeling language, compiler, and learning curve. It can be a SQL file — one that can be read, executed, and version-controlled.

A cube definition in XLTable is equally legible to three very different readers. The database — because every block runs as is. The human — because it's SQL the data team already knows, with no new system of concepts. The AI — because a model can both write such definitions fluently and query data through them, losing neither the semantics nor the access controls.

And business users never see any of these layers at all. They open Excel, refresh the PivotTable, and get numbers that agree.

Don't take our word for any of this. Take a sample dataset, define the same metric both ways, and see which one you'd rather debug, review, and hand to an AI.

You can try it in about an hour: the Quickstart walks you from installing the server to your first PivotTable, and ready-made sample datasets are available for all eight supported databases — from ClickHouse to DuckDB. Documentation: xltable-olap.readthedocs.io. Questions: help@xltable.com.` and `The SSAS replacement for a modern data warehouse
Your data moved to ClickHouse, Snowflake or BigQuery. Microsoft Analysis Services did not follow — and your analysts lost the Excel PivotTables they ran the business on. XLTable is an XMLA-compatible OLAP server that speaks Excel’s language on top of the warehouse you have now: the same PivotTables, hierarchies and MDX, with the data staying where it lives.

Try XLTable Desktop — free
Contact sales
Why SSAS stops working after the warehouse migration
It cannot query the new warehouse live
Analysis Services is built around SQL Server. To use ClickHouse, Snowflake or BigQuery you copy the data into the cube and reprocess it on a schedule — a second copy of the warehouse, an ETL job to babysit, and numbers that are hours old.

BI dashboards do not replace PivotTables
A dashboard answers the questions someone predicted. Analysts need to drag a new dimension onto the rows and see the number now — so they export to Excel anyway, and governance is gone.

Keeping SSAS means keeping SQL Server
SSAS ships with SQL Server: per-core licensing, a Windows-only stack and a team to run processing — all for a cube that no longer holds the source of truth.

Replacing SSAS — with or without a warehouse
Your users keep their Excel PivotTables.

Your warehouse
Already on ClickHouse, Greenplum, BigQuery or another engine? XLTable connects to it. No data copies — your database does the math.

XLTable Engine — StarRocks, turnkey
No warehouse yet? We install StarRocks next to XLTable, set up scheduled loads from SQL Server, PostgreSQL and ERP, and materialized views for your cubes. Support is on us.

For your users, nothing changes
PivotTables connect over XMLA, just like to SSAS — same hierarchies, drill-down and slicers. No retraining.

Same XLTable either way: it turns PivotTable queries into SQL and the database does the math.

Talk to us about your SSAS migration
What stays the same
• Excel connects natively over XMLA through the standard Analysis Services dialog — no add-in, no retraining.
• Dimensions, hierarchies, measures, calculated fields, drillthrough and MDX work as your analysts expect.
• Row-level security and Active Directory / LDAP — one governed model for everyone.
• Report layouts survive: keep the cube, dimension and measure names and existing PivotTables keep their shape.
What changes
• The cube is defined in SQL and kept in Git — no Visual Studio project, no DAX.
• No cube to process: every PivotTable action becomes one SQL query in the warehouse — on your own warehouse, with no data copies.
• Runs on Linux or Windows, on-premises or in your cloud, air-gapped if needed.
• Two more ways to work with the same cubes: a pivot table in the browser, with reports shared by link, and AI assistants through the MCP server included with XLTable.
Check it in two minutes

Connect Excel to our demo server — the way you connect to SSAS
A public XLTable server with sample retail data. Open the Analysis Services dialog in Excel, enter the server address and the shared login, and pick the cube. It is the dialog your analysts already use for SSAS — no add-in, nothing to install.

Data → Get Data → From Database → From Analysis Services

The live demo: Excel, the browser and AI on the same cubes →
Server
https://olap-demo.xltable.com/
User
demo
Password
demo
Database
demo
Cube
Demo Sales
SSAS vs XLTable
Condensed from the full feature comparison in the documentation.

Feature	SSAS	XLTable
Data source	SQL Server first; other sources are imported into the cube	ClickHouse, Snowflake, BigQuery, Databricks, StarRocks, Trino, Greenplum, DuckDB — queried live; no warehouse yet: XLTable Engine
Copy of the data	Yes — the cube stores its own copy	None on your warehouse — every query is pushed down to it
Processing / refresh jobs	Required (full or incremental)	No cube processing — the numbers are as fresh as the warehouse; XLTable Engine loads data on a schedule
Cube definition	Visual Studio project	SQL files in Git
Excel PivotTables over XMLA	✓	✓
MDX, hierarchies, calculated fields	✓	✓
Row-level security, Active Directory / LDAP	✓	✓
Drillthrough to detail rows	✓	✓
Pivot table in the browser	—	✓ the same cubes without Excel, reports shared by link
AI assistants (MCP)	—	✓ MCP server included
DAX, Power BI live connection	✓	—
Platform	Windows + SQL Server	Linux or Windows, on-premises or your cloud, air-gapped
Licensing	Per SQL Server core	Per user; per server for large deployments
Migration plan: cube by cube
SSAS and XLTable run side by side. You move one cube, compare the numbers and switch its users — then take the next one. SSAS keeps serving the cubes you have not moved yet.

01

Install XLTable next to SSAS
Install the service on a Linux or Windows server and add the connection to the warehouse — ClickHouse, Snowflake, BigQuery or any other supported engine. Most installations take under an hour. No warehouse yet? We set up XLTable Engine next to it.

02

Rebuild the first cube in SQL
Start with a cube people open every day. Generate the first draft from the warehouse tables in seconds, then port dimensions, measures and access rules. The definition is one SQL file kept in Git.

03

Compare the numbers
Open the same PivotTable against SSAS and against XLTable and compare the totals — before anyone is switched.

04

Reconnect Excel
Analysts change the server address in the Analysis Services connection. With the same cube, dimension and measure names their PivotTables keep their layout.

05

Take the next cube
Repeat for the other cubes, one at a time, in the order that suits the business.

06

Retire cube processing
When the last cube is moved, switch off SSAS processing. XLTable keeps no copy of its own and reads the warehouse directly; with XLTable Engine, the scheduled loads into StarRocks take the place of cube processing. Shared query caching and pre-aggregation-friendly SQL keep PivotTables fast on billions of rows.

What happens to MDX, roles and your Excel users
MDX
Excel keeps sending MDX; XLTable turns each query into SQL for the warehouse. Calculated members of the SSAS cube are rewritten as calculated fields — ordinary SQL expressions of your warehouse, stored in the cube file.
Roles and row-level access
An SSAS role becomes a role block in the cube file: the Active Directory groups it covers, the measures and dimensions they see, and the row filters. XLTable adds those filters to every SQL query it sends to the warehouse.
Excel users
Nothing changes: the same Analysis Services dialog, the same PivotTables, slicers and drill-down. Only the server address is new.
How long it takes
That depends on how many cubes you have and how much calculation logic they carry, so we give an estimate after looking at your cubes. The installation itself is quick: Lenta had XLTable deployed in one working day.
Proven in production
Retail chain Lenta runs Excel self-service for ~80 concurrent users on billions of rows in ClickHouse with XLTable — deployed in a single working day, on a perpetual license, with no extra database or BI servers.

Read the Lenta case study →
Further reading
XLTable: OLAP experience in Excel on modern data warehouses → — how XMLA and MDX map onto SQL warehouses.
Full SSAS feature comparison in the docs →
XLTable compared with Power BI, Cube, AtScale, icCube and Mondrian →
FAQ: macOS, large cubes, Excel versions, licensing →` and `Pricing
Per user, billed annually. Prices in USD for international customers; updates and support are included for the term of the license.

Kazakhstan and CIS: separate price list in local currency — request a quote.

XLTable Desktop

Free
Excel PivotTables, a pivot table in the browser and AI chat over your warehouse, on your own machine.

Single user, runs locally
AI chat over your data (MCP) included
Pivot table in the browser included
Unlimited data sources
Cube files work unchanged on the server
Email support
Download
Server Evaluation

Free
for 90 days
10 users · all features

The full XLTable Server on your own machine, for your team. No demo call needed.

10 named users for 90 days
Excel PivotTables over XMLA
Web pivot table included
MCP for AI assistants included
Active Directory sign-in and roles
Open documentation, answers in Telegram
Get Server Evaluation
Popular
Business

$30
per user / month
billed annually · from 50 users, $18,000 / year

Production-grade deployment for a department or a company.

From 50 users, one price per user
Unlimited data sources
Dev + prod environments
LDAP / AD + single sign-on
Priority support with SLA
MCP for AI assistants: optional add-on
Web pivot table: optional add-on
Request quote
Enterprise

Contact us
Hundreds to thousands of users across the company.

Volume discounts per user
Large deployments: per-server licensing, unlimited users
Multiple environments
Dedicated support + SLA
MCP for AI assistants included
Web pivot table included
Get in touch
All plans: on-premises or in your own cloud, air-gapped deployments supported. Perpetual licenses available on request.

Server Evaluation is for evaluation use. After 90 days the server stops answering queries until a paid license is uploaded.

How XLTable compares with SSAS, Power BI, Cube and others →`

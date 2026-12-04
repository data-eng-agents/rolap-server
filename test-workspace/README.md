# test-workspace — ROLAP dev cluster + compatibility harness (Step 0)

This is the **live Step-0 implementation** for the ROLAP project: a Docker
test cluster (eMondrian oracle + FoodMart MySQL + ClickHouse + DuckDB
loader), a Rust compatibility harness with golden files, an MDX seed
corpus, and an Excel workbook that queries ClickHouse directly.

It is intentionally a **standalone companion crate** (`rolap-test-suite`),
not the `crates/rolap-test-harness` workspace member: the scaffold crate is
still an empty stub (its `capture_*`/`compat_*` tests get built in
Phases 2–3 against `rolap-server`). When that happens, consolidate — either
promote this workspace in, or keep it as the environment while the member
crate holds only server-diff tests. See `plans/archive/PLAN.md`; remaining
work is tracked in `Task-List.md`.

Spec background: [`test-suit.md`](test-suit.md) (original build spec).

## Layout

```
test-workspace/
├── docker-compose.test.yml   # emondrian + foodmart-db + clickhouse + duckdb-loader
├── .env                      # ports, users, driver path (see below)
├── docker/
│   ├── emondrian/            # Tomcat 9 + eMondrian WAR + MySQL driver + entrypoint
│   ├── clickhouse/config.d/  # listen.xml
│   └── duckdb/               # sample.duckdb builder image
├── emondrian-config/         # datasources.xml, mondrian.properties, FoodMart.xml (Sales+Inventory)
├── sample-data/
│   ├── foodmart/mysql/       # 01-schema.sql, 02-data.sql (12 sales rows)
│   ├── foodmart/clickhouse/  # 01-schema, 02-data, 03-olap-definition, 04-rolap-user
│   └── duckdb/               # duckdb_sample.sql (+ generated sample.duckdb, gitignored)
├── tests/                    # xmla_compat, sql_generation_{clickhouse,duckdb}, e2e_pivottable
│   ├── common/mod.rs         # TestEnvironment (compose-based) + SOAP builders
│   ├── snapshots/            # eMondrian golden files (insta, committed)
│   └── mdx/                  # 16-file MDX seed corpus (hand-authored, `# seed`)
├── excel/ROLAP_ClickHouse_Test.xlsx  # prefilled workbook (see § Excel)
├── scripts/                  # refresh-excel.ps1, build-excel-data.py
├── drivers/dbc/              # dbc CLI (Windows; gitignored) — installs the ADBC driver
└── .github/workflows/test.yml  # CI (INACTIVE here — see § CI)
```

## Prerequisites

- Docker Desktop + Compose v5, Rust stable (`%USERPROFILE%\.cargo\bin`,
  not on `PATH` — prefix: `$env:Path="$env:USERPROFILE\.cargo\bin;$env:Path"`).
- Python 3 + `openpyxl` (only for regenerating the Excel workbook).
- Excel (Office 16) for the workbook; any browser/`curl.exe` for the rest.
- DuckDB ADBC driver for the harness: `drivers/dbc/dbc.exe install duckdb`,
  then set `ROLAP_DUCKDB_DRIVER` to the installed `duckdb.dll`.

## 1. Bring up the test cluster

```powershell
cd test-workspace
docker compose -f docker-compose.test.yml build
docker compose -f docker-compose.test.yml run --rm duckdb-loader   # builds sample-data/duckdb/sample.duckdb
docker compose -f docker-compose.test.yml up -d emondrian foodmart-db clickhouse
docker compose -f docker-compose.test.yml ps   # all three healthy
```

Verify (spec §11 steps 4–5):

```powershell
curl.exe -sf http://localhost:8123/ping                                  # ClickHouse OK
docker compose -f docker-compose.test.yml run --rm --entrypoint duckdb duckdb-loader /data/sample.duckdb -c "SELECT count(*) FROM db.sales;"   # 3000
docker compose -f docker-compose.test.yml exec -T foodmart-db mysql -u mondrian -pmondrian foodmart -e "SELECT COUNT(*) FROM sales_fact_1997;"  # 12
docker compose -f docker-compose.test.yml exec -T clickhouse clickhouse-client --query "SELECT count(*) FROM foodmart.sales_fact_1997"          # 12
```

XMLA oracle check (Discover → lists `Sales`, `Inventory`):

```powershell
curl.exe -s -X POST http://localhost:8080/emondrian/xmla -H "Content-Type: text/xml" `
  -H "SOAPAction: urn:schemas-microsoft-com:xml-analysis:Discover" --data-binary "@scripts/discover-example.xml"
```

Ports: `8080` eMondrian `/emondrian/xmla` · `3306` MySQL `foodmart`
(mondrian/mondrian) · `8123`/`9000` ClickHouse (user `rolap`/`rolap`, see
below) · DuckDB has no server (file opened via ADBC).

Teardown: `docker compose -f docker-compose.test.yml down -v`
(`-v` also drops the `rolap` user; it is recreated by `04-rolap-user.sql`
on next start).

### 1b. Bring up Lakehouse (RustFS + Polaris + DuckDB 2.x) + StarRocks single nodes

Both [`../docker/docker-compose.dev.yml`](../docker/docker-compose.dev.yml) (standalone dev backends) and `docker-compose.test.yml --profile lakehouse` bring up:
- **ClickHouse** (`8123` HTTP, `9000` Native TCP)
- **StarRocks single-node FE+BE** (`8030` FE HTTP SQL, `9030` MySQL, `9408` Arrow Flight SQL)
- **RustFS** S3 + STS (`9005:9000` S3 API, `9006:9001` Console — mapped off `9000` to coexist with ClickHouse)
- **Apache Polaris 1.9.0** (`8181` Iceberg REST + Management API, `8182` Health)
- **DuckDB 2.x client** (`lakehouse/duckdb/` + `lakehouse/scripts/`): automatically runs `01_bootstrap.py` (creates `warehouse` bucket & `rustfs_catalog`), `01_setup_tables.py` (creates Iceberg v3/v2 `lake.sales.{customers,products,orders}`), and `03_setup_starrocks.py` (creates StarRocks `rolap_sales` + `polaris_iceberg` external catalog).

```powershell
# Option A: Dev stack (ClickHouse + StarRocks + RustFS + Polaris + DuckDB 2.x)
docker compose -f ../docker/docker-compose.dev.yml up -d --build
docker compose -f ../docker/docker-compose.dev.yml logs -f duckdb

# Option B: Unified test cluster with lakehouse profile
docker compose -f docker-compose.test.yml --profile lakehouse up -d --build
```

Run live Iceberg DML snapshot simulation or open DuckDB 2.x CLI inside the container:

```powershell
# Commit 5 simulation cycles (INSERT / UPDATE / DELETE / MERGE -> Puffin/delete files)
docker compose -f ../docker/docker-compose.dev.yml exec duckdb python /scripts/02_simulate.py --interval 5 --cycles 5

# Inspect Iceberg snapshots in DuckDB 2.x CLI
docker compose -f ../docker/docker-compose.dev.yml exec -it duckdb duckdb -no-agent
```

Health checks from host:
- `curl.exe -sf http://localhost:8030/api/health` (StarRocks FE)
- `curl.exe -sf http://localhost:8182/q/health` (Apache Polaris)
- `curl.exe -s -o NUL -w "%{http_code}" http://localhost:9005/` (RustFS S3 responds `< 500`)


## 2. Run the harness

```powershell
cd test-workspace
$env:ROLAP_DUCKDB_DRIVER = "$env:APPDATA\ADBC\Drivers\duckdb_windows_amd64_v1.5.5\duckdb.dll"
$env:CLICKHOUSE_USER = "rolap"; $env:CLICKHOUSE_PASSWORD = "rolap"
cargo test                        # full suite: 9 xmla + 4 clickhouse + 6 duckdb + e2e
```

Snapshots: first run writes `tests/snapshots/*.snap`; review with
`cargo insta review` (or `INSTA_UPDATE=always cargo test` to accept
locally — never in CI). All 20 tests pass green here (2026-09-26).

## 3. Excel

### Prefilled workbook (start here)

`excel/ROLAP_ClickHouse_Test.xlsx` is checked in, built from live
ClickHouse data:

- `README` — contents + refresh instructions.
- `Sales` — flat sales facts as Excel Table `SalesRaw` (12 rows).
- `Cubes` — `olap_definition` cube metadata as Table `CubesRaw`.
- `Pivot_Revenue` — native PivotTable (Year/Quarter × Country,
  Sum of Sales / Units; grand total 1658.69 = ClickHouse aggregate).
- Stored Power Queries `SalesQuery`, `CubesQuery` (refreshable; see below).

Open it, **Data → Refresh All** (stack must be up). Regenerate any time:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/refresh-excel.ps1
```

The script prints `Pivot totals match ClickHouse. PASS` when the pivot
agrees with the warehouse.

### Connect Excel to ClickHouse yourself

No ODBC driver needed — Power Query's Web connector talks to ClickHouse
HTTP directly. In Excel: **Data → Get Data → From Other Sources → Blank
Query**, open Advanced Editor, paste (adjust SQL):

```m
let
    sql = "SELECT t.the_year AS Year, sum(f.store_sales) AS Sales "
        & "FROM foodmart.sales_fact_1997 f "
        & "JOIN foodmart.time_by_day t ON f.time_id = t.time_id "
        & "GROUP BY t.the_year",
    Source = Csv.Document(
        Web.Contents("http://localhost:8123/", [
            Query = [user="rolap", password="rolap",
                     query=sql, default_format="CSVWithNames"]
        ]),
        [Delimiter=",", Encoding=65001, QuoteStyle=QuoteStyle.Csv]
    ),
    Headers = Table.PromoteHeaders(Source, [PromoteAllScalars=true])
in
    Headers
```

Then **Close & Load To → Table**, and build a PivotTable over it
(**Insert → PivotTable → From Table/Range**). Credentials are ClickHouse
`user`/`password` query params (`rolap`/`rolap` in this cluster).

### Connect Excel to DuckDB

DuckDB has no server process, so there is no URL to point Excel at.
Options:

1. **DuckDB ODBC driver** (needs local admin to install): install from
   https://github.com/duckdb/duckdb-odbc/releases, add a DSN to
   `test-workspace/sample-data/duckdb/sample.duckdb`, then Power Query
   **From ODBC**. Refreshable like any database source.
2. **CSV bridge** (no install): dump any query via the loader image, e.g.
   `docker compose run --rm --entrypoint duckdb duckdb-loader
   /data/sample.duckdb -csv -c "SELECT …" > out.csv`, then **Data → From
   Text/CSV** in Excel.
3. The checked-in workbook covers ClickHouse only; a DuckDB-fed sheet is
   deferred to Phase 3 (same MDX corpus, second backend).

## Diagnostics (XMLA / Excel interop)

An XMLA client is stateful: what MSOLAP asks next depends on the previous
answer, so "Excel says 0x800A03EC" cannot be debugged from one response in
isolation. These scripts capture or replay one request at a time. They are
diagnostics, not tests — each prints what it found and exits 0 unless it
could not run at all.

| Script | Question it answers |
|---|---|
| `scripts/xmla-proxy.py` (repo root) | What exactly does the client send, in what order, and what did the server answer? Optionally answers one `RequestType` with a captured body. |
| `test-workspace/scripts/rowset-diff.ps1` | Which rowsets differ from the oracle, column by column — both columns we omit and columns we invent? |
| `test-workspace/scripts/adomd-probe.ps1` | Does the real ADOMD.NET client accept every rowset we serve, and if not, what is the exception chain? |
| `test-workspace/scripts/discover-probe.ps1` | For one `Discover`, how does our answer differ from eMondrian's? |
| `test-workspace/scripts/execute-probe.ps1` | For one `Execute`, how does our answer differ from eMondrian's? |
| `test-workspace/scripts/excel-vba-probe.ps1` | Does MSOLAP itself work from inside `EXCEL.EXE`, and what is the raw HRESULT? |
| `test-workspace/scripts/excel-pivot-probe.ps1` | Which step of building an OLAP PivotTable fails, for one call variant per run? |
| `test-workspace/scripts/excel-pivot-e2e.ps1` | The acceptance test: a real PivotTable with real members from ClickHouse. |
| `scripts/test-excel-compat.ps1` (repo root) | The Excel gate: MSOLAP preflight, an eMondrian control, then MDX through `/xmla`. |

### Control-plane probe (remote server)

`test-workspace/scripts/remote-server-probe.ps1` is the acceptance gate for
[`plans/archive/REMOTE-SERVER-SPEC.md`](../plans/archive/REMOTE-SERVER-SPEC.md) §1, §2 and §4:
it checks what a manager and an operator get over HTTP rather than what the
code intends — `api_version` and the `capabilities` list, the log file listing,
one paged read of the application log, every `?file=` rejection (traversal,
foreign prefix, wrong date shape) as `400`, a well-formed absent name as `404`,
and `401` for anonymous callers.

```powershell
# against a server on plain loopback (SPEC §2.3 row 1), with the two
# config-plumbing checks (see below)
powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-probe.ps1 `
    -BaseUrl http://127.0.0.1:8099 -Username studio -Password s3cret `
    -ExpectLogDir "$env:TEMP\rolap-logs" `
    -ExpectSchemaPath F:\MyProjects\ROLAP\schemas\examples\foodmart_cube.yaml

# against the same server over HTTPS with verification ON (SPEC §2.7)
powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-probe.ps1 `
    -BaseUrl https://127.0.0.1:8098 -Cacert "$env:TEMP\rolap-tls\cert.pem" `
    -Username studio -Password s3cret

# the startup refusal instead (SPEC §2.4): starts the binary with a
# non-loopback bind and no certificate, and requires a non-zero exit whose
# message names the address, both variables, and the loopback alternative
powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-probe.ps1 -CheckRefusal
```

`-Cacert` is mandatory for an `https` base URL: the point of the TLS gate is
that verification stays on, so the script refuses to run without a CA to verify
against rather than offering a way to disable it. A development certificate is
made by [`scripts/gen-dev-cert.ps1`](../scripts/gen-dev-cert.ps1).

**Two checks exist because a healthy server can still be misconfigured.**
`-ExpectLogDir` and `-ExpectSchemaPath` compare what the server *reports* with
what it was *started with*: the log API once re-derived its directory from the
environment while the writer honoured `--log-dir`, so `/logs/app/files` answered
for a directory nobody writes to and `/logs/app` returned `404` — 24 of these
checks failed while every unit test passed. `/server/info` likewise reported the
repository-relative schema default instead of the file the process loaded. A
path comparison from outside the process is the only thing that catches either.

Verified 2026-11-11 against `target\debug\rolap-server.exe`: 38/38 over
`http://127.0.0.1:8099` including those two checks, 6/6 on the refusal check,
and a negative control that runs the same probe with a wrong `-ExpectLogDir` and
fails exactly that one check (36 passed, 1 failed). Earlier, before those two
checks existed: 32/32 over HTTP and 32/32 over `https://127.0.0.1:8098` with
`--cacert` (and `curl` without it failing with exit 60, plain HTTP getting no
application response from the TLS port).

### Running the server and the probe together

`test-workspace/scripts/remote-server-e2e.ps1` is the wrapper: it starts a real
`rolap-server` on a throwaway loopback port and data directory, runs the probe
with the paths it used, runs the negative control, checks the startup refusal,
and stops the server. No test cluster needed — ClickHouse is not dialled at
startup.

```powershell
powershell -ExecutionPolicy Bypass -File test-workspace/scripts/remote-server-e2e.ps1
```

`test-workspace/scripts/windows-service-e2e.ps1` is the Windows service
lifecycle test: install, query the SCM, kill the process, require a restart,
read the log, uninstall. It **must be run elevated** and it installs a service
named `rolap-server`, so do not run it on a machine with a real installation.


### Rowset shape is part of the contract

The client builds its rowset store from the `xsd:schema` we send, and it reads
each row **positionally** against that schema. Two consequences, both of which
cost a debugging session:

- **A column the oracle serves and we omit is a null**, and a null in a column
  the client declares non-nullable fails the whole connection with
  *"the schema of the store declared that a column never contain null values
  but a null value specified"*. `DISCOVER_DATASOURCES` was missing
  `ProviderType` and `AuthenticationMode`, so the connection died while
  opening, before any cube rowset was requested.
- **A column emitted out of `xsd:sequence` order lands in the wrong column.**
  `MDSCHEMA_LEVELS` emitted `DESCRIPTION` before `CUSTOM_ROLLUP_SETTINGS`, which
  fed an empty string to an `xsd:int` column — the same error message, one step
  later, when the pivot field list asked for levels.

So a rowset is only correct when it is a byte-shape copy of the oracle:
same columns, same order, nothing invented, every row emitting them in
declaration order. `rowset-diff.ps1` checks the column sets both ways;
`rolap-xmla`'s `every_served_rowset_emits_its_columns_in_xsd_order` checks the
order on every served rowset, and `assert_oracle_shape` pins the exact column
set of the three rowsets we compare against the oracle
(`DISCOVER_DATASOURCES`, `MDSCHEMA_MEMBERS`,
`MDSCHEMA_MEASUREGROUP_DIMENSIONS`).

ADOMD accepting a rowset proves less than it looks like: ADOMD builds a
`DataSet` from *our* schema, so it tolerates what MSOLAP rejects. Run
`adomd-probe.ps1` to rule out auth/transport/XML, then `rowset-diff.ps1` to
compare shape — do not read an all-OK ADOMD run as "the client will accept it".

### Cellset shape is a positional contract too

The same positional rule applies to an `Execute` answer, and there it costs
Excel outright: a cellset whose **tuple space does not equal its cell count**
crashes MSOLAP while the server answers 200 with a well-formed SOAP body. A
second measure (`Unit Sales` + `Store Sales`) was the case that exposed it.

```powershell
$mdx = Get-Content test-workspace/tests/mdx/02-dimensions/crossjoin-measures.mdx -Raw
powershell -ExecutionPolicy Bypass -File test-workspace/scripts/execute-probe.ps1 `
  -Name crash3 -Statement $mdx `
  -ExtraProperties "<Format>Native</Format><Dialect>MDX</Dialect>"
# %TEMP%\crash3-ref.xml (eMondrian) vs %TEMP%\crash3-ours.xml (ours)

$mdx = Get-Content test-workspace/tests/mdx/03-filters/where-measure.mdx -Raw
powershell -ExecutionPolicy Bypass -File test-workspace/scripts/execute-probe.ps1 `
  -Name slicer2 -Statement $mdx `
  -ExtraProperties "<Format>Native</Format><Dialect>MDX</Dialect>"
```

Compare, in this order:

1. `HierarchyInfo` on each axis, including `[Measures]` at the position the MDX
   `CrossJoin` gives it.
2. Tuple count per axis — the **number of distinct combinations**, not of SQL
   rows.
3. `<Cell>` count = product of the axis tuple counts, with `CellOrdinal`
   assigning axis 0 the fastest variation.
4. `SlicerAxis`: present with one tuple for `WHERE ([Measures].[X])`, absent
   (and an empty `<AxisInfo name="SlicerAxis"/>` in `AxesInfo`) without a
   `WHERE`.

`crates/rolap-xmla`'s `measures_on_an_axis_are_tuple_members`,
`two_axes_place_cells_with_axis_zero_fastest` and
`slicer_member_becomes_the_slicer_axis` pin the same properties in unit tests,
so a live replay should only be needed when the shape changed on purpose.


### `scripts/xmla-proxy.py`

A logging HTTP proxy that sits between the client and a server.

```powershell
# Listen on 8098, forward to eMondrian, write every pair to %TEMP%\prox-em.
python scripts/xmla-proxy.py 8098 http://127.0.0.1:8080/emondrian/xmla $env:TEMP\prox-em

# Same, against rolap-server.
python scripts/xmla-proxy.py 8099 http://127.0.0.1:8081/xmla $env:TEMP\prox-rolap
```

Point the client at `http://127.0.0.1:8098/xmla`. Each call lands as
`NNN-request.xml` / `NNN-response.xml` (plus `-headers.txt`), numbered
per connection. MSOLAP retries every request after the `401` challenge, so
expect **two** entries per logical call — the first body contains
`authentication required`. Filter those out before comparing sequences.

The interesting part is substitution: answer one `RequestType` from a
capture instead of forwarding it, which turns "which response makes the
client behave differently" into a single-variable experiment.

```powershell
python scripts/xmla-proxy.py 8099 http://127.0.0.1:8081/xmla $env:TEMP\prox-bisect `
    --sub-rt=DISCOVER_SCHEMA_ROWSETS --sub-file=$env:TEMP\prox-em\011-response.xml `
    --sub-drop-rows=DBSCHEMA_COLUMNS,DBSCHEMA_TABLES
```

`--sub-keep-rows=` does the opposite. Both exist because the decision to
continue is driven by the *list of rowsets* a server advertises, so bisecting
that list is much faster than implementing rowsets blindly. A substituted
answer is marked with `NNN-substituted.txt`.

### Excel PivotTable specifics

An Excel pivot cache over XMLA needs `CommandType = xlCmdCube` (**1**).
`2` is `xlCmdList`: Excel then reads `CommandText` as a literal list of
items, never opens a connection, and the failure surfaces later as a
misleading `0x800A03EC` from `CreatePivotTable`.

Two more traps, both in `excel-pivot-probe.ps1` as worked examples:

- Do **not** set `OLEDBConnection.BackgroundQuery = False` on a cube
  connection — VBA error 5, "Invalid procedure call or argument".
- Refresh through `OLEDBConnection.Refresh()`, not
  `WorkbookConnection.Refresh()` ("Value does not fall within the expected
  range").

MSOLAP on this machine only instantiates inside an Office host: `CreateInstance`
from PowerShell fails `0xC1030001`, so a PowerShell-side ADO probe proves
nothing about the provider. `excel-vba-probe.ps1` runs the probe in Excel's own
process instead. It also needs `HKCU\Software\Microsoft\Office\16.0\Excel\Security\AccessVBOM = 1`.

Kill stray `EXCEL.EXE` before a run: a modal *Analysis Services Connection*
dialog left by a previous attempt blocks the next one, and a leaked COM
instance keeps the workbook locked.

### What the pivot-cache refresh actually asks for

Dragging a dimension field onto a PivotTable sends exactly one statement, and
it is worth reading in full because it exercises four things at once (corpus
case `tests/mdx/04-functions/hierarchize-addcalculatedmembers.mdx`):

```
SELECT NON EMPTY Hierarchize(AddCalculatedMembers({DrilldownLevel({[Product].[All Products]})}))
DIMENSION PROPERTIES PARENT_UNIQUE_NAME ON COLUMNS FROM [Sales]
CELL PROPERTIES VALUE, FORMAT_STRING, LANGUAGE, BACK_COLOR, FORE_COLOR, FONT_FLAGS
```

eMondrian's answer (`x-mdset-ref2.xml`, the same statement) pins all four:

- `Hierarchize` and `AddCalculatedMembers` are identity wrappers here; the
  one-argument `DrilldownLevel(set)` is the members **plus** their children, so
  the answer starts with the `[Product].[All Products]` tuple and then lists
  the first real level. A server that returns only the children has lost the
  hierarchy root the pivot UI reads.
- `DIMENSION PROPERTIES` declares `PARENT_UNIQUE_NAME` in `HierarchyInfo`
  **after** `DisplayInfo`, and every member that has a parent carries it —
  the `(All)` member has none and omits the element.
- `CELL PROPERTIES` are declared in `CellInfo` in the order the client asked;
  only `Value`, `FormatString` (the measure's number format, not the formatted
  value) and `FontFlags` are materialized per cell.
- No axis names a measure, so the query evaluates the cube's default one.
  `DrilldownLevel({[Product].[All Products]}) DIMENSION PROPERTIES …` is
  therefore also a regression test for the default-measure rule: without it the
  answer has tuples and no cells, and the pivot renders empty.

## Environment notes (learned the hard way)

- **ClickHouse `rolap` user.** Recent images restrict passwordless
  `default` to `localhost`, which excludes Docker-NATed host connections.
  `sample-data/foodmart/clickhouse/04-rolap-user.sql` creates
  `rolap`/`rolap` (`HOST ANY`) on first start; the harness and Excel use
  it (`.env`: `CLICKHOUSE_USER/PASSWORD`).
- **eMondrian image**: Tomcat **9** (the WAR is `javax.servlet` — Tomcat 10
  gives `ClassCastException`); entrypoint explodes the WAR and overlays
  config (file bind-mounts into the webapp dir stop Tomcat unpacking it);
  MySQL Connector/J is added (WAR ships pg/clickhouse/hsqldb only);
  `datasources.xml` must be eMondrian-native (`<DataSourceInfo>` +
  `<Catalogs>`, not the `<Info>`-wrapped MS form); healthcheck is a SOAP
  POST (GET `/xmla` is 404).
- **Rust HTTP**: this host's system proxy intercepts even localhost for
  some clients — harness uses `reqwest::Client::builder().no_proxy()`.
- **DuckDB ADBC**: `dbc install duckdb` drops an engine `duckdb.dll`
  whose entrypoint is **`duckdb_adbc_init`** (not `AdbcDriverInit`) — the
  harness tries custom then default (override via
  `ROLAP_DUCKDB_ENTRYPOINT`); DuckDB access is mutex-serialized (parallel
  driver loads crash).
- **docker.io pulls 403** from here — images use the
  `docker.arvancloud.ir` mirror (see compose + Dockerfiles).
- **Excel COM**: never write cells via COM (PSObject-wrapped values fail
  on `Value2`; re-fetched sheet refs needed after `Worksheets.Add()`).
  Data via openpyxl, pivot/queries via COM.

## CI

`.github/workflows/test.yml` is complete but **inactive inside
test-workspace** (GitHub only runs workflows from the repo-root
`.github/`). To enable: copy it to `<repo>/.github/workflows/test.yml`
and run all steps with `working-directory: test-workspace`. It pins the
driver lookup (`ROLAP_DUCKDB_DRIVER`), the `rolap` ClickHouse creds, the
SOAP healthcheck, and the `--entrypoint` DuckDB verify.

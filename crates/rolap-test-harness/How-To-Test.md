# How-To-Test.md — Bring up eMondrian and test rolap against it

This is the hands-on guide. If you want the *plan* (what to build, in what
order) see `PLAN.md`; if you want the *spec* (what "done" means) see
`SPEC.md`. This doc is "I'm sitting at a terminal, walk me through it."

## 0. Prerequisites

- Docker + Docker Compose v2 (`docker compose version`)
- Rust (stable) — `rustup show` from the repo root
- `curl` and a MySQL client (`mysql` CLI or any GUI client) for the manual
  sanity checks in §3
- FoodMart schema/data SQL in place under `sample-data/foodmart/mysql/`
  (see `PLAN.md` Step 0.1 if this directory is still just a README)

## 1. Bring up eMondrian

From the repo root:

```bash
docker compose -f docker/docker-compose.test.yml up -d foodmart-db
```

Wait for MySQL to report healthy (the compose file has a healthcheck):

```bash
docker compose -f docker/docker-compose.test.yml ps
# foodmart-db should show "healthy", not "starting"
```

Then bring up eMondrian itself:

```bash
docker compose -f docker/docker-compose.test.yml up -d emondrian
```

This is the slow step — it's a cold JVM/Tomcat start. Watch the logs if
you want to see it happen rather than just wait:

```bash
docker compose -f docker/docker-compose.test.yml logs -f emondrian
```

Confirm it's actually up:

```bash
curl -s http://localhost:8080/emondrian/xmla
```

Any XML response (even a SOAP fault, since we sent no body) means it's
alive. A connection-refused error means it's still starting — give it
another 30–60 seconds and try again, or check the logs for a real failure.

**If this is slow every time**, see `docs/TESTING.md §7` — three concrete
causes are already identified and fixed at the harness level (don't
re-check reachability per test, don't rebuild the image every run, keep
the container warm across a session). If it's still slow after that, it's
probably a genuinely large query, not the environment.

## 2. Explore FoodMart / eMondrian manually first

Before running any automated tests, get a feel for what's actually in
there — this makes debugging test failures much faster later, because
you'll already know what "correct" looks like.

**Look at the data directly:**

```bash
mysql -h 127.0.0.1 -P 3307 -u mondrian -pmondrian foodmart -e "
  SELECT count(*) FROM sales_fact_1997;
  SELECT DISTINCT the_year FROM time_by_day LIMIT 5;
  SELECT product_family, count(*) FROM product GROUP BY product_family;
"
```

**Ask eMondrian what cubes/measures it knows about** (a `Discover`
request):

```bash
curl -s -X POST http://localhost:8080/emondrian/xmla \
  -H "Content-Type: text/xml" \
  -H 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Discover"' \
  --data '<?xml version="1.0" encoding="UTF-8"?>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">
  <soap:Body>
    <Discover xmlns="urn:schemas-microsoft-com:xml-analysis">
      <RequestType>MDSCHEMA_CUBES</RequestType>
      <Restrictions/>
      <Properties><PropertyList><Format>Tabular</Format></PropertyList></Properties>
    </Discover>
  </soap:Body>
</soap:Envelope>' | xmllint --format -
```

(`xmllint` just pretty-prints the response — install it or pipe to `python3
-c "import sys,xml.dom.minidom;print(xml.dom.minidom.parseString(sys.stdin.read()).toprettyxml())"`
if you don't have it.) You should see `Sales` in there once
`emondrian-config/FoodMart.xml` is filled in per `PLAN.md` Step 0.3.

**Run an actual MDX query** (an `Execute` request):

```bash
curl -s -X POST http://localhost:8080/emondrian/xmla \
  -H "Content-Type: text/xml" \
  -H 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Execute"' \
  --data '<?xml version="1.0" encoding="UTF-8"?>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">
  <soap:Body>
    <Execute xmlns="urn:schemas-microsoft-com:xml-analysis">
      <Command><Statement>
        SELECT {[Measures].[Unit Sales]} ON COLUMNS,
               {[Time].[1997].Children} ON ROWS
        FROM [Sales]
      </Statement></Command>
      <Properties><PropertyList>
        <Catalog>FoodMart</Catalog>
        <Format>Multidimensional</Format>
      </PropertyList></Properties>
    </Execute>
  </soap:Body>
</soap:Envelope>' | xmllint --format -
```

You should see an `MDDataSet` with four rows (quarters) and real numbers.
If you get a SOAP fault instead, read the fault string — it usually names
the exact member/cube it couldn't resolve, which tells you whether it's a
schema problem (Step 0.3) or a data problem (Step 0.1).

Every query under `crates/rolap-test-harness/mdx/` is worth running this
way once, by hand, the first time you set up the environment.

## 3. Run the automated harness against it

```bash
cargo test -p rolap-test-harness -- --nocapture
```

What runs right now:

- **`capture_*` tests** (`tests/xmla_compat.rs`) — hit eMondrian for real,
  record the response as a golden snapshot. These should pass once §1–§2
  above work.
- **`clickhouse_smoke.rs` / `duckdb_smoke.rs`** — need
  `docker compose -f docker/docker-compose.test.yml up -d clickhouse` and
  `... run --rm duckdb-loader` respectively first.
- **`compat_*` tests** and **`doris_smoke.rs`** — intentionally
  `#[ignore]`d. There's no `rolap-server` yet (or no Doris connector).
  Ignore this being "not passing" — it's not supposed to pass yet. See
  `PLAN.md`'s non-goals.

First time through, review the snapshots it produced:

```bash
cargo insta review
```

You'll see each captured `MDDataSet` (normalized — session IDs and
timestamps redacted, per `docs/TESTING.md §3`) and can accept or reject
it. Accepted snapshots land in `crates/rolap-test-harness/tests/snapshots/`
— commit those.

## 4. Once rolap-server exists: testing rolap against eMondrian

This is the part that isn't runnable yet (Phase 2/3, `docs/ROADMAP.md`),
but here's what it'll look like when it is, so the shape is familiar:

1. Start `rolap-server` locally (`cargo run -p rolap-server`, or set
   `ROLAP_SERVER_URL` if it's running elsewhere). Because `/xmla` requires
   authentication, also set `ROLAP_USERNAME` and `ROLAP_PASSWORD` to the
   server's configured credentials before running compatibility tests.
2. In `tests/xmla_compat.rs`, remove `#[ignore]` from the `compat_*` test
   for whichever MDX grammar/feature you just implemented — don't
   un-ignore everything at once; un-ignore case by case as each is
   expected to actually pass, per `docs/TESTING.md §6`.
3. `cargo test -p rolap-test-harness compat_ -- --nocapture` runs just
   those. Each one sends the same MDX to both eMondrian and rolap-server,
   normalizes both responses, and diffs them
   (`common::TestEnvironment::execute_mdx_rolap` +
   `pretty_assertions::assert_eq!`).
4. A mismatch prints a readable diff of the two normalized `MDDataSet`
   XML bodies — that's usually enough to tell you whether the bug is in
   MDX parsing, OLAP IR resolution, SQL generation, or cellset formatting,
   depending on which part of the XML is wrong (axis tuples wrong → look
   at member resolution; cell values wrong → look at the compiled SQL via
   `rolap explain`, `docs/CLI.md`).

## 5. Common problems

| Symptom | Likely cause | Where to look |
|---|---|---|
| `curl` to `:8080/emondrian/xmla` connection-refused | Container still starting, or Dockerfile never actually deploys the WAR | `docker compose logs emondrian`; `PLAN.md` Step 0.2 |
| `Discover MDSCHEMA_CUBES` returns no `Sales` cube | `FoodMart.xml` schema not filled in, or eMondrian can't reach it | `emondrian-config/FoodMart.xml`; `PLAN.md` Step 0.3 |
| `Execute` SOAP fault naming a member/cube | Schema references something not in the loaded data, or vice versa | Check `SELECT DISTINCT ...` in MySQL against the schema's level definitions |
| `mysql` connection refused on `3307` | `foodmart-db` not healthy yet, or you used port `3306` (that's `docker-compose.dev.yml`'s ClickHouse-adjacent default, not this file's) | `docker compose -f docker/docker-compose.test.yml ps` |
| Every test in the binary is slow, not just the first | The `OnceCell` reachability-check fix isn't actually being hit — check you're not creating a fresh `TestEnvironment` some other way | `crates/rolap-test-harness/tests/common/mod.rs`; `docs/TESTING.md §7` |
| `cargo insta review` shows every snapshot as new/changed on every run | A field wasn't normalized (new non-deterministic value leaking through) | Add it to `normalize_xmla_response` in `common/mod.rs`, or an `insta` redaction |

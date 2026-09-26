# FoodMart ClickHouse fixture

TODO (Phase 0/3, `docs/ROADMAP.md`): a ClickHouse-native schema equivalent
to the MySQL FoodMart fixture in `../mysql/`, plus the same data, so the
same MDX corpus produces comparable results on both backends. ClickHouse
runs every `*.sql` file here (via `docker-entrypoint-initdb.d`) on first
container start, in filename order — keep numeric prefixes.

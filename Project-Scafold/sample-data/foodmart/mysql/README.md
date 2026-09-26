# FoodMart MySQL fixture

TODO (Phase 0, `docs/ROADMAP.md`): drop the standard FoodMart data loader's
schema + data SQL here as `01-schema.sql` and `02-data.sql`. MySQL's
`docker-entrypoint-initdb.d` convention runs every `*.sql`/`*.sh` file in
this directory, in filename order, on first container start — keep the
numeric prefixes so schema always loads before data.

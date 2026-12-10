# CLI Design (`rolap`)

The CLI is a first-class product surface — an operational control plane with
a stable UX, in the spirit of `rpk` for Redpanda — not a thin wrapper around
REST endpoints. It talks to the server over REST/local IPC and reads/writes
config directly where appropriate (e.g. `rolap init` scaffolding files
before a server even exists).

```
                     ┌─────────────────────────┐
                     │        rolap CLI        │
                     │ install / init / start  │
                     │ migrate / configure     │
                     │ license / schema        │
                     │ cube / datasource       │
                     │ user / role             │
                     │ query / diagnose        │
                     │ cluster / backup        │
                     └────────────┬────────────┘
                                  │  REST / local IPC / config
                     ┌────────────▼────────────┐
                     │       rolap server       │
                     │ XMLA │ Semantic │ Planner│
                     │        │ Connector       │
                     └──────────────────────────┘
```

## Command tree

```
rolap init                        # scaffold a project: config + example schema
rolap install                     # (package-manager style) install the server as a service
rolap start / stop / status       # process lifecycle

rolap migrate                     # control-plane schema migrations (embedded Turso by default, Postgres for HA)

rolap datasource add|list|test    # register a ClickHouse/Doris connection
rolap cube list|show|validate     # inspect the semantic model
rolap schema pull|push|diff       # GitOps: sync YAML schema with the running server
rolap user add|list               # user management
rolap role add|grant|list         # RBAC

rolap query <mdx>                 # run an MDX query, print the MDDataSet/result
rolap query history [--user ...] # show recent logged queries (docs/OBSERVABILITY.md)
rolap explain <mdx>               # print compiled SQL without executing

rolap license activate <key>      # online activation
rolap license request             # generate license-request.json (air-gapped)
rolap license import <file>       # import a signed offline entitlement
rolap license status              # show current tier/expiry

rolap diagnose                    # collect logs/config/version for support
rolap doctor                      # self-check: connectivity, config sanity, schema validity

rolap cluster status|join         # (Business/Enterprise) multi-node ops
rolap backup create|restore       # control-plane backup/restore
```

## Design principles

- **Installation should be as close to zero-friction as possible**: a single
  static binary download, plus first-class package-manager listings, plus a
  Docker image — not "clone the repo and build it."
- **Config deserves a real CLI**, not hand-edited YAML as the only path —
  `rolap.yaml` is the source of truth, but every value is also settable via
  flags/env for containerized/CI use.
- **Designed for CI/CD from day one**: every command that mutates state
  supports a non-interactive, scriptable mode (`--yes`, machine-readable
  `--output json`), so `rolap schema push` and friends work unattended in a
  pipeline.
- **`rolap doctor`** exists specifically because ROLAP deployments fail in
  the connectivity/config layer far more often than in the query engine —
  it should catch "can't reach ClickHouse," "schema references an unknown
  dimension," "license expired" before the user hits it via a cryptic XMLA
  fault in Excel.
- **License management is first-class**, not buried under `config`, because
  license state directly affects which commands/features are even available.

## Technology

- `clap` (derive API) for argument parsing.
- Structured, scriptable output as a first-class option (`--output json`) on
  every command, not just a human-readable table.

## GitOps CI (`rolap cube validate`)

`rolap cube validate` is designed as a headless CI gatekeeper for pull requests
touching semantic schemas or MDX query corpora:

```bash
# Offline L1–L3b semantic + RBAC check + MDX compile regression against ClickHouse dialect
rolap cube validate \
  --schema schemas/ \
  --mdx-dir test-workspace/tests/mdx/ \
  --dialect clickhouse \
  --output json

# Include live L4 physical table/column checks against a staging rolap-server
rolap cube validate \
  --schema schemas/sales_cube.yaml \
  --server http://127.0.0.1:8081 \
  --token "$ROLAP_TOKEN" \
  --fail-on-warning
```

### Exit codes

- `0`: All schema checks (L1–L3b, plus L4 when `--server` is set) and all
  `--mdx-dir` compilation checks passed.
- `1`: One or more semantic/RBAC/physical validation errors, MDX regression
  failures, or warnings (when `--fail-on-warning` is set).
- `2`: Invalid CLI arguments, unknown dialect, or unreadable schema / `--mdx-dir` path.

### Implemented control commands

- `rolap cube list [--schema <file|dir>] [--output text|json]`
- `rolap cube show <name> [--schema <file|dir>] [--output text|json]`
- `rolap cube validate [--schema ...] [--mdx-dir ...] [--dialect clickhouse|doris|starrocks|duckdb] [--server ...] [--token ...] [--fail-on-warning] [--output text|json]`
- `rolap explain <mdx> [--schema ...] [--dialect clickhouse|doris|starrocks|duckdb] [--output text|json]`
- `rolap doctor [--schema ...] [--server ...] [--token ...] [--output text|json]`
- `rolap query <mdx> [--schema ...]`


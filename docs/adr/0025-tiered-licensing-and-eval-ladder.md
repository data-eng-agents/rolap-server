# ADR-0025: Refined Tiered Licensing and Self-Serve Server Evaluation Ladder

**Status:** Accepted
**Date:** 2026-12-04

## Context

`docs/LICENSING.md` originally listed four tiers with coarse placeholder pricing (~$300–500/mo Professional, ~$1k–2k/mo Business, ~$25k–75k/yr Enterprise) and no explicit self-serve server evaluation tier or per-seat option. Meanwhile, `XLTable-Features.md` proposed an adoption-tested commercial ladder built for classic Excel/Power BI teams: a zero-friction Community tier, a generous time-boxed team server evaluation, affordable team/per-user SaaS/self-hosted pricing, and enterprise custom contracts.

At the same time, two core project invariants must remain untouched:
- **Never gate core engine correctness (`AGENTS.md` / `docs/LICENSING.md`)**: XMLA, MDX, ClickHouse, StarRocks, Doris, DuckDB/Iceberg, Browser Pivot, and single-node deployments are always free and open under Apache 2.0.
- **No phone-home dependency on the query path**: entitlements verify offline via Ed25519 signatures (`rolap-license`).

## Decision

Refine `docs/LICENSING.md` to establish a 5-stage adoption ladder while keeping all licensing checks strictly outside `rolap-ir`/`rolap-xmla`/`rolap-sql`:

1. **Community / Local Desktop (Free forever, Apache 2.0):** Single-node server + `OlapAssist Studio`, unlimited cubes/rows, Excel XMLA, Power Query bridge, Browser Pivot + `.xlsx`/`.odc` export, ClickHouse/StarRocks/Doris/DuckDB+Iceberg REST.
2. **Server Eval (90-day free trial, up to 10 users):** Full server sharing features (`Browser Pivot` report sharing, multi-user audit, scheduled retention) unlocked for easy team pilots.
3. **Professional ($400/mo flat OR $20/user/mo):** Multi-user Browser Pivot & link sharing, Role-Based Access Control (dynamic RLS), Governed MCP server (`rolap-mcp`), PG-wire endpoint (`rolap-pgwire`), `.xlsx`/`.odc` team bundles.
4. **Business ($30/user/mo):** SSO (OIDC/SAML/Active Directory), Postgres HA multi-node audit & shared cache, automated Iceberg maintenance durable task schedules, usage dashboards.
5. **Enterprise (Custom / ~$25k–$75k+/yr):** Air-gapped offline Ed25519 licensing, custom SLA, VPC / on-prem cluster deployment, OTLP enterprise SIEM forwarding, compliance audit exports.

## Consequences

- Teams can start locally with zero friction (`Community`) and evaluate team sharing/MCP/PG-wire risk-free for 90 days before procurement.
- `rolap-license` entitlement claims gain structured `tier` (`community`, `eval`, `professional`, `business`, `enterprise`) and `max_seats` metadata while remaining offline-verifiable.
- Core query latency and stability are never impacted by license checks.

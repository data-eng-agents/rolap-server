# Licensing & Commercial Architecture

## Model

Single `rolap` binary, all features compiled in, gated by a cryptographic
entitlement check — not separate builds per tier, and not license checks
scattered through business logic. The query engine itself never asks "am I
licensed to run this MDX query"; only operational/enterprise features check
entitlements, at their entry points.

## Tiers

Implemented per [`ADR-0025`](adr/0025-tiered-licensing-and-eval-ladder.md) as a five-stage adoption ladder while keeping the core query engine open and un-gated:

| Tier | Pricing | Who it's for | Core Query Engine | Unlocks / Governance Scope | Gated? |
|---|---|---|---|---|---|
| **Community** | **Free forever** (Apache 2.0) | Single-node deployments, local `OlapAssist Studio`, evaluation, small teams | Unrestricted (`/xmla`, MDX, ClickHouse, StarRocks, Doris, DuckDB + Iceberg REST, Browser Pivot + `.xlsx`/`.odc` export) | Unlimited cubes, queries & rows on single node | No — unrestricted core engine |
| **Server Eval** | **Free (90-day trial, ≤10 users)** | Team pilots on shared server | Unrestricted | Full team sharing features (Pivot Share Links, role-based previews, Central Event Dispatcher telemetry, retention) | Time-boxed trial token |
| **Professional** | **$400/mo flat** or **$20/user/mo** | Small production BI & AI teams | Unrestricted | Multi-user Browser Pivot sharing, Role-Based Access Control (dynamic RLS), Governed MCP (`rolap-mcp`), PG-Wire BI endpoint (`rolap-pgwire`), `.xlsx`/`.odc` bundles | Yes |
| **Business** | **$30/user/mo** | Multi-team production departments | Unrestricted | SSO (OIDC / SAML / Active Directory), Postgres HA multi-node audit & shared L3 cache, scheduled Iceberg maintenance durable tasks, usage dashboards | Yes |
| **Enterprise** | **Custom** (~$25k–$75k+/yr) | Regulated / air-gapped / large-scale | Unrestricted | Air-gapped offline Ed25519 licensing, custom SLA, VPC / cluster deployment, OTLP SIEM forwarding, compliance audit exports | Yes |

**Community includes the full, unrestricted core query engine**: XMLA, MDX,
Arrow pipeline, ClickHouse, StarRocks, Doris, and DuckDB+Iceberg REST connectors,
Browser Pivot + `.xlsx`/`.odc` export, and single-node deployment.
Deliberately generous — the query engine and all target-database connectors
are never paywalled. Paid tiers unlock *team governance and operational* controls:
multi-user RBAC/RLS, Governed MCP/PG-wire team endpoints, HA, SSO, durable
maintenance automation, and compliance audit exports.

Note: exact pricing figures act as initial commercial guardrails (subject to
commercial packaging), while **Community openness and zero query-path paywalling**
are architectural invariants.

## Mechanism

1. **Entitlement payload**: a signed JSON document describing what a license
   unlocks (tier, seat/node limits, expiry).
2. **Signing**: the license server signs entitlements with an **Ed25519**
   private key, kept server-side only.
3. **Verification**: the `rolap` binary embeds only the **public** key, and
   verifies the locally stored signed token — no network call required to
   *evaluate* whether a feature is licensed.
4. **Distinct from an API key.** The license is not "your account
   credential" and is not "a raw API key baked into config." It's a signed,
   offline-verifiable entitlement token, deliberately decoupled from any
   specific account/credential system so the binary keeps working if our
   licensing backend is briefly unreachable.

## Activation & renewal

- **Online activation**: `rolap license activate <key>` talks to the license
  server once, receives a signed token, stores it locally.
- **Periodic renewal**: token has an expiry; the binary attempts silent
  renewal ahead of expiry.
- **Grace period**: if renewal fails (network issue, billing hiccup), the
  binary keeps operating at the licensed tier for a bounded grace period
  before falling back to Community behavior — never a hard, immediate
  feature cliff.
- **Offline / air-gapped Enterprise**: `rolap license request` generates a
  `license-request.json` the customer sends out-of-band; the customer
  manually imports the signed response with `rolap license import`. No
  outbound network access is required at any point for this flow.

## What's explicitly *not* done

- No "phone home to run a query." The server evaluates queries with zero
  dependency on license-server reachability.
- No storing the customer's raw account/API credential inside the license
  token — the token only encodes entitlements, not identity secrets.
- No paywalling the ClickHouse or Doris connectors, and no paywalling core
  MDX/XMLA correctness. If it's part of "does this product work at all," it's
  Community.

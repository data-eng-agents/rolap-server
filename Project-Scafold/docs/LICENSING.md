# Licensing & Commercial Architecture

## Model

Single `rolap` binary, all features compiled in, gated by a cryptographic
entitlement check — not separate builds per tier, and not license checks
scattered through business logic. The query engine itself never asks "am I
licensed to run this MDX query"; only operational/enterprise features check
entitlements, at their entry points.

## Tiers

| Tier | Who it's for | Gated? |
|---|---|---|
| **Community** (free) | Single-node deployments, evaluation, small teams | No — unrestricted core engine |
| **Professional** | Small production deployments | Yes |
| **Business** | Multi-team production | Yes |
| **Enterprise** | Regulated / air-gapped / large-scale | Yes |

**Community includes the full, unrestricted core query engine**: XMLA, MDX,
Arrow pipeline, ClickHouse and Doris connectors, single-node deployment.
Deliberately generous — the query engine and both target-database connectors
are never paywalled. Paid tiers unlock *operational* controls: HA, SSO,
advanced row-level security, audit logging.

Exact pricing is a business decision outside this repo's scope; see the
commercial architecture discussion for the range under consideration
(roughly Professional ~$300–500/mo, Business ~$1,000–2,000/mo, Enterprise
~$25k–75k+/yr) — treat these as placeholders, not commitments.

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

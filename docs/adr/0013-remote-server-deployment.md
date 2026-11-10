# ADR-0013: Remote deployment keeps XMLA-over-HTTP; adds service install, TLS and capability discovery

**Status:** Proposed
**Date:** 2026-11-10
**Relates to:** ADR-0007 (desktop queries over public XMLA), ADR-0011 (control
plane over HTTP), ADR-0012 (authenticated XMLA data plane)

## Context

The two binaries are now deployed by different people on different schedules:
`rolap-server` runs on a server OS (a service, one box, one maintenance window),
and ROLAP Manager runs on analyst desktops (N machines, whatever version the
user has). The data-plane clients are **Excel and Power BI**, not the manager —
MSOLAP speaks XMLA/SOAP over HTTP and sends HTTP Basic credentials.

Three gaps follow from that split:

1. **Transport.** `rolap-server` binds `0.0.0.0:8081` and speaks cleartext while
   accepting HTTP Basic (ADR-0012). On loopback that is fine; on a network it
   puts a reusable credential on the wire.
2. **Lifecycle.** The server is started from a terminal. There is no unit file,
   no service account, no config path, and logs land in `%TEMP%`, which for a
   service account is `C:\Windows\Temp` — not where an administrator looks and
   not guaranteed to survive.
3. **Contract.** `GET /server/info` reports `version` but the manager never
   checks it, and there is no way for a new manager to discover whether an older
   server serves a page it wants to render. Remote application logs are
   unreadable from the desktop.

The rejected alternatives were: (a) replace the control plane with gRPC
(`tonic` + `prost` + a shared generated-contract crate); (b) stream results over
Arrow Flight; (c) OIDC/JWT with mTLS enrollment and RBAC interceptors.

(a) fails on both ends of the boundary. The data plane has **no gRPC client** —
Excel and Power BI cannot speak it — so gRPC would be a second protocol, a
second auth model and a second port to firewall in order to replace five axum
routes. Worse, its "shared `olap-api` crate, so a breaking change fails at
compile time" property is precisely the coupling this ADR exists to remove: it
forces the manager and the server to ship in lockstep, when the deployment
reality is a server that upgrades once and desktops that upgrade per user.

(b) has no consumer: the desktop grid already parses MDDataSet (ADR-0009), and
large results are handled by XMLA paging, not a second wire format.

(c) is unusable by the primary client: MSOLAP sends Basic, not bearer tokens. It
would also require enrolling a certificate per analyst laptop.

## Decision

Keep HTTP as the only transport on both planes, and decouple the two binaries
through **versioned wire contracts, not shared code**: the server requires TLS
on any non-loopback bind, installs as a service, and advertises its API version
and capabilities so a manager can degrade instead of failing. gRPC, Arrow Flight,
OIDC/JWT and mTLS enrollment are explicitly rejected for v1.

## Consequences

Easier:

- One protocol, one credential model (HTTP Basic) for Excel, Power BI, the
  manager and the test harness. ADR-0012 stays true for remote deployments.
- The manager can ship ahead of the server: it asks what the server supports and
  hides (never hard-errors on) a page an older server does not serve. That is
  what makes "install once on the server, upgrade desktops freely" work.
- The server gains a real installation story: a service account, a config file on
  a platform path, logs beside the data rather than in a per-user temp dir.

Harder / ruled out:

- **No compile-time contract across the boundary.** Every server response shape
  the manager reads must be covered by a test, because a rename no longer fails
  a build. This is the cost of independent release cycles and it is accepted.
- Non-loopback binds now require a certificate. Self-signed certs are rejected by
  Power BI Desktop when the URL uses a hostname, so production needs a
  corporate-CA or public-CA certificate — an operational prerequisite, not
  something the installer can paper over.
- No SSO, no per-user identity, no revocation beyond rotating the shared
  credential. Excel users get row security through cube roles and
  `EffectiveUserName`, which is a `rolap-ir` predicate concern, not an auth
  protocol — so it does not arrive as a side effect of this decision.
- A second admin port is ruled out for now; admin and data share `:8081`.

Revisit if: Power BI **Service** XMLA endpoints (Azure AD tokens) become a
requirement, a deployment needs per-analyst identities, or the manager's control
traffic grows to the point where its payload shape is painful in JSON. Each of
those is a new ADR, not an extension of this one.

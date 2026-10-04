# ADR-0012: Authenticate the XMLA data plane

**Status:** Accepted
**Date:** 2026-10-04

## Context

ADR-0011 kept `/xmla` unauthenticated because gating it was expected to break
the compatibility harness and Excel workbook. After B11, that premise changed:
the compatibility oracle speaks to eMondrian rather than rolap-server, and the
checked-in Excel workflow reads warehouse data through Power Query rather than
through a live Analysis Services connection to `/xmla`. Desktop XMLA and control
calls already carry the configured server credentials.

The remaining alternatives were to leave anonymous MDX execution available, or
to introduce a separate data-plane identity scheme. Anonymous execution exposed
arbitrary MDX-backed warehouse reads to anyone able to reach the server port. A
separate scheme would add credential management without a v1 requirement.

## Decision

Require the same HTTP Basic authentication for `/xmla` as for the control
plane. A missing or incorrect credential returns `401` with a Basic challenge;
a server without configured credentials returns `503`. `/healthz` remains
unauthenticated for orchestration and liveness checks.

## Consequences

- This supersedes ADR-0011 only for unauthenticated `/xmla`; the rest of
  ADR-0011 remains in force.
- Every XMLA caller—including scripts, the desktop app, and compatibility tests—
  must supply valid server credentials.
- Desktop troubleshooting must distinguish unconfigured-server `503` responses
  from wrong-credential `401` responses.
- Real Excel and Power BI client compatibility still requires live-client
  validation; HTTP-level authentication tests do not prove either client’s
  connection workflow.
- Revisit if a deployment needs separate public and administrative listeners,
  a non-Basic authentication scheme, or finer-grained XMLA authorization.

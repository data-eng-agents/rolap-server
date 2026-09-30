# ADR-0007: Desktop query path uses the public XMLA HTTP endpoint

**Status:** Accepted
**Date:** 2026-09-29

## Context

ADR-0006 specified that the desktop app talks to the server over a Unix
domain socket (Windows: TCP loopback) carrying a JSON-RPC-style protocol.
That transport is fine for local management calls (health, schema
list/load), but the Query Console and XMLA Explorer need to execute MDX
and Discover requests — operations the server already exposes publicly at
`POST /xmla` (SOAP). The alternatives were: (a) extend the management IPC
with `execute`/`discover` methods that re-implement the SOAP layer, or
(b) have the desktop speak XMLA over HTTP like any other client
(Excel, Power BI, the test harness).

## Decision

The desktop app executes MDX and Discover requests through the server's
**public `/xmla` HTTP endpoint** (reqwest, proxy bypassed), parsing the
MDDataSet response into a grid. The management IPC socket keeps serving
local-only operations (health, schema files, config).

## Consequences

- **Remote OlapAssistServer support falls out for free**: the endpoint URL
  lives in `OlapAssist.yaml` under `server.url` (Settings page edits it),
  so the desktop can manage a server on another host — impossible with a
  local socket.
- **No protocol duplication**: the desktop exercises the exact SOAP path
  Excel uses, so desktop-driven queries double as compatibility smoke
  tests rather than a parallel implementation that can drift.
- **Cost**: the desktop now depends on `reqwest` + `quick-xml`, and query
  latency includes HTTP + SOAP serialization instead of a local socket
  round-trip. Irrelevant at desktop-interactive scale.
- **Revisit if**: a binary protocol (Arrow Flight, `ms-binxml`) becomes
  necessary for large result sets — then the query path may need its own
  transport again.

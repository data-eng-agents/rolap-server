# ADR-0006: Tauri desktop app for server management

**Status:** Proposed — management-IPC premise superseded by [ADR-0011](0011-control-plane-over-http.md)
**Date:** 2026-09-27

> **Superseded in part (2026-10-01).** The management IPC socket described
> below was never implemented as specified: the socket *server* ended up inside
> the desktop process itself (`crates/rolap-desktop/src/mgmt.rs`) with every
> method stubbed, and `ipc::call` dialled itself. [ADR-0011](0011-control-plane-over-http.md)
> replaces it with an authenticated HTTP control plane and deletes the stub.
> The Tauri decision itself stands.

## Context

The server currently has no management surface — schema loading, query
monitoring, and server health are only observable via logs and direct API
calls. A desktop app is needed for local server management (schema
browsing, query inspection, health monitoring). The app must communicate
with the running server process locally.

## Decision

Use **Tauri** (v2) for the desktop app. The app communicates with the
server over a **Unix domain socket** (Windows: named pipe) — not gRPC, not
localhost TCP. The socket carries a simple JSON-RPC-style protocol.

## Consequences

- **Tauri chosen over Electron/Flutter**: Rust backend shares types with
  the server crates; smaller binary; no Node.js runtime dependency.
- **Unix socket over gRPC**: no proto compilation, no tonic dependency,
  no port conflicts, no firewall prompts. Single-node local communication
  doesn't need gRPC's streaming/load-balancing features.
- **Management UI no longer deferred**: was post-v1; now part of the
  desktop app scope.
- **Revisit if**: multi-node management becomes a requirement (then gRPC
  or a proper API gateway may be warranted).

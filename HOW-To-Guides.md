# How-To Guides

This document contains step-by-step guides for common tasks in OlapAssist.

---

## How to Run OlapAssist Desktop

The **OlapAssist Desktop** is a Tauri-based management application for configuring and monitoring OlapAssist servers.

### Prerequisites

| Requirement | Version/Details |
|-------------|-----------------|
| **OS** | Windows 10/11 (primary), Linux, macOS |
| **Rust** | Stable (latest) — installed via `rustup` |
| **Visual Studio** | 2022 Community + **C++ Desktop Development** workload (for MSVC `link.exe`) |
| **Node.js** | 18+ (for Vue 3 frontend) |
| **Docker Desktop** | Running (for ClickHouse, eMondrian, MySQL) |

> **Note**: On Windows, the MSVC toolchain must be initialized via `vcvarsall.bat` before building/running.

---

### 1. Prepare Configuration

Create an `OlapAssist.yaml` file next to the executable (or set `ROLAP_ASSIST_CONFIG` env var):

```yaml
# OlapAssist.yaml
databases:
  - name: foodmart
    type: clickhouse
    host: localhost
    port: 9000
    user: rolap
    password: rolap
    database: foodmart
    schema: crates/rolap-ir/tests/fixtures/foodmart.yaml
```

**Free version**: Only the first database entry is active.  
**Enterprise version**: Multiple databases allowed; `active` field selects the default.

---

### 2. Start Backend Services (ClickHouse + eMondrian + MySQL)

```bash
# From repo root
docker compose -f test-workspace/docker-compose.test.yml up -d

# Verify services are healthy
docker compose -f test-workspace/docker-compose.test.yml ps
# Expected: clickhouse (healthy), emondrian (healthy), foodmart-db (healthy)

# Quick health check
curl.exe http://localhost:8123/ping   # → "Ok."
curl.exe http://localhost:8080/emondrian/xmla  # → HTTP 405 (eMondrian up)
```

---

### 3. Build & Run (Windows + MSVC)

> **Critical**: You must run inside a shell with the MSVC environment initialized (`vcvarsall.bat`). The Rust `cc` crate needs `link.exe` from the MSVC toolchain.

#### Option A: One-Liner (PowerShell)

```powershell
# Set PATH for cargo
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

# Build + run in one go (MSVC environment initialized inline)
cmd /c "`"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo run -p rolap-desktop"
```

#### Option B: Step-by-Step (for debugging)

```powershell
# 1. Set PATH for cargo
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

# 2. Build in MSVC environment
cmd /c "`"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo build -p rolap-desktop"

# 3. Run the built binary
cmd /c "`"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo run -p rolap-desktop"
```

> **Note**: The backtick-quoted path for `vcvarsall.bat` is required because the path contains spaces.

---

### 4. First Launch — What to Expect

| Step | What Happens |
|------|--------------|
| 1. App starts | Loads `OlapAssist.yaml` from executable directory |
| 2. No databases? | **Server Configuration dialog opens automatically** |
| 3. Add Database | Click "Add Database" → fill form (name, host, port, credentials, schema path) |
| 4. Set Active | Click "Set Active" on your database row |
| 5. Schema Editor | Opens with sidebar (file list) + editor pane |
| 6. Server Status | Sidebar shows "Connected"/"Disconnected" badge |

---

### 5. Run the Backend Server Separately (for full E2E)

The desktop app manages configuration; the query engine runs in `rolap-server`:

```powershell
# Terminal 1: Start OlapAssist Server
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$env:ROLAP_SCHEMA = "crates/rolap-ir/tests/fixtures/foodmart.yaml"
$env:ROLAP_CLICKHOUSE_ENDPOINT = "localhost:9000"
$env:ROLAP_CLICKHOUSE_USER = "rolap"
$env:ROLAP_CLICKHOUSE_PASSWORD = "rolap"
$env:ROLAP_CLICKHOUSE_DATABASE = "foodmart"

cmd /c "`"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo run -p rolap-server"
```

Server binds to `http://localhost:8081/xmla` — point Excel/Power BI here.

---

### 6. Verify End-to-End

```bash
# Test MDX query via CLI
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$env:ROLAP_SCHEMA = "crates/rolap-ir/tests/fixtures/foodmart.yaml"
$env:ROLAP_CLICKHOUSE_ENDPOINT = "localhost:9000"
$env:ROLAP_CLICKHOUSE_USER = "rolap"
$env:ROLAP_CLICKHOUSE_PASSWORD = "rolap"
$env:ROLAP_CLICKHOUSE_DATABASE = "foodmart"

cargo run -p rolap-cli --quiet -- query "SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Time].[1997].Children} ON ROWS FROM [Sales]"
# Expected: row 0: 16, row 1: 15 (Q1, Q2 1997)
```

---

## Troubleshooting

| Error | Cause | Fix |
|-------|-------|-----|
| `link.exe` not found / LNK1120 | MSVC not in PATH | Run inside `vcvarsall.bat` shell (see commands above) |
| `clang-cl.exe` not found | `aegis` crate needs clang-cl | Ignore — only affects `aegis` (audit crate), not desktop app |
| `OlapAssist.yaml` not found | Config not in executable dir | Place `OlapAssist.yaml` next to `rolap-desktop.exe` or set `ROLAP_ASSIST_CONFIG` |
| Port 8081 refused | `rolap-server` not running | Start server in separate terminal (see step 5) |
| ClickHouse connection refused | Container not up | `docker compose -f test-workspace/docker-compose.test.yml up -d clickhouse` |
| `link.exe` exit code 1120 / 1207 | PDB corruption | `cargo clean -p rolap-desktop` then rebuild |

---

## Quick Reference Card

```powershell
# ── One-liner: Build & Run Desktop App ──
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
cmd /c "`"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo run -p rolap-desktop"

# ── Start Backend Stack ──
docker compose -f test-workspace/docker-compose.test.yml up -d

# ── Run Query Engine Server ──
$env:ROLAP_SCHEMA="crates/rolap-ir/tests/fixtures/foodmart.yaml"
$env:ROLAP_CLICKHOUSE_ENDPOINT="localhost:9000"
$env:ROLAP_CLICKHOUSE_USER="rolap"
$env:ROLAP_CLICKHOUSE_PASSWORD="rolap"
$env:ROLAP_CLICKHOUSE_DATABASE="foodmart"
cmd /c "vcvarsall x64 && cargo run -p rolap-server"
```

---

## Related Guides

- [How to Run OlapAssist Server](How-to-Run-Server.md)
- [How to Write MDX Queries](How-to-Write-MDX.md)
- [How to Define Schemas](How-to-Define-Schemas.md)
- [How to Run Compatibility Tests](How-to-Run-Tests.md)
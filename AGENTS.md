# AGENTS.md — ROLAP

## Environment

- Rust toolchain is installed at `%USERPROFILE%\.cargo\bin` (e.g. `C:\Users\Darya-PC\.cargo\bin`).
- This path is NOT on `PATH` by default in the agent shell. Prefix every Rust command, e.g.:
  ```powershell
  $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"; cargo --version
  ```
  or invoke directly via `& "$env:USERPROFILE\.cargo\bin\cargo.exe" ...`.
- Docker Desktop + Docker Compose v5 and Git are available.

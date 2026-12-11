# OlapAssist Power BI Custom Connector (`.mez` / DirectQuery)

This directory packages the Power Query M DirectQuery connector for OlapAssist (`packaging/powerbi/OlapAssist.pq`) and the `.mez` zip packager script (`scripts/build-powerbi-mez.ps1`).

## Quick Start (Windows + Power BI Desktop)

1. Package `.mez`:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/build-powerbi-mez.ps1
   ```
   Output: `packaging/powerbi/bin/OlapAssist.mez`.

2. Install into Power BI Desktop custom connectors folder:
   `%USERPROFILE%\Documents\Power BI Desktop\Custom Connectors\OlapAssist.mez`

3. In Power BI Desktop: **File -> Options and settings -> Options -> Security -> Data Extensions -> Allow any extension to load without validation or warning**.

4. Start `rolap-server` with Arrow Flight SQL enabled:
   ```powershell
   $env:ROLAP_FLIGHT_ENABLED = "1"
   $env:ROLAP_FLIGHT_BIND = "127.0.0.1:8815"
   ```

## Authentication UX Modes (Power Query M)

| Mode | Server Config | Client Auth in Power BI / M | Best For |
| --- | --- | --- | --- |
| **Loopback Dev Basic** | `ROLAP_USERNAME` / `ROLAP_PASSWORD` on `127.0.0.1:8815` | Select *Basic* username & password | Single-user local testing |
| **Multi-User TLS + Basic** | `ROLAP_USERS_JSON` or `[[users]]` + `ROLAP_TLS_CERT`/`ROLAP_TLS_KEY` | *Basic* per analyst; server enforces `ADR-0001` RLS | Shared gateways & team deployments |
| **OIDC Bearer JWT / `.mez` OAuth2** | `ROLAP_OIDC_ISSUER` / `ROLAP_OIDC_JWKS_URL` + `ROLAP_OIDC_AUDIENCE` | IdP OAuth2 bearer JWT (`roles` / `groups` + `$user.*` RLS) | SSO / Microsoft Entra / Keycloak |
| **XMLA Gateway Impersonation** | `ROLAP_TRUSTED_SERVICE_PRINCIPALS` + TLS | Service gateway passes `<EffectiveUserName>` | Power BI Service scheduled refresh |

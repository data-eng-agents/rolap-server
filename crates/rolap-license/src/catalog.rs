//! Commercial pricing plans, engine entitlements, and free ClickHouse guarantee (`ADR-0025`).

use serde::{Deserialize, Serialize};

use crate::LicenseTier;

/// User-facing commercial plans displayed in Desktop UI & APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanSlug {
    Community,
    Pro,
    Enterprise,
}

impl PlanSlug {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Community => "community",
            Self::Pro => "pro",
            Self::Enterprise => "enterprise",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Community => "Community",
            Self::Pro => "Pro",
            Self::Enterprise => "Enterprise",
        }
    }

    pub fn from_tier(tier: LicenseTier) -> Self {
        match tier {
            LicenseTier::Community => Self::Community,
            LicenseTier::ServerEval | LicenseTier::Professional => Self::Pro,
            LicenseTier::Business | LicenseTier::Enterprise => Self::Enterprise,
        }
    }
}

/// Billing cadence (`Annual` reflects a 21% per-user discount over `Monthly`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BillingCycle {
    #[default]
    Annual,
    Monthly,
}

/// Pricing metadata for one commercial plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanPricing {
    pub plan: PlanSlug,
    pub name: &'static str,
    pub subtitle: &'static str,
    pub annual_per_user_usd: u32,
    pub monthly_per_user_usd: u32,
    pub annual_discount_pct: u32,
    pub default_seats: u32,
    pub max_devices_per_user: Option<u32>,
    pub trial_days: u32,
    pub free_engines: &'static [&'static str],
    pub unlocked_engines: &'static [&'static str],
}

/// Authoritative pricing & engine packaging catalog.
pub fn pricing_catalog() -> Vec<PlanPricing> {
    vec![
        PlanPricing {
            plan: PlanSlug::Community,
            name: "Community",
            subtitle: "Free forever · Apache 2.0",
            annual_per_user_usd: 0,
            monthly_per_user_usd: 0,
            annual_discount_pct: 0,
            default_seats: 1,
            max_devices_per_user: None,
            trial_days: 0,
            free_engines: &["clickhouse"],
            unlocked_engines: &["clickhouse"],
        },
        PlanPricing {
            plan: PlanSlug::Pro,
            name: "Pro",
            subtitle: "Individual & BI Teams",
            annual_per_user_usd: 19,
            monthly_per_user_usd: 24,
            annual_discount_pct: 21,
            default_seats: 5,
            max_devices_per_user: Some(2),
            trial_days: 14,
            free_engines: &["clickhouse"],
            unlocked_engines: &[
                "clickhouse",
                "doris",
                "starrocks",
                "duckdb",
                "delta",
                "parquet_s3",
                "ducklake",
            ],
        },
        PlanPricing {
            plan: PlanSlug::Enterprise,
            name: "Enterprise",
            subtitle: "Organizations & Lakehouse Governance",
            annual_per_user_usd: 39,
            monthly_per_user_usd: 49,
            annual_discount_pct: 21,
            default_seats: 10,
            max_devices_per_user: Some(3),
            trial_days: 14,
            free_engines: &["clickhouse"],
            unlocked_engines: &[
                "clickhouse",
                "doris",
                "starrocks",
                "duckdb",
                "iceberg_rest",
                "delta",
                "parquet_s3",
                "ducklake",
            ],
        },
    ]
}

/// Structured denial returned when registering a paid connector without an active entitlement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineEntitlementDenial {
    pub engine: String,
    pub code: &'static str,
    pub required_plan: PlanSlug,
    pub trial_eligible: bool,
    pub message: String,
}

/// Engines unlocked for the given active tier (`trial_active` unlocks Iceberg REST
/// evaluation alongside Pro warehouse engines for 14 days).
pub fn unlocked_engines_for(tier: LicenseTier, is_trial: bool) -> Vec<&'static str> {
    match tier {
        LicenseTier::Community => vec!["clickhouse"],
        LicenseTier::ServerEval => vec![
            "clickhouse",
            "doris",
            "starrocks",
            "duckdb",
            "iceberg_rest",
            "delta",
            "parquet_s3",
            "ducklake",
        ],
        LicenseTier::Professional => {
            if is_trial {
                vec![
                    "clickhouse",
                    "doris",
                    "starrocks",
                    "duckdb",
                    "iceberg_rest",
                    "delta",
                    "parquet_s3",
                    "ducklake",
                ]
            } else {
                vec![
                    "clickhouse",
                    "doris",
                    "starrocks",
                    "duckdb",
                    "delta",
                    "parquet_s3",
                    "ducklake",
                ]
            }
        }
        LicenseTier::Business | LicenseTier::Enterprise => vec![
            "clickhouse",
            "doris",
            "starrocks",
            "duckdb",
            "iceberg_rest",
            "delta",
            "parquet_s3",
            "ducklake",
        ],
    }
}

/// Checks whether a datasource/database engine kind is allowed under the current entitlement.
///
/// Invariant (`ADR-0025`): `clickhouse` NEVER requires a commercial license.
pub fn check_engine_entitlement(
    tier: LicenseTier,
    is_trial: bool,
    trial_eligible: bool,
    engine_kind: &str,
) -> Result<(), EngineEntitlementDenial> {
    let normalized = engine_kind.trim().to_ascii_lowercase();
    if normalized == "clickhouse" {
        return Ok(());
    }

    let allowed = unlocked_engines_for(tier, is_trial);
    if allowed.iter().any(|k| *k == normalized) {
        return Ok(());
    }

    let required_plan = match normalized.as_str() {
        "iceberg_rest" | "iceberg" => PlanSlug::Enterprise,
        _ => PlanSlug::Pro,
    };

    let trial_hint = if trial_eligible {
        " Start your one-time 14-day free trial or activate a license key on the Plans page."
    } else {
        " ClickHouse remains free forever. Activate a license key on the Plans page to unlock this engine."
    };

    Err(EngineEntitlementDenial {
        engine: normalized.clone(),
        code: match required_plan {
            PlanSlug::Enterprise => "license.engine_requires_enterprise",
            _ => "license.engine_requires_pro",
        },
        required_plan,
        trial_eligible,
        message: format!(
            "Engine '{normalized}' requires OlapAssist {} tier.{trial_hint}",
            required_plan.display_name()
        ),
    })
}

/// High-level feature capabilities unlocked for the active tier.
pub fn unlocked_features_for(tier: LicenseTier, is_trial: bool) -> Vec<&'static str> {
    let mut out = vec![
        "clickhouse",
        "server_dashboard",
        "xmla_mdx",
        "excel_odc",
        "visual_cube_designer",
        "browser_pivot",
        "csv_xlsx_export",
    ];
    if tier.has_team_controls() {
        out.extend([
            "doris",
            "starrocks",
            "duckdb_federation",
            "powerbi_directquery_flightsql",
            "pgwire_sql",
            "xmla_tabular_dax",
            "governed_mcp",
            "pivot_share_links",
            "dynamic_rls",
        ]);
    }
    if is_trial || tier.has_ha_cluster() {
        out.extend([
            "iceberg_rest",
            "oidc_sso",
            "durable_tasks_automation",
            "postgres_ha_audit",
        ]);
    }
    if tier.has_enterprise_sso() {
        out.extend(["offline_signed_lic", "otel_siem_export"]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clickhouse_is_always_free_forever() {
        assert!(check_engine_entitlement(LicenseTier::Community, false, true, "clickhouse").is_ok());
        assert!(check_engine_entitlement(LicenseTier::Community, false, false, "ClickHouse").is_ok());
    }

    #[test]
    fn community_gates_paid_engines_with_structured_required_plan() {
        for engine in ["doris", "starrocks", "duckdb"] {
            let err = check_engine_entitlement(LicenseTier::Community, false, true, engine)
                .expect_err("paid engine must require Pro");
            assert_eq!(err.required_plan, PlanSlug::Pro);
            assert_eq!(err.code, "license.engine_requires_pro");
            assert!(err.trial_eligible);
        }
        let ice = check_engine_entitlement(LicenseTier::Community, false, false, "iceberg_rest")
            .expect_err("iceberg_rest requires Enterprise or trial");
        assert_eq!(ice.required_plan, PlanSlug::Enterprise);
        assert_eq!(ice.code, "license.engine_requires_enterprise");
        assert!(!ice.trial_eligible);
    }

    #[test]
    fn trial_unlocks_pro_and_iceberg_engines_for_eval() {
        for engine in ["clickhouse", "doris", "starrocks", "duckdb", "iceberg_rest"] {
            assert!(
                check_engine_entitlement(LicenseTier::ServerEval, true, false, engine).is_ok(),
                "{engine} must work during active trial"
            );
        }
    }
}

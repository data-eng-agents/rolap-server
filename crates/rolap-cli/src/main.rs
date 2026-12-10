//! The `rolap` CLI: a first-class operational control plane and GitOps CI
//! gatekeeper (`rolap cube validate`, `rolap cube list`, `rolap cube show`,
//! `rolap explain`, `rolap doctor`, `rolap query`). See `docs/CLI.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum OutputFormat {
    Text,
    Json,
}

#[derive(Parser)]
#[command(
    name = "rolap",
    version,
    about = "Rust ROLAP server & GitOps CLI for Excel/Power BI over ClickHouse/Doris/StarRocks"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Scaffold a new rolap project (config + example schema).
    Init,
    /// Start the rolap server.
    Start,
    /// Stop the running rolap server.
    Stop,
    /// Show server status.
    Status,
    /// Run control-plane schema migrations.
    Migrate,
    /// Manage data source connections.
    Datasource {
        #[command(subcommand)]
        action: DatasourceAction,
    },
    /// Inspect and validate the semantic model (cubes).
    Cube {
        #[command(subcommand)]
        action: CubeAction,
    },
    /// Run an MDX query and print the result.
    Query {
        /// The MDX query text.
        mdx: String,
        /// Optional schema file or directory (defaults to ROLAP_SCHEMA or schemas/examples/sales_cube.yaml).
        #[arg(long)]
        schema: Option<String>,
    },
    /// Print the SQL an MDX query compiles to, without executing it.
    Explain {
        /// The MDX query text.
        mdx: String,
        /// Schema file or directory (defaults to ROLAP_SCHEMA or schemas/examples/sales_cube.yaml).
        #[arg(long)]
        schema: Option<String>,
        /// Target SQL dialect (clickhouse, doris, starrocks, duckdb).
        #[arg(long, default_value = "clickhouse")]
        dialect: String,
        /// Output format (text or json).
        #[arg(long, short = 'o', value_enum, default_value = "text")]
        output: OutputFormat,
    },
    /// License management.
    License {
        #[command(subcommand)]
        action: LicenseAction,
    },
    /// Self-check connectivity, config, and schema validity.
    Doctor {
        /// Schema file or directory (defaults to ROLAP_SCHEMA or schemas/examples/sales_cube.yaml).
        #[arg(long)]
        schema: Option<String>,
        /// Optional running server base URL to probe (/healthz), e.g. http://127.0.0.1:8081.
        #[arg(long)]
        server: Option<String>,
        /// Optional bearer token for authenticated server endpoints (or ROLAP_TOKEN env).
        #[arg(long)]
        token: Option<String>,
        /// Output format (text or json).
        #[arg(long, short = 'o', value_enum, default_value = "text")]
        output: OutputFormat,
    },
}

#[derive(Subcommand)]
enum DatasourceAction {
    Add,
    List,
    Test,
}

#[derive(Subcommand)]
enum CubeAction {
    /// List cubes in a schema file or directory.
    List {
        #[arg(long)]
        schema: Option<String>,
        #[arg(long, short = 'o', value_enum, default_value = "text")]
        output: OutputFormat,
    },
    /// Show detailed measures, dimensions, and roles for one cube.
    Show {
        name: String,
        #[arg(long)]
        schema: Option<String>,
        #[arg(long, short = 'o', value_enum, default_value = "text")]
        output: OutputFormat,
    },
    /// Headless GitOps CI gatekeeper: validate schemas (L1-L3b, optional L4 via --server)
    /// and execute compile-time MDX corpus regressions (--mdx-dir).
    ///
    /// Exit codes: 0 = pass, 1 = validation or MDX regression failure, 2 = IO/config error.
    Validate {
        /// Schema YAML file or directory (defaults to ROLAP_SCHEMA or schemas/examples/sales_cube.yaml).
        #[arg(long)]
        schema: Option<String>,
        /// Optional directory of `.mdx` corpus files to parse, resolve, lower, and compile.
        #[arg(long)]
        mdx_dir: Option<String>,
        /// SQL dialect for MDX corpus compilation (clickhouse, doris, starrocks, duckdb).
        #[arg(long, default_value = "clickhouse")]
        dialect: String,
        /// Optional running server URL for live L4 physical schema validation (`POST /schema/validate`).
        #[arg(long)]
        server: Option<String>,
        /// Optional bearer token for `--server` authentication (or ROLAP_TOKEN env).
        #[arg(long)]
        token: Option<String>,
        /// Treat warnings (such as unreachable L4 server) as CI failure (exit code 1).
        #[arg(long)]
        fail_on_warning: bool,
        /// Output format (text or json).
        #[arg(long, short = 'o', value_enum, default_value = "text")]
        output: OutputFormat,
    },
}

#[derive(Subcommand)]
enum LicenseAction {
    Activate { key: String },
    Request,
    Import { file: String },
    Status,
}

#[derive(Debug, Clone, Serialize)]
struct ValidationDiagnostic {
    file: String,
    level: String,
    rule: String,
    path: String,
    line: usize,
    severity: String,
    message: String,
}

#[derive(Debug, Clone, Serialize)]
struct SchemaValidationReport {
    file: String,
    ok: bool,
    cubes: Vec<String>,
    diagnostics: Vec<ValidationDiagnostic>,
}

#[derive(Debug, Clone, Serialize)]
struct MdxCorpusCaseReport {
    file: String,
    dialect: String,
    ok: bool,
    sql_preview: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ValidateSummary {
    ok: bool,
    exit_code: u8,
    schemas_checked: usize,
    schemas_failed: usize,
    warnings: usize,
    mdx_checked: usize,
    mdx_failed: usize,
    schemas: Vec<SchemaValidationReport>,
    mdx_cases: Vec<MdxCorpusCaseReport>,
}

#[derive(Debug, Clone, Serialize)]
struct DoctorCheck {
    name: String,
    ok: bool,
    severity: String,
    detail: String,
}

#[derive(Debug, Clone, Serialize)]
struct DoctorReport {
    ok: bool,
    checks: Vec<DoctorCheck>,
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();

    match dispatch(cli).await {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(2)
        }
    }
}

async fn dispatch(cli: Cli) -> anyhow::Result<ExitCode> {
    match cli.command {
        Command::Init => anyhow::bail!("rolap init is not yet implemented"),
        Command::Start => anyhow::bail!("rolap start is not yet implemented"),
        Command::Stop => anyhow::bail!("rolap stop is not yet implemented"),
        Command::Status => anyhow::bail!("rolap status is not yet implemented"),
        Command::Migrate => anyhow::bail!("rolap migrate is not yet implemented"),
        Command::Datasource { .. } => anyhow::bail!("rolap datasource is not yet implemented"),
        Command::License { .. } => {
            anyhow::bail!("rolap license is not yet implemented (see docs/LICENSING.md)")
        }
        Command::Cube { action } => match action {
            CubeAction::List { schema, output } => run_cube_list(schema.as_deref(), output),
            CubeAction::Show {
                name,
                schema,
                output,
            } => run_cube_show(&name, schema.as_deref(), output),
            CubeAction::Validate {
                schema,
                mdx_dir,
                dialect,
                server,
                token,
                fail_on_warning,
                output,
            } => {
                run_cube_validate(
                    schema.as_deref(),
                    mdx_dir.as_deref(),
                    &dialect,
                    server.as_deref(),
                    token.as_deref(),
                    fail_on_warning,
                    output,
                )
                .await
            }
        },
        Command::Query { mdx, schema } => {
            run_query(&mdx, schema.as_deref()).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Explain {
            mdx,
            schema,
            dialect,
            output,
        } => run_explain(&mdx, schema.as_deref(), &dialect, output),
        Command::Doctor {
            schema,
            server,
            token,
            output,
        } => run_doctor(schema.as_deref(), server.as_deref(), token.as_deref(), output).await,
    }
}

fn default_schema_path() -> String {
    std::env::var("ROLAP_SCHEMA")
        .unwrap_or_else(|_| "schemas/examples/sales_cube.yaml".to_string())
}

fn is_valid_dialect(dialect: &str) -> bool {
    matches!(dialect, "clickhouse" | "doris" | "starrocks" | "duckdb")
}

fn capabilities_for(dialect: &str) -> rolap_connector::Capabilities {
    let dialect_id = match dialect {
        "doris" => "doris",
        "starrocks" => "starrocks",
        "duckdb" => "duckdb",
        _ => "clickhouse",
    };
    rolap_connector::Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: matches!(dialect, "clickhouse" | "doris" | "starrocks"),
        approx_aggregations: true,
        supports_cte: true,
        supports_window_functions: true,
        supports_rollup_grouping_sets: true,
        supports_array_join: dialect == "clickhouse",
        supports_query_comment_tags: true,
        supports_kill_query: matches!(dialect, "clickhouse" | "doris" | "starrocks"),
        supports_iceberg_external: matches!(dialect, "duckdb" | "starrocks" | "clickhouse"),
        dialect_id,
    }
}

fn collect_files_with_ext(root: &Path, exts: &[&str]) -> anyhow::Result<Vec<PathBuf>> {
    if !root.exists() {
        anyhow::bail!("path does not exist: {}", root.display());
    }
    let mut out = Vec::new();
    if root.is_file() {
        out.push(root.to_path_buf());
        return Ok(out);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir)
            .map_err(|e| anyhow::anyhow!("cannot read directory {}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                let matched = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|ext| exts.iter().any(|wanted| ext.eq_ignore_ascii_case(wanted)))
                    .unwrap_or(false);
                if matched {
                    out.push(path);
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

fn load_merged_model(schema_arg: Option<&str>) -> anyhow::Result<rolap_semantic::SemanticModel> {
    let target = schema_arg
        .map(str::to_string)
        .unwrap_or_else(default_schema_path);
    let files = collect_files_with_ext(Path::new(&target), &["yaml", "yml"])?;
    if files.is_empty() {
        anyhow::bail!("no YAML schema files found under {target}");
    }
    let mut cubes = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| anyhow::anyhow!("cannot read schema {}: {e}", path.display()))?;
        let model = rolap_semantic::SemanticModel::load_str(&text, &path.display().to_string())
            .map_err(|e| anyhow::anyhow!("schema {} failed validation: {e}", path.display()))?;
        cubes.extend(model.cubes);
    }
    Ok(rolap_semantic::SemanticModel { cubes })
}

fn run_cube_list(schema_arg: Option<&str>, output: OutputFormat) -> anyhow::Result<ExitCode> {
    let model = load_merged_model(schema_arg)?;
    #[derive(Serialize)]
    struct CubeListItem<'a> {
        name: &'a str,
        datasource: &'a str,
        fact_table: &'a str,
        grain: &'a str,
        measures: usize,
        dimensions: usize,
        roles: usize,
    }
    let items: Vec<CubeListItem<'_>> = model
        .cubes()
        .iter()
        .map(|c| CubeListItem {
            name: &c.name,
            datasource: &c.datasource,
            fact_table: &c.fact_table,
            grain: &c.grain,
            measures: c.measures.len(),
            dimensions: c.dimensions.len(),
            roles: c.roles.len(),
        })
        .collect();
    match output {
        OutputFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&items)?);
        }
        OutputFormat::Text => {
            if items.is_empty() {
                println!("No cubes found.");
            } else {
                println!(
                    "{:<24} {:<18} {:<28} {:>8} {:>10} {:>6}",
                    "CUBE", "DATASOURCE", "FACT TABLE", "MEASURES", "DIMENSIONS", "ROLES"
                );
                for item in &items {
                    println!(
                        "{:<24} {:<18} {:<28} {:>8} {:>10} {:>6}",
                        item.name,
                        item.datasource,
                        item.fact_table,
                        item.measures,
                        item.dimensions,
                        item.roles
                    );
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run_cube_show(
    name: &str,
    schema_arg: Option<&str>,
    output: OutputFormat,
) -> anyhow::Result<ExitCode> {
    let model = load_merged_model(schema_arg)?;
    let Some(cube) = model.cube(name) else {
        eprintln!("cube '{name}' not found");
        return Ok(ExitCode::from(1));
    };
    match output {
        OutputFormat::Json => {
            println!("{}", serde_json::to_string_pretty(cube)?);
        }
        OutputFormat::Text => {
            println!("Cube: {}", cube.name);
            println!("Datasource: {}", cube.datasource);
            println!("Fact table: {}", cube.fact_table);
            println!("Grain: {}", cube.grain);
            if let Some(dm) = &cube.default_measure {
                println!("Default measure: {dm}");
            }
            println!("\nMeasures ({}):", cube.measures.len());
            for m in &cube.measures {
                if m.calculated {
                    println!(
                        "  - {} [calculated]: {}",
                        m.name,
                        m.expression.as_deref().unwrap_or("")
                    );
                } else {
                    println!(
                        "  - {} [{:?}({})]",
                        m.name,
                        m.aggregation,
                        m.column.as_deref().unwrap_or("")
                    );
                }
            }
            println!("\nDimensions ({}):", cube.dimensions.len());
            for d in &cube.dimensions {
                let tbl = d.effective_table(&cube.fact_table);
                println!("  - {} (table: {tbl})", d.name);
                for h in &d.hierarchies {
                    let levels: Vec<&str> = h.levels.iter().map(|l| l.name.as_str()).collect();
                    println!("      hierarchy {}: {}", h.name, levels.join(" -> "));
                }
            }
            println!("\nRoles ({}):", cube.roles.len());
            for r in &cube.roles {
                match &r.row_security {
                    Some(rs) => println!(
                        "  - {} (RLS on {}: {})",
                        r.name, rs.dimension, rs.predicate
                    ),
                    None => println!("  - {} (unrestricted)", r.name),
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn entity_line(source: &str, needle_path: &str) -> usize {
    let quoted = {
        let quotes: Vec<usize> = needle_path.match_indices('\'').map(|(i, _)| i).collect();
        if quotes.len() >= 2 {
            Some(&needle_path[quotes[quotes.len() - 2] + 1..quotes[quotes.len() - 1]])
        } else {
            None
        }
    };
    if let Some(name) = quoted {
        let target = format!("name: {name}");
        for (idx, line) in source.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed == target
                || trimmed == format!("name: \"{name}\"")
                || trimmed == format!("name: '{name}'")
            {
                return idx + 1;
            }
        }
    }
    1
}

fn validate_schema_offline(
    path: &Path,
    text: &str,
) -> (SchemaValidationReport, Option<rolap_semantic::SemanticModel>) {
    let file_str = path.display().to_string();
    let mut diagnostics = Vec::new();

    if text.trim().is_empty() {
        diagnostics.push(ValidationDiagnostic {
            file: file_str.clone(),
            level: "L1".to_string(),
            rule: "non-empty-schema".to_string(),
            path: file_str.clone(),
            line: 1,
            severity: "error".to_string(),
            message: "schema file is empty".to_string(),
        });
        return (
            SchemaValidationReport {
                file: file_str,
                ok: false,
                cubes: Vec::new(),
                diagnostics,
            },
            None,
        );
    }

    if let Err(err) = serde_yaml::from_str::<serde_yaml::Value>(text) {
        let line = err.location().map(|l| l.line()).unwrap_or(1);
        diagnostics.push(ValidationDiagnostic {
            file: file_str.clone(),
            level: "L2".to_string(),
            rule: "yaml-syntax".to_string(),
            path: file_str.clone(),
            line,
            severity: "error".to_string(),
            message: format!("invalid YAML: {err}"),
        });
        return (
            SchemaValidationReport {
                file: file_str,
                ok: false,
                cubes: Vec::new(),
                diagnostics,
            },
            None,
        );
    }

    let model = match rolap_semantic::SemanticModel::load_str(text, &file_str) {
        Ok(m) => m,
        Err(rolap_semantic::Error::Validation(vals)) => {
            for v in vals {
                let line = entity_line(text, &v.path);
                diagnostics.push(ValidationDiagnostic {
                    file: file_str.clone(),
                    level: "L3".to_string(),
                    rule: v.rule.to_string(),
                    path: v.path,
                    line,
                    severity: "error".to_string(),
                    message: v.message,
                });
            }
            return (
                SchemaValidationReport {
                    file: file_str,
                    ok: false,
                    cubes: Vec::new(),
                    diagnostics,
                },
                None,
            );
        }
        Err(other) => {
            diagnostics.push(ValidationDiagnostic {
                file: file_str.clone(),
                level: "L3".to_string(),
                rule: "schema-structure".to_string(),
                path: file_str.clone(),
                line: 1,
                severity: "error".to_string(),
                message: other.to_string(),
            });
            return (
                SchemaValidationReport {
                    file: file_str,
                    ok: false,
                    cubes: Vec::new(),
                    diagnostics,
                },
                None,
            );
        }
    };

    // L3b: calculated measure expressions + ADR-0001 session-attr/subquery guards + RBAC predicates
    for cube in model.cubes() {
        for m in cube.measures() {
            if !m.calculated {
                continue;
            }
            let expr = m.expression.as_deref().unwrap_or("");
            let line = entity_line(text, &format!("measure '{}'", m.name));
            if expr.contains("$user.") || expr.contains("$session.") {
                diagnostics.push(ValidationDiagnostic {
                    file: file_str.clone(),
                    level: "L3b".to_string(),
                    rule: "adr-0001-no-session-in-calculated-member".to_string(),
                    path: format!("cube {} > measure '{}'", cube.name, m.name),
                    line,
                    severity: "error".to_string(),
                    message: format!(
                        "calculated measure '{}' must not reference session attributes (ADR-0001)",
                        m.name
                    ),
                });
            }
            if expr.to_ascii_lowercase().contains("select ") {
                diagnostics.push(ValidationDiagnostic {
                    file: file_str.clone(),
                    level: "L3b".to_string(),
                    rule: "no-subquery-in-calculated-member".to_string(),
                    path: format!("cube {} > measure '{}'", cube.name, m.name),
                    line,
                    severity: "error".to_string(),
                    message: format!("calculated measure '{}' must not contain a subquery", m.name),
                });
            }
            if let Err(e) = rolap_mdx::expr::parse(expr) {
                diagnostics.push(ValidationDiagnostic {
                    file: file_str.clone(),
                    level: "L3b".to_string(),
                    rule: "calculated-member-expression".to_string(),
                    path: format!("cube {} > measure '{}'", cube.name, m.name),
                    line,
                    severity: "error".to_string(),
                    message: format!("calculated measure '{}': {e}", m.name),
                });
            }
        }
        for r in cube.roles() {
            let Some(rs) = &r.row_security else {
                continue;
            };
            let line = entity_line(text, &format!("role '{}'", r.name));
            if let Err(e) = rolap_semantic::rbac::parse_predicate(&rs.predicate) {
                diagnostics.push(ValidationDiagnostic {
                    file: file_str.clone(),
                    level: "L3b".to_string(),
                    rule: "role-predicate-parse".to_string(),
                    path: format!("cube {} > role '{}'", cube.name, r.name),
                    line,
                    severity: "error".to_string(),
                    message: format!("role '{}' predicate invalid: {e}", r.name),
                });
            }
        }
    }

    let ok = !diagnostics.iter().any(|d| d.severity == "error");
    let cube_names = model.cubes().iter().map(|c| c.name.clone()).collect();
    (
        SchemaValidationReport {
            file: file_str,
            ok,
            cubes: cube_names,
            diagnostics,
        },
        Some(model),
    )
}

async fn validate_schema_remote_l4(
    server: &str,
    token: Option<&str>,
    path: &str,
    content: &str,
) -> Vec<ValidationDiagnostic> {
    let url = format!("{}/schema/validate", server.trim_end_matches('/'));
    let client = match reqwest::Client::builder().no_proxy().build() {
        Ok(c) => c,
        Err(e) => {
            return vec![ValidationDiagnostic {
                file: path.to_string(),
                level: "L4".to_string(),
                rule: "server-client".to_string(),
                path: path.to_string(),
                line: 1,
                severity: "warning".to_string(),
                message: format!("could not construct HTTP client for {url}: {e}"),
            }];
        }
    };
    let mut req = client
        .post(&url)
        .json(&serde_json::json!({ "path": path, "content": content }));
    if let Some(tok) = token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("ROLAP_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
    {
        req = req.bearer_auth(tok);
    }

    match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            let body: serde_json::Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => {
                    return vec![ValidationDiagnostic {
                        file: path.to_string(),
                        level: "L4".to_string(),
                        rule: "server-response".to_string(),
                        path: path.to_string(),
                        line: 1,
                        severity: "warning".to_string(),
                        message: format!("invalid JSON from {url}: {e}"),
                    }];
                }
            };
            let mut diags = Vec::new();
            if let Some(checks) = body.get("checks").and_then(|c| c.as_array()) {
                for chk in checks {
                    if chk.get("level").and_then(|l| l.as_str()) != Some("L4") {
                        continue;
                    }
                    if let Some(errs) = chk.get("errors").and_then(|e| e.as_array()) {
                        for err in errs {
                            let line = err.get("line").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
                            let severity = err
                                .get("severity")
                                .and_then(|v| v.as_str())
                                .unwrap_or("error")
                                .to_string();
                            let message = err
                                .get("message")
                                .and_then(|v| v.as_str())
                                .unwrap_or("L4 check failed")
                                .to_string();
                            diags.push(ValidationDiagnostic {
                                file: path.to_string(),
                                level: "L4".to_string(),
                                rule: "physical-schema".to_string(),
                                path: path.to_string(),
                                line,
                                severity,
                                message,
                            });
                        }
                    }
                }
            }
            diags
        }
        Ok(resp) => vec![ValidationDiagnostic {
            file: path.to_string(),
            level: "L4".to_string(),
            rule: "server-http".to_string(),
            path: path.to_string(),
            line: 1,
            severity: "warning".to_string(),
            message: format!("L4 endpoint {url} returned HTTP {}", resp.status()),
        }],
        Err(e) => vec![ValidationDiagnostic {
            file: path.to_string(),
            level: "L4".to_string(),
            rule: "server-unreachable".to_string(),
            path: path.to_string(),
            line: 1,
            severity: "warning".to_string(),
            message: format!("server unreachable at {url}: {e}"),
        }],
    }
}

fn compile_mdx_case(
    model: &rolap_semantic::SemanticModel,
    file: &Path,
    mdx: &str,
    dialect: &str,
) -> MdxCorpusCaseReport {
    let file_str = file.display().to_string();
    let trimmed = mdx.trim();
    let stmt = match rolap_mdx::parse_mdx_statement(trimmed) {
        Ok(s) => s,
        Err(errs) => {
            return MdxCorpusCaseReport {
                file: file_str,
                dialect: dialect.to_string(),
                ok: false,
                sql_preview: None,
                error: Some(format!("parse error: {errs:?}")),
            };
        }
    };
    let ir = match rolap_ir::Resolver::new(model).resolve_statement(&stmt, None) {
        Ok(ir) => ir,
        Err(err) => {
            return MdxCorpusCaseReport {
                file: file_str,
                dialect: dialect.to_string(),
                ok: false,
                sql_preview: None,
                error: Some(format!("resolve error: {err}")),
            };
        }
    };
    let session = BTreeMap::new();
    let plan = match rolap_ir::lower(&ir, model, &session) {
        Ok(p) => p,
        Err(err) => {
            return MdxCorpusCaseReport {
                file: file_str,
                dialect: dialect.to_string(),
                ok: false,
                sql_preview: None,
                error: Some(format!("lower error: {err}")),
            };
        }
    };
    let caps = capabilities_for(dialect);
    match rolap_sql::explain(&plan.root, dialect, &caps) {
        Ok(explained) => {
            let preview = explained.sql.lines().take(2).collect::<Vec<_>>().join(" ");
            MdxCorpusCaseReport {
                file: file_str,
                dialect: dialect.to_string(),
                ok: true,
                sql_preview: Some(preview),
                error: None,
            }
        }
        Err(err) => MdxCorpusCaseReport {
            file: file_str,
            dialect: dialect.to_string(),
            ok: false,
            sql_preview: None,
            error: Some(format!("SQL compile error: {err}")),
        },
    }
}

async fn evaluate_validation(
    schema_arg: Option<&str>,
    mdx_dir: Option<&str>,
    dialect: &str,
    server: Option<&str>,
    token: Option<&str>,
    fail_on_warning: bool,
) -> anyhow::Result<ValidateSummary> {
    if !is_valid_dialect(dialect) {
        anyhow::bail!(
            "unsupported dialect '{dialect}' (expected clickhouse, doris, starrocks, or duckdb)"
        );
    }

    let schema_target = schema_arg
        .map(str::to_string)
        .unwrap_or_else(default_schema_path);
    let schema_files = collect_files_with_ext(Path::new(&schema_target), &["yaml", "yml"])?;
    if schema_files.is_empty() {
        anyhow::bail!("no YAML schema files found under {schema_target}");
    }

    let mdx_files = if let Some(dir) = mdx_dir {
        collect_files_with_ext(Path::new(dir), &["mdx"])?
    } else {
        Vec::new()
    };

    let mut reports = Vec::with_capacity(schema_files.len());
    let mut all_cubes = Vec::new();
    let mut seen_cubes: BTreeSet<String> = BTreeSet::new();

    for path in &schema_files {
        let text = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("cannot read schema {}: {e}", path.display()))?;
        let (mut rep, opt_model) = validate_schema_offline(path, &text);
        if let Some(m) = opt_model {
            for c in m.cubes {
                if !seen_cubes.insert(c.name.clone()) {
                    rep.diagnostics.push(ValidationDiagnostic {
                        file: rep.file.clone(),
                        level: "L3".to_string(),
                        rule: "unique-cube-names".to_string(),
                        path: format!("cube {}", c.name),
                        line: entity_line(&text, &format!("cube '{}'", c.name)),
                        severity: "error".to_string(),
                        message: format!("duplicate cube name '{}' across schema files", c.name),
                    });
                    rep.ok = false;
                } else {
                    all_cubes.push(c);
                }
            }
        }
        if let Some(srv) = server {
            let l4_diags = validate_schema_remote_l4(srv, token, &rep.file, &text).await;
            if l4_diags.iter().any(|d| d.severity == "error") {
                rep.ok = false;
            }
            rep.diagnostics.extend(l4_diags);
        }
        reports.push(rep);
    }

    let merged_model = rolap_semantic::SemanticModel { cubes: all_cubes };
    let mut mdx_cases = Vec::with_capacity(mdx_files.len());
    for mdx_path in &mdx_files {
        let text = std::fs::read_to_string(mdx_path)
            .map_err(|e| anyhow::anyhow!("cannot read MDX file {}: {e}", mdx_path.display()))?;
        mdx_cases.push(compile_mdx_case(&merged_model, mdx_path, &text, dialect));
    }

    let schemas_failed = reports.iter().filter(|r| !r.ok).count();
    let warnings = reports
        .iter()
        .flat_map(|r| r.diagnostics.iter())
        .filter(|d| d.severity == "warning")
        .count();
    let mdx_failed = mdx_cases.iter().filter(|m| !m.ok).count();
    let ok = schemas_failed == 0 && mdx_failed == 0 && (!fail_on_warning || warnings == 0);
    let exit_code = if ok { 0 } else { 1 };

    Ok(ValidateSummary {
        ok,
        exit_code,
        schemas_checked: reports.len(),
        schemas_failed,
        warnings,
        mdx_checked: mdx_cases.len(),
        mdx_failed,
        schemas: reports,
        mdx_cases,
    })
}

async fn run_cube_validate(
    schema_arg: Option<&str>,
    mdx_dir: Option<&str>,
    dialect: &str,
    server: Option<&str>,
    token: Option<&str>,
    fail_on_warning: bool,
    output: OutputFormat,
) -> anyhow::Result<ExitCode> {
    let summary =
        evaluate_validation(schema_arg, mdx_dir, dialect, server, token, fail_on_warning).await?;
    match output {
        OutputFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&summary)?);
        }
        OutputFormat::Text => {
            for s in &summary.schemas {
                let status = if s.ok { "PASS" } else { "FAIL" };
                println!("[{status}] {} (cubes: {})", s.file, s.cubes.join(", "));
                for d in &s.diagnostics {
                    println!(
                        "  [{} {} line {}] {}: {} ({})",
                        d.level,
                        d.severity.to_ascii_uppercase(),
                        d.line,
                        d.rule,
                        d.message,
                        d.path
                    );
                }
            }
            if !summary.mdx_cases.is_empty() {
                println!(
                    "\nMDX Corpus Regression ({} dialect):",
                    dialect
                );
                for m in &summary.mdx_cases {
                    if m.ok {
                        println!("  [PASS] {}", m.file);
                    } else {
                        println!(
                            "  [FAIL] {} — {}",
                            m.file,
                            m.error.as_deref().unwrap_or("failed")
                        );
                    }
                }
            }
            println!(
                "\nSummary: {}/{} schema(s) ok, {} warning(s), {}/{} MDX case(s) ok",
                summary.schemas_checked - summary.schemas_failed,
                summary.schemas_checked,
                summary.warnings,
                summary.mdx_checked - summary.mdx_failed,
                summary.mdx_checked
            );
        }
    }
    Ok(ExitCode::from(summary.exit_code))
}

fn run_explain(
    mdx: &str,
    schema_arg: Option<&str>,
    dialect: &str,
    output: OutputFormat,
) -> anyhow::Result<ExitCode> {
    if !is_valid_dialect(dialect) {
        anyhow::bail!(
            "unsupported dialect '{dialect}' (expected clickhouse, doris, starrocks, or duckdb)"
        );
    }
    let model = load_merged_model(schema_arg)?;
    let stmt = rolap_mdx::parse_mdx_statement(mdx.trim())
        .map_err(|e| anyhow::anyhow!("parse failed: {e:?}"))?;
    let ir = rolap_ir::Resolver::new(&model)
        .resolve_statement(&stmt, None)
        .map_err(|e| anyhow::anyhow!("resolve failed: {e}"))?;
    let session = BTreeMap::new();
    let plan =
        rolap_ir::lower(&ir, &model, &session).map_err(|e| anyhow::anyhow!("lower failed: {e}"))?;
    let caps = capabilities_for(dialect);
    let explained = rolap_sql::explain(&plan.root, dialect, &caps)
        .map_err(|e| anyhow::anyhow!("compile failed: {e}"))?;

    match output {
        OutputFormat::Json => {
            #[derive(Serialize)]
            struct ExplainOutput<'a> {
                backend: &'a str,
                sql: &'a str,
                capabilities_used: &'a [String],
                axis_columns: usize,
                measure_columns: &'a [String],
            }
            let payload = ExplainOutput {
                backend: &explained.backend,
                sql: &explained.sql,
                capabilities_used: &explained.capabilities_used,
                axis_columns: plan.axis_columns.len(),
                measure_columns: &plan.measure_columns,
            };
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        OutputFormat::Text => {
            println!("{}", explained.sql);
        }
    }
    Ok(ExitCode::SUCCESS)
}

async fn run_doctor(
    schema_arg: Option<&str>,
    server: Option<&str>,
    token: Option<&str>,
    output: OutputFormat,
) -> anyhow::Result<ExitCode> {
    let mut checks = Vec::new();
    let schema_path = schema_arg
        .map(str::to_string)
        .unwrap_or_else(default_schema_path);

    match evaluate_validation(Some(&schema_path), None, "clickhouse", None, token, false).await {
        Ok(rep) => {
            let detail = if rep.ok {
                format!("validated {} schema file(s) with 0 errors", rep.schemas_checked)
            } else {
                format!(
                    "{}/{} schema file(s) failed validation",
                    rep.schemas_failed, rep.schemas_checked
                )
            };
            checks.push(DoctorCheck {
                name: "schema_validation".to_string(),
                ok: rep.ok,
                severity: if rep.ok { "info" } else { "error" }.to_string(),
                detail,
            });
        }
        Err(e) => {
            checks.push(DoctorCheck {
                name: "schema_validation".to_string(),
                ok: false,
                severity: "error".to_string(),
                detail: e.to_string(),
            });
        }
    }

    let endpoint = std::env::var("ROLAP_CLICKHOUSE_ENDPOINT")
        .unwrap_or_else(|_| "127.0.0.1:9000".to_string());
    checks.push(DoctorCheck {
        name: "clickhouse_endpoint_config".to_string(),
        ok: !endpoint.starts_with("localhost:"),
        severity: if endpoint.starts_with("localhost:") {
            "warning"
        } else {
            "info"
        }
        .to_string(),
        detail: if endpoint.starts_with("localhost:") {
            format!("endpoint '{endpoint}' uses 'localhost'; prefer 127.0.0.1:9000 on Windows native hosts (ADR-0010)")
        } else {
            format!("configured endpoint: {endpoint}")
        },
    });

    if let Some(srv) = server {
        let url = format!("{}/healthz", srv.trim_end_matches('/'));
        let client = reqwest::Client::builder().no_proxy().build()?;
        let mut req = client.get(&url);
        if let Some(tok) = token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var("ROLAP_TOKEN")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
        {
            req = req.bearer_auth(tok);
        }
        match req.send().await {
            Ok(resp) => {
                let ok = resp.status().is_success();
                checks.push(DoctorCheck {
                    name: "server_healthz".to_string(),
                    ok,
                    severity: if ok { "info" } else { "error" }.to_string(),
                    detail: format!("{url} -> HTTP {}", resp.status()),
                });
            }
            Err(e) => {
                checks.push(DoctorCheck {
                    name: "server_healthz".to_string(),
                    ok: false,
                    severity: "error".to_string(),
                    detail: format!("{url} unreachable: {e}"),
                });
            }
        }
    }

    let ok = checks.iter().all(|c| c.ok || c.severity != "error");
    let report = DoctorReport { ok, checks };
    match output {
        OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&report)?),
        OutputFormat::Text => {
            for c in &report.checks {
                let tag = if c.ok { "OK" } else { "FAIL" };
                println!("[{tag}] {}: {}", c.name, c.detail);
            }
        }
    }
    Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

async fn run_query(mdx: &str, schema_arg: Option<&str>) -> anyhow::Result<()> {
    let model = load_merged_model(schema_arg)?;
    let endpoint = std::env::var("ROLAP_CLICKHOUSE_ENDPOINT")
        .unwrap_or_else(|_| "127.0.0.1:9000".to_string());
    let user = std::env::var("ROLAP_CLICKHOUSE_USER").unwrap_or_else(|_| "rolap".to_string());
    let password =
        std::env::var("ROLAP_CLICKHOUSE_PASSWORD").unwrap_or_else(|_| "rolap".to_string());
    let database =
        std::env::var("ROLAP_CLICKHOUSE_DATABASE").unwrap_or_else(|_| "foodmart".to_string());
    let connector =
        rolap_connector::ClickHouseConnector::connect(&endpoint, &user, &password, &database)?;
    let session = BTreeMap::new();
    let result = rolap_xmla::execute::run_mdx(&model, &connector, mdx.trim(), None, &session)
        .await
        .map_err(|e| anyhow::anyhow!("query failed: {e}"))?;
    for (ordinal, cell) in result.cellset.cells.iter().enumerate() {
        let value = cell
            .value
            .map_or_else(|| "NULL".to_string(), |n| format!("{n}"));
        println!("cell {ordinal} (measure {}): {value}", cell.measure);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_temp_file(dir: &Path, name: &str, content: &str) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, content).unwrap();
        path
    }

    #[tokio::test]
    async fn validate_catches_invalid_schema_and_succeeds_on_valid_corpus() {
        let root = std::env::temp_dir().join(format!("rolap-cli-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let schema_yaml = include_str!("../../../schemas/examples/sales_cube.yaml");
        let schema_path = write_temp_file(&root, "schemas/sales.yaml", schema_yaml);
        let mdx_dir = root.join("mdx");
        write_temp_file(
            &mdx_dir,
            "01_sales.mdx",
            "SELECT {[Measures].[Sales Amount]} ON COLUMNS FROM [Sales]",
        );

        let pass = evaluate_validation(
            Some(schema_path.to_str().unwrap()),
            Some(mdx_dir.to_str().unwrap()),
            "clickhouse",
            None,
            None,
            false,
        )
        .await
        .unwrap();
        assert!(pass.ok, "{pass:?}");
        assert_eq!(pass.exit_code, 0);
        assert_eq!(pass.mdx_checked, 1);
        assert_eq!(pass.mdx_failed, 0);

        // Broken MDX regression must yield exit_code 1.
        write_temp_file(
            &mdx_dir,
            "02_bad.mdx",
            "SELECT {[Measures].[Does Not Exist]} ON COLUMNS FROM [Sales]",
        );
        let fail_mdx = evaluate_validation(
            Some(schema_path.to_str().unwrap()),
            Some(mdx_dir.to_str().unwrap()),
            "duckdb",
            None,
            None,
            false,
        )
        .await
        .unwrap();
        assert!(!fail_mdx.ok);
        assert_eq!(fail_mdx.exit_code, 1);
        assert_eq!(fail_mdx.mdx_failed, 1);

        // Invalid YAML must report L2 failure with exit_code 1.
        let bad_schema = write_temp_file(&root, "bad.yaml", "cube: [unclosed");
        let fail_schema = evaluate_validation(
            Some(bad_schema.to_str().unwrap()),
            None,
            "clickhouse",
            None,
            None,
            false,
        )
        .await
        .unwrap();
        assert!(!fail_schema.ok);
        assert_eq!(fail_schema.exit_code, 1);
        assert_eq!(fail_schema.schemas[0].diagnostics[0].level, "L2");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn offline_validation_enforces_adr_0001_calculated_member_guard() {
        let bad = r#"
cube:
  name: Sales
  datasource: ch_prod
  fact_table: analytics.fact_sales
  grain: one row per line
  measures:
    - name: Leaky
      calculated: true
      expression: "[Measures].[Sales Amount] + $user.secret"
    - name: Sales Amount
      column: net_amount
      aggregation: sum
  dimensions: []
"#;
        let (rep, _model) = validate_schema_offline(Path::new("leaky.yaml"), bad);
        assert!(!rep.ok);
        assert!(rep
            .diagnostics
            .iter()
            .any(|d| d.level == "L3b" && d.rule == "adr-0001-no-session-in-calculated-member"));
    }
}

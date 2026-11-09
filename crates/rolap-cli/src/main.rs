//! The `rolap` CLI: a first-class operational control plane, not a thin
//! REST wrapper. See `docs/CLI.md` for the full command tree and design
//! principles.
//!
//! This is currently a scaffold: the command tree below parses, but every
//! command is a stub that reports "not yet implemented."

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "rolap",
    version,
    about = "Rust ROLAP server for Excel/Power BI over ClickHouse/Doris"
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
    /// Manage the semantic model (cubes).
    Cube {
        #[command(subcommand)]
        action: CubeAction,
    },
    /// Run an MDX query and print the result.
    Query {
        /// The MDX query text.
        mdx: String,
    },
    /// Print the SQL an MDX query compiles to, without executing it.
    Explain {
        /// The MDX query text.
        mdx: String,
    },
    /// License management.
    License {
        #[command(subcommand)]
        action: LicenseAction,
    },
    /// Self-check connectivity, config, and schema validity.
    Doctor,
}

#[derive(Subcommand)]
enum DatasourceAction {
    Add,
    List,
    Test,
}

#[derive(Subcommand)]
enum CubeAction {
    List,
    Show { name: String },
    Validate,
}

#[derive(Subcommand)]
enum LicenseAction {
    Activate { key: String },
    Request,
    Import { file: String },
    Status,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();

    match cli.command {
        Command::Init => {
            todo!("scaffold project: config + example schema (docs/ROADMAP.md Phase 1)")
        }
        Command::Start => todo!("start rolap-server"),
        Command::Stop => todo!("stop running server"),
        Command::Status => todo!("query server status"),
        Command::Migrate => todo!("run control-plane migrations"),
        Command::Datasource { .. } => todo!("datasource management"),
        Command::Cube { .. } => todo!("cube management"),
        Command::Query { mdx } => run_query(&mdx).await,
        Command::Explain { mdx } => run_explain(&mdx),
        Command::License { .. } => todo!("license management (docs/LICENSING.md)"),
        Command::Doctor => todo!("connectivity/config/schema self-check"),
    }
}

fn load_model() -> anyhow::Result<rolap_semantic::SemanticModel> {
    let path = std::env::var("ROLAP_SCHEMA")
        .unwrap_or_else(|_| "schemas/examples/sales_cube.yaml".to_string());
    let text = std::fs::read_to_string(&path)
        .map_err(|e| anyhow::anyhow!("cannot read schema {path}: {e}"))?;
    rolap_semantic::SemanticModel::load_str(&text, &path)
        .map_err(|e| anyhow::anyhow!("schema {path} failed validation: {e}"))
}

fn run_explain(mdx: &str) -> anyhow::Result<()> {
    let model = load_model()?;
    let ast =
        rolap_mdx::parse_mdx(mdx.trim()).map_err(|e| anyhow::anyhow!("parse failed: {e:?}"))?;
    let ir = rolap_ir::Resolver::new(&model)
        .resolve(&ast, None)
        .map_err(|e| anyhow::anyhow!("resolve failed: {e}"))?;
    let session = std::collections::BTreeMap::new();
    let plan =
        rolap_ir::lower(&ir, &model, &session).map_err(|e| anyhow::anyhow!("lower failed: {e}"))?;
    let caps = rolap_connector::Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: true,
        approx_aggregations: true,
    };
    let sql = rolap_sql::compile(&plan.root, "clickhouse", &caps)
        .map_err(|e| anyhow::anyhow!("compile failed: {e}"))?;
    println!("{sql}");
    Ok(())
}

async fn run_query(mdx: &str) -> anyhow::Result<()> {
    let model = load_model()?;
    let endpoint =
        std::env::var("ROLAP_CLICKHOUSE_ENDPOINT").unwrap_or_else(|_| "localhost:9000".to_string());
    let user = std::env::var("ROLAP_CLICKHOUSE_USER").unwrap_or_else(|_| "rolap".to_string());
    let password =
        std::env::var("ROLAP_CLICKHOUSE_PASSWORD").unwrap_or_else(|_| "rolap".to_string());
    let database =
        std::env::var("ROLAP_CLICKHOUSE_DATABASE").unwrap_or_else(|_| "foodmart".to_string());
    let connector =
        rolap_connector::ClickHouseConnector::connect(&endpoint, &user, &password, &database)?;
    let session = std::collections::BTreeMap::new();
    let result = rolap_xmla::execute::run_mdx(&model, &connector, mdx.trim(), None, &session)
        .await
        .map_err(|e| anyhow::anyhow!("query failed: {e}"))?;
    // `cells` is the dense ordinal space (axis 0 varies fastest), not one
    // vector per SQL row: each combination has exactly one cell and an empty
    // combination has `value = None`. Printing the ordinal is what makes a
    // transposed or shifted answer visible.
    for (ordinal, cell) in result.cellset.cells.iter().enumerate() {
        let value = cell
            .value
            .map_or_else(|| "NULL".to_string(), |n| format!("{n}"));
        println!("cell {ordinal} (measure {}): {value}", cell.measure);
    }
    Ok(())
}

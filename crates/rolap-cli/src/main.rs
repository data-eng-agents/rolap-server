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

fn main() -> anyhow::Result<()> {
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
        Command::Query { mdx } => todo!("execute MDX query: {mdx}"),
        Command::Explain { mdx } => todo!("compile MDX to SQL without executing: {mdx}"),
        Command::License { .. } => todo!("license management (docs/LICENSING.md)"),
        Command::Doctor => todo!("connectivity/config/schema self-check"),
    }
}

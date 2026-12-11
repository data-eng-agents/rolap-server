//! Composition root for the `rolap-server` binary.
//!
//! Wires together the XMLA endpoint, semantic model, connectors, cache,
//! governor, license checks, and query-log sink into a single running
//! process. See `docs/ARCHITECTURE.md#2-system-topology` and
//! `docs/OBSERVABILITY.md` for the full picture.
//!
//! The binary is deliberately thin: it parses the command line, resolves the
//! configuration (`rolap_server::config`), and either prints something useful or
//! hands the settings to `rolap_server::runtime::serve`. Everything that decides
//! *what* the server does lives in the library, so a console run and a service
//! run cannot drift apart.

use clap::{Parser, Subcommand};
use rolap_server::config::{self, CliOverrides, Settings};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "rolap-server",
    version,
    about = "ROLAP XMLA server (Excel / Power BI endpoint)",
    long_about = "ROLAP XMLA server.\n\n\
        With no subcommand it serves, so every existing script keeps working. \
        `init` prepares a machine, `check-config` proves the configuration would \
        start, and `service` runs under the Windows Service Control Manager."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Configuration file (default: /etc/rolap/rolap.toml or %ProgramData%\rolap\rolap.toml)
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Listen address, e.g. 0.0.0.0:8443 (non-loopback requires TLS)
    #[arg(long, global = true, value_name = "ADDR:PORT")]
    bind: Option<String>,

    /// Optional PostgreSQL v3 Wire BI listener address, e.g. 127.0.0.1:5433
    #[arg(long, global = true, value_name = "ADDR:PORT")]
    pgwire_bind: Option<String>,

    /// Optional Arrow Flight SQL DirectQuery listener address, e.g. 127.0.0.1:8815
    #[arg(long, global = true, value_name = "ADDR:PORT")]
    flight_bind: Option<String>,

    /// Port only; binds loopback (the pre-ROLAP_BIND way)
    #[arg(long, global = true, value_name = "PORT")]
    port: Option<String>,

    /// PEM certificate chain
    #[arg(long, global = true, value_name = "PATH")]
    tls_cert: Option<String>,

    /// PEM private key
    #[arg(long, global = true, value_name = "PATH")]
    tls_key: Option<String>,

    /// Accept that a reverse proxy on this host terminates TLS
    #[arg(long, global = true)]
    trust_proxy: bool,

    /// Embedded metadata / query-log database file
    #[arg(long, global = true, value_name = "PATH")]
    db_path: Option<String>,

    /// Directory for rolap-server.log.<date>
    #[arg(long, global = true, value_name = "PATH")]
    log_dir: Option<String>,

    /// Semantic model to serve (absolute; a service has no repository directory)
    #[arg(long, global = true, value_name = "PATH")]
    schema: Option<String>,
}

#[derive(Subcommand)]
enum Command {
    /// Serve XMLA and the control plane (the default)
    Run,
    /// Validate the configuration and exit; never opens a listener
    CheckConfig,
    /// Create the data, log and config locations, then print the service commands
    Init {
        /// Data directory to create (default: platform data directory)
        #[arg(long, value_name = "PATH")]
        data_dir: Option<PathBuf>,
    },
    /// Run under the Windows Service Control Manager (used by `sc.exe`)
    Service,
}

impl Cli {
    fn overrides(&self) -> CliOverrides {
        CliOverrides {
            bind: self.bind.clone(),
            pgwire_bind: self.pgwire_bind.clone(),
            flight_bind: self.flight_bind.clone(),
            port: self.port.clone(),
            tls_cert: self.tls_cert.clone(),
            tls_key: self.tls_key.clone(),
            trust_proxy: self.trust_proxy,
            db_path: self.db_path.clone(),
            log_dir: self.log_dir.clone(),
            schema: self.schema.clone(),
        }
    }

    /// Resolve the configuration from the file named on the command line (or the
    /// platform default) plus the environment plus these flags.
    fn settings(&self) -> anyhow::Result<(Option<PathBuf>, Settings)> {
        let (path, file) = match &self.config {
            Some(path) => (Some(path.clone()), config::load_file(path)?),
            None => config::load_default()?,
        };
        let settings = config::resolve(&self.overrides(), |key| std::env::var(key).ok(), &file);
        Ok((path, settings))
    }
}

fn main() -> anyhow::Result<()> {
    let mut cli = Cli::parse();
    // `take` rather than a match on a borrow: every arm wants the owned `Cli` for
    // its flags, and a partial move of `cli.command` is what clap's derive shape
    // otherwise produces.
    let command = cli.command.take().unwrap_or(Command::Run);
    match command {
        Command::Run => run(cli),
        Command::CheckConfig => check_config(cli),
        Command::Init { data_dir } => init(&cli, data_dir),
        Command::Service => service(cli),
    }
}

/// Serve until interrupted.
fn run(cli: Cli) -> anyhow::Result<()> {
    let (path, settings) = cli.settings()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        if let Some(path) = path {
            // Not a secret: it is the file the operator asked for, and it is the
            // first thing to check when a setting "did not apply".
            tracing::info!(target: "config", file = %path.display(), "using configuration file");
        }
        rolap_server::runtime::serve(&settings, rolap_server::runtime::console_shutdown()).await
    })
}

/// Report every reason this configuration would not start (SPEC §3.3).
///
/// Exit code `2` distinguishes "the configuration is wrong" from "the checker
/// itself failed" (`1`), so a unit file's `ExecStartPre=` can tell the two apart.
fn check_config(cli: Cli) -> anyhow::Result<()> {
    let (path, settings) = cli.settings()?;
    match &path {
        Some(path) => println!("config: {}", path.display()),
        None => println!(
            "config: none ({} does not exist)",
            config::default_config_path().display()
        ),
    }

    let problems = config::problems(&settings);
    if let Ok(bind) = settings.bind_addr() {
        println!(
            "bind: {bind} (tls {})",
            if settings.tls_cert.is_some() {
                "on"
            } else {
                "off"
            }
        );
    }
    println!("database: {}", settings.db_path);
    println!(
        "log dir: {}",
        settings
            .log_dir
            .clone()
            .unwrap_or_else(|| rolap_server::logs::server_log_dir().display().to_string())
    );
    println!("schema:  {}", settings.schema_path().display());

    // Credentials are a warning, not a failure: SPEC §3.3 makes the exit code
    // about the config, the bind policy and the certificate pair. A server with
    // no credentials still starts (disabled, 503 on every route) and says so in
    // its log, which is more useful than an ExecStartPre that refuses with one
    // unexplained line.
    match rolap_server::auth::AuthConfig::from_settings(&settings) {
        Ok(cfg) if !cfg.has_credentials() => {
            println!(
                "warning: no server credentials configured (set ROLAP_USERNAME/ROLAP_PASSWORD, \
                 ROLAP_USERS_JSON, ROLAP_JWT_SECRET, or [[users]]), so every route will answer 503"
            );
        }
        Ok(_) => {}
        Err(err) => {
            println!("warning: auth configuration error: {err}");
        }
    }

    if problems.is_empty() {
        println!("OK: this configuration would start");
        return Ok(());
    }
    for problem in &problems {
        println!("- {problem}");
    }
    eprintln!(
        "{} problem(s): the server would refuse to start",
        problems.len()
    );
    std::process::exit(2);
}

/// The paths `init` will create, decided without touching the filesystem.
#[derive(Debug, Clone, PartialEq)]
struct InitPlan {
    data_dir: PathBuf,
    log_dir: PathBuf,
    db_path: PathBuf,
    config_path: PathBuf,
    bind: String,
    /// Written uncommented only when the operator named one.
    schema: Option<PathBuf>,
}

/// Decide what `init` should create.
///
/// `--log-dir` is the *global* flag rather than a second one on this subcommand:
/// one word must not mean two things depending on where it appears, and clap
/// rejects two arguments with the same id anyway (a clash that only shows up
/// when the subcommand runs, which is why `every_subcommand_parses` exists).
///
/// The log directory is resolved through the same sources as `run` but without
/// reading the config file: `init` normally runs *before* that file exists, so a
/// missing `--config` means "create it", not "fail".
fn plan_init(cli: &Cli, data_dir: Option<PathBuf>) -> InitPlan {
    let data_dir = data_dir.unwrap_or_else(config::default_data_dir);
    let settings = config::resolve(
        &cli.overrides(),
        |key| std::env::var(key).ok(),
        &config::FileConfig::default(),
    );
    let log_dir = settings
        .log_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(config::default_log_dir);
    let db_path = match cli.db_path.as_ref() {
        Some(path) => PathBuf::from(path),
        None => data_dir.join("rolap.db"),
    };
    InitPlan {
        data_dir,
        log_dir,
        config_path: cli
            .config
            .clone()
            .unwrap_or_else(config::default_config_path),
        bind: cli
            .bind
            .clone()
            .unwrap_or_else(|| config::DEFAULT_BIND.to_string()),
        db_path,
        schema: settings.schema.as_ref().map(PathBuf::from),
    }
}

/// Prepare a machine: directories, a commented config, and the service commands.
///
/// SPEC §3.2: never overwrite an existing config (it may hold the only copy of a
/// binding decision), and never write a credential.
fn init(cli: &Cli, data_dir: Option<PathBuf>) -> anyhow::Result<()> {
    let plan = plan_init(cli, data_dir);
    let InitPlan {
        data_dir,
        log_dir,
        db_path,
        config_path,
        bind,
        schema,
    } = plan;

    config::probe_writable(&data_dir)?;
    config::probe_writable(&log_dir)?;
    if let Some(parent) = db_path.parent() {
        config::probe_writable(parent)?;
    }
    println!("data dir: {}", data_dir.display());
    println!("log dir:  {}", log_dir.display());
    println!("database: {}", db_path.display());
    match &schema {
        Some(path) => println!("schema:   {}", path.display()),
        None => println!(
            "schema:   not set - the service will load {} unless the config names one",
            config::Settings::default().schema_path().display()
        ),
    }

    if config_path.exists() {
        println!(
            "config:   {} exists, left untouched (delete it yourself to regenerate)",
            config_path.display()
        );
    } else {
        if let Some(parent) = config_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| anyhow::anyhow!("cannot create {}: {e}", parent.display()))?;
        }
        // The example the commented `schema` line points at is the default
        // location for this platform, so an operator who copies their model there
        // only has to uncomment one line.
        let schema_example = config::default_log_dir()
            .parent()
            .map(|dir| dir.join("schema.yaml"))
            .unwrap_or_else(|| PathBuf::from("schema.yaml"));
        let template = config::render_template(
            &bind,
            &db_path,
            &log_dir,
            schema.as_deref(),
            &schema_example,
        );
        std::fs::write(&config_path, template)
            .map_err(|e| anyhow::anyhow!("cannot write {}: {e}", config_path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // The file names paths and a port; it is not secret, but a service
            // config should not be world-writable either.
            let _ = std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(0o644));
        }
        println!("config:   {} written", config_path.display());
    }

    println!();
    println!("Credentials are not stored in the config. Create an environment file");
    println!("readable only by the service user, for example:");
    println!();
    #[cfg(windows)]
    {
        println!("  $env:ROLAP_USERNAME = 'studio'");
        println!("  $env:ROLAP_PASSWORD = 'change-me'");
        println!();
        println!("Then install the service (run in an administrator shell):");
        println!();
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "rolap-server.exe".to_string());
        // Single quotes around the whole value: PowerShell strips the inner
        // double quotes otherwise, and `sc.exe` then reads the spaces in the exe
        // path as more arguments to itself. `\"` inside a PowerShell string is
        // not an escape at all, which is what made an earlier printed line wrong.
        println!(
            "  sc.exe create rolap-server binPath= '\"{exe}\" service --config \"{}\"' start= auto",
            config_path.display()
        );
        println!("  sc.exe failure rolap-server reset= 86400 actions= restart/5000/restart/5000/restart/30000");
        println!("  sc.exe start rolap-server");
        println!();
        println!("  packaging\\install-windows-service.ps1 -Config <path> runs exactly these");
        println!("  commands and fails loudly instead of leaving a half-installed service.");
    }
    #[cfg(not(windows))]
    {
        println!("  # /etc/rolap/rolap.env  (chmod 0600, owned by rolap)");
        println!("  ROLAP_USERNAME=studio");
        println!("  ROLAP_PASSWORD=change-me");
        println!();
        println!("Then install the unit:");
        println!();
        println!("  install -m 0644 packaging/rolap-server.service /etc/systemd/system/");
        println!("  systemctl daemon-reload && systemctl enable --now rolap-server");
        println!("  systemctl status rolap-server");
    }
    println!();
    println!(
        "Before starting, prove it: rolap-server check-config --config {}",
        config_path.display()
    );
    Ok(())
}

/// Run under the platform's service manager.
fn service(cli: Cli) -> anyhow::Result<()> {
    let (_, settings) = cli.settings()?;
    rolap_server::service::run(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every subcommand must parse. This is the regression test for a real bug:
    /// `init` once declared its own `--log-dir` (a `PathBuf`) beside the global
    /// `--log-dir` (a `String`), and clap does not reject that at definition
    /// time — it panics with "Mismatch between definition and access" the first
    /// time the subcommand runs, i.e. on the operator's machine, not in a test.
    #[test]
    fn every_subcommand_parses() {
        let cases: &[&[&str]] = &[
            &["rolap-server"],
            &["rolap-server", "run"],
            &["rolap-server", "check-config"],
            &["rolap-server", "init"],
            &["rolap-server", "init", "--data-dir", "D:/rolap/data"],
            &["rolap-server", "service"],
            &["rolap-server", "run", "--config", "D:/rolap/rolap.toml"],
        ];
        for args in cases {
            Cli::try_parse_from(*args).unwrap_or_else(|e| panic!("{args:?} does not parse: {e}"));
        }
    }

    /// `--log-dir` on `init` is the global flag, and it must reach the template:
    /// an operator who runs `init --log-dir D:\logs` and then gets a config
    /// pointing at `%ProgramData%\rolap\logs` has been told the wrong thing.
    #[test]
    fn init_plans_the_paths_the_flags_name() {
        let cli = Cli::try_parse_from([
            "rolap-server",
            "init",
            "--data-dir",
            "D:/rolap/data",
            "--log-dir",
            "D:/rolap/logs",
            "--bind",
            "0.0.0.0:8443",
            "--config",
            "D:/rolap/rolap.toml",
            "--schema",
            "D:/rolap/schema.yaml",
        ])
        .expect("init parses");

        let plan = plan_init(&cli, Some(PathBuf::from("D:/rolap/data")));
        assert_eq!(plan.data_dir, PathBuf::from("D:/rolap/data"));
        assert_eq!(plan.log_dir, PathBuf::from("D:/rolap/logs"));
        assert_eq!(plan.bind, "0.0.0.0:8443");
        assert_eq!(plan.config_path, PathBuf::from("D:/rolap/rolap.toml"));
        assert_eq!(plan.schema, Some(PathBuf::from("D:/rolap/schema.yaml")));
        // The database lives beside the data unless it was named explicitly.
        assert_eq!(plan.db_path, PathBuf::from("D:/rolap/data/rolap.db"));
    }

    #[test]
    fn an_explicit_database_path_wins_over_the_data_directory() {
        let cli = Cli::try_parse_from([
            "rolap-server",
            "init",
            "--data-dir",
            "D:/rolap/data",
            "--db-path",
            "E:/audit/rolap.db",
        ])
        .expect("init parses");
        let plan = plan_init(&cli, Some(PathBuf::from("D:/rolap/data")));
        assert_eq!(plan.db_path, PathBuf::from("E:/audit/rolap.db"));
    }

    /// A bare invocation has always meant "serve"; every script in the repository
    /// and every connection string written before R2 depends on that.
    #[test]
    fn no_subcommand_still_means_run() {
        let mut cli = Cli::try_parse_from(["rolap-server"]).expect("bare invocation parses");
        assert!(cli.command.is_none());
        let command = cli.command.take().unwrap_or(Command::Run);
        assert!(matches!(command, Command::Run));
    }
}

//! Tauri backend for the rolap-desktop app (ADR-0006).
//!
//! Talks to rolap-server over the public HTTP endpoint: `/xmla` for SOAP and
//! the authenticated control plane for validation, reload and status
//! (DESKTOP_SPEC.md §3). Local filesystem work — reading, validating the
//! shape of, archiving and writing schema files — stays in this crate.

mod commands;
pub mod config;
pub mod connect;
mod credentials;
pub mod fault;
mod tls;
mod xmla;

use std::sync::Mutex;

use tauri::Manager;

/// Tauri application state.
pub struct AppState {
    /// Loaded OlapAssist.yaml configuration (wrapped in Mutex for mutability).
    pub assist_config: Mutex<config::AssistConfig>,
    /// Last verdict of the connect sequence, per profile state (P4d).
    pub server_status: connect::StatusCache,
}

impl AppState {
    pub fn new(assist_config: config::AssistConfig) -> Self {
        Self {
            assist_config: Mutex::new(assist_config),
            server_status: connect::StatusCache::default(),
        }
    }
}

/// Wrap a command result so a failure is logged, not just toasted.
pub fn log_cmd<T>(target: &str, r: Result<T, String>) -> Result<T, String> {
    r.map_err(|e| commands::cmd_err(target, e))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_log::Builder::default().build())
        .setup(|app| {
            let assist_config = config::AssistConfig::load()?;

            // Centralized logging first, so everything after this point -
            // including a failed setup - is recorded. Resolution order:
            // logging.dir, then ROLAP_LOG_DIR (inside resolve_dir), then the
            // project folder's logs/ dir, then %TEMP%\olap-assist.
            let log_dir = rolap_logging::init(
                Some(&assist_config.default_log_dir()),
                rolap_logging::FILE_PREFIX,
                // The desktop writes little; daily rotation is enough and keeps
                // its Settings card describing one file per day.
                None,
                rolap_logging::DEFAULT_RETENTION_DAYS,
            );
            tracing::info!(target: "startup", log_dir = %log_dir.display(), "desktop starting");

            app.manage(AppState::new(assist_config));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_databases,
            commands::get_active_database,
            commands::add_database,
            commands::remove_database,
            commands::set_active_database,
            commands::update_database,
            commands::schema::list_schema_files,
            commands::schema::read_schema_file,
            commands::schema::validate_local,
            commands::schema::get_cube_graph,
            commands::schema::list_schema_archive,
            commands::schema::restore_schema_archive,
            commands::validate_schema_remote,
            commands::save_schema_file_archived,
            commands::list_schemas,
            commands::reload_schema,
            commands::get_server_info,
            commands::get_server_capabilities,
            commands::get_server_settings,
            commands::set_server_settings,
            commands::keychain_status,
            commands::select_server_profile,
            commands::remove_server_profile,
            commands::allow_config_password,
            commands::server_certificate,
            commands::pin_server_certificate,
            commands::clear_server_pin,
            commands::server_status,
            commands::execute_mdx,
            commands::explain_mdx,
            commands::sync_live_catalog,
            commands::xmla_discover,
            commands::list_datasources,
            commands::introspect_source_tables,
            commands::introspect_table_columns,
            commands::preview_source_table,
            commands::probe_connection,
            commands::probe_database,
            commands::log_frontend_event,
            commands::logs::read_logs,
            commands::logs::get_logging_settings,
            commands::logs::set_log_dir,
            commands::query_log::query_history,
            commands::query_log::purge_query_history,
            commands::audit::list_system_events,
            commands::audit::purge_system_events,
            commands::audit::get_audit_summary,
            commands::audit::list_active_queries,
            commands::audit::cancel_running_query,
            commands::audit::get_cache_stats,
            commands::audit::invalidate_cache,
            commands::audit::semantic_drillthrough,
            commands::audit::create_pivot_report,
            commands::audit::get_pivot_report,
            commands::audit::list_pivot_reports,
            commands::audit::list_tasks,
            commands::audit::cancel_task,
            commands::audit::export_query_logs,
            commands::audit::export_system_events,
            commands::audit::list_iceberg_tables,
            commands::audit::list_iceberg_snapshots,
            commands::audit::run_iceberg_maintenance,
            commands::audit::get_license_status,
            commands::audit::activate_license_key,
            commands::audit::start_trial_license,
            commands::audit::deactivate_license,
            commands::audit::get_flight_diagnostics,
            commands::audit::run_flight_stream_probe,
            commands::server_logs::list_server_log_files,
            commands::server_logs::read_server_logs,
        ])
        .run(tauri::generate_context!())
        .expect("error while running rolap-desktop");
}

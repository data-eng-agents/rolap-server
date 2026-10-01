//! Tauri backend for the rolap-desktop app (ADR-0006).
//!
//! Talks to rolap-server over the public HTTP endpoint: `/xmla` for SOAP and
//! the authenticated control plane for validation, reload and status
//! (DESKTOP_SPEC.md §3). Local filesystem work — reading, validating the
//! shape of, archiving and writing schema files — stays in this crate.

mod commands;
pub mod config;
mod xmla;

use std::sync::Mutex;

use tauri::Manager;

/// Tauri application state.
pub struct AppState {
    /// Loaded OlapAssist.yaml configuration (wrapped in Mutex for mutability).
    pub assist_config: Mutex<config::AssistConfig>,
}

impl AppState {
    pub fn new(assist_config: config::AssistConfig) -> Self {
        Self {
            assist_config: Mutex::new(assist_config),
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .setup(|app| {
            let assist_config = config::AssistConfig::load()?;
            app.manage(AppState::new(assist_config));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_databases,
            commands::get_active_database,
            commands::add_database,
            commands::remove_database,
            commands::set_active_database,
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
            commands::get_server_settings,
            commands::set_server_settings,
            commands::execute_mdx,
            commands::xmla_discover,
        ])
        .run(tauri::generate_context!())
        .expect("error while running rolap-desktop");
}

//! Tauri backend for the rolap-desktop app (ADR-0006).
//!
//! Talks to rolap-server over a Unix domain socket (Windows: named pipe)
//! using a JSON-RPC-style protocol. The frontend invokes Tauri commands;
//! the backend forwards them to the server and returns results.

mod commands;
pub mod config;
mod ipc;
mod mgmt;
mod xmla;

use std::sync::Mutex;

use tauri::Manager;

/// Tauri application state.
pub struct AppState {
    /// Path to the Unix socket / named pipe.
    pub socket_path: String,
    /// Loaded OlapAssist.yaml configuration (wrapped in Mutex for mutability).
    pub assist_config: Mutex<config::AssistConfig>,
}

impl AppState {
    pub fn new(socket_path: String, assist_config: config::AssistConfig) -> Self {
        Self {
            socket_path,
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
            let socket_path = commands::default_socket_path();
            mgmt::spawn(socket_path.clone());
            app.manage(AppState::new(socket_path, assist_config));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::health,
            commands::list_schemas,
            commands::load_schema,
            commands::reload_schema,
            commands::get_server_info,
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
            commands::get_server_settings,
            commands::set_server_settings,
            commands::execute_mdx,
            commands::xmla_discover,
        ])
        .run(tauri::generate_context!())
        .expect("error while running rolap-desktop");
}

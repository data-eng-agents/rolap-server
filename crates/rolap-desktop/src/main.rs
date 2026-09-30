//! OlapAssist Studio — Desktop management application for OlapAssist servers.
//!
//! This is the entry point for the Tauri-based desktop application.
//! It loads the OlapAssist.yaml configuration, starts the management
//! IPC server, and launches the Tauri UI.

// Prevents an additional console window on Windows in release mode.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// Application entry point.
fn main() {
    // Load OlapAssist.yaml early so config errors surface with a clear
    // message instead of a silent Tauri startup failure.
    if let Err(e) = rolap_desktop::config::AssistConfig::load() {
        eprintln!("Failed to load OlapAssist.yaml: {e}");
        std::process::exit(1);
    }
    rolap_desktop::run();
}

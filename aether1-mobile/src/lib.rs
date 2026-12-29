//! Thin Tauri 2 mobile shell for Aurora1.
//!
//! Loads the shared `../frontend` HUD without pulling any desktop-only crates
//! (bubblewrap, PTY, tray, global shortcuts, enigo, gix, relate, pdf-extract,
//! or server-side TLS/mDNS). Pairing config is persisted privately in the app
//! data directory with token redaction in logs (`pairing.rs`).

pub mod pairing;

use pairing::PairingConfig;
use tauri::Manager;

fn data_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|e| format!("cannot locate mobile app data directory: {e}"))
}

#[tauri::command]
fn get_pairing_config(app: tauri::AppHandle) -> Result<Option<PairingConfig>, String> {
    pairing::load(&data_dir(&app)?)
}

#[tauri::command]
fn save_pairing_config(
    app: tauri::AppHandle,
    config: PairingConfig,
) -> Result<PairingConfig, String> {
    pairing::save(&data_dir(&app)?, config)
}

#[tauri::command]
fn clear_pairing_config(app: tauri::AppHandle) -> Result<(), String> {
    pairing::clear(&data_dir(&app)?)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_gemini_nano::init())
        .invoke_handler(tauri::generate_handler![
            get_pairing_config,
            save_pairing_config,
            clear_pairing_config,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Aurora1 mobile shell");
}

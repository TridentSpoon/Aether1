//! Thin Tauri 2 mobile shell for Aurora1.
//!
//! Milestone 1 scaffold: loads the shared `../frontend` HUD without pulling any
//! desktop-only crates (bubblewrap, PTY, tray, global shortcuts, enigo, gix,
//! relate, pdf-extract, or server-side TLS/mDNS). Native Android pairing,
//! TLS certificate fingerprint pinning, and Keystore token storage are planned
//! as the next milestones.

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running Aurora1 mobile shell");
}

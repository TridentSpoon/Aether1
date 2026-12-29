//! Optional on-device Gemini Nano Tauri 2 plugin for Aurora1 on Android.
//!
//! Uses Google's ML Kit GenAI Prompt API (`com.google.mlkit:genai-prompt:1.0.0`)
//! backed by Android AICore system service. Inference runs on-device with no
//! API key and no direct outbound HTTP requests from Aurora1.
//!
//! Notice: Google's ML Kit GenAI API Additional Terms of Service apply.
//! Unsupported devices and devices with unlocked bootloaders report
//! `status: "unavailable"`.

use tauri::{
    plugin::{Builder, TauriPlugin},
    Manager, Runtime,
};

mod commands;
#[cfg(not(mobile))]
mod desktop;
#[cfg(mobile)]
mod mobile;
pub mod models;

#[cfg(not(mobile))]
use desktop::GeminiNano;
#[cfg(mobile)]
use mobile::GeminiNano;

/// Extension trait providing access to the Gemini Nano plugin handle.
pub trait GeminiNanoExt<R: Runtime> {
    fn gemini_nano(&self) -> &GeminiNano<R>;
}

impl<R: Runtime, T: Manager<R>> GeminiNanoExt<R> for T {
    fn gemini_nano(&self) -> &GeminiNano<R> {
        self.state::<GeminiNano<R>>().inner()
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("gemini-nano")
        .invoke_handler(tauri::generate_handler![
            commands::status,
            commands::download,
            commands::generate,
        ])
        .setup(|app, api| {
            #[cfg(mobile)]
            let plugin = mobile::init(app, api)?;
            #[cfg(not(mobile))]
            let plugin = desktop::init(app, api)?;
            app.manage(plugin);
            Ok(())
        })
        .build()
}

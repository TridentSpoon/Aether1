use tauri::{
    plugin::{PluginApi, PluginHandle},
    AppHandle, Runtime,
};

use crate::models::{
    DownloadResponse, GenerateResponse, NormalizedGeneratePayload, StatusResponse,
};

#[cfg(target_os = "android")]
const PLUGIN_IDENTIFIER: &str = "com.tridentspoon.aether1.gemininano";

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<GeminiNano<R>, String> {
    #[cfg(target_os = "android")]
    let handle = api
        .register_android_plugin(PLUGIN_IDENTIFIER, "GeminiNanoPlugin")
        .map_err(|e| format!("failed to register Gemini Nano Android plugin: {e}"))?;
    #[cfg(not(target_os = "android"))]
    let _ = api;

    Ok(GeminiNano {
        #[cfg(target_os = "android")]
        handle,
        #[cfg(not(target_os = "android"))]
        _phantom: std::marker::PhantomData,
    })
}

/// Mobile bridge delegating to `GeminiNanoPlugin.kt` (ML Kit GenAI Prompt API).
pub struct GeminiNano<R: Runtime> {
    #[cfg(target_os = "android")]
    handle: PluginHandle<R>,
    #[cfg(not(target_os = "android"))]
    _phantom: std::marker::PhantomData<R>,
}

impl<R: Runtime> GeminiNano<R> {
    pub fn status(&self) -> Result<StatusResponse, String> {
        #[cfg(target_os = "android")]
        {
            self.handle
                .run_mobile_plugin("status", ())
                .map_err(|e| format!("Gemini Nano status check failed: {e}"))
        }
        #[cfg(not(target_os = "android"))]
        {
            Ok(StatusResponse::unavailable(
                "Gemini Nano via Android AICore is only available on supported Android devices.",
            ))
        }
    }

    pub fn download(&self) -> Result<DownloadResponse, String> {
        #[cfg(target_os = "android")]
        {
            self.handle
                .run_mobile_plugin("download", ())
                .map_err(|e| format!("Gemini Nano download failed: {e}"))
        }
        #[cfg(not(target_os = "android"))]
        {
            Ok(DownloadResponse {
                status: "unavailable".to_string(),
                bytes_downloaded: 0,
                message:
                    "Gemini Nano model download is only available on supported Android devices."
                        .to_string(),
            })
        }
    }

    pub fn generate(&self, payload: NormalizedGeneratePayload) -> Result<GenerateResponse, String> {
        #[cfg(target_os = "android")]
        {
            self.handle
                .run_mobile_plugin("generate", payload)
                .map_err(|e| format!("Gemini Nano generation failed: {e}"))
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = payload;
            Err(
                "Gemini Nano via Android AICore is only available on supported Android devices."
                    .to_string(),
            )
        }
    }
}

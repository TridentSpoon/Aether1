use tauri::{plugin::PluginApi, AppHandle, Runtime};

use crate::models::{
    DownloadResponse, GenerateResponse, NormalizedGeneratePayload, StatusResponse,
};

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<GeminiNano<R>, String> {
    Ok(GeminiNano(app.clone()))
}

/// Non-Android fallback so `aether1-mobile` compiles and tests cleanly on
/// desktop hosts where Android AICore / Gemini Nano does not exist.
pub struct GeminiNano<R: Runtime>(#[allow(dead_code)] AppHandle<R>);

impl<R: Runtime> GeminiNano<R> {
    pub fn status(&self) -> Result<StatusResponse, String> {
        Ok(StatusResponse::unavailable(
            "Gemini Nano via Android AICore is only available on supported Android devices.",
        ))
    }

    pub fn download(&self) -> Result<DownloadResponse, String> {
        Ok(DownloadResponse {
            status: "unavailable".to_string(),
            bytes_downloaded: 0,
            message: "Gemini Nano model download is only available on supported Android devices."
                .to_string(),
        })
    }

    pub fn generate(
        &self,
        _payload: NormalizedGeneratePayload,
    ) -> Result<GenerateResponse, String> {
        Err(
            "Gemini Nano via Android AICore is unavailable on this platform. Pair with your desktop Aurora1 instance or configure a cloud provider."
                .to_string(),
        )
    }
}

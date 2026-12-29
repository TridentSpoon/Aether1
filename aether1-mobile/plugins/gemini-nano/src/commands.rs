use tauri::{command, AppHandle, Runtime};

use crate::models::{
    normalize_request, DownloadResponse, GenerateRequest, GenerateResponse, StatusResponse,
};
use crate::GeminiNanoExt;

#[command]
pub(crate) async fn status<R: Runtime>(app: AppHandle<R>) -> Result<StatusResponse, String> {
    app.gemini_nano().status()
}

#[command]
pub(crate) async fn download<R: Runtime>(app: AppHandle<R>) -> Result<DownloadResponse, String> {
    app.gemini_nano().download()
}

#[command]
pub(crate) async fn generate<R: Runtime>(
    app: AppHandle<R>,
    request: GenerateRequest,
) -> Result<GenerateResponse, String> {
    let payload = normalize_request(request)?;
    app.gemini_nano().generate(payload)
}

use serde::{Deserialize, Serialize};

/// Rough safety cap before sending text to AICore. Gemini Nano's active
/// context window is typically ~4,000 tokens (checked accurately on-device
/// via `countTokens()` / `getTokenLimit()` in Kotlin).
pub const MAX_PROMPT_CHARS: usize = 16_000;

/// Availability status reported by ML Kit GenAI Prompt API (`FeatureStatus`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelStatus {
    Unavailable,
    Downloadable,
    Downloading,
    Available,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    pub status: ModelStatus,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_limit: Option<u32>,
}

impl StatusResponse {
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            status: ModelStatus::Unavailable,
            message: message.into(),
            token_limit: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadResponse {
    /// One of: "completed", "already_available", "downloading", "unavailable", "failed".
    pub status: String,
    pub bytes_downloaded: u64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    /// Accepted roles: "user", "model", or "assistant" (normalized to "model").
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateRequest {
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub top_k: Option<u32>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
}

/// Canonical payload forwarded to the Kotlin plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedGeneratePayload {
    pub messages: Vec<ChatMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateResponse {
    pub text: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u32>,
}

/// Validates and normalizes a generation request before handing it to AICore.
///
/// Rejects empty inputs, oversized prompts, and out-of-range sampling options
/// so bad calls fail fast with an actionable message.
pub fn normalize_request(req: GenerateRequest) -> Result<NormalizedGeneratePayload, String> {
    let mut messages = Vec::new();
    let mut total_chars = 0usize;

    if !req.messages.is_empty() {
        for msg in req.messages {
            let text = msg.text.trim();
            if text.is_empty() {
                continue;
            }
            let role = match msg.role.trim().to_ascii_lowercase().as_str() {
                "user" => "user",
                "model" | "assistant" => "model",
                other => {
                    return Err(format!(
                        "Unsupported message role '{other}'. Use 'user' or 'model'."
                    ));
                }
            };
            total_chars = total_chars.saturating_add(text.chars().count());
            messages.push(ChatMessage {
                role: role.to_string(),
                text: text.to_string(),
            });
        }
    } else if let Some(prompt) = req.prompt {
        let trimmed = prompt.trim();
        if !trimmed.is_empty() {
            total_chars = trimmed.chars().count();
            messages.push(ChatMessage {
                role: "user".to_string(),
                text: trimmed.to_string(),
            });
        }
    }

    if messages.is_empty() {
        return Err("Provide a non-empty prompt or at least one message.".to_string());
    }

    if total_chars > MAX_PROMPT_CHARS {
        return Err(format!(
            "Prompt is too long for on-device Gemini Nano ({total_chars} chars; limit ~{MAX_PROMPT_CHARS} chars / ~4,000 tokens). Shorten the message or use a paired desktop / cloud model."
        ));
    }

    if let Some(temp) = req.temperature {
        if !(0.0..=1.0).contains(&temp) {
            return Err("temperature must be between 0.0 and 1.0.".to_string());
        }
    }

    Ok(NormalizedGeneratePayload {
        messages,
        temperature: req.temperature,
        top_k: req.top_k,
        max_output_tokens: req.max_output_tokens,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_single_prompt() {
        let payload = normalize_request(GenerateRequest {
            prompt: Some("  Hello Nano  ".to_string()),
            ..Default::default()
        })
        .expect("valid prompt");
        assert_eq!(
            payload.messages,
            vec![ChatMessage {
                role: "user".to_string(),
                text: "Hello Nano".to_string(),
            }]
        );
    }

    #[test]
    fn maps_assistant_role_to_model_and_skips_blank_turns() {
        let payload = normalize_request(GenerateRequest {
            messages: vec![
                ChatMessage {
                    role: "user".to_string(),
                    text: "Hi".to_string(),
                },
                ChatMessage {
                    role: "assistant".to_string(),
                    text: "Hello!".to_string(),
                },
                ChatMessage {
                    role: "user".to_string(),
                    text: "   ".to_string(),
                },
            ],
            ..Default::default()
        })
        .expect("valid history");
        assert_eq!(payload.messages.len(), 2);
        assert_eq!(payload.messages[1].role, "model");
    }

    #[test]
    fn rejects_empty_oversized_and_bad_role() {
        assert!(normalize_request(GenerateRequest::default()).is_err());

        let huge = "a".repeat(MAX_PROMPT_CHARS + 1);
        assert!(normalize_request(GenerateRequest {
            prompt: Some(huge),
            ..Default::default()
        })
        .is_err());

        assert!(normalize_request(GenerateRequest {
            messages: vec![ChatMessage {
                role: "system".to_string(),
                text: "hi".to_string(),
            }],
            ..Default::default()
        })
        .is_err());
    }
}

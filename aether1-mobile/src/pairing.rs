//! Pairing configuration and TLS certificate fingerprint validation for Aurora1 mobile.
//!
//! Stores the paired desktop host URL (`aether1 --serve --lan`), its pinned SHA-256
//! certificate fingerprint, and the per-device bearer token issued during pairing.
//! `Debug` intentionally redacts `device_token` so tokens cannot leak into logs.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE_NAME: &str = "pairing.json";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingConfig {
    pub host_url: String,
    /// Lowercase 64-character SHA-256 hex digest of the host's TLS certificate.
    pub cert_fingerprint_sha256: String,
    /// Per-device bearer token from `aether1 --serve --lan`.
    pub device_token: String,
}

impl fmt::Debug for PairingConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingConfig")
            .field("host_url", &self.host_url)
            .field("cert_fingerprint_sha256", &self.cert_fingerprint_sha256)
            .field("device_token", &"<redacted>")
            .finish()
    }
}

/// Validates and normalizes a desktop host URL.
/// Requires `https://` for LAN/remote hosts; allows `http://` only for loopback testing.
pub fn normalize_host_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Host URL is required.".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("https://") {
        if rest.is_empty() || rest.contains(char::is_whitespace) {
            return Err("Host URL must be a valid https:// address.".to_string());
        }
        return Ok(trimmed.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("http://") {
        let host = rest.split('/').next().unwrap_or("");
        let host_only = host.split(':').next().unwrap_or("");
        let is_loopback =
            host_only == "localhost" || host_only == "127.0.0.1" || host_only == "[::1]";
        if is_loopback {
            return Ok(trimmed.to_string());
        }
        return Err("Use https:// for LAN hosts (aether1 --serve --lan uses TLS).".to_string());
    }
    Err("Host URL must start with https://.".to_string())
}

/// Normalizes a SHA-256 certificate fingerprint (accepts optional `:` or space separators)
/// and verifies it is exactly 64 hex characters (32 bytes).
pub fn normalize_fingerprint(raw: &str) -> Result<String, String> {
    let hex: String = raw
        .chars()
        .filter(|c| !matches!(c, ':' | ' ' | '-' | '\t' | '\n' | '\r'))
        .collect();
    let lower = hex.to_ascii_lowercase();
    if lower.len() != 64 || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(
            "Certificate fingerprint must be a 64-character SHA-256 hex digest (optional colons)."
                .to_string(),
        );
    }
    Ok(lower)
}

/// Validates all fields of a pairing configuration and returns the normalized copy.
pub fn validate(config: PairingConfig) -> Result<PairingConfig, String> {
    let host_url = normalize_host_url(&config.host_url)?;
    let cert_fingerprint_sha256 = normalize_fingerprint(&config.cert_fingerprint_sha256)?;
    let device_token = config.device_token.trim().to_string();
    if device_token.is_empty() {
        return Err("Device token is required.".to_string());
    }
    Ok(PairingConfig {
        host_url,
        cert_fingerprint_sha256,
        device_token,
    })
}

pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

pub fn load(data_dir: &Path) -> Result<Option<PairingConfig>, String> {
    let path = config_path(data_dir);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let parsed: PairingConfig = serde_json::from_str(&text)
        .map_err(|e| format!("invalid pairing config {}: {e}", path.display()))?;
    Ok(Some(validate(parsed)?))
}

pub fn save(data_dir: &Path, config: PairingConfig) -> Result<PairingConfig, String> {
    let valid = validate(config)?;
    std::fs::create_dir_all(data_dir)
        .map_err(|e| format!("cannot create {}: {e}", data_dir.display()))?;
    let path = config_path(data_dir);
    let json = serde_json::to_string_pretty(&valid)
        .map_err(|e| format!("cannot serialize pairing config: {e}"))?;
    std::fs::write(&path, json).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(valid)
}

pub fn clear(data_dir: &Path) -> Result<(), String> {
    let path = config_path(data_dir);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_FP: &str = "01:23:45:67:89:ab:cd:ef:01:23:45:67:89:ab:cd:ef:01:23:45:67:89:ab:cd:ef:01:23:45:67:89:ab:cd:ef";

    #[test]
    fn validates_and_normalizes_pairing_config() {
        let cfg = validate(PairingConfig {
            host_url: "https://192.168.1.20:8378/".to_string(),
            cert_fingerprint_sha256: SAMPLE_FP.to_uppercase(),
            device_token: "  tok-123  ".to_string(),
        })
        .unwrap();

        assert_eq!(cfg.host_url, "https://192.168.1.20:8378");
        assert_eq!(cfg.cert_fingerprint_sha256.len(), 64);
        assert_eq!(cfg.device_token, "tok-123");
        assert!(!format!("{cfg:?}").contains("tok-123"));
    }

    #[test]
    fn rejects_insecure_lan_http_and_bad_fingerprints() {
        assert!(normalize_host_url("http://192.168.1.20:8378").is_err());
        assert!(normalize_host_url("http://127.0.0.1:8378").is_ok());
        assert!(normalize_fingerprint("not-a-fingerprint").is_err());
        assert!(normalize_fingerprint("abcd").is_err());
    }

    #[test]
    fn saves_loads_and_clears_pairing_file() {
        let dir = std::env::temp_dir().join(format!("aether1_mobile_pair_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        assert!(load(&dir).unwrap().is_none());
        let saved = save(
            &dir,
            PairingConfig {
                host_url: "https://10.0.0.5:8378".to_string(),
                cert_fingerprint_sha256: SAMPLE_FP.to_string(),
                device_token: "dev-tok".to_string(),
            },
        )
        .unwrap();
        assert_eq!(load(&dir).unwrap(), Some(saved));

        clear(&dir).unwrap();
        assert!(load(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

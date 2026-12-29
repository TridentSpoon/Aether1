# Aurora1 Mobile Shell (`aether1-mobile`)

Thin Tauri 2 client shell for Android that reuses the shared `../frontend` UI and connects
to a desktop host running `aether1 --serve --lan`.

## Why a separate crate

The desktop binary (`../src-tauri`) bundles desktop-only components (`bubblewrap`, `openat`,
`enigo`, `portable-pty`, tray icon, global shortcuts, autostart, `gix`, `relate`,
`pdf-extract`, mDNS/TLS server). Keeping the Android shell separate avoids gating 60+ files
and keeps the mobile binary small and free of extra networking crates.

## Status

- ✅ Milestone 1: Minimal Tauri 2 crate (`cdylib` / `staticlib` / `rlib`) with `tauri::mobile_entry_point`, shared `../frontend` bundle, strict CSP, and minimal capability
- ✅ Milestone 2 (foundation): Validated pairing config + SHA-256 TLS certificate fingerprint normalization + token-redacted `Debug` + private app-data persistence (`src/pairing.rs`, `get/save/clear_pairing_config` IPC commands)
- ✅ Milestone 3: GitHub Actions workflow (`.github/workflows/android-mobile.yml`) building and uploading an `aarch64` debug APK artifact
- ✅ Optional on-device Gemini Nano plugin (`plugins/gemini-nano/`): Tauri 2 Rust + Kotlin bridge using Google's ML Kit GenAI Prompt API (`com.google.mlkit:genai-prompt:1.0.0`) via Android AICore (`plugin:gemini-nano|status`, `download`, `generate`)
- ⏳ Milestone 4: Native Android Keystore token storage, TLS pinning transport hook, back gesture, notifications, and voice bridge

## Optional Gemini Nano (Android AICore)

The `plugins/gemini-nano` local Tauri 2 plugin adds optional on-device inference on supported Android phones (requires API 26+, Kotlin 2.0+, locked bootloader, and an up-to-date Android AICore). On desktop/unsupported devices it safely returns `status: "unavailable"`. Google's **ML Kit GenAI API Additional Terms of Service** apply to Gemini Nano usage.

## Local Android build prerequisites

1. Install Android NDK and set `NDK_HOME` (SDK platforms 34–36 are sufficient).
2. Add Rust Android targets:
   ```sh
   rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
   ```
3. Install Tauri CLI (`cargo install tauri-cli --version "^2"`), then from `aether1-mobile/`:
   ```sh
   cargo tauri android init
   cargo tauri android build --apk --target aarch64
   ```

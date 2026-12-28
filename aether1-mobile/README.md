# Aurora1 Mobile Shell (`aether1-mobile`)

Thin Tauri 2 client shell for Android that reuses the shared `../frontend` UI and connects
to a desktop host running `aether1 --serve --lan`.

## Why a separate crate

The desktop binary (`../src-tauri`) bundles desktop-only components (`bubblewrap`, `openat`,
`enigo`, `portable-pty`, tray icon, global shortcuts, autostart, `gix`, `relate`,
`pdf-extract`, mDNS/TLS server). Keeping the Android shell separate avoids gating 60+ files
and keeps the mobile binary small and free of extra networking crates.

## Status (Milestone 1)

- ✅ Minimal Tauri 2 crate (`cdylib` / `staticlib` / `rlib`) with `tauri::mobile_entry_point`
- ✅ Shared `../frontend` bundle and strict CSP matching `src-tauri/tauri.conf.json`
- ✅ Minimal `core:default` / `core:event:default` capability
- ⏳ Milestone 2: Native Android pairing + TLS certificate fingerprint pinning + Keystore storage
- ⏳ Milestone 3: GitHub Actions workflow building an `aarch64` APK
- ⏳ Milestone 4: Android back gesture, notifications, and voice bridge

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

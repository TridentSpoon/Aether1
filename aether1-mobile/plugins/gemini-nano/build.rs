const COMMANDS: &[&str] = &["status", "download", "generate"];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .build();
}

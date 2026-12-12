// Which browser Aurora's window is.
//
// A Chromium-family browser the operator already has: Chromium itself, Google Chrome, Brave
// or Microsoft Edge. Downloading one for her, the way Graft is installed, is still an open
// question (docs/BROWSER_COMPANION.md), so this only ever finds a browser that is there.
// `AETHER1_BROWSER` names one explicitly, for a browser somewhere unusual.
//
// Starting a second copy of the operator's everyday browser with its own profile directory does not
// touch their everyday window, tabs or logins: a different `--user-data-dir` is a separate
// browser as far as Chromium is concerned.

use std::path::{Path, PathBuf};

/// Names to look for on PATH, in order.
const ON_PATH: &[&str] = &[
    "chromium",
    "chromium-browser",
    "google-chrome-stable",
    "google-chrome",
    "brave-browser",
    "microsoft-edge-stable",
    "microsoft-edge",
];

#[cfg(target_os = "macos")]
const KNOWN_PLACES: &[&str] = &[
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
];

#[cfg(target_os = "windows")]
const KNOWN_PLACES: &[&str] = &[
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
];

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const KNOWN_PLACES: &[&str] = &["/usr/lib/chromium/chromium", "/opt/google/chrome/chrome"];

/// The browser to start, or a sentence saying none was found.
pub fn find() -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os("AETHER1_BROWSER") {
        let named = PathBuf::from(named);
        return if named.is_file() {
            Ok(named)
        } else {
            Err(format!(
                "AETHER1_BROWSER names {}, which is not there",
                named.display()
            ))
        };
    }
    ON_PATH
        .iter()
        .find_map(|name| which::which(name).ok())
        .or_else(|| {
            KNOWN_PLACES
                .iter()
                .map(Path::new)
                .find(|place| place.is_file())
                .map(Path::to_path_buf)
        })
        .ok_or_else(|| {
            "no Chromium-family browser was found on this computer (Chromium, Chrome, Brave \
             or Edge). Install one, or set AETHER1_BROWSER to the browser's program."
                .to_string()
        })
}

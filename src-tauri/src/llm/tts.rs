// Speech synthesis, local first.
//
// The system synthesizer is the default on every platform. Optional local model engines
// remain for users who install their own model; msedge-tts is an explicit online choice.
// msedge-tts is a client for the
// "MSEdge Read Aloud" WebSocket API -- better voices, but it means the text of everything
// the companion says travels to Microsoft, including anything it read off your disk.
//
// Auto tries the OS voice first and an explicitly installed local model second. It never
// silently sends speech text to a cloud service.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, OnceLock};

use msedge_tts::tts::client::connect;
use msedge_tts::tts::SpeechConfig;
use serde::Serialize;

pub const DEFAULT_VOICE: &str = "en-US-AriaNeural";
/// How the two named engines are referred to when Aether1 is explaining itself. Piper and
/// msedge-tts are the names in the code; these are the names a person can act on.
pub const LOCAL_NAME: &str = "Piper (the good offline voice)";
pub const CLOUD_NAME: &str = "Microsoft's online voice";
/// Binaries that are Piper, in the order they are tried. The project has renamed its CLI
/// over time and distributions disagree, so all three are worth looking for.
///
/// Unambiguous names first, and `piper` last, because **there is another program called
/// `piper`**: the GTK application that configures gaming mice, which is what
/// `pacman -S piper` installs on Arch and what a search for "piper linux" finds first. It
/// puts a binary called `piper` on the PATH, so a machine that has it and not Piper TTS
/// used to report the good offline voice as installed and then produce silence. Ordering
/// alone does not fix that -- see `is_piper_tts`, which is what actually decides.
const PIPER_BINARIES: &[&str] = &["piper-tts", "piper_tts", "piper"];
/// Where a Piper voice is looked for when no path is configured.
///
/// The `~/.local/share` entries are on both lists on purpose: installer/aether1.iss puts
/// the bundled voice in `%USERPROFILE%\.local\share\piper\voices` on Windows too, so
/// that one location means the same thing everywhere. The `/usr` entries are the ones
/// that do not exist on Windows, and listing them there is worse than useless -- this
/// list is printed verbatim in the "no voice found" message, so an operator staring at
/// it would be sent looking in folders their machine cannot have.
#[cfg(windows)]
const PIPER_VOICE_DIRS: &[&str] = &["~/.local/share/piper/voices", "~/.local/share/piper"];
#[cfg(not(windows))]
const PIPER_VOICE_DIRS: &[&str] = &[
    "~/.local/share/piper/voices",
    "~/.local/share/piper",
    "/usr/share/piper/voices",
    "/usr/local/share/piper-voices",
];
const DEFAULT_RATE: i32 = 5; // matches tts_engine.py's "+5%"
const DEFAULT_PITCH: i32 = 2; // matches tts_engine.py's "+2Hz"

static CODE_BLOCK_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?s)```.*?```").unwrap());
static INLINE_CODE_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"`([^`]+)`").unwrap());
static MD_LINK_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\[([^\]]+)\]\([^)]+\)").unwrap());
static MD_SYMBOLS_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"[#*_~>\u{2501}\u{2500}\u{2550}]").unwrap());
/// A citation, "[2]" or "[1, 3]". It is a link on screen and noise in the ear -- "bracket two
/// bracket" read out after every fact. See `tools::sources`.
static CITATION_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\s*\[\d{1,3}(?:\s*,\s*\d{1,3})*\]").unwrap());
static WHITESPACE_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\s+").unwrap());

/// The text with its citations taken out, by the rule `tools::sources` reads them with: a
/// bracket straight after a word is an index ("items[1]"), and is part of what is said.
fn without_citations(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut last_citation_end: Option<usize> = None;
    for found in CITATION_RE.find_iter(text) {
        let bracket = found.start() + (found.as_str().len() - found.as_str().trim_start().len());
        let spaced = bracket > found.start();
        let after_word = !spaced
            && match text[..found.start()].chars().next_back() {
                Some(']') => last_citation_end != Some(found.start()),
                Some(c) => c.is_alphanumeric() || c == '_',
                None => false,
            };
        if after_word {
            continue;
        }
        out.push_str(&text[last..found.start()]);
        last = found.end();
        last_citation_end = Some(found.end());
    }
    out.push_str(&text[last..]);
    out
}

/// Strips markdown syntax and formatting characters so speech sounds natural, matching
/// tts_engine.py's _sanitize_text.
fn sanitize_text(text: &str) -> String {
    let text = CODE_BLOCK_RE.replace_all(text, "code block omitted");
    let text = INLINE_CODE_RE.replace_all(&text, "$1");
    let text = MD_LINK_RE.replace_all(&text, "$1");
    let text = without_citations(&text);
    let text = MD_SYMBOLS_RE.replace_all(&text, " ");
    WHITESPACE_RE.replace_all(&text, " ").trim().to_string()
}

fn cache_key(text: &str, voice: &str, rate: i32, pitch: i32) -> String {
    let mut hasher = DefaultHasher::new();
    (text, voice, rate, pitch).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Which engine to use. `Auto` tries the platform's system voice first, followed by a
/// configured local Piper model. Cloud synthesis only runs when explicitly selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Auto,
    Local,
    Cloud,
    Os,
}

impl Engine {
    /// What this engine means once local-only mode has had its say.
    ///
    /// Local-only mode keeps synthesis on the machine. An explicit cloud choice is
    /// overruled by the OS synthesizer, which is available without a model install.
    pub fn resolve(self, local_only: bool) -> Engine {
        match (self, local_only) {
            (Engine::Cloud, true) => Engine::Os,
            (engine, _) => engine,
        }
    }

    pub fn from_key(key: &str) -> Engine {
        match key {
            "local" | "piper" => Engine::Local,
            "cloud" | "msedge" | "edge" => Engine::Cloud,
            "os" | "system" | "sapi" | "espeak" => Engine::Os,
            _ => Engine::Auto,
        }
    }
}

/// Name of the OS engine `Os`/`Auto` would actually use, for the settings panel -- distinct
/// strings because the fix for "not installed" differs (nothing to install on Windows).
pub fn os_engine_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "Windows Speech (SAPI)"
    } else if cfg!(target_os = "macos") {
        "macOS Speech (say)"
    } else {
        "eSpeak NG"
    }
}

/// Whether the OS engine is actually available: Windows SAPI and macOS `say` ship with the
/// OS; on Linux, eSpeak NG is installed by setup but an existing checkout may predate it.
pub fn os_status() -> Result<(), String> {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        return Ok(());
    }
    if which::which("espeak-ng").is_ok() || which::which("espeak").is_ok() {
        Ok(())
    } else {
        Err(
            "espeak-ng is not installed -- re-run ./setup.sh, or install your \
             distribution's espeak-ng package by hand"
                .to_string(),
        )
    }
}

/// Lists installed voices from the platform speech engine. Voice identifiers are passed
/// only as process arguments to the native synthesizer.
#[cfg(target_os = "windows")]
pub fn system_voices() -> Result<Vec<(String, String)>, String> {
    let mut cmd = crate::paths::quiet_command("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).GetInstalledVoices() | ForEach-Object { $v=$_.VoiceInfo; [Console]::WriteLine($v.Name + \"`t\" + $v.Name) }"]);
    let out = cmd
        .output()
        .map_err(|e| format!("could not list Windows voices: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let (id, label) = line.split_once('\t')?;
            let id = id.trim().to_string();
            let label = label.trim().to_string();
            (!id.is_empty()).then_some((id, label))
        })
        .collect())
}

#[cfg(target_os = "macos")]
pub fn system_voices() -> Result<Vec<(String, String)>, String> {
    let out = crate::paths::quiet_command("/usr/bin/say")
        .args(["-v", "?"])
        .output()
        .map_err(|e| format!("could not list macOS voices: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let id = fields.next()?.to_string();
            let label = fields.collect::<Vec<_>>().join(" ");
            (!id.is_empty()).then_some((id, label))
        })
        .collect())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn system_voices() -> Result<Vec<(String, String)>, String> {
    let binary = which::which("espeak-ng")
        .or_else(|_| which::which("espeak"))
        .map_err(|_| os_status().unwrap_err())?;
    let out = crate::paths::quiet_command(binary)
        .arg("--voices")
        .output()
        .map_err(|e| format!("could not list eSpeak NG voices: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields = line.split_whitespace().collect::<Vec<_>>();
            let id = *fields.get(1)?;
            let label = fields.get(3..).unwrap_or_default().join(" ");
            (!id.is_empty()).then_some((
                id.to_string(),
                if label.is_empty() {
                    id.to_string()
                } else {
                    format!("{id} — {label}")
                },
            ))
        })
        .collect())
}

/// Escapes text for the inside of a single-quoted PowerShell string.
///
/// PowerShell closes a single-quoted string on the typographic quotes as well as the plain
/// one, and a model's prose is full of those, so all of them are doubled. Doubling just the
/// ASCII quote leaves "it\u{2019}s" ending the string early and the rest run as script.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn powershell_single_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
    }
    out
}

/// Speaks through the platform speech engine: SAPI on Windows, `say` on macOS, and the
/// open-source eSpeak NG package on Linux.
#[cfg(target_os = "windows")]
fn synthesize_os(text: &str, output_path: &Path, voice: Option<&str>) -> Result<(), String> {
    // Single-quoted PowerShell string: the only character that needs escaping is the
    // quote itself, doubled. Building the whole SpeechSynthesizer pipeline in one
    // -Command string (rather than a temp .ps1 script) keeps this to one process spawn.
    let escaped_text = powershell_single_quoted(text);
    let escaped_path = powershell_single_quoted(&output_path.to_string_lossy());
    let select_voice = voice
        .filter(|v| !v.trim().is_empty())
        .map(|v| format!("$s.SelectVoice('{}'); ", powershell_single_quoted(v)))
        .unwrap_or_default();
    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         {select_voice}\
         $s.SetOutputToWaveFile('{escaped_path}'); \
         $s.Speak('{escaped_text}'); \
         $s.Dispose();"
    );
    let mut cmd = crate::paths::quiet_command("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    let output = cmd
        .output()
        .map_err(|e| format!("could not start powershell: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Windows Speech failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if !output_path.exists() {
        return Err("Windows Speech produced no audio".to_string());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn synthesize_os(text: &str, output_path: &Path, voice: Option<&str>) -> Result<(), String> {
    let mut cmd = crate::paths::quiet_command("/usr/bin/say");
    if let Some(voice) = voice.filter(|v| !v.trim().is_empty()) {
        cmd.arg("-v").arg(voice);
    }
    cmd.arg("-o").arg(output_path).args([
        "--file-format=WAVE",
        "--data-format=LEI16@22050",
        "-f",
        "-",
    ]);
    let output = speak_via_subprocess(cmd, text)?;
    if !output.status.success() {
        return Err(format!(
            "macOS Speech failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if !output_path.exists() {
        return Err("macOS Speech produced no audio".to_string());
    }
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn synthesize_os(text: &str, output_path: &Path, voice: Option<&str>) -> Result<(), String> {
    let binary = which::which("espeak-ng")
        .or_else(|_| which::which("espeak"))
        .map_err(|_| os_status().unwrap_err())?;

    let mut cmd = crate::paths::quiet_command(&binary);
    if let Some(voice) = voice.filter(|v| !v.trim().is_empty()) {
        cmd.arg("-v").arg(voice);
    }
    cmd.arg("-w").arg(output_path);
    let output = speak_via_subprocess(cmd, text)?;
    if !output.status.success() {
        return Err(format!(
            "{} failed: {}",
            binary.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if !output_path.exists() {
        return Err(format!("{} produced no audio", binary.display()));
    }
    Ok(())
}

/// Whether a binary called some variant of "piper" is the speech synthesiser rather than
/// the gaming-mouse configurator of the same name.
///
/// Asked by running `--help` and looking for the one flag Piper TTS cannot do without: it
/// is handed a `.onnx` model with `-m`/`--model`, and nothing about configuring a mouse has
/// any reason to mention that. `--version` would not do -- both programs have one, and both
/// answer it happily.
///
/// A program that cannot be run at all, or that says nothing recognisable, is treated as
/// not-Piper. That is the safe direction: the cost of a wrong "no" is the OS voice speaking
/// instead of the better one, and the cost of a wrong "yes" is silence with a tick beside
/// it, which is the failure this whole module exists to stop.
fn is_piper_tts(binary: &Path) -> bool {
    let mut cmd = crate::paths::quiet_command(binary);
    cmd.arg("--help");
    let Ok(output) = cmd.output() else {
        return false;
    };
    // Some builds print usage to stderr, some to stdout, so both are read.
    let mut help = String::from_utf8_lossy(&output.stdout).into_owned();
    help.push_str(&String::from_utf8_lossy(&output.stderr));
    let help = help.to_lowercase();
    help.contains("--model") || help.contains("onnx")
}

/// The Piper binary, if one is installed and is actually Piper.
///
/// **A found binary is cached; a miss is not.** This spawns up to three processes to
/// answer and `voice_status` re-asks it every time the wizard is opened or a setting
/// changes, so caching matters -- but the previous version cached the answer *either* way,
/// on the reasoning that it could not change while the process ran. It can, and it does, in
/// precisely the situation this whole module is for: the wizard says Piper is missing, the
/// operator follows the steps it just printed, comes back, and Aether1 goes on insisting
/// nothing is installed until the app is restarted. Nobody restarts an app to make an
/// install register; they conclude the install failed. Piper being uninstalled mid-session
/// is the case not handled here, and it costs one failed synthesis that falls through to
/// the next local engine, which is what `Engine::Auto` is for.
pub fn piper_binary() -> Option<PathBuf> {
    static FOUND: OnceLock<PathBuf> = OnceLock::new();
    if let Some(found) = FOUND.get().filter(|path| path.is_file()) {
        return Some(found.clone());
    }
    let found = PIPER_BINARIES
        .iter()
        .filter_map(|name| crate::paths::find_installed_binary(&[name]))
        .find(|path| is_piper_tts(path))?;
    // A race here just means two threads probed at once and one of them wins; both found
    // a real Piper, so either answer is correct.
    let _ = FOUND.set(found.clone());
    Some(found)
}

/// Removes Piper only when its executable is inside A1's private Python environment.
/// System and user-managed binaries are left to their package manager.
pub fn uninstall_managed_piper() -> Result<String, String> {
    let binary = piper_binary().ok_or_else(|| "Piper is not installed.".to_string())?;
    let managed_bin = crate::paths::managed_python_bin_dir()
        .ok_or_else(|| "A1's managed Python environment is unavailable.".to_string())?;
    let binary_parent = binary.parent().and_then(|p| p.canonicalize().ok());
    let managed_parent = managed_bin.canonicalize().ok();
    if binary_parent.is_none() || binary_parent != managed_parent {
        return Err(format!(
            "Piper is installed outside A1's managed environment at {}. Remove it with the package manager or installer that added it; A1 did not change it.",
            binary.display()
        ));
    }
    let python = crate::paths::managed_python()
        .ok_or_else(|| "A1's managed Python interpreter is missing.".to_string())?;
    let mut cmd = crate::paths::quiet_command(python);
    cmd.args(["-m", "pip", "uninstall", "-y", "piper-tts"]);
    let output = cmd
        .output()
        .map_err(|e| format!("could not start Piper removal: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Piper removal failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(
        "Removed the A1-managed Piper package. Any voice model files were left in place."
            .to_string(),
    )
}

/// Where a voice Aether1 fetched for itself is written.
///
/// The first entry of PIPER_VOICE_DIRS, and deliberately the same folder on every platform
/// -- installer/aether1.iss already writes the bundled voice to the Windows spelling of it.
/// One writable location that needs no permissions, so a download never has to ask for any.
pub fn voices_dir() -> PathBuf {
    crate::paths::expand_home(PIPER_VOICE_DIRS[0])
}

/// Smallest a real Piper voice can be. The smallest published voices are the `x_low`
/// models at a little over 5 MB; anything under a megabyte is a download that stopped
/// early, an HTML error page saved with the wrong name, or a git-lfs pointer file -- all of
/// which exist on disk, satisfy `exists()`, and make Piper fail at the moment of speaking
/// rather than at the moment of checking.
const MIN_VOICE_BYTES: u64 = 1_000_000;

/// Whether a `.onnx` path is a voice Piper can actually load: big enough to be a model, and
/// accompanied by the `.onnx.json` that describes it.
///
/// **The sidecar is the common failure.** A voice on Hugging Face is two separate files
/// with two separate download buttons, the `.json` is a few kilobytes next to a file of
/// tens of megabytes, and taking only the obvious one is the natural mistake. Piper will
/// not start without it. Checking here means "no voice found" is said while the wizard is
/// open and can explain it, instead of the voice looking installed and the companion going
/// quiet the first time it tries to speak.
fn usable_voice(onnx: &Path) -> bool {
    voice_problem(onnx).is_none()
}

/// The path to a voice from the download catalogue, if it is here and usable, by its
/// catalogue name. A persona's own Piper voice is named rather than pathed -- it is a
/// choice made in the identity table, long before anyone knows where this machine keeps
/// its voices -- so this is where the name becomes something Piper can be handed.
pub(crate) fn installed_catalogue_voice(name: &str) -> Option<PathBuf> {
    let path = voices_dir().join(format!("{name}.onnx"));
    usable_voice(&path).then_some(path)
}

/// Why a `.onnx` cannot be used, in words that name the fix, or None when it can be.
///
/// Separate from `usable_voice` so the wizard can say *which* of the two mistakes was made.
/// "No voice found" is the wrong sentence to show someone staring at a voice file they
/// definitely downloaded, and being told the wrong thing is worse than being told nothing:
/// they go and download it again.
pub(crate) fn voice_problem(onnx: &Path) -> Option<String> {
    let name = onnx
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| onnx.display().to_string());
    let Ok(meta) = std::fs::metadata(onnx) else {
        return Some(format!("{name} is not there"));
    };
    if meta.len() < MIN_VOICE_BYTES {
        return Some(format!(
            "{name} is only {} KB, which is too small to be a voice -- the download probably \
             stopped early. Delete it and fetch it again.",
            meta.len() / 1024
        ));
    }
    // `en_GB-alba-medium.onnx` -> `en_GB-alba-medium.onnx.json`: an appended extension, not
    // a replaced one, which is why this is string work rather than `set_extension`.
    if !PathBuf::from(format!("{}.json", onnx.display())).is_file() {
        return Some(format!(
            "{name} is missing the small {name}.json file that has to sit beside it. \
             Download it from the same page as the voice and put it in the same folder.",
        ));
    }
    None
}

/// The nearest thing to a voice on this machine, and what is wrong with it. Used only to
/// explain a failure -- `piper_voice` remains the thing that decides what gets used.
fn nearest_unusable_voice(configured: Option<&str>) -> Option<String> {
    if let Some(path) = configured.filter(|p| !p.trim().is_empty()) {
        return voice_problem(&crate::paths::expand_home(path));
    }
    PIPER_VOICE_DIRS
        .iter()
        .flat_map(|dir| {
            std::fs::read_dir(crate::paths::expand_home(dir))
                .into_iter()
                .flatten()
        })
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "onnx"))
        .find_map(|p| voice_problem(&p))
}

/// The voice model to speak with: the configured path if there is one, otherwise the first
/// usable `.onnx` found in the usual places. Returning None means Piper is installed but
/// has no voice, which is a different problem from Piper not being installed and is
/// reported as such.
///
/// A configured path is checked the same way an auto-detected one is. Pointing the setting
/// at a half-downloaded file is exactly as easy as leaving one in the voices folder, and
/// trusting the setting because someone typed it would only move the silent failure.
pub fn piper_voice(configured: Option<&str>) -> Option<PathBuf> {
    if let Some(path) = configured.filter(|p| !p.trim().is_empty()) {
        let path = crate::paths::expand_home(path);
        return usable_voice(&path).then_some(path);
    }
    for dir in PIPER_VOICE_DIRS {
        let dir = crate::paths::expand_home(dir);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut voices: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "onnx"))
            .filter(|p| usable_voice(p))
            .collect();
        voices.sort();
        if let Some(first) = voices.into_iter().next() {
            return Some(first);
        }
    }
    None
}

/// What the local engine can currently do, for the settings panel and for `Auto` to decide
/// with. Distinguishes "no binary" from "no voice" because the fix differs.
pub fn local_status(configured_voice: Option<&str>) -> Result<(PathBuf, PathBuf), String> {
    let binary = piper_binary().ok_or_else(|| {
        format!(
            "no local speech engine found (looked for {})",
            PIPER_BINARIES.join(", ")
        )
    })?;
    let voice = piper_voice(configured_voice).ok_or_else(|| {
        match nearest_unusable_voice(configured_voice) {
            // A voice is there and cannot be used: say what is wrong with that one, not that
            // there is nothing, which is the sentence that sends people to download it twice.
            Some(problem) => format!("{} is installed, but {problem}", binary.display()),
            None => format!(
                "{} is installed but no .onnx voice was found (looked in {})",
                binary.display(),
                PIPER_VOICE_DIRS.join(", ")
            ),
        }
    })?;
    Ok((binary, voice))
}

/// Spawns `cmd` with piped stdin/stderr, sends it `text` on stdin, and returns its output.
/// Shared by Piper and the non-Windows system engine -- both are "pipe text in, wav out"
/// processes with the same pitfall: writing the *entire* stdin before touching stdout/
/// stderr deadlocks if the child writes enough to its (piped, and so pipe-buffer-limited)
/// stderr while this process is still blocked in that stdin write -- neither side can make
/// progress. A long chat reply is exactly the kind of input that pushes a chatty process
/// (or just its own echoed text) over that buffer. Writing stdin from a second thread lets
/// `wait_with_output()` drain stdout/stderr concurrently with the write, the way it already
/// does with the child's exit, instead of only starting to drain after stdin is done.
fn speak_via_subprocess(mut cmd: Command, text: &str) -> Result<std::process::Output, String> {
    let program = cmd.get_program().to_string_lossy().to_string();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start {program}: {e}"))?;

    let mut stdin = child.stdin.take().ok_or("no stdin on the speech process")?;
    let text = text.to_string();
    let writer = std::thread::spawn(move || stdin.write_all(text.as_bytes()));

    let output = child
        .wait_with_output()
        .map_err(|e| format!("could not wait for {program}: {e}"))?;
    // A write failure here (e.g. a broken pipe because the process exited immediately) is
    // already reflected in output.status/stderr -- that's the diagnostic worth keeping.
    let _ = writer.join();
    Ok(output)
}

/// Runs the optional Piper engine over `text`, writing a WAV.
fn synthesize_local(
    binary: &Path,
    voice: &Path,
    text: &str,
    output_path: &Path,
) -> Result<(), String> {
    let mut cmd = crate::paths::quiet_command(binary);
    cmd.arg("--model")
        .arg(voice)
        .arg("--output_file")
        .arg(output_path);
    let output = speak_via_subprocess(cmd, text)?;
    if !output.status.success() {
        return Err(format!(
            "{} failed: {}",
            binary.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if !output_path.exists() {
        return Err(format!("{} produced no audio", binary.display()));
    }
    Ok(())
}

/// rustls needs exactly one process-wide `CryptoProvider` installed before any TLS
/// connection can be built. With both the `ring` and `aws-lc-rs` backends pulled in
/// transitively (ureq wants one, msedge-tts's platform-verifier wants the other), rustls
/// can no longer pick one automatically from crate features and instead panics --
/// `install_default()` makes the choice explicit. `LazyLock` runs this exactly once no
/// matter how many times `synthesize_cloud` is called; the install itself can still race
/// with some other part of the process installing a provider first, so the result is
/// discarded rather than unwrapped -- either way, by the time this returns, a provider is
/// installed.
static CRYPTO_PROVIDER: LazyLock<()> = LazyLock::new(|| {
    let _ = rustls::crypto::ring::default_provider().install_default();
});

/// What a failure to reach the speech endpoint says, as opposed to a failure of the
/// synthesis itself. The live test below matches on it to tell "this machine cannot get
/// there" from "the service is there and got it wrong", so it is a constant rather than a
/// string written out twice.
const TTS_CONNECT_FAILED: &str = "could not connect to TTS service";

fn synthesize_cloud(voice_name: &str, text: &str, output_path: &Path) -> Result<(), String> {
    LazyLock::force(&CRYPTO_PROVIDER);
    let config = SpeechConfig {
        voice_name: voice_name.to_string(),
        audio_format: "audio-24khz-48kbitrate-mono-mp3".to_string(),
        pitch: DEFAULT_PITCH,
        rate: DEFAULT_RATE,
        volume: 0,
    };

    let mut client = connect().map_err(|e| format!("{TTS_CONNECT_FAILED}: {e}"))?;
    let audio = client
        .synthesize(text, &config)
        .map_err(|e| format!("speech synthesis failed: {e}"))?;

    std::fs::write(output_path, &audio.audio_bytes)
        .map_err(|e| format!("could not write {}: {e}", output_path.display()))
}

/// Synthesizes `text` to an audio file under `cache_dir`, returning its path. Reuses a
/// cached file for identical input instead of re-synthesizing. Blocking -- it either runs
/// a process or opens a WebSocket; always call it off the UI thread.
///
/// `engine` chooses; `voice` is the cloud voice name, `local_voice` the path to an ONNX
/// model. The two engines produce different audio for the same text, so the engine is part
/// How much silence goes in front of every synthesized clip, and behind it.
///
/// Two reasons, one asked for and one defensive.
///
/// **Asked for.** Trident, 2026-12-01: *"it needs to breathe and assess the next sentence
/// or 'think before it speaks'"*. The queue already leaves 140 ms between sentences
/// (`SENTENCE_GAP_MS` in voice.js); the complaint is that a paragraph still runs together.
/// Silence carried by the clip itself widens that seam wherever the clip is played, which
/// a gap in one player's drain loop does not.
///
/// **Defensive.** `ended` is known to fire before the last sample has been heard -- the
/// note on `finish` in voice.js is about exactly that -- so the tail pad is the margin the
/// end of a sentence did not have. The head pad is the same argument for a media pipeline
/// that drops a buffer while it starts up: what it drops is then silence.
///
/// **What is not claimed.** Driving a six-sentence reply in the Tauri window in a
/// container showed about a second missing from every clip, but the same measurement with
/// this padding in place recovered almost none of it, and the container has no real sound
/// card. So the padding is not known to fix that, and that loss is not known to happen on
/// real hardware. The six clips played whole in Chromium.
const LEAD_IN_MS: u32 = 350;
const LEAD_OUT_MS: u32 = 200;

/// Puts silence at both ends of a RIFF/WAVE file, in place.
///
/// Returns `Ok(())` for anything it does not understand rather than failing: a clip that
/// could not be padded is a clip that plays exactly as it did before this existed, and
/// losing the sentence entirely would be a far worse trade than losing its first word.
fn pad_wav(path: &Path, head_ms: u32, tail_ms: u32) -> Result<(), String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Ok(());
    }

    // Walk the chunks rather than assuming the canonical 44-byte header: espeak-ng, Piper
    // and `say` do not all write the same ones, and a LIST chunk before `data` would make
    // a fixed offset silently corrupt the file.
    let mut byte_rate: Option<u32> = None;
    let mut block_align: Option<u16> = None;
    let mut data: Option<(usize, usize)> = None;
    let mut at = 12usize;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
            as usize;
        let body = at + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            byte_rate = Some(u32::from_le_bytes([
                bytes[body + 8],
                bytes[body + 9],
                bytes[body + 10],
                bytes[body + 11],
            ]));
            block_align = Some(u16::from_le_bytes([bytes[body + 12], bytes[body + 13]]));
        } else if id == b"data" {
            let end = (body + size).min(bytes.len());
            data = Some((body, end));
            break;
        }
        at = body + size + (size & 1);
    }

    let (Some(byte_rate), Some((start, end))) = (byte_rate, data) else {
        return Ok(());
    };
    if byte_rate == 0 {
        return Ok(());
    }

    // Rounded down to whole frames. espeak-ng writes 22_050 Hz 16-bit mono, so its byte
    // rate is 44_100 and 350 ms of it is 15_435 bytes -- an odd number. Inserting that
    // many bytes would shift every sample that follows by one byte, and a 16-bit stream
    // read half a sample out is not quiet speech, it is loud noise. macOS `say` is asked
    // for `LEI16@22050` explicitly, so it lands on the same arithmetic.
    let frame = block_align.filter(|a| *a > 0).unwrap_or(1) as usize;
    let whole = |ms: u32| -> usize {
        let bytes = (byte_rate as u64 * ms as u64 / 1000) as usize;
        bytes - (bytes % frame)
    };
    let head = whole(head_ms);
    let tail = whole(tail_ms);
    // 8-bit PCM is unsigned, so its silence is 128 rather than 0. Every engine here writes
    // 16-bit, but a wrong guess would be a clip that starts with a click.
    let bits = bytes.get(34).copied().unwrap_or(16);
    let quiet = if bits == 8 { 0x80u8 } else { 0x00u8 };

    let mut out = Vec::with_capacity(bytes.len() + head + tail);
    out.extend_from_slice(&bytes[..start]);
    out.extend(std::iter::repeat_n(quiet, head));
    out.extend_from_slice(&bytes[start..end]);
    out.extend(std::iter::repeat_n(quiet, tail));
    out.extend_from_slice(&bytes[end..]);

    // The two sizes that now disagree with the file: the data chunk's, and RIFF's own.
    let data_size = (end - start + head + tail) as u32;
    out[start - 4..start].copy_from_slice(&data_size.to_le_bytes());
    let riff_size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff_size.to_le_bytes());

    std::fs::write(path, &out).map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// of the cache key -- otherwise switching engines would keep replaying the old voice.
pub fn generate_speech_reporting(
    cache_dir: &Path,
    text: &str,
    engine: Engine,
    voice: Option<&str>,
    local_voice: Option<&str>,
    system_voice: Option<&str>,
    speller: &crate::speech_words::Speller,
) -> Result<Speech, Vec<Attempt>> {
    // Markdown out first, then the operator's respellings: they are written against the
    // words they hear, not against the punctuation the answer arrived wrapped in. The result
    // is what goes into the cache key below, so editing the list is enough to make the next
    // clip a new one -- nothing has to know to throw the old one away.
    let clean_text = speller.apply(&sanitize_text(text));
    if clean_text.trim().is_empty() {
        return Err(vec![Attempt {
            engine: "nothing to say",
            ok: false,
            detail: "there was no speakable text left after the formatting was stripped out"
                .to_string(),
        }]);
    }
    if let Err(e) = std::fs::create_dir_all(cache_dir) {
        return Err(vec![Attempt {
            engine: "the audio folder",
            ok: false,
            detail: format!("could not create {}: {e}", cache_dir.display()),
        }]);
    }

    let voice_name = voice.filter(|v| !v.is_empty()).unwrap_or(DEFAULT_VOICE);

    let try_local = || -> Result<PathBuf, String> {
        let (binary, voice_model) = local_status(local_voice)?;
        let key = cache_key(
            &clean_text,
            &format!("piper:{}", voice_model.display()),
            0,
            0,
        );
        let output_path = cache_dir.join(format!("{key}.wav"));
        if matches!(std::fs::metadata(&output_path), Ok(m) if m.len() > 0) {
            return Ok(output_path);
        }
        synthesize_local(&binary, &voice_model, &clean_text, &output_path)?;
        pad_wav(&output_path, LEAD_IN_MS, LEAD_OUT_MS)?;
        Ok(output_path)
    };

    let try_cloud = || -> Result<PathBuf, String> {
        let key = cache_key(&clean_text, voice_name, DEFAULT_RATE, DEFAULT_PITCH);
        let output_path = cache_dir.join(format!("{key}.mp3"));
        if matches!(std::fs::metadata(&output_path), Ok(m) if m.len() > 0) {
            return Ok(output_path);
        }
        synthesize_cloud(voice_name, &clean_text, &output_path)?;
        Ok(output_path)
    };

    let try_os = || -> Result<PathBuf, String> {
        os_status()?;
        let key = cache_key(
            &clean_text,
            &format!("os-native:{}", system_voice.unwrap_or("default")),
            0,
            0,
        );
        let output_path = cache_dir.join(format!("{key}.wav"));
        if matches!(std::fs::metadata(&output_path), Ok(m) if m.len() > 0) {
            return Ok(output_path);
        }
        synthesize_os(&clean_text, &output_path, system_voice)?;
        pad_wav(&output_path, LEAD_IN_MS, LEAD_OUT_MS)?;
        Ok(output_path)
    };

    // Every attempt is recorded, successful or not, because "it did not speak" is the one
    // report nobody can act on. What the operator needs to see is which engines were tried
    // and what each one said -- "Windows Speech: spoke" is a diagnosis; silence is not.
    let mut attempts: Vec<Attempt> = Vec::new();
    let mut run =
        |name: &'static str, f: &dyn Fn() -> Result<PathBuf, String>| -> Option<PathBuf> {
            match f() {
                Ok(path) => {
                    attempts.push(Attempt {
                        engine: name,
                        ok: true,
                        detail: "spoke".to_string(),
                    });
                    Some(path)
                }
                Err(why) => {
                    attempts.push(Attempt {
                        engine: name,
                        ok: false,
                        detail: why,
                    });
                    None
                }
            }
        };

    let spoken = match engine {
        Engine::Local => run(LOCAL_NAME, &try_local).or_else(|| run(os_engine_name(), &try_os)),
        Engine::Cloud => run(CLOUD_NAME, &try_cloud),
        Engine::Os => run(os_engine_name(), &try_os),
        // System speech is the default and cloud synthesis is never an implicit fallback.
        Engine::Auto => run(os_engine_name(), &try_os).or_else(|| run(LOCAL_NAME, &try_local)),
    };

    match spoken {
        Some(path) => {
            let engine = attempts
                .last()
                .map(|a| a.engine)
                .unwrap_or_else(os_engine_name);
            Ok(Speech {
                path,
                engine,
                attempts,
            })
        }
        None => Err(attempts),
    }
}

/// What one engine was asked to do and what came back. `detail` is the engine's own words
/// on failure, so it is the thing worth putting in front of somebody whose companion will
/// not talk.
#[derive(Debug, Clone, Serialize)]
pub struct Attempt {
    pub engine: &'static str,
    pub ok: bool,
    pub detail: String,
}

/// A successful synthesis, and the record of how it got there.
#[derive(Debug, Clone)]
pub struct Speech {
    pub path: PathBuf,
    /// The engine that actually produced the audio, in words a person recognises.
    pub engine: &'static str,
    pub attempts: Vec<Attempt>,
}

/// The everyday entry point: the audio, or the last engine's complaint.
///
/// Callers that want to *show* somebody why nothing was said want
/// `generate_speech_reporting` instead -- this one flattens the whole chain down to one
/// string, which is the right shape for a caller that is going to play the audio and the
/// wrong shape for one that is going to explain the silence.
pub fn generate_speech_with(
    cache_dir: &Path,
    text: &str,
    engine: Engine,
    voice: Option<&str>,
    local_voice: Option<&str>,
    system_voice: Option<&str>,
    speller: &crate::speech_words::Speller,
) -> Result<PathBuf, String> {
    generate_speech_reporting(
        cache_dir,
        text,
        engine,
        voice,
        local_voice,
        system_voice,
        speller,
    )
    .map(|speech| speech.path)
    .map_err(|attempts| {
        attempts
            .iter()
            .map(|a| format!("{}: {}", a.engine, a.detail))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

#[cfg(test)]
mod tests {

    /// A 16-bit mono WAV, built by hand so the test owns every byte it then checks.
    fn one_second_of_wav(rate: u32) -> Vec<u8> {
        let byte_rate = rate * 2;
        let data = vec![0x11u8; byte_rate as usize];
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36u32 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes()); // block align
        out.extend_from_slice(&16u16.to_le_bytes()); // bits
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    }

    /// The padding is silence at both ends and the sample data in between, with both
    /// length fields telling the truth afterwards -- a wrong RIFF size is a clip some
    /// players refuse and others play as noise.
    #[test]
    fn padding_adds_silence_at_both_ends_and_fixes_the_sizes() {
        let dir = std::env::temp_dir().join(format!("aether1_pad_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clip.wav");
        let before = one_second_of_wav(16_000);
        std::fs::write(&path, &before).unwrap();

        pad_wav(&path, 350, 200).unwrap();
        let after = std::fs::read(&path).unwrap();

        // 0.55 s at 32_000 bytes a second.
        let added = 32_000 * 550 / 1000;
        assert_eq!(
            after.len(),
            before.len() + added,
            "padded by the wrong amount"
        );

        let riff = u32::from_le_bytes(after[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff, after.len() - 8, "RIFF size must match the file");

        let data_at = after.len() - (32_000 + added);
        let data_size = u32::from_le_bytes(after[data_at - 4..data_at].try_into().unwrap());
        assert_eq!(data_size as usize, 32_000 + added, "data size must match");

        let head = 32_000 * 350 / 1000;
        assert!(
            after[data_at..data_at + head].iter().all(|b| *b == 0),
            "head is silent"
        );
        assert!(after[data_at + head] == 0x11, "the samples survive");
        assert!(after[after.len() - 1] == 0, "tail is silent");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// The rate every engine here actually writes, and the one where the arithmetic bites:
    /// 350 ms of 22_050 Hz 16-bit mono is 15_435 bytes, an odd number, and inserting that
    /// many would shift every sample a byte along and turn the sentence into noise. The
    /// 16_000 Hz fixture above cannot catch this -- its padding is even either way.
    #[test]
    fn padding_lands_on_whole_frames_at_the_rate_the_engines_use() {
        let dir = std::env::temp_dir().join(format!("aether1_pad_22k_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clip.wav");
        let before = one_second_of_wav(22_050);
        std::fs::write(&path, &before).unwrap();

        pad_wav(&path, 350, 200).unwrap();
        let after = std::fs::read(&path).unwrap();

        let added = after.len() - before.len();
        assert_eq!(
            added % 2,
            0,
            "padding must be a whole number of 16-bit frames"
        );
        // 15_435 and 8_820 rounded down to even: 15_434 + 8_820.
        assert_eq!(added, 15_434 + 8_820, "rounded down, not up or off");

        let data_at = after.len() - (44_100 + added);
        let head = 15_434;
        assert_eq!(
            &after[data_at + head..data_at + head + 4],
            &[0x11, 0x11, 0x11, 0x11],
            "the samples must still start on a frame boundary"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// Anything that is not a WAV this understands is left exactly as it was: a clip that
    /// could not be padded must still be a clip that plays.
    #[test]
    fn padding_leaves_what_it_does_not_understand_alone() {
        let dir = std::env::temp_dir().join(format!("aether1_pad_skip_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clip.mp3");
        let before =
            b"ID3\x03not a riff file at all, but long enough to get past the length check".to_vec();
        std::fs::write(&path, &before).unwrap();

        pad_wav(&path, 350, 200).unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), before, "left untouched");
        std::fs::remove_dir_all(&dir).ok();
    }
    use super::*;

    /// Every character PowerShell treats as a closing single quote is doubled, so none of
    /// them can end the string the text is placed in.
    #[test]
    fn powershell_quoting_doubles_every_quote_powershell_honours() {
        assert_eq!(powershell_single_quoted("it's"), "it''s");
        assert_eq!(
            powershell_single_quoted("it\u{2019}s \u{2018}fine\u{2019}"),
            "it\u{2019}\u{2019}s \u{2018}\u{2018}fine\u{2019}\u{2019}"
        );
        assert_eq!(
            powershell_single_quoted("\u{201A}a\u{201B}"),
            "\u{201A}\u{201A}a\u{201B}\u{201B}"
        );
        assert_eq!(powershell_single_quoted("plain"), "plain");
    }

    /// No pronunciation list: these tests are about the engines, and a respelling would be
    /// one more thing between the text and what came back.
    fn plain() -> crate::speech_words::Speller {
        crate::speech_words::Speller::none()
    }

    /// The list is printed verbatim when nothing is found, so every entry has to be a
    /// place this platform could actually put the file. A Unix absolute path on Windows
    /// sends the operator hunting through a folder tree that cannot exist, which is a
    /// worse outcome than saying nothing at all.
    #[test]
    fn every_named_folder_is_one_this_platform_can_have() {
        for dir in PIPER_VOICE_DIRS {
            let plausible = dir.starts_with('~') || !cfg!(windows);
            assert!(plausible, "{dir} cannot exist on Windows");
        }
    }

    #[test]
    fn citations_are_not_read_out() {
        assert_eq!(
            sanitize_text("The load is low [1]. Both agree [2, 3]."),
            "The load is low. Both agree."
        );
    }

    #[test]
    fn an_index_is_read_out_and_only_the_citation_goes() {
        assert_eq!(
            sanitize_text("Use `items[1]` and grid[2][3], as the docs say [4][5]."),
            "Use items[1] and grid[2][3], as the docs say."
        );
    }

    #[test]
    fn sanitize_strips_markdown() {
        let dirty = "**Status**: `nominal`\n```rust\nfn x() {}\n```\nSee [docs](http://example.com) for more # info";
        let clean = sanitize_text(dirty);
        assert!(!clean.contains('`'));
        assert!(!clean.contains('*'));
        assert!(!clean.contains('#'));
        assert!(clean.contains("nominal"));
        assert!(clean.contains("code block omitted"));
        assert!(clean.contains("docs"));
        assert!(!clean.contains("example.com"));
    }

    #[test]
    fn engine_keys_map_to_engines_and_unknown_keys_default_to_auto() {
        assert_eq!(Engine::from_key("local"), Engine::Local);
        assert_eq!(Engine::from_key("piper"), Engine::Local);
        assert_eq!(Engine::from_key("cloud"), Engine::Cloud);
        assert_eq!(Engine::from_key("os"), Engine::Os);
        assert_eq!(Engine::from_key("system"), Engine::Os);
        assert_eq!(Engine::from_key("sapi"), Engine::Os);
        assert_eq!(Engine::from_key("espeak"), Engine::Os);
        assert_eq!(Engine::from_key(""), Engine::Auto);
        assert_eq!(Engine::from_key("something else"), Engine::Auto);
    }

    #[test]
    fn os_engine_is_native_on_windows_and_macos_and_checks_espeak_on_linux() {
        if cfg!(any(target_os = "windows", target_os = "macos")) {
            // SAPI and `say` ship with their respective operating systems.
            assert!(os_status().is_ok());
            return;
        }
        if which::which("espeak-ng").is_err() && which::which("espeak").is_err() {
            let err = os_status().unwrap_err();
            assert!(err.contains("espeak-ng"), "{err}");
        }
    }

    #[test]
    fn auto_uses_the_os_engine_when_nothing_else_is_available() {
        // Can't control whether Piper/eSpeak NG are installed on the machine running this
        // test -- but Auto must be usable whenever the system engine is available,
        // which on this OS it either always can (Windows) or can be asserted about
        // directly via os_status() (see the test above).
        if cfg!(target_os = "windows") || os_status().is_ok() {
            let dir = std::env::temp_dir().join(format!("aether1_tts_auto_{}", std::process::id()));
            let result =
                generate_speech_with(&dir, "hello", Engine::Auto, None, None, None, &plain());
            assert!(result.is_ok(), "{result:?}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn asking_for_local_when_none_is_installed_says_what_is_missing() {
        // Auto falls back only to local speech; Local also never tries the cloud, because a
        // silent fallback is exactly how "it works offline" stops being true without
        // anyone noticing.
        let dir = std::env::temp_dir().join(format!("aether1_tts_local_{}", std::process::id()));
        /* Both halves, because `Engine::Local` falls back to the system engine (see the
        match in generate_speech_with) and so produces audio on any machine that has
        one. Guarding on piper alone made this a test that passed only on a container
        with no speech at all: installing eSpeak NG -- which most Linux desktops have,
        and which the voice wizard tells the operator to install -- failed it, and the
        failure named local speech rather than the guard. `os_status()` is the same
        question the Auto test above asks. */
        if piper_binary().is_none() && os_status().is_err() {
            let err =
                generate_speech_with(&dir, "hello", Engine::Local, None, None, None, &plain())
                    .unwrap_err();
            assert!(err.contains("no local speech engine"), "{err}");
        }
    }

    #[test]
    fn local_only_mode_overrules_every_engine_choice() {
        // Auto only tries on-device engines; Cloud is replaced by the system voice.
        assert_eq!(Engine::Auto.resolve(true), Engine::Auto);
        assert_eq!(Engine::Local.resolve(true), Engine::Local);
        assert_eq!(Engine::Cloud.resolve(true), Engine::Os);
    }

    #[test]
    fn with_the_mode_off_the_engine_choice_stands() {
        for chosen in [Engine::Auto, Engine::Local, Engine::Cloud] {
            assert_eq!(chosen.resolve(false), chosen, "{chosen:?}");
        }
    }

    #[test]
    fn a_configured_voice_that_does_not_exist_is_not_used() {
        assert!(piper_voice(Some("/nonexistent/voice.onnx")).is_none());
    }

    /// Builds a voice directory: `onnx_bytes` of model, and the sidecar only if asked for.
    fn voice_fixture(name: &str, onnx_bytes: usize, with_sidecar: bool) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aether1_voice_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let onnx = dir.join("en_GB-alba-medium.onnx");
        std::fs::write(&onnx, vec![0u8; onnx_bytes]).unwrap();
        if with_sidecar {
            std::fs::write(dir.join("en_GB-alba-medium.onnx.json"), b"{}").unwrap();
        }
        onnx
    }

    /// The failure this exists to stop: two download buttons on the voice page, and only
    /// the obvious one pressed. Piper cannot load the model without the .json beside it, so
    /// a voice that looks present and is missing its sidecar has to read as "no voice"
    /// while the wizard is still open to say so.
    #[test]
    fn a_voice_without_its_json_sidecar_is_not_a_voice() {
        let onnx = voice_fixture("nosidecar", 2_000_000, false);
        assert!(piper_voice(Some(&onnx.display().to_string())).is_none());
        let _ = std::fs::remove_dir_all(onnx.parent().unwrap());
    }

    /// A download that stopped early leaves a real file of the wrong size. So does an error
    /// page saved under the model's name, and so does a git-lfs pointer.
    #[test]
    fn a_half_downloaded_voice_is_not_a_voice() {
        let onnx = voice_fixture("partial", 4_096, true);
        assert!(piper_voice(Some(&onnx.display().to_string())).is_none());
        let _ = std::fs::remove_dir_all(onnx.parent().unwrap());
    }

    #[test]
    fn a_voice_with_both_files_is_used() {
        let onnx = voice_fixture("complete", 2_000_000, true);
        assert_eq!(
            piper_voice(Some(&onnx.display().to_string())),
            Some(onnx.clone())
        );
        let _ = std::fs::remove_dir_all(onnx.parent().unwrap());
    }

    /// The gaming-mouse `piper` does not answer `--help` with anything about models, and
    /// neither does any other program that happens to be on the PATH under that name. A
    /// stand-in is used here because the real mouse app is not installed on a build
    /// machine; what is being tested is that the question is asked of the binary at all
    /// rather than assumed from its name.
    #[test]
    fn a_program_that_knows_nothing_about_models_is_not_piper() {
        let not_piper = which::which("true").or_else(|_| which::which("cmd"));
        if let Ok(path) = not_piper {
            assert!(!is_piper_tts(&path), "{} passed as Piper", path.display());
        }
    }

    /// The point of the whole check: someone looking at a voice file they definitely
    /// downloaded must not be told there is no voice. They would download it again.
    #[test]
    fn the_sidecar_failure_names_the_sidecar() {
        let onnx = voice_fixture("message", 2_000_000, false);
        let problem = voice_problem(&onnx).unwrap();
        assert!(problem.contains(".onnx.json"), "{problem}");
        let _ = std::fs::remove_dir_all(onnx.parent().unwrap());
    }

    #[test]
    fn the_truncated_failure_says_it_is_too_small() {
        let onnx = voice_fixture("message_small", 4_096, true);
        let problem = voice_problem(&onnx).unwrap();
        assert!(problem.contains("too small"), "{problem}");
        let _ = std::fs::remove_dir_all(onnx.parent().unwrap());
    }

    #[test]
    fn a_binary_that_cannot_be_run_is_not_piper() {
        assert!(!is_piper_tts(Path::new("/nonexistent/piper")));
    }

    /// Ordering matters on a machine that has both: the unambiguous names come first so the
    /// mouse app is never even asked unless nothing else answered.
    #[test]
    fn the_unambiguous_names_are_tried_before_the_ambiguous_one() {
        assert_eq!(
            PIPER_BINARIES.last(),
            Some(&"piper"),
            "bare piper must be the last resort"
        );
    }

    #[test]
    fn cache_key_is_deterministic_and_input_sensitive() {
        let a = cache_key("hello", "en-US-AriaNeural", 5, 2);
        let b = cache_key("hello", "en-US-AriaNeural", 5, 2);
        let c = cache_key("hello", "en-US-GuyNeural", 5, 2);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    /// Real end-to-end test against Microsoft's live TTS endpoint -- not a mock. Skips
    /// itself if there's no network path to it, rather than failing the suite on offline
    /// dev machines/CI.
    ///
    /// "No network path" has to be judged from the socket this test actually uses. Asking
    /// `get_voices_list` first is not enough: that is an HTTPS request to the voices
    /// catalogue, while synthesis is a WebSocket to the speech endpoint, and the two can
    /// disagree -- from October 2026 the catalogue answers CI runners and the speech
    /// endpoint refuses them with a 403, which failed the suite on every pull request.
    /// So the attempt itself is the reachability check, and a refusal to connect is a
    /// skip. `synthesize_cloud` separates the two phases for exactly this: `connect()`
    /// reports "could not connect to TTS service", `synthesize()` reports "speech
    /// synthesis failed". A real synthesis defect still fails here, as does an empty
    /// file; what this gives up is catching a regression inside `connect()` itself, which
    /// is the trade the skip was always making.
    #[test]
    fn generate_speech_against_live_service_if_reachable() {
        // Normally installed once by main() before any thread touches TLS; the test
        // harness never calls main(), so this test needs to do it itself. Ignore the
        // error rather than unwrap -- if another test in this binary raced us to install
        // it first, that's still a successfully-installed provider, not a failure.
        let _ = rustls::crypto::ring::default_provider().install_default();

        let dir = std::env::temp_dir().join(format!("aether1_tts_test_{}", std::process::id()));
        let result = generate_speech_with(
            &dir,
            "Testing one two three.",
            Engine::Cloud,
            None,
            None,
            None,
            &plain(),
        );

        match result {
            Ok(path) => {
                let metadata = std::fs::metadata(&path).expect("output file should exist");
                assert!(metadata.len() > 0, "synthesized mp3 should not be empty");
                let _ = std::fs::remove_dir_all(&dir);
            }
            Err(e) if e.contains(TTS_CONNECT_FAILED) => {
                let _ = std::fs::remove_dir_all(&dir);
                eprintln!(
                    "skipping generate_speech_against_live_service_if_reachable: \
                     no network path to the speech endpoint ({e})"
                );
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                panic!("synthesis against the live service should succeed: {e}");
            }
        }
    }
}

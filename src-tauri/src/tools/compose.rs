//! `compose_song` — Aurora writes a piece of music, and the machine checks it before anyone
//! hears it.
//!
//! The soundtrack gave each mode a voice. This gives Aurora one: a song is a few hundred
//! bytes of text in a small language, so writing one is something a model can actually do,
//! and -- the part that matters -- something that can be *checked without a person*. The
//! compiler answers with the line and column of a mistake (`Line 3: sound(...).revreb is not
//! a function`), the score it produces is validated, and a song that would need a recording
//! off the internet is refused with the list of synth presets to use instead. So a failed
//! attempt comes back as a sentence she can act on rather than as silence.
//!
//! **Why this runs in the sandbox, which is the whole argument for building it here.**
//! Walzer's own `evaluate` runs a song with `new Function`; their comment says "which is no
//! sandbox", and their browser editor answers that with an opaque-origin iframe. Their
//! command line -- the path an agent actually uses -- answers it with nothing, and their
//! docs concede it: *"`evaluate()` in Node.js is not a sandbox, so run only trusted code
//! there."* A song Aurora wrote is not trusted code. It is compiled here by `node` inside
//! bubblewrap, with no network and no part of the disk but one folder, which is a thing a
//! client of an endpoint cannot do and this Platform already could.
//!
//! It never runs in the window. The page is where the consent model lives: a script there
//! reaches every `#[tauri::command]` there is, which is why the content security policy has
//! no `unsafe-eval` and must not gain one.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{Outcome, Tool, ToolContext};

fn string_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing required string argument {key:?}"))
}
use crate::paths;

/// Where Aurora's songs are kept, under the app's own data directory.
///
/// Beside `skills/` rather than in the vault: a song is a thing to play, the vault is a
/// thing to read, and a 25 KB score in the middle of the memory palace is a note nothing
/// can usefully recall. The source is written next to the score so the operator can open
/// it, change a line and ask her to compile it again.
pub const DIR_NAME: &str = "songs";

/// Longest song accepted, in bytes. Walzer's own limit is 100,000 characters; this is far
/// under it because a song is a few hundred bytes and something arriving at ten thousand is
/// a model that has misunderstood the form rather than an ambitious composer.
const MAX_SOURCE: usize = 8 * 1024;

/// How long the compiler gets. It is reading a few hundred bytes and writing a list of
/// notes; anything past this is a loop in the song's own JavaScript, which the box contains
/// but does not stop.
const TIMEOUT_SECONDS: u64 = 20;

pub fn root() -> Option<PathBuf> {
    paths::app_data_dir().map(|dir| dir.join(DIR_NAME))
}

/// The compiler and the engine it needs, beside the frontend that also plays them.
fn compiler() -> PathBuf {
    crate::project_root()
        .join("frontend")
        .join("vendor")
        .join("walzer")
        .join("compile.mjs")
}

/// A name that is safe as a filename and readable as a title: lowercase letters, digits and
/// single hyphens. Checked rather than sanitised, because quietly renaming someone's song is
/// worse than saying no to the name.
fn clean_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim().to_lowercase();
    if trimmed.is_empty() || trimmed.len() > 48 {
        return Err("a song's name is between 1 and 48 characters".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(format!(
            "\"{name}\" cannot be a song's name: use lowercase letters, digits and hyphens"
        ));
    }
    if trimmed.starts_with('-') || trimmed.ends_with('-') {
        return Err("a song's name cannot start or end with a hyphen".to_string());
    }
    Ok(trimmed)
}

/// What the compiler said, as it said it.
#[derive(Debug)]
struct Report {
    ok: bool,
    error: Option<String>,
    stage: Option<String>,
    summary: Value,
}

fn compile(
    source: &Path,
    score: &Path,
    cwd: &Path,
    db: &crate::llm::MemoryDb,
) -> Result<Report, String> {
    let script = compiler();
    if !script.exists() {
        return Err(format!(
            "the song compiler is missing ({}). This build has no soundtrack engine in it.",
            script.display()
        ));
    }

    let sandbox = crate::code_sandbox::detect();
    if !sandbox.confines() && !crate::code_sandbox::unconfined_allowed(db) {
        return Err(format!(
            "the song was not compiled: {}. A song is code, and Walzer's own compiler runs \
             it with `new Function`, so it is only ever run inside the sandbox. Install \
             bubblewrap, or switch on \"run commands unconfined\" in Settings if you accept \
             what that means.",
            sandbox.description()
        ));
    }

    // The engine's folder, read-only, and the one folder this call writes. Nothing else:
    // `system_only` leaves no part of the operator's disk in the box, which is the fix #329
    // needed after a stub connector was handed a file out of `/home`.
    let mut access = crate::code_sandbox::Access::system_only(true);
    access.extra = vec![crate::code_policy::Mount {
        path: script
            .parent()
            .ok_or("the compiler has no folder")?
            .to_path_buf(),
        write: false,
    }];

    let mut child = crate::code_sandbox::command(
        &sandbox,
        "node",
        &[
            script.to_string_lossy().to_string(),
            source.to_string_lossy().to_string(),
            score.to_string_lossy().to_string(),
        ],
        cwd,
        cwd,
        // Nothing. A song is notes; it has no business anywhere.
        &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::None),
        &access,
    )
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "Node.js is not on this machine, and the song compiler needs it. It is the same \
             Node that installs Graft; install it and ask again."
                .to_string()
        } else {
            format!("the song compiler could not be started: {e}")
        }
    })?;

    /* The box contains a song that never finishes; it does not stop one. The model writes
    this JavaScript, so `while (true) {}` in a song is not a hypothetical, and without this
    the conversation waits on it for ever. */
    let started = Instant::now();
    let timeout = Duration::from_secs(TIMEOUT_SECONDS);
    let overran = loop {
        match child.try_wait() {
            Ok(Some(_)) => break false,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("the song compiler could not be waited for: {e}")),
        }
    };
    let output = child
        .wait_with_output()
        .map_err(|e| format!("the song compiler produced no readable output: {e}"))?;
    if overran {
        return Err(format!(
            "the song did not finish compiling in {TIMEOUT_SECONDS} seconds and was              stopped. A song is a list of notes: a loop in its code that never ends will              do this."
        ));
    }

    let said = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(said.trim()).map_err(|_| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        format!(
            "the song compiler said nothing a reply could be made of. {}",
            super::truncate(stderr.trim(), 400)
        )
    })?;

    Ok(Report {
        ok: parsed.get("ok").and_then(Value::as_bool).unwrap_or(false),
        error: parsed
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_string),
        stage: parsed
            .get("stage")
            .and_then(Value::as_str)
            .map(str::to_string),
        summary: parsed,
    })
}

pub struct ComposeSong;

impl Tool for ComposeSong {
    fn name(&self) -> &'static str {
        "compose_song"
    }

    fn description(&self) -> &'static str {
        "Write a piece of music and save it so the operator can play it. The song is a few lines in Walzer's language, which is not any other live-coding language and which you must read first: call find_skill for \"walzer song\" and read the skill's reference before writing one. The song is compiled in the sandbox and a mistake comes back with its line number, so a refused song can be fixed and sent again. Only synthesised sounds; nothing is downloaded."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Short name, lowercase letters digits and hyphens, used as the filename. An existing song of this name is replaced."
                },
                "source": {
                    "type": "string",
                    "description": "The song, in Walzer's language, ending in a song({...}, {...}) call. No import line is needed."
                }
            },
            "required": ["name", "source"]
        })
    }

    fn mutating(&self) -> bool {
        true
    }

    fn preview(&self, args: &Value) -> String {
        let name = args.get("name").and_then(Value::as_str).unwrap_or("?");
        let source = args.get("source").and_then(Value::as_str).unwrap_or("");
        let lines = source.lines().count();
        format!(
            "Compose \"{name}\" ({lines} line{}, {} bytes) and save it where you can play it",
            if lines == 1 { "" } else { "s" },
            source.len()
        )
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let name = clean_name(string_arg(args, "name")?)?;
        let source = string_arg(args, "source")?;
        if source.trim().is_empty() {
            return Err("a song with no notes in it is not a song".to_string());
        }
        if source.len() > MAX_SOURCE {
            return Err(format!(
                "that song is {} bytes and the limit is {MAX_SOURCE}. A song in this \
                 language is a few hundred bytes; something this long is usually a chord \
                 progression written out note by note instead of as a chord().",
                source.len()
            ));
        }

        let dir = root().ok_or("this machine has no application data directory")?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("could not make {}: {e}", dir.display()))?;

        let source_path = dir.join(format!("{name}.music.js"));
        let score_path = dir.join(format!("{name}.score.json"));

        /* Written before compiling, because the compiler reads a file and the box it reads
        it in has only this folder. A song that fails to compile is left on disk on purpose:
        it is what the next attempt is a correction of, and the operator can open it. */
        let previous_source = std::fs::read_to_string(&source_path).ok();
        let previous_score = std::fs::read_to_string(&score_path).ok();
        std::fs::write(&source_path, source)
            .map_err(|e| format!("could not write {}: {e}", source_path.display()))?;

        let report = compile(&source_path, &score_path, &dir, ctx.db)?;
        if !report.ok {
            let stage = report.stage.unwrap_or_else(|| "compiling".to_string());
            return Err(format!(
                "\"{name}\" was not saved -- {stage} failed: {}",
                report
                    .error
                    .unwrap_or_else(|| "no reason given".to_string())
            ));
        }

        let notes = report
            .summary
            .get("notes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let bars = report
            .summary
            .get("bars")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let bpm = report
            .summary
            .get("bpm")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let tracks = report
            .summary
            .get("tracks")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let warnings: Vec<String> = report
            .summary
            .get("warnings")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let mut said = format!(
            "Saved \"{name}\": {bars} bars at {bpm:.0} bpm, {tracks} tracks, {notes} notes. \
             It is in the operator's song list, under Voice & Sound in Settings."
        );
        if !warnings.is_empty() {
            /* Surfaced rather than swallowed. A warning here is almost always a sound name
            the compiler did not know, which it replaces with a sine -- the song plays, and
            plays as something other than what was written. */
            said.push_str(&format!(
                " It compiled with warnings, so it may not sound as intended: {}",
                warnings.join("; ")
            ));
        }

        Ok(Outcome::reversible(
            said,
            json!({
                "name": name,
                "previous_source": previous_source,
                "previous_score": previous_score,
            }),
        ))
    }

    fn undo(&self, undo: &Value, _ctx: &ToolContext) -> Result<String, String> {
        let name = undo
            .get("name")
            .and_then(Value::as_str)
            .ok_or("that undo record names no song")?;
        let dir = root().ok_or("this machine has no application data directory")?;
        let source_path = dir.join(format!("{name}.music.js"));
        let score_path = dir.join(format!("{name}.score.json"));

        match undo.get("previous_source").and_then(Value::as_str) {
            Some(text) => {
                std::fs::write(&source_path, text)
                    .map_err(|e| format!("could not restore {}: {e}", source_path.display()))?;
                if let Some(score) = undo.get("previous_score").and_then(Value::as_str) {
                    std::fs::write(&score_path, score)
                        .map_err(|e| format!("could not restore {}: {e}", score_path.display()))?;
                }
                Ok(format!("Put the previous \"{name}\" back."))
            }
            None => {
                let _ = std::fs::remove_file(&source_path);
                let _ = std::fs::remove_file(&score_path);
                Ok(format!("Removed \"{name}\" again."))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_a_filename_and_is_checked_rather_than_mended() {
        assert!(clean_name("Night Drive").is_err());
        assert_eq!(clean_name("night-drive").unwrap(), "night-drive");
        assert_eq!(clean_name("  NIGHT-DRIVE ").unwrap(), "night-drive");
        // The ones that matter: a name is a path component and nothing else.
        assert!(clean_name("../../etc/passwd").is_err());
        assert!(clean_name("a/b").is_err());
        assert!(clean_name("a.b").is_err());
        assert!(clean_name("").is_err());
        assert!(clean_name("-leading").is_err());
        assert!(clean_name("trailing-").is_err());
        assert!(clean_name(&"x".repeat(49)).is_err());
    }

    /// The description has to send the model to the skill before it writes anything.
    ///
    /// Walzer's own docs are blunt about why: the notation and the function names are
    /// experimental and change between versions, and code written for any similar language
    /// does not run. A model writing this from memory writes something that looks right and
    /// fails on the first method name.
    #[test]
    fn the_description_sends_her_to_read_the_language_first() {
        let description = ComposeSong.description();
        assert!(description.contains("find_skill"));
        assert!(description.contains("read"));
    }
}

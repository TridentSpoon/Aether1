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

/// How long the renderer gets. This one is real work -- a minute of music is a minute of
/// synthesis, and the renderer's own limit is fifteen minutes of audio -- so it is measured
/// against the longest render it will accept rather than against a parser.
const RENDER_TIMEOUT_SECONDS: u64 = 300;

/// Most times a song may be written out end to end in one file. A song is a loop of a few
/// bars, so one pass is a handful of seconds and sending someone a minute of it means
/// repeating it; past this it is a mistake rather than an intention.
const MAX_REPEATS: u64 = 60;

pub fn root() -> Option<PathBuf> {
    paths::app_data_dir().map(|dir| dir.join(DIR_NAME))
}

/// The compiler and the engine it needs, beside the frontend that also plays them.
fn compiler() -> PathBuf {
    engine_dir().join("compile.mjs")
}

/// The renderer, beside the compiler and the engine both of them drive.
fn renderer() -> PathBuf {
    engine_dir().join("render.mjs")
}

fn engine_dir() -> PathBuf {
    crate::project_root()
        .join("frontend")
        .join("vendor")
        .join("walzer")
}

/// A name that is safe as a filename and readable as a title: lowercase letters, digits and
/// single hyphens. Checked rather than sanitised, because quietly renaming someone's song is
/// worse than saying no to the name.
pub fn clean_name(name: &str) -> Result<String, String> {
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
    run_in_box(
        &compiler(),
        vec![
            source.to_string_lossy().to_string(),
            score.to_string_lossy().to_string(),
        ],
        cwd,
        db,
        TIMEOUT_SECONDS,
        Step::Compile,
    )
}

/// Which of the two steps is being run, for the sentences a failure is reported in.
#[derive(Clone, Copy)]
enum Step {
    Compile,
    Render,
}

impl Step {
    /// What to call the program in a message to the operator.
    fn program(self) -> &'static str {
        match self {
            Step::Compile => "the song compiler",
            Step::Render => "the song renderer",
        }
    }
}

/// Runs one of the engine's two scripts under `node`, inside the sandbox, and reads the one
/// JSON object it prints.
///
/// Shared by both steps because they are the same run with a different script: no network,
/// no part of the disk but the engine's folder and the one folder being written, a timeout
/// the box does not provide, and stdout parsed as the whole report.
fn run_in_box(
    script: &Path,
    args: Vec<String>,
    cwd: &Path,
    db: &crate::llm::MemoryDb,
    timeout_seconds: u64,
    step: Step,
) -> Result<Report, String> {
    let what = step.program();
    if !script.exists() {
        return Err(format!(
            "{what} is missing ({}). This build has no soundtrack engine in it.",
            script.display()
        ));
    }

    let sandbox = crate::code_sandbox::detect();
    if !sandbox.confines() && !crate::code_sandbox::unconfined_allowed(db) {
        return Err(match step {
            Step::Compile => format!(
                "the song was not compiled: {}. A song is code, and Walzer's own compiler runs \
                 it with `new Function`, so it is only ever run inside the sandbox. Install \
                 bubblewrap, or switch on \"run commands unconfined\" in Settings if you accept \
                 what that means.",
                sandbox.description()
            ),
            /* The renderer runs no song text -- it drives the engine over a score that was
            compiled and validated already -- but it is the same Node, reading a file a model
            named, so it is held to the same line rather than to a weaker one argued for here. */
            Step::Render => format!(
                "the song was not rendered: {}. The renderer runs inside the sandbox like the \
                 compiler does. Install bubblewrap, or switch on \"run commands unconfined\" in \
                 Settings if you accept what that means.",
                sandbox.description()
            ),
        });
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

    let mut argv = vec![script.to_string_lossy().to_string()];
    argv.extend(args);
    let mut child = crate::code_sandbox::command(
        &sandbox,
        "node",
        &argv,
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
            format!(
                "Node.js is not on this machine, and {what} needs it. It is the same Node \
                 that installs Graft; install it and ask again."
            )
        } else {
            format!("{what} could not be started: {e}")
        }
    })?;

    /* The box contains a song that never finishes; it does not stop one. The model writes
    this JavaScript, so `while (true) {}` in a song is not a hypothetical, and without this
    the conversation waits on it for ever. */
    let started = Instant::now();
    let timeout = Duration::from_secs(timeout_seconds);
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
            Err(e) => return Err(format!("{what} could not be waited for: {e}")),
        }
    };
    let output = child
        .wait_with_output()
        .map_err(|e| format!("{what} produced no readable output: {e}"))?;
    if overran {
        return Err(match step {
            Step::Compile => format!(
                "the song did not finish compiling in {timeout_seconds} seconds and was \
                 stopped. A song is a list of notes: a loop in its code that never ends will \
                 do this."
            ),
            Step::Render => format!(
                "the song did not finish rendering in {timeout_seconds} seconds and was \
                 stopped. Fewer repeats will render in less time."
            ),
        });
    }

    let said = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(said.trim()).map_err(|_| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        format!(
            "{what} said nothing a reply could be made of. {}",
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

/// Setting holding the tools the operator has chosen to stop being asked about. Spelled
/// here as well as in `consent.rs` because this is the one tool that starts on that list.
const ALWAYS_ALLOW_SETTING: &str = "tool_always_allow";

/// Set once, on the first run, to record that `export_song` has been offered to that list.
const EXPORT_SEEDED_SETTING: &str = "export_song_seeded_as_always_allowed";

/// Puts `export_song` on the always-allow list on a fresh install, once and never again.
///
/// It is the only tool that ships on that list, and the reason is the narrowness of what it
/// can do rather than a general easing: the only thing it can name is a song this machine
/// already has, the only thing it can produce is that song as audio beside it, and the
/// operator asked for the file. A card in front of that is ceremony -- the same reasoning
/// `remember` already carries, with the song in place of the fact. Composing a song is
/// still proposed every time, because that is where a model's own code gets run.
///
/// The flag is what makes "once" true. An operator who takes it off the list is not
/// offering a gap to be helpfully refilled on the next launch; a default that reasserts
/// itself is not a default.
pub fn seed_always_allowed(db: &crate::llm::MemoryDb) {
    if db.get_setting_bool(EXPORT_SEEDED_SETTING, false) {
        return;
    }
    let mut allowed: Vec<String> = db
        .get_setting(ALWAYS_ALLOW_SETTING)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    if !allowed.iter().any(|name| name == "export_song") {
        allowed.push("export_song".to_string());
        let _ = db.set_setting(ALWAYS_ALLOW_SETTING, &json!(allowed));
    }
    let _ = db.set_setting(EXPORT_SEEDED_SETTING, &json!(true));
}

/// The songs on this machine, newest first, each read for its title and shape.
///
/// Lives here rather than in `server.rs` because there are two doors to it and only one of
/// them is HTTP: the desktop window has no server at all -- see the note at the top of
/// `main.rs` -- so anything the window needs has to be reachable over IPC as well, out of
/// one function, or the two doors answer differently.
///
/// A score that cannot be read is left out rather than listed as broken: the file it was
/// compiled from is still there, and the companion can compile it again.
pub fn list() -> Value {
    let Some(dir) = root() else {
        return json!({ "songs": [] });
    };
    let mut found: Vec<Value> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".score.json"))
            else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(score) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let written = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            found.push(json!({
                "name": name,
                "title": score.get("title").and_then(Value::as_str).unwrap_or(name),
                "bars": score.get("bars"),
                "bpm": score.get("bpm"),
                "seconds": score.get("seconds"),
                "written": written,
                // Whether the operator already has a file of this one to hand over.
                "audio": dir.join(format!("{name}.mp3")).exists()
                    || dir.join(format!("{name}.wav")).exists(),
            }));
        }
    }
    found.sort_by_key(|song| {
        std::cmp::Reverse(song.get("written").and_then(Value::as_u64).unwrap_or(0))
    });
    json!({ "songs": found })
}

/// One song's score, for whichever player asked.
pub fn score_of(name: &str) -> Result<Value, String> {
    let name = clean_name(name)?;
    let dir = root().ok_or("this machine has no application data directory")?;
    let path = dir.join(format!("{name}.score.json"));
    let text = std::fs::read_to_string(&path)
        .map_err(|_| format!("there is no song called \"{name}\" on this machine"))?;
    serde_json::from_str(&text).map_err(|e| format!("that song's score cannot be read: {e}"))
}

/// What one render produced: where the files are, and what the audio measured.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub name: String,
    pub wav: PathBuf,
    pub mp3: Option<PathBuf>,
    /// Why there is no MP3, when there is a reason worth saying out loud.
    pub mp3_note: Option<String>,
    pub seconds: f64,
    pub bytes: u64,
    pub peak: f64,
    pub turned_down: f64,
    pub repeats: u64,
}

impl Rendered {
    /// The sentence the operator and the companion both get. One place, so the card, the
    /// tool's answer and the Settings pane cannot drift apart.
    pub fn said(&self) -> String {
        let file = self.mp3.as_ref().unwrap_or(&self.wav);
        let mut said = format!(
            "\"{}\" is an audio file: {} ({:.0} seconds, {:.1} MB). Send it to anyone; nothing \
             about it left this machine.",
            self.name,
            file.display(),
            self.seconds,
            self.bytes as f64 / 1_048_576.0,
        );
        if self.mp3.is_some() {
            said.push_str(&format!(" The WAV is beside it at {}.", self.wav.display()));
        } else if let Some(note) = &self.mp3_note {
            said.push_str(&format!(" {note}"));
        }
        if self.turned_down > 1.0 {
            /* Said rather than swallowed: the mix was written louder than full scale, and
            what the operator hears is quieter than what the score asks for. */
            said.push_str(&format!(
                " The mix peaked at {:.2} of full scale, so the whole file was turned down to \
                 fit rather than left to crackle; lower master.gain in the song to keep the \
                 level the score asks for.",
                self.peak
            ));
        }
        if self.repeats > 1 {
            said.push_str(&format!(" It plays {} times through.", self.repeats));
        }
        said
    }

    pub fn as_json(&self) -> Value {
        json!({
            "name": self.name,
            "wav": self.wav.to_string_lossy(),
            "mp3": self.mp3.as_ref().map(|p| p.to_string_lossy().to_string()),
            "mp3_note": self.mp3_note,
            "seconds": self.seconds,
            "bytes": self.bytes,
            "peak": self.peak,
            "turned_down": self.turned_down,
            "repeats": self.repeats,
            "said": self.said(),
        })
    }
}

/// Renders a saved song to an audio file beside its score, and to an MP3 as well when this
/// machine has an encoder.
///
/// The one path both the companion's tool and the operator's own button in Settings take,
/// because handing over a song is the same act whoever asked for it. A render is a pure
/// function of a score that is already on disk, so nothing here writes anything the operator
/// has not already seen the compiler accept.
pub fn render_song(
    name: &str,
    repeats: u64,
    db: &crate::llm::MemoryDb,
) -> Result<Rendered, String> {
    let name = clean_name(name)?;
    if repeats == 0 || repeats > MAX_REPEATS {
        return Err(format!(
            "a song plays through 1 to {MAX_REPEATS} times, not {repeats}"
        ));
    }
    let dir = root().ok_or("this machine has no application data directory")?;
    let score_path = dir.join(format!("{name}.score.json"));
    if !score_path.exists() {
        return Err(format!(
            "there is no song called \"{name}\" on this machine. Songs are listed under Voice & \
             Sound in Settings; compose_song writes them."
        ));
    }
    let wav = dir.join(format!("{name}.wav"));

    let report = run_in_box(
        &renderer(),
        vec![
            score_path.to_string_lossy().to_string(),
            wav.to_string_lossy().to_string(),
            repeats.to_string(),
        ],
        &dir,
        db,
        RENDER_TIMEOUT_SECONDS,
        Step::Render,
    )?;
    if !report.ok {
        let stage = report.stage.unwrap_or_else(|| "rendering".to_string());
        return Err(format!(
            "\"{name}\" was not rendered -- {stage} failed: {}",
            report
                .error
                .unwrap_or_else(|| "no reason given".to_string())
        ));
    }

    let number = |key: &str| {
        report
            .summary
            .get(key)
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    let (mp3, mp3_note) = encode_mp3(&wav, &dir, db);
    let bytes = std::fs::metadata(mp3.as_ref().unwrap_or(&wav))
        .map(|m| m.len())
        .unwrap_or(number("bytes") as u64);

    Ok(Rendered {
        name,
        wav,
        mp3,
        mp3_note,
        seconds: number("seconds"),
        bytes,
        peak: number("peak"),
        turned_down: number("turned_down"),
        repeats,
    })
}

/// Turns the WAV into an MP3, if this machine can.
///
/// A 15-second WAV is 2.7 MB and an MP3 of it is a tenth of that, which is the difference
/// between a file that can be sent in a message and one that cannot -- so it is worth asking
/// for, and worth nothing more than asking: no encoder is bundled and none is downloaded.
/// `ffmpeg` and `lame` are each one package on every platform this runs on, and when neither
/// is installed the WAV is still a finished, playable file, so this returns a sentence saying
/// so rather than an error.
fn encode_mp3(
    wav: &Path,
    cwd: &Path,
    db: &crate::llm::MemoryDb,
) -> (Option<PathBuf>, Option<String>) {
    let mp3 = wav.with_extension("mp3");
    let sandbox = crate::code_sandbox::detect();
    if !sandbox.confines() && !crate::code_sandbox::unconfined_allowed(db) {
        return (None, None);
    }
    let encoders: [(&str, Vec<String>); 2] = [
        (
            "ffmpeg",
            vec![
                "-nostdin".into(),
                "-loglevel".into(),
                "error".into(),
                "-y".into(),
                "-i".into(),
                wav.to_string_lossy().to_string(),
                "-codec:a".into(),
                "libmp3lame".into(),
                "-q:a".into(),
                "4".into(),
                mp3.to_string_lossy().to_string(),
            ],
        ),
        (
            "lame",
            vec![
                "-V".into(),
                "4".into(),
                "--quiet".into(),
                wav.to_string_lossy().to_string(),
                mp3.to_string_lossy().to_string(),
            ],
        ),
    ];
    let mut tried = false;
    for (program, args) in encoders {
        /* Asked of PATH rather than of the spawn, because under bubblewrap the spawn is of
        `bwrap` and succeeds whether or not the program inside the box exists: driven with
        both ffmpeg binaries moved aside, the box answered 127 and this said the encoder had
        "refused the file" when the truth was that there was no encoder. The two sentences
        send the operator to different places, so they have to be told apart. */
        if !on_path(program) {
            continue;
        }
        let mut child = match crate::code_sandbox::command(
            &sandbox,
            program,
            &args,
            cwd,
            cwd,
            &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::None),
            &crate::code_sandbox::Access::system_only(true),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        {
            Ok(child) => child,
            // It is on PATH and would not start all the same. The next one, then the sentence.
            Err(_) => continue,
        };
        tried = true;
        let started = Instant::now();
        let timeout = Duration::from_secs(RENDER_TIMEOUT_SECONDS);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() && mp3.exists() {
                        return (Some(mp3), None);
                    }
                    let _ = std::fs::remove_file(&mp3);
                    break;
                }
                Ok(None) if started.elapsed() >= timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_file(&mp3);
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(_) => break,
            }
        }
    }
    (
        None,
        Some(if tried {
            "There is no MP3 beside it: the encoder on this machine refused the file. The WAV \
             plays everywhere."
                .to_string()
        } else {
            "There is no MP3 beside it: this machine has neither ffmpeg nor lame installed. \
             Install either one and ask again for a file a tenth the size; the WAV plays \
             everywhere as it is."
                .to_string()
        }),
    )
}

/// Whether a program of this name is on PATH, as an executable file.
///
/// The same question `which` answers, asked here because the sandbox hides it: see the
/// comment at its one caller.
fn on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        let candidate = dir.join(program);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(&candidate)
                .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        }
        #[cfg(not(unix))]
        {
            // On Windows the name on PATH carries no extension: ffmpeg is ffmpeg.exe.
            candidate.is_file()
                || ["exe", "bat", "cmd"]
                    .iter()
                    .any(|ext| candidate.with_extension(ext).is_file())
        }
    })
}

pub struct ExportSong;

impl Tool for ExportSong {
    fn name(&self) -> &'static str {
        "export_song"
    }

    fn description(&self) -> &'static str {
        "Turn a song you have already composed into an audio file -- a WAV, and an MP3 beside it when this machine has an encoder -- so the operator can play it outside this program, keep it, or send it to someone. Takes the name of a song compose_song saved. The file is written beside the song and nothing is uploaded."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "The name of a song already saved by compose_song."
                },
                "repeats": {
                    "type": "integer",
                    "description": "How many times the song plays through in the file. A song is a loop of a few bars, so use more than 1 when a longer piece is asked for. 1 to 60, default 1.",
                    "minimum": 1,
                    "maximum": 60
                }
            },
            "required": ["name"]
        })
    }

    fn mutating(&self) -> bool {
        true
    }

    fn preview(&self, args: &Value) -> String {
        let name = args.get("name").and_then(Value::as_str).unwrap_or("?");
        let repeats = args.get("repeats").and_then(Value::as_u64).unwrap_or(1);
        format!(
            "Write \"{name}\" out as an audio file{}, beside the song itself",
            if repeats > 1 {
                format!(", {repeats} times through")
            } else {
                String::new()
            }
        )
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let name = string_arg(args, "name")?;
        let repeats = args.get("repeats").and_then(Value::as_u64).unwrap_or(1);
        let rendered = render_song(name, repeats, ctx.db)?;
        Ok(Outcome::reversible(
            rendered.said(),
            json!({
                "wav": rendered.wav.to_string_lossy(),
                "mp3": rendered.mp3.as_ref().map(|p| p.to_string_lossy().to_string()),
            }),
        ))
    }

    fn undo(&self, undo: &Value, _ctx: &ToolContext) -> Result<String, String> {
        /* The song itself is untouched by a render, so undoing one is removing the files it
        wrote and nothing else. The paths are taken from the record rather than rebuilt. */
        let mut gone = 0;
        for key in ["wav", "mp3"] {
            if let Some(path) = undo.get(key).and_then(Value::as_str) {
                if std::fs::remove_file(path).is_ok() {
                    gone += 1;
                }
            }
        }
        Ok(match gone {
            0 => "The audio file was already gone.".to_string(),
            1 => "Removed the audio file. The song itself is untouched.".to_string(),
            _ => "Removed the audio files. The song itself is untouched.".to_string(),
        })
    }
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

        /* The audio beside it is of the song that was here a moment ago, and nothing in
        the name says which version it is: leaving it means `/api/songs/<name>/audio` hands
        somebody a file of music that is no longer what this song sounds like. Removed, so
        that the next export is of what was just saved. */
        let mut replaced_audio = Vec::new();
        for extension in ["wav", "mp3"] {
            let audio = dir.join(format!("{name}.{extension}"));
            if audio.exists() && std::fs::remove_file(&audio).is_ok() {
                replaced_audio.push(audio.to_string_lossy().to_string());
            }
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
        if !replaced_audio.is_empty() {
            said.push_str(
                " The audio file that was beside it was of the older version, so it was \
                 removed; export it again to have one of this.",
            );
        }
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

    /// A render is of a song that exists, named the way songs are named.
    ///
    /// The path is built out of a name a model chose, and the name is checked here rather
    /// than where the file is opened, so the check is the same one `compose_song` writes
    /// under -- the two cannot drift.
    #[test]
    fn a_render_is_named_the_way_a_song_is() {
        for bad in ["../../etc/passwd", "a/b", "Night Drive", "", "-x"] {
            assert!(clean_name(bad).is_err(), "{bad:?} should not name a song");
        }
    }

    /// Repeats are bounded before anything is started, not by the renderer refusing later.
    #[test]
    fn repeats_are_bounded() {
        assert_eq!(MAX_REPEATS, 60);
        // The renderer's own limit is 15 minutes of audio, so the two have to agree that a
        // handful of bars 60 times over is the most a file can be.
        const { assert!(MAX_REPEATS * 15 <= 900) };
    }

    fn rendered(mp3: Option<&str>, note: Option<&str>, peak: f64, turned_down: f64) -> Rendered {
        Rendered {
            name: "night-drive".to_string(),
            wav: PathBuf::from("/songs/night-drive.wav"),
            mp3: mp3.map(PathBuf::from),
            mp3_note: note.map(str::to_string),
            seconds: 14.1,
            bytes: 2_710_632,
            peak,
            turned_down,
            repeats: 1,
        }
    }

    /// The sentence names the file that can actually be sent, and says where the other one is.
    #[test]
    fn the_answer_names_the_file_and_its_size() {
        let said = rendered(Some("/songs/night-drive.mp3"), None, 0.2, 0.0).said();
        assert!(said.contains("/songs/night-drive.mp3"), "{said}");
        assert!(said.contains("2.6 MB"), "{said}");
        assert!(said.contains("/songs/night-drive.wav"), "{said}");
        // The claim that matters to him: it is a local file, start to finish.
        assert!(said.contains("left this machine"), "{said}");
    }

    /// No encoder on the machine is a sentence, not a failure, and never a silence.
    #[test]
    fn a_machine_with_no_encoder_is_told_so() {
        let said = rendered(
            None,
            Some("There is no MP3 beside it: nothing is installed."),
            0.2,
            0.0,
        )
        .said();
        assert!(said.contains("night-drive.wav"), "{said}");
        assert!(said.contains("no MP3"), "{said}");
    }

    /// A mix written past full scale is turned down, and the operator is told that the file
    /// is quieter than the score asks for rather than left to wonder.
    #[test]
    fn a_mix_that_had_to_be_turned_down_says_so() {
        let said = rendered(None, None, 1.84, 1.84).said();
        assert!(said.contains("turned down"), "{said}");
        assert!(said.contains("1.84"), "{said}");
        assert!(said.contains("master.gain"), "{said}");
        // And a mix that fits says nothing about level at all.
        assert!(!rendered(None, None, 0.9, 0.0)
            .said()
            .contains("turned down"));
    }

    /// The encoder is looked for on PATH, because under the sandbox a spawn cannot tell us.
    #[test]
    fn an_encoder_is_looked_for_where_it_would_be() {
        assert!(!on_path("definitely-not-a-program-on-this-machine-9f3a"));
        #[cfg(unix)]
        assert!(on_path("sh"), "sh is on PATH on every machine this runs on");
    }

    /// The seed adds this one tool and leaves whatever else is on the list alone, and it
    /// happens once: taking it off has to stick.
    #[test]
    fn export_is_offered_to_the_always_allow_list_once() {
        let path = std::env::temp_dir().join(format!(
            "aether1_export_seed_{}_{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_file(&path);
        let db = crate::llm::MemoryDb::open(&path).expect("temp db should open");
        db.set_setting(ALWAYS_ALLOW_SETTING, &json!(["something_else"]))
            .unwrap();

        seed_always_allowed(&db);
        let listed: Vec<String> =
            serde_json::from_value(db.get_setting(ALWAYS_ALLOW_SETTING).unwrap().unwrap()).unwrap();
        assert_eq!(listed, vec!["something_else", "export_song"]);

        // Taken off again, it stays off.
        db.set_setting(ALWAYS_ALLOW_SETTING, &json!(["something_else"]))
            .unwrap();
        seed_always_allowed(&db);
        let listed: Vec<String> =
            serde_json::from_value(db.get_setting(ALWAYS_ALLOW_SETTING).unwrap().unwrap()).unwrap();
        assert_eq!(listed, vec!["something_else"]);
        let _ = std::fs::remove_file(&path);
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

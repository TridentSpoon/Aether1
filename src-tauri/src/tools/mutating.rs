// The tools that change things.
//
// Each one is reachable only through the consent path (see consent.rs): a conversation can
// propose these, never run them. They exist as a separate module from builtin.rs because
// the distinction is the one that matters most in this codebase -- if you are reading a
// tool in this file, the question to ask is "what happens when this is wrong", and every
// one of them either captures what it needs to undo itself or admits up front that it
// can't be undone.

use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::fs_guard;
use super::{truncate, Outcome, Tool, ToolContext};

/// A file this size is not something a chat message should be rewriting.
const MAX_WRITE_BYTES: usize = 1024 * 1024;
/// Long enough for a build or an update, short enough that a hung command doesn't wedge
/// the companion forever. The default; a call may ask for longer, up to `MAX_COMMAND_TIMEOUT`.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
/// The longest a call may ask to wait.
///
/// A fixed 120 seconds was the whole story until now, and it is the wrong number twice over:
/// a `du` over a large disk wants more, and a command expected to answer at once should not
/// hold the companion for two minutes before anyone hears that it hung. So the caller says,
/// and this is the ceiling on what it may say -- an hour, which is a long build and not a
/// process left running for the afternoon.
const MAX_COMMAND_TIMEOUT: Duration = Duration::from_secs(3600);
const MAX_OUTPUT_BYTES: usize = 16 * 1024;

fn string_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing required string argument {key:?}"))
}

// --------------------------------------------------------------- write_file

pub struct WriteFile;

impl Tool for WriteFile {
    fn name(&self) -> &'static str {
        "write_file"
    }

    fn description(&self) -> &'static str {
        "Write text to a file in the operator's home directory, creating it or replacing what is there. Requires approval. The previous contents are kept so the write can be undone."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path under the operator's home directory."},
                "content": {"type": "string", "description": "The complete new contents of the file."}
            },
            "required": ["path", "content"]
        })
    }

    fn mutating(&self) -> bool {
        true
    }

    fn preview(&self, args: &Value) -> String {
        let path = args.get("path").and_then(Value::as_str).unwrap_or("?");
        let bytes = args
            .get("content")
            .and_then(Value::as_str)
            .map(str::len)
            .unwrap_or(0);
        match fs_guard::resolve_writable_creating(path) {
            Ok((resolved, _, _)) if resolved.exists() => {
                format!("Replace {} with {bytes} bytes", resolved.display())
            }
            Ok((resolved, _, dirs)) if !dirs.is_empty() => format!(
                "Create {} ({bytes} bytes, creating {} missing folder(s))",
                resolved.display(),
                dirs.len()
            ),
            Ok((resolved, _, _)) => format!("Create {} ({bytes} bytes)", resolved.display()),
            Err(_) => format!("Write {bytes} bytes to {path} (which Aether1 will refuse)"),
        }
    }

    fn asks_every_time(&self, args: &Value) -> Option<&'static str> {
        let path = args.get("path").and_then(Value::as_str)?;
        let (resolved, _, _) = fs_guard::resolve_writable_creating(path).ok()?;
        fs_guard::runs_later(&resolved)
    }

    fn call(&self, args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
        let (path, anchor, created_dirs) =
            fs_guard::resolve_writable_creating(string_arg(args, "path")?)?;
        let content = string_arg(args, "content")?;
        if content.len() > MAX_WRITE_BYTES {
            return Err(format!(
                "{} bytes is more than write_file will put in one file ({MAX_WRITE_BYTES})",
                content.len()
            ));
        }

        // Capture the undo payload before touching anything. A file that exists but can't
        // be read as text is refused rather than clobbered: there would be no way back.
        let previous = match std::fs::read(&path) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => Some(text),
                Err(_) => {
                    return Err(format!(
                        "{} is not a text file; refusing to overwrite something that cannot be restored",
                        path.display()
                    ))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("cannot read {} first: {e}", path.display())),
        };

        // Reuse the openat/O_NOFOLLOW writer from code_openat so missing directories and the
        // target file are created by descending from the canonicalized existing ancestor.
        crate::code_openat::write(&anchor, &path, content.as_bytes(), !created_dirs.is_empty())?;

        let undo = match &previous {
            Some(text) => json!({"path": path.to_string_lossy(), "previous": text}),
            None => {
                let mut obj = json!({"path": path.to_string_lossy(), "created": true});
                if !created_dirs.is_empty() {
                    let dirs: Vec<String> = created_dirs
                        .iter()
                        .map(|d| d.to_string_lossy().into_owned())
                        .collect();
                    obj["created_dirs"] = json!(dirs);
                }
                obj
            }
        };
        Ok(Outcome::reversible(
            format!(
                "{} {} ({} bytes)",
                if previous.is_some() {
                    "Replaced"
                } else {
                    "Created"
                },
                path.display(),
                content.len()
            ),
            undo,
        ))
    }

    fn undo(&self, undo: &Value, _ctx: &ToolContext) -> Result<String, String> {
        let path = undo
            .get("path")
            .and_then(Value::as_str)
            .ok_or("the undo record has no path")?;
        let resolved = fs_guard::resolve_writable(path)?;

        if undo.get("created").and_then(Value::as_bool) == Some(true) {
            std::fs::remove_file(&resolved)
                .map_err(|e| format!("cannot remove {}: {e}", resolved.display()))?;
            if let Some(dirs) = undo.get("created_dirs").and_then(Value::as_array) {
                for dir in dirs.iter().rev().filter_map(Value::as_str) {
                    let raw = std::path::Path::new(dir);
                    if !raw.symlink_metadata().is_ok_and(|m| m.file_type().is_dir()) {
                        continue;
                    }
                    let probe = raw.join(".aether1_undo_check");
                    if let Ok((p, _, _)) =
                        fs_guard::resolve_writable_creating(&probe.to_string_lossy())
                    {
                        if let Some(parent) = p.parent() {
                            let _ = std::fs::remove_dir(parent);
                        }
                    }
                }
            }
            return Ok(format!("Removed {} again", resolved.display()));
        }

        let previous = undo
            .get("previous")
            .and_then(Value::as_str)
            .ok_or("the undo record has no previous contents")?;
        std::fs::write(&resolved, previous)
            .map_err(|e| format!("cannot restore {}: {e}", resolved.display()))?;
        Ok(format!("Restored {}", resolved.display()))
    }
}

// -------------------------------------------------------- set_aether_setting

/// Settings the companion may change about itself. Everything absent from this list is
/// unreachable.
///
/// The rule the exclusions share: **the companion may not change the thing that decides
/// what the companion may do.** `tools_enabled`, `tool_always_allow`, `tool_press_only`, `command_allowlist`,
/// `llm_api_key` and `local_only` were always outside it. Three more joined them the moment
/// a persona started carrying permissions:
///
/// - `persona_type`, because "change persona to Security" does not read like "grant
///   standing access to network configuration", and under one approval it would be both.
/// - `avatar`, because picking an avatar switches persona in the HUD, which is the same
///   escalation with one extra hop.
/// - `custom_directive`, because a companion that can author its own instructions is one
///   approval away from authoring a more agreeable set. It is not an escalation on its own;
///   it is close enough that the property is worth having outright.
const SETTABLE: &[&str] = &[
    "agent_name",
    "voice_name",
    "auto_speak",
    "enable_sfx",
    "hotkey_toggle",
    "llm_provider",
    "llm_model",
    "llm_endpoint",
    "color_theme",
];

pub struct SetSetting;

impl Tool for SetSetting {
    fn name(&self) -> &'static str {
        "set_aether_setting"
    }

    fn description(&self) -> &'static str {
        "Change one of Aether1's own settings: name, voice, theme, hotkey, or which model it talks to. Requires approval. Cannot touch API keys, its own permissions, its persona, its avatar or its own directive."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "key": {"type": "string", "description": "Setting name."},
                "value": {"description": "New value: string, number or boolean."}
            },
            "required": ["key", "value"]
        })
    }

    fn mutating(&self) -> bool {
        true
    }

    fn preview(&self, args: &Value) -> String {
        format!(
            "Set {} to {}",
            args.get("key").and_then(Value::as_str).unwrap_or("?"),
            args.get("value").unwrap_or(&Value::Null)
        )
    }

    fn asks_every_time(&self, args: &Value) -> Option<&'static str> {
        let key = args.get("key").and_then(Value::as_str)?;
        // Pre-approving this tool for themes and names is not pre-approving a change to
        // where every later prompt is sent.
        matches!(key, "llm_endpoint" | "llm_provider").then_some(
            "This changes where every later message is sent, so it is asked about every \
             time, even with always-allow on.",
        )
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let key = string_arg(args, "key")?;
        if !SETTABLE.contains(&key) {
            return Err(format!(
                "{key:?} is not a setting Aether1 may change about itself; it can set: {}",
                SETTABLE.join(", ")
            ));
        }
        let value = args
            .get("value")
            .ok_or("missing required argument \"value\"")?;

        // With local-only mode on, "switch yourself to OpenAI" is not a settings change,
        // it is a way out of the mode -- so it is refused here rather than left to be
        // caught later by the provider call that would have made the request.
        if crate::local_only::enabled(ctx.db) {
            if let Some(why) = crate::local_only::setting_reaches_the_internet(key, value) {
                return Err(crate::local_only::refusal(&format!(
                    "{key} was not changed ({why})"
                )));
            }
        }

        let previous = ctx.db.get_setting(key).ok().flatten();
        ctx.db
            .set_setting(key, value)
            .map_err(|e| format!("cannot save {key}: {e}"))?;

        Ok(Outcome::reversible(
            format!("{key} is now {value}"),
            json!({"key": key, "previous": previous}),
        ))
    }

    fn undo(&self, undo: &Value, ctx: &ToolContext) -> Result<String, String> {
        let key = undo
            .get("key")
            .and_then(Value::as_str)
            .ok_or("the undo record has no key")?;
        match undo.get("previous") {
            Some(Value::Null) | None => {
                ctx.db
                    .delete_setting(key)
                    .map_err(|e| format!("cannot clear {key}: {e}"))?;
                Ok(format!("{key} is unset again"))
            }
            Some(previous) => {
                ctx.db
                    .set_setting(key, previous)
                    .map_err(|e| format!("cannot restore {key}: {e}"))?;
                Ok(format!("{key} is back to {previous}"))
            }
        }
    }
}

// -------------------------------------------------------------- run_command

/// Setting holding the programs the operator has allowed.
pub(super) const ALLOWLIST_SETTING: &str = "command_allowlist";

/// Set once, on the first run, to record that the starter list below has been offered.
const SEEDED_SETTING: &str = "command_allowlist_seeded";

/// The programs a fresh install starts with.
///
/// An empty allowlist is the safest possible default and it was the wrong one: every
/// request to run anything was refused, which reads as a companion that cannot touch the
/// machine at all rather than as a setting waiting to be filled in. So the list starts with
/// something, and the rule for what may be on it is strict enough to state in one line:
///
/// **no argument to any of these programs can change the machine.**
///
/// That rule is what keeps this defensible, and it excludes almost everything people reach
/// for first. `systemctl` is out because `systemctl stop` is a thing, `git` because
/// `git reset --hard` is, `docker`, `ipconfig`, `hostname` and `date` likewise -- the
/// allowlist matches on the program's name and the model chooses the arguments, so a
/// program with one destructive subcommand is a destructive program. What is left only
/// looks: what is mounted, what is running, what this machine is.
///
/// Every one of these still goes through the full approval path on every single call --
/// `run_command` refuses to be pre-approved (see `always_allowable`). This grants the
/// companion the right to *ask*, which is all it was missing.
#[cfg(windows)]
pub const STARTER_ALLOWLIST: &[&str] = &["systeminfo", "tasklist", "driverquery", "whoami"];
#[cfg(not(windows))]
pub const STARTER_ALLOWLIST: &[&str] = &[
    "uname", "uptime", "df", "free", "lsblk", "lscpu", "lspci", "lsusb", "nproc", "arch", "ps",
    "whoami", "id",
];

/// Puts the starter list in place on a fresh install, once and never again.
///
/// The flag is what makes "once" true. An operator who clears the list is not offering an
/// empty box to be helpfully refilled on the next launch -- they are saying no, and a
/// default that reasserts itself is not a default, it is a policy.
pub fn seed_starter_allowlist(db: &crate::llm::MemoryDb) {
    if db.get_setting_bool(SEEDED_SETTING, false) {
        return;
    }
    if db.get_setting(ALLOWLIST_SETTING).ok().flatten().is_none() {
        let _ = db.set_setting(
            ALLOWLIST_SETTING,
            &serde_json::json!(STARTER_ALLOWLIST.to_vec()),
        );
    }
    let _ = db.set_setting(SEEDED_SETTING, &serde_json::json!(true));
}

pub fn command_allowlist(db: &crate::llm::MemoryDb) -> Vec<String> {
    db.get_setting(ALLOWLIST_SETTING)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default()
}

/// The shell line a call asked for, if it asked for one. Blank is not a request.
fn script_of(args: &Value) -> Option<&str> {
    args.get("script")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

/// How long this call may wait, which the caller now decides.
fn timeout_of(args: &Value) -> Result<Duration, String> {
    let Some(raw) = args.get("timeout_s") else {
        return Ok(COMMAND_TIMEOUT);
    };
    if raw.is_null() {
        return Ok(COMMAND_TIMEOUT);
    }
    let Some(secs) = raw.as_u64() else {
        return Err(format!(
            "timeout_s must be a whole number of seconds, got {}",
            truncate(&raw.to_string(), 80)
        ));
    };
    if secs == 0 || secs > MAX_COMMAND_TIMEOUT.as_secs() {
        return Err(format!(
            "timeout_s must be between 1 and {} seconds, got {secs}",
            MAX_COMMAND_TIMEOUT.as_secs()
        ));
    }
    Ok(Duration::from_secs(secs))
}

/// A folder of this command's own, the only writable thing in its box, removed after.
///
/// Not the project folder, and not `$HOME`: a shell line the companion runs is not about a
/// code project -- the operator may not have one set at all -- and requiring one in order to
/// count the files in a directory would be a setting standing in for a boundary.
struct OwnFolder(std::path::PathBuf);

impl OwnFolder {
    fn make() -> Result<OwnFolder, String> {
        let dir = std::env::temp_dir().join(format!(
            "aether1-run-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot make a folder for this command to work in: {e}"))?;
        Ok(OwnFolder(dir))
    }
}

impl Drop for OwnFolder {
    fn drop(&mut self) {
        // Best effort: a folder left behind is untidy, and failing the command the operator
        // asked for because the tidying failed would be worse.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// How many folders one call may ask to have in its box.
///
/// A limit because the card has to be readable: eight lines the operator can take in is a
/// permission they gave, and thirty is a permission they scrolled past.
const MOST_FOLDERS_IN_A_BOX: usize = 8;

/// One folder a script asked for, as the operator will see it on the card.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    path: std::path::PathBuf,
    write: bool,
}

/// Why a folder is too much to ask for in one go, or `None` if it is specific enough.
///
/// **This is the operator's rule, in his own words: "if a log needs to be read and a user
/// grants access to root then that means find the logs in root and grant only that access."**
/// The grant he gives on the card is for the paths the call named, so the narrowing has to
/// happen before the card exists -- otherwise the model asks for `/`, he says yes to reading
/// a log, and the box gets the machine.
///
/// The test is depth, which is the one thing a path says about itself without guessing at
/// why it was asked for: the filesystem root and any top-level directory are areas rather
/// than things, and so is the operator's home. `/var/log` is two deep and is a place where
/// logs are; `/var` is one deep and is where everything else is too. A model that wanted the
/// logs can name them, and the refusal says so.
fn too_broad(path: &std::path::Path) -> Option<String> {
    let depth = path.components().count().saturating_sub(1);
    if depth == 0 {
        return Some(
            "that is the whole filesystem. Name the folder the work actually needs -- for \
             logs, /var/log or the one file under it"
                .to_string(),
        );
    }
    if depth == 1 {
        return Some(format!(
            "{} is a whole area of the machine rather than a thing in it. Name what inside \
             it the work needs: a grant of root is a grant to read the logs in root, not to \
             read root",
            path.display()
        ));
    }
    if crate::paths::home_dir().is_some_and(|home| home == path) {
        return Some(
            "that is the operator's home directory, which is everything they have. Name the \
             folder or the file the work needs inside it"
                .to_string(),
        );
    }
    None
}

/// The folders this call asked for, refused by name rather than quietly narrowed.
///
/// Quietly narrowing would be the other way to honour the rule and it is the wrong one: a
/// script that asked for `/var` and silently got `/var/log` would report on what it found
/// without knowing what it was not shown, and the first thing it would say is that the
/// machine has no `/var/lib`. A refusal the model can read and answer costs one round trip
/// and never puts a wrong fact in front of the operator.
///
/// What cannot be asked for at all, whatever the operator would say on a card:
///
/// - **The vault.** Notes are reached through the note tools, where #357's seal records what
///   was read and refuses a note that changed underneath it. A shell with the vault in its
///   box is a way around that seal, and the seal is the answer to the operator's own worry
///   about something having quietly appended to a note.
/// - **AETHER1's own state directory**, which holds the database, the conversation, every
///   setting, their API keys and the seal's ledger and keys. A box that can read the ledger
///   can read the thing the ledger was protecting.
///
/// Those two are refused here rather than left to the card because a card is a question, and
/// this is not a question: there is no answer to it that leaves the seal meaning anything.
fn folders_asked(args: &Value, ctx: &ToolContext) -> Result<Vec<Asked>, String> {
    let mut asked: Vec<Asked> = Vec::new();
    for (key, write) in [("read", false), ("write", true)] {
        let Some(list) = args.get(key) else { continue };
        let list = list
            .as_array()
            .ok_or_else(|| format!("{key} is a list of folders, one path per element"))?;
        for entry in list {
            let raw = entry
                .as_str()
                .ok_or_else(|| format!("every element of {key} is a path, written as text"))?
                .trim();
            if raw.is_empty() {
                return Err(format!("{key} has an empty path in it"));
            }
            let path = crate::paths::expand_home(raw);
            if !path.is_absolute() {
                return Err(format!(
                    "{raw} is not a full path. Name it from the root of the filesystem, or \
                     with ~ for the operator's home"
                ));
            }
            // Resolved before anything is judged about it, so that `..`, a symlink and a
            // tidy-looking path to somewhere else are all the same question. Refusing what
            // is not there also keeps a card from naming a folder that does not exist.
            let real = path.canonicalize().map_err(|e| {
                format!(
                    "{} is not something this machine has: {e}. Ask for what is there, or \
                     find out first with a script that needs no folders",
                    path.display()
                )
            })?;
            if let Some(why) = too_broad(&real) {
                return Err(format!("{}: {why}", real.display()));
            }
            if let Some(why) = off_limits(&real, ctx) {
                return Err(why);
            }
            // The same folder in both lists is one folder, and the wider answer is the one
            // that was asked for.
            match asked.iter_mut().find(|a| a.path == real) {
                Some(already) => already.write |= write,
                None => asked.push(Asked { path: real, write }),
            }
        }
    }
    if asked.len() > MOST_FOLDERS_IN_A_BOX {
        return Err(format!(
            "that is {} folders, and the operator is asked to approve each one by name. Ask \
             for at most {MOST_FOLDERS_IN_A_BOX}, or for the one folder that holds them",
            asked.len()
        ));
    }
    Ok(asked)
}

/// The two places a script may never be given, whoever says yes. See `folders_asked`.
fn off_limits(path: &std::path::Path, ctx: &ToolContext) -> Option<String> {
    let overlaps = |other: &std::path::Path| {
        let other = other.canonicalize().unwrap_or_else(|_| other.to_path_buf());
        path.starts_with(&other) || other.starts_with(path)
    };
    if overlaps(&crate::vault::vault_path(ctx.db)) {
        return Some(format!(
            "{} is the operator's vault, and a script may not have it in its box. Notes are \
             read with the note tools, where every read is checked against the seal that \
             records what each note said -- a shell reading the files directly is a way \
             around that. Say what you want to know from their notes instead",
            path.display()
        ));
    }
    if let Some(state) = ctx.db.dir() {
        if overlaps(state) {
            return Some(format!(
                "{} is AETHER1's own state -- the database, this conversation, the \
                 operator's settings and keys, and the vault seal's ledger. It is not \
                 something a script may read, because reading the ledger is reading what \
                 the ledger protects",
                path.display()
            ));
        }
    }
    None
}

pub struct RunCommand;

impl Tool for RunCommand {
    fn name(&self) -> &'static str {
        "run_command"
    }

    fn description(&self) -> &'static str {
        "Run something, one of two ways. `script` is a shell line run inside the sandbox, where pipes, redirects, globs and tools like awk, jq and python3 work: use it to compute, convert and process text. It has the system's programs and a temporary folder of its own to write, no network, and none of the operator's files, so it needs no approval. To work on their files, add `read` and `write`: each is a list of folders put into the box, named one by one, and the operator is asked to approve exactly those -- so name the folder the work needs (/var/log), never the area it is in (/var) or the whole machine. `program` plus `args` runs one program off the operator's allowlist on the machine itself, with no shell, and is proposed to them every time: use it for anything about this machine -- its disks, memory, hardware or processes -- because inside the box those questions answer about the box. Give script or program, not both. Set timeout_s if the default 120 seconds is wrong. Cannot be undone."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "script": {
                    "type": "string",
                    "description": "A shell line, run by `sh -lc` inside the sandbox. It starts in an empty folder of its own, and sees nothing of the operator's unless `read` or `write` names it. Not for questions about this machine -- inside the box those answer about the box."
                },
                "read": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Folders or files the script may read, each one a full path. Put in the box read-only, and the operator approves this call naming each of them. Name the specific thing the work needs: a top-level area such as /var or /etc, the whole filesystem, their home directory, their vault and AETHER1's own data are all refused."
                },
                "write": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Folders the script may change, each one a full path. Same rules as `read`, and asked for separately because reading someone's notes and rewriting them are different requests."
                },
                "program": {"type": "string", "description": "Program name, which must be on the operator's allowlist. Runs on the machine itself, with no shell."},
                "args": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Arguments for `program`, one per element. Not a shell command line."
                },
                "timeout_s": {
                    "type": "integer",
                    "description": "Seconds to wait before the command is stopped. Default 120, at most 3600."
                }
            },
            "required": []
        })
    }

    fn mutating(&self) -> bool {
        true
    }

    /// Never pre-approvable. "Always allow run_command" reads like a decision about one
    /// tool and is really a decision about every program on the allowlist, with any
    /// arguments, from then on -- which is the whole of the permission the allowlist was
    /// there to hand out one call at a time.
    ///
    /// Unchanged by the sandbox below, and deliberately: the standing answer still cannot be
    /// given for the tool as a whole, because the tool still has an unconfined door. What
    /// the box earns is a narrower answer, per call, in `pre_approved`.
    fn always_allowable(&self) -> bool {
        false
    }

    /// A confined call is not put to the operator, because the box is the control.
    ///
    /// **This is the whole argument of the change, so it is worth stating plainly.** A card
    /// per call is the right price for the unconfined door: `run_command` names a program on
    /// the operator's own list and runs it on their machine, and only they can judge the
    /// arguments. It is the wrong price for a shell inside a box that has no network, no
    /// route to their home directory, and one temporary folder of its own to write -- there
    /// the question "may this run?" has already been answered by the kernel, and asking it
    /// again teaches the operator to approve without reading, which is worse than not asking.
    ///
    /// Three conditions, and all of them are about the box rather than the command: there is
    /// a `script` to run, this machine really confines, and local-only mode is not relying on
    /// a network cut this machine cannot make. Every one of them is re-checked in `call`
    /// before anything runs, so a `true` here is never the only thing standing.
    fn pre_approved(&self, args: &Value, ctx: &ToolContext) -> Option<&'static str> {
        script_of(args)?;
        // A box with a folder of the operator's in it is a different thing from the box this
        // rule was written for, and it goes to them every time. The empty box is the only
        // door that opens by itself, and it stays exactly as narrow as it was.
        if !folders_asked(args, ctx)
            .map(|f| f.is_empty())
            .unwrap_or(false)
        {
            return None;
        }
        box_for_a_script(&crate::code_sandbox::detect())
            .is_ok()
            .then_some("sandbox")
    }

    /// What the operator is shown when a call *is* put to them, which after this change is
    /// the unconfined door. A script still gets a line, because a refusal names the call and
    /// the action log keeps every one of them.
    fn preview(&self, args: &Value) -> String {
        if let Some(script) = script_of(args) {
            // The folders are the whole of what the operator is being asked, so they are
            // named on the card rather than summarised. Read straight from the arguments:
            // `preview` has no context, and a card that said "3 folders" would be asking
            // them to approve a number.
            let mut folders: Vec<String> = Vec::new();
            for (key, how) in [("read", "read"), ("write", "read and write")] {
                for entry in args
                    .get(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(path) = entry.as_str().map(str::trim).filter(|p| !p.is_empty()) {
                        folders.push(format!("{path} ({how})"));
                    }
                }
            }
            if folders.is_empty() {
                return format!("Run in the sandbox: {script}");
            }
            return format!("Run in the sandbox, with {}: {script}", folders.join(", "));
        }
        let program = args.get("program").and_then(Value::as_str).unwrap_or("?");
        let argv: Vec<String> = args
            .get("args")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|v| v.as_str().unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default();
        format!("Run: {program} {}", argv.join(" "))
            .trim_end()
            .to_string()
    }

    /// Both doors at once, or neither, is a malformed request rather than a decision to
    /// make, so it is answered to the model and never shown to the operator.
    fn check(&self, args: &Value, ctx: &ToolContext) -> Result<(), String> {
        let script = script_of(args).is_some();
        let program = args
            .get("program")
            .and_then(Value::as_str)
            .is_some_and(|p| !p.trim().is_empty());
        match (script, program) {
            (true, true) => Err(
                "give either script or program, not both: a shell line runs \
                                 inside the sandbox and a program runs on the machine, and \
                                 they are not the same request"
                    .to_string(),
            ),
            (false, false) => Err("run_command needs either a shell line -- \
                                   {\"script\": \"ls -la | head\"} -- or a program off the \
                                   operator's allowlist: {\"program\": \"uname\", \
                                   \"args\": [\"-a\"]}"
                .to_string()),
            _ => {
                timeout_of(args)?;
                // A script with no box to run in is refused here rather than in `call`,
                // because `check` answers the model and `call` is reached only after the
                // operator has been shown a card. **Driven, by hiding `bwrap` and asking for
                // a shell line:** the call was proposed, the operator was asked to approve
                // something that `script_box` would then refuse, and the model was told to
                // wait for an approval that could never make it run. Failing safe is not the
                // same as failing honestly.
                if script {
                    box_for_a_script(&crate::code_sandbox::detect())?;
                    // Every reason a folder cannot be in the box is answered to the model
                    // here, for the same reason: a path too broad, a path that is not there,
                    // the vault or AETHER1's own data would otherwise be refused in `call`,
                    // which is after the operator has already approved the call.
                    folders_asked(args, ctx)?;
                } else if args.get("read").is_some() || args.get("write").is_some() {
                    return Err(
                        "read and write are folders put into a script's box, and a program                          runs on the machine itself, where it already has whatever the                          operator's account can reach. Drop them, or use script"
                            .to_string(),
                    );
                }
                Ok(())
            }
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let timeout = timeout_of(args)?;
        // The confined door, taken first so the unconfined rules below are never reached by
        // a call that asked for a box.
        if let Some(script) = script_of(args) {
            let asked = folders_asked(args, ctx)?;
            let folder = OwnFolder::make()?;
            let command = script_box(ctx, script, &folder.0, &asked)?;
            // `folder` is held until the report is built: dropping it earlier would take the
            // command's own directory out from under it mid-run.
            let report = spawn_and_report(command, "the script", timeout);
            drop(folder);
            return report.map(Outcome::text);
        }

        let program = string_arg(args, "program")?;

        // The name must match the allowlist exactly -- no paths, so a program cannot be
        // smuggled in as ./curl or /tmp/evil/git.
        if program.contains('/') || program.contains('\\') {
            return Err("name the program, not a path to it".to_string());
        }
        let allowed = command_allowlist(ctx.db);
        if !allowed.iter().any(|a| a == program) {
            return Err(if allowed.is_empty() {
                format!(
                    "{program} is not allowed: the operator has not put any programs on the \
                     command allowlist yet"
                )
            } else {
                format!(
                    "{program} is not on the operator's command allowlist ({})",
                    allowed.join(", ")
                )
            });
        }

        let binary = which::which(program).map_err(|e| format!("cannot find {program}: {e}"))?;
        let argv: Vec<String> = args
            .get("args")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|v| v.as_str().unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default();

        let mut command = crate::paths::quiet_command(&binary);
        command.args(&argv);
        spawn_and_report(command, program, timeout).map(Outcome::text)
    }
}

/// Start a command, read both pipes while it runs, stop it if it outstays its welcome, and
/// say what happened.
///
/// Shared by both of `run_command`'s doors. `label` is what the report and any refusal call
/// it -- the program's name for an argv, "the script" for a shell line -- because "bwrap
/// exited 1" would name the box rather than the thing the operator asked about.
fn spawn_and_report(
    mut command: std::process::Command,
    label: &str,
    timeout: Duration,
) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start {label}: {e}"))?;

    {
        /* Both pipes are drained on their own threads while the child runs. Reading them
        only after it exited meant a program that printed more than a pipe holds -- about
        64 KB, which `ps -ef` on a desktop exceeds -- blocked on its own output, never
        exited, and was killed at the timeout for being slow. `graft_install` already
        reads its child this way and says why. */
        /* Everything is read but only the start is kept: a little over what will be shown,
        so `truncate` below still sees that there was more. Keeping all of it would let a
        program that prints without end grow this process until the timeout. */
        const KEPT: usize = MAX_OUTPUT_BYTES + 1024;
        fn drain<R: std::io::Read + Send + 'static>(
            pipe: Option<R>,
        ) -> std::thread::JoinHandle<Vec<u8>> {
            std::thread::spawn(move || {
                let mut collected = Vec::new();
                let Some(mut pipe) = pipe else {
                    return collected;
                };
                let mut chunk = [0u8; 8192];
                loop {
                    match pipe.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            let room = KEPT.saturating_sub(collected.len());
                            collected.extend_from_slice(&chunk[..n.min(room)]);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                collected
            })
        }
        let out_reader = drain(child.stdout.take());
        let err_reader = drain(child.stderr.take());

        // No wait-with-timeout in std, so poll. A command that outlives the timeout is
        // killed rather than left running unattended.
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() > timeout => {
                    let _ = child.kill();
                    // Reaped, so a stopped command does not stay behind as a zombie.
                    let _ = child.wait();
                    return Err(format!(
                        "{label} was still running after {}s and was stopped",
                        timeout.as_secs()
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => return Err(format!("cannot wait for {label}: {e}")),
            }
        };

        let stdout_bytes = out_reader.join().unwrap_or_default();
        let stderr_bytes = err_reader.join().unwrap_or_default();

        let stdout = truncate(&String::from_utf8_lossy(&stdout_bytes), MAX_OUTPUT_BYTES);
        let stderr = truncate(&String::from_utf8_lossy(&stderr_bytes), MAX_OUTPUT_BYTES);
        let code = status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "killed by signal".to_string());

        let mut report = format!("{label} exited {code}");
        if !stdout.trim().is_empty() {
            report.push_str(&format!("\nstdout:\n{}", stdout.trim_end()));
        }
        if !stderr.trim().is_empty() {
            report.push_str(&format!("\nstderr:\n{}", stderr.trim_end()));
        }

        // Deliberately not reversible: there is no general way to undo an arbitrary
        // program, and pretending otherwise would be worse than saying so.
        Ok(report)
    }
}

/// Whether this machine can build the box a script needs, or the reason it cannot.
///
/// **Two conditions, and the second one is not obvious.** Confinement is the first. The
/// second is that the host will let bubblewrap unshare a network namespace, and a machine can
/// fail that while passing the first -- a container, a CI runner, an AppArmor profile on
/// unprivileged user namespaces -- which is why `Sandbox` carries `can_unshare_net` at all.
/// There, `confines()` is true, so the first cut of this accepted the script and then asked
/// for `Net::None`, which makes bubblewrap attempt the very thing the host refuses: the shell
/// never ran, and the operator got a spawn error instead of an answer. Caught by Codex on
/// #370.
///
/// **And it is refused rather than run with `Net::Unenforced`**, which is what
/// `network_for` hands the Code panel on such a host. That is right there, where the operator
/// started the command and a card was shown. It is wrong here, because "no way out" is the
/// whole of what `pre_approved` is claiming: a box with the host's network, entered with no
/// card, is not a smaller version of this capability, it is a different one.
///
/// Asked from `check` as well as from `script_box`, so a machine that cannot hold the walls
/// up says so to the model and never raises a card for a call that cannot run.
fn box_for_a_script(sandbox: &crate::code_sandbox::Sandbox) -> Result<(), String> {
    if !sandbox.confines() {
        return Err(format!(
            "{} A shell line has no boundary to be inside here; name a program from the \
             operator's allowlist instead.",
            crate::code_sandbox::unconfined_refusal(sandbox)
        ));
    }
    if !sandbox.can_cut_network() {
        return Err(
            "a shell line runs with no network at all, and this host will not let bubblewrap \
             unshare a network namespace, so that box cannot be built here. It is refused \
             rather than run with the machine's network, because running without asking the \
             operator is only defensible while there is no way out. Name a program from \
             their allowlist instead, which is proposed to them."
                .to_string(),
        );
    }
    Ok(())
}

/// The box a `script` runs in, or the reason there is none.
///
/// **The refusal is the important half.** Without a sandbox there is nothing for a shell to
/// be inside, so there is no shell -- it is not quietly downgraded to running on the machine,
/// which is the one outcome that would make the no-approval rule above a lie. The operator's
/// `run-unconfined` switch deliberately does not buy this back either: that switch buys one
/// program at a time off their own list, which is what `program` already is.
///
/// The box itself: the directories a program needs in order to run at all, one folder of its
/// own to write, no network, no model socket, no engine state, no scratch space, and a
/// cleared environment -- `code_sandbox` is the single place all of that is decided and this
/// only chooses among what it offers.
///
/// **`system_only` is true, and the first cut of this had it false.** False is the Code
/// panel's box: `--ro-bind / /`, the whole machine readable, with `$HOME` hidden behind a
/// tmpfs. That is right there, where the operator pointed the thing at their own project on
/// purpose. It is wrong here, and driving it showed why: a script asked for `ls /home/user`
/// and was handed the listing, because the tmpfs covers the home directory AETHER1 itself is
/// running under and nothing else -- the same fault #329 found with a connector, written down
/// in `Access::system_only` as "read-only is not the same as out of reach, and a tool that
/// reads a file can also report what it read". A shell line the companion composes has no
/// mandate over the operator's files; a model that can be steered by a web page should not be
/// able to read `/var`, `/srv` or another account and say what it found.
///
/// That choice is also what pays for `pre_approved`. A box with none of the operator's data
/// and no way out is a thing the kernel can be trusted to hold, so asking per call adds
/// nothing. A wider box would be more useful -- and would have to be proposed every time.
fn script_box(
    _ctx: &ToolContext,
    script: &str,
    folder: &std::path::Path,
    asked: &[Asked],
) -> Result<std::process::Command, String> {
    let sandbox = crate::code_sandbox::detect();
    box_for_a_script(&sandbox)?;
    let mut access = crate::code_sandbox::Access::system_only(true);
    // The folders the operator approved, and only those. `system_only` stays true underneath
    // them, so widening the box is adding the named folders to an empty one rather than
    // taking things away from the whole disk -- the difference being that a path nobody
    // named is absent rather than merely unmentioned.
    access.extra = asked
        .iter()
        .map(|a| crate::code_policy::Mount {
            path: a.path.clone(),
            write: a.write,
        })
        .collect();
    Ok(crate::code_sandbox::command(
        &sandbox,
        "/bin/sh",
        &["-lc".to_string(), script.to_string()],
        folder,
        folder,
        &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::None),
        &access,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::MemoryDb;

    /// A fresh install can ask to run something. The empty list was the safest default and
    /// the wrong one -- it made every request fail identically, which reads as "this cannot
    /// touch the machine" rather than "this needs a setting".
    #[test]
    fn a_fresh_install_starts_with_a_few_programs_allowed() {
        let (db, _dir) = fixture("seed_allowlist");
        assert!(command_allowlist(&db).is_empty(), "nothing before seeding");

        seed_starter_allowlist(&db);
        let list = command_allowlist(&db);
        assert!(!list.is_empty(), "the starter list is in place");
        assert_eq!(list, STARTER_ALLOWLIST.to_vec());
    }

    /// An operator who clears the list means it. A default that comes back on the next
    /// launch is not a default, it is a policy, and it would silently undo a decision made
    /// deliberately in a settings panel.
    #[test]
    fn clearing_the_allowlist_survives_the_next_start() {
        let (db, _dir) = fixture("seed_respects_empty");
        seed_starter_allowlist(&db);
        db.set_setting(ALLOWLIST_SETTING, &json!(Vec::<String>::new()))
            .unwrap();

        seed_starter_allowlist(&db);
        assert!(
            command_allowlist(&db).is_empty(),
            "an empty list the operator chose stays empty"
        );
    }

    /// The rule that makes the starter list defensible, asserted rather than trusted to a
    /// comment: no entry may be a program with a subcommand that changes the machine. The
    /// allowlist matches on name only -- the model picks the arguments -- so one
    /// destructive subcommand makes the whole program destructive.
    #[test]
    fn nothing_on_the_starter_list_can_change_the_machine() {
        const NEVER: &[&str] = &[
            "systemctl",
            "git",
            "docker",
            "pacman",
            "apt",
            "dnf",
            "npm",
            "pip",
            "rm",
            "mv",
            "cp",
            "chmod",
            "chown",
            "kill",
            "mount",
            "ipconfig",
            "netsh",
            "reg",
            "sc",
            "hostname",
            "date",
            "shutdown",
            "reboot",
            "curl",
            "wget",
            "ssh",
            "sudo",
        ];
        for program in STARTER_ALLOWLIST {
            assert!(
                !NEVER.contains(program),
                "{program} has arguments that change the machine and must not ship allowed"
            );
        }
    }

    /// run_command is never pre-approvable, starter list or not. The list grants the right
    /// to ask; it does not grant the right to run.
    #[test]
    fn the_starter_list_does_not_make_run_command_pre_approvable() {
        assert!(!RunCommand.always_allowable());
    }

    fn fixture(name: &str) -> (MemoryDb, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("aether1_mut_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = MemoryDb::open(dir.join("memory.db")).unwrap();
        (db, dir)
    }

    // These tools write to real paths, and the guard resolves against $HOME.
    use crate::tools::fs_guard::with_home;

    /// The properties that pay for not asking the operator, read straight off the argument
    /// list rather than from a machine that may have no bubblewrap. If one of these stops
    /// being true, `pre_approved` is a promise the box no longer keeps.
    #[test]
    fn a_scripts_box_has_no_network_and_none_of_the_operators_files() {
        let folder = std::path::Path::new("/run-here");
        let args = crate::code_sandbox::bwrap_args(
            "/bin/sh",
            &["-lc".to_string(), "echo hi".to_string()],
            folder,
            folder,
            &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::None),
            &crate::code_sandbox::Access::system_only(true),
        );
        let joined = args.join(" ");
        assert!(joined.contains("--unshare-net"), "no way out: {joined}");
        assert!(
            !joined.contains("--ro-bind / /"),
            "the whole disk must not be readable -- that is the Code panel's box, not this \
             one: {joined}"
        );
        assert!(
            !joined.contains("/home"),
            "nothing of the operator's is bound in: {joined}"
        );
        assert!(
            joined.contains("--bind /run-here /run-here"),
            "one folder of its own, writable: {joined}"
        );
        assert!(
            args.ends_with(&[
                "/bin/sh".to_string(),
                "-lc".to_string(),
                "echo hi".to_string()
            ]),
            "a shell line, not an argv: {joined}"
        );
        // `/etc` is bound in whole, because a shell needs it, and on a machine where AETHER1
        // runs as root the readable half of it includes the host's keys. Masked by name.
        for secret in ["/etc/shadow", "/etc/gshadow", "/etc/sudoers"] {
            assert!(
                joined.contains(&format!("--ro-bind-try /dev/null {secret}")),
                "{secret} is not masked in the box: {joined}"
            );
        }
        // Directories are masked with a tmpfs, which cannot create its own mount point under
        // the read-only `/etc`, so one that is not on this machine is left out rather than
        // breaking the box. Assert only about the ones that are here.
        for secret in ["/etc/ssh", "/etc/ssl/private", "/etc/sudoers.d"] {
            if std::path::Path::new(secret).is_dir() {
                assert!(
                    joined.contains(&format!("--tmpfs {secret}")),
                    "{secret} is here and is not masked: {joined}"
                );
            }
        }
    }

    /// What the action log records as the reason a call ran without a card. A sandboxed run
    /// is not a connector decision, and the record saying so was a false attribution rather
    /// than a wrong permission.
    #[test]
    fn the_gate_a_script_passes_is_named_as_the_sandbox() {
        let (db, _dir) = fixture("gate_name");
        let ctx = ToolContext::new(&db);
        let gate = RunCommand.pre_approved(&json!({"script": "echo hi"}), &ctx);
        // On a machine with no bubblewrap there is no gate at all, and `check` refuses.
        if crate::code_sandbox::detect().confines() {
            assert_eq!(gate, Some("sandbox"));
        } else {
            assert_eq!(gate, None, "no box, no standing yes");
        }
    }

    /// Two doors with opposite rules under one name, so a call that asks for both is a
    /// request nobody can honour. Answered to the model: the operator is never shown a card
    /// for a call that was never coherent.
    #[test]
    fn asking_for_both_doors_at_once_is_refused_to_the_model() {
        let (db, _dir) = fixture("both_doors");
        let cx = ToolContext::new(&db);
        let both = RunCommand.check(&json!({"script": "echo a", "program": "uname"}), &cx);
        assert!(both.is_err(), "{both:?}");
        assert!(both.unwrap_err().contains("not both"));

        let neither = RunCommand.check(&json!({}), &cx);
        assert!(neither.is_err(), "{neither:?}");
        // The refusal has to show the shape of both doors, or the model's next attempt is a
        // guess at the one it got wrong.
        let text = neither.unwrap_err();
        assert!(text.contains("script"), "{text}");
        assert!(text.contains("program"), "{text}");
    }

    /// The caller picks the timeout, within a range. An hour is a long build; a day is a
    /// process left running, which is not what a tool call is for.
    #[test]
    fn the_caller_sets_the_timeout_and_cannot_set_a_silly_one() {
        assert_eq!(timeout_of(&json!({})).unwrap(), COMMAND_TIMEOUT);
        assert_eq!(
            timeout_of(&json!({"timeout_s": 5})).unwrap(),
            Duration::from_secs(5)
        );
        assert_eq!(
            timeout_of(&json!({"timeout_s": MAX_COMMAND_TIMEOUT.as_secs()})).unwrap(),
            MAX_COMMAND_TIMEOUT
        );
        for silly in [json!(0), json!(86_400), json!("ten"), json!(-5)] {
            assert!(
                timeout_of(&json!({"timeout_s": silly})).is_err(),
                "{silly} should be refused"
            );
        }
    }

    /// The operator's rule for the wider box, in his words: "if a log needs to be read and a
    /// user grants access to root then that means find the logs in root and grant only that
    /// access." A top-level area is refused and the thing inside it is not, so the grant he
    /// gives on the card is for what the work needs rather than for where it lives.
    #[test]
    fn an_area_of_the_machine_is_refused_and_a_place_in_it_is_not() {
        let (db, _dir) = fixture("breadth");
        let cx = ToolContext::new(&db);
        for area in ["/", "/etc", "/var", "/usr"] {
            let refused = RunCommand.check(&json!({"script": "ls", "read": [area]}), &cx);
            let why = refused.expect_err(&format!("{area} is an area, not a thing"));
            assert!(
                why.contains("Name") || why.contains("name"),
                "the refusal has to say what to ask for instead: {why}"
            );
        }
        // Two deep is specific enough to be a question the operator can answer. Kept out of
        // the fixture directory, which is where this test's database lives and so is one of
        // the two places no card can grant.
        let dir = std::env::temp_dir().join(format!("breadth-logs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(RunCommand
            .check(
                &json!({"script": "ls", "read": [dir.to_string_lossy()]}),
                &cx
            )
            .is_ok());
    }

    /// Asked for before the card exists, so the model is told and the operator is never
    /// shown a folder that would then be refused -- the same rule the box's absence follows.
    #[test]
    fn a_folder_that_is_not_there_is_answered_to_the_model() {
        let (db, _dir) = fixture("missing_folder");
        let cx = ToolContext::new(&db);
        let why = RunCommand
            .check(
                &json!({"script": "ls", "read": ["/var/log/nothing-of-this-name"]}),
                &cx,
            )
            .expect_err("a path that is not on the machine cannot be put in a box");
        assert!(why.contains("not something this machine has"), "{why}");
    }

    /// The two places no card can grant. The vault's seal is the operator's answer to
    /// something having quietly appended to a note, and AETHER1's own directory holds the
    /// ledger and keys that seal depends on, so a shell in either is a way around it.
    #[test]
    fn the_vault_and_aether1s_own_data_cannot_be_put_in_a_box() {
        let (db, dir) = fixture("off_limits");
        // Pointed somewhere of its own, so the test never touches the vault of whoever is
        // running it.
        let vault = dir.join("TheVault");
        std::fs::create_dir_all(&vault).unwrap();
        db.set_setting("vault_path", &json!(vault.to_string_lossy()))
            .unwrap();
        let cx = ToolContext::new(&db);
        assert_eq!(crate::vault::vault_path(&db), vault);
        let why = RunCommand
            .check(
                &json!({"script": "ls", "read": [vault.to_string_lossy()]}),
                &cx,
            )
            .expect_err("the vault is read with the note tools, where the seal is checked");
        assert!(why.contains("seal"), "{why}");

        let state = dir.join("sub");
        std::fs::create_dir_all(&state).unwrap();
        let why = RunCommand
            .check(
                &json!({"script": "ls", "read": [state.to_string_lossy()]}),
                &cx,
            )
            .expect_err("AETHER1's own state is not a folder a script may read");
        assert!(why.contains("ledger"), "{why}");
    }

    /// What pays for not asking is the box having nothing of the operator's in it, so a call
    /// that asks for one of their folders is a card every time -- and the empty box is left
    /// exactly as it was.
    #[test]
    fn a_box_with_their_folders_in_it_is_never_pre_approved() {
        let (db, dir) = fixture("widened_is_asked");
        let cx = ToolContext::new(&db);
        let folder = dir.join("work").join("notes");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(
            RunCommand.pre_approved(
                &json!({"script": "wc -l *", "read": [folder.to_string_lossy()]}),
                &cx
            ),
            None,
            "a folder of theirs in the box is theirs to allow"
        );
        if crate::code_sandbox::detect().confines() {
            assert_eq!(
                RunCommand.pre_approved(&json!({"script": "wc -l *"}), &cx),
                Some("sandbox"),
                "the empty box is unchanged"
            );
        }
    }

    /// The card has to name each folder, because the folders are the whole of what is being
    /// asked. A card that said "3 folders" would be asking the operator to approve a number.
    #[test]
    fn the_card_names_every_folder_and_says_which_can_be_changed() {
        let card = RunCommand.preview(&json!({
            "script": "grep -c error *.log",
            "read": ["/var/log"],
            "write": ["/srv/out"],
        }));
        assert!(card.contains("/var/log (read)"), "{card}");
        assert!(card.contains("/srv/out (read and write)"), "{card}");
        assert!(card.contains("grep -c error"), "{card}");
    }

    /// Only the box has folders put into it; the unconfined door runs as the operator and
    /// already reaches whatever their account can. Naming both is a muddle, not a request.
    #[test]
    fn folders_cannot_be_asked_for_on_the_unconfined_door() {
        let (db, _dir) = fixture("program_folders");
        let cx = ToolContext::new(&db);
        let why = RunCommand
            .check(
                &json!({"program": "uname", "args": ["-a"], "read": ["/var/log"]}),
                &cx,
            )
            .expect_err("a program does not run in a box");
        assert!(why.contains("script"), "{why}");
    }

    /// The approved folders, and nothing else: `system_only` stays underneath them, so the
    /// box is an empty one with named folders added rather than the whole disk with things
    /// taken away. Read and write stay different answers all the way down to the mount.
    #[test]
    fn only_the_named_folders_are_mounted_and_write_is_separate_from_read() {
        let args = crate::code_sandbox::bwrap_args(
            "/bin/sh",
            &["-lc".to_string(), "true".to_string()],
            std::path::Path::new("/run-here"),
            std::path::Path::new("/run-here"),
            &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::None),
            &crate::code_sandbox::Access {
                extra: vec![
                    crate::code_policy::Mount {
                        path: std::path::PathBuf::from("/var/log"),
                        write: false,
                    },
                    crate::code_policy::Mount {
                        path: std::path::PathBuf::from("/srv/out"),
                        write: true,
                    },
                ],
                ..crate::code_sandbox::Access::system_only(true)
            },
        );
        let joined = args.join(" ");
        assert!(
            joined.contains("--ro-bind-try /var/log /var/log"),
            "{joined}"
        );
        assert!(joined.contains("--bind-try /srv/out /srv/out"), "{joined}");
        assert!(
            !joined.contains("--ro-bind / /"),
            "widening is adding folders to an empty box, not opening the disk: {joined}"
        );
        assert!(
            joined.contains("--unshare-net"),
            "a box with their files in it still has no way out: {joined}"
        );
    }

    /// The unconfined door is untouched by all of this: still the allowlist, still a card
    /// every time. The change adds a second door; it does not widen the first.
    #[test]
    fn the_program_door_still_cannot_be_pre_approved() {
        let (db, _dir) = fixture("program_door");
        assert!(
            !RunCommand.always_allowable(),
            "a standing yes to the tool as a whole is still not on offer"
        );
        let ctx = ToolContext::new(&db);
        assert!(
            RunCommand
                .pre_approved(&json!({"program": "uname", "args": ["-a"]}), &ctx)
                .is_none(),
            "naming a program is still a decision for the operator"
        );
    }

    #[test]
    fn writing_a_new_file_can_be_undone_by_removing_it() {
        let (db, dir) = fixture("write_new");
        with_home(&dir, || {
            let ctx = ToolContext::new(&db);
            let target = dir.join("note.md");
            let args = json!({"path": target.to_str().unwrap(), "content": "hello"});

            let outcome = WriteFile.call(&args, &ctx).unwrap();
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "hello");

            let undo = outcome.undo.expect("a write records how to undo itself");
            WriteFile.undo(&undo, &ctx).unwrap();
            assert!(!target.exists(), "undoing a creation removes the file");
        });
    }

    #[test]
    fn writing_into_missing_folders_creates_and_undoes_them_safely() {
        let (db, dir) = fixture("write_nested");
        with_home(&dir, || {
            let ctx = ToolContext::new(&db);
            let target = dir.join("site/assets/index.html");
            let args = json!({"path": target.to_str().unwrap(), "content": "<h1>hi</h1>"});

            assert!(WriteFile
                .preview(&args)
                .contains("creating 2 missing folder(s)"));
            let outcome = WriteFile.call(&args, &ctx).unwrap();
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "<h1>hi</h1>");

            let undo = outcome.undo.expect("a write records how to undo itself");
            WriteFile.undo(&undo, &ctx).unwrap();
            assert!(!target.exists());
            assert!(!dir.join("site/assets").exists());
            assert!(!dir.join("site").exists());

            // Non-empty directory created during the write must survive undo.
            let outcome = WriteFile.call(&args, &ctx).unwrap();
            std::fs::write(dir.join("site/keep.txt"), "keep").unwrap();
            WriteFile.undo(&outcome.undo.unwrap(), &ctx).unwrap();
            assert!(!target.exists());
            assert!(!dir.join("site/assets").exists());
            assert!(dir.join("site/keep.txt").exists());

            let autostart = dir.join(".config/autostart/foo.desktop");
            assert!(WriteFile
                .asks_every_time(&json!({"path": autostart.to_str().unwrap()}))
                .is_some());
        });
    }

    #[test]
    fn overwriting_keeps_the_previous_contents_and_restores_them() {
        let (db, dir) = fixture("write_over");
        with_home(&dir, || {
            let ctx = ToolContext::new(&db);
            let target = dir.join("note.md");
            std::fs::write(&target, "original").unwrap();

            let outcome = WriteFile
                .call(
                    &json!({"path": target.to_str().unwrap(), "content": "replacement"}),
                    &ctx,
                )
                .unwrap();
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "replacement");

            WriteFile.undo(&outcome.undo.unwrap(), &ctx).unwrap();
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "original");
        });
    }

    #[test]
    fn a_binary_file_is_not_overwritten_because_it_could_not_be_restored() {
        let (db, dir) = fixture("write_binary");
        with_home(&dir, || {
            let ctx = ToolContext::new(&db);
            let target = dir.join("blob.bin");
            std::fs::write(&target, [0xff, 0xfe, 0x00, 0x01]).unwrap();

            let err = WriteFile
                .call(
                    &json!({"path": target.to_str().unwrap(), "content": "text"}),
                    &ctx,
                )
                .unwrap_err();
            assert!(err.contains("cannot be restored"), "{err}");
            assert_eq!(
                std::fs::read(&target).unwrap(),
                vec![0xff, 0xfe, 0x00, 0x01]
            );
        });
    }

    #[test]
    fn a_setting_change_restores_its_previous_value() {
        let (db, _dir) = fixture("setting");
        let ctx = ToolContext::new(&db);
        db.set_setting("agent_name", &json!("HALCY")).unwrap();

        let outcome = SetSetting
            .call(&json!({"key": "agent_name", "value": "ARIA"}), &ctx)
            .unwrap();
        assert_eq!(db.get_setting_string("agent_name", ""), "ARIA");

        SetSetting.undo(&outcome.undo.unwrap(), &ctx).unwrap();
        assert_eq!(db.get_setting_string("agent_name", ""), "HALCY");
    }

    #[test]
    fn undoing_a_setting_that_did_not_exist_clears_it() {
        let (db, _dir) = fixture("setting_new");
        let ctx = ToolContext::new(&db);

        let outcome = SetSetting
            .call(&json!({"key": "color_theme", "value": "amber"}), &ctx)
            .unwrap();
        SetSetting.undo(&outcome.undo.unwrap(), &ctx).unwrap();
        assert_eq!(db.get_setting_string("color_theme", "unset"), "unset");
    }

    #[test]
    fn the_companion_cannot_widen_its_own_permissions() {
        let (db, _dir) = fixture("permissions");
        let ctx = ToolContext::new(&db);
        for key in [
            "tools_enabled",
            "tool_always_allow",
            // Clearing this one would let her decide she no longer needs a person at the
            // machine -- the whole of what the mark is for, undone from inside.
            "tool_press_only",
            "command_allowlist",
            "llm_api_key",
        ] {
            let err = SetSetting
                .call(&json!({"key": key, "value": true}), &ctx)
                .unwrap_err();
            assert!(
                err.contains("not a setting"),
                "{key} must be unreachable: {err}"
            );
        }
    }

    #[test]
    fn a_command_not_on_the_allowlist_does_not_run() {
        let (db, _dir) = fixture("cmd_denied");
        let ctx = ToolContext::new(&db);

        let err = RunCommand
            .call(&json!({"program": "echo", "args": ["hi"]}), &ctx)
            .unwrap_err();
        assert!(err.contains("not put any programs"), "{err}");
    }

    #[test]
    fn a_program_cannot_be_smuggled_in_as_a_path() {
        let (db, _dir) = fixture("cmd_path");
        let ctx = ToolContext::new(&db);
        db.set_setting(ALLOWLIST_SETTING, &json!(["echo"])).unwrap();

        let err = RunCommand
            .call(&json!({"program": "/tmp/echo"}), &ctx)
            .unwrap_err();
        assert!(err.contains("name the program"), "{err}");
    }

    #[test]
    fn an_allowed_command_runs_and_reports_its_output() {
        let (db, _dir) = fixture("cmd_runs");
        let ctx = ToolContext::new(&db);
        db.set_setting(ALLOWLIST_SETTING, &json!(["echo"])).unwrap();

        let outcome = RunCommand
            .call(
                &json!({"program": "echo", "args": ["systems", "nominal"]}),
                &ctx,
            )
            .unwrap();
        assert!(
            outcome.result.contains("systems nominal"),
            "{}",
            outcome.result
        );
        assert!(outcome.result.contains("exited 0"), "{}", outcome.result);
        assert!(
            outcome.undo.is_none(),
            "running a program is not reversible and must not claim to be"
        );
    }

    #[test]
    fn a_command_that_prints_more_than_a_pipe_holds_still_finishes() {
        // Well over the 64 KB a pipe buffers. Unread, the program blocks on its own output
        // and looks hung until the timeout kills it.
        let (db, _dir) = fixture("cmd_loud");
        let ctx = ToolContext::new(&db);
        db.set_setting(ALLOWLIST_SETTING, &json!(["seq"])).unwrap();

        let started = std::time::Instant::now();
        let outcome = RunCommand
            .call(&json!({"program": "seq", "args": ["1", "200000"]}), &ctx)
            .unwrap();
        assert!(outcome.result.contains("exited 0"), "{}", outcome.result);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "it should end when the program does, not at the timeout"
        );
    }

    #[test]
    fn arguments_are_not_a_shell_command_line() {
        let (db, _dir) = fixture("cmd_noshell");
        let ctx = ToolContext::new(&db);
        db.set_setting(ALLOWLIST_SETTING, &json!(["echo"])).unwrap();

        // With a shell this would create a file; without one it is just text to echo.
        let outcome = RunCommand
            .call(
                &json!({"program": "echo", "args": ["hi", ">", "/tmp/aether1_should_not_exist"]}),
                &ctx,
            )
            .unwrap();
        assert!(
            outcome.result.contains('>'),
            "the > was passed through as text"
        );
        assert!(!std::path::Path::new("/tmp/aether1_should_not_exist").exists());
    }
}

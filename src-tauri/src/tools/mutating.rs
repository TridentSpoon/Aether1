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
        match fs_guard::resolve_writable(path) {
            Ok(resolved) if resolved.exists() => {
                format!("Replace {} with {bytes} bytes", resolved.display())
            }
            Ok(resolved) => format!("Create {} ({bytes} bytes)", resolved.display()),
            Err(_) => format!("Write {bytes} bytes to {path} (which Aether1 will refuse)"),
        }
    }

    fn asks_every_time(&self, args: &Value) -> Option<&'static str> {
        let path = args.get("path").and_then(Value::as_str)?;
        fs_guard::runs_later(&fs_guard::resolve_writable(path).ok()?)
    }

    fn call(&self, args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
        let path = fs_guard::resolve_writable(string_arg(args, "path")?)?;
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

        std::fs::write(&path, content)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;

        let undo = match &previous {
            Some(text) => json!({"path": path.to_string_lossy(), "previous": text}),
            None => json!({"path": path.to_string_lossy(), "created": true}),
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
/// what the companion may do.** `tools_enabled`, `tool_always_allow`, `command_allowlist`,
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

pub struct RunCommand;

impl Tool for RunCommand {
    fn name(&self) -> &'static str {
        "run_command"
    }

    fn description(&self) -> &'static str {
        "Run something, one of two ways. `script` is a shell line run inside the sandbox, where pipes, redirects, globs and tools like awk, jq and python3 work: use it to compute, convert and process text. It has the system's programs and a temporary folder of its own to write, no network, and none of the operator's files, so it cannot read or change their data and needs no approval. `program` plus `args` runs one program off the operator's allowlist on the machine itself, with no shell, and is proposed to them every time: use it for anything about this machine -- its disks, memory, hardware or processes -- because inside the box those questions answer about the box. Give one or the other. Set timeout_s if the default 120 seconds is wrong. Cannot be undone."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "script": {
                    "type": "string",
                    "description": "A shell line, run by `sh -lc` inside the sandbox. It starts in an empty folder of its own and cannot see the operator's files, so pass the data in the line itself. Not for questions about this machine -- inside the box those answer about the box."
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
    fn pre_approved(&self, args: &Value, _ctx: &ToolContext) -> Option<&'static str> {
        script_of(args)?;
        box_for_a_script(&crate::code_sandbox::detect())
            .is_ok()
            .then_some("sandbox")
    }

    /// What the operator is shown when a call *is* put to them, which after this change is
    /// the unconfined door. A script still gets a line, because a refusal names the call and
    /// the action log keeps every one of them.
    fn preview(&self, args: &Value) -> String {
        if let Some(script) = script_of(args) {
            return format!("Run in the sandbox: {script}");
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
    fn check(&self, args: &Value) -> Result<(), String> {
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
            let folder = OwnFolder::make()?;
            let command = script_box(ctx, script, &folder.0)?;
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
) -> Result<std::process::Command, String> {
    let sandbox = crate::code_sandbox::detect();
    box_for_a_script(&sandbox)?;
    let access = crate::code_sandbox::Access::system_only(true);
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
        let both = RunCommand.check(&json!({"script": "echo a", "program": "uname"}));
        assert!(both.is_err(), "{both:?}");
        assert!(both.unwrap_err().contains("not both"));

        let neither = RunCommand.check(&json!({}));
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

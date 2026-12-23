// Headless command-line entry points: `aether1 prompt`, `aether1 status`, `aether1 say`.
//
// The point of these is reachability -- the companion should be usable from a terminal, a
// script, or a keybinding without opening the HUD first. They're deliberately thin: each
// one builds the same engine main() would (build_llm_engine) and calls the same
// commands::* function the Tauri command and the axum route both call, so a CLI invocation
// and a chat message go down one code path and share one conversation history.
//
// Parsing is hand-rolled rather than pulling in a CLI crate: there are three subcommands
// and a handful of flags, and main() already had to sniff argv for --serve before
// tauri::Builder is constructed.

use std::io::{IsTerminal, Read};
use std::path::Path;

use crate::commands;
use crate::llm::{Telemetry, DEFAULT_VOICE};

/// mp3 players tried in order, with the flags that make each one exit after playing
/// without opening a window. `paplay`/`aplay` are deliberately absent: generate_speech
/// writes mp3 (see llm/tts.rs) and neither decodes it.
const PLAYERS: &[(&str, &[&str])] = &[
    ("mpv", &["--no-video", "--really-quiet"]),
    ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
    ("mpg123", &["-q"]),
    ("cvlc", &["--intf", "dummy", "--play-and-exit"]),
    ("afplay", &[]),
];

/// The command name the help text is written with. Printed as whatever name this copy was
/// actually invoked by, so a copy installed as `aurora1` tells its operator to type
/// `aurora1` -- see `invoked_as`. Written out as one name here so that the sixty lines below
/// stay readable.
const USAGE_COMMAND: &str = "aether1";

const USAGE: &str = "\
AURORA1 -- cybernetic AI companion

USAGE:
    aether1                        Launch the desktop app (tray + HUD)
    aether1 prompt [TEXT]          Ask the companion; prints the reply to stdout
    aether1 status                 Print a system diagnostic report
    aether1 say [TEXT]             Speak text in the companion's voice
    aether1 show | toggle          Summon (or dismiss) the HUD of a running instance
    aether1 type-answer            Type the last answer into the focused text box
    aether1 ask                    Open the Ask window on whatever you last copied
    aether1 face                   Put the avatar fullscreen on a spare screen -- just the
                                   face and what it is doing (Esc closes it)
    aether1 --serve                Run headless as an HTTP/WebSocket server, reachable
                                   from this machine only
    aether1 --serve --lan          Also announce on the LAN (mDNS) and accept connections
                                   from your network, gated by a one-time pairing phrase
    aether1 pair                   Generate a new --lan pairing phrase, unpairing every
                                   device that paired with the old one
    aether1 devices                List the devices paired with this machine
    aether1 revoke <ID>            Take one device's access away, leaving the rest alone
    aether1 revoke all             Take every device's access away, keeping the phrase
    aether1 crashes                List the crashes AETHER1 has seen on this machine
    aether1 doctor                 Check AETHER1 itself -- every part of it, and what is
                                   wrong with the ones that are not working
    aether1 doctor --fix           Also offer the repairs it knows how to make, asking
                                   before each one
    aether1 models                 Show which local model each speciality runs on
    aether1 models <NAME> <MODEL>  Point one speciality at a model (`clear` to unset)
    aether1 reasoning              Show whether the model is asked to think, and how hard
    aether1 reasoning <LEVEL>      off | auto | low | medium | high
    aether1 tune                   Which of AETHER1's own prompts can be scored against
                                   cases with known answers, and how the current wording did
    aether1 tune <NAME>            Score the wording in force, and print the cases it fails
    aether1 tune <NAME> run        One round: score it, ask a local model to reword it, and
                                   keep the new wording only if it scores better
    aether1 tune <NAME> revert     Put the wording AETHER1 shipped with back in force
    aether1 flow                   Show whether the avatar follows the question (STATIC or
                                   FLOW), and which line it can move within
    aether1 flow on|off            Turn that on or off
    aether1 flow line <NAME>       Pick a whole line instead of one avatar, so the question
                                   goes to whichever of its nodes owns it (`clear` to release)
    aether1 words                  Show how this machine says the words the voice gets wrong
    aether1 words <WORD> <SAID>    Say one word differently (the rest of the line is how it
                                   sounds, so quotes are optional)
    aether1 words drop <WORD>      Take one off the list
    aether1 signin                 Sign in to GitHub, so this copy can see new releases.
                                   Shows a code to type in at github.com; nothing else
    aether1 signout                Forget that sign-in
    aether1 update                 What version is out, and download it when one is
    aether1 verify <FILE>          Check a bundle's signature against the key built into
                                   this copy -- for one that arrived by hand
    aether1 installs               List every copy of AETHER1 this machine has on it
    aether1 installs remove <ID>   Remove one of them, by the id the list prints
    aether1 installs remove old    Remove every copy older than the one you are running
    aether1 code                   What this machine still needs before it can write code
                                   offline, and the commands to set it up
    aether1 code ask <question>    Ask the coding model something, in whichever piece of
                                   work the HUD's Aether Code tab has open
                                   (`--task <id>` before the question picks another)
    aether1 code tasks             The pieces of work Aether Code has on, and which one a
                                   question with no --task goes to
    aether1 code conventions       Print the house rules for a coding model to follow;
                                   redirect it into an AGENTS.md at the top of your project
    aether1 doctor --heal          Make every repair AETHER1 can make to itself, without
                                   asking about each one. Never anything needing root.
    aether1 code perms             What AETHER CODE is allowed to do: read the system,
                                   the GitHub CLI, the internet, and -- off until you say
                                   otherwise -- edit and run inside one project folder
    aether1 code perms <n> on|off  Turn one of those on or off
    aether1 code effective         What will actually happen, and which answer decided it
    aether1 code brain             Whether an agent in the sandbox can reach your model,
                                   answered by building a real box and trying it
    aether1 code do <task>         Give the coding engine a task; it works in the sandbox,
                                   on your model, and remembers between runs
                                   (`--session <id>` carries one on)
    aether1 code workspace [path]  The project folder it may change; prints the current one
    aether1 code level [name]      How much this project is trusted with; prints all four
    aether1 code share <folder>    Let it read one folder beyond the project
    aether1 code share-write <folder>   ...and write it (the agent level only)
    aether1 code unshare <folder>  Take one back
    aether1 code net               What the sandbox may reach, and what it has asked for
    aether1 code net-allow <domain>   Let it reach one more
    aether1 code checkpoints       Every point AETHER CODE's work can be put back to
    aether1 code revert [which]    Put the project folder back to one of them
    aether1 code run-network on|off   Let commands reach the network from inside the sandbox
    aether1 code run-unconfined on|off  Run commands on a machine with no sandbox anyway
    aether1 code run-allow <prog>  Let it run that program in the project folder
    aether1 code run-deny <prog>   Take that program back off the list
    aether1 discover               List other AETHER1 instances announcing themselves on
                                   the LAN (default: listens 3 seconds, then stops)
    aether1 announce               Announce this machine on the LAN for testing `discover`
                                   without starting the full server (Ctrl+C to stop)

OPTIONS:
    prompt --session <ID>          Conversation to continue (default: \"default\",
                                   the same history the HUD shows)
    status --json                  Emit the raw telemetry JSON instead of a report
    doctor --fix                   Offer each repair in turn. Nothing is changed without a
                                   typed y, and a repair that needs root is never run by
                                   AETHER1 at all -- it is handed to you as the command
    doctor --json                  The recorded observation and the verdicts, as JSON
    doctor --report [FILE]         Write the observation and the verdicts where you can read
                                   them and paste them into a bug report. Sends nothing
    doctor --replay <FILE>         Judge an observation recorded on another machine, which is
                                   how a fault seen once becomes a test
    say --voice <NAME>             Override the configured voice
    say --no-play                  Synthesize only; print the audio file path
    --serve --lan                  The pairing phrase is shown once, the first time you run
                                   this; run `aether1 pair` anytime for a new one. Without
                                   the matching token, a request over the network gets
                                   nothing -- no conversation, no tools, nothing to approve.
    discover --timeout <SECS>      How long to listen for (default: 3)
    announce --name <NAME>         Instance name other machines will see (default: this
                                   machine's hostname)
    announce --port <PORT>         Port to announce (default: 8378, --serve's own port)
    -h, --help                     Show this help
    -V, --version                  Show the version

TEXT may be omitted for `prompt` and `say` when it is piped in on stdin:
    echo \"what is eating my RAM\" | aether1 prompt

`type-answer` needs \"Type answers into other applications\" switched on in Settings, and the
display server's permission: X11 and Windows allow it, and on Wayland only the compositors
with the virtual-keyboard protocol (Sway, Hyprland, river) do.

The HUD toggle is also bound to a global hotkey (Super+Shift+A by default, changeable in
Settings). On Wayland, where an application can't grab keys system-wide, bind your
compositor's keybinding to `aether1 toggle` instead.
";

/// The name this copy of the app was launched by, for the help text and error messages.
///
/// **The rename gives this project two command names**: `aurora1`, the companion the operator
/// talks to, and `aether1`, the one behind the curtain. Both are this same binary, so a help
/// text with one of them written into it is wrong half the time -- it tells somebody who typed
/// `aurora1 --help` to go and run a command that may not be on their PATH at all. Reading
/// argv[0] instead costs nothing and is right whichever name is in use, before either of them
/// moves.
///
/// Only the names this project ships are accepted. A binary the operator renamed to something
/// of their own, or run straight out of `target/release`, falls back to the written-out name
/// rather than printing a usage block full of whatever they called the file.
fn invoked_as() -> &'static str {
    std::env::current_exe()
        .ok()
        .and_then(|exe| {
            let stem = exe.file_stem()?.to_string_lossy().to_ascii_lowercase();
            crate::installs::BINARY_NAMES
                .into_iter()
                .find(|name| *name == stem)
        })
        .unwrap_or(USAGE_COMMAND)
}

/// The help text, with the command name it was invoked by.
fn usage() -> String {
    let name = invoked_as();
    let text = USAGE.trim_end();
    if name == USAGE_COMMAND {
        return text.to_string();
    }
    text.replace(USAGE_COMMAND, name)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Invocation {
    /// No recognized subcommand: launch the desktop app, as before.
    App,
    /// `show` / `toggle`: reaches an already-running instance through the single-instance
    /// plugin, which is why this goes down the same path as App rather than being handled
    /// here -- with no instance running, it simply starts one.
    Window {
        toggle: bool,
    },
    /// `devices`: what has paired with this machine over --lan.
    Devices,
    /// `revoke <id>`: one device's access, taken away without disturbing the others.
    /// `revoke all` takes every device's, leaving the phrase itself alone.
    Revoke {
        id: String,
    },
    /// `crashes`: what has died on this machine recently, asked for rather than announced.
    Crashes,
    /// `doctor`: whether AETHER1 itself is working, and the repairs it is allowed to make to
    /// the machine underneath it. A verb of its own rather than another `status` flag,
    /// because `status` is about the computer and this is about the app -- conflating them is
    /// what left the app with no way to say it was broken. See doctor.rs.
    Doctor {
        /// Offer the repairs. Each one is still asked about individually at the moment of
        /// acting; this flag only decides whether they are offered at all.
        fix: bool,
        /// Make every repair AETHER1 can make, without asking about each one. Typing this
        /// is the go-ahead for the pass -- see `doctor::attend`.
        heal: bool,
        json: bool,
        /// Where to write the pasteable report. `Some(None)` is --report with no path, which
        /// picks one under the temp directory and prints it.
        report: Option<Option<String>>,
        /// An observation recorded elsewhere, judged instead of this machine.
        replay: Option<String>,
    },
    /// `code`: the coding wizard, printed. `code conventions` prints the house rules
    /// instead, so they can be redirected into a project's AGENTS.md in one line rather
    /// than copied out of a panel.
    Code {
        conventions: bool,
        /// A question for the coding model, when there is one. The same conversation the
        /// HUD's Aether Code tab keeps, so a question asked here is remembered there.
        ask: Option<String>,
        /// Which piece of work the question belongs to. `None` means whichever the HUD has
        /// in focus, so a question typed at a terminal lands in the task being looked at.
        task: Option<String>,
    },
    /// `code tasks`: the pieces of work AETHER CODE has on, and what is in focus.
    CodeTasks,
    /// `code perms`: what AETHER CODE is allowed to look at, and with two arguments, the
    /// setting of one. See code_perms.rs for why there is no write permission to set.
    CodePerms {
        /// Which one, when the operator is changing it rather than reading the list.
        grant: Option<String>,
        on: Option<bool>,
    },
    /// `code effective`: what AETHER CODE will actually do, and which answer decided it.
    /// Reads only -- see code_effective.rs for why the switches cannot answer this on their
    /// own.
    CodeEffective,
    /// `code brain`: whether a coding agent in the sandbox can reach AETHER1's own model
    /// server, answered by actually trying it.
    CodeBrain,
    /// `code do <task>`: give the engine a task and let it work in the sandbox.
    CodeDo {
        task: String,
        /// `--session <id>`, to carry on an earlier one rather than start fresh.
        session: Option<String>,
    },
    /// `code workspace`: the project folder AETHER CODE may change, printed or set.
    CodeWorkspace {
        path: Option<String>,
    },
    /// `--net-relay`: Aether1 running inside the sandbox, bridging loopback to each socket
    /// it was given and then running the real command. Never typed by a person.
    NetRelay {
        /// The proxy socket, which decides per host. Absent when the network is off.
        net_socket: Option<String>,
        /// The model socket, which goes to one address. Absent unless the caller asked for
        /// AETHER1's own model server to be reachable from the box.
        model_socket: Option<String>,
        argv: Vec<String>,
    },
    /// `--read-pdf <path>`: AETHER1 re-entering itself to parse one PDF and print its
    /// pages as JSON. Never typed by a person; see `tools::document::pdf_pages_in_child`
    /// for why the parsing happens in a child at all.
    ReadPdf {
        path: String,
    },
    /// `code level`: how much this project is trusted with, printed or set.
    CodeLevel {
        level: Option<String>,
    },
    /// `code share`: the folders beyond the project the sandbox may see.
    CodeShare {
        path: Option<String>,
        /// True for `share-write <path>`, which asks for a writable folder.
        write: bool,
        /// True for `unshare <path>`.
        remove: bool,
    },
    /// `code net`: what the sandbox may reach, and `code net-allow <domain>` to add one.
    CodeNet {
        allow: Option<String>,
    },
    /// `code checkpoints` / `code revert`: the way back from autonomous work.
    CodeCheckpoints {
        /// True for `revert`, which puts the working tree back.
        revert: bool,
        /// Which checkpoint, when the operator names one rather than taking the newest.
        which: Option<String>,
    },
    /// `code run-network` / `code run-unconfined`: the two switches around the sandbox
    /// commands are spawned in. Printed with no argument, set with `on`/`off`.
    CodeSandbox {
        /// Which switch: the network inside the box, or running with no box at all.
        unconfined: bool,
        on: Option<bool>,
    },
    /// `code run-allow`: the programs it may run inside that folder, printed or added to.
    CodeRunAllow {
        program: Option<String>,
        /// True for `run-allow <p>`, false for `run-deny <p>`.
        add: bool,
    },
    /// `models`: which local model each speciality runs on, and with two arguments, the
    /// setting of one. See llm/routing.rs for why the key is the speciality.
    Models {
        persona: Option<String>,
        model: Option<String>,
    },
    /// `reasoning`: how much of its own thinking the model is asked to do, and to show.
    /// See `llm::providers::Reasoning` for what each level actually sends.
    Reasoning {
        level: Option<String>,
    },
    /// `tune`: scores one of AETHER1's own prompts against cases with known answers, and
    /// optionally runs a round of rewriting. See llm/tuning.rs -- and note that `run` is
    /// dozens of local generations, which is why it is a word somebody types rather than
    /// anything that happens on a timer.
    Tune {
        /// Which prompt. None lists them.
        adapter: Option<String>,
        /// `run` -- propose a rewrite and keep it if it scores better.
        run: bool,
        /// `revert` -- put the shipped wording back.
        revert: bool,
        /// How many rounds, for `run`. Each one is a full pass over the cases twice.
        rounds: usize,
    },
    /// `flow`: STATIC keeps the avatar the operator picked on every question; FLOW lets the
    /// specialist inside that avatar's own line take the ones that are its own. See
    /// llm/flow.rs for the rule that decides, and why a missed hand-off is the cheap
    /// mistake and a wrong one is not.
    Flow {
        state: Option<String>,
        /// `flow line <NAME>`: pick a whole cast rather than one of its members, so the
        /// question goes to whichever node of that line owns it. `clear` releases it.
        line: Option<String>,
    },
    /// `words`: the pronunciation list. With no arguments it prints it; with a word and a
    /// respelling it adds or replaces one; `drop <WORD>` removes one.
    Words {
        word: Option<String>,
        said_as: Option<String>,
        drop: bool,
    },
    /// `signin`: the GitHub device flow, in a terminal. Prints the code, waits for it to be
    /// approved in a browser, and keeps the token in the OS keychain. See github_auth.rs for
    /// why the app signs the operator in rather than carrying a credential of its own.
    SignIn,
    /// `signout`: forget the token, both places it could be.
    SignOut,
    /// `update`: what is published against what is running, and -- with `download` -- fetching
    /// the signed bundle. Never installs it: see releases.rs.
    Update {
        download: bool,
    },
    /// `verify <file>`: a bundle that arrived some other way -- a USB stick, a mirror, a
    /// download that was resumed by hand -- checked against the compiled-in public key. The
    /// second question releases.rs exists to ask: authentication proves who may download, a
    /// signature proves what was downloaded.
    Verify {
        path: String,
    },
    /// `installs`: every copy of AETHER1 on this machine, and taking the stale ones away.
    /// `remove` is None for a plain listing, or the id of one copy -- or the word `old`,
    /// meaning every copy that is behind the one running.
    Installs {
        remove: Option<String>,
    },
    /// `face`: the fullscreen avatar on a spare screen. Like `show`/`toggle` this reaches an
    /// already-running instance through the single-instance plugin rather than being handled
    /// in cli::run -- the face is a mirror of the HUD's own avatar (see frontend/js/face.js),
    /// so there has to be a HUD for it to mirror. With no instance running, this launch
    /// becomes one and opens the face alongside it.
    Face,
    /// `type-answer`: types the companion's last answer into whatever text box has the
    /// focus, through the already-running instance (see handoff.rs). The verb exists for
    /// Wayland, where an application cannot grab a chord of its own and the compositor's
    /// keybinding has to call something instead -- the same arrangement `toggle` already has.
    TypeAnswer,
    /// `ask`: summons the Ask window -- the small box that opens with whatever you last
    /// copied in it (see ask.rs). Here for the same reason `type-answer` is: on Wayland the
    /// application cannot grab a chord of its own, so the compositor's keybinding calls this
    /// instead.
    Ask,
    /// `lan` is the opt-in from `--serve --lan`: bind every interface instead of
    /// the loopback address, so other machines can reach the HUD.
    Serve {
        lan: bool,
    },
    Prompt {
        text: Option<String>,
        session: Option<String>,
    },
    Status {
        json: bool,
        /// `--events`: also sweep the system log for recent errors. Off by default, and
        /// deliberately so -- see watchers/events.rs for why noise is opt-in.
        events: bool,
    },
    /// `diagnostics` / `health check`: comprehensive system diagnostics including telemetry
    /// and error-level event logs. Always includes both sections, unlike status which makes
    /// the event log opt-in.
    Diagnostics,
    Say {
        text: Option<String>,
        voice: Option<String>,
        play: bool,
    },
    Discover {
        timeout_secs: u64,
    },
    Announce {
        name: Option<String>,
        port: Option<u16>,
    },
    Pair,
    Help,
    Version,
    /// A recognized-shape invocation that can't be run: message printed to stderr,
    /// followed by the usage text, exit code 2.
    Invalid(String),
}

/// Pulls `--name <value>` out of `args`, returning the value and everything else. A
/// trailing `--name` with no value yields Err.
fn take_option(args: &[String], name: &str) -> Result<(Option<String>, Vec<String>), String> {
    let mut value = None;
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == name {
            match iter.next() {
                Some(v) => value = Some(v.clone()),
                None => return Err(format!("{name} needs a value")),
            }
        } else {
            rest.push(arg.clone());
        }
    }
    Ok((value, rest))
}

fn take_flag(args: &[String], name: &str) -> (bool, Vec<String>) {
    let present = args.iter().any(|a| a == name);
    let rest = args.iter().filter(|a| *a != name).cloned().collect();
    (present, rest)
}

/// Joins the leftover words into the free-text argument, rejecting anything that still
/// looks like a flag -- inside a subcommand an unrecognized `--foo` is a mistake worth
/// reporting, not something to silently fold into the prompt text.
fn free_text(rest: Vec<String>) -> Result<Option<String>, String> {
    if let Some(unknown) = rest.iter().find(|a| a.starts_with("--")) {
        return Err(format!("unknown option {unknown:?}"));
    }
    let joined = rest.join(" ").trim().to_string();
    Ok(if joined.is_empty() {
        None
    } else {
        Some(joined)
    })
}

fn parse_discover(rest: Vec<String>) -> Result<Invocation, String> {
    let (timeout, rest) = take_option(&rest, "--timeout")?;
    let timeout_secs = match timeout {
        Some(t) => t
            .parse::<u64>()
            .map_err(|_| format!("--timeout expects a whole number of seconds (got {t:?})"))?,
        None => 3,
    };
    match free_text(rest)? {
        Some(extra) => Err(format!("discover takes no arguments (got {extra:?})")),
        None => Ok(Invocation::Discover { timeout_secs }),
    }
}

/// `doctor`, and the four ways of asking it. Hand-rolled like the rest: `--replay` takes a
/// path, `--report` takes an optional one, and the two flags that take nothing are order-free.
fn parse_doctor(rest: Vec<String>) -> Result<Invocation, String> {
    let mut fix = false;
    let mut heal = false;
    let mut json = false;
    let mut report: Option<Option<String>> = None;
    let mut replay: Option<String> = None;
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--fix" => fix = true,
            "--heal" => heal = true,
            "--json" => json = true,
            "--replay" => match iter.next() {
                Some(path) => replay = Some(path.clone()),
                None => return Err("--replay needs the path of a recorded observation".into()),
            },
            // The path is optional, and the next argument is only the path when it is not
            // another flag -- `doctor --report --fix` must not write to a file called --fix.
            "--report" => {
                let mut peeked = iter.clone();
                match peeked.next() {
                    Some(path) if !path.starts_with("--") => {
                        report = Some(Some(path.clone()));
                        iter.next();
                    }
                    _ => report = Some(None),
                }
            }
            other => {
                return Err(format!(
                    "doctor does not take {other:?} -- it takes --fix, --json, --report [FILE] \
                     --heal, --json, --report [FILE] or --replay <FILE>"
                ))
            }
        }
    }
    if heal && fix {
        // Two different things: --fix asks about each repair, --heal makes them all. Asked
        // for together, which one the operator meant is genuinely unclear, and guessing
        // wrong means either a prompt they did not want or a repair they did not approve.
        return Err(
            "--fix asks about each repair and --heal makes them all, so they cannot both be \
             meant -- pick one"
                .into(),
        );
    }
    if replay.is_some() && (fix || heal) {
        // The observation came from another machine. Repairing this one from it would be
        // acting on a fault nobody here has.
        return Err(
            "--replay judges an observation from somewhere else, so there is nothing here to \
             fix -- run it on the machine that recorded it"
                .into(),
        );
    }
    Ok(Invocation::Doctor {
        fix,
        heal,
        json,
        report,
        replay,
    })
}

fn parse_announce(rest: Vec<String>) -> Result<Invocation, String> {
    let (name, rest) = take_option(&rest, "--name")?;
    let (port, rest) = take_option(&rest, "--port")?;
    let port = match port {
        Some(p) => Some(
            p.parse::<u16>()
                .map_err(|_| format!("--port expects a number from 0-65535 (got {p:?})"))?,
        ),
        None => None,
    };
    match free_text(rest)? {
        Some(extra) => Err(format!("announce takes no arguments (got {extra:?})")),
        None => Ok(Invocation::Announce { name, port }),
    }
}

/// `code do [--session <id>] <task...>`.
///
/// The task is the rest of the line, quoted or not, the way `code ask` takes its question:
/// this is a sentence typed at a shell, and a shell has opinions about most of the characters
/// in one. The session id is lifted out first, so an id can never end up inside the task.
fn parse_code_do(args: &[String]) -> Result<Invocation, String> {
    let mut session = None;
    let mut words: Vec<String> = Vec::new();
    let mut rest = args.iter();
    while let Some(word) = rest.next() {
        match word.as_str() {
            "--session" | "-s" => match rest.next() {
                Some(id) if !id.starts_with('-') => session = Some(id.clone()),
                _ => return Err("--session needs the id of a session after it".to_string()),
            },
            _ => words.push(word.clone()),
        }
    }
    let task = words.join(" ").trim().to_string();
    if task.is_empty() {
        return Err(
            "code do needs a task after it, for example `aether1 code do add a test for the \
             parser`"
                .to_string(),
        );
    }
    Ok(Invocation::CodeDo { task, session })
}

pub fn parse(argv: &[String]) -> Invocation {
    let args: Vec<String> = argv.iter().skip(1).cloned().collect();

    // The sandbox's own entry point, checked first and documented nowhere the operator
    // looks: `--net-relay [--net-socket P] [--model-socket P] -- <program> <args...>` is how
    // Aether1 re-enters itself inside the box to bridge loopback to each socket it was
    // given. It is not a verb anybody types.
    //
    // Both sockets are named rather than positional, because the box may have either, both
    // or neither, and a positional path whose meaning depends on what else is present is the
    // kind of argument that eventually gets handed to the wrong bridge. Only the flags before
    // `--` are read, so nothing in the command's own argv can add a door.
    if args.iter().any(|a| a == "--net-relay") {
        let dashes = args.iter().position(|a| a == "--");
        let flags = &args[..dashes.unwrap_or(args.len())];
        let value_of = |name: &str| {
            flags
                .iter()
                .position(|a| a == name)
                .and_then(|at| flags.get(at + 1))
                .filter(|path| !path.starts_with("--"))
                .cloned()
        };
        return Invocation::NetRelay {
            net_socket: value_of("--net-socket"),
            model_socket: value_of("--model-socket"),
            argv: dashes.map(|at| args[at + 1..].to_vec()).unwrap_or_default(),
        };
    }

    /* The PDF parser's own entry point, beside the relay's and for the same kind of
    reason: it is this program re-entering itself to do one job in a process that may die
    doing it. One positional path and nothing else, so there is no argument whose meaning
    depends on what else is present. */
    if let Some(at) = args
        .iter()
        .position(|a| a == crate::tools::document::READ_PDF_FLAG)
    {
        return match args.get(at + 1) {
            Some(path) => Invocation::ReadPdf { path: path.clone() },
            // A flag with no path is a bug in the caller rather than something to guess at.
            None => Invocation::ReadPdf {
                path: String::new(),
            },
        };
    }

    // Checked before anything else so the existing `--serve` behavior is unchanged: it
    // wins wherever it appears in argv.
    if args.iter().any(|a| a == "--serve") {
        return Invocation::Serve {
            lan: args.iter().any(|a| a == "--lan"),
        };
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return Invocation::Help;
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        return Invocation::Version;
    }

    // No bare word anywhere means no subcommand was given. Unrecognized *flags* are
    // tolerated here rather than rejected: a desktop launcher, a webview, or a display
    // server can append its own, and refusing to start the GUI over one would be worse
    // than ignoring it.
    let Some(pos) = args.iter().position(|a| !a.starts_with('-')) else {
        return Invocation::App;
    };
    let (command, rest) = (args[pos].clone(), args[pos + 1..].to_vec());

    let parsed = match command.as_str() {
        "prompt" => take_option(&rest, "--session").and_then(|(session, rest)| {
            free_text(rest).map(|text| Invocation::Prompt { text, session })
        }),
        "status" => {
            let (json, rest) = take_flag(&rest, "--json");
            let (events, rest) = take_flag(&rest, "--events");
            free_text(rest).and_then(|extra| match extra {
                Some(extra) => Err(format!("status takes no arguments (got {extra:?})")),
                None => Ok(Invocation::Status { json, events }),
            })
        }
        "diagnostics" | "health" | "health check" => {
            free_text(rest).and_then(|extra| match extra {
                Some(extra) => Err(format!("diagnostics takes no arguments (got {extra:?})")),
                None => Ok(Invocation::Diagnostics),
            })
        }
        "doctor" => parse_doctor(rest),
        "crashes" => free_text(rest).and_then(|extra| match extra {
            Some(extra) => Err(format!("crashes takes no arguments (got {extra:?})")),
            None => Ok(Invocation::Crashes),
        }),
        "code" => match rest.first().map(String::as_str) {
            // `ask` takes the whole rest of the line as one question, quoted or not, the
            // way `prompt` does -- a question typed at a shell is full of words the shell
            // would otherwise have opinions about.
            Some("ask") => parse_code_ask(&rest[1..]),
            // The list only. Starting, renaming and finishing a task are the HUD's job:
            // a task is a thing you look at, and a command that creates one you then cannot
            // see is a worse way in than the panel.
            Some("tasks") => match &rest[1..] {
                [] => Ok(Invocation::CodeTasks),
                extra => Err(format!("code tasks takes no arguments (got {extra:?})")),
            },
            // `perms` on its own lists them; with two words it sets one. Nothing in
            // between: `code perms github` reads as a question and would be answered by
            // silence, so it is an error that says which two words were expected.
            Some("perms") => match &rest[1..] {
                [] => Ok(Invocation::CodePerms {
                    grant: None,
                    on: None,
                }),
                [grant, state] => match state.to_lowercase().as_str() {
                    "on" => Ok(Invocation::CodePerms {
                        grant: Some(grant.to_string()),
                        on: Some(true),
                    }),
                    "off" => Ok(Invocation::CodePerms {
                        grant: Some(grant.to_string()),
                        on: Some(false),
                    }),
                    other => Err(format!(
                        "a permission is `on` or `off`, not {other:?} -- for example \
                         `code perms github off`"
                    )),
                },
                _ => Err(
                    "code perms takes nothing, or a permission and `on`/`off` -- for example \
                     `code perms internet off`"
                        .to_string(),
                ),
            },
            // One word, no arguments, and read-only. A report that could be narrowed by
            // an argument would invite `code effective run` as a question about one row,
            // and the point of the report is that the rows constrain each other.
            Some("effective") => match &rest[1..] {
                [] => Ok(Invocation::CodeEffective),
                _ => Err("code effective takes no arguments".to_string()),
            },
            // Also one word and also no arguments, but unlike `effective` this one *does*
            // something: it builds a real box and makes a real request from inside it. An
            // argument here would be a way to point the probe somewhere AETHER1 is not
            // configured for, which is the one thing the door exists to prevent.
            Some("brain") => match &rest[1..] {
                [] => Ok(Invocation::CodeBrain),
                _ => Err("code brain takes no arguments".to_string()),
            },
            Some("do") => parse_code_do(&rest[1..]),
            // The project folder. With no path it prints the one in force, which is the
            // question an operator asks before they trust any of this.
            Some("workspace") => match &rest[1..] {
                [] => Ok(Invocation::CodeWorkspace { path: None }),
                [path] => Ok(Invocation::CodeWorkspace {
                    path: Some(path.to_string()),
                }),
                _ => Err(
                    "code workspace takes one path, or nothing to print the current one"
                        .to_string(),
                ),
            },
            // How much this project is trusted with. With no argument it prints the four
            // and marks the one in force, because choosing needs them side by side.
            Some("level") => match &rest[1..] {
                [] => Ok(Invocation::CodeLevel { level: None }),
                [level] => Ok(Invocation::CodeLevel {
                    level: Some(level.to_string()),
                }),
                _ => Err("code level takes one level, or nothing to print them".to_string()),
            },
            Some(verb @ ("share" | "share-write" | "unshare")) => {
                let write = verb == "share-write";
                let remove = verb == "unshare";
                match &rest[1..] {
                    [] if !remove => Ok(Invocation::CodeShare {
                        path: None,
                        write,
                        remove,
                    }),
                    [path] => Ok(Invocation::CodeShare {
                        path: Some(path.to_string()),
                        write,
                        remove,
                    }),
                    _ => Err(format!(
                        "code {verb} takes one folder -- for example `code {verb} ~/Documents`"
                    )),
                }
            }
            // What the sandbox may reach. `net` lists, including what has been refused so
            // far, because "why did my build fail" and "what did it want" are one question.
            Some("net") => Ok(Invocation::CodeNet { allow: None }),
            Some("net-allow") => match &rest[1..] {
                [domain] => Ok(Invocation::CodeNet {
                    allow: Some(domain.to_string()),
                }),
                _ => Err(
                    "code net-allow takes one domain -- for example `code net-allow \
                     registry.npmjs.org`"
                        .to_string(),
                ),
            },
            // The way back. `checkpoints` lists, `revert` restores -- the newest by
            // default, because "undo what it just did" is the question being asked.
            Some("checkpoints") => Ok(Invocation::CodeCheckpoints {
                revert: false,
                which: None,
            }),
            Some("revert") => match &rest[1..] {
                [] => Ok(Invocation::CodeCheckpoints {
                    revert: true,
                    which: None,
                }),
                [which] => Ok(Invocation::CodeCheckpoints {
                    revert: true,
                    which: Some(which.to_string()),
                }),
                _ => Err("code revert takes one checkpoint, or nothing for the newest".to_string()),
            },
            // The sandbox switches. Both print their state with no argument, because "is
            // this confined" is the question an operator asks before they trust `run` at
            // all, and it should be answerable without changing anything.
            Some(verb @ ("run-network" | "run-unconfined")) => {
                let unconfined = verb == "run-unconfined";
                match &rest[1..] {
                    [] => Ok(Invocation::CodeSandbox {
                        unconfined,
                        on: None,
                    }),
                    [state] => match state.to_lowercase().as_str() {
                        "on" => Ok(Invocation::CodeSandbox {
                            unconfined,
                            on: Some(true),
                        }),
                        "off" => Ok(Invocation::CodeSandbox {
                            unconfined,
                            on: Some(false),
                        }),
                        other => Err(format!("code {verb} is `on` or `off`, not {other:?}")),
                    },
                    _ => Err(format!("code {verb} takes `on`, `off`, or nothing")),
                }
            }
            Some(verb @ ("run-allow" | "run-deny")) => {
                let add = verb == "run-allow";
                match &rest[1..] {
                    [] if add => Ok(Invocation::CodeRunAllow { program: None, add }),
                    [program] => Ok(Invocation::CodeRunAllow {
                        program: Some(program.to_string()),
                        add,
                    }),
                    _ => Err(format!(
                        "code {verb} takes one program name -- for example `code {verb} cargo`"
                    )),
                }
            }
            _ => free_text(rest).and_then(|extra| match extra.as_deref() {
                None => Ok(Invocation::Code {
                    conventions: false,
                    ask: None,
                    task: None,
                }),
                Some("conventions") => Ok(Invocation::Code {
                    conventions: true,
                    ask: None,
                    task: None,
                }),
                Some(other) => Err(format!(
                    "code takes nothing, the word `conventions`, `perms`, or \
                     `ask <question>` (got {other:?})"
                )),
            }),
        },
        "models" => match rest.len() {
            0 => Ok(Invocation::Models {
                persona: None,
                model: None,
            }),
            2 => Ok(Invocation::Models {
                persona: Some(rest[0].to_string()),
                model: Some(rest[1].to_string()),
            }),
            _ => Err(
                "models takes either nothing, or a speciality and a model -- for example \
                 `aether1 models nexus qwen2.5-coder:7b`, or `aether1 models nexus clear`"
                    .to_string(),
            ),
        },
        "tune" => match rest
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            [] => Ok(Invocation::Tune {
                adapter: None,
                run: false,
                revert: false,
                rounds: 1,
            }),
            [name] => Ok(Invocation::Tune {
                adapter: Some((*name).to_string()),
                run: false,
                revert: false,
                rounds: 1,
            }),
            [name, "revert"] => Ok(Invocation::Tune {
                adapter: Some((*name).to_string()),
                run: false,
                revert: true,
                rounds: 1,
            }),
            [name, "run"] => Ok(Invocation::Tune {
                adapter: Some((*name).to_string()),
                run: true,
                revert: false,
                rounds: 1,
            }),
            // The count is parsed here rather than accepted and clamped later, so a typo is
            // a refusal with the correct form in it instead of one silent round.
            [name, "run", count] => match count.parse::<usize>() {
                Ok(rounds) if (1..=20).contains(&rounds) => Ok(Invocation::Tune {
                    adapter: Some((*name).to_string()),
                    run: true,
                    revert: false,
                    rounds,
                }),
                _ => Err(format!(
                    "{count:?} is not a number of rounds between 1 and 20 -- for example \
                     `aether1 tune judge run 3`. Each round is a full pass over the cases \
                     twice, so twenty is already a long evening."
                )),
            },
            _ => Err(
                "tune takes nothing, a prompt's name, or a name and one of run or revert -- \
                 for example `aether1 tune judge run`"
                    .to_string(),
            ),
        },
        "reasoning" => match rest.len() {
            0 => Ok(Invocation::Reasoning { level: None }),
            1 => Ok(Invocation::Reasoning {
                level: Some(rest[0].to_string()),
            }),
            _ => Err(
                "reasoning takes nothing, or one of off, auto, low, medium, high -- for \
                 example `aether1 reasoning high`"
                    .to_string(),
            ),
        },
        "words" => match rest
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            [] => Ok(Invocation::Words {
                word: None,
                said_as: None,
                drop: false,
            }),
            ["drop", word @ ..] if !word.is_empty() => Ok(Invocation::Words {
                word: Some(word.join(" ")),
                said_as: None,
                drop: true,
            }),
            // The respelling is several words far more often than not ("see plus plus"), so
            // it is the rest of the line rather than one argument -- which also means the
            // shell's quoting is one less thing to get right.
            [word, said @ ..] if !said.is_empty() => Ok(Invocation::Words {
                word: Some((*word).to_string()),
                said_as: Some(said.join(" ")),
                drop: false,
            }),
            _ => Err(
                "words takes nothing, a word and how it sounds, or `drop <WORD>` -- \
                      for example `aether1 words nginx engine ex`"
                    .to_string(),
            ),
        },
        "flow" => match rest
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            [] => Ok(Invocation::Flow {
                state: None,
                line: None,
            }),
            // The line's name is several words ("The Umbrals"), so it is the rest of the
            // command rather than one argument -- and any part of the name will do.
            ["line", name @ ..] if !name.is_empty() => Ok(Invocation::Flow {
                state: None,
                line: Some(name.join(" ")),
            }),
            ["line"] => Err("flow line needs the name of a line, or `clear` -- run \
                             `aether1 flow` to see them"
                .to_string()),
            [word] => Ok(Invocation::Flow {
                state: Some((*word).to_string()),
                line: None,
            }),
            _ => Err(
                "flow takes nothing, `on` or `off`, or `line <NAME>` -- for example \
                 `aether1 flow line umbrals`"
                    .to_string(),
            ),
        },
        "signin" => free_text(rest).and_then(|extra| match extra {
            None => Ok(Invocation::SignIn),
            Some(extra) => Err(format!("signin takes no arguments (got {extra:?})")),
        }),
        "signout" => free_text(rest).and_then(|extra| match extra {
            None => Ok(Invocation::SignOut),
            Some(extra) => Err(format!("signout takes no arguments (got {extra:?})")),
        }),
        "update" => free_text(rest).and_then(|extra| match extra {
            None => Ok(Invocation::Update { download: false }),
            Some(extra) => match extra.trim() {
                // Downloading half a gigabyte is a verb of its own rather than what a bare
                // `update` does: the plain form answers the question, and nothing is fetched
                // by asking it.
                "download" => Ok(Invocation::Update { download: true }),
                _ => Err(format!(
                    "update takes nothing, or the word `download` (got {extra:?})"
                )),
            },
        }),
        "verify" => free_text(rest).and_then(|extra| match extra {
            Some(path) => Ok(Invocation::Verify { path }),
            None => Err("verify needs the file to check".to_string()),
        }),
        "installs" => free_text(rest).and_then(|extra| match extra {
            None => Ok(Invocation::Installs { remove: None }),
            Some(extra) => match extra.split_whitespace().collect::<Vec<_>>().as_slice() {
                ["remove", target] => Ok(Invocation::Installs {
                    remove: Some((*target).to_string()),
                }),
                ["remove"] => Err("installs remove needs an id, or the word `old` -- run \
                                   `aether1 installs` to see them"
                    .to_string()),
                _ => Err(format!(
                    "installs takes no arguments, or `remove <id>` (got {extra:?})"
                )),
            },
        }),
        "say" => take_option(&rest, "--voice").and_then(|(voice, rest)| {
            let (no_play, rest) = take_flag(&rest, "--no-play");
            free_text(rest).map(|text| Invocation::Say {
                text,
                voice,
                play: !no_play,
            })
        }),
        "discover" => parse_discover(rest),
        "announce" => parse_announce(rest),
        "pair" => free_text(rest).and_then(|extra| match extra {
            Some(extra) => Err(format!("pair takes no arguments (got {extra:?})")),
            None => Ok(Invocation::Pair),
        }),
        "devices" => free_text(rest).and_then(|extra| match extra {
            Some(extra) => Err(format!("devices takes no arguments (got {extra:?})")),
            None => Ok(Invocation::Devices),
        }),
        "revoke" => free_text(rest).and_then(|id| match id {
            Some(id) => Ok(Invocation::Revoke { id }),
            None => Err(
                "revoke needs the id of a device, or `all` -- run `aether1 devices` to see them"
                    .to_string(),
            ),
        }),
        "type-answer" => free_text(rest.clone()).and_then(|extra| match extra {
            Some(extra) => Err(format!("type-answer takes no arguments (got {extra:?})")),
            None => Ok(Invocation::TypeAnswer),
        }),
        "face" => free_text(rest).and_then(|extra| match extra {
            Some(extra) => Err(format!("face takes no arguments (got {extra:?})")),
            None => Ok(Invocation::Face),
        }),
        "ask" => free_text(rest.clone()).and_then(|extra| match extra {
            Some(extra) => Err(format!("ask takes no arguments (got {extra:?})")),
            None => Ok(Invocation::Ask),
        }),
        "show" | "toggle" => free_text(rest.clone()).and_then(|extra| match extra {
            Some(extra) => Err(format!("{command} takes no arguments (got {extra:?})")),
            None => Ok(Invocation::Window {
                toggle: command == "toggle",
            }),
        }),
        other => Err(format!("unknown command {other:?}")),
    };

    parsed.unwrap_or_else(Invocation::Invalid)
}

/// Free text from the command line, or stdin when it's a pipe and no text was given.
/// A terminal stdin is never read -- `aether1 prompt` with nothing to say should print
/// usage, not hang waiting for input.
fn text_or_stdin(text: Option<String>, what: &str) -> Result<String, String> {
    if let Some(text) = text {
        return Ok(text);
    }
    if std::io::stdin().is_terminal() {
        return Err(format!(
            "nothing to {what}: pass text or pipe it in on stdin"
        ));
    }
    let mut buffer = String::new();
    std::io::stdin()
        .read_to_string(&mut buffer)
        .map_err(|e| format!("could not read stdin: {e}"))?;
    let buffer = buffer.trim().to_string();
    if buffer.is_empty() {
        Err(format!("nothing to {what}: stdin was empty"))
    } else {
        Ok(buffer)
    }
}

/// Plays a clip, on the chosen speaker where that can be arranged.
///
/// `device` is whatever Settings holds for the output device, and only PulseAudio-based
/// players can be steered by it -- `audio_devices::player_env` is what decides whether
/// the stored value is a real node name or only a label. An empty or unusable one is not
/// an error: the clip plays on the system default, which is what happened before this
/// setting existed.
fn play_audio(path: &Path, device: &str) -> Result<(), String> {
    let env = crate::audio_devices::player_env(device);
    for (player, flags) in PLAYERS {
        let Ok(binary) = which::which(player) else {
            continue;
        };
        let mut command = crate::paths::quiet_command(binary);
        if let Some((key, value)) = &env {
            command.env(key, value);
        }
        let status = command
            .args(*flags)
            .arg(path)
            .status()
            .map_err(|e| format!("could not run {player}: {e}"))?;
        return if status.success() {
            Ok(())
        } else {
            Err(format!("{player} exited with {status}"))
        };
    }
    Err(format!(
        "no audio player found (tried {}); the file is at {}",
        PLAYERS
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join(", "),
        path.display()
    ))
}

fn run_prompt(text: Option<String>, session: Option<String>) -> Result<String, String> {
    let text = text_or_stdin(text, "ask")?;
    let engine = crate::build_llm_engine();
    let response = commands::generate_response(&engine, text, session)?;
    let reply = response
        .get("reply")
        .and_then(|r| r.as_str())
        .unwrap_or_default();
    // A hand-off is something the companion said out loud, so it prints here too rather
    // than only in the HUD -- otherwise the reply appears to come from the wrong node.
    match response
        .get("handover")
        .and_then(|h| h.as_object())
        .and_then(|h| Some((h.get("from")?.as_str()?, h.get("line")?.as_str()?)))
    {
        Some((from, line)) => Ok(format!("{from}: {line}\n\n{reply}")),
        None => Ok(reply.to_string()),
    }
}

/// `aether1 flow`, the two words that set it, and `flow line` for picking a whole cast.
/// Reports the line hand-offs may move within as well as the mode, because FLOW with no
/// line to move within does nothing and the operator should be able to see that rather
/// than wonder why it is quiet.
/// `aether1 words` -- the same list the Words tab edits, from a terminal.
///
/// Worth having beyond symmetry: this is the one place the substitution can be checked
/// without a window, by adding a word here and running `aether1 say` on a sentence with it
/// in. The window's own "hear the list" button cannot help on a machine with no window.
fn run_words(word: Option<&str>, said_as: Option<&str>, drop: bool) -> Result<String, String> {
    use crate::speech_words::{self, Say};
    let engine = crate::build_llm_engine();
    let db = engine.db();

    if let Some(word) = word {
        let mut words = speech_words::all(db);
        let at = words
            .iter()
            .position(|w| w.from.eq_ignore_ascii_case(word.trim()));
        if drop {
            match at {
                Some(at) => {
                    let gone = words.remove(at);
                    speech_words::set(db, words)?;
                    return Ok(format!("{} is said the ordinary way again.", gone.from));
                }
                // Said rather than errored: the end state the operator asked for is the end
                // state they have, and a list they cannot see is not a list to be quizzed on.
                None => return Ok(format!("{word} was not on the list.")),
            }
        }
        let said_as = said_as.unwrap_or_default();
        let entry = Say {
            from: word.trim().to_string(),
            to: said_as.trim().to_string(),
        };
        match at {
            Some(at) => words[at] = entry,
            None => words.push(entry),
        }
        speech_words::set(db, words)?;
        return Ok(format!(
            "{} is now said \"{}\".",
            word.trim(),
            said_as.trim()
        ));
    }

    let words = speech_words::all(db);
    if words.is_empty() {
        return Ok(
            "Nothing is said differently. `aether1 words <WORD> <HOW IT SOUNDS>` \
                   adds one."
                .to_string(),
        );
    }
    let widest = words
        .iter()
        .map(|w| w.from.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = String::from("HOW THIS MACHINE SAYS THINGS\n");
    for w in &words {
        out.push_str(&format!(
            "  {:<widest$}  is said  {}\n",
            w.from,
            w.to,
            widest = widest
        ));
    }
    out.push_str("\nOnly the voice hears these; what is written stays as it is.");
    Ok(out)
}

fn run_flow(state: Option<&str>, line: Option<&str>) -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let db = engine.db();

    if let Some(word) = state {
        let on = match word.to_ascii_lowercase().as_str() {
            "on" | "flow" => true,
            "off" | "static" => false,
            other => return Err(format!("flow takes `on` or `off` (got {other:?})")),
        };
        crate::llm::flow::set_enabled(db, on)?;
    }

    if let Some(name) = line {
        match name.trim().to_ascii_lowercase().as_str() {
            "clear" | "none" | "off" => {
                crate::llm::flow::set_line(db, None)?;
            }
            wanted => {
                let group = resolve_line(wanted)?;
                crate::llm::flow::set_line(db, Some(group))?;
            }
        }
    }

    let on = crate::llm::flow::enabled(db);
    let picked = crate::llm::flow::line(db);
    let persona = crate::llm::Persona::from_key(&db.get_setting_string("persona_type", "default"));
    let here = persona.avatar().unwrap_or("AETHER");
    let mut out = String::new();
    out.push_str(if on { "FLOW\n" } else { "STATIC\n" });
    match (on, picked, persona.group()) {
        // A picked line is a different arrangement from wearing one of its members, and
        // saying so is the difference between "this avatar can hand over" and "this cast
        // is answering, currently through this one".
        (true, Some(group), _) => out.push_str(&format!(
            "\n    {group} is picked whole. {here} is holding the line, and the question \
             goes to whichever node of the cast owns it.\n"
        )),
        (true, None, Some(group)) => out.push_str(&format!(
            "\n    {here} is answering, and the question can move to any other node of {group}.\n"
        )),
        (true, None, None) => out.push_str(&format!(
            "\n    {here} belongs to no line, so nothing moves. Pick an avatar from a group, \
             or a whole line with `aether1 flow line <NAME>`, to let it.\n"
        )),
        (false, Some(group), _) => out.push_str(&format!(
            "\n    {group} is picked whole, but STATIC holds the question with {here}.\n"
        )),
        (false, None, _) => out.push_str(&format!(
            "\n    {here} answers everything until you pick somebody else.\n"
        )),
    }
    out.push_str("\n    Lines that can be picked whole: ");
    out.push_str(&crate::llm::Persona::flow_lines().join(", "));
    out.push('\n');
    Ok(out)
}

/// Any part of a line's name, in any case, rather than the exact string: the names are
/// several words and typing "The Umbrals" exactly at a prompt is a worse answer than
/// typing "umbrals".
fn resolve_line(wanted: &str) -> Result<&'static str, String> {
    let groups = crate::llm::Persona::flow_lines();
    let hits: Vec<&'static str> = groups
        .iter()
        .copied()
        .filter(|g| g.to_ascii_lowercase().contains(wanted))
        .collect();
    match hits.as_slice() {
        [one] => Ok(one),
        [] => Err(format!(
            "no line matches {wanted:?} -- the lines are {}",
            groups.join(", ")
        )),
        several => Err(format!(
            "{wanted:?} matches more than one line: {}",
            several.join(", ")
        )),
    }
}

fn run_status(json: bool, events: bool) -> String {
    let telemetry = Telemetry::snapshot();
    if json {
        return telemetry.to_wire_json().to_string();
    }
    // Which box this is, above the readings. On one machine it is the hostname and barely
    // worth a line; with three of them, a report pasted into a message is otherwise anybody's
    // guess. The JSON form is left alone -- it is a wire shape with consumers.
    let machine = crate::profile::machine_description(crate::build_llm_engine().db());
    let report = format!("Machine: {machine}\n{}", telemetry.diagnostic_report());
    if !events {
        return report;
    }
    // Step 13's rule, kept honest at the command line: the wider sweep of the event log is
    // something you ask for. It is appended to the report rather than replacing it, since
    // "what is this machine doing" and "what has gone wrong on it" are read together.
    format!("{report}\n\n{}", crate::watchers::events::report())
}

/// Comprehensive system diagnostics combining telemetry snapshot and error-level event logs.
/// Unlike status, diagnostics always includes the event log sweep to help identify system issues.
pub(crate) fn run_diagnostics() -> String {
    let telemetry = Telemetry::snapshot();
    let machine = crate::profile::machine_description(crate::build_llm_engine().db());

    // System telemetry section
    let mut output = format!(
        "=== SYSTEM DIAGNOSTICS ===\nMachine: {machine}\n{}",
        telemetry.diagnostic_report()
    );

    // Recent issues section - always included in diagnostics
    output.push_str("\n\n=== RECENT ISSUES ===\n");
    output.push_str(&crate::watchers::events::report());

    output
}

/// `aether1 crashes`. Deliberately shows muted programs too, marked -- the mute list stops
/// AETHER1 interrupting you, and this is you doing the asking.
/// The coding wizard as text: where this machine is, and the commands to move it on.
///
/// The same advisor the HUD panel draws, printed. Somebody who is setting this up because
/// their subscription lapsed is quite likely doing it from a terminal in the first place,
/// and a wizard only reachable from a settings panel is one more window to find.
/// `aether1 code ask` -- the same conversation the HUD's tab keeps, from a terminal.
///
/// Streamed to stdout as it arrives, because the whole point of a local model is that it is
/// yours and the cost of that is that it is slow: a minute of nothing, then a paragraph, is
/// indistinguishable from a hang.
///
/// The commands are listed under the answer rather than offered as anything to press. In a
/// terminal the operator is already at a prompt -- what they need is the line to copy, not
/// a button, and AETHER1 typing into the shell that launched it would be a different and
/// much worse idea than the HUD's button, which types into a shell it started itself.
/// `code ask [--task <id>] <question>`.
///
/// The flag is read from anywhere in the line and the rest is the question, the same way
/// `code do` reads `--session`: these two are siblings, and a flag that works in one place
/// for one of them and another place for the other is worse than either rule. It costs the
/// ability to ask a question containing the literal words "--task something", which is not a
/// question anybody has.
fn parse_code_ask(args: &[String]) -> Result<Invocation, String> {
    let mut task = None;
    let mut words: Vec<String> = Vec::new();
    let mut rest = args.iter();
    while let Some(word) = rest.next() {
        match word.as_str() {
            "--task" => match rest.next() {
                Some(id) if !id.starts_with('-') && !id.trim().is_empty() => {
                    task = Some(id.trim().to_string())
                }
                _ => return Err("--task needs the id of a task after it".to_string()),
            },
            _ => words.push(word.clone()),
        }
    }
    let question = words.join(" ").trim().to_string();
    if question.is_empty() {
        return Err("code ask needs a question after it".to_string());
    }
    Ok(Invocation::Code {
        conventions: false,
        ask: Some(question),
        task,
    })
}

/// `aether1 code tasks` -- the pieces of work the panel has on, from a terminal.
///
/// Read-only on purpose. See the parser: starting and finishing a task is the HUD's job.
fn run_code_tasks() -> String {
    let engine = crate::build_llm_engine();
    let rows = commands::code_tasks_list(&engine);
    let mut out = String::from(
        "AETHER CODE -- pieces of work

",
    );
    for row in &rows {
        let mark = if row.current { "->" } else { "  " };
        let state = match (row.pinned, row.state) {
            (true, crate::code_tasks::State::Done) => "pinned, done",
            (true, crate::code_tasks::State::Open) => "pinned",
            (false, crate::code_tasks::State::Done) => "done",
            (false, crate::code_tasks::State::Open) => "open",
        };
        out.push_str(&format!(
            "{mark} {:<20} {:<14} {:>4} messages  {}\n",
            row.id, state, row.messages, row.title
        ));
    }
    out.push_str(&format!(
        "\n{} in all. The arrow is the one a question with no --task goes to.\n",
        rows.len()
    ));
    out
}

fn run_code_ask(question: &str, task: Option<&str>) -> String {
    use std::io::Write;

    let engine = crate::build_llm_engine();
    let mut streamed = false;
    let mut printed = String::new();
    let result = commands::code_chat_ask(&engine, question, task, &mut |delta| {
        streamed = true;
        printed.push_str(delta);
        print!("{delta}");
        let _ = std::io::stdout().flush();
    });

    match result {
        Err(why) => format!("\n{why}\n"),
        Ok(reply) => {
            // Nothing streamed means the provider answered in one piece, so the text has
            // not been printed yet and printing it now is the only way it is seen.
            /* The HUD paints from the returned text, so a round the loop takes back --
            file contents the model made up under a results heading -- vanishes there. A
            terminal cannot unprint. So when what was printed is not what was kept, the
            kept answer is printed again under a line saying which one to believe; left
            alone, the invention would sit in the scrollback looking like the answer. */
            let mut out = if streamed && printed.trim() != reply.text.trim() {
                format!(
                    "\n\n---- Part of what was printed above was made up by the model and \
                     has been withheld.\n---- This is the answer as it stands:\n\n{}\n",
                    reply.text
                )
            } else if streamed {
                "\n".to_string()
            } else {
                format!("{}\n", reply.text)
            };
            if !reply.commands.is_empty() {
                out.push_str("\nCOMMANDS IN THAT ANSWER:\n");
                for command in &reply.commands {
                    out.push_str(&format!("    {command}\n"));
                }
                out.push_str(
                    "\n     Nothing above has been run. In the HUD each of these is a button \
                     that types it\n     into the terminal, still waiting on your Return key.\n",
                );
            }
            out
        }
    }
}

/// `aether1 code perms` -- what the coding panel may look at, and the switch for each one.
///
/// The list is deliberately not only a list of switches: it ends with the rule that has no
/// switch, because "what can this thing do to my machine" is the question somebody typing
/// this is really asking, and three yeses would be a misleading answer on their own.
fn run_code_perms(grant: Option<String>, on: Option<bool>) -> Result<String, String> {
    use crate::code_perms::{self, Grant};

    let engine = crate::build_llm_engine();
    let db = engine.db();

    if let (Some(name), Some(on)) = (grant.as_deref(), on) {
        let Some(grant) = Grant::from_key(&name.to_lowercase()) else {
            let known: Vec<&str> = code_perms::ALL.iter().map(|g| g.key()).collect();
            return Err(format!(
                "there is no permission called {name:?}. There are {}: {}",
                code_perms::ALL.len(),
                known.join(", ")
            ));
        };
        code_perms::set(db, grant, on)?;
        return Ok(format!(
            "AETHER CODE may {} {}.\n",
            if on { "now" } else { "no longer" },
            grant.description()[0..1].to_lowercase() + &grant.description()[1..]
        ));
    }

    let mut out = "AETHER CODE -- what it is allowed to look at\n\n".to_string();
    for grant in code_perms::ALL {
        out.push_str(&format!(
            "  {:<9} {}   {}\n",
            grant.key(),
            if code_perms::granted(db, *grant) {
                "ON "
            } else {
                "OFF"
            },
            grant.description()
        ));
    }
    out.push_str("\n  Change one with `aether1 code perms <name> on` or `... off`.\n\n");
    if code_perms::granted(db, Grant::Edit) || code_perms::granted(db, Grant::Run) {
        let where_it_is = match crate::code_workspace::root(db) {
            Ok(root) => root.display().to_string(),
            Err(_) => "not set yet -- `aether1 code workspace <path>`".to_string(),
        };
        out.push_str(&format!(
            "  It can change things, inside one folder and nowhere else: {where_it_is}\n\
             Programs it may run there: {}\n\
             Commands are {}\n\
             Everything outside that folder is still written into your terminal for you to\n\
             run, and nothing enters it but your own Return key.\n",
            match crate::code_workspace::allowlist(db) {
                list if list.is_empty() => "none".to_string(),
                list => list.join(", "),
            },
            crate::code_sandbox::detect().description(),
        ));
    } else {
        out.push_str(
            "  Everything switched on only reads. Nothing AETHER CODE can call changes a\n\
             file, a repository or a setting -- a command that would is written into your\n\
             terminal for you to run, and nothing enters it but your own Return key.\n",
        );
    }
    // A switch is not an outcome. Local-only mode outranks `internet`, a machine with no
    // usable bubblewrap outranks `run`, and this list says `ON` for both -- so it ends by
    // naming the command that does not.
    out.push_str(
        "\n  A switch is not the whole answer: local-only mode outranks `internet`, and a\n\
         machine that cannot confine a command outranks `run`. For what will actually\n\
         happen, and who decided it: `aether1 code effective`\n",
    );
    Ok(out)
}

/// `aether1 code effective`: the whole answer, one row per capability.
///
/// Printed rather than returned as data because the operator asking this is at a terminal
/// wanting to read it. The HUD and the HTTP route take the same report as JSON.
///
/// The layout puts the verdict before the sentence and the layer after it, because the scan
/// an operator does here is down the verdict column looking for the one row that says
/// something they did not expect; the sentence is what they stop and read.
/// `aether1 code brain`: can a coding agent inside the sandbox reach AETHER1's own model
/// server?
///
/// Answered by doing it rather than by describing it. The settings half of the question is
/// `code_model::configured`, which the Settings report also reads; what it cannot tell an
/// operator is whether the socket, the relay and the box actually line up on this machine.
/// So this builds a real box with the model socket and nothing else bridged in, makes one
/// request from inside it, and prints what came back.
///
/// Nothing is written and nothing is left running: the socket belongs to this process and
/// goes when it does.
/// `aether1 code do <task>`: hand the engine a task and let it work.
///
/// The engine runs confined, reaches AETHER1's own model through the socket `code brain`
/// tests, and keeps its memory in a directory of its own -- so `--session <id>` means
/// something on the next run. What the project is trusted with is the level, unchanged:
/// `code do` at the Assistant level gets a read-only workspace, and the engine will say so
/// rather than this command pretending it cannot happen.
fn run_code_do(task: String, session: Option<String>) -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let db = engine.db();

    // The coding model, chosen the same way the AETHER CODE panel chooses it, so the two
    // never disagree about which model this machine writes code with.
    let advice = crate::commands::code_advice(&engine);
    if !advice.model_installed {
        return Err(format!(
            "No coding model is downloaded yet. {} is the one for this machine -- download \
             it from the coding panel under The Brain, and this will use it.",
            advice.model
        ));
    }

    // Long, because this is a coding agent editing a repository rather than a shell command.
    // Still bounded: an engine that has stopped making progress should stop, not sit there.
    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(900);
    let root = crate::code_workspace::root(db)?;
    if let Some(saved) = crate::code_checkpoint::take(&root, "before AETHER CODE engine run")? {
        eprintln!("Checkpoint saved: {}", saved.reference);
    }
    // Printed as it arrives: the operator is at a terminal watching, and an agent editing a
    // repository for ten minutes in silence looks like one that has hung.
    let done = crate::code_engine::run(
        db,
        &advice.model,
        &task,
        session.as_deref(),
        TIMEOUT,
        &mut |said| print!("{said}"),
    )?;

    let said = done.output.trim();
    if done.status == 0 {
        Ok(format!("{said}\n"))
    } else {
        Err(format!(
            "{} stopped with status {}.\n\n{said}\n",
            crate::code_engine::ENGINE,
            done.status
        ))
    }
}

fn run_code_brain() -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let db = engine.db();

    let mut out = "AETHER CODE -- can an agent in the sandbox reach your model?\n\n".to_string();

    let sandbox = crate::code_sandbox::detect();
    if !sandbox.confines() {
        return Err(format!(
            "{out}  No. {}\n\n  Commands are refused on this machine for the same reason, so \
             there is no\n  box to open the model server to. See `aether1 code effective`.\n",
            match &sandbox {
                crate::code_sandbox::Sandbox::Unavailable(why) => *why,
                crate::code_sandbox::Sandbox::Bubblewrap { .. } => "…it can, and this is a bug",
            }
        ));
    }

    let brain = match crate::code_model::start(db) {
        Ok(brain) => brain,
        // Not an error in AETHER1: a cloud provider or a remote endpoint is a legitimate
        // setup, and this is the sentence that says what it means for a coding agent.
        Err(why) => return Err(format!("{out}  No. {why}\n")),
    };
    out.push_str(&format!(
        "  Your model server   {}:{}\n  Inside the sandbox  {}\n\n",
        brain.endpoint.host,
        brain.endpoint.port,
        brain.endpoint.in_box()
    ));

    // Whatever this machine has. The box can see the whole read-only host, so a tool on the
    // operator's PATH is a tool inside; naming both means a stripped-down machine with only
    // one of them still gets an answer.
    let Some(probe) = crate::paths::find_installed_binary(&["curl", "python3"]) else {
        return Err(format!(
            "{out}  Cannot tell: neither curl nor python3 is on this machine, so there is \
             nothing to\n  make the request with. The socket itself started fine.\n"
        ));
    };
    let name = probe
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let url = format!("{}/", brain.endpoint.in_box());
    let args: Vec<String> = if name.starts_with("curl") {
        vec!["-sS".into(), "--max-time".into(), "10".into(), url]
    } else {
        vec![
            "-c".into(),
            format!(
                "import urllib.request;print(urllib.request.urlopen('{url}',timeout=10)\
                 .status)"
            ),
        ]
    };

    // A scratch folder as the workspace: this probe changes nothing, and pointing a box at
    // the operator's real project to make an HTTP request would be a worse default than
    // needing a directory.
    let scratch = std::env::temp_dir().join(format!("aether1_brain_{}", std::process::id()));
    std::fs::create_dir_all(&scratch).map_err(|e| {
        format!(
            "{out}  Cannot tell: {} could not be made: {e}\n",
            scratch.display()
        )
    })?;
    let output = crate::code_sandbox::command(
        &sandbox,
        &probe.to_string_lossy(),
        &args,
        &scratch,
        &scratch,
        // The model socket and nothing else. The network stays off, which is also the claim
        // being tested: the brain is reachable without it.
        &crate::code_sandbox::Bridges {
            net: crate::code_sandbox::Net::None,
            model: Some(brain.socket.clone()),
        },
        &crate::code_sandbox::Access::project_only(),
    )
    .output();
    let _ = std::fs::remove_dir_all(&scratch);

    let output =
        output.map_err(|e| format!("{out}  Cannot tell: the box would not start: {e}\n"))?;
    let said = String::from_utf8_lossy(&output.stdout).to_string()
        + &String::from_utf8_lossy(&output.stderr);
    let said = said.trim();

    if output.status.success() {
        out.push_str(&format!(
            "  Yes. {name} in a confined box, with the network off, got an answer from your \
             model\n  server through the socket.\n\n  It said: {said}\n"
        ));
        Ok(out)
    } else {
        // The socket is there and the box is there, so this is the model server itself --
        // most often not running. Said as that rather than as a sandbox failure, because the
        // operator's next move is `ollama serve`, not a permission.
        Err(format!(
            "{out}  No. The socket and the box are fine; the request did not come back.\n  \
             Most often that means nothing is listening on {}:{} yet.\n\n  {name} said: \
             {said}\n",
            brain.endpoint.host, brain.endpoint.port
        ))
    }
}

fn run_code_effective() -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let report = crate::code_effective::report(engine.db());

    let mut out = "AETHER CODE -- what will actually happen\n\n".to_string();
    match (&report.root, report.level) {
        (Some(root), Some(level)) => {
            out.push_str(&format!("  Project   {}\n", root.display()));
            out.push_str(&format!("  Level     {}\n", level.title()));
            if !report.level_applied {
                // The one line in this output that is a warning. A level in a file that the
                // switches contradict is a lie in exactly the place an operator checks, so
                // it is said before the rows rather than after them.
                out.push_str(
                    "            ^ the switches no longer match this level. Somebody moved one\n\
                     \x20             by hand; the rows below are what is in force.\n",
                );
            }
        }
        _ => out.push_str(
            "  No project folder is nominated, so the rows that need one say so.\n\
             \x20 Name one with `aether1 code workspace <path>`.\n",
        ),
    }
    out.push('\n');

    for row in &report.rows {
        out.push_str(&format!(
            "  {:<11} {:<15} {}\n",
            row.action.title(),
            format!("[{}]", row.decided_by.key()),
            row.title
        ));
        out.push_str(&format!("              {}\n", row.rule));
        // Capped, because the starter domain list alone is sixteen lines and a report
        // nobody reads to the end is a report that does not answer anything. The count is
        // the fact; the HUD's expandable row and the JSON carry all of them.
        const SHOWN: usize = 4;
        for exception in row.exceptions.iter().take(SHOWN) {
            out.push_str(&format!("              - {exception}\n"));
        }
        if row.exceptions.len() > SHOWN {
            out.push_str(&format!(
                "              - and {} more\n",
                row.exceptions.len() - SHOWN
            ));
        }
        out.push('\n');
    }

    out.push_str(
        "  The bracket is who decided. `switch` and `level` you can change; `machine`,\n\
         \x20 `environment` and `no-workspace` you cannot, from Settings.\n",
    );
    Ok(out)
}

/// `aether1 code level [name]` -- how much this project is trusted with.
///
/// Printing shows all four with the one in force marked, because a level is a choice between
/// described configurations and choosing needs them beside each other. It also says when the
/// switches under the level no longer match it, which is what an operator who changed one by
/// hand needs told.
fn run_code_level(level: Option<String>) -> Result<String, String> {
    use crate::code_policy::{self, Level};

    let engine = crate::build_llm_engine();
    let db = engine.db();
    let root = crate::code_workspace::root(db)?;

    if let Some(asked) = level {
        let Some(wanted) = Level::from_key(&asked) else {
            let known: Vec<&str> = code_policy::ALL.iter().map(|l| l.key()).collect();
            return Err(format!(
                "there is no level called {asked:?}. There are four: {}",
                known.join(", ")
            ));
        };
        code_policy::set_level(&root, db, wanted)?;
        return Ok(format!(
            "  {} is now at the {} level.\n  {}\n  Written to {}.\n",
            root.display(),
            wanted.key(),
            wanted.description(),
            code_policy::FILE
        ));
    }

    let (in_force, matches) = code_policy::effective(&root, db);
    let mut out = format!("  {}\n\n", root.display());
    for level in code_policy::ALL {
        out.push_str(&format!(
            "  {} {:<13} {}\n",
            if *level == in_force { "->" } else { "  " },
            level.key(),
            level.description()
        ));
    }
    if !code_policy::is_trusted(&root) {
        out.push_str(
            "\n  This project has not been answered for yet, so it runs at the default.\n               Set one with `aether1 code level developer`.\n",
        );
    }
    if !matches {
        out.push_str(
            "\n  One of the switches under this level has been changed by hand, so the \
             project\n  is not running exactly as the level describes. `aether1 code level \
             <name>`\n  puts it back.\n",
        );
    }
    let shared = code_policy::mounts(&root);
    if !shared.is_empty() {
        out.push_str("\n  Folders shared with it:\n");
        for mount in &shared {
            out.push_str(&format!(
                "    {} ({})\n",
                mount.path.display(),
                if mount.write {
                    "read and write"
                } else {
                    "read"
                }
            ));
        }
    }
    Ok(out)
}

/// `aether1 code share [folder]` and its two siblings -- the folders beyond the project.
fn run_code_share(path: Option<String>, write: bool, remove: bool) -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let db = engine.db();
    let root = crate::code_workspace::root(db)?;
    let Some(path) = path else {
        let shared = crate::code_policy::mounts(&root);
        if shared.is_empty() {
            return Ok(
                "  Nothing beyond the project folder is shared with it.\n  Add one with \
                 `aether1 code share ~/Documents`.\n"
                    .to_string(),
            );
        }
        let mut out = String::from("  Shared with the sandbox:\n");
        for mount in &shared {
            out.push_str(&format!(
                "    {} ({})\n",
                mount.path.display(),
                if mount.write {
                    "read and write"
                } else {
                    "read"
                }
            ));
        }
        return Ok(out);
    };
    if remove {
        return Ok(if crate::code_policy::remove_mount(&root, &path)? {
            format!("  {path} is no longer shared.\n")
        } else {
            format!("  {path} was not shared.\n")
        });
    }
    let resolved = crate::code_policy::add_mount(&root, &path, write)?;
    let level = crate::code_policy::level(&root);
    let mut out = format!(
        "  {} is shared with the sandbox ({}).\n",
        resolved.display(),
        if write { "read and write" } else { "read" }
    );
    if write && !level.honours_writable_mounts() {
        out.push_str(&format!(
            "\n  At the {} level it is read-only. `aether1 code level agent` is the level \
             that writes a shared folder.\n",
            level.key()
        ));
    }
    Ok(out)
}

/// `aether1 code net` and `aether1 code net-allow <domain>` -- what the sandbox may reach.
///
/// Listing shows the refused hosts as well as the allowed ones, because the question an
/// operator arrives with is "the build said it could not reach something, what was it".
fn run_code_net(allow: Option<String>) -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let db = engine.db();
    let root = crate::code_workspace::root(db)?;
    if let Some(domain) = allow {
        crate::code_proxy::allow_domain(&root, &domain)?;
        crate::code_proxy::clear_pending(db);
        return Ok(format!(
            "  {domain} is now allowed for {}.\n  Written to {}.\n",
            root.display(),
            crate::code_proxy::POLICY_FILE
        ));
    }
    let allowed = crate::code_proxy::allowed(&root);
    let pending = crate::code_proxy::pending(db);
    let mut out = format!(
        "  Commands are {}\n  The network inside it is {}\n\n  Allowed:\n",
        crate::code_sandbox::detect().description(),
        if crate::code_sandbox::network_allowed(db) {
            "on, through the proxy"
        } else {
            "off -- `aether1 code run-network on`"
        }
    );
    for domain in &allowed {
        out.push_str(&format!("    {domain}\n"));
    }
    if !pending.is_empty() {
        out.push_str("\n  Asked for and refused:\n");
        for domain in &pending {
            out.push_str(&format!("    {domain}\n"));
        }
        out.push_str("\n  Allow one with `aether1 code net-allow <domain>`.\n");
    }
    // The other surface, said here because an operator reading this list is the operator
    // who would otherwise go on typing net-allow for every host a build wants. With the
    // HUD open the question comes to them instead; without it, this command is the whole
    // of it, which is why the CLI never waits for an answer.
    out.push_str(
        "\n  With the Aether1 window open, an unlisted host raises a card there instead:\n\
         \x20   allow once, allow for this project, or refuse. From here there is nobody to\n\
         \x20   ask, so an unlisted host is refused at once.\n",
    );
    Ok(out)
}

/// `aether1 code checkpoints` and `aether1 code revert` -- the way back.
///
/// The question this answers is "what did it do and how do I undo it", asked by somebody who
/// has just come back to a folder they left an agent working in, so it prints what a revert
/// would restore before it is asked for rather than only afterwards.
fn run_code_checkpoints(revert: bool, which: Option<String>) -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let root = crate::code_workspace::root(engine.db())?;
    if revert {
        return crate::code_checkpoint::revert(&root, which.as_deref());
    }
    if !crate::code_checkpoint::is_repo(&root) {
        return Ok(format!(
            "  {} is not a git repository, so there is nothing to put work back to.\n\n\
             Run `git init` in it and AETHER CODE will take a checkpoint before it first \
             changes anything.\n",
            root.display()
        ));
    }
    let checkpoints = crate::code_checkpoint::list(&root)?;
    if checkpoints.is_empty() {
        return Ok(
            "  No checkpoints yet. One is taken before AETHER CODE first changes \
                   anything in the project folder.\n"
                .to_string(),
        );
    }
    let mut out = format!("  {} checkpoint(s), newest first:\n\n", checkpoints.len());
    for point in &checkpoints {
        let name = point
            .reference
            .rsplit('/')
            .next()
            .unwrap_or(&point.reference);
        out.push_str(&format!("  {name}  {}\n", point.when));
    }
    out.push_str("\n  Put the folder back with `aether1 code revert` (newest), or name one.\n");
    Ok(out)
}

/// `aether1 code run-network` and `aether1 code run-unconfined` -- the two answers to
/// "what is `run` allowed to reach", printed or set.
///
/// `run-unconfined` is the only switch in this program that removes a boundary rather than
/// adding one, so printing it always says what it costs, whether it is on or off.
fn run_code_sandbox(unconfined: bool, on: Option<bool>) -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let db = engine.db();
    let key = if unconfined {
        crate::code_sandbox::UNCONFINED_SETTING
    } else {
        crate::code_sandbox::NETWORK_SETTING
    };
    if let Some(on) = on {
        db.set_setting(key, &serde_json::json!(on))
            .map_err(|e: rusqlite::Error| e.to_string())?;
    }
    let sandbox = crate::code_sandbox::detect();
    let state = |b: bool| if b { "on" } else { "off" };
    Ok(if unconfined {
        format!(
            "  Commands are {}
  run-unconfined is {}

             With it on, a command runs as you: python3, node, cargo and make can execute              any code they are given, so they can read your keys, write anywhere you can              write, and use the network. With it off, a machine that cannot confine a              command refuses to run one.
",
            sandbox.description(),
            state(crate::code_sandbox::unconfined_allowed(db)),
        )
    } else {
        format!(
            "  Commands are {}
  run-network is {}

             Off is the default: a test suite does not need the network, and a build that              wants to fetch dependencies is worth seeing rather than granting quietly.
",
            sandbox.description(),
            state(crate::code_sandbox::network_allowed(db)),
        )
    })
}

/// `aether1 code workspace [path]` -- the one folder AETHER CODE may change.
///
/// Setting it validates it immediately rather than at the first edit: a path that is a
/// typo, or is the home directory, is worth hearing about while the operator is still
/// looking at the terminal they typed it into.
fn run_code_workspace(path: Option<String>) -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let db = engine.db();

    if let Some(path) = path {
        db.set_setting(
            crate::code_workspace::ROOT_SETTING,
            &serde_json::json!(path.trim()),
        )
        .map_err(|e| format!("cannot save the project folder: {e}"))?;
        let root = crate::code_workspace::root(db)?;
        return Ok(format!(
            "AETHER CODE's project folder is {}.\n\nIt cannot change anything until you \
             also turn the permissions on:\n  aether1 code perms edit on\n  aether1 code \
             perms run on\n",
            root.display()
        ));
    }

    match crate::code_workspace::root(db) {
        // Along with the folder, how a file in it gets opened. This is the one thing about
        // editing that is a fact about the machine rather than a setting, so an operator who
        // asks where the project is is told in the same breath whether the check that keeps
        // an edit inside it can be raced -- see code_openat.
        Ok(root) => Ok(format!(
            "{}\n\n{}\n",
            root.display(),
            if crate::code_openat::confines() {
                "A file here is opened by walking down from this folder without following a \
                 link, so a path cannot be swapped for one outside it between the check and \
                 the write."
            } else {
                "This platform has no openat, so a path is checked and then handed back to \
                 the operating system to resolve again. The gap between the two is small and \
                 it is real."
            }
        )),
        Err(why) => Ok(format!(
            "No project folder is set.\n\n{why}\n\nSet one with `aether1 code workspace \
             /path/to/project`.\n"
        )),
    }
}

/// `aether1 code run-allow|run-deny <program>` -- the programs it may spawn in that folder.
fn run_code_run_allow(program: Option<String>, add: bool) -> Result<String, String> {
    let engine = crate::build_llm_engine();
    let db = engine.db();
    let mut list = crate::code_workspace::allowlist(db);

    let Some(program) = program else {
        return Ok(if list.is_empty() {
            "AETHER CODE may run nothing in the project folder.\n".to_string()
        } else {
            format!(
                "AETHER CODE may run these in the project folder:\n\n  {}\n",
                list.join("\n  ")
            )
        });
    };
    let program = program.trim().to_string();
    if program.contains('/') || program.contains('\\') {
        return Err("name the program, not a path to it -- the list matches names".to_string());
    }

    let held = list.iter().any(|entry| entry == &program);
    if add && held {
        return Ok(format!("{program} was already on the list.\n"));
    }
    if !add && !held {
        return Ok(format!("{program} was not on the list.\n"));
    }
    if add {
        list.push(program.clone());
        list.sort();
    } else {
        list.retain(|entry| entry != &program);
    }
    db.set_setting(
        crate::code_workspace::ALLOWLIST_SETTING,
        &serde_json::json!(list),
    )
    .map_err(|e| format!("cannot save the list: {e}"))?;
    Ok(format!(
        "AETHER CODE may {} run {program} in the project folder.\n",
        if add { "now" } else { "no longer" }
    ))
}

fn run_code(conventions: bool, ask: Option<String>, task: Option<String>) -> String {
    if conventions {
        return crate::code_setup::conventions();
    }

    if let Some(question) = ask {
        return run_code_ask(&question, task.as_deref());
    }

    let engine = crate::build_llm_engine();
    let advice = commands::code_advice(&engine);

    let mut out = format!(
        "AURORA1 -- writing code on this machine\n\n{}\n",
        advice.headline
    );

    for (index, step) in advice.steps.iter().enumerate() {
        out.push_str(&format!(
            "\n{}. {}\n   {}\n",
            index + 1,
            step.title,
            step.detail
        ));
        if let Some(command) = &step.command {
            out.push_str(&indented(command));
        }
        if let Some(url) = &step.url {
            out.push_str(&format!("\n       {url}\n"));
        }
    }

    // Only worth listing while there is a choice to make. Once a coding model is here, the
    // model line above the commands already names the one they will be run with.
    if !advice.model_installed {
        out.push_str("\nMODELS FOR THIS MACHINE (the marked one is the recommendation):\n");
        for model in advice.models.iter().filter(|m| m.fits) {
            let mark = if model.recommended { "->" } else { "  " };
            // Which side of the card's line this one falls on. Without it the row above the
            // recommendation looks like an equally good option that the wizard just missed.
            let speed = if model.fits_on_gpu {
                "  [fits on the card]"
            } else {
                ""
            };
            // The second job these can do, said on the row rather than in a footnote: it is
            // the difference between one download and two.
            let both = if model.runs_aether1 {
                "  [also runs AETHER1 itself]"
            } else {
                ""
            };
            out.push_str(&format!(
                "  {mark} {:<22} {:<14} {}{speed}{both}\n",
                model.name, model.download, model.label
            ));
        }
        out.push_str(&format!("\n     {}\n", advice.sized_against));
        out.push_str("\n     Download one with:  ollama pull <name>\n");
    }

    out.push_str(&format!(
        "\nUSING: {}{}\n",
        advice.model,
        if advice.model_installed {
            " (downloaded)"
        } else {
            " (not downloaded yet)"
        }
    ));

    if let Some(current) = &advice.aether1_model {
        out.push_str(&format!(
            "AETHER1 ITSELF IS ON: {current}{}\n",
            if advice.aether1_model_too_small {
                " -- too small to troubleshoot or to drive an agent"
            } else {
                ""
            }
        ));
    }

    for agent in &advice.agents {
        let state = if agent.installed {
            "installed"
        } else {
            "not installed"
        };
        out.push_str(&format!(
            "\n{} -- {state}\n   {}\n",
            agent.label, agent.blurb
        ));
        let steps = if agent.installed {
            &agent.connect
        } else {
            &agent.install
        };
        for step in steps {
            out.push_str(&format!("\n   {}\n", step.title));
            if let Some(command) = &step.command {
                out.push_str(&indented(command));
            }
        }
    }

    out.push_str(
        "\nBefore the first session, put the house rules at the top of your project:\n\
         \n       aether1 code conventions > AGENTS.md\n\
         \nBoth agents read that file every turn, and it does more to keep a local model in\n\
         your style than a bigger model would.\n",
    );
    out
}

/// A command block, indented so it reads as something to paste rather than as prose. A
/// multi-line command keeps its shape, which matters for the ones that write a config file.
fn indented(command: &str) -> String {
    command
        .lines()
        .map(|line| format!("       {line}\n"))
        .collect()
}

/// `aether1 reasoning`, both the showing and the setting.
///
/// A word rather than a switch because there are five answers, and because the difference
/// between them is what gets *sent* -- see `Reasoning`. The round trip through
/// `from_setting`/`as_key` is on purpose: it refuses a typo here instead of storing it and
/// silently leaving reasoning on `auto` at the next turn.
fn run_reasoning(level: Option<&str>) -> Result<String, String> {
    use crate::llm::providers::Reasoning;

    let engine = crate::build_llm_engine();
    let db = engine.db();

    if let Some(asked) = level {
        let wanted = Reasoning::from_setting(asked);
        if wanted.as_key() != asked.trim().to_ascii_lowercase() {
            return Err(format!(
                "no reasoning level called {asked:?} -- it is one of off, auto, low, medium, high"
            ));
        }
        db.set_setting(
            crate::llm::REASONING_SETTING,
            &serde_json::Value::String(wanted.as_key().to_string()),
        )
        .map_err(|e| e.to_string())?;
    }

    let current =
        Reasoning::from_setting(&db.get_setting_string(crate::llm::REASONING_SETTING, "auto"));
    Ok(format!(
        "Reasoning is {}.\n{}",
        current.as_key(),
        match current {
            Reasoning::Off =>
                "The model is told not to think where it can be told, and any \
                               thinking it does anyway is taken out of the answer and not \
                               shown.",
            Reasoning::Auto =>
                "Thinking is switched on for a local model whose server says \
                                it can think, and reasoning is shown whenever a model \
                                produces any. Nothing is asked of a provider that might \
                                refuse the request for asking.",
            Reasoning::Low | Reasoning::Medium | Reasoning::High =>
                "Every provider that takes an effort level is asked for this one, and a \
                 model that cannot reason is made to think on paper first -- one extra \
                 pass per turn, shown in the reasoning panel. Cloud providers bill for \
                 both.",
        }
    ))
}

/// `aether1 models`, both the showing and the setting.
///
/// The showing is the important half: step 19's whole claim is that "which model for which
/// job" reads back as a sentence the operator can check, and a list they can see is what
/// makes that true rather than a thing the design asserts about itself.
/// `tune`: score one of AETHER1's own prompts, and optionally let a local model reword it.
///
/// Everything here happens on this machine. The judge is the small model the router already
/// uses, the rewriter is the largest model installed -- sorting a question and rewriting a
/// page of instructions are different jobs -- and nothing is sent anywhere.
fn run_tune(
    adapter: Option<&str>,
    run: bool,
    revert: bool,
    rounds: usize,
) -> Result<String, String> {
    use crate::llm::tuning::{self, Adapter};

    let engine = crate::build_llm_engine();
    let db = engine.db();

    let Some(name) = adapter else {
        let mut out =
            String::from("Prompts that can be scored against cases with known answers:\n");
        for adapter in Adapter::ALL {
            let history = tuning::history(db, *adapter);
            let (cases, _) = tuning::cases(db, *adapter);
            let standing = match history.active_version() {
                Some(version) => format!(
                    "a tuned wording from {}, {}/{} on {}",
                    version.made, version.passed, version.cases, version.model
                ),
                None => "the wording AETHER1 shipped with".to_string(),
            };
            out.push_str(&format!(
                "\n  {:<8} {}\n           in force: {standing}\n           {} case{}, {} wording{} tried\n",
                adapter.key(),
                adapter.describes(),
                cases.len(),
                if cases.len() == 1 { "" } else { "s" },
                history.versions.len(),
                if history.versions.len() == 1 { "" } else { "s" },
            ));
        }
        out.push_str(
            "\nRun `aether1 tune <name>` to score what is in force, or \
             `aether1 tune <name> run` for a round of rewriting.\n",
        );
        return Ok(out);
    };

    let Some(adapter) = Adapter::from_key(name) else {
        return Err(format!(
            "no prompt called {name:?} -- it is one of {}",
            Adapter::ALL
                .iter()
                .map(|a| a.key())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    };

    if revert {
        tuning::revert(db, adapter)?;
        return Ok(format!(
            "{} is back to the wording AETHER1 shipped with. The wordings that were tried \
             are still recorded, so nothing is lost.",
            adapter.key()
        ));
    }

    // The two models this needs, and the refusals if they are not there. Said before any
    // scoring starts: a round that discovers halfway through that it cannot ask for a
    // rewrite has spent somebody's time to tell them something it knew at the beginning.
    let available = crate::llm::auto::candidates(db);
    if available.local.is_empty() {
        return Err(format!(
            "nothing answered at {}, and all of this runs on a model on this machine. Start \
             your model server and try again.",
            available.endpoint
        ));
    }
    let judge_model = tuning::judge_model_for(db, &available)
        .ok_or_else(|| "no model to score with".to_string())?;
    let rewrite_model = tuning::rewriter_model_for(&available)
        .ok_or_else(|| "no model to reword with".to_string())?;

    let (cases, problem) = tuning::cases(db, adapter);
    let mut out = String::new();
    if let Some(problem) = problem {
        // Printed rather than returned: the run still happens against the shipped cases,
        // and they have to know the set they are reading about is not the one they meant.
        out.push_str(&format!("Your own cases were not read -- {problem}\n\n"));
    }
    out.push_str(&format!(
        "{} case{} -- {} scoring, {} rewording.\n",
        cases.len(),
        if cases.len() == 1 { "" } else { "s" },
        judge_model,
        rewrite_model,
    ));
    if let Some(path) = tuning::cases_path(db, adapter) {
        out.push_str(&format!("Add your own cases in {}.\n", path.display()));
    }
    println!("{out}");
    out.clear();

    let judge = tuning::LocalJudge {
        provider: available.local_provider,
        endpoint: available.endpoint.clone(),
        model: judge_model,
        schema: crate::llm::auto::schema(),
    };

    if !run {
        // Score only. The cases it fails are the whole output: they are what a wording
        // would have to fix, and reading them is how somebody decides whether the cases or
        // the prompt is the thing that is wrong.
        let score = tuning::score(&judge, &tuning::text(db, adapter), &cases, &mut |outcome| {
            println!("{}", tune_line(outcome));
        });
        out.push_str(&format!("\n{}/{} cases.\n", score.passed(), score.cases()));
        if score.passed() < score.cases() {
            out.push_str("Run `aether1 tune ");
            out.push_str(adapter.key());
            out.push_str(" run` to try a different wording against the same cases.\n");
        }
        return Ok(out);
    }

    let rewriter = |prompt: &str| tuning::reword_with(&available, &rewrite_model, prompt);
    for round in 1..=rounds {
        println!("\n--- round {round} of {rounds}");
        let outcome = tuning::run_round(db, adapter, &judge, &rewriter, &cases, &mut |line| {
            println!("{line}");
        })?;
        println!("{}", outcome.verdict);
        if round == 1 {
            out.push_str(&format!(
                "Started from {}/{} cases.\n",
                outcome.baseline.passed(),
                outcome.baseline.cases()
            ));
        }
        if outcome.kept {
            println!("  ...so this is the wording in force from now on.");
        }
        if outcome.candidate.is_none() {
            // Nothing was tried, so trying again changes nothing -- a loop that kept going
            // here would be a loop printing the same refusal twenty times.
            out.push_str(&format!(
                "Stopped after round {round}: {}\n",
                outcome.verdict
            ));
            return Ok(out);
        }
    }

    let history = tuning::history(db, adapter);
    out.push_str(&match history.active_version() {
        Some(version) => format!(
            "\nIn force now: a tuned wording scoring {}/{} on {}. \
             `aether1 tune {} revert` puts the shipped one back.\n",
            version.passed,
            version.cases,
            version.model,
            adapter.key()
        ),
        None => format!(
            "\nStill the wording AETHER1 shipped with -- nothing tried beat it. \
             {} wording{} recorded.\n",
            history.versions.len(),
            if history.versions.len() == 1 { "" } else { "s" }
        ),
    });
    Ok(out)
}

/// One case's result, for a terminal.
fn tune_line(outcome: &crate::llm::tuning::Outcome) -> String {
    let message: String = outcome.message.chars().take(60).collect();
    if let Some(why) = &outcome.failed {
        format!("  ! {message} -- no usable answer ({why})")
    } else if outcome.wrong.is_empty() {
        format!("  . {message}")
    } else {
        format!("  x {message} -- wrong: {}", outcome.wrong.join(", "))
    }
}

fn run_models(persona: Option<String>, model: Option<String>) -> Result<String, String> {
    use crate::llm::routing;
    use crate::llm::Persona;

    let engine = crate::build_llm_engine();
    let db = engine.db();

    if let (Some(name), Some(model)) = (persona.as_deref(), model.as_deref()) {
        let persona = Persona::from_key(name);
        // from_key falls back rather than failing, so a typo would silently set the
        // default persona's model. Checked here, where there is someone to tell.
        if persona.key() != name.to_ascii_lowercase() {
            return Err(format!(
                "no speciality called {name:?} -- run `aether1 models` to see the names"
            ));
        }
        let clearing = matches!(model.to_ascii_lowercase().as_str(), "clear" | "none" | "-");
        routing::set_choice(db, &persona, (!clearing).then_some(model))?;
        return Ok(if clearing {
            format!(
                "\"{}\" no longer has a model of its own; it will use the suggestion, or the \
                 general model where nothing suits it.",
                persona.speciality()
            )
        } else {
            format!("\"{}\" will run on {model}.", persona.speciality())
        });
    }

    let endpoint = db.get_setting_string("llm_endpoint", "http://localhost:11434");
    let available = crate::model_scanner::models_at(&endpoint);
    let speeds = routing::measured_speeds(db);

    let mut out = match &available {
        Some(models) if models.is_empty() => format!(
            "{endpoint} answered but has no models loaded, so every speciality falls back to \
             the general model.\n"
        ),
        Some(models) => format!(
            "{} model{} available at {endpoint}:\n",
            models.len(),
            if models.len() == 1 { "" } else { "s" }
        ),
        None => format!(
            "Nothing answered at {endpoint}, so this is what is stored rather than what is \
             running.\n"
        ),
    };

    let available = available.unwrap_or_default();
    for persona in Persona::all() {
        let choice = routing::resolve(db, &persona, &available, &speeds);
        let line = match (&choice.model, &choice.reason) {
            (Some(model), routing::Reason::Chosen) => format!("{model}  (your choice)"),
            (Some(model), routing::Reason::Suggested) => format!("{model}  (suggested)"),
            (Some(model), routing::Reason::Missing(gone)) => {
                format!("{model}  (suggested -- your {gone} is not installed)")
            }
            (None, routing::Reason::Missing(gone)) => {
                format!("the general model  (your {gone} is not installed)")
            }
            // Reason::General carries no model by construction, and a Some here would mean
            // resolve() had changed underneath this; say what is true rather than assume.
            (Some(model), routing::Reason::General) => model.clone(),
            (None, _) => "the general model".to_string(),
        };
        out.push_str(&format!(
            "\n    {:<16} {}\n    {:<16} {line}\n",
            persona.key(),
            persona.speciality(),
            ""
        ));
    }
    out.push_str(
        "\nRun `aether1 models <speciality> <model>` to point one at a model, or \
         `aether1 models <speciality> clear` to go back to the suggestion.",
    );
    Ok(out)
}

/// `aether1 doctor`: the report, and -- with --fix -- the repairs, one asked-for question at a
/// time.
///
/// The asking happens here rather than in doctor.rs on purpose. `doctor::apply` is the act,
/// and the operator's y is what calls it; keeping the prompt in the interface means there is
/// no code path anywhere that can repair something without a person having answered. On a
/// pipe there is nobody to answer, so nothing is changed and the report says what it would
/// have offered.
fn run_doctor(
    fix: bool,
    heal: bool,
    json: bool,
    report: Option<Option<String>>,
    replay: Option<String>,
) -> Result<String, String> {
    use crate::doctor;

    // A recorded observation from another machine: judged, never repaired. This is the whole
    // reason the observation is a data structure -- a fault seen once on somebody's desktop
    // can be read here, and in a test, on a machine that never had it.
    if let Some(path) = replay {
        let raw =
            std::fs::read_to_string(&path).map_err(|e| format!("could not read {path}: {e}"))?;
        // The file may be a whole --report bundle, which is prose with the observation at the
        // end; take the JSON out of it rather than making the operator edit the file.
        let observation = match raw.find('{') {
            Some(at) => &raw[at..],
            None => raw.as_str(),
        };
        let health = doctor::replay(observation)?;
        return Ok(format!(
            "Judging an observation recorded elsewhere -- nothing here was looked at.\n\n{}",
            render_health(&health)
        ));
    }

    let engine = crate::build_llm_engine();
    // Facts::default(): the window, the tray registration and the watcher's poll are facts
    // about the running desktop process, and this is not it. The report says so per check
    // rather than guessing.
    let (observation, health) = doctor::report(engine.db(), &doctor::Facts::default());

    if json {
        let bundle = serde_json::json!({ "observation": observation, "health": health });
        return serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string());
    }

    if let Some(target) = report {
        let text = doctor::bug_report(&observation, &health);
        let path = match target {
            Some(path) => std::path::PathBuf::from(path),
            None => std::env::temp_dir().join("aether1-doctor-report.txt"),
        };
        std::fs::write(&path, &text)
            .map_err(|e| format!("could not write {}: {e}", path.display()))?;
        return Ok(format!(
            "Written to {}.\n\nIt goes nowhere on its own. Read it before you send it \
             anywhere -- it names paths, the model you use and the programs installed here -- \
             and `aether1 doctor --replay` on that file judges it again anywhere.",
            path.display()
        ));
    }

    if heal {
        // Typing `--heal` is the go-ahead, which is why nothing is asked here. A terminal is
        // also the one place this can be asked for on a machine whose window will not open,
        // which is a fair part of why it exists.
        let attended = doctor::attend(&engine, &doctor::Facts::default(), None);
        return Ok(format!(
            "AURORA1 -- fixing what it can\n\n{}",
            attended.as_report()
        ));
    }

    let mut out = render_health(&health);
    if fix {
        out.push_str(&run_doctor_fixes(&engine, &health));
    } else if health.checks.iter().any(|check| check.repair.is_some()) {
        out.push_str(
            "\nSome of this AETHER1 can repair itself. Run `aether1 doctor --fix` to be asked \
             about each one, or `aether1 doctor --heal` to have it make them all.\n",
        );
    }
    Ok(out)
}

/// The report as an operator reads it: the broken things first, each with what is true and
/// what to do, then the ones that are fine as one line each.
fn render_health(health: &crate::doctor::Health) -> String {
    use crate::doctor::Verdict;

    let mut out = format!("AURORA1 -- is it working?\n\n{}\n", health.headline);

    for check in health.checks.iter().filter(|c| c.verdict != Verdict::Ok) {
        out.push_str(&format!(
            "\n[{}] {}\n     {}\n",
            check.verdict.mark(),
            check.title,
            check.detail
        ));
        for step in &check.steps {
            out.push_str(&format!(
                "\n     -> {}\n        {}\n",
                step.title, step.detail
            ));
            if let Some(command) = &step.command {
                out.push_str(&indented(command));
            }
            if let Some(url) = &step.url {
                out.push_str(&format!("\n       {url}\n"));
            }
        }
    }

    let working: Vec<&str> = health
        .checks
        .iter()
        .filter(|c| c.verdict == Verdict::Ok)
        .map(|c| c.title)
        .collect();
    if !working.is_empty() {
        out.push_str(&format!("\nWorking: {}\n", working.join(", ")));
    }

    for line in &health.repeated {
        out.push_str(&format!("\n[!!] {line}\n"));
    }

    out
}

/// The repairs, offered one at a time. Returns what happened, to be appended to the report.
fn run_doctor_fixes(engine: &crate::llm::LlmEngine, health: &crate::doctor::Health) -> String {
    use crate::doctor::RepairKind;

    let repairable: Vec<_> = health
        .checks
        .iter()
        .filter_map(|check| check.repair.clone().map(|repair| (check.id, repair)))
        .collect();
    if repairable.is_empty() {
        return "\nThere is nothing here AETHER1 knows how to repair by itself.\n".to_string();
    }

    let mut out = String::from("\nREPAIRS\n");
    for (check, repair) in repairable {
        out.push_str(&format!("\n  {}\n     {}\n", repair.title, repair.detail));
        match &repair.kind {
            // Never run from here, whatever the operator answers: the command needs root, and
            // AETHER1 holding a password is a bigger change to this program than any package.
            RepairKind::HandOver { command } => {
                out.push_str(&format!("\n     Run it yourself:\n{}", indented(command)));
                continue;
            }
            RepairKind::InApp => {
                out.push_str(
                    "\n     This one only the running app can do -- open AETHER1 and press it \
                     in Settings -> Diagnostics.\n",
                );
                continue;
            }
            RepairKind::Run => {}
        }

        // Nothing is changed on a pipe. A script that ran `aether1 doctor --fix` in a cron job
        // would otherwise be exactly the silent auto-repair this is not.
        if !std::io::stdin().is_terminal() {
            out.push_str(
                "\n     Not changed: there is no terminal here to ask. Run this from a shell \
                 and answer y.\n",
            );
            continue;
        }

        match ask_yes("     Do this now? [y/N] ") {
            Ok(false) => {
                out.push_str("\n     Left alone.\n");
                continue;
            }
            Err(error) => {
                out.push_str(&format!("\n     Not changed: {error}\n"));
                continue;
            }
            Ok(true) => {}
        }

        match crate::doctor::apply(engine, check, repair.id) {
            Ok(outcome) => {
                out.push_str(&format!("\n     {}\n", outcome.message));
                // The re-check is what makes this a repair rather than a hope, so it is
                // reported whether it is good news or not.
                if let (Some(verdict), Some(detail)) = (outcome.rechecked, outcome.recheck_detail) {
                    out.push_str(&format!("     Afterwards: [{}] {detail}\n", verdict.mark()));
                }
            }
            Err(error) => out.push_str(&format!("\n     {error}\n")),
        }
    }
    out
}

/// One yes-or-no question on the terminal. Anything but a y is a no, because the expensive
/// mistake here is acting on a keypress somebody did not mean.
fn ask_yes(question: &str) -> Result<bool, String> {
    use std::io::Write;
    print!("{question}");
    std::io::stdout()
        .flush()
        .map_err(|e| format!("could not ask: {e}"))?;
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .map_err(|e| format!("could not read your answer: {e}"))?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn run_crashes() -> Result<String, String> {
    use crate::watchers::crash::{self, Availability};

    let reader = crash::reader_for_this_machine();
    if let Availability::Unavailable(reason) = reader.availability() {
        return Err(reason);
    }

    // A week: long enough that a crash from Friday is still findable on Monday, short
    // enough that the list is a list rather than a history.
    let week = 7 * 24 * 60 * 60;
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
        .saturating_sub(week);

    let crashes = reader.crashes_since(since)?;
    if crashes.is_empty() {
        return Ok("Nothing has crashed on this machine in the past week.".to_string());
    }

    let engine = crate::build_llm_engine();
    let muted = crash::muted_programs(engine.db().get_setting(crash::MUTED_SETTING).ok().flatten());

    let mut out = format!(
        "{} crash{} in the past week, oldest first:\n",
        crashes.len(),
        if crashes.len() == 1 { "" } else { "es" }
    );
    for crash in &crashes {
        let ago = how_long_ago(since_then(crash.at));
        let muted_note = if crash::is_muted(&crash.program, &muted) {
            "  (muted)"
        } else {
            ""
        };
        out.push_str(&format!("\n    {} -- {ago}{muted_note}", crash.headline()));
    }
    out.push_str("\n\nRun `aether1 status --events` for the wider sweep of the system log.");
    Ok(out)
}

/// Seconds between a unix timestamp and now, floored at zero so a clock that has moved
/// backwards reports "just now" rather than a wild number.
fn since_then(at: u64) -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
        .saturating_sub(at)
}

fn run_say(text: Option<String>, voice: Option<String>, play: bool) -> Result<String, String> {
    let text = text_or_stdin(text, "say")?;
    // Engine and voice come from settings, so the CLI sounds like whatever the HUD sounds
    // like -- including using the local engine when one is installed.
    let engine = crate::build_llm_engine();
    let voice = voice.or_else(|| Some(engine.db().get_setting_string("voice_name", DEFAULT_VOICE)));
    let path = commands::synthesize_speech(&engine, &text, voice.as_deref())?;
    if play {
        play_audio(
            &path,
            &engine.db().get_setting_string("audio_output_device", ""),
        )?;
        Ok(String::new())
    } else {
        Ok(path.display().to_string())
    }
}

fn run_discover(timeout_secs: u64) -> Result<String, String> {
    let peers = crate::discovery::discover(std::time::Duration::from_secs(timeout_secs))?;
    if peers.is_empty() {
        return Ok(format!(
            "No other AETHER1 instances answered within {timeout_secs}s. \
             (Nothing is on the LAN to find until another machine runs `aether1 announce`.)"
        ));
    }
    let mut lines = vec![format!("Found {} instance(s):", peers.len())];
    for peer in peers {
        let addresses = peer
            .addresses
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "  {} -- {}:{} ({addresses})",
            peer.instance_name, peer.host, peer.port
        ));
        for (key, value) in &peer.properties {
            lines.push(format!("      {key} = {value}"));
        }
    }
    Ok(lines.join("\n"))
}

fn run_announce(name: Option<String>, port: Option<u16>) -> Result<String, String> {
    let name = name
        .or_else(sysinfo::System::host_name)
        .unwrap_or_else(|| "aether1".to_string());
    let port = port.unwrap_or(8378);
    println!(
        "Announcing this machine as {name:?} on port {port} ({}) -- Ctrl+C to stop.",
        crate::discovery::SERVICE_TYPE
    );
    let version = crate::APP_VERSION;
    let _announcement = crate::discovery::announce(&name, port, &[("version", version)])?;
    // Nothing else to do -- the mDNS daemon answers queries on its own background thread
    // for as long as `_announcement` is alive, which is until this process exits.
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

fn run_pair() -> Result<String, String> {
    let (phrase, unpaired) = crate::serve_auth::rotate()?;
    let devices = match unpaired {
        0 => String::new(),
        1 => "One device was unpaired and will have to pair again. ".to_string(),
        many => format!("{many} devices were unpaired and will have to pair again. "),
    };
    Ok(format!(
        "New --lan pairing phrase (shown once -- write it down now):\n\n    {phrase}\n\n\
         {devices}Any phrase paired before this no longer works. Type this one into another \
         AETHER1 instance's pairing prompt to let it reach this machine.\n\n\
         The phrase is only accepted bound to this machine's certificate, which is what the \
         app's own pairing sends, so it cannot be POSTed to /api/pair as it stands and \
         cannot be collected by anything answering on the network in this machine's name. \
         To pair from a browser instead, ask this machine for a one-time code.\n\n\
         To cut off one machine rather than all of them, use `aether1 devices` and \
         `aether1 revoke <id>` instead."
    ))
}

/// How long ago, in the roughest units that still mean something. A device list is read to
/// answer "which one is the laptop I lent out", and an exact timestamp helps with that less
/// than "yesterday" does.
fn how_long_ago(seconds: u64) -> String {
    match seconds {
        0..=90 => "just now".to_string(),
        91..=5399 => format!("{} minutes ago", seconds / 60),
        5400..=86_399 => format!("{} hours ago", seconds / 3600),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

fn run_devices() -> Result<String, String> {
    let auth = crate::serve_auth::open_devices()?;
    let devices = auth.list_devices();
    // Whose each device is, said plainly: an operator who has just taken somebody out of
    // the household wants to see which machines that left behind. The engine is built for
    // its database alone, the same way `aether1 doctor` does it.
    let engine = crate::build_llm_engine();
    if devices.is_empty() {
        return Ok("No devices are paired with this machine.".to_string());
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let mut out = format!(
        "{} device{} paired with this machine:\n",
        devices.len(),
        if devices.len() == 1 { "" } else { "s" }
    );
    for device in devices {
        let ago = how_long_ago(now.saturating_sub(device.paired_at));
        let whose = crate::members::describe_device_owner(&device.owner, engine.db());
        out.push_str(&format!(
            "\n    {}  {}  ({whose}, paired {ago})",
            device.id, device.label
        ));
    }
    out.push_str(
        "\n\nRun `aether1 revoke <id>` to take one device's access away, or \
         `aether1 revoke all` to take every one.",
    );
    Ok(out)
}

fn run_revoke(id: &str) -> Result<String, String> {
    let auth = crate::serve_auth::open_devices()?;
    // A device id is eight hex characters, so "all" can never be one of them and is safe to
    // read as the word. It is the lost-the-laptop door: everything re-pairs, but the phrase
    // you have written down stays the phrase. Rotating is the harsher `aether1 pair`.
    if id == "all" {
        let count = auth.revoke_all_devices()?;
        return Ok(match count {
            0 => "Nothing was paired, so nothing was revoked.".to_string(),
            1 => "Revoked the one paired device. The phrase still works, so it can pair again."
                .to_string(),
            _ => format!(
                "Revoked all {count} paired devices. The phrase is unchanged, so each one can \
                 pair again with it."
            ),
        });
    }
    match auth.revoke_device(id)? {
        Some(label) => Ok(format!(
            "Revoked {id} ({label}). Every other paired device still works; that one has to \
             pair again with the phrase."
        )),
        None => Err(format!(
            "no device with the id {id} -- run `aether1 devices` to see what is paired"
        )),
    }
}

/// One row of `aether1 installs`: the id to name it by, what it is, and where it stands
/// against the copy that is running.
fn render_install(
    install: &crate::installs::Install,
    running: Option<&crate::installs::Version>,
) -> String {
    use crate::installs::Standing;
    let note = match crate::installs::standing(install, running) {
        Standing::Running => "the copy you are running".to_string(),
        Standing::Stale => "older than the one you are running".to_string(),
        Standing::Duplicate => {
            "the same build as the one you are running, in a second place".to_string()
        }
        Standing::Newer => "newer than the one you are running -- left alone".to_string(),
        Standing::Unknown => "cannot tell how old this one is".to_string(),
        Standing::Keep(why) => format!("kept: {why}"),
    };
    format!(
        "\n    {}  {}\n              {note}",
        install.id,
        install.describe()
    )
}
/// `aether1 signin`: the device flow with a terminal in front of it. Prints the code, opens
/// nothing, and waits.
///
/// The browser is the operator's to open. A CLI that launches one is a CLI that cannot be run
/// over ssh, which is exactly the machine most likely to be updated from a terminal.
fn run_sign_in() -> Result<String, String> {
    if !crate::github_auth::configured() {
        return Err(crate::github_auth::SignInError::NotConfigured.message());
    }
    if crate::github_auth::signed_in() {
        return Ok(
            "Already signed in. `aether1 signout` first if you want to sign in as somebody else."
                .to_string(),
        );
    }
    let code = crate::github_auth::start(crate::USER_AGENT).map_err(|e| e.message())?;
    // Printed and flushed before the wait begins, not after: the whole point of this output is
    // that it is read while the polling happens.
    println!(
        "Open {} and enter this code:\n\n    {}\n\nWaiting for it to be approved (Ctrl-C to stop)...",
        code.verification_uri, code.user_code
    );
    use std::io::Write as _;
    let _ = std::io::stdout().flush();

    let token =
        crate::github_auth::wait_for_token(&code, crate::USER_AGENT).map_err(|e| e.message())?;
    let storage = crate::github_auth::store_token(&token)?;
    // Where the token went is said out loud rather than assumed. On a box with no Secret
    // Service running -- a headless one, which is a real case here -- it lands in a 0600 file
    // instead, and a file is not a keychain however much it would be convenient to call it one.
    Ok(match storage {
        crate::github_auth::Storage::Keychain => {
            "Signed in. The token is in this machine's keychain.".to_string()
        }
        crate::github_auth::Storage::File => format!(
            "Signed in. This machine has no keychain service running, so the token is in a \
             file only you can read: {}",
            crate::project_root()
                .join("backend")
                .join("github_token")
                .display()
        ),
        crate::github_auth::Storage::None => "Signed in.".to_string(),
    })
}

fn run_sign_out() -> String {
    if crate::github_auth::clear_token() {
        "Signed out. New versions will not be checked for until you sign in again.".to_string()
    } else {
        "Nothing to sign out of.".to_string()
    }
}

/// `aether1 verify <file>`: the signature check on its own, for a bundle that did not come
/// through the download. The `.minisig` is expected beside it, which is how the release
/// attaches it and how anyone copying one would carry it.
fn run_verify(path: &str) -> Result<String, String> {
    let file = crate::paths::expand_home(path);
    if !file.exists() {
        return Err(format!("there is no file at {}", file.display()));
    }
    let signature = std::path::PathBuf::from(format!("{}.minisig", file.display()));
    if !signature.exists() {
        return Err(format!(
            "no signature beside it -- {} has to be there too, and it is attached to the \
             release next to the bundle",
            signature.display()
        ));
    }
    crate::releases::verify_file(&file, &signature)
        .map(|()| {
            format!(
                "{} is signed by the key built into this copy of AETHER1.",
                file.display()
            )
        })
        .map_err(|e| e.message())
}

/// `aether1 update`: the comparison, and with `download`, the fetch. Never the install -- see
/// releases.rs for why half a gigabyte replacing the running app is the operator's own last
/// step.
/// The release's change lines as a block to drop into a message, or nothing at all.
///
/// Said before the download instruction, not after: the operator is deciding whether to
/// replace a copy that works, and a list printed under the command they have already run is
/// a list they read too late. Silent when the release carried no notes -- an empty "What
/// changed:" heading claims to have answered a question it did not.
fn changes_block(changes: &[String]) -> String {
    if changes.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n\nWhat changed:\n");
    for change in changes {
        out.push_str(&format!("  - {change}\n"));
    }
    out
}

fn run_update(download: bool) -> Result<String, String> {
    let mode = crate::releases::mode();
    if mode == crate::releases::Mode::Checkout {
        return Ok(
            "This is a git checkout, so its update is `git pull` and a rebuild -- which is a \
             better update than downloading a bundle of your own work. The tray's Check for \
             Updates does both."
                .to_string(),
        );
    }
    /* The release check is an outbound request, and `net::require_online` refuses one until
    an entry point has handed the egress gate the settings database. Every other CLI
    subcommand gets that for free by building an engine; this one needed none, so it asked
    GitHub without a policy installed and the gate failed closed -- "Aether1 has not loaded
    its network policy yet ... This is a bug rather than a setting", which it was.

    It was invisible from a checkout, because `Mode::Checkout` returns above before anything
    reaches the network. So the one shape of install that has a release to update *to* was
    the only one that could hit it, and `aether1 update` has never worked there. The engine
    is built for its side effect, which also gets local-only mode honoured here: an operator
    who has nailed this machine shut is told so, instead of being told to file a bug. */
    let _engine = crate::build_llm_engine();
    let release =
        crate::releases::latest(crate::UPDATE_REPO, crate::USER_AGENT).map_err(|e| e.message())?;
    let running = crate::APP_VERSION;
    let newer = crate::releases::is_newer(running, &release.tag);

    if newer == Some(false) {
        return Ok(format!(
            "Up to date: running {running}, and {} is the latest release.{}",
            release.tag,
            changes_block(&release.changes)
        ));
    }
    if newer.is_none() {
        return Ok(format!(
            "The latest release is tagged {}, which is not a version this can compare {running} \
             against. {}",
            release.tag, release.html_url
        ));
    }

    let asset = release.asset.as_ref();
    if !download {
        let size = asset
            .map(|a| format!(" ({:.1} GB)", a.size as f64 / 1_000_000_000.0))
            .unwrap_or_default();
        return Ok(format!(
            "{} is out; you are running {running}.\n{}{}\n\nRun `aether1 update download` to \
             fetch it{size}. Nothing installs itself: you get a file whose signature has been \
             checked.",
            release.tag,
            changes_block(&release.changes),
            release.html_url
        ));
    }

    let asset = asset.ok_or_else(|| {
        format!(
            "release {} has no bundle for this platform attached to it",
            release.tag
        )
    })?;
    // A progress line rather than a bar: this is stdout, possibly a log file, and a redrawn
    // bar in a log file is a thousand lines of nothing.
    let mut last_decile = 0;
    let path = crate::releases::download_and_verify(
        crate::UPDATE_REPO,
        asset,
        crate::USER_AGENT,
        |done, total| {
            if total == 0 {
                return;
            }
            let decile = done * 10 / total;
            if decile > last_decile {
                last_decile = decile;
                println!("  {}%", decile * 10);
            }
        },
    )
    .map_err(|e| e.message())?;

    Ok(format!(
        "Downloaded and its signature checked:\n\n    {}\n\nRun it when you are ready. AETHER1 \
         does not install it for you.",
        path.display()
    ))
}

fn run_installs(target: Option<&str>) -> Result<String, String> {
    use crate::installs::Machine as _;
    let machine = crate::installs::ThisMachine;
    let found = crate::installs::detect(&machine);
    let running = machine.running_version();
    match target {
        None => {
            if found.is_empty() {
                return Ok("No copy of AETHER1 was found anywhere this knows to look.".to_string());
            }
            let mut out = format!(
                "{} cop{} of AETHER1 on this machine:\n",
                found.len(),
                if found.len() == 1 { "y" } else { "ies" }
            );
            for install in &found {
                out.push_str(&render_install(install, running.as_ref()));
            }
            let stale = crate::installs::others(&found, running.as_ref());
            out.push_str(
                match stale.len() {
                    0 => "\n\nNothing here is worth removing.".into(),
                    1 => "\n\nRun `aether1 installs remove <id>` to take the older one away, or \
                      `aether1 installs remove old` to do the same thing without typing the id."
                        .to_string(),
                    n => format!(
                        "\n\nRun `aether1 installs remove <id>` to take one away, or \
                     `aether1 installs remove old` to take all {n} of them."
                    ),
                }
                .as_str(),
            );
            Ok(out)
        }
        Some("old") => {
            let stale = crate::installs::others(&found, running.as_ref());
            if stale.is_empty() {
                return Ok("Nothing to remove: this is the only copy of AETHER1 here.".to_string());
            }
            let mut out = String::new();
            for install in &stale {
                match crate::installs::remove(install, &machine) {
                    Ok(outcome) => out.push_str(&render_outcome(install, &outcome)),
                    Err(message) => out.push_str(&format!("\n    {} -- {message}", install.id)),
                }
            }
            Ok(out.trim_start_matches('\n').to_string())
        }
        Some(id) => {
            let install = found
                .iter()
                .find(|install| install.id == id)
                .ok_or_else(|| {
                    format!("no copy with the id {id} -- run `aether1 installs` to see them")
                })?;
            let outcome = crate::installs::remove(install, &machine)?;
            Ok(render_outcome(install, &outcome)
                .trim_start_matches('\n')
                .to_string())
        }
    }
}

/// What actually happened, said plainly -- two of the three outcomes did not delete
/// anything, and the difference between "it is gone" and "it is gone once you run this"
/// is the whole message.
fn render_outcome(
    install: &crate::installs::Install,
    outcome: &crate::installs::Outcome,
) -> String {
    use crate::installs::Outcome;
    match outcome {
        Outcome::Removed { paths } => format!(
            "\nRemoved {} ({} file{} deleted). Your vault, conversations and settings were not \
             touched.",
            install.path.display(),
            paths.len(),
            if paths.len() == 1 { "" } else { "s" }
        ),
        Outcome::Ran { command } => {
            format!("\nRan {command} to uninstall {}.", install.path.display())
        }
        Outcome::HandedOver { command } => format!(
            "\n{} is not AETHER1's to delete. Run this to remove it:\n    {command}",
            install.path.display()
        ),
    }
}

/// Runs a headless invocation and returns the process exit code. `App`, `Serve`, `Window`,
/// `Face`, `TypeAnswer` and `Ask` are handled by main() and are a no-op here.
pub fn run(invocation: Invocation) -> i32 {
    let result = match invocation {
        Invocation::App
        | Invocation::Serve { .. }
        | Invocation::Window { .. }
        | Invocation::Face
        | Invocation::TypeAnswer
        | Invocation::Ask => Ok(String::new()),
        Invocation::Help => Ok(usage()),
        Invocation::Version => Ok(format!(
            "{} ({})",
            crate::APP_VERSION,
            crate::short_hash(crate::BUILT_COMMIT)
        )),
        Invocation::Prompt { text, session } => run_prompt(text, session),
        Invocation::Status { json, events } => Ok(run_status(json, events)),
        Invocation::Diagnostics => Ok(run_diagnostics()),
        Invocation::Crashes => run_crashes(),
        Invocation::Doctor {
            fix,
            heal,
            json,
            report,
            replay,
        } => run_doctor(fix, heal, json, report, replay),
        Invocation::Code {
            conventions,
            ask,
            task,
        } => Ok(run_code(conventions, ask, task)),
        Invocation::CodeTasks => Ok(run_code_tasks()),
        Invocation::CodePerms { grant, on } => run_code_perms(grant, on),
        Invocation::CodeEffective => run_code_effective(),
        Invocation::CodeBrain => run_code_brain(),
        Invocation::CodeDo { task, session } => run_code_do(task, session),
        Invocation::CodeWorkspace { path } => run_code_workspace(path),
        Invocation::CodeSandbox { unconfined, on } => run_code_sandbox(unconfined, on),
        Invocation::CodeCheckpoints { revert, which } => run_code_checkpoints(revert, which),
        Invocation::CodeNet { allow } => run_code_net(allow),
        Invocation::CodeLevel { level } => run_code_level(level),
        Invocation::CodeShare {
            path,
            write,
            remove,
        } => run_code_share(path, write, remove),
        // Handled in main before this point; listed so the match stays exhaustive.
        Invocation::NetRelay { .. } => Ok(String::new()),
        // Both of these are handled in `main` before anything else this program does, so
        // reaching here means a caller built one by hand. Nothing to print.
        Invocation::ReadPdf { .. } => Ok(String::new()),
        Invocation::CodeRunAllow { program, add } => run_code_run_allow(program, add),
        Invocation::Models { persona, model } => run_models(persona, model),
        Invocation::Reasoning { level } => run_reasoning(level.as_deref()),
        Invocation::Tune {
            adapter,
            run,
            revert,
            rounds,
        } => run_tune(adapter.as_deref(), run, revert, rounds),
        Invocation::Flow { state, line } => run_flow(state.as_deref(), line.as_deref()),
        Invocation::Words {
            word,
            said_as,
            drop,
        } => run_words(word.as_deref(), said_as.as_deref(), drop),
        Invocation::SignIn => run_sign_in(),
        Invocation::SignOut => Ok(run_sign_out()),
        Invocation::Update { download } => run_update(download),
        Invocation::Verify { path } => run_verify(&path),
        Invocation::Installs { remove } => run_installs(remove.as_deref()),
        Invocation::Say { text, voice, play } => run_say(text, voice, play),
        Invocation::Discover { timeout_secs } => run_discover(timeout_secs),
        Invocation::Announce { name, port } => run_announce(name, port),
        Invocation::Pair => run_pair(),
        Invocation::Devices => run_devices(),
        Invocation::Revoke { id } => run_revoke(&id),
        Invocation::Invalid(message) => {
            eprintln!("{}: {message}\n\n{}", invoked_as(), usage());
            return 2;
        }
    };

    match result {
        Ok(output) => {
            if !output.is_empty() {
                println!("{output}");
            }
            0
        }
        Err(message) => {
            eprintln!("aether1: {message}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args(args: &[&str]) -> Invocation {
        let argv: Vec<String> = std::iter::once("aether1")
            .chain(args.iter().copied())
            .map(String::from)
            .collect();
        parse(&argv)
    }

    fn doctor(args: &[&str]) -> Invocation {
        let mut argv = vec!["doctor"];
        argv.extend_from_slice(args);
        parse_args(&argv)
    }

    #[test]
    fn doctor_takes_its_flags_in_any_order() {
        assert_eq!(
            doctor(&[]),
            Invocation::Doctor {
                fix: false,
                heal: false,
                json: false,
                report: None,
                replay: None,
            }
        );
        assert_eq!(
            doctor(&["--json", "--fix"]),
            Invocation::Doctor {
                fix: true,
                heal: false,
                json: true,
                report: None,
                replay: None,
            }
        );
    }

    #[test]
    fn doctors_report_path_is_optional_and_never_eats_a_flag() {
        assert_eq!(
            doctor(&["--report"]),
            Invocation::Doctor {
                fix: false,
                heal: false,
                json: false,
                report: Some(None),
                replay: None,
            }
        );
        assert_eq!(
            doctor(&["--report", "/tmp/out.txt"]),
            Invocation::Doctor {
                fix: false,
                heal: false,
                json: false,
                report: Some(Some("/tmp/out.txt".to_string())),
                replay: None,
            }
        );
        // The flag after --report is a flag, not a filename: writing the report to a file
        // called "--fix" and silently not fixing anything is the worst of both.
        assert_eq!(
            doctor(&["--report", "--fix"]),
            Invocation::Doctor {
                fix: true,
                heal: false,
                json: false,
                report: Some(None),
                replay: None,
            }
        );
    }

    #[test]
    fn replaying_someone_elses_observation_cannot_repair_this_machine() {
        assert!(matches!(
            doctor(&["--replay", "/tmp/obs.json", "--fix"]),
            Invocation::Invalid(_)
        ));
        assert_eq!(
            doctor(&["--replay", "/tmp/obs.json"]),
            Invocation::Doctor {
                fix: false,
                heal: false,
                json: false,
                report: None,
                replay: Some("/tmp/obs.json".to_string()),
            }
        );
    }

    #[test]
    fn doctor_says_what_it_takes_rather_than_ignoring_a_typo() {
        assert!(matches!(doctor(&["--fixx"]), Invocation::Invalid(_)));
        assert!(matches!(doctor(&["--replay"]), Invocation::Invalid(_)));
    }

    #[test]
    fn no_arguments_launches_the_app() {
        assert_eq!(parse_args(&[]), Invocation::App);
    }

    #[test]
    fn unknown_flags_alone_still_launch_the_app() {
        // A launcher or display server can append flags of its own; refusing to start the
        // GUI over one would be worse than ignoring it.
        assert_eq!(parse_args(&["--some-webview-flag"]), Invocation::App);
    }

    #[test]
    fn serve_wins_wherever_it_appears() {
        assert_eq!(parse_args(&["--serve"]), Invocation::Serve { lan: false });
        assert_eq!(
            parse_args(&["--serve", "--lan"]),
            Invocation::Serve { lan: true }
        );
        assert_eq!(
            parse_args(&["--lan", "--serve"]),
            Invocation::Serve { lan: true }
        );
        // --lan is meaningless on its own, and must not be what turns a plain launch
        // into a server: opening a port is never a side effect of an unrelated flag.
        assert_eq!(parse_args(&["--lan"]), Invocation::App);
        assert_eq!(
            parse_args(&["prompt", "hi", "--serve"]),
            Invocation::Serve { lan: false }
        );
    }

    #[test]
    fn prompt_joins_its_words() {
        assert_eq!(
            parse_args(&["prompt", "what", "is", "my", "cpu", "doing"]),
            Invocation::Prompt {
                text: Some("what is my cpu doing".to_string()),
                session: None,
            }
        );
    }

    #[test]
    fn prompt_takes_a_session() {
        assert_eq!(
            parse_args(&["prompt", "--session", "scratch", "hello"]),
            Invocation::Prompt {
                text: Some("hello".to_string()),
                session: Some("scratch".to_string()),
            }
        );
    }

    #[test]
    fn prompt_without_text_is_left_to_stdin() {
        assert_eq!(
            parse_args(&["prompt"]),
            Invocation::Prompt {
                text: None,
                session: None,
            }
        );
    }

    #[test]
    fn say_defaults_to_playing() {
        assert_eq!(
            parse_args(&["say", "systems", "nominal"]),
            Invocation::Say {
                text: Some("systems nominal".to_string()),
                voice: None,
                play: true,
            }
        );
    }

    #[test]
    fn say_no_play_and_voice_are_stripped_from_the_text() {
        assert_eq!(
            parse_args(&["say", "--no-play", "--voice", "en-GB-SoniaNeural", "hello"]),
            Invocation::Say {
                text: Some("hello".to_string()),
                voice: Some("en-GB-SoniaNeural".to_string()),
                play: false,
            }
        );
    }

    #[test]
    fn status_rejects_stray_arguments() {
        assert_eq!(
            parse_args(&["status", "--json"]),
            Invocation::Status {
                json: true,
                events: false
            }
        );
        assert_eq!(
            parse_args(&["status", "--events"]),
            Invocation::Status {
                json: false,
                events: true
            },
            "the wider sweep of the event log is asked for, never volunteered"
        );
        assert_eq!(parse_args(&["crashes"]), Invocation::Crashes);
        assert_eq!(
            parse_args(&["installs"]),
            Invocation::Installs { remove: None }
        );
        assert_eq!(
            parse_args(&["installs", "remove", "a1b2c3d4"]),
            Invocation::Installs {
                remove: Some("a1b2c3d4".to_string())
            }
        );
        assert_eq!(
            parse_args(&["installs", "remove", "old"]),
            Invocation::Installs {
                remove: Some("old".to_string())
            }
        );
        // `remove` with nothing named would otherwise have to guess which copy, and the
        // guess is not recoverable.
        assert!(matches!(
            parse_args(&["installs", "remove"]),
            Invocation::Invalid(_)
        ));
        assert!(matches!(
            parse_args(&["installs", "everything"]),
            Invocation::Invalid(_)
        ));
        assert!(matches!(
            parse_args(&["crashes", "please"]),
            Invocation::Invalid(_)
        ));
        assert!(matches!(
            parse_args(&["status", "please"]),
            Invocation::Invalid(_)
        ));
    }

    #[test]
    fn code_is_recognized_with_and_without_its_one_word() {
        assert_eq!(
            parse_args(&["code"]),
            Invocation::Code {
                conventions: false,
                ask: None,
                task: None
            }
        );
        assert_eq!(
            parse_args(&["code", "conventions"]),
            Invocation::Code {
                conventions: true,
                ask: None,
                task: None
            }
        );
    }

    #[test]
    fn code_perms_is_recognized_on_its_own_and_as_a_switch() {
        assert_eq!(
            parse_args(&["code", "perms"]),
            Invocation::CodePerms {
                grant: None,
                on: None
            }
        );
        assert_eq!(
            parse_args(&["code", "perms", "github", "off"]),
            Invocation::CodePerms {
                grant: Some("github".to_string()),
                on: Some(false)
            }
        );
        assert_eq!(
            parse_args(&["code", "perms", "internet", "ON"]),
            Invocation::CodePerms {
                grant: Some("internet".to_string()),
                on: Some(true)
            }
        );
    }

    /// Half a switch. `code perms github` reads as a question, and answering it by doing
    /// nothing is how somebody comes away believing they turned something off.
    #[test]
    fn code_perms_refuses_half_a_switch() {
        assert!(matches!(
            parse_args(&["code", "perms", "github"]),
            Invocation::Invalid(_)
        ));
        assert!(matches!(
            parse_args(&["code", "perms", "github", "maybe"]),
            Invocation::Invalid(_)
        ));
    }

    /// `code rules` is the obvious near-miss, and silently printing the wizard for it would
    /// leave somebody wondering where their conventions went.
    #[test]
    fn code_rejects_a_word_it_does_not_know() {
        assert!(matches!(
            parse_args(&["code", "rules"]),
            Invocation::Invalid(_)
        ));
    }

    #[test]
    fn type_answer_is_recognized_and_takes_no_arguments() {
        assert_eq!(parse_args(&["type-answer"]), Invocation::TypeAnswer);
        assert!(matches!(
            parse_args(&["type-answer", "please"]),
            Invocation::Invalid(_)
        ));
    }

    #[test]
    fn show_and_toggle_are_recognized() {
        assert_eq!(parse_args(&["show"]), Invocation::Window { toggle: false });
        assert_eq!(parse_args(&["toggle"]), Invocation::Window { toggle: true });
        assert!(matches!(
            parse_args(&["toggle", "now"]),
            Invocation::Invalid(_)
        ));
    }

    #[test]
    fn face_is_recognized_and_takes_nothing() {
        assert_eq!(parse_args(&["face"]), Invocation::Face);
        // Not folded into free text like `prompt`/`say`: there is nothing for the face to
        // do with a word, so a stray one is a typo worth reporting.
        assert!(matches!(
            parse_args(&["face", "please"]),
            Invocation::Invalid(_)
        ));
    }

    #[test]
    fn face_is_a_window_request_not_a_headless_one() {
        // run() is the headless path, and `face` is not headless -- main() sends it to the
        // desktop path alongside App and Window. This pins the half of that arrangement
        // that is testable: run() treats it as a no-op rather than erroring, so if the
        // routing in main() is ever changed the failure is a window that does not open,
        // not a spurious "aether1: ..." on stderr from a command that was never meant to
        // arrive here.
        assert_eq!(run(Invocation::Face), 0);
    }

    #[test]
    fn a_mistyped_command_is_an_error_not_a_silent_gui_launch() {
        assert!(matches!(
            parse_args(&["promt", "hi"]),
            Invocation::Invalid(_)
        ));
    }

    #[test]
    fn an_option_missing_its_value_is_an_error() {
        assert!(matches!(
            parse_args(&["prompt", "hi", "--session"]),
            Invocation::Invalid(_)
        ));
    }

    #[test]
    fn an_unknown_option_inside_a_subcommand_is_an_error() {
        assert!(matches!(
            parse_args(&["prompt", "--wat", "hi"]),
            Invocation::Invalid(_)
        ));
    }

    #[test]
    fn help_and_version_win_over_a_subcommand() {
        assert_eq!(parse_args(&["prompt", "hi", "--help"]), Invocation::Help);
        assert_eq!(parse_args(&["--version"]), Invocation::Version);
    }

    #[test]
    fn revoke_takes_an_id_or_the_word_all() {
        assert_eq!(
            parse_args(&["revoke", "a1b2c3d4"]),
            Invocation::Revoke {
                id: "a1b2c3d4".to_string()
            }
        );
        assert_eq!(
            parse_args(&["revoke", "all"]),
            Invocation::Revoke {
                id: "all".to_string()
            }
        );
        // Naming nothing is the dangerous reading -- it must not quietly mean "all".
        assert!(matches!(parse_args(&["revoke"]), Invocation::Invalid(_)));
    }
    /// The sandbox's own entry point. Each socket is named, so a box with one bridge cannot
    /// have its path read as the other's, and nothing after `--` can add a door -- which
    /// matters because what follows `--` is the command the model asked to run.
    #[test]
    fn the_relay_reads_only_the_sockets_before_the_dashes() {
        assert_eq!(
            parse_args(&[
                "--net-relay",
                "--net-socket",
                "/n.sock",
                "--model-socket",
                "/m.sock",
                "--",
                "node",
                "build.js",
            ]),
            Invocation::NetRelay {
                net_socket: Some("/n.sock".to_string()),
                model_socket: Some("/m.sock".to_string()),
                argv: vec!["node".to_string(), "build.js".to_string()],
            }
        );

        // One bridge, and the other stays absent rather than picking up a stray path.
        assert_eq!(
            parse_args(&["--net-relay", "--model-socket", "/m.sock", "--", "node"]),
            Invocation::NetRelay {
                net_socket: None,
                model_socket: Some("/m.sock".to_string()),
                argv: vec!["node".to_string()],
            }
        );

        // A command that names the flags itself gets nothing: the argv after `--` is the
        // model's, and a door it could ask for would not be a door AETHER1 decided on.
        assert_eq!(
            parse_args(&[
                "--net-relay",
                "--",
                "node",
                "--model-socket",
                "/evil.sock",
                "--net-socket",
                "/evil.sock",
            ]),
            Invocation::NetRelay {
                net_socket: None,
                model_socket: None,
                argv: vec![
                    "node".to_string(),
                    "--model-socket".to_string(),
                    "/evil.sock".to_string(),
                    "--net-socket".to_string(),
                    "/evil.sock".to_string(),
                ],
            }
        );

        // A flag with its value missing takes the next flag as its path in no circumstance.
        assert_eq!(
            parse_args(&[
                "--net-relay",
                "--net-socket",
                "--model-socket",
                "/m.sock",
                "--",
                "node"
            ]),
            Invocation::NetRelay {
                net_socket: None,
                model_socket: Some("/m.sock".to_string()),
                argv: vec!["node".to_string()],
            }
        );
    }

    #[test]
    fn code_brain_takes_no_arguments() {
        assert_eq!(parse_args(&["code", "brain"]), Invocation::CodeBrain);
        assert!(matches!(
            parse_args(&["code", "brain", "localhost"]),
            Invocation::Invalid(_)
        ));
    }
    /// `code ask` takes a sentence too, and the task id must never end up inside it.
    #[test]
    fn code_ask_separates_the_task_from_the_question() {
        assert_eq!(
            parse_args(&["code", "ask", "why", "is", "the", "build", "red"]),
            Invocation::Code {
                conventions: false,
                ask: Some("why is the build red".to_string()),
                task: None,
            }
        );
        assert_eq!(
            parse_args(&["code", "ask", "--task", "t19a2", "and", "now"]),
            Invocation::Code {
                conventions: false,
                ask: Some("and now".to_string()),
                task: Some("t19a2".to_string()),
            }
        );
        // The flag anywhere, matching `code do --session`.
        assert_eq!(
            parse_args(&["code", "ask", "carry", "on", "--task", "t19a2"]),
            Invocation::Code {
                conventions: false,
                ask: Some("carry on".to_string()),
                task: Some("t19a2".to_string()),
            }
        );
        // A flag with nothing after it is an error rather than a question about a flag.
        assert!(matches!(
            parse_args(&["code", "ask", "--task"]),
            Invocation::Invalid(_)
        ));
        // And `tasks` is a different verb, not a question.
        assert_eq!(parse_args(&["code", "tasks"]), Invocation::CodeTasks);
        assert!(matches!(
            parse_args(&["code", "tasks", "new"]),
            Invocation::Invalid(_)
        ));
    }

    /// `code do` takes a sentence, and the session id must never end up inside it.
    #[test]
    fn code_do_separates_the_session_from_the_task() {
        assert_eq!(
            parse_args(&["code", "do", "add", "a", "test", "for", "the", "parser"]),
            Invocation::CodeDo {
                task: "add a test for the parser".to_string(),
                session: None,
            }
        );
        assert_eq!(
            parse_args(&["code", "do", "--session", "ses_abc", "and", "again"]),
            Invocation::CodeDo {
                task: "and again".to_string(),
                session: Some("ses_abc".to_string()),
            }
        );
        // The flag anywhere in the line, because that is where people put it.
        assert_eq!(
            parse_args(&["code", "do", "carry", "on", "-s", "ses_abc"]),
            Invocation::CodeDo {
                task: "carry on".to_string(),
                session: Some("ses_abc".to_string()),
            }
        );
        // A task is required: an engine started on an empty prompt would think about nothing
        // and charge this machine for it.
        assert!(matches!(
            parse_args(&["code", "do"]),
            Invocation::Invalid(_)
        ));
        assert!(matches!(
            parse_args(&["code", "do", "--session", "ses_abc"]),
            Invocation::Invalid(_)
        ));
        // And a flag with nothing after it is an error rather than a task called "--session".
        assert!(matches!(
            parse_args(&["code", "do", "--session", "--", "x"]),
            Invocation::Invalid(_)
        ));
    }
}

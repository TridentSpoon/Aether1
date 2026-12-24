//! The box `code_workspace::run` spawns a command inside, and what it does when there
//! isn't one.
//!
//! This module exists because of a security review that got the previous answer exactly
//! right. `run` used to be described as running commands "in the project folder and
//! nowhere else", and the mechanism behind that sentence was
//! [`std::process::Command::current_dir`] plus a list of allowed program names. Neither is
//! a boundary. `current_dir` sets where a process *starts*, not what it may touch, and the
//! starter allowlist is a list of general-purpose interpreters: `python3` will read
//! `~/.ssh/id_ed25519` if it is asked to, `node -e` will open a socket, `cargo` runs
//! `build.rs`, `make` runs whatever the Makefile says. The allowlist is a good policy
//! layer -- it stops a model reaching for `curl` or `rm` by name -- and it was standing in
//! for a boundary it cannot be.
//!
//! So the promise is now kept by the operating system, not by a list:
//!
//!   * **Linux, with `bwrap` installed.** The command runs in a user, mount, PID, IPC, UTS
//!     and (by default) network namespace. The whole host filesystem is mounted read-only,
//!     the workspace is bind-mounted read-write on top, and `$HOME` is replaced by an empty
//!     tmpfs so SSH keys, browser profiles, cloud credentials and dotfiles are not merely
//!     unwritten but absent. The build caches a toolchain genuinely needs (`~/.cargo`,
//!     `~/.npm`, `~/.gradle` and the rest) are bound back in over that tmpfs, with the
//!     credential files that live inside them masked by `/dev/null`. The environment is
//!     cleared and rebuilt from a short list, so an API key in Aether1's own environment
//!     cannot be read by a build script.
//!   * **Anywhere else** -- Windows, a Linux box without bubblewrap, a platform this does
//!     not know -- there is no confinement, and `run` says so and refuses. The operator can
//!     switch `code_run_unconfined` on, which is a deliberate act with a sentence attached
//!     saying what it means. Fail closed, and never claim a boundary that isn't there.
//!
//! Windows deserves a real implementation (a restricted token or an AppContainer, with an
//! explicit ACL boundary) and does not have one yet. Until it does, the honest answer on
//! Windows is the refusal, not a weaker sandbox described in the same words as a strong one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::llm::MemoryDb;

/// Whether the command may reach the network from inside the sandbox. Off by default: a
/// test suite does not need it, and a build script that wants it is the case worth seeing.
pub const NETWORK_SETTING: &str = "code_run_network";

/// Whether `run` is allowed at all on a machine with no sandbox available.
pub const UNCONFINED_SETTING: &str = "code_run_unconfined";

/// The `$HOME` subdirectories bound back in read-write over the tmpfs, because a toolchain
/// keeps its downloads there and a build with no cache is a build that fetches the internet
/// every time. Each is only bound if it already exists -- bubblewrap will not invent one.
const CACHE_DIRS: &[&str] = &[
    ".cargo",
    ".rustup",
    ".npm",
    ".cache",
    ".yarn",
    ".config/yarn",
    ".local/share/pnpm",
    ".bun",
    "go",
    ".gradle",
    ".m2",
    ".nuget",
    ".dotnet",
    ".pub-cache",
    ".ivy2",
    ".sbt",
];

/// The directories a system-only box binds, read-only, and nothing else.
///
/// Enough for a program to be found, linked and run -- interpreters, shared libraries, CA
/// certificates, the resolver's configuration -- and no part of the disk where a person
/// keeps anything. Bound with `--ro-bind-try`, so a distribution that does not have one of
/// them is not a failure to start: what is absent is simply not there, which is the point.
///
/// `/home`, `/root`, `/srv`, `/mnt`, `/media` and `/var` are deliberately absent.
const SYSTEM_DIRS: &[&str] = &[
    "/usr", "/bin", "/sbin", "/lib", "/lib64", "/lib32", "/libx32", "/etc", "/opt", "/nix",
];

/// Secrets that live in the system directories a program needs in order to run at all, and
/// so are bound into every box by `SYSTEM_DIRS`.
///
/// `/etc` has to be there -- `/etc/ld.so.cache`, `/etc/passwd`, `/etc/ssl/certs` are what make
/// a dynamically linked program with a TLS client work -- and it also holds this machine's
/// SSH host keys and its shadow file. On a desktop where AETHER1 runs as the operator those
/// are unreadable anyway, but AETHER1 is not always run that way, and a box whose contents
/// depend on which account started the app is not a boundary anybody can reason about. So
/// they are masked for everyone, and the box is the same box either way.
///
/// A directory is covered with an empty tmpfs and a file with `/dev/null`, which reads as
/// empty: nothing in here is something a confined command has any business reading, and an
/// empty file is a clearer answer than a permission error. Caught by Codex on #370, against
/// the box `run_command`'s new shell runs in -- but it applies to every system-only box, a
/// connector's included, which is why it lives here and not there.
const MASKED_IN_SYSTEM_DIRS: &[(&str, bool)] = &[
    ("/etc/ssh", true),
    ("/etc/ssl/private", true),
    ("/etc/sudoers.d", true),
    ("/etc/shadow", false),
    ("/etc/gshadow", false),
    ("/etc/sudoers", false),
];

/// Whether a system-only box already holds this path, so naming it on a command line needs
/// no mount of its own.
///
/// `SYSTEM_DIRS` are bound whole, so anything inside one of them is in the box before a
/// caller asks for it. Binding it a second time is not merely redundant: `bwrap` has to
/// produce the destination inside a read-only mount, and where the path in the box is a
/// symbolic link -- which `/usr/bin/python3` is on every distribution that manages
/// interpreters with alternatives -- it fails with
/// `bwrap: Can't create file at /usr/bin/python3: No such file or directory` and the box
/// never starts at all.
///
/// **Driven, twice.** Naming a connector's command as `/usr/bin/python3`, which the settings
/// pane invites by taking a command and arguments, could not be started while bare `python3`
/// worked; and the same `bwrap` line reproduced outside AETHER1 for a symbolic link under
/// `/usr` and succeeded for an ordinary file and a directory, which is why the answer is to
/// bind none of them rather than to special-case links.
///
/// A path under one of the masks is deliberately *not* reported as already there: the mask
/// is the point, and what to do about a caller that names one is the caller's to decide --
/// `connectors::too_broad` refuses it by name.
pub fn already_in_system_box(path: &Path) -> bool {
    if MASKED_IN_SYSTEM_DIRS
        .iter()
        .any(|(masked, _)| path.starts_with(masked))
    {
        return false;
    }
    SYSTEM_DIRS.iter().any(|dir| path.starts_with(dir))
}

/// The masked path a given path falls inside, if any. See `MASKED_IN_SYSTEM_DIRS`.
pub fn mask_covering(path: &Path) -> Option<&'static str> {
    MASKED_IN_SYSTEM_DIRS
        .iter()
        .find(|(masked, _)| path.starts_with(masked))
        .map(|(masked, _)| *masked)
}

/// Credential files that live *inside* those cache directories, and so survive the `$HOME`
/// tmpfs. Each is masked with `/dev/null`, which reads as an empty file: a registry token
/// is not something a test run needs, and publishing is the operator's to do.
const MASKED_IN_CACHES: &[&str] = &[
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".npmrc",
    ".gradle/gradle.properties",
    ".m2/settings.xml",
    ".nuget/NuGet/NuGet.Config",
];

/// Environment variables passed through unchanged. Everything else is dropped, so the
/// child sees nothing Aether1 happens to be holding -- an LLM API key above all.
const ENV_PASSTHROUGH: &[&str] = &[
    "PATH",
    "HOME",
    "LANG",
    "LC_ALL",
    "TERM",
    "TZ",
    "USER",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "GOPATH",
    "GOMODCACHE",
    "GOCACHE",
    "JAVA_HOME",
    "GRADLE_USER_HOME",
    "DOTNET_CLI_HOME",
    "npm_config_cache",
    "PYTHONDONTWRITEBYTECODE",
];

/// What the command may see of the filesystem beyond the read-only host: whether the
/// project folder itself is writable, and which other folders are bound in.
///
/// Decided by `code_policy` from the project's own file, and passed in rather than read here,
/// so this module keeps one job -- building a box -- and the question of what a project is
/// trusted with has one home.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Access {
    /// False at the Assistant level, where the agent reads and changes nothing.
    pub write_workspace: bool,
    pub extra: Vec<crate::code_policy::Mount>,
    /// Whether the host filesystem is left out of the box except for the directories a
    /// program needs in order to run at all.
    ///
    /// False for everything the operator or the companion starts, where `--ro-bind / /` is
    /// right: a build needs the toolchain, the headers and the system's own files, it was
    /// pointed at this machine's project on purpose, and read-only is the boundary that
    /// matters there.
    ///
    /// True for a connector, where it is not. A connector is somebody else's program, and
    /// "the whole disk, read-only" includes the operator's documents, their repositories,
    /// their photographs and whatever else is not under `$HOME` -- which the tmpfs hides
    /// and nothing else does. **This was found by driving it**: a stub server asked for
    /// `/home/user/secret.txt` and was handed it, in a box that had just hidden `~/.ssh`.
    /// Read-only is not the same as out of reach, and a tool that reads a file can also
    /// report what it read.
    pub system_only: bool,
    /// The engine's own state directory on this machine, when the caller wants the command
    /// to keep anything between runs.
    ///
    /// Writable whatever the workspace is, and deliberately so: at the Assistant level the
    /// project is read-only, and an engine that cannot write its own session database cannot
    /// run there at all. This is AETHER1's state about the project rather than a file of it,
    /// and it is somewhere else entirely -- see `code_engine`. `None` for every command the
    /// operator or the companion starts, which is what keeps that true.
    pub engine_state: Option<PathBuf>,
    /// The scratch space, when the caller wants this command to be able to leave a result
    /// another piece of work can pick up. `None` for everything else, which is what keeps
    /// a hand-off something a caller asks for rather than a door every box has.
    pub scratch: Option<Scratch>,
}

/// The two directories a box sees of the scratch space, as paths on this machine.
///
/// Two rather than one, and with different permissions, because that difference is the
/// design: a command writes its own slot and reads the drop box. A box that could write
/// the drop box could overwrite another task's result or plant one under its name, and
/// then a hand-off would no longer say where the thing came from. See `code_scratch`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scratch {
    /// This piece of work's own slot, writable.
    pub slot: PathBuf,
    /// The published results, read-only.
    pub drop: PathBuf,
}

impl Access {
    /// The ordinary case: the project folder, writable, and nothing else.
    pub fn project_only() -> Access {
        Access {
            write_workspace: true,
            extra: Vec::new(),
            system_only: false,
            engine_state: None,
            scratch: None,
        }
    }

    /// A box with no host filesystem in it beyond the system directories: one writable
    /// folder of its own, and nothing of the operator's. What a connector gets.
    pub fn system_only(root_is_writable: bool) -> Access {
        Access {
            write_workspace: root_is_writable,
            extra: Vec::new(),
            system_only: true,
            engine_state: None,
            scratch: None,
        }
    }
}

/// How a command reaches the network, which is three states rather than a switch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Net {
    /// No network namespace but the sandbox's own, and nothing bridged into it. The box has
    /// a loopback interface and no route anywhere.
    #[default]
    None,
    /// The same isolation, plus one unix socket bind-mounted in. A relay started inside the
    /// box listens on loopback and hands every connection down that socket to Aether1's
    /// proxy, which allows or refuses it by host. A program that ignores `HTTPS_PROXY` does
    /// not get out by ignoring it -- there is nowhere for it to go.
    Proxied { socket: PathBuf },
    /// This machine will not let bubblewrap unshare a network namespace, so the box has the
    /// host's network whatever anyone sets. The proxy variables are still pointed at the
    /// relay, which well-behaved tools honour, but nothing enforces it and the Confinement
    /// line says so.
    Unenforced,
}

/// What is bridged into the box besides the filesystem: the way out, and the way to
/// AETHER1's own model server.
///
/// Two separate questions, deliberately. The network is the operator's switch and a per-host
/// policy. The model server is neither: it is this machine's own compute, it has to work
/// with the network switch off -- an engine that cannot think offline is not much of an
/// offline engine -- and the only thing it can reach is one address AETHER1 chose. Folding
/// them into one flag would mean turning the internet on to let an agent think.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bridges {
    pub net: Net,
    /// The model socket, when this command is one that may talk to the model server.
    ///
    /// `None` for everything the operator or the companion runs through
    /// `code_workspace::run`: a test suite has no business asking the brain questions, and a
    /// door that opens for one caller is one fewer thing to reason about. See `code_model`.
    pub model: Option<PathBuf>,
}

impl Bridges {
    /// The ordinary case: whatever the network settings say, and no model server.
    pub fn net_only(net: Net) -> Bridges {
        Bridges { net, model: None }
    }

    /// Whether anything inside the box needs the relay started in front of the command.
    fn needs_relay(&self) -> bool {
        matches!(self.net, Net::Proxied { .. }) || self.model.is_some()
    }
}

/// What this machine can actually do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sandbox {
    /// Real confinement, through bubblewrap at this path.
    Bubblewrap {
        bwrap: PathBuf,
        /// Whether a network namespace can be unshared here.
        ///
        /// Not every machine that runs bubblewrap will let it cut the network. Unsharing
        /// the network makes bubblewrap bring up a loopback interface in the new
        /// namespace, and a host whose policy forbids that -- a container, a CI runner, an
        /// AppArmor profile on unprivileged user namespaces -- fails the whole spawn with
        /// `Failed RTM_NEWADDR`. The filesystem confinement still works perfectly there, so
        /// the answer is to keep it, drop the part that cannot work, and say so, rather
        /// than either refusing to run or silently claiming an isolation that is not there.
        can_unshare_net: bool,
    },
    /// None available, with the reason to put in front of the operator.
    Unavailable(&'static str),
}

impl Sandbox {
    /// Whether commands run confined.
    pub fn confines(&self) -> bool {
        matches!(self, Sandbox::Bubblewrap { .. })
    }

    /// Whether the network can be cut off, whatever the operator's setting says. A machine
    /// that cannot unshare a network namespace reaches the network from inside the sandbox
    /// no matter what is switched off.
    pub fn can_cut_network(&self) -> bool {
        matches!(
            self,
            Sandbox::Bubblewrap {
                can_unshare_net: true,
                ..
            }
        )
    }

    /// One line for a settings row, `aether1 code perms`, or a refusal.
    pub fn description(&self) -> String {
        match self {
            Sandbox::Bubblewrap {
                bwrap,
                can_unshare_net,
            } => {
                let base = format!(
                    "confined by bubblewrap ({}): the host filesystem is read-only, your \
                     home folder is hidden, and only the project folder can be written",
                    bwrap.display()
                );
                if *can_unshare_net {
                    base
                } else {
                    format!(
                        "{base}. This machine will not let it cut the network, so commands \
                         can reach the network from inside it"
                    )
                }
            }
            Sandbox::Unavailable(why) => format!(
                "not confined: {why}. Commands would run as you, with access to everything \
                 your account can reach"
            ),
        }
    }
}

/// What is available here, asked freshly each time: bubblewrap can be installed while
/// Aether1 is running, and an operator who installs it to get the sandbox should not have
/// to restart to be given it.
///
/// Installed is not the same as working, so this does not stop at finding the binary. It
/// starts `true` inside the real argument list and looks at whether that succeeded, because
/// the failure modes here are all environmental -- a kernel with user namespaces turned off,
/// a container, a policy on loopback -- and every one of them would otherwise turn into a
/// confusing failure of the operator's first command rather than an honest line in Settings.
pub fn detect() -> Sandbox {
    // Cached for a short while. The probe spawns a process, `detect` is asked on every
    // command and by every settings read, and the answer changes only when somebody
    // installs or removes bubblewrap -- so a few seconds of memory turns a per-command
    // spawn into a per-minute one while still picking up an install without a restart.
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Sandbox)>> =
        std::sync::Mutex::new(None);
    const REMEMBER_FOR: std::time::Duration = std::time::Duration::from_secs(30);

    if let Ok(cache) = CACHE.lock() {
        if let Some((asked, answer)) = cache.as_ref() {
            if asked.elapsed() < REMEMBER_FOR {
                return answer.clone();
            }
        }
    }
    let answer = detect_uncached();
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((std::time::Instant::now(), answer.clone()));
    }
    answer
}

fn detect_uncached() -> Sandbox {
    if !cfg!(target_os = "linux") {
        return Sandbox::Unavailable(
            "there is no sandbox for this platform yet (Windows needs a restricted token or \
             an AppContainer, which is not written)",
        );
    }
    let Some(bwrap) = crate::paths::find_installed_binary(&["bwrap"]) else {
        return Sandbox::Unavailable(
            "bubblewrap is not installed -- install it (apt install bubblewrap, pacman -S \
             bubblewrap) and commands will be confined",
        );
    };
    // The stricter arrangement first, so a machine that can have everything gets it.
    if probe(&bwrap, true) {
        return Sandbox::Bubblewrap {
            bwrap,
            can_unshare_net: true,
        };
    }
    if probe(&bwrap, false) {
        return Sandbox::Bubblewrap {
            bwrap,
            can_unshare_net: false,
        };
    }
    Sandbox::Unavailable(
        "bubblewrap is installed but will not start here -- usually unprivileged user \
         namespaces are disabled on this kernel or container",
    )
}

/// Starts `true` inside the real argument list, in a throwaway directory. The cheapest
/// possible question that has the same answer as "will the operator's next command run".
fn probe(bwrap: &Path, network_off: bool) -> bool {
    // A directory of this call's own. Named for the process *and* the thread and a
    // counter, because the probe's own cleanup would otherwise pull the ground out from
    // under another thread's probe -- which is exactly what happened in CI, where enough
    // tests ask at once for two to collide, and it read as "bubblewrap will not start
    // here".
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "aether1_sandbox_probe_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let args = bwrap_args(
        "/bin/true",
        &[],
        &dir,
        &dir,
        &Bridges::net_only(if network_off {
            Net::None
        } else {
            Net::Unenforced
        }),
        &Access::project_only(),
    );
    let ok = crate::paths::quiet_command(bwrap)
        .args(&args)
        .env_clear()
        .envs(passthrough_env())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    let _ = std::fs::remove_dir_all(&dir);
    ok
}

/// Whether the network is reachable from inside the sandbox.
///
/// The operator's switch, and the machine's own answer. A box that cannot cut the network
/// does not pretend to: asking for it to be off there would build an argument list that
/// fails to start at all, which is a worse answer than an honest description.
pub fn network_allowed(db: &MemoryDb) -> bool {
    db.get_setting_bool(NETWORK_SETTING, false)
}

/// How this command reaches the network: the operator's switch, what the machine can
/// enforce, and whether the proxy started.
///
/// The proxy is only started when the network is actually wanted, so an operator who never
/// turns it on never has a listening socket at all.
pub fn network_for(sandbox: &Sandbox, db: &MemoryDb) -> Net {
    if !sandbox.can_cut_network() {
        // Nothing to decide: the box has the host's network either way. The variables are
        // still pointed at the relay, so a tool that honours them goes through the policy;
        // `description` is where the honesty about that lives.
        return Net::Unenforced;
    }
    // Local-only mode outranks the sandbox's own network switch, for the same reason it
    // outranks the internet permission in `code_perms::check_url`: it is the operator's
    // stated "nothing leaves this machine", and a setting they left on months ago must not
    // quietly beat the switch whose entire job is to say otherwise.
    //
    // Without this the two disagreed in the worst direction. `code_effective`'s web row
    // reported "Local-only mode is on, so nothing reaches the internet" while a command in
    // the sandbox could still reach every host on the starter list -- github.com,
    // crates.io, registry.npmjs.org, pypi.org and the rest -- without being asked, because
    // the proxy's allow list is the only thing it consults and nothing in that path had
    // ever heard of local-only mode. A build fetching its dependencies is traffic leaving a
    // machine whose operator was told nothing would.
    //
    // Checked here rather than in `network_allowed` so the setting still reads back as what
    // the operator chose: the switch is not being rewritten, it is being overruled, and the
    // network row (which asks this function, not that setting) says so.
    //
    // The model bridge is deliberately untouched: it is a separate socket in `Bridges`, and
    // reaching a model server on this machine or this network is what local-only mode is
    // *for*.
    if crate::local_only::enabled(db) || !network_allowed(db) {
        return Net::None;
    }
    match crate::code_proxy::start(db) {
        Ok(proxy) => Net::Proxied {
            socket: proxy.socket.clone(),
        },
        // A proxy that will not start is not a reason to hand the box the whole network.
        Err(_) => Net::None,
    }
}

/// Whether the operator has said to run commands unconfined anyway.
pub fn unconfined_allowed(db: &MemoryDb) -> bool {
    db.get_setting_bool(UNCONFINED_SETTING, false)
}

/// Whether local-only mode can be kept for a command on this machine, and the refusal to
/// give if it cannot.
///
/// Separated from the run path so the decision can be tested against a sandbox that is
/// handed in rather than detected: the interesting case is a machine that cannot cut the
/// network, and a test that runs only on such a machine is a test that passes by returning
/// on every other one. Both are real -- Windows always, a host that forbids unsharing a
/// network namespace sometimes -- and neither is the machine this is usually written on.
pub fn local_only_blocks_running(db: &MemoryDb, sandbox: &Sandbox) -> Option<String> {
    if crate::local_only::enabled(db) && !sandbox.can_cut_network() {
        return Some(local_only_refusal(sandbox));
    }
    None
}

/// The refusal for a machine that cannot cut a command off from the network while
/// local-only mode is on.
///
/// Two switches that cannot both be honoured here, and the one that gives way is the one
/// the operator did not ask for. Agreeing to run commands without a sandbox is a statement
/// about *this machine's files*; it is not agreement to let a command reach the internet
/// while the mode whose entire job is to say nothing does is switched on. Those are
/// different consents and the code should not treat one as the other.
///
/// So the command does not run. Not "runs with a warning", because the warning would be in
/// a log nobody reads while the traffic left anyway, and not "runs with the proxy variables
/// set", because a tool that ignores them is exactly the tool this is about. There is no
/// way to honour the promise for a command on a machine like this, and the honest move is
/// to say so rather than to run it and hope.
///
/// Note which way this fails on a machine that *can* cut the network: it does not reach
/// here at all, because `network_for` has already handed the box `Net::None` and the
/// command runs with no route anywhere. That is the good case, and it is why this refusal
/// is about the machine rather than about the mode.
pub fn local_only_refusal(sandbox: &Sandbox) -> String {
    format!(
        "run is off because local-only mode is on and this machine cannot cut a command \
         off from the network: {}.\n\n\
         Local-only mode says nothing leaves this machine. A command here would have your \
         network whatever any switch says -- a build fetching its dependencies is traffic \
         leaving a machine whose operator was told none would -- so it is refused instead \
         of run with a promise that cannot be kept.\n\n\
         Three ways on, depending on what you meant: install bubblewrap and the network is \
         cut properly on this machine; run the command on a machine that can; or turn \
         local-only mode off, which is the one that actually changes what you are agreeing \
         to.",
        match sandbox {
            Sandbox::Unavailable(why) => (*why).to_string(),
            Sandbox::Bubblewrap { .. } =>
                "bubblewrap is here but this host will not let it unshare a network namespace"
                    .to_string(),
        }
    )
}

/// The refusal a machine with no sandbox gets, which is also the whole explanation of what
/// switching it off would mean.
pub fn unconfined_refusal(sandbox: &Sandbox) -> String {
    format!(
        "run is off because this machine cannot confine it: {}.\n\n\
         The programs on the allowlist -- python3, node, cargo, make and the rest -- are \
         general-purpose ways to execute code, so without an OS-level sandbox a command \
         can read, write and send anything your account can. The allowlist narrows what \
         gets started; it cannot narrow what a started program does.\n\n\
         To run commands anyway, knowing that: `aether1 code run-unconfined on`, or the \
         matching switch in Settings.",
        match sandbox {
            Sandbox::Unavailable(why) => *why,
            // Only reachable if a caller asks for this while confinement is available.
            Sandbox::Bubblewrap { .. } => "…it can, and this message is a bug",
        }
    )
}

/// The command to spawn, either wrapped in a sandbox or bare.
///
/// `root` is the workspace, the one writable place. `cwd` is where the command starts, which
/// `code_workspace` has already proved is inside `root`.
pub fn command(
    sandbox: &Sandbox,
    program: &str,
    rest: &[String],
    cwd: &Path,
    root: &Path,
    bridges: &Bridges,
    access: &Access,
) -> Command {
    let net = &bridges.net;
    match sandbox {
        Sandbox::Unavailable(_) => {
            let mut cmd = crate::paths::quiet_command(program);
            cmd.args(rest).current_dir(cwd);
            cmd
        }
        Sandbox::Bubblewrap { bwrap, .. } => {
            let mut cmd = crate::paths::quiet_command(bwrap);
            // With a socket bridged in the command is wrapped: Aether1 itself runs inside
            // the box, listens on loopback in front of each socket it was given, and then
            // runs what was asked for. Two processes rather than a shell line, so nothing in
            // the argv is ever parsed. Each bridge is named, so the relay opens exactly the
            // doors this box has and no others.
            let (program, rest) = if bridges.needs_relay() {
                let me = aether1_binary().to_string_lossy().to_string();
                let mut wrapped = vec!["--net-relay".to_string()];
                if matches!(net, Net::Proxied { .. }) {
                    wrapped.push("--net-socket".to_string());
                    wrapped.push(crate::code_proxy::SOCKET_IN_SANDBOX.to_string());
                }
                if bridges.model.is_some() {
                    wrapped.push("--model-socket".to_string());
                    wrapped.push(crate::code_model::SOCKET_IN_SANDBOX.to_string());
                }
                wrapped.push("--".to_string());
                wrapped.push(program.to_string());
                wrapped.extend(rest.iter().cloned());
                (me, wrapped)
            } else {
                (program.to_string(), rest.to_vec())
            };
            for arg in bwrap_args(&program, &rest, cwd, root, bridges, access) {
                cmd.arg(arg);
            }
            // The sandbox's own environment, not this process's. `env_clear` covers what
            // bubblewrap's `--clearenv` would, and doing it here keeps the list in one
            // place and readable in a test.
            cmd.env_clear();
            for (key, value) in passthrough_env() {
                cmd.env(key, value);
            }
            // A system-only box has no `$HOME` in it: the operator's home is not bound, so
            // the variable passed through above names a path the program cannot see. A
            // server that keeps its state under `$HOME`, as most do, would then fail or
            // write nowhere. Pointed at the folder it was given instead -- the one writable
            // place -- which is where such a server should be keeping it anyway.
            if access.system_only {
                cmd.env("HOME", root);
            }
            // Both spellings, because build tools are split on which they read.
            if !matches!(net, Net::None) {
                let proxy = format!("http://127.0.0.1:{}", crate::code_proxy::RELAY_PORT);
                for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
                    cmd.env(key, &proxy);
                }
                // Node's built-in `fetch` is the one common client that reads none of the
                // four above unless told to, so inside a proxied box it resolves the host
                // itself, gets nowhere, and reports `EAI_AGAIN` -- which reads to an
                // operator as "this machine is offline" rather than "your tool ignored the
                // only way out". curl, npm and python all honour the variables, which is
                // why it goes unnoticed. Harmless where it is not understood.
                cmd.env("NODE_USE_ENV_PROXY", "1");
            }
            // The engine's roots, named as the box sees them. Set only when the directory is
            // actually bound in: an `XDG_DATA_HOME` pointing into a tmpfs that goes when the
            // command returns would be worse than not setting it, because the engine would
            // believe it had somewhere to keep things.
            if access.engine_state.is_some() {
                let home = std::env::var("HOME").unwrap_or_default();
                if !home.is_empty() {
                    for (key, value) in crate::code_engine::env_in_sandbox(&home) {
                        cmd.env(key, value);
                    }
                }
            }
            // Where the scratch space is, as the box sees it. Set only when it was bound in,
            // for the same reason: a variable naming a directory that is not there sends a
            // command to write somewhere nothing will read.
            if access.scratch.is_some() {
                let home = std::env::var("HOME").unwrap_or_default();
                if !home.is_empty() {
                    for (key, value) in crate::code_scratch::env_in_sandbox(&home) {
                        cmd.env(key, value);
                    }
                }
            }
            cmd.current_dir(cwd);
            cmd
        }
    }
}

/// Aether1's own binary, which is what runs inside the box as the relay.
///
/// `current_exe` almost always answers this. The exception is a test run, where the running
/// executable is the test harness -- and a test that could not start the relay would be a
/// test of everything except the part that matters, so the built binary is used instead.
fn aether1_binary() -> PathBuf {
    let Ok(exe) = std::env::current_exe() else {
        return PathBuf::from("aether1");
    };
    built_binary_for_harness(&exe).unwrap_or(exe)
}

/// The built `aether1` that belongs to a test harness at `exe`, if `exe` is one.
///
/// Recognised by the harness's own name, `aether1-<hash>`, rather than by the directory it
/// is in, because the directory moved: cargo used to put it in `target/debug/deps/`, one
/// below the binary, and newer cargo puts it in `target/debug/build/aether1/<hash>/out/`,
/// four below. A check for `deps` found nothing there, handed the harness its own path, and
/// the two tests that start the relay failed on `Unrecognized option: 'net-relay'` while
/// others that look the same way skipped without a word. So: walk up from the harness to
/// the first directory that holds the binary.
pub(crate) fn built_binary_for_harness(exe: &Path) -> Option<PathBuf> {
    let name = exe.file_name()?.to_str()?;
    let hash = name.strip_prefix("aether1-")?;
    let hash = hash.strip_suffix(".exe").unwrap_or(hash);
    if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    exe.ancestors()
        .skip(1)
        .take(6)
        .map(|dir| {
            dir.join(if cfg!(windows) {
                "aether1.exe"
            } else {
                "aether1"
            })
        })
        .find(|path| path.is_file())
}

/// The environment the child is given: the passthrough list, as this process has it.
fn passthrough_env() -> BTreeMap<String, String> {
    ENV_PASSTHROUGH
        .iter()
        .filter_map(|key| std::env::var(key).ok().map(|v| ((*key).to_string(), v)))
        .collect()
}

/// Every bubblewrap argument, in the order they must appear: the mounts are applied in
/// sequence, so the read-only host comes first, the `$HOME` tmpfs over it, the caches back
/// over that, and the workspace last of all -- otherwise a project inside `$HOME` would be
/// hidden by the tmpfs meant to hide everything around it.
///
/// Split out from [`command`] so a test can read the arguments without needing bubblewrap
/// installed to look at them.
pub fn bwrap_args(
    program: &str,
    rest: &[String],
    cwd: &Path,
    root: &Path,
    bridges: &Bridges,
    access: &Access,
) -> Vec<String> {
    let net = &bridges.net;
    let home = std::env::var("HOME").unwrap_or_default();
    let mut args: Vec<String> = Vec::new();
    let mut push = |parts: &[&str]| args.extend(parts.iter().map(|s| (*s).to_string()));

    // Namespaces. Everything is unshared; the network is put back only when asked, which
    // is the one of these that a real build sometimes needs.
    push(&[
        "--unshare-user",
        "--unshare-ipc",
        "--unshare-pid",
        "--unshare-uts",
        "--unshare-cgroup-try",
    ]);
    if !matches!(net, Net::Unenforced) {
        push(&["--unshare-net"]);
    }
    // A process group of its own, so the child cannot push characters back into the
    // terminal Aether1 was started from, and dies with the parent rather than outliving it.
    push(&["--new-session", "--die-with-parent"]);

    // The host, readable so a toolchain works, writable nowhere -- or, for a connector,
    // not there at all beyond the directories that make a program runnable. See
    // `Access::system_only`.
    if access.system_only {
        for dir in SYSTEM_DIRS {
            push(&["--ro-bind-try", dir, dir]);
        }
        // Straight after the binds that brought them in, and before anything else, so no
        // later mount can be hidden by a mask and no mask can be hidden by a later mount.
        for (path, is_dir) in MASKED_IN_SYSTEM_DIRS {
            if *is_dir {
                // `--tmpfs` has no `-try` form, and a mount point it has to create inside the
                // read-only `/etc` above fails the whole box -- driven: a container with no
                // `/etc/ssh` got `bwrap: Can't mkdir /etc/ssh: Read-only file system` and no
                // shell at all. A directory that is not on this machine has nothing to hide.
                if Path::new(path).is_dir() {
                    push(&["--tmpfs", path]);
                }
            } else {
                push(&["--ro-bind-try", "/dev/null", path]);
            }
        }
    } else {
        push(&["--ro-bind", "/", "/"]);
    }
    push(&["--dev", "/dev", "--proc", "/proc"]);
    push(&["--tmpfs", "/tmp"]);

    // Home: gone, then the caches back. Skipped entirely in a system-only box, where the
    // home directory was never bound in and so has nothing to hide; `bwrap` creates the
    // mount point for the writable folder below on its own.
    if !home.is_empty() && !access.system_only {
        push(&["--tmpfs", &home]);
        for dir in CACHE_DIRS {
            let path = format!("{home}/{dir}");
            if Path::new(&path).is_dir() {
                push(&["--bind-try", &path, &path]);
            }
        }
        for file in MASKED_IN_CACHES {
            let path = format!("{home}/{file}");
            push(&["--ro-bind-try", "/dev/null", &path]);
        }
    }

    // The relay binary, bound back over the tmpfs that has just hidden it.
    //
    // When a socket is bridged in, the program the box runs is AETHER1 itself (see
    // `command`), and a very ordinary install puts AETHER1 under the operator's own home
    // directory -- `~/.local/bin/aether1`, a build tree in `~/src`, an AppImage in
    // `~/Applications`. The `--tmpfs` above hides all of it, so `bwrap` could not execute
    // the one program it had been told to run and failed with
    // `execvp ...: No such file or directory`: not a message about the model server, and not
    // one that names the home directory it is really about. Every command with a bridge
    // refused, on exactly the machines where AETHER1 was not installed system-wide.
    //
    // `~/.cargo` and the other cache directories come back above, which is why a
    // `cargo install`ed AETHER1 worked and hid how general the fault was.
    //
    // Read-only, and only for a box that is already running this binary as its entry point:
    // it is the program the kernel is about to execute either way, so this grants the box
    // nothing it did not already have. Placed after the caches so a cache bind cannot hide
    // it, and before the workspace so a project containing it still wins.
    if bridges.needs_relay() && !home.is_empty() {
        let relay = Path::new(program);
        if relay.is_absolute() && relay.starts_with(&home) {
            push(&["--ro-bind-try", program, program]);
        }
    }

    // The engine's own directory, after the caches so a cache path cannot hide it and
    // before the workspace so the workspace still wins. Writable regardless of
    // `write_workspace`: it is not part of the project. See `code_engine`.
    if let (Some(state), false) = (&access.engine_state, home.is_empty()) {
        push(&[
            "--bind",
            &state.to_string_lossy(),
            &format!("{home}/{}", crate::code_engine::DIR_NAME),
        ]);
    }

    // The scratch space, after the engine's directory and before the workspace, for the
    // same reason: the workspace still wins, and nothing above may hide this. Its own slot
    // writable, the drop box read-only -- see `code_scratch` for why those are not the same
    // permission. Both under `$HOME`, so the host's own paths need not be reachable in the
    // box for a hand-off to work.
    if let (Some(scratch), false) = (&access.scratch, home.is_empty()) {
        push(&[
            "--bind",
            &scratch.slot.to_string_lossy(),
            &format!(
                "{home}/{}/{}",
                crate::code_scratch::DIR_NAME,
                crate::code_scratch::MINE
            ),
        ]);
        push(&[
            "--ro-bind",
            &scratch.drop.to_string_lossy(),
            &format!(
                "{home}/{}/{}",
                crate::code_scratch::DIR_NAME,
                crate::code_scratch::SHARED
            ),
        ]);
    }

    // The way out, if there is one: a socket, not a route. It crosses the network
    // namespace because it is a file.
    if let Net::Proxied { socket } = net {
        push(&[
            "--bind",
            &socket.to_string_lossy(),
            crate::code_proxy::SOCKET_IN_SANDBOX,
        ]);
    }

    // The way to AETHER1's own model server, which is a second socket and not the same
    // door: this one carries no decision, because its single destination was fixed before
    // the box existed. See `code_model`.
    if let Some(socket) = &bridges.model {
        push(&[
            "--bind",
            &socket.to_string_lossy(),
            crate::code_model::SOCKET_IN_SANDBOX,
        ]);
    }

    // The folders the project named, before the workspace so the workspace still wins if
    // one of them contains it. Each is read-only unless the level said otherwise, which is
    // what makes "read my notes" a different answer from "reorganise my notes".
    for mount in &access.extra {
        let path = mount.path.to_string_lossy().to_string();
        push(&[
            if mount.write {
                "--bind-try"
            } else {
                "--ro-bind-try"
            },
            &path,
            &path,
        ]);
    }

    // The workspace, last so nothing above can hide it. Read-only at the Assistant level:
    // the agent can look at the project and run its tests, and cannot change it.
    let root_s = root.to_string_lossy().to_string();
    push(&[
        if access.write_workspace {
            "--bind"
        } else {
            "--ro-bind"
        },
        &root_s,
        &root_s,
    ]);

    // The project's policy directory, read-only over the writable workspace: what the project
    // has been trusted with is not something a command run inside that trust may rewrite.
    // The approved copy is what is obeyed either way (see code_policy::document); this is
    // so the file is not left saying something else. The engine's own state lives under the
    // same directory and is bound back writable, because resuming a session depends on it.
    if access.write_workspace {
        for name in [crate::code_policy::DIR, crate::code_policy::ALT_DIR] {
            let dir = root.join(name);
            if !dir.is_dir() {
                continue;
            }
            let dir_s = dir.to_string_lossy().to_string();
            push(&["--ro-bind", &dir_s, &dir_s]);
            let engine = dir.join("engine");
            if engine.is_dir() {
                let engine_s = engine.to_string_lossy().to_string();
                push(&["--bind", &engine_s, &engine_s]);
            }
        }
    }

    // AETHER1's own data directory, emptied, after the workspace for the same reason the
    // policy directory is: nothing above may hide it.
    //
    // The policy bind above protects the file; this protects the thing that is actually
    // obeyed. Nearly every control in AETHER CODE -- the four levels, the approved policy,
    // the permission switches, the always-allow list, the API keys, the pairing token -- is
    // a row in this one database. A build run out of the checkout keeps it *inside* the
    // checkout (`crate::settings_db_path`), and `code_workspace::refuse_unbounded_root`
    // refuses `/` and the home directory but not the folder AETHER1 is running from, so
    // `code workspace <the checkout>` is accepted without a word. At the Developer level the
    // workspace is bound writable, and that one mount was the whole of it: a sandboxed
    // command could write `code_run_unconfined=true` straight into the database and the next
    // `run` was unconfined, with nothing asked.
    //
    // Two decisions worth keeping:
    //
    // 1. **Emptied, not made read-only.** A read-only bind would still let the box *read*
    //    the API keys and the pairing token, which the host mount has always allowed and
    //    which there is no reason to keep allowing here.
    // 2. **At every level, not just the writable ones.** A read-only workspace says nothing
    //    about a database that sits outside it, and a mount over a path the box could not
    //    reach anyway costs nothing. One fewer condition to get right later.
    //
    // **One empty tmpfs over the whole directory**, rather than a read-only bind of it with
    // the database masked inside. The read-only version was the first draft of this and it
    // was wrong in a way worth recording, because it looked strictly safer than doing
    // nothing: the database has siblings. `github_auth::fallback_path` keeps a GitHub token
    // in this directory, `serve_tls::key_path` the LAN private key, `peers::peers_path` the
    // paired devices' tokens. A read-only bind of the directory hides none of those, and it
    // *adds* a mount -- so a box whose workspace was some unrelated project, which could not
    // see this directory at all before, would have been handed a readable GitHub token and a
    // proxy to carry it out on.
    //
    // A tmpfs answers the whole question at once: the box sees an empty directory. Nothing
    // to read, nothing it writes reaches the host, and no `-wal` to be replayed. The cost is
    // that a project cannot keep anything of its own at this path, and it does not: this is
    // AETHER1's own data directory and `backend/` is not tracked in this repository.
    //
    // Only a directory that exists on the host is named. A destination `bwrap` would have to
    // create inside the read-only host mount fails the whole box -- not a theoretical worry:
    // it broke `code_workspace`'s sandbox tests, where the database has never been opened.
    // Nothing is lost by the condition, because by the time any box can run,
    // `open_llm_engine` has created the directory.
    //
    // Skipped in a system-only box for the same reason the home block above is: `SYSTEM_DIRS`
    // binds no part of the disk where anything of a person's lives, so that box never had
    // this directory in it and there is nothing to empty. Mounting anyway would *create* the
    // path on `bwrap`'s own root, which is a directory where there was none.
    let settings_db = crate::settings_db_path();
    if let Some(dir) = settings_db
        .parent()
        .filter(|d| d.is_dir() && !access.system_only)
    {
        let dir_s = dir.to_string_lossy().to_string();
        push(&["--tmpfs", &dir_s]);
    }

    let cwd_s = cwd.to_string_lossy().to_string();
    push(&["--chdir", &cwd_s]);

    push(&["--", program]);
    args.extend(rest.iter().cloned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_binary_is_found_from_a_harness_in_either_cargo_layout() {
        let target = std::env::temp_dir().join(format!(
            "aether1_harness_layout_{}/target/debug",
            std::process::id()
        ));
        let old = target.join("deps");
        let new = target.join("build/aether1/a204add1e32060f6/out");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        let name = if cfg!(windows) {
            "aether1.exe"
        } else {
            "aether1"
        };
        std::fs::write(target.join(name), b"").unwrap();

        for dir in [&old, &new] {
            assert_eq!(
                built_binary_for_harness(&dir.join("aether1-a204add1e32060f6")),
                Some(target.join(name)),
                "from {}",
                dir.display()
            );
        }
        // `build/aether1` is a directory with the binary's name on the way up, and is not it.
        assert!(target.join("build/aether1").is_dir());
        // The program itself, and anything else that is not a harness, is left alone.
        assert_eq!(built_binary_for_harness(&old.join("aether1")), None);
        assert_eq!(built_binary_for_harness(&old.join("aether1-old")), None);
        assert_eq!(built_binary_for_harness(&old.join("aurora1")), None);
    }

    fn test_db() -> MemoryDb {
        let path = std::env::temp_dir().join(format!(
            "aether1_code_sandbox_{}_{:?}.db",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(&path).expect("open test db")
    }

    /// All four combinations of the two things that decide this, against a sandbox handed
    /// in rather than detected -- so the Windows case is covered on a machine that is not
    /// Windows, which is the whole reason this lives in its own function.
    #[test]
    fn local_only_blocks_running_only_where_the_network_cannot_be_cut() {
        let cannot = Sandbox::Unavailable("there is no sandbox for this platform yet");
        let can = Sandbox::Bubblewrap {
            bwrap: PathBuf::from("/usr/bin/bwrap"),
            can_unshare_net: true,
        };
        // Bubblewrap that cannot unshare a network namespace: confinement works, the
        // network half does not, and that is the Linux shape of the same problem.
        let half = Sandbox::Bubblewrap {
            bwrap: PathBuf::from("/usr/bin/bwrap"),
            can_unshare_net: false,
        };

        let off = test_db();
        assert!(
            local_only_blocks_running(&off, &cannot).is_none(),
            "with the mode off this is not its business, whatever the machine is"
        );

        let on = test_db();
        on.set_setting(crate::local_only::SETTING, &serde_json::json!(true))
            .unwrap();
        assert!(
            local_only_blocks_running(&on, &can).is_none(),
            "a machine that can cut the network is already handled by network_for, which \
             hands the box no route at all -- refusing here as well would stop a command \
             that was never going to reach anything"
        );

        for sandbox in [&cannot, &half] {
            let refusal = local_only_blocks_running(&on, sandbox)
                .expect("a machine that cannot cut the network cannot keep the promise");
            assert!(
                refusal.contains("local-only mode is on"),
                "the refusal names the mode: {refusal}"
            );
            assert!(
                refusal.contains("turn local-only mode off"),
                "and offers the way out that actually changes what is being agreed to: \
                 {refusal}"
            );
        }
    }

    /// The hole this closes: the sandbox had its own network switch and local-only mode was
    /// not one of the things it asked. An operator who turned the sandbox network on months
    /// ago to let builds fetch dependencies, and local-only mode on this morning, got a web
    /// row reading "nothing reaches the internet" and a `cargo build` reaching crates.io.
    ///
    /// Asserted through `network_for` rather than `network_allowed`, because that is the
    /// question every caller actually asks -- including `code_effective`'s network row,
    /// which is why the report now agrees with the behaviour instead of contradicting it.
    #[test]
    fn local_only_mode_cuts_the_sandbox_network_whatever_the_switch_says() {
        let db = test_db();
        db.set_setting(NETWORK_SETTING, &serde_json::json!(true))
            .unwrap();
        db.set_setting(crate::local_only::SETTING, &serde_json::json!(true))
            .unwrap();

        // The operator's own switch reads back as they left it -- it is overruled, not
        // rewritten, and a report that showed it as off would be lying in the other
        // direction.
        assert!(
            network_allowed(&db),
            "the sandbox network setting is still what the operator chose"
        );

        // A box that cannot cut the network is a different conversation (see Net::Unenforced
        // and the row that owns up to it), so this pins the case where enforcement is real.
        let sandbox = Sandbox::Bubblewrap {
            bwrap: PathBuf::from("/usr/bin/bwrap"),
            can_unshare_net: true,
        };
        assert!(
            matches!(network_for(&sandbox, &db), Net::None),
            "local-only mode outranks the sandbox's network switch"
        );
    }

    fn args_for(network: bool) -> Vec<String> {
        args_for_net(if network {
            &Net::Unenforced
        } else {
            &Net::None
        })
    }

    fn args_for_net(net: &Net) -> Vec<String> {
        args_for_bridges(&Bridges::net_only(net.clone()))
    }

    fn args_for_bridges(bridges: &Bridges) -> Vec<String> {
        bwrap_args(
            "python3",
            &["-c".to_string(), "print(1)".to_string()],
            Path::new("/w/sub"),
            Path::new("/w"),
            bridges,
            &Access::project_only(),
        )
    }

    /// The database that confines the box is not reachable from inside it, at any level.
    ///
    /// Read off the argument list, which is where this property lives: the mask has to come
    /// *after* the workspace bind, because the mounts are applied in order and a workspace
    /// that contains the database would otherwise bind it back writable. That ordering is
    /// the whole fix, so it is what the test checks rather than merely that the flag appears
    /// somewhere.
    #[test]
    fn the_settings_database_is_masked_after_the_workspace_at_every_level() {
        // A database of this test's own, in a temp directory, so the assertions are about a
        // directory that really exists without touching the operator's -- and so the mount
        // is over a directory this test owns. `AETHER1_CODE_EVAL_DB` is the one supported
        // way to move the database, and `settings_db_path` honours it first for exactly the
        // reason it matters here: when it is set, that file *is* the settings database.
        let _env = crate::tools::fs_guard::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("aether1_dbmask_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("aether1_memory.db");
        std::fs::write(&db, "sqlite").unwrap();
        // A write-ahead log, present the way it is while the database is being written, and
        // a sibling standing in for the GitHub token, the LAN key and the peer tokens that
        // really do live beside the database.
        std::fs::write(dir.join("aether1_memory.db-wal"), "wal").unwrap();
        std::fs::write(dir.join("github_token"), "ghp_secret").unwrap();
        let previous = std::env::var("AETHER1_CODE_EVAL_DB").ok();
        std::env::set_var("AETHER1_CODE_EVAL_DB", &db);

        let dir_s = dir.to_string_lossy().to_string();

        for (what, access) in [
            ("a read-only workspace", Access::project_only()),
            (
                "a writable workspace",
                Access {
                    write_workspace: true,
                    ..Access::project_only()
                },
            ),
        ] {
            let args = bwrap_args(
                "python3",
                &["-c".to_string(), "print(1)".to_string()],
                Path::new("/w/sub"),
                Path::new("/w"),
                &Bridges::net_only(Net::None),
                &access,
            );
            let joined = args.join(" ");
            assert!(
                joined.contains(&format!("--tmpfs {dir_s}")),
                "{what}: the data directory is emptied, so the database cannot be read, \
                 written, or replaced by a write-ahead log beside it -- {joined}"
            );
            assert!(
                !joined.contains(&format!("--ro-bind {dir_s} {dir_s}")),
                "{what}: and not merely made read-only, which would leave the GitHub token \
                 and the LAN key beside it readable -- {joined}"
            );

            // The ordering, which is the part that matters: the workspace is bound first and
            // the mask goes over it, not under.
            let workspace = args
                .iter()
                .position(|a| a == "/w")
                .expect("the workspace is bound");
            let mask = args
                .iter()
                .position(|a| *a == dir_s)
                .expect("the data directory is emptied");
            assert!(
                mask > workspace,
                "{what}: the tmpfs must come after the workspace bind, or a workspace \
                 holding the database binds it back writable -- {joined}"
            );
        }

        // The directory is what is named, so a database that has never been opened changes
        // nothing: the box still sees an empty directory there and cannot create one.
        std::fs::remove_file(&db).unwrap();
        std::fs::remove_file(dir.join("aether1_memory.db-wal")).unwrap();
        let joined = args_for(false).join(" ");
        assert!(
            joined.contains(&format!("--tmpfs {dir_s}")),
            "an unopened database still has its directory emptied -- {joined}"
        );

        // And a directory that does not exist at all names nothing, because a mount point
        // `bwrap` would have to create inside the read-only host fails the whole box.
        let _ = std::fs::remove_dir_all(&dir);
        let joined = args_for(false).join(" ");
        assert!(
            !joined.contains(&dir_s),
            "a data directory that is not there is not mounted -- {joined}"
        );

        // A connector's box never had this directory in it -- `SYSTEM_DIRS` binds no part of
        // the disk where anything of a person's lives -- so it is not emptied there either.
        // Mounting anyway would create the path on `bwrap`'s own root.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&db, "sqlite").unwrap();
        let connector = bwrap_args(
            "python3",
            &["server.py".to_string()],
            Path::new("/data/weather"),
            Path::new("/data/weather"),
            &Bridges::net_only(Net::None),
            &Access::system_only(true),
        )
        .join(" ");
        assert!(
            !connector.contains(&dir_s),
            "a system-only box has nothing of AETHER1's to empty -- {connector}"
        );

        match previous {
            Some(p) => std::env::set_var("AETHER1_CODE_EVAL_DB", p),
            None => std::env::remove_var("AETHER1_CODE_EVAL_DB"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The question a caller asks before binding a path somebody typed.
    ///
    /// The answer has to be yes for anything under the system directories, because binding
    /// one of those a second time fails the box outright where the path inside it is a
    /// symbolic link -- `/usr/bin/python3` on most distributions. And no for a masked path,
    /// which is in the box only as an empty file or an empty directory on purpose.
    #[test]
    fn the_system_directories_are_already_in_a_system_only_box_and_the_masks_are_not() {
        for already in [
            "/usr/bin/python3",
            "/usr",
            "/etc/ssl/certs/ca-certificates.crt",
            "/opt/weather/server.py",
            "/lib64/ld-linux-x86-64.so.2",
        ] {
            assert!(
                already_in_system_box(Path::new(already)),
                "{already} is bound by SYSTEM_DIRS"
            );
        }
        for not in [
            "/home/me/servers/weather.py",
            "/srv/data",
            "/",
            "/var/lib/x",
        ] {
            assert!(!already_in_system_box(Path::new(not)), "{not}");
        }
        // Masked, so not reported as present however the path is spelled.
        for masked in ["/etc/shadow", "/etc/ssh", "/etc/ssh/ssh_host_rsa_key"] {
            assert!(!already_in_system_box(Path::new(masked)), "{masked}");
            assert!(mask_covering(Path::new(masked)).is_some(), "{masked}");
        }
        assert_eq!(mask_covering(Path::new("/etc/ssl/certs")), None);
        // Component-wise, so a directory that merely starts with the same letters is not
        // mistaken for one that is bound.
        assert!(!already_in_system_box(Path::new("/usr-local/x")));
    }

    /// What a connector's box is, read straight off the argument list.
    ///
    /// Written after a stub connector was handed `/home/<operator>/secret.txt` out of a
    /// box that had just hidden `~/.ssh`: read-only is not the same as out of reach, and
    /// the whole disk was in there because `--ro-bind / /` put it there.
    #[test]
    fn a_system_only_box_has_no_disk_in_it_beyond_the_system_directories() {
        let args = bwrap_args(
            "python3",
            &["server.py".to_string()],
            Path::new("/data/weather"),
            Path::new("/data/weather"),
            &Bridges::net_only(Net::None),
            &Access::system_only(true),
        );
        let joined = args.join(" ");

        // The thing that was wrong: the whole filesystem, read-only.
        let whole_disk = args
            .windows(3)
            .any(|w| w[0] == "--ro-bind" && w[1] == "/" && w[2] == "/");
        assert!(
            !whole_disk,
            "a connector's box still binds the whole disk: {joined}"
        );

        // What is there instead: enough to run a program, and nothing else.
        for dir in ["/usr", "/etc", "/lib"] {
            assert!(
                args.windows(3)
                    .any(|w| w[0] == "--ro-bind-try" && w[1] == dir && w[2] == dir),
                "{dir} should be in a connector's box: {joined}"
            );
        }
        // And what is not. These are named rather than inferred, because the point of the
        // test is the list -- a later edit that adds /home to SYSTEM_DIRS should fail here
        // rather than in somebody's vault.
        for dir in ["/home", "/root", "/mnt", "/media", "/srv", "/var"] {
            assert!(
                !args.iter().any(|a| a == dir),
                "{dir} should not be in a connector's box: {joined}"
            );
        }
        // Its own folder, writable, so a server can keep a cache.
        assert!(
            args.windows(3)
                .any(|w| w[0] == "--bind" && w[1] == "/data/weather"),
            "the connector's own folder should be writable: {joined}"
        );
        // No way out.
        assert!(args.iter().any(|a| a == "--unshare-net"), "{joined}");
    }

    /// `$HOME` passed through names the operator's home, which a connector's box does not
    /// contain; a server that keeps its state there would write nowhere. It is pointed at the
    /// folder the connector was given instead, and a box that is not system-only keeps the
    /// operator's own value.
    #[test]
    fn a_connector_is_told_its_own_folder_is_home() {
        let sandbox = Sandbox::Bubblewrap {
            bwrap: PathBuf::from("/usr/bin/bwrap"),
            can_unshare_net: true,
        };
        let home_of = |access: &Access| {
            let cmd = command(
                &sandbox,
                "python3",
                &[],
                Path::new("/data/weather"),
                Path::new("/data/weather"),
                &Bridges::net_only(Net::None),
                access,
            );
            cmd.get_envs()
                .find(|(k, _)| *k == "HOME")
                .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
        };
        assert_eq!(
            home_of(&Access::system_only(true)).as_deref(),
            Some("/data/weather")
        );
        assert_ne!(
            home_of(&Access::project_only()).as_deref(),
            Some("/data/weather")
        );
    }

    /// The ordinary box is untouched by the one above.
    #[test]
    fn a_command_the_operator_starts_still_gets_the_toolchain() {
        let args = args_for_net(&Net::None);
        assert!(
            args.windows(3)
                .any(|w| w[0] == "--ro-bind" && w[1] == "/" && w[2] == "/"),
            "a build still needs the system's own files"
        );
    }

    /// The four properties the whole module exists for, read straight off the argument
    /// list. This runs on a machine with no bubblewrap, and on Windows.
    #[test]
    fn the_arguments_say_read_only_host_writable_workspace_hidden_home_no_network() {
        let args = args_for(false);
        let joined = args.join(" ");
        assert!(joined.contains("--ro-bind / /"), "{joined}");
        assert!(joined.contains("--bind /w /w"), "{joined}");
        assert!(joined.contains("--unshare-net"), "{joined}");
        assert!(joined.contains("--chdir /w/sub"), "{joined}");
        assert!(args.ends_with(&[
            "python3".to_string(),
            "-c".to_string(),
            "print(1)".to_string()
        ]));

        // The workspace bind comes after every mount that could hide it.
        let workspace = args.iter().position(|a| a == "/w").expect("workspace bind");
        let ro_host = args
            .iter()
            .position(|a| a == "--ro-bind")
            .expect("host bind");
        assert!(
            ro_host < workspace,
            "the host must be mounted before the workspace"
        );
    }

    /// The shape the whole proxy rests on: a box that can reach the network through the
    /// proxy still has no network namespace of its own to route from. The socket is the
    /// only way out, and it is a file rather than a route, which is why it crosses.
    #[test]
    fn a_proxied_box_keeps_its_network_namespace_and_gets_only_a_socket() {
        let args = args_for_net(&Net::Proxied {
            socket: PathBuf::from("/var/aether1/net.sock"),
        });
        let joined = args.join(" ");
        assert!(
            joined.contains("--unshare-net"),
            "a proxied box is still cut off from the network: {joined}"
        );
        assert!(
            joined.contains(&format!(
                "--bind /var/aether1/net.sock {}",
                crate::code_proxy::SOCKET_IN_SANDBOX
            )),
            "and reaches the proxy through one socket: {joined}"
        );
    }

    /// A box with a way out is no use to a tool that cannot see it. Node's `fetch` reads
    /// `NODE_USE_ENV_PROXY`, not the proxy variables, so without this the Proxied and
    /// Unenforced states look offline to it while the proxy sits there waiting.
    #[test]
    fn a_box_with_a_way_out_points_node_at_it_too() {
        let root = std::env::temp_dir();
        let sandbox = Sandbox::Bubblewrap {
            bwrap: PathBuf::from("/usr/bin/bwrap"),
            can_unshare_net: true,
        };
        for net in [
            Net::Proxied {
                socket: PathBuf::from("/var/aether1/net.sock"),
            },
            Net::Unenforced,
        ] {
            let cmd = command(
                &sandbox,
                "node",
                &[],
                &root,
                &root,
                &Bridges::net_only(net.clone()),
                &Access::default(),
            );
            let env: Vec<_> = cmd.get_envs().collect();
            assert!(
                env.contains(&(
                    std::ffi::OsStr::new("NODE_USE_ENV_PROXY"),
                    Some(std::ffi::OsStr::new("1"))
                )),
                "{net:?} sets the proxy variables, so it must set this one too: {env:?}"
            );
        }
    }

    /// The other half of the rule above: a box with no way out must not claim one. A
    /// variable pointing at a relay that is not there would have Node reporting a proxy
    /// failure where the honest answer is that the network is off.
    #[test]
    fn a_box_with_no_way_out_claims_none() {
        let root = std::env::temp_dir();
        let sandbox = Sandbox::Bubblewrap {
            bwrap: PathBuf::from("/usr/bin/bwrap"),
            can_unshare_net: true,
        };
        let cmd = command(
            &sandbox,
            "node",
            &[],
            &root,
            &root,
            &Bridges::default(),
            &Access::default(),
        );
        let keys: Vec<_> = cmd.get_envs().map(|(k, _)| k).collect();
        for key in [
            "NODE_USE_ENV_PROXY",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "http_proxy",
            "https_proxy",
        ] {
            assert!(
                !keys.contains(&std::ffi::OsStr::new(key)),
                "a box with no network must not set {key}"
            );
        }
    }

    /// The model socket is bridged in the same way the proxy's is -- a file, which crosses
    /// a network namespace -- and the box still has no route. See `code_model`.
    #[test]
    fn the_model_socket_crosses_into_a_box_that_still_has_no_network() {
        let args = args_for_bridges(&Bridges {
            net: Net::None,
            model: Some(PathBuf::from("/var/aether1/model.sock")),
        });
        let joined = args.join(" ");
        assert!(
            joined.contains("--unshare-net"),
            "the model socket is not a network: {joined}"
        );
        assert!(
            joined.contains(&format!(
                "--bind /var/aether1/model.sock {}",
                crate::code_model::SOCKET_IN_SANDBOX
            )),
            "and the socket is bound in: {joined}"
        );
        assert!(
            !joined.contains(crate::code_proxy::SOCKET_IN_SANDBOX),
            "a box given the brain has not been given the network: {joined}"
        );
    }

    /// An AETHER1 installed inside the operator's own home directory is still executable
    /// inside the box.
    ///
    /// The failure this closes took out every bridged command on an ordinary install.
    /// `command` runs AETHER1 itself as the box's entry point whenever a socket is bridged,
    /// and `$HOME` is replaced by a tmpfs -- so an AETHER1 at `~/.local/bin/aether1`, or in a
    /// build tree under `~`, was hidden from the one program the box had been told to run.
    /// `bwrap` reported `execvp ...: No such file or directory`, which says nothing about the
    /// home directory it is really about and nothing about the model server the operator was
    /// trying to reach. `~/.cargo` comes back with the caches, so a `cargo install`ed AETHER1
    /// worked and hid how general the fault was. CI met it as three sandbox tests failing,
    /// because a GitHub runner checks the repository out underneath `/home/runner`.
    #[test]
    fn an_aether1_inside_the_home_directory_is_still_runnable_in_the_box() {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.is_empty() {
            return;
        }
        let root = std::env::temp_dir();
        let inside = format!("{home}/.local/bin/aether1");
        let model = Some(PathBuf::from("/var/aether1/model.sock"));

        let args = bwrap_args(
            &inside,
            &[],
            &root,
            &root,
            &Bridges {
                net: Net::None,
                model: model.clone(),
            },
            &Access::project_only(),
        );

        // The tmpfs hides it, so the bind that brings it back has to come after.
        let tmpfs = args
            .windows(2)
            .position(|w| w[0] == "--tmpfs" && w[1] == home)
            .expect("the home tmpfs");
        let bound = args
            .windows(3)
            .position(|w| w[0] == "--ro-bind-try" && w[1] == inside && w[2] == inside)
            .unwrap_or_else(|| panic!("the relay binary should be bound back: {args:?}"));
        assert!(
            tmpfs < bound,
            "and after the tmpfs, or it would be hidden again: {args:?}"
        );

        // Read-only: the box runs this binary, it does not get to rewrite it.
        assert!(
            !args
                .windows(2)
                .any(|w| (w[0] == "--bind" || w[0] == "--bind-try") && w[1] == inside),
            "the relay binary is never writable: {args:?}"
        );

        // A box with nothing bridged runs the operator's program directly, so there is no
        // relay binary to bind and nothing extra is opened up.
        let plain = bwrap_args(
            &inside,
            &[],
            &root,
            &root,
            &Bridges::default(),
            &Access::project_only(),
        );
        // It is still the program at the end of the argv -- that is what the box runs. What
        // must not be there is the bind, because without a bridge the box runs the
        // operator's own program and AETHER1 is not its entry point.
        assert!(
            !plain
                .windows(3)
                .any(|w| w[0] == "--ro-bind-try" && w[1] == inside && w[2] == inside),
            "nothing bridged means no relay, so nothing to bind back: {plain:?}"
        );
    }

    /// The relay is told which doors to open, one flag per socket, so a box with one bridge
    /// does not get a port with nothing behind it -- and a box with neither is not wrapped
    /// at all, which is how `code run` has always worked with the network off.
    #[test]
    fn the_relay_opens_exactly_the_doors_the_box_has() {
        let root = std::env::temp_dir();
        let sandbox = Sandbox::Bubblewrap {
            bwrap: PathBuf::from("/usr/bin/bwrap"),
            can_unshare_net: true,
        };
        let argv_for = |bridges: &Bridges| -> String {
            let cmd = command(
                &sandbox,
                "node",
                &[],
                &root,
                &root,
                bridges,
                &Access::default(),
            );
            cmd.get_args()
                .map(|a| a.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(" ")
        };

        let net = Net::Proxied {
            socket: PathBuf::from("/var/aether1/net.sock"),
        };
        let model = Some(PathBuf::from("/var/aether1/model.sock"));

        let both = argv_for(&Bridges {
            net: net.clone(),
            model: model.clone(),
        });
        assert!(both.contains("--net-relay"), "{both}");
        assert!(both.contains("--net-socket"), "{both}");
        assert!(both.contains("--model-socket"), "{both}");

        let brain_only = argv_for(&Bridges {
            net: Net::None,
            model,
        });
        assert!(brain_only.contains("--net-relay"), "{brain_only}");
        assert!(brain_only.contains("--model-socket"), "{brain_only}");
        assert!(
            !brain_only.contains("--net-socket"),
            "no proxy, so no proxy port: {brain_only}"
        );

        let network_only = argv_for(&Bridges { net, model: None });
        assert!(network_only.contains("--net-socket"), "{network_only}");
        assert!(
            !network_only.contains("--model-socket"),
            "no brain, so no brain port: {network_only}"
        );

        let neither = argv_for(&Bridges::default());
        assert!(
            !neither.contains("--net-relay"),
            "nothing to bridge means the command is run directly: {neither}"
        );
    }

    #[test]
    fn the_network_comes_back_only_when_asked() {
        assert!(!args_for(true).iter().any(|a| a == "--unshare-net"));
    }

    /// `HOME` is replaced before the caches are bound back, and the masks come last of the
    /// three, so a token inside a bound cache is still hidden.
    #[test]
    fn home_is_hidden_before_anything_is_bound_back() {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.is_empty() {
            return;
        }
        let args = args_for(false);
        let tmpfs = args
            .windows(2)
            .position(|w| w[0] == "--tmpfs" && w[1] == home)
            .expect("home tmpfs");
        let masked = args
            .iter()
            .position(|a| a.starts_with(&format!("{home}/.cargo/credentials")))
            .expect("masked credential");
        assert!(tmpfs < masked);
    }

    /// Nothing but the passthrough list reaches the child -- the test that stops an API key
    /// in Aether1's environment from being readable by a build script.
    #[test]
    fn the_environment_is_rebuilt_from_a_short_list() {
        std::env::set_var("AETHER1_TEST_SECRET", "sk-not-for-build-scripts");
        assert!(!passthrough_env().contains_key("AETHER1_TEST_SECRET"));
        std::env::remove_var("AETHER1_TEST_SECRET");
    }

    /// A box that cannot cut the network says so in the same line that says it confines,
    /// because an operator reading "confined" should not have to ask a second question.
    #[test]
    fn a_box_that_cannot_cut_the_network_says_that_too() {
        let limited = Sandbox::Bubblewrap {
            bwrap: PathBuf::from("/usr/bin/bwrap"),
            can_unshare_net: false,
        };
        assert!(limited.confines());
        assert!(!limited.can_cut_network());
        assert!(limited.description().contains("cut the network"));
    }

    #[test]
    fn an_unavailable_sandbox_says_so_plainly() {
        let none = Sandbox::Unavailable("bubblewrap is not installed");
        assert!(!none.confines());
        assert!(none.description().contains("not confined"));
        assert!(unconfined_refusal(&none).contains("bubblewrap is not installed"));
    }
}

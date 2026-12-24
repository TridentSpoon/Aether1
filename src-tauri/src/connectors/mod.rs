//! Connectors: other people's tools, running inside AETHER1's own box.
//!
//! An MCP server is a small program that offers a model some tools -- a search, a ticket
//! tracker, a house full of lights. Every agent worth the name can connect one. The thing
//! none of them can say is what this module is for.
//!
//! **Connecting a tool is not the same act as trusting it.** Everywhere else, an MCP server
//! runs as the operator, with the operator's files, keys and network: the editor's,
//! Claude's, the terminal agent's. The approval the operator gives is a decision about the
//! *author*, because there is no boundary to put the program inside. Here there is one
//! already -- `code_sandbox` -- so a connector is started in it, with a folder of its own,
//! no home directory, and no way out to the network. What the operator approves is a tool
//! call, not a stranger.
//!
//! Three decisions worth stating, because each one could have gone the other way:
//!
//!   * **Discovery is a tool call, not an index.** The same choice `tools::skills` makes,
//!     for the same reason and with the same payoff: nothing about a connector is in the
//!     system prompt until the model asks for it, so the number of connected servers stops
//!     mattering. Ten connectors cost what none do. Agents that put every connected
//!     server's tools in the context cannot add the tenth without paying for it on every
//!     turn, forever.
//!   * **A connector tool is never registered as a tool of AETHER1's own.** It is reached
//!     through `use_connector`, which is one tool with one approval path. A registry that
//!     grew names at runtime would mean the catalogue, the consent list, the always-allow
//!     list and the action log all had entries nobody had read -- and a server could pick
//!     its own name in all four.
//!   * **No network, in this first version.** `code_proxy` judges a request against the
//!     *project's* policy file, and handing a connector that policy would widen what the
//!     project allowed to something the operator never pointed at a project. So a connector
//!     gets `Net::None` -- a box with a loopback interface and no route anywhere -- and a
//!     server that needs the internet is refused with a sentence saying so, rather than
//!     being quietly given the project's allowances. Per-connector egress is the next step
//!     and it belongs in `code_proxy`, not here.

pub mod client;
pub mod recipes;

use std::path::PathBuf;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::llm::MemoryDb;

/// Where the operator's connectors are kept.
///
/// One setting holding the list, rather than a table: it is a handful of records the
/// operator typed, it is read whole every time it is read at all, and the settings table is
/// already what `/api/settings` guards (see the allowlist from #304).
pub const SETTING: &str = "connectors";

/// Where a connector's own folder lives, under the app's data directory.
pub const DIR_NAME: &str = "connectors";

/// The most connectors that may be configured.
///
/// Not a technical limit -- discovery by call means they cost nothing per turn -- but a
/// bound on the damage a mistake in the settings pane can do, and a number large enough
/// that nobody reasonable meets it.
pub const MAX_SERVERS: usize = 32;

/// One connector, as the operator configured it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    /// What the operator calls it. Also the folder name, so it is checked rather than
    /// trusted -- see `valid_name`.
    pub name: String,
    /// The program to run. Spawned directly, never through a shell, so nothing in the
    /// arguments can be read as syntax.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// What the server said its tools were, the last time it was asked.
    ///
    /// Cached so that `find_connector` can answer without starting every configured server:
    /// discovery that spawned a process per connector would make the cheap call the
    /// expensive one. Refreshed by `probe`, which the settings pane runs when a connector is
    /// added or changed.
    #[serde(default)]
    pub tools: Vec<CachedTool>,
    /// Tools the operator has said may run without being asked each time.
    ///
    /// Per tool of this connector, rather than through the always-allow list that
    /// `tools::consent` keeps: that list is keyed by AETHER1's own tool names, and
    /// pre-approving `use_connector` there would pre-approve every tool of every connector
    /// at once -- which is precisely the question the operator was not asked.
    #[serde(default)]
    pub allowed: Vec<String>,
    /// What the last probe said, for the settings pane: the server's own name and version,
    /// or why it could not be reached.
    #[serde(default)]
    pub status: String,
    /// Which revision of the protocol the last probe found this server speaking, so that a
    /// call does not have to ask again. `2026-07-28` is the revision without a handshake; any
    /// other value, or none, is the older way. Written only by `probe`.
    #[serde(default)]
    pub protocol: String,
    /// What the server called itself and which version it said it was, the last time it was
    /// asked. Empty if it never said. Shown beside the status, because "14 tools offered"
    /// says nothing about whether this is last month's server or one from two years ago.
    #[serde(default)]
    pub reported_name: String,
    #[serde(default)]
    pub reported_version: String,
    /// Environment the program is started with, set by the recipe it came from and nothing
    /// else: a page cannot post one, and a connector whose command changes loses it. `{own}`
    /// stands for the connector's own writable folder and is filled in at start.
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

/// One tool, as a server described it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub input_schema: Value,
    /// Whether this tool has ever actually answered on this machine.
    ///
    /// Set by the bench in the settings pane and by nothing else. A connector that starts
    /// and lists its tools has proved only that it can list: a server whose every call
    /// throws passes every check AETHER1 has, so "offers a tool" is not evidence that the
    /// tool works. The tick that lets a tool run without being asked about waits for this.
    #[serde(default)]
    pub answered: bool,
}

impl Server {
    /// Whether this connector may run `tool` without the operator being asked first.
    pub fn pre_approved(&self, tool: &str) -> bool {
        self.allowed.iter().any(|t| t == tool)
    }

    fn find_tool(&self, tool: &str) -> Option<&CachedTool> {
        self.tools.iter().find(|t| t.name == tool)
    }
}

/// Whether a name may be used for a connector.
///
/// It becomes a folder under the app's data directory, so the shapes that are not names --
/// anything with a separator, a dot run, or a character a filesystem argues about -- are
/// refused here rather than resolved later. The same reasoning as `vault::resolve_note`:
/// check the shape where the name is accepted, not where it is used.
pub fn valid_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 {
        return Err("a connector's name must be between 1 and 64 characters".to_string());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(
            "a connector's name may only contain letters, digits, dashes and underscores"
                .to_string(),
        );
    }
    Ok(())
}

/// Every configured connector.
pub fn load(db: &MemoryDb) -> Vec<Server> {
    let raw = db.get_setting_string(SETTING, "[]");
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Replaces the list.
pub fn save(db: &MemoryDb, servers: &[Server]) -> Result<(), String> {
    if servers.len() > MAX_SERVERS {
        return Err(format!(
            "at most {MAX_SERVERS} connectors can be configured"
        ));
    }
    for server in servers {
        valid_name(&server.name)?;
        if server.command.trim().is_empty() {
            return Err(format!("{} has no command to run", server.name));
        }
        // Refused where it is typed, not only where it is started: an operator who names
        // their whole home folder should be told so in the pane they typed it in.
        operator_named_paths(server)?;
    }
    let mut seen = std::collections::BTreeSet::new();
    for server in servers {
        if !seen.insert(server.name.to_ascii_lowercase()) {
            return Err(format!("two connectors are both called {}", server.name));
        }
    }
    db.set_setting(SETTING, &json!(servers))
        .map_err(|e| format!("the connectors could not be saved: {e}"))
}

/// One connector by name.
pub fn get(db: &MemoryDb, name: &str) -> Option<Server> {
    load(db)
        .into_iter()
        .find(|s| s.name.eq_ignore_ascii_case(name))
}

/// The folder a connector is given, which is the only writable thing in its box.
pub fn root(name: &str) -> Result<PathBuf, String> {
    valid_name(name)?;
    let base = crate::paths::app_data_dir()
        .ok_or("this machine has no application data directory")?
        .join(DIR_NAME)
        .join(name);
    std::fs::create_dir_all(&base)
        .map_err(|e| format!("{} could not be created: {e}", base.display()))?;
    Ok(base)
}

/// Starts a connector inside the sandbox and completes the handshake.
///
/// Fails closed: on a machine with no sandbox this refuses rather than running the server
/// as the operator. The switch that overrides it is `code_sandbox`'s existing one, not a
/// second one of this module's own -- "run things on this machine unconfined" is a decision
/// the operator should make once, in one place, with one sentence attached.
pub fn open(db: &MemoryDb, server: &Server) -> Result<client::Session, String> {
    let mut session = launch(db, server)?;
    if server.protocol == client::MODERN_VERSION {
        // No handshake in this revision: the first request says everything the handshake
        // used to. A server that has since stopped speaking it answers with an error that
        // says to check the connector again, which is what refreshes this record.
        session.set_modern(true);
    } else {
        session
            .initialize()
            .map_err(|why| explain_start(&session, why))?;
    }
    Ok(session)
}

/// Starts the connector's process in its box and wraps it, without speaking to it.
fn launch(db: &MemoryDb, server: &Server) -> Result<client::Session, String> {
    let sandbox = crate::code_sandbox::detect();
    if !sandbox.confines() && !crate::code_sandbox::unconfined_allowed(db) {
        return Err(format!(
            "{} was not started: {}. A connector is somebody else's program, so it is only \
             run inside the sandbox. Install bubblewrap, or switch on \"run commands \
             unconfined\" in Settings if you accept what that means.",
            server.name,
            sandbox.description()
        ));
    }
    let root = root(&server.name)?;
    let mut access = crate::code_sandbox::Access::system_only(true);
    access.extra = operator_named_paths(server)?;
    let child = crate::code_sandbox::command(
        &sandbox,
        &server.command,
        &server.args,
        &root,
        &root,
        // No way out and no path to the model server. See the note at the top of this
        // module: the project's egress policy is the project's, and a connector is not one.
        &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::None),
        // Its own folder, writable, and no part of the disk where the operator keeps
        // anything. `project_only` would have been the obvious choice and is the wrong
        // one: it leaves `--ro-bind / /` in place, and a stub connector asked for
        // `/home/<operator>/secret.txt` and was handed it. See `Access::system_only`.
        &access,
    )
    .envs(
        server
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.replace("{own}", &root.to_string_lossy()))),
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    // Captured, not discarded: a server's standard error is where it says why it will not
    // start, and the 2026-07-28 revision names it as where logging goes. `client::Session`
    // keeps the tail and puts it in the failure, so an operator is told "No module named
    // 'mcp'" rather than "the connector closed without answering". It is never read as
    // protocol, and a chatty server still cannot write into AETHER1's own output.
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|e| format!("{} could not be started: {e}", server.command))?;

    // Take stdin back out of the child only once: `Session` writes through it.
    if child.stdin.is_none() {
        return Err("the connector was started without a writable input".to_string());
    }
    client::Session::new(child)
}

/// A failure to start, with what the program said on its error output if it said anything.
fn explain_start(session: &client::Session, why: String) -> String {
    if why.contains("on its error output") {
        return why;
    }
    let err = session.stderr_tail();
    if err.is_empty() {
        why
    } else {
        format!("{why}. The connector said on its error output: {err}")
    }
}

/// The paths the operator themselves named in a connector's command line, bound read-only
/// so the box can actually run it.
///
/// A connector installed by a package manager needs nothing here -- `/usr` and `/opt` are
/// already in the box. A connector that is a script somewhere does: `python3
/// /home/me/servers/weather.py` would otherwise start an interpreter that cannot see its
/// own script, which is a confusing failure rather than a safe one.
///
/// What is bound is exactly what the operator typed into the settings pane and can see
/// there, read-only, and only when it exists. Nothing widens this at runtime: the model
/// does not get to add an argument, because the command line is the record's and not the
/// call's.
fn operator_named_paths(server: &Server) -> Result<Vec<crate::code_policy::Mount>, String> {
    // The protected roots are compared as the disk has them, the same way the named path is:
    // with `HOME` or the data directory behind a link, the lexical spelling would never
    // match the resolved one and the whole check would be a no-op.
    let home = crate::paths::home_dir().map(|p| canonical_or_self(&p));
    let data = crate::paths::app_data_dir().map(|p| canonical_or_self(&p));
    // The one folder inside the data directory this connector may be pointed at: its own.
    let own = data.as_ref().map(|d| d.join(DIR_NAME).join(&server.name));
    let mut mounts = Vec::new();
    let mut named = Vec::new();
    named.push(server.command.as_str());
    named.extend(server.args.iter().map(String::as_str));
    for raw in named {
        let path = std::path::Path::new(raw);
        if !(path.is_absolute() && path.exists()) {
            continue;
        }
        // Compared as the disk has it, so a link cannot name a folder under a harmless
        // spelling.
        let real = canonical_or_self(path);
        if let Some(why) = too_broad(&real, home.as_deref(), data.as_deref(), own.as_deref()) {
            return Err(format!(
                "{}: {raw} cannot be given to a connector -- {why}. Name the one folder it \
                 needs instead.",
                server.name
            ));
        }
        // Already in the box, and binding it again breaks the box rather than widening it.
        // `/usr/bin/python3` is the case that matters: an absolute path to an interpreter is
        // the obvious thing to type into the pane, and on a distribution that manages
        // interpreters with alternatives it is a symbolic link, which `bwrap` cannot produce
        // a destination for inside the read-only `/usr` it has just bound -- so the whole
        // connector failed to start with `bwrap: Can't create file at /usr/bin/python3`,
        // a message naming nothing an operator can act on, while bare `python3` worked.
        // Driven 2026-12-24. See `code_sandbox::already_in_system_box`.
        // Both spellings: what is written is where the mount would have to go, and what it
        // resolves to is where the contents are. Either one being inside the box's own
        // system directories means this mount has no work to do.
        if crate::code_sandbox::already_in_system_box(path)
            || crate::code_sandbox::already_in_system_box(&real)
        {
            continue;
        }
        mounts.push(crate::code_policy::Mount {
            path: path.to_path_buf(),
            write: false,
        });
    }
    Ok(mounts)
}

/// A path as the disk has it, or as written when it cannot be resolved.
fn canonical_or_self(path: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Why a path is too much to hand to somebody else's program, or `None` if it is fine.
///
/// The box a connector runs in was narrowed to the system directories because a stub could
/// read `/home/<operator>/secret.txt`; naming a path in the command line puts back exactly
/// as much as the name covers. The reference filesystem server is started with the folders
/// it may touch as its arguments, and the obvious thing to type there is the home folder --
/// which holds AETHER1's own data directory, and in it the stored GitHub token and the LAN
/// key. So the line is drawn at what a path *contains*: the root, the home folder, the
/// data directory, and anything above any of them are refused, as are the credential
/// folders of other tools. A folder inside the home that holds none of that is fine.
///
/// Docker's gateway draws the same line for the same reason: host binds "cannot target known
/// sensitive system or credential paths".
fn too_broad(
    path: &std::path::Path,
    home: Option<&std::path::Path>,
    data: Option<&std::path::Path>,
    own: Option<&std::path::Path>,
) -> Option<String> {
    if path.parent().is_none() {
        return Some("it is the whole disk".to_string());
    }
    // The handful of secrets that live in the system directories every box binds are masked
    // for everyone, so that the box is the same box whichever account started AETHER1 (see
    // `MASKED_IN_SYSTEM_DIRS`). A named path is bound after those masks and would lift one,
    // which is a way round the mask through a settings field rather than a decision anybody
    // made -- so it is refused here by name, where the operator can read why.
    if let Some(masked) = crate::code_sandbox::mask_covering(path) {
        return Some(format!(
            "{masked} is hidden from every sandbox on this machine, whoever started it"
        ));
    }
    if let Some(data) = data {
        // A script that lives in the connector's *own* folder is the one thing in the data
        // directory it may be pointed at. Not the `connectors` folder, and not a sibling's:
        // that is another connector's saved state.
        if own.is_some_and(|own| path.starts_with(own)) {
            return None;
        }
        if data.starts_with(path) {
            return Some(
                "it contains AETHER1's own data directory, where its stored keys are kept"
                    .to_string(),
            );
        }
        if path.starts_with(data) {
            return Some("it is inside AETHER1's own data directory".to_string());
        }
    }
    if let Some(home) = home {
        if home.starts_with(path) {
            return Some("it is, or contains, the home folder".to_string());
        }
        for sensitive in [".ssh", ".gnupg", ".aws", ".kube", ".config/gcloud"] {
            let credentials = home.join(sensitive);
            if path.starts_with(&credentials) {
                return Some(format!(
                    "it is inside ~/{sensitive}, which holds credentials"
                ));
            }
            // And what contains them: `~/.config` holds `gcloud`, so naming it names it.
            if credentials.starts_with(path) {
                return Some(format!(
                    "it contains ~/{sensitive}, which holds credentials"
                ));
            }
        }
    }
    None
}

/// Asks a connector what it is and what it offers, and remembers the answer.
///
/// Run when a connector is added or changed, rather than on a schedule: a list that
/// refreshed itself would start other people's programs on this machine at times the
/// operator did not ask for anything.
pub fn probe(db: &MemoryDb, name: &str) -> Result<Server, String> {
    let mut server = get(db, name).ok_or_else(|| format!("no connector called {name}"))?;
    let outcome = (|| -> Result<(Vec<client::RemoteTool>, client::ServerInfo, bool), String> {
        let mut session = launch(db, &server)?;
        // Which era the server is in is asked first, with `server/discover`, which the
        // 2026-07-28 revision names as the probe for a stdio server. A server of the older
        // era answers it with an error or says nothing at all, and the answer to *that* is a
        // fresh process and the handshake -- fresh, because a server that was handed a
        // method it does not know is not a process worth trusting to be in a good state.
        let (info, modern) = match session.discover() {
            Ok(info) => (info, true),
            Err(_) => {
                drop(session);
                session = launch(db, &server)?;
                let info = session
                    .initialize()
                    .map_err(|why| explain_start(&session, why))?;
                (info, false)
            }
        };
        session.set_modern(modern);
        let tools = session
            .list_tools()
            .map_err(|why| explain_start(&session, why))?;
        Ok((tools, info, modern))
    })();

    match outcome {
        Ok((tools, info, modern)) => {
            server.tools = carry_answered(&server.tools, tools);
            // A tool the operator pre-approved and the server has since stopped offering is
            // dropped, so an approval cannot outlive the thing it was about and attach
            // itself to a different tool that later takes the name back.
            let offered: Vec<String> = server.tools.iter().map(|t| t.name.clone()).collect();
            server.allowed.retain(|t| offered.contains(t));
            server.protocol = if modern {
                client::MODERN_VERSION.to_string()
            } else {
                info.protocol_version.clone()
            };
            server.reported_name = info.name.clone();
            server.reported_version = info.version.clone();
            server.status = status_line(&server);
        }
        Err(why) => {
            server.status = why.clone();
            let mut servers = load(db);
            if let Some(slot) = servers.iter_mut().find(|s| s.name == server.name) {
                slot.status = why.clone();
            }
            let _ = save(db, &servers);
            return Err(why);
        }
    }

    let mut servers = load(db);
    if let Some(slot) = servers.iter_mut().find(|s| s.name == server.name) {
        *slot = server.clone();
    }
    save(db, &servers)?;
    Ok(server)
}

/// Adds a recipe's connector, checks it, and keeps it only if it starts.
///
/// Called from two places that both mean "the operator said yes": the Add button on a recipe
/// in Settings, and the approval of an `add_connector` card. Neither is a decision this
/// function makes. It refuses what a recipe says cannot work, because offering a connector
/// known not to run is worse than not offering it, and it undoes itself when the program
/// will not start, so a failed add leaves nothing behind to tidy.
pub fn add_from_recipe(db: &MemoryDb, id: &str, folder: Option<&str>) -> Result<Server, String> {
    let recipe = recipes::get(id).ok_or_else(|| {
        format!(
            "there is no recipe called {id:?}; the recipes are: {}",
            recipes::RECIPES
                .iter()
                .map(|r| r.id)
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    if recipe.needs_network {
        return Err(format!("{}: {}", recipe.id, recipe.caveat));
    }
    let before = load(db);
    if before
        .iter()
        .any(|s| s.name.eq_ignore_ascii_case(recipe.id))
    {
        return Err(format!("{} is already set up", recipe.id));
    }
    recipes::has_room(&before)?;
    let mut after = before.clone();
    after.push(recipes::build(recipe, folder)?);
    // The same checks a hand-typed connector gets, including the floor on named folders.
    save(db, &after)?;
    match probe(db, recipe.id) {
        Ok(server) => Ok(server),
        Err(why) => {
            let _ = save(db, &before);
            Err(format!(
                "{} was not added: {why}. If the program is not installed: {} {}",
                recipe.id, recipe.install, "AETHER1 does not install it for you."
            ))
        }
    }
}

/// What the settings pane says about a checked connector: how many tools, who the server
/// says it is, and which revision it speaks.
fn status_line(server: &Server) -> String {
    let mut line = format!(
        "{} tool{} offered",
        server.tools.len(),
        if server.tools.len() == 1 { "" } else { "s" }
    );
    let who = format!("{} {}", server.reported_name, server.reported_version);
    if !who.trim().is_empty() {
        line.push_str(&format!(" \u{b7} {}", who.trim()));
    }
    if !server.protocol.is_empty() {
        line.push_str(&format!(" \u{b7} protocol {}", server.protocol));
    }
    line
}

/// A session left running while its question waits for the operator.
///
/// A server's `requestState` is signed or otherwise bound to the process that issued it --
/// driven against the reference `everything` server, a retry on a *fresh* process was
/// refused with "Invalid or expired requestState" -- so the answer has to go back to the same
/// process that asked. It is held, confined and idle, for a few minutes at most, and
/// stopped when the answer arrives, is declined, or the time runs out.
const PARK_FOR: std::time::Duration = std::time::Duration::from_secs(300);

static PARKED: std::sync::Mutex<Vec<(i64, std::time::Instant, client::Session)>> =
    std::sync::Mutex::new(Vec::new());

/// Holds a session for the question with this id. Anything past its time is dropped first,
/// which stops it.
pub fn park(id: i64, session: client::Session) {
    if let Ok(mut parked) = PARKED.lock() {
        parked.retain(|(_, since, _)| since.elapsed() < PARK_FOR);
        parked.push((id, std::time::Instant::now(), session));
    }
}

/// Takes the session held for this question, if it is still there.
pub fn take_parked(id: i64) -> Option<client::Session> {
    let mut parked = PARKED.lock().ok()?;
    parked.retain(|(_, since, _)| since.elapsed() < PARK_FOR);
    let at = parked.iter().position(|(held, _, _)| *held == id)?;
    Some(parked.remove(at).2)
}

/// One round of a connector call, which may end in a question for the operator, and the
/// session it ran on -- which stays running, because a question will need it again.
/// Questions are only invited from a server spoken to the modern way, because a legacy
/// server asks over a different road that this client does not carry. The capability is
/// declared only here, where an answer can be carried back.
///
/// Every call starts the server, asks it, and reaps it -- see the note in `client`. The
/// consent question is not asked here: `tools::connectors` puts the call in front of the
/// operator, and this runs once it has been approved.
pub fn begin(
    db: &MemoryDb,
    name: &str,
    tool: &str,
    arguments: &Value,
    resume: Option<&client::Resume>,
) -> Result<(client::Step, client::Session), String> {
    let server = get(db, name).ok_or_else(|| format!("no connector called {name}"))?;
    offers(&server, tool)?;
    let mut session = open(db, &server)?;
    session.set_can_ask(server.protocol == client::MODERN_VERSION);
    let step = session
        .call_tool_step(tool, arguments, resume)
        .map_err(|why| with_network_note(&why))?;
    Ok((step, session))
}

/// Checks a tool against what the connector said it offered, so neither the model nor the
/// pane can reach a tool the operator has never seen listed. A server that has gained a tool
/// since the last probe is a server to probe again, which the error says.
fn offers(server: &Server, tool: &str) -> Result<(), String> {
    if server.find_tool(tool).is_some() {
        return Ok(());
    }
    Err(format!(
        "{} does not offer a tool called {tool:?}. It offers: {}. Re-check the connector in \
         Settings if you expected something else.",
        server.name,
        if server.tools.is_empty() {
            "nothing yet".to_string()
        } else {
            server
                .tools
                .iter()
                .map(|t| t.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        }
    ))
}

/// Keeps the "it answered here" mark across a re-check.
///
/// By name, the same way the ticks are kept: asking a connector what it offers now does not
/// un-answer a tool that answered an hour ago. A tool the server has dropped keeps nothing,
/// because whatever takes the name next is a different tool.
fn carry_answered(old: &[CachedTool], fresh: Vec<client::RemoteTool>) -> Vec<CachedTool> {
    let answered: Vec<&str> = old
        .iter()
        .filter(|t| t.answered)
        .map(|t| t.name.as_str())
        .collect();
    fresh
        .into_iter()
        .map(|t| CachedTool {
            answered: answered.contains(&t.name.as_str()),
            name: t.name,
            description: t.description,
            input_schema: t.input_schema,
        })
        .collect()
}

/// Whether the operator's tick may be given to this tool.
///
/// The rule lives here, beside the field it is about, rather than in the handler that
/// happens to be the door today: a tool may run without being asked only once it has
/// actually answered on this machine. Taking the tick away is always allowed -- withdrawing
/// a grant needs no evidence.
pub fn may_allow(server: &Server, tool: &str, allowed: bool) -> Result<(), String> {
    let Some(cached) = server.tools.iter().find(|t| t.name == tool) else {
        return Err(format!(
            "{} does not offer a tool called {tool:?}; check the connector first",
            server.name
        ));
    };
    if allowed && !cached.answered {
        return Err(format!(
            "{tool:?} has not answered yet. Press Try beside it and see it work, then it can \
             be allowed to run without being asked."
        ));
    }
    Ok(())
}

/// What one run on the bench produced.
///
/// The operator pressing Try is not the model calling the tool, so this carries both
/// readings: `model_text` is exactly the string `use_connector` would have handed over, and
/// `result` is the server's whole answer, including the parts the model's reading folds
/// away -- `isError`, and a `structuredContent` that only stands in when there is no prose.
#[derive(Debug, Clone, Serialize)]
pub struct Attempt {
    /// Whether the tool answered. False for a tool that failed, for a protocol error, and
    /// for a server that stopped to ask something, because none of those is a tool working.
    pub answered: bool,
    /// What the model would have been given, word for word.
    pub model_text: String,
    /// The question, when the server stopped to ask one. The bench does not answer it.
    pub asked: Option<client::Ask>,
    /// The server's whole `tools/call` result. Null when the call never got one.
    pub result: Value,
    /// Whatever the connector wrote to its error output while this ran.
    pub stderr: String,
    pub millis: u64,
}

/// Runs one tool once, because the operator asked for it in the settings pane.
///
/// This is the bench. It is the same code path the model's call takes -- the same confined
/// box, the same client, the same reading of the result -- because a test run somewhere
/// easier would prove something about a machine this is not: a connector here has no
/// network, no home directory and a folder of its own, and a server that works outside
/// AETHER1 can fail inside it for exactly those reasons.
///
/// A tool that answers is marked as having answered, which is what the tick beside it
/// waits for. A tool that throws is not, however many times it is tried.
pub fn try_tool(
    db: &MemoryDb,
    name: &str,
    tool: &str,
    arguments: &Value,
) -> Result<Attempt, String> {
    let server = get(db, name).ok_or_else(|| format!("no connector called {name}"))?;
    offers(&server, tool)?;
    // Timed from here, not from the request: starting the server is part of what the
    // operator waited for, and a call that reads as 0 ms reads as a call that never ran.
    let started = std::time::Instant::now();
    let mut session = open(db, &server)?;
    session.set_can_ask(server.protocol == client::MODERN_VERSION);
    let outcome = session.call_tool_result(tool, arguments);
    let millis = started.elapsed().as_millis() as u64;
    let stderr = session.stderr_tail();
    let attempt = match outcome {
        Ok(result) => {
            let read = client::Session::step_of(&result);
            match read {
                Ok(client::Step::Done(text)) => Attempt {
                    answered: true,
                    model_text: text,
                    asked: None,
                    result,
                    stderr,
                    millis,
                },
                Ok(client::Step::Asks(ask)) => Attempt {
                    answered: false,
                    model_text: format!(
                        "The connector stopped to ask something rather than finishing: {}. \
                         The bench does not answer questions -- that happens on a card when \
                         the AI makes the call.",
                        ask.message
                    ),
                    asked: Some(ask),
                    result,
                    stderr,
                    millis,
                },
                Err(text) => Attempt {
                    answered: false,
                    model_text: with_network_note(&text),
                    asked: None,
                    result,
                    stderr,
                    millis,
                },
            }
        }
        Err(why) => Attempt {
            answered: false,
            model_text: with_network_note(&why),
            asked: None,
            result: Value::Null,
            stderr,
            millis,
        },
    };
    if attempt.answered {
        mark_answered(db, name, tool)?;
    }
    Ok(attempt)
}

/// Writes down that a tool has answered. Nothing else sets this.
fn mark_answered(db: &MemoryDb, name: &str, tool: &str) -> Result<(), String> {
    let mut servers = load(db);
    let Some(server) = servers.iter_mut().find(|s| s.name == name) else {
        return Ok(());
    };
    let Some(cached) = server.tools.iter_mut().find(|t| t.name == tool) else {
        return Ok(());
    };
    if cached.answered {
        return Ok(());
    }
    cached.answered = true;
    save(db, &servers)
}

/// Gives the operator's answer back to the connector that asked: to the same process when
/// it is still held, otherwise to a fresh one, which a server whose state is portable
/// accepts and one whose state is bound to its process refuses in its own words.
pub fn answer_question(
    db: &MemoryDb,
    id: i64,
    name: &str,
    tool: &str,
    arguments: &Value,
    resume: &client::Resume,
) -> Result<(client::Step, client::Session), String> {
    let Some(mut session) = take_parked(id) else {
        return begin(db, name, tool, arguments, Some(resume));
    };
    let step = session
        .call_tool_step(tool, arguments, Some(resume))
        .map_err(|why| with_network_note(&why))?;
    Ok((step, session))
}

/// The card that puts a connector's question to the operator, carrying what is needed to
/// run the call again with the answer. The `continuation` is the application's: the question
/// tool refuses one that comes from the model.
pub fn question_card(name: &str, tool: &str, arguments: &Value, ask: &client::Ask) -> Value {
    let question: String = format!("{name} asks: {}", ask.message)
        .chars()
        .take(300)
        .collect();
    let mut card = json!({
        "question": question,
        "continuation": { "connector": name, "tool": tool, "arguments": arguments, "ask": ask }
    });
    if !ask.options.is_empty() {
        card["options"] = json!(ask.options);
    }
    card
}

/// Stops the session held for a question nobody will answer.
pub fn drop_parked(id: i64) {
    drop(take_parked(id));
}

/// Says why a connector cannot reach the outside, when that is what its failure is about.
///
/// A connector's box has no network -- on purpose, see the note at the top of this module --
/// and a server that tries one reports it in its own words, "a connection issue" or
/// `getaddrinfo ENOTFOUND`. Relayed as they are, those read as the other site being down or
/// this computer being offline, and nobody looks for the cause that is actually in force.
/// The words are matched loosely and the note says "likely", because this is a reading of
/// the server's message and not something the sandbox reported.
fn with_network_note(why: &str) -> String {
    let lower = why.to_ascii_lowercase();
    let looks_like_the_network = [
        "connection",
        "network",
        "getaddrinfo",
        "enotfound",
        "eai_again",
        "econnrefused",
        "name resolution",
        "could not resolve",
        "unreachable",
        "fetch failed",
        "dns",
    ]
    .iter()
    .any(|word| lower.contains(word));
    if looks_like_the_network {
        format!(
            "{why}\n(AETHER1 starts every connector with no network access, so this is likely \
             why. A connector that has to reach a service cannot do it yet.)"
        )
    } else {
        why.to_string()
    }
}

/// One connector tool that matched a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub server: String,
    pub tool: CachedTool,
    pub score: usize,
}

/// Looks for connector tools that sound like `query`.
///
/// Word overlap against the tool's name and description, which is the same shape
/// `tools::skills` uses: the catalogue is a handful of short descriptions, and a model that
/// asked "send a message to my team" against a list of ten tools does not need embeddings
/// to be pointed at the right one.
pub fn search(db: &MemoryDb, query: &str) -> Vec<Match> {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2)
        .map(str::to_ascii_lowercase)
        .collect();
    let mut matches = Vec::new();
    for server in load(db) {
        for tool in &server.tools {
            let haystack =
                format!("{} {} {}", server.name, tool.name, tool.description).to_ascii_lowercase();
            let score = words.iter().filter(|w| haystack.contains(*w)).count();
            if score > 0 || words.is_empty() {
                matches.push(Match {
                    server: server.name.clone(),
                    tool: tool.clone(),
                    score,
                });
            }
        }
    }
    matches.sort_by(|a, b| b.score.cmp(&a.score).then(a.tool.name.cmp(&b.tool.name)));
    matches
}

/// Every configured connector's tool, whatever the query.
pub fn all_tools(db: &MemoryDb) -> Vec<Match> {
    search(db, "")
}

#[cfg(test)]
mod tests {
    /// A call that has nobody to ask: a question reads as a failure.
    fn call(db: &MemoryDb, name: &str, tool: &str, arguments: &Value) -> Result<String, String> {
        match begin(db, name, tool, arguments, None)?.0 {
            client::Step::Done(text) => Ok(text),
            client::Step::Asks(ask) => Err(format!("the connector asked: {}", ask.message)),
        }
    }

    use super::*;
    use crate::llm::MemoryDb;

    fn db() -> MemoryDb {
        let path = std::env::temp_dir().join(format!(
            "aether1_connectors_{}_{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(path).expect("a temporary database opens")
    }

    fn server(name: &str) -> Server {
        Server {
            name: name.to_string(),
            command: "true".to_string(),
            ..Server::default()
        }
    }

    #[test]
    fn a_name_that_is_a_path_is_refused_where_it_is_accepted() {
        assert!(valid_name("weather").is_ok());
        assert!(valid_name("my-weather_2").is_ok());
        assert!(valid_name("../escape").is_err());
        assert!(valid_name("a/b").is_err());
        assert!(valid_name("").is_err());
    }

    #[test]
    fn two_connectors_cannot_share_a_name() {
        let db = db();
        let err = save(&db, &[server("weather"), server("WEATHER")])
            .expect_err("the duplicate is refused");
        assert!(err.contains("both called"), "{err}");
    }

    #[test]
    fn a_connector_with_no_command_is_refused() {
        let db = db();
        let mut s = server("weather");
        s.command = "  ".to_string();
        let err = save(&db, &[s]).expect_err("it is refused");
        assert!(err.contains("no command"), "{err}");
    }

    #[test]
    fn saved_connectors_come_back() {
        let db = db();
        save(&db, &[server("weather")]).expect("it saves");
        assert_eq!(get(&db, "weather").map(|s| s.command), Some("true".into()));
        // Looked up the way an operator would type it, not the way it was stored.
        assert!(get(&db, "Weather").is_some());
        assert!(get(&db, "nothing").is_none());
    }

    #[test]
    fn search_ranks_by_how_much_of_the_question_a_tool_answers() {
        let db = db();
        let mut s = server("desk");
        s.tools = vec![
            CachedTool {
                name: "create_ticket".into(),
                description: "open a support ticket".into(),
                input_schema: json!({}),
                answered: false,
            },
            CachedTool {
                name: "list_boards".into(),
                description: "the boards you can see".into(),
                input_schema: json!({}),
                answered: false,
            },
        ];
        save(&db, &[s]).expect("it saves");
        let found = search(&db, "open a support ticket");
        assert_eq!(found[0].tool.name, "create_ticket");
        assert!(found[0].score >= 2, "{:?}", found[0]);
    }

    fn offered(name: &str) -> client::RemoteTool {
        client::RemoteTool {
            name: name.to_string(),
            description: String::new(),
            input_schema: json!({}),
        }
    }

    /// The tick is the strongest grant in the pane, and `Check` is not evidence for it:
    /// a server whose every call throws lists its tools perfectly.
    #[test]
    fn a_tool_cannot_run_unasked_until_it_has_answered_once() {
        let mut s = server("desk");
        s.tools = vec![CachedTool {
            name: "create_ticket".into(),
            description: "open a support ticket".into(),
            input_schema: json!({}),
            answered: false,
        }];
        let err = may_allow(&s, "create_ticket", true).expect_err("it is refused");
        assert!(err.contains("has not answered yet"), "{err}");
        // Taking a grant away never needs evidence.
        assert!(may_allow(&s, "create_ticket", false).is_ok());
        // A tool nobody offers cannot be allowed either way.
        assert!(may_allow(&s, "delete_everything", true).is_err());

        s.tools[0].answered = true;
        assert!(may_allow(&s, "create_ticket", true).is_ok());
    }

    /// Re-checking a connector asks it what it offers now. That must not un-answer a tool
    /// that answered, and must not carry an answer onto a name the server has reused.
    #[test]
    fn checking_again_keeps_what_answered_and_drops_what_is_gone() {
        let old = vec![
            CachedTool {
                name: "create_ticket".into(),
                description: "old words".into(),
                input_schema: json!({}),
                answered: true,
            },
            CachedTool {
                name: "list_boards".into(),
                description: String::new(),
                input_schema: json!({}),
                answered: false,
            },
            CachedTool {
                name: "retired".into(),
                description: String::new(),
                input_schema: json!({}),
                answered: true,
            },
        ];
        let fresh = carry_answered(
            &old,
            vec![
                offered("create_ticket"),
                offered("list_boards"),
                offered("brand_new"),
            ],
        );
        let answered = |name: &str| {
            fresh
                .iter()
                .find(|t| t.name == name)
                .map(|t| t.answered)
                .expect("it is offered")
        };
        assert!(answered("create_ticket"), "an answer survives a re-check");
        assert!(!answered("list_boards"));
        assert!(
            !answered("brand_new"),
            "a tool nobody has tried has not answered"
        );
        assert!(
            !fresh.iter().any(|t| t.name == "retired"),
            "a tool the server dropped is gone, and so is its mark"
        );
    }

    #[test]
    fn nothing_is_pre_approved_until_the_operator_says_so() {
        let mut s = server("desk");
        assert!(!s.pre_approved("create_ticket"));
        s.allowed.push("create_ticket".into());
        assert!(s.pre_approved("create_ticket"));
        assert!(!s.pre_approved("delete_everything"));
    }

    #[test]
    fn calling_a_tool_the_connector_never_offered_is_refused_before_anything_starts() {
        let db = db();
        save(&db, &[server("desk")]).expect("it saves");
        let err = call(&db, "desk", "create_ticket", &json!({}))
            .expect_err("an unlisted tool is refused");
        assert!(err.contains("does not offer"), "{err}");
    }

    /// The bench reaches tools the same way the model does, so it is held to the same
    /// check: nothing runs that the operator has not seen the connector list.
    #[test]
    fn the_bench_cannot_reach_a_tool_the_connector_never_offered() {
        let db = db();
        save(&db, &[server("desk")]).expect("it saves");
        let err = try_tool(&db, "desk", "create_ticket", &json!({}))
            .expect_err("an unlisted tool is refused");
        assert!(err.contains("does not offer"), "{err}");
    }

    #[test]
    fn more_connectors_than_the_limit_are_refused() {
        let db = db();
        let many: Vec<Server> = (0..MAX_SERVERS + 1)
            .map(|i| server(&format!("c{i}")))
            .collect();
        assert!(save(&db, &many).is_err());
    }

    #[test]
    fn the_whole_disk_and_the_home_folder_are_too_much_to_hand_over() {
        use std::path::Path;
        let home = Path::new("/home/me");
        let data = Path::new("/home/me/.local/share/aether1");
        assert!(too_broad(Path::new("/"), Some(home), Some(data), None).is_some());
        assert!(too_broad(Path::new("/home/me"), Some(home), Some(data), None).is_some());
        // Above the home folder is above everything in it.
        assert!(too_broad(Path::new("/home"), Some(home), Some(data), None).is_some());
    }

    #[test]
    fn the_data_directory_and_everything_in_it_is_refused() {
        use std::path::Path;
        let home = Path::new("/home/me");
        let data = Path::new("/home/me/.local/share/aether1");
        for refused in [
            "/home/me/.local",
            "/home/me/.local/share",
            "/home/me/.local/share/aether1",
            "/home/me/.local/share/aether1/github_token",
        ] {
            assert!(
                too_broad(Path::new(refused), Some(home), Some(data), None).is_some(),
                "{refused} should be refused"
            );
        }
    }

    #[test]
    fn credential_folders_of_other_tools_are_refused() {
        use std::path::Path;
        let home = Path::new("/home/me");
        for refused in [
            "/home/me/.ssh",
            "/home/me/.aws/credentials",
            "/home/me/.gnupg",
        ] {
            assert!(
                too_broad(Path::new(refused), Some(home), None, None).is_some(),
                "{refused}"
            );
        }
    }

    #[test]
    fn an_ordinary_folder_and_a_connectors_own_folder_are_fine() {
        use std::path::Path;
        let home = Path::new("/home/me");
        let data = Path::new("/home/me/.local/share/aether1");
        let own = Path::new("/home/me/.local/share/aether1/connectors/weather");
        for fine in [
            "/home/me/projects/site",
            "/tmp/scratch",
            "/usr/bin/python3",
            "/home/me/.local/share/aether1/connectors/weather/server.py",
        ] {
            assert_eq!(
                too_broad(Path::new(fine), Some(home), Some(data), Some(own)),
                None,
                "{fine}"
            );
        }
    }

    #[test]
    fn a_connector_naming_the_whole_disk_is_refused_where_it_is_saved() {
        let db = db();
        let mut s = server("files");
        s.command = "mcp-server-filesystem".to_string();
        s.args = vec!["/".to_string()];
        let why = save(&db, &[s]).expect_err("the root is not a folder to hand over");
        assert!(why.contains("whole disk"), "{why}");
    }

    /// An absolute path to an interpreter is the obvious thing to type into the pane, and
    /// the box already has `/usr` in it -- so it must ask for no mount of its own. It used
    /// to ask for one, and `bwrap` failed the whole box with
    /// `Can't create file at /usr/bin/python3: No such file or directory`, because on a
    /// distribution that manages interpreters with alternatives that path is a symbolic
    /// link. Driven 2026-12-24: bare `python3` started and `/usr/bin/python3` did not.
    #[cfg(unix)]
    #[test]
    fn a_command_inside_the_system_directories_is_not_bound_again() {
        let mut s = server("py");
        s.command = "/usr/bin/python3".to_string();
        s.args = vec!["/usr/share".to_string(), "--port".to_string()];
        let mounts = operator_named_paths(&s).expect("the system directories are no error");
        assert!(
            mounts.is_empty(),
            "nothing under the system directories needs a mount: {mounts:?}"
        );
    }

    /// The paths that are masked in every box are not re-openable by naming one in a
    /// connector's command line, which is bound after the masks are laid down.
    #[test]
    fn a_masked_system_path_cannot_be_named_back_into_the_box() {
        use std::path::Path;
        let home = Path::new("/home/me");
        for refused in ["/etc/shadow", "/etc/ssh", "/etc/ssh/ssh_host_rsa_key"] {
            let why = too_broad(Path::new(refused), Some(home), None, None)
                .unwrap_or_else(|| panic!("{refused} should be refused"));
            assert!(why.contains("hidden from every sandbox"), "{why}");
        }
        // The rest of /etc is in every box already and is not refused, only unmounted.
        assert_eq!(
            too_broad(Path::new("/etc/ssl/certs"), Some(home), None, None),
            None
        );
    }

    #[test]
    fn a_failure_to_reach_the_network_says_the_box_has_none() {
        let said = with_network_note(
            "Failed to fetch robots.txt https://example.com/robots.txt due to a connection issue",
        );
        assert!(said.contains("no network access"), "{said}");
        // Anything else is left as the server said it.
        assert_eq!(with_network_note("no such file"), "no such file");
    }

    #[test]
    fn the_status_line_says_who_the_server_is_and_which_revision() {
        let mut s = server("time");
        s.tools = vec![CachedTool::default(), CachedTool::default()];
        s.reported_name = "mcp-time".to_string();
        s.reported_version = "1.0.0".to_string();
        s.protocol = "2025-06-18".to_string();
        assert_eq!(
            status_line(&s),
            "2 tools offered \u{b7} mcp-time 1.0.0 \u{b7} protocol 2025-06-18"
        );
        assert_eq!(status_line(&server("bare")), "0 tools offered");
    }

    /// Another connector's saved state, and the folder that holds all of them, are not this
    /// connector's to read.
    #[test]
    fn a_connector_may_only_be_pointed_at_its_own_folder() {
        use std::path::Path;
        let home = Path::new("/home/me");
        let data = Path::new("/home/me/.local/share/aether1");
        let own = Path::new("/home/me/.local/share/aether1/connectors/weather");
        for refused in [
            "/home/me/.local/share/aether1/connectors",
            "/home/me/.local/share/aether1/connectors/mail",
            "/home/me/.local/share/aether1/connectors/mail/token",
        ] {
            assert!(
                too_broad(Path::new(refused), Some(home), Some(data), Some(own)).is_some(),
                "{refused} should be refused"
            );
        }
    }

    /// `~/.config` contains `~/.config/gcloud`, so naming it hands the credentials over.
    #[test]
    fn a_folder_that_contains_a_credential_folder_is_refused_too() {
        use std::path::Path;
        let home = Path::new("/home/me");
        assert!(too_broad(Path::new("/home/me/.config"), Some(home), None, None).is_some());
        // But a sibling that holds none is fine.
        assert_eq!(
            too_broad(Path::new("/home/me/.config/htop"), Some(home), None, None),
            None
        );
    }

    /// With `HOME` behind a link the resolved path never matches the spelling the protected
    /// root was given in, so the roots are resolved the way the named path is.
    #[cfg(unix)]
    #[test]
    fn a_protected_root_behind_a_link_is_compared_as_the_disk_has_it() {
        let base = std::env::temp_dir().join(format!("aether1_link_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real_home");
        std::fs::create_dir_all(&real).unwrap();
        let link = base.join("link_home");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let home = canonical_or_self(&link);
        let named = canonical_or_self(&real);
        assert_eq!(home, named, "a link and its target are the same folder");
        assert!(too_broad(&named, Some(&home), None, None).is_some());
        let _ = std::fs::remove_dir_all(&base);
    }
}

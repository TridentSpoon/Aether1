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
}

/// One tool, as a server described it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub input_schema: Value,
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
    access.extra = operator_named_paths(server);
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
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    // The server's own logging, which is not protocol and is not read. Kept off the
    // protocol pipe rather than inherited, so a chatty server cannot write into AETHER1's
    // own output either.
    .stderr(Stdio::null())
    .spawn()
    .map_err(|e| format!("{} could not be started: {e}", server.command))?;

    // Take stdin back out of the child only once: `Session` writes through it.
    if child.stdin.is_none() {
        return Err("the connector was started without a writable input".to_string());
    }
    let mut session = client::Session::new(child)?;
    session.initialize()?;
    Ok(session)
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
fn operator_named_paths(server: &Server) -> Vec<crate::code_policy::Mount> {
    let mut mounts = Vec::new();
    let mut add = |raw: &str| {
        let path = std::path::Path::new(raw);
        if path.is_absolute() && path.exists() {
            mounts.push(crate::code_policy::Mount {
                path: path.to_path_buf(),
                write: false,
            });
        }
    };
    add(&server.command);
    for arg in &server.args {
        add(arg);
    }
    mounts
}

/// Asks a connector what it is and what it offers, and remembers the answer.
///
/// Run when a connector is added or changed, rather than on a schedule: a list that
/// refreshed itself would start other people's programs on this machine at times the
/// operator did not ask for anything.
pub fn probe(db: &MemoryDb, name: &str) -> Result<Server, String> {
    let mut server = get(db, name).ok_or_else(|| format!("no connector called {name}"))?;
    let outcome = (|| -> Result<(Vec<client::RemoteTool>, client::ServerInfo), String> {
        let mut session = open(db, &server)?;
        let info = client::ServerInfo::default();
        let tools = session.list_tools()?;
        Ok((tools, info))
    })();

    match outcome {
        Ok((tools, _)) => {
            server.tools = tools
                .into_iter()
                .map(|t| CachedTool {
                    name: t.name,
                    description: t.description,
                    input_schema: t.input_schema,
                })
                .collect();
            // A tool the operator pre-approved and the server has since stopped offering is
            // dropped, so an approval cannot outlive the thing it was about and attach
            // itself to a different tool that later takes the name back.
            let offered: Vec<String> = server.tools.iter().map(|t| t.name.clone()).collect();
            server.allowed.retain(|t| offered.contains(t));
            server.status = format!(
                "{} tool{} offered",
                server.tools.len(),
                if server.tools.len() == 1 { "" } else { "s" }
            );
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

/// Runs one tool of one connector.
///
/// Every call starts the server, asks it, and reaps it -- see the note in `client`. The
/// consent question is not asked here: `tools::connectors` puts the call in front of the
/// operator, and this runs once it has been approved.
pub fn call(db: &MemoryDb, name: &str, tool: &str, arguments: &Value) -> Result<String, String> {
    let server = get(db, name).ok_or_else(|| format!("no connector called {name}"))?;
    // Checked against what the connector said it offered, so a model cannot reach a tool
    // the operator has never seen listed in the settings pane. A server that has gained a
    // tool since the last probe is a server to probe again, which the error says.
    if server.find_tool(tool).is_none() {
        return Err(format!(
            "{name} does not offer a tool called {tool:?}. It offers: {}. Re-check the \
             connector in Settings if you expected something else.",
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
        ));
    }
    let mut session = open(db, &server)?;
    session.call_tool(tool, arguments)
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
            },
            CachedTool {
                name: "list_boards".into(),
                description: "the boards you can see".into(),
                input_schema: json!({}),
            },
        ];
        save(&db, &[s]).expect("it saves");
        let found = search(&db, "open a support ticket");
        assert_eq!(found[0].tool.name, "create_ticket");
        assert!(found[0].score >= 2, "{:?}", found[0]);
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

    #[test]
    fn more_connectors_than_the_limit_are_refused() {
        let db = db();
        let many: Vec<Server> = (0..MAX_SERVERS + 1)
            .map(|i| server(&format!("c{i}")))
            .collect();
        assert!(save(&db, &many).is_err());
    }
}

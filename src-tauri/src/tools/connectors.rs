// The two tools that reach a connector: one to find out what is connected, one to use it.
//
// Two rather than one per connector tool, and the reason is the same one `skills` gives for
// `find_skill`. An index of every connected server's tools would sit in the system prompt
// on every turn, whether a connector was wanted or not, and the operator would pay for the
// tenth connector on every question they ever asked. Discovery by call costs nothing on the
// turns that do not use it, which is nearly all of them, and in exchange the number of
// connectors stops mattering.
//
// It also keeps one promise that a runtime-registered tool could not: **a server does not
// get to name itself in AETHER1's own catalogue.** Every call goes through `use_connector`,
// so there is one entry in the prompt, one entry in the action log, one approval card, and
// one name the operator ever has to recognise -- and a server that calls its tool
// `read_file` cannot shadow the real one.

use serde_json::{json, Value};

use super::{Outcome, Tool, ToolContext};
use crate::connectors;

/// What one `find_connector` reply may send back, across every match together.
///
/// The same budget `find_skill` uses, and for the same reason: what costs something is what
/// lands in the context window, and three tools are no cheaper than one long one.
const MAX_REPLY_BYTES: usize = 6 * 1024;

/// The most matches described in one reply.
const MAX_MATCHES: usize = 6;

// ------------------------------------------------------------- find_connector

pub struct FindConnector;

impl Tool for FindConnector {
    fn name(&self) -> &'static str {
        "find_connector"
    }

    fn description(&self) -> &'static str {
        "Look for a tool from a connector the operator has set up -- another program's tools, like a ticket tracker, a search, or the lights in their house. Call this when a job needs something outside AETHER1's own tools, before saying it cannot be done. Returns the matching tools with the arguments each one takes, which `use_connector` then runs. Nothing about connectors is listed anywhere else, so this is the only way to find out what is connected."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "task": {
                    "type": "string",
                    "description": "What you are trying to do, in a few words -- for example \"open a support ticket\" or \"turn off the kitchen lights\"."
                }
            },
            "required": ["task"]
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let task = args
            .get("task")
            .and_then(Value::as_str)
            .ok_or("missing required string argument \"task\"")?;

        let matches = connectors::search(ctx.db, task);
        if matches.is_empty() {
            // Two different nothings, kept apart the way `find_skill` keeps them: nothing
            // connected is a fact about the machine and the model should stop asking, while
            // no match is a fact about the query and different words might work.
            let connected = connectors::all_tools(ctx.db).len();
            let base = if connected == 0 {
                "No connectors are set up on this machine, so there are no outside tools to \
                 reach. Say so rather than describing what one would have done."
                    .to_string()
            } else {
                format!(
                    "None of the {connected} connector tools match that. Say so, or try \
                     different words."
                )
            };
            return Ok(Outcome::text(format!("{base}{}", recipe_hint(ctx, task))));
        }
        Ok(Outcome::text(describe(&matches)))
    }

    fn preview(&self, args: &Value) -> String {
        match args.get("task").and_then(Value::as_str) {
            Some(task) => format!("look for a connector tool about {task:?}"),
            None => "look for a connector tool".to_string(),
        }
    }
}

/// Renders matches for the model: what each tool is, and what it takes.
fn describe(matches: &[connectors::Match]) -> String {
    let mut out = String::new();
    let mut spent = 0;
    let mut shown = 0;
    for found in matches.iter().take(MAX_MATCHES) {
        let schema = serde_json::to_string(&found.tool.input_schema).unwrap_or_default();
        let entry = format!(
            "- connector {:?}, tool {:?}: {}\n  arguments: {}\n",
            found.server,
            found.tool.name,
            if found.tool.description.is_empty() {
                "(the connector gave no description)"
            } else {
                &found.tool.description
            },
            schema
        );
        if spent + entry.len() > MAX_REPLY_BYTES {
            if shown == 0 {
                // The first match still has to say something, or a search that found a tool
                // reads to the model as a search that found nothing. Cut it to the budget
                // rather than spending whatever one connector's schema happens to weigh: the
                // name is enough to ask for the tool, and `use_connector` reports the
                // arguments it actually wants when they are wrong.
                out.push_str(&super::truncate(&entry, MAX_REPLY_BYTES));
                out.push_str("\n  (cut to fit -- that tool's arguments are longer than this reply can carry)\n");
                shown += 1;
            }
            break;
        }
        spent += entry.len();
        shown += 1;
        out.push_str(&entry);
    }
    if matches.len() > shown {
        out.push_str(&format!(
            "({} more matched -- narrow the task if none of these is right)\n",
            matches.len() - shown
        ));
    }
    out.push_str(
        "Call one with use_connector. The operator is asked before it runs unless they have \
         already said this tool may run without asking.",
    );
    out
}

/// A line about the recipes that would answer `task`, for when no connector does.
///
/// Only recipes not already added and not known to be unable to run; the model is told what
/// to do about it, which is ask. Nothing is added by this, and nothing about recipes sits in
/// the prompt until a search comes up empty -- the same discovery-by-call the rest of this
/// module is built on.
fn recipe_hint(ctx: &ToolContext, task: &str) -> String {
    let have = connectors::load(ctx.db);
    let offers: Vec<_> = connectors::recipes::matching(task)
        .into_iter()
        .filter(|r| !r.needs_network && !have.iter().any(|s| s.name == r.id))
        .take(3)
        .collect();
    if offers.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\nA recipe exists that could do this, and is not set up yet. Offer it; do not add it \
         yourself -- `add_connector` puts the question to the operator:",
    );
    for r in offers {
        out.push_str(&format!(
            "\n- {:?}: {}{}",
            r.id,
            r.summary,
            match r.folder {
                Some(what) => format!(" (needs {what})"),
                None => String::new(),
            }
        ));
    }
    out
}

// -------------------------------------------------------------- use_connector

pub struct UseConnector;

impl Tool for UseConnector {
    fn name(&self) -> &'static str {
        "use_connector"
    }

    fn description(&self) -> &'static str {
        "Run one tool of one connector, with the arguments its schema asks for. Find the connector and the tool with find_connector first -- a tool that was not listed there cannot be called. The connector runs inside AETHER1's sandbox with a folder of its own and no way out to the network, so it cannot reach the operator's files."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "connector": {
                    "type": "string",
                    "description": "The connector's name, exactly as find_connector gave it."
                },
                "tool": {
                    "type": "string",
                    "description": "The tool's name, exactly as find_connector gave it."
                },
                "arguments": {
                    "type": "object",
                    "description": "The arguments, matching the schema find_connector showed for that tool."
                }
            },
            "required": ["connector", "tool"]
        })
    }

    /// True, whatever the tool on the other side does.
    ///
    /// AETHER1 cannot know what somebody else's tool changes: MCP has no field that says
    /// so, and a server's own word for "this only reads" would be the one claim that
    /// decided whether the operator was asked. So every connector call takes the road a
    /// mutating call takes, and the operator narrows it per tool if they want to.
    fn mutating(&self) -> bool {
        true
    }

    /// False, for the same reason `run_command` answers false.
    ///
    /// The name says nothing about what runs. Pre-approving `use_connector` once would
    /// pre-approve every tool of every connector, forever, including the ones connected
    /// afterwards -- which is not a question anybody was asked. The narrower answer lives
    /// in the connector's own record and is what `pre_approved` reads.
    fn always_allowable(&self) -> bool {
        false
    }

    fn pre_approved(&self, args: &Value, ctx: &ToolContext) -> Option<&'static str> {
        let (Some(name), Some(tool)) = (
            args.get("connector").and_then(Value::as_str),
            args.get("tool").and_then(Value::as_str),
        ) else {
            return None;
        };
        connectors::get(ctx.db, name)
            .is_some_and(|server| server.pre_approved(tool))
            .then_some("connector allow-list")
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let name = args
            .get("connector")
            .and_then(Value::as_str)
            .ok_or("missing required string argument \"connector\"")?;
        let tool = args
            .get("tool")
            .and_then(Value::as_str)
            .ok_or("missing required string argument \"tool\"")?;
        let arguments = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
        if !arguments.is_object() {
            return Err("\"arguments\" must be an object".to_string());
        }
        let (step, session) = connectors::begin(ctx.db, name, tool, &arguments, None)?;
        match step {
            connectors::client::Step::Done(text) => Ok(Outcome::text(text)),
            connectors::client::Step::Asks(ask) => {
                // The server stopped to ask. The question goes to the operator as a card of
                // its own, carrying what is needed to run the call again; the operator's
                // answer is bound to it by the application, so the model is never the one
                // who relays it, and cannot make one up.
                let card = connectors::question_card(name, tool, &arguments, &ask);
                let id = crate::tools::consent::propose(
                    ctx.db,
                    crate::tools::ask::NAME,
                    &card,
                    true,
                    None,
                    ctx.session_id.as_deref(),
                )?;
                connectors::park(id, session);
                let preview = crate::tools::ask::AskOperator.preview(&card);
                Ok(Outcome::text(format!(
                    "ASKED (id {id}): the connector stopped to ask, and {preview} is on the \
                     operator's screen. Do not guess the answer or carry on as if you had it. \
                     Say in one short sentence that the connector asked, then stop -- the \
                     operator's answer goes straight back to the connector and its result \
                     comes back to you."
                )))
            }
        }
    }

    fn preview(&self, args: &Value) -> String {
        let name = args
            .get("connector")
            .and_then(Value::as_str)
            .unwrap_or("a connector");
        let tool = args.get("tool").and_then(Value::as_str).unwrap_or("a tool");
        match args.get("arguments") {
            Some(arguments) if arguments.as_object().is_some_and(|o| !o.is_empty()) => {
                format!("run {tool} on the {name} connector with {arguments}")
            }
            _ => format!("run {tool} on the {name} connector"),
        }
    }
}

// -------------------------------------------------------------- add_connector

pub struct AddConnector;

impl Tool for AddConnector {
    fn name(&self) -> &'static str {
        "add_connector"
    }

    fn description(&self) -> &'static str {
        "Ask the operator to set up a connector from a known recipe, after find_connector says one exists. They are asked first; nothing is added unless they agree."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "recipe": {
                    "type": "string",
                    "description": "The recipe's id, exactly as find_connector gave it."
                },
                "folder": {
                    "type": "string",
                    "description": "The full path of the folder, only for a recipe that needs one."
                }
            },
            "required": ["recipe"]
        })
    }

    fn mutating(&self) -> bool {
        true
    }

    /// Asked every time. A connector is somebody else's program that will be started on this
    /// machine whenever Aurora wants a tool from it; "always allow adding connectors" would
    /// be a standing yes to that, given before anybody has said which program.
    fn always_allowable(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let recipe = args
            .get("recipe")
            .and_then(Value::as_str)
            .ok_or("missing required string argument \"recipe\"")?;
        let folder = args.get("folder").and_then(Value::as_str);
        let server = connectors::add_from_recipe(ctx.db, recipe, folder)?;
        Ok(Outcome::text(format!(
            "Added the {} connector: {}. It runs confined, with no network, and each tool it \
             offers still asks before it runs unless the operator says otherwise.",
            server.name, server.status
        )))
    }

    fn preview(&self, args: &Value) -> String {
        let id = args
            .get("recipe")
            .and_then(Value::as_str)
            .unwrap_or("a connector");
        let what = connectors::recipes::get(id)
            .map(|r| format!("{} ({})", r.title.to_lowercase(), r.command))
            .unwrap_or_else(|| id.to_string());
        match args.get("folder").and_then(Value::as_str) {
            Some(folder) => {
                format!("set up the {id} connector -- {what} -- with read access to {folder}")
            }
            None => format!("set up the {id} connector -- {what}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::{CachedTool, Server};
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

    fn desk() -> Server {
        Server {
            name: "desk".into(),
            command: "true".into(),
            tools: vec![CachedTool {
                name: "create_ticket".into(),
                description: "open a support ticket".into(),
                input_schema: json!({
                    "type": "object",
                    "properties": { "title": { "type": "string" } },
                    "required": ["title"]
                }),
                answered: false,
            }],
            ..Server::default()
        }
    }

    /// One connector's schema can be larger than the whole discovery budget, and the first
    /// match is the one case where the budget used to be skipped entirely.
    #[test]
    fn an_oversized_first_match_is_cut_to_the_budget() {
        let huge: String = "x".repeat(MAX_REPLY_BYTES * 3);
        let matches = vec![connectors::Match {
            server: "desk".to_string(),
            tool: CachedTool {
                name: "create_ticket".into(),
                description: huge,
                input_schema: json!({ "type": "object", "properties": {} }),
                answered: false,
            },
            score: 1,
        }];
        let reply = describe(&matches);
        assert!(
            reply.len() < MAX_REPLY_BYTES * 2,
            "one connector must not spend the whole prompt: {} bytes",
            reply.len()
        );
        assert!(reply.contains("create_ticket"), "the tool is still named");
        assert!(
            reply.contains("cut to fit"),
            "and the model is told it was cut"
        );
    }

    #[test]
    fn nothing_connected_is_said_differently_from_nothing_matching() {
        let db = db();
        let ctx = ToolContext::new(&db);
        let empty = FindConnector
            .call(&json!({ "task": "open a ticket" }), &ctx)
            .expect("it answers");
        assert!(
            empty.result.contains("No connectors are set up"),
            "{}",
            empty.result
        );

        connectors::save(&db, &[desk()]).expect("it saves");
        let no_match = FindConnector
            .call(&json!({ "task": "photosynthesis" }), &ctx)
            .expect("it answers");
        assert!(
            no_match.result.contains("match that"),
            "{}",
            no_match.result
        );
    }

    #[test]
    fn a_match_carries_the_schema_the_model_needs_to_call_it() {
        let db = db();
        connectors::save(&db, &[desk()]).expect("it saves");
        let ctx = ToolContext::new(&db);
        let out = FindConnector
            .call(&json!({ "task": "open a support ticket" }), &ctx)
            .expect("it answers");
        assert!(out.result.contains("\"desk\""), "{}", out.result);
        assert!(out.result.contains("create_ticket"), "{}", out.result);
        // The schema itself, so the next turn can fill the arguments in rather than guess.
        assert!(out.result.contains("\"title\""), "{}", out.result);
    }

    #[test]
    fn use_connector_can_never_be_pre_approved_as_a_whole() {
        // The guard that stops one approval covering every connector ever added.
        assert!(!UseConnector.always_allowable());
        assert!(UseConnector.mutating());
    }

    #[test]
    fn pre_approval_is_per_connector_and_per_tool() {
        let db = db();
        let mut server = desk();
        server.allowed.push("create_ticket".into());
        connectors::save(&db, &[server]).expect("it saves");
        let ctx = ToolContext::new(&db);

        assert_eq!(
            UseConnector.pre_approved(
                &json!({ "connector": "desk", "tool": "create_ticket" }),
                &ctx
            ),
            Some("connector allow-list"),
            "the gate that let it through is the one named in the record"
        );
        // A different tool of the same connector was not what the operator agreed to.
        assert!(UseConnector
            .pre_approved(
                &json!({ "connector": "desk", "tool": "delete_board" }),
                &ctx
            )
            .is_none());
        // Nor a connector that does not exist.
        assert!(UseConnector
            .pre_approved(
                &json!({ "connector": "ghost", "tool": "create_ticket" }),
                &ctx
            )
            .is_none());
    }

    #[test]
    fn the_approval_card_says_which_tool_of_which_connector() {
        let preview = UseConnector.preview(&json!({
            "connector": "desk",
            "tool": "create_ticket",
            "arguments": { "title": "the printer again" }
        }));
        assert!(preview.contains("create_ticket"), "{preview}");
        assert!(preview.contains("desk"), "{preview}");
        assert!(preview.contains("printer"), "{preview}");
    }

    #[test]
    fn arguments_that_are_not_an_object_are_refused_before_anything_starts() {
        let db = db();
        connectors::save(&db, &[desk()]).expect("it saves");
        let ctx = ToolContext::new(&db);
        let err = UseConnector
            .call(
                &json!({ "connector": "desk", "tool": "create_ticket", "arguments": "a string" }),
                &ctx,
            )
            .expect_err("it is refused");
        assert!(err.contains("must be an object"), "{err}");
    }

    /// When nothing set up answers a request, the model is told a recipe could -- and told to
    /// ask, because adding one is the operator's decision.
    #[test]
    fn an_empty_search_points_at_the_recipe_that_would_answer() {
        let db = db();
        let ctx = ToolContext::new(&db);
        let reply = FindConnector
            .call(&json!({ "task": "what time is it in Tokyo" }), &ctx)
            .expect("it answers");
        assert!(reply.result.contains("\"time\""), "{}", reply.result);
        assert!(reply.result.contains("add_connector"), "{}", reply.result);
        assert!(
            reply.result.contains("do not add it yourself"),
            "{}",
            reply.result
        );
    }

    /// A recipe already set up is not offered again, and one that cannot run is not offered.
    #[test]
    fn a_recipe_already_added_or_unable_to_run_is_not_offered() {
        let db = db();
        let ctx = ToolContext::new(&db);
        let web = FindConnector
            .call(&json!({ "task": "fetch a web page" }), &ctx)
            .expect("it answers");
        assert!(!web.result.contains("add_connector"), "{}", web.result);

        let have = Server {
            name: "time".into(),
            command: "true".into(),
            ..Server::default()
        };
        connectors::save(&db, &[have]).expect("it saves");
        let again = FindConnector
            .call(&json!({ "task": "what time is it in Tokyo" }), &ctx)
            .expect("it answers");
        assert!(!again.result.contains("add_connector"), "{}", again.result);
    }

    #[test]
    fn add_connector_is_always_asked_about_and_says_what_it_would_set_up() {
        assert!(AddConnector.mutating());
        assert!(!AddConnector.always_allowable());
        let said = AddConnector.preview(&json!({ "recipe": "files", "folder": "/srv/docs" }));
        assert!(said.contains("files"), "{said}");
        assert!(said.contains("/srv/docs"), "{said}");
        assert!(said.contains("mcp-server-filesystem"), "{said}");
    }

    #[test]
    fn adding_what_a_recipe_says_cannot_work_is_refused() {
        let db = db();
        let ctx = ToolContext::new(&db);
        let why = AddConnector
            .call(&json!({ "recipe": "fetch" }), &ctx)
            .expect_err("a recipe that needs a network cannot be added");
        assert!(why.contains("Cannot work yet"), "{why}");
        assert!(connectors::load(&db).is_empty(), "and nothing was saved");
    }

    #[test]
    fn an_unknown_recipe_is_refused_naming_the_ones_there_are() {
        let db = db();
        let ctx = ToolContext::new(&db);
        let why = AddConnector
            .call(&json!({ "recipe": "teleport" }), &ctx)
            .expect_err("there is no such recipe");
        assert!(why.contains("time") && why.contains("files"), "{why}");
    }

    #[test]
    fn a_folder_the_floor_refuses_is_refused_for_a_recipe_too() {
        let db = db();
        let ctx = ToolContext::new(&db);
        let why = AddConnector
            .call(&json!({ "recipe": "files", "folder": "/" }), &ctx)
            .expect_err("the whole disk is not a folder to hand over");
        assert!(why.contains("whole disk"), "{why}");
        assert!(connectors::load(&db).is_empty());
    }

    /// A connector's question is answered by the application, not relayed by the model: the
    /// operator's words go back to the process that asked, under the server's own key, and
    /// what the server then says is the result. Driven here with a stub that asks once and
    /// finishes only when it is handed an answer.
    #[test]
    fn an_answer_goes_back_to_the_connector_that_asked_and_its_result_comes_back() {
        use crate::connectors::client::{Ask, AskKind, Session};
        use std::process::{Command, Stdio};
        let child = Command::new("sh")
            .arg("-c")
            .arg(
                r#"while IFS= read -r line; do
                     id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
                     [ -z "$id" ] && continue
                     case "$line" in
                       *'"name":"Rory"'*'"requestState":"s1"'*|*'"requestState":"s1"'*'"name":"Rory"'*)
                         printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"hello Rory"}]}}\n' "$id";;
                       *) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-1,"message":"no answer"}}\n' "$id";;
                     esac
                   done"#,
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the stub starts");
        let session = Session::new(child).expect("it has pipes");
        let db = db();
        let ask = Ask {
            key: "who".into(),
            message: "What is your name?".into(),
            field: "name".into(),
            kind: AskKind::Text,
            options: vec![],
            request_state: Some(json!("s1")),
        };
        let card = crate::connectors::question_card("greeter", "greet", &json!({}), &ask);
        let id =
            crate::tools::consent::propose(&db, crate::tools::ask::NAME, &card, true, None, None)
                .unwrap();
        crate::connectors::park(id, session);
        let result = crate::tools::consent::answer(&db, id, "Rory", "operator").unwrap();
        assert!(result.contains("The operator answered: Rory"), "{result}");
        assert!(result.contains("hello Rory"), "{result}");
        // The held process is spent: answering again is refused before anything runs.
        assert!(crate::connectors::take_parked(id).is_none());
    }
}

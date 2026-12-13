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
            return Ok(Outcome::text(if connected == 0 {
                "No connectors are set up on this machine, so there are no outside tools to \
                 reach. Say so rather than describing what one would have done."
                    .to_string()
            } else {
                format!(
                    "None of the {connected} connector tools match that. Say so, or try \
                     different words."
                )
            }));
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

    fn pre_approved(&self, args: &Value, ctx: &ToolContext) -> bool {
        let (Some(name), Some(tool)) = (
            args.get("connector").and_then(Value::as_str),
            args.get("tool").and_then(Value::as_str),
        ) else {
            return false;
        };
        connectors::get(ctx.db, name).is_some_and(|server| server.pre_approved(tool))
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
        connectors::call(ctx.db, name, tool, &arguments).map(Outcome::text)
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

        assert!(UseConnector.pre_approved(
            &json!({ "connector": "desk", "tool": "create_ticket" }),
            &ctx
        ));
        // A different tool of the same connector was not what the operator agreed to.
        assert!(!UseConnector.pre_approved(
            &json!({ "connector": "desk", "tool": "delete_board" }),
            &ctx
        ));
        // Nor a connector that does not exist.
        assert!(!UseConnector.pre_approved(
            &json!({ "connector": "ghost", "tool": "create_ticket" }),
            &ctx
        ));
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
}

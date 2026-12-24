// The tool layer: what the companion is allowed to do to the machine, and the record of
// what it did.
//
// Nothing is registered yet -- this step lands the registry, the declaration shape, and the
// action log so that the pieces that depend on them can be built against something real.
// The order matters: the log has to exist before the first tool, and the consent path (a
// later step) before the first *mutating* tool. A tool that ships before the machinery
// that constrains it is a tool that runs unconstrained.
//
// Every tool declares whether it mutates anything. Non-mutating tools run freely;
// mutating ones are proposed and wait for the operator's approval. That flag is the
// entire basis of the safety model, so it is part of the tool's declaration rather than
// something the caller decides per call.

pub mod ask;
pub mod browser;
pub(crate) mod builtin;
pub mod compose;
pub mod connectors;
pub mod consent;
pub mod document;
pub mod domain;
pub(crate) mod env_spec;
mod eventlog;
pub(crate) mod fs_guard;
pub mod mutating;
mod notes;
pub mod packet;
pub mod project;
pub mod protocol;
pub mod prune;
pub mod reader;
pub(crate) mod selfcheck;
pub mod skills;
pub mod sources;
pub mod support;
pub(crate) mod update;
mod web_guard;

use std::sync::LazyLock;

use serde::Serialize;
use serde_json::{json, Value};

use crate::llm::{ActionStatus, MemoryDb, Persona};

/// One thing the companion can do. Implementors are stateless and shared across threads:
/// a tool holds no per-call state, so the registry can be built once and consulted from
/// wherever a turn happens to run.
pub trait Tool: Send + Sync {
    /// The name the model calls it by. Lowercase snake_case, stable -- it appears in the
    /// prompt, in the action log, and in the operator's approval history.
    fn name(&self) -> &'static str;

    /// What it does, addressed to the model. One or two sentences, concrete about
    /// what the tool will and won't touch.
    fn description(&self) -> &'static str;

    /// JSON Schema for the arguments, as an object schema with `properties` and
    /// `required`. Rendered into the prompt for the text protocol and sent verbatim as a
    /// tool definition to providers that take one.
    fn parameters(&self) -> Value;

    /// True if calling this changes anything outside Aether1's own reading of the world:
    /// a file, a setting, a process, a service. Read-only inspection is false.
    fn mutating(&self) -> bool;

    /// True if "stop asking about this tool" is a coherent thing for the operator to say.
    ///
    /// Always-allow is per *tool*, not per call, so it only means something when knowing
    /// the tool's name tells you roughly what it will do. `write_file` qualifies: the path
    /// guard already decides where it may write, and the operator is agreeing to that
    /// bounded thing. `run_command` does not: its name says nothing about what runs, so
    /// pre-approving it once would silently pre-approve every allowlisted program with any
    /// arguments, forever. A tool that answers false here is proposed every time.
    fn always_allowable(&self) -> bool {
        true
    }

    /// Why this particular call is put to the operator even though the tool is on their
    /// always-allow list, or None when the list decides.
    ///
    /// Always-allow is an answer about a tool, given once with its ordinary use in mind.
    /// A few calls are a different act under the same name -- `write_file` on a shell
    /// start-up file, `set_aether_setting` on where every later prompt is sent -- and for
    /// those the earlier answer was not about this.
    fn asks_every_time(&self, _args: &Value) -> Option<&'static str> {
        None
    }

    /// Whether the operator has already approved *this particular call*, somewhere other
    /// than the always-allow list.
    ///
    /// The always-allow list is keyed by tool name, which is the right granularity for
    /// every built-in tool: `write_file` means one bounded thing, and the path guard
    /// decides the rest. It is the wrong granularity for a tool that is a door to other
    /// people's tools. Saying yes once to `use_connector` would say yes to every tool of
    /// every connector, including the ones connected next month, and that is not a
    /// question anybody was asked.
    ///
    /// So a tool may keep a narrower answer of its own and report it here. The default is
    /// false, which leaves every existing tool exactly where it was: the list decides.
    /// Returns the gate that allowed it, which goes into the action log as the authorization
    /// for the run, or `None` when nothing has.
    ///
    /// **It carries the gate's name because the log is read.** It used to return a bare
    /// `bool` and `run` wrote `"connector allow-list"` for every `true` -- true of
    /// `use_connector`, which is what it was written for, and false of the `browser` tool's
    /// per-site rule and of `run_command`'s sandbox, both of which would be recorded as
    /// having been allowed by a connector list that had never heard of them. The log is the
    /// operator's only account of what ran without them being asked, so a wrong gate in it is
    /// not a cosmetic slip. Caught by Codex on #370.
    fn pre_approved(&self, _args: &Value, _ctx: &ToolContext) -> Option<&'static str> {
        None
    }

    /// Anything about the arguments the flat schema cannot say -- how long, how many, what
    /// shape inside a list. Asked before the call is run *or proposed*, so a malformed
    /// request is a message back to the model and never a card in front of the operator.
    ///
    /// Given the context as well as the arguments, because some of what makes a request
    /// malformed is about this machine rather than the JSON: `run_command` has to know where
    /// the vault and AETHER1's own state are before it can say that a folder a script asked
    /// for is one it may not have, and saying that *here* is the difference between the model
    /// being told and the operator being shown a card for a call that would then be refused.
    fn check(&self, _args: &Value, _ctx: &ToolContext) -> Result<(), String> {
        Ok(())
    }

    /// What the model is told when this tool's call has been written down for the operator
    /// instead of run, if the generic "waiting for the operator to approve it" would say the
    /// wrong thing. A question is not waiting to be approved.
    fn proposed_reply(&self, _id: i64, _args: &Value) -> Option<String> {
        None
    }

    /// Runs the tool. `args` has been checked against `parameters` for required keys and
    /// their primitive types -- anything beyond that a tool validates itself. The returned
    /// string goes back to the model as the tool's result, so it should be terse and
    /// factual; errors are returned as Err and reach the model as a failure it can react
    /// to, rather than as a crash.
    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String>;

    /// One line describing what calling this with `args` would do, addressed to the
    /// operator rather than to the model. This is what an approval card says, so it has to
    /// be concrete: "delete 4 files in ~/build" tells them something, "run write_file"
    /// does not. The default is the tool's name and its arguments, which is honest but
    /// rarely the clearest thing a tool could say about itself.
    fn preview(&self, args: &Value) -> String {
        format!("{} {}", self.name(), args)
    }

    /// Reverses a call, given the `undo` payload its Outcome carried. The default is to
    /// refuse: most things cannot be taken back, and a tool that silently pretends to undo
    /// itself is worse than one that admits it can't.
    fn undo(&self, _undo: &Value, _ctx: &ToolContext) -> Result<String, String> {
        Err(format!("{} cannot be undone", self.name()))
    }
}

/// What a tool can reach besides its own arguments. Tools are stateless and shared, so
/// anything per-machine or per-operator arrives here rather than being held by the tool.
pub struct ToolContext<'a> {
    pub db: &'a MemoryDb,
    /// Who is asking. The persona decides which read-only calls run without the operator
    /// being asked first (see `domain`), so it belongs to the call rather than to the tool.
    pub persona: Persona,
    /// The conversation this call belongs to, when it has one.
    ///
    /// Carried only so that a *proposal* can record where it came from. An approved action
    /// has to be able to hand its output back to the model that asked for it: before this,
    /// `approve` ran the tool, returned the result to the frontend, and the conversation
    /// never heard about it -- so the model answered from memory while its own search
    /// results sat on screen underneath. Nothing a tool does depends on this value.
    pub session_id: Option<String>,
}

impl<'a> ToolContext<'a> {
    /// The context for a real turn: the persona is whatever the operator has selected.
    /// Read here rather than passed in, so there is exactly one answer to "which persona is
    /// running" and no caller can quietly supply a more generous one.
    pub fn new(db: &'a MemoryDb) -> ToolContext<'a> {
        let key = db.get_setting_string("persona_type", "default");
        ToolContext {
            db,
            persona: Persona::from_key(&key),
            session_id: None,
        }
    }

    /// The same context, told which conversation it is running in. Used by the chat's tool
    /// loop; a call from the CLI or a test has no session and resumes nothing.
    pub fn in_session(mut self, session_id: Option<&str>) -> ToolContext<'a> {
        self.session_id = session_id.map(str::to_string);
        self
    }

    /// The context for a specific persona, so a test can state which one it is exercising.
    /// Deliberately test-only: outside a test the answer comes from the settings table and
    /// nowhere else, so no code path can quietly supply a more generous persona than the
    /// one the operator selected.
    #[cfg(test)]
    pub fn for_persona(db: &'a MemoryDb, persona: Persona) -> ToolContext<'a> {
        ToolContext {
            db,
            persona,
            session_id: None,
        }
    }
}

/// What a tool call produced.
#[derive(Debug)]
pub struct Outcome {
    /// The result text handed back to the model.
    pub result: String,
    /// What would be needed to reverse this call, if it can be reversed -- the previous
    /// contents of a file, the setting that was replaced. None for anything one-way or
    /// read-only. Stored with the action so undo doesn't have to reconstruct it later.
    pub undo: Option<Value>,
}

impl Outcome {
    /// A result with nothing to undo: every read-only tool, and any mutation that can't
    /// be taken back.
    pub fn text(result: impl Into<String>) -> Outcome {
        Outcome {
            result: result.into(),
            undo: None,
        }
    }

    pub fn reversible(result: impl Into<String>, undo: Value) -> Outcome {
        Outcome {
            result: result.into(),
            undo: Some(undo),
        }
    }
}

/// A tool's declaration, in the shape both the prompt renderer and the provider tool-call
/// formats need.
#[derive(Serialize)]
pub struct ToolSchema {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    pub mutating: bool,
    /// Whether the operator may pre-approve this tool at all. False means every call is
    /// proposed, so the settings UI shouldn't offer a switch that would do nothing.
    pub always_allowable: bool,
}

/// The set of tools available to a turn.
#[derive(Default)]
pub struct Registry {
    tools: Vec<Box<dyn Tool>>,
}

impl Registry {
    pub fn new() -> Registry {
        Registry { tools: Vec::new() }
    }

    /// Adds a tool. Names are unique: a second tool claiming a name already taken is
    /// rejected rather than silently shadowing the first, since the model addresses tools
    /// by name and would have no way to tell which one it reached.
    pub fn register(&mut self, tool: Box<dyn Tool>) -> Result<(), String> {
        if self.get(tool.name()).is_some() {
            return Err(format!(
                "a tool named {:?} is already registered",
                tool.name()
            ));
        }
        self.tools.push(tool);
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.tools
            .iter()
            .find(|t| t.name() == name)
            .map(|t| t.as_ref())
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    /// The tool definitions as bytes, for costing them against a context window.
    ///
    /// Serialised rather than guessed at from the count: the definitions are the heaviest
    /// fixed part of a request -- twenty-two of them come to about 14 KB -- and how heavy
    /// depends on which persona is registered and what each tool's schema says, neither of
    /// which a per-tool average survives.
    pub fn schemas_json(&self) -> String {
        serde_json::to_string(&self.schemas()).unwrap_or_default()
    }

    pub fn schemas(&self) -> Vec<ToolSchema> {
        self.tools
            .iter()
            .map(|t| ToolSchema {
                name: t.name(),
                description: t.description(),
                input_schema: t.parameters(),
                mutating: t.mutating(),
                always_allowable: t.always_allowable(),
            })
            .collect()
    }

    /// The catalog as the model sees it in a system prompt, for providers without a native
    /// tool-call format. Empty when nothing is registered, so the caller can leave the
    /// tool section out of the prompt entirely rather than announcing an empty toolbox.
    /// The catalog as one persona sees it. `None` labels only the mutating tools, which is
    /// what every caller did before a persona came into it.
    ///
    /// Every tool is still listed. What changes is the label: a tool outside the persona's
    /// field is marked "(needs approval)" alongside the mutating ones, because that is what
    /// happens when it is called -- `run` proposes it and waits for the operator.
    ///
    /// The unlabelled version was a quiet trap. The default persona's field is system logs
    /// and service state, so `search_web` is outside it, yet the catalog offered it in the
    /// same unqualified shape as `read_file`. A model told it has a web search, and then
    /// finding that calling one does not return results, has an obvious and wrong way out:
    /// write the results itself. Which is what happened.
    ///
    /// Nothing is hidden, on purpose. A persona that cannot search without being asked can
    /// still search -- removing the tool from the list would turn one honest approval card
    /// into "I have no way to do that", which is false.
    pub fn prompt_catalog_for(&self, persona: Option<&Persona>) -> String {
        if self.is_empty() {
            return String::new();
        }
        let domain = persona.map(|p| p.domain());
        self.tools
            .iter()
            .map(|t| {
                let needs_approval =
                    t.mutating() || domain.as_ref().is_some_and(|d| !d.allows_tool(t.name()));
                format!(
                    "- {}{}: {}\n  arguments: {}",
                    t.name(),
                    if needs_approval {
                        " (needs approval)"
                    } else {
                        ""
                    },
                    t.description(),
                    t.parameters()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The tools the app runs with. Empty until the first ones land -- with no tools
/// registered the engine behaves exactly as it did before this module existed, which is
/// what makes it safe to land the machinery ahead of anything that uses it.
///
/// Built once: tools are stateless and shared, so there is no reason for a turn to
/// assemble its own copy.
pub fn registry() -> &'static Registry {
    static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
        let mut registry = Registry::new();
        // The read-only ones first: nothing here can change the machine, which is what
        // lets them run without asking the operator first.
        for tool in [
            Box::new(builtin::ReadFile) as Box<dyn Tool>,
            Box::new(builtin::ListDir),
            Box::new(builtin::ListProcesses),
            Box::new(builtin::TelemetryDetail),
            Box::new(builtin::SearchMemory),
            Box::new(builtin::RelatedNotes),
            // Procedural memory. Nothing names the installed skills anywhere else, so a
            // model that does not call this does not know they exist -- which is the
            // point: the cost is paid by the turns that use it.
            Box::new(skills::FindSkill),
            /* The same bargain for memory. The vault's class notation is in the prompt and
            costs the same whatever the vault holds; this is what walks it, so the turns
            that need a note pay for finding it and the turns that do not pay nothing. */
            Box::new(crate::vault::dewey::FindMemory),
            // The catalogue of other people's tools, found the same way and for the same
            // reason: nothing about a connector is in the prompt until the model asks.
            Box::new(connectors::FindConnector),
            /* And the coding project's own memory, found the same way again. One tool with
            an optional name rather than the panel's two, because this catalogue is already a
            quarter of a 16k window before a word of conversation and a second verb does not
            earn that. `Root::ProjectVault` is the other half of it -- see `tools::project`. */
            Box::new(project::ProjectNotes),
            // Looks over the vault and says what wants attention. Reads only: it
            // reports what to propose, and `archive_note` is what acts.
            Box::new(crate::vault::curator::ReviewMemory),
            Box::new(builtin::SearchWeb),
            Box::new(builtin::FetchUrl),
            Box::new(eventlog::ReadEventLog),
            // AETHER1's own two diagnostic records, so "why did that break?" has an
            // answer that is not the system log pasted into the conversation.
            Box::new(selfcheck::RecentCrashes),
            Box::new(selfcheck::SelfCheck),
            Box::new(selfcheck::SelfRepair),
            /* The program's own version. Read-only and in every persona's field for the
            same reason `self_check` is: a companion that cannot say which build it is
            running has to answer "are you up to date?" out of its training, and what that
            produced is written up in `tools::update`. */
            Box::new(update::UpdateStatus),
            // Everything below changes something, so everything below goes through the
            // consent path -- proposed to the operator, never run from a conversation.
            Box::new(mutating::WriteFile),
            Box::new(mutating::SetSetting),
            Box::new(mutating::RunCommand),
            Box::new(notes::AppendNote),
            Box::new(notes::RememberAboutSelf),
            Box::new(notes::WriteNote),
            Box::new(notes::ArchiveNote),
            Box::new(prune::PruneConversation),
            // Replaces the running program and restarts it, so it is proposed every time
            // and can never be pre-approved -- see its `always_allowable`.
            Box::new(update::InstallUpdate),
            // Somebody else's tool, run inside the sandbox. Mutating whatever it does, and
            // never pre-approvable as a whole -- see its own `always_allowable`.
            Box::new(connectors::UseConnector),
            Box::new(connectors::AddConnector),
            // Aurora's own browser window. Mutating, and never pre-approvable as a whole:
            // the operator allows it per site, from the band in the HUD -- see its
            // `pre_approved`.
            Box::new(browser::Browser),
            // A question for the operator. Mutating so that it is always put to them, and
            // never pre-approvable: its answer is a person's, and cannot be produced by running it.
            Box::new(ask::AskOperator),
            /* Aurora writing a piece of music. Mutating because it leaves a file behind,
            which also puts the song in front of the operator on a card before it is saved;
            and because a song is code, it is compiled in the sandbox and never in the
            window. See tools/compose.rs. */
            Box::new(compose::ComposeSong),
            /* The same song as a file anyone can play. Mutating for the one reason the
            others on that list are: it leaves a file behind. See tools/compose.rs. */
            Box::new(compose::ExportSong),
        ] {
            registry
                .register(tool)
                .expect("the built-in tool names are distinct");
        }
        registry
    });
    &REGISTRY
}

/// The first line of a result that holds only part of what was asked for.
///
/// **The fault this exists for, driven on 2026-12-23.** A 167,069-byte document was read on
/// a paid provider: the turn's request carried the first 65,536 bytes and the word
/// `[truncated]`, and the claim the operator's question was actually about sat on page 31,
/// past the cut. That much is a size limit doing its job. What is not is the turn *after*:
/// a tool result is not carried into later turns, so the only record that two thirds of the
/// document were never read went with it, and one question later a document read 38% of was
/// indistinguishable, in the model's own context, from one read in full. The operator's
/// standing rule is "never fabricate", and that is a fabrication path with nothing marking it.
///
/// So the fact is written in one machine-stable shape, by this function and nowhere else,
/// and read back out of `action_log` by `MemoryDb::partial_reads_in` -- which is also why
/// the marker is a constant rather than a sentence each caller writes. The step record was
/// already on disk; nothing read it back. (Same lesson as [[aether1-langgraph]].)
pub const PARTIAL_MARKER: &str = "[PARTIAL READ]";

/// The marker line: what was read, how much of it, and what that means for the answer.
///
/// `subject` is the thing read, spelled as the operator would recognise it -- a path, a URL.
/// Both figures are in the unit the caller cut by, named, because "first 12000 of 48213" is
/// a different fact in bytes and in characters and the model is entitled to know which.
pub fn partial_line(subject: &str, shown: usize, total: u64, unit: &str) -> String {
    format!(
        "{PARTIAL_MARKER} {subject}{PARTIAL_JOIN}{shown} {unit} of {total}. The rest was not \
         read. Do not describe, summarise or characterise the part you were not given, and say \
         which part of it you are answering from."
    )
}

/// How `partial_line` joins the subject to the figures. Split on by `partial_subject`, so
/// the two halves of the round trip are the same string.
const PARTIAL_JOIN: &str = " -- you have the first ";

/// The marker line out of a stored result, whole, or None when there is none. What goes in
/// front of the model on later turns -- see `llm::partly_read_block`.
pub fn partial_line_in(result: &str) -> Option<&str> {
    result.lines().find(|line| line.starts_with(PARTIAL_MARKER))
}

/// What a marker line says was read, for telling two of them apart. The same document read
/// twice in a conversation is one fact, not two.
///
/// Paired with `partial_line` in one place so the two cannot drift; the round trip is
/// tested in `the_partial_marker_survives_the_round_trip`.
pub fn partial_subject(line: &str) -> Option<&str> {
    line.strip_prefix(PARTIAL_MARKER)
        .and_then(|rest| rest.trim_start().split(PARTIAL_JOIN).next())
        .map(str::trim)
        .filter(|subject| !subject.is_empty())
}

/// Cuts `text` to at most `limit` bytes, saying so when it does.
///
/// The byte limit is stepped back to a character boundary rather than sliced at: `&s[..n]`
/// panics when `n` lands inside a multi-byte character, and every caller here is truncating
/// text that came off a machine -- a log line, a filename, a program's output -- where a
/// non-ASCII byte at exactly the wrong offset is a matter of luck rather than of input
/// nobody would ever send.
pub(super) fn truncate(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…[truncated]", &text[..end])
}

/// Checks `args` against a tool's schema: every required key present and not blank, and
/// each present key of the declared primitive type. Deliberately not a full JSON Schema
/// validator -- the schemas here are flat objects of strings and numbers, and a wrong
/// argument is a message back to the model rather than a safety boundary. The safety
/// boundaries live inside the tools (see fs_guard).
///
/// **A required string that is empty or only spaces is a missing argument**, and that is
/// the half this used to let through. A model can emit a structurally perfect call with
/// one field left blank -- it is the commonest way a small model gets structured output
/// wrong, and it does not look like a failure anywhere. Driven, the three outcomes were a
/// proper refusal from one tool that happened to check, a confident "nothing found" from
/// a search for the empty string, and an approval card reading "  is outside this
/// persona's field" with a hole where the path should be. Catching it here means each
/// tool does not have to remember, and the model is told what to fix rather than being
/// handed a plausible answer to a question it never asked.
fn validate_args(schema: &Value, args: &Value) -> Result<(), String> {
    if !args.is_object() {
        return Err("arguments must be a JSON object".to_string());
    }
    for required in schema
        .get("required")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let Some(key) = required.as_str() else {
            continue;
        };
        match args.get(key) {
            None => return Err(format!("missing required argument {key:?}")),
            Some(Value::String(text)) if text.trim().is_empty() => {
                return Err(format!(
                    "required argument {key:?} was empty; give it a value or do not call this tool"
                ))
            }
            Some(_) => {}
        }
    }

    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Ok(());
    };
    for (key, spec) in properties {
        let Some(value) = args.get(key) else { continue };
        let Some(expected) = spec.get("type").and_then(Value::as_str) else {
            continue;
        };
        let ok = match expected {
            "string" => value.is_string(),
            "integer" => value.is_i64() || value.is_u64(),
            "number" => value.is_number(),
            "boolean" => value.is_boolean(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            _ => true,
        };
        if !ok {
            return Err(format!(
                "argument {key:?} should be a {expected}, got {value}"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod blank_argument_tests {
    use serde_json::json;

    fn schema() -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {"path": {"type": "string"}, "note": {"type": "string"}},
            "required": ["path"]
        })
    }

    /// The failure a small model makes most often with structured output: a perfectly
    /// shaped call with one field left blank. It used to pass, and each tool then did
    /// something different with it -- one refused, one answered a search for the empty
    /// string as though it were a question, and one rendered an approval card with a hole
    /// in the sentence.
    #[test]
    fn a_required_string_that_is_blank_is_a_missing_argument() {
        for blank in ["", "   ", "\n\t"] {
            let err = super::validate_args(&schema(), &json!({"path": blank}))
                .expect_err("a blank required string is not an argument");
            assert!(err.contains("was empty"), "{err}");
            assert!(err.contains("path"), "{err}");
        }
    }

    #[test]
    fn a_blank_optional_string_is_left_alone() {
        // Only `required` keys are checked. A tool that accepts an empty optional field
        // on purpose keeps doing so.
        super::validate_args(&schema(), &json!({"path": "a.txt", "note": ""}))
            .expect("an optional field may be empty");
    }

    #[test]
    fn a_required_string_with_content_still_passes() {
        super::validate_args(&schema(), &json!({"path": " a.txt "}))
            .expect("whitespace around a real value is not blankness");
    }
}

/// Runs one tool call, or proposes it if it would change the machine.
///
/// This is the single gate: a mutating tool cannot be executed from a conversation, only
/// proposed, and the check lives here rather than in each tool so that adding a tool
/// carelessly cannot bypass it.
pub fn run(
    registry: &Registry,
    ctx: &ToolContext,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    let Some(tool) = registry.get(name) else {
        return Err(format!(
            "no such tool {name:?}; available: {}",
            registry
                .schemas()
                .iter()
                .map(|s| s.name)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    };

    validate_args(&tool.parameters(), args)?;
    tool.check(args, ctx)?;

    // The domain check comes first, so a read outside the active persona's field takes the
    // same road a mutating call does: written down, shown to the operator, run only if they
    // say so, and gone the moment it has run. Elevation is per request and nothing else --
    // a second identical call is proposed again.
    if let Some(reason) = domain::elevation_needed(ctx, tool, args)
        .or_else(|| web_guard::new_host_needs_asking(ctx, tool, args))
    {
        let id = consent::propose(
            ctx.db,
            name,
            args,
            tool.mutating(),
            Some(&reason),
            ctx.session_id.as_deref(),
        )?;
        return Ok(format!(
            "PROPOSED (id {id}): {} is waiting for the operator to approve it. {reason} Do \
             not assume it happened, and do not propose it again -- tell them what you want \
             to look at and why, then wait.",
            tool.preview(args)
        ));
    }

    // A mutating call does not run here. It is written down and left for the operator --
    // unless they have already decided, once, that this tool never needs asking about.
    if tool.mutating() {
        // The trait is asked first, and the operator's list second: a tool that refuses
        // to be pre-approved stays proposed even if its name is somehow on that list --
        // from an older database, or a tool that used to allow it and no longer does.
        let every_time = tool.asks_every_time(args);
        // Two ways a call can already have been approved: the operator put the tool on the
        // always-allow list, or the tool keeps a narrower record of its own -- which is how
        // `use_connector` can be allowed for one tool of one connector without being
        // allowed for all of them. See `Tool::pre_approved`.
        let narrowly_approved = tool.pre_approved(args, ctx);
        let listed = tool.always_allowable() && consent::is_always_allowed(ctx.db, name);
        // "Only a press may let this through" has to mean "there is always something to
        // press", or it is a mark on a tool that silently never applies. Both standing
        // exceptions are off the table for a press-only tool: the operator's always-allow
        // list, and a tool's own narrower record. `set_always_allowed` refuses the
        // combination outright, so this is the floor under that refusal rather than the
        // only thing holding it -- a row left in an older database, or a connector that
        // pre-approved itself, must not be a way past the mark either.
        let only_by_press = consent::is_press_only(ctx.db, name);
        if every_time.is_some() || only_by_press || !(listed || narrowly_approved.is_some()) {
            // The reason is only worth showing when it is why the card is there at all:
            // without always-allow on, this call would have been asked about anyway.
            let reason = every_time.filter(|_| consent::is_always_allowed(ctx.db, name));
            let id = consent::propose(ctx.db, name, args, true, reason, ctx.session_id.as_deref())?;
            if let Some(notice) = tool.proposed_reply(id, args) {
                return Ok(notice);
            }
            return Ok(format!(
                "PROPOSED (id {id}): {} is waiting for the operator to approve it. Do not \
                 assume it happened, and do not propose it again -- tell them what you want \
                 to do and why, then wait.",
                tool.preview(args)
            ));
        }
        return run_now(
            ctx,
            tool,
            name,
            args,
            if listed {
                "always-allow"
            } else {
                // Named differently in the log, because it is a different decision, and
                // named by the tool because only the tool knows which of its gates let this
                // call through: the operator's standing yes to one tool of one connector,
                // their yes to one site, or a box the kernel is holding.
                narrowly_approved.unwrap_or("automatic")
            },
        );
    }

    run_now(ctx, tool, name, args, "automatic")
}

/// Executes a tool and records the outcome. The log row goes in before the call, so a
/// tool that hangs or crashes the process still leaves evidence it was attempted.
fn run_now(
    ctx: &ToolContext,
    tool: &dyn Tool,
    name: &str,
    args: &Value,
    approved_by: &str,
) -> Result<String, String> {
    let id = ctx
        .db
        .log_action(
            name,
            args,
            tool.mutating(),
            // `Running`, not `Proposed`: this call needs nobody's say-so, it is already
            // under way. Logged as `Proposed` a crash in the middle of the tool left a row
            // that `pending_actions` offers as an approval card -- a question nobody asked,
            // whose "yes" would run the tool again -- and left no way to tell it from a
            // real one. `Running` is the status whose own doc says "started and never
            // finished", which is exactly what this is.
            ActionStatus::Running,
            None,
            // Which conversation asked, so that what one has read is not counted as
            // another's -- see `web_guard`.
            ctx.session_id.as_deref(),
        )
        .ok();

    // Nobody answered this one. Saying so in the route is what keeps the log honest about
    // the rest: a row with no route at all means "we did not record it", so every path
    // that runs a tool has to write its own, including the path where the answer was a
    // rule the operator set earlier rather than a person at the machine now.
    if let Some(id) = id {
        let _ = ctx
            .db
            .set_action_route(id, consent::Approval::Rule.as_str());
    }

    let outcome = tool.call(args, ctx);
    if let Some(id) = id {
        let _ = match &outcome {
            Ok(o) => ctx.db.set_action_outcome(
                id,
                ActionStatus::Executed,
                Some(&o.result),
                o.undo.as_ref(),
                Some(approved_by),
            ),
            Err(e) => ctx.db.set_action_outcome(
                id,
                ActionStatus::Failed,
                Some(e),
                None,
                Some(approved_by),
            ),
        };
    }

    outcome.map(|o| o.result)
}

/// Whether the operator has turned the tool layer on. Off by default: a companion that can
/// act on the machine is a decision to make deliberately, not a default to discover.
/// Whether the companion may use tools at all.
///
/// **On by default now, and the change is the point.** It defaulted to off, and with it off
/// nothing about tools happens: no catalogue in the system prompt, no schemas on the
/// request, and `tool_loop` is never entered. A model in that state answers "I have no
/// access to real-time data", which is *true* -- and indistinguishable, from the operator's
/// side, from a model that cannot call a tool, or from a tool protocol that does not work.
/// Four rounds of work on the search path were done while the switch in front of all of it
/// was off, on an install that never said so.
///
/// The switch is also labelled "Looking at this computer -- lets the AI read files, list
/// directories and check processes", which gives nobody a reason to connect it to a web
/// search. So even finding it did not lead anywhere.
///
/// What this does *not* change is who decides: `Persona::domain()` still scopes what runs
/// without asking, `consent` still proposes everything outside that field, `fs_guard`'s
/// deny list still holds, and `net::require_online` still refuses the internet in
/// local-only mode. Those are the boundary. This setting was a master switch in front of
/// the boundary, and defaulting it to off meant shipping a companion whose advertised
/// abilities were all unavailable until an undocumented toggle was found.
pub fn tools_enabled(db: &crate::llm::MemoryDb) -> bool {
    db.get_setting_bool("tools_enabled", true)
}

/// Whether the two tools that leave this machine -- `search_web` and `fetch_url` -- may be
/// used at all.
///
/// A narrower switch than `tools_enabled`, and a different question. Tools off means the
/// companion cannot read a file, check the telemetry or write a note either; this one
/// leaves all of that alone and says only that this conversation is not going out to the
/// internet to answer. It is the Search chip under the chat box, and it is the setting the
/// engine reads rather than a per-message flag, because a per-message flag that the next
/// message silently forgets is the kind of privacy control that is worse than none.
///
/// Defaults on, so nothing changes for an install that has never touched it.
pub fn web_tools_enabled(db: &crate::llm::MemoryDb) -> bool {
    db.get_setting_bool("web_search_enabled", true)
}

/// What the two web tools say when they are refused by the switch above. Shown to the
/// model, so it says what to do about it rather than only that it failed: a model told
/// "cannot search" with no reason has been seen answering from memory and presenting it
/// as a lookup.
pub const WEB_TOOLS_OFF: &str =
    "Web lookups are switched off for this conversation (the Search chip under the chat \
     box, or Settings). Say that you cannot look it up rather than answering from memory.";

/// Marker for the one-time switch-on below.
const DEFAULT_ON_MARKER: &str = "tools_default_on_applied";

/// Turns tools on once, on an install that had them off without ever choosing to.
///
/// Changing the default alone fixes nothing for anybody already running AETHER1: the
/// settings pane writes every field on every Save, so a `false` is stored on any install
/// where somebody has opened Settings once -- and a stored `false` beats a default. The
/// operators this is for are precisely the ones who have been using the app.
///
/// So it flips once, and records that it has. Anyone who turns tools off after this keeps
/// them off: the marker is written whether or not the flip was needed, so this can only
/// ever happen on the one open that follows the upgrade.
///
/// Called from `build_llm_engine`, the single path the native app, `--serve` and every CLI
/// subcommand share -- the same place `net::install` is called, and for the same reason.
pub fn apply_default_on(db: &crate::llm::MemoryDb) {
    if db.get_setting_bool(DEFAULT_ON_MARKER, false) {
        return;
    }
    // Best-effort, both of them: a settings write that fails must not stop the app
    // starting, and the worst case is that this is tried again on the next open.
    if !db.get_setting_bool("tools_enabled", true) {
        let _ = db.set_setting("tools_enabled", &serde_json::Value::Bool(true));
        eprintln!(
            "[AETHER1] Tools were switched off, which left the companion unable to search \
             the web or read anything. Switched on; turn them off again in Settings if that \
             was deliberate."
        );
    }
    let _ = db.set_setting(DEFAULT_ON_MARKER, &serde_json::Value::Bool(true));
}

/// The catalog and its on/off state, for the settings UI and for anything that wants to
/// know what the companion can currently do. Shared by the Tauri command and the HTTP
/// route so both report the same thing.
pub fn catalog(db: &crate::llm::MemoryDb, registry: &Registry) -> Value {
    json!({
        "enabled": tools_enabled(db),
        "tools": registry.schemas(),
        "always_allowed": consent::always_allowed(db),
        "proposal_ttl_minutes": consent::PROPOSAL_TTL_MINUTES,
        /* Deliberately a key of its own and not a field on each schema. `schemas_json` is
           what the catalogue is *costed* with against the context window, and the written
           reasons are long -- folding them into a schema would quietly add kilobytes to a
           figure several measurements depend on, while none of it would ever reach the
           model. This half is for the operator. */
        "classification": packet::PACKET,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Probe {
        name: &'static str,
        mutating: bool,
        always_allowable: bool,
        /// Whether this probe takes a path. It matters because a path is what the domain
        /// check measures against a persona's roots -- a tool without one is settled by
        /// its name alone.
        takes_path: bool,
    }

    impl Tool for Probe {
        fn name(&self) -> &'static str {
            self.name
        }
        fn description(&self) -> &'static str {
            "a test tool"
        }
        fn parameters(&self) -> Value {
            if self.takes_path {
                json!({
                    "type": "object",
                    "properties": { "path": { "type": "string" } },
                    "required": ["path"],
                })
            } else {
                json!({ "type": "object", "properties": {}, "required": [] })
            }
        }
        fn mutating(&self) -> bool {
            self.mutating
        }
        fn always_allowable(&self) -> bool {
            self.always_allowable
        }
        fn call(&self, args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
            Ok(Outcome::text(format!("saw {}", args["path"])))
        }
    }

    fn probe(name: &'static str, mutating: bool) -> Box<dyn Tool> {
        Box::new(Probe {
            name,
            mutating,
            always_allowable: true,
            takes_path: true,
        })
    }

    /// A read-only probe registered under the name of a tool every persona's domain
    /// contains, taking no path -- so `run` reaches the execution path rather than the
    /// elevation one. Anything testing the domain gate itself uses a name that is *not* in
    /// the domain, deliberately.
    fn in_domain_probe() -> Box<dyn Tool> {
        Box::new(Probe {
            name: "telemetry_detail",
            mutating: false,
            always_allowable: true,
            takes_path: false,
        })
    }

    /// A mutating tool that must be approved every time, as `run_command` is.
    fn unallowable_probe(name: &'static str) -> Box<dyn Tool> {
        Box::new(Probe {
            name,
            mutating: true,
            always_allowable: false,
            takes_path: true,
        })
    }

    fn temp_db(name: &str) -> MemoryDb {
        let path =
            std::env::temp_dir().join(format!("aether1_registry_{name}_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(path).unwrap()
    }

    #[test]
    fn the_shipped_registry_separates_looking_from_changing() {
        let mut changing: Vec<&str> = registry()
            .schemas()
            .iter()
            .filter(|s| s.mutating)
            .map(|s| s.name)
            .collect();
        changing.sort();
        assert_eq!(
            changing,
            vec![
                /* Starts somebody else's program on this machine from now on, so it is
                asked about every time and cannot be pre-approved: "always allow adding
                connectors" would be a standing yes given before anyone said which program.
                See tools/connectors.rs. */
                "add_connector",
                "append_note",
                "archive_note",
                /* Changes nothing on the machine. Listed because `mutating` is the flag
                that makes the gate stop at a person, and a question has to: its answer is
                the operator's own words, so it is proposed every time, cannot be
                pre-approved, and running it produces nothing. See tools/ask.rs. */
                "ask_operator",
                /* Aurora's own browser window, signed in to whatever the operator signed in
                to there, so a click can send, buy or delete. Asked about every time except
                on a site the operator put on their list from the band in the HUD, and only
                in the owner's own conversations -- `Tool::pre_approved` again, never the
                always-allow list. See tools/browser.rs. */
                "browser",
                /* Writes two files into the application's own data folder and nothing
                else: a song's source and the score compiled from it. It changes the machine
                in the narrowest way a tool here does, and it is on this side of the line
                for one reason -- the compiler runs the source, so the operator should see
                what she is about to run before it runs. Nothing is overwritten without the
                undo keeping the old copy. See tools/compose.rs. */
                "compose_song",
                /* Writes an audio file beside a song that is already on disk, and changes
                nothing else -- the score it renders was compiled and validated before this
                tool could name it. On this side of the line because it writes a file and the
                trace, the undo record and the card should all treat it as the write it is,
                and because it starts `node` and a minute of music is a minute of synthesis.
                It carries no standing yes in the code, and it is the one tool that ships
                already on the operator's always-allow list instead -- which is a different
                thing, because they can take it off. What makes that defensible is the
                narrowness: the only thing it can name is a song already on this machine,
                and the only thing it can produce is that song as audio beside it. The undo
                removes what it wrote and leaves the song. See tools/compose.rs. */
                "export_song",
                /* It replaces the running program with a newer build of itself and
                restarts it, which is the most far-reaching change in this list and the
                only one whose side effect is that the conversation asking for it ends.
                Proposed every time and never pre-approvable. The companion needed it
                because without one it answered "are you up to date?" out of its training
                -- see tools/update.rs. */
                "install_update",
                /* It stops part of its own conversation from being sent, which is a change
                to what the companion remembers and so belongs on this list. One of the two
                entries that run without a card, and what buys that is not a judgement about
                the model: `vault::archive` writes the messages word for word into a sealed
                note attributed to `aurora` before any of them is set aside, the rows and the
                `daily/` journal are untouched, and one undo puts them back. `pre_approved`
                is conditional on that archive being writable and returns nothing when it is
                not -- see tools/prune.rs. */
                "prune_conversation",
                /* The other write that does not wait for the operator. It is in this list
                because it writes a file and the trace, undo record and Memories pane should
                all treat it as the write it is; it does not stop at a card because
                `Tool::pre_approved` answers yes, standing. Approving a companion's own
                favourite colour is ceremony, not consent -- the same reasoning the
                `remember that ...` shortcut already applies to the operator's own facts,
                with the parties swapped. Narrow enough to be safe to stand: one line of
                text, into one note it names itself, with no path to give it. See
                tools/notes.rs. */
                "remember_about_self",
                "run_command",
                /* It starts the model server, downloads the configured model or voice, or
                clears the stale proposals -- every one of them a change to the machine, so
                it is proposed and waits like the rest of this list. What it does *not* do
                is let the model choose which of those happens: it is given the name of a
                check and `doctor::repair_for` decides the act, from a probe taken when the
                operator answers the card. It refuses to be always-allowed for the reason
                `run_command` does -- its name says which program acts and not what it will
                do. See tools/selfcheck.rs. */
                "self_repair",
                "set_aether_setting",
                /* Somebody else's tool, so AETHER1 cannot know what it changes: MCP has
                no field that says, and a server's own word for "this only reads" would
                be the one claim deciding whether the operator is asked. Mutating is the
                honest default, and the narrower answer -- this tool of this connector,
                ticked in Settings -- is `Tool::pre_approved` rather than a weaker
                reading of this list. */
                "use_connector",
                "write_file",
                "write_note"
            ],
            "adding a tool that changes the machine is a deliberate act; update this test \
             along with the reasoning for it"
        );
    }

    #[test]
    fn nothing_is_pre_approved_out_of_the_box() {
        let db = temp_db("nothing_preapproved");
        for schema in registry().schemas() {
            assert!(
                !consent::is_always_allowed(&db, schema.name),
                "{} must start off asking",
                schema.name
            );
        }
        assert!(
            crate::tools::mutating::command_allowlist(&db).is_empty(),
            "the command allowlist starts empty: an allowlist that ships populated is a \
             decision made on someone else's behalf"
        );
    }

    #[test]
    fn every_mutating_tool_describes_itself_for_an_approval_card() {
        // The default preview is the tool name and raw JSON, which is not something an
        // operator can make a decision from. Anything that changes the machine has to do
        // better than the default.
        for tool_name in registry()
            .schemas()
            .iter()
            .filter(|s| s.mutating)
            .map(|s| s.name)
        {
            let tool = registry().get(tool_name).unwrap();
            let args = json!({"path": "/tmp/x", "content": "hi", "key": "agent_name", "value": "A", "program": "echo", "note": "profile.md"});
            let default = format!("{tool_name} {args}");
            assert_ne!(
                tool.preview(&args),
                default,
                "{tool_name} must override preview() with something an operator can judge"
            );
        }
    }

    #[test]
    fn tools_are_found_by_name_and_run() {
        let db = temp_db("found_by_name");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry.register(probe("probe_tool", false)).unwrap();

        let tool = registry.get("probe_tool").expect("registered tool");
        assert!(!tool.mutating());
        let outcome = tool.call(&json!({"path": "/etc/hostname"}), &ctx).unwrap();
        assert_eq!(outcome.result, "saw \"/etc/hostname\"");
        assert!(outcome.undo.is_none());

        assert!(registry.get("write_file").is_none());
    }

    #[test]
    fn running_a_tool_logs_it_with_its_outcome() {
        let db = temp_db("run_logs");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry.register(in_domain_probe()).unwrap();

        let result = run(&registry, &ctx, "telemetry_detail", &json!({})).unwrap();
        assert!(result.starts_with("saw"), "{result}");

        let logged = db.recent_actions(1).unwrap();
        assert_eq!(logged.len(), 1);
        assert_eq!(logged[0].tool, "telemetry_detail");
        assert_eq!(logged[0].status, ActionStatus::Executed);
        assert_eq!(logged[0].result.as_deref(), Some(result.as_str()));
    }

    #[test]
    fn a_mutating_tool_is_proposed_rather_than_run() {
        let db = temp_db("run_mutating");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry.register(probe("probe_writer", true)).unwrap();

        let reply = run(&registry, &ctx, "probe_writer", &json!({"path": "/tmp"})).unwrap();
        assert!(reply.starts_with("PROPOSED"), "{reply}");

        let waiting = consent::pending(&db, &registry);
        assert_eq!(waiting.len(), 1, "it should be waiting for the operator");
        assert_eq!(waiting[0].status, ActionStatus::Proposed);
        assert!(
            waiting[0].result.is_none(),
            "a proposal has not run, so it has no result"
        );
    }

    /// Always-allow answers for the tool's ordinary use. Pointing every later prompt at
    /// another server is the same tool and a different act, and is still shown.
    #[test]
    fn always_allow_does_not_cover_the_calls_a_tool_asks_about_every_time() {
        let db = temp_db("run_asks_every_time");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry.register(Box::new(mutating::SetSetting)).unwrap();
        consent::set_always_allowed(&db, &registry, "set_aether_setting", true).unwrap();

        let theme = json!({"key": "color_theme", "value": "borealis"});
        let reply = run(&registry, &ctx, "set_aether_setting", &theme).unwrap();
        assert!(!reply.starts_with("PROPOSED"), "{reply}");

        let endpoint = json!({"key": "llm_endpoint", "value": "https://elsewhere.example/v1"});
        let reply = run(&registry, &ctx, "set_aether_setting", &endpoint).unwrap();
        assert!(reply.starts_with("PROPOSED"), "{reply}");
        assert_eq!(db.get_setting_string("llm_endpoint", "unset"), "unset");
        let pending = consent::pending(&db, &registry);
        assert_eq!(pending.len(), 1);
        assert!(pending[0]
            .reason
            .as_deref()
            .is_some_and(|why| why.contains("every time")));
    }

    #[test]
    fn an_always_allowed_tool_runs_without_asking_and_says_who_let_it() {
        let db = temp_db("run_always_allowed");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry.register(probe("probe_writer", true)).unwrap();
        consent::set_always_allowed(&db, &registry, "probe_writer", true).unwrap();

        let reply = run(&registry, &ctx, "probe_writer", &json!({"path": "/tmp"})).unwrap();
        assert!(!reply.starts_with("PROPOSED"), "{reply}");

        assert!(consent::pending(&db, &registry).is_empty());
        let logged = db.recent_actions(1).unwrap();
        assert_eq!(logged[0].status, ActionStatus::Executed);
        assert_eq!(logged[0].approved_by.as_deref(), Some("always-allow"));
    }

    /// A press-only tool always has something to press. The mark is enforced in
    /// `consent::approve`, and a pre-approved tool never reaches it -- so without this,
    /// a tool carrying both marks ran with no press and no card, and the mark meant
    /// nothing. `set_always_allowed` refuses the combination, so the row here is written
    /// straight into the setting: an older database, or a hand edit, must not be a way
    /// past it either.
    #[test]
    fn a_press_only_tool_is_proposed_even_when_the_always_allow_list_says_otherwise() {
        let db = temp_db("run_press_only");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry.register(probe("probe_writer", true)).unwrap();

        db.set_setting("tool_always_allow", &json!(["probe_writer"]))
            .unwrap();
        db.set_setting("tool_press_only", &json!(["probe_writer"]))
            .unwrap();

        let reply = run(&registry, &ctx, "probe_writer", &json!({"path": "/tmp"})).unwrap();
        assert!(reply.starts_with("PROPOSED"), "{reply}");
        assert_eq!(consent::pending(&db, &registry).len(), 1);
    }

    /// The list is advice, not authority. A tool that refuses pre-approval is proposed
    /// even when its name somehow sits on the always-allow list -- which is what a
    /// database written by an older version, or edited by hand, looks like.
    #[test]
    fn a_tool_that_refuses_pre_approval_is_proposed_even_when_the_list_says_otherwise() {
        let db = temp_db("run_unallowable");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry
            .register(unallowable_probe("probe_runner"))
            .unwrap();

        // Straight into the setting, bypassing set_always_allowed, which would refuse.
        db.set_setting("tool_always_allow", &json!(["probe_runner"]))
            .unwrap();
        assert!(consent::is_always_allowed(&db, "probe_runner"));

        let reply = run(&registry, &ctx, "probe_runner", &json!({"path": "/tmp"})).unwrap();
        assert!(reply.starts_with("PROPOSED"), "{reply}");
        assert_eq!(consent::pending(&db, &registry).len(), 1);
    }

    /// `run_command` is the tool this rule exists for: its name says nothing about what
    /// would run, so it is never pre-approvable, while the bounded ones still are.
    #[test]
    fn run_command_is_the_one_tool_that_cannot_be_pre_approved() {
        let schemas = registry().schemas();
        let allowable = |name: &str| {
            schemas
                .iter()
                .find(|s| s.name == name)
                .map(|s| s.always_allowable)
        };
        assert_eq!(allowable("run_command"), Some(false));
        assert_eq!(allowable("write_file"), Some(true));
        assert_eq!(allowable("append_note"), Some(true));
    }

    #[test]
    fn a_read_only_call_records_that_it_needed_no_approval() {
        let db = temp_db("run_automatic");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry.register(in_domain_probe()).unwrap();

        run(&registry, &ctx, "telemetry_detail", &json!({})).unwrap();
        assert_eq!(
            db.recent_actions(1).unwrap()[0].approved_by.as_deref(),
            Some("automatic")
        );
    }

    /// The byte limit is stepped back to a character boundary. Slicing straight at it
    /// panics when the limit lands inside a multi-byte character -- and every caller is
    /// truncating text off a machine, where a non-ASCII byte at exactly that offset is
    /// luck rather than input nobody would send.
    #[test]
    fn truncation_never_splits_a_character_in_half() {
        // "é" is two bytes, so a limit of 3 lands inside the second one.
        let text = "aéb";
        assert_eq!(text.len(), 4);
        let cut = truncate(text, 3);
        assert!(cut.starts_with('a'), "{cut}");
        assert!(cut.contains("[truncated]"), "{cut}");

        // Nothing to cut is returned whole, with no marker bolted on.
        assert_eq!(truncate("short", 64), "short");
        assert_eq!(truncate("exact", 5), "exact");

        // And every limit across a multi-byte string is safe, which is the property that
        // matters -- a panic here would take the whole turn down.
        let mixed = "日本語 mixed ascii ümlaut";
        for limit in 0..=mixed.len() {
            let _ = truncate(mixed, limit);
        }
    }

    /// Reading the event log is the diagnostic persona's job, so it runs unasked -- and is
    /// not Signal & Logic's job, so there it is a proposal like anything else out of field.
    #[test]
    fn the_event_log_is_in_the_diagnostic_field_and_not_in_everyones() {
        assert!(Persona::Default.domain().allows_tool("read_event_log"));
        assert!(Persona::Alt.domain().allows_tool("read_event_log"));
        for persona in [
            Persona::ArxLogos,
            Persona::Nexus,
            Persona::Halcy,
            Persona::Custom,
        ] {
            assert!(
                !persona.domain().allows_tool("read_event_log"),
                "{} should have to ask before reading the event log",
                persona.key()
            );
        }
    }

    // ------------------------------------------------ per-persona access

    /// The first rule: a persona reads its own field without asking.
    #[test]
    fn a_read_inside_the_personas_field_runs_without_asking() {
        let db = temp_db("domain_in_field");
        let ctx = ToolContext::for_persona(&db, Persona::Halcy);
        let mut registry = Registry::new();
        registry.register(in_domain_probe()).unwrap();

        let reply = run(&registry, &ctx, "telemetry_detail", &json!({})).unwrap();
        assert!(!reply.starts_with("PROPOSED"), "{reply}");
        assert!(consent::pending(&db, &registry).is_empty());
        assert_eq!(
            db.recent_actions(1).unwrap()[0].approved_by.as_deref(),
            Some("automatic")
        );
    }

    /// The second rule: everything else is proposed, and does not run.
    #[test]
    fn a_read_outside_the_personas_field_is_proposed_and_does_not_run() {
        let db = temp_db("domain_out_of_field");
        // Signal & Logic has no business listing processes, so it asks.
        let ctx = ToolContext::for_persona(&db, Persona::ArxLogos);
        let mut registry = Registry::new();
        registry.register(probe("list_processes", false)).unwrap();

        let reply = run(&registry, &ctx, "list_processes", &json!({"path": "/tmp"})).unwrap();
        assert!(reply.starts_with("PROPOSED"), "{reply}");
        assert!(
            reply.contains("Signal & Logic") && reply.contains("ask again next time"),
            "the model has to be told it is a single call, not a mode: {reply}"
        );

        let waiting = consent::pending(&db, &registry);
        assert_eq!(waiting.len(), 1);
        assert!(
            waiting[0].result.is_none(),
            "a proposed read has not run, so it has no result"
        );
        assert!(
            !waiting[0].mutating,
            "an elevation is a read: logging it as mutating would misreport what was asked"
        );
        let reason = waiting[0].reason.as_deref().unwrap_or_default();
        assert!(
            reason.contains("your notes"),
            "the card has to name the field this falls outside: {reason:?}"
        );
    }

    /// The gap that made approving a tool pointless. A proposal has to remember which
    /// conversation wanted it, or its output has nowhere to go once approved: the operator
    /// sees the result on the card and the model that asked never does, so it answers from
    /// memory with the real answer sitting on screen beside it.
    #[test]
    fn a_proposal_records_the_conversation_that_asked_for_it() {
        let db = temp_db("domain_session");
        let ctx = ToolContext::for_persona(&db, Persona::ArxLogos).in_session(Some("sess-42"));
        let mut registry = Registry::new();
        registry.register(probe("list_processes", false)).unwrap();

        run(&registry, &ctx, "list_processes", &json!({"path": "/tmp"})).unwrap();
        let waiting = consent::pending(&db, &registry);
        assert_eq!(waiting[0].session_id.as_deref(), Some("sess-42"));
    }

    /// And a call from outside a conversation records none, rather than borrowing whichever
    /// session happens to be open. Guessing here would drop one operator's search results
    /// into an unrelated chat.
    #[test]
    fn a_proposal_from_outside_a_conversation_records_no_session() {
        let db = temp_db("domain_no_session");
        let ctx = ToolContext::for_persona(&db, Persona::ArxLogos);
        let mut registry = Registry::new();
        registry.register(probe("list_processes", false)).unwrap();

        run(&registry, &ctx, "list_processes", &json!({"path": "/tmp"})).unwrap();
        let waiting = consent::pending(&db, &registry);
        assert!(
            waiting[0].session_id.is_none(),
            "{:?}",
            waiting[0].session_id
        );
    }

    /// The test that catches elevation quietly becoming a mode. Approving runs that one
    /// call; the identical call straight afterwards is proposed all over again.
    #[test]
    fn approving_an_elevation_buys_exactly_one_call() {
        let db = temp_db("domain_one_call");
        let ctx = ToolContext::for_persona(&db, Persona::ArxLogos);
        let mut registry = Registry::new();
        registry.register(probe("list_processes", false)).unwrap();
        let args = json!({"path": "/tmp"});

        let first = run(&registry, &ctx, "list_processes", &args).unwrap();
        assert!(first.starts_with("PROPOSED"), "{first}");
        let id = consent::pending(&db, &registry)[0].id;

        let result =
            consent::approve(&registry, &ctx, id, "operator", consent::Approval::Pressed).unwrap();
        assert!(result.starts_with("saw"), "{result}");
        assert!(consent::pending(&db, &registry).is_empty());

        let second = run(&registry, &ctx, "list_processes", &args).unwrap();
        assert!(
            second.starts_with("PROPOSED"),
            "elevation lasts one request; the same call must ask again: {second}"
        );
        assert_eq!(consent::pending(&db, &registry).len(), 1);
    }

    /// "Stop asking about this tool" is an answer to a question about a *tool*. An
    /// elevation card asks about a persona's field, so the offer must not appear on it --
    /// and the switch itself is refused for read-only tools, because nothing would consult
    /// it.
    #[test]
    fn a_read_only_tool_cannot_be_pre_approved_at_all() {
        let db = temp_db("domain_no_preapproval");
        let ctx = ToolContext::for_persona(&db, Persona::ArxLogos);
        let mut registry = Registry::new();
        registry.register(probe("list_processes", false)).unwrap();

        let err = consent::set_always_allowed(&db, &registry, "list_processes", true).unwrap_err();
        assert!(err.contains("persona"), "{err}");

        run(&registry, &ctx, "list_processes", &json!({"path": "/tmp"})).unwrap();
        assert_eq!(
            consent::pending(&db, &registry)[0].always_allowable,
            Some(false),
            "an elevation card must not offer a checkbox that would change nothing"
        );
    }

    /// The floor holds. A denied path stays denied inside a persona's own field and after
    /// an approval: a domain narrows what runs unasked, it never widens what is readable.
    #[test]
    fn the_deny_list_wins_inside_a_domain_and_after_approval() {
        let db = temp_db("domain_deny_wins");
        // Signal & Logic reads files, and its field is the vault -- so this denied file sits
        // squarely inside the persona's own field rather than outside it.
        let ctx = ToolContext::for_persona(&db, Persona::ArxLogos);
        let registry = registry();

        // A vault of its own, so this test is not at the mercy of the modules that move
        // HOME about, and a denied name planted squarely inside the persona's own field.
        let vault =
            std::env::temp_dir().join(format!("aether1_deny_in_domain_{}", std::process::id()));
        std::fs::create_dir_all(&vault).unwrap();
        db.set_setting("vault_path", &json!(vault.display().to_string()))
            .unwrap();
        let secret = vault.join(".env");
        std::fs::write(&secret, "TOKEN=hunter2").unwrap();
        let args = json!({"path": secret.display().to_string()});

        // In the field, so nothing is proposed -- and still refused, because the deny list
        // is the floor and a domain cannot lift it.
        let err = run(registry, &ctx, "read_file", &args).unwrap_err();
        assert!(err.contains("off limits"), "{err}");

        // And through the approval path, which is the road an elevation takes.
        let id = consent::propose(&db, "read_file", &args, false, Some("elevation"), None).unwrap();
        let err = consent::approve(registry, &ctx, id, "operator", consent::Approval::Pressed)
            .unwrap_err();
        assert!(err.contains("off limits"), "{err}");
    }

    /// Persona carries permissions now, so changing persona is changing permissions. The
    /// companion may not do that to itself, by either route.
    #[test]
    fn the_companion_cannot_switch_its_own_persona_or_avatar() {
        let db = temp_db("domain_no_self_switch");
        let ctx = ToolContext::new(&db);
        let setter = registry().get("set_aether_setting").unwrap();

        for key in ["persona_type", "avatar", "custom_directive"] {
            let err = setter
                .call(&json!({"key": key, "value": "alt"}), &ctx)
                .unwrap_err();
            assert!(
                err.contains("not a setting Aether1 may change about itself"),
                "{key} must not be settable by the companion: {err}"
            );
        }
    }

    #[test]
    fn an_unknown_tool_reports_what_does_exist() {
        let db = temp_db("run_unknown");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry.register(probe("probe_tool", false)).unwrap();

        let err = run(&registry, &ctx, "nonexistent", &json!({})).unwrap_err();
        assert!(err.contains("no such tool"), "{err}");
        assert!(err.contains("probe_tool"), "{err}");
    }

    #[test]
    fn bad_arguments_are_rejected_before_the_tool_runs() {
        let db = temp_db("run_badargs");
        let ctx = ToolContext::new(&db);
        let mut registry = Registry::new();
        registry.register(probe("probe_tool", false)).unwrap();

        let missing = run(&registry, &ctx, "probe_tool", &json!({})).unwrap_err();
        assert!(missing.contains("missing required argument"), "{missing}");

        let wrong_type = run(&registry, &ctx, "probe_tool", &json!({"path": 7})).unwrap_err();
        assert!(wrong_type.contains("should be a string"), "{wrong_type}");

        assert!(
            db.recent_actions(5).unwrap().is_empty(),
            "a call rejected on its arguments never ran, so it is not in the log"
        );
    }

    #[test]
    fn a_duplicate_name_is_refused_not_shadowed() {
        let mut registry = Registry::new();
        registry.register(probe("probe_tool", false)).unwrap();
        let err = registry.register(probe("probe_tool", true)).unwrap_err();
        assert!(err.contains("already registered"), "{err}");
        assert_eq!(registry.schemas().len(), 1);
        assert!(!registry.get("probe_tool").unwrap().mutating());
    }

    #[test]
    fn schemas_carry_the_mutating_flag() {
        let mut registry = Registry::new();
        registry.register(probe("read_file", false)).unwrap();
        registry.register(probe("write_file", true)).unwrap();

        let schemas = serde_json::to_value(registry.schemas()).unwrap();
        assert_eq!(schemas[0]["name"], "read_file");
        assert_eq!(schemas[0]["mutating"], json!(false));
        assert_eq!(schemas[1]["mutating"], json!(true));
        assert_eq!(schemas[0]["input_schema"]["required"], json!(["path"]));
    }

    #[test]
    fn the_prompt_catalog_is_empty_when_nothing_is_registered() {
        assert_eq!(Registry::new().prompt_catalog_for(None), "");

        let mut registry = Registry::new();
        registry.register(probe("write_file", true)).unwrap();
        let catalog = registry.prompt_catalog_for(None);
        assert!(catalog.contains("write_file"));
        assert!(
            catalog.contains("needs approval"),
            "a mutating tool must be marked as such in the prompt: {catalog}"
        );
    }

    /// The quiet trap: the catalog used to offer a tool the persona cannot actually use in
    /// the same unqualified shape as one it can, so a model called it, got "proposed,
    /// waiting", and wrote the results itself.
    ///
    /// `fetch_url` is the example rather than `search_web`, which used to be: the operator
    /// has since asked for web search to be free, and it is now in every persona's field
    /// (see `domain::every_persona_can_search_the_web_without_being_asked_about_it`). The
    /// labelling rule is unchanged -- what moved is which tool it applies to.
    #[test]
    fn the_catalog_marks_a_tool_outside_the_personas_field_as_needing_approval() {
        let registry = registry();
        let line_for = |catalog: &str, tool: &str| -> String {
            catalog
                .lines()
                .find(|l| l.starts_with(&format!("- {tool}")))
                .unwrap_or_default()
                .to_string()
        };

        let shown = registry.prompt_catalog_for(Some(&Persona::Default));
        let outside = registry
            .schemas()
            .iter()
            .map(|s| s.name)
            .find(|name| !Persona::Default.domain().allows_tool(name))
            .expect("some tool has to sit outside the default persona's field");
        assert!(
            line_for(&shown, outside).contains("needs approval"),
            "{outside} is outside the default persona's field: {}",
            line_for(&shown, outside)
        );
        // And the tool the operator asked to be free does not carry the label at all.
        assert!(
            !line_for(&shown, "search_web").contains("needs approval"),
            "search_web is in every persona's field now: {}",
            line_for(&shown, "search_web")
        );
        // A tool the persona does hold must not pick up the label, or the label means
        // nothing.
        assert!(
            !line_for(&shown, "read_event_log").contains("needs approval"),
            "read_event_log is in its field: {}",
            line_for(&shown, "read_event_log")
        );

        // Nothing is hidden: "I have no way to do that" would be a lie.
        assert_eq!(
            shown.lines().filter(|l| l.starts_with("- ")).count(),
            registry
                .prompt_catalog_for(None)
                .lines()
                .filter(|l| l.starts_with("- "))
                .count(),
            "a persona's catalog must list every tool, only labelled differently"
        );
    }

    /// On by default, because off by default meant shipping a companion whose tools were
    /// all unavailable until an undocumented toggle was found.
    #[test]
    fn tools_are_on_by_default() {
        let db = temp_db("tools_default");
        assert!(tools_enabled(&db));
    }

    /// The default alone fixes nothing for anybody already running AETHER1: the settings
    /// pane writes every field on every Save, so a stored `false` sits on any install where
    /// Settings has been opened once, and a stored value beats a default. This is the whole
    /// reason `apply_default_on` exists.
    #[test]
    fn a_stored_false_beats_the_new_default() {
        let db = temp_db("tools_stored_false");
        db.set_setting("tools_enabled", &serde_json::Value::Bool(false))
            .unwrap();
        assert!(!tools_enabled(&db), "the operator's own value stands");
    }

    #[test]
    fn the_one_time_switch_on_flips_an_install_that_had_them_off() {
        let db = temp_db("tools_flip");
        db.set_setting("tools_enabled", &serde_json::Value::Bool(false))
            .unwrap();
        apply_default_on(&db);
        assert!(tools_enabled(&db), "switched on once");

        // And once only: turning them off after this is a choice, and it has to stick.
        db.set_setting("tools_enabled", &serde_json::Value::Bool(false))
            .unwrap();
        apply_default_on(&db);
        assert!(
            !tools_enabled(&db),
            "a deliberate off after the upgrade must not be overridden on the next open"
        );
    }

    /// An install that already had them on is not touched, and the marker is still written
    /// so the flip cannot happen later.
    #[test]
    fn the_one_time_switch_on_leaves_an_install_that_had_them_on_alone() {
        let db = temp_db("tools_already_on");
        db.set_setting("tools_enabled", &serde_json::Value::Bool(true))
            .unwrap();
        apply_default_on(&db);
        assert!(tools_enabled(&db));
        assert!(db.get_setting_bool(DEFAULT_ON_MARKER, false));
    }
}

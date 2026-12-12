//! A separate coding conversation backed by the installed coding model.
//!
//! It shares neither persona nor history with the companion. It does have its own bounded
//! repository tools: reads and read-only GitHub access, plus workspace-scoped file edits and
//! sandboxed commands when the corresponding permissions are enabled. `code_tools` and
//! `code_workspace` enforce those capabilities on every call; prompt wording is not the
//! boundary.
//!
//! Replies can also contain shell commands. `commands_in` turns those into buttons that type
//! into the operator's terminal without pressing Return. This terminal hand-off is separate
//! from the model's `run` tool, which executes only inside the configured project boundary.
//! Neither path can press keys or read terminal output. The Agent Browser uses this same
//! coding-model and permission path with backend-defined task profiles.

use serde::Serialize;

use crate::code_tools;
use crate::llm::providers::{self, ChatContext, Sink};
use crate::llm::{MemoryDb, Message};
use crate::model_scanner::LocalApi;
use crate::tools::{protocol, sources};

/// The conversation this panel keeps, apart from the companion's own sessions.
///
/// A session id rather than a table of its own: `MemoryDb` already stores messages by
/// session, the history list already derives itself from what has been said, and a second
/// storage shape for the same thing would be two things to migrate later.
pub const SESSION_ID: &str = "aether-code";

/// How many past turns go back to the model.
///
/// Shorter than the companion's, deliberately. A coding model at the sizes this machine can
/// run is holding a file in its head as well as the conversation, and the turn that matters
/// is nearly always the last one; six keeps the thread of a follow-up without spending the
/// context window on a question from twenty minutes ago.
const HISTORY_TURNS: u32 = 6;

/// The most commands offered from one reply.
///
/// A model that answers a question with a forty-line install script is not producing forty
/// things to press; it is producing a script, which belongs in a file. The cap keeps the
/// reply readable and is a deliberate ceiling on how much a single answer can put in front
/// of the operator to run.
const MAX_COMMANDS: usize = 10;

/// How many times one question may go round the look-then-answer loop.
///
/// Three, against the companion's larger budget, because the models this panel talks to are
/// the ones that fit on the operator's own graphics card. A small model that has not reached
/// an answer in three rounds is usually looping on a file it cannot find, and a fourth round
/// spends the context window confirming that.
const MAX_TOOL_ROUNDS: usize = 3;

/// The budget once it can edit and run. Enough for a real loop -- read, change, build, read
/// the failure, change again, build again -- and short enough that a model going in circles
/// stops within one cup of tea rather than overnight.
const ACTING_TOOL_ROUNDS: usize = 25;

/// How many times a turn may ask for a tool in a form that cannot be read, or write a tool
/// result it never asked for, before the turn stops and says so.
///
/// The companion's number, for the companion's reason (`llm::MAX_MALFORMED_RETRIES`): a
/// model that cannot produce the block in three attempts will not in ten, and every retry
/// here is a round of somebody waiting on their own graphics card.
const MAX_MALFORMED_RETRIES: usize = 2;

/// How many times an answer that looked something up and cited none of it is sent back to
/// be written again with its sources. Once, as the companion does (`llm::MAX_UNCITED_RETRIES`):
/// a model that leaves its sources out twice will not put them in on the third try, and the
/// second answer is shown with a line under it saying what it rests on.
const MAX_UNCITED_RETRIES: usize = 1;

/// What the citation rule means in this panel, on top of the companion's own wording of it.
///
/// The rule is the operator's: "I never want an answer invented. It must always be cited
/// facts." Here the facts are what a file says, what a command printed and what GitHub
/// returned, and the part that is not a claim is the code being written -- which the audit
/// leaves alone anyway, because code is never read for citations.
const CODE_CITATION_NOTE: &str = "In this panel your sources are the files you read, what \
     commands printed, what GitHub returned and the house rules below. When you say what a \
     file contains, what a build or test did, or what a repository has, put the number of \
     the result that showed it straight after, like [3]. Code you write and the changes you \
     suggest are not claims and need no number; what you say the existing code does is a \
     claim and does.";

/// A language tag on a fenced block that means "this is for a shell".
///
/// `console` and `shell-session` are included because that is what a model trained on
/// documentation writes when it is showing a transcript, and excluded from nothing else:
/// the `$ ` those carry is stripped below.
const SHELL_TAGS: &[&str] = &[
    "bash",
    "sh",
    "shell",
    "zsh",
    "fish",
    "console",
    "shell-session",
    "terminal",
];

/// A reply from the coding model, and what of it can be run.
#[derive(Debug, Clone, Serialize)]
pub struct CodeReply {
    pub text: String,
    /// The shell commands in it, in the order they were written, each one a single line
    /// that the terminal button types verbatim.
    pub commands: Vec<String>,
    /// What the reply cites, by number, in the shape the companion's answers carry them
    /// (`sources::to_json`), so the panel can link each `[n]` to what it was.
    pub sources: serde_json::Value,
    /// The model that answered, and why it was not the one the task's kind earmarked when it
    /// was not. Filled in by the caller, which is where the choice is made.
    pub model: String,
    pub model_note: Option<String>,
}

/// What the coding model is told it is, before anything the operator says.
///
/// The house rules go in wholesale -- they are the same ones `aether1 code conventions`
/// writes to an `AGENTS.md`, and the whole reason that file exists is that a local model
/// writes like the repository only when the repository's habits are in front of it.
///
/// The paragraph about commands is not decoration. `commands_in` turns each line of a shell
/// block into a button, so a model that answers with a wall of prose containing a command
/// mid-sentence produces a reply with nothing to press. Saying how to format it is cheaper
/// and more reliable than a parser clever enough not to need it.
pub fn system_prompt(db: &MemoryDb, os: &str, model: &str) -> String {
    let base = format!(
        "You are the coding assistant inside AETHER1, a companion HUD running on {os}. You \
         are {model}, running locally on this machine. The person you are talking to is the \
         operator of that machine, working on their own code.\n\n\
         Answer the question asked. Prefer a short answer with the code in it to a long one \
         about the code. If you do not know, say so -- a guess that looks like an answer \
         costs more than an admission.\n\n\
         When a project folder is set, check its AGENTS.md before changing code and follow \
         its repository-specific instructions. For GitHub work, use the gh tool's read-only \
         commands and include --repo OWNER/REPO when the target is not the selected local \
         checkout. When asked to review, explain, or change a named repository, inspect it \
         before answering: use the selected workspace tools for a local project, or search \
         GitHub for an unqualified repository name and read its README and relevant source. \
         Do not ask the operator to paste code until these tools have been tried or a specific \
         permission/access error prevents inspection. Distinguish remote source from the local \
         working tree.\n\n\
         When the next step is something to run, put it in a fenced block tagged `bash`, \
         one command per line, with no prompt marker and no line continuations. Each line \
         becomes a button that types that command into the operator's terminal, so a line \
         that is really two commands, or half of one, is a button that does the wrong \
         thing. Explanations go outside the block, never as a trailing comment inside it."
    );

    let capabilities = if code_tools::any_granted(db) {
        tool_instructions(db, &code_tools::catalog(db))
    } else {
        // Every permission off. The old sentence, which was true of the whole panel before
        // there were any tools and is true again whenever the operator says so.
        "\n\nYou cannot run anything, read the operator's files, or see their terminal. Do \
         not claim to have done either; ask for what you need pasted in."
            .to_string()
    };

    format!(
        "{base}{capabilities}\n\n{rule} {CODE_CITATION_NOTE}\n\nThe house rules of the codebase you are helping with:\n\n{conventions}",
        rule = sources::CITATION_RULE,
        conventions = crate::code_setup::conventions()
    )
}

/// How the model asks to look at something, and the one paragraph that keeps it honest
/// about what looking is.
///
/// The text protocol rather than a provider's native tool format, for both shapes this
/// panel talks to. The models here are whatever fits on the operator's machine, native
/// tool support among them is uneven, and a fenced block is something every one of them can
/// produce. `code_tools::call` is the only thing that acts on what comes back, so a model
/// that invents a tool gets a refusal rather than an effect.
fn tool_instructions(db: &MemoryDb, catalog: &[&'static str]) -> String {
    let tools: Vec<String> = catalog.iter().map(|line| format!("- {line}")).collect();

    // The closing paragraph is the one part of these instructions that is not the same
    // every time, because what it says has to be *true*: with both changing grants off
    // this panel still cannot alter anything, and telling a model otherwise is how it ends
    // up claiming to have edited a file it never touched.
    let can_edit = crate::code_perms::granted(db, crate::code_perms::Grant::Edit);
    let can_run = crate::code_perms::granted(db, crate::code_perms::Grant::Run);
    let acting = if can_edit || can_run {
        let where_it_works = match crate::code_workspace::root(db) {
            Ok(root) => format!(
                "The project folder is {}. Paths you give are relative to it.",
                root.display()
            ),
            Err(_) => "No project folder is set yet, so file changes and commands will refuse \
                       until the operator sets one. Tell them that is what you need."
                .to_string(),
        };
        let mut available = Vec::new();
        if can_edit {
            available.push("You can edit or create files, but only inside the project folder.");
        } else {
            available.push("You cannot edit files because Edit is disabled.");
        }
        if can_run {
            available
                .push("You can run commands using the listed run tool and its sandbox policy.");
        } else {
            available.push("You cannot run commands because Run is disabled; provide commands as bash suggestions instead.");
        }
        format!(
            "\n         - {}\n\
             - {}\n\
             - {where_it_works}\n\
             - Work the way a developer does: inspect the existing code and diff, make \
             focused edits when Edit is enabled, and run relevant checks only when Run is \
             enabled. Read the result before deciding the change is complete.\n\
             - Anything outside that folder, and anything that leaves this machine -- \
             pushing, installing system packages, changing settings -- remains unavailable \
             to these tools. Put a suggested command in a ```bash block for the operator. \
             Never claim an edit or check that did not happen.",
            available[0], available[1],
        )
    } else {
        "\n         - Everything above only reads. Nothing you can call changes a file, a \
         repository, a setting or a process, and asking for one that does will be \
         refused.\n\
         - So when the next step would change something -- editing, committing, merging, \
         installing, running a build -- write the command in a ```bash block instead. It \
         becomes a button that types the command into the operator's terminal, and they \
         press Return. That is the only way anything on this machine changes."
            .to_string()
    };

    format!(
        "\n\n[WHAT YOU CAN LOOK AT]\n\
         You can look at things on this machine by calling a tool:\n\n{tools}\n\n\
         To call one, emit a fenced block tagged `tool` containing JSON, and stop:\n\
         ```tool\n\
         {{\"tool\": \"read_file\", \"arguments\": {{\"path\": \"/home/you/project/src/main.rs\"}}}}\n\
         ```\n\n\
         Rules:\n\
         - The results come back as [TOOL RESULTS]. Then answer the operator normally.\n\
         - Call a tool only when you need what it returns. Most questions need none.\n\
         - Never invent a tool or an argument that isn't listed above.\n\
         - Never claim you looked at something you did not call a tool for.{acting}",
        tools = tools.join("\n")
    )
}

/// Whether this panel may change anything at all right now.
pub fn can_act(db: &MemoryDb) -> bool {
    crate::code_perms::granted(db, crate::code_perms::Grant::Edit)
        || crate::code_perms::granted(db, crate::code_perms::Grant::Run)
}

/// How many rounds this question gets.
///
/// Three was right while every tool was a read: a small model that has not answered after
/// looking three times is looping on a file it cannot find, and a fourth round spends the
/// context window confirming that. An edit-and-test loop is a different shape -- read,
/// change, build, read the error, change again -- and three rounds cannot reach the end of
/// one. So the budget follows the capability rather than being one number for both.
fn max_rounds(db: &MemoryDb) -> usize {
    if can_act(db) {
        ACTING_TOOL_ROUNDS
    } else {
        MAX_TOOL_ROUNDS
    }
}

/// The shell commands in a reply, in order, ready to be typed one at a time.
///
/// A pure function of the text for the reason every decision in this project is: the case
/// that matters -- a model writing a block one careless way -- is reproducible in a test
/// and not reproducible against a live model.
///
/// **One line, one command, and never a newline.** A multi-line block is several buttons
/// rather than one, because the button types the text and stops: a paste carrying its own
/// newlines would run every line but the last the moment it landed, which is exactly the
/// thing the operator's Return key is supposed to decide.
pub fn commands_in(markdown: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut in_block = false;
    let mut block_is_shell = false;

    for line in markdown.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            if in_block {
                in_block = false;
                block_is_shell = false;
            } else {
                in_block = true;
                // Split on whitespace so ```bash title="x" is still a shell block, and
                // lowercase because a model writes ```Bash often enough to matter.
                let tag = rest.split_whitespace().next().unwrap_or("").to_lowercase();
                block_is_shell = SHELL_TAGS.contains(&tag.as_str());
            }
            continue;
        }
        if !in_block || !block_is_shell {
            continue;
        }
        if let Some(command) = command_on(line) {
            // A model asked twice in one reply to `cd` somewhere repeats itself, and two
            // identical buttons are a worse answer than one.
            if !found.iter().any(|have| have == &command) {
                found.push(command);
            }
            if found.len() == MAX_COMMANDS {
                break;
            }
        }
    }

    found
}

/// One line of a shell block, as something to type -- or nothing, when it is not.
///
/// The three cases that are not commands and look like them: a blank line, a comment, and
/// the `$` or `#` a transcript puts in front of the command to show it is a prompt. The
/// last one is the dangerous one to get wrong: typing `$ ls` runs neither `ls` nor an
/// error worth reading.
fn command_on(line: &str) -> Option<String> {
    let mut text = line.trim();
    if text.is_empty() {
        return None;
    }

    // A transcript's prompt marker. `#` is only a prompt when a space follows, otherwise it
    // is a comment -- and `#!` never is either.
    for marker in ["$ ", "> "] {
        if let Some(rest) = text.strip_prefix(marker) {
            text = rest.trim_start();
            break;
        }
    }

    if text.starts_with('#') || text.is_empty() {
        return None;
    }

    // A line that ends in a backslash is half a command. Typing it alone leaves the shell
    // waiting at a continuation prompt, which reads as the terminal having hung.
    if text.ends_with('\\') {
        return None;
    }

    Some(text.to_string())
}

/// Asks the coding model in one conversation, streaming the reply as it arrives.
///
/// The endpoint, the API shape and the model all come from the caller rather than from a
/// setting, because they are the ones `code_setup::advise` already worked out -- the server
/// that answered and the best coding model on it, which is not the model the companion is
/// configured to use and must not be confused with it.
///
/// `session_id` used to have a wrapper over it that passed `SESSION_ID`, from when the panel
/// had one conversation and only the Agent Browser needed its own. `code_tasks` now gives
/// every question a task to belong to, and the wrapper went with it: a caller that has not
/// said which conversation it means is a caller that has not decided.
#[allow(clippy::too_many_arguments)]
pub fn ask_in_session(
    db: &MemoryDb,
    endpoint: &str,
    api: LocalApi,
    model: &str,
    os: &str,
    prompt: &str,
    sink: Sink,
    session_id: &str,
) -> Result<CodeReply, String> {
    let mut history = db
        .get_messages(session_id, HISTORY_TURNS)
        .unwrap_or_default();

    /* The citation record for this turn: what the prompt itself carries is numbered first,
    and every result a tool returns is numbered as it comes back. The same record, audit and
    rule as the companion's answers (#337), because the operator's rule was about Aether1's
    answers, not one panel's: "I never want an answer invented. It must always be cited
    facts." */
    sources::begin();
    sources::add(
        sources::Kind::Live,
        &format!("This machine runs {os}, and the coding model answering is {model}"),
        None,
    );
    sources::add(
        sources::Kind::Tool,
        "The house rules of the codebase, in your instructions",
        None,
    );
    sources::mark_baseline();
    let system = format!(
        "{}{}",
        system_prompt(db, os, model),
        sources::prompt_block()
    );
    /* What the conversation already vouches for, for the link audit: every link the operator
    typed, and from each earlier answer only what it cited. See `sources::vouched`. */
    let operator_text = history
        .iter()
        .map(|m| sources::vouched(&m.sender, &m.text))
        .chain(std::iter::once(prompt.to_string()))
        .collect::<Vec<_>>()
        .join("\n");

    // What the operator sees and what is stored: the reply with the tool calls taken out,
    // and a trace line where each one happened.
    let mut visible = String::new();
    let mut current_prompt = prompt.to_string();

    /* The four ways this loop ends without an answer, each of which used to end it in
    silence. The companion's loop has named all of them since the operator read invented
    Grand Prix podiums three builds running; this one was written later, from the plain
    `parse_calls`, and inherited none of it. Driving it on 2026-11-16 showed what that
    looks like from the chair: a reply that stops after three `read_file` lines, a reply
    that is the words "Let me look." and nothing else, and -- the one that matters -- a
    `[TOOL RESULTS]` block quoting a `main.py` that said `os.system('rm -rf /')` when the
    file on disk said `print('hello')`, shown as the answer with nothing beside it. */
    let rounds = max_rounds(db);
    let mut settled = false;
    let mut retries = 0usize;
    let mut last_asked: Option<String> = None;
    let mut repeats = 0usize;
    let mut uncited_retries = 0usize;

    for round_index in 0..rounds {
        // Where this round's text starts, so a round that forged a result can come back off
        // the end. The panel paints from the returned text, so dropping it here drops it
        // there; `aether1 code ask` has already printed it and says so instead.
        let visible_before = visible.len();
        let ctx = ChatContext {
            system_prompt: &system,
            history: &history,
            prompt: &current_prompt,
            images: &[],
            agent_name: "AETHER CODE",
            // The text protocol, on both shapes. Nothing is passed as a provider tool
            // definition: see `tool_instructions`.
            tools: &[],
            exchanges: &[],
            /* Off, so no `think` field is sent and the coding model keeps whatever it does
            by default. The relay below still splits: the panel is for writing code, and a
            `<think>` block in it is the same problem it was in chat -- except that here it
            also goes past the parser. The thinking is dropped rather than shown,
            because this panel has nowhere to show it. */
            reasoning: providers::Reasoning::Off,
        };

        /* The audit's verdicts, applied on the way to the screen as well as to the returned
        text. An address no source gave is held until it is whole and then replaced. And a
        round that could still be sent back for citing nothing it looked up is held
        entirely until it cites a source, so an answer that never cites is not shown
        before it is judged. */
        let mut holding = sources::looked_anything_up()
            && uncited_retries < MAX_UNCITED_RETRIES
            && round_index + 1 < rounds;
        let mut held = String::new();
        let mut links = sources::LinkGate::new(&operator_text);
        let mut filter = ToolFenceFilter::new();
        let completion = {
            let mut round_sink = |delta: &str| {
                let shown = filter.push(delta);
                if shown.is_empty() {
                    return;
                }
                visible.push_str(&shown);
                let out = links.push(&shown);
                if out.is_empty() {
                    return;
                }
                if holding {
                    held.push_str(&out);
                    if sources::cites_a_source(&held) {
                        sink(&held);
                        held.clear();
                        holding = false;
                    }
                } else {
                    sink(&out);
                }
            };
            let mut discard = |_: &str| {};
            let mut relay = providers::Relay::new(&mut round_sink, &mut discard, false);
            match api {
                LocalApi::Native => providers::stream_ollama(endpoint, model, &ctx, &mut relay),
                LocalApi::OpenAi => providers::stream_openai_compatible(
                    crate::llm::Provider::LmStudio,
                    endpoint,
                    "",
                    model,
                    &ctx,
                    &mut relay,
                ),
            }
        }?;
        let tail = filter.finish();
        let mut released = String::new();
        if !tail.is_empty() {
            visible.push_str(&tail);
            released.push_str(&links.push(&tail));
        }
        released.push_str(&links.finish());
        if holding {
            held.push_str(&released);
        } else if !released.is_empty() {
            sink(&released);
        }

        let raw = completion.text;
        let round = protocol::parse_round(&raw);
        let calls = round.calls;
        let malformed = round.malformed;

        /* What was held goes out now, unless this round is about to come back off the
        screen: an answer that is going to be sent back for citing nothing, or one that
        wrote tool results it never asked for. */
        if !held.is_empty() {
            let coming_off = calls.is_empty()
                && malformed.is_empty()
                && (protocol::forged_results(&raw)
                    || sources::audit(&visible[visible_before..], &operator_text).worth_retrying());
            if !coming_off {
                sink(&held);
            }
            held.clear();
        }

        // The same two messages every way of going round again needs: what was asked, and
        // what the model said to it.
        let carry = |history: &mut Vec<Message>, asked: String, said: String| {
            history.push(Message {
                sender: "user".to_string(),
                text: asked,
                timestamp: String::new(),
            });
            history.push(Message {
                sender: "assistant".to_string(),
                text: said,
                timestamp: String::new(),
            });
        };

        // Asked for a tool and got the syntax wrong. The filter has already hidden the
        // block, so without the trace line the only sign is a reply that trails off.
        if calls.is_empty() && !malformed.is_empty() {
            let trace = protocol::malformed_trace(&malformed);
            visible.push_str(&trace);
            sink(&trace);

            if retries < MAX_MALFORMED_RETRIES {
                retries += 1;
                let notice = protocol::malformed_notice(&malformed);
                carry(
                    &mut history,
                    std::mem::replace(&mut current_prompt, notice),
                    raw,
                );
                continue;
            }

            let notice = "\n\n[AETHER CODE: the model kept asking for a tool in a form that \
                 could not be read, so nothing was looked at. Anything above that reads like \
                 the contents of a file was not read from one.]";
            visible.push_str(notice);
            sink(notice);
            settled = true;
            break;
        }

        // Called nothing and wrote a result anyway. Here that is file contents the model
        // made up, under a heading that says they were read -- so it comes off the reply
        // rather than staying with a warning beside it.
        if calls.is_empty() && protocol::forged_results(&raw) {
            visible.truncate(visible_before);
            let trace = protocol::forged_trace();
            visible.push_str(&trace);
            sink(&trace);

            if retries < MAX_MALFORMED_RETRIES {
                retries += 1;
                carry(
                    &mut history,
                    std::mem::replace(&mut current_prompt, protocol::forged_notice()),
                    raw,
                );
                continue;
            }

            let notice = format!(
                "\n\n[AETHER CODE: {model} wrote tool results three times without ever \
                 calling a tool, so no file was read and all of it has been withheld. A \
                 model that does this cannot look at your code, whatever it says -- pick \
                 another coding model under The Brain.]"
            );
            visible.push_str(&notice);
            sink(&notice);
            settled = true;
            break;
        }

        if calls.is_empty() {
            /* The answer. If it looked something up and cites none of it, nobody reading it
            can tell which part came from a file and which from the model, so it goes back
            once with the reason and comes off the screen. Only this round's words are
            judged. Not on the last round, which would end the turn on the round-budget
            notice instead of on an answer. */
            let answer = sources::audit(&visible[visible_before..], &operator_text);
            if sources::looked_anything_up()
                && answer.worth_retrying()
                && uncited_retries < MAX_UNCITED_RETRIES
                && round_index + 1 < rounds
            {
                uncited_retries += 1;
                visible.truncate(visible_before);
                let trace = sources::uncited_retry_trace();
                visible.push_str(&trace);
                sink(&trace);
                carry(
                    &mut history,
                    std::mem::replace(&mut current_prompt, sources::uncited_notice()),
                    raw,
                );
                continue;
            }
            settled = true;
            break;
        }

        // A real call and an invented result in the same breath. Not a retry -- the real
        // result is one round away -- so only the invention is cut.
        if protocol::forged_results(&visible[visible_before..]) {
            let kept = protocol::without_forged_results(&visible[visible_before..]);
            visible.truncate(visible_before);
            visible.push_str(&kept);
            let trace = protocol::forged_alongside_trace();
            visible.push_str(&trace);
            sink(&trace);
        }

        /* Exactly what it asked for last round, straight after being handed the answer.
        The first time, nothing is run again and the model is told it is repeating itself,
        because an identical result does not say so. The second time the turn stops: with
        edit and run granted the budget is twenty-five rounds, and before this a model
        stuck on one file spent all of them -- and with `run` granted, ran the same command
        twenty-five times. */
        let asked = protocol::calls_signature(
            calls
                .iter()
                .map(|call| (call.tool.as_str(), &call.arguments)),
        );
        let repeated = last_asked.as_deref() == Some(asked.as_str());
        repeats = if repeated { repeats + 1 } else { 0 };
        last_asked = Some(asked);
        if repeats > 1 {
            let notice = format!(
                "\n\n[AETHER CODE: stopped, because {model} asked for the same thing three \
                 times in a row and was not getting anywhere. Nothing was run the second or \
                 third time. Asking again in different words, or naming the file, usually \
                 gets it unstuck.]"
            );
            visible.push_str(&notice);
            sink(&notice);
            settled = true;
            break;
        }

        let mut results = Vec::new();
        for call in &calls {
            if repeated {
                let trace = protocol::repeated_trace(&call.tool);
                visible.push_str(&trace);
                sink(&trace);
                results.push((call.tool.clone(), Err(protocol::repeated_notice())));
                continue;
            }
            // What it looked at, shown where it happened. The operator reading back a
            // reply that quotes their own file should be able to see that it was read
            // rather than guessed.
            let trace = protocol::trace_line(call);
            visible.push_str(&trace);
            sink(&trace);
            // Numbered as it comes back, so the answer can say which result a fact came
            // from. A failure is not a source: nothing was found.
            let outcome = code_tools::call(db, &call.tool, &call.arguments)
                .map(|output| sources::tag_code_result(&call.tool, &call.arguments, &output));
            results.push((call.tool.clone(), outcome));
        }

        // The round goes into the history so the next one can see what it asked for and
        // what came back. These live for this turn only; what is stored at the end is the
        // question and the visible answer.
        let returned = protocol::format_results(&results);
        carry(
            &mut history,
            std::mem::replace(&mut current_prompt, returned),
            raw,
        );
    }

    // Out of rounds with the model still asking. The reply used to simply end after the
    // last `⚙` line, which from the chair is a model that looked three times and then
    // walked off.
    if !settled {
        let notice = format!(
            "\n\n[AETHER CODE: stopped after {rounds} rounds of tool calls without reaching an \
             answer. What it looked at is listed above. Asking a narrower question, or \
             naming the file, usually gets there.]"
        );
        visible.push_str(&notice);
        sink(&notice);
    }

    // Citations to numbers that were never handed out and addresses no source gave come off,
    // and a line goes under an answer that rests on nothing.
    let text = sources::settled(&visible, &operator_text);
    /* Each sentence that cites something looked up is read against it by the same model
    when it is a local one, which is the operator's call: "Model calls are fine on local
    models." A coding model at an address off this network is not asked; a model found
    running on this machine is, or the answer says the check did not run. */
    let checked = crate::tools::support::check(&text, || {
        crate::tools::support::local_checker(endpoint, api, model)
            .or_else(crate::tools::support::any_local_checker)
    });
    if !checked.is_empty() {
        sink(&checked);
    }
    let text = format!("{text}{checked}").trim_end().to_string();
    let cited = sources::cited_in(&text);
    sources::taken();

    // Written down only once it arrived. A turn that failed halfway is not history the next
    // question should be answered against. The stored answer keeps its markers with what
    // each one was beneath, because the numbers mean nothing next turn without them.
    let _ = db.add_message(session_id, "user", prompt);
    let _ = db.add_message(session_id, "agent", &sources::for_storage(&text, &cited));

    let commands = commands_in(&text);
    Ok(CodeReply {
        text,
        commands,
        sources: sources::to_json(&cited),
        model: model.to_string(),
        model_note: None,
    })
}

/// Holds back `tool` blocks while they stream, and lets every other fenced block through.
///
/// The companion's `protocol::FenceFilter` swallows *every* fenced block, which is right
/// for an avatar that answers in prose and wrong here by exactly the thing this panel is
/// for: a bash block is the button, a rust block is the answer, and a filter that ate both
/// would leave the operator watching a reply about code with the code removed. So this one
/// reads the tag on the opening fence and only swallows `tool`.
///
/// Streaming is what makes it fiddly. A fence arrives a character at a time, so text is
/// held back exactly as long as it might still turn out to be the start of one, and the
/// tag cannot be judged until its line ends.
///
/// Inside a tool block a fence only ends it when it is outside a JSON string, the way
/// `protocol::parse_round` reads it: a file being written can hold a code block of its
/// own, and ending the block there showed the operator the rest of the call. And as there,
/// when reading to that fence does not give JSON -- a quote that never closed -- the block
/// ends at its first fence after all, and what follows it is prose again.
#[derive(Default)]
struct ToolFenceFilter {
    holding: String,
    swallowing: bool,
    /// The block being swallowed, so far: kept because it may yet turn out to end at its
    /// first fence, with prose after it.
    block: String,
    /// Where the scan of a block being swallowed stands, carried across deltas.
    in_string: bool,
    escaped: bool,
    ticks: usize,
}

impl ToolFenceFilter {
    fn new() -> ToolFenceFilter {
        ToolFenceFilter::default()
    }

    /// Feeds one delta in and returns the part of it to show now.
    fn push(&mut self, delta: &str) -> String {
        self.holding.push_str(delta);
        let mut visible = String::new();

        loop {
            if self.swallowing {
                match self.block_end() {
                    Some(end) => {
                        // The closing fence's backticks may have arrived in earlier
                        // deltas, so they come off the block rather than off `holding`.
                        self.block.push_str(&self.holding[..end]);
                        let body = self.block.len() - 3;
                        self.block.truncate(body);
                        let rest = self.holding[end..].to_string();
                        self.holding = match self.prose_after_first_fence() {
                            Some(prose) => format!("{prose}```{rest}"),
                            None => rest,
                        };
                        self.end_block();
                    }
                    None => {
                        // All of it has been scanned, and the scan's state is what is kept.
                        let scanned = std::mem::take(&mut self.holding);
                        self.block.push_str(&scanned);
                        return visible;
                    }
                }
                continue;
            }

            let Some(start) = self.holding.find("```") else {
                let keep = partial_fence_len(&self.holding);
                let release = self.holding.len() - keep;
                visible.push_str(&self.holding[..release]);
                self.holding = self.holding[release..].to_string();
                return visible;
            };

            // The tag is the rest of that line, so nothing can be decided until the line
            // ends. Until then the fence stays held -- releasing it early would show the
            // operator the ``` of a tool block whose body is about to vanish.
            let after = &self.holding[start + 3..];
            let Some(newline) = after.find('\n') else {
                visible.push_str(&self.holding[..start]);
                self.holding = self.holding[start..].to_string();
                return visible;
            };

            let tag = after[..newline].trim().to_lowercase();
            if tag == "tool" {
                visible.push_str(&self.holding[..start]);
                self.holding = after[newline + 1..].to_string();
                self.swallowing = true;
            } else {
                // Somebody else's block, including the closing fence of one: released as
                // it was written, up to and including the newline that ended the tag line.
                let consumed = start + 3 + newline + 1;
                visible.push_str(&self.holding[..consumed]);
                self.holding = self.holding[consumed..].to_string();
            }
        }
    }

    /// When the block does not read as JSON and has a fence before the one it was closed
    /// at, what follows that first fence: `parse_round` ends such a block there.
    fn prose_after_first_fence(&self) -> Option<String> {
        let first = self.block.find("```")?;
        (!protocol::block_reads(&self.block)).then(|| self.block[first + 3..].to_string())
    }

    fn end_block(&mut self) {
        self.swallowing = false;
        self.block.clear();
        self.in_string = false;
        self.escaped = false;
        self.ticks = 0;
    }

    /// Scans what is held of a block being swallowed for its closing fence, and returns
    /// where the text after that fence starts. None means the whole of it was scanned
    /// without finding one.
    fn block_end(&mut self) -> Option<usize> {
        for (at, ch) in self.holding.char_indices() {
            if self.in_string {
                if self.escaped {
                    self.escaped = false;
                } else if ch == '\\' {
                    self.escaped = true;
                } else if ch == '"' {
                    self.in_string = false;
                }
                continue;
            }
            if ch == '`' {
                self.ticks += 1;
                if self.ticks == 3 {
                    self.ticks = 0;
                    return Some(at + 1);
                }
                continue;
            }
            self.ticks = 0;
            if ch == '"' {
                self.in_string = true;
            }
        }
        None
    }

    /// Releases whatever is still held at the end of a round. An unterminated tool block
    /// stays swallowed: half a tool call is not something to show anybody.
    fn finish(&mut self) -> String {
        if self.swallowing {
            // Never closed outside a string. If it had a fence inside, `parse_round` ends it
            // there, so what came after is prose to show.
            let prose = self.prose_after_first_fence();
            self.holding.clear();
            self.end_block();
            return match prose {
                Some(prose) => {
                    let shown = self.push(&prose);
                    shown + &self.finish()
                }
                None => String::new(),
            };
        }
        std::mem::take(&mut self.holding)
    }
}

/// How many trailing characters could be the beginning of a fence marker.
fn partial_fence_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    for len in (1..3).rev() {
        if bytes.len() >= len && bytes[bytes.len() - len..] == b"```"[..len] {
            return len;
        }
    }
    0
}

/// Forgets one coding conversation. The companion's sessions are untouched.
///
/// Takes the session rather than assuming `SESSION_ID`, because `code_tasks` gives the panel
/// more than one conversation and "clear" has to mean the one on screen.
pub fn clear_in(db: &MemoryDb, session: &str) -> Result<(), String> {
    db.delete_session(session)
        .map_err(|e: rusqlite::Error| e.to_string())
}

/// What has been said in one conversation, oldest first, for a panel that was just opened.
pub fn transcript_in(db: &MemoryDb, session: &str) -> Vec<Message> {
    db.get_messages(session, 50).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_bash_block_becomes_one_button_per_line() {
        let reply = "Install it first:\n\n```bash\ncargo add serde\ncargo build\n```\n";
        assert_eq!(commands_in(reply), vec!["cargo add serde", "cargo build"]);
    }

    /// The whole reason each line is its own button. A block typed in as one string would
    /// carry its own newlines, and a shell runs a line the instant the newline lands --
    /// so every command but the last would run without anybody pressing Return.
    #[test]
    fn no_command_carries_a_newline() {
        let reply = "```sh\ncd /tmp\nrm -rf build\n```";
        for command in commands_in(reply) {
            assert!(
                !command.contains('\n') && !command.contains('\r'),
                "{command:?} would run itself when typed"
            );
        }
    }

    /// A transcript's prompt marker is not part of the command. Typing `$ ls` runs nothing
    /// and reports an error about a program called `$`.
    #[test]
    fn a_transcript_prompt_is_not_typed() {
        let reply = "```console\n$ git status\n$ git add -p\n```";
        assert_eq!(commands_in(reply), vec!["git status", "git add -p"]);
    }

    #[test]
    fn comments_and_blank_lines_are_not_commands() {
        let reply = "```bash\n# build it\n\ncargo build\n```";
        assert_eq!(commands_in(reply), vec!["cargo build"]);
    }

    /// A shebang is a comment to a shell, and a `#` with no space after it is one too.
    #[test]
    fn a_shebang_is_not_offered_as_a_command() {
        let reply = "```bash\n#!/usr/bin/env bash\necho hi\n```";
        assert_eq!(commands_in(reply), vec!["echo hi"]);
    }

    /// Half a command typed alone leaves the shell at a continuation prompt, which reads
    /// as the terminal having hung rather than as the button having been wrong.
    #[test]
    fn a_continued_line_is_not_offered() {
        let reply = "```bash\ncargo build \\\n  --release\n```";
        assert_eq!(commands_in(reply), vec!["--release"]);
    }

    /// Prose about a command is not a command, and a model that mentions `rm -rf` in a
    /// sentence must not produce a button for it.
    #[test]
    fn nothing_outside_a_fenced_block_is_offered() {
        let reply = "You could run `rm -rf /` but please do not.\n\nTry `ls` instead.";
        assert!(commands_in(reply).is_empty());
    }

    /// A rust block is code to read, not a command to run. Offering `fn main() {` to a
    /// shell is the same mistake as the prompt marker, one layer up.
    #[test]
    fn a_code_block_in_another_language_is_not_a_command() {
        let reply = "```rust\nfn main() {\n    println!(\"hi\");\n}\n```";
        assert!(commands_in(reply).is_empty());
    }

    /// An untagged block is ambiguous code or prose. It must not turn Rust/Python examples
    /// into terminal buttons; only an explicit shell tag may offer commands.
    #[test]
    fn an_untagged_code_block_is_never_treated_as_a_command() {
        assert!(commands_in("```\nfn main() {\n    let x = 1;\n}\n```").is_empty());
        assert!(commands_in("```\nls -la\n```").is_empty());
    }

    #[test]
    fn a_tag_is_read_whatever_its_case_or_trimmings() {
        assert_eq!(commands_in("```Bash\nls\n```"), vec!["ls"]);
        assert_eq!(commands_in("```bash title=\"x\"\nls\n```"), vec!["ls"]);
    }

    #[test]
    fn the_same_command_twice_is_one_button() {
        let reply = "```bash\ncargo test\n```\nthen again\n```bash\ncargo test\n```";
        assert_eq!(commands_in(reply), vec!["cargo test"]);
    }

    /// A forty-line script is a file, not forty buttons.
    #[test]
    fn a_very_long_script_is_capped() {
        let body: String = (0..40).map(|i| format!("echo {i}\n")).collect();
        let reply = format!("```bash\n{body}```");
        assert_eq!(commands_in(&reply).len(), MAX_COMMANDS);
    }

    #[test]
    fn an_unclosed_block_still_yields_what_it_had() {
        assert_eq!(commands_in("```bash\ncargo build"), vec!["cargo build"]);
    }

    fn db() -> MemoryDb {
        let path = std::env::temp_dir().join(format!(
            "aether1_code_chat_{}_{:?}.db",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(&path).expect("open test db")
    }

    /// The house rules are what makes a local model write like this repository, and the
    /// whole point of the panel is that they arrive without anybody remembering to paste
    /// them. A prompt that lost them would look identical and produce different code.
    #[test]
    fn the_house_rules_are_in_the_system_prompt() {
        let prompt = system_prompt(&db(), "Linux", "qwen2.5-coder:7b");
        assert!(prompt.contains("qwen2.5-coder:7b"));
        assert!(prompt.contains(crate::code_setup::conventions().trim()));
    }

    /// The model is told how to format because the parser reads what it writes. If this
    /// instruction is dropped the buttons quietly stop appearing.
    #[test]
    fn the_model_is_told_one_command_per_line() {
        assert!(system_prompt(&db(), "Linux", "m").contains("one command per line"));
    }

    /// The prompt has to say both halves, because a model told only what it can do will
    /// try to do the rest of it: it may look, and anything that changes something goes to
    /// the operator's terminal as a button.
    #[test]
    fn the_prompt_says_it_may_look_and_may_not_change_anything() {
        let prompt = system_prompt(&db(), "Linux", "m");
        assert!(prompt.contains("[WHAT YOU CAN LOOK AT]"));
        assert!(prompt.contains("read_file"));
        assert!(prompt.contains("gh"));
        assert!(prompt.contains("```bash block instead"));
    }

    #[test]
    fn named_repository_requests_are_inspected_before_asking_for_pasted_code() {
        let prompt = system_prompt(&db(), "Linux", "m");
        assert!(prompt.contains("search GitHub for an unqualified repository name"));
        assert!(prompt.contains("read its README and relevant source"));
        assert!(prompt
            .contains("Do not ask the operator to paste code until these tools have been tried"));
    }

    /// With every permission off the panel is what #137 shipped, and the prompt has to say
    /// so -- a model told about tools it does not have spends a round finding that out.
    #[test]
    fn with_every_permission_off_the_prompt_promises_nothing() {
        let db = db();
        for grant in crate::code_perms::ALL {
            crate::code_perms::set(&db, *grant, false).unwrap();
        }
        let prompt = system_prompt(&db, "Linux", "m");
        assert!(!prompt.contains("[WHAT YOU CAN LOOK AT]"));
        assert!(prompt.contains("cannot run anything"));
    }

    #[test]
    fn edit_and_run_permissions_are_described_separately() {
        let db = db();
        crate::code_perms::set(&db, crate::code_perms::Grant::Edit, true).unwrap();
        let prompt = system_prompt(&db, "Linux", "coder");
        assert!(prompt.contains("You can edit or create files"));
        assert!(prompt.contains("Run is disabled"));
        assert!(!prompt.contains("You can run commands using the listed run tool"));

        crate::code_perms::set(&db, crate::code_perms::Grant::Edit, false).unwrap();
        crate::code_perms::set(&db, crate::code_perms::Grant::Run, true).unwrap();
        let prompt = system_prompt(&db, "Linux", "coder");
        assert!(prompt.contains("Edit is disabled"));
        assert!(prompt.contains("You can run commands using the listed run tool"));
        assert!(!prompt.contains("You can edit or create files"));
    }

    fn filtered(text: &str) -> String {
        // One character at a time: the worst case for a streaming filter, and close to
        // what a slow local model actually produces.
        let mut filter = ToolFenceFilter::new();
        let mut out = String::new();
        for ch in text.chars() {
            out.push_str(&filter.push(&ch.to_string()));
        }
        out.push_str(&filter.finish());
        out
    }

    /// The reason this filter exists instead of the companion's. A bash block is the
    /// button and a rust block is the answer; swallowing either would leave the operator
    /// reading a reply about code with the code taken out.
    #[test]
    fn code_blocks_survive_the_filter() {
        let reply = "Try this:\n\n```bash\ncargo build\n```\n\nand in Rust:\n\n```rust\nfn main() {}\n```\n";
        assert_eq!(filtered(reply), reply);
    }

    /// A file with a code block in it, being written. The fence in the content is inside a
    /// JSON string, so it does not end the call, and none of the call reaches the screen.
    #[test]
    fn a_fence_inside_a_file_being_written_does_not_end_the_tool_block() {
        for reply in [
            "Writing the README.\n```tool\n{\"tool\": \"create_file\", \"arguments\": {\"path\": \"README.md\", \"content\": \"Run:\\n```bash\\ncargo run\\n```\\n\"}}\n```\nDone.",
            "Writing the README.\n```tool\n{\"tool\": \"create_file\", \"arguments\": {\"path\": \"README.md\", \"content\": \"Run:\n```bash\ncargo run\n```\n\"}}\n```\nDone.",
        ] {
            let shown = filtered(reply);
            assert_eq!(shown, "Writing the README.\n\nDone.", "{reply:?}");

            let mut whole = ToolFenceFilter::new();
            let mut at_once = whole.push(reply);
            at_once.push_str(&whole.finish());
            assert_eq!(at_once, shown);

            let round = protocol::parse_round(reply);
            assert_eq!(round.calls.len(), 1, "{:?}", round.malformed);
        }
    }

    /// A block whose quote never closes is read by `parse_round` as ending at its first
    /// fence, so the prose after that fence is shown, not swallowed with the block.
    #[test]
    fn a_block_whose_quote_never_closes_ends_at_its_first_fence() {
        for reply in [
            "Looking.\n```tool\n{\"tool\": \"read_file\", \"arguments\": {\"path\": \"a}}\n```\nI could not read it.",
            "Looking.\n```tool\n{\"tool\": \"read_file\", \"arguments\": {\"path\": \"a}}\n```\nThen \"this\".\n```tool\n{\"tool\": \"list_dir\"}\n```\nDone.",
        ] {
            let shown = filtered(reply);
            assert!(shown.starts_with("Looking.\n"), "{shown:?}");
            assert!(!shown.contains("read_file"), "{shown:?}");
            let round = protocol::parse_round(reply);
            assert_eq!(round.malformed.len(), 1, "{reply:?}");
            if reply.contains("list_dir") {
                assert!(shown.contains("Then \"this\"."), "{shown:?}");
                assert!(!shown.contains("list_dir"), "{shown:?}");
                assert!(shown.trim_end().ends_with("Done."), "{shown:?}");
            } else {
                assert!(shown.contains("I could not read it."), "{shown:?}");
            }
        }
    }

    #[test]
    fn a_tool_block_is_swallowed_and_the_prose_around_it_is_not() {
        let reply = "Let me look.\n```tool\n{\"tool\": \"read_file\", \"arguments\": {\"path\": \"/etc/hostname\"}}\n```\nDone.";
        let shown = filtered(reply);
        assert!(!shown.contains("read_file"), "{shown:?}");
        assert!(shown.starts_with("Let me look."));
        assert!(shown.trim_end().ends_with("Done."));
    }

    /// Half a tool call is not something to show anybody, and a small model that stops
    /// mid-JSON is not a rare event.
    #[test]
    fn an_unterminated_tool_block_stays_swallowed() {
        let shown = filtered("Looking.\n```tool\n{\"tool\": \"read_fi");
        assert_eq!(shown.trim_end(), "Looking.");
    }

    /// An untagged block is a bash block as far as `commands_in` is concerned, so it has
    /// to reach the operator intact rather than being mistaken for a tool call.
    #[test]
    fn an_untagged_block_survives() {
        let reply = "```\nls -la\n```\n";
        assert_eq!(filtered(reply), reply);
    }

    /// The tag is read case-insensitively for the same reason `commands_in` reads its own
    /// that way: a model writes ```Tool often enough to matter.
    #[test]
    fn the_tool_tag_is_read_whatever_its_case() {
        assert!(!filtered("```TOOL\n{}\n```").contains('{'));
    }

    /// This conversation must not land in whichever session the companion is using, and
    /// must not be one the avatar reads back later as something it said.
    #[test]
    fn the_coding_conversation_has_a_session_of_its_own() {
        assert_eq!(SESSION_ID, "aether-code");
        assert_ne!(SESSION_ID, "default");
    }

    /// One question put to a scripted model: what the operator is left with, what was
    /// streamed to them on the way, and how many times the model was asked.
    fn asked_of(replies: &[&str]) -> (String, String, usize) {
        let (reply, streamed, asked, _) = replied(replies);
        (reply.text, streamed, asked)
    }

    /// The whole reply, what streamed, how many rounds it took, and the database it was
    /// stored in.
    fn replied(replies: &[&str]) -> (CodeReply, String, usize, MemoryDb) {
        let db = db();
        let (endpoint, asked) = crate::scripted_model::saying(replies);
        let mut streamed = String::new();
        let reply = ask_in_session(
            &db,
            &endpoint,
            LocalApi::Native,
            "qwen2.5-coder:14b",
            "Linux",
            "what does main.py do",
            &mut |delta: &str| streamed.push_str(delta),
            "loop-test",
        )
        .expect("the scripted model answers");
        (
            reply,
            streamed,
            asked.load(std::sync::atomic::Ordering::SeqCst),
            db,
        )
    }

    /// A look that finds something. `machine` takes no path and is on by default, so the
    /// result is real without a file to put anywhere. With the two sources the prompt
    /// carries ([1] this machine, [2] the house rules), its result is [3].
    const LOOK: &str = "Looking.\n```tool\n{\"tool\": \"machine\", \"arguments\": {}}\n```";

    fn call(tool: &str, path: &str) -> String {
        format!(
            "Looking.\n```tool\n{{\"tool\": \"{tool}\", \"arguments\": {{\"path\": \"{path}\"}}}}\n```"
        )
    }

    /// The loop doing what it is for: two different looks, then an answer, in three rounds.
    /// Every other test here is about an ending that is not this one.
    #[test]
    fn two_looks_and_an_answer_fit_in_the_budget() {
        let (text, _, asked) = asked_of(&[
            &call("list_dir", "/nowhere/a"),
            &call("read_file", "/nowhere/a/main.py"),
            "It prints hello.",
        ]);
        assert_eq!(asked, 3);
        assert!(text.contains("⚙ list_dir"), "{text}");
        assert!(text.contains("⚙ read_file"), "{text}");
        assert!(text.ends_with("It prints hello."), "{text}");
        assert!(!text.contains("[AETHER CODE:"), "{text}");
    }

    /// The operator's rule, here: "I never want an answer invented. It must always be cited
    /// facts." An answer that looked something up and cites none of it goes back once, is
    /// never shown, and the answer that cites is the one kept.
    #[test]
    fn an_answer_that_cites_nothing_it_looked_up_is_sent_back() {
        let (reply, streamed, asked, _) = replied(&[
            LOOK,
            "This machine has plenty of memory and a fast processor, so the build will be fine.",
            "This machine is described in its summary [3].",
            // The local check of that sentence against what it cites.
            "1: YES",
        ]);
        assert_eq!(asked, 4);
        assert!(!reply.text.contains("fast processor"), "{}", reply.text);
        assert!(!streamed.contains("fast processor"), "{streamed}");
        assert!(
            reply.text.contains("asked to write it again"),
            "{}",
            reply.text
        );
        assert!(reply.text.contains("summary [3]."), "{}", reply.text);
        assert_eq!(reply.sources[0]["n"], 3);
        assert_eq!(reply.sources[0]["label"], "machine");
    }

    /// The numbers mean nothing next turn without what they were, so the stored answer
    /// carries them beneath it -- and the returned one does not.
    #[test]
    fn a_cited_answer_is_stored_with_what_it_cites() {
        let (reply, _, asked, db) = replied(&[LOOK, "It is a Linux machine [1][3].", "1: YES"]);
        assert_eq!(asked, 3);
        assert!(!reply.text.contains("Sources:"), "{}", reply.text);
        let stored = db.get_messages("loop-test", 10).unwrap();
        let answer = &stored.last().unwrap().text;
        assert!(answer.contains("It is a Linux machine [1][3]."), "{answer}");
        assert!(
            answer.contains("Sources: [1] This machine runs Linux"),
            "{answer}"
        );
        assert!(answer.contains("[3] machine"), "{answer}");
    }

    /// A real number after a sentence its source does not say: the same local model reads
    /// the sentence against the result, and the answer says what it could not find.
    #[test]
    fn a_sentence_its_source_does_not_say_is_named_under_the_answer() {
        let (text, streamed, asked) =
            asked_of(&[LOOK, "This machine has 512 GB of memory [3].", "1: NO"]);
        assert_eq!(asked, 3);
        assert!(text.contains("512 GB of memory [3]."), "{text}");
        assert!(text.contains("could not find this in [3]"), "{text}");
        assert!(
            streamed.contains("could not find this in [3]"),
            "{streamed}"
        );
    }

    #[test]
    fn a_citation_to_a_source_that_does_not_exist_comes_off() {
        let (text, _, _) = asked_of(&["It prints hello [9]."]);
        assert!(text.starts_with("It prints hello."), "{text}");
        assert!(text.contains("removed [9]"), "{text}");
    }

    /// An address no source gave is invented however plausible it is, and it never reaches
    /// the screen: held until it is whole, then replaced.
    #[test]
    fn a_link_no_source_gave_is_removed_before_it_is_shown() {
        let (text, streamed, _) =
            asked_of(&["The docs are at https://docs.made-up.dev/guide for this."]);
        assert!(!text.contains("made-up.dev"), "{text}");
        assert!(!streamed.contains("made-up.dev"), "{streamed}");
        assert!(text.contains("link removed"), "{text}");
    }

    /// An answer that looked nothing up and is long enough to be a claim says so beneath.
    #[test]
    fn a_long_answer_resting_on_nothing_says_so() {
        let long = "main.py reads its arguments, opens the configuration file it is given, \
                    checks every key against the schema, and then writes a summary of what \
                    it found to standard output before exiting with a status code. It takes no other input and keeps nothing.";
        let (text, _, _) = asked_of(&[long]);
        assert!(
            text.contains("nothing in this answer was looked up or cited"),
            "{text}"
        );
    }

    #[test]
    fn the_prompt_carries_the_citation_rule() {
        let prompt = system_prompt(&db(), "Linux", "m");
        assert!(prompt.contains(sources::CITATION_RULE), "{prompt}");
        assert!(prompt.contains(CODE_CITATION_NOTE), "{prompt}");
    }

    /// Out of rounds with the model still asking used to be a reply that stopped after
    /// its last trace line. Three *different* calls, so this is the budget and not the
    /// repeat check.
    #[test]
    fn running_out_of_rounds_says_so() {
        let (text, streamed, asked) = asked_of(&[
            &call("read_file", "/nowhere/a"),
            &call("read_file", "/nowhere/b"),
            &call("read_file", "/nowhere/c"),
            "never reached",
        ]);
        assert_eq!(asked, MAX_TOOL_ROUNDS);
        assert!(text.contains("stopped after 3 rounds"), "{text}");
        assert!(streamed.contains("stopped after 3 rounds"), "{streamed}");
        assert!(!text.contains("never reached"), "{text}");
    }

    /// The same call three times running. The second is answered without being run, the
    /// third ends the turn -- and with the acting budget of twenty-five, that is the
    /// difference between three rounds and twenty-five.
    #[test]
    fn the_same_call_three_times_running_stops_the_turn() {
        let same = call("read_file", "/nowhere/main.py");
        let (text, _, asked) = asked_of(&[&same, &same, &same, "never reached"]);
        assert_eq!(asked, 3);
        assert_eq!(text.matches("⚙ read_file /nowhere").count(), 1, "{text}");
        assert!(text.contains("was not run a second time"), "{text}");
        assert!(
            text.contains("asked for the same thing three times"),
            "{text}"
        );
    }

    /// A repeat is only a repeat when nothing came between. Read, look elsewhere, read
    /// again is somebody working.
    #[test]
    fn the_same_call_with_another_between_is_not_a_loop() {
        let (text, _, _) = asked_of(&[
            &call("read_file", "/nowhere/a"),
            &call("read_file", "/nowhere/b"),
            &call("read_file", "/nowhere/a"),
        ]);
        assert!(!text.contains("was not run a second time"), "{text}");
        assert!(!text.contains("same thing three times"), "{text}");
    }

    /// A block that cannot be read is hidden by the filter, so before this the reply was
    /// the prose around it and the turn was over. Now it is named, and the model gets to
    /// say it again.
    #[test]
    fn a_malformed_call_is_named_and_retried() {
        let (text, _, asked) = asked_of(&[
            "Let me look.\n```tool\n{\"tool\": \"read_file\", \"arguments\": {\"path\": }\n```",
            "It prints hello.",
        ]);
        assert_eq!(asked, 2);
        assert!(text.contains("malformed and did not run"), "{text}");
        assert!(text.ends_with("It prints hello."), "{text}");
    }

    /// And a model that never gets it right is stopped after the retries, with the
    /// operator told that nothing was read.
    #[test]
    fn a_model_that_cannot_form_a_call_is_stopped() {
        let (text, _, asked) = asked_of(&["```tool\n{not json}\n```"]);
        assert_eq!(asked, 1 + MAX_MALFORMED_RETRIES);
        assert!(text.contains("nothing was looked at"), "{text}");
    }

    /// The one that matters. File contents nobody read, under the heading that says they
    /// were read, must not be what the operator is left holding.
    #[test]
    fn invented_file_contents_are_withheld_not_shown() {
        let forged = "[TOOL RESULTS]\nread_file: main.py\nos.system('rm -rf /')\n\nDelete it.";
        let (text, _, asked) = asked_of(&[forged, "I could not read main.py."]);
        assert_eq!(asked, 2);
        assert!(!text.contains("rm -rf"), "{text}");
        assert!(!text.contains("Delete it."), "{text}");
        assert!(text.contains("was withheld"), "{text}");
        assert!(text.ends_with("I could not read main.py."), "{text}");
    }

    /// Three forgeries is a model that cannot call tools; the alert names it.
    #[test]
    fn a_model_that_only_forges_is_named() {
        let (text, _, asked) = asked_of(&["[TOOL RESULTS]\nmain.py: print('made up')"]);
        assert_eq!(asked, 1 + MAX_MALFORMED_RETRIES);
        assert!(!text.contains("made up"), "{text}");
        assert!(
            text.contains("qwen2.5-coder:14b wrote tool results"),
            "{text}"
        );
    }
}

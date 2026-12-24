// One HTTP call per provider, ported from llm_engine.py's _call_ollama /
// _call_openai_compatible / _call_gemini / _call_anthropic. Each provider's wire format
// gets its own small request/response structs (derive Serialize/Deserialize) instead of
// building/indexing a loose JSON dict by hand -- a typo in a field name is a compile
// error here instead of a silent KeyError at runtime.
//
// Every provider comes in two flavors: call_* returns the whole reply at once, stream_*
// feeds it to a Sink token by token as it arrives. The two share their payload builders
// (*_payload below), so the streaming path can't drift from the blocking one -- only the
// `stream` flag, the URL, and how the response body is read differ. llm/mod.rs always
// tries stream_* first and falls back to call_* if the stream fails before any output,
// which is what keeps providers/models that can't stream working.

use std::io::{BufRead, BufReader};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::db::Message;
use super::persona::Provider;

/// Receives reply text as it arrives. Called with each delta, never with the accumulated
/// text -- the caller is responsible for joining them if it wants the whole thing.
pub type Sink<'a> = &'a mut dyn FnMut(&str);

/// Blocking calls wait for the whole reply, so this bounds the entire request.
/// Turns a provider failure into something the operator can act on.
///
/// Every one of these used to reach the HUD as "Neural link dropped" with the reason
/// printed to stderr -- which, for an app launched from a Start Menu shortcut, is nowhere.
/// A rejected key, a mistyped model name and an unplugged network all looked identical,
/// and the honest reading of that screen was "the API does nothing". The cause is what
/// makes the difference between a mystery and a two-second fix, so it goes on screen.
///
/// The raw text is kept for anything unrecognised: a wrong guess dressed up as a
/// diagnosis is worse than the error itself.
pub fn explain_failure(provider: Provider, endpoint: &str, raw: &str) -> String {
    let lowered = raw.to_lowercase();
    let local = matches!(provider, Provider::Ollama | Provider::LmStudio);
    /* What to call it in front of the operator. `Display` is the settings key, which is
    right for a log line and wrong here: it put "lmstudio rejected the request itself" in
    front of somebody who does not have LM Studio installed, because that key drives every
    OpenAI-compatible local server. `label` no longer guesses at a product -- and for a
    local server the endpoint is the only thing that actually identifies which program
    refused, so it is said. */
    let named = provider.label();
    let at = if local {
        format!(" at {endpoint}")
    } else {
        String::new()
    };

    // Where the operator would go to fix it, named as it appears in Settings. A gateway
    // has its own key field, and sending someone to the provider one -- which they may
    // have filled in correctly for something else -- wastes the only useful thing a
    // refusal carries.
    let key_field = if provider == Provider::Gateway {
        "GATEWAY KEY in Settings"
    } else {
        "API KEY in Settings"
    };

    if lowered.contains("401") || lowered.contains("unauthorized") {
        return format!("{named}{at} rejected the API key -- check the {key_field}.");
    }
    if lowered.contains("403") || lowered.contains("forbidden") {
        if lowered.contains("proxy") {
            return format!(
                "a proxy on this network refused the connection to {named}, so the request never arrived."
            );
        }
        return format!(
            "{named} refused the API key -- it may lack access to this model, or be for the wrong account."
        );
    }
    // 400 is the provider saying the request was wrong rather than the key or the network,
    // and its body says which part. That body is worth more than anything that could be
    // written here, so this passes it through instead of paraphrasing it away.
    /* One 400 is worth paraphrasing, because its body names the problem and says nothing
    about the fix. "request (5242 tokens) exceeds the available context size (4096
    tokens)" on a *first* question is not a long conversation -- it is the system prompt
    not fitting, and it will happen again on every question until the model is reloaded.
    An OpenAI-shaped server takes the context from however the model was loaded, not from
    the request, so there is nothing AETHER1 can set to get round it. See `num_ctx` in
    `ollama_payload` for the provider where there is. */
    if lowered.contains("exceeds the available context size")
        || (lowered.contains("context") && lowered.contains("exceed"))
    {
        /* Which program to go and change this in cannot be known from here -- the
        endpoint is the only honest identification -- so both common spellings of the
        same knob are named and the operator picks the one their server has. */
        let where_to = if local {
            " Load the model again with a bigger context -- 8192 or more. On a llama.cpp              server that is `--ctx-size 8192`; in LM Studio it is the context length on              the model's load settings; through Ollama's OpenAI-compatible endpoint it is              the model's `num_ctx`."
        } else {
            ""
        };
        return format!(
            "the server{at} loaded this model with a context too small for a single \
             question: the prompt alone did not fit, so the length of the conversation had \
             nothing to do with it. That context is fixed when the model is loaded rather \
             than per request, so AETHER1 cannot raise it from here.{where_to} The refusal \
             as it arrived: {raw}"
        );
    }
    /* A second 400 worth paraphrasing, for the same reason: the body names the problem
    precisely and the fix is not the one it reads like. An Anthropic key created at the
    organisation level rather than inside a workspace is refused until the request carries
    an `anthropic-workspace-id` header -- which AETHER1 has nowhere to put, since nothing
    in Settings asks for a workspace. So the actionable half is the *other* half of what
    Anthropic says: use a key that is scoped to a workspace. Without this the operator
    reads a header name and reasonably goes looking for a header field. */
    if lowered.contains("anthropic-workspace-id") || lowered.contains("scoped to a workspace") {
        return format!(
            "{named} refused this API key because it belongs to the organisation rather \
             than to one workspace, and a key like that has to name a workspace on every \
             request. AETHER1 has nowhere to put that, so the fix is a different key: \
             create one inside a workspace in the Anthropic console and paste it into the \
             {key_field}. The refusal as it arrived: {raw}"
        );
    }
    if lowered.contains("400") || lowered.contains("invalid_request") {
        return format!("{named}{at} rejected the request itself: {raw}");
    }
    if lowered.contains("404") || lowered.contains("not found") {
        if provider == Provider::Gateway {
            // The id is also how a gateway decides which provider answers, so an id it
            // does not recognise is not just a typo -- it is a model the operator may not
            // have been granted. Both fixes start at the list.
            return "the gateway does not route a model by that name -- pick one from its \
                    model list in Settings, or ask whoever administers it whether you have \
                    access to that model."
                .to_string();
        }
        return format!(
            "{provider} has no model by that name -- check MODEL NAME / ID in Settings."
        );
    }
    if lowered.contains("429") || lowered.contains("too many requests") {
        return format!(
            "{provider} is rate-limiting this key -- wait a moment, or check its quota."
        );
    }
    if lowered.contains("500")
        || lowered.contains("502")
        || lowered.contains("503")
        || lowered.contains("504")
    {
        return format!("{provider} itself returned an error -- nothing here is misconfigured.");
    }
    if lowered.contains("connection refused") || lowered.contains("connectionrefused") {
        if local {
            return format!(
                "nothing is listening at {endpoint} -- is {provider} running, and is that the right port?"
            );
        }
        return format!("the connection to {provider} was refused.");
    }
    if lowered.contains("dns")
        || lowered.contains("resolve")
        || lowered.contains("no such host")
        || lowered.contains("name or service not known")
    {
        return format!(
            "{provider}'s address could not be resolved -- this machine looks offline."
        );
    }
    if lowered.contains("timed out") || lowered.contains("timeout") {
        return if local {
            format!("{provider} did not answer in time -- a large model on modest hardware can take longer than the timeout.")
        } else {
            format!("{provider} did not answer in time.")
        };
    }
    if lowered.contains("certificate") || lowered.contains("tls") || lowered.contains("ssl") {
        return format!(
            "the secure connection to {provider} could not be verified -- often a proxy or antivirus intercepting HTTPS."
        );
    }
    if lowered.contains("api key") || lowered.contains("api_key") {
        return format!(
            "{provider} would not accept the request -- check the {key_field}. ({raw})"
        );
    }

    format!("{provider} could not be reached: {raw}")
}

const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);
/// A stream is alive as long as tokens keep arriving, and a long answer from a local model
/// on modest hardware legitimately outlasts the blocking timeout -- applying 45s to the
/// whole stream would cut off exactly the slow replies streaming exists to make bearable.
const STREAM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// Copy so that a caller can build a variant of one -- the same turn with its images
/// taken out, which is what happens when the model cannot see them -- without restating
/// every field it is not changing. Every field is a reference or a small Copy value.
#[derive(Clone, Copy)]
pub struct ChatContext<'a> {
    pub system_prompt: &'a str,
    pub history: &'a [Message],
    pub prompt: &'a str,
    /// Image attachments for this request only. They are never written into conversation
    /// history or the Memory vault.
    pub images: &'a [MediaAttachment],
    pub agent_name: &'a str,
    /// The tools to offer natively. Empty means send none -- either there are no tools, or
    /// this provider is driven by the text protocol instead and the catalogue is already in
    /// the system prompt.
    pub tools: &'a [crate::tools::ToolSchema],
    /// The tool rounds already taken *this turn*. Providers replay these in their own
    /// shape so the model sees what it asked for and what came back.
    pub exchanges: &'a [Exchange],
    /// How much reasoning to ask this model for. Each provider turns it into whatever its
    /// own API calls that, or into nothing at all where there is no safe way to ask.
    pub reasoning: Reasoning,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MediaAttachment {
    pub mime_type: String,
    pub data_base64: String,
}

/// One tool call as a provider asked for it.
///
/// `id` is the provider's own handle for the call, and the whole reason native tool calling
/// needs a type of its own rather than reusing the text protocol's ToolCall: every provider
/// requires the result to be sent back quoting that id, and a conversation with two calls in
/// flight has no other way to say which answer belongs to which question.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeCall {
    pub id: String,
    pub tool: String,
    pub arguments: Value,
}

/// What one tool produced, paired back to the call that asked for it.
#[derive(Debug, Clone, PartialEq)]
pub struct CallResult {
    pub id: String,
    pub tool: String,
    pub output: String,
}

/// A round of the within-turn tool conversation.
///
/// These live only for the length of a turn. The stored history stays plain text, because
/// a tool round is scaffolding for one answer rather than part of the conversation someone
/// would want to read back later -- and because giving the database a structured message
/// format to support this would be a migration in service of something nobody reads.
#[derive(Debug, Clone, PartialEq)]
pub enum Exchange {
    /// What the model said, and what it asked to run.
    Called {
        text: String,
        calls: Vec<NativeCall>,
    },
    /// What those calls returned, in the same order.
    Returned(Vec<CallResult>),
    /// An answer the program sent back, and why: the model's own words as one assistant
    /// turn, then the program's reason as one user turn. This is how a native turn that has
    /// already been round a tool can be asked to try again -- the reason cannot go where the
    /// text protocol puts it, in the prompt, because the prompt sits *before* the tool
    /// rounds it would be about. See `tools::sources::uncited_notice`.
    Retold { answer: String, notice: String },
}

fn role_for(sender: &str, model_role: &str) -> String {
    if sender == "user" {
        "user".to_string()
    } else {
        model_role.to_string()
    }
}

/// How much of a provider's error body to keep. Enough for the sentence that says what is
/// wrong, short of pasting a wall of JSON into the chat.
const MAX_ERROR_BODY: usize = 600;

/// Turns a non-2xx response into an error that carries what the provider actually said,
/// and notes what its headers said about the allowance it was spent from.
///
/// Every request here is built with `http_status_as_error(false)` so a 400 arrives as a
/// response with a readable body rather than as a bare status code. That body is the whole
/// point: "http status: 400" tells an operator nothing, while the same failure with the
/// body attached says `messages: roles must alternate between "user" and "assistant"`, or
/// names the model that does not exist, or the max_tokens that is too high for it. The
/// status stays in the string too, because `explain_failure` matches on it.
///
/// The provider is taken for the reading, and the reading is taken here rather than at each
/// of the thirteen call sites because this is the one funnel every response passes through
/// -- including the refusals. A 429 is the single most informative response the ledger ever
/// sees, since it carries `retry-after`, and it is exactly the one that would be missed by
/// metering only the replies that worked. See `ledger`.
fn checked(
    provider: Provider,
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    /* A transport error carries the address it failed to reach, and Gemini's address has
    the key in its query string (`?key=...`), so the scrub belongs on this arm too and not
    only on the body. */
    let mut response = response.map_err(|e| crate::secrets::scrub(&e.to_string()))?;
    note_headroom(provider, response.headers());
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }

    /* The scrub goes here, before the body becomes a string anything else reads, because
    this is the one funnel: the operator's copy, the `eprintln!` in `llm::mod`, the
    assistant turn written to `messages` and every later request that replays that turn as
    history all come from what this function returns. Scrubbing at any of those instead
    would be four places to get right, and `messages` is the one that matters most -- a key
    written there outlives `secrets::clear`, and goes back out in the body of every
    following request, to whichever provider is selected by then.

    A gateway echoing the request it refused is the case this is about, and it is not
    hypothetical: an OpenAI-compatible gateway quoting `Authorization: Bearer ...` or a
    `?key=` query back inside `error.message` is a shape several of them ship with. Scrubbed
    by value, not by pattern -- see `secrets::scrub`. */
    let body = response
        .body_mut()
        .read_to_string()
        .map(|body| crate::secrets::scrub(&body))
        .unwrap_or_else(|_| String::new());
    let body = body.trim();
    if body.is_empty() {
        return Err(format!("http status: {}", status.as_u16()));
    }
    let mut shown = body.chars().take(MAX_ERROR_BODY).collect::<String>();
    if body.chars().count() > MAX_ERROR_BODY {
        shown.push_str("...");
    }
    Err(format!("http status: {} -- {shown}", status.as_u16()))
}

/// Hands one response's rate-limit headers to the ledger.
///
/// Best-effort throughout: a header that is not valid UTF-8, a provider that sends none of
/// them, and a lock that cannot be taken all end the same way, with nothing written and the
/// turn proceeding. Nothing about a reply may depend on whether its own metering worked.
fn note_headroom(provider: Provider, headers: &ureq::http::HeaderMap) {
    let now = super::ledger::now();
    let reading = super::ledger::reading_from(
        provider,
        |name| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        },
        now,
    );
    if let Some(reading) = reading {
        super::ledger::note(provider, reading, now);
    }
}

// ------------------------------------------------------------- stream plumbing

/// Reads a response body line by line, handing each to `on_line`. Returning Ok(false) from
/// `on_line` stops early (an explicit end-of-stream marker) without treating it as an error.
fn for_each_line(
    response: ureq::http::Response<ureq::Body>,
    mut on_line: impl FnMut(&str) -> Result<bool, String>,
) -> Result<(), String> {
    let reader = BufReader::new(response.into_body().into_reader());
    for line in reader.lines() {
        let line = line.map_err(|e| format!("stream read failed: {e}"))?;
        if !on_line(&line)? {
            break;
        }
    }
    Ok(())
}

/// The JSON payload of one Server-Sent Event line, or None for the blank lines, comments,
/// and `event:` lines that carry no data. `[DONE]` (the OpenAI-style terminator) is
/// reported as an explicit end rather than as a payload.
enum SseLine<'a> {
    Data(&'a str),
    End,
    Ignore,
}

fn sse_line(line: &str) -> SseLine<'_> {
    match line.strip_prefix("data:") {
        Some(data) => {
            let data = data.trim();
            if data.is_empty() {
                SseLine::Ignore
            } else if data == "[DONE]" {
                SseLine::End
            } else {
                SseLine::Data(data)
            }
        }
        None => SseLine::Ignore,
    }
}

/// What a provider said about the tokens it actually used.
///
/// Every provider here returns real counts, and until now every one of them was thrown
/// away and replaced with a four-characters-per-token guess. The guess is still the
/// fallback -- a server that reports nothing has to produce *some* number -- but it is
/// never presented as if it were measured. See `Metered`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    /// Nanoseconds the model spent generating, when the provider measures it -- Ollama
    /// does. Wall-clock time includes loading the model off disk and waiting in a queue,
    /// so tokens-per-second computed from it understates a fast model on its first reply
    /// and says nothing useful about the hardware.
    pub eval_nanos: Option<u64>,
}

/// A finished call: the text, and whatever the provider was willing to say about its own
/// token use. `usage` is None when it said nothing.
#[derive(Debug, Clone, Default)]
pub struct Completion {
    pub text: String,
    /// The model's own reasoning, kept apart from the answer rather than left in it.
    ///
    /// Empty when the model did not think, was not asked to, or thought where nothing can
    /// see it -- OpenAI's reasoning models bill for thinking tokens and return none of
    /// them. It is never stored in the conversation and never spoken: it is working, not
    /// the reply, and a transcript that keeps it reads as something nobody said.
    pub reasoning: String,
    pub usage: Option<TokenUsage>,
    /// Tools the model asked for through the provider's own tool-calling shape. Empty when
    /// it asked for none, and always empty for providers driven by the text protocol --
    /// those announce their calls inside `text`, which the caller parses instead.
    pub calls: Vec<NativeCall>,
}

/// A stream that produced no text at all is a failure even when the transport succeeded --
/// an empty reply would otherwise reach the operator as silence.
///
/// A turn that asked for a tool and said nothing else is not an empty reply, though -- it
/// is the most ordinary shape there is -- so the emptiness check applies only when there
/// are no calls either.
///
/// Nor is a turn that was only reasoning, and this is the one place that could have
/// reported it as one: a thinking model cut off after `</think>` has said something, it
/// just has not finished saying it. Showing the thought beats "stream ended without any
/// content", which is what the operator used to get.
fn finish_with(
    relay: &mut Relay,
    usage: Option<TokenUsage>,
    calls: Vec<NativeCall>,
) -> Result<Completion, String> {
    let (text, reasoning) = relay.finish();
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() && calls.is_empty() && reasoning.trim().is_empty() {
        return Err("stream ended without any content".to_string());
    }
    Ok(Completion {
        text: trimmed,
        reasoning: reasoning.trim().to_string(),
        usage,
        calls,
    })
}

// ---------------------------------------------------------------- Reasoning

/// The tag pairs a model wraps its reasoning in when the server hands it back inside the
/// answer rather than in a field of its own. qwen3, deepseek-r1 and the rest of the local
/// thinking models all do this, and llama.cpp, LM Studio and Ollama-without-`think` all
/// pass it straight through -- which is how `<think>` ended up on screen as if it were the
/// reply. Longest-first is not needed here: `<think>` is not a prefix of `<thinking>`,
/// because of the closing bracket.
const THOUGHT_TAGS: [(&str, &str); 2] = [("<think>", "</think>"), ("<thinking>", "</thinking>")];

/// How much of its own reasoning the model is asked to do, and to show.
///
/// `Auto` is the default and the reason this is five values rather than a checkbox. Asking
/// for reasoning is not free and not universally safe: Ollama refuses `think` outright for
/// a model that cannot do it, an older OpenAI-compatible server can 400 on a field it has
/// never heard of, and Anthropic and Gemini both bill for thinking tokens. So `Auto` means
/// "take the reasoning whenever the model offers it, and switch thinking on only where
/// doing so cannot break or bill anything" -- which turns out to cover the case that
/// matters on this machine, a local thinking model that was already thinking and was
/// writing `<think>` into the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reasoning {
    /// Never ask. A model that thinks anyway still has its thinking taken out of the
    /// answer -- it is simply not shown. Keeping it in would put `<think>` in the
    /// transcript and in the tool parser's way, which is what this whole change is about.
    Off,
    #[default]
    Auto,
    Low,
    Medium,
    High,
}

impl Reasoning {
    pub fn from_setting(key: &str) -> Reasoning {
        match key.trim().to_lowercase().as_str() {
            "off" | "none" | "false" => Reasoning::Off,
            "low" => Reasoning::Low,
            "medium" | "on" | "true" => Reasoning::Medium,
            "high" | "max" => Reasoning::High,
            // Including the empty string and anything unrecognised: a setting nobody has
            // touched, or one written by a newer build, should leave the sensible default
            // in place rather than silently turning reasoning off.
            _ => Reasoning::Auto,
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Reasoning::Off => "off",
            Reasoning::Auto => "auto",
            Reasoning::Low => "low",
            Reasoning::Medium => "medium",
            Reasoning::High => "high",
        }
    }

    /// Whether the operator wants to see reasoning at all. False only for `Off`.
    pub fn shown(self) -> bool {
        self != Reasoning::Off
    }

    /// The effort level, for providers that take one. None under `Auto` on purpose: the
    /// field itself is what an older server rejects, so the safe default is to send none
    /// and keep whatever the model does by default.
    pub fn effort(self) -> Option<&'static str> {
        match self {
            Reasoning::Low => Some("low"),
            Reasoning::Medium => Some("medium"),
            Reasoning::High => Some("high"),
            Reasoning::Off | Reasoning::Auto => None,
        }
    }

    /// Anthropic's thinking budget in tokens. Its minimum is 1024, and the budget has to
    /// leave room under `max_tokens` for the answer itself -- a budget equal to the cap is
    /// a reply that thinks and then has nothing left to say with.
    fn anthropic_budget(self) -> Option<u32> {
        match self {
            Reasoning::Low => Some(1024),
            Reasoning::Medium => Some(4096),
            Reasoning::High => Some(6144),
            Reasoning::Off | Reasoning::Auto => None,
        }
    }

    /// Gemini's `thinkingBudget`, in the same spirit.
    fn gemini_budget(self) -> Option<i64> {
        match self {
            Reasoning::Low => Some(1024),
            Reasoning::Medium => Some(8192),
            Reasoning::High => Some(24576),
            Reasoning::Off | Reasoning::Auto => None,
        }
    }
}

/// Pulls the reasoning out of an answer that has it written inline.
///
/// Streaming is the whole difficulty: `<think>` can arrive split across two deltas, so the
/// same trick `FenceFilter` uses applies -- hold back anything that could still turn out to
/// be the beginning of a tag, and release it once it cannot. Getting this wrong in the
/// cheap way (strip the tags at the end of the turn) would put the reasoning on screen as
/// the answer for as long as the model took to think, which on a 7B is most of the turn.
#[derive(Default)]
struct ThoughtSplitter {
    holding: String,
    /// Which pair of tags is open, as an index into `THOUGHT_TAGS`, so the closer looked
    /// for is the one belonging to the opener that was actually seen.
    inside: Option<usize>,
}

/// One delta, taken apart.
#[derive(Default, PartialEq, Debug)]
struct Split {
    answer: String,
    thought: String,
}

impl ThoughtSplitter {
    fn push(&mut self, delta: &str) -> Split {
        self.holding.push_str(delta);
        let mut out = Split::default();

        loop {
            match self.inside {
                Some(open) => {
                    let close = THOUGHT_TAGS[open].1;
                    match self.holding.find(close) {
                        Some(end) => {
                            out.thought.push_str(&self.holding[..end]);
                            self.holding = self.holding[end + close.len()..].to_string();
                            self.inside = None;
                        }
                        None => {
                            let keep = partial_tag_len(&self.holding, &[close]);
                            let release = self.holding.len() - keep;
                            out.thought.push_str(&self.holding[..release]);
                            self.holding = self.holding[release..].to_string();
                            return out;
                        }
                    }
                }
                None => {
                    let found = THOUGHT_TAGS
                        .iter()
                        .enumerate()
                        .filter_map(|(index, (open, _))| {
                            self.holding.find(open).map(|at| (at, index))
                        })
                        .min();
                    match found {
                        Some((at, index)) => {
                            out.answer.push_str(&self.holding[..at]);
                            self.holding =
                                self.holding[at + THOUGHT_TAGS[index].0.len()..].to_string();
                            self.inside = Some(index);
                        }
                        None => {
                            let openers: Vec<&str> =
                                THOUGHT_TAGS.iter().map(|(open, _)| *open).collect();
                            let keep = partial_tag_len(&self.holding, &openers);
                            let release = self.holding.len() - keep;
                            out.answer.push_str(&self.holding[..release]);
                            self.holding = self.holding[release..].to_string();
                            return out;
                        }
                    }
                }
            }
        }
    }

    /// Whatever is still held when the model stops talking.
    ///
    /// An unterminated block counts as reasoning rather than as answer. A thinking model
    /// cut off mid-thought has produced no answer at all, and releasing half a thought into
    /// the reply -- which is what dropping this on the answer side would do -- is how
    /// `<think>` reached the screen in the first place.
    fn finish(&mut self) -> Split {
        let held = std::mem::take(&mut self.holding);
        if self.inside.is_some() {
            Split {
                answer: String::new(),
                thought: held,
            }
        } else {
            Split {
                answer: held,
                thought: String::new(),
            }
        }
    }
}

/// The longest proper prefix of any of `tags` that is a suffix of `text`.
///
/// Every tag is ASCII, so a suffix that matches one ends on a character boundary and the
/// caller can slice at it -- the same reason `partial_fence_len` can do this.
fn partial_tag_len(text: &str, tags: &[&str]) -> usize {
    let bytes = text.as_bytes();
    let longest = tags.iter().map(|tag| tag.len()).max().unwrap_or(0);
    for len in (1..longest).rev() {
        if bytes.len() < len {
            continue;
        }
        let tail = &bytes[bytes.len() - len..];
        if tags
            .iter()
            .any(|tag| tag.len() > len && tag.as_bytes()[..len] == *tail)
        {
            return len;
        }
    }
    0
}

/// The two things a model says, on their way to two different places.
///
/// Every provider writes through this rather than straight to a sink, which is what makes
/// "the reasoning is not the answer" true in one place instead of four. Text handed to
/// `say` goes through the splitter, so a model that writes `<think>` inline is divided
/// exactly like one whose server reports thinking in a field of its own -- and the
/// `thinking` channel exists for the servers that do.
///
/// It accumulates as well as forwarding, so the completion's text is by construction the
/// same text the sink saw. Keeping the two in step by hand is what went wrong often enough
/// elsewhere in this file to be worth designing out.
pub struct Relay<'a> {
    answer: Option<Sink<'a>>,
    thought: Option<Sink<'a>>,
    /// Off entirely under `Reasoning::Off`: the thinking is still taken out of the answer,
    /// it just never reaches a sink or the completion.
    show: bool,
    split: ThoughtSplitter,
    text: String,
    reasoning: String,
}

impl<'a> Relay<'a> {
    pub fn new(answer: Sink<'a>, thought: Sink<'a>, show: bool) -> Relay<'a> {
        Relay {
            answer: Some(answer),
            thought: Some(thought),
            show,
            split: ThoughtSplitter::default(),
            text: String::new(),
            reasoning: String::new(),
        }
    }

    /// A relay with nowhere to stream to, for the blocking paths. It still splits, so a
    /// non-streamed reply from a thinking model is taken apart the same way.
    pub fn quiet(show: bool) -> Relay<'a> {
        Relay {
            answer: None,
            thought: None,
            show,
            split: ThoughtSplitter::default(),
            text: String::new(),
            reasoning: String::new(),
        }
    }

    /// Text from the provider's answer channel, which may have reasoning written into it.
    pub fn say(&mut self, delta: &str) {
        let split = self.split.push(delta);
        self.note_thought(&split.thought);
        if !split.answer.is_empty() {
            self.text.push_str(&split.answer);
            if let Some(sink) = self.answer.as_deref_mut() {
                sink(&split.answer);
            }
        }
    }

    /// Text the provider has already split out of its reasoning, pushed through without
    /// the splitter. Used on the non-streaming retry: that path's text came back from a
    /// relay of its own, so running it through this one's half-open state would be wrong.
    pub fn answered(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.text.push_str(text);
        if let Some(sink) = self.answer.as_deref_mut() {
            sink(text);
        }
    }

    /// The answer so far, for deciding whether a failed stream can be retried.
    pub fn so_far(&self) -> &str {
        &self.text
    }

    /// Reasoning the provider reported in a field of its own -- Ollama's `thinking`,
    /// OpenAI's `reasoning_content`, Anthropic's `thinking_delta`, a Gemini thought part.
    /// It never goes through the splitter: it is already separated, and a `<think>` tag
    /// inside it would be the model quoting one.
    pub fn thinking(&mut self, delta: &str) {
        self.note_thought(delta);
    }

    fn note_thought(&mut self, delta: &str) {
        if delta.is_empty() || !self.show {
            return;
        }
        self.reasoning.push_str(delta);
        if let Some(sink) = self.thought.as_deref_mut() {
            sink(delta);
        }
    }

    /// Releases anything the splitter was holding and hands back both halves.
    ///
    /// Takes `&mut self` rather than consuming, because the providers are handed a relay by
    /// reference -- one relay spans the retry from the streaming path to the blocking one,
    /// so that an answer half-streamed before a failure is not counted twice.
    fn finish(&mut self) -> (String, String) {
        let tail = self.split.finish();
        if !tail.answer.is_empty() {
            self.text.push_str(&tail.answer);
            if let Some(sink) = self.answer.as_deref_mut() {
                sink(&tail.answer);
            }
        }
        let thought = tail.thought;
        self.note_thought(&thought);
        (
            std::mem::take(&mut self.text),
            std::mem::take(&mut self.reasoning),
        )
    }
}

// ---------------------------------------------------------------- Ollama
//
// Driven through `/api/chat`, not `/api/generate`.
//
// `/api/generate` takes one `prompt` string, so the only way to give it a conversation was
// to flatten the whole thing into a fake transcript -- "USER: ...\nA1: ..." -- and hand it
// over as a single user turn. Two things followed from that, and both were reported as the
// product not working:
//
//   * The model's own chat template was applied to the transcript rather than to the turns
//     inside it. A model trained to answer the last user message instead saw a block of
//     dialogue, and answered the way a model does when it is asked to continue a script:
//     echoing the question back, inventing the next few turns, losing the system prompt.
//   * There is no `tools` field on `/api/generate` at all. Every local model was therefore
//     on the fenced-text protocol whatever it was capable of, and a 7B asked to emit JSON
//     in a fence mostly does not -- so the companion could not search the web, and said so
//     in whatever words it liked.
//
// `/api/chat` takes `messages` with roles, `tools` in the same shape OpenAI uses, and
// `tool_calls` back on the assistant message. So a model Ollama reports as tool-capable
// gets real tool calling, and every model gets its own template applied to real turns.
//
// `num_ctx` is set explicitly for the same class of reason. Ollama's default context is
// 4096 tokens regardless of what the model can do, and AETHER1's system prompt (persona,
// telemetry, the code graph, the tool rules) plus eight messages of history goes past that
// on a long conversation. What falls off the front when it does is the system prompt --
// so the model stopped knowing it had tools, or who it was, for reasons nothing reported.

/// How much context to ask a local model for when its own limit is larger.
///
/// Context is memory: a 128K window on a 7B is several gigabytes of KV cache, and asking
/// for it on a 16GB card to hold a chat is how a model ends up swapping to CPU and taking
/// a minute a reply. 16K is comfortably more than a system prompt plus a tool round plus
/// the history AETHER1 sends, which is the whole requirement.
///
/// A **baseline** rather than a ceiling, and the rename is the point. It is the right figure
/// for the server this module drives -- Ollama keys a loaded instance on its options, so a
/// larger window is a second copy of the model on the card -- and it is wrong as a statement
/// about local inference in general, which is what it had quietly become. An engine that
/// takes its context per launch says so with `fit::ContextPolicy`, and nothing in this file
/// changes.
const LOCAL_CTX_BASELINE: u64 = crate::fit::CTX_BASELINE as u64;

/// The floor, for a model that reports something tiny or reports nothing at all. Ollama's
/// own default is 4096 and that is the number that was overflowing.
const LOCAL_CTX_FLOOR: u64 = crate::fit::CTX_FLOOR as u64;

#[derive(Serialize)]
struct OllamaOptions {
    temperature: f32,
    top_p: f32,
    num_ctx: u64,
}

#[derive(Serialize)]
struct OllamaChatRequest {
    model: String,
    messages: Vec<OllamaMessage>,
    stream: bool,
    options: OllamaOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<OpenAiToolDef>>,
    /// Sent only when the server has told us this model can think -- see
    /// `LocalFacts::thinking`, which comes off the same `/api/show` capabilities list the
    /// tool support is read from. Ollama rejects the field outright for a model without
    /// the capability ("does not support thinking"), so sending it blind would break every
    /// existing local setup to gain a feature on some of them.
    ///
    /// `Some(false)` is not the same as `None` and is the real off switch: a thinking
    /// model thinks by default, so turning reasoning off means saying so.
    #[serde(skip_serializing_if = "Option::is_none")]
    think: Option<bool>,
}

/// One message in Ollama's chat shape. Images ride on the message they belong to as bare
/// base64, and a tool result is role `tool` with the name of the tool that produced it --
/// Ollama has no call ids, so the name is what pairs a result to its question.
#[derive(Serialize, Clone, Debug)]
struct OllamaMessage {
    role: String,
    content: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    images: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_name: Option<String>,
}

impl OllamaMessage {
    fn plain(role: &str, content: String) -> OllamaMessage {
        OllamaMessage {
            role: role.to_string(),
            content,
            images: Vec::new(),
            tool_calls: None,
            tool_name: None,
        }
    }
}

/// A tool call as Ollama reports it. No id and no streamed fragments: the whole call
/// arrives in one object, and `arguments` is a JSON *object* rather than the string
/// OpenAI sends.
#[derive(Deserialize, Default, Clone)]
struct OllamaToolCall {
    #[serde(default)]
    function: OllamaCallFunction,
}

#[derive(Deserialize, Default, Clone)]
struct OllamaCallFunction {
    #[serde(default)]
    name: String,
    #[serde(default)]
    arguments: Value,
}

#[derive(Deserialize, Default)]
struct OllamaChatMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    tool_calls: Option<Vec<OllamaToolCall>>,
    /// Ollama's own channel for reasoning, filled when `think` was sent. A field beside
    /// `content` rather than inside it, which is the one thing that makes this provider's
    /// split trustworthy: no tag parsing is involved.
    #[serde(default)]
    thinking: String,
}

#[derive(Deserialize, Default)]
struct OllamaResponse {
    /// `/api/chat` answers under `message`; the field is optional because the final object
    /// of a stream carries only the counts.
    #[serde(default)]
    message: Option<OllamaChatMessage>,
    /// Only on the final object of a stream (and on a non-streamed reply), which is why
    /// each is an Option rather than a count that happens to be zero most of the time.
    #[serde(default)]
    prompt_eval_count: Option<u64>,
    #[serde(default)]
    eval_count: Option<u64>,
    #[serde(default)]
    eval_duration: Option<u64>,
    /// Per-token log probabilities, present only when the request asked for them -- which
    /// only the judge does. Absent entirely on a server too old to know the field, and
    /// that absence is the whole fail-safe: no logprobs means no confidence, and no
    /// confidence means the router never abstains. See `Confidence`.
    #[serde(default)]
    logprobs: Option<Vec<TokenLogprob>>,
}

impl OllamaResponse {
    fn usage(&self) -> Option<TokenUsage> {
        self.eval_count.map(|completion_tokens| TokenUsage {
            prompt_tokens: self.prompt_eval_count.unwrap_or(0),
            completion_tokens,
            eval_nanos: self.eval_duration,
        })
    }

    fn text(&self) -> &str {
        self.message
            .as_ref()
            .map(|m| m.content.as_str())
            .unwrap_or("")
    }

    /// The reasoning on this object, which is empty on every object of a stream but the
    /// ones the model was still thinking on.
    fn thought(&self) -> &str {
        self.message
            .as_ref()
            .map(|m| m.thinking.as_str())
            .unwrap_or("")
    }

    /// The calls on this object, given positional ids. Ollama issues none, and the loop
    /// that sends results back needs something to pair them with.
    fn calls(&self, from: usize) -> Vec<NativeCall> {
        self.message
            .as_ref()
            .and_then(|m| m.tool_calls.as_ref())
            .map(|calls| {
                calls
                    .iter()
                    .enumerate()
                    .map(|(index, call)| NativeCall {
                        id: format!("call_{}", from + index),
                        tool: call.function.name.clone(),
                        arguments: if call.function.arguments.is_null() {
                            Value::Object(Default::default())
                        } else {
                            call.function.arguments.clone()
                        },
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn ollama_payload(
    model: &str,
    ctx: &ChatContext,
    stream: bool,
    facts: LocalFacts,
) -> OllamaChatRequest {
    let model = if model.is_empty() { "llama3.1" } else { model };

    let mut messages = vec![OllamaMessage::plain(
        "system",
        ctx.system_prompt.to_string(),
    )];
    for msg in ctx.history {
        messages.push(OllamaMessage::plain(
            &role_for(&msg.sender, "assistant"),
            msg.text.clone(),
        ));
    }
    messages.push(OllamaMessage {
        role: "user".to_string(),
        content: ctx.prompt.to_string(),
        images: ctx
            .images
            .iter()
            .map(|image| image.data_base64.clone())
            .collect(),
        tool_calls: None,
        tool_name: None,
    });

    // This turn's tool rounds, replayed in Ollama's shape so the model sees what it asked
    // for and what came back.
    for exchange in ctx.exchanges {
        match exchange {
            Exchange::Called { text, calls } => messages.push(OllamaMessage {
                role: "assistant".to_string(),
                content: text.clone(),
                images: Vec::new(),
                tool_calls: Some(
                    calls
                        .iter()
                        .map(|call| {
                            json!({"function": {"name": call.tool, "arguments": call.arguments}})
                        })
                        .collect(),
                ),
                tool_name: None,
            }),
            Exchange::Returned(results) => {
                for result in results {
                    messages.push(OllamaMessage {
                        role: "tool".to_string(),
                        content: result.output.clone(),
                        images: Vec::new(),
                        tool_calls: None,
                        tool_name: Some(result.tool.clone()),
                    });
                }
            }
            Exchange::Retold { answer, notice } => {
                messages.push(OllamaMessage::plain("assistant", answer.clone()));
                messages.push(OllamaMessage::plain("user", notice.clone()));
            }
        }
    }

    OllamaChatRequest {
        model: model.to_string(),
        messages,
        stream,
        options: OllamaOptions {
            temperature: 0.7,
            top_p: 0.9,
            num_ctx: local_context_window(facts.context_tokens, local_context_room(facts)),
        },
        // From the probe rather than from the caller: `tools` above is decided the same
        // way, off the same cached body, so the two cannot disagree about one model.
        think: facts
            .thinking
            .unwrap_or(false)
            .then(|| ctx.reasoning.shown()),
        tools: (!ctx.tools.is_empty()).then(|| {
            ctx.tools
                .iter()
                .map(|t| OpenAiToolDef {
                    kind: "function",
                    function: OpenAiFunctionDef {
                        name: t.name,
                        description: t.description,
                        parameters: t.input_schema.clone(),
                    },
                })
                .collect()
        }),
    }
}

fn ollama_url(endpoint: &str) -> String {
    format!("{}/api/chat", endpoint.trim_end_matches('/'))
}

/// One request to `/api/chat`, with the same bargain `openai_send` makes for `tools`.
///
/// `/api/show` capabilities are how this path is *supposed* to learn whether a model can
/// take a tool list, and against Ollama itself that works. It is not the only thing that
/// answers on this shape: an `/api/chat`-compatible server that has no `/api/show`, or has
/// one that overstates the model, used to end the turn with nothing -- the request was
/// refused for carrying `tools` and there was no second attempt. A harness that writes a
/// whole model off because the server would not carry one field is the failure this
/// exists to prevent, so the field is dropped, the refusal is remembered per
/// endpoint+model exactly as the OpenAI-shaped path remembers it, and the turn carries on
/// over the fenced text protocol instead.
fn ollama_send(
    endpoint: &str,
    timeout: std::time::Duration,
    payload: &mut OllamaChatRequest,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    /* The memo is consulted here as well as by `native_tools_for`, and not only as a
    belt. Everything above this line can rebuild the payload after the decision was
    taken -- the retry that drops streaming does exactly that -- and a rebuilt payload
    carries a tool list the server has already refused. One request, wasted, at the
    heaviest size the body ever reaches. */
    if payload.tools.is_some() && refused_tools(endpoint, &payload.model) {
        payload.tools = None;
    }
    let once = |payload: &OllamaChatRequest| {
        checked(
            Provider::Ollama,
            crate::net::post(&ollama_url(endpoint), "the model was not asked")?
                .config()
                .timeout_global(Some(timeout))
                .http_status_as_error(false)
                .build()
                .send_json(payload),
        )
    };
    match once(payload) {
        Err(refusal) if payload.tools.is_some() && refused_the_tools_field(&refusal) => {
            remember_tool_refusal(endpoint, &payload.model);
            payload.tools = None;
            once(payload)
        }
        other => other,
    }
}

/// The context size to ask for: the smallest of what the model was built with, what
/// AETHER1 will ever ask for, and **what this machine has room for once the weights are
/// paid for**.
///
/// The third of those is the one that was missing, and #249 is what missing it costs. A
/// 27B at IQ2_XS on a 16GB card was handed a window sized from system memory, the cache did
/// not fit beside the weights, Ollama moved layers onto the processor, and a greeting took
/// 167 seconds. Nothing in this function knew the model's size or the card's, so nothing
/// in it could have refused.
///
/// `room` is `fit::plan(...).context` for this model on this machine, and `None` means
/// *unknown* -- an older server that does not report `details`, or no reading of the
/// machine -- in which case the first two clamps stand alone, exactly as before. It does
/// **not** mean "nothing fits": a caller whose plan says nothing fits still has to ask for
/// something, and `fit::CTX_FLOOR` is what it asks for while the picker says why.
///
/// It stays a pure function of its arguments, and stays the *only* place the figure is
/// decided. That second part is the lesson of #249 rather than a tidiness preference: the
/// server-wide `OLLAMA_CONTEXT_LENGTH` was a second number deciding the same thing, the
/// looser of the two won, and `local_server` now asserts it can never exceed this ceiling.
pub fn local_context_window(reported: Option<u64>, room: Option<u32>) -> u64 {
    let by_model = match reported {
        Some(limit) if limit > 0 => limit
            .min(LOCAL_CTX_BASELINE)
            .max(limit.min(LOCAL_CTX_FLOOR)),
        _ => LOCAL_CTX_FLOOR,
    };
    match room {
        Some(room) => by_model.min(u64::from(room)),
        None => by_model,
    }
}

/// The window this machine has room for, for one model on one local server.
///
/// The bridge between the pure arithmetic in `fit` and the two cached probes that feed it,
/// kept here so `local_context_window` can stay a function of numbers. `None` whenever
/// anything it needs is missing, which is the value that leaves the old behaviour in place.
pub fn local_context_room(facts: LocalFacts) -> Option<u32> {
    /* The model's own limit belongs in the plan, not only in the clamp afterwards. Both
    were already applied -- but in that order the plan sizes the cache for a window the
    model cannot open, so a model reporting 4K was shown the memory cost of 16K and then
    served 4K. The figure beside "it fits" has to be the figure for the window that will
    actually be asked for, which is the whole premise of this module.

    Bounded by the baseline here because this reader is Ollama's: a larger window is a
    second copy of the model on the card, which is #249. An engine that holds its context
    per launch passes its own reported figure and gets it. */
    let policy = match facts.context_tokens {
        Some(limit) if limit > 0 => crate::fit::ContextPolicy::UpTo(
            u32::try_from(limit.min(LOCAL_CTX_BASELINE)).unwrap_or(crate::fit::CTX_BASELINE),
        ),
        _ => crate::fit::ContextPolicy::Baseline,
    };
    crate::fit::plan_with(facts.model?, this_machine(), policy).context
}

/// This machine's memory, read once.
///
/// Probing the cards costs a syscall sweep and the answer does not change while the program
/// runs, so it is read on first use and kept. It sits in front of a reply, which is the
/// same reason every other probe in this file is cached.
fn this_machine() -> crate::fit::Machine {
    static MACHINE: std::sync::LazyLock<crate::fit::Machine> =
        std::sync::LazyLock::new(|| crate::fit::Machine {
            ram_total_gb: crate::llm::Telemetry::snapshot().ram_total_gb,
            vram_gb: crate::gpu::dedicated(&crate::gpu::detect()).and_then(|gpu| gpu.vram_gb),
        });
    *MACHINE
}

pub fn call_ollama(endpoint: &str, model: &str, ctx: &ChatContext) -> Result<Completion, String> {
    // Ollama on loopback or on the LAN is what local-only mode exists to keep working,
    // and the gate judges that by the endpoint rather than by the provider's name: an
    // `endpoint` pointing at a rented box is outbound traffic whatever it is running.
    let mut payload = ollama_payload(model, ctx, false, ollama_facts(endpoint, model));
    let response: OllamaResponse = ollama_send(endpoint, CALL_TIMEOUT, &mut payload)?
        .into_body()
        .read_json()
        .map_err(|e| e.to_string())?;

    // Through a relay even with nowhere to stream to: a model that writes `<think>` into
    // its answer does it on the blocking path too, and the two paths must not disagree
    // about what the answer was.
    let mut relay = Relay::quiet(ctx.reasoning.shown());
    relay.thinking(response.thought());
    relay.say(response.text());
    finish_with(&mut relay, response.usage(), response.calls(0))
}

/// Ollama streams newline-delimited JSON rather than SSE: one object per token, each with
/// the incremental text under `message.content`.
pub fn stream_ollama(
    endpoint: &str,
    model: &str,
    ctx: &ChatContext,
    relay: &mut Relay,
) -> Result<Completion, String> {
    let mut payload = ollama_payload(model, ctx, true, ollama_facts(endpoint, model));
    let response = ollama_send(endpoint, STREAM_TIMEOUT, &mut payload)?;

    let mut usage = None;
    let mut calls: Vec<NativeCall> = Vec::new();
    for_each_line(response, |line| {
        let line = line.trim();
        if line.is_empty() {
            return Ok(true);
        }
        let chunk: OllamaResponse = serde_json::from_str(line)
            .map_err(|e| format!("unparseable chunk from Ollama: {e}"))?;
        // Thinking first: a thinking model streams its whole thought before the first word
        // of the answer, and both can land in one object on the boundary between them.
        relay.thinking(chunk.thought());
        relay.say(chunk.text());
        // Unlike OpenAI, a call is not fragmented across chunks -- it arrives whole, on
        // whichever object the model finished it on, so each one is appended as it lands.
        calls.extend(chunk.calls(calls.len()));
        // The counts ride on the last object of the stream, so this overwrites nothing.
        if let Some(reported) = chunk.usage() {
            usage = Some(reported);
        }
        Ok(true)
    })?;

    finish_with(relay, usage, calls)
}

// -------------------------------------------------- OpenAI-compatible (OpenAI, Groq, LM Studio)

#[derive(Serialize, Clone, PartialEq, Eq, Debug)]
struct ChatMessage {
    role: String,
    content: String,
}

/// Asks an OpenAI-compatible server to append a usage object to the stream. Sent only to
/// the two providers that document supporting it (see `openai_payload`): an older or
/// homegrown local server can reject a request outright for carrying a field it does not
/// know, and breaking a working local setup to gain a token count would be a poor trade --
/// especially since for a local model the number that matters is throughput, which is
/// measured here regardless.
#[derive(Serialize)]
struct OpenAiStreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
struct OpenAiRequest {
    model: String,
    messages: Vec<OpenAiMessage>,
    temperature: f32,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<OpenAiStreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<OpenAiToolDef>>,
    /// OpenAI's own name for how hard to think, which Groq and most gateways have adopted.
    /// Sent only at an explicit level and only to the providers that document it -- see
    /// `takes_reasoning_effort`. LM Studio is deliberately never asked: it is the local
    /// one, most likely to be an older build or a look-alike, and a 400 there costs a
    /// working setup to gain a field whose effect we cannot see anyway.
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'static str>,
}

#[derive(Serialize)]
struct OpenAiToolDef {
    #[serde(rename = "type")]
    kind: &'static str,
    function: OpenAiFunctionDef,
}

#[derive(Serialize)]
struct OpenAiFunctionDef {
    name: &'static str,
    description: &'static str,
    parameters: Value,
}

/// One message in the OpenAI shape. An ordinary turn is role + content; an assistant turn
/// that asked for tools also carries `tool_calls`; a result is role `tool` with the
/// `tool_call_id` it answers. Every field but the role is skipped when absent, because
/// sending `"tool_calls": null` is not the same as sending nothing.
#[derive(Serialize, Clone, Debug)]
struct OpenAiMessage {
    role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
}

impl OpenAiMessage {
    fn plain(role: &str, content: String) -> OpenAiMessage {
        OpenAiMessage {
            role: role.to_string(),
            content: Some(json!(content)),
            tool_calls: None,
            tool_call_id: None,
        }
    }

    fn with_images(role: &str, content: &str, images: &[MediaAttachment]) -> OpenAiMessage {
        let mut parts = vec![json!({"type": "text", "text": content})];
        parts.extend(images.iter().map(|image| json!({
            "type": "image_url",
            "image_url": {"url": format!("data:{};base64,{}", image.mime_type, image.data_base64)},
        })));
        OpenAiMessage {
            role: role.to_string(),
            content: Some(Value::Array(parts)),
            tool_calls: None,
            tool_call_id: None,
        }
    }
}

/// A tool call as the API returns it, streamed or not.
///
/// `index` is what stitches a streamed call together: the arguments arrive as fragments
/// across many chunks and `id` is only sent on the first of them, so the index is the only
/// field present on every fragment.
#[derive(Deserialize, Default, Clone)]
struct OpenAiToolCallChunk {
    #[serde(default)]
    index: u64,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<OpenAiFunctionChunk>,
}

#[derive(Deserialize, Default, Clone)]
struct OpenAiFunctionChunk {
    #[serde(default)]
    name: Option<String>,
    /// A JSON *string*, not an object -- and only a fragment of one while streaming.
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Deserialize, Default, Clone, Copy)]
struct OpenAiUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

impl From<OpenAiUsage> for TokenUsage {
    fn from(u: OpenAiUsage) -> TokenUsage {
        TokenUsage {
            prompt_tokens: u.prompt_tokens,
            completion_tokens: u.completion_tokens,
            eval_nanos: None,
        }
    }
}

#[derive(Deserialize)]
struct OpenAiChoiceMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<OpenAiToolCallChunk>>,
    /// Two spellings because the shape was extended by other people: DeepSeek, vLLM, LM
    /// Studio and llama.cpp settled on `reasoning_content`, OpenRouter on `reasoning`.
    /// Reading both costs nothing and is the difference between a reasoning panel that
    /// works on a given server and one that does not.
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
}

#[derive(Deserialize)]
struct OpenAiChoice {
    message: OpenAiChoiceMessage,
}

#[derive(Deserialize)]
struct OpenAiResponse {
    choices: Vec<OpenAiChoice>,
    #[serde(default)]
    usage: Option<OpenAiUsage>,
}

#[derive(Deserialize)]
struct OpenAiStreamDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<OpenAiToolCallChunk>>,
    /// As on `OpenAiChoiceMessage`: both spellings in use.
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
}

#[derive(Deserialize)]
struct OpenAiStreamChoice {
    #[serde(default)]
    delta: Option<OpenAiStreamDelta>,
}

#[derive(Deserialize)]
struct OpenAiStreamChunk {
    #[serde(default)]
    choices: Vec<OpenAiStreamChoice>,
    /// Arrives on a final chunk of its own, with an empty `choices`, and only when
    /// `stream_options.include_usage` was sent.
    #[serde(default)]
    usage: Option<OpenAiUsage>,
}

/// What a local model can actually do, as the server itself describes it.
///
/// Every field is optional because every field is something a particular server may not
/// report, and the point of this whole change is to stop presenting a guess as a fact. A
/// missing number is shown as missing rather than filled in with a plausible default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LocalCapability {
    /// How many tokens of context the model was built with.
    pub context_tokens: Option<u64>,
    /// "7B", "13B" -- the parameter count as the server spells it.
    pub parameter_size: Option<String>,
    /// "Q4_K_M" and friends. Together with the parameter size this is most of what decides
    /// whether a reply will be fast and shallow or slow and careful.
    pub quantization: Option<String>,
    /// The window AETHER1 will actually ask this server for, which is rarely the one
    /// above.
    ///
    /// Without it the panel showed `context_tokens` alone and was read as a statement
    /// about how the app is running -- an operator on an Intel iGPU saw "256k" beside a
    /// machine at 94% memory and concluded, reasonably and wrongly, that AETHER1 had
    /// opened a quarter-million-token window on a laptop. What it had opened was 16,384:
    /// `local_context_window` clamps the model's own figure to the ceiling and then to
    /// what `fit` says this machine has room for. Both numbers are worth showing; only
    /// one of them is a fact about this turn.
    ///
    /// `None` when the model's size is not known well enough to size a window, which is
    /// the same condition that leaves `local_context_window` clamping on the first two
    /// terms alone.
    pub window_tokens: Option<u64>,
}

impl LocalCapability {
    fn is_empty(&self) -> bool {
        self == &LocalCapability::default()
    }
}

#[derive(Serialize)]
struct OllamaShowRequest<'a> {
    model: &'a str,
}

/// Asks Ollama what a model is: its context length, parameter count and quantisation.
///
/// The context length lives under an architecture-prefixed key -- `llama.context_length`,
/// `qwen2.context_length`, `gemma3.context_length` -- so rather than keeping a list of
/// architectures that would be out of date by the next release, any key ending in
/// `.context_length` counts.
///
/// Returns None when the server is not Ollama, is not running, or says nothing useful.
/// Deliberately short-timeout: this is decoration on a telemetry panel, and it must never
/// be the reason a reply feels slow.
pub fn ollama_capability(endpoint: &str, model: &str) -> Option<LocalCapability> {
    let body = ollama_show(endpoint, model)?;
    let details = body.get("details");
    let capability = LocalCapability {
        context_tokens: context_length_of(&body),
        parameter_size: details
            .and_then(|d| d.get("parameter_size"))
            .and_then(|v| v.as_str())
            .map(str::to_string),
        quantization: details
            .and_then(|d| d.get("quantization_level"))
            .and_then(|v| v.as_str())
            .map(str::to_string),
        // Filled in below, deliberately after the emptiness test: it is derived rather
        // than reported, so a server that said nothing must not be made to look like a
        // server that said one thing.
        window_tokens: None,
    };

    // Nothing known is not the same as a model with no properties; say so with None.
    if capability.is_empty() {
        return None;
    }
    /* The same reader as the request uses, off the same cached probe, for the reason
    stated all over this file: two readers of one fact are two answers waiting to
    disagree, and a panel that disagreed with the request would be worse than a panel
    that said nothing. */
    let facts = ollama_facts(endpoint, model);
    Some(LocalCapability {
        window_tokens: Some(local_context_window(
            facts.context_tokens,
            local_context_room(facts),
        )),
        ..capability
    })
}

/// Asks LM Studio how big a window it has actually opened for the model it has loaded.
///
/// This exists because `window_tokens` was `None` for every provider except Ollama, and the
/// consequence was not cosmetic: the conversation budget needs a window, and without one the
/// turn fell back to `HISTORY_ROWS_BLIND` -- eight stored messages, four exchanges, for ever,
/// whatever the server could have held. Driven against a stub server on 2026-12-12: the
/// twelfth question in a session went out with the first seven exchanges missing.
///
/// The OpenAI-compatible surface that `endpoint` points at cannot answer the question --
/// `/v1/models` carries an id and nothing else, which is what `loaded_models` says in its
/// own header. LM Studio's native REST API can, on `/api/v0/models`, and it is a measured
/// fact rather than a table of guesses: `loaded_context_length` is the window the server has
/// opened right now, and `max_context_length` the most that model could be given.
///
/// Unlike Ollama, AETHER1 does not *choose* this window -- there is no `num_ctx` to send on
/// the OpenAI shape, so the server's figure is the truth and this must not raise it to
/// `LOCAL_CTX_FLOOR` the way `local_context_window` does for a figure AETHER1 asks for.
///
/// **Nor lower it, as of this change.** An opened window was being clamped down to
/// `LOCAL_CTX_BASELINE`, and the reason given for the clamp was the reason not to have it:
/// AETHER1 does not choose this window, so the baseline -- which exists because Ollama keys
/// a loaded instance on its options and a larger window is a second copy of the model on the
/// card -- decides nothing here. The memory was already spent by LM Studio when it loaded
/// the model, before AETHER1 said a word. Holding the conversation to 16K of a window the
/// operator opened at 64K was paying the cost and declining the benefit: the turn dropped
/// exchanges a server sitting right there would have carried.
///
/// So the two figures are read for what they are. `loaded_context_length` is a *measurement*
/// of memory already allocated and is used whole. `max_context_length` is a statement about
/// what the model could be given, which is a different kind of fact: a model that is listed
/// but not loaded has not had that window opened for it, nothing here can open it, and
/// sending a conversation sized for it would cost the turn. So that one is still held to the
/// baseline, and the clamp stays exactly where it is true.
pub fn lmstudio_capability(endpoint: &str, model: &str) -> Option<LocalCapability> {
    lmstudio_capability_of(&lmstudio_models(endpoint)?, model)
}

/// The reading half of `lmstudio_capability`, kept a free function over the server's answer
/// so the shape is testable on a machine with no LM Studio on it.
fn lmstudio_capability_of(body: &serde_json::Value, model: &str) -> Option<LocalCapability> {
    let entry = body
        .get("data")?
        .as_array()?
        .iter()
        .find(|m| m.get("id").and_then(|v| v.as_str()) == Some(model))?;
    let read = |key: &str| entry.get(key).and_then(|v| v.as_u64()).filter(|n| *n > 0);
    let max = read("max_context_length");
    // The opened window first, the model's own ceiling only as a fallback: a model that is
    // listed but not loaded has no opened window, and its maximum is the honest answer about
    // what it would be given. Only the fallback is clamped -- see the header.
    let window = match read("loaded_context_length") {
        Some(opened) => opened,
        None => max?.min(LOCAL_CTX_BASELINE),
    };
    Some(LocalCapability {
        context_tokens: max,
        parameter_size: None,
        quantization: entry
            .get("quantization")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        window_tokens: Some(window),
    })
}

/// LM Studio's own model list, which lives beside the OpenAI-compatible one rather than in it.
///
/// The stored endpoint ends in `/v1` because that is what the chat requests need, so the
/// native API is reached by stepping back out of it.
fn lmstudio_models(endpoint: &str) -> Option<serde_json::Value> {
    let root = endpoint
        .trim_end_matches('/')
        .trim_end_matches("/v1")
        .trim_end_matches('/');
    let url = format!("{root}/api/v0/models");
    crate::net::get(&url, "the model was not asked")
        .ok()?
        .config()
        .timeout_global(Some(std::time::Duration::from_millis(2500)))
        .build()
        .call()
        .ok()?
        .into_body()
        .read_json()
        .ok()
}

/// The window to assume for a cloud model that cannot be asked how big its own is.
///
/// This was `CLOUD_CTX_ASSUMED`, one constant equal to `LOCAL_CTX_BASELINE`, and the comment
/// on it called that a floor while the code used it as a ceiling. The consequence was
/// measurable: a Claude turn with 200K of window carried sixteen thousand tokens of it, and a
/// conversation started being cut at around the twentieth question against a provider that
/// would have held hundreds. The baseline it borrowed is an *Ollama* figure -- it is there
/// because Ollama keys a loaded instance on its options, so a bigger window is a second copy
/// of the model on a 16GB card. None of that is true of a provider on the other side of the
/// internet, where the window costs this machine nothing at all.
///
/// So the figure floats with the environment instead, which here means the provider named.
/// Each of these is the documented minimum of that provider's current line, not a per-model
/// table -- a table of model ids is the thing that goes stale in a shipped binary, while "no
/// Claude model is smaller than 200K" stays true as models are added:
///
///   * Anthropic 200K (<https://docs.claude.com/en/docs/about-claude/models/overview>)
///   * OpenAI 128K, the smallest window in its current line
///   * Gemini 1M (<https://ai.google.dev/gemini-api/docs/models>)
///
/// The direction of the risk has not changed -- a window claimed too *large* is not a smaller
/// memory but a refused turn -- and that is why this change comes with `refused_for_length`.
/// A figure here is a starting assumption, a refusal is a measurement, and the measurement
/// wins from the moment it arrives: an operator who names a legacy model with a smaller
/// window gets one corrected turn rather than a conversation permanently held to 16K.
///
/// Two providers are still left out, both for the same reason as before. `Gateway` forwards
/// to anything, so nothing here could be true of it. `Groq` hosts whatever its catalogue
/// holds at the time, some of it with an 8K window, and this cannot tell which -- so a Groq
/// turn keeps the blind path, which says that is what it is doing rather than saying nothing.
/// Both now learn their real window from a refusal like everything else, which is the answer
/// the old comment asked for and could not give.
fn cloud_ctx_floor(provider: Provider) -> Option<u64> {
    let floor = match provider {
        Provider::Anthropic => 200_000,
        Provider::OpenAi => 128_000,
        Provider::Gemini => 1_000_000,
        _ => return None,
    };
    // Never below the window a local model would be given: these are floors under providers
    // larger than this machine, and a floor that undercut the baseline would be a bug in the
    // table rather than a fact about the provider.
    Some(floor.max(LOCAL_CTX_BASELINE))
}

/// The window for a provider that does not answer a probe. See `cloud_ctx_floor`.
pub fn declared_window(provider: Provider) -> Option<u64> {
    match provider {
        Provider::Anthropic | Provider::OpenAi | Provider::Gemini => cloud_ctx_floor(provider),
        // Not unknown by accident: a gateway's window is a property of whatever is behind it,
        // and Groq's of whichever model in its catalogue was named. See `cloud_ctx_floor`.
        Provider::Gateway | Provider::Groq => None,
        // Probed rather than assumed -- `ollama_capability`, `lmstudio_capability`.
        Provider::Ollama | Provider::LmStudio => None,
        // Never leaves the process.
        Provider::Offline => None,
    }
}

/// Windows a provider has itself named, by refusing a turn for being too long.
///
/// Keyed on endpoint and model like `TOOL_FIELD`, and cleared by the same
/// `forget_local_facts` -- an operator who has changed their server or their model is asking
/// for everything cached about it to be dropped, and a window learned from the old one is
/// part of that.
///
/// Process-lifetime rather than stored: it is a correction to an assumption, not a setting,
/// and a figure learned from one provider's refusal should not outlive the run that saw it.
static WINDOW_LIMIT: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<(String, String), u64>>,
> = std::sync::LazyLock::new(Default::default);

/// The window this provider has said it has, in the only way most of them ever say it.
///
/// `None` until a turn has been refused for length, which is the usual case and the reason
/// `declared_window` exists at all.
pub fn learned_window(endpoint: &str, model: &str) -> Option<u64> {
    WINDOW_LIMIT.lock().ok().and_then(|seen| {
        seen.get(&(endpoint.to_string(), model.to_string()))
            .copied()
    })
}

/// Records a window a provider named while refusing a turn, keeping the smaller of it and
/// anything already learned.
///
/// Smaller wins because the figures come from refusals: two different refusals mean two
/// different limits were hit, and the one that still refuses is the one that binds.
pub fn remember_window_limit(endpoint: &str, model: &str, tokens: u64) {
    if let Ok(mut seen) = WINDOW_LIMIT.lock() {
        seen.entry((endpoint.to_string(), model.to_string()))
            .and_modify(|known| *known = (*known).min(tokens))
            .or_insert(tokens);
    }
}

/// The window a provider named while refusing a turn for being too long, if that is what
/// this refusal was.
///
/// **The measurement that makes a floating cap safe.** Every provider that will not report a
/// context length up front reports it the moment one is exceeded, in the error body -- and in
/// three different sentences:
///
///   * OpenAI: `This model's maximum context length is 8192 tokens, however you requested
///     10000 tokens`
///   * Anthropic: `prompt is too long: 215000 tokens > 200000 maximum`
///   * Gemini: `The input token count (1189051) exceeds the maximum number of tokens
///     allowed (1000000)`
///
/// Each names two figures, what was sent and what is allowed, and **the allowed one is always
/// the smaller** -- necessarily, because the request was refused for exceeding it. So the
/// rule is the smallest plausible figure in the message, which needs no per-provider
/// pattern and is not a guess about wording. It also makes a stray large number harmless: a
/// model id with a date in it cannot win a minimum.
///
/// Narrow in two ways, deliberately. The message must say what kind of refusal it is, so a
/// 400 about a model name is left alone. And a figure below `LOCAL_CTX_FLOOR` is ignored
/// rather than believed: that is where HTTP status codes and version numbers live, and a
/// window genuinely that small cannot carry this app's own prompt, so nothing is gained by
/// recording it and a wrong small figure would cut every later turn to nothing.
pub fn refused_for_length(error: &str) -> Option<u64> {
    let lowered = error.to_lowercase();
    let about_length = [
        "context length",
        "context window",
        "context_length_exceeded",
        "maximum context",
        "too long",
        "token count",
        "tokens allowed",
        "maximum number of tokens",
    ]
    .iter()
    .any(|phrase| lowered.contains(phrase));
    if !about_length {
        return None;
    }
    lowered
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|run| run.parse::<u64>().ok())
        .filter(|figure| *figure >= LOCAL_CTX_FLOOR)
        .min()
}

/// What a local model can be asked to do, as its own server describes it.
///
/// Two questions, both of which AETHER1 was previously guessing the answer to:
///
///   * **Can it call tools?** Ollama answers this directly -- `/api/show` returns a
///     `capabilities` array, and `"tools"` is in it exactly when the model ships a template
///     that can emit a tool call. A model without one cannot be made to by any amount of
///     prompting, and the companion needs to know which of the two protocols it is on
///     *before* it writes its system prompt.
///   * **How much context has it got?** For `num_ctx`, which Ollama otherwise defaults to
///     4096 whatever the model was built with.
///
/// `None` for either means the server did not say -- an older Ollama, or something else
/// answering on the port. A missing answer is never filled in with a plausible one.
/* No `Eq`: the model's size is a pair of floating-point figures, and a size is a thing to
compare approximately or not at all. Nothing compares these for equality outside tests. */
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LocalFacts {
    pub tools: Option<bool>,
    pub context_tokens: Option<u64>,
    /// What the weights weigh and how many parameters a token routes through -- the two
    /// figures `fit` needs to say how much room is left for a window.
    ///
    /// Read off the same `/api/show` body as everything else here, for the reason the
    /// `thinking` note gives: one request, one reader, so two facts about one model cannot
    /// disagree. `None` for a server too old to report `details`, and then the window is
    /// clamped by what the model says and nothing else -- exactly what it was before.
    pub model: Option<crate::fit::Model>,
    /// Whether the model can reason, read off the same `capabilities` list as `tools` and
    /// with the same three answers. Deliberately here rather than probed separately: it is
    /// the same request to the same endpoint, and two readers of one fact are two answers
    /// waiting to disagree.
    pub thinking: Option<bool>,
    /// Whether the model can see an image, off the same `capabilities` list and with the
    /// same three answers.
    ///
    /// This one is read because of a desktop log of 2026-11-03: a message with a
    /// screenshot attached went to a text-only model, Ollama answered
    /// `400 {"error":"Multimodal data provided, but model does not support multimodal
    /// requests."}`, and the whole turn fell through to the offline persona's canned line
    /// about connecting a model -- on a machine with a model connected and answering. The
    /// server knew the model was blind before the request was built, and nothing asked it.
    pub vision: Option<bool>,
}

/// Probes cost a round trip, and the answer is a property of the model rather than of the
/// turn, so each (endpoint, model) pair is asked once per process. The negative answer is
/// cached too: a model that cannot call tools would otherwise be re-probed on every
/// message of a conversation that is already slower for being on the text protocol.
static LOCAL_FACTS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, LocalFacts>>,
> = std::sync::LazyLock::new(Default::default);

/// Asks Ollama what one model can do, once per process.
///
/// Nothing here can fail loudly: this runs in front of a reply, and a probe that could
/// refuse a question would be a worse bug than the one it exists to fix. A server that is
/// not Ollama, is not running, or is too old to report capabilities produces
/// `LocalFacts::default()`, which puts the model on the fenced-text protocol with the
/// floor context -- exactly what every local model got before this existed.
pub fn ollama_facts(endpoint: &str, model: &str) -> LocalFacts {
    if model.trim().is_empty() {
        return LocalFacts::default();
    }
    let key = format!("{endpoint}\u{1f}{model}");
    if let Some(known) = LOCAL_FACTS.lock().ok().and_then(|c| c.get(&key).copied()) {
        return known;
    }

    let facts = probe_ollama_facts(endpoint, model).unwrap_or_default();
    if let Ok(mut cache) = LOCAL_FACTS.lock() {
        cache.insert(key, facts);
    }
    facts
}

fn probe_ollama_facts(endpoint: &str, model: &str) -> Option<LocalFacts> {
    let body = ollama_show(endpoint, model)?;
    Some(LocalFacts {
        // Present and not containing "tools" is a real answer -- this model cannot. Absent
        // entirely is no answer, and stays None rather than becoming a false.
        tools: capability_of(&body, "tools"),
        thinking: capability_of(&body, "thinking"),
        vision: capability_of(&body, "vision"),
        context_tokens: context_length_of(&body),
        model: model_size_of(&body, model),
    })
}

/// Whether an `/api/show` body says this model has one named capability -- `tools`, or
/// `thinking`.
///
/// Three answers, not two. `capabilities` present and containing the name is yes; present
/// and not containing it is a real no, and no amount of prompting will change it; absent
/// altogether is an older Ollama that does not report capabilities, which is not the same
/// as a no and must not be recorded as one.
///
/// For `thinking` the distinction is not only tidiness: Ollama refuses a request carrying
/// `think` for a model without the capability, so "did not say" has to mean "do not ask".
fn capability_of(body: &serde_json::Value, name: &str) -> Option<bool> {
    body.get("capabilities")
        .and_then(|c| c.as_array())
        .map(|list| list.iter().any(|c| c.as_str() == Some(name)))
}

/// Whether this model is known to be unable to see an image, before a request carrying one
/// is built.
///
/// Only Ollama answers this, and only for a server new enough to report capabilities. The
/// honest reading of silence is "ask and find out": a model the server says nothing about
/// may well be able to see, and refusing to send an image to it would break vision on
/// every older install to avoid one error message. `refused_images` is the other half --
/// what to do when the asking is what produced the answer.
pub fn known_blind_to_images(provider: Provider, endpoint: &str, model: &str) -> bool {
    provider == Provider::Ollama && ollama_facts(endpoint, model).vision == Some(false)
}

/// Whether a provider's refusal is it saying this model cannot take an image.
///
/// Deliberately narrow, in the same spirit as the `reasoning_effort` check: the body has to
/// be about the image. A blanket "retry 400s with less in them" would hide a wrong model
/// name behind a second, identical failure.
pub fn refused_images(raw: &str) -> bool {
    let lowered = raw.to_lowercase();
    (lowered.contains("multimodal") || lowered.contains("image") || lowered.contains("vision"))
        && (lowered.contains("does not support")
            || lowered.contains("not support")
            || lowered.contains("unsupported")
            || lowered.contains("invalid"))
}

/// Clears the cache, for a settings change that could have changed the answer -- pulling a
/// newer tag of the same name, or restarting Ollama after an upgrade.
pub fn forget_local_facts() {
    if let Ok(mut cache) = LOCAL_FACTS.lock() {
        cache.clear();
    }
    if let Ok(mut seen) = TOOL_FIELD.lock() {
        seen.clear();
    }
    if let Ok(mut seen) = WINDOW_LIMIT.lock() {
        seen.clear();
    }
}

/// How big the model is, out of an `/api/show` body and the name it was asked about: what
/// it weighs, and how much of it a token actually uses.
///
/// Ollama reports `details.parameter_size` ("8.0B", "30.5B") and
/// `details.quantization_level` ("Q4_K_M"), which multiply out to the weights through the
/// same table the Hugging Face tab sizes a download with -- so the figure the picker
/// promised and the figure the window is chosen from come from one place.
///
/// The **active** count is not reported at all, and it is the one the cache is sized by.
/// It lives in the tag instead: `qwen3:30b-a3b` carries its own answer, which is why the
/// name is read here as well as the body. Costing a 30B-A3B's cache at thirty billion is
/// the one mistake in this file that would refuse a model that fits comfortably.
///
/// `None` unless both halves are there. Half a fit is not a fit, and a window sized from a
/// weight invented out of a missing quantisation would be worse than the clamp it replaced.
fn model_size_of(body: &serde_json::Value, name: &str) -> Option<crate::fit::Model> {
    let details = body.get("details")?.as_object()?;
    let text = |key: &str| details.get(key).and_then(serde_json::Value::as_str);
    let (total, active_from_size) = crate::hf::parameters_billions(text("parameter_size")?)?;

    /* `parameter_size` is the whole model and says nothing about routing, so a
    mixture-of-experts arrives from the body looking dense. The tag is where the `a3b`
    lives, so read it too and take the smaller of the two answers -- a tag that mentions no
    routing leaves the body's figure alone. */
    let mut active = match crate::hf::parameters_billions(name) {
        Some((_, from_name)) => active_from_size.min(from_name),
        None => active_from_size,
    };

    /* And a published figure, where this build carries one, overrides both -- because
    neither of the two answers above is right for Liquid's LFM2.5. `lfm2.5:latest` and
    `lfm2.5:8b`, the tags an `ollama pull lfm2.5` actually leaves behind, carry no routing
    at all and so leave the body's dense 8.3B standing; `lfm2.5:8b-a1b` carries a figure
    rounded down from the 1.5B on the card, and rounding an active count *down* under-sizes
    the cache, which is the direction #249 made expensive. See `hf::published_active_b`,
    which is also where the rounding is sourced. */
    if let Some(published) = crate::hf::published_active_b(name, total) {
        active = published;
    }

    crate::fit::Model::from_quant(total, active, text("quantization_level")?)
}

/// The context length out of an `/api/show` body.
///
/// The key is architecture-prefixed -- `llama.context_length`, `qwen2.context_length`,
/// `gemma3.context_length` -- so rather than keeping a list of architectures that would be
/// out of date by the next release, any key ending in `.context_length` counts.
fn context_length_of(body: &serde_json::Value) -> Option<u64> {
    body.get("model_info")
        .and_then(|info| info.as_object())
        .and_then(|info| {
            info.iter()
                .find(|(key, _)| key.ends_with(".context_length"))
                .and_then(|(_, value)| value.as_u64())
        })
}

/// One `/api/show` call. Deliberately short-timeout: every caller is decoration or a
/// decision with a safe default, and none of them may be the reason a reply feels slow.
fn ollama_show(endpoint: &str, model: &str) -> Option<serde_json::Value> {
    let url = format!("{}/api/show", endpoint.trim_end_matches('/'));
    crate::net::post(&url, "the model was not asked")
        .ok()?
        .config()
        .timeout_global(Some(std::time::Duration::from_millis(2500)))
        .build()
        .send_json(OllamaShowRequest { model })
        .ok()?
        .into_body()
        .read_json()
        .ok()
}

/// Which models the local server has in memory right now.
///
/// Ollama answers this on `/api/ps`, and it is the difference between a judgment that costs
/// nothing and one that costs a model load. The first desktop log of the Auto router timed
/// out on every message because nothing asked this question: the router picked the smallest
/// *installed* model, which on a machine with one large model resident meant reading a
/// second one off disk -- and, on a card with no room for both, evicting the model the
/// reply was about to use.
///
/// Empty rather than an error when the server does not answer, including for LM Studio,
/// which has no equivalent endpoint in the OpenAI-compatible surface this talks to. Empty
/// means "nothing known to be loaded", which only ever makes a caller more cautious.
/// Deliberately short-timeout: this runs in front of a reply, and a probe that stalls has
/// cost more than the knowledge is worth.
pub fn loaded_models(provider: Provider, endpoint: &str) -> Vec<String> {
    if provider != Provider::Ollama {
        return Vec::new();
    }
    let url = format!("{}/api/ps", endpoint.trim_end_matches('/'));
    let Some(body) = crate::net::get(&url, "the server was not asked what it has loaded")
        .ok()
        .and_then(|request| {
            request
                .config()
                .timeout_global(Some(std::time::Duration::from_millis(2500)))
                .build()
                .call()
                .ok()
        })
        .and_then(|response| response.into_body().read_json::<Value>().ok())
    else {
        return Vec::new();
    };
    body.get("models")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .filter_map(|model| model.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// How much video memory the local server is holding right now, in gigabytes.
///
/// The other half of `loaded_models`: which models are resident answers "will this cost a
/// load", and this answers "will loading it turn something else out". Ollama reports
/// `size_vram` per resident model on `/api/ps`, which is the figure that matters rather
/// than `size` -- a model partly on the processor is only occupying the card with the part
/// that is on it.
///
/// Zero when the server does not answer, is not Ollama, or is holding nothing. Zero always
/// makes a caller *less* cautious, so it is the wrong way to be wrong -- but the
/// alternative is refusing to answer a question whose answer is usually zero, and the
/// caller's own `fit::Plan` has already settled whether the model fits the card at all.
/// Deliberately short-timeout, for the reason `loaded_models` gives.
pub fn resident_vram_gb(endpoint: &str) -> f64 {
    let url = format!("{}/api/ps", endpoint.trim_end_matches('/'));
    let Some(body) = crate::net::get(&url, "the server was not asked what it has loaded")
        .ok()
        .and_then(|request| {
            request
                .config()
                .timeout_global(Some(std::time::Duration::from_millis(2500)))
                .build()
                .call()
                .ok()
        })
        .and_then(|response| response.into_body().read_json::<Value>().ok())
    else {
        return 0.0;
    };
    body.get("models")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .filter_map(|model| model.get("size_vram").and_then(Value::as_u64))
                .map(|bytes| bytes as f64 / 1_000_000_000.0)
                .sum()
        })
        .unwrap_or(0.0)
}

/// The model a provider answers with when the operator has named none.
///
/// The same defaults the payload builders already apply, named in one place so a picker can
/// *show* what it is about to use rather than leaving the box empty and letting the
/// builder decide out of sight. Empty for the two local providers and for a gateway, all
/// three of which are a specific machine's business: a local server's models are whatever
/// was pulled onto it, and a gateway's ids are whatever an administrator connected, so an
/// invented one is a 404 with a confusing message on it.
pub fn default_model_for(provider: Provider) -> &'static str {
    match provider {
        Provider::OpenAi => "gpt-4o-mini",
        Provider::Groq => "llama-3.3-70b-versatile",
        Provider::Gemini => "gemini-2.0-flash",
        Provider::Anthropic => "claude-opus-5",
        Provider::Ollama | Provider::LmStudio | Provider::Gateway | Provider::Offline => "",
    }
}

/// The per-provider base URL and the model to use when none is configured.
fn openai_defaults(provider: Provider, endpoint: &str) -> (&str, &str) {
    match provider {
        Provider::OpenAi => (
            "https://api.openai.com/v1",
            default_model_for(Provider::OpenAi),
        ),
        Provider::Groq => (
            "https://api.groq.com/openai/v1",
            default_model_for(Provider::Groq),
        ),
        Provider::LmStudio => {
            let ep = if endpoint.is_empty() {
                "http://localhost:1234/v1"
            } else {
                endpoint
            };
            (ep, "local-model")
        }
        // A gateway gets no default model on purpose. Every other provider here has one
        // model it is overwhelmingly likely to be asked for, so a default is a helpful
        // guess; a gateway's model list is whatever an administrator connected, the model
        // id is what tells it which provider to route to, and an invented id is a 404
        // with a confusing message on it. `gateway_model` turns the empty case into a
        // refusal that names the setting instead.
        Provider::Gateway => (endpoint, ""),
        _ => (endpoint, "gpt-3.5-turbo"),
    }
}

fn openai_payload(
    provider: Provider,
    endpoint: &str,
    model: &str,
    ctx: &ChatContext,
    stream: bool,
) -> (String, OpenAiRequest) {
    let (base_endpoint, default_model) = openai_defaults(provider, endpoint);
    let model = if model.is_empty() {
        default_model
    } else {
        model
    };
    let url = format!("{}/chat/completions", base_endpoint.trim_end_matches('/'));

    let mut messages = vec![OpenAiMessage::plain(
        "system",
        ctx.system_prompt.to_string(),
    )];
    for msg in ctx.history {
        messages.push(OpenAiMessage::plain(
            &role_for(&msg.sender, "assistant"),
            msg.text.clone(),
        ));
    }
    messages.push(if ctx.images.is_empty() {
        OpenAiMessage::plain("user", ctx.prompt.to_string())
    } else {
        OpenAiMessage::with_images("user", ctx.prompt, ctx.images)
    });

    // This turn's tool rounds. Unlike Anthropic, results are separate messages rather than
    // blocks inside one -- one `tool` message per call, each quoting the id it answers.
    for exchange in ctx.exchanges {
        match exchange {
            Exchange::Called { text, calls } => messages.push(OpenAiMessage {
                role: "assistant".to_string(),
                content: (!text.trim().is_empty()).then(|| json!(text)),
                tool_calls: Some(
                    calls
                        .iter()
                        .map(|call| {
                            json!({
                                "id": call.id,
                                "type": "function",
                                "function": {
                                    "name": call.tool,
                                    // Arguments go back as the JSON *string* they arrived as.
                                    "arguments": call.arguments.to_string(),
                                },
                            })
                        })
                        .collect(),
                ),
                tool_call_id: None,
            }),
            Exchange::Returned(results) => {
                for result in results {
                    messages.push(OpenAiMessage {
                        role: "tool".to_string(),
                        content: Some(json!(result.output)),
                        tool_calls: None,
                        tool_call_id: Some(result.id.clone()),
                    });
                }
            }
            Exchange::Retold { answer, notice } => {
                messages.push(OpenAiMessage::plain("assistant", answer.clone()));
                messages.push(OpenAiMessage::plain("user", notice.clone()));
            }
        }
    }

    (
        url,
        OpenAiRequest {
            model: model.to_string(),
            messages,
            temperature: 0.7,
            stream,
            stream_options: if stream && reports_stream_usage(provider) {
                Some(OpenAiStreamOptions {
                    include_usage: true,
                })
            } else {
                None
            },
            tools: (!ctx.tools.is_empty()).then(|| {
                ctx.tools
                    .iter()
                    .map(|t| OpenAiToolDef {
                        kind: "function",
                        function: OpenAiFunctionDef {
                            name: t.name,
                            description: t.description,
                            parameters: t.input_schema.clone(),
                        },
                    })
                    .collect()
            }),
            reasoning_effort: takes_reasoning_effort(provider)
                .then(|| ctx.reasoning.effort())
                .flatten(),
        },
    )
}

/// Rebuilds calls from the fragments a stream delivers them in.
///
/// Everything is keyed by `index` because that is the only field present on every fragment:
/// `id` and `name` arrive once, at the start, and the arguments arrive as a run of partial
/// JSON strings that are not parseable until the last one has landed.
#[derive(Default)]
struct OpenAiCallBuilder {
    parts: std::collections::BTreeMap<u64, (String, String, String)>,
}

impl OpenAiCallBuilder {
    fn absorb(&mut self, chunks: &[OpenAiToolCallChunk]) {
        for chunk in chunks {
            let slot = self.parts.entry(chunk.index).or_default();
            if let Some(id) = &chunk.id {
                slot.0 = id.clone();
            }
            if let Some(function) = &chunk.function {
                if let Some(name) = &function.name {
                    slot.1 = name.clone();
                }
                if let Some(arguments) = &function.arguments {
                    slot.2.push_str(arguments);
                }
            }
        }
    }

    fn finish(self) -> Result<Vec<NativeCall>, String> {
        self.parts
            .into_values()
            .map(|(id, tool, arguments)| {
                Ok(NativeCall {
                    id,
                    tool,
                    arguments: parse_arguments(&arguments)?,
                })
            })
            .collect()
    }
}

/// Whether this provider reports the time it spent generating, as distinct from the time
/// the request took.
///
/// Only Ollama does, via `eval_duration` on the final object of its stream. It is the one
/// clock that measures the model rather than the machine's disk and queue, so it is the
/// only one the speed scoreboard will accept a sample from -- and the panel needs to be
/// able to say "this provider cannot be timed" rather than leaving an empty board
/// unexplained.
pub fn reports_generation_time(provider: Provider) -> bool {
    matches!(provider, Provider::Ollama)
}

/// Whether this provider documents `reasoning_effort` on a chat completion.
///
/// Gateways are included because the field is what a gateway is for: it passes the request
/// on to a provider that does understand it, and a gateway that does not simply ignores
/// unknown fields. LM Studio is excluded for the reason given on the field itself.
fn takes_reasoning_effort(provider: Provider) -> bool {
    matches!(
        provider,
        Provider::OpenAi | Provider::Groq | Provider::Gateway
    )
}

/// Whether asking for `Reasoning::Off` instead of `current` would actually change the
/// request that goes out.
///
/// Auto's line tells the operator it asked for a direct answer, and that claim has to be
/// true on the wire -- the never-fabricate rule applies to what Aurora1 says about itself
/// first. It is not true everywhere:
///
/// * On every provider addressed by `reasoning_effort`, and on Anthropic's and Gemini's
///   thinking budgets, **`Off` and `Auto` are the same request** -- both send nothing, on
///   purpose, because the field itself is what an older server rejects. So there is only
///   something to take away where the operator named an effort.
/// * LM Studio is never asked for either, by the rule on `takes_reasoning_effort`, so
///   nothing Auto decides can shorten a turn there.
/// * Ollama is the case this exists for: `think: Some(false)` is a real off switch
///   whatever the effort was -- but it is only sent for a model the server says can
///   think, so the caller has to look that up and pass it, because only the caller knows
///   which model the turn landed on.
pub fn off_is_a_different_request(
    provider: Provider,
    current: Reasoning,
    ollama_can_think: bool,
) -> bool {
    match provider {
        Provider::Ollama => current.shown() && ollama_can_think,
        Provider::LmStudio => false,
        _ => current.effort().is_some(),
    }
}

/// Whether this provider documents `stream_options.include_usage`. LM Studio is left out
/// deliberately: it is the local one, it is the one most likely to be an older build or a
/// look-alike server, and a rejected request there costs a working setup.
fn reports_stream_usage(provider: Provider) -> bool {
    matches!(provider, Provider::OpenAi | Provider::Groq)
}

/// The one place an OpenAI-shaped request is built, for every provider that speaks that
/// shape -- which is why the choice of gate belongs here rather than at the two call
/// sites. `docs/HOW_THIS_IS_BUILT.md` asks for the check at the chokepoint every call
/// passes through, and this is it.
///
/// A gateway forwards, so its gate is `net::post_forwarding`, which does not care that
/// the address might be loopback. Everything else is judged on its address as usual. See
/// `net::require_forwarding` for why the distinction exists.
fn openai_request(
    provider: Provider,
    url: &str,
    api_key: &str,
    timeout: std::time::Duration,
) -> Result<ureq::RequestBuilder<ureq::typestate::WithBody>, String> {
    let gated = if provider == Provider::Gateway {
        crate::net::post_forwarding(url, "the model was not asked")
    } else {
        crate::net::post(url, "the model was not asked")
    };
    let mut request = gated?
        .config()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json");
    if !api_key.is_empty() {
        request = request.header("Authorization", format!("Bearer {api_key}"));
    }
    Ok(request)
}

/// Whether a refusal is the provider objecting to `reasoning_effort` specifically.
///
/// Deliberately narrow. The field name has to be in the body, so a 400 about anything else
/// is left alone and reaches the operator as itself -- a blanket "retry 400s without the
/// extras" would hide a wrong model name behind a second identical failure.
/// Servers that answered a request carrying `tools` by rejecting the field.
///
/// Keyed on endpoint and model, like `LOCAL_FACTS`, and cleared by the same
/// `forget_local_facts` -- an operator who has changed something and reopened the hub is
/// asking for everything cached about their server to be dropped, and this is that.
///
/// Three states, not two, and the third is what makes `probe_tool_field` affordable: a
/// *yes* has to be remembered as well as a no, or the probe would run again every turn
/// against every server that does carry the field.
static TOOL_FIELD: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<(String, String), bool>>,
> = std::sync::LazyLock::new(Default::default);

/// Whether this server has already said it cannot take a `tools` field for this model.
///
/// The question `native_tools_for` asks about an OpenAI-shaped server that has no
/// capability endpoint to probe. Unknown means yes: a server is asked rather than assumed
/// about, and it gets to say no once.
pub fn refused_tools(endpoint: &str, model: &str) -> bool {
    tool_field_known(endpoint, model) == Some(false)
}

/// What this server has already said about carrying a `tools` field for this model, or
/// `None` when it has not been asked.
pub fn tool_field_known(endpoint: &str, model: &str) -> Option<bool> {
    TOOL_FIELD.lock().ok().and_then(|seen| {
        seen.get(&(endpoint.to_string(), model.to_string()))
            .copied()
    })
}

fn remember_tool_field(endpoint: &str, model: &str, carries: bool) {
    if let Ok(mut seen) = TOOL_FIELD.lock() {
        seen.insert((endpoint.to_string(), model.to_string()), carries);
    }
}

/// `remember_tool_refusal` for a test in a sibling module, which cannot reach a private
/// function here. Deliberately not `pub` beyond the crate and not used outside tests: the
/// refusal is something a server says, and nothing but a real refusal should record one.
#[cfg(test)]
pub fn remember_tool_refusal_for_test(endpoint: &str, model: &str) {
    remember_tool_refusal(endpoint, model);
}

fn remember_tool_refusal(endpoint: &str, model: &str) {
    remember_tool_field(endpoint, model, false);
}

/// Serialises the tests that write and clear the two memos above.
///
/// `LOCAL_FACTS` and `TOOL_FIELD` are one map each for the whole process, and
/// `forget_local_facts` clears all of both -- which is right for the program, where it runs
/// when the operator has changed a server, and wrong for a test run, where several tests
/// hold opinions about those maps at once. Without this, one test's `forget_local_facts` is
/// another test's refusal gone between recording it and asserting it, and the failure lands
/// on whichever test lost the race. Every test that touches either map takes this first and
/// holds it for its whole body.
///
/// Poisoning is stepped over deliberately: a test that panicked while holding this has
/// already failed, and letting it fail the rest would hide which one it was.
#[cfg(test)]
pub fn local_facts_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCAL_FACTS_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCAL_FACTS_TESTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Settles, before a turn's prompt is written, whether this server will carry a `tools`
/// field for this model.
///
/// The reason this exists rather than letting the send path find out: **the protocol has
/// to be decided before the system prompt is built, because the prompt is half of the
/// protocol.** A turn that attaches native tools writes `native_instructions`, which
/// deliberately leaves out the tool catalogue and the fenced-call rules -- they would be a
/// second, incompatible description of tools the model can already see. So a refusal
/// discovered *during* the round leaves the retry in the worst of both worlds: no tools on
/// the request, and a prompt that never told the model fenced calls were an option. The
/// model answers in prose, the turn looks like a model that would not call a tool, and the
/// operator is told as much. That is the exact mistake this whole change is about.
///
/// One tiny request, at most once per endpoint and model, and only for the two local
/// shapes that cannot be asked any other way. `/api/show` answers for Ollama whenever it
/// answers at all; this is for the server that has no such endpoint, or has one that
/// overstates its model. Nothing is generated: the request asks for a single token and the
/// reply is thrown away. Only the question "did the field come back refused?" is kept.
///
/// A failure that is *not* about the field -- unreachable, wrong model name, a timeout --
/// records nothing. The server has not answered the question, and guessing an answer here
/// would pin a turn to the text protocol over a dropped packet.
pub fn probe_tool_field(
    provider: Provider,
    endpoint: &str,
    api_key: &str,
    model: &str,
) -> Option<bool> {
    if let Some(known) = tool_field_known(endpoint, model) {
        return Some(known);
    }
    let only = [probe_tool()];
    let probe = ChatContext {
        system_prompt: "",
        history: &[],
        prompt: "hi",
        images: &[],
        agent_name: "",
        tools: &only,
        exchanges: &[],
        reasoning: Reasoning::Off,
    };
    let refused = match provider {
        Provider::Ollama => {
            let mut payload = ollama_payload(model, &probe, false, LocalFacts::default());
            payload.options.num_ctx = LOCAL_CTX_FLOOR;
            send_once_for_probe(provider, || {
                Ok(
                    crate::net::post(&ollama_url(endpoint), "the server was not asked")?
                        .config()
                        .timeout_global(Some(PROBE_TIMEOUT))
                        .http_status_as_error(false)
                        .build()
                        .send_json(&payload),
                )
            })
        }
        Provider::LmStudio => {
            let (url, payload) = openai_payload(provider, endpoint, model, &probe, false);
            send_once_for_probe(provider, || {
                Ok(openai_request(provider, &url, api_key, PROBE_TIMEOUT)?.send_json(&payload))
            })
        }
        // Everything else either has no server to ask or documents the field.
        _ => return None,
    }?;
    remember_tool_field(endpoint, model, !refused);
    Some(!refused)
}

/// `Some(true)` the field was refused, `Some(false)` it was carried, `None` the server did
/// not answer the question and nothing should be recorded.
fn send_once_for_probe<F>(provider: Provider, send: F) -> Option<bool>
where
    F: FnOnce() -> Result<Result<ureq::http::Response<ureq::Body>, ureq::Error>, String>,
{
    // The outer Result is the egress gate refusing to make the call at all, which says
    // nothing about the server and so records nothing.
    match send().map(|sent| checked(provider, sent)) {
        Ok(Ok(_)) => Some(false),
        Ok(Err(refusal)) if refused_the_tools_field(&refusal) => Some(true),
        Ok(Err(_)) | Err(_) => None,
    }
}

/// The smallest thing that is still a tool definition. Its only job is to be in the
/// request so the server has something to refuse; it is never offered to a model that
/// could call it, because the probe's reply is discarded.
fn probe_tool() -> crate::tools::ToolSchema {
    crate::tools::ToolSchema {
        name: "noop",
        description: "Does nothing. Never call this.",
        input_schema: json!({"type": "object", "properties": {}}),
        mutating: false,
        always_allowable: false,
    }
}

/// Short on purpose. A probe is in front of the operator's first question, so a server
/// that is slow to answer should not be allowed to hold the turn -- an unanswered probe
/// records nothing and the turn proceeds exactly as it did before.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Whether a refusal is the provider objecting to `tools` specifically.
///
/// As narrow as `refused_the_effort_field`, and for the same reason: the field name has to
/// be in the body, so a 400 about a wrong model name still reaches the operator as itself.
fn refused_the_tools_field(error: &str) -> bool {
    let lowered = error.to_lowercase();
    lowered.contains("tools")
        && (lowered.contains("400")
            || lowered.contains("unrecognized")
            || lowered.contains("unsupported")
            || lowered.contains("not supported")
            || lowered.contains("invalid"))
}

fn refused_the_effort_field(error: &str) -> bool {
    let lowered = error.to_lowercase();
    lowered.contains("reasoning_effort")
        && (lowered.contains("400")
            || lowered.contains("unrecognized")
            || lowered.contains("unsupported")
            || lowered.contains("not supported")
            || lowered.contains("invalid"))
}

/// Sends an OpenAI-shaped request, and sends it once more without the effort field if that
/// is what the provider objected to.
///
/// `reasoning_effort` is not a field every model behind an OpenAI-shaped API accepts: the
/// reasoning models take it and the ordinary ones reject the whole request for carrying
/// it. Which is which is a list that stops being true within a month, so it is not kept
/// here -- the provider is asked, and is allowed to say no once. Somebody who picked an
/// effort level and then a model that cannot use one should get a plainer answer, not a
/// conversation where every turn fails.
///
/// The cost when it happens is one refused request per turn. A model that cannot reason
/// also cannot be asked again later with a different answer, so remembering the refusal
/// would be better -- but remembering it wrongly, across a model the operator has since
/// changed, is how a reasoning model ends up silently never asked.
fn openai_send(
    provider: Provider,
    endpoint: &str,
    url: &str,
    api_key: &str,
    timeout: std::time::Duration,
    payload: &mut OpenAiRequest,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    /* The memo is consulted here as well as by `native_tools_for`, and not only as a
    belt. Everything above this line can rebuild the payload after the decision was
    taken -- the retry that drops streaming does exactly that -- and a rebuilt payload
    carries a tool list the server has already refused. One request, wasted, at the
    heaviest size the body ever reaches. */
    if payload.tools.is_some() && refused_tools(endpoint, &payload.model) {
        payload.tools = None;
    }
    let sent = checked(
        provider,
        openai_request(provider, url, api_key, timeout)?.send_json(&*payload),
    );
    match sent {
        Err(refusal)
            if payload.reasoning_effort.is_some() && refused_the_effort_field(&refusal) =>
        {
            payload.reasoning_effort = None;
            checked(
                provider,
                openai_request(provider, url, api_key, timeout)?.send_json(&*payload),
            )
        }
        /* The same bargain for `tools`, and the reason LM Studio is allowed to be asked at
        all now. The refusal is remembered so it costs one request rather than one per
        turn, and so `native_tools_for` can put the next turn on the text protocol -- a
        prompt that says the tools are attached to the request, sent to a server that has
        just refused to carry them, describes a mechanism the model has no way to use. */
        Err(refusal) if payload.tools.is_some() && refused_the_tools_field(&refusal) => {
            remember_tool_refusal(endpoint, &payload.model);
            payload.tools = None;
            checked(
                provider,
                openai_request(provider, url, api_key, timeout)?.send_json(&*payload),
            )
        }
        other => other,
    }
}

pub fn call_openai_compatible(
    provider: Provider,
    endpoint: &str,
    api_key: &str,
    model: &str,
    ctx: &ChatContext,
) -> Result<Completion, String> {
    let (url, mut payload) = openai_payload(provider, endpoint, model, ctx, false);

    let response: OpenAiResponse = openai_send(
        provider,
        endpoint,
        &url,
        api_key,
        CALL_TIMEOUT,
        &mut payload,
    )?
    .into_body()
    .read_json()
    .map_err(|e| e.to_string())?;

    let usage = response.usage.map(TokenUsage::from);
    let choice = response
        .choices
        .into_iter()
        .next()
        .ok_or_else(|| "empty choices in response".to_string())?;

    // Not streamed, so each call arrives whole -- but the same builder assembles it, so
    // there is one place that turns this shape into a NativeCall rather than two.
    let mut builder = OpenAiCallBuilder::default();
    if let Some(chunks) = &choice.message.tool_calls {
        builder.absorb(chunks);
    }
    let calls = builder.finish()?;
    let mut relay = Relay::quiet(ctx.reasoning.shown());
    if let Some(thought) = choice
        .message
        .reasoning_content
        .or(choice.message.reasoning)
    {
        relay.thinking(&thought);
    }
    relay.say(&choice.message.content.unwrap_or_default());
    let (text, reasoning) = relay.finish();
    if text.trim().is_empty() && calls.is_empty() && reasoning.trim().is_empty() {
        return Err("empty choices in response".to_string());
    }
    Ok(Completion {
        text: text.trim().to_string(),
        reasoning: reasoning.trim().to_string(),
        usage,
        calls,
    })
}

pub fn stream_openai_compatible(
    provider: Provider,
    endpoint: &str,
    api_key: &str,
    model: &str,
    ctx: &ChatContext,
    relay: &mut Relay,
) -> Result<Completion, String> {
    let (url, mut payload) = openai_payload(provider, endpoint, model, ctx, true);

    let response = openai_send(
        provider,
        endpoint,
        &url,
        api_key,
        STREAM_TIMEOUT,
        &mut payload,
    )?;

    let mut usage = None;
    let mut builder = OpenAiCallBuilder::default();
    for_each_line(response, |line| {
        let data = match sse_line(line) {
            SseLine::Data(data) => data,
            SseLine::End => return Ok(false),
            SseLine::Ignore => return Ok(true),
        };
        let chunk: OpenAiStreamChunk =
            serde_json::from_str(data).map_err(|e| format!("unparseable chunk: {e}"))?;
        if let Some(reported) = chunk.usage {
            usage = Some(TokenUsage::from(reported));
        }
        for choice in chunk.choices {
            let Some(delta) = choice.delta else { continue };
            if let Some(chunks) = &delta.tool_calls {
                builder.absorb(chunks);
            }
            if let Some(thought) = delta.reasoning_content.or(delta.reasoning) {
                relay.thinking(&thought);
            }
            if let Some(text) = delta.content {
                relay.say(&text);
            }
        }
        Ok(true)
    })?;

    finish_with(relay, usage, builder.finish()?)
}

// ---------------------------------------------------------------- Gemini

#[derive(Serialize)]
struct GeminiPart {
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(rename = "functionCall", skip_serializing_if = "Option::is_none")]
    function_call: Option<Value>,
    #[serde(rename = "functionResponse", skip_serializing_if = "Option::is_none")]
    function_response: Option<Value>,
    #[serde(rename = "inlineData", skip_serializing_if = "Option::is_none")]
    inline_data: Option<Value>,
}

impl GeminiPart {
    fn text(text: impl Into<String>) -> GeminiPart {
        GeminiPart {
            text: Some(text.into()),
            function_call: None,
            function_response: None,
            inline_data: None,
        }
    }
}

#[derive(Serialize)]
struct GeminiContent {
    role: String,
    parts: Vec<GeminiPart>,
}

#[derive(Serialize)]
struct GeminiRequest {
    contents: Vec<GeminiContent>,
    /// One entry holding every declaration, which is the shape the API documents -- not one
    /// entry per tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<GeminiToolBlock>>,
    /// Carries `thinkingConfig` and nothing else, so it is absent unless reasoning was
    /// explicitly asked for. A `thinkingConfig` sent to a model without thinking is a 400,
    /// and the Gemini 2.5 models think by default anyway -- so under `Auto` the right move
    /// is to send nothing and read the thought parts if any arrive.
    #[serde(rename = "generationConfig", skip_serializing_if = "Option::is_none")]
    generation_config: Option<Value>,
}

#[derive(Serialize)]
struct GeminiToolBlock {
    #[serde(rename = "functionDeclarations")]
    function_declarations: Vec<GeminiFunctionDecl>,
}

#[derive(Serialize)]
struct GeminiFunctionDecl {
    name: &'static str,
    description: &'static str,
    parameters: Value,
}

#[derive(Deserialize)]
struct GeminiRespPart {
    #[serde(default)]
    text: Option<String>,
    #[serde(default, rename = "functionCall")]
    function_call: Option<GeminiFunctionCall>,
    /// Gemini marks a reasoning part rather than giving it a field of its own: same `text`,
    /// with `thought: true` beside it. A part without the flag is the answer.
    #[serde(default)]
    thought: Option<bool>,
}

/// Gemini names a call rather than giving it an opaque id, and `id` is optional. The name
/// is what the answer is matched on, so it stands in when no id came back.
#[derive(Deserialize)]
struct GeminiFunctionCall {
    name: String,
    #[serde(default)]
    args: Option<Value>,
    #[serde(default)]
    id: Option<String>,
}

impl From<GeminiFunctionCall> for NativeCall {
    fn from(call: GeminiFunctionCall) -> NativeCall {
        NativeCall {
            id: call.id.unwrap_or_else(|| call.name.clone()),
            tool: call.name,
            arguments: call.args.unwrap_or_else(|| json!({})),
        }
    }
}

#[derive(Deserialize)]
struct GeminiRespContent {
    parts: Vec<GeminiRespPart>,
}

#[derive(Deserialize)]
struct GeminiCandidate {
    content: GeminiRespContent,
}

#[derive(Deserialize, Default, Clone, Copy)]
struct GeminiUsage {
    #[serde(default, rename = "promptTokenCount")]
    prompt_token_count: u64,
    #[serde(default, rename = "candidatesTokenCount")]
    candidates_token_count: u64,
}

impl From<GeminiUsage> for TokenUsage {
    fn from(u: GeminiUsage) -> TokenUsage {
        TokenUsage {
            prompt_tokens: u.prompt_token_count,
            completion_tokens: u.candidates_token_count,
            eval_nanos: None,
        }
    }
}

#[derive(Deserialize)]
struct GeminiResponse {
    #[serde(default)]
    candidates: Vec<GeminiCandidate>,
    /// Gemini repeats this on every streamed chunk with a running total, so the last one
    /// seen is the final count.
    #[serde(default, rename = "usageMetadata")]
    usage_metadata: Option<GeminiUsage>,
}

fn gemini_model(model: &str) -> &str {
    if model.is_empty() {
        default_model_for(Provider::Gemini)
    } else {
        model
    }
}

fn gemini_payload(ctx: &ChatContext) -> GeminiRequest {
    let mut contents = vec![
        GeminiContent {
            role: "user".to_string(),
            parts: vec![GeminiPart::text(format!(
                "System Directive: {}",
                ctx.system_prompt
            ))],
        },
        GeminiContent {
            role: "model".to_string(),
            parts: vec![GeminiPart::text(format!(
                "Directive acknowledged. {} systems operational. Ready.",
                ctx.agent_name
            ))],
        },
    ];
    for msg in ctx.history {
        contents.push(GeminiContent {
            role: role_for(&msg.sender, "model"),
            parts: vec![GeminiPart::text(msg.text.clone())],
        });
    }
    let mut current_parts = vec![GeminiPart::text(ctx.prompt.to_string())];
    current_parts.extend(ctx.images.iter().map(|image| GeminiPart {
        text: None,
        function_call: None,
        function_response: None,
        inline_data: Some(json!({"mimeType": image.mime_type, "data": image.data_base64})),
    }));
    contents.push(GeminiContent {
        role: "user".to_string(),
        parts: current_parts,
    });

    // This turn's tool rounds. Gemini keeps everything in `parts`, so a round is one
    // model turn whose parts are the calls, then one user turn whose parts are the answers.
    for exchange in ctx.exchanges {
        match exchange {
            Exchange::Called { text, calls } => {
                let mut parts = Vec::new();
                if !text.trim().is_empty() {
                    parts.push(GeminiPart::text(text.clone()));
                }
                for call in calls {
                    parts.push(GeminiPart {
                        text: None,
                        function_call: Some(json!({
                            "name": call.tool,
                            "args": call.arguments,
                        })),
                        function_response: None,
                        inline_data: None,
                    });
                }
                contents.push(GeminiContent {
                    role: "model".to_string(),
                    parts,
                });
            }
            Exchange::Returned(results) => contents.push(GeminiContent {
                role: "user".to_string(),
                parts: results
                    .iter()
                    .map(|r| GeminiPart {
                        text: None,
                        // `response` is an object rather than a string, so the output is
                        // wrapped rather than sent bare.
                        function_response: Some(json!({
                            "name": r.tool,
                            "response": {"result": r.output},
                        })),
                        function_call: None,
                        inline_data: None,
                    })
                    .collect(),
            }),
            Exchange::Retold { answer, notice } => {
                contents.push(GeminiContent {
                    role: "model".to_string(),
                    parts: vec![GeminiPart::text(answer.clone())],
                });
                contents.push(GeminiContent {
                    role: "user".to_string(),
                    parts: vec![GeminiPart::text(notice.clone())],
                });
            }
        }
    }

    GeminiRequest {
        generation_config: ctx.reasoning.gemini_budget().map(
            |budget| json!({"thinkingConfig": {"includeThoughts": true, "thinkingBudget": budget}}),
        ),
        contents,
        tools: (!ctx.tools.is_empty()).then(|| {
            vec![GeminiToolBlock {
                function_declarations: ctx
                    .tools
                    .iter()
                    .map(|t| GeminiFunctionDecl {
                        name: t.name,
                        description: t.description,
                        parameters: t.input_schema.clone(),
                    })
                    .collect(),
            }]
        }),
    }
}

pub fn call_gemini(api_key: &str, model: &str, ctx: &ChatContext) -> Result<Completion, String> {
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={api_key}",
        gemini_model(model)
    );

    let response: GeminiResponse = checked(
        Provider::Gemini,
        crate::net::post(&url, "the model was not asked")?
            .config()
            .timeout_global(Some(CALL_TIMEOUT))
            .http_status_as_error(false)
            .build()
            .send_json(gemini_payload(ctx)),
    )?
    .into_body()
    .read_json()
    .map_err(|e| e.to_string())?;

    let usage = response.usage_metadata.map(TokenUsage::from);
    let candidate = response
        .candidates
        .into_iter()
        .next()
        .ok_or_else(|| "empty candidates in response".to_string())?;

    let mut relay = Relay::quiet(ctx.reasoning.shown());
    let mut calls = Vec::new();
    for part in candidate.content.parts {
        let thought = part.thought == Some(true);
        if let Some(said) = part.text {
            if thought {
                relay.thinking(&said);
            } else {
                relay.say(&said);
            }
        }
        if let Some(call) = part.function_call {
            calls.push(NativeCall::from(call));
        }
    }

    finish_with(&mut relay, usage, calls)
}

/// `alt=sse` asks for Server-Sent Events; without it streamGenerateContent returns a
/// single JSON array, which can't be consumed incrementally.
pub fn stream_gemini(
    api_key: &str,
    model: &str,
    ctx: &ChatContext,
    relay: &mut Relay,
) -> Result<Completion, String> {
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:streamGenerateContent?alt=sse&key={api_key}",
        gemini_model(model)
    );

    let response = checked(
        Provider::Gemini,
        crate::net::post(&url, "the model was not asked")?
            .config()
            .timeout_global(Some(STREAM_TIMEOUT))
            .http_status_as_error(false)
            .build()
            .send_json(gemini_payload(ctx)),
    )?;

    let mut usage = None;
    let mut calls: Vec<NativeCall> = Vec::new();
    for_each_line(response, |line| {
        let data = match sse_line(line) {
            SseLine::Data(data) => data,
            SseLine::End => return Ok(false),
            SseLine::Ignore => return Ok(true),
        };
        let chunk: GeminiResponse =
            serde_json::from_str(data).map_err(|e| format!("unparseable chunk: {e}"))?;
        if let Some(reported) = chunk.usage_metadata {
            usage = Some(TokenUsage::from(reported));
        }
        for candidate in chunk.candidates {
            for part in candidate.content.parts {
                let thought = part.thought == Some(true);
                if let Some(said) = part.text.filter(|t| !t.is_empty()) {
                    if thought {
                        relay.thinking(&said);
                    } else {
                        relay.say(&said);
                    }
                }
                if let Some(call) = part.function_call {
                    calls.push(NativeCall::from(call));
                }
            }
        }
        Ok(true)
    })?;

    finish_with(relay, usage, calls)
}

// ---------------------------------------------------------------- Anthropic

/// Deliberately generous: 1024 truncated long answers mid-sentence, and the streaming
/// path removes the request-timeout pressure that made a small cap tempting.
const ANTHROPIC_MAX_TOKENS: u32 = 8192;

#[derive(Serialize)]
struct AnthropicRequest {
    model: String,
    system: String,
    messages: Vec<AnthropicMessage>,
    max_tokens: u32,
    stream: bool,
    /// Omitted entirely when there are none: an empty array is a different thing from no
    /// tools, and some models behave differently when told they have a toolbox with nothing
    /// in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<AnthropicTool>>,
    /// `{"type": "enabled", "budget_tokens": n}` when extended thinking was asked for.
    ///
    /// Not sent alongside tools, and that is a limitation rather than an oversight: with
    /// thinking on, the API requires every thinking block to be replayed on the next
    /// request *with the signature it came with*, and a tool round is exactly such a next
    /// request. Aether1's `Exchange` carries no signature, so enabling both would turn
    /// every tool-using turn into a 400 the operator cannot do anything about. Reasoning
    /// on the other six providers does not have this constraint; closing it here needs the
    /// signature captured and replayed, which is a change of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<Value>,
}

#[derive(Serialize)]
struct AnthropicTool {
    name: &'static str,
    description: &'static str,
    input_schema: Value,
}

/// Content is a Value because it is a plain string on an ordinary turn and an array of
/// blocks on a tool round, and the API accepts both in the same field.
#[derive(Serialize, Clone, Debug)]
struct AnthropicMessage {
    role: String,
    content: Value,
}

#[derive(Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type")]
    block_type: String,
    #[serde(default)]
    text: Option<String>,
    /// `thinking` blocks only -- the reasoning, in a field named after the block type
    /// rather than sharing `text` with the answer.
    #[serde(default)]
    thinking: Option<String>,
    // tool_use blocks only.
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    input: Option<Value>,
}

/// Turns an accumulated argument buffer into a value.
///
/// A tool that takes no arguments produces no fragments at all, so an empty buffer means
/// `{}` rather than a malformed call. Both streaming providers spell arguments out the
/// same way and both need this same exception.
fn parse_arguments(buffer: &str) -> Result<Value, String> {
    if buffer.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(buffer).map_err(|e| format!("unparseable tool arguments: {e}"))
}

/// Rebuilds Anthropic's tool calls from the events they are spread across.
///
/// `content_block_start` names a call, a run of `content_block_delta` events spells its
/// arguments out a fragment at a time, and `content_block_stop` ends it. Keyed by block
/// index rather than held as a single "current" call, so the reassembly does not depend on
/// blocks never interleaving.
#[derive(Default)]
struct AnthropicCallBuilder {
    building: std::collections::BTreeMap<u64, (String, String, String)>,
    calls: Vec<NativeCall>,
}

impl AnthropicCallBuilder {
    fn start(&mut self, index: u64, block: &AnthropicContentBlock) {
        if block.block_type != "tool_use" {
            return;
        }
        self.building.insert(
            index,
            (
                block.id.clone().unwrap_or_default(),
                block.name.clone().unwrap_or_default(),
                String::new(),
            ),
        );
    }

    fn fragment(&mut self, index: u64, partial: &str) {
        if let Some(slot) = self.building.get_mut(&index) {
            slot.2.push_str(partial);
        }
    }

    fn stop(&mut self, index: u64) -> Result<(), String> {
        let Some((id, tool, arguments)) = self.building.remove(&index) else {
            return Ok(()); // a text block closing, which carries nothing to rebuild
        };
        self.calls.push(NativeCall {
            id,
            tool,
            arguments: parse_arguments(&arguments)?,
        });
        Ok(())
    }

    fn finish(self) -> Vec<NativeCall> {
        self.calls
    }
}

impl AnthropicContentBlock {
    fn as_call(&self) -> Option<NativeCall> {
        if self.block_type != "tool_use" {
            return None;
        }
        Some(NativeCall {
            id: self.id.clone()?,
            tool: self.name.clone()?,
            arguments: self.input.clone().unwrap_or_else(|| json!({})),
        })
    }
}

#[derive(Deserialize)]
struct AnthropicResponse {
    content: Vec<AnthropicContentBlock>,
    #[serde(default)]
    usage: Option<AnthropicUsage>,
}

#[derive(Deserialize, Default, Clone, Copy)]
struct AnthropicUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

/// The envelope on a `message_start` event, which is the only place the input count
/// appears -- the running output count arrives separately on `message_delta`.
#[derive(Deserialize)]
struct AnthropicStreamMessage {
    #[serde(default)]
    usage: Option<AnthropicUsage>,
}

/// One event from the Messages API stream. Only content_block_delta carries text; the
/// other event types (message_start, content_block_start/stop, message_delta,
/// message_stop) are structure and are ignored here.
#[derive(Deserialize)]
struct AnthropicStreamEvent {
    #[serde(rename = "type")]
    event_type: String,
    #[serde(default)]
    delta: Option<AnthropicDelta>,
    #[serde(default)]
    error: Option<AnthropicError>,
    /// message_start only.
    #[serde(default)]
    message: Option<AnthropicStreamMessage>,
    /// message_delta only, carrying the output count so far.
    #[serde(default)]
    usage: Option<AnthropicUsage>,
    /// content_block_start / content_block_delta / content_block_stop all carry the index
    /// of the block they belong to. Tool arguments arrive as fragments across many deltas,
    /// so the index is what reassembles them into the right call.
    #[serde(default)]
    index: Option<u64>,
    /// content_block_start only.
    #[serde(default)]
    content_block: Option<AnthropicContentBlock>,
}

#[derive(Deserialize)]
struct AnthropicDelta {
    #[serde(default)]
    text: Option<String>,
    /// `thinking_delta` only: one fragment of the reasoning.
    #[serde(default)]
    thinking: Option<String>,
    /// input_json_delta only: one fragment of the tool's arguments, as a JSON string that
    /// is not valid JSON on its own.
    #[serde(default)]
    partial_json: Option<String>,
}

#[derive(Deserialize)]
struct AnthropicError {
    #[serde(default)]
    message: String,
}

/// Bends a conversation into the shape the Messages API insists on: the first message is
/// from the user, and roles strictly alternate after that.
///
/// Nothing else here needs this. OpenAI and Gemini accept a transcript as it happened, so
/// the history was handed over untouched -- and a real transcript is full of sequences that
/// are not alternating. Two replies in a row whenever the companion answers and then posts
/// a status line; an assistant message first whenever the eight-message window happens to
/// open on one. Anthropic answers both with a 400 that never reaches the operator as
/// anything but a number.
///
/// Consecutive turns from the same side are joined rather than dropped, because they are
/// what was actually said and losing them would change the conversation to make it fit.
fn alternating(messages: Vec<ChatMessage>) -> Vec<ChatMessage> {
    let mut out: Vec<ChatMessage> = Vec::with_capacity(messages.len());
    for message in messages {
        match out.last_mut() {
            // Leading assistant turns have nothing to answer, so the window starts at the
            // first thing the operator said.
            None if message.role != "user" => continue,
            Some(previous) if previous.role == message.role => {
                previous.content.push_str("\n\n");
                previous.content.push_str(&message.content);
            }
            _ => out.push(message),
        }
    }
    out
}

fn anthropic_payload(model: &str, ctx: &ChatContext, stream: bool) -> AnthropicRequest {
    // The stored conversation first, bent into the alternating shape the API requires.
    let mut plain = Vec::new();
    for msg in ctx.history {
        plain.push(ChatMessage {
            role: role_for(&msg.sender, "assistant"),
            content: msg.text.clone(),
        });
    }
    plain.push(ChatMessage {
        role: "user".to_string(),
        content: ctx.prompt.to_string(),
    });
    let mut messages: Vec<AnthropicMessage> = alternating(plain)
        .into_iter()
        .map(|m| AnthropicMessage {
            role: m.role,
            content: Value::String(m.content),
        })
        .collect();

    if !ctx.images.is_empty() {
        if let Some(user) = messages.last_mut() {
            let mut blocks = vec![json!({"type": "text", "text": ctx.prompt})];
            blocks.extend(ctx.images.iter().map(|image| json!({
                "type": "image",
                "source": {"type": "base64", "media_type": image.mime_type, "data": image.data_base64},
            })));
            user.content = Value::Array(blocks);
        }
    }

    // Then this turn's tool rounds, which alternate by construction: the model asks, the
    // tools answer, and nothing else is interleaved.
    for exchange in ctx.exchanges {
        match exchange {
            Exchange::Called { text, calls } => {
                let mut blocks = Vec::new();
                if !text.trim().is_empty() {
                    blocks.push(json!({"type": "text", "text": text}));
                }
                for call in calls {
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": call.id,
                        "name": call.tool,
                        "input": call.arguments,
                    }));
                }
                messages.push(AnthropicMessage {
                    role: "assistant".to_string(),
                    content: Value::Array(blocks),
                });
            }
            Exchange::Returned(results) => {
                // Every result for a round goes in one user message. Splitting them teaches
                // the model to stop asking for more than one tool at a time.
                let blocks: Vec<Value> = results
                    .iter()
                    .map(|r| {
                        json!({
                            "type": "tool_result",
                            "tool_use_id": r.id,
                            "content": r.output,
                        })
                    })
                    .collect();
                messages.push(AnthropicMessage {
                    role: "user".to_string(),
                    content: Value::Array(blocks),
                });
            }
            // Follows a `Returned`, which is a user turn, so assistant then user keeps the
            // alternation Anthropic insists on.
            Exchange::Retold { answer, notice } => {
                messages.push(AnthropicMessage {
                    role: "assistant".to_string(),
                    content: json!([{"type": "text", "text": answer}]),
                });
                messages.push(AnthropicMessage {
                    role: "user".to_string(),
                    content: json!([{"type": "text", "text": notice}]),
                });
            }
        }
    }

    AnthropicRequest {
        model: if model.is_empty() {
            default_model_for(Provider::Anthropic)
        } else {
            model
        }
        .to_string(),
        system: ctx.system_prompt.to_string(),
        messages,
        max_tokens: ANTHROPIC_MAX_TOKENS,
        stream,
        tools: (!ctx.tools.is_empty()).then(|| {
            ctx.tools
                .iter()
                .map(|t| AnthropicTool {
                    name: t.name,
                    description: t.description,
                    input_schema: t.input_schema.clone(),
                })
                .collect()
        }),
        // Only without tools -- see the field's own note for why both at once cannot work
        // until thinking signatures are carried on an Exchange.
        thinking: ctx
            .tools
            .is_empty()
            .then(|| ctx.reasoning.anthropic_budget())
            .flatten()
            .map(|budget| json!({"type": "enabled", "budget_tokens": budget})),
    }
}

fn anthropic_request(
    api_key: &str,
    timeout: std::time::Duration,
) -> Result<ureq::RequestBuilder<ureq::typestate::WithBody>, String> {
    Ok(crate::net::post(
        "https://api.anthropic.com/v1/messages",
        "the model was not asked",
    )?
    .config()
    .timeout_global(Some(timeout))
    .http_status_as_error(false)
    .build()
    .header("x-api-key", api_key)
    .header("anthropic-version", "2023-06-01")
    .header("content-type", "application/json"))
}

pub fn call_anthropic(api_key: &str, model: &str, ctx: &ChatContext) -> Result<Completion, String> {
    let response: AnthropicResponse = checked(
        Provider::Anthropic,
        anthropic_request(api_key, CALL_TIMEOUT)?.send_json(anthropic_payload(model, ctx, false)),
    )?
    .into_body()
    .read_json()
    .map_err(|e| e.to_string())?;

    let usage = response.usage.map(|u| TokenUsage {
        prompt_tokens: u.input_tokens,
        completion_tokens: u.output_tokens,
        eval_nanos: None,
    });
    // A reply is a list of blocks, not one block: text and tool_use arrive side by side,
    // and taking only the first would silently drop whichever came second.
    let mut relay = Relay::quiet(ctx.reasoning.shown());
    let mut calls = Vec::new();
    for block in &response.content {
        if let Some(call) = block.as_call() {
            calls.push(call);
        } else if let Some(thought) = &block.thinking {
            relay.thinking(thought);
        } else if let Some(chunk) = &block.text {
            relay.say(chunk);
        }
    }
    let (text, reasoning) = relay.finish();
    if text.trim().is_empty() && calls.is_empty() && reasoning.trim().is_empty() {
        return Err("empty content in response".to_string());
    }
    Ok(Completion {
        text: text.trim().to_string(),
        reasoning: reasoning.trim().to_string(),
        usage,
        calls,
    })
}

pub fn stream_anthropic(
    api_key: &str,
    model: &str,
    ctx: &ChatContext,
    relay: &mut Relay,
) -> Result<Completion, String> {
    let response = checked(
        Provider::Anthropic,
        anthropic_request(api_key, STREAM_TIMEOUT)?.send_json(anthropic_payload(model, ctx, true)),
    )?;

    // Input arrives once at the top, output as a running total near the end, so the two
    // halves are accumulated separately and combined when the stream closes.
    let mut prompt_tokens = 0u64;
    let mut completion_tokens = 0u64;
    let mut reported = false;
    let mut builder = AnthropicCallBuilder::default();
    for_each_line(response, |line| {
        let data = match sse_line(line) {
            SseLine::Data(data) => data,
            SseLine::End => return Ok(false),
            SseLine::Ignore => return Ok(true),
        };
        let event: AnthropicStreamEvent =
            serde_json::from_str(data).map_err(|e| format!("unparseable event: {e}"))?;

        if let Some(usage) = event.message.as_ref().and_then(|m| m.usage).or(event.usage) {
            reported = true;
            if usage.input_tokens > 0 {
                prompt_tokens = usage.input_tokens;
            }
            if usage.output_tokens > 0 {
                completion_tokens = usage.output_tokens;
            }
        }

        match event.event_type.as_str() {
            // An error arrives as a stream event with HTTP 200 already sent, so it has to
            // be surfaced from in here rather than from the status code.
            "error" => {
                let message = event
                    .error
                    .map(|e| e.message)
                    .unwrap_or_else(|| "unspecified error".to_string());
                Err(format!("Anthropic stream error: {message}"))
            }
            "content_block_start" => {
                if let (Some(index), Some(block)) = (event.index, event.content_block.as_ref()) {
                    builder.start(index, block);
                }
                Ok(true)
            }
            "content_block_delta" => {
                let Some(delta) = event.delta else {
                    return Ok(true);
                };
                if let Some(fragment) = delta.partial_json {
                    if let Some(index) = event.index {
                        builder.fragment(index, &fragment);
                    }
                } else if let Some(thought) = delta.thinking {
                    relay.thinking(&thought);
                } else if let Some(text) = delta.text {
                    relay.say(&text);
                }
                Ok(true)
            }
            "content_block_stop" => {
                if let Some(index) = event.index {
                    builder.stop(index)?;
                }
                Ok(true)
            }
            "message_stop" => Ok(false),
            _ => Ok(true),
        }
    })?;

    let usage = reported.then_some(TokenUsage {
        prompt_tokens,
        completion_tokens,
        eval_nanos: None,
    });
    finish_with(relay, usage, builder.finish())
}

// ----------------------------------------------------------- constrained judgment
//
// One short call to a local model whose answer is not prose but a shape: a fixed set of
// fields, each from a fixed set of values. The router in `llm::auto` asks a small model
// "what kind of question is this?" and needs the answer to be parseable every time,
// because a verdict it cannot read is a turn it cannot route.
//
// Three deliberate differences from a chat call, and they are the reason this is a
// function of its own rather than a flag on `ChatContext`:
//
//   * **The server does the constraining, not the prompt.** Ollama takes a JSON schema in
//     `format` and LM Studio takes one in `response_format`, and in both cases the server
//     restricts what the model is allowed to emit next. A prompt that merely *asks* for
//     JSON gets JSON from a 7B most of the time, and "most of the time" in front of every
//     reply is a fault report a week later.
//   * **No history, no persona, no tools, no stream.** The judgment is about the sentence
//     the operator just typed. Handing it the conversation makes it slower and its answer
//     dependent on what came before; handing it tools would let a model that is only
//     weighing up whether to search go and search.
//   * **Local only, and a short timeout.** This runs in front of every reply, so it has to
//     be cheap and it has to fail fast. A judge on a cloud provider would bill somebody per
//     message to decide whether to bill them per message; see `llm::auto`.
//
// Failure is always `Err`, never a guessed verdict. The router's answer to a failed
// judgment is to leave the operator's own choice alone, which is the one fallback that
// cannot surprise them.

/// How long a judgment may take, which is a question about the model's *state* and not
/// about the request.
///
/// The first real log from a desktop said `timeout: global` on every message: a twenty
/// second bound is ample for a model that is in memory and nowhere near enough for one that
/// has to be read off a disk first, and the old code could not tell the two apart because
/// it set the bound from the token budget. Each of these is a different question about who
/// is waiting and for what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// The model is already loaded. A small model answers a schema this size in well under
    /// a second, so anything past this bound means the server has gone away rather than
    /// that the model is slow -- and the cost of waiting is paid before the reply starts.
    Warm,
    /// The model has to be loaded first, and it is the model the reply was going to load
    /// anyway. The wait belongs to the reply, not to the router: judging does not add it,
    /// it only moves it earlier. Generous for that reason, and paid once per model.
    Loading,
    /// Nothing is in front of a reply: a tuning round is something somebody typed and is
    /// watching. The bound here means "the server has gone away", nothing finer.
    Unhurried,
}

impl Pace {
    fn timeout(self) -> std::time::Duration {
        std::time::Duration::from_secs(match self {
            Pace::Warm => 20,
            Pace::Loading => 120,
            Pace::Unhurried => 300,
        })
    }
}

/// Everything about one judgment except where to send it.
///
/// A struct rather than five more arguments, and the budget and the pace sit in it together
/// on purpose: a page-sized answer at a twenty-second bound is a call setting itself up to
/// fail, and pairing them here is what makes that visible at the call site.
pub struct Ask<'a> {
    pub system_prompt: &'a str,
    pub question: &'a str,
    pub schema: &'a Value,
    /// How many tokens the answer may take. Without a cap, a model that ignores the schema
    /// runs to the timeout producing nothing usable.
    pub budget: u32,
    pub pace: Pace,
}

/// One generated token, with what the server thought of the alternatives at that position.
///
/// The same shape in both dialects: Ollama puts an array of these at the top level of a
/// non-streamed `/api/chat` reply, and an OpenAI-compatible server puts it under
/// `choices[0].logprobs.content`. Only the judge asks for them.
#[derive(Clone, Debug, Deserialize)]
struct TokenLogprob {
    #[serde(default)]
    token: String,
    #[serde(default)]
    logprob: f64,
    /// The most likely tokens at this position, which on both servers normally includes the
    /// one that was chosen. Deduplicated by text when the mass is summed, so an entry for
    /// the chosen token is neither required nor double-counted.
    #[serde(default)]
    top_logprobs: Vec<TokenLogprob>,
}

/// How sure the judge was of each field it answered, as a probability between 0 and 1.
///
/// Why this exists at all: a verdict is three values from fixed sets, and until now a small
/// model's coin-flip and its confident call arrived here identically and were acted on
/// identically. On a 4 GB card, where the judge is smallest, that is where the routing is
/// wrong and silent. A field's number is the share of the probability mass the chosen token
/// held against the alternatives the server named at that position -- the same
/// normalisation a judgment made of one token per field admits of, and no more.
///
/// **A missing field is not an unsure field.** `of` returns None, and every caller must
/// read None as "act on it as before". A server too old to know `logprobs`, a model whose
/// tokeniser splits a value in a way this cannot follow, a dialect that answers without the
/// array -- all of them arrive here as an empty map, and an empty map must leave the router
/// behaving exactly as it did before this type existed. Anything else would make a feature
/// meant to catch an unsure judge into one that stops a working one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Confidence(std::collections::BTreeMap<String, f64>);

impl Confidence {
    /// How sure the judge was of one field, or None where there is nothing to say.
    pub fn of(&self, field: &str) -> Option<f64> {
        self.0.get(field).copied()
    }

    /// What the judge was sure of, for the log a developer reads.
    ///
    /// This exists because of one thing the operator cannot otherwise tell apart, and it is
    /// the thing that would make a field test inconclusive. A confident judge and a server
    /// that never reported a probability both route in silence: the abstention only ever
    /// prints when it fires, so "it worked and was sure" and "nothing is being read at all"
    /// look identical from outside. Naming it here, per judged turn, is what separates them.
    pub fn describe(&self) -> String {
        if self.0.is_empty() {
            return "no confidence reported -- the server returned no log probabilities, so \
                    every field is acted on"
                .to_string();
        }
        self.0
            .iter()
            .map(|(field, p)| format!("{field} {:.0}%", p * 100.0))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// A confidence made up by hand, for the tests of what is *done* with one -- which
    /// live in `llm::auto`, where the fallbacks are, rather than here.
    #[cfg(test)]
    pub fn from_pairs(pairs: &[(&str, f64)]) -> Confidence {
        Confidence(
            pairs
                .iter()
                .map(|(field, p)| ((*field).to_string(), *p))
                .collect(),
        )
    }
}

/// A judgment and how sure of it the judge was.
pub struct Judged {
    pub answer: Value,
    pub confidence: Confidence,
}

/// Where each field's value begins in the answer text, by byte offset.
///
/// Deliberately a scan of the text rather than anything derived from `serde_json`: the
/// offsets have to line up with the *raw* bytes the model produced, because that is what
/// the token stream concatenates to, and a parsed value has lost them. Finds the key as a
/// quoted string, steps over the colon and any space, and reports where the value starts --
/// the opening quote of a string is stepped over too, so the offset lands on the first
/// character the model had a real choice about.
fn value_offsets(text: &str, fields: &[String]) -> Vec<(String, usize)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for field in fields {
        let needle = format!("\"{field}\"");
        let Some(key_at) = text.find(&needle) else {
            continue;
        };
        let mut at = key_at + needle.len();
        while at < bytes.len() && (bytes[at] as char).is_whitespace() {
            at += 1;
        }
        if at >= bytes.len() || bytes[at] != b':' {
            continue;
        }
        at += 1;
        while at < bytes.len() && (bytes[at] as char).is_whitespace() {
            at += 1;
        }
        if at < bytes.len() && bytes[at] == b'"' {
            at += 1;
        }
        if at < bytes.len() {
            found.push((field.clone(), at));
        }
    }
    found
}

/// What share of the probability mass the chosen token held at its position.
///
/// The alternatives the server named are the only ones there is anything to say about, so
/// the mass is summed over those, deduplicated by text, with the chosen token included
/// whether or not the server listed it among its own alternatives. A position with no
/// alternatives reported yields the chosen token's own probability, which is the honest
/// answer: there is nothing to compare it against.
fn share_of_mass(token: &TokenLogprob) -> f64 {
    let chosen = token.logprob.exp();
    if !chosen.is_finite() {
        return 0.0;
    }
    let mut total = chosen;
    let mut alternatives = 0;
    for alternative in &token.top_logprobs {
        if alternative.token != token.token {
            total += alternative.logprob.exp();
            alternatives += 1;
        }
    }
    /* Nothing to normalise against, so the raw probability stands. Normalising a lone
    token against itself would report every such position as a certainty -- which is the
    exact overconfidence this type exists to catch, arrived at by arithmetic instead of by
    a model. A test holds this: a token the server gave an even chance and named no
    alternative for is a half, not a one. */
    if alternatives == 0 {
        return chosen.clamp(0.0, 1.0);
    }
    if total <= 0.0 || !total.is_finite() {
        return 0.0;
    }
    (chosen / total).clamp(0.0, 1.0)
}

/// How sure the judge was of each field, read off the token stream.
///
/// The first token of a value is the one that decides it, and for the answers a judgment is
/// made of that is the whole of it: `simple` and `hard` differ at their first token, and so
/// do `true` and `false`. So each field's number comes from the token covering the byte
/// where its value starts.
///
/// Every way this can fail returns a map without that field in it rather than a guess --
/// see `Confidence` for why that is the only safe direction. The token stream not
/// reconstructing the answer text is one of those ways: a tokeniser that emits bytes this
/// cannot follow leaves the offsets wrong, and a wrong offset would attach one field's
/// certainty to another field's value.
fn confidence_from(text: &str, tokens: &[TokenLogprob], answer: &Value) -> Confidence {
    let Some(fields) = answer.as_object() else {
        return Confidence::default();
    };
    let names: Vec<String> = fields.keys().cloned().collect();
    let offsets = value_offsets(text, &names);
    if offsets.is_empty() || tokens.is_empty() {
        return Confidence::default();
    }
    /* Where the generated text sits in what came back. The token stream covers what the
    model produced, which is the whole reply -- but `text` here is the whole reply too, so
    the stream starts at zero. Checked rather than assumed: if the concatenation does not
    appear at the front, the offsets cannot be trusted and nothing is reported. */
    let rebuilt: String = tokens.iter().map(|t| t.token.as_str()).collect();
    if !rebuilt.is_empty() && !text.starts_with(&rebuilt) && !text.contains(&rebuilt) {
        return Confidence::default();
    }
    let start = if text.starts_with(&rebuilt) {
        0
    } else {
        text.find(&rebuilt).unwrap_or(0)
    };

    let mut spans = Vec::with_capacity(tokens.len());
    let mut at = start;
    for token in tokens {
        let end = at + token.token.len();
        spans.push((at, end, token));
        at = end;
    }

    let mut sure = std::collections::BTreeMap::new();
    for (field, offset) in offsets {
        if let Some((_, _, token)) = spans
            .iter()
            .find(|(begin, end, _)| offset >= *begin && offset < *end)
        {
            sure.insert(field, share_of_mass(token));
        }
    }
    Confidence(sure)
}

/// Asks a local model for one structured judgment, with the schema enforced by the server.
///
/// `schema` is a JSON Schema object describing the whole answer. `budget` is how many tokens
/// the answer may take -- an explicit argument rather than one constant, because the two
/// callers are far apart: a router's verdict is four short fields (`VERDICT_TOKENS`), and a
/// rewritten page of instructions is a page. Without a cap at all, a model that ignores the
/// schema runs to the timeout producing nothing usable. Returns the parsed object, or an
/// error naming what went wrong -- the caller logs it and carries on unrouted.
///
/// Only the two local providers are accepted. The refusal for anything else is not a
/// limitation waiting to be lifted: the router exists partly to *avoid* cloud calls, and a
/// cloud judge would make the cheap half of the decision the expensive half.
pub fn judge(
    provider: Provider,
    endpoint: &str,
    model: &str,
    ask: Ask<'_>,
) -> Result<Judged, String> {
    if model.trim().is_empty() {
        return Err("no model to judge with".to_string());
    }
    let (text, tokens) = match provider {
        Provider::Ollama => judge_ollama(endpoint, model, &ask)?,
        Provider::LmStudio => judge_openai(endpoint, model, &ask)?,
        other => return Err(format!("{other} cannot be used as a local judge")),
    };
    // A schema-constrained server still sometimes wraps the object in a fence or puts a
    // sentence in front of it, and a model with no grammar support at all ignores the
    // field entirely. Both end up here as text that is nearly JSON, so the object is cut
    // out rather than the whole string parsed -- and if there is no object in it, that is
    // an error and not a verdict.
    let answer = parse_judgment(&text)?;
    let confidence = confidence_from(&text, &tokens, &answer);
    Ok(Judged { answer, confidence })
}

/// What came back, read as a verdict -- separated from the call so that every way a model
/// can disappoint here is testable without a server.
fn parse_judgment(text: &str) -> Result<Value, String> {
    /* An empty answer is its own report. "The judgment was not JSON:" with nothing after
    the colon is what the second desktop log said, and it reads as a parser that lost the
    text rather than as a model that sent none -- which cost a round trip to find out. */
    if text.trim().is_empty() {
        return Err(
            "the judge answered with nothing, which is what a model that thinks \
                    does when the whole verdict budget goes on the thinking"
                .to_string(),
        );
    }
    let body = text
        .find('{')
        .zip(text.rfind('}'))
        .filter(|(start, end)| end > start)
        .map(|(start, end)| &text[start..=end])
        .ok_or_else(|| format!("the judgment was not JSON: {}", first_line(text)))?;
    let parsed: Value = serde_json::from_str(body)
        .map_err(|e| format!("the judgment was not JSON ({e}): {}", first_line(body)))?;
    if parsed.is_object() {
        Ok(parsed)
    } else {
        Err("the judgment was JSON but not an object".to_string())
    }
}

/// The front of a model's answer, for an error message that has to fit on a line. Scrubbed
/// for the same reason `checked` scrubs a refusal: this quotes a server's own words back,
/// and a server that is echoing the request is the one most likely to be unparseable.
fn first_line(text: &str) -> String {
    let text = crate::secrets::scrub(text);
    text.trim()
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(120)
        .collect()
}

/// Ollama's own grammar-constrained output: a schema in `format`, not a request for JSON.
#[derive(Serialize)]
struct OllamaJudgeRequest<'a> {
    model: &'a str,
    messages: Vec<OllamaMessage>,
    stream: bool,
    format: &'a Value,
    /// `Some(false)` wherever the server says this model can think, and absent otherwise.
    ///
    /// A thinking model thinks by default, and the first desktop log of the Auto router
    /// shows what that costs here: `qwen3:8b` spent the whole verdict budget reasoning and
    /// handed back an empty answer, which arrived as "the judgment was not JSON:" with
    /// nothing after the colon. A judgment is three fixed fields under a grammar; there is
    /// nothing in it to think about, and the deliberation is pure cost in front of a reply.
    ///
    /// Sent only on the capability, never blind: Ollama refuses `think` outright for a
    /// model that does not have it, which would turn every judgment into an error on the
    /// models least able to afford one. Same rule as `OllamaRequest::think`.
    #[serde(skip_serializing_if = "Option::is_none")]
    think: Option<bool>,
    /// Asked for on every judgment, and sent unconditionally rather than on a probed
    /// capability. A server too old to know these two fields ignores them -- unknown
    /// fields in a request body are dropped, not refused -- and then answers without the
    /// array, which `confidence_from` reports as nothing known. That is the right
    /// degradation and it is why there is no probe here: the cost of being wrong is a
    /// router that behaves exactly as it did before, not a judgment that fails.
    logprobs: bool,
    /// Five is enough to tell a confident choice from a coin flip and small enough to cost
    /// nothing. The mass is normalised over whatever arrives, so the exact number changes
    /// how fine the reading is, not whether it is sound.
    top_logprobs: u32,
    options: OllamaJudgeOptions,
}

/// How many alternatives per position the judge asks the server to name.
const JUDGE_ALTERNATIVES: u32 = 5;

/// Temperature zero, because a judgment that differs between two identical questions is a
/// judgment nobody can check. `num_ctx` at the floor where it is sent at all: this request
/// is a system prompt and one sentence, and asking for a long window here would allocate a
/// KV cache the size of the chat's for a call that lasts a moment -- see
/// `local_context_window`. Left out entirely for a model already in memory, so that the
/// loaded instance is the one that answers; `judge_ollama` says why that matters.
#[derive(Serialize)]
struct OllamaJudgeOptions {
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_ctx: Option<u64>,
    /// A verdict is a handful of tokens. Without a cap, a model that ignores the schema
    /// runs on until the timeout and spends the whole budget saying nothing usable.
    num_predict: u32,
}

fn judge_ollama(
    endpoint: &str,
    model: &str,
    ask: &Ask<'_>,
) -> Result<(String, Vec<TokenLogprob>), String> {
    let request = OllamaJudgeRequest {
        model,
        messages: vec![
            OllamaMessage::plain("system", ask.system_prompt.to_string()),
            OllamaMessage::plain("user", ask.question.to_string()),
        ],
        stream: false,
        format: ask.schema,
        think: ollama_facts(endpoint, model)
            .thinking
            .unwrap_or(false)
            .then_some(false),
        logprobs: true,
        top_logprobs: JUDGE_ALTERNATIVES,
        options: OllamaJudgeOptions {
            temperature: 0.0,
            /* Named only when the model is being loaded for this call anyway. Ollama keys a
            loaded instance partly on its context size, so naming a different `num_ctx` for
            a model that is already in memory makes it load a *second* copy of the same
            model -- which on a card with one large model on it means evicting the one the
            reply is about to use, to decide where to send the reply. See
            `local_context_window` and the server-wide cliff #249 walked into. */
            num_ctx: (ask.pace != Pace::Warm).then_some(LOCAL_CTX_FLOOR),
            num_predict: ask.budget,
        },
    };
    let response: OllamaResponse = checked(
        Provider::Ollama,
        crate::net::post(&ollama_url(endpoint), "no judgment was asked for")?
            .config()
            .timeout_global(Some(ask.pace.timeout()))
            .http_status_as_error(false)
            .build()
            .send_json(request),
    )?
    .body_mut()
    .read_json()
    .map_err(|e| e.to_string())?;
    let tokens = response.logprobs.clone().unwrap_or_default();
    Ok((response.text().to_string(), tokens))
}

/// How many tokens a router's verdict may take. Three or four short fields.
pub const VERDICT_TOKENS: u32 = 120;

/// How many tokens a description of an attachment may take. A paragraph or two, or a
/// transcription of a sign or a table -- enough for the answering model to work from, and
/// short enough that it cannot crowd out the conversation it is being added to.
pub const LOOK_TOKENS: u32 = 400;

/// Ollama's shape for one look at an attachment: the images on the user message, where
/// `/api/chat` wants them, and nothing else different from a judgment.
#[derive(Serialize)]
struct OllamaLookRequest<'a> {
    model: &'a str,
    messages: Vec<OllamaMessage>,
    stream: bool,
    /// Same rule as the judge's, for the same reason: a vision model that thinks would
    /// spend the description budget reasoning about a picture nobody asked it to reason
    /// about, and Ollama refuses the field outright for a model without the capability.
    #[serde(skip_serializing_if = "Option::is_none")]
    think: Option<bool>,
    options: OllamaJudgeOptions,
}

/// Asks one model that can see to describe what is attached, so that a model that cannot
/// see has something to answer from.
///
/// Not a chat turn and deliberately not shaped like one. No history, no tools, no persona,
/// no memory: this model is not having the conversation, it is answering one question about
/// some pixels, and anything else handed to it is context it would be tempted to answer
/// from instead. The operator's own question goes in, because "describe this" and "is the
/// serial number on this label readable" want different descriptions of the same photo.
///
/// Ollama only, matching `known_blind_to_images` -- the capability list is what makes this
/// decidable, and no other local server answers it.
///
/// `pace` carries the same `num_ctx` rule as the judge: named only when this model is being
/// loaded anyway, because naming it for a resident model loads a second copy and that is
/// the server-wide cliff #249 walked into.
pub fn look(
    endpoint: &str,
    model: &str,
    question: &str,
    images: &[MediaAttachment],
    pace: Pace,
) -> Result<String, String> {
    if model.trim().is_empty() {
        return Err("no model to look with".to_string());
    }
    if images.is_empty() {
        return Err("nothing was attached to look at".to_string());
    }
    let asked = question.trim();
    let user = if asked.is_empty() {
        "Describe what is attached.".to_string()
    } else {
        format!("The person asked: {asked}")
    };
    let request = OllamaLookRequest {
        model,
        messages: vec![
            OllamaMessage::plain("system", LOOK_PROMPT.to_string()),
            OllamaMessage {
                role: "user".to_string(),
                content: user,
                images: images
                    .iter()
                    .map(|image| image.data_base64.clone())
                    .collect(),
                tool_calls: None,
                tool_name: None,
            },
        ],
        stream: false,
        think: ollama_facts(endpoint, model)
            .thinking
            .unwrap_or(false)
            .then_some(false),
        options: OllamaJudgeOptions {
            /* Liquid's own recommended setting for LFM3-VL, and the right end of the range
            for any model doing this job: a description is a reading of what is there, and
            an inventive one is worse than a dull one. */
            temperature: 0.1,
            num_ctx: (pace != Pace::Warm).then_some(LOCAL_CTX_FLOOR),
            num_predict: LOOK_TOKENS,
        },
    };
    let response: OllamaResponse = checked(
        Provider::Ollama,
        crate::net::post(&ollama_url(endpoint), "the attachment was not looked at")?
            .config()
            .timeout_global(Some(pace.timeout()))
            .http_status_as_error(false)
            .build()
            .send_json(request),
    )?
    .body_mut()
    .read_json()
    .map_err(|e| e.to_string())?;
    let seen = response.text().trim().to_string();
    if seen.is_empty() {
        return Err("the model that can see answered with nothing".to_string());
    }
    Ok(seen)
}

/// What the model that can see is told it is doing.
///
/// The three refusals in it are the whole of why this is safe to feed to another model: a
/// description that guesses is worse than no description, because the model that receives
/// it cannot tell the difference and the operator reading the answer certainly cannot.
const LOOK_PROMPT: &str = "You are looking at an attachment on behalf of another model that cannot see it. Describe what is actually there, in plain prose, so that the other model can answer the person's question from your words alone. Transcribe any text, numbers, labels or code exactly as they appear. Say what you cannot make out rather than filling it in, never guess at anything the image does not show, and do not answer the person's question yourself -- describing what is there is the whole job.";

/// The OpenAI-compatible spelling of the same thing, for LM Studio. `json_schema` rather
/// than `json_object`: the looser mode constrains the answer to *some* object, which for a
/// router means a verdict with the wrong field names in it.
#[derive(Serialize)]
struct OpenAiJudgeRequest<'a> {
    model: &'a str,
    messages: Vec<Value>,
    stream: bool,
    temperature: f32,
    max_tokens: u32,
    response_format: Value,
    /// The OpenAI spelling of the same two fields `OllamaJudgeRequest` explains, with the
    /// same reasoning: sent always, ignored by a server that does not know them, and a
    /// reply without the array means nothing is known rather than that anything failed.
    logprobs: bool,
    top_logprobs: u32,
}

fn judge_openai(
    endpoint: &str,
    model: &str,
    ask: &Ask<'_>,
) -> Result<(String, Vec<TokenLogprob>), String> {
    let (base, _) = openai_defaults(Provider::LmStudio, endpoint);
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    let request = OpenAiJudgeRequest {
        model,
        messages: vec![
            json!({"role": "system", "content": ask.system_prompt}),
            json!({"role": "user", "content": ask.question}),
        ],
        stream: false,
        temperature: 0.0,
        max_tokens: ask.budget,
        response_format: json!({
            "type": "json_schema",
            "json_schema": {"name": "verdict", "strict": true, "schema": ask.schema},
        }),
        logprobs: true,
        top_logprobs: JUDGE_ALTERNATIVES,
    };
    let response: Value = checked(
        Provider::LmStudio,
        crate::net::post(&url, "no judgment was asked for")?
            .config()
            .timeout_global(Some(ask.pace.timeout()))
            .http_status_as_error(false)
            .build()
            .send_json(request),
    )?
    .body_mut()
    .read_json()
    .map_err(|e| e.to_string())?;
    let text = response
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "the server answered without a message".to_string())?;
    // Absent on a server that ignored the request's `logprobs`, which is the ordinary case
    // on anything but LM Studio and is not an error -- see `Confidence`.
    let tokens = response
        .pointer("/choices/0/logprobs/content")
        .cloned()
        .and_then(|content| serde_json::from_value::<Vec<TokenLogprob>>(content).ok())
        .unwrap_or_default();
    Ok((text, tokens))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            role: role.to_string(),
            content: content.to_string(),
        }
    }

    /// The exact shape that produced a 400 in the field: the companion answered, then
    /// posted a status line, so two assistant turns ran together.
    #[test]
    fn two_replies_in_a_row_become_one_turn() {
        let out = alternating(vec![
            msg("user", "Claude?"),
            msg("assistant", "[HUD Alert: ...]"),
            msg("assistant", "Cognitive Core updated."),
            msg("user", "Claude you there?"),
        ]);
        let roles: Vec<&str> = out.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, vec!["user", "assistant", "user"]);
        // Joined rather than dropped -- both were really said.
        assert!(out[1].content.contains("HUD Alert"));
        assert!(out[1].content.contains("Cognitive Core updated."));
    }

    /// The other half of the same failure: the eight-message window can open on a reply,
    /// and the Messages API requires the first message to be the user's.
    #[test]
    fn a_window_opening_on_a_reply_starts_at_the_first_thing_the_operator_said() {
        let out = alternating(vec![
            msg("assistant", "...earlier reply"),
            msg("assistant", "and another"),
            msg("user", "now this"),
            msg("assistant", "answer"),
            msg("user", "and this"),
        ]);
        let roles: Vec<&str> = out.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, vec!["user", "assistant", "user"]);
        assert_eq!(out[0].content, "now this");
    }

    #[test]
    fn a_conversation_that_already_alternates_is_left_alone() {
        let original = vec![
            msg("user", "one"),
            msg("assistant", "two"),
            msg("user", "three"),
        ];
        assert_eq!(alternating(original.clone()), original);
    }

    /// A fresh session is one user message and nothing else, which is already valid.
    #[test]
    fn the_first_turn_of_a_session_survives() {
        let out = alternating(vec![msg("user", "hello")]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].role, "user");

        // And a history of nothing but replies leaves nothing to send rather than an
        // invalid request.
        assert!(alternating(vec![msg("assistant", "a"), msg("assistant", "b")]).is_empty());
    }

    /// Through the real payload builder, not just the helper: the failure this fixes came
    /// back if anyone removed the one call, and a test on `alternating` alone would not
    /// have noticed.
    #[test]
    fn the_anthropic_payload_is_always_in_a_shape_the_api_accepts() {
        let history = vec![
            Message {
                sender: "user".to_string(),
                text: "Claude?".to_string(),
                timestamp: String::new(),
                mode: None,
            },
            Message {
                sender: "assistant".to_string(),
                text: "[HUD Alert: ...]".to_string(),
                timestamp: String::new(),
                mode: None,
            },
            Message {
                sender: "assistant".to_string(),
                text: "Cognitive Core updated.".to_string(),
                timestamp: String::new(),
                mode: None,
            },
        ];
        let ctx = ChatContext {
            system_prompt: "be useful",
            history: &history,
            prompt: "Claude you there?",
            images: &[],
            agent_name: "R.E.D. 9000",
            tools: &[],
            exchanges: &[],
            reasoning: Reasoning::Off,
        };
        let payload = anthropic_payload("claude-opus-5", &ctx, true);

        assert_eq!(
            payload.messages[0].role, "user",
            "must open on the operator"
        );
        for pair in payload.messages.windows(2) {
            assert_ne!(
                pair[0].role, pair[1].role,
                "roles have to alternate: {:?}",
                payload.messages
            );
        }
    }

    /// A 400 means the request was wrong, not the key or the network, and the provider's
    /// own body says which part. Paraphrasing that away is what left an operator reading
    /// "http status: 400" with nothing to act on.
    #[test]
    fn a_rejected_request_keeps_what_the_provider_said_about_it() {
        let raw = "http status: 400 -- {\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"messages: roles must alternate between \\\"user\\\" and \\\"assistant\\\"\"}}";
        let explained = explain_failure(Provider::Anthropic, "", raw);
        assert!(
            explained.contains("rejected the request itself"),
            "{explained}"
        );
        assert!(explained.contains("roles must alternate"), "{explained}");

        // Still distinct from the key being wrong, which is a different fix.
        let unauthorized = explain_failure(Provider::Anthropic, "", "http status: 401");
        assert!(unauthorized.contains("API KEY"), "{unauthorized}");
    }

    /// Each provider reports its token counts in a different shape and a different place.
    /// These parse the real ones -- the counts were being thrown away and replaced with a
    /// four-characters-per-token guess, and nothing would have noticed if a rename upstream
    /// silently turned them all back into None.
    #[test]
    fn ollama_reports_its_counts_and_its_own_generation_time() {
        let final_chunk: OllamaResponse = serde_json::from_str(
            r#"{"message":{"content":""},"done":true,"prompt_eval_count":41,"eval_count":128,"eval_duration":2000000000}"#,
        )
        .unwrap();
        let usage = final_chunk
            .usage()
            .expect("the last chunk carries the counts");
        assert_eq!(usage.prompt_tokens, 41);
        assert_eq!(usage.completion_tokens, 128);
        assert_eq!(usage.eval_nanos, Some(2_000_000_000));

        // Every chunk before the last one has no counts, and must not claim any.
        let mid: OllamaResponse =
            serde_json::from_str(r#"{"message":{"content":"hi"},"done":false}"#).unwrap();
        assert_eq!(mid.text(), "hi");
        assert_eq!(mid.usage(), None);
    }

    #[test]
    fn the_openai_shape_reports_usage_on_a_chunk_with_no_choices() {
        let chunk: OpenAiStreamChunk = serde_json::from_str(
            r#"{"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":34}}"#,
        )
        .unwrap();
        let usage = TokenUsage::from(chunk.usage.expect("the usage chunk"));
        assert_eq!(usage.prompt_tokens, 12);
        assert_eq!(usage.completion_tokens, 34);
        assert_eq!(usage.eval_nanos, None, "only Ollama measures its own time");

        let ordinary: OpenAiStreamChunk =
            serde_json::from_str(r#"{"choices":[{"delta":{"content":"hi"}}]}"#).unwrap();
        assert!(ordinary.usage.is_none());
    }

    /// include_usage goes only to the two providers that document it. LM Studio is the
    /// local one and the one most likely to be an older build or a look-alike, and a
    /// rejected request there would cost a working setup to gain a number that matters
    /// less locally than throughput does.
    #[test]
    fn only_the_providers_that_document_it_are_asked_for_stream_usage() {
        assert!(reports_stream_usage(Provider::OpenAi));
        assert!(reports_stream_usage(Provider::Groq));
        assert!(!reports_stream_usage(Provider::LmStudio));

        let ctx = ChatContext {
            system_prompt: "s",
            history: &[],
            prompt: "p",
            images: &[],
            agent_name: "A1",
            tools: &[],
            exchanges: &[],
            reasoning: Reasoning::Off,
        };
        let (_, lm) = openai_payload(
            Provider::LmStudio,
            "http://localhost:1234/v1",
            "m",
            &ctx,
            true,
        );
        assert!(
            serde_json::to_string(&lm)
                .unwrap()
                .find("stream_options")
                .is_none(),
            "LM Studio must not be sent a field it may reject"
        );
        let (_, openai) = openai_payload(Provider::OpenAi, "", "gpt-4o-mini", &ctx, true);
        assert!(serde_json::to_string(&openai)
            .unwrap()
            .contains("include_usage"));
        // Never on the non-streaming path, where the field means nothing.
        let (_, blocking) = openai_payload(Provider::OpenAi, "", "gpt-4o-mini", &ctx, false);
        assert!(!serde_json::to_string(&blocking)
            .unwrap()
            .contains("stream_options"));
    }

    #[test]
    fn gemini_reports_a_running_total_on_every_chunk() {
        let chunk: GeminiResponse = serde_json::from_str(
            r#"{"candidates":[],"usageMetadata":{"promptTokenCount":7,"candidatesTokenCount":19,"totalTokenCount":26}}"#,
        )
        .unwrap();
        let usage = TokenUsage::from(chunk.usage_metadata.expect("usageMetadata"));
        assert_eq!(usage.prompt_tokens, 7);
        assert_eq!(usage.completion_tokens, 19);
    }

    /// Anthropic splits it: the input count arrives once inside message_start, the output
    /// count as a running total on message_delta. Reading only one of the two events would
    /// report half the turn.
    #[test]
    fn anthropic_splits_its_counts_across_two_events() {
        let start: AnthropicStreamEvent = serde_json::from_str(
            r#"{"type":"message_start","message":{"usage":{"input_tokens":55,"output_tokens":1}}}"#,
        )
        .unwrap();
        assert_eq!(
            start.message.and_then(|m| m.usage).map(|u| u.input_tokens),
            Some(55)
        );

        let delta: AnthropicStreamEvent =
            serde_json::from_str(r#"{"type":"message_delta","usage":{"output_tokens":203}}"#)
                .unwrap();
        assert_eq!(delta.usage.map(|u| u.output_tokens), Some(203));

        // A plain text delta carries neither, and must not be read as zero counts.
        let text: AnthropicStreamEvent =
            serde_json::from_str(r#"{"type":"content_block_delta","delta":{"text":"hello"}}"#)
                .unwrap();
        assert!(text.message.is_none() && text.usage.is_none());
    }

    /// A model with no reported properties is None, not a LocalCapability full of blanks:
    /// the panel has to be able to tell "nothing said" from "said nothing useful".
    #[test]
    fn an_empty_capability_is_no_capability() {
        assert!(LocalCapability::default().is_empty());
        assert!(!LocalCapability {
            context_tokens: Some(8192),
            ..Default::default()
        }
        .is_empty());
    }

    #[test]
    fn sse_lines_are_classified() {
        assert!(matches!(
            sse_line("data: {\"a\":1}"),
            SseLine::Data("{\"a\":1}")
        ));
        assert!(matches!(sse_line("data: [DONE]"), SseLine::End));
        assert!(matches!(sse_line("event: message_stop"), SseLine::Ignore));
        assert!(matches!(sse_line(""), SseLine::Ignore));
        assert!(matches!(sse_line(": keep-alive"), SseLine::Ignore));
    }

    /// A relay carrying `said`, as a provider would have filled it.
    fn relayed(said: &str) -> Relay<'static> {
        let mut relay = Relay::quiet(true);
        relay.say(said);
        relay
    }

    #[test]
    fn an_empty_stream_is_an_error_not_an_empty_reply() {
        assert!(finish_with(&mut relayed("   \n "), None, Vec::new()).is_err());
        assert_eq!(
            finish_with(&mut relayed(" hello "), None, Vec::new())
                .unwrap()
                .text,
            "hello"
        );
    }

    /// The failure this sits on: a thinking model whose stream ends after `</think>` has
    /// produced no answer, and reporting that as "no content" throws away the one thing it
    /// did produce.
    #[test]
    fn a_turn_that_was_only_thinking_is_not_an_empty_stream() {
        let completion = finish_with(
            &mut relayed("<think>nearly there</think>"),
            None,
            Vec::new(),
        )
        .unwrap();
        assert!(completion.text.is_empty());
        assert_eq!(completion.reasoning, "nearly there");
    }

    #[test]
    fn payloads_match_between_blocking_and_streaming() {
        // The whole point of sharing the builders: only the stream flag differs.
        let ctx = ChatContext {
            system_prompt: "be helpful",
            history: &[],
            prompt: "hello",
            images: &[],
            agent_name: "HALCY",
            tools: &[],
            exchanges: &[],
            reasoning: Reasoning::Off,
        };
        let blocking = serde_json::to_value(anthropic_payload("m", &ctx, false)).unwrap();
        let streaming = serde_json::to_value(anthropic_payload("m", &ctx, true)).unwrap();
        assert_eq!(blocking["messages"], streaming["messages"]);
        assert_eq!(blocking["system"], streaming["system"]);
        assert_eq!(blocking["stream"], serde_json::json!(false));
        assert_eq!(streaming["stream"], serde_json::json!(true));
    }

    #[test]
    fn an_unset_model_falls_back_per_provider() {
        let ctx = ChatContext {
            system_prompt: "s",
            history: &[],
            prompt: "p",
            images: &[],
            agent_name: "a",
            tools: &[],
            exchanges: &[],
            reasoning: Reasoning::Off,
        };
        assert_eq!(
            ollama_payload("", &ctx, true, LocalFacts::default()).model,
            "llama3.1",
            "the fallback is a model that can call tools, not one that cannot"
        );
        let (url, payload) = openai_payload(Provider::Groq, "", "", &ctx, true);
        assert_eq!(payload.model, "llama-3.3-70b-versatile");
        assert!(url.starts_with("https://api.groq.com/"));
        assert_eq!(gemini_model(""), "gemini-2.0-flash");
    }
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    /// The four causes that actually happen, each named in terms of the thing the
    /// operator would have to change.
    #[test]
    fn a_rejected_key_says_so_and_points_at_the_setting() {
        let msg = explain_failure(Provider::OpenAi, "", "http status: 401");
        assert!(msg.contains("rejected the API key"), "{msg}");
        assert!(msg.contains("API KEY in Settings"), "{msg}");
    }

    /// A gateway's refusals have to send the operator to the gateway's own fields, not to
    /// the provider ones they may have filled in correctly for something else.
    #[test]
    fn a_gateway_refusal_names_the_gateways_own_settings() {
        let key = explain_failure(Provider::Gateway, "", "http status: 401");
        assert!(key.contains("GATEWAY KEY"), "{key}");
        assert!(!key.contains("API KEY"), "{key}");

        // A model id a gateway does not route may be a typo or may be a model this key was
        // never granted, and the operator cannot tell which from here -- so the message
        // must not assert the first and must point at the list, which settles both.
        let model = explain_failure(Provider::Gateway, "", "http status: 404");
        assert!(model.contains("model list"), "{model}");
        assert!(
            !model.contains("MODEL NAME / ID"),
            "a gateway has no such field: {model}"
        );
    }

    /// Guessing a model id for a gateway would pick which company answers and who gets
    /// billed, so there is deliberately no default to fall back on.
    #[test]
    fn a_gateway_gets_no_default_model() {
        let (_, default_model) = openai_defaults(Provider::Gateway, "https://gw.example/v1");
        assert!(
            default_model.is_empty(),
            "a gateway must not have a guessed default model, got {default_model:?}"
        );
        // And its address is used exactly as given, rather than being replaced by one of
        // the hardcoded provider bases.
        let (base, _) = openai_defaults(Provider::Gateway, "https://gw.example/v1");
        assert_eq!(base, "https://gw.example/v1");
    }

    #[test]
    fn a_wrong_model_name_is_not_reported_as_a_key_problem() {
        let msg = explain_failure(Provider::Anthropic, "", "http status: 404");
        assert!(msg.contains("no model by that name"), "{msg}");
        assert!(msg.contains("MODEL NAME"), "{msg}");
    }

    /// The local providers are the ones where "nothing is listening" is the likely
    /// story, and the endpoint is the thing to check -- so it appears in the message.
    #[test]
    fn a_dead_local_server_names_the_endpoint() {
        let msg = explain_failure(
            Provider::LmStudio,
            "http://localhost:1234/v1",
            "io error: Connection refused (os error 111)",
        );
        assert!(msg.contains("http://localhost:1234/v1"), "{msg}");
        assert!(msg.contains("lmstudio"), "{msg}");
    }

    #[test]
    fn a_proxy_refusal_is_not_blamed_on_the_key() {
        let msg = explain_failure(
            Provider::OpenAi,
            "",
            "CONNECT proxy failed: proxy server responded 403/403",
        );
        assert!(msg.contains("proxy"), "{msg}");
        assert!(!msg.contains("API key"), "{msg}");
    }

    /// Anything unrecognised keeps the original text rather than being guessed at.
    #[test]
    fn an_unknown_failure_is_passed_through_verbatim() {
        let msg = explain_failure(Provider::Gemini, "", "something nobody has seen before");
        assert!(msg.contains("something nobody has seen before"), "{msg}");
    }

    // ------------------------------------------------ native tool calling

    fn a_tool() -> crate::tools::ToolSchema {
        crate::tools::ToolSchema {
            name: "read_file",
            description: "Read a file",
            input_schema: json!({
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"],
            }),
            mutating: false,
            always_allowable: true,
        }
    }

    fn with_tools<'a>(
        tools: &'a [crate::tools::ToolSchema],
        exchanges: &'a [Exchange],
    ) -> ChatContext<'a> {
        ChatContext {
            system_prompt: "be useful",
            history: &[],
            prompt: "what is in /etc/hostname?",
            images: &[],
            agent_name: "R.E.D. 9000",
            tools,
            exchanges,
            reasoning: Reasoning::Off,
        }
    }

    fn one_round() -> Vec<Exchange> {
        vec![
            Exchange::Called {
                text: "Let me look.".to_string(),
                calls: vec![NativeCall {
                    id: "call_1".to_string(),
                    tool: "read_file".to_string(),
                    arguments: json!({"path": "/etc/hostname"}),
                }],
            },
            Exchange::Returned(vec![CallResult {
                id: "call_1".to_string(),
                tool: "read_file".to_string(),
                output: "aether".to_string(),
            }]),
        ]
    }

    /// A turn with no tools must look exactly like it did before native tools existed:
    /// the field is absent, not an empty array. Some models behave differently when told
    /// they have a toolbox with nothing in it.
    #[test]
    fn no_tools_means_no_tools_field_at_all() {
        let tools = Vec::new();
        let ctx = with_tools(&tools, &[]);

        let anthropic = serde_json::to_value(anthropic_payload("m", &ctx, true)).unwrap();
        assert!(anthropic.get("tools").is_none(), "{anthropic}");

        let (_, openai) = openai_payload(Provider::OpenAi, "", "", &ctx, true);
        let openai = serde_json::to_value(openai).unwrap();
        assert!(openai.get("tools").is_none(), "{openai}");

        let gemini = serde_json::to_value(gemini_payload(&ctx)).unwrap();
        assert!(gemini.get("tools").is_none(), "{gemini}");
    }

    /// Each provider spells the same tool out in its own shape. These are the three wire
    /// formats verified against the published request schemas.
    #[test]
    fn each_provider_declares_a_tool_in_its_own_shape() {
        let tools = vec![a_tool()];
        let ctx = with_tools(&tools, &[]);

        let anthropic = serde_json::to_value(anthropic_payload("m", &ctx, true)).unwrap();
        let declared = &anthropic["tools"][0];
        assert_eq!(declared["name"], "read_file");
        assert_eq!(declared["input_schema"]["required"], json!(["path"]));

        let (_, openai) = openai_payload(Provider::OpenAi, "", "", &ctx, true);
        let openai = serde_json::to_value(openai).unwrap();
        let declared = &openai["tools"][0];
        assert_eq!(declared["type"], "function");
        assert_eq!(declared["function"]["name"], "read_file");
        assert_eq!(
            declared["function"]["parameters"]["required"],
            json!(["path"])
        );

        let gemini = serde_json::to_value(gemini_payload(&ctx)).unwrap();
        let declared = &gemini["tools"][0]["functionDeclarations"][0];
        assert_eq!(declared["name"], "read_file");
        assert_eq!(declared["parameters"]["required"], json!(["path"]));
    }

    /// Anthropic wants the whole round back as content blocks, and every result for the
    /// round in a single user message -- splitting them teaches the model to ask for one
    /// tool at a time.
    #[test]
    fn anthropic_replays_a_round_as_content_blocks() {
        let tools = vec![a_tool()];
        let exchanges = one_round();
        let payload = serde_json::to_value(anthropic_payload(
            "m",
            &with_tools(&tools, &exchanges),
            true,
        ))
        .unwrap();
        let messages = payload["messages"].as_array().unwrap();

        assert_eq!(messages.len(), 3, "{payload}");
        assert_eq!(messages[0]["role"], "user");

        assert_eq!(messages[1]["role"], "assistant");
        let blocks = messages[1]["content"].as_array().unwrap();
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[1]["type"], "tool_use");
        assert_eq!(blocks[1]["id"], "call_1");
        assert_eq!(blocks[1]["input"]["path"], "/etc/hostname");

        assert_eq!(messages[2]["role"], "user");
        let blocks = messages[2]["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0]["type"], "tool_result");
        assert_eq!(blocks[0]["tool_use_id"], "call_1");
        assert_eq!(blocks[0]["content"], "aether");
    }

    /// An answer sent back to be cited goes after the round it is about, as the model's
    /// words and then the reason -- and on every provider the turns still alternate, which
    /// Anthropic and Gemini refuse a request for breaking.
    #[test]
    fn an_answer_sent_back_follows_the_round_on_every_provider() {
        let tools = vec![a_tool()];
        let mut exchanges = one_round();
        exchanges.push(Exchange::Retold {
            answer: "It is aether.".to_string(),
            notice: "[CITE YOUR SOURCES]".to_string(),
        });
        let ctx = with_tools(&tools, &exchanges);

        let anthropic = serde_json::to_value(anthropic_payload("m", &ctx, true)).unwrap();
        let messages = anthropic["messages"].as_array().unwrap();
        let roles: Vec<&str> = messages
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(
            roles,
            ["user", "assistant", "user", "assistant", "user"],
            "{anthropic}"
        );
        assert_eq!(messages[3]["content"][0]["text"], "It is aether.");
        assert_eq!(messages[4]["content"][0]["text"], "[CITE YOUR SOURCES]");

        let (_, openai) = openai_payload(Provider::OpenAi, "", "", &ctx, true);
        let openai = serde_json::to_value(openai).unwrap();
        let tail: Vec<(&str, &str)> = openai["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .take(2)
            .map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap()))
            .collect();
        assert_eq!(
            tail,
            [
                ("user", "[CITE YOUR SOURCES]"),
                ("assistant", "It is aether.")
            ],
            "{openai}"
        );

        let gemini = serde_json::to_value(gemini_payload(&ctx)).unwrap();
        let contents = gemini["contents"].as_array().unwrap();
        let last = &contents[contents.len() - 1];
        let before = &contents[contents.len() - 2];
        assert_eq!(before["role"], "model");
        assert_eq!(before["parts"][0]["text"], "It is aether.");
        assert_eq!(last["role"], "user");
        assert_eq!(last["parts"][0]["text"], "[CITE YOUR SOURCES]");
    }

    /// OpenAI is the other arrangement: the call rides on the assistant message and each
    /// result is its own `tool` message quoting the id it answers. Arguments go back as
    /// the JSON string they arrived as, not as an object.
    #[test]
    fn openai_replays_a_round_as_tool_messages() {
        let tools = vec![a_tool()];
        let exchanges = one_round();
        let (_, payload) = openai_payload(
            Provider::OpenAi,
            "",
            "",
            &with_tools(&tools, &exchanges),
            true,
        );
        let payload = serde_json::to_value(payload).unwrap();
        let messages = payload["messages"].as_array().unwrap();

        let asked = messages
            .iter()
            .find(|m| m["tool_calls"].is_array())
            .unwrap();
        assert_eq!(asked["role"], "assistant");
        let call = &asked["tool_calls"][0];
        assert_eq!(call["id"], "call_1");
        assert_eq!(call["type"], "function");
        assert_eq!(call["function"]["name"], "read_file");
        assert_eq!(call["function"]["arguments"], r#"{"path":"/etc/hostname"}"#);

        let answered = messages.iter().find(|m| m["role"] == "tool").unwrap();
        assert_eq!(answered["tool_call_id"], "call_1");
        assert_eq!(answered["content"], "aether");
    }

    #[test]
    fn gemini_replays_a_round_as_function_parts() {
        let tools = vec![a_tool()];
        let exchanges = one_round();
        let payload =
            serde_json::to_value(gemini_payload(&with_tools(&tools, &exchanges))).unwrap();
        let contents = payload["contents"].as_array().unwrap();

        let asked = contents.last().unwrap();
        // The last model turn: the first is the acknowledgement the system prompt is
        // dressed up as, which carries nothing to find.
        let model_turn = contents
            .iter()
            .rev()
            .find(|c| c["role"] == "model")
            .unwrap();
        let call = model_turn["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|p| p.get("functionCall"))
            .unwrap();
        assert_eq!(call["name"], "read_file");
        assert_eq!(call["args"]["path"], "/etc/hostname");

        // The answer is the last turn, and `response` is an object rather than a bare
        // string -- Gemini rejects a string there.
        assert_eq!(asked["role"], "user");
        let answer = &asked["parts"][0]["functionResponse"];
        assert_eq!(answer["name"], "read_file");
        assert_eq!(answer["response"]["result"], "aether");
    }

    /// OpenAI streams a call in fragments whose only reliable field is `index`: the id and
    /// name arrive once and the arguments dribble in as unparseable partial JSON.
    #[test]
    fn openai_reassembles_a_call_from_its_fragments() {
        let mut builder = OpenAiCallBuilder::default();
        for data in [
            r#"{"index":0,"id":"call_7","type":"function","function":{"name":"read_file","arguments":""}}"#,
            r#"{"index":0,"function":{"arguments":"{\"pa"}}"#,
            r#"{"index":0,"function":{"arguments":"th\": \"/etc/hostname\"}"}}"#,
        ] {
            let chunk: OpenAiToolCallChunk = serde_json::from_str(data).unwrap();
            builder.absorb(&[chunk]);
        }

        let calls = builder.finish().unwrap();
        assert_eq!(
            calls,
            vec![NativeCall {
                id: "call_7".to_string(),
                tool: "read_file".to_string(),
                arguments: json!({"path": "/etc/hostname"}),
            }]
        );
    }

    /// Two calls in one round are told apart by index alone, and come back in index order.
    #[test]
    fn openai_keeps_two_calls_in_the_same_round_apart() {
        let mut builder = OpenAiCallBuilder::default();
        for data in [
            r#"{"index":1,"id":"b","function":{"name":"get_time","arguments":"{}"}}"#,
            r#"{"index":0,"id":"a","function":{"name":"read_file","arguments":"{\"path\":\"/x\"}"}}"#,
        ] {
            let chunk: OpenAiToolCallChunk = serde_json::from_str(data).unwrap();
            builder.absorb(&[chunk]);
        }

        let calls = builder.finish().unwrap();
        let names: Vec<&str> = calls.iter().map(|c| c.tool.as_str()).collect();
        assert_eq!(names, vec!["read_file", "get_time"]);
        assert_eq!(calls[1].arguments, json!({}));
    }

    /// Anthropic spreads a call across three event types. The arguments are not valid JSON
    /// until the last fragment lands, so nothing can be parsed before content_block_stop.
    #[test]
    fn anthropic_reassembles_a_call_across_its_events() {
        let mut builder = AnthropicCallBuilder::default();
        let start: AnthropicContentBlock = serde_json::from_str(
            r#"{"type":"tool_use","id":"toolu_1","name":"read_file","input":{}}"#,
        )
        .unwrap();
        builder.start(1, &start);
        builder.fragment(1, "{\"path\"");
        builder.fragment(1, ": \"/etc/hostname\"}");
        builder.stop(1).unwrap();

        assert_eq!(
            builder.finish(),
            vec![NativeCall {
                id: "toolu_1".to_string(),
                tool: "read_file".to_string(),
                arguments: json!({"path": "/etc/hostname"}),
            }]
        );
    }

    /// Block 0 of a reply is usually text, and its start and stop events must not produce
    /// a call made of nothing.
    #[test]
    fn a_text_block_closing_is_not_mistaken_for_a_call() {
        let mut builder = AnthropicCallBuilder::default();
        let text: AnthropicContentBlock =
            serde_json::from_str(r#"{"type":"text","text":""}"#).unwrap();
        builder.start(0, &text);
        builder.stop(0).unwrap();
        assert!(builder.finish().is_empty());
    }

    /// A tool that takes no arguments sends no fragments, which means `{}` rather than a
    /// broken call.
    #[test]
    fn an_argument_less_call_means_an_empty_object() {
        assert_eq!(parse_arguments("").unwrap(), json!({}));
        assert_eq!(parse_arguments("   ").unwrap(), json!({}));
        assert!(parse_arguments("{\"half\":").is_err());
    }

    /// Gemini names a call instead of giving it an id, and the id is optional -- the name
    /// stands in so there is always something to match the answer to.
    #[test]
    fn a_gemini_call_without_an_id_falls_back_to_its_name() {
        let call: GeminiFunctionCall =
            serde_json::from_str(r#"{"name":"get_time","args":{}}"#).unwrap();
        let call = NativeCall::from(call);
        assert_eq!(call.id, "get_time");
        assert_eq!(call.tool, "get_time");
        assert_eq!(call.arguments, json!({}));
    }

    /// A round that is only a tool call carries no text, and that is a complete answer
    /// rather than the "stream ended without any content" failure an empty reply is.
    #[test]
    fn a_reply_that_is_only_a_tool_call_is_not_an_empty_stream() {
        let call = NativeCall {
            id: "a".to_string(),
            tool: "get_time".to_string(),
            arguments: json!({}),
        };
        let completion = finish_with(&mut Relay::quiet(true), None, vec![call]).unwrap();
        assert!(completion.text.is_empty());
        assert_eq!(completion.calls.len(), 1);

        assert!(finish_with(&mut Relay::quiet(true), None, Vec::new()).is_err());
    }

    // ------------------------------------------------------- reasoning

    /// Feeds `deltas` through a splitter one at a time, the way a stream arrives.
    fn split_stream(deltas: &[&str]) -> (String, String) {
        let mut splitter = ThoughtSplitter::default();
        let mut answer = String::new();
        let mut thought = String::new();
        for delta in deltas {
            let out = splitter.push(delta);
            answer.push_str(&out.answer);
            thought.push_str(&out.thought);
        }
        let tail = splitter.finish();
        answer.push_str(&tail.answer);
        thought.push_str(&tail.thought);
        (answer, thought)
    }

    #[test]
    fn an_inline_thought_is_taken_out_of_the_answer() {
        let (answer, thought) =
            split_stream(&["<think>the user wants F1 results</think>Lando won."]);
        assert_eq!(answer, "Lando won.");
        assert_eq!(thought, "the user wants F1 results");
    }

    /// The reason this cannot be done by stripping tags at the end of the turn: on a 7B the
    /// thought is most of the turn, and a tag split across two deltas is the normal case,
    /// not an edge one. Tokenizers break `<think>` into `<`, `think`, `>` routinely.
    #[test]
    fn a_tag_split_across_deltas_is_still_a_tag() {
        let (answer, thought) = split_stream(&["<", "thi", "nk", ">", "hmm", "</", "think", ">ok"]);
        assert_eq!(answer, "ok", "no part of the tag may reach the answer");
        assert_eq!(thought, "hmm");
    }

    #[test]
    fn the_longer_spelling_is_recognised_too() {
        let (answer, thought) = split_stream(&["<thinking>so</thinking>done"]);
        assert_eq!(answer, "done");
        assert_eq!(thought, "so");
    }

    /// Text before a thought is answer text, and it must be released as it arrives rather
    /// than held until the thought closes -- otherwise the operator watches a blank reply.
    #[test]
    fn prose_either_side_of_a_thought_is_answer() {
        let mut splitter = ThoughtSplitter::default();
        let first = splitter.push("One moment. <thi");
        assert_eq!(first.answer, "One moment. ", "held only the partial tag");
        let rest = splitter.push("nk>work</think> Done.");
        assert_eq!(rest.answer, " Done.");
        assert_eq!(rest.thought, "work");
    }

    /// A thought that never closes is a stream that was cut off mid-thought. Releasing it
    /// into the answer is exactly the bug this exists to prevent.
    #[test]
    fn an_unclosed_thought_never_becomes_the_answer() {
        let (answer, thought) = split_stream(&["<think>halfway through"]);
        assert!(answer.is_empty(), "{answer:?}");
        assert_eq!(thought, "halfway through");
    }

    /// Nothing to do, and nothing held back: the overwhelming majority of replies.
    #[test]
    fn an_answer_with_no_thought_in_it_passes_through_whole() {
        let (answer, thought) = split_stream(&["Hello", " there", "."]);
        assert_eq!(answer, "Hello there.");
        assert!(thought.is_empty());
    }

    /// The interaction the coordinator asked to be sure of, and the reason the splitter runs
    /// *before* the fence filter rather than after it.
    ///
    /// A thinking model reasons about whether to call a tool, and reasoning about a tool
    /// call means writing one. If that reached the tool protocol, two things would break at
    /// once: `FenceFilter` would open on the fence inside the thought and swallow the real
    /// answer that follows, and `parse_round` would run a call the model was only weighing.
    #[test]
    fn a_tool_fence_inside_a_thought_reaches_neither_the_filter_nor_the_parser() {
        let said = "<think>I could run ```tool\n{\"tool\": \"search_web\"}\n``` but I know \
                    this one.</think>Paris.";

        let (answer, thought) = split_stream(&[said]);
        assert_eq!(answer, "Paris.", "the answer must survive intact");
        assert!(thought.contains("search_web"), "{thought:?}");

        // What the operator sees, and what the parser is handed, are both built from the
        // answer side alone.
        let mut filter = crate::tools::protocol::FenceFilter::new();
        let mut shown = filter.push(&answer);
        shown.push_str(&filter.finish());
        assert_eq!(shown, "Paris.");

        let round = crate::tools::protocol::parse_round(&answer);
        assert!(round.calls.is_empty(), "{round:#?}");
        assert!(round.malformed.is_empty(), "{round:#?}");

        // And the same text, unsplit, is what used to happen: the call runs.
        let unsplit = crate::tools::protocol::parse_round(said);
        assert_eq!(
            unsplit.calls.len(),
            1,
            "if this stops being true the test above proves nothing"
        );
    }

    /// A real tool call, outside any thought, still has to work -- the splitter is not
    /// allowed to buy safety by eating calls.
    #[test]
    fn a_tool_fence_outside_a_thought_still_reaches_the_parser() {
        let (answer, _) = split_stream(&[
            "<think>I should look.</think>Checking.\n```tool\n{\"tool\": \"get_time\"}\n```",
        ]);
        let round = crate::tools::protocol::parse_round(&answer);
        assert_eq!(round.calls.len(), 1, "{round:#?}");
        assert_eq!(round.calls[0].tool, "get_time");
    }

    #[test]
    fn with_reasoning_off_the_thought_is_still_removed_but_not_kept() {
        let mut relay = Relay::quiet(false);
        relay.say("<think>working</think>Answer.");
        let (answer, reasoning) = relay.finish();
        assert_eq!(answer, "Answer.");
        assert!(
            reasoning.is_empty(),
            "off means not shown, but never means left in the answer"
        );
    }

    #[test]
    fn the_setting_round_trips_and_an_unknown_word_leaves_the_default() {
        for key in ["off", "auto", "low", "medium", "high"] {
            assert_eq!(Reasoning::from_setting(key).as_key(), key);
        }
        assert_eq!(Reasoning::from_setting("OFF"), Reasoning::Off);
        // Including the empty string: a setting nobody has saved must not read as "off".
        assert_eq!(Reasoning::from_setting(""), Reasoning::Auto);
        assert_eq!(Reasoning::from_setting("enthusiastically"), Reasoning::Auto);
    }

    /// The field that breaks a working local setup if it is sent carelessly: Ollama refuses
    /// `think` outright for a model without the capability.
    #[test]
    fn ollama_is_only_asked_to_think_when_its_server_says_the_model_can() {
        let base = with_tools(&[], &[]);
        let can_think = LocalFacts {
            thinking: Some(true),
            ..LocalFacts::default()
        };
        let cannot = LocalFacts {
            thinking: Some(false),
            ..LocalFacts::default()
        };
        // An older Ollama that reports no capabilities at all. Not the same as a no, and
        // the field still must not be sent -- it would be refused.
        let did_not_say = LocalFacts::default();

        let asked = ChatContext {
            reasoning: Reasoning::High,
            ..base
        };
        for facts in [cannot, did_not_say] {
            assert_eq!(
                ollama_payload("qwen3", &asked, true, facts).think,
                None,
                "a model not known to think must never be sent the field"
            );
        }

        let automatic = ChatContext {
            reasoning: Reasoning::Auto,
            ..base
        };
        assert_eq!(
            ollama_payload("qwen3", &automatic, true, can_think).think,
            Some(true)
        );

        // And `false` rather than nothing when it is switched off: a thinking model thinks
        // by default, so turning it off means saying so.
        let silenced = ChatContext {
            reasoning: Reasoning::Off,
            ..base
        };
        assert_eq!(
            ollama_payload("qwen3", &silenced, true, can_think).think,
            Some(false)
        );
    }

    #[test]
    fn ollamas_own_thinking_field_is_read_as_reasoning() {
        let chunk: OllamaResponse =
            serde_json::from_str(r#"{"message":{"content":"Hi","thinking":"who is asking"}}"#)
                .unwrap();
        let mut relay = Relay::quiet(true);
        relay.thinking(chunk.thought());
        relay.say(chunk.text());
        assert_eq!(
            relay.finish(),
            ("Hi".to_string(), "who is asking".to_string())
        );
    }

    /// The failure this exists to stop: an operator picks an effort level, then a model
    /// that cannot use one, and every reply fails for carrying a field they never typed.
    #[test]
    fn a_model_that_rejects_the_effort_field_is_asked_again_without_it() {
        assert!(refused_the_effort_field(
            "http status: 400 -- {\"error\":{\"message\":\"Unrecognized request argument \
             supplied: reasoning_effort\"}}"
        ));
        assert!(refused_the_effort_field(
            "http status: 400 -- reasoning_effort is not supported with this model"
        ));
    }

    /// Narrow on purpose. A blanket "retry a 400 without the extras" would hide a wrong
    /// model name behind a second identical failure, and the body naming the model is the
    /// most useful thing the operator gets.
    #[test]
    fn any_other_refusal_is_left_to_reach_the_operator() {
        assert!(!refused_the_effort_field(
            "http status: 404 -- model gpt-4o-mimi does not exist"
        ));
        assert!(!refused_the_effort_field(
            "http status: 400 -- invalid value for temperature"
        ));
        // The field named without a refusal around it is not a refusal of the field.
        assert!(!refused_the_effort_field("reasoning_effort: high"));
    }

    /// Trident, 2026-10-26: "Honestly I don't think I have LM Studio installed" -- after
    /// being told "lmstudio rejected the request itself". The `lmstudio` key drives every
    /// OpenAI-compatible local server, and the scanner is careful to call them "Local
    /// server on port 1234"; the product guess was being made at the last moment, in the
    /// one place he reads.
    #[test]
    fn a_local_openai_server_is_not_called_a_product_it_might_not_be() {
        let said = explain_failure(
            Provider::LmStudio,
            "http://localhost:1234/v1",
            "http status: 400 -- something went wrong",
        );
        assert!(
            !said.to_lowercase().contains("lm studio") && !said.contains("lmstudio"),
            "it cannot know which program this is: {said}"
        );
        assert!(
            said.contains("http://localhost:1234/v1"),
            "the endpoint is the only thing that identifies it: {said}"
        );
    }

    /// A context too small for the system prompt is not a long conversation, and the
    /// operator cannot fix it from inside AETHER1 -- so the message has to say both.
    #[test]
    fn a_context_overflow_says_it_is_the_prompt_and_where_to_raise_it() {
        let said = explain_failure(
            Provider::LmStudio,
            "http://localhost:1234/v1",
            "http status: 400 -- request (5242 tokens) exceeds the available context size \
             (4096 tokens), try increasing it",
        );
        assert!(said.contains("prompt alone did not fit"), "{said}");
        assert!(said.contains("ctx-size"), "{said}");
        assert!(
            said.contains("5242"),
            "the server's own words still come through: {said}"
        );
    }

    /// An organisation-level Anthropic key names a header as its fix, and AETHER1 has
    /// nowhere to put a header. The actionable half is the other half of what Anthropic
    /// says, so the paraphrase has to lead with the key rather than with the header name.
    #[test]
    fn an_organisation_scoped_anthropic_key_is_told_to_use_a_workspace_key() {
        let said = explain_failure(
            Provider::Anthropic,
            "",
            "http status: 400 -- {\"type\":\"error\",\"error\":{\"type\":\
             \"invalid_request_error\",\"message\":\"This API key is not scoped to a \
             workspace, so this request must include the anthropic-workspace-id header \
             with the ID of the workspace to use.\"}}",
        );
        assert!(
            said.contains("create one inside a workspace"),
            "it says to get a different key, not to find a header field: {said}"
        );
        assert!(
            said.contains("anthropic-workspace-id"),
            "Anthropic's own words still come through: {said}"
        );
    }

    /// LM Studio is asked rather than assumed about now, so the refusal has to be
    /// recognised as narrowly as the effort field's -- a 400 naming a missing model must
    /// still reach the operator as itself rather than being swallowed as "no tools here".
    #[test]
    fn a_server_rejecting_the_tools_field_is_recognised() {
        assert!(refused_the_tools_field(
            "http status: 400 -- unrecognized request argument supplied: tools"
        ));
        assert!(refused_the_tools_field(
            "http status: 400 -- tools are not supported by this model"
        ));
        assert!(!refused_the_tools_field(
            "http status: 404 -- model qwythos-9b does not exist"
        ));
        // The word in prose, with nothing refusing anything, is not a refusal.
        assert!(!refused_the_tools_field("the model called two tools"));
    }

    /// Unknown has to mean yes, or this is the hardcoded "LM Studio cannot" all over
    /// again. The memo only ever turns to no, and only when a server has said so.
    #[test]
    fn a_server_that_has_not_refused_is_still_asked() {
        let _facts = super::local_facts_guard();
        assert!(!refused_tools(
            "http://localhost:1234/v1",
            "never-seen-model"
        ));
        remember_tool_refusal("http://localhost:1234/v1", "a-model-that-said-no");
        assert!(refused_tools(
            "http://localhost:1234/v1",
            "a-model-that-said-no"
        ));
        // One model's no is not another's, and not another endpoint's.
        assert!(!refused_tools(
            "http://localhost:1234/v1",
            "a-different-model"
        ));
        assert!(!refused_tools(
            "http://elsewhere:1234/v1",
            "a-model-that-said-no"
        ));
        forget_local_facts();
        assert!(
            !refused_tools("http://localhost:1234/v1", "a-model-that-said-no"),
            "reopening the hub asks the server again"
        );
    }

    #[test]
    fn both_spellings_of_the_openai_reasoning_field_are_read() {
        let under_score: OpenAiStreamDelta =
            serde_json::from_str(r#"{"reasoning_content":"a"}"#).unwrap();
        assert_eq!(under_score.reasoning_content.as_deref(), Some("a"));
        let plain: OpenAiStreamDelta = serde_json::from_str(r#"{"reasoning":"b"}"#).unwrap();
        assert_eq!(plain.reasoning.as_deref(), Some("b"));
    }

    /// The claim Auto prints has to be true on the wire, and on most providers turning
    /// reasoning "off" from `Auto` changes nothing at all.
    #[test]
    fn a_direct_answer_is_only_claimed_where_the_request_really_differs() {
        use Reasoning::*;
        // Ollama, the case it was built for: a real off switch at any effort, but only
        // for a model the server says can think.
        assert!(off_is_a_different_request(Provider::Ollama, Auto, true));
        assert!(off_is_a_different_request(Provider::Ollama, High, true));
        assert!(!off_is_a_different_request(Provider::Ollama, Auto, false));
        assert!(!off_is_a_different_request(Provider::Ollama, Off, true));
        // LM Studio is never asked for reasoning either way.
        for setting in [Auto, Low, High] {
            assert!(
                !off_is_a_different_request(Provider::LmStudio, setting, true),
                "LM Studio is never sent an effort, so Auto cannot take one away"
            );
        }
        // The effort and budget providers: `Off` and `Auto` are the same request.
        for provider in [
            Provider::OpenAi,
            Provider::Groq,
            Provider::Gateway,
            Provider::Anthropic,
            Provider::Gemini,
        ] {
            assert!(
                !off_is_a_different_request(provider, Auto, false),
                "{provider}: Auto and Off both send nothing"
            );
            assert!(
                off_is_a_different_request(provider, Medium, false),
                "{provider}: a named effort is something Off can take away"
            );
        }
    }

    /// Only the providers that document the field, and never at `Auto`: the field itself is
    /// what an older OpenAI-compatible server rejects.
    #[test]
    fn reasoning_effort_goes_only_where_it_is_documented() {
        let asked = ChatContext {
            reasoning: Reasoning::High,
            ..with_tools(&[], &[])
        };
        for provider in [Provider::OpenAi, Provider::Groq, Provider::Gateway] {
            let (_, payload) = openai_payload(provider, "https://x/v1", "m", &asked, false);
            assert_eq!(
                payload.reasoning_effort,
                Some("high"),
                "{provider} documents reasoning_effort"
            );
        }
        let (_, local) = openai_payload(Provider::LmStudio, "http://x/v1", "m", &asked, false);
        assert_eq!(
            local.reasoning_effort, None,
            "LM Studio is never sent a field it might reject"
        );

        let automatic = ChatContext {
            reasoning: Reasoning::Auto,
            ..with_tools(&[], &[])
        };
        let (_, payload) = openai_payload(Provider::OpenAi, "https://x/v1", "m", &automatic, false);
        assert_eq!(payload.reasoning_effort, None, "auto asks for nothing");
    }

    /// Anthropic cannot be asked to think and to use tools in the same request until an
    /// Exchange carries thinking signatures -- see the field's own note. Pinned here so the
    /// combination cannot be switched on by accident.
    #[test]
    fn anthropic_is_not_asked_to_think_while_tools_are_on_the_request() {
        let tools = [a_tool()];
        let with = ChatContext {
            reasoning: Reasoning::Medium,
            ..with_tools(&tools, &[])
        };
        assert!(anthropic_payload("claude-opus-5", &with, true)
            .thinking
            .is_none());

        let without = ChatContext {
            reasoning: Reasoning::Medium,
            ..with_tools(&[], &[])
        };
        let thinking = anthropic_payload("claude-opus-5", &without, true)
            .thinking
            .expect("asked for, with no tools in the way");
        assert_eq!(thinking["type"], "enabled");
        let budget = thinking["budget_tokens"].as_u64().unwrap();
        assert!(
            budget < u64::from(ANTHROPIC_MAX_TOKENS),
            "a budget at the cap is a reply that thinks and then cannot answer"
        );
        assert!(budget >= 1024, "below Anthropic's minimum is a 400");
    }

    #[test]
    fn gemini_is_only_sent_a_thinking_config_when_one_was_asked_for() {
        let automatic = ChatContext {
            reasoning: Reasoning::Auto,
            ..with_tools(&[], &[])
        };
        assert!(gemini_payload(&automatic).generation_config.is_none());

        let asked = ChatContext {
            reasoning: Reasoning::Low,
            ..with_tools(&[], &[])
        };
        let config = gemini_payload(&asked).generation_config.unwrap();
        assert_eq!(config["thinkingConfig"]["includeThoughts"], true);
        assert!(config["thinkingConfig"]["thinkingBudget"].as_i64().unwrap() > 0);
    }

    #[test]
    fn a_gemini_thought_part_is_not_part_of_the_answer() {
        let candidate: GeminiCandidate = serde_json::from_str(
            r#"{"content":{"parts":[{"text":"weighing it","thought":true},{"text":"Yes."}]}}"#,
        )
        .unwrap();
        let mut relay = Relay::quiet(true);
        for part in candidate.content.parts {
            let text = part.text.unwrap_or_default();
            if part.thought == Some(true) {
                relay.thinking(&text);
            } else {
                relay.say(&text);
            }
        }
        assert_eq!(
            relay.finish(),
            ("Yes.".to_string(), "weighing it".to_string())
        );
    }

    #[test]
    fn an_anthropic_thinking_delta_is_not_part_of_the_answer() {
        let event: AnthropicStreamEvent = serde_json::from_str(
            r#"{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"let me see"}}"#,
        )
        .unwrap();
        let delta = event.delta.unwrap();
        assert_eq!(delta.thinking.as_deref(), Some("let me see"));
        assert!(delta.text.is_none(), "the two never share a field");
    }

    /// The gate on sending `think`, read off `/api/show`.
    #[test]
    fn the_thinking_capability_is_read_from_what_the_server_lists() {
        let decode = |body: &str| -> Option<bool> {
            capability_of(&serde_json::from_str(body).unwrap(), "thinking")
        };
        assert_eq!(
            decode(r#"{"capabilities":["completion","tools","thinking"]}"#),
            Some(true)
        );
        assert_eq!(
            decode(r#"{"capabilities":["completion","tools"]}"#),
            Some(false),
            "a server that listed its capabilities and did not list thinking has said no"
        );
        assert_eq!(
            decode("{}"),
            None,
            "an older Ollama says nothing, which is not the same as no"
        );
    }

    /// The probe records nothing when the server did not answer the question.
    ///
    /// Nothing is listening on this port, so the send fails for a reason that has nothing
    /// to do with the tool field. Recording a refusal here would pin every later turn to
    /// the text protocol over a dropped packet -- and because a `yes` is cached too, it
    /// would stay pinned.
    #[test]
    fn a_probe_that_went_unanswered_decides_nothing() {
        let _facts = super::local_facts_guard();
        let endpoint = "http://127.0.0.1:65533";
        for provider in [Provider::Ollama, Provider::LmStudio] {
            forget_local_facts();
            assert_eq!(
                probe_tool_field(provider, endpoint, "", "no-one-home"),
                None,
                "{provider}: an unreachable server has not said anything"
            );
            assert_eq!(
                tool_field_known(endpoint, "no-one-home"),
                None,
                "{provider}: and nothing is cached about it"
            );
            assert!(
                !refused_tools(endpoint, "no-one-home"),
                "{provider}: silence is not a refusal"
            );
        }
        forget_local_facts();
    }

    /// A provider that documents the field is not probed at all, and neither is one with
    /// no server to ask.
    #[test]
    fn only_the_two_local_shapes_are_probed() {
        let _facts = super::local_facts_guard();
        forget_local_facts();
        for provider in [
            Provider::OpenAi,
            Provider::Groq,
            Provider::Gemini,
            Provider::Anthropic,
            Provider::Offline,
        ] {
            assert_eq!(
                probe_tool_field(provider, "http://127.0.0.1:65533", "", "m"),
                None,
                "{provider} is not asked a question it has already answered"
            );
        }
        forget_local_facts();
    }

    /// An answer already on record is the answer, and costs no request. The `yes` half
    /// matters as much as the `no`: without it the probe would run again every turn
    /// against every server that does carry the field.
    #[test]
    fn a_settled_question_is_not_asked_again() {
        let _facts = super::local_facts_guard();
        let endpoint = "http://127.0.0.1:65533";
        forget_local_facts();
        remember_tool_field(endpoint, "yes-model", true);
        remember_tool_field(endpoint, "no-model", false);
        // Nothing is listening, so a value coming back at all proves the memo answered.
        assert_eq!(
            probe_tool_field(Provider::Ollama, endpoint, "", "yes-model"),
            Some(true)
        );
        assert_eq!(
            probe_tool_field(Provider::Ollama, endpoint, "", "no-model"),
            Some(false)
        );
        assert!(refused_tools(endpoint, "no-model"));
        assert!(!refused_tools(endpoint, "yes-model"));
        forget_local_facts();
        assert_eq!(
            tool_field_known(endpoint, "yes-model"),
            None,
            "changing the server drops both answers"
        );
    }

    /// The Ollama path makes the same bargain, and the request it builds honours the memo
    /// however it was built.
    ///
    /// Two separate holes, both reachable before this: `/api/chat` had no
    /// retry-without-tools at all, so a server that would not carry the field ended the
    /// turn with nothing rather than falling back to the fenced protocol; and the payload
    /// is rebuilt below the decision -- the retry that drops streaming does exactly
    /// that -- so a rebuilt one re-sent a list already refused.
    #[test]
    fn a_remembered_refusal_strips_tools_from_a_rebuilt_ollama_payload() {
        let _facts = super::local_facts_guard();
        let endpoint = "http://127.0.0.1:65535";
        let model = "a-server-that-said-no";
        forget_local_facts();
        assert!(
            !refused_tools(endpoint, model),
            "nothing is assumed about a server that has not been asked"
        );
        remember_tool_refusal(endpoint, model);

        let mut payload = OllamaChatRequest {
            model: model.to_string(),
            messages: Vec::new(),
            stream: false,
            options: OllamaOptions {
                temperature: 0.7,
                top_p: 0.9,
                num_ctx: 16_384,
            },
            tools: Some(Vec::new()),
            think: None,
        };
        // The send itself cannot reach anything on port 65535, which is the point: the
        // field has to be gone before the request leaves, not after it is refused again.
        let _ = ollama_send(endpoint, std::time::Duration::from_millis(50), &mut payload);
        assert!(
            payload.tools.is_none(),
            "a refusal already on record is not paid for a second time"
        );
        forget_local_facts();
    }

    /// Both local providers carry tools now. LM Studio was excluded on the guess that it
    /// would be an old build and reject the field; the cost of that guess was that no
    /// model behind it could call a tool however capable it was, and nothing said so. It
    /// is asked, and `refused_tools` remembers a no -- the same bargain the effort field
    /// is on. Offline stays off because there is no server to ask.
    #[test]
    fn every_provider_with_a_server_to_ask_is_asked_about_tools() {
        assert!(Provider::Ollama.supports_native_tools());
        assert!(Provider::LmStudio.supports_native_tools());
        assert!(!Provider::Offline.supports_native_tools());
        for provider in [
            Provider::OpenAi,
            Provider::Groq,
            Provider::Gemini,
            Provider::Anthropic,
        ] {
            assert!(provider.supports_native_tools(), "{provider}");
        }
    }

    /// LM Studio's own list answers the question its OpenAI-compatible surface cannot, and
    /// the window read off it is the one the server has *opened*, clamped down but never up.
    #[test]
    fn lm_studio_reports_the_window_it_has_opened() {
        let body = serde_json::json!({"data": [
            {"id": "other-model", "max_context_length": 8_192},
            {
                "id": "qwen2.5-7b-instruct",
                "type": "llm",
                "quantization": "Q4_K_M",
                "max_context_length": 32_768,
                "loaded_context_length": 8_192,
            },
            {"id": "listed-not-loaded", "max_context_length": 4_096},
        ]});

        let loaded = lmstudio_capability_of(&body, "qwen2.5-7b-instruct").expect("it is listed");
        assert_eq!(
            loaded.window_tokens,
            Some(8_192),
            "the opened window wins over the model's maximum"
        );
        assert_eq!(
            loaded.context_tokens,
            Some(32_768),
            "the panel's second half"
        );
        assert_eq!(loaded.quantization.as_deref(), Some("Q4_K_M"));

        let idle = lmstudio_capability_of(&body, "listed-not-loaded").expect("it is listed");
        assert_eq!(
            idle.window_tokens,
            Some(4_096),
            "nothing is loaded, so its maximum is the honest answer"
        );

        assert!(
            lmstudio_capability_of(&body, "never-heard-of-it").is_none(),
            "a model the server does not list says nothing about a window"
        );
    }

    /// An **opened** window is memory LM Studio has already spent, so it is used whole --
    /// the baseline is Ollama's reload rule and decides nothing on a server AETHER1 cannot
    /// ask for a window at all.
    #[test]
    fn an_opened_lm_studio_window_is_used_whole() {
        let big = serde_json::json!({"data": [
            {"id": "m", "max_context_length": 262_144, "loaded_context_length": 262_144}
        ]});
        assert_eq!(
            lmstudio_capability_of(&big, "m").and_then(|c| c.window_tokens),
            Some(262_144),
            "{}",
            "the operator opened this window; holding the conversation to 16K of it pays the \
             memory and declines the benefit"
        );

        // The model's own maximum is a different kind of fact -- nothing here can open that
        // window, so a conversation sized for it would cost the turn.
        let idle = serde_json::json!({"data": [{"id": "m", "max_context_length": 262_144}]});
        assert_eq!(
            lmstudio_capability_of(&idle, "m").and_then(|c| c.window_tokens),
            Some(LOCAL_CTX_BASELINE),
            "{}",
            "a window that is merely possible is still held to the baseline"
        );

        // Below the floor and left there: AETHER1 does not choose this window, so raising
        // the figure would be claiming room the server has not opened.
        let small = serde_json::json!({"data": [
            {"id": "m", "max_context_length": 2_048, "loaded_context_length": 2_048}
        ]});
        assert_eq!(
            lmstudio_capability_of(&small, "m").and_then(|c| c.window_tokens),
            Some(2_048),
            "{}",
            "a 2,048-token window is a fact, not a figure to be improved"
        );
    }

    /// The three cloud providers whose models are all far above the floor get it, so the
    /// conversation budget runs at all; the gateway and Groq do not, because nothing here
    /// can be true of whatever they were pointed at.
    #[test]
    fn a_cloud_provider_is_given_a_floor_and_the_gateway_is_not() {
        for provider in [Provider::Anthropic, Provider::OpenAi, Provider::Gemini] {
            let floor = declared_window(provider).expect("answers no probe, must be budgeted");
            assert!(
                floor > LOCAL_CTX_BASELINE,
                "{provider:?} holds far more than a local model and the floor must say so, \
                 not borrow Ollama's reload rule"
            );
        }
        // Each provider's own figure, not one number for all three: the point of the change.
        assert_eq!(declared_window(Provider::Anthropic), Some(200_000));
        assert_eq!(declared_window(Provider::OpenAi), Some(128_000));
        assert_eq!(declared_window(Provider::Gemini), Some(1_000_000));
        assert_eq!(declared_window(Provider::Gateway), None);
        // Left out on purpose: some models in Groq's catalogue have an 8K window, and a
        // claim above that against one of those is a refused request rather than a shorter
        // memory. Both learn their real window from a refusal instead.
        assert_eq!(declared_window(Provider::Groq), None);
        // Probed, not assumed -- a declared figure here would be a second answer to a
        // question `ollama_capability` and `lmstudio_capability` already answer.
        assert_eq!(declared_window(Provider::Ollama), None);
        assert_eq!(declared_window(Provider::LmStudio), None);
        assert_eq!(declared_window(Provider::Offline), None);
    }

    /// The three sentences the three providers actually use, each naming two figures, and the
    /// smaller of the two is the limit every time -- necessarily, since the request was
    /// refused for exceeding it.
    #[test]
    fn a_length_refusal_names_the_real_window() {
        assert_eq!(
            refused_for_length(
                "400: This model's maximum context length is 8192 tokens, however you \
                 requested 10000 tokens"
            ),
            Some(8_192),
            "OpenAI names the limit first"
        );
        assert_eq!(
            refused_for_length("400: prompt is too long: 215000 tokens > 200000 maximum"),
            Some(200_000),
            "Anthropic names it second"
        );
        assert_eq!(
            refused_for_length(
                "400: The input token count (1189051) exceeds the maximum number of tokens \
                 allowed (1000000)."
            ),
            Some(1_000_000),
            "Gemini names it second, in brackets"
        );
        // A model id with a date in it cannot win a minimum, which is the whole reason the
        // rule is a minimum rather than a position in the sentence.
        assert_eq!(
            refused_for_length(
                "400: model claude-sonnet-4-5-20250929: prompt is too long: 215000 tokens > \
                 200000 maximum"
            ),
            Some(200_000)
        );
    }

    /// Narrow on purpose: a refusal about anything else must reach the operator as itself
    /// rather than being read as a window, and a figure too small to be a window is not one.
    #[test]
    fn only_a_length_refusal_is_read_as_a_window() {
        assert_eq!(
            refused_for_length("404: model gpt-5-turbo does not exist (status 404)"),
            None,
            "a wrong model name is not a window"
        );
        assert_eq!(refused_for_length("401: incorrect api key provided"), None);
        assert_eq!(
            refused_for_length("400: maximum context length is 4096 tokens"),
            None,
            "{}",
            "below the floor nothing is recorded: that is where status codes live, and a \
             window that small cannot carry this app's prompt anyway"
        );
    }

    /// A learned figure narrows and never widens, because every figure in that map came from
    /// something refusing a turn.
    #[test]
    fn a_learned_window_keeps_the_smaller_figure() {
        let _guard = local_facts_guard();
        forget_local_facts();
        assert_eq!(learned_window("https://api.example/v1", "m"), None);
        remember_window_limit("https://api.example/v1", "m", 200_000);
        assert_eq!(learned_window("https://api.example/v1", "m"), Some(200_000));
        remember_window_limit("https://api.example/v1", "m", 32_000);
        assert_eq!(
            learned_window("https://api.example/v1", "m"),
            Some(32_000),
            "the limit that still refuses is the one that binds"
        );
        remember_window_limit("https://api.example/v1", "m", 128_000);
        assert_eq!(
            learned_window("https://api.example/v1", "m"),
            Some(32_000),
            "a later, larger refusal does not widen what is already known to refuse"
        );
        // Another model on the same provider is a separate question.
        assert_eq!(learned_window("https://api.example/v1", "other"), None);
        forget_local_facts();
        assert_eq!(
            learned_window("https://api.example/v1", "m"),
            None,
            "an operator who changed their server is asking for this to be dropped too"
        );
    }

    /// A model that says nothing about its context gets the floor rather than Ollama's
    /// 4096 default, a model that reports less than the floor gets what it has, and a
    /// 128K model is capped -- a window that size is gigabytes of KV cache.
    #[test]
    fn the_local_context_window_is_clamped_at_both_ends() {
        // With nothing known about the machine, the clamp is what it always was.
        assert_eq!(local_context_window(None, None), LOCAL_CTX_FLOOR);
        assert_eq!(local_context_window(Some(0), None), LOCAL_CTX_FLOOR);
        assert_eq!(local_context_window(Some(2048), None), 2048);
        assert_eq!(local_context_window(Some(4096), None), 4096);
        assert_eq!(local_context_window(Some(8192), None), LOCAL_CTX_FLOOR);
        assert_eq!(local_context_window(Some(32_768), None), LOCAL_CTX_BASELINE);
        assert_eq!(
            local_context_window(Some(131_072), None),
            LOCAL_CTX_BASELINE
        );
    }

    /// The two numbers a window is chosen from, read off one `/api/show` body and the tag
    /// it was asked about.
    #[test]
    fn a_models_size_comes_off_the_body_and_its_routing_off_the_tag() {
        let body = serde_json::json!({
            "details": {"parameter_size": "8.0B", "quantization_level": "Q4_K_M"}
        });
        let dense = model_size_of(&body, "qwen3:8b").expect("both halves are there");
        assert!((dense.weights_gb - 8.0 * 0.62).abs() < 1e-9);
        assert!((dense.active_params_b - 8.0).abs() < 1e-9);

        let moe_body = serde_json::json!({
            "details": {"parameter_size": "30.5B", "quantization_level": "Q4_K_M"}
        });
        let moe = model_size_of(&moe_body, "qwen3:30b-a3b").expect("both halves are there");
        assert!(
            (moe.active_params_b - 3.0).abs() < 1e-9,
            "the tag said a3b and the body could not have: {moe:?}"
        );
        assert!(
            moe.weights_gb > dense.weights_gb,
            "it still weighs what it weighs"
        );
    }

    /// `lfm2.5:latest` is the tag a plain `ollama pull lfm2.5` leaves behind, and it names
    /// no size, so neither the name's routing nor the name's total is any help: the body
    /// reports 8.3B and nothing in the request says a token routes through 1.5B of it.
    ///
    /// This is the only path where that tag can be got right, which is why the published
    /// figure is consulted here and not only in the name parser.
    #[test]
    fn the_liquid_tags_routing_comes_from_the_card_when_the_tag_is_silent() {
        let body = serde_json::json!({
            "details": {"parameter_size": "8.3B", "quantization_level": "Q4_K_M"}
        });
        for tag in [
            "lfm2.5:latest",
            "lfm2.5",
            "lfm2.5:8b",
            "lfm2.5:8b-a1b-q4_K_M",
        ] {
            let sized = model_size_of(&body, tag).expect("both halves are there");
            assert!(
                (sized.active_params_b - 1.5).abs() < 1e-9,
                "{tag} routes through 1.5B whatever its tag says: {sized:?}"
            );
            assert!(
                (sized.weights_gb - 8.3 * 0.62).abs() < 1e-9,
                "{tag} still weighs what the body says it weighs: {sized:?}"
            );
        }
    }

    #[test]
    fn half_a_fit_is_no_fit() {
        // No quantisation reported: nothing to turn a parameter count into gigabytes with.
        let no_quant = serde_json::json!({"details": {"parameter_size": "8.0B"}});
        assert_eq!(model_size_of(&no_quant, "qwen3:8b"), None);
        // No parameter count: nothing to size a cache with.
        let no_size = serde_json::json!({"details": {"quantization_level": "Q4_K_M"}});
        assert_eq!(model_size_of(&no_size, "qwen3:8b"), None);
        // An older server that reports no details at all -- the case the clamp alone
        // already handled, and still does.
        assert_eq!(model_size_of(&serde_json::json!({}), "qwen3:8b"), None);
    }

    /// With no size known, the room is unknown rather than zero -- which is what leaves the
    /// window exactly where it was before this existed.
    #[test]
    fn a_server_that_reports_no_size_leaves_the_window_to_the_old_clamp() {
        let facts = LocalFacts {
            tools: Some(true),
            context_tokens: Some(131_072),
            thinking: None,
            vision: None,
            model: None,
        };
        assert_eq!(local_context_room(facts), None);
        assert_eq!(
            local_context_window(facts.context_tokens, local_context_room(facts)),
            LOCAL_CTX_BASELINE
        );
    }

    /// The third clamp, and the one #249 did not have.
    #[test]
    fn a_window_the_card_has_no_room_for_is_not_asked_for() {
        // A model built for 128K, on a machine with room for the floor and no more.
        assert_eq!(
            local_context_window(Some(131_072), Some(crate::fit::CTX_FLOOR)),
            LOCAL_CTX_FLOOR,
            "what the card has room for wins over what the model was built with"
        );
        // And it only ever takes away. A machine with room to spare does not get to hand a
        // 2048-token model a bigger window than it has.
        assert_eq!(
            local_context_window(Some(2048), Some(LOCAL_CTX_BASELINE as u32)),
            2048,
            "room is a ceiling, never a floor"
        );
    }

    /// The two modules must agree about the bounds, because they are the same bounds: `fit`
    /// chooses a window out of them and this function clamps to them, and a disagreement
    /// would be two numbers deciding one thing again.
    #[test]
    fn the_fit_ladder_and_this_clamp_share_their_bounds() {
        assert_eq!(u64::from(crate::fit::CTX_FLOOR), LOCAL_CTX_FLOOR);
        assert_eq!(u64::from(crate::fit::CTX_BASELINE), LOCAL_CTX_BASELINE);
    }

    /// `capabilities` present and without "tools" is a real "it cannot"; the field missing
    /// altogether is no answer at all, and must not become a false.
    #[test]
    fn tool_capability_distinguishes_no_from_unknown() {
        let says_yes = json!({"capabilities": ["completion", "tools", "vision"]});
        let says_no = json!({"capabilities": ["completion"]});
        let silent = json!({"details": {"parameter_size": "7B"}});
        assert_eq!(capability_of(&says_yes, "tools"), Some(true));
        assert_eq!(capability_of(&says_no, "tools"), Some(false));
        assert_eq!(capability_of(&silent, "tools"), None);
    }

    /// The chat payload sends real turns with real roles. The old `/api/generate` payload
    /// flattened them into one "USER: ...\nA1: ..." string handed over as a single user
    /// message, which is why a model answered by continuing the script instead of replying.
    #[test]
    fn the_chat_payload_sends_turns_not_a_transcript() {
        let history = vec![
            Message {
                sender: "user".to_string(),
                text: "first question".to_string(),
                timestamp: String::new(),
                mode: None,
            },
            Message {
                sender: "a1".to_string(),
                text: "first answer".to_string(),
                timestamp: String::new(),
                mode: None,
            },
        ];
        let ctx = ChatContext {
            system_prompt: "you are A1",
            history: &history,
            prompt: "second question",
            images: &[],
            agent_name: "A1",
            tools: &[],
            exchanges: &[],
            reasoning: Reasoning::Off,
        };
        let payload = ollama_payload("llama3.1", &ctx, true, LocalFacts::default());
        let roles: Vec<&str> = payload.messages.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        assert_eq!(payload.messages[3].content, "second question");
        assert!(payload.tools.is_none(), "no tools offered, so none sent");
    }

    /// A tool round goes back in Ollama's shape: the assistant message carries
    /// `tool_calls`, and each result is its own `tool` message naming the tool it answers.
    #[test]
    fn a_tool_round_is_replayed_in_ollamas_shape() {
        let exchanges = vec![
            Exchange::Called {
                text: String::new(),
                calls: vec![NativeCall {
                    id: "call_0".to_string(),
                    tool: "search_web".to_string(),
                    arguments: json!({"query": "latest f1 result"}),
                }],
            },
            Exchange::Returned(vec![CallResult {
                id: "call_0".to_string(),
                tool: "search_web".to_string(),
                output: "eight results".to_string(),
            }]),
        ];
        let schema = crate::tools::ToolSchema {
            name: "search_web",
            description: "search the web",
            input_schema: json!({"type": "object"}),
            mutating: false,
            always_allowable: true,
        };
        let schemas = [schema];
        let ctx = ChatContext {
            system_prompt: "you are A1",
            history: &[],
            prompt: "who won",
            images: &[],
            agent_name: "A1",
            tools: &schemas,
            exchanges: &exchanges,
            reasoning: Reasoning::Off,
        };
        let payload = ollama_payload("llama3.1", &ctx, true, LocalFacts::default());
        let roles: Vec<&str> = payload.messages.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool"]);
        assert!(payload.messages[2].tool_calls.is_some());
        assert_eq!(
            payload.messages[3].tool_name.as_deref(),
            Some("search_web"),
            "Ollama has no call ids, so the tool name is what pairs a result to its call"
        );
        let tools = payload.tools.expect("the schema was offered");
        assert_eq!(tools.len(), 1);
    }

    /// A streamed call arrives whole, on one object, with no id -- unlike OpenAI, where it
    /// is reassembled from fragments keyed by index.
    #[test]
    fn a_streamed_ollama_call_is_read_off_one_object() {
        let chunk: OllamaResponse = serde_json::from_str(
            r#"{"message":{"content":"","tool_calls":[{"function":{"name":"search_web","arguments":{"query":"f1"}}}]},"done":false}"#,
        )
        .expect("a chat chunk parses");
        let calls = chunk.calls(0);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].tool, "search_web");
        assert_eq!(calls[0].arguments, json!({"query": "f1"}));
        assert_eq!(
            calls[0].id, "call_0",
            "positional, because Ollama issues none"
        );
    }

    /// The judgment payload for a model that is already in memory names no context size.
    ///
    /// Ollama keys a loaded instance partly on its context size, so a judgment that names
    /// its own `num_ctx` for a resident model makes the server load a second copy of that
    /// model -- which is both the slow path this is meant to avoid and, on a card with one
    /// large model on it, an eviction of the model the reply is about to use.
    #[test]
    fn a_warm_judgment_does_not_name_a_context_size_and_a_loading_one_does() {
        let schema = json!({"type": "object"});
        let payload = |pace| {
            serde_json::to_value(OllamaJudgeRequest {
                model: "qwen3:14b",
                messages: vec![],
                stream: false,
                format: &schema,
                think: None,
                logprobs: true,
                top_logprobs: JUDGE_ALTERNATIVES,
                options: OllamaJudgeOptions {
                    temperature: 0.0,
                    num_ctx: (pace != Pace::Warm).then_some(LOCAL_CTX_FLOOR),
                    num_predict: VERDICT_TOKENS,
                },
            })
            .expect("a request serialises")
        };
        assert!(
            payload(Pace::Warm).pointer("/options/num_ctx").is_none(),
            "the loaded instance is the one that should answer"
        );
        assert_eq!(
            payload(Pace::Loading).pointer("/options/num_ctx"),
            Some(&json!(LOCAL_CTX_FLOOR)),
            "a model being loaded for this call is loaded at the floor, not the chat's size"
        );
    }

    /// Both judge dialects ask for the alternatives, because a verdict with no confidence
    /// attached is the thing this was added to stop.
    #[test]
    fn a_judgment_asks_for_the_alternatives_at_each_position() {
        let schema = json!({"type": "object"});
        let ollama = serde_json::to_value(OllamaJudgeRequest {
            model: "qwen3:8b",
            messages: vec![],
            stream: false,
            format: &schema,
            think: None,
            logprobs: true,
            top_logprobs: JUDGE_ALTERNATIVES,
            options: OllamaJudgeOptions {
                temperature: 0.0,
                num_ctx: None,
                num_predict: VERDICT_TOKENS,
            },
        })
        .expect("a request serialises");
        assert_eq!(ollama.pointer("/logprobs"), Some(&json!(true)));
        assert_eq!(
            ollama.pointer("/top_logprobs"),
            Some(&json!(JUDGE_ALTERNATIVES))
        );

        let openai = serde_json::to_value(OpenAiJudgeRequest {
            model: "qwen3:8b",
            messages: vec![],
            stream: false,
            temperature: 0.0,
            max_tokens: VERDICT_TOKENS,
            response_format: json!({}),
            logprobs: true,
            top_logprobs: JUDGE_ALTERNATIVES,
        })
        .expect("a request serialises");
        assert_eq!(openai.pointer("/logprobs"), Some(&json!(true)));
        assert_eq!(
            openai.pointer("/top_logprobs"),
            Some(&json!(JUDGE_ALTERNATIVES))
        );
    }

    /// One token, with its alternatives, read as a share of the mass.
    fn token(text: &str, logprob: f64, alternatives: &[(&str, f64)]) -> TokenLogprob {
        TokenLogprob {
            token: text.to_string(),
            logprob,
            top_logprobs: alternatives
                .iter()
                .map(|(t, lp)| TokenLogprob {
                    token: (*t).to_string(),
                    logprob: *lp,
                    top_logprobs: Vec::new(),
                })
                .collect(),
        }
    }

    /// The tokens of a verdict, split the way a server splits them, with the field each
    /// value belongs to confident or not as asked.
    fn verdict_tokens(difficulty_confident: bool) -> (String, Vec<TokenLogprob>) {
        // ln(0.95) and ln(0.5): a value the model held firmly, and one it nearly tossed a
        // coin over against a single named alternative.
        let firm = -0.051_293;
        let split = -std::f64::consts::LN_2;
        let pieces: Vec<TokenLogprob> = vec![
            token("{\"", 0.0, &[]),
            token("difficulty", 0.0, &[]),
            token("\":\"", 0.0, &[]),
            if difficulty_confident {
                token("simple", firm, &[("hard", -2.995_732)])
            } else {
                token("simple", split, &[("hard", split)])
            },
            token("\",\"", 0.0, &[]),
            token("needs_fresh_facts", 0.0, &[]),
            token("\":", 0.0, &[]),
            token("false", firm, &[("true", -2.995_732)]),
            token(",\"", 0.0, &[]),
            token("is_code", 0.0, &[]),
            token("\":", 0.0, &[]),
            token("false", firm, &[("true", -2.995_732)]),
            token("}", 0.0, &[]),
        ];
        let text: String = pieces.iter().map(|t| t.token.as_str()).collect();
        (text, pieces)
    }

    /// The reading this whole mechanism rests on: the token that decided a field is the
    /// one covering the byte its value starts at, and its share of the mass is that
    /// field's number.
    #[test]
    fn each_field_takes_the_certainty_of_the_token_that_decided_it() {
        let (text, tokens) = verdict_tokens(false);
        let answer: Value = serde_json::from_str(&text).expect("the pieces make a verdict");
        let confidence = confidence_from(&text, &tokens, &answer);

        let difficulty = confidence
            .of("difficulty")
            .expect("a number for difficulty");
        assert!(
            (difficulty - 0.5).abs() < 0.01,
            "two equally likely values is a half, not a verdict: got {difficulty}"
        );
        let fresh = confidence
            .of("needs_fresh_facts")
            .expect("a number for needs_fresh_facts");
        assert!(
            fresh > 0.9,
            "a value held against a much less likely alternative is near certain: got {fresh}"
        );
        // Nothing is attributed to a field the model did not answer.
        assert_eq!(confidence.of("nonsense"), None);
    }

    /// The fail-safe, four ways. Every one of these is a real server or a real model, and
    /// every one of them has to come back with nothing rather than with a guess -- because
    /// `Sureness::read` reads a missing field as one to act on, and a *wrong* number here
    /// would abstain on a judgment that was fine.
    #[test]
    fn nothing_is_claimed_about_certainty_where_nothing_can_be_known() {
        let (text, tokens) = verdict_tokens(true);
        let answer: Value = serde_json::from_str(&text).expect("the pieces make a verdict");

        // A server that ignored the request's `logprobs` -- an older Ollama, or anything
        // OpenAI-compatible that does not implement them.
        assert_eq!(confidence_from(&text, &[], &answer), Confidence::default());

        // A token stream that does not reconstruct the answer, which is what a tokeniser
        // this cannot follow looks like from here. A wrong offset would attach one field's
        // certainty to another field's value, so nothing is reported at all.
        let elsewhere = vec![token("nothing", -0.1, &[("like it", -2.0)])];
        assert_eq!(
            confidence_from(&text, &elsewhere, &answer),
            Confidence::default()
        );

        // An answer that is not an object cannot have fields to be sure of.
        assert_eq!(
            confidence_from(&text, &tokens, &json!("hard")),
            Confidence::default()
        );

        // A field present in the object but absent from the text: no offset, no number,
        // and in particular not a zero, which would read as "very unsure".
        let extra = json!({"difficulty": "simple", "unspoken": true});
        assert_eq!(confidence_from(&text, &tokens, &extra).of("unspoken"), None);
    }

    /// A position the server named no alternatives for is reported as the chosen token's
    /// own probability, rather than as a certainty it did not claim.
    #[test]
    fn a_position_with_no_alternatives_reports_what_the_server_did_say() {
        let alone = token("simple", -std::f64::consts::LN_2, &[]);
        assert!((share_of_mass(&alone) - 0.5).abs() < 0.01);
        let certain = token("simple", 0.0, &[]);
        assert!((share_of_mass(&certain) - 1.0).abs() < 0.001);
    }

    /// The chosen token appearing among its own alternatives is the ordinary case on both
    /// servers, and must not be counted twice -- which would halve every number.
    #[test]
    fn the_chosen_token_is_not_counted_twice_when_the_server_lists_it() {
        let listed = token(
            "simple",
            -0.051_293,
            &[("simple", -0.051_293), ("hard", -2.995_732)],
        );
        let share = share_of_mass(&listed);
        assert!(
            share > 0.9,
            "the server listing its own choice must not dilute it: got {share}"
        );
    }

    /// The two readings a field test has to be able to tell apart, said in words.
    ///
    /// A server reporting nothing must not read as a confident judge, because the two route
    /// identically and only this line distinguishes them.
    #[test]
    fn a_silent_server_and_a_sure_judge_do_not_read_the_same() {
        let silent = Confidence::default().describe();
        assert!(
            silent.contains("no confidence reported"),
            "a server that said nothing has to say so: {silent}"
        );

        let sure = Confidence::from_pairs(&[("difficulty", 0.95), ("is_code", 0.99)]).describe();
        assert!(sure.contains("difficulty 95%"), "got {sure}");
        assert!(sure.contains("is_code 99%"), "got {sure}");
        assert!(!sure.contains("no confidence"));
    }

    /// A thinking model is told not to, and a model that cannot think is told nothing.
    ///
    /// The second desktop log of the router: `qwen3:8b` thinks by default, the verdict
    /// budget is 120 tokens, and the whole of it went on the thinking -- so the answer came
    /// back empty. The other half matters just as much: Ollama refuses `think` outright for
    /// a model without the capability, so sending it blind would turn every judgment on
    /// those models into an error.
    #[test]
    fn a_judgment_asks_a_thinking_model_not_to_think_and_says_nothing_to_one_that_cannot() {
        let schema = json!({"type": "object"});
        let payload = |capability: Option<bool>| {
            serde_json::to_value(OllamaJudgeRequest {
                model: "qwen3:8b",
                messages: vec![],
                stream: false,
                format: &schema,
                think: capability.unwrap_or(false).then_some(false),
                logprobs: true,
                top_logprobs: JUDGE_ALTERNATIVES,
                options: OllamaJudgeOptions {
                    temperature: 0.0,
                    num_ctx: None,
                    num_predict: VERDICT_TOKENS,
                },
            })
            .expect("a request serialises")
        };
        assert_eq!(
            payload(Some(true)).pointer("/think"),
            Some(&json!(false)),
            "a model that thinks by default has to be told not to"
        );
        for unasked in [Some(false), None] {
            assert!(
                payload(unasked).pointer("/think").is_none(),
                "the field is never sent on a model the server has not said can think"
            );
        }
    }

    /// An empty answer says so, rather than reading as a parser that lost the text.
    #[test]
    fn a_judgment_with_nothing_in_it_says_so() {
        for nothing in ["", "   ", "\n\n"] {
            let why = parse_judgment(nothing).expect_err("nothing is not a verdict");
            assert!(
                why.contains("answered with nothing"),
                "the operator is told the model sent none, not that a parser failed: {why}"
            );
        }
    }

    /// The object is still cut out of an answer that has furniture around it.
    #[test]
    fn a_judgment_in_a_fence_is_still_read() {
        let parsed = parse_judgment("Here you go:\n```json\n{\"difficulty\": \"hard\"}\n```")
            .expect("the object is found in it");
        assert_eq!(parsed.pointer("/difficulty"), Some(&json!("hard")));
    }

    /// A pace is a claim about who is waiting, so the bounds have to be ordered that way.
    #[test]
    fn a_judgment_waiting_on_a_model_load_is_allowed_longer_than_one_that_is_not() {
        assert!(Pace::Warm.timeout() < Pace::Loading.timeout());
        assert!(Pace::Loading.timeout() < Pace::Unhurried.timeout());
    }
}

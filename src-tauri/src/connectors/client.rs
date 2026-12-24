//! A Model Context Protocol client, over a server's standard input and output.
//!
//! MCP's stdio transport is JSON-RPC 2.0, one message per line, which is small enough that
//! a dependency would buy nothing: `Cargo.toml` pins its supply chain deliberately, and the
//! three methods this needs -- `initialize`, `tools/list`, `tools/call` -- are a few dozen
//! lines each. The same reasoning `tools::skills` gives for not pulling in a YAML parser.
//!
//! The session is deliberately **one child per call**, not a long-lived process:
//!
//!   * A server that stays running is a program on this machine with the operator's
//!     attention elsewhere. Starting it for the call and reaping it afterwards means the
//!     only time a connector is alive is a time the operator asked for something.
//!   * The sandbox is per-process (see `code_sandbox`), so a child that is started fresh is
//!     a box that is built fresh, with the mounts and the network that this connector's
//!     record says it may have, and nothing carried over from an earlier call.
//!   * It costs a process start per call. That is a real cost and it is the right trade
//!     here: an MCP server is a script or a small binary, and the alternative is a daemon
//!     that outlives the question it was asked.
//!
//! What this module does **not** do is decide whether a call may happen. It speaks the
//! protocol; `connectors` decides what box the child runs in, and `tools::connectors` puts
//! the call in front of the operator first.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::Child;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// The protocol version this client speaks. Servers that implement a different one answer
/// `initialize` with their own, and the handshake records it rather than failing: the three
/// methods used here have been stable across revisions, and refusing to talk to a server
/// over a version string would reject working servers for no gain.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// The revision that dropped the `initialize` handshake: every request carries its own
/// version and capabilities in `_meta`, and `server/discover` is how a client asks who it is
/// talking to. Spoken only to a server that answered `server/discover` with this version in
/// `supportedVersions` -- see [`Session::discover`].
pub const MODERN_VERSION: &str = "2026-07-28";

/// How long a server gets to answer `server/discover`.
///
/// Short on purpose. The specification tells a client probing a stdio server to fall back to
/// `initialize` on "any error that is not a recognized modern error", and a server of the
/// older era is allowed to stay silent -- one of the reference servers does -- so the probe
/// cannot wait out `REQUEST_TIMEOUT` for a question an old server will never answer.
pub const DISCOVER_TIMEOUT: Duration = Duration::from_secs(3);

/// How much of a server's standard error is kept, the end of it.
///
/// Standard error is where a server says why it will not start -- a missing module, a bad
/// key, the wrong interpreter -- and the 2026-07-28 revision names it as the place logging
/// goes now that the logging feature is deprecated. The end is what is kept, because that is
/// the line a crash leaves last.
pub const MAX_STDERR_BYTES: usize = 4096;

/// How much longer a server is waited for after it sent something that looked like a reply
/// and could not be read.
const UNREADABLE_GRACE: Duration = Duration::from_secs(2);

/// How long one request may take before the child is killed.
///
/// Generous, because an MCP server's job is often a network round trip, and short enough
/// that a server which hangs does not hold a conversation open until the operator gives up.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// The most bytes one reply may carry back.
///
/// A tool result goes into the context window, so an unbounded one would not merely be
/// large, it would silently evict the conversation that asked for it. Cut here rather than
/// at the window, so what the model sees says it was cut.
pub const MAX_RESULT_BYTES: usize = 24 * 1024;

/// The most bytes one line of a server's output may carry.
///
/// A deliberately separate limit from `MAX_RESULT_BYTES`, and a lower-level one. That cap
/// is about the context window and is applied to a parsed result; this one is about this
/// process's memory and is applied while the bytes are still arriving. Without it a
/// connector that never writes a newline grows the read buffer until the allocator gives
/// up, and it does so long before the request deadline can kill it -- a `tools/list` reply
/// is not truncated anywhere else, so the read is the only place the ceiling can live.
///
/// Generous against a real reply: a hundred tools with full JSON Schemas is a few hundred
/// kilobytes, so a megabyte refuses only a server that is broken or hostile.
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

/// What a server says one of its tools is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteTool {
    pub name: String,
    pub description: String,
    /// The tool's JSON Schema, as the server gave it. Passed through to the model unchanged
    /// -- it is already the shape `ToolSchema::input_schema` wants.
    pub input_schema: Value,
}

/// What a server said about itself during the handshake.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub protocol_version: String,
}

/// What one round of a tool call came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Done(String),
    Asks(Ask),
}

/// What a server stopped to ask: one question, one field, in the words it used.
///
/// Only the simple form is carried: a single field that is text, a choice, yes/no or a
/// number. A form with several fields is refused rather than flattened, because a card that
/// quietly asked for half of it would send the server an answer nobody gave.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Ask {
    /// The key the server filed the question under; the answer goes back under it.
    pub key: String,
    pub message: String,
    /// The form's one field.
    pub field: String,
    pub kind: AskKind,
    /// The choices, for a choice or yes/no; empty for free text and numbers.
    pub options: Vec<String>,
    /// Opaque; echoed back exactly and never read.
    pub request_state: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskKind {
    Text,
    Choice,
    Boolean,
    Number,
    Integer,
}

/// The operator's answer to a round, ready to send with the retry.
#[derive(Debug, Clone, PartialEq)]
pub struct Resume {
    pub responses: Value,
    pub request_state: Option<Value>,
}

impl Ask {
    fn from_result(result: &Value) -> Result<Ask, String> {
        let request_state = result.get("requestState").cloned();
        let requests = result
            .get("inputRequests")
            .and_then(Value::as_object)
            .ok_or(
                "the connector stopped to ask for something, but not in a form AETHER1 can read",
            )?;
        if requests.len() != 1 {
            return Err(format!(
                "the connector asked {} questions at once; AETHER1 puts one at a time and cannot \
                 answer this, so the tool did not run to the end",
                requests.len()
            ));
        }
        let (key, request) = requests.iter().next().expect("one request");
        if request.get("method").and_then(Value::as_str) != Some("elicitation/create") {
            return Err(format!(
                "the connector asked for something that is not a question to the operator ({}); \
                 AETHER1 cannot answer it, so the tool did not run to the end",
                request
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
            ));
        }
        let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
        let message = params
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("The connector has a question.")
            .to_string();
        let properties = params
            .pointer("/requestedSchema/properties")
            .and_then(Value::as_object)
            .ok_or("the connector's question has no form AETHER1 can read")?;
        if properties.len() != 1 {
            return Err(format!(
                "the connector asked for a form of {} fields; AETHER1 can put a single field to \
                 the operator, so the tool did not run to the end",
                properties.len()
            ));
        }
        let (field, schema) = properties.iter().next().expect("one field");
        let strings = |v: Option<&Value>| -> Vec<String> {
            v.and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let enumerated = strings(schema.get("enum"));
        let titled: Vec<String> = schema
            .get("oneOf")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.get("const").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let (kind, options) = if !enumerated.is_empty() {
            (AskKind::Choice, enumerated)
        } else if !titled.is_empty() {
            (AskKind::Choice, titled)
        } else {
            match schema.get("type").and_then(Value::as_str) {
                Some("string") => (AskKind::Text, Vec::new()),
                Some("boolean") => (AskKind::Boolean, vec!["Yes".to_string(), "No".to_string()]),
                Some("number") => (AskKind::Number, Vec::new()),
                Some("integer") => (AskKind::Integer, Vec::new()),
                other => {
                    return Err(format!(
                        "the connector asked for a field of a kind AETHER1 cannot put to the \
                         operator ({}), so the tool did not run to the end",
                        other.unwrap_or("none")
                    ))
                }
            }
        };
        Ok(Ask {
            key: key.clone(),
            message,
            field: field.clone(),
            kind,
            options,
            request_state,
        })
    }

    /// Turns the operator's words into what goes back to the server.
    pub fn resume_with(&self, answer: &str) -> Result<Resume, String> {
        let content = match self.kind {
            AskKind::Text | AskKind::Choice => json!(answer),
            AskKind::Boolean => json!(answer.eq_ignore_ascii_case("yes")),
            AskKind::Number => json!(answer
                .trim()
                .parse::<f64>()
                .map_err(|_| "the answer has to be a number".to_string())?),
            AskKind::Integer => json!(answer
                .trim()
                .parse::<i64>()
                .map_err(|_| "the answer has to be a whole number".to_string())?),
        };
        Ok(Resume {
            responses: json!({
                self.key.clone(): {
                    "action": "accept",
                    "content": { self.field.clone(): content }
                }
            }),
            request_state: self.request_state.clone(),
        })
    }
}

/// A conversation with one server, over a child process that is already running.
///
/// Built from a `Child` rather than from a command, because what the child is -- confined
/// by bubblewrap, with which mounts, with or without a way out -- is `connectors`' decision
/// and not this module's. Handing the protocol a process it did not start is what keeps the
/// two separable, and is what lets a test drive the protocol against a stub server.
pub struct Session {
    child: Child,
    /// Lines the reader thread has pulled off the child's output.
    ///
    /// A thread rather than a non-blocking read, because a deadline on a pipe needs one or
    /// the other and this is the portable half: `read_line` blocks until the child writes
    /// or closes, so a server that answers nothing would hold the caller forever. The
    /// thread ends when the pipe closes, which `Drop` guarantees by killing the child.
    lines: Receiver<Result<String, String>>,
    next_id: u64,
    /// Whether this server is spoken to in the per-request-`_meta` shape. Set by whoever
    /// opened it, from what the last probe learned; never guessed from a single reply.
    modern: bool,
    /// Whether this session tells the server it can put a question to the operator. Off
    /// unless the caller can actually carry one: a server may not ask for a capability the
    /// client did not declare, so declaring it without being able to serve it would invite
    /// the question and then drop it.
    can_ask: bool,
    /// The tail of the child's standard error, filled by a thread of its own.
    stderr: Arc<Mutex<Vec<u8>>>,
}

impl Session {
    /// Wraps a spawned child. The child must have been given piped stdin and stdout.
    pub fn new(mut child: Child) -> Result<Session, String> {
        let stdout = child
            .stdout
            .take()
            .ok_or("the connector was started without a readable output")?;
        let stderr: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
        if let Some(mut err) = child.stderr.take() {
            let tail = Arc::clone(&stderr);
            // Drained rather than ignored: a child whose standard error pipe fills up blocks
            // on its next write, which would look like a server that stopped answering.
            std::thread::spawn(move || {
                let mut chunk = [0u8; 1024];
                while let Ok(n) = err.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut kept) = tail.lock() {
                        kept.extend_from_slice(&chunk[..n]);
                        let over = kept.len().saturating_sub(MAX_STDERR_BYTES);
                        if over > 0 {
                            kept.drain(..over);
                        }
                    }
                }
            });
        }
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                // Bounded on purpose, rather than `read_line`, which grows its buffer for
                // as long as the child keeps writing. `take` caps one line's read at the
                // ceiling plus the newline, so an oversized line is reported and the thread
                // ends instead of this process running out of memory.
                let mut buf = Vec::new();
                let mut limited = reader.by_ref().take(MAX_LINE_BYTES as u64 + 1);
                let message = match limited.read_until(b'\n', &mut buf) {
                    // The pipe closed: the child is gone, and so is this thread.
                    Ok(0) => break,
                    // The ceiling was reached with no newline in sight, so this is not a
                    // line that was merely long, it is a line that does not end.
                    Ok(_) if buf.len() > MAX_LINE_BYTES && !buf.ends_with(b"\n") => Err(
                        format!("the connector sent more than {MAX_LINE_BYTES} bytes without ending the line"),
                    ),
                    // Lossy rather than strict: a byte that is not UTF-8 makes the line fail
                    // to parse as JSON, which is already handled as noise from the program.
                    Ok(_) => Ok(String::from_utf8_lossy(&buf).into_owned()),
                    Err(e) => Err(format!("the connector's output could not be read: {e}")),
                };
                let failed = message.is_err();
                // A send that fails means the Session was dropped, so there is nobody left
                // to answer and nothing to clean up here.
                if tx.send(message).is_err() || failed {
                    break;
                }
            }
        });
        Ok(Session {
            child,
            lines,
            next_id: 1,
            modern: false,
            can_ask: false,
            stderr,
        })
    }

    /// Speak the per-request-`_meta` shape from here on.
    pub fn set_modern(&mut self, modern: bool) {
        self.modern = modern;
    }

    /// Declare, from here on, that questions can be put to the operator. Only meaningful in
    /// the modern shape.
    pub fn set_can_ask(&mut self, can_ask: bool) {
        self.can_ask = can_ask;
    }

    /// What the server wrote to standard error, trimmed, or nothing.
    ///
    /// Given a moment first: when a child has just exited, the thread draining its error
    /// pipe may not have delivered the last line yet, and that last line is the reason.
    pub fn stderr_tail(&self) -> String {
        std::thread::sleep(Duration::from_millis(100));
        let kept = self.stderr.lock().map(|k| k.clone()).unwrap_or_default();
        let text = String::from_utf8_lossy(&kept);
        text.trim().to_string()
    }

    /// The `_meta` a modern request carries: which revision it is, and what this client can
    /// do. Capabilities are empty because this client answers nothing a server might ask --
    /// no sampling, no roots, no elicitation.
    fn modern_meta(can_ask: bool) -> Value {
        let capabilities = if can_ask {
            json!({ "elicitation": { "form": {} } })
        } else {
            json!({})
        };
        json!({
            "io.modelcontextprotocol/protocolVersion": MODERN_VERSION,
            "io.modelcontextprotocol/clientCapabilities": capabilities,
            "io.modelcontextprotocol/clientInfo": {
                "name": "AETHER1",
                "version": env!("CARGO_PKG_VERSION")
            }
        })
    }

    /// Asks a server who it is, the 2026-07-28 way. `Ok` only if it answers with a
    /// `supportedVersions` that names that revision; anything else -- an error, silence, a
    /// version list without it -- is a server this client should speak to the old way.
    ///
    /// The specification names this as the stdio compatibility probe: "probe with
    /// `server/discover` and fall back on any error that is not a recognized modern error."
    /// A recognized modern error would be `UnsupportedProtocolVersionError`, and it is
    /// answered here as a refusal too, because the only revision this client offers is the
    /// one the error says the server does not have.
    pub fn discover(&mut self) -> Result<ServerInfo, String> {
        let deadline = Instant::now() + DISCOVER_TIMEOUT;
        let result = self.exchange(
            "server/discover",
            json!({ "_meta": Self::modern_meta(false) }),
            deadline,
        )?;
        let versions: Vec<&str> = result
            .get("supportedVersions")
            .and_then(Value::as_array)
            .map(|v| v.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if !versions.contains(&MODERN_VERSION) {
            return Err(format!(
                "the connector answered server/discover but does not list {MODERN_VERSION} \
                 (it lists: {})",
                if versions.is_empty() {
                    "nothing".to_string()
                } else {
                    versions.join(", ")
                }
            ));
        }
        let info = result
            .get("_meta")
            .and_then(|m| m.get("io.modelcontextprotocol/serverInfo"));
        Ok(ServerInfo {
            name: info
                .and_then(|i| i.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            version: info
                .and_then(|i| i.get("version"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            protocol_version: MODERN_VERSION.to_string(),
        })
    }

    /// The handshake. Returns what the server says it is.
    pub fn initialize(&mut self) -> Result<ServerInfo, String> {
        let result = self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "AETHER1", "version": env!("CARGO_PKG_VERSION") }
            }),
        )?;
        // A notification, so no id and no reply to wait for. A server that is waiting for
        // it will not answer `tools/list` until it arrives.
        self.notify("notifications/initialized", json!({}))?;
        let info = result.get("serverInfo");
        Ok(ServerInfo {
            name: info
                .and_then(|i| i.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            version: info
                .and_then(|i| i.get("version"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            protocol_version: result
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL_VERSION)
                .to_string(),
        })
    }

    /// Everything the server offers.
    pub fn list_tools(&mut self) -> Result<Vec<RemoteTool>, String> {
        let result = self.request("tools/list", json!({}))?;
        let listed = result
            .get("tools")
            .and_then(Value::as_array)
            .ok_or("the connector's tool list was not a list")?;
        let mut tools = Vec::new();
        for tool in listed {
            let Some(name) = tool.get("name").and_then(Value::as_str) else {
                // A tool with no name cannot be called, so it is not a tool. Skipped rather
                // than failing the whole list: one malformed entry should not hide the rest.
                continue;
            };
            tools.push(RemoteTool {
                name: name.to_string(),
                description: tool
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                input_schema: tool
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
            });
        }
        Ok(tools)
    }

    /// Calls one tool and renders its result as text for the model. A server that stops to
    /// ask something is reported as a failure saying so: this entry point has nobody to ask.
    #[cfg(test)]
    pub fn call_tool(&mut self, name: &str, arguments: &Value) -> Result<String, String> {
        match self.call_tool_step(name, arguments, None)? {
            Step::Done(text) => Ok(text),
            Step::Asks(ask) => Err(format!(
                "the connector stopped to ask for something and AETHER1 cannot answer it here, \
                 so the tool did not run to the end. It asked: {}",
                ask.message
            )),
        }
    }

    /// One round of a tool call: it finishes, or the server stops to ask something.
    ///
    /// `resume` carries the operator's answer to an earlier round, with the opaque state the
    /// server gave with its question, echoed exactly as received.
    pub fn call_tool_step(
        &mut self,
        name: &str,
        arguments: &Value,
        resume: Option<&Resume>,
    ) -> Result<Step, String> {
        let mut params = json!({ "name": name, "arguments": arguments });
        if let Some(resume) = resume {
            params["inputResponses"] = resume.responses.clone();
            if let Some(state) = &resume.request_state {
                params["requestState"] = state.clone();
            }
        }
        let result = self.request("tools/call", params)?;
        Self::step_of(&result)
    }

    /// The same call, handing back the server's whole result object rather than the reading
    /// of it.
    ///
    /// Only the bench in the settings pane uses this: the operator trying a tool wants to
    /// see what the server actually sent, including the `isError` flag and any
    /// `structuredContent` that the model's view folds away. The reading itself stays in
    /// `step_of`, which both paths call, so the bench cannot drift from what the model gets.
    pub fn call_tool_result(&mut self, name: &str, arguments: &Value) -> Result<Value, String> {
        self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
    }

    /// Reads one `tools/call` result the way the model will be given it.
    pub fn step_of(result: &Value) -> Result<Step, String> {
        // A server reports a tool's own failure in the result rather than as a JSON-RPC
        // error, and the difference matters: a protocol error is the connector being
        // broken, while this is the tool answering "that did not work", which the model
        // should see and react to.
        let failed = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // 2026-07-28's way for a server to ask the client something: the call is not finished,
        // it is waiting for an answer and a retry.
        if result.get("resultType").and_then(Value::as_str) == Some("input_required") {
            return Ok(Step::Asks(Ask::from_result(result)?));
        }
        let mut text = render_content(result.get("content"));
        // `structuredContent` is the result as data. A server may send it alone, or beside
        // text blocks that say the same thing in prose; the prose is kept when there is any,
        // and the data stands in when there is none, because a tool that answered must not
        // read as one that did not.
        if text.trim().is_empty() {
            if let Some(structured) = result.get("structuredContent") {
                text = serde_json::to_string_pretty(structured).unwrap_or_default();
            }
        }
        let text = if text.trim().is_empty() {
            "(the connector returned nothing)".to_string()
        } else {
            crate::tools::truncate(&text, MAX_RESULT_BYTES)
        };
        if failed {
            Err(text)
        } else {
            Ok(Step::Done(text))
        }
    }

    /// Sends a request and waits for the reply with the matching id.
    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        let params = self.with_meta(params);
        self.exchange(method, params, deadline)
    }

    /// The request's parameters, with this revision's `_meta` merged in when the server
    /// is spoken to the modern way.
    fn with_meta(&self, mut params: Value) -> Value {
        if self.modern {
            if let Some(object) = params.as_object_mut() {
                object.insert("_meta".to_string(), Self::modern_meta(self.can_ask));
            }
        }
        params
    }

    /// One request and its reply, against a deadline.
    fn exchange(
        &mut self,
        method: &str,
        params: Value,
        mut deadline: Instant,
    ) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }))?;

        // A reply that looked like JSON and was not readable. Remembered so that the failure
        // at the end says so: a server that answered with something this client could not
        // parse is not a server that "stopped answering", and an operator told the second
        // goes looking for a hang that is not there.
        let mut unreadable: Option<String> = None;
        loop {
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                return Err(self.explain(
                    format!("the connector did not answer {method} in time"),
                    &unreadable,
                ));
            }
            let line = match self.read_line(deadline) {
                Ok(line) => line,
                Err(why) => return Err(self.explain(why, &unreadable)),
            };
            let message = match serde_json::from_str::<Value>(&line) {
                Ok(message) => message,
                Err(parse) => {
                    // Servers print to stdout when they should not. A line that is not JSON
                    // is noise from the program, not a protocol message, so it is skipped
                    // rather than treated as a broken server. One that opens like a JSON
                    // object is different: it was meant as a message.
                    if line.trim_start().starts_with('{') {
                        unreadable = Some(format!(
                            "the connector sent a {}-byte reply that AETHER1 could not read ({parse})",
                            line.len()
                        ));
                        // The answer has already come, in a form that cannot be read; a
                        // second, readable one is not on its way. A short grace for a server
                        // that prints a stray brace before its real reply, and then the
                        // call fails now instead of after the full minute.
                        deadline = deadline.min(Instant::now() + UNREADABLE_GRACE);
                    }
                    continue;
                }
            };
            // Notifications and replies to other requests arrive on the same pipe; only the
            // one carrying this id is the answer.
            if message.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(error) = message.get("error") {
                let text = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("the connector reported an error with no message");
                return Err(text.to_string());
            }
            return Ok(message.get("result").cloned().unwrap_or_else(|| json!({})));
        }
    }

    /// A transport failure, with the two things that explain it when this client knows them:
    /// a reply it could not read, and what the server wrote to standard error.
    fn explain(&self, why: String, unreadable: &Option<String>) -> String {
        let mut out = match unreadable {
            Some(unread) => format!("{unread}, and nothing readable followed it"),
            None => why,
        };
        let err = self.stderr_tail();
        if !err.is_empty() {
            out.push_str(&format!(". The connector said on its error output: {err}"));
        }
        out
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    fn send(&mut self, message: Value) -> Result<(), String> {
        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or("the connector was started without a writable input")?;
        let line = format!("{message}\n");
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|e| format!("the connector stopped listening: {e}"))
    }

    /// One line from the child, giving up at `deadline`.
    ///
    /// The child is killed when the deadline passes rather than left running: a connector
    /// that has stopped answering is a process nobody is waiting for any more, and the
    /// whole point of starting one per call is that none outlives its question.
    fn read_line(&mut self, deadline: Instant) -> Result<String, String> {
        let wait = deadline.saturating_duration_since(Instant::now());
        match self.lines.recv_timeout(wait) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => {
                let _ = self.child.kill();
                Err("the connector stopped answering".to_string())
            }
            // The sender is gone, so the reader thread saw the pipe close.
            Err(RecvTimeoutError::Disconnected) => {
                Err("the connector closed without answering".to_string())
            }
        }
    }
}

impl Drop for Session {
    /// A connector is alive only for the call it was started for. Whatever happened -- an
    /// answer, a timeout, an error on the way -- the child goes when the session does.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Flattens MCP's content blocks into the text a model can read.
///
/// Only text blocks carry something a language model can use directly. An image or an
/// embedded resource is named rather than dropped, because "the connector returned an
/// image" is a fact the model should have, and silently returning nothing for it would look
/// like a tool that does not work.
fn render_content(content: Option<&Value>) -> String {
    let Some(blocks) = content.and_then(Value::as_array) else {
        return String::new();
    };
    let mut out = String::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(text);
                }
            }
            Some(other) => {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&format!("({other} content, which cannot be read as text)"));
            }
            None => {}
        }
    }
    out
}

#[cfg(test)]
impl Session {
    /// `request` with the deadline supplied, so a test can prove the timeout without
    /// waiting `REQUEST_TIMEOUT` for it.
    fn request_until(
        &mut self,
        method: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        loop {
            let line = self.read_line(deadline)?;
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            return Ok(message.get("result").cloned().unwrap_or_else(|| json!({})));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    /// A stub MCP server in shell: reads a line, answers it, and knows three methods.
    ///
    /// Written as a program rather than as a fake `Session` on purpose -- the thing worth
    /// testing is that real framing over a real pipe works, which a mock of the pipe would
    /// not show.
    fn stub(script: &str) -> Session {
        let child = Command::new("sh")
            .arg("-c")
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the stub server starts");
        Session::new(child).expect("the stub has pipes")
    }

    /// Answers every request with `result`, echoing the id back.
    const ECHO: &str = r#"
        while IFS= read -r line; do
          id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
          [ -z "$id" ] && continue
          printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$RESULT"
        done
    "#;

    fn with_result(result: &str) -> Session {
        stub(&format!("RESULT='{result}'\n{ECHO}"))
    }

    /// A server that writes without ever ending the line must not be able to grow this
    /// process's memory until it dies. The deadline cannot save it: the bytes arrive fast
    /// and the allocator gives up long before sixty seconds, and a `tools/list` reply is
    /// truncated nowhere else, so the ceiling has to sit in the read itself.
    #[test]
    fn a_line_that_never_ends_is_refused_rather_than_buffered() {
        let mut session = stub(&format!(
            "head -c {} /dev/zero | tr '\\0' 'a'; sleep 5",
            MAX_LINE_BYTES + 4096
        ));
        let failure = session
            .list_tools()
            .expect_err("a line past the ceiling is a broken connector");
        assert!(
            failure.contains("without ending the line"),
            "the operator should be told what the connector did: {failure}"
        );
    }

    #[test]
    fn the_handshake_reports_what_the_server_calls_itself() {
        let mut session = with_result(
            r#"{"protocolVersion":"2025-06-18","serverInfo":{"name":"weather","version":"1.2.0"}}"#,
        );
        let info = session.initialize().expect("the handshake completes");
        assert_eq!(info.name, "weather");
        assert_eq!(info.version, "1.2.0");
    }

    #[test]
    fn a_listed_tool_keeps_the_schema_the_server_gave() {
        let mut session = with_result(
            r#"{"tools":[{"name":"forecast","description":"tomorrow","inputSchema":{"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}}]}"#,
        );
        let tools = session.list_tools().expect("the list parses");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "forecast");
        assert_eq!(tools[0].input_schema["required"][0], "city");
    }

    #[test]
    fn a_tool_with_no_name_is_skipped_rather_than_failing_the_list() {
        let mut session = with_result(r#"{"tools":[{"description":"nameless"},{"name":"real"}]}"#);
        let tools = session.list_tools().expect("the list parses");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "real");
    }

    #[test]
    fn text_blocks_come_back_as_text() {
        let mut session = with_result(r#"{"content":[{"type":"text","text":"17 degrees"}]}"#);
        let out = session
            .call_tool("forecast", &json!({ "city": "Cape Town" }))
            .expect("the call succeeds");
        assert_eq!(out, "17 degrees");
    }

    #[test]
    fn a_tools_own_failure_comes_back_as_an_error_the_model_can_react_to() {
        let mut session =
            with_result(r#"{"isError":true,"content":[{"type":"text","text":"no such city"}]}"#);
        let err = session
            .call_tool("forecast", &json!({}))
            .expect_err("an isError result is a failure");
        assert_eq!(err, "no such city");
    }

    #[test]
    fn a_non_text_block_is_named_rather_than_dropped() {
        let mut session = with_result(r#"{"content":[{"type":"image","data":"..."}]}"#);
        let out = session.call_tool("shot", &json!({})).expect("it succeeds");
        assert!(out.contains("image content"), "{out}");
    }

    #[test]
    fn a_protocol_error_is_reported_with_the_servers_own_message() {
        let child = Command::new("sh")
            .arg("-c")
            .arg(
                r#"while IFS= read -r line; do
                     id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
                     [ -z "$id" ] && continue
                     printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"unknown method"}}\n' "$id"
                   done"#,
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the stub starts");
        let mut session = Session::new(child).expect("it has pipes");
        let err = session.list_tools().expect_err("the server refused");
        assert_eq!(err, "unknown method");
    }

    #[test]
    fn noise_on_stdout_is_skipped_rather_than_breaking_the_protocol() {
        // Servers that log to stdout are common enough to be worth surviving.
        let child = Command::new("sh")
            .arg("-c")
            .arg(
                r#"while IFS= read -r line; do
                     id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
                     [ -z "$id" ] && continue
                     printf 'starting up\n'
                     printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"ok"}]}}\n' "$id"
                   done"#,
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the stub starts");
        let mut session = Session::new(child).expect("it has pipes");
        let tools = session.list_tools().expect("the noise was skipped");
        assert_eq!(tools[0].name, "ok");
    }

    #[test]
    fn a_server_that_never_answers_is_given_up_on_rather_than_held_open() {
        let child = Command::new("sh")
            .arg("-c")
            .arg("sleep 30")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the stub starts");
        let mut session = Session::new(child).expect("it has pipes");
        let started = Instant::now();
        // The deadline is the constant, so this exercises the mechanism with a short one.
        let err = session
            .request_until(
                "tools/list",
                json!({}),
                Instant::now() + Duration::from_millis(300),
            )
            .expect_err("it gives up");
        assert!(err.contains("stopped answering"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// A tool that answers with data and no prose must not read as a tool that did not
    /// answer. `structuredContent` has been in the protocol since 2025-06-18.
    #[test]
    fn a_structured_only_result_comes_back_as_its_data() {
        let mut session = with_result(r#"{"structuredContent":{"temperature":11,"unit":"C"}}"#);
        let text = session
            .call_tool("weather", &json!({}))
            .expect("a structured result is a result");
        assert!(text.contains("\"temperature\": 11"), "{text}");
        assert!(!text.contains("returned nothing"), "{text}");
    }

    /// When a server sends both, the prose is what the model reads and the data is not
    /// appended a second time.
    #[test]
    fn prose_is_kept_when_the_server_sent_both() {
        let mut session = with_result(
            r#"{"content":[{"type":"text","text":"11 degrees"}],"structuredContent":{"temperature":11}}"#,
        );
        assert_eq!(
            session.call_tool("weather", &json!({})).unwrap(),
            "11 degrees"
        );
    }

    /// A result that is waiting on an answer was read as an empty success. It is a call that
    /// did not finish, and the operator and the model are both told what it asked.
    #[test]
    fn a_server_that_stops_to_ask_is_not_reported_as_returning_nothing() {
        let mut session = with_result(
            r#"{"resultType":"input_required","inputRequests":{"q":{"method":"elicitation/create","params":{"message":"Which account?","requestedSchema":{"type":"object","properties":{"acct":{"type":"string"}}}}}},"requestState":"s1"}"#,
        );
        let why = session
            .call_tool("post", &json!({}))
            .expect_err("a call that is waiting is not a success");
        assert!(why.contains("Which account?"), "{why}");
        assert!(why.contains("cannot answer"), "{why}");
        // Through the entry point that can carry a question, it is a question.
        let mut session = with_result(
            r#"{"resultType":"input_required","inputRequests":{"q":{"method":"elicitation/create","params":{"message":"Which account?","requestedSchema":{"type":"object","properties":{"acct":{"type":"string"}}}}}},"requestState":"s1"}"#,
        );
        match session.call_tool_step("post", &json!({}), None).unwrap() {
            Step::Asks(ask) => {
                assert_eq!(ask.key, "q");
                assert_eq!(ask.field, "acct");
                assert_eq!(ask.kind, AskKind::Text);
                assert_eq!(ask.request_state, Some(json!("s1")));
            }
            other => panic!("expected a question, got {other:?}"),
        }
    }

    fn asked(schema: &str) -> Result<Ask, String> {
        Ask::from_result(&serde_json::from_str(&format!(
            r#"{{"resultType":"input_required","inputRequests":{{"k":{{"method":"elicitation/create","params":{{"message":"m","requestedSchema":{{"type":"object","properties":{schema}}}}}}}}}}}"#
        )).unwrap())
    }

    /// What the operator typed goes back typed the way the server's form asked for it, under
    /// the server's own key, with the opaque state echoed untouched.
    #[test]
    fn an_answer_goes_back_in_the_shape_the_form_asked_for() {
        let ask = asked(r#"{"c":{"enum":["red","blue"]}}"#).unwrap();
        assert_eq!(ask.kind, AskKind::Choice);
        assert_eq!(ask.options, vec!["red", "blue"]);
        let resume = ask.resume_with("blue").unwrap();
        assert_eq!(
            resume.responses,
            json!({"k": {"action": "accept", "content": {"c": "blue"}}})
        );

        let yes = asked(r#"{"ok":{"type":"boolean"}}"#).unwrap();
        assert_eq!(yes.options, vec!["Yes", "No"]);
        assert_eq!(
            yes.resume_with("Yes").unwrap().responses["k"]["content"]["ok"],
            json!(true)
        );
        assert_eq!(
            yes.resume_with("No").unwrap().responses["k"]["content"]["ok"],
            json!(false)
        );

        let n = asked(r#"{"n":{"type":"integer"}}"#).unwrap();
        assert_eq!(
            n.resume_with("7").unwrap().responses["k"]["content"]["n"],
            json!(7)
        );
        assert!(n.resume_with("seven").is_err());
    }

    /// A form this client cannot put whole is refused, never put in part: a card that asked
    /// for one field of three would send the server an answer nobody gave.
    #[test]
    fn a_question_that_cannot_be_put_whole_is_refused() {
        let many = asked(r#"{"a":{"type":"string"},"b":{"type":"string"}}"#).unwrap_err();
        assert!(many.contains("2 fields"), "{many}");
        let odd = asked(r#"{"a":{"type":"array"}}"#).unwrap_err();
        assert!(odd.contains("kind AETHER1 cannot"), "{odd}");
        let not_a_question = Ask::from_result(&json!({
            "inputRequests": {"s": {"method": "sampling/createMessage", "params": {}}}
        }))
        .unwrap_err();
        assert!(
            not_a_question.contains("sampling/createMessage"),
            "{not_a_question}"
        );
    }

    /// Declaring that questions can be answered invites them, so it is declared only when the
    /// caller can carry one.
    #[test]
    fn the_capability_to_be_asked_is_declared_only_when_asked_for() {
        let off = Session::modern_meta(false);
        assert_eq!(off["io.modelcontextprotocol/clientCapabilities"], json!({}));
        let on = Session::modern_meta(true);
        assert_eq!(
            on["io.modelcontextprotocol/clientCapabilities"],
            json!({"elicitation": {"form": {}}})
        );
    }

    /// What a program says on its error output is the reason it would not start, and used to
    /// be thrown away. It rides along with the failure now.
    #[test]
    fn why_a_server_would_not_start_is_the_servers_own_error_output() {
        let mut session = stub("echo \"ModuleNotFoundError: No module named 'mcp'\" >&2; exit 1");
        let why = session.initialize().expect_err("it exited");
        assert!(why.contains("closed without answering"), "{why}");
        assert!(why.contains("No module named 'mcp'"), "{why}");
    }

    /// A reply that arrives and cannot be parsed is not a server that stopped answering.
    /// Nested past serde_json's recursion limit, the reply is real and unreadable, and the
    /// operator is told that rather than sent looking for a hang.
    #[test]
    fn an_unreadable_reply_is_reported_as_unreadable_not_as_silence() {
        let script = r#"
            read -r line
            id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
            printf '{"jsonrpc":"2.0","id":%s,"result":' "$id"
            i=0; while [ $i -lt 300 ]; do printf '{"a":'; i=$((i+1)); done
            printf '1'
            i=0; while [ $i -lt 300 ]; do printf '}'; i=$((i+1)); done
            printf '}\n'
        "#;
        let mut session = stub(script);
        let why = session.list_tools().expect_err("it cannot be parsed");
        assert!(why.contains("could not read"), "{why}");
        assert!(!why.starts_with("the connector stopped answering"), "{why}");
    }

    const MODERN: &str = r#"
        while IFS= read -r line; do
          id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
          [ -z "$id" ] && continue
          case "$line" in
            *server/discover*)
              printf '{"jsonrpc":"2.0","id":%s,"result":{"supportedVersions":["2026-07-28"],"resultType":"complete","_meta":{"io.modelcontextprotocol/serverInfo":{"name":"modern-stub","version":"2.0.1"}}}}\n' "$id" ;;
            *io.modelcontextprotocol/protocolVersion*)
              printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"ping"}]}}\n' "$id" ;;
            *)
              printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"missing _meta"}}\n' "$id" ;;
          esac
        done
    "#;

    /// The probe: a server of the new era says so, and who it is.
    #[test]
    fn server_discover_names_the_server_and_the_revision() {
        let mut session = stub(MODERN);
        let info = session.discover().expect("a modern server answers");
        assert_eq!(info.name, "modern-stub");
        assert_eq!(info.version, "2.0.1");
        assert_eq!(info.protocol_version, MODERN_VERSION);
    }

    /// Once a server is known to be modern every request carries its `_meta`; a request
    /// without one is refused by this stub, as the specification says a server may.
    #[test]
    fn a_modern_session_sends_its_version_with_every_request() {
        let mut modern = stub(MODERN);
        modern.set_modern(true);
        assert_eq!(modern.list_tools().unwrap().len(), 1);
        let mut old_way = stub(MODERN);
        assert!(old_way.list_tools().is_err());
    }

    /// An older server's answer to the probe -- an error -- is not a failure of the
    /// connector, it is the signal to fall back to the handshake.
    #[test]
    fn a_server_that_does_not_know_discover_is_refused_by_it_not_hung_on() {
        let mut session = with_result(r#"{"protocolVersion":"2025-06-18"}"#);
        // This stub answers every method with a result that has no `supportedVersions`.
        let why = session.discover().expect_err("not a modern server");
        assert!(why.contains("does not list 2026-07-28"), "{why}");
    }
}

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
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// The protocol version this client speaks. Servers that implement a different one answer
/// `initialize` with their own, and the handshake records it rather than failing: the three
/// methods used here have been stable across revisions, and refusing to talk to a server
/// over a version string would reject working servers for no gain.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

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
}

impl Session {
    /// Wraps a spawned child. The child must have been given piped stdin and stdout.
    pub fn new(mut child: Child) -> Result<Session, String> {
        let stdout = child
            .stdout
            .take()
            .ok_or("the connector was started without a readable output")?;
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

    /// Calls one tool and renders its result as text for the model.
    pub fn call_tool(&mut self, name: &str, arguments: &Value) -> Result<String, String> {
        let result = self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )?;
        // A server reports a tool's own failure in the result rather than as a JSON-RPC
        // error, and the difference matters: a protocol error is the connector being
        // broken, while this is the tool answering "that did not work", which the model
        // should see and react to.
        let failed = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let text = render_content(result.get("content"));
        let text = if text.trim().is_empty() {
            "(the connector returned nothing)".to_string()
        } else {
            crate::tools::truncate(&text, MAX_RESULT_BYTES)
        };
        if failed {
            Err(text)
        } else {
            Ok(text)
        }
    }

    /// Sends a request and waits for the reply with the matching id.
    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }))?;

        let deadline = Instant::now() + REQUEST_TIMEOUT;
        loop {
            if Instant::now() >= deadline {
                return Err(format!("the connector did not answer {method} in time"));
            }
            let line = self.read_line(deadline)?;
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                // Servers print to stdout when they should not. A line that is not JSON is
                // noise from the program, not a protocol message, so it is skipped rather
                // than treated as a broken server.
                continue;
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
            .stderr(Stdio::null())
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
}

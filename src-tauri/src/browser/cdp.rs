// The DevTools Protocol, spoken over a pipe to a browser Aether1 started itself.
//
// Chromium's `--remote-debugging-pipe` reads commands on the child's file descriptor 3 and
// writes replies and events on descriptor 4, each message one JSON object ended by a NUL
// byte. Nothing else on the machine can reach that channel: it is two pipe ends held by
// this process and inherited by the one child it started. `--remote-debugging-port` would
// put the same protocol on a loopback socket that any program could attach to and drive the
// browser with the operator's logins, which is why it is not used anywhere here (see
// docs/BROWSER_COMPANION.md).
//
// One reader thread owns the browser's side of the pipe. A reply goes to whoever sent the
// command with that id; an event is handed to the event handler the connection was built
// with, which may answer it straight away (the network guard does) but must never wait for
// a reply itself, because it runs on the only thread that could deliver one.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// How many recent events are kept for `wait_for_event`. A page fires dozens per load; the
/// waits only ever look for one that arrived in the last few seconds.
const EVENT_MEMORY: usize = 512;

/// One message, as it goes over the pipe: the JSON text followed by a NUL.
pub fn frame(message: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(message).unwrap_or_default();
    bytes.push(0);
    bytes
}

/// Splits whatever has arrived so far into complete messages, leaving a partial one in
/// `buffer` for the next read to finish.
pub fn take_messages(buffer: &mut Vec<u8>) -> Vec<Value> {
    let mut messages = Vec::new();
    while let Some(end) = buffer.iter().position(|byte| *byte == 0) {
        let rest = buffer.split_off(end + 1);
        let whole = std::mem::replace(buffer, rest);
        // A message that does not parse is dropped rather than ending the connection: the
        // browser does not send one, and if it ever did, one lost event is better than a
        // reader thread that stops and leaves every caller waiting for their timeout.
        if let Ok(value) = serde_json::from_slice::<Value>(&whole[..whole.len() - 1]) {
            messages.push(value);
        }
    }
    messages
}

/// Called on the reader thread for every event. It may send (with `Connection::send`) but
/// must not call (`Connection::call`), which waits on this same thread.
pub type EventHandler = Box<dyn Fn(&Arc<Connection>, &Value) + Send + Sync>;

pub struct Connection {
    writer: Mutex<Box<dyn Write + Send>>,
    next_id: AtomicU64,
    waiting: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    events: Mutex<VecDeque<(u64, Value)>>,
    event_seq: AtomicU64,
    arrived: Condvar,
    closed: AtomicBool,
    /// The page sessions the browser has attached, by target id. Written by the event
    /// handler as targets come and go; read by whoever needs to talk to one page.
    pub sessions: Mutex<HashMap<String, String>>,
}

impl Connection {
    /// Starts talking to a browser over `writer` (its descriptor 3) and `reader` (its
    /// descriptor 4). The reader thread runs until the browser closes its end.
    pub fn start(
        writer: Box<dyn Write + Send>,
        reader: Box<dyn Read + Send>,
        on_event: EventHandler,
    ) -> Arc<Connection> {
        let connection = Arc::new(Connection {
            writer: Mutex::new(writer),
            next_id: AtomicU64::new(1),
            waiting: Mutex::new(HashMap::new()),
            events: Mutex::new(VecDeque::new()),
            event_seq: AtomicU64::new(0),
            arrived: Condvar::new(),
            closed: AtomicBool::new(false),
            sessions: Mutex::new(HashMap::new()),
        });
        let reading = Arc::clone(&connection);
        std::thread::Builder::new()
            .name("browser-cdp".into())
            .spawn(move || reading.read_loop(reader, on_event))
            .expect("a thread can be started");
        connection
    }

    fn read_loop(self: Arc<Self>, mut reader: Box<dyn Read + Send>, on_event: EventHandler) {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            let read = match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            buffer.extend_from_slice(&chunk[..read]);
            for message in take_messages(&mut buffer) {
                self.dispatch(message, &on_event);
            }
        }
        self.closed.store(true, Ordering::SeqCst);
        // Everybody still waiting would otherwise wait out their whole timeout for a
        // browser that has gone.
        self.waiting.lock().unwrap().clear();
        self.arrived.notify_all();
    }

    fn dispatch(self: &Arc<Self>, message: Value, on_event: &EventHandler) {
        if let Some(id) = message.get("id").and_then(Value::as_u64) {
            if let Some(reply_to) = self.waiting.lock().unwrap().remove(&id) {
                let _ = reply_to.send(message);
            }
            return;
        }
        if message.get("method").is_some() {
            on_event(self, &message);
            let seq = self.event_seq.fetch_add(1, Ordering::SeqCst) + 1;
            let mut events = self.events.lock().unwrap();
            events.push_back((seq, message));
            while events.len() > EVENT_MEMORY {
                events.pop_front();
            }
            drop(events);
            self.arrived.notify_all();
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Sends a command without waiting for its reply. Returns the id it was sent with.
    pub fn send(&self, method: &str, params: Value, session: Option<&str>) -> Result<u64, String> {
        self.send_registered(method, params, session, None)
    }

    fn send_registered(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
        reply_to: Option<mpsc::Sender<Value>>,
    ) -> Result<u64, String> {
        if self.is_closed() {
            return Err("the browser has closed".to_string());
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        if let Some(reply_to) = reply_to {
            self.waiting.lock().unwrap().insert(id, reply_to);
        }
        let mut writer = self.writer.lock().unwrap();
        writer
            .write_all(&frame(&message))
            .and_then(|()| writer.flush())
            .map_err(|e| {
                self.waiting.lock().unwrap().remove(&id);
                format!("could not reach the browser: {e}")
            })?;
        Ok(id)
    }

    /// Sends a command and waits for its result. A protocol error comes back as Err with
    /// the browser's own message.
    pub fn call(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let (reply_to, reply) = mpsc::channel();
        let id = self.send_registered(method, params, session, Some(reply_to))?;
        let message = reply.recv_timeout(timeout).map_err(|_| {
            self.waiting.lock().unwrap().remove(&id);
            if self.is_closed() {
                "the browser has closed".to_string()
            } else {
                format!("the browser did not answer {method} in time")
            }
        })?;
        if let Some(error) = message.get("error") {
            let text = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(format!("{method}: {text}"));
        }
        Ok(message.get("result").cloned().unwrap_or(Value::Null))
    }

    /// The number of the most recent event, so a later wait can look only at what came
    /// after it.
    pub fn event_mark(&self) -> u64 {
        self.event_seq.load(Ordering::SeqCst)
    }

    /// Waits for an event called `method` on `session` that arrived after `mark`. Returns
    /// its params, or None if the time ran out or the browser closed.
    pub fn wait_for_event(
        &self,
        method: &str,
        session: Option<&str>,
        mark: u64,
        timeout: Duration,
    ) -> Option<Value> {
        let deadline = Instant::now() + timeout;
        let mut events = self.events.lock().unwrap();
        loop {
            let found = events.iter().find(|(seq, event)| {
                *seq > mark
                    && event.get("method").and_then(Value::as_str) == Some(method)
                    && event.get("sessionId").and_then(Value::as_str) == session
            });
            if let Some((_, event)) = found {
                return Some(event.get("params").cloned().unwrap_or(Value::Null));
            }
            let now = Instant::now();
            if now >= deadline || self.is_closed() {
                return None;
            }
            events = self.arrived.wait_timeout(events, deadline - now).unwrap().0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{PipeReader, PipeWriter};

    #[test]
    fn a_message_is_its_json_and_one_nul() {
        let bytes = frame(&json!({"id": 1, "method": "Browser.getVersion"}));
        assert_eq!(*bytes.last().unwrap(), 0);
        assert_eq!(bytes.iter().filter(|b| **b == 0).count(), 1);
    }

    #[test]
    fn messages_are_split_on_nul_and_a_partial_one_waits() {
        let mut buffer = Vec::new();
        buffer.extend_from_slice(b"{\"id\":1}\0{\"method\":\"A\"}\0{\"id\":");
        let messages = take_messages(&mut buffer);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["id"], 1);
        assert_eq!(messages[1]["method"], "A");
        assert_eq!(buffer, b"{\"id\":");
        buffer.extend_from_slice(b"2}\0");
        assert_eq!(take_messages(&mut buffer)[0]["id"], 2);
        assert!(buffer.is_empty());
    }

    #[test]
    fn a_message_that_does_not_parse_is_dropped_not_fatal() {
        let mut buffer = b"not json\0{\"id\":3}\0".to_vec();
        let messages = take_messages(&mut buffer);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["id"], 3);
    }

    /// A fake browser on the other end of two pipes: answers every command with its own
    /// method name, and fires one event after the first command.
    fn fake_browser() -> (Box<dyn Write + Send>, Box<dyn Read + Send>) {
        let (to_browser_read, to_browser_write): (PipeReader, PipeWriter) =
            std::io::pipe().unwrap();
        let (from_browser_read, mut from_browser_write) = std::io::pipe().unwrap();
        std::thread::spawn(move || {
            let mut input = to_browser_read;
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut first = true;
            while let Ok(n) = input.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                buffer.extend_from_slice(&chunk[..n]);
                for message in take_messages(&mut buffer) {
                    let reply = if message["method"] == "Fails.always" {
                        json!({"id": message["id"], "error": {"message": "no such thing"}})
                    } else {
                        json!({"id": message["id"], "result": {"echo": message["method"]}})
                    };
                    let _ = from_browser_write.write_all(&frame(&reply));
                    if first {
                        first = false;
                        let event = json!({"method": "Page.loadEventFired", "sessionId": "S1", "params": {"t": 1}});
                        let _ = from_browser_write.write_all(&frame(&event));
                    }
                }
            }
        });
        (Box::new(to_browser_write), Box::new(from_browser_read))
    }

    #[test]
    fn a_call_gets_its_own_reply_and_events_reach_the_handler() {
        let (writer, reader) = fake_browser();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let recorded = Arc::clone(&seen);
        let connection = Connection::start(
            writer,
            reader,
            Box::new(move |_, event| {
                recorded
                    .lock()
                    .unwrap()
                    .push(event["method"].as_str().unwrap_or("").to_string());
            }),
        );
        let mark = connection.event_mark();
        let result = connection
            .call(
                "Browser.getVersion",
                json!({}),
                None,
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(result["echo"], "Browser.getVersion");
        let event = connection
            .wait_for_event(
                "Page.loadEventFired",
                Some("S1"),
                mark,
                Duration::from_secs(5),
            )
            .expect("the event arrives");
        assert_eq!(event["t"], 1);
        assert_eq!(seen.lock().unwrap().as_slice(), ["Page.loadEventFired"]);
        let error = connection
            .call("Fails.always", json!({}), None, Duration::from_secs(5))
            .unwrap_err();
        assert!(error.contains("no such thing"), "{error}");
    }
}

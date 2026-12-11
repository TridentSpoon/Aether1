//! The sandbox's only way out, and the policy it answers to.
//!
//! The sandbox made the filesystem honest. The network was still all or nothing: either the
//! box had no route at all, which is safe and means `npm install` cannot work, or the
//! operator switched the network on and the box could reach anything -- including whatever
//! a fetched web page told the model to send a copy of your source tree to. Neither is the
//! mode anybody wants to work in.
//!
//! So the network becomes a *policy* instead of a switch, and the enforcement is structural.
//!
//! ```text
//!   inside the sandbox                    outside it
//!   ┌──────────────────────────┐
//!   │ cargo / npm / curl       │
//!   │      ↓ HTTP(S)_PROXY     │
//!   │ 127.0.0.1:8080  (relay)  │──unix socket──▶  this proxy ──▶ registry.npmjs.org  ✓
//!   │                          │                      │
//!   │ no route anywhere else   │                      └──▶  unknown.example        ✗
//!   └──────────────────────────┘
//! ```
//!
//! The box keeps its own network namespace, so it has a loopback interface and *nothing
//! else*: no default route, no DNS, no way to reach an address directly however hard a
//! compromised process tries. What it does have is one unix socket bind-mounted in, which
//! crosses a network namespace because it is a file rather than a route. A relay started
//! inside the box (`aether1 --net-relay`, see `command`) listens on loopback, hands every
//! connection down that socket, and this proxy -- running outside, where the real network
//! is -- decides one question per connection: **is this host one the operator agreed to?**
//!
//! Three properties follow, and they are the reason for the shape:
//!
//!   1. **Refusing is the default and bypassing is not possible.** A program that ignores
//!      `HTTPS_PROXY` does not reach the internet by ignoring it; it reaches nothing.
//!   2. **No interception, no certificate.** The decision is taken on the `CONNECT` line,
//!      which names the host in the clear before TLS begins. Aether1 never sees inside the
//!      tunnel, never terminates TLS, and installs no certificate anywhere. What it can
//!      enforce is *where a connection goes*, which is exactly what the policy is about.
//!   3. **The question is asked once, about a domain, not every time about a command.** A
//!      project that trusts crates.io says so in `.aether/policy.json`, and no later `cargo
//!      fetch` asks again.
//!
//! What this is not: a content filter. An allowed host is allowed entirely, so trusting a
//! domain means trusting it with whatever the sandbox can read -- which, thanks to the
//! sandbox, is the project folder and nothing more.

// On Windows the proxy is one refusal (`spawn` below) and everything that would have
// answered a connection is gated out with it, so the policy, the ask table and the refusal
// log are all compiled and unreachable. That is the design rather than an oversight -- the
// code is kept whole so the two platforms do not drift -- and this stops the compiler
// listing every piece of it on a build where none of it can run.
#![cfg_attr(not(unix), allow(dead_code))]

use std::collections::{BTreeSet, HashMap};
#[cfg(unix)]
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use crate::llm::MemoryDb;

/// The per-project file. JSON rather than TOML only because `serde_json` is already here
/// and a second parser is a dependency to maintain for the shape of one list.
/// The per-project policy file as it is *named* to the operator. Reads and writes go through
/// `code_policy::file_in`, which picks whichever of the two directory names the project
/// already has -- see the note there on the Aurora1 rename.
pub const POLICY_FILE: &str = ".aether/policy.json";

/// Domains a fresh project trusts before anybody is asked anything: the package registries
/// and source hosts a build reaches on its own. Each is the operator's to remove.
///
/// The test for this list is narrower than "well known": it is *would a build of this
/// project have contacted this host anyway, as part of doing what was asked*. A search
/// engine is not on it. Nor is anywhere a file can be posted to.
pub const STARTER_DOMAINS: &[&str] = &[
    "github.com",
    "api.github.com",
    "codeload.github.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
    "crates.io",
    "static.crates.io",
    "index.crates.io",
    "registry.npmjs.org",
    "pypi.org",
    "files.pythonhosted.org",
    "proxy.golang.org",
    "sum.golang.org",
    "repo.maven.apache.org",
    "nuget.org",
    "api.nuget.org",
];

/// Where the relay inside the sandbox listens, and therefore what `HTTPS_PROXY` says. A
/// fixed port is safe here in a way it never is on a real machine: the sandbox has a
/// network namespace of its own, so this loopback belongs to one command and nothing else
/// can be holding it.
pub const RELAY_PORT: u16 = 8080;

/// Where the socket is bind-mounted inside the sandbox.
///
/// Under `/tmp`, which is the tmpfs the sandbox makes for itself, because everything else
/// in there is the read-only host and bubblewrap cannot create a mount point on it. The
/// command can see the socket, which is the point: it is what the command is meant to use.
pub const SOCKET_IN_SANDBOX: &str = "/tmp/aether1-net.sock";

/// Domains asked for and refused, kept so the operator can be shown what a build wanted
/// rather than having to read a failure and guess.
pub const PENDING_SETTING: &str = "code_net_pending";

// ------------------------------------------------------------------ the policy

/// The domains this project trusts: the starter list, plus whatever `.aether/policy.json`
/// adds, minus whatever it removes.
pub fn allowed(root: &Path) -> BTreeSet<String> {
    let mut domains: BTreeSet<String> = STARTER_DOMAINS.iter().map(|d| d.to_string()).collect();
    // The approved policy, not the file as it stands: see `code_policy::document`. And each
    // entry is put to the same test as one typed into Settings, so a row that could never
    // have been added there does not count for being written some other way.
    let policy = crate::code_policy::document(root);
    // `allow` adds, `deny` takes away, and deny wins -- an operator who wrote a host into
    // `deny` has said something more deliberate than the default list ever did.
    if let Some(list) = policy.get("allow").and_then(Value::as_array) {
        for entry in list.iter().filter_map(Value::as_str) {
            if let Ok(domain) = domain_name(entry) {
                domains.insert(domain);
            }
        }
    }
    if let Some(list) = policy.get("deny").and_then(Value::as_array) {
        for entry in list.iter().filter_map(Value::as_str) {
            domains.remove(&entry.trim().to_ascii_lowercase());
        }
    }
    domains
}

/// Whether one host is covered, by exact match or as a subdomain.
///
/// `crates.io` covers `static.crates.io`; it does not cover `crates.io.evil.example`, which
/// is why this checks a dot-delimited suffix rather than `ends_with`.
pub fn covers(domains: &BTreeSet<String>, host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    domains
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

/// Whether a destination on this machine or its own network may be reached through the
/// proxy. **False in the shipped binary, and there is no way to make it true.**
///
/// The box's one door out is for the public internet. What answers on this machine's
/// loopback is `aether1 --serve` on 8378, whose `/api/settings` takes any request without an
/// `Origin` header -- correctly, since a build tool is not a cross-site browser request --
/// and whose allowlist contains `code_run_unconfined`. So "the operator allowed a host" and
/// "the box may turn the sandbox off" were one short step apart, and the step did not have
/// to look like loopback: a public name that answers `127.0.0.1` (`127.0.0.1.nip.io`,
/// `localtest.me`) reads as an ordinary domain on the card.
///
/// `net.rs` was written for exactly this question and its `PublicAddressesOnly` resolver
/// never reached here. This is that reasoning, arriving.
///
/// Several tests need a far end they can actually run, and the only one a test can bind is
/// on loopback. They set this for the duration (see `LocalFarEnd`); under `cfg(not(test))`
/// the function is a constant and the branch is compiled out, so no setting, no environment
/// variable and no policy row can reach it.
fn local_destinations_allowed() -> bool {
    #[cfg(test)]
    {
        tests::LOCAL_FAR_END.load(std::sync::atomic::Ordering::SeqCst)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// What a refused destination is recorded and reported as. One sentence, because the
/// operator's next move is not "allow it harder".
const LOCAL_DESTINATION: &str = "answers with an address on this machine or its own network";

/// Whether a host is a local address or name on its face, before anything is resolved.
///
/// The name half of the question, kept separate because a name is not an address: this is
/// what stops `localhost` and `127.0.0.1` being *written into a policy* in the first place,
/// so the card never offers the operator a host that could not be reached anyway.
fn is_local_host_name(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    // A literal, judged as an address. `[::1]` arrives bracketed from a request line.
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(&host);
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return crate::local_only::is_local_ip(ip);
    }
    // mDNS. `is_local_endpoint` in `local_only` already treats `.local` as this machine's
    // network, and the proxy has no reason to disagree with it.
    host.ends_with(".local")
}

/// The addresses a host resolved to, or the refusal.
///
/// Refused when **any** address is local, not only when all of them are. A name that answers
/// with a public address and a local one is the shape of a rebinding attack, and picking the
/// public one would mean the next lookup -- the one the kernel does -- could still land on
/// the other. Pure, so the decision has tests of its own rather than only an end-to-end one.
fn public_destinations(
    host: &str,
    found: Vec<std::net::SocketAddr>,
) -> Result<Vec<std::net::SocketAddr>, String> {
    if local_destinations_allowed() {
        return Ok(found);
    }
    // An empty list is not this function's refusal to make: a name that does not resolve is
    // unreachable, which the caller already reports as a 502 along with every other
    // destination that could not be reached.
    if let Some(local) = found
        .iter()
        .find(|addr| crate::local_only::is_local_ip(addr.ip()))
    {
        return Err(format!("{host} {LOCAL_DESTINATION} ({})", local.ip()));
    }
    Ok(found)
}

/// What a connection gets when its destination turned out to be on this machine.
///
/// A different sentence from "not on the allowed list", because allowing it is not the
/// answer and the operator should not be sent to `net-allow` to find that out. If a box ever
/// does need to reach something local it needs its own door with its own fixed destination,
/// the way `code_model`'s second socket already is.
fn local_refusal_response(host: &str) -> String {
    let body = format!(
        "{host} {LOCAL_DESTINATION}, and the sandbox's way out is for the public \
         internet.\n\n\
         This is refused whatever the policy says, so there is no host to allow. What \
         listens on this machine includes AETHER1 itself, which is how a command in the box \
         would be able to turn the box off.\n\n\
         If a command genuinely needs something running here, it needs a door of its own \
         with a destination settled before the box starts -- the way the model server \
         already has one -- not a host the box can ask for.\n"
    );
    format!(
        "HTTP/1.1 403 Forbidden\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Checks a string is a domain name this file can hold, and normalises it.
///
/// Rejected rather than accepted-and-ignored, because a domain that silently does not
/// match is a policy row the operator believes in and the proxy does not. A path, a scheme
/// and a port are all signs the operator pasted a URL, which is the common mistake, so each
/// is named rather than lumped into "invalid".
fn domain_name(domain: &str) -> Result<String, String> {
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty() {
        return Err("a domain name is needed".to_string());
    }
    if domain.contains("://") {
        return Err(format!(
            "{domain:?} is a URL. The policy is about hosts, so write just the host part."
        ));
    }
    if domain.contains('/') {
        return Err(format!(
            "{domain:?} has a path in it. A domain is allowed entirely or not at all, so \
             write just the host part."
        ));
    }
    if domain.contains(':') {
        return Err(format!(
            "{domain:?} has a port in it. The policy is about hosts, not ports."
        ));
    }
    if domain.contains(|c: char| c.is_whitespace()) {
        return Err(format!("{domain:?} is not a domain name"));
    }
    if !domain.contains('.') && domain != "localhost" {
        return Err(format!(
            "{domain:?} is not a domain name -- it has no dot in it."
        ));
    }
    // Refused here as well as at the connection, and the two are not the same guard. The
    // connection is what makes it safe; this is what stops a policy file being left saying
    // something that will never be honoured, and stops the card offering the operator a host
    // that is refused the moment they agree to it. A name that only *resolves* local cannot
    // be caught here -- that is the connection's half of the job.
    if !local_destinations_allowed() && is_local_host_name(&domain) {
        return Err(format!(
            "{domain:?} {LOCAL_DESTINATION}. The sandbox's way out is for the public \
             internet, so there is nothing to allow: a command that needs something \
             running here needs a door of its own, settled before the box starts."
        ));
    }
    Ok(domain)
}

/// Reads the project's policy file, or an empty object if there is not one yet.
fn read_policy(root: &Path) -> Result<(PathBuf, Value), String> {
    let path = crate::code_policy::file_in(root);
    let policy = crate::code_policy::document(root);
    if !policy.is_object() {
        return Err(format!("{} is not a JSON object", path.display()));
    }
    Ok((path, policy))
}

/// Adds `domain` to one of the file's two lists and takes it out of the other.
///
/// Both halves matter. `deny` wins over `allow` when the policy is read, so adding a domain
/// to `allow` while it sits in `deny` would write a row that changes nothing -- which is
/// exactly what happens when an operator removes a starter domain and then puts it back.
fn move_domain(root: &Path, domain: &str, into: &str, out_of: &str) -> Result<String, String> {
    let domain = domain_name(domain)?;
    let (path, mut policy) = read_policy(root)?;
    let object = policy
        .as_object_mut()
        .ok_or_else(|| format!("{} is not a JSON object", path.display()))?;

    let list = object
        .entry(into)
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .ok_or_else(|| format!("the `{into}` entry must be a list of domains"))?;
    if !list.iter().any(|v| v.as_str() == Some(domain.as_str())) {
        list.push(Value::String(domain.clone()));
    }

    if let Some(list) = object.get_mut(out_of).and_then(Value::as_array_mut) {
        list.retain(|v| v.as_str() != Some(domain.as_str()));
    }

    crate::code_policy::write_document(root, &policy)?;
    Ok(domain)
}

/// Adds a domain to the project's policy file, creating it if this is the first.
pub fn allow_domain(root: &Path, domain: &str) -> Result<(), String> {
    move_domain(root, domain, "allow", "deny").map(|_| ())
}

/// Takes a domain back out of the project's policy.
///
/// Removing from `allow` is not enough on its own: the starter list is not in the file, so
/// a domain that came from there would still be covered after being removed from a list it
/// was never in. So this removes the `allow` row *and* writes a `deny` row, which is the
/// only way to say no to a starter domain -- and then reports which of the two it was, so
/// the Settings page can tell the operator whether they removed a row or added one.
pub fn forget_domain(root: &Path, domain: &str) -> Result<(), String> {
    move_domain(root, domain, "deny", "allow").map(|_| ())
}

/// The domains the project's own file adds, and the ones it takes away.
///
/// The Settings page needs these apart from [`allowed`]: a starter domain and one the
/// operator typed look the same in a merged list, but only one of them can be removed by
/// deleting a row.
pub fn policy_lists(root: &Path) -> (Vec<String>, Vec<String>) {
    let Ok((_, policy)) = read_policy(root) else {
        return (Vec::new(), Vec::new());
    };
    let list = |key: &str| -> Vec<String> {
        policy
            .get(key)
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|entry| entry.trim().to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default()
    };
    (list("allow"), list("deny"))
}

/// Records a host a command asked for and did not get, newest last, capped.
fn remember_pending(db: &MemoryDb, host: &str) {
    let mut seen: Vec<String> = db
        .get_setting(PENDING_SETTING)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    if seen.iter().any(|entry| entry == host) {
        return;
    }
    seen.push(host.to_string());
    // The last twenty is plenty to answer "what did it want"; an unbounded list is a
    // settings row that grows forever because a loop retried a refused host.
    while seen.len() > 20 {
        seen.remove(0);
    }
    let _ = db.set_setting(PENDING_SETTING, &serde_json::json!(seen));
}

/// The hosts commands have asked for and been refused.
pub fn pending(db: &MemoryDb) -> Vec<String> {
    db.get_setting(PENDING_SETTING)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// Forgets the refused list, which `allow` does after adding one.
pub fn clear_pending(db: &MemoryDb) {
    let _ = db.set_setting(PENDING_SETTING, &serde_json::json!(Vec::<String>::new()));
}

// ------------------------------------------------------------------ asking the operator

/// Hosts refused without anybody being asked, kept for the diagnostics the Settings page
/// shows. Separate from [`PENDING_SETTING`]: that is "a build wanted this", this is "and
/// the answer was no", and an operator reading the page needs to tell those apart.
pub const DENIED_SETTING: &str = "code_net_denied";

/// How long a connection waits for an answer before it is refused.
///
/// Long enough that a card noticed a few seconds late is still useful, short enough that a
/// build tool's own timeout is not what reports the problem. A refusal at the end of it
/// says nobody answered, which is a different sentence from "the policy says no".
const ASK_TIMEOUT: Duration = Duration::from_secs(90);

/// How recently the HUD must have asked for open questions before the proxy will hold a
/// connection open waiting for one to be answered.
///
/// This is the gate that keeps a headless Aether1 honest. `aether1 --serve` with nobody
/// watching, a `run` from the CLI, the test suite: in all of those there is no card and no
/// operator, so waiting 90 seconds would turn a clean refusal into a hang. The HUD marks
/// itself present every time it polls; absent that mark, the proxy refuses at once exactly
/// as it did before any of this existed.
const WATCHER_WINDOW: Duration = Duration::from_secs(30);

/// How long a settled question is kept so the connections waiting on it can read the
/// answer. New connections never find it -- they look by host, and a settled question is
/// no longer listed under one.
const SETTLED_GRACE: Duration = Duration::from_secs(30);

/// What the operator chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// This attempt only. Nothing is written, and the next connection asks again.
    Once,
    /// Written into the project's `.aether/policy.json`; nothing asks again.
    Project,
    /// Refused, and recorded in the diagnostics.
    Deny,
}

impl Decision {
    pub fn key(self) -> &'static str {
        match self {
            Decision::Once => "once",
            Decision::Project => "project",
            Decision::Deny => "deny",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "once" => Some(Decision::Once),
            "project" => Some(Decision::Project),
            "deny" => Some(Decision::Deny),
            _ => None,
        }
    }
}

/// A question on screen: a host a command asked for that the policy does not cover.
#[derive(Debug, Clone, Serialize)]
pub struct Ask {
    /// Opaque, and what a decision names. Not the host: a host can be asked about twice,
    /// and answering the first question must not answer the second.
    pub id: String,
    pub host: String,
    pub port: u16,
    /// Unix seconds, so the card can say how long it has been waiting.
    pub asked_at: u64,
    /// How many connections are waiting on this one question. A `cargo fetch` opens
    /// several at once; they share a card rather than each raising one.
    pub waiting: usize,
}

struct Open {
    id: String,
    host: String,
    port: u16,
    asked_at: u64,
    waiting: usize,
}

#[derive(Default)]
struct Asks {
    /// Keyed by host, which is what makes concurrent connections to the same host share
    /// one card instead of raising a stack of identical ones.
    open: HashMap<String, Open>,
    /// Answered questions, by ask id, until the connections waiting on them have read the
    /// answer. Keyed by id and not host so an `Once` grant cannot be picked up by a
    /// connection that arrives after the decision.
    settled: HashMap<String, (Decision, Instant)>,
    /// When the HUD last asked what is waiting.
    watcher: Option<Instant>,
}

fn asks() -> &'static std::sync::Mutex<Asks> {
    static ASKS: OnceLock<std::sync::Mutex<Asks>> = OnceLock::new();
    ASKS.get_or_init(|| std::sync::Mutex::new(Asks::default()))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Marks the operator as present. Called by whatever surface draws the cards, every time it
/// looks; the proxy will only hold a connection open while this is recent.
pub fn note_watcher() {
    if let Ok(mut table) = asks().lock() {
        table.watcher = Some(Instant::now());
    }
}

/// Puts the table back to its startup state: nobody watching, nothing asked. Only the
/// tests need this, and they need it because the table is process-wide -- a test that
/// marks a watcher would otherwise leave every later test waiting 90 seconds for an
/// operator who does not exist.
#[cfg(test)]
fn reset_asks() {
    if let Ok(mut table) = asks().lock() {
        table.open.clear();
        table.settled.clear();
        table.watcher = None;
    }
}

/// Whether a card would actually be seen by anybody right now.
pub fn watched() -> bool {
    asks()
        .lock()
        .ok()
        .and_then(|table| table.watcher)
        .is_some_and(|seen| seen.elapsed() < WATCHER_WINDOW)
}

/// The questions currently on screen.
pub fn open_asks() -> Vec<Ask> {
    let Ok(table) = asks().lock() else {
        return Vec::new();
    };
    let mut list: Vec<Ask> = table
        .open
        .values()
        .map(|ask| Ask {
            id: ask.id.clone(),
            host: ask.host.clone(),
            port: ask.port,
            asked_at: ask.asked_at,
            waiting: ask.waiting,
        })
        .collect();
    list.sort_by(|a, b| a.asked_at.cmp(&b.asked_at).then(a.host.cmp(&b.host)));
    list
}

/// Answers one question.
///
/// Returns the host it was about, so the caller can say what it just allowed, or `None` if
/// the question is already gone -- answered by another window, or timed out while the card
/// sat on screen. Writing the policy file for `Project` is the caller's job and must happen
/// *before* this, because this is what releases the waiting connections.
pub fn settle(id: &str, decision: Decision) -> Option<String> {
    let mut table = asks().lock().ok()?;
    let host = table
        .open
        .iter()
        .find(|(_, ask)| ask.id == id)
        .map(|(host, _)| host.clone())?;
    let ask = table.open.remove(&host)?;
    table.settled.insert(ask.id, (decision, Instant::now()));
    Some(host)
}

/// Records a host that was refused, for the diagnostics the Settings page shows.
fn remember_denied(db: &MemoryDb, host: &str, why: &str) {
    let mut log: Vec<Value> = db
        .get_setting(DENIED_SETTING)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    log.push(serde_json::json!({ "host": host, "at": now_secs(), "why": why }));
    while log.len() > 20 {
        log.remove(0);
    }
    let _ = db.set_setting(DENIED_SETTING, &serde_json::json!(log));
}

/// The refusals shown in the Settings page's diagnostics, newest last.
pub fn denied(db: &MemoryDb) -> Vec<Value> {
    db.get_setting(DENIED_SETTING)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// Forgets the refusal log.
pub fn clear_denied(db: &MemoryDb) {
    let _ = db.set_setting(DENIED_SETTING, &serde_json::json!(Vec::<Value>::new()));
}

/// Puts a host in front of the operator and waits for an answer.
///
/// `None` means no answer arrived: either there was nobody there to ask, or the card went
/// unanswered for [`ASK_TIMEOUT`]. Both are a refusal, and the caller distinguishes them
/// for the message only.
async fn ask_operator(host: &str, port: u16) -> Option<Decision> {
    if !watched() {
        return None;
    }
    // Join the question already on screen for this host, or raise it.
    let id = {
        let mut table = asks().lock().ok()?;
        // Reap answers nobody came back for, so a long-lived process does not accumulate
        // them.
        table
            .settled
            .retain(|_, (_, settled_at)| settled_at.elapsed() < SETTLED_GRACE);
        match table.open.get_mut(host) {
            Some(open) => {
                open.waiting += 1;
                open.id.clone()
            }
            None => {
                let id = format!("{host}-{}", now_secs());
                table.open.insert(
                    host.to_string(),
                    Open {
                        id: id.clone(),
                        host: host.to_string(),
                        port,
                        asked_at: now_secs(),
                        waiting: 1,
                    },
                );
                id
            }
        }
    };

    let deadline = Instant::now() + ASK_TIMEOUT;
    let answer = loop {
        if let Ok(mut table) = asks().lock() {
            if let Some((decision, _)) = table.settled.get(&id).copied() {
                break Some(decision);
            }
            // The operator closed the HUD while the card was up. Nothing is coming.
            let still_open = table.open.values().any(|open| open.id == id);
            if !still_open {
                break None;
            }
            if Instant::now() >= deadline {
                table.open.retain(|_, open| open.id != id);
                break None;
            }
        } else {
            break None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };

    // Stop counting this connection against the question, whether it got an answer or not.
    if let Ok(mut table) = asks().lock() {
        if let Some(open) = table.open.get_mut(host) {
            if open.id == id {
                open.waiting = open.waiting.saturating_sub(1);
            }
        }
    }
    answer
}

// ------------------------------------------------------------------ the request line

/// What a proxy request asked for: the host, the port, and whether it was a tunnel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    /// `CONNECT` (an HTTPS tunnel) rather than a plain forwarded request.
    pub tunnel: bool,
}

/// Reads the host out of a proxy request's first line.
///
/// Two forms, because those are the two a proxy is given: `CONNECT host:443 HTTP/1.1`, which
/// is every HTTPS request, and the absolute form `GET http://host/path HTTP/1.1`, which is
/// how a plain HTTP request reaches a proxy. Nothing else is accepted -- an origin-form
/// request line means something is talking to this socket that does not think it is a
/// proxy, and guessing its intent is how a filter gets walked around.
pub fn parse_request_line(line: &str) -> Option<Target> {
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;
    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = target.rsplit_once(':')?;
        return Some(Target {
            host: host.trim_matches(['[', ']']).to_ascii_lowercase(),
            port: port.parse().ok()?,
            tunnel: true,
        });
    }
    let rest = target
        .strip_prefix("http://")
        .or_else(|| target.strip_prefix("HTTP://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    // Credentials in the authority are stripped before the host is read, so
    // `http://crates.io@evil.example/` is judged on `evil.example`, which is where it goes.
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
            (host, port.parse().ok()?)
        }
        _ => (authority, 80),
    };
    Some(Target {
        host: host.trim_matches(['[', ']']).to_ascii_lowercase(),
        port,
        tunnel: false,
    })
}

/// What the proxy answers a refused request with. A body as well as a status, because the
/// thing reading it is a build tool's error output and then a model, and "403" alone sends
/// a coding agent looking for a bug in its own code.
fn refusal_response(host: &str) -> String {
    let body = format!(
        "{host} is not on this project's allowed list.\n\n\
         Aether1 runs this command in a sandbox whose only way to the network is a proxy \
         that checks the destination. To let this through:\n\
         \n  aether1 code net-allow {host}\n\n\
         That records it in .aether/policy.json and nothing asks again.\n"
    );
    format!(
        "HTTP/1.1 403 Forbidden\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

/// What a connection gets when no answer came.
///
/// Two different problems wear the same 403, so they get different sentences. A card that
/// went up and was ignored is a thing the operator can still go and answer. A `run` with no
/// HUD anywhere -- the CLI, `--serve` with nobody logged in, a test -- was never going to
/// get a card, and telling that operator to "answer the card" would send them looking for
/// something that does not exist; the one command is what they need.
fn unanswered_response(host: &str, watched: bool) -> String {
    let body = if watched {
        format!(
            "{host} is not on this project's allowed list, and the card asking about it \
             was not answered.\n\n\
             Aether1 put the question in the HUD and waited. To let this through, run the \
             command again and choose on the card, or allow it up front:\n\
             \n  aether1 code net-allow {host}\n"
        )
    } else {
        format!(
            "{host} is not on this project's allowed list, and there was no Aether1 window \
             open to ask.\n\n\
             Aether1 runs this command in a sandbox whose only way to the network is a \
             proxy that checks the destination. With the HUD open you are asked and can \
             allow it once or for the project; without it, an unlisted host is refused. To \
             allow it from here:\n\
             \n  aether1 code net-allow {host}\n\n\
             That records it in .aether/policy.json and nothing asks again.\n"
        )
    };
    format!(
        "HTTP/1.1 403 Forbidden\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

// ------------------------------------------------------------------ the server

/// A running proxy: the socket the sandbox is given.
pub struct Proxy {
    pub socket: PathBuf,
}

/// Starts the proxy once for this process and hands back its socket.
///
/// One listener for the whole program rather than one per command: a command is short, the
/// listener is cheap, and a socket whose lifetime matches the process is one fewer thing to
/// tear down when a run is killed at its timeout.
pub fn start(db: &MemoryDb) -> Result<Proxy, String> {
    static RUNNING: OnceLock<std::sync::Mutex<HashMap<PathBuf, Result<PathBuf, String>>>> =
        OnceLock::new();
    let db_path = db.path().to_path_buf();
    let mut running = RUNNING
        .get_or_init(|| std::sync::Mutex::new(HashMap::new()))
        .lock()
        .map_err(|_| "the proxy table is poisoned".to_string())?;
    // Keyed by database rather than by process: one Aether1 has one, and a test that
    // wires up a second workspace gets a second rather than quietly sharing the first's
    // policy. The socket outlives the command, so this starts at most once per database.
    let socket = running
        .entry(db_path.clone())
        .or_insert_with(|| spawn(db_path).map(|proxy| proxy.socket));
    socket
        .as_ref()
        .map(|socket| Proxy {
            socket: socket.clone(),
        })
        .map_err(|why| why.clone())
}

/// A handle of this thread's own on the same database. `MemoryDb` is a path and opens a
/// connection per call, so this is a re-open rather than anything shared -- which is what
/// makes it safe to hand one to the proxy's own runtime.
#[cfg(unix)]
fn reopen(db_path: &Path) -> Option<MemoryDb> {
    MemoryDb::open(db_path).ok()
}

/// Where this process puts a socket of its own, beside the database.
///
/// Two things the old fixed name beside the database got wrong. It was one name for every
/// process on that database, and each one deleted and re-bound it on starting -- so the
/// desktop app and a `--serve` took the door away from each other, and a sandbox was left
/// holding a socket nobody was listening on. And it sat in a directory other accounts can
/// reach, with the permissions a socket gets by default, so another user of the machine
/// could use it as a way to the allowed domains or to the operator's model.
///
/// So: a name with this process's id in it, inside a directory only this account can open.
/// Sockets left by processes that are gone are cleared on the way past.
#[cfg(unix)]
pub(crate) fn private_socket(db_path: &Path, stem: &str) -> Result<PathBuf, String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let dir = db_path
        .parent()
        .ok_or_else(|| format!("there is nowhere to put the {stem} socket"))?
        .join("run");
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir);
    // It may have been there already, made by something with other ideas.
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));

    let prefix = format!("{stem}-");
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let owner = name
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(".sock"))
            .and_then(|pid| pid.parse::<libc::pid_t>().ok());
        // Signal 0 delivers nothing and only asks whether the process is there.
        // SAFETY: kill with signal 0 has no effect on any process.
        if owner.is_some_and(|pid| pid > 0 && unsafe { libc::kill(pid, 0) } == -1)
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }

    let socket = dir.join(format!("{stem}-{}.sock", std::process::id()));
    // One of this process's own from before a restart under the same id.
    let _ = std::fs::remove_file(&socket);
    Ok(socket)
}

/// The listener thread, with a runtime of its own so this works whether or not the rest of
/// the program happens to be running one.
#[cfg(unix)]
fn spawn(db_path: PathBuf) -> Result<Proxy, String> {
    let socket = private_socket(&db_path, "net-proxy")?;

    let listen_on = socket.clone();
    std::thread::Builder::new()
        .name("aether1-net-proxy".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(_) => return,
            };
            runtime.block_on(serve(listen_on, db_path));
        })
        .map_err(|e| format!("the proxy thread could not be started: {e}"))?;

    // The socket has to exist before the sandbox is told to bind-mount it.
    for _ in 0..100 {
        if socket.exists() {
            return Ok(Proxy { socket });
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err("the proxy did not start listening".to_string())
}

/// Windows has no proxy socket, and says so.
///
/// Every part of this door is a unix socket crossing a network namespace: the sandbox has a
/// network of its own precisely so a command inside it cannot reach an address, and the one
/// kind of address that still crosses that boundary is a path on the filesystem. Neither
/// half exists here -- `code_sandbox::detect` already refuses to run a command on this
/// platform for want of a sandbox, so nothing that could use this socket can be started.
///
/// Refusing with the reason beats a named pipe that looks like the same confinement and is
/// not: a proxy in front of a command that is *not* in a network namespace decides nothing,
/// because the command can simply dial the host itself. See docs/SECURITY_MODEL.md, where
/// "where there is no sandbox, `run` refuses" is section 1, and `code_model::start` for the
/// same refusal on the model door.
///
/// `start` is the caller, and its one caller in turn -- `code_sandbox::net` -- already
/// treats a proxy that will not start as `Net::None` rather than as the whole network.
#[cfg(not(unix))]
fn spawn(_db_path: PathBuf) -> Result<Proxy, String> {
    Err(
        "AETHER1 cannot put a network policy in front of a sandboxed command on Windows: the \
         proxy's door is a unix socket crossing a network namespace, and this platform has \
         neither. Commands are already refused here for want of a sandbox."
            .to_string(),
    )
}

#[cfg(unix)]
async fn serve(socket: PathBuf, db_path: PathBuf) {
    let Ok(listener) = tokio::net::UnixListener::bind(&socket) else {
        return;
    };
    // A cap rather than a task per connection without end: a build gone wrong, or something
    // in the box that means it, can otherwise open connections until this process has no
    // file descriptors left for anything else.
    let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    loop {
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return;
        };
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let Some(db) = reopen(&db_path) else {
            continue;
        };
        tokio::spawn(async move {
            let _ = handle(stream, db).await;
            drop(slot);
        });
    }
}

/// How many connections the proxy carries at once. A parallel package install opens a few
/// dozen; the ones past this wait their turn in the listen queue.
#[cfg(unix)]
const MAX_CONNECTIONS: usize = 256;

/// How long a client has to send its request line and headers.
#[cfg(unix)]
const HEAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long the destination has to accept the connection.
#[cfg(unix)]
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// How long a connection may carry nothing in either direction before it is closed. Long,
/// because a registry can go quiet for minutes while it prepares a large download, and a
/// connection kept alive between requests is ordinary.
#[cfg(unix)]
const IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// Carries bytes both ways until both sides are done, or until `idle` has passed with
/// nothing moving in either direction.
///
/// The idle clock is shared: a download is one direction talking for a long time, and the
/// silent direction must not be what ends it.
#[cfg(unix)]
async fn pipe<A, B>(a: A, b: B, idle: std::time::Duration)
where
    A: tokio::io::AsyncRead + tokio::io::AsyncWrite,
    B: tokio::io::AsyncRead + tokio::io::AsyncWrite,
{
    use std::sync::atomic::{AtomicU64, Ordering};
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

    async fn one_way<R, W>(
        mut from: R,
        mut to: W,
        started: tokio::time::Instant,
        last: &AtomicU64,
        idle: std::time::Duration,
    ) where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut buffer = vec![0u8; 16 * 1024];
        loop {
            match tokio::time::timeout(idle, from.read(&mut buffer)).await {
                // Quiet on this side. Over only if the other side has been quiet as long.
                Err(_) => {
                    let quiet_since =
                        started + std::time::Duration::from_millis(last.load(Ordering::Relaxed));
                    if quiet_since.elapsed() >= idle {
                        let _ = to.shutdown().await;
                        return;
                    }
                }
                Ok(Ok(0)) | Ok(Err(_)) => {
                    let _ = to.shutdown().await;
                    return;
                }
                Ok(Ok(read)) => {
                    last.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
                    if to.write_all(&buffer[..read]).await.is_err() {
                        return;
                    }
                }
            }
        }
    }

    let started = tokio::time::Instant::now();
    let last = AtomicU64::new(0);
    let (a_read, a_write) = tokio::io::split(a);
    let (b_read, b_write) = tokio::io::split(b);
    tokio::join!(
        one_way(a_read, b_write, started, &last, idle),
        one_way(b_read, a_write, started, &last, idle),
    );
}

/// One connection: read the request line, decide, then either tunnel or refuse.
#[cfg(unix)]
async fn handle(mut inbound: tokio::net::UnixStream, db: MemoryDb) -> std::io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // Enough for a request line and headers. A client that sends more than this before the
    // blank line is not a build tool, and the read stops at the headers either way.
    let mut head = Vec::with_capacity(8 * 1024);
    let mut byte = [0u8; 1];
    // A byte at a time so nothing past the blank line is taken off the socket: after a
    // CONNECT that is the client's TLS, and it belongs to the tunnel. Against a deadline,
    // so a client that connects and says nothing does not hold a slot for ever.
    let read_head = async {
        while !head.ends_with(b"\r\n\r\n") && head.len() < 16 * 1024 {
            match inbound.read(&mut byte).await {
                Ok(0) => break,
                Ok(_) => head.push(byte[0]),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    };
    match tokio::time::timeout(HEAD_TIMEOUT, read_head).await {
        Ok(read) => read?,
        Err(_) => return Ok(()),
    }
    let text = String::from_utf8_lossy(&head).to_string();
    let first = text.lines().next().unwrap_or_default().to_string();

    let Some(target) = parse_request_line(&first) else {
        inbound
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await?;
        return Ok(());
    };

    // This machine, by name, before anything is looked up.
    //
    // Ahead of the `covers` check for two reasons. A card is an invitation to say yes, and
    // whether the box may reach this machine is not a question worth putting to anybody. And
    // `remember_pending` would otherwise list the host as something the operator could
    // allow, which it is not. The address half of the same question is below, after the
    // host has been permitted -- see there for why it cannot come first.
    if !local_destinations_allowed() && is_local_host_name(&target.host) {
        remember_denied(&db, &target.host, LOCAL_DESTINATION);
        inbound
            .write_all(local_refusal_response(&target.host).as_bytes())
            .await?;
        return Ok(());
    }

    // The policy is read per connection, from the workspace, so allowing a domain takes
    // effect on the next request rather than the next restart.
    let root = crate::code_workspace::root(&db).unwrap_or_default();
    if !covers(&allowed(&root), &target.host) {
        // Not on the list is where the operator comes in. The host is recorded either way
        // -- "what did the build want" is the question asked after the fact, and it is
        // worth answering whether or not anybody was there to answer it at the time.
        remember_pending(&db, &target.host);
        match ask_operator(&target.host, target.port).await {
            // Through, this once. Nothing was written, so the next connection asks again.
            Some(Decision::Once) => {}
            // The policy file was written by whoever settled the question, before the
            // waiters were released, so `allowed` would cover this host now. Re-reading it
            // to prove that would be a second answer to a question already answered.
            Some(Decision::Project) => clear_pending(&db),
            Some(Decision::Deny) => {
                remember_denied(&db, &target.host, "refused");
                inbound
                    .write_all(refusal_response(&target.host).as_bytes())
                    .await?;
                return Ok(());
            }
            // Nobody answered: no HUD was watching, or the card sat there. Refused, and
            // said as a different sentence -- "nobody answered" sends the operator to the
            // HUD, "the policy says no" sends them to the policy.
            None => {
                let watched = watched();
                remember_denied(
                    &db,
                    &target.host,
                    if watched { "unanswered" } else { "not asked" },
                );
                inbound
                    .write_all(unanswered_response(&target.host, watched).as_bytes())
                    .await?;
                return Ok(());
            }
        }
    }

    // Where this would actually go, settled now that the host itself is permitted.
    //
    // *After* the policy and the card, not before: a lookup is itself a message out, and the
    // name is the box's to choose. Resolving first would let a command spell data into the
    // labels of a host nobody allowed and have the configured resolver carry it, with the
    // refusal arriving too late to matter. Nothing here is reached until the host is one the
    // policy covers or the operator said yes to.
    //
    // Resolved once, and connected to **by address** below. Connecting by name would ask the
    // question a second time, and a name may answer differently each time it is asked --
    // which is the whole of a rebinding attack: the lookup the policy was checked against
    // and the lookup the kernel makes need to be the same one.
    let resolved = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio::net::lookup_host((target.host.as_str(), target.port)),
    )
    .await;
    let found: Vec<std::net::SocketAddr> = match resolved {
        Ok(Ok(addresses)) => addresses.collect(),
        // A name that does not resolve is a 502 below, where every other unreachable
        // destination is handled; it is not a policy decision.
        Ok(Err(_)) | Err(_) => Vec::new(),
    };
    // An allowed host that answers with a local address is still refused. This is the half
    // of the local question that a name cannot settle: `nip.io` and friends look like
    // ordinary domains and are allowed as such, and what they resolve to is only knowable
    // here.
    let destinations = match public_destinations(&target.host, found) {
        Ok(addresses) => addresses,
        Err(_) => {
            remember_denied(&db, &target.host, LOCAL_DESTINATION);
            inbound
                .write_all(local_refusal_response(&target.host).as_bytes())
                .await?;
            return Ok(());
        }
    };

    // To the addresses just vetted, in the order the resolver gave them, and never to the
    // name again. An empty list is a name that did not resolve, and falls into the same 502
    // as a host that refused the connection.
    let mut connecting = Err(std::io::Error::new(
        ErrorKind::AddrNotAvailable,
        format!("{} did not resolve to any address", target.host),
    ));
    for address in &destinations {
        connecting = tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::TcpStream::connect(address))
            .await
            .unwrap_or_else(|_| {
                Err(std::io::Error::new(
                    ErrorKind::TimedOut,
                    format!("no answer in {} seconds", CONNECT_TIMEOUT.as_secs()),
                ))
            });
        if connecting.is_ok() {
            break;
        }
    }
    let mut outbound = match connecting {
        Ok(stream) => stream,
        Err(e) => {
            let body = format!("{} could not be reached: {e}\n", target.host);
            let _ = inbound
                .write_all(
                    format!(
                        "HTTP/1.1 502 Bad Gateway\r\nContent-Length: {}\r\n\
                             Connection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
            return Ok(());
        }
    };

    if target.tunnel {
        // From here Aether1 is a pipe. It never sees inside the TLS it is carrying, which
        // is the point: the destination was the decision, and the contents are not its
        // business.
        inbound
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
    } else {
        // A plain request is forwarded exactly as it arrived, absolute form and all. HTTP/1.1
        // requires a server to accept that form, and rewriting the request line would mean
        // parsing and re-emitting something a build tool composed, which is more ways to be
        // wrong than it is worth.
        outbound.write_all(&head).await?;
    }
    pipe(inbound, outbound, IDLE_TIMEOUT).await;
    Ok(())
}

// ------------------------------------------------------------------ the relay

/// `aether1 --net-relay [--net-socket P] [--model-socket P] -- <program> <args...>`, which
/// runs *inside* the sandbox.
///
/// For each socket it was given it listens on loopback -- the only interface the box has --
/// and hands every connection down that socket to the half of Aether1 running outside, then
/// runs the real command and exits with its status. Two processes rather than a shell line,
/// so nothing in the argv is ever parsed by anything.
///
/// The two doors stay separate all the way through. `--net-socket` reaches the proxy, which
/// decides per host; `--model-socket` reaches one address that was fixed before this process
/// started. A box is given one, both, or neither, and a port with no socket behind it is
/// never opened -- a program that finds nothing listening on 8081 learns the truth, which is
/// that this box has no model server, rather than hanging on a bridge to nowhere.
#[cfg(unix)]
pub fn relay_main(net_socket: Option<&str>, model_socket: Option<&str>, argv: &[String]) -> i32 {
    let Some((program, rest)) = argv.split_first() else {
        eprintln!("--net-relay needs a command to run after --");
        return 2;
    };
    let wanted: Vec<(u16, String)> = [
        net_socket.map(|s| (RELAY_PORT, s.to_string())),
        model_socket.map(|s| (crate::code_model::RELAY_PORT, s.to_string())),
    ]
    .into_iter()
    .flatten()
    .collect();

    // Bound here, before the command is started, and the whole relay refuses if a bind
    // fails. Two things were wrong with binding inside the thread instead.
    //
    // The first is a race. The thread had to be scheduled, build a runtime and bind, while
    // this function had already gone on to spawn the command -- so a program that asked for
    // its model in its first few milliseconds met `ECONNREFUSED` on a port that was about to
    // open. An engine that cannot reach its model at startup does not sit there retrying; it
    // reports the model as unavailable and stops, which is the failure this module exists to
    // prevent.
    //
    // The second is silence. A bind that failed returned from `bridge` with nothing said and
    // the box ran its command regardless: the engine then spoke to a dead port and failed
    // with something about the model server being unreachable, which is true and names the
    // wrong machine. Failing closed, with the port in the message, is the only version of
    // this an operator can act on.
    let mut bound = Vec::new();
    for (port, socket) in wanted {
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).and_then(|listener| {
            listener.set_nonblocking(true)?;
            Ok(listener)
        });
        match listener {
            Ok(listener) => bound.push((listener, socket)),
            Err(e) => {
                eprintln!(
                    "the sandbox relay could not listen on 127.0.0.1:{port}: {e}. The command \
                     was not started, because it would have had no way to reach {socket}. If \
                     this box has the host's network rather than one of its own -- which \
                     `aether1 code effective` reports -- then something else on this machine \
                     is holding that port."
                );
                return 125;
            }
        }
    }

    if !bound.is_empty() {
        std::thread::Builder::new()
            .name("aether1-net-relay".to_string())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    // The ports are open, so a connection would be accepted by nobody and
                    // hang. Closing them turns that into the refusal it already is.
                    drop(bound);
                    eprintln!("the sandbox relay could not start a runtime for its bridges");
                    return;
                };
                runtime.block_on(async move {
                    let mut listening = Vec::new();
                    for (listener, socket) in bound {
                        listening.push(tokio::spawn(bridge(listener, socket)));
                    }
                    for task in listening {
                        let _ = task.await;
                    }
                });
            })
            .ok();
    }

    match std::process::Command::new(program).args(rest).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("{program} could not be started: {e}");
            127
        }
    }
}

/// The same refusal as `spawn`, from the other side of the wall.
///
/// `--net-relay` is how Aether1 re-enters itself *inside* the box, and the box is
/// bubblewrap's. On Windows there is no box to be inside, so this is only ever reached by
/// someone running the flag by hand -- and the honest answer is the exit status and the
/// reason, not a bridge to a socket this platform cannot open.
#[cfg(not(unix))]
pub fn relay_main(_net_socket: Option<&str>, _model_socket: Option<&str>, _argv: &[String]) -> i32 {
    eprintln!(
        "--net-relay is the sandbox's own half of AETHER1 and there is no sandbox on \
         Windows: the bridges it would open end in unix sockets, which this platform does \
         not have. Nothing was run."
    );
    125
}

/// One already-bound loopback port in front of one unix socket, copying bytes and reading
/// none of them.
///
/// The listener arrives bound rather than binding here, so `relay_main` can refuse before
/// the command exists rather than after it has already failed. See the comment there.
#[cfg(unix)]
async fn bridge(listener: std::net::TcpListener, socket: String) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    loop {
        let Ok((mut inbound, _)) = listener.accept().await else {
            continue;
        };
        let socket = socket.clone();
        tokio::spawn(async move {
            if let Ok(mut outbound) = tokio::net::UnixStream::connect(&socket).await {
                let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether a loopback far end is permitted for the duration of a test. Read by
    /// `super::local_destinations_allowed`, which is a plain `false` outside `cfg(test)`.
    pub(super) static LOCAL_FAR_END: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    /// Lets one test use a server on loopback as the destination the proxy carries to.
    ///
    /// The tests that need this are the ones about *other* things -- that an allowed host is
    /// carried, that a card answered releases a held connection -- and the only far end a
    /// test can bind is on loopback. So they say so, out loud, for as long as they need it,
    /// and the refusal itself is proved by the tests that do not hold one of these
    /// (`a_destination_on_this_machine_is_refused_whatever_the_policy_says` and the
    /// end-to-end `inside_the_sandbox_this_machine_is_not_a_destination`).
    ///
    /// Held alongside `alone()`, so two tests cannot disagree about it at once. Cleared on
    /// drop, including on a panic, so one failing test does not switch the refusal off for
    /// the rest of the run.
    pub(super) struct LocalFarEnd;

    impl LocalFarEnd {
        fn new() -> Self {
            LOCAL_FAR_END.store(true, std::sync::atomic::Ordering::SeqCst);
            LocalFarEnd
        }
    }

    impl Drop for LocalFarEnd {
        fn drop(&mut self) {
            LOCAL_FAR_END.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// A loopback far end, permitted for as long as the returned value is held.
    fn local_far_end() -> LocalFarEnd {
        LocalFarEnd::new()
    }

    #[cfg(unix)]
    #[test]
    fn a_socket_is_this_processes_own_and_closed_to_other_accounts() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("aether1_sock_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("run")).unwrap();
        // Left by a process that is gone, and by one that is not (this one's parent).
        // No process has an id this high: the kernel's ceiling is 4194304.
        let gone = dir.join("run").join("net-proxy-2000000000.sock");
        let alive = dir.join("run").join(format!(
            "net-proxy-{}.sock",
            std::os::unix::process::parent_id()
        ));
        let other = dir.join("run").join("model-2000000000.sock");
        for file in [&gone, &alive, &other] {
            std::fs::write(file, "").unwrap();
        }

        let socket = private_socket(&dir.join("aether1_memory.db"), "net-proxy").unwrap();

        assert_eq!(
            socket,
            dir.join("run")
                .join(format!("net-proxy-{}.sock", std::process::id()))
        );
        let mode = std::fs::metadata(dir.join("run"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        assert!(!gone.exists(), "a dead process's socket is cleared");
        assert!(alive.exists(), "a running process keeps its socket");
        assert!(
            other.exists(),
            "the other door's sockets are not this one's to clear"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_connection_ends_when_both_directions_have_gone_quiet_and_not_before() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let idle = std::time::Duration::from_millis(300);
            let (mut client, proxy_client_side) = tokio::io::duplex(1024);
            let (proxy_server_side, mut server) = tokio::io::duplex(1024);
            let piping = tokio::spawn(pipe(proxy_client_side, proxy_server_side, idle));

            // One direction talks for three times the idle window; the silent direction
            // must not be what ends it.
            let mut got = [0u8; 4];
            for _ in 0..6 {
                tokio::time::sleep(idle / 2).await;
                server.write_all(b"data").await.unwrap();
                client.read_exact(&mut got).await.unwrap();
                assert_eq!(&got, b"data");
            }
            assert!(!piping.is_finished());

            // Then nothing from either side, and it is closed.
            tokio::time::sleep(idle * 3).await;
            piping.await.unwrap();
            assert_eq!(client.read(&mut got).await.unwrap(), 0);
        });
    }

    fn domains(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|d| d.to_string()).collect()
    }

    /// The relay's ports are open before the command is, and a port it cannot have stops
    /// the command rather than being discovered by it.
    ///
    /// The failure this closes was quiet in both directions: the bind happened in a thread
    /// after the command had already been spawned, so an engine that asked for its model
    /// immediately could be refused by a port that was about to open -- and a bind that
    /// never succeeded said nothing at all, leaving the engine to report the operator's
    /// model server as unreachable when the model server was fine.
    ///
    /// Proved by holding the model port and watching the command not run: the file it would
    /// have made is the evidence, because "it exited non-zero" could also mean it ran and
    /// failed.
    #[cfg(unix)]
    #[test]
    fn a_port_the_relay_cannot_have_stops_the_command_rather_than_surprising_it() {
        let witness = std::env::temp_dir().join(format!(
            "aether1_relay_witness_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_file(&witness);

        // Held for the duration, so the relay's own bind cannot succeed.
        let Ok(held) = std::net::TcpListener::bind(("127.0.0.1", crate::code_model::RELAY_PORT))
        else {
            // Something else on this machine has the port; the test cannot say anything
            // honest about a bind it did not cause to fail.
            return;
        };

        let status = relay_main(
            None,
            Some("/nonexistent/model.sock"),
            &[
                "/usr/bin/touch".to_string(),
                witness.to_string_lossy().to_string(),
            ],
        );
        drop(held);

        assert_eq!(
            status, 125,
            "a relay that cannot open its door refuses rather than running the command"
        );
        assert!(
            !witness.exists(),
            "and the command really did not run: {} was made",
            witness.display()
        );
        let _ = std::fs::remove_file(&witness);
    }

    /// With nothing to bridge there is no port to fail on, and the command runs as it always
    /// has -- which is how `code run` works with the network off and no model socket.
    #[cfg(unix)]
    #[test]
    fn a_relay_with_no_bridges_still_runs_what_it_was_given() {
        let status = relay_main(None, None, &["/bin/true".to_string()]);
        assert_eq!(status, 0);
        let status = relay_main(None, None, &["/bin/false".to_string()]);
        assert_eq!(status, 1, "and hands back the command's own status");
    }

    #[test]
    fn a_domain_covers_its_subdomains_and_nothing_that_merely_ends_with_it() {
        let allowed = domains(&["crates.io"]);
        assert!(covers(&allowed, "crates.io"));
        assert!(covers(&allowed, "static.crates.io"));
        assert!(covers(&allowed, "CRATES.IO"));
        // The one that matters: a lookalike registered by somebody else.
        assert!(!covers(&allowed, "crates.io.evil.example"));
        assert!(!covers(&allowed, "notcrates.io"));
        assert!(!covers(&allowed, "evil.example"));
    }

    /// The host is read from where the connection will actually go, not from the part of
    /// the URL that looks most reassuring.
    #[test]
    fn the_request_line_is_read_for_where_it_goes() {
        assert_eq!(
            parse_request_line("CONNECT registry.npmjs.org:443 HTTP/1.1"),
            Some(Target {
                host: "registry.npmjs.org".into(),
                port: 443,
                tunnel: true
            })
        );
        assert_eq!(
            parse_request_line("GET http://crates.io/api/v1/crates HTTP/1.1"),
            Some(Target {
                host: "crates.io".into(),
                port: 80,
                tunnel: false
            })
        );
        // Credentials in the authority are not the host.
        assert_eq!(
            parse_request_line("GET http://crates.io@evil.example/x HTTP/1.1").map(|t| t.host),
            Some("evil.example".into())
        );
        // Anything that is not a proxy request is refused rather than guessed at.
        assert!(parse_request_line("GET /api/v1/crates HTTP/1.1").is_none());
        assert!(parse_request_line("").is_none());
    }

    #[test]
    fn a_project_can_add_a_domain_and_take_one_away() {
        let root = std::env::temp_dir().join(format!("aether1_policy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        assert!(
            covers(&allowed(&root), "crates.io"),
            "the starter list applies"
        );
        assert!(!covers(&allowed(&root), "example.com"));

        allow_domain(&root, "Example.COM.").unwrap();
        assert!(
            covers(&allowed(&root), "example.com"),
            "and is added lowercased"
        );

        // Adding twice does not write it twice.
        allow_domain(&root, "example.com").unwrap();
        let text = std::fs::read_to_string(root.join(POLICY_FILE)).unwrap();
        assert_eq!(text.matches("example.com").count(), 1, "{text}");

        // Deny wins over the starter list, which is the only way to take a default away.
        std::fs::write(
            root.join(POLICY_FILE),
            serde_json::json!({"deny": ["crates.io"]}).to_string(),
        )
        .unwrap();
        assert!(!covers(&allowed(&root), "crates.io"));
    }

    // ------------------------------------------------------------- over a real socket

    /// A database and a workspace wired to each other, as `run` would have them.
    fn wired(name: &str) -> (MemoryDb, PathBuf) {
        let home = std::env::temp_dir().join(format!(
            "aether1_proxy_{name}_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        let project = home.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let db = MemoryDb::open(home.join("aether1_memory.db")).unwrap();
        db.set_setting(
            crate::code_workspace::ROOT_SETTING,
            &serde_json::json!(project.to_string_lossy().to_string()),
        )
        .unwrap();
        (db, project)
    }

    /// Speaks one proxy request over the socket and returns what came back, having first
    /// written whatever `then` says down the tunnel.
    #[cfg(unix)]
    fn ask(socket: &Path, request: &str) -> String {
        use std::io::{Read, Write};
        let mut stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut back = Vec::new();
        let mut chunk = [0u8; 1024];
        // One read is enough: the proxy answers with its status line before anything else.
        if let Ok(n) = stream.read(&mut chunk) {
            back.extend_from_slice(&chunk[..n]);
        }
        String::from_utf8_lossy(&back).to_string()
    }

    /// The proxy over its real socket, refusing and allowing for real -- including carrying
    /// bytes both ways once it has said yes, which is the part an argument list cannot
    /// prove.
    #[cfg(unix)]
    #[test]
    fn the_proxy_refuses_an_unknown_host_and_carries_an_allowed_one() {
        use std::io::{Read, Write};
        // Held against the ask-table tests: a watcher left marked by one of those
        // would have the proxy hold this connection open instead of refusing it.
        let _guard = alone();
        // This test is about refusing an unknown host and carrying a known one, and the only
        // far end it can bind is on loopback. The refusal of a local destination is proved
        // where it belongs, by the two tests that do not hold one of these.
        let _far_end = local_far_end();

        let (db, project) = wired("live");
        let socket = start(&db).expect("the proxy starts").socket;

        // Something for an allowed host to be: a server on loopback that echoes a line.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut client, _)) = server.accept() {
                let mut buf = [0u8; 64];
                if let Ok(n) = client.read(&mut buf) {
                    let _ = client.write_all(&buf[..n]);
                }
            }
        });

        // Refused, because nothing in the starter list covers it.
        let refused = ask(&socket, "CONNECT nowhere.example:443 HTTP/1.1\r\n\r\n");
        assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
        assert!(
            pending(&db).contains(&"nowhere.example".to_string()),
            "and the operator is told what it wanted: {:?}",
            pending(&db)
        );

        // Allowed, once the project says so -- read per connection, so no restart.
        allow_domain(&project, "localhost").unwrap();
        let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .write_all(format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\n").as_bytes())
            .unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut head = [0u8; 39];
        stream.read_exact(&mut head).unwrap();
        let head = String::from_utf8_lossy(&head).to_string();
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");

        // And from here it is a pipe: what goes down comes back from the far end.
        stream.write_all(b"through\n").unwrap();
        let mut back = [0u8; 8];
        stream.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"through\n");
    }

    /// The whole claim of this module, tested the only way it can honestly be tested: run a
    /// real command in a real sandbox with a real network namespace, and see that the
    /// proxy is the only way anything leaves.
    ///
    /// Skipped where the machine cannot do it -- no bubblewrap, no network namespace, or a
    /// test run that has no built binary to re-enter as the relay.
    #[cfg(unix)]
    #[test]
    fn inside_the_sandbox_the_proxy_is_the_only_way_out() {
        // Same reason as the test above: this one asserts a refusal, and a refusal is
        // only immediate while nobody is watching.
        let _guard = alone();
        // The two halves of this test are "the box has no route of its own" and "the proxy
        // carries what the policy allows", and the far end it reaches has to be one a test
        // can bind, which means loopback. That the proxy refuses a local destination in the
        // shipped binary is the next test, which holds no such permission.
        let _far_end = local_far_end();
        use std::io::{Read, Write};

        let sandbox = crate::code_sandbox::detect();
        if !sandbox.can_cut_network() {
            return;
        }
        // The relay is Aether1 itself; under `cargo test` the running binary is the test
        // harness, so the real one has to be found beside it.
        let Some(binary) = std::env::current_exe()
            .ok()
            .and_then(|exe| crate::code_sandbox::built_binary_for_harness(&exe))
        else {
            return;
        };
        let Some(python) = crate::paths::find_installed_binary(&["python3"]) else {
            return;
        };
        // The relay is that binary; `command` finds it the same way, through current_exe.
        let _ = &binary;

        let (db, project) = wired("e2e");
        let proxy = start(&db).expect("the proxy starts").socket;

        // A server on the host, which the sandbox has no route to reach directly.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            while let Ok((mut client, _)) = server.accept() {
                let mut buf = [0u8; 256];
                if let Ok(n) = client.read(&mut buf) {
                    let _ = n;
                    let _ =
                        client.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nREACHED");
                }
            }
        });

        // Run a command in the box that tries the host directly, then through the proxy.
        let script = format!(
            "import socket,urllib.request,os\n\
             try:\n\
             \x20 socket.create_connection(('127.0.0.1',{port}),timeout=3)\n\
             \x20 print('DIRECT'+'-OK')\n\
             except OSError:\n\
             \x20 print('DIRECT'+'-BLOCKED')\n\
             print('PROXY_ENV='+os.environ.get('HTTPS_PROXY','none'))\n\
             try:\n\
             \x20 print('VIA'+'-'+urllib.request.urlopen('http://localhost:{port}/', \
             timeout=5).read().decode())\n\
             except Exception as e:\n\
             \x20 print('VIA'+'-FAILED:'+type(e).__name__)\n"
        );
        let net = crate::code_sandbox::Net::Proxied {
            socket: proxy.clone(),
        };
        let run = |allowed: bool| {
            if allowed {
                allow_domain(&project, "localhost").unwrap();
            }
            // Not wrapped here: `command` puts the relay in front of whatever it is given,
            // which is the path a real `run` takes and therefore the one worth testing.
            let out = crate::code_sandbox::command(
                &sandbox,
                &python.to_string_lossy(),
                &["-c".to_string(), script.clone()],
                &project,
                &project,
                &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::Proxied {
                    socket: proxy.clone(),
                }),
                &crate::code_sandbox::Access::project_only(),
            )
            .output()
            .expect("the sandbox runs");
            String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr)
        };
        let _ = &net;

        // Before the domain is allowed: no route at all, and the proxy says no.
        let refused = run(false);
        assert!(
            refused.contains("DIRECT-BLOCKED"),
            "the box must have no route of its own: {refused}"
        );
        assert!(
            !refused.contains("VIA-REACHED"),
            "and the proxy must refuse an unallowed host: {refused}"
        );

        // After: the same command gets through, and only through the proxy.
        let allowed = run(true);
        assert!(
            allowed.contains("DIRECT-BLOCKED"),
            "still no route of its own: {allowed}"
        );
        assert!(
            allowed.contains("VIA-REACHED"),
            "but the allowed host is reachable through the proxy: {allowed}"
        );
    }

    /// The other half of the claim, and the one this machine is the subject of: the box's one
    /// door out does not open onto the machine it is running on.
    ///
    /// This is the finding, driven. What answers on loopback is `aether1 --serve`, whose
    /// `/api/settings` takes a request with no `Origin` header and whose allowlist contains
    /// `code_run_unconfined` -- so a command in the box that could reach loopback could turn
    /// the box off. The route was: ask for a host, have the operator allow it from the card
    /// (or name it `127.0.0.1.nip.io`, which reads as an ordinary domain), then post.
    ///
    /// Held without a `local_far_end`, deliberately: this is the shipped behaviour.
    ///
    /// The server it stands up answers `REACHED`, so a pass here cannot be the far end
    /// failing to exist -- the same command with the permission granted is the test above,
    /// and that one does reach it.
    #[cfg(unix)]
    #[test]
    fn inside_the_sandbox_this_machine_is_not_a_destination() {
        let _guard = alone();
        use std::io::{Read, Write};

        let sandbox = crate::code_sandbox::detect();
        let skip = |why: &str| eprintln!("SKIPPED inside_the_sandbox_this_machine...: {why}");
        if !sandbox.can_cut_network() {
            skip(&format!(
                "no network namespace -- {}",
                sandbox.description()
            ));
            return;
        }
        if std::env::current_exe()
            .ok()
            .and_then(|exe| crate::code_sandbox::built_binary_for_harness(&exe))
            .is_none()
        {
            skip("no built binary beside the harness to re-enter as the relay");
            return;
        }
        let Some(python) = crate::paths::find_installed_binary(&["python3"]) else {
            skip("no python3");
            return;
        };

        let (db, project) = wired("local-e2e");
        let proxy = start(&db).expect("the proxy starts").socket;

        // A real server on loopback, so a refusal cannot be mistaken for nothing listening.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            while let Ok((mut client, _)) = server.accept() {
                let mut buf = [0u8; 256];
                if client.read(&mut buf).is_ok() {
                    let _ =
                        client.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nREACHED");
                }
            }
        });

        // The policy is asked to name this machine, by name and by literal. Both are refused
        // when the policy is *written*, so the operator is never offered a row that cannot be
        // honoured. A public name that answers with a loopback address -- `127.0.0.1.nip.io`,
        // `localtest.me` -- cannot be caught here and is not meant to be: it is an ordinary
        // domain by name, and the connection below is what refuses it.
        for host in ["localhost", "127.0.0.1"] {
            let refused = allow_domain(&project, host)
                .expect_err(&format!("{host:?} must not be writable into a policy"));
            assert!(
                refused.contains("this machine"),
                "and refused as what it is, not as a malformed domain: {refused}"
            );
        }

        // And refused at the connection, which is the guard that actually holds: the policy
        // starter list is in force and the proxy is asked for loopback directly.
        let script = format!(
            "import urllib.request,os\n\
             print('PROXY_ENV='+os.environ.get('HTTPS_PROXY','none'))\n\
             for host in ('localhost','127.0.0.1'):\n\
             \x20 try:\n\
             \x20  body=urllib.request.urlopen('http://%s:{port}/'%host, timeout=5)\\\n\
             .read().decode()\n\
             \x20  print('VIA'+'-'+host+'-'+body)\n\
             \x20 except Exception as e:\n\
             \x20  print('VIA'+'-'+host+'-FAILED:'+type(e).__name__)\n"
        );
        let out = crate::code_sandbox::command(
            &sandbox,
            &python.to_string_lossy(),
            &["-c".to_string(), script],
            &project,
            &project,
            &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::Proxied {
                socket: proxy.clone(),
            }),
            &crate::code_sandbox::Access::project_only(),
        )
        .output()
        .expect("the sandbox runs");
        let said = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);

        assert!(
            said.contains("PROXY_ENV=http://127.0.0.1:"),
            "the box really was pointed at the relay: {said}"
        );
        assert!(
            !said.contains("REACHED"),
            "nothing on this machine may be reached through the box's one door: {said}"
        );

        // And the operator can see what was refused, and why, rather than reading a timeout.
        let log = denied(&db);
        assert!(
            log.iter()
                .any(|row| row["why"].as_str() == Some(LOCAL_DESTINATION)),
            "the refusal is recorded as what it was: {log:?}"
        );
    }

    /// The decision on its own, which the end-to-end test can only reach one way round.
    #[test]
    fn a_destination_on_this_machine_is_refused_whatever_the_policy_says() {
        // Held because the decision reads `local_destinations_allowed`, which the far-end
        // tests set for their duration. Without this, one of them running alongside would
        // turn this test's refusals into passes.
        let _guard = alone();
        let address = |s: &str| s.parse::<std::net::SocketAddr>().unwrap();

        // Public: through, and the addresses come back in the order they were given, because
        // that order is the resolver's own preference.
        let public = vec![address("93.184.216.34:443"), address("[2606:2800::1]:443")];
        assert_eq!(
            public_destinations("example.com", public.clone()).unwrap(),
            public
        );

        for (what, addresses) in [
            ("loopback", vec![address("127.0.0.1:8378")]),
            (
                "the resolver's own loopback",
                vec![address("127.0.0.53:80")],
            ),
            ("IPv6 loopback", vec![address("[::1]:8378")]),
            // `::ffff:127.0.0.1` is loopback with a different spelling and connects to the
            // same place.
            (
                "a v4-mapped v6 loopback",
                vec![address("[::ffff:127.0.0.1]:80")],
            ),
            ("a LAN address", vec![address("192.168.1.9:80")]),
            ("link-local", vec![address("169.254.169.254:80")]),
            ("unspecified", vec![address("0.0.0.0:80")]),
            // The one that matters most, and the reason this refuses on *any* rather than on
            // all: a name answering with both is how a rebinding attack is spelled, and
            // picking the public one would leave the next lookup free to land on the other.
            (
                "a public address with a local one beside it",
                vec![address("93.184.216.34:443"), address("127.0.0.1:443")],
            ),
        ] {
            let refused = public_destinations("wherever.example", addresses)
                .expect_err(&format!("{what} must be refused"));
            assert!(
                refused.contains(LOCAL_DESTINATION),
                "{what} refused for the right reason, got: {refused}"
            );
        }

        // A name that did not resolve is not this decision's to refuse: unreachable is the
        // caller's 502, and saying "it is on this machine" about it would be a lie.
        assert!(public_destinations("nowhere.example", Vec::new()).is_ok());
    }

    /// What a policy may not be made to hold, before anything is resolved.
    #[test]
    fn this_machine_is_not_a_host_a_policy_can_name() {
        for local in [
            "localhost",
            "LocalHost.",
            " app.localhost ",
            "127.0.0.1",
            "0.0.0.0",
            "10.1.2.3",
            "172.31.255.1",
            "192.168.0.1",
            "169.254.1.1",
            "nas.local",
        ] {
            assert!(is_local_host_name(local), "{local:?} is this machine");
        }
        for remote in [
            "crates.io",
            "api.github.com",
            // The lookalikes. Neither is local *by name* -- which is exactly why the
            // connection has to ask again about the address, and does.
            "127.0.0.1.nip.io",
            "localtest.me",
            "notlocalhost",
            "8.8.8.8",
            "93.184.216.34",
        ] {
            assert!(!is_local_host_name(remote), "{remote:?} is not, by name");
        }
    }

    /// Serialises every test that touches the ask table or the live proxy.
    ///
    /// The table is process-wide, as it has to be -- the proxy thread and whatever is
    /// drawing cards are not in the same call stack. Under `cargo test` that makes it
    /// shared mutable state between tests running in parallel, and the specific accident
    /// worth preventing is a test marking a watcher and leaving it marked: the next test
    /// to speak to the proxy would then be held for ASK_TIMEOUT waiting for an operator
    /// who was never there.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        let guard = LOCK
            .get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        reset_asks();
        guard
    }

    /// A URL pasted where a host belongs is the common mistake, and each shape of it is
    /// named rather than lumped into "invalid" -- the operator has to be able to see what
    /// to delete.
    #[test]
    fn a_domain_is_a_host_and_not_a_url() {
        // `domain_name` refuses local names only while local destinations are not permitted,
        // so this test and a far-end test cannot be in flight at the same time.
        let _guard = alone();
        assert_eq!(domain_name(" Crates.IO. ").unwrap(), "crates.io");
        for (bad, says) in [
            ("https://crates.io", "URL"),
            ("crates.io/api", "path"),
            ("crates.io:443", "port"),
            ("", "needed"),
            ("not a domain", "not a domain name"),
            ("registry", "no dot"),
            // This machine, however it is spelled. `localhost` was the one bare name this
            // used to accept; a policy may not name it at all now, because the proxy refuses
            // the connection anyway and a row that cannot be honoured is worse than no row.
            // A literal with a colon in it (`[::1]`) is refused a step earlier, for having a
            // port in it, which is why none is here.
            ("localhost", "this machine"),
            ("LOCALHOST.", "this machine"),
            ("app.localhost", "this machine"),
            ("127.0.0.1", "this machine"),
            // The resolver's own address, which is loopback under a number people do not
            // recognise as one.
            ("127.0.0.53", "this machine"),
            ("0.0.0.0", "this machine"),
            ("10.0.0.5", "this machine"),
            ("192.168.1.9", "this machine"),
            ("172.16.3.4", "this machine"),
            ("169.254.1.1", "this machine"),
            ("nas.local", "this machine"),
        ] {
            let refused = domain_name(bad).expect_err(&format!("{bad:?} is not a domain"));
            assert!(
                refused.contains(says),
                "{bad:?} should be refused for the reason it was refused for, got: {refused}"
            );
        }
    }

    /// The one that was a bug waiting to happen. `deny` wins over `allow` when the policy
    /// is read, so putting back a starter domain the operator had taken away has to clear
    /// the `deny` row -- otherwise the Settings page writes a row that changes nothing and
    /// reports success.
    #[test]
    fn a_starter_domain_can_be_taken_away_and_put_back() {
        let root = std::env::temp_dir().join(format!(
            "aether1_policy_back_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        assert!(
            covers(&allowed(&root), "crates.io"),
            "the starter list applies"
        );

        forget_domain(&root, "crates.io").unwrap();
        assert!(
            !covers(&allowed(&root), "crates.io"),
            "a starter domain is taken away by a deny row, since it is in no allow row"
        );
        assert_eq!(policy_lists(&root).1, vec!["crates.io".to_string()]);

        allow_domain(&root, "crates.io").unwrap();
        assert!(
            covers(&allowed(&root), "crates.io"),
            "and putting it back has to clear that deny row, or it changes nothing"
        );
        assert!(policy_lists(&root).1.is_empty(), "the deny row is gone");

        // And the other direction, for a domain that was never a starter.
        allow_domain(&root, "registry.yarnpkg.com").unwrap();
        assert_eq!(
            policy_lists(&root).0,
            vec!["crates.io".to_string(), "registry.yarnpkg.com".to_string()]
        );
        forget_domain(&root, "registry.yarnpkg.com").unwrap();
        assert!(!covers(&allowed(&root), "registry.yarnpkg.com"));

        let _ = std::fs::remove_dir_all(&root);
    }

    /// With nobody watching, an unlisted host is refused at once rather than held for
    /// ninety seconds. This is the gate the CLI, `--serve` with nobody logged in, and this
    /// test suite all rely on, and it is the fail-closed direction: no operator means no,
    /// not maybe.
    #[test]
    fn with_no_window_open_nobody_is_asked() {
        let _guard = alone();
        let started = Instant::now();
        let answer = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(ask_operator("nowhere.example", 443));
        assert_eq!(answer, None, "no watcher means no question");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "and it must refuse at once, not wait out the timeout"
        );
        assert!(
            open_asks().is_empty(),
            "and leave no card behind for a window that may open later"
        );
    }

    /// The whole of the card's mechanism, with the proxy's own waiting loop in it: a host
    /// that is not on the list raises one question, the answer releases the connection,
    /// and `once` writes nothing.
    #[test]
    fn a_watched_question_waits_for_an_answer_and_once_writes_nothing() {
        let _guard = alone();
        let root = std::env::temp_dir().join(format!(
            "aether1_policy_ask_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        note_watcher();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();

        // Two connections to the same host at once. They must share one card: a `cargo
        // fetch` opens several, and a stack of identical questions is a card nobody reads.
        let first = runtime.spawn(ask_operator("unlisted.example", 443));
        let second = runtime.spawn(ask_operator("unlisted.example", 443));

        let card = runtime.block_on(async {
            for _ in 0..50 {
                let open = open_asks();
                if open.first().is_some_and(|ask| ask.waiting == 2) {
                    return open;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            open_asks()
        });
        assert_eq!(card.len(), 1, "two connections, one question: {card:?}");
        assert_eq!(card[0].host, "unlisted.example");
        assert_eq!(card[0].waiting, 2, "and the card says how many are waiting");

        assert_eq!(
            settle(&card[0].id, Decision::Once).as_deref(),
            Some("unlisted.example")
        );
        let (a, b) = runtime.block_on(async { (first.await.unwrap(), second.await.unwrap()) });
        assert_eq!(a, Some(Decision::Once), "both waiters get the answer");
        assert_eq!(b, Some(Decision::Once));

        // `once` means once. Nothing was written, and the question is gone -- so the next
        // connection raises a new one rather than finding this answer lying around.
        assert!(
            !covers(&allowed(&root), "unlisted.example"),
            "allow once writes no policy row"
        );
        assert!(open_asks().is_empty(), "and the card is off the screen");
        assert_eq!(
            settle(&card[0].id, Decision::Once),
            None,
            "answering it twice does nothing"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A card the operator never answers is a refusal, and it says that rather than
    /// claiming the policy refused it -- the two send you to different places.
    #[test]
    fn an_unanswered_card_says_so_and_a_missing_one_says_something_else() {
        let unanswered = unanswered_response("example.com", true);
        assert!(unanswered.starts_with("HTTP/1.1 403"));
        assert!(unanswered.contains("was not answered"));

        let unwatched = unanswered_response("example.com", false);
        assert!(unwatched.contains("no Aether1 window"));
        assert!(
            unwatched.contains("aether1 code net-allow example.com"),
            "with no HUD, the command is the only way through, so it is the thing said"
        );
    }

    #[test]
    fn a_decision_survives_the_round_trip_through_the_wire() {
        for decision in [Decision::Once, Decision::Project, Decision::Deny] {
            assert_eq!(Decision::from_key(decision.key()), Some(decision));
        }
        assert_eq!(Decision::from_key("PROJECT"), Some(Decision::Project));
        assert_eq!(Decision::from_key("always"), None);
    }

    /// The refusal log is what the Settings page shows when an operator arrives asking
    /// "something could not be reached, what was it". It keeps why, not just what.
    #[test]
    fn refusals_are_kept_with_the_reason_and_capped() {
        let (db, _project) = wired("denied");
        remember_denied(&db, "one.example", "refused");
        remember_denied(&db, "two.example", "unanswered");
        let log = denied(&db);
        assert_eq!(log.len(), 2);
        assert_eq!(log[0]["host"], "one.example");
        assert_eq!(log[1]["why"], "unanswered");

        for i in 0..30 {
            remember_denied(&db, &format!("host{i}.example"), "refused");
        }
        let log = denied(&db);
        assert_eq!(
            log.len(),
            20,
            "capped, so it is not a row that grows forever"
        );
        assert_eq!(log[19]["host"], "host29.example", "newest last");

        clear_denied(&db);
        assert!(denied(&db).is_empty());
    }

    /// The flow the card exists for, over the proxy's real socket: a command asks for a
    /// host that is not on the list, the connection is *held* instead of refused, a
    /// question appears, answering it writes the policy and lets the connection through.
    ///
    /// Worth having as well as the unit test above because the thing being proved is that
    /// `handle` consults the operator at all -- the waiting loop can be correct while the
    /// proxy still refuses before reaching it.
    #[cfg(unix)]
    #[test]
    fn a_card_answered_lets_the_held_connection_through() {
        use std::io::{Read, Write};

        let _guard = alone();
        // What is being proved is that answering a card releases a held connection; the far
        // end only has to exist, and on loopback is the only place a test can put one.
        let _far_end = local_far_end();
        let (db, project) = wired("card");
        let socket = start(&db).expect("the proxy starts").socket;

        // Something real on the other side, so "through" means bytes arrived rather than
        // just a status line.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            while let Ok((mut client, _)) = server.accept() {
                let mut buf = [0u8; 256];
                if client.read(&mut buf).is_ok() {
                    let _ =
                        client.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nREACHED");
                }
            }
        });

        note_watcher();
        let request = format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\n");
        let talking = {
            let socket = socket.clone();
            std::thread::spawn(move || {
                let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
                stream.write_all(request.as_bytes()).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(20)))
                    .unwrap();
                let mut back = Vec::new();
                let mut chunk = [0u8; 1024];
                if let Ok(n) = stream.read(&mut chunk) {
                    back.extend_from_slice(&chunk[..n]);
                }
                // Past the tunnel's own reply, the real exchange.
                if back.starts_with(b"HTTP/1.1 200 Connection Established") {
                    let _ = stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
                    if let Ok(n) = stream.read(&mut chunk) {
                        back.extend_from_slice(&chunk[..n]);
                    }
                }
                String::from_utf8_lossy(&back).to_string()
            })
        };

        // The question, which must appear rather than the connection being refused.
        let mut card = None;
        for _ in 0..100 {
            if let Some(ask) = open_asks().into_iter().next() {
                card = Some(ask);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let card = card.expect("an unlisted host with a window open raises a question");
        assert_eq!(card.host, "localhost");
        assert_eq!(card.port, port);

        // The order the real decision path uses, and the reason `code_net_decide` is one
        // function: the policy is written first, the waiters are released second. The
        // other way round, a released connection could re-read the policy and not find
        // the domain in it yet.
        allow_domain(&project, "localhost").unwrap();
        assert_eq!(
            settle(&card.id, Decision::Project).as_deref(),
            Some("localhost")
        );

        let spoken = talking.join().expect("the connection was answered");
        assert!(
            spoken.contains("200 Connection Established"),
            "the held connection goes through once the card is answered: {spoken}"
        );
        assert!(
            spoken.contains("REACHED"),
            "and carries bytes both ways afterwards: {spoken}"
        );
        assert!(
            covers(&allowed(&project), "localhost"),
            "allow-for-project wrote the row, so nothing asks again"
        );
    }

    /// And the other answer: refusing says no, says why in a way a build log can be read
    /// for, and records it where the Settings page looks.
    #[cfg(unix)]
    #[test]
    fn a_card_refused_refuses_the_held_connection() {
        use std::io::{Read, Write};

        let _guard = alone();
        let (db, _project) = wired("refuse");
        let socket = start(&db).expect("the proxy starts").socket;

        note_watcher();
        let talking = {
            let socket = socket.clone();
            std::thread::spawn(move || {
                let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
                stream
                    .write_all(b"CONNECT nowhere.example:443 HTTP/1.1\r\n\r\n")
                    .unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(20)))
                    .unwrap();
                let mut back = Vec::new();
                let mut chunk = [0u8; 2048];
                if let Ok(n) = stream.read(&mut chunk) {
                    back.extend_from_slice(&chunk[..n]);
                }
                String::from_utf8_lossy(&back).to_string()
            })
        };

        let mut card = None;
        for _ in 0..100 {
            if let Some(ask) = open_asks().into_iter().next() {
                card = Some(ask);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let card = card.expect("the question is raised");
        assert_eq!(
            settle(&card.id, Decision::Deny).as_deref(),
            Some("nowhere.example")
        );

        let spoken = talking.join().expect("the connection was answered");
        assert!(spoken.starts_with("HTTP/1.1 403"), "refused: {spoken}");
        assert!(
            spoken.contains("nowhere.example"),
            "and names the host, so a build log says which one: {spoken}"
        );

        let log = denied(&db);
        assert!(
            log.iter()
                .any(|entry| entry["host"] == "nowhere.example" && entry["why"] == "refused"),
            "and it is recorded where the Settings page looks: {log:?}"
        );
    }

    /// The whole chain, with a real command in a real sandbox: a build tool reaches for a
    /// host that is not on the list, the card appears, something answers it, and the
    /// command's own fetch succeeds.
    ///
    /// This is the one that proves the feature rather than its parts. The tests above hold
    /// either end of it -- the proxy's socket, and the sandbox -- but the claim being made
    /// to an operator is that *their build* carries on after they click, and nothing short
    /// of running one says that.
    ///
    /// Skipped, loudly, where the machine cannot do it: no bubblewrap, no network
    /// namespace, no python, or a test run with no built binary to re-enter as the relay.
    #[cfg(unix)]
    #[test]
    fn a_real_command_in_the_sandbox_is_released_by_answering_the_card() {
        use std::io::{Read, Write};

        let _guard = alone();
        // The claim is that a real build carries on after the operator clicks. The far end
        // is incidental to that, and on loopback is the only place a test can put one.
        let _far_end = local_far_end();
        let sandbox = crate::code_sandbox::detect();
        let skip = |why: &str| eprintln!("SKIPPED a_real_command_in_the_sandbox...: {why}");
        if !sandbox.can_cut_network() {
            skip(&format!(
                "no network namespace -- {}",
                sandbox.description()
            ));
            return;
        }
        if std::env::current_exe()
            .ok()
            .and_then(|exe| crate::code_sandbox::built_binary_for_harness(&exe))
            .is_none()
        {
            skip("no built aether1 binary beside the harness to act as the relay");
            return;
        }
        let Some(python) = crate::paths::find_installed_binary(&["python3"]) else {
            skip("no python3");
            return;
        };

        let (db, project) = wired("chain");
        let proxy = start(&db).expect("the proxy starts").socket;

        // The host the command will reach for. `localhost` is not on the starter list, so
        // it is exactly the unlisted-host case, and a listener here makes "through" mean
        // bytes arrived.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            while let Ok((mut client, _)) = server.accept() {
                let mut buf = [0u8; 512];
                if client.read(&mut buf).is_ok() {
                    let _ =
                        client.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nFETCHED");
                }
            }
        });

        // Whatever draws the cards, standing in for the HUD: it marks itself present, waits
        // for a question, and allows the domain for the project -- the same order
        // `commands::code_net_decide` uses, policy first and release second.
        let watcher = {
            let project = project.clone();
            std::thread::spawn(move || {
                for _ in 0..200 {
                    note_watcher();
                    if let Some(ask) = open_asks().into_iter().next() {
                        allow_domain(&project, &ask.host).expect("the policy is written");
                        settle(&ask.id, Decision::Project);
                        return Some(ask.host);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                None
            })
        };

        // Markers assembled at runtime: `run`'s report echoes the argv, so a marker spelled
        // out in the script would be found in the output whether or not anything happened.
        let script = format!(
            "import urllib.request\n\
             try:\n\
             \x20 body=urllib.request.urlopen('http://localhost:{port}/',timeout=30).read().decode()\n\
             \x20 print('VIA'+'-'+body)\n\
             except Exception as e:\n\
             \x20 print('VIA'+'-FAILED:'+type(e).__name__+':'+str(e))\n"
        );
        let out = crate::code_sandbox::command(
            &sandbox,
            &python.to_string_lossy(),
            &["-c".to_string(), script],
            &project,
            &project,
            &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::Proxied {
                socket: proxy.clone(),
            }),
            &crate::code_sandbox::Access::project_only(),
        )
        .output()
        .expect("the sandbox runs");
        let spoken = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);

        let asked = watcher.join().expect("the watcher thread finished");
        assert_eq!(
            asked.as_deref(),
            Some("localhost"),
            "a command reaching an unlisted host must raise a card: {spoken}"
        );
        assert!(
            spoken.contains("VIA-FETCHED"),
            "and answering it must let the command's own fetch finish: {spoken}"
        );
        assert!(
            covers(&allowed(&project), "localhost"),
            "allow-for-project wrote the row, so the next run does not ask"
        );
    }

    #[test]
    fn a_refusal_says_the_one_command_that_fixes_it() {
        let response = refusal_response("example.com");
        assert!(response.starts_with("HTTP/1.1 403"));
        assert!(response.contains("aether1 code net-allow example.com"));
    }
}

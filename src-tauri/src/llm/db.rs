// Persistent memory/settings store, ported from backend/memory_db.py. Points at the same
// SQLite file (backend/aether1_memory.db) and the same schema, so the Rust and Python
// engines can run side by side against one shared source of truth -- no data migration,
// no divergent state. Structs (Message, MemoryEntry) replace Python's List[Dict] returns.
//
// Matches memory_db.py's own connection pattern of opening a fresh connection per call
// rather than holding one open across the app's lifetime -- SQLite handles that fine at
// this traffic level, and it sidesteps any Send/Sync ceremony around a shared handle.

use crate::members::{self, AgeGroup, Authority, Member};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::path::{Path, PathBuf};

// The one type this store borrows from elsewhere in `llm`, rather than mirroring in a
// struct of its own. A second struct with the same seven fields would be two definitions of
// one row, and the way that goes wrong is silent: a field added to the reading and not to
// the row is a figure that is parsed, carried, and then quietly dropped on the way to disk.
use super::ledger::{Reading, Stored};

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub sender: String,
    pub text: String,
    pub timestamp: String,
    /// Which mode this turn was taken in, when the surface that stored it said -- `chat`,
    /// `code`, or `None` for every row written before a transcript could be shared between
    /// two of them. Read from `messages.metadata`; see `crate::turn_mode` for why it is a
    /// blob in a column that was already there, and why `None` means "not said" rather than
    /// defaulting to either answer.
    pub mode: Option<String>,
}

/// One recorded model call for the Request Inspector, scrubbed of secrets.
#[derive(Debug, Clone, Serialize)]
pub struct ModelRequestRecord {
    pub id: i64,
    pub ts: String,
    pub session_id: String,
    pub provider: String,
    pub model: String,
    pub system_prompt: String,
    pub messages_json: String,
    pub tools_count: usize,
    pub response_text: String,
    pub reasoning_text: String,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub duration_ms: u64,
    pub error: Option<String>,
}

/// A question that was asked, had tools run for it, and was never answered. See
/// `MemoryDb::interrupted_turn`.
#[derive(Debug, Clone)]
pub struct InterruptedTurn {
    pub asked: String,
    pub asked_at: String,
    /// What the log holds for it, oldest first: finished, failed, or started and never
    /// finished -- that last one is a tool the crash caught in the middle.
    pub steps: Vec<ActionRecord>,
}

/// One conversation, as the history list sees it. The list is derived from the messages
/// table rather than kept as its own bookkeeping, so a session that exists only because
/// something was said in it -- including the original hard-coded "default" -- shows up
/// without a migration dance, and a row can never go stale against its own transcript.
///
/// `title` is the operator's own name for the conversation when they set one, and the
/// opening line of it when they haven't. Nothing here is written by the model.
/// One thing the house-rule check found, for the owner (`moderation`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HouseholdFlag {
    pub id: i64,
    pub member_id: String,
    pub at: String,
    /// `broke_rule` for a message that broke a house rule, `unchecked` for messages held
    /// because no local model could check them.
    pub kind: String,
    pub rule: String,
    pub line: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    /// True when `title` is the operator's, false when it's the fallback first line.
    pub named: bool,
    pub messages: u32,
    pub started: String,
    pub last: String,
}

/// Where an action stands. Every tool call the companion makes gets a row in action_log,
/// so this is also the record of what it did on the operator's behalf -- the thing the
/// memory browser and the undo path in later steps both read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionStatus {
    /// A mutating call waiting for the operator to approve it.
    Proposed,
    /// Approved and running now. A proposal is moved here in one statement before its tool
    /// is called, so two approvals arriving together cannot both run it -- see
    /// `MemoryDb::claim_proposal`. A row left here was started and never finished, which
    /// is what a crash in the middle of a tool looks like.
    Running,
    /// Ran, and the result is recorded.
    Executed,
    /// Ran and failed; `result` carries the error.
    Failed,
    /// The operator declined it.
    Rejected,
    /// Executed and then reversed.
    Undone,
}

impl ActionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ActionStatus::Proposed => "proposed",
            ActionStatus::Running => "running",
            ActionStatus::Executed => "executed",
            ActionStatus::Failed => "failed",
            ActionStatus::Rejected => "rejected",
            ActionStatus::Undone => "undone",
        }
    }

    fn from_str(raw: &str) -> ActionStatus {
        match raw {
            "running" => ActionStatus::Running,
            "executed" => ActionStatus::Executed,
            "failed" => ActionStatus::Failed,
            "rejected" => ActionStatus::Rejected,
            "undone" => ActionStatus::Undone,
            _ => ActionStatus::Proposed,
        }
    }
}

/// What one model has been measured doing on this machine.
///
/// The scoreboard's row. Every number here is derived from replies the provider reported
/// counts and a generation time for; nothing in it is estimated, which is why a model the
/// operator has only talked to through a server that reports nothing never appears at all.
#[derive(Debug, Clone, Serialize)]
pub struct ModelBenchmark {
    pub provider: String,
    pub model: String,
    /// How many replies this average is built from. Shown, because three samples and three
    /// hundred are different levels of confidence in the same number.
    pub samples: u64,
    pub completion_tokens: u64,
    /// Total tokens divided by total generation time -- see `record_benchmark` for why it
    /// is weighted that way rather than being the mean of the per-reply rates.
    pub average_tps: f64,
    /// Mean seconds from the question being sent to the answer being finished. `None`
    /// where nothing was recorded -- rows written before the column existed, and rows
    /// whose wall clock was not usable.
    ///
    /// **This is the number somebody choosing a model is actually asking for**, and it is
    /// not implied by the rate. A model generating at 116 tok/s that writes two thousand
    /// tokens of reasoning before answering takes seventeen seconds; one generating at 43
    /// that writes twenty-five takes one. Both are on this board and the rate puts them in
    /// the wrong order.
    pub average_wall_secs: Option<f64>,
    /// Mean completion tokens per reply -- the overthink tax, and the reason the two
    /// numbers above disagree. Derived from counts the board already kept.
    pub tokens_per_reply: f64,
    /// The best single reading, which is roughly what the model does once it is warm and
    /// the machine is otherwise idle.
    pub best_tps: f64,
    pub last_tps: f64,
    pub last_used: String,
}

/// The counted shape of everything ever said in this install, for the Profile pane.
///
/// Counted from the messages table each time it is asked for rather than kept as running
/// totals: there is no separate bookkeeping to drift, and deleting a conversation takes its
/// messages out of the numbers the same moment it takes them out of the history list.
#[derive(Debug, Clone, Serialize)]
pub struct UsageTotals {
    pub conversations: u32,
    pub messages: u32,
    /// Lines the operator typed (`sender` is "user"); the rest came back from the model.
    pub sent: u32,
    pub received: u32,
    /// The local date of the first message, or None on an install nothing has been said in.
    pub first_day: Option<String>,
    /// The longest single conversation, in messages.
    pub longest_chat: u32,
}

/// How many messages fell on one local day. Only days with something on them are returned.
#[derive(Debug, Clone, Serialize)]
pub struct DayCount {
    /// `YYYY-MM-DD`, in local time -- the same day boundary the operator lived through.
    pub day: String,
    pub messages: u32,
}

/// One row of the action log.
#[derive(Debug, Clone, Serialize)]
pub struct ActionRecord {
    pub id: i64,
    pub timestamp: String,
    pub tool: String,
    /// The arguments the tool was called with, as JSON.
    pub args: JsonValue,
    pub mutating: bool,
    pub status: ActionStatus,
    /// Output on success, the error on failure, None while still proposed.
    pub result: Option<String>,
    /// Whatever the tool needs to reverse itself, as JSON -- the previous contents of a
    /// file it overwrote, the setting it replaced. None when the action can't be undone.
    pub undo: Option<JsonValue>,
    /// One line describing what this action does, in the tool's own words -- what an
    /// approval card shows. Filled in when the record is read back, since it comes from
    /// the tool rather than from the row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// Whether "stop asking about this tool" is on offer for this one. Filled in with the
    /// preview, from the tool rather than the row, so an approval card doesn't show a
    /// checkbox the consent layer would refuse. None when the tool is no longer known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub always_allowable: Option<bool>,
    /// The conversation this was proposed in, so an approved action's output can be handed
    /// back to the model that asked for it. None when it was not proposed inside a chat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Who let this run: "operator" for an explicit approval, "always-allow" for one the
    /// operator had pre-approved for this tool, "automatic" for a read-only call that
    /// needed no approval at all. None while a proposal is still waiting.
    pub approved_by: Option<String>,
    /// How the answer reached the machine: `pressed` (a trusted click in the desktop
    /// window), `window` (the desktop window, but not from a press -- something in the page
    /// called it), `api` (over HTTP: the browser HUD, a paired device, or any program
    /// holding this machine's key), or `rule` (nobody answered; a standing pre-approval
    /// covered it). None on a proposal still waiting, and on every row written before the
    /// column existed -- which reads as "not recorded", never as a press.
    ///
    /// Kept apart from `approved_by` because they are different facts. `approved_by` is
    /// who, and on loopback every caller is the owner, so it cannot tell a finger from a
    /// `curl`. This can.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_via: Option<String>,
    /// Why this needed asking about, when the answer is not simply "it changes something".
    /// An out-of-domain read carries the persona and the field it falls outside, so the
    /// approval card can say what is unusual about the request and the log can still answer
    /// "why did it read that?" a week later. None for a mutating proposal, whose reason is
    /// the tool itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryEntry {
    pub key: String,
    pub value: String,
    pub category: String,
}

/// The name a conversation gets when the operator hasn't given it one: its opening line,
/// squeezed onto a single row. Truncation counts characters rather than bytes, because a
/// byte slice through a multi-byte character would panic, and the first thing anyone says
/// to their companion is exactly the sort of line that carries an emoji or an accent.
fn summarise(first_line: &str) -> String {
    const MAX_CHARS: usize = 48;
    let flat: String = first_line.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return "New conversation".to_string();
    }
    if flat.chars().count() <= MAX_CHARS {
        return flat;
    }
    let mut out: String = flat.chars().take(MAX_CHARS).collect();
    out.push('\u{2026}');
    out
}

#[derive(Clone)]
pub struct MemoryDb {
    db_path: PathBuf,
}

impl MemoryDb {
    /// `db_path` must be a real file path, not the special SQLite string ":memory:" --
    /// every method here opens its own fresh connection (see `connect`), and SQLite
    /// destroys a ":memory:" database the moment its one connection closes, so it would
    /// silently lose every write instead of erroring. Use a real (possibly temp-dir) file
    /// for anything that needs to survive more than one call.
    pub fn open(db_path: impl AsRef<Path>) -> rusqlite::Result<MemoryDb> {
        let db_path = db_path.as_ref().to_path_buf();
        let db = MemoryDb { db_path };
        db.connect()?.execute_batch(
            "CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                sender TEXT NOT NULL,
                text TEXT NOT NULL,
                timestamp DATETIME DEFAULT CURRENT_TIMESTAMP,
                metadata TEXT
            );
            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                title TEXT,
                created DATETIME DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE IF NOT EXISTS long_term_memory (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                category TEXT DEFAULT 'general',
                updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS action_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts DATETIME DEFAULT CURRENT_TIMESTAMP,
                tool TEXT NOT NULL,
                args_json TEXT NOT NULL,
                mutating INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                result TEXT,
                undo_json TEXT
            );
            CREATE TABLE IF NOT EXISTS model_benchmarks (
                provider TEXT NOT NULL,
                model TEXT NOT NULL,
                samples INTEGER NOT NULL DEFAULT 0,
                completion_tokens INTEGER NOT NULL DEFAULT 0,
                generation_seconds REAL NOT NULL DEFAULT 0,
                -- Wall clock from the question being sent to the answer being finished,
                -- summed. Generation time says how fast this machine writes; this says
                -- how long the operator sat there, and they are not the same question --
                -- a model generating at 116 tok/s that spends two thousand of them
                -- thinking keeps somebody waiting longer than one that writes
                -- twenty-five.
                wall_seconds REAL NOT NULL DEFAULT 0,
                -- How many of `samples` contributed to `wall_seconds`. Not the same
                -- number: a database that predates the column has replies counted in
                -- `samples` whose wait was never taken, and dividing the one usable
                -- reading by all of them would report a wait several times shorter than
                -- anything that happened -- straight to the top of a board ordered by
                -- how quickly a model answers.
                timed_samples INTEGER NOT NULL DEFAULT 0,
                best_tps REAL NOT NULL DEFAULT 0,
                last_tps REAL NOT NULL DEFAULT 0,
                last_used DATETIME DEFAULT CURRENT_TIMESTAMP,
                PRIMARY KEY (provider, model)
            );
            -- Who lives here. One row per person who talks to this AETHER1, with the
            -- owner's row created by `migrate` on the first open so that there is never a
            -- database without one. `authority` is read through
            -- `crate::members::Authority::from_key`, which reads anything it does not
            -- recognise as the value that can do least.
            CREATE TABLE IF NOT EXISTS members (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                authority TEXT NOT NULL,
                added_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE IF NOT EXISTS provider_ledger (
                provider TEXT PRIMARY KEY,
                requests_left INTEGER,
                requests_limit INTEGER,
                requests_reset_seconds INTEGER,
                tokens_left INTEGER,
                tokens_limit INTEGER,
                tokens_reset_seconds INTEGER,
                refused_for_seconds INTEGER,
                seen_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS model_requests (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts DATETIME DEFAULT CURRENT_TIMESTAMP,
                session_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                model TEXT NOT NULL,
                system_prompt TEXT NOT NULL,
                messages_json TEXT NOT NULL,
                tools_count INTEGER NOT NULL DEFAULT 0,
                response_text TEXT NOT NULL,
                reasoning_text TEXT NOT NULL DEFAULT '',
                prompt_tokens INTEGER,
                completion_tokens INTEGER,
                duration_ms INTEGER NOT NULL,
                error TEXT
            );
            CREATE TABLE IF NOT EXISTS rewound_messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                batch_id INTEGER NOT NULL,
                session_id TEXT NOT NULL,
                orig_id INTEGER NOT NULL,
                sender TEXT NOT NULL,
                text TEXT NOT NULL,
                timestamp TEXT NOT NULL,
                metadata TEXT
            );",
        )?;
        db.migrate()?;
        db.restrict_permissions();
        Ok(db)
    }

    /// Additive column migrations, run on every open. Guarded by a PRAGMA lookup rather
    /// than a version counter: the check is cheap, it's idempotent, and a database created
    /// by an older build opens without ceremony.
    fn migrate(&self) -> rusqlite::Result<()> {
        let conn = self.connect()?;
        let mut existing = conn.prepare("PRAGMA table_info(action_log)")?;
        let columns: Vec<String> = existing
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<_>>()?;

        if !columns.iter().any(|c| c == "approved_by") {
            conn.execute("ALTER TABLE action_log ADD COLUMN approved_by TEXT", [])?;
        }
        if !columns.iter().any(|c| c == "reason") {
            conn.execute("ALTER TABLE action_log ADD COLUMN reason TEXT", [])?;
        }
        // Which conversation asked for this. Without it an approved tool's output has
        // nowhere to go: it was shown to the operator and never reached the model that
        // asked, so the model answered from memory while the answer sat on screen beside
        // it. A proposal raised outside a chat (the CLI, a test) has none, and then there
        // is simply nothing to resume.
        if !columns.iter().any(|c| c == "session_id") {
            conn.execute("ALTER TABLE action_log ADD COLUMN session_id TEXT", [])?;
        }
        // The question this call was made for: the id of the conversation's newest user
        // message when the call was logged. It is what lets an interrupted turn be told from
        // the one before it exactly -- two timestamps in the same second cannot, and a
        // stale result handed to a different question is worse than none. Rows written
        // before the column have none, and are simply not recoverable.
        if !columns.iter().any(|c| c == "turn") {
            conn.execute("ALTER TABLE action_log ADD COLUMN turn INTEGER", [])?;
        }

        // Which door the answer came through -- see `tools::consent::Approval`.
        //
        // `approved_by` says *who*, and has always been doing two jobs at once: it holds a
        // person's name for an answered card and the name of a rule ("always-allow",
        // "automatic") for a call nobody answered. Neither tells you whether a human was
        // present. A proposal approved by a program holding this machine's key is recorded
        // as the operator, because on loopback the caller *is* the owner, and the log then
        // says the operator did something the operator never saw.
        //
        // So this column answers the other question: a press in the desktop window, a call
        // over the HTTP API, or no answer at all because a standing rule covered it. Rows
        // written before it have none, and "we did not record it" is the honest reading --
        // which is why nothing here fills in a guess for them.
        if !columns.iter().any(|c| c == "approved_via") {
            conn.execute("ALTER TABLE action_log ADD COLUMN approved_via TEXT", [])?;
        }

        // How old each member is, for child and teen accounts (`members::AgeGroup`).
        // Everybody is an adult until the owner says otherwise, which is what the default
        // on the column says for every row written before it existed.
        let member_columns: Vec<String> = conn
            .prepare("PRAGMA table_info(members)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<_>>()?;
        if !member_columns.iter().any(|c| c == "age_group") {
            conn.execute(
                "ALTER TABLE members ADD COLUMN age_group TEXT NOT NULL DEFAULT 'adult'",
                [],
            )?;
        }
        // Whether this person shares the household's companion instead of having one of
        // their own -- see `spaces::Space::self_space`. Everybody has their own until the
        // owner says otherwise, which is what the default says for every existing row: the
        // conservative direction, because switching a person to the shared one makes what
        // their companion settled about herself readable by everyone in the house.
        if !member_columns.iter().any(|c| c == "shares_aurora") {
            conn.execute(
                "ALTER TABLE members ADD COLUMN shares_aurora INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }

        // How long the operator actually waited, per model. Rows written before this
        // column have 0 and are reported as having no figure rather than as instant: a
        // zero here is "never recorded", and showing it as a wait of nothing would put
        // every old row at the top of a board ordered by how quickly a model answers.
        let benchmark_columns: Vec<String> = conn
            .prepare("PRAGMA table_info(model_benchmarks)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<_>>()?;
        if !benchmark_columns.iter().any(|c| c == "wall_seconds") {
            conn.execute(
                "ALTER TABLE model_benchmarks ADD COLUMN wall_seconds REAL NOT NULL DEFAULT 0",
                [],
            )?;
        }
        if !benchmark_columns.iter().any(|c| c == "timed_samples") {
            conn.execute(
                "ALTER TABLE model_benchmarks ADD COLUMN timed_samples INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }

        // Where a message went when the companion set it aside, and when. A pruned message
        // is left exactly where it is -- its text untouched, its row in place, its position
        // in the conversation unchanged -- and simply stops being sent. The column holds the
        // name of the vault note it was archived into, so the operator can always read back
        // what was taken out and who took it. Rows written before it have NULL, which is
        // every message of every conversation that was never pruned.
        let message_columns: Vec<String> = conn
            .prepare("PRAGMA table_info(messages)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<_>>()?;
        if !message_columns.iter().any(|c| c == "pruned_at") {
            conn.execute("ALTER TABLE messages ADD COLUMN pruned_at TEXT", [])?;
        }
        if !message_columns.iter().any(|c| c == "pruned_into") {
            conn.execute("ALTER TABLE messages ADD COLUMN pruned_into TEXT", [])?;
        }

        // What the house-rule check found, for the owner to read in Household. A flag
        // carries who, when, which rule and one line -- never the conversation -- because
        // that is the whole of what Trident asked a teen's flag to be.
        conn.execute(
            "CREATE TABLE IF NOT EXISTS household_flags (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                member_id TEXT NOT NULL,
                at DATETIME DEFAULT CURRENT_TIMESTAMP,
                kind TEXT NOT NULL,
                rule TEXT NOT NULL DEFAULT '',
                line TEXT NOT NULL DEFAULT '',
                dismissed INTEGER NOT NULL DEFAULT 0
            )",
            [],
        )?;

        // The owner's row. Every database must have one -- it is what everything written
        // before members existed belongs to, and what the loopback path resolves to -- so
        // it is created here rather than by whichever screen first asks for a member list.
        //
        // `INSERT OR IGNORE` and not an existence check: two processes open this database
        // (the window and `--serve` are separate processes, which is the whole reason
        // serve_auth re-reads its file), and a check-then-insert between them would be a
        // race that ends in one of them erroring on a primary key it had just been told
        // was free.
        conn.execute(
            "INSERT OR IGNORE INTO members (id, name, authority) VALUES (?1, ?2, ?3)",
            params![
                crate::members::OWNER_ID,
                crate::members::OWNER_DEFAULT_NAME,
                crate::members::Authority::Owner.key()
            ],
        )?;
        Ok(())
    }

    /// Locks the database file down to owner-only read/write (0600). This file holds chat
    /// history, saved memories, and settings -- including the LLM provider API key -- so it
    /// should never be group/world-readable. No-op on Windows, which has no POSIX permission
    /// bits and relies on the user profile directory being private by default instead.
    /// Best-effort: a failure here (e.g. a filesystem that doesn't support Unix permissions)
    /// shouldn't stop the app from working, just leave it at the OS default.
    #[cfg(unix)]
    fn restrict_permissions(&self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.db_path, std::fs::Permissions::from_mode(0o600));
    }

    #[cfg(not(unix))]
    fn restrict_permissions(&self) {}

    fn connect(&self) -> rusqlite::Result<Connection> {
        Connection::open(&self.db_path)
    }

    pub fn add_message(&self, session_id: &str, sender: &str, text: &str) -> rusqlite::Result<()> {
        self.add_message_in(session_id, sender, text, None)
    }

    /// A message, with the mode it was said in.
    ///
    /// Two surfaces now type into one piece of work (`crate::code_tasks`), so a transcript
    /// can hold turns from both and a reader has to be able to tell which is which. The
    /// mode goes in `messages.metadata`, the column that has been in the schema since the
    /// Python engine and has never been written to -- see `crate::turn_mode`.
    ///
    /// `None` stores nothing at all rather than a blob saying nothing, so a row from a
    /// surface that does not care about modes is byte-for-byte the row it always was.
    pub fn add_message_in(
        &self,
        session_id: &str,
        sender: &str,
        text: &str,
        mode: Option<crate::turn_mode::Mode>,
    ) -> rusqlite::Result<()> {
        self.connect()?.execute(
            "INSERT INTO messages (session_id, sender, text, metadata) VALUES (?1, ?2, ?3, ?4)",
            params![session_id, sender, text, mode.map(|mode| mode.tag())],
        )?;
        Ok(())
    }

    /// The newest `limit` messages, and how many of the conversation came before them --
    /// both read inside one transaction.
    ///
    /// **The count is the only way to say *where* in a conversation a message sits.**
    /// `get_messages` reads the newest rows and `Message` carries no id, so a caller
    /// holding a window of rows cannot otherwise tell whether its oldest row is the
    /// conversation's third or its three-hundredth -- and the recap (`llm::recap`) has to
    /// know exactly that, because it records how far it has read as a count. The obvious
    /// alternative, keying on `Message::timestamp`, does not work and the reason is worth
    /// writing down: the column has one-second resolution, so a question and its answer
    /// routinely share a value. A boundary expressed as a timestamp therefore cuts in the
    /// middle of a pair, and a message on the wrong side of it is neither sent nor
    /// summarised -- which is the exact silent loss the recap exists to stop.
    ///
    /// **One transaction, because the pair is only meaningful if nothing was inserted
    /// between the two reads.** Review caught this as two calls, and the failure it avoids
    /// is specific: each read opened its own connection, so another request storing a
    /// message in the same conversation in between made the count describe a conversation
    /// one row longer than the window did. The offset then came out one too high, and the
    /// recap -- whose coverage mark is an offset plus a length -- recorded having folded a
    /// message it never saw. That message is in `daily/` and in no recap. Two requests at
    /// once on one conversation is not exotic here: the companion, the LAN page and
    /// `--serve` all reach the same engine.
    ///
    /// Returns `(messages oldest first, how many came before the first of them)`.
    pub fn history_window(
        &self,
        session_id: &str,
        limit: u32,
    ) -> rusqlite::Result<(Vec<Message>, usize)> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        let total: usize = tx.query_row(
            "SELECT COUNT(*) FROM messages WHERE session_id = ?1 AND pruned_at IS NULL",
            params![session_id],
            |row| row.get::<_, i64>(0).map(|n| n.max(0) as usize),
        )?;
        let mut stmt = tx.prepare(
            "SELECT sender, text, timestamp, metadata FROM messages \
             WHERE session_id = ?1 AND pruned_at IS NULL ORDER BY id DESC LIMIT ?2",
        )?;
        let mut rows: Vec<Message> = stmt
            .query_map(params![session_id, limit], |row| {
                let metadata: Option<String> = row.get(3)?;
                Ok(Message {
                    sender: row.get(0)?,
                    text: row.get(1)?,
                    timestamp: row.get(2)?,
                    mode: crate::turn_mode::of(metadata.as_deref())
                        .map(|mode| mode.key().to_string()),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);
        rows.reverse(); // oldest first, as `get_messages` returns them
        let before = total.saturating_sub(rows.len());
        Ok((rows, before))
    }

    /// The oldest messages of a conversation that are still being sent, for the companion
    /// to set aside. Oldest first, with the row ids, so the caller can archive exactly what
    /// it is about to stop sending.
    ///
    /// **Whole exchanges only, and that is what the trailing trim is for.** A conversation
    /// is pairs, and a question archived without its answer -- or worse, an answer whose
    /// question is gone -- reads as the companion having said something unprompted. So a
    /// run that would end on a question gives the question back.
    pub fn oldest_unpruned(
        &self,
        session_id: &str,
        limit: u32,
    ) -> rusqlite::Result<Vec<(i64, Message)>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, sender, text, timestamp, metadata FROM messages \
             WHERE session_id = ?1 AND pruned_at IS NULL ORDER BY id ASC LIMIT ?2",
        )?;
        let mut rows: Vec<(i64, Message)> = stmt
            .query_map(params![session_id, limit], |row| {
                let metadata: Option<String> = row.get(4)?;
                Ok((
                    row.get(0)?,
                    Message {
                        sender: row.get(1)?,
                        text: row.get(2)?,
                        timestamp: row.get(3)?,
                        mode: crate::turn_mode::of(metadata.as_deref())
                            .map(|mode| mode.key().to_string()),
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        while rows
            .last()
            .is_some_and(|(_, m)| m.sender.eq_ignore_ascii_case("user"))
        {
            rows.pop();
        }
        Ok(rows)
    }

    /// Stop sending these messages, and write down where they were archived.
    ///
    /// **Nothing is deleted.** The text stays in the row, `daily/` keeps the verbatim
    /// journal it always did, and the archive note holds a second copy that the operator
    /// can open. This marks which rows are no longer sent and nothing else, so putting them
    /// back is one UPDATE and loses nothing -- which is the condition the operator set
    /// before this was allowed to exist at all.
    pub fn mark_pruned(&self, ids: &[i64], into: &str) -> rusqlite::Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        let mut marked = 0usize;
        {
            // The same clock the rows themselves are stamped with, so a prune and the
            // messages it took are readable against each other.
            let mut stmt = tx.prepare(
                "UPDATE messages SET pruned_at = CURRENT_TIMESTAMP, pruned_into = ?1 \
                 WHERE id = ?2 AND pruned_at IS NULL",
            )?;
            for id in ids {
                marked += stmt.execute(params![into, id])?;
            }
        }
        tx.commit()?;
        Ok(marked)
    }

    /// How many of a conversation's messages have been set aside, and the notes they went
    /// into. For telling the model what it has already done, and the operator where to look.
    pub fn pruned_summary(&self, session_id: &str) -> rusqlite::Result<(usize, Vec<String>)> {
        let conn = self.connect()?;
        let count: usize = conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE session_id = ?1 AND pruned_at IS NOT NULL",
            params![session_id],
            |row| row.get::<_, i64>(0).map(|n| n.max(0) as usize),
        )?;
        let mut stmt = conn.prepare(
            "SELECT DISTINCT pruned_into FROM messages \
             WHERE session_id = ?1 AND pruned_into IS NOT NULL ORDER BY pruned_into",
        )?;
        let notes: Vec<String> = stmt
            .query_map(params![session_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((count, notes))
    }

    /// Put back everything a note archived, so the conversation is whole again.
    ///
    /// The other half of "non-destructive", and here rather than only in a comment: a
    /// capability that can be undone is one the operator can check, and one they can
    /// refuse after the fact.
    pub fn unprune(&self, session_id: &str, note: &str) -> rusqlite::Result<usize> {
        let conn = self.connect()?;
        conn.execute(
            "UPDATE messages SET pruned_at = NULL, pruned_into = NULL \
             WHERE session_id = ?1 AND pruned_into = ?2",
            params![session_id, note],
        )
    }

    pub fn get_messages(&self, session_id: &str, limit: u32) -> rusqlite::Result<Vec<Message>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT sender, text, timestamp, metadata FROM messages \
             WHERE session_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let mut rows: Vec<Message> = stmt
            .query_map(params![session_id, limit], |row| {
                let metadata: Option<String> = row.get(3)?;
                Ok(Message {
                    sender: row.get(0)?,
                    text: row.get(1)?,
                    timestamp: row.get(2)?,
                    mode: crate::turn_mode::of(metadata.as_deref())
                        .map(|mode| mode.key().to_string()),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        rows.reverse(); // oldest first, matching memory_db.py's get_messages order
        Ok(rows)
    }

    pub fn clear_history(&self, session_id: &str) -> rusqlite::Result<()> {
        self.connect()?.execute(
            "DELETE FROM messages WHERE session_id = ?1",
            params![session_id],
        )?;
        Ok(())
    }

    /// Rewinds `session_id` so only the oldest `keep_count` messages remain.
    ///
    /// Removed rows are stored under a new `batch_id` in `rewound_messages` so
    /// `undo_rewind` can restore them in exact original order. Returns the number
    /// of messages removed.
    pub fn rewind_session(&self, session_id: &str, keep_count: usize) -> rusqlite::Result<usize> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;

        let ids: Vec<i64> = {
            let mut stmt =
                tx.prepare("SELECT id FROM messages WHERE session_id = ?1 ORDER BY id ASC")?;
            let rows = stmt.query_map(params![session_id], |row| row.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if keep_count >= ids.len() {
            return Ok(0);
        }

        let batch_id: i64 = tx.query_row(
            "SELECT COALESCE(MAX(batch_id), 0) + 1 FROM rewound_messages WHERE session_id = ?1",
            params![session_id],
            |row| row.get(0),
        )?;

        let mut removed = 0usize;
        for id in &ids[keep_count..] {
            tx.execute(
                "INSERT INTO rewound_messages (batch_id, session_id, orig_id, sender, text, timestamp, metadata) \
                 SELECT ?1, session_id, id, sender, text, timestamp, metadata FROM messages WHERE id = ?2",
                params![batch_id, id],
            )?;
            tx.execute("DELETE FROM messages WHERE id = ?1", params![id])?;
            removed += 1;
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Restores the most recent rewind batch for `session_id`.
    /// Returns the number of messages restored (`0` if there is nothing to undo).
    pub fn undo_rewind(&self, session_id: &str) -> rusqlite::Result<usize> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;

        let batch: Option<i64> = tx.query_row(
            "SELECT MAX(batch_id) FROM rewound_messages WHERE session_id = ?1",
            params![session_id],
            |row| row.get(0),
        )?;
        let Some(batch_id) = batch else {
            return Ok(0);
        };

        let restored = tx.execute(
            "INSERT INTO messages (session_id, sender, text, timestamp, metadata) \
             SELECT session_id, sender, text, timestamp, metadata \
             FROM rewound_messages WHERE session_id = ?1 AND batch_id = ?2 \
             ORDER BY orig_id ASC",
            params![session_id, batch_id],
        )?;
        tx.execute(
            "DELETE FROM rewound_messages WHERE session_id = ?1 AND batch_id = ?2",
            params![session_id, batch_id],
        )?;
        tx.commit()?;
        Ok(restored)
    }

    /// Records one model request/response in the rolling inspector ring (max 100 rows).
    /// All text fields are scrubbed through `crate::secrets::scrub` and truncated to 64 KiB
    /// so API keys and oversized dumps cannot persist in the database.
    #[allow(clippy::too_many_arguments)]
    pub fn record_model_request(
        &self,
        session_id: &str,
        provider: &str,
        model: &str,
        system_prompt: &str,
        messages_json: &str,
        tools_count: usize,
        response_text: &str,
        reasoning_text: &str,
        prompt_tokens: Option<u64>,
        completion_tokens: Option<u64>,
        duration_ms: u64,
        error: Option<&str>,
    ) -> rusqlite::Result<()> {
        fn clean(s: &str) -> String {
            const MAX_FIELD_BYTES: usize = 64 * 1024;
            let scrubbed = crate::secrets::scrub(s);
            if scrubbed.len() <= MAX_FIELD_BYTES {
                return scrubbed;
            }
            let mut end = MAX_FIELD_BYTES;
            while !scrubbed.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}… [truncated]", &scrubbed[..end])
        }

        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO model_requests (
                session_id, provider, model, system_prompt, messages_json, tools_count,
                response_text, reasoning_text, prompt_tokens, completion_tokens, duration_ms, error
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                session_id,
                provider,
                model,
                clean(system_prompt),
                clean(messages_json),
                tools_count as i64,
                clean(response_text),
                clean(reasoning_text),
                prompt_tokens.map(|v| v as i64),
                completion_tokens.map(|v| v as i64),
                duration_ms as i64,
                error.map(clean),
            ],
        )?;
        conn.execute(
            "DELETE FROM model_requests WHERE id NOT IN ( \
                SELECT id FROM model_requests ORDER BY id DESC LIMIT 100 \
             )",
            [],
        )?;
        Ok(())
    }

    /// Reads recorded model requests, newest first.
    pub fn list_model_requests(
        &self,
        session_id: Option<&str>,
        limit: u32,
    ) -> rusqlite::Result<Vec<ModelRequestRecord>> {
        let cap = limit.clamp(1, 100);
        let conn = self.connect()?;
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<ModelRequestRecord> {
            Ok(ModelRequestRecord {
                id: row.get(0)?,
                ts: row.get(1)?,
                session_id: row.get(2)?,
                provider: row.get(3)?,
                model: row.get(4)?,
                system_prompt: row.get(5)?,
                messages_json: row.get(6)?,
                tools_count: row.get::<_, i64>(7)? as usize,
                response_text: row.get(8)?,
                reasoning_text: row.get(9)?,
                prompt_tokens: row.get::<_, Option<i64>>(10)?.map(|v| v as u64),
                completion_tokens: row.get::<_, Option<i64>>(11)?.map(|v| v as u64),
                duration_ms: row.get::<_, i64>(12)? as u64,
                error: row.get(13)?,
            })
        };
        if let Some(sid) = session_id.filter(|s| !s.is_empty()) {
            let mut stmt = conn.prepare(
                "SELECT id, ts, session_id, provider, model, system_prompt, messages_json, \
                        tools_count, response_text, reasoning_text, prompt_tokens, \
                        completion_tokens, duration_ms, error \
                 FROM model_requests WHERE session_id = ?1 ORDER BY id DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![sid, cap], map_row)?;
            rows.collect()
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, ts, session_id, provider, model, system_prompt, messages_json, \
                        tools_count, response_text, reasoning_text, prompt_tokens, \
                        completion_tokens, duration_ms, error \
                 FROM model_requests ORDER BY id DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![cap], map_row)?;
            rows.collect()
        }
    }

    /// Every conversation that has anything in it, newest activity first.
    ///
    /// The join runs the other way round from what you might expect: messages is the
    /// source of truth and sessions only supplies a title, because a title is the one
    /// thing that can't be recovered from the transcript. A session row without messages
    /// is not a conversation yet and deliberately doesn't appear.
    /// The owner's conversations. What the tests written before spaces existed read; the
    /// program itself always asks `list_sessions_in` for the space it is in.
    #[cfg(test)]
    pub fn list_sessions(&self, limit: u32) -> rusqlite::Result<Vec<SessionSummary>> {
        self.list_sessions_in(None, limit)
    }

    /// The history list of one space (see `crate::spaces`): the owner's when `prefix` is
    /// `None`, otherwise only the conversations whose stored key starts with `prefix`.
    ///
    /// The prefix is an argument and not a filter applied afterwards, because this is the
    /// one query in the conversation store that reads across keys -- every other one is
    /// handed a single key that was derived from the caller, and so cannot reach anybody
    /// else's conversation. The ids come back as stored; `commands::list_sessions` turns them
    /// back into the ids the client knows.
    ///
    /// The owner's list leaves out every key that starts with the sigil rather than every key
    /// that has a member's prefix, so a member added tomorrow is already out of it.
    ///
    /// **And every piece of work in AETHER CODE, which is not one of the companion's
    /// conversations.** The sigil was the only thing this ever excluded, so the coding
    /// panel's transcripts -- `aether-code` and one key per task under it -- have been in
    /// the history list beside the operator's chats since the panel was written, named by
    /// whatever was first asked of a coding model. Nothing could be done with the rows: the
    /// list is the companion's, so opening one put the coding panel's words in the chat
    /// window under the companion's name. A piece of work has its own list, its own panel
    /// and its own switch menu; this list is not a second place to find it. Found while
    /// wiring Chat into a task, which is what made the two transcripts one.
    pub fn list_sessions_in(
        &self,
        prefix: Option<&str>,
        limit: u32,
    ) -> rusqlite::Result<Vec<SessionSummary>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT m.session_id, \
                    s.title, \
                    COUNT(m.id), \
                    MIN(m.timestamp), \
                    MAX(m.timestamp), \
                    ( SELECT text FROM messages f \
                      WHERE f.session_id = m.session_id AND f.sender = 'user' \
                      ORDER BY f.id LIMIT 1 ) \
             FROM messages m \
             LEFT JOIN sessions s ON s.id = m.session_id \
             WHERE CASE WHEN ?2 IS NULL THEN substr(m.session_id, 1, 1) <> '@' \
                        ELSE substr(m.session_id, 1, length(?2)) = ?2 END \
               AND m.session_id <> ?3 \
               AND m.session_id NOT LIKE ?4 ESCAPE '\\' \
             GROUP BY m.session_id \
             ORDER BY MAX(m.id) DESC LIMIT ?1",
        )?;
        // The coding panel's own keys, named from the one constant that mints them rather
        // than written out here, so renaming the session renames what is excluded with it.
        // `main` is stored under the bare id and every other task under `<id>-<task>`.
        let code_session = crate::code_chat::SESSION_ID;
        let code_tasks = format!("{}-%", code_session.replace('_', "\\_"));
        let rows = stmt.query_map(params![limit, prefix, code_session, code_tasks], |row| {
            let id: String = row.get(0)?;
            let title: Option<String> = row.get(1)?;
            let first: Option<String> = row.get(5)?;
            let named = title.as_ref().is_some_and(|t| !t.trim().is_empty());
            let title = if named {
                title.unwrap_or_default().trim().to_string()
            } else {
                summarise(first.as_deref().unwrap_or(""))
            };
            Ok(SessionSummary {
                id,
                title,
                named,
                messages: row.get(2)?,
                started: row.get(3)?,
                last: row.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// Names a conversation. An empty title removes the operator's name for it, which puts
    /// the list back on the fallback first line rather than leaving a blank row.
    pub fn set_session_title(&self, session_id: &str, title: &str) -> rusqlite::Result<()> {
        let conn = self.connect()?;
        let title = title.trim();
        if title.is_empty() {
            conn.execute("DELETE FROM sessions WHERE id = ?1", params![session_id])?;
            return Ok(());
        }
        conn.execute(
            "INSERT INTO sessions (id, title) VALUES (?1, ?2) \
             ON CONFLICT(id) DO UPDATE SET title = excluded.title",
            params![session_id, title],
        )?;
        Ok(())
    }

    /// Deletes a conversation outright: the transcript and the title together. This is the
    /// operator's own delete, so it takes the messages with it -- a conversation you asked
    /// to be gone that leaves its words behind in the database is not gone.
    pub fn delete_session(&self, session_id: &str) -> rusqlite::Result<()> {
        let conn = self.connect()?;
        conn.execute(
            "DELETE FROM messages WHERE session_id = ?1",
            params![session_id],
        )?;
        conn.execute("DELETE FROM sessions WHERE id = ?1", params![session_id])?;
        Ok(())
    }

    /// Everyone who lives here, the owner first and the rest by name.
    ///
    /// The owner is pinned to the top rather than sorted there: a list of a household is
    /// read by a person looking for themselves, and the one row that cannot be removed
    /// belongs where it does not move when somebody is added.
    pub fn members(&self) -> rusqlite::Result<Vec<Member>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, authority FROM members \
             ORDER BY (id = ?1) DESC, name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map(params![members::OWNER_ID], |row| {
            Ok(Member {
                id: row.get(0)?,
                name: row.get(1)?,
                authority: Authority::from_key(&row.get::<_, String>(2)?),
            })
        })?;
        rows.collect()
    }

    /// One member by id, or nothing if no such member lives here. A device whose owner has
    /// been removed resolves through this and gets `None`, which is what makes removing a
    /// member take their devices' authority with them without touching the device list.
    pub fn member(&self, id: &str) -> rusqlite::Result<Option<Member>> {
        let conn = self.connect()?;
        let mut stmt =
            conn.prepare("SELECT id, name, authority FROM members WHERE id = ?1 LIMIT 1")?;
        let mut rows = stmt.query_map(params![id], |row| {
            Ok(Member {
                id: row.get(0)?,
                name: row.get(1)?,
                authority: Authority::from_key(&row.get::<_, String>(2)?),
            })
        })?;
        rows.next().transpose()
    }

    /// The owner, who always exists -- `migrate` makes the row on the first open and
    /// `remove_member` refuses to take it away. The fallback is for the one case left: a
    /// database file edited by hand. Answering with a synthesised owner rather than an
    /// error keeps a tampered database usable in read-only ways instead of making the
    /// program refuse to start.
    pub fn owner(&self) -> Member {
        match self.member(members::OWNER_ID) {
            Ok(Some(member)) => member,
            _ => Member::owner(members::OWNER_DEFAULT_NAME),
        }
    }

    /// Adds a member and returns them. Their authority is not an argument: a new member is
    /// always `Member`, and raising it is a separate, deliberate act by the owner
    /// (`set_member_authority`). Adding somebody and granting them the machine should not
    /// be reachable in one call, even by a caller that means well.
    pub fn add_member(&self, name: &str) -> rusqlite::Result<Member> {
        let name = members::tidy_name(name);
        let conn = self.connect()?;
        // A fresh id rather than the name: a member can be renamed, and everything their
        // conversations and memories are filed under must not move when they are.
        let id = members::new_id();
        conn.execute(
            "INSERT INTO members (id, name, authority) VALUES (?1, ?2, ?3)",
            params![id, name, Authority::Member.key()],
        )?;
        Ok(Member {
            id,
            name,
            authority: Authority::Member,
        })
    }

    /// Renames a member. Does not touch their id, so nothing they own moves.
    pub fn rename_member(&self, id: &str, name: &str) -> rusqlite::Result<()> {
        self.connect()?.execute(
            "UPDATE members SET name = ?2 WHERE id = ?1",
            params![id, members::tidy_name(name)],
        )?;
        Ok(())
    }

    /// Changes what a member may do.
    ///
    /// The owner's own row is left alone: there is always exactly one owner, and a call
    /// that could demote it is a call that could leave a house with nobody who can approve
    /// anything -- including the approval needed to put it back.
    pub fn set_member_authority(&self, id: &str, authority: Authority) -> rusqlite::Result<bool> {
        if id == members::OWNER_ID {
            return Ok(false);
        }
        let changed = self.connect()?.execute(
            "UPDATE members SET authority = ?2 WHERE id = ?1",
            params![id, authority.key()],
        )?;
        Ok(changed > 0)
    }

    /// How old a member is. The owner is always an adult, whatever a hand-edited row says,
    /// and somebody who is not a member any more is nobody's child.
    pub fn age_group(&self, id: &str) -> AgeGroup {
        if id == members::OWNER_ID {
            return AgeGroup::Adult;
        }
        self.connect()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT age_group FROM members WHERE id = ?1",
                    params![id],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .ok()
            .flatten()
            .map(|key| AgeGroup::from_key(&key))
            .unwrap_or(AgeGroup::Adult)
    }

    /// Every member's age group, by id, for the Household list.
    pub fn age_groups(&self) -> rusqlite::Result<std::collections::HashMap<String, AgeGroup>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT id, age_group FROM members")?;
        let rows = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let key: String = row.get(1)?;
            Ok((id, key))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (id, key) = row?;
            let group = if id == members::OWNER_ID {
                AgeGroup::Adult
            } else {
                AgeGroup::from_key(&key)
            };
            out.insert(id, group);
        }
        Ok(out)
    }

    /// Sets how old a member is. Refuses the owner's own row, who is the adult in charge
    /// of the rest, and answers whether a row changed.
    pub fn set_age_group(&self, id: &str, group: AgeGroup) -> rusqlite::Result<bool> {
        if id == members::OWNER_ID {
            return Ok(false);
        }
        let changed = self.connect()?.execute(
            "UPDATE members SET age_group = ?2 WHERE id = ?1",
            params![id, group.key()],
        )?;
        Ok(changed > 0)
    }

    /// Whether this person shares the household's companion rather than having one of
    /// their own.
    ///
    /// Unlike `age_group`, the owner is not special-cased: a household that wants one
    /// companion for everybody wants the owner in it too, and there is nothing about
    /// sharing a note of settled preferences that the owner needs protecting from.
    ///
    /// Somebody who is not a member any more shares nothing, which is the same answer as
    /// `age_group` gives and for the same reason: their row is gone, so there is nothing to
    /// read, and the safe reading of nothing is the narrower one.
    pub fn member_shares_aurora(&self, id: &str) -> bool {
        self.connect()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT shares_aurora FROM members WHERE id = ?1",
                    params![id],
                    |row| row.get::<_, i64>(0),
                )
                .optional()
            })
            .ok()
            .flatten()
            .is_some_and(|flag| flag != 0)
    }

    /// Who shares, by id, for the Household list.
    pub fn members_sharing_aurora(
        &self,
    ) -> rusqlite::Result<std::collections::HashMap<String, bool>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT id, shares_aurora FROM members")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? != 0))
        })?;
        rows.collect()
    }

    /// Says whether this person shares the household's companion, and answers whether a row
    /// changed -- `false` for somebody who does not live here.
    pub fn set_member_shares_aurora(&self, id: &str, shares: bool) -> rusqlite::Result<bool> {
        let changed = self.connect()?.execute(
            "UPDATE members SET shares_aurora = ?2 WHERE id = ?1",
            params![id, i64::from(shares)],
        )?;
        Ok(changed > 0)
    }

    /// Records what the house-rule check found and returns the flag's id.
    pub fn add_flag(
        &self,
        member_id: &str,
        kind: &str,
        rule: &str,
        line: &str,
    ) -> rusqlite::Result<i64> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO household_flags (member_id, kind, rule, line) VALUES (?1, ?2, ?3, ?4)",
            params![member_id, kind, rule, line],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Whether a member already has a flag of this kind the owner has not dismissed. Used so
    /// that a check that cannot run says so once rather than once per message.
    pub fn has_open_flag(&self, member_id: &str, kind: &str) -> bool {
        self.connect()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT 1 FROM household_flags WHERE member_id = ?1 AND kind = ?2 \
                     AND dismissed = 0 LIMIT 1",
                    params![member_id, kind],
                    |_| Ok(()),
                )
                .optional()
            })
            .ok()
            .flatten()
            .is_some()
    }

    /// The flags the owner has not dismissed, newest first.
    pub fn open_flags(&self, limit: u32) -> rusqlite::Result<Vec<HouseholdFlag>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, member_id, at, kind, rule, line FROM household_flags \
             WHERE dismissed = 0 ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |row| {
            Ok(HouseholdFlag {
                id: row.get(0)?,
                member_id: row.get(1)?,
                at: row.get(2)?,
                kind: row.get(3)?,
                rule: row.get(4)?,
                line: row.get(5)?,
            })
        })?;
        rows.collect()
    }

    /// Dismisses a flag. Kept rather than deleted, so a flag the owner cleared by mistake
    /// is still in the database.
    pub fn dismiss_flag(&self, id: i64) -> rusqlite::Result<bool> {
        let changed = self.connect()?.execute(
            "UPDATE household_flags SET dismissed = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(changed > 0)
    }

    /// Removes a member, and refuses to remove the owner.
    ///
    /// What this deliberately does *not* do is delete what they wrote. A conversation or a
    /// memory is not a permission, and a call that took somebody's access away by deleting
    /// their words would be the one mistake in this file that cannot be undone. Their rows
    /// stay, owned by an id that no longer resolves to a member, which is exactly how an
    /// owner who removed the wrong person puts it back.
    pub fn remove_member(&self, id: &str) -> rusqlite::Result<bool> {
        if id == members::OWNER_ID {
            return Ok(false);
        }
        let removed = self
            .connect()?
            .execute("DELETE FROM members WHERE id = ?1", params![id])?;
        Ok(removed > 0)
    }

    pub fn get_all_memories(&self) -> rusqlite::Result<Vec<MemoryEntry>> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT key, value, category FROM long_term_memory ORDER BY category, key")?;
        let rows = stmt.query_map([], |row| {
            Ok(MemoryEntry {
                key: row.get(0)?,
                value: row.get(1)?,
                category: row.get(2)?,
            })
        })?;
        rows.collect()
    }

    pub fn set_memory(&self, key: &str, value: &str, category: &str) -> rusqlite::Result<()> {
        self.connect()?.execute(
            "INSERT INTO long_term_memory (key, value, category, updated_at) \
             VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value, category=excluded.category, \
             updated_at=CURRENT_TIMESTAMP",
            params![key, value, category],
        )?;
        Ok(())
    }

    pub fn set_setting(&self, key: &str, value: &JsonValue) -> rusqlite::Result<()> {
        // Always store as JSON, including strings (JsonValue::String -> a properly quoted
        // JSON string) -- storing strings raw/unquoted made a string that happened to look
        // like JSON (a bare number, "true", "false", "null") indistinguishable on read from
        // that literal value, e.g. set_setting("agent_name", "9000") followed by
        // get_setting("agent_name") would come back as the *integer* 9000, not the string
        // "9000". get_setting's fallback-to-raw-string still covers old rows written by the
        // previous raw-string scheme, so this doesn't need a data migration.
        let val_str = value.to_string();
        let saved = self.connect().and_then(|conn| {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, val_str],
            )
        });
        // Said here because most callers are best-effort and drop the error: a setting that
        // silently did not save is a switch that reads as flipped and is not. The key only,
        // never the value -- some of these are API keys.
        if let Err(e) = &saved {
            eprintln!("[settings] {key} was not saved: {e}");
        }
        saved.map(|_| ())
    }

    pub fn get_setting(&self, key: &str) -> rusqlite::Result<Option<JsonValue>> {
        let conn = self.connect()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        // Falls back to treating the stored value as a plain string if it doesn't parse as
        // JSON -- covers rows written before this method always JSON-encoded (see
        // set_setting), so existing settings.db files don't need migrating.
        Ok(raw.map(|s| serde_json::from_str(&s).unwrap_or(JsonValue::String(s))))
    }

    pub fn get_setting_string(&self, key: &str, default: &str) -> String {
        match self.get_setting(key) {
            Ok(Some(JsonValue::String(s))) => s,
            Ok(Some(other)) => other.to_string(),
            _ => default.to_string(),
        }
    }

    /// Today's date and the time right now, in the machine's own timezone, as
    /// `("2026-09-14", "14:32")`.
    ///
    /// SQLite rather than a date crate: the database is already open on every path that
    /// needs this, and the alternative is a dependency carried into the binary for two
    /// strings. `localtime` matters -- a journal note filed under yesterday's date because
    /// the machine is west of UTC is a note the operator cannot find by looking for the day
    /// it happened on.
    /// The local calendar date a stored timestamp fell on, as `"2026-09-14"`.
    ///
    /// **A message's `timestamp` is UTC and a journal note's name is local, so one cannot be
    /// used to find the other without this.** The column defaults to `CURRENT_TIMESTAMP`,
    /// which SQLite writes in UTC, while `local_now` above deliberately asks for
    /// `localtime` -- for the reason its own comment gives, that a note filed under the
    /// wrong day is a note the operator cannot find.
    ///
    /// The gap is not hypothetical and it is not small where it bites. Measured: at UTC+2,
    /// a message sent at 00:30 local is stored as `2026-12-12 22:30`, so taking the date
    /// off the stamp gives the 12th while the note it was written to is named the 13th.
    /// West of UTC it goes the other way -- 19:30 in Los Angeles is stored as the next day.
    /// Either way the lookup misses, and a pointer that misses is no pointer at all.
    ///
    /// Converted by SQLite rather than arithmetic here, so this and `local_now` are the
    /// same conversion by construction and cannot drift apart over a timezone or a DST
    /// boundary. `None` when the text is not a timestamp SQLite recognises, which is the
    /// honest answer: a date guessed from an unparseable stamp would point somewhere wrong.
    pub fn local_date_of(&self, utc_timestamp: &str) -> Option<String> {
        self.connect()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT date(?1, 'localtime')",
                    params![utc_timestamp],
                    |row| row.get::<_, Option<String>>(0),
                )
            })
            .ok()
            .flatten()
    }

    /// What a conversation is called and when it began, for the note that stands for it in
    /// the vault.
    ///
    /// `started` is the local date and minute of its **first** message, taken from
    /// `MIN(timestamp)` over the transcript rather than from `sessions.created`: a session
    /// row is created by naming a conversation and may not exist at all, while a
    /// conversation that has anything in it always has a first message. Converted with the
    /// same `'localtime'` call `local_now` uses, because the name this ends up in sits
    /// beside day notes that `local_now` named, and two clocks would put them a day apart.
    ///
    /// The title is the operator's own when they have set one and the first line of what
    /// they said otherwise -- the same rule, and the same `summarise`, as the history list,
    /// so the name of a conversation does not depend on where it is being read.
    ///
    /// `None` when the conversation has no messages, which is the honest answer: it is not
    /// a conversation yet.
    pub fn conversation_identity(&self, session_id: &str) -> Option<(String, String)> {
        self.connect()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT strftime('%Y-%m-%d-%H%M', MIN(m.timestamp), 'localtime'), \
                            s.title, \
                            ( SELECT text FROM messages f \
                              WHERE f.session_id = ?1 AND f.sender = 'user' \
                              ORDER BY f.id LIMIT 1 ) \
                     FROM messages m \
                     LEFT JOIN sessions s ON s.id = ?1 \
                     WHERE m.session_id = ?1",
                    params![session_id],
                    |row| {
                        let started: Option<String> = row.get(0)?;
                        let title: Option<String> = row.get(1)?;
                        let first: Option<String> = row.get(2)?;
                        let title = match title {
                            Some(t) if !t.trim().is_empty() => t.trim().to_string(),
                            _ => summarise(first.as_deref().unwrap_or("")),
                        };
                        Ok(started.map(|s| (s, title)))
                    },
                )
            })
            .ok()
            .flatten()
    }

    pub fn local_now(&self) -> (String, String) {
        self.connect()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT date('now', 'localtime'), strftime('%H:%M', 'now', 'localtime')",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
            })
            .unwrap_or_else(|_| ("unknown-date".to_string(), "??:??".to_string()))
    }

    /// Today, written out the way a person would say it: `"Wednesday, 21 October 2026,
    /// 23:50 local time"`.
    ///
    /// This exists for the system prompt. A model's only sense of "now" is its training
    /// cutoff, so asked for the latest anything it answers for whatever year it was
    /// trained in -- which is how an operator in 2026 was told the most recent Grand Prix
    /// was in 2023. Telemetry already carries uptime and load; the one number that makes
    /// "latest" mean anything was the one missing.
    ///
    /// Spelled out rather than left as `2026-10-21`, and the weekday included, because a
    /// bare ISO date reads as data to be echoed while a sentence reads as a fact to reason
    /// from. Local time, for the same reason `local_now` is local: the operator's today is
    /// the one they are living in.
    pub fn local_date_sentence(&self) -> String {
        let parts = self.connect().and_then(|conn| {
            conn.query_row(
                "SELECT strftime('%w', 'now', 'localtime'), \
                        strftime('%d', 'now', 'localtime'), \
                        strftime('%m', 'now', 'localtime'), \
                        strftime('%Y', 'now', 'localtime'), \
                        strftime('%H:%M', 'now', 'localtime')",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                },
            )
        });

        let Ok((weekday, day, month, year, clock)) = parts else {
            // The date is unavailable rather than wrong. Saying so is better than a
            // confident fiction, which is the failure this whole function exists to stop.
            return "the current date is unavailable on this machine".to_string();
        };

        const WEEKDAYS: [&str; 7] = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ];
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];

        let named = |value: &str, names: &[&str], offset: usize| -> Option<String> {
            value
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(offset))
                .and_then(|n| names.get(n))
                .map(|s| s.to_string())
        };

        // A name we cannot resolve is dropped from the sentence rather than guessed at.
        let weekday = named(&weekday, &WEEKDAYS, 0)
            .map(|w| format!("{w}, "))
            .unwrap_or_default();
        let month = named(&month, &MONTHS, 1).unwrap_or(month);
        // Leading zero off the day: "21" and "02 November" is how a database writes a
        // date, not how anyone says one.
        let day = day.trim_start_matches('0');

        format!("{weekday}{day} {month} {year}, {clock} local time")
    }

    /// Removes a setting, so it falls back to its default. Used by undo, where "there was
    /// no value before" has to be restorable as faithfully as an old value would be.
    pub fn delete_setting(&self, key: &str) -> rusqlite::Result<()> {
        self.connect()?
            .execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        Ok(())
    }

    /// A stored boolean, tolerating the string forms ("true"/"false") that a settings
    /// payload from the frontend can carry for a checkbox.
    pub fn get_setting_bool(&self, key: &str, default: bool) -> bool {
        match self.get_setting(key) {
            Ok(Some(JsonValue::Bool(b))) => b,
            Ok(Some(JsonValue::String(s))) => match s.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                _ => default,
            },
            _ => default,
        }
    }

    /// A stored whole number, tolerating the string form a number typed into a settings
    /// field arrives as. Anything that is not a non-negative whole number -- a word, a
    /// negative, a fraction -- falls back to the default rather than being rounded into
    /// something the operator did not ask for.
    pub fn get_setting_u64(&self, key: &str, default: u64) -> u64 {
        match self.get_setting(key) {
            Ok(Some(JsonValue::Number(n))) => n.as_u64().unwrap_or(default),
            Ok(Some(JsonValue::String(s))) => s.trim().parse().unwrap_or(default),
            _ => default,
        }
    }

    /// Every stored setting as a single object, matching memory_db.py's
    /// get_all_settings -- used for the Settings modal's bulk load/save.
    pub fn get_all_settings(&self) -> rusqlite::Result<JsonValue> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |row| {
            let key: String = row.get(0)?;
            let raw: String = row.get(1)?;
            Ok((key, raw))
        })?;

        let mut map = serde_json::Map::new();
        for row in rows {
            let (key, raw) = row?;
            let value = serde_json::from_str(&raw).unwrap_or(JsonValue::String(raw));
            map.insert(key, value);
        }
        Ok(JsonValue::Object(map))
    }

    /// Which settings have actually been answered: the keys with a row of their own.
    ///
    /// **The distinction this restores.** `get_setting_bool(key, default)` collapses two
    /// quite different machines into one answer -- one where the operator chose this value,
    /// and one where nobody has ever been asked. The row is the only record of which, and
    /// every typed accessor above throws it away at the point of reading. So the Settings
    /// pane renders a declared default indistinguishably from a decision, and because it
    /// writes every field back on Save, the first Save of anything at all freezes that
    /// declared value into a real answer. That is the whole mechanism of the fault PR #261
    /// found in `tools_enabled`, and it will recur for as long as a default and a choice
    /// look the same on the wire.
    ///
    /// This is the fact a caller needs to tell them apart. It is sent alongside the
    /// settings and never inside them -- see the note in `commands::get_settings`.
    pub fn answered_settings(&self) -> rusqlite::Result<Vec<String>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT key FROM settings ORDER BY key")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect()
    }

    /// Records a tool call and returns its id. Every call is logged, mutating or not, and
    /// logged *before* it runs -- an action that panics or never returns still leaves a
    /// trace of having been attempted, which is the whole point of having the log.
    pub fn log_action(
        &self,
        tool: &str,
        args: &JsonValue,
        mutating: bool,
        status: ActionStatus,
        reason: Option<&str>,
        session_id: Option<&str>,
    ) -> rusqlite::Result<i64> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO action_log (tool, args_json, mutating, status, reason, session_id, turn) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, \
                     (SELECT MAX(id) FROM messages WHERE session_id = ?6 AND sender = 'user'))",
            params![
                tool,
                args.to_string(),
                mutating as i64,
                status.as_str(),
                reason,
                session_id
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Fills in how an action turned out. `undo` is stored only when the tool provides it.
    pub fn set_action_outcome(
        &self,
        id: i64,
        status: ActionStatus,
        result: Option<&str>,
        undo: Option<&JsonValue>,
        approved_by: Option<&str>,
    ) -> rusqlite::Result<()> {
        self.connect()?.execute(
            "UPDATE action_log SET status = ?2, result = ?3, undo_json = ?4, \
             approved_by = COALESCE(?5, approved_by) WHERE id = ?1",
            params![
                id,
                status.as_str(),
                result,
                undo.map(|u| u.to_string()),
                approved_by,
            ],
        )?;
        Ok(())
    }

    /// Records which door an action's go-ahead came through (`tools::consent::Approval`).
    ///
    /// Separate from `set_action_outcome`, and written *before* the tool runs rather than
    /// after it, for the same reason the log row itself goes in before the call: a tool
    /// that hangs or takes the process down with it must still leave behind how it came to
    /// be running. A route is also a fact about the answer, not about the result, so it
    /// should not wait on one.
    ///
    /// Written once. A second write would let a later caller restate how an earlier
    /// decision was made, which is the one thing this column exists to prevent, so the
    /// `IS NULL` guard is the point of the statement rather than an optimisation.
    pub fn set_action_route(&self, id: i64, via: &str) -> rusqlite::Result<()> {
        self.connect()?.execute(
            "UPDATE action_log SET approved_via = ?2 WHERE id = ?1 AND approved_via IS NULL",
            params![id, via],
        )?;
        Ok(())
    }

    /// Actions waiting for the operator, oldest first -- the order they should be answered
    /// in. Read from the table rather than from memory, so a proposal outlives a restart
    /// and can't be silently lost when the app is closed with a card still on screen.
    pub fn pending_actions(&self) -> rusqlite::Result<Vec<ActionRecord>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, ts, tool, args_json, mutating, status, result, undo_json, approved_by, reason, approved_via, \
             session_id \
             FROM action_log WHERE status = 'proposed' ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], action_from_row)?;
        rows.collect()
    }

    /// Rejects proposals older than `minutes`, and returns how many. An approval is
    /// consent to do a thing *now*: a card answered an hour later is answering a question
    /// about a machine that has moved on.
    pub fn expire_stale_proposals(&self, minutes: u32) -> rusqlite::Result<usize> {
        let changed = self.connect()?.execute(
            "UPDATE action_log SET status = 'rejected', result = 'expired before approval' \
             WHERE status = 'proposed' AND ts < datetime('now', ?1)",
            params![format!("-{minutes} minutes")],
        )?;
        Ok(changed)
    }

    /// Moves a proposal to `to`, and says whether this call was the one that did.
    ///
    /// The check and the change are one statement on purpose. Reading the status and then
    /// acting on it left a gap two approvals could both pass through -- a double click, the
    /// HUD and an undocked panel, the HUD and a browser -- and each then ran the tool. Only
    /// one caller can ever see `true` for a given row.
    pub fn claim_proposal(&self, id: i64, to: ActionStatus) -> rusqlite::Result<bool> {
        let changed = self.connect()?.execute(
            "UPDATE action_log SET status = ?2 WHERE id = ?1 AND status = 'proposed'",
            params![id, to.as_str()],
        )?;
        Ok(changed == 1)
    }

    /// What the operator last typed in a conversation, and when.
    pub fn last_user_message(&self, session_id: &str) -> rusqlite::Result<Option<Message>> {
        self.connect()?
            .query_row(
                "SELECT sender, text, timestamp, metadata FROM messages \
                 WHERE session_id = ?1 AND sender = 'user' ORDER BY id DESC LIMIT 1",
                params![session_id],
                |row| {
                    let metadata: Option<String> = row.get(3)?;
                    Ok(Message {
                        sender: row.get(0)?,
                        text: row.get(1)?,
                        timestamp: row.get(2)?,
                        mode: crate::turn_mode::of(metadata.as_deref())
                            .map(|mode| mode.key().to_string()),
                    })
                },
            )
            .optional()
    }

    /// The web searches and page reads that have actually run since `since` (a timestamp
    /// as this table writes them), or in the last ten minutes when there is none to give.
    /// Oldest first. With a conversation named, only that conversation's: another one
    /// running at the same time has its own hosts, and they vouch for nothing here.
    pub fn web_reads_since(
        &self,
        since: Option<&str>,
        session_id: Option<&str>,
    ) -> rusqlite::Result<Vec<ActionRecord>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, ts, tool, args_json, mutating, status, result, undo_json, approved_by, reason, approved_via, \
             session_id \
             FROM action_log \
             WHERE tool IN ('search_web', 'fetch_url') AND status = 'executed' \
               AND ts >= COALESCE(?1, datetime('now', '-10 minutes')) \
               AND (?2 IS NULL OR session_id = ?2) \
             ORDER BY id",
        )?;
        let rows = stmt.query_map(params![since, session_id], action_from_row)?;
        rows.collect()
    }

    /// The documents this conversation has read only part of, oldest first, as the marker
    /// line each read wrote.
    ///
    /// Read back out of the step record rather than kept anywhere new: `action_log` has
    /// held every executed call's result since it was written, and a truncated read is
    /// already in there with its session id. The same reasoning as `web_reads_since`
    /// above -- what vouches for a claim about what was read is the row that did the
    /// reading.
    ///
    /// Only this conversation's: another one reading the same file in another window has
    /// its own budget and its own cut, and telling this model about that one would be a
    /// fact about a document it has not seen.
    pub fn partial_reads_in(
        &self,
        session_id: &str,
        limit: usize,
    ) -> rusqlite::Result<Vec<String>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT result FROM action_log \
             WHERE session_id = ?1 AND status = 'executed' AND result LIKE ?2 \
             ORDER BY id ASC",
        )?;
        let marker = format!("%{}%", crate::tools::PARTIAL_MARKER);
        let rows = stmt.query_map(params![session_id, marker], |row| {
            row.get::<_, Option<String>>(0)
        })?;
        /* Newest wins and the order is kept: the same document read twice is one fact, and
        the second read is the one that says how much of it this conversation has. A
        `BTreeMap` would sort by path and lose the order the reads happened in, which is the
        order the operator remembers them in. */
        let mut seen: Vec<(String, String)> = Vec::new();
        for result in rows {
            let Some(result) = result? else { continue };
            let Some(line) = crate::tools::partial_line_in(&result) else {
                continue;
            };
            let subject = crate::tools::partial_subject(line)
                .unwrap_or(line)
                .to_string();
            let line = line.to_string();
            match seen.iter_mut().find(|(s, _)| *s == subject) {
                Some(slot) => slot.1 = line,
                None => seen.push((subject, line)),
            }
        }
        // The newest few, in the order they happened. A conversation that has read twenty
        // documents in part has a bigger problem than this block can state, and twenty
        // lines of prompt is the budget this exists to protect.
        let from = seen.len().saturating_sub(limit);
        Ok(seen[from..].iter().map(|(_, line)| line.clone()).collect())
    }

    pub fn get_action(&self, id: i64) -> rusqlite::Result<Option<ActionRecord>> {
        self.connect()?
            .query_row(
                "SELECT id, ts, tool, args_json, mutating, status, result, undo_json, approved_by, reason, approved_via, \
             session_id \
                 FROM action_log WHERE id = ?1",
                params![id],
                action_from_row,
            )
            .optional()
    }

    /// The turn this conversation was in the middle of when the app stopped, if it was.
    ///
    /// A turn stores its question first and its answer last, so a conversation whose newest
    /// message is the operator's has a question nobody answered. When tools ran for that
    /// question the log still holds what they did -- written as they finished, which is the
    /// only reason this can be answered at all. The steps are the log's rows for this
    /// conversation made for that question; nothing about a turn is kept
    /// anywhere else, so none of it can be stale against the transcript.
    ///
    /// A step belongs to the turn by the `turn` column -- the id of the question it was made
    /// for -- not by when it happened, so a question asked in the same second as the last
    /// turn's final tool cannot inherit that tool's result.
    ///
    /// `None` when there is nothing to carry on: the last word was an answer, no tool ran,
    /// or something is still waiting on the operator (that card is the way forward, and a
    /// second route would let a turn be answered twice).
    pub fn interrupted_turn(&self, session_key: &str) -> rusqlite::Result<Option<InterruptedTurn>> {
        let conn = self.connect()?;
        let last: Option<(i64, String, String, String)> = conn
            .query_row(
                "SELECT id, sender, text, timestamp FROM messages \
                 WHERE session_id = ?1 ORDER BY id DESC LIMIT 1",
                params![session_key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((question, sender, asked, asked_at)) = last else {
            return Ok(None);
        };
        if sender != "user" {
            return Ok(None);
        }
        let mut stmt = conn.prepare(
            "SELECT id, ts, tool, args_json, mutating, status, result, undo_json, approved_by, reason, approved_via, \
             session_id \
             FROM action_log WHERE session_id = ?1 AND turn = ?2 ORDER BY id ASC",
        )?;
        let rows: Vec<ActionRecord> = stmt
            .query_map(params![session_key, question], action_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        if rows.iter().any(|r| r.status == ActionStatus::Proposed) {
            return Ok(None);
        }
        // Every row of the turn that is no longer waiting. A declined or reversed step is
        // part of what happened -- left out, the model would be told only the earlier
        // results and would ask for the declined thing again.
        let steps: Vec<ActionRecord> = rows;
        if steps.is_empty() {
            return Ok(None);
        }
        Ok(Some(InterruptedTurn {
            asked,
            asked_at,
            steps,
        }))
    }

    /// Most recent first -- the order an operator reading back what happened wants.
    pub fn recent_actions(&self, limit: u32) -> rusqlite::Result<Vec<ActionRecord>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, ts, tool, args_json, mutating, status, result, undo_json, approved_by, reason, approved_via, \
             session_id \
             FROM action_log ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], action_from_row)?;
        rows.collect()
    }

    /// Actual coding-engine tool events for one task, newest first.
    pub fn code_actions(
        &self,
        session_id: &str,
        limit: u32,
    ) -> rusqlite::Result<Vec<ActionRecord>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, ts, tool, args_json, mutating, status, result, undo_json, approved_by, reason, approved_via, session_id \
             FROM action_log WHERE session_id = ?1 AND tool LIKE 'code_engine:%' \
             ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![session_id, limit.min(500)], action_from_row)?;
        rows.collect()
    }

    /// The database file itself. `MemoryDb` is a path and opens a connection per call, so
    /// this is how another thread gets a handle of its own on the same database.
    pub fn path(&self) -> &Path {
        &self.db_path
    }

    /// The directory the database lives in, which is also where hand-editable companion
    /// files (the model price list) are looked for.
    pub fn dir(&self) -> Option<&Path> {
        self.db_path.parent()
    }

    /// Folds one reply into a model's running benchmark.
    ///
    /// Only replies whose token count and generation time both came from the provider
    /// should reach this -- see `LlmEngine::record_benchmark_sample`. A sample built on a
    /// character-count guess, or timed by a wall clock that includes loading the model off
    /// disk, would make the scoreboard slower and less true the more it was used.
    ///
    /// Totals rather than a running average, because the average has to be token-weighted
    /// to mean anything. Averaging the per-reply rates instead would let a four-token
    /// "Yes." -- whose rate is mostly measurement noise -- count for as much as a
    /// five-hundred-token essay.
    pub fn record_benchmark(
        &self,
        provider: &str,
        model: &str,
        completion_tokens: u64,
        generation_seconds: f64,
        wall_seconds: f64,
    ) -> rusqlite::Result<()> {
        // is_finite before the comparison, because a NaN duration compares false against
        // everything -- including `<= 0.0` -- and would otherwise sail through to divide
        // into a speed of NaN and sit at the top of a board ordered by speed.
        if completion_tokens == 0 || !generation_seconds.is_finite() || generation_seconds <= 0.0 {
            return Ok(());
        }
        let tps = completion_tokens as f64 / generation_seconds;
        /* A wall clock that came back as nothing, or as less than the generation it
        contains, is not a reading -- it is a clock that was not running. Stored as zero,
        which `benchmarks` reads as "no figure" rather than as an instant answer. */
        let wall = if wall_seconds.is_finite() && wall_seconds >= generation_seconds {
            wall_seconds
        } else {
            0.0
        };
        let timed = u64::from(wall > 0.0);
        self.connect()?.execute(
            "INSERT INTO model_benchmarks
                 (provider, model, samples, completion_tokens, generation_seconds, wall_seconds, timed_samples, best_tps, last_tps, last_used)
             VALUES (?1, ?2, 1, ?3, ?4, ?6, ?7, ?5, ?5, CURRENT_TIMESTAMP)
             ON CONFLICT(provider, model) DO UPDATE SET
                 samples = samples + 1,
                 completion_tokens = completion_tokens + ?3,
                 generation_seconds = generation_seconds + ?4,
                 wall_seconds = wall_seconds + ?6,
                 timed_samples = timed_samples + ?7,
                 best_tps = MAX(best_tps, ?5),
                 last_tps = ?5,
                 last_used = CURRENT_TIMESTAMP",
            params![
                provider,
                model,
                completion_tokens,
                generation_seconds,
                tps,
                wall,
                timed
            ],
        )?;
        Ok(())
    }

    /// Writes down what a provider last said about its own allowance.
    ///
    /// One row per provider, replaced outright. There is no history kept and no averaging
    /// done, because unlike `model_benchmarks` this is not a measurement that gets better
    /// with more samples -- it is a balance, and an old balance is not evidence about the
    /// current one. The row is the last thing the provider said, and nothing else.
    pub fn record_provider_headroom(&self, provider: &str, stored: Stored) -> rusqlite::Result<()> {
        let reading = stored.reading;
        self.connect()?.execute(
            "INSERT INTO provider_ledger
                 (provider, requests_left, requests_limit, requests_reset_seconds,
                  tokens_left, tokens_limit, tokens_reset_seconds,
                  refused_for_seconds, seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(provider) DO UPDATE SET
                 requests_left = ?2,
                 requests_limit = ?3,
                 requests_reset_seconds = ?4,
                 tokens_left = ?5,
                 tokens_limit = ?6,
                 tokens_reset_seconds = ?7,
                 refused_for_seconds = ?8,
                 seen_at = ?9",
            params![
                provider,
                reading.requests_left,
                reading.requests_limit,
                reading.requests_reset_in,
                reading.tokens_left,
                reading.tokens_limit,
                reading.tokens_reset_in,
                reading.refused_for,
                stored.seen_at,
            ],
        )?;
        Ok(())
    }

    /// What one provider last said, or None if it has never said anything.
    ///
    /// A missing row and a failed read are the same answer on purpose: both mean nothing is
    /// known, and `ledger::standing` turns "nothing known" into the behaviour this program
    /// had before the ledger existed. A database error here must not be able to refuse a
    /// provider.
    pub fn provider_headroom(&self, provider: &str) -> Option<Stored> {
        let conn = self.connect().ok()?;
        conn.query_row(
            "SELECT requests_left, requests_limit, requests_reset_seconds,
                    tokens_left, tokens_limit, tokens_reset_seconds,
                    refused_for_seconds, seen_at
             FROM provider_ledger WHERE provider = ?1",
            params![provider],
            |row| {
                Ok(Stored {
                    reading: Reading {
                        requests_left: row.get(0)?,
                        requests_limit: row.get(1)?,
                        requests_reset_in: row.get(2)?,
                        tokens_left: row.get(3)?,
                        tokens_limit: row.get(4)?,
                        tokens_reset_in: row.get(5)?,
                        refused_for: row.get(6)?,
                    },
                    seen_at: row.get(7)?,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Forgets what a provider said, because it was said by a connection that no longer
    /// exists.
    ///
    /// A row is a statement about one key at one address, but it is filed under the
    /// provider, which is the only thing the response itself identifies. So when the key or
    /// the address changes, the row stops describing anything: the operator who pastes a
    /// fresh key *because* the old one ran out would otherwise be told, by the allowance
    /// their previous key reported, that the new one has nothing left -- and Auto would go
    /// on keeping turns local until a window they never used had run its course.
    ///
    /// Forgetting rather than re-keying the row by credential, deliberately. Tying a stored
    /// balance to a key would mean keeping something derived from a secret in a table the
    /// secrets deliberately do not live in, and the thing being protected is worth less than
    /// that: one unmetered request, after which the provider says what the new key has.
    pub fn forget_provider_headroom(&self, provider: &str) -> rusqlite::Result<()> {
        self.connect()?.execute(
            "DELETE FROM provider_ledger WHERE provider = ?1",
            params![provider],
        )?;
        Ok(())
    }

    /// Everything the Profile pane counts, in one pass over the messages table.
    ///
    /// Timestamps are stored as UTC (`CURRENT_TIMESTAMP`), so every date here is converted
    /// with SQLite's `localtime` modifier: a conversation at eleven at night should count
    /// towards that evening, not the next morning in Greenwich.
    pub fn usage_totals(&self) -> rusqlite::Result<UsageTotals> {
        let conn = self.connect()?;
        let (conversations, messages, sent, first_day) = conn.query_row(
            "SELECT COUNT(DISTINCT session_id), COUNT(*), \
                    COALESCE(SUM(sender = 'user'), 0), \
                    MIN(DATE(timestamp, 'localtime')) \
             FROM messages",
            [],
            |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, u32>(1)?,
                    row.get::<_, u32>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )?;
        let longest_chat = conn
            .query_row(
                "SELECT COUNT(*) AS n FROM messages GROUP BY session_id ORDER BY n DESC LIMIT 1",
                [],
                |row| row.get::<_, u32>(0),
            )
            .optional()?
            .unwrap_or(0);
        Ok(UsageTotals {
            conversations,
            messages,
            sent,
            received: messages.saturating_sub(sent),
            first_day,
            longest_chat,
        })
    }

    /// Messages per local day over the last `days` days, oldest first. Days with nothing on
    /// them are left out rather than returned as zeroes -- the caller draws the empty ones.
    pub fn daily_message_counts(&self, days: u32) -> rusqlite::Result<Vec<DayCount>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT DATE(timestamp, 'localtime') AS day, COUNT(*) \
             FROM messages \
             WHERE DATE(timestamp, 'localtime') >= DATE('now', 'localtime', ?1) \
             GROUP BY day ORDER BY day",
        )?;
        let offset = format!("-{days} days");
        let rows = stmt.query_map(params![offset], |row| {
            Ok(DayCount {
                day: row.get(0)?,
                messages: row.get(1)?,
            })
        })?;
        rows.collect()
    }

    /// Every model this machine has measured, **quickest to answer first**.
    ///
    /// The ordering used to be the token-weighted rate, which answers "how fast does this
    /// machine generate" -- a true statement about the hardware and the wrong answer to
    /// "which of these should I use". A thinking model that spends two thousand tokens
    /// before its first useful word tops a board ordered by rate while keeping somebody
    /// waiting seventeen seconds for four fields. So the order is the wait, and the rate
    /// stays on the row as the hardware reading it honestly is.
    ///
    /// Rows with no wall clock recorded sort last rather than first: zero seconds is
    /// "never measured", and sorting it as an instant answer would put every row written
    /// before this column at the top.
    pub fn benchmarks(&self) -> rusqlite::Result<Vec<ModelBenchmark>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT provider, model, samples, completion_tokens, generation_seconds, best_tps, last_tps, last_used, wall_seconds, timed_samples \
             FROM model_benchmarks WHERE generation_seconds > 0 \
             ORDER BY CASE WHEN timed_samples > 0 THEN 0 ELSE 1 END, \
                      CASE WHEN timed_samples > 0 THEN wall_seconds / timed_samples END ASC, \
                      (completion_tokens / generation_seconds) DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let completion_tokens: u64 = row.get(3)?;
            let generation_seconds: f64 = row.get(4)?;
            let samples: u64 = row.get(2)?;
            let wall_seconds: f64 = row.get(8)?;
            // Only the replies whose wait was actually taken. See the column's comment:
            // `samples` can be larger, and dividing by it would invent a shorter wait.
            let timed_samples: u64 = row.get(9)?;
            let round = |v: f64| (v * 10.0).round() / 10.0;
            Ok(ModelBenchmark {
                provider: row.get(0)?,
                model: row.get(1)?,
                samples,
                completion_tokens,
                average_tps: round(completion_tokens as f64 / generation_seconds),
                average_wall_secs: (timed_samples > 0)
                    .then(|| round(wall_seconds / timed_samples as f64)),
                tokens_per_reply: if samples > 0 {
                    (completion_tokens as f64 / samples as f64).round()
                } else {
                    0.0
                },
                best_tps: round(row.get(5)?),
                last_tps: round(row.get(6)?),
                last_used: row.get(7)?,
            })
        })?;
        rows.collect()
    }

    /// Throws the scoreboard away. The readings are about a machine, and a machine changes
    /// -- new graphics card, a different quantisation of the same model, Ollama updated --
    /// so there has to be a way to stop averaging the old one in with the new.
    pub fn clear_benchmarks(&self) -> rusqlite::Result<()> {
        self.connect()?
            .execute("DELETE FROM model_benchmarks", [])?;
        Ok(())
    }
}

/// Stored JSON that no longer parses (a hand-edited row, a schema change) becomes Null
/// rather than failing the whole read -- a corrupt row shouldn't hide the rest of the log.
fn action_from_row(row: &rusqlite::Row) -> rusqlite::Result<ActionRecord> {
    let args_raw: String = row.get(3)?;
    let undo_raw: Option<String> = row.get(7)?;
    let status_raw: String = row.get(5)?;
    Ok(ActionRecord {
        id: row.get(0)?,
        timestamp: row.get(1)?,
        tool: row.get(2)?,
        args: serde_json::from_str(&args_raw).unwrap_or(JsonValue::Null),
        mutating: row.get::<_, i64>(4)? != 0,
        status: ActionStatus::from_str(&status_raw),
        result: row.get(6)?,
        undo: undo_raw.and_then(|u| serde_json::from_str(&u).ok()),
        approved_by: row.get(8)?,
        reason: row.get(9)?,
        approved_via: row.get(10)?,
        preview: None,
        always_allowable: None,
        session_id: row.get(11)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // A real temp file per test, not ":memory:" -- see the warning on MemoryDb::open.
    fn temp_db(name: &str) -> MemoryDb {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("aether1_test_{name}_{}_{n}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(path).expect("temp db should open")
    }

    #[test]
    fn every_database_has_an_owner_the_moment_it_is_opened() {
        // Nothing else works without this row: it is what the loopback path resolves to and
        // what everything written before members existed belongs to.
        let db = temp_db("members_owner_seeded");
        let owner = db.owner();
        assert_eq!(owner.id, members::OWNER_ID);
        assert_eq!(owner.authority, Authority::Owner);
        assert_eq!(db.members().unwrap().len(), 1);
    }

    #[test]
    fn opening_the_same_database_twice_does_not_make_a_second_owner() {
        // Two processes open this file -- the window and `--serve` -- and `migrate` runs on
        // every open, so the seed has to be idempotent.
        let db = temp_db("members_owner_once");
        let path = db.db_path.clone();
        let again = MemoryDb::open(&path).unwrap();
        assert_eq!(again.members().unwrap().len(), 1);
    }

    #[test]
    fn a_new_member_can_approve_nothing_until_the_owner_says_so() {
        let db = temp_db("members_default_authority");
        let millie = db.add_member("Millie").unwrap();
        assert_eq!(millie.authority, Authority::Member);
        assert!(!millie.authority.may_approve());
        assert!(!millie.authority.may_write_settings());

        // And raising it is a separate, deliberate act.
        assert!(db
            .set_member_authority(&millie.id, Authority::Owner)
            .unwrap());
        assert_eq!(
            db.member(&millie.id).unwrap().unwrap().authority,
            Authority::Owner
        );
    }

    #[test]
    fn an_admin_survives_a_round_trip_through_the_database() {
        // The `authority` column holds the word, not a number, so a third rung needs no
        // migration -- but it does need the word to come back as itself. A row that went in
        // as `admin` and came back as `member` would silently take a yes away from
        // somebody who had been given one.
        let db = temp_db("members_admin_round_trip");
        let steph = db.add_member("Steph").unwrap();
        assert!(db
            .set_member_authority(&steph.id, Authority::Admin)
            .unwrap());

        let read = db.member(&steph.id).unwrap().unwrap();
        assert_eq!(read.authority, Authority::Admin);
        assert!(read.authority.may_approve());
        assert!(read.authority.may_write_settings());
        // The one thing the word still has to carry: an admin is not the owner.
        assert!(!read.authority.may_change_the_household());

        // And through the whole list, which is what the Household pane draws from.
        let listed = db.members().unwrap();
        let hers = listed.iter().find(|m| m.id == steph.id).unwrap();
        assert_eq!(hers.authority, Authority::Admin);

        // Lowering again is the same call with the other word, and takes the yes back.
        assert!(db
            .set_member_authority(&steph.id, Authority::Member)
            .unwrap());
        assert!(!db
            .member(&steph.id)
            .unwrap()
            .unwrap()
            .authority
            .may_approve());
    }

    #[test]
    fn the_owners_own_row_cannot_be_demoted_or_removed() {
        // A house with nobody who can approve anything cannot approve putting one back.
        let db = temp_db("members_owner_immovable");
        assert!(!db
            .set_member_authority(members::OWNER_ID, Authority::Member)
            .unwrap());
        assert!(!db.remove_member(members::OWNER_ID).unwrap());
        assert_eq!(db.owner().authority, Authority::Owner);
    }

    #[test]
    fn removing_a_member_does_not_delete_what_they_wrote() {
        // The one mistake in this file that could not be undone. Their rows stay, owned by
        // an id that no longer resolves, which is how an owner who removed the wrong person
        // puts them back.
        let db = temp_db("members_removal_keeps_rows");
        let millie = db.add_member("Millie").unwrap();
        db.add_message("millies-chat", "user", "hello").unwrap();
        assert!(db.remove_member(&millie.id).unwrap());
        assert!(db.member(&millie.id).unwrap().is_none());
        assert_eq!(db.get_messages("millies-chat", 10).unwrap().len(), 1);

        // Put back under the same name; the id is new, which is the honest outcome -- it is
        // a new member, and what the old one wrote is still there to be reassigned.
        let again = db.add_member("Millie").unwrap();
        assert_ne!(again.id, millie.id);
    }

    #[test]
    fn a_renamed_member_keeps_their_id() {
        // Everything they own is filed under the id, so a rename must not move any of it.
        let db = temp_db("members_rename");
        let millie = db.add_member("Millie").unwrap();
        db.rename_member(&millie.id, "Amelia").unwrap();
        let after = db.member(&millie.id).unwrap().unwrap();
        assert_eq!(after.id, millie.id);
        assert_eq!(after.name, "Amelia");
    }

    #[test]
    fn a_name_is_tidied_on_the_way_in() {
        let db = temp_db("members_tidy_name");
        let member = db.add_member("  Millie \n Jones  ").unwrap();
        assert_eq!(member.name, "Millie Jones");
    }

    #[test]
    fn the_owner_is_listed_first_whoever_else_lives_here() {
        // The one row that cannot be removed belongs where it does not move when somebody
        // is added -- a list of a household is read by a person looking for themselves.
        let db = temp_db("members_owner_first");
        db.rename_member(members::OWNER_ID, "Trident").unwrap();
        db.add_member("Amelia").unwrap();
        db.add_member("Millie").unwrap();
        let names: Vec<String> = db
            .members()
            .unwrap()
            .into_iter()
            .map(|member| member.name)
            .collect();
        assert_eq!(names, vec!["Trident", "Amelia", "Millie"]);
    }

    #[test]
    fn an_authority_word_this_build_does_not_know_reads_as_the_weakest_one() {
        // A row written by a later build must not read as more authority than this build
        // can reason about. Written straight to the table, which is the only way to get
        // such a row in.
        let db = temp_db("members_unknown_authority");
        let millie = db.add_member("Millie").unwrap();
        db.connect()
            .unwrap()
            .execute(
                "UPDATE members SET authority = 'archmage' WHERE id = ?1",
                params![millie.id],
            )
            .unwrap();
        assert_eq!(
            db.member(&millie.id).unwrap().unwrap().authority,
            Authority::Member
        );
    }

    #[test]
    fn the_totals_count_both_sides_of_every_conversation() {
        let db = temp_db("usage_totals");
        db.add_message("default", "user", "hello there").unwrap();
        db.add_message("default", "halcy", "hello yourself")
            .unwrap();
        db.add_message("default", "user", "still here").unwrap();
        db.add_message("c9", "user", "second room").unwrap();

        let totals = db.usage_totals().unwrap();
        assert_eq!(totals.conversations, 2);
        assert_eq!(totals.messages, 4);
        assert_eq!(totals.sent, 3);
        assert_eq!(totals.received, 1);
        assert_eq!(totals.longest_chat, 3);
        assert!(totals.first_day.is_some());
    }

    #[test]
    fn an_install_nothing_was_said_in_counts_zero_rather_than_failing() {
        let db = temp_db("usage_totals_empty");
        let totals = db.usage_totals().unwrap();
        assert_eq!((totals.conversations, totals.messages), (0, 0));
        assert_eq!(totals.longest_chat, 0);
        assert!(totals.first_day.is_none());
        assert!(db.daily_message_counts(308).unwrap().is_empty());
    }

    /// Today's messages land on today, and the count is per day rather than per message --
    /// the activity grid is drawn straight off these rows.
    #[test]
    fn the_daily_counts_put_todays_messages_on_todays_date() {
        let db = temp_db("daily_counts");
        db.add_message("default", "user", "one").unwrap();
        db.add_message("default", "halcy", "two").unwrap();

        let counts = db.daily_message_counts(308).unwrap();
        assert_eq!(counts.len(), 1);
        assert_eq!(counts[0].messages, 2);
        assert_eq!(counts[0].day, db.local_now().0);
    }

    #[test]
    fn a_conversation_appears_because_something_was_said_in_it() {
        let db = temp_db("sessions_derived");
        db.add_message("default", "user", "hello there").unwrap();
        db.add_message("default", "halcy", "hello yourself")
            .unwrap();
        db.add_message("c9", "user", "second room").unwrap();

        let rows = db.list_sessions(50).unwrap();
        assert_eq!(rows.len(), 2, "two sessions have messages in them");
        assert_eq!(rows[0].id, "c9", "newest activity first");
        assert_eq!(rows[0].title, "second room", "the opening line names it");
        assert!(!rows[0].named, "nobody named it, so this is the fallback");
        let older = &rows[1];
        assert_eq!(older.messages, 2, "both sides of the exchange are counted");
        assert_eq!(
            older.title, "hello there",
            "the title is the first thing the operator said, not the reply"
        );
    }

    #[test]
    fn a_name_survives_and_an_empty_name_gives_the_first_line_back() {
        let db = temp_db("sessions_title");
        db.add_message("c1", "user", "how do I mount a drive")
            .unwrap();

        db.set_session_title("c1", "  Disk notes  ").unwrap();
        let rows = db.list_sessions(50).unwrap();
        assert_eq!(rows[0].title, "Disk notes", "trimmed, and the operator's");
        assert!(rows[0].named);

        db.set_session_title("c1", "   ").unwrap();
        let rows = db.list_sessions(50).unwrap();
        assert_eq!(
            rows[0].title, "how do I mount a drive",
            "clearing the name falls back rather than leaving a blank row"
        );
        assert!(!rows[0].named);
    }

    #[test]
    fn deleting_a_conversation_takes_its_words_with_it() {
        let db = temp_db("sessions_delete");
        db.add_message("c1", "user", "keep me").unwrap();
        db.add_message("c2", "user", "delete me").unwrap();
        db.set_session_title("c2", "Doomed").unwrap();

        db.delete_session("c2").unwrap();

        let rows = db.list_sessions(50).unwrap();
        assert_eq!(rows.len(), 1, "only the survivor is listed");
        assert_eq!(rows[0].id, "c1");
        assert!(
            db.get_messages("c2", 50).unwrap().is_empty(),
            "a conversation asked to be gone leaves no transcript behind"
        );
    }

    /// **A piece of work in AETHER CODE is not one of the companion's conversations.**
    ///
    /// Found while wiring Chat into a task, and it was already true before that: the owner's
    /// list excluded the member sigil and nothing else, so the coding panel's transcripts
    /// -- `aether-code` and one key per task under it -- have been in the history list
    /// beside the operator's chats since the panel was written, titled by whatever was first
    /// asked of a coding model. Opening one put a coding conversation in the chat window
    /// under the companion's name.
    #[test]
    fn the_coding_panels_transcripts_are_not_in_the_conversation_list() {
        let db = temp_db("sessions_code");
        db.add_message("default", "user", "how do I mount a drive")
            .unwrap();
        db.add_message(crate::code_chat::SESSION_ID, "user", "why is the build red")
            .unwrap();
        db.add_message(
            &format!("{}-t19ab", crate::code_chat::SESSION_ID),
            "user",
            "fix the failing test",
        )
        .unwrap();

        let rows = db.list_sessions(50).unwrap();
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            vec!["default"],
            "only the companion's own conversation is listed"
        );
        // And the words are still there: this is a list that leaves them out, not a delete.
        assert_eq!(
            db.get_messages(crate::code_chat::SESSION_ID, 50)
                .unwrap()
                .len(),
            1
        );
    }

    /// The mode a turn was said in survives the round trip, and a turn stored without one
    /// comes back without one. The second half is the half that matters: every row written
    /// before today is untagged, and reading those as either mode would put a confident mark
    /// on something nobody recorded.
    #[test]
    fn a_turn_remembers_which_mode_it_was_said_in() {
        let db = temp_db("messages_mode");
        db.add_message_in(
            "w",
            "user",
            "why is it red",
            Some(crate::turn_mode::Mode::Chat),
        )
        .unwrap();
        db.add_message_in("w", "agent", "line 9", Some(crate::turn_mode::Mode::Code))
            .unwrap();
        db.add_message("w", "user", "said before modes existed")
            .unwrap();

        let rows = db.get_messages("w", 50).unwrap();
        assert_eq!(rows[0].mode.as_deref(), Some("chat"));
        assert_eq!(rows[1].mode.as_deref(), Some("code"));
        assert_eq!(rows[2].mode, None, "untagged is untagged, not a default");
    }

    #[test]
    fn each_space_lists_only_its_own_conversations() {
        // The one query that reads across stored keys, so the one that has to be shown to
        // keep a member's history out of the owner's list and the owner's out of theirs.
        let db = temp_db("sessions_spaces");
        db.add_message("default", "user", "the owner's").unwrap();
        db.add_message("@m1f/default", "user", "Millie's").unwrap();
        db.add_message("@m2a/default", "user", "Ben's").unwrap();
        db.add_message("@household/default", "user", "the kitchen's")
            .unwrap();

        let owner = db.list_sessions(50).unwrap();
        assert_eq!(owner.len(), 1);
        assert_eq!(owner[0].title, "the owner's");

        let millie = db.list_sessions_in(Some("@m1f/"), 50).unwrap();
        assert_eq!(millie.len(), 1);
        assert_eq!(millie[0].id, "@m1f/default");
        assert_eq!(millie[0].title, "Millie's");

        let house = db.list_sessions_in(Some("@household/"), 50).unwrap();
        assert_eq!(house.len(), 1);
        assert_eq!(house[0].title, "the kitchen's");

        // A prefix is matched as text, not as a pattern: `_` and `%` mean nothing here.
        assert!(db.list_sessions_in(Some("@m_f/"), 50).unwrap().is_empty());
        assert!(db.list_sessions_in(Some("@%"), 50).unwrap().is_empty());
    }

    /// The window is capped and the offset is not -- the difference between the two is what
    /// a turn has to own up to leaving out, and where in the conversation the rows it does
    /// hold actually sit.
    ///
    /// #359 and #360 each added a count helper of their own for these two readings of the
    /// same number; this is the one call that serves both, and it serves them from one
    /// transaction so that they cannot disagree.
    #[test]
    fn a_conversation_is_counted_past_what_a_turn_reads_back() {
        let db = temp_db("history_count");
        for i in 0..45 {
            db.add_message("c1", "user", &format!("question {i}"))
                .unwrap();
        }
        db.add_message("c2", "user", "somebody else's").unwrap();

        let (rows, before) = db.history_window("c1", 40).unwrap();
        assert_eq!(rows.len(), 40, "the read is capped");
        assert_eq!(before, 5, "and the five it could not reach are counted");
        assert_eq!(
            rows[0].text, "question 5",
            "the offset belongs to this window's oldest row"
        );
        assert_eq!(before + rows.len(), 45, "which is the whole conversation");

        let (rows, before) = db.history_window("c2", 40).unwrap();
        assert_eq!((rows.len(), before), (1, 0), "one conversation only");
        let (rows, before) = db.history_window("never-spoken", 40).unwrap();
        assert_eq!((rows.len(), before), (0, 0));
    }

    #[test]
    fn one_conversation_cannot_see_another() {
        let db = temp_db("sessions_isolation");
        db.add_message("c1", "user", "my bank pin is 1234").unwrap();
        db.add_message("c2", "user", "what is the weather").unwrap();

        let seen = db.get_messages("c2", 50).unwrap();
        assert_eq!(seen.len(), 1, "only this conversation's own history");
        assert_eq!(seen[0].text, "what is the weather");
    }

    #[test]
    fn a_long_opening_line_is_cut_on_a_character_not_a_byte() {
        // Every one of these is multi-byte, so a byte-index truncation would panic.
        let long = "\u{e9}".repeat(200);
        let cut = summarise(&long);
        assert_eq!(
            cut.chars().count(),
            49,
            "48 characters plus the ellipsis that says there is more"
        );
        assert!(cut.ends_with('\u{2026}'));

        assert_eq!(
            summarise("  what   is\n  this  "),
            "what is this",
            "a title is one line, however the message was typed"
        );
        assert_eq!(summarise(""), "New conversation");
    }

    #[test]
    fn a_model_accumulates_across_replies() {
        let db = temp_db("bench_accumulate");
        // 100 tokens in 10s, then 300 in 10s: 400 tokens across 20 seconds.
        db.record_benchmark("Ollama", "mistral:latest", 100, 10.0, 11.0)
            .unwrap();
        db.record_benchmark("Ollama", "mistral:latest", 300, 10.0, 11.0)
            .unwrap();

        let board = db.benchmarks().unwrap();
        assert_eq!(board.len(), 1, "the same model is one row, not two");
        assert_eq!(board[0].samples, 2);
        assert_eq!(board[0].completion_tokens, 400);
        assert_eq!(board[0].average_tps, 20.0, "400 tokens over 20 seconds");
        assert_eq!(board[0].best_tps, 30.0, "the faster of the two readings");
        assert_eq!(board[0].last_tps, 30.0);
    }

    /// The average has to be token-weighted. A four-token "Yes." is mostly measurement
    /// noise, and averaging the per-reply *rates* would let it count for as much as the
    /// long reply that actually says what the model can do.
    #[test]
    fn the_average_is_weighted_by_tokens_not_by_reply() {
        let db = temp_db("bench_weighted");
        db.record_benchmark("Ollama", "m", 1000, 100.0, 101.0)
            .unwrap(); // 10 tok/s over a long reply
        db.record_benchmark("Ollama", "m", 4, 0.02, 1.02).unwrap(); //  200 tok/s over four tokens

        let board = db.benchmarks().unwrap();
        // Weighted: 1004 tokens / 100.02s ~= 10.0. Unweighted it would be about 105.
        assert_eq!(board[0].average_tps, 10.0);
    }

    /// The case the board used to get backwards, with the figures ZEROTH measured on an
    /// 8 GB card: Ministral answered a four-field extraction in about a second with 25
    /// tokens, and a thinking model took 17.59 seconds over two thousand. Ranked by rate
    /// the thinking model is 4.5x ahead; ranked by what the operator waits it is last.
    #[test]
    fn the_model_that_answers_quickest_is_first_even_when_it_generates_slowest() {
        let db = temp_db("bench_overthink");
        db.record_benchmark("Ollama", "ministral", 25, 1.0, 1.1)
            .unwrap();
        db.record_benchmark("Ollama", "qwen3-thinking", 2000, 17.59, 17.7)
            .unwrap();

        let board = db.benchmarks().unwrap();
        assert_eq!(board[0].model, "ministral", "the wait is the ranking");
        assert!(
            board[0].average_tps < board[1].average_tps,
            "and it is first despite generating slower: {} v {}",
            board[0].average_tps,
            board[1].average_tps
        );
        assert_eq!(board[0].tokens_per_reply, 25.0);
        assert_eq!(board[1].tokens_per_reply, 2000.0, "the overthink tax");
        assert_eq!(board[0].average_wall_secs, Some(1.1));
    }

    /// A row from before the column existed has no wait, and saying nothing is the only
    /// honest thing to say about it -- zero seconds would put it at the top of the board.
    #[test]
    fn a_row_with_no_wall_clock_says_so_and_sorts_last() {
        let db = temp_db("bench_untimed");
        db.record_benchmark("Ollama", "timed", 100, 10.0, 12.0)
            .unwrap();
        // A wall clock shorter than the generation it contains is not a reading.
        db.record_benchmark("Ollama", "untimed", 100, 10.0, 0.0)
            .unwrap();

        let board = db.benchmarks().unwrap();
        assert_eq!(board[0].model, "timed");
        assert_eq!(board[0].average_wall_secs, Some(12.0));
        assert_eq!(board[1].model, "untimed");
        assert_eq!(board[1].average_wall_secs, None);
        assert_eq!(
            board[1].average_tps, 10.0,
            "the rate is still a true reading of the card"
        );
    }

    /// Codex caught this on #366: an install that has been used before the column
    /// existed has replies counted in `samples` whose wait was never taken. Dividing one
    /// real reading by all of them reported a fraction of the true wait and sent the row
    /// to the top of the board -- the exact failure the zero guard was meant to stop,
    /// arriving by the mixed case instead of the empty one.
    #[test]
    fn a_wait_is_averaged_over_the_replies_that_were_actually_timed() {
        let db = temp_db("bench_mixed");
        // Fifty replies from before the column: counted, never timed.
        let conn = db.connect().unwrap();
        conn.execute(
            "INSERT INTO model_benchmarks
                 (provider, model, samples, completion_tokens, generation_seconds, wall_seconds, timed_samples, best_tps, last_tps)
             VALUES ('Ollama', 'old', 50, 5000, 500.0, 0, 0, 10.0, 10.0)",
            [],
        )
        .unwrap();
        drop(conn);

        db.record_benchmark("Ollama", "old", 100, 10.0, 12.0)
            .unwrap();

        let row = &db.benchmarks().unwrap()[0];
        assert_eq!(row.samples, 51);
        assert_eq!(
            row.average_wall_secs,
            Some(12.0),
            "one reading over one timed reply, not over fifty-one"
        );
    }

    #[test]
    fn the_board_is_ordered_fastest_first() {
        let db = temp_db("bench_order");
        db.record_benchmark("Ollama", "slow", 100, 20.0, 21.0)
            .unwrap();
        db.record_benchmark("Ollama", "fast", 100, 2.0, 3.0)
            .unwrap();
        db.record_benchmark("Ollama", "middling", 100, 5.0, 6.0)
            .unwrap();

        let names: Vec<String> = db
            .benchmarks()
            .unwrap()
            .into_iter()
            .map(|b| b.model)
            .collect();
        assert_eq!(names, vec!["fast", "middling", "slow"]);
    }

    /// Two providers can serve a model of the same name (Ollama's llama3 and a hosted one),
    /// and they are not the same measurement.
    #[test]
    fn the_same_model_on_two_providers_is_two_rows() {
        let db = temp_db("bench_providers");
        db.record_benchmark("Ollama", "llama3", 100, 10.0, 11.0)
            .unwrap();
        db.record_benchmark("LM Studio", "llama3", 100, 5.0, 6.0)
            .unwrap();
        assert_eq!(db.benchmarks().unwrap().len(), 2);
    }

    /// A reply with no tokens, or one that claims to have taken no time, would divide into
    /// zero or infinity and put either on the scoreboard as a speed.
    #[test]
    fn a_sample_with_nothing_in_it_is_ignored() {
        let db = temp_db("bench_empty");
        db.record_benchmark("Ollama", "m", 0, 10.0, 11.0).unwrap();
        db.record_benchmark("Ollama", "m", 100, 0.0, 1.0).unwrap();
        db.record_benchmark("Ollama", "m", 100, -1.0, 0.0).unwrap();
        assert!(db.benchmarks().unwrap().is_empty());
    }

    #[test]
    fn resetting_empties_the_board() {
        let db = temp_db("bench_reset");
        db.record_benchmark("Ollama", "m", 100, 10.0, 11.0).unwrap();
        assert_eq!(db.benchmarks().unwrap().len(), 1);
        db.clear_benchmarks().unwrap();
        assert!(db.benchmarks().unwrap().is_empty());
    }

    /// A database written by a build from before the scoreboard existed must open and gain
    /// the table, not fail on the first reading.
    #[test]
    fn an_older_database_gains_the_benchmark_table() {
        let path = std::env::temp_dir().join(format!(
            "aether1_test_bench_migrate_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        // Stand up a database with only the pre-scoreboard tables in it.
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
            .unwrap();

        let db = MemoryDb::open(&path).expect("an older database should still open");
        db.record_benchmark("Ollama", "m", 100, 10.0, 11.0).unwrap();
        assert_eq!(db.benchmarks().unwrap().len(), 1);
    }

    #[test]
    #[cfg(unix)]
    fn open_restricts_db_file_to_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let db = temp_db("permissions");
        let mode = std::fs::metadata(&db.db_path).unwrap().permissions().mode();
        assert_eq!(
            mode & 0o777,
            0o600,
            "db file should be owner-read/write only, got {:o}",
            mode & 0o777
        );
    }

    #[test]
    fn actions_are_logged_before_they_run_and_updated_after() {
        let db = temp_db("actions");
        let args = serde_json::json!({"path": "/etc/hostname"});

        // Logged as proposed, with no outcome yet -- this is the state a mutating call
        // sits in while it waits for the operator.
        let id = db
            .log_action(
                "write_file",
                &args,
                true,
                ActionStatus::Proposed,
                None,
                None,
            )
            .unwrap();
        let logged = db.get_action(id).unwrap().expect("action should be stored");
        assert_eq!(logged.tool, "write_file");
        assert_eq!(logged.args, args);
        assert!(logged.mutating);
        assert_eq!(logged.status, ActionStatus::Proposed);
        assert!(logged.result.is_none());
        assert!(logged.undo.is_none());

        let undo = serde_json::json!({"restore": "old contents"});
        db.set_action_outcome(
            id,
            ActionStatus::Executed,
            Some("wrote 12 bytes"),
            Some(&undo),
            Some("operator"),
        )
        .unwrap();
        let done = db.get_action(id).unwrap().unwrap();
        assert_eq!(done.status, ActionStatus::Executed);
        assert_eq!(done.result.as_deref(), Some("wrote 12 bytes"));
        assert_eq!(done.undo, Some(undo));
        assert_eq!(done.approved_by.as_deref(), Some("operator"));
    }

    #[test]
    fn recent_actions_are_newest_first_and_bounded() {
        let db = temp_db("recent_actions");
        for i in 0..5 {
            db.log_action(
                "read_file",
                &serde_json::json!({"n": i}),
                false,
                ActionStatus::Executed,
                None,
                None,
            )
            .unwrap();
        }
        let recent = db.recent_actions(3).unwrap();
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].args["n"], serde_json::json!(4));
        assert_eq!(recent[2].args["n"], serde_json::json!(2));
    }

    #[test]
    fn code_actions_are_scoped_to_one_task() {
        let db = temp_db("code_actions");
        for (tool, session) in [
            ("code_engine:edit", "aether-code-a"),
            ("code_engine:bash", "aether-code-b"),
            ("read_file", "aether-code-a"),
        ] {
            db.log_action(
                tool,
                &serde_json::json!({"target": "x"}),
                true,
                ActionStatus::Executed,
                None,
                Some(session),
            )
            .unwrap();
        }
        let rows = db.code_actions("aether-code-a", 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].tool, "code_engine:edit");
    }

    #[test]
    fn an_unknown_action_id_is_none_not_an_error() {
        let db = temp_db("missing_action");
        assert!(db.get_action(4242).unwrap().is_none());
    }

    #[test]
    fn setting_bools_tolerate_the_string_forms_a_checkbox_can_send() {
        let db = temp_db("setting_bool");
        assert!(!db.get_setting_bool("tools_enabled", false));
        db.set_setting("tools_enabled", &serde_json::Value::Bool(true))
            .unwrap();
        assert!(db.get_setting_bool("tools_enabled", false));
        db.set_setting(
            "tools_enabled",
            &serde_json::Value::String("false".to_string()),
        )
        .unwrap();
        assert!(!db.get_setting_bool("tools_enabled", true));
    }

    #[test]
    fn messages_round_trip_in_order() {
        let db = temp_db("messages");
        db.add_message("s1", "user", "hello").unwrap();
        db.add_message("s1", "halcy", "hi there").unwrap();
        db.add_message("s2", "user", "other session").unwrap();

        let msgs = db.get_messages("s1", 10).unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].sender, "user");
        assert_eq!(msgs[0].text, "hello");
        assert_eq!(msgs[1].sender, "halcy");
        assert_eq!(msgs[1].text, "hi there");
    }

    #[test]
    fn settings_round_trip_string_and_json() {
        let db = temp_db("settings");
        assert_eq!(db.get_setting_string("agent_name", "HALCY"), "HALCY");

        db.set_setting("agent_name", &JsonValue::String("R.E.D. 9000".to_string()))
            .unwrap();
        assert_eq!(db.get_setting_string("agent_name", "HALCY"), "R.E.D. 9000");

        db.set_setting("some_flag", &JsonValue::Bool(true)).unwrap();
        assert_eq!(
            db.get_setting("some_flag").unwrap(),
            Some(JsonValue::Bool(true))
        );
    }

    #[test]
    fn string_settings_that_look_like_json_round_trip_as_strings() {
        // Regression test: a string value that happens to be valid JSON syntax (a bare
        // number, "true"/"false"/"null", or another quoted string) must still come back as
        // a String, not get silently reinterpreted as that JSON type.
        let db = temp_db("json_lookalike_settings");

        db.set_setting("agent_name", &JsonValue::String("9000".to_string()))
            .unwrap();
        assert_eq!(
            db.get_setting("agent_name").unwrap(),
            Some(JsonValue::String("9000".to_string())),
            "a numeric-looking name must stay a string, not become the integer 9000"
        );
        assert_eq!(db.get_setting_string("agent_name", "HALCY"), "9000");

        for tricky in ["true", "false", "null", "\"already quoted\""] {
            db.set_setting("agent_name", &JsonValue::String(tricky.to_string()))
                .unwrap();
            assert_eq!(
                db.get_setting("agent_name").unwrap(),
                Some(JsonValue::String(tricky.to_string())),
                "JSON-syntax-like string {tricky:?} must round-trip as itself"
            );
        }
    }

    #[test]
    fn memories_round_trip_sorted() {
        let db = temp_db("memories");
        db.set_memory("zeta", "last", "general").unwrap();
        db.set_memory("alpha", "first", "general").unwrap();

        let mems = db.get_all_memories().unwrap();
        assert_eq!(mems.len(), 2);
        assert_eq!(mems[0].key, "alpha");
        assert_eq!(mems[1].key, "zeta");

        // ON CONFLICT update path
        db.set_memory("alpha", "updated", "general").unwrap();
        let mems = db.get_all_memories().unwrap();
        assert_eq!(mems[0].value, "updated");
    }

    #[test]
    fn rewind_and_undo_rewind_restore_messages_in_order() {
        let db = temp_db("rewind");
        db.add_message("s1", "user", "one").unwrap();
        db.add_message("s1", "assistant", "two").unwrap();
        db.add_message("s1", "user", "three").unwrap();
        db.add_message("s1", "assistant", "four").unwrap();

        assert_eq!(db.rewind_session("s1", 10).unwrap(), 0);
        assert_eq!(db.rewind_session("s1", 2).unwrap(), 2);
        let kept = db.get_messages("s1", 10).unwrap();
        assert_eq!(
            kept.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            vec!["one", "two"]
        );

        assert_eq!(db.undo_rewind("s1").unwrap(), 2);
        let restored = db.get_messages("s1", 10).unwrap();
        assert_eq!(
            restored.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            vec!["one", "two", "three", "four"]
        );
        assert_eq!(db.undo_rewind("s1").unwrap(), 0);
    }

    #[test]
    fn model_request_inspector_scrubs_secrets_and_filters() {
        crate::secrets::remember("sk-inspector-secret-test");
        let db = temp_db("inspector");
        db.record_model_request(
            "s1",
            "ollama",
            "qwen2.5",
            "sys sk-inspector-secret-test",
            r#"{"prompt":"hi"}"#,
            3,
            "hello",
            "thinking",
            Some(12),
            Some(5),
            42,
            None,
        )
        .unwrap();
        db.record_model_request(
            "s2",
            "openai",
            "gpt-4o-mini",
            "sys2",
            r#"{"prompt":"bye"}"#,
            0,
            "",
            "",
            None,
            None,
            10,
            Some("bad key sk-inspector-secret-test"),
        )
        .unwrap();

        let all = db.list_model_requests(None, 10).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].model, "gpt-4o-mini");
        assert!(!all[0]
            .error
            .as_deref()
            .unwrap()
            .contains("sk-inspector-secret-test"));

        let s1 = db.list_model_requests(Some("s1"), 10).unwrap();
        assert_eq!(s1.len(), 1);
        assert!(!s1[0].system_prompt.contains("sk-inspector-secret-test"));
        assert_eq!(s1[0].prompt_tokens, Some(12));
        assert_eq!(s1[0].completion_tokens, Some(5));
        assert_eq!(s1[0].duration_ms, 42);
    }
}

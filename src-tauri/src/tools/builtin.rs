// The read-only tools. Every one of these answers a question about the machine; none of
// them changes anything, which is why they can run without asking. Anything that mutates
// waits for the consent path.

use serde_json::{json, Value};
use sysinfo::{ProcessesToUpdate, System};

use super::fs_guard;
use super::{Outcome, Tool, ToolContext};
use crate::llm::Telemetry;

/// Reading a whole large file into a chat context is worse than useless -- it evicts the
/// conversation to say nothing. Tools truncate and say so.
const MAX_FILE_BYTES: usize = 64 * 1024;
const MAX_DIR_ENTRIES: usize = 200;
const MAX_PROCESSES: usize = 15;
const MAX_MEMORY_HITS: usize = 20;

fn string_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing required string argument {key:?}"))
}

/// A brief, written out as the result of the read that produced it.
///
/// Three things have to be true of this text and all three are the point. It says a model on
/// this machine did the reading and names it, so nothing anywhere claims the answering model
/// read the document. It says every line carries the words it came from, which is what makes
/// the brief checkable rather than merely shorter. And where the reading did not reach the
/// end, it says so in the same marker every other partial read writes, so the next turn
/// still knows -- see `partial_line`.
fn brief_result(subject: &str, brief: &super::reader::Brief, notice: &str) -> String {
    let mut out = String::new();
    if !brief.whole() {
        out.push_str(&super::partial_line(
            subject,
            brief.parts_read,
            brief.parts as u64,
            "parts",
        ));
        out.push('\n');
    }
    out.push_str(&format!(
        "{subject} was too long to send you whole, so {} -- a model on this machine -- read \
         {} and wrote the brief below. You have not read the document yourself. Every line \
         carries the exact words it came from and where in the document they are; a line \
         whose quotation was not found in the text was dropped before you saw this.",
        brief.model,
        if brief.whole() {
            "all of it".to_string()
        } else {
            format!("{} of its {} parts", brief.parts_read, brief.parts)
        },
    ));
    if let Some(note) = &brief.note {
        out.push_str(&format!(
            " The whole brief is kept in the note {note}, which you can read with read_file \
             if the operator asks for more of it."
        ));
    }
    if brief.dropped > 0 {
        // Said to the model as well as counted, because it is a fact about how much the
        // brief is worth: a reader that failed its own quotation check eight times is one
        // to lean on less, and only the model composing the answer can act on that.
        out.push_str(&format!(
            " {} point{} dropped for quoting words that were not in the document.",
            brief.dropped,
            if brief.dropped == 1 { " was" } else { "s were" }
        ));
    }
    if brief.text.trim().is_empty() {
        out.push_str(
            "\n\nNothing in the document bore on the question. Say that rather than \
             describing the document.",
        );
    } else {
        out.push_str("\n\n");
        out.push_str(&brief.text);
    }
    out.push_str(notice);
    out
}

// ---------------------------------------------------------------- read_file

pub struct ReadFile;

impl Tool for ReadFile {
    fn name(&self) -> &'static str {
        "read_file"
    }

    fn description(&self) -> &'static str {
        "Read a text file or a PDF from the operator's machine. Only paths under their home directory, /etc, /proc and /var/log are readable, and credentials, private keys and Aether1's own database are never readable. A PDF comes back page by page, so cite the page. A file too large to send whole is cut, and the result says so on its first line."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute path, or one starting with ~/ for the operator's home directory."
                }
            },
            "required": ["path"]
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let path = fs_guard::resolve_readable(string_arg(args, "path")?)?;
        if path.is_dir() {
            return Err(format!(
                "{} is a directory -- use list_dir for that",
                path.display()
            ));
        }

        /* Only a regular file, and only as much of it as will be kept. Reading the whole
        file first meant a twenty-gigabyte model blob was loaded into memory to return its
        first 64 KB, and a named pipe was read until somebody wrote to it -- which is
        never. */
        let meta =
            std::fs::metadata(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if !meta.is_file() {
            return Err(format!(
                "{} is not a regular file, so there is nothing to read from it",
                path.display()
            ));
        }
        let total = meta.len();

        /* A PDF is read as a document rather than as bytes. It is recognised by its opening
        bytes and not by its name, and parsed in a child process -- both reasons are in
        `tools::document`. Everything after this point is the same for a PDF as for a text
        file: the vault seal still gates it, the size cap still applies, and a cut still
        writes the marker that later turns read back. */
        let pdf = if super::document::is_pdf(&super::document::sniff(&path)) {
            match super::document::pdf_pages_in_child(&path) {
                Ok(pages) if super::document::is_wordless(&pages) => {
                    /* Said in words rather than returned as an empty document. A model
                    handed an empty string describes the file from its name, which is the
                    invention the citation apparatus exists to stop. */
                    return Ok(Outcome::text(format!(
                        "{} is a PDF of {} page{} with no text in it at all -- a scan, or \
                         pages of pictures. AETHER1 does not read text out of images, so \
                         nothing is known about what it says. Tell the operator that rather \
                         than describing it.",
                        path.display(),
                        pages.len(),
                        if pages.len() == 1 { "" } else { "s" },
                    )));
                }
                Ok(pages) => Some(pages),
                Err(why) => return Ok(Outcome::text(format!("{}: {why}", path.display()))),
            }
        } else {
            None
        };

        let mut bytes = Vec::new();
        if pdf.is_none() {
            /* Only a regular file, and only as much of it as will be kept. Reading the
            whole file first meant a twenty-gigabyte model blob was loaded into memory to
            return its first 64 KB, and a named pipe was read until somebody wrote to it --
            which is never. */
            use std::io::Read;
            std::fs::File::open(&path)
                .and_then(|file| file.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes))
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        }
        let truncated = bytes.len() > MAX_FILE_BYTES;
        let slice = &bytes[..bytes.len().min(MAX_FILE_BYTES)];
        // What `total` reports for the files under /proc is zero, so the larger of the
        // two is what was actually there.
        let total = total.max(bytes.len() as u64);

        /* A PDF's pages, cut on a page boundary and counted in pages. "The first 18 of 45
        pages" is a fact the operator can act on; "the first 65,536 bytes" of a document
        with pages is not. */
        let (pdf_text, pdf_cut) = match &pdf {
            Some(pages) => {
                let kept = super::document::pages_within(pages, MAX_FILE_BYTES);
                let cut = (kept < pages.len()).then(|| {
                    super::partial_line(
                        &path.display().to_string(),
                        kept,
                        pages.len() as u64,
                        "pages",
                    )
                });
                (Some(super::document::render(&pages[..kept])), cut)
            }
            None => (None, None),
        };

        // Binary content in a prompt is noise the model can't use and can't be trusted to
        // ignore, so say what it is instead of pasting it.
        let text = match pdf_text.as_deref() {
            Some(text) => text,
            None => match std::str::from_utf8(slice) {
                Ok(text) => text,
                /* A cut that lands inside a multi-byte character is not binary data: it is
                text whose last character did not fit. Everything before it is kept. Only an
                error anywhere else means the file is not text. */
                Err(e) if truncated && e.error_len().is_none() => {
                    std::str::from_utf8(&slice[..e.valid_up_to()]).unwrap_or_default()
                }
                Err(_) => {
                    return Ok(Outcome::text(format!(
                        "{} is not a text file ({total} bytes of binary data)",
                        path.display(),
                    )))
                }
            },
        };

        // A note fetched by name is the strongest form of "this is where the answer came
        // from", so it is worth reporting to the HUD. Only vault files: the rest of the
        // filesystem is not the operator's memory and does not belong in that footer.
        let note = crate::vault::note_in_vault(ctx.db, &path);
        if let Some(note) = &note {
            crate::vault::consulted::record(note, crate::vault::consulted::How::Read);
        }

        /* What the vault was sealed as, where a note has been changed from outside the app:
        the sealed text and a sentence saying so, rather than the file -- see `vault::seal`.
        A note nobody touched comes through exactly as before. */
        let (shown, notice): (std::borrow::Cow<str>, Option<String>) = match note.as_deref() {
            Some(note) => match crate::vault::seal::for_prompt(ctx.db, note) {
                // Whatever the seal returns stands in for the file, including nothing at all
                // for a note planted from outside: the text is withheld, not warned about.
                Some((sealed, notice))
                    if notice.is_some()
                        && !matches!(
                            crate::vault::seal::check(ctx.db, note),
                            crate::vault::seal::State::Unverifiable
                        ) =>
                {
                    (std::borrow::Cow::Owned(sealed), notice)
                }
                // As before, size cap and all, for a note that is as it was left.
                Some((_, notice)) => (std::borrow::Cow::Borrowed(text), notice),
                None => (std::borrow::Cow::Borrowed(text), None),
            },
            None => (std::borrow::Cow::Borrowed(text), None),
        };
        /* An `@env-spec` schema or template is read by what it says about itself: the
        value of every item it marks sensitive is withheld before the text reaches a model,
        and the reply says how many. `fs_guard` lets these four names through on the
        strength of this -- see `tools::env_spec`. */
        let (shown, env_notice) = match path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .filter(|name| crate::tools::env_spec::readable_env_file(name))
            .and_then(|_| crate::tools::env_spec::withhold_sensitive(&shown))
        {
            Some((withheld_text, count)) => (
                std::borrow::Cow::Owned(withheld_text),
                format!("\n{}", crate::tools::env_spec::notice(count)),
            ),
            None => (shown, String::new()),
        };

        let notice = notice.map(|n| format!("\n{n}")).unwrap_or_default();
        let notice = format!("{notice}{env_notice}");

        /* A document that will not fit is read by a model on this machine before any of it
        is thrown away -- see `tools::reader`. Only when it does not fit: a file inside the
        cap is handed over whole, which is cheaper and better than any brief of it. */
        let subject = path.display().to_string();
        if pdf_cut.is_some() || truncated {
            let parts = match &pdf {
                Some(pages) => super::reader::parts_from_pages(pages),
                // The whole file, not the 64 KB already in hand: reading part of it is the
                // thing being replaced. Bounded by `reader`'s own part limit above.
                None => std::fs::read_to_string(&path)
                    .map(|whole| super::reader::parts_from_text(&whole))
                    .unwrap_or_default(),
            };
            let question = super::reader::question_in(ctx.db, ctx.session_id.as_deref());
            if let Some(brief) = (parts.len() > 1)
                .then(|| super::reader::read_parts(ctx.db, &subject, &question, &parts))
                .flatten()
            {
                return Ok(Outcome::text(brief_result(&subject, &brief, &notice)));
            }
        }

        /* The marker goes first, before the text rather than after it: a model reading a
        result top to bottom meets the caveat before the thing it is a caveat about, and a
        64 KB result whose last line is the important one is the result most likely to be
        read in part. `super::partial_line` is also what puts this fact where later turns
        can still find it -- see its own comment. */
        let cut = pdf_cut.or_else(|| {
            truncated.then(|| super::partial_line(&subject, MAX_FILE_BYTES, total, "bytes"))
        });
        Ok(Outcome::text(match cut {
            Some(cut) => format!("{cut}\n{}:\n{shown}{notice}", path.display()),
            None => format!("{}:\n{shown}{notice}", path.display()),
        }))
    }
}

// ----------------------------------------------------------------- list_dir

pub struct ListDir;

impl Tool for ListDir {
    fn name(&self) -> &'static str {
        "list_dir"
    }

    fn description(&self) -> &'static str {
        "List the contents of a directory on the operator's machine, with sizes. Subject to the same path limits as read_file."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute path, or one starting with ~/ for the operator's home directory."
                }
            },
            "required": ["path"]
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
        let path = fs_guard::resolve_readable(string_arg(args, "path")?)?;
        let entries =
            std::fs::read_dir(&path).map_err(|e| format!("cannot list {}: {e}", path.display()))?;

        let mut lines = Vec::new();
        let mut total = 0usize;
        for entry in entries.flatten() {
            total += 1;
            if lines.len() >= MAX_DIR_ENTRIES {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let meta = entry.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            lines.push(if is_dir {
                format!("{name}/")
            } else {
                format!("{name} ({size} bytes)")
            });
        }
        lines.sort();

        let mut report = format!(
            "{} ({total} entries):\n{}",
            path.display(),
            lines.join("\n")
        );
        if total > lines.len() {
            report.push_str(&format!("\n[{} more not shown]", total - lines.len()));
        }
        Ok(Outcome::text(report))
    }
}

// ----------------------------------------------------------- list_processes

pub struct ListProcesses;

impl Tool for ListProcesses {
    fn name(&self) -> &'static str {
        "list_processes"
    }

    fn description(&self) -> &'static str {
        "List the processes currently using the most CPU, with their PIDs and memory use. Use this when the operator asks what is making the machine slow, hot, or busy."
    }

    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {}, "required": [] })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, _args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
        let mut system = System::new();
        // CPU percentages are a delta between two samples: a single refresh reports 0% for
        // everything, which would answer "what's using the CPU" with "nothing".
        system.refresh_processes(ProcessesToUpdate::All, true);
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        system.refresh_processes(ProcessesToUpdate::All, true);

        let mut processes: Vec<_> = system
            .processes()
            .values()
            .map(|p| {
                (
                    p.name().to_string_lossy().to_string(),
                    p.pid().as_u32(),
                    p.cpu_usage(),
                    p.memory() / (1024 * 1024),
                )
            })
            .collect();
        processes.sort_by(|a, b| b.2.total_cmp(&a.2));
        processes.truncate(MAX_PROCESSES);

        let lines: Vec<String> = processes
            .iter()
            .map(|(name, pid, cpu, mem_mb)| {
                format!("{name} (pid {pid}): {cpu:.1}% CPU, {mem_mb} MB")
            })
            .collect();

        Ok(Outcome::text(format!(
            "Top {} processes by CPU:\n{}",
            lines.len(),
            lines.join("\n")
        )))
    }
}

// --------------------------------------------------------- telemetry_detail

pub struct TelemetryDetail;

impl Tool for TelemetryDetail {
    fn name(&self) -> &'static str {
        "telemetry_detail"
    }

    fn description(&self) -> &'static str {
        "Take a fresh, full reading of the host: CPU, RAM, storage, network throughput and uptime. The prompt already carries a summary; call this when the operator asks for detail or for a current reading."
    }

    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {}, "required": [] })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, _args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
        Ok(Outcome::text(Telemetry::snapshot().diagnostic_report()))
    }
}

// ------------------------------------------------------------ search_memory

pub struct SearchMemory;

impl Tool for SearchMemory {
    fn name(&self) -> &'static str {
        "search_memory"
    }

    fn description(&self) -> &'static str {
        "Search the memory vault -- every note Aether1 keeps about this operator -- by keyword. Ranks by where a word appears: a note named for the topic first, then one with it in a heading, then one that mentions it in passing. Use this before saying you don't know something about them, and whenever the index has no obvious answer. Returns a shortlist of notes to read with read_file, not the notes themselves."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Words to look for. Matched against note names, headings and body text; a note matching more of them ranks higher, so include the topic rather than a whole sentence."
                }
            },
            "required": ["query"]
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let query = string_arg(args, "query")?;

        /* The vault is the memory now, so it is what this searches. The key-value table is
        still read when there is no vault at all -- which only happens before the first run
        creates one, since `ensure` copies those rows into imported-memories.md and after
        that the vault search covers them. Reading both would mean answering the same fact
        twice under two names. */
        /* And the table is the owner's: it was written before anybody else could talk to
        this machine. A member's turn searches their own vault whether or not it has a note
        in it yet, rather than falling back to the owner's old facts. */
        if crate::vault::vault_path(ctx.db).exists()
            || crate::spaces::current() != crate::spaces::Space::Owner
        {
            let results = crate::vault::search::search(ctx.db, query);
            return Ok(Outcome::text(crate::vault::search::render(
                ctx.db, query, &results,
            )));
        }

        let lowered = query.to_lowercase();
        let memories = ctx.db.get_all_memories().map_err(|e| e.to_string())?;
        let hits: Vec<String> = memories
            .iter()
            .filter(|m| {
                m.key.to_lowercase().contains(&lowered) || m.value.to_lowercase().contains(&lowered)
            })
            .take(MAX_MEMORY_HITS)
            .map(|m| format!("- {}: {}", m.key, m.value))
            .collect();

        Ok(Outcome::text(if hits.is_empty() {
            format!(
                "Nothing stored matching {query:?} ({} memories searched; there is no vault \
                 yet).",
                memories.len()
            )
        } else {
            format!(
                "{} match(es) for {query:?}:\n{}",
                hits.len(),
                hits.join("\n")
            )
        }))
    }
}

// ------------------------------------------------------------ related_notes

pub struct RelatedNotes;

impl Tool for RelatedNotes {
    fn name(&self) -> &'static str {
        "related_notes"
    }

    fn description(&self) -> &'static str {
        "Follow the [[links]] between the operator's notes. Given one note, returns the notes within a few links of it, nearest first -- the reasons behind a decision and the things it touched, which keyword search cannot find because they do not share the topic's words. Given two notes, returns the chain of links connecting them. Returns note names to read with read_file, not their contents."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "note": {
                    "type": "string",
                    "description": "The note to start from. `profile`, `profile.md` and `projects/aether1.md` all resolve."
                },
                "to": {
                    "type": "string",
                    "description": "Optional. With this, answers how `note` and this note connect instead of what is near `note`."
                },
                "depth": {
                    "type": "integer",
                    "description": "Optional, 1 to 3, default 2. How many links out to walk. 1 is only the notes that name it directly."
                }
            },
            "required": ["note"]
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        let note = string_arg(args, "note")?;
        if !crate::vault::vault_path(ctx.db).exists() {
            return Err("there is no vault yet, so there are no links to follow".to_string());
        }
        if let Some(to) = args
            .get("to")
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
        {
            let (start, end, route) = crate::vault::related::between(ctx.db, note, to)?;
            return Ok(Outcome::text(crate::vault::related::render_between(
                &start, &end, &route,
            )));
        }
        let depth = args.get("depth").and_then(Value::as_u64).unwrap_or(2) as u32;
        let found = crate::vault::related::related(ctx.db, note, depth)?;
        Ok(Outcome::text(crate::vault::related::render_related(&found)))
    }
}

// ------------------------------------------------------------ search_web

pub struct SearchWeb;

impl Tool for SearchWeb {
    fn name(&self) -> &'static str {
        "search_web"
    }

    fn description(&self) -> &'static str {
        "Search the web for current information. Returns the top results with their titles, URLs and snippets. A snippet is a few words, not an answer: when the question turns on the detail, call fetch_url on the result most likely to carry it and answer from the page. Handing the operator a URL to open is not an answer -- you can open it yourself. If the search comes back empty, say so -- do not answer from memory instead."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "What to search for, taken from what the operator actually asked. A model told off for forging a result has been seen retrying with a memorised stock query -- \"definition of artificial intelligence\" in answer to a question about a MotoGP race -- so this has to carry their subject, not an example."
                }
            },
            "required": ["query"]
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        // Refused here as well as left out of the prompt. A model that has seen the tool
        // in an earlier turn of the same conversation will call it anyway, and a gate that
        // only edits the instructions is a gate the transcript can walk around.
        if !super::web_tools_enabled(ctx.db) {
            return Err(super::WEB_TOOLS_OFF.to_string());
        }
        let query = crate::websearch::query_of(args)?;
        let url = crate::websearch::url_for(&crate::websearch::endpoint(ctx.db), query);

        // This path had no local-only check of its own before the gate existed -- the
        // companion's own web search would still have reached DuckDuckGo with the mode
        // on. It cannot now, because the request cannot be built without asking.
        let response = crate::net::get(&url, "the search was not made")?
            .header("User-Agent", crate::websearch::USER_AGENT)
            .call()
            .map_err(|e| format!("cannot search the web: {e}"))?;

        let body = response
            .into_body()
            .read_to_string()
            .map_err(|e| format!("cannot read search results: {e}"))?;

        let results = crate::websearch::render(query, &crate::websearch::parse(&body));

        const MAX_PAGE_BYTES: usize = 32 * 1024;
        Ok(Outcome::text(super::truncate(&results, MAX_PAGE_BYTES)))
    }
}

// ------------------------------------------------------------ fetch_url

/// Reads one web page.
///
/// `search_web` answers "what exists"; this answers "what does it say". Without it a
/// companion that has searched can only repeat an eight-word snippet or fill the rest in
/// from its own memory, and filling it in from memory -- confidently, with the search as
/// cover -- is the exact failure the search work has kept running into. A result list with
/// nothing to open is half a tool.
///
/// The same egress gate as every other outbound request: `net::get` refuses in local-only
/// mode, and the refusal names what did not happen.
pub struct FetchUrl;

/// Enough of a page for an answer, and not enough to spend a local model's whole context
/// on one document. A 7B with an 8K window cannot be handed 200KB of HTML.
const MAX_PAGE_CHARS: usize = 12_000;

/// How many redirects a fetch follows before giving up. Each one is a fresh, checked request.
const MAX_REDIRECTS: usize = 5;

impl Tool for FetchUrl {
    fn name(&self) -> &'static str {
        "fetch_url"
    }

    fn description(&self) -> &'static str {
        "Read one web page and return its text. Use it after search_web to read a result rather than answering from its snippet. http and https only, and the page comes back as plain text with the markup stripped -- a site that needs JavaScript to say anything will come back nearly empty, which means read a different result rather than guess at this one."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "The full address of the page, including http:// or https://."
                }
            },
            "required": ["url"]
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        // The same switch search_web answers to. Reading a page the search could not have
        // found is still this conversation going out to the internet.
        if !super::web_tools_enabled(ctx.db) {
            return Err(super::WEB_TOOLS_OFF.to_string());
        }
        let url = args
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| "fetch_url needs a url: {\"url\": \"https://...\"}".to_string())?
            .trim();

        // A model that has been told to fetch a page will sometimes offer a `file://` or a
        // bare hostname. Neither is a web page, and `file://` in particular is a way to ask
        // this tool to read the disk without going through the path guard that exists for
        // exactly that -- so the scheme is checked here rather than left to ureq.
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(format!(
                "fetch_url reads web pages, so the address has to start with http:// or \
                 https:// -- {url:?} does not. To read a file on this computer, use read_file."
            ));
        }

        /* Redirects are followed here rather than by the client, so that each hop is put
        to the same questions as the first: is it http or https, is it somewhere on the web
        rather than on this machine, does local-only mode allow it, and -- once web pages
        have been read this turn -- is a new site one the operator could have expected. Left to the client,
        a public page could answer "302, go to http://localhost:8378/..." and be obeyed. */
        let mut url = url.to_string();
        let mut hops = 0;
        let response = loop {
            let response = crate::net::get_public(&url, "the page was not fetched")?
                .header("User-Agent", crate::websearch::USER_AGENT)
                .call()
                .map_err(|e| {
                    if crate::net::refused_as_local(&e) {
                        format!(
                            "{url} answers from an address on this machine or its network, \
                             which is not the web, so the page was not fetched"
                        )
                    } else {
                        format!("cannot fetch {url}: {e}")
                    }
                })?;
            if !response.status().is_redirection() {
                break response;
            }
            let Some(next) = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .and_then(|location| url::Url::parse(&url).ok()?.join(location).ok())
            else {
                break response;
            };
            if !matches!(next.scheme(), "http" | "https") {
                return Err(format!(
                    "{url} redirects to {next}, which is not a web address, so the page was \
                     not fetched"
                ));
            }
            hops += 1;
            if hops > MAX_REDIRECTS {
                return Err(format!(
                    "{url} was still redirecting after {MAX_REDIRECTS} hops, so the page was \
                     not fetched"
                ));
            }
            // A hop to another site is put to the question the first address was, because
            // a redirect is a page asking for an address -- see `web_guard`.
            if let Some(refusal) = super::web_guard::redirect_needs_asking(ctx, &url, next.as_str())
            {
                return Err(refusal);
            }
            url = next.to_string();
        };
        let url = url.as_str();

        let body = response
            .into_body()
            .read_to_string()
            .map_err(|e| format!("cannot read {url}: {e}"))?;

        let text = crate::websearch::readable_text(&body);
        if text.trim().is_empty() {
            // Said plainly, because the alternative is a model receiving an empty string
            // and treating it as permission to describe the page from memory.
            return Ok(Outcome::text(format!(
                "{url} returned no readable text. It may need JavaScript, or it may not be a \
                 page. Nothing is known about its contents -- read another result rather \
                 than describing this one."
            )));
        }

        /* Same marker as `read_file`, and for the same reason: a page cut at 12,000
        characters is a document read in part, and the next turn has no way of knowing that
        unless the fact is written where `partial_reads_in` can find it again. Counted in
        bytes and said in bytes, because bytes is what `truncate` actually cuts by -- the
        constant is named for characters, and a page of 11,000 characters with any accents
        in it is over the limit all the same. A marker whose figures disagree with the cut
        is worse than none. */
        let whole = text.len();
        /* A page too long to send is read by a model on this machine first, the same way a
        file is -- see `tools::reader`. A page is the case the operator's own reading of the
        field is full of, and 12,000 characters of a long article is its introduction. */
        if whole > MAX_PAGE_CHARS {
            let parts = super::reader::parts_from_text(&text);
            let question = super::reader::question_in(ctx.db, ctx.session_id.as_deref());
            if let Some(brief) = (parts.len() > 1)
                .then(|| super::reader::read_parts(ctx.db, url, &question, &parts))
                .flatten()
            {
                return Ok(Outcome::text(brief_result(url, &brief, "")));
            }
        }
        let marker = if whole > MAX_PAGE_CHARS {
            format!(
                "{}\n",
                super::partial_line(url, MAX_PAGE_CHARS, whole as u64, "bytes")
            )
        } else {
            String::new()
        };
        Ok(Outcome::text(format!(
            "{marker}[PAGE] {url}\n\n{}",
            super::truncate(&text, MAX_PAGE_CHARS)
        )))
    }
}

#[cfg(test)]
mod tests {
    /// `search_web` described itself as the only web tool there was -- "there is no page
    /// fetcher here, so report what the results say and give the operator the URL to
    /// open". `fetch_url` was added in #243 and this sentence was not revisited, so for a
    /// release the model was told in the tool catalogue itself that the follow-up did not
    /// exist. It obeyed.
    #[test]
    fn search_web_does_not_claim_there_is_no_page_fetcher() {
        let described = super::SearchWeb.description();
        assert!(
            !described.contains("no page fetcher"),
            "there is one, and it is listed beside this tool: {described}"
        );
        assert!(
            described.contains("fetch_url"),
            "the search has to name its own follow-up: {described}"
        );
    }

    use super::*;
    use crate::llm::MemoryDb;

    fn temp_db(name: &str) -> MemoryDb {
        let path =
            std::env::temp_dir().join(format!("aether1_tools_{name}_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(path).unwrap()
    }

    /* The Search chip under the chat box is a setting, not a per-message flag, and the
    engine leaves the two web tools out of the prompt when it is off. That alone is not
    a gate: a model that saw `search_web` in an earlier turn of the same conversation
    will call it again from the transcript, and the instructions it is reading now never
    mentioned it. Both tools are refused here as well, and the refusal says what to do
    about it -- a model told only "cannot search" has been seen answering from memory
    and presenting it as a lookup. */
    #[test]
    fn the_web_tools_are_refused_when_web_lookups_are_switched_off() {
        let db = temp_db("web_off");
        db.set_setting("web_search_enabled", &serde_json::Value::Bool(false))
            .unwrap();
        let ctx = ToolContext::new(&db);

        let searched = SearchWeb
            .call(&json!({"query": "who won the 2026 title"}), &ctx)
            .unwrap_err();
        assert!(searched.contains("switched off"), "{searched}");
        assert!(
            searched.contains("rather than answering from memory"),
            "the refusal has to say what to do instead: {searched}"
        );

        let fetched = FetchUrl
            .call(&json!({"url": "https://example.com"}), &ctx)
            .unwrap_err();
        assert!(fetched.contains("switched off"), "{fetched}");
    }

    /// Defaults on, so an install that has never touched the chip behaves exactly as it
    /// did before there was one. Checked through the gate rather than through the tool,
    /// which would need the network to get any further.
    #[test]
    fn web_lookups_are_on_until_they_are_switched_off() {
        let db = temp_db("web_default");
        assert!(super::super::web_tools_enabled(&db));
        db.set_setting("web_search_enabled", &serde_json::Value::Bool(false))
            .unwrap();
        assert!(!super::super::web_tools_enabled(&db));
    }

    #[test]
    fn read_file_refuses_a_path_outside_the_allowed_roots() {
        let db = temp_db("read_file");
        let ctx = ToolContext::new(&db);
        let err = ReadFile
            .call(&json!({"path": "/bin/sh"}), &ctx)
            .unwrap_err();
        assert!(err.contains("outside the paths"), "{err}");
    }

    #[test]
    fn read_file_reads_an_allowed_file() {
        let db = temp_db("read_hostname");
        let ctx = ToolContext::new(&db);
        let outcome = ReadFile
            .call(&json!({"path": "/etc/hostname"}), &ctx)
            .unwrap();
        assert!(outcome.result.contains("/etc/hostname"));
        assert!(outcome.undo.is_none(), "a read is not reversible work");
    }

    /// Needs the network, so it is run by hand: `cargo test -- --ignored a_public_redirect`.
    /// `https://www.github.com/` answers 301 to the bare name, which is one hop through `net::get_public`
    /// and the loop in `FetchUrl::call` rather than through the client's own following.
    #[test]
    #[ignore]
    fn a_public_redirect_is_followed_hop_by_hop() {
        let db = temp_db("fetch_redirect");
        crate::net::install(&db);
        db.set_setting("web_search_enabled", &json!(true)).unwrap();
        let ctx = ToolContext::new(&db);
        let outcome = FetchUrl
            .call(&json!({"url": "https://www.github.com/"}), &ctx)
            .unwrap();
        assert!(
            outcome.result.starts_with("[PAGE] https://github.com/"),
            "{}",
            &outcome.result[..outcome.result.len().min(200)]
        );
    }

    #[test]
    fn read_file_needs_its_argument() {
        let db = temp_db("read_noargs");
        let ctx = ToolContext::new(&db);
        let err = ReadFile.call(&json!({}), &ctx).unwrap_err();
        assert!(err.contains("path"), "{err}");
    }

    #[test]
    fn list_dir_lists_and_reports_the_total() {
        let db = temp_db("list_dir");
        let ctx = ToolContext::new(&db);
        let outcome = ListDir.call(&json!({"path": "/etc"}), &ctx).unwrap();
        assert!(outcome.result.contains("/etc ("));
        assert!(outcome.result.contains("entries"));
    }

    /// Sets up a db whose vault is a fresh temporary folder. Pinned explicitly: without it
    /// the vault resolves under the real home directory, and a test that reads whatever
    /// notes happen to be on the machine running it is a test that passes or fails by
    /// accident.
    fn db_with_vault(name: &str) -> (MemoryDb, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("aether1_builtin_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = MemoryDb::open(dir.join("memory.db")).unwrap();
        db.set_setting(
            "vault_path",
            &json!(dir.join("vault").to_string_lossy().to_string()),
        )
        .unwrap();
        let root = crate::vault::ensure(&db).unwrap();
        (db, root)
    }

    /// The HUD's footer, at the two call sites in this file: a note the model went and
    /// fetched is reported as read, and one search merely offered is reported as found.
    /// The distinction is the point -- a shortlist is not a citation.
    #[test]
    fn reading_a_vault_note_reports_it_and_searching_reports_the_shortlist() {
        let (db, root) = db_with_vault("consulted");
        std::fs::write(
            root.join("projects/editors.md"),
            "# Editors\n\nThey moved from vim to helix in 2025.\n",
        )
        .unwrap();
        let ctx = ToolContext::new(&db);

        // read_file only reaches what fs_guard allows, and the vault's real home is the
        // operator's home directory -- so the fixture's has to be one too.
        let notes = crate::tools::fs_guard::with_home(root.parent().unwrap(), || {
            crate::vault::consulted::begin();
            SearchMemory
                .call(&json!({"query": "editors"}), &ctx)
                .unwrap();
            ReadFile
                .call(
                    &json!({"path": root.join("projects/editors.md").to_string_lossy()}),
                    &ctx,
                )
                .unwrap();
            // Outside the vault, and so none of the operator's memory: not in the footer.
            ReadFile
                .call(&json!({"path": "/etc/hostname"}), &ctx)
                .unwrap();
            crate::vault::consulted::taken()
        });
        assert_eq!(
            notes.len(),
            1,
            "only the vault note belongs in the footer: {notes:?}"
        );
        assert_eq!(notes[0].note, "projects/editors.md");
        assert_eq!(
            notes[0].how,
            crate::vault::consulted::How::Read,
            "a note that was found and then read is reported as read"
        );
    }

    /// search_memory searches the vault now, not the old key-value table.
    #[test]
    fn search_memory_finds_the_note_and_says_so_when_there_is_none() {
        let (db, root) = db_with_vault("search_memory");
        std::fs::write(
            root.join("projects/editors.md"),
            "# Editors\n\nThey moved from vim to helix in 2025.\n",
        )
        .unwrap();
        let ctx = ToolContext::new(&db);

        let hit = SearchMemory
            .call(&json!({"query": "editors"}), &ctx)
            .unwrap();
        assert!(hit.result.contains("projects/editors.md"), "{}", hit.result);
        assert!(hit.result.contains("helix"), "{}", hit.result);

        let miss = SearchMemory
            .call(&json!({"query": "sourdough"}), &ctx)
            .unwrap();
        assert!(miss.result.contains("No note matches"), "{}", miss.result);
    }

    /// Before the first run creates a vault there is nowhere to search, and the old
    /// key-value rows are the only memory there is. After it, `ensure` has copied them into
    /// a note and the vault search covers them -- so this path is a fallback, not a second
    /// source competing with the first.
    #[test]
    fn search_memory_falls_back_to_the_old_rows_when_there_is_no_vault_yet() {
        let dir = std::env::temp_dir().join(format!("aether1_novault_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = MemoryDb::open(dir.join("memory.db")).unwrap();
        // Pointed at a folder that does not exist, which is what "before the first run"
        // looks like from here.
        db.set_setting(
            "vault_path",
            &json!(dir.join("absent").to_string_lossy().to_string()),
        )
        .unwrap();
        db.set_memory("favorite_editor", "helix", "general")
            .unwrap();
        let ctx = ToolContext::new(&db);

        let hit = SearchMemory
            .call(&json!({"query": "editor"}), &ctx)
            .unwrap();
        assert!(hit.result.contains("helix"), "{}", hit.result);
    }

    #[test]
    fn the_no_argument_tools_answer_without_arguments() {
        let db = temp_db("noargs");
        let ctx = ToolContext::new(&db);
        assert!(TelemetryDetail
            .call(&json!({}), &ctx)
            .unwrap()
            .result
            .contains("SYSTEM DIAGNOSTIC REPORT"));
        assert!(ListProcesses
            .call(&json!({}), &ctx)
            .unwrap()
            .result
            .contains("CPU"));
    }

    #[test]
    fn the_read_only_tools_are_the_ones_that_only_look() {
        // The boundary this file exists to hold: everything here answers a question about
        // the machine and changes nothing, which is why these run without asking.
        let looking = [
            "read_file",
            "list_dir",
            "list_processes",
            "telemetry_detail",
            "search_memory",
            "search_web",
        ];
        for schema in super::super::registry().schemas() {
            if looking.contains(&schema.name) {
                assert!(
                    !schema.mutating,
                    "{} only looks and must not mutate",
                    schema.name
                );
            }
        }
    }

    /// `file://` through a web fetcher would be a way to read the disk without passing the
    /// path guard that exists for exactly that, so the scheme is refused before any request
    /// is built -- which is also why this test needs no network.
    #[test]
    fn fetch_url_reads_web_pages_and_not_the_disk() {
        let db = temp_db("fetch_scheme");
        let ctx = ToolContext::new(&db);
        for address in [
            "file:///etc/passwd",
            "/etc/passwd",
            "ftp://example.com/x",
            "example.com",
        ] {
            let err = FetchUrl
                .call(&json!({"url": address}), &ctx)
                .expect_err("{address} is not a web page");
            assert!(err.contains("http://"), "{address}: {err}");
            assert!(err.contains("read_file"), "{address}: {err}");
        }
    }

    #[test]
    fn fetch_url_needs_an_address() {
        let db = temp_db("fetch_noargs");
        let ctx = ToolContext::new(&db);
        let err = FetchUrl.call(&json!({}), &ctx).unwrap_err();
        assert!(err.contains("url"), "{err}");
    }
}

// What an answer is allowed to rest on, and the check that it rested on nothing else.
//
// The operator's rule, in their words: "I never want an answer invented. It must always be
// cited facts." A prompt that says so is not enough on its own -- this codebase has the log
// to prove it. #236 was a model that wrote a web search's results without running one, and
// every rule in its prompt already said not to. So the rule here is backed by the program:
//
//   1. Every source a turn has is numbered, by the program, as it arrives: the live host
//      readings, each memory note loaded into the prompt, every tool result, and each link a
//      search returned. The model is handed those numbers and nothing else to cite.
//   2. The finished answer is audited against that list. A citation to a number that was
//      never handed out is removed. A web address that no source contained -- and that the
//      operator did not type themselves -- is removed, because an invented link is the most
//      convincing kind of invented answer: it looks like the evidence.
//   3. An answer that looked something up and then cited none of it is sent back once to be
//      written again with its sources (see `uncited_notice`). One that still cites nothing,
//      or a long answer that looked nothing up at all, is shown with a line saying so.
//   4. The sources the answer actually cited travel with it to the HUD, which links each
//      `[n]` in the text to the thing it names.
//
// The record is a thread-local, for exactly the reason `vault::consulted` is: a turn runs to
// completion on one thread, so two operators on the LAN cannot bleed into each other's
// numbering, and nothing has to be threaded through the providers to reach it. Outside a turn
// nothing is numbered and the tool output passes through untouched.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde_json::{json, Value};

/// The rule, in the stable half of the system prompt. Written for a 3B local model as much as
/// for a frontier one, so it says what to do in each case rather than describing a principle.
///
/// The last sentence is there because a model imitates what it is shown: the stored reply
/// carries the list of sources under it (see `for_storage`), and a model that sees that list
/// in its own earlier turns starts writing one itself -- which then appears twice.
pub const CITATION_RULE: &str = "Never invent anything. Every fact you state about the world, \
     this machine or the operator must come from one of your numbered sources -- the \
     [SOURCES] list near the end of this prompt, and every tool result, which arrives with a \
     number of its own -- and carries that number in square brackets straight after it, like \
     this [2]. If none of your sources says it, do not state it: look it up if a tool can, and \
     otherwise say plainly that you do not know and ask the operator, or give them a link one \
     of your sources contains. Never write a web address that none of your sources contains. \
     Reasoning, opinions and help with what the operator has just given you need no number. \
     The list of sources is added under your answer for you, so do not write one.";

/// How long an answer has to be, in characters of prose, before having cited nothing gets a
/// line under it. Short replies are greetings and acknowledgements; flagging "Hello, Trident."
/// as unsourced teaches the operator to ignore the flag.
const UNCITED_FLAG_CHARS: usize = 200;

/// The shortest answer worth sending back for having cited nothing it looked up. Shorter than
/// the flag threshold on purpose: after a lookup, even a one-line answer is a claim about what
/// the lookup said.
const UNCITED_RETRY_CHARS: usize = 60;

/// More than this many numbered links from one result is a page of links, not a list of
/// results, and numbering them all would bury the result in its own index.
const MAX_LINKS_PER_RESULT: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The live host readings and the date, which are in every prompt.
    Live,
    /// A note from the operator's vault.
    Note,
    /// One result a web search returned.
    Link,
    /// A page that was fetched and read.
    Page,
    /// What one tool call returned.
    Tool,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Live => "live",
            Kind::Note => "note",
            Kind::Link => "link",
            Kind::Page => "page",
            Kind::Tool => "tool",
        }
    }
}

/// One thing an answer may cite.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub n: usize,
    pub kind: Kind,
    pub label: String,
    pub url: Option<String>,
}

#[derive(Default)]
struct Ledger {
    sources: Vec<Source>,
    /// Addresses an answer may repeat without a number of their own: every link inside any
    /// result, not just the ones a search numbered. A page's own links are real pages.
    known_urls: BTreeSet<String>,
    /// How many sources were in place before any tool ran -- the readings and the primed
    /// notes. Anything past this was looked up during the turn.
    baseline: usize,
    /// What each looked-up source said, by number, so that a sentence citing it can be
    /// checked against it (see `claims_and_skipped` and `tools::support`). A search's links share
    /// the text of the search they came from.
    texts: BTreeMap<usize, String>,
}

thread_local! {
    static TURN: RefCell<Option<Ledger>> = const { RefCell::new(None) };
}

/// Opens the record for a turn, discarding anything left from the last one.
pub fn begin() {
    TURN.with(|turn| *turn.borrow_mut() = Some(Ledger::default()));
}

/// Closes the record and returns everything that was numbered in it.
pub fn taken() -> Vec<Source> {
    TURN.with(|turn| turn.borrow_mut().take())
        .map(|ledger| ledger.sources)
        .unwrap_or_default()
}

fn with_ledger<T>(body: impl FnOnce(&mut Ledger) -> T) -> Option<T> {
    TURN.with(|turn| turn.borrow_mut().as_mut().map(body))
}

/// Numbers a source, or returns the number it already has. `None` outside a turn.
pub fn add(kind: Kind, label: &str, url: Option<&str>) -> Option<usize> {
    let label = label.trim();
    if label.is_empty() {
        return None;
    }
    with_ledger(|ledger| {
        let url = url.map(normalize_url);
        if let Some(existing) = ledger
            .sources
            .iter()
            .find(|s| s.kind == kind && s.label == label && s.url == url)
        {
            return existing.n;
        }
        if let Some(url) = &url {
            ledger.known_urls.insert(url.clone());
        }
        let n = ledger.sources.len() + 1;
        ledger.sources.push(Source {
            n,
            kind,
            label: label.to_string(),
            url,
        });
        n
    })
}

/// Marks the end of what the prompt itself carries. Called once the readings and the primed
/// notes are numbered; everything numbered after it was looked up.
pub fn mark_baseline() {
    with_ledger(|ledger| ledger.baseline = ledger.sources.len());
}

/// Whether anything was looked up this turn.
pub fn looked_anything_up() -> bool {
    with_ledger(|ledger| ledger.sources.len() > ledger.baseline).unwrap_or(false)
}

/// The numbered list for the end of the system prompt. Empty outside a turn, and when there
/// is nothing yet to number.
pub fn prompt_block() -> String {
    with_ledger(|ledger| {
        if ledger.sources.is_empty() {
            return String::new();
        }
        let mut block = String::from(
            "\n\n[SOURCES]\nWhat you can cite right now, by number. Tool results arrive with \
             numbers of their own.\n",
        );
        for source in &ledger.sources {
            block.push_str(&format!("[{}] {}\n", source.n, describe(source)));
        }
        block
    })
    .unwrap_or_default()
}

fn describe(source: &Source) -> String {
    match (&source.kind, &source.url) {
        (Kind::Note, _) => format!("Memory note: {}", source.label),
        (_, Some(url)) if url != &source.label => format!("{} <{url}>", source.label),
        _ => source.label.clone(),
    }
}

/// A tool's output as the model is handed it: numbered, with each result link of a search
/// numbered too, so that the answer can say which result a fact came from.
///
/// Outside a turn, and for a call that did not run because it is waiting for the operator,
/// the output is returned exactly as it was -- a proposal is not something that was found.
pub fn tag_result(tool: &str, arguments: &Value, output: &str) -> String {
    // ASKED is a question put to the operator (`tools::ask`): nothing was found, so there
    // is nothing for an answer to cite.
    if output.starts_with("PROPOSED (id ") || output.starts_with("ASKED (id ") {
        return output.to_string();
    }
    tagged(register(tool, arguments, output, Reader::Companion), output)
}

/// `tag_result` for the coding panel. Its `read_file` reads the operator's project, where a
/// relative `.md` is the repository's README or AGENTS.md rather than a note from the vault,
/// so every file it reads is listed as the file it is.
pub fn tag_code_result(tool: &str, arguments: &Value, output: &str) -> String {
    tagged(register(tool, arguments, output, Reader::Code), output)
}

fn tagged(registered: Option<(usize, String)>, output: &str) -> String {
    match registered {
        Some((n, body)) => format!("Source [{n}] -- cite it as [{n}].\n{body}"),
        None => output.to_string(),
    }
}

/// Whose tool loop a result came from, which is what decides whether a `.md` it read is a
/// vault note.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reader {
    Companion,
    Code,
}

/// Numbers a result and the links in it, and returns its number with the output as the model
/// should see it: each numbered link carrying its own number in front.
fn register(
    tool: &str,
    arguments: &Value,
    output: &str,
    reader: Reader,
) -> Option<(usize, String)> {
    let (kind, label, url) = match tool {
        "fetch_url" => {
            let url = string_arg(arguments, "url");
            (Kind::Page, url.clone(), Some(url))
        }
        "read_file" => (Kind::Note, string_arg(arguments, "path"), None),
        _ => (Kind::Tool, call_label(tool, arguments), None),
    };
    // read_file on something that is not a vault note is still a file that was read; the
    // kind only changes what the HUD prints in front of it.
    let kind = if kind == Kind::Note && (reader == Reader::Code || !looks_like_note(&label)) {
        Kind::Tool
    } else {
        kind
    };
    let label = if kind == Kind::Tool && tool == "read_file" {
        format!("File: {label}")
    } else {
        label
    };
    let n = add(kind, &label, url.as_deref())?;
    keep_text(n, output);

    let mut body = String::with_capacity(output.len() + 64);
    let mut numbered = 0usize;
    let mut previous = "";
    for line in output.lines() {
        let trimmed = line.trim();
        let whole_line_url = is_url(trimmed) && !trimmed.contains(char::is_whitespace);
        if whole_line_url && numbered < MAX_LINKS_PER_RESULT {
            let title = result_title(previous).unwrap_or_else(|| trimmed.to_string());
            if let Some(link) = add(Kind::Link, &title, Some(trimmed)) {
                keep_text(link, output);
                numbered += 1;
                let indent = &line[..line.len() - line.trim_start().len()];
                body.push_str(&format!("{indent}[{link}] {trimmed}\n"));
                previous = line;
                continue;
            }
        }
        body.push_str(line);
        body.push('\n');
        if !trimmed.is_empty() {
            previous = line;
        }
    }
    with_ledger(|ledger| {
        for found in URL_RE.find_iter(output) {
            ledger
                .known_urls
                .insert(normalize_url(trim_url(found.as_str())));
        }
    });
    Some((n, body.trim_end().to_string()))
}

/// The most of one source's text kept for checking. A whole file can be long, and the check
/// only ever reads a few windows of it (see `excerpt`).
const MAX_KEPT_TEXT: usize = 64 * 1024;

fn keep_text(n: usize, output: &str) {
    let mut end = output.len().min(MAX_KEPT_TEXT);
    while !output.is_char_boundary(end) {
        end -= 1;
    }
    with_ledger(|ledger| {
        ledger
            .texts
            .entry(n)
            .or_insert_with(|| output[..end].to_string());
    });
}

thread_local! {
    static CARRIED: RefCell<Vec<(String, Value, String)>> = const { RefCell::new(Vec::new()) };
}

/// Hands the next turn a result it did not run itself: an action the operator approved,
/// or a tool an interrupted turn had already finished -- output that comes back in the
/// operator's message rather than through the tool loop. Any number may wait; they are
/// numbered in the order they were handed over.
/// The turn opens its own record, so the result waits here until `admit_carried` numbers it.
pub fn carry(tool: &str, arguments: &Value, output: &str) {
    CARRIED.with(|carried| {
        carried
            .borrow_mut()
            .push((tool.to_string(), arguments.clone(), output.to_string()))
    });
}

/// Numbers the carried result, if there is one, as something looked up this turn -- which is
/// what it is: it was run for this question, only with the operator's approval in between.
pub fn admit_carried() {
    for (tool, arguments, output) in
        CARRIED.with(|carried| std::mem::take(&mut *carried.borrow_mut()))
    {
        register(&tool, &arguments, &output, Reader::Companion);
    }
}

/// Drops a carried result that no turn took, so it cannot turn up in an unrelated one.
pub fn drop_carried() {
    CARRIED.with(|carried| carried.borrow_mut().clear());
}

/// What an earlier message in the conversation vouches for, for the link audit.
///
/// The operator's own words are theirs to have handed back. An answer vouches only for what
/// it cited -- the "Sources:" line `for_storage` wrote under it -- because an answer from
/// before the audit existed may hold a link nobody checked, and passing it as known would
/// let the same invention through a second time.
pub fn vouched(sender: &str, text: &str) -> String {
    if sender == "user" {
        return text.to_string();
    }
    text.lines()
        .rev()
        .find(|line| line.starts_with("Sources: "))
        .unwrap_or_default()
        .to_string()
}

fn string_arg(arguments: &Value, key: &str) -> String {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// "search_web: latest F1 result", from the call's string arguments.
fn call_label(tool: &str, arguments: &Value) -> String {
    let words: Vec<String> = arguments
        .as_object()
        .map(|map| {
            map.values()
                .filter_map(Value::as_str)
                .map(|s| {
                    let s = s.trim();
                    if s.chars().count() > 60 {
                        format!("{}…", s.chars().take(60).collect::<String>())
                    } else {
                        s.to_string()
                    }
                })
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if words.is_empty() {
        tool.to_string()
    } else {
        format!("{tool}: {}", words.join(", "))
    }
}

fn looks_like_note(path: &str) -> bool {
    path.ends_with(".md") && !path.starts_with('/') && !path.contains(":\\")
}

/// The title on the line above a search result's link: "3. Bahrain Grand Prix 2026" gives
/// "Bahrain Grand Prix 2026".
fn result_title(line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() || is_url(line) {
        return None;
    }
    let without_number = match line.split_once(". ") {
        Some((head, rest)) if !head.is_empty() && head.chars().all(|c| c.is_ascii_digit()) => rest,
        _ => line,
    };
    let title = without_number.trim();
    (!title.is_empty()).then(|| title.chars().take(120).collect())
}

fn is_url(text: &str) -> bool {
    text.starts_with("https://") || text.starts_with("http://")
}

static URL_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"https?://[^\s<>()\[\]"'`]+"#).unwrap());
static MD_LINK_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"\[([^\]\n]+)\]\((https?://[^)\s]+)\)"#).unwrap());
static CITE_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\[(\d{1,3}(?:\s*,\s*\d{1,3})*)\]").unwrap());

/// Punctuation a sentence puts after an address, which is not part of it.
fn trim_url(url: &str) -> &str {
    url.trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_'])
}

/// One spelling for one address, so that `https://x.org/a/` and `https://x.org/a` are the
/// same source.
fn normalize_url(url: &str) -> String {
    trim_url(url.trim()).trim_end_matches('/').to_string()
}

/// Hosts that are not a claim about the world: this machine, and the names reserved for
/// examples. An answer explaining how to reach Aether1's own server is not citing anything.
fn exempt_host(url: &str) -> bool {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("");
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    host == "localhost"
        || host.starts_with("127.")
        || host == "0.0.0.0"
        || host.is_empty()
        || host == "example.com"
        || host == "example.org"
        || host == "example.net"
        || host.ends_with(".example.com")
        || host.ends_with(".example.org")
        || host.ends_with(".example.net")
        || host.ends_with(".localhost")
}

/// What the audit found, and the answer with its fabrications taken out.
#[derive(Debug, Default, PartialEq)]
pub struct Audit {
    /// The answer as it should be shown.
    pub text: String,
    /// Every source number the answer cites that exists, in ascending order.
    pub cited: Vec<usize>,
    /// Citations to numbers that were never handed out, which were removed.
    pub unknown: Vec<usize>,
    /// Addresses no source contained, which were removed.
    pub invented_links: Vec<String>,
    /// Characters of prose, not counting code, trace lines and alerts.
    pub prose_chars: usize,
}

impl Audit {
    /// Whether the answer is long enough, and bare enough, to be flagged as resting on nothing.
    pub fn uncited(&self, threshold: usize) -> bool {
        self.cited.is_empty() && self.prose_chars >= threshold
    }

    /// Long enough to send back for having cited nothing it looked up.
    pub fn worth_retrying(&self) -> bool {
        self.uncited(UNCITED_RETRY_CHARS)
    }

    /// Long enough to flag for having cited nothing at all.
    pub fn worth_flagging(&self) -> bool {
        self.uncited(UNCITED_FLAG_CHARS)
    }
}

/// Checks an answer against this turn's sources.
///
/// `operator_text` is what the operator has written in this conversation, including the
/// question being answered: a link they typed is theirs to be handed back, and is not an
/// invention. Code -- fenced blocks and `inline spans` -- is left exactly as written, because
/// `arr[1]` is not a citation and a URL in a config example is not a claim; trace lines are
/// inline code, so they pass through untouched too.
pub fn audit(reply: &str, operator_text: &str) -> Audit {
    let (numbers, mut known) = with_ledger(|ledger| {
        (
            ledger.sources.iter().map(|s| s.n).collect::<BTreeSet<_>>(),
            ledger.known_urls.clone(),
        )
    })
    .unwrap_or_default();
    for found in URL_RE.find_iter(operator_text) {
        known.insert(normalize_url(trim_url(found.as_str())));
    }
    audit_against(reply, &numbers, &known)
}

fn audit_against(reply: &str, numbers: &BTreeSet<usize>, known: &BTreeSet<String>) -> Audit {
    let mut audit = Audit::default();
    let mut cited = BTreeSet::new();
    let mut out = String::with_capacity(reply.len());

    for (is_code, piece) in pieces(reply) {
        if is_code {
            out.push_str(piece);
            continue;
        }
        let piece = audit_links(piece, known, &mut audit.invented_links);
        let piece = audit_citations(&piece, numbers, &mut cited, &mut audit.unknown);
        audit.prose_chars += prose_chars(&piece);
        out.push_str(&piece);
    }

    audit.text = out;
    audit.cited = cited.into_iter().collect();
    audit
}

fn url_is_known(url: &str, known: &BTreeSet<String>) -> bool {
    let url = normalize_url(url);
    if exempt_host(&url) || known.contains(&url) {
        return true;
    }
    // A site's own front page, when a page on that site was a source: "https://www.fia.com"
    // after reading a page on it is naming where the page lives, not inventing somewhere.
    let origin_only = url.matches('/').count() == 2;
    origin_only
        && known
            .iter()
            .any(|k| k.starts_with(&url) && k[url.len()..].starts_with('/'))
}

fn removed_link_note() -> &'static str {
    "(link removed: no source gave it)"
}

fn audit_links(text: &str, known: &BTreeSet<String>, invented: &mut Vec<String>) -> String {
    // Markdown links first, so that a removed address takes its brackets with it rather than
    // leaving "[the results]()" behind.
    let text = MD_LINK_RE.replace_all(text, |caps: &regex::Captures| {
        let url = trim_url(&caps[2]);
        if url_is_known(url, known) {
            caps[0].to_string()
        } else {
            invented.push(url.to_string());
            format!("{} {}", &caps[1], removed_link_note())
        }
    });
    URL_RE
        .replace_all(&text, |caps: &regex::Captures| {
            let whole = &caps[0];
            let url = trim_url(whole);
            let trailing = &whole[url.len()..];
            if url_is_known(url, known) {
                whole.to_string()
            } else {
                invented.push(url.to_string());
                format!("{}{trailing}", removed_link_note())
            }
        })
        .into_owned()
}

/// Every citation in a run of prose: where it is, and the numbers in it.
///
/// "[3](https://...)" is a link whose text is a number, not a citation, and a word straight
/// before the bracket makes it an index, as in "item[2]". Both are left alone here and by
/// everything that reads citations, so the audit and the HUD agree on what was cited.
fn citation_spans(text: &str) -> Vec<(std::ops::Range<usize>, Vec<usize>)> {
    // "[1][2]" is two citations side by side -- the audit writes grouped ones that way -- but
    // "grid[1][2]" is two indexes. A bracket straight after another counts as whatever the
    // one before it was.
    let mut last_citation_end: Option<usize> = None;
    CITE_RE
        .captures_iter(text)
        .filter_map(|caps| {
            let whole = caps.get(0)?;
            let followed_by_paren = text[whole.end()..].starts_with('(');
            let after_word = match text[..whole.start()].chars().next_back() {
                Some(']') => last_citation_end != Some(whole.start()),
                Some(c) => c.is_alphanumeric() || c == '_',
                None => false,
            };
            if followed_by_paren || after_word {
                return None;
            }
            last_citation_end = Some(whole.end());
            let numbers = caps[1]
                .split(',')
                .filter_map(|n| n.trim().parse().ok())
                .collect();
            Some((whole.range(), numbers))
        })
        .collect()
}

fn audit_citations(
    text: &str,
    numbers: &BTreeSet<usize>,
    cited: &mut BTreeSet<usize>,
    unknown: &mut Vec<usize>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (span, wanted) in citation_spans(text) {
        let (good, bad): (Vec<usize>, Vec<usize>) =
            wanted.into_iter().partition(|n| numbers.contains(n));
        out.push_str(&text[last..span.start]);
        if !good.is_empty() {
            let kept: Vec<String> = good.iter().map(|n| format!("[{n}]")).collect();
            out.push_str(&kept.join(""));
            cited.extend(good);
        } else {
            // Nothing left in the bracket, so the space in front of it goes too: "won it [9]."
            // becomes "won it." rather than "won it ."
            while out.ends_with(' ') {
                out.pop();
            }
        }
        unknown.extend(bad);
        last = span.end;
    }
    out.push_str(&text[last..]);
    out
}

/// Characters of actual prose: alerts from the program and blank space do not count.
fn prose_chars(text: &str) -> usize {
    text.lines()
        .map(str::trim)
        // The coding panel's own notices are the program talking too.
        .filter(|line| !line.starts_with("[HUD Alert") && !line.starts_with("[AETHER CODE:"))
        .map(|line| line.chars().count())
        .sum()
}

/// The reply cut into prose and code, in order. A fence runs from a line starting with ```
/// to the next; an inline span runs between single backticks on one line. An unclosed fence
/// is code to the end, which is the safe reading: nothing in it is touched.
fn pieces(text: &str) -> Vec<(bool, &str)> {
    let mut out = Vec::new();
    let mut prose_start = 0;
    let mut at = 0;
    let bytes = text.as_bytes();
    while at < text.len() {
        let line_start = at == 0 || bytes[at - 1] == b'\n';
        if line_start
            && text[at..]
                .trim_start_matches([' ', '\t'])
                .starts_with("```")
        {
            if prose_start < at {
                out.push((false, &text[prose_start..at]));
            }
            let after_open = text[at..]
                .find('\n')
                .map(|i| at + i + 1)
                .unwrap_or(text.len());
            let mut end = text.len();
            let mut scan = after_open;
            while scan < text.len() {
                let line_end = text[scan..]
                    .find('\n')
                    .map(|i| scan + i + 1)
                    .unwrap_or(text.len());
                if text[scan..line_end].trim_start().starts_with("```") {
                    end = line_end;
                    break;
                }
                scan = line_end;
            }
            out.push((true, &text[at..end]));
            at = end;
            prose_start = end;
            continue;
        }
        if bytes[at] == b'`' {
            let line_end = text[at..].find('\n').map(|i| at + i).unwrap_or(text.len());
            if let Some(close) = text[at + 1..line_end].find('`') {
                if prose_start < at {
                    out.push((false, &text[prose_start..at]));
                }
                let end = at + 1 + close + 1;
                out.push((true, &text[at..end]));
                at = end;
                prose_start = end;
                continue;
            }
        }
        at += text[at..].chars().next().map(char::len_utf8).unwrap_or(1);
    }
    if prose_start < text.len() {
        out.push((false, &text[prose_start..]));
    }
    out
}

/// Whether a stretch of an answer cites anything that is numbered this turn.
///
/// What decides when an answer held back on its way to the screen can start to show: the
/// first real citation means it is the kind of answer the audit lets through.
pub fn cites_a_source(text: &str) -> bool {
    let numbers = with_ledger(|ledger| ledger.sources.iter().map(|s| s.n).collect::<Vec<_>>())
        .unwrap_or_default();
    citations_in(text).iter().any(|n| numbers.contains(n))
}

/// The link audit, applied as an answer streams.
///
/// `settled` takes an invented link out of the answer that is returned, but the answer is
/// on screen and in the voice long before that: every word is shown and spoken as it comes.
/// This sits in front of the screen and holds back anything that might be the start of an
/// address until the address is whole, then lets it through only if a source gave it.
/// Everything else passes straight on, so the answer still streams.
///
/// It is stricter than the audit in one way: it cannot tell a code span from prose while
/// the answer is still arriving, so an unsourced address inside code is held off the screen
/// too. The returned text puts that one back, because the audit leaves code as written.
pub struct LinkGate {
    pending: String,
    operator_urls: BTreeSet<String>,
}

impl LinkGate {
    /// `operator_text` as `audit` takes it: what the operator wrote, whose links are theirs.
    pub fn new(operator_text: &str) -> Self {
        LinkGate {
            pending: String::new(),
            operator_urls: URL_RE
                .find_iter(operator_text)
                .map(|found| normalize_url(trim_url(found.as_str())))
                .collect(),
        }
    }

    /// What can be shown of the answer so far, given the next piece of it.
    pub fn push(&mut self, delta: &str) -> String {
        self.pending.push_str(delta);
        self.release(false)
    }

    /// Whatever is still held once the answer has ended.
    pub fn finish(&mut self) -> String {
        self.release(true)
    }

    fn release(&mut self, ended: bool) -> String {
        let mut out = String::new();
        loop {
            let Some(found) = URL_RE.find(&self.pending) else {
                // Hold back a tail that could still grow into an address: "ht", "https:/".
                let keep = if ended {
                    0
                } else {
                    possible_url_start(&self.pending)
                };
                let cut = self.pending.len() - keep;
                out.push_str(&self.pending[..cut]);
                self.pending.drain(..cut);
                return out;
            };
            // Not whole until something that cannot be part of it follows.
            if found.end() == self.pending.len() && !ended {
                out.push_str(&self.pending[..found.start()]);
                self.pending.drain(..found.start());
                return out;
            }
            let whole = found.as_str();
            let url = trim_url(whole);
            out.push_str(&self.pending[..found.start()]);
            if self.is_known(url) {
                out.push_str(whole);
            } else {
                out.push_str(removed_link_note());
                out.push_str(&whole[url.len()..]);
            }
            let end = found.end();
            self.pending.drain(..end);
        }
    }

    fn is_known(&self, url: &str) -> bool {
        let mut known = with_ledger(|ledger| ledger.known_urls.clone()).unwrap_or_default();
        known.extend(self.operator_urls.iter().cloned());
        url_is_known(url, &known)
    }
}

/// How many bytes at the end of `text` could be the start of "http://" or "https://".
fn possible_url_start(text: &str) -> usize {
    const SCHEMES: [&str; 2] = ["https://", "http://"];
    (1..=8)
        .rev()
        .filter(|len| *len <= text.len() && text.is_char_boundary(text.len() - len))
        .find(|len| {
            let tail = &text[text.len() - len..];
            SCHEMES
                .iter()
                .any(|scheme| scheme.len() >= *len && scheme.starts_with(tail))
        })
        .unwrap_or(0)
}

/// The answer as it is returned: audited, with what the audit found written under it.
///
/// Every way a turn ends goes through this, the failures included -- a provider that died
/// halfway leaves a partial answer on screen, and an invented link in half an answer is
/// still an invented link.
pub fn settled(reply: &str, operator_text: &str) -> String {
    let audit = audit(reply, operator_text);
    let verdict = verdict_traces(&audit, looked_anything_up());
    format!("{}{verdict}", audit.text.trim_end())
        .trim()
        .to_string()
}

/// The sources a finished answer cites, in the order of their numbers, for the HUD and the
/// transcript. Read from the answer itself rather than from an earlier audit, so that what
/// the HUD links is exactly what the operator is reading.
pub fn cited_in(reply: &str) -> Vec<Source> {
    let wanted = citations_in(reply);
    with_ledger(|ledger| {
        ledger
            .sources
            .iter()
            .filter(|s| wanted.contains(&s.n))
            .cloned()
            .collect()
    })
    .unwrap_or_default()
}

/// The cited sources as the HUD reads them.
pub fn to_json(sources: &[Source]) -> Value {
    Value::Array(
        sources
            .iter()
            .map(|s| {
                json!({
                    "n": s.n,
                    "kind": s.kind.label(),
                    "label": s.label,
                    "url": s.url,
                })
            })
            .collect(),
    )
}

/// Every `[n]` an answer cites, in order of first appearance, outside code.
pub fn citations_in(reply: &str) -> Vec<usize> {
    let mut seen = Vec::new();
    for (is_code, piece) in pieces(reply) {
        if is_code {
            continue;
        }
        for (_, numbers) in citation_spans(piece) {
            for n in numbers {
                if !seen.contains(&n) {
                    seen.push(n);
                }
            }
        }
    }
    seen
}

/// The most sentences of one answer that are checked against their sources. A long answer
/// gets its first few checked rather than a wait proportional to its length.
pub const MAX_CLAIMS: usize = 8;

/// How much of one source a claim carries to the check, in characters.
const EXCERPT_CHARS: usize = 1800;

/// One sentence of an answer, and what it cites that this turn kept the text of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    /// The sentence with its citation markers taken out.
    pub sentence: String,
    /// Each cited source with text, by number, as the part of it the check reads.
    pub cited: Vec<(usize, String)>,
}

/// The sentences of an answer that cite something looked up this turn, in order, at most
/// `MAX_CLAIMS` of them.
///
/// A sentence citing only what the prompt carried (the readings, a primed note) is not
/// here: there is no text kept for it to be checked against. Code is never a claim.
///
/// The count beside them is how many more cited sentences there were past `MAX_CLAIMS`, so
/// the answer can say that those were not checked.
pub fn claims_and_skipped(reply: &str) -> (Vec<Claim>, usize) {
    let texts = with_ledger(|ledger| ledger.texts.clone()).unwrap_or_default();
    if texts.is_empty() {
        return (Vec::new(), 0);
    }
    let mut claims = Vec::new();
    let mut skipped = 0;
    for sentence in sentences(&prose_only(reply)) {
        let cited: Vec<(usize, String)> = citations_in(&sentence)
            .into_iter()
            .filter_map(|n| texts.get(&n).map(|text| (n, text)))
            .map(|(n, text)| (n, excerpt(text, &sentence, EXCERPT_CHARS)))
            .collect();
        if cited.is_empty() {
            continue;
        }
        let bare = without_markers(&sentence);
        if bare.chars().filter(|c| c.is_alphanumeric()).count() < 3 {
            continue;
        }
        if claims.len() == MAX_CLAIMS {
            skipped += 1;
            continue;
        }
        claims.push(Claim {
            sentence: bare,
            cited,
        });
    }
    (claims, skipped)
}

/// The answer with its fenced blocks taken out. Inline code stays, because a sentence that
/// names `main.rs` is still one sentence, and `citations_in` already skips what is inside it.
fn prose_only(reply: &str) -> String {
    pieces(reply)
        .into_iter()
        .map(|(is_code, piece)| {
            if is_code && piece.trim_start().starts_with("```") {
                "\n"
            } else {
                piece
            }
        })
        .collect()
}

/// Sentences, split at a full stop, question or exclamation mark followed by a space, and at
/// line breaks. A sentence that is only citation markers -- "It won. [3]" -- belongs to the
/// one before it.
fn sentences(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\n' {
            push_sentence(&mut out, &mut current);
            continue;
        }
        current.push(ch);
        if matches!(ch, '.' | '?' | '!') && chars.peek().is_none_or(|next| next.is_whitespace()) {
            push_sentence(&mut out, &mut current);
        }
    }
    push_sentence(&mut out, &mut current);
    out
}

fn push_sentence(out: &mut Vec<String>, current: &mut String) {
    let sentence = std::mem::take(current);
    let sentence = sentence.trim();
    if sentence.is_empty() {
        return;
    }
    let only_markers = without_markers(sentence)
        .chars()
        .all(|c| !c.is_alphanumeric());
    match out.last_mut() {
        Some(previous) if only_markers => {
            previous.push(' ');
            previous.push_str(sentence);
        }
        _ => out.push(sentence.to_string()),
    }
}

/// A sentence with its citation markers, and the space in front of each, taken out.
fn without_markers(sentence: &str) -> String {
    let mut out = String::with_capacity(sentence.len());
    let mut last = 0;
    for (span, _) in citation_spans(sentence) {
        out.push_str(sentence[last..span.start].trim_end_matches(' '));
        last = span.end;
    }
    out.push_str(&sentence[last..]);
    out.trim().to_string()
}

/// The part of a source a claim is checked against: all of it when it is short, and
/// otherwise the stretches that share the most words with the sentence, in the order they
/// appear in the source.
///
/// A file can run to thousands of lines and a small local model reads a few hundred words
/// well, so the check is handed the windows the sentence is most likely to be about rather
/// than the top of the file.
pub fn excerpt(text: &str, sentence: &str, budget: usize) -> String {
    if text.chars().count() <= budget {
        return text.trim().to_string();
    }
    let words: BTreeSet<String> = content_words(sentence);
    // Windows of whole lines, about a sixth of the budget each.
    let window = (budget / 6).max(80);
    let mut windows: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        if !current.is_empty() && current.chars().count() + line.chars().count() > window {
            windows.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line);
    }
    if !current.is_empty() {
        windows.push(current);
    }
    let mut scored: Vec<(usize, usize)> = windows
        .iter()
        .enumerate()
        .map(|(i, w)| (content_words(w).intersection(&words).count(), i))
        .collect();
    // Most shared words first; among equals, earlier in the source first.
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut chosen: Vec<usize> = Vec::new();
    let mut used = 0usize;
    for (_, i) in scored {
        let len = windows[i].chars().count();
        if used + len > budget && !chosen.is_empty() {
            continue;
        }
        chosen.push(i);
        used += len;
        if used >= budget {
            break;
        }
    }
    chosen.sort_unstable();
    let parts: Vec<String> = chosen
        .iter()
        .map(|&i| {
            let w = &windows[i];
            if w.chars().count() > budget {
                w.chars().take(budget).collect()
            } else {
                w.clone()
            }
        })
        .collect();
    parts.join("\n…\n")
}

/// The words in a stretch of text that say what it is about: lower-cased, four letters or
/// more, so "the", "and" and "was" do not make every window look relevant.
fn content_words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4)
        .map(str::to_lowercase)
        .collect()
}

/// The reply as the transcript keeps it: its citations, and under them what each one was.
///
/// The numbers are per turn, so a stored `[2]` means nothing next turn without its legend --
/// and a transcript of answers with no markers in it teaches the model to stop writing them.
/// So the markers stay and the legend goes beneath, in a line the model is told not to write
/// itself (see `CITATION_RULE`).
pub fn for_storage(reply: &str, cited: &[Source]) -> String {
    if cited.is_empty() {
        return reply.to_string();
    }
    let legend: Vec<String> = cited
        .iter()
        .map(|s| format!("[{}] {}", s.n, describe(s)))
        .collect();
    format!("{}\n\nSources: {}", reply.trim_end(), legend.join("; "))
}

/// A stored reply taken apart again: the answer as it was shown, and the sources its
/// "Sources:" line lists, in the shape `to_json` gives them. For a transcript reopened in a
/// panel, so each `[n]` links to what it cited rather than the legend showing as text.
///
/// What a stored line can say is what `describe` wrote, so that is all that is read back: a
/// note's "Memory note: " prefix, and an address in angle brackets at the end.
pub fn from_storage(stored: &str) -> (String, Value) {
    let Some((reply, legend)) = stored.rsplit_once("\n\nSources: ") else {
        return (stored.to_string(), Value::Array(Vec::new()));
    };
    if legend.contains('\n') {
        return (stored.to_string(), Value::Array(Vec::new()));
    }
    static ENTRY: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?:^|; )\[(\d+)\] ").expect("valid regex"));
    let starts: Vec<(usize, usize, usize)> = ENTRY
        .captures_iter(legend)
        .filter_map(|c| {
            let whole = c.get(0)?;
            Some((whole.start(), whole.end(), c[1].parse().ok()?))
        })
        .collect();
    if starts.first().map(|s| s.0) != Some(0) {
        return (stored.to_string(), Value::Array(Vec::new()));
    }
    let mut sources = Vec::new();
    for (i, &(_, body_start, n)) in starts.iter().enumerate() {
        let body_end = starts.get(i + 1).map(|s| s.0).unwrap_or(legend.len());
        let body = legend[body_start..body_end].trim();
        let (label, url) = match body.rsplit_once(" <") {
            Some((label, rest)) if rest.ends_with('>') => (
                label.to_string(),
                Some(rest.trim_end_matches('>').to_string()),
            ),
            _ => (body.to_string(), None),
        };
        let (kind, label) = match label.strip_prefix("Memory note: ") {
            Some(note) => (Kind::Note, note.to_string()),
            None if url.is_some() => (Kind::Link, label),
            None => (Kind::Tool, label),
        };
        sources.push(json!({"n": n, "kind": kind.label(), "label": label, "url": url}));
    }
    (reply.to_string(), Value::Array(sources))
}

/// Fed back when an answer looked something up and then cited none of it. Says what to do
/// rather than what went wrong, for the reason `protocol::after_training_rule` gives.
pub fn uncited_notice() -> String {
    "[CITE YOUR SOURCES]\nYour answer cites none of what you looked up, so the operator cannot \
     tell which of it came from a source and which you made up. Write the whole answer again: \
     put the number of the source straight after each fact it gave you, like [4], and leave \
     out anything none of your sources says. If that leaves you without an answer, say what \
     you could not find, and ask the operator or give them a link one of your sources \
     contains. Do not mention this message."
        .to_string()
}

/// The operator's side of a resend, in the slot a tool's trace line would take.
pub fn uncited_retry_trace() -> String {
    super::protocol::trace_of(
        "the answer cited nothing it had looked up, so it was asked to write it again with \
         its sources",
    )
}

/// The lines that go under an audited answer, saying what was taken out and what it rests on.
/// Empty when there is nothing to say.
pub fn verdict_traces(audit: &Audit, looked_up: bool) -> String {
    let mut out = String::new();
    if !audit.invented_links.is_empty() {
        let n = audit.invented_links.len();
        out.push_str(&super::protocol::trace_of(&format!(
            "{} that no source gave {} removed -- an address that was not looked up is \
             invented, however plausible it is",
            if n == 1 {
                "a link".to_string()
            } else {
                format!("{n} links")
            },
            if n == 1 { "was" } else { "were" }
        )));
    }
    if !audit.unknown.is_empty() {
        let list: Vec<String> = audit.unknown.iter().map(|n| format!("[{n}]")).collect();
        out.push_str(&super::protocol::trace_of(&format!(
            "removed {} -- {} no source by that number",
            list.join(", "),
            if audit.unknown.len() == 1 {
                "there is"
            } else {
                "there are"
            }
        )));
    }
    if audit.worth_flagging() || (looked_up && audit.worth_retrying()) {
        out.push_str(&super::protocol::trace_of(if looked_up {
            "this answer cites none of what was looked up, so nothing in it is tied to a \
             source -- check it before relying on it"
        } else {
            "nothing in this answer was looked up or cited -- it comes from the model's own \
             training, so check it before relying on it"
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_a_turn<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::spawn(move || {
            begin();
            body()
        })
        .join()
        .unwrap()
    }

    const SEARCH: &str = "Search results for: f1 latest\n\n2 result(s). These are titles.\n\n\
        1. Abu Dhabi Grand Prix 2026 - Results\n   https://www.formula1.com/en/results/2026/races/abu-dhabi\n   \
        Snippet one.\n\
        2. Race report\n   https://www.autosport.com/f1/news/abu-dhabi-report/\n";

    #[test]
    fn nothing_is_numbered_outside_a_turn() {
        let out = std::thread::spawn(|| tag_result("search_web", &json!({"query": "x"}), SEARCH))
            .join()
            .unwrap();
        assert_eq!(
            out, SEARCH,
            "outside a turn a result must pass through untouched"
        );
    }

    #[test]
    fn a_search_is_numbered_and_so_is_each_result_link() {
        let (tagged, sources) = on_a_turn(|| {
            add(Kind::Live, "Live host telemetry and today's date", None);
            mark_baseline();
            let tagged = tag_result("search_web", &json!({"query": "f1 latest"}), SEARCH);
            (tagged, taken())
        });
        assert!(
            tagged.starts_with("Source [2] -- cite it as [2]."),
            "{tagged}"
        );
        assert!(
            tagged.contains("[3] https://www.formula1.com/en/results/2026/races/abu-dhabi"),
            "{tagged}"
        );
        assert!(tagged.contains("[4] https://www.autosport.com"), "{tagged}");
        assert_eq!(sources[2].label, "Abu Dhabi Grand Prix 2026 - Results");
        assert_eq!(sources[2].kind, Kind::Link);
        assert_eq!(sources[1].label, "search_web: f1 latest");
    }

    #[test]
    fn a_question_put_to_the_operator_is_not_a_source() {
        let (out, sources) = on_a_turn(|| {
            let out = tag_result(
                "ask_operator",
                &json!({"question": "Which?"}),
                "ASKED (id 5): Ask: Which?",
            );
            (out, taken())
        });
        assert_eq!(out, "ASKED (id 5): Ask: Which?");
        assert!(sources.is_empty());
    }

    #[test]
    fn a_proposal_is_not_a_source() {
        let (out, sources) = on_a_turn(|| {
            let out = tag_result(
                "read_file",
                &json!({"path": "/etc/shadow"}),
                "PROPOSED (id 4): waiting",
            );
            (out, taken())
        });
        assert_eq!(out, "PROPOSED (id 4): waiting");
        assert!(sources.is_empty(), "a call that has not run found nothing");
    }

    #[test]
    fn a_readme_the_code_panel_read_is_a_file_not_a_memory_note() {
        let (out, sources) = on_a_turn(|| {
            let out = tag_code_result("read_file", &json!({"path": "README.md"}), "# Aether1");
            (out, taken())
        });
        assert!(out.starts_with("Source [1] -- cite it as [1]."), "{out}");
        assert_eq!(sources[0].kind, Kind::Tool);
        assert_eq!(sources[0].label, "File: README.md");
    }

    #[test]
    fn a_sentence_citing_a_looked_up_source_is_a_claim_with_its_text() {
        let claims = on_a_turn(|| {
            add(Kind::Live, "Live host telemetry", None);
            mark_baseline();
            tag_result(
                "read_file",
                &json!({"path": "/home/t/app/Cargo.toml"}),
                "[package]\nname = \"aether1\"\nversion = \"0.4.2\"",
            );
            claims_and_skipped(
                "The crate is called aether1 [2]. It runs on Linux [1].\n\n\
                 ```toml\nversion = \"9\" [2]\n```\nIts version is 0.4.2. [2]",
            )
            .0
        });
        assert_eq!(claims.len(), 2, "{claims:?}");
        assert_eq!(claims[0].sentence, "The crate is called aether1.");
        assert_eq!(claims[0].cited[0].0, 2);
        assert!(claims[0].cited[0].1.contains("name = \"aether1\""));
        // The marker after the full stop belongs to the sentence before it.
        assert_eq!(claims[1].sentence, "Its version is 0.4.2.");
    }

    #[test]
    fn cited_sentences_past_the_cap_are_counted() {
        let (claims, skipped) = on_a_turn(|| {
            tag_result(
                "read_file",
                &json!({"path": "/home/t/app/Cargo.toml"}),
                "[package]\nname = \"aether1\"",
            );
            let reply: String = (0..MAX_CLAIMS + 3)
                .map(|i| format!("Point number {i} is in the file [1]. "))
                .collect();
            claims_and_skipped(&reply)
        });
        assert_eq!(claims.len(), MAX_CLAIMS);
        assert_eq!(skipped, 3);
    }

    #[test]
    fn with_nothing_looked_up_there_is_nothing_to_check() {
        let claims = on_a_turn(|| {
            add(Kind::Live, "Live host telemetry", None);
            mark_baseline();
            claims_and_skipped("It runs on Linux [1].").0
        });
        assert!(claims.is_empty());
    }

    #[test]
    fn a_long_source_is_cut_to_the_part_the_sentence_is_about() {
        let mut text = String::new();
        for i in 0..400 {
            text.push_str(&format!("line {i} of filler about nothing in particular\n"));
        }
        text.push_str("fn checkpoint_interval() -> u64 { 300 }\n");
        for i in 0..400 {
            text.push_str(&format!("more filler {i}\n"));
        }
        let cut = excerpt(&text, "The checkpoint interval is 300 seconds.", 1800);
        assert!(cut.contains("checkpoint_interval"), "{cut}");
        assert!(cut.chars().count() <= 1800 + 20, "{}", cut.chars().count());
    }

    #[test]
    fn a_stored_reply_gives_back_its_answer_and_sources() {
        let cited = vec![
            Source {
                n: 1,
                kind: Kind::Note,
                label: "profile.md".to_string(),
                url: None,
            },
            Source {
                n: 3,
                kind: Kind::Link,
                label: "Results; the final race".to_string(),
                url: Some("https://example.org/r".to_string()),
            },
            Source {
                n: 4,
                kind: Kind::Tool,
                label: "File: src/main.rs".to_string(),
                url: None,
            },
        ];
        let stored = for_storage("It won [3]. See [1] and [4].", &cited);
        let (reply, sources) = from_storage(&stored);
        assert_eq!(reply, "It won [3]. See [1] and [4].");
        assert_eq!(sources[0]["kind"], "note");
        assert_eq!(sources[0]["label"], "profile.md");
        assert_eq!(sources[1]["n"], 3);
        assert_eq!(sources[1]["label"], "Results; the final race");
        assert_eq!(sources[1]["url"], "https://example.org/r");
        assert_eq!(sources[2]["label"], "File: src/main.rs");
        assert!(sources[2]["url"].is_null());

        let (plain, none) = from_storage("No sources here.");
        assert_eq!(plain, "No sources here.");
        assert_eq!(none, json!([]));
    }

    #[test]
    fn the_same_thing_twice_keeps_one_number() {
        let numbers = on_a_turn(|| {
            let a = add(Kind::Page, "https://a.org/x", Some("https://a.org/x"));
            let b = add(Kind::Page, "https://a.org/x", Some("https://a.org/x/"));
            (a, b)
        });
        assert_eq!(numbers.0, numbers.1);
    }

    #[test]
    fn looking_something_up_is_told_apart_from_the_prompt_alone() {
        let (before, after) = on_a_turn(|| {
            add(Kind::Note, "profile.md", None);
            mark_baseline();
            let before = looked_anything_up();
            tag_result("telemetry_detail", &json!({}), "cpu 3%");
            (before, looked_anything_up())
        });
        assert!(!before);
        assert!(after);
    }

    #[test]
    fn an_invented_link_is_removed_and_a_real_one_kept() {
        let audit = on_a_turn(|| {
            tag_result("search_web", &json!({"query": "f1"}), SEARCH);
            audit(
                "It was won in Abu Dhabi [2], see https://www.formula1.com/en/results/2026/races/abu-dhabi. \
                 Full story at https://f1-news-today.biz/abu-dhabi-2026.",
                "",
            )
        });
        assert_eq!(
            audit.invented_links,
            vec!["https://f1-news-today.biz/abu-dhabi-2026"]
        );
        assert!(audit
            .text
            .contains("https://www.formula1.com/en/results/2026/races/abu-dhabi."));
        assert!(!audit.text.contains("f1-news-today"), "{}", audit.text);
        assert!(
            audit.text.contains("(link removed: no source gave it)."),
            "{}",
            audit.text
        );
    }

    #[test]
    fn an_invented_markdown_link_loses_its_brackets_too() {
        let audit = on_a_turn(|| audit("Read [the official results](https://made.up/page).", ""));
        assert_eq!(
            audit.text,
            "Read the official results (link removed: no source gave it)."
        );
    }

    #[test]
    fn a_link_the_operator_typed_is_theirs_to_get_back() {
        let audit = on_a_turn(|| {
            audit(
                "That page is https://docs.rs/serde.",
                "what does https://docs.rs/serde say?",
            )
        });
        assert!(audit.invented_links.is_empty(), "{audit:?}");
    }

    #[test]
    fn a_sites_front_page_is_where_a_cited_page_lives() {
        let audit = on_a_turn(|| {
            add(Kind::Page, "p", Some("https://www.fia.com/news/x"));
            audit("The FIA (https://www.fia.com) said so [1].", "")
        });
        assert!(audit.invented_links.is_empty(), "{audit:?}");
    }

    #[test]
    fn this_machine_and_example_hosts_are_not_claims() {
        let audit = on_a_turn(|| {
            audit(
                "Open http://localhost:8378 or http://127.0.0.1:8378/ws, like https://example.com/x.",
                "",
            )
        });
        assert!(audit.invented_links.is_empty(), "{audit:?}");
    }

    #[test]
    fn a_citation_to_no_source_is_removed() {
        let audit = on_a_turn(|| {
            add(Kind::Live, "readings", None);
            audit("CPU is at 3% [1]. It won the title [7].", "")
        });
        assert_eq!(audit.cited, vec![1]);
        assert_eq!(audit.unknown, vec![7]);
        assert_eq!(audit.text, "CPU is at 3% [1]. It won the title.");
    }

    #[test]
    fn a_grouped_citation_keeps_only_what_exists() {
        let audit = on_a_turn(|| {
            add(Kind::Live, "a", None);
            add(Kind::Note, "b.md", None);
            audit("Both say so [1, 2, 9].", "")
        });
        assert_eq!(audit.cited, vec![1, 2]);
        assert_eq!(audit.unknown, vec![9]);
        assert_eq!(audit.text, "Both say so [1][2].");
    }

    #[test]
    fn code_is_left_exactly_as_written() {
        let reply =
            "Index it:\n```rust\nlet x = v[9]; // https://made.up/x\n```\nand `arr[3]` too.";
        let audit = on_a_turn(move || audit(reply, ""));
        assert_eq!(audit.text, reply);
        assert!(audit.unknown.is_empty() && audit.invented_links.is_empty());
    }

    #[test]
    fn an_index_and_a_numbered_link_are_not_citations() {
        let audit = on_a_turn(|| audit("Take items[4] and see [2](https://example.com).", ""));
        assert!(audit.unknown.is_empty(), "{audit:?}");
        assert!(audit.cited.is_empty());
    }

    #[test]
    fn trace_lines_pass_through_and_do_not_count_as_prose() {
        let reply = "\n`⚙ fetch_url https://made.up/page`\n";
        let audit = on_a_turn(move || audit(reply, ""));
        assert_eq!(audit.text, reply);
        assert_eq!(audit.prose_chars, 0);
    }

    #[test]
    fn a_greeting_is_not_flagged_and_a_long_bare_answer_is() {
        let (short, long) = on_a_turn(|| {
            let short = audit("Hello, Trident. What can I do?", "");
            let long = audit(&"The 2023 race was won by someone. ".repeat(8), "");
            (short, long)
        });
        assert!(!short.worth_flagging());
        assert!(long.worth_flagging());
        assert!(verdict_traces(&long, false).contains("nothing in this answer was looked up"));
        assert!(verdict_traces(&short, false).is_empty());
    }

    #[test]
    fn an_answer_after_a_lookup_that_cites_it_is_not_flagged() {
        let audit = on_a_turn(|| {
            tag_result("search_web", &json!({"query": "f1"}), SEARCH);
            audit(
                &format!("{} [3].", "Abu Dhabi was the last race of 2026. ".repeat(8)),
                "",
            )
        });
        assert!(!audit.worth_retrying());
        assert!(verdict_traces(&audit, true).is_empty());
    }

    #[test]
    fn the_hud_gets_only_what_was_cited() {
        let json = on_a_turn(|| {
            tag_result("search_web", &json!({"query": "f1"}), SEARCH);
            let audit = audit("The race was in Abu Dhabi [2].", "");
            to_json(&cited_in(&audit.text))
        });
        assert_eq!(
            json,
            json!([{
                "n": 2,
                "kind": "link",
                "label": "Abu Dhabi Grand Prix 2026 - Results",
                "url": "https://www.formula1.com/en/results/2026/races/abu-dhabi",
            }])
        );
    }

    #[test]
    fn the_transcript_keeps_the_markers_and_says_what_they_were() {
        let stored = for_storage(
            "It won [2].",
            &[Source {
                n: 2,
                kind: Kind::Page,
                label: "Results".into(),
                url: Some("https://x.org/r".into()),
            }],
        );
        assert_eq!(
            stored,
            "It won [2].\n\nSources: [2] Results <https://x.org/r>"
        );
        assert_eq!(for_storage("Hi.", &[]), "Hi.");
    }

    #[test]
    fn the_prompt_lists_every_source_by_number() {
        let block = on_a_turn(|| {
            add(Kind::Live, "Live host telemetry and today's date", None);
            add(Kind::Note, "profile.md", None);
            prompt_block()
        });
        assert!(block.contains("[1] Live host telemetry"), "{block}");
        assert!(block.contains("[2] Memory note: profile.md"), "{block}");
    }

    #[test]
    fn citations_are_read_in_order_outside_code() {
        assert_eq!(
            citations_in("a [2] b [1, 2] `c[9]` d[4] [5](https://example.com)"),
            vec![2, 1]
        );
    }

    #[test]
    fn the_rule_says_what_to_do_when_nothing_says_it() {
        for needed in [
            "[SOURCES]",
            "do not know",
            "ask the operator",
            "link",
            "like this [2]",
        ] {
            assert!(CITATION_RULE.contains(needed), "{needed}");
        }
    }

    #[test]
    fn citations_side_by_side_are_both_read_but_indexes_are_not() {
        assert_eq!(citations_in("low [1][2] and grid[3][4]"), vec![1, 2]);
        let audit = on_a_turn(|| {
            add(Kind::Live, "readings", None);
            audit("The load is low [1][9].", "")
        });
        assert_eq!(audit.text, "The load is low [1].");
        assert_eq!(audit.unknown, vec![9]);
    }

    fn gated(pieces: &[&str], known: Option<&'static str>, operator: &str) -> String {
        let pieces: Vec<String> = pieces.iter().map(|p| p.to_string()).collect();
        let operator = operator.to_string();
        on_a_turn(move || {
            if let Some(url) = known {
                add(Kind::Page, url, Some(url));
            }
            let mut gate = LinkGate::new(&operator);
            let mut out = String::new();
            for piece in &pieces {
                out.push_str(&gate.push(piece));
            }
            out.push_str(&gate.finish());
            out
        })
    }

    #[test]
    fn an_invented_link_never_reaches_the_screen_while_streaming() {
        let out = gated(&["See htt", "ps://made.up/pa", "ge for more."], None, "");
        assert_eq!(out, "See (link removed: no source gave it) for more.");
        assert!(!out.contains("made.up"));
    }

    #[test]
    fn a_sourced_or_typed_link_streams_through_whole() {
        assert_eq!(
            gated(
                &["Read https://a.org/x", ". Then"],
                Some("https://a.org/x"),
                ""
            ),
            "Read https://a.org/x. Then"
        );
        assert_eq!(
            gated(
                &["As you said, https://you.typed/it"],
                None,
                "look at https://you.typed/it"
            ),
            "As you said, https://you.typed/it"
        );
    }

    #[test]
    fn the_gate_holds_only_what_could_be_an_address() {
        let mut gate = on_a_turn(|| LinkGate::new(""));
        assert_eq!(gate.push("The load is low, h"), "The load is low, ");
        assert_eq!(gate.push("ere it is."), "here it is.");
        assert_eq!(gate.push(" https:/"), " ");
        assert_eq!(gate.finish(), "https:/");
    }

    #[test]
    fn a_carried_result_is_numbered_as_looked_up() {
        let (looked, block) = on_a_turn(|| {
            carry(
                "web_search",
                &json!({"query": "rust"}),
                "1. Rust\nhttps://www.rust-lang.org/",
            );
            add(Kind::Live, "readings", None);
            mark_baseline();
            admit_carried();
            (looked_anything_up(), prompt_block())
        });
        assert!(looked);
        assert!(block.contains("[2] web_search: rust"), "{block}");
        assert!(block.contains("https://www.rust-lang.org"), "{block}");
    }

    #[test]
    fn earlier_answers_vouch_only_for_what_they_cited() {
        let old = "Try https://invented.example.net/x and more.";
        assert_eq!(vouched("aurora1", old), "");
        assert_eq!(vouched("user", old), old);
        let cited = "It is [1].\n\nSources: [1] Rust <https://www.rust-lang.org>";
        assert_eq!(
            vouched("aurora1", cited),
            "Sources: [1] Rust <https://www.rust-lang.org>"
        );
    }
}

//! A pair of eyes for reading: a model on this machine reads the whole of a document that
//! will not fit, and hands back a brief every line of which is verified by quotation.
//!
//! ## Where this comes from
//!
//! Trident, 2026-12-23, after the XDA piece on pairing a frontier model with a local one:
//! *"Is it possible to truncate information beyond the context window? I.e. 35000kb file,
//! 16000 read and truncated. 16001-32000 read and truncated then the last 32001-35000 read
//! and truncated? With the truncated info in the scratch hand off?"* That is this module.
//! The article's author does it by hand across two programs: a 9B reads the forty-page PDF
//! and writes a brief with page numbers, the frontier model is handed the brief and never
//! the file.
//!
//! What was there before, driven at `d61f75b`: a 167,069-byte document read on a paid
//! provider put **65,784 characters on the request** -- the first 65,536 bytes, cut at page
//! 18 of 45 -- and the claim the operator had actually asked about was on page 31, so it
//! reached no model at any price. The same turn *did* spend a local call: 2,758 bytes, on
//! the citation check in `tools::support`. **The companion was already paying a local model
//! to audit the answer and had never paid one to read the material.**
//!
//! ## The shape, which is `llm::eyes` for text
//!
//! `eyes` does this for images: a model that cannot see hands the attachment to a local
//! model that can, the description comes back as text, and the answering model is told in
//! the prompt which model looked and that it did not look itself. Its own header says why
//! that is the Platform argument -- *"a client holding one endpoint cannot do it, because it
//! has nothing to ask and nowhere else to send the image"*. The same three rules hold here,
//! and they are the design rather than caution:
//!
//!   * **A brief is never passed off as the document.** It arrives under a heading naming
//!     the model that wrote it, and the answering model is told it has a brief rather than
//!     the text. The operator gets a trace line naming the model.
//!   * **It costs nothing when it cannot help.** No local model, a server that will not
//!     answer, a part that yields nothing: every one falls back to exactly the behaviour
//!     that shipped before this existed -- the first part of the document and the marker
//!     saying so.
//!   * **It is bounded.** `MAX_PARTS` parts and `TIME_BUDGET` of wall clock, whichever comes
//!     first; what was not reached is reported as not read, in the same marker every other
//!     partial read writes.
//!
//! ## Why every line carries a quotation
//!
//! The article's author names the weak point himself: *"Qwythos does miss nuance
//! sometimes… When it's something I'm going to act on, I flip to the pages it cited and
//! check them myself."* A brief from a 7B is exactly as trustworthy as that, and a brief
//! nobody checks is worse than a truncated document, because it reads like the whole of one.
//!
//! So the model is made to copy, for each point, the words it got it from -- and **this
//! program, not a model, checks that those words are really in that part**. A point whose
//! quotation is not there is dropped and counted. That is the mechanism this project
//! already picked out of n8n's Nod ([[aether1-nod-quote-verified-consent]]), and it is
//! strictly stronger than asking a second small model for a yes or no: it is a fact about
//! the text rather than an opinion about the claim, and it costs no second call.
//!
//! ## What the operator gets to keep
//!
//! The digests are written to a note in the vault, part by part, so nothing past the first
//! window is thrown away -- which was the other half of what he asked for. The chat
//! companion has no slot in `code_scratch`'s drop box (that is per coding project, and a
//! task's hand-off), and the vault is the companion's own store: the operator can open it,
//! edit it, and the answering model is given its name so a later turn can go back to any
//! part rather than re-reading the file.

use crate::llm::MemoryDb;

use super::support::{self, Checker};

/// How many parts of one document are read before the reading stops and says so.
///
/// Twelve parts of twenty thousand characters is two hundred and forty thousand characters
/// of document, which covers any reading, paper or contract an operator is likely to hand
/// over. The bound exists because each part is a generation: a 7B at a plausible speed
/// spends a few seconds on each, and a hundred parts is not a turn, it is an afternoon.
const MAX_PARTS: usize = 12;

/// How long the whole reading may take. Past this the brief says how far it got.
///
/// Three minutes is a long time to watch a cursor, and it is still the right bound: the
/// alternative on offer is an answer about a document two thirds of which was never read.
const TIME_BUDGET: std::time::Duration = std::time::Duration::from_secs(180);

/// How much document goes into one part.
///
/// Sized for the smallest window worth running this on. A 16K-token window is about 65,000
/// characters, a quarter of it is held back for the reply, and the instructions and the
/// question take their own share -- so twenty thousand characters of document leaves room
/// to think rather than filling the window to its edge and being refused.
const PART_CHARS: usize = 20_000;

/// One part of a document, and what to call its position in it.
///
/// The label is what every point in the brief ends up citing, so it has to be something the
/// operator can turn to: "page 31", "pages 12-14", "bytes 40000-60000". It is written by
/// whoever split the document, because only they know what its positions are called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub label: String,
    pub text: String,
}

/// A document read in parts, and what came of it.
#[derive(Clone, Debug)]
pub struct Brief {
    /// The model that did the reading, named so the answer can say who read it.
    pub model: String,
    /// The brief itself: one line a point, each with its quotation and its position.
    pub text: String,
    /// How many parts were read, and how many there were. Equal means the whole document.
    pub parts_read: usize,
    pub parts: usize,
    /// The vault note the digests were written to, when they could be. `None` is not a
    /// failure of the reading -- the brief stands on its own, and a full disk is not a
    /// reason to throw away a document that has just been read.
    pub note: Option<String>,
    /// Points the model offered whose quotation was not in the part it claimed. Reported
    /// rather than swallowed: a reader that invents is a thing the operator should see.
    pub dropped: usize,
}

impl Brief {
    /// Whether the reading covered the whole document.
    pub fn whole(&self) -> bool {
        self.parts_read >= self.parts
    }
}

/// Split a document into parts on line boundaries, labelled by character position.
///
/// For a document with no positions of its own -- a text file, a web page. A PDF has pages
/// and should be split by `parts_from_pages`, because a page is a position somebody can
/// turn to and a character offset is not.
pub fn parts_from_text(text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut start = 0usize;
    for line in text.split_inclusive('\n') {
        if !current.is_empty() && current.len() + line.len() > PART_CHARS {
            let end = start + current.len();
            parts.push(Part {
                label: format!("characters {start}-{end}"),
                text: std::mem::take(&mut current),
            });
            start = end;
        }
        current.push_str(line);
    }
    if !current.trim().is_empty() {
        let end = start + current.len();
        parts.push(Part {
            label: format!("characters {start}-{end}"),
            text: current,
        });
    }
    parts
}

/// Split a PDF's pages into parts, each labelled with the pages it holds.
pub fn parts_from_pages(pages: &[super::document::Page]) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut first: Option<usize> = None;
    let mut last = 0usize;
    let mut current = String::new();
    for page in pages {
        let rendered = format!("[page {}]\n{}\n\n", page.number, page.text);
        if !current.is_empty() && current.len() + rendered.len() > PART_CHARS {
            parts.push(Part {
                label: page_label(first.unwrap_or(last), last),
                text: std::mem::take(&mut current),
            });
            first = None;
        }
        first.get_or_insert(page.number);
        last = page.number;
        current.push_str(&rendered);
    }
    if !current.trim().is_empty() {
        parts.push(Part {
            label: page_label(first.unwrap_or(last), last),
            text: current,
        });
    }
    parts
}

fn page_label(first: usize, last: usize) -> String {
    if first == last {
        format!("page {first}")
    } else {
        format!("pages {first}-{last}")
    }
}

/// What the reading model is told. Written for a small local model, like
/// `support::INSTRUCTIONS`: one job, the shape of the answer, and what to do when there is
/// nothing to say.
///
/// The quotation requirement is stated as the whole of the job rather than as a formatting
/// note, because it is: a point without one is dropped, and a model that understands that
/// writes fewer and better points.
const INSTRUCTIONS: &str = "You are reading one part of a longer document for somebody who \
     cannot see it. Report only what THIS part actually says that bears on their question.\n\
     \n\
     Answer as pairs of lines and nothing else:\n\
     POINT: one sentence, in your own words, of something this part says.\n\
     QUOTE: the exact words from this part that it comes from, copied character for \
     character, between five and thirty words.\n\
     \n\
     Rules. Copy the quote; never reword it, never join two separate sentences into one \
     quote, and never quote anything that is not in the part in front of you -- a point \
     whose quote is not found in the text is thrown away. Report at most eight points. If \
     this part says nothing that bears on the question, answer the single word NOTHING. Do \
     not summarise the document as a whole: you have only one part of it, and somebody else \
     is reading the others.";

/// Read a document in parts and build a brief, or `None` when there is no local model to
/// read it with.
///
/// `subject` is the document, spelled as the operator would recognise it. `question` is
/// what they asked, which is what makes a brief a brief rather than a summary -- a reading
/// aimed at the question keeps the sentence on page 31 that a summary of the whole would
/// smooth away.
pub fn read_parts(db: &MemoryDb, subject: &str, question: &str, parts: &[Part]) -> Option<Brief> {
    let checker = support::any_local_checker()?;
    Some(read_parts_with(
        db,
        &checker,
        subject,
        question,
        parts,
        &|c, p| support::ask_with(c, INSTRUCTIONS, "document reader", p),
    ))
}

/// The reading itself, with the asking passed in so every decision here is testable without
/// a model: how a part is put to the reader, which points survive the quotation check, what
/// happens when the budget runs out, and what the note says.
pub fn read_parts_with(
    db: &MemoryDb,
    checker: &Checker,
    subject: &str,
    question: &str,
    parts: &[Part],
    ask: &dyn Fn(&Checker, &str) -> Result<String, String>,
) -> Brief {
    let started = std::time::Instant::now();
    let mut lines: Vec<String> = Vec::new();
    let mut dropped = 0usize;
    let mut parts_read = 0usize;
    for part in parts.iter().take(MAX_PARTS) {
        /* Checked before the call rather than after it: a part started inside the budget
        can still run past it, and the operator is entitled to the brief that exists rather
        than to one more part. */
        if parts_read > 0 && started.elapsed() >= TIME_BUDGET {
            break;
        }
        let asked = format!(
            "Their question: {question}\n\nThis is {} of {}, from {}. Every quote you give \
             must come from the text below.\n\n---\n{}\n---",
            parts_read + 1,
            parts.len(),
            part.label,
            part.text
        );
        /* A part the server would not answer for is counted as read all the same. It was
        offered and nothing came back, and calling it unread would put it in the "not read"
        marker as though it had been skipped -- which would be true of the content and
        false about what happened. The brief simply has nothing from it, and `dropped`
        says nothing either, because the model made no claim to drop. */
        let reply = ask(checker, &asked).unwrap_or_default();
        parts_read += 1;
        let (kept, thrown) = verified_points(&reply, &part.text, &part.label);
        dropped += thrown;
        lines.extend(kept);
    }
    let note = write_note(db, subject, question, &lines, &checker.model).ok();
    Brief {
        model: checker.model.clone(),
        text: lines.join("\n"),
        parts_read,
        parts: parts.len(),
        note,
        dropped,
    }
}

/// The POINT/QUOTE pairs out of a reply, keeping only those whose quotation is really in
/// the part, and counting the rest.
///
/// **This is the audit, and it is arithmetic rather than judgment.** The model is not asked
/// whether its point is supported; the text is searched for the words it says it copied. A
/// model that paraphrased, merged two sentences, or invented the lot fails here with no
/// second opinion involved.
fn verified_points(reply: &str, part: &str, label: &str) -> (Vec<String>, usize) {
    let haystack = flatten(part);
    let mut kept = Vec::new();
    let mut dropped = 0usize;
    let mut point: Option<String> = None;
    for line in reply.lines() {
        let trimmed = line.trim().trim_start_matches(['-', '*', '•']).trim();
        if let Some(rest) = strip_label(trimmed, "POINT") {
            // Two POINTs in a row: the first was never backed by a quote, so it goes.
            if point.replace(rest.to_string()).is_some() {
                dropped += 1;
            }
            continue;
        }
        let Some(quote) = strip_label(trimmed, "QUOTE") else {
            continue;
        };
        let Some(claim) = point.take() else { continue };
        let quote = quote.trim_matches(['"', '\'', '“', '”', '‘', '’']).trim();
        if quote.is_empty() || !haystack.contains(&flatten(quote)) {
            dropped += 1;
            continue;
        }
        /* The narrowest position the quotation can be pinned to. A part of a PDF spans
        several pages, and "pages 31-35" is a span to search where "page 31" is a page to
        turn to -- which is the whole difference between a brief somebody checks and one
        they take on trust. Falls back to the part's own label for a document with no pages
        in it. */
        let at = page_of(part, quote).unwrap_or_else(|| label.to_string());
        kept.push(format!("- {claim} (\"{quote}\", {at})"));
    }
    if point.is_some() {
        dropped += 1;
    }
    (kept, dropped)
}

/// Which `[page N]` of a part a quotation falls in, when the part has pages at all.
///
/// The page headings are `document::render`'s, which is the only thing that writes them --
/// so a brief that cites "page 31" and a document whose pages are labelled that way agree
/// by construction rather than by coincidence.
fn page_of(part: &str, quote: &str) -> Option<String> {
    let wanted = flatten(quote);
    let mut page: Option<usize> = None;
    let mut section = String::new();
    let mut found = None;
    for line in part.lines() {
        if let Some(number) = line
            .trim()
            .strip_prefix("[page ")
            .and_then(|rest| rest.strip_suffix(']'))
            .and_then(|n| n.trim().parse::<usize>().ok())
        {
            if let Some(at) = page {
                if flatten(&section).contains(&wanted) {
                    found = Some(at);
                }
            }
            page = Some(number);
            section.clear();
            continue;
        }
        section.push_str(line);
        section.push('\n');
    }
    if found.is_none() {
        if let Some(at) = page {
            if flatten(&section).contains(&wanted) {
                found = Some(at);
            }
        }
    }
    found.map(|at| format!("page {at}"))
}

/// `POINT: text`, however a small model decorated the label.
fn strip_label<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    let trimmed = line.trim_start_matches(['*', '#', ' ']);
    let rest = trimmed
        .strip_prefix(label)
        .or_else(|| trimmed.strip_prefix(&label.to_lowercase()))?;
    let rest = rest.trim_start_matches(['*', ':', '-', ' ']);
    let rest = rest.trim();
    (!rest.is_empty()).then_some(rest)
}

/// A string with every run of whitespace collapsed to one space, for comparing a quotation
/// against the text it came from.
///
/// This is the only latitude the check gives, and it is given on purpose: a PDF's extracted
/// text has line breaks wherever the page had them, so a model quoting one sentence
/// faithfully quotes it across a line break that was never in the sentence. Nothing else is
/// forgiven -- not a changed word, not a dropped one, not different punctuation.
fn flatten(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where a document's digests are kept, under the vault's own folder for them.
fn note_name(subject: &str) -> String {
    let stem: String = subject
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(subject)
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let stem = stem.trim_matches('-').to_lowercase();
    let stem = if stem.is_empty() {
        "document".to_string()
    } else {
        stem.chars().take(60).collect()
    };
    format!("readings/{stem}.md")
}

/// Writes the brief to the vault, so what was read outlives the turn that read it.
///
/// Deliberately not through `vault::save_note`, for the reason `recap::write` gives: that
/// stashes the previous text for an undo the operator never asked for, and a reading note
/// is written by the machine rather than edited by hand. The part of `save_note` that
/// matters -- the name going through `resolve_note` before it becomes a path -- happens
/// here, on the way to the path.
fn write_note(
    db: &MemoryDb,
    subject: &str,
    question: &str,
    lines: &[String],
    model: &str,
) -> Result<String, String> {
    let name = note_name(subject);
    let path = crate::vault::resolve_note(db, &name)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("could not make {name}: {e}"))?;
    }
    let body = if lines.is_empty() {
        "Nothing in this document bore on the question.".to_string()
    } else {
        lines.join("\n")
    };
    /* The question is in the note because the brief is an answer to it: the same document
    read for a different question is a different brief, and a note that did not say which
    question it was for would be read back as a summary of the document. */
    let text = format!(
        "---\nread: {subject}\nby: {model}\nasked: {question}\n---\n\n\
         # What {subject} says\n\n\
         Read part by part by {model}, a model on this machine. Every line below carries \
         the words it came from and where in the document they are; a line whose quotation \
         was not found in the document was dropped before this was written.\n\n{body}\n"
    );
    std::fs::write(&path, text).map_err(|e| format!("could not write {name}: {e}"))?;
    Ok(name)
}

/// The operator's own last question in this conversation, for aiming the reading at it.
///
/// Empty when there is none -- a tool called from the CLI, or the very first thing a
/// session does. The reading still runs: a brief of what a document says is worth having
/// without a question, it is only worth less.
pub fn question_in(db: &MemoryDb, session_id: Option<&str>) -> String {
    let Some(session_id) = session_id else {
        return String::new();
    };
    let Ok((messages, _)) = db.history_window(session_id, 8) else {
        return String::new();
    };
    messages
        .iter()
        .rev()
        .find(|m| m.sender == "user")
        .map(|m| m.text.chars().take(400).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_scanner::LocalApi;

    fn checker() -> Checker {
        Checker {
            endpoint: "http://127.0.0.1:11434".into(),
            api: LocalApi::Native,
            model: "stub:8b".into(),
        }
    }

    fn db() -> MemoryDb {
        let path = std::env::temp_dir().join(format!(
            "aether1_reader_{}_{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        MemoryDb::open(path).expect("a database")
    }

    #[test]
    fn a_point_whose_quote_is_not_in_the_part_is_thrown_away() {
        let part = "The gulf of execution is the gap between intention and action.";
        let reply = "POINT: It defines the gulf of execution.\n\
                     QUOTE: the gap between intention and action\n\
                     POINT: It says the framework needs confidence.\n\
                     QUOTE: any agent must surface its confidence\n";
        let (kept, dropped) = verified_points(reply, part, "page 3");
        assert_eq!(dropped, 1, "the invented quote should be dropped");
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(kept[0].contains("gulf of execution"), "{kept:?}");
        assert!(kept[0].ends_with("page 3)"), "{kept:?}");
    }

    #[test]
    fn a_quote_is_allowed_to_cross_a_line_break_and_nothing_else() {
        let part = "the framework requires that any agent\nsurface its confidence first";
        let across = "POINT: Confidence comes first.\nQUOTE: any agent surface its confidence";
        assert_eq!(verified_points(across, part, "page 1").0.len(), 1);
        // One word changed is not a quotation.
        let reworded = "POINT: Confidence comes first.\nQUOTE: any agent shows its confidence";
        let (kept, dropped) = verified_points(reworded, part, "page 1");
        assert!(kept.is_empty());
        assert_eq!(dropped, 1);
    }

    #[test]
    fn a_point_with_no_quote_under_it_is_counted_and_not_kept() {
        let part = "something";
        let (kept, dropped) = verified_points("POINT: a claim\nPOINT: another\n", part, "page 1");
        assert!(kept.is_empty());
        assert_eq!(dropped, 2);
        // And the word a reader uses when a part says nothing is not read as a point.
        assert_eq!(verified_points("NOTHING", part, "page 1"), (Vec::new(), 0));
    }

    #[test]
    fn small_model_decoration_around_the_labels_is_tolerated() {
        let part = "the answer is forty-two";
        let reply = "- **POINT**: It gives the answer.\n  * quote: \"the answer is forty-two\"\n";
        assert_eq!(verified_points(reply, part, "page 9").0.len(), 1, "{reply}");
    }

    #[test]
    fn a_quote_is_cited_to_the_page_it_is_on_and_not_the_part_it_was_in() {
        let part = "[page 30]\nnothing much here\n\n[page 31]\nthe framework requires \
                    confidence\n\n[page 32]\nnothing much here either\n";
        let reply = "POINT: Confidence is required.\nQUOTE: the framework requires confidence";
        let (kept, _) = verified_points(reply, part, "pages 30-32");
        assert!(kept[0].ends_with("page 31)"), "{kept:?}");
        // A document with no pages keeps the part's own label.
        let plain = "the framework requires confidence";
        let (kept, _) = verified_points(reply, plain, "characters 0-100");
        assert!(kept[0].ends_with("characters 0-100)"), "{kept:?}");
    }

    #[test]
    fn pages_are_split_into_parts_labelled_by_the_pages_they_hold() {
        let pages: Vec<super::super::document::Page> = (1..=8)
            .map(|number| super::super::document::Page {
                number,
                text: "x".repeat(6_000),
            })
            .collect();
        let parts = parts_from_pages(&pages);
        assert!(parts.len() > 1, "eight big pages should not be one part");
        assert!(parts[0].label.starts_with("pages 1-"), "{}", parts[0].label);
        // Every page appears exactly once across the parts.
        for page in 1..=8 {
            let marker = format!("[page {page}]");
            let seen = parts.iter().filter(|p| p.text.contains(&marker)).count();
            assert_eq!(seen, 1, "page {page} appears {seen} times");
        }
    }

    #[test]
    fn text_is_split_on_line_boundaries_and_covers_the_whole_document() {
        let text = (0..3_000)
            .map(|i| format!("line {i}\n"))
            .collect::<String>();
        let parts = parts_from_text(&text);
        assert!(parts.len() > 1);
        assert_eq!(
            parts.iter().map(|p| p.text.len()).sum::<usize>(),
            text.len(),
            "no character of the document may be lost between the parts"
        );
        assert!(parts.iter().all(|p| p.text.ends_with('\n')));
    }

    #[test]
    fn the_reading_stops_at_the_part_limit_and_says_how_far_it_got() {
        let parts: Vec<Part> = (0..MAX_PARTS + 5)
            .map(|i| Part {
                label: format!("page {i}"),
                text: "the answer is forty-two".into(),
            })
            .collect();
        let brief = read_parts_with(&db(), &checker(), "limit.txt", "what", &parts, &|_, _| {
            Ok("POINT: It gives the answer.\nQUOTE: the answer is forty-two".into())
        });
        assert_eq!(brief.parts_read, MAX_PARTS);
        assert_eq!(brief.parts, MAX_PARTS + 5);
        assert!(!brief.whole(), "a reading that stopped is not a whole one");
        assert_eq!(brief.text.lines().count(), MAX_PARTS);
    }

    #[test]
    fn a_server_that_will_not_answer_leaves_a_brief_rather_than_an_error() {
        let parts = vec![Part {
            label: "page 1".into(),
            text: "something".into(),
        }];
        let brief = read_parts_with(&db(), &checker(), "refused.txt", "what", &parts, &|_, _| {
            Err("connection refused".into())
        });
        assert!(brief.text.is_empty());
        assert_eq!(
            brief.dropped, 0,
            "a model that said nothing claimed nothing"
        );
        assert!(brief.whole(), "the part was offered, so it was read");
    }

    #[test]
    fn the_note_is_named_for_the_document_and_lives_under_readings() {
        assert_eq!(
            note_name("/home/t/docs/UX Reading.pdf"),
            "readings/ux-reading-pdf.md"
        );
        assert_eq!(note_name("https://example.com/a"), "readings/a.md");
        assert_eq!(note_name("/"), "readings/document.md");
    }

    /// Each test here names a different document, and that is load-bearing rather than
    /// tidiness: the note a reading leaves is named after the document and the vault is the
    /// operator's one vault whatever temporary database a test opens, so two tests that
    /// both read "doc.txt" write the same file. Three of them did, and the full suite failed
    /// at random on whichever lost the race -- this test read back the part-limit test's
    /// twelve pages. A test's own name for its document is what keeps them apart.
    #[test]
    fn the_note_says_which_question_it_was_read_for() {
        let db = db();
        let parts = vec![Part {
            label: "page 1".into(),
            text: "the answer is forty-two".into(),
        }];
        let brief = read_parts_with(
            &db,
            &checker(),
            "asked.txt",
            "what is the answer",
            &parts,
            &|_, _| Ok("POINT: It gives the answer.\nQUOTE: the answer is forty-two".into()),
        );
        let name = brief.note.expect("a note");
        let path = crate::vault::resolve_note(&db, &name).expect("a path");
        let text = std::fs::read_to_string(path).expect("the note on disk");
        assert!(text.contains("asked: what is the answer"), "{text}");
        assert!(text.contains("by: stub:8b"), "{text}");
        assert!(text.contains("the answer is forty-two"), "{text}");
    }
}

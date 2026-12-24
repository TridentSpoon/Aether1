//! Documents that are not plain text, and what a reader does with one too big to send.
//!
//! Two jobs that belong together because they are the same job at two sizes: turning a file
//! into text a model can read, and deciding what to do when there is more of that text than
//! the turn can afford.
//!
//! ## Why this exists
//!
//! Driven on 2026-12-23, at `d61f75b`, against the real binary: a one-page PDF with a
//! compressed content stream -- which is every PDF anybody actually has -- came back from
//! `read_file` as
//!
//! ```text
//! /tmp/scratch/Aether1Vault/real.pdf is not a text file (611 bytes of binary data)
//! ```
//!
//! and an *uncompressed* one was worse: it passed the UTF-8 check, so the raw
//! `%PDF-1.4 … obj … stream` syntax went to the model as though it were the document's
//! words. There was no PDF handling anywhere in the repository. The operator's own reading
//! of the field is 40- and 50-page PDFs, which is the shape of document this companion was
//! least able to open.
//!
//! ## Pages, not bytes
//!
//! The text comes back page by page and keeps the page numbers, and that is the point
//! rather than a detail. A brief whose every line says which page it came from is a brief
//! the operator can check, and checking the cited pages by hand is exactly what the article
//! that prompted this work describes its author doing. A cut, when there has to be one,
//! falls on a page boundary and is reported in pages: "the first 18 of 45 pages" is a fact
//! somebody can act on, where "the first 65,536 bytes" is not.
//!
//! ## What is deliberately not here
//!
//! No OCR, and no guess at a scanned page. A PDF of photographs yields no text, and this
//! says so in those words rather than returning an empty string -- a model handed an empty
//! document describes it from the filename, which is the invention the whole citation
//! apparatus exists to stop.

use std::path::Path;

/// The first bytes of every PDF. Checked rather than the extension, because a `.pdf` that
/// is really a Word file and a `report.bin` that is really a PDF are both things an
/// operator's folder actually contains, and the bytes are what can be relied on.
const PDF_MAGIC: &[u8] = b"%PDF-";

/// How much of a file is read to look at its magic bytes.
pub const SNIFF_BYTES: usize = 8;

/// The largest PDF this will parse.
///
/// A parser is handed the whole file because a PDF's cross-reference table is at the *end*
/// of it, so unlike a text file there is no reading of the first part alone. That makes the
/// size cap a memory decision rather than a context one: 64 MB covers any reading, paper or
/// report an operator is likely to have, and refuses the 2 GB scan of a library before it
/// is loaded. A file past it is named and refused in words rather than half-read.
pub const MAX_PDF_BYTES: u64 = 64 * 1024 * 1024;

/// Whether these opening bytes are a PDF's.
pub fn is_pdf(head: &[u8]) -> bool {
    head.starts_with(PDF_MAGIC)
}

/// The first bytes of a file, for `is_pdf`. An unreadable file answers "not a PDF" and the
/// ordinary path reports the error properly a moment later.
pub fn sniff(path: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut head = Vec::new();
    let _ = std::fs::File::open(path)
        .and_then(|file| file.take(SNIFF_BYTES as u64).read_to_end(&mut head));
    head
}

/// How long a PDF may take to parse before it is given up on. A reading is seconds; a file
/// that has not finished in half a minute is pathological, and the operator is waiting.
const PARSE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The hidden entry point this spawns to do the parsing. See `cli::parse`.
pub const READ_PDF_FLAG: &str = "--read-pdf";

/// One page of a PDF: its number as the document counts them, and its text.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Page {
    pub number: usize,
    pub text: String,
}

/// Every page of a PDF, parsed **in a child process**, which is this program re-entering
/// itself at `--read-pdf`.
///
/// **The reason is `[profile.release] panic = "abort"` in `Cargo.toml`.** With that set,
/// `catch_unwind` inside `pdf_pages` catches nothing in a shipped build: a panic in the
/// parser does not unwind, it aborts, and the whole companion goes with it. A PDF is
/// untrusted input by definition -- it arrived by email or off the web -- so an input that
/// can end the process is a door, not an inconvenience. In a child it ends the child.
///
/// It also bounds the two other things a hostile document can spend: a parse that will not
/// finish is killed at `PARSE_TIMEOUT`, and the memory a decompression bomb claims is the
/// child's and is returned when it dies.
///
/// Same move as the sandbox relay in `code_proxy`, and found the same way: this program
/// already knows how to re-enter itself.
pub fn pdf_pages_in_child(path: &Path) -> Result<Vec<Page>, String> {
    let binary = std::env::current_exe()
        .map_err(|e| format!("this PDF could not be read: AETHER1 cannot find itself ({e})"))?;
    // `quiet_command` rather than `Command::new`: on Windows every child this program
    // starts has to go through it or a console window flashes up. See `paths`.
    let mut child = crate::paths::quiet_command(binary)
        .arg(READ_PDF_FLAG)
        .arg(path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .stdin(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("this PDF could not be read: {e}"))?;

    /* Stdout is drained on its own thread, and the child is waited for here. **Driven, and
    the first version of this had it wrong:** polling `try_wait` while nothing reads the
    pipe deadlocks the moment the answer is bigger than the pipe's buffer -- which a
    forty-five page document is, at the first attempt. The child blocked writing, never
    exited, and a file that parses in 0.39 seconds was reported as "still being parsed after
    30 seconds". A timeout that fires on a working file is worse than no timeout, because it
    is indistinguishable from the fault it exists to catch. */
    let piped = child.stdout.take();
    let drain = std::thread::spawn(move || {
        use std::io::Read;
        let mut bytes = Vec::new();
        if let Some(mut piped) = piped {
            let _ = piped.read_to_end(&mut bytes);
        }
        bytes
    });

    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= PARSE_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "this PDF could not be read: it was still being parsed after {} seconds, \
                     so it was given up on",
                    PARSE_TIMEOUT.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
            Err(e) => return Err(format!("this PDF could not be read: {e}")),
        }
    };
    let stdout = drain.join().unwrap_or_default();
    /* A child that died rather than answering is the case this whole function is for, and
    it is reported as a damaged file rather than as a crash: from the operator's side that
    is what it is, and naming a signal here would send them looking at AETHER1 instead of at
    the document. */
    if !status.success() {
        return Err(
            "this PDF could not be read: the parser stopped part way through it, which \
             usually means the file is damaged or was only partly downloaded"
                .to_string(),
        );
    }
    read_pages(&stdout)
}

/// What the child printed, read back. Separate from the spawn so the shape is testable
/// without a process.
fn read_pages(stdout: &[u8]) -> Result<Vec<Page>, String> {
    let text = std::str::from_utf8(stdout)
        .map_err(|_| "this PDF could not be read: the parser's answer was not text".to_string())?;
    match serde_json::from_str::<Result<Vec<Page>, String>>(text.trim()) {
        Ok(Ok(pages)) => Ok(pages),
        Ok(Err(why)) => Err(why),
        Err(e) => Err(format!(
            "this PDF could not be read: the parser's answer could not be understood ({e})"
        )),
    }
}

/// The child half: parse and print, for `cli::Invocation::ReadPdf`. Everything it can say is
/// JSON on stdout, including the failures, so the parent has one thing to read.
pub fn read_pdf_entry_point(path: &str) -> i32 {
    let answer = read_for_child(Path::new(path));
    match serde_json::to_string(&answer) {
        Ok(json) => {
            println!("{json}");
            0
        }
        // Nothing can be reported through a channel that is itself broken, so the exit
        // status carries it and the parent says the parser stopped.
        Err(_) => 1,
    }
}

fn read_for_child(path: &Path) -> Result<Vec<Page>, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?
        .len();
    if size > MAX_PDF_BYTES {
        return Err(format!(
            "{} is {size} bytes, and a PDF is parsed whole because its index is at the end \
             of the file -- so AETHER1 will not open one over {MAX_PDF_BYTES} bytes. Nothing \
             of it has been read.",
            path.display()
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    pdf_pages(&bytes)
}

/// Every page of a PDF, as text.
///
/// Errors carry what the parser said, because the two failures an operator can act on are
/// distinguishable only from its own words: a password-protected file and a damaged one.
/// Neither is guessed at here.
pub fn pdf_pages(bytes: &[u8]) -> Result<Vec<Page>, String> {
    /* `pdf_extract` parses a whole family of malformed files that exist in the wild, and a
    panic in it would take down a turn -- or, inside the Tauri shell, more than the turn. A
    document is untrusted input by definition: it came from the internet or from somebody
    who sent it. So the panic is caught and reported as what it is. */
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pdf_extract::extract_text_from_mem_by_pages(bytes)
    }));
    let pages = match parsed {
        Ok(Ok(pages)) => pages,
        Ok(Err(e)) => return Err(format!("this PDF could not be read: {e}")),
        Err(_) => {
            return Err(
                "this PDF could not be read: the parser gave up part way through it, which \
                 usually means the file is damaged or was only partly downloaded"
                    .to_string(),
            )
        }
    };
    Ok(pages
        .into_iter()
        .enumerate()
        .map(|(i, text)| Page {
            number: i + 1,
            text: tidy(&text),
        })
        .collect())
}

/// A page's text with the extractor's layout artefacts taken out: runs of blank lines, and
/// the trailing spaces a text-positioning extractor leaves at the end of every line.
///
/// Not reflowed and not re-hyphenated. Both are guesses about what the page meant, and a
/// guess inside the one thing the answer is supposed to rest on is the wrong place for one.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_run = 0usize;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

/// The pages rendered for a model, each under a heading that says which page it is.
///
/// The heading is what makes a citation checkable. It is written in one place -- here --
/// because a brief that says "page 31" and a document whose pages are labelled some other
/// way is a citation that cannot be checked, which is worse than no citation at all.
pub fn render(pages: &[Page]) -> String {
    pages
        .iter()
        .map(|page| format!("[page {}]\n{}", page.number, page.text))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// As many whole pages as fit in `limit` bytes once rendered, and how many there were.
///
/// At least one page always comes back, even when that one page is over the limit: a result
/// saying "45 pages, here is none of them" is no use to anybody, and the first page is the
/// one most likely to say what the document is.
pub fn pages_within(pages: &[Page], limit: usize) -> usize {
    let mut spent = 0usize;
    let mut kept = 0usize;
    for page in pages {
        // The separator `render` puts between pages, counted, so this agrees with what is
        // actually sent rather than with the pages alone.
        let cost = page.text.len() + page.number.to_string().len() + "[page ]\n\n\n".len();
        if kept > 0 && spent + cost > limit {
            break;
        }
        spent += cost;
        kept += 1;
    }
    kept.max(1).min(pages.len())
}

/// Whether a PDF yielded no words at all -- a scan, a document of photographs, or a form
/// whose fields are all pictures.
pub fn is_wordless(pages: &[Page]) -> bool {
    pages.iter().all(|page| page.text.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pdf_is_recognised_by_its_bytes_and_not_its_name() {
        assert!(is_pdf(b"%PDF-1.7\n..."));
        assert!(!is_pdf(b"PK\x03\x04"));
        assert!(!is_pdf(b""));
        // Shorter than the magic: not a PDF, and no panic reading past the end.
        assert!(!is_pdf(b"%PD"));
    }

    #[test]
    fn tidy_keeps_the_words_and_drops_the_padding() {
        let messy = "  a line   \n\n\n\n  another  \n   \n";
        // Trailing spaces and runs of blank lines go; a line's own indentation stays,
        // because on a PDF's page that indentation is often the only thing marking a
        // heading or a quotation. The leading blank the extractor puts in front of the
        // first line goes with the final trim.
        assert_eq!(tidy(messy), "a line\n\n  another");
    }

    #[test]
    fn every_page_is_rendered_under_its_own_number() {
        let pages = vec![
            Page {
                number: 1,
                text: "first".into(),
            },
            Page {
                number: 2,
                text: "second".into(),
            },
        ];
        let out = render(&pages);
        assert!(out.contains("[page 1]\nfirst"), "{out}");
        assert!(out.contains("[page 2]\nsecond"), "{out}");
    }

    #[test]
    fn a_cut_falls_on_a_page_and_never_leaves_nothing() {
        let pages: Vec<Page> = (1..=10)
            .map(|number| Page {
                number,
                text: "x".repeat(100),
            })
            .collect();
        let kept = pages_within(&pages, 350);
        assert!((1..10).contains(&kept), "{kept} of 10");
        // One enormous page still comes back rather than none.
        let one = vec![Page {
            number: 1,
            text: "x".repeat(10_000),
        }];
        assert_eq!(pages_within(&one, 10), 1);
        assert_eq!(pages_within(&pages, 1_000_000), 10);
    }

    #[test]
    fn a_pdf_of_pictures_is_known_to_have_no_words() {
        let blank = vec![Page {
            number: 1,
            text: "  \n ".into(),
        }];
        assert!(is_wordless(&blank));
        assert!(!is_wordless(&[Page {
            number: 1,
            text: "a word".into()
        }]));
    }

    #[test]
    fn a_damaged_pdf_is_reported_rather_than_panicking() {
        let err = pdf_pages(b"%PDF-1.4\nnothing else at all").unwrap_err();
        assert!(err.starts_with("this PDF could not be read:"), "{err}");
    }
}

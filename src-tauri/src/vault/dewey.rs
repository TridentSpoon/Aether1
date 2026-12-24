// The memory palace: a notation that lets the vault outgrow the prompt.
//
// `vault/mod.rs` opened with a claim that was not true: "There is no ceiling, because only
// the relevant part is ever loaded." There is a ceiling, and it is `MAX_PRIMED_BYTES`
// twenty lines below that sentence. `INDEX.md` goes into **every** prompt, capped at 16 KB,
// and past the cap it is cut and marked truncated -- so the tail of the index silently stops
// existing. `search.rs` already names the moment this bites, in its own header: the index
// "stops being enough at the point the index itself is too long to read every turn, which is
// exactly when a vault has become worth having."
//
// Measured on a real corpus of the right size -- a 240-note memory bank with a curated
// one-line pointer per note -- a flat index runs to 25,374 bytes against a 16,384-byte cap.
// **A curated list of notes crosses the limit at around 155 notes.** That is a vault a year
// into use, not a far-future one.
//
// ## Why a notation rather than a bigger index
//
// Dewey's power is not a catalogue that lists every book. It is that the notation encodes
// the subject *hierarchically*, so you narrow without reading the catalogue: 500s for
// science, 530s for physics, and you never look at a list of the library's holdings.
//
// So the part that costs context every turn stops being a growing **list of notes** and
// becomes a small fixed tree of **classes**. The model reads ten lines, calls `find_memory`
// to narrow, and reads one note. Two calls from cold to any note, at any vault size, for a
// prompt cost that does not move. It is the shape `find_skill` and `find_connector` already
// use -- discovery by call, so that N things cost the prompt what 0 things cost -- applied
// to the one place still paying per item.
//
// ## The classes are a compile-time constant, and that is the point
//
// Not "the divisions currently in use", which was the first design and was wrong.
// `llm::system_prompt` carries a warning worth re-reading before touching this: the vault
// sits in the **stable prefix** of the prompt, and a local server re-reads everything from
// the first byte that differs since the last turn. Moving the live readings to the end took
// the stable prefix from 19% to 99% of the prompt. **Anything here that changes when a note
// is written moves that cliff back up and gives the whole win back** -- which rules out
// generating the always-loaded part from the vault's contents at all, however tidy the
// result would look. `CLASSES` is therefore a `const`, `class_table()` returns the same
// bytes on every turn of every conversation forever, and the vault's actual shape is
// revealed by a tool call instead.
//
// ## Where a note's class lives
//
// In the note's YAML frontmatter, `class: 213` -- the operator's call on 2026-12-09, over a
// literal `200-machines/213-desktop.md` folder tree. It is the better answer for three
// reasons that all point the same way. Obsidian reads frontmatter as a *property*, so it
// sorts, filters and builds views on it with no plugin; note names stay names
// (`allergies.md`, not `142.3-allergies.md`); and nothing has to be renamed, so not one of
// the `[[wiki links]]` already in the vault breaks. Markdown stays the truth and the
// notation is a derived view over it, which is the same arrangement #316's graph has.
//
// **An unclassified note is the normal state, not an error.** Every note in every existing
// vault is unclassified, because nothing wrote a class before this module existed. They are
// reachable -- `unfiled` is a class you can ask for -- and the honest reading of a vault
// where nothing is filed yet is that the filing has not been done, not that the memory is
// broken.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};

use crate::llm::MemoryDb;
use crate::tools::{Outcome, Tool, ToolContext};

/// The classes. Fixed, assigned once, and grown only when a subject has no home at all.
///
/// Ten numbered ones, because Dewey's ten is the right number for a reason that has nothing
/// to do with libraries: it is the largest set a reader takes in at a glance, and the
/// always-loaded cost is paid per class. A class whose scope note has to be read twice is a
/// class that should have been two divisions of another.
///
/// Then one lettered one. The ten describe the operator's world; the companion herself was
/// in none of them, so what she settled about her own taste was either misfiled under 100
/// ("The operator ... their preferences") or left unfiled. See its own entry below for why
/// it could not simply be an eleventh number.
///
/// The scope notes matter more than the names. The model is choosing a class from this table
/// alone, with no examples and no list of what is filed where, so each line has to say what
/// falls inside it and -- where two classes touch -- what does not.
const CLASSES: &[(&str, &str, &str)] = &[
    (
        "000",
        "How this memory works",
        "the index itself, what the classes mean, how to file a note",
    ),
    (
        "100",
        "The operator",
        "who they are, how they like to work, their preferences, the people in their life",
    ),
    (
        "200",
        "Machines and environment",
        "hardware, what is installed, how a machine behaves, its quirks -- not what is being \
         built on it",
    ),
    (
        "300",
        "Projects",
        "a named thing being built or maintained, one note per project",
    ),
    (
        "400",
        "Goals and intent",
        "what the operator is working toward, and why -- the direction rather than the work",
    ),
    (
        "500",
        "Decisions and rulings",
        "something that was settled and the reasoning behind it, so it is not relitigated",
    ),
    (
        "600",
        "Conversations",
        "what happened on a day, and archived transcripts of long sessions",
    ),
    (
        "700",
        "Procedures",
        "how to do a thing on this operator's setup -- steps that worked, in order",
    ),
    (
        "800",
        "What the world taught us",
        "articles, comparisons, other projects read and what was concluded about them",
    ),
    (
        "900",
        "Corrections and retired notes",
        "what turned out to be wrong, and what stopped being true but is kept rather than \
         deleted",
    ),
    /* The one class that is not about the operator's world, and the one whose code is not a
    digit.

    A class is the *first character* of a code, so the ten digits are the ten classes and
    there is no eleventh number to give out: `950` is division 95 of class 900, not a class
    of its own. Lettering this one is therefore not decoration -- it is the only way a
    top-level class can exist beside the ten, and it says the right thing besides. Everything
    numbered is what she knows about the operator and their machine; the lettered class is
    what she has settled about herself, and the two can never be filed in the same drawer.

    Scope is written to push back against the nearest mistake, which is 100: a favourite
    colour belongs here when it is *hers* and there when it is *theirs*. */
    (
        "A00",
        "Yourself",
        "what you have settled about yourself -- your own preferences, taste and habits; the \
         operator's belong in 100",
    ),
];

/// The class a note gets when it declares none.
pub const UNFILED: &str = "unfiled";

/// Stop before reading an entire disk, as `search::MAX_NOTES_SCANNED` does and for the same
/// reason: past this it is not a vault, and saying the answer is partial beats sitting there.
pub(super) const MAX_NOTES_SCANNED: usize = 2000;

/// How many notes one `find_memory` reply names.
///
/// A reply longer than this is one the model cannot act on -- it would be choosing between
/// notes it has not read, which is what the next level down of the notation is *for*. When a
/// division holds more than this, the answer is to split it, and the reply says so.
pub(super) const MAX_LISTED: usize = 30;

/// How much of a note's description to carry. One line, and a line that has to be scrolled
/// is not a description.
const MAX_DESCRIPTION_CHARS: usize = 120;

/// The always-loaded class table.
///
/// **This is a pure function of constants and must stay one.** See the note at the top of
/// this file about the prompt's stable prefix: the moment this reflects what is in the
/// vault, writing a note invalidates the attention cache for every turn that follows.
pub fn class_table() -> String {
    let mut out = String::from(
        "\n[MEMORY CLASSES]\nEvery note is filed under one of these classes. This table is the \
         whole catalogue you get for free -- it does not list notes, and it does not change. \
         To find a note, call find_memory with a class and narrow: find_memory(class: \"2\") \
         gives the divisions in use under 200, find_memory(class: \"21\") gives the notes \
         themselves. Two calls reach any note in the vault however large it has grown, so \
         prefer this to guessing and prefer it to assuming a note does not exist.\n",
    );
    for (code, name, scope) in CLASSES {
        out.push_str(&format!("  {code}  {name} — {scope}\n"));
    }
    out.push_str(
        "  When you write a note, give it a `class:` line in its frontmatter so it can be \
         found again. A note with no class is reachable only through \
         find_memory(class: \"unfiled\") and search_memory. When a note stops being true, \
         never delete it: add `status: closed` and `closed-by: <the note that replaces it>`, \
         and write the new fact in its own note.\n",
    );
    out
}

/// One note, as the notation sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filed {
    /// Path relative to the vault root, as the operator sees it in their editor.
    pub note: String,
    /// The three-digit code, or `UNFILED`.
    pub class: String,
    /// One line saying what the note is about.
    pub description: String,
    /// `Some` when the note says it is no longer true: `status: closed` in its frontmatter.
    /// The text is what replaced it (`closed-by:`), or empty when nothing did. A closed note
    /// is kept, never deleted -- it is hidden from a walk unless it is asked for.
    pub closed: Option<String>,
}

/// Reads a note's class and description.
///
/// The description is the forgiving part, and deliberately so: it falls back from the
/// frontmatter to the first heading to the first line of prose, so **every note already in
/// the vault has a usable description without being edited**. A design that required a
/// header before a note could be listed would have made the first run of this report an
/// empty vault.
pub fn classify(text: &str, note: &str) -> Filed {
    let (frontmatter, body) = crate::tools::skills::split_frontmatter(text);

    /* Padded to three digits here, at the one place a class enters the program, so that
    everything downstream can assume one width.

    Found by review on this PR, and it was a real hole rather than untidiness. A note written
    `class: 2` was *grouped* under division `20` by the listing -- which pads for display --
    but narrowing to `"20"` matched note codes by prefix, and `"2"` does not start with
    `"20"`. So the listing offered a call that could not return the note it had just counted,
    and past the three sample names a division shows, the note was unreachable by any class
    walk at all. Padding at the edge rather than teaching each comparison about short codes:
    one rule in one place cannot drift out of step with another. */
    let class = crate::tools::skills::frontmatter_value(frontmatter, "class")
        .map(|c| c.trim().to_string())
        .filter(|c| is_code(c))
        // Upper-cased here for the same reason it is padded here: one width and one spelling,
        // decided at the single place a class enters the program. `class: a00` is the
        // lettered class written in lower case, not an unfiled note.
        .map(|c| format!("{:0<3}", c.to_ascii_uppercase()))
        .unwrap_or_else(|| UNFILED.to_string());

    let description = crate::tools::skills::frontmatter_value(frontmatter, "description")
        .filter(|d| !d.trim().is_empty())
        .or_else(|| {
            body.lines()
                .map(str::trim)
                .find(|line| line.starts_with('#'))
                .map(|line| line.trim_start_matches('#').trim().to_string())
                .filter(|line| !line.is_empty())
        })
        .or_else(|| {
            body.lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_default();

    // Closed, not deleted: a fact that stopped being true stays inspectable, because the
    // reader who has to explain last month's decision needs last month's facts. Only the
    // word `closed` closes a note; anything else (`active`, a typo) leaves it open, so a
    // slip in a header can never hide a note that is still true.
    let closed = crate::tools::skills::frontmatter_value(frontmatter, "status")
        .filter(|status| status.trim().eq_ignore_ascii_case("closed"))
        .map(|_| {
            crate::tools::skills::frontmatter_value(frontmatter, "closed-by")
                .unwrap_or_default()
                .trim()
                .to_string()
        });

    Filed {
        note: note.to_string(),
        class,
        description: super::truncate_chars(&description, MAX_DESCRIPTION_CHARS),
        closed,
    }
}

/// Whether `code` is a usable class: one to three digits, the first of them a real class.
///
/// Padded to three on the way in, so `class: 2` files a note at the top of 200 rather than
/// being rejected. Being strict about this would mean a typo in a header silently unfiles a
/// note, and an unfiled note is the one failure mode this module exists to avoid.
fn is_code(code: &str) -> bool {
    let code = code.trim().to_ascii_uppercase();
    // The first character picks the class and may be a letter -- `A00` is the companion's
    // own. Everything after it is a digit whichever class it is, because divisions and
    // sections are numbered in all of them.
    (1..=3).contains(&code.len())
        && code[1..].chars().all(|c| c.is_ascii_digit())
        && CLASSES
            .iter()
            .any(|(class, _, _)| class.starts_with(&code[..1]))
}

/// Every note in the vault with its class, and whether the scan was cut short.
pub fn filed(db: &MemoryDb) -> (Vec<Filed>, bool) {
    let root = super::vault_path(db);
    filed_in(&root)
}

fn filed_in(root: &Path) -> (Vec<Filed>, bool) {
    let mut names = Vec::new();
    super::collect_notes(root, root, &mut names, 0);
    names.sort();

    let partial = names.len() > MAX_NOTES_SCANNED;
    let out = names
        .into_iter()
        .take(MAX_NOTES_SCANNED)
        .filter_map(|name| {
            let text = std::fs::read_to_string(root.join(&name)).ok()?;
            Some(classify(&text, &name))
        })
        .collect();
    (out, partial)
}

/// Normalises what the model asked for into a prefix to match class codes against.
///
/// `"200"` and `"2"` are the same request, because the table in the prompt spells the
/// classes as three digits and "the whole 200s" is the natural thing to type after reading
/// it. So a padded code has to collapse to the level it names -- but **how many digits were
/// written has to decide that, not how many of them are zero.**
///
/// The first version simply trimmed trailing zeroes, and driving it found why that is wrong:
/// a note filed at the top of a class sits in division `20`, the listing offered
/// `find_memory(class: "20")` as the way to narrow, and that trimmed straight back to `"2"`
/// and returned the division listing again. A suggested next call that returns the same page
/// is worse than no suggestion, because the model has no way to tell it is going in circles.
///
/// By length instead, every level is reachable and nothing collapses into anything else:
///
/// | asked | means |
/// | --- | --- |
/// | `2` | class 200 |
/// | `200` | class 200 -- three digits, both trailing zero |
/// | `20` | division 20, the top of class 200 |
/// | `210`, `21` | division 21 |
/// | `213` | section 213 |
fn as_prefix(asked: &str) -> String {
    let upper = asked.trim().to_ascii_uppercase();
    /* The lettered class first, and only when the whole request *is* one: the digit filter
    below cannot see an `A`, and a filter that kept letters too would read "class 200" as
    `CLA`. So `A`, `A0`, `A00` and `A1` are matched exactly, and everything else falls
    through to the numbered classes unchanged. */
    let lettered = (1..=3).contains(&upper.len())
        && upper.starts_with('A')
        && upper[1..].chars().all(|c| c.is_ascii_digit());
    let asked: String = if lettered {
        upper
    } else {
        upper.chars().filter(char::is_ascii_digit).take(3).collect()
    };

    match asked.len() {
        // A class or a division, written at its own length: it already says what it means.
        0..=2 => asked,
        // Three digits, so the zeroes are padding and say which level was meant. `000` is a
        // real class rather than an empty request, which is why this is a match on the
        // suffix and not a trim.
        _ if asked.ends_with("00") => asked[..1].to_string(),
        _ if asked.ends_with('0') => asked[..2].to_string(),
        _ => asked,
    }
}

/// The reply to one `find_memory` call.
pub fn walk(db: &MemoryDb, asked: &str, include_closed: bool) -> String {
    let (all, partial) = filed(db);
    // Only the closed notes this request would have shown: a count taken across the whole
    // vault invites a retry with `include_closed` that finds nothing in the class asked about.
    let closed_hidden = if include_closed {
        0
    } else {
        let unfiled = asked.trim().eq_ignore_ascii_case(UNFILED);
        let prefix = as_prefix(asked);
        all.iter()
            .filter(|n| n.closed.is_some())
            .filter(|n| {
                if unfiled {
                    n.class == UNFILED
                } else {
                    n.class.starts_with(&prefix)
                }
            })
            .count()
    };
    let notes: Vec<Filed> = all
        .into_iter()
        .filter(|n| include_closed || n.closed.is_none())
        .collect();
    let mut reply = walk_notes(db, asked, &notes, partial);
    if closed_hidden > 0 {
        reply.push_str(&format!(
            "\n{closed_hidden} closed note(s) are hidden -- notes that stopped being true and \
             are kept for the record. Call find_memory again with include_closed: true to see \
             them."
        ));
    }
    reply
}

fn walk_notes(db: &MemoryDb, asked: &str, notes: &[Filed], partial: bool) -> String {
    let root = super::vault_path(db);
    if !root.exists() {
        return "There is no vault on this machine yet, so there is nothing filed. It is \
                created on first run."
            .to_string();
    }

    let asked_unfiled = asked.trim().eq_ignore_ascii_case(UNFILED);
    let prefix = as_prefix(asked);

    if asked_unfiled {
        return render_notes(notes, UNFILED, |note| note.class == UNFILED, partial);
    }

    // No class asked for: every class with what is actually in them. This is a tool
    // reply rather than the prompt's table, so counts are fine here -- see the note at the
    // top of this file about why they are not fine there.
    if prefix.is_empty() {
        return render_classes(notes, partial);
    }

    // One digit: the divisions in use under that class.
    if prefix.len() == 1 {
        return render_divisions(notes, &prefix, partial);
    }

    // Two or three: the notes themselves.
    render_notes(
        notes,
        &prefix,
        |note| note.class.starts_with(&prefix),
        partial,
    )
}

fn render_classes(notes: &[Filed], partial: bool) -> String {
    let mut out = String::from("The classes, and how many notes are filed under each.\n\n");
    for (code, name, _) in CLASSES {
        let count = notes
            .iter()
            .filter(|n| n.class.starts_with(&code[..1]))
            .count();
        let held = match count {
            0 => "empty".to_string(),
            1 => "1 note".to_string(),
            n => format!("{n} notes"),
        };
        out.push_str(&format!("  {code}  {name} — {held}\n"));
    }

    let unfiled = notes.iter().filter(|n| n.class == UNFILED).count();
    if unfiled > 0 {
        out.push_str(&format!(
            "\n{unfiled} note(s) have no class yet: find_memory(class: \"unfiled\") lists \
             them. They are still found by search_memory.\n"
        ));
    }
    out.push_str(
        "\nNarrow with a class code -- find_memory(class: \"2\") for the divisions under 200.",
    );
    if partial {
        out.push_str(&format!(
            "\nOnly the first {MAX_NOTES_SCANNED} notes were counted; the vault is larger."
        ));
    }
    out
}

fn render_divisions(notes: &[Filed], class: &str, partial: bool) -> String {
    let Some((code, name, scope)) = CLASSES.iter().find(|(code, _, _)| code.starts_with(class))
    else {
        return format!(
            "There is no class {class}. The classes are 000 to 900 in hundreds, plus A00 \
             for what you have settled about yourself; call find_memory with no class to see \
             them."
        );
    };

    // Grouped by the first two digits, which is the division. A `BTreeMap` so the reply is
    // in notation order, which is the order the operator's editor will show them in too.
    let mut divisions: BTreeMap<String, Vec<&Filed>> = BTreeMap::new();
    for note in notes.iter().filter(|n| n.class.starts_with(class)) {
        let division = format!("{:0<2}", &note.class[..note.class.len().min(2)]);
        divisions.entry(division).or_default().push(note);
    }

    if divisions.is_empty() {
        return format!(
            "{code} {name} ({scope}) holds nothing yet. File a note here by giving it a \
             `class: {code}` line."
        );
    }

    let mut out = format!("{code} {name} — {scope}\n\n");
    for (division, held) in &divisions {
        out.push_str(&format!(
            "  {division}0  {} note(s): {}\n",
            held.len(),
            held.iter()
                .take(3)
                .map(|n| n.note.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    /* Suggested as two digits, which `as_prefix` reads as a division whatever its second
    digit is. The displayed codes are three digits because that is the notation, but offering
    one of those back as the next call is what sent the first version round in a circle: a
    division displayed as `200` would have been read as the whole class again. The busiest
    division rather than the first, because it is the one most likely to hold the answer. */
    let busiest = divisions
        .iter()
        .max_by_key(|(_, held)| held.len())
        .map(|(division, _)| division.clone())
        .unwrap_or_else(|| "00".to_string());
    out.push_str(&format!(
        "\nNarrow again for the notes themselves -- find_memory(class: \"{busiest}\")."
    ));
    if partial {
        out.push_str(&format!(
            "\nOnly the first {MAX_NOTES_SCANNED} notes were scanned; the vault is larger."
        ));
    }
    out
}

fn render_notes(
    notes: &[Filed],
    asked: &str,
    keep: impl Fn(&&Filed) -> bool,
    partial: bool,
) -> String {
    let matched: Vec<&Filed> = notes.iter().filter(keep).collect();

    if matched.is_empty() {
        return if asked == UNFILED {
            "Every note in the vault has a class. Nothing is unfiled.".to_string()
        } else {
            format!(
                "Nothing is filed under {asked}. Call find_memory with no class to see which \
                 classes hold anything, or search_memory to look by keyword."
            )
        };
    }

    let shown = matched.len().min(MAX_LISTED);
    let mut out = if asked == UNFILED {
        format!("{} note(s) with no class yet.\n\n", matched.len())
    } else {
        format!("{} note(s) filed under {asked}.\n\n", matched.len())
    };

    for note in matched.iter().take(MAX_LISTED) {
        let class = if note.class == UNFILED {
            String::new()
        } else {
            format!("[{}] ", note.class)
        };
        let closed = match &note.closed {
            None => String::new(),
            Some(by) if by.is_empty() => " [CLOSED -- no longer true]".to_string(),
            Some(by) => format!(" [CLOSED -- no longer true, replaced by {by}]"),
        };
        if note.description.is_empty() {
            out.push_str(&format!("  {class}{}{closed}\n", note.note));
        } else {
            out.push_str(&format!(
                "  {class}{} — {}{closed}\n",
                note.note, note.description
            ));
        }
    }

    if matched.len() > shown {
        out.push_str(&format!(
            "\n{} more not shown. {asked} has grown big enough to want splitting: give its \
             notes distinct third digits and a three-digit class reaches each group.\n",
            matched.len() - shown
        ));
    }
    out.push_str("\nRead any of them with read_file.");
    if partial {
        out.push_str(&format!(
            "\nOnly the first {MAX_NOTES_SCANNED} notes were scanned; the vault is larger."
        ));
    }
    out
}

// ---------------------------------------------------------------- find_memory

pub struct FindMemory;

impl Tool for FindMemory {
    fn name(&self) -> &'static str {
        "find_memory"
    }

    fn description(&self) -> &'static str {
        "Walk the memory vault's classes to find a note, narrowing one level at a time. The class table is in your prompt: call this with a class to see what is filed under it, then again with two digits to see the notes. Use this when you want everything known about a subject rather than notes matching a word -- \"what do I know about their machines at all\" is not a keyword question. Returns note names and one-line descriptions to read with read_file, never the notes themselves."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "class": {
                    "type": "string",
                    "description": "A class code, one to three characters. \"2\" or \"200\" for everything about machines, \"21\" for one division of it, \"213\" for one section, \"A\" or \"A00\" for what you have settled about yourself. Omit it for every class and what each holds. \"unfiled\" for notes with no class yet."
                },
                "include_closed": {
                    "type": "boolean",
                    "description": "Also list notes marked status: closed -- facts that stopped being true and were kept rather than deleted. Off by default, so a walk shows what is true now."
                }
            }
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        // No class is a valid call -- it asks for the top of the tree -- so a missing
        // argument is not an error here, unlike every tool that takes a required query.
        let asked = args.get("class").and_then(Value::as_str).unwrap_or("");
        let include_closed = args
            .get("include_closed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(Outcome::text(walk(ctx.db, asked, include_closed)))
    }

    fn preview(&self, args: &Value) -> String {
        match args.get("class").and_then(Value::as_str) {
            Some(class) if !class.trim().is_empty() => {
                format!("look through memory class {class}")
            }
            _ => "look through the memory classes".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(class: &str, name: &str) -> Filed {
        Filed {
            note: name.to_string(),
            class: class.to_string(),
            description: String::new(),
            closed: None,
        }
    }

    /// The reason this file exists. If this ever starts depending on the vault, the prompt's
    /// stable prefix is gone and #311's 19%-to-99% win goes with it.
    #[test]
    fn the_class_table_is_the_same_bytes_every_time() {
        assert_eq!(class_table(), class_table());
        assert!(class_table().contains("200  Machines and environment"));
    }

    /// The whole claim of the design: the always-loaded part does not grow with the vault.
    /// 4 KB leaves a quarter of `MAX_PRIMED_BYTES` for a table that cannot grow at all.
    #[test]
    fn the_class_table_costs_a_fraction_of_one_primed_note() {
        assert!(
            class_table().len() < 4 * 1024,
            "class table is {} bytes",
            class_table().len()
        );
    }

    #[test]
    fn a_class_comes_off_the_frontmatter() {
        let filed = classify(
            "---\nclass: 213\n---\n# Desktop\n\nIt is a Ryzen.",
            "machine.md",
        );
        assert_eq!(filed.class, "213");
        assert_eq!(filed.description, "Desktop");
    }

    /// A declared description beats the heading, because the operator wrote it on purpose.
    #[test]
    fn a_declared_description_wins() {
        let filed = classify(
            "---\nclass: 100\ndescription: How they like to work\n---\n# Profile\n",
            "profile.md",
        );
        assert_eq!(filed.description, "How they like to work");
    }

    /// Every note in every existing vault is this note. It must still be listable.
    #[test]
    fn a_note_with_no_frontmatter_is_unfiled_but_described() {
        let filed = classify("# Allergies\n\nPenicillin.", "allergies.md");
        assert_eq!(filed.class, UNFILED);
        assert_eq!(filed.description, "Allergies");
    }

    #[test]
    fn prose_with_no_heading_still_describes_itself() {
        let filed = classify("Penicillin, since 2019.\n", "allergies.md");
        assert_eq!(filed.description, "Penicillin, since 2019.");
    }

    /// A typo in a header must not quietly unfile a note by being accepted as a class.
    #[test]
    fn a_nonsense_class_is_unfiled_rather_than_believed() {
        assert_eq!(classify("---\nclass: misc\n---\nx", "n.md").class, UNFILED);
        assert_eq!(classify("---\nclass: 2134\n---\nx", "n.md").class, UNFILED);
        assert_eq!(classify("---\nclass: \n---\nx", "n.md").class, UNFILED);
    }

    /// `class: 2` is what somebody types when they mean the whole class, and refusing it
    /// would unfile the note.
    #[test]
    fn a_short_class_is_still_a_class() {
        assert_eq!(classify("---\nclass: 2\n---\nx", "n.md").class, "200");
        assert_eq!(classify("---\nclass: 21\n---\nx", "n.md").class, "210");
    }

    /// The hole review found: a note written `class: 2` was counted in division 20 and then
    /// could not be reached from it, because `"2"` does not start with `"20"`. Walked here
    /// the whole way -- class listing, division listing, the call it offers, the notes --
    /// because the fault was in the join between those steps and not in any one of them.
    #[test]
    fn a_shorthand_class_is_reachable_by_the_walk_that_counts_it() {
        let filed = classify("---\nclass: 2\n---\n# Shorthand\n", "shorthand.md");
        let notes = vec![filed];

        let divisions = render_divisions(&notes, "2", false);
        assert!(divisions.contains("shorthand.md"), "{divisions}");

        let offered = divisions
            .rsplit_once("class: \"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(code, _)| code.to_string())
            .expect("the listing offers a next call");

        let narrowed = as_prefix(&offered);
        let page = render_notes(&notes, &narrowed, |n| n.class.starts_with(&narrowed), false);
        assert!(
            page.contains("shorthand.md"),
            "narrowing to {offered:?} lost the note it had just counted: {page}"
        );
    }

    #[test]
    fn asking_for_a_class_and_asking_for_its_hundreds_are_the_same_request() {
        assert_eq!(as_prefix("200"), "2");
        assert_eq!(as_prefix("2"), "2");
        assert_eq!(as_prefix("210"), "21");
        assert_eq!(as_prefix("213"), "213");
        assert_eq!(as_prefix(""), "");
        // 000 is a real class, not an empty request.
        assert_eq!(as_prefix("000"), "0");
        // And the lettered class, which the digit filter below it cannot see.
        assert_eq!(as_prefix("A00"), "A");
        assert_eq!(as_prefix("a00"), "A");
        assert_eq!(as_prefix("A"), "A");
        assert_eq!(as_prefix("A0"), "A0");
    }

    /// The circle driving the real app found: a division written at its own length must
    /// narrow to that division, not collapse back to the class and return the same listing.
    #[test]
    fn a_two_digit_division_does_not_collapse_into_its_class() {
        assert_eq!(as_prefix("20"), "20");
        assert_eq!(as_prefix("21"), "21");
    }

    /// Every division the listing offers has to be a call that goes somewhere new. This is
    /// the assertion that would have caught the circle before it was driven.
    #[test]
    fn the_division_a_listing_offers_actually_narrows() {
        // One note at the top of class 200, which is the case that broke: division "20".
        let notes = vec![note("200", "machine.md")];
        let out = render_divisions(&notes, "2", false);
        let offered = out
            .rsplit_once("class: \"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(code, _)| code.to_string())
            .expect("the listing offers a next call");

        let narrowed = as_prefix(&offered);
        assert_ne!(
            narrowed, "2",
            "offering {offered:?} returns the same listing"
        );
        assert!(narrowed.len() >= 2, "offering {offered:?} does not narrow");
        // And it has to reach the note, not an empty page.
        let notes_page = render_notes(&notes, &narrowed, |n| n.class.starts_with(&narrowed), false);
        assert!(notes_page.contains("machine.md"), "{notes_page}");
    }

    /// The busiest division is the one most likely to hold the answer.
    #[test]
    fn the_listing_offers_the_division_with_the_most_in_it() {
        let notes = vec![
            note("213", "a.md"),
            note("213", "b.md"),
            note("220", "c.md"),
        ];
        let out = render_divisions(&notes, "2", false);
        assert!(out.contains("class: \"21\""), "{out}");
    }

    #[test]
    fn a_division_listing_names_what_is_in_it() {
        let notes = vec![note("213", "machine.md"), note("213", "gpu.md")];
        let out = render_divisions(&notes, "2", false);
        assert!(out.contains("210"), "{out}");
        assert!(out.contains("machine.md"), "{out}");
    }

    #[test]
    fn a_class_nobody_has_filed_in_says_how_to_file_in_it() {
        let out = render_divisions(&[], "7", false);
        assert!(out.contains("class: 700"), "{out}");
    }

    /// The reply is a shortlist to choose from, so a division that outgrows it is told to
    /// split rather than silently cut.
    #[test]
    fn an_overgrown_division_is_told_to_split() {
        let notes: Vec<Filed> = (0..MAX_LISTED + 5)
            .map(|i| note("213", &format!("note-{i}.md")))
            .collect();
        let out = render_notes(&notes, "213", |n| n.class.starts_with("213"), false);
        assert!(out.contains("5 more not shown"), "{out}");
        assert!(out.contains("splitting"), "{out}");
    }

    #[test]
    fn an_empty_class_points_at_the_other_two_ways_in() {
        let out = render_notes(&[], "41", |n| n.class.starts_with("41"), false);
        assert!(out.contains("search_memory"), "{out}");
    }

    #[test]
    fn unfiled_notes_are_reachable() {
        let notes = vec![note(UNFILED, "allergies.md"), note("100", "profile.md")];
        let out = render_notes(&notes, UNFILED, |n| n.class == UNFILED, false);
        assert!(out.contains("allergies.md"), "{out}");
        assert!(!out.contains("profile.md"), "{out}");
    }

    #[test]
    fn the_class_listing_says_what_is_not_filed() {
        let notes = vec![note(UNFILED, "allergies.md"), note("213", "machine.md")];
        let out = render_classes(&notes, false);
        assert!(out.contains("1 note(s) have no class yet"), "{out}");
        assert!(
            out.contains("200  Machines and environment — 1 note"),
            "{out}"
        );
        assert!(out.contains("100  The operator — empty"), "{out}");
    }

    #[test]
    fn a_class_that_does_not_exist_is_said_so() {
        let out = render_divisions(&[], "x", false);
        assert!(out.contains("no class"), "{out}");
    }

    #[test]
    fn a_vault_on_disk_is_read_and_classified() {
        let dir = std::env::temp_dir().join(format!("dewey-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("projects")).unwrap();
        std::fs::write(
            dir.join("machine.md"),
            "---\nclass: 213\n---\n# Desktop\n\nRyzen.",
        )
        .unwrap();
        std::fs::write(dir.join("projects/aether1.md"), "# Aether1\n\nThe app.").unwrap();

        let (notes, partial) = filed_in(&dir);
        assert!(!partial);
        assert_eq!(notes.len(), 2);
        let machine = notes.iter().find(|n| n.note == "machine.md").unwrap();
        assert_eq!(machine.class, "213");
        let project = notes
            .iter()
            .find(|n| n.note.ends_with("aether1.md"))
            .unwrap();
        assert_eq!(project.class, UNFILED);
        assert_eq!(project.description, "Aether1");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A note that says `status: closed` is closed; nothing else is. A typo must not hide a
    /// note that is still true.
    #[test]
    fn only_the_word_closed_closes_a_note() {
        let closed = classify(
            "---\nclass: 500\nstatus: closed\nclosed-by: [[new-rule]]\n---\n# Old rule\n",
            "old.md",
        );
        assert_eq!(closed.closed.as_deref(), Some("[[new-rule]]"));

        let bare = classify("---\nstatus: Closed\n---\n# Old\n", "bare.md");
        assert_eq!(bare.closed.as_deref(), Some(""));

        for open in [
            "status: active",
            "status: clsoed",
            "status:",
            "closed-by: x",
        ] {
            let text = format!("---\n{open}\n---\n# Note\n");
            assert_eq!(classify(&text, "n.md").closed, None, "{open}");
        }
        assert_eq!(classify("# No frontmatter\n", "n.md").closed, None);
    }

    /// The listing names what replaced a closed note, so the reader is pointed at the fact
    /// that is true now rather than left with a bare tombstone.
    #[test]
    fn a_closed_note_says_what_replaced_it() {
        let mut old = note("500", "old.md");
        old.closed = Some("new.md".to_string());
        let mut orphan = note("500", "orphan.md");
        orphan.closed = Some(String::new());
        let notes = vec![old, orphan, note("500", "live.md")];
        let page = render_notes(&notes, "50", |n| n.class.starts_with("50"), false);
        assert!(
            page.contains("old.md [CLOSED -- no longer true, replaced by new.md]"),
            "{page}"
        );
        assert!(
            page.contains("orphan.md [CLOSED -- no longer true]"),
            "{page}"
        );
        assert!(!page.contains("live.md ["), "{page}");
    }

    /// The prompt must tell the model how to close a note, and still be a constant.
    #[test]
    fn the_table_says_how_to_close_a_note() {
        assert!(class_table().contains("status: closed"));
        assert!(class_table().len() < 4 * 1024);
    }

    /// Found by review on this PR: the hidden-note count was taken over the whole vault, so a
    /// walk of one class could offer a retry that found nothing there.
    #[test]
    fn the_hidden_count_is_only_for_the_class_asked_about() {
        let dir = std::env::temp_dir().join(format!("dewey-closed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.md"),
            "---\nclass: 500\nstatus: closed\n---\n# A\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("b.md"),
            "---\nclass: 100\nstatus: closed\n---\n# B\n",
        )
        .unwrap();
        std::fs::write(dir.join("c.md"), "---\nclass: 100\n---\n# C\n").unwrap();
        let db = MemoryDb::open(dir.join("memory.db")).unwrap();
        db.set_setting(
            "vault_path",
            &serde_json::Value::String(dir.to_string_lossy().to_string()),
        )
        .unwrap();
        let five = walk(&db, "5", false);
        assert!(five.contains("1 closed note(s) are hidden"), "{five}");
        let two = walk(&db, "2", false);
        assert!(!two.contains("closed note(s) are hidden"), "{two}");
        let top = walk(&db, "", false);
        assert!(top.contains("2 closed note(s) are hidden"), "{top}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Why the companion's class is a letter, as an executable statement of it.
    ///
    /// A class is the first character of a code, so an eleventh *number* cannot exist: `950`
    /// is division 95 of class 900 and would walk straight into the operator's retired
    /// notes. This was nearly shipped as `950` before anyone checked.
    #[test]
    fn an_eleventh_numbered_class_would_have_been_a_division_of_the_ninth() {
        assert_eq!(as_prefix("950"), "95");
        assert_eq!(
            CLASSES
                .iter()
                .find(|(code, _, _)| code.starts_with("9"))
                .map(|(_, name, _)| *name),
            Some("Corrections and retired notes"),
            "a 9-something code belongs to the ninth class, whatever is meant by it"
        );

        // The lettered one, by contrast, cannot be reached from any digit.
        assert!(is_code("A00"));
        assert!(is_code("A"));
        assert!(!is_code("B00"), "only the classes that exist are codes");
        for (code, _, _) in CLASSES.iter().filter(|(code, _, _)| *code != "A00") {
            assert!(
                !code.starts_with('A'),
                "{code} would collide with the lettered class"
            );
        }
    }

    /// Case is settled at the one place a class enters the program, next to the padding and
    /// for the same reason: one spelling downstream, so `class: a00` is the lettered class
    /// rather than an unfiled note.
    #[test]
    fn the_lettered_class_is_normalised_where_it_is_read() {
        assert_eq!(
            classify("---\nclass: a00\n---\n# Me\n", "self.md").class,
            "A00"
        );
        assert_eq!(
            classify("---\nclass: A\n---\n# Me\n", "self.md").class,
            "A00"
        );
    }

    /// The walk reaches her note, and the class listing names the class even when it is
    /// empty -- an operator reading the table has to be able to see that the drawer exists
    /// before anything is in it.
    #[test]
    fn the_walk_reaches_what_she_settled_about_herself() {
        let notes = vec![note("A00", "self.md"), note("100", "profile.md")];
        let classes = render_classes(&notes, false);
        assert!(classes.contains("A00  Yourself — 1 note"), "{classes}");

        let out = render_divisions(&notes, "A", false);
        assert!(out.contains("self.md"), "{out}");
        assert!(
            !out.contains("profile.md"),
            "the operator's class must not be dragged in by the walk: {out}"
        );
    }
}

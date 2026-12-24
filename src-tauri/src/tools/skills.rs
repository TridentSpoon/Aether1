// Procedural memory: a job somebody taught AETHER1 once, kept where it can be found again.
//
// A skill is a folder with a `SKILL.md` in it -- YAML frontmatter naming the skill, then
// prose saying how the job is done. The format is the one agentskills.io publishes, so a
// skill written for another agent is readable here without a converter, and so is anything
// from a public skill library.
//
// The question this module answers is **how a skill reaches the model**, and the answer is
// deliberately not the obvious one.
//
// The obvious design puts an index of every installed skill into the system prompt, so the
// model always knows what it has. Every agent that does this then has to ration what the
// index costs: the one this format comes from caps each description at 60 characters and
// silently cuts the rest, because the index is loaded on every turn whether a skill is
// wanted or not.
//
// AETHER1 cannot afford that design and does not need it. `LOCAL_CTX_BASELINE` is 16K, and
// the comment there says what it is sized for: a system prompt, a tool round, and the
// history a turn sends. There is no room for a list that grows every time somebody installs
// something, and the machine that would suffer first is the 4GB laptop -- the one the whole
// local-model arithmetic exists to serve.
//
// So discovery is a tool call. `find_skill` costs nothing on the turns that do not use it,
// which is nearly all of them, and in exchange the number of installed skills stops
// mattering: a hundred skills cost what two do, because there is no index to grow. That is
// not a workaround for the context budget. It is a better capability that the budget forced.
//
// Two consequences worth naming, because they are the reason to prefer this over the index:
//
//   * **A skill is prose, not authority.** Whatever a `SKILL.md` says, the model still
//     reaches the machine through the same tools and the same `fs_guard` as before, so
//     installing a skill from a stranger cannot widen what AETHER1 may touch. Agents that
//     ship skills naming shell utilities, and run them with the agent's own authority,
//     cannot say that.
//   * **Reading one needs no tool of its own.** `find_skill` returns the path, and
//     `read_file` already reaches it -- the same rule `notes` keeps for the vault. What
//     `find_skill` does carry is each match's body, truncated to a shared budget: the model
//     asked a question whose answer *is* the prose, and sending it back on the next turn
//     instead would cost a round trip on exactly the small local models this is sized for.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{Outcome, Tool, ToolContext};
use crate::paths;

/// Where installed skills live, under the app's own data directory.
///
/// Machine-level rather than per-project: a skill is something the operator taught AETHER1,
/// not a property of one repository. Per-project skills belong next to the per-project
/// policy file and are a separate change -- see the note at the end of this module.
pub const DIR_NAME: &str = "skills";

/// The file that makes a folder a skill.
pub const MANIFEST: &str = "SKILL.md";

/// What one `find_skill` call may send back, across every match together.
///
/// A budget shared between matches rather than one per match, because the cost that matters
/// is what lands in the context window, and three skills are no cheaper than one long one.
const MAX_REPLY_BYTES: usize = 6 * 1024;

/// What a skill's own declared text may cost in a reply header, per field.
///
/// The spec caps `description` at 1,024 characters and `compatibility` at 500, and nothing
/// enforces either here: a `SKILL.md` is a file on the operator's machine, and the reader
/// is deliberately forgiving about what it finds. Reading block scalars made this worth a
/// cap rather than a comment -- before it, an over-long description was one byte, and now
/// it is however long the file says. A header that cannot be cut is a reply budget that is
/// not a budget, and the field this protects is the one a stranger's skill controls.
///
/// Generous against the spec's own limits on purpose: a skill that keeps to them is never
/// touched, and one that does not loses only the tail of a sentence.
const MAX_DECLARED_BYTES: usize = 1_200;

/// What the list of a skill's other files may cost, per skill.
///
/// Small on purpose. The point of the list is that the model knows a `scripts/` folder
/// exists, not that it can plan against every file in it -- `list_dir` reaches the folder
/// once its path is known, and the path is on the line above.
const MAX_BUNDLED_BYTES: usize = 200;

/// The most matches described in one reply, however much budget is left.
///
/// Past a handful the model is choosing between things it cannot all have read, and a
/// ranked list that long is a sign the query was too vague to answer with prose.
const MAX_MATCHES: usize = 4;

/// Where skills are installed, if the machine has a data directory at all.
pub fn root() -> Option<PathBuf> {
    paths::app_data_dir().map(|dir| dir.join(DIR_NAME))
}

/// One installed skill, as far as searching is concerned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// The name from the frontmatter, or the folder's name when the frontmatter has none.
    pub name: String,
    /// The one-line description from the frontmatter. Empty when the skill omits it, which
    /// is worth surfacing rather than hiding: a skill nothing can match is a broken skill.
    pub description: String,
    /// The prose under the frontmatter.
    pub body: String,
    /// The `SKILL.md` itself, so a reply can tell the model what to `read_file`.
    pub manifest: PathBuf,
    /// What the skill says it needs of the machine, from the spec's optional
    /// `compatibility` field. Empty when it declares none, which is most skills.
    ///
    /// Worth reading here and nowhere else in the field, because AETHER1 is the thing that
    /// knows the answer: "requires Python 3.14 and uv" is a question about this machine,
    /// and an agent that is only a client of an endpoint can do nothing with it but repeat
    /// it. Shown to the model so a skill whose needs are not met is not followed blindly.
    pub compatibility: String,
    /// What else is in the skill's folder, beside the `SKILL.md` -- the names only, a
    /// directory marked with a trailing slash.
    ///
    /// The spec's progressive disclosure has three steps, and this is what makes the third
    /// one reachable: the body of a `SKILL.md` says "see REFERENCE.md" or "run
    /// scripts/extract.py", and those paths are relative to a folder the model has never
    /// been told the contents of. Reading them already works -- they sit under the data
    /// directory, which `fs_guard` allows -- but only if the model knows they are there,
    /// and the body that would have said so is the first thing the reply budget cuts.
    pub bundled: Vec<String>,
}

/// Splits a `SKILL.md` into its frontmatter and its body.
///
/// Hand-rolled rather than pulling in a YAML parser, and the shape of a skill's frontmatter
/// is why that is honest rather than lazy: the keys this reads are flat `key: value` lines.
/// A dependency would buy nothing here and the project pins its own supply chain
/// deliberately -- `Cargo.toml` has exactly one HTTP client for the same reason.
///
/// Returns `(frontmatter, body)`. A file with no frontmatter is all body, which is the
/// forgiving reading: prose with no header is still a usable description of a job.
pub(crate) fn split_frontmatter(text: &str) -> (&str, &str) {
    // A leading BOM would stop the delimiter matching and the failure would look like a
    // skill with no frontmatter at all -- confusing, and editors on Windows write them.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rest = match text.strip_prefix("---\n") {
        Some(rest) => rest,
        // Written on Windows, where the delimiter line ends CRLF.
        None => match text.strip_prefix("---\r\n") {
            Some(rest) => rest,
            None => return ("", text),
        },
    };
    for delimiter in ["\n---\n", "\r\n---\r\n", "\n---\r\n", "\r\n---\n"] {
        if let Some(end) = rest.find(delimiter) {
            return (&rest[..end], &rest[end + delimiter.len()..]);
        }
    }
    // An opening delimiter and no closing one. Treating the whole file as frontmatter would
    // lose the prose, which is the part worth having, so treat it as none.
    ("", text)
}

/// Reads one top-level `key: value` out of frontmatter.
///
/// Only top-level keys, and only the first occurrence. Nested keys are skipped by the
/// indentation test rather than parsed: a `metadata:` block in a skill written for another
/// agent must not have its children mistaken for top-level fields.
///
/// **Block scalars are read, and the reason is measured rather than theoretical.** The
/// published skills at `github.com/anthropics/skills` write the longest descriptions as
/// YAML block scalars -- `description: >` or `description: |-` with the text indented
/// underneath -- because a description is now a paragraph of trigger rules, not a line.
/// Three of the nineteen there do (`academy-guide`, `claude-api`, `discernment-nudge`), and
/// read as flat `key: value` the value of each is the indicator itself: a description of
/// `">"`, one byte, with 992, 1068 and 983 characters of trigger text dropped on the floor.
/// A skill nothing can match is a skill that is not installed, and the failure is silent --
/// which is the worst shape a failure can have here, because the operator sees the folder
/// sitting in the skills directory.
///
/// Folded (`>`) joins its lines with spaces and literal (`|`) keeps the newlines, which is
/// what the YAML spec says and, for a description that will be matched word by word, the
/// difference does not matter. The chomping indicators (`-` and `+`) are accepted and
/// ignored for the same reason: they decide trailing newlines, and the value is trimmed.
pub(crate) fn frontmatter_value(frontmatter: &str, key: &str) -> Option<String> {
    let mut lines = frontmatter.lines();
    while let Some(line) = lines.next() {
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        // A top-level line with no colon is not a key. It used to end the search for every
        // key, because the `?` returned from the whole function rather than from the line,
        // so one stray line hid every field under it.
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.trim();

        // `>`, `|`, and either with a chomping indicator: the value is the indented block
        // that follows, not this line.
        if let Some(folded) = block_scalar_style(value) {
            let mut parts: Vec<String> = Vec::new();
            for line in lines.by_ref() {
                // The block ends at the next line that is not indented -- the next
                // top-level key. An empty line inside it is a paragraph break, kept.
                if !line.trim().is_empty() && !line.starts_with(char::is_whitespace) {
                    break;
                }
                parts.push(line.trim().to_string());
            }
            let joined = if folded {
                parts.join(" ")
            } else {
                parts.join("\n")
            };
            return Some(joined.trim().to_string());
        }

        // Quoted because the value contains a colon, which the format requires. Strip the
        // pair rather than leaving quotes in prose the operator will read, and put back the
        // characters the quoting had to escape -- a description that reaches the operator
        // reading `\"deck,\"` was written `"deck,"` and should read that way.
        if let Some(inner) = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .filter(|_| value.len() >= 2)
        {
            return Some(inner.replace("\\\"", "\"").replace("\\\\", "\\"));
        }
        if let Some(inner) = value
            .strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            .filter(|_| value.len() >= 2)
        {
            return Some(inner.replace("''", "'"));
        }
        return Some(value.to_string());
    }
    None
}

/// Whether a frontmatter value is a block-scalar indicator, and whether it folds.
///
/// `Some(true)` for `>`, `>-`, `>+` (folded -- newlines become spaces), `Some(false)` for
/// `|`, `|-`, `|+` (literal), `None` for anything that is an ordinary value. An explicit
/// indentation indicator (`>2`) is accepted too: the block is found by indentation here,
/// not by counting, so the digit changes nothing.
fn block_scalar_style(value: &str) -> Option<bool> {
    let mut chars = value.chars();
    let folded = match chars.next()? {
        '>' => true,
        '|' => false,
        _ => return None,
    };
    // Anything after the indicator must be a chomping or indentation indicator, otherwise
    // this is a value that merely begins with one of those characters.
    if chars.all(|c| matches!(c, '-' | '+') || c.is_ascii_digit()) {
        Some(folded)
    } else {
        None
    }
}

/// Reads a skill from its folder. `None` when there is no `SKILL.md` to read.
fn read_skill(folder: &Path) -> Option<Skill> {
    let manifest = folder.join(MANIFEST);
    let text = std::fs::read_to_string(&manifest).ok()?;
    let (frontmatter, body) = split_frontmatter(&text);
    // A folder name is a worse name than a declared one, but it is a real name, and a skill
    // whose frontmatter is malformed is still prose somebody wrote about doing a job.
    let name = frontmatter_value(frontmatter, "name")
        .filter(|n| !n.is_empty())
        .or_else(|| folder.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default();
    Some(Skill {
        name,
        description: frontmatter_value(frontmatter, "description").unwrap_or_default(),
        body: body.trim().to_string(),
        manifest,
        compatibility: frontmatter_value(frontmatter, "compatibility").unwrap_or_default(),
        bundled: bundled_in(folder),
    })
}

/// The names of everything in a skill's folder except the `SKILL.md`, sorted, directories
/// marked with a trailing slash.
///
/// Top level only. The spec says to keep file references one level deep from `SKILL.md`,
/// and a recursive walk of a real skill is not a list anybody wants in a context window:
/// the published `xlsx` skill has 53 files and `canvas-design` 83, nearly all of them font
/// and schema files that the `SKILL.md` names when it needs them.
fn bundled_in(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == MANIFEST {
                return None;
            }
            let is_dir = entry.path().is_dir();
            Some(if is_dir { format!("{name}/") } else { name })
        })
        .collect();
    names.sort();
    names
}

/// Every skill installed on this machine, sorted by name.
///
/// A machine with no data directory has no skills, which is the same answer as an empty
/// directory and wants no distinct handling: either way there is no procedure to follow.
pub fn installed() -> Vec<Skill> {
    root().map(|root| installed_in(&root)).unwrap_or_default()
}

/// Every skill under one directory, sorted by name.
///
/// Takes the root rather than finding it, so that what the directory walk does can be
/// tested without an environment to set up -- the house rule about decisions living in
/// functions that take their facts as arguments. `installed` is the one caller that knows
/// where skills live.
///
/// A folder without a `SKILL.md` is skipped rather than reported: the skills directory is
/// somewhere an operator puts things, and a stray folder there is not an error worth
/// interrupting a conversation with.
pub fn installed_in(root: &Path) -> Vec<Skill> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut skills: Vec<Skill> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| read_skill(&entry.path()))
        .collect();
    // Stable order so the same query twice gives the same answer: a model that gets a
    // different ranking for an unchanged question has no way to tell what changed.
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

/// The function words that are dropped from a query, whatever their length.
///
/// The length cut below is not enough on its own, and the measurement that proves it is
/// worth keeping: scored against the nineteen published `anthropics/skills` with a frozen
/// trigger set, "What is the capital of France?" returned eighteen of the nineteen and put
/// `theme-factory` first -- because "the" survived the three-character cut and is a
/// substring of "theme", which the old scorer read as a name match worth eight points.
///
/// Deliberately short and closed. This is a list of words that carry no subject in any
/// query, not a stopword corpus: a long list starts dropping words an operator might have
/// named a skill after, and there is no way to tell from inside the function whether
/// "file" is noise or the whole question.
const STOPWORDS: &[&str] = &[
    "about", "after", "again", "also", "and", "any", "are", "because", "been", "before", "being",
    "both", "but", "can", "did", "does", "doing", "done", "during", "each", "every", "for", "from",
    "had", "has", "have", "here", "how", "into", "its", "just", "many", "more", "most", "much",
    "not", "only", "other", "over", "own", "same", "some", "such", "than", "that", "the", "their",
    "them", "then", "there", "these", "they", "this", "those", "under", "very", "was", "were",
    "what", "when", "where", "which", "while", "who", "why", "will", "with", "would", "you",
    "your",
];

/// One word reduced to the form it is compared in: lowercased, and a single trailing "s"
/// taken off anything four characters or longer.
///
/// Crude on purpose, and applied to both sides so it cannot disagree with itself. It exists
/// because the comparison below is by whole word rather than by substring, and whole-word
/// matching with no plural rule loses "Merge these two PDFs" against a skill named `pdf`.
/// Four characters is the floor so that "its", "has" and "gas" survive intact.
fn normalise(word: &str) -> String {
    let word = word.to_lowercase();
    match word.strip_suffix('s') {
        Some(stem) if word.chars().count() >= 4 => stem.to_string(),
        _ => word,
    }
}

/// Every word in a piece of text, in the form terms are compared in.
///
/// A set rather than a list: a skill does not answer a query better for repeating a word,
/// and the bodies this runs over average about 15 KB, where counting occurrences would be
/// ranking by verbosity.
fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(normalise)
        .collect()
}

/// The words a query and a skill are compared on.
///
/// Lowercased, split on anything that is not alphanumeric, anything shorter than three
/// characters dropped, the function words in `STOPWORDS` dropped whatever their length, and
/// what is left reduced by `normalise`. The short words are the ones that match everything
/// -- "a", "in", and "my" -- and a scorer that counts them ranks by sentence length instead
/// of by subject.
fn terms(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3)
        .filter(|word| !STOPWORDS.contains(word))
        .map(normalise)
        .collect()
}

/// The phrases a skill uses to say what it is *not* for.
///
/// Closed and short, and every one of them is an explicit instruction to the reader rather
/// than a hedge: "however", "but" and "prefer" are deliberately absent, because a
/// description that merely qualifies itself is still claiming the subject it qualifies.
///
/// Matched case-insensitively against the description, and the earliest one found cuts it in
/// two. This reads the convention the skills themselves follow -- say what the skill is for,
/// then say what it is not for, in that order, last -- rather than trying to parse English.
const EXCLUSION_MARKERS: &[&str] = &[
    "do not use",
    "don't use",
    "do not trigger",
    "don't trigger",
    "do not apply",
    "never use",
    "never trigger",
    "not for ",
    "skip only",
    "skip when",
    "skip if",
];

/// A description cut into what the skill claims and what it disclaims.
///
/// Both halves matter and they matter differently: a word in the first half is the skill
/// saying "this is my subject", and the same word in the second half is the skill saying
/// "this is the one you want instead", which is the *opposite* signal, not a weaker one.
/// Treating the second half as silence would still leave `xlsx` losing "make me a
/// spreadsheet" to whichever other skill happened to mention the word in passing; treating
/// it as a penalty is what makes the author's own effort count.
fn claim_and_disclaimer(description: &str) -> (&str, &str) {
    let lower = description.to_lowercase();
    match EXCLUSION_MARKERS
        .iter()
        .filter_map(|marker| lower.find(marker))
        .min()
    {
        Some(at) => description.split_at(at),
        None => (description, ""),
    }
}

/// How well a skill answers a query. Zero means it does not.
///
/// Deliberately crude: a name match counts for more than a description match, and a
/// description match for more than a body match, because the name is what the skill claims
/// to be and the body is where a word can appear in passing. There is no corpus here to
/// weight terms against -- an operator has tens of skills, not thousands -- and a scorer
/// nobody can predict is worse for this than one that is obviously about word overlap.
///
/// The comparison is by whole word. It used to be `contains`, and a substring match over a
/// 15 KB body is not a weak signal but a wrong one: it is how "the" reached `theme-factory`
/// through its name, and the same fault the vault's own search still has.
fn score(skill: &Skill, query: &[String]) -> i32 {
    let (claim, disclaimer) = claim_and_disclaimer(&skill.description);
    let name = words(&skill.name);
    let claimed = words(claim);
    let disclaimed = words(disclaimer);
    let body = words(&skill.body);
    let mut total = 0;
    for term in query {
        if name.contains(term) {
            total += 8;
        }
        if claimed.contains(term) {
            total += 4;
        }
        // As heavy as a name match, and negative, so that a skill which has gone to the
        // trouble of naming the word it does not want is pushed under one that merely
        // mentions it -- and under zero, where `rank` drops it, when that is all it had.
        //
        // Only when the claim half does not use the word as well. A word in both halves is
        // the ordinary way one of these is written -- `docx` says it is for "document
        // generation" and then that it is not for "coding tasks unrelated to document
        // generation" -- and penalising that cost `docx` its own "Turn these notes into a
        // Word document", which is measured and was the first version of this.
        if disclaimed.contains(term) && !claimed.contains(term) {
            total -= 8;
        }
        if body.contains(term) {
            total += 1;
        }
    }
    total
}

/// Whether a skill's own claim about itself answers the query at all -- its name or its
/// description, never its body.
///
/// This is the gate, and the body is only ever a tiebreak behind it. Measured: the nineteen
/// published skills average 15,734 bytes of body, "this" appears in eighteen of the
/// nineteen and "file" in sixteen, so a scorer that lets the body create a match returns
/// most of the catalogue for any English sentence -- thirteen of nineteen for "Tell me a
/// joke about cats", eleven of them on a body word alone. A skill's frontmatter is where it
/// says what it is for, and the spec's own advice is to write that description for exactly
/// this question; the body is where it explains how, in prose that mentions everything it
/// touches on the way past.
fn claims_the_query(skill: &Skill, query: &[String]) -> bool {
    let name = words(&skill.name);
    let claimed = words(claim_and_disclaimer(&skill.description).0);
    query
        .iter()
        .any(|term| name.contains(term) || claimed.contains(term))
}

/// The skills that answer a query, best first.
pub fn search(query: &str) -> Vec<Skill> {
    rank(installed(), query)
}

/// Ranks skills against a query, best first, dropping the ones that do not answer it.
///
/// Separate from `search` so the ranking can be tested on skills built in the test rather
/// than on whatever happens to be installed on the machine running the suite.
pub fn rank(skills: Vec<Skill>, query: &str) -> Vec<Skill> {
    let query = terms(query);
    if query.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(i32, Skill)> = skills
        .into_iter()
        .filter(|skill| claims_the_query(skill, &query))
        .map(|skill| (score(&skill, &query), skill))
        .filter(|(score, _)| *score > 0)
        .collect();
    // Score first, then name, so ties do not reorder between identical queries.
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored.into_iter().map(|(_, skill)| skill).collect()
}

/// Cuts to a byte budget on a character boundary, saying so.
fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n[truncated -- read the whole skill with read_file]",
        &text[..end]
    )
}

/// Cuts to a byte budget on a character boundary, with an ellipsis rather than a notice.
///
/// Separate from `truncate`, which tells the model to go and read the whole file. That is
/// the right answer for a body and the wrong one for a header field: the frontmatter *is*
/// what the skill declares about itself, and "read the file for the rest of the
/// description" is advice nobody can act on usefully.
fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

/// Joins names with commas up to a budget, saying how many were left out.
fn truncate_list(names: &[String], max: usize) -> String {
    let mut out = String::new();
    for (i, name) in names.iter().enumerate() {
        let piece = if i == 0 {
            name.clone()
        } else {
            format!(", {name}")
        };
        if out.len() + piece.len() > max {
            return format!("{out} and {} more", names.len() - i);
        }
        out.push_str(&piece);
    }
    out
}

/// Renders matches for the model, inside the shared budget.
fn describe(matches: &[Skill]) -> String {
    let mut out = String::new();
    let mut spent = 0usize;
    for skill in matches.iter().take(MAX_MATCHES) {
        let header = format!(
            "## {}\n{}\n{}\n{}{}\n",
            skill.name,
            if skill.description.is_empty() {
                "(this skill declares no description)".to_string()
            } else {
                clip(&skill.description, MAX_DECLARED_BYTES)
            },
            skill.manifest.display(),
            if skill.compatibility.is_empty() {
                String::new()
            } else {
                format!(
                    "needs: {}\n",
                    clip(&skill.compatibility, MAX_DECLARED_BYTES)
                )
            },
            // The folder's own contents, so the instructions below can be followed. A body
            // that says "run scripts/extract.py" is useless if the model has to guess
            // whether `scripts` is there, and guessing wrong looks to the operator like the
            // skill being ignored.
            if skill.bundled.is_empty() {
                String::new()
            } else {
                format!(
                    "also in this folder ({}): {}\n",
                    skill
                        .manifest
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    truncate_list(&skill.bundled, MAX_BUNDLED_BYTES)
                )
            }
        );
        // Whatever is left of the budget, shared out between the matches still to come, so
        // a long first skill cannot spend everything and leave the rest as bare names.
        let remaining = MAX_REPLY_BYTES.saturating_sub(spent + header.len());
        let share = remaining / matches.len().min(MAX_MATCHES);
        let body = truncate(&skill.body, share);
        spent += header.len() + body.len();
        out.push_str(&header);
        out.push_str(&body);
        out.push_str("\n\n");
    }
    if matches.len() > MAX_MATCHES {
        out.push_str(&format!(
            "({} more skills matched -- narrow the task if none of these is right)\n",
            matches.len() - MAX_MATCHES
        ));
    }
    out
}

// ---------------------------------------------------------------- find_skill

pub struct FindSkill;

impl Tool for FindSkill {
    fn name(&self) -> &'static str {
        "find_skill"
    }

    fn description(&self) -> &'static str {
        "Look for an installed skill that says how to do a job -- a procedure the operator has taught AETHER1, in their own words. Call this before working out a multi-step job from first principles: if a skill covers it, its steps are the operator's own and are what they expect to happen. Returns the matching skills with their instructions, and the path to read in full. Nothing is listed anywhere else, so this is the only way to find out what is installed."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "task": {
                    "type": "string",
                    "description": "What you are trying to do, in a few words -- for example \"add a note to my Obsidian vault\" or \"cut a release\"."
                }
            },
            "required": ["task"]
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
        let task = args
            .get("task")
            .and_then(Value::as_str)
            .ok_or("missing required string argument \"task\"")?;

        let matches = search(task);
        if matches.is_empty() {
            // Two different nothings, kept apart: no skills installed is a fact about the
            // machine and the model should stop asking, while no match is a fact about the
            // query and a different wording might work.
            let installed = installed().len();
            return Ok(Outcome::text(if installed == 0 {
                "No skills are installed on this machine, so there is no procedure to follow -- work the job out as usual.".to_string()
            } else {
                format!(
                    "None of the {installed} installed skills match that. Work the job out as usual, or try different words."
                )
            }));
        }
        Ok(Outcome::text(describe(&matches)))
    }

    fn preview(&self, args: &Value) -> String {
        match args.get("task").and_then(Value::as_str) {
            Some(task) => format!("look for an installed skill about {task:?}"),
            None => "look for an installed skill".to_string(),
        }
    }
}

// Per-project skills, the ones that would let a repository carry its own procedures and so
// un-compile `code_setup::conventions`, belong beside the per-project policy file in
// `code_policy::DIR`. They are deliberately not here: the search and the format are the
// part worth landing first, and reading a second root is a change to what a *project* is
// trusted to tell the model, which is `code_policy`'s question rather than this module's.

// -------------------------------------------------------- the skill that ships with A1

/// Set once, on the first run, to record that the bundled skills have been offered.
const SEEDED_SETTING: &str = "bundled_skills_seeded";

/// The skills AETHER1 ships with, by folder name under `skills/` in the installation.
///
/// One, so far, and it earns its place for a reason worth stating: `compose_song` writes
/// in a language whose author says in his own documentation that its notation and function
/// names change between versions and that code written for any similar language does not
/// run. A model composing from memory writes something that looks right and fails on the
/// first method name. The skill is how it reads the language instead of remembering it,
/// and there is no point shipping the tool without it.
const BUNDLED: &[&str] = &["walzer-song"];

/// Copies the bundled skills into the operator's skills folder on a fresh install, once.
///
/// The flag is what makes "once" true, and it matters more here than for a settings
/// default: a skill is a folder of files the operator can open and edit. Re-copying on
/// every launch would quietly undo their changes, and deleting a skill they did not want
/// would achieve nothing. So this runs once, never overwrites a folder that is already
/// there, and after that the copy is theirs.
pub fn seed_bundled(db: &crate::llm::MemoryDb) {
    if db.get_setting_bool(SEEDED_SETTING, false) {
        return;
    }
    let Some(installed) = root() else { return };
    let from = crate::project_root().join(DIR_NAME);
    for name in BUNDLED {
        let source = from.join(name);
        let target = installed.join(name);
        if !source.is_dir() || target.exists() {
            continue;
        }
        if let Err(e) = copy_tree(&source, &target) {
            eprintln!("[AETHER1] the {name} skill could not be installed: {e}");
        }
    }
    let _ = db.set_setting(SEEDED_SETTING, &serde_json::json!(true));
}

/// A plain recursive copy of a folder of text files. Files only: a skill that shipped a
/// symlink would be a skill pointing somewhere off this folder, and `find_skill` reports
/// paths for the model to read.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, description: &str, body: &str) -> Skill {
        Skill {
            name: name.to_string(),
            description: description.to_string(),
            body: body.to_string(),
            manifest: PathBuf::from("/tmp").join(name).join(MANIFEST),
            compatibility: String::new(),
            bundled: Vec::new(),
        }
    }

    #[test]
    fn frontmatter_and_body_come_apart() {
        let (front, body) = split_frontmatter("---\nname: obsidian\n---\n# Vault\n\nDo the thing.");
        assert_eq!(front, "name: obsidian");
        assert_eq!(body, "# Vault\n\nDo the thing.");
    }

    /// Editors on Windows write both, and a skill that came from one must not read as a
    /// skill with no frontmatter at all.
    #[test]
    fn crlf_and_a_byte_order_mark_are_still_frontmatter() {
        let (front, body) =
            split_frontmatter("\u{feff}---\r\nname: cut-a-release\r\n---\r\nSteps.");
        assert_eq!(front, "name: cut-a-release");
        assert_eq!(body, "Steps.");
    }

    #[test]
    fn a_file_with_no_frontmatter_is_all_body() {
        let (front, body) = split_frontmatter("# Just prose\n");
        assert_eq!(front, "");
        assert_eq!(body, "# Just prose\n");
    }

    /// An opening delimiter with no closing one: the prose is the part worth keeping, so
    /// the whole file is body rather than the whole file being frontmatter.
    #[test]
    fn an_unterminated_header_does_not_swallow_the_skill() {
        let (front, body) = split_frontmatter("---\nname: broken\nstill going\n");
        assert_eq!(front, "");
        assert_eq!(body, "---\nname: broken\nstill going\n");
    }

    /// The format requires quoting a description that contains a colon. The quotes are
    /// punctuation of the format, not part of the sentence the operator reads.
    #[test]
    fn a_quoted_value_loses_its_quotes() {
        let front = "description: \"Search arXiv: by author or ID.\"";
        assert_eq!(
            frontmatter_value(front, "description").unwrap(),
            "Search arXiv: by author or ID."
        );
    }

    /// A `metadata:` block is in the published format, and its children are indented. A
    /// reader that took them for top-level keys would read another agent's tags as ours.
    /// The shape the published skills actually use for a long description, and the one
    /// that used to come back as a single `>`. Every byte of the frontmatter here is from
    /// `academy-guide` at github.com/anthropics/skills, cut to three lines.
    #[test]
    fn a_folded_description_is_read_and_not_its_indicator() {
        let text = "---\nname: academy-guide\ndescription: >\n  Stop and check this skill before finishing any reply to a question about how\n  to use Claude or a Claude product.\nlicense: Complete terms in LICENSE.txt\n---\n# Body\n";
        let (front, body) = split_frontmatter(text);
        assert_eq!(
            frontmatter_value(front, "description").as_deref(),
            Some(
                "Stop and check this skill before finishing any reply to a question about how to use Claude or a Claude product."
            )
        );
        // The block must end at the next top-level key rather than swallowing it.
        assert_eq!(
            frontmatter_value(front, "license").as_deref(),
            Some("Complete terms in LICENSE.txt")
        );
        assert_eq!(
            frontmatter_value(front, "name").as_deref(),
            Some("academy-guide")
        );
        assert_eq!(body.trim(), "# Body");
    }

    /// `|-` is the other spelling in use (`claude-api` writes its trigger rules this way),
    /// and a literal block keeps its line breaks.
    #[test]
    fn a_literal_description_keeps_its_lines() {
        let text = "---\nname: claude-api\ndescription: |-\n  Reference for the Claude API.\n  TRIGGER -- read this first.\n---\nbody\n";
        let (front, _) = split_frontmatter(text);
        assert_eq!(
            frontmatter_value(front, "description").as_deref(),
            Some("Reference for the Claude API.\nTRIGGER -- read this first.")
        );
    }

    /// A value that merely begins with one of the indicator characters is not a block.
    #[test]
    fn a_value_starting_with_a_pipe_is_still_a_value() {
        let text = "---\nname: x\ndescription: |use this for pipes| and such\n---\nbody\n";
        let (front, _) = split_frontmatter(text);
        assert_eq!(
            frontmatter_value(front, "description").as_deref(),
            Some("|use this for pipes| and such")
        );
    }

    /// One top-level line without a colon used to end the search for every key, because
    /// the `?` returned from the function rather than from the line.
    #[test]
    fn a_stray_line_does_not_hide_the_keys_under_it() {
        let text = "---\nname: x\nthis line is not a key\ndescription: what it is for\n---\nbody\n";
        let (front, _) = split_frontmatter(text);
        assert_eq!(
            frontmatter_value(front, "description").as_deref(),
            Some("what it is for")
        );
    }

    /// The published `docx`, `pptx` and `xlsx` skills quote their descriptions because the
    /// text contains quotation marks, and the operator should not read the escapes.
    #[test]
    fn escapes_inside_a_quoted_description_come_back_out() {
        let text = "---\nname: pptx\ndescription: \"Trigger whenever the user mentions \\\"deck,\\\" or \\\"slides.\\\"\"\n---\nbody\n";
        let (front, _) = split_frontmatter(text);
        assert_eq!(
            frontmatter_value(front, "description").as_deref(),
            Some("Trigger whenever the user mentions \"deck,\" or \"slides.\"")
        );
    }

    /// What `compatibility` is for: the skill states a requirement of the machine, and
    /// AETHER1 is the thing that is on the machine.
    #[test]
    fn a_skill_may_say_what_it_needs_of_the_machine() {
        let dir = std::env::temp_dir().join(format!("a1-skill-needs-{}", std::process::id()));
        let folder = dir.join("pdf-forms");
        std::fs::create_dir_all(folder.join("scripts")).unwrap();
        std::fs::write(
            folder.join(MANIFEST),
            "---\nname: pdf-forms\ndescription: Fill in a PDF form.\ncompatibility: Requires Python 3.14+ and uv\n---\nRun scripts/fill.py\n",
        )
        .unwrap();
        std::fs::write(folder.join("scripts").join("fill.py"), "print('x')\n").unwrap();
        std::fs::write(folder.join("REFERENCE.md"), "details\n").unwrap();

        let skills = installed_in(&dir);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].compatibility, "Requires Python 3.14+ and uv");
        // Top level only, the SKILL.md itself left out, a directory marked.
        assert_eq!(skills[0].bundled, vec!["REFERENCE.md", "scripts/"]);

        // And all of it reaches the model, so a body that says "run scripts/fill.py" can
        // be acted on rather than guessed at.
        let reply = describe(&skills);
        assert!(
            reply.contains("needs: Requires Python 3.14+ and uv"),
            "{reply}"
        );
        assert!(reply.contains("REFERENCE.md, scripts/"), "{reply}");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// A skill's own declared text cannot spend the whole reply. The header used to be the
    /// one part of a reply that could not be cut, and reading block scalars is what made
    /// that worth closing: before it an over-long description was one byte.
    #[test]
    fn a_huge_declared_field_cannot_blow_the_reply_budget() {
        let long = "x".repeat(40 * 1024);
        let mut s = skill("greedy", &long, "body");
        s.compatibility = long.clone();
        let reply = describe(&[s]);
        assert!(
            reply.len() < MAX_REPLY_BYTES + 512,
            "reply was {} bytes",
            reply.len()
        );
        assert!(reply.contains("xxx..."), "the cut is marked");
    }

    /// A skill with a great many files must not spend the reply on a file listing.
    #[test]
    fn a_long_file_list_is_cut_and_counted() {
        let names: Vec<String> = (0..60).map(|i| format!("file-{i:02}.md")).collect();
        let listed = truncate_list(&names, MAX_BUNDLED_BYTES);
        assert!(listed.len() <= MAX_BUNDLED_BYTES + 20, "{listed}");
        assert!(listed.ends_with("more"), "{listed}");
        assert!(listed.starts_with("file-00.md, file-01.md"), "{listed}");
    }

    #[test]
    fn nested_keys_are_not_read_as_top_level_ones() {
        let front = "name: real\nmetadata:\n  name: nested\n  description: nested\n";
        assert_eq!(frontmatter_value(front, "name").unwrap(), "real");
        assert_eq!(frontmatter_value(front, "description"), None);
    }

    #[test]
    fn short_words_are_not_search_terms() {
        assert_eq!(terms("add a note to my vault"), ["add", "note", "vault"]);
    }

    /// Otherwise every skill matches every query and the ranking is by length.
    #[test]
    fn a_query_of_only_short_words_matches_nothing() {
        let skills = vec![skill("obsidian", "Notes.", "Vault.")];
        assert!(rank(skills, "a to my").is_empty());
    }

    #[test]
    fn the_name_outranks_the_description_and_the_body() {
        let query = terms("release");
        let named = skill("cut-a-release", "Unrelated.", "Unrelated.");
        let described = skill("unrelated", "Cut a release.", "Unrelated.");
        let mentioned = skill("unrelated", "Unrelated.", "Mentions a release in passing.");
        assert!(score(&named, &query) > score(&described, &query));
        assert!(score(&described, &query) > score(&mentioned, &query));
    }

    /// Why `STOPWORDS` exists, with the query that found it.
    ///
    /// "the" clears the three-character cut, and the old scorer compared by substring, so
    /// it matched `theme-factory` by name for eight points. Driven against the nineteen
    /// published `anthropics/skills`, "What is the capital of France?" came back with
    /// eighteen of the nineteen, `theme-factory` first.
    #[test]
    fn a_stopword_inside_a_name_is_not_a_match() {
        let skills = vec![
            skill("theme-factory", "Build a visual theme.", "Themes."),
            skill("pdf", "Work with PDF files.", "PDFs."),
        ];
        assert!(rank(skills, "What is the capital of France?").is_empty());
    }

    /// A word that only appears inside a longer word is not that word.
    #[test]
    fn a_term_matches_a_whole_word_and_not_a_fragment() {
        let car = skill("garage", "Where the car is kept.", "Nothing.");
        assert_eq!(score(&car, &terms("car")), 4);
        let carries = skill("courier", "Carries parcels.", "Nothing.");
        assert_eq!(score(&carries, &terms("car")), 0);
    }

    /// Whole-word matching with no plural rule loses "Merge these two PDFs" against a skill
    /// called `pdf`, which is why `normalise` exists. Both sides are reduced the same way.
    #[test]
    fn a_plural_in_the_query_finds_the_singular_skill() {
        let hits = rank(
            vec![skill("pdf", "Work with PDF files.", "Nothing.")],
            "Merge these two PDFs into one file",
        );
        assert_eq!(hits.len(), 1);
    }

    /// The body ranks a match. It cannot create one.
    ///
    /// Measured on the nineteen published skills: bodies average 15,734 bytes, "this"
    /// appears in eighteen of the nineteen and "file" in sixteen, so a body that can create
    /// a match returns most of the catalogue for any English sentence -- thirteen of
    /// nineteen for "Tell me a joke about cats", eleven of those on a body word alone.
    #[test]
    fn the_body_ranks_a_match_but_cannot_create_one() {
        let mentions = skill(
            "unrelated",
            "Nothing to do with it.",
            "Along the way this mentions docker once.",
        );
        assert!(score(&mentions, &terms("docker")) > 0);
        assert!(rank(vec![mentions], "docker").is_empty());

        // And it still breaks a tie between two skills that both claim the query.
        let claims_only = skill("docker-build", "Build an image.", "Nothing.");
        let claims_and_says = skill("docker-build", "Build an image.", "Uses docker.");
        let query = terms("docker");
        assert!(score(&claims_and_says, &query) > score(&claims_only, &query));
    }

    /// A frozen trigger set, positives and negative near-misses together, in the shape
    /// pascalorg/editor ships beside each of its skills.
    ///
    /// The descriptions are the real frontmatter of the published skills, shortened. Driven
    /// against all nineteen of them this scored 3/12 before the three fixes above and 10/12
    /// after; the two it still fails are the negation case pinned in the test below, which
    /// wants a mechanism this scorer does not have.
    #[test]
    fn a_frozen_trigger_set_of_positives_and_near_misses() {
        let installed = || {
            vec![
                skill(
                    "xlsx",
                    "Use this skill any time a spreadsheet file is the primary input or output.",
                    "Excel workbooks, formulas, charts and cell formatting.",
                ),
                skill(
                    "pptx",
                    "Creating slide decks, pitch decks, or presentations as PowerPoint files.",
                    "Slides, layouts, speaker notes and templates.",
                ),
                skill(
                    "pdf",
                    "Reading, combining, splitting and filling PDF files and forms.",
                    "Pages, rotation, watermarks and OCR over scanned documents.",
                ),
                skill(
                    "skill-creator",
                    "Create new skills, modify existing skills, and measure skill performance.",
                    "Evals, descriptions and packaging.",
                ),
                skill(
                    "academy-guide",
                    "Recommends matching courses and tutorials from Claude Academy.",
                    "Learning paths for people getting started with a Claude product.",
                ),
            ]
        };
        let cases: &[(&str, Option<&str>)] = &[
            (
                "Make me a spreadsheet of the quarterly numbers",
                Some("xlsx"),
            ),
            ("Build me a slide deck for Monday", Some("pptx")),
            ("Merge these two PDFs into one file", Some("pdf")),
            (
                "Write a skill that checks our deploy steps",
                Some("skill-creator"),
            ),
            // Near-misses. Nothing installed answers any of these, and a scorer that
            // returns something anyway is worse than one that returns nothing: it spends
            // the operator's turn and teaches the model that looking always finds.
            ("What is the capital of France?", None),
            ("How much RAM does this machine have?", None),
            ("Tell me a joke about cats", None),
            ("Restart the Ollama service", None),
        ];
        for (prompt, expected) in cases {
            let hits = rank(installed(), prompt);
            match expected {
                Some(name) => assert_eq!(
                    hits.first().map(|s| s.name.as_str()),
                    Some(*name),
                    "{prompt:?} should reach {name}, got {:?}",
                    hits.iter().map(|s| s.name.as_str()).collect::<Vec<_>>()
                ),
                None => assert!(
                    hits.is_empty(),
                    "{prompt:?} should reach nothing, got {:?}",
                    hits.iter().map(|s| s.name.as_str()).collect::<Vec<_>>()
                ),
            }
        }
    }

    /// A word a description names only to *exclude* itself used to score as if it had been
    /// claimed, and it decided two queries outright: `docx` won "make me a spreadsheet"
    /// because it ends "Do NOT use for PDFs, spreadsheets, Google Docs...", and `claude-api`
    /// won "restart the Ollama service" because its own SKIP clause names Ollama. Driven
    /// against the nineteen published skills, both are now out of their query's results
    /// entirely rather than first.
    #[test]
    fn a_word_a_description_excludes_counts_against_it() {
        let docx = skill(
            "docx",
            "Create and edit Word documents. Do NOT use for PDFs, spreadsheets, or Google Docs.",
            "Nothing.",
        );
        let xlsx = skill(
            "xlsx",
            "Use this skill any time a spreadsheet file is the primary input or output.",
            "Nothing.",
        );
        assert!(score(&docx, &terms("spreadsheet")) < 0);
        let hits = rank(vec![docx, xlsx], "Make me a spreadsheet");
        assert_eq!(
            hits.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["xlsx"],
            "the disclaimer should take docx out, not merely demote it"
        );
    }

    /// And a word in *both* halves is claimed, not disclaimed.
    ///
    /// This is the ordinary way one of these is written -- `docx` says it is for "document
    /// generation" and then that it is not for "coding tasks unrelated to document
    /// generation" -- and penalising it cost `docx` its own "Turn these notes into a Word
    /// document". Measured: that was the first cut of this and it scored 9/12 where the
    /// version without any negation handling scored 10.
    #[test]
    fn a_word_used_on_both_sides_is_still_a_claim() {
        let both = skill(
            "docx",
            "Turn content into a polished Word document. \
             Do NOT use for coding tasks unrelated to document generation.",
            "Nothing.",
        );
        assert!(score(&both, &terms("document")) > 0);
        assert!(!rank(vec![both], "Turn these notes into a Word document").is_empty());
    }

    /// Where word overlap runs out, pinned so that the floor is a known one.
    ///
    /// "Make me a spreadsheet of the quarterly numbers" reaches `xlsx` through one claim
    /// word, "spreadsheet", and any skill whose description happens to say "make" reaches it
    /// through one claim word too -- and a tie is broken by name. Measured across the
    /// nineteen, "make" is in 2 descriptions and "spreadsheet" in 1, so weighting by how
    /// rare a term is would not separate them either; telling the subject from the verb needs
    /// something this scorer does not have. Left as it is rather than tuned until this one
    /// query passes, which would be fitting the weights to the test set.
    #[test]
    fn two_skills_matching_one_word_each_are_a_tie_the_name_breaks() {
        let xlsx = skill(
            "xlsx",
            "Use this skill any time a spreadsheet file is the primary input or output.",
            "Nothing.",
        );
        let maker = skill("gif-maker", "Make an animated GIF.", "Nothing.");
        let query = terms("Make me a spreadsheet of the quarterly numbers");
        assert_eq!(score(&xlsx, &query), score(&maker, &query));
    }

    #[test]
    fn a_skill_that_does_not_match_scores_zero() {
        assert_eq!(
            score(&skill("obsidian", "Notes.", "Vault."), &terms("docker")),
            0
        );
    }

    /// The whole reason discovery is a tool call: what comes back is bounded, so the number
    /// of installed skills cannot grow what a turn costs.
    #[test]
    fn a_reply_stays_inside_its_budget() {
        let long = "x".repeat(40 * 1024);
        let matches: Vec<Skill> = (0..6)
            .map(|i| skill(&format!("skill-{i}"), "A description.", &long))
            .collect();
        let rendered = describe(&matches);
        assert!(
            rendered.len() <= MAX_REPLY_BYTES + 512,
            "rendered {} bytes",
            rendered.len()
        );
    }

    /// A long first skill must not spend the whole budget and leave the rest as names.
    #[test]
    fn every_match_gets_some_of_the_budget() {
        let matches = vec![
            skill("first", "A description.", &"x".repeat(40 * 1024)),
            skill("second", "A description.", "The second skill's own steps."),
        ];
        let rendered = describe(&matches);
        assert!(rendered.contains("The second skill's own steps."));
    }

    #[test]
    fn more_matches_than_fit_are_counted_rather_than_dropped_silently() {
        let matches: Vec<Skill> = (0..MAX_MATCHES + 2)
            .map(|i| skill(&format!("skill-{i}"), "A description.", "Steps."))
            .collect();
        assert!(describe(&matches).contains("2 more skills matched"));
    }

    /// A directory to install skills into, named after the test using it so that tests
    /// running in parallel cannot see each other's.
    struct Library(PathBuf);

    impl Library {
        fn new(test: &str) -> Library {
            let dir =
                std::env::temp_dir().join(format!("aether1-skills-{}-{test}", std::process::id()));
            std::fs::remove_dir_all(&dir).ok();
            std::fs::create_dir_all(&dir).unwrap();
            Library(dir)
        }

        fn install(&self, folder: &str, manifest: &str) -> &Library {
            let path = self.0.join(folder);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join(MANIFEST), manifest).unwrap();
            self
        }

        fn mkdir(&self, folder: &str) -> &Library {
            std::fs::create_dir_all(self.0.join(folder)).unwrap();
            self
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    /// The directory walk itself, which is the part no amount of parsing tests covers: a
    /// real folder on a real disk, read the way the running app reads it.
    #[test]
    fn a_skill_on_disk_is_found_by_what_it_is_for() {
        let library = Library::new("found");
        library.install(
            "cut-a-release",
            "---\nname: cut-a-release\ndescription: Tag a release and check the assets.\n---\nTag as v0-yymmdd-PR.\n",
        );
        let found = rank(installed_in(&library.0), "cut a release");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "cut-a-release");
        assert_eq!(found[0].description, "Tag a release and check the assets.");
        assert_eq!(found[0].body, "Tag as v0-yymmdd-PR.");
        assert!(found[0].manifest.ends_with("cut-a-release/SKILL.md"));
    }

    /// A skill whose frontmatter is malformed is still prose about doing a job, so it keeps
    /// its folder's name rather than disappearing from the library.
    #[test]
    fn a_skill_with_no_declared_name_falls_back_to_its_folder() {
        let library = Library::new("nameless");
        library.install("nameless", "# No header here\n");
        let installed = installed_in(&library.0);
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].name, "nameless");
        assert_eq!(installed[0].body, "# No header here");
    }

    /// The skills directory is somewhere the operator puts things, so a stray folder is
    /// skipped rather than reported as a broken skill.
    #[test]
    fn a_folder_without_a_manifest_is_not_a_skill() {
        let library = Library::new("stray");
        library
            .install("real", "---\nname: real\n---\nSteps.\n")
            .mkdir("notes");
        let installed = installed_in(&library.0);
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].name, "real");
    }

    #[test]
    fn a_directory_that_does_not_exist_has_no_skills() {
        assert!(installed_in(Path::new("/definitely/not/here")).is_empty());
    }

    /// Same query twice, same order: a model given a different ranking for an unchanged
    /// question has no way to tell what changed.
    #[test]
    fn skills_come_back_in_a_stable_order() {
        let library = Library::new("order");
        for name in ["zebra", "alpha", "middle"] {
            library.install(
                name,
                &format!("---\nname: {name}\ndescription: A release task.\n---\nSteps.\n"),
            );
        }
        let names: Vec<String> = installed_in(&library.0)
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["alpha", "middle", "zebra"]);
        let ranked: Vec<String> = rank(installed_in(&library.0), "release")
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(ranked, ["alpha", "middle", "zebra"]);
    }

    /// Nothing about finding a skill changes the machine, and the operator agreeing to
    /// "stop asking about this" is coherent for a read of a folder they filled themselves.
    #[test]
    fn finding_a_skill_is_read_only_and_pre_approvable() {
        assert!(!FindSkill.mutating());
        assert!(FindSkill.always_allowable());
    }

    #[test]
    fn the_preview_names_the_task() {
        assert_eq!(
            FindSkill.preview(&json!({"task": "cut a release"})),
            "look for an installed skill about \"cut a release\""
        );
    }
}

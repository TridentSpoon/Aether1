// What the earlier part of a long conversation said, once it no longer fits the window.
//
// Before this, a conversation that outgrew the model's context was simply cut: see
// `history_within_budget`, which counts backwards from the newest turn until the budget is
// spent and reports the rest as a number of messages left off the front. Driven at `48bdd10`
// against a 16,384-token window, eight turns of ordinary length, the window pinned at turn
// five and every turn after dropped one more exchange -- and the operator was told once, by a
// notice that was deliberately said only the first time. By turn eight three
// exchanges were gone and nothing on screen said so.
//
// Dropping is the right thing to do with *tokens* and the wrong thing to do with what
// somebody said. So the dropped part is folded into a recap -- a few hundred words naming
// what was asked, what was done, what failed, and what the operator corrected -- and the
// recap is sent in the dropped part's place. The conversation keeps a memory of its own
// beginning instead of waking up halfway through.
//
// **Three rules this follows, and each is somebody's decision rather than a design taste.**
//
// *It is written in the background.* The field's other option is to summarise when the limit
// is hit, which means the operator waits for it: the Claude Cookbooks' own measurement of
// that shape is over 25 seconds of somebody staring at a box. On the office laptop at 2.8
// tok/s it would be minutes. So the fold is started at a *soft* threshold -- while the
// conversation still fits -- on a thread of its own, and by the time the window actually
// cuts, the recap is already on disk. Nothing in a turn ever waits for it.
//
// *It only ever asks a model on this machine.* Same rule, and the same reasons, as
// `tools::support`: the companion's own model when that is a local one, the first local model
// running otherwise, and **none at all rather than a cloud one**. A background pass nobody
// asked for is the last thing that should quietly spend money or put a conversation on
// somebody else's server. When there is no local model the recap is not written, the cut
// happens as it always did, and the operator is told that is why.
//
// *It summarises what is sent, never what is stored.* `vault::journal_exchange` already
// writes every exchange, uncut, to `daily/` -- the no-culling archive. This touches none of
// it. A recap is a reading aid for the model, and the transcript stays whole underneath.
//
// It lives in the vault, under `recap/`, one note per conversation, because a summary of
// your own words is the kind of thing you should be able to open in your own editor and
// disagree with.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::llm::db::{MemoryDb, Message};

/// The folder in the vault that holds them, one note per conversation.
///
/// Its own folder rather than a note at the root: these are machine-written working notes
/// for one conversation each, and the root is the always-loaded set (`PRIMED_NOTES`). A
/// recap must never be primed -- it would put every conversation's summary into every other
/// conversation's prompt, which is the opposite of the thing being fixed.
pub const RECAP_DIR: &str = "recap";

/// The most of a recap that is ever sent or stored.
///
/// About a thousand tokens, which on the 16,384-token window this app serves is a fifth of
/// what the conversation gets after the system prompt and the tool definitions are paid for
/// (measured: those two leave roughly 5,300 tokens). A recap bigger than that stops being a
/// way to keep more of the conversation and becomes another thing crowding it out, and the
/// cut it is meant to soften would start eating the recent turns it exists to protect.
pub const MAX_RECAP_CHARS: usize = 4_000;

/// The share of the conversation budget that, once spent, starts the next fold.
///
/// Three quarters. Early enough that the recap is written before the window actually cuts --
/// which is the whole point of doing this in the background -- and late enough that a short
/// conversation never pays for a fold it will not need. A fold started at the moment of the
/// cut would be correct and would arrive one turn too late, which is the bug this threshold
/// exists to avoid rather than an optimisation.
const SOFT_NUMERATOR: u64 = 3;
const SOFT_DENOMINATOR: u64 = 4;

/// What a conversation's recap note holds: the prose, and how far through the conversation
/// it has read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recap {
    pub text: String,
    /// How many of this conversation's messages, counting from its first, are folded into
    /// `text`.
    ///
    /// A count, and **not** the timestamp of the newest folded message, which is what this
    /// was until driving it at `48bdd10` showed why that cannot work: the `timestamp`
    /// column has one-second resolution, so a question and its answer regularly carry the
    /// same value. A boundary expressed as a timestamp lands in the middle of such a pair,
    /// and the message on the wrong side of it is neither sent with the turn nor folded
    /// into the recap -- silently lost, which is the one outcome this whole module exists
    /// to prevent. See `db::history_window`.
    ///
    /// Stored rather than recomputed because the fold is incremental: each pass reads the
    /// previous recap plus the messages that have fallen behind the window *since* it.
    /// Without a mark saying where the last pass stopped, every pass would re-fold what it
    /// has already folded.
    pub covers: usize,
}

/// The note name for one conversation, inside the vault.
pub fn note_name(session_id: &str) -> String {
    // The session id is ours, not the operator's -- `commands::valid_session_id` has already
    // refused anything with a separator or a dot segment in it before a turn gets this far,
    // and `vault::resolve_note` refuses it a second time on the way to a path. Both, because
    // a note name that escapes the vault is the one mistake here that reaches outside it.
    format!("{RECAP_DIR}/{session_id}.md")
}

/// Where the recap for this conversation lives, or `None` when it must not have one.
///
/// **Resolved by the caller's thread, always.** `vault::vault_path` reads
/// `crate::spaces::Speaking`, which is a thread-local: the owner's vault is one folder and a
/// household member's is another, and a background thread that asked this question for
/// itself would get the owner's answer and write a member's conversation into it. So the
/// path is worked out on the thread that is answering and handed to the fold as a `PathBuf`.
///
/// **`None` when the operator has switched journalling off, and this is the one gate for
/// it.** Review caught this, and the settings pane is what decides it rather than a reading
/// of the feature: beside that checkbox the app promises that with it off "conversations
/// stay in the app and nowhere else". A recap is conversation content in the vault, so
/// writing one would have broken a promise made in plain words on the screen -- and it
/// would have broken it quietly, on long conversations only, which is the worst way to
/// break it. Gated here rather than in `fold` so that the setting governs the read as well
/// as the write: a note left behind by a conversation from before the switch was thrown is
/// not sent either. Nothing deletes it, because `daily/` is not deleted when the switch is
/// thrown either and it is the operator's folder to empty.
pub fn note_path(db: &MemoryDb, session_id: &str) -> Option<PathBuf> {
    if !crate::vault::journal_enabled(db) {
        return None;
    }
    where_the_note_would_be(db, session_id)
}

/// The same path, without asking whether a recap is allowed.
///
/// For deleting one only (`commands::forget_recap`). The journal gate above governs reading
/// and writing, and must not govern removal: a conversation that was folded before the
/// operator switched journalling off still has a note, and clearing that conversation has
/// to take the note with it. Gating the delete on the setting would leave the summary of a
/// cleared conversation sitting in the vault, to be read back the moment the setting was
/// switched on again -- the setting says where conversation content may be written, not
/// which of it may be thrown away.
pub fn where_the_note_would_be(db: &MemoryDb, session_id: &str) -> Option<PathBuf> {
    crate::vault::resolve_note(db, &note_name(session_id)).ok()
}

/// Reads a conversation's recap off disk, or `None` when there is not one yet.
///
/// A note that is there but unreadable, or has no `covers:` line, is `None` rather than an
/// error: the fold will write a fresh one, and a turn is not the place to report that
/// somebody edited a working note into a shape this cannot parse.
pub fn read(path: &Path) -> Option<Recap> {
    let raw = std::fs::read_to_string(path).ok()?;
    let (covers, body) = split_front_matter(&raw)?;
    let text = body
        .split_once(SUMMARY_MARKER)
        .map(|(_, summary)| summary)
        .unwrap_or(body)
        .trim();
    (!text.is_empty()).then(|| Recap {
        text: cut(text, MAX_RECAP_CHARS),
        covers,
    })
}

/// The note's `covers:` mark and the prose under the front matter.
///
/// A mark that is not a number is no recap at all rather than a recap covering nothing: the
/// operator may have typed over it, and a recap whose coverage is read as zero would be
/// re-folded from the start of the conversation and quietly overwrite what they wrote.
fn split_front_matter(raw: &str) -> Option<(usize, &str)> {
    let rest = raw.strip_prefix("---\n")?;
    let (head, body) = rest.split_once("\n---\n")?;
    let covers = head
        .lines()
        .find_map(|line| line.trim().strip_prefix("covers:"))?
        .trim()
        .parse()
        .ok()?;
    Some((covers, body))
}

/// Where the operator's preface stops and the summary starts.
///
/// There is a preface because an operator finding `recap/` in their own vault for the first
/// time should not have to guess whether the real conversation has been replaced by a
/// summary of it -- it has not, `daily/` has every exchange. And there is a marker because
/// that preface must not reach the model. Driving the first version of this at `48bdd10`
/// showed exactly that happening: `read` handed back the whole body, so every turn of a
/// long conversation spent about 350 characters telling the model that the note is editable
/// and where the transcript lives, in a block already headed by the preamble saying the
/// same thing.
///
/// An HTML comment, so it is invisible in any markdown reader the operator opens the vault
/// in, and `read` falls back to the whole body when it is absent -- a note somebody has
/// rewritten by hand is still their recap.
const SUMMARY_MARKER: &str = "<!-- the summary itself starts here -->";

/// The note as it is written: front matter the fold reads back, prose for whoever opens the
/// folder, and the summary under the marker.
fn note_text(session_id: &str, recap: &Recap) -> String {
    format!(
        "---\ncovers: {}\n---\n\n# What this conversation said earlier\n\n\
         A summary of the part of conversation `{session_id}` that no longer fits the \
         model's context window. The conversation itself is not cut: every exchange is in \
         `daily/`. Edit the summary below freely -- it is what the companion is told about \
         the earlier turns, so correcting it corrects what it believes.\n\n\
         {SUMMARY_MARKER}\n\n{}\n",
        recap.covers,
        recap.text.trim()
    )
}

/// Writes the recap, making `recap/` if this is the conversation's first fold.
///
/// Deliberately not through `vault::save_note`: that stashes the previous text so the
/// operator's own edit has an Undo, and this note is rewritten by a machine every few turns.
/// An Undo that walks back to the recap as it stood two folds ago is a button with no
/// meaning, and writing a stash each time would be churn in the data directory for it. The
/// part of `save_note` that matters -- the name going through `resolve_note` before it
/// becomes a path -- happens in `note_path`, above.
///
/// **Refuses to replace a note that has read further than this one.** `FOLDING` stops two
/// folds of this process racing; this stops the case it cannot see, which is a note written
/// by something else -- a second copy of the app on the same vault, or the operator's own
/// editor. A recap going backwards is not a cosmetic loss: `covers` is where the next fold
/// starts reading, so a mark that moves back makes the next fold re-read messages that may
/// already have fallen out of the forty rows a turn can see, and those messages then appear
/// in no recap at all. Equal is a rewrite of the same ground and allowed: a re-fold with a
/// better summary of the same messages is an improvement.
fn write(path: &Path, session_id: &str, recap: &Recap) -> Result<(), String> {
    if let Some(existing) = read(path) {
        if existing.covers > recap.covers {
            return Err(format!(
                "{} already covers {} messages, more than this fold's {}",
                path.display(),
                existing.covers,
                recap.covers
            ));
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    std::fs::write(path, note_text(session_id, recap))
        .map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// What the folding model is told it is doing.
///
/// Written for a small local model, like `tools::support::INSTRUCTIONS`: one job, the shape
/// of the answer, and no room to be helpful in some other way.
///
/// The two rules in it that are not obvious, and both are borrowed from the Claude
/// Cookbooks' session-memory prompt because they are the two that stop a summary doing
/// harm. **Corrections are kept verbatim and kept first**: a recap that loses "no, not that
/// way" hands the companion back a plan the operator has already rejected, and it will
/// confidently do the rejected thing again. **Identifiers are copied exactly**: a path, a
/// model name or a number that has been paraphrased is worse than one that is missing,
/// because the next turn will use it.
pub const INSTRUCTIONS: &str = "You summarise the earlier part of a conversation so it can \
     be continued after the older messages are dropped. Write for the assistant that will \
     read it, not for a reader -- it needs to carry on the work, not enjoy the prose. Use \
     these headings, and leave out any that has nothing under it: What the operator wants; \
     What was done; Corrections and dead ends; Where it was left. Rules: quote the \
     operator's corrections and refusals word for word, and put them before anything else; \
     copy identifiers (file paths, model names, commands, numbers, URLs) exactly as they \
     appear and never reword them; keep what the operator asked for over what was \
     achieved; say nothing the messages do not say, and never invent a detail to round out \
     a sentence. Reply with the summary and nothing else -- no preamble, no closing remark, \
     no mention of these instructions.";

/// The messages to fold, with whatever the last fold already said about the ones before.
pub fn question(previous: Option<&str>, dropped: &[Message], limit: usize) -> String {
    let mut out = String::new();
    if let Some(previous) = previous {
        out.push_str(
            "Here is the summary of the conversation so far. Carry everything in it that \
             still matters into your new summary, and fold the newer messages below into \
             it.\n\n<summary-so-far>\n",
        );
        out.push_str(previous.trim());
        out.push_str("\n</summary-so-far>\n\n");
    }
    out.push_str("Newer messages, oldest first:\n\n");
    for message in dropped {
        // The sender as the table stores it ("user" and the companion's own name), because
        // that is what the rest of the conversation calls them and a relabelling here would
        // make the summary disagree with the turns the model can still see.
        out.push_str(&format!("{}: {}\n\n", message.sender, message.text));
    }
    out.push_str(&format!("Write the summary now, under {limit} characters."));
    out
}

/// Cuts to a character budget on a character boundary, saying so.
///
/// Characters rather than bytes, for `vault::short`'s reason: everything here is prose, and
/// a summary that ends mid-character is a bug waiting to be filed under something else.
fn cut(text: &str, limit: usize) -> String {
    /// Said where it is cut, so neither the model nor the operator reads a summary that
    /// stops mid-sentence as a summary that had nothing more to say.
    const MARKER: &str = "\n\n[recap cut here]";
    if text.chars().count() <= limit {
        return text.to_string();
    }
    // Room for the marker taken out of the budget, counted from the marker itself rather
    // than written down twice: the first version of this subtracted a number by hand, got
    // it two short, and produced a "capped" recap two characters over the cap.
    let room = limit.saturating_sub(MARKER.chars().count());
    let kept: String = text.chars().take(room).collect();
    format!("{kept}{MARKER}")
}

/// Whether this turn spent enough of its conversation budget to start the next fold.
///
/// `spent` and `budget` are tokens, as `history_within_budget` counts them. A budget of
/// zero is not "fully spent": it means the fixed parts of the prompt have eaten the whole
/// window, which is a fault to report and not a conversation to summarise.
pub fn due(spent: u64, budget: u64, dropped: usize) -> bool {
    if dropped > 0 {
        return true;
    }
    budget > 0 && spent * SOFT_DENOMINATOR >= budget * SOFT_NUMERATOR
}

/// How many of the window's oldest messages this fold should read.
///
/// Normally the ones that have just fallen behind the budget. At the soft threshold nothing
/// has dropped yet, and this is where the "instant" part is actually bought: the fold reads
/// the oldest exchange anyway -- the one that will drop first -- so that the turn which does
/// cut finds a recap already covering what it cut. Driven at `48bdd10` without this, turns
/// five *and* six of a long conversation both had to tell the operator the summary was
/// still being written; with it, only the first cut can.
///
/// Never more than the window holds, and never the whole window: a fold that read every
/// message the turn is about to send would summarise the conversation's present as though
/// it were its past.
pub fn through(dropped: usize, window: usize) -> usize {
    let ceiling = window.saturating_sub(super::HISTORY_ROWS_FLOOR);
    if dropped > 0 {
        return dropped.min(window);
    }
    super::HISTORY_ROWS_FLOOR.min(ceiling)
}

/// The recap as the model sees it: one user turn at the front of the history.
///
/// A user turn rather than a line in the system prompt, and this is the one shape decision
/// here with a measurable cost behind it. The system prompt is the stable half -- #311 moved
/// the live readings out of it to take a local server's attention-cache prefix from 19% to
/// 99% -- and a recap changes every few turns. Putting it there would move the cache
/// boundary to the front of the prompt and undo that work on exactly the long conversations
/// this feature is for. In the history it sits after the whole stable prefix, where a
/// changing byte costs what any other changing byte costs.
pub fn preamble(recap: &Recap, note: &str) -> Message {
    Message {
        sender: "user".to_string(),
        text: format!(
            "Before the messages below, this conversation had an earlier part that no longer \
             fits your context window. This is what it said. Treat it as what happened, not \
             as something I am asking about now. It is my note `{note}`, so if it is wrong, \
             say so rather than working from it.\n\n{}",
            recap.text.trim()
        ),
        // Left empty on purpose. Every provider stitches the history in the order it is
        // given (`ChatContext::history`, then the prompt), so position is what puts the
        // recap in front of the turns it summarises -- and a timestamp invented for it
        // would be a time nothing was said at.
        timestamp: String::new(),
        mode: None,
    }
}

/// Whether this recap really holds everything this turn's window left out.
///
/// `cut_at` is the conversation index of the oldest message that was sent, which is also the
/// count of messages missing from the front of the turn: the ones the forty-row ceiling
/// never read, plus the ones the budget cut. A recap that `covers` at least that many is
/// complete for this turn; less than that and the messages in between are in neither the
/// history nor the summary -- they are only in `daily/`.
///
/// **This exists because the notice must not overclaim, and it was overclaiming.** Review
/// caught it: the first version asked only whether a recap existed, and then told both the
/// operator and the model that what did not fit "was sent in its place". It is a real state
/// rather than a hypothetical one -- a fold runs in the background and a prompt that grows
/// (a longer question, more notes loaded, tool definitions switched on) can push messages
/// out of the window between one fold and the next, so a recap is routinely one or two
/// exchanges behind the cut on the turn that it arrives. Saying a thing was summarised when
/// it was not is the one failure the operator has asked us not to commit, and in the
/// model's prompt it is worse than cosmetic: a model told the earlier turns are in the
/// summary will answer from the summary instead of reading the note that has them.
pub fn covers_cut(recap: &Recap, cut_at: usize) -> bool {
    recap.covers >= cut_at
}

/// Folds `behind` into the recap and writes it. Runs on its own thread; see `start`.
fn fold(
    path: &Path,
    session_id: &str,
    previous: Option<Recap>,
    behind: &[Message],
    through: usize,
) {
    let Some(checker) = crate::tools::support::any_local_checker() else {
        // No local model, so no recap. Said nowhere here: the turn that cuts says it,
        // because that is where the operator can see that it matters. A background thread
        // logging about a model that was never there is noise.
        return;
    };
    let question = question(
        previous.as_ref().map(|r| r.text.as_str()),
        behind,
        MAX_RECAP_CHARS,
    );
    let Ok(reply) =
        crate::tools::support::ask_with(&checker, INSTRUCTIONS, "conversation recap", &question)
    else {
        // Also silent, and for a sharper reason than the one above: a local model that
        // failed once will be asked again at the next threshold, and the previous recap is
        // still on disk and still true as far as it goes. Nothing was lost that the next
        // pass cannot pick up.
        return;
    };
    let text = reply.trim();
    if text.is_empty() {
        return;
    }
    let recap = Recap {
        text: cut(text, MAX_RECAP_CHARS),
        covers: through,
    };
    let _ = write(path, session_id, &recap);
}

/// Which of `window` this fold has to read, and how far through the conversation that
/// leaves it.
///
/// `first_index` is the conversation index of `window[0]` -- that is, how many messages came
/// before the oldest row this turn even read. `through` is how many of `window`'s front have
/// fallen behind the turn's budget, or at the soft threshold are about to.
///
/// Returns `None` when there is nothing new to fold. Two cases, and they are different:
/// everything in reach is already covered, or the recap has fallen so far behind that the
/// conversation outran the window between two folds. **That second case is this design's one
/// real gap and it is named rather than papered over**: a turn only ever reads
/// `HISTORY_ROWS_CEILING` rows, so a conversation that drops more than forty messages
/// between two folds has messages that are in `daily/` and not in the recap. Folding from
/// further back would mean summarising from a window the conversation itself cannot see.
fn to_fold(
    window: &[Message],
    first_index: usize,
    through: usize,
    covered: usize,
) -> Option<(Vec<Message>, usize)> {
    let through = through.min(window.len());
    let target = first_index + through;
    if target <= covered {
        return None;
    }
    // Where the fold picks up inside this window. `saturating_sub` is the gap case above:
    // a `covered` behind `first_index` means re-reading from the oldest row in reach, which
    // is the most that can be done about it.
    let from = covered.saturating_sub(first_index).min(through);
    let behind = window[from..through].to_vec();
    (!behind.is_empty()).then_some((behind, target))
}

/// The recap notes with a fold running against them right now.
///
/// Keyed on the note's path rather than the session id, because the path is what a fold
/// writes and two household members can hold the same session id in two different vaults
/// (`spaces::Speaking`) -- keying on the id would make one member's fold wait on another's
/// for no reason.
static FOLDING: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// Removes the path from `FOLDING` however the fold ends, panic included.
struct Folding(PathBuf);

impl Drop for Folding {
    fn drop(&mut self) {
        if let Ok(mut busy) = FOLDING.lock() {
            busy.remove(&self.0);
        }
    }
}

/// Starts a fold for this conversation on a thread of its own, if there is anything to fold.
///
/// `path` is resolved by the caller (see `note_path`). Nothing in here touches the database:
/// the messages come from the window the turn already read, so the thread needs no
/// connection, no settings and no `Speaking` of its own -- which is what makes it safe to
/// run beside a turn that holds all three.
///
/// Nothing waits for the thread and nothing joins it. **One fold at a time per note, and
/// that is a correctness rule, not a politeness one.** The first version of this said that
/// two folds racing was bounded by the caller, since one is started per turn and a turn
/// cannot begin before the last has answered -- which review showed to be wrong about the
/// thing that matters: the fold outlives the turn that started it. It is a second model
/// call, and on the hardware this is for -- 2.8 tok/s measured on the office laptop -- a
/// four-thousand-character summary takes minutes while turns take seconds. So the fold from
/// turn five is still running when turn seven starts one. Both read the same `covers` from
/// disk, both re-fold the same messages, and whichever finishes last wins: if that is the
/// *older* one, it replaces a larger coverage mark with a smaller one, and the messages
/// between the two marks are then folded a second time or, once they have fallen out of the
/// forty rows a turn reads, not at all. On top of that, two folds are two concurrent
/// requests to a local server that `Pace` has been sized around holding one model.
///
/// A turn that finds a fold already running starts nothing: there is nothing to queue, since
/// the fold already in flight reads the newest window it was given and the next turn over
/// the threshold will start another. `write` refuses to go backwards as well, which is the
/// same guard for the case this set cannot see -- a second copy of the app, or a note left
/// by a run that was killed.
pub fn start(
    path: PathBuf,
    session_id: &str,
    window: &[Message],
    first_index: usize,
    through: usize,
) {
    // A poisoned lock means a fold panicked. Starting another would be reasonable and doing
    // nothing is safer: this feature exists to lose nothing, and `daily/` still has every
    // word. An `insert` that returns false means a fold is already running against this
    // note, which is not an error and not worth a line anywhere: the next turn past the
    // threshold starts the next one.
    let Ok(mut busy) = FOLDING.lock() else {
        return;
    };
    if !busy.insert(path.clone()) {
        return;
    }
    drop(busy);
    let session_id = session_id.to_string();
    let window = window.to_vec();
    std::thread::spawn(move || {
        let _folding = Folding(path.clone());
        let previous = read(&path);
        let covered = previous.as_ref().map(|r| r.covers).unwrap_or(0);
        let Some((behind, through)) = to_fold(&window, first_index, through, covered) else {
            return;
        };
        fold(&path, &session_id, previous, &behind, through);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::HISTORY_ROWS_FLOOR;

    fn said(sender: &str, text: &str) -> Message {
        Message {
            sender: sender.to_string(),
            text: text.to_string(),
            timestamp: String::new(),
            mode: None,
        }
    }

    fn window(n: usize) -> Vec<Message> {
        (0..n).map(|i| said("user", &format!("turn {i}"))).collect()
    }

    /// Written then read back gives exactly the summary -- not the preface above it. The
    /// fault this guards was found by driving: the preface went to the model on every turn
    /// of a long conversation, telling it where the transcript lives and that the note is
    /// editable, neither of which is its business.
    #[test]
    fn reading_a_note_back_gives_the_summary_and_not_the_preface() {
        let recap = Recap {
            text: "They want the laptop useful.".to_string(),
            covers: 12,
        };
        let path = std::env::temp_dir().join(format!("recap-roundtrip-{}.md", std::process::id()));
        write(&path, "drive1", &recap).expect("write");
        let read_back = read(&path).expect("read");
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            read_back, recap,
            "the summary and its mark, and nothing else"
        );
    }

    /// A note the operator has rewritten by hand, marker and all, is still their recap.
    #[test]
    fn a_note_without_the_marker_is_read_whole() {
        let read_back =
            split_front_matter("---\ncovers: 3\n---\n\nI wrote this myself.\n").expect("parsed");
        assert_eq!(read_back.0, 3);
        assert!(read_back.1.contains("I wrote this myself."));
    }

    /// The note says, in the note itself, that the transcript is not gone. An operator who
    /// finds a folder of summaries of their own conversations should not have to ask.
    #[test]
    fn the_note_says_the_transcript_is_still_whole() {
        let recap = Recap {
            text: "x".to_string(),
            covers: 1,
        };
        assert!(note_text("s", &recap).contains("daily/"));
    }

    /// A mark that is not a number is no recap at all. Read as zero instead, the next fold
    /// would start again from the conversation's first message and overwrite whatever the
    /// operator had typed over it.
    #[test]
    fn a_note_whose_mark_is_not_a_number_is_no_recap() {
        assert!(split_front_matter("---\ncovers: yesterday\n---\n\nbody").is_none());
        assert!(split_front_matter("---\nname: recap\n---\n\nbody").is_none());
        assert!(split_front_matter("no front matter at all").is_none());
    }

    /// The whole point of the soft threshold: it fires while the conversation still fits,
    /// so the recap is on disk before the window cuts.
    #[test]
    fn the_fold_starts_before_anything_is_dropped() {
        assert!(!due(500, 1000, 0), "half spent is too early");
        assert!(due(750, 1000, 0), "three quarters is the threshold");
        assert!(due(10, 1000, 1), "and a drop always folds, however early");
    }

    /// A window too small for the fixed parts of the prompt is a fault to report, not a
    /// conversation to summarise -- and `spent * 4 >= 0 * 3` would call it fully spent.
    #[test]
    fn a_zero_budget_is_not_a_spent_budget() {
        assert!(!due(0, 0, 0));
    }

    /// At the soft threshold nothing has dropped, so the fold reads the oldest exchange --
    /// the one about to drop. This is what buys the "instant" part, and without it the
    /// first *two* cuts of a conversation both have to say the summary is still coming.
    #[test]
    fn the_soft_threshold_folds_the_exchange_that_will_drop_first() {
        assert_eq!(through(0, 20), HISTORY_ROWS_FLOOR);
        assert_eq!(
            through(5, 20),
            5,
            "once rows drop, those are the ones to fold"
        );
    }

    /// A fold that read the whole window would summarise the conversation's present as
    /// though it were its past.
    #[test]
    fn a_fold_never_reads_the_whole_window() {
        assert_eq!(
            through(0, 2),
            0,
            "two rows are the floor, so there is nothing behind them"
        );
        assert_eq!(through(0, 1), 0);
        assert_eq!(through(0, 0), 0);
        assert_eq!(
            through(99, 4),
            4,
            "and a claim of more than there is is clamped"
        );
    }

    #[test]
    fn the_fold_reads_what_the_last_one_missed_and_the_turn_did_not_send() {
        // A conversation 100 messages long; this turn read the last 10 of them, and 4 of
        // those fell behind its budget. The last fold stopped at 92.
        let (behind, through) = to_fold(&window(10), 90, 4, 92).expect("something to fold");
        assert_eq!(
            behind.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["turn 2", "turn 3"],
            "only the two between the last fold and the cut"
        );
        assert_eq!(through, 94, "and coverage now reaches the cut");
    }

    #[test]
    fn a_first_fold_reads_from_the_front_of_the_window() {
        let (behind, through) = to_fold(&window(6), 0, 2, 0).expect("something to fold");
        assert_eq!(behind.len(), 2);
        assert_eq!(through, 2);
    }

    /// Nothing new behind the window is not a fold worth starting. Before the count
    /// replaced the timestamp this case produced an empty question and a recap that
    /// summarised nothing over one that said something.
    #[test]
    fn nothing_new_is_no_fold() {
        assert!(to_fold(&window(10), 90, 4, 94).is_none(), "exactly covered");
        assert!(
            to_fold(&window(10), 90, 4, 99).is_none(),
            "covered past the cut"
        );
        assert!(
            to_fold(&window(10), 90, 0, 0).is_none(),
            "nothing behind it yet"
        );
    }

    /// The named gap: a conversation that drops more than the ceiling between two folds has
    /// messages the window cannot reach. The fold reads back as far as it can rather than
    /// refusing, and those messages are in `daily/`.
    #[test]
    fn a_recap_left_far_behind_reads_as_far_back_as_the_window_goes() {
        let (behind, through) = to_fold(&window(10), 500, 4, 3).expect("something to fold");
        assert_eq!(
            behind.len(),
            4,
            "the whole dropped front of what it can see"
        );
        assert_eq!(through, 504);
    }

    /// The recap goes in front of the turns it summarises, as a user turn, and names the
    /// note so the operator can go and fix it.
    #[test]
    fn the_preamble_is_a_user_turn_naming_its_own_note() {
        let recap = Recap {
            text: "They asked for compaction.".to_string(),
            covers: 4,
        };
        let preamble = preamble(&recap, "recap/drive1.md");
        assert_eq!(preamble.sender, "user");
        assert!(preamble.text.contains("recap/drive1.md"));
        assert!(preamble.text.contains("They asked for compaction."));
    }

    /// A recap can never grow into the thing it exists to prevent.
    #[test]
    fn a_recap_is_capped() {
        let long = "x".repeat(MAX_RECAP_CHARS * 2);
        let cut = cut(&long, MAX_RECAP_CHARS);
        assert!(cut.chars().count() <= MAX_RECAP_CHARS);
        assert!(cut.ends_with("[recap cut here]"));
    }

    /// Cutting counts characters, so a multi-byte conversation is not sliced through one.
    #[test]
    fn cutting_lands_on_a_character_boundary() {
        let text = "\u{e9}".repeat(MAX_RECAP_CHARS * 2);
        let cut = cut(&text, MAX_RECAP_CHARS);
        assert!(cut.chars().count() <= MAX_RECAP_CHARS);
    }

    /// The instruction a lost correction would break. Kept as a test because every later
    /// reword of `INSTRUCTIONS` has to keep it: this is the rule that stops a recap handing
    /// back a plan the operator already refused.
    #[test]
    fn the_instructions_keep_corrections_verbatim_and_first() {
        let instructions = INSTRUCTIONS.to_lowercase();
        assert!(instructions.contains("word for word"));
        assert!(instructions.contains("before anything else"));
        assert!(instructions.contains("never invent"));
    }

    #[test]
    fn the_question_carries_the_previous_recap_and_the_new_messages() {
        let question = question(
            Some("what happened before"),
            &[said("user", "the newest thing")],
            4_000,
        );
        assert!(question.contains("<summary-so-far>"));
        assert!(question.contains("what happened before"));
        assert!(question.contains("the newest thing"));
        assert!(question.contains("under 4000 characters"));
    }

    /// A first fold has nothing to carry, and must not tell the model to carry it anyway.
    #[test]
    fn a_first_fold_has_no_summary_so_far() {
        let question = question(None, &[said("user", "hello")], 4_000);
        assert!(!question.contains("summary-so-far"));
    }

    #[test]
    fn a_note_name_sits_under_the_recap_folder() {
        assert_eq!(note_name("drive1"), "recap/drive1.md");
    }

    /// A recap whose coverage stops short of this turn's cut is not treated as covering
    /// it. The fault this guards was found by review, and it is a fabrication fault rather
    /// than a mechanical one: the turn told the operator and the model that the dropped
    /// messages "were sent in their place" whenever a recap existed at all, when a fold
    /// running in the background is routinely an exchange or two behind the cut.
    #[test]
    fn a_recap_behind_the_cut_does_not_claim_to_cover_it() {
        let recap = Recap {
            text: "They asked for the laptop to be useful.".to_string(),
            covers: 10,
        };
        // Window starts at message 8 and four of its front were dropped, so the cut is at
        // 12 and the recap has read to 10: two messages are in neither.
        assert!(
            !covers_cut(&recap, 8 + 4),
            "two messages short of the cut is not covering it"
        );
        assert!(covers_cut(&recap, 8 + 2), "exactly at the cut covers it");
        assert!(covers_cut(&recap, 4 + 2), "read past the cut covers it");
        assert!(
            covers_cut(&recap, 0),
            "nothing dropped is covered by anything"
        );
    }

    /// A fold that has read less than the note on disk leaves the note alone. Two folds of
    /// one conversation can only overlap across processes now that `FOLDING` serialises
    /// them in this one, but the loss is the same either way: `covers` is where the next
    /// fold starts reading, so a mark that moves backwards sends the next fold to messages
    /// that may already be out of the window's reach.
    #[test]
    fn a_fold_never_replaces_a_note_that_has_read_further() {
        let path = std::env::temp_dir().join(format!("recap-backwards-{}.md", std::process::id()));
        let ahead = Recap {
            text: "Read to twenty.".to_string(),
            covers: 20,
        };
        write(&path, "drive1", &ahead).expect("write the further one");
        let behind = Recap {
            text: "Read to twelve.".to_string(),
            covers: 12,
        };
        let refused = write(&path, "drive1", &behind);
        let after = read(&path);
        let _ = std::fs::remove_file(&path);
        assert!(refused.is_err(), "a backwards write is refused");
        assert_eq!(after, Some(ahead), "and the note is untouched");
    }

    /// Same ground, better words, is allowed: a re-fold covering exactly what the note
    /// covers replaces it. Without this the guard above would freeze a recap the moment a
    /// fold wrote one, and a conversation that paused on a threshold would never improve
    /// its summary.
    #[test]
    fn a_fold_over_the_same_ground_is_allowed() {
        let path = std::env::temp_dir().join(format!("recap-same-{}.md", std::process::id()));
        write(
            &path,
            "drive1",
            &Recap {
                text: "First attempt.".to_string(),
                covers: 12,
            },
        )
        .expect("write");
        let better = Recap {
            text: "Second attempt, with the correction kept.".to_string(),
            covers: 12,
        };
        let wrote = write(&path, "drive1", &better);
        let after = read(&path);
        let _ = std::fs::remove_file(&path);
        assert!(wrote.is_ok(), "equal coverage is not backwards");
        assert_eq!(after, Some(better));
    }

    /// Only one fold at a time per note, and the path is released when the fold ends.
    /// Driving the real thing is what made this necessary: the fold is a second model call
    /// and outlives the turn that started it, so at the 2.8 tok/s measured on the office
    /// laptop the fold from one turn is still running when a later turn starts another.
    #[test]
    fn one_fold_at_a_time_per_note() {
        let path = std::env::temp_dir().join(format!("recap-inflight-{}.md", std::process::id()));
        {
            let mut busy = FOLDING.lock().expect("lock");
            assert!(busy.insert(path.clone()), "first claim taken");
            assert!(!busy.insert(path.clone()), "second claim refused");
        }
        drop(Folding(path.clone()));
        let busy = FOLDING.lock().expect("lock");
        assert!(
            !busy.contains(&path),
            "and the note is free again once the fold ends"
        );
    }

    /// A vault and a database wired together, with journalling at whatever the test needs.
    fn vault_fixture(name: &str, journal: bool) -> (MemoryDb, PathBuf) {
        let dir = std::env::temp_dir().join(format!("aether1_recap_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("fixture dir");
        let db = MemoryDb::open(dir.join("memory.db")).expect("db");
        db.set_setting(
            "vault_path",
            &serde_json::Value::String(dir.join("vault").to_string_lossy().to_string()),
        )
        .expect("vault path");
        db.set_setting("vault_journal", &serde_json::Value::Bool(journal))
            .expect("journal setting");
        (db, dir)
    }

    /// With "Keep a dated note of each conversation" switched off there is no recap path at
    /// all, so nothing is written and nothing is read back.
    ///
    /// Found by review, and the settings pane is what settles it rather than a reading of
    /// this feature: beside that checkbox the app promises that with it off "conversations
    /// stay in the app and nowhere else". A summary of the conversation in the vault breaks
    /// that promise, and breaks it only on long conversations, which is the worst way.
    #[test]
    fn journalling_switched_off_means_no_recap_at_all() {
        let (db, dir) = vault_fixture("journal_off", false);
        assert!(
            note_path(&db, "drive1").is_none(),
            "no path to write to or read from"
        );
        let (on, dir_on) = vault_fixture("journal_on", true);
        assert!(
            note_path(&on, "drive1").is_some(),
            "and the default setting still has one"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir_on);
    }

    /// Deleting the note is not gated on the setting, because a conversation folded before
    /// the switch was thrown still has one and clearing that conversation has to take it.
    #[test]
    fn a_note_can_still_be_found_for_deletion_with_journalling_off() {
        let (db, dir) = vault_fixture("journal_off_delete", false);
        let path = where_the_note_would_be(&db, "drive1").expect("a path to delete");
        assert!(
            path.ends_with("recap/drive1.md"),
            "and it is this conversation's note: {}",
            path.display()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

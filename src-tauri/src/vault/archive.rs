// What the companion set aside, kept rather than dropped.
//
// `llm::recap` folds the part of a conversation the window cut into a summary. This is the
// other arrangement, and the operator asked for it after reading what FreeHand does: the
// *model* decides what it no longer needs to carry, instead of waiting for the harness to
// decide for it. FreeHand lets its model rewrite its own transcript file, and keeps the
// record of what was removed in a content-addressed blob in the account's home directory --
// which its own security note concedes a command can read and write, with no author on it.
//
// Two conditions came with the go-ahead, and they are the whole shape of this module.
//
// **"as the pruning happens in a non destructive way then go ahead."** So nothing is
// deleted. The message rows stay exactly where they are with their text intact and only
// stop being *sent* (`messages.pruned_at`); `daily/` keeps the verbatim journal it always
// did; and the archive note here is a third copy, in the operator's own vault, in Markdown,
// which they can open in Obsidian. `MemoryDb::unprune` puts a whole note's worth back.
//
// **"Pruning should archive into the Dewey ledger system saved but not accessed unless
// requested."** So an archive is a note like any other, filed under class 600 --
// *Conversations: what happened on a day, and archived transcripts of long sessions*, which
// is the class that was already written for this -- and reachable by the same class walk as
// everything else. What it is not is a note that turns up on its own: it is never primed,
// and `vault::search` names it as a match without returning its text, so that reading one
// is always something that was asked for. A keyword search that quietly pulled an archived
// transcript back into the window would undo the pruning that put it there.
//
// **Sealed, and attributed to `aurora`.** `vault::seal` records the SHA-256, the author and
// the time of every note outside the vault where a shell cannot reach them, and `aurora` was
// already one of the author values it knows. So an archive carries, in a place the model
// cannot edit, the fact that the model is what wrote it -- which is the difference between
// the model managing its own context and the model quietly losing the operator's.

use crate::llm::{MemoryDb, Message};

/// The folder in the vault that holds them.
///
/// Its own folder, for the reason `recap/` has one: the vault root is the always-primed set,
/// and an archive in it would be loaded into every prompt -- putting back, every turn and
/// in every conversation, exactly what was set aside.
pub const ARCHIVE_DIR: &str = "archive";

/// Whether a note is one of these. Used by the search and by the prompt's priming to leave
/// archives alone, so the rule holds for notes written by any version of this.
pub fn is_archive(relative: &str) -> bool {
    let relative = relative.trim_start_matches("./").replace('\\', "/");
    relative.starts_with(&format!("{ARCHIVE_DIR}/"))
}

/// What an archive is called. One note per prune rather than one per conversation: a prune
/// is an event with a time, two of them are two decisions, and folding them into one note
/// would make the second rewrite the record of the first.
pub fn note_name(session_id: &str, stamp: &str) -> String {
    let session = session_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();
    let stamp = stamp
        .chars()
        .map(|c| if c.is_ascii_digit() { c } else { '-' })
        .collect::<String>();
    format!("{ARCHIVE_DIR}/{session}-{stamp}.md")
}

/// The note's text: frontmatter the class walk can read, then the messages verbatim.
///
/// Verbatim and not summarised, which is the point of the archive existing beside the
/// recap. The recap is what the model carries; this is what was actually said, for when the
/// summary turns out to have lost the thing that mattered.
pub fn note_text(session_id: &str, subject: &str, messages: &[(i64, Message)]) -> String {
    let first = messages
        .first()
        .map(|(_, m)| m.timestamp.clone())
        .unwrap_or_default();
    let last = messages
        .last()
        .map(|(_, m)| m.timestamp.clone())
        .unwrap_or_default();
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str("class: 600\n");
    out.push_str("status: archived\n");
    out.push_str("access: on request\n");
    out.push_str("pruned-by: aurora\n");
    out.push_str(&format!("conversation: {session_id}\n"));
    out.push_str(&format!("messages: {}\n", messages.len()));
    out.push_str(&format!("from: {first}\n"));
    out.push_str(&format!("to: {last}\n"));
    out.push_str(&format!("description: {}\n", one_line(subject)));
    out.push_str("---\n\n");
    out.push_str(&format!("# {}\n\n", one_line(subject)));
    out.push_str(
        "Set aside by Aurora to make room in the conversation, and kept here word for word. \
         Nothing was deleted: these messages are still in the app's own store and in the \
         `daily/` journal, and they can be put back.\n\n",
    );
    for (_, message) in messages {
        out.push_str(&format!(
            "### {} — {}\n\n{}\n\n",
            who(&message.sender),
            message.timestamp,
            message.text.trim()
        ));
    }
    out
}

fn who(sender: &str) -> &str {
    if sender.eq_ignore_ascii_case("user") {
        "Operator"
    } else {
        "Aurora"
    }
}

fn one_line(text: &str) -> String {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > 100 {
        format!("{}…", line.chars().take(99).collect::<String>())
    } else if line.is_empty() {
        "Earlier in this conversation".to_string()
    } else {
        line
    }
}

/// Write the archive and seal it as the model's own.
///
/// Returns the note's name. The caller marks the messages pruned **only if this succeeded**:
/// a prune whose archive did not get written is the destructive version of this feature, and
/// the order of these two steps is the whole of what keeps it from being that.
pub fn write(
    db: &MemoryDb,
    session_id: &str,
    subject: &str,
    messages: &[(i64, Message)],
) -> Result<String, String> {
    if messages.is_empty() {
        return Err("there is nothing to set aside".to_string());
    }
    let stamp = messages
        .last()
        .map(|(id, _)| id.to_string())
        .unwrap_or_default();
    let name = note_name(session_id, &stamp);
    let text = note_text(session_id, subject, messages);
    super::save_note(db, &name, &text)?;
    // Attributed to the model rather than to whoever `seal::author()` would say is at the
    // keyboard. `save_note` is the operator's door and stamps it as theirs; this is the one
    // place a note is written by the companion on its own initiative, and the ledger has to
    // say so or the attribution is worth nothing.
    super::seal::record(db, &name, "aurora");
    Ok(name)
}

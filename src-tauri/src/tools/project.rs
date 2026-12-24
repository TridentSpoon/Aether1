//! The companion's one door into the coding project's own notes.
//!
//! Trident, 2026-12-24, on being told Chat could not see any of them: *"Honestly I thought
//! this was already the case as it should automatically be able to use the folder the project
//! it is working on is in. So yes, please make this the default."*
//!
//! `code_vault` keeps a vault per project, in `.aether/memory/` inside the checkout and in
//! git. Two things were written into it and only the coding model could read either: the
//! notes (#378), and since #387 the record of the conversation held while the work was done
//! -- which, because #368 made Chat and the panel one transcript, is half the companion's own
//! words. A file holding what she said that she is the one party unable to read is the state
//! this tool ends.
//!
//! # Why one tool and not two
//!
//! The panel has `list_notes` and `read_note`. This is one tool with an optional `name`,
//! which is the shape `find_memory` already uses, and the reason is the measured one: the
//! companion's tool catalogue is 18,682 bytes of the ~29 KB first request, a quarter of a 16k
//! window before a word of conversation (`[[aether1-claude-cookbooks]]`,
//! `[[aether1-freehand-read]]`). A second schema costs that budget every turn of every
//! conversation, including the ones that never touch a project. One does not become two
//! because the panel's did.
//!
//! # It reads and does not write
//!
//! Writing a project note stays the coding model's. The companion already has a `write_note`
//! that writes the *operator's* vault, and two tools of one name writing two different places
//! is a thing to keep apart. His ask was that she be able to read them.
//!
//! # The two gates, which is the part that keeps being missed
//!
//! A read-only tool needs its name in all three of `persona.rs`'s field constants *and* its
//! paths inside a `persona::Root`, and the fault family that has now shipped six times is
//! satisfying one of them. `search_memory`, `related_notes`, `find_memory`, `review_memory`
//! and `find_skill` each shipped outside every field; `find_skill` was then fixed in the
//! field and still pointed at files nothing could open until `Root::Skills` existed (#353).
//! So: the name is in `MINIMUM_TOOLS`, `READS_FILES` and `INSPECTS_THE_MACHINE`, it is in
//! `scripts/check_memory_reads_in_field.sh`, it has a row in `tools::packet`, and
//! `Root::ProjectVault` is in every persona's roots so that a `read_file` on a path this tool
//! just named is not an approval card.
//!
//! Note that the tool itself does not need that root: it reads through
//! `code_openat`, descending from the project folder's own descriptor like every other read
//! in the panel, so it works even for a project outside the operator's home where `fs_guard`
//! refuses `read_file` outright. The root is for the follow-up, and the follow-up is what a
//! model does.

use serde_json::{json, Value};

use super::{Outcome, Tool, ToolContext};
use crate::code_vault::Audience;

pub struct ProjectNotes;

impl Tool for ProjectNotes {
    fn name(&self) -> &'static str {
        "project_notes"
    }

    fn description(&self) -> &'static str {
        "The notes and conversation records kept inside the coding project the operator has open, in its own folder and in its git history. What earlier pieces of work wrote down about it -- how it builds, what broke, what the operator decided -- and the record of what was actually said while that work was done, including the parts said here in Chat. Call it with no arguments to see what the project holds, then with a name to read one. Nothing about these is in your prompt, so this is the only way to find out they exist; check here before answering about this project from memory."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "One note or record to read, exactly as the listing named it -- \"build.md\", or \"conversations/<id>.md\" for what was said. Omit it to list what the project has."
                }
            }
        })
    }

    fn mutating(&self) -> bool {
        false
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        /* The same grant the coding model's own reads are under. An operator who turned
        System off has turned off reading this project's files, and answering the same
        question through Chat instead would make the switch a suggestion. Said plainly rather
        than returned as an empty listing: "there are none" and "you may not look" are
        different answers and a model handed the first invents from it. */
        if !crate::code_perms::granted(ctx.db, crate::code_perms::Grant::System) {
            return Err(
                "the operator has the coding panel's System permission off, so this project's \
                 notes cannot be read -- they are files in their checkout and that switch is \
                 what governs reading them. Say so rather than answering from memory."
                    .to_string(),
            );
        }
        /* Driving found this one. `code_workspace::root`'s refusal is written for the
        tools that *change* a project -- "no project folder is set, so there is nothing this
        may change" -- and handed to a model that asked to read, it answers a question nobody
        asked. The same shape as #387's fault: a sentence true where it was written and wrong
        where it was reused. */
        if crate::code_workspace::root(ctx.db).is_err() {
            return Err(
                "the operator has not nominated a project folder, so there is no project \
                 whose notes these would be. They set one in Settings -> AETHER CODE. Tell \
                 them that is what you need rather than guessing which project they mean."
                    .to_string(),
            );
        }
        match args.get("name").and_then(Value::as_str) {
            // A bare call is the listing, which is why `name` is not required: it is the
            // entry point, and a tool whose first call needs a name you cannot know yet is a
            // tool nothing ever calls.
            None => crate::code_vault::list_notes(ctx.db, Audience::Chat).map(Outcome::text),
            Some(name) if name.trim().is_empty() => {
                crate::code_vault::list_notes(ctx.db, Audience::Chat).map(Outcome::text)
            }
            Some(_) => crate::code_vault::read_note(ctx.db, args).map(Outcome::text),
        }
    }

    fn preview(&self, args: &Value) -> String {
        match args.get("name").and_then(Value::as_str) {
            Some(name) if !name.trim().is_empty() => {
                format!("read the project's note {name:?}")
            }
            _ => "look at what this project has written down".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::MemoryDb;

    /// Reading a project's own notes is a read, whatever else it is. A `true` here would put
    /// it behind the approval card every mutating tool gets and undo the whole point.
    #[test]
    fn it_only_ever_looks() {
        assert!(!ProjectNotes.mutating());
        assert!(ProjectNotes.always_allowable());
    }

    /// The listing is the bare call. If `name` became required this tool would be
    /// unreachable: nothing in the prompt names a note, so the first call cannot know one.
    #[test]
    fn a_name_is_not_required() {
        let params = ProjectNotes.parameters();
        assert!(
            params.get("required").is_none(),
            "project_notes must be callable with no arguments: {params}"
        );
    }

    /// With no project folder the answer is about reading, not about changing. The sentence
    /// `code_workspace::root` hands back is written for the tools that edit a project, and a
    /// read tool that borrows it tells the model it cannot change something it never asked
    /// to change.
    #[test]
    fn no_project_folder_is_said_in_the_words_of_a_read() {
        let path = std::env::temp_dir().join(format!(
            "aether1_project_notes_no_folder_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let db = MemoryDb::open(&path).unwrap();
        let ctx = ToolContext::new(&db);
        let err = ProjectNotes.call(&json!({}), &ctx).unwrap_err();
        assert!(err.contains("not nominated a project folder"), "{err}");
        assert!(
            !err.contains("may change"),
            "a read refused in the words of a write: {err}"
        );
    }

    /// With System off the answer says so. The fault this forbids is the quiet one: an empty
    /// listing reads as "this project has written nothing down", and a model handed that
    /// answers the operator's question out of its training.
    #[test]
    fn system_off_is_a_refusal_and_not_an_empty_listing() {
        let path = std::env::temp_dir().join(format!(
            "aether1_project_notes_system_off_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let db = MemoryDb::open(&path).unwrap();
        crate::code_perms::set(&db, crate::code_perms::Grant::System, false).unwrap();
        let ctx = ToolContext::new(&db);
        let err = ProjectNotes.call(&json!({}), &ctx).unwrap_err();
        assert!(err.contains("System permission off"), "{err}");
    }
}

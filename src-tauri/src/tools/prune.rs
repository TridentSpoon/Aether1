// The companion setting aside part of its own conversation.
//
// Everything else that shortens a conversation here is the harness deciding: `llm::recap`
// folds what the window cut, `history_within_budget` does the cutting, and the model is told
// afterwards. This is the other half, and the operator's call after reading FreeHand, whose
// whole design is a model that edits its own transcript: the model decides *what* it no
// longer needs to carry, and does it before the window forces the question.
//
// The two conditions he set are in `vault::archive`, which is where they are enforced --
// nothing is deleted, and what is set aside is filed in the vault under class 600, saved but
// not read unless it is asked for. What is decided *here* is narrower and worth stating.
//
// **The oldest exchanges, and not an arbitrary set of them.** The conversation is not
// numbered anywhere the model can see, so a tool that took a list of message numbers would
// be asking it to count rows it was never shown -- and a miscount would archive the wrong
// exchange, which is exactly the quiet loss this is meant not to be. So the unit is "the
// oldest N exchanges still being sent", which is a thing the model can mean exactly. That is
// less than FreeHand's model can do to its transcript and it is said plainly rather than
// written up as equivalent.
//
// **It runs without a card, and that is what being non-destructive buys.** A card on every
// prune would make it useless for the thing it is for -- a model that has to stop and ask
// before freeing room cannot free room mid-turn -- and the reason it is safe to skip is not
// a judgement about the model: the messages are still in the database, still in `daily/`,
// and now also in a sealed note attributed to `aurora`, and one call puts them back. The
// seal is what makes the attribution worth something; without it this would be a model
// quietly editing what the operator can see.

use serde_json::{json, Value};

use crate::tools::{Outcome, Tool, ToolContext};

/// The most exchanges one call may set aside.
///
/// A bound rather than a judgement: this is the one tool that changes what the companion
/// remembers, and a single call that could empty a conversation is a different thing from
/// one that frees room in it. Twenty exchanges is more than any window holds.
const MOST_AT_ONCE: u32 = 40;

pub struct PruneConversation;

impl Tool for PruneConversation {
    fn name(&self) -> &'static str {
        "prune_conversation"
    }

    fn description(&self) -> &'static str {
        "Set aside the oldest exchanges of this conversation so they stop taking up the \
         context window, when they are finished with and the room is needed. Nothing is \
         lost: they are copied word for word into a note in the operator's vault, filed \
         under class 600, sealed as written by you, and they can be put back. The note is \
         not loaded into any prompt and is not returned by a search -- read it with \
         read_file when the older part of the conversation is wanted again. Say what the \
         exchanges were about in `subject`, because that line is how the note is found later."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "oldest": {
                    "type": "integer",
                    "description": format!(
                        "How many of the oldest exchanges still in the conversation to set \
                         aside. At most {MOST_AT_ONCE}."
                    )
                },
                "subject": {
                    "type": "string",
                    "description": "One line saying what those exchanges were about, in \
                                    enough detail to recognise them later. This becomes the \
                                    note's description."
                }
            },
            "required": ["oldest", "subject"]
        })
    }

    /// It changes what is sent from now on, so it is a mutating call and is written into the
    /// action log like every other.
    fn mutating(&self) -> bool {
        true
    }

    /// And it is never a standing yes for the tool as a whole. The per-call answer below is
    /// conditional on the archive being possible; a blanket one could not be.
    fn always_allowable(&self) -> bool {
        false
    }

    /// Runs without asking, when -- and only when -- the archive that makes it reversible
    /// can actually be written.
    ///
    /// The gate is the same shape as `run_command`'s sandbox gate, and for the same reason:
    /// what pays for not asking is a property of the machine at that moment, not a promise
    /// about the caller. Here the property is that there is a vault to write the note into
    /// and the operator has not switched conversation journalling off. With journalling off
    /// the settings pane promises in plain words that conversations "stay in the app and
    /// nowhere else", so an archive note would break a promise the operator read on screen
    /// -- and `call` refuses outright rather than pruning without one.
    fn pre_approved(&self, _args: &Value, ctx: &ToolContext) -> Option<&'static str> {
        archive_possible(ctx).ok().map(|_| "archived in the vault")
    }

    fn preview(&self, args: &Value) -> String {
        let oldest = args.get("oldest").and_then(Value::as_u64).unwrap_or(0);
        let subject = args
            .get("subject")
            .and_then(Value::as_str)
            .unwrap_or("earlier in this conversation");
        format!("Archive the {oldest} oldest exchanges of this conversation: {subject}")
    }

    /// Everything that would make the call impossible is answered to the model here, before
    /// it can become a card: the count, and whether there is anywhere to archive to.
    fn check(&self, args: &Value, ctx: &ToolContext) -> Result<(), String> {
        let oldest = args
            .get("oldest")
            .and_then(Value::as_u64)
            .ok_or("oldest is how many of the oldest exchanges to set aside, as a number")?;
        if oldest == 0 {
            return Err("oldest has to be at least 1".to_string());
        }
        if oldest > MOST_AT_ONCE as u64 {
            return Err(format!(
                "{oldest} is more than one call may set aside. Ask for at most \
                 {MOST_AT_ONCE}, and again after that if the room is still needed"
            ));
        }
        if args
            .get("subject")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .is_empty()
        {
            return Err(
                "say in `subject` what those exchanges were about: it is the line the \
                 operator and you will have to recognise the note by later"
                    .to_string(),
            );
        }
        archive_possible(ctx)?;
        Ok(())
    }

    fn call(&self, args: &Value, ctx: &ToolContext) -> Result<Outcome, String> {
        archive_possible(ctx)?;
        let oldest = args.get("oldest").and_then(Value::as_u64).unwrap_or(0) as u32;
        let subject = args
            .get("subject")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let session = ctx
            .session_id
            .clone()
            .ok_or("this call did not come from a conversation, so there is nothing to prune")?;

        // Exchanges, not messages: a question and its answer are two rows, and the pairing
        // is what `oldest_unpruned` trims to.
        let rows = ctx
            .db
            .oldest_unpruned(&session, oldest.saturating_mul(2))
            .map_err(|e| format!("could not read the conversation: {e}"))?;
        if rows.is_empty() {
            return Err(
                "there are no finished exchanges old enough to set aside in this \
                 conversation yet"
                    .to_string(),
            );
        }

        // The archive first, always. A prune whose note failed to write is the destructive
        // version of this, so the marking below is reached only once the note is on disk and
        // sealed.
        let note = crate::vault::archive::write(ctx.db, &session, subject, &rows)?;
        let ids: Vec<i64> = rows.iter().map(|(id, _)| *id).collect();
        let marked = ctx.db.mark_pruned(&ids, &note).map_err(|e| {
            format!("the archive was written to {note} but nothing was set aside: {e}")
        })?;

        let (total, _) = ctx.db.pruned_summary(&session).unwrap_or((marked, vec![]));
        // The whole path, because `read_file` takes one and the note name alone is relative
        // to a vault root the model is never told. Driving this caught the first version
        // pointing at a `read_note` tool that does not exist at all.
        let where_it_is = crate::vault::vault_path(ctx.db).join(&note);
        Ok(Outcome::reversible(
            format!(
                "{marked} messages set aside and archived in {note}, where they are kept \
                 word for word and sealed as yours. They are no longer sent with this \
                 conversation; {total} of its messages have been set aside in all. Read it \
                 with read_file at {} if the older part is wanted again.",
                where_it_is.display()
            ),
            json!({ "session": session, "note": note }),
        ))
    }

    /// Puts a whole note's worth back, which is the half of "non-destructive" that can be
    /// demonstrated rather than asserted.
    fn undo(&self, undo: &Value, ctx: &ToolContext) -> Result<String, String> {
        let session = undo
            .get("session")
            .and_then(Value::as_str)
            .ok_or("that undo record does not say which conversation")?;
        let note = undo
            .get("note")
            .and_then(Value::as_str)
            .ok_or("that undo record does not say which archive")?;
        let put_back = ctx
            .db
            .unprune(session, note)
            .map_err(|e| format!("could not put them back: {e}"))?;
        // The note is left where it is. It is the operator's copy now, in their vault, and
        // deleting it to tidy up after an undo would be this feature losing something after
        // all.
        Ok(format!(
            "{put_back} messages are back in the conversation. {note} is left in the vault."
        ))
    }
}

/// Whether there is somewhere to archive to, in the words the model needs to hear.
fn archive_possible(ctx: &ToolContext) -> Result<(), &'static str> {
    if !crate::vault::journal_enabled(ctx.db) {
        return Err(
            "the operator has switched conversation journalling off, and beside that \
             setting the app promises that conversations stay in the app and nowhere else. \
             An archive note would break that, and setting messages aside without one would \
             lose them, so this conversation cannot be pruned",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::MemoryDb;

    /// A conversation of `pairs` exchanges, in a vault of its own.
    fn fixture(name: &str) -> (MemoryDb, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("aether1_prune_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = MemoryDb::open(dir.join("memory.db")).unwrap();
        let vault = dir.join("TheVault");
        std::fs::create_dir_all(&vault).unwrap();
        db.set_setting("vault_path", &json!(vault.to_string_lossy()))
            .unwrap();
        (db, vault)
    }

    fn talk(db: &MemoryDb, session: &str, pairs: usize) {
        for n in 0..pairs {
            db.add_message(session, "user", &format!("question {n}"))
                .unwrap();
            db.add_message(session, "assistant", &format!("answer {n}"))
                .unwrap();
        }
    }

    /// The whole of the operator's condition, in one test: what is set aside is still there.
    #[test]
    fn nothing_is_deleted_and_everything_can_be_put_back() {
        let (db, vault) = fixture("reversible");
        talk(&db, "c", 6);
        let ctx = ToolContext::new(&db).in_session(Some("c"));

        let outcome = PruneConversation
            .call(
                &json!({"oldest": 2, "subject": "setting up the printer"}),
                &ctx,
            )
            .expect("it prunes");
        let note = outcome
            .undo
            .as_ref()
            .and_then(|u| u.get("note"))
            .and_then(Value::as_str)
            .expect("an undo record naming the note")
            .to_string();

        // Gone from what is sent...
        let (sent, _) = db.history_window("c", 40).unwrap();
        assert_eq!(sent.len(), 8, "four messages set aside of twelve");
        assert!(
            !sent.iter().any(|m| m.text == "question 0"),
            "the oldest exchange is no longer sent"
        );

        // ...and still in the database, with its text.
        let all = db.get_messages("c", 40).unwrap();
        assert_eq!(all.len(), 12, "nothing was deleted");
        assert!(all.iter().any(|m| m.text == "question 0"));

        // ...and in the vault, word for word.
        let text = std::fs::read_to_string(vault.join(&note)).expect("the archive note");
        assert!(text.contains("question 0"), "{text}");
        assert!(text.contains("answer 1"), "{text}");
        assert!(
            text.contains("class: 600"),
            "filed where it can be found: {text}"
        );
        assert!(text.contains("status: archived"), "{text}");
        assert!(text.contains("setting up the printer"), "{text}");

        // ...and one call puts it back.
        let put_back = PruneConversation
            .undo(outcome.undo.as_ref().unwrap(), &ctx)
            .expect("it undoes");
        assert!(put_back.contains('4'), "{put_back}");
        let (sent, _) = db.history_window("c", 40).unwrap();
        assert_eq!(sent.len(), 12, "the conversation is whole again");
    }

    /// Sealed as the model's own, which is what makes the attribution worth anything: the
    /// ledger lives outside the vault, where a shell in the sandbox cannot reach it.
    #[test]
    fn an_archive_is_sealed_and_attributed_to_aurora() {
        let (db, _vault) = fixture("sealed");
        talk(&db, "c", 3);
        let ctx = ToolContext::new(&db).in_session(Some("c"));
        let outcome = PruneConversation
            .call(&json!({"oldest": 1, "subject": "the first question"}), &ctx)
            .expect("it prunes");
        let note = outcome
            .undo
            .as_ref()
            .and_then(|u| u.get("note"))
            .and_then(Value::as_str)
            .unwrap();
        let view = crate::vault::seal::view(&db, note);
        assert_eq!(
            view.author.as_deref(),
            Some("aurora"),
            "the model wrote it, and the ledger says so"
        );
        assert_eq!(
            view.state,
            crate::vault::seal::State::Sealed,
            "and the note on disk is what was sealed"
        );
    }

    /// A question whose answer has not been written yet is not half an exchange to archive.
    #[test]
    fn an_unanswered_question_is_never_taken_without_its_answer() {
        let (db, _vault) = fixture("pairs");
        talk(&db, "c", 1);
        db.add_message("c", "user", "a question still being answered")
            .unwrap();
        let rows = db.oldest_unpruned("c", 40).unwrap();
        assert_eq!(rows.len(), 2, "the trailing question is left where it is");
        assert_eq!(rows[1].1.text, "answer 0");
    }

    /// With journalling off the app promises on screen that conversations stay in the app
    /// and nowhere else, so there is nowhere to archive to -- and pruning without an archive
    /// is the destructive version of this. Answered to the model, never carded.
    #[test]
    fn with_journalling_off_it_refuses_rather_than_pruning_without_an_archive() {
        let (db, _vault) = fixture("no_journal");
        talk(&db, "c", 3);
        db.set_setting("vault_journal", &json!(false)).unwrap();
        let ctx = ToolContext::new(&db).in_session(Some("c"));
        let why = PruneConversation
            .check(&json!({"oldest": 1, "subject": "x"}), &ctx)
            .expect_err("there is nowhere to put it");
        assert!(why.contains("nowhere else"), "{why}");
        assert_eq!(
            PruneConversation.pre_approved(&json!({"oldest": 1, "subject": "x"}), &ctx),
            None,
            "and no standing yes either"
        );
        assert_eq!(db.history_window("c", 40).unwrap().0.len(), 6);
    }

    /// Named by a search and never quoted from: "saved but not accessed unless requested".
    #[test]
    fn a_search_names_an_archive_without_reading_it() {
        let (db, _vault) = fixture("search");
        db.add_message("c", "user", "how do I descale the kettle")
            .unwrap();
        db.add_message("c", "assistant", "with citric acid")
            .unwrap();
        talk(&db, "c", 3);
        let ctx = ToolContext::new(&db).in_session(Some("c"));
        PruneConversation
            .call(
                &json!({"oldest": 1, "subject": "descaling the kettle"}),
                &ctx,
            )
            .expect("it prunes");

        let results = crate::vault::search::search(&db, "descale");
        assert!(
            results.hits.is_empty(),
            "an archive is not a hit: {:?}",
            results.hits.iter().map(|h| &h.note).collect::<Vec<_>>()
        );
        assert_eq!(results.archived.len(), 1, "but it is named");
        let rendered = crate::vault::search::render(&db, "descale", &results);
        assert!(rendered.contains("set aside"), "{rendered}");
        assert!(
            !rendered.contains("citric acid"),
            "nothing is read from it: {rendered}"
        );
    }

    /// The bound, and the reason for it: one call may free room, not empty a conversation.
    #[test]
    fn a_single_call_cannot_empty_the_conversation() {
        let (db, _vault) = fixture("bound");
        talk(&db, "c", 3);
        let ctx = ToolContext::new(&db).in_session(Some("c"));
        for bad in [json!(0), json!(MOST_AT_ONCE + 1), json!("lots")] {
            assert!(
                PruneConversation
                    .check(&json!({"oldest": bad, "subject": "x"}), &ctx)
                    .is_err(),
                "{bad} should be refused"
            );
        }
        assert!(
            PruneConversation
                .check(&json!({"oldest": 1, "subject": "  "}), &ctx)
                .is_err(),
            "an archive nobody can recognise later is not an archive"
        );
    }
}

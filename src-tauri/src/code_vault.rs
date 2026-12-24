//! What this project taught the coding model, kept in the project.
//!
//! Trident, 2026-12-22: *"Can coding have its own vault per project? Saved for reference in
//! the project folder."*
//!
//! The companion has a vault -- a folder of markdown notes, primed every turn, searched,
//! curated. AETHER CODE has had nothing. Its only memory of a piece of work is that work's
//! own transcript (`code_tasks`), which means the thing learned in task A -- the test that
//! has to be built before it is run, the crate that needs a system library, the shape the
//! operator keeps asking for -- is unreachable from task B and gone from both once the
//! window fills. A coding agent that re-derives the same fact every session is the thing
//! this is for.
//!
//! **Why a folder in the project and not a folder in the vault.** The operator's vault is
//! per *person* (`vault::vault_path`, one root per `spaces::Space`); a project's notes are
//! per *project*, and the two do not line up. A checkout cloned onto the laptop should
//! arrive knowing what the desktop worked out about it, and nothing keyed to a machine's
//! database can do that. Notes about a repository belong beside the repository.
//!
//! **Why inside the policy directory and not beside it.** `.aether/` (or `.aurora/`, see
//! `code_policy::dir_in`) is already the project's one Aurora1 folder: it holds what the
//! project is trusted with, it travels with the project, and operators already either commit
//! it or ignore it. A second dotdir would be a second thing to decide about. So notes live
//! in `.aether/memory/`, and `code_policy`'s own argument -- *one file per project, not one
//! per subsystem* -- is the reason.
//!
//! **The policy directory stays unwritable from the model's general tools.** `edit_file` and
//! `create_file` refuse everything under it, and that does not change here: a model editing
//! the file that grants its own permissions is not a thing to allow and then catch. The note
//! tools in this module are the only door into that directory, and they open onto
//! `memory/*.md` alone -- `policy.json` is as far out of reach as it was. Checked both ways
//! in the tests, because the carve-out is the part a later change could widen by accident.
//!
//! **Nothing is written into the operator's repository until there is a note to write.** No
//! starter index, no empty folder on project open. A tool that creates a directory in
//! somebody's checkout for its own benefit has made a change they did not ask for and will
//! see in `git status`.
//!
//! **Git is the provenance here, and the seal is deliberately not extended to it.** Trident,
//! the same day: *"What about running a git repo using open source git methodologies."* These
//! notes are tracked files in the project's own repository, reviewed in a diff like any other
//! file, and `git log` says who wrote each line and when -- which is what `vault::seal` exists
//! to supply for the operator's own vault, where there is no such record. Sealing these as
//! well would be worse than redundant: the seal treats a file that changed underneath it as
//! changed-outside-the-app, and `git checkout`, `git pull` and every branch switch do exactly
//! that, so a project vault under the seal would report tampering every time the operator
//! changed branch. Nothing in this module calls `vault::seal`, and that is the decision, not an
//! omission.
//!
//! **Aurora writes the notes; the operator commits them.** Nothing here runs git. A note
//! appears in `git status` like any other change and is committed with the work it belongs to,
//! which is the whole value of keeping it in the repository -- the note explaining why a thing
//! was done lands in the same commit as the thing. `code_checkpoint` commits to
//! `refs/aether1/checkpoints/`, never to the operator's branch, and that stays true.
//!
//! **A note in a repository somebody else wrote is somebody else's text.** Committed notes
//! travel, which is the point, and a clone of a stranger's project then carries instructions
//! into a model's prompt. Two things keep that narrow: these notes reach the *coding* model
//! only -- the companion's prompt never sees them -- and they arrive in a diff the operator
//! can read before they ever run anything.
//!
//! **Nothing generated goes in the prompt.** The coding system prompt is a stable prefix in
//! front of every turn of a task, and #311 bought a 19% -> 99% cache hit rate by keeping
//! what changes out of it. A list of note names changes on every write, so the prompt gets a
//! fixed sentence and the model finds the notes by calling `list_notes` -- the same
//! discovery-by-call shape as `find_skill`, `find_memory` and `find_connector`. The sentence
//! has exactly two forms, and which one is used changes once in a project's life: when its
//! first note is written.
//!
//! # The conversation held while the work was done
//!
//! Trident, 2026-12-24, on whether a Chat turn aimed at a piece of work belongs in `daily/`:
//! *"Isn't the question covered by the git versioning? It'd journal the changes right?"* --
//! and then, on journalling it into the work's own vault instead, *"Yes please, go ahead."*
//!
//! Git versions a file that exists, and until this nothing wrote the conversation to a file
//! at all: a work turn lived only in the task's transcript in SQLite, which the window
//! eventually drops and which no diff ever shows. `daily/` was the wrong home for it for the
//! reason `commands.rs` gives -- the operator's own day should not fill with the back and
//! forth of a build -- but a project that already keeps notes in its repository has the right
//! home for it. So the record goes in `memory/conversations/`, beside the notes, and then it
//! *is* a file: git versions it, it arrives in a diff, it travels with the clone, and
//! `daily/` stays his day.
//!
//! **One record per piece of work, named by the work's id.** #368 made the Code task the
//! piece of work and gave it one transcript tagged by mode, so Chat's turns and the coding
//! panel's turns on the same task go in the same record -- a file holding half a
//! conversation would read as a mystery. The file is named by the task's id, which is what
//! is unique and cannot go stale, and its title is written into the first line once, when
//! the file is made. Same rule as the vault's chat notes: identity is not the name the
//! operator reads.
//!
//! **Aurora1 writes it; the model cannot.** `write_note` refuses the conversations folder
//! outright. A model that could write into the record of what was said could write that the
//! operator said something they did not, and the whole worth of the file is that it is the
//! record. It is written by a plain function on the way past, like `vault::journal_exchange`
//! -- no tool, no approval card, and the consent is the one the operator already gave or
//! withheld in `vault::journal_enabled`, so turning journalling off turns both off.
//!
//! **No checkpoint per entry, and that is deliberate.** `code_tools` takes one before
//! `write_note` because that tool's default is *replace* and a model can lose a note with
//! it. This is append-only, written by the app rather than the model, and git is its history
//! -- a checkpoint commit for every exchange would put thousands of them in
//! `refs/aether1/checkpoints/` to undo something nothing can damage.
//!
//! **Not sealed, for the reason nothing else here is sealed** -- see the paragraph above on
//! `vault::seal` and branch switches.
//!
//! # The companion reads them too
//!
//! Trident, 2026-12-24, told that Chat could not see any of this: *"Honestly I thought this
//! was already the case as it should automatically be able to use the folder the project it
//! is working on is in. So yes, please make this the default."*
//!
//! Until then every paragraph above was true of the coding model alone. `prompt_line` was
//! called from `code_chat` only and the companion had no tool that reached a note -- so with
//! #387 in, the conversation a Chat turn was half of was written into a file that the
//! companion was the one party unable to read. Two things changed, and nothing else did:
//!
//! - **One read-only door, `project_notes`** (`crate::tools::project`), which lists what the
//!   project has written down when called bare and reads one note when given a name. One
//!   tool rather than two, with an optional argument, for the reason `find_memory` is one
//!   tool: the tool catalogue is 27 definitions in front of every turn and the measured cost
//!   of it is a quarter of a 16k window ([[aether1-claude-cookbooks]]), so a second schema
//!   has to earn itself and a second verb does not.
//! - **`Root::ProjectVault`**, so that a follow-up `read_file` on a path this tool just
//!   named is not an approval card. That is #353's lesson and it is the half that is easy to
//!   miss: being in the persona's tool field is one gate and `tools::domain::within_roots`
//!   is the other, and a tool that hands back paths nothing may open is the same half-gated
//!   state in a new place.
//!
//! **She reads; she does not write.** `write_note` stays the coding model's, and the
//! companion has a `write_note` of its own that writes the *operator's* vault -- two tools of
//! one name writing two different places is a thing to keep apart, not to merge. Which is
//! also why `list_notes` now takes an `Audience`: its prose named `read_note` and
//! `write_note`, and in a Chat answer those words point at the companion's own tools. A
//! sentence telling a model to call a tool it does not have is the fault
//! [[aether1-stale-tool-instructions]] is about.
//!
//! **Reads are still `Grant::System`**, the same grant the coding model's reads are under. An
//! operator who turned that off has turned off reading this project's files, and Chat is not
//! a way around it. It is on by default (`code_perms::Grant::default_on`), so his "make this
//! the default" is the out-of-the-box state.
//!
//! **Nothing of this is primed.** Discovery by call, as above -- no sentence in the
//! companion's prompt, exactly as nothing about an installed skill is in it. A project's
//! committed notes are a stranger's text in a clone of a stranger's repository, and the
//! difference between a tool that can fetch them and a prompt that carries them is the whole
//! of why this is safe to turn on by default.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::llm::MemoryDb;

/// The notes folder, inside whichever policy directory the project already has.
pub const DIR_NAME: &str = "memory";

/// The one folder inside it that the model may read from and may not write to: the record of
/// what was said while the work was done.
pub const CONVERSATIONS_DIR: &str = "conversations";

/// Who the coding panel is, in a record. The companion's turns in the same record are signed
/// with the companion's own name, which is the operator's to choose -- so the one speaker
/// that is a constant is this one, and the record shows at a glance which half of #368's two
/// modes said what.
pub const CODE_SPEAKER: &str = "AETHER CODE";

/// When a conversation record is full enough to start another part. The same figure, and the
/// same reasoning, as `vault::ROLL_NOTE_AT_BYTES`: nothing is cut, it rolls into `<id>-2.md`
/// and carries on, so neither a long build nor a talkative day becomes an unbounded file.
const ROLL_RECORD_AT_BYTES: u64 = 256 * 1024;

/// How large one note may be. Large enough for a page of findings, small enough that reading
/// one cannot spend the window a local model has to answer in.
pub const MAX_NOTE_BYTES: usize = 32 * 1024;

/// How much of a note is handed back on a read. A note past this is a note that should have
/// been split, and the tail is cut with a line saying so rather than silently.
const MAX_READ_BYTES: usize = 16 * 1024;

/// The most notes `list_notes` will name. A project with more than this has a naming
/// problem, and the answer to it is not a longer list.
const MAX_LISTED: usize = 60;

/// How much of a note's first line is shown in the list.
const SUMMARY_CHARS: usize = 120;

/// Where this project's notes live, whether or not the folder exists yet.
pub fn dir(db: &MemoryDb) -> Result<PathBuf, String> {
    let root = crate::code_workspace::root(db)?;
    Ok(dir_in(&root))
}

/// The same, for a root already resolved. Says where the folder *should* be, and nothing
/// about whether what is there is really a folder -- `checked_dir_in` is the one that asks.
pub fn dir_in(root: &Path) -> PathBuf {
    root.join(crate::code_policy::dir_in(root)).join(DIR_NAME)
}

/// The notes folder, having checked that it is the notes folder.
///
/// A checkout where `.aether/memory` is a link somewhere else is refused here rather than
/// followed, and this is the only place that decides it, because the first cut put the check
/// in `resolve` alone and left `list_notes` serving the link's target as this project's notes
/// -- a linked folder would have presented the project's own `README.md` as a note to read.
/// `code_workspace::root` has already canonicalized the root, so a directory that resolves to
/// anywhere but its own literal path has a link standing in it. A folder that is not there
/// yet is not a fault: that is a project with no notes.
fn checked_dir_in(root: &Path) -> Result<PathBuf, String> {
    let dir = dir_in(root);
    match dir.canonicalize() {
        Ok(real) if real != dir => Err(format!(
            "{} is a link to {}, and notes are not followed out of their own folder. \
             Tell the operator.",
            dir.display(),
            real.display()
        )),
        Ok(real) => Ok(real),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(dir),
        Err(e) => Err(format!("{} cannot be opened: {e}", dir.display())),
    }
}

/// The conversations folder, having checked that it is the conversations folder.
///
/// The same rule as `checked_dir_in` and for the same reason it was widened past `resolve`
/// on #378: a containment check that only the read-one-file path performs is not a
/// containment check. `listing` and `has_records` go through here too, so a
/// `memory/conversations` that links at the project root cannot present the project's own
/// files as the record of a conversation.
fn checked_records_dir_in(root: &Path) -> Result<PathBuf, String> {
    let base = checked_dir_in(root)?;
    let dir = base.join(CONVERSATIONS_DIR);
    match dir.canonicalize() {
        Ok(real) if real != dir => Err(format!(
            "{} is a link to {}, and conversations are not followed out of their own folder. \
             Tell the operator.",
            dir.display(),
            real.display()
        )),
        Ok(real) => Ok(real),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(dir),
        Err(e) => Err(format!("{} cannot be opened: {e}", dir.display())),
    }
}

/// Who a listing is being written for, which decides which tool names its prose may use.
///
/// Not cosmetic. The panel's listing said "write_note puts one there" and "read one with
/// read_note", and the companion has neither of those tools -- it has a `write_note` of its
/// own that writes the *operator's* vault, so the same words in a Chat answer point at a tool
/// that writes somewhere else entirely. Telling a model to call a tool it does not have is
/// the fault `[[aether1-stale-tool-instructions]]` is about, and the one place that knows
/// which tools the reader has is the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// AETHER CODE, which has `list_notes`, `read_note` and `write_note`.
    Panel,
    /// The companion in Chat, which has `project_notes` and cannot write a project note at
    /// all.
    Chat,
}

impl Audience {
    /// How this reader asks for one note by name.
    fn read_call(self) -> &'static str {
        match self {
            Audience::Panel => "read_note",
            Audience::Chat => "project_notes(name: \"build.md\")",
        }
    }

    /// What to say about writing one, or nothing at all when the reader cannot.
    fn write_hint(self) -> &'static str {
        match self {
            Audience::Panel => " -- write_note puts one there",
            Audience::Chat => "",
        }
    }
}

/// Where this project's notes are, when they are somewhere a read is allowed to reach.
///
/// `None` when there is no project folder, when the folder is not there yet, when it is a
/// link out of its own folder, or when the operator has `Grant::System` off. Every one of
/// those answers the same way on purpose: `tools::domain` treats a root that resolves to
/// nothing as covering nothing, so each of them degrades into "the operator is asked" rather
/// than into a read that should not have happened. See property 3 at the top of
/// `tools::domain`.
pub fn readable_dir(db: &MemoryDb) -> Option<PathBuf> {
    if !crate::code_perms::granted(db, crate::code_perms::Grant::System) {
        return None;
    }
    let root = crate::code_workspace::root(db).ok()?;
    let dir = checked_dir_in(&root).ok()?;
    dir.is_dir().then_some(dir)
}

/// Whether this project has written anything down. Drives the one sentence in the prompt,
/// and is deliberately a question about the folder rather than a count: the sentence should
/// not change when a note is added, only when the first one is.
pub fn has_notes(db: &MemoryDb) -> bool {
    let Ok(root) = crate::code_workspace::root(db) else {
        return false;
    };
    let Ok(dir) = checked_dir_in(&root) else {
        return false;
    };
    notes_in(&dir).map(|n| !n.is_empty()).unwrap_or(false)
}

/// The note names in a folder, sorted, markdown only.
fn notes_in(dir: &Path) -> Result<Vec<String>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        // A folder that was never created is a project with no notes, not a fault.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{} cannot be read: {e}", dir.display())),
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            is_note_name(&name).then_some(name)
        })
        .collect();
    names.sort();
    Ok(names)
}

/// The conversation records this project holds, sorted. A folder that is not there yet is a
/// project nothing has been said about, not a fault -- same rule as `notes_in`.
fn records_in(root: &Path) -> Result<Vec<String>, String> {
    let dir = checked_records_dir_in(root)?;
    notes_in(&dir)
}

/// Whether anything said about this project has been written down. Like `has_notes`, a
/// question about the folder and not a count, because the sentence it drives should change
/// once and not on every turn.
pub fn has_records(db: &MemoryDb) -> bool {
    let Ok(root) = crate::code_workspace::root(db) else {
        return false;
    };
    records_in(&root).map(|r| !r.is_empty()).unwrap_or(false)
}

/// What may be the name of a note: one markdown file, no path in it.
///
/// Strict rather than forgiving for the reason `code_tasks::valid_id` is: this name is
/// joined onto a directory that sits inside the project's *permissions* folder, so the set
/// of things it can name is worth being able to state in a sentence. No separators, no
/// `..`, no dotfiles, and `.md` at the end -- so `policy.json` is not a note name even
/// before containment is checked.
fn is_note_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !name.is_empty()
        && name.len() <= 120
        && lower.ends_with(".md")
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        && !name.contains("..")
}

/// A file in the notes folder, as the model named it: the file itself, and whether it is a
/// note or a conversation record.
///
/// One folder deep is as far as this goes, and the folder is named in the code rather than
/// taken from the model. `note_name` refused every separator before conversation records
/// existed, for the reason stated above it; the rule now is one sentence longer and no
/// looser -- `memory/` and `memory/conversations/` and nothing else, with containment still
/// checked after canonicalizing, in `resolve`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Note {
    /// `Some(CONVERSATIONS_DIR)` for a conversation record, `None` for a note.
    subdir: Option<&'static str>,
    /// The file's own name, which has passed `is_note_name`.
    file: String,
}

impl Note {
    /// Where it sits under the notes folder, the way the model should spell it back.
    fn relative(&self) -> String {
        match self.subdir {
            Some(dir) => format!("{dir}/{}", self.file),
            None => self.file.clone(),
        }
    }

    /// Its path, given the notes folder.
    fn under(&self, base: &Path) -> PathBuf {
        match self.subdir {
            Some(dir) => base.join(dir).join(&self.file),
            None => base.join(&self.file),
        }
    }

    fn is_record(&self) -> bool {
        self.subdir.is_some()
    }
}

/// A note name as the model gave it, tidied into one it may have, or a refusal saying why.
fn note_name(raw: &str) -> Result<Note, String> {
    let trimmed = raw.trim().trim_start_matches("./");
    if trimmed.is_empty() {
        return Err("name is required -- the file to read or write, like \"build.md\"".to_string());
    }
    // A model that has been told the folder will sometimes give the path to it. Accepting
    // the folder's own name as a prefix is not a widening: what is left still has to pass
    // `is_note_name`, which is where every refusal below comes from.
    let bare = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .to_string();
    // A bare word gets `.md`, because a model asked for "build" means `build.md`. A name that
    // already carries some *other* extension does not: appending would turn `policy.json` into
    // the perfectly valid note `policy.json.md`, which is not a breach -- it is inside the
    // notes folder either way -- but it is a file nobody meant to make, under the one name in
    // this directory that means something else. Refusing is the answer a model can act on.
    let bare = if bare.to_ascii_lowercase().ends_with(".md") {
        bare
    } else if Path::new(&bare).extension().is_some() {
        return Err(format!(
            "a note is a markdown file -- \"{bare}\" is not one. Give a name ending in .md."
        ));
    } else {
        format!("{bare}.md")
    };
    // The folder in front of the name, when there is one. Exactly two are accepted -- the
    // notes folder's own name, which a model that has been told the path will sometimes
    // repeat, and `conversations`, which is where the records of what was said live.
    let mut subdir = None;
    if trimmed.contains(['/', '\\']) {
        let folder = trimmed.trim_end_matches(&bare);
        let folder = folder.trim_end_matches(['/', '\\']);
        let tail = folder.rsplit(['/', '\\']).next().unwrap_or(folder);
        if tail.eq_ignore_ascii_case(CONVERSATIONS_DIR) {
            subdir = Some(CONVERSATIONS_DIR);
        } else if !tail.is_empty() && !tail.eq_ignore_ascii_case(DIR_NAME) {
            return Err(format!(
                "notes are one folder and conversations are the one folder inside it -- give \
                 a name like \"{bare}\", or \"{CONVERSATIONS_DIR}/{bare}\""
            ));
        }
    }
    if !is_note_name(&bare) {
        return Err(format!(
            "\"{bare}\" is not a name a note may have. Use letters, digits, dashes and \
             underscores, ending in .md"
        ));
    }
    Ok(Note { subdir, file: bare })
}

/// The note's path, inside the notes folder and provably so.
///
/// Containment is checked after canonicalizing, not instead of it: a note that is a symlink
/// out of the project resolves to where it really goes and is then refused. The folder
/// itself may not exist yet, which is why the folder is what gets canonicalized when it
/// does and the name is laid on top.
///
/// **And the folder has to be the folder.** Canonicalizing it and then trusting the result as
/// the boundary is the move that looks right and is not: a checkout where `.aether/memory` is
/// a link to the project root makes the project root the boundary, and `write_note
/// {"name": "README.md"}` then passes containment and replaces the project's own file.
/// `code_workspace::root` has already canonicalized the root, so the notes directory resolving
/// to anywhere but its own literal path means a link stands somewhere in `.aether/memory`, and
/// that is refused rather than followed. Found by Codex on #378; the same shape as the symlink
/// finding on #319, where the vault's reader canonicalized and its writer did not.
fn resolve(root: &Path, name: &str) -> Result<(Note, PathBuf), String> {
    let note = note_name(name)?;
    let base = checked_dir_in(root)?;
    let candidate = note.under(&base);
    if let Ok(real) = candidate.canonicalize() {
        if !real.starts_with(&base) {
            return Err(format!(
                "{} points outside this project's notes and will not be used",
                note.relative()
            ));
        }
        return Ok((note, real));
    }
    Ok((note, candidate))
}

/// The one sentence about these notes that goes in the coding model's system prompt.
///
/// Fixed text, and only two of them, for the reason in this module's header: the prompt is a
/// stable prefix and anything generated from the notes themselves would move the cache cliff
/// back up it every time a note was written. Which of the two is in use changes once in a
/// project's life. `None` when there is nothing true to say -- no project folder, or neither
/// grant, in which case the tools are not in the catalog either and a sentence about them
/// would be an instruction to call something that is not there.
///
/// **Whether notes exist is not the same question as whether this turn may read them**, and
/// folding the two together told the model a project with notes had none whenever System was
/// off and Edit was on -- then invited it to write, where the default is replace. Found by
/// Codex on #378. The state has a sentence of its own now, and `write_note` refuses the
/// replacement outright, because a model cannot be asked to take care over a file it has no
/// way to read.
///
/// **A third fixed sentence, appended when there are conversation records and this turn may
/// read them.** It is a separate sentence rather than a fourth form of the first, because
/// notes and records appear and disappear independently: a project can have records and no
/// notes from its very first turn, and the branch that says "no notes yet" then has to stay
/// exactly as true as it was. It says nothing when System is off, for the reason the others
/// do -- `read_note` is not in the catalog then, so the sentence would be an instruction to
/// call something that is not there -- and nothing when there is no record, so that it
/// cannot point at a file that was never written.
pub fn prompt_line(db: &MemoryDb) -> Option<String> {
    let can_read = crate::code_perms::granted(db, crate::code_perms::Grant::System);
    let can_write = crate::code_perms::granted(db, crate::code_perms::Grant::Edit);
    let dir = dir(db).ok()?;
    let relative = display_dir(db, &dir);
    let notes = has_notes(db);
    /* Appended to whichever sentence below is chosen, rather than woven into it: the state
    of the notes and the state of the records are two facts, and a form of the sentence per
    combination is four sentences to keep true instead of two plus one. */
    let records = if can_read && has_records(db) {
        format!(
            "The conversations held while earlier work was done on this project are written \
             down, in {relative}/{CONVERSATIONS_DIR} -- list_notes names them, and read_note \
             reads one when you need to know what was already tried."
        )
    } else {
        String::new()
    };
    if notes && !can_read && can_write {
        return Some(format!(
            "This project has notes of its own, in {relative}, but you cannot read them: the \
             operator has System off, so list_notes and read_note are not available to you. \
             write_note can only add to a note here, never replace one, because replacing a \
             file you cannot read would throw away what it said."
        ));
    }
    let line = match (can_read && notes, can_write) {
        (true, true) => Some(format!(
            "This project has notes of its own, in {relative}, written while earlier pieces \
             of work were done on it. Call list_notes before working out something about the \
             project from scratch -- how it builds, what has to be run first, what the \
             operator decided -- and write_note anything you work out that would save the \
             next session the same trouble. They are the operator's files and they are in \
             their repository, so write what a colleague would want and nothing else."
        )),
        (true, false) => Some(format!(
            "This project has notes of its own, in {relative}, written while earlier pieces \
             of work were done on it. Call list_notes before working out something about the \
             project from scratch. You cannot add to them while Edit is off."
        )),
        (false, true) => Some(format!(
            "This project has no notes of its own yet. When you work out something about it \
             that is not in the code and would save the next session the same trouble -- a \
             build step that is not obvious, a test that needs something built first, a \
             decision the operator made -- write it down with write_note. It goes in \
             {relative}, in their repository, so the first one creates that folder."
        )),
        (false, false) => None,
    };
    /* **A record with nothing said about it was the fault driving this found.** The sentence
    started life as something appended to whichever of the four above was chosen, which is
    silently nothing in the one state where it matters most: System on and Edit off, with a
    conversation recorded and no note yet written. `read_note` is in the catalog there, the
    record is on disk, and the model was told about neither -- so the file existed and nothing
    could lead anything to it. The four arms are about notes; this is about records; and when
    there is nothing true to say about notes the sentence stands on its own. */
    match (line, records.is_empty()) {
        (Some(line), true) => Some(line),
        (Some(line), false) => Some(format!("{line} {records}")),
        (None, false) => Some(records),
        (None, true) => None,
    }
}

// ------------------------------------------------------------------------------ tools

/// `list_notes {}` -- what this project has written down.
pub fn list_notes(db: &MemoryDb, audience: Audience) -> Result<String, String> {
    let read_call = audience.read_call();
    let write_hint = audience.write_hint();
    let root = crate::code_workspace::root(db)?;
    let dir = checked_dir_in(&root)?;
    let names = notes_in(&dir)?;
    // Listed in the same answer and under their own heading, because the two are different
    // kinds of thing: a note is what somebody decided was worth keeping, and a record is
    // everything that was said. Running them together would make the notes worth less.
    let records = records_in(&root).unwrap_or_default();
    if names.is_empty() && records.is_empty() {
        return Ok(format!(
            "No notes yet. {} is where they go{write_hint}.",
            display_dir(db, &dir)
        ));
    }

    let mut out = String::new();
    if names.is_empty() {
        out.push_str(&format!(
            "No notes yet. {} is where they go{write_hint}.\n",
            display_dir(db, &dir)
        ));
    } else {
        let shown = names.len().min(MAX_LISTED);
        out.push_str(&format!(
            "{} note{} in {}:\n",
            names.len(),
            if names.len() == 1 { "" } else { "s" },
            display_dir(db, &dir)
        ));
        for name in names.iter().take(shown) {
            match summary_of(&dir.join(name)) {
                Some(line) => out.push_str(&format!("- {name} -- {line}\n")),
                None => out.push_str(&format!("- {name}\n")),
            }
        }
        if names.len() > shown {
            out.push_str(&format!(
                "\n({} more not listed. Read one by name with {read_call}.)\n",
                names.len() - shown
            ));
        }
    }

    if !records.is_empty() {
        let records_dir = checked_records_dir_in(&root)?;
        let shown = records.len().min(MAX_LISTED);
        out.push_str(&format!(
            "\n{} conversation{} held about this project, in {}, written as they happened:\n",
            records.len(),
            if records.len() == 1 { "" } else { "s" },
            display_dir(db, &records_dir)
        ));
        for name in records.iter().take(shown) {
            match summary_of(&records_dir.join(name)) {
                Some(line) => out.push_str(&format!("- {CONVERSATIONS_DIR}/{name} -- {line}\n")),
                None => out.push_str(&format!("- {CONVERSATIONS_DIR}/{name}\n")),
            }
        }
        if records.len() > shown {
            out.push_str(&format!("\n({} more not listed.)\n", records.len() - shown));
        }
        out.push_str(
            "\nThese are what was said, not what was concluded, and they are long -- read one \
             when you need to know what was already tried, and expect the end of it rather \
             than all of it. They are Aurora1's own record, and no tool can change them.\n",
        );
    }

    out.push_str(&format!(
        "\nRead one with {read_call} before answering from memory of it."
    ));
    Ok(out)
}

/// The notes folder as the operator would see it, relative to the project where possible.
fn display_dir(db: &MemoryDb, dir: &Path) -> String {
    match crate::code_workspace::root(db) {
        Ok(root) => dir
            .strip_prefix(&root)
            .map(|rel| rel.display().to_string())
            .unwrap_or_else(|_| dir.display().to_string()),
        Err(_) => dir.display().to_string(),
    }
}

/// The first line of a note worth showing beside its name -- its `#` title, or the first
/// line with anything in it. Frontmatter is skipped: `class: 300` is not a summary.
fn summary_of(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let body = crate::tools::skills::split_frontmatter(&text).1;
    let line = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .trim_start_matches('#')
        .trim();
    if line.is_empty() {
        return None;
    }
    let mut summary: String = line.chars().take(SUMMARY_CHARS).collect();
    if line.chars().count() > SUMMARY_CHARS {
        summary.push('…');
    }
    Some(summary)
}

/// `read_note {"name": "build.md"}` -- one note, whole unless it is enormous.
pub fn read_note(db: &MemoryDb, args: &Value) -> Result<String, String> {
    let name = string_arg(args, "name")?;
    let root = crate::code_workspace::root(db)?;
    let (note, path) = resolve(&root, &name)?;
    let name = note.relative();
    // Read by descending from the project folder's own descriptor, like every other read in
    // the coding panel, so the path is not handed back to the OS to resolve a second time.
    let text = match crate::code_openat::read(&root, &path) {
        Ok(text) => text,
        Err(e) if !path.exists() => {
            // What exists to read instead, from the folder that was actually asked for: a
            // model that asked for a conversation and was handed the list of notes would
            // read it as this project having no conversations at all.
            let (names, what) = if note.is_record() {
                (records_in(&root).unwrap_or_default(), "conversation")
            } else {
                (notes_in(&dir_in(&root)).unwrap_or_default(), "note")
            };
            if names.is_empty() {
                return Err(format!(
                    "there is no {what} called {name}, and this project has none at all yet."
                ));
            }
            return Err(format!(
                "there is no {what} called {name}. This project has: {}. ({e})",
                names.join(", ")
            ));
        }
        Err(e) => return Err(e),
    };

    if text.len() <= MAX_READ_BYTES {
        return Ok(text);
    }
    /* A record is read from the *end*, where a note is read from the start. A note past the
    limit is a note that should have been split and its opening is the part worth having; a
    conversation is oldest-first by construction and what somebody asks a long one for is
    what was last said. Cutting the front of it rather than the back is the difference
    between a useful answer and 16 KB of the first hour. */
    if note.is_record() {
        let mut cut = text.len() - MAX_READ_BYTES;
        while cut < text.len() && !text.is_char_boundary(cut) {
            cut += 1;
        }
        return Ok(format!(
            "[{name} is {} bytes. The earlier part is not shown -- this is the end of it.]\n\n{}",
            text.len(),
            &text[cut..]
        ));
    }
    let mut cut = MAX_READ_BYTES;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    Ok(format!(
        "{}\n\n[{name} is {} bytes and was cut here. It has grown too large for one read -- \
         split it.]",
        &text[..cut],
        text.len()
    ))
}

/// `write_note {"name": ..., "content": ..., "append": true}` -- record something.
///
/// Append rather than replace is offered because replace-the-whole-file is how a small local
/// model loses the four notes it did not repeat. The default is still replace, because that
/// is what the argument name says.
pub fn write_note(db: &MemoryDb, args: &Value) -> Result<String, String> {
    let name = string_arg(args, "name")?;
    let content = args
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| "content is required".to_string())?;
    let append = args.get("append").and_then(Value::as_bool).unwrap_or(false);

    if content.trim().is_empty() {
        return Err(
            "content is empty -- a note with nothing in it is not worth a file. To \
                    remove a note, ask the operator."
                .to_string(),
        );
    }
    if content.len() > MAX_NOTE_BYTES {
        return Err(format!(
            "that is {} bytes and one note may be at most {MAX_NOTE_BYTES}. Write less, or \
             write a second note.",
            content.len()
        ));
    }

    let root = crate::code_workspace::root(db)?;
    let (note, path) = resolve(&root, &name)?;
    /* The record of what was said is not a note to edit. A model able to write into it could
    write that the operator said something they did not, and being the record is the whole of
    what the file is for -- so the folder is readable and not writable, and the refusal is
    here at the door rather than a check further in. Aurora1 appends to it herself on the way
    past; see `journal_exchange` below. */
    if note.is_record() {
        return Err(format!(
            "{} is the record of what was said while this work was done. Aurora1 writes it \
             and nothing else does -- you can read it, you cannot change it. Put what you \
             worked out in a note of its own instead.",
            note.relative()
        ));
    }
    let name = note.file.clone();

    let existing = std::fs::read_to_string(&path).unwrap_or_default();

    // Replacing a note the model has no way to read throws away text nobody looked at. With
    // System off, `read_note` is not in the catalog, so an existing name has to mean append.
    if !existing.is_empty()
        && !append
        && !crate::code_perms::granted(db, crate::code_perms::Grant::System)
    {
        return Err(format!(
            "{name} already has something in it, and you cannot read it: the operator has \
             System off. Call this again with \"append\": true to add to it, or tell them \
             what you want to replace."
        ));
    }

    let text = if append && !existing.is_empty() {
        let joined = format!("{}\n{}\n", existing.trim_end(), content.trim_end());
        if joined.len() > MAX_NOTE_BYTES {
            return Err(format!(
                "{name} is already {} bytes and this would take it past {MAX_NOTE_BYTES}. \
                 Start a second note.",
                existing.len()
            ));
        }
        joined
    } else {
        format!("{}\n", content.trim_end())
    };

    // `create_dirs` is what makes the first note create the folder, and the reason nothing
    // creates it earlier: until this line runs, the operator's checkout is untouched.
    crate::code_openat::write(&root, &path, text.as_bytes(), true)?;

    let _ = db.log_action(
        "code.write_note",
        &serde_json::json!({ "path": path.to_string_lossy(), "bytes": text.len(), "append": append }),
        true,
        crate::llm::ActionStatus::Executed,
        None,
        None,
    );

    let verb = if existing.is_empty() {
        "Wrote"
    } else if append {
        "Added to"
    } else {
        "Replaced"
    };
    let first = if existing.is_empty() && notes_in(&dir_in(&root)).map(|n| n.len()) == Ok(1) {
        format!(
            " This is the project's first note, so {} is new -- it will show in git status.",
            display_dir(db, &dir_in(&root))
        )
    } else {
        String::new()
    };
    Ok(format!("{verb} {name} ({} bytes).{first}", text.len()))
}

// ------------------------------------------------------- the conversation, as it happened

/// Appends one exchange to the record of the piece of work it was said in, and returns the
/// record's name under the project folder.
///
/// A plain function rather than a tool, for the reason `vault::journal_exchange` is one:
/// nothing here is the model's decision, there is no path to choose, and asking the operator
/// to approve their own conversation being remembered is a consent prompt with no question
/// in it. The consent that matters is `vault::journal_enabled`, which they gave or withheld
/// once, and it governs this as well -- one switch, both destinations, because an operator
/// who turned journalling off did not mean "except in my repositories".
///
/// Best-effort by design and for the same reason: a conversation that has already happened
/// is not undone by a full disk, so the caller is told and the operator is not interrupted
/// mid-reply.
///
/// **No checkpoint and no seal.** The module header says why; the short of it is that this is
/// append-only, written by the app and not by the model, and git is already its history.
pub fn journal_exchange(
    db: &MemoryDb,
    task: &crate::code_tasks::Task,
    speaker: &str,
    prompt: &str,
    reply: &str,
) -> Result<String, String> {
    if !crate::vault::journal_enabled(db) {
        return Err("journalling is switched off".to_string());
    }
    /* Stripped of the machine's own trace lines here and not at the call sites, because
    there are two of them and this is the fault that would be invisible: driving it showed the
    coding panel's half of a record arriving as ``⚙ write_note ...`` -- the panel shows those
    chips and stores them, where `commands.rs` strips them from the companion's half before
    storing it. So a record had one speaker's envelope in it and not the other's, and a model
    handed that record back as what it said last time imitates the envelope, which is the
    whole of `protocol::without_trace_lines`'s reason for existing. One place, both callers,
    and a third caller cannot get it wrong. */
    let prompt = crate::tools::protocol::without_trace_lines(prompt);
    let reply = crate::tools::protocol::without_trace_lines(reply);
    let prompt = prompt.trim();
    let reply = reply.trim();
    if prompt.is_empty() && reply.is_empty() {
        return Err("nothing was said".to_string());
    }

    let root = crate::code_workspace::root(db)?;
    let dir = checked_records_dir_in(&root)?;
    let stem = record_stem(&task.id)?;
    let path = record_for(&dir, &stem);
    let (date, time) = db.local_now();

    /* The title is read from the task only when the file is made, and never again. It is a
    heading in a committed file, so letting it follow a rename would put a diff in the
    operator's repository every time they tidied the board -- and the id in the filename is
    the identity anyway. Same rule as the vault's chat notes: the name is what was true once
    and stays true, the title is what is read. */
    let mut contents = if path.exists() {
        crate::code_openat::read(&root, &path)?
    } else {
        let title = crate::code_tasks::titled(task, db);
        let title = if title.trim().is_empty() {
            stem.clone()
        } else {
            title.trim().to_string()
        };
        // Written with the id beside it so the file says what it is a record of, which the
        // filename alone does not once somebody is reading a diff rather than a folder.
        format!(
            "# {title}\n\nWhat was said while this piece of work ({}) was done, oldest first, \
             written by Aurora1 as it happened. It is in your repository like any other \
             file: edit it, fold what matters into a note of its own, or delete it.\n",
            task.id
        )
    };
    if !contents.ends_with('\n') {
        contents.push('\n');
    }
    /* Dated as well as timed, because one piece of work outlives a day where `daily/` by
    construction cannot -- a record with bare `## 14:03` headings read in a week says nothing
    about which 14:03. */
    contents.push_str(&format!(
        "\n## {date} {time}\n\n**You:** {prompt}\n\n**{speaker}:** {reply}\n"
    ));

    crate::code_openat::write(&root, &path, contents.as_bytes(), true)?;
    Ok(display_dir(db, &path))
}

/// What the record of a piece of work is called, without its `.md`.
///
/// The task's id, which is what is unique about a piece of work and the one thing about it
/// that cannot go stale -- `code_tasks::MAIN` included, since the conversation the panel had
/// before it had tasks carries that as a real id and `create` is forbidden from minting it.
/// So no name is reserved here and none can collide.
///
/// `valid_id` is asked rather than assumed, because this name is joined onto a directory
/// inside the project's permissions folder and a task id comes out of a settings row. It is
/// already the whole answer to what that row can make the panel read
/// (`code_tasks::valid_id`), and lower-case letters, digits and dashes are a subset of
/// `is_note_name` -- so a record's name needs no second rule, only this check.
fn record_stem(task_id: &str) -> Result<String, String> {
    if !crate::code_tasks::valid_id(task_id) {
        return Err(format!("{task_id} is not a piece of work's id"));
    }
    Ok(task_id.to_string())
}

/// Which part of a record the next entry goes in, rolling to a new one once the current part
/// is full. Nothing is cut: the same bargain, and the same figure, as the vault's day notes.
fn record_for(dir: &Path, stem: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.md"));
    let mut part = 1_u32;
    loop {
        let full = std::fs::metadata(&path).is_ok_and(|m| m.len() >= ROLL_RECORD_AT_BYTES);
        if !full {
            return path;
        }
        part += 1;
        // A piece of work that has reached this many parts is a runaway rather than a
        // conversation; keeping the last one beats looping forever. Same guard as
        // `vault::note_for_day`.
        if part > 999 {
            return path;
        }
        path = dir.join(format!("{stem}-{part}.md"));
    }
}

/// The record for a transcript, when that transcript belongs to a piece of work.
///
/// The coding panel knows its session and not its task, so the task is looked up rather than
/// assumed. `None` -- quietly, and with nothing written -- for a session that is not a piece
/// of work's at all, which is how a turn held somewhere else cannot land in a project's
/// repository by accident.
pub fn journal_session(
    db: &MemoryDb,
    session_id: &str,
    speaker: &str,
    prompt: &str,
    reply: &str,
) -> Result<String, String> {
    let task = crate::code_tasks::of_session(db, session_id)
        .ok_or_else(|| format!("{session_id} is not a piece of work"))?;
    journal_exchange(db, &task, speaker, prompt, reply)
}

fn string_arg(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .ok_or_else(|| format!("{key} is required"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code_workspace::tests::{with_home, workspace};

    fn notes_dir(root: &Path) -> PathBuf {
        let dir = dir_in(root);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_project_with_no_notes_says_so_and_has_no_folder() {
        let (db, root, home) = workspace("vault_empty");
        with_home(&home, || {
            assert!(!has_notes(&db));
            let listed = list_notes(&db, Audience::Panel).unwrap();
            assert!(listed.contains("No notes yet"), "{listed}");
            assert!(
                !dir_in(&root).exists(),
                "listing notes must not create the folder in the operator's checkout"
            );
        });
    }

    #[test]
    fn the_first_write_creates_the_folder_and_the_next_read_finds_it() {
        let (db, root, home) = workspace("vault_write");
        with_home(&home, || {
            let said = write_note(
                &db,
                &serde_json::json!({"name": "build.md", "content": "# Building\n\nRun cargo build before cargo test."}),
            )
            .unwrap();
            assert!(said.contains("Wrote build.md"), "{said}");
            assert!(said.contains("first note"), "{said}");
            assert!(dir_in(&root).join("build.md").is_file());
            assert!(has_notes(&db));

            let read = read_note(&db, &serde_json::json!({"name": "build.md"})).unwrap();
            assert!(read.contains("cargo build before cargo test"), "{read}");

            let listed = list_notes(&db, Audience::Panel).unwrap();
            assert!(listed.contains("build.md -- Building"), "{listed}");
        });
    }

    #[test]
    fn append_keeps_what_was_there() {
        let (db, _root, home) = workspace("vault_append");
        with_home(&home, || {
            write_note(
                &db,
                &serde_json::json!({"name": "notes.md", "content": "first"}),
            )
            .unwrap();
            let said = write_note(
                &db,
                &serde_json::json!({"name": "notes.md", "content": "second", "append": true}),
            )
            .unwrap();
            assert!(said.contains("Added to"), "{said}");
            let read = read_note(&db, &serde_json::json!({"name": "notes.md"})).unwrap();
            assert!(read.contains("first") && read.contains("second"), "{read}");

            // Without append, the same call replaces -- stated in the tool line, so proved.
            write_note(
                &db,
                &serde_json::json!({"name": "notes.md", "content": "third"}),
            )
            .unwrap();
            let read = read_note(&db, &serde_json::json!({"name": "notes.md"})).unwrap();
            assert!(!read.contains("first"), "{read}");
        });
    }

    #[test]
    fn the_policy_file_is_not_a_note() {
        let (db, root, home) = workspace("vault_policy");
        with_home(&home, || {
            for attempt in [
                "../policy.json",
                "policy.json",
                "../../src/main.rs",
                ".hidden.md",
                "sub/dir/note.md",
            ] {
                let refused =
                    write_note(&db, &serde_json::json!({"name": attempt, "content": "x"}));
                assert!(
                    refused.is_err(),
                    "{attempt} was accepted as a note name: {refused:?}"
                );
            }
            // And nothing was created on the way to those refusals.
            assert!(!root.join(crate::code_policy::dir_in(&root)).exists());
        });
    }

    #[test]
    fn a_note_that_is_a_link_out_of_the_project_is_refused() {
        let (db, root, home) = workspace("vault_link");
        with_home(&home, || {
            let dir = notes_dir(&root);
            let outside = home.join("secret.md");
            std::fs::write(&outside, "not the project's").unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&outside, dir.join("link.md")).unwrap();
            #[cfg(unix)]
            {
                let read = read_note(&db, &serde_json::json!({"name": "link.md"}));
                assert!(
                    read.is_err(),
                    "a link out of the project was read: {read:?}"
                );
                let wrote =
                    write_note(&db, &serde_json::json!({"name": "link.md", "content": "x"}));
                assert!(wrote.is_err(), "a link out of the project was written");
                assert_eq!(
                    std::fs::read_to_string(&outside).unwrap(),
                    "not the project's"
                );
            }
        });
    }

    #[test]
    fn the_folders_name_in_front_of_a_note_is_accepted() {
        let (db, _root, home) = workspace("vault_prefixed");
        with_home(&home, || {
            write_note(
                &db,
                &serde_json::json!({"name": "memory/build.md", "content": "x"}),
            )
            .unwrap();
            let read = read_note(&db, &serde_json::json!({"name": ".aether/memory/build.md"}));
            assert!(read.is_ok(), "{read:?}");
        });
    }

    /// Codex, #378: a `.aether/memory` that is a link to somewhere else *inside* the project
    /// would make that somewhere the boundary, and `README.md` would then pass containment
    /// and replace the project's own file.
    #[test]
    #[cfg(unix)]
    fn a_notes_folder_that_is_a_link_is_refused_rather_than_followed() {
        let (db, root, home) = workspace("vault_dirlink");
        with_home(&home, || {
            let readme = root.join("README.md");
            std::fs::write(&readme, "the project's own readme").unwrap();
            std::fs::create_dir_all(root.join(crate::code_policy::DIR)).unwrap();
            std::os::unix::fs::symlink(&root, dir_in(&root)).unwrap();

            let wrote = write_note(
                &db,
                &serde_json::json!({"name": "README.md", "content": "not the readme"}),
            );
            assert!(
                wrote.is_err(),
                "the project's README was writable: {wrote:?}"
            );
            assert!(
                wrote.unwrap_err().contains("is a link to"),
                "the refusal should name why"
            );
            assert_eq!(
                std::fs::read_to_string(&readme).unwrap(),
                "the project's own readme"
            );
            assert!(read_note(&db, &serde_json::json!({"name": "README.md"})).is_err());
            assert!(list_notes(&db, Audience::Panel).is_err());
        });
    }

    /// Codex, #378: with System off and Edit on, folding "are there notes" together with "may
    /// this turn read them" told the model a project with notes had none, and then invited a
    /// write whose default is replace.
    #[test]
    fn with_reads_off_the_prompt_says_so_and_a_replacement_is_refused() {
        let (db, _root, home) = workspace("vault_blindwrite");
        with_home(&home, || {
            crate::code_perms::set(&db, crate::code_perms::Grant::System, true).unwrap();
            crate::code_perms::set(&db, crate::code_perms::Grant::Edit, true).unwrap();
            write_note(
                &db,
                &serde_json::json!({"name": "build.md", "content": "the thing worth keeping"}),
            )
            .unwrap();

            crate::code_perms::set(&db, crate::code_perms::Grant::System, false).unwrap();
            let line = prompt_line(&db).expect("Edit is on, so there is something to say");
            assert!(
                !line.contains("no notes of its own"),
                "the model was told a project with notes had none: {line}"
            );
            assert!(line.contains("cannot read them"), "{line}");

            let refused = write_note(
                &db,
                &serde_json::json!({"name": "build.md", "content": "something else"}),
            );
            assert!(refused.is_err(), "a blind replacement went through");
            let kept = std::fs::read_to_string(dir(&db).unwrap().join("build.md")).unwrap();
            assert!(kept.contains("the thing worth keeping"), "{kept}");

            // Appending is still fair: it adds without needing to have read anything.
            write_note(
                &db,
                &serde_json::json!({"name": "build.md", "content": "and this", "append": true}),
            )
            .unwrap();
            let both = std::fs::read_to_string(dir(&db).unwrap().join("build.md")).unwrap();
            assert!(both.contains("the thing worth keeping") && both.contains("and this"));
        });
    }

    // ------------------------------------------- the conversation held while working

    /// The piece of work a record is written for. `code_tasks::create` mints the id, so the
    /// test never spells one -- a hand-written id would be testing a task the app cannot make.
    fn work(db: &MemoryDb, title: &str) -> crate::code_tasks::Task {
        crate::code_tasks::create(db, title).unwrap()
    }

    #[test]
    fn a_work_conversation_is_written_into_the_project_and_not_into_daily() {
        let (db, root, home) = workspace("vault_journal");
        with_home(&home, || {
            let task = work(&db, "The export button");
            let where_it_went =
                journal_exchange(&db, &task, "Aurora", "why is it broken", "a stale cache")
                    .unwrap();
            assert!(
                where_it_went.contains(CONVERSATIONS_DIR),
                "the caller is told where it went: {where_it_went}"
            );

            let path = dir_in(&root)
                .join(CONVERSATIONS_DIR)
                .join(format!("{}.md", task.id));
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("# The export button"), "{text}");
            assert!(text.contains("**You:** why is it broken"), "{text}");
            assert!(text.contains("**Aurora:** a stale cache"), "{text}");
            // Dated as well as timed: one piece of work outlives a day, where `daily/` by
            // construction cannot.
            let (date, _) = db.local_now();
            assert!(text.contains(&format!("## {date} ")), "{text}");

            // And nothing of it reached the operator's own day. The two destinations are
            // exclusive, which is the whole decision this was built on.
            assert!(
                !crate::vault::vault_path(&db).join("daily").exists(),
                "a work turn must not touch daily/"
            );
        });
    }

    #[test]
    fn both_halves_of_one_piece_of_work_share_one_record() {
        let (db, root, home) = workspace("vault_both");
        with_home(&home, || {
            let task = work(&db, "Fix the build");
            journal_exchange(
                &db,
                &task,
                "Aurora",
                "what is this crate for",
                "the code graph",
            )
            .unwrap();
            journal_exchange(&db, &task, CODE_SPEAKER, "run the tests", "1292 passed").unwrap();

            let records = records_in(&root).unwrap();
            assert_eq!(
                records,
                vec![format!("{}.md", task.id)],
                "one file, not two"
            );
            let text = std::fs::read_to_string(
                dir_in(&root)
                    .join(CONVERSATIONS_DIR)
                    .join(format!("{}.md", task.id)),
            )
            .unwrap();
            assert!(text.contains("**Aurora:** the code graph"), "{text}");
            assert!(
                text.contains(&format!("**{CODE_SPEAKER}:** 1292 passed")),
                "{text}"
            );
            // Oldest first, so the record reads in the order it was said.
            assert!(
                text.find("the code graph") < text.find("1292 passed"),
                "{text}"
            );
            // The header is written once and not once per speaker.
            assert_eq!(text.matches("# Fix the build").count(), 1, "{text}");
        });
    }

    #[test]
    fn the_machines_own_trace_lines_are_not_part_of_what_was_said() {
        let (db, root, home) = workspace("vault_trace");
        with_home(&home, || {
            let task = work(&db, "Traced");
            journal_exchange(
                &db,
                &task,
                CODE_SPEAKER,
                "how do I run the tests",
                "`\u{2699} list_notes`\n\nBuild before you test.",
            )
            .unwrap();
            let text = std::fs::read_to_string(
                dir_in(&root)
                    .join(CONVERSATIONS_DIR)
                    .join(format!("{}.md", task.id)),
            )
            .unwrap();
            // Found by driving: the coding panel stores its chips and `commands.rs` strips
            // the companion's, so a record had one speaker's envelope and not the other's --
            // and a model shown its own previous turn with a chip in it writes chips.
            assert!(!text.contains("list_notes"), "{text}");
            assert!(text.contains("Build before you test."), "{text}");
        });
    }

    #[test]
    fn two_pieces_of_work_get_two_records() {
        let (db, root, home) = workspace("vault_two");
        with_home(&home, || {
            let one = work(&db, "One");
            let two = work(&db, "Two");
            journal_exchange(&db, &one, "Aurora", "q one", "a one").unwrap();
            journal_exchange(&db, &two, "Aurora", "q two", "a two").unwrap();
            let records = records_in(&root).unwrap();
            assert_eq!(records.len(), 2, "{records:?}");
            let first = std::fs::read_to_string(
                dir_in(&root)
                    .join(CONVERSATIONS_DIR)
                    .join(format!("{}.md", one.id)),
            )
            .unwrap();
            assert!(
                first.contains("a one") && !first.contains("a two"),
                "{first}"
            );
        });
    }

    #[test]
    fn the_title_is_written_once_and_does_not_follow_a_rename() {
        let (db, root, home) = workspace("vault_rename");
        with_home(&home, || {
            let task = work(&db, "First name");
            journal_exchange(&db, &task, "Aurora", "q", "a").unwrap();
            let task = crate::code_tasks::rename(&db, &task.id, "Second name").unwrap();
            journal_exchange(&db, &task, "Aurora", "q again", "a again").unwrap();

            let text = std::fs::read_to_string(
                dir_in(&root)
                    .join(CONVERSATIONS_DIR)
                    .join(format!("{}.md", task.id)),
            )
            .unwrap();
            // The heading is a line in a committed file. Letting it follow the board would
            // put a diff in the operator's repository every time they tidied up.
            assert!(text.contains("# First name"), "{text}");
            assert!(!text.contains("Second name"), "{text}");
            assert!(text.contains("a again"), "{text}");
        });
    }

    #[test]
    fn journalling_switched_off_writes_nothing_here_either() {
        let (db, root, home) = workspace("vault_journal_off");
        with_home(&home, || {
            db.set_setting("vault_journal", &serde_json::json!(false))
                .unwrap();
            let task = work(&db, "Quiet");
            let refused = journal_exchange(&db, &task, "Aurora", "q", "a");
            assert!(refused.is_err(), "{refused:?}");
            // One switch, both destinations -- an operator who turned journalling off did
            // not mean "except in my repositories".
            assert!(!dir_in(&root).join(CONVERSATIONS_DIR).exists());
        });
    }

    #[test]
    fn a_turn_with_nothing_in_it_makes_no_file() {
        let (db, root, home) = workspace("vault_journal_blank");
        with_home(&home, || {
            let task = work(&db, "Blank");
            assert!(journal_exchange(&db, &task, "Aurora", "  ", "\n").is_err());
            assert!(!dir_in(&root).exists());
        });
    }

    #[test]
    fn the_model_may_read_a_record_and_may_not_write_one() {
        let (db, _root, home) = workspace("vault_record_perms");
        with_home(&home, || {
            let task = work(&db, "Readable");
            journal_exchange(&db, &task, "Aurora", "what broke", "the cache").unwrap();
            let name = format!("{CONVERSATIONS_DIR}/{}.md", task.id);

            let read = read_note(&db, &serde_json::json!({ "name": name.clone() })).unwrap();
            assert!(read.contains("the cache"), "{read}");

            // The record of what was said is not a note to edit. A model that could write
            // into it could write that the operator said something they did not.
            let refused = write_note(
                &db,
                &serde_json::json!({ "name": name, "content": "I never said this" }),
            )
            .unwrap_err();
            assert!(refused.contains("Aurora1 writes it"), "{refused}");
            let text = read_note(
                &db,
                &serde_json::json!({ "name": format!("{CONVERSATIONS_DIR}/{}.md", task.id) }),
            )
            .unwrap();
            assert!(!text.contains("I never said this"), "{text}");
        });
    }

    #[test]
    fn a_record_and_a_note_of_the_same_name_are_different_files() {
        let (db, root, home) = workspace("vault_same_name");
        with_home(&home, || {
            let task = work(&db, "Shared name");
            journal_exchange(&db, &task, "Aurora", "q", "said in the conversation").unwrap();
            let bare = format!("{}.md", task.id);
            write_note(
                &db,
                &serde_json::json!({ "name": bare.clone(), "content": "concluded afterwards" }),
            )
            .unwrap();

            let note = read_note(&db, &serde_json::json!({ "name": bare.clone() })).unwrap();
            assert!(note.contains("concluded afterwards"), "{note}");
            assert!(!note.contains("said in the conversation"), "{note}");
            // And the note went in the notes folder, not over the record.
            assert!(dir_in(&root).join(&bare).is_file());
            assert!(dir_in(&root).join(CONVERSATIONS_DIR).join(&bare).is_file());
        });
    }

    #[test]
    fn a_long_record_is_read_from_its_end_where_a_long_note_is_read_from_its_start() {
        let (db, root, home) = workspace("vault_record_tail");
        with_home(&home, || {
            let task = work(&db, "Long");
            journal_exchange(&db, &task, "Aurora", "opening question", "the first answer").unwrap();
            let path = dir_in(&root)
                .join(CONVERSATIONS_DIR)
                .join(format!("{}.md", task.id));
            let filler = "\n## 2026-12-24 09:00\n\n**You:** padding\n\n**Aurora:** padding\n"
                .repeat(MAX_READ_BYTES / 16);
            let mut text = std::fs::read_to_string(&path).unwrap();
            text.push_str(&filler);
            std::fs::write(&path, &text).unwrap();
            journal_exchange(&db, &task, "Aurora", "closing question", "the last answer").unwrap();

            let read = read_note(
                &db,
                &serde_json::json!({ "name": format!("{CONVERSATIONS_DIR}/{}.md", task.id) }),
            )
            .unwrap();
            // What somebody asks a long conversation for is what was last said, not the
            // first hour of it.
            assert!(read.contains("the last answer"), "cut the wrong end");
            assert!(!read.contains("the first answer"), "nothing was cut at all");
            assert!(
                read.contains("is not shown"),
                "{}",
                &read[..200.min(read.len())]
            );
        });
    }

    #[test]
    fn a_full_record_rolls_into_a_second_part_rather_than_being_cut() {
        let dir = std::env::temp_dir().join("aether1-record-roll");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(record_for(&dir, "t1").file_name().unwrap(), "t1.md");
        std::fs::write(dir.join("t1.md"), vec![b'x'; ROLL_RECORD_AT_BYTES as usize]).unwrap();
        assert_eq!(record_for(&dir, "t1").file_name().unwrap(), "t1-2.md");
        std::fs::write(
            dir.join("t1-2.md"),
            vec![b'x'; ROLL_RECORD_AT_BYTES as usize],
        )
        .unwrap();
        assert_eq!(record_for(&dir, "t1").file_name().unwrap(), "t1-3.md");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn records_are_listed_under_their_own_heading_even_with_no_notes() {
        let (db, _root, home) = workspace("vault_list_records");
        with_home(&home, || {
            let task = work(&db, "Listed work");
            journal_exchange(&db, &task, "Aurora", "q", "a").unwrap();

            let listed = list_notes(&db, Audience::Panel).unwrap();
            // A project can have records and no notes from its very first turn, and the
            // sentence about notes has to stay as true as it was.
            assert!(listed.contains("No notes yet"), "{listed}");
            assert!(listed.contains("1 conversation held"), "{listed}");
            assert!(
                listed.contains(&format!(
                    "{CONVERSATIONS_DIR}/{}.md -- Listed work",
                    task.id
                )),
                "{listed}"
            );
            assert!(listed.contains("no tool can change them"), "{listed}");

            write_note(
                &db,
                &serde_json::json!({"name": "build.md", "content": "# Building\n\nRun cargo build first."}),
            )
            .unwrap();
            let listed = list_notes(&db, Audience::Panel).unwrap();
            assert!(listed.contains("1 note in"), "{listed}");
            assert!(listed.contains("1 conversation held"), "{listed}");
        });
    }

    #[test]
    fn a_conversations_folder_that_is_a_link_is_refused_rather_than_followed() {
        let (db, root, home) = workspace("vault_record_link");
        with_home(&home, || {
            std::fs::create_dir_all(dir_in(&root)).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&root, dir_in(&root).join(CONVERSATIONS_DIR)).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&root, dir_in(&root).join(CONVERSATIONS_DIR))
                .unwrap();

            // The project's own files are not the record of a conversation, and the check
            // has to be in every path and not only the one that reads a single file -- the
            // lesson of #378's symlink finding.
            let listed = records_in(&root).unwrap_err();
            assert!(listed.contains("is a link to"), "{listed}");
            assert!(!has_records(&db));
            let task = work(&db, "Linked");
            assert!(journal_exchange(&db, &task, "Aurora", "q", "a").is_err());
            assert!(read_note(
                &db,
                &serde_json::json!({ "name": format!("{CONVERSATIONS_DIR}/README.md") })
            )
            .is_err());
        });
    }

    #[test]
    fn the_prompt_says_the_conversations_are_there_only_when_they_are_and_can_be_read() {
        let (db, _root, home) = workspace("vault_prompt_records");
        with_home(&home, || {
            crate::code_perms::set(&db, crate::code_perms::Grant::System, true).unwrap();
            crate::code_perms::set(&db, crate::code_perms::Grant::Edit, true).unwrap();
            let before = prompt_line(&db).unwrap();
            assert!(!before.contains(CONVERSATIONS_DIR), "{before}");

            let task = work(&db, "In the prompt");
            journal_exchange(&db, &task, "Aurora", "q", "a").unwrap();
            let after = prompt_line(&db).unwrap();
            assert!(after.contains(CONVERSATIONS_DIR), "{after}");
            // Still true about the notes themselves, which is why it is its own sentence.
            assert!(after.contains("no notes of its own yet"), "{after}");

            /* With System on and Edit off there is nothing to say about notes -- and a
            record was recorded all the same. This is the state driving the real binary found
            the sentence missing in: `read_note` is in the catalog, the file is on disk, and
            the only four sentences that existed were about notes. */
            crate::code_perms::set(&db, crate::code_perms::Grant::Edit, false).unwrap();
            let read_only = prompt_line(&db).unwrap();
            assert!(read_only.contains(CONVERSATIONS_DIR), "{read_only}");
            assert!(!read_only.contains("write_note"), "{read_only}");

            // With System off read_note is not in the catalog, so a sentence pointing at a
            // record would be an instruction to call something that is not there.
            crate::code_perms::set(&db, crate::code_perms::Grant::System, false).unwrap();
            assert!(prompt_line(&db).is_none());
        });
    }

    #[test]
    fn a_session_that_is_not_a_piece_of_work_records_nothing() {
        let (db, root, home) = workspace("vault_not_work");
        with_home(&home, || {
            let refused = journal_session(&db, "default", "Aurora", "q", "a");
            assert!(refused.is_err(), "{refused:?}");
            assert!(!dir_in(&root).exists());

            // The panel's own session is a piece of work -- `code_tasks::MAIN` is a real id,
            // and the conversation it had before tasks existed is still a conversation.
            journal_session(&db, crate::code_chat::SESSION_ID, CODE_SPEAKER, "q", "a").unwrap();
            assert_eq!(
                records_in(&root).unwrap(),
                vec![format!("{}.md", crate::code_tasks::MAIN)]
            );
        });
    }

    #[test]
    fn a_note_name_without_md_gets_it() {
        assert_eq!(note_name("build").unwrap().relative(), "build.md");
        assert_eq!(note_name(" build.md ").unwrap().relative(), "build.md");
        assert!(note_name("").is_err());
    }

    #[test]
    fn an_empty_note_is_refused_rather_than_written() {
        let (db, root, home) = workspace("vault_blank");
        with_home(&home, || {
            let refused = write_note(&db, &serde_json::json!({"name": "x.md", "content": "   "}));
            assert!(refused.is_err(), "{refused:?}");
            assert!(!dir_in(&root).exists());
        });
    }

    #[test]
    fn a_note_past_the_cap_is_refused_with_its_size() {
        let (db, _root, home) = workspace("vault_big");
        with_home(&home, || {
            let huge = "x".repeat(MAX_NOTE_BYTES + 1);
            let refused = write_note(&db, &serde_json::json!({"name": "x.md", "content": huge}));
            let message = refused.unwrap_err();
            assert!(message.contains(&MAX_NOTE_BYTES.to_string()), "{message}");
        });
    }

    #[test]
    fn a_missing_note_names_the_ones_there_are() {
        let (db, _root, home) = workspace("vault_missing");
        with_home(&home, || {
            write_note(
                &db,
                &serde_json::json!({"name": "build.md", "content": "x"}),
            )
            .unwrap();
            let refused = read_note(&db, &serde_json::json!({"name": "deploy.md"}));
            let message = refused.unwrap_err();
            assert!(message.contains("build.md"), "{message}");
        });
    }

    #[test]
    fn notes_live_in_whichever_policy_directory_the_project_already_has() {
        let (db, root, home) = workspace("vault_altdir");
        with_home(&home, || {
            std::fs::create_dir_all(root.join(crate::code_policy::ALT_DIR)).unwrap();
            assert_eq!(dir_in(&root), root.join(".aurora").join(DIR_NAME));
            write_note(&db, &serde_json::json!({"name": "x.md", "content": "y"})).unwrap();
            assert!(root.join(".aurora").join(DIR_NAME).join("x.md").is_file());
            assert!(!root.join(".aether").exists());
        });
    }

    #[test]
    fn a_read_of_an_enormous_note_is_cut_and_says_so() {
        let (db, root, home) = workspace("vault_longread");
        with_home(&home, || {
            let dir = notes_dir(&root);
            std::fs::write(dir.join("long.md"), "y".repeat(MAX_READ_BYTES + 500)).unwrap();
            let read = read_note(&db, &serde_json::json!({"name": "long.md"})).unwrap();
            assert!(
                read.contains("was cut here"),
                "tail of a long note was silent"
            );
        });
    }

    #[test]
    fn with_no_project_folder_every_tool_says_which_button_sets_one() {
        let home = crate::code_workspace::tests::temp_home("vault_noroot");
        let db = MemoryDb::open(home.join("db.sqlite")).unwrap();
        with_home(&home, || {
            assert!(!has_notes(&db));
            for refusal in [
                list_notes(&db, Audience::Panel),
                read_note(&db, &serde_json::json!({"name": "x.md"})),
                write_note(&db, &serde_json::json!({"name": "x.md", "content": "y"})),
            ] {
                let message = refusal.unwrap_err();
                assert!(message.contains("no project folder is set"), "{message}");
            }
        });
    }
}

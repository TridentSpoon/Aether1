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

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::llm::MemoryDb;

/// The notes folder, inside whichever policy directory the project already has.
pub const DIR_NAME: &str = "memory";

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

/// A note name as the model gave it, tidied into one it may have, or a refusal saying why.
fn note_name(raw: &str) -> Result<String, String> {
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
    if trimmed.contains(['/', '\\']) {
        let folder = trimmed.trim_end_matches(&bare);
        let folder = folder.trim_end_matches(['/', '\\']);
        let tail = folder.rsplit(['/', '\\']).next().unwrap_or(folder);
        if !tail.is_empty() && !tail.eq_ignore_ascii_case(DIR_NAME) {
            return Err(format!(
                "notes are one folder, not a tree -- give a name like \"{bare}\", with no \
                 path in front of it"
            ));
        }
    }
    if !is_note_name(&bare) {
        return Err(format!(
            "\"{bare}\" is not a name a note may have. Use letters, digits, dashes and \
             underscores, ending in .md"
        ));
    }
    Ok(bare)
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
fn resolve(root: &Path, name: &str) -> Result<PathBuf, String> {
    let name = note_name(name)?;
    let base = checked_dir_in(root)?;
    let candidate = base.join(&name);
    if let Ok(real) = candidate.canonicalize() {
        if !real.starts_with(&base) {
            return Err(format!(
                "{name} points outside this project's notes and will not be used"
            ));
        }
        return Ok(real);
    }
    Ok(candidate)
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
pub fn prompt_line(db: &MemoryDb) -> Option<String> {
    let can_read = crate::code_perms::granted(db, crate::code_perms::Grant::System);
    let can_write = crate::code_perms::granted(db, crate::code_perms::Grant::Edit);
    let dir = dir(db).ok()?;
    let relative = display_dir(db, &dir);
    let notes = has_notes(db);
    if notes && !can_read && can_write {
        return Some(format!(
            "This project has notes of its own, in {relative}, but you cannot read them: the \
             operator has System off, so list_notes and read_note are not available to you. \
             write_note can only add to a note here, never replace one, because replacing a \
             file you cannot read would throw away what it said."
        ));
    }
    match (can_read && notes, can_write) {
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
    }
}

// ------------------------------------------------------------------------------ tools

/// `list_notes {}` -- what this project has written down.
pub fn list_notes(db: &MemoryDb) -> Result<String, String> {
    let root = crate::code_workspace::root(db)?;
    let dir = checked_dir_in(&root)?;
    let names = notes_in(&dir)?;
    if names.is_empty() {
        return Ok(format!(
            "No notes yet. {} is where they go -- write_note puts one there.",
            display_dir(db, &dir)
        ));
    }

    let shown = names.len().min(MAX_LISTED);
    let mut out = format!(
        "{} note{} in {}:\n",
        names.len(),
        if names.len() == 1 { "" } else { "s" },
        display_dir(db, &dir)
    );
    for name in names.iter().take(shown) {
        match summary_of(&dir.join(name)) {
            Some(line) => out.push_str(&format!("- {name} -- {line}\n")),
            None => out.push_str(&format!("- {name}\n")),
        }
    }
    if names.len() > shown {
        out.push_str(&format!(
            "\n({} more not listed. Read one by name with read_note.)\n",
            names.len() - shown
        ));
    }
    out.push_str("\nRead one with read_note before answering from memory of it.");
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
    let path = resolve(&root, &name)?;
    let name = note_name(&name)?;
    // Read by descending from the project folder's own descriptor, like every other read in
    // the coding panel, so the path is not handed back to the OS to resolve a second time.
    let text = match crate::code_openat::read(&root, &path) {
        Ok(text) => text,
        Err(e) if !path.exists() => {
            let names = notes_in(&dir_in(&root)).unwrap_or_default();
            if names.is_empty() {
                return Err(format!(
                    "there is no note called {name}, and this project has none at all yet. \
                     write_note makes the first."
                ));
            }
            return Err(format!(
                "there is no note called {name}. This project has: {}. ({e})",
                names.join(", ")
            ));
        }
        Err(e) => return Err(e),
    };

    if text.len() <= MAX_READ_BYTES {
        return Ok(text);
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
    let path = resolve(&root, &name)?;
    let name = note_name(&name)?;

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
            let listed = list_notes(&db).unwrap();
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

            let listed = list_notes(&db).unwrap();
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
            assert!(list_notes(&db).is_err());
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

    #[test]
    fn a_note_name_without_md_gets_it() {
        assert_eq!(note_name("build").unwrap(), "build.md");
        assert_eq!(note_name(" build.md ").unwrap(), "build.md");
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
                list_notes(&db),
                read_note(&db, &serde_json::json!({"name": "x.md"})),
                write_note(&db, &serde_json::json!({"name": "x.md", "content": "y"})),
            ] {
                let message = refusal.unwrap_err();
                assert!(message.contains("no project folder is set"), "{message}");
            }
        });
    }
}

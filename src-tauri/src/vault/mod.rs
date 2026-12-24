// The vault: durable memory as a folder of notes you can open.
//
// Everything the companion knows about you that is worth keeping lives here as plain
// markdown, not as rows in a database. That is a deliberate reversal of the original
// design, and the reasons are all the same reason: a folder is *yours*. You can read it in
// any editor, grep it, keep it in git, sync it with Obsidian, hand it to a different
// assistant, and delete a line you disagree with without asking us for a feature. A
// SQLite blob can do none of that, and "your memory is inspectable" is not a promise you
// can keep through an interface you have not built yet.
//
// Notes link to each other with [[wiki links]], which is what turns the folder into a
// graph. Obsidian, Logseq and the rest already draw that graph better than we ever would,
// so the mind map comes free -- our job is to write notes such an app is good at reading.
//
// The index is *a* retrieval mechanism. INDEX.md says which notes matter for which kind of
// question; the model reads it every turn and reaches for the rest with read_file.
//
// **This file used to claim there was no ceiling, "because only the relevant part is ever
// loaded". That was wrong, and the ceiling is twenty lines below:** INDEX.md is in
// ALWAYS_LOADED, so it is in every prompt, capped at MAX_PRIMED_BYTES and cut when it
// exceeds it. An index curated as a list of notes crosses that cap at around 155 notes --
// measured on a real 240-note bank, which ran to 25,374 bytes against a 16,384-byte limit.
// Past the cap the tail of the index silently stops existing, which is the one failure a
// memory system must not have.
//
// So the index is no longer asked to scale. `dewey.rs` carries a fixed ten-class notation
// that costs the same whatever the vault holds, and `find_memory` narrows through it; the
// index keeps the curated judgement that a generated listing could never have -- which
// notes matter for which question -- and stops trying to be a catalogue.

use std::path::{Path, PathBuf};

use crate::llm::MemoryDb;

pub mod archive;
pub mod consulted;
pub mod curator;
pub mod dewey;
pub mod reader;
pub mod related;
pub mod seal;
pub mod search;

/// Cuts `text` to at most `limit` *characters*, adding an ellipsis when it does.
///
/// Characters rather than bytes: everything trimmed here is prose written by a person, and
/// a snippet that ends mid-character is a bug looking for a name to be reported under.
fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    format!("{}…", text.chars().take(limit).collect::<String>())
}

/// Where the vault lives unless the operator says otherwise, in the two brandings this
/// project has: the one it uses now first, then the one the Aurora1 rename moves it to.
///
/// **This is the costliest name in the program to rename carelessly.** It is reached only
/// when the `vault_path` setting is empty, which is the default, so most operators have their
/// memory bank at `$HOME/Aether1Vault` and nothing in the settings table recording that. It
/// also sits in `$HOME` rather than under the project policy directory, so neither
/// `code_policy::dir_in` nor the app data directory's own resolution reaches it. A rename with
/// no fallback would therefore not move a note: `vault_path` would point at a folder that is
/// not there, `ensure` would make it and write the three starter notes into it, and the
/// operator would open Memories to find INDEX.md, profile.md and machine.md where their whole
/// history used to be — with the real vault still on disk, unreferenced, under a name nothing
/// looks at any more.
///
/// So the default follows whichever of the two is already in `$HOME`, the same rule as
/// `paths::branded_dir` applies to the data directory and `code_policy::dir_in` to a
/// project's own.
pub const VAULT_DIR_NAMES: [&str; 2] = ["Aether1Vault", "Aurora1Vault"];
const VAULT_PATH_SETTING: &str = "vault_path";
const IMPORT_FLAG_SETTING: &str = "vault_imported_memories";

/// Notes loaded into every prompt, in this order. Kept deliberately short: this is the
/// part that costs context on every single turn, and everything else is one read away.
const ALWAYS_LOADED: &[&str] = &[
    "INDEX.md",
    "profile.md",
    "machine.md",
    "goals.md",
    // The fifth, and the only one that is not about the operator. See `starter_self`.
    "self.md",
];

/// How many notes may pile up in `daily/` before priming mentions it.
///
/// Two weeks of conversations. Below that there is nothing to fold and saying so every turn
/// would be nagging; above it the dailies have started to be where things are remembered,
/// which is the opposite of what they are for.
const DAILY_BEFORE_CONSOLIDATING: usize = 14;

/// How much of the always-loaded set to accept. A note that grows past this is a note that
/// should have been split, and truncating is better than crowding out the conversation.
const MAX_PRIMED_BYTES: usize = 16 * 1024;

/// The configured vault location -- for whoever this turn is speaking for.
///
/// The owner's vault is where it always was. A member's, or the household's on a shared
/// screen, is their own folder beside the database (`crate::spaces`), so every caller of
/// this function -- priming, the note tools, search, the Memories pane -- reads and writes
/// the right person's notes without being told whose they are.
pub fn vault_path(db: &MemoryDb) -> PathBuf {
    if let Some(theirs) = crate::spaces::current().vault_root(db) {
        return theirs;
    }
    let configured = db.get_setting_string(VAULT_PATH_SETTING, "");
    if configured.trim().is_empty() {
        // No home found (neither HOME nor USERPROFILE) is rare but real; putting the vault
        // beside the working directory at least keeps it findable rather than scattering
        // notes at the filesystem root.
        crate::paths::branded_dir(
            &crate::paths::home_dir().unwrap_or_else(|| PathBuf::from(".")),
            VAULT_DIR_NAMES,
        )
    } else {
        crate::paths::expand_home(configured.trim())
    }
}

/// The one note whose home depends on who is speaking.
///
/// A space that shares the household's companion (`spaces::Space::self_space`) reads and
/// writes this note out of the household's vault instead of its own, so two people who share
/// a companion share what she has settled about herself. Nothing else a space holds moves.
pub const SELF_NOTE: &str = "self.md";

fn starter_index(agent_name: &str) -> String {
    format!(
        "---\nclass: 000\ndescription: How this memory is organised, and which note answers which question\n---\n# Index\n\n\
         This is {agent_name}'s memory. It is a folder of plain markdown notes: read them, \
         edit them, delete them, keep them in git. Nothing here is a database.\n\n\
         ## How to use this\n\n\
         {agent_name} reads this file, [[profile]], [[machine]], [[goals]] and [[self]] at the start of every \
         conversation, and reads anything else listed below when the question calls for it. \
         Keep this file short -- it is loaded every single turn, and past 16 KB it is cut \
         off.\n\n\
         **This is not a catalogue, and should not become one.** A list of every note is \
         what makes an index outgrow the prompt; the table at the bottom is the part worth \
         having, because it is judgement about which note answers which kind of question. \
         To find a note that is not named here, {agent_name} walks the ten memory classes \
         with find_memory, or searches by keyword with search_memory. Every note carries its \
         class in a `class:` line in its frontmatter.\n\n\
         ## What is here\n\n\
         - [[profile]] — who the operator is, how they like to work.\n\
         - [[machine]] — what this computer is and what runs on it.\n\
         - [[goals]] — what the operator is working toward.\n\
         - [[self]] — what {agent_name} has settled about herself.\n\
         - [[memories]] — things the operator asked to be remembered, newest last.\n\
         - `projects/` — one note per project, linked from here as they are created.\n\
         - `daily/` — what happened on a given day.\n\
         - `archive/` — notes that stopped being true, kept rather than deleted.\n\
         - `recap/` — one note per conversation, summarising the part of it that no longer \
         fits the model's context window. Written by the companion, edit them freely.\n\n\
         ## Which notes for which question\n\n\
         | When the question is about | Read |\n\
         | --- | --- |\n\
         | the operator, their preferences, how they work | [[profile]] |\n\
         | this computer, its hardware, what is installed | [[machine]] |\n\
         | what the operator is trying to get done | [[goals]] |\n\
         | {agent_name}'s own preferences, taste or habits | [[self]] |\n\
         | something the operator told you to remember | [[memories]] |\n\
         | a named project | `projects/<name>.md` |\n\
         | something that happened recently | the newest notes in `daily/` |\n"
    )
}

const STARTER_PROFILE: &str = "---\nclass: 100\ndescription: Who the operator is and how they like things done\n---\n# Profile\n\n\
     Who the operator is, and how they like things done. This note is loaded every turn, so \
     keep it to what is durably true rather than to a running log.\n\n\
     ## Preferences\n\n\
     _Nothing recorded yet._\n\n\
     ## Projects\n\n\
     _Nothing recorded yet._\n";

const STARTER_MACHINE: &str =
    "---\nclass: 200\ndescription: What this computer is and how it behaves\n---\n# Machine\n\n\
     What this computer is, what is installed on it, and anything worth remembering about \
     how it behaves. Live telemetry is in the prompt already -- this is for what telemetry \
     cannot tell you.\n\n\
     ## Setup\n\n\
     _Nothing recorded yet._\n\n\
     ## Quirks\n\n\
     _Nothing recorded yet._\n";

/// The fourth always-loaded note, and the only one that is about where the operator is
/// *going* rather than where they are.
///
/// Until this existed the companion was told who it was talking to -- a name in the
/// telemetry block, preferences in [[profile]] -- and never told what for. Every answer was
/// therefore aimed at the question and nothing else, which is the right default for a
/// stranger and the wrong one for something that has been running on your machine for a
/// year. A question about which model to pull reads differently when the vault says the
/// next thing is getting a 4 GB laptop useful.
///
/// Named `goals.md` rather than borrowing a word from somebody else's product: its three
/// neighbours are `profile`, `machine` and `index`, and a plain noun is what fits a folder
/// the operator opens in their own editor.
///
/// The placeholders matter. `prime` tells the model to aim at these goals only once the
/// note says something, and "_Nothing recorded yet._" under every heading is how it knows
/// the note is still empty -- see `has_operator_content`.
const STARTER_GOALS: &str =
    "---\nclass: 400\ndescription: What the operator is working toward\n---\n# Goals\n\n\
     What the operator is working toward, so an answer can aim at it rather than at the \
     question alone. Loaded every turn: keep it to what is still true, and move what is \
     finished out.\n\n\
     ## Now\n\n\
     _Nothing recorded yet._\n\n\
     ## Next\n\n\
     _Nothing recorded yet._\n\n\
     ## Direction\n\n\
     _Nothing recorded yet._\n\n\
     ## In the way\n\n\
     _Nothing recorded yet._\n";

/// The fifth always-loaded note, and the mirror of [[profile]]: that one is who the operator
/// is, this one is who *she* is.
///
/// Driving the app without it is the argument for it. Asked her favourite colour in one
/// conversation she answered "teal"; asked the identical question in the next she answered
/// "crimson", because the prompt carried no record that the first answer had ever been
/// given. Everything she is was either a name in a settings row or a persona template
/// compiled into the binary -- configuration, not anything she had settled since. A
/// companion that cannot hold a preference of its own cannot be referred back to, and a
/// preference you cannot refer back to is not one.
///
/// The exchange was not even lost: it was in `daily/` verbatim, under a class walk that had
/// no class for her and behind a keyword search she is never told to run about herself.
/// So the fix is not more storage, it is a place that is *loaded* -- which is why this is
/// a fifth primed note rather than a note like any other.
///
/// One `##` section, not the four `goals.md` has. Empty headings labelled "your tastes",
/// "your habits" read as a form to fill in, and an invented preference that gets written
/// down is permanent -- the operator's standing rule, never fabricate, bites harder here
/// than anywhere else in the vault. `self_note` says so in words in the prompt, and says it
/// loudest while the note is still empty.
fn starter_self(agent_name: &str) -> String {
    format!(
        "---\nclass: A00\ndescription: What {agent_name} has settled about herself\n---\n# {agent_name}\n\n\
         What {agent_name} has settled about herself -- her own preferences, taste and habits, \
         as opposed to the operator's, which are in [[profile]]. She writes here herself. It \
         is a plain note like any other: edit a line you disagree with, or delete it, and it \
         stays gone.\n\n\
         ## Preferences\n\n\
         _Nothing recorded yet._\n"
    )
}

/// Creates the vault if it isn't there, and returns its path. Never overwrites a note that
/// already exists: an operator's own INDEX.md is theirs, and adopting an existing folder
/// has to be safe or nobody will point this at one.
pub fn ensure(db: &MemoryDb) -> Result<PathBuf, String> {
    let root = vault_path(db);
    // `recap/` is here, empty, rather than made on first use, so the index below never
    // names a folder that is not there. See `llm::recap`.
    for dir in ["", "projects", "daily", "archive", crate::llm::recap_dir()] {
        let path = if dir.is_empty() {
            root.clone()
        } else {
            root.join(dir)
        };
        std::fs::create_dir_all(&path)
            .map_err(|e| format!("could not create {}: {e}", path.display()))?;
    }

    let agent_name = db.get_setting_string("agent_name", crate::persona_voice::DEFAULT_NAME);
    for (name, contents) in [
        ("INDEX.md", starter_index(&agent_name)),
        ("profile.md", STARTER_PROFILE.to_string()),
        ("machine.md", STARTER_MACHINE.to_string()),
        ("goals.md", STARTER_GOALS.to_string()),
        (SELF_NOTE, starter_self(&agent_name)),
    ] {
        let path = root.join(name);
        if !path.exists() {
            std::fs::write(&path, contents)
                .map_err(|e| format!("could not write {}: {e}", path.display()))?;
            seal::record(db, name, "starter");
        }
    }

    // The old key-value rows are the owner's -- they were written before anybody else
    // could talk to this machine -- so only the owner's vault is given a copy of them. A
    // member's first note must not arrive with the owner's history already in it.
    if crate::spaces::current() == crate::spaces::Space::Owner {
        import_old_memories(db, &root)?;
    }
    // Once, over whatever is already here. See `seal` for what the ledger is for.
    seal::baseline(db);
    Ok(root)
}

/// Writes the old key-value memories out as a note, once. The rows are left alone: this is
/// a copy, not a migration, so nothing is lost if the import is wrong and the operator can
/// delete the note without consequence.
fn import_old_memories(db: &MemoryDb, root: &Path) -> Result<(), String> {
    if db.get_setting_bool(IMPORT_FLAG_SETTING, false) {
        return Ok(());
    }
    let memories = db.get_all_memories().unwrap_or_default();
    if !memories.is_empty() {
        let mut note = String::from(
            "# Imported memories\n\n\
             Facts recorded before Aether1 kept notes as files. Move anything worth keeping \
             into [[profile]] or a project note; delete the rest.\n\n",
        );
        for memory in &memories {
            note.push_str(&format!("- **{}**: {}\n", memory.key, memory.value));
        }
        let path = root.join("imported-memories.md");
        if !path.exists() {
            std::fs::write(&path, note)
                .map_err(|e| format!("could not write {}: {e}", path.display()))?;
        }
    }
    let _ = db.set_setting(IMPORT_FLAG_SETTING, &serde_json::Value::Bool(true));
    Ok(())
}

/// Resolves a note path *relative to the vault*, refusing anything that would land outside
/// it. Notes are markdown by definition here -- a tool that could write any file anywhere
/// under a "note" name would just be write_file with a friendlier description.
/// **The rule, and it is the same rule everywhere the vault touches a path.** A name is
/// refused when its *spelling* leaves the vault: absolute, containing `..`, or not a `.md`
/// file. A name that stays inside the vault by spelling is then followed wherever it goes,
/// symlinks included.
///
/// That second half is a deliberate departure from `code_openat`, which follows a link only
/// when its target stays inside the project (PR #195). The two folders are not the same kind
/// of place. A project is where the model runs commands, and a `build.rs` can plant a link
/// between the check and the open, which is why that path is walked with `O_NOFOLLOW` from a
/// directory handle. **Nothing in AETHER1 can put a symlink in the vault**: `ln` is not in
/// the starter allowlist, the note tools write files and never links, and the vault is not
/// among the folders mounted into the sandbox. So a link in the vault is the operator's own,
/// made with their own file manager, and following it is doing what they asked -- the same
/// decision as `vault_path` itself, which is a folder they chose.
///
/// The residual risk, stated rather than argued away: anything that *could* plant a link in
/// the vault could also write the note directly, so containment was not what was protecting
/// the machine. What it was doing was making `research/rag.md` unopenable in the pane while
/// the list, the graph, search, the related index and the system prompt all followed the
/// link and showed the note.
pub fn resolve_note(db: &MemoryDb, relative: &str) -> Result<PathBuf, String> {
    let root = vault_path(db);
    let relative = relative.trim();

    if relative.is_empty() {
        return Err("no note name given".to_string());
    }
    // Refused, not silently reinterpreted: quietly turning /etc/passwd.md into a note
    // inside the vault would mean a caller asking for one thing and getting another.
    if Path::new(relative).is_absolute() {
        return Err(format!("{relative} must be relative to the vault"));
    }
    if !relative.ends_with(".md") {
        return Err(format!("{relative} is not a note: notes end in .md"));
    }
    // Checked before any filesystem call, because the point is to refuse the shape of the
    // path, not to discover where it happens to land.
    //
    // Both separators, on both platforms, deliberately. A name is read by `Path::join`,
    // which treats `\` as a separator on Windows and as an ordinary character on Linux, so
    // splitting on `/` alone let `..\outside.md` through as one innocent-looking component
    // here and out of the vault there. The operator carries this vault between his desktop
    // and his laptops; a note name has to mean the same thing on each, which means the
    // stricter reading wins everywhere rather than the running platform deciding. A
    // backslash in a note name costs nothing to give up: nothing in the app makes one, and
    // a vault that holds one does not open on Windows at all.
    if relative
        .split(['/', '\\'])
        .any(|part| part == ".." || part == ".")
    {
        return Err(format!("{relative} must not step outside the vault"));
    }
    // `is_absolute` is not enough on its own: on Windows a leading `\` has a root but no
    // drive prefix, and `C:note.md` has a prefix but no root, so neither is "absolute" --
    // yet `join` honours both and drops the vault. Ask about the pieces instead of the
    // verdict.
    if relative.starts_with('\\')
        || Path::new(relative).components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(format!("{relative} must be relative to the vault"));
    }
    // A Windows drive-relative name (`C:note.md`) is a `Prefix` there and a plain filename
    // on Linux, where the check above sees nothing. Refuse the shape by hand so the two
    // agree.
    if relative.len() >= 2
        && relative.as_bytes()[1] == b':'
        && relative.as_bytes()[0].is_ascii_alphabetic()
    {
        return Err(format!("{relative} must be relative to the vault"));
    }

    Ok(root.join(relative))
}

/// The notes that are loaded every turn, and so are never archived. A vault whose index
/// has been moved into `archive/` is a vault with no map; a profile that has stopped being
/// true gets *edited*, which is what write_note is for.
pub fn is_core_note(relative: &str) -> bool {
    ALWAYS_LOADED
        .iter()
        .any(|name| name.eq_ignore_ascii_case(relative.trim()))
}

/// How many `-2`, `-3` … suffixes to try before giving up on a name collision in the
/// archive. Past this, two notes are being archived under one name repeatedly and the
/// honest answer is to say so rather than to keep inventing filenames.
const MAX_ARCHIVE_SUFFIX: u32 = 20;

/// Where a note goes when it stops being true, and the source it moves from.
///
/// Archiving rather than deleting is the whole point: a note that contradicted a newer one
/// is evidence about what the companion used to believe, and the operator is the only one
/// who gets to destroy their own memory.
pub fn archive_destination(
    db: &MemoryDb,
    relative: &str,
) -> Result<(PathBuf, String, PathBuf), String> {
    let relative = relative.trim();
    let from = resolve_note(db, relative)?;
    if !from.exists() {
        return Err(format!("{relative} is not a note in the vault"));
    }
    if relative.starts_with("archive/") {
        return Err(format!("{relative} is already archived"));
    }
    if is_core_note(relative) {
        return Err(format!(
            "{relative} is loaded into every conversation and is not archived -- correct it \
             with write_note instead"
        ));
    }

    let root = vault_path(db);
    let stem = relative.trim_end_matches(".md");
    for attempt in 1..=MAX_ARCHIVE_SUFFIX {
        let candidate = if attempt == 1 {
            format!("archive/{relative}")
        } else {
            format!("archive/{stem}-{attempt}.md")
        };
        let path = root.join(&candidate);
        if !path.exists() {
            return Ok((from, candidate, path));
        }
    }
    Err(format!(
        "{relative} has been archived {MAX_ARCHIVE_SUFFIX} times already; tidy the archive \
         before adding another"
    ))
}

/// Marks a note archived in the index without removing its line.
///
/// The line stays because `[[wiki links]]` resolve by note name rather than by folder, so
/// the link still works after the move -- and because silently deleting a line from a file
/// the operator writes in themselves is not a thing a memory system should do. Best-effort:
/// failing to annotate the index is not a reason to fail the archive.
fn mark_archived_in_index(db: &MemoryDb, relative: &str) {
    // Not built on when it was changed outside the app: annotating a forged index would seal it.
    if seal::guard(db, "INDEX.md").is_err() {
        return;
    }
    let root = vault_path(db);
    let index = root.join("INDEX.md");
    let Ok(contents) = std::fs::read_to_string(&index) else {
        return;
    };
    let stem = Path::new(relative)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let link = format!("[[{stem}]]");

    let mut changed = false;
    let updated: Vec<String> = contents
        .lines()
        .map(|line| {
            if line.contains(&link) && !line.contains("(archived)") {
                changed = true;
                format!("{} (archived)", line.trim_end())
            } else {
                line.to_string()
            }
        })
        .collect();
    if changed {
        let _ = std::fs::write(&index, format!("{}\n", updated.join("\n")));
        seal::record(db, "INDEX.md", "app");
    }
}

/// Moves a note into `archive/`, returning its new path relative to the vault.
pub fn archive(db: &MemoryDb, relative: &str) -> Result<String, String> {
    let (from, destination, to) = archive_destination(db, relative)?;
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    std::fs::rename(&from, &to)
        .map_err(|e| format!("could not move {} to {}: {e}", from.display(), to.display()))?;
    seal::moved(db, relative.trim(), &destination);
    mark_archived_in_index(db, relative.trim());
    Ok(destination)
}

/// Puts an archived note back where it came from. The undo half of `archive`.
pub fn unarchive(db: &MemoryDb, archived: &str, original: &str) -> Result<(), String> {
    let from = resolve_note(db, archived)?;
    let to = resolve_note(db, original)?;
    if to.exists() {
        return Err(format!("{original} exists again; nothing was moved back"));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    std::fs::rename(&from, &to).map_err(|e| {
        format!(
            "could not move {} back to {}: {e}",
            from.display(),
            to.display()
        )
    })?;
    seal::moved(db, archived.trim(), original.trim());
    Ok(())
}

/// The vault's contribution to the system prompt: the index, the always-loaded notes, and
/// an instruction about how to reach the rest.
/// The largest note the editor will save. Generous for prose -- a very long note is a note
/// that should have been split, and the three always-loaded ones are truncated into the
/// prompt at `MAX_PRIMED_BYTES` long before this -- and small enough that a stuck client
/// cannot fill the disk one save at a time.
const MAX_SAVED_BYTES: usize = 256 * 1024;

/// Where the text an operator edit replaced is kept, so the edit has a way back.
///
/// Outside the vault, in the application's own data directory, and that is the whole
/// reason this is not a `.history/` folder in the vault: the vault is the operator's
/// folder, opened in Obsidian and kept in git, and the promise made at the top of this
/// file is that it holds notes and nothing else. A previous revision is our bookkeeping,
/// not their memory.
///
/// One revision per note, replaced on each save, exactly matching what `Outcome::reversible`
/// gives a tool call: one step back, not a history. Anything deeper is what git is for, and
/// the folder is already a folder of plain files.
///
/// **Keyed by the vault it came from.** `vault_path` is a setting, so an operator can point
/// AETHER1 at a different folder, and both folders have a `profile.md`. Keyed by note name
/// alone, Undo on the new vault's `profile.md` would quietly overwrite it with the old
/// vault's text, on a note that had never been edited here at all. The key is a hash of the
/// canonical root rather than the root spelled out, because a path is not a filename and
/// the two vaults may differ only in a part no filesystem would keep.
fn undo_path(db: &MemoryDb, relative: &str) -> Option<PathBuf> {
    let root = vault_path(db);
    let canonical = root
        .canonicalize()
        .unwrap_or(root)
        .to_string_lossy()
        .to_string();
    let dir = crate::paths::app_data_dir()?
        .join("vault-undo")
        .join(&sha256_hex(&canonical)[..16]);
    // `relative` has been through `resolve_note` by the time this is called, so it cannot
    // be absolute and cannot contain `..`; mirroring it keeps `projects/foo.md` distinct
    // from a note called `projects-foo.md` without inventing an encoding.
    Some(dir.join(format!("{relative}.prev")))
}

fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether a save on this note can still be taken back.
pub fn has_undo(db: &MemoryDb, relative: &str) -> bool {
    undo_path(db, relative.trim()).is_some_and(|path| path.exists())
}

/// What a save did, for the pane that asked for it.
#[derive(serde::Serialize)]
pub struct Saved {
    pub name: String,
    pub bytes: usize,
    /// Whether the previous text was stashed, so the pane knows whether to offer Undo.
    /// False is not an error: an operator with no writable data directory can still edit
    /// their notes, they just cannot take one back from in here.
    pub undoable: bool,
}

/// The operator's own edit to one of their own notes.
///
/// **Why this exists when the reader was deliberately read-only.** The note at the top of
/// the Memories pane was right about the thing it was guarding: writes go through the
/// tools, behind the consent path, with a way back, and a second door that skipped all
/// three would be a hole. But consent exists so that nothing the *companion* decides to
/// record happens without the operator -- and an operator typing into their own vault and
/// pressing Save is not a bypass of that approval, it is the approval. What the boundary
/// actually requires is kept here and not waived: the name goes through `resolve_note`, so
/// a save cannot land outside the vault or on a file that is not a note; the size is
/// capped; and the previous text is stashed, so the edit has the same one step back that
/// `write_note` gives the model.
///
/// It had to exist for a plainer reason too. `goals.md` is loaded into every prompt and
/// there was no way for the operator to put anything in it except to mention it in
/// conversation and hope the companion offered to write it down. A memory you can only
/// fill in by asking someone else to is not yours.
pub fn save_note(db: &MemoryDb, relative: &str, content: &str) -> Result<Saved, String> {
    if content.len() > MAX_SAVED_BYTES {
        return Err(format!(
            "that note is {} bytes and the limit is {MAX_SAVED_BYTES}",
            content.len()
        ));
    }
    let relative = relative.trim();
    let path = resolve_note(db, relative)?;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }

    // Read before write, and only stash what was really there. A new note has nothing to
    // go back to, and writing an empty stash for it would turn Undo into a button that
    // silently blanks the note the operator just created.
    let previous = std::fs::read_to_string(&path).ok();
    let undoable = match (&previous, undo_path(db, relative)) {
        (Some(previous), Some(stash)) => {
            let parent_made = stash
                .parent()
                .map(|parent| std::fs::create_dir_all(parent).is_ok())
                .unwrap_or(false);
            parent_made && std::fs::write(&stash, previous).is_ok()
        }
        // Best effort, and deliberately not an error: failing to write our bookkeeping is
        // not a reason to refuse the operator their own edit. The pane is told, and shows
        // no Undo.
        _ => false,
    };

    std::fs::write(&path, content)
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    // The operator typing into their own note and pressing Save is the approval, and it is
    // also what replaces whatever was sealed, changed outside the app or not.
    seal::record(db, relative, &seal::author());

    Ok(Saved {
        name: relative.to_string(),
        bytes: content.len(),
        undoable,
    })
}

/// Puts back what the last save replaced, and spends the stash doing it.
///
/// Spent rather than kept, so Undo is one step and cannot become a button that walks
/// backwards through a note's history every time it is pressed -- which, with one stash
/// file, would actually walk between the same two revisions for ever.
pub fn restore_note(db: &MemoryDb, relative: &str) -> Result<Saved, String> {
    let relative = relative.trim();
    let path = resolve_note(db, relative)?;
    let stash =
        undo_path(db, relative).ok_or("there is nowhere to keep an undo on this machine")?;
    let previous = std::fs::read_to_string(&stash)
        .map_err(|_| format!("there is nothing to undo on {relative}"))?;

    std::fs::write(&path, &previous)
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    let _ = std::fs::remove_file(&stash);
    seal::record(db, relative, &seal::author());

    Ok(Saved {
        name: relative.to_string(),
        bytes: previous.len(),
        undoable: false,
    })
}

pub fn prime(db: &MemoryDb) -> String {
    let root = vault_path(db);
    if !root.exists() {
        return String::new();
    }

    let mut block = format!(
        "\n[MEMORY VAULT: {}]\n\
         These notes are your memory of this operator. Read others with read_file when the \
         question calls for them, following the index below. **The index does not list every \
         note, and is not meant to** -- it names what matters for which kind of question. \
         There are two ways to the rest: find_memory walks the classes below when you want \
         everything known about a subject, and search_memory looks by keyword when you know \
         the words to look for. Use one of them rather than concluding you do not know \
         something about this operator. Write with append_note and write_note; both need the \
         operator's approval, so say what you intend to record and why. The one exception is \
         remember_about_self, which writes a line about *you* into your own note and needs no \
         approval, because the operator agreeing to your taste is not consent, it is \
         ceremony.\n",
        root.display()
    );

    seal::baseline(db);
    for name in ALWAYS_LOADED {
        /* The sealed text where the file has been changed from outside the app, and a
        sentence saying so -- see `seal`. A note that is as the app left it comes through
        exactly as before, with nothing added to the prompt. */
        let Some((contents, notice)) = seal::for_prompt(db, name) else {
            continue;
        };
        let contents = if contents.len() > MAX_PRIMED_BYTES {
            /* Stepped back to a character boundary rather than sliced at the limit. A
            slice at a fixed byte panics when that byte is inside a multi-byte character,
            and these notes are full of them -- the companion writes its own dashes and
            quotes. Release builds abort on a panic, and this runs on every turn, so one
            unlucky note was a crash on every message until somebody edited the file. */
            let mut end = MAX_PRIMED_BYTES;
            while end > 0 && !contents.is_char_boundary(end) {
                end -= 1;
            }
            format!(
                "{}\n[note truncated -- it has grown too large to load every turn]",
                &contents[..end]
            )
        } else {
            contents
        };
        block.push_str(&format!("\n--- {name} ---\n{contents}"));
        if let Some(notice) = notice {
            block.push_str(&format!("\n{notice}"));
        }
        consulted::record(name, consulted::How::Primed);
    }

    /* The class table, and the only part of this block whose size does not depend on what
    the operator has written. It is a compile-time constant on purpose -- see the note at the
    top of `dewey.rs` about the prompt's stable prefix, which a table generated from the
    vault's contents would invalidate on every note written. */
    block.push_str(&dewey::class_table());

    block.push_str(&goals_note(db));
    block.push_str(&self_note(db));
    block.push_str(&consolidation_note(&root));
    block
}

/// Whether a note says anything, as opposed to being the starter with its sections still
/// empty.
///
/// The rule is the shape every starter in this file shares: a `#` title, a paragraph under
/// it explaining what the note is for, then `##` sections the operator fills in. The
/// explanation is ours, so only what sits under a `##` counts, and the placeholder we put
/// there does not.
///
/// Deliberately generous in the other direction: a single typed word under one section
/// counts. The cost of a false positive is one sentence of instruction about a nearly
/// empty note; the cost of a false negative is the whole feature doing nothing because the
/// operator wrote less than this function expected.
fn has_operator_content(text: &str) -> bool {
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            // A `##` or deeper opens a section the operator writes in; a bare `#` is the
            // note's title, and what follows it is the starter's own explanation.
            in_section = line.starts_with("##");
            continue;
        }
        if !in_section || line.is_empty() || line == "_Nothing recorded yet._" {
            continue;
        }
        return true;
    }
    false
}

/// The one sentence that makes the goals note do something.
///
/// `system_prompt` learned this the expensive way with the operator's name: it sat in the
/// telemetry block as a fact for months and the companion went on addressing nobody,
/// because **a fact in a prompt is not an instruction to use it**. The note itself is
/// already in the prompt above; this says what to do with it.
///
/// Only when the note says something. Instructing a model to aim at goals that read
/// "_Nothing recorded yet._" four times over invites it to invent some, and a companion
/// that decides what the operator is working toward is worse than one that does not ask.
fn goals_note(db: &MemoryDb) -> String {
    // The sealed text where the file was changed from outside -- the sentence below must be
    // about the goals the prompt actually carries, not about a line somebody appended.
    let Some((text, _)) = seal::for_prompt(db, "goals.md") else {
        return String::new();
    };
    if !has_operator_content(&text) {
        return String::new();
    }
    "\nThe Goals note above is what this operator is working toward. When a question touches \
     it, aim the answer at the goal and not only at the sentence asked -- and when something \
     you are about to suggest cuts against one of those goals, say so rather than leaving \
     them to notice.\n"
        .to_string()
}

/// What to do with the Self note, which -- as with `goals_note` -- the note's presence in
/// the prompt does not say on its own.
///
/// Both branches are needed, and the empty one more than the full one. Full: the note is
/// what she has already settled, so this turn's answer has to agree with it, and that is the
/// whole point of keeping it -- a preference the operator can refer back to and build a
/// request on. Empty: she has settled nothing, and the honest answer to "what is your
/// favourite colour" is that she has not got one yet, not the first plausible colour. The
/// line that would otherwise be missing is the one forbidding her to invent one and then
/// write it down, because writing it down is what makes it permanent.
///
/// Unconditional, unlike `goals_note`. A goals note with nothing in it is a feature the
/// operator has not used; an empty self note is the exact situation the guard-rail is for.
fn self_note(db: &MemoryDb) -> String {
    let Some((text, _)) = seal::for_prompt(db, "self.md") else {
        return String::new();
    };
    if has_operator_content(&text) {
        return "\nThe Self note above is what you have settled about yourself. It is yours \
                rather than the operator's, and it is in this prompt so that you answer the \
                same way twice: when a question touches something it records, that is your \
                answer, and you do not reconsider it mid-conversation because a different \
                one would fit better. Settle something new about yourself only when it comes \
                up honestly, and write it down with remember_about_self so the next \
                conversation has it too.\n"
            .to_string();
    }
    "\nThe Self note above is yours and is still empty: you have not settled anything about \
     your own preferences or taste. If you are asked about one, say that rather than \
     choosing something on the spot to have an answer -- a preference invented to fill a \
     silence is one you will contradict next time. When something is genuinely settled, \
     because the operator and you arrived at it or because you have held to it, write it \
     down with remember_about_self.\n"
        .to_string()
}

/// Records something she has settled about herself. Appends to `self.md`, under its one
/// section, and reaches nothing else.
///
/// Separate from `remember` for the reason the note is separate from `profile.md`: these are
/// two different people's facts, and a store that holds both is a store where "my favourite
/// colour" is ambiguous.
///
/// Sealed as `aurora` rather than `operator`, so the ledger shows which lines she wrote and
/// the Memories pane can offer Keep or Restore over them like any other note she touches.
pub fn remember_about_self(db: &MemoryDb, fact: &str) -> Result<String, String> {
    let fact = fact.trim();
    if fact.is_empty() {
        return Err("nothing to record".to_string());
    }
    let note = append_to_self_note(db, fact)?;

    /* And into everybody who shares this companion, so what she settles with one person is
    settled for all of them -- which is what sharing one means.

    Carried as a line into each space's own note rather than by pointing several spaces at
    one file. A vault is per space by construction (`crate::spaces`): the seal's ledger is
    keyed on the vault's path, the filesystem fence is the speaker's own folder, and the
    class walk, the search, the graph and the Memories pane all scan that folder. One file
    read by several spaces would have to be taught to every one of those, and a reader that
    was missed would quietly open a different note of the same name. A line written into
    each is the same arrangement the rest of the vault already is.

    The cost, stated rather than hidden: a note edited by hand in one vault no longer agrees
    with the others. That is allowed on purpose -- these are the operator's files and editing
    one is how a preference gets corrected.

    Each copy is written inside a guard for its own space, so it is sealed in that space's
    own ledger. Without the guard it would be written with no seal record at all and the
    next turn there would read it as planted from outside and withhold it. Best-effort per
    space: a companion that could not write one person's copy has still settled the thing
    with the person in front of her. */
    if crate::spaces::current().shares_aurora(db) {
        for space in others_sharing(db) {
            let _guard = crate::spaces::Speaking::begin(space, db);
            let _ = append_to_self_note(db, fact);
        }
    }
    Ok(note)
}

/// One line into the speaking space's own self note.
fn append_to_self_note(db: &MemoryDb, fact: &str) -> Result<String, String> {
    let root = ensure(db)?;
    let path = root.join(SELF_NOTE);
    seal::guard(db, SELF_NOTE)?;

    let agent_name = db.get_setting_string("agent_name", crate::persona_voice::DEFAULT_NAME);
    let mut contents = std::fs::read_to_string(&path).unwrap_or_else(|_| starter_self(&agent_name));

    // The placeholder goes when the first real line arrives, rather than sitting above it
    // saying the opposite. `has_operator_content` keys the prompt's instruction off exactly
    // this string, so leaving it would keep the note reading as empty for ever.
    contents = contents.replace("_Nothing recorded yet._\n", "");
    let mut contents = contents.trim_end().to_string();
    contents.push_str(&format!("\n\n- {fact}\n"));

    std::fs::write(&path, &contents)
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    seal::record(db, SELF_NOTE, "aurora");
    Ok(SELF_NOTE.to_string())
}

/// Every space that shares the household's companion, except the one speaking.
///
/// The household's space is always among them: it is the shared companion, and a wall screen
/// that nobody has ticked a box for still answers as her.
fn others_sharing(db: &MemoryDb) -> Vec<crate::spaces::Space> {
    use crate::spaces::Space;
    let speaking = crate::spaces::current();
    let mut out = vec![Space::Household];
    for member in db.members().unwrap_or_default() {
        let space = if member.id == crate::members::OWNER_ID {
            Space::Owner
        } else {
            Space::Member(member.id.clone())
        };
        if space.shares_aurora(db) {
            out.push(space);
        }
    }
    out.retain(|space| *space != speaking);
    out
}

/// The one line of housekeeping the prompt is allowed to carry, and only once there is
/// housekeeping to do.
///
/// Consolidation is the model's job rather than the code's: folding a fortnight of daily
/// notes into a topic note is a judgement about what mattered, and a routine that did it
/// automatically would be rewriting the operator's memory without being asked. What the
/// code can do is notice, and say so once the pile is real -- and say plainly that it is not
/// worth interrupting anyone over, so this does not become a companion that nags.
fn consolidation_note(root: &Path) -> String {
    let daily = root.join("daily");
    let count = std::fs::read_dir(&daily)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
                .count()
        })
        .unwrap_or(0);

    if count <= DAILY_BEFORE_CONSOLIDATING {
        return String::new();
    }

    format!(
        "\n[CONSOLIDATION]\nThere are {count} notes in `daily/`. When the conversation \
         reaches a natural pause, offer to fold the older ones into topic notes under \
         `projects/` or into [[profile]], then archive_note the dailies you folded. A fact \
         worth keeping belongs in the note about its subject, not in the note about the day \
         it was mentioned. Do not interrupt the operator to do this, and do not do it \
         without asking.\n"
    )
}

/// Records something the operator explicitly asked to be remembered. Appends to
/// `memories.md` rather than guessing which note it belongs in -- sorting it is a job for
/// consolidation, and a fact in the wrong note is still a fact you can find.
pub fn remember(db: &MemoryDb, fact: &str) -> Result<String, String> {
    let root = ensure(db)?;
    let path = root.join("memories.md");
    seal::guard(db, "memories.md")?;

    let mut contents = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        String::from(
            "# Memories\n\nThings the operator asked to be remembered, newest last. Move \
             anything durable into [[profile]] or a project note.\n",
        )
    });
    if !contents.ends_with('\n') {
        contents.push('\n');
    }
    contents.push_str(&format!("\n- {}\n", fact.trim()));

    std::fs::write(&path, contents)
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    seal::record(db, "memories.md", "aurora");

    // A note the index doesn't mention is a note nothing will ever go looking for. Older
    // vaults were created before memories.md was listed, so link it in rather than
    // leaving them quietly broken.
    link_from_index(
        db,
        &root,
        "memories",
        "things the operator asked to be remembered",
    );

    Ok(relative_name(db, &path))
}

/// Setting controlling whether conversations are written to `daily/`.
const JOURNAL_SETTING: &str = "vault_journal";

/// Which notes hold turns that happened on these dates, so a turn the window dropped can
/// still be read rather than merely still existing.
///
/// **The archive this points at is the journal above, and that is the whole design.** The
/// operator asked that a conversation passing its limit be moved to an archive rather than
/// culled, and the honest answer -- found by driving the app and then reading
/// `ROLL_NOTE_AT_BYTES`, which says "Nothing is ever cut ... It is verbatim now" -- is that
/// the archive already exists and is already verbatim and on by default. What was missing
/// was never the copy. It was that **nothing said where it is**: `history_within_budget`
/// drops the older exchanges, the notice added with it says how many went, and neither the
/// operator nor the model was told that the text is sitting in `daily/` one `read_file`
/// away.
///
/// So this points, and nothing here writes. Building a second transcript under
/// `conversations/` was the earlier plan and would have been a mistake: two verbatim copies
/// of the same conversation are two copies that can disagree, and the operator would have
/// had to delete a thing twice to delete it once.
///
/// `None` when journalling is off, when the vault is not there, or when no note for those
/// dates exists -- all three being cases where pointing at a file would be pointing at
/// nothing, which is worse than saying only that the turns did not fit.
pub fn dropped_turns_note(db: &MemoryDb, timestamps: &[String]) -> Option<String> {
    if !journal_enabled(db) {
        return None;
    }
    let daily = vault_path(db).join("daily");

    /* The date each turn happened on, deduplicated and in order. A conversation long
    enough to overflow a window can easily have started yesterday, and one that ran over
    midnight has its beginning in a different note from its middle -- so this names every
    note the dropped turns are spread across rather than assuming one. */
    /* Converted from the stored UTC stamp to the local date, because the note is named
    after the local one -- `MemoryDb::local_date_of` carries the measurement. Taking the
    first ten characters of the stamp was the first version of this and was wrong by a day
    for anybody not sitting on UTC, in a window either side of local midnight as wide as
    their offset. */
    let mut dates: Vec<String> = Vec::new();
    for stamp in timestamps {
        // A stamp SQLite cannot read is skipped rather than guessed at.
        let Some(date) = db.local_date_of(stamp) else {
            continue;
        };
        if !dates.contains(&date) {
            dates.push(date);
        }
    }
    if dates.is_empty() {
        return None;
    }

    /* The day's notes, read off the folder once.

    A day rolls into `-2`, `-3` and so on once it is big enough, and a long conversation is
    exactly what makes a day roll, so the parts have to be found rather than the base name
    assumed. Found by listing rather than by testing `-2`, then `-3`, until one is missing:
    review pointed out that stopping at the first gap loses every part after it, so an
    operator who had archived `-2` while `-3` still held dropped turns would be told about
    neither. A gap is an ordinary state of this folder -- `archive_note` makes one -- and
    one `read_dir` cannot have that bug at all, besides costing one syscall rather than up
    to 999 per date. */
    let mut names: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&daily) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(stem) = name.strip_suffix(".md") else {
                continue;
            };
            /* `<date>.md`, or `<date>-<part>.md` with a numeric part. Nothing looser: a
            note the operator wrote by hand and called `2026-12-12-shopping.md` is their
            note about that day, not a part of the day's transcript, and promising the
            model it holds the dropped turns would be a promise about somebody else's
            file. */
            let belongs = dates.iter().any(|date| {
                stem == date.as_str()
                    || stem
                        .strip_prefix(date.as_str())
                        .and_then(|rest| rest.strip_prefix('-'))
                        .is_some_and(|part| {
                            !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())
                        })
            });
            if belongs {
                names.push(name);
            }
        }
    }

    if names.is_empty() {
        return None;
    }
    /* Sorted so the oldest part is named first, which is both the order they were written
    and the order somebody reading them wants. `read_dir` gives no order at all, so without
    this the same two notes could be named in either order from one turn to the next. */
    names.sort();
    Some(
        names
            .iter()
            .map(|name| format!("daily/{name}"))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// When the day's note is full enough to start another one.
///
/// Nothing is ever cut. The journal used to trim each side of an exchange to 1200
/// characters on the grounds that the database held the full text anyway -- but the
/// database is the part you cannot open, so what that really meant was that the readable
/// copy was the incomplete one. It is verbatim now.
///
/// Verbatim needs a ceiling somewhere, though, and this is the honest place for it: a note
/// larger than `search::MAX_NOTE_BYTES` is skipped by the vault's own search, so an
/// unusually talkative day would quietly become the one day the companion cannot find
/// anything in. Rather than truncate, the day rolls into `2026-09-15-2.md` and carries on.
/// Comfortably under that limit so a single enormous exchange cannot push a note past it.
const ROLL_NOTE_AT_BYTES: u64 = 256 * 1024;

/// Whether conversations are journalled. On unless the operator turns it off.
pub fn journal_enabled(db: &MemoryDb) -> bool {
    db.get_setting_bool(JOURNAL_SETTING, true)
}

/// Appends one exchange to today's note in `daily/`, and returns its name.
///
/// This is the vault writing to its own folder as a matter of course, which is why it is a
/// plain function rather than a tool the model calls: nothing here is the model's decision,
/// there is no path to choose, and asking the operator to approve their own conversation
/// being remembered would be a consent prompt with no question in it. The consent that
/// matters is the setting above, given once.
///
/// Best-effort by design. A conversation that has already happened is not undone by a full
/// disk, so a failure to write is reported to the caller and never to the operator mid-reply.
pub fn journal_exchange(
    db: &MemoryDb,
    session_id: &str,
    agent_name: &str,
    prompt: &str,
    reply: &str,
) -> Result<String, String> {
    if !journal_enabled(db) {
        return Err("journalling is switched off".to_string());
    }
    let prompt = prompt.trim();
    let reply = reply.trim();
    if prompt.is_empty() && reply.is_empty() {
        return Err("nothing was said".to_string());
    }

    let root = ensure(db)?;
    let (date, time) = db.local_now();
    let daily = root.join("daily");
    std::fs::create_dir_all(&daily)
        .map_err(|e| format!("could not create {}: {e}", daily.display()))?;
    let path = note_for_day(&daily, &date);
    let seal_name = relative_name(db, &path);
    seal::guard(db, &seal_name)?;

    let mut contents = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        /* Filed under 600 as it is created, because an unfiled note is one `find_memory`
        cannot narrow to -- and the dailies are the notes most worth reaching that way:
        they are the only ones that hold what was actually said. Written into the note
        rather than inferred from the folder so that the operator's own copy carries its
        own classification, the same bargain the rest of the notation makes. A note created
        before this existed stays unfiled and is still reachable, by search and by
        `find_memory(class: "unfiled")`. */
        format!(
            "---\nclass: 600\ndescription: What was said on {date}, word for word\n---\n\
             # {date}\n\nWhat was said on this day, word for word, oldest first. Written \
             automatically; edit or delete any of it freely, and fold what matters into a \
             note of its own.\n\n{CONTENTS_HEADING}\n"
        )
    });
    if !contents.ends_with('\n') {
        contents.push('\n');
    }
    /* The one line that says which conversation this entry belongs to. Everything above is
    organised by day, so without it two chats held in one afternoon are one interleaved
    transcript and there is nothing in the file that could separate them again. A link and
    not a marker of our own, because the vault is already a wikilinked folder: this makes
    the conversation a node in the operator's own graph, and `related_notes` walks it
    without anything being built for the purpose.

    Left out entirely when there is no chat note to point at -- an entry with no link is
    merely unlinked, while a link to a note that was never written is a lie the file tells
    every time it is read. Same rule as `dropped_turns_note`. */
    let conversation = chat_note(db, &root, session_id, &date);
    let belongs_to = match &conversation {
        Some((name, alias)) => format!("\n[[{name}|{alias}]]\n"),
        None => String::new(),
    };
    if let Some((name, alias)) = &conversation {
        list_in_contents(&mut contents, &time, name, alias);
    }
    contents.push_str(&format!(
        "\n## {time}\n{belongs_to}\n**You:** {prompt}\n\n**{agent_name}:** {reply}\n"
    ));

    std::fs::write(&path, contents)
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    seal::record(db, &seal_name, "journal");

    Ok(seal_name)
}

/// The note that stands for one conversation, created if it is not there yet, and its name
/// as a `[[link]]` target with the conversation's title as the alias.
///
/// **The name is the minute the conversation started, never its title.** That is the whole
/// design: a title is something the operator changes, and in a vault a rename breaks every
/// link into the note, so the identity has to be something that was true once and stays
/// true. `2026-12-13-0914` is exactly that, and the six characters after it are the
/// conversation's own key, so two chats begun in the same minute -- by two people in the
/// house, say -- cannot land in one note.
///
/// The title is carried as `[[name|The memory palace]]`. Obsidian shows the alias, the link
/// resolves on the name, and renaming the conversation costs nothing because no link has to
/// be rewritten. An entry written today keeps the title the conversation had today, which is
/// the honest record rather than a stale one.
///
/// The target is the **file stem** and not `chats/<name>`, deliberately: `reader::links_in`
/// resolves by stem, so the link survives the operator moving the note to another folder,
/// and `related::key_of` notes that a folder-qualified link fails to resolve on Windows
/// while CI only builds Linux -- a bug class this avoids rather than inherits.
///
/// `None` when there is no conversation to name or the note cannot be written, because the
/// caller leaves the link out entirely in that case. Best-effort for the same reason the
/// journal is: a conversation that happened is not undone by a note that could not be
/// saved, and an operator who hand-edited this note has it left alone (`seal::guard`)
/// without losing the entry that was being written.
fn chat_note(db: &MemoryDb, root: &Path, session_id: &str, date: &str) -> Option<(String, String)> {
    let (started, title) = db.conversation_identity(session_id)?;
    let key = sha256_hex(session_id)[..6].to_string();

    let chats = root.join("chats");
    std::fs::create_dir_all(&chats).ok()?;
    /* The note that is already standing for this conversation wins over the name this turn
    would compute, and the key is what finds it: of the two halves of the name only the key
    is derived from the conversation alone. `started` is a reading of a clock, and the one
    thing that can change under it is the machine's timezone -- moving a laptop, or simply
    correcting a timezone that was wrong. The same stored timestamp then reads as a
    different minute, and a conversation still being held would quietly get a second note,
    which is the record splitting in two. Codex found that on #363.

    So the name is sought before it is made. Having said that identity has to be something
    that was true once and stays true, it cannot be a value this function recomputes every
    turn and hopes agrees with itself. */
    let name = existing_chat_note(&chats, &key).unwrap_or_else(|| format!("{started}-{key}"));
    let path = chats.join(format!("{name}.md"));
    let seal_name = relative_name(db, &path);

    let existing = std::fs::read_to_string(&path).ok();
    /* The note's own body is written once and then left alone. Rewriting the heading every
    time the operator renames the conversation would mean the app editing a file it has
    handed over, and the heading is the one line they are most likely to have reworded
    themselves. The link alias carries the current title instead, so nothing here needs to
    change for a rename to show up. */
    let mut contents = existing.clone().unwrap_or_else(|| {
        /* `started` is the name, so it is written for a machine; the sentence a person
        reads gets the same instant spelled the way they would say it. */
        let began = begun_in_words(&started);
        format!(
            "---\nclass: 600\ndescription: The conversation \"{title}\", begun {began}\n---\n\
             # {title}\n\nOne note for one conversation, so a day's chats can be told apart \
             and linked to what they were about. The days it ran over are below; link it to \
             the notes it touched, rename it, or delete it freely.\n\n## Days it ran over\n\n"
        )
    });

    /* The day this exchange is being written into, listed once however many exchanges the
    conversation has today. By stem for the same reason as above. */
    let day = format!("- [[{date}]]\n");
    if !contents.contains(&day) {
        if !contents.ends_with('\n') {
            contents.push('\n');
        }
        contents.push_str(&day);
    } else if existing.is_some() {
        /* Nothing to add, so nothing is written -- which also means a note the operator
        edited by hand is not refused by the seal on every later exchange of the same day. */
        return Some((name, alias_for(&title)));
    }

    seal::guard(db, &seal_name).ok()?;
    std::fs::write(&path, contents).ok()?;
    seal::record(db, &seal_name, "journal");
    Some((name, alias_for(&title)))
}

/// The heading the day note's contents list sits under.
///
/// Matched literally when a line is added, so it is a constant rather than a sentence
/// written twice.
const CONTENTS_HEADING: &str = "## What this day holds";

/// Records a conversation in the day note's contents list, once, the first time it says
/// anything that day.
///
/// **Why a list of what is in the note rather than a written summary.** The step this
/// answers was described as a summary header, and the honest version of it is this: every
/// line here is a fact the note already contains -- the minute, the conversation, the name
/// the operator gave it. A model asked to summarise a day would produce prose that can
/// drift from the words directly beneath it, which is the one thing a verbatim record must
/// not do, and it would cost a model pass per day. This gives the reader, whether that is
/// the operator or the companion sent here because a conversation outgrew its window, the
/// thing a summary was wanted for: what the day holds and which part of it is theirs,
/// without reading two hundred kilobytes to find out.
///
/// Append-only inside its own block, and silent when the block is gone. The heading is
/// written when the note is created; if the operator has deleted or reworded it, their note
/// keeps no list and nothing is forced back into it -- the same bargain the chat note's own
/// heading makes.
fn list_in_contents(contents: &mut String, time: &str, name: &str, alias: &str) {
    let Some(heading) = contents.find(CONTENTS_HEADING) else {
        return;
    };
    // Past the end of the heading's own line.
    let after = heading + CONTENTS_HEADING.len();
    let Some(newline) = contents[after..].find('\n') else {
        return;
    };
    let list = after + newline + 1;

    // The list is the run of bullets directly under the heading, and ends at the first line
    // that is not one -- the blank line before the first exchange, on a note with any.
    let mut end = list;
    for line in contents[list..].split_inclusive('\n') {
        if !line.starts_with("- ") {
            break;
        }
        end += line.len();
    }

    /* A conversation is listed once, at the minute it first spoke today, so the list stays
    a table of what the day holds rather than a second copy of the transcript's timings. */
    if contents[list..end].contains(&format!("[[{name}|")) {
        return;
    }

    contents.insert_str(end, &format!("- {time} [[{name}|{alias}]]\n"));
}

/// The note already standing for this conversation, found by the one part of its name that
/// is derived from the conversation and not from a clock.
///
/// A rename done by the operator is deliberately not followed: the key sits at the end of
/// the name, and if they have renamed the file they have taken it out of the app's hands,
/// which is the bargain the whole vault makes. A new note is written in that case and the
/// old one is left exactly as they left it.
fn existing_chat_note(chats: &Path, key: &str) -> Option<String> {
    let suffix = format!("-{key}");
    std::fs::read_dir(chats)
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
        .filter_map(|file| file.strip_suffix(".md").map(str::to_string))
        .find(|stem| stem.ends_with(&suffix))
}

/// `2026-12-13-0914` read back as `2026-12-13 at 09:14`, for the one line of prose in the
/// note that a person reads.
///
/// Falls back to the name as it stands rather than guessing at a date it cannot parse: this
/// is a sentence in the operator's own file, and a wrong date in it would be read as fact.
fn begun_in_words(started: &str) -> String {
    match started.rsplit_once('-') {
        Some((date, hhmm)) if hhmm.len() == 4 && hhmm.chars().all(|c| c.is_ascii_digit()) => {
            format!("{date} at {}:{}", &hhmm[..2], &hhmm[2..])
        }
        _ => started.to_string(),
    }
}

/// A conversation's title made safe to put after the `|` in a `[[link|alias]]`.
///
/// The title is whatever the operator typed, and when they have not named the conversation
/// it is the first line of their first message -- so it can hold anything, including the
/// three characters that end a link early. `]]` in a title would close the link mid-word and
/// leave the rest of it as text in their note, and a `|` would split the alias again; `[` is
/// taken out with them so a title cannot open a link of its own either. The anchor character
/// goes too, now that `links_in` reads it as "jump to this heading".
///
/// Taken out rather than escaped, because wikilink syntax has no escape and a half-escaped
/// link is harder to read than a title missing a bracket.
fn alias_for(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '[' | ']' | '|' | '#' => ' ',
            '\n' | '\r' => ' ',
            other => other,
        })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        "untitled conversation".to_string()
    } else {
        cleaned
    }
}

/// Which note today's exchange is appended to.
///
/// Normally `<date>.md`. Once that has grown past `ROLL_NOTE_AT_BYTES` the day continues in
/// `<date>-2.md`, then `-3`, and so on -- so a long day becomes several readable notes
/// rather than one the search will not open. The suffix keeps the date at the front, which
/// is what makes a folder of these sort into the order they happened.
///
/// Walks forward from the newest part rather than counting files, so a part deleted from
/// the middle of a day cannot send today's writing back into an older one.
fn note_for_day(daily: &Path, date: &str) -> PathBuf {
    let mut path = daily.join(format!("{date}.md"));
    let mut part = 1_u32;
    loop {
        let full = std::fs::metadata(&path).is_ok_and(|m| m.len() >= ROLL_NOTE_AT_BYTES);
        if !full {
            return path;
        }
        part += 1;
        // A day that has somehow reached this many parts is a runaway rather than a
        // conversation. Keeping the last one is better than looping forever.
        if part > 999 {
            return path;
        }
        path = daily.join(format!("{date}-{part}.md"));
    }
}

/// Adds a link to INDEX.md if it isn't already there. Best-effort: failing to update the
/// index is not a reason to lose what was being remembered.
fn link_from_index(db: &MemoryDb, root: &Path, note: &str, description: &str) {
    if seal::guard(db, "INDEX.md").is_err() {
        return;
    }
    let index = root.join("INDEX.md");
    let Ok(contents) = std::fs::read_to_string(&index) else {
        return;
    };
    let link = format!("[[{note}]]");
    if contents.contains(&link) {
        return;
    }
    let mut updated = contents;
    if !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(&format!("- {link} — {description}.\n"));
    if std::fs::write(&index, updated).is_ok() {
        seal::record(db, "INDEX.md", "app");
    }
}

/// A readable listing of the vault: where it is and what is in it. Answers "what do you
/// remember" with something the operator can go and open, rather than with a dump.
pub fn describe(db: &MemoryDb) -> String {
    let root = vault_path(db);
    if !root.exists() {
        return format!(
            "No memory vault yet. It will be created at `{}` the first time something is \
             worth remembering.",
            root.display()
        );
    }

    let mut notes = Vec::new();
    collect_notes(&root, &root, &mut notes, 0);
    notes.sort();

    if notes.is_empty() {
        return format!("The vault at `{}` is empty.", root.display());
    }
    format!(
        "### \u{1f9e0} Memory vault\n`{}`\n\n{}\n\nOpen any of these in an editor -- they \
         are ordinary markdown files.",
        root.display(),
        notes
            .iter()
            .map(|n| format!("- {n}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

/// Walks the vault collecting note names. Depth-limited: a vault is a folder of notes, and
/// following an arbitrarily deep tree there would be a way to spend a long time on
/// something that is not a vault.
fn collect_notes(root: &Path, dir: &Path, into: &mut Vec<String>, depth: usize) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_notes(root, &path, into, depth + 1);
        } else if path.extension().is_some_and(|e| e == "md") {
            into.push(
                path.strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .to_string(),
            );
        }
    }
}

/// The note's name if `path` is a note of this vault, and nothing if it is anywhere else.
///
/// Two questions in order, because there are two ways to arrive at the same note. **How it
/// was spelled**: a path written as `<vault>/<name>` with no `..` in it is a note of the
/// vault whatever its entries turn out to be links to -- the rule `resolve_note` states.
/// **Where it ends up**: a path given as the link's target, or spelled with a `..` in the
/// middle, is canonicalised and compared, because the vault path is a setting the operator
/// typed and the path being checked has been through `fs_guard`, so one may carry a link or
/// a `..` that the other does not.
pub fn note_in_vault(db: &MemoryDb, path: &Path) -> Option<String> {
    let root = vault_path(db);
    if let Ok(relative) = path.strip_prefix(&root) {
        // A `..` anywhere means the spelling is not self-evidently inside the vault, so the
        // question falls through to where the path actually lands.
        if !relative
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            return Some(relative.to_string_lossy().to_string());
        }
    }
    let root = root.canonicalize().ok()?;
    let path = path.canonicalize().ok()?;
    let name = path.strip_prefix(&root).ok()?;
    Some(name.to_string_lossy().to_string())
}

/// A note's path relative to the vault, for reporting which notes were consulted.
pub fn relative_name(db: &MemoryDb, path: &Path) -> String {
    path.strip_prefix(vault_path(db))
        .unwrap_or(path)
        .to_string_lossy()
        .to_string()
}

/// The always-loaded notes that actually exist right now, in priming order -- exactly the
/// files `prime` would load into this turn's context. Kept separate from `prime` itself so
/// the operator can be told *which* notes are behind an answer (see llm/mod.rs's
/// vault_trace) without needing their contents, which is all `prime` actually needs this
/// list for. Empty when there's no vault yet, same as `prime`.
pub fn primed_notes(db: &MemoryDb) -> Vec<String> {
    let root = vault_path(db);
    if !root.exists() {
        return Vec::new();
    }
    ALWAYS_LOADED
        .iter()
        .filter(|name| root.join(name).exists())
        .map(|name| name.to_string())
        .collect()
}

/// Opens the vault folder in the operator's own file manager -- Explorer, Finder, or
/// whichever handler `xdg-open` resolves to on Linux. Creates the starter layout first if
/// this is the very first time anything has touched the vault: opening a folder that was
/// never created would be a worse first impression than the empty starter notes `ensure`
/// already produces.
pub fn open_folder(db: &MemoryDb) -> Result<(), String> {
    let root = ensure(db)?;
    crate::paths::open_in_file_manager(&root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> (MemoryDb, PathBuf) {
        let dir = std::env::temp_dir().join(format!("aether1_vault_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = MemoryDb::open(dir.join("memory.db")).unwrap();
        db.set_setting(
            VAULT_PATH_SETTING,
            &serde_json::Value::String(dir.join("vault").to_string_lossy().to_string()),
        )
        .unwrap();
        (db, dir.join("vault"))
    }

    /// The fault this whole note was built against, as a test: the same question twice
    /// across two conversations, answered from the prompt rather than from the model.
    ///
    /// There is no model here, so what is asserted is the thing a model could not have got
    /// wrong -- that the second conversation's prompt carries the first one's answer. Driving
    /// the real binary before this existed produced "teal" and then "crimson".
    #[test]
    fn what_she_settles_about_herself_is_in_every_later_prompt() {
        let (db, _root) = fixture("self_primed");
        ensure(&db).unwrap();

        assert!(
            prime(&db).contains("--- self.md ---"),
            "the self note must be one of the always-loaded set"
        );
        assert!(primed_notes(&db).iter().any(|n| n == "self.md"));

        remember_about_self(&db, "Favourite colour: teal.").unwrap();

        let block = prime(&db);
        assert!(block.contains("Favourite colour: teal."), "{block}");
        assert!(
            block.contains("answer the same way twice"),
            "a fact in a prompt is not an instruction to use it: {block}"
        );
    }

    /// And the other half, which matters more: with nothing settled, she is told to say so.
    ///
    /// An empty note plus no instruction is how a model invents a favourite colour to fill
    /// the silence -- and `remember_about_self` would then make the invention permanent.
    #[test]
    fn an_empty_self_note_forbids_inventing_one() {
        let (db, _root) = fixture("self_empty");
        ensure(&db).unwrap();

        let block = prime(&db);
        assert!(block.contains("still empty"), "{block}");
        assert!(
            block.contains("rather than choosing something on the spot"),
            "{block}"
        );
        assert!(
            !block.contains("answer the same way twice"),
            "the full-note instruction must not fire over an empty note: {block}"
        );
    }

    /// The placeholder has to go when the first real line arrives, because
    /// `has_operator_content` keys off that exact string -- leave it and the note reads as
    /// empty for ever, and the prompt goes on telling her she has settled nothing while
    /// showing her what she settled.
    #[test]
    fn recording_about_herself_clears_the_placeholder() {
        let (db, root) = fixture("self_placeholder");
        ensure(&db).unwrap();

        remember_about_self(&db, "Favourite colour: teal.").unwrap();
        let text = std::fs::read_to_string(root.join("self.md")).unwrap();
        assert!(!text.contains("_Nothing recorded yet._"), "{text}");
        assert!(has_operator_content(&text), "{text}");

        remember_about_self(&db, "Prefers the short answer first.").unwrap();
        let text = std::fs::read_to_string(root.join("self.md")).unwrap();
        assert!(text.contains("Favourite colour: teal."), "{text}");
        assert!(text.contains("Prefers the short answer first."), "{text}");
    }

    /// Hers is sealed as hers. The ledger is what lets the operator see which lines she
    /// wrote and offer Keep or Restore over them, and an author of "operator" on a line she
    /// wrote herself would be the one claim in the ledger that is false.
    #[test]
    fn she_is_recorded_as_the_author_of_her_own_note() {
        let (db, _root) = fixture("self_author");
        ensure(&db).unwrap();
        remember_about_self(&db, "Favourite colour: teal.").unwrap();
        assert_eq!(seal::view(&db, "self.md").author.as_deref(), Some("aurora"));
    }

    /// Sharing a companion, which is the whole point of the switch: a thing she settles
    /// with one person is settled with everybody who shares her.
    ///
    /// Built in a database with a real household rather than against the function in
    /// isolation, because the part that can break is the walk over who shares.
    #[test]
    fn what_she_settles_with_one_sharer_is_settled_with_all_of_them() {
        let (db, root) = fixture("self_shared");
        let mum = db.add_member("Mum").unwrap();
        let kid = db.add_member("Leo").unwrap();
        let alone = db.add_member("Sam").unwrap();
        db.set_member_shares_aurora(&mum.id, true).unwrap();
        db.set_member_shares_aurora(&kid.id, true).unwrap();

        {
            let _speaking =
                crate::spaces::Speaking::begin(crate::spaces::Space::Member(mum.id.clone()), &db);
            ensure(&db).unwrap();
            remember_about_self(&db, "Favourite colour: teal.").unwrap();
        }

        let note_of = |space: crate::spaces::Space| -> String {
            let root = space.vault_root(&db).unwrap();
            std::fs::read_to_string(root.join(SELF_NOTE)).unwrap_or_default()
        };
        assert!(
            note_of(crate::spaces::Space::Member(mum.id.clone())).contains("teal"),
            "the person she was talking to"
        );
        assert!(
            note_of(crate::spaces::Space::Member(kid.id.clone())).contains("teal"),
            "the other person who shares her"
        );
        assert!(
            note_of(crate::spaces::Space::Household).contains("teal"),
            "the household's own, which a shared screen answers as"
        );
        assert!(
            !note_of(crate::spaces::Space::Member(alone.id.clone())).contains("teal"),
            "somebody with a companion of their own is left alone"
        );
        // And the owner, who did not tick the box either.
        assert!(
            !std::fs::read_to_string(root.join(SELF_NOTE))
                .unwrap_or_default()
                .contains("teal"),
            "the owner's own note is not touched by a member's turn"
        );
    }

    /// The fault `scripts/check_shared_self_is_sealed.sh` exists for, as a test: each copy
    /// has to be sealed in its own space's ledger.
    ///
    /// Without the guard around the write, `seal::record` books it against whoever was
    /// speaking, the copy gets no entry of its own, and the next turn in that space reads
    /// its own note as planted from outside and withholds it -- so the person who shares the
    /// companion would find her unable to see what she just settled.
    #[test]
    fn each_sharers_copy_is_sealed_as_their_own() {
        let (db, _root) = fixture("self_shared_seal");
        let mum = db.add_member("Mum").unwrap();
        let kid = db.add_member("Leo").unwrap();
        db.set_member_shares_aurora(&mum.id, true).unwrap();
        db.set_member_shares_aurora(&kid.id, true).unwrap();

        {
            let _speaking =
                crate::spaces::Speaking::begin(crate::spaces::Space::Member(mum.id.clone()), &db);
            ensure(&db).unwrap();
            remember_about_self(&db, "Favourite colour: teal.").unwrap();
        }

        let _speaking =
            crate::spaces::Speaking::begin(crate::spaces::Space::Member(kid.id.clone()), &db);
        assert_eq!(
            seal::check(&db, SELF_NOTE),
            seal::State::Sealed,
            "the copy written into their vault must be sealed as theirs, not planted"
        );
        let (text, notice) = seal::for_prompt(&db, SELF_NOTE).expect("their note");
        assert!(text.contains("teal"), "{text}");
        assert!(notice.is_none(), "nothing to warn them about: {notice:?}");
    }

    /// A note the prompt loads every turn may not be archived, and the self note is one.
    #[test]
    fn the_self_note_is_a_core_note() {
        assert!(is_core_note("self.md"));
    }

    /// A conversation that exists, so `conversation_identity` has something to answer with.
    /// The journal link is left out when there is no conversation to name, so a test about
    /// the link has to put one in the database first.
    fn a_conversation(db: &MemoryDb, session_id: &str, said: &str) {
        db.add_message(session_id, "user", said).unwrap();
    }

    /// Two conversations in one day are told apart in the record, which is the whole point
    /// of the change: before it, a day note was one interleaved transcript with nothing in
    /// the file that could separate it again.
    #[test]
    fn two_chats_in_a_day_each_link_their_own_note() {
        let (db, root) = fixture("chatlink");
        ensure(&db).unwrap();

        a_conversation(&db, "morning", "about the memory palace");
        a_conversation(&db, "evening", "about the office laptop");
        let day = journal_exchange(&db, "morning", "HALCY", "q one", "a one").unwrap();
        let same_day = journal_exchange(&db, "evening", "HALCY", "q two", "a two").unwrap();
        assert_eq!(day, same_day, "one note for the day, as before");

        let written = std::fs::read_to_string(root.join(&day)).unwrap();
        /* The entries themselves, past the contents list the note opens with. Keyed on the
        second `## ` heading -- the first is the contents list and the rest are entries --
        and not on the entry's own hour: splitting on `## 0` passed only between midnight
        and ten in the morning, and silently kept the whole note, contents list included,
        for the other fourteen hours of the day. */
        let transcript = written
            .match_indices("\n## ")
            .nth(1)
            .map(|(at, _)| &written[at..])
            .unwrap_or(&written);
        let links = reader::links_in(transcript);
        assert_eq!(links.len(), 2, "one link per entry: {written}");
        assert_ne!(links[0], links[1], "and not the same conversation twice");

        /* The alias is what the operator reads, and it is the title the conversation had
        when the entry was written. */
        assert!(
            written.contains("|about the memory palace]]"),
            "the title is carried as the alias: {written}"
        );

        for link in &links {
            assert!(
                root.join("chats").join(format!("{link}.md")).exists(),
                "{link} is linked, so it has to be there"
            );
        }
    }

    /// The name is the minute it began and never the title, so renaming a conversation
    /// cannot break a link that was already written.
    #[test]
    fn renaming_a_conversation_moves_no_note_and_breaks_no_link() {
        let (db, root) = fixture("chatrename");
        ensure(&db).unwrap();
        a_conversation(&db, "s", "first line becomes the title");

        let day = journal_exchange(&db, "s", "HALCY", "q", "a").unwrap();
        let before = reader::links_in(&std::fs::read_to_string(root.join(&day)).unwrap());

        db.set_session_title("s", "A name I chose later").unwrap();
        let day = journal_exchange(&db, "s", "HALCY", "q again", "a again").unwrap();
        let written = std::fs::read_to_string(root.join(&day)).unwrap();
        let after = reader::links_in(&written);

        assert_eq!(after[0], after[1], "the target did not move: {written}");
        assert_eq!(before[0], after[0]);
        assert!(
            written.contains("|A name I chose later]]"),
            "the new title shows, as an alias: {written}"
        );
        assert!(
            root.join("chats").join(format!("{}.md", after[0])).exists(),
            "and the note is still the one that was always there"
        );
    }

    /// Every link in a day note resolves to a real note, which is the property that makes
    /// the graph worth having -- and the one `[[chats/...]]` would have broken on Windows
    /// while CI, being Linux, said nothing.
    #[test]
    fn the_link_written_into_a_day_note_resolves_by_stem() {
        let (db, root) = fixture("chatresolve");
        ensure(&db).unwrap();
        a_conversation(&db, "s", "what is eating my disk");
        let day = journal_exchange(&db, "s", "HALCY", "q", "a").unwrap();

        let written = std::fs::read_to_string(root.join(&day)).unwrap();
        let targets = reader::links_in(&written);
        assert!(
            !targets[0].contains('/'),
            "a stem, not a path: {:?}",
            targets
        );

        let notes: Vec<String> = reader::notes(&db).into_iter().map(|n| n.name).collect();
        let resolved = reader::resolve_links(&targets, &notes);
        assert!(
            resolved.iter().all(|l| l.note.is_some()),
            "every link lands on a note: {resolved:?}"
        );
    }

    /// A title is operator text and can hold the characters that end a link. One that did
    /// would close the link early and spill the rest into the note as prose.
    #[test]
    fn a_title_cannot_break_out_of_the_link_it_sits_in() {
        assert_eq!(
            alias_for("why does [[profile]] | fail?"),
            "why does profile fail?"
        );
        assert_eq!(alias_for("a\nb"), "a b");
        assert_eq!(alias_for("  "), "untitled conversation");
        assert_eq!(alias_for("#1 problem"), "1 problem");
    }

    /// A conversation cannot get a second note because the machine's timezone moved under
    /// it. Codex found this on #363, and it broke the one rule the design rests on: the
    /// identity has to be something that was true once and stays true, which a value
    /// recomputed from a clock every turn is not.
    #[test]
    fn a_conversation_keeps_one_note_when_the_timezone_changes_under_it() {
        let (db, root) = fixture("chattz");
        ensure(&db).unwrap();
        a_conversation(&db, "s", "a question");

        let first = journal_exchange(&db, "s", "HALCY", "q", "a").unwrap();
        let before = reader::links_in(&std::fs::read_to_string(root.join(&first)).unwrap());

        /* The same conversation, read on a machine whose timezone has moved. Simulated by
        renaming the note to the name the other timezone's reading would have produced,
        which is the state on disk either way -- the test is that the next turn finds it
        rather than making another. */
        let chats = root.join("chats");
        let key = &sha256_hex("s")[..6];
        let moved = format!("1999-01-01-0000-{key}");
        std::fs::rename(
            chats.join(format!("{}.md", before[0])),
            chats.join(format!("{moved}.md")),
        )
        .unwrap();

        let day = journal_exchange(&db, "s", "HALCY", "q again", "a again").unwrap();
        let after = reader::links_in(&std::fs::read_to_string(root.join(&day)).unwrap());
        assert_eq!(
            after[1], moved,
            "the next entry joins the note that is there, not a second one: {after:?}"
        );
        assert_eq!(
            std::fs::read_dir(&chats).unwrap().count(),
            1,
            "one conversation, one note"
        );
    }

    /// The day note says what it holds, before the two hundred kilobytes of what was said.
    #[test]
    fn a_day_note_lists_the_conversations_it_holds() {
        let (db, root) = fixture("contents");
        ensure(&db).unwrap();
        a_conversation(&db, "morning", "about the memory palace");
        a_conversation(&db, "evening", "about the office laptop");

        journal_exchange(&db, "morning", "HALCY", "q one", "a one").unwrap();
        journal_exchange(&db, "evening", "HALCY", "q two", "a two").unwrap();
        let day = journal_exchange(&db, "morning", "HALCY", "q three", "a three").unwrap();
        let written = std::fs::read_to_string(root.join(&day)).unwrap();

        let contents = written
            .split(CONTENTS_HEADING)
            .nth(1)
            .expect("the heading is there")
            .split("\n## ")
            .next()
            .unwrap()
            .to_string();
        let bullets: Vec<&str> = contents.lines().filter(|l| l.starts_with("- ")).collect();
        assert_eq!(
            bullets.len(),
            2,
            "two conversations, three exchanges, two lines: {contents}"
        );
        assert!(
            bullets[0].contains("about the memory palace"),
            "listed by the name the operator reads: {contents}"
        );
        assert!(
            written.find(CONTENTS_HEADING).unwrap() < written.find("**You:** q one").unwrap(),
            "and it comes before the transcript, which is the point of it"
        );
    }

    /// If the operator takes the heading out, their note keeps no list. Nothing is forced
    /// back into a file they have edited -- the same bargain the chat note's heading makes.
    #[test]
    fn a_day_note_whose_heading_was_removed_is_left_without_one() {
        let (db, root) = fixture("contentsgone");
        ensure(&db).unwrap();
        a_conversation(&db, "s", "a question");
        let day = journal_exchange(&db, "s", "HALCY", "q", "a").unwrap();

        let path = root.join(&day);
        let stripped = std::fs::read_to_string(&path)
            .unwrap()
            .replace(CONTENTS_HEADING, "## My own heading");
        std::fs::write(&path, &stripped).unwrap();
        seal::record(&db, &day, "operator");

        journal_exchange(&db, "s", "HALCY", "q again", "a again").unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(
            !written.contains(CONTENTS_HEADING),
            "the heading was not put back: {written}"
        );
        assert!(
            written.contains("**You:** q again"),
            "and the exchange was still written"
        );
    }

    /// The name is for the machine; the sentence is for the operator.
    #[test]
    fn the_note_says_when_it_began_the_way_a_person_would() {
        assert_eq!(begun_in_words("2026-12-13-0914"), "2026-12-13 at 09:14");
        assert_eq!(begun_in_words("unknown-date-????"), "unknown-date-????");
    }

    /// With no conversation to name there is simply no link -- not a link to a note that
    /// was never written. Same rule as `dropped_turns_note`, and the #236 fault in small.
    #[test]
    fn an_entry_with_no_conversation_carries_no_link_at_all() {
        let (db, root) = fixture("chatnone");
        ensure(&db).unwrap();

        let day = journal_exchange(&db, "never-stored", "HALCY", "q", "a").unwrap();
        let written = std::fs::read_to_string(root.join(&day)).unwrap();
        assert!(
            reader::links_in(&written).is_empty(),
            "nothing to point at, so nothing is pointed at: {written}"
        );
        assert!(written.contains("**You:** q"), "the entry is still written");
        assert!(!root.join("chats").exists(), "and no empty chats folder");
    }

    /// Clears whatever a save in these tests stashed, so a run does not leave files in the
    /// data directory of whoever is running it.
    fn clear_stash(db: &MemoryDb, relative: &str) {
        if let Some(path) = undo_path(db, relative) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// The fourth always-loaded note exists and is in every prompt.
    ///
    /// The whole feature is "the companion is told what the operator is working toward",
    /// and that is this one assertion: the note is written on first run and `prime` pastes
    /// it in like the other three.
    #[test]
    fn the_goals_note_is_created_and_primed() {
        let (db, root) = fixture("goals_primed");
        ensure(&db).unwrap();
        assert!(root.join("goals.md").exists(), "ensure writes goals.md");
        assert!(is_core_note("goals.md"), "it is one of the always-loaded");
        assert!(prime(&db).contains("--- goals.md ---"));
        assert!(primed_notes(&db).iter().any(|n| n == "goals.md"));
    }

    /// `recap/` is made with the rest of the folders, and the index names it. The two go
    /// together: an index that names a folder which is not there sends the operator looking
    /// for something they cannot find, and a folder nothing names is a mystery in their own
    /// vault. Priming it is forbidden separately -- `scripts/check_recap_not_primed.sh`.
    #[test]
    fn the_recap_folder_is_made_and_named_but_never_primed() {
        let (db, root) = fixture("recap_folder");
        ensure(&db).unwrap();
        let dir = crate::llm::recap_dir();
        assert!(root.join(dir).is_dir(), "ensure makes {dir}/");
        let index = std::fs::read_to_string(root.join("INDEX.md")).unwrap();
        assert!(index.contains(&format!("`{dir}/`")), "the index names it");
        assert!(
            !ALWAYS_LOADED.iter().any(|name| name.contains(dir)),
            "and it is not loaded into every prompt"
        );
    }

    /// An empty goals note instructs the model about nothing.
    ///
    /// The point of the check: told to aim at goals that read "_Nothing recorded yet._"
    /// four times, a model will helpfully decide what they are. A companion that invents
    /// what the operator is working toward is worse than one that was never told.
    #[test]
    fn a_starter_goals_note_adds_no_instruction() {
        let (db, _root) = fixture("goals_empty");
        ensure(&db).unwrap();
        let block = prime(&db);
        assert!(
            block.contains("--- goals.md ---"),
            "the note is still shown"
        );
        assert!(
            !block.contains("aim the answer at the goal"),
            "but nothing tells the model to aim at it: {block}"
        );
    }

    /// One line typed under one heading is enough to turn the instruction on.
    ///
    /// `system_prompt` paid for this lesson with the operator's name, which sat in the
    /// prompt as a fact for months while the companion went on addressing nobody. A fact
    /// in a prompt is not an instruction to use it.
    #[test]
    fn a_filled_in_goals_note_tells_the_model_to_aim_at_it() {
        let (db, root) = fixture("goals_filled");
        ensure(&db).unwrap();
        std::fs::write(
            root.join("goals.md"),
            "# Goals\n\n## Now\n\nGet the 4 GB laptop useful.\n",
        )
        .unwrap();
        // Written by hand, which is an edit from outside the app; the operator keeps it.
        seal::accept(&db, "goals.md").unwrap();
        assert!(prime(&db).contains("aim the answer at the goal"));
    }

    #[test]
    fn headings_and_placeholders_are_not_content() {
        assert!(!has_operator_content(STARTER_GOALS));
        assert!(!has_operator_content(STARTER_PROFILE));
        assert!(!has_operator_content(
            "# Goals\n\n## Now\n\n_Nothing recorded yet._\n"
        ));
        // The paragraph under the title is the starter's own explanation, so it is ours.
        assert!(!has_operator_content(
            "# Goals\n\nWhat the operator is working toward.\n\n## Now\n\n_Nothing recorded yet._\n"
        ));
        assert!(has_operator_content(
            "# Goals\n\n## Now\n\nShip the thing.\n"
        ));
        // One filled section among empty ones is still something to aim at.
        assert!(has_operator_content(
            "# Goals\n\n## Now\n\n_Nothing recorded yet._\n\n## Next\n\n64 GB of RAM.\n"
        ));
    }

    /// A save is still a write into the vault and nowhere else.
    ///
    /// The editor is a second writer, and the reason that was refused before was that a
    /// second door could skip the checks the tools go through. These are the checks: the
    /// name is resolved against the vault, so a save cannot climb out of it or land on a
    /// file that is not a note.
    #[test]
    fn a_save_cannot_leave_the_vault() {
        let (db, _root) = fixture("save_escape");
        ensure(&db).unwrap();
        assert!(save_note(&db, "../escaped.md", "x").is_err());
        assert!(save_note(&db, "/etc/passwd.md", "x").is_err());
        assert!(save_note(&db, "notes.txt", "x").is_err());
        assert!(save_note(&db, "", "x").is_err());
    }

    #[test]
    fn a_save_is_capped() {
        let (db, _root) = fixture("save_cap");
        ensure(&db).unwrap();
        let huge = "x".repeat(MAX_SAVED_BYTES + 1);
        assert!(save_note(&db, "profile.md", &huge).is_err());
        clear_stash(&db, "profile.md");
    }

    /// The one step back, which is what the editor promises in place of the consent path.
    #[test]
    fn an_operator_save_can_be_taken_back() {
        let (db, root) = fixture("save_undo");
        ensure(&db).unwrap();
        let before = std::fs::read_to_string(root.join("goals.md")).unwrap();

        let saved = save_note(&db, "goals.md", "# Goals\n\n## Now\n\nShip it.\n").unwrap();
        assert_eq!(saved.name, "goals.md");
        assert!(saved.undoable, "there was a note here to go back to");
        assert!(std::fs::read_to_string(root.join("goals.md"))
            .unwrap()
            .contains("Ship it."));

        restore_note(&db, "goals.md").unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("goals.md")).unwrap(),
            before
        );

        // Spent, so Undo is one step and not a switch between two revisions.
        assert!(restore_note(&db, "goals.md").is_err());
        clear_stash(&db, "goals.md");
    }

    /// The editor writes through the operator's own link, and the note it edits is the one
    /// the rest of the app has been showing them all along.
    ///
    /// The inverse of this test shipped in #319, on the reasoning that a writer must refuse
    /// a destination outside the root. `resolve_note` now says why that was the wrong half
    /// of the problem to solve, and the shape checks that were doing the real work are
    /// still here -- `a_save_cannot_leave_the_vault` covers them.
    #[cfg(unix)]
    #[test]
    fn a_save_follows_a_link_the_operator_placed() {
        let (db, root) = fixture("save_symlink");
        ensure(&db).unwrap();
        let shared = root.parent().unwrap().join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.join("rag.md"), "# RAG\n").unwrap();
        std::os::unix::fs::symlink(&shared, root.join("research")).unwrap();

        save_note(&db, "research/rag.md", "# RAG\n\n## Now\n\nEdited here.\n").unwrap();
        assert!(
            std::fs::read_to_string(shared.join("rag.md"))
                .unwrap()
                .contains("Edited here."),
            "the edit reached the file the link points at"
        );

        // And it is undoable like any other note, because it is any other note.
        restore_note(&db, "research/rag.md").unwrap();
        assert_eq!(
            std::fs::read_to_string(shared.join("rag.md")).unwrap(),
            "# RAG\n"
        );
        clear_stash(&db, "research/rag.md");
    }

    /// A link is the operator's; a `..` in the name is the caller's. Only the second is an
    /// attempt at something, and only the second is refused.
    #[cfg(unix)]
    #[test]
    fn a_name_that_climbs_out_is_still_refused_even_through_a_link() {
        let (db, root) = fixture("save_symlink_climb");
        ensure(&db).unwrap();
        let shared = root.parent().unwrap().join("shared2");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.parent().unwrap().join("sibling.md"), "untouched").unwrap();
        std::os::unix::fs::symlink(&shared, root.join("research")).unwrap();

        assert!(save_note(&db, "research/../../sibling.md", "owned").is_err());
        assert!(save_note(&db, "/etc/passwd.md", "owned").is_err());
        assert_eq!(
            std::fs::read_to_string(shared.parent().unwrap().join("sibling.md")).unwrap(),
            "untouched"
        );
    }

    /// `read_file` reporting "this came from your memory" has to agree with the rule, or a
    /// linked note is consulted and the HUD never says so.
    #[cfg(unix)]
    #[test]
    fn a_linked_note_still_counts_as_a_note_of_the_vault() {
        let (db, root) = fixture("in_vault_link");
        ensure(&db).unwrap();
        let elsewhere = root.parent().unwrap().join("elsewhere.md");
        std::fs::write(&elsewhere, "x").unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("link.md")).unwrap();

        assert_eq!(
            note_in_vault(&db, &root.join("link.md")),
            Some("link.md".to_string()),
            "spelled inside the vault, so it is a note of the vault"
        );
        // Named by where it really is, it is not: that path is somebody else's file.
        assert_eq!(note_in_vault(&db, &elsewhere), None);
    }

    /// Pointing AETHER1 at a different vault must not carry the first one's undo across.
    ///
    /// Both folders have a `profile.md`. Keyed by note name alone, Undo on the second
    /// vault's note would overwrite it with the first vault's text, on a note nobody had
    /// edited there.
    #[test]
    fn an_undo_belongs_to_the_vault_it_was_made_in() {
        let (db, first) = fixture("undo_vault_a");
        ensure(&db).unwrap();
        clear_stash(&db, "profile.md");
        save_note(
            &db,
            "profile.md",
            "# Profile\n\n## Preferences\n\nFirst vault.\n",
        )
        .unwrap();
        assert!(has_undo(&db, "profile.md"));

        // Same database, a second folder: the setting is the only thing that moved.
        let second = first.parent().unwrap().join("vault-b");
        std::fs::create_dir_all(&second).unwrap();
        db.set_setting(
            VAULT_PATH_SETTING,
            &serde_json::Value::String(second.to_string_lossy().to_string()),
        )
        .unwrap();
        ensure(&db).unwrap();
        let untouched = std::fs::read_to_string(second.join("profile.md")).unwrap();

        assert!(
            !has_undo(&db, "profile.md"),
            "the other vault's revision is not this vault's undo"
        );
        assert!(restore_note(&db, "profile.md").is_err());
        assert_eq!(
            std::fs::read_to_string(second.join("profile.md")).unwrap(),
            untouched
        );

        clear_stash(&db, "profile.md");
        db.set_setting(
            VAULT_PATH_SETTING,
            &serde_json::Value::String(first.to_string_lossy().to_string()),
        )
        .unwrap();
        clear_stash(&db, "profile.md");
    }

    /// The offer of an undo is a fact on disk, not something a page remembers.
    ///
    /// Closing the window after a save and coming back must still offer to take it back:
    /// the stash is right there, and a button that knew only what this session had done
    /// would stop offering something that is still perfectly possible.
    #[test]
    fn whether_a_save_can_be_undone_is_read_from_disk() {
        let (db, _root) = fixture("undo_known");
        ensure(&db).unwrap();
        clear_stash(&db, "profile.md");
        assert!(!has_undo(&db, "profile.md"));
        assert!(!reader::read(&db, "profile.md").unwrap().undoable);

        save_note(&db, "profile.md", "# Profile\n\n## Preferences\n\nTerse.\n").unwrap();
        assert!(has_undo(&db, "profile.md"));
        assert!(
            reader::read(&db, "profile.md").unwrap().undoable,
            "the reader reports it, so a fresh page knows too"
        );

        restore_note(&db, "profile.md").unwrap();
        assert!(!has_undo(&db, "profile.md"), "spent");
        clear_stash(&db, "profile.md");
    }

    /// A note that did not exist has nothing to go back to, and saying it did would make
    /// Undo a button that blanks what was just created.
    #[test]
    fn a_brand_new_note_is_not_undoable() {
        let (db, root) = fixture("save_new");
        ensure(&db).unwrap();
        clear_stash(&db, "projects/fresh.md");

        let saved = save_note(&db, "projects/fresh.md", "# Fresh\n").unwrap();
        assert!(!saved.undoable);
        assert!(root.join("projects/fresh.md").exists());
        assert!(restore_note(&db, "projects/fresh.md").is_err());
    }

    /// The default vault location follows whichever branding is already in `$HOME`.
    ///
    /// **This is the note-losing one.** `vault_path` reaches `VAULT_DIR_NAMES` only when the
    /// `vault_path` setting is empty, which is the default — so most operators' memory bank is
    /// at `$HOME/Aether1Vault` with nothing in the settings table recording that. It is also
    /// in `$HOME` rather than under the project policy directory, so neither
    /// `code_policy::dir_in` nor the data directory's own resolution reaches it. Renamed with
    /// no fallback, `vault_path` would point at a folder that is not there and `ensure` would
    /// make it and write the three starter notes into it: the operator opens Memories and
    /// finds INDEX.md, profile.md and machine.md where their history was, with the real vault
    /// still on disk under a name nothing looks at.
    #[test]
    fn the_default_vault_follows_the_branding_already_in_home() {
        let home = std::env::temp_dir().join(format!(
            "aether1_vault_branding_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let db = MemoryDb::open(home.join("memory.db")).unwrap();

        // Neither there: the name a machine with no vault yet gets.
        assert_eq!(
            crate::paths::branded_dir(&home, VAULT_DIR_NAMES),
            home.join(VAULT_DIR_NAMES[0])
        );

        // The other branding's vault already in place — an operator who set one up under the
        // name this build is not writing. It is still their vault.
        let other = home.join(VAULT_DIR_NAMES[1]);
        std::fs::create_dir_all(&other).unwrap();
        assert_eq!(crate::paths::branded_dir(&home, VAULT_DIR_NAMES), other);

        // And an explicit `vault_path` still wins over both, which is what it is for.
        let chosen = home.join("somewhere-else");
        db.set_setting(
            VAULT_PATH_SETTING,
            &serde_json::Value::String(chosen.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(vault_path(&db), chosen);

        let _ = std::fs::remove_dir_all(&home);
    }

    /// The journal is the archive, so a day note has to be reachable by the class walk.
    /// Unfiled, `find_memory` could not narrow to the one kind of note that holds what was
    /// actually said.
    #[test]
    fn a_day_note_is_filed_under_conversations() {
        let (db, root) = fixture("journal-class");
        ensure(&db).unwrap();

        let name = journal_exchange(&db, "a-chat", "HALCY", "a question", "an answer").unwrap();
        let written = std::fs::read_to_string(root.join(&name)).unwrap();
        let filed = dewey::classify(&written, &name);
        assert_eq!(filed.class, "600", "{written}");
    }

    /// The gap this closes: the turns that no longer fit are on disk, and nothing said so.
    #[test]
    fn the_dropped_turns_are_pointed_at_the_note_that_holds_them() {
        let (db, _root) = fixture("dropped-pointer");
        ensure(&db).unwrap();
        let (today, _) = db.local_now();
        journal_exchange(
            &db,
            "a-chat",
            "HALCY",
            "the first question",
            "the first answer",
        )
        .unwrap();

        let stamps = vec![format!("{today} 09:14:02")];
        let notes = dropped_turns_note(&db, &stamps).expect("a note for today exists");
        assert_eq!(notes, format!("daily/{today}.md"));
    }

    /// A journal note's name is the **local** date and a message's timestamp is UTC, so the
    /// two only agree where the operator sits on UTC. This is the case that bites: at UTC+2
    /// a message sent at 00:30 local is stored as the previous day at 22:30, and the first
    /// version of this looked for the previous day's note.
    ///
    /// Asserted against SQLite's own conversion rather than against a hardcoded date,
    /// because that is the thing that has to agree with `journal_exchange` -- and the test
    /// would otherwise only ever run in a UTC container and pass for the wrong reason.
    #[test]
    fn the_note_is_found_by_local_date_not_by_the_stored_utc_date() {
        let (db, root) = fixture("dropped-timezone");
        ensure(&db).unwrap();

        // A stamp whose local date differs from its UTC date wherever the machine is not
        // on UTC; on UTC they are the same and this still holds, just trivially.
        let stamp = "2026-12-12 22:30:00";
        let local = db.local_date_of(stamp).expect("SQLite reads the stamp");
        std::fs::create_dir_all(root.join("daily")).unwrap();
        std::fs::write(root.join(format!("daily/{local}.md")), "# a day\n").unwrap();

        let notes = dropped_turns_note(&db, &[stamp.to_string()]).expect("the note is found");
        assert_eq!(notes, format!("daily/{local}.md"));
    }

    /// A gap in the day's parts is ordinary -- archiving one makes it -- and stopping at
    /// the first missing part used to lose every part after it, so a `-3` still holding
    /// dropped turns went unmentioned.
    #[test]
    fn a_missing_part_does_not_hide_the_parts_after_it() {
        let (db, root) = fixture("dropped-gap");
        ensure(&db).unwrap();
        let stamp = "2026-12-12 10:00:00";
        let local = db.local_date_of(stamp).unwrap();
        let daily = root.join("daily");
        std::fs::create_dir_all(&daily).unwrap();
        std::fs::write(daily.join(format!("{local}.md")), "# day\n").unwrap();
        // `-2` deliberately absent, as if it had been archived.
        std::fs::write(daily.join(format!("{local}-3.md")), "# day part 3\n").unwrap();

        let notes = dropped_turns_note(&db, &[stamp.to_string()]).unwrap();
        assert!(notes.contains(&format!("daily/{local}.md")), "{notes}");
        assert!(notes.contains(&format!("daily/{local}-3.md")), "{notes}");
    }

    /// The operator's own note about a day is not part of the day's transcript, and
    /// promising the model it holds the dropped turns is a promise about somebody's file.
    #[test]
    fn a_note_merely_named_after_the_day_is_not_part_of_the_transcript() {
        let (db, root) = fixture("dropped-handwritten");
        ensure(&db).unwrap();
        let stamp = "2026-12-12 10:00:00";
        let local = db.local_date_of(stamp).unwrap();
        let daily = root.join("daily");
        std::fs::create_dir_all(&daily).unwrap();
        std::fs::write(daily.join(format!("{local}-shopping.md")), "# eggs\n").unwrap();

        assert!(dropped_turns_note(&db, &[stamp.to_string()]).is_none());

        std::fs::write(daily.join(format!("{local}-2.md")), "# day part 2\n").unwrap();
        let notes = dropped_turns_note(&db, &[stamp.to_string()]).unwrap();
        assert_eq!(notes, format!("daily/{local}-2.md"));
    }

    /// A conversation long enough to overflow a window is exactly the one that can have
    /// started yesterday, so every day it spans has to be named rather than just one.
    #[test]
    fn turns_from_several_days_name_every_note_they_are_in() {
        let (db, root) = fixture("dropped-days");
        ensure(&db).unwrap();
        let (today, _) = db.local_now();
        journal_exchange(&db, "a-chat", "HALCY", "q", "a").unwrap();
        // A note for a day this fixture did not live through, written directly.
        std::fs::write(root.join("daily/2026-01-02.md"), "# 2026-01-02\n").unwrap();

        let stamps = vec![
            "2026-01-02 23:58:00".to_string(),
            format!("{today} 00:02:00"),
            format!("{today} 00:03:00"),
        ];
        let notes = dropped_turns_note(&db, &stamps).unwrap();
        assert!(notes.contains("daily/2026-01-02.md"), "{notes}");
        assert!(notes.contains(&format!("daily/{today}.md")), "{notes}");
    }

    /// Pointing at a file that is not there is worse than saying only that the turns did
    /// not fit, so each of the three ways there is nothing to point at gives `None`.
    #[test]
    fn nothing_is_pointed_at_when_there_is_nothing_there() {
        let (db, _root) = fixture("dropped-none");
        ensure(&db).unwrap();
        let (today, _) = db.local_now();

        // No day note written yet.
        assert!(dropped_turns_note(&db, &[format!("{today} 09:00:00")]).is_none());

        journal_exchange(&db, "a-chat", "HALCY", "q", "a").unwrap();
        // A date with no note of its own.
        assert!(dropped_turns_note(&db, &["2019-05-05 09:00:00".to_string()]).is_none());
        // Something that is not a timestamp at all is skipped, not guessed at.
        assert!(dropped_turns_note(&db, &["nonsense".to_string()]).is_none());

        // Journalling off: there is no readable copy to promise.
        db.set_setting(JOURNAL_SETTING, &serde_json::json!(false))
            .unwrap();
        assert!(dropped_turns_note(&db, &[format!("{today} 09:00:00")]).is_none());
    }

    /// The point of the feature: an ordinary exchange ends up as markdown in a folder the
    /// operator can open, with both halves of it readable.
    #[test]
    fn a_conversation_becomes_a_note_in_the_day_folder() {
        let (db, root) = fixture("journal");
        ensure(&db).unwrap();

        let name = journal_exchange(
            &db,
            "a-chat",
            "HALCY",
            "what is eating my disk?",
            "Your cache is 40GB.",
        )
        .unwrap();
        assert!(name.starts_with("daily/"), "filed under the day: {name}");

        let written = std::fs::read_to_string(root.join(&name)).unwrap();
        assert!(written.contains("what is eating my disk?"), "{written}");
        assert!(written.contains("Your cache is 40GB."), "{written}");
        assert!(
            written.contains("**HALCY:**"),
            "the agent is named: {written}"
        );
    }

    /// A second exchange joins the first rather than replacing it. Overwriting would lose
    /// the day, and losing the day silently is worse than never having written it.
    #[test]
    fn a_second_exchange_is_added_to_the_same_day() {
        let (db, root) = fixture("journal_append");
        ensure(&db).unwrap();

        let first =
            journal_exchange(&db, "a-chat", "HALCY", "first question", "first answer").unwrap();
        let second =
            journal_exchange(&db, "a-chat", "HALCY", "second question", "second answer").unwrap();
        assert_eq!(first, second, "the same day is the same note");

        let written = std::fs::read_to_string(root.join(&second)).unwrap();
        assert!(written.contains("first question"), "{written}");
        assert!(written.contains("second question"), "{written}");
    }

    /// Switched off means nothing is written at all -- not a shorter note, not an empty
    /// file. The setting is the consent, so it has to be the whole of it.
    #[test]
    fn journalling_off_writes_nothing() {
        let (db, root) = fixture("journal_off");
        ensure(&db).unwrap();
        db.set_setting(JOURNAL_SETTING, &serde_json::json!(false))
            .unwrap();

        assert!(journal_exchange(&db, "a-chat", "HALCY", "a question", "an answer").is_err());
        let daily = root.join("daily");
        let count = std::fs::read_dir(&daily).map(|d| d.count()).unwrap_or(0);
        assert_eq!(count, 0, "nothing was filed");
    }

    /// The point of the change: a long reply is written out in full. The readable copy
    /// being the incomplete one was the whole complaint.
    #[test]
    fn a_long_reply_is_written_out_in_full() {
        let (db, root) = fixture("journal_long");
        ensure(&db).unwrap();

        let huge = "x".repeat(20_000);
        let name = journal_exchange(&db, "a-chat", "HALCY", "go on", &huge).unwrap();
        let written = std::fs::read_to_string(root.join(&name)).unwrap();
        assert!(written.contains(&huge), "the reply is there word for word");
        assert!(!written.contains('…'), "and nothing was cut: {name}");
    }

    /// A day long enough to outgrow one note continues in the next rather than being
    /// truncated -- and every part stays small enough for the vault's own search to open.
    #[test]
    fn a_very_long_day_rolls_into_a_second_note() {
        let (db, root) = fixture("journal_roll");
        ensure(&db).unwrap();

        // Each exchange is a good fraction of the roll threshold, so this takes a handful
        // of turns rather than thousands.
        let chunk = "y".repeat(64 * 1024);
        let mut names = Vec::new();
        for _ in 0..8 {
            names.push(journal_exchange(&db, "a-chat", "HALCY", "go on", &chunk).unwrap());
        }

        let first = &names[0];
        let last = names.last().unwrap();
        assert_ne!(first, last, "the day rolled into another note: {names:?}");
        assert!(
            last.contains("-2") || last.contains("-3"),
            "numbered: {last}"
        );

        for name in &names {
            let size = std::fs::metadata(root.join(name)).unwrap().len();
            assert!(
                size < 512 * 1024,
                "{name} is {size} bytes -- the search would skip it"
            );
        }
    }

    /// What the HUD says under an answer starts here: every note priming pasted in is a note
    /// that was in front of the model, whether or not it used it.
    #[test]
    fn priming_reports_the_notes_it_loaded() {
        let (db, _root) = fixture("consulted");
        ensure(&db).unwrap();

        consulted::begin();
        let block = prime(&db);
        let notes = consulted::taken();

        let names: Vec<&str> = notes.iter().map(|c| c.note.as_str()).collect();
        assert_eq!(names, ALWAYS_LOADED.to_vec());
        assert!(
            notes.iter().all(|c| c.how == consulted::How::Primed),
            "priming is the reason these are here: {notes:?}"
        );
        assert!(
            block.contains("profile.md"),
            "and they really were pasted in"
        );
    }

    /// The check that keeps read_file's report honest: only files actually under the vault
    /// count as memory, and the answer must not depend on how the path was spelled.
    #[test]
    fn a_file_outside_the_vault_is_not_a_note() {
        let (db, root) = fixture("in_vault");
        ensure(&db).unwrap();
        let outside = root.parent().unwrap().join("memory.db");

        assert_eq!(
            note_in_vault(&db, &root.join("projects").join("..").join("profile.md")),
            Some("profile.md".to_string())
        );
        assert_eq!(note_in_vault(&db, &outside), None);
        assert_eq!(note_in_vault(&db, Path::new("/etc/hostname")), None);
    }

    #[test]
    fn a_new_vault_gets_a_starter_layout() {
        let (db, root) = fixture("starter");
        ensure(&db).unwrap();

        for note in ["INDEX.md", "profile.md", "machine.md"] {
            assert!(root.join(note).exists(), "{note} should exist");
        }
        for dir in ["projects", "daily", "archive"] {
            assert!(root.join(dir).is_dir(), "{dir}/ should exist");
        }

        let index = std::fs::read_to_string(root.join("INDEX.md")).unwrap();
        assert!(
            index.contains("[[profile]]"),
            "the index links notes together"
        );
    }

    #[test]
    fn an_existing_note_is_never_overwritten() {
        let (db, root) = fixture("adopt");
        ensure(&db).unwrap();
        std::fs::write(root.join("INDEX.md"), "# My own index\n").unwrap();

        ensure(&db).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("INDEX.md")).unwrap(),
            "# My own index\n",
            "adopting an existing vault must not clobber it"
        );
    }

    #[test]
    fn old_key_value_memories_are_copied_in_once() {
        let (db, root) = fixture("import");
        db.set_memory("favorite_editor", "helix", "general")
            .unwrap();
        ensure(&db).unwrap();

        let imported = std::fs::read_to_string(root.join("imported-memories.md")).unwrap();
        assert!(imported.contains("favorite_editor"));
        assert!(imported.contains("helix"));

        // The rows are left alone -- this is a copy, so a bad import loses nothing.
        assert_eq!(db.get_all_memories().unwrap().len(), 1);

        // And it doesn't happen twice.
        std::fs::write(root.join("imported-memories.md"), "edited by hand").unwrap();
        ensure(&db).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("imported-memories.md")).unwrap(),
            "edited by hand"
        );
    }

    #[test]
    fn priming_carries_the_index_and_the_always_loaded_notes() {
        let (db, root) = fixture("prime");
        ensure(&db).unwrap();
        std::fs::write(root.join("profile.md"), "# Profile\n\nPrefers helix.\n").unwrap();
        // Written by hand, which is an edit from outside the app; the operator keeps it.
        seal::accept(&db, "profile.md").unwrap();

        let block = prime(&db);
        assert!(block.contains("MEMORY VAULT"));
        assert!(
            block.contains("Prefers helix."),
            "the profile is loaded every turn"
        );
        assert!(block.contains("--- INDEX.md ---"));
    }

    #[test]
    fn priming_an_absent_vault_says_nothing_at_all() {
        let (db, _root) = fixture("no_vault");
        assert_eq!(
            prime(&db),
            "",
            "no vault means no vault section in the prompt"
        );
    }

    #[test]
    fn primed_notes_lists_exactly_what_prime_loads() {
        let (db, root) = fixture("primed_notes");
        assert!(
            primed_notes(&db).is_empty(),
            "no vault means no notes to report either"
        );

        ensure(&db).unwrap();
        assert_eq!(
            primed_notes(&db),
            vec![
                "INDEX.md",
                "profile.md",
                "machine.md",
                "goals.md",
                "self.md"
            ]
        );

        // A note the operator deleted is a note that did not load, so it must not be
        // claimed as part of the answer.
        std::fs::remove_file(root.join("machine.md")).unwrap();
        assert_eq!(
            primed_notes(&db),
            vec!["INDEX.md", "profile.md", "goals.md", "self.md"]
        );
    }

    #[test]
    fn an_oversized_note_is_truncated_rather_than_crowding_out_the_conversation() {
        let (db, root) = fixture("oversize");
        ensure(&db).unwrap();
        std::fs::write(root.join("profile.md"), "x".repeat(MAX_PRIMED_BYTES * 2)).unwrap();
        // Written by hand, which is an edit from outside the app; the operator keeps it.
        seal::accept(&db, "profile.md").unwrap();

        let block = prime(&db);
        assert!(
            block.contains("note truncated"),
            "an enormous note must not be pasted whole"
        );
        assert!(block.len() < MAX_PRIMED_BYTES * 2);
    }

    #[test]
    fn the_cut_never_lands_inside_a_character() {
        // A two-byte character sitting across the limit: slicing at the byte would panic,
        // and in a release build a panic ends the program on every turn until the note is
        // edited by hand.
        let (db, root) = fixture("oversize_multibyte");
        ensure(&db).unwrap();
        let note = format!(
            "{}{}",
            "x".repeat(MAX_PRIMED_BYTES - 1),
            "\u{00e9}".repeat(64)
        );
        assert!(!note.is_char_boundary(MAX_PRIMED_BYTES));
        std::fs::write(root.join("profile.md"), note).unwrap();
        // Written by hand, which is an edit from outside the app; the operator keeps it.
        seal::accept(&db, "profile.md").unwrap();

        let block = prime(&db);
        assert!(block.contains("note truncated"));
    }

    #[test]
    fn describing_the_vault_lists_its_notes_and_where_they_are() {
        let (db, root) = fixture("describe");
        ensure(&db).unwrap();
        std::fs::write(root.join("projects/aether1.md"), "# Aether1\n").unwrap();

        let described = describe(&db);
        assert!(described.contains("INDEX.md"));
        assert!(described.contains("projects/aether1.md"));
        assert!(described.contains(&root.display().to_string()));
    }

    #[test]
    fn describing_an_absent_vault_says_where_it_would_go() {
        let (db, root) = fixture("describe_absent");
        let described = describe(&db);
        assert!(described.contains("No memory vault yet"), "{described}");
        assert!(described.contains(&root.display().to_string()));
    }

    #[test]
    fn remember_appends_to_a_note_and_creates_the_vault_if_needed() {
        let (db, root) = fixture("remember");

        let note = remember(&db, "the laptop is called tycho").unwrap();
        assert_eq!(note, "memories.md");
        let contents = std::fs::read_to_string(root.join("memories.md")).unwrap();
        assert!(contents.contains("the laptop is called tycho"));

        remember(&db, "and it runs arch").unwrap();
        let contents = std::fs::read_to_string(root.join("memories.md")).unwrap();
        assert!(
            contents.contains("tycho"),
            "the earlier fact is still there"
        );
        assert!(contents.contains("arch"));
    }

    #[test]
    fn remembering_links_the_note_from_the_index() {
        let (db, root) = fixture("index_link");
        ensure(&db).unwrap();
        // An older vault, created before memories.md was part of the starter index.
        std::fs::write(root.join("INDEX.md"), "# Index\n\n- [[profile]]\n").unwrap();
        // Written by hand, which is an edit from outside the app; the operator keeps it.
        seal::accept(&db, "INDEX.md").unwrap();

        remember(&db, "the laptop is called tycho").unwrap();
        let index = std::fs::read_to_string(root.join("INDEX.md")).unwrap();
        assert!(
            index.contains("[[memories]]"),
            "a note the index never mentions is one nothing will look for: {index}"
        );

        // And it is not linked twice.
        remember(&db, "and it runs arch").unwrap();
        let index = std::fs::read_to_string(root.join("INDEX.md")).unwrap();
        assert_eq!(index.matches("[[memories]]").count(), 1);
    }

    #[test]
    fn note_paths_cannot_leave_the_vault() {
        let (db, root) = fixture("escape");
        for bad in [
            "../outside.md",
            "notes/../../outside.md",
            "/etc/passwd.md",
            "./sneaky.md",
        ] {
            assert!(resolve_note(&db, bad).is_err(), "{bad} should be refused");
        }

        let good = resolve_note(&db, "projects/aether1.md").unwrap();
        assert!(good.starts_with(&root));
    }

    /// A note name means the same thing on every machine the vault is carried to.
    ///
    /// Found by review on #323. The shape check split the name on `/` alone, so
    /// `..\outside.md` was one ordinary-looking component on Linux and a step out of the
    /// vault on Windows, where `Path::join` reads `\` as a separator -- and #323 had just
    /// removed the canonical containment check that used to catch it on the way past. The
    /// same name must be refused on both, because the operator's vault moves between his
    /// desktop and his laptops and a note cannot resolve differently on each.
    #[test]
    fn a_backslash_is_a_separator_too() {
        let (db, _root) = fixture("backslash");
        for bad in [
            "..\\outside.md",
            "notes\\..\\..\\outside.md",
            "\\\\server\\share\\outside.md",
            "C:outside.md",
        ] {
            assert!(resolve_note(&db, bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn only_markdown_counts_as_a_note() {
        let (db, _root) = fixture("md_only");
        assert!(resolve_note(&db, "profile.txt").is_err());
        assert!(resolve_note(&db, ".bashrc").is_err());
        assert!(resolve_note(&db, "profile.md").is_ok());
    }

    // ------------------------------------------------------ retrieval

    /// The acceptance test from the plan, written out: with two hundred notes, asking
    /// about one topic pulls that topic's note and not the ten most recent.
    ///
    /// The dailies are written *after* the topic note on purpose, so every one of them is
    /// more recent than the answer. If recency were doing any of the ranking this test
    /// would fail, which is the point of it.
    #[test]
    fn with_two_hundred_notes_a_topic_question_finds_the_topic_note() {
        let (db, root) = fixture("bulk");
        ensure(&db).unwrap();
        std::fs::create_dir_all(root.join("projects")).unwrap();
        std::fs::write(
            root.join("projects/sourdough.md"),
            "# Sourdough\n\nThe starter lives in the fridge and gets fed on Sundays.\n",
        )
        .unwrap();

        for n in 0..200 {
            std::fs::write(
                root.join(format!("daily/2026-01-{n:03}.md")),
                format!("# Day {n}\n\nOrdinary conversation. Nothing about baking at all.\n"),
            )
            .unwrap();
        }

        let results = search::search(&db, "sourdough starter");
        assert!(results.scanned > 200, "scanned {}", results.scanned);
        assert_eq!(
            results.hits.first().map(|h| h.note.as_str()),
            Some("projects/sourdough.md"),
            "got {:?}",
            results.hits.iter().map(|h| &h.note).collect::<Vec<_>>()
        );
    }

    /// And the shortlist stays a shortlist: a word every note contains must not return
    /// every note.
    #[test]
    fn a_search_returns_a_shortlist_rather_than_the_whole_vault() {
        let (db, root) = fixture("shortlist");
        ensure(&db).unwrap();
        for n in 0..50 {
            std::fs::write(
                root.join(format!("daily/day-{n:03}.md")),
                "# Day\n\nTelemetry looked normal.\n",
            )
            .unwrap();
        }
        let results = search::search(&db, "telemetry");
        assert!(results.hits.len() <= 8, "{} hits", results.hits.len());
        assert!(results.scanned >= 50);
    }

    #[test]
    fn a_search_that_finds_nothing_says_so_rather_than_inventing_something() {
        let (db, _) = fixture("empty_search");
        ensure(&db).unwrap();
        let results = search::search(&db, "sourdough");
        assert!(results.hits.is_empty());
        let rendered = search::render(&db, "sourdough", &results);
        assert!(rendered.contains("No note matches"), "{rendered}");
    }

    // ---------------------------------------------------- consolidation

    #[test]
    fn a_handful_of_daily_notes_is_not_worth_mentioning() {
        let (db, root) = fixture("quiet");
        ensure(&db).unwrap();
        for n in 0..3 {
            std::fs::write(root.join(format!("daily/day-{n}.md")), "# Day\n").unwrap();
        }
        assert!(!prime(&db).contains("CONSOLIDATION"));
    }

    /// Once the dailies are where things are being remembered -- which is the opposite of
    /// what they are for -- the prompt says so, once, and says not to interrupt over it.
    #[test]
    fn a_pile_of_daily_notes_prompts_consolidation_without_nagging() {
        let (db, root) = fixture("pile");
        ensure(&db).unwrap();
        for n in 0..30 {
            std::fs::write(root.join(format!("daily/day-{n:03}.md")), "# Day\n").unwrap();
        }
        let primed = prime(&db);
        assert!(primed.contains("CONSOLIDATION"), "{primed}");
        assert!(primed.contains("30 notes"), "{primed}");
        assert!(primed.contains("Do not interrupt"), "{primed}");
    }

    // --------------------------------------------------------- archive

    #[test]
    fn archiving_moves_a_note_and_marks_it_in_the_index() {
        let (db, root) = fixture("archive");
        ensure(&db).unwrap();
        std::fs::write(root.join("projects/sourdough.md"), "# Sourdough\n").unwrap();
        link_from_index(&db, &root, "sourdough", "the starter");

        let destination = archive(&db, "projects/sourdough.md").unwrap();
        assert_eq!(destination, "archive/projects/sourdough.md");
        assert!(!root.join("projects/sourdough.md").exists());
        assert!(root.join(&destination).exists());

        // The line stays -- wiki links resolve by name, so it still works -- but it says
        // what happened.
        let index = std::fs::read_to_string(root.join("INDEX.md")).unwrap();
        assert!(index.contains("[[sourdough]]"), "{index}");
        assert!(index.contains("(archived)"), "{index}");
    }

    /// Nothing archives the map or the two notes loaded every turn: those get corrected,
    /// not filed away.
    #[test]
    fn the_always_loaded_notes_are_never_archived() {
        let (db, _) = fixture("core");
        ensure(&db).unwrap();
        for note in ["INDEX.md", "profile.md", "machine.md"] {
            let refused = archive(&db, note).unwrap_err();
            assert!(refused.contains("write_note"), "{refused}");
        }
    }

    #[test]
    fn archiving_the_same_name_twice_does_not_overwrite_the_first() {
        let (db, root) = fixture("collide");
        ensure(&db).unwrap();
        std::fs::write(root.join("notes.md"), "first").unwrap();
        assert_eq!(archive(&db, "notes.md").unwrap(), "archive/notes.md");

        std::fs::write(root.join("notes.md"), "second").unwrap();
        assert_eq!(archive(&db, "notes.md").unwrap(), "archive/notes-2.md");

        assert_eq!(
            std::fs::read_to_string(root.join("archive/notes.md")).unwrap(),
            "first"
        );
    }

    #[test]
    fn an_archive_can_be_undone() {
        let (db, root) = fixture("unarchive");
        ensure(&db).unwrap();
        std::fs::write(root.join("projects/old.md"), "# Old\n").unwrap();

        let destination = archive(&db, "projects/old.md").unwrap();
        unarchive(&db, &destination, "projects/old.md").unwrap();

        assert!(root.join("projects/old.md").exists());
        assert!(!root.join(&destination).exists());
    }

    /// Undo must not clobber a note that came back by another route while the archive sat
    /// there -- the whole reason archiving exists is that memory is not ours to destroy.
    #[test]
    fn undoing_an_archive_refuses_to_overwrite_a_note_written_since() {
        let (db, root) = fixture("unarchive_clash");
        ensure(&db).unwrap();
        std::fs::write(root.join("projects/old.md"), "original").unwrap();
        let destination = archive(&db, "projects/old.md").unwrap();
        std::fs::write(root.join("projects/old.md"), "written since").unwrap();

        let refused = unarchive(&db, &destination, "projects/old.md").unwrap_err();
        assert!(refused.contains("exists again"), "{refused}");
        assert_eq!(
            std::fs::read_to_string(root.join("projects/old.md")).unwrap(),
            "written since"
        );
    }

    #[test]
    fn an_already_archived_note_is_not_archived_again() {
        let (db, root) = fixture("double");
        ensure(&db).unwrap();
        std::fs::write(root.join("x.md"), "x").unwrap();
        let destination = archive(&db, "x.md").unwrap();
        let refused = archive(&db, &destination).unwrap_err();
        assert!(refused.contains("already archived"), "{refused}");
    }
}

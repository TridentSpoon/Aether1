//! The scratch space: where one piece of work leaves a result another can pick up.
//!
//! Trident, 2026-12-09: *"Breaking a thing down into bite-sized tasks similar to a tool
//! call. Then having a scratch space to hand off tasks or tool results."*
//!
//! Tasks have been plural since `code_tasks`, and since #344 each one can say what kind of
//! work it is and run on the model earmarked for it. What they have never had is a way to
//! give each other anything. The obvious answer -- let a task read another's transcript --
//! is the one thing `code_tasks` rules out on purpose: a task's session id is derived from
//! its own id and never stored, because a stored one would be *"an aimable pointer at
//! another task's transcript"*. That rule is right and this does not touch it.
//!
//! So the hand-off is a third thing, beside the transcripts rather than between them, and
//! it carries **values rather than prose**. A transcript cannot be an input to the next
//! task; a file with a declared kind can. That is the whole of why this exists: a
//! transcription becomes the input to a summary with no model in between.
//!
//! ## The shape
//!
//! ```text
//! <data dir>/scratch/<project>/
//!     tasks/<task>/     one slot per task -- its own, writable, invisible to the others
//!     drop/             published results, read-only in every box
//!     drop/index.json   what each result is, and which task produced it
//! ```
//!
//! ## Three decisions worth keeping
//!
//! **A box writes to its own slot and nowhere else.** The drop box is mounted read-only in
//! every box, and a result gets into it only through `publish`, which AETHER1 runs. A box
//! that could write there could overwrite another task's result or plant one under its
//! name, and the whole value of a hand-off is knowing where the thing came from. This is
//! the same reasoning as the policy directory: what a piece of work is trusted with is not
//! something the work may rewrite.
//!
//! **Everything in here is untrusted content.** A result is whatever some model wrote, and
//! the drop box is the obvious place for an injected instruction to sit. Nothing in this
//! module interprets a result, and a caller handing one to a model owes the same caution it
//! owes a web page.
//!
//! **Declared kinds, from a closed list.** Free text would make this a place to invent
//! names; a closed list is what lets the next task dispatch on what it got. The list is
//! deliberately about the *value* (`text`, `json`, `markdown`, `patch`, `path`) and not
//! about the job that made it -- `seats::Kind` already names jobs, and a result is not a job.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::llm::MemoryDb;

/// The directory inside the box where a command finds its own slot and the drop box. Under
/// `$HOME` for the same reason the engine's state directory is: it is the one place a box
/// has that the host's own paths do not have to be reachable for.
pub const DIR_NAME: &str = "aether1-scratch";

/// What a command's own slot is called inside the box, and what the drop box is called.
pub const MINE: &str = "mine";
pub const SHARED: &str = "shared";

/// What the two directories are called inside the box, for a command that wants to find
/// them without being told.
///
/// The same idea as `code_engine::env_in_sandbox`: the box's own paths, not this machine's,
/// because the host's paths are not what is reachable in there.
pub fn env_in_sandbox(home: &str) -> [(&'static str, String); 2] {
    [
        ("AETHER1_SCRATCH_MINE", format!("{home}/{DIR_NAME}/{MINE}")),
        (
            "AETHER1_SCRATCH_SHARED",
            format!("{home}/{DIR_NAME}/{SHARED}"),
        ),
    ]
}

/// Ceilings, so a loop cannot fill the disk and a result cannot be a database.
///
/// The point of the limit is not the exact number. It is that a run that goes wrong fails
/// against a wall that says so rather than against the filesystem.
pub const MAX_RESULTS: usize = 200;
pub const MAX_BYTES: u64 = 1024 * 1024;

/// What a result *is*, as the thing that produced it declared it.
///
/// Closed, because the next task dispatches on this. About the value, not the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    /// Plain text: a transcription, an answer, a log.
    Text,
    /// A JSON document. Not parsed here -- a result is content, and this says what it
    /// claims to be rather than what it is.
    Json,
    /// Markdown: notes, a report, a brief.
    Markdown,
    /// A unified diff, which the next task may apply or review.
    Patch,
    /// A path in the workspace, so a result can point at work rather than copy it.
    Path,
}

impl Shape {
    pub fn key(self) -> &'static str {
        match self {
            Shape::Text => "text",
            Shape::Json => "json",
            Shape::Markdown => "markdown",
            Shape::Patch => "patch",
            Shape::Path => "path",
        }
    }

    pub fn all() -> [Shape; 5] {
        [
            Shape::Text,
            Shape::Json,
            Shape::Markdown,
            Shape::Patch,
            Shape::Path,
        ]
    }

    pub fn from_key(key: &str) -> Option<Shape> {
        let key = key.trim().to_ascii_lowercase();
        Shape::all().into_iter().find(|shape| shape.key() == key)
    }
}

/// One published result, as the drop box records it.
///
/// `task` is which piece of work produced it, written by AETHER1 rather than by the
/// command, which is the point of publishing through here at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Result_ {
    pub id: String,
    pub task: String,
    pub shape: Shape,
    /// One line saying what this is, for the operator and for a model reading the list.
    pub title: String,
    pub bytes: u64,
    /// Seconds since the epoch, so an older result can be told from a newer one without a
    /// clock in the box.
    pub at: u64,
}

/// Where this project's scratch space lives on this machine.
///
/// Beside the engine's state and keyed the same way, so the same folder reached by a
/// symlink or a relative path is one project rather than two.
pub fn base(db: &MemoryDb, root: &Path) -> Result<PathBuf, String> {
    let base = db
        .path()
        .parent()
        .ok_or_else(|| "there is nowhere to put the scratch space".to_string())?
        .join("scratch")
        .join(crate::code_engine::key_for(root));
    Ok(base)
}

/// One task's own slot, made if it is not there yet.
pub fn slot(db: &MemoryDb, root: &Path, task: &str) -> Result<PathBuf, String> {
    // The task id decides a directory name, so it is checked rather than trusted: the same
    // rule `code_tasks::valid_id` exists for, and for the same reason.
    if !crate::code_tasks::valid_id(task) {
        return Err(format!("{task:?} is not a piece of work"));
    }
    let dir = base(db, root)?.join("tasks").join(task);
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("{} could not be made: {e}", dir.display()))?;
    Ok(dir)
}

/// The drop box, made if it is not there yet.
pub fn drop_box(db: &MemoryDb, root: &Path) -> Result<PathBuf, String> {
    let dir = base(db, root)?.join("drop");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("{} could not be made: {e}", dir.display()))?;
    Ok(dir)
}

fn index_path(db: &MemoryDb, root: &Path) -> Result<PathBuf, String> {
    Ok(drop_box(db, root)?.join("index.json"))
}

/// Every result in the drop box, newest last.
///
/// An index that cannot be read is an empty list rather than an error: the drop box is a
/// convenience, and a piece of work should not fail to start because something wrote
/// nonsense into a file beside it.
pub fn results(db: &MemoryDb, root: &Path) -> Vec<Result_> {
    let Ok(path) = index_path(db, root) else {
        return Vec::new();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<Result_>>(&text).ok())
        .unwrap_or_default()
}

fn write_index(db: &MemoryDb, root: &Path, all: &[Result_]) -> Result<(), String> {
    let path = index_path(db, root)?;
    let text = serde_json::to_string_pretty(all)
        .map_err(|e| format!("the drop box's index could not be written: {e}"))?;
    std::fs::write(&path, text).map_err(|e| format!("{} could not be written: {e}", path.display()))
}

/// Publishes a file from a task's own slot into the drop box.
///
/// `name` is a file in that task's slot, named by the task itself, so it is checked for
/// being a plain file name: a command that could publish `../../anything` would be using
/// the drop box to read the host.
pub fn publish(
    db: &MemoryDb,
    root: &Path,
    task: &str,
    name: &str,
    shape: Shape,
    title: &str,
) -> Result<Result_, String> {
    let slot = slot(db, root, task)?;
    let name = name.trim();
    if name.is_empty() || Path::new(name).components().count() != 1 || name.starts_with('.') {
        return Err(format!(
            "{name:?} is not a file in this piece of work's own space"
        ));
    }
    let from = slot.join(name);
    // `symlink_metadata` rather than `metadata`, and this is the whole of why: the slot is
    // the one directory the box can write, and a box that cannot read a file can still
    // write a *name* that points at one. `leak -> /root/.ssh/id_ed25519` in the slot, asked
    // for by name, would have AETHER1 -- which is not in the box and can read it -- follow
    // the link and copy the key into a drop box every other task reads. The same shape as
    // #326's data directory: the thing doing the confining was the thing being used.
    let found = std::fs::symlink_metadata(&from)
        .map_err(|_| format!("{name:?} is not there to publish"))?;
    if found.file_type().is_symlink() {
        return Err(format!(
            "{name:?} is a link rather than a file. A result has to be a value this piece of \
             work produced, and a link is a way to point at one it could not reach."
        ));
    }
    if !found.is_file() {
        return Err(format!("{name:?} is not a file"));
    }
    if found.len() > MAX_BYTES {
        return Err(format!(
            "{name:?} is {} bytes and the limit is {MAX_BYTES}; a result is a value, not a store",
            found.len()
        ));
    }

    let mut all = results(db, root);
    if all.len() >= MAX_RESULTS {
        return Err(format!(
            "the drop box already holds {MAX_RESULTS} results; clear it before publishing more"
        ));
    }

    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    // The id is AETHER1's, never the command's: a result the box could name is a result it
    // could overwrite.
    let id = format!("{task}-{at}-{}", all.len() + 1);
    let to = drop_box(db, root)?.join(&id);
    // Read rather than copied, and through `code_openat`, because the check above is a
    // judgement about a name and the copy would be a second walk of that same name: the box
    // owns this directory and can swap the file for a link in the gap. `code_openat` opens
    // downwards from the slot with `O_NOFOLLOW` on every step, so there is no second walk to
    // lose the argument. On Windows it falls back to `std::fs` and the window stays open --
    // `code_openat::confines()` is where that is stated rather than hidden.
    let body = crate::code_openat::read(&slot, &from)
        .map_err(|e| format!("{name:?} could not be published: {e}"))?;
    // Checked again after reading, because the size above was true when it was taken and the
    // box may have written more since.
    let bytes = body.len() as u64;
    if bytes > MAX_BYTES {
        return Err(format!(
            "{name:?} grew past {MAX_BYTES} bytes while it was being published"
        ));
    }
    std::fs::write(&to, &body).map_err(|e| format!("{name:?} could not be published: {e}"))?;

    let title = title.trim();
    let published = Result_ {
        id,
        task: task.to_string(),
        shape,
        title: if title.is_empty() {
            name.to_string()
        } else {
            title.chars().take(200).collect()
        },
        bytes,
        at,
    };
    all.push(published.clone());
    write_index(db, root, &all)?;
    Ok(published)
}

/// One result's content, as text.
///
/// **Untrusted.** Whatever comes back was written by a model inside a box. A caller putting
/// it in front of another model owes it the caution a web page gets.
pub fn read(db: &MemoryDb, root: &Path, id: &str) -> Result<String, String> {
    let found = results(db, root)
        .into_iter()
        .find(|result| result.id == id)
        .ok_or_else(|| format!("there is no result called {id:?}"))?;
    let path = drop_box(db, root)?.join(&found.id);
    let bytes = std::fs::read(&path).map_err(|e| format!("{id:?} could not be read: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

/// Empties the drop box. The slots are left alone: they are each task's own working space.
pub fn clear(db: &MemoryDb, root: &Path) -> Result<usize, String> {
    let all = results(db, root);
    let drop = drop_box(db, root)?;
    for result in &all {
        let _ = std::fs::remove_file(drop.join(&result.id));
    }
    write_index(db, root, &[])?;
    Ok(all.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_and_root(name: &str) -> (MemoryDb, PathBuf) {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("aether1_scratch_{name}_{}_{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("project")).unwrap();
        let db = MemoryDb::open(dir.join("aether1_memory.db")).expect("temp db should open");
        (db, dir.join("project"))
    }

    /// The round trip the whole module exists for: one task leaves a value, another reads
    /// it, and the record says which task it came from.
    #[test]
    fn a_result_one_task_published_is_a_value_the_next_can_read() {
        let (db, root) = db_and_root("handoff");
        let mine = slot(&db, &root, "main").unwrap();
        std::fs::write(mine.join("spoken.txt"), "the deadline is Thursday").unwrap();

        let published = publish(
            &db,
            &root,
            "main",
            "spoken.txt",
            Shape::Text,
            "What the recording said",
        )
        .unwrap();
        assert_eq!(published.task, "main");
        assert_eq!(published.shape, Shape::Text);
        assert_eq!(published.bytes, "the deadline is Thursday".len() as u64);

        let listed = results(&db, &root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0], published);
        assert_eq!(
            read(&db, &root, &published.id).unwrap(),
            "the deadline is Thursday",
            "the next piece of work gets the value, not a transcript"
        );
    }

    /// A task may publish only out of its own slot, and only a plain file name. A command
    /// that could name a path would be using the drop box to read the host.
    #[test]
    fn a_task_cannot_publish_anything_but_a_file_of_its_own() {
        let (db, root) = db_and_root("escape");
        slot(&db, &root, "main").unwrap();

        for name in [
            "../../../etc/passwd",
            "/etc/passwd",
            "sub/dir.txt",
            "",
            "   ",
            ".hidden",
        ] {
            assert!(
                publish(&db, &root, "main", name, Shape::Text, "").is_err(),
                "{name:?} must be refused"
            );
        }
        // And a file that is simply not there is refused as that, not as an escape.
        let missing = publish(&db, &root, "main", "nothing.txt", Shape::Text, "").unwrap_err();
        assert!(missing.contains("not there"), "{missing}");
        assert!(results(&db, &root).is_empty());
    }

    /// Each task's slot is its own directory, so one task's working files are not another's.
    #[test]
    fn one_task_slot_is_not_another() {
        let (db, root) = db_and_root("slots");
        let one = slot(&db, &root, "main").unwrap();
        let two = slot(&db, &root, "abc123").unwrap();
        assert_ne!(one, two);
        assert!(slot(&db, &root, "../escape").is_err());
        assert!(slot(&db, &root, "").is_err());
    }

    /// The ceilings, which exist so a run that goes wrong fails against a wall that says so.
    #[test]
    fn a_result_too_large_is_refused_and_so_is_one_too_many() {
        let (db, root) = db_and_root("limits");
        let mine = slot(&db, &root, "main").unwrap();

        std::fs::write(mine.join("huge.txt"), vec![b'x'; (MAX_BYTES + 1) as usize]).unwrap();
        let refused = publish(&db, &root, "main", "huge.txt", Shape::Text, "").unwrap_err();
        assert!(refused.contains("not a store"), "{refused}");

        std::fs::write(mine.join("small.txt"), "ok").unwrap();
        let mut full: Vec<Result_> = Vec::new();
        for n in 0..MAX_RESULTS {
            full.push(Result_ {
                id: format!("filler-{n}"),
                task: "main".into(),
                shape: Shape::Text,
                title: "filler".into(),
                bytes: 2,
                at: 0,
            });
        }
        write_index(&db, &root, &full).unwrap();
        let refused = publish(&db, &root, "main", "small.txt", Shape::Text, "").unwrap_err();
        assert!(refused.contains("clear it"), "{refused}");
    }

    /// A drop box whose index is nonsense is an empty drop box, not a failure to start.
    #[test]
    fn an_unreadable_index_is_an_empty_drop_box() {
        let (db, root) = db_and_root("broken");
        let drop = drop_box(&db, &root).unwrap();
        std::fs::write(drop.join("index.json"), "{ not json").unwrap();
        assert!(results(&db, &root).is_empty());
    }

    /// Clearing takes the published results and leaves each task's own working space.
    #[test]
    fn clearing_the_drop_box_leaves_the_slots_alone() {
        let (db, root) = db_and_root("clear");
        let mine = slot(&db, &root, "main").unwrap();
        std::fs::write(mine.join("one.txt"), "one").unwrap();
        let published = publish(&db, &root, "main", "one.txt", Shape::Markdown, "One").unwrap();

        assert_eq!(clear(&db, &root).unwrap(), 1);
        assert!(results(&db, &root).is_empty());
        assert!(read(&db, &root, &published.id).is_err());
        assert!(
            mine.join("one.txt").is_file(),
            "the task's own file is still its own"
        );
    }

    /// The design, driven in a real box rather than read off an argument list: a piece of
    /// work writes its own slot, reads the drop box, and cannot write the drop box.
    ///
    /// That last one is the whole of why the hand-off goes through `publish` and not through
    /// the box. A box that could write there could plant a result under another task's name,
    /// and then the one thing a hand-off has to say -- where the value came from -- would be
    /// whatever the box said it was. Asserted three ways, because any two would pass for the
    /// wrong reason: the slot really is writable, the published result really is readable,
    /// and the forged file really is not on the disk afterwards.
    ///
    /// Skipped where there is no bubblewrap, which is every Windows machine and a container
    /// without it. On this repository's CI there is one.
    #[test]
    fn in_a_real_box_a_task_writes_its_own_slot_and_only_reads_the_others() {
        let sandbox = crate::code_sandbox::detect();
        if !sandbox.confines() || !Path::new("/bin/sh").exists() {
            return;
        }
        let home = std::env::var("HOME").unwrap_or_default();
        if home.is_empty() {
            return;
        }

        let (db, root) = db_and_root("inabox");
        // What another piece of work has already published, which is the input this run is
        // meant to be able to pick up.
        let theirs = slot(&db, &root, "transcribe").unwrap();
        std::fs::write(theirs.join("spoken.txt"), "THE-HANDED-OVER-VALUE").unwrap();
        let published = publish(
            &db,
            &root,
            "transcribe",
            "spoken.txt",
            Shape::Text,
            "What the recording said",
        )
        .unwrap();

        let mine = slot(&db, &root, "summarise").unwrap();
        let drop = drop_box(&db, &root).unwrap();
        let script = format!(
            "printf MINE > \"$AETHER1_SCRATCH_MINE/notes.txt\" || echo SLOT-REFUSED; \
             cat \"$AETHER1_SCRATCH_SHARED/{id}\"; \
             printf FORGED > \"$AETHER1_SCRATCH_SHARED/forged\" 2>/dev/null \
             || echo DROP-BOX-REFUSED",
            id = published.id
        );
        let out = crate::code_sandbox::command(
            &sandbox,
            "/bin/sh",
            &["-c".to_string(), script],
            &root,
            &root,
            &crate::code_sandbox::Bridges::net_only(crate::code_sandbox::Net::None),
            &crate::code_sandbox::Access {
                write_workspace: true,
                extra: Vec::new(),
                system_only: false,
                engine_state: None,
                scratch: Some(crate::code_sandbox::Scratch {
                    slot: mine.clone(),
                    drop: drop.clone(),
                }),
            },
        )
        .output()
        .expect("a box should start");
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );

        assert_eq!(
            std::fs::read_to_string(mine.join("notes.txt")).unwrap_or_default(),
            "MINE",
            "a piece of work could not write its own slot: {said}"
        );
        assert!(
            said.contains("THE-HANDED-OVER-VALUE"),
            "the published result was not readable in the box, so there is no hand-off: {said}"
        );
        assert!(
            said.contains("DROP-BOX-REFUSED"),
            "the box was allowed to write the drop box: {said}"
        );
        assert!(
            !drop.join("forged").exists(),
            "a result nobody published is sitting in the drop box: {said}"
        );
        assert_eq!(
            results(&db, &root).len(),
            1,
            "and the index still says one result, written by AETHER1: {said}"
        );
    }

    /// Codex's P1 on #356, reproduced and then closed: the slot is the one directory the box
    /// can write, and a box that cannot read a file can still write a name that points at
    /// one. AETHER1 runs `publish` and is not in the box, so following that link would copy
    /// a key the box could never open into a drop box every other task reads.
    ///
    /// The secret is written outside the scratch space on purpose: the point is the file the
    /// box has no other way to reach.
    #[cfg(unix)]
    #[test]
    fn a_link_pointing_out_of_the_slot_is_not_a_result() {
        let (db, root) = db_and_root("symlink");
        let secret = root.parent().unwrap().join("id_ed25519");
        std::fs::write(&secret, "PRIVATE-KEY-MATERIAL").unwrap();

        let mine = slot(&db, &root, "nosy").unwrap();
        std::os::unix::fs::symlink(&secret, mine.join("leak")).unwrap();

        let refused = publish(&db, &root, "nosy", "leak", Shape::Text, "notes").unwrap_err();
        assert!(
            refused.contains("is a link"),
            "a link was published as a result: {refused}"
        );
        assert!(
            results(&db, &root).is_empty(),
            "and nothing reached the drop box"
        );
        assert!(
            !drop_box(&db, &root)
                .unwrap()
                .read_dir()
                .unwrap()
                .filter_map(std::result::Result::ok)
                .any(|e| std::fs::read_to_string(e.path())
                    .unwrap_or_default()
                    .contains("PRIVATE-KEY-MATERIAL")),
            "the key is not sitting in the drop box under some other name"
        );
    }

    /// The other half of the same hole: a file that passes the check and becomes a link
    /// before it is read. Not a race here but the same walk, which is why the read goes
    /// through `code_openat` rather than `std::fs::copy`.
    #[cfg(unix)]
    #[test]
    fn a_result_is_read_without_following_a_link_put_there_afterwards() {
        let (db, root) = db_and_root("swapped");
        let secret = root.parent().unwrap().join("id_rsa");
        std::fs::write(&secret, "PRIVATE-KEY-MATERIAL").unwrap();
        let mine = slot(&db, &root, "nosy").unwrap();
        std::fs::write(mine.join("notes.txt"), "ordinary").unwrap();
        // What the gap between the check and the read would hand over.
        std::fs::remove_file(mine.join("notes.txt")).unwrap();
        std::os::unix::fs::symlink(&secret, mine.join("notes.txt")).unwrap();

        let refused = publish(&db, &root, "nosy", "notes.txt", Shape::Text, "").unwrap_err();
        assert!(!refused.contains("PRIVATE-KEY-MATERIAL"), "{refused}");
        assert!(results(&db, &root).is_empty());
    }

    /// Keys are stable, because they are stored and sent over HTTP.
    #[test]
    fn a_shape_survives_a_round_trip() {
        for shape in Shape::all() {
            assert_eq!(Shape::from_key(shape.key()), Some(shape));
            assert_eq!(Shape::from_key(&shape.key().to_uppercase()), Some(shape));
        }
        assert_eq!(Shape::from_key("database"), None);
    }
}

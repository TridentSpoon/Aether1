//! A way back, taken before the agent starts changing things.
//!
//! Giving a model a shell inside a sandbox settles what it can reach. It does not settle
//! what it can ruin inside the one folder it is *supposed* to reach, and that folder is the
//! operator's real work. The old answer to that was a table of refused `git` subcommands --
//! no `reset`, no `clean`, no `checkout` -- which stopped being enforceable the moment the
//! sandbox got a shell, because a shell can run git. A guard that can be walked around is
//! worse than none: it reads as protection and is not.
//!
//! So the guarantee moves from "it cannot destroy your work" to **"whatever it does, you
//! can put it back"**, which is both true and stronger.
//!
//! A checkpoint is a real commit object holding the whole working tree -- tracked files,
//! untracked files, staged and unstaged alike -- parented on HEAD and pointed at by a ref
//! under `refs/aether1/checkpoints/`. Taking one does not stage anything, does not touch
//! HEAD, does not move a branch and is invisible to `git status`: the snapshot is assembled
//! in memory and the operator's own index is never opened for writing. Nothing they had in
//! flight is disturbed by being backed up.
//!
//! Restoring is deliberately additive: files the checkpoint held are written back, and files
//! that did not exist then are left alone and named in the report. A revert that deleted
//! things would be one more way to lose work, which is the opposite of the point.
//!
//! A folder that is not a git repository gets no checkpoint and is told so rather than
//! quietly going unprotected.
//!
//! ## None of this runs git
//!
//! Trident, 2026-12-23: *"Can she not just run it on her own systems using the Git Local
//! system ... and being compatible to upload/clone to Github or other git based sites."*
//!
//! Every object, tree, commit and ref here is written by **`gix` (gitoxide), a git
//! implementation compiled into this binary** -- so an operator who has never installed git
//! still has a way back, which is the whole reason it moved: the git-binary version failed
//! outright on such a machine and reported no checkpoints, which reads exactly like "none
//! taken yet". The format is not a lookalike. Driven 2026-12-23: a repository written with
//! no git present is read by `git log`, passes `git fsck --strict`, pushes to a real remote
//! and clones back with history intact, and the tests here use real git as the oracle for
//! exactly that reason.
//!
//! **What did not move is the network.** gitoxide's own crate-status has `clone` and `fetch`
//! ticked and `push` unticked, at the porcelain and the protocol layer both (checked
//! 2026-12-23), so pushing stays with the operator's git behind the approval it already has
//! in `code_workspace`. That is the split Trident chose on 2026-12-23: *pure Rust local,
//! system git to push*.

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;

/// Where checkpoint refs live. Outside `refs/heads` and `refs/tags`, so they are not
/// branches to be pushed, do not show up in `git branch`, and cannot be confused with the
/// operator's own history.
const REF_PREFIX: &str = "refs/aether1/checkpoints";

/// One checkpoint, as the operator sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checkpoint {
    /// The full ref, which is also how it is named back to `revert`.
    pub reference: String,
    /// When it was taken, as git formats it.
    pub when: String,
}

/// Read-only account of what an additive restore will touch.
#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub reference: String,
    pub when: String,
    pub restore_files: usize,
    pub changed_files: Vec<String>,
    pub leave_alone: Vec<String>,
    pub fingerprint: String,
}

fn selected(root: &Path, reference: Option<&str>) -> Result<Checkpoint, String> {
    match reference {
        Some(r) => list(root)?
            .into_iter()
            .find(|c| c.reference == r || c.reference.ends_with(&format!("/{r}")))
            .ok_or_else(|| format!("there is no checkpoint called {r}")),
        None => latest(root)?.ok_or_else(|| {
            "there are no checkpoints in this folder yet. One is taken before AETHER CODE first changes anything."
                .to_string()
        }),
    }
}

pub fn preview(root: &Path, reference: Option<&str>) -> Result<Preview, String> {
    let target = selected(root, reference)?;
    let repo = open(root)?;
    let held = held_by(&repo, &target.reference)?;
    let now = staged_blobs(&repo, root, Store::HashOnly)?;

    // `git diff --name-only <ref> --` in two lines: a path the checkpoint held whose content
    // on disk now hashes to something else, or which is gone.
    let held_by_path: std::collections::BTreeMap<&str, gix::ObjectId> = held
        .iter()
        .map(|(path, oid)| (path.as_str(), *oid))
        .collect();
    let now_by_path: std::collections::BTreeMap<String, gix::ObjectId> = now
        .iter()
        .filter_map(|(path, _, oid)| {
            Some((
                gix::bstr::ByteSlice::to_str(path.as_slice())
                    .ok()?
                    .to_string(),
                *oid,
            ))
        })
        .collect();

    let changed_files: Vec<String> = held_by_path
        .iter()
        .filter(|(path, oid)| now_by_path.get(**path) != Some(oid))
        .map(|(path, _)| path.to_string())
        .collect();
    let leave_alone: Vec<String> = now_by_path
        .keys()
        .filter(|path| !held_by_path.contains_key(path.as_str()))
        .cloned()
        .collect();

    let fingerprint = workspace_fingerprint(&target.reference, &now_by_path);
    Ok(Preview {
        reference: target.reference,
        when: target.when,
        restore_files: held.len(),
        changed_files,
        leave_alone,
        fingerprint,
    })
}

/// Binds a preview to the working tree it described.
///
/// Every path and the id of its content, so this moves when a byte of any file moves --
/// including a file git is not tracking, which is the case the old `git diff` version had to
/// hash separately. The ids are already computed by then, so this is a hash of hashes.
fn workspace_fingerprint(
    reference: &str,
    now: &std::collections::BTreeMap<String, gix::ObjectId>,
) -> String {
    let mut hash = Sha256::new();
    hash.update(reference.as_bytes());
    for (path, oid) in now {
        hash.update(path.as_bytes());
        hash.update(oid.as_bytes());
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn revert_if_unchanged(
    root: &Path,
    reference: &str,
    fingerprint: &str,
) -> Result<String, String> {
    let current = preview(root, Some(reference))?;
    if current.fingerprint != fingerprint {
        return Err(
            "the project changed since the restore preview -- review it again before restoring"
                .into(),
        );
    }
    revert(root, Some(reference))
}

/// Whether a checkpoint can be taken here.
///
/// **This used to have a third answer, `NoGit`, and it is gone because it is no longer
/// true.** Taking, listing, previewing and restoring a checkpoint are all done by `gix`
/// now, so a machine with no git takes checkpoints like any other and telling the operator
/// that there is "no way back" there would be false. The one question left is whether the
/// folder is a repository at all.
///
/// Git is still what *pushes* -- gitoxide cannot (its own crate-status has `push` unticked
/// at the porcelain and protocol layers both, checked 2026-12-23) -- but pushing is the
/// operator's own approved call in `code_workspace`, not this module's business.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Readiness {
    /// The folder is a repository. Checkpoints work -- **with or without git installed**.
    Ready,
    /// The folder is not a repository, so there is nowhere to put a checkpoint.
    NotARepo,
}

/// Where an operator gets git, said once. Trident sent this link on 2026-12-23.
pub const WHERE_GIT_COMES_FROM: &str = "https://git-scm.com/install/";

impl Readiness {
    /// The sentence to put in front of the operator, or `None` when all is well.
    pub fn why_not(&self) -> Option<String> {
        match self {
            Readiness::Ready => None,
            Readiness::NotARepo if git_present() => Some(
                "this project folder is not a git repository, so there is no way back from a \
                 change AETHER CODE makes. `git init` in it is enough."
                    .to_string(),
            ),
            // Worth saying separately: the advice above is a command they do not have. It is
            // the only remaining place in this module where git's absence changes anything.
            Readiness::NotARepo => Some(format!(
                "this project folder is not a git repository, so there is no way back from a \
                 change AETHER CODE makes. Making it one needs git, which is not installed \
                 here -- it comes from {WHERE_GIT_COMES_FROM}."
            )),
        }
    }
}

/// Whether git is on this machine at all. Cheap, and asked of git rather than of the
/// filesystem: `which` answers about a path, `git --version` answers about the program.
pub fn git_present() -> bool {
    crate::paths::quiet_command("git")
        .arg("--version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Whether this folder is a git repository, **asked without running git**.
///
/// There is one of these now. Until the port it shared the job with a version that spawned
/// `git rev-parse`, and that one was the fault: on a machine with no git it answered "not a
/// repository" about a folder that plainly was one.
///
/// Trident, 2026-12-23: *"Can she not just run it on her own systems using the Git Local
/// system... and being compatible to upload/clone to Github."* She can: `gix` is a git
/// implementation in Rust, linked into this binary rather than fetched, and it reads and
/// writes the same on-disk format -- driven, a repository written with no git binary present
/// is read by `git log`, passes `git fsck`, pushes to a remote and clones back intact.
///
/// This is the first thing to move onto it, because it is the question whose old answer was
/// *wrong* on a machine without git: spawning `git rev-parse` there fails, and a folder that
/// plainly was a repository came back as "not a git repository".
///
/// What has **not** moved is the network: gitoxide's own crate-status has `clone` and `fetch`
/// ticked and `push` unticked, at the porcelain and the protocol layer both (checked
/// 2026-12-23). Pushing stays with the operator's git, behind the approval it already has.
pub fn is_repo(root: &Path) -> bool {
    gix::open(root).is_ok()
}

/// Why a checkpoint can or cannot be taken here.
///
/// One question now, where it used to be two. *Is git here* was the second, and the answer
/// stopped mattering the moment `gix` took over taking, listing and restoring -- it survives
/// only in `why_not`, to keep from advising `git init` to someone who has no git to run it
/// with.
pub fn readiness(root: &Path) -> Readiness {
    match is_repo(root) {
        true => Readiness::Ready,
        false => Readiness::NotARepo,
    }
}

/// Runs a git command in the workspace and returns its stdout, or a readable error.
///
/// **`#[cfg(test)]`, and that is the point.** Nothing in the checkpoint path runs git any
/// more, and the compiler is what holds that: if any of `take`, `list`, `preview` or
/// `revert` reached for this again, the build would fail rather than a machine without git
/// finding out at runtime. What is left here is the *oracle* -- real git reading back what
/// `gix` wrote, which is the only check worth having on a format this one does not own.
///
/// **The identity is Aurora1's own, passed per command.** A checkpoint is this program's
/// commit, not the operator's, and `git commit-tree` refuses with *"Author identity
/// unknown"* on any machine where `user.name` and `user.email` have never been set -- a
/// fresh install, a new machine, a CI container. Driven 2026-12-23: on such a machine
/// every checkpoint failed, `checkpoint_if_due` dropped the error, and
/// `aether1 code checkpoints` listed nothing, which reads exactly like "none taken yet".
/// So the operator believed there was a way back and there was none. Setting it here also
/// means taking a checkpoint can never depend on, or be confused with, their own config.
#[cfg(test)]
fn git(root: &Path, args: &[&str], index: Option<&Path>) -> Result<String, String> {
    let mut cmd = crate::paths::quiet_command("git");
    cmd.arg("-C")
        .arg(root)
        .arg("-c")
        .arg(format!("user.name={CHECKPOINT_AUTHOR_NAME}"))
        .arg("-c")
        .arg(format!("user.email={CHECKPOINT_AUTHOR_EMAIL}"))
        .args(args);
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    // Aether1's own operation, not the model's, so it runs on the host -- but with the
    // workspace as its only subject, and never with anything the model wrote as a flag.
    let out = cmd.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!(
                "git is not installed on this machine, so no checkpoint can be taken. \
                 Install it from {WHERE_GIT_COMES_FROM}."
            )
        } else {
            format!("git could not be run: {e}")
        }
    })?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Who a checkpoint commit is by. Not the operator: these commits are the program's, they
/// live outside `refs/heads`, and an operator reading `git log` on one should see at a
/// glance that they did not write it.
const CHECKPOINT_AUTHOR_NAME: &str = "Aurora1";
const CHECKPOINT_AUTHOR_EMAIL: &str = "aurora1@localhost";

/// This project's repository, opened by `gix` rather than by spawning git.
fn open(root: &Path) -> Result<gix::Repository, String> {
    gix::open(root).map_err(|e| format!("{} is not a git repository: {e}", root.display()))
}

/// Whether looking at the working tree should leave anything behind in the object store.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Store {
    /// Taking a checkpoint: the content has to be in the store for the commit to mean
    /// anything.
    Write,
    /// Answering a question about the project: compute the same ids and store nothing.
    HashOnly,
}

/// Everything a checkpoint holds, as `(path, blob id)`, read with `gix`.
fn held_by(
    repo: &gix::Repository,
    reference: &str,
) -> Result<Vec<(String, gix::ObjectId)>, String> {
    use gix::bstr::ByteSlice;

    let commit = repo
        .rev_parse_single(reference)
        .map_err(|e| format!("{reference} cannot be read: {e}"))?
        .object()
        .and_then(|object| object.try_into_commit())
        .map_err(|e| format!("{reference} is not a checkpoint: {e}"))?;
    let tree = commit
        .tree()
        .map_err(|e| format!("{reference} has no files: {e}"))?;

    let mut recorder = gix::traverse::tree::Recorder::default();
    tree.traverse()
        .breadthfirst(&mut recorder)
        .map_err(|e| format!("{reference} cannot be walked: {e}"))?;

    Ok(recorder
        .records
        .into_iter()
        .filter(|entry| !entry.mode.is_tree())
        .filter_map(|entry| Some((entry.filepath.to_str().ok()?.to_string(), entry.oid)))
        .collect())
}

/// Every path a checkpoint should hold, with its content already written to the object
/// store: exactly what `git add -A` would stage.
///
/// Built from two sources because that is what `add -A` is. **Tracked** paths come from the
/// index, and are read from the *working tree*, so a file edited and not staged is
/// checkpointed as it is on disk and one deleted is dropped. **Untracked** paths come from
/// the gitignore-aware walk, so a build directory the operator ignores is not swept into a
/// snapshot, and `.git` is never descended into.
fn staged_blobs(
    repo: &gix::Repository,
    root: &Path,
    store: Store,
) -> Result<
    Vec<(
        gix::bstr::BString,
        gix::objs::tree::EntryKind,
        gix::ObjectId,
    )>,
    String,
> {
    use gix::bstr::{BString, ByteSlice};

    let index = repo
        .index_or_empty()
        .map_err(|e| format!("this repository's index cannot be read: {e}"))?;

    let mut paths: Vec<BString> = index
        .entries()
        .iter()
        .map(|entry| BString::from(entry.path(&index).to_vec()))
        .collect();

    let walk = repo
        .dirwalk_iter(
            index.clone(),
            None::<BString>,
            Default::default(),
            repo.dirwalk_options()
                .map_err(|e| format!("this repository's ignore rules cannot be read: {e}"))?,
        )
        .map_err(|e| format!("this project's files cannot be listed: {e}"))?;
    for entry in walk {
        let entry = entry.map_err(|e| format!("this project's files cannot be listed: {e}"))?;
        if matches!(
            entry.entry.status,
            gix::dir::entry::Status::Untracked | gix::dir::entry::Status::Tracked
        ) {
            paths.push(entry.entry.rela_path);
        }
    }
    paths.sort();
    paths.dedup();

    let mut out = Vec::with_capacity(paths.len());
    for relative in paths {
        let Ok(text) = relative.to_str() else {
            continue;
        };
        let on_disk = root.join(text);
        // A tracked file deleted since the last commit simply is not in the snapshot, which
        // is what staging it would have done.
        let Ok(meta) = std::fs::symlink_metadata(&on_disk) else {
            continue;
        };
        let (kind, bytes) = if meta.file_type().is_symlink() {
            let target = std::fs::read_link(&on_disk).map_err(|e| e.to_string())?;
            (
                gix::objs::tree::EntryKind::Link,
                target.to_string_lossy().as_bytes().to_vec(),
            )
        } else if meta.is_file() {
            let kind = if is_executable(&meta) {
                gix::objs::tree::EntryKind::BlobExecutable
            } else {
                gix::objs::tree::EntryKind::Blob
            };
            (kind, std::fs::read(&on_disk).map_err(|e| e.to_string())?)
        } else {
            // A directory, or a submodule's checkout. Neither is a blob, and a submodule is
            // its own repository with its own way back.
            continue;
        };
        let oid = match store {
            Store::Write => repo
                .write_blob(bytes)
                .map_err(|e| format!("{} could not be stored: {e}", on_disk.display()))?
                .detach(),
            // A preview only needs to *name* the content. Hashing without writing keeps a
            // question about the project from leaving loose objects behind in it.
            Store::HashOnly => {
                gix::objs::compute_hash(repo.object_hash(), gix::object::Kind::Blob, &bytes)
                    .map_err(|e| format!("{} could not be read: {e}", on_disk.display()))?
            }
        };
        out.push((relative, kind, oid));
    }
    Ok(out)
}

#[cfg(unix)]
fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &std::fs::Metadata) -> bool {
    // Windows has no executable bit, and git's own answer there is the same: everything is
    // 100644 unless the index already said otherwise.
    false
}

/// Writes the tree objects for a flat list of paths, returning the root tree.
///
/// Written here rather than taken from a library because `gix-index` has no index-to-tree
/// writer. The part worth being careful about is the **ordering**: git sorts tree entries by
/// name, with a directory comparing as though its name ended in `/`. A tree sorted any other
/// way is still readable but `git fsck` calls it out, which is why a driven test runs `fsck`
/// over what this writes.
fn write_tree(
    repo: &gix::Repository,
    entries: &[(
        gix::bstr::BString,
        gix::objs::tree::EntryKind,
        gix::ObjectId,
    )],
    prefix: &str,
) -> Result<gix::ObjectId, String> {
    use gix::bstr::{BString, ByteSlice};
    use std::collections::BTreeMap;

    let mut files: Vec<(BString, gix::objs::tree::EntryKind, gix::ObjectId)> = Vec::new();
    let mut folders: BTreeMap<
        String,
        Vec<(
            gix::bstr::BString,
            gix::objs::tree::EntryKind,
            gix::ObjectId,
        )>,
    > = BTreeMap::new();

    for (path, kind, oid) in entries {
        let Ok(text) = path.to_str() else { continue };
        let rest = match text.strip_prefix(prefix) {
            Some(rest) => rest,
            None => continue,
        };
        match rest.split_once('/') {
            None => files.push((BString::from(rest), *kind, *oid)),
            Some((folder, _)) => {
                folders
                    .entry(folder.to_string())
                    .or_default()
                    .push((path.clone(), *kind, *oid))
            }
        }
    }

    let mut all: Vec<gix::objs::tree::Entry> = files
        .into_iter()
        .map(|(filename, mode, oid)| gix::objs::tree::Entry {
            mode: mode.into(),
            filename,
            oid,
        })
        .collect();
    for (folder, inside) in folders {
        let sub = write_tree(repo, &inside, &format!("{prefix}{folder}/"))?;
        all.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Tree.into(),
            filename: BString::from(folder),
            oid: sub,
        });
    }

    // Git's own order: by name, a tree compared as if it ended in '/'.
    all.sort_by_key(sort_key);

    Ok(repo
        .write_object(gix::objs::Tree { entries: all })
        .map_err(|e| format!("a checkpoint tree could not be written: {e}"))?
        .detach())
}

fn sort_key(entry: &gix::objs::tree::Entry) -> Vec<u8> {
    let mut key = entry.filename.to_vec();
    if entry.mode.is_tree() {
        key.push(b'/');
    }
    key
}

/// Takes a checkpoint of the whole working tree. `Ok(None)` when the folder is not a git
/// repository, which is a fact to report rather than an error to fail on.
///
/// **No git binary is involved.** The operator's machine may not have one -- that is the
/// whole reason this moved -- and nothing here needs it: the objects, the tree and the ref
/// are all written by `gix`. It is also no longer building its snapshot through a temporary
/// index file on disk, because there is no `git add` to hand one to; the staging happens in
/// memory and the operator's own index is untouched for the simpler reason that it is never
/// opened for writing.
pub fn take(root: &Path, why: &str) -> Result<Option<Checkpoint>, String> {
    let Ok(repo) = open(root) else {
        return Ok(None);
    };

    let entries = staged_blobs(&repo, root, Store::Write)?;
    let tree = write_tree(&repo, &entries, "")?;

    // Parented on HEAD when there is one. A repository with no commits yet has none, and a
    // parentless checkpoint is still a complete snapshot of the tree.
    let parents: Vec<gix::ObjectId> = repo
        .head_id()
        .ok()
        .map(|head| vec![head.detach()])
        .unwrap_or_default();

    let signature = gix::actor::Signature {
        name: CHECKPOINT_AUTHOR_NAME.into(),
        email: CHECKPOINT_AUTHOR_EMAIL.into(),
        time: gix::date::Time::now_utc(),
    };
    let commit = repo
        .write_object(gix::objs::Commit {
            tree,
            parents: parents.into(),
            author: signature.clone(),
            committer: signature,
            encoding: None,
            message: format!("aether1 checkpoint: {why}").into(),
            extra_headers: vec![],
        })
        .map_err(|e| format!("a checkpoint could not be written: {e}"))?
        .detach();

    let stamp = stamp();
    let reference = format!("{REF_PREFIX}/{stamp}");
    repo.reference(
        reference.as_str(),
        commit,
        gix::refs::transaction::PreviousValue::Any,
        format!("aether1 checkpoint: {why}"),
    )
    .map_err(|e| format!("a checkpoint ref could not be written: {e}"))?;

    Ok(Some(Checkpoint {
        reference,
        when: stamp,
    }))
}

/// A sortable, readable name: the refs list in order because the names do.
fn stamp() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    // Keep order and uniqueness even if two checkpoints land in one clock tick. The PID
    // separates concurrent Aether1 processes; old twelve-digit refs remain readable.
    let mut previous = LAST.load(Ordering::Relaxed);
    let unique = loop {
        let candidate = now.max(previous.saturating_add(1));
        match LAST.compare_exchange(previous, candidate, Ordering::SeqCst, Ordering::Relaxed) {
            Ok(_) => break candidate,
            Err(actual) => previous = actual,
        }
    };
    format!("{unique:020}-{:010}", std::process::id())
}

/// Every checkpoint in this workspace, newest first.
pub fn list(root: &Path) -> Result<Vec<Checkpoint>, String> {
    let Ok(repo) = open(root) else {
        return Ok(Vec::new());
    };
    let refs = repo
        .references()
        .map_err(|e| format!("this repository's refs cannot be read: {e}"))?;
    let mut out: Vec<Checkpoint> = refs
        .prefixed(format!("{REF_PREFIX}/").as_str())
        .map_err(|e| format!("this project's checkpoints cannot be listed: {e}"))?
        .filter_map(Result::ok)
        .map(|mut reference| {
            let name = reference.name().as_bstr().to_string();
            // What the operator reads in this column. Driven 2026-12-23 on a machine with
            // no git: the first cut of the port put the ref's *stamp* here, because that is
            // what the name carries, and the list came out as a twenty-digit number twice --
            // where `git for-each-ref --format=%(creatordate:iso)` had given a date. Nothing
            // in the tests saw it; they assert on the reference. So the time is read off the
            // commit, as it was before, and the stamp is only the fallback for a ref whose
            // commit has been garbage-collected out from under it.
            let when = reference
                .peel_to_commit()
                .ok()
                .and_then(|commit| commit.time().ok())
                .and_then(readable)
                .unwrap_or_else(|| {
                    name.rsplit_once('/')
                        .map(|(_, s)| s.to_string())
                        .unwrap_or_default()
                });
            Checkpoint {
                reference: name,
                when,
            }
        })
        .collect();
    // Newest first, as `--sort=-refname` gave: the stamp sorts because it was built to.
    out.sort_by(|a, b| b.reference.cmp(&a.reference));
    Ok(out)
}

/// A commit's time as the operator should read it, in their own zone -- the same shape
/// `git log --date=iso` gives, which is what this column held before the port.
fn readable(time: gix::date::Time) -> Option<String> {
    time.format(gix::date::time::format::ISO8601).ok()
}

/// The newest checkpoint, which is what `revert` uses when it is not told which one.
pub fn latest(root: &Path) -> Result<Option<Checkpoint>, String> {
    Ok(list(root)?.into_iter().next())
}

/// Which files have changed since a checkpoint, by path, relative to the workspace root.
///
/// Read out of `preview`, which answers the same question in gix: a path the checkpoint held
/// whose content now hashes to something else is `changed_files`, and a path on disk the
/// checkpoint never held is `leave_alone`. A reviewer needs both -- a job whose whole output
/// is a new file would otherwise be read as having done nothing at all -- so this is their
/// union, sorted.
///
/// **Not `git diff --name-only`, deliberately.** Checkpoints are taken with no git binary
/// present, so a review that shelled out to one would be the single part of the loop that
/// stopped working on exactly the machines the port was for.
pub fn changed_files(root: &Path, reference: &str) -> Result<Vec<String>, String> {
    let looked = preview(root, Some(reference))?;
    let mut files = looked.changed_files;
    files.extend(looked.leave_alone);
    files.sort();
    files.dedup();
    Ok(files)
}

/// What changed in one file since a checkpoint, as a unified diff.
///
/// Also in gix, for the reason above. The checkpoint's copy comes out of its tree and the
/// working tree's copy off disk; a file the checkpoint did not hold is diffed against
/// nothing, which is how a new file reads as all additions rather than as no change at all.
/// A path that has not changed produces an empty string, which is the honest answer about it.
///
/// Binary content is not diffed. A reviewer cannot read it and a model shown a blob of bytes
/// will say something about them anyway, so it is named as a change with no text instead.
pub fn diff_of(root: &Path, reference: &str, path: &str) -> Result<String, String> {
    use gix::diff::blob::{
        sources, unified_diff::ContextSize, Algorithm, Diff, InternedInput, UnifiedDiff,
    };

    let target = selected(root, Some(reference))?;
    let repo = open(root)?;
    let held = held_by(&repo, &target.reference)?;

    let before = match held.iter().find(|(held_path, _)| held_path == path) {
        Some((_, oid)) => {
            let object = repo
                .find_object(*oid)
                .map_err(|e| format!("{path} cannot be read out of the checkpoint: {e}"))?;
            object.data.clone()
        }
        None => Vec::new(),
    };
    let whole = root.join(path);
    let after = if whole.is_file() {
        std::fs::read(&whole).map_err(|e| format!("{path} cannot be read: {e}"))?
    } else {
        Vec::new()
    };
    if before == after {
        return Ok(String::new());
    }
    if before.contains(&0) || after.contains(&0) {
        return Ok(format!("{path}: binary, so there is no diff to read\n"));
    }

    let before = String::from_utf8_lossy(&before).into_owned();
    let after = String::from_utf8_lossy(&after).into_owned();
    let input = InternedInput::new(sources::lines(&before), sources::lines(&after));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let body = UnifiedDiff::new(&diff, &input, Hunks::default(), ContextSize::symmetrical(3))
        .consume()
        .map_err(|e| format!("the change to {path} cannot be read: {e}"))?;
    Ok(format!("--- a/{path}\n+++ b/{path}\n{body}"))
}

/// Writes the hunks of a diff out in the shape `git diff` writes them.
///
/// gix hands over each hunk as its header and its lines, and leaves the formatting to the
/// caller. The format is the one every model has read a million of, which is the whole reason
/// for matching it rather than inventing something tidier.
#[derive(Default)]
struct Hunks {
    out: String,
}

impl gix::diff::blob::unified_diff::ConsumeHunk for Hunks {
    type Out = String;

    fn consume_hunk(
        &mut self,
        header: gix::diff::blob::unified_diff::HunkHeader,
        lines: &[(gix::diff::blob::unified_diff::DiffLineKind, &[u8])],
    ) -> std::io::Result<()> {
        use gix::diff::blob::unified_diff::DiffLineKind;
        use std::fmt::Write;

        // Written the way git writes it, down to the two places it leaves a number out: a
        // side of one line is its start alone, and a side of no lines starts at 0 because
        // there is no line there to start at. A reviewer reads this format from memory, so
        // the nearer it is to the one it has read a million of, the less of the question is
        // spent on the notation.
        let side = |start: u32, len: u32| match len {
            0 => "0,0".to_string(),
            1 => start.to_string(),
            _ => format!("{start},{len}"),
        };
        let _ = writeln!(
            self.out,
            "@@ -{} +{} @@",
            side(header.before_hunk_start, header.before_hunk_len),
            side(header.after_hunk_start, header.after_hunk_len)
        );
        for (kind, line) in lines {
            self.out.push(match kind {
                DiffLineKind::Context => ' ',
                DiffLineKind::Add => '+',
                DiffLineKind::Remove => '-',
            });
            self.out.push_str(&String::from_utf8_lossy(line));
            if !line.ends_with(b"\n") {
                self.out.push('\n');
            }
        }
        Ok(())
    }

    fn finish(self) -> Self::Out {
        self.out
    }
}

/// Puts the working tree back to a checkpoint, additively: everything the checkpoint held is
/// written back, and anything created since is left where it is and named in the report.
///
/// Deliberately not `read-tree --reset` or `clean`. A revert that deletes is one more way to
/// lose an afternoon, and the whole point of this module is that there is now exactly one
/// direction work can go.
pub fn revert(root: &Path, reference: Option<&str>) -> Result<String, String> {
    let looked = preview(root, reference)?;
    let repo = open(root)?;
    let held = held_by(&repo, &looked.reference)?;

    // Written file by file rather than by `git checkout <ref> -- .`, for the same reason the
    // rest of this moved: there may be no git here. The operator's index and HEAD are not
    // touched either way -- a checkpoint is a snapshot to copy back, not a branch to move to.
    for (path, oid) in &held {
        let on_disk = root.join(path);
        if let Some(parent) = on_disk.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("{} could not be made: {e}", parent.display()))?;
        }
        let blob = repo
            .find_object(*oid)
            .map_err(|e| format!("{path} cannot be read out of the checkpoint: {e}"))?;
        std::fs::write(&on_disk, &blob.data)
            .map_err(|e| format!("{} could not be written: {e}", on_disk.display()))?;
    }

    let mut report = format!(
        "Put back to the checkpoint from {} ({}).\n{} file(s) restored.\n",
        looked.when,
        looked.reference,
        held.len()
    );
    let added: Vec<&String> = looked.leave_alone.iter().take(20).collect();
    if !added.is_empty() {
        report.push_str(&format!(
            "\nLeft alone, because the checkpoint predates them -- delete any you do not \
             want:\n  {}\n",
            added
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join("\n  ")
        ));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aether1_ckpt_{name}_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"], None).unwrap();
        git(&dir, &["config", "user.email", "t@example.com"], None).unwrap();
        git(&dir, &["config", "user.name", "Test"], None).unwrap();
        std::fs::write(dir.join("kept.txt"), "original\n").unwrap();
        git(&dir, &["add", "-A"], None).unwrap();
        git(&dir, &["commit", "-qm", "first"], None).unwrap();
        dir
    }

    /// What a reviewer is handed has to include a file that did not exist before. A job whose
    /// whole output is a new file is the ordinary case for this harness, and if the list came
    /// only from what the checkpoint held, that job would read as having changed nothing.
    #[test]
    fn what_changed_covers_an_edit_and_a_file_that_is_new() {
        let dir = repo("changed");
        let made = take(&dir, "test")
            .unwrap()
            .expect("a repo gets a checkpoint");

        std::fs::write(dir.join("kept.txt"), "edited\n").unwrap();
        std::fs::write(dir.join("fresh.txt"), "brand new\n").unwrap();
        let changed = changed_files(&dir, &made.reference).expect("the change can be read");

        assert_eq!(
            changed,
            vec!["fresh.txt".to_string(), "kept.txt".to_string()],
            "an edited file and an untracked new one both have to be reviewable"
        );
    }

    /// The diff is read in gix, not from a `git` binary -- `take` already works without one,
    /// and a review that shelled out would be the one part of the loop that stopped working
    /// on exactly the machines the port was for. So the shape has to be checked here.
    #[test]
    fn the_diff_of_one_file_reads_as_a_unified_diff() {
        let dir = repo("diff");
        let made = take(&dir, "test")
            .unwrap()
            .expect("a repo gets a checkpoint");

        std::fs::write(dir.join("kept.txt"), "edited\n").unwrap();
        let diff = diff_of(&dir, &made.reference, "kept.txt").expect("the diff can be read");

        assert!(
            diff.starts_with("--- a/kept.txt\n+++ b/kept.txt\n"),
            "{diff}"
        );
        assert!(
            diff.contains("@@ -1 +1 @@"),
            "the hunk header is written the way git writes it: {diff}"
        );
        assert!(diff.contains("-original\n"), "{diff}");
        assert!(diff.contains("+edited\n"), "{diff}");
    }

    /// A file the checkpoint never held is diffed against nothing, so it reads as all
    /// additions. A file nothing touched gives an empty string rather than an error, because
    /// "it did not change" is the honest answer about it and not a failure to look.
    #[test]
    fn a_new_file_is_all_additions_and_an_untouched_one_is_empty() {
        let dir = repo("newfile");
        let made = take(&dir, "test")
            .unwrap()
            .expect("a repo gets a checkpoint");

        std::fs::write(dir.join("fresh.txt"), "first line\nsecond line\n").unwrap();
        let added = diff_of(&dir, &made.reference, "fresh.txt").expect("a new file has a diff");
        assert!(
            added.contains("@@ -0,0 +1,2 @@"),
            "a side with no lines starts at 0, as git writes it: {added}"
        );
        assert!(added.contains("+first line\n"), "{added}");
        assert!(added.contains("+second line\n"), "{added}");
        assert!(
            !added.lines().skip(2).any(|line| line.starts_with('-')),
            "nothing was removed, past the `--- a/` header: {added}"
        );

        let quiet = diff_of(&dir, &made.reference, "kept.txt").expect("an untouched file is fine");
        assert_eq!(
            quiet, "",
            "an untouched file has no diff, and that is not an error"
        );
    }

    /// A model shown a blob of bytes will say something about them anyway, so binary content
    /// is named as a change with no text rather than decoded into nonsense.
    #[test]
    fn binary_content_is_named_rather_than_diffed() {
        let dir = repo("binary");
        let made = take(&dir, "test")
            .unwrap()
            .expect("a repo gets a checkpoint");

        std::fs::write(dir.join("blob.bin"), [0x00, 0x01, 0x02, 0x00]).unwrap();
        let said = diff_of(&dir, &made.reference, "blob.bin").expect("binary is not an error");

        assert_eq!(said, "blob.bin: binary, so there is no diff to read\n");
    }

    /// A checkpoint is Aurora1's commit and carries Aurora1's name, whatever the operator
    /// has configured -- which is the same thing as saying it does not *need* them to have
    /// configured anything. Driven 2026-12-23 on a machine with no `user.name` at all:
    /// `commit-tree` refused with "Author identity unknown" and every checkpoint silently
    /// failed. `repo()` above sets an identity, which is exactly why no test saw it.
    #[test]
    fn a_checkpoint_is_authored_by_aurora1_and_not_by_the_operator() {
        let dir = repo("identity");
        std::fs::write(dir.join("kept.txt"), "work in flight\n").unwrap();
        let made = take(&dir, "test")
            .unwrap()
            .expect("a repo gets a checkpoint");

        let author = git(
            &dir,
            &["log", "-1", "--format=%an <%ae>", &made.reference],
            None,
        )
        .expect("the checkpoint commit can be read back");
        assert_eq!(
            author,
            format!("{CHECKPOINT_AUTHOR_NAME} <{CHECKPOINT_AUTHOR_EMAIL}>"),
            "the operator's own identity (Test) must not be what signs a checkpoint"
        );
    }

    /// The column the operator actually reads. The port broke this and every test stayed
    /// green, because they all assert on the *reference*: the list came out as the ref's
    /// twenty-digit stamp twice over, where it had been a date. Found by running the real
    /// binary, 2026-12-23.
    #[test]
    fn the_checkpoint_list_shows_a_date_and_not_a_ref_stamp() {
        let dir = repo("readable");
        let made = take(&dir, "test").unwrap().expect("a checkpoint");
        let listed = list(&dir).unwrap();
        let only = listed.first().expect("the checkpoint is listed");

        assert_eq!(only.reference, made.reference);
        assert!(
            only.when.starts_with("20") && only.when.contains(':'),
            "the operator reads this column, so it has to be a time: {:?}",
            only.when
        );
        assert!(
            !only.when.contains(&made.reference),
            "the ref's stamp is not a date: {:?}",
            only.when
        );
    }

    /// A file the checkpoint held and the agent deleted is the case the whole module exists
    /// for, and the one a restore that only overwrites would quietly miss.
    #[test]
    fn a_deleted_file_comes_back() {
        let dir = repo("deleted");
        std::fs::write(dir.join("untracked.txt"), "never committed\n").unwrap();
        take(&dir, "test").unwrap().expect("a checkpoint");

        std::fs::remove_file(dir.join("kept.txt")).unwrap();
        std::fs::remove_file(dir.join("untracked.txt")).unwrap();
        revert(&dir, None).unwrap();

        assert_eq!(
            std::fs::read_to_string(dir.join("kept.txt")).unwrap(),
            "original\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("untracked.txt")).unwrap(),
            "never committed\n",
            "a file git was not tracking is exactly the work with nowhere else to come from"
        );
    }

    /// A new folder full of new files is the ordinary shape of work in flight, and the
    /// gitignore-aware walk this now uses reports an untracked *directory* by default
    /// rather than the files in it -- so the first thing to check about the port is that a
    /// checkpoint is not quietly missing everything written since the last commit.
    #[test]
    fn a_checkpoint_holds_files_inside_a_folder_that_is_new() {
        let dir = repo("nested");
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::write(dir.join("src/deep/new.txt"), "written since the commit\n").unwrap();
        std::fs::write(dir.join("src/top.txt"), "also new\n").unwrap();

        let made = take(&dir, "test")
            .unwrap()
            .expect("a repo gets a checkpoint");
        let listed = git(
            &dir,
            &["ls-tree", "-r", "--name-only", &made.reference],
            None,
        )
        .expect("the checkpoint tree can be read back");
        let listed: Vec<&str> = listed.lines().collect();

        assert!(
            listed.contains(&"src/deep/new.txt"),
            "a file two folders down must be in the snapshot, got {listed:?}"
        );
        assert!(listed.contains(&"src/top.txt"), "got {listed:?}");
        assert!(listed.contains(&"kept.txt"), "got {listed:?}");
    }

    /// The other half of that walk: what the operator ignores stays out. A checkpoint that
    /// swept `target/` in would be gigabytes, and restoring it would overwrite a build.
    #[test]
    fn a_checkpoint_leaves_out_what_the_operator_ignores() {
        let dir = repo("ignored");
        std::fs::write(dir.join(".gitignore"), "build/\n*.log\n").unwrap();
        std::fs::create_dir_all(dir.join("build")).unwrap();
        std::fs::write(dir.join("build/out.bin"), "artifact\n").unwrap();
        std::fs::write(dir.join("noise.log"), "noise\n").unwrap();
        std::fs::write(dir.join("real.txt"), "work\n").unwrap();

        let made = take(&dir, "test")
            .unwrap()
            .expect("a repo gets a checkpoint");
        let listed = git(
            &dir,
            &["ls-tree", "-r", "--name-only", &made.reference],
            None,
        )
        .unwrap();
        let listed: Vec<&str> = listed.lines().collect();

        assert!(listed.contains(&"real.txt"), "got {listed:?}");
        assert!(listed.contains(&".gitignore"), "got {listed:?}");
        assert!(
            !listed.iter().any(|p| p.starts_with("build/")),
            "an ignored folder must stay out of a checkpoint, got {listed:?}"
        );
        assert!(!listed.contains(&"noise.log"), "got {listed:?}");
    }

    /// Git sorts tree entries by name with a directory comparing as though it ended in
    /// `/`. These trees are written here rather than by a library, so the thing that
    /// proves the ordering is git's own checker.
    #[test]
    fn git_itself_finds_nothing_wrong_with_what_was_written() {
        let dir = repo("fsck");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        // Names chosen so that the file/folder order is wrong under a plain byte sort:
        // "src" < "src.rs" by bytes, "src/" > "src.rs" with the slash.
        std::fs::write(dir.join("src.rs"), "a\n").unwrap();
        std::fs::write(dir.join("src/b.rs"), "b\n").unwrap();
        take(&dir, "test").unwrap().expect("a checkpoint");

        let report = git(&dir, &["fsck", "--strict", "--no-progress"], None)
            .expect("git fsck runs over the objects gix wrote");
        assert!(
            !report.contains("Sorted") && !report.to_lowercase().contains("error"),
            "git fsck complained about objects written without git: {report}"
        );
    }

    /// A folder that is not a repository is the only thing left that stops a checkpoint,
    /// and it says so with the command that fixes it. Git's absence no longer appears here
    /// at all, because it no longer stops anything.
    #[test]
    fn a_folder_that_is_not_a_repository_says_which_of_the_two_it_is() {
        let plain = std::env::temp_dir().join(format!(
            "aether1_ckpt_plain_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&plain);
        std::fs::create_dir_all(&plain).unwrap();

        assert_eq!(readiness(&plain), Readiness::NotARepo);
        let said = readiness(&plain).why_not().expect("a reason to show");
        // This machine has git, so the advice is the command, and the install link would
        // only be noise. On a machine without it the other arm names the link instead.
        assert!(said.contains("git init"), "{said}");
        assert!(!said.contains(WHERE_GIT_COMES_FROM), "{said}");

        assert_eq!(readiness(&repo("ready")), Readiness::Ready);
        assert!(readiness(&repo("ready2")).why_not().is_none());
    }

    /// The whole promise, in one test: uncommitted work, a model that ruins it in every way
    /// it can -- an edit, a delete, a `git reset --hard` -- and all of it back afterwards.
    #[test]
    fn a_checkpoint_survives_everything_a_shell_can_do() {
        let dir = repo("full");
        std::fs::write(dir.join("kept.txt"), "edited but not committed\n").unwrap();
        std::fs::write(dir.join("untracked.txt"), "never committed at all\n").unwrap();

        let made = take(&dir, "test")
            .unwrap()
            .expect("a repo gets a checkpoint");

        // Now the worst an agent with a shell could do inside the folder.
        std::fs::write(dir.join("kept.txt"), "ruined\n").unwrap();
        std::fs::remove_file(dir.join("untracked.txt")).unwrap();
        git(&dir, &["reset", "--hard", "HEAD"], None).unwrap();
        std::fs::write(dir.join("new-since.txt"), "made by the agent\n").unwrap();
        std::fs::write(dir.join("staged-since.txt"), "also made by the agent\n").unwrap();
        git(&dir, &["add", "staged-since.txt"], None).unwrap();

        let plan = preview(&dir, Some(&made.reference)).unwrap();
        assert!(plan.changed_files.contains(&"kept.txt".to_string()));
        assert!(plan.changed_files.contains(&"untracked.txt".to_string()));
        assert!(plan.leave_alone.contains(&"new-since.txt".to_string()));
        assert!(plan.leave_alone.contains(&"staged-since.txt".to_string()));

        std::fs::write(dir.join("new-since.txt"), "changed after preview\n").unwrap();
        assert!(
            revert_if_unchanged(&dir, &made.reference, &plan.fingerprint)
                .unwrap_err()
                .contains("changed since")
        );
        std::fs::write(dir.join("new-since.txt"), "made by the agent\n").unwrap();

        let report = revert_if_unchanged(&dir, &made.reference, &plan.fingerprint).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("kept.txt")).unwrap(),
            "edited but not committed\n",
            "uncommitted edits come back: {report}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("untracked.txt")).unwrap(),
            "never committed at all\n",
            "so do files git never tracked: {report}"
        );
        assert!(
            dir.join("new-since.txt").is_file(),
            "and nothing is deleted by a revert: {report}"
        );
        assert!(dir.join("staged-since.txt").is_file(), "{report}");
        assert!(
            report.contains("new-since.txt"),
            "but it is named: {report}"
        );
    }

    /// Taking one must be invisible: no staging, no HEAD move, no branch.
    #[test]
    fn taking_a_checkpoint_does_not_touch_the_operators_git_state() {
        let dir = repo("quiet");
        std::fs::write(dir.join("kept.txt"), "changed\n").unwrap();
        let head_before = git(&dir, &["rev-parse", "HEAD"], None).unwrap();
        let status_before = git(&dir, &["status", "--porcelain"], None).unwrap();

        take(&dir, "test").unwrap().unwrap();

        assert_eq!(
            head_before,
            git(&dir, &["rev-parse", "HEAD"], None).unwrap()
        );
        assert_eq!(
            status_before,
            git(&dir, &["status", "--porcelain"], None).unwrap(),
            "a checkpoint must not stage anything"
        );
        assert!(
            !git(&dir, &["branch", "--list"], None)
                .unwrap()
                .contains("aether1"),
            "and must not leave a branch behind"
        );
    }

    #[test]
    fn rapid_checkpoints_keep_distinct_refs() {
        let dir = repo("rapid");
        let first = take(&dir, "first").unwrap().unwrap();
        let second = take(&dir, "second").unwrap().unwrap();
        assert_ne!(first.reference, second.reference);
        assert_eq!(list(&dir).unwrap().len(), 2);
    }

    #[test]
    fn a_folder_that_is_not_a_repository_says_so_rather_than_failing() {
        let dir = std::env::temp_dir().join(format!("aether1_ckpt_bare_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(take(&dir, "test").unwrap().is_none());
        assert!(list(&dir).unwrap().is_empty());
        assert!(revert(&dir, None).unwrap_err().contains("no checkpoints"));
    }
}

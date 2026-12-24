// Reading the vault from inside Aether1.
//
// The vault has always been a folder you can open, and the answer to "can I see my notes?"
// has always been "open them in Obsidian". That answer is still right -- Obsidian draws a
// better graph than this ever will, and the notes were written to be read that way. But it
// is a strange thing for a companion to know its own memory well enough to search it and
// quote it, and for the operator to have to leave the app to read the same file.
//
// **Everything here is read-only, and that is a boundary rather than a scope.** Nothing in
// this module writes, renames, creates or deletes; the paths that change notes already
// exist as tools, behind the consent path, with undo. A reader that could also write would
// be a second way to change the vault that nothing had approved.
//
// Every name arriving from outside goes through `vault::resolve_note`, which refuses `..`,
// absolute paths and anything not ending in `.md` -- and then through a canonicalised
// containment check, which is the part `resolve_note` cannot do on shape alone: a symlink
// sitting inside the vault and pointing at `~/.ssh` has a perfectly innocent relative path.

use std::path::Path;

use serde::Serialize;

use crate::llm::MemoryDb;

/// How much of one note is handed to the reader.
///
/// Generous, because this is a person reading their own file rather than a model being
/// handed context: a daily note can reach a little over `ROLL_NOTE_AT_BYTES` now that
/// exchanges are verbatim, and a reader that cut it off would have reintroduced the very
/// truncation that change was made to remove. The cap is here so that one pathological
/// file cannot become one enormous response, not to shorten anything real.
const MAX_NOTE_BYTES: usize = 4 * 1024 * 1024;

/// How many notes the graph will draw.
///
/// The same reasoning as `search::MAX_NOTES_SCANNED`: past this it is not a vault, and
/// saying the picture is partial is more honest than spending a long time drawing it.
const MAX_GRAPH_NOTES: usize = 2000;

/// One note as the list shows it. No content: a list that carried every note's text would
/// be the whole vault in one response, and the list exists to choose from.
#[derive(Serialize)]
pub struct NoteSummary {
    pub name: String,
    pub bytes: u64,
    /// Seconds since the epoch, or 0 when the filesystem will not say. The HUD formats it;
    /// sending a formatted date would be this module deciding the operator's locale.
    pub modified: u64,
    /// Loaded into every conversation, and so not archivable. Worth marking in the list
    /// because it is the difference between a note the companion always sees and one it
    /// only reads when the question calls for it.
    pub core: bool,
}

/// One note, opened.
#[derive(Serialize, Debug)]
pub struct NoteView {
    pub name: String,
    pub text: String,
    /// True when `MAX_NOTE_BYTES` cut it. Said out loud rather than left to be noticed:
    /// silently showing part of a file is how somebody concludes something was deleted.
    pub truncated: bool,
    /// `[[wiki links]]` in this note, in the order they appear, each resolved to a real
    /// note name where one exists.
    pub links: Vec<Link>,
    /// Notes that link *here*. Obsidian's backlinks pane, and the reason a note is worth
    /// reading in a graph rather than as a list.
    pub backlinks: Vec<String>,
    /// Where this note really lives, when it is a symlink: the path it points at.
    ///
    /// `None` for an ordinary note, which is nearly all of them. Shown in the pane because
    /// editing a link writes through to wherever it goes, and that is worth seeing first.
    pub linked: Option<String>,
    /// Whether the last save from the editor can still be taken back.
    ///
    /// Read from disk rather than remembered by the pane, because the stash outlives the
    /// page: close the window after a save, come back tomorrow, and the edit is still one
    /// click from being undone. A button that knew only what this session had done would
    /// quietly stop offering something that is still perfectly possible.
    pub undoable: bool,
    /// Whether the text on disk is what the app last wrote, and if not, what was sealed.
    /// See `seal`: this is what lets the pane offer to keep an edit made outside the app or
    /// put the sealed copy back.
    pub seal: super::seal::View,
}

/// A `[[wiki link]]`, and whether it goes anywhere.
///
/// An unresolved link is not an error and is not hidden. Obsidian draws them differently
/// and so should this: a link to a note that has not been written yet is a normal state of
/// a vault, and quietly dropping it would hide the fact that something is missing.
#[derive(Serialize, Clone, PartialEq, Eq, Debug)]
pub struct Link {
    /// Which note the link names, with any `#heading` and `|alias` already removed.
    pub target: String,
    /// The note it resolves to, or nothing when no note has that name.
    pub note: Option<String>,
}

#[derive(Serialize)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    /// True when the vault has more notes than the graph will draw.
    pub partial: bool,
}

#[derive(Serialize)]
pub struct GraphNode {
    pub name: String,
    /// The folder the note sits in (`daily`, `projects`, `archive`, or empty at the top).
    /// The HUD colours by this, which is what makes the shape of the vault legible at a
    /// glance rather than a uniform cloud of dots.
    pub folder: String,
    pub core: bool,
    /// How many links point at this note. The graph sizes its dots by it, so the notes
    /// everything refers back to are the ones you can see.
    pub links_in: usize,
}

#[derive(Serialize)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
}

/// Every note in the vault, newest first.
///
/// Newest rather than alphabetical because the question this list answers is almost always
/// "what has been happening", and a vault sorted by name buries today's note in the middle
/// of a year of dailies.
pub fn notes(db: &MemoryDb) -> Vec<NoteSummary> {
    let root = super::vault_path(db);
    let mut names = Vec::new();
    super::collect_notes(&root, &root, &mut names, 0);

    let mut out: Vec<NoteSummary> = names
        .into_iter()
        .map(|name| {
            let meta = std::fs::metadata(root.join(&name)).ok();
            NoteSummary {
                bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                modified: meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                core: super::is_core_note(&name),
                name,
            }
        })
        .collect();

    out.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// Where a note's text really lives, when that is not where its name says.
///
/// Two shapes, and the first version of this caught one. A note that is itself a symlink is
/// plain from `symlink_metadata` on its own path. A note sitting inside a **symlinked
/// folder** is not: `symlink_metadata` follows the parent directories and reports an
/// ordinary file, so an operator editing `research/rag.md` through a folder link was told
/// nothing at all, while the save went to a file outside their vault. Found by review on
/// #328, and it matters more than a missing label: the notice is the only thing standing
/// between following the operator's own links and surprising them with where the write
/// landed.
///
/// Asking the filesystem where the path actually lands answers both shapes. The note's own
/// link is still reported in the operator's own spelling, because that is what they wrote;
/// a folder link is reported as the resolved file, because there is no spelling of it to
/// quote.
fn linked_destination(root: &Path, path: &Path) -> Option<String> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return std::fs::read_link(path)
                .ok()
                .map(|target| target.to_string_lossy().to_string());
        }
    }

    let real = path.canonicalize().ok()?;
    let inside = root.canonicalize().ok()?;
    if real.starts_with(&inside) {
        return None;
    }
    Some(real.to_string_lossy().to_string())
}

/// Opens one note.
pub fn read(db: &MemoryDb, name: &str) -> Result<NoteView, String> {
    let root = super::vault_path(db);
    let path = super::resolve_note(db, name)?;

    // `resolve_note` has already refused the dangerous *shapes* of a path, and the rule it
    // states is the whole check: a name that stays inside the vault by spelling is followed
    // wherever the operator's own links point. This used to refuse a destination outside
    // the root, which made the one pane that opens a note the only part of the vault that
    // could not -- the list, the graph, search, the related index and the system prompt all
    // followed the link and showed the note.
    let name = super::note_in_vault(db, &path)
        .ok_or_else(|| format!("{name} is not a note in this vault"))?;

    // Where it is a link, say so: a note whose text lives somewhere else is worth knowing
    // about before you edit it, and it is the only visible sign that the folder has one.
    let linked = linked_destination(&root, &path);

    let bytes = std::fs::read(&path).map_err(|e| format!("could not read {name}: {e}"))?;
    let truncated = bytes.len() > MAX_NOTE_BYTES;
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_NOTE_BYTES)]).to_string();

    let all: Vec<String> = {
        let mut v = Vec::new();
        super::collect_notes(&root, &root, &mut v, 0);
        v
    };

    let links = resolve_links(&links_in(&text), &all);

    // Backlinks are found by reading the other notes, because nothing indexes them. A vault
    // is small enough that this is cheaper than the index would be to keep correct, and an
    // index that can be stale is worse than a scan that cannot.
    let mut backlinks = Vec::new();
    for other in &all {
        if *other == name {
            continue;
        }
        let Ok(body) = std::fs::read_to_string(root.join(other)) else {
            continue;
        };
        if resolve_links(&links_in(&body), &all)
            .iter()
            .any(|l| l.note.as_deref() == Some(name.as_str()))
        {
            backlinks.push(other.clone());
        }
    }
    backlinks.sort();

    Ok(NoteView {
        linked,
        undoable: super::has_undo(db, &name),
        seal: super::seal::view(db, &name),
        name,
        text,
        truncated,
        links,
        backlinks,
    })
}

/// The whole vault as notes and the links between them.
pub fn graph(db: &MemoryDb) -> Graph {
    let root = super::vault_path(db);
    let mut names = Vec::new();
    super::collect_notes(&root, &root, &mut names, 0);
    names.sort();
    let partial = names.len() > MAX_GRAPH_NOTES;
    names.truncate(MAX_GRAPH_NOTES);

    let mut edges: Vec<GraphEdge> = Vec::new();
    for name in &names {
        let Ok(body) = std::fs::read_to_string(root.join(name)) else {
            continue;
        };
        for link in resolve_links(&links_in(&body), &names) {
            let Some(to) = link.note else { continue };
            if to == *name {
                continue;
            }
            // One edge per pair per direction. A note that mentions [[profile]] six times
            // is not six times more connected to it; it is connected to it.
            if edges.iter().any(|e| e.from == *name && e.to == to) {
                continue;
            }
            edges.push(GraphEdge {
                from: name.clone(),
                to,
            });
        }
    }

    let nodes = names
        .iter()
        .map(|name| GraphNode {
            folder: Path::new(name)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            core: super::is_core_note(name),
            links_in: edges.iter().filter(|e| e.to == *name).count(),
            name: name.clone(),
        })
        .collect();

    Graph {
        nodes,
        edges,
        partial,
    }
}

/// Every `[[wiki link]]` in a note, in order, reduced to the note it names.
///
/// A deliberately small parser rather than a markdown library: the whole of the syntax this
/// needs to understand is two brackets, and pulling in a parser would mean inheriting its
/// opinions about everything else in the file.
///
/// Obsidian writes a link as `[[note#heading|what to show]]`, and both of those tails are
/// about where to land and what to read, not about which note is meant -- so both come off
/// here, in the one function the backlinks pane and the graph index both call. It has to be
/// this function and not each of them: `related::link_targets` carries a warning that its
/// rule must keep agreeing with `resolve_links`, and one rule in two places is the fault
/// Codex found in the Dewey notation.
///
/// `[[#a heading]]` names no note at all -- it is a jump inside the note doing the linking
/// -- and comes out empty, which is already dropped below. That is right rather than
/// convenient: a note is not connected to itself.
pub(super) fn links_in(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else { break };
        let inner = &after[..end];
        // A link cannot span a line. Without this an unclosed `[[` swallows the rest of
        // the note and reports one enormous target -- and skipping ahead to the `]]` that
        // finally turned up would swallow every real link in between with it, so the scan
        // resumes just past the stray brackets instead.
        if inner.contains('\n') {
            rest = after;
            continue;
        }
        let named = inner.split('|').next().unwrap_or("");
        let target = named.split('#').next().unwrap_or("").trim();
        if !target.is_empty() {
            out.push(target.to_string());
        }
        rest = &after[end + 2..];
    }
    out
}

/// Matches link text against real notes.
///
/// By file stem, case-insensitively, because that is how the vault's own notes write them:
/// `[[profile]]` means `profile.md` wherever it happens to live, and archiving a note moves
/// it between folders without breaking a single link. A link that names a folder too is
/// honoured as written, so `[[daily/2026-09-15]]` also resolves.
pub(super) fn resolve_links(targets: &[String], notes: &[String]) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    for target in targets {
        let wanted = target.trim_end_matches(".md");
        let note = notes.iter().find(|n| {
            let full = n.trim_end_matches(".md");
            let stem = Path::new(n)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            full.eq_ignore_ascii_case(wanted) || stem.eq_ignore_ascii_case(wanted)
        });
        let link = Link {
            target: target.clone(),
            note: note.cloned(),
        };
        // The same link twice in one note is one link as far as anything reading this is
        // concerned -- the graph, the backlinks pane and the list under a note all want
        // distinct destinations.
        if !out.contains(&link) {
            out.push(link);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault;

    fn fixture(name: &str) -> (MemoryDb, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("aether1_reader_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = MemoryDb::open(dir.join("test.db")).unwrap();
        db.set_setting(
            "vault_path",
            &serde_json::json!(dir.join("vault").to_string_lossy()),
        )
        .unwrap();
        vault::ensure(&db).unwrap();
        (db, dir.join("vault"))
    }

    /// The point of the feature: the notes on disk are the notes the HUD lists.
    #[test]
    fn the_list_is_what_is_in_the_folder() {
        let (db, root) = fixture("list");
        std::fs::write(root.join("projects").join("sourdough.md"), "# Sourdough\n").unwrap();

        let names: Vec<String> = notes(&db).into_iter().map(|n| n.name).collect();
        assert!(names.iter().any(|n| n == "INDEX.md"), "{names:?}");
        assert!(
            names.iter().any(|n| n == "projects/sourdough.md"),
            "{names:?}"
        );
        assert!(
            notes(&db)
                .iter()
                .find(|n| n.name == "INDEX.md")
                .unwrap()
                .core,
            "the index is a core note"
        );
    }

    /// Links are found, resolved by name across folders, and the note they point at knows
    /// it is pointed at. This is the whole of what makes the folder a graph.
    #[test]
    fn a_link_is_found_at_both_ends() {
        let (db, root) = fixture("links");
        std::fs::write(
            root.join("projects").join("bread.md"),
            "# Bread\n\nSee [[profile]] and [[starter]].\n",
        )
        .unwrap();

        let view = read(&db, "projects/bread.md").unwrap();
        let profile = view.links.iter().find(|l| l.target == "profile").unwrap();
        assert_eq!(profile.note.as_deref(), Some("profile.md"));

        // A link to a note nobody has written is reported, not swallowed.
        let starter = view.links.iter().find(|l| l.target == "starter").unwrap();
        assert!(starter.note.is_none(), "unwritten notes stay visible");

        let seen_from = read(&db, "profile.md").unwrap();
        assert!(
            seen_from
                .backlinks
                .contains(&"projects/bread.md".to_string()),
            "{:?}",
            seen_from.backlinks
        );
    }

    /// An alias, a repeat and an unclosed bracket are all things a person writes. None of
    /// them may turn into a wrong link or a runaway one.
    #[test]
    fn the_link_parser_survives_what_people_type() {
        let found = links_in("[[profile|me]] again [[profile]] and [[oops\nnext line [[machine]]");
        assert_eq!(found, vec!["profile", "profile", "machine"]);

        let notes = vec!["profile.md".to_string(), "machine.md".to_string()];
        let resolved = resolve_links(&found, &notes);
        assert_eq!(resolved.len(), 2, "the repeat collapses: {resolved:?}");
    }

    /// A link into a heading still names a note, and resolves to it.
    ///
    /// Written as a resolution test and not only a parsing one, because the fault this
    /// fixes was invisible at the parser: `[[daily/2026-12-13#09:14]]` came out whole,
    /// looked like a note name, and then matched nothing -- so a conversation pointed at
    /// one of its own entries silently had no link at all.
    #[test]
    fn a_link_into_a_heading_still_points_at_the_note() {
        let found = links_in(
            "[[2026-12-13#09:14]] and [[2026-12-13#09:14|what I asked]] and [[#just here]]",
        );
        assert_eq!(
            found,
            vec!["2026-12-13", "2026-12-13"],
            "the anchor comes off, and a jump inside this same note is not a link out"
        );

        let notes = vec!["daily/2026-12-13.md".to_string()];
        let resolved = resolve_links(&found, &notes);
        assert_eq!(
            resolved.len(),
            1,
            "both spellings reach it once: {resolved:?}"
        );
        assert_eq!(resolved[0].note.as_deref(), Some("daily/2026-12-13.md"));
    }

    /// The security boundary, stated as a test rather than left to the shape of the code.
    /// Nothing the HUD or a paired browser can type reaches a file outside the vault.
    #[test]
    fn nothing_outside_the_vault_can_be_opened() {
        let (db, _root) = fixture("escape");
        for name in [
            "../../../etc/passwd",
            "../outside.md",
            "/etc/passwd",
            "daily/../../secrets.md",
            "profile.md/../../../etc/hosts",
            "",
        ] {
            assert!(read(&db, name).is_err(), "{name} was allowed through");
        }
    }

    /// A symlink the operator put in their vault is followed, and the pane is told it is one.
    ///
    /// This test used to assert the opposite, and the reversal is the point of the rule in
    /// `resolve_note`: everything else in the vault already followed these links -- the
    /// list, the graph, search, the related index and the system prompt -- so refusing here
    /// did not keep anything out, it only made the one pane that opens a note unable to
    /// open this one. A name that climbs out by its own spelling is still refused, which is
    /// what `nothing_outside_the_vault_can_be_opened` covers.
    #[cfg(unix)]
    #[test]
    fn a_symlink_the_operator_placed_is_followed_and_named_as_one() {
        let (db, root) = fixture("symlink");
        let elsewhere = root.parent().unwrap().join("elsewhere.md");
        std::fs::write(&elsewhere, "# Elsewhere\n\nKept in another folder.\n").unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("link.md")).unwrap();

        let view = read(&db, "link.md").expect("the operator's own link opens");
        assert!(view.text.contains("Kept in another folder."));
        assert_eq!(
            view.linked.as_deref(),
            Some(elsewhere.to_string_lossy().as_ref()),
            "the pane is told where the note really lives"
        );

        // A note that is not a link says nothing about one.
        assert_eq!(read(&db, "profile.md").unwrap().linked, None);
    }

    /// A folder symlinked into the vault behaves like a folder in it, which is how people
    /// actually organise: one shared research folder, linked into the vault.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_folder_lists_and_opens_like_any_other() {
        let (db, root) = fixture("symlink_dir");
        let shared = root.parent().unwrap().join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.join("rag.md"), "# RAG\n\nSee [[profile]].\n").unwrap();
        std::os::unix::fs::symlink(&shared, root.join("research")).unwrap();

        assert!(
            notes(&db).iter().any(|n| n.name == "research/rag.md"),
            "the walker already listed it"
        );
        let view = read(&db, "research/rag.md").expect("and now it opens");
        assert!(view.text.contains("# RAG"));
        // The link is on the folder and not on the note, which is exactly why this used to
        // report nothing: `symlink_metadata` follows the parent directories and sees an
        // ordinary file. Review on #328 pointed out what that cost -- the operator editing
        // a note in a linked folder was writing outside their vault with no sign of it. The
        // notice now names where the text really is, however the link was placed.
        assert_eq!(
            view.linked.as_deref(),
            Some(
                shared
                    .canonicalize()
                    .unwrap()
                    .join("rag.md")
                    .to_string_lossy()
                    .as_ref()
            ),
            "a note reached through a folder link says where it really lives"
        );
        assert!(
            view.links.iter().any(|l| l.target == "profile"),
            "its [[links]] resolve like any other note's"
        );
    }

    /// The graph is the same links, arranged. A note everything points at is drawn bigger,
    /// which is the whole reason the count is on the node.
    #[test]
    fn the_graph_counts_what_points_at_a_note() {
        let (db, root) = fixture("graph");
        std::fs::write(root.join("projects").join("a.md"), "[[profile]]\n").unwrap();
        std::fs::write(
            root.join("projects").join("b.md"),
            "[[profile]] [[profile]]\n",
        )
        .unwrap();

        let g = graph(&db);
        let profile = g.nodes.iter().find(|n| n.name == "profile.md").unwrap();
        // Four notes point at it: the two written here, the index the vault scaffolds, and
        // the self note, which names [[profile]] to say which of the two is the operator's.
        // b.md names it twice and still counts once, which is the part being tested.
        assert_eq!(profile.links_in, 4, "one edge per note, not per mention");
        assert!(
            g.edges
                .iter()
                .any(|e| e.from == "INDEX.md" && e.to == "profile.md"),
            "the scaffolded index is in the graph too"
        );
        assert!(!g.partial);

        let folders: Vec<&str> = g
            .nodes
            .iter()
            .filter(|n| n.name.starts_with("projects/"))
            .map(|n| n.folder.as_str())
            .collect();
        assert!(folders.iter().all(|f| *f == "projects"), "{folders:?}");
    }
}

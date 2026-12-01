// How the notes connect: the vault read as a graph rather than as a pile of files.
//
// `search.rs` answers "which note is about this topic" and is deliberately a scan. This
// answers a different question, one no amount of scanning reaches: *what else does this note
// touch?* A note names a decision; the notes it links to, and the ones that link back, are
// the reasons for it and the things it changed. Walking two or three hops of that is a
// traversal, and a traversal is the one thing a ranked keyword search cannot be talked into
// doing.
//
// **The markdown is still the truth.** This builds a derived copy of the link structure in
// an embedded graph database (`relate`, Apache-2.0, in-process, no server) and queries that.
// The copy lives in the app's own data directory, never in the vault: nothing is written
// beside the operator's notes, so Obsidian never sees a lock file, git never sees a blob,
// and deleting the thing costs nothing but the next rebuild. That is the same bargain as
// `graft/` for code -- a cache you can throw away, not a second home for the memory.
//
// It is deliberately *not* the other arrangement on offer. `relate` can store a graph as a
// markdown vault directly, and the shape of that store is almost exactly this vault's:
// `<Label>/<name>.md`, frontmatter as properties, `[[wikilinks]]` as relationships. Pointing
// it at the real vault would also mean letting it rewrite the operator's notes on first
// open -- frontmatter added, keys sorted, stub notes invented for dangling links, `index.md`
// and `log.md` generated and overwritten at every checkpoint, lock files at the vault root,
// one writer at a time, and hand edits visible only while no process holds the vault. The
// vault's own reader says "the vault has always been a folder you can open". That stands.
//
// Nothing here has a note ceiling. `search::MAX_NOTES_SCANNED` and `reader::MAX_GRAPH_NOTES`
// both stop at 2000 because their cost is linear in the vault; a query against an index is
// not, so the honest answer to "how many notes can it hold" stops being a number.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use relate::{Database, Value};
use serde::Serialize;

use crate::llm::MemoryDb;

/// How far a related-notes walk will go.
///
/// Three hops is where "connected to" stops meaning anything in a vault whose INDEX links
/// everything: go further and the answer becomes the whole vault, sorted by an accident of
/// link topology. The operator can ask for less; asking for more is answered with this.
const MAX_DEPTH: u32 = 3;

/// How long a path between two notes may be before the honest answer is "they are not
/// really connected".
const MAX_PATH_HOPS: u32 = 6;

/// How many related notes come back. Like `search::MAX_HITS` this is a shortlist to read
/// from, not an answer.
const MAX_HITS: usize = 40;

/// Notes larger than this are indexed by name and title only. A file this size is not a
/// note, and its links are almost certainly a pasted document's, not the operator's.
const MAX_NOTE_BYTES: u64 = 512 * 1024;

/// One note, as the graph reports it.
#[derive(Debug, PartialEq, Serialize)]
pub struct Hit {
    pub note: String,
    pub title: String,
    pub folder: String,
    /// Fewest links between this note and the one asked about. 1 means they name each other.
    pub hops: i64,
}

#[derive(Debug, Serialize)]
pub struct Related {
    /// The note the walk actually started from, after resolving what the caller typed.
    pub from: String,
    pub hits: Vec<Hit>,
    pub depth: u32,
    pub notes_indexed: usize,
    /// True when this call had to rebuild the index before it could answer.
    pub rebuilt: bool,
}

/// Where the derived graph lives: the app's data directory, never the vault.
///
/// Named after the vault it describes rather than being one shared file, because the vault
/// is a setting the operator can point anywhere. One file would mean two vaults taking
/// turns invalidating each other's index, and the symptom would be "related notes is always
/// slow" rather than anything that looks like a cause.
pub(crate) fn index_path(root: &Path) -> Result<PathBuf, String> {
    let dir = crate::paths::app_data_dir()
        .ok_or_else(|| "no application data directory to keep the vault graph in".to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let digest = <sha2::Sha256 as sha2::Digest>::digest(root.to_string_lossy().as_bytes());
    let tag: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    Ok(dir.join(format!("vault-links-{tag}.rl")))
}

/// What the vault looked like when the index was built.
///
/// Every note's own path, size and modification time to the nanosecond, hashed. One `stat`
/// per note and no file opened, so it stays cheap on a vault of thousands.
///
/// **It names each note rather than summing them,** which the first version of this did:
/// count, total bytes and newest mtime. Renaming or moving a note changes none of those --
/// a rename leaves size and mtime exactly as they were -- so the index would be reused with
/// the old name still in it, and the walk would return a note that is no longer on disk
/// until some unrelated edit happened to shift the totals. Nanosecond mtimes close the
/// narrower version of the same hole, where two edits of equal size land inside one second.
fn fingerprint(root: &Path, notes: &[String]) -> String {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    hasher.update(root.to_string_lossy().as_bytes());
    hasher.update([0]);
    for name in notes {
        hasher.update(name.as_bytes());
        let (len, nanos) = match std::fs::metadata(root.join(name)) {
            Ok(meta) => {
                let nanos = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                (meta.len(), nanos)
            }
            // A note that cannot be stat'ed still has to change the fingerprint when it
            // appears or goes away, so it contributes its name and nothing else.
            Err(_) => (0, 0),
        };
        hasher.update(len.to_le_bytes());
        hasher.update(nanos.to_le_bytes());
        hasher.update([0]);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A note name reduced to the one spelling everything here compares against: lower case,
/// forward slashes, no `.md`.
///
/// `collect_notes` builds names with the platform's own separator, so a nested note is
/// `projects/ram.md` on Linux and `projects\ram.md` on Windows, while a `[[projects/ram]]`
/// link and an operator typing a path both use a forward slash whatever the platform. Without
/// this, every folder-qualified name fails to resolve on Windows and the failure is invisible
/// here, because CI only builds Linux.
///
/// `reader::resolve_links` compares the raw spellings and so still has that gap for
/// folder-qualified links on Windows. This is a superset of its behaviour rather than a
/// disagreement with it -- everything it resolves, this resolves the same way -- but the
/// reader is worth fixing separately.
fn key_of(name: &str) -> String {
    name.replace('\\', "/")
        .trim_end_matches(".md")
        .to_ascii_lowercase()
}

/// The filename alone, by the same rule.
///
/// Taken off the normalised key rather than from `Path::file_stem`, which answers by the
/// *running* platform's separators: given `projects\ram.md` it is `ram` on Windows and the
/// whole `projects\ram` on Linux. One spelling of a vault should not resolve differently
/// depending on which machine opened it -- a vault on a shared drive, or one carried between
/// his desktop and the laptop, is the same vault.
fn stem_of(name: &str) -> String {
    let key = key_of(name);
    key.rsplit('/').next().unwrap_or(&key).to_string()
}

/// One note's row in the graph.
fn node_value(root: &Path, name: &str) -> Value {
    let path = root.join(name);
    let meta = std::fs::metadata(&path).ok();
    let bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let body = if bytes <= MAX_NOTE_BYTES {
        std::fs::read_to_string(&path).unwrap_or_default()
    } else {
        String::new()
    };
    let title = body
        .lines()
        .find_map(|line| line.strip_prefix("# "))
        .unwrap_or("")
        .trim()
        .to_string();
    let folder = Path::new(name)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let modified = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let mut map = BTreeMap::new();
    map.insert("name".to_string(), Value::String(name.into()));
    // The spellings a lookup compares against, computed once here rather than in every
    // query: `key` is the whole path normalised, `stem` the filename alone.
    map.insert(
        "key".to_string(),
        Value::String(key_of(name).as_str().into()),
    );
    map.insert(
        "stem".to_string(),
        Value::String(stem_of(name).as_str().into()),
    );
    map.insert("title".to_string(), Value::String(title.as_str().into()));
    map.insert("folder".to_string(), Value::String(folder.as_str().into()));
    map.insert("core".to_string(), Value::Bool(super::is_core_note(name)));
    map.insert("modified".to_string(), Value::Int(modified));
    Value::Map(Arc::new(map))
}

/// Where each `[[link]]` target can land, by the vault's own rules.
///
/// `reader::resolve_links` answers the same question by scanning the note list once per
/// link, which is right for one note's backlinks and quadratic across a whole vault -- on
/// five thousand notes it is the only part of indexing that is slow enough to feel. This is
/// the same rule as a lookup table: a target matches a note's path without `.md` or its
/// file stem, case-insensitively, and the first note in sorted order wins. Both keys go in
/// per note in that order and the first occupant stays, which is what "first match in the
/// list" means once the list is a map.
///
/// **It has to keep agreeing with `reader::resolve_links`.** If that rule changes -- aliases,
/// a different tie-break -- this changes with it, or the graph and the backlinks pane start
/// disagreeing about the same vault.
fn link_targets(notes: &[String]) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::with_capacity(notes.len() * 2);
    for name in notes {
        map.entry(key_of(name)).or_insert_with(|| name.clone());
        map.entry(stem_of(name)).or_insert_with(|| name.clone());
    }
    map
}

/// Every `[[link]]` in the vault that resolves to a real note, as `from -> to` pairs.
fn link_values(root: &Path, notes: &[String]) -> Vec<Value> {
    let targets = link_targets(notes);
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut pairs: Vec<(String, String)> = Vec::new();
    for name in notes {
        let Ok(body) = std::fs::read_to_string(root.join(name)) else {
            continue;
        };
        for target in super::reader::links_in(&body) {
            let Some(to) = targets.get(&key_of(&target)) else {
                continue;
            };
            // A note is not connected to itself, and a note that says [[profile]] six times
            // is connected to it once. Same rule as `reader::graph`.
            if to == name {
                continue;
            }
            if seen.insert((name.clone(), to.clone())) {
                pairs.push((name.clone(), to.clone()));
            }
        }
    }
    pairs
        .into_iter()
        .map(|(from, to)| {
            let mut map = BTreeMap::new();
            map.insert("from".to_string(), Value::String(from.as_str().into()));
            map.insert("to".to_string(), Value::String(to.as_str().into()));
            Value::Map(Arc::new(map))
        })
        .collect()
}

/// The index already on disk, if it describes the vault as it is now.
fn reusable(uri: &str, want: &str) -> Option<Database> {
    let existing = Database::open(uri).ok()?;
    let mut conn = existing.connect().ok()?;
    let result = conn
        .query("MATCH (v:VaultIndex) RETURN v.fingerprint AS f")
        .ok()?;
    let stamped = result.rows.first()?.first()?;
    if *stamped == Value::String(want.into()) {
        Some(existing)
    } else {
        None
    }
}

fn open_index(db: &MemoryDb) -> Result<(Database, usize, bool), String> {
    let root = super::vault_path(db);
    let mut notes = Vec::new();
    super::collect_notes(&root, &root, &mut notes, 0);
    notes.sort();
    let want = fingerprint(&root, &notes);
    let path = index_path(&root)?;
    let uri = path.to_string_lossy().to_string();

    if path.exists() {
        // A half-written or older-shaped index shows up here as an error or a fingerprint
        // that does not match, rather than as a wrong answer.
        if let Some(existing) = reusable(&uri, &want) {
            return Ok((existing, notes.len(), false));
        }
        // Stale, unreadable, or written by an older shape of this code. Either way the
        // markdown is the truth and rebuilding is cheap, so nothing is salvaged.
        let _ = std::fs::remove_file(&path);
    }

    let database = Database::open(&uri).map_err(|e| format!("vault graph: {e}"))?;
    let mut conn = database
        .connect()
        .map_err(|e| format!("vault graph: {e}"))?;
    for ddl in [
        "CREATE INDEX vault_note_name FOR (n:Note) ON (n.name)",
        "CREATE INDEX vault_note_key FOR (n:Note) ON (n.key)",
        "CREATE INDEX vault_note_stem FOR (n:Note) ON (n.stem)",
    ] {
        conn.query(ddl)
            .map_err(|e| format!("vault graph index: {e}"))?;
    }

    let rows: Vec<Value> = notes.iter().map(|n| node_value(&root, n)).collect();
    if !rows.is_empty() {
        let mut params = BTreeMap::new();
        params.insert("notes".to_string(), Value::List(Arc::new(rows)));
        conn.query_with_params(
            "UNWIND $notes AS n CREATE (:Note {name:n.name, key:n.key, stem:n.stem, \
             title:n.title, folder:n.folder, core:n.core, modified:n.modified})",
            params,
        )
        .map_err(|e| format!("vault graph notes: {e}"))?;
    }

    let links = link_values(&root, &notes);
    if !links.is_empty() {
        let mut params = BTreeMap::new();
        params.insert("links".to_string(), Value::List(Arc::new(links)));
        conn.query_with_params(
            "UNWIND $links AS l MATCH (a:Note {name:l.from}), (b:Note {name:l.to}) \
             CREATE (a)-[:LINKS]->(b)",
            params,
        )
        .map_err(|e| format!("vault graph links: {e}"))?;
    }

    let mut params = BTreeMap::new();
    params.insert("f".to_string(), Value::String(want.as_str().into()));
    conn.query_with_params("CREATE (:VaultIndex {fingerprint:$f})", params)
        .map_err(|e| format!("vault graph stamp: {e}"))?;
    database
        .checkpoint()
        .map_err(|e| format!("vault graph checkpoint: {e}"))?;

    Ok((database, notes.len(), true))
}

/// The indexed note the caller meant.
///
/// Callers are models and operators, so `profile`, `profile.md` and `projects/ram.md` all
/// have to land. Resolved against the index rather than the filesystem so that the answer
/// is always a note the graph actually holds: a name that resolves to a file the index has
/// never heard of would produce an empty walk and look like "nothing is connected".
fn resolve(conn: &mut relate::Connection, wanted: &str) -> Result<String, String> {
    let typed = wanted
        .trim()
        .trim_start_matches("[[")
        .trim_end_matches("]]");
    let key = key_of(typed);
    let mut params = BTreeMap::new();
    params.insert("k".to_string(), Value::String(key.as_str().into()));
    // Both spellings were normalised when the node was written, so this is an indexed
    // equality rather than a scan with `toLower` and `ENDS WITH` -- and `projects/ram`
    // reaches a note stored as `projects\ram.md` on Windows, which the string comparison
    // did not.
    let found = conn
        .query_with_params(
            "MATCH (n:Note) WHERE n.key = $k OR n.stem = $k \
             RETURN n.name AS name ORDER BY name LIMIT 1",
            params,
        )
        .map_err(|e| format!("vault graph lookup: {e}"))?;
    match found.rows.first().and_then(|row| row.first()) {
        Some(Value::String(name)) => Ok(name.to_string()),
        _ => Err(format!("no note in the vault matching {wanted:?}")),
    }
}

/// Every note within `depth` links of this one, nearest first.
pub fn related(db: &MemoryDb, note: &str, depth: u32) -> Result<Related, String> {
    let depth = depth.clamp(1, MAX_DEPTH);
    let (database, notes_indexed, rebuilt) = open_index(db)?;
    let mut conn = database
        .connect()
        .map_err(|e| format!("vault graph: {e}"))?;
    let from = resolve(&mut conn, note)?;

    // The depth is written into the statement because a variable-length bound cannot be a
    // parameter. It is clamped above and never reaches here from outside that range.
    let cypher = format!(
        "MATCH p = (s:Note {{name:$n}})-[:LINKS*1..{depth}]-(o:Note) WHERE o.name <> $n \
         RETURN o.name AS name, o.title AS title, o.folder AS folder, min(length(p)) AS hops \
         ORDER BY hops ASC, name ASC LIMIT {MAX_HITS}"
    );
    let mut params = BTreeMap::new();
    params.insert("n".to_string(), Value::String(from.as_str().into()));
    let result = conn
        .query_with_params(&cypher, params)
        .map_err(|e| format!("vault graph walk: {e}"))?;

    let hits = result
        .rows
        .iter()
        .map(|row| Hit {
            note: text(row.first()),
            title: text(row.get(1)),
            folder: text(row.get(2)),
            hops: match row.get(3) {
                Some(Value::Int(n)) => *n,
                _ => 0,
            },
        })
        .collect();

    Ok(Related {
        from,
        hits,
        depth,
        notes_indexed,
        rebuilt,
    })
}

/// How two notes connect, as the shortest chain of links between them.
pub fn between(
    db: &MemoryDb,
    from: &str,
    to: &str,
) -> Result<(String, String, Vec<String>), String> {
    let (database, _, _) = open_index(db)?;
    let mut conn = database
        .connect()
        .map_err(|e| format!("vault graph: {e}"))?;
    let start = resolve(&mut conn, from)?;
    let end = resolve(&mut conn, to)?;
    if start == end {
        return Ok((start.clone(), end, vec![start]));
    }

    let cypher = format!(
        "MATCH p = shortestPath((a:Note {{name:$a}})-[:LINKS*1..{MAX_PATH_HOPS}]-(b:Note {{name:$b}})) \
         RETURN [x IN nodes(p) | x.name] AS route"
    );
    let mut params = BTreeMap::new();
    params.insert("a".to_string(), Value::String(start.as_str().into()));
    params.insert("b".to_string(), Value::String(end.as_str().into()));
    let result = conn
        .query_with_params(&cypher, params)
        .map_err(|e| format!("vault graph path: {e}"))?;

    let route = match result.rows.first().and_then(|row| row.first()) {
        Some(Value::List(items)) => items.iter().map(|v| text(Some(v))).collect(),
        _ => Vec::new(),
    };
    Ok((start, end, route))
}

fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.to_string(),
        _ => String::new(),
    }
}

/// What the model is told. Names and distances, not note contents: the notes are one
/// `read_file` away, and sending their text would be the whole vault in one tool result.
pub fn render_related(found: &Related) -> String {
    if found.hits.is_empty() {
        return format!(
            "{} links to nothing and nothing links to it. ({} notes indexed.)",
            found.from, found.notes_indexed
        );
    }
    let mut out = format!(
        "{} note(s) within {} link(s) of {} ({} notes indexed):\n",
        found.hits.len(),
        found.depth,
        found.from,
        found.notes_indexed
    );
    for hit in &found.hits {
        let title = if hit.title.is_empty() {
            String::new()
        } else {
            format!(" -- {}", hit.title)
        };
        out.push_str(&format!(
            "- {} ({} hop{}){}\n",
            hit.note,
            hit.hops,
            if hit.hops == 1 { "" } else { "s" },
            title
        ));
    }
    out
}

pub fn render_between(start: &str, end: &str, route: &[String]) -> String {
    if route.is_empty() {
        return format!("No chain of links connects {start} to {end} within {MAX_PATH_HOPS} hops.");
    }
    format!(
        "{start} connects to {end} in {} link(s):\n{}",
        route.len().saturating_sub(1),
        route
            .iter()
            .map(|n| format!("- {n}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::MemoryDb;

    /// A vault on disk, with its own index file so tests cannot collide.
    fn fixture(name: &str) -> (MemoryDb, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "aether1_related_{name}_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("vault");
        std::fs::create_dir_all(root.join("projects")).unwrap();
        std::fs::create_dir_all(root.join("daily")).unwrap();
        let db = MemoryDb::open(dir.join("memory.db")).unwrap();
        db.set_setting(
            "vault_path",
            &serde_json::Value::String(root.to_string_lossy().to_string()),
        )
        .unwrap();
        let _ = std::fs::remove_file(index_path(&root).unwrap());
        (db, root)
    }

    fn write(root: &Path, name: &str, body: &str) {
        std::fs::write(root.join(name), body).unwrap();
    }

    /// A small vault whose notes link the way a real one's do.
    fn populated(name: &str) -> (MemoryDb, PathBuf) {
        let (db, root) = fixture(name);
        write(
            &root,
            "INDEX.md",
            "# Index\n\n- [[profile]]\n- [[projects/aether1]]\n",
        );
        write(&root, "profile.md", "# Profile\n\nSee [[machine]].\n");
        write(&root, "machine.md", "# Machine\n\nRyzen 5 3600X.\n");
        write(
            &root,
            "projects/aether1.md",
            "# Aether1\n\nThe memory lives in [[projects/ram]].\n",
        );
        write(
            &root,
            "projects/ram.md",
            "# RAM upgrade\n\n2x32GB DDR4-3200.\n",
        );
        write(
            &root,
            "daily/2026-11-30.md",
            "# 2026-11-30\n\nDecided the [[projects/ram]] question.\n",
        );
        write(&root, "orphan.md", "# Orphan\n\nNothing points here.\n");
        (db, root)
    }

    /// The thing keyword search cannot do: the notes around a note, by distance.
    ///
    /// `projects/ram.md` says nothing about profiles or machines, and a scan of its words
    /// would never reach them. Two notes name it directly, and the project note it sits
    /// under is one further out.
    #[test]
    fn a_walk_returns_the_notes_around_a_note_nearest_first() {
        let (db, root) = populated("walk");
        let found = related(&db, "projects/ram.md", 2).unwrap();
        assert_eq!(found.from, "projects/ram.md");
        assert_eq!(found.notes_indexed, 7);
        assert!(found.rebuilt);

        let names: Vec<(&str, i64)> = found
            .hits
            .iter()
            .map(|h| (h.note.as_str(), h.hops))
            .collect();
        assert_eq!(
            names,
            vec![
                ("daily/2026-11-30.md", 1),
                ("projects/aether1.md", 1),
                ("INDEX.md", 2),
            ]
        );
        // The title comes from the note's own first heading, so the shortlist is readable
        // without opening anything.
        assert_eq!(found.hits[0].title, "2026-11-30");
        assert_eq!(found.hits[1].folder, "projects");
        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }

    /// Depth is the operator's dial, and it is honoured rather than advisory.
    #[test]
    fn depth_bounds_how_far_the_walk_goes() {
        let (db, root) = populated("depth");
        let one = related(&db, "ram", 1).unwrap();
        assert_eq!(one.hits.len(), 2);
        let three = related(&db, "ram", 3).unwrap();
        assert!(three.hits.len() > one.hits.len());
        // Asked for more than the ceiling, the answer is the ceiling, not a refusal.
        let far = related(&db, "ram", 99).unwrap();
        assert_eq!(far.depth, MAX_DEPTH);
        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }

    /// `ram`, `ram.md` and the full path all mean the note the operator means.
    #[test]
    fn a_note_resolves_by_stem_as_well_as_by_path() {
        let (db, root) = populated("resolve");
        for typed in [
            "projects/ram.md",
            "projects/ram",
            "ram",
            "ram.md",
            "[[ram]]",
        ] {
            assert_eq!(
                related(&db, typed, 1).unwrap().from,
                "projects/ram.md",
                "{typed:?} should resolve"
            );
        }
        // A name no note carries is an error with the name in it, not an empty answer that
        // reads as "nothing is connected".
        let missing = related(&db, "nothing-like-this", 1).unwrap_err();
        assert!(missing.contains("nothing-like-this"), "{missing}");
        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }

    /// How two notes connect, which is the question an operator asks out loud.
    #[test]
    fn a_path_between_two_notes_is_the_chain_of_links() {
        let (db, root) = populated("between");
        let (start, end, route) = between(&db, "daily/2026-11-30.md", "machine").unwrap();
        assert_eq!(start, "daily/2026-11-30.md");
        assert_eq!(end, "machine.md");
        assert_eq!(
            route,
            vec![
                "daily/2026-11-30.md",
                "projects/ram.md",
                "projects/aether1.md",
                "INDEX.md",
                "profile.md",
                "machine.md",
            ]
        );
        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }

    /// A note nothing links to is not an error, and saying so plainly is the answer.
    #[test]
    fn an_unlinked_note_says_so_rather_than_failing() {
        let (db, root) = populated("orphan");
        let found = related(&db, "orphan.md", 3).unwrap();
        assert!(found.hits.is_empty());
        assert!(render_related(&found).contains("links to nothing"));
        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }

    /// The vault is the truth: editing a note shows up in the next walk.
    ///
    /// The failure this is written against is an index that answers from the vault as it was
    /// when the app started, which would make the companion confidently wrong about its own
    /// memory -- the worst kind of cache.
    #[test]
    fn a_new_link_is_seen_without_anything_being_told_to_rebuild() {
        let (db, root) = populated("stale");
        let before = related(&db, "orphan.md", 1).unwrap();
        assert!(before.hits.is_empty());
        assert!(before.rebuilt);

        // Nothing changed, so the second call reuses the index rather than rebuilding it.
        let again = related(&db, "orphan.md", 1).unwrap();
        assert!(!again.rebuilt, "an unchanged vault should not be reindexed");

        write(&root, "machine.md", "# Machine\n\nRyzen. See [[orphan]].\n");
        let after = related(&db, "orphan.md", 1).unwrap();
        assert!(after.rebuilt, "an edited vault should be reindexed");
        assert_eq!(
            after
                .hits
                .iter()
                .map(|h| h.note.as_str())
                .collect::<Vec<_>>(),
            vec!["machine.md"]
        );
        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }

    /// Renaming a note invalidates the index, which the first fingerprint did not notice.
    ///
    /// A rename leaves the note count, the total bytes and every file's mtime exactly as
    /// they were -- verified: `mv` does not touch mtime -- so a fingerprint made of those
    /// totals does not move, and the walk goes on returning a path that is no longer on
    /// disk. Found by review on #316.
    #[test]
    fn a_renamed_note_is_not_answered_from_the_old_index() {
        let (db, root) = populated("rename");
        let first = related(&db, "projects/aether1.md", 1).unwrap();
        assert!(
            first.hits.iter().any(|h| h.note == "projects/ram.md"),
            "{:?}",
            first.hits
        );

        // Same name length, same contents, same mtime: only the name changes.
        std::fs::rename(root.join("projects/ram.md"), root.join("projects/mem.md")).unwrap();
        let after = related(&db, "projects/aether1.md", 1).unwrap();
        assert!(after.rebuilt, "a rename has to invalidate the index");
        assert!(
            !after.hits.iter().any(|h| h.note == "projects/ram.md"),
            "the old name is gone from disk and must be gone from the answer: {:?}",
            after.hits
        );
        // The link in aether1.md now dangles, so only its own backlink remains -- the walk
        // is short rather than wrong.
        assert_eq!(
            after
                .hits
                .iter()
                .map(|h| h.note.as_str())
                .collect::<Vec<_>>(),
            vec!["INDEX.md"]
        );
        // And the note under its new name is indexed and reachable.
        assert_eq!(related(&db, "mem", 1).unwrap().from, "projects/mem.md");
        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }

    /// An edit that keeps a note's size, inside the same second, still invalidates the index.
    #[test]
    fn a_same_size_edit_in_the_same_second_is_still_seen() {
        let (db, root) = populated("samesize");
        let before = related(&db, "orphan.md", 1).unwrap();
        assert!(before.hits.is_empty());
        // Same byte count as the starter machine.md, with a link where there was none.
        let original = std::fs::read_to_string(root.join("machine.md")).unwrap();
        let prefix = "# Machine\n\n[[orphan]]";
        let edited = format!("{prefix}{}", " ".repeat(original.len() - prefix.len()));
        assert_eq!(edited.len(), original.len(), "the test needs equal sizes");
        std::fs::write(root.join("machine.md"), &edited).unwrap();

        let after = related(&db, "orphan.md", 1).unwrap();
        assert!(
            after.rebuilt,
            "a same-size edit has to invalidate the index"
        );
        assert_eq!(
            after
                .hits
                .iter()
                .map(|h| h.note.as_str())
                .collect::<Vec<_>>(),
            vec!["machine.md"]
        );
        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }

    /// A folder-qualified name resolves whichever separator the platform spells it with.
    ///
    /// `collect_notes` uses the native separator, so on Windows a nested note is
    /// `projects\ram.md` while a `[[projects/ram]]` link and an operator typing a path use a
    /// forward slash. CI only builds Linux, so the platform that breaks is the one nothing
    /// here would notice -- this tests the rule rather than the filesystem, which is the only
    /// way to catch it from this side. Found by review on #316.
    #[test]
    fn a_windows_spelled_note_resolves_by_its_forward_slash_name() {
        assert_eq!(key_of(r"projects\ram.md"), "projects/ram");
        assert_eq!(key_of("projects/ram.md"), "projects/ram");
        assert_eq!(key_of("projects/ram"), "projects/ram");
        assert_eq!(key_of("Projects/RAM.md"), "projects/ram");
        assert_eq!(key_of(r"daily\2026-11-30.md"), "daily/2026-11-30");

        // The index stores both spellings reduced to this one, so a vault collected with
        // native separators answers a forward-slash lookup and the other way round.
        let windows_names: Vec<String> = [r"INDEX.md", r"projects\ram.md"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let table = link_targets(&windows_names);
        assert_eq!(
            table.get("projects/ram").map(String::as_str),
            Some(r"projects\ram.md"),
            "a forward-slash link must reach a backslash-stored note"
        );
        assert_eq!(
            table.get("ram").map(String::as_str),
            Some(r"projects\ram.md")
        );
    }

    /// Nothing is written beside the operator's notes. This is the whole bargain.
    #[test]
    fn the_index_never_lands_inside_the_vault() {
        let (db, root) = populated("outside");
        related(&db, "ram", 2).unwrap();

        let index = index_path(&root).unwrap();
        assert!(index.exists(), "the index should have been built");
        assert!(
            !index.starts_with(&root),
            "{} must not be inside {}",
            index.display(),
            root.display()
        );

        // No lock file, no `.relate/`, no generated index.md or log.md: the vault holds
        // exactly the notes the test wrote.
        let mut found = Vec::new();
        super::super::collect_notes(&root, &root, &mut found, 0);
        found.sort();
        assert_eq!(
            found,
            vec![
                "INDEX.md",
                "daily/2026-11-30.md",
                "machine.md",
                "orphan.md",
                "profile.md",
                "projects/aether1.md",
                "projects/ram.md",
            ]
        );
        let stray: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| !n.ends_with(".md") && n != "projects" && n != "daily")
            .collect();
        assert!(stray.is_empty(), "the vault gained {stray:?}");
        let _ = std::fs::remove_file(index);
    }

    /// The path the model actually takes: the tool, its arguments, and the text it gets.
    ///
    /// Everything else here tests the walk. This tests the thing that ships -- the tool is
    /// registered, its argument names are the ones the model is told about, and what comes
    /// back is a shortlist with distances rather than a blob of note contents.
    #[test]
    fn the_tool_answers_with_a_shortlist_the_model_can_read() {
        use crate::tools::{Tool, ToolContext};

        let (db, root) = populated("tool");
        let tool = crate::tools::builtin::RelatedNotes;
        assert_eq!(tool.name(), "related_notes");
        assert!(!tool.mutating(), "following links changes nothing");

        let ctx = ToolContext::new(&db);
        let near = tool
            .call(&serde_json::json!({"note": "ram", "depth": 1}), &ctx)
            .unwrap();
        assert!(near.result.contains("projects/ram.md"), "{}", near.result);
        assert!(near.result.contains("(1 hop)"), "{}", near.result);
        assert!(
            near.result.contains("daily/2026-11-30.md"),
            "{}",
            near.result
        );
        // The notes themselves are not in it -- that is what read_file is for.
        assert!(
            !near.result.contains("DDR4-3200"),
            "the tool should not return note bodies: {}",
            near.result
        );

        let chain = tool
            .call(
                &serde_json::json!({"note": "daily/2026-11-30.md", "to": "machine"}),
                &ctx,
            )
            .unwrap();
        assert!(chain.result.contains("5 link(s)"), "{}", chain.result);
        assert!(chain.result.contains("profile.md"), "{}", chain.result);

        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }

    /// The duplicated rule has to keep answering what `reader::resolve_links` answers.
    ///
    /// This is the test that earns the lookup table. The table exists because scanning the
    /// note list once per link is quadratic, and the price of it is a second copy of the
    /// resolution rule -- so the two are checked against each other over the cases that
    /// distinguish them: a stem that appears in two folders, mixed case, an explicit folder
    /// path, a trailing `.md`, and a target no note carries.
    #[test]
    fn resolution_agrees_with_the_readers_own_rule() {
        let notes: Vec<String> = [
            "INDEX.md",
            "archive/ram.md",
            "daily/2026-11-30.md",
            "profile.md",
            "projects/ram.md",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let table = link_targets(&notes);

        for target in [
            "ram",
            "RAM",
            "ram.md",
            "projects/ram",
            "archive/ram",
            "Profile",
            "daily/2026-11-30",
            "index",
            "nothing-here",
        ] {
            let theirs = super::super::reader::resolve_links(&[target.to_string()], &notes)
                .first()
                .and_then(|l| l.note.clone());
            let ours = table
                .get(&target.trim_end_matches(".md").to_ascii_lowercase())
                .cloned();
            assert_eq!(ours, theirs, "{target:?} resolved differently");
        }
    }

    /// An empty vault answers rather than erroring: a first run has notes but no links yet.
    #[test]
    fn a_vault_with_no_links_still_answers() {
        let (db, root) = fixture("bare");
        write(&root, "INDEX.md", "# Index\n\nNothing yet.\n");
        let found = related(&db, "INDEX.md", 2).unwrap();
        assert!(found.hits.is_empty());
        assert_eq!(found.notes_indexed, 1);
        let _ = std::fs::remove_file(index_path(&root).unwrap());
    }
}

//! Connector recipes: the programs AETHER1 knows how to start as connectors, written down.
//!
//! A recipe is a name, a command line and what that command needs -- a folder to be pointed
//! at, a file to keep its state in, a way out to the network. It is not an installer.
//! AETHER1 does not download programs on a connector's behalf: the program has to be on
//! this machine already, and each recipe says how to put it there. What a recipe saves the
//! operator is working out the rest, which is where the mistakes were: the right arguments,
//! the state file a server would otherwise try to write beside its own read-only code, and
//! which servers cannot work yet.
//!
//! Nothing here is added by itself. A recipe becomes a connector in exactly two ways, and
//! both are the operator's decision: pressing Add on it in Settings, or approving the card
//! the `add_connector` tool puts in front of them.
//!
//! Each one was started in AETHER1's box and asked for its tools before it was written down.
//! What was found, including what does not work, is in the `caveat`.

use serde::Serialize;

use super::{Server, MAX_SERVERS};

/// One program AETHER1 knows how to run as a connector.
#[derive(Debug, Clone, Copy)]
pub struct Recipe {
    /// Becomes the connector's name, so it is also a folder name: see `valid_name`.
    pub id: &'static str,
    pub title: &'static str,
    /// One sentence, in the words a person asks for the thing in. `find_connector` matches
    /// a request against this.
    pub summary: &'static str,
    pub command: &'static str,
    /// `{folder}` is replaced by the folder the operator names, and that folder is bound
    /// into the box read-only.
    pub args: &'static [&'static str],
    /// Environment the program is started with, on top of the nothing it otherwise gets.
    /// `{own}` is the connector's own writable folder.
    pub env: &'static [(&'static str, &'static str)],
    /// What the folder is for, when the recipe takes one; `None` when it takes none.
    pub folder: Option<&'static str>,
    /// Whether it needs to reach the network. A connector gets none, so a recipe that
    /// needs one is listed and says that it cannot work yet.
    pub needs_network: bool,
    /// What does not work, in plain words. Empty when nothing was found.
    pub caveat: &'static str,
    /// How to put the program on this machine. AETHER1 does not run this.
    pub install: &'static str,
}

/// Where each install line puts the program matters: the box shows a connector the system
/// directories and the folders the operator names, and a program installed under the home
/// folder is not among them. Said once here, and repeated in each line that needs it.
const WHERE: &str = "Install it somewhere system-wide such as /usr/local or /opt, not under \
    your home folder, which a connector cannot see.";

pub const RECIPES: &[Recipe] = &[
    Recipe {
        id: "time",
        title: "Time and time zones",
        summary: "tell the current time in any time zone and convert a time between zones",
        command: "mcp-server-time",
        args: &[],
        env: &[],
        folder: None,
        needs_network: false,
        caveat: "",
        install: "pip install mcp-server-time",
    },
    Recipe {
        id: "files",
        title: "Read files in one folder",
        summary: "read, list and search the files in one folder",
        command: "mcp-server-filesystem",
        args: &["{folder}"],
        env: &[],
        folder: Some("the one folder it may read"),
        needs_network: false,
        caveat: "Read only: the folder is shared read-only, so its write and edit tools fail.",
        install: "npm install -g @modelcontextprotocol/server-filesystem  (the current \
            release asks for Node 24; on an older Node npm quietly installs a 2024 release \
            instead, so check the version it reports in Settings)",
    },
    Recipe {
        id: "git",
        title: "Read a git repository",
        summary: "show the status, history, branches and diffs of one git repository",
        command: "mcp-server-git",
        args: &["--repository", "{folder}"],
        env: &[],
        folder: Some("the repository it may read"),
        needs_network: false,
        caveat: "Read only: the repository is shared read-only, so add, commit and checkout fail.",
        install: "pip install mcp-server-git",
    },
    Recipe {
        id: "memory",
        title: "A knowledge graph it remembers",
        summary: "remember facts as a graph of entities and relations, and recall them later",
        command: "mcp-server-memory",
        args: &[],
        env: &[("MEMORY_FILE_PATH", "{own}/memory.jsonl")],
        folder: None,
        needs_network: false,
        caveat: "Kept in the connector's own folder, apart from the vault. The vault is what \
            Aurora already remembers with; this is a second, separate memory.",
        install: "npm install -g @modelcontextprotocol/server-memory",
    },
    Recipe {
        id: "thinking",
        title: "Step-by-step thinking",
        summary:
            "work through a hard problem as a numbered sequence of thoughts that can be revised",
        command: "mcp-server-sequential-thinking",
        args: &[],
        env: &[],
        folder: None,
        needs_network: false,
        caveat: "",
        install: "npm install -g @modelcontextprotocol/server-sequential-thinking",
    },
    Recipe {
        id: "fetch",
        title: "Fetch a web page",
        summary: "fetch a web page and turn it into text",
        command: "mcp-server-fetch",
        args: &[],
        env: &[],
        folder: None,
        needs_network: true,
        caveat: "Cannot work yet: a connector is given no network, and this one exists to \
            reach one. Aurora's own fetch_url does this job, through the egress gate.",
        install: "pip install mcp-server-fetch",
    },
    Recipe {
        id: "everything",
        title: "Test server",
        summary: "a server that exercises every part of the protocol, for trying out connectors",
        command: "mcp-server-everything",
        args: &[],
        env: &[],
        folder: None,
        needs_network: false,
        caveat: "A test fixture, not something to ask for help with anything.",
        install: "npm install -g @modelcontextprotocol/server-everything",
    },
];

/// One recipe by id.
pub fn get(id: &str) -> Option<&'static Recipe> {
    RECIPES.iter().find(|r| r.id.eq_ignore_ascii_case(id))
}

/// A recipe as the settings pane and the model are shown it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RecipeView {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub command: String,
    pub folder: Option<String>,
    pub needs_network: bool,
    pub caveat: String,
    pub install: String,
    /// Whether a connector of this name is already set up.
    pub added: bool,
}

pub fn view(existing: &[Server]) -> Vec<RecipeView> {
    RECIPES
        .iter()
        .map(|r| RecipeView {
            id: r.id.to_string(),
            title: r.title.to_string(),
            summary: r.summary.to_string(),
            command: r.command.to_string(),
            folder: r.folder.map(str::to_string),
            needs_network: r.needs_network,
            caveat: r.caveat.to_string(),
            install: format!("{} {WHERE}", r.install),
            added: existing.iter().any(|s| s.name == r.id),
        })
        .collect()
}

/// The connector a recipe makes, before it has been checked.
///
/// `folder` is what the operator named for the recipe's `{folder}`. It is required when the
/// recipe takes one and refused when it does not, so a stray argument cannot ride along.
/// Whether the folder is a sane thing to hand over is not decided here: `Server`s are
/// validated where they are saved, and the same floor applies to a recipe as to a command
/// line typed by hand.
pub fn build(recipe: &Recipe, folder: Option<&str>) -> Result<Server, String> {
    let folder = match (
        recipe.folder,
        folder.map(str::trim).filter(|f| !f.is_empty()),
    ) {
        (Some(_), Some(f)) => {
            if !std::path::Path::new(f).is_absolute() {
                return Err(format!(
                    "{}: the folder has to be a full path starting with /, not {f:?}",
                    recipe.id
                ));
            }
            if !std::path::Path::new(f).is_dir() {
                return Err(format!(
                    "{}: {f} is not a folder on this machine",
                    recipe.id
                ));
            }
            Some(f)
        }
        (Some(what), None) => {
            return Err(format!(
                "{} needs {what}: name it with the folder argument",
                recipe.id
            ))
        }
        (None, Some(_)) => {
            return Err(format!("{} does not take a folder", recipe.id));
        }
        (None, None) => None,
    };
    Ok(Server {
        name: recipe.id.to_string(),
        command: recipe.command.to_string(),
        args: recipe
            .args
            .iter()
            .map(|a| a.replace("{folder}", folder.unwrap_or_default()))
            .collect(),
        env: recipe
            .env
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
        status: "not checked yet".to_string(),
        ..Server::default()
    })
}

/// Whether the list has room for one more.
pub fn has_room(existing: &[Server]) -> Result<(), String> {
    if existing.len() >= MAX_SERVERS {
        return Err(format!(
            "at most {MAX_SERVERS} connectors can be configured"
        ));
    }
    Ok(())
}

/// Recipes whose title or summary shares words with `query`, best first.
///
/// The same word-overlap `connectors::search` uses on tool descriptions, for the same reason:
/// the catalogue is a handful of short lines.
pub fn matching(query: &str) -> Vec<&'static Recipe> {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2)
        .map(str::to_ascii_lowercase)
        .collect();
    let mut scored: Vec<(usize, &Recipe)> = RECIPES
        .iter()
        .map(|r| {
            let hay = format!("{} {} {}", r.id, r.title, r.summary).to_ascii_lowercase();
            (words.iter().filter(|w| hay.contains(w.as_str())).count(), r)
        })
        .filter(|(score, _)| *score > 0)
        .collect();
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    scored.into_iter().map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_recipe_is_a_valid_connector_name_and_a_unique_one() {
        let mut seen = std::collections::BTreeSet::new();
        for r in RECIPES {
            super::super::valid_name(r.id).unwrap_or_else(|e| panic!("{}: {e}", r.id));
            assert!(seen.insert(r.id), "{} is listed twice", r.id);
        }
    }

    #[test]
    fn a_recipe_that_takes_a_folder_will_not_be_added_without_one() {
        let files = get("files").unwrap();
        let why = build(files, None).expect_err("it needs a folder");
        assert!(why.contains("the one folder it may read"), "{why}");
        assert!(build(files, Some("relative/path")).is_err());
        assert!(build(files, Some("/definitely/not/here")).is_err());
    }

    #[test]
    fn a_recipe_that_takes_none_refuses_one() {
        let why = build(get("time").unwrap(), Some("/tmp")).expect_err("no folder wanted");
        assert!(why.contains("does not take a folder"), "{why}");
    }

    #[test]
    fn the_folder_lands_where_the_recipe_says() {
        let git = build(get("git").unwrap(), Some("/tmp")).unwrap();
        assert_eq!(git.args, vec!["--repository", "/tmp"]);
        let files = build(get("files").unwrap(), Some("/tmp")).unwrap();
        assert_eq!(files.args, vec!["/tmp"]);
    }

    #[test]
    fn a_recipe_carries_its_environment_and_nothing_else_does() {
        let memory = build(get("memory").unwrap(), None).unwrap();
        assert_eq!(
            memory.env.get("MEMORY_FILE_PATH").map(String::as_str),
            Some("{own}/memory.jsonl")
        );
        assert!(build(get("time").unwrap(), None).unwrap().env.is_empty());
    }

    /// A recipe that needs the network must say it cannot work, because a connector has
    /// none -- listing it without saying so would offer something known not to run.
    #[test]
    fn a_recipe_that_needs_the_network_says_it_cannot_work_yet() {
        for r in RECIPES.iter().filter(|r| r.needs_network) {
            assert!(
                r.caveat.contains("Cannot work yet"),
                "{}: {}",
                r.id,
                r.caveat
            );
        }
    }

    #[test]
    fn a_request_finds_the_recipe_that_answers_it() {
        let found = matching("what time is it in Tokyo");
        assert_eq!(found.first().map(|r| r.id), Some("time"));
        assert!(matching("zzzz").is_empty());
    }

    #[test]
    fn the_view_says_what_is_already_added() {
        let have = vec![Server {
            name: "time".to_string(),
            ..Server::default()
        }];
        let v = view(&have);
        assert!(v.iter().find(|r| r.id == "time").unwrap().added);
        assert!(!v.iter().find(|r| r.id == "git").unwrap().added);
    }
}

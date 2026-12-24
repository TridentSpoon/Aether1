//! Whose conversations and whose memories a turn belongs to.
//!
//! `members` decides *who is asking* and what they may do. This module decides *whose
//! things they see*. Until now there was one answer to that: everybody in the house saw the
//! owner's history and the owner's vault, because there was only ever one of each. The
//! module docs in `members` promised the split ("per member: their conversations, their
//! memories") and left it for this change.
//!
//! # Three spaces
//!
//! - **The owner's.** Everything written before members existed, the desktop window, and
//!   every request that arrives without a caller. Nothing about it moves: the same session
//!   ids, the same vault at the same path. A single-operator install cannot tell this module
//!   exists.
//! - **A member's.** Their own conversations and their own vault. Nobody else's turn can
//!   reach them, the owner's included, and their turn cannot reach anybody else's.
//! - **The household's.** What a shared device sees. A screen on a kitchen wall resolves to
//!   no member (see `members::Caller::Shared`), and who is standing in front of it is not
//!   something its credential can establish -- so it gets one space of its own, shared by
//!   whoever uses it, and never the owner's. A device whose member was removed resolves
//!   here too, which keeps what that member wrote out of reach of whoever holds the device
//!   now.
//!
//! # Conversations: a key nobody can type
//!
//! A conversation id comes from the client, and has always been checked against one rule:
//! letters, digits, `-` and `_` (`commands::valid_session_id`). So a member's conversation
//! is stored under `@<member id>/<id>` and the household's under `@household/<id>` --
//! characters no client is allowed to send. The owner's ids are stored exactly as they
//! were, so nothing already on disk is renamed, and no request can name somebody else's
//! conversation however it spells the id. Two members can both have a conversation called
//! `default` because they are, in storage, two different conversations.
//!
//! Isolation by construction rather than by a `WHERE` clause somebody has to remember: the
//! storage key is derived from the caller, so reading, clearing and deleting a conversation
//! cannot reach one that belongs to someone else. The one query that has to filter is the
//! history list, and `MemoryDb::list_sessions_in` takes the space's prefix as an argument
//! rather than as an afterthought.
//!
//! # Memories: a vault each
//!
//! The owner's vault stays where it is (`vault::vault_path`). A member's lives beside the
//! database, in `members/<id>/vault`, and the household's in `household/vault`. Not inside
//! the owner's vault: a member's notes are not the owner's notes, and Obsidian pointed at
//! the owner's vault should not find them.
//!
//! # A turn is a thread
//!
//! The space is carried in a thread-local for the same reason `vault::consulted` and
//! `peers::Relaying` are: a turn runs to completion on one blocking thread, and priming,
//! the tool loop and the vault tools all run inside it. Threading a space parameter through
//! every one of those call sites would be a change to code that otherwise has no interest
//! in who is asking -- and one missed site would be a leak.
//!
//! Outside a `Speaking` guard the space is the owner's. That is what keeps the desktop and
//! the CLI unchanged, and it is why every HTTP route that touches a conversation or the
//! vault opens a guard from its caller before it does anything else.
//! `scripts/check_member_spaces.sh` holds the server to that.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use crate::llm::MemoryDb;
use crate::members::{Caller, OWNER_ID};

/// The prefix every stored key that is not the owner's starts with. Not a character a
/// client may put in a conversation id, which is the whole of the isolation argument.
const SIGIL: char = '@';

/// The name the household's space is stored and filed under. Not a member id: those start
/// with `m` (`members::new_id`) and the owner's is `owner`.
const HOUSEHOLD: &str = "household";

/// Whose conversations and memories a turn reads and writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Space {
    Owner,
    Member(String),
    Household,
}

impl Space {
    /// The space a caller's requests belong to.
    pub fn of(caller: &Caller) -> Space {
        match caller {
            Caller::Member(member) if member.id == OWNER_ID => Space::Owner,
            Caller::Member(member) => Space::Member(member.id.clone()),
            Caller::Shared { .. } => Space::Household,
        }
    }

    /// The stored-key prefix, or `None` for the owner, whose keys are stored as typed.
    pub fn prefix(&self) -> Option<String> {
        match self {
            Space::Owner => None,
            Space::Member(id) => Some(format!("{SIGIL}{id}/")),
            Space::Household => Some(format!("{SIGIL}{HOUSEHOLD}/")),
        }
    }

    /// The key a conversation called `id` is stored under in this space.
    pub fn storage_key(&self, id: &str) -> String {
        match self.prefix() {
            None => id.to_string(),
            Some(prefix) => format!("{prefix}{id}"),
        }
    }

    /// The id a client knows a stored conversation by, if it belongs to this space.
    ///
    /// `None` for a key from another space, so a caller that strips keys for display cannot
    /// accidentally show somebody else's.
    pub fn client_id<'a>(&self, key: &'a str) -> Option<&'a str> {
        match self.prefix() {
            None if key.starts_with(SIGIL) => None,
            None => Some(key),
            Some(prefix) => key.strip_prefix(prefix.as_str()),
        }
    }

    /// Which space a stored key belongs to. Reads a key written by an older build -- which
    /// never has the sigil -- as the owner's, which is what it is.
    pub fn of_key(key: &str) -> Space {
        let Some(rest) = key.strip_prefix(SIGIL) else {
            return Space::Owner;
        };
        match rest.split_once('/') {
            Some((HOUSEHOLD, _)) => Space::Household,
            Some((id, _)) if !id.is_empty() => Space::Member(id.to_string()),
            // Malformed: carries the sigil but no space. Nobody's, so nobody gets it -- the
            // household is the space that can be trusted with least, and it is not the
            // owner's.
            _ => Space::Household,
        }
    }

    /// Where this space's vault lives, or `None` for the owner, whose vault is wherever
    /// `vault::vault_path` has always said.
    pub fn vault_root(&self, db: &MemoryDb) -> Option<PathBuf> {
        let base = db
            .dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        match self {
            Space::Owner => None,
            Space::Member(id) => Some(base.join("members").join(safe_dir(id)).join("vault")),
            Space::Household => Some(base.join(HOUSEHOLD).join("vault")),
        }
    }

    /// Whether this space shares the household's companion rather than having one of its
    /// own.
    ///
    /// The household's space is the shared companion, so it shares by definition and is not
    /// a row anyone has to tick. The owner's space reads the owner's row like anybody
    /// else's: a house with one companion for everybody includes whoever runs it.
    pub fn shares_aurora(&self, db: &MemoryDb) -> bool {
        match self {
            Space::Household => true,
            Space::Owner => db.member_shares_aurora(OWNER_ID),
            Space::Member(id) => db.member_shares_aurora(id),
        }
    }

    /// Who this space belongs to, in words, for a sentence an operator reads.
    pub fn describe(&self, db: &MemoryDb) -> String {
        match self {
            Space::Owner => db.owner().name,
            Space::Member(id) => match db.member(id) {
                Ok(Some(member)) => member.name,
                _ => "somebody no longer in the household".to_string(),
            },
            Space::Household => "the household".to_string(),
        }
    }
}

/// A member id as a directory name. Ids are minted by `members::new_id` and are `m` and
/// hex, but this is the one place an id becomes a path, so it is not trusted to stay that
/// way: anything other than a letter or digit is dropped.
fn safe_dir(id: &str) -> String {
    let cleaned: String = id.chars().filter(char::is_ascii_alphanumeric).collect();
    if cleaned.is_empty() {
        "unnamed".to_string()
    } else {
        cleaned
    }
}

#[derive(Clone)]
struct Current {
    space: Space,
    /// The vault this turn may read and write, for `fs_guard`, which has no database handle.
    /// `None` in the owner's space.
    vault: Option<PathBuf>,
}

thread_local! {
    static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
}

/// The space this thread is speaking in. The owner's outside any guard.
pub fn current() -> Space {
    CURRENT.with(|c| {
        c.borrow()
            .as_ref()
            .map(|current| current.space.clone())
            .unwrap_or(Space::Owner)
    })
}

/// The vault a turn outside the owner's space is fenced into, for the filesystem guard.
/// `None` in the owner's space, which reads under the rules it always has.
pub fn fenced_vault() -> Option<PathBuf> {
    CURRENT.with(|c| {
        c.borrow()
            .as_ref()
            .and_then(|current| current.vault.clone())
    })
}

/// Holds a space on this thread until dropped, and puts back whatever was there before --
/// so a guard opened inside another (an approval that resumes somebody else's conversation)
/// does not leave the outer turn speaking in the wrong space.
pub struct Speaking {
    previous: Option<Current>,
}

impl Speaking {
    pub fn begin(space: Space, db: &MemoryDb) -> Speaking {
        let vault = space.vault_root(db);
        if let Some(vault) = &vault {
            // Made here rather than by the first tool that reaches for it: the filesystem
            // guard canonicalizes its roots, and a root that does not exist yet matches
            // nothing, which would refuse a member's first note in their own vault.
            let _ = std::fs::create_dir_all(vault);
        }
        let previous = CURRENT.with(|c| c.replace(Some(Current { space, vault })));
        Speaking { previous }
    }

    /// Opens the space a caller's request belongs to.
    pub fn for_caller(caller: &Caller, db: &MemoryDb) -> Speaking {
        Speaking::begin(Space::of(caller), db)
    }

    /// Opens a child's space for the owner to read, and refuses anybody who is not a child.
    ///
    /// The one way into somebody else's space. Trident's design gives the owner a child's
    /// conversations and notes and nobody else's -- a teen's stay private, and an adult's
    /// always were -- so the age group is checked here, at the door, rather than by each
    /// route that reads. The routes that use this check that the caller is the owner.
    pub fn for_child(db: &MemoryDb, member_id: &str) -> Result<Speaking, String> {
        if db.age_group(member_id) != crate::members::AgeGroup::Child {
            return Err(
                "Only a child's conversations and notes can be read by the owner. A teen's \
                 and an adult's are their own."
                    .to_string(),
            );
        }
        Ok(Speaking::begin(Space::Member(member_id.to_string()), db))
    }
}

impl Drop for Speaking {
    fn drop(&mut self) {
        let previous = self.previous.take();
        CURRENT.with(|c| *c.borrow_mut() = previous);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::members::{Authority, Member};

    fn member(id: &str) -> Caller {
        Caller::Member(Member {
            id: id.to_string(),
            name: "Millie".to_string(),
            authority: Authority::Member,
        })
    }

    fn temp_db(tag: &str) -> MemoryDb {
        let dir = std::env::temp_dir().join(format!(
            "aether1-spaces-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        MemoryDb::open(dir.join("aether1_memory.db")).unwrap()
    }

    #[test]
    fn only_a_childs_space_can_be_opened_for_the_owner() {
        let db = temp_db("for-child");
        let child = db.add_member("Leo").unwrap();
        let teen = db.add_member("Maya").unwrap();
        let adult = db.add_member("Sam").unwrap();
        db.set_age_group(&child.id, crate::members::AgeGroup::Child)
            .unwrap();
        db.set_age_group(&teen.id, crate::members::AgeGroup::Teen)
            .unwrap();
        assert!(Speaking::for_child(&db, &teen.id).is_err());
        assert!(Speaking::for_child(&db, &adult.id).is_err());
        assert!(Speaking::for_child(&db, OWNER_ID).is_err());
        assert!(Speaking::for_child(&db, "m-nobody").is_err());
        let _speaking = Speaking::for_child(&db, &child.id).expect("a child's space");
        assert_eq!(current(), Space::Member(child.id.clone()));
    }

    #[test]
    fn the_owner_keeps_every_id_exactly_as_it_was() {
        // Nothing already on disk may be renamed by this change.
        let owner = Space::of(&Caller::Member(Member::owner("Trident")));
        assert_eq!(owner, Space::Owner);
        assert_eq!(owner.storage_key("default"), "default");
        assert_eq!(owner.storage_key("c1abc"), "c1abc");
    }

    #[test]
    fn a_member_and_a_shared_screen_store_under_keys_no_client_may_send() {
        let millie = Space::of(&member("m1f"));
        let kitchen = Space::of(&Caller::Shared {
            device: "Kitchen screen".to_string(),
        });
        assert_eq!(millie.storage_key("default"), "@m1f/default");
        assert_eq!(kitchen.storage_key("default"), "@household/default");
        // The isolation argument rests on this: a client cannot spell either key.
        for key in [millie.storage_key("default"), kitchen.storage_key("x")] {
            assert!(
                crate::commands::valid_session_id(Some(key.clone())).is_err(),
                "a client could name {key}"
            );
        }
    }

    #[test]
    fn a_stored_key_is_shown_only_to_its_own_space() {
        let millie = Space::Member("m1f".to_string());
        let owner = Space::Owner;
        assert_eq!(millie.client_id("@m1f/default"), Some("default"));
        assert_eq!(owner.client_id("@m1f/default"), None);
        assert_eq!(owner.client_id("default"), Some("default"));
        assert_eq!(millie.client_id("default"), None);
        assert_eq!(Space::Member("m2".into()).client_id("@m1f/default"), None);
        assert_eq!(Space::Household.client_id("@household/a"), Some("a"));
        assert_eq!(Space::Household.client_id("@m1f/a"), None);
    }

    #[test]
    fn a_key_says_whose_it_is() {
        assert_eq!(Space::of_key("default"), Space::Owner);
        assert_eq!(Space::of_key("@m1f/default"), Space::Member("m1f".into()));
        assert_eq!(Space::of_key("@household/c1"), Space::Household);
        // A malformed key is nobody's, and nobody is not the owner.
        assert_eq!(Space::of_key("@"), Space::Household);
        assert_eq!(Space::of_key("@/x"), Space::Household);
    }

    #[test]
    fn each_space_has_its_own_vault_and_the_owner_keeps_theirs() {
        let db = temp_db("vaults");
        assert_eq!(Space::Owner.vault_root(&db), None);
        let millie = Space::Member("m1f".into()).vault_root(&db).unwrap();
        let ben = Space::Member("m2a".into()).vault_root(&db).unwrap();
        let house = Space::Household.vault_root(&db).unwrap();
        assert_ne!(millie, ben);
        assert_ne!(millie, house);
        assert!(millie.ends_with("members/m1f/vault"));
        // An id is never trusted to stay a safe directory name.
        let odd = Space::Member("../../etc".into()).vault_root(&db).unwrap();
        assert!(odd.ends_with("members/etc/vault"), "{}", odd.display());
    }

    #[test]
    fn the_space_is_the_owners_outside_a_guard_and_restored_after_one() {
        let db = temp_db("guard");
        assert_eq!(current(), Space::Owner);
        assert_eq!(fenced_vault(), None);
        {
            let _outer = Speaking::begin(Space::Member("m1f".into()), &db);
            assert_eq!(current(), Space::Member("m1f".into()));
            let fenced = fenced_vault().unwrap();
            assert!(fenced.is_dir(), "the fence must exist to be canonicalized");
            {
                let _inner = Speaking::begin(Space::Household, &db);
                assert_eq!(current(), Space::Household);
            }
            assert_eq!(current(), Space::Member("m1f".into()));
        }
        assert_eq!(current(), Space::Owner);
        assert_eq!(fenced_vault(), None);
    }

    #[test]
    fn a_guard_on_one_thread_is_not_seen_on_another() {
        let db = temp_db("threads");
        let _guard = Speaking::begin(Space::Member("m1f".into()), &db);
        let elsewhere = std::thread::spawn(current).join().unwrap();
        assert_eq!(elsewhere, Space::Owner);
    }
}

//! Who is asking, in a house with more than one person in it.
//!
//! Everything in AETHER1 up to now has had exactly one operator. One vault, one set of
//! memories, one history, one consent surface, and one person whose preferences the
//! companion holds. That is the right shape for a laptop and the wrong shape for the thing
//! this is becoming: **one AETHER1 on the machine, which each member of a household talks
//! to as an individual.**
//!
//! Note what that is *not*. It is not an instance per person. The most expensive thing on
//! this machine is the resident model, and `background_services` owns its life while
//! `llm::providers` knows that asking for a different `num_ctx` makes the server load a
//! second copy of it. Four people must be four conversations against one resident model,
//! not four models on one card. So there is one program, one boundary, one model -- and a
//! member attached to each request that arrives.
//!
//! # What splits, and what must not
//!
//! Per member: their conversations, their memories, their name for the companion, their
//! voice. A later change moves those; this one builds the spine they hang on.
//!
//! **Not** per member: the sandbox, the egress policy, the four autonomy levels, and the
//! settings. A boundary you can have four of is not a boundary, and a settings write
//! reaches `code_run_unconfined` -- so `Authority` below exists to say that a member who
//! can talk to the companion is not thereby a member who can turn the sandbox off.
//!
//! # Authority is not symmetric, and that is the whole point
//!
//! A child asking for the hall light to be turned off is fine. The same child tapping
//! *approve* on a `run_command` proposal is the machine. The tool contract already
//! separates reading from acting (`tools::mutating`, `always_allowable`); what it has never
//! had is a notion of *who* tapped approve, because there was only ever one person who
//! could. This module adds that, and sets the default where a default of this kind belongs:
//! a new member can talk and can read their own things, and can approve nothing.
//!
//! One rule earns its place here rather than in a later change about screens, because it
//! decides a question that would otherwise be answered by accident. **A device shared by
//! several people carries the lowest authority of anyone who uses it.** A phone is one
//! person's and can hold their authority; a screen on a kitchen wall is nobody's in
//! particular, and the person in front of it cannot be established by the credential the
//! browser is holding. So a shared device is marked as such when it pairs, it resolves to
//! no member at all, and anything above talking has to be approved from a device that
//! belongs to one person. The alternative -- trusting whoever last tapped a name on the
//! screen -- puts the weakest link in the house on the wall where the children can reach
//! it.
//!
//! # Where identity comes from
//!
//! From the paired device token, which `serve_auth` already issues one of per device and
//! binds to that device's certificate. A device now records which member it belongs to, so
//! "each member as an individual" is a field on a record that already exists rather than a
//! second credential to carry, and `aether1 revoke <id>` keeps meaning exactly what it
//! meant.
//!
//! The loopback path has no token and never has: the operating system refuses every
//! connection that is not from this machine, which is why `--serve` alone needs no
//! credential. A request that arrives there is someone sitting at the machine, so it
//! resolves to the owner, and a single-operator install behaves exactly as it did before
//! any of this existed. That is deliberate: this change must be invisible on his desktop.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::llm::MemoryDb;
use crate::serve_auth::{self, DeviceOwner};

/// The owner's member id. Fixed rather than generated so that a database opened by an
/// older build, a migration, and a fresh install all name the same member -- and so that
/// the one row that must exist can be found without a lookup by name, which an operator
/// can change.
pub const OWNER_ID: &str = "owner";

/// What a member is called before they are given a name. Shown in the one place a
/// single-operator install would ever see it, and renameable.
pub const OWNER_DEFAULT_NAME: &str = "Operator";

/// What a member may do beyond talking to the companion and reading their own things.
///
/// Not a permission matrix: a ladder of three rungs, and every finer distinction anyone has
/// wanted turns out to be about *tools*, which the tool contract already classifies far
/// better than a role name could.
///
/// This enum carried two values until somebody had to be able to say yes while the owner
/// was out of the house. The earlier version of this comment said a third value "would be a
/// worse version of `tools::mutating`", and for a value about *which tools* that is still
/// true. `Admin` is not that. It splits a question this type had already split: there
/// have always been **two** permission bits below -- `may_approve` and
/// `may_write_settings` -- and with two values they were forced to agree, so the only way
/// to let a second person answer a consent card was to hand them the switch that turns the
/// sandbox off. The third value is what lets the two bits differ, which is the distinction
/// the bits were written to make.
///
/// The ladder is ordered and the order is load-bearing: each rung can do everything the one
/// below it can and one thing more. `Ord` is derived so that "at least as much authority
/// as" is a comparison rather than a `match` somebody has to remember to extend; a rung
/// added in the middle has to be declared in its place in the ladder, not appended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Authority {
    /// Can talk to the companion, and read and write their own conversations and memories.
    /// Approves nothing: a proposal raised in their conversation waits for somebody who
    /// may approve. The default for a member who has just been added.
    Member,
    /// Runs the machine: answers a consent card, writes settings, sets the autonomy level,
    /// says which hosts the sandbox may reach. The second adult in the house.
    ///
    /// Trident's call, after being shown the narrower rung this started as and turning it
    /// down: *"They should be able to approve as an admin"*, then **Full admin, settings
    /// too**, with the consequence spelled out on the card as including the sandbox
    /// switch. So an admin is trusted with the machine, not merely with a card.
    ///
    /// One thing is still not theirs: **who lives here**. Adding somebody, removing
    /// somebody, making somebody else an admin, saying whose a device is and revoking a
    /// device are the owner's -- see `may_change_the_household`. That is the line between
    /// running the machine and deciding who may run it, and it is the whole remaining
    /// difference between this rung and the one above.
    Admin,
    /// Everything an admin can do, plus deciding who lives here. There is always exactly
    /// one owner, it is whoever set the machine up, and their row can be neither demoted
    /// nor removed -- so a house can never end up with nobody who can let anybody back in.
    Owner,
}

impl Authority {
    /// The bottom rung, named rather than written out at the one place that needs it.
    ///
    /// `Caller::Shared` has to resolve here however many rungs exist, and "the lowest one"
    /// is the rule -- `Authority::Member` is merely what the lowest one happens to be
    /// called today. Naming it means a rung added below `Member` is a change in one place
    /// rather than a shared screen quietly keeping the authority it used to have.
    pub const LOWEST: Authority = Authority::Member;

    /// The word written in the database and read back from it.
    pub fn key(self) -> &'static str {
        match self {
            Authority::Member => "member",
            Authority::Admin => "admin",
            Authority::Owner => "owner",
        }
    }

    /// Reads what the database holds. An unknown word -- a row written by a later build
    /// that knew a value this one does not -- is read as `Member`, which is the value that
    /// can do least. Guessing upward on an unparseable authority is how a boundary turns
    /// into a suggestion.
    pub fn from_key(key: &str) -> Authority {
        match key {
            "owner" => Authority::Owner,
            "admin" => Authority::Admin,
            _ => Authority::Member,
        }
    }

    /// Whether this authority may approve a proposal raised by the companion -- the
    /// consent card that stands between a conversation and a tool that changes something.
    ///
    /// The first bit an `Admin` has and a `Member` does not, and the reason the rung was
    /// asked for: a card raised at seven in the evening should not have to wait for one
    /// particular person to walk in.
    pub fn may_approve(self) -> bool {
        matches!(self, Authority::Owner | Authority::Admin)
    }

    /// Whether this authority may write settings.
    ///
    /// Owner only, and not because settings are precious: `/api/settings` reaches
    /// `code_run_unconfined`, so a member who can write a setting can take the sandbox away
    /// from the coding agent. The allowlist added in #304 decided *which* keys a request may
    /// write; this decides *who* may write one, and the two are different questions.
    ///
    /// An admin has this, by Trident's choice: an admin who could answer a card but not
    /// change a setting was the first shape of this rung and he turned it down. The two
    /// bits stay separate predicates because they are separate questions -- a later rung
    /// could have one and not the other, and the call sites read better for saying which
    /// one they mean -- but today the same people pass both.
    pub fn may_write_settings(self) -> bool {
        matches!(self, Authority::Owner | Authority::Admin)
    }

    /// Whether this authority may decide **who lives here**: add or remove a member, make
    /// somebody an admin, say whose a device is, revoke a device.
    ///
    /// The owner's alone, and the only thing left that an admin cannot do. The line is
    /// between *running* the machine and deciding *who may run it*. It matters in the two
    /// directions an admin could otherwise take the house away from the person whose house
    /// it is: making more admins, and `revoke` with `id: "all"`, which cuts off every
    /// paired device at once.
    ///
    /// It is not a boundary in the sandbox sense -- an admin writes settings, and that
    /// reaches a great deal. It is a statement about whose household this is.
    pub fn may_change_the_household(self) -> bool {
        matches!(self, Authority::Owner)
    }
}

/// How old somebody is, as far as the companion needs to know -- set by the owner in
/// Household, and `Adult` for everybody until they do.
///
/// Trident's design, in their words: conversations are *"Private to each with moderation for
/// child accounts and "breaches in rules" be flagged for teenager accounts"*, and checking
/// *"should always be done for child and teen accounts even if a local model needs to be
/// spun up"*. So:
///
/// - **Child.** The companion follows child-safe rules with them, every message is checked
///   against the house rules before it is answered, and the owner can read their
///   conversations and notes.
/// - **Teen.** Private, like an adult's. Every message is checked against the house rules,
///   and one that breaks a rule sends the owner a flag -- who, when, which rule and one
///   line on what happened -- and never the conversation itself.
/// - **Adult.** Private and unchecked.
///
/// Kept off `Member` on purpose: `Member` is built in many places that have no interest in
/// age, and the one place that does (`moderation`) asks the database.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgeGroup {
    #[default]
    Adult,
    Teen,
    Child,
}

impl AgeGroup {
    pub fn key(self) -> &'static str {
        match self {
            AgeGroup::Adult => "adult",
            AgeGroup::Teen => "teen",
            AgeGroup::Child => "child",
        }
    }

    /// Reads what the database holds. Unlike `Authority`, an unknown word does not fall to
    /// the value that can do least, because here the safe direction is the other way: a
    /// word a later build wrote that this one does not know is read as `Child`, the group
    /// that is checked most. Reading it as an adult would switch checking off for somebody
    /// the owner asked to have checked.
    pub fn from_key(key: &str) -> AgeGroup {
        match key {
            "adult" => AgeGroup::Adult,
            "teen" => AgeGroup::Teen,
            _ => AgeGroup::Child,
        }
    }

    /// Whether this person's messages are checked against the house rules.
    pub fn is_checked(self) -> bool {
        !matches!(self, AgeGroup::Adult)
    }
}

/// One member of the household.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub authority: Authority,
}

impl Member {
    /// The member every existing install already has, and the one that owns everything
    /// written before members existed.
    pub fn owner(name: impl Into<String>) -> Member {
        Member {
            id: OWNER_ID.to_string(),
            name: name.into(),
            authority: Authority::Owner,
        }
    }
}

/// Who a request came from.
///
/// Three cases rather than two, because "nobody in particular" is a real answer and
/// collapsing it into either of the others gets something wrong. Treating a shared screen
/// as the owner hands the house to whoever walks past it; refusing it outright means the
/// screen cannot be used to ask the time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caller {
    /// Someone at the machine itself, or a device that belongs to a known member.
    Member(Member),
    /// A device nobody owns -- a screen on a wall, a tablet in the kitchen. It can talk and
    /// it can read what is shared, and it approves nothing, whoever is standing in front of
    /// it. See the module docs for why this is not "whoever tapped their name".
    Shared { device: String },
}

impl Caller {
    /// What this caller may do beyond talking. A shared device gets the lowest answer
    /// available, which is the whole rule in one line.
    ///
    /// `Authority::Member` is the bottom rung and must stay the answer here however many
    /// rungs there are: a screen on a wall does not become an admin because the house
    /// now has admins in it. A test pins that, because this is one `match` arm away
    /// from being the hole the whole shared-device rule was written to close.
    pub fn authority(&self) -> Authority {
        match self {
            Caller::Member(member) => member.authority,
            Caller::Shared { .. } => Authority::LOWEST,
        }
    }

    pub fn may_approve(&self) -> bool {
        self.authority().may_approve()
    }

    pub fn may_write_settings(&self) -> bool {
        self.authority().may_write_settings()
    }

    pub fn may_change_the_household(&self) -> bool {
        self.authority().may_change_the_household()
    }

    /// How to name this caller in a refusal, a log line, or an action record. Never an id:
    /// an operator reading `action_log` wants to know who approved something, and `owner`
    /// is not an answer to that.
    pub fn describe(&self) -> String {
        match self {
            Caller::Member(member) => member.name.clone(),
            Caller::Shared { device } => format!("{device} (shared device)"),
        }
    }
}

/// Why a request was refused, in words for the person who made it rather than a status code.
///
/// Said as *who* may do it rather than *you may not*, because the person reading it is at a
/// kitchen screen or on a phone and the useful half of the sentence is what to do next.
pub fn refusal(caller: &Caller, what: &str) -> String {
    match caller {
        // Names the device rather than calling it a shared screen. Found by driving it: a
        // device whose member has been *removed* resolves here too, and telling somebody
        // their tablet is a shared screen sends them looking for a setting to change when
        // what they need is to be put back in the household. This wording is true of both,
        // and the device list is where the difference is spelled out.
        Caller::Shared { device } => format!(
            "{what} has to be done from a device that belongs to one person, and {device} is \
             not one"
        ),
        Caller::Member(member) => format!(
            "{what} is the owner's to do; {} can ask, and the owner approves it",
            member.name
        ),
    }
}

/// Why approving was refused.
///
/// A separate sentence from `refusal` because the two gates stopped having the same answer
/// the moment `Authority::Admin` existed. `refusal` says "the owner's to do", which is
/// still exactly true of a settings write and is no longer true of a consent card: the
/// owner may have let somebody else answer those, and telling a member to wait for one
/// particular person sends them to the wrong room.
///
/// The shared-device arm is word for word the same, and should stay that way: what a
/// kitchen screen needs to be told does not depend on which gate turned it down.
pub fn refusal_to_approve(caller: &Caller, what: &str) -> String {
    match caller {
        Caller::Shared { device } => format!(
            "{what} has to be done from a device that belongs to one person, and {device} is \
             not one"
        ),
        Caller::Member(member) => format!(
            "{what} is an admin's to do; {} can ask, and it waits for one of them",
            member.name
        ),
    }
}

/// Who a paired device's request is from.
///
/// The one place the device list and the member list meet. Four outcomes, and the two that
/// are easy to get wrong are the ones where a record points at nothing:
///
/// - the owner's device resolves to the owner;
/// - a member's device resolves to that member;
/// - a member's device whose member has been **removed** resolves to a shared device, so
///   removing somebody takes their devices' authority with them without the owner having to
///   find and revoke each one -- and without deleting what they wrote, which
///   `MemoryDb::remove_member` deliberately leaves alone;
/// - a device marked shared resolves to a shared device, which is the whole point of the
///   mark.
pub fn resolve(owner: &DeviceOwner, device_label: &str, db: &MemoryDb) -> Caller {
    let shared = || Caller::Shared {
        device: device_label.to_string(),
    };
    match owner {
        DeviceOwner::Owner => Caller::Member(db.owner()),
        DeviceOwner::Shared => shared(),
        DeviceOwner::Member(id) => match db.member(id) {
            Ok(Some(member)) => Caller::Member(member),
            // Removed, or a database that cannot be read at this instant. Either way the
            // answer that can do least is the right one: a lookup that failed is not
            // evidence of authority.
            _ => shared(),
        },
    }
}

/// Whose a device is, in words, for a list an operator reads.
///
/// Says "shared" and "nobody" differently on purpose. A screen marked shared is working as
/// intended; a device whose member has been removed is a loose end, and an operator looking
/// at `aether1 devices` after taking somebody out of the household wants to see which
/// machines that left behind so they can revoke them or hand them to somebody else.
pub fn describe_device_owner(owner: &DeviceOwner, db: &MemoryDb) -> String {
    match owner {
        DeviceOwner::Owner => db.owner().name,
        DeviceOwner::Shared => "shared".to_string(),
        DeviceOwner::Member(id) => match db.member(id) {
            Ok(Some(member)) => member.name,
            _ => "nobody (that member was removed)".to_string(),
        },
    }
}

/// Which of the four answers `describe_device_owner` is giving, as a word a pane can branch
/// on.
///
/// The prose is for a person to read and must stay prose -- "nobody (that member was
/// removed)" is the right sentence and the wrong thing to compare a string against. A pane
/// that wants to draw a loose end differently from a kitchen screen needs the kind, and a
/// pane that wants to preselect a member in a menu needs the id. Both are added beside the
/// sentence rather than in place of it, because the sentence is what `aether1 devices`
/// prints.
pub fn device_owner_kind(owner: &DeviceOwner, db: &MemoryDb) -> &'static str {
    match owner {
        DeviceOwner::Owner => "owner",
        DeviceOwner::Shared => "shared",
        DeviceOwner::Member(id) => match db.member(id) {
            Ok(Some(_)) => "member",
            // Not "shared", even though `resolve` treats it as one. The two questions are
            // different: what this device *may do* is shared, and what the owner needs to
            // *see* is that somebody left a machine behind.
            _ => "gone",
        },
    }
}

/// The paired-device list in the one shape every pane draws it in.
///
/// There were two of these: `lan.rs` built one with `whose` on it and said in its own doc
/// comment that it was "shared with profile.rs's half of the same list so the two panes can
/// never disagree about who is paired" -- while `profile.rs::devices` built its own without
/// `whose` at all. The comment described an intention rather than the code. So the builder
/// lives here, next to the member rules it has to read, and both panes call it.
pub fn devices_payload(db: &MemoryDb) -> Value {
    let devices: Vec<Value> = serve_auth::paired_devices()
        .into_iter()
        .map(|device| {
            json!({
                "id": device.id,
                "label": device.label,
                "paired_at": device.paired_at,
                "whose": describe_device_owner(&device.owner, db),
                "whose_kind": device_owner_kind(&device.owner, db),
                // The member id only when it is still a member's. A `gone` device's stored
                // id points at nobody, and handing it to a pane invites the pane to
                // preselect a name that is not in its menu.
                "whose_id": match &device.owner {
                    DeviceOwner::Member(id) if db.member(id).ok().flatten().is_some() => {
                        Value::String(id.clone())
                    }
                    _ => Value::Null,
                },
            })
        })
        .collect();
    json!({
        "pairing_set_up": serve_auth::pairing_is_set_up(),
        "devices": devices,
    })
}

/// Who the screen in front of you thinks you are, and what that lets you do.
///
/// The app has never had to ask this, because the answer was always "the operator". Now a
/// page can be loaded on a phone that belongs to one member, or on a screen that belongs to
/// nobody, and three things in the interface change with the answer: whether a refusal is
/// worth explaining before it happens, whether to offer the household list as a way of
/// saying which of you is here, and whose name the companion greets.
///
/// `may_approve` and `may_write_settings` are sent rather than derived from `kind` in the
/// page, so the interface cannot drift from the gate: both are read from `Authority`, which
/// is the thing `owner_only` consults.
pub fn whoami(caller: &Caller) -> Value {
    let (kind, id, name) = match caller {
        Caller::Member(member) if member.id == OWNER_ID => {
            ("owner", Some(member.id.clone()), member.name.clone())
        }
        Caller::Member(member) => ("member", Some(member.id.clone()), member.name.clone()),
        Caller::Shared { device } => ("shared", None, device.clone()),
    };
    json!({
        "kind": kind,
        "id": id,
        // The member's name, or the device's label when nobody in particular is asking.
        // Never an id: see `Caller::describe`.
        "name": name,
        "may_approve": caller.may_approve(),
        "may_write_settings": caller.may_write_settings(),
        // The Household pane's own bit. An admin writes settings and still cannot add or
        // remove anybody, so a pane that drew its buttons from `may_write_settings` -- as
        // it did while the owner was the only person who had that bit -- would offer an
        // admin four controls that answer 403.
        "may_change_household": caller.may_change_the_household(),
        // What a refusal *would* say, built by the one function that words refusals, so
        // the notice a shared screen shows before trying something and the 403 it gets if
        // it tries anyway are the same sentence.
        //
        // Null for a caller who would not be refused. `refusal` is written for the person
        // being turned down and reads as nonsense about anybody else -- the owner's own
        // came out as "is the owner's to do; Operator can ask, and the owner approves it",
        // which is the owner being told to ask themselves. Driven, not reasoned about.
        "refusal": if caller.may_write_settings() {
            Value::Null
        } else {
            Value::String(refusal(caller, "Changing what this machine will do"))
        },
        // The approve gate's own sentence, null for whoever would not be refused by it.
        // Two refusals rather than one because an admin is refused by one gate and not
        // the other, so a single field would have to be either wrong on one of them or
        // vague about both.
        "approval_refusal": if caller.may_approve() {
            Value::Null
        } else {
            Value::String(refusal_to_approve(caller, "Approving what the companion asks"))
        },
    })
}

/// A fresh member id.
///
/// Random, but note what it is *not* protecting: a member id is not a credential, and
/// knowing one buys nothing -- the credential is the device token, which `serve_auth` mints
/// and which this is never derived from. Randomness is here so that two members added on
/// two machines never collide and so that an id says nothing about how many people live
/// here, not because it has to be unguessable.
///
/// Which is why a failure to read randomness falls back to the clock rather than giving up:
/// a household that cannot add a member because `getrandom` was unavailable for a moment is
/// a worse outcome than an id that a determined reader could have guessed the minute of.
pub fn new_id() -> String {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_ok() {
        return format!("m{}", to_hex(&bytes));
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    format!("m{nanos:032x}")
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Tidies a member's name on the way in. Mirrors what `serve_auth::tidy_label` does for a
/// device: a name is shown in a list and said out loud by the companion, so it is one line
/// with no control characters and a length a screen can hold.
pub fn tidy_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return OWNER_DEFAULT_NAME.to_string();
    }
    cleaned.chars().take(40).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_member_approves_nothing() {
        // The default has to be the value that can do least, or adding a member to the
        // house is a way of handing out the machine.
        let member = Member {
            id: "m1".to_string(),
            name: "Millie".to_string(),
            authority: Authority::Member,
        };
        let caller = Caller::Member(member);
        assert!(!caller.may_approve());
        assert!(!caller.may_write_settings());
    }

    #[test]
    fn an_admin_runs_the_machine_and_does_not_decide_who_lives_here() {
        // The whole rung in one test, and the one line left between it and the owner.
        let caller = Caller::Member(Member {
            id: "m1".to_string(),
            name: "Steph".to_string(),
            authority: Authority::Admin,
        });
        assert!(caller.may_approve());
        assert!(caller.may_write_settings());
        // Adding somebody, making another admin, revoking a device: the owner's.
        assert!(!caller.may_change_the_household());
    }

    #[test]
    fn the_rungs_are_a_ladder_and_each_one_can_do_more() {
        // Ordered, and the order is what "at least as much authority as" is compared
        // against. If a rung is ever added in the middle, this is what notices that its
        // place in the ladder and its powers disagree.
        assert!(Authority::Member < Authority::Admin);
        assert!(Authority::Admin < Authority::Owner);
        assert_eq!(Authority::LOWEST, Authority::Member);

        let ladder = [Authority::Member, Authority::Admin, Authority::Owner];
        for pair in ladder.windows(2) {
            let (lower, higher) = (pair[0], pair[1]);
            assert!(higher > lower);
            // Each bit, once true, stays true all the way up. A rung that can do less than
            // the one below it is not a rung.
            assert!(!lower.may_approve() || higher.may_approve());
            assert!(!lower.may_write_settings() || higher.may_write_settings());
            assert!(!lower.may_change_the_household() || higher.may_change_the_household());
        }
    }

    #[test]
    fn a_shared_screen_is_the_bottom_rung_even_in_a_house_with_admins() {
        // One `match` arm away from being the hole the shared-device rule exists to close:
        // a wall screen must not inherit the new middle rung from anywhere.
        let caller = Caller::Shared {
            device: "Kitchen screen".to_string(),
        };
        assert_eq!(caller.authority(), Authority::LOWEST);
        // Not merely equal to the bottom rung: lower than every other one there is.
        for higher in [Authority::Admin, Authority::Owner] {
            assert!(caller.authority() < higher);
        }
        assert!(!caller.may_approve());
    }

    #[test]
    fn being_turned_down_for_approving_does_not_point_at_the_owner_alone() {
        // `refusal` says "the owner's to do", which is true of settings and stopped being
        // true of a consent card the moment an admin could answer one. A member told to
        // wait for the owner when somebody else in the house can say yes is being sent to
        // the wrong room.
        let member = Caller::Member(Member {
            id: "m1".to_string(),
            name: "Millie".to_string(),
            authority: Authority::Member,
        });
        let said = refusal_to_approve(&member, "Approving this");
        assert!(said.contains("Millie"), "{said}");
        assert!(said.contains("an admin's to do"), "{said}");
        assert!(!said.contains("the owner approves it"), "{said}");

        // The shared-device arm is the same sentence whichever gate refused: what a kitchen
        // screen needs to be told does not depend on that.
        let shared = Caller::Shared {
            device: "Kitchen screen".to_string(),
        };
        assert_eq!(
            refusal_to_approve(&shared, "Approving this"),
            refusal(&shared, "Approving this")
        );
    }

    #[test]
    fn whoami_tells_an_admin_what_each_gate_will_say() {
        // Two refusals, because an admin is refused by one gate and not the other. One
        // field would have to be wrong about one of them.
        let approver = whoami(&Caller::Member(Member {
            id: "m1".to_string(),
            name: "Steph".to_string(),
            authority: Authority::Admin,
        }));
        assert_eq!(approver["kind"], "member");
        assert_eq!(approver["may_approve"], true);
        assert_eq!(approver["may_write_settings"], true);
        // The one thing an admin is still refused, and the pane reads this bit for it.
        assert_eq!(approver["may_change_household"], false);
        // Refused by neither gate that words a refusal, so there is no sentence for either.
        assert_eq!(approver["approval_refusal"], serde_json::Value::Null);
        assert_eq!(approver["refusal"], serde_json::Value::Null);

        // And a plain member gets both.
        let member = whoami(&Caller::Member(Member {
            id: "m2".to_string(),
            name: "Millie".to_string(),
            authority: Authority::Member,
        }));
        assert!(member["approval_refusal"]
            .as_str()
            .unwrap()
            .contains("Millie"));

        // The owner is refused by neither, so there is no sentence for either.
        let owner = whoami(&Caller::Member(Member::owner("Trident")));
        assert_eq!(owner["approval_refusal"], serde_json::Value::Null);
        assert_eq!(owner["may_change_household"], true);
    }

    #[test]
    fn the_owner_approves_and_writes_settings() {
        let caller = Caller::Member(Member::owner("Trident"));
        assert!(caller.may_approve());
        assert!(caller.may_write_settings());
    }

    #[test]
    fn a_shared_device_carries_the_lowest_authority() {
        // The rule that keeps the screen on the kitchen wall from being the weak point:
        // whoever is in front of it, it approves nothing and writes no settings.
        let caller = Caller::Shared {
            device: "Kitchen screen".to_string(),
        };
        assert!(!caller.may_approve());
        assert!(!caller.may_write_settings());
        assert_eq!(caller.authority(), Authority::Member);
    }

    #[test]
    fn an_authority_this_build_does_not_know_reads_as_the_weakest_one() {
        // A row written by a later build must not read as more authority than this build
        // can reason about.
        assert_eq!(Authority::from_key("archmage"), Authority::Member);
        assert_eq!(Authority::from_key("admin"), Authority::Admin);
        // Near misses read as the weakest, not as the thing they nearly spell.
        assert_eq!(Authority::from_key("Admin"), Authority::Member);
        assert_eq!(Authority::from_key("admin "), Authority::Member);
        assert_eq!(Authority::from_key(""), Authority::Member);
        assert_eq!(Authority::from_key("owner"), Authority::Owner);
        assert_eq!(Authority::from_key("member"), Authority::Member);
    }

    #[test]
    fn every_authority_round_trips_through_its_key() {
        for authority in [Authority::Member, Authority::Admin, Authority::Owner] {
            assert_eq!(Authority::from_key(authority.key()), authority);
        }
    }

    #[test]
    fn a_refusal_says_who_can_do_it_instead() {
        let shared = Caller::Shared {
            device: "Kitchen screen".to_string(),
        };
        let said = refusal(&shared, "Turning the sandbox off");
        // Names the device, and does not claim to know why it is nobody's -- an orphaned
        // device reaches this arm too. See the comment in `refusal`.
        assert!(said.contains("Kitchen screen"), "{said}");
        assert!(!said.contains("shared screen"), "{said}");

        let member = Caller::Member(Member {
            id: "m1".to_string(),
            name: "Millie".to_string(),
            authority: Authority::Member,
        });
        let said = refusal(&member, "Turning the sandbox off");
        assert!(said.contains("Millie"), "{said}");
        assert!(said.contains("owner"), "{said}");
    }

    // A real temp file per test, not ":memory:" -- see the warning on MemoryDb::open.
    fn temp_db(name: &str) -> MemoryDb {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "aether1_members_{name}_{}_{n}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(path).expect("temp db should open")
    }

    #[test]
    fn the_owners_device_resolves_to_the_owner() {
        let db = temp_db("resolve_owner");
        db.rename_member(OWNER_ID, "Trident").unwrap();
        let caller = resolve(&DeviceOwner::Owner, "my phone", &db);
        assert_eq!(caller.describe(), "Trident");
        assert!(caller.may_approve());
    }

    #[test]
    fn a_members_device_resolves_to_that_member() {
        let db = temp_db("resolve_member");
        let millie = db.add_member("Millie").unwrap();
        let caller = resolve(&DeviceOwner::Member(millie.id), "Millie's tablet", &db);
        assert_eq!(caller.describe(), "Millie");
        // She can talk, and she approves nothing until the owner says otherwise.
        assert!(!caller.may_approve());
        assert!(!caller.may_write_settings());
    }

    #[test]
    fn removing_a_member_takes_their_devices_authority_with_it() {
        // The reason this is worth a test of its own: it means an owner removing somebody
        // does not also have to find and revoke every machine that was theirs. The device
        // stays paired and can still talk; what it loses is being anybody.
        let db = temp_db("resolve_removed_member");
        let millie = db.add_member("Millie").unwrap();
        let device = DeviceOwner::Member(millie.id.clone());
        assert!(resolve(&device, "Millie's tablet", &db).describe() == "Millie");

        assert!(db.remove_member(&millie.id).unwrap());
        let after = resolve(&device, "Millie's tablet", &db);
        assert_eq!(
            after,
            Caller::Shared {
                device: "Millie's tablet".to_string()
            }
        );
        assert!(!after.may_approve());
    }

    #[test]
    fn a_device_pointed_at_a_member_who_never_existed_resolves_to_nobody() {
        // Not an error and not the owner: a lookup that found nothing is not evidence of
        // authority, so the answer is the one that can do least.
        let db = temp_db("resolve_unknown_member");
        let caller = resolve(
            &DeviceOwner::Member("m-never-existed".to_string()),
            "a tablet",
            &db,
        );
        assert!(matches!(caller, Caller::Shared { .. }));
        assert!(!caller.may_approve());
    }

    #[test]
    fn a_shared_screen_resolves_to_nobody_and_is_named_by_the_device() {
        let db = temp_db("resolve_shared");
        let caller = resolve(&DeviceOwner::Shared, "Kitchen screen", &db);
        assert!(!caller.may_approve());
        assert!(caller.describe().contains("Kitchen screen"));
    }

    #[test]
    fn whose_a_device_is_reads_differently_for_shared_and_for_nobody() {
        // An operator who has just removed somebody wants to see which machines that left
        // behind, so a loose end must not look like a screen working as intended.
        let db = temp_db("describe_device_owner");
        db.rename_member(OWNER_ID, "Trident").unwrap();
        let millie = db.add_member("Millie").unwrap();

        assert_eq!(describe_device_owner(&DeviceOwner::Owner, &db), "Trident");
        assert_eq!(describe_device_owner(&DeviceOwner::Shared, &db), "shared");
        assert_eq!(
            describe_device_owner(&DeviceOwner::Member(millie.id.clone()), &db),
            "Millie"
        );

        db.remove_member(&millie.id).unwrap();
        let orphaned = describe_device_owner(&DeviceOwner::Member(millie.id), &db);
        assert!(orphaned.contains("removed"), "{orphaned}");
        assert_ne!(orphaned, "shared");
    }

    #[test]
    fn two_members_added_in_a_row_do_not_collide() {
        let db = temp_db("member_ids_differ");
        let one = db.add_member("Millie").unwrap();
        let two = db.add_member("Millie").unwrap();
        assert_ne!(one.id, two.id);
        assert!(one.id.starts_with('m'));
    }

    #[test]
    fn a_name_is_one_tidy_line() {
        assert_eq!(tidy_name("  Millie \n Jones "), "Millie Jones");
        assert_eq!(tidy_name("Chloe\u{0007}"), "Chloe");
        assert_eq!(tidy_name("   "), OWNER_DEFAULT_NAME);
        assert_eq!(tidy_name(&"m".repeat(100)).chars().count(), 40);
    }

    #[test]
    fn the_kind_of_owner_a_device_has_is_a_word_a_pane_can_branch_on() {
        let db = temp_db("device_owner_kind");
        let millie = db.add_member("Millie").unwrap();
        assert_eq!(device_owner_kind(&DeviceOwner::Owner, &db), "owner");
        assert_eq!(device_owner_kind(&DeviceOwner::Shared, &db), "shared");
        assert_eq!(
            device_owner_kind(&DeviceOwner::Member(millie.id.clone()), &db),
            "member"
        );

        // The one that matters: a device left behind by a removed member *resolves* to a
        // shared device, because that is the authority it should have -- but it must not
        // be *reported* as one, or the pane draws a loose end as a kitchen screen working
        // as intended.
        db.remove_member(&millie.id).unwrap();
        assert_eq!(
            device_owner_kind(&DeviceOwner::Member(millie.id.clone()), &db),
            "gone"
        );
        assert_eq!(
            resolve(&DeviceOwner::Member(millie.id), "Her tablet", &db).authority(),
            Authority::Member
        );
    }

    #[test]
    fn whoami_says_what_the_gate_says() {
        // The page is told `may_approve` rather than working it out from `kind`, so these
        // two have to be the same answer or the interface offers what the gate refuses.
        let owner = whoami(&Caller::Member(Member::owner("Trident")));
        assert_eq!(owner["kind"], "owner");
        assert_eq!(owner["name"], "Trident");
        assert_eq!(owner["may_approve"], true);
        assert_eq!(owner["may_write_settings"], true);
        // Nothing would refuse the owner, so there is no refusal to word.
        assert_eq!(owner["refusal"], serde_json::Value::Null);

        let member = whoami(&Caller::Member(Member {
            id: "m1".to_string(),
            name: "Millie".to_string(),
            authority: Authority::Member,
        }));
        assert_eq!(member["kind"], "member");
        assert_eq!(member["may_approve"], false);
        // The refusal is the one `refusal()` words, so the notice a page shows before
        // trying and the 403 it gets if it tries anyway are the same sentence.
        assert!(
            member["refusal"].as_str().unwrap().contains("Millie"),
            "{member}"
        );

        let shared = whoami(&Caller::Shared {
            device: "Kitchen screen".to_string(),
        });
        assert_eq!(shared["kind"], "shared");
        assert_eq!(shared["id"], serde_json::Value::Null);
        assert_eq!(shared["name"], "Kitchen screen");
        assert_eq!(shared["may_approve"], false);
        assert!(
            shared["refusal"]
                .as_str()
                .unwrap()
                .contains("Kitchen screen"),
            "{shared}"
        );
    }

    #[test]
    fn a_member_raised_to_owner_can_approve_and_write_settings() {
        // Written down because `server.rs` once claimed the opposite. `set_member_authority`
        // refuses the owner's *own row* and nothing else, so this call succeeds and grants
        // the machine. Nothing in the interface offers it; if that ever changes, it is a
        // decision somebody made rather than one this test let slide.
        let db = temp_db("raise_to_owner");
        let millie = db.add_member("Millie").unwrap();
        assert_eq!(millie.authority, Authority::Member);
        assert!(db
            .set_member_authority(&millie.id, Authority::Owner)
            .unwrap());
        let raised = db.member(&millie.id).unwrap().unwrap();
        assert!(raised.authority.may_approve());
        assert!(raised.authority.may_write_settings());

        // And the owner's own row still cannot be demoted, so the house always has
        // somebody who can approve things.
        assert!(!db
            .set_member_authority(OWNER_ID, Authority::Member)
            .unwrap());
        assert!(db.owner().authority.may_approve());
    }

    #[test]
    fn a_caller_is_described_by_name_and_never_by_id() {
        let caller = Caller::Member(Member::owner("Trident"));
        assert_eq!(caller.describe(), "Trident");
        assert!(!caller.describe().contains(OWNER_ID));

        let shared = Caller::Shared {
            device: "Kitchen screen".to_string(),
        };
        assert!(shared.describe().contains("Kitchen screen"));
    }
}

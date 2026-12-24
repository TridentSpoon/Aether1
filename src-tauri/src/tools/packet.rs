//! Every registered tool, classified, with a written reason for each classification.
//!
//! # Why this exists
//!
//! The same fault has shipped six times: a read-only tool is added, its registry entry says
//! `always_allowable`, and it is in none of `persona.rs`'s three field constants -- so the
//! first time a model calls it the operator gets an approval card for reading their own
//! notes, and a model told it can look something up, then told "proposed, waiting", invents
//! the answer instead. `search_memory`, `related_notes`, `find_memory`, `find_skill` and
//! `review_memory` each shipped that way, and `scripts/check_memory_reads_in_field.sh`
//! exists because of it.
//!
//! That guard names its tools one by one, and **its own comment records the fault recurring
//! after it was written, because nobody added the fifth name.** An allowlist cannot catch a
//! tool nobody thought about; only an inventory can. So this table must name *every*
//! registered tool, and `every_registered_tool_is_classified` fails on a tool that is
//! missing from it. A new tool stops being a thing someone forgot and becomes a build
//! failure that names itself.
//!
//! The shape is taken from `pascalorg/editor`, which classifies all 107 of its MCP tools in
//! a data file with a written justification for each of its three hints, and runs a live
//! regression comparing that file against what the server actually registers. The useful
//! part was never the hints: it was requiring the inventory to be complete and the reason to
//! be prose. A classification nobody had to explain is one nobody checked.
//!
//! # What is checked, and what is deliberately not here
//!
//! Every field below is compared against what the program actually does -- `Tool::mutating`,
//! `Tool::always_allowable` and `Domain::allows_tool` over all of `Persona::all()` -- so
//! none of it can drift from the code without a test failing. There is no hand-written fact
//! here that the program does not already know, and that is on purpose: an "it reaches the
//! network" hint would have to be typed in, because nothing on the `Tool` trait says so, and
//! a hand-maintained hint nothing can verify is the thing this table is meant to replace.
//! When the trait grows one, it belongs here.
//!
//! This is a test rather than a `scripts/check_*.sh` guard for one reason: a shell script
//! can grep the persona constants, which is what the existing guard does and why it can only
//! check the tools it names. Reach is not a list in a file -- it is whatever
//! `Domain::allows_tool` returns -- and only code that calls it can compare the two.

/// How far a tool reaches before anyone is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// In every persona's field. Nothing here can change the machine, and most of it is the
    /// operator's own notes or the program's account of itself.
    EveryPersona,
    /// Only the personas whose work is reading what is on disk.
    ReadsFiles,
    /// Only the personas whose speciality is the machine itself.
    InspectsTheMachine,
    /// In no field: the call is proposed and the operator decides. Every mutating tool is
    /// here, because `prompt_catalog_for` labels a mutating tool "(needs approval)" whatever
    /// the field says -- so a mutating tool inside a field would be a privilege the field
    /// quietly grants and nothing displays.
    Proposed,
}

/// Whether a tool can run without a card even though it changes something, and on whose
/// say-so. Separate from `pre_approvable`, which is only the operator's right to say "don't
/// ask again": this is the tool's own `pre_approved`, and the two are not the same answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// No standing yes. The card is raised every time until the operator grants one.
    Never,
    /// The tool grants itself one, for every call, with no target to scope it to.
    Unconditional,
    /// A standing yes exists but is scoped to what the call names -- this site, this
    /// connector's tool -- so it is granted target by target and never as a whole.
    PerTarget,
}

/// One tool's entry. `in_field_of` is the number of the sixteen personas that reach it
/// without asking, and it is asserted rather than described: adding a tool to a field moves
/// a number somebody has to change here and say why.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Classified {
    pub tool: &'static str,
    pub reach: Reach,
    pub in_field_of: usize,
    pub mutating: bool,
    /// Whether the operator can say "don't ask again". The tools that refuse it are the ones
    /// whose blast radius is not bounded by their arguments.
    pub pre_approvable: bool,
    /// Whether it runs without a card anyway, and on whose say-so.
    pub standing: Standing,
    /// Why this classification and not another. Prose, and required to be non-empty: the
    /// six faults above were never a wrong classification, they were a tool nobody
    /// classified, and a field that wants a sentence cannot be filled in by reflex.
    pub why: &'static str,
}

const fn row(
    tool: &'static str,
    reach: Reach,
    in_field_of: usize,
    mutating: bool,
    pre_approvable: bool,
    why: &'static str,
) -> Classified {
    standing_row(
        tool,
        reach,
        in_field_of,
        mutating,
        pre_approvable,
        Standing::Never,
        why,
    )
}

/// The same, for the three tools that carry a standing yes of their own.
#[allow(clippy::too_many_arguments)]
const fn standing_row(
    tool: &'static str,
    reach: Reach,
    in_field_of: usize,
    mutating: bool,
    pre_approvable: bool,
    standing: Standing,
    why: &'static str,
) -> Classified {
    Classified {
        tool,
        reach,
        in_field_of,
        mutating,
        pre_approvable,
        standing,
        why,
    }
}

use Reach::{EveryPersona, InspectsTheMachine, Proposed, ReadsFiles};

/// The packet. Every registered tool, or the test fails.
pub const PACKET: &[Classified] = &[
    // -- Read-only, in every field --------------------------------------------------
    row(
        "telemetry_detail",
        EveryPersona,
        16,
        false,
        true,
        "Reads the readings the HUD is already displaying, so a persona that cannot reach it \
         is one that must raise a card to repeat what is on screen.",
    ),
    row(
        "search_memory",
        EveryPersona,
        16,
        false,
        true,
        "The operator's own notes. The least dangerous read there is, and the first tool this \
         fault hit: outside the machine-facing fields it made \"have I told you this before?\" \
         an approval card.",
    ),
    row(
        "find_memory",
        EveryPersona,
        16,
        false,
        true,
        "Walks the memory class notation and returns note names to read. Found gated by \
         driving on the day it was built.",
    ),
    row(
        "related_notes",
        EveryPersona,
        16,
        false,
        true,
        "Follows the links between notes and returns their names. Shipped in #316 in no field \
         at all and nobody noticed.",
    ),
    row(
        "project_notes",
        EveryPersona,
        16,
        false,
        true,
        "The coding project's own notes and the record of what was said while it was worked \
         on, which until 2026-12-24 only the coding model could read -- including a \
         conversation the companion was half of. In every field for the reason the four \
         above are, and the one whose *other* gate is `Root::ProjectVault`: a field that \
         allows the tool and roots that refuse its paths is the half-gated state #353 found \
         after the first half was fixed.",
    ),
    row(
        "review_memory",
        EveryPersona,
        16,
        false,
        true,
        "Reports what is wrong with those notes rather than what they say. Was a proposal from \
         the day the curator shipped, so the one tool that answers \"is my memory in good \
         order\" could not answer it.",
    ),
    row(
        "find_skill",
        EveryPersona,
        16,
        false,
        true,
        "The only way to learn that a skill is installed -- nothing about skills is in the \
         prompt by design -- so a field without it hides every installed skill. Was in no \
         field from #290 until it was driven.",
    ),
    row(
        "find_connector",
        EveryPersona,
        16,
        false,
        true,
        "Reads the operator's own list of what they connected. The grant that matters is \
         `use_connector`, which is proposed every time and can never be pre-approved.",
    ),
    row(
        "search_web",
        EveryPersona,
        16,
        false,
        true,
        "Here on the operator's instruction (2026-10-25: \"this is a free tool to use\"). What \
         holds the line is `net::require_online`, not the field: with local-only mode on the \
         request cannot be built at all.",
    ),
    row(
        "fetch_url",
        EveryPersona,
        16,
        false,
        true,
        "The other half of the search. A result list it cannot open is what made \"I searched \
         and found\" a sentence with nothing behind it, and the network grant is the same one \
         the search already needed.",
    ),
    row(
        "self_check",
        EveryPersona,
        16,
        false,
        true,
        "A program explaining its own failure is not a privilege, and a persona that must \
         raise a card before reading its own self-check cannot answer the question the \
         operator most often opens with.",
    ),
    row(
        "recent_crashes",
        EveryPersona,
        16,
        false,
        true,
        "The same, for the crash record: a program that cannot read its own crashes has to \
         guess at what went wrong, out loud, to the person it happened to.",
    ),
    row(
        "update_status",
        EveryPersona,
        16,
        false,
        true,
        "Which build is running and whether it is current. A program that cannot answer \"are \
         you up to date?\" answers it out of its training instead, which a desktop log of \
         2026-11-03 shows it doing three times running.",
    ),
    // -- Read-only, narrower ----------------------------------------------------------
    row(
        "read_file",
        ReadsFiles,
        11,
        false,
        true,
        "Reading what is on disk is the file-handling personas' work and not the creative or \
         accounting ones'. Narrowing is safe here in a way it is not for the notes: the \
         filesystem is not the only way to answer a question about it, and `fs_guard`'s deny \
         list is checked first whatever the field says.",
    ),
    row(
        "list_dir",
        ReadsFiles,
        11,
        false,
        true,
        "The other half of reading a tree, and the same eleven fields for the same reason.",
    ),
    row(
        "list_processes",
        InspectsTheMachine,
        4,
        false,
        true,
        "What is running is the machine-facing specialities' subject. A persona asked about \
         it outside those four raises one card, which is honest rather than silent, because \
         the question itself names the speciality.",
    ),
    row(
        "read_event_log",
        InspectsTheMachine,
        4,
        false,
        true,
        "The *Windows* event log, not Aurora1's own record -- \"check the event viewer\". It \
         is machine inspection, so it sits with `list_processes` and not with `self_check`, \
         whose subject is the program itself.",
    ),
    // -- Mutating: proposed every time -------------------------------------------------
    row(
        "write_file",
        Proposed,
        0,
        true,
        true,
        "Writes to the operator's disk. Pre-approvable because the path is in the arguments, \
         so what the operator approves is what happens.",
    ),
    row(
        "append_note",
        Proposed,
        0,
        true,
        true,
        "Adds to a vault note. Bounded by its arguments the same way.",
    ),
    row(
        "write_note",
        Proposed,
        0,
        true,
        true,
        "Writes a vault note. Bounded by its arguments.",
    ),
    row(
        "archive_note",
        Proposed,
        0,
        true,
        true,
        "Moves a note out of the vault, and the move is undoable, so it is bounded too.",
    ),
    standing_row(
        "remember_about_self",
        Proposed,
        0,
        true,
        true,
        Standing::Unconditional,
        "Writes one line about herself into `self.md` and touches nothing else, and it \
         carries its own standing yes, so it is the one mutating tool that never raises a \
         card. Reach is still Proposed because no persona field holds it -- the yes comes \
         from the tool, not from the field, which is the distinction this column exists to \
         keep.",
    ),
    row(
        "compose_song",
        Proposed,
        0,
        true,
        true,
        "Writes a piece of music into the operator's own folder, so it is a write like any \
         other and bounded by its arguments. Worth noting how this row got here: it is the \
         first tool added after this packet, and the inventory check found it on the merge \
         rather than anybody remembering to.",
    ),
    row(
        "export_song",
        Proposed,
        0,
        true,
        true,
        "Writes a song that is already on disk out as an audio file beside it. Bounded by \
         its arguments in the strictest sense in this table: the only thing it can name is a \
         song this machine already has, and the only thing it can produce is that song. It \
         starts `ffmpeg` when the machine has one, which is a program this does not confine \
         any less than the renderer. The one tool seeded onto the operator's always-allow \
         list on a fresh install -- their list, and theirs to clear.",
    ),
    row(
        "set_aether_setting",
        Proposed,
        0,
        true,
        true,
        "Changes a setting of the program itself. The settings a tool may touch are an \
         allowlist, which is what makes it bounded enough to pre-approve.",
    ),
    row(
        "run_command",
        Proposed,
        0,
        true,
        false,
        "Runs a program on the machine. Refuses pre-approval because nothing in its arguments \
         bounds what the program then does -- and on the companion's side it is still \
         unconfined.",
    ),
    row(
        "self_repair",
        Proposed,
        0,
        true,
        false,
        "Acts on the program's own installation. Refuses pre-approval for the same reason.",
    ),
    row(
        "install_update",
        Proposed,
        0,
        true,
        false,
        "Replaces the running binary. The read half, `update_status`, is in every field; this \
         half can never be standing.",
    ),
    standing_row(
        "use_connector",
        Proposed,
        0,
        true,
        false,
        Standing::PerTarget,
        "Calls a tool on a third-party MCP server. Refuses pre-approval as a whole because \
         the servers are not ours and their tool lists change under us; the standing grant \
         is per tool of per server, which is what PerTarget records.",
    ),
    row(
        "add_connector",
        Proposed,
        0,
        true,
        false,
        "Adds such a server. Deciding to trust a stranger's tools is the operator's and \
         cannot be delegated to a standing yes.",
    ),
    standing_row(
        "browser",
        Proposed,
        0,
        true,
        false,
        Standing::PerTarget,
        "Drives a browser, where one page can lead to another, so nothing in the arguments \
         bounds where it ends up and there is no whole-tool yes. The standing grant it does \
         have is per site, which is why the column says PerTarget rather than Never.",
    ),
    standing_row(
        "prune_conversation",
        Proposed,
        0,
        true,
        false,
        Standing::Unconditional,
        "Sets aside the oldest exchanges of the conversation. Mutating, so it is proposed \
         and in no field -- but it carries a standing yes of its own, paid for by the \
         archive note that makes it reversible: the gate is a property of the machine at \
         that moment (there is a vault, and journalling is on) rather than anything in the \
         arguments, which is why it reads as Unconditional here and still refuses outright \
         when the archive cannot be written.",
    ),
    row(
        "ask_operator",
        Proposed,
        0,
        true,
        false,
        "Interrupts the person. Pre-approving it would mean agreeing in advance to be \
         interrupted, which is the one thing the approval card is for.",
    ),
];

#[cfg(test)]
mod tests {
    use super::{Reach, PACKET};
    use crate::llm::Persona;
    use crate::tools::registry;

    fn in_field_of(tool: &str) -> usize {
        Persona::all()
            .iter()
            .filter(|p| p.domain().allows_tool(tool))
            .count()
    }

    /// The point of the whole file: a tool nobody classified fails the build and names
    /// itself. This is the check the six-time fault needed and `check_memory_reads_in_field`
    /// cannot be, because an allowlist only knows the names in it.
    #[test]
    fn every_registered_tool_is_classified() {
        for schema in registry().schemas() {
            let found = PACKET.iter().filter(|c| c.tool == schema.name).count();
            assert_eq!(
                found, 1,
                "{:?} is registered and appears {found} times in the packet -- every tool \
                 needs a row saying how far it reaches and why",
                schema.name
            );
        }
    }

    /// And the other way, so a removed tool does not leave a row behind claiming it is still
    /// reachable.
    #[test]
    fn every_classified_tool_is_registered() {
        for entry in PACKET {
            assert!(
                registry().get(entry.tool).is_some(),
                "{:?} is in the packet and not in the registry",
                entry.tool
            );
        }
    }

    /// Nothing declared here may disagree with what the program does.
    #[test]
    fn the_packet_matches_the_registry() {
        for entry in PACKET {
            let tool = registry().get(entry.tool).expect("registered");
            assert_eq!(
                tool.mutating(),
                entry.mutating,
                "{:?}: the packet says mutating={} and the tool says {}",
                entry.tool,
                entry.mutating,
                tool.mutating()
            );
            assert_eq!(
                tool.always_allowable(),
                entry.pre_approvable,
                "{:?}: the packet says pre_approvable={} and the tool says {}",
                entry.tool,
                entry.pre_approvable,
                tool.always_allowable()
            );
            assert_eq!(
                in_field_of(entry.tool),
                entry.in_field_of,
                "{:?}: the packet says {} of the sixteen personas reach it and {} do",
                entry.tool,
                entry.in_field_of,
                in_field_of(entry.tool)
            );
        }
    }

    /// A reason is required, and a placeholder is not one.
    #[test]
    fn every_classification_is_explained() {
        for entry in PACKET {
            let why = entry.why.trim();
            assert!(
                why.len() >= 40,
                "{:?}: {why:?} does not say why -- the classification is not the hard part, \
                 noticing the tool is",
                entry.tool
            );
            assert!(
                why.ends_with('.'),
                "{:?}: the reason should be a sentence",
                entry.tool
            );
        }
    }

    /// The fault, stated as an invariant rather than as six names: a tool that cannot change
    /// anything must be reachable by somebody without an approval card. A read-only tool in
    /// no field is the shape every one of those six shipped in.
    #[test]
    fn a_read_only_tool_is_in_somebodys_field() {
        for entry in PACKET {
            if !entry.mutating {
                assert!(
                    entry.in_field_of >= 1,
                    "{:?} changes nothing and no persona reaches it -- that is the fault this \
                     packet exists for",
                    entry.tool
                );
            }
        }
    }

    /// And the converse, which the data turned out to assert already: no mutating tool is
    /// inside any field. It would not widen anything today -- `prompt_catalog_for` labels a
    /// mutating tool "(needs approval)" whatever the domain says -- which is exactly why it
    /// is worth pinning: a field that granted one would grant it silently, and the catalog
    /// would keep saying it needs approval.
    #[test]
    fn no_mutating_tool_sits_inside_a_field() {
        for entry in PACKET {
            if entry.mutating {
                assert_eq!(
                    entry.in_field_of, 0,
                    "{:?} can change the machine and {} personas reach it without asking",
                    entry.tool, entry.in_field_of
                );
            }
        }
    }

    /// The standing column against the tool's own `pre_approved`.
    ///
    /// Probed with no arguments and a fresh database, which is the state a tool is in before
    /// the operator has granted it anything: `Unconditional` must say yes there, and both
    /// `Never` and `PerTarget` must say no. A tool whose standing yes depends on its
    /// arguments therefore reads as not-standing here, which is the safe direction -- the
    /// column would understate a grant rather than invent one.
    ///
    /// This column exists because `remember_about_self` arrived without it and the packet
    /// would have described it as proposed every time, which is the opposite of what it
    /// does: it is mutating, in no field, and raises no card at all.
    #[test]
    fn the_standing_column_matches_what_the_tool_grants_itself() {
        let dir = std::env::temp_dir().join(format!("packet-standing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let db = crate::llm::MemoryDb::open(dir.join("probe.db")).expect("a database opens");
        let ctx = crate::tools::ToolContext::new(&db);
        for entry in PACKET {
            let tool = registry().get(entry.tool).expect("registered");
            // `pre_approved` names the gate that allowed the call rather than answering
            // yes or no (#370), so what this column is about is whether there is a gate.
            let granted = tool.pre_approved(&serde_json::json!({}), &ctx);
            let expected = entry.standing == super::Standing::Unconditional;
            assert_eq!(
                granted.is_some(),
                expected,
                "{:?}: the packet says standing={:?} and with no arguments the tool says {:?}",
                entry.tool,
                entry.standing,
                granted
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The reach word and the number have to agree, so the readable half cannot drift from
    /// the checked half.
    #[test]
    fn the_reach_agrees_with_the_count() {
        for entry in PACKET {
            match entry.reach {
                Reach::EveryPersona => assert_eq!(
                    entry.in_field_of,
                    Persona::all().len(),
                    "{:?} says every persona",
                    entry.tool
                ),
                Reach::Proposed => assert_eq!(entry.in_field_of, 0, "{:?}", entry.tool),
                Reach::ReadsFiles | Reach::InspectsTheMachine => assert!(
                    entry.in_field_of > 0 && entry.in_field_of < Persona::all().len(),
                    "{:?} says a narrower set and reaches {}",
                    entry.tool,
                    entry.in_field_of
                ),
            }
        }
    }
}

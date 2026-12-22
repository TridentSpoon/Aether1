// Consent: how a tool that changes the machine gets permission to run.
//
// The rule is that a mutating tool never executes as a side effect of a conversation. It
// is *proposed* -- written down, shown to the operator, and left waiting -- and only runs
// when they say so. Three things follow from taking that seriously:
//
//   1. The queue lives in the database, not in memory. A proposal outlives a restart, so
//      closing the app with a card on screen doesn't silently drop the request, and the
//      log shows what was asked for even if nobody ever answered.
//   2. Proposals expire. An approval is consent to do something *now*; a card answered an
//      hour later is answering a question about a machine that has moved on.
//   3. Approval is recorded with who gave it -- the operator, or an earlier decision to
//      always allow this tool. "It was approved" and "it was approved by a rule you set
//      last week" are different facts and the log keeps them apart.

use serde_json::Value;

use super::{validate_args, Registry, ToolContext};
use crate::llm::{ActionRecord, ActionStatus, MemoryDb};

/// How long a proposal stays answerable.
pub const PROPOSAL_TTL_MINUTES: u32 = 15;

/// Setting holding the tools the operator has chosen to stop being asked about.
const ALWAYS_ALLOW_SETTING: &str = "tool_always_allow";

/// Tools the operator has pre-approved.
pub fn always_allowed(db: &MemoryDb) -> Vec<String> {
    db.get_setting(ALWAYS_ALLOW_SETTING)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default()
}

pub fn is_always_allowed(db: &MemoryDb, tool: &str) -> bool {
    always_allowed(db).iter().any(|t| t == tool)
}

/// Adds or removes a tool from the pre-approved list.
///
/// Refuses to pre-approve a tool that says it can't be -- turning the switch on for
/// `run_command` would store a setting the gate ignores, which is worse than an error:
/// the operator would believe they had granted something they hadn't. Removal is always
/// allowed, so a name left over from an older database can still be cleared out.
pub fn set_always_allowed(
    db: &MemoryDb,
    registry: &Registry,
    tool: &str,
    allowed: bool,
) -> Result<(), String> {
    if allowed {
        match registry.get(tool) {
            None => return Err(format!("no such tool {tool:?}")),
            Some(t) if !t.mutating() => {
                return Err(format!(
                    "{tool} is not asked about tool by tool. Whether it runs without asking \
                     depends on the persona's field, and pre-approving it here would store a \
                     setting nothing consults"
                ))
            }
            Some(t) if !t.always_allowable() => {
                return Err(format!(
                    "{tool} is asked about every time: its name doesn't say what it would do, so agreeing to it once would be agreeing to all of it"
                ))
            }
            Some(_) => {}
        }
    }
    let mut list = always_allowed(db);
    list.retain(|t| t != tool);
    if allowed {
        list.push(tool.to_string());
    }
    list.sort();
    db.set_setting(ALWAYS_ALLOW_SETTING, &serde_json::json!(list))
        .map_err(|e| e.to_string())
}

/// Records a call as waiting for the operator, and returns its id.
///
/// Two kinds of thing land here. A mutating call, whose reason is the tool itself and needs
/// no explaining. And a read outside the active persona's field, which carries a `reason`
/// naming the persona and the field it falls outside -- so the card says what is unusual
/// about the request rather than only what it is, and the log can still answer "why did it
/// read that?" a week later.
pub fn propose(
    db: &MemoryDb,
    tool: &str,
    args: &Value,
    mutating: bool,
    reason: Option<&str>,
    session_id: Option<&str>,
) -> Result<i64, String> {
    db.log_action(
        tool,
        args,
        mutating,
        ActionStatus::Proposed,
        reason,
        session_id,
    )
    .map_err(|e| format!("could not record the proposed action: {e}"))
}

/// Everything currently waiting, stale proposals having been retired first, each carrying
/// the tool's own description of what it would do -- an approval card is worth nothing if
/// it only says which function is about to be called.
pub fn pending(db: &MemoryDb, registry: &Registry) -> Vec<ActionRecord> {
    let _ = db.expire_stale_proposals(PROPOSAL_TTL_MINUTES);
    let mut waiting = db.pending_actions().unwrap_or_default();
    for action in &mut waiting {
        if let Some(tool) = registry.get(&action.tool) {
            action.preview = Some(tool.preview(&action.args));
            // Only ever offered for a mutating tool. An elevation card is about one read
            // outside a persona's field, and "stop asking about read_file" is not an answer
            // to that question -- the gate it would have to lift is the persona's, not the
            // tool's.
            action.always_allowable = Some(tool.always_allowable() && action.mutating);
        }
    }
    waiting
}

/// Runs a proposal the operator has approved.
///
/// Everything is re-checked at approval time rather than trusted from when it was
/// proposed: the tool still has to exist, still has to be registered, and the arguments
/// still have to validate. The row is what carries the request, and a row is exactly the
/// kind of thing that can be edited between being written and being run.
pub fn approve(
    registry: &Registry,
    ctx: &ToolContext,
    id: i64,
    approved_by: &str,
) -> Result<String, String> {
    let _ = ctx.db.expire_stale_proposals(PROPOSAL_TTL_MINUTES);

    let record = ctx
        .db
        .get_action(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no action {id}"))?;

    if record.status != ActionStatus::Proposed {
        return Err(format!(
            "action {id} is already {}, so there is nothing to approve",
            record.status.as_str()
        ));
    }
    // Claimed before anything runs, in one statement: the read above is only good for the
    // error message, and a second approval that passed it at the same moment stops here.
    if !ctx
        .db
        .claim_proposal(id, ActionStatus::Running)
        .map_err(|e| e.to_string())?
    {
        return Err(format!(
            "action {id} was answered a moment ago, so there is nothing to approve"
        ));
    }

    let Some(tool) = registry.get(&record.tool) else {
        let message = format!("{} is no longer available", record.tool);
        let _ = ctx.db.set_action_outcome(
            id,
            ActionStatus::Failed,
            Some(&message),
            None,
            Some(approved_by),
        );
        return Err(message);
    };

    if let Err(message) = validate_args(&tool.parameters(), &record.args) {
        let _ = ctx.db.set_action_outcome(
            id,
            ActionStatus::Failed,
            Some(&message),
            None,
            Some(approved_by),
        );
        return Err(message);
    }

    let outcome = tool.call(&record.args, ctx);
    let _ = match &outcome {
        Ok(o) => ctx.db.set_action_outcome(
            id,
            ActionStatus::Executed,
            Some(&o.result),
            o.undo.as_ref(),
            Some(approved_by),
        ),
        Err(e) => {
            ctx.db
                .set_action_outcome(id, ActionStatus::Failed, Some(e), None, Some(approved_by))
        }
    };

    outcome.map(|o| o.result)
}

/// Records the operator's answer to a question the companion asked, and returns the text to
/// hand back to the model.
///
/// The answer is checked against the question *before* anything is claimed, so one that
/// does not fit (a choice that was not offered, an empty or over-long reply) is refused and
/// the question stays open -- nothing is saved, and it can be answered again. Only then is
/// the proposal claimed in one statement, as `approve` does, so two answers arriving
/// together cannot both land. The answer becomes the proposal's result, which is how
/// `resume_after_action` hands it to the model.
pub fn answer(db: &MemoryDb, id: i64, answer: &str, answered_by: &str) -> Result<String, String> {
    let _ = db.expire_stale_proposals(PROPOSAL_TTL_MINUTES);
    let record = db
        .get_action(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no action {id}"))?;
    if record.tool != super::ask::NAME {
        return Err(format!("{} is not a question", record.tool));
    }
    if record.status != ActionStatus::Proposed {
        return Err(format!(
            "that question is already {}, so it cannot be answered",
            record.status.as_str()
        ));
    }
    let checked = super::ask::check_answer(&record.args, answer)?;
    if !db
        .claim_proposal(id, ActionStatus::Running)
        .map_err(|e| e.to_string())?
    {
        return Err("that question was answered a moment ago".to_string());
    }
    let mut result = format!("The operator answered: {checked}");
    // A connector's question: the answer goes back to the connector by the application, on
    // a fresh run of the same call, and what the connector then says is the result.
    if let Some(continuation) = record.args.get("continuation") {
        result.push_str(&continue_connector(
            db,
            id,
            record.session_id.as_deref(),
            continuation,
            &checked,
        ));
    }
    db.set_action_outcome(
        id,
        ActionStatus::Executed,
        Some(&result),
        None,
        Some(answered_by),
    )
    .map_err(|e| e.to_string())?;
    Ok(result)
}

/// Runs a connector call again with the operator's answer, and says how it went.
fn continue_connector(
    db: &MemoryDb,
    id: i64,
    session_id: Option<&str>,
    continuation: &Value,
    answer: &str,
) -> String {
    use crate::connectors::client::{Ask, Step};
    let text = |key: &str| continuation.get(key).and_then(Value::as_str);
    let (Some(connector), Some(tool), Some(arguments), Some(ask)) = (
        text("connector"),
        text("tool"),
        continuation.get("arguments"),
        continuation
            .get("ask")
            .and_then(|a| serde_json::from_value::<Ask>(a.clone()).ok()),
    ) else {
        return " The connector call could not be resumed: the record of it is unreadable."
            .to_string();
    };
    let resume = match ask.resume_with(answer) {
        Ok(r) => r,
        Err(e) => return format!(" The connector was not told: {e}."),
    };
    match crate::connectors::answer_question(db, id, connector, tool, arguments, &resume) {
        Ok((Step::Done(out), _)) => format!(" The connector then finished:\n{out}"),
        Ok((Step::Asks(again), session)) => {
            // Another round. It becomes a card of its own, and the same process is kept for
            // it, so a long exchange is a chain of questions each answered by the operator.
            let card = crate::connectors::question_card(connector, tool, arguments, &again);
            match propose(db, crate::tools::ask::NAME, &card, true, None, session_id) {
                Ok(next) => {
                    crate::connectors::park(next, session);
                    format!(
                        " The connector then asked another question ({}); it is on the \
                         operator's screen (id {next}). Do not guess the answer.",
                        again.message
                    )
                }
                Err(e) => format!(
                    " The connector then asked another question, and it could not be put: {e}"
                ),
            }
        }
        Err(e) => format!(" The connector then failed: {e}"),
    }
}

/// Reverses an action that ran, using the undo payload it recorded at the time.
///
/// Only an executed action can be undone, and only once -- the row moves to `undone`, so a
/// second attempt finds nothing to reverse rather than replaying a stale snapshot over
/// whatever is there now.
pub fn undo(registry: &Registry, ctx: &ToolContext, id: i64) -> Result<String, String> {
    let record = ctx
        .db
        .get_action(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no action {id}"))?;

    if record.status != ActionStatus::Executed {
        return Err(format!(
            "action {id} is {} -- only something that ran can be undone",
            record.status.as_str()
        ));
    }
    let Some(payload) = record.undo else {
        return Err(format!(
            "{} did not record a way to undo itself",
            record.tool
        ));
    };
    let Some(tool) = registry.get(&record.tool) else {
        return Err(format!("{} is no longer available", record.tool));
    };

    let result = tool.undo(&payload, ctx)?;
    ctx.db
        .set_action_outcome(id, ActionStatus::Undone, Some(&result), None, None)
        .map_err(|e| e.to_string())?;
    Ok(result)
}

/// Declines a proposal. Recorded rather than deleted: what the companion asked to do and
/// was told not to do is part of the history worth keeping.
pub fn reject(db: &MemoryDb, id: i64) -> Result<(), String> {
    let record = db
        .get_action(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no action {id}"))?;

    if record.status != ActionStatus::Proposed {
        return Err(format!("action {id} is already {}", record.status.as_str()));
    }
    // The same one-statement claim `approve` makes, so a decline cannot land on a proposal
    // that has just started running and relabel it as never having run.
    if !db
        .claim_proposal(id, ActionStatus::Rejected)
        .map_err(|e| e.to_string())?
    {
        return Err(format!("action {id} was answered a moment ago"));
    }
    // A connector may be held, waiting on this very question.
    crate::connectors::drop_parked(id);

    db.set_action_outcome(
        id,
        ActionStatus::Rejected,
        Some("declined by the operator"),
        None,
        Some("operator"),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{Outcome, Tool};
    use serde_json::json;

    struct Writer;

    impl Tool for Writer {
        fn name(&self) -> &'static str {
            "probe_writer"
        }
        fn description(&self) -> &'static str {
            "a mutating test tool"
        }
        fn parameters(&self) -> Value {
            json!({
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"]
            })
        }
        fn mutating(&self) -> bool {
            true
        }
        fn call(&self, args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
            Ok(Outcome::reversible(
                format!("wrote {}", args["path"]),
                json!({"restore": "previous"}),
            ))
        }
        fn undo(&self, _undo: &Value, _ctx: &ToolContext) -> Result<String, String> {
            Ok("the write was undone".to_string())
        }
    }

    /// A mutating tool that refuses to be pre-approved, standing in for `run_command`.
    struct Unallowable;

    impl Tool for Unallowable {
        fn name(&self) -> &'static str {
            "probe_runner"
        }
        fn description(&self) -> &'static str {
            "a mutating test tool that must be approved every time"
        }
        fn parameters(&self) -> Value {
            json!({
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"]
            })
        }
        fn mutating(&self) -> bool {
            true
        }
        fn always_allowable(&self) -> bool {
            false
        }
        fn call(&self, _args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
            Ok(Outcome::text("ran"))
        }
    }

    fn fixture(name: &str) -> (MemoryDb, Registry) {
        let path =
            std::env::temp_dir().join(format!("aether1_consent_{name}_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let db = MemoryDb::open(path).unwrap();
        let mut registry = Registry::new();
        registry.register(Box::new(Writer)).unwrap();
        (db, registry)
    }

    #[test]
    fn a_proposal_waits_and_runs_nothing_until_approved() {
        let (db, registry) = fixture("waits");
        let ctx = ToolContext::new(&db);

        let id = propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();
        let waiting = pending(&db, &registry);
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, id);
        assert_eq!(waiting[0].status, ActionStatus::Proposed);
        assert!(waiting[0].result.is_none(), "nothing has run");
        assert!(waiting[0].approved_by.is_none());

        let result = approve(&registry, &ctx, id, "operator").unwrap();
        assert_eq!(result, "wrote \"/tmp/x\"");

        let done = db.get_action(id).unwrap().unwrap();
        assert_eq!(done.status, ActionStatus::Executed);
        assert_eq!(done.approved_by.as_deref(), Some("operator"));
        assert!(done.undo.is_some(), "the undo payload is kept for step 7");
        assert!(pending(&db, &registry).is_empty());
    }

    #[test]
    fn a_rejection_is_recorded_rather_than_forgotten() {
        let (db, registry) = fixture("rejects");
        let id = propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();

        reject(&db, id).unwrap();
        let record = db.get_action(id).unwrap().unwrap();
        assert_eq!(record.status, ActionStatus::Rejected);
        assert_eq!(record.approved_by.as_deref(), Some("operator"));
        assert!(pending(&db, &registry).is_empty());
    }

    #[test]
    fn an_action_cannot_be_approved_twice() {
        let (db, registry) = fixture("twice");
        let ctx = ToolContext::new(&db);
        let id = propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();

        approve(&registry, &ctx, id, "operator").unwrap();
        let err = approve(&registry, &ctx, id, "operator").unwrap_err();
        assert!(err.contains("already executed"), "{err}");
    }

    #[test]
    fn only_one_answer_can_claim_a_proposal() {
        // What two approvals arriving together come down to: both read "proposed", and the
        // claim is the one statement only one of them can win.
        let (db, _registry) = fixture("claim");
        let id = propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();
        assert!(db.claim_proposal(id, ActionStatus::Running).unwrap());
        assert!(!db.claim_proposal(id, ActionStatus::Running).unwrap());
        assert!(!db.claim_proposal(id, ActionStatus::Rejected).unwrap());
        // And a decline that lost the race says so instead of relabelling a running action.
        assert!(reject(&db, id).is_err());
        assert_eq!(
            db.get_action(id).unwrap().unwrap().status,
            ActionStatus::Running
        );
    }

    #[test]
    fn a_rejected_action_cannot_then_be_approved() {
        let (db, registry) = fixture("rejected_then_approved");
        let ctx = ToolContext::new(&db);
        let id = propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();

        reject(&db, id).unwrap();
        let err = approve(&registry, &ctx, id, "operator").unwrap_err();
        assert!(err.contains("already rejected"), "{err}");
    }

    #[test]
    fn arguments_are_revalidated_at_approval_time() {
        // The row is the request, and a row can be edited between being written and being
        // run. Trusting the proposal would make the log the security boundary.
        let (db, registry) = fixture("revalidate");
        let ctx = ToolContext::new(&db);
        let id = propose(&db, "probe_writer", &json!({"path": 7}), true, None, None).unwrap();

        let err = approve(&registry, &ctx, id, "operator").unwrap_err();
        assert!(err.contains("should be a string"), "{err}");
        assert_eq!(
            db.get_action(id).unwrap().unwrap().status,
            ActionStatus::Failed
        );
    }

    #[test]
    fn a_proposal_for_a_tool_that_no_longer_exists_fails_cleanly() {
        let (db, _registry) = fixture("gone");
        let ctx = ToolContext::new(&db);
        let empty = Registry::new();
        let id = propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();

        let err = approve(&empty, &ctx, id, "operator").unwrap_err();
        assert!(err.contains("no longer available"), "{err}");
    }

    #[test]
    fn stale_proposals_expire_instead_of_waiting_forever() {
        let (db, registry) = fixture("stale");
        let ctx = ToolContext::new(&db);
        let id = propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();

        // Backdate it past the TTL.
        db.set_setting("unused", &json!(1)).unwrap();
        rusqlite::Connection::open(
            std::env::temp_dir().join(format!("aether1_consent_stale_{}.db", std::process::id())),
        )
        .unwrap()
        .execute(
            "UPDATE action_log SET ts = datetime('now', '-60 minutes') WHERE id = ?1",
            [id],
        )
        .unwrap();

        assert!(
            pending(&db, &registry).is_empty(),
            "an old proposal is not still waiting"
        );
        let err = approve(&registry, &ctx, id, "operator").unwrap_err();
        assert!(err.contains("already rejected"), "{err}");
    }

    #[test]
    fn an_executed_action_can_be_undone_once() {
        let (db, registry) = fixture("undo");
        let ctx = ToolContext::new(&db);
        let id = propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();
        approve(&registry, &ctx, id, "operator").unwrap();

        let result = undo(&registry, &ctx, id).unwrap();
        assert!(result.contains("undone"), "{result}");
        assert_eq!(
            db.get_action(id).unwrap().unwrap().status,
            ActionStatus::Undone
        );

        let err = undo(&registry, &ctx, id).unwrap_err();
        assert!(err.contains("only something that ran"), "{err}");
    }

    #[test]
    fn a_proposal_that_never_ran_cannot_be_undone() {
        let (db, registry) = fixture("undo_pending");
        let ctx = ToolContext::new(&db);
        let id = propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();

        let err = undo(&registry, &ctx, id).unwrap_err();
        assert!(err.contains("only something that ran"), "{err}");
    }

    #[test]
    fn the_always_allow_list_round_trips() {
        let (db, registry) = fixture("always_allow");
        assert!(!is_always_allowed(&db, "probe_writer"));

        set_always_allowed(&db, &registry, "probe_writer", true).unwrap();
        assert!(is_always_allowed(&db, "probe_writer"));
        assert_eq!(always_allowed(&db), vec!["probe_writer".to_string()]);

        // Idempotent: allowing twice doesn't duplicate the entry.
        set_always_allowed(&db, &registry, "probe_writer", true).unwrap();
        assert_eq!(always_allowed(&db).len(), 1);

        set_always_allowed(&db, &registry, "probe_writer", false).unwrap();
        assert!(!is_always_allowed(&db, "probe_writer"));
    }

    /// A tool that refuses pre-approval can't be switched on, and the refusal happens
    /// before anything is written -- so the operator never ends up with a stored
    /// permission that the gate quietly ignores.
    #[test]
    fn a_tool_that_refuses_pre_approval_cannot_be_switched_on() {
        let (db, _) = fixture("no_pre_approval");
        let mut registry = Registry::new();
        registry.register(Box::new(Unallowable)).unwrap();

        let err = set_always_allowed(&db, &registry, "probe_runner", true).unwrap_err();
        assert!(err.contains("every time"), "{err}");
        assert!(always_allowed(&db).is_empty(), "nothing was stored");

        // Clearing one is still allowed: a name left by an older version has to be
        // removable even though it can no longer be added.
        set_always_allowed(&db, &registry, "probe_runner", false).unwrap();
    }

    /// Unknown names are refused too, rather than accumulating in a setting that no tool
    /// will ever match.
    #[test]
    fn an_unknown_tool_cannot_be_pre_approved() {
        let (db, registry) = fixture("unknown_pre_approval");
        let err = set_always_allowed(&db, &registry, "probe_ghost", true).unwrap_err();
        assert!(err.contains("no such tool"), "{err}");
    }

    /// The approval card is told which tools can be pre-approved, so it can leave the
    /// checkbox off a card whose tool would refuse it.
    #[test]
    fn a_pending_action_says_whether_it_can_be_pre_approved() {
        let (db, _) = fixture("pending_allowable");
        let mut registry = Registry::new();
        registry.register(Box::new(Writer)).unwrap();
        registry.register(Box::new(Unallowable)).unwrap();

        propose(
            &db,
            "probe_writer",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();
        propose(
            &db,
            "probe_runner",
            &json!({"path": "/tmp/x"}),
            true,
            None,
            None,
        )
        .unwrap();

        let waiting = pending(&db, &registry);
        let allowable = |name: &str| {
            waiting
                .iter()
                .find(|a| a.tool == name)
                .and_then(|a| a.always_allowable)
        };
        assert_eq!(allowable("probe_writer"), Some(true));
        assert_eq!(allowable("probe_runner"), Some(false));
    }
}

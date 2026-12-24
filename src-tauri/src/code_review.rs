//! Marking the work: a second model reads what changed and says whether the job is done.
//!
//! Every piece of this existed before this module and none of them touched. `llm::seats` has
//! had a **Review** seat -- "Reviewing a change" -- since step A, and nothing in the program
//! ever asked it for anything. `code_foreman` asks the planner for a `done_when` on every
//! brief, saying in its own comment that it does so because *"step D will have something to
//! check"*; step D shipped and checks nothing, and the only thing that has ever read
//! `done_when` is **the prompt of the worker it is meant to judge**. So the worker has been
//! told its own pass mark and nobody has marked the paper. That is the gap this closes.
//!
//! ## Why a second model rather than the same one again
//!
//! A worker asked whether it finished is being asked to grade itself, and `Ended::Worked`
//! already records that the engine exited, which is a different fact from the work being
//! done. The reviewer here gets a context of its own: the condition, and the change. It is
//! not shown the worker's transcript, its reasoning, or anything the worker read -- the same
//! shape as the judge in `llm::auto`, and for the same reason, which is that a reviewer that
//! can see what the worker read can be talked round by it.
//!
//! ## One file at a time, because of what the window actually holds
//!
//! Driven on this machine, of a 16,384-token window the system prompt and the tool
//! definitions take about 7,472 tokens and the reply reserve another 4,096, leaving under
//! 5,000. This repository's own recent pull requests run from 12,841 bytes of diff to
//! 98,403 -- the larger ones are bigger than the whole window, never mind what is left of
//! it. A reviewer handed a whole change on hardware like this is a reviewer silently reading
//! the first third of it.
//!
//! So each file is a question of its own, and a file whose diff will not fit is **named as
//! not looked at** rather than truncated into one. A review that quietly read half of
//! something is worse than a review that says which half it could not reach.
//!
//! ## The abstain rule
//!
//! Settled three times already in this project -- `llm::auto`'s judge (#288), the quote check
//! taken from Nod, and mini-harness's reviewer -- and it is the same here: **not done only
//! for a concrete gap it can point at**, and anything it could not check named rather than
//! guessed at. A model that answers "not done" and names nothing has not found a gap; that
//! answer is recorded as something it could not check, which is what it is, and it does not
//! send the worker round again.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::llm::MemoryDb;

/// How many tokens one verdict may take. A verdict is two sentences; this is room for four,
/// and a model ignoring the schema stops here rather than at the timeout.
pub const VERDICT_TOKENS: u32 = 400;

/// How many files one review will look at.
///
/// Not a performance limit: a job that touched more files than this is one the operator
/// wants to read themselves, and twenty-four verdicts at local speed is already several
/// minutes. The rest are named, not dropped.
pub const MAX_FILES: usize = 24;

/// The setting holding how many times a piece of work may be sent back.
pub const ROUNDS_SETTING: &str = "review_rounds";

/// Rounds when the operator has not said. Chris Titus's loop does ten, on a hosted model
/// answering in seconds; the same ten on a local model at a few tokens a second is an
/// afternoon. Three is a number someone can watch happen, and it is a setting because the
/// right answer depends on the machine.
pub const DEFAULT_ROUNDS: u32 = 3;

/// The most rounds that may be set. Past this it is not a loop with a bound, it is a loop.
pub const MAX_ROUNDS: u32 = 10;

/// What the reviewer made of one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Saw {
    /// Nothing in this file's change stands between the work and its condition.
    Nothing,
    /// A concrete gap, pointed at in the change itself. The only answer that sends the work
    /// back round.
    Gap,
    /// Not looked at, or looked at and the reviewer said so: a diff too big for the window,
    /// a model that could not answer, or a verdict of "not done" naming nothing.
    NotChecked,
}

/// One file, as the reviewer left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub file: String,
    pub saw: Saw,
    /// The gap, or what could not be checked, in the reviewer's words. Empty when there is
    /// nothing to say.
    pub says: String,
}

/// What one pass of marking came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// Which model marked it, because a thin review from a small model should read as that.
    pub model: String,
    /// The checkpoint everything was read against.
    ///
    /// Carried out of here because the loop needs it: every engine run takes a checkpoint of
    /// its own and overwrites the task's, so a second round read against the task's current
    /// checkpoint would be read against *that round's edit alone*. The question being asked
    /// is whether the work is done, and the work is everything since the job began -- so the
    /// first round's checkpoint is the one every later round is marked against.
    pub since: String,
    /// The condition the work was marked against, as the brief wrote it.
    pub done_when: String,
    pub looked: Vec<Look>,
}

impl Review {
    /// The files with a gap in them, in order.
    pub fn gaps(&self) -> Vec<&Look> {
        self.looked
            .iter()
            .filter(|look| look.saw == Saw::Gap)
            .collect()
    }

    /// Whether anything was actually read. A review where every file was skipped is not a
    /// pass, and must never be shown or treated as one.
    pub fn checked_anything(&self) -> bool {
        self.looked.iter().any(|look| look.saw != Saw::NotChecked)
    }

    /// Nothing found, and something was looked at. The two halves are deliberately one
    /// question: "no gaps" on its own is also true of a review that read nothing.
    pub fn clean(&self) -> bool {
        self.gaps().is_empty() && self.checked_anything()
    }

    /// What the operator reads on the board, in one line.
    pub fn line(&self) -> String {
        let unchecked = self
            .looked
            .iter()
            .filter(|look| look.saw == Saw::NotChecked)
            .count();
        let gaps = self.gaps().len();
        let mut said = if gaps > 0 {
            format!(
                "{gaps} {} to fix",
                if gaps == 1 { "thing" } else { "things" }
            )
        } else if self.checked_anything() {
            "nothing to fix".to_string()
        } else if self.looked.is_empty() {
            // Not the same as a reviewer that could not read anything, and driving the loop
            // is what showed the difference: a worker whose run changed no files at all was
            // being reported as "nothing could be checked", which sounds like the reviewer
            // failed when what happened is that there was nothing for it to read.
            "nothing changed, so there was nothing to review".to_string()
        } else {
            "nothing could be checked".to_string()
        };
        if unchecked > 0 && self.checked_anything() {
            said.push_str(&format!(", {unchecked} not checked"));
        }
        format!("{said} ({})", self.model)
    }

    /// The gaps as the worker will be given them.
    ///
    /// Just the gaps. The condition is **not** restated here, and that is deliberate: the
    /// loop sends this after the brief, and the brief already ends with the "Done when:"
    /// line this was marked against. Driving a second round showed the condition twice in
    /// one prompt, which is waste on a machine where the whole conversation budget measured
    /// 4,816 tokens. Returns `None` when there is nothing to send back.
    pub fn for_the_worker(&self) -> Option<String> {
        let gaps = self.gaps();
        if gaps.is_empty() {
            return None;
        }
        let mut out = String::from(
            "This work was looked at by another model and sent back. What it found:\n",
        );
        for look in gaps {
            out.push_str(&format!("\n- {}: {}", look.file, look.says.trim()));
        }
        out.push_str(
            "\n\nFix what is listed and nothing else. If one of them is wrong, say why rather \
             than changing the code to match it.",
        );
        Some(out)
    }
}

/// How many times a piece of work may be sent back, as the operator has it set.
///
/// Zero is a real answer and means the loop is off: the work is still marked and the verdict
/// still shown, because knowing is useful even when nothing acts on it.
pub fn rounds(db: &MemoryDb) -> u32 {
    let set = db.get_setting_u64(ROUNDS_SETTING, u64::from(DEFAULT_ROUNDS));
    set.min(u64::from(MAX_ROUNDS)) as u32
}

fn system_prompt() -> &'static str {
    "You are marking a piece of work that another model did. You are shown the condition the \
     work has to meet and the change made to one file. Say whether anything in this change \
     stands between the work and that condition.\n\n\
     Say it is not done only for a concrete gap you can point at in the change in front of \
     you. Do not say it is not done because of something you could not check from this file: \
     name that under could_not_check instead and leave done as true. Style, naming and things \
     you would have written differently are not gaps.\n\n\
     You are not asked to improve the code and you cannot change anything. Answer with the \
     JSON object the schema describes and nothing else."
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "done": {
                "type": "boolean",
                "description": "False only for a concrete gap you can point at in this change."
            },
            "gap": {
                "type": "string",
                "description": "The gap, in one or two sentences. Empty when there is none."
            },
            "could_not_check": {
                "type": "string",
                "description": "What this file does not show you. Empty when there is nothing."
            }
        },
        "required": ["done", "gap", "could_not_check"]
    })
}

fn question(done_when: &str, file: &str, diff: &str) -> String {
    let done = done_when.trim();
    let condition = if done.is_empty() {
        "The brief did not say how to tell the work is done. Judge only whether this change \
         is finished and self-consistent."
            .to_string()
    } else {
        format!("The work is done when: {done}")
    };
    format!("{condition}\n\nThe change to {file}:\n\n{diff}")
}

/// Reads one answer into a verdict about one file.
///
/// Pure, and separate from the call, because every way a model can disappoint here is worth
/// a test and none of them need a server. The contradiction cases are decided in one place:
/// a "not done" that names nothing is **not** a gap, and a `could_not_check` on an otherwise
/// clean file is kept rather than dropped, because the next reader of this review should see
/// what it did not cover.
pub fn read_verdict(file: &str, answer: &Value) -> Look {
    let text = |key: &str| {
        answer
            .get(key)
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .trim()
            .chars()
            .take(600)
            .collect::<String>()
    };
    let done = answer
        .get("done")
        .and_then(|value| value.as_bool())
        // A model that leaves the field out has not said the work is finished, and reading a
        // missing verdict as a pass is the one mistake this whole module exists to prevent.
        .unwrap_or(false);
    let gap = text("gap");
    let could_not_check = text("could_not_check");
    let file = file.to_string();

    if !done && !gap.is_empty() {
        return Look {
            file,
            saw: Saw::Gap,
            says: gap,
        };
    }
    if !done {
        return Look {
            file,
            saw: Saw::NotChecked,
            says: if could_not_check.is_empty() {
                "said the work is not done here but named nothing, so there is nothing to act \
                 on"
                .to_string()
            } else {
                could_not_check
            },
        };
    }
    Look {
        file,
        saw: Saw::Nothing,
        says: could_not_check,
    }
}

/// How many bytes of diff one question may carry, for a model with this window.
///
/// Four characters to the token is the same rough figure the budget line in the system
/// prompt uses, and it is called a rough figure there too. A quarter of the window is left
/// for the prompt and the answer, and the whole thing is floored so that a server reporting
/// something tiny does not produce a limit that rejects every file.
pub fn diff_budget(window_tokens: u64) -> usize {
    let for_the_diff = window_tokens.saturating_sub(VERDICT_TOKENS as u64 + 600) * 4;
    (for_the_diff as usize).clamp(2_000, 160_000)
}

/// Marks one task's work.
///
/// Local only, for the reason `code_foreman::plan` gives: the review runs on a model on this
/// machine, and sending the operator's diff to a paid provider to get a sentence back is not
/// a trade to make by default. It is also, today, the only thing possible -- a seat can only
/// name a model the local server has.
pub fn review_task(
    db: &MemoryDb,
    task: &crate::code_tasks::Task,
    since: Option<&str>,
) -> Result<Review, String> {
    let Some(reference) = since.or(task.checkpoint.as_deref()) else {
        return Err(
            "there is no checkpoint for this piece of work, so there is nothing to compare \
             what changed against"
                .to_string(),
        );
    };
    let root = crate::code_workspace::root(db)?;

    let endpoint = crate::llm::remembered_endpoint(db, crate::llm::Provider::Ollama);
    let installed = crate::model_scanner::models_at(&endpoint).unwrap_or_default();
    let earmarked = crate::llm::seats::earmarked(db, crate::llm::seats::Kind::Review);
    let model = earmarked.trim().to_string();
    if model.is_empty() {
        return Err(
            "No model is earmarked for reviewing a change yet. Choose one under The Brain, in \
             Which model does which job, and work will be marked when it finishes."
                .to_string(),
        );
    }
    if !installed.iter().any(|name| name == &model) {
        return Err(format!(
            "{model} is earmarked for reviewing a change, but the model server does not have \
             it. Install it, or choose another under The Brain."
        ));
    }

    let done_when = done_condition(task);
    let window = crate::llm::providers::ollama_capability(&endpoint, &model)
        .and_then(|capability| capability.window_tokens)
        .unwrap_or(crate::fit::CTX_FLOOR as u64);
    let budget = diff_budget(window);

    let files = crate::code_checkpoint::changed_files(&root, reference)?;
    if files.is_empty() {
        return Ok(Review {
            model,
            since: reference.to_string(),
            done_when,
            looked: Vec::new(),
        });
    }

    let loaded = crate::llm::providers::loaded_models(crate::llm::Provider::Ollama, &endpoint);
    let pace = if loaded.iter().any(|held| held.trim() == model.trim()) {
        crate::llm::providers::Pace::Warm
    } else {
        crate::llm::providers::Pace::Loading
    };

    let mut looked = Vec::new();
    for file in files.iter().take(MAX_FILES) {
        let diff = match crate::code_checkpoint::diff_of(&root, reference, file) {
            Ok(diff) => diff,
            Err(why) => {
                looked.push(Look {
                    file: file.clone(),
                    saw: Saw::NotChecked,
                    says: format!("what changed here could not be read: {why}"),
                });
                continue;
            }
        };
        if diff.trim().is_empty() {
            continue;
        }
        if diff.len() > budget {
            looked.push(Look {
                file: file.clone(),
                saw: Saw::NotChecked,
                says: format!(
                    "the change here is {} bytes and {model} has room for about {budget} in \
                     one question, so it was not looked at rather than half looked at",
                    diff.len()
                ),
            });
            continue;
        }
        let judged = crate::llm::providers::judge(
            crate::llm::Provider::Ollama,
            &endpoint,
            &model,
            crate::llm::providers::Ask {
                system_prompt: system_prompt(),
                question: &question(&done_when, file, &diff),
                schema: &schema(),
                budget: VERDICT_TOKENS,
                pace,
            },
        );
        looked.push(match judged {
            Ok(judged) => read_verdict(file, &judged.answer),
            Err(why) => Look {
                file: file.clone(),
                saw: Saw::NotChecked,
                says: format!("{model} could not answer about this file: {why}"),
            },
        });
    }
    for file in files.iter().skip(MAX_FILES) {
        looked.push(Look {
            file: file.clone(),
            saw: Saw::NotChecked,
            says: format!("more than {MAX_FILES} files changed, so this one was not reached"),
        });
    }

    Ok(Review {
        model,
        since: reference.to_string(),
        done_when,
        looked,
    })
}

/// The condition to mark against: the "Done when:" line the foreman wrote into the brief.
///
/// Read back out of the brief rather than stored a second time on the task. `Brief::text`
/// composes that line and `mint` stores the composed string, so the brief on the task is
/// where the condition is -- and a task whose brief the operator has since edited should be
/// marked against what it says now, not against what a planner once said.
pub fn done_condition(task: &crate::code_tasks::Task) -> String {
    let Some(brief) = task.brief.as_deref() else {
        return String::new();
    };
    for line in brief.lines() {
        if let Some(rest) = line.trim().strip_prefix("Done when:") {
            return rest.trim().to_string();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> MemoryDb {
        let path = std::env::temp_dir().join(format!(
            "aether1_code_review_{}_{:?}.db",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(&path).expect("open test db")
    }

    fn task_with(brief: Option<&str>) -> crate::code_tasks::Task {
        let db = db();
        let task = crate::code_tasks::create(&db, "A piece of work").expect("create");
        match brief {
            Some(brief) => crate::code_tasks::set_brief(&db, &task.id, Some(brief)).expect("brief"),
            None => task,
        }
    }

    #[test]
    fn the_done_condition_is_read_back_out_of_the_brief() {
        let task = task_with(Some("Do the thing.\n\nDone when: the tests pass."));
        assert_eq!(done_condition(&task), "the tests pass.");
    }

    #[test]
    fn a_brief_without_a_condition_gives_an_empty_one_rather_than_a_guess() {
        assert_eq!(done_condition(&task_with(Some("Do the thing."))), "");
        assert_eq!(done_condition(&task_with(None)), "");
    }

    #[test]
    fn a_named_gap_is_a_gap() {
        let look = read_verdict(
            "src/a.rs",
            &json!({"done": false, "gap": "the new branch never calls save()", "could_not_check": ""}),
        );
        assert_eq!(look.saw, Saw::Gap);
        assert_eq!(look.says, "the new branch never calls save()");
    }

    #[test]
    fn not_done_naming_nothing_is_not_a_gap() {
        let look = read_verdict(
            "src/a.rs",
            &json!({"done": false, "gap": "   ", "could_not_check": ""}),
        );
        assert_eq!(
            look.saw,
            Saw::NotChecked,
            "a verdict with nothing to act on must not send the work round again"
        );
        assert!(look.says.contains("named nothing"));
    }

    #[test]
    fn not_done_with_only_something_it_could_not_check_keeps_that_reason() {
        let look = read_verdict(
            "src/a.rs",
            &json!({"done": false, "gap": "", "could_not_check": "whether the tests pass"}),
        );
        assert_eq!(look.saw, Saw::NotChecked);
        assert_eq!(look.says, "whether the tests pass");
    }

    #[test]
    fn a_missing_verdict_is_never_read_as_a_pass() {
        let look = read_verdict("src/a.rs", &json!({"gap": "", "could_not_check": ""}));
        assert_eq!(look.saw, Saw::NotChecked);
    }

    #[test]
    fn a_clean_file_still_carries_what_was_not_covered() {
        let look = read_verdict(
            "src/a.rs",
            &json!({"done": true, "gap": "", "could_not_check": "the other half of the change"}),
        );
        assert_eq!(look.saw, Saw::Nothing);
        assert_eq!(look.says, "the other half of the change");
    }

    fn review_of(looked: Vec<Look>) -> Review {
        Review {
            model: "qwen2.5-coder:14b".to_string(),
            since: "refs/aether1/checkpoints/000000000001".to_string(),
            done_when: "the tests pass".to_string(),
            looked,
        }
    }

    fn look(file: &str, saw: Saw) -> Look {
        Look {
            file: file.to_string(),
            saw,
            says: "something".to_string(),
        }
    }

    #[test]
    fn a_review_that_read_nothing_is_not_clean() {
        let review = review_of(vec![look("a.rs", Saw::NotChecked)]);
        assert!(!review.clean());
        assert!(!review.checked_anything());
        assert!(review.line().contains("nothing could be checked"));
    }

    #[test]
    fn an_empty_review_is_not_clean_either() {
        let review = review_of(Vec::new());
        assert!(!review.clean());
        // And it says what actually happened. A run that changed nothing and a reviewer
        // that could read nothing are different failures and must not share a sentence.
        assert!(
            review.line().contains("nothing changed"),
            "{}",
            review.line()
        );
    }

    #[test]
    fn a_review_with_nothing_found_is_clean_and_sends_nothing_back() {
        let review = review_of(vec![look("a.rs", Saw::Nothing)]);
        assert!(review.clean());
        assert_eq!(review.for_the_worker(), None);
        assert!(review.line().contains("nothing to fix"));
    }

    #[test]
    fn what_goes_back_to_the_worker_carries_the_condition_with_the_gaps() {
        let review = review_of(vec![look("a.rs", Saw::Gap), look("b.rs", Saw::Nothing)]);
        let back = review.for_the_worker().expect("a gap goes back");
        assert!(back.contains("a.rs"));
        assert!(!back.contains("b.rs"), "only the gaps go back");
        assert!(
            !back.contains("the tests pass"),
            "the condition is already at the end of the brief this is sent after"
        );
        assert!(review.line().starts_with("1 thing to fix"));
    }

    #[test]
    fn files_that_could_not_be_checked_are_counted_on_the_line() {
        let review = review_of(vec![
            look("a.rs", Saw::Nothing),
            look("b.rs", Saw::NotChecked),
        ]);
        assert!(review.clean(), "one unread file does not fail the work");
        assert!(review.line().contains("1 not checked"));
    }

    #[test]
    fn the_budget_for_a_diff_is_bounded_at_both_ends() {
        assert_eq!(
            diff_budget(0),
            2_000,
            "a tiny window still allows a small file"
        );
        assert!(diff_budget(16_384) > 50_000);
        assert_eq!(diff_budget(1_000_000), 160_000, "and it does not run away");
    }

    #[test]
    fn rounds_fall_back_to_the_default_and_are_capped() {
        let db = db();
        assert_eq!(rounds(&db), DEFAULT_ROUNDS);
        let set = |value: serde_json::Value| db.set_setting(ROUNDS_SETTING, &value).expect("set");
        set(json!(0));
        assert_eq!(
            rounds(&db),
            0,
            "zero is a real answer: marked, never sent back"
        );
        set(json!(99));
        assert_eq!(rounds(&db), MAX_ROUNDS);
        set(json!("not a number"));
        assert_eq!(rounds(&db), DEFAULT_ROUNDS);
    }
}

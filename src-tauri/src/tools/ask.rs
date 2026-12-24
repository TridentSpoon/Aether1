// A question put to the operator, and the one place its answer is checked.
//
// Trident, 2026-12-09: "If it isn't known ask the question! and/or provide a weblink."
//
// Until now the only thing the companion could put in front of the operator mid-turn was a
// yes/no card. Everything else she needed from them -- which of two notes, what to call a
// room, which file -- cost her the whole turn: she had to stop, say it in prose, and start
// over with the tool call lost. That is the cheapest moment to guess instead, and a rule
// that says "ask" with nowhere to ask from is a rule that gets broken.
//
// LangGraph's `interrupt(value, response_schema=...)` is the shape worth having: the pause
// carries a description of the answer it wants, and an answer that doesn't fit saves nothing,
// so the question can be answered again. Here that is a question with an optional list of
// options. With options the answer must be one of them; without, it is free text, bounded.
//
// **It rides the machinery approvals already have, on purpose.** A question is a proposal:
// written to the database before anything else (so it survives a restart, which was driven
// for approval cards), shown as a card, expired after fifteen minutes, and answered by a
// route that checks who is asking. The answer becomes the proposal's *result*, and
// `resume_after_action` hands it back to the model as a tool result exactly as it does for
// an approved action. Nothing here pauses a thread.
//
// **`call` can never produce an answer.** If some path ran this tool as though it were any
// other, the only honest outcome is a visible failure -- the model must not be handed text
// that looks like the operator's words and is not.

use serde_json::{json, Value};

use super::{Outcome, Tool, ToolContext};

pub const NAME: &str = "ask_operator";

const MAX_QUESTION: usize = 300;
const MAX_OPTIONS: usize = 6;
const MAX_OPTION: usize = 80;
const MAX_ANSWER: usize = 500;

pub struct AskOperator;

impl Tool for AskOperator {
    fn name(&self) -> &'static str {
        NAME
    }

    fn description(&self) -> &'static str {
        "Ask the operator a question only they can answer, instead of guessing -- which of two notes, what to call something, which file. Give the question and, if the answer is one of a few, the options. Their answer comes back to you; never answer for them. Requires their reply."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "question": {
                    "type": "string",
                    "description": "One short question, in plain words."
                },
                "options": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Up to six short answers to pick from. Leave out for a free-text answer."
                }
            },
            "required": ["question"]
        })
    }

    // Always put to the operator: this is the one tool whose whole job is a person.
    fn mutating(&self) -> bool {
        true
    }

    // "Stop asking me questions" is not a promise this app can keep or should offer: the
    // answer is the point, and there is nothing to pre-approve about it.
    fn always_allowable(&self) -> bool {
        false
    }

    fn check(&self, args: &Value, _ctx: &ToolContext) -> Result<(), String> {
        // A card that carries a continuation is one the application wrote, for a connector's
        // question. A model that could attach one could have its own words run as the
        // operator's answer to a connector.
        if args.get("continuation").is_some() {
            return Err("a question cannot carry a continuation".to_string());
        }
        let question = args
            .get("question")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if question.is_empty() {
            return Err("the question is empty".to_string());
        }
        if question.chars().count() > MAX_QUESTION {
            return Err(format!(
                "the question is too long ({MAX_QUESTION} characters at most) -- ask it shorter"
            ));
        }
        let options = options_of(args)?;
        if options.len() > MAX_OPTIONS {
            return Err(format!("at most {MAX_OPTIONS} options"));
        }
        if let Some(long) = options.iter().find(|o| o.chars().count() > MAX_OPTION) {
            return Err(format!(
                "an option is too long ({MAX_OPTION} characters at most): {long:?}"
            ));
        }
        Ok(())
    }

    fn preview(&self, args: &Value) -> String {
        let question = args
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or("?")
            .trim();
        match options_of(args) {
            Ok(options) if !options.is_empty() => {
                format!("Ask: {question} [{}]", options.join(" / "))
            }
            _ => format!("Ask: {question}"),
        }
    }

    fn proposed_reply(&self, id: i64, args: &Value) -> Option<String> {
        Some(format!(
            "ASKED (id {id}): {} is on the operator's screen, waiting for their reply. Do not \
             guess the answer or carry on as if you had it. Say in one short sentence that you \
             have asked, then stop -- their answer will come back to you.",
            self.preview(args)
        ))
    }

    fn call(&self, _args: &Value, _ctx: &ToolContext) -> Result<Outcome, String> {
        Err("a question is answered by the operator, never by running it".to_string())
    }
}

fn options_of(args: &Value) -> Result<Vec<String>, String> {
    match args.get("options") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "every option must be a non-empty string".to_string())
            })
            .collect(),
        Some(_) => Err("options must be a list of strings".to_string()),
    }
}

/// Whether `answer` is an acceptable reply to the question `args` describes, and the text
/// to record if it is.
///
/// With options, the answer has to be one of them -- matched ignoring case and surrounding
/// space, and recorded as the option as the model wrote it, so what comes back is something
/// the model offered rather than whatever a client sent. Without, it is free text, trimmed
/// and bounded. An answer that fails here is refused and *nothing is saved*: the question
/// stays open and can be answered again.
pub fn check_answer(args: &Value, answer: &str) -> Result<String, String> {
    let answer = answer.trim();
    if answer.is_empty() {
        return Err("an answer cannot be empty".to_string());
    }
    let options = options_of(args)?;
    if options.is_empty() {
        if answer.chars().count() > MAX_ANSWER {
            return Err(format!(
                "the answer is too long ({MAX_ANSWER} characters at most)"
            ));
        }
        return Ok(answer.to_string());
    }
    options
        .iter()
        .find(|o| o.eq_ignore_ascii_case(answer))
        .cloned()
        .ok_or_else(|| format!("the answer has to be one of: {}", options.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_to_a_choice_must_be_one_of_the_options() {
        let args =
            json!({"question": "Which Rachel?", "options": ["Rachel Green", "Rachel Berry"]});
        assert_eq!(
            check_answer(&args, "  rachel berry ").unwrap(),
            "Rachel Berry",
            "matched ignoring case and space, recorded as the model wrote it"
        );
        let refused = check_answer(&args, "Monica").unwrap_err();
        assert!(refused.contains("Rachel Green"), "{refused}");
    }

    #[test]
    fn a_free_text_answer_is_trimmed_and_bounded() {
        let args = json!({"question": "What should I call this room?"});
        assert_eq!(check_answer(&args, "  the den ").unwrap(), "the den");
        assert!(check_answer(&args, "   ").is_err());
        assert!(check_answer(&args, &"x".repeat(MAX_ANSWER + 1)).is_err());
    }

    #[test]
    fn a_badly_formed_question_is_refused_before_anyone_is_asked() {
        let dir = std::env::temp_dir().join(format!("ask-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::llm::MemoryDb::open(dir.join("memory.db")).unwrap();
        let cx = ToolContext::new(&db);
        let tool = AskOperator;
        assert!(tool.check(&json!({"question": "  "}), &cx).is_err());
        assert!(tool
            .check(&json!({"question": "q", "options": "not a list"}), &cx)
            .is_err());
        assert!(tool
            .check(&json!({"question": "q", "options": ["a", ""]}), &cx)
            .is_err());
        assert!(tool
            .check(
                &json!({"question": "q", "options": ["1","2","3","4","5","6","7"]}),
                &cx
            )
            .is_err());
        assert!(tool
            .check(&json!({"question": "x".repeat(MAX_QUESTION + 1)}), &cx)
            .is_err());
        assert!(tool
            .check(&json!({"question": "Which?", "options": ["a", "b"]}), &cx)
            .is_ok());
    }

    #[test]
    fn running_the_tool_can_never_produce_an_answer() {
        let db = crate::llm::MemoryDb::open(
            std::env::temp_dir().join(format!("aether1_ask_call_{}.db", std::process::id())),
        )
        .unwrap();
        let ctx = ToolContext::new(&db);
        assert!(AskOperator.call(&json!({"question": "q"}), &ctx).is_err());
    }

    /// A connector's question carries the call to run again with the answer. If the model
    /// could attach one, its own words would be run as the operator's.
    #[test]
    fn the_model_cannot_attach_a_continuation_to_a_question() {
        let dir = std::env::temp_dir().join(format!("ask-cont-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::llm::MemoryDb::open(dir.join("memory.db")).unwrap();
        let cx = ToolContext::new(&db);
        assert!(AskOperator
            .check(
                &json!({"question": "q", "continuation": {"connector": "x"}}),
                &cx
            )
            .is_err());
    }

    #[test]
    fn it_cannot_be_pre_approved_and_is_always_put_to_the_operator() {
        assert!(AskOperator.mutating());
        assert!(!AskOperator.always_allowable());
    }
}

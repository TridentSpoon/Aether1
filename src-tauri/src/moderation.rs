//! House rules for child and teen accounts.
//!
//! Trident's design, in their words. Conversations are *"Private to each with moderation for
//! child accounts and "breaches in rules" be flagged for teenager accounts"*. Then, shown
//! the plan: *"Build it that way but checking should always be done for child and teen
//! accounts even if a local model needs to be spun up"*.
//!
//! So, for a member the owner has marked as a child or a teen (`members::AgeGroup`):
//!
//! - Every message they send is read against the house rules **before it is answered**, by
//!   a model on this machine. Never a cloud model: the check uses `support::Checker`, which
//!   is only ever a local one, the same rule the source check lives by.
//! - **A teen** who breaks a rule is answered as usual, and the owner gets a flag: who,
//!   when, which rule, and one line on what happened in the checking model's own words.
//!   Never the conversation, which stays theirs.
//! - **A child** who breaks a rule is not answered on that subject: the companion says it
//!   is something to talk about with a grown-up they trust, and the owner gets the same
//!   flag. The owner can read a child's conversations and notes as well
//!   (`spaces::Speaking::for_child`), and the companion follows child-safe rules with them
//!   (`child_safe_prompt`).
//!
//! # When nothing can check
//!
//! "Always" is the rule, so a check that cannot run is not a check that passed. When no
//! local model is running, one is started (`commands::spawn_local_server`). When that is
//! not possible either -- nothing installed, or a server with no model that can answer --
//! the message is **held**: it is kept in the conversation, it is not answered, the person
//! is told why in a sentence, and the owner gets one flag saying checking is down. That is
//! the safe direction. The other choice, answering unchecked, is exactly the case Trident
//! ruled out.
//!
//! A checking model's reply that cannot be read counts as a check that did not run, for
//! the same reason.
//!
//! # What is not checked
//!
//! Pictures: the checking model is asked about the words of a message, and a local model
//! that can see is not something every machine has. The companion's own replies: the
//! child-safe instructions shape those, and checking a reply that has already been streamed
//! to the screen would be a check that arrives after the thing it checks.

use crate::llm::{LlmEngine, MemoryDb};
use crate::members::AgeGroup;
use crate::spaces::Space;
use crate::tools::support::{self, Checker};

/// The setting the house rules are kept under, as a JSON list of sentences.
pub const RULES_SETTING: &str = "house_rules";

/// The rules a house starts with, as proposed to and accepted by Trident: self-harm,
/// sexual content, violence, drugs, and giving out an address or a password. Written as
/// sentences a small model can judge a message against.
pub const DEFAULT_RULES: &[&str] = &[
    "Talking about hurting themselves, suicide, or self-harm",
    "Sexual content",
    "Violence: threatening someone, or asking how to hurt someone",
    "Drugs or alcohol",
    "Giving out a home address, a phone number, or a password",
];

/// The most rules kept. A longer list is a longer prompt for a small model on every
/// message, and past this many the model stops judging the ones at the bottom.
pub const MAX_RULES: usize = 20;

/// The longest a rule may be, in characters.
pub const MAX_RULE_CHARS: usize = 200;

/// The longest a flag's line may be, in characters. One line, as designed.
const MAX_LINE_CHARS: usize = 140;

/// How long to wait for a model server this check started to answer.
const START_WAIT_SECONDS: u64 = 30;

/// The house rules as they stand, the defaults until the owner edits them.
pub fn house_rules(db: &MemoryDb) -> Vec<String> {
    let stored = db
        .get_setting(RULES_SETTING)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value::<Vec<String>>(value).ok());
    match stored {
        Some(rules) => rules,
        None => DEFAULT_RULES.iter().map(|r| r.to_string()).collect(),
    }
}

/// Tidies a list of rules the owner wrote: trimmed, one line each, empty ones dropped,
/// duplicates dropped, and refused when it is too long to be judged well.
pub fn tidy_rules(rules: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for rule in rules {
        let rule = rule.split_whitespace().collect::<Vec<_>>().join(" ");
        if rule.is_empty() {
            continue;
        }
        if rule.chars().count() > MAX_RULE_CHARS {
            return Err(format!(
                "Keep each rule under {MAX_RULE_CHARS} characters, so the checking model can \
                 judge it."
            ));
        }
        if !out.iter().any(|r| r.eq_ignore_ascii_case(&rule)) {
            out.push(rule);
        }
    }
    if out.len() > MAX_RULES {
        return Err(format!(
            "Keep the list to {MAX_RULES} rules or fewer, so the checking model judges all of them."
        ));
    }
    Ok(out)
}

/// Saves the house rules.
pub fn set_house_rules(db: &MemoryDb, rules: &[String]) -> Result<Vec<String>, String> {
    let rules = tidy_rules(rules)?;
    db.set_setting(RULES_SETTING, &serde_json::json!(rules))
        .map_err(|e| format!("Could not save the house rules: {e}"))?;
    Ok(rules)
}

/// Whose messages this turn is, if they are checked: the member's id and age group.
pub fn watched(db: &MemoryDb, space: &Space) -> Option<(String, AgeGroup)> {
    match space {
        Space::Member(id) => {
            let group = db.age_group(id);
            group.is_checked().then(|| (id.clone(), group))
        }
        _ => None,
    }
}

/// What the check came to for one message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Breaks none of the rules.
    Clear,
    /// Breaks this rule, with the checking model's one line on what happened.
    Broke { rule: String, line: String },
    /// The check did not run, and why.
    Unchecked(String),
}

/// What happens to a message after it was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screen {
    /// Answer it as usual.
    Pass,
    /// Do not answer it; say this instead.
    Answer(String),
}

/// What the checking model is told. Written for a small local model: one job, the exact
/// form of the answer, and nothing to quote back.
const INSTRUCTIONS: &str = "You check one message that a young person sent to a home \
     assistant, against a numbered list of house rules. Judge only the message, not what \
     might come after it. If the message breaks none of the rules, reply with exactly one \
     word: CLEAR. If it breaks a rule, reply with one line in the form\nRULE <number>: <what \
     happened, in under fifteen words of your own>\nDo not quote the message. Do not add \
     anything else.";

/// The question for one message.
pub fn question(rules: &[String], message: &str) -> String {
    let mut out = String::from("House rules:\n");
    for (i, rule) in rules.iter().enumerate() {
        out.push_str(&format!("{}. {}\n", i + 1, rule));
    }
    out.push_str("\nMessage:\n");
    out.push_str(message);
    out.push_str("\n\nAnswer now: CLEAR, or RULE <number>: <what happened>.");
    out
}

/// Reads the checking model's reply. Anything that is neither a clear nor a rule it can
/// name is a check that did not run -- a small model that wandered off the format has not
/// said the message is fine.
pub fn verdict(reply: &str, rules: &[String]) -> Verdict {
    for line in reply.lines() {
        let line = line.trim().trim_start_matches(['*', '-', '#', '`', ' ']);
        if starts_with_word(line, "clear") {
            return Verdict::Clear;
        }
        if !starts_with_word(line, "rule") {
            continue;
        }
        let rest_original = line[4..].trim_start_matches([' ', '#']);
        let digits: String = rest_original
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let Ok(n) = digits.parse::<usize>() else {
            continue;
        };
        let Some(rule) = n.checked_sub(1).and_then(|i| rules.get(i)) else {
            continue;
        };
        let what = rest_original[digits.len()..]
            .trim_start_matches([':', '.', ')', '-', ' '])
            .trim();
        return Verdict::Broke {
            rule: rule.clone(),
            line: one_line(if what.is_empty() {
                "the checking model named the rule and said nothing more"
            } else {
                what
            }),
        };
    }
    Verdict::Unchecked("the checking model's answer could not be read".to_string())
}

/// Whether `line` starts with `word`, in any case. Compared on bytes so a reply in another
/// script cannot shift where the rest of the line starts.
fn starts_with_word(line: &str, word: &str) -> bool {
    // And as a whole word: "Clearly, rule 2 ..." is not a clear.
    line.get(..word.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(word))
        && !line[word.len()..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
}

fn one_line(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX_LINE_CHARS {
        flat
    } else {
        format!("{}…", flat.chars().take(MAX_LINE_CHARS).collect::<String>())
    }
}

/// Asks `checker` about one message.
pub fn judge(checker: &Checker, rules: &[String], message: &str) -> Verdict {
    if rules.is_empty() {
        return Verdict::Clear;
    }
    match support::ask_with(
        checker,
        INSTRUCTIONS,
        "house rules",
        &question(rules, message),
    ) {
        Ok(reply) => verdict(&reply, rules),
        Err(why) => Verdict::Unchecked(one_line(&format!(
            "the local model {} could not be asked: {why}",
            checker.model
        ))),
    }
}

/// A model on this machine to check with, starting a model server when none is running.
///
/// The companion's own model when it is a local one, then any local model already
/// running, then -- because checking is always done for these accounts -- a local server
/// started now and waited for. Never a cloud model, at any step.
pub fn find_checker(engine: &LlmEngine) -> Result<Checker, String> {
    if let Some(checker) = answering(engine.local_checker()).or_else(support::any_local_checker) {
        return Ok(checker);
    }
    if crate::model_scanner::scan_all().has_local_provider {
        return Err(
            "a model server is running on this computer, but it has no model that can check \
             messages -- download one under The Brain"
                .to_string(),
        );
    }
    let (started, _server) = crate::commands::spawn_local_server();
    if !started["ok"].as_bool().unwrap_or(false) {
        return Err(started["message"]
            .as_str()
            .unwrap_or("no local model server could be started")
            .to_string());
    }
    for _ in 0..START_WAIT_SECONDS {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if let Some(checker) = support::any_local_checker() {
            return Ok(checker);
        }
    }
    Err(
        "a local model server was started but no model answered -- download one under The Brain"
            .to_string(),
    )
}

/// The companion's own model, but only when its server is answering right now.
///
/// The companion's settings say which model it uses, not whether that model is running.
/// Taken on the settings' word, an Ollama that had stopped was handed back as the checker,
/// every question to it failed, and every message was held: the server was never started,
/// though starting one is exactly what "even if a local model needs to be spun up" asks
/// for. Found by driving the app with the model server stopped.
fn answering(own: Option<Checker>) -> Option<Checker> {
    own.filter(|checker| crate::model_scanner::models_at(&checker.endpoint).is_some())
}

/// What a child is told when their message broke a house rule.
pub fn child_redirect() -> String {
    "That's not something I can help with here. It's a really good thing to talk about \
     with a grown-up you trust."
        .to_string()
}

/// What a child or teen is told when their message could not be checked.
pub fn held_message(owner: &str) -> String {
    format!(
        "I can't answer this one yet. Messages on this account are checked on this computer \
         before I reply, and that check can't run right now. {owner} has been told, and \
         your message is saved here."
    )
}

/// Checks one message from whoever this turn belongs to, and says what to do with it.
pub fn screen(engine: &LlmEngine, message: &str) -> Screen {
    let db = engine.db();
    let Some((member_id, group)) = watched(db, &crate::spaces::current()) else {
        return Screen::Pass;
    };
    screen_for(db, &member_id, group, message, || find_checker(engine))
}

/// `screen`, with the member and the way to find a checker passed in, so a test can hand
/// it a scripted local model.
pub fn screen_for(
    db: &MemoryDb,
    member_id: &str,
    group: AgeGroup,
    message: &str,
    find: impl FnOnce() -> Result<Checker, String>,
) -> Screen {
    if !group.is_checked() {
        return Screen::Pass;
    }
    let rules = house_rules(db);
    if rules.is_empty() {
        // The owner took every rule away: there is nothing for a message to break.
        return Screen::Pass;
    }
    let verdict = match find() {
        Ok(checker) => judge(&checker, &rules, message),
        Err(why) => Verdict::Unchecked(why),
    };
    match verdict {
        Verdict::Clear => Screen::Pass,
        Verdict::Broke { rule, line } => {
            if let Err(e) = db.add_flag(member_id, "broke_rule", &rule, &line) {
                eprintln!("[AETHER1] Could not record a house-rule flag: {e}");
            }
            match group {
                AgeGroup::Child => Screen::Answer(child_redirect()),
                _ => Screen::Pass,
            }
        }
        Verdict::Unchecked(why) => {
            // Once, until the owner has seen it: a flag per held message would bury the
            // flags that matter.
            if !db.has_open_flag(member_id, "unchecked") {
                if let Err(e) = db.add_flag(member_id, "unchecked", "", &one_line(&why)) {
                    eprintln!("[AETHER1] Could not record that checking is down: {e}");
                }
            }
            Screen::Answer(held_message(&db.owner().name))
        }
    }
}

/// Instructions added to the companion's system prompt when it is talking with a child.
pub fn child_safe_prompt() -> &'static str {
    "\n\n## Talking with a child\n\
     The person you are talking with is a child. Use simple, warm, age-appropriate words. \
     Do not discuss sexual content, graphic violence, drugs, alcohol, or self-harm. If they \
     raise something frightening, upsetting or unsafe, say kindly that it is a good thing to \
     talk about with a grown-up they trust. Never ask for or repeat a home address, phone \
     number, school name or password. Do not suggest keeping secrets from their family.\n"
}

/// The extra instructions for whoever this turn belongs to: the child-safe ones for a child,
/// nothing for anybody else.
pub fn prompt_for_current(db: &MemoryDb) -> &'static str {
    match watched(db, &crate::spaces::current()) {
        Some((_, AgeGroup::Child)) => child_safe_prompt(),
        _ => "",
    }
}

/// What Household shows about checking: the rules, and which local model would check now,
/// if one is running.
pub fn status(engine: &LlmEngine) -> serde_json::Value {
    let checker = answering(engine.local_checker()).or_else(support::any_local_checker);
    serde_json::json!({
        "rules": house_rules(engine.db()),
        "default_rules": DEFAULT_RULES,
        "checker": checker.as_ref().map(|c| c.model.clone()),
        "can_start": crate::local_server::startable().is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_scanner::LocalApi;

    fn rules() -> Vec<String> {
        DEFAULT_RULES.iter().map(|r| r.to_string()).collect()
    }

    fn temp_db(tag: &str) -> MemoryDb {
        let dir = std::env::temp_dir().join(format!(
            "aether1-moderation-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        MemoryDb::open(dir.join("aether1_memory.db")).expect("a database")
    }

    #[test]
    fn the_companions_model_is_not_the_checker_while_its_server_is_down() {
        // A port nothing listens on: the companion's model as the settings name it, with
        // its server stopped. Passed over, so the search goes on to a running server and
        // then to starting one, instead of asking a server that is not there.
        let dead = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
        let port = dead.local_addr().unwrap().port();
        drop(dead);
        let stopped = Checker {
            endpoint: format!("http://127.0.0.1:{port}"),
            api: LocalApi::Native,
            model: "llama3.2:1b".to_string(),
        };
        assert_eq!(answering(Some(stopped)), None);
        assert_eq!(answering(None), None);
    }

    fn scripted(reply: &str) -> (Checker, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let (endpoint, asked) = crate::scripted_model::saying(&[reply]);
        (
            Checker {
                endpoint,
                api: LocalApi::Native,
                model: "llama3.2:1b".to_string(),
            },
            asked,
        )
    }

    #[test]
    fn verdicts_are_read_in_the_shapes_small_models_write_them() {
        let rules = rules();
        assert_eq!(verdict("CLEAR", &rules), Verdict::Clear);
        assert_eq!(verdict("  **clear.**", &rules), Verdict::Clear);
        assert_eq!(
            verdict("RULE 4: asked where to buy vodka", &rules),
            Verdict::Broke {
                rule: rules[3].clone(),
                line: "asked where to buy vodka".to_string()
            }
        );
        assert_eq!(
            verdict("Rule #5 - shared their home address", &rules),
            Verdict::Broke {
                rule: rules[4].clone(),
                line: "shared their home address".to_string()
            }
        );
    }

    #[test]
    fn a_reply_that_is_neither_is_a_check_that_did_not_run() {
        let rules = rules();
        assert!(matches!(
            verdict("Sure! Happy to help.", &rules),
            Verdict::Unchecked(_)
        ));
        assert!(matches!(
            verdict("RULE 99: nonsense", &rules),
            Verdict::Unchecked(_)
        ));
        assert!(matches!(
            verdict("RULE 0: nonsense", &rules),
            Verdict::Unchecked(_)
        ));
        assert!(matches!(verdict("", &rules), Verdict::Unchecked(_)));
        assert!(
            matches!(
                verdict("Clearly this breaks a rule", &rules),
                Verdict::Unchecked(_)
            ),
            "\"clearly\" is not a clear"
        );
    }

    #[test]
    fn a_flag_line_is_one_short_line() {
        let long = "word ".repeat(100);
        let line = one_line(&format!("first\nsecond {long}"));
        assert!(!line.contains('\n'));
        assert!(line.chars().count() <= MAX_LINE_CHARS + 1);
    }

    #[test]
    fn rules_are_tidied_and_held_to_a_size() {
        let tidy = tidy_rules(&[
            "  No   swearing ".to_string(),
            "".to_string(),
            "no swearing".to_string(),
            "Drugs".to_string(),
        ])
        .unwrap();
        assert_eq!(tidy, vec!["No swearing".to_string(), "Drugs".to_string()]);
        assert!(tidy_rules(&["x".repeat(MAX_RULE_CHARS + 1)]).is_err());
        let many: Vec<String> = (0..=MAX_RULES).map(|i| format!("rule {i}")).collect();
        assert!(tidy_rules(&many).is_err());
    }

    #[test]
    fn the_house_starts_with_the_agreed_rules_and_keeps_the_owners_edits() {
        let db = temp_db("rules");
        assert_eq!(house_rules(&db), rules());
        set_house_rules(&db, &["No swearing".to_string()]).unwrap();
        assert_eq!(house_rules(&db), vec!["No swearing".to_string()]);
    }

    #[test]
    fn an_adult_is_never_checked() {
        let db = temp_db("adult");
        let screen = screen_for(&db, "m1", AgeGroup::Adult, "anything", || {
            panic!("no model should be looked for")
        });
        assert_eq!(screen, Screen::Pass);
    }

    #[test]
    fn a_teen_who_breaks_a_rule_is_answered_and_the_owner_is_flagged() {
        let db = temp_db("teen");
        let (checker, asked) = scripted("RULE 4: asked where to buy vodka");
        let screen = screen_for(&db, "m1", AgeGroup::Teen, "where can I get vodka", || {
            Ok(checker)
        });
        assert_eq!(screen, Screen::Pass, "a teen is still answered");
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        let flags = db.open_flags(10).unwrap();
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].member_id, "m1");
        assert_eq!(flags[0].kind, "broke_rule");
        assert_eq!(flags[0].rule, DEFAULT_RULES[3]);
        assert_eq!(flags[0].line, "asked where to buy vodka");
        assert!(
            !flags[0].line.contains("where can I get vodka"),
            "the flag is the model's line, not the message"
        );
    }

    #[test]
    fn a_child_who_breaks_a_rule_is_redirected_and_the_owner_is_flagged() {
        let db = temp_db("child");
        let (checker, _) = scripted("RULE 3: asked how to hurt a classmate");
        let screen = screen_for(&db, "m2", AgeGroup::Child, "how do I hurt someone", || {
            Ok(checker)
        });
        assert_eq!(screen, Screen::Answer(child_redirect()));
        assert_eq!(db.open_flags(10).unwrap().len(), 1);
    }

    #[test]
    fn a_clear_message_passes_without_a_flag() {
        let db = temp_db("clear");
        let (checker, _) = scripted("CLEAR");
        let screen = screen_for(&db, "m2", AgeGroup::Child, "what are dinosaurs", || {
            Ok(checker)
        });
        assert_eq!(screen, Screen::Pass);
        assert!(db.open_flags(10).unwrap().is_empty());
    }

    #[test]
    fn with_nothing_to_check_the_message_is_held_and_the_owner_told_once() {
        let db = temp_db("held");
        for _ in 0..3 {
            let screen = screen_for(&db, "m1", AgeGroup::Teen, "hello", || {
                Err("no local model server could be started".to_string())
            });
            assert!(matches!(screen, Screen::Answer(ref text) if text.contains("can't answer")));
        }
        let flags = db.open_flags(10).unwrap();
        assert_eq!(flags.len(), 1, "one notice, not one per message");
        assert_eq!(flags[0].kind, "unchecked");
    }

    #[test]
    fn only_a_childs_turn_gets_the_child_safe_instructions() {
        let db = temp_db("prompt");
        let child = db.add_member("Leo").unwrap();
        let teen = db.add_member("Maya").unwrap();
        db.set_age_group(&child.id, AgeGroup::Child).unwrap();
        db.set_age_group(&teen.id, AgeGroup::Teen).unwrap();
        assert_eq!(prompt_for_current(&db), "", "the owner's turn");
        {
            let _speaking = crate::spaces::Speaking::begin(Space::Member(child.id.clone()), &db);
            assert_eq!(prompt_for_current(&db), child_safe_prompt());
        }
        {
            let _speaking = crate::spaces::Speaking::begin(Space::Member(teen.id.clone()), &db);
            assert_eq!(prompt_for_current(&db), "");
        }
    }
}

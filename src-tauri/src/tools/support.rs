// Whether each cited source actually says what the sentence citing it says.
//
// `sources` makes every answer cite, and takes out what cites nothing real -- a number that
// was never handed out, an address no source gave. What it cannot see is a real number put
// after a sentence its source does not say: "Verstappen won [3]" when result [3] says
// Norris did. That is the operator's rule broken with every marker in place ("I never want
// an answer invented. It must always be cited facts"), and the only way to catch it is to
// read the source against the sentence.
//
// So a second model reads them. The operator's call on which one: "Model calls are fine on
// local models." So the check only ever runs on a model on this machine (or the operator's
// own local server): the companion's own model when it is a local one, the first local
// model found running otherwise, and when there is none the check is skipped and the answer
// says so. It never sends the answer, or what the answer read, to a paid cloud model.
//
// What it does with a "no" is put a line under the answer naming the sentence and the
// source. It does not take the sentence out: a small model judging a long file can be
// wrong, and an answer silently shortened by a model nobody can see is worse than one with
// its doubt written beneath it.

use crate::llm::providers::{self, ChatContext};
use crate::llm::Provider;
use crate::model_scanner::LocalApi;

use super::protocol::trace_of;
use super::sources::{claims_and_skipped, Claim, MAX_CLAIMS};

/// A model on this machine that can be asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checker {
    pub endpoint: String,
    pub api: LocalApi,
    pub model: String,
}

/// The companion's own model, when it is a local one. Anything else -- a cloud provider, a
/// gateway, no model picked -- is not, and the check looks for a local model instead.
///
/// The provider alone does not settle it: Ollama or LM Studio can be pointed at a server
/// somewhere on the internet. So the address has to be local too, by the project's own
/// definition of local (`local_only::is_local_endpoint`: this machine or its own network).
pub fn checker_for(provider: Provider, endpoint: &str, model: &str) -> Option<Checker> {
    let api = match provider {
        Provider::Ollama => LocalApi::Native,
        Provider::LmStudio => LocalApi::OpenAi,
        _ => return None,
    };
    local_checker(endpoint, api, model)
}

/// A checker for `model` at `endpoint`, but only when that address is local. Anything else
/// is `None`, and the caller falls back to a model found running on this machine.
pub fn local_checker(endpoint: &str, api: LocalApi, model: &str) -> Option<Checker> {
    if endpoint.trim().is_empty() || model.trim().is_empty() {
        return None;
    }
    if !crate::local_only::is_local_endpoint(endpoint) {
        return None;
    }
    Some(Checker {
        endpoint: endpoint.to_string(),
        api,
        model: model.to_string(),
    })
}

/// The first local model found running on this machine. An embedding model can be listed
/// by the same server and cannot answer a question, so those are passed over.
pub fn any_local_checker() -> Option<Checker> {
    crate::model_scanner::scan_local_servers()
        .into_iter()
        .find_map(|server| {
            let model = server
                .models
                .iter()
                .find(|m| !m.to_lowercase().contains("embed"))?
                .clone();
            Some(Checker {
                endpoint: server.endpoint,
                api: server.api,
                model,
            })
        })
}

/// What the checking model is told it is doing. Written for a small local model: one job,
/// the exact form of the answer, and what each word means.
const INSTRUCTIONS: &str = "You check whether a source supports a sentence. For each claim \
     you are given a sentence and the source text it cites. Answer YES when the source text \
     states what the sentence says, or something that plainly means the same. Answer NO when \
     the source does not say it, says something different, or says nothing about it. Judge \
     only by the source text given, never by what you know yourself. Reply with one line per \
     claim and nothing else, in the form:\n1: YES\n2: NO";

/// The question, one numbered claim after another.
pub fn question(claims: &[Claim]) -> String {
    let mut out = String::new();
    for (i, claim) in claims.iter().enumerate() {
        out.push_str(&format!("Claim {}\nSentence: {}\n", i + 1, claim.sentence));
        for (n, text) in &claim.cited {
            out.push_str(&format!("Source [{n}]:\n{text}\n"));
        }
        out.push('\n');
    }
    out.push_str(&format!(
        "Answer now: {} line{}, each a claim number, a colon, and YES or NO.",
        claims.len(),
        if claims.len() == 1 { "" } else { "s" }
    ));
    out
}

/// The verdict on each of `count` claims, in order: `Some(true)` supported, `Some(false)`
/// not, `None` when the reply said nothing readable about it. Only the first verdict for a
/// number counts, so a model that changes its mind halfway is held to its first answer.
pub fn verdicts(reply: &str, count: usize) -> Vec<Option<bool>> {
    let mut out = vec![None; count];
    for line in reply.lines() {
        let line = line.trim().trim_start_matches(['*', '-', '#', ' ']);
        let line = line.strip_prefix("Claim").unwrap_or(line).trim_start();
        let digits: String = line.chars().take_while(char::is_ascii_digit).collect();
        let Ok(n) = digits.parse::<usize>() else {
            continue;
        };
        if n == 0 || n > count || out[n - 1].is_some() {
            continue;
        }
        let rest = line[digits.len()..]
            .trim_start_matches([':', '.', ')', '-', ' ', '*'])
            .to_uppercase();
        if rest.starts_with("YES") {
            out[n - 1] = Some(true);
        } else if rest.starts_with("NO") {
            out[n - 1] = Some(false);
        }
    }
    out
}

/// The lines that go under the answer for what the check found. A "no" is named, and so is
/// a claim the model gave no readable verdict on: that sentence was not checked, and an
/// answer that says nothing about it would read as though it had been.
pub fn findings(claims: &[Claim], verdicts: &[Option<bool>], model: &str) -> String {
    let mut out = String::new();
    for (claim, verdict) in claims.iter().zip(verdicts) {
        let numbers: Vec<String> = claim.cited.iter().map(|(n, _)| format!("[{n}]")).collect();
        let what = match verdict {
            Some(true) => continue,
            Some(false) => format!(
                "a check by the local model {model} could not find this in {}",
                numbers.join(", ")
            ),
            None => format!(
                "a check by the local model {model} gave no answer it could read for this, so \
                 it was not checked against {}",
                numbers.join(", ")
            ),
        };
        out.push_str(&trace_of(&format!(
            "{what}: \"{}\" -- read it there before relying on it",
            short(&claim.sentence)
        )));
    }
    out
}

/// The line for cited sentences past the number one check reads, so the answer never looks
/// fully checked when it was not.
fn skipped_line(skipped: usize) -> String {
    if skipped == 0 {
        return String::new();
    }
    trace_of(&format!(
        "{skipped} more cited sentence{} past the first {MAX_CLAIMS} {} not checked against \
         {} sources -- read {} before relying on {}",
        if skipped == 1 { "" } else { "s" },
        if skipped == 1 { "was" } else { "were" },
        if skipped == 1 { "its" } else { "their" },
        if skipped == 1 { "it" } else { "them" },
        if skipped == 1 { "it" } else { "them" },
    ))
}

fn short(sentence: &str) -> String {
    const MAX: usize = 120;
    if sentence.chars().count() <= MAX {
        sentence.to_string()
    } else {
        format!("{}…", sentence.chars().take(MAX).collect::<String>())
    }
}

/// Checks a settled answer against this turn's sources and returns the lines to put under
/// it -- empty when there is nothing to check or nothing was found wanting.
///
/// `find` is asked for a model only when there is something to check, because looking for
/// one means probing the machine's ports.
pub fn check(reply: &str, find: impl FnOnce() -> Option<Checker>) -> String {
    let (claims, skipped) = claims_and_skipped(reply);
    if claims.is_empty() {
        return String::new();
    }
    let Some(checker) = find() else {
        return trace_of(
            "the cited sources were not checked against what each sentence says, because no \
             model is running on this machine to check them",
        );
    };
    match ask(&checker, &question(&claims)) {
        Ok(reply) => {
            findings(&claims, &verdicts(&reply, claims.len()), &checker.model)
                + &skipped_line(skipped)
        }
        Err(why) => trace_of(&format!(
            "the cited sources could not be checked against what each sentence says: {}",
            short(why.trim())
        )),
    }
}

/// One question to the checking model, answered in full before anything is done with it.
fn ask(checker: &Checker, prompt: &str) -> Result<String, String> {
    ask_with(checker, INSTRUCTIONS, "source check", prompt)
}

/// One question to a model on this machine, with its own instructions. Shared with the
/// house-rule check (`moderation`), which has the same rule about where it may ask: only a
/// `Checker`, and a `Checker` is only ever a local model.
pub(crate) fn ask_with(
    checker: &Checker,
    instructions: &str,
    agent_name: &str,
    prompt: &str,
) -> Result<String, String> {
    let ctx = ChatContext {
        system_prompt: instructions,
        history: &[],
        prompt,
        images: &[],
        agent_name,
        tools: &[],
        exchanges: &[],
        reasoning: providers::Reasoning::Off,
    };
    let mut relay = providers::Relay::quiet(false);
    let completion = match checker.api {
        LocalApi::Native => {
            providers::stream_ollama(&checker.endpoint, &checker.model, &ctx, &mut relay)
        }
        LocalApi::OpenAi => providers::stream_openai_compatible(
            Provider::LmStudio,
            &checker.endpoint,
            "",
            &checker.model,
            &ctx,
            &mut relay,
        ),
    }?;
    Ok(completion.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::sources;
    use serde_json::json;

    fn claim(sentence: &str, n: usize, text: &str) -> Claim {
        Claim {
            sentence: sentence.to_string(),
            cited: vec![(n, text.to_string())],
        }
    }

    #[test]
    fn verdicts_are_read_in_the_shapes_small_models_write_them() {
        let reply = "1: YES\n**2.** no\nClaim 3) Yes, it says so\n4 - NO\n";
        assert_eq!(
            verdicts(reply, 5),
            vec![Some(true), Some(false), Some(true), Some(false), None]
        );
    }

    #[test]
    fn a_first_verdict_is_the_one_that_counts() {
        assert_eq!(verdicts("1: NO\n1: YES\n7: NO", 1), vec![Some(false)]);
    }

    #[test]
    fn only_a_no_is_written_under_the_answer() {
        let claims = vec![
            claim("The crate is aether1.", 2, "name = \"aether1\""),
            claim("Its version is 9.0.", 2, "version = \"0.4.2\""),
        ];
        let lines = findings(&claims, &[Some(true), Some(false)], "qwen2.5:7b");
        assert!(lines.contains("Its version is 9.0."), "{lines}");
        assert!(!lines.contains("The crate is aether1."), "{lines}");
        assert!(lines.contains("could not find this in [2]"), "{lines}");
        assert!(lines.contains("qwen2.5:7b"), "{lines}");
    }

    #[test]
    fn a_claim_with_no_readable_verdict_is_said_to_be_unchecked() {
        let claims = vec![
            claim("The crate is aether1.", 2, "name = \"aether1\""),
            claim("Its version is 0.4.2.", 2, "version = \"0.4.2\""),
        ];
        let lines = findings(&claims, &[Some(true), None], "qwen2.5:7b");
        assert!(lines.contains("Its version is 0.4.2."), "{lines}");
        assert!(lines.contains("not checked against [2]"), "{lines}");
        assert!(!lines.contains("The crate is aether1."), "{lines}");
    }

    #[test]
    fn sentences_past_the_cap_are_said_to_be_unchecked() {
        assert_eq!(skipped_line(0), "");
        assert!(skipped_line(1).contains("1 more cited sentence past the first"));
        assert!(skipped_line(3).contains("3 more cited sentences"));
    }

    #[test]
    fn a_local_provider_pointed_off_the_network_is_not_the_checker() {
        for endpoint in [
            "https://models.example.com:1234",
            "http://203.0.113.9:11434",
        ] {
            assert_eq!(checker_for(Provider::LmStudio, endpoint, "m"), None);
            assert_eq!(checker_for(Provider::Ollama, endpoint, "m"), None);
        }
        assert!(checker_for(Provider::LmStudio, "http://localhost:1234/v1", "m").is_some());
        assert!(checker_for(Provider::Ollama, "http://192.168.1.20:11434", "m").is_some());
    }

    #[test]
    fn a_cloud_provider_is_never_the_checker() {
        for provider in [
            Provider::OpenAi,
            Provider::Anthropic,
            Provider::Gemini,
            Provider::Groq,
            Provider::Gateway,
            Provider::Offline,
        ] {
            assert_eq!(checker_for(provider, "https://x", "m"), None);
        }
        assert_eq!(
            checker_for(Provider::Ollama, "http://127.0.0.1:11434", "llama3.1:8b").map(|c| c.api),
            Some(LocalApi::Native)
        );
    }

    fn on_a_turn<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::spawn(move || {
            sources::begin();
            body()
        })
        .join()
        .unwrap()
    }

    fn with_a_file_read() {
        sources::tag_result(
            "read_file",
            &json!({"path": "/home/t/app/Cargo.toml"}),
            "[package]\nname = \"aether1\"\nversion = \"0.4.2\"",
        );
    }

    /// The whole of it, against a local model that says the second sentence is not in its
    /// source: one question asked, one line under the answer.
    #[test]
    fn a_sentence_its_source_does_not_say_is_named_under_the_answer() {
        let (endpoint, asked) = crate::scripted_model::saying(&["1: YES\n2: NO"]);
        let lines = on_a_turn(move || {
            with_a_file_read();
            check(
                "The crate is called aether1 [1]. Its version is 9.0 [1].",
                || {
                    Some(Checker {
                        endpoint,
                        api: LocalApi::Native,
                        model: "llama3.1:8b".to_string(),
                    })
                },
            )
        });
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(lines.contains("Its version is 9.0."), "{lines}");
        assert!(!lines.contains("called aether1"), "{lines}");
    }

    #[test]
    fn with_nothing_cited_no_model_is_looked_for() {
        let lines = on_a_turn(|| {
            with_a_file_read();
            check("Nothing cited here.", || {
                panic!("no model should be looked for")
            })
        });
        assert!(lines.is_empty());
    }

    #[test]
    fn with_no_local_model_the_answer_says_it_was_not_checked() {
        let lines = on_a_turn(|| {
            with_a_file_read();
            check("The crate is called aether1 [1].", || None)
        });
        assert!(lines.contains("were not checked"), "{lines}");
    }
}

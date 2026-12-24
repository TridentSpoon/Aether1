#!/usr/bin/env bash
# The operator's rule for every answer: "I never want an answer invented. It must always be
# cited facts."
#
# A prompt that says so is the weak half, and this repository has the log to prove it: #236
# was a model writing a web search's results without running one, with every rule in its
# prompt already telling it not to. The strong half is src-tauri/src/tools/sources.rs, which
# numbers every source a turn has and audits the answer against them. That only holds while
# every piece of it is still wired in, and each piece can be dropped by an edit with a good
# reason that never thought about the rule -- a new way out of the tool loop, a refactor of
# how results are carried, a second copy of the prompt. This checks that each one still is.

set -euo pipefail
cd "$(dirname "$0")/.."

ENGINE="src-tauri/src/llm/mod.rs"
COMMANDS="src-tauri/src/commands.rs"
TTS="src-tauri/src/llm/tts.rs"
APP="frontend/js/app.js"
status=0

fail() {
    echo "error: $1"
    shift
    for line in "$@"; do
        echo "       $line"
    done
    status=1
}

# 1. The rule is in the prompt every model is sent.
grep -q 'crate::tools::sources::CITATION_RULE' "$ENGINE" ||
    fail "the system prompt no longer carries sources::CITATION_RULE." \
        "Without it the model is never told to cite, and the audit removes what it never" \
        "knew it had to write. Put it back in the numbered instructions in system_prompt."

# 2. The turn is opened before anything can answer, and the sources are listed by number.
grep -q 'crate::tools::sources::begin()' "$ENGINE" ||
    fail "generate_response_streamed_with_media no longer opens a sources turn." \
        "Nothing is numbered outside one, so every result passes through uncited and the" \
        "audit has nothing to check against. Call sources::begin() at the top of it."
grep -q 'crate::tools::sources::prompt_block()' "$ENGINE" ||
    fail "the [SOURCES] list is no longer added to the per-turn half of the prompt." \
        "The model is told to cite by number and handed no numbers. Push" \
        "sources::prompt_block() onto per_turn after the readings and notes are added."

# 3. Every tool result is numbered on its way back to the model.
grep -q 'crate::tools::sources::tag_result' "$ENGINE" ||
    fail "the tool loop no longer numbers tool results with sources::tag_result." \
        "A result with no number cannot be cited, and the audit will remove every citation" \
        "to it as invented. Wrap the crate::tools::run(...) call in tool_loop."

# 4. Every way out of the tool loop is audited, and so is the answer without tools.
grep -q 'let text = crate::tools::sources::settled(&text, operator_text);' "$ENGINE" ||
    fail "the tool loop's done() no longer settles the answer through sources::settled." \
        "Every return from tool_loop goes through done(); it is the one place the audit" \
        "covers all of them, the failures included."
grep -q 'crate::tools::sources::settled(&format!("{vault_trace}{text}")' "$ENGINE" ||
    fail "the answer from a turn without tools is no longer audited." \
        "An invented link is invented whether or not a tool ran. Pass the no-tools" \
        "branch's reply through sources::settled as the tool loop does."
grep -q 'crate::tools::sources::uncited_notice()' "$ENGINE" ||
    fail "an answer that cites none of what it looked up is no longer sent back." \
        "That retry is what turns the rule from a request into a requirement."

# 5. The cited sources reach the HUD and the transcript.
grep -q '"sources": crate::tools::sources::to_json' "$COMMANDS" ||
    fail "the chat command no longer returns the cited sources to the HUD." \
        "Without them the [n] in the text link to nothing."
grep -q 'crate::tools::sources::for_storage' "$COMMANDS" ||
    fail "the stored reply no longer carries what its citations were." \
        "The numbers are per turn, so a bare [2] in the transcript means nothing next turn."
grep -q 'attachSources(replyDiv, data.sources)' "$APP" ||
    fail "the HUD no longer draws the sources under a reply." \
        "Call attachSources(replyDiv, data.sources) where the reply is settled."

# 6. A citation is a link on screen and silence in the ear.
grep -q 'let text = without_citations(&text);' "$TTS" ||
    fail "speech no longer drops citation markers, so every fact is read out with" \
        "\"bracket two bracket\" after it. Restore without_citations in sanitize_text."

# 7. What streams is held to the audit too: the screen and the voice get the answer long
#    before it is whole, so an invented link or an answer about to be sent back for citing
#    nothing must not reach them first.
grep -q 'crate::tools::sources::LinkGate::new(operator_text)' "$ENGINE" ||
    fail "the tool loop no longer holds unsourced links off the screen while it streams." \
        "See LinkGate in tools/sources.rs."
grep -q 'crate::tools::sources::LinkGate::new(&operator_text)' "$ENGINE" ||
    fail "the answer without tools no longer holds unsourced links off the screen." \
        "See LinkGate in tools/sources.rs."
grep -q 'crate::tools::sources::cites_a_source(&held)' "$ENGINE" ||
    fail "an answer that may be sent back for citing nothing is shown before it is judged." \
        "Hold the round until it cites a source -- see 'held' in tool_loop."

# 8. The coding panel answers under the same rule: its turn is numbered, its results are
#    numbered, every answer is audited and sent back once for citing nothing it looked up,
#    and what it cites reaches the panel and the transcript.
CODE="src-tauri/src/code_chat.rs"
for wired in \
    'sources::CITATION_RULE' \
    'sources::begin()' \
    'sources::prompt_block()' \
    'sources::tag_code_result(&call.tool, &call.arguments, &output)' \
    'sources::LinkGate::new(&operator_text)' \
    'sources::cites_a_source(&held)' \
    'sources::uncited_notice()' \
    'let text = sources::settled(&visible, &operator_text);' \
    'sources::for_storage(&protocol::without_trace_lines(&text), &cited)' \
    'sources: sources::to_json(&cited)'; do
    grep -qF "$wired" "$CODE" ||
        fail "the coding panel no longer has $wired in code_chat.rs." \
            "Every piece of the citation rule the companion has, ask_in_session has too;" \
            "see how tool_loop in llm/mod.rs uses the same call."
done
grep -q 'attachSources(replyDiv, reply.sources)' "$APP" ||
    fail "the coding panel no longer draws the sources under a reply." \
        "Call attachSources(replyDiv, reply.sources) in sendCodeChat."

# 9. A real number after a sentence its source does not say is still an invention. Each
#    cited sentence is read against its source by a model on this machine -- never a cloud
#    one, which is the operator's call: "Model calls are fine on local models."
grep -q 'crate::tools::support::check(&text' "$ENGINE" ||
    fail "the companion's answers are no longer checked sentence by sentence against their sources." \
        "See tools/support.rs and the done() closure in tool_loop."
grep -q 'crate::tools::support::check(&text' "$CODE" ||
    fail "the coding panel's answers are no longer checked sentence by sentence against their sources." \
        "See tools/support.rs and the end of ask_in_session."
grep -q 'Provider::Ollama => LocalApi::Native' src-tauri/src/tools/support.rs &&
    grep -q '_ => return None,' src-tauri/src/tools/support.rs ||
    fail "tools/support.rs may now pick a model that is not local for the check." \
        "Only Ollama and LM Studio count; anything else falls back to a model found on this machine."
grep -q 'crate::local_only::is_local_endpoint(endpoint)' src-tauri/src/tools/support.rs &&
    grep -q 'crate::tools::support::local_checker(endpoint, api, model)' "$CODE" ||
    fail "the check may now ask a model server at an address off this network." \
        "A provider of Ollama or LM Studio is not enough; its address has to be local too."

if [ "$status" -eq 0 ]; then
    echo "Answers in chat and in the coding panel are numbered against their sources, audited on every way out, and shown with what they cite."
fi
exit "$status"

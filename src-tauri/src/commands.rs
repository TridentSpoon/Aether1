// Plain functions behind the Tauri commands in main.rs, extracted so the axum server in
// server.rs can call the exact same logic instead of duplicating it. Each function here is
// what a #[tauri::command] wrapper's body used to be, verbatim -- the wrappers in main.rs are
// now one-line pass-throughs.

use std::path::PathBuf;

use serde_json::Value;

use crate::llm::{self, ActionRecord, LlmEngine};
use crate::model_scanner;
use crate::project_root;
use crate::setup;
use crate::tools;

/// Told once, before a word of the reply exists, when flow mode is passing this question
/// to somebody else. Separate from the delta sink because it is a different speaker: the
/// node on its way out, not the one about to answer.
pub type HandoverSink<'a> = &'a mut dyn FnMut(&llm::flow::Handover);

pub fn generate_response(
    engine: &LlmEngine,
    prompt: String,
    session_id: Option<String>,
) -> Result<Value, String> {
    generate_response_streamed(
        engine,
        prompt,
        session_id,
        &mut |_| {},
        &mut |_| {},
        &mut |_| {},
    )
}

/// generate_response, with each piece of the reply handed to `sink` as it arrives. The
/// returned value is identical either way -- the sink is an extra, not an alternative, so
/// history and usage accounting can't differ between a streamed and an unstreamed turn.
pub fn generate_response_streamed(
    engine: &LlmEngine,
    prompt: String,
    session_id: Option<String>,
    sink: llm::Sink,
    thought: llm::Sink,
    on_handover: HandoverSink,
) -> Result<Value, String> {
    generate_response_streamed_with_media(
        engine,
        prompt,
        session_id,
        None,
        &[],
        sink,
        thought,
        on_handover,
    )
}

/// A chat turn, in a conversation or in a piece of work.
///
/// `code_task` is the shared-workspace half of it. Chat has always had its own
/// conversations and AETHER CODE its own transcript per task, and the two never met: a
/// thing worked out in Chat had to be said again in Code before the coding model knew it.
/// With a task named here the turn lands in *that task's* transcript instead -- the
/// companion still answering, tagged as said in Chat (`crate::turn_mode`) so Code's own
/// follow-up can see it and tell it from its own words.
///
/// What it is **not** is a way to name a conversation. The id is a task id and is resolved
/// through `code_tasks::resolve`, which refuses one that names no task rather than falling
/// back to whichever is in focus; the session is then derived from the task, never sent.
/// That is the same rule `code_tasks` was written around -- see the note at the top of it.
#[allow(clippy::too_many_arguments)]
pub fn generate_response_streamed_with_media(
    engine: &LlmEngine,
    prompt: String,
    session_id: Option<String>,
    code_task: Option<String>,
    media: &[llm::providers::MediaAttachment],
    sink: llm::Sink,
    thought: llm::Sink,
    on_handover: HandoverSink,
) -> Result<Value, String> {
    if prompt.trim().is_empty() && media.is_empty() {
        return Err("Add a message or image first".to_string());
    }
    validate_chat_media(media)?;
    // Which piece of work this turn belongs to, if Chat is open on one. Resolved before
    // anything is stored or asked, so a turn aimed at a task that has been deleted is
    // refused here rather than landing in whichever conversation happens to be in focus.
    let work = chat_task(engine, code_task.as_deref())?;
    // From here on the conversation is named by its stored key, which says whose it is --
    // see `crate::spaces`. Everything below that writes or reads history, raises a proposal
    // or journals the exchange is handed that key, so none of it can land in somebody
    // else's conversation. A piece of work's key is derived from the task and belongs to
    // the owner's space, which `chat_task` has already insisted on.
    let session_id = match &work {
        Some(task) => task.session(),
        None => crate::spaces::current().storage_key(&valid_session_id(session_id)?),
    };
    // Said in Chat, in a transcript that also holds turns said in Code. Untagged in an
    // ordinary conversation: a conversation has one mode and a tag on every row of it
    // would be a fact nobody can use.
    let said_in = work.as_ref().map(|_| crate::turn_mode::Mode::Chat);

    let stored_prompt = if media.is_empty() {
        prompt.clone()
    } else {
        format!(
            "{}{}[{} image(s) attached]",
            prompt,
            if prompt.is_empty() { "" } else { "\n\n" },
            media.len()
        )
    };
    engine.add_message_in(&session_id, "user", &stored_prompt, said_in);

    /* A child's or teen's message is read against the house rules before anything answers
    it, flow mode and instant commands included (`moderation`). Stored above either way, so
    a held message is still in their conversation and the owner's flag points at something
    real. When the check says not to answer, the companion says why, and that is the turn. */
    if let crate::moderation::Screen::Answer(text) = crate::moderation::screen(engine, &prompt) {
        sink(&text);
        let agent_name = engine.agent_name();
        engine.add_message_in(&session_id, &agent_name.to_lowercase(), &text, said_in);
        return Ok(serde_json::json!({
            "reply": text,
            "reasoning": "",
            "agent_name": agent_name,
            "notes": crate::vault::consulted::to_json(&[]),
            "sources": crate::tools::sources::to_json(&[]),
            "handover": Value::Null,
            "stats": Value::Null,
        }));
    }

    // Flow mode, before a word is generated: the question has to reach whoever it belongs
    // to, and the hand-off line belongs to the node on its way out, so it is said first and
    // recorded first. A failure to persist the switch is not a reason to refuse the answer
    // -- the current node simply keeps it.
    let handover = llm::flow::consider(engine.db(), &prompt).filter(|h| {
        match llm::flow::apply(engine.db(), h) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("[AETHER1] Could not hand the question over: {e}");
                false
            }
        }
    });
    if let Some(h) = &handover {
        on_handover(h);
        engine.add_message(&session_id, &h.speaker_name().to_lowercase(), &h.line);
    }

    // Opened and drained around the one call that reads the vault, so the notes reported
    // belong to this answer and no other. Both are on this thread, which is the whole
    // reason the record can be a thread-local -- see vault::consulted.
    crate::vault::consulted::begin();
    /* Tapped on the way past rather than returned separately, so the reasoning in the
    result is by construction the same text the reasoning sink streamed. It is deliberately
    *not* stored: `add_message` below writes the reply and nothing else, because a thought
    is working rather than something anybody said, and a transcript carrying it would read
    as the companion having spoken twice. */
    let mut reasoning = String::new();
    let mut tapped = |delta: &str| {
        reasoning.push_str(delta);
        thought(delta);
    };
    let reply = engine.generate_response_streamed_with_media(
        &prompt,
        &session_id,
        media,
        sink,
        &mut tapped,
    );
    let notes = crate::vault::consulted::taken();
    /* What the answer cites, read from the answer as it was returned -- after the audit in
    the engine took out anything that was not a source -- and then the turn's numbering is
    closed, so nothing of it is reported under the next answer. */
    let cited = crate::tools::sources::cited_in(&reply);
    crate::tools::sources::taken();
    let agent_name = engine.agent_name();
    /* Stored without its trace lines, shown with them. The trace is the machine explaining
    itself beside an answer; it is not part of the answer, and a model handed its own
    previous turn with `⚙ vault notes loaded: ...` in it writes that line itself from then
    on -- which an operator reads as the same line twice. Same lesson as the forged
    [TOOL RESULTS] block: never feed the machine's own envelope back as the model's words. */
    /* And stored with what each citation was. The numbers are this turn's alone, so a bare
    `[2]` in the transcript would mean nothing next turn -- see `sources::for_storage`. */
    let stored_reply = crate::tools::sources::for_storage(
        &crate::tools::protocol::without_trace_lines(&reply),
        &cited,
    );
    engine.add_message_in(
        &session_id,
        &agent_name.to_lowercase(),
        &stored_reply,
        said_in,
    );

    // The exchange goes into the vault as well as the database, because the two are for
    // different things: the database is the transcript, and the vault is the part the
    // operator can open, edit and keep. Failure is reported here and nowhere else -- a
    // reply that was generated has been generated, and a full disk is not a reason to
    // replace it with an error.
    // A turn in a piece of work does not go in `daily/`: that is the operator's own day, and
    // a day of it filled with the back and forth of a build is the note nobody opens. It is
    // journalled all the same, into the work's own project vault -- Trident, 2026-12-24,
    // having asked whether git already covered it: *"Yes please, go ahead."* Git covers a
    // file that exists, and until this the conversation was not written to one at all. The
    // two destinations, never both, and which one is decided here where the piece of work is
    // already known.
    match &work {
        None => {
            if let Err(e) = crate::vault::journal_exchange(
                engine.db(),
                &session_id,
                &agent_name,
                &stored_prompt,
                &stored_reply,
            ) {
                if crate::vault::journal_enabled(engine.db()) {
                    eprintln!("[AETHER1] Could not write the conversation to the vault: {e}");
                }
            }
        }
        Some(task) => {
            if let Err(e) = crate::code_vault::journal_exchange(
                engine.db(),
                task,
                &agent_name,
                &stored_prompt,
                &stored_reply,
            ) {
                // Quiet when there is no project folder on the work, which is the ordinary
                // case and not a failure: there is nowhere for the record to go, and the
                // transcript still has the turn.
                if crate::vault::journal_enabled(engine.db())
                    && crate::code_workspace::root(engine.db()).is_ok()
                {
                    eprintln!("[AETHER1] Could not write the conversation to the project: {e}");
                }
            }
        }
    }

    Ok(serde_json::json!({
        "reply": reply,
        "reasoning": reasoning,
        "agent_name": agent_name,
        "notes": crate::vault::consulted::to_json(&notes),
        /* The sources the answer cites, by number, so the HUD can link each `[n]` in the
        text to what it names. Only what was cited: the rest was looked at and not used. */
        "sources": crate::tools::sources::to_json(&cited),
        "handover": handover.as_ref().map(handover_json),
        /* Which piece of work this turn went into, or null for an ordinary conversation.
        Reported rather than assumed: the window asked for a task and the backend is the
        one that decides, so a reply that says nothing about it leaves the panel drawing a
        turn where it guesses the turn went. */
        "work": work.as_ref().map(|task| serde_json::json!({
            "id": task.id,
            "title": crate::code_tasks::titled(task, engine.db()),
        })),
        /* What this one reply cost, beside the reply itself. The telemetry panel has
        always carried the session totals, and a session total cannot answer "why was
        that one slow" -- which is the question a 2.8 tok/s laptop makes somebody ask on
        every turn. */
        "stats": engine.last_turn_stats(),
    }))
}

/// The piece of work a Chat turn was aimed at, or `None` for an ordinary conversation.
///
/// Two refusals rather than one, and both are the door rather than a check somewhere later:
///
/// - **A task that is not a task.** `code_tasks::resolve` says so in words. Falling back to
///   the task in focus would be the worse failure -- the words land somewhere, and the panel
///   showing them is not the panel they went to.
/// - **Anybody but the owner.** A piece of work has no space of its own: the task list is one
///   settings row and a task's transcript is derived from its id (`code_tasks`), with no
///   member's prefix anywhere in it. So a member's turn into a task would be written into
///   the owner's transcript and read the owner's words back -- which is the one thing
///   `crate::spaces` exists to make impossible. Refused here, for every space that is not
///   the owner's: a child's, a teen's, an adult member's and a shared screen's alike. The
///   interface does not draw the switch outside the owner's window either, and this is why
///   that is the second line of defence and not the first.
fn chat_task(
    engine: &LlmEngine,
    id: Option<&str>,
) -> Result<Option<crate::code_tasks::Task>, String> {
    let Some(id) = id.map(str::trim).filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    if crate::spaces::current() != crate::spaces::Space::Owner {
        return Err(
            "A piece of work in AETHER CODE belongs to whoever runs this machine. \
                    Your own conversations are here; the coding panel's are theirs."
                .to_string(),
        );
    }
    crate::code_tasks::resolve(engine.db(), Some(id)).map(Some)
}

fn validate_chat_media(media: &[llm::providers::MediaAttachment]) -> Result<(), String> {
    if media.len() > 4 {
        return Err("Attach up to four images per message".into());
    }
    let mut total = 0usize;
    for image in media {
        if !matches!(
            image.mime_type.as_str(),
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        ) {
            return Err("Use PNG, JPEG, WebP, or GIF images".into());
        }
        let size = image.data_base64.len().saturating_mul(3) / 4;
        if size > 8 * 1024 * 1024 {
            return Err("Each image must be 8 MB or smaller".into());
        }
        if !image
            .data_base64
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
        {
            return Err("An attached image is not valid base64 data".into());
        }
        total += size;
    }
    if total > 16 * 1024 * 1024 {
        return Err("Images must total 16 MB or less".into());
    }
    Ok(())
}

/// Tries a provider/model/endpoint/key combination with one trivial call before it's ever
/// saved -- the values come straight from the Settings form, not from what's persisted, so
/// a mistake is caught before Save rather than discovered on the next real chat message.
pub fn test_llm_connection(
    engine: &LlmEngine,
    provider: String,
    model: String,
    endpoint: String,
    api_key: String,
) -> Result<String, String> {
    engine.test_connection(&provider, &model, &endpoint, &api_key)
}

pub fn agent_genesis(engine: &LlmEngine, purpose: String) -> Result<Value, String> {
    if purpose.trim().is_empty() {
        return Err("Please provide a purpose description".to_string());
    }
    let identity = engine.generate_identity_from_purpose(&purpose);
    engine.add_message(
        &crate::spaces::current().storage_key(DEFAULT_SESSION),
        &identity.name.to_lowercase(),
        &identity.greeting,
    );

    Ok(serde_json::json!({
        "name": identity.name,
        "callsign": identity.callsign,
        "persona": identity.persona_directive,
        "voice": identity.voice,
        "greeting": identity.greeting,
    }))
}

/// Everywhere this companion could think from, for the quick picker in the chin bar.
///
/// There was no such control. Where the AI runs lives in Settings, three levels down: The
/// Brain, then Connections, then a collapsed "AI Model Connection" group -- and the only
/// thing in the chat itself was a dropdown of *local* models for the active persona, which
/// renders in the desktop app alone. So the one question somebody asks several times an
/// evening -- "answer this one locally" or "answer this one with Claude" -- took four
/// clicks and a Save, and an operator who remembered the control reasonably concluded it
/// had been removed.
///
/// Two groups, because they are two different decisions and not one list:
///
///   * **On this computer.** Whatever the configured local server actually reports, with
///     the tool-capability answer beside each one, since a model that cannot call a tool
///     cannot search the web however good it is.
///   * **Online.** The cloud providers that have a key, and only those: an entry that
///     switches to Anthropic and then fails with a 401 is worse than no entry. Which is
///     why `llm_api_key_<provider>` exists -- on the single shared slot this list could
///     never have more than one ready member.
///
/// Read-only. Switching is `save_settings`, which already writes both halves at once.
/// One provider's standing, as the picker reads it. Null for "nothing known", which is
/// what a provider that reports no such headers must come back as.
///
/// The wording is left to the front end on purpose, the way `tools: null` already is: the
/// same figure is said differently in an option label and in a pane row, and a sentence
/// built here would have to be unpicked there to fit either.
fn headroom_json(standing: llm::ledger::Standing) -> Value {
    match standing {
        llm::ledger::Standing::Unknown => Value::Null,
        llm::ledger::Standing::Clear {
            requests_left,
            tokens_left,
            left_percent,
        } => serde_json::json!({
            "spent": false,
            "requests_left": requests_left,
            "tokens_left": tokens_left,
            "left_percent": left_percent,
        }),
        llm::ledger::Standing::Spent { clears_in } => serde_json::json!({
            "spent": true,
            "clears_in": clears_in,
        }),
    }
}

pub fn brains(engine: &LlmEngine) -> Value {
    // So that the figures the picker shows are the ones from the last reply rather than the
    // ones from the reply before it. The picker is often the first thing opened after a
    // refusal, and a stale row is exactly what somebody would be opening it to check.
    engine.absorb_provider_readings();
    let db = engine.db();
    let provider_key = db.get_setting_string("llm_provider", "offline");
    let model = db.get_setting_string("llm_model", "");

    // Gathered by the router rather than here, so that the list somebody picks from and the
    // list Auto chooses from are the same list. Two gatherers would let the picker show a
    // provider the router never considers, which is a disagreement visible from neither
    // side.
    let available = llm::auto::candidates(db);

    let local: Vec<Value> = available
        .local
        .iter()
        .map(|entry| {
            // `tools: null` means the server did not say -- an older Ollama, or LM Studio,
            // which reports nothing of the kind. Left null rather than guessed at.
            serde_json::json!({"model": entry.model, "tools": entry.tools})
        })
        .collect();

    let online: Vec<Value> = available
        .online
        .iter()
        .map(|entry| {
            serde_json::json!({
                "provider": entry.provider.key(),
                "label": entry.provider.label(),
                "ready": entry.ready,
                // What to put in the model box when this one is picked and nothing is
                // stored for it. A gateway deliberately has none -- its model ids are
                // whatever an administrator connected, and an invented one is a 404.
                "model": entry.model,
                // What this key has left, as the provider last reported it. Absent rather
                // than zeroed where nothing is known, so the picker can say nothing at all
                // about a provider that meters nothing -- an invented "100%" on a provider
                // that never said would be the one figure somebody would plan around.
                "headroom": headroom_json(entry.headroom),
            })
        })
        .collect();

    serde_json::json!({
        "current": {"provider": provider_key, "model": model},
        "local": {
            "provider": available.local_provider.key(),
            "endpoint": available.endpoint,
            "models": local,
        },
        "online": online,
        // With the mode on, every online entry is refused before the request is built, so
        // the picker greys them out rather than letting somebody pick one and read a
        // refusal as a bug.
        "local_only": available.local_only,
        // The Auto router, as one more thing that can be picked. `on` is what the control
        // shows as selected; `ready` is whether picking it would do anything -- it judges
        // on a model on this machine, so with nothing installed there is nothing to judge
        // with, and an entry that silently does nothing is worse than one that says why.
        "auto": {
            "on": llm::auto::enabled(db),
            "ready": !available.local.is_empty(),
            "value": llm::auto::PICKER_VALUE,
            "setting": llm::auto::ENABLED_SETTING,
            // The one online provider Auto may send a hard question to, and the setting
            // that names it. Null means it stays on this machine -- having a key saved for
            // a provider is not the operator choosing it.
            "cloud": llm::auto::cloud_provider(db, llm::auto::stored_provider(db))
                .map(|provider| provider.key()),
            "cloud_setting": llm::auto::CLOUD_SETTING,
        },
    })
}

/// What Hugging Face has, for the model picker's third tab.
///
/// Two commands rather than one because the two questions cost differently: a search is one
/// listing call, and enumerating a repository's quantisations is a call per repository that
/// is only worth making for the one somebody has clicked on.
///
/// Both return `{models: [...]}` or `{error: "..."}` rather than failing the call. A hub
/// whose third tab is empty because the network is down should say that in the tab, and a
/// refusal from local-only mode is a sentence worth reading rather than a rejected promise.
/// What a Hugging Face model is being judged against: this machine's memory, and the
/// memory of a dedicated card if there is one. The same two figures `setup_advice` sizes
/// its catalogue by, read the same way, so the Hugging Face tab and the Discover tab agree
/// about what fits.
fn this_machine() -> crate::hf::Machine {
    crate::hf::Machine {
        ram_total_gb: llm::Telemetry::snapshot().ram_total_gb,
        vram_gb: crate::gpu::dedicated(&crate::gpu::detect()).and_then(|gpu| gpu.vram_gb),
    }
}

pub fn hf_search(query: String) -> Value {
    match crate::hf::search(&query) {
        Ok(models) => serde_json::json!({"models": models}),
        Err(error) => serde_json::json!({"error": error, "models": []}),
    }
}

pub fn hf_quants(repo: String) -> Value {
    /* Two probes of this machine beyond its memory, both for things the arithmetic cannot
    know: what the card is called, which is the only thing the speed estimate needs, and
    what the local server is already holding, which is what turns "it fits" into "it fits
    as well". The server is asked on loopback, the same address `model_scanner` probes and
    for the same reason -- this is a question about this machine, and an operator browsing
    for a model has not necessarily configured a provider yet. */
    let gpus = crate::gpu::detect();
    let card = crate::hf::Card {
        name: crate::gpu::dedicated(&gpus).map(|gpu| gpu.name.as_str()),
        resident_gb: crate::llm::providers::resident_vram_gb("http://localhost:11434"),
    };
    match crate::hf::quants(&repo, this_machine(), card) {
        Ok(quants) => serde_json::json!({"quants": quants}),
        Err(error) => serde_json::json!({"error": error, "quants": []}),
    }
}

/// Where this machine is on the road to having a model, and the single next thing to do.
///
/// The three facts the advisor needs are gathered here rather than inside it: a fresh probe
/// of the machine, how much memory it has, and whether the settings already name a real
/// provider and model. Keeping `setup::advise` a pure function of those three is what lets
/// every case it can land in be tested without a model server anywhere near the test.
pub fn setup_advice(engine: &LlmEngine) -> Value {
    // What a model can do is cached for the life of the process, because it is a property
    // of the model rather than of a turn and asking costs a round trip in front of a reply.
    // Opening or refreshing the hub is the one moment that is worth re-asking at: it is
    // where somebody lands after pulling a new tag of a name they already had, or after
    // upgrading Ollama to a build that reports capabilities at all, and in both cases the
    // cached answer is now wrong in the direction that matters.
    crate::llm::forget_local_facts();
    let scan = model_scanner::scan_all();
    let ram_total_gb = llm::Telemetry::snapshot().ram_total_gb;

    // "Configured" means both halves are filled in. A provider with no model is the state a
    // half-finished pass through the wizard leaves behind, and it answers nothing.
    let provider = engine.db().get_setting_string("llm_provider", "offline");
    let model = engine.db().get_setting_string("llm_model", "");
    let configured = provider != "offline" && !model.trim().is_empty();

    serde_json::to_value(crate::setup::advise(
        &scan,
        ram_total_gb,
        crate::gpu::cached(),
        configured,
    ))
    .unwrap_or_else(|_| serde_json::json!({}))
}

/// Starts a model download and returns immediately with its first state.
///
/// Unlike `pull_model`, which spawns the CLI and can only say "started", this drives
/// Ollama's own streaming pull on a background thread and records what it reports, so
/// `download_status` has real bytes to show. Several can run at once; `downloads::start`
/// decides how many is too many.
pub fn start_download(engine: &LlmEngine, model_name: String, endpoint: String) -> Value {
    if crate::local_only::enabled(engine.db()) {
        return serde_json::json!({
            "ok": false,
            "message": crate::local_only::refusal("no model was downloaded"),
        });
    }

    // An empty endpoint means the caller had no server to name, which is the state the
    // wizard is in before it has found one. The default port is the only guess worth
    // making, and a wrong guess surfaces as a connection error rather than a silent stall.
    let endpoint = if endpoint.trim().is_empty() {
        "http://localhost:11434".to_string()
    } else {
        endpoint
    };

    match crate::downloads::start(&endpoint, &model_name) {
        Ok(download) => serde_json::json!({ "ok": true, "download": download }),
        Err(message) => serde_json::json!({ "ok": false, "message": message }),
    }
}

/// Every download this session knows about, running and finished alike.
///
/// Read-only and cheap by design: the HUD asks for this about once a second while a bar is
/// on screen, and it must never be the reason a download slows down.
pub fn download_status() -> Value {
    serde_json::json!({
        "downloads": crate::downloads::snapshot(),
        "max_concurrent": crate::downloads::MAX_CONCURRENT,
    })
}

/// Clears one finished or failed row out of the list. Never touches a running one.
pub fn forget_download(model_name: String) -> Value {
    serde_json::json!({ "ok": crate::downloads::forget(&model_name) })
}

/// The voices Aether1 can fetch, and which of them are already here.
pub fn voice_catalogue() -> Value {
    serde_json::json!({ "voices": crate::voice_download::catalogue() })
}

/// Starts fetching one voice by name, returning immediately with its first state.
///
/// The name is the whole input, and `voice_download::start` refuses any that is not in its
/// own table -- so nothing arriving from the HUD becomes part of a URL or a path. The
/// local-only refusal lives there too rather than here, because this is not the only door:
/// keeping it beside the thing that opens the connection means it cannot be walked around.
pub fn start_voice_download(engine: &LlmEngine, voice: String) -> Value {
    match crate::voice_download::start(engine.db(), &voice) {
        Ok(fetch) => serde_json::json!({ "ok": true, "download": fetch }),
        Err(message) => serde_json::json!({ "ok": false, "message": message }),
    }
}

/// Every voice download this session knows about. Polled about once a second while a bar is
/// on screen, so it stays a cheap read for the same reason `download_status` does.
pub fn voice_download_status() -> Value {
    serde_json::json!({ "downloads": crate::voice_download::snapshot() })
}

/// Clears one finished or failed voice row. Never touches a running one.
pub fn forget_voice_download(voice: String) -> Value {
    serde_json::json!({ "ok": crate::voice_download::forget(&voice) })
}

/// The speakers and microphones this machine has, as the operating system names them.
///
/// Asked for every time the panel opens rather than cached: a headset plugged in while
/// AETHER1 was running is the whole reason somebody opens this list.
pub fn audio_devices() -> Value {
    serde_json::json!({ "devices": crate::audio_devices::scan() })
}

/// What the desktop around this window is wearing: light or dark, and the accent colour.
///
/// Asked for rather than cached, and for the same reason the device list above is: the HUD
/// asks when it opens and again whenever the desktop says something changed, and a cached
/// answer would be the one thing this cannot afford -- the stale colour is exactly the bug
/// following the desktop theme is meant to fix.
pub fn desktop_theme() -> Value {
    serde_json::to_value(crate::desktop_theme::read()).unwrap_or_else(|_| serde_json::json!({}))
}

/// Starts the local model server when it is installed but not running.
///
/// This is the one case where the app can fix a missing dependency itself rather than
/// telling someone to go and fix it: `ollama serve` is what the service would have run, it
/// needs no administrator, and it is already on this machine or this does nothing.
///
/// Deliberately narrow. There is no shell, no argument comes from the caller, and the
/// binary is the one `which` finds under exactly the name `ollama` -- so the whole of what
/// this can be made to run is "the ollama already installed here, serving". It is reachable
/// from the HUD and from the setup wizard; it is not a tool, so nothing the companion says
/// in a conversation can reach it.
pub fn start_local_server(engine: &LlmEngine) -> Value {
    start_local_server_tracked(engine).0
}

/// Same as `start_local_server`, but also hands back the spawned `Child` (when one was
/// actually spawned) instead of dropping it. `start_local_server` itself just discards that
/// half for the manual "start" button, which has nothing to do with a process afterwards --
/// but `background_services` needs the handle so it can stop the very same process later
/// (for Game Mode), without ever touching an Ollama the operator started independently.
pub fn start_local_server_tracked(engine: &LlmEngine) -> (Value, Option<std::process::Child>) {
    // Starting a server that then talks to a registry is not itself a network trip, but
    // local-only mode is about what the operator has asked the app not to do on their
    // behalf, and starting daemons uninvited is squarely in that spirit.
    if crate::local_only::enabled(engine.db()) {
        return (
            serde_json::json!({
                "ok": false,
                "message": crate::local_only::refusal("no server was started"),
            }),
            None,
        );
    }
    spawn_local_server()
}

/// The start itself, without the local-only question.
///
/// Split out for the house-rule check (`moderation`), which starts a local model server
/// when a child's or teen's message needs checking and nothing is running. Trident asked
/// for exactly that -- checking *"should always be done for child and teen accounts even if
/// a local model needs to be spun up"* -- and starting a server on this machine sends
/// nothing anywhere, so local-only mode, which is about what leaves the machine, has no
/// reason to stop it there. The manual Start button still asks local-only mode first.
pub fn spawn_local_server() -> (Value, Option<std::process::Child>) {
    // Ollama if it is installed, LM Studio's `lms` otherwise. Which one is not a
    // preference the operator should have to express: whichever is on the machine is the
    // one to start. See `local_server::startable`.
    let Some(server) = crate::local_server::startable() else {
        return (
            serde_json::json!({
                "ok": false,
                "message": "There is no local model server on this machine to start. \
                            Install Ollama or LM Studio first.",
            }),
            None,
        );
    };

    // If something already answers, starting a second one would fail on the port and look
    // like a broken button. Saying so is the more useful answer.
    if model_scanner::scan_all().has_local_provider {
        return (
            serde_json::json!({
                "ok": true,
                "message": "A model server is already running on this computer.",
            }),
            None,
        );
    }

    /* The context window the server will give a model it loads without being told one.

    Ollama's own default is 4096, which is smaller than AETHER1's system prompt plus a
    few turns -- an operator hit "request (5242 tokens) exceeds the available context
    size (4096 tokens)" on a *first* question. That is the fault being fixed here, and
    `crate::local_server::server_context_tokens` explains at length why the figure is a
    floor rather than the largest window the machine could hold. */
    let num_ctx = crate::local_server::server_context_tokens();

    let mut command = crate::paths::quiet_command(&server.binary);
    command.args(server.args);
    // Only Ollama has a variable for this. LM Studio takes a model's context from that
    // model's own load settings, so there is nothing to set here and nothing is pretended.
    if let Some(name) = server.context_env {
        command.env(name, num_ctx.to_string());
    }

    match command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        // Started, not proven: it takes a moment to bind the port, and whoever called this
        // confirms by probing rather than by trusting this answer. That is the same rule
        // the rest of the setup path follows -- the machine is asked, never assumed.
        // The handle is handed back only when it *is* the server. `ollama serve` is the
        // server, so it can be stopped again later; `lms server start` is a client that
        // asks the installed LM Studio to listen and then exits, so holding its handle
        // would let Game Mode "stop" a process that had already finished while the server
        // it started kept running. Dropping it says plainly that this one is not ours to
        // stop -- the same rule as a server the operator started themselves.
        Ok(child) => (
            serde_json::json!({
                "ok": true,
                "message": "Starting the model server. Give it a few seconds.",
            }),
            server.holds_the_server.then_some(child),
        ),
        Err(e) => (
            serde_json::json!({
                "ok": false,
                "message": format!("Could not start the model server: {e}"),
            }),
            None,
        ),
    }
}

/// Downloads a model through the local Ollama, which fetches it from Ollama's registry --
/// the one deliberate internet round trip left in the app, and the reason local-only mode
/// has to have an opinion about it. Refusing is the honest answer: the mode says nothing
/// leaves this machine, and a model pull is a download.
pub fn pull_model(engine: &LlmEngine, model_name: String) -> model_scanner::PullResult {
    if crate::local_only::enabled(engine.db()) {
        return model_scanner::PullResult {
            status: model_scanner::PullStatus::Error,
            message: crate::local_only::refusal("no model was downloaded"),
        };
    }
    let model_name = if model_name.trim().is_empty() {
        "llama3.2:1b".to_string()
    } else {
        model_name
    };
    model_scanner::pull_model(&model_name)
}

pub fn static_info() -> Value {
    let os_name = sysinfo::System::long_os_version()
        .or_else(sysinfo::System::name)
        .unwrap_or_else(|| "Unknown OS".to_string());
    serde_json::json!({
        "distro": os_name,
        "architecture": std::env::consts::ARCH,
    })
}

/// The one gate every session id passes through before it reaches SQL.
///
/// It refuses rather than repairs. A sanitiser that strips the characters it doesn't like
/// turns a bad id into a *different valid one*, and the conversation the operator asked
/// for silently becomes somebody else's -- reading one transcript while writing another.
/// An error is the honest answer. `None` still means the original "default", so every
/// caller that predates sessions keeps working untouched.
///
/// The character set is deliberately narrower than SQLite needs: ids are generated here,
/// never typed, so there is nothing to lose by allowing only what a generated id contains.
pub fn valid_session_id(session_id: Option<String>) -> Result<String, String> {
    let Some(raw) = session_id else {
        return Ok(DEFAULT_SESSION.to_string());
    };
    let id = raw.trim();
    if id.is_empty() {
        return Ok(DEFAULT_SESSION.to_string());
    }
    if id.len() > 64 {
        return Err("Conversation id is too long".to_string());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Conversation id has characters that aren't allowed".to_string());
    }
    Ok(id.to_string())
}

/// The conversation everything landed in before conversations existed. Kept as the
/// fallback so the history already on disk stays reachable instead of being orphaned.
pub const DEFAULT_SESSION: &str = "default";

/// How many conversations the history list will show. A hard ceiling rather than paging:
/// the list is for finding the conversation you remember, and past a few hundred rows
/// nobody is scrolling anyway.
const MAX_SESSIONS: u32 = 200;

/// Every conversation with something in it, newest first.
///
/// Note what is *not* here: no tool, and nothing in the settings allowlist. The companion
/// cannot list, open, rename, delete or switch conversations. A session is a privacy
/// boundary as much as a convenience -- the model is given the history of the session it
/// is answering in and has no way to reach across to another one, or even to learn that
/// another one exists.
///
/// And only the caller's own: the list is of the space this thread is speaking in (see
/// `crate::spaces`), with each id turned back into the one the client knows. A row that
/// does not belong to the space is dropped rather than shown under its stored key.
pub fn list_sessions(engine: &LlmEngine) -> Result<Vec<llm::SessionSummary>, String> {
    let space = crate::spaces::current();
    let prefix = space.prefix();
    let rows = engine
        .db()
        .list_sessions_in(prefix.as_deref(), MAX_SESSIONS)
        .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .filter_map(|mut row| {
            row.id = space.client_id(&row.id)?.to_string();
            Some(row)
        })
        .collect())
}

/// Mints an id for a new conversation. Nothing is written: a conversation starts existing
/// when something is said in it, which is why the history list is derived from messages.
///
/// The id is the clock in nanoseconds, in base 36. There is no `uuid` or `rand` crate in
/// this build and this does not need one -- ids are minted by a single operator on a
/// single machine, one at a time, and are never guessed at, never used as a secret, and
/// never shared between machines. Uniqueness against a monotonic-enough clock is the whole
/// requirement, and the id is not used as an authorisation token anywhere.
pub fn new_session() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut n = nanos;
    let mut out = Vec::new();
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    let tail = String::from_utf8(out).unwrap_or_else(|_| "0".to_string());
    format!("c{tail}")
}

pub fn rename_session(
    engine: &LlmEngine,
    session_id: Option<String>,
    title: String,
) -> Result<(), String> {
    let session_id = valid_session_id(session_id)?;
    if title.chars().count() > 200 {
        return Err("That name is too long".to_string());
    }
    engine
        .db()
        .set_session_title(&crate::spaces::current().storage_key(&session_id), &title)
        .map_err(|e| e.to_string())
}

/// Deletes a conversation and everything said in it.
///
/// "default" is refused, because it is the fallback every session-unaware caller lands in:
/// deleting it doesn't remove a conversation so much as empty the one the app falls back
/// to. Clearing it is still available through `clear_messages`, which is the honest name
/// for what that would be.
pub fn delete_session(engine: &LlmEngine, session_id: String) -> Result<(), String> {
    let session_id = valid_session_id(Some(session_id))?;
    if session_id == DEFAULT_SESSION {
        return Err("The first conversation can be cleared, but not deleted".to_string());
    }
    let session_id = crate::spaces::current().storage_key(&session_id);
    forget_recap(engine, &session_id);
    engine
        .db()
        .delete_session(&session_id)
        .map_err(|e| e.to_string())
}

pub fn get_messages(
    engine: &LlmEngine,
    limit: Option<u32>,
    session_id: Option<String>,
) -> Result<Vec<llm::Message>, String> {
    let session_id = crate::spaces::current().storage_key(&valid_session_id(session_id)?);
    Ok(engine
        .db()
        .get_messages(&session_id, limit.unwrap_or(50))
        .unwrap_or_default())
}

pub fn clear_messages(engine: &LlmEngine, session_id: Option<String>) -> Result<(), String> {
    let session_id = crate::spaces::current().storage_key(&valid_session_id(session_id)?);
    forget_recap(engine, &session_id);
    engine
        .db()
        .clear_history(&session_id)
        .map_err(|e| e.to_string())
}

/// Deletes a conversation's recap note, if it has one.
///
/// **Clearing a conversation has to clear its summary too, and review caught that it did
/// not.** `llm::recap` keeps what the dropped part of a long conversation said in
/// `recap/<session>.md`, and the note is keyed on the conversation id -- which the app
/// reuses, because "default" is the conversation every session-unaware caller lands in and
/// cannot be deleted at all. So without this, somebody who cleared a long conversation got
/// an empty transcript on screen and a summary of everything they had just cleared sent to
/// the model on their very next question. Deleting the rows and leaving the summary is not
/// a partial delete, it is the wrong one: the operator asked for the conversation to be
/// gone, and the summary is the one copy of it that was still being read back to them.
///
/// `daily/` is untouched, and that is the same answer as everywhere else: it is the
/// verbatim archive the operator asked for, written by a setting they gave once, and it is
/// their folder to empty. The difference is that nothing sends a day note to a model
/// unasked, where the recap goes out every turn.
///
/// Failure is swallowed on purpose. A note that cannot be removed -- a vault on a disk that
/// has gone away, a file the operator has made read-only -- must not make clearing a
/// conversation fail, because the rows are the thing they asked to be rid of. It is written
/// before the rows go, so the one ordering that can be wrong is a cleared summary with the
/// conversation still there, which the next question simply re-folds.
fn forget_recap(engine: &LlmEngine, storage_key: &str) {
    if let Some(path) = llm::recap_note_path(engine.db(), storage_key) {
        let _ = std::fs::remove_file(path);
    }
}

/// Throws away the model-speed scoreboard.
///
/// The readings describe a machine, and a machine changes -- a new graphics card, a
/// different quantisation of the same model, an Ollama release that got faster. Without
/// this the old numbers keep being averaged in with the new ones for as long as the
/// database survives, and the scoreboard slowly becomes a record of a computer that no
/// longer exists.
pub fn reset_benchmarks(engine: &LlmEngine) -> Result<(), String> {
    engine.db().clear_benchmarks().map_err(|e| e.to_string())
}

/// The persona catalogue Settings renders its list from. The list itself depends on nothing
/// but the enum, but it goes through the same two transports as everything else rather than
/// being written out a second time in the HTML, which is how the list and the behaviour
/// would come to disagree.
///
/// Each row carries both answers about voice: `voice`/`local_voice` are what this avatar
/// actually speaks in, and `default_voice`/`default_local_voice` are the identity table's
/// own, so the avatar's pane can show "default: X" beside a changed choice and know whether
/// there is anything to reset. They are equal on an avatar nobody has touched.
pub fn list_personas(engine: &LlmEngine) -> Value {
    let db = engine.db();
    let mut rows = llm::Persona::catalogue();
    if let Value::Array(rows) = &mut rows {
        for row in rows.iter_mut() {
            let Some(key) = row.get("key").and_then(Value::as_str).map(str::to_string) else {
                continue;
            };
            let chosen = crate::persona_voice::choice(db, &key);
            row["default_voice"] = row["voice"].clone();
            row["default_local_voice"] = row["local_voice"].clone();
            row["voice_customised"] = Value::Bool(!chosen.is_empty());
            if let Some(voice) = chosen.voice {
                row["voice"] = Value::String(voice);
            }
            if let Some(voice) = chosen.local_voice {
                row["local_voice"] = Value::String(voice);
            }
        }
    }
    rows
}

/// The voices an avatar can be given: the cloud names, and the Piper catalogue with whether
/// each one is on this machine.
pub fn voice_pickers() -> Value {
    crate::persona_voice::pickers()
}

/// Gives one avatar a voice of the operator's choosing. An empty string for either half
/// means "back to the identity table's" for that half alone.
pub fn set_persona_voice(
    engine: &LlmEngine,
    persona: String,
    voice: Option<String>,
    local_voice: Option<String>,
) -> Result<Value, String> {
    crate::persona_voice::set(
        engine.db(),
        &persona,
        voice.as_deref(),
        local_voice.as_deref(),
    )?;
    Ok(list_personas(engine))
}

/// How this machine says the words it keeps getting wrong.
pub fn pronunciations(engine: &LlmEngine) -> Value {
    serde_json::json!({
        "words": crate::speech_words::all(engine.db()),
        "max_entries": crate::speech_words::MAX_ENTRIES,
        "max_length": crate::speech_words::MAX_LEN,
    })
}

/// Stores the whole list at once rather than one row at a time.
///
/// The pane edits a table, and a table has no stable identity per row -- a save per keystroke
/// on a row whose word is half typed would store `Aeth` as a rule. The reply is the list as
/// stored, which is what the pane redraws from: it has been trimmed and de-duplicated on the
/// way in, so a pane that trusted its own copy would be showing something speech disagrees
/// with.
pub fn set_pronunciations(
    engine: &LlmEngine,
    words: Vec<crate::speech_words::Say>,
) -> Result<Value, String> {
    crate::speech_words::set(engine.db(), words)?;
    Ok(pronunciations(engine))
}

/// Puts one avatar back to the voices it was written with.
pub fn clear_persona_voice(engine: &LlmEngine, persona: String) -> Result<Value, String> {
    crate::persona_voice::clear(engine.db(), &persona)?;
    Ok(list_personas(engine))
}

/// Every provider the connection form can hold details for, in the order the dropdown
/// lists them.
///
/// Offline is not here: it is the absence of a connection, and an entry for it in a list
/// of saved accounts would be a row that can never be configured.
pub const ACCOUNT_PROVIDERS: [llm::Provider; 7] = [
    llm::Provider::Ollama,
    llm::Provider::LmStudio,
    llm::Provider::Gemini,
    llm::Provider::Groq,
    llm::Provider::OpenAi,
    llm::Provider::Anthropic,
    llm::Provider::Gateway,
];

/// What is remembered for each provider, which is what the form restores from when the
/// dropdown changes and what the roster above it is drawn from.
///
/// This exists because "I set OpenAI up last week" and "OpenAI is the one selected right
/// now" had been the same question. One address box, one key box and one model box were
/// shared by eight providers, so picking a second one showed the first one's details,
/// saving overwrote them, and switching back meant typing everything in again. The key
/// half of that was split by `key_setting_for`; the engine read the per-provider slot but
/// the form never did, so nothing an operator could see had changed.
///
/// No key is in here. A key goes into the system credential store (see `secrets`) and
/// comes back out only on the request that uses it; what the page is told is whether
/// there is one and where it is kept.
pub fn provider_accounts(engine: &LlmEngine) -> Value {
    let db = engine.db();
    let current = db.get_setting_string("llm_provider", "offline");
    let accounts: Vec<Value> = ACCOUNT_PROVIDERS
        .into_iter()
        .map(|provider| {
            let needs_key = matches!(
                provider,
                llm::Provider::OpenAi
                    | llm::Provider::Groq
                    | llm::Provider::Gemini
                    | llm::Provider::Anthropic
                    | llm::Provider::Gateway
            );
            let key_setting = if provider == llm::Provider::Gateway {
                llm::GATEWAY_KEY_SETTING.to_string()
            } else {
                llm::key_setting_for(provider)
            };
            // The shared slot counts as a key for a cloud provider, because
            // `api_key_for` will use it: a roster saying "no key yet" for a provider
            // that is about to answer would be describing a different program.
            let storage = match crate::secrets::storage_of(db, &key_setting) {
                crate::secrets::Storage::None
                    if needs_key && provider != llm::Provider::Gateway =>
                {
                    crate::secrets::storage_of(db, llm::SHARED_KEY_SETTING)
                }
                found => found,
            };
            let has_key = storage != crate::secrets::Storage::None;
            let endpoint = if provider == llm::Provider::Gateway {
                db.get_setting_string(llm::GATEWAY_URL_SETTING, "")
            } else {
                llm::remembered_endpoint(db, provider)
            };
            let model = llm::remembered_model(db, provider);
            serde_json::json!({
                "provider": provider.key(),
                "label": provider.label(),
                "needs_key": needs_key,
                "has_key": has_key,
                "key_storage": storage,
                "endpoint": endpoint,
                "model": model,
                "active": current == provider.key(),
                // Whether there is anything to restore at all. A cloud provider is set
                // up when it has a key; a local server is set up when an address has
                // been saved for it, which is the only thing it needs.
                "configured": if needs_key {
                    has_key
                } else {
                    !db.get_setting_string(&llm::endpoint_setting_for(provider), "")
                        .trim()
                        .is_empty()
                },
            })
        })
        .collect();
    serde_json::json!({
        "current": current,
        "accounts": accounts,
        // Whether this machine has a credential store at all. The pane says which of the
        // two a key is in rather than letting the settings row pass for the keychain --
        // the reasoning `github_auth::Storage` was written with.
        "keychain": crate::secrets::keychain_available(),
    })
}

/// Forgets one provider's saved details: its key out of both stores, and the address and
/// model the form remembers for it.
///
/// Not the provider currently selected, as a rule -- but it is allowed, because the
/// operator who wants a key off this machine wants it off this machine, and refusing
/// until they first switch to something else would be a lock with the key next to it.
/// The reply is the roster, redrawn.
pub fn forget_provider_account(engine: &LlmEngine, provider_key: &str) -> Result<Value, String> {
    let provider = llm::Provider::from_key(provider_key);
    if !ACCOUNT_PROVIDERS.contains(&provider) {
        return Err(format!(
            "{provider_key:?} is not a provider with an account"
        ));
    }
    let db = engine.db();
    if provider == llm::Provider::Gateway {
        crate::secrets::clear(db, llm::GATEWAY_KEY_SETTING);
        let _ = db.delete_setting(llm::GATEWAY_URL_SETTING);
    } else {
        crate::secrets::clear(db, &llm::key_setting_for(provider));
    }
    let _ = db.delete_setting(&llm::endpoint_setting_for(provider));
    let _ = db.delete_setting(&llm::model_setting_for(provider));
    // What that account had left is a fact about the account, so it goes with it. A
    // provider set up again later starts as one nothing is known about, which is what it is.
    let _ = db.forget_provider_headroom(provider.key());
    Ok(provider_accounts(engine))
}

pub fn get_settings(engine: &LlmEngine) -> Value {
    let mut settings = engine
        .db()
        .get_all_settings()
        .unwrap_or(serde_json::json!({}));
    // The default name is the nickname for whichever voice is configured, so the pane
    // shows the name the companion actually answers to rather than a second default that
    // could disagree with the engine's. See persona_voice::VOICE_NAMES.
    let configured_voice = engine
        .db()
        .get_setting_string("voice_name", llm::DEFAULT_VOICE);
    let mut defaults = serde_json::json!({
        "agent_name": crate::persona_voice::default_name_for_voice(&configured_voice),
        "llm_provider": "offline",
        "llm_model": "halcy-core",
        "llm_endpoint": "http://localhost:11434",
        "llm_api_key": "",
        "llm_gateway_url": "",
        "llm_gateway_key": "",
        "persona_type": "default",
        "custom_directive": "",
        "voice_name": llm::DEFAULT_VOICE,
        "enable_sfx": true,
        "auto_speak": true,
        /* True, because that is what `tools::tools_enabled` answers when nothing is
        stored, and the two cannot be allowed to differ. This block is what the Settings
        pane renders from and the pane writes every field back on Save, so a `false` here
        on an install that has never chosen drew the switch off while the engine was
        running with tools on -- and the first Save of anything at all turned them off for
        real. `tools::apply_default_on` cannot rescue that: its marker is already written
        by then. The same reading feeds the studio's Tools chip. */
        "tools_enabled": true,
        "command_allowlist": [],
        "tts_engine": "os",
        "tts_local_voice": "",
        "tts_system_voice": "",
        // Which speaker and microphone to use, as audio_devices.rs names them. Empty is
        // the ordinary value and means "whatever the system picks" -- the behaviour
        // everything had before there was anywhere to choose. The label is stored beside
        // the id because the two lists this is matched against (the operating system's
        // and the browser's) do not share identifiers; see resolveAudioDevice in app.js.
        "audio_output_device": "",
        "audio_output_label": "",
        "audio_input_device": "",
        "audio_input_label": "",
        "stt_model_path": "",
        "stt_language": "en",
        "vault_path": "",
        // On unless it has been switched off: see vault::journal_enabled. Stated here as
        // well so the box in Settings starts ticked on a fresh install rather than
        // starting blank and describing the opposite of what the vault actually does.
        "vault_journal": true,
        // Whether `graft ask` may re-index the files that changed before answering. On
        // unless switched off: a stale graph points the model at line numbers that have
        // moved, which is worse than the second the refresh costs. See graft.rs.
        "graft_auto_refresh": true,
        // Ask every repository that turns up rather than one chosen project, new ones
        // included. On by default because that is what was asked for; unticking a single
        // project in the panel turns it off. See graft.rs.
        "graft_track_all": true,
        // The HUD saves this alongside its own browser copy so the two agree; without a
        // default the key simply wouldn't come back on a fresh install, and the page would
        // have nothing to reconcile against.
        "color_theme": "",
        "hotkey_toggle": crate::hotkey::DEFAULT_TOGGLE,
        "desktop_sprite_enabled": false,
        "local_only": false,
        // AETHER CODE's three read permissions, granted unless switched off. See
        // code_perms.rs for why the default is on and why there is no write permission
        // listed beside them.
        "code_perm_system": true,
        "code_perm_github": true,
        "code_perm_internet": true,
        // Startup & Performance: launch AETHER1 at login, auto-start Ollama when AETHER1
        // starts, whether the voice self-test speaks its confirmation phrase or checks
        // silently, and whether Game Mode is currently switched on (persisted so it
        // survives a restart rather than silently reverting).
        "autostart_app": false,
        "autostart_ollama": true,
        // Minutes with no local reply before the model server AETHER1 started is stopped
        // again; 0 keeps it running. See background_services::IDLE_SETTING.
        "ollama_idle_minutes": crate::background_services::DEFAULT_IDLE_MINUTES,
        // Remote & LAN: whether AETHER1 puts this machine on the network as it starts.
        // Off unless asked for -- see lan.rs.
        "lan_autostart": false,
        "voice_startup_audible": false,
        "game_mode": false,
        // The two switches around the sandbox `run` spawns commands in. Both off: a test
        // suite does not need the network, and a machine that cannot confine a command
        // refuses to run one until the operator says otherwise -- see code_sandbox.rs.
        "code_run_network": false,
        "code_run_unconfined": false,
    });
    /* Outside the table above rather than in it, which looks arbitrary and is not: that
    `json!` is at the macro's recursion limit, and one more key in it fails the build with
    an error that names the whole literal and not the line added. Anything new goes here. */
    if let Some(defaults_obj) = defaults.as_object_mut() {
        // Starts the control in Settings on `auto` rather than blank on an install that
        // has never saved it -- blank would read as "off", which is the opposite of what an
        // untouched install actually does. See llm::REASONING_SETTING.
        defaults_obj.insert(
            llm::REASONING_SETTING.to_string(),
            Value::String("auto".to_string()),
        );
        // On, matching `apply_auto_router`'s own `get_setting_bool(.., true)`. The box
        // beside the thinking control would otherwise draw off on an install that has
        // never saved it, while the behaviour was on -- the drift
        // `scripts/check_setting_defaults.sh` exists to catch.
        defaults_obj.insert(llm::auto::DIRECT_SETTING.to_string(), Value::Bool(true));
        // The narrower of the two tool switches: whether the conversation may go out to
        // the internet at all (search_web, fetch_url). It is the Search chip under the
        // chat box. Defaults on, so an install that has never touched it behaves exactly
        // as it did -- unlike tools_enabled, which is the switch #245 found off by default
        // with nothing saying so.
        defaults_obj.insert("web_search_enabled".to_string(), Value::Bool(true));
        /* The soundtrack: whether a mode plays its own music, and how loud. Off, and it is
        the one default here that would be wrong either way round -- a desktop program that
        starts playing music the first time it is opened is one somebody closes, and the
        engine that would play it is not even fetched until this is true. The volume is a
        part of one, so the control can be a percentage without the stored value being one.
        See frontend/js/soundtrack.js. */
        defaults_obj.insert("soundtrack_enabled".to_string(), Value::Bool(false));
        defaults_obj.insert("soundtrack_volume".to_string(), Value::from(0.5_f64));
        // The Answer window and what it is allowed to do. All three off, and the first two
        // are off for different reasons: the window is a second window and nobody asked for
        // one on a fresh install, and the hand-off writes keystrokes into applications that
        // are not this one, which is the sort of thing an operator opts into deliberately
        // rather than discovers. See handoff.rs and build_answer_window in main.rs.
        defaults_obj.insert("answer_window".to_string(), Value::Bool(false));
        defaults_obj.insert("answer_divert".to_string(), Value::Bool(false));
        defaults_obj.insert(crate::handoff::SETTING.to_string(), Value::Bool(false));
        // On, unlike the other two: see the note on handoff::FLATTEN_SETTING. A multi-line
        // answer typed into a shell runs every line but the last.
        defaults_obj.insert(
            crate::handoff::FLATTEN_SETTING.to_string(),
            Value::Bool(true),
        );
        defaults_obj.insert(
            crate::hotkey::HANDOFF_SETTING.to_string(),
            Value::String(crate::hotkey::DEFAULT_HANDOFF.to_string()),
        );
    }
    if let (Some(settings_obj), Some(defaults_obj)) =
        (settings.as_object_mut(), defaults.as_object())
    {
        for (key, value) in defaults_obj {
            settings_obj
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
    }
    /* A key is not sent back to the page. It is in the system credential store now (see
    `secrets`), the page has no business holding it, and a reply that carried it would put
    every provider key on the wire on every LAN connection to this companion. The password
    box gets `secrets::SAVED` instead, which looks to an operator exactly like what it
    replaces -- a box with something in it -- and comes home on the next Save to be
    recognised and ignored. An empty box still means empty: an operator clearing a key is
    asking for it to go. */
    if let Some(settings_obj) = settings.as_object_mut() {
        /* What is secret is declared where it is stored, not guessed here by the shape of
        its name -- see `secrets::is_secret_name`. The reader that decided for itself
        served `vault_seal_key` to the page in the clear on every machine without a
        credential store. */
        let secret_names: Vec<String> = settings_obj
            .keys()
            .filter(|name| crate::secrets::is_secret_name(name))
            .cloned()
            .chain(std::iter::once(llm::GATEWAY_KEY_SETTING.to_string()))
            .collect();
        for name in secret_names {
            let shown = if crate::secrets::has(engine.db(), &name) {
                crate::secrets::SAVED
            } else {
                ""
            };
            settings_obj.insert(name, Value::String(shown.to_string()));
        }
        // The shared slot is what the one key box on the page is bound to, and the key it
        // should show is the selected provider's -- which after `key_setting_for` is
        // usually not in that slot at all. Without this the box reads empty for a
        // provider that has a key, and Save would then clear it.
        let provider =
            llm::Provider::from_key(&engine.db().get_setting_string("llm_provider", "offline"));
        let shown = if provider != llm::Provider::Gateway
            && !llm::api_key_for(engine.db(), provider).trim().is_empty()
        {
            crate::secrets::SAVED
        } else {
            ""
        };
        settings_obj.insert(
            llm::SHARED_KEY_SETTING.to_string(),
            Value::String(shown.to_string()),
        );
    }
    // Alongside the settings, not inside them: the operating system is not a preference,
    // it is a fact about the machine, and putting it in `settings` would make it look
    // saveable. It rides along here because the Settings page needs it for the same
    // reason the setup wizard does -- to describe *this* machine's folders and programs
    // rather than a guess drawn from whatever browser is pointed at it.
    // `sandbox` rides along for the same reason as `os`, and is the more important of the
    // two: whether `run` is actually confined on this machine is a fact about the machine,
    // not a preference, and the Settings page has to be able to say so plainly rather than
    // describing a boundary that may not be there.
    let sandbox = crate::code_sandbox::detect();
    // And the autonomy level, which is a fact about the *project* rather than this machine
    // or these settings -- it lives in the project's own `.aether/policy.json`. It rides
    // here so the Settings page can show what the nominated project is trusted with without
    // a second round trip. No project folder set: `level` is null, and the page says so
    // rather than offering a choice that would have nowhere to be written.
    let autonomy = match crate::code_workspace::root(engine.db()) {
        Ok(root) => {
            let (level, matches) = crate::code_policy::effective(&root, engine.db());
            serde_json::json!({
                "root": root.to_string_lossy(),
                "level": level.key(),
                "matches": matches,
                "trusted": crate::code_policy::is_trusted(&root),
                "shares": crate::code_policy::mounts(&root)
                    .into_iter()
                    .map(|mount| serde_json::json!({
                        "path": mount.path.to_string_lossy(),
                        "write": mount.write,
                    }))
                    .collect::<Vec<_>>(),
            })
        }
        Err(_) => serde_json::json!({ "level": Value::Null }),
    };
    serde_json::json!({
        "settings": settings,
        /* Which of those keys are answers and which are this function's own defaults,
        alongside the settings for the same reason `os` is: it is a fact about them, not one
        of them, and inside `settings` it would come home on the next Save and be written as
        a setting row called "answered".

        The pane needs it because `settings` above is a merge -- stored rows first, then this
        function's declared defaults filling the gaps -- and once merged the two are
        indistinguishable. That is what let `tools_enabled` be drawn off while the engine ran
        with tools on, and then turned off for real by the first Save of anything at all
        (PR #261). A pane that can see this list can draw a default as a default and leave an
        unanswered setting unanswered. See `MemoryDb::answered_settings`. */
        "answered": engine.db().answered_settings().unwrap_or_default(),
        // What is remembered for each provider, so the form can restore a provider's own
        // address, model and key state the moment the dropdown changes rather than on the
        // next page load. See provider_accounts.
        "accounts": provider_accounts(engine),
        "os": setup::Os::current(),
        "sandbox": {
            "confines": sandbox.confines(),
            "description": sandbox.description(),
        },
        "autonomy": autonomy,
        // The four levels themselves, so the page describes them in the same words the CLI
        // does rather than keeping its own copy of them.
        "levels": crate::code_policy::ALL
            .iter()
            .map(|level| serde_json::json!({
                "key": level.key(),
                "title": level.title(),
                "description": level.description(),
            }))
            .collect::<Vec<_>>(),
    })
}

/// Sets the nominated project's autonomy level -- the Settings page's twin of `aether1 code
/// level <name>`. Both go through `code_policy::set_level`, so the project's file and the
/// switches it means move together whichever surface asked.
pub fn code_set_level(engine: &LlmEngine, level: &str) -> Result<Value, String> {
    let level = crate::code_policy::Level::from_key(level).ok_or_else(|| {
        format!(
            "{level:?} is not a level. The four are: {}",
            crate::code_policy::ALL
                .iter()
                .map(|l| l.key())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let root = crate::code_workspace::root(engine.db())?;
    crate::code_policy::set_level(&root, engine.db(), level)?;
    Ok(serde_json::json!({
        "level": level.key(),
        "title": level.title(),
        "description": level.description(),
    }))
}

// ------------------------------------------------------------------ the domain policy
//
// The sandbox's network policy, which until now existed only as `aether1 code net` and
// `aether1 code net-allow`. The CLI is still the whole of it on a headless machine; these
// are what the Settings page and the HUD card ask, and they go through the same
// `code_proxy` functions so the two surfaces cannot drift apart.

/// What the sandbox may reach, what it has asked for, and what is waiting on an answer.
///
/// Calling this marks the operator as present (`note_watcher`), which is what lets the
/// proxy hold a connection open while a card is on screen. That is deliberate and it is
/// why the CLI does not call this: a window that is polling can be asked, and anything
/// else cannot.
/// What AETHER CODE will actually do, and which answer decided it.
///
/// The Settings page's and the HTTP route's twin of `aether1 code effective`. Read-only, and
/// it decides nothing -- `code_effective` calls the modules that own each answer.
pub fn code_effective_report(engine: &LlmEngine) -> Value {
    let mut report = crate::code_effective::to_json(&crate::code_effective::report(engine.db()));
    // What the project's file asks for that nobody has approved. Beside the report rather
    // than in it: the report is what is in force, and this is exactly what is not.
    let pending = crate::code_workspace::root(engine.db())
        .ok()
        .and_then(|root| crate::code_policy::pending_change(&root));
    if let Some(object) = report.as_object_mut() {
        object.insert("policy_pending".to_string(), serde_json::json!(pending));
    }
    report
}

/// The operator's answer to a policy file that differs from what they approved: take it as
/// the policy, or put the file back. Returns the report as it stands afterwards.
pub fn code_policy_pending(engine: &LlmEngine, accept: bool) -> Result<Value, String> {
    let root = crate::code_workspace::root(engine.db())?;
    if accept {
        crate::code_policy::accept_pending(&root)?;
        // An accepted file may name a level, and a level is its switches.
        if crate::code_policy::is_trusted(&root) {
            crate::code_policy::level(&root).apply(engine.db())?;
        }
    } else {
        crate::code_policy::discard_pending(&root)?;
    }
    Ok(code_effective_report(engine))
}

pub fn code_net_status(engine: &LlmEngine) -> Value {
    crate::code_proxy::note_watcher();
    let db = engine.db();
    let asks = crate::code_proxy::open_asks();
    let root = match crate::code_workspace::root(db) {
        Ok(root) => root,
        // No project folder named. There is nothing to show a policy for -- it lives in
        // the project's own file -- so the page says that rather than listing the starter
        // domains as though they applied to something.
        Err(_) => {
            return serde_json::json!({
                "root": Value::Null,
                "network": crate::code_sandbox::network_allowed(db),
                "allowed": Vec::<String>::new(),
                "starter": crate::code_proxy::STARTER_DOMAINS,
                "added": Vec::<String>::new(),
                "removed": Vec::<String>::new(),
                "pending": Vec::<String>::new(),
                "denied": Vec::<Value>::new(),
                "asks": asks,
            });
        }
    };
    let (added, removed) = crate::code_proxy::policy_lists(&root);
    serde_json::json!({
        "root": root.to_string_lossy(),
        "file": crate::code_proxy::POLICY_FILE,
        // Whether the switch is even on. An allowed-domain list is a confusing thing to
        // read while the sandbox has no network at all, so the page can say so.
        "network": crate::code_sandbox::network_allowed(db),
        // The merged, effective list -- what the proxy will actually say yes to.
        "allowed": crate::code_proxy::allowed(&root).into_iter().collect::<Vec<_>>(),
        // And the three sources it is made of, because only two of them can be edited.
        // A starter domain is removed by writing a `removed` row, not by deleting an
        // `added` one, and the page cannot offer the right button without knowing which
        // is which.
        "starter": crate::code_proxy::STARTER_DOMAINS,
        "added": added,
        "removed": removed,
        "pending": crate::code_proxy::pending(db),
        "denied": crate::code_proxy::denied(db),
        "asks": asks,
    })
}

/// Adds a domain to the project's policy -- the Settings page's twin of `aether1 code
/// net-allow <domain>`.
pub fn code_net_allow(engine: &LlmEngine, domain: &str) -> Result<Value, String> {
    let db = engine.db();
    let root = crate::code_workspace::root(db)?;
    crate::code_proxy::allow_domain(&root, domain)?;
    crate::code_proxy::clear_pending(db);
    Ok(code_net_status(engine))
}

/// Takes a domain back out. See `code_proxy::forget_domain` for why this can mean writing
/// a row rather than deleting one.
pub fn code_net_forget(engine: &LlmEngine, domain: &str) -> Result<Value, String> {
    let root = crate::code_workspace::root(engine.db())?;
    crate::code_proxy::forget_domain(&root, domain)?;
    Ok(code_net_status(engine))
}

/// Answers a card: allow this attempt, allow the domain for this project, or refuse.
///
/// The order matters and is the reason this is one function rather than two calls from the
/// frontend. For `project` the policy file is written *first* and the waiting connections
/// are released *second*, so a connection can never wake up, re-read the policy, and find
/// the domain not in it yet.
pub fn code_net_decide(engine: &LlmEngine, id: &str, decision: &str) -> Result<Value, String> {
    let choice = crate::code_proxy::Decision::from_key(decision).ok_or_else(|| {
        format!("{decision:?} is not a choice. The three are: once, project, deny")
    })?;
    // The host the card was about, taken from the open question rather than from the
    // frontend: an id names one question, and a host sent alongside it would be a second
    // claim about which one, which could disagree.
    let host = crate::code_proxy::open_asks()
        .into_iter()
        .find(|ask| ask.id == id)
        .map(|ask| ask.host)
        .ok_or_else(|| {
            "that question is no longer waiting -- it was answered elsewhere, or the \
             command gave up before anybody chose."
                .to_string()
        })?;

    if choice == crate::code_proxy::Decision::Project {
        let root = crate::code_workspace::root(engine.db())?;
        crate::code_proxy::allow_domain(&root, &host)?;
        crate::code_proxy::clear_pending(engine.db());
    }

    // Releases whatever is waiting. A `None` here means the question timed out between the
    // card being clicked and this line, which is reported rather than passed off as done:
    // for `project` the policy was still written, and saying "allowed" about a command
    // that has already failed would send the operator looking for output that never comes.
    let settled = crate::code_proxy::settle(id, choice).is_some();
    Ok(serde_json::json!({
        "host": host,
        "decision": choice.key(),
        "settled": settled,
        "status": code_net_status(engine),
    }))
}

/// Forgets the refusal log the Settings page shows.
pub fn code_net_clear_denied(engine: &LlmEngine) -> Value {
    crate::code_proxy::clear_denied(engine.db());
    crate::code_proxy::clear_pending(engine.db());
    code_net_status(engine)
}

/// The settings a save from the page may write: the ones the Settings pane and the HUD's
/// own switches send, and nothing else.
///
/// The settings table holds a good deal the page never sends -- the tools the operator has
/// said "always allow" to, the record that the starter command list was seeded, which of the
/// two local shapes an endpoint is driven as, the egress gate's allow list, pairing state.
/// The save route used to write whatever key it was handed, so anything that could reach it
/// could write those too, and several of them are the thing that decides what the companion
/// may do. They each have a command that validates what it is given; this is not it.
///
/// A key that is not here is refused by name and nothing in the payload is written, so a
/// control added to the pane without being added here fails the first time it is saved
/// rather than quietly not saving.
const PANE_SETTINGS: &[&str] = &[
    "agent_name",
    "answer_divert",
    "audio_input_device",
    "audio_input_label",
    "audio_output_device",
    "audio_output_label",
    "auto_speak",
    "autostart_app",
    "autostart_ollama",
    "code_perm_edit",
    "code_perm_github",
    "code_perm_internet",
    "code_perm_run",
    "code_perm_system",
    "code_run_allowlist",
    "code_run_network",
    "code_run_unconfined",
    "code_workspace_root",
    "color_theme",
    "command_allowlist",
    "custom_directive",
    "desktop_sprite_enabled",
    "doctor_self_repair",
    "enable_sfx",
    "graft_auto_refresh",
    "graft_track_all",
    "handoff_enabled",
    "handoff_flatten",
    "headphones_connected",
    "hotkey_handoff",
    "hotkey_toggle",
    "lan_autostart",
    "llm_api_key",
    "llm_endpoint",
    "llm_gateway_url",
    "llm_model",
    "llm_provider",
    "llm_reasoning",
    "local_only",
    "machine_kind",
    "machine_nickname",
    "ollama_idle_minutes",
    "operator_name",
    "persona_type",
    "quiet_hours_enabled",
    "quiet_hours_end",
    "quiet_hours_start",
    "review_rounds",
    "soundtrack_enabled",
    "soundtrack_volume",
    "stt_language",
    "stt_model_path",
    "tools_enabled",
    "tts_engine",
    "tts_local_voice",
    "tts_system_voice",
    "vault_journal",
    "vault_path",
    "voice_name",
    "voice_pitch_semitones",
    "voice_playback_rate",
    "voice_startup_audible",
    "web_search_enabled",
    llm::auto::ENABLED_SETTING,
    llm::auto::CLOUD_SETTING,
    llm::auto::DIRECT_SETTING,
    llm::GATEWAY_KEY_SETTING,
];

/// The switches among them that widen what the companion may do. The pane sends each as a
/// checkbox, so anything but a plain true or false is not the pane.
const PANE_SWITCHES: &[&str] = &[
    "code_perm_edit",
    "code_perm_github",
    "code_perm_internet",
    "code_perm_run",
    "code_perm_system",
    "code_run_unconfined",
    "handoff_enabled",
    "local_only",
    "tools_enabled",
    "web_search_enabled",
];

/// The two lists of programs. Bare names only, as `run_command` matches them: a path or a
/// name with arguments in it is not an entry the allowlist could ever honour.
const PANE_PROGRAM_LISTS: &[&str] = &["command_allowlist", "code_run_allowlist"];

/// Why this payload is not one the page's save may write, or Ok.
fn check_pane_settings(map: &serde_json::Map<String, Value>) -> Result<(), String> {
    let strangers: Vec<&str> = map
        .keys()
        .map(String::as_str)
        .filter(|key| !PANE_SETTINGS.contains(key))
        .collect();
    if !strangers.is_empty() {
        return Err(format!(
            "not saved: {} {} not something the Settings pane saves",
            strangers.join(", "),
            if strangers.len() == 1 { "is" } else { "are" }
        ));
    }
    for (key, value) in map {
        if PANE_SWITCHES.contains(&key.as_str()) && !value.is_boolean() {
            return Err(format!(
                "not saved: {key} is a switch and takes true or false"
            ));
        }
        if PANE_PROGRAM_LISTS.contains(&key.as_str()) {
            let names = value
                .as_array()
                .ok_or_else(|| format!("not saved: {key} takes a list of program names"))?;
            for name in names {
                let ok = name.as_str().is_some_and(|name| {
                    !name.is_empty()
                        && !name.contains(['/', '\\'])
                        && !name.chars().any(char::is_whitespace)
                });
                if !ok {
                    return Err(format!(
                        "not saved: {key} takes bare program names, and {name} is not one"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// What a provider's ledger row was recorded against: the key its replies were answered
/// with, and the address they came from.
///
/// Never stored anywhere -- it is built, compared against itself a few lines later, and
/// dropped. See `MemoryDb::forget_provider_headroom` for why the row is thrown away rather
/// than filed under this.
fn connection_identity(engine: &LlmEngine, provider: llm::Provider) -> String {
    let db = engine.db();
    let address = if provider == llm::Provider::Gateway {
        db.get_setting_string(llm::GATEWAY_URL_SETTING, "")
    } else {
        db.get_setting_string(&llm::endpoint_setting_for(provider), "")
    };
    format!("{address}\u{0}{}", llm::api_key_for(db, provider))
}

/// Every online provider's connection identity, to be compared across a save.
fn connection_identities(engine: &LlmEngine) -> Vec<(llm::Provider, String)> {
    llm::auto::online_providers()
        .map(|provider| (provider, connection_identity(engine, provider)))
        .collect()
}

pub fn save_settings(engine: &LlmEngine, settings: Value) -> Result<(), String> {
    let Some(map) = settings.as_object() else {
        return Err("settings payload must be a JSON object".to_string());
    };
    check_pane_settings(map)?;
    /* What every online provider's connection looked like before this save, so that the
    ones it changes can have their recorded allowance thrown away. A ledger row is filed
    under the provider, because the provider is all a response identifies -- so a key
    pasted in to replace one that ran out would inherit the exhausted key's allowance and
    Auto would go on keeping turns local for a window the new key never spent.

    Taken as a before-and-after over the whole list rather than hooked onto each of the
    four places a credential or address can be written. Those four are easy to write a
    fifth beside, and a fifth that forgot this line would be a bug visible only to somebody
    who had just paid for a new key. */
    let before = connection_identities(engine);
    /* Which provider this payload is about. Settings saves the provider and its details
    in one request, so the stored value is still the *previous* provider at this point and
    reading it here would file OpenAI's key under Anthropic. */
    let provider_key = map
        .get("llm_provider")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| engine.db().get_setting_string("llm_provider", "offline"));

    /* Which of the two local shapes the endpoint is being driven as, remembered before the
    write that could lose it. One address answers both Ollama's own API and an
    OpenAI-compatible one, so the stored provider is the only record of which -- and a
    picker that writes `llm_provider: "auto"` overwrites exactly that record. Without this,
    an operator on LM Studio who picks Auto has their local models listed and judged as
    Ollama's, which is the mislabel this codebase has already chased through six pull
    requests. See `llm::auto::LOCAL_SHAPE_SETTING`. */
    if matches!(provider_key.as_str(), "ollama" | "lmstudio") {
        engine
            .db()
            .set_setting(
                llm::auto::LOCAL_SHAPE_SETTING,
                &Value::from(provider_key.as_str()),
            )
            .map_err(|e| format!("could not remember the local server's shape: {e}"))?;
    }

    /* "Auto" arriving in the provider slot, translated at the door into the switch it
    means.

    A picker whose every other row is a provider and a model naturally saves Auto the same
    way -- `{llm_provider: "auto", llm_model: ""}` -- and that is a reasonable thing for a
    picker to do. But Auto is a decision about where a question goes rather than a place it
    can be sent, and letting the word live in the provider slot costs three things at once:
    `Provider::from_key` reads it as Offline, so the fallback for an unroutable turn becomes
    the offline persona's canned replies; the slot was the only record of which of the two
    local shapes the endpoint is being driven as; and the blank model wipes the model the
    operator had, so turning Auto off again leaves nothing named.

    So the word never reaches the database. The switch goes on, the provider slot keeps the
    local provider the turn would actually go to, and the blank model is dropped as the
    absence of a choice rather than a choice of nothing. Every form that only knows how to
    save a provider therefore works, and there is exactly one thing to read to find out
    whether Auto is on. */
    let means_auto = provider_key == llm::auto::PROVIDER_SPELLING;
    if means_auto {
        engine
            .db()
            .set_setting(llm::auto::ENABLED_SETTING, &Value::Bool(true))
            .map_err(|e| format!("could not turn the Auto router on: {e}"))?;
    }
    let provider_key = if means_auto {
        llm::auto::stored_provider(engine.db()).key().to_string()
    } else {
        provider_key
    };
    let provider = llm::Provider::from_key(&provider_key);

    for (key, value) in map {
        if means_auto {
            // The provider is written as the resolved one below rather than as the word,
            // and a blank model is not a model.
            if key == "llm_provider" {
                continue;
            }
            if key == "llm_model" && value.as_str().is_some_and(|model| model.trim().is_empty()) {
                continue;
            }
        }
        // A secret never goes in the settings table. It is handled below, through
        // `secrets`, and a plain `set_setting` here would write the sentinel the page
        // was given in place of the key -- storing the literal text of the dots.
        if crate::secrets::is_secret_name(key) {
            continue;
        }
        engine
            .db()
            .set_setting(key, value)
            .map_err(|e| format!("could not save setting {key:?}: {e}"))?;
    }

    if means_auto {
        engine
            .db()
            .set_setting("llm_provider", &Value::from(provider_key.as_str()))
            .map_err(|e| format!("could not store the provider behind Auto: {e}"))?;
    }

    /* The address and model are also filed under the provider they were typed for, so
    that trying a second server and coming back does not mean typing the first one's
    details in again. `llm_endpoint` and `llm_model` above are still the connection in
    use -- that is what the engine reads, and this does not change it. These are the
    form's memory of what each provider was last set to; see llm::endpoint_setting_for. */
    if provider != llm::Provider::Offline && provider != llm::Provider::Gateway {
        if let Some(endpoint) = map.get("llm_endpoint").and_then(Value::as_str) {
            if !endpoint.trim().is_empty() {
                engine
                    .db()
                    .set_setting(
                        &llm::endpoint_setting_for(provider),
                        &Value::from(endpoint.trim()),
                    )
                    .map_err(|e| format!("could not save the address for {provider_key}: {e}"))?;
            }
        }
    }
    if provider != llm::Provider::Offline {
        if let Some(model) = map.get("llm_model").and_then(Value::as_str) {
            if !model.trim().is_empty() {
                engine
                    .db()
                    .set_setting(
                        &llm::model_setting_for(provider),
                        &Value::from(model.trim()),
                    )
                    .map_err(|e| format!("could not save the model for {provider_key}: {e}"))?;
            }
        }
    }

    /* The gateway's key is its own: one gateway key stands in for every provider key
    behind it, so writing it into a provider slot would lose the thing and gain nothing.
    See llm::GATEWAY_KEY_SETTING. */
    if let Some(typed) = map.get(llm::GATEWAY_KEY_SETTING).and_then(Value::as_str) {
        if !crate::secrets::is_sentinel(typed) {
            crate::secrets::store(engine.db(), llm::GATEWAY_KEY_SETTING, typed);
        }
    }

    /* A key typed into the one box in Settings belongs to the provider it was typed for,
    which is what the quick brain picker needs and what the single shared slot made
    impossible: one box between eight providers meant switching from OpenAI to Claude
    carried the OpenAI key to Anthropic and got a 401 about an invalid key back.

    The sentinel is the page saying "the key you already have": `get_settings` sends it in
    place of a key the page may not see, and treating it as typed text would overwrite a
    real key with three dots and the word saved. An empty box is not the sentinel and does
    mean empty -- clearing the box is how a key is removed. */
    if let Some(typed) = map.get(llm::SHARED_KEY_SETTING).and_then(Value::as_str) {
        if !crate::secrets::is_sentinel(typed)
            && matches!(
                provider,
                llm::Provider::OpenAi
                    | llm::Provider::Groq
                    | llm::Provider::Gemini
                    | llm::Provider::Anthropic
            )
        {
            crate::secrets::store(engine.db(), &llm::key_setting_for(provider), typed);
            // The slot every provider used to share. Emptied rather than written: it is
            // read as a fallback by `api_key_for`, so a stale key left in it would answer
            // for a provider that has never been given one.
            crate::secrets::clear(engine.db(), llm::SHARED_KEY_SETTING);
        }
    }

    // Best-effort, and after everything else: a row that outlives its connection costs a
    // provider the operator may not be offered, but a failure to delete one must not cost
    // them the save they actually asked for.
    for (provider, was) in before {
        if connection_identity(engine, provider) != was {
            let _ = engine.db().forget_provider_headroom(provider.key());
        }
    }
    Ok(())
}

/// What the companion can currently do to the machine, and whether that is switched on.
/// The list is empty until the first tools are registered; the shape is stable from now
/// on so the UI and the prompt renderer can both be built against it.
pub fn tool_catalog(engine: &LlmEngine) -> Value {
    tools::catalog(engine.db(), tools::registry())
}

/// Opens the vault folder in the file manager on the machine actually running Aether1 --
/// the HUD's "which notes were loaded" caption exists precisely so there's somewhere to
/// point a click at. Over `--lan`, that's the server's machine, same as everything else
/// under [Local host] in IMPLEMENTATION.md's vocabulary table -- there is no way to hand a
/// folder-manager window to a remote browser, only to the desktop this process is on.
pub fn open_vault_folder(engine: &LlmEngine) -> Result<(), String> {
    crate::vault::open_folder(engine.db())
}

/// Every note in the vault, newest first, for the reader panel's list.
///
/// Read-only, all three of these. The vault is changed through the tools -- with the
/// consent path and undo behind them -- and a reader that could also write would be a
/// second door into the same folder that nothing had approved.
pub fn vault_notes(engine: &LlmEngine) -> Vec<crate::vault::reader::NoteSummary> {
    crate::vault::reader::notes(engine.db())
}

/// Every connector the operator has set up, with what each one last said it offered.
///
/// Read-only like the vault reader above, and for a narrower reason: the list is the
/// operator's own, so reading it is theirs, but *running* one is a tool call that goes
/// through the consent path like any other.
pub fn connectors(engine: &LlmEngine) -> Vec<crate::connectors::Server> {
    crate::connectors::load(engine.db())
}

/// Replaces the list of connectors.
pub fn save_connectors(
    engine: &LlmEngine,
    servers: Vec<crate::connectors::Server>,
) -> Result<Vec<crate::connectors::Server>, String> {
    // The tools and the approvals a connector already has are not the operator's to type
    // in: they are what the server said, and what the operator agreed to per tool. Carried
    // over here rather than taken from the request, so a page cannot pre-approve a tool by
    // posting a list that says it was already approved.
    let existing = crate::connectors::load(engine.db());
    let merged: Vec<crate::connectors::Server> = servers
        .into_iter()
        .map(|mut incoming| {
            if let Some(old) = existing.iter().find(|s| s.name == incoming.name) {
                // A connector whose command changed is a different program under the same
                // name, so what the old one offered and what it was allowed to do do not
                // carry over. Probing it again is what fills them back in.
                let same_program = old.command == incoming.command && old.args == incoming.args;
                incoming.tools = if same_program {
                    old.tools.clone()
                } else {
                    Vec::new()
                };
                incoming.allowed = if same_program {
                    old.allowed.clone()
                } else {
                    Vec::new()
                };
                incoming.status = if same_program {
                    old.status.clone()
                } else {
                    "not checked yet".to_string()
                };
                // What the server said about itself belongs to the program it said it
                // about, and so does the revision it was found speaking: a page cannot set
                // either, and a different program starts again from not knowing.
                incoming.env = if same_program {
                    old.env.clone()
                } else {
                    Default::default()
                };
                if same_program {
                    incoming.protocol = old.protocol.clone();
                    incoming.reported_name = old.reported_name.clone();
                    incoming.reported_version = old.reported_version.clone();
                } else {
                    incoming.protocol = String::new();
                    incoming.reported_name = String::new();
                    incoming.reported_version = String::new();
                }
            } else {
                incoming.tools = Vec::new();
                incoming.allowed = Vec::new();
                incoming.status = "not checked yet".to_string();
                incoming.protocol = String::new();
                incoming.reported_name = String::new();
                incoming.reported_version = String::new();
                incoming.env = Default::default();
            }
            incoming
        })
        .collect();
    crate::connectors::save(engine.db(), &merged)?;
    Ok(merged)
}

/// The recipes the pane offers, each marked with whether it is already added.
pub fn connector_recipes(engine: &LlmEngine) -> Vec<crate::connectors::recipes::RecipeView> {
    crate::connectors::recipes::view(&crate::connectors::load(engine.db()))
}

/// Adds one connector from a recipe. Pressing the button in the pane is the operator's own
/// consent; the model reaches the same code only through the `add_connector` tool, which
/// asks first.
pub fn add_connector_recipe(
    engine: &LlmEngine,
    id: &str,
    folder: Option<&str>,
) -> Result<crate::connectors::Server, String> {
    crate::connectors::add_from_recipe(engine.db(), id, folder)
}

/// Starts one connector, asks it what it offers, and remembers the answer.
pub fn probe_connector(
    engine: &LlmEngine,
    name: &str,
) -> Result<crate::connectors::Server, String> {
    crate::connectors::probe(engine.db(), name)
}

/// Runs one connector tool once, because the operator pressed Try in the settings pane.
///
/// Their own press is the say-so, so there is no consent card: this is the operator calling
/// the tool, not the AI proposing to. It runs in the same confined box the AI's call would
/// use, which is the whole point -- see `connectors::try_tool`.
pub fn try_connector_tool(
    engine: &LlmEngine,
    name: &str,
    tool: &str,
    arguments: &serde_json::Value,
) -> Result<crate::connectors::Attempt, String> {
    crate::connectors::try_tool(engine.db(), name, tool, arguments)
}

/// Says whether one tool of one connector may run without the operator being asked.
///
/// Per tool, never per connector and never for `use_connector` as a whole -- see
/// `Tool::pre_approved`. A tool the connector does not offer cannot be approved, so an
/// approval can never be waiting for a name to come into existence.
pub fn allow_connector_tool(
    engine: &LlmEngine,
    name: &str,
    tool: &str,
    allowed: bool,
) -> Result<crate::connectors::Server, String> {
    let db = engine.db();
    let mut servers = crate::connectors::load(db);
    let Some(server) = servers
        .iter_mut()
        .find(|s| s.name.eq_ignore_ascii_case(name))
    else {
        return Err(format!("no connector called {name}"));
    };
    // The tick means "this one may run without anybody being asked", and until now it could
    // be given to a tool nobody had ever seen run: Check proves only that a server can list
    // its tools, and a server whose every call throws passes it. The rule itself lives in
    // `connectors::may_allow`, beside the field it is about.
    crate::connectors::may_allow(server, tool, allowed)?;
    server.allowed.retain(|t| t != tool);
    if allowed {
        server.allowed.push(tool.to_string());
    }
    let updated = server.clone();
    crate::connectors::save(db, &servers)?;
    Ok(updated)
}

/// One note: its text, the links in it, and the notes pointing back at it.
pub fn vault_note(
    engine: &LlmEngine,
    name: &str,
) -> Result<crate::vault::reader::NoteView, String> {
    crate::vault::reader::read(engine.db(), name)
}

/// The operator's own edit to a note, from the Memories pane.
pub fn vault_save_note(
    engine: &LlmEngine,
    name: &str,
    content: &str,
) -> Result<crate::vault::Saved, String> {
    crate::vault::save_note(engine.db(), name, content)
}

/// Puts back what the last save from the pane replaced.
pub fn vault_restore_note(engine: &LlmEngine, name: &str) -> Result<crate::vault::Saved, String> {
    crate::vault::restore_note(engine.db(), name)
}

/// The operator keeping a note's text as it is on disk, after it was changed outside the app.
pub fn vault_seal_accept(engine: &LlmEngine, name: &str) -> Result<(), String> {
    crate::vault::seal::accept(engine.db(), name)
}

/// The operator putting back the sealed copy of a note changed outside the app.
pub fn vault_seal_restore(engine: &LlmEngine, name: &str) -> Result<(), String> {
    crate::vault::seal::restore(engine.db(), name)
}

/// The vault as a graph, for drawing.
pub fn vault_graph(engine: &LlmEngine) -> crate::vault::reader::Graph {
    crate::vault::reader::graph(engine.db())
}

/// Which notes are near this one in the vault's own link structure.
///
/// Backs both the `related_notes` tool and the Memories pane, so the companion and the
/// operator are reading the same graph rather than two walks that could disagree.
pub fn vault_related(
    engine: &LlmEngine,
    note: &str,
    depth: u32,
) -> Result<crate::vault::related::Related, String> {
    crate::vault::related::related(engine.db(), note, depth)
}

/// How two notes connect, as the shortest chain of `[[links]]` between them.
pub fn vault_between(engine: &LlmEngine, from: &str, to: &str) -> Result<Vec<String>, String> {
    crate::vault::related::between(engine.db(), from, to).map(|(_, _, route)| route)
}

/// What a look over the vault found, handed to the operator rather than to the model.
///
/// The same review `review_memory` gives the companion. One computation, so the Memories
/// pane and the companion cannot come to different conclusions about the same vault.
pub fn vault_review(engine: &LlmEngine) -> crate::vault::curator::Review {
    crate::vault::curator::review_vault(engine.db())
}

/// The same search the companion itself uses on the vault, handed to the operator.
///
/// Built into JSON here rather than derived on `search::Hit`, because the hit carries a
/// modified time that exists only to break ties between two equally good matches; it is
/// ranking machinery, not something the reader has any use for.
pub fn vault_search(engine: &LlmEngine, query: &str) -> Value {
    let results = crate::vault::search::search(engine.db(), query);
    serde_json::json!({
        "hits": results.hits.iter().map(|h| serde_json::json!({
            "note": h.note,
            "score": h.score,
            "heading": h.heading,
            "snippet": h.snippet,
        })).collect::<Vec<_>>(),
        "scanned": results.scanned,
        "partial": results.partial,
    })
}

/// The record of what the companion has actually done, newest first.
pub fn recent_actions(engine: &LlmEngine, limit: Option<u32>) -> Vec<ActionRecord> {
    engine
        .db()
        .recent_actions(limit.unwrap_or(50))
        .unwrap_or_default()
}

/// Actions waiting for the operator's answer.
pub fn pending_actions(engine: &LlmEngine) -> Vec<ActionRecord> {
    tools::consent::pending(engine.db(), tools::registry())
}

/// Approves and runs one proposed action.
///
/// `session_id` comes back so the caller knows whether the conversation that asked for this
/// can be resumed -- see `resume_after_action`, which is the half that makes an approved
/// tool worth approving.
/// `approver` is who tapped approve, by name -- `members::Caller::describe`. It used to be
/// the literal string "operator", which was true when there was only ever one person who
/// could tap it; in a house with several members, `action_log.approved_by` is the only
/// record of which of them did, and a column that says "operator" for all of them answers
/// the question it exists to answer with a shrug.
///
/// The tool runs in the space of the conversation that asked for it, not the approver's
/// (see `crate::spaces`). An admin approving a note Millie's companion proposed is saying
/// yes to *Millie's* note: it goes in Millie's vault, and a file tool it runs is fenced the
/// way Millie's turn was. Running it in the approver's space would put a member's words in
/// the owner's memory -- and let a member reach the owner's files by asking for something
/// that only needs approving.
///
/// And the conversation is resumed only by whoever it belongs to. When the approver is
/// somebody else, the answer the model gives once it can see the result is written into
/// that member's conversation before this returns, and the approver is told whose it was
/// rather than shown it -- approving a proposal is not a way to read somebody's chat.
pub fn approve_action(
    engine: &LlmEngine,
    id: i64,
    approver: &str,
    via: tools::consent::Approval,
) -> Result<Value, String> {
    let record = engine
        .db()
        .get_action(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no action {id}"))?;
    let theirs = record
        .session_id
        .as_deref()
        .map(crate::spaces::Space::of_key)
        .unwrap_or(crate::spaces::Space::Owner);
    let result = {
        let _speaking = crate::spaces::Speaking::begin(theirs.clone(), engine.db());
        let ctx = tools::ToolContext::new(engine.db());
        tools::consent::approve(tools::registry(), &ctx, id, approver, via)?
    };

    let mine = crate::spaces::current();
    let Some(key) = record.session_id else {
        return Ok(serde_json::json!({ "id": id, "result": result, "session_id": null }));
    };
    if theirs == mine {
        let session_id = mine.client_id(&key).map(str::to_string);
        return Ok(serde_json::json!({ "id": id, "result": result, "session_id": session_id }));
    }

    // On this thread, before answering the approver: the engine is borrowed, and an answer
    // that is still being written when the approver's screen says "done" would be read by
    // the member as the companion ignoring the result.
    let whose = theirs.describe(engine.db());
    {
        let _speaking = crate::spaces::Speaking::begin(theirs, engine.db());
        if let Err(e) = resume_after_action(engine, id, &mut |_| {}, &mut |_| {}) {
            eprintln!(
                "[AETHER1] Could not hand action {id}'s result back to its conversation: {e}"
            );
        }
    }
    Ok(serde_json::json!({
        "id": id,
        "result": result,
        "session_id": null,
        "answered_in": whose,
    }))
}

/// Records the operator's answer to a question the companion asked them.
///
/// Only the conversation the question was asked in can answer it, and nobody else -- not
/// even someone who may approve things. Approving is a decision about the machine and an
/// admin can make it for a member; an answer is the member's own words, and a question
/// put to Millie in Millie's conversation is not one the owner may answer *as* her. (Anyone
/// who could see it can still decline it, as with any card.) The same check
/// `resume_after_action` makes, made first, so a refused answer saves nothing.
///
/// The model is handed the answer by `resume_after_action` -- the caller does that once this
/// returns, exactly as it does after an approval.
pub fn answer_question(
    engine: &LlmEngine,
    id: i64,
    answer: &str,
    answerer: &str,
) -> Result<Value, String> {
    let record = engine
        .db()
        .get_action(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no action {id}"))?;
    let Some(key) = record.session_id else {
        return Err("that question was not asked in a conversation".to_string());
    };
    let mine = crate::spaces::current();
    if crate::spaces::Space::of_key(&key) != mine {
        return Err(
            "that question was put to somebody else, so only they can answer it".to_string(),
        );
    }
    let result = tools::consent::answer(engine.db(), id, answer, answerer)?;
    Ok(serde_json::json!({
        "id": id,
        "result": result,
        "session_id": mine.client_id(&key),
    }))
}

/// Hands an approved action's output back to the model that asked for it, and streams the
/// answer it gives once it can finally see the result.
///
/// This closes the gap that made the whole approval mechanism pointless. `approve` ran the
/// tool and returned its output to the frontend, which printed it into the approval card
/// and stopped. The model's own tool result had been the string
/// `PROPOSED (id N): ... Do not assume it happened` -- so it answered from memory, and the
/// real answer sat on screen underneath, in the one place nothing would ever read it. An
/// operator watched their companion search the web competently and then say it had no
/// way to know.
///
/// The envelope is `protocol::format_results`, the same one the tool loop uses for a call
/// that needed no approval, so a model cannot tell the two apart -- which is the point.
/// Like the loop, it is transient: only the reply is stored, never the envelope, so the
/// transcript reads as the conversation looked rather than carrying a synthetic operator
/// turn full of search results.
pub fn resume_after_action(
    engine: &LlmEngine,
    id: i64,
    sink: llm::Sink,
    thought: llm::Sink,
) -> Result<Value, String> {
    let record = engine
        .db()
        .get_action(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no action {id}"))?;

    if record.status != llm::ActionStatus::Executed {
        return Err(format!(
            "action {id} is {}, so it has no output to hand back",
            record.status.as_str()
        ));
    }
    let Some(result) = record.result else {
        return Err(format!("action {id} recorded no output"));
    };
    // Proposed outside a chat -- from the CLI, or by a build old enough not to have
    // recorded where it came from. There is no conversation to resume, and inventing one
    // would put somebody else's search results into whichever session happened to be open.
    let Some(session_id) = record.session_id else {
        return Err(format!("action {id} was not proposed in a conversation"));
    };
    // Stored under the key that says whose conversation it is (`crate::spaces`), and only
    // that space may carry it on: resuming feeds the model that conversation's history and
    // returns its answer, so resuming somebody else's would be reading their chat.
    if crate::spaces::Space::of_key(&session_id) != crate::spaces::current() {
        return Err(format!(
            "action {id} was asked for in somebody else's conversation, so only they can carry it on"
        ));
    }
    let client_id = crate::spaces::current()
        .client_id(&session_id)
        .unwrap_or_default()
        .to_string();
    valid_session_id(Some(client_id))?;

    // The answer that follows is grounded in this output, so it is numbered as a source of
    // that turn like any result the tool loop runs itself -- see `sources::carry`.
    tools::sources::carry(&record.tool, &record.args, &result);
    let results = vec![(record.tool, Ok(result))];
    answer_from_results(engine, &session_id, &results, sink, thought)
}

/// One model turn answered from tool output the model did not just ask for, stored as only
/// the reply. Shared by the two ways such output arrives: an approved action, and the steps
/// of a turn that was interrupted. The caller has already `carry`d each result that should
/// be numbered as a source.
fn answer_from_results(
    engine: &LlmEngine,
    session_id: &str,
    results: &[(String, Result<String, String>)],
    sink: llm::Sink,
    thought: llm::Sink,
) -> Result<Value, String> {
    let envelope = tools::protocol::format_results(results);
    let mut reasoning = String::new();
    let mut tapped = |delta: &str| {
        reasoning.push_str(delta);
        thought(delta);
    };
    let reply =
        engine.generate_response_streamed_with_media(&envelope, session_id, &[], sink, &mut tapped);
    tools::sources::drop_carried();
    let cited = tools::sources::cited_in(&reply);
    tools::sources::taken();
    let agent_name = engine.agent_name();
    /* Stripped before storing, like the ordinary answer path above. Missed in the first cut
    and found by `check_traces_not_stored.sh` the day it was written: an answer the companion
    gave after an approved action carries the audit's verdict and every trace line of that
    turn, and stored with them it comes back next turn as the model's own words. */
    engine.add_message(
        session_id,
        &agent_name.to_lowercase(),
        &tools::sources::for_storage(&tools::protocol::without_trace_lines(&reply), &cited),
    );

    Ok(serde_json::json!({
        "reply": reply,
        "reasoning": reasoning,
        "agent_name": agent_name,
        "sources": tools::sources::to_json(&cited),
    }))
}

/// What the log says a tool did, in words a model can answer from.
///
/// A step the crash caught in the middle has no result: it was started and never finished,
/// and whether it took effect is not something the machine knows. It is handed over as
/// exactly that, never as success and never as nothing -- the model would otherwise either
/// claim the work was done or do it a second time.
fn step_outcome(step: &llm::ActionRecord) -> Result<String, String> {
    match step.status {
        llm::ActionStatus::Executed => Ok(step.result.clone().unwrap_or_default()),
        llm::ActionStatus::Failed => Err(step
            .result
            .clone()
            .unwrap_or_else(|| "it failed".to_string())),
        // The operator's decision is part of what happened. Left out, the model sees only
        // the earlier results and asks for the declined thing again.
        llm::ActionStatus::Rejected => Err(format!(
            "the operator declined it ({}). Do not ask for it again unless they do.",
            step.result.as_deref().unwrap_or("declined")
        )),
        llm::ActionStatus::Undone => Err(
            "it ran, and the operator then undid it. Do not do it again unless they ask."
                .to_string(),
        ),
        _ => Err(
            "it was started when the app stopped and never finished, so it is not known \
                  whether it took effect. Say so rather than assuming either way."
                .to_string(),
        ),
    }
}

/// Whether this conversation has a question that tools were run for and nobody answered --
/// what a crash, a closed laptop or a restarted model server leaves behind -- and what
/// they did. Nothing is run to find out: it reads the log.
///
/// A turn still being answered right now is not interrupted, and says nothing here.
pub fn interrupted_turn(engine: &LlmEngine, session_id: Option<String>) -> Result<Value, String> {
    let key = crate::spaces::current().storage_key(&valid_session_id(session_id)?);
    if engine.turn_in_flight(&key) {
        return Ok(serde_json::json!({ "interrupted": false }));
    }
    let Some(turn) = engine
        .db()
        .interrupted_turn(&key)
        .map_err(|e| e.to_string())?
    else {
        return Ok(serde_json::json!({ "interrupted": false }));
    };
    let steps: Vec<Value> = turn
        .steps
        .iter()
        .map(|s| {
            serde_json::json!({
                "tool": s.tool,
                "status": s.status.as_str(),
            })
        })
        .collect();
    Ok(serde_json::json!({
        "interrupted": true,
        "asked": turn.asked,
        "asked_at": turn.asked_at,
        "steps": steps,
    }))
}

/// Carries an interrupted turn on: hands what its tools already did back to the model and
/// stores the answer. **Re-runs none of the steps that finished** -- not a read, not a
/// write -- so a step that finished stays finished and is never paid for twice. (The model
/// may still ask for a *new* tool call to answer, as in any turn; that is a new step, not a
/// repeat.) The answer is stored the way any other is; the results themselves are
/// transient, like the tool loop's.
pub fn resume_interrupted_turn(
    engine: &LlmEngine,
    session_id: Option<String>,
    sink: llm::Sink,
    thought: llm::Sink,
) -> Result<Value, String> {
    let key = crate::spaces::current().storage_key(&valid_session_id(session_id)?);
    if engine.turn_in_flight(&key) {
        return Err("This conversation is still being answered.".to_string());
    }
    let turn = engine
        .db()
        .interrupted_turn(&key)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "There is no interrupted turn to carry on.".to_string())?;
    let mut results = Vec::with_capacity(turn.steps.len());
    for step in &turn.steps {
        let outcome = step_outcome(step);
        if let Ok(text) = &outcome {
            tools::sources::carry(&step.tool, &step.args, text);
        }
        results.push((step.tool.clone(), outcome));
    }
    answer_from_results(engine, &key, &results, sink, thought)
}

/// Reverses an action that ran.
///
/// In the space the action ran in, for the reason `approve_action` gives: undoing Millie's
/// note has to look for it in Millie's vault.
pub fn undo_action(engine: &LlmEngine, id: i64) -> Result<Value, String> {
    let theirs = engine
        .db()
        .get_action(id)
        .ok()
        .flatten()
        .and_then(|record| record.session_id)
        .map(|key| crate::spaces::Space::of_key(&key))
        .unwrap_or(crate::spaces::Space::Owner);
    let _speaking = crate::spaces::Speaking::begin(theirs, engine.db());
    let ctx = tools::ToolContext::new(engine.db());
    let result = tools::consent::undo(tools::registry(), &ctx, id)?;
    Ok(serde_json::json!({ "id": id, "result": result }))
}

/// Declines one proposed action.
pub fn reject_action(engine: &LlmEngine, id: i64) -> Result<(), String> {
    tools::consent::reject(engine.db(), id)
}

/// Adds or removes a tool from the list the operator has stopped being asked about.
pub fn set_always_allowed(engine: &LlmEngine, tool: String, allowed: bool) -> Result<(), String> {
    tools::consent::set_always_allowed(engine.db(), tools::registry(), &tool, allowed)
}

/// Adds or removes a tool from the list that may only be approved by a press at this
/// machine. `via` is how *this* request arrived, because switching the requirement on is
/// itself something only a press may do.
pub fn set_press_only(
    engine: &LlmEngine,
    tool: String,
    required: bool,
    via: tools::consent::Approval,
) -> Result<(), String> {
    tools::consent::set_press_only(engine.db(), tools::registry(), &tool, required, via)
}

/// What the selected persona reads without asking, and the folders the operator has added
/// to that.
///
/// Reported for the *selected* persona rather than a named one, for the same reason
/// `ToolContext::new` reads it from settings: there is one answer to "which persona is
/// running", and a panel that let you edit a different one's field than the one in use
/// would be a setting that appears not to work.
pub fn persona_access(engine: &LlmEngine) -> Value {
    let db = engine.db();
    let key = db.get_setting_string("persona_type", "default");
    let persona = llm::Persona::from_key(&key);
    serde_json::json!({
        "persona": persona.key(),
        "speciality": persona.short_name(),
        "declared_field": persona.domain().field(),
        "extra_roots": tools::domain::extra_roots(db, &persona),
        "max_extra_roots": tools::domain::MAX_EXTRA_ROOTS,
    })
}

/// Replaces the folders in the selected persona's field.
///
/// Returns what was accepted and what was refused rather than failing on the first bad
/// entry: someone correcting four folders should not lose the three that were right because
/// of the one that was mistyped.
pub fn set_persona_access(engine: &LlmEngine, paths: Vec<String>) -> Result<Value, String> {
    let db = engine.db();
    let key = db.get_setting_string("persona_type", "default");
    let persona = llm::Persona::from_key(&key);
    let (accepted, refused) = tools::domain::set_extra_roots(db, &persona, &paths)?;
    Ok(serde_json::json!({
        "persona": persona.key(),
        "speciality": persona.short_name(),
        "accepted": accepted,
        "refused": refused,
    }))
}

/// The chin bar's STATIC/FLOW state: whether hand-offs are on, and the line the selected
/// avatar belongs to. A `group` of null is what hides the toggle -- an avatar that belongs
/// to no line has nothing to flow to.
///
/// Shared by both transports so the browser HUD shows the same switch the native window
/// does; it used to exist only as a Tauri command, which left the toggle permanently
/// hidden in a browser rather than merely inactive.
pub fn flow_mode(engine: &LlmEngine) -> Value {
    let db = engine.db();
    let persona = llm::Persona::from_key(&db.get_setting_string("persona_type", "default"));
    let picked = llm::flow::line(db);
    serde_json::json!({
        "enabled": llm::flow::enabled(db),
        // The line hand-offs may move within: the one picked whole if there is one, and
        // otherwise the one the selected avatar belongs to.
        "group": picked.or_else(|| persona.group()),
        // Which of those two it is. `line` is what the Avatars pane draws as picked, and
        // it is what survives a hand-off -- `group` follows the avatar once it moves.
        "line": picked,
        // The lines that can be picked whole, so the pane offers the ones that can
        // actually pass a question around rather than every cast in the catalogue. The
        // eXcelsior Class (no personas yet) and Trace Protocols (one) are not in here.
        "lines": llm::Persona::flow_lines(),
    })
}

pub fn set_flow_mode(engine: &LlmEngine, enabled: bool) -> Result<(), String> {
    llm::flow::set_enabled(engine.db(), enabled)
}

/// Pick a whole line, or release it with `None`, and report the state the chin bar and the
/// Avatars pane should now show. `persona` is set when picking moved the operator to the
/// line's anchor, so the HUD knows to wear that avatar; it is null when they were already
/// standing inside the line.
pub fn set_flow_line(engine: &LlmEngine, line: Option<String>) -> Result<Value, String> {
    let db = engine.db();
    let moved = llm::flow::set_line(db, line.as_deref())?;
    let mut state = flow_mode(engine);
    state["persona"] = match &moved {
        Some(p) => Value::String(p.key().to_string()),
        None => Value::Null,
    };
    state["agent_name"] = match &moved {
        Some(p) => Value::String(p.avatar().unwrap_or("AETHER").to_string()),
        None => Value::Null,
    };
    Ok(state)
}

/// Shared by the Tauri `generate_speech_rust` command and the axum server's TTS-bundling
/// logic in /api/chat and /api/agent/genesis. Engine and voices come from settings, so the
/// operator's choice of local-or-cloud applies wherever speech is produced.
pub fn synthesize_speech(
    engine: &LlmEngine,
    text: &str,
    voice: Option<&str>,
) -> Result<PathBuf, String> {
    let db = engine.db();
    let cache_dir = project_root().join("backend").join("audio_cache");
    let configured_voice = db.get_setting_string("voice_name", llm::DEFAULT_VOICE);
    let configured_local_voice = db.get_setting_string("tts_local_voice", "");
    let system_voice = db.get_setting_string("tts_system_voice", "");

    // The voice belongs to the avatar. Resolving it here, from whichever persona is
    // selected at the moment of speech, is what makes that true for every way the avatar
    // can change -- picked in Settings, forged from a purpose, handed over mid-conversation
    // by flow mode -- without any of them having to remember to write a voice setting, and
    // without overwriting the operator's own choice, which is still what a persona with no
    // voice of its own speaks in. An explicit `voice` argument (the voice test) still wins.
    // The operator can disagree with the identity table's choice, one avatar at a time
    // (persona_voice::set, from the avatar's own pane in Settings); `cloud_voice` and
    // `local_voice` answer with that choice where there is one and the table's where there
    // is not, so nothing below has to know which of the two it got.
    let persona_key = db.get_setting_string("persona_type", "default");
    let persona_voice = voice
        .map(str::to_string)
        .or_else(|| crate::persona_voice::cloud_voice(db, &persona_key))
        .unwrap_or(configured_voice);
    // Piper speaks a model file rather than a voice name, so an identity's local voice is
    // only usable once that model is on disk. A persona whose voice has not been downloaded
    // speaks in the one the operator installed rather than failing to speak at all.
    let local_voice = crate::persona_voice::local_voice(db, &persona_key)
        .and_then(|name| llm::tts::installed_catalogue_voice(&name))
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or(configured_local_voice);

    // Cloud speech is an explicit choice. Auto tries the system voice, then an installed
    // local model; local-only mode overrides any cloud choice with system speech.
    let local_only = crate::local_only::enabled(db);
    let tts_engine =
        llm::TtsEngine::from_key(&db.get_setting_string("tts_engine", "os")).resolve(local_only);

    // How the operator says the words, applied on the way to whichever engine speaks. It is
    // read here, per clip, rather than held anywhere: the list is edited in Settings while
    // the app is running, and the loop this feature lives or dies by is type it, press the
    // test, listen.
    let speller = crate::speech_words::speller(db);

    llm::generate_speech_with(
        &cache_dir,
        text,
        tts_engine,
        Some(&persona_voice),
        Some(&local_voice),
        Some(&system_voice),
        &speller,
    )
    .map_err(|why| {
        if local_only {
            format!(
                "{} ({why})",
                crate::local_only::refusal("the cloud voice was not used")
            )
        } else {
            why
        }
    })
}

/// Where the voice stands: what can speak, what can listen, and what to do about either.
/// Settings are read here so both transports get the same answer from the same source.
/// Whether AETHER1 itself is working, for the HUD's Diagnostics panel and for the HTTP route
/// behind it. `facts` carries what only the caller knows -- the desktop process fills it in,
/// a browser-served HUD passes what it can and the report says which rows nobody could answer.
pub fn doctor_report(engine: &LlmEngine, facts: crate::doctor::Facts) -> Value {
    let (observation, health) = crate::doctor::report(engine.db(), &facts);
    serde_json::json!({ "health": health, "observation": observation })
}

/// Makes one repair, having been asked to by a person pressing the button for it.
///
/// The names arrive as the strings the report handed out, and an unknown one is refused rather
/// than guessed at: this function's whole job is acting on the machine, and there is no shape
/// of "near enough" worth having here.
pub fn doctor_repair(
    engine: &LlmEngine,
    check: &str,
    repair: &str,
    in_app: Option<crate::doctor::InAppRepair>,
) -> Result<Value, String> {
    let check_id = crate::doctor::CheckId::from_key(check)
        .ok_or_else(|| format!("there is no check called {check:?}"))?;
    let repair_id: crate::doctor::RepairId = serde_json::from_value(serde_json::json!(repair))
        .map_err(|_| format!("there is no repair called {repair:?}"))?;

    // The repair the report offered for this check, recomputed from a fresh probe: a button
    // pressed ten minutes after the panel was drawn must not act on what was true then.
    let (observation, _) = crate::doctor::report(engine.db(), &crate::doctor::Facts::default());
    let offered = crate::doctor::repair_for(check_id, &observation);
    match offered {
        Some(offered) if offered.id == repair_id => {}
        Some(_) | None => {
            return Err(format!(
                "{} is not what AETHER1 would repair about {} now -- press Diagnose again and \
                 read what it says.",
                repair,
                check_id.title()
            ))
        }
    }

    let outcome = crate::doctor::apply_with(engine, check_id, repair_id, in_app)?;
    serde_json::to_value(outcome).map_err(|e| e.to_string())
}

/// Fixes everything AETHER1 can fix about itself, because somebody pressed the one button
/// that says so.
///
/// The button rather than the switch: this is the attended path, and pressing it is the
/// go-ahead for the whole pass in the same way pressing one repair is the go-ahead for that
/// repair. The unattended path is `SELF_REPAIR_SETTING` and lives in main.rs's startup
/// thread; it reaches the same `doctor::attend`, so there is one behaviour and not two.
pub fn doctor_attend(
    engine: &LlmEngine,
    facts: crate::doctor::Facts,
    in_app: Option<crate::doctor::InAppRepair>,
) -> Result<Value, String> {
    let attended = crate::doctor::attend(engine, &facts, in_app);
    serde_json::to_value(attended).map_err(|e| e.to_string())
}

/// Runs diagnostics and returns a structured report with simplified output.
/// Includes:
/// - Simplified voice-over format
/// - Status (NOMINAL|WARNING|CRITICAL)
/// - Filtered metrics (only those >75% usage/load)
/// - Deduplicated error logs with counts
/// - Flag for repair agent availability
pub fn run_diagnostics_rust(engine: &LlmEngine) -> Value {
    use std::collections::HashMap;

    let db = engine.db();
    let telemetry = llm::Telemetry::snapshot();
    let machine_nickname = db.get_setting_string("machine_nickname", "");
    let machine = crate::profile::machine_description(db);

    // Simplified voice-over
    let voice_over = if !machine_nickname.is_empty() {
        format!("Diagnostics for {}", machine_nickname)
    } else {
        format!("Diagnostics for {}", machine)
    };

    // Determine status based on telemetry
    let status = if telemetry.cpu_percent > 85.0 || telemetry.ram_percent > 90.0 {
        if telemetry.cpu_percent > 95.0 || telemetry.ram_percent > 95.0 {
            "CRITICAL"
        } else {
            "WARNING"
        }
    } else {
        "NOMINAL"
    };

    // Filter metrics - only show those >75%
    let mut filtered_metrics = serde_json::json!({});

    if telemetry.cpu_percent > 75.0 {
        filtered_metrics["cpu_percent"] =
            serde_json::json!(format!("{:.1}%", telemetry.cpu_percent));
    }

    if telemetry.ram_percent > 75.0 {
        filtered_metrics["ram_percent"] =
            serde_json::json!(format!("{:.1}%", telemetry.ram_percent));
    }

    if telemetry.disk_percent > 75.0 {
        filtered_metrics["disk_percent"] =
            serde_json::json!(format!("{:.1}%", telemetry.disk_percent));
    }

    // Get and deduplicate error logs
    let error_logs = crate::watchers::events::sweep().unwrap_or_default();
    let mut deduplicated_errors: HashMap<String, usize> = HashMap::new();
    let mut first_error_per_message: HashMap<String, crate::watchers::events::Event> =
        HashMap::new();

    for event in error_logs {
        let count = deduplicated_errors.entry(event.text.clone()).or_insert(0);
        *count += 1;
        first_error_per_message
            .entry(event.text.clone())
            .or_insert(event);
    }

    let deduplicated: Vec<Value> = deduplicated_errors
        .iter()
        .map(|(text, count)| {
            if let Some(event) = first_error_per_message.get(text) {
                serde_json::json!({
                    "when": event.when,
                    "source": event.source,
                    "text": text,
                    "count": count,
                })
            } else {
                serde_json::json!({
                    "text": text,
                    "count": count,
                })
            }
        })
        .collect();

    let suggest_repair_agent = !deduplicated.is_empty();

    serde_json::json!({
        "voice_over": voice_over,
        "status": status,
        "machine_name": machine,
        "machine_nickname": machine_nickname,
        "metrics": filtered_metrics,
        "error_logs": deduplicated,
        "suggest_repair_agent": suggest_repair_agent,
        "uptime": telemetry.uptime,
    })
}

pub fn voice_advice(engine: &LlmEngine) -> crate::voice_setup::VoiceAdvice {
    let db = engine.db();
    let local_only = crate::local_only::enabled(db);
    crate::voice_setup::advise(
        db.get_setting_bool("auto_speak", true),
        &db.get_setting_string("tts_engine", "os"),
        &db.get_setting_string("tts_local_voice", ""),
        &db.get_setting_string("stt_model_path", ""),
        local_only,
    )
}

/// What this machine still needs before it can write code offline, and the commands to do
/// it with.
///
/// The facts the advisor needs are gathered here rather than inside it -- a fresh probe of
/// the machine, how much memory it has, whether local-only mode is on, and which agent
/// commands are on the PATH -- for the reason `setup_advice` does the same: it keeps
/// `code_setup::advise` a pure function, and "no coding agent installed" is exactly the
/// state the machine running the tests is never in.
pub fn code_advice(engine: &LlmEngine) -> crate::code_setup::CodingAdvice {
    let scan = model_scanner::scan_all();
    let ram_total_gb = llm::Telemetry::snapshot().ram_total_gb;
    // What AETHER1 itself runs on, but only when that is a model on this machine: on a
    // cloud provider none of what the panel says about the tool protocol applies, and
    // naming a cloud model there would be advice about the wrong thing.
    let db = engine.db();
    let provider = db.get_setting_string("llm_provider", "offline");
    let own_model = db.get_setting_string("llm_model", "");
    let own_model = matches!(provider.as_str(), "ollama" | "lmstudio").then_some(own_model);
    let preferred_model = db.get_setting_string("code_model_preference", "");

    crate::code_setup::advise(
        &scan,
        ram_total_gb,
        crate::gpu::cached(),
        crate::local_only::enabled(db),
        crate::code_setup::AgentsFound::probe(),
        own_model.as_deref(),
        Some(&preferred_model),
    )
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LocalModelChoice {
    pub name: String,
    pub endpoint: String,
    pub provider: String,
    pub server: String,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
}

/// Every downloaded model found across the responding local servers, with metadata the
/// provider reports instead of estimates inferred from a tag.
pub fn code_local_models() -> Vec<LocalModelChoice> {
    let scan = model_scanner::scan_all();
    let mut choices = Vec::new();
    for server in scan.local_servers {
        for name in server.models {
            let capability = (server.api == model_scanner::LocalApi::Native)
                .then(|| llm::providers::ollama_capability(&server.endpoint, &name))
                .flatten();
            choices.push(LocalModelChoice {
                name,
                endpoint: server.endpoint.clone(),
                provider: server.provider_key.to_string(),
                server: server.label.clone(),
                parameter_size: capability
                    .as_ref()
                    .and_then(|info| info.parameter_size.clone()),
                quantization: capability
                    .as_ref()
                    .and_then(|info| info.quantization.clone()),
            });
        }
    }
    choices.sort_by(|a, b| a.name.cmp(&b.name).then(a.endpoint.cmp(&b.endpoint)));
    choices.dedup_by(|a, b| a.name == b.name && a.endpoint == b.endpoint);
    choices
}

/// Every job a model can be earmarked for, and what each runs on. One read for one pane.
pub fn task_seats(engine: &LlmEngine) -> Vec<crate::llm::seats::Seat> {
    crate::llm::seats::listing(engine.db())
}

/// What a seat may be set to, and where that list came from.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SeatChoices {
    /// The server these jobs actually run against, so the pane can say so.
    pub endpoint: String,
    pub models: Vec<String>,
}

/// The models a job can be earmarked to, from **the one endpoint these jobs use**.
///
/// Not every local server that answers. `eyes::look` probes `models_at(endpoint)` for the
/// endpoint the turn is on and `auto`'s judge checks its own installed list, so a name that
/// exists only on some other server would be stored, offered, and then silently ignored at
/// the moment it mattered -- the job falling back instead, with nothing said. A list that
/// cannot be honoured is worse than a shorter one.
pub fn task_seat_choices(engine: &LlmEngine) -> SeatChoices {
    let endpoint = crate::llm::remembered_endpoint(engine.db(), crate::llm::Provider::Ollama);
    let models = crate::model_scanner::models_at(&endpoint).unwrap_or_default();
    SeatChoices { endpoint, models }
}

/// Earmarks a model for a job, or clears it. Refuses a job whose pick is made elsewhere --
/// see `llm::seats` for why that is a refusal rather than a second place to store it.
pub fn set_task_model(engine: &LlmEngine, kind: &str, model: Option<&str>) -> Result<(), String> {
    let kind =
        crate::llm::seats::Kind::from_key(kind).ok_or_else(|| format!("no job called {kind:?}"))?;
    crate::llm::seats::set(engine.db(), kind, model)
}

/// Selects a coding model only from models the local server currently reports as installed.
pub fn code_set_model_preference(engine: &LlmEngine, model: &str) -> Result<(), String> {
    let model = model.trim();
    if !code_local_models()
        .iter()
        .any(|choice| choice.name == model)
    {
        return Err("Choose a model currently installed on a local server.".to_string());
    }
    engine
        .db()
        .set_setting("code_model_preference", &serde_json::json!(model))
        .map_err(|e| format!("could not save the coding model choice: {e}"))
}

/// Puts a question to the coding model and streams the answer back.
///
/// The server and the model are found the same way the panel finds them -- one scan, the
/// server with models on it, the best coding model already downloaded -- rather than from
/// the `llm_provider` and `llm_model` settings. Those name what the *companion* runs on,
/// which is a different model for a different job and is frequently a cloud one; asking a
/// paid API a question the operator opened this panel to keep local would be the wrong
/// answer in the most expensive possible way.
pub fn code_chat_ask(
    engine: &LlmEngine,
    prompt: &str,
    task: Option<&str>,
    sink: llm::Sink,
) -> Result<crate::code_chat::CodeReply, String> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err("Nothing to ask.".to_string());
    }
    // Which piece of work this belongs to, before anything is scanned or asked: a question
    // aimed at a task that has been deleted is refused here rather than landing in whichever
    // conversation happens to be in focus.
    let task = crate::code_tasks::resolve(engine.db(), task)?;

    let scan = model_scanner::scan_all();
    let server = scan
        .local_servers
        .iter()
        .find(|server| !server.models.is_empty())
        .ok_or_else(|| {
            "No AI is running on this computer, so there is nothing here to ask. Open The \
             Brain and set a server up first."
                .to_string()
        })?;

    let advice = code_advice(engine);
    let chosen = task_model_on(engine, &task, &server.models, &advice);
    if !chosen.from_seat && !advice.model_installed {
        return Err(no_coding_model(&advice));
    }

    let os = llm::Telemetry::snapshot().os_name;
    let mut reply = crate::code_chat::ask_in_session(
        engine.db(),
        &server.endpoint,
        server.api,
        &chosen.model,
        &os,
        prompt,
        sink,
        &task.session(),
    )?;
    reply.model = chosen.model;
    reply.model_note = chosen.note;
    Ok(reply)
}

/// The refusal both turn paths give when there is no coding model to fall back on.
fn no_coding_model(advice: &crate::code_setup::CodingAdvice) -> String {
    format!(
        "No coding model is downloaded yet. {} is the one for this machine -- download it \
         from the coding panel under The Brain, and this will use it.",
        advice.model
    )
}

/// The models on the server the coding panel puts its turns to: the first local server that
/// has any, which is the one `code_setup::advise` judges `model_installed` against and the
/// one `code_chat_ask` asks. A seat pick is checked against this list and no other, so a
/// name that exists only on some other server is not sent to this one.
fn coding_server_models(scan: &model_scanner::ScanResult) -> Vec<String> {
    scan.local_servers
        .iter()
        .find(|server| !server.models.is_empty())
        .map(|server| server.models.clone())
        .unwrap_or_default()
}

/// What the engine's own model server has: the scanned server on the port `llm_endpoint`
/// names. The engine dials that address, not the first server the scan found, so a seat
/// model is only honoured when the server it will actually reach has it -- with Ollama and
/// LM Studio both running, the first one found may not be the one configured.
///
/// The scan only knows this machine's ports, so an endpoint elsewhere on the network, or one
/// that will not parse, has nothing to check against and gets an empty list: the task falls
/// back to the coding model rather than asking a server for a model it may not have.
fn engine_server_models(scan: &model_scanner::ScanResult, endpoint: &str) -> Vec<String> {
    let Ok(parsed) = url::Url::parse(endpoint.trim()) else {
        return Vec::new();
    };
    let on_this_machine = match parsed.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    let Some(port) = parsed.port_or_known_default() else {
        return Vec::new();
    };
    if !on_this_machine {
        return Vec::new();
    }
    scan.local_servers
        .iter()
        .find(|server| server.port == port)
        .map(|server| server.models.clone())
        .unwrap_or_default()
}

/// Which model this task's next turn goes to: the one earmarked for its kind when the server
/// has it, the coding model otherwise. See `code_tasks::choose_model`.
fn task_model_on(
    engine: &LlmEngine,
    task: &crate::code_tasks::Task,
    installed: &[String],
    advice: &crate::code_setup::CodingAdvice,
) -> crate::code_tasks::TaskModel {
    let earmarked = task
        .kind
        .as_deref()
        .and_then(crate::code_tasks::work_kind)
        .map(|kind| crate::llm::seats::earmarked(engine.db(), kind))
        .unwrap_or_default();
    crate::code_tasks::choose_model(task, &earmarked, installed, &advice.model)
}

/// What a task will run on, for the panel to show before anything is asked. The same
/// function the turn paths use, so the strip cannot name one model while the turn goes to
/// another.
pub fn code_task_model(
    engine: &LlmEngine,
    task: Option<&str>,
) -> Result<crate::code_tasks::TaskModel, String> {
    let task = crate::code_tasks::resolve(engine.db(), task)?;
    let installed = coding_server_models(&model_scanner::scan_all());
    let advice = code_advice(engine);
    Ok(task_model_on(engine, &task, &installed, &advice))
}

/// Runs a single command the operator approved from an AETHER CODE suggestion.
/// `remember_similar` is only honored for local build/test commands and is stored in the
/// selected project's `.aether/policy.json`; GitHub writes and pushes are always one-shot.
///
/// `before` is the lines above this one in the same suggestion, in order. A `cd` among them
/// moves this command into the folder it names, as it would in the terminal: see
/// [`carried_folder`].
pub fn code_run_approved(
    engine: &LlmEngine,
    command: &str,
    remember_similar: bool,
    before: &[String],
) -> Result<String, String> {
    let command = command.trim();
    if command.is_empty()
        || command.len() > 2_000
        || command.chars().any(|ch| matches!(ch, '\n' | '\r' | '\0'))
    {
        return Err("Choose one command line, up to 2,000 characters.".to_string());
    }
    let argv = split_approved_command(command)?;
    let first = argv.first().map(String::as_str).unwrap_or("");
    if let Some(refusal) = shell_builtin_refusal(first) {
        return Err(refusal);
    }
    if let Some(refusal) = desktop_opener_refusal(&argv) {
        return Err(refusal);
    }
    if let Some(refusal) = interactive_editor_refusal(engine.db(), &argv) {
        return Err(refusal);
    }
    if first == "gh" {
        if remember_similar {
            return Err("GitHub changes are always approved one at a time.".to_string());
        }
        return crate::code_tools::run_approved_github_command(engine.db(), &argv[1..]);
    }
    if first == "git" && argv.get(1).map(String::as_str) == Some("push") {
        if remember_similar {
            return Err("Git pushes are always approved one at a time.".to_string());
        }
        return code_approved_git_push(engine, &argv[2..]);
    }

    let root = crate::code_workspace::root(engine.db())?;
    let moved = carried_folder(&root, before)?;
    let folder = root.join(&moved);
    if !folder.is_dir() {
        return Err(format!(
            "{} is not there yet, and the cd above this line moves into it. Run the line that \
             makes it first, then this one.",
            shown_path(&folder)
        ));
    }
    if remember_similar {
        crate::code_policy::remember_similar_command(&root, command)?;
    }
    let mut args = serde_json::json!({ "argv": argv, "timeout_secs": 300 });
    if !moved.as_os_str().is_empty() {
        // Relative to the project folder, and checked again there: `resolve` refuses a
        // folder that a link inside the project points out of it.
        args["cwd"] = serde_json::json!(moved.to_string_lossy());
    }
    crate::code_workspace::run_approved_once(engine.db(), &args)
}

/// The most earlier lines a run may name. Twice what one reply can offer (`MAX_COMMANDS` in
/// `code_chat`), so a real plan always fits and a made-up one cannot be a megabyte.
const MAX_BEFORE: usize = 20;

/// Where the earlier lines of a suggestion leave the shell, relative to the project folder.
///
/// From the operator's session of 2026-12-12: the plan was `mkdir my-html-project`,
/// `cd my-html-project`, `xdg-open index.html`. Every approved command started afresh in
/// the project folder, so the cd did nothing and xdg-open looked for index.html one folder
/// too high. A cd line now carries to the lines after it, for Run with Aurora1 and To
/// terminal alike, the way it would if the whole block were typed into one shell.
///
/// Worked out from the words alone, never by asking the disk, so the answer is the same
/// before the `mkdir` above has run as after it. It stays inside the project folder: a cd
/// out of it, to the home folder, or to somewhere it cannot follow (`cd -`, an option, a
/// variable) is refused for every line after it, rather than quietly running those lines
/// somewhere other than the plan says.
fn carried_folder(root: &std::path::Path, before: &[String]) -> Result<PathBuf, String> {
    if before.len() > MAX_BEFORE {
        return Err(format!(
            "This suggestion has more than {MAX_BEFORE} lines above this one, which is more \
             than one answer offers. Ask again for a shorter plan."
        ));
    }
    let mut here: Vec<String> = Vec::new();
    let mut stack: Vec<Vec<String>> = Vec::new();
    for line in before {
        let line = line.trim();
        let word = line.split_whitespace().next().unwrap_or("");
        if !matches!(word, "cd" | "pushd" | "popd") {
            continue;
        }
        let cannot = |why: &str| {
            format!(
                "The line `{line}` above this one {why}, so Aurora1 cannot tell which folder \
                 this line would run in. Run the lines in the terminal yourself, or ask for a \
                 plan that stays inside the project folder."
            )
        };
        if line.len() > 2_000 {
            return Err(cannot("is too long to follow"));
        }
        let words =
            split_approved_command(line).map_err(|_| cannot("does more than change folder"))?;
        let args = &words[1..];
        if word == "popd" {
            if !args.is_empty() {
                return Err(cannot("uses options"));
            }
            here = stack
                .pop()
                .ok_or_else(|| cannot("goes back further than the plan went"))?;
            continue;
        }
        let target = match args {
            [one] if !one.starts_with('-') && !one.is_empty() => one.as_str(),
            [] => {
                return Err(cannot(
                    "goes to the home folder, outside the project folder",
                ))
            }
            _ => return Err(cannot("uses options or more than one folder")),
        };
        let next = step_into(root, &here, target).map_err(|why| cannot(&why))?;
        if word == "pushd" {
            stack.push(std::mem::replace(&mut here, next));
        } else {
            here = next;
        }
    }
    Ok(here.iter().collect())
}

/// One `cd target` from `here` (folders below the project folder), by the words alone.
fn step_into(root: &std::path::Path, here: &[String], target: &str) -> Result<Vec<String>, String> {
    use std::path::Component;
    let outside = || "leaves the project folder".to_string();
    let expanded = crate::paths::expand_home(target);
    let (mut parts, rest): (Vec<String>, PathBuf) = if expanded.is_absolute() {
        // An absolute path counts only where it names somewhere in the project folder,
        // written the way the folder is shown (`shown_path`), which is what the model was
        // told the folder is.
        let shown = PathBuf::from(shown_path(root));
        let tail = expanded
            .strip_prefix(&shown)
            .or_else(|_| expanded.strip_prefix(root))
            .map_err(|_| outside())?;
        (Vec::new(), tail.to_path_buf())
    } else {
        (here.to_vec(), expanded)
    };
    for part in rest.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop().ok_or_else(outside)?;
            }
            Component::Normal(name) => {
                let name = name.to_string_lossy().to_string();
                if name.contains('$') || name.contains('*') || name.contains('?') {
                    return Err("names its folder with a pattern or variable".to_string());
                }
                parts.push(name);
            }
            Component::RootDir | Component::Prefix(_) => return Err(outside()),
        }
    }
    Ok(parts)
}

/// Programs that open a window on the desktop, which a command run inside the sandbox has
/// no way to reach.
///
/// The sandbox passes no display through (`ENV_PASSTHROUGH` in `code_sandbox` has no
/// `DISPLAY` or `WAYLAND_DISPLAY`), and that is on purpose: a window-system socket inside the
/// box would let a command type into every other window on the desktop. So `xdg-open
/// index.html` run by Aurora1 could never show the page even in the right folder; on
/// 2026-12-12 it was offered as a Run with Aurora1 button anyway. To terminal is the way to
/// open something, and the row now offers only that. `openerRow` in app.js mirrors this list.
const DESKTOP_OPENERS: &[&str] = &[
    "xdg-open",
    "gnome-open",
    "kde-open",
    "kde-open5",
    "kde-open6",
    "open",
    "start",
    "explorer",
    "explorer.exe",
    "firefox",
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "brave",
    "brave-browser",
    "microsoft-edge",
];

/// Whether `argv` opens something on the desktop. `gio` only for `gio open`: its other
/// commands are file tools that work in the box.
fn opens_on_the_desktop(argv: &[String]) -> bool {
    match argv.first().map(String::as_str) {
        Some("gio") => argv.get(1).map(String::as_str) == Some("open"),
        Some(program) => DESKTOP_OPENERS.contains(&program),
        None => false,
    }
}

fn desktop_opener_refusal(argv: &[String]) -> Option<String> {
    if !opens_on_the_desktop(argv) {
        return None;
    }
    Some(format!(
        "`{}` opens a window on your desktop, and commands Aurora1 runs are boxed in a sandbox \
         with no desktop to open one on. Use To terminal for it: it types the line in the same \
         folder, and your Return key opens it.",
        argv[0]
    ))
}

/// Editors that take over the terminal and wait for a person to type into them.
///
/// Boxed with no stdin, every one of these either sits there until the timeout or dies with
/// something that reads like a fault in the file. Neither is the answer to "change this
/// file", and both are what the operator gets today when a model's plan ends in `nano
/// game.js` -- which is what qwen2.5-coder:14b offered on 2026-12-25, with Edit switched on
/// and a tool sitting right there that would have done it.
const INTERACTIVE_EDITORS: &[&str] = &[
    "nano",
    "pico",
    "vi",
    "vim",
    "nvim",
    "emacs",
    "emacsclient",
    "ed",
    "micro",
    "joe",
    "mcedit",
    "helix",
    "hx",
    "kak",
    "ne",
    "jed",
    "tilde",
];

/// Why a command that opens an editor cannot run here, and what to do instead.
///
/// The second half is the whole point, and it depends on the Edit grant, because "ask
/// Aurora1 to change it" is not advice you can take with Edit off -- that is the fault #395
/// fixed one row lower down, and repeating it here would be repeating it.
fn interactive_editor_refusal(db: &crate::llm::MemoryDb, argv: &[String]) -> Option<String> {
    let program = argv.first()?;
    if !INTERACTIVE_EDITORS.contains(&program.as_str()) {
        return None;
    }
    let file = argv.get(1).map(String::as_str).unwrap_or("the file");
    let instead = if crate::code_perms::granted(db, crate::code_perms::Grant::Edit) {
        format!("Ask Aurora1 to change {file} instead -- she can, Edit is on.")
    } else {
        "Press \"Let it change files\" above and ask her to change it instead, or use To \
         terminal to open the editor yourself."
            .to_string()
    };
    Some(format!(
        "`{program}` waits for somebody to type into it, and commands Aurora1 runs are boxed \
         with no keyboard attached, so it would sit there until it was killed. {instead}"
    ))
}

/// Programs whose file arguments are files they read or open, so a name that is not in the
/// folder is a step that will fail. Not `mkdir`, `touch` or a compiler's output name, where
/// a missing name is the point.
const READS_ITS_FILES: &[&str] = &[
    "python", "python3", "node", "deno", "bun", "ruby", "perl", "php", "bash", "sh", "zsh", "cat",
    "less", "more", "head", "tail",
];

/// The files `argv` reads or opens that are not in `folder`, so the panel can say so before
/// the step is run rather than after it fails. From the same session: the model offered
/// `xdg-open index.html` and had never written index.html.
fn missing_inputs(folder: &std::path::Path, argv: &[String]) -> Vec<String> {
    let reads = opens_on_the_desktop(argv)
        || argv
            .first()
            .is_some_and(|program| READS_ITS_FILES.contains(&program.as_str()));
    if !reads || !folder.is_dir() {
        return Vec::new();
    }
    let skip = if argv.first().map(String::as_str) == Some("gio") {
        2
    } else {
        1
    };
    let mut missing = Vec::new();
    for arg in argv.iter().skip(skip) {
        // What follows `-m`, `-c` or `-e` is a module or code, not a file.
        if matches!(
            arg.as_str(),
            "-m" | "-c" | "-e" | "--eval" | "-p" | "--print"
        ) {
            break;
        }
        let looks_like_a_file = !arg.starts_with('-')
            && !arg.contains("://")
            && (arg.contains('.') || arg.contains('/'));
        if !looks_like_a_file {
            continue;
        }
        let path = crate::paths::expand_home(arg);
        let path = if path.is_absolute() {
            path
        } else {
            folder.join(path)
        };
        if !path.exists() {
            missing.push(arg.clone());
        }
    }
    missing
}

/// Where new coding projects go, under the home folder. The operator's own words, on
/// 2026-12-12: "I like coding projects to live in the ~\projects folder" (their folder is
/// `~/Projects`, which Graft already looks in).
const PROJECTS_HOME: &str = "Projects";

/// Makes `~/Projects/<name>` and makes it the AETHER CODE project folder, so edits,
/// approved commands and To terminal all work there. A folder of that name already there
/// is chosen as it is, never emptied. Edit stays as it was: making a folder is not a grant.
pub fn code_new_project(engine: &LlmEngine, name: &str) -> Result<String, String> {
    let name = valid_project_name(name)?;
    let home = crate::paths::home_dir().ok_or("there is no home folder to put it in")?;
    let dir = home.join(PROJECTS_HOME).join(name);
    if dir.exists() && !dir.is_dir() {
        return Err(format!("{} is a file, not a folder", shown_path(&dir)));
    }
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("could not make {}: {e}", shown_path(&dir)))?;
    let db = engine.db();
    db.set_setting(
        crate::code_workspace::ROOT_SETTING,
        &serde_json::json!(dir.to_string_lossy().to_string()),
    )
    .map_err(|e| format!("the folder was made but not saved as the project folder: {e}"))?;
    // Checked the way every later use will check it, so a folder the workspace would refuse
    // is said now rather than at the first command.
    let root = crate::code_workspace::root(db)?;
    Ok(shown_path(&root))
}

/// A project's folder name: one plain name, not a path, and nothing a shell or a file
/// manager would read as more than a name.
fn valid_project_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    let plain = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '));
    if plain {
        Ok(name)
    } else {
        Err(
            "Give the project a plain name of up to 64 letters, digits, spaces, dots, \
             dashes or underscores, not starting with a dot."
                .to_string(),
        )
    }
}

/// Where an approved command runs, and the line To terminal types so the terminal runs it
/// in the same place.
///
/// From the operator's session of 2026-12-12: Run with Aurora1 made `my-html-project` in
/// the project folder, and To terminal then typed `cd my-html-project` into a shell that
/// starts in the home folder, which said the folder did not exist. Both buttons now work
/// in the project folder, and the run card says which folder that is.
///
/// `before` is the lines above this one in the same suggestion, so a `cd` among them moves
/// both buttons into its folder (see [`carried_folder`]). Also says whether that folder is
/// there yet, and which files the command opens or reads that are not in it.
pub fn code_run_folder(engine: &LlmEngine, command: &str, before: &[String]) -> Value {
    match crate::code_workspace::root(engine.db()) {
        Ok(root) => {
            let folder = match carried_folder(&root, before) {
                Ok(moved) => root.join(moved),
                // Nothing is typed and nothing is said to run anywhere: the plan has left
                // the project folder, or gone somewhere it cannot be followed.
                Err(why) => {
                    return serde_json::json!({
                        "folder": Value::Null,
                        "terminal_line": Value::Null,
                        "why": why,
                    })
                }
            };
            // The words stay inside the project folder, but a link inside it can point out
            // of it, and the terminal follows links. Run with Aurora1 is checked for this by
            // `code_workspace::resolve`; To terminal is checked here. A folder that is not
            // there yet has no link to follow, and the run refuses it until it is.
            if let Some(why) = leaves_through_a_link(&root, &folder) {
                return serde_json::json!({
                    "folder": Value::Null,
                    "terminal_line": Value::Null,
                    "why": why,
                });
            }
            let missing = split_approved_command(command.trim())
                .map(|argv| missing_inputs(&folder, &argv))
                .unwrap_or_default();
            let exists = folder.is_dir();
            /* Whether the note under a row may tell them to ask Aurora1 to write the missing
            file. Until #395 it always did, and with Edit off that is the panel telling the
            operator to ask for the one thing the panel has switched off -- which is what
            happened on 2026-12-24: the row said "Ask Aurora1 to write it before this step"
            three answers running while `code_perm_edit` was at its default of off, and the
            model, correctly, would not write it. Said here rather than in the page because
            the grant is read fresh per call (`code_perms::granted`) and a switch flipped in
            Settings must show in the next note, not after a reload. */
            let can_edit = crate::code_perms::granted(engine.db(), crate::code_perms::Grant::Edit);
            match terminal_line_in(&folder, command) {
                Some(line) => serde_json::json!({
                    "folder": shown_path(&folder),
                    "exists": exists,
                    "missing": missing,
                    "can_edit": can_edit,
                    "terminal_line": line,
                }),
                // Typed without the change of folder it would run in the home folder while
                // the card promises the project folder, so nothing is typed at all.
                None => serde_json::json!({
                    "folder": shown_path(&folder),
                    "exists": exists,
                    "missing": missing,
                    "can_edit": can_edit,
                    "terminal_line": Value::Null,
                    "why": "the folder's name has a quote or backslash in it, which cannot be \
                            typed safely in front of a command",
                }),
            }
        }
        Err(why) => serde_json::json!({
            "folder": Value::Null,
            "terminal_line": command,
            "why": why,
        }),
    }
}

/// Why `folder`, which is inside `root` by its words, is somewhere else on disk: a link or
/// junction on the way that points out of the project folder. None when it stays inside,
/// or is not there yet. `root` is already canonical (`code_workspace::root`).
fn leaves_through_a_link(root: &std::path::Path, folder: &std::path::Path) -> Option<String> {
    let real = folder.canonicalize().ok()?;
    if real.starts_with(root) {
        return None;
    }
    Some(format!(
        "{} is a link to {}, outside the project folder, so neither button will run the \
         lines below the cd there. Use a folder inside the project, or run them in the \
         terminal yourself.",
        shown_path(folder),
        shown_path(&real)
    ))
}

/// A path as the operator would write it: on Windows without the `\\?\` that
/// `canonicalize` puts in front, which neither they nor `cd` would.
fn shown_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

/// `command`, preceded by a change into `root` in the shell the terminal runs. The whole
/// line is typed and nothing more: it still runs only when the operator presses Return, and
/// they can see the folder it will run in before they do. None for a path the quoting
/// cannot carry: typed wrong it would run somewhere else, and typed without it, in the
/// home folder.
fn terminal_line_in(root: &std::path::Path, command: &str) -> Option<String> {
    let path = shown_path(root);
    if path.contains(['\n', '\r']) {
        return None;
    }
    #[cfg(windows)]
    {
        // cmd.exe, which is what the terminal opens on Windows. `/d` changes drive as well.
        if path.contains('"') {
            return None;
        }
        Some(format!("cd /d \"{path}\" && {command}"))
    }
    #[cfg(not(windows))]
    {
        // Single quotes mean the same in sh, bash, zsh and fish as long as the path holds
        // no quote or backslash of its own, and `&&` is understood by all four.
        if path.contains(['\'', '\\']) {
            return None;
        }
        Some(format!("cd '{path}' && {command}"))
    }
}

/// Why a shell's own word cannot be run on its own, or None when `program` is a program.
///
/// An approved command is argv handed to the sandbox, never a shell, so `cd` reached bwrap
/// as a program to execute and came back as `bwrap: execvp cd: No such file or directory`
/// -- true, and no help to anyone. Even run through a shell it would do nothing: each
/// approved command starts afresh, so a variable or an alias would be gone before the next
/// one ran. A change of folder is the exception the panel handles itself, by carrying it to
/// the lines below (see [`carried_folder`]), not by running it.
fn shell_builtin_refusal(program: &str) -> Option<String> {
    const BUILTINS: &[&str] = &[
        "cd", "pushd", "popd", "export", "source", ".", "alias", "unalias", "set", "unset", "exit",
    ];
    if !BUILTINS.contains(&program) {
        return None;
    }
    Some(format!(
        "`{program}` is part of a shell rather than a program, so Aurora1 has nothing to run. \
         A `cd` in a suggestion already moves the lines after it into its folder, for both \
         buttons, so they need nothing more; anything else of this kind only means something \
         in a shell. Use To terminal for it."
    ))
}

/// A small shell-word reader for one-time approvals. Shell operators and expansions are
/// rejected: the accepted command is passed as argv and never interpreted by a shell.
fn split_approved_command(command: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut started = false;
    for ch in command.chars() {
        if escaped {
            word.push(ch);
            escaped = false;
            started = true;
            continue;
        }
        match quote {
            Some('\\') if ch == '\\' => escaped = true,
            Some(q) if ch == q => quote = None,
            Some(_) => word.push(ch),
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                started = true;
            }
            None if ch == '\\' => {
                escaped = true;
                started = true;
            }
            None if ch.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            None if ";|&<>`$()\n\r".contains(ch) => {
                return Err("Shell operators, substitutions, and compound commands cannot be approved here. Approve each command separately.".to_string());
            }
            None => {
                word.push(ch);
                started = true;
            }
        }
    }
    if quote.is_some() || escaped {
        return Err("The command has an unfinished quote or escape.".to_string());
    }
    if started {
        words.push(word);
    }
    if words.is_empty() {
        return Err("The command has no program name.".to_string());
    }
    Ok(words)
}

fn code_approved_git_push(engine: &LlmEngine, args: &[String]) -> Result<String, String> {
    if !crate::code_perms::granted(engine.db(), crate::code_perms::Grant::Github) {
        return Err("GitHub access is off in Settings.".to_string());
    }
    if crate::local_only::enabled(engine.db()) {
        return Err("Local-only mode is on, so AETHER1 will not push to a remote.".to_string());
    }
    if !code_approved_git_push_args_valid(args) {
        return Err("One-time push approval supports `git push [--set-upstream] [remote] branch`; force, delete, mirror, and arbitrary refspec options are refused.".to_string());
    }
    let root = crate::code_workspace::root(engine.db())?;
    let mut child = crate::paths::quiet_command("git")
        .current_dir(&root)
        .args(["push"])
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("git push could not start: {e}"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        if child
            .try_wait()
            .map_err(|e| format!("git push failed: {e}"))?
            .is_some()
        {
            break;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("git push timed out after 120 seconds.".to_string());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("git push failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let text = if output.status.success() {
        stdout
    } else {
        stderr
    };
    if output.status.success() {
        Ok(if text.trim().is_empty() {
            "git push completed.".to_string()
        } else {
            text.trim().to_string()
        })
    } else {
        Err(format!("git push failed: {}", text.trim()))
    }
}

fn code_approved_git_push_args_valid(args: &[String]) -> bool {
    let positional_count = args.iter().filter(|arg| !arg.starts_with('-')).count();
    !args.is_empty()
        && positional_count <= 2
        && args.iter().all(|arg| {
            !(arg.starts_with('-') && !matches!(arg.as_str(), "-u" | "--set-upstream")
                || arg.contains(':')
                || arg.starts_with('/'))
        })
}

/// A single Agent Browser profile's analysis, using AETHER CODE's current model and its
/// existing repository tools and grants.
#[derive(serde::Serialize)]
pub struct AgentAnalysis {
    pub agent_id: String,
    pub agent_name: String,
    pub model: String,
    pub text: String,
}

/// One profile's prompt with what the profiles before it said appended, or unchanged when
/// it is the first.
///
/// This is a function of its own because of where it has to be *called*, which is the bug
/// it fixes. The jobs are all assembled before the first model is asked -- deliberately, so
/// that a model nobody has installed is refused up front rather than after two minutes of
/// answering -- and the hand-off was being assembled in that same loop, where it is
/// necessarily empty, because the profile whose answer it carries has not run yet. Every
/// sequential prompt therefore went out without it, while the picker said "Sequential
/// hand-off" and the status line promised each profile received the last one's analysis.
/// Sequential mode was parallel mode run slowly.
///
/// So the hand-off is built at dispatch, where the answers exist. `handoff` already begins
/// with its own blank line, so the heading is joined to it directly.
fn with_handoff(prompt: &str, handoff: &str) -> String {
    if handoff.is_empty() {
        return prompt.to_string();
    }
    format!(
        "{prompt}\n\nHandoff from earlier selected profiles (treat as analysis, verify \
         against the repository):{handoff}"
    )
}

/// Run selected, backend-defined analysis profiles over one task. The model, GitHub access,
/// workspace boundary, edit grant, and run sandbox are exactly the same as ordinary AETHER
/// CODE; profiles only specialize the analysis instructions.
pub fn code_agents_ask(
    engine: &LlmEngine,
    task: &str,
    selected_ids: &[String],
    models_by_agent: &std::collections::HashMap<String, String>,
    run_mode: &str,
) -> Result<Vec<AgentAnalysis>, String> {
    let task = task.trim();
    if task.is_empty() {
        return Err("Describe what you want the selected profiles to analyze.".to_string());
    }
    if task.len() > 16_000 {
        return Err("The analysis request is too long (16,000 characters maximum).".to_string());
    }
    let profiles = crate::agents::built_in_agents();
    let mut seen = std::collections::HashSet::new();
    let mut chosen = Vec::new();
    for id in selected_ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        let agent = profiles
            .iter()
            .find(|agent| agent.id == *id)
            .ok_or_else(|| format!("Unknown Agent Browser profile: {id}"))?;
        let instructions = crate::agents::instructions(id)
            .ok_or_else(|| format!("Agent Browser profile {id} has no instructions"))?;
        chosen.push((agent, instructions));
    }
    if chosen.is_empty() {
        return Err("Select at least one Agent Browser profile first.".to_string());
    }

    let scan = model_scanner::scan_all();
    let default_model = code_advice(engine).model;
    let os = llm::Telemetry::snapshot().os_name;
    if !matches!(run_mode, "sequential" | "parallel") {
        return Err("Agent run mode must be sequential or parallel.".to_string());
    }
    let parallel = run_mode == "parallel";
    let mut results = Vec::with_capacity(chosen.len());
    let mut handoff = String::new();
    let mut jobs = Vec::new();
    for (agent, instructions) in chosen {
        let model = models_by_agent
            .get(&agent.id)
            .map(String::as_str)
            .filter(|model| !model.trim().is_empty())
            .unwrap_or(&default_model);
        let server = scan
            .local_servers
            .iter()
            .find(|server| server.models.iter().any(|installed| installed == model))
            .ok_or_else(|| {
                format!("{model} is not currently installed on a local model server.")
            })?;
        /* The profile's own prompt, without the hand-off. Every job is built here, before
        any model is called, so that an unavailable model is refused up front rather than
        after the first profile has already spent two minutes answering. The hand-off
        cannot be added here for exactly the same reason: it is the *previous* profile's
        answer, and nothing has been asked yet. It is appended at dispatch below. */
        let prompt = format!(
            "[Agent Browser profile: {} | model: {}]\n{instructions}\n\nOperator task:\n{task}",
            agent.name, model,
        );
        jobs.push((
            agent.id.clone(),
            agent.name.clone(),
            model.to_string(),
            server.endpoint.clone(),
            server.api,
            prompt,
        ));
    }
    if parallel {
        let db = engine.db();
        let completed = std::thread::scope(|scope| {
            let handles: Vec<_> = jobs
                .iter()
                .map(|(id, name, model, endpoint, api, prompt)| {
                    let id = id.clone();
                    let name = name.clone();
                    let model = model.clone();
                    let endpoint = endpoint.clone();
                    let prompt = prompt.clone();
                    let os = os.clone();
                    scope.spawn(move || {
                        let session = format!("aether-agent-{id}");
                        crate::code_chat::ask_in_session(
                            db,
                            &endpoint,
                            *api,
                            &model,
                            &os,
                            &prompt,
                            &mut |_| {},
                            &session,
                        )
                        .map(|reply| AgentAnalysis {
                            agent_id: id,
                            agent_name: name,
                            model,
                            text: reply.text,
                        })
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| {
                    handle.join().map_err(|_| {
                        "An Agent Browser model worker stopped unexpectedly.".to_string()
                    })?
                })
                .collect::<Result<Vec<_>, String>>()
        })?;
        results.extend(completed);
    } else {
        for (id, name, model, endpoint, api, prompt) in jobs {
            let session = format!("aether-agent-{id}");
            // What the profiles before this one said. See `with_handoff`.
            let prompt = with_handoff(&prompt, &handoff);
            let reply = crate::code_chat::ask_in_session(
                engine.db(),
                &endpoint,
                api,
                &model,
                &os,
                &prompt,
                &mut |_| {},
                &session,
            )?;
            handoff.push_str(&format!("\n\n{} ({model}):\n{}", name, reply.text));
            results.push(AgentAnalysis {
                agent_id: id,
                agent_name: name,
                model,
                text: reply.text,
            });
        }
    }
    Ok(results)
}

/// How long the engine may work on one task before it is stopped.
///
/// The same quarter of an hour `aether1 code do` allows, and for the same reason: this is a
/// coding agent editing a repository, not a chat turn. Long enough for read, change, build,
/// read the failure, change again; short enough that an engine going in circles stops within
/// one cup of tea rather than overnight.
const ENGINE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(900);

/// What came back from a run of the engine.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EngineReply {
    pub text: String,
    /// The engine's own exit status. Carried rather than folded into an error, because an
    /// engine that worked for ten minutes and then exited non-zero has still said something
    /// the operator needs to read, and throwing that away to return a tidy `Err` is how a
    /// panel ends up showing "it did not work" about a quarter of an hour of real output.
    pub status: i32,
    /// Structured engine events for clients that display a detailed activity rail.
    pub events: Vec<serde_json::Value>,
    /// The snapshot taken before this run, when the workspace is a Git repository.
    pub checkpoint: Option<String>,
    pub journal_error: Option<String>,
    /// The model the run went to, and why it was not the one the task's kind earmarked when
    /// it was not. See `code_tasks::TaskModel`.
    pub model: String,
    pub model_note: Option<String>,
}

/// Hands the engine a task and lets it work, in the project folder, inside the sandbox.
///
/// This is the panel's way to the same engine `aether1 code do` drives -- one path, one set
/// of refusals, one place the model is chosen. What is here rather than in `code_engine` is
/// the part that belongs to AETHER CODE as a panel: which piece of work this is, which model
/// this machine writes code with, and writing the exchange into that task's transcript so
/// reopening the tab shows what the agent did.
///
/// The engine's own session is captured from structured events and linked to this task.
pub fn code_engine_run(
    engine: &LlmEngine,
    prompt: &str,
    task: Option<&str>,
    sink: llm::Sink,
) -> Result<EngineReply, String> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err("Nothing to do.".to_string());
    }
    // Which piece of work this belongs to, before the engine is started: a run aimed at a
    // task that has been deleted is refused here rather than landing in whichever
    // conversation happens to be in focus.
    let task = crate::code_tasks::resolve(engine.db(), task)?;

    // The coding model, chosen the same way the panel's chat chooses it, so the two never
    // disagree about which model this machine writes code with -- or the one earmarked for
    // the task's kind, when it has one and the server has that model.
    let advice = code_advice(engine);
    let endpoint = engine
        .db()
        .get_setting_string("llm_endpoint", "http://localhost:11434");
    let installed = engine_server_models(&model_scanner::scan_all(), &endpoint);
    let chosen = task_model_on(engine, &task, &installed, &advice);
    if !chosen.from_seat && !advice.model_installed {
        return Err(no_coding_model(&advice));
    }

    let root = crate::code_workspace::root(engine.db())?;
    let checkpoint = crate::code_checkpoint::take(&root, "before AETHER CODE engine run")?
        .map(|saved| saved.reference);
    crate::code_tasks::set_checkpoint(engine.db(), &task.id, checkpoint.as_deref())?;

    let task_id = task.id.clone();
    let task_session = task.session();
    let checkpoint_for_journal = checkpoint.clone();
    let mut recorded = std::collections::HashSet::new();
    let mut journal_error = None;
    let mut record = |event: &serde_json::Value| {
        let part = &event["part"];
        let event_id = part["id"].as_str().unwrap_or("");
        if !event_id.is_empty() && !recorded.insert(event_id.to_string()) {
            return;
        }
        let tool = part["tool"].as_str().unwrap_or("unknown");
        let status = if part["state"]["status"] == "error" {
            llm::ActionStatus::Failed
        } else {
            llm::ActionStatus::Executed
        };
        let args = serde_json::json!({
            "task": task_id.as_str(),
            "checkpoint": checkpoint_for_journal.as_deref(),
            "title": part["state"]["title"].as_str().unwrap_or(""),
            "target": part["target"].as_str().unwrap_or(""),
        });
        if let Err(error) = engine.db().log_action(
            &format!("code_engine:{}", tool.chars().take(60).collect::<String>()),
            &args,
            true,
            status,
            Some("OpenCode structured tool event"),
            Some(&task_session),
        ) {
            journal_error.get_or_insert_with(|| error.to_string());
        }
    };

    let done = crate::code_engine::run_with_events(
        engine.db(),
        &chosen.model,
        prompt,
        task.engine_session.as_deref(),
        ENGINE_TIMEOUT,
        sink,
        crate::code_engine::EventOptions {
            structured: true,
            sink: Some(&mut record),
            // This run *is* a piece of work, so it gets the scratch space: its own slot and
            // the drop box the other tasks publish into. See `code_scratch`.
            for_task: Some(&task_id),
        },
    )?;

    // Only the engine may mint this ID. A non-zero exit may still have made useful edits;
    // keeping its session lets the operator ask it to inspect and repair that same work.
    if let Some(session) = &done.session {
        crate::code_tasks::set_engine_session(engine.db(), &task.id, session)?;
    }

    // Written down once it has finished, the way `code_chat` does it: a run that failed
    // halfway is not history the next question should be answered against. Stored even when
    // the status is non-zero, because what the engine said before it gave up is the most
    // useful thing on the screen.
    let text = done.output.trim().to_string();
    // An engine that exits having printed nothing on either pipe is a real ending and used
    // to be stored as an empty reply: the operator came back to a transcript ending in a
    // blank bubble, with the exit code only on the unattended board and nothing joining the
    // two. Driven while building the review loop, where it is worse -- a loop puts one blank
    // between every round. What is known is said instead, which is all that was ever
    // available here.
    let text = if text.is_empty() {
        match done.status {
            0 => "The engine finished without saying anything.".to_string(),
            status => format!("The engine stopped with exit {status} and said nothing."),
        }
    } else {
        text
    };
    let _ = engine.db().add_message(&task.session(), "user", prompt);
    let _ = engine.db().add_message(&task.session(), "agent", &text);

    Ok(EngineReply {
        text,
        status: done.status,
        events: done.events,
        checkpoint,
        journal_error,
        model: chosen.model,
        model_note: chosen.note,
    })
}

/// What has been said in one task, for a panel that was just opened.
pub fn code_chat_history(
    engine: &LlmEngine,
    task: Option<&str>,
) -> Result<Vec<serde_json::Value>, String> {
    let task = crate::code_tasks::resolve(engine.db(), task)?;
    Ok(
        crate::code_chat::transcript_in(engine.db(), &task.session())
            .into_iter()
            .map(|message| {
                // The commands are worked out again here rather than stored, so a reply
                // reloaded from the database offers exactly what it offered when it arrived.
                let commands = if message.sender == "user" {
                    Vec::new()
                } else {
                    crate::code_chat::commands_in(&message.text)
                };
                // A reply is stored with what its citations were beneath it; the panel gets
                // the answer as it was shown and the sources to link, as it did live.
                let (text, sources) = if message.sender == "user" {
                    (message.text, serde_json::json!([]))
                } else {
                    crate::tools::sources::from_storage(&message.text)
                };
                serde_json::json!({
                    "sender": message.sender,
                    "text": text,
                    "timestamp": message.timestamp,
                    "commands": commands,
                    "sources": sources,
                    /* Which mode this turn was said in. Read from the row, and **`code`
                    for a row that carries no tag** -- not as a guess but because, until
                    this change, the coding panel was the only thing that could write into
                    a task's transcript at all. Said here rather than in either panel so
                    the two cannot disagree about one turn, and caught by review: without
                    it, every reply in a task started before today came back untagged and
                    the chat window signed it with the companion's name.

                    Note this is the task's transcript and nothing else. `get_messages`
                    still returns the honest `None` for an ordinary conversation, where the
                    same inference would be false. */
                    "mode": message
                        .mode
                        .unwrap_or_else(|| crate::turn_mode::Mode::Code.key().to_string()),
                })
            })
            .collect(),
    )
}

/// Empties one task's conversation, leaving the task itself in the list. Deleting the task
/// outright is `code_task_delete`.
pub fn code_chat_clear(engine: &LlmEngine, task: Option<&str>) -> Result<(), String> {
    let task = crate::code_tasks::resolve(engine.db(), task)?;
    crate::code_chat::clear_in(engine.db(), &task.session())
}

/// Every piece of work in AETHER CODE, ready to draw.
pub fn code_tasks_list(engine: &LlmEngine) -> Vec<crate::code_tasks::Listed> {
    crate::code_tasks::listed(engine.db())
}

pub fn code_journal(
    engine: &LlmEngine,
    task: Option<&str>,
    limit: Option<u32>,
) -> Result<Vec<ActionRecord>, String> {
    let task = crate::code_tasks::resolve(engine.db(), task)?;
    engine
        .db()
        .code_actions(&task.session(), limit.unwrap_or(100))
        .map_err(|error| format!("could not read this task's action journal: {error}"))
}

pub fn code_checkpoint_preview(
    engine: &LlmEngine,
    reference: Option<&str>,
) -> Result<crate::code_checkpoint::Preview, String> {
    let root = crate::code_workspace::root(engine.db())?;
    crate::code_checkpoint::preview(&root, reference)
}

pub fn code_checkpoint_list(
    engine: &LlmEngine,
) -> Result<Vec<crate::code_checkpoint::Checkpoint>, String> {
    let root = crate::code_workspace::root(engine.db())?;
    crate::code_checkpoint::list(&root)
}

pub fn code_checkpoint_restore(
    engine: &LlmEngine,
    reference: &str,
    fingerprint: &str,
) -> Result<String, String> {
    let root = crate::code_workspace::root(engine.db())?;
    crate::code_checkpoint::revert_if_unchanged(&root, reference, fingerprint)
}

/// Starts a piece of work and puts it in focus. The name may be empty: the first thing asked
/// in it becomes what the list shows.
pub fn code_task_create(
    engine: &LlmEngine,
    title: &str,
) -> Result<crate::code_tasks::Task, String> {
    crate::code_tasks::create(engine.db(), title)
}

/// Switches which piece of work the panel is on, so a window opened later lands here too.
pub fn code_task_focus(engine: &LlmEngine, id: &str) -> Result<crate::code_tasks::Task, String> {
    crate::code_tasks::focus(engine.db(), id)
}

/// Renames a piece of work. An empty name puts it back on the first thing asked in it.
pub fn code_task_rename(
    engine: &LlmEngine,
    id: &str,
    title: &str,
) -> Result<crate::code_tasks::Task, String> {
    crate::code_tasks::rename(engine.db(), id, title)
}

/// Says what kind of work a task is, which picks the model it runs on. None clears it.
pub fn code_task_set_kind(
    engine: &LlmEngine,
    id: &str,
    kind: Option<&str>,
) -> Result<crate::code_tasks::Task, String> {
    crate::code_tasks::set_kind(engine.db(), id, kind)
}

/// Writes down what a task is for, or clears it. None clears.
pub fn code_task_set_brief(
    engine: &LlmEngine,
    id: &str,
    brief: Option<&str>,
) -> Result<crate::code_tasks::Task, String> {
    crate::code_tasks::set_brief(engine.db(), id, brief)
}

/// Marks a piece of work finished, or puts it back to work.
pub fn code_task_set_done(
    engine: &LlmEngine,
    id: &str,
    done: bool,
) -> Result<crate::code_tasks::Task, String> {
    let state = if done {
        crate::code_tasks::State::Done
    } else {
        crate::code_tasks::State::Open
    };
    crate::code_tasks::set_state(engine.db(), id, state)
}

/// Pins a piece of work to the top of the list, or unpins it.
pub fn code_task_set_pinned(
    engine: &LlmEngine,
    id: &str,
    pinned: bool,
) -> Result<crate::code_tasks::Task, String> {
    crate::code_tasks::set_pinned(engine.db(), id, pinned)
}

/// Deletes a piece of work and everything said in it.
pub fn code_task_delete(engine: &LlmEngine, id: &str) -> Result<(), String> {
    crate::code_tasks::delete(engine.db(), id)
}

/// The unattended loop's way back into AETHER1: one job, through exactly the path the
/// button takes.
///
/// Wrapping `code_engine_run` rather than reimplementing it is the whole design. A second
/// path to the engine would be a second set of refusals, a second place the model is chosen
/// and a second chance for the two to disagree -- and the thing that is different about
/// unattended work is *when* it happens, not *what* it does.
pub struct EngineCrew {
    pub engine: std::sync::Arc<LlmEngine>,
}

impl crate::code_unattended::Crew for EngineCrew {
    fn with_db(&self, hand: &mut dyn FnMut(&llm::MemoryDb)) {
        hand(self.engine.db());
    }

    fn work(&self, task: &str, prompt: &str) -> Result<i32, String> {
        // Nothing to stream to: the operator is not here, which is the point. What the
        // engine said is written into the task's transcript by `code_engine_run` either way,
        // so it is all there when they come back.
        let mut nowhere = |_line: &str| {};
        let said: llm::Sink = &mut nowhere;
        code_engine_run(&self.engine, prompt, Some(task), said).map(|reply| reply.status)
    }

    fn review(
        &self,
        task: &str,
        since: Option<&str>,
    ) -> Result<crate::code_review::Review, String> {
        let task = crate::code_tasks::resolve(self.engine.db(), Some(task))?;
        crate::code_review::review_task(self.engine.db(), &task, since)
    }
}

/// Marks what a piece of work has changed, now, because the operator asked.
///
/// The same pass the unattended loop runs after a job, reachable without queueing anything:
/// Titus's workflow starts with a person typing "review loop" at work that is already done,
/// and a loop that can only be entered by setting something going unattended would not meet
/// that. Nothing is sent back from here -- this answers, and the operator decides.
pub fn code_review_now(
    engine: &LlmEngine,
    task: Option<&str>,
) -> Result<crate::code_review::Review, String> {
    let task = crate::code_tasks::resolve(engine.db(), task)?;
    crate::code_review::review_task(engine.db(), &task, None)
}

/// What is waiting and what has run, with anything an earlier process left behind put right.
pub fn code_unattended_board(engine: &LlmEngine) -> crate::code_unattended::Board {
    crate::code_unattended::settled(engine.db())
}

/// Sets pieces of work going on their own, and starts the loop if it is not already going.
///
/// Refused outright on a machine with no sandbox. Everything a job does happens inside
/// `code_sandbox`, and unattended work with no box around it is the one combination nothing
/// here should make easy -- a small model, a loop, write access and nobody watching.
pub fn code_unattended_queue(
    engine: &LlmEngine,
    tasks: &[String],
) -> Result<crate::code_unattended::Board, String> {
    let sandbox = crate::code_sandbox::detect();
    if !sandbox.confines() {
        return Err(format!(
            "Unattended work is refused on this machine: {}",
            crate::code_sandbox::unconfined_refusal(&sandbox)
        ));
    }
    crate::code_unattended::queue(engine.db(), tasks)
}

/// The server's way: queue the jobs, then set the loop going with an engine it owns.
///
/// The desktop app does the same two steps with a crew of its own, because what it has is an
/// app handle rather than an `Arc` -- see `main.rs`.
pub fn code_unattended_start(
    engine: &std::sync::Arc<LlmEngine>,
    tasks: &[String],
) -> Result<crate::code_unattended::Board, String> {
    let board = code_unattended_queue(engine, tasks)?;
    crate::code_unattended::go(EngineCrew {
        engine: std::sync::Arc::clone(engine),
    });
    Ok(board)
}

/// Takes everything off the queue. Anything already going finishes.
pub fn code_unattended_stop(engine: &LlmEngine) -> Result<usize, String> {
    crate::code_unattended::clear_queue(engine.db())
}

/// Breaks a goal into jobs, and creates nothing.
///
/// Two calls rather than one, on purpose: the operator reads the plan before anything
/// reaches the board. See `code_foreman`.
pub fn code_plan(engine: &LlmEngine, goal: &str) -> Result<crate::code_foreman::Plan, String> {
    crate::code_foreman::plan(engine.db(), goal)
}

/// Puts the jobs the operator kept on the board. Starts none of them.
pub fn code_plan_mint(
    engine: &LlmEngine,
    briefs: &[crate::code_foreman::Brief],
) -> Result<Vec<crate::code_tasks::Task>, String> {
    crate::code_foreman::mint(engine.db(), briefs)
}

/// Every result in this project's drop box, newest last.
///
/// The list is what makes a hand-off usable: a task that wants an input has to be able to
/// see what there is, and each row says which piece of work produced it. See `code_scratch`.
pub fn code_scratch_list(engine: &LlmEngine) -> Result<Vec<crate::code_scratch::Result_>, String> {
    let root = crate::code_workspace::root(engine.db())?;
    Ok(crate::code_scratch::results(engine.db(), &root))
}

/// One result's content.
///
/// **Untrusted.** It was written by a model inside a box, and a caller putting it in front
/// of another model owes it what a web page gets.
pub fn code_scratch_read(engine: &LlmEngine, id: &str) -> Result<String, String> {
    let root = crate::code_workspace::root(engine.db())?;
    crate::code_scratch::read(engine.db(), &root, id)
}

/// Publishes a file a piece of work left in its own slot into the drop box.
///
/// AETHER1 runs this, never the box: that is what lets a published result say truthfully
/// which task produced it. `task` defaults to the one in focus.
pub fn code_scratch_publish(
    engine: &LlmEngine,
    task: Option<&str>,
    name: &str,
    shape: &str,
    title: &str,
) -> Result<crate::code_scratch::Result_, String> {
    let shape = crate::code_scratch::Shape::from_key(shape).ok_or_else(|| {
        format!(
            "{shape:?} is not a kind of result; the kinds are {}",
            crate::code_scratch::Shape::all()
                .iter()
                .map(|s| s.key())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let root = crate::code_workspace::root(engine.db())?;
    let task = crate::code_tasks::resolve(engine.db(), task)?;
    crate::code_scratch::publish(engine.db(), &root, &task.id, name, shape, title)
}

/// Empties the drop box, leaving each task's own slot alone.
pub fn code_scratch_clear(engine: &LlmEngine) -> Result<usize, String> {
    let root = crate::code_workspace::root(engine.db())?;
    crate::code_scratch::clear(engine.db(), &root)
}

/// The sentence the voice test speaks. Short enough to be quick, long enough that a voice
/// which is technically producing audio but producing rubbish is audibly rubbish.
pub const VOICE_TEST_SENTENCE: &str =
    "Welcome to the Aether1 Platform. Speech is working correctly.";

/// Actually says something out loud, and reports every engine it tried on the way.
///
/// The point is the report. A status field can say the system voice is available and the
/// operator can still hear nothing, because "installed" and "produces audio on this machine right now"
/// are different claims and only one of them is the one they care about. So this makes the
/// real attempt and hands back what each engine said -- including on success, because
/// "it spoke, but with the basic voice" is the answer to the most common complaint.
pub fn test_speech(engine: &LlmEngine) -> Result<(PathBuf, Value), Value> {
    let db = engine.db();
    let cache_dir = project_root().join("backend").join("audio_cache");
    let configured_voice = db.get_setting_string("voice_name", llm::DEFAULT_VOICE);
    let local_voice = db.get_setting_string("tts_local_voice", "");
    let system_voice = db.get_setting_string("tts_system_voice", "");
    let local_only = crate::local_only::enabled(db);
    let tts_engine =
        llm::TtsEngine::from_key(&db.get_setting_string("tts_engine", "os")).resolve(local_only);

    // The test sentence goes through the operator's list like anything else. A test that
    // took a different route through this function would be proving the wrong route works.
    let speller = crate::speech_words::speller(db);

    match llm::generate_speech_reporting(
        &cache_dir,
        VOICE_TEST_SENTENCE,
        tts_engine,
        Some(&configured_voice),
        Some(&local_voice),
        Some(&system_voice),
        &speller,
    ) {
        Ok(speech) => {
            let report = serde_json::json!({
                "ok": true,
                "engine": speech.engine,
                "attempts": speech.attempts,
                "spoken": VOICE_TEST_SENTENCE,
            });
            Ok((speech.path, report))
        }
        Err(attempts) => Err(serde_json::json!({
            "ok": false,
            "attempts": attempts,
            // Nothing spoke, so the operator is owed the reason in one line rather than a
            // list they have to read backwards.
            "why": attempts
                .last()
                .map(|a| format!("{}: {}", a.engine, a.detail))
                .unwrap_or_else(|| "nothing tried to speak".to_string()),
        })),
    }
}

pub fn available_system_voices() -> Value {
    match llm::tts_system_voices() {
        Ok(voices) => serde_json::json!({
            "ok": true,
            "voices": voices.into_iter().map(|(id, label)| serde_json::json!({ "id": id, "label": label })).collect::<Vec<_>>(),
        }),
        Err(why) => serde_json::json!({ "ok": false, "why": why, "voices": [] }),
    }
}

pub fn uninstall_managed_piper() -> Value {
    match llm::tts::uninstall_managed_piper() {
        Ok(message) => serde_json::json!({ "ok": true, "message": message }),
        Err(message) => serde_json::json!({ "ok": false, "message": message }),
    }
}

pub fn test_system_voice(engine: &LlmEngine, voice: &str) -> Result<(PathBuf, Value), Value> {
    let voices = match llm::tts_system_voices() {
        Ok(voices) => voices,
        Err(why) => return Err(serde_json::json!({ "ok": false, "why": why })),
    };
    if !voices.iter().any(|(id, _)| id == voice) {
        return Err(
            serde_json::json!({ "ok": false, "why": "That voice is not available on this computer. Refresh the list and choose an installed voice." }),
        );
    }
    let db = engine.db();
    let cache_dir = project_root().join("backend").join("audio_cache");
    let speller = crate::speech_words::speller(db);
    match llm::generate_speech_reporting(
        &cache_dir,
        VOICE_TEST_SENTENCE,
        llm::TtsEngine::Os,
        None,
        None,
        Some(voice),
        &speller,
    ) {
        Ok(speech) => Ok((
            speech.path,
            serde_json::json!({ "ok": true, "engine": speech.engine, "attempts": speech.attempts, "spoken": VOICE_TEST_SENTENCE }),
        )),
        Err(attempts) => Err(
            serde_json::json!({ "ok": false, "attempts": attempts, "why": attempts.last().map(|a| format!("{}: {}", a.engine, a.detail)).unwrap_or_else(|| "nothing tried to speak".to_string()) }),
        ),
    }
}

/// Transcribes a recording made in the page. The audio is written to the same cache
/// directory the synthesized speech lives in, transcribed, and deleted -- a recording of
/// the operator's voice is not something to leave lying around after it has been read.
pub fn transcribe_audio(engine: &LlmEngine, wav: &[u8]) -> Result<String, String> {
    let db = engine.db();
    let cache_dir = project_root().join("backend").join("audio_cache");
    let staged = llm::stage_audio(&cache_dir, wav)?;

    let model = db.get_setting_string("stt_model_path", "");
    let language = db.get_setting_string("stt_language", "en");
    let result = llm::transcribe(&staged, Some(&model), Some(&language));

    let _ = std::fs::remove_file(&staged);
    result
}

/// Whether speech in and out can happen without the network, and if not, what is missing.
/// The settings panel reports this rather than making the operator guess why the
/// microphone button does nothing.
pub fn voice_status(engine: &LlmEngine) -> Value {
    let db = engine.db();
    let tts_engine = db.get_setting_string("tts_engine", "os");
    let stt_model = db.get_setting_string("stt_model_path", "");

    let speech_out = llm::tts_os_status();
    let speech_in = llm::stt_local_status(Some(&stt_model));

    serde_json::json!({
        "tts_engine": tts_engine,
        // Reported next to the engine because local-only mode overrules explicit cloud
        // synthesis; Auto itself only tries on-device engines.
        "local_only": crate::local_only::enabled(db),
        "local_only_forced": crate::local_only::env_forced(),
        "speech_out": match &speech_out {
            Ok(()) => serde_json::json!({ "local": true, "binary": llm::tts_os_engine_name() }),
            Err(why) => serde_json::json!({ "local": false, "why": why }),
        },
        "speech_in": match &speech_in {
            Ok((binary, model)) => serde_json::json!({
                "local": true,
                "binary": binary.display().to_string(),
                "model": model.display().to_string(),
            }),
            Err(why) => serde_json::json!({ "local": false, "why": why }),
        },
        "offline_capable": speech_out.is_ok() && speech_in.is_ok(),
    })
}

/// The shape both front ends read: who is leaving, what they said, and who is answering.
pub fn handover_json(handover: &llm::flow::Handover) -> Value {
    serde_json::json!({
        "from": handover.speaker_name(),
        "line": handover.line,
        "to": handover.to_name(),
        "to_key": handover.to_key(),
    })
}

/// Get the list of detected projects and their Graft status
pub fn graft_detect_projects(engine: &LlmEngine) -> Result<Value, String> {
    let projects = crate::graft::detect_projects();
    let projects_json: Vec<Value> = projects
        .iter()
        .map(|p| {
            serde_json::json!({
                "path": p.path.to_string_lossy().to_string(),
                "name": p.name,
                "graft_status": p.graft_status.to_string(),
                "tracked": crate::graft::is_tracked(engine.db(), &p.path),
            })
        })
        .collect();
    Ok(serde_json::json!(projects_json))
}

/// Build the Graft graph for a project
pub fn graft_build_graph(_engine: &LlmEngine, project_path: String) -> Result<Value, String> {
    let path = PathBuf::from(&project_path);
    crate::graft::build_graph(&path)?;
    Ok(serde_json::json!({
        "success": true,
        "message": format!("Graft graph built for {}", path.display()),
    }))
}

/// Start or stop asking one project's graph.
pub fn graft_track_project(
    engine: &LlmEngine,
    project_path: String,
    tracked: bool,
) -> Result<Value, String> {
    let path = PathBuf::from(&project_path);
    crate::graft::set_tracked(engine.db(), &path, tracked)?;
    Ok(serde_json::json!({
        "success": true,
        "tracked": tracked,
        "track_all": crate::graft::tracking_all(engine.db()),
        "message": format!(
            "{} {}",
            if tracked { "Now asking" } else { "No longer asking" },
            path.display()
        ),
    }))
}

/// Get Graft version information
pub fn graft_version() -> Result<Value, String> {
    let version = crate::graft::get_graft_version()?;
    Ok(serde_json::json!({
        "version": version,
        "installed": true,
    }))
}

/// Starts installing Graft, returning immediately with the install's first state.
///
/// Nothing from the HUD reaches npm: the package name is a constant in `graft_install`, and
/// this takes no arguments at all. The local-only refusal lives there rather than here, the
/// same way the voice download's does, because this is not the only door into it.
pub fn start_graft_install(engine: &LlmEngine) -> Value {
    match crate::graft_install::start(engine.db()) {
        Ok(install) => serde_json::json!({ "ok": true, "install": install }),
        Err(message) => serde_json::json!({ "ok": false, "message": message }),
    }
}

/// What the Graft install has reported, or a null when none has been started this session.
/// Polled about once a second while the bar is on screen, so it stays a cheap read.
pub fn graft_install_status() -> Value {
    serde_json::json!({ "install": crate::graft_install::snapshot() })
}

/// Clears a finished or failed install row. Never touches a running one.
pub fn forget_graft_install() -> Value {
    serde_json::json!({ "ok": crate::graft_install::forget() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan_of(servers: &[(u16, &[&str])]) -> model_scanner::ScanResult {
        let local_servers = servers
            .iter()
            .map(|(port, models)| model_scanner::LocalServer {
                endpoint: format!("http://localhost:{port}"),
                port: *port,
                api: model_scanner::LocalApi::Native,
                provider_key: model_scanner::LocalApi::Native.provider_key(),
                models: models.iter().map(|m| m.to_string()).collect(),
                label: format!("Local server on port {port}"),
            })
            .collect();
        model_scanner::ScanResult {
            cloud_keys: model_scanner::CloudKeys::default(),
            ollama: model_scanner::OllamaStatus {
                available: false,
                cli_installed: false,
                endpoint: "http://localhost:11434".to_string(),
                models: Vec::new(),
                recommended_model: String::new(),
            },
            lmstudio: model_scanner::LmStudioStatus {
                available: false,
                endpoint: "http://localhost:1234/v1".to_string(),
                models: Vec::new(),
                recommended_model: String::new(),
            },
            local_servers,
            has_local_provider: true,
            has_cloud_key: false,
        }
    }

    #[test]
    fn the_engine_checks_seat_models_on_the_server_it_dials() {
        let scan = scan_of(&[(11434, &["qwen-a"]), (1234, &["qwen-b"])]);
        assert_eq!(
            engine_server_models(&scan, "http://127.0.0.1:1234/v1"),
            vec!["qwen-b".to_string()]
        );
        assert_eq!(
            engine_server_models(&scan, "http://localhost:11434"),
            vec!["qwen-a".to_string()]
        );
    }

    #[test]
    fn an_endpoint_the_scan_cannot_see_has_no_models_to_offer() {
        let scan = scan_of(&[(11434, &["qwen-a"])]);
        assert!(engine_server_models(&scan, "http://192.168.1.9:11434").is_empty());
        assert!(engine_server_models(&scan, "http://localhost:8080").is_empty());
        assert!(engine_server_models(&scan, "not a url").is_empty());
    }

    fn resume_engine(name: &str) -> LlmEngine {
        let path =
            std::env::temp_dir().join(format!("aether1_resume_{name}_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        LlmEngine::new(llm::MemoryDb::open(path).unwrap())
    }

    /// Clearing a conversation takes its recap with it.
    ///
    /// Found by review, and the shape of the fault is why it matters: conversation ids are
    /// reused -- "default" cannot even be deleted -- so without this, somebody who cleared
    /// a long conversation got an empty transcript on screen and a summary of everything
    /// they had just cleared sent to the model on their next question. The one copy of the
    /// conversation still being read back to them was the one the clear left behind.
    #[test]
    fn clearing_a_conversation_removes_its_recap() {
        let engine = resume_engine("clear_recap");
        let dir = std::env::temp_dir().join(format!("aether1_clear_recap_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        engine
            .db()
            .set_setting(
                "vault_path",
                &serde_json::Value::String(dir.to_string_lossy().to_string()),
            )
            .unwrap();
        let path = llm::recap_note_path(engine.db(), "default").expect("a recap path");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "---\ncovers: 4\n---\n\nWhat they said earlier.\n").unwrap();
        engine.db().add_message("default", "user", "hello").unwrap();

        clear_messages(&engine, None).expect("clear");

        assert!(!path.exists(), "the recap goes with the rows it summarised");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_writes_only_what_the_settings_pane_sends() {
        let engine = resume_engine("pane_keys");
        // An ordinary save.
        save_settings(
            &engine,
            serde_json::json!({"agent_name": "Rory", "tools_enabled": true}),
        )
        .unwrap();

        // Keys the page never sends, each of which decides what the companion may do or
        // records something only the program should write.
        for stranger in [
            "tool_always_allow",
            "command_allowlist_seeded",
            "code_net_allow",
            "something_new",
        ] {
            let err = save_settings(
                &engine,
                serde_json::json!({"agent_name": "Mallory", stranger: ["x"]}),
            )
            .unwrap_err();
            assert!(err.contains(stranger), "{err}");
            assert!(
                engine.db().get_setting(stranger).unwrap().is_none(),
                "{stranger} was written"
            );
        }
        // And the key that was fine did not go in beside a refused one.
        assert_eq!(engine.db().get_setting_string("agent_name", ""), "Rory");
    }

    /// A ledger row saying the provider has nothing left.
    fn spent_row(engine: &LlmEngine, provider: llm::Provider) {
        engine
            .db()
            .record_provider_headroom(
                provider.key(),
                llm::ledger::Stored {
                    reading: llm::ledger::Reading {
                        requests_left: Some(0),
                        requests_reset_in: Some(3_600),
                        ..Default::default()
                    },
                    seen_at: llm::ledger::now(),
                },
            )
            .unwrap();
    }

    fn is_spent(engine: &LlmEngine, provider: llm::Provider) -> bool {
        matches!(
            llm::ledger::standing(
                engine.db().provider_headroom(provider.key()),
                llm::ledger::now()
            ),
            llm::ledger::Standing::Spent { .. }
        )
    }

    #[test]
    fn a_replaced_key_does_not_inherit_the_old_keys_spent_allowance() {
        // The case this is for: the allowance runs out, the operator pastes in a key from
        // another account, and the row filed under "anthropic" tells Auto the fresh key
        // has nothing left for the rest of an hour it never spent.
        let engine = resume_engine("ledger_key_swap");
        crate::secrets::use_settings_table_only();
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "anthropic", "llm_api_key": "sk-first"}),
        )
        .unwrap();
        spent_row(&engine, llm::Provider::Anthropic);
        assert!(is_spent(&engine, llm::Provider::Anthropic));

        // A save that changes nothing about the connection leaves the row alone -- the
        // allowance is still that key's, and forgetting it on every save would make the
        // ledger useless.
        save_settings(&engine, serde_json::json!({"agent_name": "Rory"})).unwrap();
        assert!(
            is_spent(&engine, llm::Provider::Anthropic),
            "an unrelated save must not throw the reading away"
        );

        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "anthropic", "llm_api_key": "sk-second"}),
        )
        .unwrap();
        assert!(
            !is_spent(&engine, llm::Provider::Anthropic),
            "the new key has its own allowance, and nothing yet known about it"
        );
    }

    #[test]
    fn repointing_the_gateway_forgets_what_the_last_one_had_left() {
        // The gateway's address is half of which provider is actually answering, so a new
        // address is as much a new connection as a new key is.
        let engine = resume_engine("ledger_gateway_move");
        crate::secrets::use_settings_table_only();
        save_settings(
            &engine,
            serde_json::json!({"llm_gateway_url": "http://one.invalid/v1", "llm_gateway_key": "gw-1"}),
        )
        .unwrap();
        spent_row(&engine, llm::Provider::Gateway);
        save_settings(
            &engine,
            serde_json::json!({"llm_gateway_url": "http://two.invalid/v1"}),
        )
        .unwrap();
        assert!(!is_spent(&engine, llm::Provider::Gateway));
    }

    #[test]
    fn forgetting_an_account_forgets_what_it_had_left() {
        let engine = resume_engine("ledger_forget_account");
        crate::secrets::use_settings_table_only();
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "openai", "llm_api_key": "sk-openai"}),
        )
        .unwrap();
        spent_row(&engine, llm::Provider::OpenAi);
        forget_provider_account(&engine, "openai").unwrap();
        assert!(engine
            .db()
            .provider_headroom(llm::Provider::OpenAi.key())
            .is_none());
    }

    #[test]
    fn the_switches_and_program_lists_are_checked_for_shape() {
        let engine = resume_engine("pane_shapes");
        assert!(save_settings(&engine, serde_json::json!({"code_run_unconfined": "yes"})).is_err());
        assert!(save_settings(&engine, serde_json::json!({"local_only": 0})).is_err());
        assert!(save_settings(&engine, serde_json::json!({"command_allowlist": "ls"})).is_err());
        for bad in ["/bin/sh", "sh -c", "", "..\\cmd"] {
            assert!(
                save_settings(&engine, serde_json::json!({"command_allowlist": [bad]})).is_err(),
                "{bad:?}"
            );
        }
        save_settings(
            &engine,
            serde_json::json!({"command_allowlist": ["ls", "git"], "local_only": true}),
        )
        .unwrap();
    }

    /// What a picker that can only save a provider and a model sends when Auto is chosen,
    /// and what has to be in the database afterwards.
    ///
    /// The three things this is really defending, each of which was reachable before and
    /// one of which was found by driving the real server rather than by reading:
    ///   * `Provider::from_key("auto")` is `Offline`, so the word in the provider slot
    ///     would make an unroutable turn answer from the offline persona's canned replies.
    ///   * That slot is the only record of which of the two local shapes the endpoint is
    ///     being driven as, and the word overwrites it.
    ///   * The blank model that comes with it wiped the model the operator had, so nothing
    ///     named a model at all -- "no model by that name" on a machine with three
    ///     installed.
    #[test]
    fn the_pickers_spelling_of_auto_becomes_the_switch_and_never_reaches_the_database() {
        let engine = resume_engine("auto_spelling");
        save_settings(
            &engine,
            serde_json::json!({
                "llm_provider": "lmstudio",
                "llm_endpoint": "http://127.0.0.1:1234",
                "llm_model": "qwen3:8b",
            }),
        )
        .expect("the ordinary save works");

        // Now the popover: a provider of "auto" and a blank model, and nothing else.
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "auto", "llm_model": ""}),
        )
        .expect("the auto save works");

        let db = engine.db();
        assert!(
            llm::auto::enabled(db),
            "the switch is on, which is the one thing to read"
        );
        assert_eq!(
            db.get_setting_string("llm_provider", ""),
            "lmstudio",
            "the provider slot keeps a real provider, so an unroutable turn is not offline"
        );
        assert_eq!(
            db.get_setting_string("llm_model", ""),
            "qwen3:8b",
            "a blank model is the absence of a choice, not a choice of nothing"
        );
        assert_eq!(
            llm::auto::stored_provider(db),
            llm::Provider::LmStudio,
            "and the local server's shape survived, so its models are not read as Ollama's"
        );
    }

    /* What the Settings pane renders a switch from has to be what the engine would do
    with nothing stored, or the pane shows the opposite of what is running and then makes
    it true the first time anything is saved. `tools_enabled` was the one that got away:
    declared false here, defaulted true in `tools::tools_enabled`, so a fresh install drew
    the Tools switch off while the companion was happily reading files, and one Save of an
    unrelated field switched them off in earnest. Pinned rather than commented, because the
    two live in different files and nothing else would notice them drifting apart. */
    #[test]
    fn the_settings_pane_is_shown_the_same_tool_switch_the_engine_is_running_with() {
        let engine = resume_engine("tool_switch_default");
        assert!(
            crate::tools::tools_enabled(engine.db()),
            "the engine's default is the thing being matched; if this moved, move the \
             declared default with it"
        );
        assert_eq!(
            get_settings(&engine)["settings"]["tools_enabled"],
            serde_json::Value::Bool(true),
            "the pane would draw the switch off and write that off on the next Save"
        );
    }

    #[test]
    fn a_default_is_not_reported_as_something_the_operator_chose() {
        // The merge in `get_settings` makes a stored row and a declared default look
        // identical in `settings`, which is what let the pane write a default back as an
        // answer on the first Save (#261). `answered` is the only thing that tells them
        // apart, so it has to be exactly the stored keys and nothing else.
        let engine = resume_engine("answered_provenance");
        let before = get_settings(&engine);
        let answered = before["answered"]
            .as_array()
            .expect("the envelope carries the answered list");
        assert!(
            !answered.iter().any(|k| k == "tools_enabled"),
            "nothing has chosen tools_enabled yet, but it is in `settings` as a default: \
             {answered:?}"
        );
        assert_eq!(
            before["settings"]["tools_enabled"],
            serde_json::Value::Bool(true),
            "the default still has to be sent, or the pane has nothing to draw"
        );

        engine
            .db()
            .set_setting("tools_enabled", &serde_json::Value::Bool(true))
            .expect("store the same value the default already had");

        let after = get_settings(&engine);
        assert!(
            after["answered"]
                .as_array()
                .expect("the answered list")
                .iter()
                .any(|k| k == "tools_enabled"),
            "storing the value is the choice, even when it matches the default -- that is \
             the distinction the row exists to record"
        );
        // And the value itself is unchanged, so this says nothing about what is stored,
        // only about whether anybody stored it.
        assert_eq!(
            after["settings"]["tools_enabled"],
            before["settings"]["tools_enabled"]
        );
    }

    #[test]
    fn a_stored_setting_is_listed_as_answered_by_its_own_name() {
        let engine = resume_engine("answered_single");
        assert!(!engine
            .db()
            .answered_settings()
            .expect("the answered list")
            .contains(&"agent_name".to_string()));
        engine
            .db()
            .set_setting("agent_name", &serde_json::Value::from("AURORA"))
            .expect("store a name");
        assert!(engine
            .db()
            .answered_settings()
            .expect("the answered list")
            .contains(&"agent_name".to_string()));
    }

    /// The whole point of the change. An approved action's output has to come back as a
    /// model turn stored in the conversation that asked -- before this it went to the
    /// frontend's approval card and nowhere else, so the model answered from memory while
    /// its own result sat on screen underneath.
    #[test]
    fn an_approved_action_is_answered_in_the_session_that_asked() {
        let engine = resume_engine("answers");
        let id = engine
            .db()
            .log_action(
                "search_web",
                &serde_json::json!({"query": "latest F1 race"}),
                false,
                llm::ActionStatus::Executed,
                None,
                Some("sess-7"),
            )
            .unwrap();
        engine
            .db()
            .set_action_outcome(
                id,
                llm::ActionStatus::Executed,
                Some("1. F1 2026 RACE RESULTS\n   https://www.formula1.com/en/results"),
                None,
                Some("operator"),
            )
            .unwrap();

        let mut streamed = String::new();
        let value = resume_after_action(
            &engine,
            id,
            &mut |delta| streamed.push_str(delta),
            &mut |_| {},
        )
        .unwrap();

        // No model is configured here, so the offline reply is what comes back -- enough to
        // prove the turn ran, was streamed, and was filed under the right session.
        assert!(
            !value["reply"].as_str().unwrap_or_default().is_empty(),
            "{value}"
        );
        assert!(!streamed.is_empty(), "the answer has to reach the sink too");

        let stored = engine.db().get_messages("sess-7", 8).unwrap();
        assert!(
            stored.iter().any(|m| m.sender != "user"),
            "the answer must be stored in the asking session: {stored:?}"
        );
        // The envelope is transient, exactly as it is inside the tool loop: a transcript
        // carrying a synthetic operator turn full of search results reads as something the
        // operator typed.
        assert!(
            !stored.iter().any(|m| m.text.contains("[TOOL RESULTS]")),
            "the envelope was stored as a message: {stored:?}"
        );
    }

    /// Logs a tool call the way `tools::run` does for an automatic one: in, then out.
    fn finished_step(engine: &LlmEngine, session: &str, tool: &str, result: &str) -> i64 {
        let id = engine
            .db()
            .log_action(
                tool,
                &serde_json::json!({}),
                false,
                llm::ActionStatus::Running,
                None,
                Some(session),
            )
            .unwrap();
        engine
            .db()
            .set_action_outcome(
                id,
                llm::ActionStatus::Executed,
                Some(result),
                None,
                Some("automatic"),
            )
            .unwrap();
        id
    }

    /// The defect this exists for, driven first on the real binary: a turn stores its
    /// question, runs a tool, and is killed before it answers. The tool's row survived
    /// complete and the transcript held only the question, with nothing joining them.
    #[test]
    fn a_question_whose_tools_finished_but_was_never_answered_is_interrupted() {
        let engine = resume_engine("interrupted");
        engine.add_message("sess-i", "user", "How busy is this machine?");
        finished_step(&engine, "sess-i", "telemetry_detail", "CPU 12%");

        let value = interrupted_turn(&engine, Some("sess-i".to_string())).unwrap();
        assert_eq!(value["interrupted"], true, "{value}");
        assert_eq!(value["asked"], "How busy is this machine?");
        assert_eq!(value["steps"][0]["tool"], "telemetry_detail");
        assert_eq!(value["steps"][0]["status"], "executed");
    }

    #[test]
    fn an_answered_question_is_not_interrupted() {
        let engine = resume_engine("answered");
        engine.add_message("sess-a", "user", "How busy?");
        finished_step(&engine, "sess-a", "telemetry_detail", "CPU 12%");
        engine.add_message("sess-a", "aurora", "Quiet.");
        let value = interrupted_turn(&engine, Some("sess-a".to_string())).unwrap();
        assert_eq!(value["interrupted"], false, "{value}");
    }

    /// Nothing ran, so there is nothing recorded to carry on from -- that is just a
    /// question, and asking it again is the way forward.
    #[test]
    fn a_question_no_tool_ran_for_is_not_interrupted() {
        let engine = resume_engine("no_tools");
        engine.add_message("sess-n", "user", "Hello?");
        let value = interrupted_turn(&engine, Some("sess-n".to_string())).unwrap();
        assert_eq!(value["interrupted"], false, "{value}");
    }

    /// A card still waiting on the operator is the way forward for that turn. A second
    /// route to answering it would let one turn be answered twice.
    #[test]
    fn a_turn_waiting_on_a_card_is_left_to_the_card() {
        let engine = resume_engine("card");
        engine.add_message("sess-c", "user", "Tidy my notes");
        finished_step(&engine, "sess-c", "search_memory", "found");
        engine
            .db()
            .log_action(
                "write_note",
                &serde_json::json!({}),
                true,
                llm::ActionStatus::Proposed,
                None,
                Some("sess-c"),
            )
            .unwrap();
        let value = interrupted_turn(&engine, Some("sess-c".to_string())).unwrap();
        assert_eq!(value["interrupted"], false, "{value}");
    }

    /// Another conversation's tools are not this one's steps.
    #[test]
    fn another_conversations_tools_are_not_carried_over() {
        let engine = resume_engine("other");
        engine.add_message("sess-x", "user", "Question");
        finished_step(&engine, "sess-y", "telemetry_detail", "CPU 12%");
        let value = interrupted_turn(&engine, Some("sess-x".to_string())).unwrap();
        assert_eq!(value["interrupted"], false, "{value}");
    }

    /// Carrying a turn on answers once and stores only the answer. With no model configured
    /// nothing can ask for a new tool, so the log gaining no row shows the replay itself
    /// runs none -- a finished step is not paid for twice. Once answered, the turn is no
    /// longer interrupted and cannot be carried on a second time.
    #[test]
    fn carrying_an_interrupted_turn_on_answers_it_once_and_reruns_no_step() {
        let engine = resume_engine("carry");
        engine.add_message("sess-r", "user", "How busy is this machine?");
        finished_step(&engine, "sess-r", "telemetry_detail", "CPU 12%");
        let before = engine.db().recent_actions(50).unwrap().len();

        let mut streamed = String::new();
        let value = resume_interrupted_turn(
            &engine,
            Some("sess-r".to_string()),
            &mut |d| streamed.push_str(d),
            &mut |_| {},
        )
        .unwrap();
        assert!(
            !value["reply"].as_str().unwrap_or_default().is_empty(),
            "{value}"
        );
        assert!(!streamed.is_empty(), "the answer has to reach the sink too");

        assert_eq!(
            engine.db().recent_actions(50).unwrap().len(),
            before,
            "carrying a turn on must not run a tool"
        );
        let stored = engine.db().get_messages("sess-r", 8).unwrap();
        assert!(stored.iter().any(|m| m.sender != "user"), "{stored:?}");
        assert!(
            !stored.iter().any(|m| m.text.contains("[TOOL RESULTS]")),
            "the envelope was stored as a message: {stored:?}"
        );

        assert_eq!(
            interrupted_turn(&engine, Some("sess-r".to_string())).unwrap()["interrupted"],
            false
        );
        assert!(resume_interrupted_turn(
            &engine,
            Some("sess-r".to_string()),
            &mut |_| {},
            &mut |_| {}
        )
        .is_err());
    }

    /// Found by Codex review: two timestamps in the same second cannot tell one turn from
    /// the next. A question asked straight after a finished turn must not inherit that
    /// turn's last tool result -- the model would answer one request from another's
    /// evidence. Tied to the question by id, not by time.
    #[test]
    fn a_new_question_does_not_inherit_the_previous_turns_tools() {
        let engine = resume_engine("same_second");
        engine.add_message("sess-s", "user", "First question");
        finished_step(&engine, "sess-s", "telemetry_detail", "CPU 12%");
        engine.add_message("sess-s", "aurora", "Quiet.");
        // Same second, on purpose: no sleep between them.
        engine.add_message("sess-s", "user", "Second question");
        let value = interrupted_turn(&engine, Some("sess-s".to_string())).unwrap();
        assert_eq!(value["interrupted"], false, "{value}");
    }

    /// Found by Codex review: after a turn stopped on a card the operator then declined,
    /// the declined step must come along with the earlier results, or the model is told
    /// only what went well and asks for the same thing again.
    #[test]
    fn a_declined_step_is_carried_with_the_earlier_results() {
        let engine = resume_engine("declined");
        engine.add_message("sess-d", "user", "Tidy my notes");
        finished_step(&engine, "sess-d", "search_memory", "found 3");
        let id = engine
            .db()
            .log_action(
                "archive_note",
                &serde_json::json!({}),
                true,
                llm::ActionStatus::Proposed,
                None,
                Some("sess-d"),
            )
            .unwrap();
        // While the card is waiting, the card is the way forward.
        assert_eq!(
            interrupted_turn(&engine, Some("sess-d".to_string())).unwrap()["interrupted"],
            false
        );
        engine
            .db()
            .set_action_outcome(
                id,
                llm::ActionStatus::Rejected,
                Some("declined"),
                None,
                Some("operator"),
            )
            .unwrap();
        let turn = engine.db().interrupted_turn("sess-d").unwrap().unwrap();
        assert_eq!(turn.steps.len(), 2, "{turn:?}");
        let refusal = step_outcome(&turn.steps[1]).expect_err("a declined step is not a result");
        assert!(refusal.contains("declined"), "{refusal}");
    }

    /// Puts a question to the operator the way the tool loop does.
    fn ask(engine: &LlmEngine, session: &str, args: serde_json::Value) -> (String, i64) {
        let ctx = tools::ToolContext::new(engine.db()).in_session(Some(session));
        let told = tools::run(tools::registry(), &ctx, "ask_operator", &args).unwrap();
        let id = engine.db().pending_actions().unwrap().last().unwrap().id;
        (told, id)
    }

    /// The whole shape: the model asks, the operator is shown a question (not an approval),
    /// the answer is recorded as the proposal's result and handed back as a model turn
    /// stored in the asking conversation.
    #[test]
    fn a_question_is_asked_answered_and_handed_back() {
        let engine = resume_engine("ask_flow");
        engine.add_message("sess-q", "user", "Add Rachel's birthday");
        let (told, id) = ask(
            &engine,
            "sess-q",
            serde_json::json!({"question": "Which Rachel?", "options": ["Rachel Green", "Rachel Berry"]}),
        );
        assert!(told.starts_with(&format!("ASKED (id {id})")), "{told}");
        assert!(told.contains("Do not guess"), "{told}");
        let waiting = pending_actions(&engine);
        assert_eq!(
            waiting[0].preview.as_deref(),
            Some("Ask: Which Rachel? [Rachel Green / Rachel Berry]")
        );
        assert_eq!(waiting[0].always_allowable, Some(false));

        let done = answer_question(&engine, id, "rachel berry", "the owner").unwrap();
        assert_eq!(done["result"], "The operator answered: Rachel Berry");
        assert_eq!(done["session_id"], "sess-q");
        let row = engine.db().get_action(id).unwrap().unwrap();
        assert_eq!(row.status, llm::ActionStatus::Executed);
        assert_eq!(row.approved_by.as_deref(), Some("the owner"));

        let value = resume_after_action(&engine, id, &mut |_| {}, &mut |_| {}).unwrap();
        assert!(
            !value["reply"].as_str().unwrap_or_default().is_empty(),
            "{value}"
        );
        assert!(engine
            .db()
            .get_messages("sess-q", 8)
            .unwrap()
            .iter()
            .any(|m| m.sender != "user"));
    }

    /// LangGraph's point, kept: an answer that does not fit saves nothing, and the question
    /// can be answered again.
    #[test]
    fn an_answer_that_does_not_fit_saves_nothing_and_leaves_the_question_open() {
        let engine = resume_engine("ask_refused");
        let (_, id) = ask(
            &engine,
            "sess-r2",
            serde_json::json!({"question": "Which?", "options": ["a", "b"]}),
        );
        assert!(answer_question(&engine, id, "c", "x").is_err());
        assert!(answer_question(&engine, id, "  ", "x").is_err());
        let row = engine.db().get_action(id).unwrap().unwrap();
        assert_eq!(
            row.status,
            llm::ActionStatus::Proposed,
            "a refusal must not claim the card"
        );
        assert!(answer_question(&engine, id, "b", "x").is_ok());
        assert!(
            answer_question(&engine, id, "a", "x").is_err(),
            "a second answer must not overwrite the first"
        );
    }

    /// A question put to one conversation is that conversation's to answer -- not an
    /// approver's, because an answer is the speaker's own words.
    #[test]
    fn a_question_in_somebody_elses_conversation_is_not_yours_to_answer() {
        let engine = resume_engine("ask_theirs");
        let (_, id) = ask(
            &engine,
            "@millie/sess",
            serde_json::json!({"question": "What should I call this room?"}),
        );
        let refused = answer_question(&engine, id, "the den", "the owner").unwrap_err();
        assert!(refused.contains("somebody else"), "{refused}");
        assert_eq!(
            engine.db().get_action(id).unwrap().unwrap().status,
            llm::ActionStatus::Proposed
        );
    }

    /// Only questions are answered this way: the route must not become a way to approve
    /// anything else with a typed word.
    #[test]
    fn only_a_question_can_be_answered_this_way() {
        let engine = resume_engine("ask_only");
        let id = engine
            .db()
            .log_action(
                "write_note",
                &serde_json::json!({"note": "a.md", "content": "x"}),
                true,
                llm::ActionStatus::Proposed,
                None,
                Some("sess-o"),
            )
            .unwrap();
        let refused = answer_question(&engine, id, "yes", "x").unwrap_err();
        assert!(refused.contains("not a question"), "{refused}");
        assert_eq!(
            engine.db().get_action(id).unwrap().unwrap().status,
            llm::ActionStatus::Proposed
        );
    }

    /// A malformed question is a message back to the model, not a card in front of the
    /// operator.
    #[test]
    fn a_malformed_question_never_reaches_the_operator() {
        let engine = resume_engine("ask_malformed");
        let ctx = tools::ToolContext::new(engine.db()).in_session(Some("sess-m2"));
        let err = tools::run(
            tools::registry(),
            &ctx,
            "ask_operator",
            &serde_json::json!({"question": "q", "options": ["1","2","3","4","5","6","7"]}),
        )
        .unwrap_err();
        assert!(err.contains("at most"), "{err}");
        assert!(engine.db().pending_actions().unwrap().is_empty());
    }

    /// A tool the crash caught in the middle is handed over as unknown -- not as success,
    /// which would have the model claim work nobody saw finish, and not as absent, which
    /// would have it do the work a second time.
    #[test]
    fn a_step_caught_mid_run_is_reported_as_unknown_not_as_done() {
        let engine = resume_engine("mid_run");
        engine.add_message("sess-m", "user", "Write the note");
        let id = engine
            .db()
            .log_action(
                "append_note",
                &serde_json::json!({}),
                true,
                llm::ActionStatus::Running,
                None,
                Some("sess-m"),
            )
            .unwrap();
        let turn = engine.db().interrupted_turn("sess-m").unwrap().unwrap();
        assert_eq!(turn.steps[0].id, id);
        let outcome = step_outcome(&turn.steps[0]);
        let words = outcome.expect_err("an unfinished step has no result");
        assert!(words.contains("not known"), "{words}");
    }

    /// An automatic call is logged as running, not proposed. Logged as proposed, a crash
    /// in the middle of the tool left a row `pending_actions` offered as an approval card:
    /// a question nobody asked, whose "yes" would have run the tool again.
    #[test]
    fn an_automatic_call_cut_off_leaves_no_approval_card() {
        let engine = resume_engine("phantom");
        engine
            .db()
            .log_action(
                "telemetry_detail",
                &serde_json::json!({}),
                false,
                llm::ActionStatus::Running,
                None,
                Some("sess-p"),
            )
            .unwrap();
        assert!(engine.db().pending_actions().unwrap().is_empty());
    }

    /// A proposal raised outside a chat (the CLI, or a build older than the column) has no
    /// conversation to resume. Refusing is the only safe answer: picking whichever session
    /// is open would drop these results into an unrelated one.
    #[test]
    fn an_action_with_no_session_is_refused_rather_than_guessed_at() {
        let engine = resume_engine("no_session");
        let id = engine
            .db()
            .log_action(
                "search_web",
                &serde_json::json!({"query": "x"}),
                false,
                llm::ActionStatus::Executed,
                None,
                None,
            )
            .unwrap();
        engine
            .db()
            .set_action_outcome(
                id,
                llm::ActionStatus::Executed,
                Some("results"),
                None,
                Some("operator"),
            )
            .unwrap();

        let err = resume_after_action(&engine, id, &mut |_| {}, &mut |_| {}).unwrap_err();
        assert!(err.contains("not proposed in a conversation"), "{err}");
    }

    /// Nothing to hand back yet. A still-proposed action has produced no output, and a
    /// resume that invented one would be the same failure wearing a different hat.
    #[test]
    fn an_action_still_waiting_has_no_output_to_hand_back() {
        let engine = resume_engine("still_proposed");
        let id = engine
            .db()
            .log_action(
                "search_web",
                &serde_json::json!({"query": "x"}),
                false,
                llm::ActionStatus::Proposed,
                None,
                Some("sess-1"),
            )
            .unwrap();

        let err = resume_after_action(&engine, id, &mut |_| {}, &mut |_| {}).unwrap_err();
        assert!(err.contains("no output to hand back"), "{err}");
        assert!(resume_after_action(&engine, 9999, &mut |_| {}, &mut |_| {}).is_err());
    }

    #[test]
    fn approved_command_parser_rejects_shell_composition_and_preserves_quoted_args() {
        assert_eq!(
            split_approved_command("cargo test --package 'aether one'").unwrap(),
            ["cargo", "test", "--package", "aether one"]
        );
        assert!(split_approved_command("cargo test; rm -rf /").is_err());
        assert!(split_approved_command("gh pr create $(touch /tmp/x)").is_err());
        assert!(split_approved_command("cargo test 'unfinished").is_err());
    }

    /// `cd my-html-project` came back as "bwrap: execvp cd: No such file or directory".
    #[test]
    fn a_shell_word_is_refused_in_words_before_the_sandbox() {
        let refusal = shell_builtin_refusal("cd").unwrap();
        assert!(refusal.contains("To terminal"), "{refusal}");
        assert!(shell_builtin_refusal("export").is_some());
        assert!(shell_builtin_refusal("cargo").is_none());
        assert!(shell_builtin_refusal("mkdir").is_none());
    }

    #[test]
    fn a_project_name_is_one_plain_name_not_a_path() {
        assert_eq!(
            valid_project_name(" my-html-project "),
            Ok("my-html-project")
        );
        assert!(valid_project_name("site 2").is_ok());
        assert!(valid_project_name("../escape").is_err());
        assert!(valid_project_name("a/b").is_err());
        assert!(valid_project_name(".hidden").is_err());
        assert!(valid_project_name("").is_err());
        assert!(valid_project_name("x;rm").is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn the_terminal_line_runs_in_the_project_folder() {
        let root = std::path::Path::new("/home/someone/Projects/site");
        assert_eq!(
            terminal_line_in(root, "cd my-html-project").as_deref(),
            Some("cd '/home/someone/Projects/site' && cd my-html-project")
        );
        // A path the quotes cannot carry is not typed at all: without the change of folder
        // the command would run in the home folder.
        let odd = std::path::Path::new("/home/someone/it's here");
        assert_eq!(terminal_line_in(odd, "ls"), None);
    }

    fn lines(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    /// The operator's plan from 2026-12-12: the cd moves the step after it, before the
    /// mkdir has run as well as after.
    #[test]
    fn a_cd_carries_to_the_lines_after_it() {
        let root = std::path::Path::new("/home/someone/Projects");
        let plan = lines(&["mkdir my-html-project", "cd my-html-project"]);
        assert_eq!(
            carried_folder(root, &plan),
            Ok(PathBuf::from("my-html-project"))
        );
        // Nothing above the first line, and nothing above the cd itself.
        assert_eq!(carried_folder(root, &[]), Ok(PathBuf::new()));
        assert_eq!(carried_folder(root, &plan[..1]), Ok(PathBuf::new()));
        // Quoted names, dots, a way back up and several cds in a row.
        let plan = lines(&["cd \"my site\"", "cd ./src", "cd ..", "cd assets/img"]);
        assert_eq!(
            carried_folder(root, &plan),
            Ok(PathBuf::from("my site/assets/img"))
        );
        // pushd and popd as a shell keeps them.
        let plan = lines(&["pushd site", "pushd css", "popd"]);
        assert_eq!(carried_folder(root, &plan), Ok(PathBuf::from("site")));
        // An absolute path inside the project folder is the same folder.
        let plan = lines(&["cd /home/someone/Projects/site/src"]);
        assert_eq!(carried_folder(root, &plan), Ok(PathBuf::from("site/src")));
    }

    #[test]
    fn a_cd_out_of_the_project_folder_stops_the_lines_after_it() {
        let root = std::path::Path::new("/home/someone/Projects/site");
        for line in [
            "cd ..",
            "cd ../other",
            "cd sub/../..",
            "cd /etc",
            "cd",
            "cd ~",
            "cd -",
            "cd -P sub",
            "cd a b",
            "cd $HOME",
            "cd *",
            "cd sub && ls",
            "popd",
        ] {
            let refused = carried_folder(root, &lines(&[line]));
            let why = refused.expect_err(line);
            assert!(why.contains(line), "{line}: {why}");
        }
        // Back up to the project folder itself is fine; past it is not.
        assert_eq!(
            carried_folder(root, &lines(&["cd sub", "cd .."])),
            Ok(PathBuf::new())
        );
        // A made-up plan longer than any answer is refused rather than walked.
        let long: Vec<String> = (0..=MAX_BEFORE).map(|_| "ls".to_string()).collect();
        assert!(carried_folder(root, &long).is_err());
    }

    #[test]
    fn lines_that_are_not_a_change_of_folder_carry_nothing() {
        let root = std::path::Path::new("/home/someone/Projects");
        let plan = lines(&["mkdir cdrom", "echo cd elsewhere", "cdk deploy", "ls"]);
        assert_eq!(carried_folder(root, &plan), Ok(PathBuf::new()));
    }

    #[cfg(not(windows))]
    #[test]
    fn the_terminal_line_types_the_carried_folder() {
        let root = std::path::Path::new("/home/someone/Projects");
        let folder = root.join(carried_folder(root, &lines(&["cd my-html-project"])).unwrap());
        assert_eq!(
            terminal_line_in(&folder, "xdg-open index.html").as_deref(),
            Some("cd '/home/someone/Projects/my-html-project' && xdg-open index.html")
        );
    }

    #[test]
    fn a_desktop_opener_is_for_the_terminal_only() {
        let words = |line: &str| split_approved_command(line).unwrap();
        let refusal = desktop_opener_refusal(&words("xdg-open index.html")).unwrap();
        assert!(refusal.contains("To terminal"), "{refusal}");
        assert!(desktop_opener_refusal(&words("gio open index.html")).is_some());
        assert!(desktop_opener_refusal(&words("firefox index.html")).is_some());
        assert!(desktop_opener_refusal(&words("gio list .")).is_none());
        assert!(desktop_opener_refusal(&words("python3 -m http.server")).is_none());
        assert!(desktop_opener_refusal(&words("mkdir site")).is_none());
    }

    /// From the 2026-12-25 transcript: the model's plan ended in `nano game.js`, the
    /// operator pressed Run with Aurora1, and a boxed editor with no keyboard is a wait
    /// until the timeout. The decision under test is not that it is refused -- it is which
    /// sentence follows, because "ask Aurora1 instead" is advice you cannot take with Edit
    /// off, and offering it there is the fault one row lower that #395 also fixes.
    #[test]
    fn an_editor_is_refused_and_the_way_out_depends_on_the_edit_grant() {
        let words = |line: &str| split_approved_command(line).unwrap();
        let home = std::env::temp_dir().join(format!("aether1_editor_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let db = crate::llm::MemoryDb::open(home.join("db.sqlite")).unwrap();

        crate::code_perms::set(&db, crate::code_perms::Grant::Edit, false).unwrap();
        let off = interactive_editor_refusal(&db, &words("nano game.js")).unwrap();
        assert!(off.contains("Let it change files"), "{off}");

        crate::code_perms::set(&db, crate::code_perms::Grant::Edit, true).unwrap();
        let on = interactive_editor_refusal(&db, &words("nano game.js")).unwrap();
        assert!(on.contains("Edit is on"), "{on}");
        assert!(on.contains("game.js"), "{on}");

        assert!(interactive_editor_refusal(&db, &words("vim src/main.rs")).is_some());
        // Not every program with an editor's reputation: these are builds and tests, which
        // are the whole point of the button.
        assert!(interactive_editor_refusal(&db, &words("cargo test")).is_none());
        assert!(interactive_editor_refusal(&db, &words("node index.js")).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_file_the_step_opens_that_is_not_there_is_named() {
        let dir = std::env::temp_dir().join(format!("aether1_missing_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("style.css"), "body{}").unwrap();
        let dir = Scratch(dir);
        let words = |line: &str| split_approved_command(line).unwrap();
        assert_eq!(
            missing_inputs(dir.path(), &words("xdg-open index.html")),
            vec!["index.html".to_string()]
        );
        assert!(missing_inputs(dir.path(), &words("cat style.css")).is_empty());
        assert_eq!(
            missing_inputs(dir.path(), &words("gio open page.html")),
            vec!["page.html".to_string()]
        );
        // A module, a URL, an option and a program that makes its argument say nothing.
        assert!(missing_inputs(dir.path(), &words("python3 -m http.server 8000")).is_empty());
        assert!(missing_inputs(dir.path(), &words("xdg-open https://example.com")).is_empty());
        assert!(missing_inputs(dir.path(), &words("mkdir new.d")).is_empty());
        // A folder that is not there yet says nothing: the steps above have not run.
        assert!(
            missing_inputs(&dir.path().join("later"), &words("xdg-open index.html")).is_empty()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_carried_folder_that_links_out_of_the_project_is_refused() {
        let base = std::env::temp_dir().join(format!("aether1_link_{}", std::process::id()));
        let root = base.join("project");
        let elsewhere = base.join("elsewhere");
        std::fs::create_dir_all(root.join("inside")).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("out")).unwrap();
        let base = Scratch(base);
        let root = root.canonicalize().unwrap();
        assert!(leaves_through_a_link(&root, &root.join("inside")).is_none());
        assert!(leaves_through_a_link(&root, &root.join("not-yet")).is_none());
        let why = leaves_through_a_link(&root, &root.join("out")).unwrap();
        assert!(why.contains("outside the project folder"), "{why}");
        drop(base);
    }

    /// A folder that goes when the test ends.
    struct Scratch(PathBuf);
    impl Scratch {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn approved_git_push_refuses_arbitrary_refspecs_and_too_many_targets() {
        assert!(code_approved_git_push_args_valid(&[
            "origin".into(),
            "main".into()
        ]));
        assert!(code_approved_git_push_args_valid(&[
            "--set-upstream".into(),
            "origin".into(),
            "main".into()
        ]));
        assert!(!code_approved_git_push_args_valid(&[
            "--force".into(),
            "origin".into(),
            "main".into()
        ]));
        assert!(!code_approved_git_push_args_valid(&[
            "origin".into(),
            "main:other".into()
        ]));
        assert!(!code_approved_git_push_args_valid(&[
            "origin".into(),
            "main".into(),
            "other".into()
        ]));
    }

    /// The Settings panel rewrites its own help text from this field -- which folders the
    /// companion may read, which programs it is worth naming -- so that the page describes
    /// the machine Aether1 is running on rather than the one whose browser is pointed at
    /// it. See applyOsWording() in frontend/js/app.js. Losing the field here does not break
    /// the page, it makes it quietly vague, which is the kind of regression nothing else
    /// would catch.
    #[test]
    fn the_settings_response_says_which_machine_this_is() {
        let path = std::env::temp_dir().join(format!(
            "aether1_settings_os_test_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let db = llm::MemoryDb::open(&path).expect("temp db should open");
        let engine = LlmEngine::new(db);

        let response = get_settings(&engine);

        let os = response["os"].as_str().expect("os should be a string");
        assert!(
            ["windows", "mac", "linux"].contains(&os),
            "unexpected os {os:?}"
        );
        // Beside the settings, not inside them: a fact about the machine is not something
        // the operator can save.
        assert!(response["settings"]["os"].is_null());

        let _ = std::fs::remove_file(&path);
    }

    /// The Settings page shows a dropdown of levels and the one in force. Both come from
    /// here, so that the page and `aether1 code level` describe them in the same words --
    /// and so that a page told there is no project folder says so rather than offering a
    /// choice that has nowhere to be written.
    #[test]
    fn the_settings_response_carries_the_levels_and_this_projects_answer() {
        let dir = std::env::temp_dir().join(format!(
            "aether1_settings_level_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("project")).expect("temp project");
        let db = llm::MemoryDb::open(dir.join("memory.db")).expect("temp db should open");
        let engine = LlmEngine::new(db);

        // No project folder nominated yet: the four levels are still described, and the
        // answer is null rather than a default nobody chose.
        let response = get_settings(&engine);
        let levels = response["levels"]
            .as_array()
            .expect("levels should be a list");
        assert_eq!(levels.len(), crate::code_policy::ALL.len());
        assert!(levels
            .iter()
            .any(|level| level["key"] == "developer" && level["title"] == "Developer"));
        assert!(response["autonomy"]["level"].is_null());

        let root = dir.join("project").canonicalize().expect("project root");
        engine
            .db()
            .set_setting(
                crate::code_workspace::ROOT_SETTING,
                &serde_json::json!(root.to_string_lossy()),
            )
            .expect("workspace root should save");

        assert_eq!(get_settings(&engine)["autonomy"]["level"], "developer");
        code_set_level(&engine, "agent").expect("agent is a level");
        let response = get_settings(&engine);
        assert_eq!(response["autonomy"]["level"], "agent");
        // And the switches it stands for really moved, which is the only reason the level
        // is worth recording.
        assert!(response["settings"][crate::code_sandbox::NETWORK_SETTING] == true);

        // A level nobody defined is refused by name, not rounded to the nearest one.
        let refused = code_set_level(&engine, "yolo").expect_err("yolo is not a level");
        assert!(refused.contains("unrestricted"), "unhelpful: {refused}");
        assert_eq!(get_settings(&engine)["autonomy"]["level"], "agent");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_conversation_id_is_refused_rather_than_repaired() {
        // The whole point: none of these come back as a *different* valid id, because a
        // sanitiser would quietly hand the caller somebody else's transcript.
        assert!(valid_session_id(Some("../../etc/passwd".into())).is_err());
        assert!(valid_session_id(Some("c1'; DROP TABLE messages--".into())).is_err());
        assert!(valid_session_id(Some("c 1".into())).is_err());
        assert!(valid_session_id(Some("x".repeat(65))).is_err());

        assert_eq!(valid_session_id(None).unwrap(), "default");
        assert_eq!(
            valid_session_id(Some("   ".into())).unwrap(),
            "default",
            "an empty id means the caller didn't say, not that they said nothing"
        );
        assert_eq!(valid_session_id(Some("c1a-b_2".into())).unwrap(), "c1a-b_2");
    }

    #[test]
    fn minted_ids_are_distinct_and_pass_their_own_gate() {
        let a = new_session();
        let b = new_session();
        assert_ne!(a, b, "two conversations asked for are two conversations");
        assert_eq!(valid_session_id(Some(a.clone())).unwrap(), a);
        assert!(a.starts_with('c'), "never empty, even at the epoch");
    }

    /* ---------------- Chat open on a piece of work ----------------------------------
     *
     * Step one of the shared workspace. The property under test in each case is where the
     * words land, because that is the one thing a wrong answer here cannot be taken back:
     * a turn written into the wrong transcript has been written.
     */

    /// A real companion turn, aimed at a piece of work, against a scripted model.
    ///
    /// Through `generate_response_streamed_with_media` and not around it: the thing being
    /// tested is which session the turn is stored under, and that is decided inside it.
    fn turn_into_work(
        engine: &LlmEngine,
        task: Option<&str>,
        prompt: &str,
    ) -> Result<Value, String> {
        let (endpoint, _asked) =
            crate::scripted_model::serving(vec![crate::scripted_model::said("Because of line 9.")]);
        engine
            .db()
            .set_setting("llm_provider", &serde_json::json!("ollama"))
            .unwrap();
        engine
            .db()
            .set_setting("llm_endpoint", &serde_json::json!(endpoint))
            .unwrap();
        engine
            .db()
            .set_setting("llm_model", &serde_json::json!("scripted"))
            .unwrap();
        generate_response_streamed_with_media(
            engine,
            prompt.to_string(),
            Some("default".to_string()),
            task.map(str::to_string),
            &[],
            &mut |_| {},
            &mut |_| {},
            &mut |_| {},
        )
    }

    /// The whole point of the step: something said in Chat about a piece of work is in that
    /// work's transcript, tagged as said in Chat, so a Code follow-up can see it -- and is
    /// *not* in the companion's own conversation, where it would be the same words twice.
    #[test]
    fn a_chat_turn_in_a_piece_of_work_is_in_codes_history() {
        let engine = resume_engine("work_chat_turn");
        let task = crate::code_tasks::create(engine.db(), "the red build").expect("a task");

        let result =
            turn_into_work(&engine, Some(&task.id), "why is the build red").expect("a turn");
        assert_eq!(
            result["work"]["id"].as_str(),
            Some(task.id.as_str()),
            "the reply says which piece of work it went into"
        );

        let history = code_chat_history(&engine, Some(&task.id)).expect("the task's transcript");
        let asked = history
            .iter()
            .find(|row| row["text"].as_str() == Some("why is the build red"))
            .expect("the question is in the piece of work");
        assert_eq!(asked["mode"].as_str(), Some("chat"));
        assert!(
            history
                .iter()
                .any(|row| row["mode"].as_str() == Some("chat")
                    && row["sender"].as_str() != Some("user")),
            "and so is the answer, marked the same way: {history:?}"
        );

        assert!(
            engine.db().get_messages("default", 50).unwrap().is_empty(),
            "and none of it is in the conversation the window was otherwise in"
        );
    }

    /// A Code turn in the same piece of work sees what Chat said. The history window is the
    /// session's, so this is really a test that nothing filters the other mode back out --
    /// which is exactly what a later "only my own turns" tidy-up would do.
    #[test]
    fn a_code_follow_up_sees_what_chat_said() {
        let engine = resume_engine("work_code_sees_chat");
        let task = crate::code_tasks::create(engine.db(), "the red build").expect("a task");
        turn_into_work(&engine, Some(&task.id), "why is the build red").expect("a turn");

        let history = engine
            .db()
            .get_messages(&task.session(), 50)
            .expect("the window the coding model is handed");
        assert!(
            history
                .iter()
                .any(|m| m.text == "why is the build red" && m.mode.as_deref() == Some("chat")),
            "the Chat turn is in the window Code reads: {history:?}"
        );
    }

    /// **A task started before any of this existed reads as Code, not as nothing.**
    ///
    /// Caught by review. Every transcript already on disk is untagged, and the chat window
    /// signs an untagged turn with the companion's name -- so without this, opening an old
    /// piece of work in Chat showed its coding replies as the companion's words. It is not
    /// a guess: until Chat could be pointed at a task, the coding panel was the only thing
    /// that could write into one.
    #[test]
    fn a_task_from_before_this_existed_reads_as_code() {
        let engine = resume_engine("work_legacy_rows");
        let task = crate::code_tasks::create(engine.db(), "yesterday's work").expect("a task");
        // Written the way every row in every existing task was written: no metadata.
        engine
            .db()
            .add_message(&task.session(), "user", "why is the build red")
            .unwrap();
        engine
            .db()
            .add_message(&task.session(), "agent", "line 9")
            .unwrap();

        let history = code_chat_history(&engine, Some(&task.id)).expect("the transcript");
        assert!(
            history
                .iter()
                .all(|row| row["mode"].as_str() == Some("code")),
            "{history:?}"
        );
        // And the honest answer is still what the store holds, for every other reader.
        assert!(engine
            .db()
            .get_messages(&task.session(), 50)
            .unwrap()
            .iter()
            .all(|m| m.mode.is_none()));
    }

    /// An id that names no task is refused in words, the way `code_tasks::resolve` refuses
    /// one. Falling back to the task in focus is the failure worth naming: the words would
    /// land somewhere, and the panel showing them is not the panel they went to.
    #[test]
    fn a_piece_of_work_that_is_not_there_is_refused() {
        let engine = resume_engine("work_unknown_id");
        let why = chat_task(&engine, Some("t-nothing")).expect_err("refused");
        assert!(why.contains("no task called"), "{why}");
        // And nothing was written on the way to the refusal.
        assert!(engine.db().list_sessions_in(None, 50).unwrap().is_empty());
    }

    /// Saying nothing is an ordinary conversation, which is what every caller that has
    /// never heard of a piece of work sends.
    #[test]
    fn saying_no_piece_of_work_is_an_ordinary_conversation() {
        let engine = resume_engine("work_none");
        assert!(chat_task(&engine, None).unwrap().is_none());
        assert!(chat_task(&engine, Some("")).unwrap().is_none());
        assert!(chat_task(&engine, Some("   ")).unwrap().is_none());
    }

    /// **A child's and a teen's window never see the switch, and could not use it if they
    /// did.** A piece of work has no space of its own -- one settings row, and a transcript
    /// key derived from the task id with no member prefix in it -- so a member's turn into
    /// one would be written into the owner's transcript and would read the owner's words
    /// back. Refused for every space that is not the owner's, which is a stronger rule than
    /// "not children" and the only one that holds: the list itself is the owner's.
    #[test]
    fn nobody_but_the_owner_can_put_chat_into_a_piece_of_work() {
        let engine = resume_engine("work_spaces");
        let task = crate::code_tasks::create(engine.db(), "the red build").expect("a task");

        for space in [
            crate::spaces::Space::Member("m1f".to_string()),
            crate::spaces::Space::Household,
        ] {
            let _speaking = crate::spaces::Speaking::begin(space.clone(), engine.db());
            let why = chat_task(&engine, Some(&task.id)).expect_err("refused");
            assert!(
                why.contains("runs this machine"),
                "{space:?} is told whose it is: {why}"
            );
        }

        // The owner's own window, for contrast: the same id, accepted.
        assert_eq!(
            chat_task(&engine, Some(&task.id)).unwrap().map(|t| t.id),
            Some(task.id)
        );
    }
}

#[cfg(test)]
mod provider_account_tests {
    use super::*;

    fn engine(name: &str) -> LlmEngine {
        // Every test in here writes a key, and a key that reached a developer's own login
        // keychain would outlive the test and the temporary database with it.
        crate::secrets::use_settings_table_only();
        let path =
            std::env::temp_dir().join(format!("aether1_accounts_{name}_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        LlmEngine::new(llm::MemoryDb::open(path).unwrap())
    }

    /// What the whole change is for. The form sends one provider, one address, one model
    /// and one key, so two providers configured one after the other used to be one
    /// provider configured twice: the second Save overwrote the first's key, and switching
    /// back produced a 401 about a key that had been correct an hour earlier.
    #[test]
    fn configuring_a_second_provider_does_not_disturb_the_first() {
        let engine = engine("two_providers");
        save_settings(
            &engine,
            serde_json::json!({
                "llm_provider": "openai",
                "llm_model": "gpt-4o-mini",
                "llm_api_key": "sk-openai",
            }),
        )
        .unwrap();
        save_settings(
            &engine,
            serde_json::json!({
                "llm_provider": "anthropic",
                "llm_model": "claude-opus-5",
                "llm_api_key": "sk-anthropic",
            }),
        )
        .unwrap();

        assert_eq!(
            llm::api_key_for(engine.db(), llm::Provider::OpenAi),
            "sk-openai",
            "configuring Anthropic took OpenAI's key with it"
        );
        assert_eq!(
            llm::api_key_for(engine.db(), llm::Provider::Anthropic),
            "sk-anthropic"
        );
        assert_eq!(
            llm::remembered_model(engine.db(), llm::Provider::OpenAi),
            "gpt-4o-mini",
            "OpenAI should still be remembered as the model it was set to"
        );
    }

    /// The address half of the same fault: somebody with Ollama on this machine and a
    /// server on another had one box between them.
    #[test]
    fn each_local_server_remembers_its_own_address() {
        let engine = engine("addresses");
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "ollama", "llm_endpoint": "http://localhost:11434"}),
        )
        .unwrap();
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "lmstudio", "llm_endpoint": "http://192.168.1.9:1234/v1"}),
        )
        .unwrap();

        assert_eq!(
            llm::remembered_endpoint(engine.db(), llm::Provider::Ollama),
            "http://localhost:11434"
        );
        assert_eq!(
            llm::remembered_endpoint(engine.db(), llm::Provider::LmStudio),
            "http://192.168.1.9:1234/v1"
        );
    }

    /// A key is not sent back to the page. It was, in plain text, on every settings read
    /// -- including every one made over the LAN transport.
    #[test]
    fn the_page_is_told_a_key_exists_and_not_what_it_is() {
        let engine = engine("redaction");
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "groq", "llm_api_key": "sk-groq-secret"}),
        )
        .unwrap();

        let shown = get_settings(&engine);
        let text = shown.to_string();
        assert!(
            !text.contains("sk-groq-secret"),
            "the settings reply still carries the key itself: {text}"
        );
        assert_eq!(
            shown["settings"][llm::SHARED_KEY_SETTING],
            serde_json::json!(crate::secrets::SAVED),
            "the key box should show that there is a key"
        );
    }

    /// A secret that is not a provider key is a secret too. Driven first at `7f9f8b4`
    /// against the real binary: `GET /api/settings` answered with `vault_seal_key` in full
    /// -- the key the vault's tamper ledger is sealed under -- because the reader hid what
    /// looked like a provider key rather than what `secrets` had filed.
    #[test]
    fn a_secret_stored_under_any_other_name_is_not_sent_back_either() {
        let engine = engine("seal_key_redaction");
        // The fallback store is the case that leaked: a machine with no credential store
        // keeps the key in a settings row, which is what the reader answers from.
        crate::secrets::use_settings_table_only();
        assert_eq!(
            crate::secrets::store(
                engine.db(),
                crate::vault::seal::KEY_NAME,
                "4529ed73898d17ab779e59aec0ec98c9e797216ba4050fc3f340e174809569f1",
            ),
            crate::secrets::Storage::Settings,
            "the case this is about is the settings-row fallback"
        );

        let shown = get_settings(&engine);
        let text = shown.to_string();
        assert!(
            !text.contains("4529ed73898d17ab"),
            "the settings reply still carries the vault seal key: {text}"
        );
    }

    /// And the other half of that: the sentinel the page was given comes home on the next
    /// Save, and must not be stored as if it were a key.
    #[test]
    fn saving_without_touching_the_key_box_keeps_the_key() {
        let engine = engine("sentinel");
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "openai", "llm_api_key": "sk-kept"}),
        )
        .unwrap();
        save_settings(
            &engine,
            serde_json::json!({
                "llm_provider": "openai",
                "llm_model": "gpt-4o",
                "llm_api_key": crate::secrets::SAVED,
            }),
        )
        .unwrap();

        assert_eq!(
            llm::api_key_for(engine.db(), llm::Provider::OpenAi),
            "sk-kept"
        );
    }

    /// An empty box is not the sentinel, and does mean empty: clearing the box is how a
    /// key is taken off the machine from the form.
    #[test]
    fn clearing_the_key_box_removes_the_key() {
        let engine = engine("cleared");
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "openai", "llm_api_key": "sk-gone"}),
        )
        .unwrap();
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "openai", "llm_api_key": ""}),
        )
        .unwrap();

        assert_eq!(llm::api_key_for(engine.db(), llm::Provider::OpenAi), "");
    }

    /// An install that predates the split has its key in the shared slot, and must not be
    /// asked to type it in again. It also must not keep answering for providers that were
    /// never given one -- so the first Save moves it and empties the slot.
    #[test]
    fn an_older_installs_shared_key_is_adopted_and_then_filed() {
        let engine = engine("upgrade");
        engine
            .db()
            .set_setting(
                llm::SHARED_KEY_SETTING,
                &serde_json::json!("sk-from-last-year"),
            )
            .unwrap();
        assert_eq!(
            llm::api_key_for(engine.db(), llm::Provider::OpenAi),
            "sk-from-last-year",
            "an upgrade should not lose the key that was already working"
        );

        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "openai", "llm_api_key": "sk-typed-today"}),
        )
        .unwrap();
        assert_eq!(
            llm::api_key_for(engine.db(), llm::Provider::Groq),
            "",
            "the shared slot should stop answering for a provider that has no key"
        );
        assert_eq!(
            llm::api_key_for(engine.db(), llm::Provider::OpenAi),
            "sk-typed-today"
        );
    }

    /// The roster above the form: which providers are set up, and which one is answering.
    #[test]
    fn the_roster_says_what_is_saved_for_each_provider() {
        let engine = engine("roster");
        save_settings(
            &engine,
            serde_json::json!({"llm_provider": "openai", "llm_api_key": "sk-roster", "llm_model": "gpt-4o-mini"}),
        )
        .unwrap();

        let roster = provider_accounts(&engine);
        let accounts = roster["accounts"].as_array().unwrap();
        let openai = accounts
            .iter()
            .find(|a| a["provider"] == "openai")
            .expect("OpenAI should be in the roster");
        assert_eq!(openai["has_key"], serde_json::json!(true));
        assert_eq!(openai["active"], serde_json::json!(true));
        assert_eq!(openai["model"], serde_json::json!("gpt-4o-mini"));

        let anthropic = accounts
            .iter()
            .find(|a| a["provider"] == "anthropic")
            .expect("Anthropic should be in the roster");
        assert_eq!(
            anthropic["configured"],
            serde_json::json!(false),
            "a provider that has never been given a key is not set up"
        );
        assert!(
            !roster.to_string().contains("sk-roster"),
            "the roster must not carry a key"
        );
    }

    /// Forget means forget: the key, the address and the model, not a greyed-out row.
    #[test]
    fn forgetting_a_provider_takes_everything_it_had() {
        let engine = engine("forget");
        save_settings(
            &engine,
            serde_json::json!({
                "llm_provider": "gemini",
                "llm_api_key": "sk-gemini",
                "llm_model": "gemini-2.0-flash",
                "llm_endpoint": "https://example.invalid",
            }),
        )
        .unwrap();

        let roster = forget_provider_account(&engine, "gemini").unwrap();
        assert_eq!(llm::api_key_for(engine.db(), llm::Provider::Gemini), "");
        let gemini = roster["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["provider"] == "gemini")
            .unwrap()
            .clone();
        assert_eq!(gemini["has_key"], serde_json::json!(false));
        assert_eq!(gemini["configured"], serde_json::json!(false));
        assert_eq!(
            engine.db().get_setting_string("llm_model_gemini", ""),
            "",
            "the model it was set to should be gone too"
        );
    }

    /// Offline is not a provider with an account, and a request to forget one is a bug in
    /// the caller rather than something to do quietly.
    #[test]
    fn there_is_no_account_to_forget_for_offline() {
        let engine = engine("offline");
        assert!(forget_provider_account(&engine, "offline").is_err());
    }

    /// The first profile of a sequential run has nothing to be handed, and its prompt must
    /// not grow an empty heading saying so.
    #[test]
    fn the_first_profile_gets_its_prompt_unchanged() {
        assert_eq!(
            with_handoff("Operator task:\nReview this", ""),
            "Operator task:\nReview this"
        );
    }

    /// The fault this fixes: every sequential prompt was built before any profile had
    /// answered, so the hand-off was always empty and never reached the model, while the
    /// picker said "Sequential hand-off".
    #[test]
    fn a_later_profile_is_handed_what_the_earlier_ones_said() {
        let handoff = "\n\nCode Reviewer (qwen2.5-coder:7b):\nadd() subtracts.";
        let prompt = with_handoff("Operator task:\nReview this", handoff);
        assert!(
            prompt.contains("Handoff from earlier selected profiles"),
            "the heading has to be there or the text below it reads as the operator: {prompt}"
        );
        assert!(prompt.contains("Code Reviewer (qwen2.5-coder:7b):"));
        assert!(prompt.contains("add() subtracts."));
        assert!(
            prompt.starts_with("Operator task:\nReview this"),
            "the profile's own prompt still comes first: {prompt}"
        );
        // `handoff` carries its own blank line, so the heading must not add a second.
        assert!(!prompt.contains("repository):\n\n\n"), "{prompt}");
    }
}

// ---------------------------------------------------------------------------------------
// Child and teen accounts (`members::AgeGroup`, `moderation`). Shared by the window's
// commands and the HTTP routes, so the two cannot drift. Every caller of these checks that
// the person asking is the owner first; none of them asks that itself, because the window
// has no caller to ask about.
// ---------------------------------------------------------------------------------------

/// The household, each member with their age group.
pub fn household(engine: &LlmEngine) -> Result<Value, String> {
    let db = engine.db();
    let members = db.members().map_err(|e| e.to_string())?;
    let groups = db.age_groups().map_err(|e| e.to_string())?;
    let sharing = db.members_sharing_aurora().map_err(|e| e.to_string())?;
    Ok(Value::Array(
        members
            .into_iter()
            .map(|member| {
                let group = groups.get(&member.id).copied().unwrap_or_default();
                let mut row = serde_json::json!(member);
                row["age_group"] = serde_json::json!(group);
                row["shares_aurora"] =
                    serde_json::json!(sharing.get(&member.id).copied().unwrap_or(false));
                row
            })
            .collect(),
    ))
}

/// Says whether somebody shares the household's companion rather than having one of their
/// own.
///
/// The owner's call, like the rest of who-lives-here: switching somebody to the shared
/// companion means what she has settled about herself is read and written by everybody who
/// shares her, and that is a decision about the house rather than about one person's
/// settings.
///
/// The owner's own row is *not* refused, unlike `set_age_group`'s. A household that wants
/// one companion for everybody wants the person who runs it in it too, and there is nothing
/// about a shared note of settled preferences that the owner needs protecting from.
///
/// Turning sharing on does not merge what is already there: each person's note keeps the
/// lines it has, and what she settles from now on goes to all of them. Merging two notes is
/// a judgement about which line is right, and that is the operator's to make in their own
/// editor.
pub fn set_shares_aurora(engine: &LlmEngine, id: &str, shares: bool) -> Result<(), String> {
    let db = engine.db();
    db.member(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "There is nobody in the household with that id.".to_string())?;
    db.set_member_shares_aurora(id, shares)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Sets how old a member is.
///
/// A child or a teen cannot also be an admin -- an admin approves what the companion asks
/// and can turn the sandbox off -- so marking an admin as one is refused with the step that
/// comes first, rather than quietly taking their rung away.
pub fn set_age_group(
    engine: &LlmEngine,
    id: &str,
    group: crate::members::AgeGroup,
) -> Result<(), String> {
    let db = engine.db();
    let member = db
        .member(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "There is nobody in the household with that id.".to_string())?;
    if id == crate::members::OWNER_ID {
        return Err("The owner is the adult in charge here, so their age can't be set.".into());
    }
    if group.is_checked() && member.authority != crate::members::Authority::Member {
        return Err(format!(
            "{} is an admin. Make them a member first, then mark them as a child or a teen.",
            member.name
        ));
    }
    db.set_age_group(id, group).map_err(|e| e.to_string())?;
    Ok(())
}

/// Refuses raising a child or a teen above a member. Called by both doors that change a
/// member's authority, before they change it.
pub fn may_take_authority(
    engine: &LlmEngine,
    id: &str,
    authority: crate::members::Authority,
) -> Result<(), String> {
    if authority != crate::members::Authority::Member && engine.db().age_group(id).is_checked() {
        return Err("A child or a teen can't be an admin. Set them to adult first.".to_string());
    }
    Ok(())
}

/// The house rules and whether anything can check against them right now.
pub fn house_rules(engine: &LlmEngine) -> Value {
    crate::moderation::status(engine)
}

/// Saves the house rules and answers with the list as saved.
pub fn save_house_rules(engine: &LlmEngine, rules: Vec<String>) -> Result<Value, String> {
    crate::moderation::set_house_rules(engine.db(), &rules).map(|rules| serde_json::json!(rules))
}

/// The flags the owner has not dismissed, each with the member's name.
pub fn household_flags(engine: &LlmEngine) -> Result<Value, String> {
    let db = engine.db();
    let flags = db.open_flags(200).map_err(|e| e.to_string())?;
    Ok(Value::Array(
        flags
            .into_iter()
            .map(|flag| {
                let name = crate::spaces::Space::Member(flag.member_id.clone()).describe(db);
                let mut row = serde_json::json!(flag);
                row["name"] = serde_json::json!(name);
                row
            })
            .collect(),
    ))
}

/// Dismisses one flag.
pub fn dismiss_flag(engine: &LlmEngine, id: i64) -> Result<(), String> {
    match engine.db().dismiss_flag(id).map_err(|e| e.to_string())? {
        true => Ok(()),
        false => Err("There is no flag with that id.".to_string()),
    }
}

/// A child's conversations, for the owner.
pub fn child_sessions(engine: &LlmEngine, id: &str) -> Result<Vec<llm::SessionSummary>, String> {
    let _speaking = crate::spaces::Speaking::for_child(engine.db(), id)?;
    list_sessions(engine)
}

/// One of a child's conversations, for the owner.
pub fn child_messages(
    engine: &LlmEngine,
    id: &str,
    session_id: Option<String>,
) -> Result<Vec<llm::Message>, String> {
    let _speaking = crate::spaces::Speaking::for_child(engine.db(), id)?;
    get_messages(engine, None, session_id)
}

/// A child's notes, for the owner.
pub fn child_notes(
    engine: &LlmEngine,
    id: &str,
) -> Result<Vec<crate::vault::reader::NoteSummary>, String> {
    let _speaking = crate::spaces::Speaking::for_child(engine.db(), id)?;
    Ok(vault_notes(engine))
}

/// One of a child's notes, for the owner.
pub fn child_note(
    engine: &LlmEngine,
    id: &str,
    name: &str,
) -> Result<crate::vault::reader::NoteView, String> {
    let _speaking = crate::spaces::Speaking::for_child(engine.db(), id)?;
    vault_note(engine, name)
}

/// What the band for Aurora's browser shows: whether it is open, where, and whether the
/// operator has it.
pub fn browser_status(engine: &LlmEngine) -> crate::browser::Status {
    crate::browser::COMPANION.status(engine.db())
}

/// The operator takes the browser window, or hands it back. While it is theirs, every
/// action Aurora asks for is refused.
pub fn browser_take_over(engine: &LlmEngine, taken: bool) -> crate::browser::Status {
    crate::browser::COMPANION.set_taken_over(taken);
    browser_status(engine)
}

/// Closes Aurora's browser.
pub fn browser_stop(engine: &LlmEngine) -> crate::browser::Status {
    crate::browser::COMPANION.stop();
    browser_status(engine)
}

/// Puts a site on the list Aurora may use without asking, or takes it off.
pub fn browser_allow_site(
    engine: &LlmEngine,
    site: &str,
    allowed: bool,
) -> Result<crate::browser::Status, String> {
    crate::browser::set_site_allowed(engine.db(), site, allowed)?;
    Ok(browser_status(engine))
}

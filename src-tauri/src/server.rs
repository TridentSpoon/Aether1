// Headless HTTP mode (`aether1 --serve`) -- a plain axum server standing in for the old
// Python FastAPI backend so the browser-based dev flow (start.sh et al.) no longer needs
// Python at all. Serves frontend/ statically and the same REST/WebSocket surface
// frontend/js/app.js's non-Tauri fallback path (IS_TAURI == false) already expects, calling
// into the exact same commands:: functions the native Tauri app's commands use.
//
// The native app is untouched by any of this -- see the `--serve` flag check in main() that
// routes here before tauri::Builder is ever constructed.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    body::Body,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, Path, Query, Request, State,
    },
    http::{header, Method, StatusCode},
    middleware,
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use axum_server::tls_rustls::RustlsConfig;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::broadcast;
use tower_http::services::ServeDir;

use crate::commands;
use crate::discovery;
use crate::llm::{self, LlmEngine};
use crate::members;
use crate::model_scanner;
use crate::project_root;
use crate::serve_auth::{self, AttemptLimiter, ServeAuth, Setup, TicketStore, TICKET_TTL};
use crate::serve_tls;
use crate::vault;

#[derive(Clone)]
struct AppState {
    engine: Arc<LlmEngine>,
    telemetry_tx: broadcast::Sender<Value>,
    /// Woken when a /ws/telemetry client subscribes, so the parked sampling loop starts
    /// feeding it on the next instant rather than after NO_CLIENT_RECHECK.
    telemetry_pulse: Arc<llm::Pulse>,
    /// Whether this server was started with --lan. Carried on the state because
    /// `/api/doctor` reports it: the TLS certificate and the mDNS announcement only exist in
    /// the --lan case, and a check that claimed otherwise would be reporting a fault on a
    /// loopback server for missing things it was never asked to have.
    lan: bool,
}

/// Who made this request, for a handler that needs to know before it acts.
///
/// Two paths lead here and both are deliberate.
///
/// On `--lan`, `require_lan_token` has already identified the device the token belongs to
/// and left a `members::Caller` in the request's extensions; this reads it back.
///
/// On loopback the same middleware runs, with one device behind it: this computer, whose key
/// is the owner's (see `serve_auth::load_local`). So a request there resolves to the owner
/// too, through the gate rather than around it, and a single-operator install behaves
/// exactly as it did before members existed. The desktop shell does not use this server at
/// all -- it calls the engine through `invoke` -- so it sees no change either.
///
/// Note the direction of the failure, because it is the one thing here worth being uneasy
/// about: a missing extension is read as the owner. That is safe only for as long as no
/// route reaches a handler without passing `require_lan_token` -- in either mode now, since
/// loopback has a key to check as well. Today none does: the layer is applied with
/// `route_layer` to the whole `/api` router in one place (see `run`), so a new route is
/// behind it by construction and a route could only escape by being added to a different
/// router. One router deliberately
/// is outside it -- `/api/pair`, which is how a device with no token gets one -- and neither
/// of its two handlers asks for a caller, which is the property to keep.
///
/// There is deliberately no test asserting that, because there is no honest one to write:
/// axum does not let a built `Router` be enumerated, so a test could only re-list the routes
/// by hand and would then pass by agreeing with itself. The protection is the single
/// `route_layer` and this note; if a second `/api` router is ever introduced, resolve the
/// caller there too or this extractor starts calling strangers the owner.
struct CallerOf(members::Caller);

impl axum::extract::FromRequestParts<AppState> for CallerOf {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if let Some(caller) = parts.extensions.get::<members::Caller>() {
            return Ok(CallerOf(caller.clone()));
        }
        Ok(CallerOf(members::Caller::Member(state.engine.db().owner())))
    }
}

/// What the two `--lan` gates share: the token to check against, and the record of who has
/// been getting it wrong. Bundled because `/api/pair` and the middleware both need both --
/// a failed phrase and a failed token are the same attack seen at two doors, and counting
/// them separately would double whatever budget an attacker actually gets.
#[derive(Clone)]
struct LanState {
    auth: Arc<ServeAuth>,
    limiter: Arc<AttemptLimiter>,
    /// The single-use tickets a `/ws/*` handshake is opened with. Alongside the limiter
    /// rather than inside `ServeAuth` because it is the only part of the credential that
    /// never touches disk: it lives and dies with this process.
    tickets: Arc<TicketStore>,
    /// This machine's own certificate fingerprint, which is the salt every bound pairing
    /// proof is made with. Carried on the state because `/api/pair` has to recompute the
    /// proof it expects on each attempt, and the certificate is loaded once at startup.
    fingerprint: Arc<String>,
    /// The engine, for its database alone: the middleware resolves a device to the member
    /// it belongs to, and the member list is a table. Held as the engine rather than a
    /// `MemoryDb` because that is what the caller already has to hand and a second handle
    /// to the same file would be two things to keep in step for no gain.
    engine: Arc<LlmEngine>,
}

/// The port both modes listen on. Named here because it is the one thing start.sh,
/// start.bat, the README and `aether1 doctor` all assume; the Remote & LAN pane probes it
/// to say whether anything is serving, and reads it from here rather than repeating it.
pub const SERVE_PORT: u16 = 8378;

/// The content security policy every page is served under, on both paths.
///
/// Escaping the text that goes into the DOM is the actual defence; this is what makes the
/// next slip in that escaping survivable rather than total. Without it, markup that reaches
/// the page can run a script, and a script in this window reaches every `#[tauri::command]`
/// the program has -- which is the consent model, the network policy and the device list,
/// all of it, from a model name. `docs/SECURITY_AUDIT_S4.md` has the two places that had
/// already happened.
///
/// Why this constant exists rather than only the `csp` field in `tauri.conf.json`: the
/// frontend is served two ways. Tauri's asset protocol applies the configured policy and
/// hashes inline scripts at build time; this HTTP server applies nothing and hashes nothing.
/// A policy on only one of them is a policy on neither in practice, so this sets the same
/// header here, and `the_two_policies_agree` fails the build if the two copies drift.
///
/// Each source is here because something needs it, and nothing else is:
///
/// * `script-src 'self'` and `style-src 'self'` with no inline exception at all -- which is
///   the whole point, and why the five inline `<script>` blocks and the one `<style>` block
///   became files. A hash would have worked in the desktop shell and nowhere else.
/// * `'wasm-unsafe-eval'` in `script-src`, for the soundtrack engine
///   (`frontend/vendor/walzer/`), which is WebAssembly. It is not `'unsafe-eval'` and is not
///   a step towards it: it permits compiling and instantiating a WebAssembly module and
///   nothing else -- no `eval`, no `new Function`, no inline script, no remote script. What
///   it grants someone who has already achieved script execution in this window is speed;
///   the reach they would already have is every `#[tauri::command]` there is.
///
///   Both webviews refuse WebAssembly without it, and -- driven, not assumed -- they refuse
///   it at different steps, which is the part worth knowing. Chromium (so WebView2) refuses
///   `WebAssembly.compile` on the page, loudly, and fires `securitypolicyviolation`.
///   WebKitGTK compiles the module on the page quite happily and refuses only inside the
///   AudioWorklet, where the engine actually runs -- and the page's own violation listener
///   sees nothing at all. So on Linux the half that is easy to test passes and the half that
///   matters fails in silence. `the_policy_allows_webassembly` is here so that taking the
///   token back out fails the build rather than the music.
/// * `asset:` and `asset.localhost` for images and audio, because `convertFileSrc` hands the
///   webview a path under Tauri's own asset protocol, whose shape differs by platform:
///   `asset://localhost/...` on Linux and macOS, `http(s)://asset.localhost/...` on Windows.
///   Both are listed because both platforms are supported.
/// * `ipc:` and `ipc.localhost` in `connect-src`, because `invoke` is a `fetch` to that
///   protocol. Blocking it would not break the app -- Tauri falls back to `postMessage` --
///   but it would make every command take the slow road for no reason.
/// * `localhost:8378` in `connect-src` and `media-src`, because inside the desktop shell the
///   page's origin is `tauri://localhost` while `API_BASE` points at this server. Every
///   request the HUD makes is cross-origin there, which is the one entry a policy written
///   from the textbook would have left out, and it would have broken the whole app.
/// * `blob:` for the clips synthesized speech arrives as, and `data:` for inline images.
/// * `object-src 'none'`, `base-uri 'self'`, `form-action 'none'` and `frame-ancestors
///   'none'` because there are no plugins, no forms and no frames here, so the answer to all
///   four is no rather than something narrower.
///
/// WebSocket connections are covered by `'self'`: in the browser the page and its sockets
/// share an origin, and in the shell they go to the `localhost:8378` entry.
pub const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; \
     script-src 'self' 'wasm-unsafe-eval'; \
     style-src 'self'; \
     img-src 'self' data: blob: asset: http://asset.localhost https://asset.localhost; \
     media-src 'self' blob: asset: http://asset.localhost https://asset.localhost \
     http://localhost:8378; \
     font-src 'self'; \
     connect-src 'self' ipc: http://ipc.localhost https://ipc.localhost \
     http://localhost:8378 ws://localhost:8378; \
     object-src 'none'; \
     base-uri 'self'; \
     form-action 'none'; \
     frame-ancestors 'none'";

/// Puts the policy on every response.
///
/// On every response rather than only on HTML: a browser ignores the header on anything that
/// is not a document, and a rule that has to work out which responses are documents is a rule
/// with a gap in it the day a new route serves one.
async fn with_content_security_policy(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    response
}

/// Origins the desktop shell's own webview reports, which differ by platform.
const SHELL_ORIGINS: [&str; 3] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

/// The `host[:port]` part of an Origin header, or None when it is not `scheme://authority`.
fn origin_authority(origin: &str) -> Option<&str> {
    let (_, rest) = origin.split_once("://")?;
    let authority = rest.split('/').next().unwrap_or(rest);
    (!authority.is_empty()).then_some(authority)
}

/// Whether a Host header names this machine by one of its loopback names.
fn is_loopback_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        // Bracketed IPv6, with or without a port after the bracket.
        match rest.split_once(']') {
            Some((inner, _)) => inner,
            None => return false,
        }
    } else {
        host.rsplit_once(':').map_or(host, |(name, _port)| name)
    };
    name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1" || name == "::1"
}

/// Why a request to the loopback server should be refused as coming from somebody else's
/// page, or None when it is fine.
///
/// Nothing off this machine can reach loopback -- but a web page open in this machine's
/// browser is *on* this machine, and can be made to send requests here. Loopback has its own
/// key now (see `serve_auth::load_local`), which such a page does not have; this check is the
/// layer in front of it, and refuses the page before the key is even looked at. Two things
/// tell such a page from the HUD:
///
/// - **Host.** A page that reaches this port by pointing its own domain at 127.0.0.1 (DNS
///   rebinding) still sends its own name in Host. The HUD is only ever opened by a loopback
///   name.
/// - **Origin.** A browser attaches the calling page's origin to every cross-origin request,
///   every POST and every WebSocket upgrade. When it is present it has to be this server (the
///   same authority as Host) or the desktop shell. A request with no Origin at all is not a
///   cross-site browser request -- it is curl, a script, or a same-origin GET -- and passes
///   this check. A *write* with no Origin is turned away by the one after it, `unsigned_write`.
///
/// `--lan` is left alone: its Host is whatever name the operator's network gives the machine,
/// and every route there is already behind the pairing token.
fn foreign_page(lan: bool, host: Option<&str>, origin: Option<&str>) -> Option<&'static str> {
    if lan {
        return None;
    }
    if let Some(host) = host {
        if !is_loopback_host(host) {
            return Some("this server only answers to localhost");
        }
    }
    let origin = origin?;
    if SHELL_ORIGINS
        .iter()
        .any(|shell| origin.eq_ignore_ascii_case(shell))
    {
        return None;
    }
    match (origin_authority(origin), host) {
        (Some(authority), Some(host)) if authority.eq_ignore_ascii_case(host) => None,
        _ => Some("requests from other sites are not accepted"),
    }
}

/// Why a request to the loopback server should be refused as a write that names no page,
/// or None when it is fine.
///
/// Every browser puts an Origin on a POST, PUT, PATCH or DELETE, same-origin ones included,
/// so the HUD always sends one. A write that arrives without one was sent by a program --
/// curl, a script, or something that has no business changing settings. The HUD is only a
/// window; it has no reason to be driven by anything that is not a browser.
///
/// Said plainly, because it is easy to overrate: this is a speed bump, not a lock. Origin is
/// a header like any other to a program, and a program that sets it passes. What actually
/// stops a program is the key, which it has to read out of a file only this user can read.
/// What this adds is that a program has to *mean* it -- a stray tool that POSTs to every
/// open port, or a script written before the key existed, is turned away with a reason
/// rather than allowed through on a key it happened to find.
///
/// Reads are left alone: a GET with no Origin is how a browser loads the page and how a
/// WebSocket starts, and neither changes anything. `--lan` is left alone too, because its
/// paired peers are AETHER1 instances talking Rust to Rust, which send no Origin and are
/// already behind their own tokens.
fn unsigned_write(lan: bool, method: &Method, origin: Option<&str>) -> Option<&'static str> {
    if lan || origin.is_some() {
        return None;
    }
    if [Method::GET, Method::HEAD, Method::OPTIONS].contains(method) {
        return None;
    }
    Some(
        "changes are only accepted from the AETHER1 page. A script on this computer has to \
         send `Origin: http://localhost:8378` as well as `Authorization: Bearer` with the key \
         in backend/serve_local_token",
    )
}

/// Turns away requests that another site's page sent, and writes that came from no page at
/// all. See foreign_page and unsigned_write.
async fn refuse_foreign_pages(State(lan): State<bool>, request: Request, next: Next) -> Response {
    let refusal = {
        // A header that is not text is not one of ours either: it reads as a name that
        // matches nothing.
        let text = |name: header::HeaderName| {
            request
                .headers()
                .get(name)
                .map(|value| value.to_str().unwrap_or("\u{0}"))
        };
        let origin = text(header::ORIGIN);
        foreign_page(lan, text(header::HOST), origin)
            .or_else(|| unsigned_write(lan, request.method(), origin))
    };
    if let Some(reason) = refusal {
        return (StatusCode::FORBIDDEN, reason).into_response();
    }
    next.run(request).await
}

/// How long the headless telemetry loop waits between looks while no browser is attached.
/// A subscribing client wakes it immediately; this is only the fallback, and a look is one
/// integer read.
const NO_CLIENT_RECHECK: Duration = Duration::from_secs(30);

/// The address the HTTP server listens on.
///
/// Loopback is the default because nothing here needs a password to be safe on it: every
/// route -- the conversation, the action log, approving a pending action -- is open to
/// whoever can reach the port, but reaching 127.0.0.1 already means being a process on this
/// machine. On 0.0.0.0 that same openness would mean everyone on the network, which for a
/// laptop means every cafe, hotel and office it is ever carried into -- so `--lan` gates
/// every route behind a pairing token instead (see serve_auth and require_lan_token below).
/// Binding 127.0.0.1 in the default case makes the operating system itself refuse remote
/// connections, so that guarantee doesn't depend on this code being careful; --lan's
/// guarantee depends on the token check below being correct, which is a strictly weaker
/// promise, made only when the operator has opted into needing it.
fn bind_address(lan: bool) -> &'static str {
    if lan {
        "0.0.0.0:8378"
    } else {
        "127.0.0.1:8378"
    }
}

pub async fn run(engine: LlmEngine, lan: bool) {
    let engine = Arc::new(engine);
    // The receiver is dropped at once rather than held: `receiver_count()` is how the loop
    // below knows whether anyone is listening, and a receiver kept alive here for the whole
    // life of the server would answer "yes" forever, on a machine with no browser open.
    let (telemetry_tx, _) = broadcast::channel::<Value>(8);

    // Mirrors the Tauri path's telemetry thread (main.rs's setup() closure): same
    // payload every ~1s, broadcast to however many /ws/telemetry clients are connected
    // instead of a Tauri event.
    //
    // And the same rule about who is listening. Here it is not a question of windows: a
    // headless server with no browser attached has nobody to send to, and `send` on a
    // broadcast channel with no receivers is not a cheap no-op if the payload cost a full
    // pass over the machine to build. So the loop parks until a /ws/telemetry client
    // subscribes (see llm::Pulse, woken by ws_telemetry below) -- `aether1 --serve` left
    // running in a terminal with no tab open now costs nothing at all.
    let pulse = Arc::new(llm::Pulse::default());
    {
        let engine = engine.clone();
        let tx = telemetry_tx.clone();
        let pulse = pulse.clone();
        std::thread::spawn(move || {
            let mut sampler = llm::Sampler::new();
            loop {
                if tx.receiver_count() == 0 {
                    pulse.park(NO_CLIENT_RECHECK);
                    continue;
                }
                let telemetry = sampler.sample();
                let payload = serde_json::json!({
                    "telemetry": telemetry.to_wire_json(),
                    "tokens": engine.usage_snapshot(),
                    "agent_name": engine.agent_name(),
                    /* The same line the desktop tick carries, and it was missing here --
                    so every notice the engine wrote was dropped on the floor for anyone
                    driving AETHER1 over `--serve`: which model the Auto router picked and
                    why, a model that has been uninstalled, a judge that could not be
                    reached. Found by driving the abstention below through a browser and
                    watching nothing arrive. `take` rather than read, for the reason the
                    desktop one says: collecting it is what clears it, so two windows
                    cannot both claim to have shown it. */
                    "routing_notice": engine.take_routing_notice(),
                });
                let _ = tx.send(payload); // Err just means the last client left mid-tick
                pulse.park(Duration::from_millis(1000));
            }
        });
    }

    let state = AppState {
        engine: engine.clone(),
        telemetry_tx,
        telemetry_pulse: pulse,
        lan,
    };
    let static_service =
        ServeDir::new(project_root().join("frontend")).append_index_html_on_directories(true);

    let app = Router::new()
        .route("/manifest.webmanifest", get(manifest_webmanifest))
        .route("/api/static-info", get(static_info))
        .route("/api/chat", post(chat))
        .route("/api/agent/genesis", post(genesis))
        .route("/api/llm/test-connection", post(test_llm_connection))
        .route("/api/scanner/status", get(scanner_status))
        .route("/api/llm/gateway-models", post(gateway_models))
        .route("/api/setup/advice", get(setup_advice))
        .route("/api/models/brains", get(brains))
        .route("/api/models/accounts", get(provider_accounts))
        .route("/api/models/accounts/forget", post(forget_provider_account))
        .route("/api/models/huggingface", get(hf_search))
        .route("/api/models/huggingface/quants", get(hf_quants))
        .route("/api/voice/advice", get(voice_advice))
        .route("/api/code/advice", get(code_advice))
        .route("/api/code/models", get(code_local_models))
        .route("/api/task/models", get(task_seats))
        .route("/api/task/choices", get(task_seat_choices))
        .route("/api/task/model", post(set_task_model))
        .route("/api/code/model", post(code_set_model_preference))
        .route("/api/code/conventions", get(code_conventions))
        .route("/api/code/chat", post(code_chat))
        .route("/api/code/engine", post(code_engine_run))
        .route(
            "/api/code/checkpoint/preview",
            post(code_checkpoint_preview),
        )
        .route("/api/code/checkpoints", get(code_checkpoint_list))
        .route(
            "/api/code/checkpoint/restore",
            post(code_checkpoint_restore),
        )
        .route("/api/code/chat/history", get(code_chat_history))
        .route("/api/code/chat/clear", post(code_chat_clear))
        .route("/api/code/tasks", get(code_tasks).post(code_task_create))
        .route("/api/code/journal", get(code_journal))
        .route("/api/code/tasks/focus", post(code_task_focus))
        .route("/api/code/tasks/rename", post(code_task_rename))
        .route("/api/code/tasks/kind", post(code_task_kind))
        .route("/api/code/tasks/model", get(code_task_model))
        .route("/api/code/tasks/brief", post(code_task_brief))
        .route("/api/code/tasks/done", post(code_task_done))
        .route("/api/code/tasks/pin", post(code_task_pin))
        .route("/api/code/tasks/delete", post(code_task_delete))
        .route("/api/code/review", post(code_review_now))
        .route("/api/code/unattended", get(code_unattended))
        .route("/api/code/unattended/start", post(code_unattended_start))
        .route("/api/code/unattended/stop", post(code_unattended_stop))
        .route("/api/code/plan", post(code_plan))
        .route("/api/code/plan/mint", post(code_plan_mint))
        .route(
            "/api/code/scratch",
            get(code_scratch_list).post(code_scratch_publish),
        )
        .route("/api/code/scratch/read", get(code_scratch_read))
        .route("/api/code/scratch/clear", post(code_scratch_clear))
        .route("/api/agents", get(get_agents))
        .route("/api/agents/selection", post(set_agent_selection))
        .route("/api/agents/run", post(run_agents))
        .route("/api/code/level", post(code_level))
        .route("/api/code/effective", get(code_effective))
        .route("/api/code/policy/pending", post(code_policy_pending))
        .route("/api/code/net", get(code_net))
        .route("/api/code/net/allow", post(code_net_allow))
        .route("/api/code/net/forget", post(code_net_forget))
        .route("/api/code/net/decide", post(code_net_decide))
        .route("/api/code/net/clear", post(code_net_clear))
        .route("/api/voice/test", post(test_speech))
        .route("/api/voice/voices", get(system_voices))
        .route("/api/voice/test-system", post(test_system_voice))
        .route("/api/voice/piper/uninstall", post(uninstall_managed_piper))
        .route("/api/scanner/pull-model", post(pull_model))
        .route("/api/setup/download", post(start_download))
        .route("/api/setup/downloads", get(download_status))
        .route("/api/setup/download/forget", post(forget_download))
        .route("/api/voice/catalogue", get(voice_catalogue))
        .route("/api/graft/version", get(graft_version))
        .route("/api/graft/install", post(start_graft_install))
        .route("/api/graft/install/status", get(graft_install_status))
        .route("/api/graft/install/forget", post(forget_graft_install))
        .route("/api/voice/download", post(start_voice_download))
        .route("/api/voice/downloads", get(voice_download_status))
        .route("/api/voice/download/forget", post(forget_voice_download))
        .route("/api/audio/devices", get(audio_devices))
        // The songs the companion has written, and the score of one. Read-only, and the
        // only way the window ever sees them: `compose_song` writes them outside the
        // frontend folder on purpose, so nothing is served by walking a directory.
        .route("/api/songs", get(songs))
        .route("/api/songs/{name}/score", get(song_score))
        // Writing a song out as audio, and fetching the file that was written. The export
        // is the operator's own copy of `export_song`: the same render, asked for by the
        // person rather than by the companion, so it needs no card.
        .route("/api/songs/{name}/export", post(export_song))
        .route("/api/songs/{name}/audio", get(song_audio))
        .route("/api/desktop/theme", get(desktop_theme))
        .route("/api/setup/start-server", post(start_local_server))
        .route("/api/tools", get(get_tools))
        .route("/api/actions", get(get_actions))
        .route("/api/actions/pending", get(get_pending_actions))
        .route("/api/actions/{id}/approve", post(approve_action))
        .route("/api/actions/{id}/resume", post(resume_after_action))
        .route("/api/actions/{id}/answer", post(answer_question))
        .route("/api/actions/{id}/undo", post(undo_action))
        .route("/api/actions/{id}/reject", post(reject_action))
        .route("/api/tools/always-allow", post(set_always_allowed))
        .route("/api/tools/press-only", post(set_press_only))
        .route("/api/browser/status", get(browser_status))
        .route("/api/browser/take-over", post(browser_take_over))
        .route("/api/browser/stop", post(browser_stop))
        .route("/api/browser/sites", post(browser_allow_site))
        .route(
            "/api/persona/access",
            get(persona_access).post(set_persona_access),
        )
        .route("/api/messages", get(get_messages).delete(clear_messages))
        .route("/api/turn/interrupted", get(get_interrupted_turn))
        .route("/api/turn/resume", post(resume_interrupted_turn))
        .route("/api/whoami", get(whoami))
        .route("/api/members", get(list_members).post(add_member))
        .route("/api/members/rename", post(rename_member))
        .route("/api/members/authority", post(set_member_authority))
        .route("/api/members/remove", post(remove_member))
        .route("/api/members/age", post(set_member_age))
        .route("/api/members/shares-aurora", post(set_member_shares))
        .route(
            "/api/household/rules",
            get(house_rules).post(save_house_rules),
        )
        .route("/api/household/flags", get(household_flags))
        .route("/api/household/flags/dismiss", post(dismiss_household_flag))
        .route("/api/household/child/sessions", get(child_sessions))
        .route("/api/household/child/messages", get(child_messages))
        .route("/api/household/child/notes", get(child_notes))
        .route("/api/household/child/note", get(child_note))
        .route("/api/devices/owner", post(set_device_owner))
        .route("/api/sessions", get(list_sessions))
        .route("/api/sessions/new", post(new_session))
        .route("/api/sessions/rename", post(rename_session))
        .route("/api/sessions/delete", post(delete_session))
        .route("/api/sessions/rewind", post(rewind_session))
        .route("/api/sessions/undo-rewind", post(undo_rewind_session))
        .route("/api/debug/requests", get(list_model_requests))
        .route("/api/benchmarks/reset", post(reset_benchmarks))
        .route("/api/vault/open", post(open_vault_folder))
        .route(
            "/api/connectors",
            get(connectors_list).post(connectors_save),
        )
        .route("/api/connectors/check", post(connectors_check))
        .route("/api/connectors/recipes", get(connectors_recipes))
        .route("/api/connectors/recipes/add", post(connectors_recipe_add))
        .route("/api/connectors/allow", post(connectors_allow))
        .route("/api/connectors/try", post(connectors_try))
        .route("/api/vault/notes", get(vault_notes))
        .route("/api/vault/note", get(vault_note).post(vault_save_note))
        .route("/api/vault/note/undo", post(vault_restore_note))
        .route("/api/vault/seal/accept", post(vault_seal_accept))
        .route("/api/vault/seal/restore", post(vault_seal_restore))
        .route("/api/vault/graph", get(vault_graph))
        .route("/api/vault/related", get(vault_related))
        .route("/api/vault/review", get(vault_review))
        .route("/api/vault/search", get(vault_search))
        .route("/api/settings", get(get_settings).post(save_settings))
        .route("/api/tts", post(tts))
        .route("/api/stt", post(stt))
        .route("/api/voice/status", get(voice_status))
        .route("/api/personas", get(list_personas))
        .route("/api/personas/voice", post(set_persona_voice))
        .route("/api/personas/voice/reset", post(clear_persona_voice))
        .route("/api/voice/pickers", get(voice_pickers))
        .route(
            "/api/speech/pronunciations",
            get(pronunciations).post(set_pronunciations),
        )
        .route("/api/flow", get(flow_mode).post(set_flow_mode))
        .route("/api/flow/line", post(set_flow_line))
        .route("/api/profile", get(profile_report))
        .route("/api/profile/revoke", post(revoke_device))
        .route("/api/doctor", get(doctor_report))
        .route("/api/doctor/repair", post(doctor_repair))
        .route("/api/doctor/attend", post(doctor_attend))
        .route("/api/audio/{filename}", get(get_audio))
        .route("/ws/chat", get(ws_chat))
        .route("/ws/telemetry", get(ws_telemetry))
        .with_state(state);

    // Both modes go through the same token gate, with different credentials behind it.
    // --lan answers to the devices that paired. Loopback answers to one key, this computer's,
    // kept in a file only this user can read (see `serve_auth::load_local`). It used to have
    // none, on the reasoning that reaching 127.0.0.1 already meant being on this machine --
    // true, but every program on the machine is on it too, and with no key any of them could
    // write `/api/settings` as the owner, sandbox switch included. Pairing, the certificate
    // and the network announcement stay --lan's alone: nothing pairs with loopback.
    //
    // `_announcement` is never read again -- its only job is to stay alive (keeping the
    // mDNS daemon answering queries) for as long as `run()`'s stack frame does, which is
    // the life of the server.
    let mut _announcement = None;
    let mut tls = None;
    let gate_state;
    let mut pairing = None;
    if lan {
        let (auth, setup) =
            serve_auth::load_or_create().expect("could not set up the --lan pairing token");
        if let Setup::New { phrase } = setup {
            println!(
                "\n[AETHER1] --lan pairing phrase (shown once -- write it down now):\n\n    {phrase}\n\n\
                 Type this into another AETHER1 instance's pairing prompt to let it reach this \
                 one. Run `aether1 pair` later to generate a new phrase and revoke this one.\n"
            );
        }
        // Loaded before the pairing state is built, not after: a bound pairing proof is
        // salted with this machine's fingerprint, so `/api/pair` cannot check one without
        // the certificate already in hand.
        let certificate =
            serve_tls::load_or_create().expect("could not set up the --lan certificate");
        if matches!(certificate.origin, serve_tls::Origin::New) {
            println!("[AETHER1] --lan: made this machine a certificate to identify itself by.");
        }

        let lan_state = LanState {
            auth: Arc::new(auth),
            limiter: Arc::new(AttemptLimiter::new()),
            tickets: Arc::new(TicketStore::new()),
            fingerprint: Arc::new(certificate.fingerprint.clone()),
            engine: engine.clone(),
        };
        // `/api/pair` is outside the token layer, which is the whole point of it: asking to be
        // paired is how a device gets a token. So it is kept aside here and merged only after
        // the layer has been applied, below.
        let pair_router = Router::new()
            // GET says which certificate this machine identifies itself by, POST pairs. The
            // GET is deliberately open: it tells a caller nothing the TLS handshake has not
            // already told them, and a device about to pair needs the fingerprint to bind
            // its proof to -- taken from the handshake it actually made, with this as the
            // thing an operator can read back and compare by eye.
            .route("/api/pair", get(pairing_identity).post(pair))
            .with_state(lan_state.clone());
        pairing = Some(pair_router);
        gate_state = lan_state;

        println!(
            "\n[AETHER1] --lan certificate fingerprint (SHA-256):\n\n    {}\n\n\
             Your browser will warn that nobody vouches for this certificate, which is true: \
             this machine signed it itself, because no public authority will vouch for \
             an address on your own network. Check the fingerprint it shows you against the one \
             above, once, and you have done by hand what the padlock does for a public site.\n",
            certificate.fingerprint
        );
        tls = Some(certificate);

        let instance_name = sysinfo::System::host_name().unwrap_or_else(|| "aether1".to_string());
        match discovery::announce(&instance_name, 8378, &[("version", crate::APP_VERSION)]) {
            Ok(guard) => _announcement = Some(guard),
            Err(e) => eprintln!("[AETHER1] could not announce on the LAN: {e} (still serving)"),
        }
    } else {
        let auth = serve_auth::load_local().expect("could not set up this computer's key");
        gate_state = LanState {
            auth: Arc::new(auth),
            limiter: Arc::new(AttemptLimiter::new()),
            tickets: Arc::new(TicketStore::new()),
            // Nothing pairs with loopback, so there is no proof to salt and no certificate.
            fingerprint: Arc::new(String::new()),
            engine: engine.clone(),
        };
        // The path, never the key: this line ends up in logs/aether1.log under
        // start_daemon.sh, and a key in a log is a key anyone who reads logs holds.
        println!(
            "[AETHER1] this computer's key is in {} -- open {} to reach the HUD with it.",
            project_root()
                .join("backend")
                .join("serve_local_token")
                .display(),
            serve_auth::local_open_path().display()
        );
    }

    // One gate, applied once, for both modes: `/api/ws-ticket` is merged before it so that
    // buying a ticket needs a token, and `/api/pair` (--lan only) is merged after it so that
    // pairing does not. The `route_layer` covers every `/api` and `/ws` route already on
    // `app`, which is what lets `CallerOf` treat a missing caller as the owner: there is no
    // route left that reaches a handler without going through here.
    let ticket_router = Router::new()
        .route("/api/ws-ticket", post(ws_ticket))
        .with_state(gate_state.clone());
    let app = app
        .merge(ticket_router)
        .route_layer(middleware::from_fn_with_state(
            gate_state,
            require_lan_token,
        ));
    let app = match pairing {
        Some(pair_router) => app.merge(pair_router),
        None => app,
    };

    let app = app
        .fallback_service(static_service)
        // After the fallback, so the static files -- the HTML, which is the only response
        // where the policy does anything -- are covered as well as the routes.
        .layer(middleware::from_fn(with_content_security_policy))
        // Outermost, so a request from somebody else's page is refused before any route,
        // the WebSocket upgrades included, gets to look at it.
        .layer(middleware::from_fn_with_state(lan, refuse_foreign_pages));

    // Bound before serving either way, so "that port is taken" is still reported the moment
    // it happens rather than somewhere inside the TLS handshake machinery.
    let listener = std::net::TcpListener::bind(bind_address(lan))
        .expect("failed to bind :8378 -- is another AETHER1 instance already running?");
    listener
        .set_nonblocking(true)
        .expect("could not put the listening socket into non-blocking mode");

    let scheme = if tls.is_some() { "https" } else { "http" };
    println!("[AETHER1] serving {scheme}://localhost:8378 (Ctrl+C to stop)");
    if lan {
        // Said plainly and every time. Someone who typed --lan once in a script should
        // still be told what it means on the day they run it somewhere unfamiliar.
        println!(
            "[AETHER1] --lan: reachable from your network over TLS, but every request needs \
             a token of its own -- a device gets one by proving the pairing phrase or a \
             one-time code at /api/pair, bound to the certificate above so that nothing \
             answering in this machine's name can collect it, and until then AETHER1 \
             refuses to show your conversation or run anything. `aether1 devices` lists \
             what is paired; `aether1 revoke <id>` cuts one off straight away."
        );
    } else {
        println!("[AETHER1] reachable from this machine only. Use --lan to open it up.");
    }

    // `into_make_service_with_connect_info` is what puts the peer address within reach of
    // the handlers, which is what the attempt limiter counts against. Loopback pays for it
    // too, where it is unused but harmless, rather than having two ways to start the server.
    let service = app.into_make_service_with_connect_info::<SocketAddr>();

    match tls {
        Some(certificate) => {
            // rustls is built here without a default provider chosen for it, so one is named
            // explicitly. `ring` is the same provider the outbound HTTP client already uses,
            // which keeps one implementation in the binary rather than two.
            let _ = rustls::crypto::ring::default_provider().install_default();
            let config = RustlsConfig::from_pem(
                certificate.cert_pem.into_bytes(),
                certificate.key_pem.into_bytes(),
            )
            .await
            .expect("could not load the --lan certificate");
            axum_server::from_tcp_rustls(listener, config)
                .expect("could not start the TLS listener")
                .serve(service)
                .await
                .expect("axum server error");
        }
        None => {
            let listener = tokio::net::TcpListener::from_std(listener)
                .expect("could not hand the listening socket to tokio");
            axum::serve(listener, service)
                .await
                .expect("axum server error");
        }
    }
}

fn bearer_token(request: &Request) -> Option<String> {
    request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string)
}

/// The subprotocol a `/ws/*` client always offers, and the one this server selects. It
/// carries no credential; it exists so that a handshake which also offered a token has
/// something the server can echo back, since a browser closes a socket whose requested
/// subprotocol was not selected.
///
/// **Do not rename this, including for the Aurora1 rename.** It is offered as a single value
/// and matched exactly, by both ends, so the name is a wire format and not a label: a build
/// offering only `aurora1` is refused by every peer already installed, and pairing between a
/// renamed machine and an un-renamed one stops working — which is the mixed-version case the
/// rest of the rename work exists to survive. Teaching both ends to offer and accept two
/// values would be machinery for a problem that only exists if this string changes, and
/// nothing asks it to: a subprotocol is never shown to an operator. It belongs with the
/// `[AETHER1]` log prefix, the `AETHER1_*` environment variables and the Tauri identifier
/// `com.tridentspoon.aether1` — the platform's own names, which stay Aether1 by design.
pub const WS_PROTOCOL: &str = "aether1";

/// The prefix of the subprotocol that carries a single-use socket ticket.
const WS_TICKET_PREFIX: &str = "aether1.ticket.";

/// The prefix a device token used to arrive under. Kept only so a client built before
/// tickets existed gets told what changed instead of a bare 401 -- nothing reads a token
/// from a handshake any more.
const WS_TOKEN_PREFIX: &str = "aether1.token.";

/// Whether this request is a socket handshake. `/ws/*` is the only family of routes that
/// takes a ticket, and the only one that cannot take an `Authorization` header.
fn is_socket_route(request: &Request) -> bool {
    request.uri().path().starts_with("/ws/")
}

fn offered_subprotocols(request: &Request) -> Option<&str> {
    request
        .headers()
        .get(header::SEC_WEBSOCKET_PROTOCOL)?
        .to_str()
        .ok()
}

/// A WebSocket handshake can't carry a custom `Authorization` header from a browser, so the
/// `/ws/*` routes read their credential from `Sec-WebSocket-Protocol` instead -- the one
/// handshake header a browser does let a page set, through the WebSocket constructor's
/// second argument.
///
/// What rides there is a **ticket**, not the device token. The token went first: `?token=`,
/// then this header. A URL is the part of a request that gets written down -- access logs
/// record the request line, so do reverse proxies and their error pages -- and a header is
/// not immune either, because logging request headers is a checkbox on everything that
/// proxies. The thing that actually fixed it is making the credential in the handshake
/// worthless: a ticket buys one socket, once, within a minute of being issued. A handshake
/// recovered from a log a minute later opens nothing; the same handshake carrying a device
/// token opened everything until someone ran `aether1 revoke`.
///
/// The server never echoes the ticket back. A client offers two subprotocols --
/// `aether1.ticket.<ticket>` and `aether1` -- and the handlers select `aether1`, so the
/// credential appears in one direction only.
fn ticket_from_subprotocol(request: &Request) -> Option<String> {
    let offered = offered_subprotocols(request)?;
    offered
        .split(',')
        .map(str::trim)
        .find_map(|protocol| protocol.strip_prefix(WS_TICKET_PREFIX))
        .filter(|ticket| !ticket.is_empty())
        .map(str::to_string)
}

/// Whether the handshake offered a device token where a ticket now belongs. Not a credential
/// path -- only the difference between "pair this device" and "your client is out of date",
/// which are two different things for the operator to do.
fn offered_device_token(request: &Request) -> bool {
    offered_subprotocols(request).is_some_and(|offered| {
        offered
            .split(',')
            .map(str::trim)
            .any(|protocol| protocol.starts_with(WS_TOKEN_PREFIX))
    })
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({
            "error": "pairing required",
            "hint": "Send a token as `Authorization: Bearer <token>`. Over --lan a device gets \
                      one by pairing at /api/pair. On this computer the token is the key in \
                      backend/serve_local_token, and opening backend/serve_local_open.html \
                      gives it to a browser. For a WebSocket, POST to /api/ws-ticket with that \
                      token and offer the ticket it returns as the `aether1.ticket.<ticket>` \
                      subprotocol"
        })),
    )
        .into_response()
}

/// What a handshake gets when its ticket is unknown, already spent, or older than a minute.
/// Distinct from `unauthorized` because the device is almost certainly still paired and the
/// thing to do is ask for another ticket, not type the phrase again.
fn stale_ticket() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({
            "error": "socket ticket expired or already used",
            "hint": format!(
                "a ticket opens one socket and is good for {} seconds; POST /api/ws-ticket \
                 for a fresh one",
                TICKET_TTL.as_secs()
            ),
        })),
    )
        .into_response()
}

/// What a handshake gets when it offered a device token the way clients did before tickets.
/// The token may well be valid; it is simply no longer a credential this route accepts.
fn token_not_accepted_on_socket() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({
            "error": "a device token is not accepted in a socket handshake",
            "hint": "POST /api/ws-ticket with `Authorization: Bearer <token>` and offer the \
                     ticket it returns as the `aether1.ticket.<ticket>` subprotocol. Reload \
                     the page to pick up a client that does this.",
        })),
    )
        .into_response()
}

/// The answer an address gets once it has spent its attempts. `Retry-After` is the header
/// HTTP already has for this, so a well-behaved client waits the right amount without being
/// told how in prose, and says the same thing in the body for a person reading it.
fn too_many_attempts(wait: Duration) -> Response {
    let seconds = wait.as_secs().max(1);
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(header::RETRY_AFTER, seconds.to_string())],
        Json(serde_json::json!({
            "error": "too many failed pairing attempts",
            "hint": format!("wait {seconds} seconds and try again"),
        })),
    )
        .into_response()
}

async fn require_lan_token(
    State(lan): State<LanState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let ip = peer.ip();
    if let Some(wait) = lan.limiter.retry_after(ip) {
        return too_many_attempts(wait);
    }
    // A socket is the one route family that cannot carry an `Authorization` header, and so
    // the one that takes a ticket instead. It takes *only* a ticket: accepting a device token
    // here as well would leave the weaker credential in the handshake and make the ticket
    // decoration rather than a boundary.
    if is_socket_route(&request) {
        return match ticket_from_subprotocol(&request) {
            Some(ticket) => match lan.tickets.redeem(&ticket) {
                serve_auth::Redeemed::Accepted(holder) => {
                    lan.limiter.record_success(ip);
                    // The socket is the device's that asked for the ticket, resolved now the
                    // way its token would be, so a member's socket speaks in their space and
                    // not the owner's. A ticket that names no device is from a build that
                    // did not record one; the household is the space that can be trusted
                    // with least, so that is what it gets rather than the owner's.
                    let caller = match holder {
                        Some(holder) => {
                            members::resolve(&holder.owner, &holder.label, lan.engine.db())
                        }
                        None => members::Caller::Shared {
                            device: "a socket".to_string(),
                        },
                    };
                    let mut request = request;
                    request.extensions_mut().insert(caller);
                    next.run(request).await
                }
                // A ticket that does not match is either a guess at 256 bits of randomness or
                // a replay of one already spent. Both are worth counting.
                serve_auth::Redeemed::Refused => {
                    lan.limiter.record_failure(ip);
                    stale_ticket()
                }
            },
            // A device token offered here is a client that predates tickets, not a guess, so
            // it costs no attempts -- it would otherwise lock out a stale tab on reload.
            None if offered_device_token(&request) => token_not_accepted_on_socket(),
            None => unauthorized(),
        };
    }

    match bearer_token(&request) {
        Some(token) => {
            let Some(device) = lan.auth.identify(&token) else {
                // A token that is wrong is a guess, and guesses are what the budget is for.
                lan.limiter.record_failure(ip);
                return unauthorized();
            };
            lan.limiter.record_success(ip);
            // Whose request this is, worked out once here rather than in each handler that
            // cares: the device list and the member list are both files that can change
            // under a running server, and resolving twice in one request could answer
            // twice differently.
            let caller = members::resolve(&device.owner, &device.label, lan.engine.db());
            let mut request = request;
            request.extensions_mut().insert(caller);
            // And the device itself, for `/api/ws-ticket`: a socket cannot carry this token,
            // so the ticket it is opened with has to remember whose it is.
            request.extensions_mut().insert(serve_auth::TicketHolder {
                owner: device.owner.clone(),
                label: device.label.clone(),
            });
            next.run(request).await
        }
        // A request carrying no credential at all is *not* counted, which is a change from
        // how this started out. The original reasoning was that a bare request looks like
        // the first step of someone probing -- true, but it made pairing from a browser
        // impossible in practice: an unpaired page load fires a dozen API calls before the
        // operator can type anything, so the device locked itself out of `/api/pair` on
        // arrival, every time, and the phrase never got a chance to be wrong. Nothing is
        // given away by not counting it either: a request with no credential carries no
        // guess, so there is nothing to learn from repeating it, and every actual guess --
        // a wrong token here, a wrong phrase at `/api/pair` -- is still counted against the
        // same budget.
        None => unauthorized(),
    }
}

#[derive(Deserialize)]
struct PairRequest {
    /// A secret as typed, which is now only ever the eight-character code the pairing
    /// sequence put on screen. It stays one field rather than becoming two because a
    /// device is still answering one question -- "what did the other machine tell you" --
    /// and which kind of secret it is, is for this end to work out, not for the person
    /// typing.
    ///
    /// The twelve-word phrase used to be accepted here too. It is not any more: see `pair`
    /// for why, and for what is sent in its place.
    #[serde(default)]
    phrase: String,
    /// The pairing phrase bound to this machine's certificate --
    /// `serve_auth::bind_to_certificate(phrase hash, fingerprint)`. What AETHER1's own
    /// pairing sends in place of the phrase, so that the words themselves never leave the
    /// machine they were typed on and a proof collected by an impostor is a proof for the
    /// impostor's certificate.
    #[serde(default)]
    phrase_proof: Option<String>,
    /// The one-time code bound the same way.
    #[serde(default)]
    code_proof: Option<String>,
    /// What to call this device in the list. Optional: a browser will not send one, so the
    /// User-Agent stands in, and an operator can always tell one entry from another by when
    /// it paired even if both are called the same thing.
    #[serde(default)]
    device: Option<String>,
    /// Whether this device is shared by several people -- a screen on a wall, a tablet in
    /// the kitchen -- rather than one person's. Asks for *less* than the default, which is
    /// why a device is allowed to say it about itself; see where this is read, in `pair`.
    #[serde(default)]
    shared: bool,
}

/// The name a device gets when it did not choose one. A User-Agent is long and full of
/// things nobody wants to read, so this keeps the part that identifies the browser and the
/// system and throws the version soup away.
fn label_from_user_agent(request_headers: &header::HeaderMap, peer: SocketAddr) -> String {
    let agent = request_headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let browser = ["Firefox", "Edg", "Chrome", "Safari", "curl", "AETHER1"]
        .into_iter()
        .find(|name| agent.contains(name));
    let system = ["Windows", "Macintosh", "Linux", "Android", "iPhone"]
        .into_iter()
        .find(|name| agent.contains(name));
    match (browser, system) {
        (Some(browser), Some(system)) => format!("{browser} on {system}"),
        (Some(browser), None) => browser.to_string(),
        (None, Some(system)) => system.to_string(),
        // Nothing recognisable: the address it paired from is at least something the
        // operator can match against a machine they own.
        (None, None) => format!("a device at {}", peer.ip()),
    }
}

/// What certificate this machine identifies itself by, so a device can bind its pairing
/// proof to the machine it is actually talking to and an operator can check the two agree.
///
/// Not a secret: anyone who completes a TLS handshake here has already been handed the
/// whole certificate, and this is a digest of it.
async fn pairing_identity(State(lan): State<LanState>) -> Response {
    Json(serde_json::json!({ "fingerprint": lan.fingerprint.as_str() })).into_response()
}

/// Trades a device token for a ticket that opens one socket.
///
/// Behind the same token layer as every other API route, which is the point: the standing
/// credential is presented where it can travel in an `Authorization` header, and only the
/// short-lived one goes into a handshake. A device that can reach this route can already
/// read everything a socket carries, so issuing a ticket grants nothing new -- it narrows
/// what the handshake is worth to anyone who reads it later.
async fn ws_ticket(
    State(lan): State<LanState>,
    holder: Option<axum::Extension<serve_auth::TicketHolder>>,
) -> Response {
    match lan
        .tickets
        .mint_for(holder.map(|axum::Extension(holder)| holder))
    {
        Ok(ticket) => (
            // A ticket is a credential with a one-minute life; a cache holding one is a
            // cache handing out a credential, and a revalidation is cheaper than a socket.
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({
                "ticket": ticket,
                "expires_in": TICKET_TTL.as_secs(),
            })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "error": e,
                "hint": "the operating system would not give this machine randomness, so no \
                         socket can be opened until it will",
            })),
        )
            .into_response(),
    }
}

/// The one route under `--lan` that needs no token -- it's what produces one. Nothing a
/// device sends here is a credential in the clear: what it proves is knowledge of one,
/// bound to this machine's certificate, and only the device token it earns ever goes back
/// over the wire. That keeps serve_auth's rule that the phrase itself never leaves the two
/// ends that already know it (the person who read it off this machine, and whoever they
/// typed it into) -- and makes it true of the network in between as well.
async fn pair(
    State(lan): State<LanState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: header::HeaderMap,
    Json(req): Json<PairRequest>,
) -> Response {
    let ip = peer.ip();
    if let Some(wait) = lan.limiter.retry_after(ip) {
        return too_many_attempts(wait);
    }
    // Bound proofs first, because that is what AETHER1's own pairing sends and the only
    // form the standing phrase is accepted in at all. The code is tried before the phrase
    // for the same reason it always was: it is the shorter of the two and cannot be
    // mistaken for a mnemonic.
    let by_code_proof = req
        .code_proof
        .as_deref()
        .is_some_and(|proof| lan.auth.code_proof_matches(proof, &lan.fingerprint));
    let by_phrase_proof = !by_code_proof
        && req
            .phrase_proof
            .as_deref()
            .is_some_and(|proof| lan.auth.phrase_proof_matches(proof, &lan.fingerprint));
    let offered_a_proof = req.phrase_proof.is_some() || req.code_proof.is_some();

    // A raw secret in the body can only ever be a one-time code now. The standing phrase
    // used to be accepted here too, and that is exactly what made an impostor on the
    // network worth being: machines are found over DNS-SD, which anyone can answer, so a
    // convincing fake in the scan list collected the phrase in the clear and then paired
    // with the real machine at its leisure. A one-time code is a far smaller prize -- single
    // use, ten minutes, and only alive while the operator is deliberately pairing -- so it
    // stays typeable in a browser, which has no way to see a certificate fingerprint.
    let by_raw_code = !by_code_proof
        && !by_phrase_proof
        && !req.phrase.trim().is_empty()
        && lan.auth.code_matches(&req.phrase);

    if !by_code_proof && !by_phrase_proof && !by_raw_code {
        lan.limiter.record_failure(ip);
        // A raw phrase that is otherwise correct gets told what to do about it, rather than
        // being called wrong: it is the one refusal here an honest operator will hit.
        let correct_phrase_unbound = !offered_a_proof
            && serve_auth::derive_token_from_phrase(&req.phrase)
                .is_ok_and(|token| lan.auth.phrase_matches(&token));
        if correct_phrase_unbound {
            return (
                StatusCode::UNAUTHORIZED,
                "that is the right phrase, but a phrase typed into a browser cannot prove \
                 which machine it reached. Pair from the AETHER1 app, which checks this \
                 machine's certificate, or ask this machine for a one-time code and type \
                 that instead."
                    .to_string(),
            )
                .into_response();
        }
        if offered_a_proof {
            return (
                StatusCode::UNAUTHORIZED,
                "that machine did not accept the code or phrase for this certificate".to_string(),
            )
                .into_response();
        }
        return (
            StatusCode::BAD_REQUEST,
            "that is not a live pairing code for this machine".to_string(),
        )
            .into_response();
    }

    let by_code = by_code_proof || by_raw_code;

    lan.limiter.record_success(ip);
    // Spent on the way in, so the code lets exactly one device through. The phrase is not
    // spent: it is the standing credential, and each device that types it gets its own token.
    if by_code {
        lan.auth.spend_code();
    }
    // The phrase is spent the moment it is checked: what goes back is a token minted for
    // this device alone, so revoking it later takes access from this machine and no other.
    let label = req
        .device
        .filter(|chosen| !chosen.trim().is_empty())
        .unwrap_or_else(|| label_from_user_agent(&headers, peer));
    // A device may declare itself *shared* as it pairs, and may not declare itself
    // anybody's. The asymmetry is the point: asking to be trusted less is safe from any
    // source, while a credential that could name its own holder would let a screen on a
    // wall claim to be a person. Raising a device to a member is `set_device_owner`, which
    // is the owner's call and cannot be reached by presenting anything.
    let belongs = if req.shared {
        serve_auth::DeviceOwner::Shared
    } else {
        serve_auth::DeviceOwner::Owner
    };
    match lan.auth.add_device(&label, belongs) {
        Ok(device_token) => Json(serde_json::json!({ "token": device_token })).into_response(),
        Err(e) => internal_error(e).into_response(),
    }
}

fn internal_error<E: std::fmt::Display>(e: E) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn manifest_webmanifest() -> Response {
    let path = project_root().join("frontend").join("manifest.webmanifest");
    match tokio::fs::read_to_string(&path).await {
        Ok(body) => (
            [(
                header::CONTENT_TYPE,
                "application/manifest+json; charset=utf-8",
            )],
            body,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "manifest not found").into_response(),
    }
}

async fn static_info() -> Json<Value> {
    Json(commands::static_info())
}

#[derive(Deserialize)]
struct ChatRequest {
    message: String,
    session_id: Option<String>,
    generate_voice: Option<bool>,
    #[serde(default)]
    media: Vec<crate::llm::providers::MediaAttachment>,
    /// The piece of work in AETHER CODE this turn belongs to, when Chat is open on one.
    /// A task id, never a session id -- see `commands::generate_response_streamed_with_media`.
    #[serde(default)]
    code_task: Option<String>,
}

/// Unlike generate_response_rust (the Tauri command, which leaves TTS to a separate
/// generate_speech_rust invoke), the HTTP /api/chat response bundles audio_url directly --
/// matching what the old Python /api/chat did and what app.js's non-Tauri branch reads.
async fn chat(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    headers: header::HeaderMap,
    Json(req): Json<ChatRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    // A question relayed from another AETHER1 is answered here or not at all. Without this,
    // two machines each naming the other as their helper would pass one question back and
    // forth until both timed out -- which is exactly what the first live test did.
    let relayed = headers.contains_key(crate::peers::RELAY_HEADER);
    let engine = state.engine.clone();
    let message = req.message;
    let media = req.media;
    let session_id =
        commands::valid_session_id(req.session_id).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let session_id_for_result = session_id.clone();
    let code_task = req.code_task;

    let mut result = {
        let engine = engine.clone();
        let session_id = session_id.clone();
        tokio::task::spawn_blocking(move || {
            // Held for the whole answer: the flag is thread-local, and this is the thread
            // the answer is produced on.
            let _relaying = relayed.then(crate::peers::Relaying::begin);
            // Whose conversation and whose vault this answer reads and writes -- see
            // `crate::spaces`. Opened on this thread for the same reason as the flag above.
            let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
            commands::generate_response_streamed_with_media(
                &engine,
                message,
                Some(session_id),
                code_task,
                &media,
                &mut |_| {},
                &mut |_| {},
                &mut |_| {},
            )
        })
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?
    };

    let mut audio_url: Option<String> = None;
    if req.generate_voice.unwrap_or(false) {
        if let Some(reply) = result
            .get("reply")
            .and_then(Value::as_str)
            .map(str::to_owned)
        {
            let engine = state.engine.clone();
            audio_url = tokio::task::spawn_blocking(move || {
                commands::synthesize_speech(&engine, &reply, None)
            })
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(|p| {
                p.file_name()
                    .map(|f| format!("/api/audio/{}", f.to_string_lossy()))
            });
        }
    }

    result["audio_url"] = serde_json::json!(audio_url);
    result["session_id"] = serde_json::json!(session_id_for_result);
    Ok(Json(result))
}

async fn get_tools(State(state): State<AppState>) -> Json<Value> {
    Json(commands::tool_catalog(&state.engine))
}

#[derive(Deserialize)]
struct ActionsQuery {
    limit: Option<u32>,
}

async fn get_actions(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<ActionsQuery>,
) -> Json<Vec<llm::ActionRecord>> {
    Json(visible_actions(
        &caller,
        commands::recent_actions(&state.engine, q.limit),
    ))
}

/// Takes a WAV recording made in the page and returns what was said. The body is raw
/// audio rather than JSON: base64-ing a recording to wrap it in an object would inflate it
/// by a third for no benefit.
async fn stt(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let text = tokio::task::spawn_blocking(move || commands::transcribe_audio(&engine, &body))
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "text": text })))
}

async fn voice_status(State(state): State<AppState>) -> Json<Value> {
    Json(commands::voice_status(&state.engine))
}

/// The browser HUD's counterpart of `doctor_report_rust`. The facts a desktop process would
/// fill in are left unset on purpose: this process is a server, not the window, so it cannot
/// say whether a HUD is answering or a hotkey registered, and the report says so per row
/// rather than reporting a thing nobody asked as healthy.
///
/// It does say what it *can* see about serving, which the desktop app cannot: this is the
/// process that bound the port.
async fn doctor_report(State(state): State<AppState>) -> Json<Value> {
    let facts = crate::doctor::Facts {
        in_app: false,
        serving: Some(true),
        lan: Some(state.lan),
        ..Default::default()
    };
    Json(commands::doctor_report(&state.engine, facts))
}

#[derive(Deserialize)]
struct DoctorRepairRequest {
    check: String,
    repair: String,
}

/// One repair, asked for from the browser HUD's Diagnostics panel. Reachable only with a
/// valid token under --lan, like every other mutating route here; the in-app repairs are not
/// offered, because this process holds no window to make them with.
async fn doctor_repair(
    State(state): State<AppState>,
    Json(req): Json<DoctorRepairRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    commands::doctor_repair(&state.engine, &req.check, &req.repair, None)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// Every repair this process can make, asked for from the browser HUD. Same rule as the one
/// above: no in-app repairs, because this process holds no window to make them with, so the
/// hotkey comes back in `remaining` rather than being silently skipped.
async fn doctor_attend(State(state): State<AppState>) -> Result<Json<Value>, (StatusCode, String)> {
    commands::doctor_attend(&state.engine, crate::doctor::Facts::default(), None)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// The browser HUD's counterpart of `flow_mode_rust`, so the chin bar's STATIC/FLOW
/// toggle is the same switch on both transports.
async fn flow_mode(State(state): State<AppState>) -> Json<Value> {
    Json(commands::flow_mode(&state.engine))
}

#[derive(Deserialize)]
struct FlowModeRequest {
    enabled: bool,
}

async fn set_flow_mode(
    State(state): State<AppState>,
    Json(req): Json<FlowModeRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    commands::set_flow_mode(&state.engine, req.enabled)
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct FlowLineRequest {
    /// The line to pick whole, or null to release the one that is picked.
    line: Option<String>,
}

/// The browser HUD's counterpart of `set_flow_line_rust`: picking a whole cast from the
/// Avatars pane rather than one of its members.
async fn set_flow_line(
    State(state): State<AppState>,
    Json(req): Json<FlowLineRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    commands::set_flow_line(&state.engine, req.line)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// The Profile pane, for a browser HUD. Behind the same token as everything else under
/// `--lan`: it lists the paired devices, which is a list a paired device may see and an
/// unpaired one may not.
async fn profile_report(State(state): State<AppState>) -> Json<Value> {
    Json(crate::profile::report(&state.engine))
}

#[derive(Deserialize)]
struct RevokeRequest {
    id: String,
}

/// Revoking from a browser can cut off the browser doing the revoking -- that is the point
/// of `revoke all`, and the frontend says so before it asks.
async fn revoke_device(
    CallerOf(caller): CallerOf,
    Json(req): Json<RevokeRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    // `id: "all"` revokes every device including the owner's, so without this a member
    // could lock the owner out of their own machine until they paired again. Taking access
    // away is the same authority as giving it.
    the_owner_alone(&caller, "Revoking a device")?;
    crate::profile::revoke(&req.id)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn list_personas(State(state): State<AppState>) -> Json<Value> {
    Json(commands::list_personas(&state.engine))
}

/// The voices an avatar can be given, for the browser HUD's avatar pane.
async fn voice_pickers() -> Json<Value> {
    Json(commands::voice_pickers())
}

#[derive(Deserialize)]
struct PersonaVoiceRequest {
    persona: String,
    #[serde(default)]
    voice: Option<String>,
    #[serde(default)]
    local_voice: Option<String>,
}

/// Both halves of one avatar's voice choice. The reply is the whole persona list again, the
/// same shape `/api/personas` returns, so the pane redraws from one answer rather than
/// patching its own copy and hoping it matches what was stored.
async fn set_persona_voice(
    State(state): State<AppState>,
    Json(req): Json<PersonaVoiceRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    commands::set_persona_voice(&state.engine, req.persona, req.voice, req.local_voice)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// The pronunciation list, and the ceilings the pane shows rather than guesses at.
async fn pronunciations(State(state): State<AppState>) -> Json<Value> {
    Json(commands::pronunciations(&state.engine))
}

#[derive(Deserialize)]
struct PronunciationsRequest {
    words: Vec<crate::speech_words::Say>,
}

/// The whole list at once; the reply is the list as stored, for the pane to redraw from.
async fn set_pronunciations(
    State(state): State<AppState>,
    Json(req): Json<PronunciationsRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    commands::set_pronunciations(&state.engine, req.words)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct PersonaRequest {
    persona: String,
}

async fn clear_persona_voice(
    State(state): State<AppState>,
    Json(req): Json<PersonaRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    commands::clear_persona_voice(&state.engine, req.persona)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn get_pending_actions(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Json<Vec<llm::ActionRecord>> {
    Json(visible_actions(
        &caller,
        commands::pending_actions(&state.engine),
    ))
}

/// The action log as one caller may see it.
///
/// Somebody who may approve sees every proposal in the house, because answering them is
/// their job -- and what a card shows is the request itself, which the approver has to read
/// to say yes to it. Anybody else sees only what was asked for in their own space
/// (`crate::spaces`): the log carries a tool's arguments and output, and a note somebody's
/// companion wrote is theirs.
///
/// Either way a conversation is named only to the space it belongs to, by the id that space
/// knows it by. An approver looking at Millie's proposal is not handed Millie's
/// conversation key, which is what `resume_after_action` would carry on.
fn visible_actions(
    caller: &members::Caller,
    records: Vec<llm::ActionRecord>,
) -> Vec<llm::ActionRecord> {
    let mine = crate::spaces::Space::of(caller);
    let approver = caller.may_approve();
    records
        .into_iter()
        .filter_map(|mut record| {
            let theirs = record
                .session_id
                .as_deref()
                .map(crate::spaces::Space::of_key)
                .unwrap_or(crate::spaces::Space::Owner);
            if theirs != mine && !approver {
                return None;
            }
            record.session_id = record
                .session_id
                .as_deref()
                .and_then(|key| mine.client_id(key))
                .map(str::to_string);
            Some(record)
        })
        .collect()
}

async fn approve_action(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Path(id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    // The consent card is the one thing standing between a conversation and a tool that
    // changes the machine. A member can raise a proposal by asking for something; whoever
    // the owner has let approve things is who answers it. Default authority for a new
    // member is to approve nothing, so this refuses by default rather than by
    // configuration.
    if !caller.may_approve() {
        return Err((
            StatusCode::FORBIDDEN,
            members::refusal_to_approve(&caller, "Approving this"),
        ));
    }
    let engine = state.engine.clone();
    let approver = caller.describe();
    // Blocking: approving runs the tool, and a tool can take as long as the work takes.
    tokio::task::spawn_blocking(move || {
        // The approver's own space, so `approve_action` can tell whether the conversation it
        // resumes is theirs; the tool itself runs in the space of whoever asked for it.
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        // Everything that arrives here arrived over HTTP, and this server cannot tell the
        // HUD in a browser from a paired phone from a `curl` that read the key out of
        // `backend/serve_local_token`: all three are the same bytes on the same socket.
        // So the route says exactly that much and no more. A tool the operator has marked
        // press-only is refused on this path, which is the point of the mark.
        commands::approve_action(&engine, id, &approver, crate::tools::consent::Approval::Api)
    })
    .await
    .map_err(internal_error)?
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct AnswerBody {
    answer: String,
}

/// The operator's answer to a question the companion asked. Open to the caller whose
/// conversation it was and to nobody else -- see `commands::answer_question` -- so unlike
/// approving there is no authority to hold: it is the speaker's own say.
async fn answer_question(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Path(id): Path<i64>,
    Json(body): Json<AnswerBody>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let answerer = caller.describe();
    tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::answer_question(&engine, id, &body.answer, &answerer)
    })
    .await
    .map_err(internal_error)?
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// The browser twin of `resume_after_action_rust`. It waits for the whole answer rather than
/// streaming it: the native window has an event channel for deltas and this does not, and a
/// resumed turn is short enough that buffering it is not the thing worth fixing here.
async fn resume_after_action(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Path(id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || {
        // Only the conversation's own space may carry it on -- `resume_after_action` refuses
        // anybody else's, and this is what tells it who is asking.
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::resume_after_action(&engine, id, &mut |_delta| {}, &mut |_delta| {})
    })
    .await
    .map_err(internal_error)?
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// Whether this caller may undo or decline action `id`.
///
/// Their own, always: it was asked for in their conversation. Anybody else's only if they are
/// somebody the owner lets approve things, the same people who could have said yes to it.
/// Without this a member could decline or undo what was asked for in another member's
/// conversation by counting up action ids, which `get_actions` no longer shows them.
fn may_answer_action(
    caller: &members::Caller,
    engine: &llm::LlmEngine,
    id: i64,
) -> Result<(), (StatusCode, String)> {
    let theirs = engine
        .db()
        .get_action(id)
        .ok()
        .flatten()
        .and_then(|record| record.session_id)
        .map(|key| crate::spaces::Space::of_key(&key))
        .unwrap_or(crate::spaces::Space::Owner);
    if theirs == crate::spaces::Space::of(caller) || caller.may_approve() {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            "That was asked for in somebody else's conversation, so it is theirs to answer."
                .to_string(),
        ))
    }
}

async fn undo_action(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Path(id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    may_answer_action(&caller, &state.engine, id)?;
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::undo_action(&engine, id))
        .await
        .map_err(internal_error)?
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn reject_action(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Path(id): Path<i64>,
) -> Result<StatusCode, (StatusCode, String)> {
    may_answer_action(&caller, &state.engine, id)?;
    commands::reject_action(&state.engine, id)
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn persona_access(State(state): State<AppState>) -> Json<Value> {
    Json(commands::persona_access(&state.engine))
}

#[derive(Deserialize)]
struct PersonaAccessRequest {
    paths: Vec<String>,
}

async fn set_persona_access(
    State(state): State<AppState>,
    Json(req): Json<PersonaAccessRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    commands::set_persona_access(&state.engine, req.paths)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct AlwaysAllowRequest {
    tool: String,
    allowed: bool,
}

async fn set_always_allowed(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<AlwaysAllowRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    // A standing exception is approval given once for every time afterwards, so it belongs
    // to whoever may approve at all -- which, since Trident chose a full admin, is an admin
    // as well as the owner. Worth saying why it is not held back: `tool_always_allow` is
    // not a key `/api/settings` will write (the allowlist from #304 refuses it), so this is
    // genuinely a second door rather than a lock in front of an open one -- and a lock kept
    // against somebody who may turn the sandbox off would be the decoration.
    if !caller.may_approve() {
        return Err((
            StatusCode::FORBIDDEN,
            members::refusal(&caller, "Allowing a tool without asking"),
        ));
    }
    commands::set_always_allowed(&state.engine, req.tool, req.allowed)
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct PressOnlyRequest {
    tool: String,
    required: bool,
}

/// Marks a tool as answerable only by a press at this machine, or clears the mark.
///
/// Reachable over HTTP, which looks odd for a setting about presses until you read which
/// direction it can move it. Switching it **on** is refused here, by `set_press_only`
/// itself, because nothing that arrives over HTTP is a press and a program with the key
/// must not be able to decide what the household may no longer approve from a phone.
/// Switching it **off** is allowed, so the browser HUD is still a way back from a mark
/// somebody set and regrets -- it loosens, and loosening is not what the mark guards.
async fn set_press_only(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<PressOnlyRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    if !caller.may_approve() {
        return Err((
            StatusCode::FORBIDDEN,
            members::refusal(&caller, "Changing where a tool may be approved"),
        ));
    }
    commands::set_press_only(
        &state.engine,
        req.tool,
        req.required,
        crate::tools::consent::Approval::Api,
    )
    .map(|()| StatusCode::NO_CONTENT)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// Aurora's browser holds the owner's logins, so what it is showing, and the controls on
/// it, belong to whoever may approve -- the same people its cards go to. Anybody else is
/// told it is closed rather than shown where it is.
fn browser_caller(caller: &members::Caller, action: &str) -> Result<(), (StatusCode, String)> {
    if caller.may_approve() {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, members::refusal(caller, action)))
    }
}

async fn browser_status(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Json<crate::browser::Status> {
    if browser_caller(&caller, "Seeing Aurora's browser").is_err() {
        return Json(crate::browser::Status::default());
    }
    Json(commands::browser_status(&state.engine))
}

#[derive(Deserialize)]
struct BrowserTakeOverRequest {
    taken: bool,
}

async fn browser_take_over(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<BrowserTakeOverRequest>,
) -> Result<Json<crate::browser::Status>, (StatusCode, String)> {
    browser_caller(&caller, "Taking over Aurora's browser")?;
    Ok(Json(commands::browser_take_over(&state.engine, req.taken)))
}

async fn browser_stop(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Result<Json<crate::browser::Status>, (StatusCode, String)> {
    browser_caller(&caller, "Stopping Aurora's browser")?;
    // Closing waits a few seconds for the browser to go, which is not for the runtime's
    // own threads.
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::browser_stop(&engine))
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[derive(Deserialize)]
struct BrowserSiteRequest {
    site: String,
    allowed: bool,
}

async fn browser_allow_site(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<BrowserSiteRequest>,
) -> Result<Json<crate::browser::Status>, (StatusCode, String)> {
    // A standing yes for a site, given once for every time after -- the same kind of
    // answer as always-allow, and held back from the same people.
    browser_caller(&caller, "Letting Aurora use a site without asking")?;
    commands::browser_allow_site(&state.engine, &req.site, req.allowed)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct TestConnectionRequest {
    provider: String,
    model: String,
    endpoint: String,
    api_key: String,
}

/// The browser-flow counterpart of test_llm_connection_rust -- same unsaved-form-values
/// probe, reached over HTTP instead of Tauri IPC.
async fn test_llm_connection(
    State(state): State<AppState>,
    Json(req): Json<TestConnectionRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || {
        commands::test_llm_connection(&engine, req.provider, req.model, req.endpoint, req.api_key)
    })
    .await
    .map_err(internal_error)?
    .map(|message| Json(serde_json::json!({ "message": message })))
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct GatewayModelsRequest {
    url: String,
    #[serde(default)]
    api_key: String,
}

/// The browser-flow counterpart of gateway_models_rust. POST rather than GET because the
/// gateway key is in the body: a key in a query string ends up in access logs and in
/// browser history, which is the one place a credential must not be.
async fn gateway_models(
    Json(req): Json<GatewayModelsRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if req.url.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Put the gateway's address in first.".to_string(),
        ));
    }
    let base = model_scanner::gateway_base(&req.url);
    tokio::task::spawn_blocking(move || model_scanner::gateway_models(&req.url, &req.api_key))
        .await
        .map_err(internal_error)?
        .map(|models| Json(serde_json::json!({ "models": models })))
        .ok_or_else(|| {
            (
                StatusCode::BAD_GATEWAY,
                format!(
                    "{base} did not answer with a model list. Check the address and the key \
                     -- and if local-only mode is on, a gateway is off limits whatever \
                     address it is on, because it forwards prompts on."
                ),
            )
        })
}

#[derive(Deserialize)]
struct GenesisRequest {
    purpose: String,
}

/// Same bundling as chat(): the Tauri path generates the greeting's audio via a separate
/// invoke, but Python's /api/agent/genesis always synthesized the greeting, and app.js's
/// non-Tauri branch expects audio_url straight back in the response -- so do that here too.
async fn genesis(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<GenesisRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    // The greeting is stored in the caller's own default conversation, not the owner's.
    let mut result = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::agent_genesis(&engine, req.purpose)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    let greeting = result
        .get("greeting")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let voice = result
        .get("voice")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let engine_for_tts = state.engine.clone();
    let audio_url = tokio::task::spawn_blocking(move || {
        commands::synthesize_speech(&engine_for_tts, &greeting, voice.as_deref())
    })
    .await
    .ok()
    .and_then(Result::ok)
    .and_then(|p| {
        p.file_name()
            .map(|f| format!("/api/audio/{}", f.to_string_lossy()))
    });

    result["audio_url"] = serde_json::json!(audio_url);
    Ok(Json(result))
}

async fn scanner_status() -> Json<model_scanner::ScanResult> {
    Json(
        tokio::task::spawn_blocking(model_scanner::scan_all)
            .await
            .expect("scan_all panicked"),
    )
}

/// Where this machine is on the road to having a model. Read-only probes plus two settings
/// lookups -- nothing here changes anything, so it is a GET and needs no approval.
async fn setup_advice(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(
        tokio::task::spawn_blocking(move || commands::setup_advice(&state.engine))
            .await
            .expect("setup_advice panicked"),
    )
}

/// Everywhere the companion could think from. Probes and settings reads, so a GET.
async fn brains(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(
        tokio::task::spawn_blocking(move || commands::brains(&state.engine))
            .await
            .expect("brains panicked"),
    )
}

/// What is saved for each provider. Settings reads, no probes, so a GET.
async fn provider_accounts(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(
        tokio::task::spawn_blocking(move || commands::provider_accounts(&state.engine))
            .await
            .expect("provider_accounts panicked"),
    )
}

#[derive(Deserialize)]
struct ForgetAccountBody {
    provider: String,
}

async fn forget_provider_account(
    State(state): State<AppState>,
    Json(body): Json<ForgetAccountBody>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let accounts = tokio::task::spawn_blocking(move || {
        commands::forget_provider_account(&state.engine, &body.provider)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(accounts))
}

#[derive(Deserialize)]
struct HfQuery {
    q: Option<String>,
    repo: Option<String>,
}

/// Searching Hugging Face reads a public listing and changes nothing here, so it is a GET.
async fn hf_search(Query(query): Query<HfQuery>) -> Json<serde_json::Value> {
    let q = query.q.unwrap_or_default();
    Json(
        tokio::task::spawn_blocking(move || commands::hf_search(q))
            .await
            .expect("hf_search panicked"),
    )
}

async fn hf_quants(Query(query): Query<HfQuery>) -> Json<serde_json::Value> {
    let repo = query.repo.unwrap_or_default();
    Json(
        tokio::task::spawn_blocking(move || commands::hf_quants(repo))
            .await
            .expect("hf_quants panicked"),
    )
}

/// Browser-transport twin of voice_advice_rust.
async fn code_advice(State(state): State<AppState>) -> Json<crate::code_setup::CodingAdvice> {
    Json(
        tokio::task::spawn_blocking(move || commands::code_advice(&state.engine))
            .await
            .expect("code_advice panicked"),
    )
}

async fn code_local_models() -> Json<Vec<commands::LocalModelChoice>> {
    Json(
        tokio::task::spawn_blocking(commands::code_local_models)
            .await
            .unwrap_or_default(),
    )
}

/// Every job and the model earmarked for it, so one request answers "which model does this
/// machine use for which job".
async fn task_seats(State(state): State<AppState>) -> Json<Vec<crate::llm::seats::Seat>> {
    let engine = state.engine.clone();
    Json(
        tokio::task::spawn_blocking(move || commands::task_seats(&engine))
            .await
            .unwrap_or_default(),
    )
}

/// What a seat may be set to, from the endpoint these jobs run against.
async fn task_seat_choices(State(state): State<AppState>) -> Json<Value> {
    let engine = state.engine.clone();
    let choices = tokio::task::spawn_blocking(move || commands::task_seat_choices(&engine)).await;
    Json(match choices {
        Ok(choices) => serde_json::to_value(choices).unwrap_or_else(|_| serde_json::json!({})),
        Err(_) => serde_json::json!({"endpoint": "", "models": []}),
    })
}

#[derive(Deserialize)]
struct TaskModelRequest {
    kind: String,
    /// Absent or empty clears the pick, which is not the same as picking nothing.
    #[serde(default)]
    model: Option<String>,
}

async fn set_task_model(
    State(state): State<AppState>,
    Json(req): Json<TaskModelRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    commands::set_task_model(&state.engine, &req.kind, req.model.as_deref())
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct CodeModelPreferenceRequest {
    model: String,
}

async fn code_set_model_preference(
    State(state): State<AppState>,
    Json(req): Json<CodeModelPreferenceRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    commands::code_set_model_preference(&state.engine, &req.model)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// The house rules as plain text, so a browser can copy them and a terminal can redirect
/// them straight into an AGENTS.md.
async fn code_conventions() -> String {
    crate::code_setup::conventions()
}

#[derive(Deserialize)]
struct CodeChatRequest {
    message: String,
    /// Which piece of work it belongs to. Absent means the one in focus, which is what a
    /// script driving this by hand will want; the panel always says which.
    #[serde(default)]
    task: Option<String>,
}

/// What the engine is being asked to do, and which task it belongs to.
#[derive(Deserialize)]
struct CodeEngineRequest {
    message: String,
    /// Absent means the task in focus, matching `CodeChatRequest`.
    #[serde(default)]
    task: Option<String>,
}

/// The browser twin of code_chat_ask_rust.
///
/// Answered whole rather than streamed, because the browser fallback has no event channel
/// and a second streaming transport is a lot of machinery for a panel whose buttons do not
/// work here anyway -- the terminal exists only in the native window, so a browser gets the
/// answer and the commands to copy, and nothing to press.
async fn code_chat(
    State(state): State<AppState>,
    Json(req): Json<CodeChatRequest>,
) -> Result<Json<crate::code_chat::CodeReply>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let reply = tokio::task::spawn_blocking(move || {
        commands::code_chat_ask(&engine, &req.message, req.task.as_deref(), &mut |_| {})
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(reply))
}

/// The browser twin of `code_engine_run_rust`.
///
/// No deltas here, as with `code_chat`: the browser path waits for the whole answer. That is
/// a longer wait for the engine than for a chat turn, and it is the honest shape -- a second
/// channel for progress is a websocket, and the one AETHER1 has is the HUD's own.
async fn code_engine_run(
    State(state): State<AppState>,
    Json(req): Json<CodeEngineRequest>,
) -> Result<Json<commands::EngineReply>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let reply = tokio::task::spawn_blocking(move || {
        commands::code_engine_run(&engine, &req.message, req.task.as_deref(), &mut |_| {})
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(reply))
}

/// Which task a query string or a body names, if either does.
#[derive(Deserialize)]
struct TaskQuery {
    #[serde(default)]
    task: Option<String>,
}

/// One task, named in a body. `id` rather than `task` because these are about a task rather
/// than about something happening inside one.
#[derive(Deserialize)]
struct TaskRequest {
    id: String,
}

/// A new task. Its own type rather than `TaskTitleRequest` with the id left out: a create
/// that accepted an id would read as "make this one", which is not what it does, and a
/// rename that accepted a body with no id would rename whichever task was in focus.
#[derive(Deserialize)]
struct NewTaskRequest {
    #[serde(default)]
    title: String,
}

#[derive(Deserialize)]
struct TaskTitleRequest {
    id: String,
    #[serde(default)]
    title: String,
}

#[derive(Deserialize)]
struct TaskKindRequest {
    id: String,
    /// Absent, null or empty clears the kind.
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Deserialize)]
struct TaskFlagRequest {
    id: String,
    #[serde(default)]
    on: bool,
}

async fn code_chat_history(
    State(state): State<AppState>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<Vec<Value>>, (StatusCode, String)> {
    let found = tokio::task::spawn_blocking(move || {
        commands::code_chat_history(&state.engine, query.task.as_deref())
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(found))
}

async fn code_chat_clear(
    State(state): State<AppState>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || {
        commands::code_chat_clear(&state.engine, query.task.as_deref())
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// The browser twins of the task commands. Same list, same errors, same order -- the panel
/// is the same panel whichever way it was opened.
async fn code_tasks(State(state): State<AppState>) -> Json<Vec<crate::code_tasks::Listed>> {
    Json(
        tokio::task::spawn_blocking(move || commands::code_tasks_list(&state.engine))
            .await
            .expect("code_tasks panicked"),
    )
}

async fn code_journal(
    State(state): State<AppState>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<Vec<llm::ActionRecord>>, (StatusCode, String)> {
    let rows = tokio::task::spawn_blocking(move || {
        commands::code_journal(&state.engine, query.task.as_deref(), Some(100))
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct CheckpointRequest {
    reference: String,
    #[serde(default)]
    fingerprint: String,
}

async fn code_checkpoint_preview(
    State(state): State<AppState>,
    Json(req): Json<CheckpointRequest>,
) -> Result<Json<crate::code_checkpoint::Preview>, (StatusCode, String)> {
    let plan = tokio::task::spawn_blocking(move || {
        commands::code_checkpoint_preview(&state.engine, Some(&req.reference))
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(plan))
}

async fn code_checkpoint_list(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::code_checkpoint::Checkpoint>>, (StatusCode, String)> {
    let rows = tokio::task::spawn_blocking(move || commands::code_checkpoint_list(&state.engine))
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(rows))
}

async fn code_checkpoint_restore(
    State(state): State<AppState>,
    Json(req): Json<CheckpointRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let report = tokio::task::spawn_blocking(move || {
        commands::code_checkpoint_restore(&state.engine, &req.reference, &req.fingerprint)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "report": report })))
}

async fn code_task_create(
    State(state): State<AppState>,
    Json(req): Json<NewTaskRequest>,
) -> Result<Json<crate::code_tasks::Task>, (StatusCode, String)> {
    let task =
        tokio::task::spawn_blocking(move || commands::code_task_create(&state.engine, &req.title))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(task))
}

async fn code_task_focus(
    State(state): State<AppState>,
    Json(req): Json<TaskRequest>,
) -> Result<Json<crate::code_tasks::Task>, (StatusCode, String)> {
    let task =
        tokio::task::spawn_blocking(move || commands::code_task_focus(&state.engine, &req.id))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(task))
}

async fn code_task_rename(
    State(state): State<AppState>,
    Json(req): Json<TaskTitleRequest>,
) -> Result<Json<crate::code_tasks::Task>, (StatusCode, String)> {
    let task = tokio::task::spawn_blocking(move || {
        commands::code_task_rename(&state.engine, &req.id, &req.title)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(task))
}

async fn code_task_kind(
    State(state): State<AppState>,
    Json(req): Json<TaskKindRequest>,
) -> Result<Json<crate::code_tasks::Task>, (StatusCode, String)> {
    let task = tokio::task::spawn_blocking(move || {
        commands::code_task_set_kind(&state.engine, &req.id, req.kind.as_deref())
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(task))
}

/// What a task's next turn will run on, for the strip above the composer.
async fn code_task_model(
    State(state): State<AppState>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<crate::code_tasks::TaskModel>, (StatusCode, String)> {
    let chosen = tokio::task::spawn_blocking(move || {
        commands::code_task_model(&state.engine, query.task.as_deref())
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(chosen))
}

async fn code_task_brief(
    State(state): State<AppState>,
    Json(req): Json<TaskBriefRequest>,
) -> Result<Json<crate::code_tasks::Task>, (StatusCode, String)> {
    let task = tokio::task::spawn_blocking(move || {
        commands::code_task_set_brief(&state.engine, &req.id, req.brief.as_deref())
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(task))
}

/// A task's brief. `brief` left out or null clears it.
#[derive(Deserialize)]
struct TaskBriefRequest {
    id: String,
    #[serde(default)]
    brief: Option<String>,
}

async fn code_task_done(
    State(state): State<AppState>,
    Json(req): Json<TaskFlagRequest>,
) -> Result<Json<crate::code_tasks::Task>, (StatusCode, String)> {
    let task = tokio::task::spawn_blocking(move || {
        commands::code_task_set_done(&state.engine, &req.id, req.on)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(task))
}

async fn code_task_pin(
    State(state): State<AppState>,
    Json(req): Json<TaskFlagRequest>,
) -> Result<Json<crate::code_tasks::Task>, (StatusCode, String)> {
    let task = tokio::task::spawn_blocking(move || {
        commands::code_task_set_pinned(&state.engine, &req.id, req.on)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(task))
}

async fn code_task_delete(
    State(state): State<AppState>,
    Json(req): Json<TaskRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || commands::code_task_delete(&state.engine, &req.id))
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// What is waiting to run on its own, and what has already run.
#[derive(Deserialize)]
struct CodeReviewRequest {
    #[serde(default)]
    task: Option<String>,
}

async fn code_review_now(
    State(state): State<AppState>,
    Json(req): Json<CodeReviewRequest>,
) -> Result<Json<crate::code_review::Review>, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::code_review_now(&engine, req.task.as_deref()))
        .await
        .expect("code_review_now panicked")
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn code_unattended(State(state): State<AppState>) -> Json<crate::code_unattended::Board> {
    Json(
        tokio::task::spawn_blocking(move || commands::code_unattended_board(&state.engine))
            .await
            .expect("code_unattended panicked"),
    )
}

/// Sets pieces of work going on their own.
async fn code_unattended_start(
    State(state): State<AppState>,
    Json(req): Json<UnattendedRequest>,
) -> Result<Json<crate::code_unattended::Board>, (StatusCode, String)> {
    let board = tokio::task::spawn_blocking(move || {
        commands::code_unattended_start(&state.engine, &req.tasks)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(board))
}

async fn code_unattended_stop(
    State(state): State<AppState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let dropped =
        tokio::task::spawn_blocking(move || commands::code_unattended_stop(&state.engine))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "dropped": dropped })))
}

/// The pieces of work to set going, by id.
#[derive(Deserialize)]
struct UnattendedRequest {
    tasks: Vec<String>,
}

/// Breaks a goal into jobs. Creates nothing -- `code_plan_mint` does that, once the
/// operator has read the plan.
async fn code_plan(
    State(state): State<AppState>,
    Json(req): Json<PlanRequest>,
) -> Result<Json<crate::code_foreman::Plan>, (StatusCode, String)> {
    let plan = tokio::task::spawn_blocking(move || commands::code_plan(&state.engine, &req.goal))
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(plan))
}

async fn code_plan_mint(
    State(state): State<AppState>,
    Json(req): Json<MintRequest>,
) -> Result<Json<Vec<crate::code_tasks::Task>>, (StatusCode, String)> {
    let made =
        tokio::task::spawn_blocking(move || commands::code_plan_mint(&state.engine, &req.briefs))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(made))
}

/// A goal, in the operator's words.
#[derive(Deserialize)]
struct PlanRequest {
    goal: String,
}

/// The jobs the operator kept. The briefs come back from `/api/code/plan` and may have been
/// edited on the way -- they are checked again by `mint`, which is where the limits live.
#[derive(Deserialize)]
struct MintRequest {
    briefs: Vec<crate::code_foreman::Brief>,
}

/// What one piece of work is handing to the next: the drop box, newest last.
async fn code_scratch_list(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::code_scratch::Result_>>, (StatusCode, String)> {
    let all = tokio::task::spawn_blocking(move || commands::code_scratch_list(&state.engine))
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(all))
}

/// One result's content. Untrusted: whatever a model wrote inside a box.
async fn code_scratch_read(
    State(state): State<AppState>,
    Query(query): Query<ScratchReadQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let text =
        tokio::task::spawn_blocking(move || commands::code_scratch_read(&state.engine, &query.id))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "text": text })))
}

async fn code_scratch_publish(
    State(state): State<AppState>,
    Json(req): Json<ScratchPublishRequest>,
) -> Result<Json<crate::code_scratch::Result_>, (StatusCode, String)> {
    let published = tokio::task::spawn_blocking(move || {
        commands::code_scratch_publish(
            &state.engine,
            req.task.as_deref(),
            &req.name,
            &req.shape,
            &req.title,
        )
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(published))
}

async fn code_scratch_clear(
    State(state): State<AppState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let cleared = tokio::task::spawn_blocking(move || commands::code_scratch_clear(&state.engine))
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "cleared": cleared })))
}

/// One result, named in a query string.
#[derive(Deserialize)]
struct ScratchReadQuery {
    id: String,
}

/// A file in a task's own slot, and what it is. `task` left out means the one in focus.
#[derive(Deserialize)]
struct ScratchPublishRequest {
    #[serde(default)]
    task: Option<String>,
    name: String,
    shape: String,
    #[serde(default)]
    title: String,
}

#[derive(Deserialize)]
struct AgentSelectionRequest {
    selected_ids: Vec<String>,
}

#[derive(Deserialize)]
struct AgentRunRequest {
    task: String,
    selected_ids: Vec<String>,
    #[serde(default)]
    models_by_agent: std::collections::HashMap<String, String>,
    #[serde(default = "default_agent_run_mode")]
    run_mode: String,
}

fn default_agent_run_mode() -> String {
    "sequential".to_string()
}

async fn get_agents(State(state): State<AppState>) -> Json<Vec<crate::agents::Agent>> {
    let selected_ids: Option<Vec<String>> = state
        .engine
        .db()
        .get_setting("selected_agent_ids")
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value(value).ok());
    Json(crate::agents::get_agents(selected_ids))
}

async fn set_agent_selection(
    State(state): State<AppState>,
    Json(req): Json<AgentSelectionRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let valid: std::collections::HashSet<String> = crate::agents::built_in_agents()
        .into_iter()
        .map(|agent| agent.id)
        .collect();
    if let Some(id) = req.selected_ids.iter().find(|id| !valid.contains(*id)) {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("Unknown Agent Browser profile: {id}"),
        ));
    }
    state
        .engine
        .db()
        .set_setting("selected_agent_ids", &serde_json::json!(req.selected_ids))
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("could not save selection: {e}"),
            )
        })?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn run_agents(
    State(state): State<AppState>,
    Json(req): Json<AgentRunRequest>,
) -> Result<Json<Vec<commands::AgentAnalysis>>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let result = tokio::task::spawn_blocking(move || {
        commands::code_agents_ask(
            &engine,
            &req.task,
            &req.selected_ids,
            &req.models_by_agent,
            &req.run_mode,
        )
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(result))
}

/// Browser-transport twin of code_set_level_rust.
async fn code_level(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    // The level *is* the boundary: `Level::Unrestricted` applies
    // `code_sandbox::UNCONFINED_SETTING` through `Level::apply`, so this route reaches the
    // same switch `/api/settings` refuses. Gating one door and not the other would have
    // made that refusal decorative -- found by review on the first version of this change,
    // which did exactly that.
    owner_only(&caller, "Changing the autonomy level")?;
    let level = body
        .get("level")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let report =
        tokio::task::spawn_blocking(move || commands::code_set_level(&state.engine, &level))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(report))
}

/// Browser-transport twin of code_net_status_rust -- the domain policy, plus whatever is
/// waiting on an answer. Polled by both the Settings page and the HUD, and polling it is
/// what tells the proxy somebody is there to be asked.
/// What AETHER CODE will actually do. Read-only; see code_effective.rs.
async fn code_effective(
    State(state): State<AppState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let report =
        tokio::task::spawn_blocking(move || commands::code_effective_report(&state.engine))
            .await
            .map_err(internal_error)?;
    Ok(Json(report))
}

/// Browser-transport twin of code_policy_pending_rust: accept or discard what the project's
/// policy file proposes.
async fn code_policy_pending(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    // Accepting a project's proposed policy is an approval, and approvals are the owner's.
    owner_only(&caller, "Accepting a project's policy")?;
    let accept = body.get("accept").and_then(Value::as_bool).ok_or((
        StatusCode::BAD_REQUEST,
        "say whether to accept: {\"accept\": true} or {\"accept\": false}".to_string(),
    ))?;
    let report =
        tokio::task::spawn_blocking(move || commands::code_policy_pending(&state.engine, accept))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(report))
}

async fn code_net(State(state): State<AppState>) -> Result<Json<Value>, (StatusCode, String)> {
    let status = tokio::task::spawn_blocking(move || commands::code_net_status(&state.engine))
        .await
        .map_err(internal_error)?;
    Ok(Json(status))
}

/// Reads the one `domain` field these three share.
fn domain_of(body: &Value) -> String {
    body.get("domain")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

async fn code_net_allow(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    owner_only(&caller, "Letting the sandbox reach a host")?;
    let domain = domain_of(&body);
    let status =
        tokio::task::spawn_blocking(move || commands::code_net_allow(&state.engine, &domain))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(status))
}

async fn code_net_forget(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    owner_only(&caller, "Changing which hosts the sandbox may reach")?;
    let domain = domain_of(&body);
    let status =
        tokio::task::spawn_blocking(move || commands::code_net_forget(&state.engine, &domain))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(status))
}

/// Browser-transport twin of code_net_decide_rust: the HUD card's answer.
async fn code_net_decide(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    // The card that decides whether a sandboxed command reaches a host it asked for. Its
    // `project` answer writes that host into the policy, and even `once` lets the workspace
    // out to somewhere a web page may have chosen -- so it is an approval, and a member who
    // approves nothing does not approve this either.
    owner_only(&caller, "Deciding whether the sandbox may reach a host")?;
    let id = body
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let decision = body
        .get("decision")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let report = tokio::task::spawn_blocking(move || {
        commands::code_net_decide(&state.engine, &id, &decision)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(report))
}

async fn code_net_clear(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Result<Json<Value>, (StatusCode, String)> {
    owner_only(&caller, "Clearing the sandbox's refused hosts")?;
    let status =
        tokio::task::spawn_blocking(move || commands::code_net_clear_denied(&state.engine))
            .await
            .map_err(internal_error)?;
    Ok(Json(status))
}

async fn voice_advice(State(state): State<AppState>) -> Json<crate::voice_setup::VoiceAdvice> {
    Json(
        tokio::task::spawn_blocking(move || commands::voice_advice(&state.engine))
            .await
            .expect("voice_advice panicked"),
    )
}

/// Browser-transport twin of test_speech_rust. The page has no file paths, so the audio
/// comes back as a URL under /api/audio like every other piece of speech here.
async fn test_speech(State(state): State<AppState>) -> Json<serde_json::Value> {
    let outcome = tokio::task::spawn_blocking(move || commands::test_speech(&state.engine))
        .await
        .expect("test_speech panicked");
    Json(match outcome {
        Ok((path, mut report)) => {
            if let Some(file_name) = path.file_name() {
                report["audio_url"] =
                    serde_json::json!(format!("/api/audio/{}", file_name.to_string_lossy()));
            }
            report
        }
        Err(report) => report,
    })
}

async fn system_voices() -> Json<serde_json::Value> {
    Json(commands::available_system_voices())
}

async fn uninstall_managed_piper() -> Json<serde_json::Value> {
    Json(commands::uninstall_managed_piper())
}

#[derive(Deserialize)]
struct SystemVoiceRequest {
    voice: String,
}

async fn test_system_voice(
    State(state): State<AppState>,
    Json(request): Json<SystemVoiceRequest>,
) -> Json<serde_json::Value> {
    let outcome = tokio::task::spawn_blocking(move || {
        commands::test_system_voice(&state.engine, &request.voice)
    })
    .await
    .expect("test_system_voice panicked");
    Json(match outcome {
        Ok((path, mut report)) => {
            if let Some(file_name) = path.file_name() {
                report["audio_url"] =
                    serde_json::json!(format!("/api/audio/{}", file_name.to_string_lossy()));
            }
            report
        }
        Err(report) => report,
    })
}

#[derive(Deserialize)]
struct PullQuery {
    model_name: Option<String>,
}

async fn pull_model(
    State(state): State<AppState>,
    Query(q): Query<PullQuery>,
) -> Json<model_scanner::PullResult> {
    let name = q.model_name.unwrap_or_default();
    let engine = state.engine.clone();
    Json(
        tokio::task::spawn_blocking(move || commands::pull_model(&engine, name))
            .await
            .expect("pull_model panicked"),
    )
}

#[derive(Deserialize)]
struct DownloadQuery {
    model_name: Option<String>,
    endpoint: Option<String>,
}

async fn start_download(
    State(state): State<AppState>,
    Query(q): Query<DownloadQuery>,
) -> Json<serde_json::Value> {
    let engine = state.engine.clone();
    let name = q.model_name.unwrap_or_default();
    let endpoint = q.endpoint.unwrap_or_default();
    Json(
        tokio::task::spawn_blocking(move || commands::start_download(&engine, name, endpoint))
            .await
            .expect("start_download panicked"),
    )
}

// Read-only, and the one route here polled on a timer -- it reads a map in memory and
// touches neither the database nor the network, so a bar on screen costs nothing.
async fn download_status() -> Json<serde_json::Value> {
    Json(commands::download_status())
}

async fn forget_download(Query(q): Query<DownloadQuery>) -> Json<serde_json::Value> {
    Json(commands::forget_download(q.model_name.unwrap_or_default()))
}

#[derive(Deserialize)]
struct VoiceQuery {
    voice: Option<String>,
}

/* The panel's status line asked `graft_version_rust` and told a browser "requires Tauri",
which left the served copy unable to say whether Graft was there -- and now unable to say
whether an install worked. Same command behind both doors, the rule the model picker was
fixed to follow in #251. */
async fn graft_version() -> Json<serde_json::Value> {
    Json(match commands::graft_version() {
        Ok(value) => value,
        Err(message) => serde_json::json!({ "installed": false, "message": message }),
    })
}

async fn start_graft_install(State(state): State<AppState>) -> Json<serde_json::Value> {
    let engine = state.engine.clone();
    Json(
        tokio::task::spawn_blocking(move || commands::start_graft_install(&engine))
            .await
            .expect("start_graft_install panicked"),
    )
}

async fn graft_install_status() -> Json<serde_json::Value> {
    Json(commands::graft_install_status())
}

async fn forget_graft_install() -> Json<serde_json::Value> {
    Json(commands::forget_graft_install())
}

async fn voice_catalogue() -> Json<serde_json::Value> {
    Json(commands::voice_catalogue())
}

async fn start_voice_download(
    State(state): State<AppState>,
    Query(q): Query<VoiceQuery>,
) -> Json<serde_json::Value> {
    let engine = state.engine.clone();
    let voice = q.voice.unwrap_or_default();
    Json(
        tokio::task::spawn_blocking(move || commands::start_voice_download(&engine, voice))
            .await
            .expect("start_voice_download panicked"),
    )
}

async fn voice_download_status() -> Json<serde_json::Value> {
    Json(commands::voice_download_status())
}

async fn forget_voice_download(Query(q): Query<VoiceQuery>) -> Json<serde_json::Value> {
    Json(commands::forget_voice_download(q.voice.unwrap_or_default()))
}

/// The songs `compose_song` has saved, newest first.
///
/// Each one is read for its title and shape rather than listed by filename: a song is
/// something the operator picks from a list, and "night-shift" says less than "Night shift,
/// 4 bars at 92 bpm". A score that cannot be read is left out rather than listed as broken
/// -- the file it was compiled from is still there, and the companion can compile it again.
async fn songs() -> Json<serde_json::Value> {
    Json(crate::tools::compose::list())
}

/// One song's score, for the player.
///
/// The name is checked by the same function `compose_song` writes under rather than
/// trusted and joined: this is a path built out of something that arrived over HTTP, and
/// `get_audio` further down is here because that exact shape needed fixing once.
async fn song_score(Path(name): Path<String>) -> Result<Json<serde_json::Value>, StatusCode> {
    crate::tools::compose::clean_name(&name).map_err(|_| StatusCode::BAD_REQUEST)?;
    let score = crate::tools::compose::score_of(&name).map_err(|_| StatusCode::NOT_FOUND)?;
    Ok(Json(score))
}

/// Writes one song out as an audio file, for the button beside it in Settings.
///
/// Spawned off the request thread: the render starts `node` and a minute of music takes real
/// seconds of synthesis, and this server answers telemetry on the same runtime.
async fn export_song(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<ExportQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    /* A name that cannot be a song's name is a bad request rather than a song that is not
    here, and it is answered before anything is started -- the same refusal `song_score`
    makes, out of the same function, so the three routes cannot drift apart. */
    let name = crate::tools::compose::clean_name(&name).map_err(|_| StatusCode::BAD_REQUEST)?;
    let engine = state.engine.clone();
    let repeats = q.repeats.unwrap_or(1);
    let done = tokio::task::spawn_blocking(move || {
        crate::tools::compose::render_song(&name, repeats, engine.db())
    })
    .await
    .expect("render_song panicked");
    Ok(match done {
        Ok(rendered) => {
            let mut body = rendered.as_json();
            body["ok"] = serde_json::Value::Bool(true);
            Json(body)
        }
        // A song that is not on this machine, or a render that failed: the reason is the
        // point of the answer, so it is carried rather than turned into a status code.
        Err(error) => Json(serde_json::json!({ "ok": false, "error": error })),
    })
}

#[derive(Deserialize)]
struct ExportQuery {
    repeats: Option<u64>,
}

/// The audio file of one song, as a download.
///
/// The point of this route is the paired phone or laptop: on the machine Aurora runs on the
/// path is enough, but a device that reached the song list over the network cannot open a
/// path on someone else's disk, and the whole reason the file exists is to be sent to
/// somebody. Read-only, and it renders nothing -- a file that has not been written yet is a
/// 404, and the export route is what writes it.
///
/// The name is checked against the rule `compose_song` writes under, like `song_score` above.
async fn song_audio(Path(name): Path<String>) -> Result<Response, StatusCode> {
    let name = crate::tools::compose::clean_name(&name).map_err(|_| StatusCode::BAD_REQUEST)?;
    let dir = crate::tools::compose::root().ok_or(StatusCode::NOT_FOUND)?;
    // The smaller file first: it is the one somebody can actually send.
    let (path, kind) = match dir.join(format!("{name}.mp3")) {
        mp3 if mp3.exists() => (mp3, "audio/mpeg"),
        _ => (dir.join(format!("{name}.wav")), "audio/wav"),
    };
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("song.wav")
        .to_string();
    Response::builder()
        .header(header::CONTENT_TYPE, kind)
        // An attachment rather than something to play in the tab: this route exists so the
        // file can be kept.
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .body(Body::from(bytes))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn audio_devices() -> Json<serde_json::Value> {
    Json(
        tokio::task::spawn_blocking(commands::audio_devices)
            .await
            .expect("audio_devices panicked"),
    )
}

// The desktop's own light/dark setting and accent colour. Exposed over HTTP as well as IPC
// because the browser fallback needs it more than the native app does, not less: a page
// served to a browser has `prefers-color-scheme` and no way at all to ask for the accent.
//
// Spawned off the request thread because every probe behind it runs a short-lived process
// (powershell, gdbus, defaults) that is free to be slow.
async fn desktop_theme() -> Json<serde_json::Value> {
    Json(
        tokio::task::spawn_blocking(commands::desktop_theme)
            .await
            .expect("desktop_theme panicked"),
    )
}

// Spawns the `ollama` already installed on this machine, with a fixed argument and no
// shell. Exposed here as well as over IPC because the browser fallback hits the same dead
// end as the native app does -- a server that is installed, not running, and nothing able
// to start it. Same class of action as pull-model, which has spawned that binary all along.
async fn start_local_server(State(state): State<AppState>) -> Json<serde_json::Value> {
    let engine = state.engine.clone();
    Json(
        tokio::task::spawn_blocking(move || commands::start_local_server(&engine))
            .await
            .expect("start_local_server panicked"),
    )
}

#[derive(Deserialize)]
struct LimitQuery {
    limit: Option<u32>,
    session_id: Option<String>,
}

async fn get_messages(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<LimitQuery>,
) -> Result<Json<Vec<llm::Message>>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let rows = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::get_messages(&engine, q.limit, q.session_id)
    })
    .await
    .map_err(internal_error)?
    // A refused conversation id is the caller's mistake, not the server's.
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(rows))
}

/// Whether this conversation was left mid-turn, and what its tools had already done.
async fn get_interrupted_turn(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<LimitQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::interrupted_turn(&engine, q.session_id)
    })
    .await
    .map_err(internal_error)?
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// The browser twin of `resume_interrupted_turn_rust`: waits for the whole answer, as
/// `resume_after_action` does, for the same reason. Only the conversation's own space can
/// carry it on -- the key is derived from the caller, so there is no way to name another's.
async fn resume_interrupted_turn(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<LimitQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::resume_interrupted_turn(&engine, q.session_id, &mut |_| {}, &mut |_| {})
    })
    .await
    .map_err(internal_error)?
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn clear_messages(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<LimitQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::clear_messages(&engine, q.session_id)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "status": "cleared" })))
}

#[derive(Deserialize)]
struct SessionBody {
    session_id: Option<String>,
    title: Option<String>,
}

/// Who is asking, and what that lets them do.
///
/// Every page in the interface was written when the answer was "the operator", and several
/// of them still assume it: a member's phone draws the owner's consent cards and a kitchen
/// screen offers a Save button that cannot save. This is the one read that lets a page know
/// better before it offers something that will be refused.
///
/// Readable by anybody, because the answer is about the caller and tells them nothing they
/// could not find out by trying.
async fn whoami(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Json<serde_json::Value> {
    let mut who = members::whoami(&caller);
    // A child's or teen's own screen says their messages are checked, so it says so before
    // they find out from a held message. The age group comes from the database, which
    // `members::whoami` does not read.
    let group = match &caller {
        members::Caller::Member(member) => state.engine.db().age_group(&member.id),
        members::Caller::Shared { .. } => members::AgeGroup::Adult,
    };
    who["age_group"] = serde_json::json!(group);
    Json(who)
}

/// Who lives here.
///
/// Readable by anybody who got through the door, including a shared screen: a household
/// list is not a secret from the household, and the kitchen screen has to be able to show
/// whose turn it is to do something. Nothing here is a credential -- see `members::new_id`.
async fn list_members(State(state): State<AppState>) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    // With each member's age group, so Household can draw it. An age group is not a
    // secret from the household any more than a name is.
    tokio::task::spawn_blocking(move || commands::household(&engine))
        .await
        .map_err(internal_error)?
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

#[derive(Deserialize)]
struct MemberName {
    name: String,
}

#[derive(Deserialize)]
struct MemberId {
    id: String,
}

#[derive(Deserialize)]
struct MemberRename {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct MemberAuthority {
    id: String,
    authority: members::Authority,
}

/// Adds somebody to the household. The owner's call, and the new member can approve
/// nothing until the owner says otherwise -- `MemoryDb::add_member` does not take an
/// authority for exactly that reason.
async fn add_member(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<MemberName>,
) -> Result<Json<members::Member>, (StatusCode, String)> {
    the_owner_alone(&caller, "Adding somebody to the household")?;
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || engine.db().add_member(&req.name))
        .await
        .map_err(internal_error)?
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn rename_member(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<MemberRename>,
) -> Result<StatusCode, (StatusCode, String)> {
    the_owner_alone(&caller, "Renaming somebody")?;
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || engine.db().rename_member(&req.id, &req.name))
        .await
        .map_err(internal_error)?
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Changes what a member may do.
///
/// `MemoryDb::set_member_authority` refuses the *owner's own row*, so no call can leave the
/// house without somebody who can approve things. It does **not** refuse raising another
/// member to `Authority::Owner`, and an earlier version of this comment said it did.
///
/// The Household pane has a control on this route, and it offers two of the three values:
/// a member can be made an `Admin` and taken back down. A second `Owner` is reachable by a
/// request and by nothing a person can tap. That is still the right shape now that an admin
/// runs the machine, because the one thing the owner has left is deciding who lives here --
/// a button that hands *that* away as a side effect of promoting somebody would be a
/// different decision from the one that was made, and it is not this route's to make.
async fn set_member_authority(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<MemberAuthority>,
) -> Result<StatusCode, (StatusCode, String)> {
    the_owner_alone(&caller, "Changing what somebody may do")?;
    // A child or a teen is never raised to admin; the window refuses the same way.
    commands::may_take_authority(&state.engine, &req.id, req.authority)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let engine = state.engine.clone();
    let changed = tokio::task::spawn_blocking(move || {
        engine.db().set_member_authority(&req.id, req.authority)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if changed {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err((
            StatusCode::BAD_REQUEST,
            "no such member, or that is the owner's own row".to_string(),
        ))
    }
}

/// Takes somebody out of the household. Their conversations and memories stay -- see
/// `MemoryDb::remove_member` for why that is deliberate rather than unfinished.
async fn remove_member(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<MemberId>,
) -> Result<StatusCode, (StatusCode, String)> {
    the_owner_alone(&caller, "Removing somebody from the household")?;
    let engine = state.engine.clone();
    let removed = tokio::task::spawn_blocking(move || engine.db().remove_member(&req.id))
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if removed {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err((
            StatusCode::BAD_REQUEST,
            "no such member, or that is the owner".to_string(),
        ))
    }
}

#[derive(Deserialize)]
struct DeviceOwnerRequest {
    /// The device's short id, as `aether1 devices` lists it.
    device: String,
    /// Whose it is now. Absent means the owner's own.
    #[serde(default)]
    member: Option<String>,
    /// Whether it is a shared screen rather than one person's. Wins over `member`, because
    /// a request that says both is a request whose intent cannot be read, and the reading
    /// that grants less is the one to take.
    #[serde(default)]
    shared: bool,
}

/// Records whose a paired device is.
///
/// The only way a device can be raised from shared to somebody's, and it is the owner's
/// call made about the device rather than by it. A device cannot say whose it is: see
/// `pair`, where declaring yourself *shared* is allowed precisely because it asks for less.
async fn set_device_owner(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<DeviceOwnerRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    the_owner_alone(&caller, "Saying whose a device is")?;
    let owner = if req.shared {
        serve_auth::DeviceOwner::Shared
    } else {
        match req.member {
            Some(id) => {
                // A device pointed at a member who does not exist would resolve to a
                // shared device anyway, which is safe but silently not what was asked.
                let known = state
                    .engine
                    .db()
                    .member(&id)
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
                if known.is_none() {
                    return Err((StatusCode::BAD_REQUEST, "no such member".to_string()));
                }
                serve_auth::DeviceOwner::Member(id)
            }
            None => serve_auth::DeviceOwner::Owner,
        }
    };
    let auth = serve_auth::open_devices().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if auth
        .set_device_owner(&req.device, owner)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err((StatusCode::BAD_REQUEST, "no such device".to_string()))
    }
}

/// Refuses anybody who may not change what the machine will do -- the owner and, since
/// Trident's call, an admin. In the words `members::refusal` chooses.
fn owner_only(caller: &members::Caller, what: &str) -> Result<(), (StatusCode, String)> {
    if caller.may_write_settings() {
        return Ok(());
    }
    Err((StatusCode::FORBIDDEN, members::refusal(caller, what)))
}

/// Refuses anybody but the owner for the handful of calls that decide **who lives here**.
///
/// Kept apart from `owner_only` rather than folded into it, because the two now admit
/// different people and the difference is the entire remaining meaning of the `Owner` rung.
/// An admin runs the machine; the owner decides who may run it. The two directions an admin
/// could otherwise take the house away from the person whose house it is are making more
/// admins, and `revoke` with `id: "all"`, which cuts off every paired device at once.
#[derive(Deserialize)]
struct MemberAge {
    id: String,
    group: members::AgeGroup,
}

/// Marks a member as an adult, a teen or a child. The owner's call: it decides whose
/// messages are checked and whose conversations the owner can read.
async fn set_member_age(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<MemberAge>,
) -> Result<StatusCode, (StatusCode, String)> {
    the_owner_alone(&caller, "Saying how old somebody is")?;
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::set_age_group(&engine, &req.id, req.group))
        .await
        .map_err(internal_error)?
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct MemberSharing {
    id: String,
    shares: bool,
}

/// Says whether somebody shares the household's companion. The owner's call, for the reason
/// `commands::set_shares_aurora` gives: it decides whose companion is whose.
async fn set_member_shares(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<MemberSharing>,
) -> Result<StatusCode, (StatusCode, String)> {
    the_owner_alone(&caller, "Saying who shares a companion")?;
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::set_shares_aurora(&engine, &req.id, req.shares))
        .await
        .map_err(internal_error)?
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// The house rules, and which local model would check against them now. Readable by the
/// whole household: a teen whose messages are checked can see what they are checked for.
async fn house_rules(State(state): State<AppState>) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    // Blocking: looking for a running model probes the machine's ports.
    tokio::task::spawn_blocking(move || commands::house_rules(&engine))
        .await
        .map_err(internal_error)
        .map(Json)
}

#[derive(Deserialize)]
struct HouseRules {
    rules: Vec<String>,
}

async fn save_house_rules(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<HouseRules>,
) -> Result<Json<Value>, (StatusCode, String)> {
    the_owner_alone(&caller, "Changing the house rules")?;
    commands::save_house_rules(&state.engine, req.rules)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// What the house-rule check found. The owner's alone: a teen's flag goes to the owner and
/// to nobody else in the house.
async fn household_flags(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Result<Json<Value>, (StatusCode, String)> {
    the_owner_alone(&caller, "Reading the house-rule flags")?;
    commands::household_flags(&state.engine)
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

#[derive(Deserialize)]
struct FlagId {
    id: i64,
}

async fn dismiss_household_flag(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<FlagId>,
) -> Result<StatusCode, (StatusCode, String)> {
    the_owner_alone(&caller, "Dismissing a house-rule flag")?;
    commands::dismiss_flag(&state.engine, req.id)
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct ChildQuery {
    id: String,
    session: Option<String>,
    name: Option<String>,
}

/// A child's conversations and notes, for the owner. The owner check is here, on the door;
/// the child check is `spaces::Speaking::for_child`, which refuses a teen's or an adult's.
async fn child_sessions(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<ChildQuery>,
) -> Result<Json<Vec<llm::SessionSummary>>, (StatusCode, String)> {
    the_owner_alone(&caller, "Reading a child's conversations")?;
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::child_sessions(&engine, &q.id))
        .await
        .map_err(internal_error)?
        .map(Json)
        .map_err(|e| (StatusCode::FORBIDDEN, e))
}

async fn child_messages(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<ChildQuery>,
) -> Result<Json<Vec<llm::Message>>, (StatusCode, String)> {
    the_owner_alone(&caller, "Reading a child's conversations")?;
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::child_messages(&engine, &q.id, q.session))
        .await
        .map_err(internal_error)?
        .map(Json)
        .map_err(|e| (StatusCode::FORBIDDEN, e))
}

async fn child_notes(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<ChildQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    the_owner_alone(&caller, "Reading a child's notes")?;
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::child_notes(&engine, &q.id))
        .await
        .map_err(internal_error)?
        .map(|notes| Json(serde_json::json!(notes)))
        .map_err(|e| (StatusCode::FORBIDDEN, e))
}

async fn child_note(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<ChildQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    the_owner_alone(&caller, "Reading a child's notes")?;
    let name = q.name.unwrap_or_default();
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::child_note(&engine, &q.id, &name))
        .await
        .map_err(internal_error)?
        .map(|note| Json(serde_json::json!(note)))
        .map_err(|e| (StatusCode::FORBIDDEN, e))
}

fn the_owner_alone(caller: &members::Caller, what: &str) -> Result<(), (StatusCode, String)> {
    if caller.may_change_the_household() {
        return Ok(());
    }
    Err((StatusCode::FORBIDDEN, members::refusal(caller, what)))
}

async fn list_sessions(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Result<Json<Vec<llm::SessionSummary>>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let rows = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::list_sessions(&engine)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(rows))
}

/// Mints an id and writes nothing. Deliberately a POST even though it has no side effect
/// on the database, because it is not idempotent -- asking twice is asking for two
/// conversations -- and a GET that returns something different every time is a trap for
/// every cache between here and the page.
async fn new_session() -> Json<Value> {
    Json(serde_json::json!({ "session_id": commands::new_session() }))
}

async fn rename_session(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<SessionBody>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let title = req.title.unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::rename_session(&engine, req.session_id, title)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "status": "renamed" })))
}

async fn delete_session(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<SessionBody>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let id = req.session_id.unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::delete_session(&engine, id)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "status": "deleted" })))
}

#[derive(Deserialize)]
struct RewindBody {
    session_id: String,
    keep_count: usize,
}

async fn rewind_session(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<RewindBody>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let removed = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::rewind_session(&engine, req.session_id, req.keep_count)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(
        serde_json::json!({ "status": "rewound", "removed": removed }),
    ))
}

async fn undo_rewind_session(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(req): Json<SessionBody>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let id = req.session_id.unwrap_or_default();
    let restored = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::undo_rewind_session(&engine, id)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(
        serde_json::json!({ "status": "restored", "restored": restored }),
    ))
}

#[derive(Deserialize)]
struct RequestListQuery {
    session_id: Option<String>,
    limit: Option<u32>,
}

async fn list_model_requests(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(query): Query<RequestListQuery>,
) -> Result<Json<Vec<llm::ModelRequestRecord>>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let records = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::list_model_requests(&engine, query.session_id, query.limit)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(records))
}

async fn reset_benchmarks(
    State(state): State<AppState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::reset_benchmarks(&engine))
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "status": "cleared" })))
}

/// Opens the vault folder in the file manager on this machine -- see commands::
/// open_vault_folder for why that's the server's desktop rather than the requester's,
/// under `--lan`.
async fn open_vault_folder(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::open_vault_folder(&engine)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "status": "opened" })))
}

/// The reader's four routes. All read-only, and all bound by the same rule as the rest of
/// the server: over `--lan` they are behind the pairing token, and they can no more reach
/// outside the vault folder than the companion's own tools can -- vault::reader checks
/// every name it is handed, both for its shape and, after canonicalising, for where it
/// actually lands.
async fn connectors_list(State(state): State<AppState>) -> Json<Vec<crate::connectors::Server>> {
    let engine = state.engine.clone();
    Json(
        tokio::task::spawn_blocking(move || commands::connectors(&engine))
            .await
            .unwrap_or_default(),
    )
}

async fn connectors_save(
    State(state): State<AppState>,
    Json(servers): Json<Vec<crate::connectors::Server>>,
) -> Result<Json<Vec<crate::connectors::Server>>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let saved = tokio::task::spawn_blocking(move || commands::save_connectors(&engine, servers))
        .await
        .map_err(internal_error)?
        // A name that is not a name, a missing command, two connectors sharing a name: all
        // of them are the caller's mistake rather than the server's.
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(saved))
}

#[derive(Deserialize)]
struct ConnectorName {
    name: String,
}

/// Starts one connector and asks it what it offers.
///
/// Deliberately a request of its own rather than something saving a connector does for
/// you: starting somebody else's program is an act, and it happens when the operator
/// presses the button that says so.
async fn connectors_check(
    State(state): State<AppState>,
    Json(body): Json<ConnectorName>,
) -> Result<Json<crate::connectors::Server>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let server =
        tokio::task::spawn_blocking(move || commands::probe_connector(&engine, &body.name))
            .await
            .map_err(internal_error)?
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(server))
}

async fn connectors_recipes(
    State(state): State<AppState>,
) -> Json<Vec<crate::connectors::recipes::RecipeView>> {
    let engine = state.engine.clone();
    Json(
        tokio::task::spawn_blocking(move || commands::connector_recipes(&engine))
            .await
            .unwrap_or_default(),
    )
}

#[derive(Deserialize)]
struct ConnectorRecipeAdd {
    id: String,
    folder: Option<String>,
}

/// Adds a connector from a recipe and asks it what it offers. A request of its own for the
/// same reason `connectors_check` is: it starts somebody else's program.
async fn connectors_recipe_add(
    State(state): State<AppState>,
    Json(body): Json<ConnectorRecipeAdd>,
) -> Result<Json<crate::connectors::Server>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let server = tokio::task::spawn_blocking(move || {
        commands::add_connector_recipe(&engine, &body.id, body.folder.as_deref())
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(server))
}

#[derive(Deserialize)]
struct ConnectorAllow {
    name: String,
    tool: String,
    allowed: bool,
}

async fn connectors_allow(
    State(state): State<AppState>,
    Json(body): Json<ConnectorAllow>,
) -> Result<Json<crate::connectors::Server>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let server = tokio::task::spawn_blocking(move || {
        commands::allow_connector_tool(&engine, &body.name, &body.tool, body.allowed)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(server))
}

#[derive(Deserialize)]
struct ConnectorTry {
    name: String,
    tool: String,
    #[serde(default)]
    arguments: serde_json::Value,
}

async fn connectors_try(
    State(state): State<AppState>,
    Json(body): Json<ConnectorTry>,
) -> Result<Json<crate::connectors::Attempt>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let attempt = tokio::task::spawn_blocking(move || {
        commands::try_connector_tool(&engine, &body.name, &body.tool, &body.arguments)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(attempt))
}

async fn vault_notes(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Json<Vec<vault::reader::NoteSummary>> {
    let engine = state.engine.clone();
    Json(
        tokio::task::spawn_blocking(move || {
            let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
            commands::vault_notes(&engine)
        })
        .await
        .unwrap_or_default(),
    )
}

#[derive(Deserialize)]
struct NoteQuery {
    name: String,
}

async fn vault_note(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<NoteQuery>,
) -> Result<Json<vault::reader::NoteView>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let view = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::vault_note(&engine, &q.name)
    })
    .await
    .map_err(internal_error)?
    // A refused name is the caller's mistake, not the server's: 404 rather than 500,
    // and the same answer whether the note is missing or the path was never allowed,
    // so a probe cannot use the difference to map the disk.
    .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    Ok(Json(view))
}

#[derive(Deserialize)]
struct SaveNote {
    name: String,
    content: String,
}

/// The operator saving one of their own notes from the Memories pane.
///
/// A POST, so it is covered by `refuse_foreign_pages` the same way every other write here
/// is: a page on another site cannot send one without an Origin that gives it away, and
/// `--lan` is behind the pairing token. What it is *not* behind is the tool consent path,
/// and `vault::save_note` says at length why that is right rather than an oversight.
async fn vault_save_note(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<SaveNote>,
) -> Result<Json<vault::Saved>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let saved = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::vault_save_note(&engine, &body.name, &body.content)
    })
    .await
    .map_err(internal_error)?
    // A refused name or an oversized note is the caller's mistake, and saying which keeps
    // the pane able to show the operator why their save did not take.
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(saved))
}

#[derive(Deserialize)]
struct UndoNote {
    name: String,
}

/// Puts back what the last save replaced.
async fn vault_restore_note(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<UndoNote>,
) -> Result<Json<vault::Saved>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let saved = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::vault_restore_note(&engine, &body.name)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(saved))
}

/// The operator keeping a note as it is on disk after it was changed outside the app. Sealed
/// as theirs from then on. A POST behind the same Origin and pairing rules as every other
/// write here, and `Speaking::for_caller` points it at the caller's own vault.
async fn vault_seal_accept(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<UndoNote>,
) -> Result<StatusCode, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::vault_seal_accept(&engine, &body.name)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(StatusCode::NO_CONTENT)
}

/// The operator putting back the sealed copy of a note changed outside the app.
async fn vault_seal_restore(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<UndoNote>,
) -> Result<StatusCode, (StatusCode, String)> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::vault_seal_restore(&engine, &body.name)
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct RelatedQuery {
    note: String,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    depth: Option<u32>,
}

/// Which notes are near this one, or how two notes connect when `to` is given.
async fn vault_related(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(q): Query<RelatedQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let answer = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        match q.to {
            Some(ref to) if !to.trim().is_empty() => commands::vault_between(&engine, &q.note, to)
                .map(|route| serde_json::json!({ "route": route })),
            _ => commands::vault_related(&engine, &q.note, q.depth.unwrap_or(2))
                .and_then(|found| serde_json::to_value(found).map_err(|e| e.to_string())),
        }
    })
    .await
    .map_err(internal_error)?
    // A name no note matches is the caller's mistake, and the answer is the same whether
    // the note is missing or never existed -- the same reasoning as `vault_note`.
    .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    Ok(Json(answer))
}

async fn vault_graph(State(state): State<AppState>, CallerOf(caller): CallerOf) -> Json<Value> {
    let engine = state.engine.clone();
    let graph = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::vault_graph(&engine)
    })
    .await;
    Json(match graph {
        Ok(g) => serde_json::to_value(g).unwrap_or_else(|_| serde_json::json!({})),
        Err(_) => serde_json::json!({}),
    })
}

async fn vault_review(State(state): State<AppState>, CallerOf(caller): CallerOf) -> Json<Value> {
    let engine = state.engine.clone();
    let review = tokio::task::spawn_blocking(move || {
        let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
        commands::vault_review(&engine)
    })
    .await;
    Json(match review {
        Ok(r) => serde_json::to_value(r).unwrap_or_else(|_| serde_json::json!({})),
        Err(_) => serde_json::json!({}),
    })
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn vault_search(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Query(sq): Query<SearchQuery>,
) -> Json<Value> {
    let engine = state.engine.clone();
    Json(
        tokio::task::spawn_blocking(move || {
            let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
            commands::vault_search(&engine, &sq.q)
        })
        .await
        .unwrap_or_else(|_| serde_json::json!({})),
    )
}

async fn get_settings(State(state): State<AppState>) -> Json<Value> {
    let engine = state.engine.clone();
    Json(
        tokio::task::spawn_blocking(move || commands::get_settings(&engine))
            .await
            .unwrap_or(serde_json::json!({})),
    )
}

async fn save_settings(
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    // The owner's alone, and not because settings are precious. `/api/settings` reaches
    // every security switch the Settings pane can save, `code_run_unconfined` among them,
    // so a member who can write a setting can take the sandbox away from the coding agent.
    // The allowlist from #304 decided *which* keys a request may write; this decides *who*
    // may write one, and they are different questions -- neither closes the other.
    if !caller.may_write_settings() {
        return Err((
            StatusCode::FORBIDDEN,
            members::refusal(&caller, "Changing settings"),
        ));
    }
    let settings = body.get("settings").cloned().unwrap_or(body);
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || commands::save_settings(&engine, settings))
        .await
        .map_err(internal_error)?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "status": "saved" })))
}

async fn get_audio(Path(filename): Path<String>) -> Result<Response, StatusCode> {
    // Basename-only, matching Python's os.path.basename(filename) sanitization -- refuses
    // to let a crafted filename (e.g. "../../etc/passwd") escape audio_cache/.
    let safe_name = std::path::Path::new(&filename)
        .file_name()
        .ok_or(StatusCode::BAD_REQUEST)?;
    let path = project_root()
        .join("backend")
        .join("audio_cache")
        .join(safe_name);
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    // The local engine writes wav, the cloud one mp3; serving both as audio/mpeg makes
    // some browsers refuse to play the wav.
    let content_type = match path.extension().and_then(|e| e.to_str()) {
        Some("wav") => "audio/wav",
        _ => "audio/mpeg",
    };
    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(bytes))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// Streaming chat, the browser fallback's counterpart to the Tauri path's `chat-delta`
/// events. A WebSocket rather than SSE because the socket plumbing is already here for
/// telemetry, and because the client sends the prompt on the same connection it reads the
/// reply from.
///
/// Protocol: the client sends one JSON message shaped like POST /api/chat, and receives a
/// stream of {"type":"delta","delta":...} messages followed by exactly one
/// {"type":"done", reply, agent_name, audio_url, session_id} -- the same object /api/chat
/// returns -- or {"type":"error","error":...}. The socket then closes.
#[derive(Deserialize)]
struct TtsRequest {
    text: String,
    voice: Option<String>,
}

/// Synthesizes one piece of text and returns its audio URL. The Tauri path has had this
/// all along as generate_speech_rust; the browser path only ever got whole-reply audio
/// bundled into /api/chat, which is no use once replies stream in sentence by sentence.
async fn tts(
    State(state): State<AppState>,
    Json(req): Json<TtsRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let engine = state.engine.clone();
    let path = tokio::task::spawn_blocking(move || {
        commands::synthesize_speech(&engine, &req.text, req.voice.as_deref())
    })
    .await
    .map_err(internal_error)?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    let file_name = path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .ok_or((
            StatusCode::INTERNAL_SERVER_ERROR,
            "no audio file".to_string(),
        ))?;

    Ok(Json(
        serde_json::json!({ "audio_url": format!("/api/audio/{file_name}") }),
    ))
}

async fn ws_chat(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    CallerOf(caller): CallerOf,
) -> Response {
    // The caller is read from the upgrade request, which passed the token layer like any
    // other: a socket is the same person as the request that opened it.
    ws.protocols([WS_PROTOCOL])
        .on_upgrade(move |socket| chat_socket(socket, state, caller))
}

async fn chat_socket(mut socket: WebSocket, state: AppState, caller: members::Caller) {
    let Some(Ok(Message::Text(raw))) = socket.recv().await else {
        return;
    };
    let Ok(req) = serde_json::from_str::<ChatRequest>(&raw) else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({"type": "error", "error": "malformed chat request"})
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    let Ok(session_id) = commands::valid_session_id(req.session_id) else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({"type": "error", "error": "bad conversation id"})
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };
    let engine = state.engine.clone();
    let message = req.message;
    let media = req.media;
    let code_task = req.code_task;

    // The engine is blocking and knows nothing about async, so it runs on a blocking task
    // and pushes deltas through a channel that this task forwards to the socket. Unbounded
    // so a slow client can never block generation itself -- the deltas are small and the
    // reply is bounded by the model's own output.
    // Two kinds of thing come back over one channel, in order: at most one hand-off, then
    // the reply's deltas. One channel rather than two because the order between them is the
    // whole point -- the node leaving speaks before the node arriving starts answering.
    enum Chunk {
        Handover(serde_json::Value),
        Delta(String),
        /// The model's own reasoning. A frame of its own rather than a delta, so the
        /// browser transport says exactly what the native one does.
        Reasoning(String),
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Chunk>();
    let generation = {
        let session_id = session_id.clone();
        let handover_tx = tx.clone();
        let thought_tx = tx.clone();
        tokio::task::spawn_blocking(move || {
            let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());
            commands::generate_response_streamed_with_media(
                &engine,
                message,
                Some(session_id),
                code_task,
                &media,
                &mut |delta: &str| {
                    let _ = tx.send(Chunk::Delta(delta.to_string()));
                },
                &mut |delta| {
                    let _ = thought_tx.send(Chunk::Reasoning(delta.to_string()));
                },
                &mut |handover| {
                    let _ = handover_tx.send(Chunk::Handover(commands::handover_json(handover)));
                },
            )
        })
    };

    while let Some(chunk) = rx.recv().await {
        let frame = match chunk {
            Chunk::Handover(payload) => {
                let mut frame = payload;
                if let Some(object) = frame.as_object_mut() {
                    object.insert(
                        "type".to_string(),
                        serde_json::Value::String("handover".to_string()),
                    );
                }
                frame
            }
            Chunk::Delta(delta) => serde_json::json!({"type": "delta", "delta": delta}),
            Chunk::Reasoning(delta) => {
                serde_json::json!({"type": "reasoning", "delta": delta})
            }
        };
        if socket
            .send(Message::Text(frame.to_string().into()))
            .await
            .is_err()
        {
            break; // client went away; the generation task still finishes and is stored
        }
    }

    let mut result = match generation.await {
        Ok(Ok(result)) => result,
        Ok(Err(e)) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({"type": "error", "error": e})
                        .to_string()
                        .into(),
                ))
                .await;
            return;
        }
        Err(e) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({"type": "error", "error": e.to_string()})
                        .to_string()
                        .into(),
                ))
                .await;
            return;
        }
    };

    let mut audio_url: Option<String> = None;
    if req.generate_voice.unwrap_or(false) {
        if let Some(reply) = result
            .get("reply")
            .and_then(Value::as_str)
            .map(str::to_owned)
        {
            let engine = state.engine.clone();
            audio_url = tokio::task::spawn_blocking(move || {
                commands::synthesize_speech(&engine, &reply, None)
            })
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(|p| {
                p.file_name()
                    .map(|f| format!("/api/audio/{}", f.to_string_lossy()))
            });
        }
    }
    result["type"] = serde_json::json!("done");
    result["audio_url"] = serde_json::json!(audio_url);
    result["session_id"] = serde_json::json!(session_id);

    let _ = socket.send(Message::Text(result.to_string().into())).await;
}

async fn ws_telemetry(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    let rx = state.telemetry_tx.subscribe();
    // Subscribe first, then wake: the loop checks receiver_count(), so waking before there
    // is a receiver to count would park it again for a whole NO_CLIENT_RECHECK.
    state.telemetry_pulse.wake();
    // `protocols` selects WS_PROTOCOL when the client offered it, and sets no header when it
    // offered nothing -- which is what a loopback tab that has no token to carry does. The
    // token subprotocol is deliberately not listed, so it is never echoed back.
    ws.protocols([WS_PROTOCOL])
        .on_upgrade(move |socket| telemetry_socket(socket, rx))
}

async fn telemetry_socket(mut socket: WebSocket, mut rx: broadcast::Receiver<Value>) {
    loop {
        match rx.recv().await {
            Ok(payload) => {
                if socket
                    .send(Message::Text(payload.to_string().into()))
                    .await
                    .is_err()
                {
                    break; // client disconnected
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

#[cfg(test)]
mod content_security_policy_tests {
    use super::CONTENT_SECURITY_POLICY;

    /// The soundtrack engine is WebAssembly, and without this token the policy refuses it.
    ///
    /// Here as well as in `scripts/check_csp.sh` because of *how* it is refused, which was
    /// driven rather than assumed. Chromium (so WebView2) refuses `WebAssembly.compile` on
    /// the page and raises a `securitypolicyviolation` event. WebKitGTK -- the desktop
    /// window on Linux, which is the machine this is built on -- compiles the module on the
    /// page quite happily and refuses only inside the AudioWorklet, where the engine runs
    /// and where the page's own violation listener sees nothing. Take the token out and on
    /// his desktop the music stops with nothing in the console to say why, while every
    /// check that only compiles the engine on the page still passes.
    #[test]
    fn the_policy_allows_webassembly() {
        assert!(
            CONTENT_SECURITY_POLICY.contains("'wasm-unsafe-eval'"),
            "script-src has no 'wasm-unsafe-eval': the soundtrack engine cannot run, and on \
             WebKitGTK it fails silently inside the audio worklet"
        );
    }

    /// And it is that token and not the real thing. `'wasm-unsafe-eval'` permits compiling a
    /// WebAssembly module and nothing else -- no `eval`, no `new Function`, no inline
    /// script, no remote script -- so it is not a weaker `'unsafe-eval'`, and the one must
    /// never be let in under cover of the other. A substring check for `unsafe-eval` would
    /// match both, so this looks for the bare token with its quote in front of it.
    #[test]
    fn the_policy_still_refuses_plain_eval() {
        assert!(
            !CONTENT_SECURITY_POLICY.contains("'unsafe-eval'"),
            "the policy contains the bare 'unsafe-eval', which gives back what it exists to \
             take away"
        );
        assert!(!CONTENT_SECURITY_POLICY.contains("'unsafe-inline'"));
    }
}

#[cfg(test)]
mod foreign_page_tests {
    use super::foreign_page;

    #[test]
    fn the_hud_and_command_line_clients_pass() {
        // A same-origin GET and curl send no Origin.
        assert_eq!(foreign_page(false, Some("localhost:8378"), None), None);
        assert_eq!(foreign_page(false, Some("127.0.0.1:8378"), None), None);
        assert_eq!(foreign_page(false, Some("[::1]:8378"), None), None);
        // The HUD's own POSTs and WebSocket upgrades carry its origin, which is this server.
        assert_eq!(
            foreign_page(false, Some("localhost:8378"), Some("http://localhost:8378")),
            None
        );
        assert_eq!(
            foreign_page(false, Some("127.0.0.1:8378"), Some("http://127.0.0.1:8378")),
            None
        );
        assert_eq!(
            foreign_page(false, Some("localhost:8378"), Some("tauri://localhost")),
            None
        );
    }

    #[test]
    fn another_sites_page_is_refused() {
        assert!(
            foreign_page(false, Some("localhost:8378"), Some("https://evil.example")).is_some()
        );
        // A sandboxed frame or a file:// page.
        assert!(foreign_page(false, Some("localhost:8378"), Some("null")).is_some());
        // The same name on another port is another origin.
        assert!(
            foreign_page(false, Some("localhost:8378"), Some("http://localhost:3000")).is_some()
        );
        // localhost and 127.0.0.1 are different origins to a browser too.
        assert!(
            foreign_page(false, Some("localhost:8378"), Some("http://127.0.0.1:8378")).is_some()
        );
    }

    #[test]
    fn a_rebound_domain_is_refused_by_its_host() {
        assert!(foreign_page(false, Some("evil.example:8378"), None).is_some());
        // Same-origin as far as the browser can tell, which is the whole trick.
        assert!(foreign_page(
            false,
            Some("evil.example:8378"),
            Some("http://evil.example:8378")
        )
        .is_some());
        assert!(foreign_page(false, Some("localhost.evil.example"), None).is_some());
    }

    #[test]
    fn lan_mode_is_left_to_the_pairing_token() {
        assert_eq!(
            foreign_page(
                true,
                Some("desk.local:8378"),
                Some("https://desk.local:8378")
            ),
            None
        );
    }
}

#[cfg(test)]
mod unsigned_write_tests {
    use super::unsigned_write;
    use axum::http::Method;

    #[test]
    fn a_write_with_no_origin_is_refused_on_loopback() {
        for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            assert!(unsigned_write(false, &method, None).is_some(), "{method}");
        }
    }

    #[test]
    fn the_hud_and_plain_reads_pass() {
        // The HUD's own writes carry its origin; whether it is the right one is foreign_page's
        // question, asked first.
        assert_eq!(
            unsigned_write(false, &Method::POST, Some("http://localhost:8378")),
            None
        );
        // Loading the page, a WebSocket upgrade, and a preflight send no Origin or don't need
        // one, and change nothing.
        for method in [Method::GET, Method::HEAD, Method::OPTIONS] {
            assert_eq!(unsigned_write(false, &method, None), None, "{method}");
        }
    }

    #[test]
    fn lan_peers_which_send_no_origin_are_left_to_their_tokens() {
        assert_eq!(unsigned_write(true, &Method::POST, None), None);
    }
}

#[cfg(test)]
mod bind_tests {
    use super::bind_address;

    /// The default is the whole point of the flag, so it is asserted rather than assumed.
    /// Someone changing this line should have to change a test that says why.
    use super::SERVE_PORT;

    #[test]
    fn serving_without_lan_listens_only_on_the_loopback_address() {
        assert_eq!(bind_address(false), "127.0.0.1:8378");
    }

    #[test]
    fn lan_opts_in_to_every_interface() {
        assert_eq!(bind_address(true), "0.0.0.0:8378");
    }

    /// Whatever else changes, the port is the one thing start.sh, start.bat and the
    /// README all hard-code.
    #[test]
    fn both_modes_use_the_documented_port() {
        for address in [bind_address(false), bind_address(true)] {
            assert!(
                address.ends_with(&format!(":{SERVE_PORT}")),
                "unexpected port in {address}"
            );
        }
    }
}

#[cfg(test)]
mod ws_credential_tests {
    use super::*;

    fn handshake(header_value: Option<&str>) -> Request {
        let mut builder = Request::builder().uri("/ws/telemetry");
        if let Some(value) = header_value {
            builder = builder.header(header::SEC_WEBSOCKET_PROTOCOL, value);
        }
        builder.body(Body::empty()).expect("a request to build")
    }

    /// The point of the change: the credential is read from the handshake header and from
    /// nowhere else. A query string is the part of a request that gets written into logs, so
    /// a ticket offered there is not a ticket at all -- and this test is the only thing that
    /// stops it quietly coming back as a convenience.
    #[test]
    fn a_socket_ticket_is_read_from_the_handshake_and_not_from_the_url() {
        let secret = "a".repeat(64);

        assert_eq!(
            ticket_from_subprotocol(&handshake(Some(&format!(
                "{WS_TICKET_PREFIX}{secret}, {WS_PROTOCOL}"
            )))),
            Some(secret.clone())
        );
        // Order is the client's to choose, and whitespace after a comma is normal.
        assert_eq!(
            ticket_from_subprotocol(&handshake(Some(&format!(
                "{WS_PROTOCOL},{WS_TICKET_PREFIX}{secret}"
            )))),
            Some(secret.clone())
        );

        // A loopback tab offers the plain subprotocol and has no ticket to give.
        assert_eq!(ticket_from_subprotocol(&handshake(Some(WS_PROTOCOL))), None);
        assert_eq!(ticket_from_subprotocol(&handshake(None)), None);
        // The prefix with nothing after it is not an empty ticket, it is no ticket: an empty
        // string reaching `spend` is a comparison nobody meant to make.
        assert_eq!(
            ticket_from_subprotocol(&handshake(Some(WS_TICKET_PREFIX))),
            None
        );

        // And the URL is not consulted, however plausible the parameter looks.
        let in_the_url = Request::builder()
            .uri(format!("/ws/telemetry?ticket={secret}"))
            .body(Body::empty())
            .expect("a request to build");
        assert_eq!(ticket_from_subprotocol(&in_the_url), None);
        assert_eq!(bearer_token(&in_the_url), None);
    }

    /// A device token in a handshake is what this change removed. Nothing reads one from
    /// there any more -- the prefix survives only so the refusal can say what to do, which
    /// is a different thing from accepting it.
    #[test]
    fn a_device_token_in_a_handshake_is_not_a_credential() {
        let secret = "a".repeat(64);
        let offered_the_old_way =
            handshake(Some(&format!("{WS_TOKEN_PREFIX}{secret}, {WS_PROTOCOL}")));

        assert_eq!(ticket_from_subprotocol(&offered_the_old_way), None);
        // Recognised well enough to be told apart from a browser that offered nothing, so
        // the operator is told to reload rather than to type the phrase again.
        assert!(offered_device_token(&offered_the_old_way));
        assert!(!offered_device_token(&handshake(Some(WS_PROTOCOL))));
        assert!(!offered_device_token(&handshake(None)));
        // A ticket must not read as a token, even though one prefix contains the other's
        // stem: `aether1.ticket.` and `aether1.token.` differ from the eighth character on.
        assert!(!offered_device_token(&handshake(Some(&format!(
            "{WS_TICKET_PREFIX}{secret}"
        )))));
    }

    /// Only `/ws/*` takes a ticket. If this ever answered true for an API route, a ticket
    /// would become a credential for reading everything rather than for opening one socket.
    #[test]
    fn only_the_socket_routes_are_on_the_ticket_path() {
        let path = |uri: &str| {
            is_socket_route(
                &Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("a request to build"),
            )
        };
        assert!(path("/ws/telemetry"));
        assert!(path("/ws/chat"));
        assert!(!path("/api/ws-ticket"));
        assert!(!path("/api/settings"));
        assert!(!path("/api/pair"));
        // Not a prefix match on the whole path: a route that merely begins with those two
        // letters is an API route.
        assert!(!path("/wsx/chat"));
    }

    /// The server selects the plain subprotocol and never the one carrying the ticket, so the
    /// credential travels in one direction. A browser closes a socket whose requested
    /// subprotocol was not selected, which is why the plain one has to exist at all.
    #[test]
    fn the_server_never_echoes_the_ticket_back() {
        assert!(!WS_PROTOCOL.starts_with(WS_TICKET_PREFIX));
        assert!(WS_TICKET_PREFIX.starts_with(WS_PROTOCOL));
        // The frontend's copy of these two names has to match, since a mismatch would fail
        // every socket from a paired browser with no error anyone could read.
        let lan_auth = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../frontend/js/lan-auth.js"),
        )
        .expect("lan-auth.js should be readable");
        assert!(
            lan_auth.contains(&format!("const WS_PROTOCOL = '{WS_PROTOCOL}';")),
            "lan-auth.js does not agree with WS_PROTOCOL"
        );
        assert!(
            lan_auth.contains(&format!("const WS_TICKET_PREFIX = '{WS_TICKET_PREFIX}';")),
            "lan-auth.js does not agree with WS_TICKET_PREFIX"
        );
        // The browser has to ask for a ticket before it can offer one, and it has to ask on
        // the route that issues them. A client still sending the device token would be
        // refused every socket, which is exactly the failure the two asserts above exist to
        // catch for the names.
        assert!(
            lan_auth.contains("/api/ws-ticket"),
            "lan-auth.js does not fetch a ticket"
        );
        assert!(
            !lan_auth.contains("WS_TOKEN_PREFIX"),
            "lan-auth.js still carries a device token into the handshake"
        );
    }
}

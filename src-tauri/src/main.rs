// AETHER1 native shell.
//
// The whole app -- chat, TTS, telemetry, memory/settings, model scanning, self-updating --
// runs natively in this process; nothing is spawned or shelled out to at runtime except the
// update mechanism's own `git pull` (see perform_update_core) and TTS/update-check's network
// calls. The webview loads the same frontend/ files used by the old browser flow, but talks
// to this process over Tauri's IPC (see frontend/js/app.js's IS_TAURI branches) instead of
// HTTP -- there's no server listening on any port.
//
// Running this same binary with `--serve` instead launches a headless axum HTTP server
// (server.rs) exposing the REST/WebSocket surface frontend/js/app.js's non-Tauri fallback
// path expects, reusing the exact same commands:: functions the Tauri commands below call.
// That's the browser-based dev flow's backend now (./start.sh / ./start_daemon.sh) -- the
// Python backend/ tree is gone.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]
#![recursion_limit = "256"]

mod agents;
mod ask;
mod audio_devices;
mod background_services;
mod browser;
mod cli;
mod clipboard;
mod code_chat;
mod code_checkpoint;
mod code_effective;
mod code_engine;
mod code_foreman;
mod code_model;
mod code_openat;
mod code_perms;
mod code_policy;
mod code_proxy;
mod code_review;
mod code_sandbox;
mod code_scratch;
mod code_setup;
mod code_tasks;
mod code_tools;
mod code_unattended;
mod code_vault;
mod code_workspace;
mod commands;
mod connectors;
mod desktop_theme;
mod discovery;
mod doctor;
mod downloads;
mod fit;
mod github_auth;
mod gpu;
mod graft;
mod graft_install;
mod handoff;
mod hf;
mod hotkey;
mod installs;
mod lan;
mod launchers;
mod llm;
mod local_only;
mod local_server;
mod members;
mod model_scanner;
mod moderation;
mod net;
mod paths;
mod peers;
mod persona_voice;
mod profile;
mod releases;
#[cfg(test)]
mod scripted_model;
mod secrets;
mod serve_auth;
mod serve_tls;
mod server;
mod setup;
mod spaces;
mod speech_words;
mod terminal;
mod tools;
mod turn_mode;
mod vault;
mod voice_download;
mod voice_setup;
mod watchers;
mod websearch;
mod webview;

// installs::Machine is the trait the scan reads the machine through; brought in as `_` because
// only its methods are called here, never its name.
use installs::Machine as _;

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::Deserialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{Emitter, Manager};

use llm::{LlmEngine, MemoryDb};

const UPDATE_REPO: &str = "TridentSpoon/Aether1";

/// What AETHER1 calls itself to GitHub. Required on every request: the API rejects a call
/// with no User-Agent outright, which reads as a network failure rather than as a missing
/// header.
const USER_AGENT: &str = "AETHER1-desktop-app";
const TRAY_ID: &str = "main-tray";
const MAIN_LABEL: &str = "main";
const SPRITE_LABEL: &str = "sprite";
const AVATAR_LAB_LABEL: &str = "avatar-lab";
const FACE_LABEL: &str = "face";
/// The window that shows nothing but the settled answer -- see frontend/answer.html.
const ANSWER_LABEL: &str = "answer";
/// Remembers that the operator has been told once that closing the HUD leaves AETHER1
/// running in the tray. Same shape as `installs::NOTICE_SETTING`: a thing said once, not a
/// preference.
const CLOSE_TO_TRAY_NOTICE: &str = "close_to_tray_notice";

/// How long the telemetry loop waits between looks while every window is off screen.
///
/// Not the mechanism -- a window coming back wakes the loop immediately (see llm::Pulse).
/// This is the fallback that keeps a missed wake costing a few stale seconds instead of a
/// dead panel until restart, and a look is one `is_visible()` call, not a reading of the
/// machine.
const HIDDEN_RECHECK: Duration = Duration::from_secs(30);

/// Set by build.rs from `git rev-parse HEAD` at compile time; "unknown" if this wasn't
/// built from a git checkout (e.g. a source tarball without a .git directory).
const BUILT_COMMIT: &str = env!("AETHER1_GIT_COMMIT");

/// Set by build.rs: the PR number of the most recently merged pull request reachable from
/// the built commit (see build.rs for how this is derived). "0" if none was found (e.g. a
/// checkout before any PR had ever been merged).
const BUILT_PR_REV: &str = env!("AETHER1_PR_REV");

/// `Ver 0.4.126`: the major and minor of the package itself, then the PR number this build
/// was built from, so the version always tracks the last merge without a hand-maintained
/// counter. Assembled in build.rs, where the major and minor are read from Cargo.toml
/// rather than written out again -- the previous spelling hard-coded "0.3" here while the
/// package said 0.4.0, and the two had no way of noticing they disagreed.
const APP_VERSION: &str = env!("AETHER1_VERSION");

/// CARGO_MANIFEST_DIR is src-tauri/ at build time; frontend/ and the backend/ data
/// directory (aether1_memory.db, audio_cache/) all live one level up, at the repo root --
/// for a dev build compiled on this same machine, that is exactly right.
///
/// It is baked in at *compile* time, though, so a binary built by CI (the offline
/// installer's release.yml) carries the runner's own checkout path (e.g.
/// `D:\a\Aether1\Aether1` on the Windows runner) -- a path that cannot exist on whichever
/// machine later installs it. Every caller of this function reaches it via `.join("backend")
/// .join(...)`, and `create_dir_all` fails silently there (caught, and for TTS/STT
/// swallowed all the way up to a console.warn the operator never sees) rather than
/// panicking, so the symptom is "speech does nothing" with no error, not a crash.
///
/// Detecting the two cases at runtime -- does frontend/ actually exist next to the baked-in
/// path on *this* machine? -- and falling back to the same ~/.local/share convention
/// already used for Piper's and whisper.cpp's own data (see llm/tts.rs, llm/stt.rs) keeps
/// every existing caller unchanged; only where "backend" ends up living differs.
fn project_root() -> PathBuf {
    let baked_in = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri should have a parent directory")
        .to_path_buf();
    if baked_in.join("frontend").is_dir() {
        return baked_in;
    }
    paths::share_dir().unwrap_or(baked_in)
}

/// The settings database: the one file nearly every control in AETHER CODE is a row in.
///
/// Factored out of `open_llm_engine` because the sandbox has to know it too. At the
/// Developer level the workspace root is bind-mounted writable, and a build run out of the
/// checkout keeps this file *inside* the checkout (see `project_root` above) -- so a
/// workspace pointed at the checkout, which is the first thing anyone working on AETHER1
/// does, would put the four levels, the approved policy, the permission switches, the API
/// keys and the pairing token inside that writable mount. `code_sandbox::bwrap_args` masks
/// it; this is the one place that says where it is, so the mask and the database cannot
/// drift apart.
pub fn settings_db_path() -> PathBuf {
    // The evaluation override comes first for the same reason it does in `open_llm_engine`:
    // when it is set, that file *is* the settings database, and it is the one to protect.
    if let Some(path) = std::env::var_os("AETHER1_CODE_EVAL_DB") {
        let path = PathBuf::from(path);
        assert!(
            path.is_absolute(),
            "AETHER1_CODE_EVAL_DB must be an absolute path"
        );
        return path;
    }
    project_root().join("backend").join("aether1_memory.db")
}

#[derive(Deserialize)]
struct GhCommit {
    sha: String,
}

fn short_hash(hash: &str) -> &str {
    &hash[..hash.len().min(7)]
}

/// The credential the update check uses. Was `gh auth token` and nothing else, which is a
/// developer workflow rather than a product: it needs the GitHub CLI installed and logged in,
/// and someone who installed a bundle has neither. Now it is whatever the operator signed in
/// as (see github_auth), with `gh` kept only as a silent convenience on a machine that
/// happens to have it. Nothing tells anyone to install `gh` any more.
fn github_token() -> Option<String> {
    github_auth::token_for_requests()
}

/// Blocking GET against GitHub's REST API for the latest commit on `main` -- the developer
/// path's comparison, used only where a `.git` directory is present (see releases::Mode).
/// Always call this off the main thread.
fn fetch_latest_main_sha() -> Result<String, String> {
    let url = format!("https://api.github.com/repos/{UPDATE_REPO}/commits/{UPDATE_BRANCH}");
    let mut request = net::get(&url, "the update check was not made")?
        .config()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json");

    let token = github_token();
    let have_token = token.is_some();
    if let Some(token) = token {
        request = request.header("Authorization", format!("Bearer {token}"));
    }

    let response = request.call().map_err(|e| {
        // A private repo 404s on an unauthenticated request -- indistinguishable from a
        // genuinely missing repo, and "http status: 404" on its own reads as a bug report
        // waiting to happen rather than as the expected result of not being signed in.
        if !have_token && matches!(e, ureq::Error::StatusCode(404)) {
            releases::ReleaseError::NoAccess { signed_in: false }.message()
        } else {
            e.to_string()
        }
    })?;

    response
        .into_body()
        .read_json::<GhCommit>()
        .map(|c| c.sha)
        .map_err(|e| e.to_string())
}

/// The branch a checkout has to be on for the developer update path to mean anything: the
/// one [`fetch_latest_main_sha`] compares this build against.
const UPDATE_BRANCH: &str = "main";

/// Why this checkout cannot be brought to [`UPDATE_BRANCH`], when it cannot -- `None` when
/// it can, or when the reason is one of the ones already named elsewhere.
///
/// The check and the update disagreed about which branch they were discussing.
/// [`compute_checkout_status`] compares this build against the tip of `main`;
/// [`perform_update_core`] fast-forwards whatever branch the checkout is *on* to that
/// branch's own upstream. On `main` those are the same thing. On any other branch they
/// never meet: the pull is a no-op, the rebuild produces the same binary, the relaunch
/// reports the same version, and the next check compares against `main` again and offers
/// the very same update. Every step succeeds, so nothing is ever reported as having gone
/// wrong -- the operator just clicks Update, waits out a full release build, and watches
/// the same offer come back, with no way to tell from inside the app that it never could
/// have worked.
///
/// Asked here once and answered the same way to both callers, so the offer and the attempt
/// cannot drift apart again.
///
/// Only a branch that positively tracks something other than `main` is reported. No
/// upstream, a detached HEAD, a missing git, a directory that is not a checkout: those are
/// each said where they are already said (see `perform_update_core`), and guessing at them
/// from here would put a second, vaguer sentence in front of the better one.
fn off_update_branch(root: &std::path::Path) -> Option<String> {
    let upstream = run_git(
        root,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .ok()?;
    if !upstream.status.success() {
        return None;
    }
    let upstream = String::from_utf8_lossy(&upstream.stdout).trim().to_string();
    // `origin/main` -> `main`. Split once from the left rather than taking the last
    // segment, so a branch genuinely called `feature/main` is not mistaken for `main`.
    let tracked = upstream.split_once('/').map(|(_, branch)| branch);
    if upstream.is_empty() || tracked == Some(UPDATE_BRANCH) {
        return None;
    }

    let branch = run_git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).ok()?;
    let branch = String::from_utf8_lossy(&branch.stdout).trim().to_string();
    if branch.is_empty() || branch == "HEAD" {
        return None;
    }

    Some(format!(
        "this checkout is on branch `{branch}`, which tracks `{upstream}` rather than \
         `{UPDATE_BRANCH}` -- the update compares this build against the tip of \
         `{UPDATE_BRANCH}` and can only fast-forward `{branch}`, so there is nothing here \
         for it to pull: `git checkout {UPDATE_BRANCH}` in {} updates this copy, and \
         staying on `{branch}` means building it yourself",
        root.display()
    ))
}

/// Result of comparing this build against whatever it should be compared against -- the tip
/// of `main` in a checkout, the latest published release in an installed copy. The shared
/// shape returned to the frontend (see check_for_update_rust) and used internally by the
/// tray's run_update_check.
///
/// `checked` is false when the comparison itself couldn't complete (see `error`);
/// `up_to_date` is only meaningful when `checked` is true.
#[derive(serde::Serialize)]
struct UpdateStatus {
    checked: bool,
    up_to_date: bool,
    version: String,
    built_commit: String,
    built_commit_short: String,
    latest_commit: Option<String>,
    error: Option<String>,
    /// Which of the two update mechanisms this copy is on. Shown rather than inferred: the
    /// two fail in completely different ways, and "the update failed" is not a bug report
    /// until you know which one was running.
    mode: releases::Mode,
    /// Release mode: the tag of the latest published release, and where to read about it.
    latest_tag: Option<String>,
    release_url: Option<String>,
    /// Release mode: the bundle for this platform, its size in bytes, and whether a signature
    /// was attached to it. An unsigned bundle is never offered for download.
    asset_name: Option<String>,
    asset_size: Option<u64>,
    asset_signed: bool,
    /// Whether a token is held at all -- the sign-in, or `gh` standing in for it.
    signed_in: bool,
    /// False in a build with no GitHub App compiled into it, where offering a Sign in button
    /// would be offering something that cannot work.
    sign_in_available: bool,
    /// The one failure with an obvious next step, which is why the HUD reads this rather than
    /// the error text.
    needs_sign_in: bool,
    /// The sign-in was offered once and turned down, and that answer is being kept.
    declined: bool,
    /// Release mode: what is in the update that is being offered, one plain line each.
    /// Empty when the check did not conclude or the release carried no notes -- the panel
    /// then says so rather than implying nothing changed.
    changes: Vec<String>,
}

/// Whether this install is in local-only mode. Read through the managed engine so the
/// answer is the operator's current setting rather than whatever it was at launch;
/// `try_state` because this is also called from paths that run before/outside the managed
/// state, where "not in local-only mode" is the honest answer unless the environment says
/// otherwise.
fn local_only_enabled<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    local_only::env_forced()
        || app
            .try_state::<LlmEngine>()
            .map(|engine| local_only::enabled(engine.db()))
            .unwrap_or(false)
}

/// Whether the operator has already said no to signing in. Stored rather than inferred from
/// "no token": a decision the next launch has forgotten is a prompt that never goes away.
fn sign_in_declined<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    app.try_state::<LlmEngine>()
        .map(|engine| {
            engine
                .db()
                .get_setting_bool(github_auth::DECLINED_SETTING, false)
        })
        .unwrap_or(false)
}

fn base_status() -> UpdateStatus {
    UpdateStatus {
        checked: false,
        up_to_date: false,
        version: APP_VERSION.to_string(),
        built_commit: BUILT_COMMIT.to_string(),
        built_commit_short: short_hash(BUILT_COMMIT).to_string(),
        latest_commit: None,
        error: None,
        mode: releases::mode(),
        latest_tag: None,
        release_url: None,
        asset_name: None,
        asset_size: None,
        asset_signed: false,
        signed_in: github_auth::signed_in(),
        sign_in_available: github_auth::configured(),
        needs_sign_in: false,
        declined: false,
        changes: Vec::new(),
    }
}

/// Does the actual comparison. Safe to call from any thread; never panics or blocks the
/// caller beyond the network timeouts in the two fetches it can make.
fn compute_update_status(local_only: bool, declined: bool) -> UpdateStatus {
    // The update check was the last thing in Aether1 that reached the internet on its own,
    // every single launch, whatever the operator had configured. It is a GitHub API call,
    // so with local-only mode on it does not happen -- and says so, rather than reporting
    // "up to date" from a comparison it never made.
    if local_only {
        return UpdateStatus {
            error: Some(local_only::refusal("GitHub was not contacted")),
            ..base_status()
        };
    }

    // Declining is not an error and it is not a degraded app. It is said once and then the
    // check simply does not run, rather than nagging or failing every launch.
    if declined {
        return UpdateStatus {
            declined: true,
            error: Some(
                "you chose not to sign in to GitHub, so new versions are not checked for -- \
                 signing in from Settings is the only thing that changes that"
                    .to_string(),
            ),
            ..base_status()
        };
    }

    match releases::mode() {
        releases::Mode::Checkout => compute_checkout_status(),
        releases::Mode::Release => compute_release_status(),
    }
}

/// The developer path: this build's baked-in commit against the tip of `main`. Unchanged in
/// substance -- in a checkout, pull-and-rebuild is a better update than downloading half a
/// gigabyte of your own work.
fn compute_checkout_status() -> UpdateStatus {
    if BUILT_COMMIT == "unknown" {
        return UpdateStatus {
            error: Some("not built from a git checkout -- nothing to compare against".to_string()),
            ..base_status()
        };
    }

    // An offer the updater cannot honour is worse than no offer: see `off_update_branch`
    // for the loop it produced. Reported as a comparison that did not conclude, which is
    // what it is -- `checked` stays false, so nothing is claimed in either direction and
    // no update is offered, and the reason is in `error` where the operator can read it.
    if let Some(why) = off_update_branch(&project_root()) {
        return UpdateStatus {
            error: Some(why),
            ..base_status()
        };
    }

    match fetch_latest_main_sha() {
        Ok(latest) => UpdateStatus {
            checked: true,
            up_to_date: latest == BUILT_COMMIT,
            latest_commit: Some(latest),
            ..base_status()
        },
        Err(e) => UpdateStatus {
            needs_sign_in: !github_auth::signed_in(),
            error: Some(e),
            ..base_status()
        },
    }
}

/// The installed path: this build's version against the latest published release. A commit on
/// `main` is not a release, and telling someone they are "behind" because a README was fixed
/// is noise.
fn compute_release_status() -> UpdateStatus {
    match releases::latest(UPDATE_REPO, USER_AGENT) {
        Ok(release) => {
            let newer = releases::is_newer(APP_VERSION, &release.tag);
            UpdateStatus {
                // A tag that is not a version cannot be compared, so the check did not
                // conclude -- shown as the tag itself rather than as a claim in either
                // direction.
                checked: newer.is_some(),
                up_to_date: newer == Some(false),
                error: newer.is_none().then(|| {
                    format!(
                        "the latest release is tagged {} , which is not a version this can \
                         compare itself against",
                        release.tag
                    )
                }),
                latest_tag: Some(release.tag),
                release_url: Some(release.html_url),
                asset_name: release.asset.as_ref().map(|a| a.name.clone()),
                asset_size: release.asset.as_ref().map(|a| a.size),
                asset_signed: release
                    .asset
                    .as_ref()
                    .is_some_and(|a| a.signature_id.is_some()),
                // Carried whichever way the comparison went. An operator who is already up
                // to date is being told what they have, which is the same list read for a
                // different reason, and it costs nothing: the notes arrived in the response
                // that answered the version question.
                changes: release.changes,
                ..base_status()
            }
        }
        Err(e) => UpdateStatus {
            // The sign-in button is offered where signing in is actually the next move:
            // a token GitHub rejected, or no token and releases it will not show, which is
            // what a private repository looks like from outside. Not offered when a signed-in
            // account was refused -- there the answer is to ask the owner, and a sign-in
            // button says the opposite.
            needs_sign_in: matches!(
                e,
                releases::ReleaseError::NotSignedIn
                    | releases::ReleaseError::NoAccess { signed_in: false }
            ),
            error: Some(e.message()),
            ..base_status()
        },
    }
}

/// Rust-native equivalent for the frontend of what the tray's "Check for Updates" click
/// does -- lets the HUD show the same real version check instead of only being visible via
/// the taskbar icon. Does not itself update `update_available`/the tray UI; those stay
/// tray-only state (see run_update_check).
#[tauri::command(async)]
fn check_for_update_rust(app: tauri::AppHandle) -> UpdateStatus {
    compute_update_status(local_only_enabled(&app), sign_in_declined(&app))
}

/// Step one of signing in: ask GitHub for a code and hand it straight back for the HUD to
/// show. The person types it in at github.com, not here -- AETHER1 never sees a password, and
/// it is not a thing an app should be asking for.
#[tauri::command(async)]
fn github_sign_in_start_rust(app: tauri::AppHandle) -> Result<github_auth::DeviceCode, String> {
    // Signing in is a network call to github.com like any other, so local-only mode stops it
    // here rather than only hiding the button that starts it.
    if local_only_enabled(&app) {
        return Err(local_only::refusal("GitHub was not contacted"));
    }
    github_auth::start(USER_AGENT).map_err(|e| e.message())
}

/// Step two: one poll. The HUD drives the loop itself -- handing a thread over for the
/// fifteen minutes a code stays valid would mean a window that cannot be closed while
/// somebody is deciding.
///
/// `signed_in` false with no error is the normal answer for as long as the browser tab is
/// open and nobody has pressed the button yet.
#[tauri::command(async)]
fn github_sign_in_poll_rust(
    app: tauri::AppHandle,
    device_code: String,
) -> Result<serde_json::Value, String> {
    if local_only_enabled(&app) {
        return Err(local_only::refusal("GitHub was not contacted"));
    }
    match github_auth::poll_once(&device_code, USER_AGENT).map_err(|e| e.message())? {
        Some(token) => {
            let storage = github_auth::store_token(&token)?;
            // Signing in answers the question the decline setting was remembering, so the
            // "no" is cleared rather than left to suppress the checks of somebody who has
            // since changed their mind.
            if let Some(engine) = app.try_state::<LlmEngine>() {
                let _ = engine
                    .db()
                    .set_setting(github_auth::DECLINED_SETTING, &serde_json::json!(false));
            }
            Ok(serde_json::json!({
                "signed_in": true,
                // Said out loud rather than assumed: on a machine with no Secret Service
                // running -- a headless box, which is a real case here -- the token lands in
                // a 0600 file instead, and that is worth knowing rather than glossing over.
                "storage": storage,
            }))
        }
        None => Ok(serde_json::json!({ "signed_in": false })),
    }
}

/// Everything AETHER1 holds an account or a credential for, in one answer, so Settings can draw
/// it in one place. Two facts about GitHub that are easy to conflate and are not the same thing:
///
/// - the **account** this copy is signed in to, which exists so an installed copy can read the
///   project's releases (see github_auth.rs), and
/// - the **`gh` CLI**, which is a program on this machine that AETHER CODE runs read-only
///   commands through (see code_tools.rs). Installing it is still worth suggesting and has
///   nothing to do with updates -- the sign-in replaced it as the update credential, not as the
///   thing AETHER CODE talks to.
///
/// Keeping them in one panel is what makes the difference visible instead of leaving somebody to
/// wonder why signing in did not give AETHER CODE a `gh`.
/// Everything the Profile pane shows: who the operator is, what they have used AETHER1 for,
/// and which devices have paired with this machine.
#[tauri::command(async)]
fn profile_report_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    profile::report(&engine)
}

/// `aether1 revoke <id>` from the window. `id` may be `all`.
#[tauri::command(async)]
fn revoke_device_rust(id: String) -> Result<serde_json::Value, String> {
    profile::revoke(&id)
}

/* The household, from the desktop window.
 *
 * `members.rs` arrived with HTTP routes and no commands, so the native window -- the one
 * surface the owner is certainly sitting at -- was the only place in the program that could
 * not see who lives here. The window is loopback and resolves to the owner by the same rule
 * `CallerOf` applies, so these need no caller: there is no path by which a member's phone
 * reaches a Tauri command. That is why the owner check lives in `server.rs` and not in
 * `members.rs` -- it is a property of the door, not of the household. */

/// Who the window is, which on the desktop is always the owner. Sent anyway, so the pages
/// have one shape to read whether they were loaded by the window or over the network.
#[tauri::command(async)]
fn whoami_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    members::whoami(&members::Caller::Member(engine.db().owner()))
}

#[tauri::command(async)]
fn members_list_rust(engine: tauri::State<LlmEngine>) -> Result<serde_json::Value, String> {
    // With each member's age group, the same rows `/api/members` answers with.
    commands::household(&engine)
}

#[tauri::command(async)]
fn member_add_rust(
    engine: tauri::State<LlmEngine>,
    name: String,
) -> Result<serde_json::Value, String> {
    engine
        .db()
        .add_member(&name)
        .map(|member| serde_json::json!(member))
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn member_rename_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    name: String,
) -> Result<(), String> {
    engine
        .db()
        .rename_member(&id, &name)
        .map_err(|e| e.to_string())
}

/// Changes what a member may do, from the window.
///
/// The window is always the owner (see `whoami_rust`), so there is no gate here -- the
/// check lives on the door in `server.rs`. The authority arrives as the word the database
/// stores and is read through `Authority::from_key`, which reads anything it does not know
/// as the value that can do least: a page sending a typo raises nobody.
#[tauri::command(async)]
fn member_authority_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    authority: String,
) -> Result<(), String> {
    let authority = members::Authority::from_key(&authority);
    // A child or a teen is never raised to admin; the route refuses the same way.
    commands::may_take_authority(&engine, &id, authority)?;
    match engine
        .db()
        .set_member_authority(&id, authority)
        .map_err(|e| e.to_string())?
    {
        true => Ok(()),
        false => Err("no such member, or that is the owner's own row".to_string()),
    }
}

/// Marks a member as an adult, a teen or a child (`members::AgeGroup`). The word arrives as
/// the database stores it and is read by `AgeGroup::from_key`, which reads a word it does
/// not know as a child -- the group that is checked most.
#[tauri::command(async)]
fn member_age_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    group: String,
) -> Result<(), String> {
    commands::set_age_group(&engine, &id, members::AgeGroup::from_key(&group))
}

/// Says whether a member shares the household's companion rather than having one of their
/// own. The owner's call -- the desktop window is the owner's, which is what makes this the
/// twin of an owner-only route.
#[tauri::command(async)]
fn member_shares_aurora_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    shares: bool,
) -> Result<(), String> {
    commands::set_shares_aurora(&engine, &id, shares)
}

#[tauri::command(async)]
fn house_rules_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::house_rules(&engine)
}

#[tauri::command(async)]
fn house_rules_save_rust(
    engine: tauri::State<LlmEngine>,
    rules: Vec<String>,
) -> Result<serde_json::Value, String> {
    commands::save_house_rules(&engine, rules)
}

#[tauri::command(async)]
fn household_flags_rust(engine: tauri::State<LlmEngine>) -> Result<serde_json::Value, String> {
    commands::household_flags(&engine)
}

#[tauri::command(async)]
fn household_flag_dismiss_rust(engine: tauri::State<LlmEngine>, id: i64) -> Result<(), String> {
    commands::dismiss_flag(&engine, id)
}

/// A child's conversations and notes, for the owner at the window. `Speaking::for_child`
/// refuses anybody who is not a child.
#[tauri::command(async)]
fn child_sessions_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
) -> Result<Vec<llm::SessionSummary>, String> {
    commands::child_sessions(&engine, &id)
}

#[tauri::command(async)]
fn child_messages_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    session: Option<String>,
) -> Result<Vec<llm::Message>, String> {
    commands::child_messages(&engine, &id, session)
}

#[tauri::command(async)]
fn child_notes_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
) -> Result<serde_json::Value, String> {
    commands::child_notes(&engine, &id).map(|notes| serde_json::json!(notes))
}

#[tauri::command(async)]
fn child_note_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    name: String,
) -> Result<serde_json::Value, String> {
    commands::child_note(&engine, &id, &name).map(|note| serde_json::json!(note))
}

#[tauri::command(async)]
fn member_remove_rust(engine: tauri::State<LlmEngine>, id: String) -> Result<(), String> {
    match engine.db().remove_member(&id).map_err(|e| e.to_string())? {
        true => Ok(()),
        false => Err("no such member, or that is the owner".to_string()),
    }
}

/// Records whose a paired device is. `member` names one, `shared` marks it nobody's, and
/// neither makes it the owner's own -- the same three cases the route takes, in the same
/// order of precedence, because a pane sends one request shape to both.
#[tauri::command(async)]
fn device_owner_rust(
    engine: tauri::State<LlmEngine>,
    device: String,
    member: Option<String>,
    shared: Option<bool>,
) -> Result<(), String> {
    let owner = if shared.unwrap_or(false) {
        serve_auth::DeviceOwner::Shared
    } else {
        match member.filter(|id| !id.is_empty()) {
            Some(id) => {
                if engine
                    .db()
                    .member(&id)
                    .map_err(|e| e.to_string())?
                    .is_none()
                {
                    return Err("no such member".to_string());
                }
                serve_auth::DeviceOwner::Member(id)
            }
            None => serve_auth::DeviceOwner::Owner,
        }
    };
    match serve_auth::open_devices()?.set_device_owner(&device, owner)? {
        true => Ok(()),
        false => Err("no such device".to_string()),
    }
}

/// The Remote & LAN pane, read in one go: whether anything is serving, whether it is
/// AETHER1's own child, and who is paired.
#[tauri::command(async)]
fn lan_status_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
) -> serde_json::Value {
    lan::status(&engine, &managed)
}

/// `aether1 --serve --lan`, started from the window and kept as a child so it can be
/// stopped again from the same button.
#[tauri::command(async)]
fn lan_start_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
) -> Result<serde_json::Value, String> {
    lan::start(&engine, &managed)
}

/// Stops the server AETHER1 started. One somebody else started is refused, not killed.
#[tauri::command(async)]
fn lan_stop_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
) -> Result<serde_json::Value, String> {
    lan::stop(&engine, &managed)
}

/// `aether1 pair` from the window. The phrase comes back exactly once -- nothing stores
/// it -- along with how many devices the rotation just unpaired.
#[tauri::command(async)]
fn lan_new_phrase_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
) -> Result<serde_json::Value, String> {
    lan::new_phrase(&engine, &managed)
}

/// A phrase from another AETHER1, typed into this one so the two share it. Validated on the
/// Rust side; a phrase that is not a real mnemonic is refused before anything is written.
#[tauri::command(async)]
fn lan_set_phrase_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
    phrase: String,
) -> Result<serde_json::Value, String> {
    lan::set_phrase(&engine, &managed, &phrase)
}

/// The one-time code the pairing sequence shows. Cheap and consequence-free, unlike a new
/// phrase, which is why the sequence uses it.
#[tauri::command(async)]
fn lan_new_pairing_code_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
) -> Result<serde_json::Value, String> {
    lan::new_pairing_code(&engine, &managed)
}

/// Pairs with a machine found on the network, using the code it is showing over there.
/// The whole point of the step: a code typed into this app rather than into a browser on
/// the other machine.
#[tauri::command(async)]
fn lan_pair_with_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
    name: String,
    address: String,
    port: u16,
    secret: String,
    // The fingerprint the operator was shown and accepted, so the certificate can be
    // checked against it again at the moment of pairing rather than trusted from when it
    // was drawn on screen.
    expect_fingerprint: Option<String>,
) -> Result<serde_json::Value, String> {
    lan::pair_with_peer(
        &engine,
        &managed,
        &name,
        &address,
        port,
        &secret,
        expect_fingerprint.as_deref(),
    )
}

/// Chooses the paired machine that answers when this one has no model of its own, or
/// clears the choice with an empty address.
#[tauri::command(async)]
fn lan_set_chat_peer_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
    address: String,
    port: u16,
) -> Result<serde_json::Value, String> {
    lan::set_chat_peer(&engine, &managed, &address, port)
}

/// What a paired machine can run, asked over the token it handed out. Reads that machine's
/// model scan and changes nothing on either end.
#[tauri::command(async)]
fn lan_peer_models_rust(address: String, port: u16) -> Result<serde_json::Value, String> {
    lan::peer_models(&address, port)
}

/// The certificate fingerprint of a machine a scan found, read before anything is typed at
/// it. What the pane shows the operator to check against the other machine's own display.
#[tauri::command(async)]
fn lan_peer_fingerprint_rust(address: String, port: u16) -> Result<serde_json::Value, String> {
    lan::peer_fingerprint(&address, port)
}

/// Forgets a machine this one had paired with. Only this side; the token it was given is
/// the other machine's to revoke.
#[tauri::command(async)]
fn lan_forget_peer_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
    address: String,
    port: u16,
) -> Result<serde_json::Value, String> {
    lan::forget_peer(&engine, &managed, &address, port)
}

/// Every other AETHER1 announcing itself on this network, found over mDNS.
///
/// Read-only and on-demand: it browses for a few seconds, stops, and contacts nothing.
/// Takes no state because it asks this machine nothing -- the answer is on the wire.
#[tauri::command(async)]
fn lan_discover_rust() -> Result<serde_json::Value, String> {
    lan::discover_peers()
}

/// Closing the sequence takes the code down with it.
#[tauri::command(async)]
fn lan_clear_pairing_code_rust(
    engine: tauri::State<LlmEngine>,
    managed: tauri::State<lan::ManagedServer>,
) -> serde_json::Value {
    lan::clear_pairing_code(&engine, &managed)
}

#[tauri::command(async)]
fn connections_rust() -> serde_json::Value {
    let gh = which::which("gh").ok();
    serde_json::json!({
        "github": {
            "signed_in": github_auth::signed_in(),
            "sign_in_available": github_auth::configured(),
            "storage": github_auth::storage_kind(),
        },
        "gh_cli": {
            "installed": gh.is_some(),
            "path": gh.map(|p| p.to_string_lossy().to_string()),
        },
    })
}

/// Forget the token. Both stores, so signing out means the token is gone rather than gone
/// from whichever one was asked about first.
#[tauri::command(async)]
fn github_sign_out_rust() -> bool {
    github_auth::clear_token()
}

/// Remember that the sign-in was turned down. Not an error and not a degraded app: the check
/// says so once, stops running, and nothing asks again unless the operator comes back to it.
#[tauri::command(async)]
fn github_decline_updates_rust(app: tauri::AppHandle, declined: bool) -> Result<(), String> {
    let engine = app
        .try_state::<LlmEngine>()
        .ok_or_else(|| "settings are not open yet".to_string())?;
    engine
        .db()
        .set_setting(github_auth::DECLINED_SETTING, &serde_json::json!(declined))
        .map_err(|e| format!("could not remember that answer: {e}"))
}

/// The body of the download, shared by the tray's click and the HUD's command so the two cannot
/// drift into disagreeing about what an update is. Blocking, for as long as half a gigabyte
/// takes; returns the verified file and the tag it came from.
fn download_update_to_disk<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<(PathBuf, String), String> {
    if local_only_enabled(app) {
        return Err(local_only::refusal("nothing was downloaded"));
    }
    let release = releases::latest(UPDATE_REPO, USER_AGENT).map_err(|e| e.message())?;
    let asset = release.asset.ok_or_else(|| {
        format!(
            "release {} has no bundle for this platform attached to it",
            release.tag
        )
    })?;
    let total = asset.size;
    let emitter = app.clone();
    let path = releases::download_and_verify(UPDATE_REPO, &asset, USER_AGENT, move |done, _| {
        let _ = emitter.emit(
            "update-download-progress",
            serde_json::json!({ "done": done, "total": total }),
        );
    })
    .map_err(|e| e.message())?;
    Ok((path, release.tag))
}

/// Download the latest release's bundle for this platform and verify its signature, emitting
/// `update-download-progress` as it goes for the progress bar the HUD already draws (step 31).
///
/// Nothing is installed. The bundle is half a gigabyte and it replaces the app the operator is
/// looking at, so this ends with a verified file and its path, and the last step is theirs.
#[tauri::command(async)]
fn download_update_rust(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let (path, tag) = download_update_to_disk(&app)?;
    Ok(serde_json::json!({
        "path": path.to_string_lossy(),
        "name": path.file_name().map(|n| n.to_string_lossy().to_string()),
        "tag": tag,
    }))
}

/// Open the folder a verified download landed in, so the operator can run the installer from
/// somewhere they can see rather than from a path read off a message.
#[tauri::command(async)]
fn reveal_update_download_rust() -> Result<(), String> {
    let dir = releases::download_dir();
    if !dir.exists() {
        return Err("nothing has been downloaded yet".to_string());
    }
    paths::open_in_file_manager(&dir)
}

/// Rust-native equivalent for the frontend of get_version_info -- current version string
/// plus the exact commit this build came from, for display in the HUD.
#[tauri::command(async)]
fn get_version_info() -> serde_json::Value {
    serde_json::json!({
        "version": APP_VERSION,
        "pr_rev": BUILT_PR_REV,
        "commit": BUILT_COMMIT,
        "commit_short": short_hash(BUILT_COMMIT),
    })
}

/// Compares the running build's baked-in commit against the latest commit on `main`, and
/// reflects the result in the tray tooltip and the "Check for Updates" menu item's label --
/// and in `update_available`, which the menu click handler reads to decide whether the next
/// click should check again or actually install the update (see perform_update). Thin
/// wrapper around compute_update_status that adds the tray-specific UI updates.
fn run_update_check<R: tauri::Runtime>(
    tray: &TrayIcon<R>,
    update_item: &MenuItem<R>,
    update_available: &AtomicBool,
    local_only: bool,
    declined: bool,
) {
    // Said plainly in the tray rather than left as a check that quietly never runs: a
    // switched-off update check should look switched off, not broken.
    if local_only {
        println!("[AETHER1] Local-only mode: update check skipped (GitHub not contacted).");
        let _ = update_item.set_text("\u{1f512} Updates off (local-only)");
        update_available.store(false, Ordering::Relaxed);
        return;
    }

    // Turned down rather than broken, and the tray says which. Nothing here nags: the label is
    // a statement, and clicking it checks again for somebody who has changed their mind.
    if declined {
        let _ = update_item.set_text("\u{1f512} Updates not checked (not signed in)");
        update_available.store(false, Ordering::Relaxed);
        return;
    }

    let status = compute_update_status(local_only, declined);

    if !status.checked {
        if let Some(e) = &status.error {
            eprintln!("[AETHER1] Update check failed: {e}");
        }
        // Leave update_available and the menu label as-is if we already know an update
        // was available -- a transient network error re-checking shouldn't erase that
        // state or make the label lie about what the next click will do.
        if !update_available.load(Ordering::Relaxed) {
            let _ = update_item.set_text("🔄 Check for Updates");
        }
        return;
    }

    update_available.store(!status.up_to_date, Ordering::Relaxed);

    if status.up_to_date {
        println!(
            "[AETHER1] Update check: up to date ({}, build {})",
            APP_VERSION,
            short_hash(BUILT_COMMIT)
        );
        let _ = tray.set_tooltip(Some(match status.latest_tag.as_deref() {
            // An installed copy has no commit to show and no use for one: the release tag is
            // the thing it was compared against.
            Some(tag) => format!("{APP_VERSION} -- running, up to date with {tag}"),
            None => format!(
                "{APP_VERSION} -- running (build {}, up to date)",
                short_hash(BUILT_COMMIT)
            ),
        }));
        let _ = update_item.set_text("✅ Up to Date");
    } else if let Some(tag) = status.latest_tag.clone() {
        // Release mode: a version number, not a commit hash. "Download" rather than "install",
        // because that is all the click does -- see perform_update_core.
        println!("[AETHER1] Update check: {tag} is published (running {APP_VERSION})");
        let _ = tray.set_tooltip(Some(format!(
            "{APP_VERSION} -- {tag} is available -- click \"Update Available\" in the tray menu \
             to download and check it"
        )));
        let _ = update_item.set_text("\u{2b06} Update Available (click to download)");
    } else {
        let latest = status.latest_commit.as_deref().unwrap_or("unknown");
        println!(
            "[AETHER1] Update check: new commit available (running {}, latest {})",
            short_hash(BUILT_COMMIT),
            short_hash(latest)
        );
        let _ = tray.set_tooltip(Some(format!(
            "{APP_VERSION} -- update available (running {}, latest {}) -- click \"Update Available\" in the tray menu to install",
            short_hash(BUILT_COMMIT),
            short_hash(latest)
        )));
        let _ = update_item.set_text("⬆ Update Available (click to install)");
    }
}

/// Which step of the update sequence failed, so callers (tray UI, the frontend) can show a
/// specific message instead of a generic "it broke somewhere".
enum UpdateStage {
    Pull,
    Build,
    Relaunch,
}

/// How many steps an update is made of, so the HUD can say "step 2 of 5" instead of
/// showing a bar that moves when it feels like it.
const UPDATE_STEPS: u8 = 5;

/// Says where an update has got to, on the `update-progress` event.
///
/// `label` is the step in a sentence; `detail` is the line git or cargo last printed,
/// which is the part that was missing when the whole of a two-minute rebuild was one bar
/// and the words "Applying update". Both are sent every time, so a listener that only has
/// room for one line can pick, and the panel can show both.
fn emit_update_progress<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    step: u8,
    label: &str,
    detail: &str,
    percent: u8,
) {
    let _ = app.emit(
        "update-progress",
        serde_json::json!({
            "step": step,
            "steps": UPDATE_STEPS,
            "label": label,
            "detail": detail,
            "percent": percent,
        }),
    );
    if detail.is_empty() {
        println!("[AETHER1] Update ({step}/{UPDATE_STEPS}) {label}");
    } else {
        println!("[AETHER1] Update ({step}/{UPDATE_STEPS}) {label} -- {detail}");
    }
}

/// The last `update-progress` of an update that finished, or failed, without this process
/// exiting.
///
/// A rebuild that succeeds never needs one: `perform_update_core` relaunches and exits, and
/// the strip goes with the window. The two that do are a failure, and a release-mode
/// download, which ends with a file and leaves the app running. Before these existed the
/// only consumer of `update-progress` was registered inside the Settings button's own click
/// handler, so an update started from a conversation emitted five steps into nothing and
/// then went quiet whatever happened -- while the companion had already told the operator
/// the app would restart itself.
///
/// A flag rather than a label the frontend matches on: "Update failed" is a sentence, and a
/// sentence is the wrong thing for one half of a program to recognise the other half's
/// outcome by.
fn emit_update_outcome<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    label: &str,
    detail: &str,
    failed: bool,
) {
    let _ = app.emit(
        "update-progress",
        serde_json::json!({
            "step": UPDATE_STEPS,
            "steps": UPDATE_STEPS,
            "label": label,
            "detail": detail,
            "percent": 100,
            "failed": failed,
            "done": !failed,
        }),
    );
    if failed {
        eprintln!("[AETHER1] Update failed: {label} -- {detail}");
    } else {
        println!("[AETHER1] Update: {label} -- {detail}");
    }
}

/// Runs the rebuild with its output read rather than inherited, so the HUD can show which
/// crate cargo is on right now, and so a failure arrives as the compiler's own last words
/// rather than as "rebuild did not succeed" -- which was the whole of what an operator got
/// out of the longest and most failure-prone step of an update.
///
/// stdout and stderr are read on threads of their own: cargo writes its progress to stderr
/// and a pipe that nobody drains fills up and stalls the build it is watching.
fn run_build_with_progress<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    mut command: Command,
) -> Result<(), String> {
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc;

    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start the rebuild: {e}"))?;

    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        }));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        }));
    }
    drop(tx);

    // The last dozen lines, kept for the failure message: cargo puts the error itself
    // several lines above the end, so one line is never enough, and the whole log is far
    // more than a panel can hold.
    let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut compiled: u32 = 0;
    for line in rx {
        let trimmed = line.trim().to_string();
        if trimmed.is_empty() {
            continue;
        }
        if tail.len() == 12 {
            tail.pop_front();
        }
        tail.push_back(trimmed.clone());
        if trimmed.starts_with("Compiling") || trimmed.starts_with("Building") {
            compiled += 1;
        }
        // 45% to 88%, estimated from crates compiled so far against a typical full
        // rebuild. A rebuild's real total is not known until it is over, so this is an
        // estimate that keeps moving rather than a percentage pretending to be exact.
        let percent = 45 + (compiled.min(300) * 43 / 300) as u8;
        emit_update_progress(app, 4, "Rebuilding Aether1", &trimmed, percent);
    }
    for reader in readers {
        let _ = reader.join();
    }

    let status = child
        .wait()
        .map_err(|e| format!("the rebuild could not be waited on: {e}"))?;
    if status.success() {
        return Ok(());
    }
    let detail = tail.iter().cloned().collect::<Vec<_>>().join("\n");
    Err(if detail.is_empty() {
        match status.code() {
            Some(code) => format!("the rebuild failed (it exited {code}, and said nothing)"),
            None => "the rebuild was killed before it finished".to_string(),
        }
    } else {
        format!("the rebuild failed, and this is what it last printed:\n{detail}")
    })
}

/// Runs a git subcommand in `root` with its output captured, so a failure can be reported
/// with git's own words instead of a bare exit code.
///
/// This app is a windowed process (`windows_subsystem = "windows"`), which makes every
/// shortcut here load-bearing on Windows. Inherited stdio would send git's diagnostics to a
/// console that does not exist, which is exactly how "git pull did not succeed" came to be
/// the whole of what an operator was told; a spawned console-mode child would also flash a
/// window (see paths::suppress_console_window); and a git that decides to *prompt* -- for a
/// password, for a passphrase -- would wait forever on a terminal nobody can type into, so
/// GIT_TERMINAL_PROMPT=0 turns that hang into an error with a name. Credential helpers with
/// their own GUI (Git Credential Manager, the usual one on Windows) are unaffected.
fn run_git(root: &std::path::Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut cmd = crate::paths::quiet_command("git");
    cmd.args(args)
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    cmd.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            // The single most likely Windows cause, and the one the old message hid
            // completely: the app is launched from Explorer or a shortcut, and whatever
            // PATH that inherited has no git in it -- commonly because git was installed
            // after the session that started the app began.
            "git was not found on PATH, so there is nothing here to pull with -- install \
             Git (git-scm.com on Windows) and start AETHER1 again from a fresh session, \
             or pull by hand in the checkout"
                .to_string()
        } else {
            format!("could not run git: {e}")
        }
    })
}

/// Turns a failed git invocation into a message worth showing: what was being attempted,
/// then git's own stderr, capped so a wall of output cannot fill the panel.
fn git_failure(action: &str, out: &std::process::Output) -> String {
    let mut detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if detail.is_empty() {
        detail = String::from_utf8_lossy(&out.stdout).trim().to_string();
    }
    let detail = detail
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join("\n");
    if detail.is_empty() {
        match out.status.code() {
            Some(code) => format!("{action} failed (git exited {code}, and said nothing)"),
            None => format!("{action} failed (git was killed before it finished)"),
        }
    } else {
        format!("{action} failed: {detail}")
    }
}

/// Actually applies an update: a fetch and a fast-forward (see the auth note on github_token),
/// rebuild, then relaunch the freshly built binary and exit this process so the new build
/// takes over. Blocking (a rebuild can take over a minute); always call this off the main
/// thread. On success this process exits and never returns to the caller; on failure it
/// returns which stage failed.
///
/// Windows has no XDG-style stable install location -- start.bat just builds straight into
/// src-tauri/target/release/aether1.exe and runs it from there -- so on Windows this rebuilds
/// in place via `cargo build --release` and relaunches that same .exe (see the Windows branch
/// below for why the running exe has to be renamed out of the way first). Elsewhere it
/// delegates to scripts/install_desktop_app.sh, which also copies the binary to
/// $HOME/.local/bin/aether1 and refreshes the desktop launcher entry.
fn perform_update_core<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<(), (UpdateStage, String)> {
    // `git pull` is a network fetch like any other, and it rewrites the running install.
    // Local-only mode stops it here rather than only hiding the button that starts it.
    if local_only_enabled(app) {
        return Err((
            UpdateStage::Pull,
            local_only::refusal("no update was pulled"),
        ));
    }

    // An installed copy has no checkout to pull and no toolchain to rebuild with, so this is
    // not its update path at all: it downloads the signed bundle instead (see releases.rs, and
    // download_update_rust for the HUD's route to the same thing). Refused here rather than
    // attempted, because `git pull` in a directory that is not a repository fails with git's
    // words rather than with anything an operator can act on.
    if releases::mode() == releases::Mode::Release {
        return Err((
            UpdateStage::Pull,
            "this copy was installed rather than cloned, so there is nothing to pull -- the \
             update is a signed bundle, downloaded from Settings or with `aether1 update`"
                .to_string(),
        ));
    }

    let root = project_root();

    // `git pull --ff-only` as one opaque call was the whole of the diagnosis an operator
    // got: every distinct cause -- no git, no checkout, a dirty tree, no upstream, a
    // refused fetch, a diverged branch -- arrived as the same four words. It is taken apart
    // here so each one is named where it happens, and so the ones that are *not* failures
    // of the network (the first three) never reach the network at all.
    let git = |args: &[&str]| run_git(&root, args).map_err(|e| (UpdateStage::Pull, e));

    emit_update_progress(
        app,
        1,
        "Checking the checkout",
        &root.display().to_string(),
        5,
    );

    let inside = git(&["rev-parse", "--is-inside-work-tree"])?;
    if !inside.status.success() {
        return Err((
            UpdateStage::Pull,
            format!(
                "{} is not a git checkout, so there is nothing to pull",
                root.display()
            ),
        ));
    }

    // A fast-forward will not run over local edits, and git says so in a sentence that
    // names files -- worth passing on, because the usual culprit is a file the build
    // itself rewrote (Cargo.lock after a rebuild is the standing example) rather than
    // anything the operator remembers touching.
    let dirty = git(&["status", "--porcelain", "--untracked-files=no"])?;
    if dirty.status.success() {
        let stdout = String::from_utf8_lossy(&dirty.stdout);
        let changed: Vec<&str> = stdout
            .lines()
            .filter_map(|line| line.get(3..))
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        if !changed.is_empty() {
            let shown = changed
                .iter()
                .take(5)
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            let rest = changed.len().saturating_sub(5);
            let rest = if rest > 0 {
                format!(" and {rest} more")
            } else {
                String::new()
            };
            return Err((
                UpdateStage::Pull,
                format!(
                    "the checkout has uncommitted changes ({shown}{rest}), and git will not \
                     fast-forward over them -- commit, stash or `git checkout --` them in \
                     the checkout, then update again"
                ),
            ));
        }
    }

    let upstream = git(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])?;
    if !upstream.status.success() {
        let branch = git(&["rev-parse", "--abbrev-ref", "HEAD"])?;
        let branch = String::from_utf8_lossy(&branch.stdout).trim().to_string();
        let detail = if branch.is_empty() || branch == "HEAD" {
            "this checkout is on a detached HEAD, so git has nowhere to pull from -- \
             `git checkout main` in the checkout puts it back on a branch"
                .to_string()
        } else {
            format!(
                "branch `{branch}` has no upstream, so git has nowhere to pull from -- \
                 `git branch --set-upstream-to=origin/main` in the checkout is the fix"
            )
        };
        return Err((UpdateStage::Pull, detail));
    }
    let upstream = String::from_utf8_lossy(&upstream.stdout).trim().to_string();

    // Asked before the fetch and before the rebuild, because on a branch that does not
    // track `main` both of them work perfectly and achieve nothing (see
    // `off_update_branch`). The cost of finding that out at the end was a full release
    // build and a relaunch into the identical version.
    if let Some(why) = off_update_branch(&root) {
        return Err((UpdateStage::Pull, why));
    }

    let before = git(&["rev-parse", "--short", "HEAD"])?;
    let before = String::from_utf8_lossy(&before.stdout).trim().to_string();

    emit_update_progress(
        app,
        2,
        &format!("Fetching from {upstream}"),
        &format!("at {before}"),
        15,
    );
    let fetched = git(&["fetch", "--quiet"])?;
    if !fetched.status.success() {
        return Err((UpdateStage::Pull, git_failure("git fetch", &fetched)));
    }

    // How far behind, said in commits. It is the one number that tells an operator
    // whether they are about to wait on a one-line change or on a month of them.
    let behind = git(&["rev-list", "--count", &format!("HEAD..{upstream}")])?;
    let behind = String::from_utf8_lossy(&behind.stdout).trim().to_string();
    let behind_note = match behind.as_str() {
        "" => String::new(),
        "0" => "already level with the remote".to_string(),
        "1" => "1 commit to apply".to_string(),
        n => format!("{n} commits to apply"),
    };

    emit_update_progress(
        app,
        3,
        &format!("Fast-forwarding to {upstream}"),
        &behind_note,
        30,
    );
    let merged = git(&["merge", "--ff-only", &upstream])?;
    if !merged.status.success() {
        return Err((
            UpdateStage::Pull,
            git_failure("git merge --ff-only", &merged),
        ));
    }

    let after = git(&["log", "-1", "--format=%h %s"])?;
    let after = String::from_utf8_lossy(&after.stdout).trim().to_string();
    emit_update_progress(
        app,
        3,
        &format!("Fast-forwarded to {upstream}"),
        &if after.is_empty() {
            format!("was {before}")
        } else {
            format!("{before} -> {after}")
        },
        40,
    );

    let new_binary = if cfg!(target_os = "windows") {
        let release_dir = root.join("src-tauri").join("target").join("release");
        let target_exe = release_dir.join("aether1.exe");

        // Unlike a plain overwrite-by-rename on Linux (see the "Text file busy" note in
        // install_desktop_app.sh), Windows won't let the linker write straight over the
        // .exe this very process is running from -- it stays open for execution and the
        // write fails with a sharing violation (LNK1104). Windows *does* allow renaming a
        // running executable's file out from under it (the already-loaded image keeps
        // running on its open handle), so move it aside first to free up the path for
        // `cargo build --release` to write a fresh one to.
        let old_exe = release_dir.join("aether1.exe.old");
        let _ = std::fs::remove_file(&old_exe); // leftover .old from a previous update, if any
        if target_exe.exists() {
            if let Err(e) = std::fs::rename(&target_exe, &old_exe) {
                return Err((
                    UpdateStage::Build,
                    format!("could not move the running binary aside before rebuilding: {e}"),
                ));
            }
        }

        emit_update_progress(
            app,
            4,
            "Rebuilding Aether1",
            "cargo build --release (this is the long step)",
            45,
        );
        let mut build = crate::paths::quiet_command("cargo");
        build.args(["build", "--release"]);
        build.current_dir(root.join("src-tauri"));
        run_build_with_progress(app, build).map_err(|e| (UpdateStage::Build, e))?;

        target_exe
    } else {
        emit_update_progress(
            app,
            4,
            "Rebuilding and installing Aether1",
            "scripts/install_desktop_app.sh (this is the long step)",
            45,
        );
        let mut build = crate::paths::quiet_command("bash");
        build.arg(root.join("scripts").join("install_desktop_app.sh"));
        build.current_dir(&root);
        run_build_with_progress(app, build).map_err(|e| (UpdateStage::Build, e))?;

        // Relaunch the installed copy at ~/.local/bin/aether1 (see
        // scripts/install_desktop_app.sh), not the raw build artifact under
        // src-tauri/target/ -- the whole point of that install step is that the
        // launcher (and now the self-update relaunch too) runs from a stable
        // location, not from wherever this checkout happens to live.
        std::env::var("HOME")
            .map(|home| {
                PathBuf::from(home)
                    .join(".local")
                    .join("bin")
                    .join("aether1")
            })
            .unwrap_or_else(|_| {
                root.join("src-tauri")
                    .join("target")
                    .join("release")
                    .join("aether1")
            })
    };

    emit_update_progress(
        app,
        5,
        "Restarting Aether1",
        &new_binary.display().to_string(),
        95,
    );
    match crate::paths::quiet_command(&new_binary)
        .current_dir(&root)
        .spawn()
    {
        Ok(_child) => {
            note_expected_exit(app);
            app.exit(0);
            Ok(())
        }
        Err(e) => Err((UpdateStage::Relaunch, format!("relaunch failed: {e}"))),
    }
}

/// Remember, just before ending this process on purpose, that we ended it -- so the copy
/// that starts next does not report our own teardown as a crash.
///
/// AETHER1's renderer aborts on the way out (a WebKitGTK/Mesa teardown bug), and the
/// relaunch after an update puts a fresh copy there to watch it happen, so updating
/// reliably produced a CRASH DETECTED card for the shutdown the operator had just asked
/// for. Written to settings rather than to a file because settings already outlive the
/// process and the watcher already holds the database it would have to read.
///
/// Best effort throughout: a record that does not get written costs one card an operator
/// has seen before, and nothing here is worth delaying an exit over.
fn note_expected_exit<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    let record = watchers::crash::ExpectedExit::for_this_process();
    let Ok(value) = serde_json::to_value(&record) else {
        return;
    };
    let engine = app.state::<LlmEngine>();
    let _ = engine
        .db()
        .set_setting(watchers::crash::EXPECTED_EXIT_SETTING, &value);
}

/// Tray-specific wrapper around perform_update_core that keeps the tray tooltip and menu
/// label updated through each stage, so a failure is visible in the tray instead of silent.
fn perform_update<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    tray: &TrayIcon<R>,
    update_item: &MenuItem<R>,
) {
    // An installed copy's "update" is a download, and it stops at a verified file. Handing the
    // last step to the operator is the point rather than a shortcoming: this is half a gigabyte
    // replacing the app they are looking at, and an app that swaps itself out from under
    // somebody while they are using it is the behaviour nobody asks for and everybody
    // remembers.
    if releases::mode() == releases::Mode::Release {
        let _ = tray.set_tooltip(Some("AETHER1 -- downloading the update...".to_string()));
        let _ = update_item.set_text("\u{23f3} Downloading...");
        match download_update_to_disk(app) {
            Ok((path, tag)) => {
                let _ = tray.set_tooltip(Some(format!(
                    "AETHER1 -- {tag} downloaded, signature checked: {}",
                    path.display()
                )));
                let _ = update_item.set_text("\u{1f4e6} Downloaded (click to open the folder)");
                // Opened rather than described: a path read off a tooltip is a path typed out by
                // hand.
                if let Some(dir) = path.parent() {
                    let _ = paths::open_in_file_manager(dir);
                }
            }
            Err(e) => {
                eprintln!("[AETHER1] Update download failed: {e}");
                let _ = tray.set_tooltip(Some(format!("AETHER1 -- update download failed: {e}")));
                let _ = update_item.set_text("\u{26a0} Download Failed (see logs)");
            }
        }
        return;
    }

    let _ = tray.set_tooltip(Some("AETHER1 -- updating (git pull)...".to_string()));
    let _ = update_item.set_text("⏳ Updating...");

    if let Err((stage, msg)) = perform_update_core(app) {
        eprintln!("[AETHER1] Update failed: {msg}");
        let stage_label = match stage {
            UpdateStage::Pull => "git pull",
            UpdateStage::Build => "build",
            UpdateStage::Relaunch => "relaunch",
        };
        let _ = tray.set_tooltip(Some(format!(
            "AETHER1 -- update failed ({stage_label}) -- see terminal output for details"
        )));
        let _ = update_item.set_text("⚠ Update Failed (see logs)");
    }
    // No else branch: on success perform_update_core calls app.exit(0) and this process is
    // gone, so there's nothing left to update the tray with.
}

/// Rust-native equivalent for the frontend of the tray's install-update action. Blocking
/// (a rebuild can take over a minute) -- the frontend should show a "working" state while
/// this call is in flight. On success this process exits before ever returning a response,
/// so the frontend only ever observes this call either hang (app about to exit) or reject.
#[tauri::command(async)]
fn apply_update_rust(app: tauri::AppHandle) -> Result<(), String> {
    perform_update_core(&app).map_err(|(stage, msg)| update_failure(stage, &msg))
}

/// Which step it died on, in front of the message. An operator reading "fatal: couldn't
/// find remote ref" has no way of telling the fetch from the rebuild otherwise, and the two
/// have nothing in common to try next.
///
/// Shared by the HUD's button and by the companion's `install_update` tool, which starts
/// the same install from a conversation and has to report the same failure in the same
/// words -- see `tools::update`.
fn update_failure(stage: UpdateStage, msg: &str) -> String {
    let where_it_failed = match stage {
        UpdateStage::Pull => "Pulling the latest changes failed",
        UpdateStage::Build => "Rebuilding failed",
        UpdateStage::Relaunch => "Restarting the new build failed",
    };
    format!("{where_it_failed}: {msg}")
}

/// Is anything AETHER1 draws actually on a screen right now?
///
/// Every window it owns counts, not just the HUD: the desktop sprite and the fullscreen face
/// read the same telemetry, and the avatar in them animates. A window that is hidden (closed
/// to the tray) or minimised is not on screen; a window merely behind another one is, because
/// no platform tells us otherwise reliably and guessing wrong here would stop the panel
/// updating for someone looking straight at it.
fn any_window_on_screen(app: &tauri::AppHandle) -> bool {
    app.webview_windows().values().any(|window| {
        // Unknown means yes. A window whose state cannot be read is not grounds for deciding
        // nobody is looking.
        let visible = window.is_visible().unwrap_or(true);
        let minimized = window.is_minimized().unwrap_or(false);
        visible && !minimized
    })
}

/// The HUD saying it can be seen again.
///
/// The telemetry loop parks when no window is on screen, and a window event is usually what
/// brings it back -- but the webview knows about its own visibility before the platform tells
/// us anything (a tab switch, a page coming back from `document.hidden`), and on some window
/// managers it is the only one that knows. So the frontend calls this on becoming visible and
/// the loop reads the machine on the next instant instead of up to HIDDEN_RECHECK later.
#[tauri::command(async)]
fn wake_telemetry_rust(pulse: tauri::State<Arc<llm::Pulse>>) {
    pulse.wake();
}

/// Rust-native equivalent of POST /api/chat (backend/main.py), minus voice generation --
/// the frontend calls generate_speech_rust separately for that, matching the two-command
/// split the rest of this file already uses instead of one do-everything endpoint. Body
/// lives in commands::generate_response, shared with the axum server's /api/chat handler.
#[tauri::command(async)]
fn generate_response_rust(
    engine: tauri::State<LlmEngine>,
    managed_ollama: tauri::State<background_services::ManagedOllama>,
    prompt: String,
    session_id: Option<String>,
) -> Result<serde_json::Value, String> {
    // A turn is about to go to a model. If the idle watch stopped the local server, this is
    // what brings it back before the request goes out; otherwise it just tells the watch the
    // server is still wanted. A cloud turn does neither -- see background_services::note_use.
    background_services::note_use(&engine, &managed_ollama);
    commands::generate_response(&engine, prompt, session_id)
}

/// Rust-native equivalent of POST /api/agent/genesis (backend/main.py), minus TTS audio
/// generation (see generate_speech_rust). Body lives in commands::agent_genesis, shared
/// with the axum server's /api/agent/genesis handler.
/// Streaming counterpart of generate_response_rust: the reply is emitted delta by delta as
/// `chat-delta` events (each tagged with the caller's stream_id so two in-flight turns can't
/// interleave in the UI), and the whole reply still comes back as the return value. The
/// frontend renders the deltas and uses the return value as the authoritative final text.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn generate_response_streaming_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    managed_ollama: tauri::State<background_services::ManagedOllama>,
    prompt: String,
    session_id: Option<String>,
    stream_id: String,
    media: Option<Vec<llm::providers::MediaAttachment>>,
    // The piece of work this turn belongs to, when Chat is open on one. A task id, never
    // a session id -- see `commands::generate_response_streamed_with_media`.
    code_task: Option<String>,
) -> Result<serde_json::Value, String> {
    // A turn is about to go to a model. If the idle watch stopped the local server, this is
    // what brings it back before the request goes out; otherwise it just tells the watch the
    // server is still wanted. A cloud turn does neither -- see background_services::note_use.
    background_services::note_use(&engine, &managed_ollama);
    // The hand-off is emitted on its own event rather than as a first delta, because it is
    // a different speaker: the node leaving says it, and the deltas that follow belong to
    // the one arriving. It always lands before any delta, so the HUD can relabel the reply
    // before there is anything in it.
    let handover_app = app.clone();
    let handover_stream = stream_id.clone();
    // Its own event, for the same reason the hand-off has one: reasoning is not part of
    // the answer, and a frontend that had to pick the two apart out of one stream would be
    // doing the splitting a second time, in a language with no tests on it.
    let thought_app = app.clone();
    let thought_stream = stream_id.clone();
    commands::generate_response_streamed_with_media(
        &engine,
        prompt,
        session_id,
        code_task,
        media.as_deref().unwrap_or(&[]),
        &mut |delta| {
            let _ = app.emit(
                "chat-delta",
                serde_json::json!({ "stream_id": stream_id, "delta": delta }),
            );
        },
        &mut |delta| {
            let _ = thought_app.emit(
                "chat-reasoning",
                serde_json::json!({ "stream_id": thought_stream, "delta": delta }),
            );
        },
        &mut |handover| {
            let mut payload = commands::handover_json(handover);
            if let Some(object) = payload.as_object_mut() {
                object.insert(
                    "stream_id".to_string(),
                    serde_json::Value::String(handover_stream.clone()),
                );
            }
            let _ = handover_app.emit("flow-handover", payload);
        },
    )
}

/// A question for the coding model, streamed back as `code-chat-delta` events the same way
/// the companion's own replies are, and returned whole with the commands it offered.
///
/// `async` for the reason every other long call here is: a local model on a machine without
/// a card can take a minute to answer, and a blocking command holds the window's IPC thread
/// for that whole minute -- which looks exactly like the app having crashed.
#[tauri::command(async)]
fn code_chat_ask_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    managed_ollama: tauri::State<background_services::ManagedOllama>,
    prompt: String,
    stream_id: String,
    task: Option<String>,
) -> Result<code_chat::CodeReply, String> {
    // A turn is about to go to a model. If the idle watch stopped the local server, this is
    // what brings it back before the request goes out; otherwise it just tells the watch the
    // server is still wanted. A cloud turn does neither -- see background_services::note_use.
    background_services::note_use(&engine, &managed_ollama);
    commands::code_chat_ask(&engine, &prompt, task.as_deref(), &mut |delta| {
        let _ = app.emit(
            "code-chat-delta",
            serde_json::json!({ "stream_id": stream_id, "delta": delta }),
        );
    })
}

/// Hands the engine a task and streams what it says while it works.
///
/// `async` for the reason `code_chat_ask_rust` is, only more so: this one can legitimately
/// run for a quarter of an hour, and a blocking command would hold the window's IPC thread
/// for all of it -- which is not "slow", it is a frozen window.
#[tauri::command(async)]
fn code_engine_run_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    managed_ollama: tauri::State<background_services::ManagedOllama>,
    prompt: String,
    stream_id: String,
    task: Option<String>,
) -> Result<commands::EngineReply, String> {
    // The engine reaches the model through the sandbox's model socket, which goes to the
    // same local server the idle watch may have stopped. Same note as a chat turn.
    background_services::note_use(&engine, &managed_ollama);
    commands::code_engine_run(&engine, &prompt, task.as_deref(), &mut |said| {
        let _ = app.emit(
            "code-engine-delta",
            serde_json::json!({ "stream_id": stream_id, "delta": said }),
        );
    })
}

/// Runs the selected Agent Browser analysis profiles through AETHER CODE's shared model.
#[tauri::command(async)]
fn code_agents_ask_rust(
    engine: tauri::State<LlmEngine>,
    managed_ollama: tauri::State<background_services::ManagedOllama>,
    task: String,
    selected_ids: Vec<String>,
    models_by_agent: std::collections::HashMap<String, String>,
    run_mode: String,
) -> Result<Vec<commands::AgentAnalysis>, String> {
    background_services::note_use(&engine, &managed_ollama);
    commands::code_agents_ask(&engine, &task, &selected_ids, &models_by_agent, &run_mode)
}

#[tauri::command(async)]
fn code_local_models_rust() -> Vec<commands::LocalModelChoice> {
    commands::code_local_models()
}

/// Every job and what it runs on, for the pane that lists them.
#[tauri::command(async)]
fn task_seats_rust(engine: tauri::State<LlmEngine>) -> Vec<llm::seats::Seat> {
    commands::task_seats(&engine)
}

/// What a seat may be set to, from the endpoint these jobs run against.
#[tauri::command(async)]
fn task_seat_choices_rust(engine: tauri::State<LlmEngine>) -> commands::SeatChoices {
    commands::task_seat_choices(&engine)
}

/// Earmarks a model for a job, or clears it when `model` is None.
#[tauri::command(async)]
fn set_task_model_rust(
    engine: tauri::State<LlmEngine>,
    kind: String,
    model: Option<String>,
) -> Result<(), String> {
    commands::set_task_model(&engine, &kind, model.as_deref())
}

#[tauri::command(async)]
fn code_set_model_preference_rust(
    engine: tauri::State<LlmEngine>,
    model: String,
) -> Result<(), String> {
    commands::code_set_model_preference(&engine, &model)
}

/// Runs one explicit AETHER CODE command approval from the operator.
#[tauri::command(async)]
fn code_run_approved_rust(
    engine: tauri::State<LlmEngine>,
    command: String,
    remember_similar: bool,
    before: Option<Vec<String>>,
) -> Result<String, String> {
    commands::code_run_approved(
        &engine,
        &command,
        remember_similar,
        before.as_deref().unwrap_or_default(),
    )
}

/// Makes ~/Projects/<name> and makes it the AETHER CODE project folder.
#[tauri::command(async)]
fn code_new_project_rust(engine: tauri::State<LlmEngine>, name: String) -> Result<String, String> {
    commands::code_new_project(&engine, &name)
}

/// Where an approved command runs, and the line To terminal types to run it there too.
/// `before` is the suggestion's lines above it, so a cd among them carries.
#[tauri::command(async)]
fn code_run_folder_rust(
    engine: tauri::State<LlmEngine>,
    command: String,
    before: Option<Vec<String>>,
) -> serde_json::Value {
    commands::code_run_folder(&engine, &command, before.as_deref().unwrap_or_default())
}

#[tauri::command(async)]
fn code_chat_history_rust(
    engine: tauri::State<LlmEngine>,
    task: Option<String>,
) -> Result<Vec<serde_json::Value>, String> {
    commands::code_chat_history(&engine, task.as_deref())
}

#[tauri::command(async)]
fn code_chat_clear_rust(
    engine: tauri::State<LlmEngine>,
    task: Option<String>,
) -> Result<(), String> {
    commands::code_chat_clear(&engine, task.as_deref())
}

/// The pieces of work AETHER CODE has on, newest activity first within each group.
#[tauri::command(async)]
fn code_tasks_rust(engine: tauri::State<LlmEngine>) -> Vec<code_tasks::Listed> {
    commands::code_tasks_list(&engine)
}

#[tauri::command(async)]
fn code_journal_rust(
    engine: tauri::State<LlmEngine>,
    task: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<llm::ActionRecord>, String> {
    commands::code_journal(&engine, task.as_deref(), limit)
}

#[tauri::command(async)]
fn code_checkpoint_preview_rust(
    engine: tauri::State<LlmEngine>,
    reference: String,
) -> Result<code_checkpoint::Preview, String> {
    commands::code_checkpoint_preview(&engine, Some(&reference))
}

#[tauri::command(async)]
fn code_checkpoint_list_rust(
    engine: tauri::State<LlmEngine>,
) -> Result<Vec<code_checkpoint::Checkpoint>, String> {
    commands::code_checkpoint_list(&engine)
}

#[tauri::command(async)]
fn code_checkpoint_restore_rust(
    engine: tauri::State<LlmEngine>,
    reference: String,
    fingerprint: String,
) -> Result<String, String> {
    commands::code_checkpoint_restore(&engine, &reference, &fingerprint)
}

#[tauri::command(async)]
fn code_task_create_rust(
    engine: tauri::State<LlmEngine>,
    title: Option<String>,
) -> Result<code_tasks::Task, String> {
    commands::code_task_create(&engine, title.as_deref().unwrap_or(""))
}

#[tauri::command(async)]
fn code_task_focus_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
) -> Result<code_tasks::Task, String> {
    commands::code_task_focus(&engine, &id)
}

#[tauri::command(async)]
fn code_task_rename_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    title: String,
) -> Result<code_tasks::Task, String> {
    commands::code_task_rename(&engine, &id, &title)
}

#[tauri::command(async)]
fn code_task_kind_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    kind: Option<String>,
) -> Result<code_tasks::Task, String> {
    commands::code_task_set_kind(&engine, &id, kind.as_deref())
}

#[tauri::command(async)]
fn code_task_model_rust(
    engine: tauri::State<LlmEngine>,
    task: Option<String>,
) -> Result<code_tasks::TaskModel, String> {
    commands::code_task_model(&engine, task.as_deref())
}

#[tauri::command(async)]
fn code_task_done_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    done: bool,
) -> Result<code_tasks::Task, String> {
    commands::code_task_set_done(&engine, &id, done)
}

#[tauri::command(async)]
fn code_task_brief_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    brief: Option<String>,
) -> Result<code_tasks::Task, String> {
    commands::code_task_set_brief(&engine, &id, brief.as_deref())
}

#[tauri::command(async)]
fn code_task_pin_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    pinned: bool,
) -> Result<code_tasks::Task, String> {
    commands::code_task_set_pinned(&engine, &id, pinned)
}

#[tauri::command(async)]
fn code_task_delete_rust(engine: tauri::State<LlmEngine>, id: String) -> Result<(), String> {
    commands::code_task_delete(&engine, &id)
}

/// The desktop app's crew for unattended work.
///
/// An app handle rather than an `Arc<LlmEngine>`, because the engine is Tauri-managed state
/// and what `state()` hands back is borrowed from the handle. That is the whole reason
/// `Crew` lends its database instead of returning one. See `code_unattended`.
struct AppCrew {
    app: tauri::AppHandle,
}

impl code_unattended::Crew for AppCrew {
    fn with_db(&self, hand: &mut dyn FnMut(&llm::MemoryDb)) {
        let engine = self.app.state::<LlmEngine>();
        hand(engine.db());
    }

    fn work(&self, task: &str, prompt: &str) -> Result<i32, String> {
        let engine = self.app.state::<LlmEngine>();
        let mut nowhere = |_line: &str| {};
        commands::code_engine_run(&engine, prompt, Some(task), &mut nowhere)
            .map(|reply| reply.status)
    }

    fn review(&self, task: &str, since: Option<&str>) -> Result<code_review::Review, String> {
        let engine = self.app.state::<LlmEngine>();
        let task = code_tasks::resolve(engine.db(), Some(task))?;
        code_review::review_task(engine.db(), &task, since)
    }
}

/// Marks what the piece of work has changed, because the operator asked for it now.
#[tauri::command(async)]
fn code_review_now_rust(
    engine: tauri::State<LlmEngine>,
    task: Option<String>,
) -> Result<code_review::Review, String> {
    commands::code_review_now(&engine, task.as_deref())
}

/// What is waiting to run on its own, and what has already run.
#[tauri::command(async)]
fn code_unattended_rust(engine: tauri::State<LlmEngine>) -> code_unattended::Board {
    commands::code_unattended_board(&engine)
}

/// Sets pieces of work going on their own, one after another.
#[tauri::command(async)]
fn code_unattended_start_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    tasks: Vec<String>,
) -> Result<code_unattended::Board, String> {
    let board = commands::code_unattended_queue(&engine, &tasks)?;
    code_unattended::go(AppCrew { app });
    Ok(board)
}

/// Takes everything off the queue. Anything already going finishes.
#[tauri::command(async)]
fn code_unattended_stop_rust(engine: tauri::State<LlmEngine>) -> Result<usize, String> {
    commands::code_unattended_stop(&engine)
}

/// Breaks a goal into jobs and shows them. Creates nothing. See `code_foreman`.
#[tauri::command(async)]
fn code_plan_rust(
    engine: tauri::State<LlmEngine>,
    goal: String,
) -> Result<code_foreman::Plan, String> {
    commands::code_plan(&engine, &goal)
}

/// Puts the jobs the operator kept on the board. Starts none of them.
#[tauri::command(async)]
fn code_plan_mint_rust(
    engine: tauri::State<LlmEngine>,
    briefs: Vec<code_foreman::Brief>,
) -> Result<Vec<code_tasks::Task>, String> {
    commands::code_plan_mint(&engine, &briefs)
}

/// The drop box: what one piece of work has left for the next. See `code_scratch`.
#[tauri::command(async)]
fn code_scratch_list_rust(
    engine: tauri::State<LlmEngine>,
) -> Result<Vec<code_scratch::Result_>, String> {
    commands::code_scratch_list(&engine)
}

/// One result's content. Untrusted: a model inside a box wrote it.
#[tauri::command(async)]
fn code_scratch_read_rust(engine: tauri::State<LlmEngine>, id: String) -> Result<String, String> {
    commands::code_scratch_read(&engine, &id)
}

#[tauri::command(async)]
fn code_scratch_publish_rust(
    engine: tauri::State<LlmEngine>,
    task: Option<String>,
    name: String,
    shape: String,
    title: Option<String>,
) -> Result<code_scratch::Result_, String> {
    commands::code_scratch_publish(
        &engine,
        task.as_deref(),
        &name,
        &shape,
        title.as_deref().unwrap_or_default(),
    )
}

#[tauri::command(async)]
fn code_scratch_clear_rust(engine: tauri::State<LlmEngine>) -> Result<usize, String> {
    commands::code_scratch_clear(&engine)
}

/// What only the running desktop process can answer about itself, gathered in one place so
/// both the command below and the startup check read the same facts. See doctor.rs for why
/// these are passed in rather than probed: a fact nobody can establish is reported as unknown,
/// never as healthy.
fn doctor_facts(app: &tauri::AppHandle) -> doctor::Facts {
    let window = app.get_webview_window(MAIN_LABEL);
    doctor::Facts {
        in_app: true,
        hud_windows: Some(window.is_some() as u32),
        // `is_visible` is a round trip into the webview's own process: a window that answers
        // it is answering, which is as much as can be asked without waiting on JavaScript.
        hud_responding: window.map(|window| window.is_visible().is_ok()),
        managed_ollama: Some(
            app.state::<background_services::ManagedOllama>()
                .is_managed(),
        ),
        local_server_asleep: Some(
            app.state::<background_services::ManagedOllama>()
                .is_sleeping(),
        ),
        hotkey_registered: hotkey::registered(),
        // This process is the desktop app; the server is a separate invocation, and the port
        // probe in doctor.rs is what says whether one is up.
        serving: None,
        lan: None,
        mdns_announcing: None,
        tls_fingerprint: None,
    }
}

/// Settings -> Diagnostics: every check, and what AETHER1 would repair about the failing ones.
/// Reading this changes nothing.
#[tauri::command(async)]
fn doctor_report_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
) -> Result<serde_json::Value, String> {
    Ok(commands::doctor_report(&engine, doctor_facts(&app)))
}

/// One repair, because the operator pressed the button for it. **This command is the
/// go-ahead** -- nothing else in the app calls it, nothing calls it on a timer, and
/// `doctor::apply` refuses the same repair twice in one session.
#[tauri::command(async)]
fn doctor_repair_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    check: String,
    repair: String,
) -> Result<serde_json::Value, String> {
    // The one repair that needs a handle this command has and doctor.rs does not.
    let handle = app.clone();
    let in_app = move |_repair: doctor::RepairId| -> Result<String, String> {
        hotkey::reregister_from_settings(&handle).map(|()| "re-registered the hotkey".to_string())
    };
    commands::doctor_repair(&engine, &check, &repair, Some(&in_app))
}

/// Every repair AETHER1 can make to itself, because the operator pressed "Fix what you can".
/// **This command is the go-ahead** for the pass, the way `doctor_repair_rust` is for one
/// repair. Nothing needing root is attempted here; those come back with their command.
#[tauri::command(async)]
fn doctor_attend_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
) -> Result<serde_json::Value, String> {
    let handle = app.clone();
    let in_app = move |_repair: doctor::RepairId| -> Result<String, String> {
        hotkey::reregister_from_settings(&handle).map(|()| "re-registered the hotkey".to_string())
    };
    let facts = doctor_facts(&app);
    commands::doctor_attend(&engine, facts, Some(&in_app))
}

/// Runs diagnostics with simplified output: voice-over, status, filtered metrics, and
/// deduplicated error logs.
#[tauri::command(async)]
fn run_diagnostics_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::run_diagnostics_rust(&engine)
}

/// Flow mode's state, for the chin bar's toggle. Reports the line the current avatar
/// belongs to as well, because FLOW with no line to move within does nothing and a toggle
/// that claimed otherwise would be lying.
#[tauri::command(async)]
fn flow_mode_rust(engine: tauri::State<LlmEngine>) -> Result<serde_json::Value, String> {
    Ok(commands::flow_mode(&engine))
}

#[tauri::command(async)]
fn set_flow_mode_rust(engine: tauri::State<LlmEngine>, enabled: bool) -> Result<(), String> {
    commands::set_flow_mode(&engine, enabled)
}

/// Pick a whole line to flow within, or release it with `line: null`.
#[tauri::command(async)]
fn set_flow_line_rust(
    engine: tauri::State<LlmEngine>,
    line: Option<String>,
) -> Result<serde_json::Value, String> {
    commands::set_flow_line(&engine, line)
}

#[tauri::command(async)]
fn agent_genesis_rust(
    engine: tauri::State<LlmEngine>,
    managed_ollama: tauri::State<background_services::ManagedOllama>,
    purpose: String,
) -> Result<serde_json::Value, String> {
    // A turn is about to go to a model. If the idle watch stopped the local server, this is
    // what brings it back before the request goes out; otherwise it just tells the watch the
    // server is still wanted. A cloud turn does neither -- see background_services::note_use.
    background_services::note_use(&engine, &managed_ollama);
    commands::agent_genesis(&engine, purpose)
}

#[tauri::command(async)]
fn test_llm_connection_rust(
    engine: tauri::State<LlmEngine>,
    provider: String,
    model: String,
    endpoint: String,
    api_key: String,
) -> Result<String, String> {
    commands::test_llm_connection(&engine, provider, model, endpoint, api_key)
}

/// The models a gateway says this key may use, for the model picker in Settings.
///
/// Takes the address and key as arguments rather than reading the saved settings, because
/// the moment this is called is while the operator is typing them in -- a list built from
/// what is already saved would answer about the previous gateway, or about none at all.
///
/// `Ok(vec![])` and `Err` are different answers and both are shown differently: an empty
/// list is a gateway that answered and has granted this key no models, which is a real
/// state an administrator can fix, and an error is a gateway that did not answer.
#[tauri::command(async)]
fn gateway_models_rust(url: String, api_key: String) -> Result<Vec<String>, String> {
    if url.trim().is_empty() {
        return Err("Put the gateway's address in first.".to_string());
    }
    model_scanner::gateway_models(&url, &api_key).ok_or_else(|| {
        format!(
            "{} did not answer with a model list. Check the address and the key -- and if \
             local-only mode is on, a gateway is off limits whatever address it is on, \
             because it forwards prompts on.",
            model_scanner::gateway_base(&url)
        )
    })
}

/// Rust-native equivalent of GET /api/scanner/status (backend/main.py) -- cloud API key
/// detection plus Ollama/LM Studio probes. Blocking (matches this file's existing
/// synchronous command style); each probe has its own short timeout so this can't hang.
#[tauri::command(async)]
fn scan_models_rust() -> model_scanner::ScanResult {
    model_scanner::scan_all()
}

/// Everywhere the companion could think from, for the chin bar's brain picker.
#[tauri::command(async)]
fn brains_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::brains(&engine)
}

/// What is saved for each provider, for the roster above the connection form.
#[tauri::command(async)]
fn provider_accounts_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::provider_accounts(&engine)
}

/// Takes one provider's key, address and model off this machine.
#[tauri::command(async)]
fn forget_provider_account_rust(
    engine: tauri::State<LlmEngine>,
    provider: String,
) -> Result<serde_json::Value, String> {
    commands::forget_provider_account(&engine, &provider)
}

/// The Hugging Face side of the model picker. See `commands::hf_search`.
#[tauri::command(async)]
fn hf_search_rust(query: Option<String>) -> serde_json::Value {
    commands::hf_search(query.unwrap_or_default())
}

#[tauri::command(async)]
fn hf_quants_rust(repo: String) -> serde_json::Value {
    commands::hf_quants(repo)
}

/// Where this machine is on the road to having a model, and what to do about it. Drives
/// the setup wizard; safe to call as often as the wizard likes, since it is only probes.
#[tauri::command(async)]
fn setup_advice_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::setup_advice(&engine)
}

#[tauri::command(async)]
fn start_download_rust(
    engine: tauri::State<LlmEngine>,
    model_name: String,
    endpoint: Option<String>,
) -> serde_json::Value {
    commands::start_download(&engine, model_name, endpoint.unwrap_or_default())
}

#[tauri::command(async)]
fn download_status_rust() -> serde_json::Value {
    commands::download_status()
}

#[tauri::command(async)]
fn forget_download_rust(model_name: String) -> serde_json::Value {
    commands::forget_download(model_name)
}

#[tauri::command(async)]
fn voice_catalogue_rust() -> serde_json::Value {
    commands::voice_catalogue()
}

#[tauri::command(async)]
fn system_voices_rust() -> serde_json::Value {
    commands::available_system_voices()
}

#[tauri::command(async)]
fn test_system_voice_rust(engine: tauri::State<LlmEngine>, voice: String) -> serde_json::Value {
    match commands::test_system_voice(&engine, &voice) {
        Ok((path, mut report)) => {
            report["path"] = serde_json::json!(path.to_string_lossy());
            report
        }
        Err(report) => report,
    }
}

#[tauri::command(async)]
fn uninstall_managed_piper_rust() -> serde_json::Value {
    commands::uninstall_managed_piper()
}

#[tauri::command(async)]
fn start_graft_install_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::start_graft_install(&engine)
}

#[tauri::command(async)]
fn graft_install_status_rust() -> serde_json::Value {
    commands::graft_install_status()
}

#[tauri::command(async)]
fn forget_graft_install_rust() -> serde_json::Value {
    commands::forget_graft_install()
}

#[tauri::command(async)]
fn start_voice_download_rust(engine: tauri::State<LlmEngine>, voice: String) -> serde_json::Value {
    commands::start_voice_download(&engine, voice)
}

#[tauri::command(async)]
fn voice_download_status_rust() -> serde_json::Value {
    commands::voice_download_status()
}

#[tauri::command(async)]
fn forget_voice_download_rust(voice: String) -> serde_json::Value {
    commands::forget_voice_download(voice)
}

/// The songs the companion has written, for the window.
///
/// The desktop window has no HTTP server behind it, so a pane that only ever called
/// `/api/songs` reached nothing there and quietly showed no songs at all -- which is how
/// this pane shipped. These three commands are the window's own door to the same functions
/// the server calls.
#[tauri::command(async)]
fn songs_rust() -> serde_json::Value {
    tools::compose::list()
}

#[tauri::command(async)]
fn song_score_rust(name: String) -> Result<serde_json::Value, String> {
    tools::compose::score_of(&name)
}

/// Writes one song out as an audio file, at the operator's own asking.
#[tauri::command(async)]
fn export_song_rust(
    name: String,
    repeats: Option<u64>,
    engine: tauri::State<LlmEngine>,
) -> serde_json::Value {
    match tools::compose::render_song(&name, repeats.unwrap_or(1), engine.db()) {
        Ok(rendered) => {
            let mut body = rendered.as_json();
            body["ok"] = serde_json::Value::Bool(true);
            body
        }
        Err(error) => serde_json::json!({ "ok": false, "error": error }),
    }
}

#[tauri::command(async)]
fn audio_devices_rust() -> serde_json::Value {
    commands::audio_devices()
}

#[tauri::command(async)]
fn desktop_theme_rust() -> serde_json::Value {
    commands::desktop_theme()
}

#[tauri::command(async)]
fn start_local_server_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::start_local_server(&engine)
}

/// Rust-native equivalent of POST /api/scanner/pull-model (backend/main.py).
#[tauri::command(async)]
fn pull_model_rust(
    engine: tauri::State<LlmEngine>,
    model_name: String,
) -> model_scanner::PullResult {
    commands::pull_model(&engine, model_name)
}

/// Rust-native equivalent of GET /api/static-info (backend/main.py) -- just the OS/arch
/// badge in the header, so a full Telemetry::snapshot() (which briefly sleeps to sample CPU
/// usage) would be needlessly slow for something this static; read it directly instead.
#[tauri::command(async)]
fn get_static_info_rust() -> serde_json::Value {
    commands::static_info()
}

/// Rust-native equivalent of GET /api/messages (backend/main.py).
#[tauri::command(async)]
fn get_tools_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::tool_catalog(&engine)
}

#[tauri::command(async)]
fn get_actions_rust(engine: tauri::State<LlmEngine>, limit: Option<u32>) -> Vec<llm::ActionRecord> {
    commands::recent_actions(&engine, limit)
}

#[tauri::command(async)]
fn pending_actions_rust(engine: tauri::State<LlmEngine>) -> Vec<llm::ActionRecord> {
    commands::pending_actions(&engine)
}

#[tauri::command(async)]
fn approve_action_rust(
    engine: tauri::State<LlmEngine>,
    id: i64,
    trusted: Option<bool>,
) -> Result<serde_json::Value, String> {
    // The window runs on the machine itself, so whoever is at it is the owner -- the same
    // reasoning as the loopback path in `server::CallerOf`.
    //
    // `trusted` is the page's `MouseEvent.isTrusted` for the click that got here. What it
    // can and cannot vouch for is on `Approval::from_window`.
    let via = tools::consent::Approval::from_window(trusted);
    commands::approve_action(&engine, id, &engine.db().owner().name, via)
}

/// Hands an approved action's output back to the model and streams what it says once it can
/// see the result, as `chat-delta` events -- the same event the operator's own turns use, so
/// the answer lands in the conversation rather than in a card nothing reads back.
///
/// `async` because this runs a whole model turn, and a blocking command would hold the
/// window's IPC thread for the length of it.
#[tauri::command(async)]
fn resume_after_action_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    managed_ollama: tauri::State<background_services::ManagedOllama>,
    id: i64,
    stream_id: String,
) -> Result<serde_json::Value, String> {
    background_services::note_use(&engine, &managed_ollama);
    let thought_app = app.clone();
    let thought_stream = stream_id.clone();
    commands::resume_after_action(
        &engine,
        id,
        &mut |delta| {
            let _ = app.emit(
                "chat-delta",
                serde_json::json!({ "stream_id": stream_id, "delta": delta }),
            );
        },
        &mut |delta| {
            let _ = thought_app.emit(
                "chat-reasoning",
                serde_json::json!({ "stream_id": thought_stream, "delta": delta }),
            );
        },
    )
}

/// The operator's answer to a question the companion asked; see `commands::answer_question`.
#[tauri::command(async)]
fn answer_question_rust(
    engine: tauri::State<LlmEngine>,
    id: i64,
    answer: String,
) -> Result<serde_json::Value, String> {
    commands::answer_question(&engine, id, &answer, "operator")
}

#[tauri::command(async)]
fn undo_action_rust(engine: tauri::State<LlmEngine>, id: i64) -> Result<serde_json::Value, String> {
    commands::undo_action(&engine, id)
}

#[tauri::command(async)]
fn reject_action_rust(engine: tauri::State<LlmEngine>, id: i64) -> Result<(), String> {
    commands::reject_action(&engine, id)
}

#[tauri::command(async)]
fn persona_access_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::persona_access(&engine)
}

#[tauri::command(async)]
fn set_persona_access_rust(
    engine: tauri::State<LlmEngine>,
    paths: Vec<String>,
) -> Result<serde_json::Value, String> {
    commands::set_persona_access(&engine, paths)
}

#[tauri::command(async)]
fn set_always_allowed_rust(
    engine: tauri::State<LlmEngine>,
    tool: String,
    allowed: bool,
) -> Result<(), String> {
    commands::set_always_allowed(&engine, tool, allowed)
}

/// Turns "only at this machine" on or off for one tool. `trusted` is the page's
/// `MouseEvent.isTrusted`, read the same way as `approve_action_rust`'s.
#[tauri::command(async)]
fn set_press_only_rust(
    engine: tauri::State<LlmEngine>,
    tool: String,
    required: bool,
    trusted: Option<bool>,
) -> Result<(), String> {
    commands::set_press_only(
        &engine,
        tool,
        required,
        tools::consent::Approval::from_window(trusted),
    )
}

/* -------------------------------------------------------------------------- */
/* The operator's terminal.                                                    */
/*                                                                             */
/* These four commands are the *only* way into terminal.rs, and they are        */
/* declared here rather than in commands.rs on purpose. commands.rs is the      */
/* shared layer both transports call: anything put there is reachable from      */
/* server.rs, which means reachable over HTTP and, with --lan, over the         */
/* network. A #[tauri::command] registered in this file has no such second      */
/* door -- `--serve` returns from main() before tauri::Builder is ever          */
/* constructed, so in a headless run this code is not merely unrouted, it is    */
/* never reached at all.                                                       */
/*                                                                             */
/* There is deliberately no tool wrapping any of this. The companion has no     */
/* name it can emit that arrives here.                                         */
/* -------------------------------------------------------------------------- */

/// Opens a terminal and starts streaming it to the window that asked.
///
/// Output leaves here as a `terminal-output` event and goes nowhere else: not to the
/// database, not to the vault, not to the action log. That is what stops the transcript of
/// what the operator did in their own terminal from becoming a file the companion could
/// later be pointed at.
///
/// The bytes are base64 on the way across because a pty emits escape sequences and
/// half-characters, and Tauri's event payloads are JSON -- which would mangle both. The
/// frontend hands them to the terminal emulator still encoded.
#[tauri::command(async)]
fn terminal_open_rust(
    app: tauri::AppHandle,
    terminals: tauri::State<terminal::Handle>,
    rows: u16,
    cols: u16,
) -> Result<String, String> {
    let output_app = app.clone();
    let exit_app = app.clone();
    terminal::open(
        &terminals,
        rows,
        cols,
        move |id, bytes| {
            let _ = output_app.emit(
                "terminal-output",
                serde_json::json!({
                    "id": id,
                    "bytes": BASE64.encode(bytes),
                }),
            );
        },
        move |id| {
            let _ = exit_app.emit("terminal-exit", serde_json::json!({ "id": id }));
        },
    )
}

/// Keystrokes from the window, base64 for the same reason as the output: a terminal's input
/// includes control bytes and escape sequences, not just text.
#[tauri::command(async)]
fn terminal_write_rust(
    terminals: tauri::State<terminal::Handle>,
    id: String,
    bytes: String,
) -> Result<(), String> {
    let decoded = BASE64
        .decode(bytes.as_bytes())
        .map_err(|_| "that keystroke did not arrive intact".to_string())?;
    terminal::write(&terminals, &id, &decoded)
}

#[tauri::command(async)]
fn terminal_resize_rust(
    terminals: tauri::State<terminal::Handle>,
    id: String,
    rows: u16,
    cols: u16,
) -> Result<(), String> {
    terminal::resize(&terminals, &id, rows, cols)
}

#[tauri::command(async)]
fn terminal_close_rust(
    terminals: tauri::State<terminal::Handle>,
    id: String,
) -> Result<(), String> {
    terminal::close(&terminals, &id)
}

#[tauri::command(async)]
fn get_messages_rust(
    engine: tauri::State<LlmEngine>,
    limit: Option<u32>,
    session_id: Option<String>,
) -> Result<Vec<llm::Message>, String> {
    commands::get_messages(&engine, limit, session_id)
}

/// Whether the conversation was left mid-turn; see `commands::interrupted_turn`.
#[tauri::command(async)]
fn interrupted_turn_rust(
    engine: tauri::State<LlmEngine>,
    session_id: Option<String>,
) -> Result<serde_json::Value, String> {
    commands::interrupted_turn(&engine, session_id)
}

/// Carries an interrupted turn on, streaming the answer. The twin of
/// `resume_after_action_rust`, for the same reason it is `async`: it runs a whole model turn.
#[tauri::command(async)]
fn resume_interrupted_turn_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    managed_ollama: tauri::State<background_services::ManagedOllama>,
    session_id: Option<String>,
    stream_id: String,
) -> Result<serde_json::Value, String> {
    background_services::note_use(&engine, &managed_ollama);
    let thought_app = app.clone();
    let thought_stream = stream_id.clone();
    commands::resume_interrupted_turn(
        &engine,
        session_id,
        &mut |delta| {
            let _ = app.emit(
                "chat-delta",
                serde_json::json!({ "stream_id": stream_id, "delta": delta }),
            );
        },
        &mut |delta| {
            let _ = thought_app.emit(
                "chat-reasoning",
                serde_json::json!({ "stream_id": thought_stream, "delta": delta }),
            );
        },
    )
}

/// Rust-native equivalent of DELETE /api/messages (backend/main.py).
#[tauri::command(async)]
fn clear_messages_rust(
    engine: tauri::State<LlmEngine>,
    session_id: Option<String>,
) -> Result<(), String> {
    commands::clear_messages(&engine, session_id)
}

/// The history list. Counterpart of GET /api/sessions.
#[tauri::command(async)]
fn list_sessions_rust(engine: tauri::State<LlmEngine>) -> Result<Vec<llm::SessionSummary>, String> {
    commands::list_sessions(&engine)
}

/// Counterpart of POST /api/sessions/new. Mints an id and writes nothing.
#[tauri::command(async)]
fn new_session_rust() -> String {
    commands::new_session()
}

/// Counterpart of POST /api/sessions/rename.
#[tauri::command(async)]
fn rename_session_rust(
    engine: tauri::State<LlmEngine>,
    session_id: Option<String>,
    title: String,
) -> Result<(), String> {
    commands::rename_session(&engine, session_id, title)
}

/// Counterpart of POST /api/sessions/delete.
#[tauri::command(async)]
fn delete_session_rust(engine: tauri::State<LlmEngine>, session_id: String) -> Result<(), String> {
    commands::delete_session(&engine, session_id)
}

/// Counterpart of POST /api/sessions/rewind.
#[tauri::command(async)]
fn rewind_session_rust(
    engine: tauri::State<LlmEngine>,
    session_id: String,
    keep_count: usize,
) -> Result<usize, String> {
    commands::rewind_session(&engine, session_id, keep_count)
}

/// Counterpart of POST /api/sessions/undo-rewind.
#[tauri::command(async)]
fn undo_rewind_session_rust(
    engine: tauri::State<LlmEngine>,
    session_id: String,
) -> Result<usize, String> {
    commands::undo_rewind_session(&engine, session_id)
}

/// Counterpart of GET /api/debug/requests.
#[tauri::command(async)]
fn list_model_requests_rust(
    engine: tauri::State<LlmEngine>,
    session_id: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<llm::ModelRequestRecord>, String> {
    commands::list_model_requests(&engine, session_id, limit)
}

/// Rust-native equivalent of POST /api/benchmarks/reset.
#[tauri::command(async)]
fn reset_benchmarks_rust(engine: tauri::State<LlmEngine>) -> Result<(), String> {
    commands::reset_benchmarks(&engine)
}

/// Rust-native equivalent of POST /api/vault/open.
#[tauri::command(async)]
fn open_vault_folder_rust(engine: tauri::State<LlmEngine>) -> Result<(), String> {
    commands::open_vault_folder(&engine)
}

/// Rust-native equivalent of GET /api/connectors.
#[tauri::command(async)]
fn connectors_rust(engine: tauri::State<LlmEngine>) -> Vec<connectors::Server> {
    commands::connectors(&engine)
}

/// Rust-native equivalent of POST /api/connectors.
#[tauri::command(async)]
fn save_connectors_rust(
    engine: tauri::State<LlmEngine>,
    servers: Vec<connectors::Server>,
) -> Result<Vec<connectors::Server>, String> {
    commands::save_connectors(&engine, servers)
}

/// Rust-native equivalent of POST /api/connectors/check.
#[tauri::command(async)]
fn check_connector_rust(
    engine: tauri::State<LlmEngine>,
    name: String,
) -> Result<connectors::Server, String> {
    commands::probe_connector(&engine, &name)
}

/// Rust-native equivalent of GET /api/connectors/recipes.
#[tauri::command(async)]
fn connector_recipes_rust(engine: tauri::State<LlmEngine>) -> Vec<connectors::recipes::RecipeView> {
    commands::connector_recipes(&engine)
}

/// Rust-native equivalent of POST /api/connectors/recipes/add.
#[tauri::command(async)]
fn add_connector_recipe_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    folder: Option<String>,
) -> Result<connectors::Server, String> {
    commands::add_connector_recipe(&engine, &id, folder.as_deref())
}

/// Rust-native equivalent of GET /api/browser/status.
#[tauri::command(async)]
fn browser_status_rust(engine: tauri::State<LlmEngine>) -> browser::Status {
    commands::browser_status(&engine)
}

/// Rust-native equivalent of POST /api/browser/take-over.
#[tauri::command(async)]
fn browser_take_over_rust(engine: tauri::State<LlmEngine>, taken: bool) -> browser::Status {
    commands::browser_take_over(&engine, taken)
}

/// Rust-native equivalent of POST /api/browser/stop.
#[tauri::command(async)]
fn browser_stop_rust(engine: tauri::State<LlmEngine>) -> browser::Status {
    commands::browser_stop(&engine)
}

/// Rust-native equivalent of POST /api/browser/sites.
#[tauri::command(async)]
fn browser_allow_site_rust(
    engine: tauri::State<LlmEngine>,
    site: String,
    allowed: bool,
) -> Result<browser::Status, String> {
    commands::browser_allow_site(&engine, &site, allowed)
}

/// Rust-native equivalent of POST /api/connectors/allow.
#[tauri::command(async)]
fn allow_connector_tool_rust(
    engine: tauri::State<LlmEngine>,
    name: String,
    tool: String,
    allowed: bool,
) -> Result<connectors::Server, String> {
    commands::allow_connector_tool(&engine, &name, &tool, allowed)
}

/// Rust-native equivalent of POST /api/connectors/try.
#[tauri::command(async)]
fn try_connector_tool_rust(
    engine: tauri::State<LlmEngine>,
    name: String,
    tool: String,
    arguments: Option<serde_json::Value>,
) -> Result<connectors::Attempt, String> {
    commands::try_connector_tool(
        &engine,
        &name,
        &tool,
        &arguments.unwrap_or(serde_json::Value::Null),
    )
}

/// Rust-native equivalent of GET /api/vault/notes.
#[tauri::command(async)]
fn vault_notes_rust(engine: tauri::State<LlmEngine>) -> Vec<vault::reader::NoteSummary> {
    commands::vault_notes(&engine)
}

/// Rust-native equivalent of GET /api/vault/note?name=...
#[tauri::command(async)]
fn vault_note_rust(
    engine: tauri::State<LlmEngine>,
    name: String,
) -> Result<vault::reader::NoteView, String> {
    commands::vault_note(&engine, &name)
}

/// Rust-native equivalent of POST /api/vault/note.
#[tauri::command(async)]
fn vault_save_note_rust(
    engine: tauri::State<LlmEngine>,
    name: String,
    content: String,
) -> Result<vault::Saved, String> {
    commands::vault_save_note(&engine, &name, &content)
}

/// Rust-native equivalent of POST /api/vault/note/undo.
#[tauri::command(async)]
fn vault_restore_note_rust(
    engine: tauri::State<LlmEngine>,
    name: String,
) -> Result<vault::Saved, String> {
    commands::vault_restore_note(&engine, &name)
}

/// Rust-native equivalent of POST /api/vault/seal/accept.
#[tauri::command(async)]
fn vault_seal_accept_rust(engine: tauri::State<LlmEngine>, name: String) -> Result<(), String> {
    commands::vault_seal_accept(&engine, &name)
}

/// Rust-native equivalent of POST /api/vault/seal/restore.
#[tauri::command(async)]
fn vault_seal_restore_rust(engine: tauri::State<LlmEngine>, name: String) -> Result<(), String> {
    commands::vault_seal_restore(&engine, &name)
}

/// Rust-native equivalent of GET /api/vault/graph.
#[tauri::command(async)]
fn vault_graph_rust(engine: tauri::State<LlmEngine>) -> vault::reader::Graph {
    commands::vault_graph(&engine)
}

/// Rust-native equivalent of GET /api/vault/related?note=...&depth=...
#[tauri::command(async)]
fn vault_related_rust(
    engine: tauri::State<LlmEngine>,
    note: String,
    depth: u32,
) -> Result<vault::related::Related, String> {
    commands::vault_related(&engine, &note, depth)
}

/// Rust-native equivalent of GET /api/vault/related?note=...&to=...
#[tauri::command(async)]
fn vault_between_rust(
    engine: tauri::State<LlmEngine>,
    note: String,
    to: String,
) -> Result<Vec<String>, String> {
    commands::vault_between(&engine, &note, &to)
}

/// Rust-native equivalent of GET /api/vault/search?q=...
#[tauri::command(async)]
fn vault_search_rust(engine: tauri::State<LlmEngine>, query: String) -> serde_json::Value {
    commands::vault_search(&engine, &query)
}

/// Detect projects with Graft available
#[tauri::command(async)]
fn graft_detect_projects_rust(
    engine: tauri::State<LlmEngine>,
) -> Result<serde_json::Value, String> {
    commands::graft_detect_projects(&engine)
}

/// Build Graft graph for a selected project
#[tauri::command(async)]
fn graft_build_graph_rust(
    engine: tauri::State<LlmEngine>,
    project_path: String,
) -> Result<serde_json::Value, String> {
    commands::graft_build_graph(&engine, project_path)
}

/// Start or stop asking one project's graph
#[tauri::command(async)]
fn graft_track_project_rust(
    engine: tauri::State<LlmEngine>,
    project_path: String,
    tracked: bool,
) -> Result<serde_json::Value, String> {
    commands::graft_track_project(&engine, project_path, tracked)
}

/// Get Graft version information
#[tauri::command(async)]
fn graft_version_rust() -> Result<serde_json::Value, String> {
    commands::graft_version()
}

/// Rust-native equivalent of GET /api/settings (backend/main.py) -- same default-filling
/// behavior, so a fresh install (no settings rows yet) still gets sensible values.
#[tauri::command(async)]
fn get_settings_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::get_settings(&engine)
}

/// Enables or disables AETHER1's own login autostart (XDG autostart entry on Linux, a Run
/// registry key on Windows -- the plugin covers both uniformly), matching whatever the
/// operator just set `autostart_app` to. Best-effort: no permission is needed for either
/// mechanism, but a failure here (e.g. a read-only autostart directory) is reported rather
/// than silently ignored, same as the hotkey re-registration right below this.
fn sync_autostart(app: &tauri::AppHandle, enabled: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    if enabled {
        manager.enable()
    } else {
        manager.disable()
    }
    .map_err(|e| e.to_string())
}

/// Rust-native twin of POST /api/code/level: the project's autonomy level.
#[tauri::command(async)]
fn code_set_level_rust(
    engine: tauri::State<LlmEngine>,
    level: String,
) -> Result<serde_json::Value, String> {
    commands::code_set_level(&engine, &level)
}

/// Rust-native twin of GET /api/code/effective: what AETHER CODE will actually do, and
/// which answer decided it. Read-only -- see code_effective.rs for why the switches cannot
/// answer this on their own.
#[tauri::command(async)]
fn code_effective_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::code_effective_report(&engine)
}

/// Rust-native twin of POST /api/code/policy/pending: accept what the project's policy file
/// proposes, or put the file back to what was approved.
#[tauri::command(async)]
fn code_policy_pending_rust(
    engine: tauri::State<LlmEngine>,
    accept: bool,
) -> Result<serde_json::Value, String> {
    commands::code_policy_pending(&engine, accept)
}

/// Rust-native twin of GET /api/code/net: the sandbox's domain policy and whatever is
/// waiting on an answer. The HUD polls this, and polling it is what tells the proxy there
/// is somebody here to ask -- see commands::code_net_status.
#[tauri::command(async)]
fn code_net_status_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::code_net_status(&engine)
}

/// Rust-native twin of POST /api/code/net/allow.
#[tauri::command(async)]
fn code_net_allow_rust(
    engine: tauri::State<LlmEngine>,
    domain: String,
) -> Result<serde_json::Value, String> {
    commands::code_net_allow(&engine, &domain)
}

/// Rust-native twin of POST /api/code/net/forget.
#[tauri::command(async)]
fn code_net_forget_rust(
    engine: tauri::State<LlmEngine>,
    domain: String,
) -> Result<serde_json::Value, String> {
    commands::code_net_forget(&engine, &domain)
}

/// Rust-native twin of POST /api/code/net/decide: the HUD card's answer.
#[tauri::command(async)]
fn code_net_decide_rust(
    engine: tauri::State<LlmEngine>,
    id: String,
    decision: String,
) -> Result<serde_json::Value, String> {
    commands::code_net_decide(&engine, &id, &decision)
}

/// Rust-native twin of POST /api/code/net/clear.
#[tauri::command(async)]
fn code_net_clear_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::code_net_clear_denied(&engine)
}

/// Rust-native equivalent of POST /api/settings (backend/main.py).
#[tauri::command(async)]
fn save_settings_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    settings: serde_json::Value,
) -> Result<(), String> {
    let hotkey_changed = settings.get("hotkey_toggle").is_some();
    let autostart_app = settings
        .get("autostart_app")
        .and_then(serde_json::Value::as_bool);
    commands::save_settings(&engine, settings)?;
    // Rebind the global hotkey in place so a chord edited in Settings takes effect without
    // a restart. A chord that won't parse is reported to the operator but doesn't fail the
    // save -- the rest of the settings were still written, and refusing the whole save
    // would lose them. (The axum path has no window to summon, so it has no equivalent.)
    if hotkey_changed {
        if let Err(e) = hotkey::reregister_from_settings(&app) {
            return Err(format!("settings saved, but the hotkey was not: {e}"));
        }
    }
    if let Some(enabled) = autostart_app {
        if let Err(e) = sync_autostart(&app, enabled) {
            return Err(format!("settings saved, but launch-at-login was not: {e}"));
        }
    }
    Ok(())
}

/// Toggles Game Mode: stops whatever background server AETHER1 itself started (never one the
/// operator runs independently -- see background_services) and drops the HUD down to a
/// minimal footprint. Never quits AETHER1: the tray icon and hotkey are the only way to
/// switch Game Mode back off, so this only hides the window and tells the frontend to back
/// off its telemetry polling, the two things actually costing CPU/GPU while the HUD sits
/// idle behind a game. Reverses symmetrically: Ollama is restarted only if Game Mode is what
/// stopped it, so turning Game Mode off always returns the machine to the state it was in
/// right before Game Mode was switched on, not to whatever `autostart_ollama` says in
/// general.
#[tauri::command(async)]
fn set_game_mode_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    managed_ollama: tauri::State<background_services::ManagedOllama>,
    enabled: bool,
) -> Result<(), String> {
    engine
        .db()
        .set_setting("game_mode", &serde_json::json!(enabled))
        .map_err(|e| e.to_string())?;

    if enabled {
        let was_managed = managed_ollama.is_managed();
        engine
            .db()
            .set_setting("_game_mode_stopped_ollama", &serde_json::json!(was_managed))
            .map_err(|e| e.to_string())?;
        background_services::stop_managed_ollama(&managed_ollama);
        if let Some(window) = app.get_webview_window(MAIN_LABEL) {
            let _ = window.hide();
        }
    } else {
        if engine
            .db()
            .get_setting_bool("_game_mode_stopped_ollama", false)
        {
            background_services::start_ollama_if_needed(&engine, &managed_ollama);
        }
        if let Some(window) = app.get_webview_window(MAIN_LABEL) {
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
    let _ = app.emit("game-mode-changed", enabled);
    Ok(())
}

/// Rust-native equivalent of POST /api/tts + GET /api/audio/{filename} (backend/main.py)
/// combined into one call: synthesizes speech and returns a local file path directly,
/// since the Tauri IPC path has no HTTP server to stream it from. The frontend turns this
/// into a playable URL via Tauri's convertFileSrc (see frontend/js/app.js). The axum
/// server's /api/chat and /api/agent/genesis handlers call commands::synthesize_speech
/// directly instead, since they need a URL string rather than a raw path.
#[tauri::command(async)]
fn transcribe_rust(engine: tauri::State<LlmEngine>, wav: Vec<u8>) -> Result<String, String> {
    commands::transcribe_audio(&engine, &wav)
}

#[tauri::command(async)]
fn voice_status_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::voice_status(&engine)
}

/// Rust-native equivalent of GET /api/voice/advice -- what can speak, what can listen, and
/// what to do about either. See voice_setup for why this is a probe rather than a wizard
/// page number.
#[tauri::command(async)]
fn voice_advice_rust(engine: tauri::State<LlmEngine>) -> voice_setup::VoiceAdvice {
    commands::voice_advice(&engine)
}

/// Rust-native equivalent of GET /api/code/advice -- what this machine still needs before
/// it can write code with no subscription behind it. A probe for the same reason the two
/// above are: the answer is the machine's current state, not a page a wizard is on.
#[tauri::command(async)]
fn code_advice_rust(engine: tauri::State<LlmEngine>) -> code_setup::CodingAdvice {
    commands::code_advice(&engine)
}

/// The house rules, for the operator to paste into their project as AGENTS.md. Handed over
/// as text rather than written anywhere: Aether1 writes inside its own data directory and
/// nowhere else, and a wizard that drops files into whatever folder happened to be open is
/// a different kind of program from this one.
#[tauri::command(async)]
fn code_conventions_rust() -> String {
    code_setup::conventions()
}

/// Rust-native equivalent of POST /api/voice/test. Speaks a fixed sentence and returns the
/// report with the audio path folded in, so the HUD can both play it and say which engine
/// managed it.
#[tauri::command(async)]
fn test_speech_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    match commands::test_speech(&engine) {
        Ok((path, mut report)) => {
            report["path"] = serde_json::json!(path.to_string_lossy());
            report
        }
        Err(report) => report,
    }
}

#[tauri::command(async)]
fn list_personas_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::list_personas(&engine)
}

#[tauri::command(async)]
fn voice_pickers_rust() -> serde_json::Value {
    commands::voice_pickers()
}

#[tauri::command(async)]
fn pronunciations_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    commands::pronunciations(&engine)
}

#[tauri::command(async)]
fn set_pronunciations_rust(
    engine: tauri::State<LlmEngine>,
    words: Vec<speech_words::Say>,
) -> Result<serde_json::Value, String> {
    commands::set_pronunciations(&engine, words)
}

#[tauri::command(async)]
fn set_persona_voice_rust(
    engine: tauri::State<LlmEngine>,
    persona: String,
    voice: Option<String>,
    local_voice: Option<String>,
) -> Result<serde_json::Value, String> {
    commands::set_persona_voice(&engine, persona, voice, local_voice)
}

#[tauri::command(async)]
fn clear_persona_voice_rust(
    engine: tauri::State<LlmEngine>,
    persona: String,
) -> Result<serde_json::Value, String> {
    commands::clear_persona_voice(&engine, persona)
}

#[tauri::command(async)]
fn generate_speech_rust(
    engine: tauri::State<LlmEngine>,
    text: String,
    voice: Option<String>,
) -> Result<String, String> {
    let path = commands::synthesize_speech(&engine, &text, voice.as_deref())?;
    Ok(path.to_string_lossy().to_string())
}

/// One spoken clip, as bytes, for the page to play from a blob.
///
/// **This exists because the asset protocol cannot carry audio the page can hear.** The
/// obvious route -- synthesize to a file, hand the page `convertFileSrc(path)` -- produces
/// an `asset://localhost/...` URL, which is a different origin from the page's own
/// `tauri://localhost`. The page routes every clip through a `MediaElementAudioSourceNode`
/// so the analyser can drive the avatar, and WebKit mutes that node outright for media that
/// would taint the page's origin: silence, with no error, no failed load and no rejected
/// `play()`. Asking the element for a CORS check does not rescue it either, because wry
/// registers the asset scheme as *secure* and never as CORS-enabled, so WebKit will not
/// grant CORS on it whatever headers come back.
///
/// Bytes over the IPC channel have none of that: a `blob:` URL minted in the page is the
/// page's own origin, so nothing is ever tainted and the analyser keeps working. The same
/// channel already carries recorded audio the other way for transcription, so this is the
/// proven direction of travel rather than a new one.
///
/// The mime type is returned rather than guessed, because it decides whether the blob is
/// playable at all and the engines disagree: Piper and the OS voices produce WAV, the cloud
/// voice returns MP3.
#[tauri::command(async)]
fn speech_clip_rust(
    engine: tauri::State<LlmEngine>,
    text: String,
    voice: Option<String>,
) -> Result<serde_json::Value, String> {
    let path = commands::synthesize_speech(&engine, &text, voice.as_deref())?;
    let mime = match path.extension().and_then(|e| e.to_str()) {
        Some("mp3") => "audio/mpeg",
        _ => "audio/wav",
    };
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("could not read the clip at {}: {e}", path.display()))?;
    Ok(serde_json::json!({ "bytes": bytes, "mime": mime }))
}

/// Builds (but does not show-if-already-open -- callers check first) the floating "desktop
/// sprite" window: a small, transparent, undecorated, always-on-top webview showing just the
/// hologram avatar (frontend/sprite.html reuses the same Three.js avatar code as the main
/// HUD). It's a live mirror of the main HUD's own hologram -- the frontend pushes avatar,
/// theme, state and audio changes to it over Tauri events (see setAvatarState and
/// pushAudioToSprite in js/app.js) rather than this window running any conversation of its
/// own -- so the main HUD's hologram panel goes quiet while this is open instead of drawing
/// a second, separate avatar. Positioned in the bottom-right corner of the primary monitor
/// when that's available; falls back to Tauri's default placement otherwise.
fn build_sprite_window(app: &tauri::AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    const WIDTH: f64 = 300.0;
    const HEIGHT: f64 = 380.0;
    const MARGIN: f64 = 24.0;

    let mut builder = tauri::WebviewWindowBuilder::new(
        app,
        SPRITE_LABEL,
        tauri::WebviewUrl::App("sprite.html".into()),
    )
    .title("AETHER1")
    .inner_size(WIDTH, HEIGHT)
    .min_inner_size(160.0, 200.0)
    .transparent(true)
    .decorations(false)
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .resizable(true);

    if let Ok(Some(monitor)) = app.primary_monitor() {
        let size = monitor.size().to_logical::<f64>(monitor.scale_factor());
        builder = builder.position(size.width - WIDTH - MARGIN, size.height - HEIGHT - MARGIN);
    }

    builder.build()
}

/// Rust-native command backing the Settings modal's "Desktop Sprite Mode" toggle: opens (or
/// re-shows an already-built) sprite window, or closes it. The frontend persists the
/// preference itself via save_settings_rust -- this command only ever manages window
/// lifecycle, it never touches storage.
#[tauri::command]
fn toggle_sprite_window_rust(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    if enabled {
        match app.get_webview_window(SPRITE_LABEL) {
            Some(window) => window.show().map_err(|e| e.to_string()),
            None => build_sprite_window(&app)
                .map(|_| ())
                .map_err(|e| e.to_string()),
        }
    } else if let Some(window) = app.get_webview_window(SPRITE_LABEL) {
        window.close().map_err(|e| e.to_string())
    } else {
        Ok(())
    }
}

/// Builds the fullscreen face window: the avatar filling a whole screen with nothing around
/// it but the word for what it is doing (frontend/face.html). Meant for a spare screen or a
/// second monitor, so it goes to a monitor that is *not* the one the HUD is on when there is
/// one -- putting it over the window it mirrors would be a strange default -- and falls back
/// to the primary monitor otherwise.
///
/// Like the desktop sprite this is a mirror, not a second companion: it has no chat, no
/// microphone and no settings of its own, and everything it draws arrives from the main HUD
/// over the same Tauri events the sprite already listens to (see frontend/js/face.js). Unlike
/// the sprite it takes no input at all beyond Esc to close, which is why it does not need --
/// and deliberately does not get -- the sprite's click-to-listen bridge.
///
/// Undecorated as well as fullscreen: a title bar on a screen showing one face is the one
/// piece of furniture there is no excuse for. That makes Esc the only way out, so face.js
/// says so on screen rather than leaving the operator to guess.
fn build_face_window(app: &tauri::AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    let mut builder = tauri::WebviewWindowBuilder::new(
        app,
        FACE_LABEL,
        tauri::WebviewUrl::App("face.html".into()),
    )
    .title("AETHER1")
    .fullscreen(true)
    .decorations(false)
    .resizable(false)
    .skip_taskbar(true);

    if let Some(monitor) = spare_monitor(app) {
        // Fullscreen is applied to whichever monitor the window is on, so the position has
        // to be set before it is shown -- one logical pixel inside the spare monitor's own
        // origin is enough to land it there.
        let origin = monitor.position().to_logical::<f64>(monitor.scale_factor());
        builder = builder.position(origin.x + 1.0, origin.y + 1.0);
    }

    builder.build()
}

/// A monitor other than the one the HUD is currently on, if this machine has one. `None`
/// on a single-monitor machine (and on any platform where the monitor list is unavailable),
/// which leaves the face on the only screen there is -- the right answer there, even though
/// it covers the HUD, because the alternative is refusing to open at all.
fn spare_monitor(app: &tauri::AppHandle) -> Option<tauri::window::Monitor> {
    let main = app.get_webview_window(MAIN_LABEL)?;
    let current = main.current_monitor().ok().flatten()?;
    let monitors = app.available_monitors().ok()?;
    monitors
        .into_iter()
        .find(|m| m.position() != current.position())
}

/// Opens or closes the fullscreen face. Backs both the tray's "Fullscreen Face" item and
/// `aether1 face`, and the Esc key inside the face window itself -- one command for all
/// three so there is a single answer to "is it open", rather than three places that each
/// think they know.
#[tauri::command]
fn toggle_face_window_rust(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    if enabled {
        match app.get_webview_window(FACE_LABEL) {
            Some(window) => {
                window.show().map_err(|e| e.to_string())?;
                window.set_focus().map_err(|e| e.to_string())
            }
            None => build_face_window(&app)
                .map(|_| ())
                .map_err(|e| e.to_string()),
        }
    } else if let Some(window) = app.get_webview_window(FACE_LABEL) {
        window.close().map_err(|e| e.to_string())
    } else {
        Ok(())
    }
}

/// Builds the Answer window: the settled reply on its own, with nothing else in it.
///
/// Trident, 2026-11-07, on the chat panel: *"Would it be possible to divert the final
/// decided output to a separate window?"* The chat panel shows everything a turn did --
/// the thinking, the tool calls, the hand-offs between models, the memory it touched -- and
/// the answer is one paragraph somewhere in the middle of it. This window is the answer.
///
/// A page of its own (frontend/answer.html) rather than a `?panel=` solo window like the
/// chat and the board, because those run the whole of app.js a second time: a second
/// telemetry poll, a second voice engine, a second chat socket. This window renders text
/// that the HUD hands it and does nothing else, which is also why it is a mirror -- there
/// is no asking from in here, exactly as with the sprite and the fullscreen face.
///
/// Decorated, unlike the face: this one sits beside other windows and gets moved, resized
/// and closed like them.
fn build_answer_window(app: &tauri::AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    tauri::WebviewWindowBuilder::new(
        app,
        ANSWER_LABEL,
        tauri::WebviewUrl::App("answer.html".into()),
    )
    .title("AURORA1 -- Answer")
    .inner_size(560.0, 720.0)
    .min_inner_size(320.0, 240.0)
    .resizable(true)
    .build()
}

/// The Ask window: small, undecorated, over whatever you were doing.
///
/// Every property here is the opposite of the HUD's on purpose, because this is the window
/// the HUD is too big to be. Undecorated and 520x300 so it reads as a box over your work
/// rather than an application you have switched to; always on top because the thing you
/// are asking about is behind it and you may want to look at it while you type; off the
/// taskbar because it is gone again in ten seconds and a quick-ask that accumulates in the
/// window list is clutter. Centred rather than placed at the pointer: a box that appears
/// where the mouse happens to be is a box you have to find.
///
/// Not resizable, and that is a judgement rather than an oversight -- what goes in it is a
/// paragraph and a verb. The HUD is where a long conversation belongs, and Open in the HUD
/// is a button in here.
fn build_ask_window(app: &tauri::AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    tauri::WebviewWindowBuilder::new(
        app,
        ask::WINDOW_LABEL,
        tauri::WebviewUrl::App("ask.html".into()),
    )
    .title("AURORA1 -- Ask")
    .inner_size(520.0, 300.0)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .center()
    .build()
}

/// Summon the Ask window: read the clipboard, show the box, hand it both.
///
/// The clipboard is read *here*, on the chord, rather than by the page -- the page has no
/// business with it, and reading it at the moment of summoning is what makes "copy, then
/// ask" one gesture instead of two. It is read every time rather than once at startup,
/// because the whole point is what you copied a second ago.
///
/// Already open and visible means dismiss, matching `hotkey::toggle_window`: the chord that
/// summons a thing is the chord that puts it away.
fn summon_ask_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(ask::WINDOW_LABEL) {
        let showing = window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false);
        if showing {
            let _ = window.hide();
            return;
        }
    } else if let Err(e) = build_ask_window(app) {
        eprintln!("[AETHER1] The Ask window could not be opened: {e}");
        return;
    }

    let Some(window) = app.get_webview_window(ask::WINDOW_LABEL) else {
        return;
    };
    let _ = window.show();
    let _ = window.set_focus();

    /* Nothing is pushed to the page from here, and the clipboard is deliberately not read
    on this thread.

    The page fetches its own payload -- when it loads, and again every time it is focused
    (see frontend/js/ask.js). That is what makes a second summoning pick up what was
    copied a moment ago, and `set_focus` above is what triggers it. Emitting it from here
    instead was the first attempt and it failed quietly: the first summoning looked right
    because the page had just loaded and asked for itself, and every summoning after that
    showed the previous clipboard and a stale persona in the strip.

    It also keeps the clipboard read off the main thread. Reading it means running
    `wl-paste`, `xclip` or PowerShell, and this function runs on the thread the windows
    are drawn on; `ask_window_payload_rust` is `#[tauri::command(async)]` precisely so
    that wait happens somewhere the window is not. */
}

/// What the Ask window draws itself from, asked for by the page once it has loaded.
///
/// The same payload the chord emits. Two routes to one answer because the first summoning
/// builds the window and the event would arrive before anything was listening; neither
/// route is allowed to be the only one, or the window is empty either on its first opening
/// or on every one after it.
#[tauri::command(async)]
fn ask_window_payload_rust(engine: tauri::State<LlmEngine>) -> serde_json::Value {
    serde_json::json!({
        "clipboard": clipboard::read_text(),
        "verbs": ask::catalogue(engine.db()),
        "agent": engine.db().get_setting_string("agent_name", "Aurora"),
    })
}

/// Hand a question from the Ask window to the HUD, switching persona if the verb asks for
/// one, and hide the box.
///
/// The switch goes through `flow::wear`'s own two settings rather than a third copy of
/// them, so the avatar and the voice follow exactly as they do for a flow hand-off -- and
/// the HUD narrates it, so the operator is never moved to a different persona in silence.
///
/// Nothing is generated here. The question goes out as an event and the HUD runs it as if
/// it had been typed, which is what keeps memory, the tool loop, the approval cards and
/// the journal in the one place that already does them.
#[tauri::command]
fn ask_submit_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    verb: String,
    body: String,
) -> Result<(), String> {
    use tauri::Emitter;

    let instruction = ask::instruction_for(&verb)
        .ok_or_else(|| format!("{verb:?} is not one of the Ask window's verbs"))?;
    let question = ask::question(instruction, &body)
        .ok_or_else(|| "there is nothing in the box to ask about".to_string())?;

    let persona =
        ask::persona_for(engine.db(), &verb).ok_or_else(|| format!("{verb:?} has no persona"))?;
    let switched = llm::flow::wear_persona_only(engine.db(), &persona)?;

    if let Some(window) = app.get_webview_window(ask::WINDOW_LABEL) {
        let _ = window.hide();
    }
    app.emit(
        ask::SUBMITTED_EVENT,
        serde_json::json!({ "question": question, "persona": persona.key(), "switched": switched }),
    )
    .map_err(|e| e.to_string())
}

/// Put the Ask window away without asking anything. Esc, and the window's own close dot.
#[tauri::command]
fn ask_dismiss_rust(app: tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(ask::WINDOW_LABEL) {
        let _ = window.hide();
    }
}

/// Raise the HUD from the Ask window, for a question that turned out to be a conversation.
#[tauri::command]
fn ask_open_hud_rust(app: tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(ask::WINDOW_LABEL) {
        let _ = window.hide();
    }
    hotkey::show_window(&app);
}

/// Opens or closes the Answer window, and reports which it now is.
///
/// One command for the menu item, the window's own close button and `get_settings`'s
/// remembered state, for the reason toggle_face_window_rust is one command: three places
/// that each decide whether it is open is three answers to one question.
#[tauri::command]
fn toggle_answer_window_rust(
    app: tauri::AppHandle,
    engine: tauri::State<LlmEngine>,
    enabled: bool,
) -> Result<bool, String> {
    if enabled {
        match app.get_webview_window(ANSWER_LABEL) {
            Some(window) => {
                window.show().map_err(|e| e.to_string())?;
                window.set_focus().map_err(|e| e.to_string())?;
            }
            None => {
                build_answer_window(&app).map_err(|e| e.to_string())?;
            }
        }
    } else if let Some(window) = app.get_webview_window(ANSWER_LABEL) {
        window.close().map_err(|e| e.to_string())?;
    }
    // Remembered only once the window actually opened or closed. A window that failed to
    // build must not leave a setting behind saying it is open, or every launch after this
    // one repeats the same failure at startup.
    let _ = engine
        .db()
        .set_setting("answer_window", &serde_json::json!(enabled));
    Ok(enabled)
}

/// Whether the Answer window is open, asked by the HUD on load so the menu item and the
/// "keep it in the chat too" switch start in the right state after a restart.
#[tauri::command]
fn answer_window_open_rust(app: tauri::AppHandle) -> bool {
    app.get_webview_window(ANSWER_LABEL)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

/// The two switches that live in the Answer window itself rather than in Settings.
///
/// A command of its own rather than a call to save_settings, which takes the whole pane's
/// payload and has provider rules attached to it -- handing that a two-key object from
/// another window is how a setting nobody touched gets rewritten.
#[tauri::command(async)]
fn answer_prefs_rust(
    engine: tauri::State<LlmEngine>,
    divert: Option<bool>,
    flatten: Option<bool>,
) -> Result<(), String> {
    if let Some(divert) = divert {
        engine
            .db()
            .set_setting("answer_divert", &serde_json::json!(divert))
            .map_err(|e| format!("could not remember that: {e}"))?;
    }
    if let Some(flatten) = flatten {
        engine
            .db()
            .set_setting(handoff::FLATTEN_SETTING, &serde_json::json!(flatten))
            .map_err(|e| format!("could not remember that: {e}"))?;
    }
    Ok(())
}

/// Whether this machine will let AURORA1 type into another application's text box, and what
/// to say when it will not. See handoff.rs -- the answer is a property of the display
/// server, not of this program.
#[tauri::command(async)]
fn handoff_reach_rust() -> handoff::Availability {
    handoff::availability()
}

/// Types an answer into whatever window has the focus right now.
///
/// `async` for the same reason the chat commands are: it holds the thread for as long as the
/// text takes to enter, which on a long answer is seconds, and a blocking command would hold
/// the window's IPC thread for all of it.
///
/// Refused outright unless the operator has turned the setting on. That check is here rather
/// than only in the page because this is the one command in this program that writes outside
/// its own windows: the page could be reloaded, driven over the LAN server, or simply wrong,
/// and the setting is the operator's standing answer either way.
#[tauri::command(async)]
fn answer_handoff_rust(
    engine: tauri::State<LlmEngine>,
    text: String,
    flatten: Option<bool>,
) -> Result<handoff::Typed, String> {
    if !engine.db().get_setting_bool(handoff::SETTING, false) {
        return Err(
            "Typing into other applications is switched off. Settings -> Display turns it on."
                .into(),
        );
    }
    /* The caller usually says, but when it does not the stored answer decides -- and that
    default is "one line". See the note on FLATTEN_SETTING: a multi-line answer typed
    into a shell runs every line but the last, which was found by doing it. */
    let flatten =
        flatten.unwrap_or_else(|| engine.db().get_setting_bool(handoff::FLATTEN_SETTING, true));
    handoff::type_text(&text, flatten)
}

/// Opens the avatar workbench (frontend/avatar-lab.html) in its own window: the avatar
/// engine with nothing else running, plus the builder that writes the custom avatar's
/// recipe. A separate window rather than a route inside the HUD, because the workbench
/// stands up its own engine and rebuilds it on every change -- doing that inside the HUD
/// would mean tearing down the avatar the operator is talking to.
///
/// Re-shows an existing one rather than building a second: two workbenches writing the
/// same recipe would each overwrite the other's work.
#[tauri::command]
fn open_avatar_lab_rust(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(AVATAR_LAB_LABEL) {
        window.show().map_err(|e| e.to_string())?;
        window.set_focus().map_err(|e| e.to_string())?;
        return Ok(());
    }

    tauri::WebviewWindowBuilder::new(
        &app,
        AVATAR_LAB_LABEL,
        tauri::WebviewUrl::App("avatar-lab.html".into()),
    )
    .title("AETHER1 -- Avatar Workbench")
    .inner_size(1180.0, 820.0)
    .min_inner_size(720.0, 520.0)
    .resizable(true)
    .build()
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Re-shows and focuses the main HUD window -- used by the sprite's "open main HUD" and
/// "send the avatar back" buttons, since closing to tray (see the CloseRequested handler in
/// main()) hides rather than destroys it.
///
/// Unminimizes first: `show()` on a window that was minimized rather than hidden is a no-op
/// on every platform, and from the sprite's side the two are indistinguishable -- both look
/// like a HUD that isn't on screen, and a button that only works in one of the two cases
/// reads as a button that doesn't work.
#[tauri::command]
fn show_main_window_rust(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(MAIN_LABEL) {
        let _ = window.unminimize();
        window.show().map_err(|e| e.to_string())?;
        window.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Toggles "always on top" for whichever window invoked this command -- the "(optionally)"
/// in an undocked panel's always-on-top pane. Generic rather than sprite-specific: the sprite
/// window's own always-on-top is fixed true at build time (see build_sprite_window) because
/// that is the whole point of a desktop pet, but a decorated panel window opened via
/// open_panel_window_rust has a corner checkbox (see the solo-pin-control markup in
/// index.html and initSoloPanel in app.js) that calls this to opt in.
/// Step 19's dropdown, as data: every speciality, what it will run on, and why.
///
/// One command rather than one per persona, because the dropdown is a table and asking
/// sixteen times to draw it would put sixteen settings reads and a cached list lookup
/// behind one panel opening.
#[tauri::command]
async fn speciality_models_rust(
    engine: tauri::State<'_, LlmEngine>,
) -> Result<serde_json::Value, String> {
    let db = engine.db();
    let endpoint = db.get_setting_string("llm_endpoint", "http://localhost:11434");
    // Asked directly rather than through the engine's cache: a panel the operator just
    // opened to change a model is exactly when a minute-old list is the wrong answer.
    let answered = model_scanner::models_at(&endpoint);
    let available = answered.clone().unwrap_or_default();
    let speeds = llm::routing::measured_speeds(db);

    let specialities: Vec<serde_json::Value> = llm::Persona::all()
        .iter()
        .map(|persona| {
            let choice = llm::routing::resolve(db, persona, &available, &speeds);
            let suggested = llm::routing::suggestion(persona, &available, &speeds);
            serde_json::json!({
                "key": persona.key(),
                "speciality": persona.speciality(),
                "chosen": llm::routing::choices(db).get(persona.key()),
                "suggested": suggested,
                "running": choice.model,
                "reason": match choice.reason {
                    llm::routing::Reason::Chosen => "chosen",
                    llm::routing::Reason::Suggested => "suggested",
                    llm::routing::Reason::Missing(_) => "missing",
                    llm::routing::Reason::General => "general",
                },
                "notice": choice.notice(persona),
            })
        })
        .collect();

    Ok(serde_json::json!({
        "endpoint": endpoint,
        // The three-way distinction the routing rests on, preserved for the panel: null is
        // "nothing answered", [] is "answered with nothing loaded".
        "available": answered.map(|models| {
            models
                .into_iter()
                .map(|model| {
                    serde_json::json!({
                        "good_at": llm::routing::good_at(&model),
                        "model": model,
                    })
                })
                .collect::<Vec<_>>()
        }),
        "specialities": specialities,
    }))
}

/// Points one speciality at a model, or clears it back to the suggestion.
#[tauri::command]
async fn set_speciality_model_rust(
    engine: tauri::State<'_, LlmEngine>,
    persona: String,
    model: Option<String>,
) -> Result<(), String> {
    let resolved = llm::Persona::from_key(&persona);
    // from_key falls back rather than failing, so an unknown key would silently set the
    // default persona's model -- a quiet wrong answer in a panel nobody would think to
    // double-check.
    if resolved.key() != persona.to_ascii_lowercase() {
        return Err(format!("no speciality called {persona:?}"));
    }
    llm::routing::set_choice(engine.db(), &resolved, model.as_deref())
}

#[tauri::command]
fn set_window_always_on_top_rust(
    window: tauri::WebviewWindow,
    enabled: bool,
) -> Result<(), String> {
    window.set_always_on_top(enabled).map_err(|e| e.to_string())
}

/// Starts an OS-native window drag for whichever window invoked this command. The sprite
/// window has no decorations (so no native title bar to drag by); the frontend calls this on
/// mousedown over the avatar instead (see frontend/js/sprite.js), matching Tauri's usual
/// pattern for custom-titlebar dragging. `window` is auto-populated by Tauri with the
/// invoking window, not necessarily the sprite -- harmless either way.
#[tauri::command]
fn start_window_drag_rust(window: tauri::WebviewWindow) -> Result<(), String> {
    window.start_dragging().map_err(|e| e.to_string())
}

/// The main HUD window has no native title bar either (`decorations: false` in
/// tauri.conf.json), so the three window buttons live in the HUD's own top bar and come back
/// here. Minimise, maximise/restore and close are one command each rather than the built-in
/// core:window permissions, to keep capabilities/default.json as the single small grant it is.
#[tauri::command]
fn minimize_window_rust(window: tauri::WebviewWindow) -> Result<(), String> {
    window.minimize().map_err(|e| e.to_string())
}

/// Returns the state the window is in *after* the toggle, so the button can redraw itself
/// without a second round trip.
#[tauri::command]
fn toggle_maximize_window_rust(window: tauri::WebviewWindow) -> Result<bool, String> {
    if window.is_maximized().map_err(|e| e.to_string())? {
        window.unmaximize().map_err(|e| e.to_string())?;
        Ok(false)
    } else {
        window.maximize().map_err(|e| e.to_string())?;
        Ok(true)
    }
}

#[tauri::command]
fn window_is_maximized_rust(window: tauri::WebviewWindow) -> Result<bool, String> {
    window.is_maximized().map_err(|e| e.to_string())
}

/// Goes through `close()` rather than exiting, so the main window keeps the CloseRequested
/// handling below: closing the HUD hides it to the tray, and only "Quit AETHER1" there
/// actually ends the process.
#[tauri::command]
fn close_window_rust(window: tauri::WebviewWindow) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

/// An undecorated window has no frame to grab, and unlike Windows, GTK gives us no invisible
/// resize border of its own -- so without this the HUD would be stuck at its launch size on
/// exactly the machines it is built for. The frontend lays eight thin strips over the window
/// edges and corners (`.window-resize-grip` in layout.css) and each one calls this on
/// mousedown with its direction.
#[tauri::command]
fn start_window_resize_rust(window: tauri::WebviewWindow, direction: String) -> Result<(), String> {
    use tauri_runtime::ResizeDirection;
    let direction = match direction.as_str() {
        "north" => ResizeDirection::North,
        "south" => ResizeDirection::South,
        "east" => ResizeDirection::East,
        "west" => ResizeDirection::West,
        "north-east" => ResizeDirection::NorthEast,
        "north-west" => ResizeDirection::NorthWest,
        "south-east" => ResizeDirection::SouthEast,
        "south-west" => ResizeDirection::SouthWest,
        other => return Err(format!("{other:?} is not a resize direction")),
    };
    window
        .as_ref()
        .window()
        .start_resize_dragging(direction)
        .map_err(|e| e.to_string())
}

/// Every HUD panel that can be undocked into its own window other than the hologram --
/// that one already has a floating window of its own (see build_sprite_window) with its own
/// PNGTuber-style presentation, so its "Undock" button goes there instead. Panel id, window
/// title suffix, and a starting size sane for that panel's content.
const PANEL_WINDOWS: &[(&str, &str, f64, f64)] = &[
    ("chat", "Neural Dialogue Stream", 480.0, 680.0),
    // Wider and shorter than the rest: 80 columns is what a terminal is for, and a shell
    // squeezed into a 380px column wraps every second command.
    ("terminal", "Terminal", 760.0, 520.0),
    // The AETHER CODE board: the same conversation panel with the task rail beside it, which
    // is the whole reason it has a window of its own -- the rail does not fit in the HUD's
    // 380px chat column. Wide enough for a 16rem rail and a readable conversation next to it.
    ("code", "Aether Code tasks", 900.0, 680.0),
];

/// Rust-native "undock" for any HUD panel that isn't the hologram: opens a normal, decorated,
/// resizable window showing just that one panel full-bleed, so a screen too small for the
/// three-column HUD (see the narrow-window stacking in frontend/css/layout.css) has somewhere
/// to send a panel instead of squeezing everything into one scrolling column. The window loads
/// the same index.html as the main HUD with `?panel=<id>` on the URL; frontend/index.html's
/// inline bootstrap script and the `[data-solo-panel]` rules in layout.css do the actual
/// hiding, so this window runs the exact same app.js the main HUD does -- nothing about a
/// panel's live behaviour (chat, telemetry polling, quick commands) is reimplemented here.
///
/// Re-shows and focuses an already-open one rather than building a second, matching
/// toggle_sprite_window_rust and open_avatar_lab_rust.
///
/// `hologram` is the one thing about the window the page cannot do for itself. Trident, on the
/// board window, 2026-10-13: *"standard window on the themes except cyberpunk. That can have a
/// dark fade behind it and have it look like a hologram."* Transparency and the frame are
/// decided when the window is built and cannot be changed afterwards, so the caller passes the
/// mode it is painting in. Everything else about the look is CSS -- see the
/// `[data-solo-hologram]` rules in css/A1theme.css -- and the `&hologram=1` on the URL is what
/// tells the page it is drawing its own edges, including the close button, because a frameless
/// window whose page does not know it is frameless cannot be closed.
#[tauri::command]
fn open_panel_window_rust(
    app: tauri::AppHandle,
    panel: String,
    hologram: Option<bool>,
) -> Result<(), String> {
    let Some(&(id, title, width, height)) = PANEL_WINDOWS.iter().find(|(id, ..)| *id == panel)
    else {
        return Err(format!("{panel:?} is not a panel that can be undocked"));
    };
    let hologram = hologram.unwrap_or(false);

    let label = format!("panel-{id}");
    if let Some(window) = app.get_webview_window(&label) {
        window.show().map_err(|e| e.to_string())?;
        return window.set_focus().map_err(|e| e.to_string());
    }

    let url = if hologram {
        format!("index.html?panel={id}&hologram=1")
    } else {
        format!("index.html?panel={id}")
    };
    let builder =
        tauri::WebviewWindowBuilder::new(&app, &label, tauri::WebviewUrl::App(url.into()))
            .title(format!("AETHER1 -- {title}"))
            .inner_size(width, height)
            .min_inner_size(280.0, 200.0)
            .resizable(true);
    // Frameless so the page can draw the fade past where a title bar would be, and
    // transparent so the fade has something to fade into. Where the compositor will not give
    // us transparency the window renders opaque instead of failing, which is a dark window
    // with a hologram frame drawn in it -- the look degrades, nothing breaks, and the page's
    // own close button is there either way.
    let builder = if hologram {
        builder.decorations(false).transparent(true)
    } else {
        builder
    };
    builder.build().map(|_| ()).map_err(|e| e.to_string())
}

/// Shared by both the native Tauri path and `--serve`: opens the real sqlite file at
/// backend/aether1_memory.db, falling back to a temp-dir sqlite file if that fails.
/// Copies a borrowed icon into one that can outlive the setup closure, which is what a
/// background thread needs. Tauri hands out the window icon as a borrow of the app.
fn owned_icon(base: Option<&tauri::image::Image<'_>>) -> Option<tauri::image::Image<'static>> {
    let base = base?;
    Some(tauri::image::Image::new_owned(
        base.rgba().to_vec(),
        base.width(),
        base.height(),
    ))
}

/// Tints the tray icon amber, so a crash is visible at a glance without shipping a second
/// icon file. Pushing the existing pixels towards amber rather than drawing a new image
/// means this keeps working if the icon is ever redrawn, and it keeps the silhouette --
/// what changes is the colour, which is the whole signal.
fn amber_icon(base: Option<&tauri::image::Image<'_>>) -> Option<tauri::image::Image<'static>> {
    let base = base?;
    let (width, height) = (base.width(), base.height());
    let mut rgba = base.rgba().to_vec();
    // `as_chunks_mut::<4>` rather than `chunks_exact_mut(4)`: the pixel width is a constant,
    // and saying so lets the compiler drop the remainder branch. Newer clippy asks for this
    // by name.
    for pixel in rgba.as_chunks_mut::<4>().0 {
        // Alpha is left alone: tinting the transparent parts would turn the icon into a
        // square. Everything visible is mixed halfway towards amber, which keeps the shape
        // readable where a flat fill would lose it.
        if pixel[3] == 0 {
            continue;
        }
        pixel[0] = ((pixel[0] as u16 + 0xFF) / 2) as u8;
        pixel[1] = ((pixel[1] as u16 + 0xA5) / 2) as u8;
        pixel[2] = ((pixel[2] as u16) / 2) as u8;
    }
    Some(tauri::image::Image::new_owned(rgba, width, height))
}

/// Offers the companion as first responder for one crash: the tray goes amber and says what
/// died, a notification carries the same sentence, and the HUD is handed the whole assembled
/// context so the conversation it opens already knows about the crash rather than asking.
///
/// Every step here is allowed to fail quietly except the last. A tray that will not repaint
/// or a desktop that has no notifications is a worse experience, not a reason to lose the
/// crash -- so the event to the frontend goes out regardless, and the HUD is the one surface
/// that is always told.
fn announce_crash<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    crash: &watchers::crash::Crash,
    amber: Option<tauri::image::Image<'static>>,
    plain: Option<tauri::image::Image<'static>>,
    own_renderer: bool,
) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Some(amber) = amber {
            let _ = tray.set_icon(Some(amber));
        }
        let _ = tray.set_tooltip(Some(format!(
            "AETHER1 -- {}. Open AETHER1 to look into it.",
            crash.headline()
        )));
        // The amber is a notice, not a state to live in: it clears itself so the tray does
        // not stay orange for the rest of the session over a crash you already read.
        let app_for_reset = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(120));
            if let Some(tray) = app_for_reset.tray_by_id(TRAY_ID) {
                if let Some(plain) = plain {
                    let _ = tray.set_icon(Some(plain));
                }
                let _ = tray.set_tooltip(Some(format!(
                    "AETHER1 -- running (build {})",
                    short_hash(BUILT_COMMIT)
                )));
            }
        });
    }

    use tauri_plugin_notification::NotificationExt;
    let _ = app
        .notification()
        .builder()
        .title(crash.headline())
        .body(if own_renderer {
            // AETHER1's own window process. Saying "open AETHER1 to look into it" about the
            // thing that draws AETHER1 would be asking the operator to use what just broke.
            "This is AETHER1's own window process. The next launch will start it with the \
             accelerated rendering path off, which usually settles it."
        } else {
            "AETHER1 has the details. Open it to look into this together."
        })
        .show();

    let _ = app.emit(
        "crash-detected",
        serde_json::json!({
            "headline": crash.headline(),
            "context": crash.as_context(),
            "crash": crash,
        }),
    );
}

/// Every copy of AETHER1 on this machine, as the HUD reads it. The shape is flattened here
/// rather than derived, so the wire format stays something a person can read in devtools
/// and does not change whenever the Rust enums do.
fn installs_payload(
    found: &[installs::Install],
    running: Option<&installs::Version>,
) -> Vec<serde_json::Value> {
    found
        .iter()
        .map(|install| {
            let standing = installs::standing(install, running);
            serde_json::json!({
                "id": install.id,
                "path": install.path.display().to_string(),
                "kind": install.kind.describe(),
                "version": install.version.as_ref().map(|version| version.label()),
                "running": install.running,
                "offered": standing.offered(),
                "description": install.describe(),
                "command": match &install.removal {
                    installs::Removal::HandOver { command, .. } => Some(command.clone()),
                    _ => None,
                },
            })
        })
        .collect()
}

/// Step 48: what else is installed. Read on demand by the HUD, and at startup by the scan
/// below -- both go through installs::detect so there is one answer, not two.
#[tauri::command(async)]
fn other_installs_rust() -> Vec<serde_json::Value> {
    let machine = installs::ThisMachine;
    let found = installs::detect(&machine);
    let running = machine.running_version();
    installs_payload(&found, running.as_ref())
}

/// Removes one copy, named by the id the scan gave it. Re-detects rather than trusting an
/// id the HUD has been holding since startup: between the prompt appearing and the operator
/// answering it, the copy may already be gone.
#[tauri::command(async)]
fn remove_install_rust(id: String) -> Result<String, String> {
    let machine = installs::ThisMachine;
    let found = installs::detect(&machine);
    let install = found
        .iter()
        .find(|install| install.id == id)
        .ok_or_else(|| format!("that copy is no longer here (id {id})"))?;
    match installs::remove(install, &machine)? {
        installs::Outcome::Removed { paths } => Ok(format!(
            "Removed {} ({} file{} deleted).",
            install.path.display(),
            paths.len(),
            if paths.len() == 1 { "" } else { "s" }
        )),
        installs::Outcome::Ran { .. } => Ok(format!("Uninstalled {}.", install.path.display())),
        installs::Outcome::HandedOver { command } => Ok(format!(
            "{} belongs to a package manager. Run this to remove it:\n{command}",
            install.path.display()
        )),
    }
}

/// "Keep them, and stop asking." Answering the prompt with no is a decision, and a decision
/// that is forgotten by the next launch is a prompt that never goes away.
#[tauri::command(async)]
fn keep_other_installs_rust(engine: tauri::State<'_, LlmEngine>) -> Result<(), String> {
    engine
        .db()
        .set_setting(installs::NOTICE_SETTING, &serde_json::json!(false))
        .map_err(|e| format!("could not save that: {e}"))
}

/// Retrieves all available agents, optionally filtered by type or capability
#[tauri::command(async)]
fn get_agents_rust(engine: tauri::State<'_, LlmEngine>) -> Result<Vec<agents::Agent>, String> {
    // Retrieve persisted selection state from settings
    let selected_ids: Option<Vec<String>> = engine
        .db()
        .get_setting("selected_agent_ids")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok());

    Ok(agents::get_agents(selected_ids))
}

/// Updates the selection state of agents and persists it
#[tauri::command(async)]
fn set_agent_selection_rust(
    engine: tauri::State<'_, LlmEngine>,
    selected_ids: Vec<String>,
) -> Result<(), String> {
    engine
        .db()
        .set_setting("selected_agent_ids", &serde_json::json!(selected_ids))
        .map_err(|e| format!("could not save selection: {e}"))
}

/// The one place a process gets its engine: the native app, `--serve`, and every CLI
/// subcommand all come through here. That makes it the place to hand the egress gate the
/// settings database (see src/net.rs) -- `net::install` is called on whichever database
/// this ends up with, including the temp fallback, before the engine is returned and
/// therefore before anything can reach the network.
fn build_llm_engine() -> LlmEngine {
    let engine = open_llm_engine();
    net::install(engine.db());
    // Where approved project policies are kept. See code_policy::document.
    code_policy::install(engine.db());
    // The one-time switch-on for installs that had tools off without choosing to. Here
    // for the same reason `net::install` is: it is the single path every entry point
    // shares, and it has to happen before anything asks a model a question.
    tools::apply_default_on(engine.db());
    // And the one-time move off the old default name, here for the same reason.
    persona_voice::apply_default_name(engine.db());
    // Before anything reads the provider: a mislabelled Ollama is the difference between a
    // companion that can search and one that cannot. See the function for why.
    llm::adopt_ollama_behind_openai_label(engine.db());
    // Then the broader version of the same idea: look at what is actually listening on
    // this machine and configure AETHER1 to use it, rather than leaving the operator to
    // assemble a provider, an address and a model by hand. Runs after the relabel above so
    // that a server already correctly configured is not re-examined.
    local_server::apply_autostart_default(engine.db());
    local_server::adopt_local_server(engine.db());
    engine
}

fn open_llm_engine() -> LlmEngine {
    // Evaluation runs use a separate database. A bad override must fail rather than
    // silently falling back to the operator's real conversations and settings.
    let eval_db = std::env::var_os("AETHER1_CODE_EVAL_DB");
    // One place decides where this is, because the sandbox masks the same path. See
    // `settings_db_path`.
    let db_path = settings_db_path();
    // The native path creates backend/ as a side effect of setting up the audio cache in
    // setup(), but a headless run (--serve, or a CLI subcommand) reaches this first. Without
    // this, sqlite can't create the file in a directory that doesn't exist yet, and every
    // headless invocation on a fresh checkout would silently fall back to a temp database --
    // i.e. the CLI would keep its own separate memory until the GUI had been opened once.
    if let Some(parent) = db_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match MemoryDb::open(&db_path) {
        Ok(db) => {
            // Create the vault on first run, so the very first conversation already has
            // somewhere to remember things. Best-effort: a companion that refuses to start
            // because it could not create a folder would be worse than one with no memory.
            if let Err(e) = vault::ensure(&db) {
                eprintln!("[AETHER1] Memory vault unavailable: {e}");
            }
            // Likewise once, on the first run only: the programs the companion may ask to
            // run. See STARTER_ALLOWLIST for why the list is short and what keeps it safe.
            tools::mutating::seed_starter_allowlist(&db);
            // And the coding panel's own list, which is a different question with a
            // different answer -- build and test tools, confined to one project folder,
            // and inert until the operator turns the `run` permission on.
            code_workspace::seed_starter_allowlist(&db);
            // And the skill that ships with the program, copied into the operator's
            // skills folder once so that `compose_song` has the language to hand. See
            // tools::skills::seed_bundled for why it is copied rather than read in place.
            tools::skills::seed_bundled(&db);
            // And the one tool that ships already allowed: writing a song that is already
            // on this machine out as an audio file. See tools::compose::seed_always_allowed
            // for why that one and nothing else.
            tools::compose::seed_always_allowed(&db);
            // Any provider key still sitting in the settings table as plain text moves
            // into the system credential store here, once, rather than on the day its
            // owner happens to press Save in Settings again -- which for a key typed in
            // a year ago is never. See secrets::migrate.
            secrets::migrate(&db);
            LlmEngine::new(db)
        }
        Err(e) => {
            if eval_db.is_some() {
                panic!(
                    "evaluation database {} could not be opened: {e}",
                    db_path.display()
                );
            }
            // NOT ":memory:" -- MemoryDb opens a fresh connection per call (matching
            // memory_db.py's own pattern, which is fine for a real file), so a literal
            // SQLite ":memory:" database would be destroyed and recreated empty on
            // every single call. A real temp file actually persists for the session.
            let fallback_path = std::env::temp_dir().join("aether1_fallback_memory.db");
            eprintln!(
                "[AETHER1] Could not open {} ({e}); the Rust LLM engine will use {} for this session instead.",
                db_path.display(),
                fallback_path.display()
            );
            LlmEngine::new(
                MemoryDb::open(&fallback_path).expect("fallback sqlite path should always open"),
            )
        }
    }
}

fn main() {
    // Both `ring` and `aws-lc-rs` end up in the dependency tree now (ureq pulls in one,
    // msedge-tts's cert verifier the other), and rustls refuses to guess between two linked
    // providers -- pin one explicitly before anything on any thread makes its first TLS
    // connection (the update-checker and TTS both do). Must run before the telemetry/update
    // threads spawned below (or --serve's own telemetry thread) could possibly race it.
    rustls::crypto::ring::default_provider()
        .install_default()
        .expect("installing the rustls crypto provider should only fail if called twice");

    // Everything except a bare launch short-circuits before tauri::Builder is ever
    // constructed, so the native app's setup (tray, asset-protocol scope, window) never
    // runs in a headless process. See cli.rs for the argument parsing and server.rs for
    // the axum app.
    let invocation = cli::parse(&std::env::args().collect::<Vec<_>>());
    // `aether1 face` with nothing already running: this launch becomes the instance, and
    // the face has to be opened from setup() below rather than by the single-instance
    // handler, which only ever runs for the *second* launch.
    // Inside the sandbox, and before anything else this process would normally do: no
    // tray, no database, no window. It bridges one socket and runs one command.
    if let cli::Invocation::NetRelay {
        net_socket,
        model_socket,
        argv,
    } = &invocation
    {
        std::process::exit(code_proxy::relay_main(
            net_socket.as_deref(),
            model_socket.as_deref(),
            argv,
        ));
    }
    /* The PDF parser, in the same place and for the same reason as the relay above: no
    tray, no database, no window, and nothing of the app's own setup. It parses one file,
    prints the pages as JSON and exits -- and if the parser aborts on a damaged document,
    the process that dies is this one rather than the companion. See
    `tools::document::pdf_pages_in_child`. */
    if let cli::Invocation::ReadPdf { path } = &invocation {
        std::process::exit(tools::document::read_pdf_entry_point(path));
    }
    let open_face_at_launch = matches!(invocation, cli::Invocation::Face);
    let open_ask_at_launch = matches!(invocation, cli::Invocation::Ask);
    match invocation {
        // `show`/`toggle`/`face`/`ask` continue into the app path: the single-instance plugin
        // below hands their argv to the already-running instance, and if there isn't one,
        // this launch becomes it.
        cli::Invocation::App
        | cli::Invocation::Window { .. }
        | cli::Invocation::Face
        | cli::Invocation::Ask
        | cli::Invocation::TypeAnswer => {}
        // Headless HTTP mode.
        cli::Invocation::Serve { lan } => {
            let engine = build_llm_engine();
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("failed to build tokio runtime for --serve");
            runtime.block_on(server::run(engine, lan));
            return;
        }
        // One-shot CLI: prompt/status/say/discover/announce/help/version.
        other => std::process::exit(cli::run(other)),
    }

    // Before the webview exists, and only on the path that builds one. On a machine where
    // WebKitGTK's renderer has already failed, this starts it one rung down the fallback
    // ladder instead of repeating the failure; on every other machine it sets nothing. See
    // webview.rs for why neither variable is set pre-emptively.
    webview::arm();

    let llm_engine = build_llm_engine();

    tauri::Builder::default()
        // Must be the first plugin registered (see the plugin's own docs). A second
        // `aether1` launch -- including `aether1 show` and `aether1 toggle` -- exits
        // immediately after handing its argv to the instance already running, which is
        // what makes those subcommands reach this window, and what stops the tray from
        // sprouting a second icon when the app is launched twice.
        .plugin(tauri_plugin_single_instance::init(
            |app, argv, _cwd| match cli::parse(&argv) {
                cli::Invocation::Window { toggle: true } => hotkey::toggle_window(app),
                // `aether1 face` from a second launch opens the face and leaves the HUD
                // exactly as it was -- summoning the main window too would undo the point
                // of a command whose whole job is to put something on a *different* screen.
                cli::Invocation::Face => {
                    if let Err(e) = toggle_face_window_rust(app.clone(), true) {
                        eprintln!("[AETHER1] Could not open the fullscreen face: {e}");
                    }
                }
                // `aether1 type-answer`, which is how a Wayland compositor's own keybinding
                // reaches the hand-off -- the application-registered chord does not fire
                // there (see hotkey::warn_if_wayland). The HUD is deliberately *not*
                // summoned: this command exists to type into the window the operator is
                // already in, and raising ours would take the focus it is aiming at.
                cli::Invocation::TypeAnswer => hotkey::request_handoff(app),
                // `aether1 ask`, the same arrangement for the same reason: on Wayland the
                // chord in ask.rs is registered and never fires, so the compositor's
                // keybinding calls this. Also deliberately does not raise the HUD -- the
                // Ask window is the whole point of not having to.
                cli::Invocation::Ask => summon_ask_window(app),
                _ => hotkey::show_window(app),
            },
        ))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        // A page that loaded is the only proof there is that the renderer came up on the
        // rung this launch chose, and it is proof the Rust side cannot get any other way:
        // the window object exists whether or not anything was ever drawn in it.
        .on_page_load(|_window, _payload| webview::rendered())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(llm_engine)
        .manage(background_services::ManagedOllama::default())
        .manage(Arc::new(llm::Pulse::default()))
        .manage(lan::ManagedServer::default())
        // Only the native app ever has this. `--serve` returns from main() long before
        // here, so in a headless run the map of live terminals does not exist to be
        // reached -- the isolation is a fact about the process, not a check that has to be
        // remembered.
        .manage(terminal::Handle::default())
        .invoke_handler(tauri::generate_handler![
            generate_response_rust,
            generate_response_streaming_rust,
            agent_genesis_rust,
            test_llm_connection_rust,
            scan_models_rust,
            gateway_models_rust,
            speciality_models_rust,
            set_speciality_model_rust,
            flow_mode_rust,
            set_flow_mode_rust,
            set_flow_line_rust,
            doctor_report_rust,
            doctor_repair_rust,
            doctor_attend_rust,
            run_diagnostics_rust,
            setup_advice_rust,
            brains_rust,
            provider_accounts_rust,
            forget_provider_account_rust,
            hf_search_rust,
            hf_quants_rust,
            pull_model_rust,
            start_download_rust,
            download_status_rust,
            forget_download_rust,
            voice_catalogue_rust,
            system_voices_rust,
            test_system_voice_rust,
            uninstall_managed_piper_rust,
            start_graft_install_rust,
            graft_install_status_rust,
            forget_graft_install_rust,
            start_voice_download_rust,
            voice_download_status_rust,
            forget_voice_download_rust,
            audio_devices_rust,
            songs_rust,
            song_score_rust,
            export_song_rust,
            desktop_theme_rust,
            start_local_server_rust,
            get_static_info_rust,
            get_tools_rust,
            get_actions_rust,
            pending_actions_rust,
            approve_action_rust,
            resume_after_action_rust,
            answer_question_rust,
            interrupted_turn_rust,
            resume_interrupted_turn_rust,
            undo_action_rust,
            reject_action_rust,
            set_always_allowed_rust,
            set_press_only_rust,
            persona_access_rust,
            set_persona_access_rust,
            get_messages_rust,
            clear_messages_rust,
            list_sessions_rust,
            new_session_rust,
            rename_session_rust,
            delete_session_rust,
            rewind_session_rust,
            undo_rewind_session_rust,
            list_model_requests_rust,
            terminal_open_rust,
            terminal_write_rust,
            terminal_resize_rust,
            terminal_close_rust,
            reset_benchmarks_rust,
            open_vault_folder_rust,
            connectors_rust,
            save_connectors_rust,
            check_connector_rust,
            connector_recipes_rust,
            add_connector_recipe_rust,
            allow_connector_tool_rust,
            try_connector_tool_rust,
            browser_status_rust,
            browser_take_over_rust,
            browser_stop_rust,
            browser_allow_site_rust,
            vault_notes_rust,
            vault_note_rust,
            vault_save_note_rust,
            vault_restore_note_rust,
            vault_seal_accept_rust,
            vault_seal_restore_rust,
            vault_graph_rust,
            vault_related_rust,
            vault_between_rust,
            vault_search_rust,
            graft_detect_projects_rust,
            graft_build_graph_rust,
            graft_track_project_rust,
            graft_version_rust,
            get_settings_rust,
            save_settings_rust,
            code_set_level_rust,
            code_effective_rust,
            code_policy_pending_rust,
            code_net_status_rust,
            code_net_allow_rust,
            code_net_forget_rust,
            code_net_decide_rust,
            code_net_clear_rust,
            generate_speech_rust,
            speech_clip_rust,
            transcribe_rust,
            voice_status_rust,
            voice_advice_rust,
            code_advice_rust,
            code_chat_ask_rust,
            code_agents_ask_rust,
            code_local_models_rust,
            code_set_model_preference_rust,
            task_seats_rust,
            task_seat_choices_rust,
            set_task_model_rust,
            code_run_approved_rust,
            code_run_folder_rust,
            code_new_project_rust,
            code_engine_run_rust,
            code_chat_history_rust,
            code_chat_clear_rust,
            code_tasks_rust,
            code_journal_rust,
            code_checkpoint_preview_rust,
            code_checkpoint_list_rust,
            code_checkpoint_restore_rust,
            code_task_create_rust,
            code_task_focus_rust,
            code_task_rename_rust,
            code_task_kind_rust,
            code_task_model_rust,
            code_task_done_rust,
            code_task_brief_rust,
            code_task_pin_rust,
            code_task_delete_rust,
            code_review_now_rust,
            code_unattended_rust,
            code_unattended_start_rust,
            code_unattended_stop_rust,
            code_plan_rust,
            code_plan_mint_rust,
            code_scratch_list_rust,
            code_scratch_read_rust,
            code_scratch_publish_rust,
            code_scratch_clear_rust,
            code_conventions_rust,
            test_speech_rust,
            list_personas_rust,
            voice_pickers_rust,
            pronunciations_rust,
            set_pronunciations_rust,
            set_persona_voice_rust,
            clear_persona_voice_rust,
            get_version_info,
            other_installs_rust,
            remove_install_rust,
            keep_other_installs_rust,
            check_for_update_rust,
            apply_update_rust,
            profile_report_rust,
            revoke_device_rust,
            whoami_rust,
            members_list_rust,
            member_add_rust,
            member_rename_rust,
            member_authority_rust,
            member_age_rust,
            member_shares_aurora_rust,
            house_rules_rust,
            house_rules_save_rust,
            household_flags_rust,
            household_flag_dismiss_rust,
            child_sessions_rust,
            child_messages_rust,
            child_notes_rust,
            child_note_rust,
            member_remove_rust,
            device_owner_rust,
            lan_status_rust,
            lan_start_rust,
            lan_stop_rust,
            lan_new_phrase_rust,
            lan_set_phrase_rust,
            lan_new_pairing_code_rust,
            lan_clear_pairing_code_rust,
            lan_discover_rust,
            lan_pair_with_rust,
            lan_peer_fingerprint_rust,
            lan_forget_peer_rust,
            lan_peer_models_rust,
            lan_set_chat_peer_rust,
            connections_rust,
            github_sign_in_start_rust,
            github_sign_in_poll_rust,
            github_sign_out_rust,
            github_decline_updates_rust,
            download_update_rust,
            reveal_update_download_rust,
            toggle_sprite_window_rust,
            toggle_face_window_rust,
            toggle_answer_window_rust,
            answer_window_open_rust,
            ask_window_payload_rust,
            ask_submit_rust,
            ask_dismiss_rust,
            ask_open_hud_rust,
            handoff_reach_rust,
            answer_prefs_rust,
            answer_handoff_rust,
            open_avatar_lab_rust,
            open_panel_window_rust,
            set_window_always_on_top_rust,
            show_main_window_rust,
            start_window_drag_rust,
            minimize_window_rust,
            toggle_maximize_window_rust,
            window_is_maximized_rust,
            close_window_rust,
            start_window_resize_rust,
            set_game_mode_rust,
            get_agents_rust,
            set_agent_selection_rust,
            wake_telemetry_rust
        ])
        .on_window_event(|window, event| {
            // Any window event at all is a reason for the telemetry loop to look again: a
            // window shown, focused, restored from the taskbar or moved to another screen all
            // arrive here, and the loop's own check is what decides whether there is anything
            // to feed. Waking it when there is not costs one `is_visible()` call.
            if let Some(pulse) = window.app_handle().try_state::<Arc<llm::Pulse>>() {
                pulse.wake();
            }

            // Closing the main HUD window hides it to the tray rather than exiting. AETHER1
            // is a background thing -- the hotkey summons it, the crash watcher and the
            // model server keep running, the tray icon says it is there -- and a close
            // button that ends all of that is at odds with every other part of the app.
            // Quitting is deliberate and lives in one place: "Quit AETHER1" in the tray
            // menu.
            //
            // This used to hide only while the desktop sprite or the fullscreen face was up,
            // and quit otherwise. That was the same reasoning applied to two cases instead
            // of all of them.
            if window.label() == MAIN_LABEL {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    let app = window.app_handle();
                    api.prevent_close();
                    let _ = window.hide();

                    // Said once, and only once. An app that vanishes from the screen and
                    // keeps running is a reasonable thing to be; an app that does it without
                    // saying so is a process somebody finds in a task manager three days
                    // later. After the first time it is just how AETHER1 behaves.
                    let db = app.state::<LlmEngine>();
                    let db = db.db();
                    if !db.get_setting_bool(CLOSE_TO_TRAY_NOTICE, false) {
                        let _ = db.set_setting(CLOSE_TO_TRAY_NOTICE, &serde_json::json!(true));
                        use tauri_plugin_notification::NotificationExt;
                        let _ = app
                            .notification()
                            .builder()
                            .title("AETHER1 is still running")
                            .body(
                                "The window closed to the tray. Open it from the tray icon, \
                                 or choose Quit AETHER1 there to stop it.",
                            )
                            .show();
                    }
                }
            }
        })
        .setup(move |app| {
            // Let the webview load synthesized speech files directly off disk via
            // convertFileSrc (see synthesizeSpeechUrl in frontend/js/app.js) -- the asset
            // protocol is opt-in per-directory, and this path is only known at runtime (it's
            // relative to wherever this checkout happens to live), so it's granted here
            // rather than as a fixed glob in tauri.conf.json.
            let audio_cache_dir = project_root().join("backend").join("audio_cache");
            std::fs::create_dir_all(&audio_cache_dir)?;
            app.asset_protocol_scope()
                .allow_directory(&audio_cache_dir, false)?;

            // Global hotkey to summon/dismiss the HUD. A chord that won't parse or is
            // already taken by another application is a warning, never a startup failure --
            // the tray and `aether1 toggle` both still work without it.
            match hotkey::reregister_from_settings(app.handle()) {
                Ok(()) => hotkey::warn_if_wayland(
                    &app.state::<LlmEngine>()
                        .db()
                        .get_setting_string("hotkey_toggle", hotkey::DEFAULT_TOGGLE),
                ),
                Err(e) => eprintln!("[AETHER1] Global hotkey not registered: {e}"),
            }

            /* The Ask window's chord arrives as an event because hotkey.rs is generic over
            the runtime -- it has to be, so `aether1 doctor` links without windows -- and
            building a window needs the concrete handle. One listener, here, where the
            handle is concrete. */
            {
                use tauri::Listener;
                let handle = app.handle().clone();
                app.handle().listen(hotkey::ASK_REQUESTED_EVENT, move |_| {
                    summon_ask_window(&handle);
                });
            }

            // Startup & Performance: reconcile the login-autostart entry with the saved
            // setting (it can drift -- e.g. someone deletes the .desktop file by hand), then
            // auto-start Ollama if that's turned on and Game Mode isn't currently active
            // (Game Mode's whole point is to keep it stopped across a restart too).
            {
                let engine = app.state::<LlmEngine>();
                let autostart_app = engine.db().get_setting_bool("autostart_app", false);
                if let Err(e) = sync_autostart(app.handle(), autostart_app) {
                    eprintln!("[AETHER1] Could not sync launch-at-login: {e}");
                }

                let autostart_ollama = engine.db().get_setting_bool("autostart_ollama", true);
                let game_mode = engine.db().get_setting_bool("game_mode", false);
                if autostart_ollama && !game_mode {
                    let managed = app.state::<background_services::ManagedOllama>();
                    let result = background_services::start_ollama_if_needed(&engine, &managed);
                    if result["ok"] != serde_json::json!(true) {
                        eprintln!(
                            "[AETHER1] Auto-start of the model server: {}",
                            result["message"].as_str().unwrap_or("unknown error")
                        );
                    }
                }

                // Putting this machine on the network at startup, when that has been asked
                // for. Off unless it has been: opening the app must never be the thing that
                // exposes a machine. Game Mode's whole point is quieting background work, so
                // it holds this back the same way it holds Ollama back.
                if !game_mode {
                    // On a thread: starting a server means waiting for a child process to
                    // bind a port, and nothing about the window appearing should wait on
                    // that. `start_if_asked_for` is silent when the setting is off, so the
                    // thread costs nothing on the normal path.
                    let app_handle = app.handle().clone();
                    std::thread::spawn(move || {
                        let engine = app_handle.state::<LlmEngine>();
                        let managed = app_handle.state::<lan::ManagedServer>();
                        lan::start_if_asked_for(&engine, &managed);
                    });
                }
            }

            // Step 47, the first of doctor.rs's three moments: the whole list runs once at
            // startup, so the app knows what it is standing on before anyone asks it for
            // anything. On a thread, because it spawns a few processes and opens two short
            // connections and none of that belongs in front of the window appearing; and
            // after a pause, because the Ollama that autostart just started deserves a
            // moment to answer before being reported as silent.
            //
            // It says so, and -- only when the operator has turned self-repair on -- it
            // fixes what it can. The original rule here was that nothing is ever repaired at
            // startup, because a fix nobody agreed to is not a fix. That rule was about
            // agreement rather than timing, and `SELF_REPAIR_SETTING` is the agreement: a
            // switch they read and turned on, covering this whole class of repair once,
            // rather than a prompt they cannot answer because they are not at the machine.
            // With the switch off this is exactly what it was. With it on, nothing needing
            // root is run regardless, and rung 3 still holds each repair to one attempt.
            {
                let app_handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(3));
                    let engine = app_handle.state::<LlmEngine>();
                    let facts = doctor_facts(&app_handle);
                    let (_, health) = doctor::report(engine.db(), &facts);
                    println!("[AETHER1] self-check: {}", health.headline);
                    for check in health
                        .checks
                        .iter()
                        .filter(|check| check.verdict != doctor::Verdict::Ok)
                    {
                        println!(
                            "[AETHER1]   [{}] {} -- {}",
                            check.verdict.mark(),
                            check.title,
                            check.detail
                        );
                    }
                    if health.worst() != doctor::Verdict::Ok {
                        if doctor::self_repair_enabled(engine.db()) {
                            let handle_for_hotkey = app_handle.clone();
                            let in_app = move |_repair: doctor::RepairId| {
                                hotkey::reregister_from_settings(&handle_for_hotkey)
                                    .map(|()| "re-registered the hotkey".to_string())
                            };
                            let attended = doctor::attend(&engine, &facts, Some(&in_app));
                            println!("[AETHER1] self-repair: {}", attended.as_report().trim());
                            // The HUD is told whether or not anything worked: a pass that
                            // fixed nothing is the one the operator most needs to see,
                            // because it is the one where the switch they turned on did not
                            // do what they turned it on for.
                            let _ = app_handle.emit(
                                "self-repair-done",
                                serde_json::json!({
                                    "headline": attended.headline(),
                                    "report": attended.as_report(),
                                    "attended": attended,
                                }),
                            );
                        } else {
                            println!(
                                "[AETHER1] Settings -> Diagnostics has the same list, with the \
                                 repairs AETHER1 can make to what is broken. `aether1 doctor` \
                                 prints it in a terminal."
                            );
                        }
                    }
                });
            }

            // Native tray icon so there's a visible indicator (and a quick way to
            // reopen/quit) while AETHER1 runs headlessly in the background.
            let show_item = MenuItem::with_id(app, "show", "Show AETHER1", true, None::<&str>)?;
            let update_item = MenuItem::with_id(
                app,
                "check_update",
                "🔄 Check for Updates",
                true,
                None::<&str>,
            )?;
            // In the tray rather than only in the HUD: the face is for a screen you are not
            // sitting in front of, and reaching it should not require first summoning the
            // window it is meant to replace.
            let face_item =
                MenuItem::with_id(app, "face", "🙂 Fullscreen Face", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit AETHER1", true, None::<&str>)?;
            let tray_menu =
                Menu::with_items(app, &[&show_item, &face_item, &update_item, &quit_item])?;

            // Whether the last check found a newer commit on `main` -- read by the
            // "check_update" click handler to decide whether the next click should check
            // again or actually install the update (see perform_update).
            let update_available = Arc::new(AtomicBool::new(false));
            // Debounce: true while a check or an update is already running, so a double
            // click (or a click landing during the launch-time check below) can't start a
            // second one -- two concurrent `perform_update` calls would run two concurrent
            // `git pull`/`cargo build` and could both relaunch the app.
            let update_in_progress = Arc::new(AtomicBool::new(false));

            /* The companion's way in to the same install. `install_update` is a tool call
            and has no AppHandle, so the app hands it one of these at startup; outside the
            desktop app nothing is installed and the tool says so rather than pretending.
            See `tools::update` for the log that made the tool necessary.

            It shares the tray's own debounce flag deliberately: two concurrent updates
            would be two concurrent `git pull`s and two rebuilds racing to relaunch, and
            the operator has two ways to start one. */
            {
                let app = app.handle().clone();
                let in_progress = update_in_progress.clone();
                tools::update::set_installer(Box::new(move || {
                    if in_progress
                        .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
                        .is_err()
                    {
                        return Err("an update is already running -- its progress is in \
                                    Settings > Updates"
                            .to_string());
                    }
                    let app = app.clone();
                    let in_progress = in_progress.clone();
                    /* The two update mechanisms are two different acts, and this is
                    where they part. `perform_update_core` refuses `Mode::Release` outright
                    and says why, so sending an installed copy down it would have the tool
                    promising a rebuild and a restart while a background thread failed
                    immediately -- the operator approves the card and nothing ever happens.
                    An installed copy's update is the signed bundle, which is what
                    `download_update_to_disk` fetches and verifies. */
                    let release_mode = releases::mode() == releases::Mode::Release;
                    /* Started and reported, not waited for, on either path. A rebuild takes
                    minutes and ends by relaunching the app, and a bundle is half a
                    gigabyte: a call that blocked on either would hold the turn open past
                    any sensible timeout, and on the rebuild it would hold it open until the
                    process the turn is running in exited. The operator would approve the
                    card and then watch a reply that never arrived. Progress and outcome go
                    to `update-progress`, which the HUD now listens to for the whole
                    session rather than only while the Settings button is in flight. */
                    std::thread::spawn(move || {
                        if release_mode {
                            emit_update_progress(
                                &app,
                                1,
                                "Downloading the update",
                                "fetching the signed bundle",
                                5,
                            );
                            match download_update_to_disk(&app) {
                                Ok((path, tag)) => emit_update_outcome(
                                    &app,
                                    &format!("Downloaded {tag}"),
                                    &path.display().to_string(),
                                    false,
                                ),
                                Err(e) => emit_update_outcome(&app, "Download failed", &e, true),
                            }
                        } else if let Err((stage, msg)) = perform_update_core(&app) {
                            // The operator approved this from a conversation, so the
                            // failure has to reach the same panel the progress did --
                            // otherwise it fails in the terminal and nowhere else.
                            emit_update_outcome(
                                &app,
                                "Update failed",
                                &update_failure(stage, &msg),
                                true,
                            );
                        }
                        in_progress.store(false, Ordering::Relaxed);
                    });
                    Ok(if release_mode {
                        "The download has started: it is fetching the signed bundle and \
                         checking its signature, and its progress is in the header strip and \
                         under Settings > Updates. Tell the operator that, and that nothing \
                         installs itself -- what they get is a verified file, and running it \
                         is their own last step."
                            .to_string()
                    } else {
                        "The update has started: it is fetching, rebuilding and will then \
                         restart the app. Its progress is in the header strip and under \
                         Settings > Updates. Tell the operator that, and that the app will \
                         restart itself when it is done."
                            .to_string()
                    })
                }));
            }

            let tray = TrayIconBuilder::with_id(TRAY_ID)
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip(format!(
                    "AETHER1 -- running (build {})",
                    short_hash(BUILT_COMMIT)
                ))
                .menu(&tray_menu)
                .show_menu_on_left_click(true)
                .on_menu_event({
                    let update_item = update_item.clone();
                    let update_available = update_available.clone();
                    let update_in_progress = update_in_progress.clone();
                    move |app, event| match event.id.as_ref() {
                        "show" => {
                            if let Some(window) = app.get_webview_window("main") {
                                let _ = window.show();
                                let _ = window.set_focus();
                            }
                        }
                        "check_update" => {
                            if let Some(tray) = app.tray_by_id(TRAY_ID) {
                                if update_in_progress
                                    .compare_exchange(
                                        false,
                                        true,
                                        Ordering::Relaxed,
                                        Ordering::Relaxed,
                                    )
                                    .is_ok()
                                {
                                    let update_item = update_item.clone();
                                    let update_available = update_available.clone();
                                    let update_in_progress = update_in_progress.clone();
                                    let app = app.clone();
                                    std::thread::spawn(move || {
                                        if update_available.load(Ordering::Relaxed) {
                                            perform_update(&app, &tray, &update_item);
                                        } else {
                                            run_update_check(
                                                &tray,
                                                &update_item,
                                                &update_available,
                                                local_only_enabled(&app),
                                                sign_in_declined(&app),
                                            );
                                        }
                                        // Unreached if perform_update succeeded (it calls
                                        // app.exit(0)), which is fine -- the process is
                                        // gone, so there's no stuck flag to worry about.
                                        update_in_progress.store(false, Ordering::Relaxed);
                                    });
                                }
                            }
                        }
                        // A toggle, like the menu item's own wording implies: clicking it
                        // again is how you get a fullscreen, undecorated window back off a
                        // screen if Esc did not reach it (a face on a monitor without focus
                        // never sees a keystroke).
                        "face" => {
                            let open = app.get_webview_window(FACE_LABEL).is_some();
                            if let Err(e) = toggle_face_window_rust(app.clone(), !open) {
                                eprintln!("[AETHER1] Could not toggle the fullscreen face: {e}");
                            }
                        }
                        "quit" => {
                            note_expected_exit(app);
                            app.exit(0);
                        }
                        _ => {}
                    }
                })
                .build(app)?;

            // Check once on launch, off the main thread so a slow/absent network never
            // delays showing the window.
            {
                let tray = tray.clone();
                let launch_local_only = local_only_enabled(&app.handle().clone());
                let launch_declined = sign_in_declined(&app.handle().clone());
                update_in_progress.store(true, Ordering::Relaxed);
                std::thread::spawn(move || {
                    run_update_check(
                        &tray,
                        &update_item,
                        &update_available,
                        launch_local_only,
                        launch_declined,
                    );
                    update_in_progress.store(false, Ordering::Relaxed);
                });
            }

            // Re-open the desktop sprite on launch if it was left enabled last session
            // (persisted the same way as every other setting -- see
            // toggle_sprite_window_rust/save_settings_rust). Defaults to off: this is an
            // opt-in feature, not something a fresh install should surprise anyone with.
            let sprite_was_enabled = app
                .state::<LlmEngine>()
                .db()
                .get_setting("desktop_sprite_enabled")
                .ok()
                .flatten()
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if sprite_was_enabled {
                if let Err(e) = build_sprite_window(app.handle()) {
                    eprintln!("[AETHER1] Could not reopen the desktop sprite window: {e}");
                }
            }

            // `aether1 face` started this process. Not persisted the way the sprite is:
            // asking for the face once is asking for it now, not forever -- a fullscreen
            // window that reappears on every launch until you find the setting that stops
            // it is a trap, and the tray item is right there when you want it again.
            if open_face_at_launch {
                if let Err(e) = build_face_window(app.handle()) {
                    eprintln!("[AETHER1] Could not open the fullscreen face: {e}");
                }
            }

            // `aether1 ask` started this process. Not persisted either, and for the same
            // reason as the face: the window is a gesture, not a state. This is the path a
            // Wayland compositor binding takes on the first press of the day, when the
            // chord cannot reach the app because the app is not running yet.
            if open_ask_at_launch {
                summon_ask_window(app.handle());
            }

            // The Answer window comes back the way the sprite does rather than the way the
            // face does: it is a window you put beside the HUD and read all day, so an
            // install that left it open means to find it open. Written by
            // toggle_answer_window_rust, which is also what the menu item calls.
            let answer_was_open = app
                .state::<LlmEngine>()
                .db()
                .get_setting_bool("answer_window", false);
            if answer_was_open {
                if let Err(e) = build_answer_window(app.handle()) {
                    eprintln!("[AETHER1] Could not reopen the Answer window: {e}");
                }
            }

            // Live telemetry push, replacing the Python backend's /ws/telemetry loop: an
            // event instead of a websocket message, but the same ~1s cadence and the same
            // payload shape (see Telemetry::to_wire_json / UsageSnapshot), so the frontend's
            // existing updateHardwareTelemetry/updateTokenTelemetry handle both paths as-is.
            //
            // It ticks only while a window is on screen. The panel this feeds lives in a
            // window; with every window minimised or closed to the tray there is nobody to
            // read a number a second, and taking it anyway was the largest thing AETHER1 did
            // while doing nothing -- a full pass over the machine, every second, forever, on
            // a laptop in a bag. Parked, the thread is off the scheduler entirely (see
            // llm::Pulse) until a window event or the HUD itself wakes it.
            {
                let app_handle = app.handle().clone();
                std::thread::spawn(move || {
                    let mut sampler = llm::Sampler::new();
                    // What the webview was last told, so `hud-visibility` is emitted on the
                    // change rather than on every tick. Starts as None: the first look
                    // always says something, and the avatar loop wants to be told once at
                    // startup rather than left guessing.
                    let mut announced: Option<bool> = None;
                    loop {
                        let pulse = app_handle.state::<Arc<llm::Pulse>>();
                        let visible = any_window_on_screen(&app_handle);
                        if announced != Some(visible) {
                            announced = Some(visible);
                            let _ = app_handle
                                .emit("hud-visibility", serde_json::json!({ "visible": visible }));
                        }
                        if !visible {
                            // Nothing to feed. The timeout is the safety net, not the
                            // mechanism: a window coming back calls wake() and this returns
                            // at once. See llm::Pulse for why the net is there at all.
                            pulse.park(HIDDEN_RECHECK);
                            continue;
                        }

                        let telemetry = sampler.sample();
                        let engine = app_handle.state::<LlmEngine>();
                        let payload = serde_json::json!({
                            "telemetry": telemetry.to_wire_json(),
                            "tokens": engine.usage_snapshot(),
                            "agent_name": engine.agent_name(),
                            // Step 19: usually null. It carries one line when a model the
                            // operator picked has been uninstalled, said once per model per
                            // session -- taken here rather than read, so collecting it is
                            // what clears it and two windows cannot both claim to have
                            // shown it.
                            "routing_notice": engine.take_routing_notice(),
                        });
                        let _ = app_handle.emit("telemetry-update", payload);
                        // Game Mode's "low usage" half. Read fresh every tick rather than
                        // cached, so switching Game Mode off is felt on the very next tick
                        // instead of waiting out a long sleep that was already in progress.
                        let game_mode = engine.db().get_setting_bool("game_mode", false);
                        let interval = if game_mode { 5000 } else { 1000 };
                        pulse.park(Duration::from_millis(interval));
                    }
                });
            }

            // The model server's own idle watch: see background_services. A minute's sleep
            // between looks, and each look is a flag and a clock -- this thread is not the
            // kind of background work this pass was about, but it is what lets the expensive
            // kind (a model held in memory for nobody) stop on its own.
            {
                let app_handle = app.handle().clone();
                std::thread::spawn(move || loop {
                    std::thread::sleep(background_services::IDLE_CHECK_INTERVAL);
                    let engine = app_handle.state::<LlmEngine>();
                    let managed = app_handle.state::<background_services::ManagedOllama>();
                    if background_services::stop_if_idle(&engine, &managed) {
                        println!(
                            "[AETHER1] The model server has been idle and was stopped. \
                             The next local turn will start it again."
                        );
                        let _ = app_handle.emit("local-server-asleep", serde_json::json!(true));
                    }
                });
            }

            // Step 13: crash capture. A companion that only knows what you type at it is
            // something you go to; one that notices your editor just died is a first
            // responder. The watcher is the only thing in AETHER1 that speaks without
            // being asked, which is why it is crashes only -- see watchers/crash.rs.
            {
                let app_handle = app.handle().clone();
                let amber = amber_icon(app.default_window_icon());
                let plain = owned_icon(app.default_window_icon());
                std::thread::spawn(move || {
                    let mut watch = watchers::crash::CrashWatch::new();
                    // Said once, at startup, rather than swallowed: a machine that cannot
                    // be watched should not look like a machine that never crashes.
                    if let watchers::crash::Availability::Unavailable(reason) = watch.availability()
                    {
                        println!("[AETHER1] crash capture is not available here. {reason}");
                        return;
                    }
                    loop {
                        std::thread::sleep(watchers::crash::POLL_INTERVAL);
                        let engine = app_handle.state::<LlmEngine>();
                        if !engine
                            .db()
                            .get_setting_bool(watchers::crash::ENABLED_SETTING, true)
                        {
                            continue;
                        }
                        #[cfg(target_os = "linux")]
                        webview::refresh_own_renderers();
                        let muted = watchers::crash::muted_programs(
                            engine
                                .db()
                                .get_setting(watchers::crash::MUTED_SETTING)
                                .ok()
                                .flatten(),
                        );
                        let expected = watchers::crash::expected_exit(
                            engine
                                .db()
                                .get_setting(watchers::crash::EXPECTED_EXIT_SETTING)
                                .ok()
                                .flatten(),
                        );
                        let Ok(news) = watch.poll(&muted, expected.as_ref()) else {
                            continue;
                        };
                        for crash in news {
                            // The webview's own renderer dying is a crash AETHER1 can do
                            // something about rather than merely report: remembered here,
                            // the next launch starts it on a rung that works.
                            #[cfg(target_os = "linux")]
                            let own_renderer =
                                webview::take_own_renderer_crash(crash.pid, &crash.program);
                            #[cfg(not(target_os = "linux"))]
                            let own_renderer = false;
                            if own_renderer {
                                webview::note_crash();
                            }
                            announce_crash(
                                &app_handle,
                                &crash,
                                amber.clone(),
                                plain.clone(),
                                own_renderer,
                            );
                        }
                    }
                });
            }

            // Step 48: the copies of AETHER1 that are not this one. Installing a second way
            // never removes the first, so an old binary keeps sitting on PATH with a fixed
            // bug still in it. Said once, at startup, and only when there is something to
            // say -- on the machine of someone who installed it once this thread finds
            // nothing and stays quiet forever.
            //
            // Detection only. Nothing is removed here: the prompt this raises is the ask,
            // and an uninstall that happened before anyone was asked cannot be taken back.
            {
                let app_handle = app.handle().clone();
                std::thread::spawn(move || {
                    // After the window and the tray, so a scan that runs long does not delay
                    // either, and after the operator has seen the app start.
                    std::thread::sleep(Duration::from_secs(5));
                    let engine = app_handle.state::<LlmEngine>();
                    if !engine.db().get_setting_bool(installs::NOTICE_SETTING, true) {
                        return;
                    }
                    let machine = installs::ThisMachine;
                    let found = installs::detect(&machine);
                    let running = machine.running_version();
                    let others = installs::others(&found, running.as_ref());
                    if others.is_empty() {
                        return;
                    }
                    let headline = match others.len() {
                        1 => "AETHER1 found another copy of itself installed".to_string(),
                        n => format!("AETHER1 found {n} other copies of itself installed"),
                    };
                    use tauri_plugin_notification::NotificationExt;
                    let _ = app_handle
                        .notification()
                        .builder()
                        .title(headline.clone())
                        .body("Open AETHER1 to remove them, or run `aether1 installs`.")
                        .show();
                    let _ = app_handle.emit(
                        "old-installs-detected",
                        serde_json::json!({
                            "headline": headline,
                            "installs": installs_payload(&others, running.as_ref()),
                        }),
                    );
                });
            }

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // The way out. app.exit(0) ends this process; it does not reap anything this
            // process started, so without this "Quit AETHER1" left the model server running
            // -- still holding its model in memory -- and, with --lan asked for, left a
            // server bound to the network with nothing behind it. Both are children AETHER1
            // spawned on its own behalf, and both die with it now.
            //
            // ExitRequested rather than Exit: it arrives while the app's managed state is
            // still readable, which is where the handles live.
            if let tauri::RunEvent::ExitRequested { .. } = event {
                // Aurora's browser is a child of this process, like Ollama, and goes with it.
                browser::COMPANION.stop();
                background_services::stop_managed_ollama(
                    &app_handle.state::<background_services::ManagedOllama>(),
                );
                if let Some(engine) = app_handle.try_state::<LlmEngine>() {
                    let _ = lan::stop(&engine, &app_handle.state::<lan::ManagedServer>());
                }
            }
        });
}

#[cfg(test)]
mod ipc_thread_tests {
    /// The freeze, pinned as a test.
    ///
    /// Tauri runs a synchronous `#[tauri::command]` **on the main thread** -- the same
    /// thread that draws the window and answers the operating system. Every command here
    /// was synchronous, and most of them block: ureq waits on a socket, rusqlite waits on
    /// a file, the speech engines wait on a subprocess or a WebSocket to Microsoft. So
    /// pressing a button that asks the model anything froze the HUD until the answer came
    /// back, and Windows put "(Not Responding)" in the title bar -- not a slow model, a
    /// blocked event loop.
    ///
    /// `#[tauri::command(async)]` on a synchronous function runs it on a thread pool
    /// instead (see tauri-macros: `ExecutionContext::Async` with no `asyncness` resolves
    /// to `sync_threadpool`), which is what every command that touches the network, the
    /// disk, the database or a subprocess needs.
    ///
    /// Reading our own source is a blunt instrument, but the alternative is a rule that
    /// lives only in somebody's memory -- and the cost of forgetting it is the whole app
    /// locking up, which is exactly the kind of thing that comes back.
    const SOURCE: &str = include_str!("main.rs");

    /// The commands that must stay on the main thread: they create, show or drag windows.
    /// None of them blocks on anything, so none of them can freeze the HUD.
    const MAIN_THREAD_ONLY: &[&str] = &[
        "toggle_sprite_window_rust",
        "toggle_face_window_rust",
        // Building, showing and closing a window is main-thread work on every platform
        // this runs on, which is why these two sit beside the sprite and the face rather
        // than being made async.
        "toggle_answer_window_rust",
        "answer_window_open_rust",
        "open_avatar_lab_rust",
        "open_panel_window_rust",
        // The Ask window's three, here for the same reason: each of them shows, hides or
        // focuses a window, which is main-thread work on every platform this runs on.
        // `ask_window_payload_rust` is deliberately *not* in this list -- it reads the
        // clipboard by running another program, so it is async and must stay that way.
        "ask_submit_rust",
        "ask_dismiss_rust",
        "ask_open_hud_rust",
        "set_window_always_on_top_rust",
        "show_main_window_rust",
        "start_window_drag_rust",
        "start_window_resize_rust",
        "minimize_window_rust",
        "toggle_maximize_window_rust",
        "window_is_maximized_rust",
        "close_window_rust",
    ];

    #[test]
    fn no_command_blocks_the_window() {
        let mut offenders = Vec::new();
        for (i, line) in SOURCE.lines().enumerate() {
            if line.trim() != "#[tauri::command]" {
                continue;
            }
            // The declaration is the next line that starts a function.
            let name = SOURCE
                .lines()
                .skip(i + 1)
                .find_map(|l| l.trim().strip_prefix("fn ").map(|rest| rest.trim_end()))
                .map(|rest| {
                    rest.split(['(', '<'])
                        .next()
                        .unwrap_or(rest)
                        .trim()
                        .to_string()
                })
                .unwrap_or_else(|| format!("the command on line {}", i + 1));
            if !MAIN_THREAD_ONLY.contains(&name.as_str()) {
                offenders.push(name);
            }
        }
        assert!(
            offenders.is_empty(),
            "these commands run on the main thread and will freeze the window if they \
             ever block -- use #[tauri::command(async)], or add them to MAIN_THREAD_ONLY \
             if they genuinely must run there: {offenders:?}",
        );
    }

    /// The allow-list only means anything while the names in it are real.
    #[test]
    fn the_main_thread_list_is_not_stale() {
        for name in MAIN_THREAD_ONLY {
            assert!(
                SOURCE.contains(&format!("fn {name}(")),
                "{name} is allowed on the main thread but no longer exists",
            );
        }
    }
}

#[cfg(test)]
mod update_branch_tests {
    use super::off_update_branch;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// A throwaway checkout with a remote-tracking `origin/main` and `origin/feature`, and
    /// no network: `update-ref` writes the remote-tracking refs directly, which is all
    /// `@{u}` needs to resolve.
    fn checkout(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "aether1_branch_{}_{name}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a temp directory");
        git(&root, &["init", "-q"]);
        git(&root, &["config", "user.email", "test@example.com"]);
        git(&root, &["config", "user.name", "test"]);
        // A remote has to exist for `--set-upstream-to` to accept `origin/...` as a
        // branch, and for `@{u}` to resolve at all. It points at this same directory and
        // is never fetched from: the remote-tracking refs below are written by hand, so
        // nothing here touches a network.
        git(&root, &["remote", "add", "origin", "."]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "root"]);
        git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(
            &root,
            &["update-ref", "refs/remotes/origin/feature", "HEAD"],
        );
        root
    }

    fn git(root: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// The branch the update check compares against is not a problem to report.
    #[test]
    fn a_checkout_tracking_main_has_nothing_to_report() {
        let root = checkout("on_main");
        git(&root, &["checkout", "-q", "-B", "main"]);
        git(&root, &["branch", "--set-upstream-to=origin/main", "main"]);
        assert_eq!(off_update_branch(&root), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The loop, pinned: on a feature branch the pull is a no-op, the rebuild is identical
    /// and the same update is offered again, so the attempt is refused with the reason
    /// instead -- naming the branch, what it tracks, and the one command that fixes it.
    #[test]
    fn a_checkout_on_another_branch_is_told_why_it_cannot_update() {
        let root = checkout("on_feature");
        git(&root, &["checkout", "-q", "-B", "feature"]);
        git(
            &root,
            &["branch", "--set-upstream-to=origin/feature", "feature"],
        );
        let why = off_update_branch(&root).expect("a branch that does not track main");
        assert!(why.contains("feature"), "the branch must be named: {why}");
        assert!(
            why.contains("origin/feature"),
            "what it tracks must be named: {why}"
        );
        assert!(
            why.contains("git checkout main"),
            "the fix must be spelled out: {why}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A branch genuinely called `release/main` tracks `main` in neither sense, and the
    /// last path segment is the easy way to get that wrong.
    #[test]
    fn a_branch_whose_name_merely_ends_in_main_is_not_main() {
        let root = checkout("ends_in_main");
        git(
            &root,
            &["update-ref", "refs/remotes/origin/release/main", "HEAD"],
        );
        git(&root, &["checkout", "-q", "-B", "release/main"]);
        git(
            &root,
            &[
                "branch",
                "--set-upstream-to=origin/release/main",
                "release/main",
            ],
        );
        assert!(
            off_update_branch(&root).is_some(),
            "`release/main` is not `main`"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// No upstream is a different complaint, already made in `perform_update_core` with a
    /// different fix. Answering it from here too would put the vaguer of the two sentences
    /// in front of the operator.
    #[test]
    fn a_branch_with_no_upstream_is_left_to_the_caller_that_already_explains_it() {
        let root = checkout("no_upstream");
        git(&root, &["checkout", "-q", "-B", "solo"]);
        assert_eq!(off_update_branch(&root), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}

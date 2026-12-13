// A model earmarked for a job, and one place to read which.
//
// Trident, 2026-12-09: *"Models earmarked for tasks is what I was going towards here."*
//
// The machinery for that is already shipped four times over, which is the problem. There is
// a model for describing an attachment (`eyes.rs`), one for transcription (`stt_model_path`),
// a voice for speaking, and one for the Auto router's judgment -- four settings, in three
// different panes, each read with its own `get_setting_string` at its own call site. Nothing
// anywhere can answer "which model does this machine use for which job", and an operator
// cannot either without opening all three panes.
//
// A fifth mechanism is nearly this: `routing.rs` stores a model per **persona**, and says in
// its own header that the speciality is the key rather than the request. Correct, and one key
// away from what he asked for -- he wants the key to be the **task**.
//
// **What this module does and deliberately does not do.** It is the one place that answers
// "what is earmarked for this job", for every job. It is *not* a second place that stores an
// answer somebody else already stores. Each job's value stays in exactly one setting, and
// this module's own `task_models` row holds only the jobs that had no setting at all.
//
// Two of the four shipped seats turned out to have **no control anywhere in the app**:
// `vision_eyes_model` and `auto_router_judge` appear nowhere in `frontend/`, so until now
// they were reachable only by writing the settings API by hand. So the split is by whether a
// job has an owner already, not by whether it is old:
//
//   * **Transcription and the voice are read through and named.** Both belong with Voice &
//     Sound -- transcription wants a model file that exists on disk, and the voice is a
//     *voice* rather than a model id, held in one of two settings depending on the engine. A
//     second writer for either would be the "two things deciding one question" that `auto.rs`
//     and `routing.rs` each warn about in their own headers.
//   * **The eyes and the judge are written here**, into the settings they already use, which
//     makes this their first control rather than a copy of one.
//   * **The five jobs that had nothing** -- reading code, writing code, reviewing, planning,
//     summarising -- live in `task_models`, waiting for something to dispatch on them.
//
// **Empty means "whatever the turn is already on", not "nothing".** That is what the shipped
// seats already do: an unset `vision_eyes_model` does not disable looking at images, it lets
// `probe_order` choose. A seat is a preference and the call site still decides whether it is
// reachable -- which is also why a pick written here is not validated against what is
// installed: an unreachable preference already falls back to the behaviour that shipped.

use std::collections::HashMap;

use super::MemoryDb;

/// The operator's picks for the jobs this module owns, as `{"review": "qwen2.5-coder:14b"}`.
/// One row with a map inside, the same shape and for the same reason as `persona_models`:
/// nine nearly identical settings keys is a settings table nobody can read.
pub const SETTING: &str = "task_models";

/// A job a model can be earmarked for.
///
/// Nine, and the list is closed on purpose. A free-text kind would make the seat table a
/// place to invent names, and the point of a kind is that something else can dispatch on it
/// -- a task whose kind is `review` can be handed to the review model without anybody
/// writing a mapping first.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Transcribe,
    Speak,
    DescribeImage,
    Judge,
    ReadCode,
    WriteCode,
    Review,
    Plan,
    Summarise,
}

impl Kind {
    /// Every job, in the order a listing should show them: the four that already run first,
    /// then the five that are waiting for something to dispatch on them.
    pub fn all() -> [Kind; 9] {
        [
            Kind::Transcribe,
            Kind::Speak,
            Kind::DescribeImage,
            Kind::Judge,
            Kind::ReadCode,
            Kind::WriteCode,
            Kind::Review,
            Kind::Plan,
            Kind::Summarise,
        ]
    }

    /// The jobs a piece of work in AETHER CODE can be, in the order a picker should offer
    /// them.
    ///
    /// Step B of the seat design: a task gets one of these as its kind, and the kind picks
    /// the model. The other four are not offered, because none of them is a piece of coding
    /// work -- a task is never "transcribing speech", and a task marked "judging where a
    /// question goes" would hand the coding model's job to the router's classifier.
    pub fn work() -> [Kind; 5] {
        [
            Kind::ReadCode,
            Kind::WriteCode,
            Kind::Review,
            Kind::Plan,
            Kind::Summarise,
        ]
    }

    /// Whether a task may have this as its kind. See `work`.
    pub fn is_work(self) -> bool {
        Kind::work().contains(&self)
    }

    /// The stable key. Hyphenated and lowercase, because it is stored and sent over HTTP.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Transcribe => "transcribe",
            Kind::Speak => "speak",
            Kind::DescribeImage => "describe-image",
            Kind::Judge => "judge",
            Kind::ReadCode => "read-code",
            Kind::WriteCode => "write-code",
            Kind::Review => "review",
            Kind::Plan => "plan",
            Kind::Summarise => "summarise",
        }
    }

    pub fn from_key(key: &str) -> Option<Kind> {
        let key = key.trim().to_ascii_lowercase();
        Kind::all().into_iter().find(|kind| kind.key() == key)
    }

    /// What to call it on screen. A verb, because a job is something done rather than a
    /// category of model.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Transcribe => "Transcribing speech",
            Kind::Speak => "Speaking",
            Kind::DescribeImage => "Looking at an image",
            Kind::Judge => "Judging where a question goes",
            Kind::ReadCode => "Reading code",
            Kind::WriteCode => "Writing code",
            Kind::Review => "Reviewing a change",
            Kind::Plan => "Planning a piece of work",
            Kind::Summarise => "Summarising",
        }
    }

    /// The settings key holding this job's value, where it is not this module's own row.
    ///
    /// This is about *where the value lives*, not about who may write it -- the eyes and the
    /// judge keep their own keys, because their call sites read them, and are still written
    /// from here. See `settable_here`.
    ///
    /// `Speak` names `tts_engine` because which of the two voice settings holds the answer
    /// depends on it; `earmarked` is what resolves that.
    pub fn home(self) -> Option<&'static str> {
        match self {
            Kind::Transcribe => Some("stt_model_path"),
            Kind::Speak => Some("tts_engine"),
            Kind::DescribeImage => Some(crate::llm::eyes::EYES_SETTING),
            Kind::Judge => Some(crate::llm::auto::JUDGE_SETTING),
            _ => None,
        }
    }

    /// Whether this module may write the pick.
    ///
    /// False for the two that already have a control of their own in Voice & Sound. True for
    /// everything else, including the eyes and the judge -- which had no control anywhere, so
    /// writing them here adds a writer rather than a second one.
    pub fn settable_here(self) -> bool {
        !matches!(self, Kind::Transcribe | Kind::Speak)
    }

    /// One sentence for the listing, saying what the seat does when it is empty. Every one of
    /// these is the behaviour that already ships; none of it is new here.
    pub fn note(self) -> &'static str {
        match self {
            Kind::Transcribe => "Set under Voice & Sound. Empty uses the bundled Whisper model.",
            Kind::Speak => "Set under Voice & Sound, with the engine it belongs to.",
            Kind::DescribeImage => "Empty prefers a model the server already holds.",
            Kind::Judge => "Empty uses the smallest model installed.",
            Kind::ReadCode | Kind::WriteCode | Kind::Review | Kind::Plan | Kind::Summarise => {
                "Empty uses the model the turn is already on."
            }
        }
    }
}

/// One row of the listing: what the job is, what it runs on, and who decides.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct Seat {
    pub kind: &'static str,
    pub label: &'static str,
    /// What is earmarked. Empty is a real answer -- see the module header.
    pub model: String,
    /// The settings key that holds it, so the listing can say where to change it.
    pub setting: &'static str,
    /// Whether this is where the pick is made. False means it has a control of its own and
    /// `set` will refuse it, naming where to go.
    pub owned: bool,
    pub note: &'static str,
    /// Whether a task in AETHER CODE can be this kind of work, so the panel's kind picker is
    /// drawn from this listing rather than from a list of its own -- see `Kind::work`.
    pub work: bool,
}

/// The picks this module owns, as stored.
pub fn picks(db: &MemoryDb) -> HashMap<String, String> {
    db.get_setting(SETTING)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value::<HashMap<String, String>>(value).ok())
        .unwrap_or_default()
        .into_iter()
        // A hand-edited row is a text blob like any other setting, so a key that is not a
        // job is dropped rather than carried about. Same instinct as `code_tasks::valid_id`.
        .filter(|(key, _)| Kind::from_key(key).is_some())
        .collect()
}

/// What is earmarked for this job, wherever the answer lives.
///
/// The one function a call site needs. For the four shipped jobs it returns exactly what that
/// call site used to read for itself, so nothing about their behaviour changes by being asked
/// through here.
pub fn earmarked(db: &MemoryDb, kind: Kind) -> String {
    match kind {
        // The voice depends on the engine: the OS engine speaks with a system voice, a local
        // engine with one it downloaded. Reading the wrong one would report a voice the
        // machine is not using.
        Kind::Speak => {
            if db.get_setting_string("tts_engine", "os") == "os" {
                db.get_setting_string("tts_system_voice", "")
            } else {
                db.get_setting_string("tts_local_voice", "")
            }
        }
        _ => match kind.home() {
            Some(setting) => db.get_setting_string(setting, ""),
            None => picks(db).get(kind.key()).cloned().unwrap_or_default(),
        },
    }
}

/// Records a pick, or clears it when `model` is None.
///
/// Refuses a job whose pick is made elsewhere, and says where -- an error an operator can act
/// on is better than a stored value that nothing reads.
pub fn set(db: &MemoryDb, kind: Kind, model: Option<&str>) -> Result<(), String> {
    if !kind.settable_here() {
        return Err(format!(
            "{} is chosen where it is used, not here -- {}",
            kind.label().to_lowercase(),
            kind.note()
        ));
    }
    let model = model.map(str::trim).filter(|model| !model.is_empty());

    // A job whose value lives in somebody else's setting is written there, so the call site
    // that reads it needs to know nothing about this module. Clearing stores an empty string
    // because that is what those two call sites already treat as "no pick".
    if let Some(setting) = kind.home() {
        return db
            .set_setting(setting, &serde_json::json!(model.unwrap_or_default()))
            .map_err(|e| format!("could not store the pick: {e}"));
    }

    let mut all = picks(db);
    match model {
        // Clearing drops the key rather than storing an empty string, the same distinction
        // `routing::set_choice` draws: "no pick" and "picked nothing" are different
        // intentions, and only one of them should show in the stored row.
        Some(model) => {
            all.insert(kind.key().to_string(), model.to_string());
        }
        None => {
            all.remove(kind.key());
        }
    }
    db.set_setting(
        SETTING,
        &serde_json::to_value(&all).map_err(|e| format!("could not store the pick: {e}"))?,
    )
    .map_err(|e| format!("could not store the pick: {e}"))
}

/// Every job and what it runs on, for one pane that answers the question.
pub fn listing(db: &MemoryDb) -> Vec<Seat> {
    Kind::all()
        .into_iter()
        .map(|kind| Seat {
            kind: kind.key(),
            label: kind.label(),
            model: earmarked(db, kind),
            setting: kind.home().unwrap_or(SETTING),
            owned: kind.settable_here(),
            note: kind.note(),
            work: kind.is_work(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::MemoryDb;

    /// A real temp file per test, not ":memory:" -- the warning on `MemoryDb::open` says why.
    fn db() -> MemoryDb {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("aether1_seats_{}_{n}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(path).expect("temp db should open")
    }

    /// The four jobs that already run are read through, not copied. The test that matters:
    /// writing the setting they already use is what changes the answer.
    #[test]
    fn a_job_with_a_home_is_read_from_that_home() {
        let db = db();
        assert_eq!(earmarked(&db, Kind::DescribeImage), "");

        db.set_setting(
            crate::llm::eyes::EYES_SETTING,
            &serde_json::json!("llava:13b"),
        )
        .unwrap();
        db.set_setting(
            crate::llm::auto::JUDGE_SETTING,
            &serde_json::json!("llama3.2:3b"),
        )
        .unwrap();
        db.set_setting("stt_model_path", &serde_json::json!("/models/small.bin"))
            .unwrap();

        assert_eq!(earmarked(&db, Kind::DescribeImage), "llava:13b");
        assert_eq!(earmarked(&db, Kind::Judge), "llama3.2:3b");
        assert_eq!(earmarked(&db, Kind::Transcribe), "/models/small.bin");
    }

    /// The voice follows the engine, because the two settings are not interchangeable.
    #[test]
    fn the_voice_read_is_the_one_the_engine_uses() {
        let db = db();
        db.set_setting("tts_system_voice", &serde_json::json!("Daniel"))
            .unwrap();
        db.set_setting("tts_local_voice", &serde_json::json!("en_GB-alba"))
            .unwrap();

        assert_eq!(earmarked(&db, Kind::Speak), "Daniel", "the OS engine ships");
        db.set_setting("tts_engine", &serde_json::json!("local"))
            .unwrap();
        assert_eq!(earmarked(&db, Kind::Speak), "en_GB-alba");
    }

    /// A job this module owns round-trips, and clearing is not the same as storing nothing.
    #[test]
    fn a_job_without_a_home_is_stored_here_and_can_be_cleared() {
        let db = db();
        set(&db, Kind::Review, Some("  qwen2.5-coder:14b  ")).unwrap();
        assert_eq!(earmarked(&db, Kind::Review), "qwen2.5-coder:14b");
        assert_eq!(picks(&db).len(), 1, "one key, and it is the job's");

        set(&db, Kind::Review, None).unwrap();
        assert_eq!(earmarked(&db, Kind::Review), "");
        assert!(
            picks(&db).is_empty(),
            "cleared, not left as an empty string"
        );

        set(&db, Kind::Plan, Some("   ")).unwrap();
        assert!(picks(&db).is_empty(), "whitespace is not a pick");
    }

    /// Two places deciding one question is the thing this module exists to avoid, so the two
    /// jobs that have a control of their own are refused with the place named.
    #[test]
    fn a_job_with_a_control_of_its_own_cannot_be_set_here() {
        let db = db();
        for kind in [Kind::Transcribe, Kind::Speak] {
            let refused = set(&db, kind, Some("something:7b"))
                .expect_err(&format!("{} is not ours to set", kind.key()));
            assert!(
                refused.contains("not here") && refused.contains("Voice"),
                "{} says where instead, got: {refused}",
                kind.key()
            );
        }
        assert!(
            picks(&db).is_empty(),
            "and nothing was written on the way to refusing"
        );
    }

    /// The eyes and the judge had no control anywhere in the app, so they are written here --
    /// into the settings their own call sites read, not into a copy.
    #[test]
    fn the_eyes_and_the_judge_are_written_into_the_settings_they_already_use() {
        let db = db();
        set(&db, Kind::DescribeImage, Some("  llava:13b  ")).unwrap();
        set(&db, Kind::Judge, Some("llama3.2:3b")).unwrap();

        assert_eq!(
            db.get_setting_string(crate::llm::eyes::EYES_SETTING, ""),
            "llava:13b",
            "eyes.rs reads this key, so this is the key that was written"
        );
        assert_eq!(
            db.get_setting_string(crate::llm::auto::JUDGE_SETTING, ""),
            "llama3.2:3b"
        );
        assert!(
            picks(&db).is_empty(),
            "and nothing was duplicated into this module's own row"
        );

        set(&db, Kind::Judge, None).unwrap();
        assert_eq!(earmarked(&db, Kind::Judge), "", "cleared where it lives");
    }

    /// A settings row is a text blob an operator can edit, so a key that is not a job is
    /// dropped rather than listed.
    #[test]
    fn a_hand_edited_row_cannot_invent_a_job() {
        let db = db();
        db.set_setting(
            SETTING,
            &serde_json::json!({"review": "qwen2.5-coder:14b", "deploy": "something:7b"}),
        )
        .unwrap();
        let picks = picks(&db);
        assert_eq!(picks.len(), 1);
        assert_eq!(
            picks.get("review").map(String::as_str),
            Some("qwen2.5-coder:14b")
        );
    }

    /// The whole point: one listing that answers the question for every job, naming where
    /// each is set.
    #[test]
    fn the_listing_covers_every_job_and_says_who_decides() {
        let db = db();
        db.set_setting(
            crate::llm::eyes::EYES_SETTING,
            &serde_json::json!("llava:13b"),
        )
        .unwrap();
        set(&db, Kind::WriteCode, Some("qwen2.5-coder:14b")).unwrap();

        let rows = listing(&db);
        assert_eq!(rows.len(), Kind::all().len());

        let eyes = rows.iter().find(|r| r.kind == "describe-image").unwrap();
        assert_eq!(eyes.model, "llava:13b");
        assert_eq!(
            eyes.setting, "vision_eyes_model",
            "the listing names where the value lives"
        );
        assert!(eyes.owned, "and this is the only place it can be set");

        let voice = rows.iter().find(|r| r.kind == "speak").unwrap();
        assert!(!voice.owned, "the voice belongs with Voice & Sound");

        let writing = rows.iter().find(|r| r.kind == "write-code").unwrap();
        assert_eq!(writing.model, "qwen2.5-coder:14b");
        assert_eq!(writing.setting, SETTING);
        assert!(writing.owned);

        assert_eq!(
            rows.iter().filter(|r| r.owned).count(),
            7,
            "every job but transcription and the voice is set here"
        );
    }

    /// A task can be the five pieces of coding work and nothing else, and the listing says
    /// which those are so the panel need not keep its own copy.
    #[test]
    fn only_the_coding_jobs_can_be_a_task_kind() {
        let work: Vec<&str> = Kind::work().iter().map(|kind| kind.key()).collect();
        assert_eq!(
            work,
            ["read-code", "write-code", "review", "plan", "summarise"]
        );
        for kind in [
            Kind::Transcribe,
            Kind::Speak,
            Kind::DescribeImage,
            Kind::Judge,
        ] {
            assert!(
                !kind.is_work(),
                "{} is not a piece of coding work",
                kind.key()
            );
        }
        let db = db();
        let marked: Vec<&str> = listing(&db)
            .into_iter()
            .filter(|seat| seat.work)
            .map(|seat| seat.kind)
            .collect();
        assert_eq!(marked, work);
    }

    /// Keys are stable, because they are stored and sent over HTTP.
    #[test]
    fn a_key_survives_a_round_trip() {
        for kind in Kind::all() {
            assert_eq!(Kind::from_key(kind.key()), Some(kind));
            assert_eq!(Kind::from_key(&kind.key().to_uppercase()), Some(kind));
        }
        assert_eq!(Kind::from_key("deploy"), None);
        assert_eq!(Kind::from_key(""), None);
    }
}

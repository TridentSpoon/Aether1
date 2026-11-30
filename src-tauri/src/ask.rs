// The Ask window: what you copied, a verb, and an answer -- without opening the app.
//
// This is the half of a round trip whose other half has been here since #302. The Answer
// window takes a settled reply out of the HUD and can type it into somebody else's text
// box; nothing took a question *in*. So the shortest path from "I have selected a
// paragraph" to "AURORA1 has told me what it says" ran: find the HUD, raise it, click the
// box, paste, type, read. Six steps for one question, which is how a companion that is
// always running ends up being opened twice a day.
//
// Trident, 2026-11-25, on the XDA piece that names the global-hotkey popup as the first of
// the four things that make a local model feel like Claude. The chord already existed --
// hotkey.rs has had it since the beginning -- but it summons the whole 1400x900 HUD, and
// nothing read the clipboard, so the two things the article actually describes were the
// two things missing.
//
// Three decisions worth not undoing:
//
//   1. **This window decides nothing.** Like the Answer window and the face, it is a
//      mirror: it collects a question and hands it to the HUD, which runs it exactly as if
//      it had been typed into the chat box. Everything a turn does -- memory priming, the
//      tool loop, the approval cards, journalling to `daily/`, publishing to the Answer
//      window -- therefore happens once, in the one place that already does it. An Ask
//      window with its own copy of the turn would be a second companion that forgets
//      things.
//   2. **The verbs come from the persona catalogue, not from a list in here.** The article
//      praises Cherry Studio for three fixed buttons: summarize, translate, explain.
//      AETHER1 already has fourteen specialities, each with a directive, a tool field, a
//      model and a voice, so the row is built from `Persona` and every verb carries the
//      speciality behind it. Adding a persona adds a verb; rewording a speciality rewords
//      the tooltip. The only thing stated here is which persona a verb *means*, which is a
//      judgement nobody else can make for us.
//   3. **Picking a verb switches persona, and says so.** A popup that quietly changed who
//      you are talking to would be the worst kind of side effect, so the switch goes
//      through the same settings the whole program reads and the HUD narrates it in the
//      chat the way a flow hand-off does. The avatar and the voice follow, because they
//      resolve from the persona at the moment they are used.

use serde_json::{json, Value};

use crate::llm::{MemoryDb, Persona};

/// The window's label, and the event the chord fires at it.
pub const WINDOW_LABEL: &str = "ask";

/// The event carrying a submitted question to the HUD.
///
/// Broadcast, for the reason `hotkey::HANDOFF_EVENT` is: the HUD is the page that runs a
/// turn whether or not it is the window on screen, and exactly one page listens.
pub const SUBMITTED_EVENT: &str = "ask-submitted";

/// The setting holding the chord that summons this window.
pub const HOTKEY_SETTING: &str = "hotkey_ask";

/// Super and Shift to sit beside the HUD toggle and the hand-off, and E because this is
/// the entry box -- and because `Super+Shift+E` is not a default binding in GNOME, KDE,
/// Hyprland or Windows. `Win+Shift+S` was the other candidate and is Windows' own screen
/// clipping, which is exactly the kind of collision that makes a chord feel broken.
pub const DEFAULT_HOTKEY: &str = "Super+Shift+E";

/// Whether the Ask window's chord is registered. On, unlike the hand-off's.
///
/// The hand-off is off until asked for because it types into applications that are not this
/// one. This only reads a clipboard into a window the operator summoned themselves, which
/// is not a thing to opt into -- and a quick-ask nobody has switched on is a quick-ask
/// nobody uses. Clearing the chord in Settings turns it off, the same way the HUD toggle's
/// does.
pub const ENABLED_SETTING: &str = "ask_window_enabled";

pub fn enabled(db: &MemoryDb) -> bool {
    db.get_setting_bool(ENABLED_SETTING, true)
}

/// The chord as configured, or None when the operator has cleared it or turned it off.
pub fn chord(db: &MemoryDb) -> Option<String> {
    if !enabled(db) {
        return None;
    }
    let chord = db.get_setting_string(HOTKEY_SETTING, DEFAULT_HOTKEY);
    let chord = chord.trim();
    (!chord.is_empty()).then(|| chord.to_string())
}

/// One button in the verb row.
pub struct Verb {
    /// What the button says. An imperative, because it completes the sentence "…this".
    pub label: &'static str,
    /// The persona that answers when it is pressed.
    pub persona: Persona,
    /// The sentence put in front of what was copied. Short on purpose: the persona's own
    /// directive is already doing the work, and a second paragraph of instruction in front
    /// of it is two voices telling a small model different things.
    pub instruction: &'static str,
}

/// The verb row, in the order it is shown.
///
/// Which persona a verb means is the only judgement here; everything the operator reads --
/// the speciality under the button, the field it may touch -- comes off the persona itself.
/// Five, because a row of fourteen is a menu and the point of this window is that it is
/// faster than a menu. The rest of the cast is one keystroke away in the HUD.
pub const VERBS: &[Verb] = &[
    Verb {
        label: "Explain",
        persona: Persona::ArxLyksaum,
        instruction: "Explain this, plainly:",
    },
    Verb {
        label: "Summarise",
        persona: Persona::ArxLimes,
        instruction: "Pull out what matters in this:",
    },
    Verb {
        label: "Check",
        persona: Persona::ArxLexico,
        instruction: "Check this, and say how far the source goes:",
    },
    Verb {
        label: "Fix",
        persona: Persona::ArxLkemi,
        instruction: "Fix this, and say what was wrong:",
    },
    Verb {
        label: "Ask",
        // The one verb with no persona of its own: it asks whoever is already answering,
        // which is what an operator who has chosen a persona in Settings expects a plain
        // question to do. `Persona::Custom` would be a wrong answer here, so this is
        // resolved at render time -- see `catalogue`.
        persona: Persona::Default,
        instruction: "",
    },
];

/// The label of the verb that means "whoever is already answering".
const CURRENT_VERB: &str = "Ask";

/// The verbs, with the persona behind each one, for the window to draw.
///
/// `Ask` is rewritten here to name the persona currently selected, so the window can say who
/// is going to answer rather than implying a switch that will not happen.
pub fn catalogue(db: &MemoryDb) -> Value {
    let current = Persona::from_key(&db.get_setting_string("persona_type", "default"));
    Value::Array(
        VERBS
            .iter()
            .map(|verb| {
                let persona = if verb.label == CURRENT_VERB {
                    current.clone()
                } else {
                    verb.persona.clone()
                };
                json!({
                    "label": verb.label,
                    "persona": persona.key(),
                    "short_name": persona.short_name(),
                    "speciality": persona.speciality(),
                    "field": persona.domain().field(),
                    // True when pressing it changes who answers. The window puts the
                    // persona's name on the button only in that case, because telling
                    // somebody they are about to switch to the persona they are already
                    // using is noise.
                    "switches": persona != current,
                    // The one verb that means "whoever is already answering". Separate
                    // from `switches`, which it is easy to mistake it for: once the
                    // operator is in Teaching & Docs, *Explain* stops being a switch too,
                    // and if the two were one flag the window would have two defaults and
                    // Enter would send whichever was drawn first.
                    "plain": verb.label == CURRENT_VERB,
                })
            })
            .collect(),
    )
}

/// The question one press produces: the verb's sentence, then what was in the box.
///
/// Kept apart from the window so it can be checked without one. An empty instruction (the
/// `Ask` verb) must not leave a leading blank line in front of the operator's own words,
/// and a verb pressed with an empty box must not send a bare instruction with nothing after
/// it -- both of those are a turn spent on nothing.
pub fn question(instruction: &str, body: &str) -> Option<String> {
    let instruction = instruction.trim();
    let body = body.trim();
    if body.is_empty() {
        return None;
    }
    if instruction.is_empty() {
        return Some(body.to_string());
    }
    Some(format!("{instruction}\n\n{body}"))
}

/// Who answers a verb, by label.
///
/// `Ask` resolves to whoever is already answering, which is why this needs the settings
/// table: the window was drawn with that persona's name on the button, and the command has
/// to agree with the button that was pressed.
pub fn persona_for(db: &MemoryDb, label: &str) -> Option<Persona> {
    let verb = VERBS.iter().find(|verb| verb.label == label)?;
    if verb.label == CURRENT_VERB {
        return Some(Persona::from_key(
            &db.get_setting_string("persona_type", "default"),
        ));
    }
    Some(verb.persona.clone())
}

/// The instruction belonging to a verb's label, for the command the window calls.
///
/// By label rather than by index: a window holding an index into a table it was sent
/// earlier is a window that sends the wrong verb the first time the table changes under it.
pub fn instruction_for(label: &str) -> Option<&'static str> {
    VERBS
        .iter()
        .find(|verb| verb.label == label)
        .map(|verb| verb.instruction)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> MemoryDb {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("aether1_ask_{}_{n}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        MemoryDb::open(path).expect("temp db should open")
    }

    #[test]
    fn a_verb_and_a_body_become_one_question() {
        assert_eq!(
            question("Explain this, plainly:", "  fn main() {}  "),
            Some("Explain this, plainly:\n\nfn main() {}".to_string())
        );
    }

    #[test]
    fn the_plain_ask_sends_the_words_alone() {
        assert_eq!(
            question("", "what is a borrow checker"),
            Some("what is a borrow checker".to_string())
        );
    }

    /// A verb pressed over an empty box must not spend a turn asking the model to explain
    /// nothing.
    #[test]
    fn an_empty_box_is_not_a_question() {
        assert_eq!(question("Explain this, plainly:", "   \n "), None);
        assert_eq!(question("", ""), None);
    }

    /// The window sends a label back, so every label it was given has to resolve. This is
    /// what keeps the two ends of that from drifting.
    #[test]
    fn every_verb_shown_can_be_sent_back() {
        for verb in VERBS {
            assert_eq!(
                instruction_for(verb.label),
                Some(verb.instruction),
                "{} is drawn but cannot be resolved",
                verb.label
            );
        }
        assert_eq!(instruction_for("Translate"), None);
    }

    /// The point of the row: what the operator reads under each button is the persona's
    /// own speciality, not a sentence written in this file.
    #[test]
    fn each_verb_carries_its_personas_own_words() {
        let db = db();
        let rows = catalogue(&db);
        let rows = rows.as_array().expect("array");
        assert_eq!(rows.len(), VERBS.len());
        let explain = &rows[0];
        assert_eq!(explain["label"], "Explain");
        assert_eq!(explain["persona"], Persona::ArxLyksaum.key());
        assert_eq!(explain["speciality"], Persona::ArxLyksaum.speciality());
        assert_eq!(explain["field"], Persona::ArxLyksaum.domain().field());
    }

    /// "Ask" means whoever is already answering, and must never claim to be a switch.
    #[test]
    fn the_plain_ask_follows_the_chosen_persona() {
        let db = db();
        db.set_setting("persona_type", &json!(Persona::ArxLogos.key()))
            .unwrap();
        let rows = catalogue(&db);
        let rows = rows.as_array().expect("array");
        let ask = rows.iter().find(|r| r["label"] == CURRENT_VERB).unwrap();
        assert_eq!(ask["persona"], Persona::ArxLogos.key());
        assert_eq!(ask["switches"], json!(false));

        // And a verb that is a different persona says that it is one.
        let explain = rows.iter().find(|r| r["label"] == "Explain").unwrap();
        assert_eq!(explain["switches"], json!(true));
    }

    /// On a machine where the operator is already in the verb's own speciality, pressing it
    /// is not a switch either -- the button must not offer to move somewhere it already is.
    #[test]
    fn a_verb_for_the_current_persona_is_not_a_switch() {
        let db = db();
        db.set_setting("persona_type", &json!(Persona::ArxLkemi.key()))
            .unwrap();
        let rows = catalogue(&db);
        let fix = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["label"] == "Fix")
            .unwrap()
            .clone();
        assert_eq!(fix["switches"], json!(false));
    }

    /// Exactly one verb is the plain one, whichever persona the operator is in. The window
    /// styles that one as the keyboard default and sends Enter to it, so two of them --
    /// which is what keying off `switches` gave, once the operator was already in a verb's
    /// own speciality -- means Enter sends whichever happened to be drawn first.
    #[test]
    fn exactly_one_verb_is_the_plain_one_whoever_is_answering() {
        for persona in [Persona::Default, Persona::ArxLkemi, Persona::ArxLyksaum] {
            let db = db();
            db.set_setting("persona_type", &json!(persona.key()))
                .unwrap();
            let rows = catalogue(&db);
            let plain: Vec<_> = rows
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["plain"] == json!(true))
                .collect();
            assert_eq!(plain.len(), 1, "in {persona:?}: {plain:?}");
            assert_eq!(plain[0]["label"], CURRENT_VERB);
            assert_eq!(plain[0]["persona"], persona.key());
        }
    }

    #[test]
    fn the_chord_is_on_until_it_is_cleared() {
        let db = db();
        assert_eq!(chord(&db), Some(DEFAULT_HOTKEY.to_string()));

        db.set_setting(HOTKEY_SETTING, &json!("Super+Shift+K"))
            .unwrap();
        assert_eq!(chord(&db), Some("Super+Shift+K".to_string()));

        // An empty chord is how it is turned off, the same as the HUD toggle's.
        db.set_setting(HOTKEY_SETTING, &json!("   ")).unwrap();
        assert_eq!(chord(&db), None);
    }

    #[test]
    fn switching_the_window_off_takes_the_chord_with_it() {
        let db = db();
        db.set_setting(ENABLED_SETTING, &json!(false)).unwrap();
        assert_eq!(chord(&db), None);
    }
}

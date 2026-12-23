//! Which mode a turn was taken in, written on the turn itself.
//!
//! Trident's design for the shared workspace, 2026-12-18: one piece of work that Chat, Code
//! and Terminal all open, and **one transcript per piece of work, each turn tagged with its
//! mode**. This is that tag.
//!
//! **Why `messages.metadata` and not a column or a table.** The column has been in the
//! schema since the Python engine (`llm::db`, `CREATE TABLE messages`) and nothing has ever
//! written to it. A piece of work's transcript is already one session's rows; what a shared
//! transcript adds over that is a single fact per row -- which mode the operator was in when
//! they said it -- and a fact per row that nothing joins on is what a spare text column is
//! for. No migration, and a database taken back to an older build still shows every turn
//! exactly where it was, tag ignored.
//!
//! **Why a mode is read leniently and never assumed.** The tag is read back from a text
//! column, and `None` -- a row written before this existed, a blob that will not parse, a
//! word a later build writes that this one does not know -- means *not said*, not "Chat".
//! Guessing the other way would put a Chat mark beside every turn in every transcript
//! written before today, which is a confident label on something nobody recorded.

use serde_json::Value;

/// The mode a turn was taken in. Two, because two surfaces type into a piece of work: the
/// companion's Chat and AETHER CODE. Terminal is a mode on the strip and is not here --
/// nothing answers in it, so it has no turns to tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Chat,
    Code,
}

impl Mode {
    /// What is stored. Lower case, like every other key in a settings row.
    pub fn key(self) -> &'static str {
        match self {
            Mode::Chat => "chat",
            Mode::Code => "code",
        }
    }

    pub fn from_key(key: &str) -> Option<Mode> {
        match key {
            "chat" => Some(Mode::Chat),
            "code" => Some(Mode::Code),
            _ => None,
        }
    }

    /// The blob stored in `messages.metadata` for a turn taken in this mode.
    ///
    /// An object rather than the bare word, because the column is the one spare field on a
    /// message and a later build will want to put a second fact in it. A bare `"chat"`
    /// would have to be migrated to do that; an object with one key does not.
    pub fn tag(self) -> String {
        format!("{{\"mode\":\"{}\"}}", self.key())
    }
}

/// The mode a key names, for a reader holding the key rather than the stored blob --
/// `Message::mode`, which `llm::db` has already parsed out of the column.
pub fn of_key(key: Option<&str>) -> Option<Mode> {
    Mode::from_key(key?)
}

/// The mode a stored blob names, if it names one this build knows.
pub fn of(metadata: Option<&str>) -> Option<Mode> {
    let raw = metadata?.trim();
    if raw.is_empty() {
        return None;
    }
    let parsed: Value = serde_json::from_str(raw).ok()?;
    Mode::from_key(parsed.get("mode")?.as_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_reads_back_as_the_mode_it_was_written_for() {
        for mode in [Mode::Chat, Mode::Code] {
            assert_eq!(of(Some(&mode.tag())), Some(mode), "{}", mode.key());
        }
    }

    /// The shape the design names, written out here rather than only generated, so a change
    /// to `tag` that no longer produces it fails instead of silently retagging the lot.
    #[test]
    fn the_stored_shape_is_the_one_the_design_names() {
        assert_eq!(Mode::Chat.tag(), r#"{"mode":"chat"}"#);
        assert_eq!(Mode::Code.tag(), r#"{"mode":"code"}"#);
    }

    /// Everything that is not a mode this build knows is "not said". The row written before
    /// today is the common case and the one that matters: a Chat mark beside every turn of
    /// every older transcript would be a label nobody recorded.
    #[test]
    fn nothing_is_read_as_a_mode_that_was_not_written_as_one() {
        for blob in [
            None,
            Some(""),
            Some("   "),
            Some("chat"),
            Some("{}"),
            Some(r#"{"mode":"cowork"}"#),
            Some(r#"{"mode":7}"#),
            Some("{not json"),
        ] {
            assert_eq!(of(blob), None, "{blob:?}");
        }
    }
}

// Reading what the operator last copied.
//
// One direction only, and that is the whole of it: AETHER1 reads the clipboard when the
// operator summons the Ask window and never at any other moment. Nothing writes to it from
// here -- the page does that for itself where it already does (the Answer window's Copy
// button, the terminal) -- and no tool reaches this. The model cannot ask for it, because
// it is not in the registry and no prompt names it.
//
// **Why this shells out instead of taking a crate.** `tauri-plugin-clipboard-manager` is the
// obvious answer and it was tried first: adding it moved `wry` from 0.55 to 0.58 and rewrote
// 1138 lines of the lockfile. `wry` is the webview the entire program is drawn in, and the
// renderer fallback ladder of #295 is still unproven on the operator's own card, so bumping
// it to save forty lines here is a trade in the wrong direction. Every per-OS branch below
// is a program that ships with the desktop it belongs to, and `llm/tts.rs::system_voices`
// already reads the machine exactly this way.
//
// A clipboard that cannot be read is not a failure worth a dialog. The Ask window opens
// either way, with an empty box: the operator has a keyboard. So every path here returns
// `Option<String>` and an absent clipboard is `None`, not an error -- but the *reason* is
// still printed once to the log, because "the box was empty" and "wl-paste is not installed"
// look identical from the outside and only one of them is fixable.

/// What the operator last copied, as text, or `None` when there is nothing to read.
///
/// Trailing newlines are kept: a copied line of shell is a copied line of shell, and the
/// Ask window shows it rather than running it. What *is* trimmed is the all-whitespace case,
/// which arrives from a clipboard holding an image or a file and is not text the operator
/// meant to ask about.
pub fn read_text() -> Option<String> {
    meaningful(read_platform_text()?)
}

/// Whether what came back is text the operator meant to ask about.
///
/// Its own function so the rule can be checked without a clipboard on the machine running
/// the tests, which no build agent has.
fn meaningful(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

/// The output of one clipboard program, or `None` when it could not be run or said nothing.
///
/// Takes the arguments rather than the whole command so the per-OS branches below stay one
/// line each, and so the decision "what counts as an answer" is made once.
fn ask(program: &str, args: &[&str]) -> Option<String> {
    let output = crate::paths::quiet_command(program).args(args).output();
    match output {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            (!text.is_empty()).then_some(text)
        }
        // A non-zero exit is the normal way every one of these says "the clipboard is
        // empty", so it is not worth a line in the log.
        Ok(_) => None,
        Err(e) => {
            eprintln!("[AETHER1] Could not read the clipboard with {program}: {e}");
            None
        }
    }
}

#[cfg(target_os = "windows")]
fn read_platform_text() -> Option<String> {
    // `Get-Clipboard` joins multiple lines with CRLF and adds a trailing one of its own;
    // the rest of the program works in `\n`, and the Ask window would otherwise show a
    // blank line under everything pasted into it.
    let text = ask(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-Clipboard -Raw",
        ],
    )?;
    Some(text.replace("\r\n", "\n"))
}

#[cfg(target_os = "macos")]
fn read_platform_text() -> Option<String> {
    ask("pbpaste", &[])
}

/// Linux is three answers and the session decides which.
///
/// Wayland first when this is a Wayland session, because `xclip` under XWayland reads a
/// clipboard that is not the one the compositor is holding -- the same split that
/// `hotkey.rs` documents for the global shortcut. Then the two X11 programs, in the order
/// they are usually installed. Nothing is installed by AETHER1 to make this work: a desktop
/// with none of the three gets an empty box, which is the honest outcome.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn read_platform_text() -> Option<String> {
    if crate::hotkey::is_wayland() {
        // `--no-newline` because wl-paste otherwise appends one that was never copied.
        if let Some(text) = ask("wl-paste", &["--no-newline"]) {
            return Some(text);
        }
    }
    ask("xclip", &["-selection", "clipboard", "-o"])
        .or_else(|| ask("xsel", &["--clipboard", "--output"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clipboard holding an image, or nothing at all, reads as whitespace from more than
    /// one of these programs. The Ask window treats "nothing to ask about" and "a box full
    /// of spaces" the same way, so this is where that is decided.
    #[test]
    fn whitespace_is_nothing_to_ask_about() {
        for blank in ["", "   ", "\n", "\t\n  \n"] {
            assert_eq!(
                meaningful(blank.to_string()),
                None,
                "{blank:?} should count as an empty clipboard"
            );
        }
    }

    /// Indentation and trailing newlines are part of what was copied -- a copied block of
    /// code pasted back without them is not what the operator had.
    #[test]
    fn copied_text_arrives_exactly_as_it_was_copied() {
        let copied = "    let x = 1;\n    let y = 2;\n";
        assert_eq!(meaningful(copied.to_string()), Some(copied.to_string()));
    }

    /// A program that is not installed must be `None` rather than a panic or an error that
    /// stops the window opening. Named after the failure it prevents.
    #[test]
    fn a_missing_clipboard_program_is_not_a_failure() {
        assert_eq!(ask("aether1-no-such-clipboard-program", &[]), None);
    }
}

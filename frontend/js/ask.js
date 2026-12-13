/**
 * The Ask window: what you copied, a verb, and then it is gone again.
 *
 * Trident, 2026-11-25, on the XDA piece naming the global-hotkey popup as the first of the
 * four things that make a local model feel like Claude: *"a small chat box over whichever
 * app you're in"*, opening with the clipboard already in it. The chord existed; it summoned
 * the whole 1400x900 HUD, and nothing read the clipboard. This is the box.
 *
 * **A mirror, like js/answer-window.js, js/sprite.js and js/face.js -- and the inbound one.**
 * Nothing is generated here and no conversation lives here. A pressed verb goes to Rust,
 * which hands it to the HUD, which runs it exactly as if it had been typed into the chat
 * box. That is what keeps memory priming, the tool loop, the approval cards, the journal
 * and the Answer window in the one place that already does them; a popup with its own turn
 * logic would be a second companion that remembers different things.
 *
 * **Native only**, like the other three: a browser tab cannot be a window floating over
 * another application, and the clipboard read happens in the process on the machine. Over
 * the LAN server this file is never loaded.
 *
 * The window is reused rather than rebuilt between summonings -- building a webview takes
 * long enough to be felt, and the point of this window is that it is faster than opening
 * the app. So everything here is written to be re-entered: the payload arrives again on
 * every chord, and the box is refilled from it.
 */

document.addEventListener('DOMContentLoaded', () => {
    const tauri = window.__TAURI__;
    const core = tauri && tauri.core;

    const whoEl = document.getElementById('ask-who');
    const personaEl = document.getElementById('ask-persona');
    const textEl = document.getElementById('ask-text');
    const verbsEl = document.getElementById('ask-verbs');
    const noteEl = document.getElementById('ask-note');

    /* What the box held when it was last filled from the clipboard. The operator's own
       edits must survive a second chord press that brings the same clipboard back -- but a
       box they have not touched should pick up what they just copied, which is the whole
       gesture. Comparing against this is how those two are told apart. */
    let lastFilled = '';

    function note(message, tone) {
        if (!noteEl) return;
        noteEl.textContent = message || '';
        if (tone) noteEl.dataset.tone = tone;
        else delete noteEl.dataset.tone;
    }

    async function invoke(command, args) {
        if (!core) throw new Error('this window only runs inside the app');
        return core.invoke(command, args);
    }

    /* ------------------------------------------------------------------ the verbs */

    function drawVerbs(verbs) {
        if (!verbsEl) return;
        verbsEl.innerHTML = '';
        for (const verb of verbs || []) {
            const button = document.createElement('button');
            button.type = 'button';
            button.className = 'ask-verb';
            /* The plain ask is the default because it is the one that does not change who
               is answering, and a default that quietly switched persona would be a trap.
               `plain` rather than `!switches`: once the operator is already in Teaching &
               Docs, *Explain* stops being a switch as well, and keying off that would give
               the window two defaults and send Enter to whichever was drawn first. */
            if (verb.plain) button.classList.add('is-default');
            button.dataset.verb = verb.label;

            const label = document.createElement('span');
            label.textContent = verb.label;
            button.appendChild(label);

            /* Only when pressing it moves somewhere else. Telling the operator they are
               about to switch to the persona they are already using is noise, and it is
               also how a button comes to be distrusted. */
            if (verb.switches) {
                const who = document.createElement('span');
                who.className = 'ask-verb-who';
                who.textContent = verb.short_name || verb.persona;
                button.appendChild(who);
            }

            /* The speciality and the field, both the persona's own words out of the Rust
               catalogue. A verb that says what it will reach before it reaches it is the
               same promise the Settings pane makes. */
            const lines = [verb.speciality, verb.field].filter(Boolean);
            if (lines.length) button.title = lines.join('\n');

            button.addEventListener('click', () => send(verb.label));
            verbsEl.appendChild(button);
        }
    }

    /* The verb Enter sends: the one that does not switch persona, or failing that the
       first. Resolved from what was drawn rather than by name, so renaming a verb in Rust
       cannot leave the keyboard pointing at nothing. */
    function defaultVerb() {
        return verbsEl?.querySelector('.ask-verb.is-default')?.dataset.verb
            || verbsEl?.querySelector('.ask-verb')?.dataset.verb
            || null;
    }

    /* ------------------------------------------------------------------ filling it */

    function fill(payload) {
        if (!payload) return;
        if (whoEl && payload.agent) whoEl.textContent = String(payload.agent).toUpperCase();
        drawVerbs(payload.verbs);

        const current = (payload.verbs || []).find(v => v.plain);
        if (personaEl) {
            personaEl.textContent = current
                ? `${current.short_name} — ${current.speciality}`
                : '';
        }

        const clipboard = payload.clipboard || '';
        const untouched = textEl && (textEl.value === lastFilled || textEl.value.trim() === '');
        if (textEl && clipboard && untouched) {
            textEl.value = clipboard;
            lastFilled = clipboard;
            note('From your clipboard. Edit it, or press a verb.');
        } else if (textEl && !textEl.value.trim()) {
            note('Nothing on the clipboard — type a question.');
        } else {
            note('');
        }

        /* The cursor goes in the box every time, and at the end of what is in it. A window
           summoned by a chord that then needs a click before it can be typed in has given
           back the keystroke it saved. */
        if (textEl) {
            textEl.focus();
            const end = textEl.value.length;
            try { textEl.setSelectionRange(end, end); } catch { /* not every engine allows it */ }
        }
    }

    async function load() {
        try {
            fill(await invoke('ask_window_payload_rust'));
        } catch (e) {
            note(`Could not read this computer: ${e.message || e}`, 'bad');
        }
    }

    /* ------------------------------------------------------------------ sending it */

    let sending = false;

    async function send(verb) {
        if (sending) return;
        const body = textEl ? textEl.value : '';
        if (!body.trim()) {
            note('There is nothing in the box to ask about.', 'bad');
            textEl?.focus();
            return;
        }
        sending = true;
        note('Asking...');
        try {
            await invoke('ask_submit_rust', { verb, body });
            /* The window hides itself from the Rust side on success, so there is nothing to
               do here but be ready for next time: the box is cleared so the next chord
               opens on the next thing copied rather than on the last question asked. */
            if (textEl) textEl.value = '';
            lastFilled = '';
            note('');
        } catch (e) {
            note(`${e.message || e}`, 'bad');
        } finally {
            sending = false;
        }
    }

    /* ------------------------------------------------------------------ the keyboard */

    /* Enter sends, Shift+Enter is a newline. The other way round would be wrong here: this
       is a box for one question, not a document, and the thing most often pasted into it
       already contains newlines. */
    textEl?.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' && !event.shiftKey) {
            event.preventDefault();
            const verb = defaultVerb();
            if (verb) send(verb);
        }
    });

    /* Esc puts it away from anywhere in the window, including from a verb button. A box
       that appears over your work has to be dismissible without aiming at anything. */
    document.addEventListener('keydown', (event) => {
        if (event.key === 'Escape') {
            event.preventDefault();
            invoke('ask_dismiss_rust').catch(() => {});
        }
    });

    document.getElementById('ask-close')?.addEventListener('click', () => {
        invoke('ask_dismiss_rust').catch(() => {});
    });

    document.getElementById('ask-open-hud')?.addEventListener('click', () => {
        invoke('ask_open_hud_rust').catch(() => {});
    });

    /* ------------------------------------------------------------------ arriving */

    /* Two routes to one payload, and both are needed, because the window is *reused*: the
       chord hides and shows one webview rather than building a new one each time, so the
       page loads exactly once and everything after that is a second, third, tenth summoning
       of a page that has already run.

         - loading, for the first summoning
         - being focused, for every one after it

       Focus rather than the event this originally used. Rust emitting to the window on the
       chord looked right and failed in exactly the way that is hardest to see: the first
       summoning worked -- because `load()` had just run -- and every one after it showed
       the box as it was left, with the previous clipboard and a stale persona in the strip.
       Focus is not a second-best substitute for it either. `summon_ask_window` finishes with
       `set_focus()` on every path, and a window being focused is the thing that is actually
       true at the moment the operator is about to type into it. */
    load();
    window.addEventListener('focus', () => load());
});

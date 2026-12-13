/* The browser half of `--serve --lan` pairing.
 *
 * Step 45 built every piece of LAN access except the one a person actually touches. The
 * server hands out a per-device token at `POST /api/pair` in exchange for the pairing
 * phrase, and refuses every other route without `Authorization: Bearer <token>` -- but
 * nothing in this page had ever asked for a phrase, stored a token, or sent one. So a
 * browser on another machine loaded the interface, every request behind it came back 401,
 * and the screen sat there empty no matter which phrase the operator had. That is what
 * "connecting via LAN doesn't work, regardless of the passphrase" was: not a wrong phrase,
 * no way to type one.
 *
 * Three decisions worth keeping:
 *
 * 1. **The static files stay reachable without a token, on purpose.** They are how this
 *    prompt gets on screen; gating them would mean pairing in a browser was impossible by
 *    construction. Nothing behind them is readable until a token is held, which is where the
 *    boundary belongs.
 * 2. **The token lives in localStorage, per origin.** It is a credential, so this is not
 *    free -- but the alternative is re-typing twelve words on every reload, which is how
 *    people end up leaving the phrase in a note next to the machine. It is scoped to the
 *    server's own origin, cleared the moment the server stops honouring it, and revocable
 *    from the other end at any time (`aether1 revoke <id>`, or Revoke in the pane).
 * 3. **The desktop shell never sees any of this.** It reaches the engine through `invoke`,
 *    not this server, so `IS_TAURI` short-circuits every path here rather than the app
 *    carrying a credential it has no use for.
 *
 * What changed since: a one-time code is all this prompt can pair with now. The standing
 * phrase is only accepted bound to the serving machine's certificate (see
 * `serve_auth::bind_to_certificate`), and a browser has no way to see which certificate it
 * reached -- which is exactly the gap, since a machine found over DNS-SD can be anything
 * that answered. The app's own pairing binds its proof and is where a phrase belongs; a
 * code is single-use and ten minutes long, so it stays typeable here. A correct phrase
 * typed in anyway is refused in words that say what to do instead, rather than as "wrong".
 *
 * And since: loopback has a key too. `aether1 --serve` without --lan used to take any request
 * from this machine, which let any program on it change settings as the owner, so it now
 * goes through the same token check as --lan with one device behind it: this computer. A
 * browser gets that key from `backend/serve_local_open.html`, which start.sh opens. That page
 * sends the browser here with the key in the address's fragment -- never sent to a server,
 * never in the process list -- and this file takes it, stores it like a paired token and
 * strips it from the address before anything else runs. There is nothing to type on
 * loopback, so the gate there says where the key comes from instead of asking for a code.
 */

(function () {
    'use strict';

    // Kept in step with app.js's own test, which runs later: this file has to answer the
    // question before app.js exists.
    const IS_TAURI = typeof window.__TAURI_INTERNALS__ !== 'undefined';

    // Namespaced by origin already (localStorage is), so the key only has to distinguish
    // this from AETHER1's other stored settings.
    const TOKEN_KEY = 'aether1-lan-token';

    /* The two subprotocol names, matching WS_PROTOCOL and WS_TICKET_PREFIX in
     * src-tauri/src/server.rs. WS_PROTOCOL is the one the server selects; the prefixed one is
     * how the ticket gets there. */
    const WS_PROTOCOL = 'aether1';
    const WS_TICKET_PREFIX = 'aether1.ticket.';

    /* A browser with storage blocked (private windows, some embedded webviews) must still be
     * able to pair -- it just pairs again next reload. Every access is guarded rather than
     * assuming localStorage is there and writable. */
    let memoryToken = null;

    /* The fragment key `serve_auth::LOCAL_KEY_FRAGMENT` names, and the shape of the key itself:
     * 32 random bytes as hex. Anything else in the fragment is left alone. */
    const LOCAL_KEY_FRAGMENT = 'aether1-key';
    const KEY_SHAPE = /^[0-9a-f]{64}$/i;

    /* Whether this page is the loopback server's: plain http on one of this machine's own
     * names. `--lan` is always https, so the two never look alike. */
    const IS_LOOPBACK_PAGE = !IS_TAURI
        && window.location.protocol === 'http:'
        && ['localhost', '127.0.0.1', '[::1]', '::1'].includes(window.location.hostname);

    function readToken() {
        try {
            return window.localStorage.getItem(TOKEN_KEY) || null;
        } catch (e) {
            return memoryToken;
        }
    }

    function writeToken(token) {
        memoryToken = token;
        try {
            window.localStorage.setItem(TOKEN_KEY, token);
        } catch (e) {
            /* in-memory only for this page's life */
        }
    }

    function clearToken() {
        memoryToken = null;
        try {
            window.localStorage.removeItem(TOKEN_KEY);
        } catch (e) {
            /* nothing stored to clear */
        }
    }

    /* Takes this computer's key out of the address, if the open page put it there, and
     * stores it. Run once, now, before app.js exists: the key has to be in hand before the
     * first request goes out, and out of the address before anything can read it from there
     * -- a bookmark, the history list, a screenshot of the address bar. */
    function adoptKeyFromAddress() {
        if (!IS_LOOPBACK_PAGE) return;
        const hash = window.location.hash || '';
        const prefix = `#${LOCAL_KEY_FRAGMENT}=`;
        if (!hash.startsWith(prefix)) return;
        const key = hash.slice(prefix.length);
        if (KEY_SHAPE.test(key)) writeToken(key);
        try {
            window.history.replaceState(
                null, '', window.location.pathname + window.location.search
            );
        } catch (e) {
            window.location.hash = '';
        }
    }
    adoptKeyFromAddress();

    /* Adds the credential to a fetch's options without disturbing whatever headers the
     * caller set. Returns the options unchanged when there is nothing to add, so the desktop
     * app sends exactly the bytes it always did. */
    function authorize(options) {
        if (IS_TAURI) return options;
        const token = readToken();
        if (!token) return options;
        const next = Object.assign({}, options || {});
        const headers = new Headers((options && options.headers) || {});
        headers.set('Authorization', `Bearer ${token}`);
        next.headers = headers;
        return next;
    }

    /* A WebSocket handshake from a browser cannot carry a custom header -- except this one.
     * The constructor's second argument becomes `Sec-WebSocket-Protocol`, so the credential
     * rides there rather than in the URL, where access logs and proxy logs would write it
     * down.
     *
     * What rides there is a *ticket*, fetched here, not the device token. A header gets
     * logged too wherever someone has configured that, so the fix is not a better hiding
     * place for the standing credential -- it is making the credential in the handshake
     * worthless a minute later. The token stays where it can travel in `Authorization`: on
     * the fetch below.
     *
     * Two subprotocols are offered: the one carrying the ticket, and the plain one the
     * server selects and echoes. The plain one has to be in the list, because a browser
     * closes a socket whose requested subprotocol was not selected, and the server never
     * selects the one with the credential in it.
     *
     * Async, which every caller has to honour -- a socket opened with the Promise instead of
     * the array fails in a way that takes an afternoon to read. There is no synchronous way
     * to do this: a ticket has to be asked for, and asking is a round trip.
     *
     * Falls back to the plain subprotocol alone whenever there is no ticket to be had. In
     * the desktop shell that is the right answer, because it does not use these sockets. On
     * a LAN or loopback origin it means the handshake is refused, which is the same refusal
     * the page is already showing a prompt about. */
    async function wsProtocols() {
        if (IS_TAURI) return [WS_PROTOCOL];
        const token = readToken();
        /* No token means not paired (or, on loopback, not opened through the open page),
         * which means there is nothing to buy a ticket with. */
        if (!token) return [WS_PROTOCOL];
        try {
            const response = await fetch('/api/ws-ticket', authorize({ method: 'POST' }));
            if (isUnauthorized(response)) {
                /* The token has been revoked or the phrase rotated under us. Same handling as
                 * any other refused request: drop it and ask for the phrase, rather than
                 * opening a socket that will be refused for a reason the page cannot see. */
                onUnauthorized();
                return [WS_PROTOCOL];
            }
            if (!response.ok) return [WS_PROTOCOL];
            const data = await response.json();
            const ticket = data && data.ticket;
            return ticket ? [`${WS_TICKET_PREFIX}${ticket}`, WS_PROTOCOL] : [WS_PROTOCOL];
        } catch (e) {
            /* A server that cannot be reached is not a pairing problem; the socket about to
             * be opened will fail too, and its own retry is the right place to handle it. */
            return [WS_PROTOCOL];
        }
    }

    /* Whether a response is the server saying "pair first" rather than any other failure.
     * 401 is only ever that here: no other route in server.rs returns it. */
    function isUnauthorized(response) {
        return !!response && response.status === 401;
    }

    /* The attempt limiter's answer. It is deliberately *not* treated as needing a phrase
     * when a token is already held: a paired device that has been made to wait is still
     * paired, and throwing its token away over a lockout would turn a minute's wait into
     * re-typing twelve words. With no token it is worth saying, because otherwise the prompt
     * would sit there looking like the phrase was the problem. */
    function isLockedOut(response) {
        return !!response && response.status === 429;
    }

    function retryAfter(response) {
        const header = response && response.headers && response.headers.get('Retry-After');
        const seconds = parseInt(header, 10);
        return Number.isFinite(seconds) && seconds > 0 ? seconds : 60;
    }

    let gate = null;

    /* Shown when the server refuses us and hidden by a reload, never by a dismiss button:
     * there is nothing to look at behind it, and an interface that half-works while every
     * request 401s is worse than a prompt that says why. */
    function showGate(message) {
        if (IS_TAURI) return;
        if (IS_LOOPBACK_PAGE) {
            showLocalGate();
            return;
        }
        if (gate) {
            if (message) setNote(message, 'bad');
            return;
        }

        gate = document.createElement('div');
        gate.id = 'lan-pair-gate';
        /* Styled inline rather than from A1theme.css because this has to render before
         * anything else is known to have loaded, including the stylesheet's own variables. */
        gate.setAttribute(
            'style',
            'position:fixed;inset:0;z-index:99999;display:flex;align-items:center;'
            + 'justify-content:center;padding:24px;background:rgba(6,10,16,0.94);'
            + 'backdrop-filter:blur(6px);font-family:system-ui,-apple-system,sans-serif;'
            + 'color:#dbeafe;overflow:auto;'
        );
        gate.innerHTML = `
            <div style="width:100%;max-width:30rem;border:1px solid rgba(56,189,248,0.35);
                        border-radius:12px;background:rgba(8,15,26,0.96);padding:22px;
                        box-shadow:0 18px 50px rgba(0,0,0,0.5)">
                <h1 style="margin:0 0 6px;font-size:1.05rem;letter-spacing:0.04em;
                           text-transform:uppercase;color:#7dd3fc">Pair this device</h1>
                <p style="margin:0 0 16px;font-size:0.85rem;line-height:1.5;color:#94a3b8">
                    Type the code the other machine is showing you &mdash; Settings, Network
                    &amp; Remote, Pair a device &mdash; and this one is in. A browser cannot
                    see which certificate it reached, so the standing twelve-word phrase is
                    not accepted here any more: pair from the AURORA1 app for that, or ask
                    that machine for a code.
                </p>
                <label for="lan-pair-phrase" style="display:block;margin-bottom:6px;
                       font-size:0.72rem;letter-spacing:0.08em;text-transform:uppercase;
                       color:#64748b">Pairing code</label>
                <textarea id="lan-pair-phrase" rows="2" autocomplete="off"
                    spellcheck="false" autocapitalize="characters"
                    placeholder="the code the other machine is showing"
                    style="width:100%;box-sizing:border-box;padding:10px;border-radius:8px;
                           border:1px solid rgba(148,163,184,0.35);background:rgba(2,6,12,0.8);
                           color:#e2e8f0;font-size:0.9rem;resize:vertical"></textarea>
                <p id="lan-pair-note" style="margin:10px 0 0;font-size:0.8rem;line-height:1.45;
                   min-height:1.2em;color:#94a3b8"></p>
                <button id="lan-pair-submit" type="button" disabled
                    style="margin-top:14px;width:100%;padding:10px;border-radius:8px;border:0;
                           background:#0284c7;color:#f0f9ff;font-size:0.9rem;font-weight:600;
                           cursor:pointer">Pair this device</button>
            </div>`;
        document.body.appendChild(gate);

        const field = gate.querySelector('#lan-pair-phrase');
        const submit = gate.querySelector('#lan-pair-submit');

        /* Only emptiness is checked here. Whether twelve words are *the* twelve words is a
         * question only the server can answer, and guessing on this side would either refuse
         * a valid phrase or promise a bad one -- the same rule the pane's own field keeps. */
        function sync() {
            submit.disabled = !field.value.trim();
            submit.style.opacity = submit.disabled ? '0.5' : '1';
        }
        field.addEventListener('input', sync);
        field.addEventListener('keydown', (event) => {
            if (event.key === 'Enter' && !event.shiftKey && !submit.disabled) {
                event.preventDefault();
                submit.click();
            }
        });
        submit.addEventListener('click', () => attempt(field.value.trim(), submit));
        sync();
        field.focus();
        if (message) setNote(message, 'bad');
    }

    /* The loopback version of the gate. Nothing to type: the key is in a file on this
     * computer, and the way to hand it to a browser is to open the page start.sh opens. Built
     * with text nodes rather than markup because there is nothing here that needs markup. */
    function showLocalGate() {
        if (gate) return;
        gate = document.createElement('div');
        gate.id = 'lan-pair-gate';
        gate.setAttribute(
            'style',
            'position:fixed;inset:0;z-index:99999;display:flex;align-items:center;'
            + 'justify-content:center;padding:24px;background:rgba(6,10,16,0.94);'
            + 'backdrop-filter:blur(6px);font-family:system-ui,-apple-system,sans-serif;'
            + 'color:#dbeafe;overflow:auto;'
        );
        const card = document.createElement('div');
        card.setAttribute(
            'style',
            'width:100%;max-width:30rem;border:1px solid rgba(56,189,248,0.35);'
            + 'border-radius:12px;background:rgba(8,15,26,0.96);padding:22px;'
            + 'box-shadow:0 18px 50px rgba(0,0,0,0.5)'
        );
        const title = document.createElement('h1');
        title.setAttribute(
            'style',
            'margin:0 0 10px;font-size:1.05rem;letter-spacing:0.04em;'
            + 'text-transform:uppercase;color:#7dd3fc'
        );
        title.textContent = "Open AETHER1 with this computer's key";
        const body = document.createElement('p');
        body.setAttribute('style', 'margin:0 0 10px;font-size:0.85rem;line-height:1.5;color:#94a3b8');
        body.textContent = 'This tab does not have the key the server asks for. Start AETHER1 '
            + 'with start.sh, which opens it for you, or open the file '
            + 'backend/serve_local_open.html in the AETHER1 folder. The key itself is in '
            + 'backend/serve_local_token, readable only by you.';
        const why = document.createElement('p');
        why.setAttribute('style', 'margin:0;font-size:0.8rem;line-height:1.45;color:#64748b');
        why.textContent = 'Without a key, any program on this computer could change your '
            + 'settings through this server, sandbox switch included.';
        card.appendChild(title);
        card.appendChild(body);
        card.appendChild(why);
        gate.appendChild(card);
        document.body.appendChild(gate);
    }

    function setNote(text, tone) {
        const note = gate && gate.querySelector('#lan-pair-note');
        if (!note) return;
        note.textContent = text || '';
        note.style.color = tone === 'bad' ? '#fca5a5' : '#94a3b8';
    }

    async function attempt(phrase, submit) {
        if (!phrase) return;
        submit.disabled = true;
        submit.style.opacity = '0.5';
        setNote('Pairing…');
        try {
            const response = await fetch('/api/pair', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                /* The label the operator will see in the paired devices list. The server
                 * falls back to the User-Agent when this is absent; sending the hostname it
                 * was reached on is more use than "Chrome on Linux" when several devices
                 * pair from the same kind of browser. */
                body: JSON.stringify({ phrase, device: deviceLabel() }),
            });
            if (response.status === 429) {
                const wait = response.headers.get('Retry-After') || '60';
                setNote(
                    `Too many failed attempts from this device. Wait ${wait} seconds and try `
                    + 'again.',
                    'bad'
                );
                return;
            }
            if (!response.ok) {
                setNote(
                    (await response.text())
                        || `the server refused that phrase (${response.status})`,
                    'bad'
                );
                return;
            }
            const data = await response.json();
            if (!data || !data.token) {
                setNote('The server paired but sent no token back.', 'bad');
                return;
            }
            writeToken(data.token);
            setNote('Paired. Loading…');
            /* Reloaded rather than carried on from here: everything this page reads was
             * already asked for and refused while there was no token, and re-running startup
             * is both simpler and more honest than replaying it call by call. */
            window.location.reload();
        } catch (e) {
            setNote(String((e && e.message) || e), 'bad');
        } finally {
            if (submit.isConnected) {
                submit.disabled = false;
                submit.style.opacity = '1';
            }
        }
    }

    /* Something the operator can match against a machine they own. Deliberately not a
     * fingerprint: it goes in a list a person reads, not into any decision. */
    function deviceLabel() {
        const platform = (navigator.platform || '').trim();
        return platform ? `a browser on ${platform}` : 'a browser';
    }

    /* Called by apiFetch when the server refuses a request. The token is dropped first: it
     * has either been revoked or was minted against a phrase that has since been replaced,
     * and either way sending it again only spends attempts against the limiter. */
    function onUnauthorized() {
        if (IS_TAURI) return;
        const had = !!readToken();
        clearToken();
        /* On loopback a refused key is one that was replaced (the token file was deleted or
         * rewritten), and the local gate says how to get the new one. */
        showGate(had ? 'That device is no longer paired. Pair it again to carry on.' : '');
    }

    /* Asked once at load, so the prompt is up before the interface starts failing behind it
     * rather than after. `/api/static-info` is the cheapest route behind the token wall and
     * says nothing itself. On loopback it is behind the same wall now, and a tab opened
     * through the open page has the key by this point, so it sees no prompt. */
    async function probe() {
        if (IS_TAURI) return;
        try {
            const response = await fetch('/api/static-info', authorize({}));
            if (isUnauthorized(response)) {
                onUnauthorized();
            } else if (isLockedOut(response) && !readToken()) {
                showGate(
                    `This device has spent its pairing attempts. Wait ${retryAfter(response)} `
                    + 'seconds, then type the phrase.'
                );
            }
        } catch (e) {
            /* A server that cannot be reached at all is not a pairing problem, and a prompt
             * asking for a phrase would be the wrong thing to say about it. */
        }
    }

    window.LanAuth = {
        authorize,
        wsProtocols,
        isUnauthorized,
        isLockedOut,
        onUnauthorized,
        token: readToken,
        clear: clearToken,
    };

    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', probe);
    } else {
        probe();
    }
})();

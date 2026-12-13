/* The band for Aurora's own browser.
 *
 * Her browser (src-tauri/src/browser) is a window of its own that she drives with the
 * operator's logins. This band is how the operator keeps hold of it from the HUD: it says
 * which site she is on, lets them take the window over (she is refused until they hand it
 * back), stop it, and put the site on the list she may use without a card each time -- or
 * take it off again.
 *
 * Needs app.js first, for IS_TAURI and apiFetch. Polls only while the HUD is visible. */
(() => {
    const POLL_MS = 3000;
    const band = document.getElementById('browser-band');
    if (!band) return;
    const text = document.getElementById('browser-band-text');
    const siteButton = document.getElementById('browser-band-site');
    const takeButton = document.getElementById('browser-band-take');
    const stopButton = document.getElementById('browser-band-stop');
    let status = null;

    async function call(command, path, body) {
        if (IS_TAURI) {
            return window.__TAURI__.core.invoke(command, body || {});
        }
        const response = await apiFetch(path, body === undefined ? undefined : {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(body),
        });
        if (!response.ok) throw new Error(await response.text());
        return response.json();
    }

    function draw(next) {
        status = next;
        if (!status || !status.open) {
            band.classList.add('hidden');
            return;
        }
        band.classList.remove('hidden');
        band.classList.toggle('browser-band-taken', !!status.taken_over);
        const where = status.site || 'a blank page';
        text.textContent = status.taken_over
            ? `You have Aurora's browser (${where}). She is waiting.`
            : `Aurora's browser is on ${where}`;
        text.title = status.url || '';
        takeButton.textContent = status.taken_over ? 'Hand back' : 'Take over';
        siteButton.classList.toggle('hidden', !status.site);
        siteButton.textContent = status.site_allowed
            ? 'Ask me on this site'
            : 'Let her use this site';
        siteButton.title = status.site_allowed
            ? `Aurora uses ${status.site} without asking. Press to have her ask each time again.`
            : `Aurora asks before each step on ${status.site}. Press to let her use it without asking.`;
    }

    async function refresh() {
        if (document.hidden) return;
        try {
            draw(await call('browser_status_rust', '/api/browser/status'));
        } catch (_) {
            // A server that does not know about the browser yet, or a caller who may not
            // see it: nothing to show.
            draw(null);
        }
    }

    async function act(command, path, body) {
        try {
            draw(await call(command, path, body));
        } catch (error) {
            text.textContent = `That did not work: ${error.message || error}`;
        }
    }

    takeButton.addEventListener('click', () => {
        act('browser_take_over_rust', '/api/browser/take-over', { taken: !(status && status.taken_over) });
    });
    stopButton.addEventListener('click', () => {
        act('browser_stop_rust', '/api/browser/stop', {});
    });
    siteButton.addEventListener('click', () => {
        if (!status || !status.site) return;
        act('browser_allow_site_rust', '/api/browser/sites', { site: status.site, allowed: !status.site_allowed });
    });

    document.addEventListener('visibilitychange', refresh);
    setInterval(refresh, POLL_MS);
    refresh();
})();

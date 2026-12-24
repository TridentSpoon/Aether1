/* The soundtrack: what the machine sounds like while it is working.
 *
 * Six modes, six scores. Until now AETHER1 owned the look of the window down to six themed
 * modes and owned nothing about how the window sounds -- the whole of its non-speech audio
 * was six hand-written oscillator blips in voice.js, the same six in every mode. A mode now
 * has a voice as well as a palette.
 *
 * WHY A SCORE AND NOT AN AUDIO FILE. Each mode's music is `frontend/soundtrack/<mode>.music.js`,
 * a few hundred bytes of text, compiled to `<mode>.score.json`: a list of notes and settings
 * with no code left in it. Six audio files good enough to loop under a desktop would be tens
 * of megabytes in a 25 MB binary; the six scores are 73 KB and the engine that renders them is
 * 724 KB, once, for all six. The sources are checked in beside the scores because a song you
 * cannot read and change is a binary blob with a nicer extension.
 *
 * WHY NO SAMPLES. Every sound in the six is a synthesiser or one of Walzer's synth presets
 * (MIT): nothing here loads a sample, so the soundtrack never reaches the network. That is
 * checked, not hoped for -- scripts/check_soundtrack_offline.sh fails the build if a score
 * names a sampled sound, and `audio` below points at a folder of ours rather than at Walzer's
 * default, which is their repository on the internet.
 *
 * WHY IT IS OFF UNTIL ASKED FOR. A desktop program that starts making music the first time it
 * is opened is a program somebody closes. `soundtrack_enabled` defaults to false, and nothing
 * here is even fetched until it is turned on: the 607 KB of engine wrapper is a dynamic
 * import inside start(), so an install that never switches this on pays nothing for it.
 *
 * THE INTENSITY IS THE MACHINE'S. Walzer fades the upper layers of a score in and out from one
 * number between 0 and 1. Every app that embeds it has to invent that number out of its own
 * state -- a game's combat, a page's scroll. This one has the machine's: processor load off
 * the telemetry the chin bar is already reading, lifted to a floor while Aurora is answering.
 * The music tells you the machine is busy before you look at a meter.
 */
(function (global) {
    'use strict';

    const VENDOR = 'vendor/walzer/';
    const SCORES = 'soundtrack/';
    const MODES = ['solar', 'eclipse', 'cyberpunk', 'goth', 'steampunk', 'retro'];

    /* Processor load, as a part of one, at and above which the music is at full intensity.
       Not 100%: a machine pinned at 100% is the same news as one at 85%, and the last fifth
       of the dial would then be reached only by a machine in trouble. */
    const LOAD_FLOOR = 0.10;
    const LOAD_CEILING = 0.85;
    /* Aurora answering is worth this much intensity on its own, whatever the processor says.
       A cloud model answering costs this machine nothing, and the music going nowhere while
       she is visibly thinking is the wrong answer to "is it doing something?". */
    const ANSWERING_FLOOR = 0.45;
    /* Telemetry arrives about once a second and jumps about; the music should not. One pole
       of smoothing, and a change smaller than this is not sent to the engine at all. */
    const SMOOTHING = 0.25;
    const INTENSITY_STEP = 0.03;
    /* Seconds to fade in when starting and out when stopping, so switching the setting off
       is not a cliff. */
    const FADE = 0.8;

    let settings = { enabled: false, volume: 0.5 };
    let player = null;          // the Walzer Player, once started
    let context = null;         // the AudioContext it plays in
    let output = null;          // our gain node: the volume control
    let walzer = null;          // the imported module, kept so a restart does not re-import
    let starting = null;        // the in-flight start(), so two calls do not make two players
    let mode = null;            // the mode currently loaded
    let observer = null;
    let smoothed = 0;
    let sent = -1;
    let answering = false;
    let lastLoad = 0;
    let failure = null;         // why it is not playing, for the Settings pane to show
    let playing = null;         // one of the companion's own songs, in place of the mode's

    function currentMode() {
        const attribute = (global.document.documentElement.getAttribute('data-theme') || '')
            .toLowerCase();
        return MODES.indexOf(attribute) === -1 ? 'solar' : attribute;
    }

    function target() {
        /* One of her own songs plays in full. The load dial is for music nobody asked for;
           a song somebody pressed play on is not that, and hearing two of its four layers
           because the machine happens to be idle would be hearing a different song. */
        if (playing) return 1;
        const span = LOAD_CEILING - LOAD_FLOOR;
        const fromLoad = Math.min(1, Math.max(0, (smoothed - LOAD_FLOOR) / span));
        return Math.max(fromLoad, answering ? ANSWERING_FLOOR : 0);
    }

    function pushIntensity() {
        if (!player) return;
        const value = target();
        if (Math.abs(value - sent) < INTENSITY_STEP) return;
        sent = value;
        player.setIntensity(value);
    }

    async function scoreFor(name) {
        const response = await fetch(`${SCORES}${name}.score.json`);
        if (!response.ok) throw new Error(`${name}.score.json: ${response.status}`);
        return response.json();
    }

    async function start() {
        if (player || starting) return starting;
        starting = (async () => {
            /* Imported here rather than at the top of the file so that an install with the
               soundtrack off never fetches, parses or compiles any of it. */
            if (!walzer) walzer = await import(`./../${VENDOR}index.js`);
            context = new AudioContext({ latencyHint: 'playback' });
            output = context.createGain();
            output.gain.value = 0;
            output.connect(context.destination);
            mode = currentMode();
            player = new walzer.Player({
                context: context,
                output: output,
                base: VENDOR,
                /* Walzer's default is its own repository on the internet. Nothing in these
                   six scores needs a sample, and if that ever stops being true this points
                   the loader at a folder of ours, so the failure is a missing file rather
                   than an outbound request nobody asked for. */
                audio: `${VENDOR}audio/`,
                cache: false,
                intensity: target()
            });
            await player.load(await scoreFor(mode));
            await player.play();
            /* A page that has had no click cannot start audio in a browser. In the desktop
               window it starts; over --serve in a browser it waits here, silently, until
               the operator touches something -- which is the behaviour the browser wants,
               not a fault to report. */
            if (context.state === 'suspended') {
                const wake = () => { context && context.resume(); };
                global.addEventListener('pointerdown', wake, { once: true });
                global.addEventListener('keydown', wake, { once: true });
            }
            fade(settings.volume);
            failure = null;
        })().catch((error) => {
            /* Said plainly rather than swallowed: the one thing that can go wrong here and
               not be obvious is the content security policy refusing the engine, and on
               WebKit that refusal happens inside the audio worklet where the page's own
               violation listener never sees it. */
            failure = String((error && error.message) || error);
            console.error('Soundtrack could not start:', failure);
            teardown();
        }).finally(() => { starting = null; });
        return starting;
    }

    function fade(to) {
        if (!output || !context) return;
        const now = context.currentTime;
        output.gain.cancelScheduledValues(now);
        output.gain.setValueAtTime(output.gain.value, now);
        output.gain.linearRampToValueAtTime(Math.max(0, Math.min(1, to)), now + FADE);
    }

    function teardown() {
        if (player) { try { player.dispose(); } catch (_) { /* already gone */ } }
        player = null;
        context = null;
        output = null;
        mode = null;
        playing = null;
        sent = -1;
    }

    function stop() {
        if (!player) return;
        fade(0);
        const dying = player;
        const dyingContext = context;
        player = null;
        context = null;
        output = null;
        mode = null;
        playing = null;
        sent = -1;
        /* Let the fade finish before the engine goes, or switching it off clicks. */
        global.setTimeout(() => {
            try { dying.dispose(); } catch (_) { /* already gone */ }
            if (dyingContext && dyingContext.state !== 'closed') {
                dyingContext.close().catch(() => null);
            }
        }, (FADE + 0.1) * 1000);
    }

    /* The mode changed under us. `update()` swaps the score at the next bar without stopping,
       so Cyberpunk becomes Goth on the beat rather than with a gap. */
    async function followMode() {
        const now = currentMode();
        if (!player || now === mode || playing) return;
        mode = now;
        try {
            await player.update(await scoreFor(now));
        } catch (error) {
            console.error('Soundtrack could not change mode:', error);
        }
    }

    function watchMode() {
        if (observer || !global.MutationObserver) return;
        observer = new MutationObserver(() => { void followMode(); });
        observer.observe(global.document.documentElement,
            { attributes: true, attributeFilter: ['data-theme'] });
    }

    /* One of the companion's own songs, played in place of the mode's until it is stopped.
       Through the same player and the same `update()` as a mode change, so starting one is
       a swap at the next bar rather than a stop and a start -- and so a song she wrote is
       heard under exactly the conditions a mode score is, intensity and all. The engine is
       started if the soundtrack was off: pressing play on a song is asking to hear it.

       The score arrives from the caller rather than being fetched here, because fetching it
       means attaching the server's token and `apiFetch` in app.js is deliberately the only
       place that does -- see the comment above it. */
    async function playSong(name, score) {
        if (!settings.enabled) {
            settings.enabled = true;
            watchMode();
        }
        await start();
        if (!player) return false;
        await player.update(score);
        playing = name;
        /* Her songs are written to be heard, not to sit under a desktop at idle: every
           layer, whatever the machine is doing. The mode's own intensity comes back with
           the mode. */
        pushIntensity();
        return true;
    }

    /* Back to whatever the mode is, which may have changed while the song was playing. */
    async function stopSong() {
        playing = null;
        if (!player) return;
        mode = null;
        sent = -1;
        await followMode();
        pushIntensity();
    }

    const api = {
        MODES: MODES,
        playSong: playSong,
        stopSong: stopSong,
        /** The companion's song that is playing, or null. */
        nowPlaying: function () { return playing; },

        /** Settings, from the pane or from the saved settings at boot. */
        configure: function (next) {
            const was = settings.enabled;
            if (typeof next.enabled === 'boolean') settings.enabled = next.enabled;
            if (typeof next.volume === 'number') {
                settings.volume = Math.max(0, Math.min(1, next.volume));
            }
            if (settings.enabled && !was) { watchMode(); void start(); }
            else if (!settings.enabled && was) stop();
            else if (settings.enabled && player) fade(settings.volume);
        },

        /** Processor load as a percentage, from the telemetry the chin bar already reads. */
        setLoad: function (percent) {
            if (typeof percent !== 'number' || !isFinite(percent)) return;
            lastLoad = Math.max(0, Math.min(100, percent)) / 100;
            smoothed += (lastLoad - smoothed) * SMOOTHING;
            pushIntensity();
        },

        /** Whether Aurora is working on an answer right now. */
        setAnswering: function (value) {
            answering = !!value;
            pushIntensity();
        },

        /* How loud the music actually is this instant, 0 to 1, read off the engine's own
           analyser. "Playing" is a claim about what was started; this is the sound. Worth
           having separately because the ways this can go quiet -- a policy refusing the
           engine inside the worklet, a context the browser never resumed, a volume at zero
           -- all leave `playing` true. */
        level: function () {
            if (!player) return 0;
            const analyser = player.analyser();
            if (!analyser) return 0;
            const data = new Uint8Array(analyser.frequencyBinCount);
            analyser.getByteTimeDomainData(data);
            let peak = 0;
            for (let i = 0; i < data.length; i++) {
                const away = Math.abs(data[i] - 128);
                if (away > peak) peak = away;
            }
            return peak / 128;
        },

        /** What the Settings pane shows: playing, silent, or why not. */
        state: function () {
            return {
                level: api.level(),
                enabled: settings.enabled,
                volume: settings.volume,
                playing: !!player,
                mode: mode,
                song: playing,
                intensity: sent < 0 ? 0 : sent,
                load: lastLoad,
                answering: answering,
                failure: failure,
                /* A browser that has had no gesture yet: the music is loaded and waiting,
                   which is a different thing from broken and says so. */
                waitingForGesture: !!context && context.state === 'suspended'
            };
        }
    };

    global.Aether1Soundtrack = api;
})(window);

/* Which mode the harness is in, and what that mode brings with it.
 *
 * Trident, 2026-12-01: "At the time I never realised what I was wanting to create was an
 * AI harness... I want the functionality of something like affinity where the file is
 * opened and can freely be switched between vector pixel etc. On the harness I'd like to
 * switch between the available things like code, chat cowork etc."
 *
 * Affinity's personas work because of one property: the document is the stable thing and
 * the tooling is what changes. Three of the eight views in this panel are tool belts --
 * you type into them and something answers -- and five are things the work left behind.
 * They have always been one undifferentiated strip of tabs, which is why the panel could
 * name the companion's model at the top and the coding model two lines below it and leave
 * the operator to work out which one was about to answer.
 *
 * So this file does two things and deliberately no more. It says which of the views are
 * MODES, and it writes one line saying what the mode in force brings: the model that will
 * answer, the tools it has, how far it may act, and where it acts. Nothing here chooses a
 * model, grants anything, or stores anything -- every value on the strip is read from the
 * settings, the coding advice and the effective-permissions report that already decide it,
 * so the strip cannot disagree with the thing it is reporting. It is the first step of the
 * harness work (/mnt/project-files/harness-redesign/findings.md), and the step that moves
 * the workspace and the thread into a document of their own is the next one, not this.
 *
 * Cowork and Research are modes in that plan and are not here, because neither is built.
 * A bar advertising a mode that does not exist is worse than a bar with three entries.
 */
(function (global) {
    'use strict';

    /* The ids are the view ids the panel has always used, not new ones: a mode IS one of
       the existing views, read correctly. Anything not in this list is a shelf. */
    const IDS = ['conversation', 'code', 'terminal'];
    const LABELS = { conversation: 'Chat', code: 'Code', terminal: 'Terminal' };

    /* The mode in force. It is not the same as the view on screen: opening Notes to look
       something up does not stop you being in Code, and the strip goes on saying what is
       about to answer when you go back. That is the whole distinction this file exists to
       draw, so it is kept as its own value rather than read off the visible view. */
    let current = 'conversation';

    function isMode(id) {
        return IDS.includes(id);
    }

    /* A count with its noun, because "1 tools" is the kind of detail that makes a careful
       strip look careless. */
    function plural(n, one, many) {
        return `${n} ${n === 1 ? one : many}`;
    }

    /* What Chat brings. The model is whatever the picker's trigger says -- it already says
       "Auto" where Auto is deciding, and reading it rather than the stored setting is what
       keeps the strip and the picker from ever disagreeing (see currentModelLabel in
       app.js, which reads it for the same reason). */
    function chat(facts) {
        const catalog = facts.tools || null;
        const settings = facts.settings || {};
        const on = catalog ? catalog.enabled === true : settings.tools_enabled === true;
        const list = (catalog && Array.isArray(catalog.tools)) ? catalog.tools : [];
        const mutating = list.filter((t) => t && t.mutating).length;
        const always = (catalog && Array.isArray(catalog.always_allowed))
            ? catalog.always_allowed.length
            : 0;

        let tools = 'off';
        if (on && list.length) {
            tools = `${list.length} available`;
            if (mutating) tools += `, ${plural(mutating, 'of them changes', 'of them change')} things`;
            /* The web switch earns words rather than a number: it is the one that decides
               whether a turn can leave this machine at all. */
            if (settings.web_search_enabled === false) tools += ', no web';
        } else if (on) {
            tools = 'on';
        }

        let acting = 'answers from the conversation alone';
        if (on && mutating) {
            acting = 'asks before each change';
            if (always) acting += `, except ${always} you always allow`;
        } else if (on) {
            acting = 'reads only';
        }

        return {
            model: facts.companionModel || 'no model chosen',
            tools,
            acting,
            where: '',
        };
    }

    /* What Code brings. Everything here comes out of the effective-permissions report,
       which is the same source the Permissions pane draws -- so if the strip says it may
       run commands, the pane says so too, or one of them is wrong about the other. */
    function code(facts) {
        const advice = facts.codeAdvice || null;
        const report = facts.codeEffective || null;

        let model = 'no coding model downloaded yet';
        if (advice && advice.model_installed && advice.model) model = advice.model;
        else if (advice && advice.model) model = `none yet — ${advice.model} suits this machine`;

        const rows = (report && Array.isArray(report.rows)) ? report.rows : [];
        const act = (key) => {
            const row = rows.find((r) => r && r.key === key);
            return row ? row.action : null;
        };

        /* Five capabilities, in the order they escalate, under the shortest word that is
           still true. The report has three more rows -- the engine's own model, whether a
           command may reach the network, whether anything outside the project is in
           range -- and none of them is a tool: two qualify a tool that is already listed
           and the third is a question about where, which this line answers separately.
           The Permissions pane is the full list, and this is a summary that says so by
           being one line. */
        const WORDS = [
            ['read', 'read'],
            ['edit', 'edit'],
            ['run', 'run'],
            ['github', 'github'],
            ['web', 'internet'],
        ];
        const allowed = WORDS.filter(([key]) => act(key) === 'allow').map(([, word]) => word);
        /* Running with the network open is a different thing from running, and the
           difference is the whole of what the sandbox is for. */
        const i = allowed.indexOf('run');
        if (i >= 0 && act('network') === 'allow') allowed[i] = 'run with network';
        const asked = rows.filter((r) => r && r.action === 'ask').length;

        let tools = allowed.length ? allowed.join(', ') : 'none granted';
        if (asked) tools += `, ${asked} on request`;

        /* `level_title` is null until the operator has answered the autonomy question, and
           a strip that says nothing there reads as "unlimited" to anyone who does not know
           the app. Say the state instead. */
        const acting = (report && report.level_title)
            ? report.level_title
            : 'no autonomy level chosen yet';

        const root = (report && report.root) || (facts.settings || {}).code_workspace_root || '';
        let where = root ? String(root) : 'no project folder yet';
        if (root && act('folders') === 'allow') where += ', and outside it';

        return { model, tools, acting, where };
    }

    /* The terminal is a mode with no model, and saying so is the point of putting it on the
       same bar: it is where your attention already is when a command comes out of Code, and
       nothing answers in it. The hand-off types the command and stops; it has never been
       able to press Return, and that is a property of the mode worth stating where the
       other two state theirs. */
    function terminal() {
        return {
            model: 'none — your shell',
            tools: 'none',
            acting: 'types a command in, never presses Return',
            where: '',
        };
    }

    /* Pure: facts in, four strings out. Everything that reads a server or a DOM node is the
       caller's job, so what the strip says for a given set of facts can be reasoned about
       without a running app. */
    function describe(which, facts) {
        const f = facts || {};
        if (which === 'code') return code(f);
        if (which === 'terminal') return terminal();
        return chat(f);
    }

    function fill(id, text) {
        const node = global.document.getElementById(id);
        if (node) node.textContent = text;
    }

    function paint(facts) {
        const said = describe(current, facts || {});
        fill('mode-strip-mode', LABELS[current] || current);
        fill('mode-strip-model', said.model);
        fill('mode-strip-tools', said.tools);
        fill('mode-strip-acting', said.acting);
        const where = global.document.getElementById('mode-strip-where');
        if (where) {
            where.textContent = said.where ? `in ${said.where}` : '';
            where.classList.toggle('hidden', !said.where);
        }
        return said;
    }

    global.A1Modes = {
        ids: () => [...IDS],
        label: (id) => LABELS[id] || id,
        isMode,
        active: () => current,
        /* Stamped on <html> so the stylesheet can answer "which mode is this" without a
           class on a dozen nodes -- the same way shell.js stamps which shell this is. The
           studio's model trigger uses it to get out of the way in a mode it does not speak
           for, which is half of the confusion this bar was built to end. */
        setActive(id) {
            if (!isMode(id)) return current;
            current = id;
            try {
                global.document.documentElement.dataset.mode = current;
            } catch (e) {
                /* A window that cannot be stamped still switches; only the CSS hooks go. */
            }
            return current;
        },
        describe,
        paint,
    };

    try {
        global.document.documentElement.dataset.mode = current;
    } catch (e) {
        /* Nothing to do: paint() still works and the bar still switches. */
    }
}(window));

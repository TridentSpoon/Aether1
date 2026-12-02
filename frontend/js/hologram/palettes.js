/**
 * The colour presets, and the palette the avatar renderer reads.
 *
 * A theme is two independent things: a *mode*, which decides the chrome (Cyberpunk keeps the
 * scanlines, corner brackets and neon glow; Solar and Eclipse are flat window shells), and
 * three colours:
 *
 *   background -- the ground everything sits on. Stable: changing an accent never moves it.
 *   main       -- the primary colour. Headings, borders, gauges, the avatar's body.
 *   highlight  -- the companion that keeps the primary from being the only colour on screen.
 *
 * A preset is just a named bundle of those four values, so every preset below could equally
 * have been typed into the three colour pickers by hand -- which is the point: there is no
 * privileged set of themes any more, only starting points.
 *
 * `mid` is the tone between main and highlight. Avatars use it for their middle depth layer,
 * and it is spelled out for these presets rather than computed because these six were tuned
 * by eye first; theme.js computes it for colours that were not.
 */
const THEME_PRESETS = [
    { id: 'halcy',      label: 'Cyan',    mode: 'cyberpunk', background: '#040711', main: '#00f0ff', highlight: '#b026ff', mid: '#00a2ff' },
    { id: 'nexus',      label: 'Green',   mode: 'cyberpunk', background: '#010c04', main: '#00ff66', highlight: '#00ffaa', mid: '#00cc55' },
    { id: 'arx-limes',  label: 'Amber',   mode: 'cyberpunk', background: '#0e0600', main: '#ffaa00', highlight: '#ff3300', mid: '#ff5500' },
    { id: 'arx-logos',  label: 'Magenta', mode: 'cyberpunk', background: '#0b0214', main: '#e024c3', highlight: '#ff00ff', mid: '#9d00ff' },
    { id: 'arx-locas',      label: 'Azure',    mode: 'cyberpunk', background: '#00060e', main: '#0088ff', highlight: '#00ffee', mid: '#0066cc' },
    { id: 'arx-legionare',  label: 'Ember',    mode: 'cyberpunk', background: '#0e0300', main: '#ff3311', highlight: '#ffaa00', mid: '#cc2200' },
    { id: 'arx-loregenda',  label: 'Indigo',   mode: 'cyberpunk', background: '#020414', main: '#3355ff', highlight: '#66aaff', mid: '#2244cc' },
    { id: 'arx-lyksaum',    label: 'Teal',     mode: 'cyberpunk', background: '#000e0c', main: '#00ddcc', highlight: '#66ffee', mid: '#00aa99' },
    { id: 'arx-lexico',     label: 'Frost',    mode: 'cyberpunk', background: '#040a0e', main: '#aaddff', highlight: '#ffffff', mid: '#77bbee' },
    { id: 'arx-lucre',      label: 'Bullion',  mode: 'cyberpunk', background: '#0e0a00', main: '#ffcc00', highlight: '#33ff88', mid: '#ccaa00' },
    { id: 'arx-lkemi',      label: 'Violet',   mode: 'cyberpunk', background: '#0a0014', main: '#cc33ff', highlight: '#ff66cc', mid: '#9922cc' },
    { id: 'red',        label: 'Crimson', mode: 'cyberpunk', background: '#0d0204', main: '#ff1133', highlight: '#00f0ff', mid: '#0066ff' },
    { id: 'night-city', label: 'Night',   mode: 'cyberpunk', background: '#0a0a06', main: '#fcee0a', highlight: '#ff003c', mid: '#00e5ff' },
    { id: 'solar',      label: 'Daylight', mode: 'solar',    background: '#f3f3f3', main: '#0067c0', highlight: '#8764b8', mid: '#005a9e' },
    { id: 'eclipse',    label: 'Midnight', mode: 'eclipse',  background: '#202020', main: '#60cdff', highlight: '#b4a0ff', mid: '#4cc2ff' },
    /* The three later shells. Each is a mode of its own rather than a palette, because what
       makes them what they are is as much the chrome -- the serif, the hard corner, the
       hard-offset shadow -- as the colours; and each therefore ships the one palette it was
       drawn with, the way Daylight and Midnight do.

       Goth is the dark one: a near-black with a violet cast, oxblood, and bone for the
       companion. Steampunk is walnut, brass and the green of patinated copper. Retro is the
       light one: aged paper, rust and a deep teal, the four colours a 1980s manual was
       printed in. */
    { id: 'goth',       label: 'Goth',       mode: 'goth',       background: '#120d16', main: '#c8415a', highlight: '#c9b3d6', mid: '#8e4f72' },
    { id: 'steampunk',  label: 'Brass',      mode: 'steampunk',  background: '#1e1610', main: '#c89246', highlight: '#8fbfae', mid: '#a6763a' },
    /* Steampunk's other three metals. Unlike the cyberpunk presets these are drawn *for* a
       shell rather than borrowed by it, so each brings its own ground: pewter wants a cool
       charcoal and emerald a green-black, and either of them on walnut is the wrong machine.
       A palette from another shell still hands over its accents only -- see renderThemePalette
       in app.js, and groundAllowedFor in theme.js, which is what lets these grounds survive
       a reload in a mode whose ground is otherwise fixed. */
    { id: 'steampunk-pewter',     label: 'Pewter & Cobalt', mode: 'steampunk', background: '#17191d', main: '#aab4bd', highlight: '#74a2ea', mid: '#8a9fc4' },
    { id: 'steampunk-orichalcum', label: 'Orichalcum',      mode: 'steampunk', background: '#1d120d', main: '#cc7442', highlight: '#dcb463', mid: '#bf8a4a' },
    { id: 'steampunk-emerald',    label: 'Emerald & Gold',  mode: 'steampunk', background: '#101a14', main: '#d4af37', highlight: '#3fae7a', mid: '#9c8c45' },
    { id: 'retro',      label: 'Retro',      mode: 'retro',      background: '#e8dcc0', main: '#953c13', highlight: '#15584f', mid: '#6b4a1a' }
];

const THEME_PRESETS_BY_ID = {};
THEME_PRESETS.forEach((preset) => { THEME_PRESETS_BY_ID[preset.id] = preset; });

/* What the avatar renderer and every avatar plugin actually read: hex (main), hex2 (mid),
   hex3 (highlight) and r/g/b (main again, as three 0..1 floats, for per-vertex colour
   buffers). That contract is documented in avatar-template.js and third-party avatar files
   depend on it, so it is built from the presets rather than replaced by them.
   theme.js produces the same shape for colours picked by hand -- see paletteFor(). */
function themePaletteFrom(main, mid, highlight) {
    const channel = (hex, at) => parseInt(hex.slice(at, at + 2), 16);
    return {
        r: channel(main, 1) / 255,
        g: channel(main, 3) / 255,
        b: channel(main, 5) / 255,
        hex: parseInt(main.slice(1), 16),
        hex2: parseInt(mid.slice(1), 16),
        hex3: parseInt(highlight.slice(1), 16)
    };
}

const THEME_PALETTES = {};
THEME_PRESETS.forEach((p) => {
    THEME_PALETTES[p.id] = themePaletteFrom(p.main, p.mid, p.highlight);
});
/* Aliases kept from when these were theme names rather than colour presets: a saved setting,
   a persona switch or somebody's avatar file may still ask for either of them. */
THEME_PALETTES.crimson = THEME_PALETTES.red;
THEME_PALETTES.matrix = THEME_PALETTES.nexus;

/* `const` at the top level of a classic script does not become a property of window, and
   theme.js is a separate script that needs to read these. Published deliberately rather than
   by switching to `var` and hoping. */
window.THEME_PRESETS = THEME_PRESETS;
window.THEME_PRESETS_BY_ID = THEME_PRESETS_BY_ID;
window.THEME_PALETTES = THEME_PALETTES;
window.themePaletteFrom = themePaletteFrom;

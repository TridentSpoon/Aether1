# Walzer, vendored

The soundtrack engine. Upstream: https://github.com/DominikScholz/walzer — MIT, Dominik
Scholz, version 0.2.0 at commit `45fb9de26cd9ab716c5fda67b9acb0ff6dddb4ea` (2026-12-11).

| File | What it is | Where it came from upstream |
| --- | --- | --- |
| `index.js` | the library: the Player, the score loader, the engine wrapper | `npm run build:lib` → `dist-lib/index.js` |
| `engine/music-engine.wasm` | the Rust engine the music is rendered by | `public/engine/music-engine.wasm` |
| `engine/worklet.js` | the AudioWorklet the engine runs inside | `public/engine/worklet.js` |
| `LICENSE` | Walzer's MIT licence | `LICENSE` |

**What is ours and not upstream's:** `compile.mjs` and `render.mjs`, the two scripts
`src-tauri/src/tools/compose.rs` runs under `node` inside the sandbox -- one turns a song's
text into a score, the other drives the engine over a score and writes a WAV. Upstream's own
command line does both and confines neither; its docs say so. Keep them here, beside the
engine they drive, because the sandbox is handed exactly one folder and that is this one.

**What is deliberately not here: the sounds.** Upstream ships 20 MB of recordings, and
Walzer's default is to fetch the rest from its own repository at runtime. AETHER1 ships none
of them and reaches none of them: every note in `frontend/soundtrack/` is a synthesiser or
one of Walzer's own MIT synth presets, so the engine needs no file beyond the three above.
`scripts/check_soundtrack_offline.sh` fails the build if that ever stops being true, and
`frontend/js/soundtrack.js` points the loader at a folder of ours rather than at Walzer's
default, so a mistake is a missing file and not an outbound request.

**Updating it.** Clone upstream at the version you want, `npm ci && npm run build:lib`, copy
the four files above, then recompile every score in `frontend/soundtrack/` from its
`.music.js` source and listen to them: Walzer's own docs say the language is experimental
and that its notation and function names change between versions.

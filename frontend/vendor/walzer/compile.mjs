// Turns a song's text into a score, in a box with nothing in it.
//
//   node compile.mjs <source.music.js> <out.score.json>
//
// Run by tools/compose.rs inside the sandbox, never by the window. Walzer's own `evaluate`
// runs a song with `new Function` -- their comment says it plainly: "which is no sandbox" --
// and their editor answers that with an opaque-origin iframe, while their command line, the
// path an agent actually uses, answers it with nothing at all and their docs say so. Here
// the answer is AETHER1's own: bubblewrap, no network, no part of the disk but this one
// folder. That is the whole reason this is a file run under node and not a function in the
// page: the page is where the consent model lives, and a song is something a model wrote.
//
// Everything it has to say goes to stdout as one JSON object, so the caller never has to
// read a log. Nothing else is printed.
import { readFileSync, writeFileSync } from "node:fs";

const [source, out] = process.argv.slice(2);

function say(report) {
  process.stdout.write(JSON.stringify(report));
  process.exit(report.ok ? 0 : 1);
}

if (!source || !out) say({ ok: false, error: "usage: compile.mjs <source> <out>" });

let walzer;
try {
  walzer = await import(new URL("./index.js", import.meta.url));
} catch (error) {
  say({ ok: false, error: `the engine could not be loaded: ${error.message || error}` });
}

let text;
try {
  text = readFileSync(source, "utf8");
} catch (error) {
  say({ ok: false, error: `the song could not be read: ${error.message || error}` });
}

let program;
try {
  program = walzer.evaluate(text);
} catch (error) {
  // An EvaluationError already carries its line: "Line 3: sound(...).revreb is not a
  // function". Passed through as written, because that sentence is the whole value of
  // this step to whoever is writing the song.
  say({ ok: false, error: String(error.message || error), stage: "reading the song" });
}

let result;
try {
  result = walzer.compileProgram(program);
} catch (error) {
  say({ ok: false, error: String(error.message || error), stage: "compiling the song" });
}

const invalid = walzer.validateScore(result.score);
if (invalid.length) {
  say({ ok: false, error: invalid.join("; "), stage: "checking the score" });
}

// The rule the soundtrack keeps: a synthesiser note is made out of nothing, a sampled one
// has to be fetched, and nothing AETHER1 plays may need fetching. Refused here rather than
// at playback so the answer comes back while the song is still being written.
const assets = Object.keys(result.score.assets ?? {});
const needs = [...new Set([...(result.needs ?? []), ...assets])];
if (needs.length) {
  say({
    ok: false,
    stage: "checking the sounds",
    error:
      `this song needs recordings that are not on this machine: ${needs.slice(0, 6).join(", ")}. ` +
      "Use a synthesiser or one of Walzer's synth presets instead: sine, triangle, sawtooth, " +
      "square, pulse, supersaw, white, pink, brown, keys, bell, bass, sub, lead, pluck, pad, " +
      "kickSynth, snareSynth, hatSynth, clap.",
  });
}

try {
  writeFileSync(out, JSON.stringify(result.score));
} catch (error) {
  say({ ok: false, error: `the score could not be written: ${error.message || error}` });
}

say({
  ok: true,
  title: result.score.title ?? null,
  bpm: result.score.bpm ?? null,
  bars: result.score.bars ?? null,
  seconds: result.score.seconds ?? null,
  tracks: (result.score.tracks ?? []).length,
  notes: (result.score.events ?? []).length,
  warnings: [...(program.warnings ?? []), ...(result.warnings ?? [])],
});

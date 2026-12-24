// Renders a compiled score to audio, in a box with nothing in it.
//
//   node render.mjs <in.score.json> <out.wav> [repeats]
//
// Run by tools/compose.rs inside the sandbox, never by the window, for the same reason
// compile.mjs is: the engine is a WebAssembly module and the window's content security
// policy only lets it exist inside an AudioWorklet, where there is no file to write to.
// Here the engine is driven directly -- `music_new`, `music_load`, then `music_render` in a
// loop -- which is what the AudioWorklet does once per 128 frames, only as fast as the
// machine can and with the result going to a file instead of a sound card.
//
// Nothing is downloaded and nothing is fetched: a score with recordings in it is refused,
// the same refusal compile.mjs makes, because the samples are not vendored.
//
// Everything it has to say goes to stdout as one JSON object. Nothing else is printed.
import { readFileSync, writeFileSync } from "node:fs";

const SAMPLE_RATE = 48000;
// Frames per call. The engine's own output view is 4096 frames of stereo; the worklet asks
// for 128 because that is an audio quantum, and nothing here is in a hurry.
const BLOCK = 1024;
// Longest render accepted. A song is a loop of a few bars; a quarter of an hour of audio is
// a mistake in `repeats`, and the file it would write is 150 MB.
const MAX_SECONDS = 900;
// How long a song that ends is followed past its last note, while anything is still
// sounding: reverb and echo tails outlive the note that fed them.
const MAX_RING = 8;

const [input, out, repeatsArg] = process.argv.slice(2);

function say(report) {
  process.stdout.write(JSON.stringify(report));
  process.exit(report.ok ? 0 : 1);
}

if (!input || !out) say({ ok: false, error: "usage: render.mjs <score> <out.wav> [repeats]" });

const repeats = repeatsArg === undefined ? 1 : Number(repeatsArg);
if (!Number.isInteger(repeats) || repeats < 1 || repeats > 60) {
  say({ ok: false, error: "repeats is a whole number from 1 to 60" });
}

let score;
try {
  score = JSON.parse(readFileSync(input, "utf8"));
} catch (error) {
  say({ ok: false, error: `the score could not be read: ${error.message || error}` });
}

if (score && score.assets && Object.keys(score.assets).length) {
  say({
    ok: false,
    error:
      "this song uses recordings, and none are on this machine: recompose it with the synth " +
      "presets (kickSynth, snareSynth, hatSynth, clap) so that it can be rendered offline.",
  });
}

const seconds = Number(score?.seconds);
if (!Number.isFinite(seconds) || seconds <= 0) {
  say({ ok: false, error: "the score does not say how long it is" });
}
if (seconds * repeats > MAX_SECONDS) {
  say({
    ok: false,
    error: `${(seconds * repeats).toFixed(0)} seconds of audio is past the ${MAX_SECONDS}-second limit`,
  });
}

let engine;
try {
  const wasm = readFileSync(new URL("./engine/music-engine.wasm", import.meta.url));
  const { instance } = await WebAssembly.instantiate(wasm, {});
  engine = instance.exports;
} catch (error) {
  say({ ok: false, error: `the engine could not be loaded: ${error.message || error}` });
}

const handle = engine.music_new();
{
  const json = new TextEncoder().encode(JSON.stringify(score));
  const ptr = engine.music_alloc(json.length);
  new Uint8Array(engine.memory.buffer, ptr, json.length).set(json);
  const result = engine.music_load(handle, ptr, json.length, SAMPLE_RATE);
  engine.music_free(ptr, json.length);
  if (result !== 0) {
    const chars = new Uint8Array(
      engine.memory.buffer,
      engine.music_error_ptr(handle),
      engine.music_error_len(handle),
    );
    const message = new TextDecoder().decode(chars);
    engine.music_destroy(handle);
    say({ ok: false, error: message || "the engine refused the score", stage: "loading the score" });
  }
}

// A looping song never ends on its own, so the length asked for is exactly what is written:
// rendering past it would play the song again rather than let it fade. One that ends is
// followed past its last note while anything is still sounding.
const looping = !!engine.music_looping?.(handle);
const written = Math.round(seconds * SAMPLE_RATE) * repeats;
const ring = looping ? 0 : Math.round(MAX_RING * SAMPLE_RATE);

const left = new Float32Array(written + ring);
const right = new Float32Array(written + ring);
let frames = 0;
let peak = 0;
let sum = 0;

while (frames < written + ring) {
  const want = Math.min(BLOCK, written + ring - frames);
  const ptr = engine.music_render(handle, want);
  if (!ptr) break;
  const block = new Float32Array(engine.memory.buffer, ptr, want * 2);
  for (let i = 0; i < want; i++) {
    const l = block[i * 2];
    const r = block[i * 2 + 1];
    if (!Number.isFinite(l) || !Number.isFinite(r)) {
      engine.music_destroy(handle);
      say({
        ok: false,
        error: `the engine produced something that is not a number ${(frames / SAMPLE_RATE).toFixed(2)} seconds in`,
        stage: "rendering",
      });
    }
    left[frames + i] = l;
    right[frames + i] = r;
    const loud = Math.max(Math.abs(l), Math.abs(r));
    if (loud > peak) peak = loud;
    sum += l * l + r * r;
  }
  frames += want;
  // Past the written length only while something is still sounding.
  if (frames >= written && !engine.music_active_voices(handle)) break;
}
engine.music_destroy(handle);

if (frames === 0) say({ ok: false, error: "the engine rendered nothing", stage: "rendering" });

const rms = Math.sqrt(sum / (frames * 2));
if (peak === 0) {
  say({
    ok: false,
    error:
      "the render is silent from end to end. The notes compiled, so this is usually a master " +
      "gain of 0 or every track muted.",
    stage: "rendering",
  });
}

// A mix over full scale would clip sample by sample, which is audible as crackle and is not
// what the song says. It is turned down whole instead, and the report says so, because the
// alternative is handing the operator a file that sounds broken.
const trim = peak > 1 ? 1 / peak : 1;

// 16-bit stereo PCM: the one WAV shape every player and every phone opens.
const bytes = frames * 4;
const buffer = Buffer.alloc(44 + bytes);
buffer.write("RIFF", 0, "ascii");
buffer.writeUInt32LE(36 + bytes, 4);
buffer.write("WAVE", 8, "ascii");
buffer.write("fmt ", 12, "ascii");
buffer.writeUInt32LE(16, 16);
buffer.writeUInt16LE(1, 20); // PCM
buffer.writeUInt16LE(2, 22); // stereo
buffer.writeUInt32LE(SAMPLE_RATE, 24);
buffer.writeUInt32LE(SAMPLE_RATE * 4, 28); // byte rate
buffer.writeUInt16LE(4, 32); // block align
buffer.writeUInt16LE(16, 34);
buffer.write("data", 36, "ascii");
buffer.writeUInt32LE(bytes, 40);
for (let i = 0; i < frames; i++) {
  const l = Math.max(-1, Math.min(1, left[i] * trim));
  const r = Math.max(-1, Math.min(1, right[i] * trim));
  buffer.writeInt16LE(Math.round(l * 32767), 44 + i * 4);
  buffer.writeInt16LE(Math.round(r * 32767), 46 + i * 4);
}

try {
  writeFileSync(out, buffer);
} catch (error) {
  say({ ok: false, error: `the audio could not be written: ${error.message || error}` });
}

say({
  ok: true,
  seconds: Number((frames / SAMPLE_RATE).toFixed(3)),
  frames,
  bytes: buffer.length,
  sample_rate: SAMPLE_RATE,
  channels: 2,
  repeats,
  looping,
  peak: Number(peak.toFixed(4)),
  rms: Number(rms.toFixed(5)),
  turned_down: trim < 1 ? Number((1 / trim).toFixed(3)) : 0,
});

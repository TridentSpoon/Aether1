---
name: walzer-song
description: >-
  How to write a piece of music for AETHER1 with compose_song. Read this before writing a
  song, every time: the language is Walzer's, it is not Tidal, Strudel, Sonic Pi or any
  other live-coding language you may have seen, and its notation and function names change
  between versions. Covers the shape of a song, the notation strings, the sounds that work
  on this machine, and the mistakes that get a song refused.
---

# Writing a song

The operator can play what you write. A song is a few lines of JavaScript: short notation
strings for the notes, plain method calls for the sound. You send it to `compose_song`,
which compiles it **in the sandbox** and saves it if it is good. If it is not, you get the
reason with its line number and can send a corrected one.

## Do not write one from memory

This language is Walzer's own. Its author says it directly: the notation inside the strings
and the function names are experimental, they change between versions, and **code written
for any similar environment does not run here**. If you reach for `n("0 2 4")`, `s("bd sd")`,
`.room(0.5).orbit(1)`, `stut`, `jux`, `off`, `sometimesBy` or anything else you half
remember, it will fail. Read the reference files below for what you are actually using.

## A whole song

```js
const changes = "<Cm9 Abmaj7 Ebmaj7 Fm7>";

const pad = chord(changes).voicing().sound("pad")
  .gain(0.04).attack(1.4).release(2.4).lpf(1400).room(0.4, 3);
const bass = chord(changes).rootNotes(1).struct("x ~ x [~ x]").sound("bass")
  .gain(0.09).release(0.3).lpf(600);
const kick = note("c1 ~ c1 ~").sound("kickSynth").gain(0.16).release(0.25);
const lead = degree("<0 ~ 3 2>").scale("C5:minor").sound("lead")
  .gain(0.03).release(1.2).room(0.4, 3);

song({ title: "Night shift", bpm: 92, bars: 4 },
  { pad, 0.35: { bass, kick }, 0.75: { lead } });
```

Seven things in that, and they are the whole shape:

1. **No import line and no `export`.** Every name of the language is already in scope, and
   `song(...)` on its own at the end is the song. (Walzer's own docs show
   `export default song(...)`; here it is just `song(...)`.)
2. **One constant per track**, named for what it is. The name is what the operator sees.
3. **A string is one bar** and starts again in the next. `<a b>` moves on by one item per
   bar, so a four-item `<...>` over `bars: 4` is a four-bar progression.
4. **Write the chords once** and let the bass and the melody follow them, as `changes` does
   here.
5. **The numbers in `song()`'s second argument are intensity layers.** A track written
   directly always plays; `0.35: { ... }` joins once AETHER1's intensity reaches 0.35 and
   fades back out below it. On this machine the intensity is the processor's load, lifted
   while the companion is answering — so put the quiet bed at the top level, the pulse at
   about 0.35 and anything insistent at 0.75 or above.
6. **Keep the gains low.** This plays under a desktop, not in headphones. `0.02`–`0.05` for
   pads and leads, up to `0.18` for a kick. The six mode scores in the app land at about
   −36 dBFS; aim there.
7. **Four bars is usually enough**, and it must loop: write the end so it leads back into
   the start.

## The sounds, which is where songs get refused

Read `reference/sounds.md` before choosing any sound. The short version: `bd`, `sd`, `hh`,
`cp`, `kick`, `snare`, `hat`, `piano`, `grand` and every General MIDI name are
**recordings**, they are not on this machine, and a song that uses one is refused. Use the
synth presets — `kickSynth`, `snareSynth`, `hatSynth`, `clap`, `keys`, `bell`, `bass`,
`sub`, `lead`, `pluck`, `pad` — or a raw wave.

## The reference

Read the one you need, with `read_file`, in the folder this file is in:

| File | What is in it |
| --- | --- |
| `reference/sounds.md` | **Read this one.** Which sounds work here and what to use instead of the ones that do not. |
| `reference/notation.md` | What goes inside the strings: `~`, `[a b]`, `<a b>`, `a*2`, `a@3`, `a(3,8)`, `a?` |
| `reference/parts.md` | `note`, `sound`, `degree`, `chord`, `stack`, and the methods for time, rhythm, pitch and layering |
| `reference/sound-methods.md` | `.gain`, `.adsr`, `.lpf`, `.room`, `.delay`, `.duck` and the rest |
| `reference/values.md` | `sine`, `saw`, `rand`, `perlin`, `curve()` — values that move while the song plays |
| `reference/the-song.md` | `song()`'s options, intensity layers, `.during()`, ducking |
| `reference/limits.md` | the hard limits: bars, tracks, notes, tempo |

Start with `sounds.md` and `the-song.md`. Open `parts.md` when you need a rhythm or a
voicing you do not already know how to write; it is the long one.

## Sending it

```
compose_song { "name": "night-shift", "source": "<the code>" }
```

`name` is lowercase letters, digits and hyphens — it is the filename. The operator approves
it on a card before it is saved, and they can then play it from Voice & Sound in Settings.

## When it comes back refused

The message says which stage failed and why. Fix that one thing and send it again; do not
start over.

- `Line 3: ... is not a function` — a method that does not exist in this language. Look it
  up in `reference/sound-methods.md` or `reference/parts.md`.
- `Line 4: "]" is missing` — a notation string that does not parse.
- `this song needs recordings that are not on this machine` — a sampled sound. See
  `reference/sounds.md`.
- `compiled with warnings` — it saved, but something was not understood: almost always a
  sound name the compiler replaced with a sine. Worth fixing even though it played.

## Handing it over as a file

A saved song plays inside AETHER1. `export_song` turns one into an audio file -- a WAV, and
an MP3 beside it when the machine has `ffmpeg` or `lame` -- which is what to call when the
operator wants to keep it, play it elsewhere or send it to somebody. It takes the name you
saved and, optionally, `repeats`: a song is a loop of a few bars, so a minute of music is the
same song several times through. The render happens on this machine and the file is written
beside the song; nothing is uploaded anywhere, and you cannot send it to anyone yourself --
tell the operator where it is.

## What not to do

- Do not write the score JSON by hand. Write the language; the compiler makes the score.
- Do not use `Math.random()` or `Date.now()`. A song must sound the same every time; use
  `rand` or `perlin` from `reference/values.md`, which are seeded.
- Do not write a chord out note by note when `chord("<Cm7 F7>")` says it. A song that
  arrives at several thousand bytes is nearly always this mistake.
- Do not claim a song sounds like anything. You cannot hear it. Say what you wrote — the
  tempo, the instruments, the shape — and let the operator judge the rest.

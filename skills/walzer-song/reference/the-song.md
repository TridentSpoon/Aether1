<!-- Extracted from Walzer's own language reference (docs/API.md), MIT, Dominik
Scholz, version 0.2.0 at commit 45fb9de. Kept as written upstream so that what it
says is what the compiler does. The notation and the function names are
experimental and change between versions: when the vendored engine is updated,
these files are re-extracted, not edited. -->

## The song

`song(options, tracks)`, once per file, is what the module exports:

| Option      | Meaning                                                                   |
| ----------- | ------------------------------------------------------------------------- |
| `title`     | shown in the editor and stored in the score                               |
| `bpm`       | beats per minute, four beats per bar (120 by default; 20 to 999)          |
| `bars`      | length of the loop in bars (8 by default; up to 1024)                     |
| `seed`      | fixes every random choice (1 by default)                                  |
| `loop`      | `false` plays the song once and then `tail` seconds (0–15) of ringing out |
| `polyphony` | the most voices that sound at once (1 to 256)                             |
| `each`      | a function every track goes through: `(track) => track.roomsize(3)`       |
| `master`    | the output stage, below                                                   |

`master` takes `gain` (default 1, up to 4), `dc` (a high-pass at 5 Hz, 0 turns it off),
`limiter` (`"soft"`, `"hard"` or `"none"`), `ceiling` (dBFS) and an optional `compressor`
with `threshold`, `ratio`, `knee`, `attack`, `release` and `makeup`. For a plain
output without that processing, use `master: { gain: 1, dc: 0, limiter: "none" }`.

### Intensity

A game or app sets an intensity from 0 to 1 while the song plays. In `song()`, a number
groups the tracks that join once the intensity reaches it; tracks written directly always
play. Layers stay in time while silent and fade in and out smoothly.

<!-- prettier-ignore -->
```js
import { chord, degree, song, sound } from "walzerjs";

const pad = chord("<Em7 Cmaj7>").voicing().sound("pad").gain(0.03);
const kick = sound("bd ~ bd ~");
const snare = sound("~ sd ~ [sd sd]").gain(0.5);
const lead = degree("7 [9 11] 12 ~").scale("E4:minor").sound("lead").gain(0.05);

export default song(
  { title: "Encounter", bpm: 132, bars: 4 },
  { pad, 0.35: { kick, snare }, 0.75: { lead } },
);
```

### Sections

`.during("0-8 16-24")` plays a track only in those bars of the loop (counted from 0, end
excluded; fractions work). The track keeps counting bars across the gaps, so its `<…>`
items stay aligned to song bars, and notes and echoes ring through a break. Several tracks
can share windows through a constant: `const groove = "2-8 10-16"`. A later `.during()`
replaces an earlier one. For a section that plays something else, write another part with
its own `.during()` and `stack()` the two.

### Ducking

`.duck(amount, release, by)` dips a track under the kick drums (`bd`, `kick…`, or a track
named `kick`), for the pumping of house and trance bass and pads: `.duck(0.5, 0.2)` lowers
it by half and recovers over 0.2 seconds. `by` names another track to duck under.

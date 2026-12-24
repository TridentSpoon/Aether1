<!-- Extracted from Walzer's own language reference (docs/API.md), MIT, Dominik
Scholz, version 0.2.0 at commit 45fb9de. Kept as written upstream so that what it
says is what the compiler does. The notation and the function names are
experimental and change between versions: when the vendored engine is updated,
these files are re-extracted, not edited. -->

## Values that change

Every setting takes a number, a notation string, a signal or (for a few) a list of numbers.
It is read when a note starts, and it always counts song bars, whatever `.fast()` and
`.slow()` do to the notes. "When a note starts" is its place in the rhythm of the part:
`.late()`, `.early()`, `.swing()` and `.nudge()` move the note afterwards and do not change
what it reads, and `.anchor()` is read where its chord starts. Notes that start together
read the same value, also from `rand` and `.prob()`: a chord stays or goes as a whole.

| Written as                            | The note gets                                               |
| ------------------------------------- | ----------------------------------------------------------- |
| `.gain(0.5)`                          | 0.5                                                         |
| `.gain("0.9 0.5")`                    | what the string holds when the note starts: one round a bar |
| `.room("<0 0.4>")`                    | 0 in even bars, 0.4 in odd ones                             |
| `.lpf(sine.slow(8).range(400, 2000))` | the signal's value at that moment                           |
| `.partials([1, 0.5, 0.25])`           | the list, for the settings that take one                    |

**Signals** move between 0 and 1, one round per bar:

| Signal       | Shape                                                               |
| ------------ | ------------------------------------------------------------------- |
| `sine`       | a sine wave, starting in the middle and rising                      |
| `saw`        | rises from 0 to 1, then starts again                                |
| `tri`        | rises over half a bar and falls back over the other half            |
| `square`     | 0 for the first half of a bar, 1 for the second                     |
| `rand`       | a new random number wherever a note starts, fixed by the `seed`     |
| `perlin`     | smooth random movement: a new level every bar, eased between them   |
| `curve([…])` | moves smoothly through the given values, one per bar; the ends hold |

| Signal method       | Does                                                              |
| ------------------- | ----------------------------------------------------------------- |
| `.range(low, high)` | scales 0…1 to low…high                                            |
| `.exp(low, high)`   | the same in equal ratios, as pitch and cutoff are heard           |
| `.slow(bars)`       | one round takes this many bars; `.fast(times)` that many a bar    |
| `.shift(bars)`      | starts this many bars later                                       |
| `.seed(key)`        | another stream of a random signal: `rand.seed(1)`, `rand.seed(2)` |
| `.map(value => …)`  | changes every value with a function                               |

<!-- prettier-ignore -->
```js
import { curve, note, perlin, rand, saw, song, sound } from "walzerjs";

// The filter opens over the eight bars; every hat sits somewhere else.
const bass = note("c2*8").sound("sawtooth").lpf(curve([300, 600, 2400]).slow(4)).gain(0.2);
const hats = sound("hh*16").pan(rand.range(0.3, 0.7)).gain(perlin.range(0.2, 0.5));
const rise = sound("white*16").hpf(saw.exp(400, 8000)).gain(0.05).during("7-8");

export default song({ bars: 8 }, { bass, hats, rise });
```

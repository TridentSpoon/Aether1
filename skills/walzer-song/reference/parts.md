<!-- Extracted from Walzer's own language reference (docs/API.md), MIT, Dominik
Scholz, version 0.2.0 at commit 45fb9de. Kept as written upstream so that what it
says is what the compiler does. The notation and the function names are
experimental and change between versions: when the vendored engine is updated,
these files are re-extracted, not edited. -->

## Parts

Four functions start a part from notation, and `stack()` joins parts:

| Function                  | Does                                                                                 |
| ------------------------- | ------------------------------------------------------------------------------------ |
| `note("c3 e3 [g3 c4]")`   | pitches by name or MIDI number; `.sound()` names what plays them                     |
| `sound("kick ~ snare ~")` | sounds by name: drums and other samples that need no pitch                           |
| `degree("0 2 4")`         | scale degrees, 0 the root; `.scale("C4:minor")` names the scale (default `C4:major`) |
| `chord("<Dm7 G7 Cmaj7>")` | chord symbols, in root position; `.voicing()` spreads them into a full voicing       |
| `stack(a, b, …)`          | several parts as one track                                                           |

A part is never changed: every method returns a new one, so a part can be kept in a constant
and used for several tracks. A note without `.sound()` plays a triangle wave. A method on a
`stack()` applies to each of its parts by itself: `.arp()` and `.struct()` read the notes of
one part, so write the notes of a chord in one string (`note("[c4, e4, g4]")`) to arpeggiate
them.

### Time

| Method                   | Does                                                                                             |
| ------------------------ | ------------------------------------------------------------------------------------------------ |
| `.fast(times)`           | fits `times` rounds of the notation into a bar                                                   |
| `.slow(times)`           | stretches one round over `times` bars                                                            |
| `.late(bars)`            | moves every note later; `.early(bars)` earlier. In a loop the notes wrap around                  |
| `.nudge(seconds)`        | moves each note by seconds: `.nudge(rand.range(0, 0.01))` loosens the timing                     |
| `.swing(amount, slices)` | cuts the bar into `slices` (4) and delays the second half of each by `amount` (0–1) of that half |
| `.during("0-8 16-24")`   | plays only in these bars (from 0, the end not included; fractions work)                          |

### Rhythm

| Method                    | Does                                                                      |
| ------------------------- | ------------------------------------------------------------------------- |
| `.struct("x ~ x x")`      | takes the rhythm from the string: each `x` plays what the part holds then |
| `.arp("0 2 1")`           | plays the notes that sound together one after the other, picked by number |
| `.mask("1 0 1 1")`        | keeps the notes that start where the string holds `1` (or `x`)            |
| `.ply(times)`             | repeats every note `times` times within its own length                    |
| `.rev()`                  | plays every bar backwards                                                 |
| `.prob(chance)`           | keeps each note with this chance (0 to 1)                                 |
| `.every(bars, part => …)` | in every `bars`-th bar, plays the changed part instead                    |
| `.off(bars, part => …)`   | adds a copy, `bars` later and changed by the function                     |
| `.superimpose(part => …)` | adds a changed copy on top                                                |

`.struct()`, `.arp()`, `.mask()`, `.ply()` and `.rev()` apply in the order written.
`.every()` counts the bars of the song: a note belongs to the bar it ends up in, also after
`.late()` or `.off()` moved it there.

### Pitch and chords

| Method                  | Does                                                                                                                                                      |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `.add(amount)`          | adds to the written values: semitones for `note()` and `chord()`, degrees for `degree()`                                                                  |
| `.transpose(semitones)` | moves the finished pitch by semitones                                                                                                                     |
| `.scale("C4:minor")`    | the scale `degree()` counts in: a root with its octave, a colon, the scale's name                                                                         |
| `.note("d2")`           | sets the pitch of a part made with `sound()`, or replaces the notes written                                                                               |
| `.voicing("full")`      | voices the chords of `chord()` under an anchor note (`c5`), each near the chord before; `"full"` is the default, also without a name (**Voicings** below) |
| `.anchor("c5")`         | the note a voicing stays next to; `"<b4 d5>"` gives one per bar                                                                                           |
| `.mode("below")`        | where a voicing sits: its top `"below"` the anchor, its bottom `"above"` it, or its `"root"` there                                                        |
| `.inversion(steps)`     | moves each chord up along its own notes: `1` turns c e g into e g c, `-1` into g c e; `"<0 1>"` gives one per bar                                         |
| `.rootNotes(octave)`    | only the bass note of each chord, in this octave (2 by default)                                                                                           |

Degrees go on above and below the octave (`7` is the octave of a seven-note scale, `-1` the
note under the root).

**Scales.** The names are those of [Tonal](https://github.com/tonaljs/tonal)'s scale
dictionary (110 scales, MIT). A name may hold spaces, as in `.scale("A3:harmonic minor")`,
and can also be written as one word (`harmonicMinor`, `minorPentatonic`, `wholeTone`):

`major pentatonic`, `major`, `minor`, `major blues`, `minor blues`, `melodic minor`, `harmonic minor`, `bebop`, `diminished`, `dorian`, `lydian`, `mixolydian`, `phrygian`, `locrian`, `ionian pentatonic`, `mixolydian pentatonic`, `ritusen`, `egyptian`, `neapolitan major pentatonic`, `vietnamese 1`, `pelog`, `kumoijoshi`, `hirajoshi`, `iwato`, `in-sen`, `lydian pentatonic`, `malkos raga`, `locrian pentatonic`, `minor pentatonic`, `minor six pentatonic`, `flat three pentatonic`, `flat six pentatonic`, `scriabin`, `whole tone pentatonic`, `lydian #5p pentatonic`, `lydian dominant pentatonic`, `minor #7m pentatonic`, `super locrian pentatonic`, `minor hexatonic`, `augmented`, `piongio`, `prometheus neapolitan`, `prometheus`, `mystery #1`, `six tone symmetric`, `whole tone`, `messiaen's mode #5`, `locrian major`, `double harmonic lydian`, `altered`, `locrian #2`, `mixolydian b6`, `lydian dominant`, `lydian augmented`, `dorian b2`, `ultralocrian`, `locrian 6`, `augmented heptatonic`, `dorian #4`, `lydian diminished`, `leading whole tone`, `lydian minor`, `phrygian dominant`, `neapolitan minor`, `neapolitan major`, `harmonic major`, `double harmonic major`, `hungarian minor`, `hungarian major`, `oriental`, `flamenco`, `todi raga`, `persian`, `enigmatic`, `major augmented`, `lydian #9`, `dorian b5`, `phrygian b4`, `mixolydian b2`, `lydian augmented #2`, `locrian bb7`, `lydian augmented dominant`, `locrian #2 b4`, `altered bb3`, `lydian #6`, `mixolydian augmented`, `aeolian #4`, `locrian dominant`, `ionian #2`, `ultralocrian bb3`, `lydian #2 #6`, `ultraphrygian`, `ionian augmented #2`, `locrian bb3 bb7`, `messiaen's mode #4`, `purvi raga`, `spanish heptatonic`, `bebop minor`, `bebop major`, `bebop locrian`, `minor bebop`, `ichikosucho`, `minor six diminished`, `half-whole diminished`, `kafi raga`, `messiaen's mode #6`, `composite blues`, `messiaen's mode #3`, `messiaen's mode #7`, `chromatic`.

Other names for the same scales: `pentatonic` (`major pentatonic`), `ionian` (`major`), `aeolian` (`minor`), `blues` (`minor blues`), `whole-half diminished` (`diminished`), `dominant` (`mixolydian`), `indian` (`mixolydian pentatonic`), `chinese` (`lydian pentatonic`), `minor seven flat five pentatonic` (`locrian pentatonic`), `vietnamese 2` (`minor pentatonic`), `kumoi` (`flat three pentatonic`), `messiaen's mode #1` (`whole tone`), `arabian` (`locrian major`), `super locrian` (`altered`), `diminished whole tone` (`altered`), `pomeroy` (`altered`), `half-diminished` (`locrian #2`), `aeolian b5` (`locrian #2`), `melodic minor fifth mode` (`mixolydian b6`), `hindu` (`mixolydian b6`), `lydian b7` (`lydian dominant`), `overtone` (`lydian dominant`), `phrygian #6` (`dorian b2`), `melodic minor second mode` (`dorian b2`), `superlocrian bb7` (`ultralocrian`), `superlocrian diminished` (`ultralocrian`), `locrian natural 6` (`locrian 6`), `locrian sharp 6` (`locrian 6`), `ukrainian dorian` (`dorian #4`), `romanian minor` (`dorian #4`), `altered dorian` (`dorian #4`), `lydian b3` (`lydian diminished`), `lydian augmented #6` (`leading whole tone`), `spanish` (`phrygian dominant`), `phrygian major` (`phrygian dominant`), `freygish` (`phrygian dominant`), `spanish gypsy` (`phrygian dominant`), `balinese` (`neapolitan minor`), `gypsy` (`double harmonic major`), `byzantine` (`double harmonic major`), `gypsy major` (`double harmonic major`), `major #5` (`major augmented`), `ionian augmented` (`major augmented`), `ionian #5` (`major augmented`), `mixolydian b9` (`mixolydian b2`), `lydian #2 #5` (`lydian augmented #2`), `lydian #5 b7` (`lydian augmented dominant`), `mixolydian #4 #5` (`lydian augmented dominant`), `half-diminished b4` (`locrian #2 b4`), `semilocrian b4` (`locrian #2 b4`), `superlocrian bb3` (`altered bb3`), `mixolydian #5` (`mixolydian augmented`), `locrian natural 3` (`locrian dominant`), `major #2` (`ionian #2`), `superlocrian bb3 bb7` (`ultralocrian bb3`), `phrygian b4 bb7` (`ultraphrygian`), `ionian #2 #5` (`ionian augmented #2`), `dominant diminished` (`half-whole diminished`), `messiaen's mode #2` (`half-whole diminished`).

Chord symbols are a root and a quality, with an optional bass note after a slash (`D/F#`):
`C`, `Cm`, `C5`, `C6`, `Cm6`, `C69`, `C7`, `Cmaj7`, `Cm7`, `CmM7`, `Cdim`, `Cdim7`, `Cm7b5`,
`Caug`, `Csus2`, `Csus4`, `C7sus4`, `Cadd9`, `Cmadd9`, `C9`, `Cmaj9`, `Cm9`, `C11`, `Cm11`,
`C13`, `C7b9`, `C7#9`, `C7#11` and `C7b13`. `C3:m7` gives the root its octave. Without
`.voicing()` a chord sounds in root position from octave 3, a slash bass below it.

**Voicings.** `.voicing()` spreads the notes of each chord by the voicing rules of
[Tonal](https://github.com/tonaljs/tonal) (`@tonaljs/voicing`, MIT), so a chord part sounds
full. `.voicing("rootless")` names another voicing:

| Name         | The notes                                                                                                                                                                 | `"<Dm7 G7 Cmaj7>"`                    |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| `"full"`     | the root at the bottom by itself (between `f2` and `e3` under the default anchor), and three voices over it (one more for each note a chord has beyond four). The default | d3 c4 f4 a4, g2 b3 d4 f4, c3 b3 e4 g4 |
| `"rootless"` | four voices without the root, with the ninth or thirteenth that suits the chord, as a pianist plays over a bass                                                           | f3 a3 c4 e4, f3 a3 b3 e4, e3 g3 b3 d4 |
| `"drop2"`    | four voices in close position with the second from the top an octave lower                                                                                                | d3 a3 c4 f4, d3 g3 b3 f4, c3 g3 b3 e4 |
| `"close"`    | every note of the chord once, right under the anchor                                                                                                                      | d4 f4 a4 c5, d4 f4 g4 b4, e4 g4 b4 c5 |

- **Where.** The notes lie between the anchor (`c5` unless `.anchor()` names another note)
  and two octaves under it, but not under `c3`, where chords turn to mud; only the root of
  a `"full"` voicing goes lower, down to `f2`, so the chord is wide on every root. An anchor below
  `c4` leaves the octave under it. `.mode("above")` turns this round: from the anchor up
  to two octaves over it, but not over `c6`. `.mode("root")` plays root position from the
  anchor up, whatever the voicing.
- **Movement.** Each chord takes the voicing nearest to the chord before it, so the voices
  move by small steps. In a looping song the first chord follows the last. `"close"` does
  not look back: it always sits right at its anchor.
- **Which notes.** `"full"`, `"drop2"` and `"close"` play only the notes the symbol names,
  a triad with one of them doubled. `"rootless"` adds a ninth or a thirteenth to a seventh
  chord: write `G7b9` or `G7b13` where the plain ones do not suit the key. A triad has no
  rootless voicing and keeps its own notes. A slash bass (`D/F#`) is left to the bass part
  (`.rootNotes()`), so every part can share one progression.
- A chord that has no voicing of the name asked for, or none in the range, is voiced
  `"full"`, and failing that `"close"`.
- `.inversion(steps)` moves a chord afterwards, voiced or in root position: every voice
  goes `steps` notes of the chord up, or down for a negative number.

Which notes a voicing picks may change between versions, like the notation.

Write the progression once, as a string, and give it to every part:

<!-- prettier-ignore -->
```js
import { chord, song } from "walzerjs";

const changes = "<Dm7 G7 Cmaj7 Am7>";

const keys = chord(changes).voicing().struct("x@3 x@3 x@2").sound("keys").gain(0.06);
const bass = chord(changes).rootNotes(2).struct("x ~ ~ x ~ x ~ x").sound("bass").gain(0.15);
const arp = chord(changes).voicing().anchor("e5").arp("0 1 2 3 2 1 2 3")
  .sound("pluck").gain(0.05);

export default song({ bpm: 84, bars: 4 }, { keys, bass, arp });
```

### Dynamics

| Method                       | Does                                                                       |
| ---------------------------- | -------------------------------------------------------------------------- |
| `.accent(factor)`            | scales each note's velocity: `.accent("1 .6 .8 .6")`                       |
| `.humanize(amount)`          | varies each note's velocity at random, by up to `amount` (0 to 1) below it |
| `.duck(amount, release, by)` | dips the part whenever the kick plays ([ducking](#ducking))                |
| `.set({ name: value })`      | sets score parameters by name ([sound methods](#sound-methods))            |

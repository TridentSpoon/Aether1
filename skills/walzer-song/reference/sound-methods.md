<!-- Extracted from Walzer's own language reference (docs/API.md), MIT, Dominik
Scholz, version 0.2.0 at commit 45fb9de. Kept as written upstream so that what it
says is what the compiler does. The notation and the function names are
experimental and change between versions: when the vendored engine is updated,
these files are re-extracted, not edited. -->

## Sound methods

Sound methods set how each note sounds. A method with several arguments sets several
parameters in order (`.adsr(0.01, 0.2, 0.5, 0.3)`, `.lpf(800, 4)`); an argument left out is
not set. Hover any method in the editor for its range and what it does, and drag the curve it
shows.

| Group            | Methods                                                                                                                                                                                  |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Source           | `.sound("sawtooth")`, `.variant(number)`, `.bank("name")`, `.unison(voices)`, `.detune(semitones)`, `.spread(amount)`, `.noise(amount)`                                                  |
| Waves            | `.pw(width, rate, sweep)`, `.pwrate(hz)`, `.pwsweep(depth)`, `.partials([…])`, `.phases([…])`                                                                                            |
| Level            | `.gain(level)` (default 0.8), `.velocity(amount)`, `.postgain(level)`, `.gate(factor)` (the note's length as a part of its step)                                                         |
| Envelope         | `.adsr(attack, decay, sustain, release)`, `.attack(seconds)`, `.decay(seconds)`, `.sustain(level)`, `.release(seconds)`, `.hold(seconds)`, `.transient(amount)`                          |
| Pitch            | `.speed(ratio)`, `.accelerate(amount)`, `.vib(hz, depth)`, `.vibmod(semitones)`, `.penv(semitones)`, `.pattack`, `.pdecay`, `.psustain`, `.prelease`, `.pcurve`, `.panchor`              |
| FM               | `.fm(amount, ratio)`, `.fmh(ratio)`, `.fmattack`, `.fmdecay`, `.fmsustain`, `.fmrelease`, `.fmenv("exp")`, `.fmwave("sine")`                                                             |
| Low-pass         | `.lpf(hz, resonance, envelope)`, `.lpq(resonance)`, `.lpenv(octaves)`, `.lpattack`, `.lpdecay`, `.lpsustain`, `.lprelease`, `.lprate(hz)`, `.lpsync(rounds)`, `.lpdepth(depth)`          |
| High-pass        | `.hpf(hz, resonance, envelope)`, `.hpq(resonance)`, `.hpenv(octaves)`, `.hpattack`, `.hpdecay`, `.hpsustain`, `.hprelease`                                                               |
| Band-pass        | `.bpf(hz, narrowness, envelope)`, `.bpq(narrowness)`, `.bpenv(octaves)`, `.bpattack`, `.bpdecay`, `.bpsustain`, `.bprelease`                                                             |
| Filter character | `.ftype("ladder")`, `.drive(amount)`, `.fanchor(amount)`, `.vowel("a")`, `.djf(amount)`                                                                                                  |
| Shaping          | `.shape(amount, level)`, `.distort(amount, level, "curve")`, `.crush(bits)`, `.coarse(factor)`, `.triode(amount)`, `.krush(amount)`, `.kcutoff(hz)`                                      |
| Modulation       | `.tremolo(hz, depth, skew, phase)`, `.tremolosync(rounds)`, `.tremolodepth(depth)`, `.phaser(hz, depth, center, sweep)`, `.phaserdepth`, `.phasercenter`, `.phasersweep`, `.chorus(mix)` |
| Samples          | `.begin(position)`, `.end(position)`, `.loop(1)`, `.loopBegin(position)`, `.loopEnd(position)`, `.cut(group)`                                                                            |
| Space            | `.pan(position)` (0 left, 1 right), `.bus(number)`, `.dry(level)`                                                                                                                        |
| Delay            | `.delay(send, time, feedback)`, `.delaytime(seconds)`, `.delayfeedback(amount)`, `.delaysync(bars)`                                                                                      |
| Reverb           | `.room(send, size)`, `.roomsize(size)`, `.roomfade(seconds)`, `.roomlp(hz)`, `.roomdim(hz)`, `.roompredelay(seconds)`                                                                    |

Delay and reverb belong to a **bus**: the tracks on one bus share one delay line and one
room, so give them the same `.roomsize()`, or put a track with another room on its own
`.bus(2)`. `song({ each: (track) => track.roomsize(3) }, …)` gives every track one hall.

The engine reads more parameters than have a method. `.set({ squiz: 2, sound: "hh", variant:
3 })` sets any of them by name; a name the compiler does not know warns. Parameter names
are whole words: there are no one-letter names.

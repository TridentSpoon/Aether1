<!-- Written for AETHER1, not extracted. Walzer's own §Sounds lists eight more families --
drum kits, a Kawai grand, orchestral percussion, vocal syllables, General MIDI soundfonts --
and every one of them is a recording that has to be fetched. `compose_song` refuses a song
that needs one, so a reference that listed them would be a reference to things that do not
work here. These are the ones that do. -->

# The sounds you can use

Every sound below is made by the engine out of nothing, so a song that uses only these
plays on a machine with no network and nothing downloaded. **Anything not on this page is
refused by `compose_song`** with the message "this song needs recordings that are not on
this machine".

The trap worth knowing: `bd`, `sd`, `hh`, `oh`, `cp`, `rim`, `kick`, `snare`, `hat`,
`crash`, `piano`, `grand` and the rest of the obvious names are all **recordings**. They
are in every example of this language you have ever seen. Use the synth presets instead —
the mapping is in the second table.

## Raw waves

`sine` · `triangle` · `sawtooth` · `square` · `pulse` · `supersaw` · `white` · `pink` ·
`brown`

A note with no `.sound()` plays a triangle wave.

## Presets: a wave with an envelope already on it

| Preset | For |
| --- | --- |
| `keys` | a soft keyboard, the default for chords |
| `bell` | struck and ringing; long `.release()` suits it |
| `bass` | a bass line |
| `sub` | the low fundamental under everything else |
| `lead` | a melody meant to be heard over the rest |
| `pluck` | short and bright; good for arpeggios |
| `pad` | slow to start, slow to fade; the bed of a song |
| `kickSynth` | the kick drum — **use this, not `bd` or `kick`** |
| `snareSynth` | the snare — **use this, not `sd` or `snare`** |
| `hatSynth` | the hi-hat — **use this, not `hh` or `hat`** |
| `clap` | a handclap — **use this, not `cp`** |

## What to write instead

| You would normally write | Write this |
| --- | --- |
| `sound("bd*4")` | `note("c1*4").sound("kickSynth")` or `sound("kickSynth*4")` |
| `sound("~ sd ~ sd")` | `sound("~ snareSynth ~ snareSynth")` |
| `sound("hh*8")` | `sound("hatSynth*8")` |
| `sound("~ cp ~ cp")` | `sound("~ clap ~ clap")` |
| `.sound("piano")` / `.sound("grand")` | `.sound("keys")` |
| `.sound("vibraphone")` / `.sound("marimba")` | `.sound("bell")` with a short `.release()` |
| `.sound("gm_...")` (any General MIDI name) | the nearest preset above |

## Shaping them

The whole of `reference/sound-methods.md` applies to these: filters, envelopes, FM,
distortion, delay, reverb and ducking are all the engine's own and need no files. A
synthesiser with `.lpf()`, `.adsr()` and `.room()` on it is where the character comes from,
not the preset name.

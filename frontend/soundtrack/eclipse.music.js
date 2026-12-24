// Eclipse — the dark mode. A long minor drone and a heartbeat under it.
const changes = "<Cm9 Abmaj7 Ebmaj7 Fm7>";

const drone = chord(changes).voicing("rootless").sound("pad")
  .gain(0.03).attack(2.4).release(3.2).lpf(1100).room(0.45, 4);
const sub = chord(changes).rootNotes(1).sound("sub")
  .gain(0.06).attack(0.4).release(1.8).lpf(260).slow(2);

const beat = note("c1 ~ ~ ~").sound("kickSynth").gain(0.18).release(0.3);
const tick = sound("~ hatSynth ~ ~").gain(0.07).hpf(4200).pan(0.7);

const voice = degree("<0 ~ 3 2>").scale("C5:minor").sound("lead")
  .gain(0.022).attack(0.6).release(2).lpf(2400).room(0.5, 4.5);

song({ title: "Eclipse", bpm: 68, bars: 4, master: { gain: 1.5, limiter: "soft" } },
  { drone, sub, 0.35: { beat, tick }, 0.75: { voice } });

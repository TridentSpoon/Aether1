// Goth — a cold room with a bell in it.
const changes = "<Dm Bbmaj7 Gm7 A7>";

const organ = chord(changes).voicing().sound("pad")
  .gain(0.03).attack(1.2).release(3).lpf(1300).room(0.55, 6).roomlp(2600);
const cello = chord(changes).rootNotes(2).sound("sawtooth")
  .gain(0.035).attack(0.8).release(2.2).lpf(900, 3).vib(4.5, 0.12).slow(2);

const bell = note("<d4 ~ a4 ~>").sound("bell")
  .gain(0.03).release(3.5).room(0.6, 7);
const floor = note("d1 ~ ~ ~").sound("kickSynth").gain(0.14).release(0.6).lpf(180);

const wail = degree("<5 ~ 7 6>").scale("D5:minor").sound("lead")
  .gain(0.02).attack(1).release(2.6).lpf(1900).room(0.6, 7).pan(0.6);

song({ title: "Goth", bpm: 62, bars: 4, master: { gain: 1.5, limiter: "soft" } },
  { organ, cello, 0.35: { bell, floor }, 0.75: { wail } });

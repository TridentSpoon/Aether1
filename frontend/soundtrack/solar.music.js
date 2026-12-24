// Solar — the daylight mode. Open fifths and a major seventh, nothing in a hurry.
const changes = "<Cmaj7 Fmaj9 Am7 Gsus4>";

const pad = chord(changes).voicing().sound("pad")
  .gain(0.035).attack(1.6).release(2.4).lpf(1800).room(0.35, 2.6);
const air = note("<c5 g4>").sound("sine")
  .gain(0.015).attack(2.2).release(3).slow(2).pan(0.65).room(0.4, 3);

const pulse = chord(changes).rootNotes(2).struct("x ~ ~ x")
  .sound("sub").gain(0.07).release(0.5).lpf(420);
const pluck = degree("0 ~ 4 ~ 7 ~ 4 ~").scale("C4:major").sound("pluck")
  .gain(0.03).gate(0.4).pan(0.35).delay(0.18, 0.375, 0.25).room(0.2, 2);

const lead = degree("<[7 9] [11 9]>").scale("C5:major").sound("bell")
  .gain(0.025).release(1.4).room(0.4, 3);

song({ title: "Solar", bpm: 84, bars: 4, master: { gain: 2.05, limiter: "soft" } },
  { pad, air, 0.35: { pulse, pluck }, 0.75: { lead } });

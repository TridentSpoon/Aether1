// Cyberpunk — neon. Detuned supersaws, a filter that never sits still.
const changes = "<Fm7 Dbmaj7 Bbm7 Eb7>";

const wash = chord(changes).voicing().sound("supersaw").unison(5).detune(0.22)
  .gain(0.055).attack(0.9).release(1.6).lpf(sine.range(600, 2600).slow(4)).room(0.3, 2.4);
const bass = chord(changes).rootNotes(1).struct("x ~ x [~ x]").sound("bass")
  .gain(0.09).release(0.22).lpf(700, 6).duck(0.4);

const kick = note("c1*4").sound("kickSynth").gain(0.16).release(0.2);
const hats = sound("hatSynth*8?.25").gain(0.05).hpf(6000).pan(saw.range(0.3, 0.7));
const clap = sound("~ clap ~ clap").gain(0.07);

const arp = degree("[0 3 7 10]%16").scale("F4:minor").sound("pluck")
  .gain(0.028).gate(0.3).delay(0.22, 0.1875, 0.4).pan(0.4);

song({ title: "Cyberpunk", bpm: 124, bars: 4, master: { gain: 0.62, limiter: "soft" } },
  { wash, 0.35: { bass, kick, hats }, 0.75: { clap, arp } });

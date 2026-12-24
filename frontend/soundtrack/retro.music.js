// Retro — four channels and no apologies.
const changes = "<Am F C G>";

const bed = chord(changes).voicing("close").sound("pulse").pw(0.25)
  .gain(0.045).attack(0.02).release(0.4).lpf(2400);
const bass = chord(changes).rootNotes(2).struct("x ~ x x").sound("square")
  .gain(0.05).release(0.14).lpf(900).crush(8);

const drum = sound("kickSynth ~ snareSynth ~").gain(0.12).crush(7);
const blip = sound("hatSynth*4").gain(0.035).hpf(5000).crush(5);

const melody = degree("[0 2 4 7]%8").scale("A4:minor").sound("square")
  .gain(0.03).gate(0.5).crush(7).pan(0.4).delay(0.15, 0.125, 0.25);

song({ title: "Retro", bpm: 112, bars: 4, master: { gain: 1.15, limiter: "soft" } },
  { bed, 0.35: { bass, drum }, 0.75: { blip, melody } });

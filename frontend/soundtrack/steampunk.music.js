// Steampunk — a machine keeping time, and something singing over it.
const changes = "<Gm7 Cm7 Eb6 D7>";

const bellows = chord(changes).voicing("close").sound("pad")
  .gain(0.028).attack(1.4).release(2).lpf(1500).room(0.3, 2.2);
const ratchet = sound("hatSynth(5,16)").gain(0.045).hpf(2200).pan(perlin.range(0.3, 0.7));

const piston = note("g1 ~ [g1 g1] ~").sound("sub").gain(0.07).release(0.3).lpf(380);
const cog = sound("hatSynth(3,8) ~ hatSynth(3,8,2) ~").gain(0.04).hpf(5200).crush(6).pan(0.65);

const whistle = degree("<0 ~ 4 [3 2]>").scale("G4:minor").sound("lead")
  .gain(0.022).attack(0.3).release(1.2).lpf(2200).vib(5, 0.08).delay(0.2, 0.25, 0.3);

song({ title: "Steampunk", bpm: 96, bars: 4, master: { gain: 2.45, limiter: "soft" } },
  { bellows, 0.35: { ratchet, piston }, 0.75: { cog, whistle } });

// \0rolldown/runtime.js
var __defProp = Object.defineProperty;
var __exportAll = (all, no_symbols) => {
	let target = {};
	for (var name in all) __defProp(target, name, {
		get: all[name],
		enumerable: true
	});
	if (!no_symbols) __defProp(target, Symbol.toStringTag, { value: "Module" });
	return target;
};
// src/core/sites.ts
let seen;
/** Runs `run` while string literals are tracked. */
function trackingSites(run) {
	const outer = seen;
	seen = /* @__PURE__ */ new Map();
	try {
		return run();
	} finally {
		seen = outer;
	}
}
/** Notes that the literal `text` was written at offset `from`; returns the text. */
function markSite(text, from) {
	seen?.set(text, from);
	return text;
}
/** Where the most recently reached literal with this text was written. */
function siteOf(text) {
	return seen?.get(text);
}
/** A string as a source, with its site when the runner knows it. */
function sourceOf(text) {
	const from = siteOf(text);
	return {
		text,
		segments: from === void 0 ? [] : [{
			at: 0,
			length: text.length,
			from
		}]
	};
}
/** The code range of `length` characters at `at` of a source, if it was written as such. */
function rangeIn(source, at, length) {
	const segment = source.segments.find((s) => at >= s.at && at + length <= s.at + s.length);
	if (!segment) return void 0;
	const from = segment.from + at - segment.at;
	return [from, from + length];
}
// src/core/builders.ts
const factor = (value, what) => {
	if (typeof value !== "number" || !(value > 0) || value > 64) throw new Error(`${what} needs a number above 0 and at most 64.`);
	return value;
};
var Notation = class Notation {
	body;
	segments;
	size;
	constructor(body, segments = [], size = 1) {
		this.body = body;
		this.segments = segments;
		this.size = size;
	}
	get text() {
		return this.size === 1 ? this.body : `${this.body}@${this.size}`;
	}
	toString() {
		return this.text;
	}
	/** This, `times` as fast: "x*n". */
	fast(times) {
		return new Notation(`${this.body}*${factor(times, "fast()")}`, this.segments, this.size);
	}
	/** This, stretched over `times` as long: "x/n". */
	slow(times) {
		return new Notation(`${this.body}/${factor(times, "slow()")}`, this.segments, this.size);
	}
	/** This, `n` times as long as its neighbours in a sequence: "x@n". */
	weight(n) {
		return new Notation(this.body, this.segments, factor(n, "weight()"));
	}
};
const SINGLE$1 = /^[^\s\[\]<>,|*/@!?%()]+$/;
function item(value, name) {
	if (value instanceof Notation) return value;
	if (Array.isArray(value)) return group("[", " ", "]", value, name);
	if (typeof value === "number") {
		if (!Number.isFinite(value)) throw new Error(`${name}() needs finite numbers.`);
		return new Notation(String(value));
	}
	if (typeof value === "string") {
		if (!value.trim()) throw new Error(`${name}() items cannot be empty.`);
		const wrap = !SINGLE$1.test(value);
		const from = siteOf(value);
		return new Notation(wrap ? `[${value}]` : value, from === void 0 ? [] : [{
			at: wrap ? 1 : 0,
			length: value.length,
			from
		}]);
	}
	throw new Error(`${name}() items are numbers, strings, arrays or builders such as seq(…).`);
}
function group(open, separator, close, values, name) {
	if (!values.length) throw new Error(`${name}() needs at least one item.`);
	if (values.length > 2048) throw new Error(`${name}() has too many items.`);
	let body = open;
	const segments = [];
	values.forEach((value, i) => {
		if (i) body += separator;
		const part = item(value, name);
		for (const s of part.segments) segments.push({
			...s,
			at: s.at + body.length
		});
		body += part.text;
	});
	return new Notation(body + close, segments);
}
/** The items share one step evenly, like "[a b c]"; at the top level, the whole bar. */
const seq = (...items) => group("[", " ", "]", items, "seq");
/** One item per bar, in turn, like "<a b c>". */
const cat = (...items) => group("<", " ", ">", items, "cat");
/** The items at the same time, like "[a, b]". */
const chordOf = (...items) => group("[", ", ", "]", items, "stack");
/** An item that lasts `n` times as long as its neighbours, like "a@n". */
const weight = (value, n) => item(value, "weight").weight(n);
/** Silence for one step, like "~". */
const rest = new Notation("~");
/** The parameters each sound method sets, in argument order. */
const SOUND_METHODS = new Map(`
sound        sound
variant      variant
bank         bank
gain         gain
velocity     velocity
postgain     postgain
pan          pan
adsr         attack decay sustain release
attack       attack
decay        decay
sustain      sustain
release      release
hold         hold
transient    transient
unison       unison
detune       detune
spread       spread
pw           pw pwrate pwsweep
pwrate       pwrate
pwsweep      pwsweep
noise        noise
partials     partials
phases       phases
fm           fmi fmh
fmh          fmh
fmattack     fmattack
fmdecay      fmdecay
fmsustain    fmsustain
fmrelease    fmrelease
fmenv        fmenv
fmwave       fmwave
speed        speed
accelerate   accelerate
penv         penv
pattack      pattack
pdecay       pdecay
psustain     psustain
prelease     prelease
pcurve       pcurve
panchor      panchor
vib          vib vibmod
vibmod       vibmod
lpf          lpf lpq lpenv
lpq          lpq
hpf          hpf hpq hpenv
hpq          hpq
bpf          bpf bpq bpenv
bpq          bpq
ftype        ftype
drive        drive
fanchor      fanchor
lpenv        lpenv
lpattack     lpattack
lpdecay      lpdecay
lpsustain    lpsustain
lprelease    lprelease
hpenv        hpenv
hpattack     hpattack
hpdecay      hpdecay
hpsustain    hpsustain
hprelease    hprelease
bpenv        bpenv
bpattack     bpattack
bpdecay      bpdecay
bpsustain    bpsustain
bprelease    bprelease
lprate       lprate
lpsync       lpsync
lpdepth      lpdepth
vowel        vowel
djf          djf
crush        crush
coarse       coarse
shape        shape shapevol
distort      distort distortvol distorttype
triode       triode
krush        krush
kcutoff      kcutoff
phaser       phaserrate phaserdepth phasercenter phasersweep
phaserdepth  phaserdepth
phasercenter phasercenter
phasersweep  phasersweep
tremolo      tremolo tremolodepth tremoloskew tremolophase
tremolosync  tremolosync
tremolodepth tremolodepth
chorus       chorus
begin        begin
end          end
loop         loop
loopBegin    loopBegin
loopEnd      loopEnd
cut          cut
gate         gate
bus          bus
dry          dry
delay        delay delaytime delayfeedback
delaytime    delaytime
delayfeedback delayfeedback
delaysync    delaysync
room         room roomsize
roomsize     roomsize
roomfade     roomfade
roomlp       roomlp
roomdim      roomdim
roompredelay roompredelay
`.trim().split("\n").map((line) => {
	const [name = "", ...keys] = line.trim().split(/\s+/);
	return [name, keys];
}));
// src/core/seeded.ts
/** Time grid per bar: 2^11 * 3^2 * 5^3 * 7 = 16,128,000 steps. */
const GRID = 16128e3;
const TWO32 = 4294967296;
const rotl = (x, r) => x << r | x >>> 32 - r;
/** One MurmurHash3_x86_32 block step (Appleby, public domain). */
function step(h, k) {
	k = Math.imul(k, 3432918353);
	k = rotl(k, 15);
	k = Math.imul(k, 461845907);
	h ^= k;
	h = rotl(h, 13);
	return Math.imul(h, 5) + 3864292196 | 0;
}
/** Low and high 32-bit words of an integer-valued double. */
const lo = (x) => x >>> 0;
const hi = (x) => Math.floor(x / TWO32) | 0;
/**
* MurmurHash3_x86_32 (seed 0) over eight 32-bit words: a domain tag, the
* stream seed, two integers `x` and `y` (each as two words) and a word `w`.
* Returns an unsigned 32-bit integer.
*/
function hash(dom, s, x, y, w) {
	let h = step(0, dom);
	h = step(h, lo(s));
	h = step(h, hi(s));
	h = step(h, lo(x));
	h = step(h, hi(x));
	h = step(h, lo(y));
	h = step(h, hi(y));
	h = step(h, w);
	h ^= 32;
	h ^= h >>> 16;
	h = Math.imul(h, 2246822507);
	h ^= h >>> 13;
	h = Math.imul(h, 3266489909);
	h ^= h >>> 16;
	return h >>> 0;
}
/** Maps a uint32 to [0, 1); the largest result is 1 - 2^-32. */
const unit = (h) => h / TWO32;
/** Truncates to an integer; NaN and infinities become 0. */
const int = (v) => Number.isFinite(v) ? Math.trunc(v) : 0;
/** Draw number `i` for time `t` on (already truncated) stream `s`. */
function draw(t, s, i) {
	if (!Number.isFinite(t)) return 0;
	let c = Math.floor(t);
	let q = Math.round((t - c) * GRID);
	if (q === GRID) {
		c += 1;
		q = 0;
	}
	return unit(hash(0, s, c, q, i));
}
/**
* A stream number made from a seed and a key (a fraction counts to three decimals), so
* that `rand.seed(1)` and `rand.seed(1.5)` are unrelated streams of the same song.
*/
function streamSeed(seed, key) {
	return hash(1, int(seed), Math.round((Number.isFinite(key) ? key : 0) * 1e3), 0, 0);
}
/**
* Uniform pseudo-random number in [0, 1) for time `t` (bars) on stream
* `seed`.
*/
function randAt(t, seed = 0) {
	return draw(t, int(seed), 0);
}
/** Perlin's quintic fade 6u^5 - 15u^4 + 10u^3 (Ken Perlin, 2002). */
const fade = (u) => u * u * u * (u * (u * 6 - 15) + 10);
/**
* Smooth 1-D value noise in [0, 1): a random level at every integer x, eased
* between neighbours with a smooth fade so the curve has no corners at
* integers.
*/
function smoothNoiseAt(x, seed = 0) {
	if (!Number.isFinite(x)) return 0;
	const s = int(seed);
	const i = Math.floor(x);
	const a = unit(hash(2, s, i, 0, 0));
	const v = a + (unit(hash(2, s, i + 1, 0, 0)) - a) * fade(x - i);
	return v < 1 ? v : a;
}
// src/core/notation.ts
/** An error in a notation string, with the offset of the character it is about. */
var NotationError = class extends Error {
	at;
	/** Where in the song's code, once the string's place there is known. */
	offset;
	constructor(message, at) {
		super(message);
		this.at = at;
		this.name = "NotationError";
	}
};
const LIMITS$1 = {
	length: 1e4,
	depth: 16,
	elements: 4096,
	steps: 1e5
};
const EPS = 1e-9;
const RESTS = /* @__PURE__ */ new Set([
	"~",
	"-",
	"."
]);
const PLAIN$1 = String.raw`[^\s\[\]<>,|*/@!?%()]`;
/** One number of a rhythm "(3,8,2)": a whole number, or one per round as "<3 5>". */
const COUNT = String.raw`\s*(?:-?\d+|<[\d\s-]+>)\s*`;
/**
* Tokens: "(3,8)", brackets and separators, a modifier with its number, and steps. A
* slash before a capital note letter belongs to a chord symbol (D/F#), not to "/2".
*/
const TOKEN$1 = new RegExp(String.raw`\(${COUNT},${COUNT}(?:,${COUNT})?\)|[\[\]<>,|()]|[*/@!?%]${PLAIN$1}*|(?:${PLAIN$1}|\/(?=[A-G]))+`, "g");
const NUMBER$1 = /^(?:\d+(?:\.\d+)?|\.\d+)$/;
const RANGE = /^(-?\d+)\.\.(-?\d+)$/;
const MODIFIER = /^[*/@!?%(]/;
const isRest = (value) => RESTS.has(value);
/**
* Which of `steps` steps are hits when `pulses` are spread as evenly as possible, by the
* grouping method of Bjorklund's algorithm (E. Bjorklund, "The Theory of Rep-Rate Pattern
* Generation in the SNS Timing System", 2003): the hits each take a rest until one kind of
* group is left over, then the groups take the leftovers, and so on. `rotation` turns the
* result that many steps later.
*/
function euclidHits(pulses, steps, rotation = 0) {
	if (pulses <= 0) return Array.from({ length: steps }, () => false);
	let groups = Array.from({ length: pulses }, () => [true]);
	let rest = Array.from({ length: steps - pulses }, () => [false]);
	while (rest.length > 1) {
		const pairs = Math.min(groups.length, rest.length);
		const joined = groups.slice(0, pairs).map((g, i) => [...g, ...rest[i]]);
		rest = groups.length > pairs ? groups.slice(pairs) : rest.slice(pairs);
		groups = joined;
	}
	const hits = [...groups, ...rest].flat();
	return hits.map((_, i) => hits[((i - rotation) % steps + steps) % steps]);
}
const cache$3 = /* @__PURE__ */ new Map();
/** Parses a notation string. Throws NotationError. */
function parseNotation(source) {
	const hit = cache$3.get(source);
	if (hit) return hit;
	if (source.length > LIMITS$1.length) throw new NotationError(`A notation string has at most ${LIMITS$1.length.toLocaleString("en")} characters.`, 0);
	const matches = [...source.matchAll(TOKEN$1)];
	const tokens = matches.map((m) => m[0]);
	const offset = (i) => matches[i]?.index ?? source.length;
	let at = 0;
	let count = 0;
	const amount = (token, where, max) => {
		const text = token.slice(1);
		const n = Number(text);
		if (!NUMBER$1.test(text) || !(n > 0) || n > max) throw new NotationError(`"${token[0]}" needs a number above 0 and at most ${max}.`, where);
		return n;
	};
	const whole = (token, where, max) => {
		const n = amount(token, where, max);
		if (!Number.isInteger(n)) throw new NotationError(`"${token[0]}" needs a whole number.`, where);
		return n;
	};
	function group(close, depth) {
		if (depth > LIMITS$1.depth) throw new NotationError("The brackets are nested too deeply.", offset(at));
		const opened = at ? offset(at - 1) : 0;
		const branches = [];
		let separator = "";
		let children = [];
		let weights = [];
		const flush = (where) => {
			if (!children.length) throw new NotationError("A step is missing here.", where);
			branches.push(close === ">" ? {
				type: "alt",
				children,
				weights
			} : children.length === 1 && weights[0] === 1 ? children[0] : {
				type: "seq",
				children,
				weights
			});
			children = [];
			weights = [];
		};
		while (at < tokens.length && tokens[at] !== close) {
			const where = offset(at);
			const token = tokens[at++];
			if (token === "," || token === "|") {
				if (separator && separator !== token) throw new NotationError("Put \",\" and \"|\" in separate groups.", where);
				separator = token;
				flush(where);
				continue;
			}
			if (token === "]" || token === ">" || token === ")") throw new NotationError(`"${token}" closes nothing.`, where);
			if (token === "(") throw new NotationError("Write a rhythm as \"a(3,8)\": hits, then steps.", where);
			if (MODIFIER.test(token)) throw new NotationError(`"${token[0]}" must follow a step or a group.`, where);
			if (token === "_") {
				if (!children.length) throw new NotationError("\"_\" needs a step before it.", where);
				weights[weights.length - 1] += 1;
				continue;
			}
			const range = RANGE.exec(token);
			let nodes;
			if (token === "[" || token === "<") nodes = [group(token === "[" ? "]" : ">", depth + 1)];
			else if (range) {
				const first = Number(range[1]);
				const last = Number(range[2]);
				const length = Math.abs(last - first) + 1;
				if (length > 64) throw new NotationError("A range has at most 64 steps.", where);
				nodes = Array.from({ length }, (_, i) => ({
					type: "atom",
					value: String(first + (last >= first ? i : -i)),
					at: where
				}));
			} else nodes = [{
				type: "atom",
				value: token,
				at: where
			}];
			let weight = 1;
			let copies = 1;
			while (MODIFIER.test(tokens[at] ?? "")) {
				const here = offset(at);
				const modifier = tokens[at++];
				const kind = modifier[0];
				if (modifier === "(") throw new NotationError("Write a rhythm as \"a(3,8)\": hits, then steps.", here);
				if (kind === "(") {
					const counts = modifier.slice(1, -1).split(",");
					const [pulses = [], steps = [], turn = [0]] = counts.map((count) => (count.match(/-?\d+/g) ?? []).map(Number));
					const written = counts.every((count) => /^\s*(-?\d+|<\s*-?\d+(\s+-?\d+)*\s*>)\s*$/.test(count));
					const fits = (k) => pulses[k % pulses.length] <= steps[k % steps.length];
					if (!written || counts.length > 3 || !pulses.length || !steps.length || !turn.length || steps.some((n) => n < 1 || n > 64) || pulses.some((n) => n < 0) || !Array.from({ length: pulses.length * steps.length }, (_, k) => fits(k)).every(Boolean)) throw new NotationError("A rhythm \"(hits,steps)\" needs hits ≤ steps and 1 to 64 steps.", here);
					nodes = nodes.map((child) => ({
						type: "rhythm",
						child,
						pulses,
						steps,
						turn
					}));
				} else if (kind === "?") {
					const chance = modifier.length === 1 ? .5 : amount(modifier, here, 1);
					nodes = nodes.map((child) => ({
						type: "maybe",
						chance,
						child,
						at: here
					}));
				} else if (kind === "!") copies *= modifier.length === 1 ? 2 : whole(modifier, here, 64);
				else if (kind === "@") weight *= amount(modifier, here, 256);
				else if (kind === "%") {
					const per = whole(modifier, here, 256);
					nodes = nodes.map((node) => {
						const list = node.type === "seq" ? node : {
							children: [node],
							weights: [1]
						};
						if (list.weights.some((w) => !Number.isInteger(w))) throw new NotationError("With \"%\", \"@\" takes whole numbers of steps.", here);
						return {
							...list,
							type: "steps",
							per
						};
					});
				} else {
					const n = amount(modifier, here, 64);
					if (n < 1 / 64) throw new NotationError(`"${kind}" needs a number between 1/64 and 64.`, here);
					nodes = nodes.map((child) => ({
						type: "rate",
						factor: kind === "*" ? n : 1 / n,
						child
					}));
				}
			}
			for (let i = 0; i < copies; i++) for (const node of nodes) {
				children.push(node);
				weights.push(weight);
				if (++count > LIMITS$1.elements) throw new NotationError("The string has too many steps.", where);
			}
		}
		if (close && tokens[at++] !== close) throw new NotationError(`"${close}" is missing.`, opened);
		flush(close ? opened : source.length);
		if (branches.length === 1) return branches[0];
		return separator === "|" ? {
			type: "choice",
			children: branches,
			at: opened
		} : {
			type: "stack",
			children: branches
		};
	}
	if (!tokens.length) throw new NotationError("The string is empty.", 0);
	const tree = group(void 0, 0);
	if (cache$3.size > 2e3) cache$3.clear();
	cache$3.set(source, tree);
	return tree;
}
const spend = (budget) => {
	if (--budget.left < 0) throw new Error("The notation expands into too many steps.");
};
/**
* Lays round `round` of `child` into the slot that starts at `begin` and is `width`
* long, as far as the window [from, to) reaches. What sticks out of the slot is cut off.
*/
function fill(child, round, begin, width, from, to, seed, budget, out) {
	const lo = Math.max(from, begin);
	const hi = Math.min(to, begin + width);
	if (hi <= lo + EPS) return;
	for (const step of lay(child, round + (lo - begin) / width, round + (hi - begin) / width, seed, budget)) {
		const head = Math.max(round, step.start);
		const tail = Math.min(round + 1, step.start + step.length);
		if (tail <= head + EPS) continue;
		out.push({
			value: step.value,
			at: step.at,
			start: begin + (head - round) * width,
			length: (tail - head) * width,
			cut: step.cut || step.start < round - EPS
		});
	}
}
/**
* Lays `node` out over the rounds [from, to) and returns every step that reaches into
* that window, with its whole extent.
*/
function lay(node, from, to, seed, budget) {
	if (!Number.isFinite(from) || !Number.isFinite(to)) throw new Error("The notation expands into too many steps.");
	spend(budget);
	if (to <= from) return [];
	const out = [];
	switch (node.type) {
		case "atom":
			if (!isRest(node.value)) for (let k = Math.floor(from + EPS); k < to - EPS; k++) {
				spend(budget);
				out.push({
					value: node.value,
					start: k,
					length: 1,
					at: node.at,
					cut: false
				});
			}
			return out;
		case "stack": return node.children.flatMap((child) => lay(child, from, to, seed, budget));
		case "choice":
			for (let k = Math.floor(from + EPS); k < to - EPS; k++) {
				const pick = Math.floor(randAt(k, streamSeed(seed, node.at)) * node.children.length);
				const first = Math.max(from, k);
				out.push(...lay(node.children[pick], first, Math.min(to, k + 1), seed, budget).filter((step) => step.start >= first - EPS));
			}
			return out;
		case "rate": return lay(node.child, from * node.factor, to * node.factor, seed, budget).map((step) => ({
			...step,
			start: step.start / node.factor,
			length: step.length / node.factor
		}));
		case "maybe": return lay(node.child, from, to, seed, budget).filter((step) => randAt(step.start, streamSeed(seed, node.at)) >= node.chance);
		case "alt": {
			const total = node.weights.reduce((sum, w) => sum + w, 0);
			return lay({
				type: "seq",
				children: node.children,
				weights: node.weights
			}, from / total, to / total, seed, budget).map((step) => ({
				...step,
				start: step.start * total,
				length: step.length * total
			}));
		}
		case "seq": {
			const total = node.weights.reduce((sum, w) => sum + w, 0);
			for (let k = Math.floor(from + EPS); k < to - EPS; k++) {
				let offset = 0;
				node.children.forEach((child, i) => {
					const width = node.weights[i] / total;
					fill(child, k, k + offset, width, from, to, seed, budget, out);
					offset += width;
				});
			}
			return out;
		}
		case "rhythm": {
			const pick = (list, k) => list[(k % list.length + list.length) % list.length];
			for (let k = Math.floor(from + EPS); k < to - EPS; k++) {
				spend(budget);
				const steps = pick(node.steps, k);
				euclidHits(pick(node.pulses, k), steps, pick(node.turn, k)).forEach((hit, i) => {
					if (hit) fill(node.child, k, k + i / steps, 1 / steps, from, to, seed, budget, out);
				});
			}
			return out;
		}
		case "steps": {
			const total = node.weights.reduce((sum, w) => sum + w, 0);
			const first = Math.floor(from * node.per / total + EPS) - 1;
			for (let pass = first; pass * total / node.per < to - EPS; pass++) {
				let offset = 0;
				node.children.forEach((child, i) => {
					const width = node.weights[i] / node.per;
					const begin = (pass * total + offset) / node.per;
					fill(child, pass, begin, width, from, to, seed, budget, out);
					offset += node.weights[i];
				});
			}
			return out;
		}
	}
}
/** The steps of `node` that start in the rounds [from, to), in time order. */
function stepsBetween(node, from, to, seed = 0) {
	const steps = lay(node, from, to, seed, { left: LIMITS$1.steps * 4 }).filter((s) => !s.cut && s.start >= from - EPS && s.start < to - EPS).map(({ value, start, length, at }) => ({
		value,
		start: Math.abs(start - Math.round(start)) < EPS ? Math.round(start) : start,
		length,
		at
	}));
	if (steps.length > LIMITS$1.steps) throw new Error("The notation expands into too many steps.");
	return steps.sort((a, b) => a.start - b.start);
}
/** How far into a step a moment is read: a millionth of a round past it. */
const INSIDE = 1e-6;
/** The steps `node` holds at the moment `time` (several for stacked steps). */
function heldAt(node, time, seed = 0) {
	const moment = time + INSIDE;
	for (const reach of [INSIDE, .01]) {
		const steps = lay(node, moment, moment + reach, seed, { left: LIMITS$1.steps });
		if (steps.length) return steps.filter((s) => s.start <= moment && moment < s.start + s.length);
	}
	return [];
}
/**
* The on/off steps of a Euclidean rhythm as notation: `pulses` hits spread as evenly as
* possible over `steps`, turned by `rotation` steps. `euclid(3, 8)` is "x ~ ~ x ~ ~ x ~",
* which is also what "x(3,8)" means inside a string.
*/
function euclid(pulses, steps, rotation = 0) {
	if (!Number.isInteger(steps) || steps < 1 || steps > 64 || !Number.isInteger(pulses) || pulses < 0 || pulses > steps || !Number.isInteger(rotation)) throw new Error("euclid() needs whole numbers with 0 ≤ pulses ≤ steps ≤ 64.");
	return euclidHits(pulses, steps, rotation).map((hit) => hit ? "x" : "~").join(" ");
}
// src/core/signal.ts
var Signal = class Signal {
	read;
	constructor(read) {
		this.read = read;
	}
	/** The value at `bar` (a time in bars) for a song with this seed. */
	at(bar, seed = 0) {
		return this.read(bar, seed);
	}
	/** One round takes `bars` times as long. */
	slow(bars) {
		positive(bars, "slow()");
		return new Signal((t, s) => this.read(t / bars, s));
	}
	/** `times` rounds per bar. */
	fast(times) {
		positive(times, "fast()");
		return new Signal((t, s) => this.read(t * times, s));
	}
	/** Starts `bars` later (earlier when negative). */
	shift(bars) {
		finite(bars, "shift()");
		return new Signal((t, s) => this.read(t - bars, s));
	}
	/** Scales 0…1 to `low`…`high`. */
	range(low, high) {
		finite(low, "range()");
		finite(high, "range()");
		return new Signal((t, s) => low + this.read(t, s) * (high - low));
	}
	/** Scales 0…1 to `low`…`high` in equal ratios, as pitch and cutoff are heard. */
	exp(low, high) {
		if (!(low > 0 && high > 0)) throw new Error("exp() needs two numbers above 0.");
		return new Signal((t, s) => low * (high / low) ** this.read(t, s));
	}
	/** Changes every value with a function. */
	map(change) {
		if (typeof change !== "function") throw new Error("map() needs a function.");
		return new Signal((t, s) => Number(change(this.read(t, s))));
	}
	/** Another stream of a random signal: `rand.seed(1)` and `rand.seed(2)` are unrelated. */
	seed(key) {
		finite(key, "seed()");
		return new Signal((t, s) => this.read(t, streamSeed(s, key)));
	}
};
function finite(value, what) {
	if (typeof value !== "number" || !Number.isFinite(value)) throw new Error(`${what} needs a number.`);
}
function positive(value, what) {
	if (typeof value !== "number" || !(value > 0) || !Number.isFinite(value)) throw new Error(`${what} needs a number above 0.`);
}
const phase = (t) => t - Math.floor(t);
/** Rises from 0 to 1 over a bar, then starts again. */
const saw = new Signal((t) => phase(t));
/** A sine wave between 0 and 1, one round per bar, starting in the middle and rising. */
const sine = new Signal((t) => .5 + .5 * Math.sin(2 * Math.PI * t));
/** Rises from 0 to 1 over half a bar and falls back over the other half. */
const tri = new Signal((t) => 1 - Math.abs(2 * phase(t) - 1));
/** 0 for the first half of a bar, 1 for the second. */
const square = new Signal((t) => phase(t) < .5 ? 0 : 1);
/** A new random number between 0 and 1 at every moment, fixed by the song's seed. */
const rand = new Signal((t, s) => randAt(t, s));
/** Smooth random movement between 0 and 1: a new level every bar, eased between them. */
const perlin = new Signal((t, s) => smoothNoiseAt(t, s));
/** A smooth curve through the given points, one per bar; the first and last hold. */
function curve(points) {
	if (!Array.isArray(points) || points.length < 2 || points.length > 1024 || !points.every((p) => typeof p === "number" && Number.isFinite(p))) throw new Error("curve() needs a list of 2 to 1024 numbers.");
	const values = [...points];
	return new Signal((t) => {
		const position = Math.max(0, Math.min(values.length - 1, t));
		const i = Math.min(values.length - 2, Math.floor(position));
		const x = position - i;
		const ease = x * x * x * (x * (x * 6 - 15) + 10);
		return values[i] + (values[i + 1] - values[i]) * ease;
	});
}
// node_modules/@tonaljs/collection/dist/index.mjs
function ascR(b, n) {
	const a = [];
	for (; n--; a[n] = n + b);
	return a;
}
function descR(b, n) {
	const a = [];
	for (; n--; a[n] = b - n);
	return a;
}
/**
* Create a list of numbers from `from` to `to`, both included, in steps of
* one (descending if `to` is lower). It returns [] if either is not finite.
*
* @param {number} from
* @param {number} to
* @return {Array<number>}
*
* @example
* Collection.range(-2, 2) // => [-2, -1, 0, 1, 2]
* Collection.range(2, -2) // => [2, 1, 0, -1, -2]
* Collection.range(1.5, 4) // => [1.5, 2.5, 3.5]
*/
function range(from, to) {
	if (!isFinite(from) || !isFinite(to)) return [];
	const n = Math.floor(Math.abs(to - from)) + 1;
	return from < to ? ascR(from, n) : descR(from, n);
}
/**
* Rotate a list: move the first `times` items to the end (a negative number
* rotates the other way). It returns a new array.
*
* @param {Integer} times - the number of rotations
* @param {Array} collection
* @return {Array} the rotated collection
*
* @example
* Collection.rotate(1, [1, 2, 3]) // => [2, 3, 1]
* Collection.rotate(-1, [1, 2, 3]) // => [3, 1, 2]
*/
function rotate(times, arr) {
	if (!Array.isArray(arr)) return [];
	const len = arr.length;
	const n = (times % len + len) % len;
	return arr.slice(n, len).concat(arr.slice(0, n));
}
/**
* Get a copy of the collection without the falsy values, except 0 (so null,
* undefined, "", false and NaN are removed).
* @function
* @param {Array} collection
* @return {Array}
*
* @example
* Collection.compact(["a", null, "b", 0, undefined]) // => ["a", "b", 0]
*/
function compact(arr) {
	if (!Array.isArray(arr)) return [];
	return arr.filter((n) => n === 0 || n);
}
// node_modules/@tonaljs/pitch/dist/index.mjs
/**
* Check if a value is an object with a string `name` property.
*
* @example
* isNamedPitch({ name: "C4" }) // => true
* isNamedPitch("C4") // => false
*/
function isNamedPitch(src) {
	return src !== null && typeof src === "object" && "name" in src && typeof src.name === "string" ? true : false;
}
/**
* Check if a value is an object with numeric `step` and `alt` properties.
*
* @example
* isPitch({ step: 0, alt: 0 }) // => true
* isPitch({ name: "C" }) // => false
*/
function isPitch(pitch) {
	return pitch !== null && typeof pitch === "object" && "step" in pitch && typeof pitch.step === "number" && "alt" in pitch && typeof pitch.alt === "number" && !isNaN(pitch.step) && !isNaN(pitch.alt) ? true : false;
}
const FIFTHS$1 = [
	0,
	2,
	4,
	-1,
	1,
	3,
	5
];
const STEPS_TO_OCTS = FIFTHS$1.map((fifths) => Math.floor(fifths * 7 / 12));
/**
* Get the coordinates of a pitch object: `[fifths]` for a pitch class and
* `[fifths, octaves]` for a note or an interval (the direction is applied to
* both numbers). It's `[NaN]` if it isn't a pitch.
*
* @example
* coordinates({ step: 4, alt: 0, oct: 4 }) // => [1, 4]
* coordinates({ step: 4, alt: 0 }) // => [1]
*/
function coordinates(pitch) {
	if (!isPitch(pitch)) return [NaN];
	const { step, alt, oct, dir = 1 } = pitch;
	const f = FIFTHS$1[step] + 7 * alt;
	if (oct === void 0) return [dir * f];
	const o = oct - STEPS_TO_OCTS[step] - 4 * alt;
	return [dir * f, dir * o];
}
const FIFTHS_TO_STEPS = [
	3,
	0,
	4,
	1,
	5,
	2,
	6
];
/**
* Get the pitch object from its coordinates (the inverse of `coordinates`).
* Invalid coordinates give a pitch of `NaN`s, which `isPitch` rejects.
*
* @example
* pitch([1]) // => { step: 4, alt: 0 }
* pitch([1, 0]) // => { step: 4, alt: 0, oct: 0 }
*/
function pitch(coord) {
	if (!Array.isArray(coord)) return {
		step: NaN,
		alt: NaN
	};
	const [f, o, dir] = coord;
	const step = FIFTHS_TO_STEPS[unaltered(f)];
	const alt = Math.floor((f + 1) / 7);
	if (o === void 0) return {
		step,
		alt,
		dir
	};
	return {
		step,
		alt,
		oct: o + 4 * alt + STEPS_TO_OCTS[step],
		dir
	};
}
function unaltered(f) {
	const i = (f + 1) % 7;
	return i < 0 ? 7 + i : i;
}
// node_modules/@tonaljs/pitch-interval/dist/index.mjs
const fillStr$1 = (s, n) => Array(Math.abs(n) + 1).join(s);
const NoInterval = Object.freeze({
	empty: true,
	name: "",
	num: NaN,
	q: "",
	type: "",
	step: NaN,
	alt: NaN,
	dir: NaN,
	simple: NaN,
	semitones: NaN,
	chroma: NaN,
	coord: [],
	oct: NaN
});
const REGEX$2 = /* @__PURE__ */ new RegExp("^(?:([-+]?\\d+)(d+|m|M|P|A+)|(A+|P|M|m|d+)([-+]?\\d+)|([-+])(A+|P|M|m|d+)(\\d+))$");
/**
* Split an interval name into `[number, quality]` (both strings). It accepts
* the number first ("3M") or the quality first ("M3"). A descending interval
* takes its sign before the number ("-3M", "M-3") or before the quality
* ("-M3"). Anything that doesn't match gives `["", ""]`.
*
* @example
* tokenizeInterval("3M") // => ["3", "M"]
* tokenizeInterval("M3") // => ["3", "M"]
* tokenizeInterval("-5P") // => ["-5", "P"]
* tokenizeInterval("-P5") // => ["-5", "P"]
*/
function tokenizeInterval(str) {
	const m = REGEX$2.exec(`${str}`);
	if (m === null) return ["", ""];
	if (m[1]) return [m[1], m[2]];
	if (m[3]) return [m[4], m[3]];
	return [m[5] + m[7], m[6]];
}
const cache$2 = /* @__PURE__ */ new Map();
/**
* Get the Interval object of an interval name ("5P" or "P5"), a pitch object
* or an object with a `name`. Invalid input returns an object with
* `empty: true` and `name: ""`.
*
* The properties are:
*
* - name: the interval name
* - num: the interval number
* - type: 'perfectable' or 'majorable'
* - q: the interval quality (d, m, M, A)
* - dir: interval direction (1 ascending, -1 descending)
* - simple: the number reduced to an octave or less, keeping the octave
*   (8, 15 and 22 are 8, 9 is 2) and the direction
* - semitones: the size in semitones
* - chroma: the interval chroma
*
* @param {string} interval - the interval name
* @return {Object} the interval properties
*
* @example
* interval("5P").semitones // => 7
* interval("P5").name // => "5P"
* interval("m3").type // => "majorable"
* interval("x").empty // => true
*/
function interval(src) {
	return typeof src === "string" ? cached(src) : isPitch(src) ? interval(pitchName$1(src)) : isNamedPitch(src) ? interval(src.name) : NoInterval;
}
function cached(src) {
	let value = cache$2.get(src);
	if (!value) {
		value = parse$1(src);
		if (!value.empty) cache$2.set(src, value);
	}
	return value;
}
const SIZES$1 = [
	0,
	2,
	4,
	5,
	7,
	9,
	11
];
const TYPES = "PMMPPMM";
function parse$1(str) {
	const tokens = tokenizeInterval(str);
	if (tokens[0] === "") return NoInterval;
	const num = +tokens[0];
	if (num === 0) return NoInterval;
	const q = tokens[1];
	const step = (Math.abs(num) - 1) % 7;
	const t = TYPES[step];
	if (t === "M" ? q === "P" : q === "M" || q === "m") return NoInterval;
	const type = t === "M" ? "majorable" : "perfectable";
	const name = "" + num + q;
	const dir = num < 0 ? -1 : 1;
	const simple = dir * (step === 0 && Math.abs(num) > 1 ? 8 : step + 1);
	const alt = qToAlt(type, q);
	const oct = Math.floor((Math.abs(num) - 1) / 7);
	return {
		empty: false,
		name,
		num,
		q,
		step,
		alt,
		dir,
		type,
		simple,
		semitones: dir * (SIZES$1[step] + alt + 12 * oct),
		chroma: (dir * (SIZES$1[step] + alt) % 12 + 12) % 12,
		coord: coordinates({
			step,
			alt,
			oct,
			dir
		}),
		oct
	};
}
/**
* Get the Interval object from its coordinates (`[fifths, octaves]`).
*
* The letter steps decide the direction of the interval, even when the sound
* goes the other way: one letter step up and one semitone down is "2dd". Only
* a unison takes its direction from the semitones: one semitone down is "-1A".
*
* @param forceDescending - deprecated, no longer needed: the letter steps
* already give the direction (it was used for #243)
*
* @example
* coordToInterval([1, 0]).name // => "5P"
* coordToInterval([-1, 0]).name // => "-5P"
*/
function coordToInterval(coord, forceDescending) {
	if (!Array.isArray(coord)) return NoInterval;
	const [f, o = 0] = coord;
	const steps = f * 4 + o * 7;
	const isDescending = steps < 0 || steps === 0 && f * 7 + o * 12 < 0;
	return interval(pitch(forceDescending || isDescending ? [
		-f,
		-o,
		-1
	] : [
		f,
		o,
		1
	]));
}
function qToAlt(type, q) {
	return q === "M" && type === "majorable" || q === "P" && type === "perfectable" ? 0 : q === "m" && type === "majorable" ? -1 : /^A+$/.test(q) ? q.length : /^d+$/.test(q) ? -1 * (type === "perfectable" ? q.length : q.length + 1) : 0;
}
function pitchName$1(props) {
	const { step, alt, oct = 0, dir } = props;
	if (!dir) return "";
	const calcNum = step + 1 + 7 * oct;
	const num = calcNum === 0 ? step + 1 : calcNum;
	const d = dir < 0 ? "-" : "";
	const type = TYPES[step] === "M" ? "majorable" : "perfectable";
	return d + num + altToQ(type, alt);
}
function altToQ(type, alt) {
	if (alt === 0) return type === "majorable" ? "M" : "P";
	else if (alt === -1 && type === "majorable") return "m";
	else if (alt > 0) return fillStr$1("A", alt);
	else return fillStr$1("d", type === "perfectable" ? alt : alt + 1);
}
// node_modules/@tonaljs/pitch-note/dist/index.mjs
const fillStr = (s, n) => Array(Math.abs(n) + 1).join(s);
const NoNote = Object.freeze({
	empty: true,
	name: "",
	letter: "",
	acc: "",
	pc: "",
	step: NaN,
	alt: NaN,
	chroma: NaN,
	height: NaN,
	coord: [],
	midi: null,
	freq: null
});
const cache$1 = /* @__PURE__ */ new Map();
/**
* Get the note letter of a step (0 is C, 6 is B), or "" if the step is not
* valid.
*
* @example
* stepToLetter(0) // => "C"
* stepToLetter(6) // => "B"
*/
const stepToLetter = (step) => "CDEFGAB".charAt(step);
/**
* Get the accidentals string of an alteration number.
*
* @example
* altToAcc(2) // => "##"
* altToAcc(-1) // => "b"
* altToAcc(0) // => ""
*/
const altToAcc = (alt) => !Number.isInteger(alt) ? "" : alt < 0 ? fillStr("b", -alt) : fillStr("#", alt);
/**
* Get the alteration number of an accidentals string.
*
* @example
* accToAlt("##") // => 2
* accToAlt("bb") // => -2
* accToAlt("") // => 0
*/
const accToAlt = (acc) => typeof acc !== "string" ? 0 : acc[0] === "b" ? -acc.length : acc.length;
/**
* Get the Note object of a note literal (a note name, a pitch object or an
* object with a `name`). Pitch classes ("Bb") and notes with octave ("Bb4")
* are valid. Invalid input returns an object with `empty: true` and `name: ""`.
*
* @example
* note("Bb4") // => { name: "Bb4", pc: "Bb", midi: 70, chroma: 10, ... }
* note("Bb4").freq // => 466.1637615180899
* note("x").empty // => true
*/
function note$1(src) {
	const stringSrc = JSON.stringify(src);
	const cached = cache$1.get(stringSrc);
	if (cached) return cached;
	const value = typeof src === "string" ? parse(src) : isPitch(src) ? note$1(pitchName(src)) : isNamedPitch(src) ? note$1(src.name) : NoNote;
	if (!value.empty) cache$1.set(stringSrc, value);
	return value;
}
const REGEX$1 = /^([a-gA-G]?)(#{1,}|b{1,}|x{1,}|)(-?\d+|)\s*(.*)$/;
/**
* Split a note name into `[letter, accidentals, octave, rest]` (all strings,
* the letter in uppercase). Anything that doesn't match gives empty strings.
*
* @example
* tokenizeNote("Bb4") // => ["B", "b", "4", ""]
* tokenizeNote("C# major") // => ["C", "#", "", "major"]
*/
function tokenizeNote(str) {
	const m = REGEX$1.exec(str);
	return m ? [
		m[1].toUpperCase(),
		m[2].replace(/x/g, "##"),
		m[3],
		m[4]
	] : [
		"",
		"",
		"",
		""
	];
}
/**
* Get the Note object from its coordinates: `[fifths]` for a pitch class or
* `[fifths, octaves]` for a note.
*
* @example
* coordToNote([1, 0]).name // => "G0"
* coordToNote([0, 4]).name // => "C4"
*/
function coordToNote(noteCoord) {
	return note$1(pitch(noteCoord));
}
const mod = (n, m) => (n % m + m) % m;
const SEMI = [
	0,
	2,
	4,
	5,
	7,
	9,
	11
];
function parse(noteName) {
	const tokens = tokenizeNote(noteName);
	if (tokens[0] === "" || tokens[3] !== "") return NoNote;
	const letter = tokens[0];
	const acc = tokens[1];
	const octStr = tokens[2];
	const step = (letter.charCodeAt(0) + 3) % 7;
	const alt = accToAlt(acc);
	const oct = octStr.length ? Number(octStr) || 0 : void 0;
	const coord = coordinates({
		step,
		alt,
		oct
	});
	const name = pitchName({
		step,
		alt,
		oct
	});
	const pc = letter + acc;
	const chroma = (SEMI[step] + alt + 120) % 12;
	const height = oct === void 0 ? mod(SEMI[step] + alt, 12) - 1188 : SEMI[step] + alt + 12 * (oct + 1);
	const midi = height >= 0 && height <= 127 ? height : null;
	return {
		empty: false,
		acc,
		alt,
		chroma,
		coord,
		freq: oct === void 0 ? null : Math.pow(2, (height - 69) / 12) * 440,
		height,
		letter,
		midi,
		name,
		oct,
		pc,
		step
	};
}
function pitchName(props) {
	const { step, alt, oct } = props;
	const letter = stepToLetter(step);
	if (!letter) return "";
	const pc = letter + altToAcc(alt);
	return oct || oct === 0 ? pc + oct : pc;
}
// node_modules/@tonaljs/pitch-distance/dist/index.mjs
/**
* Transpose a note by an interval.
*
* @param {string} note - the note or note name
* @param {string} interval - the interval or interval name
* @return {string} the transposed note name or empty string if not valid notes
* @example
* transpose("C4", "5P") // => "G4"
* transpose("D", "3M") // => "F#"
* transpose("x", "3M") // => ""
* ["C", "D", "E"].map(pc => transpose(pc, "M3")) // => ["E", "F#", "G#"]
*/
function transpose$1(noteName, intervalName) {
	const note$1$2 = note$1(noteName);
	const intervalCoord = Array.isArray(intervalName) ? intervalName : interval(intervalName).coord;
	if (note$1$2.empty || !intervalCoord || intervalCoord.length < 2) return "";
	const noteCoord = note$1$2.coord;
	return coordToNote(noteCoord.length === 1 ? [noteCoord[0] + intervalCoord[0]] : [noteCoord[0] + intervalCoord[0], noteCoord[1] + intervalCoord[1]]).name;
}
/**
* Create a function that, given a (possibly negative) scale degree index,
* returns the note of that degree: the intervals are cycled and the octave
* goes up (or down) every time they wrap. It returns "" for every degree if
* there is no tonic.
*
* @example
* const degree = tonicIntervalsTransposer(["1P", "3M", "5P"], "C");
* [0, 1, 2, 3, -1].map(degree) // => ["C", "E", "G", "C", "G"]
*/
function tonicIntervalsTransposer(intervals, tonic) {
	if (!Array.isArray(intervals)) return (_normalized) => "";
	const len = intervals.length;
	return (normalized) => {
		if (!tonic) return "";
		const index = normalized < 0 ? (len - -normalized % len) % len : normalized % len;
		return transpose$1(transpose$1(tonic, [0, Math.floor(normalized / len)]), intervals[index]);
	};
}
/**
* Get the interval name between two notes or pitch classes, or "" if either
* is not valid.
*
* The written letters decide the interval number and its direction, even
* when the sound goes the other way: C4 to B#3 is "-2d" and B#3 to Cb4 is
* "2dd". Only a unison takes its direction from the sound: C4 to Cb4 is "-1A".
*
* If either note is a pitch class, the distance is between pitch classes:
* a simple interval, ascending by letter (C# to Dbb is "2dd", C to Cb is "1d").
*
* @param {Note|string} from - the note or note name to calculate distance from
* @param {Note|string} to - the note or note name to calculate distance to
* @return {string} the interval name or empty string if not valid notes
*
* @example
* distance("C4", "G4") // => "5P"
* distance("C", "E") // => "3M"
* distance("G4", "C4") // => "-5P"
* distance("C", "x") // => ""
*/
function distance$1(fromNote, toNote) {
	const from = note$1(fromNote);
	const to = note$1(toNote);
	if (from.empty || to.empty) return "";
	const fcoord = from.coord;
	const tcoord = to.coord;
	const fifths = tcoord[0] - fcoord[0];
	if (fcoord.length === 2 && tcoord.length === 2) return coordToInterval([fifths, tcoord[1] - fcoord[1]]).name;
	return interval(pitch([
		fifths,
		-Math.floor(fifths * 4 / 7),
		1
	])).name;
}
// node_modules/@tonaljs/pcset/dist/index.mjs
const EmptyPcset = {
	empty: true,
	name: "",
	setNum: 0,
	chroma: "000000000000",
	normalized: "000000000000",
	intervals: []
};
const setNumToChroma = (num) => Number(num).toString(2).padStart(12, "0");
const chromaToNumber = (chroma) => parseInt(chroma, 2);
const REGEX = /^[01]{12}$/;
/**
* Test if a value is a pitch class set chroma: a string of 12 characters, each
* "0" or "1".
*
* @example
* Pcset.isChroma("101010000000"); // => true
* Pcset.isChroma("10101"); // => false
*/
function isChroma(set) {
	return REGEX.test(set);
}
const isPcsetNum = (set) => Number.isInteger(set) && set >= 0 && set <= 4095;
const isPcset = (set) => set && isChroma(set.chroma);
const cache = { [EmptyPcset.chroma]: EmptyPcset };
/**
* Get a pitch class set (the notes of an octave, ignoring octave and order)
* from a list of note names or interval names, a chroma or a set number. The
* result has `chroma`, `setNum`, `normalized` and `intervals` (from C). It
* returns an empty set (`{ empty: true, ... }`) for anything else, and invalid
* items of a list are ignored.
*
* @example
* Pcset.get(["c", "d", "e"]).chroma; // => "101010000000"
* Pcset.get(["c", "d", "e"]).intervals; // => ["1P", "2M", "3M"]
* Pcset.get("101010000000").intervals; // => ["1P", "2M", "3M"]
* Pcset.get(2688).setNum; // => 2688
* Pcset.get("x").empty; // => true
*/
function get$7(src) {
	const chroma = isChroma(src) ? src : isPcsetNum(src) ? setNumToChroma(src) : Array.isArray(src) ? listToChroma(src) : isPcset(src) ? src.chroma : EmptyPcset.chroma;
	return cache[chroma] = cache[chroma] || chromaToPcset(chroma);
}
const IVLS = [
	"1P",
	"2m",
	"2M",
	"3m",
	"3M",
	"4P",
	"5d",
	"5P",
	"6m",
	"6M",
	"7m",
	"7M"
];
/**
* Get the intervals of a pcset *starting from C*
* @private
* @param {Set} set - the pitch class set
* @return {IntervalName[]} an array of interval names or an empty array
* if not a valid pitch class set
*/
function chromaToIntervals(chroma) {
	const intervals = [];
	for (let i = 0; i < 12; i++) if (chroma.charAt(i) === "1") intervals.push(IVLS[i]);
	return intervals;
}
/**
* Get the rotations of the chroma of a pitch class set, each one a chroma
* having one of its notes as C. By default the rotations that start with "0"
* (not a note of the set) are left out, so there is one per note of the set.
*
* This is used, for example, to get all the modes of a scale.
*
* @param {Array|string} set - the list of notes or chroma of the set
* @param {boolean} normalize - (Optional, true by default) remove all
* the rotations that starts with "0"
* @return {Array<string>} an array with all the modes of the chroma
*
* @example
* Pcset.modes(["C", "D", "E"]); // => ["101010000000", "101000000010", "100000001010"]
* Pcset.modes(["C", "D", "E"]).map(Pcset.intervals); // => [["1P", "2M", "3M"], ["1P", "2M", "7m"], ["1P", "6m", "7m"]]
* Pcset.modes(["C", "D", "E"], false).length; // => 12
*/
function modes(set, normalize = true) {
	const binary = get$7(set).chroma.split("");
	return compact(binary.map((_, i) => {
		const r = rotate(i, binary);
		return normalize && r[0] === "0" ? null : r.join("");
	}));
}
/**
* Get a function that tests if a collection of notes is a proper subset of a
* given set (all its pitch classes are in the set, and the set has more). The
* same set is not a subset of itself.
*
* @param {PcsetChroma|NoteName[]} set - the superset to test against (chroma or
* list of notes)
* @return{function(PcsetChroma|NoteNames[]): boolean} a function accepting a set
* to test (chroma or list of notes)
* @example
* Pcset.isSubsetOf(["C", "E", "G"])(["e6", "c4"]); // => true
* Pcset.isSubsetOf(["C", "E", "G"])(["e6", "c4", "d3"]); // => false
* Pcset.isSubsetOf(["C", "E", "G"])(["C", "E", "G"]); // => false
*/
function isSubsetOf(set) {
	const s = get$7(set).setNum;
	return (notes) => {
		const o = get$7(notes).setNum;
		return s !== 0 && s !== o && (o & s) === o;
	};
}
/**
* Get a function that tests if a collection of notes is a proper superset of a
* given set (it contains all its pitch classes and at least one more).
*
* @param {Set} set - an array of notes or a chroma set string to test against
* @return {(subset: Set): boolean} a function that given a set
* returns true if it is a superset of the first one
* @example
* Pcset.isSupersetOf(["C", "E", "G"])(["e6", "a", "c4", "g2"]); // => true
* Pcset.isSupersetOf(["C", "E", "G"])(["c6", "e4", "g3"]); // => false
*/
function isSupersetOf(set) {
	const s = get$7(set).setNum;
	return (notes) => {
		const o = get$7(notes).setNum;
		return s !== 0 && s !== o && (o | s) === o;
	};
}
function rotateChroma(v) {
	return (v << 1 | v >>> 11) & 4095;
}
function chromaToPcset(chroma) {
	const setNum = chromaToNumber(chroma);
	if (setNum === 0) return EmptyPcset;
	let normalizedNum = Infinity;
	let r = setNum;
	for (let i = 0; i < 12; i++) {
		if (r >= 2048 && r < normalizedNum) normalizedNum = r;
		r = rotateChroma(r);
	}
	return {
		empty: false,
		name: "",
		setNum,
		chroma,
		normalized: setNumToChroma(normalizedNum),
		intervals: chromaToIntervals(chroma)
	};
}
function listToChroma(set) {
	if (set.length === 0) return EmptyPcset.chroma;
	let pitch;
	const binary = [
		0,
		0,
		0,
		0,
		0,
		0,
		0,
		0,
		0,
		0,
		0,
		0
	];
	for (let i = 0; i < set.length; i++) {
		pitch = note$1(set[i]);
		if (pitch.empty) pitch = interval(set[i]);
		if (!pitch.empty) binary[pitch.chroma] = 1;
	}
	return binary.join("");
}
// node_modules/@tonaljs/scale-type/dist/index.mjs
const SCALES$1 = [
	[
		"1P 2M 3M 5P 6M",
		"major pentatonic",
		"pentatonic"
	],
	[
		"1P 2M 3M 4P 5P 6M 7M",
		"major",
		"ionian"
	],
	[
		"1P 2M 3m 4P 5P 6m 7m",
		"minor",
		"aeolian"
	],
	["1P 2M 3m 3M 5P 6M", "major blues"],
	[
		"1P 3m 4P 5d 5P 7m",
		"minor blues",
		"blues"
	],
	["1P 2M 3m 4P 5P 6M 7M", "melodic minor"],
	["1P 2M 3m 4P 5P 6m 7M", "harmonic minor"],
	["1P 2M 3M 4P 5P 6M 7m 7M", "bebop"],
	[
		"1P 2M 3m 4P 5d 6m 6M 7M",
		"diminished",
		"whole-half diminished"
	],
	["1P 2M 3m 4P 5P 6M 7m", "dorian"],
	["1P 2M 3M 4A 5P 6M 7M", "lydian"],
	[
		"1P 2M 3M 4P 5P 6M 7m",
		"mixolydian",
		"dominant"
	],
	["1P 2m 3m 4P 5P 6m 7m", "phrygian"],
	["1P 2m 3m 4P 5d 6m 7m", "locrian"],
	["1P 3M 4P 5P 7M", "ionian pentatonic"],
	[
		"1P 3M 4P 5P 7m",
		"mixolydian pentatonic",
		"indian"
	],
	["1P 2M 4P 5P 6M", "ritusen"],
	["1P 2M 4P 5P 7m", "egyptian"],
	["1P 3M 4P 5d 7m", "neapolitan major pentatonic"],
	["1P 3m 4P 5P 6m", "vietnamese 1"],
	["1P 2m 3m 5P 6m", "pelog"],
	["1P 2m 4P 5P 6m", "kumoijoshi"],
	["1P 2M 3m 5P 6m", "hirajoshi"],
	["1P 2m 4P 5d 7m", "iwato"],
	["1P 2m 4P 5P 7m", "in-sen"],
	[
		"1P 3M 4A 5P 7M",
		"lydian pentatonic",
		"chinese"
	],
	["1P 3m 4P 6m 7m", "malkos raga"],
	[
		"1P 3m 4P 5d 7m",
		"locrian pentatonic",
		"minor seven flat five pentatonic"
	],
	[
		"1P 3m 4P 5P 7m",
		"minor pentatonic",
		"vietnamese 2"
	],
	["1P 3m 4P 5P 6M", "minor six pentatonic"],
	[
		"1P 2M 3m 5P 6M",
		"flat three pentatonic",
		"kumoi"
	],
	["1P 2M 3M 5P 6m", "flat six pentatonic"],
	["1P 2m 3M 5P 6M", "scriabin"],
	["1P 3M 5d 6m 7m", "whole tone pentatonic"],
	["1P 3M 4A 5A 7M", "lydian #5p pentatonic"],
	["1P 3M 4A 5P 7m", "lydian dominant pentatonic"],
	["1P 3m 4P 5P 7M", "minor #7m pentatonic"],
	["1P 3m 4d 5d 7m", "super locrian pentatonic"],
	["1P 2M 3m 4P 5P 7M", "minor hexatonic"],
	["1P 2A 3M 5P 5A 7M", "augmented"],
	["1P 2M 4P 5P 6M 7m", "piongio"],
	["1P 2m 3M 4A 6M 7m", "prometheus neapolitan"],
	["1P 2M 3M 4A 6M 7m", "prometheus"],
	["1P 2m 3M 5d 6m 7m", "mystery #1"],
	["1P 2m 3M 4P 5A 6M", "six tone symmetric"],
	[
		"1P 2M 3M 4A 5A 6A",
		"whole tone",
		"messiaen's mode #1"
	],
	["1P 2m 4P 4A 5P 7M", "messiaen's mode #5"],
	[
		"1P 2M 3M 4P 5d 6m 7m",
		"locrian major",
		"arabian"
	],
	["1P 2m 3M 4A 5P 6m 7M", "double harmonic lydian"],
	[
		"1P 2m 2A 3M 4A 6m 7m",
		"altered",
		"super locrian",
		"diminished whole tone",
		"pomeroy"
	],
	[
		"1P 2M 3m 4P 5d 6m 7m",
		"locrian #2",
		"half-diminished",
		"aeolian b5"
	],
	[
		"1P 2M 3M 4P 5P 6m 7m",
		"mixolydian b6",
		"melodic minor fifth mode",
		"hindu"
	],
	[
		"1P 2M 3M 4A 5P 6M 7m",
		"lydian dominant",
		"lydian b7",
		"overtone"
	],
	["1P 2M 3M 4A 5A 6M 7M", "lydian augmented"],
	[
		"1P 2m 3m 4P 5P 6M 7m",
		"dorian b2",
		"phrygian #6",
		"melodic minor second mode"
	],
	[
		"1P 2m 3m 4d 5d 6m 7d",
		"ultralocrian",
		"superlocrian bb7",
		"superlocrian diminished"
	],
	[
		"1P 2m 3m 4P 5d 6M 7m",
		"locrian 6",
		"locrian natural 6",
		"locrian sharp 6"
	],
	["1P 2A 3M 4P 5P 5A 7M", "augmented heptatonic"],
	[
		"1P 2M 3m 4A 5P 6M 7m",
		"dorian #4",
		"ukrainian dorian",
		"romanian minor",
		"altered dorian"
	],
	[
		"1P 2M 3m 4A 5P 6M 7M",
		"lydian diminished",
		"lydian b3"
	],
	[
		"1P 2M 3M 4A 5A 7m 7M",
		"leading whole tone",
		"lydian augmented #6"
	],
	["1P 2M 3M 4A 5P 6m 7m", "lydian minor"],
	[
		"1P 2m 3M 4P 5P 6m 7m",
		"phrygian dominant",
		"spanish",
		"phrygian major",
		"freygish",
		"spanish gypsy"
	],
	[
		"1P 2m 3m 4P 5P 6m 7M",
		"neapolitan minor",
		"balinese"
	],
	["1P 2m 3m 4P 5P 6M 7M", "neapolitan major"],
	["1P 2M 3M 4P 5P 6m 7M", "harmonic major"],
	[
		"1P 2m 3M 4P 5P 6m 7M",
		"double harmonic major",
		"gypsy",
		"byzantine",
		"gypsy major"
	],
	["1P 2M 3m 4A 5P 6m 7M", "hungarian minor"],
	["1P 2A 3M 4A 5P 6M 7m", "hungarian major"],
	["1P 2m 3M 4P 5d 6M 7m", "oriental"],
	["1P 2m 3m 3M 4A 5P 7m", "flamenco"],
	["1P 2m 3m 4A 5P 6m 7M", "todi raga"],
	["1P 2m 3M 4P 5d 6m 7M", "persian"],
	["1P 2m 3M 5d 6m 7m 7M", "enigmatic"],
	[
		"1P 2M 3M 4P 5A 6M 7M",
		"major augmented",
		"major #5",
		"ionian augmented",
		"ionian #5"
	],
	["1P 2A 3M 4A 5P 6M 7M", "lydian #9"],
	["1P 2M 3m 4P 5d 6M 7m", "dorian b5"],
	["1P 2m 3m 4d 5P 6m 7m", "phrygian b4"],
	[
		"1P 2m 3M 4P 5P 6M 7m",
		"mixolydian b2",
		"mixolydian b9"
	],
	[
		"1P 2A 3M 4A 5A 6M 7M",
		"lydian augmented #2",
		"lydian #2 #5"
	],
	["1P 2m 3m 4P 5d 6m 7d", "locrian bb7"],
	[
		"1P 2M 3M 4A 5A 6M 7m",
		"lydian augmented dominant",
		"lydian #5 b7",
		"mixolydian #4 #5"
	],
	[
		"1P 2M 3m 4d 5d 6m 7m",
		"locrian #2 b4",
		"half-diminished b4",
		"semilocrian b4"
	],
	[
		"1P 2m 3d 4d 5d 6m 7m",
		"altered bb3",
		"superlocrian bb3"
	],
	["1P 2M 3M 4A 5P 6A 7M", "lydian #6"],
	[
		"1P 2M 3M 4P 5A 6M 7m",
		"mixolydian augmented",
		"mixolydian #5"
	],
	["1P 2M 3m 4A 5P 6m 7m", "aeolian #4"],
	[
		"1P 2m 3M 4P 5d 6m 7m",
		"locrian dominant",
		"locrian natural 3"
	],
	[
		"1P 2A 3M 4P 5P 6M 7M",
		"ionian #2",
		"major #2"
	],
	[
		"1P 2m 3d 4d 5d 6m 7d",
		"ultralocrian bb3",
		"superlocrian bb3 bb7"
	],
	["1P 2A 3M 4A 5P 6A 7M", "lydian #2 #6"],
	[
		"1P 2m 3m 4d 5P 6m 7d",
		"ultraphrygian",
		"phrygian b4 bb7"
	],
	[
		"1P 2A 3M 4P 5A 6M 7M",
		"ionian augmented #2",
		"ionian #2 #5"
	],
	["1P 2m 3d 4P 5d 6m 7d", "locrian bb3 bb7"],
	["1P 2m 2M 4P 4A 5P 6m 7M", "messiaen's mode #4"],
	["1P 2m 3M 4P 4A 5P 6m 7M", "purvi raga"],
	["1P 2m 3m 3M 4P 5P 6m 7m", "spanish heptatonic"],
	["1P 2M 3m 3M 4P 5P 6M 7m", "bebop minor"],
	["1P 2M 3M 4P 5P 5A 6M 7M", "bebop major"],
	["1P 2m 3m 4P 5d 5P 6m 7m", "bebop locrian"],
	["1P 2M 3m 4P 5P 6m 7m 7M", "minor bebop"],
	["1P 2M 3M 4P 5d 5P 6M 7M", "ichikosucho"],
	["1P 2M 3m 4P 5P 6m 6M 7M", "minor six diminished"],
	[
		"1P 2m 3m 3M 4A 5P 6M 7m",
		"half-whole diminished",
		"dominant diminished",
		"messiaen's mode #2"
	],
	["1P 3m 3M 4P 5P 6M 7m 7M", "kafi raga"],
	["1P 2M 3M 4P 4A 5A 6A 7M", "messiaen's mode #6"],
	["1P 2M 3m 3M 4P 5d 5P 6M 7m", "composite blues"],
	["1P 2M 3m 3M 4A 5P 6m 7m 7M", "messiaen's mode #3"],
	["1P 2m 2M 3m 4P 4A 5P 6m 6M 7M", "messiaen's mode #7"],
	["1P 2m 2M 3m 3M 4P 5d 5P 6m 6M 7m 7M", "chromatic"]
];
const FAMILIES = [
	["1P 2M 3M 4P 5P 6M 7M", "major"],
	["1P 2M 3m 4P 5P 6M 7M", "melodic minor"],
	["1P 2M 3m 4P 5P 6m 7M", "harmonic minor"],
	["1P 2M 3M 4P 5P 6m 7M", "harmonic major"],
	["1P 2m 3m 4P 5P 6M 7M", "neapolitan major"],
	["1P 2m 3m 4P 5P 6m 7M", "neapolitan minor"],
	["1P 2m 3M 4P 5P 6m 7M", "double harmonic major"],
	["1P 2M 3M 5P 6M", "major pentatonic"]
];
const NoScaleType = {
	...EmptyPcset,
	intervals: [],
	aliases: [],
	family: "",
	degree: 0
};
const NoFamily = {
	family: "",
	degree: 0
};
const families = Object.create(null);
FAMILIES.forEach(([ivls, family]) => {
	modes(ivls.split(" ")).forEach((chroma, i) => {
		families[chroma] = {
			family,
			degree: i + 1
		};
	});
});
let dictionary$1 = [];
let index$1 = Object.create(null);
/**
* Get a scale type (a scale without tonic) by its name, alias, chroma or set
* number. It returns an empty scale type (`{ empty: true, ... }`) if it's not in
* the dictionary. The type has `name`, `aliases` and `intervals`, and `family`
* and `degree` when it's a mode of a parent scale like "harmonic major".
* To get a scale with notes, use `Scale.get`.
*
* @param {string | number} type - scale type name or alias, pitch class set
* chroma or set number
* @example
* ScaleType.get("major").name; // => "major"
* ScaleType.get("ionian").name; // => "major"
* ScaleType.get("dorian").intervals; // => ["1P", "2M", "3m", "4P", "5P", "6M", "7m"]
* ScaleType.get("101010110101").name; // => "lydian"
* ScaleType.get("dorian b5").family; // => "harmonic major"
* ScaleType.get("dorian b5").degree; // => 2
* ScaleType.get("nonsense").empty; // => true
*/
function get$6(type) {
	return index$1[type] || NoScaleType;
}
/**
* Get a copy of the list of all scale types in the dictionary.
*
* @example
* ScaleType.all().length; // => 110
* ScaleType.all()[0].name; // => "major pentatonic"
*/
function all$2() {
	return dictionary$1.slice();
}
/**
* Add a scale type to the dictionary, so `ScaleType.get` and `Scale.get` know
* it, and return it. It changes the dictionary for the whole program.
*
* @param intervals - the interval names, like `["1P", "2M", "3M"]`
* @param name - the scale type name
* @param aliases - other names for the scale type
*
* @example
* ScaleType.add(["1P", "2M", "3M", "5P"], "my tetra", ["tetra"]).name; // => "my tetra"
* Scale.get("C tetra").notes; // => ["C", "D", "E", "G"]
*/
function add$2(intervals, name, aliases = []) {
	const set = get$7(intervals);
	const family = families[set.chroma] || NoFamily;
	const scale = {
		...set,
		name,
		intervals,
		aliases,
		...family
	};
	dictionary$1.push(scale);
	index$1[scale.name] = scale;
	index$1[scale.setNum] = scale;
	index$1[scale.chroma] = scale;
	scale.aliases.forEach((alias) => addAlias$1(scale, alias));
	return scale;
}
/**
* Add an alias (another name) to a scale type of the dictionary, so
* `ScaleType.get` and `Scale.get` accept it. It changes the dictionary for the
* whole program.
*
* @param scale - a scale type, as returned by `ScaleType.get`
* @param alias - the new name
*
* @example
* ScaleType.addAlias(ScaleType.get("major"), "ionian mode");
* Scale.get("C ionian mode").notes; // => ["C", "D", "E", "F", "G", "A", "B"]
*/
function addAlias$1(scale, alias) {
	index$1[alias] = scale;
}
SCALES$1.forEach(([ivls, name, ...aliases]) => add$2(ivls.split(" "), name, aliases));
// node_modules/@tonaljs/chord-type/dist/index.mjs
/**
* @private
* Chord List
* Source: https://en.wikibooks.org/wiki/Music_Theory/Complete_List_of_Chord_Patterns
* Format: ["intervals", "full name", "abrv1 abrv2"]
*/
const CHORDS$1 = [
	[
		"1P 3M 5P",
		"major",
		"M ^  maj"
	],
	[
		"1P 3M 5P 7M",
		"major seventh",
		"maj7 Δ ma7 M7 Maj7 ^7"
	],
	[
		"1P 3M 5P 7M 9M",
		"major ninth",
		"maj9 Δ9 ^9"
	],
	[
		"1P 3M 5P 7M 9M 11P",
		"major eleventh",
		"maj11 Maj11 M11 Δ11 ^11"
	],
	[
		"1P 3M 5P 7M 9M 13M",
		"major thirteenth",
		"maj13 Maj13 ^13"
	],
	[
		"1P 3M 5P 6M",
		"sixth",
		"6 add6 add13 M6"
	],
	[
		"1P 3M 5P 6M 9M",
		"sixth added ninth",
		"6add9 6/9 69 M69"
	],
	[
		"1P 3M 6m 7M",
		"major seventh flat sixth",
		"M7b6 ^7b6"
	],
	[
		"1P 3M 5P 7M 11A",
		"major seventh sharp eleventh",
		"maj#4 Δ#4 Δ#11 M7#11 ^7#11 maj7#11 maj#11"
	],
	[
		"1P 3M 5P 7M 9A",
		"major seventh sharp ninth",
		"maj7#9 M7#9 Δ#9 ^7#9"
	],
	[
		"1P 3m 5P",
		"minor",
		"m min -"
	],
	[
		"1P 3m 5P 7m",
		"minor seventh",
		"m7 min7 mi7 -7"
	],
	[
		"1P 3m 5P 7M",
		"minor/major seventh",
		"mMaj7 m/ma7 m/maj7 mM7 m/M7 -Δ7 mΔ -^7 -maj7"
	],
	[
		"1P 3m 5P 6M",
		"minor sixth",
		"m6 -6"
	],
	[
		"1P 3m 5P 7m 9M",
		"minor ninth",
		"m9 -9"
	],
	[
		"1P 3m 5P 7M 9M",
		"minor/major ninth",
		"mM9 mMaj9 -^9"
	],
	[
		"1P 3m 5P 7m 9M 11P",
		"minor eleventh",
		"m11 -11"
	],
	[
		"1P 3m 5P 7m 9M 13M",
		"minor thirteenth",
		"m13 -13"
	],
	[
		"1P 3m 5P 7M 9M 11P",
		"minor/major eleventh",
		"mMaj11 mM11 -^11"
	],
	[
		"1P 3m 5P 7M 9M 13M",
		"minor/major thirteenth",
		"mMaj13 mM13 -^13"
	],
	[
		"1P 3m 5P 6m",
		"minor flat sixth",
		"mb6 -b6"
	],
	[
		"1P 3m 5P 6m 7m",
		"minor seventh flat sixth",
		"m7b6 -7b6"
	],
	[
		"1P 3m 5P 6m 7m 9M",
		"minor ninth flat sixth",
		"m9b6 -9b6"
	],
	[
		"1P 3m 5d",
		"diminished",
		"dim ° o"
	],
	[
		"1P 3m 5d 7d",
		"diminished seventh",
		"dim7 °7 o7"
	],
	[
		"1P 3m 5d 7m",
		"half-diminished",
		"m7b5 ø -7b5 h7 h"
	],
	[
		"1P 3M 5P 7m",
		"dominant seventh",
		"7 dom"
	],
	[
		"1P 3M 5P 7m 9M",
		"dominant ninth",
		"9"
	],
	[
		"1P 3M 5P 7m 9M 13M",
		"dominant thirteenth",
		"13"
	],
	[
		"1P 3M 5P 7m 11A",
		"lydian dominant seventh",
		"7#11 7#4"
	],
	[
		"1P 3M 5P 7m 9m",
		"dominant flat ninth",
		"7b9"
	],
	[
		"1P 3M 5P 7m 9A",
		"dominant sharp ninth",
		"7#9"
	],
	[
		"1P 3M 7m 9m",
		"altered",
		"alt7"
	],
	[
		"1P 4P 5P",
		"suspended fourth",
		"sus4 sus"
	],
	[
		"1P 2M 5P",
		"suspended second",
		"sus2"
	],
	[
		"1P 4P 5P 7m",
		"suspended fourth seventh",
		"7sus4 7sus"
	],
	[
		"1P 5P 7m 9M 11P",
		"eleventh",
		"11"
	],
	[
		"1P 4P 5P 7m 9m",
		"suspended fourth flat ninth",
		"7b9sus4 b9sus phryg 7b9sus 7susb9"
	],
	[
		"1P 5P",
		"fifth",
		"5"
	],
	[
		"1P 3M 5A",
		"augmented",
		"aug + +5 ^#5"
	],
	[
		"1P 3m 5A",
		"minor augmented",
		"m#5 -#5 m+"
	],
	[
		"1P 3M 5A 7M",
		"augmented seventh",
		"maj7#5 maj7+5 +maj7 ^7#5"
	],
	[
		"1P 3M 5P 7M 9M 11A",
		"major sharp eleventh (lydian)",
		"maj9#11 Δ9#11 ^9#11"
	],
	[
		"1P 2M 4P 5P",
		"",
		"sus24 sus4add9"
	],
	[
		"1P 3M 5A 7M 9M",
		"",
		"maj9#5 Maj9#5"
	],
	[
		"1P 3M 5A 7m",
		"seventh augmented fifth",
		"7#5 +7 7+ 7aug aug7"
	],
	[
		"1P 3M 5A 7m 9A",
		"",
		"7#5#9 7#9#5 7alt"
	],
	[
		"1P 3M 5A 7m 9M",
		"",
		"9#5 9+"
	],
	[
		"1P 3M 5A 7m 9M 11A",
		"",
		"9#5#11"
	],
	[
		"1P 3M 5A 7m 9m",
		"",
		"7#5b9 7b9#5"
	],
	[
		"1P 3M 5A 7m 9m 11A",
		"",
		"7#5b9#11"
	],
	[
		"1P 3M 5A 9A",
		"",
		"+add#9"
	],
	[
		"1P 3M 5A 9M",
		"",
		"M#5add9 +add9"
	],
	[
		"1P 3M 5P 6M 11A",
		"",
		"M6#11 6#11"
	],
	[
		"1P 3M 5P 6M 7M 9M",
		"",
		"M7add13"
	],
	[
		"1P 3M 5P 6M 9M 11A",
		"",
		"69#11"
	],
	[
		"1P 3m 5P 6M 9M",
		"",
		"m69 -69"
	],
	[
		"1P 3M 5P 6m 7m",
		"",
		"7b6"
	],
	[
		"1P 3M 5P 7M 9A 11A",
		"",
		"maj7#9#11"
	],
	[
		"1P 3M 5P 7M 9M 11A 13M",
		"",
		"M13#11 maj13#11 M13+4 M13#4 ^13#11"
	],
	[
		"1P 3M 5P 7M 9m",
		"",
		"M7b9"
	],
	[
		"1P 3M 5P 7m 11A 13m",
		"",
		"7#11b13"
	],
	[
		"1P 3M 5P 7m 13M",
		"",
		"7add6 67 7add13"
	],
	[
		"1P 3M 5P 7m 9A 11A",
		"",
		"7#9#11"
	],
	[
		"1P 3M 5P 7m 9A 11A 13M",
		"",
		"13#9#11"
	],
	[
		"1P 3M 5P 7m 9A 11A 13m",
		"",
		"7#9#11b13"
	],
	[
		"1P 3M 5P 7m 9A 13M",
		"",
		"13#9"
	],
	[
		"1P 3M 5P 7m 9A 13m",
		"",
		"7#9b13"
	],
	[
		"1P 3M 5P 7m 9M 11A",
		"",
		"9#11 9+4 9#4"
	],
	[
		"1P 3M 5P 7m 9M 11A 13M",
		"",
		"13#11 13+4 13#4"
	],
	[
		"1P 3M 5P 7m 9M 11A 13m",
		"",
		"9#11b13"
	],
	[
		"1P 3M 5P 7m 9m 11A",
		"",
		"7b9#11"
	],
	[
		"1P 3M 5P 7m 9m 11A 13M",
		"",
		"13b9#11"
	],
	[
		"1P 3M 5P 7m 9m 11A 13m",
		"",
		"7b9b13#11 7b9#11b13"
	],
	[
		"1P 3M 5P 7m 9m 13M",
		"",
		"13b9"
	],
	[
		"1P 3M 5P 7m 9m 13m",
		"",
		"7b9b13"
	],
	[
		"1P 3M 5P 7m 9m 9A",
		"",
		"7b9#9"
	],
	[
		"1P 3M 5P 9M",
		"",
		"Madd9 2 add9 add2"
	],
	[
		"1P 3M 4P 5P",
		"",
		"Madd4 add4"
	],
	[
		"1P 3M 4P 5P 7m",
		"",
		"7susadd3 7sus4add3"
	],
	[
		"1P 3M 5P 9m",
		"",
		"Maddb9"
	],
	[
		"1P 3M 5d",
		"",
		"Mb5"
	],
	[
		"1P 3M 5d 6M 7m 9M",
		"",
		"13b5"
	],
	[
		"1P 3M 5d 7M",
		"",
		"M7b5 maj7b5 ^7b5"
	],
	[
		"1P 3M 5d 7M 9M",
		"",
		"M9b5"
	],
	[
		"1P 3M 5d 7m",
		"",
		"7b5"
	],
	[
		"1P 3M 5d 7m 9M",
		"",
		"9b5"
	],
	[
		"1P 3M 7m",
		"",
		"7no5"
	],
	[
		"1P 3M 7m 13m",
		"",
		"7b13"
	],
	[
		"1P 3M 7m 9M",
		"",
		"9no5"
	],
	[
		"1P 3M 7m 9M 13M",
		"",
		"13no5"
	],
	[
		"1P 3M 7m 9M 13m",
		"",
		"9b13"
	],
	[
		"1P 3m 4P 5P",
		"",
		"madd4 -add4"
	],
	[
		"1P 3m 5P 6m 7M",
		"",
		"mMaj7b6"
	],
	[
		"1P 3m 5P 6m 7M 9M",
		"",
		"mMaj9b6"
	],
	[
		"1P 3m 5P 7m 11P",
		"",
		"m7add11 m7add4"
	],
	[
		"1P 3m 5P 9M",
		"",
		"madd9 madd2 -add9 -add2"
	],
	[
		"1P 3m 5d 6M 7M",
		"",
		"o7M7"
	],
	[
		"1P 3m 5d 7M",
		"",
		"oM7 o^7"
	],
	[
		"1P 3m 6m 7M",
		"",
		"mb6M7"
	],
	[
		"1P 3m 6m 7m",
		"",
		"m7#5"
	],
	[
		"1P 3m 6m 7m 9M",
		"",
		"m9#5"
	],
	[
		"1P 3m 5A 7m 9M 11P",
		"",
		"m11A"
	],
	[
		"1P 3m 6m 9m",
		"",
		"mb6b9"
	],
	[
		"1P 3m 5d 7m 9M",
		"",
		"m9b5 h9 ø9"
	],
	[
		"1P 4P 5A 7M",
		"",
		"M7#5sus4"
	],
	[
		"1P 4P 5A 7M 9M",
		"",
		"M9#5sus4"
	],
	[
		"1P 4P 5A 7m",
		"",
		"7#5sus4"
	],
	[
		"1P 4P 5P 7M",
		"",
		"M7sus4"
	],
	[
		"1P 4P 5P 7M 9M",
		"",
		"M9sus4"
	],
	[
		"1P 4P 5P 7m 9M",
		"",
		"9sus4 9sus"
	],
	[
		"1P 4P 5P 7m 9M 13M",
		"",
		"13sus4 13sus"
	],
	[
		"1P 4P 5P 7m 9m 13m",
		"",
		"7sus4b9b13 7b9b13sus4 7susb9b13"
	],
	[
		"1P 4P 7m 10m",
		"",
		"quartal 4"
	],
	[
		"1P 5P 7m 9m 11P",
		"",
		"11b9"
	]
];
const NoChordType = {
	...EmptyPcset,
	name: "",
	quality: "Unknown",
	family: "",
	complexity: 0,
	intervals: [],
	aliases: []
};
let dictionary = [];
let index = Object.create(null);
/**
* Get a chord type (a chord without tonic) by its name, alias, chroma or set
* number. It returns an empty chord type (`{ empty: true, ... }`) if it's not
* in the dictionary. The type has `name`, `aliases`, `intervals`, `quality`
* and `family`. To get a chord with notes, use `Chord.get`.
*
* @param {string | number} type - chord type name or alias, pitch class set
* chroma or set number
* @example
* ChordType.get("major").name; // => "major"
* ChordType.get("maj7").intervals; // => ["1P", "3M", "5P", "7M"]
* ChordType.get("M").aliases; // => ["M", "^", "", "maj"]
* ChordType.get("100010010000").name; // => "major"
* ChordType.get("nonsense").empty; // => true
*/
function get$3(type) {
	return index[type] || NoChordType;
}
/**
* Get a copy of the list of all chord types in the dictionary.
*
* @example
* ChordType.all().length; // => 115
* ChordType.all()[0].name; // => "fifth"
*/
function all$1() {
	return dictionary.slice();
}
/**
* Add a chord type to the dictionary, so `ChordType.get` and `Chord.get`
* know it. It changes the dictionary for the whole program.
*
* @param intervals - the interval names, like `["1P", "3M", "5P"]`
* @param aliases - the symbols for the chord type, the first is the main one
* @param [fullName] - the long name of the chord type
*
* @example
* ChordType.add(["1P", "5P", "7m"], ["7no3"], "dominant seventh no third");
* Chord.get("C7no3").notes; // => ["C", "G", "Bb"]
*/
function add$1(intervals, aliases, fullName) {
	const quality = getQuality(intervals);
	const chord = {
		...get$7(intervals),
		name: fullName || "",
		quality,
		family: family(intervals),
		complexity: complexity(intervals),
		intervals,
		aliases
	};
	dictionary.push(chord);
	if (chord.name) index[chord.name] = chord;
	index[chord.setNum] = chord;
	index[chord.chroma] = chord;
	chord.aliases.forEach((alias) => addAlias(chord, alias));
}
/**
* Add an alias (another symbol) to a chord type of the dictionary, so
* `ChordType.get` and `Chord.get` accept it. It changes the dictionary for the
* whole program.
*
* @param chord - a chord type, as returned by `ChordType.get`
* @param alias - the new symbol
*
* @example
* ChordType.addAlias(ChordType.get("maj7"), "Δ7");
* Chord.get("CΔ7").notes; // => ["C", "E", "G", "B"]
*/
function addAlias(chord, alias) {
	index[alias] = chord;
}
function getQuality(intervals) {
	const has = (interval) => intervals.indexOf(interval) !== -1;
	return has("5A") ? "Augmented" : has("3M") ? "Major" : has("5d") ? "Diminished" : has("3m") ? "Minor" : "Unknown";
}
/**
* Get the family of a chord type from its interval names (`ChordType.get(name).family`
* has it for listed types). It returns `""` for no intervals.
*
* The family is found from its intervals. It looks at the third, then
* the fifth and the seventh:
*
* - a major third and a minor seventh is "dominant", whatever the fifth
* - a major third and an augmented fifth (without minor seventh) is "augmented"
* - any other major third is "major"
* - a minor third and a diminished fifth is "half-diminished" with a minor
*   seventh, and "diminished" otherwise
* - any other minor third is "minor"
* - without third, a second or a fourth is "suspended"
* - without third nor second or fourth, the seventh decides ("dominant" or
*   "major"), then the fifth ("diminished" or "augmented"), and otherwise
*   it's "power"
*
* @example
* ChordType.family(["1P", "3M", "5P", "7m"]); // => "dominant"
* ChordType.family(["1P", "4P", "5P", "7m"]); // => "suspended"
*/
function family(intervals) {
	if (!Array.isArray(intervals) || !intervals.length) return "";
	const find = (...nums) => intervals.find((ivl) => nums.includes(parseInt(ivl, 10)));
	const third = find(3, 10)?.slice(-1);
	const fifth = find(5)?.slice(-1);
	const seventh = find(7)?.slice(-1);
	if (third === "M") return seventh === "m" ? "dominant" : fifth === "A" ? "augmented" : "major";
	if (third === "m") return fifth !== "d" ? "minor" : seventh === "m" ? "half-diminished" : "diminished";
	if (find(2, 4, 11)) return "suspended";
	if (seventh === "m") return "dominant";
	if (seventh === "M") return "major";
	if (fifth === "d") return "diminished";
	if (fifth === "A") return "augmented";
	return "power";
}
/**
* Get how complex a chord type is from its interval names
* (`ChordType.get(name).complexity` has it for listed types), to sort chord
* lists from the plainest to the most colourful. It's the number of notes
* added to a triad, plus two for each chromatic note:
*
* - Added notes: the distinct pitch classes beyond three. A triad adds 0, a
*   seventh chord 1, a ninth chord 2.
* - Chromatic notes: the notes, as spelled, that don't fit in the major scale
*   that holds most of them (a major scale is seven consecutive notes on the
*   line of fifths, so its modes and the natural minor count as well).
*
* Triads that fit a major scale (major, minor, diminished, suspended) are 0,
* and diatonic sevenths 1. A chord that needs the harmonic or melodic minor
* (`aug`, `dim7`, `mMaj7`) and altered dominants count more. The spelling
* matters: `Mb5` (C E Gb) has a chromatic note, though C E F# is in G major.
*
* @example
* ChordType.complexity(["1P", "3M", "5P", "7M", "9M"]); // => 2
* ChordType.get("m7b5").complexity; // => 1
* ChordType.get("dim7").complexity; // => 3
* ChordType.get("7b9#11").complexity; // => 7
*/
function complexity(intervals) {
	if (!Array.isArray(intervals)) return 0;
	const ivls = intervals.map((name) => interval(name)).filter((i) => !i.empty);
	return Math.max(0, new Set(ivls.map((i) => i.chroma)).size - 3) + 2 * outsideMajorScale([...new Set(ivls.map((i) => i.coord[0]))]);
}
function outsideMajorScale(fifths) {
	const inside = fifths.map((low) => fifths.filter((f) => f >= low && f <= low + 6).length);
	return fifths.length - Math.max(0, ...inside);
}
CHORDS$1.forEach(([ivls, fullName, names]) => add$1(ivls.split(" "), names.split(" "), fullName));
dictionary.sort((a, b) => a.setNum - b.setNum);
// node_modules/@tonaljs/chord-detect/dist/index.mjs
const namedSet = (notes) => {
	const pcToName = notes.reduce((record, n) => {
		const chroma = note$1(n).chroma;
		if (chroma !== void 0) record[chroma] = record[chroma] || note$1(n).name;
		return record;
	}, {});
	return (chroma) => pcToName[chroma];
};
const simpleIntervals = (chordType) => chordType.intervals.map((name) => {
	const ivl = interval(name);
	return `${(ivl.simple - 1) % 7 + 1}${ivl.q}`;
});
/**
* A chord type that is rarely the name of its notes, adapted from sharp11's
* "reasonable" test:
*
* - No perfect fifth, unless the name states an altered one (a diminished
*   fifth with a minor third or a seventh, an augmented fifth without a minor
*   third) or it's a dominant chord without its fifth (C7no5, C7b13).
*   E G C is C/E, not Em#5; C F Bb Eb is F7sus4/C, not Cquartal.
* - A fifth, a minor third and a minor sixth: E G B C is Cmaj7/E, not Emb6.
* - A sixth with an added fourth and no seventh.
* - A diminished seventh with a major seventh: C Eb Gb A B is B7b9/C, not
*   Co7M7.
*/
const isUnusual = (chordType) => {
	const ivls = simpleIntervals(chordType);
	const has = (ivl) => ivls.includes(ivl);
	const third = has("3M") || has("3m");
	const seventh = has("7M") || has("7m");
	const alteredFifth = has("5d") && (has("3m") || seventh) || has("5A") && !has("3m");
	const dominant = has("3M") && has("7m");
	return !has("5P") && !alteredFifth && !dominant || (has("5P") || has("5d")) && has("3m") && has("6m") || third && !seventh && has("6M") && has("4P") || has("5d") && has("6M") && has("7M");
};
/**
* Find the chord symbols that have the notes of a list, best first. It
* returns `[]` if no chord matches or no note is valid.
*
* The first note is the bass, or the lowest note if every note has an octave.
* Names over the bass come first, then a chord type with one tension over the
* bass (`"Cm7b9"`), then inversions (`"CM/E"`), then a chord type with more
* tensions, or a diminished, sixth or augmented chord with a tension, over the
* bass (`"C7sus4#9b13"`, `"Edim7b13"` after `"C7b9/E"`), then chords without their fifth
* (`"Cmaj7no5"`), then unusual readings (Em#5 for E G C).
* Among names with the same notes and root, the one whose intervals spell the
* given notes comes first.
*
* A chord with a third and a seventh can miss its perfect fifth: when the
* notes over a root have no name of their own, they're named after the chord
* with the fifth added, with `no5`. Every name parses back with `Chord.get`.
*
* When the notes over the bass have no chord type, they're named as a chord
* type plus tensions, the way `Chord.get` reads them: the chord type with a
* third (or a suspension) and a sixth or seventh that has the most of the
* notes, then the others as `b9`, `#9`, `#11`, `b13` and, in parentheses,
* `9`, `11`, `13` (C Eb G Bb Db is `Cm7b9`, C E G Bb F# A is `C7#11(13)`),
* all in parentheses when running them on would read as another chord type
* (`C9(b13)`, since `9b13` has no fifth). Every note left must be one of
* those tensions, and an altered tension can't be there with the natural one
* of its degree (`b9` and `9`); chord types with an added tone (`7add6`)
* aren't used. The names of chord types keep their order among themselves.
*
* Options: `assumePerfectFifth` names those chords without `no5`,
* `missingFifth: false` leaves them out, `compose: false` leaves out chord
* types with tensions, and `exclude` is a list of chord type names or symbols
* to leave out.
*
* @example
* Chord.detect(["D", "F#", "A", "C"]); // => ["D7"]
* Chord.detect(["E4", "G4", "C5"]); // => ["CM/E", "Em#5"]
* Chord.detect(["C", "Eb", "G", "Bb", "Db"]); // => ["Cm7b9", "Eb7add6/C"]
* Chord.detect(["C", "Eb", "G", "B", "D", "F#"]); // => ["CmM9#11"]
* Chord.detect(["C", "E", "B"]); // => ["Cmaj7no5"]
* Chord.detect(["C", "E", "B"], { assumePerfectFifth: true }); // => ["Cmaj7"]
* Chord.detect(["C", "F", "Bb", "Eb"], { exclude: ["quartal"] }); // => ["F7sus4/C", "Bbsus24/C", "Cm7add11no5"]
*/
function detect(source, options = {}) {
	if (!Array.isArray(source)) return [];
	const valid = source.map((n) => note$1(n)).filter((n) => !n.empty);
	if (valid.length === 0) return [];
	const lowest = valid.every((n) => n.oct !== void 0) ? valid.reduce((low, n, i) => n.height < valid[low].height ? i : low, 0) : 0;
	return findMatches([valid[lowest], ...valid.filter((_, i) => i !== lowest)].map((n) => n.pc), 1, options).filter((chord) => chord.weight).sort((a, b) => b.weight - a.weight).map((chord) => chord.name);
}
const BITMASK = {
	anyThirds: 384,
	perfectFifth: 16,
	nonPerfectFifths: 40,
	anySeventh: 3
};
const testChromaNumber = (bitmask) => (chromaNumber) => Boolean(chromaNumber & bitmask);
const hasAnyThird = testChromaNumber(BITMASK.anyThirds);
const hasPerfectFifth = testChromaNumber(BITMASK.perfectFifth);
const hasAnySeventh = testChromaNumber(BITMASK.anySeventh);
const hasNonPerfectFifth = testChromaNumber(BITMASK.nonPerfectFifths);
function hasAnyThirdAndPerfectFifthAndAnySeventh(chordType) {
	const chromaNumber = parseInt(chordType.chroma, 2);
	return hasAnyThird(chromaNumber) && hasPerfectFifth(chromaNumber) && hasAnySeventh(chromaNumber);
}
function withPerfectFifth(chroma) {
	const chromaNumber = parseInt(chroma, 2);
	return hasNonPerfectFifth(chromaNumber) ? chroma : (chromaNumber | 16).toString(2);
}
function addPerfectFifth(chroma) {
	return (parseInt(chroma, 2) | 16).toString(2);
}
const NO_FIFTH = .4;
const COMPOSED_ONE = .6;
const COMPOSED_MORE = .45;
function isRootless(chordType) {
	const ivls = simpleIntervals(chordType);
	const has = (ivl) => ivls.includes(ivl);
	const seventh = has("7M") || has("7m");
	return has("7d") || has("5A") || has("6M") && !seventh;
}
const TENSIONS = [
	[1, "b9"],
	[2, "9"],
	[3, "#9"],
	[5, "11"],
	[6, "#11"],
	[8, "b13"],
	[9, "13"]
];
const NATURAL = [
	"9",
	"11",
	"13"
];
const DEGREE$1 = {
	1: [9, false],
	2: [9, true],
	3: [9, false],
	5: [11, true],
	6: [11, false],
	8: [13, false],
	9: [13, true]
};
function isComposable(chordType) {
	if (chordType.aliases.some((alias) => alias.includes("add"))) return false;
	const ivls = simpleIntervals(chordType);
	const has = (ivl) => ivls.includes(ivl);
	const third = has("3M") || has("3m") || has("4P") || has("2M");
	const seventh = has("7M") || has("7m") || has("7d") || has("6M");
	return third && seventh && !isUnusual(chordType);
}
function composedName(mode, isExcluded) {
	const notes = parseInt(mode, 2);
	const size = (chordType) => chordType.chroma.split("1").length - 1;
	let best;
	for (const chordType of all$1()) {
		if (isExcluded(chordType) || !isComposable(chordType)) continue;
		const chroma = parseInt(chordType.chroma, 2);
		if ((chroma & notes) !== chroma || chroma === notes) continue;
		const tensions = tensionsOver(notes, chordType);
		if (tensions === void 0) continue;
		const candidate = {
			name: written(chordType.aliases[0], tensions),
			size: size(chordType),
			natural: tensions.natural.length,
			tensions: tensions.all.length,
			rootless: isRootless(chordType)
		};
		if (!best || candidate.size > best.size || candidate.size === best.size && candidate.natural < best.natural) best = candidate;
	}
	return best && {
		name: best.name,
		tensions: best.tensions,
		rootless: best.rootless
	};
}
function written(alias, tensions) {
	const runOn = alias + tensions.altered.join("");
	if (Array.from({ length: runOn.length - alias.length }, (_, i) => runOn.slice(0, alias.length + i + 1)).some((prefix) => !get$3(prefix).empty)) return `${alias}(${tensions.all.join(",")})`;
	return runOn + (tensions.natural.length ? `(${tensions.natural.join(",")})` : "");
}
function tensionsOver(notes, base) {
	const chroma = parseInt(base.chroma, 2);
	const altered = [];
	const natural = [];
	const tensions = [];
	const degrees = base.intervals.map((ivl) => interval(ivl)).filter((ivl) => ivl.num >= 9).map((ivl) => DEGREE$1[ivl.chroma]).filter((degree) => degree !== void 0);
	for (let semitones = 1; semitones < 12; semitones++) {
		const bit = 1 << 11 - semitones;
		if (!(notes & bit) || chroma & bit) continue;
		const tension = TENSIONS.find(([st]) => st === semitones);
		if (!tension) return void 0;
		degrees.push(DEGREE$1[semitones]);
		(NATURAL.includes(tension[1]) ? natural : altered).push(tension[1]);
		tensions.push(tension[1]);
	}
	if (degrees.some(([degree, isNatural]) => isNatural && degrees.some(([d, n]) => d === degree && !n))) return void 0;
	return {
		altered,
		natural,
		all: tensions
	};
}
function findMatches(notes, weight, options) {
	const tonic = notes[0];
	const tonicChroma = note$1(tonic).chroma;
	const noteName = namedSet(notes);
	const allModes = modes(notes, false);
	const exclude = options.exclude ?? [];
	const isExcluded = (chordType) => exclude.some((t) => t === chordType.name || chordType.aliases.includes(t));
	const found = [];
	const add = (chordTypes, index, readingWeight, suffix = "") => {
		const baseNote = noteName(index);
		const spelled = (chordType) => chordType.intervals.filter((ivl) => notes.includes(transpose$1(baseNote, ivl))).length;
		chordTypes.sort((a, b) => spelled(b) - spelled(a));
		const rarity = chordTypes.every(isUnusual) ? .1 : 1;
		chordTypes.forEach((chordType) => {
			const chordName = chordType.aliases[0] + suffix;
			if (index !== tonicChroma) found.push({
				weight: .5 * rarity * readingWeight,
				name: `${baseNote}${chordName}/${tonic}`
			});
			else found.push({
				weight: rarity * readingWeight,
				name: `${baseNote}${chordName}`
			});
		});
	};
	allModes.forEach((mode, index) => {
		const modeWithPerfectFifth = options.assumePerfectFifth && withPerfectFifth(mode);
		const chordTypes = all$1().filter((chordType) => {
			if (isExcluded(chordType)) return false;
			if (options.assumePerfectFifth && hasAnyThirdAndPerfectFifthAndAnySeventh(chordType)) return chordType.chroma === modeWithPerfectFifth;
			return chordType.chroma === mode;
		});
		add(chordTypes, index, weight);
		let withoutFifthCount = 0;
		if (options.missingFifth !== false && !options.assumePerfectFifth && chordTypes.length === 0) {
			const fifth = addPerfectFifth(mode);
			const withoutFifth = all$1().filter((chordType) => !isExcluded(chordType) && hasAnyThirdAndPerfectFifthAndAnySeventh(chordType) && chordType.chroma === fifth);
			add(withoutFifth, index, NO_FIFTH * weight, "no5");
			withoutFifthCount = withoutFifth.length;
		}
		if (options.compose !== false && index === tonicChroma && chordTypes.length === 0 && withoutFifthCount === 0) {
			const composed = composedName(mode, isExcluded);
			if (composed) {
				const reading = composed.tensions === 1 && !composed.rootless ? COMPOSED_ONE : COMPOSED_MORE;
				found.push({
					weight: reading * weight,
					name: `${tonic}${composed.name}`
				});
			}
		}
	});
	return found;
}
// node_modules/@tonaljs/interval/dist/index.mjs
/**
* Get the names of the natural intervals: unison, major second and third,
* perfect fourth and fifth, and minor sixth and seventh.
*
* @example
* Interval.names() // => ["1P", "2M", "3M", "4P", "5P", "6m", "7m"]
*/
function names$1() {
	return "1P 2M 3M 4P 5P 6m 7m".split(" ");
}
/**
* Get the Interval object (name, number, quality, semitones...) of an
* interval name ("4P" or "P4"). Invalid input gives an object with
* `empty: true` and `name: ""`.
*
* @function
* @example
* Interval.get("x").empty // => true
* Interval.get("P4").semitones // => 5
* Interval.get("P4").name // => "4P"
* Interval.get("-m3").name // => "-3m"
*/
const get$4 = interval;
/**
* Get the normalized name of an interval (number first), or "" if not valid.
*
* @function
* @example
* Interval.name("4P") // => "4P"
* Interval.name("P4") // => "4P"
* Interval.name("C4") // => ""
*/
const name$2 = (name) => interval(name).name;
/**
* Get the size of an interval in semitones (negative if descending), or NaN
* if not valid.
*
* @function
* @example
* Interval.semitones("P4") // => 5
* Interval.semitones("-3M") // => -4
*/
const semitones = (name) => interval(name).semitones;
/**
* Get the quality of an interval: "P", "M", "m", "A" (or "AA"...), "d" (or
* "dd"...). It is "" if not valid.
*
* @function
* @example
* Interval.quality("P4") // => "P"
* Interval.quality("3m") // => "m"
*/
const quality = (name) => interval(name).q;
/**
* Get the number of an interval (4 for a fourth; negative if descending), or
* NaN if not valid.
*
* @function
* @example
* Interval.num("P4") // => 4
* Interval.num("-9M") // => -9
*/
const num$1 = (name) => interval(name).num;
/**
* Get the simplified version of an interval: the same quality and direction,
* with the number reduced to an octave or less. An octave stays an octave,
* so only a unison simplifies to a unison.
*
* @function
* @param {string} interval - the interval to simplify
* @return {string} the simplified interval
*
* @example
* Interval.simplify("9M") // => "2M"
* Interval.simplify("2M") // => "2M"
* Interval.simplify("-2M") // => "-2M"
* ["8P", "9M", "10M", "11P", "12P", "13M", "14M", "15P"].map(Interval.simplify)
* // => [ "8P", "2M", "3M", "4P", "5P", "6M", "7M", "8P" ]
*/
function simplify$1(name) {
	const i = interval(name);
	return i.empty ? "" : i.simple + i.q;
}
/**
* Get the inversion (https://en.wikipedia.org/wiki/Inversion_(music)#Intervals)
* of an interval: the interval that completes its simplified version to an
* octave. A unison and an octave invert to each other, compound intervals
* are simplified first, and the direction is kept.
*
* @function
* @param {string} interval - the interval to invert in interval shorthand
* notation or interval array notation
* @return {string} the inverted interval
*
* @example
* Interval.invert("3m") // => "6M"
* Interval.invert("2M") // => "7m"
* Interval.invert("1P") // => "8P"
* Interval.invert("9M") // => "7m"
* Interval.invert("-3M") // => "-6m"
*/
function invert$1(name) {
	const i = interval(name);
	if (i.empty) return "";
	const inverted = 9 - Math.abs(i.simple);
	const step = inverted === 8 ? 0 : inverted - 1;
	const oct = inverted === 8 ? 1 : 0;
	return interval({
		step,
		alt: i.type === "perfectable" ? -i.alt : -(i.alt + 1),
		oct,
		dir: i.dir
	}).name;
}
/**
* Get the pitch class of an interval: the interval within an octave, and
* ascending by letter, that leads to the same pitch class. It ignores
* octaves and direction, like the distance between two pitch classes.
*
* @function
* @param {string} interval - the interval
* @return {string} the pitch class of the interval
*
* @example
* Interval.pitchClass("10M") // => "3M"
* Interval.pitchClass("-3M") // => "6m"
* Interval.pitchClass("8P") // => "1P"
* Interval.pitchClass("-1A") // => "1d"
*/
function pitchClass$2(name) {
	const i = interval(name);
	if (i.empty) return "";
	const fifths = i.coord[0];
	return interval(pitch([
		fifths,
		-Math.floor(fifths * 4 / 7),
		1
	])).name;
}
/**
* Get the same interval in the opposite direction.
*
* @function
* @param {string} interval - the interval
* @return {string} the negated interval
*
* @example
* Interval.negate("3M") // => "-3M"
* Interval.negate("-5P") // => "5P"
* Interval.negate("1A") // => "-1A"
*/
function negate(name) {
	return multiply(name, -1);
}
/**
* Get the ascending version of an interval: the interval itself if it
* ascends, and its negation if it descends.
*
* @function
* @param {string} interval - the interval
* @return {string} the ascending interval
*
* @example
* Interval.abs("-3M") // => "3M"
* Interval.abs("3M") // => "3M"
* Interval.abs("1d") // => "1A" (one semitone down, like "-1A")
*/
function abs(name) {
	const i = interval(name);
	if (i.empty) return "";
	const named = coordToInterval(i.coord);
	return named.dir < 0 ? negate(named.name) : named.name;
}
/**
* Multiply an interval by an integer: stack it that many times. A negative
* number stacks it in the opposite direction, and zero gives a unison.
*
* @function
* @param {string} interval - the interval
* @param {number} times - an integer
* @return {string} the multiplied interval, or "" if times is not an integer
*
* @example
* Interval.multiply("5P", 3) // => "13M"
* Interval.multiply("2M", 3) // => "4A"
* Interval.multiply("3M", -2) // => "-5A"
* Interval.multiply("3m", 0) // => "1P"
*/
function multiply(name, times) {
	const i = interval(name);
	if (i.empty || !Number.isInteger(times)) return "";
	const [fifths, octs] = i.coord;
	return coordToInterval([fifths * times, octs * times]).name;
}
const IN = [
	1,
	2,
	2,
	3,
	3,
	4,
	5,
	5,
	6,
	6,
	7,
	7
];
const IQ = "P m M m M P d P m M m M".split(" ");
/**
* Get interval name from semitones number. Since there are several interval
* names for the same number, the name it's arbitrary, but deterministic.
*
* @param {Integer} num - the number of semitones (can be negative)
* @return {string} the interval name
* @example
* Interval.fromSemitones(7) // => "5P"
* Interval.fromSemitones(-7) // => "-5P"
*/
function fromSemitones(semitones) {
	const d = semitones < 0 ? -1 : 1;
	const n = Math.abs(semitones);
	const c = n % 12;
	const o = Math.floor(n / 12);
	return d * (IN[c] + 7 * o) + IQ[c];
}
/**
* Get the interval name between two notes or pitch classes, or "" if either
* is not valid.
*
* @example
* Interval.distance("C4", "G4") // => "5P"
* Interval.distance("G4", "C4") // => "-5P"
* Interval.distance("C", "E") // => "3M"
*/
const distance$3 = distance$1;
/**
* Add two intervals. It returns the interval name, or "" if either interval
* is not valid.
*
* @function
* @param {string} interval1
* @param {string} interval2
* @return {string} the added interval name
* @example
* Interval.add("3m", "5P") // => "7m"
* Interval.add("3M", "3M") // => "5A"
*/
const add = combinator((a, b) => [a[0] + b[0], a[1] + b[1]]);
/**
* Get a function that adds the given interval to another interval.
*
* @function
* @example
* ["1P", "2M", "3M"].map(Interval.addTo("5P")) // => ["5P", "6M", "7M"]
*/
const addTo = (interval) => (other) => add(interval, other);
/**
* Subtract the second interval from the first. It returns the interval name,
* or "" if either interval is not valid.
*
* @function
* @param {string} minuendInterval
* @param {string} subtrahendInterval
* @return {string} the subtracted interval name
* @example
* Interval.subtract('5P', '3M') // => '3m'
* Interval.subtract('3M', '5P') // => '-3m'
*/
const subtract = combinator((a, b) => [a[0] - b[0], a[1] - b[1]]);
/**
* Move an interval a number of perfect fifths up (or down, if negative),
* keeping its octave. It returns "" if the interval is not valid.
*
* @example
* Interval.transposeFifths("3M", 1) // => "7M"
* Interval.transposeFifths("5P", -1) // => "1P"
*/
function transposeFifths$1(interval, fifths) {
	const ivl = get$4(interval);
	if (ivl.empty) return "";
	const [nFifths, nOcts, dir] = ivl.coord;
	return coordToInterval([
		nFifths + fifths,
		nOcts,
		dir
	]).name;
}
/**
* Classify an interval as a perfect consonance (unison, fifth and octave), an
* imperfect consonance (thirds and sixths) or a dissonance (seconds, sevenths,
* the fourth, and every augmented or diminished interval).
*
* The spelling decides, not the sound: a diminished fourth sounds like a
* major third, but it's a dissonance. Direction and octaves don't change the
* consonance. Invalid intervals give an empty string.
*
* @function
* @param {string} interval - the interval
* @param {ConsonanceOptions} options - `consonantFourth: true` makes the
* perfect fourth a perfect consonance
* @return {string} "perfect", "imperfect", "dissonant" or ""
*
* @example
* Interval.consonance("5P") // => "perfect"
* Interval.consonance("10m") // => "imperfect"
* Interval.consonance("-6M") // => "imperfect"
* Interval.consonance("7m") // => "dissonant"
* Interval.consonance("4d") // => "dissonant"
* Interval.consonance("4P") // => "dissonant"
* Interval.consonance("4P", { consonantFourth: true }) // => "perfect"
*/
function consonance(name, options = {}) {
	const i = interval(name);
	if (i.empty) return "";
	const simple = (Math.abs(i.num) - 1) % 7 + 1;
	if (i.q === "P") {
		if (simple === 1 || simple === 5) return "perfect";
		if (simple === 4 && options.consonantFourth) return "perfect";
		return "dissonant";
	}
	if ((i.q === "M" || i.q === "m") && (simple === 3 || simple === 6)) return "imperfect";
	return "dissonant";
}
/**
* Is the interval a perfect or an imperfect consonance? See `consonance`.
*
* @function
* @param {string} interval - the interval
* @param {ConsonanceOptions} options - `consonantFourth: true` makes the
* perfect fourth a consonance
* @return {boolean} true if the interval is consonant, false if it's
* dissonant or invalid
*
* @example
* Interval.isConsonant("6M") // => true
* Interval.isConsonant("-12P") // => true
* Interval.isConsonant("2M") // => false
* Interval.isConsonant("4P") // => false
* Interval.isConsonant("4P", { consonantFourth: true }) // => true
*/
function isConsonant(name, options = {}) {
	const c = consonance(name, options);
	return c === "perfect" || c === "imperfect";
}
/** @deprecated */
var interval_default = {
	names: names$1,
	get: get$4,
	name: name$2,
	num: num$1,
	semitones,
	quality,
	fromSemitones,
	distance: distance$3,
	invert: invert$1,
	simplify: simplify$1,
	pitchClass: pitchClass$2,
	negate,
	abs,
	multiply,
	add,
	addTo,
	subtract,
	transposeFifths: transposeFifths$1,
	consonance,
	isConsonant
};
function combinator(fn) {
	return (a, b) => {
		const coordA = interval(a).coord;
		const coordB = interval(b).coord;
		if (coordA && coordB) return coordToInterval(fn(coordA, coordB)).name;
	};
}
// node_modules/@tonaljs/chord/dist/index.mjs
const SEVENTHS = [
	"7m",
	"7M",
	"7d"
];
const TONES = {
	"2": "9M",
	"4": "4P",
	"6": "6M",
	b6: "6m",
	"9": "9M",
	b9: "9m",
	"#9": "9A",
	"+9": "9A",
	"11": "11P",
	"#11": "11A",
	"+11": "11A",
	"#4": "11A",
	"+4": "11A",
	"13": "13M",
	b13: "13m",
	b5: "5d",
	"#5": "5A",
	"+5": "5A"
};
const FIFTHS = ["5d", "5A"];
const BARE = [
	"6",
	"9",
	"11",
	"13"
];
const MAJOR_SEVENTH = [
	"maj7",
	"Maj7",
	"ma7",
	"M7",
	"Δ7",
	"^7"
];
const DIMINISHED_EXTENSION = /^(dim|o|°)(9|11)(?!\d)/;
const EXTENSIONS = {
	"9": ["9M"],
	"11": ["9M", "11P"]
};
const TOKEN = /^(add)?([b#+]?\d+|no[35]|sus[24]?|maj7|Maj7|ma7|M7|Δ7|\^7)/;
/**
* Get the chord type of a symbol that isn't in the dictionary, written as a
* listed type followed by alteration tokens: `7b9#11`, `m7b5b9`, `7(b9,#9)`,
* `7(no3)`, `dim(maj7)`, `maj7sus4`, `7sus2`.
*
* A diminished chord with a ninth or an eleventh has the diminished seventh:
* `dim9` (or `o9`, `°9`) is `dim7(9)` and `dim11` is `dim7(9,11)`, and more
* tokens can follow (`o9b13`).
*
* It returns undefined when the symbol can't be read that way, or when a token
* would double an interval (`maj7maj7`, `sus4sus4`). When the resulting
* intervals are a listed type, it returns that type.
*/
function composeChordType(symbol) {
	const dim = DIMINISHED_EXTENSION.exec(symbol);
	if (dim) {
		const rest = symbol.slice(dim[0].length);
		const changes = rest ? parseChanges(rest) : [];
		const dim7 = get$3("dim7").intervals;
		return changes && compose([...dim7, ...EXTENSIONS[dim[2]]], changes);
	}
	for (let cut = symbol.length - 1; cut >= 0; cut--) {
		const rest = symbol.slice(cut);
		if (cut === 0 && !/^(\(|add|no)/.test(rest)) continue;
		const base = get$3(symbol.slice(0, cut));
		if (base.empty) continue;
		const changes = parseChanges(rest);
		const composed = changes && compose(base.intervals, changes);
		if (composed) return composed;
	}
}
function compose(base, changes) {
	let intervals = base;
	for (const change of changes) {
		intervals = change(intervals);
		if (!intervals) return void 0;
	}
	return new Set(intervals).size === intervals.length ? chordTypeOf(sortIntervals(intervals)) : void 0;
}
function parseChanges(src) {
	const changes = [];
	let rest = src;
	let inParens = false;
	while (rest.length) if (inParens && /^[,\s]/.test(rest)) rest = rest.slice(1);
	else if (!inParens && /^\s*\(/.test(rest)) {
		rest = rest.replace(/^\s*\(/, "");
		inParens = true;
		if (rest[0] === ")") return void 0;
	} else if (inParens && rest[0] === ")") {
		rest = rest.slice(1);
		inParens = false;
	} else {
		const m = TOKEN.exec(rest);
		const change = m && changeOf(m[1] === "add", m[2], inParens);
		if (!m || !change) return void 0;
		changes.push(change);
		rest = rest.slice(m[0].length);
	}
	return inParens || !changes.length ? void 0 : changes;
}
function changeOf(add, token, inParens) {
	if (token === "no3") return without(["3m", "3M"]);
	if (token === "no5") return without([
		"5P",
		"5d",
		"5A"
	]);
	if (token.startsWith("sus")) {
		const sus = token === "sus2" ? "2M" : "4P";
		return add ? void 0 : (ivls) => [...without(["3m", "3M"])(ivls), sus];
	}
	if (MAJOR_SEVENTH.includes(token)) {
		if (add) return void 0;
		return (ivls) => !inParens && ivls.some((ivl) => SEVENTHS.includes(ivl)) ? void 0 : [...without(["7m", "7d"])(ivls), "7M"];
	}
	const interval = TONES[token];
	if (!interval) return void 0;
	const natural = /^\d/.test(token);
	if (add ? FIFTHS.includes(interval) : natural && !BARE.includes(token)) return;
	if (!add && natural && !inParens) return void 0;
	return natural ? withInterval(interval) : altered(interval);
}
function without(remove) {
	return (ivls) => ivls.filter((ivl) => !remove.includes(ivl));
}
function withInterval(interval) {
	return (ivls) => ivls.includes(interval) ? ivls : [...ivls, interval];
}
function altered(interval) {
	const num = interval.slice(0, -1);
	const natural = num + ([
		"4",
		"5",
		"11"
	].includes(num) ? "P" : "M");
	return (ivls) => withInterval(interval)(without([natural])(ivls));
}
function sortIntervals(intervals) {
	return intervals.map((ivl, i) => [
		semitones(ivl),
		i,
		ivl
	]).sort((a, b) => a[0] - b[0] || a[1] - b[1]).map(([, , ivl]) => ivl);
}
function chordTypeOf(intervals) {
	const same = (other) => other.length === intervals.length && other.every((ivl) => intervals.includes(ivl));
	const listed = all$1().find((type) => same(type.intervals));
	if (listed) return listed;
	return {
		...get$7(intervals),
		name: "",
		quality: qualityOf(intervals),
		family: family(intervals),
		complexity: complexity(intervals),
		intervals,
		aliases: []
	};
}
function qualityOf(intervals) {
	return intervals.includes("5A") ? "Augmented" : intervals.includes("3M") ? "Major" : intervals.includes("5d") ? "Diminished" : intervals.includes("3m") ? "Minor" : "Unknown";
}
function degreeNumber(num) {
	return num === 9 || num === 11 || num === 13 ? num : (num - 1) % 7 + 1;
}
/**
* Get the degree name of an interval of a chord type.
* @private
*/
function intervalToDegree(ivl) {
	const i = get$4(ivl);
	if (i.empty || i.dir < 0) return "";
	return (i.alt < 0 ? "b".repeat(-i.alt) : "#".repeat(i.alt)) + degreeNumber(i.num);
}
const DEGREE = /^(b*|#*)([1-9]\d*)$/;
/**
* Get the interval of a degree name, or "" if it isn't one.
* @private
*/
function degreeToInterval(degree) {
	const m = DEGREE.exec(degree);
	if (!m) return "";
	const [, acc, numStr] = m;
	const num = +numStr;
	const alt = acc[0] === "b" ? -acc.length : acc.length;
	return num + ([
		1,
		4,
		5
	].includes((num - 1) % 7 + 1) ? alt === 0 ? "P" : alt > 0 ? "A".repeat(alt) : "d".repeat(-alt) : alt === 0 ? "M" : alt === -1 ? "m" : alt > 0 ? "A".repeat(alt) : "d".repeat(-alt - 1));
}
/**
* The number of a degree name, without its accidentals.
* @private
*/
function degreeNum$3(degree) {
	const m = DEGREE.exec(degree);
	return m ? +m[2] : NaN;
}
const PROBABLE = [
	"1",
	"b9",
	"9",
	"b3",
	"3",
	"11",
	"#11",
	"5",
	"b13",
	"13",
	"b7",
	"7"
];
/**
* Get the most probable degree of a note that isn't a chord tone. A minor
* third is "#9" over a major third, a fourth is "4" in a chord without third
* and a major sixth is "6" in a chord without seventh.
* @private
*/
function probableDegree(semitones, degrees) {
	const has = (num) => degrees.some((d) => degreeNum$3(d) === num);
	const s = (semitones % 12 + 12) % 12;
	return s === 3 && degrees.includes("3") ? "#9" : s === 5 && !has(3) ? "4" : s === 9 && !has(7) ? "6" : PROBABLE[s];
}
/**
* Sort the degrees of a chord by how much they define it:
*
* 1. the third, or for chords without third the 4th, 2nd or 11th that
*    replaces it
* 2. the seventh, or the 6th for chords without seventh
* 3. the fifth, if it's altered
* 4. the extension that names the chord (the highest one), then the altered
*    extensions
* 5. the root
* 6. the other extensions, implied by the one that names the chord
* 7. the fifth, if it's natural
*
* See `Chord.degreesByImportance` for the sources: Dobbins, *The Contemporary
* Jazz Pianist* vol. 2; Richards, *Exploring Jazz Piano*; Levine, *The Jazz
* Piano Book*; DeGreg, *Jazz Keyboard Harmony*; Haerle, *Jazz Piano Voicing
* Skills*.
*
* @private
*/
function sortByImportance(degrees) {
	const find = (...nums) => nums.map((num) => degrees.find((d) => degreeNum$3(d) === num)).find((d) => d !== void 0);
	const third = find(3, 4, 2, 11);
	const fifth = find(5);
	const seventh = find(7, 6);
	const root = find(1);
	const extensions = degrees.filter((d) => d !== third && d !== fifth && d !== seventh && d !== root);
	const named = extensions.reduce((top, d) => top === void 0 || degreeNum$3(d) > degreeNum$3(top) ? d : top, void 0);
	const isAltered = (d) => d[0] === "b" || d[0] === "#";
	const altered = extensions.filter((d) => d !== named && isAltered(d));
	const implied = extensions.filter((d) => d !== named && !isAltered(d));
	return [
		third,
		seventh,
		fifth !== "5" ? fifth : void 0,
		named,
		...altered,
		root,
		...implied,
		fifth === "5" ? fifth : void 0
	].filter((d) => d !== void 0);
}
/**
* The tensions of a chord by its 3rd, 5th and 7th, before removing the ones
* the chord already says (see `tensionsOf`).
*
* Sources, both read on the books' pages:
*
* - Ted Pease, *Jazz Composition: Theory and Practice*, "Available Tensions by
*   Chord Type", p. xv.
* - John Novello, *The Contemporary Keyboardist*, "Tension Chart", example 5B,
*   p. 96.
*
* They agree on the dominant 7th, maj7, mMaj7, augmented 7th and dim7 (a
* whole step above each chord tone). Tensions marked "rare" (Pease) or "used
* less often" (Novello, circled) are left out. Where they differ:
*
* - 6 and m6: the major 7th is Pease's "special situation"; Novello leaves it
*   out (and circles #11 on m6, left out).
* - m7: 9 and 11. Pease takes b9, b13 and 13 from the mode (Phrygian, Aeolian,
*   Dorian) and Novello circles the 13, so they come from a scale.
* - m7b5: Novello circles b9; the 9 is in both.
* - 7sus4: neither table has a row; the b9 is Mark Levine's susb9 (*The Jazz
*   Piano Book*, ch. 9).
*
* @private
*/
function baseTensions(formula) {
	const has = (...degrees) => degrees.some((d) => formula.includes(d));
	if (has("b3")) {
		if (has("b5") && has("bb7")) return [
			"9",
			"11",
			"b13",
			"7"
		];
		if (has("b5")) return [
			"9",
			"11",
			"b13"
		];
		if (has("7")) return [
			"9",
			"11",
			"13"
		];
		if (has("6")) return [
			"9",
			"11",
			"7"
		];
		return ["9", "11"];
	}
	if (has("3")) {
		if (has("b7") && has("#5")) return ["9", "#11"];
		if (has("b7")) return [
			"b9",
			"9",
			"#9",
			"#11",
			"b13",
			"13"
		];
		if (has("#5")) return ["9", "#11"];
		if (has("6")) return [
			"9",
			"#11",
			"7"
		];
		return [
			"9",
			"#11",
			"13"
		];
	}
	if (has("b7")) return [
		"b9",
		"9",
		"13"
	];
	return [
		"9",
		"11",
		"13"
	];
}
/** The pitch class of a degree name, from the root (0 to 11), or -1. @private */
function degreePc(degree) {
	const ivl = degreeToInterval(degree);
	return ivl ? (semitones(ivl) % 12 + 12) % 12 : -1;
}
/**
* The tensions of a chord from its formula: the base tensions without the
* ones the chord already says. @private
*/
function tensionsOf(formula) {
	if (!formula.length) return [];
	const tones = new Set(formula.map(degreePc));
	const has = (d) => formula.includes(d);
	const major = has("3");
	return baseTensions(formula).filter((t) => {
		if (tones.has(degreePc(t))) return false;
		if (major && t === "9" && (has("b9") || has("#9"))) return false;
		if (major && (t === "b9" || t === "#9") && has("9")) return false;
		if (t === "b13" && has("13")) return false;
		if (t === "13" && has("b13")) return false;
		return true;
	});
}
/**
* The pitch classes (from the root) that are another form of a chord's 3rd,
* 5th or 7th: the slots the chord fills. @private
*/
function slotPcs(formula) {
	const has = (...degrees) => degrees.some((d) => formula.includes(d));
	const pcs = [];
	if (has("b3", "3")) pcs.push(3, 4);
	if (has("b5", "5", "#5")) pcs.push(6, 7, 8);
	if (has("bb7")) pcs.push(9, 10, 11);
	else if (has("b7", "7")) pcs.push(10, 11);
	return new Set(pcs);
}
/**
* A note (pitch class from the root) that clashes with a chord: a half step
* above a chord tone, or another form of its 3rd, 5th or 7th, unless it's a
* tension. Chord tones never clash. @private
*/
function clashes(pc, tones, slots, tensions) {
	if (tones.has(pc) || tensions.has(pc)) return false;
	return tones.has((pc + 11) % 12) || slots.has(pc);
}
/**
* The common chord scales, in the order they are preferred: the modes of
* major, melodic minor and harmonic minor, the two diminished scales and
* whole tone. @private
*/
const COMMON_CHORD_SCALES = [
	"major",
	"dorian",
	"phrygian",
	"lydian",
	"mixolydian",
	"aeolian",
	"locrian",
	"melodic minor",
	"dorian b2",
	"lydian augmented",
	"lydian dominant",
	"mixolydian b6",
	"locrian #2",
	"altered",
	"harmonic minor",
	"locrian 6",
	"major augmented",
	"dorian #4",
	"phrygian dominant",
	"lydian #9",
	"ultralocrian",
	"whole-half diminished",
	"half-whole diminished",
	"whole tone"
];
/** The pitch classes of a chroma ("101011010101"), rotated by `from`. @private */
function chromaPcs(chroma, from = 0) {
	const pcs = [];
	for (let i = 0; i < chroma.length; i++) if (chroma[i] === "1") pcs.push((i - from + 12) % 12);
	return pcs;
}
const simple = (degree) => (degreeNum$3(degree) - 1) % 7 + 1;
const pcDistance = (a, b) => {
	const d = ((b - a) % 12 + 12) % 12;
	return d > 6 ? d - 12 : d;
};
function closest(candidates, degree) {
	if (candidates.includes(degree)) return degree;
	const pc = degreePc(degree);
	let best = candidates[0];
	let bestDist = Infinity;
	for (const candidate of candidates) {
		const d = pcDistance(pc, degreePc(candidate));
		const dist = Math.abs(d) - (d > 0 ? .5 : 0);
		if (dist < bestDist) {
			best = candidate;
			bestDist = dist;
		}
	}
	return best;
}
/**
* The degree of a chord (its formula and tensions) that plays the role of a
* degree, by the rules of `Chord.fitDegree`. `scale` are the scale's degrees
* counted from the chord's root. @private
*/
function fitDegreeIn(degree, formula, tensions, scale) {
	const num = simple(degree);
	const pc = degreePc(degree);
	if (Number.isNaN(num) || pc < 0 || !formula.length) return "";
	const sameNumber = (list) => list.filter((d) => simple(d) === num);
	if (formula.includes(degree)) return degree;
	const inScale = !scale || scale.some((d) => degreePc(d) === pc);
	if (tensions.includes(degree) && inScale) return degree;
	const tones = sameNumber(formula);
	if (tones.length) return closest(tones, degree);
	const samePc = formula.find((d) => degreePc(d) === pc);
	if (samePc) return samePc;
	if (scale) {
		const step = scale.find((d) => simple(d) === num);
		if (step) return step.replace(/\d+$/, "") + degreeNum$3(degree);
	}
	const available = sameNumber(tensions);
	if (available.length) return closest(available, degree);
	if (num === 3) {
		const sus = formula.find((d) => simple(d) === 4 || simple(d) === 2);
		if (sus) return sus;
	}
	return degree;
}
const CONTAINED_TYPES = [
	"M",
	"m",
	"dim",
	"aug",
	"maj7",
	"7",
	"m7",
	"m7b5",
	"dim7",
	"mMaj7",
	"6",
	"m6"
].map((name) => ({
	name,
	symbol: name === "M" ? "" : name,
	intervals: get$3(name).intervals
}));
const accidentals$1 = (pc) => pc.length - 1;
function rooted(chordName) {
	const chord = get$5(chordName);
	return chord.empty || !chord.tonic ? void 0 : chord;
}
const has = (chordName, ...degrees) => {
	const f = formula(chordName);
	return degrees.every((d) => f.includes(d));
};
const isDominant = (chordName) => has(chordName, "3", "b7");
const isTarget = (chordName) => has(chordName, "5");
const seventh = (root) => note$1(root).pc + "7";
/**
* Get the tritone substitute of a dominant chord: the same type a tritone
* away, which keeps its 3rd and 7th (swapped) and resolves down a half step.
* The root is spelled as a diminished 5th or an augmented 4th above, whichever
* has fewer accidentals (the diminished 5th on a tie). The substitute of the
* substitute is the chord, spelled as given when its root is natural (F#7
* gives C7, which gives Gb7). A slash bass moves with the root.
*
* It returns "" if the chord isn't a dominant (a major 3rd and a minor 7th)
* or has no root.
*
* @example
* Chord.tritoneSubstitute("G7"); // => "Db7"
* Chord.tritoneSubstitute("Db7"); // => "G7"
* Chord.tritoneSubstitute("F#7"); // => "C7"
* Chord.tritoneSubstitute("G7b9"); // => "Db7b9"
* Chord.tritoneSubstitute("Gm7"); // => ""
*/
function tritoneSubstitute(chordName) {
	const chord = rooted(chordName);
	if (!chord || !isDominant(chordName)) return "";
	const flat = transpose$1(chord.tonic, "5d");
	const sharp = transpose$1(chord.tonic, "4A");
	return transpose$2(chordName, accidentals$1(sharp) < accidentals$1(flat) ? "4A" : "5d");
}
/**
* The secondary dominant of a chord: the 7 chord a perfect 5th above its
* root, which resolves to it ("V7 of" the chord).
*
* It returns "" if the chord has no root or no perfect 5th (diminished and
* augmented chords aren't tonicised).
*
* @private
*/
function secondaryDominant(chordName) {
	const chord = rooted(chordName);
	if (!chord || !isTarget(chordName)) return "";
	return seventh(transpose$1(chord.tonic, "5P"));
}
/**
* The related ii of a dominant chord: the m7 a perfect 5th above its
* root, which goes before it (Dm7 before G7). It's an m7b5 with
* `minor: true`, for a dominant that resolves to a minor chord; without the
* option, it's an m7b5 when the dominant has a b9.
*
* It returns "" if the chord isn't a dominant (a major 3rd and a minor 7th)
* or has no root.
*
* @private
*/
function relatedTwo(chordName, options = {}) {
	const chord = rooted(chordName);
	if (!chord || !isDominant(chordName)) return "";
	const minor = options.minor ?? has(chordName, "b9");
	return note$1(transpose$1(chord.tonic, "5P")).pc + (minor ? "m7b5" : "m7");
}
/**
* The backdoor dominant of a chord: the 7 chord a whole step below its
* root, which resolves up to it (Bb7 to C, often after Fm7).
*
* It returns "" if the chord has no root or no perfect 5th.
*
* @private
*/
function backdoor(chordName) {
	const chord = rooted(chordName);
	if (!chord || !isTarget(chordName)) return "";
	return seventh(transpose$1(chord.tonic, "-2M"));
}
/**
* The passing diminished chord between two chords whose roots are a whole
* step apart, going up: the dim7 a half step below the second chord (its
* rootless V7b9), as in I-#I°7-ii, ii-#II°7-iii, IV-#IV°7-V or V-#V°7-vi.
*
* It returns "" if the second root isn't a major 2nd above the first, as
* spelled, or a chord has no root.
*
* @private
*/
function passingDiminished(from, to) {
	const a = rooted(from);
	const b = rooted(to);
	if (!a || !b) return "";
	if (note$1(transpose$1(a.tonic, "2M")).pc !== note$1(b.tonic).pc) return "";
	return note$1(transpose$1(b.tonic, "-2m")).pc + "dim7";
}
/**
* The chords built on another tone of a chord with only its notes: Em in
* Cmaj7, Bm7b5 and Dm6 in G9. They can take the chord's place (a chord on its
* 3rd is the chord without root). The types are the triads (M, m, dim, aug),
* the 7th chords (maj7, 7, m7, m7b5, dim7, mMaj7) and 6 and m6:
*
* - the notes must be the chord's notes as spelled, not only the same pitch
*   classes;
* - on each root, only the largest types (Em7, not Em, when both fit);
* - a result whose notes are all in another result is dropped (Gm in Cm9,
*   inside Ebmaj7).
*
* In the order of the chord's notes, the largest first. It returns `[]` if
* the chord has no root.
*
* @private
*/
function contained(chordName) {
	const chord = rooted(chordName);
	if (!chord) return [];
	const pcs = new Set(chord.notes.map((n) => note$1(n).pc));
	const root = note$1(chord.tonic).pc;
	const found = [];
	for (const tone of chord.notes) {
		const pc = note$1(tone).pc;
		if (pc === root || found.some((f) => f.symbol.startsWith(pc + "|"))) continue;
		const fits = CONTAINED_TYPES.map((type) => ({
			symbol: pc + "|" + type.symbol,
			notes: type.intervals.map((ivl) => note$1(transpose$1(pc, ivl)).pc)
		})).filter((c) => c.notes.every((n) => pcs.has(n)));
		const largest = fits.filter((c) => !fits.some((other) => other.notes.length > c.notes.length && c.notes.every((n) => other.notes.includes(n))));
		found.push(...largest.sort((a, b) => b.notes.length - a.notes.length));
	}
	return found.filter((c) => !found.some((other) => other.notes.length > c.notes.length && c.notes.every((n) => other.notes.includes(n)))).map((c) => c.symbol.replace("|", ""));
}
const PLAIN = [
	"C",
	"Db",
	"D",
	"Eb",
	"E",
	"F",
	"F#",
	"G",
	"Ab",
	"A",
	"Bb",
	"B"
];
const simpleRoot = (pc) => accidentals$1(pc) < 2 ? pc : PLAIN[note$1(pc).chroma];
/**
* Get the chords that have a note as a chord tone or a tension
* (`Chord.tensions`), with the note's degree in each: the chords that can
* harmonise a melody note. The types are maj7, 7 and m7 by default (as Pease
* harmonises a melody note), or `types`.
*
* By type, then by degree: the chord tones in the formula's order, then the
* tensions. A root is spelled by interval from the note, and one with a
* double accidental is simplified. It returns `[]` for an invalid note or
* type.
*
* @example
* Chord.containing("C").slice(0, 4); // => [{ chord: "Cmaj7", degree: "1" }, { chord: "Abmaj7", degree: "3" }, { chord: "Fmaj7", degree: "5" }, { chord: "Dbmaj7", degree: "7" }]
* Chord.containing("C", { types: ["m7b5"] }).map((c) => c.chord); // => ["Cm7b5", "Am7b5", "F#m7b5", "Dm7b5", "Bbm7b5", "Gm7b5", "Em7b5"]
*/
function containing(noteName, options = {}) {
	const n = note$1(noteName);
	if (n.empty) return [];
	const types = options.types ?? [
		"maj7",
		"7",
		"m7"
	];
	const result = [];
	for (const type of types) {
		const chordType = get$3(type);
		if (chordType.empty) return [];
		const symbol = chordType.aliases.includes(type) ? type : chordType.aliases[0];
		const f = formula(symbol);
		for (const degree of [...f, ...tensionsOf(f)]) {
			const ivl = degreeToInterval(degree);
			const root = simpleRoot(note$1(transpose$1(n.pc, "-" + ivl)).pc);
			if (!root || getChord(symbol, root).empty) continue;
			result.push({
				chord: root + (symbol === "M" ? "" : symbol),
				degree
			});
		}
	}
	return result;
}
/**
* Get the substitutes of a chord: the chords that can take its place, each
* with its kind. A substitute is one chord, or two when it adds a chord (the
* related ii before a dominant, or an approach chord before `next`). Roots
* are spelled by interval from the chord's root. A dominant has a major 3rd
* and a minor 7th; a target has a perfect 5th (not diminished or augmented).
* In this order, skipping what doesn't apply:
*
* 1. "tritone substitute": for a dominant, `Chord.tritoneSubstitute`: Db7
*    for G7;
* 2. "backdoor": for a dominant, the 7 chord a whole step below its target
*    (a 4th up): Bb7 for G7;
* 3. "contained": the triads (M, m, dim, aug), 7th chords (maj7, 7, m7,
*    m7b5, dim7, mMaj7), 6 and m6 built on another chord tone with only the
*    chord's notes, as spelled; the largest on each root, and none whose
*    notes are all in another one: Em for Cmaj7, Bm7b5 and Dm6 for G9;
* 4. "related ii": for a dominant, the m7 a 5th above its root, then the
*    chord: Dm7 G7; an m7b5 on a b9 dominant, or with `minor: true`;
* 5. "secondary dominant": with a target as `next`, the chord, then the 7
*    chord a 5th above `next`: C A7 before Dm7;
* 6. "substitute dominant": with `next`, the chord, then the tritone
*    substitute of that dominant: C Eb7 before Dm7;
* 7. "passing diminished": with `next` a whole step up (a major 2nd as
*    spelled), the chord, then the dim7 a half step below `next` (its
*    rootless V7b9): C C#dim7 before Dm7.
*
* An approach chord that is the chord itself is skipped (G7 is already the
* secondary dominant of C). `kinds` keeps only those kinds, in the same
* order. It returns `[]` if the chord has no root. `Key.substitutes` adds
* the key's own: diatonic and borrowed chords.
*
* @example
* Chord.substitutes("G7");
* // => [{ chords: ["Db7"], kind: "tritone substitute" }, { chords: ["Bb7"], kind: "backdoor" }, { chords: ["Bdim"], kind: "contained" }, { chords: ["Dm7", "G7"], kind: "related ii" }]
* Chord.substitutes("G9", { kinds: ["contained"] }).map((s) => s.chords[0]); // => ["Bm7b5", "Dm6"]
* Chord.substitutes("G7", { kinds: ["related ii"], minor: true }); // => [{ chords: ["Dm7b5", "G7"], kind: "related ii" }]
* Chord.substitutes("C", { next: "Dm7" }).map((s) => s.chords);
* // => [["C", "A7"], ["C", "Eb7"], ["C", "C#dim7"]]
*/
function substitutes(chordName, options = {}) {
	const chord = rooted(chordName);
	if (!chord) return [];
	const result = [];
	const kinds = options.kinds;
	const add = (kind, ...chords) => {
		if ((!kinds || kinds.includes(kind)) && chords.every((c) => c)) result.push({
			chords,
			kind
		});
	};
	const name = chordName;
	if (isDominant(name)) {
		add("tritone substitute", tritoneSubstitute(name));
		add("backdoor", backdoor(transpose$1(chord.tonic, "4P")));
	}
	for (const c of contained(name)) add("contained", c);
	if (isDominant(name)) add("related ii", relatedTwo(name, { minor: options.minor }), name);
	const next = options.next;
	if (next && rooted(next)) {
		const same = (approach) => approach && rooted(approach)?.symbol === chord.symbol ? "" : approach;
		const dominant = secondaryDominant(next);
		add("secondary dominant", name, same(dominant));
		add("substitute dominant", name, same(tritoneSubstitute(dominant)));
		add("passing diminished", name, passingDiminished(name, next));
	}
	return result;
}
const NoChord = {
	empty: true,
	name: "",
	symbol: "",
	root: "",
	bass: "",
	rootDegree: 0,
	type: "",
	tonic: null,
	setNum: NaN,
	quality: "Unknown",
	family: "",
	complexity: 0,
	chroma: "",
	normalized: "",
	aliases: [],
	notes: [],
	intervals: []
};
/**
* "No chord", as `N.C.` is written in charts. Unlike an unknown symbol it
* isn't empty, but it has no notes.
*/
const NoChordSymbol = {
	...NoChord,
	empty: false,
	name: "no chord",
	symbol: "N.C.",
	type: "no chord",
	aliases: ["N.C.", "NC"]
};
const isNoChord = (name) => /^N\.?C\.?$/i.test(name);
/**
* Split a chord name into `[tonic, type, bass]`. Each part is a string that is
* `""` when missing, and a name without tonic is all type. It never throws.
*
* It only splits the name: it doesn't check that the chord type exists, nor
* that the bass is a chord note. The bass is only accepted as a pitch class.
*
* @function
* @param {string} name - the chord name
* @return {Array} an array with [tonic, type, bass]
* @example
* Chord.tokenize("Cmaj7"); // => ["C", "maj7", ""]
* Chord.tokenize("Cmaj7/E"); // => ["C", "maj7", "E"]
* Chord.tokenize("mMaj7"); // => ["", "mMaj7", ""]
* Chord.tokenize("Cnonsense"); // => ["C", "nonsense", ""]
*/
function tokenize(name) {
	if (typeof name !== "string") return [
		"",
		"",
		""
	];
	const [letter, acc, oct, type] = tokenizeNote(name);
	if (letter === "") return tokenizeBass("", name);
	else if (letter === "A" && type === "ug") return tokenizeBass("", "aug");
	else return tokenizeBass(letter + acc, oct + type);
}
function tokenizeBass(note, chord) {
	const split = chord.split("/");
	if (split.length === 1) return [
		note,
		split[0],
		""
	];
	const [letter, acc, oct, type] = tokenizeNote(split[1]);
	if (letter !== "" && oct === "" && type === "") return [
		note,
		split[0],
		letter + acc
	];
	else return [
		note,
		chord,
		""
	];
}
/**
* Get a chord from its symbol, as an object with `notes`, `intervals`,
* `symbol`, `name`, `tonic`, `bass`, `quality` and more. The symbol can have a
* tonic and a bass (`"C7/E"`), and the chord can be given as tokens
* `[tonic, type, bass]`. Without a tonic, the chord has intervals but no notes.
* It returns `{ empty: true, ... }` if the symbol isn't valid.
*
* A symbol that isn't listed can be a listed type with alterations
* (`"Cm7b5b9"`, `"C7(b9,#9)"`, `"Co9"`), with or without spaces between them
* (`"Cm7 b9"` is `"Cm7b9"`). `"N.C."` ("no chord") isn't empty but has no
* notes.
*
* Use `Chord.getChord` when the type, tonic and bass are already separated.
*
* @example
* Chord.get("Cmaj7").notes; // => ["C", "E", "G", "B"]
* Chord.get("C7/E").notes; // => ["E", "G", "Bb", "C"]
* Chord.get(["C", "maj7"]).symbol; // => "Cmaj7"
* Chord.get("Cm7 b9").symbol; // => "Cm7b9"
* Chord.get("Co9").notes; // => ["C", "Eb", "Gb", "Bbb", "D"]
* Chord.get("nonsense").empty; // => true
*/
function get$5(src) {
	if (Array.isArray(src)) return getChord(src[1] || "", src[0], src[2]);
	else if (typeof src !== "string" || src === "") return NoChord;
	else {
		const [tonic, type, bass] = tokenize(src);
		const chord = getChord(type, tonic, bass);
		return chord.empty ? getChord(src) : chord;
	}
}
/**
* Get a chord from a chord type name, an optional tonic and an optional bass.
* It returns the same object as `Chord.get`, and `{ empty: true, ... }` if the
* type, the tonic or the bass isn't valid. Unlike `Chord.get`, the type isn't
* parsed from a symbol: `Chord.getChord("maj7", "C")` is `Chord.get("Cmaj7")`.
*
* @param typeName - the chord type name or alias, like "maj7"
* @param [optionalTonic] - the tonic: without it the chord has no notes
* @param [optionalBass] - the bass note, a pitch class (requires a tonic)
*
* @example
* Chord.getChord("maj7", "C").notes; // => ["C", "E", "G", "B"]
* Chord.getChord("maj7", "C", "E").notes; // => ["E", "G", "B", "C"]
* Chord.getChord("maj7", "C", "E").symbol; // => "Cmaj7/E"
* Chord.getChord("maj7").intervals; // => ["1P", "3M", "5P", "7M"]
*/
function getChord(typeName, optionalTonic, optionalBass) {
	if (typeof typeName !== "string") return NoChord;
	if (!optionalTonic && !optionalBass && isNoChord(typeName)) return NoChordSymbol;
	let listed = get$3(typeName);
	let composed = listed.empty ? composeChordType(typeName) : void 0;
	const compact = typeName.replace(/\s+/g, "");
	if (listed.empty && !composed && compact !== typeName) {
		typeName = compact;
		listed = get$3(typeName);
		composed = listed.empty ? composeChordType(typeName) : void 0;
	}
	const type = composed || listed;
	const tonic = note$1(optionalTonic || "");
	const bass = note$1(optionalBass || "");
	if (type.empty || optionalTonic && tonic.empty || optionalBass && bass.empty) return NoChord;
	const bassInterval = distance$1(tonic.pc, bass.pc);
	const bassIndex = type.intervals.indexOf(bassInterval);
	const hasRoot = bassIndex >= 0;
	const root = hasRoot ? bass : note$1("");
	const rootDegree = bassIndex === -1 ? NaN : bassIndex + 1;
	const hasBass = bass.pc && bass.pc !== tonic.pc;
	const intervals = Array.from(type.intervals);
	if (hasRoot) for (let i = 1; i < rootDegree; i++) {
		const num = intervals[0][0];
		const quality = intervals[0][1];
		const newNum = parseInt(num, 10) + 7;
		intervals.push(`${newNum}${quality}`);
		intervals.shift();
	}
	else if (hasBass) {
		const ivl = subtract(distance$1(tonic.pc, bass.pc), "8P");
		if (ivl) intervals.unshift(ivl);
	}
	const notes = tonic.empty ? [] : intervals.map((i) => transpose$1(tonic.pc, i));
	typeName = composed || type.aliases.indexOf(typeName) !== -1 ? typeName : type.aliases[0];
	const symbol = `${tonic.empty ? "" : tonic.pc}${typeName}${hasRoot && rootDegree > 1 ? "/" + root.pc : hasBass ? "/" + bass.pc : ""}`;
	const tonicName = optionalTonic ? tonic.pc : "";
	const name = `${type.name ? `${tonicName ? tonicName + " " : ""}${type.name}` : tonicName + typeName}${hasRoot && rootDegree > 1 ? " over " + root.pc : hasBass ? " over " + bass.pc : ""}`;
	return {
		...type,
		name,
		symbol,
		tonic: tonic.pc,
		type: type.name,
		root: root.pc,
		bass: hasBass ? bass.pc : "",
		intervals,
		rootDegree,
		notes
	};
}
/**
* An alias of `Chord.get`, handy when importing from `@tonaljs/chord`.
*
* @example
* Chord.chord("Dm7").symbol; // => "Dm7"
*/
const chord$1 = get$5;
/**
* Transpose a chord symbol by an interval, keeping its type and transposing
* its tonic and bass. It returns the symbol as is if it has no tonic (or isn't
* a chord), so it doesn't check that the type is valid.
*
* @param {string} chordName - the chord symbol
* @param {string} interval - the interval name, like "P4"
* @return {string} the transposed chord symbol
*
* @example
* Chord.transpose("Dm7", "P4"); // => "Gm7"
* Chord.transpose("C/E", "M2"); // => "D/F#"
* Chord.transpose("nonsense", "P4"); // => "nonsense"
*/
function transpose$2(chordName, interval) {
	const [tonic, type, bass] = tokenize(chordName);
	if (!tonic) return chordName;
	const tr = transpose$1(bass, interval);
	const slash = tr ? "/" + tr : "";
	return transpose$1(tonic, interval) + type + slash;
}
/**
* Get the names of the scale types that contain all the notes of a chord, as
* type names without tonic. It returns `[]` if the chord isn't valid.
*
* Without options the list is in the order of the scale catalogue. With a
* `key` it's ranked, and the first one is the chord's scale in that key
* (`Chord.chordScale`):
*
* 1. the key's own mode on the chord's root, when it contains the chord;
* 2. the common chord scales (the modes of major, melodic minor and harmonic
*    minor, the two diminished scales and whole tone) that agree with the
*    chord: none of their notes is another form of the chord's 3rd, 5th or 7th
*    unless it's one of its tensions (so dorian #4, with a natural 5th, doesn't
*    agree with m7b5);
* 3. the common chord scales that don't agree with the chord;
* 4. every other scale.
*
* Within each group: fewest notes outside the key first, then the scales of
* seven notes, then the ones that share more notes with the key, then the
* order of the list above (and the catalogue order). It returns `[]` if a key
* is given and isn't valid, or the chord has no tonic.
*
* The rule ranks by notes, not by function: in a key every diatonic chord gets
* the scale `Key` gives it, secondary dominants get mixolydian (to a major
* chord) or phrygian dominant (to a minor chord), but a tritone substitute gets
* phrygian dominant, not the lydian dominant the books give it.
*
* @param name - the chord symbol
* @param options - the key, and the tensions to use instead of `Chord.tensions`
* @example
* Chord.chordScales("C7b9"); // => ["phrygian dominant", "flamenco", "phrygian b4", "mixolydian b2", "spanish heptatonic", "half-whole diminished", "chromatic"]
* Chord.chordScales("D7", { key: "C major" }).slice(0, 3); // => ["mixolydian", "lydian dominant", "mixolydian b6"]
* Chord.chordScales("E7", { key: "C major" })[0]; // => "phrygian dominant"
*/
function chordScales(name, options) {
	const isChordIncluded = isSupersetOf(get$5(name).chroma);
	const names = all$2().filter((scale) => isChordIncluded(scale.chroma)).map((scale) => scale.name);
	if (!options?.key) return names;
	return rankScales(name, names, options);
}
/**
* Get the scale of a chord, as a full name: the first of its ranked chord
* scales (see `Chord.chordScales`). It returns "" if the chord has no tonic,
* the key isn't valid, or no scale contains the chord.
*
* Without a key the common chord scales that agree with the chord come first,
* in the order of their list: so C7 gets mixolydian, Cm7b5 locrian and Cdim7
* the whole-half diminished scale.
*
* @param name - the chord symbol
* @param options - the key, and the tensions to use instead of `Chord.tensions`
* @example
* Chord.chordScale("Dm7", { key: "C major" }); // => "D dorian"
* Chord.chordScale("D7", { key: "C major" }); // => "D mixolydian"
* Chord.chordScale("A7", { key: "C major" }); // => "A mixolydian b6"
* Chord.chordScale("Bdim7", { key: "C major" }); // => "B diminished"
* Chord.chordScale("Cdim7"); // => "C diminished"
*/
function chordScale(name, options = {}) {
	const chord = get$5(name);
	if (chord.empty || !chord.tonic) return "";
	const ranked = rankScales(name, chordScales(name), options);
	return ranked.length ? `${chord.tonic} ${ranked[0]}` : "";
}
function chordPcs(name, tensions) {
	const chord = get$5(name);
	const root = note$1(chord.tonic || "");
	if (chord.empty || root.empty) return void 0;
	const f = formula(name);
	const tones = new Set(f.map(degreePc));
	const bass = note$1(chord.bass);
	if (!bass.empty) tones.add((bass.chroma - root.chroma + 12) % 12);
	const list = tensions ?? tensionsOf(f);
	return {
		root: root.chroma,
		tones,
		slots: slotPcs(f),
		tensions: new Set(list.map(degreePc).filter((pc) => pc >= 0))
	};
}
function keyPcs(key, from) {
	const i = key.indexOf(" ");
	if (i === -1) return void 0;
	const tonic = note$1(key.slice(0, i));
	const type = get$6(key.slice(i + 1));
	if (tonic.empty || type.empty) return void 0;
	return chromaPcs(type.chroma, (from - tonic.chroma + 12) % 12);
}
function rankScales(name, names, options) {
	const pcs = chordPcs(name, options.tensions);
	if (!pcs) return [];
	const key = options.key ? keyPcs(options.key, pcs.root) : void 0;
	if (options.key && !key) return [];
	const inKey = new Set(key ?? []);
	const common = COMMON_CHORD_SCALES.map((n) => get$6(n).name);
	return names.map((scaleName, i) => {
		const scale = chromaPcs(get$6(scaleName).chroma);
		const out = key ? scale.filter((pc) => !inKey.has(pc)).length : 0;
		const order = common.indexOf(scaleName);
		const agrees = !scale.some((pc) => pcs.slots.has(pc) && !pcs.tones.has(pc) && !pcs.tensions.has(pc));
		return {
			scaleName,
			group: key !== void 0 && out === 0 && scale.length === inKey.size ? 0 : order === -1 ? 3 : agrees ? 1 : 2,
			out,
			notSeven: scale.length === 7 ? 0 : 1,
			shared: key ? scale.length - out : 0,
			order: order === -1 ? common.length + i : order
		};
	}).sort((a, b) => a.group - b.group || a.out - b.out || a.notSeven - b.notSeven || b.shared - a.shared || a.order - b.order).map((r) => r.scaleName);
}
/**
* Get the tensions of a chord: the notes a chord can add without changing
* what it is, as degree names (`b9`, `9`, `#9`, `11`, `#11`, `b13`, `13`, and
* `7` on 6, m6 and dim7 chords), counted from the major scale of the root as
* in `Chord.formula`. It works with a chord type alone, and returns `[]` if
* the chord isn't valid.
*
* The tensions come from a table by the chord's 3rd, 5th and 7th (from Ted
* Pease, *Jazz Composition*, p. xv, and John Novello, *The Contemporary
* Keyboardist*, p. 96):
*
* | Chord | Tensions |
* |---|---|
* | maj7, major triad | 9, #11, 13 |
* | 6 | 9, #11, 7 |
* | augmented, 7#5 | 9, #11 |
* | 7 | b9, 9, #9, #11, b13, 13 |
* | 7sus4 | b9, 9, 13 |
* | mMaj7 | 9, 11, 13 |
* | m6 | 9, 11, 7 |
* | m7, minor triad | 9, 11 |
* | m7b5, diminished triad | 9, 11, b13 |
* | dim7 | 9, 11, b13, 7 |
* | no 3rd | 9, 11, 13 |
*
* Then the ones the chord already says are left out: a tension with the
* pitch class of a chord tone (C9 has no 9 tension, C7b5 no #11); over a major
* 3rd, a written b9 or #9 leaves out the 9 and a written 9 leaves out b9 and
* #9; a written 13 leaves out b13, and a written b13 leaves out 13.
*
* The 13 on m7 is a tension only in Dorian: `Chord.classify` takes it from a
* key or scale. To use other tensions, pass them as the `tensions` option of
* `classify`, `chordScales` and `chordScale`.
*
* @param name - the chord symbol or type
* @example
* Chord.tensions("C7"); // => ["b9", "9", "#9", "#11", "b13", "13"]
* Chord.tensions("Cmaj7"); // => ["9", "#11", "13"]
* Chord.tensions("C7b9"); // => ["#9", "#11", "b13", "13"]
* Chord.tensions("m7"); // => ["9", "11"]
* Chord.tensions("Cdim7"); // => ["9", "11", "b13", "7"]
*/
function tensions(name) {
	return tensionsOf(formula(name));
}
/**
* Get what a note is over a chord: a chord tone, a tension, an avoid note, or
* outside. Only its pitch class counts. It returns "" if the chord has no
* tonic, or the note, scale or key isn't valid.
*
* The rule, in order:
*
* 1. "chord tone": a note of the chord (the bass of a slash chord too).
* 2. "avoid": a half step above a chord tone, or another form of the chord's
*    3rd, 5th or 7th (the major 3rd over a minor chord, the 5th over a b5, the
*    b7 over a maj7), unless it's one of the chord's tensions. So b9 on a
*    dominant is a tension, and F on Cmaj7 is avoid.
* 3. "tension": without a scale, one of `Chord.tensions`; with a scale, any
*    other note of the scale.
* 4. "outside": everything else (with a scale, a note not in it).
*
* The scale is `scale`, or the chord's scale in `key` (`Chord.chordScale`).
* `tensions` is used instead of `Chord.tensions(chord)`, both for the avoid
* exception and as the tensions without a scale.
*
* An avoid note is a note to handle with care, not a wrong one (Mark Levine,
* *The Jazz Piano Book*): it works as a passing note, or resolving down.
*
* @param name - the chord symbol
* @param noteName - the note or pitch class
* @param options - a scale or a key, and the tensions to use
* @example
* Chord.classify("Cmaj7", "E"); // => "chord tone"
* Chord.classify("C7", "Db"); // => "tension"
* Chord.classify("Cmaj7", "F"); // => "avoid"
* Chord.classify("Dm7", "B"); // => "outside"
* Chord.classify("Dm7", "B", { key: "C major" }); // => "tension"
* Chord.classify("Em7", "F", { key: "C major" }); // => "avoid"
* Chord.classify("Dm7", "B", { tensions: ["9", "11", "13"] }); // => "tension"
*/
function classify(name, noteName, options = {}) {
	const pcs = chordPcs(name, options.tensions);
	const n = note$1(noteName);
	if (!pcs || n.empty) return "";
	const scaleName = options.scale ?? (options.key ? chordScale(name, {
		key: options.key,
		tensions: options.tensions
	}) : void 0);
	const scale = scaleName === void 0 ? void 0 : keyPcs(scaleName, pcs.root);
	if (scaleName !== void 0 && !scale) return "";
	const pc = (n.chroma - pcs.root + 12) % 12;
	if (pcs.tones.has(pc)) return "chord tone";
	if (clashes(pc, pcs.tones, pcs.slots, pcs.tensions)) return "avoid";
	return (scale ? new Set(scale) : pcs.tensions).has(pc) ? "tension" : "outside";
}
/**
* Get the symbols of the chords that have all the notes of a chord and at
* least one more, on the same tonic. It returns `[]` if the chord isn't valid.
* The opposite of `Chord.reduced`.
*
* @function
* @example
* Chord.extended("Cmaj7"); // => ["Cmaj#4", "Cmaj7#9", "Cmaj7#9#11", "Cmaj9", "Cmaj13", "CM7add13", "Cmaj9#11", "CM13#11", "Cmaj11", "CM7b9"]
*/
function extended(chordName) {
	const s = get$5(chordName);
	const isSuperset = isSupersetOf(s.chroma);
	return all$1().filter((chord) => isSuperset(chord.chroma)).map((chord) => s.tonic + chord.aliases[0]);
}
/**
* Get the symbols of the chords whose notes are all in a chord and are fewer,
* on the same tonic. It returns `[]` if the chord isn't valid. The opposite
* of `Chord.extended`.
*
* @example
* Chord.reduced("Cmaj7"); // => ["C5", "CM"]
* Chord.reduced("Cmaj9"); // => ["C5", "CM", "Cmaj7", "Csus2", "CMadd9"]
*/
function reduced(chordName) {
	const s = get$5(chordName);
	const isSubset = isSubsetOf(s.chroma);
	return all$1().filter((chord) => isSubset(chord.chroma)).map((chord) => s.tonic + chord.aliases[0]);
}
/**
* Get the notes of a chord, the same as `Chord.get(name).notes` (a slash
* chord starts at its bass). The optional `tonic` replaces the chord's own
* tonic, so a chord type name alone works, and a tonic with an octave gives
* notes with octaves. It returns `[]` if the chord isn't valid or has no tonic.
*
* @example
* Chord.notes("Cmaj7"); // => ["C", "E", "G", "B"]
* Chord.notes("Cmaj7", "C4"); // => ["C4", "E4", "G4", "B4"]
* Chord.notes("maj7", "D"); // => ["D", "F#", "A", "C#"]
* Chord.notes("C/E"); // => ["E", "G", "C"]
* Chord.notes("nonsense"); // => []
*/
function notes(chordName, tonic) {
	const chord = get$5(chordName);
	const note = tonic || chord.tonic;
	if (!note || chord.empty) return [];
	return chord.intervals.map((ivl) => transpose$1(note, ivl));
}
/**
* Get a function that returns the note of a chord by its position, 1 being
* the tonic. The position counts the chord notes, so the 3rd note of C is "G"
* and the 4th is "C" an octave up. For the note of the degree named "3", see
* `Chord.noteOf`; for positions starting at 0, `Chord.steps`.
*
* To get octaves, give the chord as tokens with the tonic octave. The
* function returns `""` for 0 or if the chord isn't valid.
*
* @example
* [1, 2, 3, 4].map(Chord.degrees("C")); // => ["C", "E", "G", "C"]
* [1, 2, 3, 4].map(Chord.degrees(["C4", "M"])); // => ["C4", "E4", "G4", "C5"]
* Chord.degrees("Cmaj7")(4); // => "B"
*/
function degrees(chordName, tonic) {
	const chord = get$5(chordName);
	const note = tonic || tonicOf(chordName) || chord.tonic;
	const transpose = tonicIntervalsTransposer(chord.intervals, note);
	return (degree) => degree ? transpose(degree > 0 ? degree - 1 : degree) : "";
}
/**
* Get a function that returns the note of a chord by its position, 0 being the
* tonic (like `Chord.degrees` but 0-based). Negative steps go down. The
* function returns `""` if the chord isn't valid.
*
* To get octaves, give the chord as tokens with the tonic octave.
*
* @example
* [0, 1, 2, 3].map(Chord.steps("C")); // => ["C", "E", "G", "C"]
* [-1, 0, 1].map(Chord.steps(["C4", "M"])); // => ["G3", "C4", "E4"]
*/
function steps(chordName, tonic) {
	const chord = get$5(chordName);
	const note = tonic || tonicOf(chordName) || chord.tonic;
	return tonicIntervalsTransposer(chord.intervals, note);
}
/**
* Get the bass note of a chord: the slash bass of a slash chord, or the root.
* (`Chord.get(name).bass` is `""` when there's no slash.) With an octave, the
* note is in that octave; to fit it into a range instead, use `Note.fold`.
*
* It returns `""` if the chord isn't valid or has no tonic, or if the octave
* isn't an integer.
*
* @param chordName - the chord, like "C7/E"
* @param octave - the octave of the note (optional)
* @returns the bass note: a pitch class, or a note in the octave
* @example
* Chord.bass("C7/E"); // => "E"
* Chord.bass("C7"); // => "C"
* Chord.bass("C7/E", 2); // => "E2"
*/
function bass(chordName, octave) {
	const chord = get$5(chordName);
	const pc = note$1(chord.bass || chord.tonic || "").pc;
	if (chord.empty || !pc) return "";
	if (octave === void 0) return pc;
	return Number.isInteger(octave) ? pc + octave : "";
}
function typeIntervals(chord) {
	const ivls = chord.intervals;
	if (chord.rootDegree > 1) {
		const moved = ivls.length - (chord.rootDegree - 1);
		return [...ivls.slice(moved).map((ivl) => {
			const [, num, quality] = /^(\d+)(.*)$/.exec(ivl) || [];
			return `${+num - 7}${quality}`;
		}), ...ivls.slice(0, moved)];
	}
	return chord.bass ? ivls.slice(1) : ivls;
}
/**
* Get the formula of a chord: its degree names, in the order of its intervals,
* counted from the major scale of the root. It returns `[]` if the chord isn't
* valid.
*
* The bass of a slash chord doesn't change it. A chord tone is named after its interval in the chord type, so
* the 6th of C6 is "6" and the 13th of C13 is "13".
*
* @example
* Chord.formula("Cm7"); // => ["1", "b3", "5", "b7"]
* Chord.formula("dim7"); // => ["1", "b3", "b5", "bb7"]
* Chord.formula("C13/E"); // => ["1", "3", "5", "b7", "9", "13"]
*/
function formula(chordName) {
	const chord = get$5(chordName);
	return chord.empty ? [] : typeIntervals(chord).map(intervalToDegree);
}
/**
* Get the degree name that a note plays in a chord, counted from the major
* scale of the root (the bass of a slash chord doesn't change it). The
* opposite of `Chord.noteOf`.
*
* A chord tone gets its degree in the chord, whatever its spelling. Any other
* note gets its most probable degree:
*
* - a minor second is "b9" and a major second "9"
* - a minor third is "#9" over a major third, and "b3" otherwise
* - a major third is "3"
* - a fourth is "4" in a chord without third, and "11" otherwise
* - an augmented fourth is "#11", a fifth "5" and a minor sixth "b13"
* - a major sixth is "6" in a chord without seventh, and "13" otherwise
* - a minor seventh is "b7" and a major seventh "7"
*
* `noteOf` gives the note back, spelled from the root. It returns "" if the
* chord has no tonic or the note isn't valid.
*
* @example
* Chord.degreeOf("C7b9", "Db"); // => "b9"
* Chord.degreeOf("C7b9", "C#4"); // => "b9"
* Chord.degreeOf("Cm", "Eb"); // => "b3"
* Chord.degreeOf("C", "Eb"); // => "#9"
* Chord.degreeOf("C7", "F"); // => "11"
* Chord.degreeOf("C", "A"); // => "6"
* Chord.degreeOf("C7", "A"); // => "13"
*/
function degreeOf(chordName, noteName) {
	const chord = get$5(chordName);
	const tonic = note$1(chord.tonic || "");
	const n = note$1(noteName);
	if (chord.empty || tonic.empty || n.empty) return "";
	const dist = (n.chroma - tonic.chroma + 12) % 12;
	const ivls = typeIntervals(chord);
	const degrees = ivls.map(intervalToDegree);
	const index = ivls.findIndex((ivl) => semitones(ivl) % 12 === dist);
	return index !== -1 ? degrees[index] : probableDegree(dist, degrees);
}
/**
* Get the note of a chord degree name as a pitch class, spelled by transposing
* the root. The opposite of `Chord.degreeOf`. The degree is counted from the major scale of the root, as in chord
* formulas: the third of Cm7 is "b3", and its "3" is "E".
*
* It returns "" if the chord has no tonic or the degree isn't a degree name
* (a number like 3 isn't one).
*
* @example
* Chord.noteOf("C7b9", "b9"); // => "Db"
* Chord.noteOf("C#7", "b9"); // => "D"
* Chord.noteOf("Cm7", "b3"); // => "Eb"
* Chord.noteOf("Cdim7", "bb7"); // => "Bbb"
*/
function noteOf(chordName, degree) {
	const chord = get$5(chordName);
	const ivl = typeof degree === "string" ? degreeToInterval(degree) : "";
	return chord.empty || !chord.tonic || !ivl ? "" : transpose$1(chord.tonic, ivl);
}
/**
* Get the degree names of a chord (as in `Chord.formula`) sorted by how much
* they define it, to choose which ones to keep when there are fewer voices
* than chord tones. It returns `[]` if the chord isn't valid.
*
* The order is:
*
* 1. the third, or for chords without third the 4th, 2nd or 11th that
*    replaces it
* 2. the seventh, or the 6th for chords without seventh
* 3. the fifth, if it's altered
* 4. the extension that names the chord (the highest one), then the altered
*    extensions
* 5. the root
* 6. the other extensions, implied by the one that names the chord
* 7. the fifth, if it's natural
*
* So four voices of C13 are the root, 3rd, 7th and 13th, and without the root
* (when a bass player has it) the 3rd, 7th, 13th and 9th.
*
* Sources, from jazz voicing practice:
*
* - Bill Dobbins, *The Contemporary Jazz Pianist*, vol. 2, p. 11: the 3rd and
*   7th (or 3rd and 6th) carry the quality of a chord; the root and the
*   natural 5th can go.
* - Tim Richards, *Exploring Jazz Piano*: "dominant chords should never omit
*   the seventh" (vol. 1, p. 226), and the three-note 13th chord is 7-3-13,
*   without root and 5th (vol. 2, fig. 7.3).
* - Mark Levine, *The Jazz Piano Book*, ch. 7: rootless voicings leave the
*   root to the bass player.
* - Phil DeGreg, *Jazz Keyboard Harmony*, chs. 4 and 6, and Dan Haerle, *Jazz
*   Piano Voicing Skills*, skills 40-45: three- and four-note rootless
*   voicings keep the 3rd and 7th, also on m7b5 and dim7.
*
* @example
* Chord.degreesByImportance("C13"); // => ["3", "b7", "13", "1", "9", "5"]
* Chord.degreesByImportance("Cm7b5"); // => ["b3", "b7", "b5", "1"]
* Chord.degreesByImportance("C7#5"); // => ["3", "b7", "#5", "1"]
* Chord.degreesByImportance("Csus4"); // => ["4", "1", "5"]
* Chord.degreesByImportance("m6"); // => ["b3", "6", "1", "5"]
*/
function degreesByImportance(chordName) {
	return sortByImportance(formula(chordName));
}
function tonicOf(chordName) {
	return Array.isArray(chordName) && chordName.length > 1 ? chordName[0] : void 0;
}
function scaleDegrees(scaleName, root) {
	const i = scaleName.indexOf(" ");
	if (i === -1) return void 0;
	const tonic = note$1(scaleName.slice(0, i));
	const type = get$6(scaleName.slice(i + 1));
	if (tonic.empty || type.empty) return void 0;
	return type.intervals.map((ivl) => intervalToDegree(distance$1(root, transpose$1(tonic.pc, ivl))));
}
/**
* Get the degree of a chord that plays the role of a degree from another
* chord: the 3rd goes to the new 3rd, the 9th to a 9th the chord takes. Use it
* to adapt a pattern written over one chord to another (see `Chord.fitNote`).
* The number counts in the octave (9 and 2, 11 and 4, 13 and 6 are the same
* role). The first rule that matches:
*
* 0. a chord tone stays, and so does a tension (`Chord.tensions`) when there's
*    no `scale` or the scale has it: "7" on Cdim7, "#9" on C7b9;
* 1. a chord tone with the same number: "3" is "b3" on Cm7, "7" is "bb7" on
*    Cdim7, "11" is "4" on Csus4;
* 2. a chord tone with the same pitch class: "#11" is "b5" on Cm7b5;
* 3. with a `scale`, the scale note with the same number: "9" is "b9" with
*    "C locrian" over Cm7b5;
* 4. a tension with the same number (`Chord.tensions`): "11" is "#11" on C7,
*    "13" is "b13" on Cm7b5, "b9" is "9" on Cm7;
* 5. a 3rd on a chord without 3rd goes to its sus tone ("4" or "2");
* 6. otherwise the degree stays: "13" on C7#5.
*
* Among several candidates, the same alteration wins, then the nearest in
* semitones, ties up. It returns "" for an invalid degree, chord or scale.
*
* @param degree - a degree name, as `Chord.degreeOf` returns: "3", "b9", "#11"
* @param to - the chord symbol (or type) to fit it to
* @param options - `scale`: the chord's scale, like "C locrian"
* @example
* Chord.fitDegree("3", "Cm7"); // => "b3"
* Chord.fitDegree("11", "F7"); // => "#11"
* Chord.fitDegree("9", "Fm7b5"); // => "9"
* Chord.fitDegree("9", "Fm7b5", { scale: "F locrian" }); // => "b9"
* Chord.fitDegree("3", "F7sus4"); // => "4"
*/
function fitDegree(degree, to, options = {}) {
	if (typeof degree !== "string") return "";
	const f = formula(to);
	if (!f.length) return "";
	let scale;
	if (options.scale) {
		const root = get$5(to).tonic || "C";
		scale = scaleDegrees(options.scale, root);
		if (!scale) return "";
	}
	return fitDegreeIn(degree, f, tensionsOf(f), scale);
}
/**
* Fit a note from one chord to another: the note keeps its role (the 3rd
* goes to the new 3rd, see `Chord.fitDegree`) and stays near its place. Use
* it to play a pattern written over one chord (a bass line over C7) over any
* other chord. To a chord of the same type every note keeps its role, so a
* line transposes and comes back exactly.
*
* 1. Its role in `from`: `Chord.degreeOf(from, note)`.
* 2. The role in `to`: `Chord.fitDegree(role, to, { scale })`. With
*    `bass: true`, the root role goes to the slash bass of `to`.
*    When `to` has the same type as `from` (the same chord, or the chord
*    transposed), every note keeps its role, chord tone or not, so
*    `fitNote(n, c, c)` is `n` (as written) and a transposition goes back
*    to the same note.
*    With `keep: "non-chord"`, a note that isn't a chord tone of `from` keeps
*    its role as it is (its interval from the root) on any chord: `C Db D`
*    over C7 gives `F Gb G` over Fmaj7 instead of `F G G`. Use it to move
*    melodic lines; without it, passing notes snap to the tensions of `to`.
* 3. Its octave: the note moves with the root, the nearest way (a tritone
*    goes up), and the fitted note is the one nearest that, ties up.
*
* A pitch class gives a pitch class. It returns "" for an invalid note, or a
* chord that isn't valid or has no tonic. The bass of `from` doesn't change
* the roles: they count from the root.
*
* @param noteName - the note, like "E4"
* @param from - the chord the note was written over, like "C7"
* @param to - the chord to fit it to, like "Fm7b5"
* @param options - `scale`: the scale of `to`; `bass`: the root goes to the
* slash bass; `keep: "non-chord"`: notes outside `from` keep their interval
* @example
* Chord.fitNote("E4", "C7", "Fm7b5"); // => "Ab4"
* Chord.fitNote("D4", "C7", "Fm7b5"); // => "G4"
* Chord.fitNote("D4", "C7", "Fm7b5", { scale: "F locrian" }); // => "Gb4"
* Chord.fitNote("F4", "C7", "Fmaj7"); // => "B4"
* Chord.fitNote("C3", "C7", "F7/Eb", { bass: true }); // => "Eb3"
* ["C3", "E3", "G3", "A3"].map((n) => Chord.fitNote(n, "C7", "Ebm7")); // => ["Eb3", "Gb3", "Bb3", "C4"]
* ["C3", "Db3", "D3"].map((n) => Chord.fitNote(n, "C7", "Fmaj7")); // => ["F3", "G3", "G3"]
* ["C3", "Db3", "D3"].map((n) => Chord.fitNote(n, "C7", "Fmaj7", { keep: "non-chord" })); // => ["F3", "Gb3", "G3"]
* Chord.fitNote("F3", "C7", "F7"); // => "Bb3"
*/
function fitNote(noteName, from, to, options = {}) {
	const n = note$1(noteName);
	const source = get$5(from);
	const target = get$5(to);
	const fromRoot = note$1(source.tonic || "");
	const toRoot = note$1(target.tonic || "");
	if (n.empty || source.empty || target.empty || fromRoot.empty || toRoot.empty) return "";
	const role = degreeOf(from, n.name);
	const fromFormula = formula(from);
	const sameType = fromFormula.join(" ") === formula(to).join(" ");
	const kept = sameType || options.keep === "non-chord" && !fromFormula.includes(role);
	const fitted = fitDegree(role, to, options);
	if (!fitted) return "";
	const degree = kept ? role : fitted;
	const toBass = options.bass && degree === "1" && target.bass;
	if (sameType && fromRoot.name === toRoot.name && !toBass) return n.name;
	const pc = toBass ? target.bass : noteOf(to, degree);
	if (!pc || n.height === void 0 || n.oct === void 0) return pc;
	let motion = ((toRoot.chroma - fromRoot.chroma) % 12 + 12) % 12;
	if (motion > 6) motion -= 12;
	const moved = n.height + motion;
	const base = note$1(pc + "0").height;
	const below = Math.floor((moved - base) / 12);
	const lower = base + 12 * below;
	return pc + (lower + 12 - moved <= moved - lower ? below + 1 : below);
}
/** @deprecated */
var chord_default = {
	getChord,
	get: get$5,
	detect,
	chordScales,
	chordScale,
	tensions,
	classify,
	extended,
	reduced,
	tokenize,
	transpose: transpose$2,
	degrees,
	steps,
	notes,
	chord: chord$1,
	formula,
	degreeOf,
	noteOf,
	fitDegree,
	fitNote,
	degreesByImportance,
	bass,
	tritoneSubstitute,
	containing,
	substitutes
};
// node_modules/@tonaljs/midi/dist/index.mjs
/**
* Check if a value is a valid midi number: a number, or a numeric string, from
* 0 to 127. Note names are not midi numbers. A numeric string stays a
* string: convert it with `Midi.toMidi` (or `+value`) before using it as a
* number.
*
* @example
* Midi.isMidi(60) // => true
* Midi.isMidi("60") // => true
* Midi.isMidi(128) // => false
* Midi.isMidi("C4") // => false
*/
function isMidi(arg) {
	const n = typeof arg === "string" && arg.trim() !== "" ? +arg : typeof arg === "number" ? arg : NaN;
	return n >= 0 && n <= 127;
}
/**
* Get the midi number (0 to 127) of a note name or midi number. It returns
* null if the note is not valid, has no octave or is out of range.
*
* @function
* @param {string|number} note - the note name or midi number
* @return {Integer|null} the midi number or null if not valid note
* @example
* Midi.toMidi("C4") // => 60
* Midi.toMidi(60) // => 60
* Midi.toMidi("60") // => 60
* Midi.toMidi("x") // => null
*/
function toMidi$1(note$1$1) {
	if (isMidi(note$1$1)) return +note$1$1;
	const n = note$1(note$1$1);
	return n.empty ? null : n.midi;
}
const L2 = Math.log(2);
const L440 = Math.log(440);
/**
* Get the midi number of a frequency in hertz. The midi number can
* contain decimals (rounded to two digits).
*
* @param {number} frequency
* @return {number}
* @example
* Midi.freqToMidi(220) // => 57
* Midi.freqToMidi(261.62) // => 60
* Midi.freqToMidi(261) // => 59.96
*/
function freqToMidi$1(freq) {
	const v = 12 * (Math.log(freq) - L440) / L2 + 69;
	return Math.round(v * 100) / 100;
}
const SHARPS = "C C# D D# E F F# G G# A A# B".split(" ");
const FLATS = "C Db D Eb E F Gb G Ab A Bb B".split(" ");
/**
* Get the note name of a midi number. Altered notes use flats unless
* `sharps: true`, and `pitchClass: true` drops the octave. Decimals are
* rounded to the nearest note, and NaN or infinite numbers give "".
*
* @function
* @param {number} midi - the midi note number
* @param {Object} options - `{ sharps: false, pitchClass: false }` by default
* @return {string} the note name
* @example
* Midi.midiToNoteName(61) // => "Db4"
* Midi.midiToNoteName(61, { pitchClass: true }) // => "Db"
* Midi.midiToNoteName(61, { sharps: true }) // => "C#4"
* Midi.midiToNoteName(61.7) // => "D4"
*/
function midiToNoteName(midi, options = {}) {
	if (isNaN(midi) || midi === -Infinity || midi === Infinity) return "";
	midi = Math.round(midi);
	const pc = (options.sharps === true ? SHARPS : FLATS)[(midi % 12 + 12) % 12];
	if (options.pitchClass) return pc;
	return pc + (Math.floor(midi / 12) - 1);
}
// node_modules/@tonaljs/note/dist/index.mjs
const NAMES$1 = [
	"C",
	"D",
	"E",
	"F",
	"G",
	"A",
	"B"
];
const toName = (n) => n.name;
const onlyNotes = (array) => (Array.isArray(array) ? array : []).map(note$1).filter((n) => !n.empty);
/**
* Get the natural note names without octave. If an array is given, get the
* names of the valid notes in it (invalid ones are removed; a non-array gives
* `[]`).
*
* @function
* @example
* Note.names() // => ["C", "D", "E", "F", "G", "A", "B"]
* Note.names(["c", "d4", "x"]) // => ["C", "D4"]
*/
function names(array) {
	if (array === void 0) return NAMES$1.slice();
	else if (!Array.isArray(array)) return [];
	else return onlyNotes(array).map(toName);
}
/**
* Get the Note object of a note name (or pitch object). Invalid input gives
* an object with `empty: true` and `name: ""`.
*
* @function
* @example
* Note.get("Bb4") // => { name: "Bb4", pc: "Bb", midi: 70, chroma: 10, freq: 466.16..., ... }
* Note.get("x").empty // => true
*/
const get$1 = note$1;
/**
* Get the normalized note name, or "" if not valid.
*
* @function
* @example
* Note.name("db4") // => "Db4"
* Note.name("x") // => ""
*/
const name$1 = (note) => get$1(note).name;
/**
* Get the pitch class name (the note name without octave), or "" if not
* valid.
*
* @function
* @example
* Note.pitchClass("Db4") // => "Db"
*/
const pitchClass$1 = (note) => get$1(note).pc;
/**
* Get the accidentals of a note ("#", "b", "##"...), or "" if it has none or
* is not valid.
*
* @function
* @example
* Note.accidentals("Db4") // => "b"
* Note.accidentals("C4") // => ""
*/
const accidentals = (note) => get$1(note).acc;
/**
* Get the octave number of a note, or undefined if it has no octave or is not
* valid.
*
* @function
* @example
* Note.octave("C4") // => 4
* Note.octave("C") // => undefined
*/
const octave = (note) => get$1(note).oct;
/**
* Get the midi number (0 to 127) of a note, or null if the note has no octave,
* is out of range or is not valid.
*
* @function
* @example
* Note.midi("C4") // => 60
* Note.midi("C") // => null
*/
const midi$1 = (note) => get$1(note).midi;
/**
* Get the frequency in hertz of a note (A4 is 440), or null if the note has
* no octave or is not valid.
*
* @function
* @example
* Note.freq("A4") // => 440
* Note.freq("C") // => null
*/
const freq = (note) => get$1(note).freq;
/**
* Get the chroma of a note: its pitch class number from 0 (C) to 11 (B), or
* NaN if not valid.
*
* @function
* @example
* Note.chroma("D") // => 2
* Note.chroma("C#4") // => 1
*/
const chroma = (note) => get$1(note).chroma;
/**
* Get the note name of a midi number, using flats for altered notes. Decimals
* are rounded to the nearest note, and a non-numeric value gives "".
*
* @function
* @param {number} midi - the midi note number
* @return {string} the note name
* @example
* Note.fromMidi(61) // => "Db4"
* Note.fromMidi(61.7) // => "D4"
*/
function fromMidi(midi) {
	return midiToNoteName(midi);
}
/**
* Get the note name (with flats for altered notes) nearest to a frequency in
* hertz.
*
* @example
* Note.fromFreq(440) // => "A4"
* Note.fromFreq(466.16) // => "Bb4"
*/
function fromFreq(freq) {
	return midiToNoteName(freqToMidi$1(freq));
}
/**
* Get the note name (with sharps for altered notes) nearest to a frequency in
* hertz.
*
* @example
* Note.fromFreqSharps(466.16) // => "A#4"
*/
function fromFreqSharps(freq) {
	return midiToNoteName(freqToMidi$1(freq), { sharps: true });
}
/**
* Get the note name of a midi number, using sharps for altered notes. Decimals
* are rounded to the nearest note, and a non-numeric value gives "".
*
* @function
* @param {number} midi - the midi note number
* @return {string} the note name
* @example
* Note.fromMidiSharps(61) // => "C#4"
*/
function fromMidiSharps(midi) {
	return midiToNoteName(midi, { sharps: true });
}
/**
* Get the interval name between two notes or pitch classes, or "" if either
* is not valid.
*
* @example
* Note.distance("C4", "G4") // => "5P"
* Note.distance("C", "E") // => "3M"
*/
const distance$2 = distance$1;
/**
* Transpose a note by an interval. It returns the transposed note name, or ""
* if the note or the interval are not valid.
*
* @example
* Note.transpose("C4", "5P") // => "G4"
* Note.transpose("D", "3M") // => "F#"
* Note.transpose("x", "3M") // => ""
*/
const transpose = transpose$1;
/** Alias of Note.transpose. */
const tr = transpose$1;
/**
* Get a function that transposes a note by the given interval.
*
* @function
* @param {string} interval
* @return {function} a function that transposes by the given interval
* @example
* ["C", "D", "E"].map(Note.transposeBy("5P")) // => ["G", "A", "B"]
*/
const transposeBy = (interval) => (note) => transpose(note, interval);
/** Alias of Note.transposeBy. */
const trBy = transposeBy;
/**
* Get a function that transposes the given note by an interval.
*
* @function
* @param {string} note
* @return {function} a function that transposes the note by an interval
* @example
* ["1P", "3M", "5P"].map(Note.transposeFrom("C")) // => ["C", "E", "G"]
*/
const transposeFrom = (note) => (interval) => transpose(note, interval);
/** Alias of Note.transposeFrom. */
const trFrom = transposeFrom;
/**
* Transpose a note by a number of perfect fifths.
*
* @function
* @param {string} note - the note name
* @param {number} fifths - the number of fifths
* @return {string} the transposed note name, or "" if not valid
*
* @example
* Note.transposeFifths("G4", 1) // => "D5"
* [0, 1, 2, 3, 4].map(fifths => Note.transposeFifths("C", fifths)) // => ["C", "G", "D", "A", "E"]
*/
function transposeFifths(noteName, fifths) {
	return transpose(noteName, [fifths, 0]);
}
/** Alias of Note.transposeFifths. */
const trFifths = transposeFifths;
/**
* Transpose a note by a number of octaves (can be negative). It returns the
* transposed note name, or "" if not valid.
*
* @example
* Note.transposeOctaves("C4", 1) // => "C5"
* Note.transposeOctaves("C4", -2) // => "C2"
*/
function transposeOctaves(noteName, octaves) {
	return transpose(noteName, [0, octaves]);
}
const octavesInto = (low, high, lowest, highest) => [Math.ceil((low - lowest) / 12), Math.floor((high - highest) / 12)];
const fewest = (from, to) => from > 0 ? from : to < 0 ? to : 0;
/**
* Move notes by octaves into a range of notes, `[low, high]` (both
* included), keeping their spelling.
*
* By default the whole figure moves together, so it keeps its shape: it moves
* by the fewest octaves that put every note in the range, and doesn't move if
* it's already there. A figure too wide for the range has its lowest note put
* in the lowest octave at or above `low`. With `each: true`, each note moves
* on its own by the fewest octaves that put it in the range. In a range under
* an octave a note may have no octave there: it goes to the octave nearest
* the range (ties go up). To keep the shape where it fits and fix the notes
* at the edges, fold the whole figure first and then each note.
*
* A pitch class (a note without octave) has no octave to keep, so it goes on
* its own to the lowest octave at or above `low` (or, in a range under an
* octave, to the octave nearest the range), in either mode.
*
* It returns `[]` if the notes are empty or one isn't a note, or if the range
* isn't two notes with octave from low to high.
* @param notes - the notes, like ["C2", "E2", "G2"]
* @param range - the lowest and highest notes, like ["E2", "G3"]
* @param options - `each: true` to move each note on its own
* @returns the notes moved into the range
* @example
* Note.fold(["C2", "E2", "G2", "Bb2"], ["E2", "G3"]); // => ["C3", "E3", "G3", "Bb3"]
* Note.fold(["C2", "E2", "G2", "Bb2"], ["E2", "G3"], { each: true }); // => ["C3", "E2", "G2", "Bb2"]
* Note.fold(["C5", "E5", "G5"], ["C3", "C5"]); // => ["C4", "E4", "G4"]
* Note.fold(["D", "G", "C"], ["E2", "D3"]); // => ["D3", "G2", "C3"]
*/
function fold(notes, range, options) {
	if (!Array.isArray(notes) || notes.length === 0) return [];
	if (!Array.isArray(range) || range.length !== 2) return [];
	const [low, high] = range.map(note$1);
	const list = notes.map(note$1);
	const hasOctave = (n) => !n.empty && n.oct !== void 0;
	if (!hasOctave(low) || !hasOctave(high) || low.height > high.height) return [];
	if (list.some((n) => n.empty)) return [];
	const move = (n, octaves) => octaves === 0 ? n.name : transposeOctaves(n.name, octaves);
	const foldNote = (n) => {
		const [from, to] = octavesInto(low.height, high.height, n.height, n.height);
		if (from <= to) return move(n, fewest(from, to));
		const below = low.height - (n.height + 12 * (from - 1));
		const above = n.height + 12 * from - high.height;
		return move(n, above <= below ? from : from - 1);
	};
	const foldPitchClass = (n) => foldNote(note$1(n.pc + low.oct));
	if (options?.each === true) return list.map((n) => hasOctave(n) ? foldNote(n) : foldPitchClass(n));
	const heights = list.filter(hasOctave).map((n) => n.height);
	const [from, to] = heights.length ? octavesInto(low.height, high.height, Math.min(...heights), Math.max(...heights)) : [0, 0];
	const octaves = from <= to ? fewest(from, to) : from;
	return list.map((n) => hasOctave(n) ? move(n, octaves) : foldPitchClass(n));
}
const heightOf = (n) => n && typeof n.height === "number" ? n.height : NaN;
/**
* Place a note near another: the octave of a note (or pitch class) nearest a
* reference note, keeping its spelling. For a line built one note at a time,
* where each note goes near the one before.
*
* - `direction: "nearest"` (the default): the nearest octave; a tritone either
*   way goes up, and the reference's own pitch class stays in its octave.
* - `direction: "up"` or `"down"`: the nearest strictly above or below, so the
*   reference's own pitch class goes an octave away.
* - `range`: the result is in `[low, high]`. When the direction has no octave
*   in the range, the nearest octave in the range is used instead, so a line
*   turns around at the edges; when the range has no octave of the note, the
*   result is "".
*
* Only the pitch class of the note counts (`"Eb4"` is placed like `"Eb"`). It
* returns "" if the note isn't valid, the reference has no octave, or the
* range isn't two notes with octave from low to high.
*
* @param noteName - the note or pitch class to place
* @param reference - the note to place it near, with octave
* @param options - the direction and the range
* @example
* Note.nearest("Eb", "C3"); // => "Eb3"
* Note.nearest("A", "C3"); // => "A2"
* Note.nearest("A", "C3", { direction: "up" }); // => "A3"
* Note.nearest("C", "C3", { direction: "up" }); // => "C4"
* Note.nearest("D", "F1", { range: ["E1", "G3"], direction: "down" }); // => "D2"
* ["E", "G", "B", "D"].reduce((line, pc) => [...line, Note.nearest(pc, line[line.length - 1])], ["C3"]); // => ["C3", "E3", "G3", "B3", "D4"]
*/
function nearest$1(noteName, reference, options = {}) {
	const n = note$1(noteName);
	const ref = note$1(reference);
	const direction = options.direction ?? "nearest";
	if (n.empty || ref.empty || ref.oct === void 0) return "";
	if (![
		"nearest",
		"up",
		"down"
	].includes(direction)) return "";
	let low = -Infinity;
	let high = Infinity;
	let octaves = [ref.oct - 2, ref.oct + 2];
	if (options.range !== void 0) {
		const range = options.range;
		if (!Array.isArray(range) || range.length !== 2) return "";
		const [l, h] = range.map(note$1);
		if (l.empty || h.empty || l.oct === void 0 || h.oct === void 0) return "";
		if (l.height > h.height) return "";
		low = l.height;
		high = h.height;
		octaves = [Math.min(ref.oct, l.oct) - 2, Math.max(ref.oct, h.oct) + 2];
	}
	const candidates = [];
	for (let oct = octaves[0]; oct <= octaves[1]; oct++) {
		const c = note$1(n.pc + oct);
		if (c.height >= low && c.height <= high) candidates.push(c);
	}
	const dist = (c) => c.height - ref.height;
	const above = candidates.filter((c) => dist(c) > 0);
	const below = candidates.filter((c) => dist(c) < 0);
	const chosen = direction === "up" && above.length ? above[0] : direction === "down" && below.length ? below[below.length - 1] : candidates.reduce((best, c) => {
		if (!best) return c;
		const d = Math.abs(dist(c));
		const b = Math.abs(dist(best));
		return d < b || d === b && dist(c) > 0 ? c : best;
	}, void 0);
	return chosen ? chosen.name : "";
}
/**
* A comparator to sort Note objects (as returned by Note.get) from lowest to
* highest. Invalid notes compare as equal to any other.
*
* @example
* ["D4", "C4", "B3"].map(Note.get).sort(Note.ascending).map(n => n.name) // => ["B3", "C4", "D4"]
*/
const ascending = (a, b) => heightOf(a) - heightOf(b) || 0;
/**
* A comparator to sort Note objects (as returned by Note.get) from highest to
* lowest.
*
* @example
* ["D4", "C4", "B3"].map(Note.get).sort(Note.descending).map(n => n.name) // => ["D4", "C4", "B3"]
*/
const descending = (a, b) => heightOf(b) - heightOf(a) || 0;
/**
* Get the names of the valid notes sorted from lowest to highest (or with the
* given comparator, see Note.descending). Invalid notes are removed.
*
* @example
* Note.sortedNames(["D4", "C4", "x", "B3"]) // => ["B3", "C4", "D4"]
* Note.sortedNames(["D4", "C4", "B3"], Note.descending) // => ["D4", "C4", "B3"]
*/
function sortedNames(notes, comparator) {
	comparator = typeof comparator === "function" ? comparator : ascending;
	return onlyNotes(notes).sort(comparator).map(toName);
}
/**
* Get the names of the valid notes sorted from lowest to highest, with
* repeated names removed (enharmonic notes like C4 and B#3 are kept).
* Invalid notes are removed.
*
* @example
* Note.sortedUniqNames(["C4", "B#3", "D4", "C4", "x"]) // => ["C4", "B#3", "D4"]
*/
function sortedUniqNames(notes) {
	return Array.from(new Set(sortedNames(notes, ascending)));
}
/**
* Get the simplest spelling of a note: at most one accidental, keeping sharps
* if the note has sharps and flats otherwise. Returns "" if not valid.
*
* @function
* @param {string} note - the note to be simplified
* @return {string} the simplified note or '' if not valid note
* @example
* Note.simplify("C##") // => "D"
* Note.simplify("C###") // => "D#"
* Note.simplify("B#4") // => "C5"
*/
const simplify = (noteName) => {
	const note = get$1(noteName);
	if (note.empty) return "";
	const hasOctave = note.oct !== void 0;
	return midiToNoteName(hasOctave ? note.height : note.chroma, {
		sharps: note.alt > 0,
		pitchClass: !hasOctave
	});
};
/**
* Get an enharmonic spelling of a note (the same sound, written differently):
* by default the one with the opposite accidental type, or the one with the
* given destination pitch class. Returns "" if the note is not valid or the
* destination is not enharmonic to it.
*
* @function
* @param {string} note
* @param {string} [destName] - optional destination pitch class
* @return {string} the enharmonic note name or '' if not valid note
* @example
* Note.enharmonic("Db") // => "C#"
* Note.enharmonic("C") // => "C"
* Note.enharmonic("F2", "E#") // => "E#2"
* Note.enharmonic("C##b") // => ""
*/
function enharmonic(noteName, destName) {
	const src = get$1(noteName);
	if (src.empty) return "";
	const dest = get$1(destName || midiToNoteName(src.midi || src.chroma, {
		sharps: src.alt < 0,
		pitchClass: true
	}));
	if (dest.empty || dest.chroma !== src.chroma) return "";
	if (src.oct === void 0) return dest.pc;
	const srcChroma = src.chroma - src.alt;
	const destChroma = dest.chroma - dest.alt;
	const destOctOffset = srcChroma > 11 || destChroma < 0 ? -1 : srcChroma < 0 || destChroma > 11 ? 1 : 0;
	const destOct = src.oct + destOctOffset;
	return dest.pc + destOct;
}
/** @deprecated */
var note_default = {
	names,
	get: get$1,
	name: name$1,
	pitchClass: pitchClass$1,
	accidentals,
	octave,
	midi: midi$1,
	ascending,
	descending,
	distance: distance$2,
	sortedNames,
	sortedUniqNames,
	fromMidi,
	fromMidiSharps,
	freq,
	fromFreq,
	fromFreqSharps,
	chroma,
	transpose,
	tr,
	transposeBy,
	trBy,
	transposeFrom,
	trFrom,
	transposeFifths,
	transposeOctaves,
	trFifths,
	simplify,
	enharmonic,
	fold,
	nearest: nearest$1
};
// node_modules/@tonaljs/range/dist/index.mjs
/**
* Create a list of midi numbers connecting the given notes (names or midi
* numbers), going up or down between each pair. It returns [] if the list is
* empty or any item is not valid.
*
* @param {Array} notes - the list of notes or midi numbers used
* @return {Array} an array of numbers or empty array if not valid parameters
*
* @example
* Range.numeric(["C4", "E4"]) // => [60, 61, 62, 63, 64]
* Range.numeric(["C5", "C4"]).length // => 13
* Range.numeric([10, 5]) // => [10, 9, 8, 7, 6, 5]
* Range.numeric(["C4", "E4", "Bb3"]) // => [60, 61, 62, 63, 64, 63, 62, 61, 60, 59, 58]
* Range.numeric(["x"]) // => []
*/
function numeric$1(notes) {
	if (!Array.isArray(notes)) return [];
	const midi = compact(notes.map((note) => typeof note === "number" ? isFinite(note) ? note : null : toMidi$1(note)));
	if (!notes.length || midi.length !== notes.length) return [];
	return midi.reduce((result, note) => {
		const last = result[result.length - 1];
		return result.concat(range(last, note).slice(1));
	}, [midi[0]]);
}
/**
* Create a list of note names connecting the given notes (names or midi
* numbers) chromatically, going up or down between each pair. Altered notes
* use flats unless `sharps: true`. It returns [] if the list is empty or any
* item is not valid.
*
* @function
* @param {Array} notes - the list of notes or midi note numbers to create a range from
* @param {Object} options - The same as `midiToNoteName` (`{ sharps: boolean, pitchClass: boolean }`)
* @return {Array} an array of note names
*
* @example
* Range.chromatic(["C2", "E2", "D2"]) // => ["C2", "Db2", "D2", "Eb2", "E2", "Eb2", "D2"]
* // with sharps
* Range.chromatic(["C2", "E2"], { sharps: true }) // => ["C2", "C#2", "D2", "D#2", "E2"]
* Range.chromatic(["C4", "E4"], { pitchClass: true }) // => ["C", "Db", "D", "Eb", "E"]
*/
function chromatic(notes, options) {
	return numeric$1(notes).map((midi) => midiToNoteName(midi, options));
}
/** @deprecated */
var range_default = {
	numeric: numeric$1,
	chromatic
};
// node_modules/@tonaljs/voice-leading/dist/index.mjs
function size(moves, metric = "L1") {
	if (metric === "Linf") return moves.reduce((m, d) => Math.max(m, d), 0);
	if (metric === "L2") return Math.sqrt(moves.reduce((s, d) => s + d * d, 0));
	return moves.reduce((s, d) => s + d, 0);
}
function doublings(items, extra) {
	const result = [];
	const add = (start, left, chosen) => {
		if (left === 0) {
			result.push([...items, ...chosen]);
			return;
		}
		for (let i = start; i < items.length; i++) add(i, left - 1, [...chosen, items[i]]);
	};
	add(0, extra, []);
	return result;
}
function pitches$1(voicing) {
	if (!Array.isArray(voicing) || voicing.length === 0) return void 0;
	const list = [];
	for (const note of voicing) {
		const midi$1$1 = midi$1(note);
		if (midi$1$1 === null || midi$1$1 === void 0) return void 0;
		list.push({
			note: get$1(note).name,
			midi: midi$1$1
		});
	}
	return list.sort((a, b) => a.midi - b.midi);
}
const NO_MAPPING = {
	distance: null,
	moves: []
};
function mapping(from, to, metric) {
	const extra = Math.abs(from.length - to.length);
	const fromSets = from.length < to.length ? doublings(from, extra) : [from];
	const toSets = to.length < from.length ? doublings(to, extra) : [to];
	let best = NO_MAPPING;
	for (const a of fromSets) for (const b of toSets) {
		const fa = [...a].sort((x, y) => x.midi - y.midi);
		const fb = [...b].sort((x, y) => x.midi - y.midi);
		const distance = size(fa.map((p, i) => Math.abs(fb[i].midi - p.midi)), metric);
		if (best.distance === null || distance < best.distance) best = {
			distance,
			moves: fa.map((p, i) => [p.note, fb[i].note])
		};
	}
	return best;
}
/**
* Get the smallest voice leading between two voicings (lists of notes with
* octave): how far the voices move, and where each voice goes. It returns
* `{ distance: null, moves: [] }` if a voicing is empty or has a note without
* octave.
*
* Each voice goes to the voice in the same position counting from the bottom.
* When one voicing has fewer notes, some of its notes are doubled, as few as
* needed so both have the same number of voices, choosing the doublings that
* give the smallest voice leading.
*
* Sources:
*
* - Dmitri Tymoczko, *A Geometry of Music* (2011), §2.5: a voice leading maps
*   the notes of one chord to the notes of another, and doublings are allowed
*   (a "non-bijective" voice leading, §4.9).
* - *A Geometry of Music*, §4.9 and Appendix A: removing voice crossings never
*   makes a voice leading larger, so matching the notes in order from the
*   bottom gives the smallest one, for every reasonable way of measuring it
*   (the sum of the moves, the Euclidean size or the largest move).
*
* @param from - the first voicing, like ["C4", "E4", "G4"]
* @param to - the second voicing, like ["B3", "D4", "G4"]
* @param options - `metric`: how to add up the moves (default `"L1"`, the sum)
* @example
* VoiceLeading.get(["C4", "E4", "G4"], ["B3", "D4", "G4"]); // => { distance: 3, moves: [["C4", "B3"], ["E4", "D4"], ["G4", "G4"]] }
* VoiceLeading.get(["C4", "E4", "G4"], ["C4", "E4", "G4", "B4"]).moves; // => [["C4", "C4"], ["E4", "E4"], ["G4", "G4"], ["G4", "B4"]]
*/
function get$2(from, to, options = {}) {
	const a = pitches$1(from);
	const b = pitches$1(to);
	return a && b ? mapping(a, b, options.metric) : NO_MAPPING;
}
/**
* Get the size of the smallest voice leading between two voicings (lists of
* notes with octave): by default, the total number of semitones the voices
* move. It returns `null` if a voicing is empty or has a note without octave.
* See `VoiceLeading.get` for how the voices are matched.
*
* Sources: Dmitri Tymoczko, *A Geometry of Music* (2011), §2.7 and Appendix A
* (the size of a voice leading, and the sum of the moves, the Euclidean size
* and the largest move as reasonable measures), §4.9 (the voices matched in
* order from the bottom give the smallest voice leading).
*
* @param from - the first voicing, like ["C4", "E4", "G4"]
* @param to - the second voicing, like ["B3", "D4", "G4"]
* @param options - `metric`: `"L1"` (default, the sum of the moves), `"L2"` or `"Linf"` (the largest move)
* @example
* VoiceLeading.distance(["C4", "E4", "G4"], ["B3", "D4", "G4"]); // => 3
* VoiceLeading.distance(["C4", "E4", "G4"], ["B3", "D4", "G4"], { metric: "Linf" }); // => 2
* VoiceLeading.distance(["C4", "E4"], ["C"]); // => null
*/
function distance(from, to, options = {}) {
	return get$2(from, to, options).distance;
}
/**
* Pick the voicing whose top note is closest to the top note of the last
* voicing (the first of them on a tie). If there is no last voicing, it picks
* the first one. It returns `[]` if there are no voicings, and doesn't change
* the given list.
*
* @param voicings - candidate voicings, like [["C4", "E4", "G4"], ["E4", "G4", "C5"]]
* @param lastVoicing - the previous voicing
* @deprecated It only looks at the top note: use `VoiceLeading.path`, or
* `Voicing.get` with `previous`, which measure every voice. Removed in tonal 7.
* @example
* VoiceLeading.topNoteDiff([["C4", "E4", "G4"], ["E4", "G4", "C5"], ["G4", "C5", "E5"]], ["D4", "F4", "A4"]); // => ["C4", "E4", "G4"]
*/
const topNoteDiff = (voicings, lastVoicing) => {
	if (!Array.isArray(voicings) || !voicings.length) return [];
	if (!Array.isArray(lastVoicing) || !lastVoicing.length) return voicings[0];
	const topNoteMidi = (voicing) => midi$1(voicing[voicing.length - 1]) || 0;
	const diff = (voicing) => Math.abs(topNoteMidi(lastVoicing) - topNoteMidi(voicing));
	return voicings.reduce((best, voicing) => diff(voicing) < diff(best) ? voicing : best);
};
/** @deprecated Use the named exports instead. */
var voice_leading_default = { topNoteDiff };
// node_modules/@tonaljs/voicing-dictionary/dist/index.mjs
/**
* Voicings of triads ("M", "m", "o", "aug"), as intervals from the root.
*
* @deprecated Voicings are generated by rules and templates: use `Voicing.get`, `search` or `sequence` with options (`voices`, `extensions`, `bass`, `template`). Removed in tonal 7.
*/
const triads = {
	M: [
		"1P 3M 5P",
		"3M 5P 8P",
		"5P 8P 10M"
	],
	m: [
		"1P 3m 5P",
		"3m 5P 8P",
		"5P 8P 10m"
	],
	o: [
		"1P 3m 5d",
		"3m 5d 8P",
		"5d 8P 10m"
	],
	aug: [
		"1P 3M 5A",
		"3M 5A 8P",
		"5A 8P 10M"
	]
};
/**
* Left hand voicings of seventh and extended chords ("m7", "7", "maj7"...), as intervals from the root. The default dictionary of `lookup`.
*
* @deprecated Voicings are generated by rules and templates: use `Voicing.get`, `search` or `sequence` with options (`voices`, `extensions`, `bass`, `template`). Removed in tonal 7.
*/
const lefthand = {
	m7: ["3m 5P 7m 9M", "7m 9M 10m 12P"],
	"7": ["3M 6M 7m 9M", "7m 9M 10M 13M"],
	"^7": ["3M 5P 7M 9M", "7M 9M 10M 12P"],
	"69": ["3M 5P 6M 9M"],
	m7b5: ["3m 5d 7m 8P", "7m 8P 10m 12d"],
	"7b9": ["3M 6m 7m 9m", "7m 9m 10M 13m"],
	"7b13": ["3M 6m 7m 9m", "7m 9m 10M 13m"],
	o7: ["1P 3m 5d 7d", "5d 7d 8P 10m"],
	"7#11": ["7m 9M 11A 13M"],
	"7#9": ["3M 7m 9A"],
	mM7: ["3m 5P 7M 9M", "7M 9M 10m 12P"],
	m6: ["3m 5P 6M 9M", "6M 9M 10m 12P"]
};
/**
* The `triads` and `lefthand` dictionaries merged. The default of the positional form of `Voicing`.
*
* @deprecated Voicings are generated by rules and templates: use `Voicing.get`, `search` or `sequence` with options (`voices`, `extensions`, `bass`, `template`). Removed in tonal 7.
*/
const all = {
	...triads,
	...lefthand
};
/**
* The dictionary used by default in `lookup`: the same as `lefthand`.
*
* @deprecated Voicings are generated by rules and templates: use `Voicing.get`, `search` or `sequence` with options (`voices`, `extensions`, `bass`, `template`). Removed in tonal 7.
*/
const defaultDictionary$1 = lefthand;
/**
* Get the voicings of a chord type in a dictionary, each one a string of
* intervals like "3M 5P 7M 9M". The symbol can be any alias of a chord type
* in the dictionary. Returns undefined if it's not found.
*
* @param symbol - chord type, like "maj7" (without tonic)
* @param dictionary - default VoicingDictionary.lefthand
* @example
* VoicingDictionary.lookup("maj7"); // => ["3M 5P 7M 9M", "7M 9M 10M 12P"]
* VoicingDictionary.lookup("M7"); // => ["3M 5P 7M 9M", "7M 9M 10M 12P"]
* VoicingDictionary.lookup("zz"); // => undefined
* @deprecated Voicings are generated by rules and templates: use `Voicing.get`, `search` or `sequence` with options (`voices`, `extensions`, `bass`, `template`). Removed in tonal 7.
*/
function lookup(symbol, dictionary = defaultDictionary$1) {
	if (dictionary[symbol]) return dictionary[symbol];
	const { aliases } = chord_default.get("C" + symbol);
	const match = Object.keys(dictionary).find((_symbol) => aliases.includes(_symbol)) || "";
	if (match !== void 0) return dictionary[match];
}
/** @deprecated Use the named exports instead. */
var voicing_dictionary_default = {
	lookup,
	lefthand,
	triads,
	all,
	defaultDictionary: defaultDictionary$1
};
// node_modules/@tonaljs/voicing/dist/index.mjs
const mod12 = (n) => (n % 12 + 12) % 12;
/**
* The chord steps between neighbour voices: how many notes of the voicing's
* own pitch classes there are from one voice up to the next (1 in close
* position, 2 in open position).
*
* Source: Dmitri Tymoczko, *Tonality: An Owner's Manual* (2023), prelude to
* ch. 2: a voicing is "the pattern of registral spacing measured in steps
* along the chord itself"; close position is one chord step between
* neighbours and open position two.
*
* @private
*/
function stepsOf$1(midis) {
	const chromas = [...new Set(midis.map(mod12))];
	const steps = [];
	for (let i = 1; i < midis.length; i++) {
		let count = 0;
		for (let m = midis[i - 1] + 1; m <= midis[i]; m++) if (chromas.includes(mod12(m))) count++;
		steps.push(count);
	}
	return steps;
}
const isClose = (midis) => midis.length > 1 && stepsOf$1(midis).every((s) => s === 1);
function undrop(midis, lowest, positions) {
	if (midis.length < Math.max(...positions) || midis.length < 3) return false;
	const sorted = [...midis.map((m, i) => i < lowest ? m + 12 : m)].sort((a, b) => a - b);
	if (new Set(sorted).size !== sorted.length || !isClose(sorted)) return false;
	const fromTop = midis.slice(0, lowest).map((m) => sorted.length - sorted.indexOf(m + 12)).sort((a, b) => a - b);
	return positions.every((p, i) => fromTop[i] === p);
}
const SPREAD_BOTTOM = [
	7,
	10,
	11,
	15,
	16
];
/**
* Does a voicing (midi numbers, from the bottom) have a spacing?
*
* Sources:
*
* - Close, open and steps along the chord: Dmitri Tymoczko, *Tonality: An
*   Owner's Manual* (2023), prelude to ch. 2.
* - Drop 2, drop 3 and drop 2 & 4: Gary Lindsay, *Jazz Arranging Techniques*
*   (2005), ch. 11 ("Drop 2 is derived from 4 Way Close by lowering the 2nd
*   voice from the top, one octave").
* - Spread: Lindsay, ch. 16 (the root at the bottom, usually in the octave
*   below middle C; then a 10th, 7th, 5th or 3rd; then intervals from a minor
*   2nd to a major 6th). tonal asks a 3rd at the bottom to be followed by a
*   4th or more, so a spread voicing is wide at the bottom.
* - Block chords: Mark Levine, *The Jazz Piano Book* (1989), ch. 19, and Tim
*   Richards, *Exploring Jazz Piano*, vol. 1, p. 223 (four-way close under the
*   melody, the melody doubled an octave below).
*
* @private
*/
function hasSpacing(midis, spacing, rootChroma) {
	const steps = stepsOf$1(midis);
	if (Array.isArray(spacing)) return spacing.length === steps.length && spacing.every((s, i) => s === steps[i]);
	switch (spacing) {
		case "close": return isClose(midis);
		case "open": return midis.length > 1 && steps.every((s) => s === 2);
		case "drop2": return undrop(midis, 1, [2]);
		case "drop3": return midis.length >= 4 && undrop(midis, 1, [3]);
		case "drop24": return midis.length >= 4 && undrop(midis, 2, [2, 4]);
		case "spread": {
			if (midis.length < 3 || rootChroma === void 0) return false;
			if (mod12(midis[0]) !== rootChroma) return false;
			const gaps = midis.slice(1).map((m, i) => m - midis[i]);
			return (SPREAD_BOTTOM.includes(gaps[0]) || [3, 4].includes(gaps[0]) && gaps[1] >= 5) && midis[midis.length - 1] - midis[0] > 12 && gaps.slice(1).every((g) => g >= 1 && g <= 9);
		}
		case "block": {
			const n = midis.length;
			return n >= 4 && midis[n - 1] - midis[0] === 12 && isClose(midis.slice(1));
		}
	}
	return false;
}
/**
* The lowest acceptable note of the lower voice of each interval, in midi,
* by the size of the interval in semitones (from a minor 2nd to a major 10th).
* Unisons, octaves and intervals wider than a 10th have no limit.
*
* Source: Gary Lindsay, *Jazz Arranging Techniques* (2005), ch. 12, "Low
* Interval Limits Chart", p. 94. The interval is measured from the root of the
* chord (or an "imaginary root" below the lowest note, when the root isn't in
* the bass) to the next note up (p. 93).
*
* @private
*/
const LOW_INTERVAL_LIMITS = {
	1: 52,
	2: 51,
	3: 48,
	4: 46,
	5: 46,
	6: 46,
	7: 34,
	8: 43,
	9: 41,
	10: 41,
	11: 41,
	13: 40,
	14: 39,
	15: 36,
	16: 34
};
/** @private */
function passesLowIntervalLimits(midis, rootChroma) {
	if (midis.length < 2) return true;
	const lowest = midis[0];
	const isRoot = (lowest % 12 + 12) % 12 === rootChroma;
	const root = isRoot ? lowest : lowest - (((lowest - rootChroma) % 12 + 12) % 12 || 12);
	const upper = isRoot ? midis[1] : lowest;
	const limit = LOW_INTERVAL_LIMITS[upper - root];
	return limit === void 0 || root >= limit;
}
const midiOf$1 = (note) => get$1(note).midi ?? NaN;
function notesIn(pc, low, high) {
	const result = [];
	for (let oct = -1; oct <= 9; oct++) {
		const note = get$1(pc + oct);
		if (!note.empty && note.midi !== null && note.midi >= low && note.midi <= high) result.push(note.name);
	}
	return result;
}
/**
* Every arrangement of the tones (one note per voice, distinct pitches,
* sorted from the bottom) that passes the constraints.
*
* @private
*/
function arrangements(notes, degrees, options) {
	const ranges = options.ranges;
	const low = midiOf$1(ranges ? ranges[0][0] : options.range[0]);
	const high = midiOf$1(ranges ? ranges[ranges.length - 1][1] : options.range[1]);
	if (!Number.isFinite(low) || !Number.isFinite(high)) return [];
	const choices = notes.map((pc, i) => notesIn(pc, low, high).map((name) => ({
		name,
		midi: midiOf$1(name),
		chroma: chroma(name),
		degree: degrees[i]
	})));
	const seen = /* @__PURE__ */ new Set();
	const result = [];
	const walk = (i, chosen) => {
		if (i === choices.length) {
			const sorted = [...chosen].sort((a, b) => a.midi - b.midi);
			const key = sorted.map((p) => p.midi + p.degree).join(" ");
			if (!seen.has(key) && fits(sorted, options)) {
				seen.add(key);
				result.push(sorted);
			}
			return;
		}
		for (const p of choices[i]) {
			if (chosen.some((c) => c.midi === p.midi)) continue;
			walk(i + 1, [...chosen, p]);
		}
	};
	walk(0, []);
	return result;
}
/** Does an arrangement pass the constraints? @private */
function fits(voicing, options) {
	const midis = voicing.map((p) => p.midi);
	if (options.spacing && !hasSpacing(midis, options.spacing, options.rootChroma)) return false;
	if (options.ranges) {
		if (options.ranges.length !== voicing.length) return false;
		if (!options.ranges.every(([lo, hi], i) => {
			return midis[i] >= midiOf$1(lo) && midis[i] <= midiOf$1(hi);
		})) return false;
	}
	const top = voicing[voicing.length - 1];
	if (typeof options.top === "string") {
		const t = get$1(options.top);
		if (top.midi !== t.midi || top.chroma !== t.chroma) return false;
	} else if (Array.isArray(options.top)) {
		if (top.midi < midiOf$1(options.top[0]) || top.midi > midiOf$1(options.top[1])) return false;
	}
	if (options.bass === "none" && options.bassNote && chroma(options.bassNote) !== options.rootChroma && voicing[0].chroma !== chroma(options.bassNote)) return false;
	if (options.gaps !== false) {
		for (let i = 1; i < midis.length; i++) if (midis[i] - midis[i - 1] > (i === 1 ? 16 : 12)) return false;
	}
	if (options.lowIntervals && options.bass !== "root" && !passesLowIntervalLimits(midis, options.rootChroma)) return false;
	return true;
}
/** Add the bass part under each arrangement. @private */
function withBass(upper, options) {
	if (options.bass !== "root" || !options.bassNote) return upper.map((pitches) => ({
		notes: pitches.map((p) => p.name),
		pitches
	}));
	const low = midiOf$1(options.bassRange[0]);
	const high = midiOf$1(options.bassRange[1]);
	const basses = notesIn(options.bassNote, low, high).map((name) => ({
		name,
		midi: midiOf$1(name),
		chroma: chroma(name),
		degree: "bass"
	}));
	const bassChroma = chroma(options.bassNote);
	return upper.flatMap((pitches) => basses.filter((b) => b.midi < pitches[0].midi).filter((b) => !options.lowIntervals || passesLowIntervalLimits([b.midi, ...pitches.map((p) => p.midi)], bassChroma)).map((b) => ({
		notes: [b.name, ...pitches.map((p) => p.name)],
		pitches,
		bass: b
	})));
}
const EXTENSION_NUMS = [
	2,
	4,
	6,
	9,
	11,
	13
];
const degreeNum$2 = (degree) => +(degree.match(/\d+$/)?.[0] ?? NaN);
/**
* The weight of each term of the cost of a voicing. The context (the voice
* leading from `previous`, or the distance from `anchor`) weighs 1 per
* semitone.
*
* @private
*/
const WEIGHTS = {
	/** Per semitone from the voicing's centroid to the middle of the range */
	register: .25,
	/** When the voicing carries its own bass and the chord's bass isn't at the bottom (not with an anchor) */
	inversion: 12,
	/** Per chord step beyond close position between neighbour voices */
	spacing: 1,
	/** Per minor 9th between two notes (except the root under a b9) */
	minorNinth: 3,
	/** When the root is played elsewhere and the lowest voice isn't a guide tone */
	guideBottom: 6,
	/** Per tension right below a chord tone more than a whole step away */
	extensionBelow: 2
};
/** The unweighted terms of the cost of a candidate. @private */
function costTerms(candidate, options) {
	const { pitches } = candidate;
	const midis = pitches.map((p) => p.midi);
	const all = candidate.bass ? [candidate.bass.midi, ...midis] : midis;
	const terms = {
		context: 0,
		register: 0,
		inversion: 0,
		spacing: 0,
		minorNinth: 0,
		guideBottom: 0,
		extensionBelow: 0
	};
	if (options.previous && options.previous.length) terms.context = distance(options.previous, candidate.notes, { metric: options.metric }) ?? 0;
	else if (options.anchor) {
		const anchor = midiOf$1(options.anchor);
		const mode = options.mode ?? "below";
		const ref = mode === "below" || mode === "duck" ? midis[midis.length - 1] : midis[0];
		terms.context = Math.abs(ref - anchor);
	} else {
		const low = midiOf$1(options.ranges ? options.ranges[0][0] : options.range[0]);
		const high = midiOf$1(options.ranges ? options.ranges[options.ranges.length - 1][1] : options.range[1]);
		const centroid = midis.reduce((s, m) => s + m, 0) / midis.length;
		terms.register = Math.abs(centroid - (low + high) / 2);
	}
	if (!options.anchor && options.bass === "none" && options.bassNote !== void 0 && pitches[0].chroma !== chroma(options.bassNote)) terms.inversion = 1;
	for (const step of stepsOf$1(midis)) terms.spacing += Math.max(0, step - 1);
	for (let i = 0; i < all.length; i++) for (let j = i + 1; j < all.length; j++) {
		if (all[j] - all[i] !== 13) continue;
		if (!((options.family === "dominant" || options.family === "altered") && (all[i] % 12 + 12) % 12 === options.rootChroma)) terms.minorNinth++;
	}
	if (options.bass !== "none" && !options.guides.includes(pitches[0].degree)) terms.guideBottom = 1;
	for (let i = 0; i < pitches.length - 1; i++) {
		const isExtension = EXTENSION_NUMS.includes(degreeNum$2(pitches[i].degree));
		const nextIsTone = !EXTENSION_NUMS.includes(degreeNum$2(pitches[i + 1].degree));
		if (isExtension && nextIsTone && midis[i + 1] - midis[i] > 2) terms.extensionBelow++;
	}
	return terms;
}
/**
* The cost of a candidate: lower is better. Every term is documented in the
* README (`Voicing.search`).
*
* @private
*/
function cost(candidate, options, weights = WEIGHTS) {
	const terms = costTerms(candidate, options);
	return terms.context + Object.keys(weights).reduce((sum, key) => sum + weights[key] * terms[key], 0);
}
/** The hard filter of each anchor mode. @private */
function passesAnchor(candidate, options) {
	if (!options.anchor || options.previous && options.previous.length) return true;
	const anchor = get$1(options.anchor);
	if (anchor.midi === null) return true;
	const midis = candidate.pitches.map((p) => p.midi);
	const top = midis[midis.length - 1];
	const bottom = midis[0];
	switch (options.mode ?? "below") {
		case "below": return top <= anchor.midi;
		case "duck": return top < anchor.midi && !midis.includes(anchor.midi);
		case "above": return bottom >= anchor.midi;
		case "root": return bottom >= anchor.midi && candidate.pitches[0].chroma === options.rootChroma;
	}
	return true;
}
/**
* The voicing templates of tonal's catalogue, by chord family. Each form is a
* list of chord degrees from the bottom, with `|` between the hands. A plain
* number is the chord's own degree with that number (`3` is the b3 of a minor
* chord, `7` the 6th of a sixth chord); `R` is the root.
*
* Every template is in two or more independent jazz piano books:
*
* - `shell`: root and 3rd or 7th, or root, 3rd and 7th. Phil DeGreg, *Jazz
*   Keyboard Harmony* (1994), ch. 1; Rawlins & Bahha, *Jazzology* (2005), p.
*   67; Tim Richards, *Exploring Jazz Piano*, vol. 1, p. 153; Jeremy Siskind,
*   *Playing Solo Jazz Piano*.
* - `guide-tones`: the root, then the 3rd and 7th in the right hand. Mark
*   Levine, *The Jazz Piano Book* (1989), ch. 3; DeGreg, ch. 2; *Jazzology*,
*   ch. 4.
* - `rootless`: three or four notes with the 3rd or the 7th at the bottom
*   (the "A" and "B" forms). Levine, ch. 7; DeGreg, chs. 4 and 6; *Jazzology*,
*   pp. 67-69; Dan Haerle, *Jazz Piano Voicing Skills*, skills 40-45;
*   Richards, vol. 2, ch. 7.
* - `rootless-spread`: the same, two notes in each hand. Jeremy Siskind, *Jazz
*   Band Pianist*, ch. 10; DeGreg, ch. 7 (open position); Richards, vol. 2,
*   fig. 9.16.
* - `so-what`: three 4ths and a major 3rd. Levine, ch. 12; Haerle, skills
*   48-49; DeGreg, ch. 9; *Jazzology*, ch. 6; Richards, vol. 2, fig. 6.47.
* - `fourths`: voicings in 4ths. Levine, ch. 13; Frank Mantooth, *Voicings for
*   Jazz Keyboard*, ch. 2; DeGreg, ch. 8; *Jazzology*, ch. 6; Richards, vol.
*   2, ch. 6.
* - `upper-structure` (and `upper-structure-II`, `-bIII`, `-bV`, `-bVI`,
*   `-VI`): a major triad over the root, 3rd and 7th of a dominant. Levine,
*   ch. 14; Haerle, skills 109-113; DeGreg, p. 216; Mantooth, ch. 6; Richards,
*   vol. 2, chs. 8-10.
* - `triad-over-root`: a triad over the root. Mark Harrison, *The Pop Piano
*   Book*, ch. 5, and *R&B Keyboard*, ch. 3; DeGreg, pp. 217-219; Siskind,
*   *Jazz Band Pianist*, ch. 15.
*
* @private
*/
const TEMPLATES = {
	shell: { "*": [
		"R-3",
		"R-7",
		"R-3-7",
		"R-7-3"
	] },
	"guide-tones": { "*": ["R | 3-7", "R | 7-3"] },
	rootless: {
		major: [
			"3-7-9",
			"7-3-5",
			"3-5-7-9",
			"7-9-3-5"
		],
		minor: [
			"3-7-9",
			"7-3-5",
			"3-5-7-9",
			"7-9-3-5"
		],
		dominant: [
			"3-7-9",
			"7-3-13",
			"3-13-7-9",
			"7-9-3-13"
		],
		altered: [
			"3-7-b9",
			"7-3-#5",
			"3-#5-7-b9",
			"7-b9-3-#5"
		],
		suspended: ["7-9-11-13", "11-13-7-9"],
		"half-diminished": [
			"3-7-R",
			"7-3-5",
			"3-5-7-R",
			"7-R-3-5"
		],
		diminished: [
			"3-7-R",
			"7-3-5",
			"3-5-7-R",
			"7-R-3-5"
		]
	},
	"rootless-spread": {
		major: ["3-7 | 9-5", "7-3 | 5-9"],
		minor: ["3-7 | 9-5", "7-3 | 5-9"],
		dominant: ["3-7 | 9-13", "7-3 | 13-9"]
	},
	"so-what": {
		minor: ["R-11-7 | 3-5"],
		major: ["3-13-9 | 5-7", "13-9-5 | R-3"],
		suspended: ["5-R-11 | 7-9"]
	},
	fourths: {
		major: [
			"3-13-9",
			"13-9-5",
			"7-3-13",
			"3-13-9-5-R",
			"7-3-13-9-5"
		],
		minor: [
			"R-11-7",
			"5-R-11",
			"11-7-3",
			"5-R-11-7-3"
		],
		dominant: [
			"7-3-13",
			"7-3-13-9-5",
			"3-7-9-5-R"
		],
		suspended: ["R-11-7", "5-R-11"]
	},
	"upper-structure-II": dominant(["R-3-7", "9-#11-13"]),
	"upper-structure-bIII": dominant(["R-3", "#9-5-7"]),
	"upper-structure-bV": dominant(["R-3", "b5-7-b9"]),
	"upper-structure-bVI": dominant(["R-3-7", "b13-R-#9"]),
	"upper-structure-VI": dominant(["R-7", "13-b9-3"]),
	"triad-over-root": {
		major: [
			"R | R-3-5",
			"R | 3-5-7",
			"R | 5-7-9"
		],
		minor: ["R | R-3-5", "R | 3-5-7"],
		dominant: ["R | R-3-5", "R | 3-5-7"],
		suspended: ["R | 7-9-11"],
		"half-diminished": ["R | 3-5-7"]
	}
};
TEMPLATES["upper-structure"] = dominantForms([
	"II",
	"bIII",
	"bV",
	"bVI",
	"VI"
].flatMap((d) => TEMPLATES["upper-structure-" + d].dominant));
function dominant([left, triad]) {
	const t = triad.split("-");
	return dominantForms([
		0,
		1,
		2
	].map((r) => `${left} | ${[...t.slice(r), ...t.slice(0, r)].join("-")}`));
}
function dominantForms(forms) {
	return {
		dominant: forms,
		altered: forms
	};
}
const degreeNum$1 = (d) => +(d.match(/\d+$/)?.[0] ?? NaN);
/**
* The note of each degree of a template form for a chord, or undefined when
* the form doesn't apply (a plain degree from 1 to 7 the chord doesn't have).
*
* @private
*/
function resolveForm(symbol, form) {
	const own = formula(symbol);
	const result = [];
	const hands = form.split("|");
	for (let hand = 0; hand < hands.length; hand++) for (const token of hands[hand].split("-").map((t) => t.trim())) {
		if (!token) continue;
		let degree = token === "R" ? "1" : token;
		if (/^\d+$/.test(degree)) {
			const num = +degree;
			const found = (num === 3 ? [
				3,
				4,
				2
			] : num === 7 ? [7, 6] : [num]).map((n) => own.find((d) => degreeNum$1(d) === n)).find((d) => d !== void 0);
			if (found) degree = found;
			else if (num <= 7) return void 0;
		}
		const note = noteOf(symbol, degree);
		if (!note) return void 0;
		result.push({
			degree,
			note: get$1(note).pc,
			hand
		});
	}
	return result.length ? result : void 0;
}
/** The forms of a template for a chord family. @private */
function templateForms(template, family) {
	if (Array.isArray(template)) return template;
	const entry = TEMPLATES[template];
	if (!entry) return /\d/.test(template) ? [template] : [];
	const fallback = family === "altered" ? entry.dominant : void 0;
	return entry[family] ?? fallback ?? entry["*"] ?? [];
}
/**
* Place a resolved form: the first note at every octave in the range, each
* next note at the nearest pitch above the one below; after a `|`, also an
* octave higher (the right hand can start above the left hand's top note).
*
* @private
*/
function placeForm(form, low, high) {
	const at = (pc, midi) => {
		for (let oct = -1; oct <= 10; oct++) {
			const n = get$1(pc + oct);
			if (n.midi === midi) return {
				name: n.name,
				midi,
				chroma: chroma(n.name),
				degree: ""
			};
		}
	};
	const results = [];
	const firstChroma = chroma(form[0].note);
	for (let start = low; start <= high; start++) {
		if ((start % 12 + 12) % 12 !== firstChroma) continue;
		let partial = [[{
			...at(form[0].note, start),
			degree: form[0].degree
		}]];
		for (let i = 1; i < form.length; i++) {
			const { note, degree, hand } = form[i];
			const c = chroma(note);
			partial = partial.flatMap((list) => {
				let next = list[list.length - 1].midi + 1;
				while ((next % 12 + 12) % 12 !== c) next++;
				return (hand !== form[i - 1].hand ? [next, next + 12] : [next]).filter((m) => m <= high).map((m) => [...list, {
					...at(note, m),
					degree
				}]);
			});
		}
		results.push(...partial);
	}
	return results;
}
/**
* The tensions `extensions: "available"` adds, by chord family. A tension that
* replaces the root or the 5th takes its place among the most important
* tones; the extras are used only when there are voices left.
*
* Sources:
*
* - John Novello, *The Contemporary Keyboardist* (1986), "tension
*   substitutions": on maj7 the 9 for the root; on m7 the 9 for the root; on
*   dominants the 9, b9 or #9 for the root and the 13, b13 or #11 for the 5th.
* - Mark Levine, *The Jazz Piano Book* (1989), ch. 7, and Rawlins & Bahha,
*   *Jazzology* (2005), pp. 67-69: rootless voicings 3-5-7-9 on maj7 and m7
*   and 3-13-7-9 on dominants ("the 5th is often replaced by the 13th").
* - Phil DeGreg, *Jazz Keyboard Harmony* (1994), chs. 4-6: the root stays in
*   m7b5 and dim7 rootless voicings (3-b5-7-R, 3-5-7-R); dim7 tensions are a
*   whole step above each chord tone.
* - Bill Dobbins, *The Contemporary Jazz Pianist*, vol. 1, pp. 8-17: the
*   tensions of each quality, and the 11th as the common tension of m7b5.
*
* @private
*/
const AVAILABLE = {
	major: {
		root: ["9"],
		fifth: [],
		extras: ["13"]
	},
	minor: {
		root: ["9"],
		fifth: [],
		extras: ["11"]
	},
	dominant: {
		root: ["9"],
		fifth: ["13"],
		extras: []
	},
	altered: {
		root: ["b9", "#9"],
		fifth: ["b13", "#5"],
		extras: ["#11"]
	},
	suspended: {
		root: ["9"],
		fifth: ["13"],
		extras: []
	},
	"half-diminished": {
		root: [],
		fifth: [],
		extras: ["11", "9"]
	},
	diminished: {
		root: [],
		fifth: [],
		extras: [
			"7",
			"11",
			"b13",
			"9"
		]
	}
};
const KEEP_ROOT = ["half-diminished", "diminished"];
const ALTERED = [
	"b9",
	"#9",
	"#5",
	"b13",
	"#11",
	"b5"
];
const degreeNum = (degree) => +(degree.match(/\d+$/)?.[0] ?? NaN);
/** The chord's bass degree, its tones and family. @private */
function chordInfo(symbol) {
	const chord = get$5(symbol);
	if (chord.empty || !chord.tonic) return void 0;
	const degrees = formula(symbol);
	const bassDegree = chord.bass ? degreeOf(symbol, chord.bass) || "" : "1";
	const altered = degrees.some((d) => ALTERED.includes(d));
	return {
		chord,
		degrees,
		bassDegree,
		family: chord.family === "dominant" && altered ? "altered" : chord.family
	};
}
/**
* Choose the tones of each voice of a chord: one or more lists of degrees
* (the ties of the rule give several), with their notes.
*
* The rule: the bass degree first when the voicing carries its own bass;
* then the guide tones (3rd and 7th); the 5th when it's altered; the
* extensions written in the symbol (`Chord.degreesByImportance`); the root
* slot (the root, or the tension that replaces it); the 5th slot (the 5th, or
* the tension that replaces it); the extra tensions; and the bass degree
* again when a bass part plays it, as a doubling.
*
* The 3rd and 7th tie when only one fits, and so do the root slot and the
* 5th slot: every tied option is returned, and the voice leading chooses.
*
* @private
*/
function chooseTones(symbol, options = {}) {
	const info = chordInfo(symbol);
	if (!info) return [];
	const { degrees, bassDegree, family } = info;
	const bass = options.bass ?? "none";
	const lead = options.lead ? degreeOf(symbol, options.lead) : "";
	const leadPc = options.lead ? get$1(options.lead).pc : "";
	const noteFor = (degree) => lead && degree === lead && leadPc ? leadPc : info.chord.bass && degree === bassDegree ? info.chord.bass : noteOf(symbol, degree);
	if (options.degrees) {
		const own = (d) => /^\d+$/.test(d) ? degrees.find((c) => degreeNum(c) === +d) ?? d : d === "R" ? "1" : d;
		const list = options.degrees.map(own).filter((d) => noteFor(d) !== "");
		if (!list.length) return [];
		return withDoublings(list, options.voices ?? list.length, [], noteFor);
	}
	const find = (...nums) => nums.map((n) => degrees.find((d) => degreeNum(d) === n)).find((d) => d !== void 0);
	const third = find(3, 4, 2, 11);
	const seventh = find(7, 6);
	const fifth = find(5);
	const required = degreesByImportance(symbol).filter((d) => ![
		third,
		seventh,
		fifth,
		"1"
	].includes(d) && d !== bassDegree);
	const table = AVAILABLE[family] ?? {
		root: [],
		fifth: [],
		extras: []
	};
	const asked = options.extensions ?? [];
	const allowed = (d) => asked === "available" ? true : asked.includes(d);
	const chromaOf = (d) => get$1(noteFor(d)).chroma;
	const conflicts = (d) => family !== "diminished" && degrees.some((c) => c !== d && (degreeNum(c) === degreeNum(d) || chromaOf(c) === chromaOf(d)));
	const pick = (list) => list.filter((d) => allowed(d) && !conflicts(d) && noteFor(d) !== "");
	const explicitExtras = asked === "available" ? [] : asked.filter((d) => ![
		...table.root,
		...table.fifth,
		...table.extras
	].includes(d) && !conflicts(d) && noteFor(d) !== "");
	const bassElsewhere = bass !== "none";
	const keepRoot = KEEP_ROOT.includes(family);
	const slots = [];
	if (!bassElsewhere) slots.push([bassDegree]);
	if (bassDegree !== "1") slots.push(["1"]);
	const guides = [third, seventh].filter((d) => !!d && !(bassElsewhere && d === bassDegree));
	guides.forEach((g) => slots.push([g]));
	if (fifth && fifth !== "5") slots.push([fifth]);
	required.forEach((d) => slots.push([d]));
	const rootSlotIndex = slots.length;
	const rootTensions = pick(table.root);
	if (bassElsewhere && bassDegree === "1") {
		if (rootTensions.length) slots.push(rootTensions);
		else if (keepRoot && bass === "external") slots.push(["1"]);
		else slots.push([]);
	} else slots.push(bassElsewhere ? [] : rootTensions);
	const fifthTensions = pick(table.fifth);
	const naturalFifth = fifth === "5" && !(bassElsewhere && bassDegree === "5") ? ["5"] : [];
	slots.push(fifthTensions.length ? fifthTensions : naturalFifth);
	pick(table.extras).forEach((d) => slots.push([d]));
	explicitExtras.forEach((d) => slots.push([d]));
	if (fifthTensions.length && naturalFifth.length) slots.push(naturalFifth);
	if (bass === "root") slots.push([bassDegree]);
	const leadOnBass = !!lead && lead === bassDegree && bassDegree !== "1" && bass === "none";
	const voices = options.voices ?? defaultVoices(degrees, bass, bassDegree) + (leadOnBass ? 1 : 0);
	const results = [];
	const walk = (i, chosen) => {
		if (chosen.length === voices || i >= slots.length) {
			results.push(chosen);
			return;
		}
		const slot = slots[i].filter((d) => !chosen.includes(d));
		if (!slot.length) return walk(i + 1, chosen);
		slot.forEach((d) => walk(i + 1, [...chosen, d]));
	};
	walk(0, []);
	const ties = [];
	for (const r of results) {
		const g = guides.filter((x) => r.includes(x));
		if (guides.length === 2 && g.length === 1) {
			const other = guides.find((x) => x !== g[0]);
			ties.push(r.map((x) => x === g[0] ? other : x));
		}
		const rootSlot = slots[rootSlotIndex];
		const fifthSlot = slots[rootSlotIndex + 1];
		const usedRoot = r.find((x) => rootSlot.includes(x));
		const usesFifth = r.some((x) => fifthSlot.includes(x));
		if (usedRoot && !usesFifth && r[r.length - 1] === usedRoot) fifthSlot.forEach((f) => ties.push(r.map((x) => x === usedRoot ? f : x)));
	}
	const sets = unique([...results, ...ties]).map((set) => lead && (!set.includes(lead) || leadOnBass && voices > 1) ? [...set.slice(0, Math.max(0, voices - 1)), lead] : set);
	const doubling = [...bass === "external" ? [] : ["1"], ...fifth ? [fifth] : []];
	return unique(sets).flatMap((set) => withDoublings(set, voices, doubling, noteFor, leadOnBass ? "" : lead));
}
function defaultVoices(degrees, bass, bassDegree) {
	const all = degrees.includes(bassDegree) ? degrees.length : degrees.length + 1;
	return bass === "none" ? all : all - 1;
}
function withDoublings(set, voices, doubling, noteFor, lead) {
	const base = [...set];
	if (lead && base.length < voices) base.push(lead);
	const toTones = (degrees) => ({
		degrees,
		notes: degrees.map((d) => get$1(noteFor(d)).pc)
	});
	const extra = voices - base.length;
	if (extra <= 0) return [toTones(base)];
	const options = doubling.filter((d) => noteFor(d) !== "");
	if (!options.length) return [];
	const mixes = [];
	const add = (start, chosen) => {
		if (chosen.length === extra) return mixes.push(chosen);
		for (let i = start; i < options.length; i++) add(i, [...chosen, options[i]]);
	};
	add(0, []);
	return mixes.map((mix) => toTones([...base, ...mix]));
}
function unique(sets) {
	const seen = /* @__PURE__ */ new Set();
	return sets.filter((s) => {
		const key = [...s].sort().join(" ");
		if (seen.has(key)) return false;
		seen.add(key);
		return true;
	});
}
function pitches(notes) {
	if (!Array.isArray(notes) || notes.length === 0) return void 0;
	const list = [];
	for (const n of notes) {
		const note = get$1(n);
		if (note.empty || note.midi === null) return void 0;
		list.push({
			name: note.name,
			pc: note.pc,
			midi: note.midi,
			chroma: note.chroma
		});
	}
	return list.sort((a, b) => a.midi - b.midi);
}
function spell(pc, midi) {
	for (let oct = -1; oct <= 10; oct++) {
		const note = get$1(pc + oct);
		if (note.midi === midi) return note.name;
	}
	return "";
}
/**
* Invert a voicing: move every voice `n` steps along the voicing's own notes
* (up for a positive `n`, down for a negative one), so the spacing doesn't
* change. In close position it's the usual inversion (C4 E4 G4 becomes E4 G4
* C5); in other spacings the voicing keeps its shape. The spelling is kept.
* It returns `[]` if the voicing is empty or has a note without octave.
*
* Source: Dmitri Tymoczko, *Tonality: An Owner's Manual* (2023), prelude to
* ch. 2: moving each voice along the chord ("transposition along the chord")
* forms registral inversions without destroying the voicing's spacing, which
* moving the bass to the top does.
*
* @param notes - the voicing, like ["C4", "E4", "G4"]
* @param n - the number of steps: 1 is the first inversion
* @example
* Voicing.invert(["C4", "E4", "G4"], 1); // => ["E4", "G4", "C5"]
* Voicing.invert(["C4", "G4", "E5"], 1); // => ["E4", "C5", "G5"]
* Voicing.invert(["C4", "E4", "G4"], -1); // => ["G3", "C4", "E4"]
*/
function invert(notes, n) {
	const list = pitches(notes);
	if (!list || !Number.isInteger(n)) return [];
	const names = /* @__PURE__ */ new Map();
	list.forEach((p) => {
		if (!names.has(p.chroma)) names.set(p.chroma, p.pc);
	});
	const dir = Math.sign(n);
	return list.map((p) => {
		let midi = p.midi;
		for (let i = 0; i < Math.abs(n); i++) do
			midi += dir;
		while (!names.has((midi % 12 + 12) % 12));
		return spell(names.get((midi % 12 + 12) % 12), midi);
	}).filter((name) => name !== "");
}
const defaultRange = ["C3", "C5"];
const defaultDictionary = voicing_dictionary_default.all;
const defaultVoiceLeading = voice_leading_default.topNoteDiff;
const DEFAULT_RANGE = ["C3", "C5"];
const DEFAULT_BASS_RANGE = ["C2", "C3"];
function rankVoicings(chord, options = {}) {
	const info = chordInfo(chord);
	if (!info) return [];
	const given = options.voices;
	const ranges = Array.isArray(given) ? given : void 0;
	const voices = Array.isArray(given) ? given.length : given;
	if (voices !== void 0 && !(Number.isInteger(voices) && voices > 0)) return [];
	const tones = chooseTones(chord, {
		voices,
		extensions: options.extensions,
		bass: options.bass,
		degrees: options.degrees,
		lead: typeof options.top === "string" ? options.top : void 0
	});
	const place = {
		range: options.range ?? DEFAULT_RANGE,
		ranges,
		top: options.top,
		bass: options.bass ?? "none",
		bassRange: options.bassRange ?? DEFAULT_BASS_RANGE,
		bassNote: info.chord.bass || info.chord.tonic || void 0,
		rootChroma: note_default.chroma(info.chord.tonic ?? ""),
		family: info.family,
		guides: guideDegrees(info.degrees),
		lowIntervals: options.lowIntervals ?? true,
		spacing: options.spacing,
		previous: options.previous,
		metric: options.metric,
		anchor: options.anchor,
		mode: options.mode
	};
	if (typeof options.template === "string" && !TEMPLATES[options.template] && !/\d/.test(options.template)) return [];
	const fromTemplate = options.template ? templateArrangements(chord, options.template, info.family, voices, place) : [];
	const upper = fromTemplate.length ? fromTemplate : tones.flatMap((t) => arrangements(t.notes, t.degrees, place));
	const ranked = (upper.length ? withBass(upper, place).filter((c) => passesAnchor(c, place)) : []).map((c) => ({
		notes: c.notes,
		cost: cost(c, place),
		centroid: c.pitches.reduce((sum, p) => sum + p.midi, 0) / c.pitches.length,
		midis: c.notes.map((n) => note_default.midi(n) ?? 0)
	}));
	ranked.sort((a, b) => a.cost - b.cost || a.centroid - b.centroid || compareMidis(a.midis, b.midis));
	const seen = /* @__PURE__ */ new Set();
	return ranked.filter((r) => {
		const key = r.notes.join(" ");
		if (seen.has(key)) return false;
		seen.add(key);
		return true;
	}).map(({ notes, cost }) => ({
		notes,
		cost
	}));
}
function searchVoicings(chord, options = {}) {
	return rankVoicings(chord, options).map((r) => r.notes);
}
function guideDegrees(degrees) {
	const num = (d) => +(d.match(/\d+$/)?.[0] ?? NaN);
	const find = (...nums) => nums.map((n) => degrees.find((d) => num(d) === n)).find((d) => !!d);
	return [find(3, 4, 2, 11), find(7, 6)].filter((d) => !!d);
}
function templateArrangements(chord, template, family, voices, place) {
	const forms = templateForms(template, family).map((form) => resolveForm(chord, form)).filter((f) => !!f);
	if (!forms.length) return [];
	const ranges = place.ranges;
	const low = note_default.midi(ranges ? ranges[0][0] : place.range[0]);
	const high = note_default.midi(ranges ? ranges[ranges.length - 1][1] : place.range[1]);
	if (low === null || high === null) return [];
	const rules = {
		...place,
		gaps: false
	};
	const placed = (size) => forms.filter((f) => f.length === size).flatMap((f) => placeForm(f, low, high)).filter((p) => fits(p, rules));
	if (voices !== void 0) return placed(voices);
	const sizes = [...new Set(forms.map((f) => f.length))].sort((a, b) => b - a);
	for (const size of sizes) {
		const result = placed(size);
		if (result.length) return result;
	}
	return [];
}
function compareMidis(a, b) {
	for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i] - b[i];
	return a.length - b.length;
}
function get(chord, options, ...legacy) {
	if (Array.isArray(options) || legacy.length > 0) return legacyGet(chord, options ?? defaultRange, legacy[0] ?? defaultDictionary, legacy[1] ?? defaultVoiceLeading, legacy[2]);
	return searchVoicings(chord, options)[0] ?? [];
}
/**
* Get a voicing (a list of notes with octaves) of a chord symbol inside a
* range. Without `lastVoicing` it picks the lowest voicing; with it, the
* `voiceLeading` function picks the voicing that follows it best. Returns
* `[]` if the chord is unknown or no voicing fits the range.
*
* @param chord - chord symbol, like "Cmaj7"
* @param range - lowest and highest note, default ["C3", "C5"]
* @param dictionary - voicing dictionary, default VoicingDictionary.all
* @param voiceLeading - picks a voicing after lastVoicing, default VoiceLeading.topNoteDiff
* @param lastVoicing - the previous voicing, if any
* @example
* Voicing.get("Cmaj7"); // => ["E3", "G3", "B3", "D4"]
* Voicing.get("Dm7", ["C3", "C5"], undefined, undefined, ["C4", "E4", "G4", "B4"]); // => ["C4", "E4", "F4", "A4"]
* Voicing.get("xx"); // => []
*/
function legacyGet(chord, range = defaultRange, dictionary = defaultDictionary, voiceLeading = defaultVoiceLeading, lastVoicing) {
	const voicings = legacySearch(chord, range, dictionary);
	if (!voicings.length) return [];
	if (!lastVoicing || !lastVoicing.length) return voicings[0];
	else return voiceLeading(voicings, lastVoicing) ?? [];
}
/**
* Get all the voicings of a chord symbol that fit inside a range: each
* voicing of the dictionary, at every position in the range. Returns `[]` if the chord is not in the dictionary.
*
* @param chord - chord symbol, like "C"
* @param range - lowest and highest note, default ["C3", "C5"]
* @param dictionary - voicing dictionary, default VoicingDictionary.all
* @example
* Voicing.search("C", ["C3", "C5"], VoicingDictionary.triads).slice(0, 3); // => [["C3", "E3", "G3"], ["C4", "E4", "G4"], ["E3", "G3", "C4"]]
*/
function legacySearch(chord, range = defaultRange, dictionary = defaultDictionary) {
	const [tonic, symbol] = chord_default.tokenize(chord);
	const sets = voicing_dictionary_default.lookup(symbol, dictionary);
	if (!sets) return [];
	const voicings = sets.map((intervals) => intervals.split(" "));
	const notesInRange = range_default.chromatic(range);
	return voicings.reduce((voiced, voicing) => {
		const relativeIntervals = voicing.map((interval) => interval_default.subtract(interval, voicing[0]) || "");
		const bottomPitchClass = note_default.transpose(tonic, voicing[0]);
		const notes = notesInRange.filter((note) => note_default.chroma(note) === note_default.chroma(bottomPitchClass)).filter((note) => (note_default.midi(note_default.transpose(note, relativeIntervals[relativeIntervals.length - 1])) || 0) <= (note_default.midi(range[1]) || 0)).map((note) => note_default.enharmonic(note, bottomPitchClass)).map((start) => relativeIntervals.map((interval) => note_default.transpose(start, interval)));
		return voiced.concat(notes);
	}, []);
}
// src/core/theory.ts
const LETTERS = {
	c: 0,
	d: 2,
	e: 4,
	f: 5,
	g: 7,
	a: 9,
	b: 11
};
const NOTE = /^([a-gA-G])([#b]*)(-?\d+)?$/;
const NUMBER = /^-?(?:\d+(?:\.\d+)?|\.\d+)$/;
/**
* The MIDI number of a note name or a number. `c4` is middle C (60); a name without an
* octave is in octave 3 (`c` = 48). Sharps are `#`, flats `b`. Undefined for anything else.
*/
function midiOf(value) {
	if (typeof value === "number") return Number.isFinite(value) ? value : void 0;
	if (NUMBER.test(value)) return Number(value);
	const m = NOTE.exec(value);
	if (!m) return void 0;
	let midi = LETTERS[m[1].toLowerCase()];
	for (const accidental of m[2]) midi += accidental === "#" ? 1 : -1;
	return midi + 12 * (Number(m[3] ?? 3) + 1);
}
/** Like `midiOf`, but throws for something that is neither a note name nor a number. */
function midi(value) {
	const found = midiOf(value);
	if (found === void 0) throw new Error(`"${value}" is not a note. Write a name such as c4 or eb3, or a MIDI number.`);
	return found;
}
/** The steps of a set of pitch classes written as twelve bits: "101011010101" is major. */
const stepsOf = (chroma) => [...chroma].flatMap((bit, step) => bit === "1" ? [step] : []);
/** "harmonic minor" as one word: harmonicMinor. */
const oneWord = (name) => name.replace(/[ -]+(\w)/g, (_, letter) => letter.toUpperCase());
/**
* The names of the scales: the dictionary of Tonal (`@tonaljs/scale-type`, MIT), such as
* "major", "dorian", "harmonic minor" and "minor pentatonic".
*/
const SCALE_NAMES = all$2().map((scale) => scale.name);
/**
* Scales, as semitones above the root, by every name they go by: Tonal's names and
* aliases ("minor" and "aeolian"), each also as one word (`harmonicMinor`).
*/
const SCALES = (() => {
	const table = Object.create(null);
	for (const scale of all$2()) {
		const steps = stepsOf(scale.chroma);
		for (const name of [scale.name, ...scale.aliases]) {
			table[name] ??= steps;
			table[oneWord(name)] ??= steps;
		}
	}
	return table;
})();
/** A scale written as `"C4:minor"`: its root as a MIDI number and its steps. */
function parseScale(key) {
	const [root = "", name = "major"] = String(key).split(":");
	const steps = SCALES[name] ?? SCALES[name.trim().toLowerCase()];
	if (!steps) throw new Error(`Unknown scale "${name}". Scales are named as in docs/API.md: major, minor, dorian, harmonic minor, minor pentatonic and ${SCALE_NAMES.length - 5} more.`);
	return {
		root: midi(root),
		steps
	};
}
/** The MIDI number of a scale degree: 0 is the root, 7 its octave in a seven-note scale. */
function scaleNote(degree, key) {
	const { root, steps } = parseScale(key);
	if (!Number.isInteger(degree)) throw new Error("Scale degrees are whole numbers.");
	const size = steps.length;
	return root + 12 * Math.floor(degree / size) + steps[(degree % size + size) % size];
}
/** Chord qualities, as semitones above the root. */
const CHORDS = {
	"": [
		0,
		4,
		7
	],
	major: [
		0,
		4,
		7
	],
	maj: [
		0,
		4,
		7
	],
	M: [
		0,
		4,
		7
	],
	minor: [
		0,
		3,
		7
	],
	min: [
		0,
		3,
		7
	],
	m: [
		0,
		3,
		7
	],
	"5": [0, 7],
	"6": [
		0,
		4,
		7,
		9
	],
	m6: [
		0,
		3,
		7,
		9
	],
	"69": [
		0,
		4,
		7,
		9,
		14
	],
	"7": [
		0,
		4,
		7,
		10
	],
	maj7: [
		0,
		4,
		7,
		11
	],
	M7: [
		0,
		4,
		7,
		11
	],
	m7: [
		0,
		3,
		7,
		10
	],
	min7: [
		0,
		3,
		7,
		10
	],
	mM7: [
		0,
		3,
		7,
		11
	],
	dim: [
		0,
		3,
		6
	],
	dim7: [
		0,
		3,
		6,
		9
	],
	m7b5: [
		0,
		3,
		6,
		10
	],
	aug: [
		0,
		4,
		8
	],
	sus2: [
		0,
		2,
		7
	],
	sus4: [
		0,
		5,
		7
	],
	sus: [
		0,
		5,
		7
	],
	"7sus4": [
		0,
		5,
		7,
		10
	],
	add9: [
		0,
		4,
		7,
		14
	],
	madd9: [
		0,
		3,
		7,
		14
	],
	"9": [
		0,
		4,
		7,
		10,
		14
	],
	maj9: [
		0,
		4,
		7,
		11,
		14
	],
	m9: [
		0,
		3,
		7,
		10,
		14
	],
	"11": [
		0,
		7,
		10,
		14,
		17
	],
	m11: [
		0,
		3,
		7,
		10,
		14,
		17
	],
	"13": [
		0,
		4,
		7,
		10,
		14,
		21
	],
	"7b9": [
		0,
		4,
		7,
		10,
		13
	],
	"7#9": [
		0,
		4,
		7,
		10,
		15
	],
	"7#11": [
		0,
		4,
		7,
		10,
		18
	],
	"7b13": [
		0,
		4,
		7,
		10,
		20
	]
};
const pitchClass = (letter, accidentals) => {
	let pc = LETTERS[letter.toLowerCase()];
	for (const accidental of accidentals) pc += accidental === "#" ? 1 : -1;
	return (pc % 12 + 12) % 12;
};
/**
* A chord symbol (`G`, `Bm7`, `D/F#`), or a root with its octave, a colon and the quality
* (`C3:m7`).
*/
function parseChord(symbol) {
	if (symbol.includes(":")) {
		const [root = "", quality = ""] = symbol.split(":");
		const intervals = CHORDS[quality];
		if (!intervals) throw new Error(`Unknown chord quality "${quality}".`);
		return {
			root: midi(root),
			intervals,
			bass: null,
			quality
		};
	}
	const m = /^([A-G])([#b]*)([^/]*)(?:\/([A-G])([#b]*))?$/.exec(symbol);
	const intervals = m ? CHORDS[m[3]] : void 0;
	if (!m || !intervals) throw new Error(`Unknown chord "${symbol}". Write a symbol such as G, Bm7 or D/F#, or C3:m7 with an octave.`);
	return {
		root: 48 + pitchClass(m[1], m[2]),
		intervals,
		bass: m[4] ? pitchClass(m[4], m[5] ?? "") : null,
		quality: m[3]
	};
}
/**
* How `.voicing()` spreads the notes of a chord:
*
* - "full": the root at the bottom and three voices over it, more for a chord of five or
*   six notes.
* - "rootless": four voices without the root, with the ninth or thirteenth that suits the
*   chord, as a pianist plays over a bass player.
* - "drop2": four voices in close position with the second from the top an octave lower.
* - "close": every note of the chord once, as near together as they go.
*/
const VOICING_NAMES = [
	"full",
	"rootless",
	"drop2",
	"close"
];
/** Highest MIDI number of pitch class `pc` at or below `limit`. */
const below = (pc, limit) => limit - ((limit - pc) % 12 + 12) % 12;
/** Lowest MIDI number of pitch class `pc` at or above `limit`. */
const above = (pc, limit) => limit + ((pc - limit) % 12 + 12) % 12;
/** Close position: every pitch class once, under or over the anchor. */
function closePosition(chord, anchor, mode) {
	return [...new Set(chord.intervals.map((i) => (chord.root + i) % 12))].map((pc) => mode === "below" ? below(pc, anchor) : above(pc, anchor)).sort((a, b) => a - b);
}
const TONAL_NAMES = "C Db D Eb E F F# G Ab A Bb B".split(" ");
/** A MIDI number as Tonal writes a note: 61 is `Db4`. */
const tonalNote = (midiNumber) => `${TONAL_NAMES[(midiNumber % 12 + 12) % 12]}${Math.floor(midiNumber / 12) - 1}`;
/** `c3` and `c6`: a voicing reaches past them only when its anchor is nearer than an octave. */
const FLOOR = 48;
const CEILING = 84;
/**
* Where the notes of a voicing may be: two octaves under the anchor ("below") or over it
* ("above"), but not into the mud under c3 or over c6, and an octave at the least.
*/
function reach(anchor, mode) {
	return mode === "below" ? [Math.max(anchor - 24, Math.min(anchor - 12, FLOOR)), anchor] : [anchor, Math.min(anchor + 24, Math.max(anchor + 12, CEILING))];
}
/**
* The options Tonal's `Voicing.get` (`@tonaljs/voicing`, MIT) is asked with; the first
* that gives a voicing wins. `size` is how many different notes the chord has.
*/
function tonalOptions(name, low, high, size, under) {
	const range = (from, to) => [tonalNote(from), tonalNote(to)];
	if (name === "rootless") return [{
		template: "rootless",
		voices: 4,
		range: range(Math.min(low + 2, high - 12), high)
	}];
	if (name === "drop2") return [{
		spacing: "drop2",
		voices: 4,
		range: range(low, high)
	}];
	const options = [];
	for (let voices = Math.max(3, size - 1); voices >= 2; voices--) options.push({
		bass: "root",
		bassRange: range(low - under, low - under + 11),
		voices,
		range: range(Math.min(low + 7, high - 12), high)
	});
	return options;
}
/**
* How far under the range the root of a "full" voicing may lie: with the range from c3,
* roots from f2 to e3. A root higher than that sits right under the other notes, and the
* chord is no wider than in root position.
*/
const BASS_UNDER = 7;
const voiced = /* @__PURE__ */ new Map();
/** A chord voiced by Tonal; empty when Tonal has no voicing for it there. */
function tonalNotes(chord, voicing) {
	const { name, mode, previous } = voicing;
	const anchor = Math.round(voicing.anchor);
	const rootClass = (chord.root % 12 + 12) % 12;
	const symbol = `${TONAL_NAMES[rootClass]}${chord.quality}`;
	const key = `${name} ${mode} ${anchor} ${symbol} ${previous?.join(",") ?? ""}`;
	const known = voiced.get(key);
	if (known) return [...known];
	const [low, high] = reach(anchor, mode);
	const classes = new Set(chord.intervals.map((i) => (rootClass + i) % 12));
	const kept = chord.intervals.filter((i) => i % 12 !== 0 && i % 12 !== 7).map((i) => (rootClass + i) % 12);
	const led = previous?.length ? { previous: previous.map(tonalNote) } : {};
	let notes = [];
	const under = name === "full" && mode === "below" ? BASS_UNDER : 0;
	for (const options of tonalOptions(name, low, high, classes.size, under)) {
		let found;
		try {
			found = get(symbol, {
				...options,
				...led
			}).map(midi);
		} catch {
			found = [];
		}
		const fits = found.every((note) => note >= low - under && note <= high) && (name === "rootless" ? kept.every((pc) => found.some((note) => note % 12 === pc)) : found.every((note) => classes.has(note % 12)));
		if (found.length >= 2 && fits) {
			notes = found.sort((a, b) => a - b);
			break;
		}
	}
	if (voiced.size > 4096) voiced.clear();
	voiced.set(key, notes);
	return [...notes];
}
/**
* The notes of a chord, lowest first.
*
* Without a voicing: root position from the chord's own root, a slash bass below it.
* "below": the voicing's top note at or below the anchor.
* "above": its bottom note at or above the anchor.
* "root": the bass (the root, or the note after a slash) at or above the anchor, the
* rest stacked over it.
* "below" and "above" take their notes from Tonal's voicings (`VOICING_NAMES`), within two
* octaves of the anchor (`reach`) and as near the voicing before as they go. A chord Tonal
* has no voicing for is voiced "full", and failing that in close position. They are the
* upper notes only: they leave a slash bass to the bass part, so every part can share one
* progression.
*/
function voiceChord(chord, voicing) {
	const { root, intervals, bass } = chord;
	if (!voicing) {
		const notes = intervals.map((i) => root + i);
		return bass === null ? notes : [below(bass, root - 1), ...notes];
	}
	const { anchor, mode, name = "full" } = voicing;
	if (mode === "root") {
		if (bass === null) {
			const low = above(root % 12, anchor);
			return intervals.map((i) => low + i);
		}
		const low = above(bass, anchor);
		return [low, ...[...new Set(intervals.map((i) => (root + i) % 12))].filter((pc) => pc !== bass).map((pc) => above(pc, low + 1)).sort((a, b) => a - b)];
	}
	for (const tried of /* @__PURE__ */ new Set([name, "full"])) {
		if (tried === "close") break;
		const notes = tonalNotes(chord, {
			...voicing,
			name: tried
		});
		if (notes.length) return notes;
	}
	return closePosition(chord, anchor, mode);
}
/**
* A voicing moved `steps` notes up along its own chord (down for a negative number): each
* voice goes to the next note of the chord, so `1` turns c e g into e g c. Tonal's
* `Voicing.invert`.
*/
function invertVoicing(notes, steps) {
	if (!steps || !notes.length) return [...notes];
	const moved = invert(notes.map(tonalNote), steps).map(midi);
	return moved.length === notes.length ? moved : [...notes];
}
// src/core/part.ts
const SINGLE = /^[^\s\[\]<>,|*/@!?%()]+$/;
const NUMERIC = /^-?(?:\d+(?:\.\d+)?|\.\d+)(?:e-?\d+)?$/i;
const TIME = 1e-7;
const MAX_NOTES = 1e5;
const numeric = (text) => NUMERIC.test(text) ? Number(text) : text;
function parsed(value, what) {
	if (typeof value !== "string" && !(value instanceof Notation)) throw new Error(`${what} takes a notation string ("a b c") or a builder such as seq(…).`);
	const source = typeof value === "string" ? sourceOf(value) : value;
	try {
		return {
			source,
			tree: parseNotation(source.text)
		};
	} catch (error) {
		if (error instanceof NotationError) {
			const range = rangeIn(source, Math.min(error.at, source.text.length - 1), 1);
			if (range) error.offset = range[0];
		}
		throw error;
	}
}
function setting(value, what) {
	if (value instanceof Signal) return {
		kind: "signal",
		signal: value
	};
	if (value instanceof Notation) return {
		kind: "notation",
		...parsed(value, what)
	};
	if (typeof value === "number") {
		if (!Number.isFinite(value)) throw new Error(`${what} needs a finite number.`);
		return {
			kind: "fixed",
			value
		};
	}
	if (typeof value === "boolean") return {
		kind: "fixed",
		value: value ? 1 : 0
	};
	if (typeof value === "string") {
		const text = value.trim();
		if (!text) throw new Error(`${what} cannot be empty.`);
		if (SINGLE.test(text) && !isRest(text) && text !== "_" && !text.includes("..")) return {
			kind: "fixed",
			value: numeric(text)
		};
		return {
			kind: "notation",
			...parsed(value, what)
		};
	}
	if (Array.isArray(value) && value.every((x) => typeof x === "number" && Number.isFinite(x))) return {
		kind: "fixed",
		value: [...value]
	};
	throw new Error(`${what} takes a number, a notation string, a signal or a list of numbers.`);
}
/** A setting's value at `time` (bars); undefined where its notation rests. */
function read(s, time, seed) {
	if (s.kind === "fixed") return s.value;
	if (s.kind === "signal") {
		const value = s.signal.at(time, seed);
		return Number.isFinite(value) ? value : void 0;
	}
	const held = heldAt(s.tree, time, seed)[0];
	return held ? numeric(held.value) : void 0;
}
function readNumber(s, time, seed, what, asNote = false) {
	const value = read(s, time, seed);
	if (value === void 0) return void 0;
	if (typeof value === "number") return value;
	if (asNote && typeof value === "string") return midi(value);
	throw new Error(`${what} needs numbers, not "${value}".`);
}
function bounded$1(value, min, max, what) {
	if (typeof value !== "number" || !(value >= min && value <= max)) throw new RangeError(`${what} must be between ${min} and ${max}.`);
	return value;
}
/**
* Parses `.during()` windows: `"0-4 6-8"` (spaces or commas between windows, fractions of
* a bar allowed) or a list of [start, end] pairs. Windows that overlap or touch are
* merged. At most 32.
*/
function barWindows(windows) {
	let list;
	if (typeof windows === "string") list = windows.split(/[\s,]+/).filter((w) => w !== "").map((item) => {
		const m = /^(\d+(?:\.\d+)?|\.\d+)-(\d+(?:\.\d+)?|\.\d+)$/.exec(item);
		if (!m) throw new Error(`during() windows look like "0-4 6-8" (start-end in bars); got "${item}".`);
		return [Number(m[1]), Number(m[2])];
	});
	else if (Array.isArray(windows)) list = windows.map(([b, e]) => [Number(b), Number(e)]);
	else throw new Error("during() takes windows such as \"0-4 6-8\".");
	if (!list.length) throw new Error("during() needs at least one window.");
	if (list.length > 32) throw new Error("during() takes at most 32 windows.");
	for (const [b, e] of list) if (!(Number.isFinite(b) && Number.isFinite(e) && b >= 0 && e > b)) throw new Error(`during() windows need 0 <= start < end; got ${b}-${e}.`);
	list.sort((a, b) => a[0] - b[0]);
	const merged = [];
	for (const [b, e] of list) {
		const last = merged[merged.length - 1];
		if (last && b <= last[1]) last[1] = Math.max(last[1], e);
		else merged.push([b, e]);
	}
	return merged;
}
var Part = class Part {
	tree;
	/** @internal */
	constructor(tree) {
		this.tree = tree;
	}
	/** @internal A copy with every leaf changed. */
	each(change) {
		const walk = (tree) => "leaf" in tree ? { leaf: change(tree.leaf) } : "layers" in tree ? { layers: tree.layers.map(walk) } : {
			every: tree.every,
			base: walk(tree.base),
			other: walk(tree.other)
		};
		return new Part(walk(this.tree));
	}
	op(op) {
		return this.each((leaf) => ({
			...leaf,
			ops: [...leaf.ops, op]
		}));
	}
	/** Plays the notation `times` as fast: `.fast(2)` fits two rounds into a bar. */
	fast(times) {
		bounded$1(times, 1 / 256, 256, "fast()");
		return this.each((leaf) => ({
			...leaf,
			speed: leaf.speed * times
		}));
	}
	/** Stretches the notation: `.slow(2)` takes two bars for one round. */
	slow(times) {
		bounded$1(times, 1 / 256, 256, "slow()");
		return this.each((leaf) => ({
			...leaf,
			speed: leaf.speed / times
		}));
	}
	/** Moves every note `bars` later. */
	late(bars) {
		bounded$1(bars, -1024, 1024, "late()");
		return this.each((leaf) => ({
			...leaf,
			shift: leaf.shift + bars
		}));
	}
	/** Moves every note `bars` earlier. */
	early(bars) {
		return this.late(-bars);
	}
	/** Moves each note by seconds: a number, or a signal such as `rand.range(0, 0.01)`. */
	nudge(seconds) {
		const nudge = setting(seconds, "nudge()");
		return this.each((leaf) => ({
			...leaf,
			nudge
		}));
	}
	/**
	* Swing: the bar is cut into `slices` equal parts (4 by default, the beats), and a note
	* in the second half of a part is delayed by `amount` of that half.
	*/
	swing(amount, slices = 4) {
		bounded$1(amount, 0, 1, "swing()");
		if (!Number.isInteger(slices) || slices < 1 || slices > 64) throw new RangeError("swing() cuts the bar into 1 to 64 parts.");
		return this.each((leaf) => ({
			...leaf,
			swing: [amount, slices]
		}));
	}
	/** Plays only in these bars: `.during("0-4 6-8")` (from zero, the end not included). */
	during(windows) {
		const list = barWindows(windows);
		return this.each((leaf) => ({
			...leaf,
			windows: list
		}));
	}
	/** Takes the rhythm from `rhythm` ("x ~ x x"): each x plays what the part holds then. */
	struct(rhythm) {
		return this.op({
			op: "struct",
			...parsed(rhythm, "struct()")
		});
	}
	/**
	* Plays the notes the part holds at once one after the other: the numbers pick them,
	* 0 the first as written, and wrap around past the last.
	*/
	arp(order) {
		return this.op({
			op: "arp",
			...parsed(order, "arp()")
		});
	}
	/** Keeps the notes that start where `mask` holds 1 (or x), one round per bar. */
	mask(mask) {
		return this.op({
			op: "mask",
			...parsed(mask, "mask()")
		});
	}
	/** Repeats every note `times` within its own length. */
	ply(times) {
		if (!Number.isInteger(times) || times < 1 || times > 64) throw new RangeError("ply() takes a whole number from 1 to 64.");
		return this.op({
			op: "ply",
			times
		});
	}
	/** Plays every bar backwards. */
	rev() {
		return this.op({ op: "rev" });
	}
	/** Keeps each note with this chance (0 to 1), decided by the song's seed. */
	prob(chance) {
		bounded$1(chance, 0, 1, "prob()");
		return this.each((leaf) => ({
			...leaf,
			chance: leaf.chance * chance
		}));
	}
	/** In every `bars`th bar, plays `change(part)` instead. */
	every(bars, change) {
		if (!Number.isInteger(bars) || bars < 1 || bars > 1024) throw new RangeError("every() takes a whole number of bars.");
		return new Part({
			every: bars,
			base: this.tree,
			other: changed(change, this, "every()").tree
		});
	}
	/** Adds a copy, `bars` later and changed by `change`: `.off(1 / 8, (p) => p.add(7))`. */
	off(bars, change) {
		return new Part({ layers: [this.tree, changed(change, this, "off()").late(bars).tree] });
	}
	/** Adds a changed copy on top: `.superimpose((p) => p.add(12))`. */
	superimpose(change) {
		return this.off(0, change);
	}
	/**
	* Adds to the written values: semitones for `note()` and `chord()`, scale degrees for
	* `degree()`. A notation string changes it over time: `.add("<0 3 5>")`.
	*/
	add(amount) {
		const s = setting(amount, "add()");
		return this.each((leaf) => ({
			...leaf,
			adds: [...leaf.adds, s]
		}));
	}
	/** Moves the finished pitch by semitones. */
	transpose(semitones) {
		const s = setting(semitones, "transpose()");
		return this.each((leaf) => ({
			...leaf,
			transposes: [...leaf.transposes, s]
		}));
	}
	/** The scale the degrees of `degree()` count in: `.scale("C4:minor")`. */
	scale(key) {
		parseScale(key);
		return this.each((leaf) => ({
			...leaf,
			scale: key
		}));
	}
	/** Sets the pitch, for a part made with `sound()` or over the written notes: `.note("d2")`. */
	note(pitch) {
		const s = setting(pitch, "note()");
		return this.each((leaf) => ({
			...leaf,
			controls: {
				...leaf.controls,
				note: s
			}
		}));
	}
	voiced(change) {
		return this.each((leaf) => {
			if (leaf.mode !== "chord") throw new Error("Voicings need chord().");
			return {
				...leaf,
				voicing: {
					...leaf.voicing ?? {
						anchor: {
							kind: "fixed",
							value: "c5"
						},
						mode: "below",
						name: "full"
					},
					...change
				}
			};
		});
	}
	/**
	* Voices the chords of `chord()` instead of playing them in root position: within two
	* octaves under an anchor note (c5), each as near the chord before as it goes. "full"
	* (the default) puts the root at the bottom and three voices or more over it;
	* "rootless", "drop2" and "close" are the other voicings.
	*/
	voicing(name = "full") {
		if (!VOICING_NAMES.includes(name)) throw new Error(`voicing() takes ${VOICING_NAMES.map((n) => `"${n}"`).join(", ")}, or nothing for "full".`);
		return this.voiced({ name });
	}
	/** The note a voicing stays next to: `.anchor("g4")`, or one per bar: `.anchor("<b4 d5>")`. */
	anchor(note) {
		return this.voiced({ anchor: setting(note, "anchor()") });
	}
	/**
	* Where a voicing sits: its top "below" the anchor, its bottom "above" it, or its "root"
	* there (the chord in root position from the anchor up, whatever the voicing).
	*/
	mode(mode) {
		if (![
			"below",
			"above",
			"root"
		].includes(mode)) throw new Error("mode() takes \"below\", \"above\" or \"root\".");
		return this.voiced({ mode });
	}
	/**
	* Moves each chord of `chord()` up along its own notes: `.inversion(1)` turns c e g into
	* e g c, `.inversion(-1)` into g c e. `"<0 1>"` gives one per bar.
	*/
	inversion(steps) {
		const inversion = setting(steps, "inversion()");
		return this.each((leaf) => {
			if (leaf.mode !== "chord") throw new Error("inversion() needs chord().");
			return {
				...leaf,
				inversion
			};
		});
	}
	/** Plays only the bass note of each chord of `chord()`, in this octave. */
	rootNotes(octave = 2) {
		if (!Number.isInteger(octave) || octave < 0 || octave > 7) throw new RangeError("rootNotes() takes an octave from 0 to 7.");
		return this.each((leaf) => {
			if (leaf.mode !== "chord") throw new Error("rootNotes() needs chord().");
			return {
				...leaf,
				rootOctave: octave
			};
		});
	}
	/** Scales each note's velocity: `.accent("1 .6 .8 .6")`, `.accent(rand.range(0.8, 1))`. */
	accent(factor) {
		const s = setting(factor, "accent()");
		return this.each((leaf) => ({
			...leaf,
			accents: [...leaf.accents, s]
		}));
	}
	/** Varies each note's velocity at random, by up to `amount` (0 to 1) below its value. */
	humanize(amount) {
		bounded$1(amount, 0, 1, "humanize()");
		return this.accent(new Signal((t, s) => 1 - amount * randAt(t, streamSeed(s, .731))));
	}
	/**
	* Makes the part dip whenever the kick plays (or the track named `by`): `amount` is how
	* far (0 to 0.9), `release` how long it takes to come back, in seconds.
	*/
	duck(amount = .4, release = .18, by = "kick") {
		bounded$1(amount, 0, .9, "duck() amount");
		bounded$1(release, .02, 1.5, "duck() release");
		if (typeof by !== "string" || !by) throw new Error("duck() takes the name of a track.");
		return this.each((leaf) => ({
			...leaf,
			controls: {
				...leaf.controls,
				duckdepth: {
					kind: "fixed",
					value: amount
				},
				duckattack: {
					kind: "fixed",
					value: release
				},
				duckedby: {
					kind: "fixed",
					value: by
				}
			}
		}));
	}
	/** Sets score parameters by name: `.set({ squiz: 2, vowel: "a" })`. */
	set(parameters) {
		if (!parameters || typeof parameters !== "object" || Array.isArray(parameters)) throw new Error("set() takes an object: .set({ name: value }).");
		const controls = Object.fromEntries(Object.entries(parameters).map(([key, value]) => [key, key === "byteBeatExpression" && typeof value === "string" ? {
			kind: "fixed",
			value
		} : setting(value, `set({ ${key} })`)]));
		return this.each((leaf) => ({
			...leaf,
			controls: {
				...leaf.controls,
				...controls
			}
		}));
	}
};
function changed(change, part, what) {
	if (typeof change !== "function") throw new Error(`${what} needs a function, such as (p) => p.add(7).`);
	const result = change(part);
	if (!(result instanceof Part)) throw new Error(`The function given to ${what} must return a part.`);
	return result;
}
const methods = Part.prototype;
for (const [name, keys] of SOUND_METHODS) methods[name] = function(...values) {
	if (!values.length) throw new Error(`${name}() needs a value.`);
	if (values.length > keys.length) throw new Error(keys.length === 1 ? `${name}() takes one value.` : `${name}() takes at most ${keys.length} values: ${keys.join(", ")}.`);
	const controls = {};
	values.forEach((value, i) => {
		if (value !== void 0) controls[keys[i]] = setting(value, `${name}()`);
	});
	return this.each((leaf) => ({
		...leaf,
		controls: {
			...leaf.controls,
			...controls
		}
	}));
};
function make(mode, notation, name) {
	if (typeof notation === "number") notation = String(notation);
	const { source, tree } = parsed(notation, `${name}()`);
	return new Part({ leaf: {
		mode,
		source,
		tree,
		speed: 1,
		ops: [],
		scale: "C4:major",
		voicing: null,
		inversion: null,
		rootOctave: null,
		adds: [],
		transposes: [],
		accents: [],
		shift: 0,
		swing: null,
		nudge: null,
		chance: 1,
		windows: null,
		controls: {}
	} });
}
/** Sounds by name, one per step: `sound("kick ~ snare ~")`; `"hh:3"` is variant 3 of a set. */
const sound = (notation) => make("sound", notation, "sound");
/** Pitches as note names (c4 is middle C) or MIDI numbers: `note("c3 e3 [g3 c4]")`. */
const note = (notation) => make("note", notation, "note");
/** Scale degrees, 0 the root: `degree("0 2 4").scale("C4:minor")`. */
const degree = (notation) => make("degree", notation, "degree");
/** Chord symbols: `chord("<Dm7 G7 Cmaj7>")`, or with the root's octave, `chord("C3:m7")`. */
const chord = (notation) => make("chord", notation, "chord");
/** Several parts as one: they play together in one track. */
function layer(...parts) {
	if (!parts.length) throw new Error("stack() needs at least one part.");
	for (const part of parts) if (!(part instanceof Part)) throw new Error("stack() takes parts, or notation items, not both.");
	return new Part({ layers: parts.map((p) => p.tree) });
}
const truthy = (value) => ![
	"0",
	"false",
	"f"
].includes(value);
/**
* Looks up the tones that sound at a time, in the order they were written. The tones are
* sorted into the bars they reach, so a lookup reads one bar and not the whole song.
*/
function sounding(tones) {
	const bars = /* @__PURE__ */ new Map();
	for (const tone of tones) {
		const last = Math.floor(tone.start + tone.length);
		for (let bar = Math.floor(tone.start); bar <= last; bar++) {
			const list = bars.get(bar);
			if (list) list.push(tone);
			else bars.set(bar, [tone]);
		}
	}
	return (time) => (bars.get(Math.floor(time + TIME)) ?? []).filter((t) => t.start <= time + TIME && time + TIME < t.start + t.length);
}
function leafNotes(leaf, ctx) {
	const { bars, seed } = ctx;
	const site = (source, at, length) => {
		const range = rangeIn(source, at, length);
		return range ? [range] : [];
	};
	let tones = [];
	const steps = stepsBetween(leaf.tree, 0, bars * leaf.speed, seed);
	const { voicing } = leaf;
	/**
	* The voicing of a chord that starts at `start`, as near `before` (the voicing of the
	* chord before) as it goes.
	*/
	const voice = (symbol, start, before) => voiceChord(symbol, {
		anchor: readNumber(voicing.anchor, start, seed, "anchor()", true) ?? 72,
		mode: voicing.mode,
		name: voicing.name,
		previous: before
	});
	let voicedBefore;
	if (leaf.mode === "chord" && voicing && leaf.rootOctave === null && ctx.loop) try {
		for (const step of steps) voicedBefore = voice(parseChord(step.value), step.start / leaf.speed, voicedBefore);
	} catch {
		voicedBefore = void 0;
	}
	for (const step of steps) {
		const start = step.start / leaf.speed;
		const length = step.length / leaf.speed;
		const sites = site(leaf.source, step.at, step.value.length);
		const reading = (read) => {
			try {
				return read();
			} catch (error) {
				const bad = new NotationError(error instanceof Error ? error.message : String(error), step.at);
				bad.offset = sites[0]?.[0];
				throw bad;
			}
		};
		if (leaf.mode === "sound") tones.push({
			start,
			length,
			sound: step.value,
			sites
		});
		else if (leaf.mode === "note") tones.push({
			start,
			length,
			pitch: reading(() => midi(step.value)),
			sites
		});
		else if (leaf.mode === "degree") {
			const degree = reading(() => {
				const n = Number(step.value);
				if (!Number.isInteger(n)) throw new Error(`degree() takes whole numbers, not "${step.value}".`);
				return n;
			});
			tones.push({
				start,
				length,
				degree,
				sites
			});
		} else {
			const symbol = reading(() => parseChord(step.value));
			let pitches;
			if (leaf.rootOctave !== null) pitches = [12 * (leaf.rootOctave + 1) + (symbol.bass ?? symbol.root % 12)];
			else if (voicing) pitches = voicedBefore = voice(symbol, start, voicedBefore);
			else pitches = voiceChord(symbol);
			if (leaf.inversion && leaf.rootOctave === null) {
				const by = readNumber(leaf.inversion, start, seed, "inversion()") ?? 0;
				if (!Number.isInteger(by) || Math.abs(by) > 24) throw new Error("inversion() takes whole numbers from -24 to 24.");
				pitches = invertVoicing(pitches, by);
			}
			for (const pitch of pitches) tones.push({
				start,
				length,
				pitch,
				sites
			});
		}
	}
	for (const op of leaf.ops) {
		if (op.op === "ply") tones = tones.flatMap((t) => Array.from({ length: op.times }, (_, i) => ({
			...t,
			start: t.start + i * t.length / op.times,
			length: t.length / op.times
		}))).filter((t) => t.start < bars - TIME);
		else if (op.op === "rev") tones = tones.map((t) => {
			const bar = Math.floor(t.start + TIME);
			return {
				...t,
				start: Math.max(bar, 2 * bar + 1 - t.start - t.length)
			};
		}).sort((a, b) => a.start - b.start);
		else if (op.op === "mask") tones = tones.filter((t) => {
			const held = heldAt(op.tree, t.start, seed)[0];
			return held !== void 0 && truthy(held.value);
		});
		else {
			const next = [];
			const at = sounding(tones);
			for (const step of stepsBetween(op.tree, 0, bars, seed)) {
				const held = at(step.start);
				const sites = site(op.source, step.at, step.value.length);
				const place = (t) => ({
					...t,
					start: step.start,
					length: step.length,
					sites: [...t.sites, ...sites]
				});
				if (op.op === "struct") {
					if (truthy(step.value)) next.push(...held.map(place));
				} else if (held.length) {
					const index = Number(step.value);
					if (!Number.isInteger(index)) {
						const bad = new NotationError(`arp() picks with whole numbers, not "${step.value}".`, step.at);
						bad.offset = sites[0]?.[0];
						throw bad;
					}
					next.push(place(held[(index % held.length + held.length) % held.length]));
				}
			}
			tones = next;
		}
		if (tones.length > MAX_NOTES) throw new Error("The part has more than 100,000 notes.");
	}
	const notes = [];
	const chanceSeed = streamSeed(seed, .917);
	const sum = (settings, time, what) => settings.reduce((total, s) => total + (readNumber(s, time, seed, what, true) ?? 0), 0);
	for (const tone of tones) {
		const time = tone.start;
		if (leaf.chance < 1 && randAt(time, chanceSeed) >= leaf.chance) continue;
		let start = time + leaf.shift;
		if (leaf.swing) {
			const [amount, slices] = leaf.swing;
			const position = time * slices;
			if (position - Math.floor(position + TIME) >= .4999999) start += amount / (2 * slices);
		}
		if (start < -1e-7 || start >= bars - TIME) {
			if (!ctx.loop) continue;
			start = (start % bars + bars) % bars;
			if (bars - start < TIME) start = 0;
		}
		if (start < 0) start = 0;
		if (leaf.windows && !leaf.windows.some(([b, e]) => start >= b - TIME && start < e - TIME)) continue;
		const values = {};
		for (const [key, s] of Object.entries(leaf.controls)) {
			const value = read(s, time, seed);
			if (value !== void 0) values[key] = value;
		}
		if (tone.sound !== void 0 && values.sound === void 0) values.sound = tone.sound;
		if (typeof values.sound === "string" && values.sound.includes(":")) {
			const [name = "", variant = "", ...rest] = values.sound.split(":");
			if (!name || rest.length || !/^\d+$/.test(variant)) throw new Error(`Write a sound as "name" or "name:2" (a variant of a set), not "${values.sound}".`);
			values.sound = name;
			values.variant = Number(variant);
		}
		let pitch = tone.pitch;
		if (values.note !== void 0) pitch = midi(values.note) + sum(leaf.adds, time, "add()");
		else if (tone.degree !== void 0) {
			const degree = tone.degree + sum(leaf.adds, time, "add()");
			if (!Number.isInteger(degree)) throw new Error("Scale degrees are whole numbers.");
			pitch = scaleNote(degree, leaf.scale);
		} else if (pitch !== void 0) pitch += sum(leaf.adds, time, "add()");
		if (pitch !== void 0) values.note = pitch + sum(leaf.transposes, time, "transpose()");
		else delete values.note;
		if (leaf.accents.length) {
			let velocity = typeof values.velocity === "number" ? values.velocity : 1;
			for (const accent of leaf.accents) velocity *= readNumber(accent, time, seed, "accent()") ?? 1;
			values.velocity = velocity;
		}
		if (leaf.nudge) {
			const seconds = readNumber(leaf.nudge, time, seed, "nudge()");
			if (seconds) values.nudge = seconds;
		}
		notes.push({
			start,
			length: tone.length,
			values,
			sites: tone.sites
		});
	}
	return notes;
}
/** The bar a note belongs to for `every()`: where it starts. */
const barOf = (note) => Math.floor(note.start + TIME);
function treeNotes(tree, ctx) {
	if ("leaf" in tree) return leafNotes(tree.leaf, ctx);
	if ("layers" in tree) return tree.layers.flatMap((t) => treeNotes(t, ctx));
	const turn = (note) => (barOf(note) + 1) % tree.every === 0;
	return [...treeNotes(tree.base, ctx).filter((note) => !turn(note)), ...treeNotes(tree.other, ctx).filter(turn)];
}
/** The notes a part plays in a song, in time order. */
function expand(part, ctx) {
	const notes = treeNotes(part.tree, ctx);
	if (notes.length > MAX_NOTES) throw new Error("The part has more than 100,000 notes.");
	return notes.sort((a, b) => a.start - b.start);
}
// src/score/packs.ts
const PACK_NAMES = [
	"fluid",
	"vcsl",
	"dirt",
	"machines"
];
const packs = {};
/** The packs that have arrived. */
function samplePacks() {
	return packs;
}
/** Adds packs that arrived from elsewhere (the page, for the compiler worker). */
function registerSamplePacks(arrived) {
	for (const name of PACK_NAMES) {
		const pack = arrived[name];
		if (pack && !packs[name]) packs[name] = pack;
	}
}
/**
* Sample maps of `samples()` sources loaded by address that replace Walzer's sounds, as
* fetched (raw JSON), by manifest URL; null when the fetch failed. The compiler needs their
* sound names; it notes the ones missing (`SampleRegistry.needsMaps`) and the host fetches
* them (`loadSampleMaps`) and compiles again, like the pack indexes.
*/
const maps = {};
/** The sample maps that have arrived (or failed: null). */
function sampleMaps() {
	return maps;
}
/** Adds sample maps that arrived from elsewhere (the page, for the compiler worker). */
function registerSampleMaps(arrived) {
	Object.assign(maps, arrived);
}
/** True when every named pack has arrived. */
function hasSamplePacks(names = PACK_NAMES) {
	for (const name of names) if (!packs[name]) return false;
	return true;
}
// src/core/samples.ts
/** The name of the sample map a repository or folder holds. */
const MAP_FILE = "strudel.json";
const plainObject$1 = (value) => !!value && typeof value === "object" && [Object.prototype, null].includes(Object.getPrototypeOf(value));
/** Joins a base URL and a path. */
function joinUrl(base, path) {
	if (/^[a-z][a-z0-9+.-]*:\/\//i.test(path)) return path;
	return base + path;
}
function githubSource(spec) {
	const [user, repo, branch = "main", ...rest] = spec.slice(7).split("/").filter(Boolean);
	if (!user || !repo) throw new Error(`samples("${spec}") needs the form github:user/repo.`);
	const base = `https://raw.githubusercontent.com/${user}/${repo}/${branch}/${rest.length ? rest.join("/") + "/" : ""}`;
	return {
		kind: "github",
		spec,
		user,
		repo,
		branch,
		base,
		manifest: `${base}${MAP_FILE}`
	};
}
function baseUrl(base) {
	const text = String(base ?? "");
	if (!text) return "";
	const url = text.startsWith("github:") ? githubSource(text).base : text;
	return url.endsWith("/") ? url : `${url}/`;
}
/** The files of one entry of a sample map. */
function sampleFiles(value, base) {
	if (typeof value === "string") return [{ url: joinUrl(base, value) }];
	if (Array.isArray(value)) return value.map((item) => ({ url: joinUrl(base, String(item)) }));
	if (value && typeof value === "object") {
		const out = [];
		for (const [key, item] of Object.entries(value)) {
			const note = midiOf(key);
			if (note === void 0) continue;
			for (const file of sampleFiles(item, base)) out.push({
				...file,
				note
			});
		}
		return out;
	}
	return [];
}
/** The sounds of a sample map, as `samples({...})` takes it, with paths joined to `root`. */
function mapSounds(map, root) {
	const sounds = {};
	for (const [name, entry] of Object.entries(map)) {
		if (name.startsWith("_")) continue;
		const files = sampleFiles(entry, root);
		if (files.length) sounds[name] = files;
	}
	return sounds;
}
/**
* A source loaded by address with the sounds of its sample map, when the host has fetched
* that map (`sampleMaps`, src/score/load-packs.ts); otherwise the source as it is.
*/
function withFetchedSounds(source) {
	if (source.kind === "map" || source.sounds) return source;
	const map = sampleMaps()[source.manifest];
	if (!plainObject$1(map)) return source;
	const root = map._base ? baseUrl(map._base) : source.base;
	return {
		...source,
		sounds: mapSounds(map, root)
	};
}
let pending = [];
let pendingWarnings = [];
/** The sources and warnings collected since the last call; `song()` takes them. */
function takeSamples() {
	const taken = {
		samples: pending,
		warnings: pendingWarnings
	};
	pending = [];
	pendingWarnings = [];
	return taken;
}
/**
* Loads sounds for the song that follows: a map of names to files, the URL of a sample
* map (JSON), or `github:user/repo`. `{ overwrite: false }` as the last argument only adds
* names Walzer does not have itself.
*/
function samples(source, ...rest) {
	const last = rest.at(-1);
	const given = plainObject$1(last) ? (rest.pop(), last.overwrite) : void 0;
	const options = typeof given === "boolean" ? { overwrite: given } : {};
	if (typeof source === "string") {
		if (source.startsWith("github:")) pending.push({
			...githubSource(source),
			...options
		});
		else if (/^https?:\/\//.test(source)) {
			const path = source.replace(/[?#].*$/, "");
			const query = source.slice(path.length);
			const file = path.endsWith(".json") ? path : `${path.replace(/\/?$/, "/")}${MAP_FILE}`;
			pending.push({
				kind: "url",
				manifest: file + query,
				base: file.slice(0, file.lastIndexOf("/") + 1),
				...options
			});
		} else pendingWarnings.push(`samples("${source}"): only github:user/repo, URLs and sample maps are supported; ignored.`);
		return;
	}
	if (plainObject$1(source)) {
		const root = baseUrl(rest[0] ?? source._base);
		pending.push({
			kind: "map",
			base: root,
			sounds: mapSounds(source, root),
			...options
		});
		return;
	}
	pendingWarnings.push("samples() needs a source; the call was ignored.");
}
// src/core/song.ts
/** The names of SongOptions; anything else is a mistake. */
const SONG_OPTIONS = [
	"title",
	"bpm",
	"bars",
	"seed",
	"loop",
	"tail",
	"polyphony",
	"each",
	"master"
];
/**
* Walzer's output stage: unity gain, a 5 Hz DC blocker and a soft limiter (tanh at
* 0 dBFS) instead of clipping.
*/
const DEFAULT_MASTER = {
	gain: 1,
	dc: 5,
	limiter: "soft",
	ceiling: 0
};
function bounded(value, min, max, what) {
	if (typeof value !== "number" || !(value >= min && value <= max)) throw new RangeError(`${what} must be a number from ${min} to ${max}.`);
	return value;
}
const plainObject = (value) => !!value && typeof value === "object" && [Object.prototype, null].includes(Object.getPrototypeOf(value));
/** Master settings with their defaults filled in. */
function masterSettings(options) {
	if (!plainObject(options)) throw new Error("Master settings must be an object.");
	for (const key of Object.keys(options)) if (![
		"gain",
		"dc",
		"limiter",
		"ceiling",
		"compressor"
	].includes(key)) throw new Error(`The master has no setting "${key}".`);
	const limiter = options.limiter ?? "soft";
	if (limiter !== "soft" && limiter !== "hard" && limiter !== "none") throw new Error("The master limiter is \"soft\", \"hard\" or \"none\".");
	const c = options.compressor;
	if (c !== void 0 && c !== false && !plainObject(c)) throw new Error("Compressor settings must be an object or false.");
	return {
		gain: bounded(options.gain ?? DEFAULT_MASTER.gain, 0, 4, "Master gain"),
		dc: bounded(options.dc ?? DEFAULT_MASTER.dc, 0, 100, "Master DC cutoff"),
		limiter,
		ceiling: bounded(options.ceiling ?? 0, -24, 0, "Master ceiling"),
		...c && { compressor: {
			threshold: bounded(c.threshold ?? -3, -60, 0, "Compressor threshold"),
			ratio: bounded(c.ratio ?? 10, 1, 20, "Compressor ratio"),
			knee: bounded(c.knee ?? 10, 0, 40, "Compressor knee"),
			attack: bounded(c.attack ?? .005, 1e-4, 1, "Compressor attack"),
			release: bounded(c.release ?? .05, .001, 3, "Compressor release"),
			makeup: bounded(c.makeup ?? 0, -24, 24, "Compressor makeup")
		} }
	};
}
const THRESHOLD = /^(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i;
const USAGE = "Use song(options, { drums, bass, 0.5: { lead } }): the tracks are parts by name; a number groups the tracks that enter from that intensity.";
/**
* Named tracks in the order they play in: the ones written directly first, then the
* groups from the lowest intensity up, each in the order written.
*/
function songTracks(tracks, each) {
	if (each !== void 0 && typeof each !== "function") throw new Error("each must be a function, such as (track) => track.roomsize(3).");
	if (!plainObject(tracks)) throw new Error(USAGE);
	const out = [];
	const names = /* @__PURE__ */ new Set();
	const add = (name, part, intensity) => {
		if (!name.trim() || name.length > 60) throw new Error("Track names have 1 to 60 characters.");
		if (names.has(name)) throw new Error(`Track "${name}" appears more than once in song().`);
		if (!(part instanceof Part)) throw new Error(`Track "${name}" must be a part: note(…), sound(…), degree(…), chord(…) or stack(…).`);
		names.add(name);
		if (each) {
			part = each(part);
			if (!(part instanceof Part)) throw new Error("The function given as each must return the track.");
		}
		out.push({
			name,
			part,
			...intensity === void 0 ? {} : { intensity }
		});
	};
	const groups = [];
	const seen = /* @__PURE__ */ new Set();
	for (const [key, value] of Object.entries(tracks)) {
		if (!plainObject(value)) {
			add(key, value);
			continue;
		}
		const threshold = Number(key);
		if (!THRESHOLD.test(key) || !(threshold >= 0 && threshold <= 1)) throw new Error(`Intensity group "${key}" must be a number from 0 to 1.`);
		if (seen.has(threshold)) throw new Error(`Intensity ${threshold} is written more than once.`);
		seen.add(threshold);
		if (!Object.keys(value).length) throw new Error(`Intensity group ${threshold} needs at least one track.`);
		groups.push([threshold, value]);
	}
	groups.sort((a, b) => a[0] - b[0]);
	for (const [threshold, group] of groups) for (const [name, part] of Object.entries(group)) add(name, part, threshold);
	if (!out.length) throw new Error("A song needs at least one track.");
	return out;
}
/** Makes a song from its settings and its named tracks. */
function song(options, tracks) {
	const loaded = takeSamples();
	if (!plainObject(options ?? {})) throw new Error("song() options must be an object.");
	const o = options ?? {};
	for (const key of Object.keys(o)) if (!SONG_OPTIONS.includes(key)) throw new Error(key === "cpm" || key === "cps" ? `song() takes the tempo as bpm (beats per minute), not "${key}".` : `song() has no option "${key}". Its options are ${SONG_OPTIONS.join(", ")}.`);
	if (o.title !== void 0 && (typeof o.title !== "string" || o.title.length > 200)) throw new Error("A song title is text of at most 200 characters.");
	return {
		tracks: songTracks(tracks, o.each),
		bpm: bounded(o.bpm ?? 120, 20, 999, "bpm"),
		bars: bounded(o.bars ?? 8, .0625, 1024, "bars"),
		title: o.title ?? "",
		seed: Math.trunc(bounded(o.seed ?? 1, 0, 2 ** 32 - 1, "seed")),
		tail: bounded(o.tail ?? 0, 0, 15, "tail"),
		loop: o.loop === void 0 ? true : Boolean(o.loop),
		...o.master === void 0 ? {} : { master: masterSettings(o.master) },
		samples: loaded.samples,
		...o.polyphony === void 0 ? {} : { maxPolyphony: Math.round(bounded(o.polyphony, 1, 256, "polyphony")) },
		warnings: loaded.warnings
	};
}
// src/core/language.ts
var language_exports = /* @__PURE__ */ __exportAll({
	cat: () => cat,
	chord: () => chord,
	curve: () => curve,
	degree: () => degree,
	euclid: () => euclid,
	note: () => note,
	perlin: () => perlin,
	rand: () => rand,
	rest: () => rest,
	samples: () => samples,
	saw: () => saw,
	seq: () => seq,
	sine: () => sine,
	song: () => song,
	sound: () => sound,
	square: () => square,
	stack: () => stack,
	tri: () => tri,
	weight: () => weight
});
function stack(...items) {
	return items.some((item) => item instanceof Part) ? layer(...items) : chordOf(...items);
}
// src/core/javascript-parser.js
/**
The default maximum length of a `TreeBuffer` node.
*/
const DefaultBufferLength = 1024;
let nextPropID = 0;
var Range = class {
	constructor(from, to) {
		this.from = from;
		this.to = to;
	}
};
/**
Each [node type](#common.NodeType) or [individual tree](#common.Tree)
can have metadata associated with it in props. Instances of this
class represent prop names.
*/
var NodeProp = class {
	/**
	Create a new node prop type.
	*/
	constructor(config = {}) {
		this.id = nextPropID++;
		this.perNode = !!config.perNode;
		this.deserialize = config.deserialize || (() => {
			throw new Error("This node type doesn't define a deserialize function");
		});
		this.combine = config.combine || null;
	}
	/**
	This is meant to be used with
	[`NodeSet.extend`](#common.NodeSet.extend) or
	[`LRParser.configure`](#lr.ParserConfig.props) to compute
	prop values for each node type in the set. Takes a [match
	object](#common.NodeType^match) or function that returns undefined
	if the node type doesn't get this prop, and the prop's value if
	it does.
	*/
	add(match) {
		if (this.perNode) throw new RangeError("Can't add per-node props to node types");
		if (typeof match != "function") match = NodeType.match(match);
		return (type) => {
			let result = match(type);
			return result === void 0 ? null : [this, result];
		};
	}
};
/**
Prop that is used to describe matching delimiters. For opening
delimiters, this holds an array of node names (written as a
space-separated string when declaring this prop in a grammar)
for the node types of closing delimiters that match it.
*/
NodeProp.closedBy = new NodeProp({ deserialize: (str) => str.split(" ") });
/**
The inverse of [`closedBy`](#common.NodeProp^closedBy). This is
attached to closing delimiters, holding an array of node names
of types of matching opening delimiters.
*/
NodeProp.openedBy = new NodeProp({ deserialize: (str) => str.split(" ") });
/**
Used to assign node types to groups (for example, all node
types that represent an expression could be tagged with an
`"Expression"` group).
*/
NodeProp.group = new NodeProp({ deserialize: (str) => str.split(" ") });
/**
Attached to nodes to indicate these should be
[displayed](https://codemirror.net/docs/ref/#language.syntaxTree)
in a bidirectional text isolate, so that direction-neutral
characters on their sides don't incorrectly get associated with
surrounding text. You'll generally want to set this for nodes
that contain arbitrary text, like strings and comments, and for
nodes that appear _inside_ arbitrary text, like HTML tags. When
not given a value, in a grammar declaration, defaults to
`"auto"`.
*/
NodeProp.isolate = new NodeProp({ deserialize: (value) => {
	if (value && value != "rtl" && value != "ltr" && value != "auto") throw new RangeError("Invalid value for isolate: " + value);
	return value || "auto";
} });
/**
The hash of the [context](#lr.ContextTracker.constructor)
that the node was parsed in, if any. Used to limit reuse of
contextual nodes.
*/
NodeProp.contextHash = new NodeProp({ perNode: true });
/**
The distance beyond the end of the node that the tokenizer
looked ahead for any of the tokens inside the node. (The LR
parser only stores this when it is larger than 25, for
efficiency reasons.)
*/
NodeProp.lookAhead = new NodeProp({ perNode: true });
/**
This per-node prop is used to replace a given node, or part of a
node, with another tree. This is useful to include trees from
different languages in mixed-language parsers.
*/
NodeProp.mounted = new NodeProp({ perNode: true });
/**
A mounted tree, which can be [stored](#common.NodeProp^mounted) on
a tree node to indicate that parts of its content are
represented by another tree.
*/
var MountedTree = class {
	constructor(tree, overlay, parser, bracketed = false) {
		this.tree = tree;
		this.overlay = overlay;
		this.parser = parser;
		this.bracketed = bracketed;
	}
	/**
	@internal
	*/
	static get(tree) {
		return tree && tree.props && tree.props[NodeProp.mounted.id];
	}
};
const noProps = Object.create(null);
/**
Each node in a syntax tree has a node type associated with it.
*/
var NodeType = class NodeType {
	/**
	@internal
	*/
	constructor(name, props, id, flags = 0) {
		this.name = name;
		this.props = props;
		this.id = id;
		this.flags = flags;
	}
	/**
	Define a node type.
	*/
	static define(spec) {
		let props = spec.props && spec.props.length ? Object.create(null) : noProps;
		let flags = (spec.top ? 1 : 0) | (spec.skipped ? 2 : 0) | (spec.error ? 4 : 0) | (spec.name == null ? 8 : 0);
		let type = new NodeType(spec.name || "", props, spec.id, flags);
		if (spec.props) for (let src of spec.props) {
			if (!Array.isArray(src)) src = src(type);
			if (src) {
				if (src[0].perNode) throw new RangeError("Can't store a per-node prop on a node type");
				props[src[0].id] = src[1];
			}
		}
		return type;
	}
	/**
	Retrieves a node prop for this type. Will return `undefined` if
	the prop isn't present on this node.
	*/
	prop(prop) {
		return this.props[prop.id];
	}
	/**
	True when this is the top node of a grammar.
	*/
	get isTop() {
		return (this.flags & 1) > 0;
	}
	/**
	True when this node is produced by a skip rule.
	*/
	get isSkipped() {
		return (this.flags & 2) > 0;
	}
	/**
	Indicates whether this is an error node.
	*/
	get isError() {
		return (this.flags & 4) > 0;
	}
	/**
	When true, this node type doesn't correspond to a user-declared
	named node, for example because it is used to cache repetition.
	*/
	get isAnonymous() {
		return (this.flags & 8) > 0;
	}
	/**
	Returns true when this node's name or one of its
	[groups](#common.NodeProp^group) matches the given string.
	*/
	is(name) {
		if (typeof name == "string") {
			if (this.name == name) return true;
			let group = this.prop(NodeProp.group);
			return group ? group.indexOf(name) > -1 : false;
		}
		return this.id == name;
	}
	/**
	Create a function from node types to arbitrary values by
	specifying an object whose property names are node or
	[group](#common.NodeProp^group) names. Often useful with
	[`NodeProp.add`](#common.NodeProp.add). You can put multiple
	names, separated by spaces, in a single property name to map
	multiple node names to a single value.
	*/
	static match(map) {
		let direct = Object.create(null);
		for (let prop in map) for (let name of prop.split(" ")) direct[name] = map[prop];
		return (node) => {
			for (let groups = node.prop(NodeProp.group), i = -1; i < (groups ? groups.length : 0); i++) {
				let found = direct[i < 0 ? node.name : groups[i]];
				if (found) return found;
			}
		};
	}
};
/**
An empty dummy node type to use when no actual type is available.
*/
NodeType.none = new NodeType("", Object.create(null), 0, 8);
/**
A node set holds a collection of node types. It is used to
compactly represent trees by storing their type ids, rather than a
full pointer to the type object, in a numeric array. Each parser
[has](#lr.LRParser.nodeSet) a node set, and [tree
buffers](#common.TreeBuffer) can only store collections of nodes
from the same set. A set can have a maximum of 2**16 (65536) node
types in it, so that the ids fit into 16-bit typed array slots.
*/
var NodeSet = class NodeSet {
	/**
	Create a set with the given types. The `id` property of each
	type should correspond to its position within the array.
	*/
	constructor(types) {
		this.types = types;
		for (let i = 0; i < types.length; i++) if (types[i].id != i) throw new RangeError("Node type ids should correspond to array positions when creating a node set");
	}
	/**
	Create a copy of this set with some node properties added. The
	arguments to this method can be created with
	[`NodeProp.add`](#common.NodeProp.add).
	*/
	extend(...props) {
		let newTypes = [];
		for (let type of this.types) {
			let newProps = null;
			for (let source of props) {
				let add = source(type);
				if (add) {
					if (!newProps) newProps = Object.assign({}, type.props);
					let value = add[1], prop = add[0];
					if (prop.combine && prop.id in newProps) value = prop.combine(newProps[prop.id], value);
					newProps[prop.id] = value;
				}
			}
			newTypes.push(newProps ? new NodeType(type.name, newProps, type.id, type.flags) : type);
		}
		return new NodeSet(newTypes);
	}
};
const CachedNode = /* @__PURE__ */ new WeakMap();
const CachedInnerNode = /* @__PURE__ */ new WeakMap();
/**
Options that control iteration. Can be combined with the `|`
operator to enable multiple ones.
*/
var IterMode;
(function(IterMode) {
	/**
	When enabled, iteration will only visit [`Tree`](#common.Tree)
	objects, not nodes packed into
	[`TreeBuffer`](#common.TreeBuffer)s.
	*/
	IterMode[IterMode["ExcludeBuffers"] = 1] = "ExcludeBuffers";
	/**
	Enable this to make iteration include anonymous nodes (such as
	the nodes that wrap repeated grammar constructs into a balanced
	tree).
	*/
	IterMode[IterMode["IncludeAnonymous"] = 2] = "IncludeAnonymous";
	/**
	By default, regular [mounted](#common.NodeProp^mounted) nodes
	replace their base node in iteration. Enable this to ignore them
	instead.
	*/
	IterMode[IterMode["IgnoreMounts"] = 4] = "IgnoreMounts";
	/**
	This option only applies in
	[`enter`](#common.SyntaxNode.enter)-style methods. It tells the
	library to not enter mounted overlays if one covers the given
	position.
	*/
	IterMode[IterMode["IgnoreOverlays"] = 8] = "IgnoreOverlays";
	/**
	When set, positions on the boundary of a mounted overlay tree
	that has its [`bracketed`](#common.NestedParse.bracketed) flag
	set will enter that tree regardless of side. Only supported in
	[`enter`](#common.SyntaxNode.enter), not in cursors.
	*/
	IterMode[IterMode["EnterBracketed"] = 16] = "EnterBracketed";
})(IterMode || (IterMode = {}));
/**
A piece of syntax tree. There are two ways to approach these
trees: the way they are actually stored in memory, and the
convenient way.

Syntax trees are stored as a tree of `Tree` and `TreeBuffer`
objects. By packing detail information into `TreeBuffer` leaf
nodes, the representation is made a lot more memory-efficient.

However, when you want to actually work with tree nodes, this
representation is very awkward, so most client code will want to
use the [`TreeCursor`](#common.TreeCursor) or
[`SyntaxNode`](#common.SyntaxNode) interface instead, which provides
a view on some part of this data structure, and can be used to
move around to adjacent nodes.
*/
var Tree = class Tree {
	/**
	Construct a new tree. See also [`Tree.build`](#common.Tree^build).
	*/
	constructor(type, children, positions, length, props) {
		this.type = type;
		this.children = children;
		this.positions = positions;
		this.length = length;
		/**
		@internal
		*/
		this.props = null;
		if (props && props.length) {
			this.props = Object.create(null);
			for (let [prop, value] of props) this.props[typeof prop == "number" ? prop : prop.id] = value;
		}
	}
	/**
	@internal
	*/
	toString() {
		let mounted = MountedTree.get(this);
		if (mounted && !mounted.overlay) return mounted.tree.toString();
		let children = "";
		for (let ch of this.children) {
			let str = ch.toString();
			if (str) {
				if (children) children += ",";
				children += str;
			}
		}
		return !this.type.name ? children : (/\W/.test(this.type.name) && !this.type.isError ? JSON.stringify(this.type.name) : this.type.name) + (children.length ? "(" + children + ")" : "");
	}
	/**
	Get a [tree cursor](#common.TreeCursor) positioned at the top of
	the tree. Mode can be used to [control](#common.IterMode) which
	nodes the cursor visits.
	*/
	cursor(mode = 0) {
		return new TreeCursor(this.topNode, mode);
	}
	/**
	Get a [tree cursor](#common.TreeCursor) pointing into this tree
	at the given position and side (see
	[`moveTo`](#common.TreeCursor.moveTo).
	*/
	cursorAt(pos, side = 0, mode = 0) {
		let cursor = new TreeCursor(CachedNode.get(this) || this.topNode);
		cursor.moveTo(pos, side);
		CachedNode.set(this, cursor._tree);
		return cursor;
	}
	/**
	Get a [syntax node](#common.SyntaxNode) object for the top of the
	tree.
	*/
	get topNode() {
		return new TreeNode(this, 0, 0, null);
	}
	/**
	Get the [syntax node](#common.SyntaxNode) at the given position.
	If `side` is -1, this will move into nodes that end at the
	position. If 1, it'll move into nodes that start at the
	position. With 0, it'll only enter nodes that cover the position
	from both sides.
	
	Note that this will not enter
	[overlays](#common.MountedTree.overlay), and you often want
	[`resolveInner`](#common.Tree.resolveInner) instead.
	*/
	resolve(pos, side = 0) {
		let node = resolveNode(CachedNode.get(this) || this.topNode, pos, side, false);
		CachedNode.set(this, node);
		return node;
	}
	/**
	Like [`resolve`](#common.Tree.resolve), but will enter
	[overlaid](#common.MountedTree.overlay) nodes, producing a syntax node
	pointing into the innermost overlaid tree at the given position
	(with parent links going through all parent structure, including
	the host trees).
	*/
	resolveInner(pos, side = 0) {
		let node = resolveNode(CachedInnerNode.get(this) || this.topNode, pos, side, true);
		CachedInnerNode.set(this, node);
		return node;
	}
	/**
	In some situations, it can be useful to iterate through all
	nodes around a position, including those in overlays that don't
	directly cover the position. This method gives you an iterator
	that will produce all nodes, from small to big, around the given
	position.
	*/
	resolveStack(pos, side = 0) {
		return stackIterator(this, pos, side);
	}
	/**
	Iterate over the tree and its children, calling `enter` for any
	node that touches the `from`/`to` region (if given) before
	running over such a node's children, and `leave` (if given) when
	leaving the node. When `enter` returns `false`, that node will
	not have its children iterated over (or `leave` called).
	*/
	iterate(spec) {
		let { enter, leave, from = 0, to = this.length } = spec;
		let mode = spec.mode || 0, anon = (mode & IterMode.IncludeAnonymous) > 0;
		for (let c = this.cursor(mode | IterMode.IncludeAnonymous);;) {
			let entered = false;
			if (c.from <= to && c.to >= from && (!anon && c.type.isAnonymous || enter(c) !== false)) {
				if (c.firstChild()) continue;
				entered = true;
			}
			for (;;) {
				if (entered && leave && (anon || !c.type.isAnonymous)) leave(c);
				if (c.nextSibling()) break;
				if (!c.parent()) return;
				entered = true;
			}
		}
	}
	/**
	Get the value of the given [node prop](#common.NodeProp) for this
	node. Works with both per-node and per-type props.
	*/
	prop(prop) {
		return !prop.perNode ? this.type.prop(prop) : this.props ? this.props[prop.id] : void 0;
	}
	/**
	Returns the node's [per-node props](#common.NodeProp.perNode) in a
	format that can be passed to the [`Tree`](#common.Tree)
	constructor.
	*/
	get propValues() {
		let result = [];
		if (this.props) for (let id in this.props) result.push([+id, this.props[id]]);
		return result;
	}
	/**
	Balance the direct children of this tree, producing a copy of
	which may have children grouped into subtrees with type
	[`NodeType.none`](#common.NodeType^none).
	*/
	balance(config = {}) {
		return this.children.length <= 8 ? this : balanceRange(NodeType.none, this.children, this.positions, 0, this.children.length, 0, this.length, (children, positions, length) => new Tree(this.type, children, positions, length, this.propValues), config.makeTree || ((children, positions, length) => new Tree(NodeType.none, children, positions, length)));
	}
	/**
	Build a tree from a postfix-ordered buffer of node information,
	or a cursor over such a buffer.
	*/
	static build(data) {
		return buildTree(data);
	}
};
/**
The empty tree
*/
Tree.empty = new Tree(NodeType.none, [], [], 0);
var FlatBufferCursor = class FlatBufferCursor {
	constructor(buffer, index) {
		this.buffer = buffer;
		this.index = index;
	}
	get id() {
		return this.buffer[this.index - 4];
	}
	get start() {
		return this.buffer[this.index - 3];
	}
	get end() {
		return this.buffer[this.index - 2];
	}
	get size() {
		return this.buffer[this.index - 1];
	}
	get pos() {
		return this.index;
	}
	next() {
		this.index -= 4;
	}
	fork() {
		return new FlatBufferCursor(this.buffer, this.index);
	}
};
/**
Tree buffers contain (type, start, end, endIndex) quads for each
node. In such a buffer, nodes are stored in prefix order (parents
before children, with the endIndex of the parent indicating which
children belong to it).
*/
var TreeBuffer = class TreeBuffer {
	/**
	Create a tree buffer.
	*/
	constructor(buffer, length, set) {
		this.buffer = buffer;
		this.length = length;
		this.set = set;
	}
	/**
	@internal
	*/
	get type() {
		return NodeType.none;
	}
	/**
	@internal
	*/
	toString() {
		let result = [];
		for (let index = 0; index < this.buffer.length;) {
			result.push(this.childString(index));
			index = this.buffer[index + 3];
		}
		return result.join(",");
	}
	/**
	@internal
	*/
	childString(index) {
		let id = this.buffer[index], endIndex = this.buffer[index + 3];
		let type = this.set.types[id], result = type.name;
		if (/\W/.test(result) && !type.isError) result = JSON.stringify(result);
		index += 4;
		if (endIndex == index) return result;
		let children = [];
		while (index < endIndex) {
			children.push(this.childString(index));
			index = this.buffer[index + 3];
		}
		return result + "(" + children.join(",") + ")";
	}
	/**
	@internal
	*/
	findChild(startIndex, endIndex, dir, pos, side) {
		let { buffer } = this, pick = -1;
		for (let i = startIndex; i != endIndex; i = buffer[i + 3]) if (checkSide(side, pos, buffer[i + 1], buffer[i + 2])) {
			pick = i;
			if (dir > 0) break;
		}
		return pick;
	}
	/**
	@internal
	*/
	slice(startI, endI, from) {
		let b = this.buffer;
		let copy = new Uint16Array(endI - startI), len = 0;
		for (let i = startI, j = 0; i < endI;) {
			copy[j++] = b[i++];
			copy[j++] = b[i++] - from;
			let to = copy[j++] = b[i++] - from;
			copy[j++] = b[i++] - startI;
			len = Math.max(len, to);
		}
		return new TreeBuffer(copy, len, this.set);
	}
};
function checkSide(side, pos, from, to) {
	switch (side) {
		case -2: return from < pos;
		case -1: return to >= pos && from < pos;
		case 0: return from < pos && to > pos;
		case 1: return from <= pos && to > pos;
		case 2: return to > pos;
		case 4: return true;
	}
}
function resolveNode(node, pos, side, overlays) {
	var _a;
	while (node.from == node.to || (side < 1 ? node.from >= pos : node.from > pos) || (side > -1 ? node.to <= pos : node.to < pos)) {
		let parent = !overlays && node instanceof TreeNode && node.index < 0 ? null : node.parent;
		if (!parent) return node;
		node = parent;
	}
	let mode = overlays ? 0 : IterMode.IgnoreOverlays;
	if (overlays) {
		for (let scan = node, parent = scan.parent; parent; scan = parent, parent = scan.parent) if (scan instanceof TreeNode && scan.index < 0 && ((_a = parent.enter(pos, side, mode)) === null || _a === void 0 ? void 0 : _a.from) != scan.from) node = parent;
	}
	for (;;) {
		let inner = node.enter(pos, side, mode);
		if (!inner) return node;
		node = inner;
	}
}
var BaseNode = class {
	cursor(mode = 0) {
		return new TreeCursor(this, mode);
	}
	getChild(type, before = null, after = null) {
		let r = getChildren(this, type, before, after);
		return r.length ? r[0] : null;
	}
	getChildren(type, before = null, after = null) {
		return getChildren(this, type, before, after);
	}
	resolve(pos, side = 0) {
		return resolveNode(this, pos, side, false);
	}
	resolveInner(pos, side = 0) {
		return resolveNode(this, pos, side, true);
	}
	matchContext(context) {
		return matchNodeContext(this.parent, context);
	}
	enterUnfinishedNodesBefore(pos) {
		let scan = this.childBefore(pos), node = this;
		while (scan) {
			let last = scan.lastChild;
			if (!last || last.to != scan.to) break;
			if (last.type.isError && last.from == last.to) {
				node = scan;
				scan = last.prevSibling;
			} else scan = last;
		}
		return node;
	}
	get node() {
		return this;
	}
	get next() {
		return this.parent;
	}
};
var TreeNode = class TreeNode extends BaseNode {
	constructor(_tree, from, index, _parent) {
		super();
		this._tree = _tree;
		this.from = from;
		this.index = index;
		this._parent = _parent;
	}
	get type() {
		return this._tree.type;
	}
	get name() {
		return this._tree.type.name;
	}
	get to() {
		return this.from + this._tree.length;
	}
	nextChild(i, dir, pos, side, mode = 0) {
		for (let parent = this;;) {
			for (let { children, positions } = parent._tree, e = dir > 0 ? children.length : -1; i != e; i += dir) {
				let next = children[i], start = positions[i] + parent.from, mounted;
				if (!(mode & IterMode.EnterBracketed && next instanceof Tree && (mounted = MountedTree.get(next)) && !mounted.overlay && mounted.bracketed && pos >= start && pos <= start + next.length) && !checkSide(side, pos, start, start + next.length)) continue;
				if (next instanceof TreeBuffer) {
					if (mode & IterMode.ExcludeBuffers) continue;
					let index = next.findChild(0, next.buffer.length, dir, pos - start, side);
					if (index > -1) return new BufferNode(new BufferContext(parent, next, i, start), null, index);
				} else if (mode & IterMode.IncludeAnonymous || !next.type.isAnonymous || hasChild(next)) {
					let mounted;
					if (!(mode & IterMode.IgnoreMounts) && (mounted = MountedTree.get(next)) && !mounted.overlay) return new TreeNode(mounted.tree, start, i, parent);
					let inner = new TreeNode(next, start, i, parent);
					return mode & IterMode.IncludeAnonymous || !inner.type.isAnonymous ? inner : inner.nextChild(dir < 0 ? next.children.length - 1 : 0, dir, pos, side, mode);
				}
			}
			if (mode & IterMode.IncludeAnonymous || !parent.type.isAnonymous) return null;
			if (parent.index >= 0) i = parent.index + dir;
			else i = dir < 0 ? -1 : parent._parent._tree.children.length;
			parent = parent._parent;
			if (!parent) return null;
		}
	}
	get firstChild() {
		return this.nextChild(0, 1, 0, 4);
	}
	get lastChild() {
		return this.nextChild(this._tree.children.length - 1, -1, 0, 4);
	}
	childAfter(pos) {
		return this.nextChild(0, 1, pos, 2);
	}
	childBefore(pos) {
		return this.nextChild(this._tree.children.length - 1, -1, pos, -2);
	}
	prop(prop) {
		return this._tree.prop(prop);
	}
	enter(pos, side, mode = 0) {
		let mounted;
		if (!(mode & IterMode.IgnoreOverlays) && (mounted = MountedTree.get(this._tree)) && mounted.overlay) {
			let rPos = pos - this.from, enterBracketed = mode & IterMode.EnterBracketed && mounted.bracketed;
			for (let { from, to } of mounted.overlay) if ((side > 0 || enterBracketed ? from <= rPos : from < rPos) && (side < 0 || enterBracketed ? to >= rPos : to > rPos)) return new TreeNode(mounted.tree, mounted.overlay[0].from + this.from, -1, this);
		}
		return this.nextChild(0, 1, pos, side, mode);
	}
	nextSignificantParent() {
		let val = this;
		while (val.type.isAnonymous && val._parent) val = val._parent;
		return val;
	}
	get parent() {
		return this._parent ? this._parent.nextSignificantParent() : null;
	}
	get nextSibling() {
		return this._parent && this.index >= 0 ? this._parent.nextChild(this.index + 1, 1, 0, 4) : null;
	}
	get prevSibling() {
		return this._parent && this.index >= 0 ? this._parent.nextChild(this.index - 1, -1, 0, 4) : null;
	}
	get tree() {
		return this._tree;
	}
	toTree() {
		return this._tree;
	}
	/**
	@internal
	*/
	toString() {
		return this._tree.toString();
	}
};
function getChildren(node, type, before, after) {
	let cur = node.cursor(), result = [];
	if (!cur.firstChild()) return result;
	if (before != null) for (let found = false; !found;) {
		found = cur.type.is(before);
		if (!cur.nextSibling()) return result;
	}
	for (;;) {
		if (after != null && cur.type.is(after)) return result;
		if (cur.type.is(type)) result.push(cur.node);
		if (!cur.nextSibling()) return after == null ? result : [];
	}
}
function matchNodeContext(node, context, i = context.length - 1) {
	for (let p = node; i >= 0; p = p.parent) {
		if (!p) return false;
		if (!p.type.isAnonymous) {
			if (context[i] && context[i] != p.name) return false;
			i--;
		}
	}
	return true;
}
var BufferContext = class {
	constructor(parent, buffer, index, start) {
		this.parent = parent;
		this.buffer = buffer;
		this.index = index;
		this.start = start;
	}
};
var BufferNode = class BufferNode extends BaseNode {
	get name() {
		return this.type.name;
	}
	get from() {
		return this.context.start + this.context.buffer.buffer[this.index + 1];
	}
	get to() {
		return this.context.start + this.context.buffer.buffer[this.index + 2];
	}
	constructor(context, _parent, index) {
		super();
		this.context = context;
		this._parent = _parent;
		this.index = index;
		this.type = context.buffer.set.types[context.buffer.buffer[index]];
	}
	child(dir, pos, side) {
		let { buffer } = this.context;
		let index = buffer.findChild(this.index + 4, buffer.buffer[this.index + 3], dir, pos - this.context.start, side);
		return index < 0 ? null : new BufferNode(this.context, this, index);
	}
	get firstChild() {
		return this.child(1, 0, 4);
	}
	get lastChild() {
		return this.child(-1, 0, 4);
	}
	childAfter(pos) {
		return this.child(1, pos, 2);
	}
	childBefore(pos) {
		return this.child(-1, pos, -2);
	}
	prop(prop) {
		return this.type.prop(prop);
	}
	enter(pos, side, mode = 0) {
		if (mode & IterMode.ExcludeBuffers) return null;
		let { buffer } = this.context;
		let index = buffer.findChild(this.index + 4, buffer.buffer[this.index + 3], side > 0 ? 1 : -1, pos - this.context.start, side);
		return index < 0 ? null : new BufferNode(this.context, this, index);
	}
	get parent() {
		return this._parent || this.context.parent.nextSignificantParent();
	}
	externalSibling(dir) {
		return this._parent ? null : this.context.parent.nextChild(this.context.index + dir, dir, 0, 4);
	}
	get nextSibling() {
		let { buffer } = this.context;
		let after = buffer.buffer[this.index + 3];
		if (after < (this._parent ? buffer.buffer[this._parent.index + 3] : buffer.buffer.length)) return new BufferNode(this.context, this._parent, after);
		return this.externalSibling(1);
	}
	get prevSibling() {
		let { buffer } = this.context;
		let parentStart = this._parent ? this._parent.index + 4 : 0;
		if (this.index == parentStart) return this.externalSibling(-1);
		return new BufferNode(this.context, this._parent, buffer.findChild(parentStart, this.index, -1, 0, 4));
	}
	get tree() {
		return null;
	}
	toTree() {
		let children = [], positions = [];
		let { buffer } = this.context;
		let startI = this.index + 4, endI = buffer.buffer[this.index + 3];
		if (endI > startI) {
			let from = buffer.buffer[this.index + 1];
			children.push(buffer.slice(startI, endI, from));
			positions.push(0);
		}
		return new Tree(this.type, children, positions, this.to - this.from);
	}
	/**
	@internal
	*/
	toString() {
		return this.context.buffer.childString(this.index);
	}
};
function iterStack(heads) {
	if (!heads.length) return null;
	let pick = 0, picked = heads[0];
	for (let i = 1; i < heads.length; i++) {
		let node = heads[i];
		if (node.from > picked.from || node.to < picked.to) {
			picked = node;
			pick = i;
		}
	}
	let next = picked instanceof TreeNode && picked.index < 0 ? null : picked.parent;
	let newHeads = heads.slice();
	if (next) newHeads[pick] = next;
	else newHeads.splice(pick, 1);
	return new StackIterator(newHeads, picked);
}
var StackIterator = class {
	constructor(heads, node) {
		this.heads = heads;
		this.node = node;
	}
	get next() {
		return iterStack(this.heads);
	}
};
function stackIterator(tree, pos, side) {
	let inner = tree.resolveInner(pos, side), layers = null;
	for (let scan = inner instanceof TreeNode ? inner : inner.context.parent; scan; scan = scan.parent) if (scan.index < 0) {
		let parent = scan.parent;
		(layers || (layers = [inner])).push(parent.resolve(pos, side));
		scan = parent;
	} else {
		let mount = MountedTree.get(scan.tree);
		if (mount && mount.overlay && mount.overlay[0].from <= pos && mount.overlay[mount.overlay.length - 1].to >= pos) {
			let root = new TreeNode(mount.tree, mount.overlay[0].from + scan.from, -1, scan);
			(layers || (layers = [inner])).push(resolveNode(root, pos, side, false));
		}
	}
	return layers ? iterStack(layers) : inner;
}
/**
A tree cursor object focuses on a given node in a syntax tree, and
allows you to move to adjacent nodes.
*/
var TreeCursor = class {
	/**
	Shorthand for `.type.name`.
	*/
	get name() {
		return this.type.name;
	}
	/**
	@internal
	*/
	constructor(node, mode = 0) {
		/**
		@internal
		*/
		this.buffer = null;
		this.stack = [];
		/**
		@internal
		*/
		this.index = 0;
		this.bufferNode = null;
		this.mode = mode & ~IterMode.EnterBracketed;
		if (node instanceof TreeNode) this.yieldNode(node);
		else {
			this._tree = node.context.parent;
			this.buffer = node.context;
			for (let n = node._parent; n; n = n._parent) this.stack.unshift(n.index);
			this.bufferNode = node;
			this.yieldBuf(node.index);
		}
	}
	yieldNode(node) {
		if (!node) return false;
		this._tree = node;
		this.type = node.type;
		this.from = node.from;
		this.to = node.to;
		return true;
	}
	yieldBuf(index, type) {
		this.index = index;
		let { start, buffer } = this.buffer;
		this.type = type || buffer.set.types[buffer.buffer[index]];
		this.from = start + buffer.buffer[index + 1];
		this.to = start + buffer.buffer[index + 2];
		return true;
	}
	/**
	@internal
	*/
	yield(node) {
		if (!node) return false;
		if (node instanceof TreeNode) {
			this.buffer = null;
			return this.yieldNode(node);
		}
		this.buffer = node.context;
		return this.yieldBuf(node.index, node.type);
	}
	/**
	@internal
	*/
	toString() {
		return this.buffer ? this.buffer.buffer.childString(this.index) : this._tree.toString();
	}
	/**
	@internal
	*/
	enterChild(dir, pos, side) {
		if (!this.buffer) return this.yield(this._tree.nextChild(dir < 0 ? this._tree._tree.children.length - 1 : 0, dir, pos, side, this.mode));
		let { buffer } = this.buffer;
		let index = buffer.findChild(this.index + 4, buffer.buffer[this.index + 3], dir, pos - this.buffer.start, side);
		if (index < 0) return false;
		this.stack.push(this.index);
		return this.yieldBuf(index);
	}
	/**
	Move the cursor to this node's first child. When this returns
	false, the node has no child, and the cursor has not been moved.
	*/
	firstChild() {
		return this.enterChild(1, 0, 4);
	}
	/**
	Move the cursor to this node's last child.
	*/
	lastChild() {
		return this.enterChild(-1, 0, 4);
	}
	/**
	Move the cursor to the first child that ends after `pos`.
	*/
	childAfter(pos) {
		return this.enterChild(1, pos, 2);
	}
	/**
	Move to the last child that starts before `pos`.
	*/
	childBefore(pos) {
		return this.enterChild(-1, pos, -2);
	}
	/**
	Move the cursor to the child around `pos`. If side is -1 the
	child may end at that position, when 1 it may start there. This
	will also enter [overlaid](#common.MountedTree.overlay)
	[mounted](#common.NodeProp^mounted) trees unless `overlays` is
	set to false.
	*/
	enter(pos, side, mode = this.mode) {
		if (!this.buffer) return this.yield(this._tree.enter(pos, side, mode));
		return mode & IterMode.ExcludeBuffers ? false : this.enterChild(1, pos, side);
	}
	/**
	Move to the node's parent node, if this isn't the top node.
	*/
	parent() {
		if (!this.buffer) return this.yieldNode(this.mode & IterMode.IncludeAnonymous ? this._tree._parent : this._tree.parent);
		if (this.stack.length) return this.yieldBuf(this.stack.pop());
		let parent = this.mode & IterMode.IncludeAnonymous ? this.buffer.parent : this.buffer.parent.nextSignificantParent();
		this.buffer = null;
		return this.yieldNode(parent);
	}
	/**
	@internal
	*/
	sibling(dir) {
		if (!this.buffer) return !this._tree._parent ? false : this.yield(this._tree.index < 0 ? null : this._tree._parent.nextChild(this._tree.index + dir, dir, 0, 4, this.mode));
		let { buffer } = this.buffer, d = this.stack.length - 1;
		if (dir < 0) {
			let parentStart = d < 0 ? 0 : this.stack[d] + 4;
			if (this.index != parentStart) return this.yieldBuf(buffer.findChild(parentStart, this.index, -1, 0, 4));
		} else {
			let after = buffer.buffer[this.index + 3];
			if (after < (d < 0 ? buffer.buffer.length : buffer.buffer[this.stack[d] + 3])) return this.yieldBuf(after);
		}
		return d < 0 ? this.yield(this.buffer.parent.nextChild(this.buffer.index + dir, dir, 0, 4, this.mode)) : false;
	}
	/**
	Move to this node's next sibling, if any.
	*/
	nextSibling() {
		return this.sibling(1);
	}
	/**
	Move to this node's previous sibling, if any.
	*/
	prevSibling() {
		return this.sibling(-1);
	}
	atLastNode(dir) {
		let index, parent, { buffer } = this;
		if (buffer) {
			if (dir > 0) {
				if (this.index < buffer.buffer.buffer.length) return false;
			} else for (let i = 0; i < this.index; i++) if (buffer.buffer.buffer[i + 3] < this.index) return false;
			({index, parent} = buffer);
		} else ({index, _parent: parent} = this._tree);
		for (; parent; {index, _parent: parent} = parent) if (index > -1) for (let i = index + dir, e = dir < 0 ? -1 : parent._tree.children.length; i != e; i += dir) {
			let child = parent._tree.children[i];
			if (this.mode & IterMode.IncludeAnonymous || child instanceof TreeBuffer || !child.type.isAnonymous || hasChild(child)) return false;
		}
		return true;
	}
	move(dir, enter) {
		if (enter && this.enterChild(dir, 0, 4)) return true;
		for (;;) {
			if (this.sibling(dir)) return true;
			if (this.atLastNode(dir) || !this.parent()) return false;
		}
	}
	/**
	Move to the next node in a
	[pre-order](https://en.wikipedia.org/wiki/Tree_traversal#Pre-order,_NLR)
	traversal, going from a node to its first child or, if the
	current node is empty or `enter` is false, its next sibling or
	the next sibling of the first parent node that has one.
	*/
	next(enter = true) {
		return this.move(1, enter);
	}
	/**
	Move to the next node in a last-to-first pre-order traversal. A
	node is followed by its last child or, if it has none, its
	previous sibling or the previous sibling of the first parent
	node that has one.
	*/
	prev(enter = true) {
		return this.move(-1, enter);
	}
	/**
	Move the cursor to the innermost node that covers `pos`. If
	`side` is -1, it will enter nodes that end at `pos`. If it is 1,
	it will enter nodes that start at `pos`.
	*/
	moveTo(pos, side = 0) {
		while (this.from == this.to || (side < 1 ? this.from >= pos : this.from > pos) || (side > -1 ? this.to <= pos : this.to < pos)) if (!this.parent()) break;
		while (this.enterChild(1, pos, side));
		return this;
	}
	/**
	Get a [syntax node](#common.SyntaxNode) at the cursor's current
	position.
	*/
	get node() {
		if (!this.buffer) return this._tree;
		let cache = this.bufferNode, result = null, depth = 0;
		if (cache && cache.context == this.buffer) scan: for (let index = this.index, d = this.stack.length; d >= 0;) {
			for (let c = cache; c; c = c._parent) if (c.index == index) {
				if (index == this.index) return c;
				result = c;
				depth = d + 1;
				break scan;
			}
			index = this.stack[--d];
		}
		for (let i = depth; i < this.stack.length; i++) result = new BufferNode(this.buffer, result, this.stack[i]);
		return this.bufferNode = new BufferNode(this.buffer, result, this.index);
	}
	/**
	Get the [tree](#common.Tree) that represents the current node, if
	any. Will return null when the node is in a [tree
	buffer](#common.TreeBuffer).
	*/
	get tree() {
		return this.buffer ? null : this._tree._tree;
	}
	/**
	Iterate over the current node and all its descendants, calling
	`enter` when entering a node and `leave`, if given, when leaving
	one. When `enter` returns `false`, any children of that node are
	skipped, and `leave` isn't called for it.
	*/
	iterate(enter, leave) {
		for (let depth = 0;;) {
			let mustLeave = false;
			if (this.type.isAnonymous || enter(this) !== false) {
				if (this.firstChild()) {
					depth++;
					continue;
				}
				if (!this.type.isAnonymous) mustLeave = true;
			}
			for (;;) {
				if (mustLeave && leave) leave(this);
				mustLeave = this.type.isAnonymous;
				if (!depth) return;
				if (this.nextSibling()) break;
				this.parent();
				depth--;
				mustLeave = true;
			}
		}
	}
	/**
	Test whether the current node matches a given context—a sequence
	of direct parent node names. Empty strings in the context array
	are treated as wildcards.
	*/
	matchContext(context) {
		if (!this.buffer) return matchNodeContext(this.node.parent, context);
		let { buffer } = this.buffer, { types } = buffer.set;
		for (let i = context.length - 1, d = this.stack.length - 1; i >= 0; d--) {
			if (d < 0) return matchNodeContext(this._tree, context, i);
			let type = types[buffer.buffer[this.stack[d]]];
			if (!type.isAnonymous) {
				if (context[i] && context[i] != type.name) return false;
				i--;
			}
		}
		return true;
	}
};
function hasChild(tree) {
	return tree.children.some((ch) => ch instanceof TreeBuffer || !ch.type.isAnonymous || hasChild(ch));
}
function buildTree(data) {
	var _a;
	let { buffer, nodeSet, maxBufferLength = DefaultBufferLength, reused = [], minRepeatType = nodeSet.types.length } = data;
	let cursor = Array.isArray(buffer) ? new FlatBufferCursor(buffer, buffer.length) : buffer;
	let types = nodeSet.types;
	let contextHash = 0, lookAhead = 0;
	function takeNode(parentStart, minPos, children, positions, inRepeat, depth) {
		let { id, start, end, size } = cursor;
		let lookAheadAtStart = lookAhead, contextAtStart = contextHash;
		if (size < 0) {
			cursor.next();
			if (size == -1) {
				let node = reused[id];
				children.push(node);
				positions.push(start - parentStart);
				return;
			} else if (size == -3) {
				contextHash = id;
				return;
			} else if (size == -4) {
				lookAhead = id;
				return;
			} else throw new RangeError(`Unrecognized record size: ${size}`);
		}
		let type = types[id], node, buffer;
		let startPos = start - parentStart;
		if (end - start <= maxBufferLength && (buffer = findBufferSize(cursor.pos - minPos, inRepeat))) {
			let data = new Uint16Array(buffer.size - buffer.skip);
			let endPos = cursor.pos - buffer.size, index = data.length;
			while (cursor.pos > endPos) index = copyToBuffer(buffer.start, data, index);
			node = new TreeBuffer(data, end - buffer.start, nodeSet);
			startPos = buffer.start - parentStart;
		} else {
			let endPos = cursor.pos - size;
			cursor.next();
			let localChildren = [], localPositions = [];
			let localInRepeat = id >= minRepeatType ? id : -1;
			let lastGroup = 0, lastEnd = end, groupLookAhead = lookAheadAtStart;
			while (cursor.pos > endPos) if (localInRepeat >= 0 && cursor.id == localInRepeat && cursor.size >= 0) {
				if (cursor.end <= lastEnd - maxBufferLength) {
					makeRepeatLeaf(localChildren, localPositions, start, lastGroup, cursor.end, lastEnd, localInRepeat, groupLookAhead, contextAtStart);
					lastGroup = localChildren.length;
					lastEnd = cursor.end;
					groupLookAhead = lookAhead;
				}
				cursor.next();
			} else if (depth > 2500) takeFlatNode(start, endPos, localChildren, localPositions);
			else takeNode(start, endPos, localChildren, localPositions, localInRepeat, depth + 1);
			if (localInRepeat >= 0 && lastGroup > 0 && lastGroup < localChildren.length) makeRepeatLeaf(localChildren, localPositions, start, lastGroup, start, lastEnd, localInRepeat, groupLookAhead, contextAtStart);
			localChildren.reverse();
			localPositions.reverse();
			if (localInRepeat > -1 && lastGroup > 0) {
				let make = makeBalanced(type, contextAtStart);
				node = balanceRange(type, localChildren, localPositions, 0, localChildren.length, 0, end - start, make, make);
			} else node = makeTree(type, localChildren, localPositions, end - start, lookAheadAtStart - end, contextAtStart);
		}
		children.push(node);
		positions.push(startPos);
	}
	function takeFlatNode(parentStart, minPos, children, positions) {
		let nodes = [];
		let nodeCount = 0, stopAt = -1;
		while (cursor.pos > minPos) {
			let { id, start, end, size } = cursor;
			if (size > 4) cursor.next();
			else if (stopAt > -1 && start < stopAt) break;
			else {
				if (stopAt < 0) stopAt = end - maxBufferLength;
				nodes.push(id, start, end);
				nodeCount++;
				cursor.next();
			}
		}
		if (nodeCount) {
			let buffer = new Uint16Array(nodeCount * 4);
			let start = nodes[nodes.length - 2];
			for (let i = nodes.length - 3, j = 0; i >= 0; i -= 3) {
				buffer[j++] = nodes[i];
				buffer[j++] = nodes[i + 1] - start;
				buffer[j++] = nodes[i + 2] - start;
				buffer[j++] = j;
			}
			children.push(new TreeBuffer(buffer, nodes[2] - start, nodeSet));
			positions.push(start - parentStart);
		}
	}
	function makeBalanced(type, contextHash) {
		return (children, positions, length) => {
			let lookAhead = 0, lastI = children.length - 1, last, lookAheadProp;
			if (lastI >= 0 && (last = children[lastI]) instanceof Tree) {
				if (!lastI && last.type == type && last.length == length) return last;
				if (lookAheadProp = last.prop(NodeProp.lookAhead)) lookAhead = positions[lastI] + last.length + lookAheadProp - length;
			}
			return makeTree(type, children, positions, length, lookAhead, contextHash);
		};
	}
	function makeRepeatLeaf(children, positions, base, i, from, to, type, lookAhead, contextHash) {
		let localChildren = [], localPositions = [];
		while (children.length > i) {
			localChildren.push(children.pop());
			localPositions.push(positions.pop() + base - from);
		}
		children.push(makeTree(nodeSet.types[type], localChildren, localPositions, to - from, lookAhead - to, contextHash));
		positions.push(from - base);
	}
	function makeTree(type, children, positions, length, lookAhead, contextHash, props) {
		if (contextHash) {
			let pair = [NodeProp.contextHash, contextHash];
			props = props ? [pair].concat(props) : [pair];
		}
		if (lookAhead > 25) {
			let pair = [NodeProp.lookAhead, lookAhead];
			props = props ? [pair].concat(props) : [pair];
		}
		return new Tree(type, children, positions, length, props);
	}
	function findBufferSize(maxSize, inRepeat) {
		let fork = cursor.fork();
		let size = 0, start = 0, skip = 0, minStart = fork.end - maxBufferLength;
		let result = {
			size: 0,
			start: 0,
			skip: 0
		};
		scan: for (let minPos = fork.pos - maxSize; fork.pos > minPos;) {
			let nodeSize = fork.size;
			if (fork.id == inRepeat && nodeSize >= 0) {
				result.size = size;
				result.start = start;
				result.skip = skip;
				skip += 4;
				size += 4;
				fork.next();
				continue;
			}
			let startPos = fork.pos - nodeSize;
			if (nodeSize < 0 || startPos < minPos || fork.start < minStart) break;
			let localSkipped = fork.id >= minRepeatType ? 4 : 0;
			let nodeStart = fork.start;
			fork.next();
			while (fork.pos > startPos) {
				if (fork.size < 0) {
					if (fork.size == -3 || fork.size == -4) localSkipped += 4;
					else break scan;
				} else if (fork.id >= minRepeatType) localSkipped += 4;
				fork.next();
			}
			start = nodeStart;
			size += nodeSize;
			skip += localSkipped;
		}
		if (inRepeat < 0 || size == maxSize) {
			result.size = size;
			result.start = start;
			result.skip = skip;
		}
		return result.size > 4 ? result : void 0;
	}
	function copyToBuffer(bufferStart, buffer, index) {
		let { id, start, end, size } = cursor;
		cursor.next();
		if (size >= 0 && id < minRepeatType) {
			let startIndex = index;
			if (size > 4) {
				let endPos = cursor.pos - (size - 4);
				while (cursor.pos > endPos) index = copyToBuffer(bufferStart, buffer, index);
			}
			buffer[--index] = startIndex;
			buffer[--index] = end - bufferStart;
			buffer[--index] = start - bufferStart;
			buffer[--index] = id;
		} else if (size == -3) contextHash = id;
		else if (size == -4) lookAhead = id;
		return index;
	}
	let children = [], positions = [];
	while (cursor.pos > 0) takeNode(data.start || 0, data.bufferStart || 0, children, positions, -1, 0);
	let length = (_a = data.length) !== null && _a !== void 0 ? _a : children.length ? positions[0] + children[0].length : 0;
	return new Tree(types[data.topID], children.reverse(), positions.reverse(), length);
}
const nodeSizeCache = /* @__PURE__ */ new WeakMap();
function nodeSize(balanceType, node) {
	if (!balanceType.isAnonymous || node instanceof TreeBuffer || node.type != balanceType) return 1;
	let size = nodeSizeCache.get(node);
	if (size == null) {
		size = 1;
		for (let child of node.children) {
			if (child.type != balanceType || !(child instanceof Tree)) {
				size = 1;
				break;
			}
			size += nodeSize(balanceType, child);
		}
		nodeSizeCache.set(node, size);
	}
	return size;
}
function balanceRange(balanceType, children, positions, from, to, start, length, mkTop, mkTree) {
	let total = 0;
	for (let i = from; i < to; i++) total += nodeSize(balanceType, children[i]);
	let maxChild = Math.ceil(total * 1.5 / 8);
	let localChildren = [], localPositions = [];
	function divide(children, positions, from, to, offset) {
		for (let i = from; i < to;) {
			let groupFrom = i, groupStart = positions[i], groupSize = nodeSize(balanceType, children[i]);
			i++;
			for (; i < to; i++) {
				let nextSize = nodeSize(balanceType, children[i]);
				if (groupSize + nextSize >= maxChild) break;
				groupSize += nextSize;
			}
			if (i == groupFrom + 1) {
				if (groupSize > maxChild) {
					let only = children[groupFrom];
					divide(only.children, only.positions, 0, only.children.length, positions[groupFrom] + offset);
					continue;
				}
				localChildren.push(children[groupFrom]);
			} else {
				let length = positions[i - 1] + children[i - 1].length - groupStart;
				localChildren.push(balanceRange(balanceType, children, positions, groupFrom, i, groupStart, length, null, mkTree));
			}
			localPositions.push(groupStart + offset - start);
		}
	}
	divide(children, positions, from, to, 0);
	return (mkTop || mkTree)(localChildren, localPositions, length);
}
/**
A superclass that parsers should extend.
*/
var Parser = class {
	/**
	Start a parse, returning a [partial parse](#common.PartialParse)
	object. [`fragments`](#common.TreeFragment) can be passed in to
	make the parse incremental.
	
	By default, the entire input is parsed. You can pass `ranges`,
	which should be a sorted array of non-empty, non-overlapping
	ranges, to parse only those ranges. The tree returned in that
	case will start at `ranges[0].from`.
	*/
	startParse(input, fragments, ranges) {
		if (typeof input == "string") input = new StringInput(input);
		ranges = !ranges ? [new Range(0, input.length)] : ranges.length ? ranges.map((r) => new Range(r.from, r.to)) : [new Range(0, 0)];
		return this.createParse(input, fragments || [], ranges);
	}
	/**
	Run a full parse, returning the resulting tree.
	*/
	parse(input, fragments, ranges) {
		let parse = this.startParse(input, fragments, ranges);
		for (;;) {
			let done = parse.advance();
			if (done) return done;
		}
	}
};
var StringInput = class {
	constructor(string) {
		this.string = string;
	}
	get length() {
		return this.string.length;
	}
	chunk(from) {
		return this.string.slice(from);
	}
	get lineChunks() {
		return false;
	}
	read(from, to) {
		return this.string.slice(from, to);
	}
};
new NodeProp({ perNode: true });
/**
A parse stack. These are used internally by the parser to track
parsing progress. They also provide some properties and methods
that external code such as a tokenizer can use to get information
about the parse state.
*/
var Stack = class Stack {
	/**
	@internal
	*/
	constructor(p, stack, state, reducePos, pos, score, buffer, bufferBase, curContext, lookAhead = 0, parent) {
		this.p = p;
		this.stack = stack;
		this.state = state;
		this.reducePos = reducePos;
		this.pos = pos;
		this.score = score;
		this.buffer = buffer;
		this.bufferBase = bufferBase;
		this.curContext = curContext;
		this.lookAhead = lookAhead;
		this.parent = parent;
	}
	/**
	@internal
	*/
	toString() {
		return `[${this.stack.filter((_, i) => i % 3 == 0).concat(this.state)}]@${this.pos}${this.score ? "!" + this.score : ""}`;
	}
	/**
	@internal
	*/
	static start(p, state, pos = 0) {
		let cx = p.parser.context;
		return new Stack(p, [], state, pos, pos, 0, [], 0, cx ? new StackContext(cx, cx.start) : null, 0, null);
	}
	/**
	The stack's current [context](#lr.ContextTracker) value, if
	any. Its type will depend on the context tracker's type
	parameter, or it will be `null` if there is no context
	tracker.
	*/
	get context() {
		return this.curContext ? this.curContext.context : null;
	}
	/**
	@internal
	*/
	pushState(state, start) {
		this.stack.push(this.state, start, this.bufferBase + this.buffer.length);
		this.state = state;
	}
	/**
	@internal
	*/
	reduce(action) {
		var _a;
		let depth = action >> 19, type = action & 65535;
		let { parser } = this.p;
		let lookaheadRecord = this.reducePos < this.pos - 25 && this.setLookAhead(this.pos);
		let dPrec = parser.dynamicPrecedence(type);
		if (dPrec) this.score += dPrec;
		if (depth == 0) {
			if (type < parser.minRepeatTerm && this.reducePos < this.pos) this.reducePos = this.pos;
			this.pushState(parser.getGoto(this.state, type, true), this.reducePos);
			if (type < parser.minRepeatTerm) this.storeNode(type, this.reducePos, this.reducePos, lookaheadRecord ? 8 : 4, true);
			this.reduceContext(type, this.reducePos);
			return;
		}
		let base = this.stack.length - (depth - 1) * 3 - (action & 262144 ? 6 : 0);
		let start = base ? this.stack[base - 2] : this.p.ranges[0].from;
		if (type < parser.minRepeatTerm && start == this.reducePos && this.reducePos < this.pos) this.reducePos = this.pos;
		let size = this.reducePos - start;
		if (size >= 2e3 && !((_a = this.p.parser.nodeSet.types[type]) === null || _a === void 0 ? void 0 : _a.isAnonymous)) {
			if (start == this.p.lastBigReductionStart) {
				this.p.bigReductionCount++;
				this.p.lastBigReductionSize = size;
			} else if (this.p.lastBigReductionSize < size) {
				this.p.bigReductionCount = 1;
				this.p.lastBigReductionStart = start;
				this.p.lastBigReductionSize = size;
			}
		}
		let bufferBase = base ? this.stack[base - 1] : 0, count = this.bufferBase + this.buffer.length - bufferBase;
		if (type < parser.minRepeatTerm || action & 131072) {
			let pos = parser.stateFlag(this.state, 1) ? this.pos : this.reducePos;
			this.storeNode(type, start, pos, count + 4, true);
		}
		if (action & 262144) this.state = this.stack[base];
		else {
			let baseStateID = this.stack[base - 3];
			this.state = parser.getGoto(baseStateID, type, true);
		}
		while (this.stack.length > base) this.stack.pop();
		this.reduceContext(type, start);
	}
	/**
	@internal
	*/
	storeNode(term, start, end, size = 4, mustSink = false) {
		if (term == 0 && (!this.stack.length || this.stack[this.stack.length - 1] < this.buffer.length + this.bufferBase)) {
			let top = this.buffer.length;
			if (top > 0 && this.buffer[top - 4] == 0 && this.buffer[top - 1] > -1) {
				if (start == end) return;
				if (this.buffer[top - 2] >= start) {
					this.buffer[top - 2] = end;
					return;
				}
			}
		}
		if (!mustSink || this.pos == end) this.buffer.push(term, start, end, size);
		else {
			let index = this.buffer.length;
			if (index > 0 && (this.buffer[index - 4] != 0 || this.buffer[index - 1] < 0)) {
				let mustMove = false;
				for (let scan = index; scan > 0 && this.buffer[scan - 2] > end; scan -= 4) if (this.buffer[scan - 1] >= 0) {
					mustMove = true;
					break;
				}
				if (mustMove) while (index > 0 && this.buffer[index - 2] > end) {
					this.buffer[index] = this.buffer[index - 4];
					this.buffer[index + 1] = this.buffer[index - 3];
					this.buffer[index + 2] = this.buffer[index - 2];
					this.buffer[index + 3] = this.buffer[index - 1];
					index -= 4;
					if (size > 4) size -= 4;
				}
			}
			this.buffer[index] = term;
			this.buffer[index + 1] = start;
			this.buffer[index + 2] = end;
			this.buffer[index + 3] = size;
		}
	}
	/**
	@internal
	*/
	shift(action, type, start, end) {
		if (action & 131072) this.pushState(action & 65535, this.pos);
		else if ((action & 262144) == 0) {
			let nextState = action, { parser } = this.p;
			this.pos = end;
			let skipped = parser.stateFlag(nextState, 1);
			if (!skipped && (end > start || type <= parser.maxNode)) this.reducePos = end;
			this.pushState(nextState, skipped ? start : Math.min(start, this.reducePos));
			this.shiftContext(type, start);
			if (type <= parser.maxNode) this.buffer.push(type, start, end, 4);
		} else {
			this.pos = end;
			this.shiftContext(type, start);
			if (type <= this.p.parser.maxNode) this.buffer.push(type, start, end, 4);
		}
	}
	/**
	@internal
	*/
	apply(action, next, nextStart, nextEnd) {
		if (action & 65536) this.reduce(action);
		else this.shift(action, next, nextStart, nextEnd);
	}
	/**
	@internal
	*/
	useNode(value, next, start) {
		let index = this.p.reused.length - 1;
		if (index < 0 || this.p.reused[index] != value) {
			this.p.reused.push(value);
			index++;
		}
		let end = this.reducePos = this.pos = start + value.length;
		this.pushState(next, start);
		this.buffer.push(index, start, end, -1);
		if (this.curContext) this.updateContext(this.curContext.tracker.reuse(this.curContext.context, value, this, this.p.stream.reset(this.pos - value.length)));
	}
	/**
	@internal
	*/
	split() {
		let parent = this;
		let off = parent.buffer.length;
		if (off && parent.buffer[off - 4] == 0) off -= 4;
		while (off > 0 && parent.buffer[off - 2] > parent.reducePos) off -= 4;
		let buffer = parent.buffer.slice(off), base = parent.bufferBase + off;
		while (parent && base == parent.bufferBase) parent = parent.parent;
		return new Stack(this.p, this.stack.slice(), this.state, this.reducePos, this.pos, this.score, buffer, base, this.curContext, this.lookAhead, parent);
	}
	/**
	@internal
	*/
	recoverByDelete(next, nextEnd) {
		let isNode = next <= this.p.parser.maxNode;
		if (isNode) this.storeNode(next, this.pos, nextEnd, 4);
		this.storeNode(0, this.pos, nextEnd, isNode ? 8 : 4);
		this.pos = this.reducePos = nextEnd;
		this.score -= 190;
	}
	/**
	Check if the given term would be able to be shifted (optionally
	after some reductions) on this stack. This can be useful for
	external tokenizers that want to make sure they only provide a
	given token when it applies.
	*/
	canShift(term) {
		for (let sim = new SimulatedStack(this);;) {
			let action = this.p.parser.stateSlot(sim.state, 4) || this.p.parser.hasAction(sim.state, term);
			if (action == 0) return false;
			if ((action & 65536) == 0) return true;
			sim.reduce(action);
		}
	}
	/**
	@internal
	*/
	recoverByInsert(next) {
		if (this.stack.length >= 300) return [];
		let nextStates = this.p.parser.nextStates(this.state);
		if (nextStates.length > 8 || this.stack.length >= 120) {
			let best = [];
			for (let i = 0, s; i < nextStates.length; i += 2) if ((s = nextStates[i + 1]) != this.state && this.p.parser.hasAction(s, next)) best.push(nextStates[i], s);
			if (this.stack.length < 120) for (let i = 0; best.length < 8 && i < nextStates.length; i += 2) {
				let s = nextStates[i + 1];
				if (!best.some((v, i) => i & 1 && v == s)) best.push(nextStates[i], s);
			}
			nextStates = best;
		}
		let result = [];
		for (let i = 0; i < nextStates.length && result.length < 4; i += 2) {
			let s = nextStates[i + 1];
			if (s == this.state) continue;
			let stack = this.split();
			stack.pushState(s, this.pos);
			stack.storeNode(0, stack.pos, stack.pos, 4, true);
			stack.shiftContext(nextStates[i], this.pos);
			stack.reducePos = this.pos;
			stack.score -= 200;
			result.push(stack);
		}
		return result;
	}
	/**
	@internal
	*/
	forceReduce() {
		let { parser } = this.p;
		let reduce = parser.stateSlot(this.state, 5);
		if ((reduce & 65536) == 0) return false;
		if (!parser.validAction(this.state, reduce)) {
			let depth = reduce >> 19, term = reduce & 65535;
			let target = this.stack.length - depth * 3;
			if (target < 0 || parser.getGoto(this.stack[target], term, false) < 0) {
				let backup = this.findForcedReduction();
				if (backup == null) return false;
				reduce = backup;
			}
			this.storeNode(0, this.pos, this.pos, 4, true);
			this.score -= 100;
		}
		this.reducePos = this.pos;
		this.reduce(reduce);
		return true;
	}
	/**
	Try to scan through the automaton to find some kind of reduction
	that can be applied. Used when the regular ForcedReduce field
	isn't a valid action. @internal
	*/
	findForcedReduction() {
		let { parser } = this.p, seen = [];
		let explore = (state, depth) => {
			if (seen.includes(state)) return;
			seen.push(state);
			return parser.allActions(state, (action) => {
				if (action & 393216);
				else if (action & 65536) {
					let rDepth = (action >> 19) - depth;
					if (rDepth > 1) {
						let term = action & 65535, target = this.stack.length - rDepth * 3;
						if (target >= 0 && parser.getGoto(this.stack[target], term, false) >= 0) return rDepth << 19 | 65536 | term;
					}
				} else {
					let found = explore(action, depth + 1);
					if (found != null) return found;
				}
			});
		};
		return explore(this.state, 0);
	}
	/**
	@internal
	*/
	forceAll() {
		while (!this.p.parser.stateFlag(this.state, 2)) if (!this.forceReduce()) {
			this.storeNode(0, this.pos, this.pos, 4, true);
			break;
		}
		return this;
	}
	/**
	Check whether this state has no further actions (assumed to be a direct descendant of the
	top state, since any other states must be able to continue
	somehow). @internal
	*/
	get deadEnd() {
		if (this.stack.length != 3) return false;
		let { parser } = this.p;
		return parser.data[parser.stateSlot(this.state, 1)] == 65535 && !parser.stateSlot(this.state, 4);
	}
	/**
	Restart the stack (put it back in its start state). Only safe
	when this.stack.length == 3 (state is directly below the top
	state). @internal
	*/
	restart() {
		this.storeNode(0, this.pos, this.pos, 4, true);
		this.state = this.stack[0];
		this.stack.length = 0;
	}
	/**
	@internal
	*/
	sameState(other) {
		if (this.state != other.state || this.stack.length != other.stack.length) return false;
		for (let i = 0; i < this.stack.length; i += 3) if (this.stack[i] != other.stack[i]) return false;
		return true;
	}
	/**
	Get the parser used by this stack.
	*/
	get parser() {
		return this.p.parser;
	}
	/**
	Test whether a given dialect (by numeric ID, as exported from
	the terms file) is enabled.
	*/
	dialectEnabled(dialectID) {
		return this.p.parser.dialect.flags[dialectID];
	}
	shiftContext(term, start) {
		if (this.curContext) this.updateContext(this.curContext.tracker.shift(this.curContext.context, term, this, this.p.stream.reset(start)));
	}
	reduceContext(term, start) {
		if (this.curContext) this.updateContext(this.curContext.tracker.reduce(this.curContext.context, term, this, this.p.stream.reset(start)));
	}
	/**
	@internal
	*/
	emitContext() {
		let last = this.buffer.length - 1;
		if (last < 0 || this.buffer[last] != -3) this.storeNode(this.curContext.hash, this.reducePos, this.reducePos, -3, true);
	}
	/**
	@internal
	*/
	emitLookAhead() {
		let last = this.buffer.length - 1;
		if (last < 0 || this.buffer[last] != -4) this.buffer.push(this.lookAhead, this.pos, this.pos, -4);
	}
	updateContext(context) {
		if (context != this.curContext.context) {
			let newCx = new StackContext(this.curContext.tracker, context);
			if (newCx.hash != this.curContext.hash) this.emitContext();
			this.curContext = newCx;
		}
	}
	/**
	@internal
	*/
	setLookAhead(lookAhead) {
		if (lookAhead <= this.lookAhead) return false;
		this.emitLookAhead();
		this.lookAhead = lookAhead;
		return true;
	}
	/**
	@internal
	*/
	close() {
		if (this.curContext && this.curContext.tracker.strict) this.emitContext();
		if (this.lookAhead > 0) this.emitLookAhead();
	}
};
var StackContext = class {
	constructor(tracker, context) {
		this.tracker = tracker;
		this.context = context;
		this.hash = tracker.strict ? tracker.hash(context) : 0;
	}
};
var SimulatedStack = class {
	constructor(start) {
		this.start = start;
		this.state = start.state;
		this.stack = start.stack;
		this.base = this.stack.length;
	}
	reduce(action) {
		let term = action & 65535, depth = action >> 19;
		if (depth == 0) {
			if (this.stack == this.start.stack) this.stack = this.stack.slice();
			this.stack.push(this.state, 0, 0);
			this.base += 3;
		} else this.base -= (depth - 1) * 3;
		let goto = this.start.p.parser.getGoto(this.stack[this.base - 3], term, true);
		this.state = goto;
	}
};
var StackBufferCursor = class StackBufferCursor {
	constructor(stack, pos, index) {
		this.stack = stack;
		this.pos = pos;
		this.index = index;
		this.buffer = stack.buffer;
		if (this.index == 0) this.maybeNext();
	}
	static create(stack, pos = stack.bufferBase + stack.buffer.length) {
		return new StackBufferCursor(stack, pos, pos - stack.bufferBase);
	}
	maybeNext() {
		let next = this.stack.parent;
		if (next != null) {
			this.index = this.stack.bufferBase - next.bufferBase;
			this.stack = next;
			this.buffer = next.buffer;
		}
	}
	get id() {
		return this.buffer[this.index - 4];
	}
	get start() {
		return this.buffer[this.index - 3];
	}
	get end() {
		return this.buffer[this.index - 2];
	}
	get size() {
		return this.buffer[this.index - 1];
	}
	next() {
		this.index -= 4;
		this.pos -= 4;
		if (this.index == 0) this.maybeNext();
	}
	fork() {
		return new StackBufferCursor(this.stack, this.pos, this.index);
	}
};
function decodeArray(input, Type = Uint16Array) {
	if (typeof input != "string") return input;
	let array = null;
	for (let pos = 0, out = 0; pos < input.length;) {
		let value = 0;
		for (;;) {
			let next = input.charCodeAt(pos++), stop = false;
			if (next == 126) {
				value = 65535;
				break;
			}
			if (next >= 92) next--;
			if (next >= 34) next--;
			let digit = next - 32;
			if (digit >= 46) {
				digit -= 46;
				stop = true;
			}
			value += digit;
			if (stop) break;
			value *= 46;
		}
		if (array) array[out++] = value;
		else array = new Type(value);
	}
	return array;
}
var CachedToken = class {
	constructor() {
		this.start = -1;
		this.value = -1;
		this.end = -1;
		this.extended = -1;
		this.lookAhead = 0;
		this.mask = 0;
		this.context = 0;
	}
};
const nullToken = new CachedToken();
/**
[Tokenizers](#lr.ExternalTokenizer) interact with the input
through this interface. It presents the input as a stream of
characters, tracking lookahead and hiding the complexity of
[ranges](#common.Parser.parse^ranges) from tokenizer code.
*/
var InputStream = class {
	/**
	@internal
	*/
	constructor(input, ranges) {
		this.input = input;
		this.ranges = ranges;
		/**
		@internal
		*/
		this.chunk = "";
		/**
		@internal
		*/
		this.chunkOff = 0;
		/**
		Backup chunk
		*/
		this.chunk2 = "";
		this.chunk2Pos = 0;
		/**
		The character code of the next code unit in the input, or -1
		when the stream is at the end of the input.
		*/
		this.next = -1;
		/**
		@internal
		*/
		this.token = nullToken;
		this.rangeIndex = 0;
		this.pos = this.chunkPos = ranges[0].from;
		this.range = ranges[0];
		this.end = ranges[ranges.length - 1].to;
		this.readNext();
	}
	/**
	@internal
	*/
	resolveOffset(offset, assoc) {
		let range = this.range, index = this.rangeIndex;
		let pos = this.pos + offset;
		while (pos < range.from) {
			if (!index) return null;
			let next = this.ranges[--index];
			pos -= range.from - next.to;
			range = next;
		}
		while (assoc < 0 ? pos > range.to : pos >= range.to) {
			if (index == this.ranges.length - 1) return null;
			let next = this.ranges[++index];
			pos += next.from - range.to;
			range = next;
		}
		return pos;
	}
	/**
	@internal
	*/
	clipPos(pos) {
		if (pos >= this.range.from && pos < this.range.to) return pos;
		for (let range of this.ranges) if (range.to > pos) return Math.max(pos, range.from);
		return this.end;
	}
	/**
	Look at a code unit near the stream position. `.peek(0)` equals
	`.next`, `.peek(-1)` gives you the previous character, and so
	on.
	
	Note that looking around during tokenizing creates dependencies
	on potentially far-away content, which may reduce the
	effectiveness incremental parsing—when looking forward—or even
	cause invalid reparses when looking backward more than 25 code
	units, since the library does not track lookbehind.
	*/
	peek(offset) {
		let idx = this.chunkOff + offset, pos, result;
		if (idx >= 0 && idx < this.chunk.length) {
			pos = this.pos + offset;
			result = this.chunk.charCodeAt(idx);
		} else {
			let resolved = this.resolveOffset(offset, 1);
			if (resolved == null) return -1;
			pos = resolved;
			if (pos >= this.chunk2Pos && pos < this.chunk2Pos + this.chunk2.length) result = this.chunk2.charCodeAt(pos - this.chunk2Pos);
			else {
				let i = this.rangeIndex, range = this.range;
				while (range.to <= pos) range = this.ranges[++i];
				this.chunk2 = this.input.chunk(this.chunk2Pos = pos);
				if (pos + this.chunk2.length > range.to) this.chunk2 = this.chunk2.slice(0, range.to - pos);
				result = this.chunk2.charCodeAt(0);
			}
		}
		if (pos >= this.token.lookAhead) this.token.lookAhead = pos + 1;
		return result;
	}
	/**
	Accept a token. By default, the end of the token is set to the
	current stream position, but you can pass an offset (relative to
	the stream position) to change that.
	*/
	acceptToken(token, endOffset = 0) {
		let end = endOffset ? this.resolveOffset(endOffset, -1) : this.pos;
		if (end == null || end < this.token.start) throw new RangeError("Token end out of bounds");
		this.token.value = token;
		this.token.end = end;
	}
	/**
	Accept a token ending at a specific given position.
	*/
	acceptTokenTo(token, endPos) {
		this.token.value = token;
		this.token.end = endPos;
	}
	getChunk() {
		if (this.pos >= this.chunk2Pos && this.pos < this.chunk2Pos + this.chunk2.length) {
			let { chunk, chunkPos } = this;
			this.chunk = this.chunk2;
			this.chunkPos = this.chunk2Pos;
			this.chunk2 = chunk;
			this.chunk2Pos = chunkPos;
			this.chunkOff = this.pos - this.chunkPos;
		} else {
			this.chunk2 = this.chunk;
			this.chunk2Pos = this.chunkPos;
			let nextChunk = this.input.chunk(this.pos);
			let end = this.pos + nextChunk.length;
			this.chunk = end > this.range.to ? nextChunk.slice(0, this.range.to - this.pos) : nextChunk;
			this.chunkPos = this.pos;
			this.chunkOff = 0;
		}
	}
	readNext() {
		if (this.chunkOff >= this.chunk.length) {
			this.getChunk();
			if (this.chunkOff == this.chunk.length) return this.next = -1;
		}
		return this.next = this.chunk.charCodeAt(this.chunkOff);
	}
	/**
	Move the stream forward N (defaults to 1) code units. Returns
	the new value of [`next`](#lr.InputStream.next).
	*/
	advance(n = 1) {
		this.chunkOff += n;
		while (this.pos + n >= this.range.to) {
			if (this.rangeIndex == this.ranges.length - 1) return this.setDone();
			n -= this.range.to - this.pos;
			this.range = this.ranges[++this.rangeIndex];
			this.pos = this.range.from;
		}
		this.pos += n;
		if (this.pos >= this.token.lookAhead) this.token.lookAhead = this.pos + 1;
		return this.readNext();
	}
	setDone() {
		this.pos = this.chunkPos = this.end;
		this.range = this.ranges[this.rangeIndex = this.ranges.length - 1];
		this.chunk = "";
		return this.next = -1;
	}
	/**
	@internal
	*/
	reset(pos, token) {
		if (token) {
			this.token = token;
			token.start = pos;
			token.lookAhead = pos + 1;
			token.value = token.extended = -1;
		} else this.token = nullToken;
		if (this.pos != pos) {
			this.pos = pos;
			if (pos == this.end) {
				this.setDone();
				return this;
			}
			while (pos < this.range.from) this.range = this.ranges[--this.rangeIndex];
			while (pos >= this.range.to) this.range = this.ranges[++this.rangeIndex];
			if (pos >= this.chunkPos && pos < this.chunkPos + this.chunk.length) this.chunkOff = pos - this.chunkPos;
			else {
				this.chunk = "";
				this.chunkOff = 0;
			}
			this.readNext();
		}
		return this;
	}
	/**
	@internal
	*/
	read(from, to) {
		if (from >= this.chunkPos && to <= this.chunkPos + this.chunk.length) return this.chunk.slice(from - this.chunkPos, to - this.chunkPos);
		if (from >= this.chunk2Pos && to <= this.chunk2Pos + this.chunk2.length) return this.chunk2.slice(from - this.chunk2Pos, to - this.chunk2Pos);
		if (from >= this.range.from && to <= this.range.to) return this.input.read(from, to);
		let result = "";
		for (let r of this.ranges) {
			if (r.from >= to) break;
			if (r.to > from) result += this.input.read(Math.max(r.from, from), Math.min(r.to, to));
		}
		return result;
	}
};
/**
@internal
*/
var TokenGroup = class {
	constructor(data, id) {
		this.data = data;
		this.id = id;
	}
	token(input, stack) {
		let { parser } = stack.p;
		readToken(this.data, input, stack, this.id, parser.data, parser.tokenPrecTable);
	}
};
TokenGroup.prototype.contextual = TokenGroup.prototype.fallback = TokenGroup.prototype.extend = false;
/**
@hide
*/
var LocalTokenGroup = class {
	constructor(data, precTable, elseToken) {
		this.precTable = precTable;
		this.elseToken = elseToken;
		this.data = typeof data == "string" ? decodeArray(data) : data;
	}
	token(input, stack) {
		let start = input.pos, skipped = 0;
		for (;;) {
			let atEof = input.next < 0, nextPos = input.resolveOffset(1, 1);
			readToken(this.data, input, stack, 0, this.data, this.precTable);
			if (input.token.value > -1) break;
			if (this.elseToken == null) return;
			if (!atEof) skipped++;
			if (nextPos == null) break;
			input.reset(nextPos, input.token);
		}
		if (skipped) {
			input.reset(start, input.token);
			input.acceptToken(this.elseToken, skipped);
		}
	}
};
LocalTokenGroup.prototype.contextual = TokenGroup.prototype.fallback = TokenGroup.prototype.extend = false;
/**
`@external tokens` declarations in the grammar should resolve to
an instance of this class.
*/
var ExternalTokenizer = class {
	/**
	Create a tokenizer. The first argument is the function that,
	given an input stream, scans for the types of tokens it
	recognizes at the stream's position, and calls
	[`acceptToken`](#lr.InputStream.acceptToken) when it finds
	one.
	*/
	constructor(token, options = {}) {
		this.token = token;
		this.contextual = !!options.contextual;
		this.fallback = !!options.fallback;
		this.extend = !!options.extend;
	}
};
function readToken(data, input, stack, group, precTable, precOffset) {
	let state = 0, groupMask = 1 << group, { dialect } = stack.p.parser;
	scan: for (;;) {
		if ((groupMask & data[state]) == 0) break;
		let accEnd = data[state + 1];
		for (let i = state + 3; i < accEnd; i += 2) if ((data[i + 1] & groupMask) > 0) {
			let term = data[i];
			if (dialect.allows(term) && (input.token.value == -1 || input.token.value == term || overrides(term, input.token.value, precTable, precOffset))) {
				input.acceptToken(term);
				break;
			}
		}
		let next = input.next, low = 0, high = data[state + 2];
		if (input.next < 0 && high > low && data[accEnd + high * 3 - 3] == 65535) {
			state = data[accEnd + high * 3 - 1];
			continue scan;
		}
		for (; low < high;) {
			let mid = low + high >> 1;
			let index = accEnd + mid + (mid << 1);
			let from = data[index], to = data[index + 1] || 65536;
			if (next < from) high = mid;
			else if (next >= to) low = mid + 1;
			else {
				state = data[index + 2];
				input.advance();
				continue scan;
			}
		}
		break;
	}
}
function findOffset(data, start, term) {
	for (let i = start, next; (next = data[i]) != 65535; i++) if (next == term) return i - start;
	return -1;
}
function overrides(token, prev, tableData, tableOffset) {
	let iPrev = findOffset(tableData, tableOffset, prev);
	return iPrev < 0 || findOffset(tableData, tableOffset, token) < iPrev;
}
const verbose = typeof process != "undefined" && process.env && /\bparse\b/.test(process.env.LOG);
let stackIDs = null;
function cutAt(tree, pos, side) {
	let cursor = tree.cursor(IterMode.IncludeAnonymous);
	cursor.moveTo(pos);
	for (;;) if (!(side < 0 ? cursor.childBefore(pos) : cursor.childAfter(pos))) for (;;) {
		if ((side < 0 ? cursor.to < pos : cursor.from > pos) && !cursor.type.isError) return side < 0 ? Math.max(0, Math.min(cursor.to - 1, pos - 25)) : Math.min(tree.length, Math.max(cursor.from + 1, pos + 25));
		if (side < 0 ? cursor.prevSibling() : cursor.nextSibling()) break;
		if (!cursor.parent()) return side < 0 ? 0 : tree.length;
	}
}
var FragmentCursor = class {
	constructor(fragments, minRepeat) {
		this.fragments = fragments;
		this.minRepeat = minRepeat;
		this.i = 0;
		this.fragment = null;
		this.safeFrom = -1;
		this.safeTo = -1;
		this.trees = [];
		this.start = [];
		this.index = [];
		this.lastRepeat = null;
		this.lastRepeatPos = -1;
		this.nextFragment();
	}
	nextFragment() {
		let fr = this.fragment = this.i == this.fragments.length ? null : this.fragments[this.i++];
		if (fr) {
			this.safeFrom = fr.openStart ? cutAt(fr.tree, fr.from + fr.offset, 1) - fr.offset : fr.from;
			this.safeTo = fr.openEnd ? cutAt(fr.tree, fr.to + fr.offset, -1) - fr.offset : fr.to;
			while (this.trees.length) {
				this.trees.pop();
				this.start.pop();
				this.index.pop();
			}
			this.trees.push(fr.tree);
			this.start.push(-fr.offset);
			this.index.push(0);
			this.nextStart = this.safeFrom;
		} else this.nextStart = 1e9;
	}
	nodeAt(pos) {
		if (pos < this.nextStart) return null;
		while (this.fragment && this.safeTo <= pos) this.nextFragment();
		if (!this.fragment) return null;
		for (;;) {
			let last = this.trees.length - 1;
			if (last < 0) {
				this.nextFragment();
				return null;
			}
			let top = this.trees[last], index = this.index[last];
			if (index == top.children.length) {
				this.trees.pop();
				this.start.pop();
				this.index.pop();
				continue;
			}
			let next = top.children[index];
			let start = this.start[last] + top.positions[index];
			if (start > pos) {
				this.nextStart = start;
				return null;
			}
			if (next instanceof Tree) {
				let storeRepeat = start > this.lastRepeatPos && next.type.id >= this.minRepeat;
				if (start == pos || storeRepeat) {
					let end = start + next.length, lookahead;
					if (start >= this.safeFrom && end <= this.safeTo && (!(lookahead = next.prop(NodeProp.lookAhead)) || end + lookahead < this.fragment.to)) {
						if (storeRepeat) {
							this.lastRepeat = next;
							this.lastRepeatPos = start;
						}
						if (start == pos) return next;
					} else if (start == pos) return null;
				}
				this.index[last]++;
				if (start + next.length >= Math.max(this.safeFrom, pos)) {
					this.trees.push(next);
					this.start.push(start);
					this.index.push(0);
				}
			} else {
				this.index[last]++;
				this.nextStart = start + next.length;
			}
		}
	}
};
var TokenCache = class {
	constructor(parser, stream) {
		this.stream = stream;
		this.tokens = [];
		this.mainToken = null;
		this.actions = [];
		this.tokens = parser.tokenizers.map((_) => new CachedToken());
	}
	getActions(stack) {
		let actionIndex = 0;
		let main = null;
		let { parser } = stack.p, { tokenizers } = parser;
		let mask = parser.stateSlot(stack.state, 3);
		let context = stack.curContext ? stack.curContext.hash : 0;
		let lookAhead = 0;
		for (let i = 0; i < tokenizers.length; i++) {
			if ((1 << i & mask) == 0) continue;
			let tokenizer = tokenizers[i], token = this.tokens[i];
			if (main && !tokenizer.fallback) continue;
			if (tokenizer.contextual || token.start != stack.pos || token.mask != mask || token.context != context) {
				this.updateCachedToken(token, tokenizer, stack);
				token.mask = mask;
				token.context = context;
			}
			if (token.lookAhead > token.end + 25) lookAhead = Math.max(token.lookAhead, lookAhead);
			if (token.value != 0) {
				let startIndex = actionIndex;
				if (token.extended > -1) actionIndex = this.addActions(stack, token.extended, token.end, actionIndex);
				actionIndex = this.addActions(stack, token.value, token.end, actionIndex);
				if (!tokenizer.extend) {
					main = token;
					if (actionIndex > startIndex) break;
				}
			}
		}
		while (this.actions.length > actionIndex) this.actions.pop();
		if (lookAhead) stack.setLookAhead(lookAhead);
		if (!main && stack.pos == this.stream.end) {
			main = new CachedToken();
			main.value = stack.p.parser.eofTerm;
			main.start = main.end = stack.pos;
			actionIndex = this.addActions(stack, main.value, main.end, actionIndex);
		}
		this.mainToken = main;
		return this.actions;
	}
	getMainToken(stack) {
		if (this.mainToken) return this.mainToken;
		let main = new CachedToken(), { pos, p } = stack;
		main.start = pos;
		main.end = Math.min(pos + 1, p.stream.end);
		main.value = pos == p.stream.end ? p.parser.eofTerm : 0;
		return main;
	}
	updateCachedToken(token, tokenizer, stack) {
		let start = this.stream.clipPos(stack.pos);
		tokenizer.token(this.stream.reset(start, token), stack);
		if (token.value > -1) {
			let { parser } = stack.p;
			for (let i = 0; i < parser.specialized.length; i++) if (parser.specialized[i] == token.value) {
				let result = parser.specializers[i](this.stream.read(token.start, token.end), stack);
				if (result >= 0 && stack.p.parser.dialect.allows(result >> 1)) {
					if ((result & 1) == 0) token.value = result >> 1;
					else token.extended = result >> 1;
					break;
				}
			}
		} else {
			token.value = 0;
			token.end = this.stream.clipPos(start + 1);
		}
	}
	putAction(action, token, end, index) {
		for (let i = 0; i < index; i += 3) if (this.actions[i] == action) return index;
		this.actions[index++] = action;
		this.actions[index++] = token;
		this.actions[index++] = end;
		return index;
	}
	addActions(stack, token, end, index) {
		let { state } = stack, { parser } = stack.p, { data } = parser;
		for (let set = 0; set < 2; set++) for (let i = parser.stateSlot(state, set ? 2 : 1);; i += 3) {
			if (data[i] == 65535) {
				if (data[i + 1] == 1) i = pair(data, i + 2);
				else {
					if (index == 0 && data[i + 1] == 2) index = this.putAction(pair(data, i + 2), token, end, index);
					break;
				}
			}
			if (data[i] == token) index = this.putAction(pair(data, i + 1), token, end, index);
		}
		return index;
	}
};
var Parse = class {
	constructor(parser, input, fragments, ranges) {
		this.parser = parser;
		this.input = input;
		this.ranges = ranges;
		this.recovering = 0;
		this.nextStackID = 9812;
		this.minStackPos = 0;
		this.reused = [];
		this.stoppedAt = null;
		this.lastBigReductionStart = -1;
		this.lastBigReductionSize = 0;
		this.bigReductionCount = 0;
		this.stream = new InputStream(input, ranges);
		this.tokens = new TokenCache(parser, this.stream);
		this.topTerm = parser.top[1];
		let { from } = ranges[0];
		this.stacks = [Stack.start(this, parser.top[0], from)];
		this.fragments = fragments.length && this.stream.end - from > parser.bufferLength * 4 ? new FragmentCursor(fragments, parser.minRepeatTerm) : null;
	}
	get parsedPos() {
		return this.minStackPos;
	}
	advance() {
		let stacks = this.stacks, pos = this.minStackPos;
		let newStacks = this.stacks = [];
		let stopped, stoppedTokens;
		if (this.bigReductionCount > 300 && stacks.length == 1) {
			let [s] = stacks;
			while (s.forceReduce() && s.stack.length && s.stack[s.stack.length - 2] >= this.lastBigReductionStart);
			this.bigReductionCount = this.lastBigReductionSize = 0;
		}
		for (let i = 0; i < stacks.length; i++) {
			let stack = stacks[i];
			for (;;) {
				this.tokens.mainToken = null;
				if (stack.pos > pos) newStacks.push(stack);
				else if (this.advanceStack(stack, newStacks, stacks)) continue;
				else {
					if (!stopped) {
						stopped = [];
						stoppedTokens = [];
					}
					stopped.push(stack);
					let tok = this.tokens.getMainToken(stack);
					stoppedTokens.push(tok.value, tok.end);
				}
				break;
			}
		}
		if (!newStacks.length) {
			let finished = stopped && findFinished(stopped);
			if (finished) {
				if (verbose) console.log("Finish with " + this.stackID(finished));
				return this.stackToTree(finished);
			}
			if (this.parser.strict) {
				if (verbose && stopped) console.log("Stuck with token " + (this.tokens.mainToken ? this.parser.getName(this.tokens.mainToken.value) : "none"));
				throw new SyntaxError("No parse at " + pos);
			}
			if (!this.recovering) this.recovering = 5;
		}
		if (this.recovering && stopped) {
			let finished = this.stoppedAt != null && stopped[0].pos > this.stoppedAt ? stopped[0] : this.runRecovery(stopped, stoppedTokens, newStacks);
			if (finished) {
				if (verbose) console.log("Force-finish " + this.stackID(finished));
				return this.stackToTree(finished.forceAll());
			}
		}
		if (this.recovering) {
			let maxRemaining = this.recovering == 1 ? 1 : this.recovering * 3;
			if (newStacks.length > maxRemaining) {
				newStacks.sort((a, b) => b.score - a.score);
				while (newStacks.length > maxRemaining) newStacks.pop();
			}
			if (newStacks.some((s) => s.reducePos > pos)) this.recovering--;
		} else if (newStacks.length > 1) {
			outer: for (let i = 0; i < newStacks.length - 1; i++) {
				let stack = newStacks[i];
				for (let j = i + 1; j < newStacks.length; j++) {
					let other = newStacks[j];
					if (stack.sameState(other) || stack.buffer.length > 500 && other.buffer.length > 500) {
						if ((stack.score - other.score || stack.buffer.length - other.buffer.length) > 0) newStacks.splice(j--, 1);
						else {
							newStacks.splice(i--, 1);
							continue outer;
						}
					}
				}
			}
			if (newStacks.length > 12) {
				newStacks.sort((a, b) => b.score - a.score);
				newStacks.splice(12, newStacks.length - 12);
			}
		}
		this.minStackPos = newStacks[0].pos;
		for (let i = 1; i < newStacks.length; i++) if (newStacks[i].pos < this.minStackPos) this.minStackPos = newStacks[i].pos;
		return null;
	}
	stopAt(pos) {
		if (this.stoppedAt != null && this.stoppedAt < pos) throw new RangeError("Can't move stoppedAt forward");
		this.stoppedAt = pos;
	}
	tryReuse(stack, start, tree, repeatOnly) {
		if (!tree) return null;
		let strictCx = stack.curContext && stack.curContext.tracker.strict, cxHash = strictCx ? stack.curContext.hash : 0;
		for (; tree;) {
			let match = this.parser.nodeSet.types[tree.type.id] != tree.type ? -1 : this.parser.getGoto(stack.state, tree.type.id);
			if (match > -1 && tree.length && (!strictCx || (tree.prop(NodeProp.contextHash) || 0) == cxHash)) {
				stack.useNode(tree, match, start);
				return tree;
			}
			if (tree.children.length == 0 || tree.positions[0] > 0) break;
			let inner = tree.children[0];
			if (inner instanceof Tree && (!repeatOnly || inner.type.id >= this.parser.minRepeatTerm)) tree = inner;
			else break;
		}
		return null;
	}
	advanceStack(stack, stacks, split) {
		let start = stack.pos, { parser } = this;
		let base = verbose ? this.stackID(stack) + " -> " : "";
		if (this.stoppedAt != null && start > this.stoppedAt) return stack.forceReduce() ? stack : null;
		if (this.fragments) {
			let reused = stack.reducePos < start && stack.buffer.length && stack.buffer[stack.buffer.length - 2] <= stack.reducePos && this.fragments.lastRepeatPos == stack.reducePos && this.tryReuse(stack, stack.reducePos, this.fragments.lastRepeat, true) || this.tryReuse(stack, start, this.fragments.nodeAt(start), false);
			if (reused) {
				if (verbose) console.log(base + this.stackID(stack) + ` (via reuse of ${parser.getName(reused.type.id)})`);
				return true;
			}
		}
		let defaultReduce = parser.stateSlot(stack.state, 4);
		if (defaultReduce > 0) {
			stack.reduce(defaultReduce);
			if (verbose) console.log(base + this.stackID(stack) + ` (via always-reduce ${parser.getName(defaultReduce & 65535)})`);
			return true;
		}
		if (stack.stack.length >= 8400) while (stack.stack.length > 6e3 && stack.forceReduce());
		let actions = this.tokens.getActions(stack);
		for (let i = 0; i < actions.length;) {
			let action = actions[i++], term = actions[i++], end = actions[i++];
			let last = i == actions.length || !split;
			let localStack = last ? stack : stack.split();
			let main = this.tokens.mainToken;
			localStack.apply(action, term, main ? main.start : localStack.pos, end);
			if (verbose) console.log(base + this.stackID(localStack) + ` (via ${(action & 65536) == 0 ? "shift" : `reduce of ${parser.getName(action & 65535)}`} for ${parser.getName(term)} @ ${start}${localStack == stack ? "" : ", split"})`);
			if (last) return true;
			else if (localStack.pos > start) stacks.push(localStack);
			else split.push(localStack);
		}
		return false;
	}
	advanceFully(stack, newStacks) {
		let pos = stack.pos;
		for (;;) {
			if (!this.advanceStack(stack, null, null)) return false;
			if (stack.pos > pos) {
				pushStackDedup(stack, newStacks);
				return true;
			}
		}
	}
	runRecovery(stacks, tokens, newStacks) {
		let finished = null, restarted = false;
		for (let i = 0; i < stacks.length; i++) {
			let stack = stacks[i], token = tokens[i << 1], tokenEnd = tokens[(i << 1) + 1];
			let base = verbose ? this.stackID(stack) + " -> " : "";
			if (stack.deadEnd) {
				if (restarted) continue;
				restarted = true;
				stack.restart();
				if (verbose) console.log(base + this.stackID(stack) + " (restarted)");
				if (this.advanceFully(stack, newStacks)) continue;
			}
			let force = stack.split(), forceBase = base;
			for (let j = 0; j < 10 && force.forceReduce(); j++) {
				if (verbose) console.log(forceBase + this.stackID(force) + " (via force-reduce)");
				if (this.advanceFully(force, newStacks)) break;
				if (verbose) forceBase = this.stackID(force) + " -> ";
			}
			for (let insert of stack.recoverByInsert(token)) {
				if (verbose) console.log(base + this.stackID(insert) + " (via recover-insert)");
				this.advanceFully(insert, newStacks);
			}
			if (this.stream.end > stack.pos) {
				if (tokenEnd == stack.pos) {
					tokenEnd++;
					token = 0;
				}
				stack.recoverByDelete(token, tokenEnd);
				if (verbose) console.log(base + this.stackID(stack) + ` (via recover-delete ${this.parser.getName(token)})`);
				pushStackDedup(stack, newStacks);
			} else if (!finished || finished.score < force.score) finished = force;
		}
		return finished;
	}
	stackToTree(stack) {
		stack.close();
		return Tree.build({
			buffer: StackBufferCursor.create(stack),
			nodeSet: this.parser.nodeSet,
			topID: this.topTerm,
			maxBufferLength: this.parser.bufferLength,
			reused: this.reused,
			start: this.ranges[0].from,
			length: stack.pos - this.ranges[0].from,
			minRepeatType: this.parser.minRepeatTerm
		});
	}
	stackID(stack) {
		let id = (stackIDs || (stackIDs = /* @__PURE__ */ new WeakMap())).get(stack);
		if (!id) stackIDs.set(stack, id = String.fromCodePoint(this.nextStackID++));
		return id + stack;
	}
};
function pushStackDedup(stack, newStacks) {
	for (let i = 0; i < newStacks.length; i++) {
		let other = newStacks[i];
		if (other.pos == stack.pos && other.sameState(stack)) {
			if (newStacks[i].score < stack.score) newStacks[i] = stack;
			return;
		}
	}
	newStacks.push(stack);
}
var Dialect = class {
	constructor(source, flags, disabled) {
		this.source = source;
		this.flags = flags;
		this.disabled = disabled;
	}
	allows(term) {
		return !this.disabled || this.disabled[term] == 0;
	}
};
const id = (x) => x;
/**
Context trackers are used to track stateful context (such as
indentation in the Python grammar, or parent elements in the XML
grammar) needed by external tokenizers. You declare them in a
grammar file as `@context exportName from "module"`.

Context values should be immutable, and can be updated (replaced)
on shift or reduce actions.

The export used in a `@context` declaration should be of this
type.
*/
var ContextTracker = class {
	/**
	Define a context tracker.
	*/
	constructor(spec) {
		this.start = spec.start;
		this.shift = spec.shift || id;
		this.reduce = spec.reduce || id;
		this.reuse = spec.reuse || id;
		this.hash = spec.hash || (() => 0);
		this.strict = spec.strict !== false;
	}
};
/**
Holds the parse tables for a given grammar, as generated by
`lezer-generator`, and provides [methods](#common.Parser) to parse
content with.
*/
var LRParser = class LRParser extends Parser {
	/**
	@internal
	*/
	constructor(spec) {
		super();
		/**
		@internal
		*/
		this.wrappers = [];
		if (spec.version != 14) throw new RangeError(`Parser version (${spec.version}) doesn't match runtime version (14)`);
		let nodeNames = spec.nodeNames.split(" ");
		this.minRepeatTerm = nodeNames.length;
		for (let i = 0; i < spec.repeatNodeCount; i++) nodeNames.push("");
		let topTerms = Object.keys(spec.topRules).map((r) => spec.topRules[r][1]);
		let nodeProps = [];
		for (let i = 0; i < nodeNames.length; i++) nodeProps.push([]);
		function setProp(nodeID, prop, value) {
			nodeProps[nodeID].push([prop, prop.deserialize(String(value))]);
		}
		if (spec.nodeProps) for (let propSpec of spec.nodeProps) {
			let prop = propSpec[0];
			if (typeof prop == "string") prop = NodeProp[prop];
			for (let i = 1; i < propSpec.length;) {
				let next = propSpec[i++];
				if (next >= 0) setProp(next, prop, propSpec[i++]);
				else {
					let value = propSpec[i + -next];
					for (let j = -next; j > 0; j--) setProp(propSpec[i++], prop, value);
					i++;
				}
			}
		}
		this.nodeSet = new NodeSet(nodeNames.map((name, i) => NodeType.define({
			name: i >= this.minRepeatTerm ? void 0 : name,
			id: i,
			props: nodeProps[i],
			top: topTerms.indexOf(i) > -1,
			error: i == 0,
			skipped: spec.skippedNodes && spec.skippedNodes.indexOf(i) > -1
		})));
		if (spec.propSources) this.nodeSet = this.nodeSet.extend(...spec.propSources);
		this.strict = false;
		this.bufferLength = DefaultBufferLength;
		let tokenArray = decodeArray(spec.tokenData);
		this.context = spec.context;
		this.specializerSpecs = spec.specialized || [];
		this.specialized = new Uint16Array(this.specializerSpecs.length);
		for (let i = 0; i < this.specializerSpecs.length; i++) this.specialized[i] = this.specializerSpecs[i].term;
		this.specializers = this.specializerSpecs.map(getSpecializer);
		this.states = decodeArray(spec.states, Uint32Array);
		this.data = decodeArray(spec.stateData);
		this.goto = decodeArray(spec.goto);
		this.maxTerm = spec.maxTerm;
		this.tokenizers = spec.tokenizers.map((value) => typeof value == "number" ? new TokenGroup(tokenArray, value) : value);
		this.topRules = spec.topRules;
		this.dialects = spec.dialects || {};
		this.dynamicPrecedences = spec.dynamicPrecedences || null;
		this.tokenPrecTable = spec.tokenPrec;
		this.termNames = spec.termNames || null;
		this.maxNode = this.nodeSet.types.length - 1;
		this.dialect = this.parseDialect();
		this.top = this.topRules[Object.keys(this.topRules)[0]];
	}
	createParse(input, fragments, ranges) {
		let parse = new Parse(this, input, fragments, ranges);
		for (let w of this.wrappers) parse = w(parse, input, fragments, ranges);
		return parse;
	}
	/**
	Get a goto table entry @internal
	*/
	getGoto(state, term, loose = false) {
		let table = this.goto;
		if (term >= table[0]) return -1;
		for (let pos = table[term + 1];;) {
			let groupTag = table[pos++], last = groupTag & 1;
			let target = table[pos++];
			if (last && loose) return target;
			for (let end = pos + (groupTag >> 1); pos < end; pos++) if (table[pos] == state) return target;
			if (last) return -1;
		}
	}
	/**
	Check if this state has an action for a given terminal @internal
	*/
	hasAction(state, terminal) {
		let data = this.data;
		for (let set = 0; set < 2; set++) for (let i = this.stateSlot(state, set ? 2 : 1), next;; i += 3) {
			if ((next = data[i]) == 65535) {
				if (data[i + 1] == 1) next = data[i = pair(data, i + 2)];
				else if (data[i + 1] == 2) return pair(data, i + 2);
				else break;
			}
			if (next == terminal || next == 0) return pair(data, i + 1);
		}
		return 0;
	}
	/**
	@internal
	*/
	stateSlot(state, slot) {
		return this.states[state * 6 + slot];
	}
	/**
	@internal
	*/
	stateFlag(state, flag) {
		return (this.stateSlot(state, 0) & flag) > 0;
	}
	/**
	@internal
	*/
	validAction(state, action) {
		return !!this.allActions(state, (a) => a == action ? true : null);
	}
	/**
	@internal
	*/
	allActions(state, action) {
		let deflt = this.stateSlot(state, 4);
		let result = deflt ? action(deflt) : void 0;
		for (let i = this.stateSlot(state, 1); result == null; i += 3) {
			if (this.data[i] == 65535) {
				if (this.data[i + 1] == 1) i = pair(this.data, i + 2);
				else break;
			}
			result = action(pair(this.data, i + 1));
		}
		return result;
	}
	/**
	Get the states that can follow this one through shift actions or
	goto jumps. @internal
	*/
	nextStates(state) {
		let result = [];
		for (let i = this.stateSlot(state, 1);; i += 3) {
			if (this.data[i] == 65535) {
				if (this.data[i + 1] == 1) i = pair(this.data, i + 2);
				else break;
			}
			if ((this.data[i + 2] & 1) == 0) {
				let value = this.data[i + 1];
				if (!result.some((v, i) => i & 1 && v == value)) result.push(this.data[i], value);
			}
		}
		return result;
	}
	/**
	Configure the parser. Returns a new parser instance that has the
	given settings modified. Settings not provided in `config` are
	kept from the original parser.
	*/
	configure(config) {
		let copy = Object.assign(Object.create(LRParser.prototype), this);
		if (config.props) copy.nodeSet = this.nodeSet.extend(...config.props);
		if (config.top) {
			let info = this.topRules[config.top];
			if (!info) throw new RangeError(`Invalid top rule name ${config.top}`);
			copy.top = info;
		}
		if (config.tokenizers) copy.tokenizers = this.tokenizers.map((t) => {
			let found = config.tokenizers.find((r) => r.from == t);
			return found ? found.to : t;
		});
		if (config.specializers) {
			copy.specializers = this.specializers.slice();
			copy.specializerSpecs = this.specializerSpecs.map((s, i) => {
				let found = config.specializers.find((r) => r.from == s.external);
				if (!found) return s;
				let spec = Object.assign(Object.assign({}, s), { external: found.to });
				copy.specializers[i] = getSpecializer(spec);
				return spec;
			});
		}
		if (config.contextTracker) copy.context = config.contextTracker;
		if (config.dialect) copy.dialect = this.parseDialect(config.dialect);
		if (config.strict != null) copy.strict = config.strict;
		if (config.wrap) copy.wrappers = copy.wrappers.concat(config.wrap);
		if (config.bufferLength != null) copy.bufferLength = config.bufferLength;
		return copy;
	}
	/**
	Tells you whether any [parse wrappers](#lr.ParserConfig.wrap)
	are registered for this parser.
	*/
	hasWrappers() {
		return this.wrappers.length > 0;
	}
	/**
	Returns the name associated with a given term. This will only
	work for all terms when the parser was generated with the
	`--names` option. By default, only the names of tagged terms are
	stored.
	*/
	getName(term) {
		return this.termNames ? this.termNames[term] : String(term <= this.maxNode && this.nodeSet.types[term].name || term);
	}
	/**
	The eof term id is always allocated directly after the node
	types. @internal
	*/
	get eofTerm() {
		return this.maxNode + 1;
	}
	/**
	The type of top node produced by the parser.
	*/
	get topNode() {
		return this.nodeSet.types[this.top[1]];
	}
	/**
	@internal
	*/
	dynamicPrecedence(term) {
		let prec = this.dynamicPrecedences;
		return prec == null ? 0 : prec[term] || 0;
	}
	/**
	@internal
	*/
	parseDialect(dialect) {
		let values = Object.keys(this.dialects), flags = values.map(() => false);
		if (dialect) for (let part of dialect.split(" ")) {
			let id = values.indexOf(part);
			if (id >= 0) flags[id] = true;
		}
		let disabled = null;
		for (let i = 0; i < values.length; i++) if (!flags[i]) for (let j = this.dialects[values[i]], id; (id = this.data[j++]) != 65535;) (disabled || (disabled = new Uint8Array(this.maxTerm + 1)))[id] = 1;
		return new Dialect(dialect, flags, disabled);
	}
	/**
	Used by the output of the parser generator. Not available to
	user code. @hide
	*/
	static deserialize(spec) {
		return new LRParser(spec);
	}
};
function pair(data, off) {
	return data[off] | data[off + 1] << 16;
}
function findFinished(stacks) {
	let best = null;
	for (let stack of stacks) {
		let stopped = stack.p.stoppedAt;
		if ((stack.pos == stack.p.stream.end || stopped != null && stack.pos > stopped) && stack.p.parser.stateFlag(stack.state, 2) && (!best || best.score < stack.score)) best = stack;
	}
	return best;
}
function getSpecializer(spec) {
	if (spec.external) {
		let mask = spec.extend ? 1 : 0;
		return (value, stack) => spec.external(value, stack) << 1 | mask;
	}
	return spec.get;
}
let nextTagID = 0;
/**
Highlighting tags are markers that denote a highlighting category.
They are [associated](#highlight.styleTags) with parts of a syntax
tree by a language mode, and then mapped to an actual CSS style by
a [highlighter](#highlight.Highlighter).

Because syntax tree node types and highlight styles have to be
able to talk the same language, CodeMirror uses a mostly _closed_
[vocabulary](#highlight.tags) of syntax tags (as opposed to
traditional open string-based systems, which make it hard for
highlighting themes to cover all the tokens produced by the
various languages).

It _is_ possible to [define](#highlight.Tag^define) your own
highlighting tags for system-internal use (where you control both
the language package and the highlighter), but such tags will not
be picked up by regular highlighters (though you can derive them
from standard tags to allow highlighters to fall back to those).
*/
var Tag = class Tag {
	/**
	@internal
	*/
	constructor(name, set, base, modified) {
		this.name = name;
		this.set = set;
		this.base = base;
		this.modified = modified;
		/**
		@internal
		*/
		this.id = nextTagID++;
	}
	toString() {
		let { name } = this;
		for (let mod of this.modified) if (mod.name) name = `${mod.name}(${name})`;
		return name;
	}
	static define(nameOrParent, parent) {
		let name = typeof nameOrParent == "string" ? nameOrParent : "?";
		if (nameOrParent instanceof Tag) parent = nameOrParent;
		if (parent === null || parent === void 0 ? void 0 : parent.base) throw new Error("Can not derive from a modified tag");
		let tag = new Tag(name, [], null, []);
		tag.set.push(tag);
		if (parent) for (let t of parent.set) tag.set.push(t);
		return tag;
	}
	/**
	Define a tag _modifier_, which is a function that, given a tag,
	will return a tag that is a subtag of the original. Applying the
	same modifier to a twice tag will return the same value (`m1(t1)
	== m1(t1)`) and applying multiple modifiers will, regardless or
	order, produce the same tag (`m1(m2(t1)) == m2(m1(t1))`).
	
	When multiple modifiers are applied to a given base tag, each
	smaller set of modifiers is registered as a parent, so that for
	example `m1(m2(m3(t1)))` is a subtype of `m1(m2(t1))`,
	`m1(m3(t1)`, and so on.
	*/
	static defineModifier(name) {
		let mod = new Modifier(name);
		return (tag) => {
			if (tag.modified.indexOf(mod) > -1) return tag;
			return Modifier.get(tag.base || tag, tag.modified.concat(mod).sort((a, b) => a.id - b.id));
		};
	}
};
let nextModifierID = 0;
var Modifier = class Modifier {
	constructor(name) {
		this.name = name;
		this.instances = [];
		this.id = nextModifierID++;
	}
	static get(base, mods) {
		if (!mods.length) return base;
		let exists = mods[0].instances.find((t) => t.base == base && sameArray(mods, t.modified));
		if (exists) return exists;
		let set = [], tag = new Tag(base.name, set, base, mods);
		for (let m of mods) m.instances.push(tag);
		let configs = powerSet(mods);
		for (let parent of base.set) if (!parent.modified.length) for (let config of configs) set.push(Modifier.get(parent, config));
		return tag;
	}
};
function sameArray(a, b) {
	return a.length == b.length && a.every((x, i) => x == b[i]);
}
function powerSet(array) {
	let sets = [[]];
	for (let i = 0; i < array.length; i++) for (let j = 0, e = sets.length; j < e; j++) sets.push(sets[j].concat(array[i]));
	return sets.sort((a, b) => b.length - a.length);
}
/**
This function is used to add a set of tags to a language syntax
via [`NodeSet.extend`](#common.NodeSet.extend) or
[`LRParser.configure`](#lr.LRParser.configure).

The argument object maps node selectors to [highlighting
tags](#highlight.Tag) or arrays of tags.

Node selectors may hold one or more (space-separated) node paths.
Such a path can be a [node name](#common.NodeType.name), or
multiple node names (or `*` wildcards) separated by slash
characters, as in `"Block/Declaration/VariableName"`. Such a path
matches the final node but only if its direct parent nodes are the
other nodes mentioned. A `*` in such a path matches any parent,
but only a single level—wildcards that match multiple parents
aren't supported, both for efficiency reasons and because Lezer
trees make it rather hard to reason about what they would match.)

A path can be ended with `/...` to indicate that the tag assigned
to the node should also apply to all child nodes, even if they
match their own style (by default, only the innermost style is
used).

When a path ends in `!`, as in `Attribute!`, no further matching
happens for the node's child nodes, and the entire node gets the
given style.

In this notation, node names that contain `/`, `!`, `*`, or `...`
must be quoted as JSON strings.

For example:

```javascript
parser.configure({props: [
styleTags({
// Style Number and BigNumber nodes
"Number BigNumber": tags.number,
// Style Escape nodes whose parent is String
"String/Escape": tags.escape,
// Style anything inside Attributes nodes
"Attributes!": tags.meta,
// Add a style to all content inside Italic nodes
"Italic/...": tags.emphasis,
// Style InvalidString nodes as both `string` and `invalid`
"InvalidString": [tags.string, tags.invalid],
// Style the node named "/" as punctuation
'"/"': tags.punctuation
})
]})
```
*/
function styleTags(spec) {
	let byName = Object.create(null);
	for (let prop in spec) {
		let tags = spec[prop];
		if (!Array.isArray(tags)) tags = [tags];
		for (let part of prop.split(" ")) if (part) {
			let pieces = [], mode = 2, rest = part;
			for (let pos = 0;;) {
				if (rest == "..." && pos > 0 && pos + 3 == part.length) {
					mode = 1;
					break;
				}
				let m = /^"(?:[^"\\]|\\.)*?"|[^\/!]+/.exec(rest);
				if (!m) throw new RangeError("Invalid path: " + part);
				pieces.push(m[0] == "*" ? "" : m[0][0] == "\"" ? JSON.parse(m[0]) : m[0]);
				pos += m[0].length;
				if (pos == part.length) break;
				let next = part[pos++];
				if (pos == part.length && next == "!") {
					mode = 0;
					break;
				}
				if (next != "/") throw new RangeError("Invalid path: " + part);
				rest = part.slice(pos);
			}
			let last = pieces.length - 1, inner = pieces[last];
			if (!inner) throw new RangeError("Invalid path: " + part);
			byName[inner] = new Rule(tags, mode, last > 0 ? pieces.slice(0, last) : null).sort(byName[inner]);
		}
	}
	return ruleNodeProp.add(byName);
}
const ruleNodeProp = new NodeProp({ combine(a, b) {
	let cur, root, take;
	while (a || b) {
		if (!a || b && a.depth <= b.depth) {
			take = b;
			b = b.next;
		} else {
			take = a;
			a = a.next;
		}
		if (cur && cur.mode == take.mode && !take.context && !cur.context) continue;
		let copy = new Rule(take.tags, take.mode, take.context);
		if (cur) cur.next = copy;
		else root = copy;
		cur = copy;
	}
	return root;
} });
var Rule = class {
	constructor(tags, mode, context, next) {
		this.tags = tags;
		this.mode = mode;
		this.context = context;
		this.next = next;
	}
	get opaque() {
		return this.mode == 0;
	}
	get inherit() {
		return this.mode == 1;
	}
	sort(other) {
		if (!other || other.depth < this.depth) {
			this.next = other;
			return this;
		}
		other.next = this.sort(other.next);
		return other;
	}
	get depth() {
		return this.context ? this.context.length : 0;
	}
};
Rule.empty = new Rule([], 2, null);
/**
Define a [highlighter](#highlight.Highlighter) from an array of
tag/class pairs. Classes associated with more specific tags will
take precedence.
*/
function tagHighlighter(tags, options) {
	let map = Object.create(null);
	for (let style of tags) if (!Array.isArray(style.tag)) map[style.tag.id] = style.class;
	else for (let tag of style.tag) map[tag.id] = style.class;
	let { scope, all = null } = options || {};
	return {
		style: (tags) => {
			let cls = all;
			for (let tag of tags) for (let sub of tag.set) {
				let tagClass = map[sub.id];
				if (tagClass) {
					cls = cls ? cls + " " + tagClass : tagClass;
					break;
				}
			}
			return cls;
		},
		scope
	};
}
const t = Tag.define;
const comment = t();
const name = t();
const typeName = t(name);
const propertyName = t(name);
const literal = t();
const string = t(literal);
const number = t(literal);
const content = t();
const heading = t(content);
const keyword = t();
const operator = t();
const punctuation = t();
const bracket = t(punctuation);
const meta = t();
/**
The default set of highlighting [tags](#highlight.Tag).

This collection is heavily biased towards programming languages,
and necessarily incomplete. A full ontology of syntactic
constructs would fill a stack of books, and be impractical to
write themes for. So try to make do with this set. If all else
fails, [open an
issue](https://code.haverbeke.berlin/codemirror/dev/issues) to propose a
new tag, or [define](#highlight.Tag^define) a local custom tag for
your use case.

Note that it is not obligatory to always attach the most specific
tag possible to an element—if your grammar can't easily
distinguish a certain type of element (such as a local variable),
it is okay to style it as its more general variant (a variable).

For tags that extend some parent tag, the documentation links to
the parent.
*/
const tags = {
	/**
	A comment.
	*/
	comment,
	/**
	A line [comment](#highlight.tags.comment).
	*/
	lineComment: t(comment),
	/**
	A block [comment](#highlight.tags.comment).
	*/
	blockComment: t(comment),
	/**
	A documentation [comment](#highlight.tags.comment).
	*/
	docComment: t(comment),
	/**
	Any kind of identifier.
	*/
	name,
	/**
	The [name](#highlight.tags.name) of a variable.
	*/
	variableName: t(name),
	/**
	A type [name](#highlight.tags.name).
	*/
	typeName,
	/**
	A tag name (subtag of [`typeName`](#highlight.tags.typeName)).
	*/
	tagName: t(typeName),
	/**
	A property or field [name](#highlight.tags.name).
	*/
	propertyName,
	/**
	An attribute name (subtag of [`propertyName`](#highlight.tags.propertyName)).
	*/
	attributeName: t(propertyName),
	/**
	The [name](#highlight.tags.name) of a class.
	*/
	className: t(name),
	/**
	A label [name](#highlight.tags.name).
	*/
	labelName: t(name),
	/**
	A namespace [name](#highlight.tags.name).
	*/
	namespace: t(name),
	/**
	The [name](#highlight.tags.name) of a macro.
	*/
	macroName: t(name),
	/**
	A literal value.
	*/
	literal,
	/**
	A string [literal](#highlight.tags.literal).
	*/
	string,
	/**
	A documentation [string](#highlight.tags.string).
	*/
	docString: t(string),
	/**
	A character literal (subtag of [string](#highlight.tags.string)).
	*/
	character: t(string),
	/**
	An attribute value (subtag of [string](#highlight.tags.string)).
	*/
	attributeValue: t(string),
	/**
	A number [literal](#highlight.tags.literal).
	*/
	number,
	/**
	An integer [number](#highlight.tags.number) literal.
	*/
	integer: t(number),
	/**
	A floating-point [number](#highlight.tags.number) literal.
	*/
	float: t(number),
	/**
	A boolean [literal](#highlight.tags.literal).
	*/
	bool: t(literal),
	/**
	Regular expression [literal](#highlight.tags.literal).
	*/
	regexp: t(literal),
	/**
	An escape [literal](#highlight.tags.literal), for example a
	backslash escape in a string.
	*/
	escape: t(literal),
	/**
	A color [literal](#highlight.tags.literal).
	*/
	color: t(literal),
	/**
	A URL [literal](#highlight.tags.literal).
	*/
	url: t(literal),
	/**
	A language keyword.
	*/
	keyword,
	/**
	The [keyword](#highlight.tags.keyword) for the self or this
	object.
	*/
	self: t(keyword),
	/**
	The [keyword](#highlight.tags.keyword) for null.
	*/
	null: t(keyword),
	/**
	A [keyword](#highlight.tags.keyword) denoting some atomic value.
	*/
	atom: t(keyword),
	/**
	A [keyword](#highlight.tags.keyword) that represents a unit.
	*/
	unit: t(keyword),
	/**
	A modifier [keyword](#highlight.tags.keyword).
	*/
	modifier: t(keyword),
	/**
	A [keyword](#highlight.tags.keyword) that acts as an operator.
	*/
	operatorKeyword: t(keyword),
	/**
	A control-flow related [keyword](#highlight.tags.keyword).
	*/
	controlKeyword: t(keyword),
	/**
	A [keyword](#highlight.tags.keyword) that defines something.
	*/
	definitionKeyword: t(keyword),
	/**
	A [keyword](#highlight.tags.keyword) related to defining or
	interfacing with modules.
	*/
	moduleKeyword: t(keyword),
	/**
	An operator.
	*/
	operator,
	/**
	An [operator](#highlight.tags.operator) that dereferences something.
	*/
	derefOperator: t(operator),
	/**
	Arithmetic-related [operator](#highlight.tags.operator).
	*/
	arithmeticOperator: t(operator),
	/**
	Logical [operator](#highlight.tags.operator).
	*/
	logicOperator: t(operator),
	/**
	Bit [operator](#highlight.tags.operator).
	*/
	bitwiseOperator: t(operator),
	/**
	Comparison [operator](#highlight.tags.operator).
	*/
	compareOperator: t(operator),
	/**
	[Operator](#highlight.tags.operator) that updates its operand.
	*/
	updateOperator: t(operator),
	/**
	[Operator](#highlight.tags.operator) that defines something.
	*/
	definitionOperator: t(operator),
	/**
	Type-related [operator](#highlight.tags.operator).
	*/
	typeOperator: t(operator),
	/**
	Control-flow [operator](#highlight.tags.operator).
	*/
	controlOperator: t(operator),
	/**
	Program or markup punctuation.
	*/
	punctuation,
	/**
	[Punctuation](#highlight.tags.punctuation) that separates
	things.
	*/
	separator: t(punctuation),
	/**
	Bracket-style [punctuation](#highlight.tags.punctuation).
	*/
	bracket,
	/**
	Angle [brackets](#highlight.tags.bracket) (usually `<` and `>`
	tokens).
	*/
	angleBracket: t(bracket),
	/**
	Square [brackets](#highlight.tags.bracket) (usually `[` and `]`
	tokens).
	*/
	squareBracket: t(bracket),
	/**
	Parentheses (usually `(` and `)` tokens). Subtag of
	[bracket](#highlight.tags.bracket).
	*/
	paren: t(bracket),
	/**
	Braces (usually `{` and `}` tokens). Subtag of
	[bracket](#highlight.tags.bracket).
	*/
	brace: t(bracket),
	/**
	Content, for example plain text in XML or markup documents.
	*/
	content,
	/**
	[Content](#highlight.tags.content) that represents a heading.
	*/
	heading,
	/**
	A level 1 [heading](#highlight.tags.heading).
	*/
	heading1: t(heading),
	/**
	A level 2 [heading](#highlight.tags.heading).
	*/
	heading2: t(heading),
	/**
	A level 3 [heading](#highlight.tags.heading).
	*/
	heading3: t(heading),
	/**
	A level 4 [heading](#highlight.tags.heading).
	*/
	heading4: t(heading),
	/**
	A level 5 [heading](#highlight.tags.heading).
	*/
	heading5: t(heading),
	/**
	A level 6 [heading](#highlight.tags.heading).
	*/
	heading6: t(heading),
	/**
	A prose [content](#highlight.tags.content) separator (such as a horizontal rule).
	*/
	contentSeparator: t(content),
	/**
	[Content](#highlight.tags.content) that represents a list.
	*/
	list: t(content),
	/**
	[Content](#highlight.tags.content) that represents a quote.
	*/
	quote: t(content),
	/**
	[Content](#highlight.tags.content) that is emphasized.
	*/
	emphasis: t(content),
	/**
	[Content](#highlight.tags.content) that is styled strong.
	*/
	strong: t(content),
	/**
	[Content](#highlight.tags.content) that is part of a link.
	*/
	link: t(content),
	/**
	[Content](#highlight.tags.content) that is styled as code or
	monospace.
	*/
	monospace: t(content),
	/**
	[Content](#highlight.tags.content) that has a strike-through
	style.
	*/
	strikethrough: t(content),
	/**
	Inserted text in a change-tracking format.
	*/
	inserted: t(),
	/**
	Deleted text.
	*/
	deleted: t(),
	/**
	Changed text.
	*/
	changed: t(),
	/**
	An invalid or unsyntactic element.
	*/
	invalid: t(),
	/**
	Metadata or meta-instruction.
	*/
	meta,
	/**
	[Metadata](#highlight.tags.meta) that applies to the entire
	document.
	*/
	documentMeta: t(meta),
	/**
	[Metadata](#highlight.tags.meta) that annotates or adds
	attributes to a given syntactic element.
	*/
	annotation: t(meta),
	/**
	Processing instruction or preprocessor directive. Subtag of
	[meta](#highlight.tags.meta).
	*/
	processingInstruction: t(meta),
	/**
	[Modifier](#highlight.Tag^defineModifier) that indicates that a
	given element is being defined. Expected to be used with the
	various [name](#highlight.tags.name) tags.
	*/
	definition: Tag.defineModifier("definition"),
	/**
	[Modifier](#highlight.Tag^defineModifier) that indicates that
	something is constant. Mostly expected to be used with
	[variable names](#highlight.tags.variableName).
	*/
	constant: Tag.defineModifier("constant"),
	/**
	[Modifier](#highlight.Tag^defineModifier) used to indicate that
	a [variable](#highlight.tags.variableName) or [property
	name](#highlight.tags.propertyName) is being called or defined
	as a function.
	*/
	function: Tag.defineModifier("function"),
	/**
	[Modifier](#highlight.Tag^defineModifier) that can be applied to
	[names](#highlight.tags.name) to indicate that they belong to
	the language's standard environment.
	*/
	standard: Tag.defineModifier("standard"),
	/**
	[Modifier](#highlight.Tag^defineModifier) that indicates a given
	[names](#highlight.tags.name) is local to some scope.
	*/
	local: Tag.defineModifier("local"),
	/**
	A generic variant [modifier](#highlight.Tag^defineModifier) that
	can be used to tag language-specific alternative variants of
	some common tag. It is recommended for themes to define special
	forms of at least the [string](#highlight.tags.string) and
	[variable name](#highlight.tags.variableName) tags, since those
	come up a lot.
	*/
	special: Tag.defineModifier("special")
};
for (let name in tags) {
	let val = tags[name];
	if (val instanceof Tag) val.name = name;
}
tagHighlighter([
	{
		tag: tags.link,
		class: "tok-link"
	},
	{
		tag: tags.heading,
		class: "tok-heading"
	},
	{
		tag: tags.emphasis,
		class: "tok-emphasis"
	},
	{
		tag: tags.strong,
		class: "tok-strong"
	},
	{
		tag: tags.keyword,
		class: "tok-keyword"
	},
	{
		tag: tags.atom,
		class: "tok-atom"
	},
	{
		tag: tags.bool,
		class: "tok-bool"
	},
	{
		tag: tags.url,
		class: "tok-url"
	},
	{
		tag: tags.labelName,
		class: "tok-labelName"
	},
	{
		tag: tags.inserted,
		class: "tok-inserted"
	},
	{
		tag: tags.deleted,
		class: "tok-deleted"
	},
	{
		tag: tags.literal,
		class: "tok-literal"
	},
	{
		tag: tags.string,
		class: "tok-string"
	},
	{
		tag: tags.number,
		class: "tok-number"
	},
	{
		tag: [
			tags.regexp,
			tags.escape,
			tags.special(tags.string)
		],
		class: "tok-string2"
	},
	{
		tag: tags.variableName,
		class: "tok-variableName"
	},
	{
		tag: tags.local(tags.variableName),
		class: "tok-variableName tok-local"
	},
	{
		tag: tags.definition(tags.variableName),
		class: "tok-variableName tok-definition"
	},
	{
		tag: tags.special(tags.variableName),
		class: "tok-variableName2"
	},
	{
		tag: tags.definition(tags.propertyName),
		class: "tok-propertyName tok-definition"
	},
	{
		tag: tags.typeName,
		class: "tok-typeName"
	},
	{
		tag: tags.namespace,
		class: "tok-namespace"
	},
	{
		tag: tags.className,
		class: "tok-className"
	},
	{
		tag: tags.macroName,
		class: "tok-macroName"
	},
	{
		tag: tags.propertyName,
		class: "tok-propertyName"
	},
	{
		tag: tags.operator,
		class: "tok-operator"
	},
	{
		tag: tags.comment,
		class: "tok-comment"
	},
	{
		tag: tags.meta,
		class: "tok-meta"
	},
	{
		tag: tags.invalid,
		class: "tok-invalid"
	},
	{
		tag: tags.punctuation,
		class: "tok-punctuation"
	}
]);
const noSemi = 317;
const noSemiType = 318;
const incdec = 1;
const incdecPrefix = 2;
const questionDot = 3;
const JSXStartTag = 4;
const insertSemi = 319;
const spaces = 321;
const newline = 322;
const LineComment = 5;
const BlockComment = 6;
const Dialect_jsx = 0;
const space = [
	9,
	10,
	11,
	12,
	13,
	32,
	133,
	160,
	5760,
	8192,
	8193,
	8194,
	8195,
	8196,
	8197,
	8198,
	8199,
	8200,
	8201,
	8202,
	8232,
	8233,
	8239,
	8287,
	12288
];
const braceR = 125;
const semicolon = 59;
const slash = 47;
const star = 42;
const plus = 43;
const minus = 45;
const lt = 60;
const comma = 44;
const question = 63;
const dot = 46;
const bracketL = 91;
const trackNewline = new ContextTracker({
	start: false,
	shift(context, term) {
		return term == LineComment || term == BlockComment || term == spaces ? context : term == newline;
	},
	strict: false
});
const insertSemicolon = new ExternalTokenizer((input, stack) => {
	let { next } = input;
	if (next == braceR || next == -1 || stack.context) input.acceptToken(insertSemi);
}, {
	contextual: true,
	fallback: true
});
const noSemicolon = new ExternalTokenizer((input, stack) => {
	let { next } = input, after;
	if (space.indexOf(next) > -1) return;
	if (next == slash && ((after = input.peek(1)) == slash || after == star)) return;
	if (next != braceR && next != semicolon && next != -1 && !stack.context) input.acceptToken(noSemi);
}, { contextual: true });
const noSemicolonType = new ExternalTokenizer((input, stack) => {
	if (input.next == bracketL && !stack.context) input.acceptToken(noSemiType);
}, { contextual: true });
const operatorToken = new ExternalTokenizer((input, stack) => {
	let { next } = input;
	if (next == plus || next == minus) {
		input.advance();
		if (next == input.next) {
			input.advance();
			let mayPostfix = !stack.context && stack.canShift(incdec);
			input.acceptToken(mayPostfix ? incdec : incdecPrefix);
		}
	} else if (next == question && input.peek(1) == dot) {
		input.advance();
		input.advance();
		if (input.next < 48 || input.next > 57) input.acceptToken(questionDot);
	}
}, { contextual: true });
function identifierChar(ch, start) {
	return ch >= 65 && ch <= 90 || ch >= 97 && ch <= 122 || ch == 95 || ch >= 192 || !start && ch >= 48 && ch <= 57;
}
const jsx = new ExternalTokenizer((input, stack) => {
	if (input.next != lt || !stack.dialectEnabled(Dialect_jsx)) return;
	input.advance();
	if (input.next == slash) return;
	let back = 0;
	while (space.indexOf(input.next) > -1) {
		input.advance();
		back++;
	}
	if (identifierChar(input.next, true)) {
		input.advance();
		back++;
		while (identifierChar(input.next, false)) {
			input.advance();
			back++;
		}
		while (space.indexOf(input.next) > -1) {
			input.advance();
			back++;
		}
		if (input.next == comma) return;
		for (let i = 0;; i++) {
			if (i == 7) {
				if (!identifierChar(input.next, true)) return;
				break;
			}
			if (input.next != "extends".charCodeAt(i)) break;
			input.advance();
			back++;
		}
	}
	input.acceptToken(JSXStartTag, -back);
});
const jsHighlight = styleTags({
	"get set async static": tags.modifier,
	"for while do if else switch try catch finally return throw break continue default case defer": tags.controlKeyword,
	"in of await yield void typeof delete instanceof as satisfies": tags.operatorKeyword,
	"let var const using function class extends": tags.definitionKeyword,
	"import export from": tags.moduleKeyword,
	"with debugger new": tags.keyword,
	TemplateString: tags.special(tags.string),
	super: tags.atom,
	BooleanLiteral: tags.bool,
	this: tags.self,
	null: tags.null,
	Star: tags.modifier,
	VariableName: tags.variableName,
	"CallExpression/VariableName TaggedTemplateExpression/VariableName": tags.function(tags.variableName),
	VariableDefinition: tags.definition(tags.variableName),
	Label: tags.labelName,
	PropertyName: tags.propertyName,
	PrivatePropertyName: tags.special(tags.propertyName),
	"CallExpression/MemberExpression/PropertyName": tags.function(tags.propertyName),
	"FunctionDeclaration/VariableDefinition": tags.function(tags.definition(tags.variableName)),
	"ClassDeclaration/VariableDefinition": tags.definition(tags.className),
	"NewExpression/VariableName": tags.className,
	PropertyDefinition: tags.definition(tags.propertyName),
	PrivatePropertyDefinition: tags.definition(tags.special(tags.propertyName)),
	UpdateOp: tags.updateOperator,
	"LineComment Hashbang": tags.lineComment,
	BlockComment: tags.blockComment,
	Number: tags.number,
	String: tags.string,
	Escape: tags.escape,
	ArithOp: tags.arithmeticOperator,
	LogicOp: tags.logicOperator,
	BitOp: tags.bitwiseOperator,
	CompareOp: tags.compareOperator,
	RegExp: tags.regexp,
	Equals: tags.definitionOperator,
	Arrow: tags.function(tags.punctuation),
	": Spread": tags.punctuation,
	"( )": tags.paren,
	"[ ]": tags.squareBracket,
	"{ }": tags.brace,
	"InterpolationStart InterpolationEnd": tags.special(tags.brace),
	".": tags.derefOperator,
	", ;": tags.separator,
	"@": tags.meta,
	TypeName: tags.typeName,
	TypeDefinition: tags.definition(tags.typeName),
	"type enum interface implements namespace module declare": tags.definitionKeyword,
	"abstract global Privacy readonly override": tags.modifier,
	"is keyof unique infer asserts": tags.operatorKeyword,
	JSXAttributeValue: tags.attributeValue,
	JSXText: tags.content,
	"JSXStartTag JSXStartCloseTag JSXSelfCloseEndTag JSXEndTag": tags.angleBracket,
	"JSXIdentifier JSXNameSpacedName": tags.tagName,
	"JSXAttribute/JSXIdentifier JSXAttribute/JSXNameSpacedName": tags.attributeName,
	"JSXBuiltin/JSXIdentifier": tags.standard(tags.tagName)
});
const spec_identifier = {
	__proto__: null,
	export: 20,
	as: 25,
	from: 33,
	default: 36,
	async: 41,
	function: 42,
	in: 52,
	out: 55,
	const: 56,
	extends: 60,
	this: 64,
	true: 72,
	false: 72,
	null: 84,
	void: 88,
	typeof: 92,
	super: 108,
	new: 142,
	delete: 154,
	yield: 163,
	await: 167,
	class: 172,
	public: 237,
	private: 237,
	protected: 237,
	readonly: 239,
	instanceof: 258,
	satisfies: 261,
	import: 294,
	keyof: 351,
	unique: 355,
	infer: 361,
	asserts: 397,
	is: 399,
	abstract: 419,
	implements: 421,
	type: 423,
	let: 426,
	var: 428,
	using: 431,
	interface: 437,
	enum: 441,
	namespace: 447,
	module: 449,
	declare: 453,
	global: 457,
	defer: 473,
	for: 478,
	of: 487,
	while: 490,
	with: 494,
	do: 498,
	if: 502,
	else: 504,
	switch: 508,
	case: 514,
	try: 520,
	catch: 524,
	finally: 528,
	return: 532,
	throw: 536,
	break: 540,
	continue: 544,
	debugger: 548
};
const spec_word = {
	__proto__: null,
	async: 129,
	get: 131,
	set: 133,
	declare: 195,
	public: 197,
	private: 197,
	protected: 197,
	static: 199,
	abstract: 201,
	override: 203,
	readonly: 209,
	accessor: 211,
	new: 403
};
const spec_LessThan = {
	__proto__: null,
	"<": 193
};
const parser = LRParser.deserialize({
	version: 14,
	states: "$GSQ%TQlOOO%[QlOOO'_QpOOP(lO`OOO*zQ!0MxO'#CiO+RO#tO'#CjO+aO&jO'#CjO+oO#@ItO'#DaO.QQlO'#DgO.bQlO'#DrO%[QlO'#DzO0fQlO'#ESOOQ!0Lf'#E['#E[O1PQ`O'#EXOOQO'#Ep'#EpOOQO'#Im'#ImO1XQ`O'#GtO1dQ`O'#EoO1iQ`O'#EoO3hQ!0MxO'#JsO6[Q!0MxO'#JtO6uQ`O'#F^O6zQ,UO'#FuOOQ!0Lf'#Fg'#FgO7VO7dO'#FgO9XQMhO'#F}O9`Q`O'#F|OOQ!0Lf'#Jt'#JtOOQ!0Lb'#Js'#JsO9eQ`O'#GxOOQ['#K`'#K`O9pQ`O'#IZO9uQ!0LrO'#I[OOQ['#Ja'#JaOOQ['#I`'#I`Q`QlOOQ`QlOOO9}Q!L^O'#DvO:UQlO'#EOO:]QlO'#EQO9kQ`O'#GtO:dQMhO'#CoO:rQ`O'#EnO:}Q`O'#EzO;hQMhO'#FfO;xQ`O'#GtOOQO'#Ka'#KaO;}Q`O'#KaO<]Q`O'#G|O<]Q`O'#G}O<]Q`O'#HPO9kQ`O'#HSO=SQ`O'#HVO>kQ`O'#CeO>{Q`O'#HdO?TQ`O'#HjO?TQ`O'#HlO`QlO'#HnO?TQ`O'#HpO?TQ`O'#HsO?YQ`O'#HyO?_Q!0LsO'#IPO%[QlO'#IRO?jQ!0LsO'#ITO?uQ!0LsO'#IVO9uQ!0LrO'#IXO@QQ!0MxO'#CiOASQpO'#DlQOQ`OOO%[QlO'#EQOAjQ`O'#ETO:dQMhO'#EnOAuQ`O'#EnOBQQ!bO'#FfOOQ['#Cg'#CgOOQ!0Lb'#Dq'#DqOOQ!0Lb'#Jw'#JwO%[QlO'#JwOOQO'#Jz'#JzOOQO'#Ii'#IiOCQQpO'#EgOOQ!0Lb'#Ef'#EfOOQ!0Lb'#KO'#KOOC|Q!0MSO'#EgODWQpO'#EWOOQO'#Jy'#JyODlQpO'#JzOEyQpO'#EWODWQpO'#EgPFWO&2DjO'#CbPOOO)CEO)CEOOOOO'#Ia'#IaOFcO#tO,59UOOQ!0Lh,59U,59UOOOO'#Ib'#IbOFqO&jO,59UOGPQ!L^O'#DcOOOO'#Id'#IdOGWO#@ItO,59{OOQ!0Lf,59{,59{OGfQlO'#IeOGyQ`O'#JuOIxQ!fO'#JuO+}QlO'#JuOJPQ`O,5:ROJgQ`O'#EpOJtQ`O'#KUOKPQ`O'#KTOKPQ`O'#KTOKXQ`O,5;^OK^Q`O'#KSOOQ!0Ln,5:^,5:^OKeQlO,5:^OMcQ!0MxO,5:fONSQ`O,5:nONmQ!0LrO'#KRONtQ`O'#KQO9eQ`O'#KQO! YQ`O'#KQO! bQ`O,5;]O! gQ`O'#KQO!#lQ!fO'#JtOOQ!0Lh'#Ci'#CiO%[QlO'#ESO!$[Q!fO,5:sOOQS'#J{'#J{OOQO-E<k-E<kO9kQ`O,5=`O!$rQ`O,5=`O!$wQlO,5;ZO!&zQMhO'#EkO!(eQ`O,5;ZO!(jQlO'#DyO!(tQpO,5;eO!(|QpO,5;eO%[QlO,5;eOOQ['#FU'#FUOOQ['#FW'#FWO%[QlO,5;fO%[QlO,5;fO%[QlO,5;fO%[QlO,5;fO%[QlO,5;fO%[QlO,5;fO%[QlO,5;fO%[QlO,5;fO%[QlO,5;fO%[QlO,5;fOOQ['#F['#F[O!)[QlO,5;uOOQ!0Lf,5;z,5;zOOQ!0Lf,5;{,5;{OOQ!0Lf,5;},5;}O%[QlO'#IqO!+_Q!0LrO,5<jO%[QlO,5;fO!&zQMhO,5;fO!+|QMhO,5;fO!-nQMhO'#E^O%[QlO,5;xOOQ!0Lf,5;|,5;|O!-uQ,UO'#FkO!.rQ,UO'#KYO!.^Q,UO'#KYO!.yQ,UO'#KYOOQO'#KY'#KYO!/_Q,UO,5<TOOOW,5<a,5<aO!/pQlO'#FwOOOW'#Ip'#IpO7VO7dO,5<RO!/wQ,UO'#FyOOQ!0Lf,5<R,5<RO!0hQ$IUO'#CyOOQ!0Lh'#C}'#C}O!0{O#@ItO'#DRO!1iQMjO,5<fO!1pQ`O,5<iO!3YQ(CWO'#GYO!3jQ`O'#GZO!3oQ`O'#GZO!5_Q(CWO'#G_O!6dQpO'#GcOOQO'#Go'#GoO!,TQMhO'#GnOOQO'#Gq'#GqO!,TQMhO'#GpO!7VQ$IUO'#JmOOQ!0Lh'#Jm'#JmO!7aQ`O'#JlO!7oQ`O'#JkO!7wQ`O'#CuOOQ!0Lh'#C{'#C{O!8YQ`O'#C}OOQ!0Lh'#DV'#DVOOQ!0Lh'#DX'#DXO!8_Q`O,5<fO1SQ`O'#DZO!,TQMhO'#GQO!,TQMhO'#GSO!8gQ`O'#GUO!8lQ`O'#GVO!3oQ`O'#G]O!,TQMhO'#GbO<]Q`O'#JlO!8qQ`O'#EqO!9`Q`O,5<hOOQ!0Lb'#Cr'#CrO!9hQ`O'#ErO!:bQpO'#EsOOQ!0Lb'#KS'#KSO!:iQ!0LrO'#KbO9uQ!0LrO,5=dO`QlO,5>uOOQ['#Ji'#JiOOQ[,5>v,5>vOOQ[-E<^-E<^O!<hQ!0MxO,5:bO!=[QpO,5:`O!?WQ!0MxO,5:jO%[QlO,5:jO!AnQ!0MxO,5:lOOQO,5@{,5@{O!B_QMhO,5=`O!BmQ!0LrO'#JjO9`Q`O'#JjO!COQ!0LrO,59ZO!CZQpO,59ZO!CcQMhO,59ZO:dQMhO,59ZO!CnQ`O,5;ZO!CvQ`O'#HcO!D[Q`O'#KeO%[QlO,5<OO!=[QpO,5<QO!DdQ`O,5={O!DiQ`O,5={O!DnQ`O,5={O!D|Q`O,5={O9uQ!0LrO,5={O<]Q`O,5=kOOQO'#Cy'#CyO!ETQpO,5=hO!E]QMhO,5=iO!EhQ`O,5=kO!EmQ!bO,5=nO!EuQ`O'#KaO?YQ`O'#HXO9kQ`O'#HZO!EzQ`O'#HZO:dQMhO'#H]O!FPQ`O'#H]OOQ[,5=q,5=qO!FUQ`O'#H^O!FgQ`O'#CoO!FlQ`O,59PO!FvQ`O,59PO!H{QlO,59POOQ[,59P,59PO!I]Q!0LrO,59PO%[QlO,59PO!KhQlO'#HfOOQ['#Hg'#HgOOQ['#Hh'#HhO`QlO,5>OO!LOQ`O,5>OO`QlO,5>UO`QlO,5>WO!LTQ`O,5>YO`QlO,5>[O!LYQ`O,5>_O!L_QlO,5>eOOQ[,5>k,5>kO%[QlO,5>kO9uQ!0LrO,5>mOOQ[,5>o,5>oO#!iQ`O,5>oOOQ[,5>q,5>qO#!iQ`O,5>qOOQ[,5>s,5>sO##VQpO'#D_O%[QlO'#JwO##aQpO'#JwO##{QpO'#DmO#$^QpO'#DmO#&oQlO'#DmO#&vQ`O'#JvO#'OQ`O,5:WO#'TQ`O'#EtO#'`Q`O'#EtO#'eQ`O'#KVO#'mQ`O,5;_O#'rQpO'#DmO#(PQpO'#EVOOQ!0Lf,5:o,5:oO%[QlO,5:oO#(WQ`O,5:oO?YQ`O,5;YO!CZQpO,5;YO!CcQMhO,5;YO:dQMhO,5;YO#(`Q`O,5@cO#(eQ07dO,5:sOOQO-E<g-E<gO#)kQ!0MSO,5;RODWQpO,5:rO#)uQpO,5:rODWQpO,5;RO!COQ!0LrO,5:rOOQ!0Lb'#Ej'#EjOOQO,5;R,5;RO%[QlO,5;RO#*SQ!0LrO,5;RO#*_Q!0LrO,5;RO!CZQpO,5:rOOQO,5;X,5;XO#*mQ!0LrO,5;RPOOO'#I_'#I_P#+RO&2DjO,58|POOO,58|,58|OOOO-E<_-E<_OOQ!0Lh1G.p1G.pOOOO-E<`-E<`OOOO,59},59}O#+^Q!bO,59}OOOO-E<b-E<bOOQ!0Lf1G/g1G/gO#+cQ!fO,5?PO+}QlO,5?POOQO,5?V,5?VO#+mQlO'#IeOOQO-E<c-E<cO#+zQ`O,5@aO#,SQ!fO,5@aO#,ZQ`O,5@oOOQ!0Lf1G/m1G/mO%[QlO,5@pO#,cQ`O'#IkOOQO-E<i-E<iO#,ZQ`O,5@oOOQ!0Lb1G0x1G0xOOQ!0Ln1G/x1G/xOOQ!0Ln1G0Y1G0YO%[QlO,5@mO#,wQ!0LrO,5@mO#-YQ!0LrO,5@mO#-aQ`O,5@lO9eQ`O,5@lO#-iQ`O,5@lO#-wQ`O'#InO#-aQ`O,5@lOOQ!0Lb1G0w1G0wO!(tQpO,5:uO!)PQpO,5:uOOQS,5:w,5:wO#.iQdO,5:wO#.qQMhO1G2zO9kQ`O1G2zOOQ!0Lf1G0u1G0uO#/PQ!0MxO1G0uO#0UQ!0MvO,5;VOOQ!0Lh'#GX'#GXO#0rQ!0MzO'#JmO!$wQlO1G0uO#2}Q!fO'#JxO%[QlO'#JxO#3XQ`O,5:eOOQ!0Lh'#D_'#D_OOQ!0Lf1G1P1G1PO%[QlO1G1POOQ!0Lf1G1g1G1gO#3^Q`O1G1PO#5rQ!0MxO1G1QO#5yQ!0MxO1G1QO#8aQ!0MxO1G1QO#8hQ!0MxO1G1QO#;OQ!0MxO1G1QO#=fQ!0MxO1G1QO#=mQ!0MxO1G1QO#=tQ!0MxO1G1QO#@[Q!0MxO1G1QO#@cQ!0MxO1G1QO#BpQ?MtO'#CiO#DkQ?MtO1G1aO#DrQ?MtO'#JtO#EVQ!0MxO,5?]OOQ!0Lb-E<o-E<oO#GdQ!0MxO1G1QO#HaQ!0MzO1G1QOOQ!0Lf1G1Q1G1QO#IdQMjO'#J}O#InQ`O,5:xO#IsQ!0MxO1G1dO#JgQ,UO,5<XO#JoQ,UO,5<YO#JwQ,UO'#FpO#K`Q`O'#FoOOQO'#KZ'#KZOOQO'#Io'#IoO#KeQ,UO1G1oOOQ!0Lf1G1o1G1oOOOW1G1z1G1zO#KvQ?MtO'#JsO#LQQ`O,5<cO!)[QlO,5<cOOOW-E<n-E<nOOQ!0Lf1G1m1G1mO#LVQpO'#KYOOQ!0Lf,5<e,5<eO#L_QpO,5<eO#LdQMhO'#DTOOOO'#Ic'#IcO#LkO#@ItO,59mOOQ!0Lh,59m,59mO%[QlO1G2QO!8lQ`O'#IsO#LvQ`O,5<{OOQ!0Lh,5<x,5<xO!,TQMhO'#IvO#MdQMjO,5=YO!,TQMhO'#IxO#NVQMjO,5=[O!&zQMhO,5=^OOQO1G2T1G2TO#NaQ!dO'#CrO#NtQ(CWO'#ErO$ |QpO'#GcO$!dQ!dO,5<tO$!kQ`O'#K]O9eQ`O'#K]O$!yQ`O,5<vO$#aQ!dO'#C{O!,TQMhO,5<uO$#kQ`O'#G[O$$PQ`O,5<uO$$UQ!dO'#GXO$$cQ!dO'#K^O$$mQ`O'#K^O!&zQMhO'#K^O$$rQ`O,5<yO$$wQlO'#JwO$%RQpO'#GdO#$^QpO'#GdO$%dQ`O'#GhO!3oQ`O'#GlO$%iQ!0LrO'#IuO$%tQpO,5<}OOQ!0Lp,5<},5<}O$%{QpO'#GdO$&YQpO'#GeO$&kQpO'#GeO$&pQMjO,5=YO$'QQMjO,5=[OOQ!0Lh,5=_,5=_O!,TQMhO,5@WO!,TQMhO,5@WO$'bQ`O'#IzO$'vQ`O,5@VO$(OQ`O,59aOOQ!0Lh,59i,59iO$(TQ`O,5@WO$)TQ$IYO,59uOOQ!0Lh'#Jq'#JqO$)vQMjO,5<lO$*iQMjO,5<nO@zQ`O,5<pOOQ!0Lh,5<q,5<qO$*sQ`O,5<wO$*xQMjO,5<|O$+YQ`O'#KQO!$wQlO1G2SO$+_Q`O1G2SO9eQ`O'#KTO$+dQ`O'#D_O9eQ`O'#EtO%[QlO'#EtO9eQ`O'#I|O$+rQ!0LrO,5@|OOQ[1G3O1G3OOOQ[1G4a1G4aOOQ!0Lf1G/|1G/|OOQ!0Lf1G/z1G/zO$-tQ!0MxO1G0UOOQ[1G2z1G2zO!&zQMhO1G2zO%[QlO1G2zO#.tQ`O1G2zO$/xQMhO'#EkOOQ!0Lb,5@U,5@UO$0VQ!0LrO,5@UOOQ[1G.u1G.uO!COQ!0LrO1G.uO!CZQpO1G.uO!CcQMhO1G.uO$0hQ`O1G0uO$0mQ`O'#CiO$0xQ`O'#KfO$1QQ`O,5=}O$1VQ`O'#KfO$1[Q`O'#KfO$1jQ`O'#JSO$1xQ`O,5APO$2QQ!fO1G1jOOQ!0Lf1G1l1G1lO9kQ`O1G3gO@zQ`O1G3gO$2XQ`O1G3gO$2^Q`O1G3gO!DnQ`O1G3gO9uQ!0LrO1G3gOOQ[1G3g1G3gO!EhQ`O1G3VO!&zQMhO1G3SO$2cQ`O1G3SOOQ[1G3T1G3TO!&zQMhO1G3TO$2hQ`O1G3TO$2pQpO'#HROOQ[1G3V1G3VO!6_QpO'#JOO!EmQ!bO1G3YOOQ[1G3Y1G3YOOQ[,5=s,5=sO$2xQMhO,5=uO9kQ`O,5=uO$%dQ`O,5=wO9`Q`O,5=wO!CZQpO,5=wO!CcQMhO,5=wO:dQMhO,5=wO$3WQ`O'#KdO$3cQ`O,5=xOOQ[1G.k1G.kO$3hQ!0LrO1G.kO@zQ`O1G.kO$3sQ`O1G.kO9uQ!0LrO1G.kO$5{Q!fO,5ARO$6YQ`O,5ARO9eQ`O,5ARO$6eQlO,5>QO$6lQ`O,5>QOOQ[1G3j1G3jO`QlO1G3jOOQ[1G3p1G3pOOQ[1G3r1G3rO?TQ`O1G3tO$6qQlO1G3vO$:uQlO'#HuOOQ[1G3y1G3yO$;SQ`O'#H{O?YQ`O'#H}OOQ[1G4P1G4PO$;[QlO1G4PO9uQ!0LrO1G4VOOQ[1G4X1G4XOOQ!0Lb'#G`'#G`O9uQ!0LrO1G4ZO9uQ!0LrO1G4]O$?cQ`O,5@cO9eQ`O,5;`O?YQ`O,5:XO!)[QlO,5:XO!CZQpO,5:XO$?hQ?MtO,5:XOOQO,5;`,5;`O$?rQpO'#IfO$@YQ`O,5@bOOQ!0Lf1G/r1G/rO!)[QlO,5;`O$@bQpO'#IlO$@lQ`O,5@qOOQ!0Lb1G0y1G0yO#$^QpO,5:XOOQO'#Ih'#IhO$@tQpO,5:qOOQ!0Ln,5:q,5:qO#(ZQ`O1G0ZOOQ!0Lf1G0Z1G0ZO%[QlO1G0ZOOQ!0Lf1G0t1G0tO?YQ`O1G0tO!CZQpO1G0tO!CcQMhO1G0tOOQ!0Lb1G5}1G5}O!COQ!0LrO1G0^OOQO1G0m1G0mO%[QlO1G0mO$@{Q!0LrO1G0mO$AWQ!0LrO1G0mO!CZQpO1G0^ODWQpO1G0^O$AfQ!0LrO1G0mOOQO1G0^1G0^O$AzQ!0MxO1G0mPOOO-E<]-E<]POOO1G.h1G.hOOOO1G/i1G/iO$BUQ!bO,5<jO$B^Q!fO1G4kOOQO1G4q1G4qO%[QlO,5?PO$BhQ`O1G5{O$BpQ`O1G6ZO$BxQ!fO1G6[O9eQ`O,5?VO$CSQ!0MxO1G6XO%[QlO1G6XO$CdQ!0LrO1G6XO$CuQ`O1G6WO$CuQ`O1G6WO9eQ`O1G6WO$C}Q`O,5?YO9eQ`O,5?YOOQO,5?Y,5?YO$DcQ`O,5?YO$+YQ`O,5?YOOQO-E<l-E<lOOQS1G0a1G0aOOQS1G0c1G0cO#.lQ`O1G0cOOQ[7+(f7+(fO!&zQMhO7+(fO%[QlO7+(fO$DqQ`O7+(fO$D|QMhO7+(fO$E[Q!0MzO,5=YO$GgQ!0MzO,5=[O$IrQ!0MzO,5=YO$LTQ!0MzO,5=[O$NfQ!0MzO,59uO%!kQ!0MzO,5<lO%$vQ!0MzO,5<nO%'RQ!0MzO,5<|OOQ!0Lf7+&a7+&aO%)dQ!0MxO7+&aO%*WQlO'#IgO%*eQ`O,5@dO%*mQ!fO,5@dOOQ!0Lf1G0P1G0PO%*wQ`O7+&kOOQ!0Lf7+&k7+&kO%*|Q?MtO,5:fO%[QlO7+&{O%+WQ?MtO,5:bO%+eQ?MtO,5:jO%+oQ?MtO,5:lO%+yQMhO'#IjO%,TQ`O,5@iOOQ!0Lh1G0d1G0dOOQO1G1s1G1sOOQO1G1t1G1tO%,]Q!jO,5<[O!)[QlO,5<ZOOQO-E<m-E<mOOQ!0Lf7+'Z7+'ZOOOW7+'f7+'fOOOW1G1}1G1}O%,hQ`O1G1}OOQ!0Lf1G2P1G2POOOO,59o,59oO%,mQ!dO,59oOOOO-E<a-E<aOOQ!0Lh1G/X1G/XO%,tQ!0MxO7+'lOOQ!0Lh,5?_,5?_O%-hQMhO1G2gP%-oQ`O'#IsPOQ!0Lh-E<q-E<qO%.]QMjO,5?bOOQ!0Lh-E<t-E<tO%/OQMjO,5?dOOQ!0Lh-E<v-E<vO%/YQ!dO1G2xO%/aQ!dO'#CrO%/wQMhO'#KTO$$wQlO'#JwOOQ!0Lh1G2`1G2`O%0RQ`O'#IrO%0jQ`O,5@wO%0jQ`O,5@wO%0rQ`O,5@wO%0}Q`O,5@wOOQO1G2b1G2bO%1]QMjO1G2aO$+YQ`O'#K]O!,TQMhO1G2aO%1mQ(CWO'#ItO%1zQ`O,5@xO!&zQMhO,5@xO%2SQ!dO,5@xOOQ!0Lh1G2e1G2eO%4dQ!fO'#CiO%4nQ`O,5=QOOQ!0Lb,5=O,5=OO%4vQpO,5=OOOQ!0Lb,5=P,5=POCwQ`O,5=OO%5RQpO,5=OOOQ!0Lb,5=S,5=SO$+YQ`O,5=WOOQO,5?a,5?aOOQO-E<s-E<sOOQ!0Lp1G2i1G2iO#$^QpO,5=OO$$wQlO,5=QO%5aQ`O,5=PO%5lQpO,5=PO!,TQMhO'#IvO%6fQMjO1G2tO!,TQMhO'#IxO%7XQMjO1G2vO%7cQMjO1G5rO%7mQMjO1G5rOOQO,5?f,5?fOOQO-E<x-E<xOOQO1G.{1G.{O!,TQMhO1G5rO!,TQMhO1G5rO!=[QpO,59wO%[QlO,59wOOQ!0Lh,5<k,5<kO%7zQ`O1G2[O!,TQMhO1G2cO%8PQ!0MxO7+'nOOQ!0Lf7+'n7+'nO!$wQlO7+'nO%8sQ`O,5;`OOQ!0Lb,5?h,5?hOOQ!0Lb-E<z-E<zO%8xQ!dO'#K_O#(ZQ`O7+(fO4UQ!fO7+(fO$DtQ`O7+(fO%9SQ!0MvO'#CiO%9gQ!0MvO,5=TO%9zQ`O,5=TO%:SQ`O,5=TOOQ!0Lb1G5p1G5pOOQ[7+$a7+$aO!COQ!0LrO7+$aO!CZQpO7+$aO!$wQlO7+&aO%:XQ`O'#JRO%:pQ`O,5AQOOQO1G3i1G3iO9kQ`O,5AQO%:pQ`O,5AQO%:xQ`O,5AQOOQO,5?n,5?nOOQO-E=Q-E=QOOQ!0Lf7+'U7+'UO%:}Q`O7+)RO9uQ!0LrO7+)RO9kQ`O7+)RO@zQ`O7+)RO%;SQ`O7+)ROOQ[7+)R7+)ROOQ[7+(q7+(qO%;XQ!0MvO7+(nO!&zQMhO7+(nO!EcQ`O7+(oOOQ[7+(o7+(oO!&zQMhO7+(oO%;cQ`O'#KcO%;nQ`O,5=mOOQO,5?j,5?jOOQO-E<|-E<|OOQ[7+(t7+(tO%=QQpO'#H[OOQ[1G3a1G3aO!&zQMhO1G3aO%[QlO1G3aO%=XQ`O1G3aO%=dQMhO1G3aO9uQ!0LrO1G3cO$%dQ`O1G3cO9`Q`O1G3cO!CZQpO1G3cO!CcQMhO1G3cO%=rQ`O'#JQO%>WQ`O,5AOO%>`QpO,5AOOOQ!0Lb1G3d1G3dOOQ[7+$V7+$VO@zQ`O7+$VO9uQ!0LrO7+$VO%>kQ`O7+$VO%[QlO1G6mO%[QlO1G6nO%>pQ!0LrO1G6mO%>zQlO1G3lO%?RQ`O1G3lO%?WQlO1G3lOOQ[7+)U7+)UO9uQ!0LrO7+)`O`QlO7+)bOOQ['#Ki'#KiOOQ['#JT'#JTO%?_QlO,5>aOOQ[,5>a,5>aO%[QlO'#HvO%?lQ`O'#HxOOQ[,5>g,5>gO9eQ`O,5>gOOQ[,5>i,5>iOOQ[7+)k7+)kOOQ[7+)q7+)qOOQ[7+)u7+)uOOQ[7+)w7+)wO%?qQpO1G5}O%@]Q`O1G0zOOQO1G/s1G/sO%@hQ?MtO1G/sO?YQ`O1G/sO!)[QlO'#DmOOQO,5?Q,5?QOOQO-E<d-E<dO%@rQ?MtO1G0zOOQO,5?W,5?WOOQO-E<j-E<jO!CZQpO1G/sOOQO-E<f-E<fOOQ!0Ln1G0]1G0]OOQ!0Lf7+%u7+%uO#(ZQ`O7+%uOOQ!0Lf7+&`7+&`O?YQ`O7+&`O!CZQpO7+&`OOQO7+%x7+%xO$AzQ!0MxO7+&XOOQO7+&X7+&XO%[QlO7+&XO%@|Q!0LrO7+&XO!COQ!0LrO7+%xO!CZQpO7+%xO%AXQ!0LrO7+&XO%AgQ!0MxO7++sO%[QlO7++sO%AwQ`O7++rO%AwQ`O7++rOOQO1G4t1G4tO9eQ`O1G4tO%BPQ`O1G4tOOQS7+%}7+%}O#(ZQ`O<<LQO4UQ!fO<<LQO%B_Q`O<<LQOOQ[<<LQ<<LQO!&zQMhO<<LQO%[QlO<<LQO%BgQ`O<<LQO%BrQ!0MzO,5?bO%D}Q!0MzO,5?dO%GYQ!0MzO1G2aO%IkQ!0MzO1G2tO%KvQ!0MzO1G2vO%NRQ!fO,5?RO%[QlO,5?ROOQO-E<e-E<eO%N]Q`O1G6OOOQ!0Lf<<JV<<JVO%NeQ?MtO1G0uO&!lQ?MtO1G1QO&!sQ?MtO1G1QO&$tQ?MtO1G1QO&${Q?MtO1G1QO&&|Q?MtO1G1QO&(}Q?MtO1G1QO&)UQ?MtO1G1QO&)]Q?MtO1G1QO&+^Q?MtO1G1QO&+eQ?MtO1G1QO&+lQ!0MxO<<JgO&-dQ?MtO1G1QO&.aQ?MvO1G1QO&/dQ?MvO'#JmO&1jQ?MtO1G1dO&1wQ?MtO1G0UO&2RQMjO,5?UOOQO-E<h-E<hO!)[QlO'#FrOOQO'#K['#K[OOQO1G1v1G1vO&2]Q`O1G1uO&2bQ?MtO,5?]OOOW7+'i7+'iOOOO1G/Z1G/ZO&2lQ!dO1G4yOOQ!0Lh7+(R7+(RP!&zQMhO,5?_O!,TQMhO7+(dO&2sQ`O,5?^O9eQ`O,5?^O$+YQ`O,5?^OOQO-E<p-E<pO&3RQ`O1G6cO&3RQ`O1G6cO&3ZQ`O1G6cO&3fQMjO7+'{O&3vQ!dO,5?`O&4QQ`O,5?`O!&zQMhO,5?`OOQO-E<r-E<rO&4VQ!dO1G6dO&4aQ`O1G6dO&4iQ`O1G2lO!&zQMhO1G2lOOQ!0Lb1G2j1G2jOOQ!0Lb1G2k1G2kO%4vQpO1G2jO!CZQpO1G2jOCwQ`O1G2jOOQ!0Lb1G2r1G2rO&4nQpO1G2jO&4|Q`O1G2lO$+YQ`O1G2kOCwQ`O1G2kO$$wQlO1G2lO&5UQ`O1G2kO&5xQMjO,5?bOOQ!0Lh-E<u-E<uO&6kQMjO,5?dOOQ!0Lh-E<w-E<wO!,TQMhO7++^O&6uQMjO7++^O&7PQMjO7++^OOQ!0Lh1G/c1G/cO&7^Q`O1G/cOOQ!0Lh7+'v7+'vO&7cQMjO7+'}O&7sQ!0MxO<<KYOOQ!0Lf<<KY<<KYO&8gQ`O1G0zO!&zQMhO'#I{O&8lQ`O,5@yO&:nQ!fO<<LQO!&zQMhO1G2oO&:uQ!0LrO1G2oOOQ[<<G{<<G{O!COQ!0LrO<<G{O&;WQ!0MxO<<I{OOQ!0Lf<<I{<<I{OOQO,5?m,5?mO&;zQ`O,5?mO&<PQ`O,5?mOOQO-E=P-E=PO&<_Q`O1G6lO&<_Q`O1G6lO9kQ`O1G6lO@zQ`O<<LmOOQ[<<Lm<<LmO&<gQ`O<<LmO9uQ!0LrO<<LmO9kQ`O<<LmOOQ[<<LY<<LYO%;XQ!0MvO<<LYOOQ[<<LZ<<LZO!EcQ`O<<LZO&<lQpO'#I}O&<wQ`O,5@}O!)[QlO,5@}OOQ[1G3X1G3XOOQO'#JP'#JPO9uQ!0LrO'#JPO&=PQpO,5=vOOQ[,5=v,5=vO&=WQpO'#EgO&=_QpO'#GfO&=dQ`O7+({O&=iQ`O7+({OOQ[7+({7+({O!&zQMhO7+({O%[QlO7+({O&=qQ`O7+({OOQ[7+(}7+(}O9uQ!0LrO7+(}O$%dQ`O7+(}O9`Q`O7+(}O!CZQpO7+(}O&=|Q`O,5?lOOQO-E=O-E=OOOQO'#H_'#H_O&>XQ`O1G6jO9uQ!0LrO<<GqOOQ[<<Gq<<GqO@zQ`O<<GqO&>aQ`O7+,XO&>fQ`O7+,YO%[QlO7+,XO%[QlO7+,YOOQ[7+)W7+)WO&>kQ`O7+)WO&>pQlO7+)WO&>wQ`O7+)WOOQ[<<Lz<<LzOOQ[<<L|<<L|OOQ[-E=R-E=ROOQ[1G3{1G3{O&>|Q`O,5>bOOQ[,5>d,5>dO&?RQ`O1G4RO9eQ`O7+&fO!)[QlO7+&fOOQO7+%_7+%_O&?WQ?MtO1G6[O?YQ`O7+%_OOQ!0Lf<<Ia<<IaOOQ!0Lf<<Iz<<IzO?YQ`O<<IzOOQO<<Is<<IsO$AzQ!0MxO<<IsO%[QlO<<IsOOQO<<Id<<IdO!COQ!0LrO<<IdO&?bQ!0LrO<<IsO&?mQ!0MxO<= _O&?}Q`O<= ^OOQO7+*`7+*`O9eQ`O7+*`OOQ[ANAlANAlO&@VQ!fOANAlO!&zQMhOANAlO#(ZQ`OANAlO4UQ!fOANAlO&@^Q`OANAlO%[QlOANAlO&@fQ!0MzO7+'{O&BwQ!0MzO,5?bO&ESQ!0MzO,5?dO&G_Q!0MzO7+'}O&IpQ!fO1G4mO&IzQ?MtO7+&aO&LOQ?MvO,5=YO&NVQ?MvO,5=[O&NgQ?MvO,5=YO&NwQ?MvO,5=[O' XQ?MvO,59uO'#_Q?MvO,5<lO'%bQ?MvO,5<nO''vQ?MvO,5<|O')lQ?MtO7+'lO')yQ?MtO7+'nO'*WQ`O,5<^OOQO7+'a7+'aOOQ!0Lh7+*e7+*eO'*]QMjO<<LOOOQO1G4x1G4xO'*dQ`O1G4xO'*oQ`O1G4xO'*}Q`O7++}O'*}Q`O7++}O!&zQMhO1G4zO'+VQ!dO1G4zO'+aQ`O7+,OO'+iQ`O7+(WO'+tQ!dO7+(WOOQ!0Lb7+(U7+(UOOQ!0Lb7+(V7+(VO!CZQpO7+(UOCwQ`O7+(UO',OQ`O7+(WO!&zQMhO7+(WO$+YQ`O7+(VO',TQ`O7+(WOCwQ`O7+(VO',]QMjO<<NxO!,TQMhO<<NxOOQ!0Lh7+$}7+$}O',gQ!dO,5?gOOQO-E<y-E<yO',qQ!0MvO7+(ZO!&zQMhO7+(ZOOQ[AN=gAN=gO9kQ`O1G5XOOQO1G5X1G5XO'-RQ`O1G5XO'-WQ`O7+,WO'-WQ`O7+,WO9uQ!0LrOANBXO@zQ`OANBXOOQ[ANBXANBXO'-`Q`OANBXOOQ[ANAtANAtOOQ[ANAuANAuO'-eQ`O,5?iOOQO-E<{-E<{O'-pQ?MtO1G6iOOQO,5?k,5?kOOQO-E<}-E<}OOQ[1G3b1G3bO'-zQ`O,5=QOOQ[<<Lg<<LgO!&zQMhO<<LgO&=dQ`O<<LgO'.PQ`O<<LgO%[QlO<<LgOOQ[<<Li<<LiO9uQ!0LrO<<LiO$%dQ`O<<LiO9`Q`O<<LiO'.XQpO1G5WO'.dQ`O7+,UOOQ[AN=]AN=]O9uQ!0LrOAN=]OOQ[<= s<= sOOQ[<= t<= tO'.lQ`O<= sO'.qQ`O<= tOOQ[<<Lr<<LrO'.vQ`O<<LrO'.{QlO<<LrOOQ[1G3|1G3|O?YQ`O7+)mO'/SQ`O<<JQO'/_Q?MtO<<JQOOQO<<Hy<<HyOOQ!0LfAN?fAN?fOOQOAN?_AN?_O$AzQ!0MxOAN?_OOQOAN?OAN?OO%[QlOAN?_OOQO<<Mz<<MzOOQ[G27WG27WO!&zQMhOG27WO#(ZQ`OG27WO'/iQ!fOG27WO4UQ!fOG27WO'/pQ`OG27WO'/xQ?MtO<<JgO'0VQ?MvO1G2aO'1{Q?MvO,5?bO'4OQ?MvO,5?dO'6RQ?MvO1G2tO'8UQ?MvO1G2vO':XQ?MtO<<KYO':fQ?MtO<<I{OOQO1G1x1G1xO!,TQMhOANAjOOQO7+*d7+*dO':sQ`O7+*dO';OQ`O<= iO';WQ!dO7+*fOOQ!0Lb<<Kr<<KrO$+YQ`O<<KrOCwQ`O<<KrO';bQ`O<<KrO!&zQMhO<<KrOOQ!0Lb<<Kp<<KpO!CZQpO<<KpO';mQ!dO<<KrOOQ!0Lb<<Kq<<KqO';wQ`O<<KrO!&zQMhO<<KrO$+YQ`O<<KqO';|QMjOANDdO'<WQ!0MvO<<KuOOQO7+*s7+*sO9kQ`O7+*sO'<hQ`O<= rOOQ[G27sG27sO9uQ!0LrOG27sO@zQ`OG27sO!)[QlO1G5TO'<pQ`O7+,TO'<xQ`O1G2lO&=dQ`OANBROOQ[ANBRANBRO!&zQMhOANBRO'<}Q`OANBROOQ[ANBTANBTO9uQ!0LrOANBTO$%dQ`OANBTOOQO'#H`'#H`OOQO7+*r7+*rOOQ[G22wG22wOOQ[ANE_ANE_OOQ[ANE`ANE`OOQ[ANB^ANB^O'=VQ`OANB^OOQ[<<MX<<MXO!)[QlOAN?lOOQOG24yG24yO$AzQ!0MxOG24yO#(ZQ`OLD,rOOQ[LD,rLD,rO!&zQMhOLD,rO'=[Q!fOLD,rO'=cQ?MvO7+'{O'?XQ?MvO,5?bO'A[Q?MvO,5?dO'C_Q?MvO7+'}O'ETQMjOG27UOOQO<<NO<<NOOOQ!0LbANA^ANA^O$+YQ`OANA^OCwQ`OANA^O'EeQ!dOANA^OOQ!0LbANA[ANA[O'ElQ`OANA^O!&zQMhOANA^O'EwQ!dOANA^OOQ!0LbANA]ANA]OOQO<<N_<<N_OOQ[LD-_LD-_O9uQ!0LrOLD-_O'FRQ?MtO7+*oOOQO'#Gg'#GgOOQ[G27mG27mO&=dQ`OG27mO!&zQMhOG27mOOQ[G27oG27oO9uQ!0LrOG27oOOQ[G27xG27xO'F]Q?MtOG25WOOQOLD*eLD*eOOQ[!$(!^!$(!^O#(ZQ`O!$(!^O!&zQMhO!$(!^O'FgQ!0MzOG27UOOQ!0LbG26xG26xO$+YQ`OG26xO'HxQ`OG26xOCwQ`OG26xO'ITQ!dOG26xO!&zQMhOG26xOOQ[!$(!y!$(!yOOQ[LD-XLD-XO&=dQ`OLD-XOOQ[LD-ZLD-ZOOQ[!)9Ex!)9ExO#(ZQ`O!)9ExOOQ!0LbLD,dLD,dO$+YQ`OLD,dOCwQ`OLD,dO'I[Q`OLD,dO'IgQ!dOLD,dOOQ[!$(!s!$(!sOOQ[!.K;d!.K;dO'InQ?MvOG27UOOQ!0Lb!$(!O!$(!OO$+YQ`O!$(!OOCwQ`O!$(!OO'KdQ`O!$(!OOOQ!0Lb!)9Ej!)9EjO$+YQ`O!)9EjOCwQ`O!)9EjOOQ!0Lb!.K;U!.K;UO$+YQ`O!.K;UOOQ!0Lb!4/0p!4/0pO!)[QlO'#DzO1PQ`O'#EXO'KoQ!fO'#JsO'KvQ!L^O'#DvO'K}QlO'#EOO'LUQ!fO'#CiO'NlQ!fO'#CiO!)[QlO'#EQO'N|QlO,5;ZO!)[QlO,5;fO!)[QlO,5;fO!)[QlO,5;fO!)[QlO,5;fO!)[QlO,5;fO!)[QlO,5;fO!)[QlO,5;fO!)[QlO,5;fO!)[QlO,5;fO!)[QlO,5;fO!)[QlO'#IqO(#PQ`O,5<jO!)[QlO,5;fO(#XQMhO,5;fO($rQMhO,5;fO!)[QlO,5;xO!&zQMhO'#GnO(#XQMhO'#GnO!&zQMhO'#GpO(#XQMhO'#GpO1SQ`O'#DZO1SQ`O'#DZO!&zQMhO'#GQO(#XQMhO'#GQO!&zQMhO'#GSO(#XQMhO'#GSO!&zQMhO'#GbO(#XQMhO'#GbO!)[QlO,5:jO($yQpO'#D_O!)[QlO,5@pO'N|QlO1G0uO(%TQ?MtO'#CiO!)[QlO1G2QO!&zQMhO'#IvO(#XQMhO'#IvO!&zQMhO'#IxO(#XQMhO'#IxO(%_Q!dO'#CrO!&zQMhO,5<uO(#XQMhO,5<uO'N|QlO1G2SO!)[QlO7+&{O!&zQMhO1G2aO(#XQMhO1G2aO!&zQMhO'#IvO(#XQMhO'#IvO!&zQMhO'#IxO(#XQMhO'#IxO!&zQMhO1G2cO(#XQMhO1G2cO'N|QlO7+'nO'N|QlO7+&aO!&zQMhOANAjO(#XQMhOANAjO(%rQ`O'#EoO(%wQ`O'#EoO(&PQ`O'#F^O(&UQ`O'#EzO(&ZQ`O'#KUO(&fQ`O'#KSO(&qQ`O,5;ZO(&vQMjO,5<fO(&}Q`O'#GZO('SQ`O'#GZO('XQ`O,5<fO('aQ`O,5<hO('iQ`O,5;ZO('qQ?MtO1G1aO('xQ`O,5<uO('}Q`O,5<uO((SQ`O,5<wO((XQ`O,5<wO((^Q`O1G2SO((cQ`O1G0uO((hQMjO<<LOO((oQMjO<<LOO((vQMhO'#F}O9`Q`O'#F|OAuQ`O'#EnO!)[QlO,5;uO!3oQ`O'#GZO!3oQ`O'#GZO!3oQ`O'#G]O!3oQ`O'#G]O!,TQMhO7+(dO!,TQMhO7+(dO%/YQ!dO1G2xO%/YQ!dO1G2xO!&zQMhO,5=^O!&zQMhO,5=^",
	stateData: "(){~O'}OS(OOSTOS(PRQ~OPYOQYOSfOY!VOaqOdzOeyOl!POpkOrYOskOtkOzkO|YO!OYO!SWO!WkO!XkO!_XO!iuO!lZO!oYO!pYO!qYO!svO!uwO!xxO!|]O$X|O$oiO%i}O%k!QO%m!OO%n!OO%o!OO%r!RO%t!SO%w!TO%x!TO%z!UO&X!WO&_!XO&a!YO&c!ZO&e![O&h!]O&n!^O&t!_O&v!`O&x!aO&z!bO&|!cO(USO(WTO(ZUO(bVO(p[O~OWtO~P`OPYOQYOSfOd!jOe!iOpkOrYOskOtkOzkO|YO!OYO!SWO!WkO!XkO!_!eO!iuO!lZO!oYO!pYO!qYO!svO!u!gO!x!hO$X!kO$oiO(U!dO(WTO(ZUO(bVO(p[O~Oa!wOs!nO!S!oO!b!yO!c!vO!d!vO!|<XO#T!pO#U!pO#V!xO#W!pO#X!pO#[!zO#]!zO(V!lO(WTO(ZUO(f!mO(p!sO~O(P!{O~OP]XR]X[]Xa]Xj]Xr]X!Q]X!S]X!]]X!l]X!p]X#R]X#S]X#`]X#lfX#o]X#p]X#q]X#r]X#s]X#t]X#u]X#v]X#w]X#y]X#{]X#|]X$R]X'{]X(b]X(s]X(z]X({]X~O!g%SX~P(qO_!}O(W#PO(X!}O(Y#PO~O_#QO(Y#PO(Z#PO([#QO~Ox#SO!U#TO(c#TO(d#VO~OPYOQYOSfOd!jOe!iOpkOrYOskOtkOzkO|YO!OYO!SWO!WkO!XkO!_!eO!iuO!lZO!oYO!pYO!qYO!svO!u!gO!x!hO$X!kO$oiO(U<]O(WTO(ZUO(bVO(p[O~O![#ZO!]#WO!Y(iP!Y(wP~P+}O!^#cO~P`OPYOQYOSfOd!jOe!iOrYOskOtkOzkO|YO!OYO!SWO!WkO!XkO!_!eO!iuO!lZO!oYO!pYO!qYO!svO!u!gO!x!hO$X!kO$oiO(WTO(ZUO(bVO(p[O~Op#mO![#iO!|]O#j#lO#k#iO(U<^O!k(tP~P.iO!l#oO(U#nO~O!x#sO!|]O%i#tO~O#l#uO~O!g#vO#l#uO~OP$[OR#zO[$cOj$ROr$aO!Q#yO!S#{O!]$_O!l#xO!p$[O#R$RO#o$OO#p$PO#q$PO#r$PO#s$QO#t$RO#u$RO#v$bO#w$SO#y$UO#{$WO#|$XO(bVO(s$YO(z#|O({#}O~Oa(gX'{(gX'x(gX!k(gX!Y(gX!_(gX%j(gX!g(gX~P1qO#S$dO#`$eO$R$eOP(hXR(hX[(hXj(hXr(hX!Q(hX!S(hX!](hX!l(hX!p(hX#R(hX#o(hX#p(hX#q(hX#r(hX#s(hX#t(hX#u(hX#v(hX#w(hX#y(hX#{(hX#|(hX(b(hX(s(hX(z(hX({(hX!_(hX%j(hX~Oa(hX'{(hX'x(hX!Y(hX!k(hXv(hX!g(hX~P4UO#`$eO~O$^$hO$`$gO$g$mO~OSfO!_$nO$j$oO$l$qO~Oh%VOj%dOk%dOp%WOr%XOs$tOt$tOz%YO|%ZO!O%]O!S${O!_$|O!i%bO!l$xO#k%cO$X%`O$u%^O$w%_O$z%aO(U$sO(WTO(ZUO(b$uO(z$}O({%POg(_P~Ol%[O~P7eO!l%eO~O!S%hO!_%iO(U%gO~O!g%mO~Oa%nO'{%nO~O!Q%rO~P%[O(V!lO~P%[O%o%vO~P%[Oh%VO!l%eO(U%gO(V!lO~Oe%}O!l%eO(U%gO~Oj$RO~O!_&PO(U%gO(V!lO(WTO(ZUO`)XP~O!Q&SO!l&RO%k&VO&U&WO~P;SO!x#sO~O%t&YO!S)TX!_)TX(U)TX~O(U&ZO~Ol!PO!u&`O%k!QO%m!OO%n!OO%o!OO%r!RO%t!SO%w!TO%x!TO~Od&eOe&dO!x&bO%i&cO%|&aO~P<bOd&hOeyOl!PO!_&gO!u&`O!xxO!|]O%i}O%m!OO%n!OO%o!OO%r!RO%t!SO%w!TO%x!TO%z!UO~Ob&kO#`&nO%k&iO(V!lO~P=gO!l&oO!u&sO~O!l#oO~O!_XO~Oa%nO'y&{O'{%nO~Oa%nO'y'OO'{%nO~Oa%nO'y'QO'{%nO~O'x]X!Y]Xv]X!k]X&]]X!_]X%j]X!g]X~P(qO!b'`O!c'WO!d'WO(V!lO(WTO(ZUO~Os'UO!S'TO!['XO(f'SO!^(jP!^(yP~P@nOn'cO!_'aO(U%gO~Oe'hO!l%eO(U%gO~O!Q&SO!l&RO~Os!nO!S!oO!|<XO#T!pO#U!pO#W!pO#X!pO(V!lO(WTO(ZUO(f!mO(p!sO~O!b'nO!c'mO!d'mO#V!pO#['oO#]'oO~PBYOa%nOh%VO!g#vO!l%eO'{%nO(s'qO~O!p'uO#`'sO~PChOs!nO!S!oO(WTO(ZUO(f!mO(p!sO~O!_XOs(nX!S(nX!b(nX!c(nX!d(nX!|(nX#T(nX#U(nX#V(nX#W(nX#X(nX#[(nX#](nX(V(nX(W(nX(Z(nX(f(nX(p(nX~O!c'mO!d'mO(V!lO~PDWO(Q'yO(R'yO(S'{O~O_!}O(W'}O(X!}O(Y'}O~O_#QO(Y'}O(Z'}O([#QO~Ov(PO~P%[Ox#SO!U#TO(c#TO(d(SO~O![(UO!Y'XX!Y'_X!]'XX!]'_X~P+}O!](WO!Y(iX~OP$[OR#zO[$cOj$ROr$aO!Q#yO!S#{O!](WO!l#xO!p$[O#R$RO#o$OO#p$PO#q$PO#r$PO#s$QO#t$RO#u$RO#v$bO#w$SO#y$UO#{$WO#|$XO(bVO(s$YO(z#|O({#}O~O!Y(iX~PHRO!Y(]O~O!Y(vX!](vX!g(vX!k(vX(s(vX~O#`(vX#l#dX!^(vX~PJUO#`(^O!Y(xX!](xX~O!](_O!Y(wX~O!Y(bO~O#`$eO~PJUO!^(cO~P`OR#zO!Q#yO!S#{O!l#xO(bVOP!na[!naj!nar!na!]!na!p!na#R!na#o!na#p!na#q!na#r!na#s!na#t!na#u!na#v!na#w!na#y!na#{!na#|!na(s!na(z!na({!na~Oa!na'{!na'x!na!Y!na!k!nav!na!_!na%j!na!g!na~PKlO!k(dO~O!g#vO#`(eO(s'qO!](uXa(uX'{(uX~O!k(uX~PNXO!S%hO!_%iO!|]O#j(jO#k(iO(U%gO~O!](kO!k(tX~O!k(mO~O!S%hO!_%iO#k(iO(U%gO~OP(hXR(hX[(hXj(hXr(hX!Q(hX!S(hX!](hX!l(hX!p(hX#R(hX#o(hX#p(hX#q(hX#r(hX#s(hX#t(hX#u(hX#v(hX#w(hX#y(hX#{(hX#|(hX(b(hX(s(hX(z(hX({(hX~O!g#vO!k(hX~P! uOR(oO!Q(nO!l#xO#S$dO!|!{a!S!{a~O!x!{a%i!{a!_!{a#j!{a#k!{a(U!{a~P!#vO!x(sO~OPYOQYOSfOd!jOe!iOpkOrYOskOtkOzkO|YO!OYO!SWO!WkO!XkO!_XO!iuO!lZO!oYO!pYO!qYO!svO!u!gO!x!hO$X!kO$oiO(U!dO(WTO(ZUO(bVO(p[O~Oh%VOp%WOr%XOs$tOt$tOz%YO|%ZO!O<uO!S${O!_$|O!i>WO!l$xO#k<{O$X%`O$u<wO$w<yO$z%aO(U(wO(WTO(ZUO(b$uO(z$}O({%PO~O#l(yO~O![({O!k(lP~P%[O(f(}O(p[O~O!S)PO!l#xO(f(}O(p[O~OP<WOQ<WOSfOd>SOe!iOpkOr<WOskOtkOzkO|<WO!O<WO!SWO!WkO!XkO!_!eO!i<ZO!lZO!o<WO!p<WO!q<WO!s<[O!u<_O!x!hO$X!kO$o>QO(U)^O(WTO(ZUO(bVO(p[O~O!]$_Oa$ra'{$ra'x$ra!k$ra!Y$ra!_$ra%j$ra!g$ra~Ol)eO~P!&zOh%VOp%WOr%XOs$tOt$tOz%YO|%ZO!O%]O!S${O!_$|O!i%bO!l$xO#k%cO$X%`O$u%^O$w%_O$z%aO(U(wO(WTO(ZUO(b$uO(z$}O({%PO~Og(qP~P!,TO!Q)jO!g)iO!_$_X$[$_X$^$_X$`$_X$g$_X~O!g)iO!_(|X$[(|X$^(|X$`(|X$g(|X~O!Q)jO~P!.^O!Q)jO!_(|X$[(|X$^(|X$`(|X$g(|X~O!_)lO$[)pO$^)kO$`)kO$g)qO~O![)tO~P!)[O$^$hO$`$gO$g)xO~On${X!Q${X#S${X'z${X(z${X({${X~OgmXg${XnmX!]mX#`mX~P!0SOx)zO(c){O(d)}O~On*WO!Q*PO'z*QO(z$}O({%PO~Og*OO~P!1WOg*XO~Oh%VOr%XOs$tOt$tOz%YO|%ZO!O<uO!S*ZO!_*[O!i>WO!l$xO#k<{O$X%`O$u<wO$w<yO$z%aO(WTO(ZUO(b$uO(z$}O({%PO~Op*aO![*_O(U*YO!k)PP~P!1uO#l*bO~O!l*cO~Oh%VOp%WOr%XOs$tOt$tOz%YO|%ZO!O<uO!S${O!_$|O!i>WO!l$xO#k<{O$X%`O$u<wO$w<yO$z%aO(U*eO(WTO(ZUO(b$uO(z$}O({%PO~O![*hO!Y)QP~P!3tOr*tOs!nO!S*jO!b*rO!c*lO!d*lO!l*cO#[*sO%a*nO(V!lO(WTO(ZUO(f!mO~O!^*qO~P!5iO#S$dOn(aX!Q(aX'z(aX(z(aX({(aX!](aX#`(aX~Og(aX$P(aX~P!6kOn*yO#`*xOg(`X!](`X~O!]*zOg(_X~Oj%dOk%dOl%dO(U&ZOg(_P~Os*}O~Og*OO(U&ZO~O!l+TO~O(U(wO~Op+XO!S%hO![#iO!_%iO!|]O#j#lO#k#iO(U%gO!k(tP~O!g#vO#l+YO~O!S%hO![+[O!](_O!_%iO(U%gO!Y(wP~Os']O!S+_O![+^O(WTO(ZUO(f+]O~O!^(yP~P!9|O!]+`Oa)UX'{)UX~OP$[OR#zO[$cOj$ROr$aO!Q#yO!S#{O!l#xO!p$[O#R$RO#o$OO#p$PO#q$PO#r$PO#s$QO#t$RO#u$RO#v$bO#w$SO#y$UO#{$WO#|$XO(bVO(s$YO(z#|O({#}O~Oa!ja!]!ja'{!ja'x!ja!Y!ja!k!jav!ja!_!ja%j!ja!g!ja~P!:tO(f(}O~OR#zO!Q#yO!S#{O!l#xO(bVOP!ra[!raj!rar!ra!]!ra!p!ra#R!ra#o!ra#p!ra#q!ra#r!ra#s!ra#t!ra#u!ra#v!ra#w!ra#y!ra#{!ra#|!ra(s!ra(z!ra({!ra~Oa!ra'{!ra'x!ra!Y!ra!k!rav!ra!_!ra%j!ra!g!ra~P!=aOR#zO!Q#yO!S#{O!l#xO(bVOP!ta[!taj!tar!ta!]!ta!p!ta#R!ta#o!ta#p!ta#q!ta#r!ta#s!ta#t!ta#u!ta#v!ta#w!ta#y!ta#{!ta#|!ta(s!ta(z!ta({!ta~Oa!ta'{!ta'x!ta!Y!ta!k!tav!ta!_!ta%j!ta!g!ta~P!?wOh%VOn+iO!_'aO%j+hO~O!g+kOa(^X!_(^X'{(^X!](^X~Oa%nO!_XO'{%nO~Oh%VO!l%eO~Oh%VO!l%eO(U%gO~O!g#vO#l(yO~Ob+vO%k+wO(U+sO(WTO(ZUO!^)YP~O!]+xO`)XX~O[+|O~O`+}O~O!_&PO(U%gO(V!lO`)XP~O%k,QO~P;SOh%VO#`,UO~Oh%VOn,XO!_$|O~O!_,ZO~O!Q,]O!_XO~O%o%vO~O!x,bO~Oe,gO~Ob,hO(U#nO(WTO(ZUO!^)WP~Oe%}O~O%k!QO(U&ZO~P=gO[,mO`,lO~OPYOQYOSfOdzOeyOpkOrYOskOtkOzkO|YO!OYO!SWO!WkO!XkO!iuO!lZO!oYO!pYO!qYO!svO!xxO!|]O$oiO%i}O(WTO(ZUO(bVO(p[O~O!_!eO!u!gO$X!kO(U!dO~P!GOO`,lOa%nO'{%nO~OPYOQYOSfOd!jOe!iOpkOrYOskOtkOzkO|YO!OYO!SWO!WkO!XkO!_!eO!iuO!lZO!oYO!pYO!qYO!svO!x!hO$X!kO$oiO(U!dO(WTO(ZUO(bVO(p[O~Oa,rOl!OO!uwO%m!OO%n!OO%o!OO~P!IhO!l&oO~O&_,xO~O!_,zO~O&p,|O&r,}OP&maQ&maS&maY&maa&mad&mae&mal&map&mar&mas&mat&maz&ma|&ma!O&ma!S&ma!W&ma!X&ma!_&ma!i&ma!l&ma!o&ma!p&ma!q&ma!s&ma!u&ma!x&ma!|&ma$X&ma$o&ma%i&ma%k&ma%m&ma%n&ma%o&ma%r&ma%t&ma%w&ma%x&ma%z&ma&X&ma&_&ma&a&ma&c&ma&e&ma&h&ma&n&ma&t&ma&v&ma&x&ma&z&ma&|&ma'x&ma(U&ma(W&ma(Z&ma(b&ma(p&ma!^&ma&f&mab&ma&k&ma~O(U-SO~Oh!eX!]#iX!^#iX!g!RX!g!eX!l!eX#`#iX~O!]!eX!^!eX~P#!nO!g-WOh(kX!](kX!^(kX!g(kX!l(kXr(kX(s(kX~Oh%VO!g-YO!l%eO!]!aX!^!aX~Os!nO!S!oO(WTO(ZUO(f!mO~OP<WOQ<WOSfOd>SOe!iOpkOr<WOskOtkOzkO|<WO!O<WO!SWO!WkO!XkO!_!eO!i<ZO!lZO!o<WO!p<WO!q<WO!s<[O!u<_O!x!hO$X!kO$o>QO(WTO(ZUO(bVO(p[O~O(U=RO~P#$oO!]-^O!^(jX~O!^-`O~O#`-aO!]#hX!^#hX~O!g-WO~O!]-bO!^(yX~O!^-dO~O!c-eO!d-eO(V!lO~P#$^O!^-hO~P'_On-kO!_'aO~O!Y-pO~Os!{a!b!{a!c!{a!d!{a#T!{a#U!{a#V!{a#W!{a#X!{a#[!{a#]!{a(V!{a(W!{a(Z!{a(f!{a(p!{a~P!#vO!p-uO#`-sO~PChO!c-wO!d-wO(V!lO~PDWOa%nO#`-sO'{%nO~Oa%nO!g#vO#`-sO'{%nO~Oa%nO!g#vO!p-uO#`-sO'{%nO(s'qO~O(Q'yO(R'yO(S-|O~Ov-}O~O!Y'Xa!]'Xa~P!:tO![.RO!Y'XX!]'XX~P%[O!](WO!Y(ia~O!Y(ia~PHRO!](_O!Y(wa~O!S%hO![.VO!_%iO(U%gO!Y'_X!]'_X~O#`.XO!](ua!k(uaa(ua'{(ua~O!g#vO~P#,wO!](kO!k(ta~O!S%hO!_%iO#k.]O(U%gO~Op.bO!S%hO![._O!_%iO!|]O#j.aO#k._O(U%gO!]'bX!k'bX~OR.fO!l#xO~Oh%VOn.iO!_'aO%j.hO~Oa#ci!]#ci'{#ci'x#ci!Y#ci!k#civ#ci!_#ci%j#ci!g#ci~P!:tOn>^O!Q*PO'z*QO(z$}O({%PO~O#l#_aa#_a#`#_a'{#_a!]#_a!k#_a!_#_a!Y#_a~P#/sO#l(aXP(aXR(aX[(aXa(aXj(aXr(aX!S(aX!l(aX!p(aX#R(aX#o(aX#p(aX#q(aX#r(aX#s(aX#t(aX#u(aX#v(aX#w(aX#y(aX#{(aX#|(aX'{(aX(b(aX(s(aX!k(aX!Y(aX'x(aXv(aX!_(aX%j(aX!g(aX~P!6kO!].vO!k(lX~P!:tO!k.yO~O!Y.{O~OP$[OR#zO!Q#yO!S#{O!l#xO!p$[O(bVO[#nia#nij#nir#ni!]#ni#R#ni#p#ni#q#ni#r#ni#s#ni#t#ni#u#ni#v#ni#w#ni#y#ni#{#ni#|#ni'{#ni(s#ni(z#ni({#ni'x#ni!Y#ni!k#niv#ni!_#ni%j#ni!g#ni~O#o#ni~P#3cO#o$OO~P#3cOP$[OR#zOr$aO!Q#yO!S#{O!l#xO!p$[O#o$OO#p$PO#q$PO#r$PO(bVO[#nia#nij#ni!]#ni#R#ni#t#ni#u#ni#v#ni#w#ni#y#ni#{#ni#|#ni'{#ni(s#ni(z#ni({#ni'x#ni!Y#ni!k#niv#ni!_#ni%j#ni!g#ni~O#s#ni~P#6QO#s$QO~P#6QOP$[OR#zO[$cOj$ROr$aO!Q#yO!S#{O!l#xO!p$[O#R$RO#o$OO#p$PO#q$PO#r$PO#s$QO#t$RO#u$RO#v$bO(bVOa#ni!]#ni#y#ni#{#ni#|#ni'{#ni(s#ni(z#ni({#ni'x#ni!Y#ni!k#niv#ni!_#ni%j#ni!g#ni~O#w#ni~P#8oOP$[OR#zO[$cOj$ROr$aO!Q#yO!S#{O!l#xO!p$[O#R$RO#o$OO#p$PO#q$PO#r$PO#s$QO#t$RO#u$RO#v$bO#w$SO(bVO({#}Oa#ni!]#ni#{#ni#|#ni'{#ni(s#ni(z#ni'x#ni!Y#ni!k#niv#ni!_#ni%j#ni!g#ni~O#y$UO~P#;VO#y#ni~P#;VO#w$SO~P#8oOP$[OR#zO[$cOj$ROr$aO!Q#yO!S#{O!l#xO!p$[O#R$RO#o$OO#p$PO#q$PO#r$PO#s$QO#t$RO#u$RO#v$bO#w$SO#y$UO(bVO(z#|O({#}Oa#ni!]#ni#|#ni'{#ni(s#ni'x#ni!Y#ni!k#niv#ni!_#ni%j#ni!g#ni~O#{#ni~P#={O#{$WO~P#={OP]XR]X[]Xj]Xr]X!Q]X!S]X!l]X!p]X#R]X#S]X#`]X#lfX#o]X#p]X#q]X#r]X#s]X#t]X#u]X#v]X#w]X#y]X#{]X#|]X$R]X(b]X(s]X(z]X({]X!]]X!^]X~O$P]X~P#@jOP$[OR#zO[<oOj<dOr<mO!Q#yO!S#{O!l#xO!p$[O#R<dO#o<aO#p<bO#q<bO#r<bO#s<cO#t<dO#u<dO#v<nO#w<eO#y<gO#{<iO#|<jO(bVO(s$YO(z#|O({#}O~O$P.}O~P#BwO#S$dO#`<pO$R<pO$P(hX!^(hX~P! uOa'ea!]'ea'{'ea'x'ea!k'ea!Y'eav'ea!_'ea%j'ea!g'ea~P!:tO[#nia#nij#nir#ni!]#ni#R#ni#s#ni#t#ni#u#ni#v#ni#w#ni#y#ni#{#ni#|#ni'{#ni(s#ni'x#ni!Y#ni!k#niv#ni!_#ni%j#ni!g#ni~OP$[OR#zO!Q#yO!S#{O!l#xO!p$[O#o$OO#p$PO#q$PO#r$PO(bVO(z#ni({#ni~P#EyOn>^O!Q*PO'z*QO(z$}O({%POP#niR#ni!S#ni!l#ni!p#ni#o#ni#p#ni#q#ni#r#ni(b#ni~P#EyO!]/ROg(qX~P!1WOg/TO~Oa$Qi!]$Qi'{$Qi'x$Qi!Y$Qi!k$Qiv$Qi!_$Qi%j$Qi!g$Qi~P!:tO$^/UO$`/UO~O$^/VO$`/VO~O!g)iO#`/WO!_$dX$[$dX$^$dX$`$dX$g$dX~O![/XO~O!_)lO$[/ZO$^)kO$`)kO$g/[O~O!]<kO!^(gX~P#BwO!^/]O~O!g)iO$g(|X~O$g/_O~Ov/`O~P!&zOx)zO(c){O(d/cO~O!S/fO~O(z$}On%ba!Q%ba'z%ba({%ba!]%ba#`%ba~Og%ba$P%ba~P#L{O({%POn%da!Q%da'z%da(z%da!]%da#`%da~Og%da$P%da~P#MnO!]fX!gfX!kfX!k${X(sfX~P!0SOp%WO![/oO!](_O(U/nO!Y(wP!Y)QP~P!1uOr*tO!b*rO!c*lO!d*lO!l*cO#[*sO%a*nO(V!lO(WTO(ZUO~Os'UO!S/pO![+^O!^*qO(f=OO!^(yP~P$ [O!k/qO~P#/sO!]/rO!g#vO(s'qO!k)PX~O!k/wO~OnoX!QoX'zoX(zoX({oX~O!g#vO!koX~P$#OOp/yO!S%hO![*_O!_%iO(U%gO!k)PP~O#l/zO~O!Y${X!]${X!g%SX~P!0SO!]/{O!Y)QX~P#/sO!g/}O~O!Y0PO~OpkO(U0QO~P.iOh%VOr0VO!g#vO!l%eO(s'qO~O!g+kO~Oa%nO!]0ZO'{%nO~O!^0]O~P!5iO!c0^O!d0^O(V!lO~P#$^Os!nO!S0_O(WTO(ZUO(f!mO~O#[0aO~Og%ba!]%ba#`%ba$P%ba~P!1WOg%da!]%da#`%da$P%da~P!1WOj%dOk%dOl%dO(U&ZOg'nX!]'nX~O!]*zOg(_a~Og0jO~On0lO#`0kOg(`a!](`a~OR0mO!Q0mO!S0nO#S$dOn}a'z}a(z}a({}a!]}a#`}a~Og}a$P}a~P$(cO!Q*PO'z*QOn$ta(z$ta({$ta!]$ta#`$ta~Og$ta$P$ta~P$)_O!Q*PO'z*QOn$va(z$va({$va!]$va#`$va~Og$va$P$va~P$*QO#l0qO~Og%Ua!]%Ua#`%Ua$P%Ua~P!1WO!g#vO~O#l0tO~O!]#iX!^#iX!g!RX#`#iX~O!]+`Oa)Ua'{)Ua~OR#zO!Q#yO!S#{O!l#xO(bVOP!ri[!rij!rir!ri!]!ri!p!ri#R!ri#o!ri#p!ri#q!ri#r!ri#s!ri#t!ri#u!ri#v!ri#w!ri#y!ri#{!ri#|!ri(s!ri(z!ri({!ri~Oa!ri'{!ri'x!ri!Y!ri!k!riv!ri!_!ri%j!ri!g!ri~P$+}Oh%VOr%XOs$tOt$tOz%YO|%ZO!O<uO!S${O!_$|O!i>WO!l$xO#k<{O$X%`O$u<wO$w<yO$z%aO(WTO(ZUO(b$uO(z$}O({%PO~Op0}O%^1OO(U0|O~P$.eO!g+kOa(^a!_(^a'{(^a!](^a~O#l1UO~O[]X!]fX!^fX~O!]1VO!^)YX~O!^1XO~O[1YO~Ob1[O(U+sO(WTO(ZUO~O!_&PO(U%gO`'vX!]'vX~O!]+xO`)Xa~O!k1_O~P!:tO[1bO~O`1cO~O#`1hO~On1kO!_$|O~O(f(}O!^)VP~Oh%VOn1tO!_1qO%j1sO~O[2OO!]1|O!^)WX~O!^2PO~O`2ROa%nO'{%nO~O(U#nO(WTO(ZUO~O#S$dO#`$eO$R$eOP(hXR(hX[(hXr(hX!Q(hX!S(hX!](hX!l(hX!p(hX#R(hX#o(hX#p(hX#q(hX#r(hX#s(hX#t(hX#u(hX#v(hX#w(hX#y(hX#{(hX#|(hX(b(hX(s(hX(z(hX({(hX~Oj2UO&]2VOa(hX~P$4OOj2UO#`$eO&]2VO~Oa2XO~P%[Oa2ZO~O&f2^OP&diQ&diS&diY&dia&did&die&dil&dip&dir&dis&dit&diz&di|&di!O&di!S&di!W&di!X&di!_&di!i&di!l&di!o&di!p&di!q&di!s&di!u&di!x&di!|&di$X&di$o&di%i&di%k&di%m&di%n&di%o&di%r&di%t&di%w&di%x&di%z&di&X&di&_&di&a&di&c&di&e&di&h&di&n&di&t&di&v&di&x&di&z&di&|&di'x&di(U&di(W&di(Z&di(b&di(p&di!^&dib&di&k&di~Ob2dO!^2bO&k2cO~P`O!_XO!l2fO~O&r,}OP&miQ&miS&miY&mia&mid&mie&mil&mip&mir&mis&mit&miz&mi|&mi!O&mi!S&mi!W&mi!X&mi!_&mi!i&mi!l&mi!o&mi!p&mi!q&mi!s&mi!u&mi!x&mi!|&mi$X&mi$o&mi%i&mi%k&mi%m&mi%n&mi%o&mi%r&mi%t&mi%w&mi%x&mi%z&mi&X&mi&_&mi&a&mi&c&mi&e&mi&h&mi&n&mi&t&mi&v&mi&x&mi&z&mi&|&mi'x&mi(U&mi(W&mi(Z&mi(b&mi(p&mi!^&mi&f&mib&mi&k&mi~O!Y2lO~O!]!aa!^!aa~P#BwOs!nO!S!oO![2qO(f!mO!]'YX!^'YX~P@nO!]-^O!^(ja~O!]'`X!^'`X~P!9|O!]-bO!^(ya~O!^2yO~P'_Oa%nO#`3SO'{%nO~Oa%nO!g#vO#`3SO'{%nO~Oa%nO!g#vO!p3WO#`3SO'{%nO(s'qO~Oa%nO'{%nO~P!:tO!]$_Ov$ra~O!Y'Xi!]'Xi~P!:tO!](WO!Y(ii~O!](_O!Y(wi~O!Y(xi!](xi~P!:tO!](ui!k(uia(ui'{(ui~P!:tO#`3YO!](ui!k(uia(ui'{(ui~O!](kO!k(ti~O!S%hO!_%iO!|]O#j3_O#k3^O(U%gO~O!S%hO!_%iO#k3^O(U%gO~On3fO!_'aO%j3eO~Oh%VOn3fO!_'aO%j3eO~O#l%baP%baR%ba[%baa%baj%bar%ba!S%ba!l%ba!p%ba#R%ba#o%ba#p%ba#q%ba#r%ba#s%ba#t%ba#u%ba#v%ba#w%ba#y%ba#{%ba#|%ba'{%ba(b%ba(s%ba!k%ba!Y%ba'x%bav%ba!_%ba%j%ba!g%ba~P#L{O#l%daP%daR%da[%daa%daj%dar%da!S%da!l%da!p%da#R%da#o%da#p%da#q%da#r%da#s%da#t%da#u%da#v%da#w%da#y%da#{%da#|%da'{%da(b%da(s%da!k%da!Y%da'x%dav%da!_%da%j%da!g%da~P#MnO#l%baP%baR%ba[%baa%baj%bar%ba!S%ba!]%ba!l%ba!p%ba#R%ba#o%ba#p%ba#q%ba#r%ba#s%ba#t%ba#u%ba#v%ba#w%ba#y%ba#{%ba#|%ba'{%ba(b%ba(s%ba!k%ba!Y%ba'x%ba#`%bav%ba!_%ba%j%ba!g%ba~P#/sO#l%daP%daR%da[%daa%daj%dar%da!S%da!]%da!l%da!p%da#R%da#o%da#p%da#q%da#r%da#s%da#t%da#u%da#v%da#w%da#y%da#{%da#|%da'{%da(b%da(s%da!k%da!Y%da'x%da#`%dav%da!_%da%j%da!g%da~P#/sO#l}aP}a[}aa}aj}ar}a!l}a!p}a#R}a#o}a#p}a#q}a#r}a#s}a#t}a#u}a#v}a#w}a#y}a#{}a#|}a'{}a(b}a(s}a!k}a!Y}a'x}av}a!_}a%j}a!g}a~P$(cO#l$taP$taR$ta[$taa$taj$tar$ta!S$ta!l$ta!p$ta#R$ta#o$ta#p$ta#q$ta#r$ta#s$ta#t$ta#u$ta#v$ta#w$ta#y$ta#{$ta#|$ta'{$ta(b$ta(s$ta!k$ta!Y$ta'x$tav$ta!_$ta%j$ta!g$ta~P$)_O#l$vaP$vaR$va[$vaa$vaj$var$va!S$va!l$va!p$va#R$va#o$va#p$va#q$va#r$va#s$va#t$va#u$va#v$va#w$va#y$va#{$va#|$va'{$va(b$va(s$va!k$va!Y$va'x$vav$va!_$va%j$va!g$va~P$*QO#l%UaP%UaR%Ua[%Uaa%Uaj%Uar%Ua!S%Ua!]%Ua!l%Ua!p%Ua#R%Ua#o%Ua#p%Ua#q%Ua#r%Ua#s%Ua#t%Ua#u%Ua#v%Ua#w%Ua#y%Ua#{%Ua#|%Ua'{%Ua(b%Ua(s%Ua!k%Ua!Y%Ua'x%Ua#`%Uav%Ua!_%Ua%j%Ua!g%Ua~P#/sOa#cq!]#cq'{#cq'x#cq!Y#cq!k#cqv#cq!_#cq%j#cq!g#cq~P!:tO![3nO!]'ZX!k'ZX~P%[O!].vO!k(la~O!].vO!k(la~P!:tO!Y3qO~O$P!na!^!na~PKlO$P!ja!]!ja!^!ja~P#BwO$P!ra!^!ra~P!=aO$P!ta!^!ta~P!?wOg'^X!]'^X~P!,TO!]/ROg(qa~OSfO!_4VO$e4WO~O!^4[O~Ov4]O~P#/sOa$nq!]$nq'{$nq'x$nq!Y$nq!k$nqv$nq!_$nq%j$nq!g$nq~P!:tO!Y4_O~P!&zO!S4`O~O!Q*PO'z*QO({%POn'ja(z'ja!]'ja#`'ja~Og'ja$P'ja~P%-tO!Q*PO'z*QOn'la(z'la({'la!]'la#`'la~Og'la$P'la~P%.gO(s$YO~P#/sO!YfX!Y${X!]fX!]${X!g%SX#`fX~P!0SOp%WO(U=XO~P!1uOp4dO!S%hO![4cO!_%iO(U%gO!]'fX!k'fX~O!]/rO!k)Pa~O!]/rO!g#vO!k)Pa~O!]/rO!g#vO(s'qO!k)Pa~Og$}i!]$}i#`$}i$P$}i~P!1WO![4lO!Y'hX!]'hX~P!3tO!]/{O!Y)Qa~O!]/{O!Y)Qa~P#/sOP]XR]X[]Xj]Xr]X!Q]X!S]X!Y]X!]]X!l]X!p]X#R]X#S]X#`]X#lfX#o]X#p]X#q]X#r]X#s]X#t]X#u]X#v]X#w]X#y]X#{]X#|]X$R]X(b]X(s]X(z]X({]X~Oj%ZX!g%ZX~P%2^Oj4qO!g#vO~Oh%VO!g#vO!l%eO~Oh%VOr4vO!l%eO(s'qO~Or4{O!g#vO(s'qO~Os!nO!S4|O(WTO(ZUO(f!mO~O(z$}On%bi!Q%bi'z%bi({%bi!]%bi#`%bi~Og%bi$P%bi~P%5}O({%POn%di!Q%di'z%di(z%di!]%di#`%di~Og%di$P%di~P%6pOg(`i!](`i~P!1WO#`5SOg(`i!](`i~P!1WO!k5XO~Oa$pq!]$pq'{$pq'x$pq!Y$pq!k$pqv$pq!_$pq%j$pq!g$pq~P!:tO!Y5]O~O!]5^O!_)RX~P#/sOa${X!_${X%_]X'{${X!]${X~P!0SO%_5aOaoX!_oX'{oX!]oX~P$#OOp5bO(U#nO~O%_5aO~Ob5hO%k5iO(U+sO(WTO(ZUO!]'uX!^'uX~O!]1VO!^)Ya~O[5mO~O`5nO~O[5rO~Oa%nO'{%nO~P#/sO!]5wO#`5yO!^)VX~O!^5zO~Or6QOs!nO!S*jO!b!yO!c!vO!d!vO!|<XO#T!pO#U!pO#V!pO#W!pO#X!pO#[6PO#]!zO(V!lO(WTO(ZUO(f!mO(p!sO~O!^6OO~P%;sOn6VO!_1qO%j6UO~Oh%VOn6VO!_1qO%j6UO~Ob6^O(U#nO(WTO(ZUO!]'tX!^'tX~O!]1|O!^)Wa~O(WTO(ZUO(f6`O~O`6dO~Oj6gO&]6hO~PNXO!k6iO~P%[Oa6kO~Oa6kO~P%[Ob2dO!^6pO&k2cO~P`O!g6rO~O!g6tOh(ki!](ki!^(ki!g(ki!l(kir(ki(s(ki~O#`6uO!]#hi!^#hi~O!]!ai!^!ai~P#BwO!]#hi!^#hi~P#BwOa%nO#`7OO'{%nO~Oa%nO!g#vO#`7OO'{%nO~O!](uq!k(uqa(uq'{(uq~P!:tO!](kO!k(tq~O!S%hO!_%iO#k7VO(U%gO~O!_'aO%j7YO~On7^O!_'aO%j7YO~O#l'jaP'jaR'ja['jaa'jaj'jar'ja!S'ja!l'ja!p'ja#R'ja#o'ja#p'ja#q'ja#r'ja#s'ja#t'ja#u'ja#v'ja#w'ja#y'ja#{'ja#|'ja'{'ja(b'ja(s'ja!k'ja!Y'ja'x'jav'ja!_'ja%j'ja!g'ja~P%-tO#l'laP'laR'la['laa'laj'lar'la!S'la!l'la!p'la#R'la#o'la#p'la#q'la#r'la#s'la#t'la#u'la#v'la#w'la#y'la#{'la#|'la'{'la(b'la(s'la!k'la!Y'la'x'lav'la!_'la%j'la!g'la~P%.gO#l$}iP$}iR$}i[$}ia$}ij$}ir$}i!S$}i!]$}i!l$}i!p$}i#R$}i#o$}i#p$}i#q$}i#r$}i#s$}i#t$}i#u$}i#v$}i#w$}i#y$}i#{$}i#|$}i'{$}i(b$}i(s$}i!k$}i!Y$}i'x$}i#`$}iv$}i!_$}i%j$}i!g$}i~P#/sO#l%biP%biR%bi[%bia%bij%bir%bi!S%bi!l%bi!p%bi#R%bi#o%bi#p%bi#q%bi#r%bi#s%bi#t%bi#u%bi#v%bi#w%bi#y%bi#{%bi#|%bi'{%bi(b%bi(s%bi!k%bi!Y%bi'x%biv%bi!_%bi%j%bi!g%bi~P%5}O#l%diP%diR%di[%dia%dij%dir%di!S%di!l%di!p%di#R%di#o%di#p%di#q%di#r%di#s%di#t%di#u%di#v%di#w%di#y%di#{%di#|%di'{%di(b%di(s%di!k%di!Y%di'x%div%di!_%di%j%di!g%di~P%6pO!]'Za!k'Za~P!:tO!].vO!k(li~O$P#ci!]#ci!^#ci~P#BwOP$[OR#zO!Q#yO!S#{O!l#xO!p$[O(bVO[#nij#nir#ni#R#ni#p#ni#q#ni#r#ni#s#ni#t#ni#u#ni#v#ni#w#ni#y#ni#{#ni#|#ni$P#ni(s#ni(z#ni({#ni!]#ni!^#ni~O#o#ni~P%NrO#o<aO~P%NrOP$[OR#zOr<mO!Q#yO!S#{O!l#xO!p$[O#o<aO#p<bO#q<bO#r<bO(bVO[#nij#ni#R#ni#t#ni#u#ni#v#ni#w#ni#y#ni#{#ni#|#ni$P#ni(s#ni(z#ni({#ni!]#ni!^#ni~O#s#ni~P&!zO#s<cO~P&!zOP$[OR#zO[<oOj<dOr<mO!Q#yO!S#{O!l#xO!p$[O#R<dO#o<aO#p<bO#q<bO#r<bO#s<cO#t<dO#u<dO#v<nO(bVO#y#ni#{#ni#|#ni$P#ni(s#ni(z#ni({#ni!]#ni!^#ni~O#w#ni~P&%SOP$[OR#zO[<oOj<dOr<mO!Q#yO!S#{O!l#xO!p$[O#R<dO#o<aO#p<bO#q<bO#r<bO#s<cO#t<dO#u<dO#v<nO#w<eO(bVO({#}O#{#ni#|#ni$P#ni(s#ni(z#ni!]#ni!^#ni~O#y<gO~P&'TO#y#ni~P&'TO#w<eO~P&%SOP$[OR#zO[<oOj<dOr<mO!Q#yO!S#{O!l#xO!p$[O#R<dO#o<aO#p<bO#q<bO#r<bO#s<cO#t<dO#u<dO#v<nO#w<eO#y<gO(bVO(z#|O({#}O#|#ni$P#ni(s#ni!]#ni!^#ni~O#{#ni~P&)dO#{<iO~P&)dOa#}y!]#}y'{#}y'x#}y!Y#}y!k#}yv#}y!_#}y%j#}y!g#}y~P!:tO[#nij#nir#ni#R#ni#s#ni#t#ni#u#ni#v#ni#w#ni#y#ni#{#ni#|#ni$P#ni(s#ni!]#ni!^#ni~OP$[OR#zO!Q#yO!S#{O!l#xO!p$[O#o<aO#p<bO#q<bO#r<bO(bVO(z#ni({#ni~P&,`On>_O!Q*PO'z*QO(z$}O({%POP#niR#ni!S#ni!l#ni!p#ni#o#ni#p#ni#q#ni#r#ni(b#ni~P&,`O#S$dOP(aXR(aX[(aXj(aXn(aXr(aX!Q(aX!S(aX!l(aX!p(aX#R(aX#o(aX#p(aX#q(aX#r(aX#s(aX#t(aX#u(aX#v(aX#w(aX#y(aX#{(aX#|(aX$P(aX'z(aX(b(aX(s(aX(z(aX({(aX!](aX!^(aX~O$P$Qi!]$Qi!^$Qi~P#BwO$P!ri!^!ri~P$+}Og'^a!]'^a~P!1WO!^7pO~O!]'ea!^'ea~P#BwO!Y7qO~P#/sO!g#vO(s'qO!]'fa!k'fa~O!]/rO!k)Pi~O!]/rO!g#vO!k)Pi~Og$}q!]$}q#`$}q$P$}q~P!1WO!Y'ha!]'ha~P#/sO!g7xO~O!]/{O!Y)Qi~P#/sO!]/{O!Y)Qi~O!Y7{O~Oh%VOr8QO!l%eO(s'qO~Oj8SO!g#vO~Or8VO!g#vO(s'qO~O!Q*PO'z*QO({%POn'ka(z'ka!]'ka#`'ka~Og'ka$P'ka~P&5aO!Q*PO'z*QOn'ma(z'ma({'ma!]'ma#`'ma~Og'ma$P'ma~P&6SOg(`q!](`q~P!1WO#`8XOg(`q!](`q~P!1WO!Y8YO~Og%Pq!]%Pq#`%Pq$P%Pq~P!1WOa$py!]$py'{$py'x$py!Y$py!k$pyv$py!_$py%j$py!g$py~P!:tO!g6tO~O!]5^O!_)Ra~O!_'aOP$UaR$Ua[$Uaj$Uar$Ua!Q$Ua!S$Ua!]$Ua!l$Ua!p$Ua#R$Ua#o$Ua#p$Ua#q$Ua#r$Ua#s$Ua#t$Ua#u$Ua#v$Ua#w$Ua#y$Ua#{$Ua#|$Ua(b$Ua(s$Ua(z$Ua({$Ua~O%j7YO~P&8tO%_8^Oa%]i!_%]i'{%]i!]%]i~Oa#cy!]#cy'{#cy'x#cy!Y#cy!k#cyv#cy!_#cy%j#cy!g#cy~P!:tO[8`O~Ob8bO(U+sO(WTO(ZUO~O!]1VO!^)Yi~O`8fO~O(f(}O!]'qX!^'qX~O!]5wO!^)Va~O!^8pO~P%;sO(p!sO~P$&YO#[8qO~O!_1qO~O!_1qO%j8sO~On8vO!_1qO%j8sO~O[8{O!]'ta!^'ta~O!]1|O!^)Wi~O!k9PO~O!k9QO~O!k9TO~O!k9TO~P%[Oa9VO~O!g9WO~O!k9XO~O!](xi!^(xi~P#BwOa%nO#`9aO'{%nO~O!](uy!k(uya(uy'{(uy~P!:tO!](kO!k(ty~O%j9dO~P&8tO!_'aO%j9dO~O#l$}qP$}qR$}q[$}qa$}qj$}qr$}q!S$}q!]$}q!l$}q!p$}q#R$}q#o$}q#p$}q#q$}q#r$}q#s$}q#t$}q#u$}q#v$}q#w$}q#y$}q#{$}q#|$}q'{$}q(b$}q(s$}q!k$}q!Y$}q'x$}q#`$}qv$}q!_$}q%j$}q!g$}q~P#/sO#l'kaP'kaR'ka['kaa'kaj'kar'ka!S'ka!l'ka!p'ka#R'ka#o'ka#p'ka#q'ka#r'ka#s'ka#t'ka#u'ka#v'ka#w'ka#y'ka#{'ka#|'ka'{'ka(b'ka(s'ka!k'ka!Y'ka'x'kav'ka!_'ka%j'ka!g'ka~P&5aO#l'maP'maR'ma['maa'maj'mar'ma!S'ma!l'ma!p'ma#R'ma#o'ma#p'ma#q'ma#r'ma#s'ma#t'ma#u'ma#v'ma#w'ma#y'ma#{'ma#|'ma'{'ma(b'ma(s'ma!k'ma!Y'ma'x'mav'ma!_'ma%j'ma!g'ma~P&6SO#l%PqP%PqR%Pq[%Pqa%Pqj%Pqr%Pq!S%Pq!]%Pq!l%Pq!p%Pq#R%Pq#o%Pq#p%Pq#q%Pq#r%Pq#s%Pq#t%Pq#u%Pq#v%Pq#w%Pq#y%Pq#{%Pq#|%Pq'{%Pq(b%Pq(s%Pq!k%Pq!Y%Pq'x%Pq#`%Pqv%Pq!_%Pq%j%Pq!g%Pq~P#/sO!]'Zi!k'Zi~P!:tO$P#cq!]#cq!^#cq~P#BwO(z$}OP%baR%ba[%baj%bar%ba!S%ba!l%ba!p%ba#R%ba#o%ba#p%ba#q%ba#r%ba#s%ba#t%ba#u%ba#v%ba#w%ba#y%ba#{%ba#|%ba$P%ba(b%ba(s%ba!]%ba!^%ba~On%ba!Q%ba'z%ba({%ba~P&JXO({%POP%daR%da[%daj%dar%da!S%da!l%da!p%da#R%da#o%da#p%da#q%da#r%da#s%da#t%da#u%da#v%da#w%da#y%da#{%da#|%da$P%da(b%da(s%da!]%da!^%da~On%da!Q%da'z%da(z%da~P&L`On>_O!Q*PO'z*QO({%PO~P&JXOn>_O!Q*PO'z*QO(z$}O~P&L`OR0mO!Q0mO!S0nO#S$dOP}a[}aj}an}ar}a!l}a!p}a#R}a#o}a#p}a#q}a#r}a#s}a#t}a#u}a#v}a#w}a#y}a#{}a#|}a$P}a'z}a(b}a(s}a(z}a({}a!]}a!^}a~O!Q*PO'z*QOP$taR$ta[$taj$tan$tar$ta!S$ta!l$ta!p$ta#R$ta#o$ta#p$ta#q$ta#r$ta#s$ta#t$ta#u$ta#v$ta#w$ta#y$ta#{$ta#|$ta$P$ta(b$ta(s$ta(z$ta({$ta!]$ta!^$ta~O!Q*PO'z*QOP$vaR$va[$vaj$van$var$va!S$va!l$va!p$va#R$va#o$va#p$va#q$va#r$va#s$va#t$va#u$va#v$va#w$va#y$va#{$va#|$va$P$va(b$va(s$va(z$va({$va!]$va!^$va~On>_O!Q*PO'z*QO(z$}O({%PO~OP%UaR%Ua[%Uaj%Uar%Ua!S%Ua!l%Ua!p%Ua#R%Ua#o%Ua#p%Ua#q%Ua#r%Ua#s%Ua#t%Ua#u%Ua#v%Ua#w%Ua#y%Ua#{%Ua#|%Ua$P%Ua(b%Ua(s%Ua!]%Ua!^%Ua~P''eO$P$nq!]$nq!^$nq~P#BwO$P$pq!]$pq!^$pq~P#BwO!^9qO~O$P9rO~P!1WO!g#vO!]'fi!k'fi~O!g#vO(s'qO!]'fi!k'fi~O!]/rO!k)Pq~O!Y'hi!]'hi~P#/sO!]/{O!Y)Qq~Or9yO!g#vO(s'qO~O[9{O!Y9zO~P#/sO!Y9zO~Oj:RO!g#vO~Og(`y!](`y~P!1WO!]'oa!_'oa~P#/sOa%]q!_%]q'{%]q!]%]q~P#/sO[:WO~O!]1VO!^)Yq~O`:[O~O#`:]O!]'qa!^'qa~O!]5wO!^)Vi~P#BwO!S:_O~O!_1qO%j:bO~O(WTO(ZUO(f:gO~O!]1|O!^)Wq~O!k:jO~O!k:kO~O!k:lO~O!k:lO~P%[O#`:oO!]#hy!^#hy~O!]#hy!^#hy~P#BwO%j:tO~P&8tO!_'aO%j:tO~O$P#}y!]#}y!^#}y~P#BwOP$}iR$}i[$}ij$}ir$}i!S$}i!l$}i!p$}i#R$}i#o$}i#p$}i#q$}i#r$}i#s$}i#t$}i#u$}i#v$}i#w$}i#y$}i#{$}i#|$}i$P$}i(b$}i(s$}i!]$}i!^$}i~P''eO!Q*PO'z*QO({%POP'jaR'ja['jaj'jan'jar'ja!S'ja!l'ja!p'ja#R'ja#o'ja#p'ja#q'ja#r'ja#s'ja#t'ja#u'ja#v'ja#w'ja#y'ja#{'ja#|'ja$P'ja(b'ja(s'ja(z'ja!]'ja!^'ja~O!Q*PO'z*QOP'laR'la['laj'lan'lar'la!S'la!l'la!p'la#R'la#o'la#p'la#q'la#r'la#s'la#t'la#u'la#v'la#w'la#y'la#{'la#|'la$P'la(b'la(s'la(z'la({'la!]'la!^'la~O(z$}OP%biR%bi[%bij%bin%bir%bi!Q%bi!S%bi!l%bi!p%bi#R%bi#o%bi#p%bi#q%bi#r%bi#s%bi#t%bi#u%bi#v%bi#w%bi#y%bi#{%bi#|%bi$P%bi'z%bi(b%bi(s%bi({%bi!]%bi!^%bi~O({%POP%diR%di[%dij%din%dir%di!Q%di!S%di!l%di!p%di#R%di#o%di#p%di#q%di#r%di#s%di#t%di#u%di#v%di#w%di#y%di#{%di#|%di$P%di'z%di(b%di(s%di(z%di!]%di!^%di~O$P$py!]$py!^$py~P#BwO$P#cy!]#cy!^#cy~P#BwO!g#vO!]'fq!k'fq~O!]/rO!k)Py~O!Y'hq!]'hq~P#/sOr;OO!g#vO(s'qO~O[;SO!Y;RO~P#/sO!Y;RO~Og(`!R!](`!R~P!1WOa%]y!_%]y'{%]y!]%]y~P#/sO!]1VO!^)Yy~O!]5wO!^)Vq~O(U;ZO~O!_1qO%j;^O~O!k;aO~O%j;fO~P&8tOP$}qR$}q[$}qj$}qr$}q!S$}q!l$}q!p$}q#R$}q#o$}q#p$}q#q$}q#r$}q#s$}q#t$}q#u$}q#v$}q#w$}q#y$}q#{$}q#|$}q$P$}q(b$}q(s$}q!]$}q!^$}q~P''eO!Q*PO'z*QO({%POP'kaR'ka['kaj'kan'kar'ka!S'ka!l'ka!p'ka#R'ka#o'ka#p'ka#q'ka#r'ka#s'ka#t'ka#u'ka#v'ka#w'ka#y'ka#{'ka#|'ka$P'ka(b'ka(s'ka(z'ka!]'ka!^'ka~O!Q*PO'z*QOP'maR'ma['maj'man'mar'ma!S'ma!l'ma!p'ma#R'ma#o'ma#p'ma#q'ma#r'ma#s'ma#t'ma#u'ma#v'ma#w'ma#y'ma#{'ma#|'ma$P'ma(b'ma(s'ma(z'ma({'ma!]'ma!^'ma~OP%PqR%Pq[%Pqj%Pqr%Pq!S%Pq!l%Pq!p%Pq#R%Pq#o%Pq#p%Pq#q%Pq#r%Pq#s%Pq#t%Pq#u%Pq#v%Pq#w%Pq#y%Pq#{%Pq#|%Pq$P%Pq(b%Pq(s%Pq!]%Pq!^%Pq~P''eOg%f!Z!]%f!Z#`%f!Z$P%f!Z~P!1WO!Y;jO~P#/sOr;kO!g#vO(s'qO~O[;mO!Y;jO~P#/sO!]'qq!^'qq~P#BwO!]#h!Z!^#h!Z~P#BwO#l%f!ZP%f!ZR%f!Z[%f!Za%f!Zj%f!Zr%f!Z!S%f!Z!]%f!Z!l%f!Z!p%f!Z#R%f!Z#o%f!Z#p%f!Z#q%f!Z#r%f!Z#s%f!Z#t%f!Z#u%f!Z#v%f!Z#w%f!Z#y%f!Z#{%f!Z#|%f!Z'{%f!Z(b%f!Z(s%f!Z!k%f!Z!Y%f!Z'x%f!Z#`%f!Zv%f!Z!_%f!Z%j%f!Z!g%f!Z~P#/sOr;vO!g#vO(s'qO~O!Y;wO~P#/sOr<OO!g#vO(s'qO~O!Y<PO~P#/sOP%f!ZR%f!Z[%f!Zj%f!Zr%f!Z!S%f!Z!l%f!Z!p%f!Z#R%f!Z#o%f!Z#p%f!Z#q%f!Z#r%f!Z#s%f!Z#t%f!Z#u%f!Z#v%f!Z#w%f!Z#y%f!Z#{%f!Z#|%f!Z$P%f!Z(b%f!Z(s%f!Z!]%f!Z!^%f!Z~P''eOr<SO!g#vO(s'qO~Ov(gX~P1qO!Q%rO~P!)[O(V!lO~P!)[O!YfX!]fX#`fX~P%2^OP]XR]X[]Xj]Xr]X!Q]X!S]X!]]X!]fX!l]X!p]X#R]X#S]X#`]X#`fX#lfX#o]X#p]X#q]X#r]X#s]X#t]X#u]X#v]X#w]X#y]X#{]X#|]X$R]X(b]X(s]X(z]X({]X~O!gfX!k]X!kfX(sfX~P'LcOP<WOQ<WOSfOd>SOe!iOpkOr<WOskOtkOzkO|<WO!O<WO!SWO!WkO!XkO!_XO!i<ZO!lZO!o<WO!p<WO!q<WO!s<[O!u<_O!x!hO$X!kO$o>QO(U)^O(WTO(ZUO(bVO(p[O~O!]<kO!^$ra~Oh%VOp%WOr%XOs$tOt$tOz%YO|%ZO!O<vO!S${O!_$|O!i>XO!l$xO#k<|O$X%`O$u<xO$w<zO$z%aO(U(wO(WTO(ZUO(b$uO(z$}O({%PO~Ol)eO~P(#XOr!eX(s!eX~P#!nO!^]X!^fX~P'LcO!YfX!Y${X!]fX!]${X#`fX~P!0SO#l<`O~O!g#vO#l<`O~O#`<pO~Oj<dO~O#`=PO!](xX!^(xX~O#`<pO!](vX!^(vX~O#l=QO~Og=SO~P!1WO#l=YO~O#l=ZO~Og=SO(U&ZO~O!g#vO#l=[O~O!g#vO#l=QO~O$P=]O~P#BwO#l=^O~O#l=_O~O#l=dO~O#l=eO~O#l=fO~O#l=gO~O$P=hO~P!1WO$P=iO~P!1WOl=tO~P7eOk#S#T#U#W#X#[#j#k#v$o$u$w$z%^%_%i%j%k%r%t%w%x%z%|~(PT#p!X'}(V#qs#o#rr!Q(O$^(U$`(f~",
	goto: "$9_)^PPPPPP)_PP)bP)sP+X/^PPPP6lPP7SPP=PPPP@sPA]PA]PPPA]PCePA]PA]PA]PCiPCnPD]PIVPPPIZPPPPIZL^PPPLdMUPIZPIZPP! dIZPPPIZPIZP!#kIZP!'R!(W!(aP!)T!)X!)T!,fPPPPPPP!-V!(WPP!-g!/XP!2hIZIZ!2m!5y!:g!:g!>f!>nPPP!>tIZPPPPPPPPP!BTP!CbPPIZ!DsPIZPIZIZIZIZIZPIZ!FVP!IaP!LgP!Lk!Lu!Ly!LyP!I^P!L}!L}P#!TP#!XIZPIZ#!_#%dCiA]PA]PA]A]P#&qA]A]#)TA]#+{A]#.XA]A]#.w#1]#1]#1b#1k#1]#1vPP#1]PA]#2`A]#6_A]A]6lPPP#:dPPP#:}#:}P#:}P#;e#:}PP#;kP#;bP#;b#<O#;b#<j#<p#<s)bP#<v)bP#=P#=P#=PP)bP)bP)bP)bPP)bP#=V#=YP#=Y)bP#=^P#=aP)bP)bP)bP)bP)bP)b)bPP#=g#=m#=x#>O#>U#>[#>b#>p#>v#?Q#?W#?b#?h#?x#@O#@p#AS#AY#A`#An#BT#Cx#DW#D_#Ey#FX#Gy#HX#H_#He#Hk#Hu#H{#IR#I]#Io#IuPPPPPPPPPPP#I{PPPPPPP#Jp#M}$ g$ n$ vPPP$'bP$'k$*d$0}$1Q$1T$2S$2V$2^$2fP$2l$2oP$3]$3a$4X$5g$5l$6SPP$6X$6_$6c$6f$6j$6n$7j$8R$8j$8n$8q$8t$9O$9R$9V$9ZR!|RoqOXst!Z#d%m&r&t&u&w,u,z2^2aY!vQ'a-g1q5}Q%tvQ%|yQ&T|Q&j!VS'W!e-^Q'g!iS'm!r!yU*l$|*[*pQ+q%}S,O&V&WQ,f&dQ-e'`Q-o'hQ-w'nQ0^*rQ1d,QQ1{,gR<}<[%SdOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$_$a$e%m%t&R&k&n&r&t&u&w&{'T'c's(U(W(^(e(y({)P*O*j+Y+_,r,u,z-k-s.R.X.v.}/p0_0n0t1U1t2U2V2X2Z2^2a2c3S3Y3n4|6V6g6h6k7O8v9V9aS#q]<X!r)`$Z$n'X)t-Y-a/X2q4V5y6u:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TU+Q%]<u<vQ+v&PQ,h&gQ,o&oQ0z+iQ1P+kQ1[+wQ2T,mQ3b.iQ5b1OQ5h1VQ6^1|Q7[3fQ8b5iR9g7^'QkOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$Z$_$a$e$n%m%t&R&k&n&o&r&t&u&w&{'T'X'c's(U(W(^(e(y({)P)t*O*j+Y+_+i,r,u,z-Y-a-k-s.R.X.i.v.}/X/p0_0n0t1U1t2U2V2X2Z2^2a2c2q3S3Y3f3n4V4|5y6V6g6h6k6u7O7^8v9V9a:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>T!S!nQ!r!v!y!z$|'W'`'a'm'n'o*l*p*r*s-^-e-g-w0^0a1q5}6P%[$ti#v$b$c$d$x${%O%Q%^%_%c)z*S*U*W*Z*b*h*x*y+h+k,U,X.h/R/f/o/z/{/}0b0d0k0l0q1h1k1s3e4`4a4l4q5S5^5a6U7Y7x8S8X8^8s9d9r9{:R:b:t;S;^;f;m<n<o<q<r<s<t<w<x<y<z<{<|=T=U=V=W=Y=Z=^=_=`=a=b=c=d=e=h=i>Q>Y>Z>^>_Q&X|S'U!e*[S']%i-bQ+v&PQ,R&WQ,h&gQ0p+TQ1[+wQ1a+}Q2S,lQ2T,mQ5h1VQ5q1cQ6^1|Q6a2OQ6b2RQ8b5iQ8e5nQ9O6dQ:Z8fQ:h8{R;X:[rnOXst!V!Z#d%m&i&r&t&u&w,u,z2^2aR,j&k&z^OPXYstuvwz!Z!`!g!j!o#S#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$Z$_$a$e$n%m%t&R&k&n&o&r&t&u&w&{'T'c's(W(^(e(y({)P)t*O*j+Y+_+i,r,u,z-Y-a-k-s.R.X.i.v.}/X/p0_0n0t1U1t2U2V2X2Z2^2a2c2q3S3Y3f3n4V4|5y6V6g6h6k6u7O7^8v9V9a:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>S>T[#]WZ#W#Z'X(U!b%jm#h#i#l$x%e%h(_(i(j(k*Z*_*c+[+^+`,q-W.V.].^._.a/o/r2f3^3_4c6t7VQ%wxQ%{yW&Q|&V&W,QQ&_!TQ'd!hQ'f!iQ(r#sS+p%|%}Q+t&PQ,a&bQ,e&dS-n'g'hQ.k(sQ1T+qQ1Z+wQ1]+xQ1`+|Q1v,bS1z,f,gQ3O-oQ5g1VQ5k1YQ5p1bQ6]1{Q8a5iQ8d5mQ8h5rQ:V8`R;V:W!U$zi$d%O%Q%^%_%c*S*U*b*x*y/R/z0b0d0k0l0q4a5S8X9r>Q>Y>Z!^%yy!i!u%{%|%}'V'f'g'h'l'v*k+p+q-Z-n-o-v0T0W1T2w3O3V4t4u4x8P9}Q+j%wQ,V&[Q,Y&]Q,d&dQ.j(rQ1u,aU1y,e,f,gQ3g.kQ6W1vS6[1z1{Q8z6]#f>U#v$b$c$x${)z*W*Z*h+h+k,U,X.h/f/o/{/}1h1k1s3e4`4l4q5^5a6U7Y7x8S8^8s9d9{:R:b:t;S;^;f;m<q<s<w<y<{=T=V=Y=^=`=b=d=h>^>_o>V<n<o<r<t<x<z<|=U=W=Z=_=a=c=e=iW%Ti%V*z>QS&[!Q&iQ&]!RQ&^!SU+O%[%d=tR,T&Y%]%Si#v$b$c$d$x${%O%Q%^%_%c)z*S*U*W*Z*b*h*x*y+h+k,U,X.h/R/f/o/z/{/}0b0d0k0l0q1h1k1s3e4`4a4l4q5S5^5a6U7Y7x8S8X8^8s9d9r9{:R:b:t;S;^;f;m<n<o<q<r<s<t<w<x<y<z<{<|=T=U=V=W=Y=Z=^=_=`=a=b=c=d=e=h=i>Q>Y>Z>^>_T){$u)|V+Q%]<u<vW']!e%i*[-bS)O#y#zQ+e%rQ+{&SS.d(n(oQ1l,ZQ5V0mR8k5w'QkOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$Z$_$a$e$n%m%t&R&k&n&o&r&t&u&w&{'T'X'c's(U(W(^(e(y({)P)t*O*j+Y+_+i,r,u,z-Y-a-k-s.R.X.i.v.}/X/p0_0n0t1U1t2U2V2X2Z2^2a2c2q3S3Y3f3n4V4|5y6V6g6h6k6u7O7^8v9V9a:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>T$i$^c#Y#e%q%s%u(T(Z(u(z)S)T)U)V)W)X)Y)Z)[)])_)a)c)h)r+f+z-[-z.P.U.W.u.x.|/O/P/Q/d0r2o2t3Q3X3m3r3s3t3u3v3w3x3y3z3{3|3}4O4R4S4Z5Z5e6w6}7S7c7d7m7n8m9Z9_9i9o9p:q;Y;b<Y=wT#TV#U'RkOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$Z$_$a$e$n%m%t&R&k&n&o&r&t&u&w&{'T'X'c's(U(W(^(e(y({)P)t*O*j+Y+_+i,r,u,z-Y-a-k-s.R.X.i.v.}/X/p0_0n0t1U1t2U2V2X2Z2^2a2c2q3S3Y3f3n4V4|5y6V6g6h6k6u7O7^8v9V9a:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TQ'Y!eR2r-^!W!nQ!e!r!v!y!z$|'W'`'a'm'n'o*[*l*p*r*s-^-e-g-w0^0a1q5}6PR1n,]nqOXst!Z#d%m&r&t&u&w,u,z2^2aQ&y!^Q'w!xS(t#u<`Q+n%zQ,_&_Q,`&aQ-l'eQ-y'pS.t(y=QS0s+Y=[Q1R+oQ1p,^Q2e,|Q2g,}Q2n-XQ2|-mQ3P-qS5[0t=fQ5c1SS5f1U=gQ6v2pQ6z2}Q7P3UQ8_5dQ9[6xQ9]6{Q9`7QR:n9X$d$]c#Y#e%s%u(T(Z(u(z)S)T)U)V)W)X)Y)Z)[)])_)a)c)h)r+f+z-[-z.P.U.W.u.x.|/P/Q/d0r2o2t3Q3X3m3r3s3t3u3v3w3x3y3z3{3|3}4O4R4S4Z5Z5e6w6}7S7c7d7m7n8m9Z9_9i9o9p:q;Y;b<Y=wS(p#p'jQ)Q#zS+d%q/OS.e(o(qR3`.f'QkOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$Z$_$a$e$n%m%t&R&k&n&o&r&t&u&w&{'T'X'c's(U(W(^(e(y({)P)t*O*j+Y+_+i,r,u,z-Y-a-k-s.R.X.i.v.}/X/p0_0n0t1U1t2U2V2X2Z2^2a2c2q3S3Y3f3n4V4|5y6V6g6h6k6u7O7^8v9V9a:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TS#q]<XQ&t!XQ&u!YQ&w![Q&x!]R2],xQ'b!hQ+g%wQ-j'dS.g(r+jQ2z-iW3d.j.k0y0{Q6y2{W7W3a3c3g5`U9c7X7Z7]U:s9e9f9hS;d:r:uQ;r;eR;z;sU!wQ'a-gT5{1q5}!Q_OXZ`st!V!Z#d#h%e%m&i&k&r&t&u&w(k,u,z.^2^2a]!pQ!r'a-g1q5}T#q]<X%^{OPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$_$a$e%m%t&R&k&n&o&r&t&u&w&{'T'c's(U(W(^(e(y({)P*O*j+Y+_+i,r,u,z-k-s.R.X.i.v.}/p0_0n0t1U1t2U2V2X2Z2^2a2c3S3Y3f3n4|6V6g6h6k7O7^8v9V9aS)O#y#zS.d(n(o!s=m$Z$n'X)t-Y-a/X2q4V5y6u:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TU$fd)`,oS(q#p'jU*w%R(x4QU0o+P.p7iQ5`0zQ7X3bQ9f7[R:u9gm!tQ!r!v!y!z'a'm'n'o-g-w1q5}6PQ'u!uS(g#g2WS-u'l'xQ/u*^Q0T*kQ3W-xQ4h/vQ4t0VQ4u0WQ4z0`Q7t4bS8P4v4xS8T4{4}Q9t7uQ9x7{Q9}8QQ:S8VS:}9y9zS;i;O;RS;u;j;kS;};v;wS<R<O<PR<U<SQ#wbQ't!uS(f#g2WS(h#m+XQ+Z%fQ+l%xQ+r&OU-t'l'u'xQ.Y(gU/t*^*a/yQ0U*kQ0X*mQ1Q+mQ1w,cS3T-u-xQ3].bS4g/u/vQ4p0RS4s0T0`Q4w0YQ6Y1xQ7R3WS7s4b4dQ7w4hU8O4t4z4}Q8R4yQ8x6ZS9s7t7uQ9w7{Q:P8TQ:Q8UQ:e8yQ:{9tS:|9x9zQ;U:SQ;`:fS;h:};RS;t;i;jS;|;u;wS<Q;}<PQ<T<RQ<V<UQ=p=kQ=|=uR=}=vV!wQ'a-g%^aOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$_$a$e%m%t&R&k&n&o&r&t&u&w&{'T'c's(U(W(^(e(y({)P*O*j+Y+_+i,r,u,z-k-s.R.X.i.v.}/p0_0n0t1U1t2U2V2X2Z2^2a2c3S3Y3f3n4|6V6g6h6k7O7^8v9V9aS#wz!j!r=j$Z$n'X)t-Y-a/X2q4V5y6u:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TR=p>S%^bOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$_$a$e%m%t&R&k&n&o&r&t&u&w&{'T'c's(U(W(^(e(y({)P*O*j+Y+_+i,r,u,z-k-s.R.X.i.v.}/p0_0n0t1U1t2U2V2X2Z2^2a2c3S3Y3f3n4|6V6g6h6k7O7^8v9V9aQ%fj!^%xy!i!u%{%|%}'V'f'g'h'l'v*k+p+q-Z-n-o-v0T0W1T2w3O3V4t4u4x8P9}S&Oz!jQ+m%yQ,c&dW1x,d,e,f,gU6Z1y1z1{S8y6[6]Q:f8z!r=k$Z$n'X)t-Y-a/X2q4V5y6u:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TQ=u>RR=v>S%QeOPXYstuvw!Z!`!g!o#S#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$_$a$e%m%t&R&k&n&r&t&u&w&{'T'c's(W(^(e(y({)P*O*j+Y+_+i,r,u,z-k-s.R.X.i.v.}/p0_0n0t1U1t2U2V2X2Z2^2a2c3S3Y3f3n4|6V6g6h6k7O7^8v9V9aY#bWZ#W#Z(U!b%jm#h#i#l$x%e%h(_(i(j(k*Z*_*c+[+^+`,q-W.V.].^._.a/o/r2f3^3_4c6t7VQ,p&o!p=l$Z$n)t-Y-a/X2q4V5y6u:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TR=o'XU'^!e%i*[R2u-bX'[!e%i*[-b%SdOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$_$a$e%m%t&R&k&n&r&t&u&w&{'T'c's(U(W(^(e(y({)P*O*j+Y+_,r,u,z-k-s.R.X.v.}/p0_0n0t1U1t2U2V2X2Z2^2a2c3S3Y3n4|6V6g6h6k7O8v9V9a!r)`$Z$n'X)t-Y-a/X2q4V5y6u:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TQ,o&oQ0z+iQ3b.iQ7[3fR9g7^!b$Tc#Y%q(T(Z(u(z)[)])a)h+z-z.P.U.W.u.x/d0r3Q3X3m3}5Z5e6}7S7c9_:q<Y!P<f)_)r-[/O2o2t3r3{3|4R4Z6w7d7m7n8m9Z9i9o9p;Y;b=w!f$Vc#Y%q(T(Z(u(z)X)Y)[)])a)h+z-z.P.U.W.u.x/d0r3Q3X3m3}5Z5e6}7S7c9_:q<Y!T<h)_)r-[/O2o2t3r3x3y3{3|4R4Z6w7d7m7n8m9Z9i9o9p;Y;b=w!^$Zc#Y%q(T(Z(u(z)a)h+z-z.P.U.W.u.x/d0r3Q3X3m3}5Z5e6}7S7c9_:q<YQ4a/mz>T)_)r-[/O2o2t3r4R4Z6w7d7m7n8m9Z9i9o9p;Y;b=wQ>Y>[R>Z>]'QkOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$Z$_$a$e$n%m%t&R&k&n&o&r&t&u&w&{'T'X'c's(U(W(^(e(y({)P)t*O*j+Y+_+i,r,u,z-Y-a-k-s.R.X.i.v.}/X/p0_0n0t1U1t2U2V2X2Z2^2a2c2q3S3Y3f3n4V4|5y6V6g6h6k6u7O7^8v9V9a:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TS$oh$pR4W/W'XgOPWXYZhstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$Z$_$a$e$n$p%m%t&R&k&n&o&r&t&u&w&{'T'X'c's(U(W(^(e(y({)P)t*O*j+Y+_+i,r,u,z-Y-a-k-s.R.X.i.v.}/W/X/p0_0n0t1U1t2U2V2X2Z2^2a2c2q3S3Y3f3n4V4|5y6V6g6h6k6u7O7^8v9V9a:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TT$kf$qQ$ifS)k$l)oR)w$qT$jf$qT)m$l)o'XhOPWXYZhstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$Z$_$a$e$n$p%m%t&R&k&n&o&r&t&u&w&{'T'X'c's(U(W(^(e(y({)P)t*O*j+Y+_+i,r,u,z-Y-a-k-s.R.X.i.v.}/W/X/p0_0n0t1U1t2U2V2X2Z2^2a2c2q3S3Y3f3n4V4|5y6V6g6h6k6u7O7^8v9V9a:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>TT$oh$pQ$rhR)v$p%^jOPWXYZstuvw!Z!`!g!o#S#W#Z#d#o#u#x#{$O$P$Q$R$S$T$U$V$W$X$_$a$e%m%t&R&k&n&o&r&t&u&w&{'T'c's(U(W(^(e(y({)P*O*j+Y+_+i,r,u,z-k-s.R.X.i.v.}/p0_0n0t1U1t2U2V2X2Z2^2a2c3S3Y3f3n4|6V6g6h6k7O7^8v9V9a!s>R$Z$n'X)t-Y-a/X2q4V5y6u:]:o<W<Z<[<_<`<a<b<c<d<e<f<g<h<i<j<k<m<p<}=P=Q=S=[=]=f=g>T#glOPXZst!Z!`!o#S#d#o#{$n%m&k&n&o&r&t&u&w&{'T'c)P)t*j+_+i,r,u,z-k.i/X/p0_0n1t2U2V2X2Z2^2a2c3f4V4|6V6g6h6k7^8v9V!U%Ri$d%O%Q%^%_%c*S*U*b*x*y/R/z0b0d0k0l0q4a5S8X9r>Q>Y>Z#f(x#v$b$c$x${)z*W*Z*h+h+k,U,X.h/f/o/{/}1h1k1s3e4`4l4q5^5a6U7Y7x8S8^8s9d9{:R:b:t;S;^;f;m<q<s<w<y<{=T=V=Y=^=`=b=d=h>^>_Q+U%aQ/e*Po4Q<n<o<r<t<x<z<|=U=W=Z=_=a=c=e=i!U$yi$d%O%Q%^%_%c*S*U*b*x*y/R/z0b0d0k0l0q4a5S8X9r>Q>Y>ZQ*d$zU*m$|*[*pQ+V%bQ0Y*n#f=r#v$b$c$x${)z*W*Z*h+h+k,U,X.h/f/o/{/}1h1k1s3e4`4l4q5^5a6U7Y7x8S8^8s9d9{:R:b:t;S;^;f;m<q<s<w<y<{=T=V=Y=^=`=b=d=h>^>_n=s<n<o<r<t<x<z<|=U=W=Z=_=a=c=e=iQ=x>UQ=y>VQ=z>WR={>X!U%Ri$d%O%Q%^%_%c*S*U*b*x*y/R/z0b0d0k0l0q4a5S8X9r>Q>Y>Z#f(x#v$b$c$x${)z*W*Z*h+h+k,U,X.h/f/o/{/}1h1k1s3e4`4l4q5^5a6U7Y7x8S8^8s9d9{:R:b:t;S;^;f;m<q<s<w<y<{=T=V=Y=^=`=b=d=h>^>_o4Q<n<o<r<t<x<z<|=U=W=Z=_=a=c=e=inoOXst!Z#d%m&r&t&u&w,u,z2^2aS*g${*ZQ-T'OQ-U'QR4k/{%[%Si#v$b$c$d$x${%O%Q%^%_%c)z*S*U*W*Z*b*h*x*y+h+k,U,X.h/R/f/o/z/{/}0b0d0k0l0q1h1k1s3e4`4a4l4q5S5^5a6U7Y7x8S8X8^8s9d9r9{:R:b:t;S;^;f;m<n<o<q<r<s<t<w<x<y<z<{<|=T=U=V=W=Y=Z=^=_=`=a=b=c=d=e=h=i>Q>Y>Z>^>_Q,W&]Q1j,YQ5u1iR8j5vV*o$|*[*pU*o$|*[*pT5|1q5}S0R*j/pQ4y0_T8U4|:_Q+l%xQ0X*mQ1Q+mQ1w,cQ6Y1xQ8x6ZQ:e8yR;`:f!U%Oi$d%O%Q%^%_%c*S*U*b*x*y/R/z0b0d0k0l0q4a5S8X9r>Q>Y>Zx*S$v)f*T*v+W/x0f0g4T4i5T5U5Y7r8W:T:z=q>O>PS0b*u0c#f<q#v$b$c$x${)z*W*Z*h+h+k,U,X.h/f/o/{/}1h1k1s3e4`4l4q5^5a6U7Y7x8S8^8s9d9{:R:b:t;S;^;f;m<q<s<w<y<{=T=V=Y=^=`=b=d=h>^>_n<r<n<o<r<t<x<z<|=U=W=Z=_=a=c=e=i!d=T(v)d*]*f.l.o.s/a/m0O0x1g3j4^4j4n5t7_7b7y7|8Z8]9v:O:U;P;T;g;l;x>[>]`=U4P7e7h7l9j:v:y;{S=`.n3kT=a7g9m!U%Qi$d%O%Q%^%_%c*S*U*b*x*y/R/z0b0d0k0l0q4a5S8X9r>Q>Y>Z|*U$v)f*V*u+W/i/x0f0g4T4i5O5T5U5Y7r8W:T:z=q>O>PS0d*v0e#f<s#v$b$c$x${)z*W*Z*h+h+k,U,X.h/f/o/{/}1h1k1s3e4`4l4q5^5a6U7Y7x8S8^8s9d9{:R:b:t;S;^;f;m<q<s<w<y<{=T=V=Y=^=`=b=d=h>^>_n<t<n<o<r<t<x<z<|=U=W=Z=_=a=c=e=i!h=V(v)d*]*f.m.n.s/a/m0O0x1g3h3j4^4j4n5t7_7`7b7y7|8Z8]9v:O:U;P;T;g;l;x>[>]d=W4P7f7g7l9j9k:v:w:y;{S=b.o3lT=c7h9nrnOXst!V!Z#d%m&i&r&t&u&w,u,z2^2aQ&f!UR,r&ornOXst!V!Z#d%m&i&r&t&u&w,u,z2^2aR&f!UQ,[&^R1f,TsnOXst!V!Z#d%m&i&r&t&u&w,u,z2^2aQ1r,aS6T1u1vU8r6R6S6WS:a8t8uS;[:`:cQ;o;]R;y;pQ&m!VR,k&iR6a2OR:h8{W&Q|&V&W,QR1]+xQ&r!WR,u&sR,{&xT2_,z2aR-P&yQ-O&yR2h-PQ'z!{R-{'zSsOtQ#dXT%ps#dQ#OTR'|#OQ#RUR(O#RQ)|$uR/b)|Q#UVR(R#UQ#XWU(X#X(Y.SQ(Y#YR.S(ZQ-_'YR2s-_Q.w(zS3o.w3pR3p.xQ-g'aR2x-gY!rQ'a-g1q5}R'k!rQ/S)fR4U/SU#_W%h*ZU(`#_(a.TQ(a#`R.T([Q-c'^R2v-ct`OXst!V!Z#d%m&i&k&r&t&u&w,u,z2^2aS#hZ%eU#r`#h.^R.^(kQ(l#jQ.Z(hW.c(l.Z3Z7TQ3Z.[R7T3[Q)o$lR/Y)oQ$phR)u$pQ$`cU)b$`.O<lQ.O<YR<l)rQ/s*^W4e/s4f7v9uU4f/t/u/vS7v4g4hR9u7w$e*R$v(v)d)f*]*f*u*v+R+S+W.n.o.q.r.s/a/i/k/m/x0O0f0g0x1g3h3i3j4P4T4^4i4j4n5O5Q5T5U5Y5t7_7`7a7b7g7h7j7k7l7r7y7|8W8Z8]9j9k9l9v:O:T:U:v:w:x:y:z;P;T;g;l;x;{=q>O>P>[>]Q/|*fU4m/|4o7zQ4o0OR7z4nS*p$|*[R0[*px*T$v)f*u*v+W/x0f0g4T4i5T5U5Y7r8W:T:z=q>O>P!d.l(v)d*]*f.n.o.s/a/m0O0x1g3j4^4j4n5t7_7b7y7|8Z8]9v:O:U;P;T;g;l;x>[>]U/j*T.l7ea7e4P7g7h7l9j:v:y;{Q0c*uQ3k.nU5P0c3k9mR9m7g|*V$v)f*u*v+W/i/x0f0g4T4i5O5T5U5Y7r8W:T:z=q>O>P!h.m(v)d*]*f.n.o.s/a/m0O0x1g3h3j4^4j4n5t7_7`7b7y7|8Z8]9v:O:U;P;T;g;l;x>[>]U/l*V.m7fe7f4P7g7h7l9j9k:v:w:y;{Q0e*vQ3l.oU5R0e3l9nR9n7hQ*{%UR0i*{Q5_0xR8[5_Q+a%kR0w+aQ5x1lS8l5x:^R:^8mQ,^&_R1o,^Q5}1qR8o5}Q1},hS6_1}8|R8|6aQ1W+tW5j1W5l8c:XQ5l1ZQ8c5kR:X8dQ+y&QR1^+yQ2a,zR6o2aYrOXst#dQ&v!ZQ+c%mQ,t&rQ,v&tQ,w&uQ,y&wQ2[,uS2_,z2aR6n2^Q%opQ&z!_Q&}!aQ'P!bQ'R!cQ'r!uQ+b%lQ+n%zQ,S&XQ,j&mQ-R&|W-r'l't'u'xQ-y'pQ0Z*oQ1R+oQ1e,RS2Q,k,nQ2i-QQ2j-TQ2k-UQ3P-qW3R-t-u-x-zQ5c1SQ5o1aQ5s1gQ6X1wQ6c2SQ6m2]U6|3Q3T3WQ7P3UQ8_5dQ8g5qQ8i5tQ8n5|Q8w6YQ8}6bS9^6}7RQ9`7QQ:Y8eQ:d8xQ:i9OQ:p9_Q;W:ZQ;_:eQ;c:qQ;n;XR;q;`Q%zyQ'e!iQ'p!uU+o%{%|%}Q-X'VU-m'f'g'hS-q'l'vQ0S*kS1S+p+qQ2p-ZS2}-n-oQ3U-vS4r0T0WQ5d1TQ6x2wQ6{3OQ7Q3VU7}4t4u4xQ9|8PR;Q9}S$wi>QR*|%VU%Ui%V>QR0h*zQ$viS(v#v+kS)d$b$cQ)f$dQ*]$xS*f${*ZQ*u%OQ*v%QQ+R%^Q+S%_Q+W%cQ.n<qQ.o<sQ.q<wQ.r<yQ.s<{Q/a)zQ/i*SQ/k*UQ/m*WQ/x*bS0O*h/oQ0f*xQ0g*yl0x+h,X.h1k1s3e6U7Y8s9d:b:t;^;fQ1g,UQ3h=TQ3i=VQ3j=YS4P<n<oQ4T/RS4^/f4`Q4i/zQ4j/{Q4n/}Q5O0bQ5Q0dQ5T0kQ5U0lQ5Y0qQ5t1hQ7_=^Q7`=`Q7a=bQ7b=dQ7g<rQ7h<tQ7j<xQ7k<zQ7l<|Q7r4aQ7y4lQ7|4qQ8W5SQ8Z5^Q8]5aQ9j=ZQ9k=UQ9l=WQ9v7xQ:O8SQ:T8XQ:U8^Q:v=_Q:w=aQ:x=cQ:y=eQ:z9rQ;P9{Q;T:RQ;g=hQ;l;SQ;x;mQ;{=iQ=q>QQ>O>YQ>P>ZQ>[>^R>]>_Q+P%]Q.p<uR7i<vnpOXst!Z#d%m&r&t&u&w,u,z2^2aQ!fPS#fZ#oQ&|!`W'i!o*j0_4|Q(Q#SQ)R#{Q)s$nS,n&k&nQ,s&oQ-Q&{S-V'T/pQ-i'cQ.z)PQ/^)tQ0u+_Q0{+iQ2Y,rQ2{-kQ3c.iQ4Y/XQ5W0nQ6S1tQ6e2UQ6f2VQ6j2XQ6l2ZQ6q2cQ7]3fQ7o4VQ8u6VQ9R6gQ9S6hQ9U6kQ9h7^Q:c8vR:m9V#[cOPXZst!Z!`!o#d#o#{%m&k&n&o&r&t&u&w&{'T'c)P*j+_+i,r,u,z-k.i/p0_0n1t2U2V2X2Z2^2a2c3f4|6V6g6h6k7^8v9VQ#YWQ#eYQ%quQ%svS%uw!gS(T#W(WQ(Z#ZQ(u#uQ(z#xQ)S$OQ)T$PQ)U$QQ)V$RQ)W$SQ)X$TQ)Y$UQ)Z$VQ)[$WQ)]$XQ)_$ZQ)a$_Q)c$aQ)h$eW)r$n)t/X4VQ+f%tQ+z&RS-['X2qQ-z'sS.P(U.RQ.U(^Q.W(eQ.u(yQ.x({Q.|<WQ/O<ZQ/P<[Q/Q<_Q/d*OQ0r+YQ2o-YQ2t-aQ3Q-sQ3X.XQ3m.vQ3r<`Q3s<aQ3t<bQ3u<cQ3v<dQ3w<eQ3x<fQ3y<gQ3z<hQ3{<iQ3|<jQ3}.}Q4O<mQ4R<pQ4S<}Q4Z<kQ5Z0tQ5e1UQ6w=PQ6}3SQ7S3YQ7c3nQ7d=QQ7m=SQ7n=[Q8m5yQ9Z6uQ9_7OQ9i=]Q9o=fQ9p=gQ:q9aQ;Y:]Q;b:oQ<Y#SR=w>TR#[WR'Z!el!tQ!r!v!y!z'a'm'n'o-g-w1q5}6PS'V!e-^U*k$|*[*pS-Z'W'`S0W*l*rQ0`*sQ2w-eQ4x0^R4}0aR(|#xQ!fQT-f'a-g]!qQ!r'a-g1q5}Q#p]R'j<XR)g$dY!uQ'a-g1q5}Q'l!rS'v!v!yS'x!z6PS-v'm'nQ-x'oR3V-wT#kZ%eS#jZ%eS%km,qU(h#h#i#lS.[(i(jQ.`(kQ0v+`Q3[.]U3].^._.aS7U3^3_R9b7Vd#^W#W#Z%h(U(_*Z+[.V/or#gZm#h#i#l%e(i(j(k+`.].^._.a3^3_7VS*^$x*cQ/v*_Q2W,qQ2m-WQ4b/rQ6s2fQ7u4cQ9Y6tT=n'X+^V#aW%h*ZU#`W%h*ZS(V#W(_U([#Z+[/oS-]'X+^T.Q(U.VV'_!e%i*[Q$lfR)y$qT)n$l)oR4X/WT*`$x*cT*i${*ZQ0y+hQ1i,XQ3a.hQ5v1kQ6R1sQ7Z3eQ8t6UQ9e7YQ:`8sQ:r9dQ;]:bQ;e:tQ;p;^R;s;fnqOXst!Z#d%m&r&t&u&w,u,z2^2aQ&l!VR,j&itmOXst!U!V!Z#d%m&i&r&t&u&w,u,z2^2aR,q&oT%lm,qR1m,ZR,i&gQ&U|S,P&V&WR1`,QR+u&PT&p!W&sT&q!W&sT2`,z2a",
	nodeNames: "⚠ ArithOp ArithOp ?. JSXStartTag LineComment BlockComment Script Hashbang ExportDeclaration export Star as VariableName String Escape from ; default FunctionDeclaration async function VariableDefinition > < TypeParamList in out const TypeDefinition extends ThisType this LiteralType ArithOp Number BooleanLiteral TemplateType InterpolationEnd Interpolation InterpolationStart NullType null VoidType void TypeofType typeof MemberExpression . PropertyName [ TemplateString Escape Interpolation super RegExp ] ArrayExpression Spread , } { ObjectExpression Property async get set PropertyDefinition Block : NewTarget new NewExpression ) ( ArgList UnaryExpression delete LogicOp BitOp YieldExpression yield AwaitExpression await ParenthesizedExpression ClassExpression class ClassBody MethodDeclaration Decorator @ MemberExpression PrivatePropertyName CallExpression TypeArgList CompareOp < declare Privacy static abstract override PrivatePropertyDefinition PropertyDeclaration readonly accessor Optional TypeAnnotation Equals StaticBlock FunctionExpression ArrowFunction ParamList ParamList ArrayPattern ObjectPattern PatternProperty VariableDefinition Privacy readonly Arrow MemberExpression BinaryExpression ArithOp ArithOp ArithOp ArithOp BitOp CompareOp instanceof satisfies CompareOp BitOp BitOp BitOp LogicOp LogicOp ConditionalExpression LogicOp LogicOp AssignmentExpression UpdateOp PostfixExpression CallExpression InstantiationExpression TaggedTemplateExpression DynamicImport import ImportMeta JSXElement JSXSelfCloseEndTag JSXSelfClosingTag JSXIdentifier JSXBuiltin JSXIdentifier JSXNamespacedName JSXMemberExpression JSXSpreadAttribute JSXAttribute JSXAttributeValue JSXEscape JSXEndTag JSXOpenTag JSXFragmentTag JSXText JSXEscape JSXStartCloseTag JSXCloseTag PrefixCast < ArrowFunction TypeParamList SequenceExpression InstantiationExpression KeyofType keyof UniqueType unique ImportType InferredType infer TypeName ParenthesizedType FunctionSignature ParamList NewSignature IndexedType TupleType Label ArrayType ReadonlyType ObjectType MethodType PropertyType IndexSignature PropertyDefinition CallSignature TypePredicate asserts is NewSignature new UnionType LogicOp IntersectionType LogicOp ConditionalType ParameterizedType ClassDeclaration abstract implements type VariableDeclaration let var using TypeAliasDeclaration InterfaceDeclaration interface EnumDeclaration enum EnumBody NamespaceDeclaration namespace module AmbientDeclaration declare GlobalDeclaration global ClassDeclaration ClassBody AmbientFunctionDeclaration ExportGroup VariableName VariableName ImportDeclaration defer ImportGroup ForStatement for ForSpec ForInSpec ForOfSpec of WhileStatement while WithStatement with DoStatement do IfStatement if else SwitchStatement switch SwitchBody CaseLabel case DefaultLabel TryStatement try CatchClause catch FinallyClause finally ReturnStatement return ThrowStatement throw BreakStatement break ContinueStatement continue DebuggerStatement debugger LabeledStatement ExpressionStatement SingleExpression SingleClassItem",
	maxTerm: 381,
	context: trackNewline,
	nodeProps: [
		[
			"isolate",
			-8,
			5,
			6,
			14,
			37,
			39,
			51,
			53,
			55,
			""
		],
		[
			"group",
			-26,
			9,
			17,
			19,
			68,
			208,
			212,
			216,
			217,
			219,
			222,
			225,
			235,
			238,
			244,
			246,
			248,
			250,
			253,
			259,
			265,
			267,
			269,
			271,
			273,
			275,
			276,
			"Statement",
			-34,
			13,
			14,
			32,
			35,
			36,
			42,
			51,
			54,
			55,
			57,
			62,
			70,
			72,
			76,
			80,
			82,
			84,
			85,
			110,
			111,
			121,
			122,
			137,
			140,
			142,
			143,
			144,
			145,
			146,
			148,
			149,
			168,
			170,
			172,
			"Expression",
			-23,
			31,
			33,
			37,
			41,
			43,
			45,
			174,
			176,
			178,
			179,
			181,
			182,
			183,
			185,
			186,
			187,
			189,
			190,
			191,
			202,
			204,
			206,
			207,
			"Type",
			-3,
			88,
			103,
			109,
			"ClassItem"
		],
		[
			"openedBy",
			23,
			"<",
			38,
			"InterpolationStart",
			56,
			"[",
			60,
			"{",
			73,
			"(",
			161,
			"JSXStartCloseTag"
		],
		[
			"closedBy",
			-2,
			24,
			169,
			">",
			40,
			"InterpolationEnd",
			50,
			"]",
			61,
			"}",
			74,
			")",
			166,
			"JSXEndTag"
		]
	],
	propSources: [jsHighlight],
	skippedNodes: [
		0,
		5,
		6,
		279
	],
	repeatNodeCount: 37,
	tokenData: "$Fq07[R!bOX%ZXY+gYZ-yZ[+g[]%Z]^.c^p%Zpq+gqr/mrs3cst:_tuEruvJSvwLkwx! Yxy!'iyz!(sz{!)}{|!,q|}!.O}!O!,q!O!P!/Y!P!Q!9j!Q!R#:O!R![#<_![!]#I_!]!^#Jk!^!_#Ku!_!`$![!`!a$$v!a!b$*T!b!c$,r!c!}Er!}#O$-|#O#P$/W#P#Q$4o#Q#R$5y#R#SEr#S#T$7W#T#o$8b#o#p$<r#p#q$=h#q#r$>x#r#s$@U#s$f%Z$f$g+g$g#BYEr#BY#BZ$A`#BZ$ISEr$IS$I_$A`$I_$I|Er$I|$I}$Dk$I}$JO$Dk$JO$JTEr$JT$JU$A`$JU$KVEr$KV$KW$A`$KW&FUEr&FU&FV$A`&FV;'SEr;'S;=`I|<%l?HTEr?HT?HU$A`?HUOEr(n%d_$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z&j&hT$j&jO!^&c!_#o&c#p;'S&c;'S;=`&w<%lO&c&j&zP;=`<%l&c'|'U]$j&j([!bOY&}YZ&cZw&}wx&cx!^&}!^!_'}!_#O&}#O#P&c#P#o&}#o#p'}#p;'S&};'S;=`(l<%lO&}!b(SU([!bOY'}Zw'}x#O'}#P;'S'};'S;=`(f<%lO'}!b(iP;=`<%l'}'|(oP;=`<%l&}'[(y]$j&j(XpOY(rYZ&cZr(rrs&cs!^(r!^!_)r!_#O(r#O#P&c#P#o(r#o#p)r#p;'S(r;'S;=`*a<%lO(rp)wU(XpOY)rZr)rs#O)r#P;'S)r;'S;=`*Z<%lO)rp*^P;=`<%l)r'[*dP;=`<%l(r#S*nX(Xp([!bOY*gZr*grs'}sw*gwx)rx#O*g#P;'S*g;'S;=`+Z<%lO*g#S+^P;=`<%l*g(n+dP;=`<%l%Z07[+rq$j&j(Xp([!b'}0/lOX%ZXY+gYZ&cZ[+g[p%Zpq+gqr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p$f%Z$f$g+g$g#BY%Z#BY#BZ+g#BZ$IS%Z$IS$I_+g$I_$JT%Z$JT$JU+g$JU$KV%Z$KV$KW+g$KW&FU%Z&FU&FV+g&FV;'S%Z;'S;=`+a<%l?HT%Z?HT?HU+g?HUO%Z07[.ST(Y#S$j&j(O0/lO!^&c!_#o&c#p;'S&c;'S;=`&w<%lO&c07[.n_$j&j(Xp([!b(O0/lOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z)3p/x`$j&j!p),Q(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`0z!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KW1V`#w(Ch$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`2X!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KW2d_#w(Ch$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'At3l_(W':f$j&j([!bOY4kYZ5qZr4krs7nsw4kwx5qx!^4k!^!_8p!_#O4k#O#P5q#P#o4k#o#p8p#p;'S4k;'S;=`:X<%lO4k(^4r_$j&j([!bOY4kYZ5qZr4krs7nsw4kwx5qx!^4k!^!_8p!_#O4k#O#P5q#P#o4k#o#p8p#p;'S4k;'S;=`:X<%lO4k&z5vX$j&jOr5qrs6cs!^5q!^!_6y!_#o5q#o#p6y#p;'S5q;'S;=`7h<%lO5q&z6jT$e`$j&jO!^&c!_#o&c#p;'S&c;'S;=`&w<%lO&c`6|TOr6yrs7]s;'S6y;'S;=`7b<%lO6y`7bO$e``7eP;=`<%l6y&z7kP;=`<%l5q(^7w]$e`$j&j([!bOY&}YZ&cZw&}wx&cx!^&}!^!_'}!_#O&}#O#P&c#P#o&}#o#p'}#p;'S&};'S;=`(l<%lO&}!r8uZ([!bOY8pYZ6yZr8prs9hsw8pwx6yx#O8p#O#P6y#P;'S8p;'S;=`:R<%lO8p!r9oU$e`([!bOY'}Zw'}x#O'}#P;'S'};'S;=`(f<%lO'}!r:UP;=`<%l8p(^:[P;=`<%l4k%9[:hh$j&j(Xp([!bOY%ZYZ&cZq%Zqr<Srs&}st%ZtuCruw%Zwx(rx!^%Z!^!_*g!_!c%Z!c!}Cr!}#O%Z#O#P&c#P#R%Z#R#SCr#S#T%Z#T#oCr#o#p*g#p$g%Z$g;'SCr;'S;=`El<%lOCr(r<__WS$j&j(Xp([!bOY<SYZ&cZr<Srs=^sw<Swx@nx!^<S!^!_Bm!_#O<S#O#P>`#P#o<S#o#pBm#p;'S<S;'S;=`Cl<%lO<S(Q=g]WS$j&j([!bOY=^YZ&cZw=^wx>`x!^=^!^!_?q!_#O=^#O#P>`#P#o=^#o#p?q#p;'S=^;'S;=`@h<%lO=^&n>gXWS$j&jOY>`YZ&cZ!^>`!^!_?S!_#o>`#o#p?S#p;'S>`;'S;=`?k<%lO>`S?XSWSOY?SZ;'S?S;'S;=`?e<%lO?SS?hP;=`<%l?S&n?nP;=`<%l>`!f?xWWS([!bOY?qZw?qwx?Sx#O?q#O#P?S#P;'S?q;'S;=`@b<%lO?q!f@eP;=`<%l?q(Q@kP;=`<%l=^'`@w]WS$j&j(XpOY@nYZ&cZr@nrs>`s!^@n!^!_Ap!_#O@n#O#P>`#P#o@n#o#pAp#p;'S@n;'S;=`Bg<%lO@ntAwWWS(XpOYApZrAprs?Ss#OAp#O#P?S#P;'SAp;'S;=`Ba<%lOAptBdP;=`<%lAp'`BjP;=`<%l@n#WBvYWS(Xp([!bOYBmZrBmrs?qswBmwxApx#OBm#O#P?S#P;'SBm;'S;=`Cf<%lOBm#WCiP;=`<%lBm(rCoP;=`<%l<S%9[C}i$j&j(p%1l(Xp([!bOY%ZYZ&cZr%Zrs&}st%ZtuCruw%Zwx(rx!Q%Z!Q![Cr![!^%Z!^!_*g!_!c%Z!c!}Cr!}#O%Z#O#P&c#P#R%Z#R#SCr#S#T%Z#T#oCr#o#p*g#p$g%Z$g;'SCr;'S;=`El<%lOCr%9[EoP;=`<%lCr07[FRk$j&j(Xp([!b$^#t(U,2j(f$I[OY%ZYZ&cZr%Zrs&}st%ZtuEruw%Zwx(rx}%Z}!OGv!O!Q%Z!Q![Er![!^%Z!^!_*g!_!c%Z!c!}Er!}#O%Z#O#P&c#P#R%Z#R#SEr#S#T%Z#T#oEr#o#p*g#p$g%Z$g;'SEr;'S;=`I|<%lOEr+dHRk$j&j(Xp([!b$^#tOY%ZYZ&cZr%Zrs&}st%ZtuGvuw%Zwx(rx}%Z}!OGv!O!Q%Z!Q![Gv![!^%Z!^!_*g!_!c%Z!c!}Gv!}#O%Z#O#P&c#P#R%Z#R#SGv#S#T%Z#T#oGv#o#p*g#p$g%Z$g;'SGv;'S;=`Iv<%lOGv+dIyP;=`<%lGv07[JPP;=`<%lEr(KWJ_`$j&j(Xp([!b#q(ChOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KWKl_$j&j$R(Ch(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z,#xLva({+JY$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sv%ZvwM{wx(rx!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KWNW`$j&j#{(Ch(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'At! c_(Z';W$j&j(XpOY!!bYZ!#hZr!!brs!#hsw!!bwx!$xx!^!!b!^!_!%z!_#O!!b#O#P!#h#P#o!!b#o#p!%z#p;'S!!b;'S;=`!'c<%lO!!b'l!!i_$j&j(XpOY!!bYZ!#hZr!!brs!#hsw!!bwx!$xx!^!!b!^!_!%z!_#O!!b#O#P!#h#P#o!!b#o#p!%z#p;'S!!b;'S;=`!'c<%lO!!b&z!#mX$j&jOw!#hwx6cx!^!#h!^!_!$Y!_#o!#h#o#p!$Y#p;'S!#h;'S;=`!$r<%lO!#h`!$]TOw!$Ywx7]x;'S!$Y;'S;=`!$l<%lO!$Y`!$oP;=`<%l!$Y&z!$uP;=`<%l!#h'l!%R]$e`$j&j(XpOY(rYZ&cZr(rrs&cs!^(r!^!_)r!_#O(r#O#P&c#P#o(r#o#p)r#p;'S(r;'S;=`*a<%lO(r!Q!&PZ(XpOY!%zYZ!$YZr!%zrs!$Ysw!%zwx!&rx#O!%z#O#P!$Y#P;'S!%z;'S;=`!']<%lO!%z!Q!&yU$e`(XpOY)rZr)rs#O)r#P;'S)r;'S;=`*Z<%lO)r!Q!'`P;=`<%l!%z'l!'fP;=`<%l!!b/5|!'t_!l/.^$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z#&U!)O_!k!Lf$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z-!n!*[b$j&j(Xp([!b(V%&f#r(ChOY%ZYZ&cZr%Zrs&}sw%Zwx(rxz%Zz{!+d{!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KW!+o`$j&j(Xp([!b#o(ChOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z+;x!,|`$j&j(Xp([!br+4YOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z,$U!.Z_!]+Jf$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z07[!/ec$j&j(Xp([!b!Q.2^OY%ZYZ&cZr%Zrs&}sw%Zwx(rx!O%Z!O!P!0p!P!Q%Z!Q![!3Y![!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z#%|!0ya$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!O%Z!O!P!2O!P!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z#%|!2Z_![!L^$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad!3eg$j&j(Xp([!bs'9tOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!Q%Z!Q![!3Y![!^%Z!^!_*g!_!g%Z!g!h!4|!h#O%Z#O#P&c#P#R%Z#R#S!3Y#S#X%Z#X#Y!4|#Y#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad!5Vg$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx{%Z{|!6n|}%Z}!O!6n!O!Q%Z!Q![!8S![!^%Z!^!_*g!_#O%Z#O#P&c#P#R%Z#R#S!8S#S#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad!6wc$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!Q%Z!Q![!8S![!^%Z!^!_*g!_#O%Z#O#P&c#P#R%Z#R#S!8S#S#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad!8_c$j&j(Xp([!bs'9tOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!Q%Z!Q![!8S![!^%Z!^!_*g!_#O%Z#O#P&c#P#R%Z#R#S!8S#S#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z07[!9uf$j&j(Xp([!b#p(ChOY!;ZYZ&cZr!;Zrs!<nsw!;Zwx!Lcxz!;Zz{#-}{!P!;Z!P!Q#/d!Q!^!;Z!^!_#(i!_!`#7S!`!a#8i!a!}!;Z!}#O#,f#O#P!Dy#P#o!;Z#o#p#(i#p;'S!;Z;'S;=`#-w<%lO!;Z?O!;fb$j&j(Xp([!b!X7`OY!;ZYZ&cZr!;Zrs!<nsw!;Zwx!Lcx!P!;Z!P!Q#&`!Q!^!;Z!^!_#(i!_!}!;Z!}#O#,f#O#P!Dy#P#o!;Z#o#p#(i#p;'S!;Z;'S;=`#-w<%lO!;Z>^!<w`$j&j([!b!X7`OY!<nYZ&cZw!<nwx!=yx!P!<n!P!Q!Eq!Q!^!<n!^!_!Gr!_!}!<n!}#O!KS#O#P!Dy#P#o!<n#o#p!Gr#p;'S!<n;'S;=`!L]<%lO!<n<z!>Q^$j&j!X7`OY!=yYZ&cZ!P!=y!P!Q!>|!Q!^!=y!^!_!@c!_!}!=y!}#O!CW#O#P!Dy#P#o!=y#o#p!@c#p;'S!=y;'S;=`!Ek<%lO!=y<z!?Td$j&j!X7`O!^&c!_#W&c#W#X!>|#X#Z&c#Z#[!>|#[#]&c#]#^!>|#^#a&c#a#b!>|#b#g&c#g#h!>|#h#i&c#i#j!>|#j#k!>|#k#m&c#m#n!>|#n#o&c#p;'S&c;'S;=`&w<%lO&c7`!@hX!X7`OY!@cZ!P!@c!P!Q!AT!Q!}!@c!}#O!Ar#O#P!Bq#P;'S!@c;'S;=`!CQ<%lO!@c7`!AYW!X7`#W#X!AT#Z#[!AT#]#^!AT#a#b!AT#g#h!AT#i#j!AT#j#k!AT#m#n!AT7`!AuVOY!ArZ#O!Ar#O#P!B[#P#Q!@c#Q;'S!Ar;'S;=`!Bk<%lO!Ar7`!B_SOY!ArZ;'S!Ar;'S;=`!Bk<%lO!Ar7`!BnP;=`<%l!Ar7`!BtSOY!@cZ;'S!@c;'S;=`!CQ<%lO!@c7`!CTP;=`<%l!@c<z!C][$j&jOY!CWYZ&cZ!^!CW!^!_!Ar!_#O!CW#O#P!DR#P#Q!=y#Q#o!CW#o#p!Ar#p;'S!CW;'S;=`!Ds<%lO!CW<z!DWX$j&jOY!CWYZ&cZ!^!CW!^!_!Ar!_#o!CW#o#p!Ar#p;'S!CW;'S;=`!Ds<%lO!CW<z!DvP;=`<%l!CW<z!EOX$j&jOY!=yYZ&cZ!^!=y!^!_!@c!_#o!=y#o#p!@c#p;'S!=y;'S;=`!Ek<%lO!=y<z!EnP;=`<%l!=y>^!Ezl$j&j([!b!X7`OY&}YZ&cZw&}wx&cx!^&}!^!_'}!_#O&}#O#P&c#P#W&}#W#X!Eq#X#Z&}#Z#[!Eq#[#]&}#]#^!Eq#^#a&}#a#b!Eq#b#g&}#g#h!Eq#h#i&}#i#j!Eq#j#k!Eq#k#m&}#m#n!Eq#n#o&}#o#p'}#p;'S&};'S;=`(l<%lO&}8r!GyZ([!b!X7`OY!GrZw!Grwx!@cx!P!Gr!P!Q!Hl!Q!}!Gr!}#O!JU#O#P!Bq#P;'S!Gr;'S;=`!J|<%lO!Gr8r!Hse([!b!X7`OY'}Zw'}x#O'}#P#W'}#W#X!Hl#X#Z'}#Z#[!Hl#[#]'}#]#^!Hl#^#a'}#a#b!Hl#b#g'}#g#h!Hl#h#i'}#i#j!Hl#j#k!Hl#k#m'}#m#n!Hl#n;'S'};'S;=`(f<%lO'}8r!JZX([!bOY!JUZw!JUwx!Arx#O!JU#O#P!B[#P#Q!Gr#Q;'S!JU;'S;=`!Jv<%lO!JU8r!JyP;=`<%l!JU8r!KPP;=`<%l!Gr>^!KZ^$j&j([!bOY!KSYZ&cZw!KSwx!CWx!^!KS!^!_!JU!_#O!KS#O#P!DR#P#Q!<n#Q#o!KS#o#p!JU#p;'S!KS;'S;=`!LV<%lO!KS>^!LYP;=`<%l!KS>^!L`P;=`<%l!<n=l!Ll`$j&j(Xp!X7`OY!LcYZ&cZr!Lcrs!=ys!P!Lc!P!Q!Mn!Q!^!Lc!^!_# o!_!}!Lc!}#O#%P#O#P!Dy#P#o!Lc#o#p# o#p;'S!Lc;'S;=`#&Y<%lO!Lc=l!Mwl$j&j(Xp!X7`OY(rYZ&cZr(rrs&cs!^(r!^!_)r!_#O(r#O#P&c#P#W(r#W#X!Mn#X#Z(r#Z#[!Mn#[#](r#]#^!Mn#^#a(r#a#b!Mn#b#g(r#g#h!Mn#h#i(r#i#j!Mn#j#k!Mn#k#m(r#m#n!Mn#n#o(r#o#p)r#p;'S(r;'S;=`*a<%lO(r8Q# vZ(Xp!X7`OY# oZr# ors!@cs!P# o!P!Q#!i!Q!}# o!}#O#$R#O#P!Bq#P;'S# o;'S;=`#$y<%lO# o8Q#!pe(Xp!X7`OY)rZr)rs#O)r#P#W)r#W#X#!i#X#Z)r#Z#[#!i#[#])r#]#^#!i#^#a)r#a#b#!i#b#g)r#g#h#!i#h#i)r#i#j#!i#j#k#!i#k#m)r#m#n#!i#n;'S)r;'S;=`*Z<%lO)r8Q#$WX(XpOY#$RZr#$Rrs!Ars#O#$R#O#P!B[#P#Q# o#Q;'S#$R;'S;=`#$s<%lO#$R8Q#$vP;=`<%l#$R8Q#$|P;=`<%l# o=l#%W^$j&j(XpOY#%PYZ&cZr#%Prs!CWs!^#%P!^!_#$R!_#O#%P#O#P!DR#P#Q!Lc#Q#o#%P#o#p#$R#p;'S#%P;'S;=`#&S<%lO#%P=l#&VP;=`<%l#%P=l#&]P;=`<%l!Lc?O#&kn$j&j(Xp([!b!X7`OY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#W%Z#W#X#&`#X#Z%Z#Z#[#&`#[#]%Z#]#^#&`#^#a%Z#a#b#&`#b#g%Z#g#h#&`#h#i%Z#i#j#&`#j#k#&`#k#m%Z#m#n#&`#n#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z9d#(r](Xp([!b!X7`OY#(iZr#(irs!Grsw#(iwx# ox!P#(i!P!Q#)k!Q!}#(i!}#O#+`#O#P!Bq#P;'S#(i;'S;=`#,`<%lO#(i9d#)th(Xp([!b!X7`OY*gZr*grs'}sw*gwx)rx#O*g#P#W*g#W#X#)k#X#Z*g#Z#[#)k#[#]*g#]#^#)k#^#a*g#a#b#)k#b#g*g#g#h#)k#h#i*g#i#j#)k#j#k#)k#k#m*g#m#n#)k#n;'S*g;'S;=`+Z<%lO*g9d#+gZ(Xp([!bOY#+`Zr#+`rs!JUsw#+`wx#$Rx#O#+`#O#P!B[#P#Q#(i#Q;'S#+`;'S;=`#,Y<%lO#+`9d#,]P;=`<%l#+`9d#,cP;=`<%l#(i?O#,o`$j&j(Xp([!bOY#,fYZ&cZr#,frs!KSsw#,fwx#%Px!^#,f!^!_#+`!_#O#,f#O#P!DR#P#Q!;Z#Q#o#,f#o#p#+`#p;'S#,f;'S;=`#-q<%lO#,f?O#-tP;=`<%l#,f?O#-zP;=`<%l!;Z07[#.[b$j&j(Xp([!b(P0/l!X7`OY!;ZYZ&cZr!;Zrs!<nsw!;Zwx!Lcx!P!;Z!P!Q#&`!Q!^!;Z!^!_#(i!_!}!;Z!}#O#,f#O#P!Dy#P#o!;Z#o#p#(i#p;'S!;Z;'S;=`#-w<%lO!;Z07[#/o_$j&j(Xp([!bT0/lOY#/dYZ&cZr#/drs#0nsw#/dwx#4Ox!^#/d!^!_#5}!_#O#/d#O#P#1p#P#o#/d#o#p#5}#p;'S#/d;'S;=`#6|<%lO#/d06j#0w]$j&j([!bT0/lOY#0nYZ&cZw#0nwx#1px!^#0n!^!_#3R!_#O#0n#O#P#1p#P#o#0n#o#p#3R#p;'S#0n;'S;=`#3x<%lO#0n05W#1wX$j&jT0/lOY#1pYZ&cZ!^#1p!^!_#2d!_#o#1p#o#p#2d#p;'S#1p;'S;=`#2{<%lO#1p0/l#2iST0/lOY#2dZ;'S#2d;'S;=`#2u<%lO#2d0/l#2xP;=`<%l#2d05W#3OP;=`<%l#1p01O#3YW([!bT0/lOY#3RZw#3Rwx#2dx#O#3R#O#P#2d#P;'S#3R;'S;=`#3r<%lO#3R01O#3uP;=`<%l#3R06j#3{P;=`<%l#0n05x#4X]$j&j(XpT0/lOY#4OYZ&cZr#4Ors#1ps!^#4O!^!_#5Q!_#O#4O#O#P#1p#P#o#4O#o#p#5Q#p;'S#4O;'S;=`#5w<%lO#4O00^#5XW(XpT0/lOY#5QZr#5Qrs#2ds#O#5Q#O#P#2d#P;'S#5Q;'S;=`#5q<%lO#5Q00^#5tP;=`<%l#5Q05x#5zP;=`<%l#4O01p#6WY(Xp([!bT0/lOY#5}Zr#5}rs#3Rsw#5}wx#5Qx#O#5}#O#P#2d#P;'S#5};'S;=`#6v<%lO#5}01p#6yP;=`<%l#5}07[#7PP;=`<%l#/d)3h#7ab$j&j$R(Ch(Xp([!b!X7`OY!;ZYZ&cZr!;Zrs!<nsw!;Zwx!Lcx!P!;Z!P!Q#&`!Q!^!;Z!^!_#(i!_!}!;Z!}#O#,f#O#P!Dy#P#o!;Z#o#p#(i#p;'S!;Z;'S;=`#-w<%lO!;ZAt#8vb$[#t$j&j(Xp([!b!X7`OY!;ZYZ&cZr!;Zrs!<nsw!;Zwx!Lcx!P!;Z!P!Q#&`!Q!^!;Z!^!_#(i!_!}!;Z!}#O#,f#O#P!Dy#P#o!;Z#o#p#(i#p;'S!;Z;'S;=`#-w<%lO!;Z'Ad#:Zp$j&j(Xp([!bs'9tOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!O%Z!O!P!3Y!P!Q%Z!Q![#<_![!^%Z!^!_*g!_!g%Z!g!h!4|!h#O%Z#O#P&c#P#R%Z#R#S#<_#S#U%Z#U#V#?i#V#X%Z#X#Y!4|#Y#b%Z#b#c#>_#c#d#Bq#d#l%Z#l#m#Es#m#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad#<jk$j&j(Xp([!bs'9tOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!O%Z!O!P!3Y!P!Q%Z!Q![#<_![!^%Z!^!_*g!_!g%Z!g!h!4|!h#O%Z#O#P&c#P#R%Z#R#S#<_#S#X%Z#X#Y!4|#Y#b%Z#b#c#>_#c#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad#>j_$j&j(Xp([!bs'9tOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad#?rd$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!Q%Z!Q!R#AQ!R!S#AQ!S!^%Z!^!_*g!_#O%Z#O#P&c#P#R%Z#R#S#AQ#S#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad#A]f$j&j(Xp([!bs'9tOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!Q%Z!Q!R#AQ!R!S#AQ!S!^%Z!^!_*g!_#O%Z#O#P&c#P#R%Z#R#S#AQ#S#b%Z#b#c#>_#c#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad#Bzc$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!Q%Z!Q!Y#DV!Y!^%Z!^!_*g!_#O%Z#O#P&c#P#R%Z#R#S#DV#S#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad#Dbe$j&j(Xp([!bs'9tOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!Q%Z!Q!Y#DV!Y!^%Z!^!_*g!_#O%Z#O#P&c#P#R%Z#R#S#DV#S#b%Z#b#c#>_#c#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad#E|g$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!Q%Z!Q![#Ge![!^%Z!^!_*g!_!c%Z!c!i#Ge!i#O%Z#O#P&c#P#R%Z#R#S#Ge#S#T%Z#T#Z#Ge#Z#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z'Ad#Gpi$j&j(Xp([!bs'9tOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!Q%Z!Q![#Ge![!^%Z!^!_*g!_!c%Z!c!i#Ge!i#O%Z#O#P&c#P#R%Z#R#S#Ge#S#T%Z#T#Z#Ge#Z#b%Z#b#c#>_#c#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z*)x#Il_!g$b$j&j$P)Lv(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z)[#Jv_al$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z04f#LS^h#)`#R-<U(Xp([!b$o7`OY*gZr*grs'}sw*gwx)rx!P*g!P!Q#MO!Q!^*g!^!_#Mt!_!`$ f!`#O*g#P;'S*g;'S;=`+Z<%lO*g(n#MXX$l&j(Xp([!bOY*gZr*grs'}sw*gwx)rx#O*g#P;'S*g;'S;=`+Z<%lO*g(El#M}Z#s(Ch(Xp([!bOY*gZr*grs'}sw*gwx)rx!_*g!_!`#Np!`#O*g#P;'S*g;'S;=`+Z<%lO*g(El#NyX$R(Ch(Xp([!bOY*gZr*grs'}sw*gwx)rx#O*g#P;'S*g;'S;=`+Z<%lO*g(El$ oX#t(Ch(Xp([!bOY*gZr*grs'}sw*gwx)rx#O*g#P;'S*g;'S;=`+Z<%lO*g*)x$!ga#`*!Y$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`0z!`!a$#l!a#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(K[$#w_#l(Cl$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z*)x$%Vag!*r#t(Ch$g#|$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`$&[!`!a$'f!a#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KW$&g_#t(Ch$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KW$'qa#s(Ch$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`Ka!`!a$(v!a#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KW$)R`#s(Ch$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(Kd$*`a(s(Ct$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!a%Z!a!b$+e!b#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KW$+p`$j&j#|(Ch(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z%#`$,}_!|$Ip$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z04f$.X_!S0,v$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(n$/]Z$j&jO!^$0O!^!_$0f!_#i$0O#i#j$0k#j#l$0O#l#m$2^#m#o$0O#o#p$0f#p;'S$0O;'S;=`$4i<%lO$0O(n$0VT_#S$j&jO!^&c!_#o&c#p;'S&c;'S;=`&w<%lO&c#S$0kO_#S(n$0p[$j&jO!Q&c!Q![$1f![!^&c!_!c&c!c!i$1f!i#T&c#T#Z$1f#Z#o&c#o#p$3|#p;'S&c;'S;=`&w<%lO&c(n$1kZ$j&jO!Q&c!Q![$2^![!^&c!_!c&c!c!i$2^!i#T&c#T#Z$2^#Z#o&c#p;'S&c;'S;=`&w<%lO&c(n$2cZ$j&jO!Q&c!Q![$3U![!^&c!_!c&c!c!i$3U!i#T&c#T#Z$3U#Z#o&c#p;'S&c;'S;=`&w<%lO&c(n$3ZZ$j&jO!Q&c!Q![$0O![!^&c!_!c&c!c!i$0O!i#T&c#T#Z$0O#Z#o&c#p;'S&c;'S;=`&w<%lO&c#S$4PR!Q![$4Y!c!i$4Y#T#Z$4Y#S$4]S!Q![$4Y!c!i$4Y#T#Z$4Y#q#r$0f(n$4lP;=`<%l$0O#1[$4z_!Y#)l$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z(KW$6U`#y(Ch$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z+;p$7c_$j&j(Xp([!b(b+4QOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z07[$8qk$j&j(Xp([!b(U,2j$`#t(f$I[OY%ZYZ&cZr%Zrs&}st%Ztu$8buw%Zwx(rx}%Z}!O$:f!O!Q%Z!Q![$8b![!^%Z!^!_*g!_!c%Z!c!}$8b!}#O%Z#O#P&c#P#R%Z#R#S$8b#S#T%Z#T#o$8b#o#p*g#p$g%Z$g;'S$8b;'S;=`$<l<%lO$8b+d$:qk$j&j(Xp([!b$`#tOY%ZYZ&cZr%Zrs&}st%Ztu$:fuw%Zwx(rx}%Z}!O$:f!O!Q%Z!Q![$:f![!^%Z!^!_*g!_!c%Z!c!}$:f!}#O%Z#O#P&c#P#R%Z#R#S$:f#S#T%Z#T#o$:f#o#p*g#p$g%Z$g;'S$:f;'S;=`$<f<%lO$:f+d$<iP;=`<%l$:f07[$<oP;=`<%l$8b#Jf$<{X!_#Hb(Xp([!bOY*gZr*grs'}sw*gwx)rx#O*g#P;'S*g;'S;=`+Z<%lO*g,#x$=sa(z+JY$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_!`Ka!`#O%Z#O#P&c#P#o%Z#o#p*g#p#q$+e#q;'S%Z;'S;=`+a<%lO%Z)>v$?V_!^(CdvBr$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z?O$@a_!q7`$j&j(Xp([!bOY%ZYZ&cZr%Zrs&}sw%Zwx(rx!^%Z!^!_*g!_#O%Z#O#P&c#P#o%Z#o#p*g#p;'S%Z;'S;=`+a<%lO%Z07[$Aq|$j&j(Xp([!b'}0/l$^#t(U,2j(f$I[OX%ZXY+gYZ&cZ[+g[p%Zpq+gqr%Zrs&}st%ZtuEruw%Zwx(rx}%Z}!OGv!O!Q%Z!Q![Er![!^%Z!^!_*g!_!c%Z!c!}Er!}#O%Z#O#P&c#P#R%Z#R#SEr#S#T%Z#T#oEr#o#p*g#p$f%Z$f$g+g$g#BYEr#BY#BZ$A`#BZ$ISEr$IS$I_$A`$I_$JTEr$JT$JU$A`$JU$KVEr$KV$KW$A`$KW&FUEr&FU&FV$A`&FV;'SEr;'S;=`I|<%l?HTEr?HT?HU$A`?HUOEr07[$D|k$j&j(Xp([!b(O0/l$^#t(U,2j(f$I[OY%ZYZ&cZr%Zrs&}st%ZtuEruw%Zwx(rx}%Z}!OGv!O!Q%Z!Q![Er![!^%Z!^!_*g!_!c%Z!c!}Er!}#O%Z#O#P&c#P#R%Z#R#SEr#S#T%Z#T#oEr#o#p*g#p$g%Z$g;'SEr;'S;=`I|<%lOEr",
	tokenizers: [
		noSemicolon,
		noSemicolonType,
		operatorToken,
		jsx,
		2,
		3,
		4,
		5,
		6,
		7,
		8,
		9,
		10,
		11,
		12,
		13,
		14,
		insertSemicolon,
		new LocalTokenGroup("$S~RRtu[#O#Pg#S#T#|~_P#o#pb~gOx~~jVO#i!P#i#j!U#j#l!P#l#m!q#m;'S!P;'S;=`#v<%lO!P~!UO!U~~!XS!Q![!e!c!i!e#T#Z!e#o#p#Z~!hR!Q![!q!c!i!q#T#Z!q~!tR!Q![!}!c!i!}#T#Z!}~#QR!Q![!P!c!i!P#T#Z!P~#^R!Q![#g!c!i#g#T#Z#g~#jS!Q![#g!c!i#g#T#Z#g#q#r!P~#yP;=`<%l!P~$RO(d~~", 141, 341),
		new LocalTokenGroup("j~RQYZXz{^~^O(R~~aP!P!Qd~iO(S~~", 25, 324)
	],
	topRules: {
		"Script": [0, 7],
		"SingleExpression": [1, 277],
		"SingleClassItem": [2, 278]
	},
	dialects: {
		jsx: 0,
		ts: 15179
	},
	dynamicPrecedences: {
		"80": 1,
		"82": 1,
		"94": 1,
		"170": 1,
		"200": 1
	},
	specialized: [
		{
			term: 328,
			get: (value) => spec_identifier[value] || -1
		},
		{
			term: 344,
			get: (value) => spec_word[value] || -1
		},
		{
			term: 95,
			get: (value) => spec_LessThan[value] || -1
		}
	],
	tokenPrec: 15205
});
// src/core/run.ts
/** An error in a song's code, with its 1-based line and column when known. */
var EvaluationError = class extends Error {
	line;
	column;
	offset;
	constructor(message, line, column, offset) {
		super(line === void 0 ? message : `Line ${line}: ${message}`);
		this.line = line;
		this.column = column;
		this.offset = offset;
		this.name = "EvaluationError";
	}
};
/** The helper the rewritten code calls for each string literal. */
const SITE = "__walzer_site";
/** The names of the language as one object, for imports that rename them. */
const NAMES = "__walzer_names";
/** `walzerjs` (the npm package) and its subpaths: the modules a song may import. */
function isWalzerModule(specifier) {
	return /^walzerjs(?:\/|$)/.test(specifier);
}
/** `"key": value` in an object literal or a class body. */
function isPropertyKey(node) {
	const parent = node.parent;
	if (!parent) return false;
	if (parent.name === "Property" || parent.name === "PropertyDefinition") return node.nextSibling?.name === ":" || parent.firstChild === node;
	return parent.name === "MethodDeclaration";
}
/**
* What a walzerjs import declares besides names that are in scope anyway:
* `import { sound as drums }` and `import * as walzer`.
*/
function renamedImports(stmt, source) {
	const text = (node) => source.slice(node.from, node.to);
	const out = [];
	const star = stmt.getChild("Star");
	const local = star?.nextSibling?.nextSibling;
	if (star && local?.name === "VariableDefinition") out.push(`const ${text(local)} = ${NAMES};`);
	const renamed = [];
	const group = stmt.getChild("ImportGroup");
	for (let node = group?.firstChild; node; node = node.nextSibling) {
		const as = node.nextSibling;
		const to = as?.nextSibling;
		if (node.name === "VariableName" && as?.name === "as" && to?.name === "VariableDefinition") renamed.push(`${text(node)}: ${text(to)}`);
	}
	if (renamed.length) out.push(`const { ${renamed.join(", ")} } = ${NAMES};`);
	return out.join(" ");
}
/**
* The code as the runner executes it: imports and `export` blanked, string literals
* wrapped. Line breaks are kept, so line numbers match the source. `foreign` lists
* imports of anything but walzerjs; `edits` are the changes made, in source order.
*/
function prepare(source) {
	const tree = parser.parse(source);
	const edits = [];
	const foreign = [];
	const blank = (from, to) => edits.push({
		from,
		to,
		text: source.slice(from, to).replace(/[^\n]/g, " ")
	});
	for (let stmt = tree.topNode.firstChild; stmt; stmt = stmt.nextSibling) if (stmt.name === "ImportDeclaration") {
		const from = stmt.getChild("String");
		const specifier = from ? source.slice(from.from + 1, from.to - 1) : "";
		if (!isWalzerModule(specifier)) foreign.push({
			specifier,
			at: stmt.from
		});
		else {
			const renamed = renamedImports(stmt, source);
			const lines = source.slice(stmt.from, stmt.to).replace(/[^\n]/g, "");
			if (renamed) edits.push({
				from: stmt.from,
				to: stmt.to,
				text: renamed + lines
			});
			else blank(stmt.from, stmt.to);
		}
	} else if (stmt.name === "ExportDeclaration") {
		let next = stmt.firstChild?.nextSibling;
		while (next?.name === "LineComment" || next?.name === "BlockComment") next = next.nextSibling;
		if (next?.name === "default") blank(stmt.from, next.to);
		else if (next && next.name !== "ExportGroup" && next.name !== "*") blank(stmt.from, next.from);
		else blank(stmt.from, stmt.to);
	}
	const blanked = (node) => edits.some((e) => e.from <= node.from && node.to <= e.to);
	const visit = (node) => {
		const quoted = node.name === "String";
		const template = node.name === "TemplateString" && !node.getChild("Interpolation") && node.parent?.name !== "TaggedTemplateExpression";
		if (quoted || template) {
			if (!source.slice(node.from + 1, node.to - 1).includes("\\") && !isPropertyKey(node) && node.parent?.name !== "ImportDeclaration" && node.parent?.name !== "ExportDeclaration" && !blanked(node)) {
				edits.push({
					from: node.from,
					to: node.from,
					text: `${SITE}(`
				});
				edits.push({
					from: node.to,
					to: node.to,
					text: `,${node.from + 1})`
				});
			}
			return;
		}
		for (let child = node.firstChild; child; child = child.nextSibling) visit(child);
	};
	visit(tree.topNode);
	edits.sort((a, b) => a.from - b.from || a.to - b.to);
	let code = "";
	let at = 0;
	const made = [];
	for (const edit of edits) {
		if (edit.from < at) continue;
		code += source.slice(at, edit.from) + edit.text;
		at = edit.to;
		made.push(edit);
	}
	return {
		code: code + source.slice(at),
		foreign,
		edits: made
	};
}
/**
* The column in the source of a column in the code that ran: the text added in front of
* it on its line (the calls around strings) is taken off again.
*/
function sourceColumn(source, edits, line, column) {
	let begin = 0;
	for (let i = 1; i < line; i++) begin = source.indexOf("\n", begin) + 1;
	const newline = source.indexOf("\n", begin);
	const end = newline < 0 ? source.length : newline;
	let added = 0;
	for (const edit of edits) {
		if (edit.from < begin || edit.from > end) continue;
		const growth = edit.text.length - (edit.to - edit.from);
		const at = edit.from - begin + added;
		if (column - 1 < at) break;
		if (column - 1 < at + edit.text.length) return edit.from - begin + 1;
		added += growth;
	}
	return Math.max(1, column - added);
}
/** The first syntax error in `source`, as an offset. */
function syntaxErrorOffset(source) {
	let found;
	parser.parse(source).iterate({ enter(node) {
		if (found !== void 0) return false;
		if (node.type.isError) {
			found = node.from;
			return false;
		}
	} });
	return found;
}
/** 1-based line and column of an offset in `source`. */
function lineColumn(source, offset) {
	let line = 1;
	let start = 0;
	for (let i = 0; i < offset && i < source.length; i++) if (source[i] === "\n") {
		line++;
		start = i + 1;
	}
	return {
		line,
		column: offset - start + 1
	};
}
function stackPosition(error) {
	const stack = error instanceof Error ? String(error.stack ?? "") : "";
	const m = /<anonymous>:(\d+):(\d+)/.exec(stack);
	return m ? {
		line: Number(m[1]),
		column: Number(m[2])
	} : void 0;
}
/** Lines the Function constructor adds before the body. */
let headerLines;
function functionHeaderLines() {
	if (headerLines !== void 0) return headerLines;
	try {
		new Function("\"use strict\";{\nthrow new Error(\"x\")\n}")();
	} catch (error) {
		const line = stackPosition(error)?.line;
		headerLines = line === void 0 ? 0 : line - 1;
	}
	return headerLines ?? 0;
}
function runtimeError(error, source, edits) {
	if (error instanceof EvaluationError) return error;
	const message = error instanceof Error ? error.message : String(error);
	if (error instanceof NotationError && error.offset !== void 0) {
		const where = lineColumn(source, error.offset);
		return new EvaluationError(message, where.line, where.column, error.offset);
	}
	const position = stackPosition(error);
	if (position) {
		const line = position.line - functionHeaderLines();
		if (line >= 1 && line <= source.split("\n").length) return new EvaluationError(message, line, sourceColumn(source, edits, line, position.column));
	}
	return new EvaluationError(message);
}
/** Runs a song's code and returns its Program. Throws EvaluationError. */
function evaluate(source, options = {}) {
	const maxLength = options.maxLength ?? 1e5;
	if (source.length > maxLength) throw new EvaluationError(`The code exceeds ${maxLength.toLocaleString("en")} characters.`);
	const { code, foreign, edits } = prepare(source);
	if (foreign.length) {
		const { specifier, at } = foreign[0];
		const where = lineColumn(source, at);
		throw new EvaluationError(`Only walzerjs can be imported here, not "${specifier}".`, where.line, where.column, at);
	}
	let program;
	let calls = 0;
	const names = {
		...language_exports,
		song: (...args) => {
			if (++calls > 1) throw new Error("A file holds one song: call song() once.");
			return program = song(...args);
		}
	};
	const scope = {
		...names,
		[SITE]: markSite,
		[NAMES]: names
	};
	let run;
	try {
		run = new Function(...Object.keys(scope), `"use strict";{\n${code}\n}`);
	} catch (error) {
		const offset = syntaxErrorOffset(source);
		const where = offset === void 0 ? void 0 : lineColumn(source, offset);
		throw new EvaluationError(error instanceof Error ? error.message : String(error), where?.line, where?.column, offset);
	}
	takeSamples();
	try {
		trackingSites(() => run(...Object.values(scope)));
	} catch (error) {
		throw runtimeError(error, source, edits);
	} finally {
		takeSamples();
	}
	if (!program) throw new EvaluationError("The song is missing: end with export default song(options, { kick, bass }).");
	program.source = source;
	return program;
}
// src/score/types.ts
/** Score v2 limits (matched by native/src/v2/score.rs). */
const LIMITS = {
	events: 1e5,
	tracks: 32,
	buses: 16,
	busChanges: 1024,
	reverbs: 16,
	reverbSeconds: 40,
	assets: 256,
	paramKeys: 64,
	arrayLength: 64,
	string: 200,
	seconds: 2048,
	gate: 2048,
	tail: 15,
	bars: 1024
};
/** The length of one bar of `score` in seconds. */
const barSeconds = (score) => 60 * (score.beatsPerBar ?? 4) / score.bpm;
// src/score/controls.ts
/** Bus settings: per-bus state, set by events that send to that effect. */
const DELAY_STATE = ["delaytime", "delayfeedback"];
const REVERB_STATE = [
	"roomsize",
	"roomfade",
	"roomlp",
	"roomdim",
	"roompredelay",
	"roomseed",
	"roomtype",
	"ir",
	"irbegin",
	"irspeed"
];
/** Bus defaults. `roomseed` defaults to the score seed. */
const BUS_DEFAULTS = {
	delaytime: .25,
	delayfeedback: .5,
	roomsize: 2,
	roomfade: .1,
	roomlp: 15e3,
	roomdim: 1e3,
	roompredelay: 0,
	roomtype: "generated",
	irbegin: 0,
	irspeed: 1
};
/** Parameters the compiler reads itself (source, timing, bus); never in `p`. */
const CONSUMED = /* @__PURE__ */ new Set([
	"sound",
	"variant",
	"bank",
	"irvariant",
	"note",
	"freq",
	"unit",
	"gate",
	"nudge",
	"delaysync",
	"duckedby",
	"bus",
	...DELAY_STATE,
	...REVERB_STATE
]);
/** Voice controls whose value is an array. */
const ARRAY_CONTROLS = /* @__PURE__ */ new Set([
	"partials",
	"phases",
	"zzfx",
	"duckbus",
	"duckdepth",
	"duckattack",
	"duckonset",
	"transient"
]);
/**
* Engine defaults of voice controls that are settled; an
* event value equal to one is left out of `p`. Proposed (†) defaults are not listed, so
* a value the code sets is always written.
*/
const VOICE_DEFAULTS = {
	gain: .8,
	velocity: 1,
	postgain: 1,
	speed: 1,
	pan: .5,
	begin: 0,
	end: 1,
	delay: 0,
	room: 0,
	dry: 1,
	coarse: 1,
	shape: 0,
	shapevol: 1,
	distort: 0,
	distortvol: 1,
	noise: 0,
	stretch: 0
};
/**
* Voice controls that take a name (`.ftype("ladder")`, `.vowel("a")`) or an expression.
* Every other control takes numbers only.
*/
const WORD_CONTROLS = /* @__PURE__ */ new Set([
	"ftype",
	"vowel",
	"distorttype",
	"fmenv",
	"fmwave",
	"warpmode",
	"wtshape",
	"warpshape",
	"lpshape",
	"hpshape",
	"bpshape",
	"tremoloshape",
	"byteBeatExpression"
]);
/** `…sync` LFO rates in rounds per bar, converted to Hz with the tempo: key → target. */
const SYNC_RATES = {
	tremolosync: "tremolo",
	lpsync: "lprate",
	hpsync: "hprate",
	bpsync: "bprate",
	wtsync: "wtrate",
	warpsync: "warprate"
};
/**
* The voice parameters the engine reads from an event's `p`, by name (the table in
* native/src/v2/controls.rs; tests/controls.test.ts keeps the two lists equal).
*/
const VOICE_CONTROLS = new Set(`
gain velocity postgain amp attack decay sustain release hold compressor compressorRatio
compressorKnee compressorAttack compressorRelease transient freq unison detune spread pw
pwrate pwsweep noise density partials phases byteBeatExpression byteBeatStartTime speed
accelerate penv pattack pdecay psustain prelease pcurve panchor vib vibmod stretch zrand
curve slide deltaSlide zmod zcrush zdelay pitchJump pitchJumpTime lfo znoise zzfx wt
wtphaserand warp warpmode wtenv wtattack wtdecay wtsustain wtrelease wtrate wtdepth wtshape
wtskew wtdc warpenv warpattack warpdecay warpsustain warprelease warprate warpdepth
warpshape warpskew warpdc lpf lpq hpf hpq bpf bpq ftype drive
fanchor lpenv lpattack lpdecay lpsustain lprelease hpenv hpattack hpdecay hpsustain
hprelease bpenv bpattack bpdecay bpsustain bprelease lprate lpdepth lpdepthfrequency lpshape
lpskew lpdc hprate hpdepth hpdepthfrequency hpshape hpskew hpdc bprate bpdepth
bpdepthfrequency bpshape bpskew bpdc vowel djf lbrick hbrick crush coarse shape shapevol
distort distortvol distorttype triode krush kcutoff squiz waveloss mode octer octersub
octersubsub phaserrate phaserdepth phasercenter phasersweep tremolo tremolodepth
tremoloskew tremolophase tremoloshape ring ringf ringdf fshift fshiftnote fshiftphase
chorus leslie lrate lsize comb fmi fmh fmattack fmdecay fmsustain fmrelease fmenv fmwave
begin end loop loopBegin loopEnd cut dry delay room duckbus duckdepth duckattack duckonset
pan
`.trim().split(/\s+/));
/** Every parameter a part may set: the engine's, and the ones the compiler reads. */
const KNOWN_CONTROLS = /* @__PURE__ */ new Set([
	...VOICE_CONTROLS,
	...CONSUMED,
	...Object.keys(SYNC_RATES)
]);
// src/score/packs/bundled.json
var assets = {
	"sp-bd-haus": {
		"file": "sp-bd-haus.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 9699,
		"license": "CC0-1.0",
		"hash": "5994251041ea"
	},
	"sp-bd-808": {
		"file": "sp-bd-808.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 24685,
		"license": "CC0-1.0",
		"hash": "13d96d8de13d"
	},
	"sp-bd-jazz": {
		"file": "sp-bd-jazz.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 32155,
		"license": "CC0-1.0",
		"hash": "2418f4b0f342"
	},
	"sp-sn-dolf": {
		"file": "sp-sn-dolf.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 16652,
		"license": "CC0-1.0",
		"hash": "19e72d31a2da"
	},
	"sp-sn-generic": {
		"file": "sp-sn-generic.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 24055,
		"license": "CC0-1.0",
		"hash": "a2fbce5bfbcc"
	},
	"sp-drum-snare-soft": {
		"file": "sp-drum-snare-soft.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 13882,
		"license": "CC0-1.0",
		"hash": "853dd490ec5f"
	},
	"sp-drum-cymbal-closed": {
		"file": "sp-drum-cymbal-closed.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 9126,
		"license": "CC0-1.0",
		"hash": "5c6c88c0a8d9"
	},
	"sp-drum-cymbal-open": {
		"file": "sp-drum-cymbal-open.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 79573,
		"license": "CC0-1.0",
		"hash": "5ded33222d1a"
	},
	"sp-drum-splash-soft": {
		"file": "sp-drum-splash-soft.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 81937,
		"license": "CC0-1.0",
		"hash": "4009d1ad1b8a"
	},
	"sp-drum-tom-mid-hard": {
		"file": "sp-drum-tom-mid-hard.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 32379,
		"license": "CC0-1.0",
		"hash": "e25f02ec9e64"
	},
	"sp-perc-snap2": {
		"file": "sp-perc-snap2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 7680,
		"license": "CC0-1.0",
		"hash": "aaf93602fd70"
	},
	"sp-ambi-swoosh": {
		"file": "sp-ambi-swoosh.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 81517,
		"license": "CC0-1.0",
		"hash": "dd03655b35a4"
	},
	"grand-Fs1": {
		"file": "grand-Fs1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "2c00bb8752f4"
	},
	"grand-A1": {
		"file": "grand-A1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "fc19d5eb97cf"
	},
	"grand-C2": {
		"file": "grand-C2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "56e4a28a6e4c"
	},
	"grand-Ds2": {
		"file": "grand-Ds2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "ebef06fdad70"
	},
	"grand-Fs2": {
		"file": "grand-Fs2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "21bbef75ff4a"
	},
	"grand-A2": {
		"file": "grand-A2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "88079ee04cf6"
	},
	"grand-C3": {
		"file": "grand-C3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "afdd3cb6f705"
	},
	"grand-D3": {
		"file": "grand-D3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "631bdaf3fca6"
	},
	"grand-E3": {
		"file": "grand-E3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "f939bf041bb4"
	},
	"grand-Fs3": {
		"file": "grand-Fs3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "8b6c8c558db9"
	},
	"grand-Gs3": {
		"file": "grand-Gs3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "d7473e18471b"
	},
	"grand-As3": {
		"file": "grand-As3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "8e65b9c8f3e3"
	},
	"grand-C4": {
		"file": "grand-C4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "52d2ef1a1156"
	},
	"grand-D4": {
		"file": "grand-D4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "c5a1e84c958c"
	},
	"grand-E4": {
		"file": "grand-E4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "ae07a8c20163"
	},
	"grand-Fs4": {
		"file": "grand-Fs4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "d26117358678"
	},
	"grand-Gs4": {
		"file": "grand-Gs4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "ffdae992a105"
	},
	"grand-As4": {
		"file": "grand-As4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "e8fed673dc4a"
	},
	"grand-C5": {
		"file": "grand-C5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "51e448737332"
	},
	"grand-D5": {
		"file": "grand-D5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "ae4dd0add50e"
	},
	"grand-E5": {
		"file": "grand-E5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "506a6c7d379b"
	},
	"grand-Fs5": {
		"file": "grand-Fs5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "3301bf5e96fd"
	},
	"grand-Gs5": {
		"file": "grand-Gs5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "dba4c3295327"
	},
	"grand-As5": {
		"file": "grand-As5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "137d5d784c31"
	},
	"grand-C6": {
		"file": "grand-C6.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "e5fae2796089"
	},
	"grand-Ds6": {
		"file": "grand-Ds6.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 187729,
		"license": "CC0-1.0",
		"hash": "bc7b7233255e"
	},
	"grand-Fs6": {
		"file": "grand-Fs6.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "07b85b27cde5"
	},
	"grand-A6": {
		"file": "grand-A6.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 201379,
		"license": "CC0-1.0",
		"hash": "ba63775fe45e"
	},
	"bells-C4": {
		"file": "bells-C4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "cccce9fba2af"
	},
	"bells-D4": {
		"file": "bells-D4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "5410017eb1bc"
	},
	"bells-E4": {
		"file": "bells-E4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "d8be190511ec"
	},
	"bells-Fs4": {
		"file": "bells-Fs4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "56ad1071b16e"
	},
	"bells-Gs4": {
		"file": "bells-Gs4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "47d31671049b"
	},
	"bells-As4": {
		"file": "bells-As4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "4f7a748c92d3"
	},
	"bells-C5": {
		"file": "bells-C5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "37fd5fe41f1a"
	},
	"bells-D5": {
		"file": "bells-D5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "ba1985ef2a56"
	},
	"bells-E5": {
		"file": "bells-E5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 264600,
		"license": "CC0-1.0",
		"hash": "b2d5aaedc870"
	},
	"timpani-Fs2": {
		"file": "timpani-Fs2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "6515cc090e7e"
	},
	"timpani-B2": {
		"file": "timpani-B2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "f4fa1de32b8a"
	},
	"timpani-D3": {
		"file": "timpani-D3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "b4c29b48b7e6"
	},
	"timpani-E3": {
		"file": "timpani-E3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "7e5138367a26"
	},
	"timpani-G3": {
		"file": "timpani-G3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "15c3e3d55ee8"
	},
	"timpani-roll": {
		"file": "timpani-roll.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 352800,
		"license": "CC0-1.0",
		"hash": "a25a9f0290c1"
	},
	"gong": {
		"file": "gong.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 396900,
		"license": "CC0-1.0",
		"hash": "b45bb6346ba2"
	},
	"cymbal-swell": {
		"file": "cymbal-swell.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 529200,
		"license": "CC0-1.0",
		"hash": "e63d426d09f6"
	},
	"bass-drum": {
		"file": "bass-drum.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 176400,
		"license": "CC0-1.0",
		"hash": "104b764e9627"
	},
	"vibes-F3": {
		"file": "vibes-F3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "ab686f7c9014"
	},
	"vibes-A3": {
		"file": "vibes-A3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "bf3c9b9474d8"
	},
	"vibes-C4": {
		"file": "vibes-C4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "c37ce30183bb"
	},
	"vibes-E4": {
		"file": "vibes-E4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "2d57c4bfc84a"
	},
	"vibes-G4": {
		"file": "vibes-G4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "f824b9cc0b0c"
	},
	"vibes-B4": {
		"file": "vibes-B4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "c361f3dccee2"
	},
	"vibes-D5": {
		"file": "vibes-D5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "d522d2aa1b5c"
	},
	"vibes-F5": {
		"file": "vibes-F5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "2bbe761d758f"
	},
	"vibes-A5": {
		"file": "vibes-A5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "ebd6696e8691"
	},
	"vibes-C6": {
		"file": "vibes-C6.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "9d0367bd865b"
	},
	"vibes-E6": {
		"file": "vibes-E6.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 141120,
		"license": "CC0-1.0",
		"hash": "4bb9f10b7aa8"
	},
	"harp-G1": {
		"file": "harp-G1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "5072344e6b0b"
	},
	"harp-B1": {
		"file": "harp-B1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "85e3b8d1ebc0"
	},
	"harp-F2": {
		"file": "harp-F2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "cb8eed5968f8"
	},
	"harp-A2": {
		"file": "harp-A2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "8cbbd858e62d"
	},
	"harp-E3": {
		"file": "harp-E3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "cabcfcffeaa3"
	},
	"harp-G3": {
		"file": "harp-G3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "30b60c4f1e1a"
	},
	"harp-D4": {
		"file": "harp-D4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "2e7bc7d51bcb"
	},
	"harp-F4": {
		"file": "harp-F4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "e62d61892713"
	},
	"harp-C5": {
		"file": "harp-C5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "cbbc4a03d1f0"
	},
	"harp-E5": {
		"file": "harp-E5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "8a0b14ad697c"
	},
	"harp-B5": {
		"file": "harp-B5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 132300,
		"license": "CC0-1.0",
		"hash": "142fe6a92402"
	},
	"marimba-F2": {
		"file": "marimba-F2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "5d458a178f64"
	},
	"marimba-C3": {
		"file": "marimba-C3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "0d511421bf2f"
	},
	"marimba-G3": {
		"file": "marimba-G3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "0fa85b1a6cbd"
	},
	"marimba-B3": {
		"file": "marimba-B3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "229010501f72"
	},
	"marimba-F4": {
		"file": "marimba-F4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "b4b5b2608c02"
	},
	"marimba-C5": {
		"file": "marimba-C5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "78575c73b1f0"
	},
	"marimba-G5": {
		"file": "marimba-G5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "9764953899c0"
	},
	"marimba-B5": {
		"file": "marimba-B5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "a31f6cbdf9fa"
	},
	"marimba-F6": {
		"file": "marimba-F6.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "7ac3b45038db"
	},
	"marimba-C7": {
		"file": "marimba-C7.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 70560,
		"license": "CC0-1.0",
		"hash": "0d1d55cea14f"
	},
	"kalimba-tz-F3": {
		"file": "kalimba-tz-F3.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 96e3,
		"license": "CC0-1.0",
		"hash": "a071a0740e30"
	},
	"kalimba-tz-B3": {
		"file": "kalimba-tz-B3.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 96e3,
		"license": "CC0-1.0",
		"hash": "5b9950b0998e"
	},
	"kalimba-tz-Cs4": {
		"file": "kalimba-tz-Cs4.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 96e3,
		"license": "CC0-1.0",
		"hash": "d297a8b7a65e"
	},
	"kalimba-tz-F4": {
		"file": "kalimba-tz-F4.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 96e3,
		"license": "CC0-1.0",
		"hash": "24c256a8fbd3"
	},
	"kalimba-tz-As4": {
		"file": "kalimba-tz-As4.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 96e3,
		"license": "CC0-1.0",
		"hash": "5eef5529e627"
	},
	"kalimba-tz-D5": {
		"file": "kalimba-tz-D5.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 96e3,
		"license": "CC0-1.0",
		"hash": "8ea4c7583eae"
	},
	"kalimba-tz-F5": {
		"file": "kalimba-tz-F5.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 75584,
		"license": "CC0-1.0",
		"hash": "4a6bc44b0a3f"
	},
	"kalimba-tz-As5": {
		"file": "kalimba-tz-As5.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 62228,
		"license": "CC0-1.0",
		"hash": "1455b8fc42fb"
	},
	"kalimba-tz-Cs6": {
		"file": "kalimba-tz-Cs6.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 89782,
		"license": "CC0-1.0",
		"hash": "f33cec5069b2"
	},
	"kalimba-tz-Fs6": {
		"file": "kalimba-tz-Fs6.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 80398,
		"license": "CC0-1.0",
		"hash": "5d6f434a1871"
	},
	"vox-ah": {
		"file": "vox-ah.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 11687,
		"license": "CC0-1.0",
		"hash": "72fd176658d7"
	},
	"vox-oh": {
		"file": "vox-oh.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 18081,
		"license": "CC0-1.0",
		"hash": "a6dfea4ffb39"
	},
	"vox-eh": {
		"file": "vox-eh.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 13229,
		"license": "CC0-1.0",
		"hash": "9d96ee5c340d"
	},
	"vox-oo": {
		"file": "vox-oo.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 9702,
		"license": "CC0-1.0",
		"hash": "cb89f48c9dfc"
	},
	"font-40e8b82b2e013b3f": {
		"file": "font-40e8b82b2e013b3f.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 51240,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "162fa52b464a"
	},
	"font-2fe6a2f906831c49": {
		"file": "font-2fe6a2f906831c49.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 94904,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "056c16884de6"
	},
	"font-f1aac9fa80ee4391": {
		"file": "font-f1aac9fa80ee4391.flac",
		"channels": 1,
		"sampleRate": 24e3,
		"frames": 58729,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "cb38ecb2d7bc"
	},
	"font-008e00c12e35c0d8": {
		"file": "font-008e00c12e35c0d8.flac",
		"channels": 1,
		"sampleRate": 24e3,
		"frames": 70380,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "1521d3a6c197"
	},
	"font-b504991368e0732c": {
		"file": "font-b504991368e0732c.flac",
		"channels": 1,
		"sampleRate": 24e3,
		"frames": 70107,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "7dda04344371"
	},
	"pulse-kick": {
		"file": "pulse-kick.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 8546,
		"license": "Unlicense",
		"hash": "6cdba987877f"
	},
	"font-d2c7a34d9ea66c66": {
		"file": "font-d2c7a34d9ea66c66.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 219502,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "1eb7cf886b7e"
	},
	"font-ac5d53fcd214658e": {
		"file": "font-ac5d53fcd214658e.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 195250,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "138fae657e37"
	},
	"font-adc8e3995e2517ac": {
		"file": "font-adc8e3995e2517ac.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 165049,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "e4de7a2f8d89"
	},
	"font-cb4091d7587645fd": {
		"file": "font-cb4091d7587645fd.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 193116,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "f89f1f7af37d"
	},
	"font-4022b2ac8ea9362e": {
		"file": "font-4022b2ac8ea9362e.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 155608,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "d0f48f92a533"
	},
	"font-248bf879159911fb": {
		"file": "font-248bf879159911fb.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 141108,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "dc000fbf82c0"
	},
	"font-9450a65a8ee64bbb": {
		"file": "font-9450a65a8ee64bbb.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 109546,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "cfe5f5e601fe"
	},
	"font-2efef329e5d725aa": {
		"file": "font-2efef329e5d725aa.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 84485,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "580911234f0e"
	},
	"font-dd8df46e4a8bce8d": {
		"file": "font-dd8df46e4a8bce8d.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 87545,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "8083846c10ce"
	},
	"font-894f31c8fe202561": {
		"file": "font-894f31c8fe202561.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 103887,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "67a5b0f6afe8"
	},
	"font-3d371f9db4d2a74c": {
		"file": "font-3d371f9db4d2a74c.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 88431,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "453c42bcd4c8"
	},
	"font-6107de2bca19fc99": {
		"file": "font-6107de2bca19fc99.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 71092,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "15b3d46a65c0"
	},
	"font-f8e0f7681e94331a": {
		"file": "font-f8e0f7681e94331a.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 67050,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "33de42fac0db"
	},
	"font-1cb518e7880615e8": {
		"file": "font-1cb518e7880615e8.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 75721,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "93f819e69384"
	},
	"font-b4806802c7f3c8da": {
		"file": "font-b4806802c7f3c8da.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 46539,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "8133bd80788f"
	},
	"font-8ef40a3a51ddf2d9": {
		"file": "font-8ef40a3a51ddf2d9.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 60331,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "c0f81852125d"
	},
	"font-dfa4ac9eea51b7de": {
		"file": "font-dfa4ac9eea51b7de.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 41519,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "7fbed9b70522"
	},
	"font-9b92041d2b6f3b01": {
		"file": "font-9b92041d2b6f3b01.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 18116,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "b973fc6f019f"
	},
	"font-bdbebb0af5228c59": {
		"file": "font-bdbebb0af5228c59.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 14107,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "cc94bc9db657"
	},
	"font-c1c0fda79aa3d451": {
		"file": "font-c1c0fda79aa3d451.flac",
		"channels": 1,
		"sampleRate": 32e3,
		"frames": 12736,
		"license": "MIT (WebAudioFont data); MIT (FluidR3)",
		"hash": "9421f27e34ed"
	},
	"kalimba": {
		"file": "kalimba.flac",
		"channels": 1,
		"sampleRate": 24e3,
		"frames": 26401,
		"license": "MIT",
		"hash": "b811bc3e0cb1"
	},
	"glass": {
		"file": "glass.flac",
		"channels": 1,
		"sampleRate": 24e3,
		"frames": 38400,
		"license": "MIT",
		"hash": "6d7670b18dde"
	},
	"rim": {
		"file": "rim.flac",
		"channels": 1,
		"sampleRate": 24e3,
		"frames": 3120,
		"license": "MIT",
		"hash": "5876fedac3cc"
	},
	"shaker": {
		"file": "shaker.flac",
		"channels": 1,
		"sampleRate": 24e3,
		"frames": 5280,
		"license": "MIT",
		"hash": "bb54beb0c245"
	},
	"uzu/bd/0": {
		"file": "uzu-bd-0.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 13507,
		"license": "Unlicense",
		"hash": "36e6d37ee8d2"
	},
	"uzu/bd/1": {
		"file": "uzu-bd-1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 6683,
		"license": "Unlicense",
		"hash": "9447aaf9e348"
	},
	"uzu/bd/2": {
		"file": "uzu-bd-2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 13093,
		"license": "Unlicense",
		"hash": "a317873c7634"
	},
	"uzu/bd/3": {
		"file": "uzu-bd-3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 19352,
		"license": "Unlicense",
		"hash": "aaec5e59d862"
	},
	"uzu/bd/4": {
		"file": "uzu-bd-4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 14648,
		"license": "Unlicense",
		"hash": "d731901edf1a"
	},
	"uzu/bd/5": {
		"file": "uzu-bd-5.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 14383,
		"license": "Unlicense",
		"hash": "bfee22be7946"
	},
	"uzu/bd/6": {
		"file": "uzu-bd-6.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 8546,
		"license": "Unlicense",
		"hash": "fed3d5b8b22c"
	},
	"uzu/bd/7": {
		"file": "uzu-bd-7.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 96955,
		"license": "Unlicense",
		"hash": "2ea575cceed9"
	},
	"uzu/cb/0": {
		"file": "uzu-cb-0.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 10296,
		"license": "Unlicense",
		"hash": "748f9a622107"
	},
	"uzu/cp/0": {
		"file": "uzu-cp-0.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 20162,
		"license": "Unlicense",
		"hash": "dbc7e2db60bb"
	},
	"uzu/cp/1": {
		"file": "uzu-cp-1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 5194,
		"license": "Unlicense",
		"hash": "8b7702506950"
	},
	"uzu/cr/0": {
		"file": "uzu-cr-0.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 37867,
		"license": "Unlicense",
		"hash": "ca3f98f456a6"
	},
	"uzu/cr/1": {
		"file": "uzu-cr-1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 88200,
		"license": "Unlicense",
		"hash": "9202c9a8f82b"
	},
	"uzu/hh/0": {
		"file": "uzu-hh-0.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 15439,
		"license": "Unlicense",
		"hash": "ae8e3f42126a"
	},
	"uzu/hh/1": {
		"file": "uzu-hh-1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 1550,
		"license": "Unlicense",
		"hash": "3b42add9d256"
	},
	"uzu/hh/2": {
		"file": "uzu-hh-2.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 5196,
		"license": "Unlicense",
		"hash": "f4a9bcbcad83"
	},
	"uzu/hh/3": {
		"file": "uzu-hh-3.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 3886,
		"license": "Unlicense",
		"hash": "9ee016fa832b"
	},
	"uzu/hh/4": {
		"file": "uzu-hh-4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 22811,
		"license": "Unlicense",
		"hash": "4e2df1b6e320"
	},
	"uzu/ht/0": {
		"file": "uzu-ht-0.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 18207,
		"license": "Unlicense",
		"hash": "0f19d50a6e0a"
	},
	"uzu/lt/0": {
		"file": "uzu-lt-0.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 39059,
		"license": "Unlicense",
		"hash": "dfc115158ea2"
	},
	"uzu/misc/0": {
		"file": "uzu-misc-0.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 5397,
		"license": "Unlicense",
		"hash": "c31a965dbe17"
	},
	"uzu/misc/1": {
		"file": "uzu-misc-1.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 1188,
		"license": "Unlicense",
		"hash": "59735e326d33"
	},
	"uzu/misc/2": {
		"file": "uzu-misc-2.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 9567,
		"license": "Unlicense",
		"hash": "6d607f5eef5d"
	},
	"uzu/misc/3": {
		"file": "uzu-misc-3.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 13629,
		"license": "Unlicense",
		"hash": "130b4fae4002"
	},
	"uzu/misc/4": {
		"file": "uzu-misc-4.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 3863,
		"license": "Unlicense",
		"hash": "350207289f9e"
	},
	"uzu/mt/0": {
		"file": "uzu-mt-0.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 20387,
		"license": "Unlicense",
		"hash": "5f1d6903d88d"
	},
	"uzu/oh/0": {
		"file": "uzu-oh-0.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 68256,
		"license": "Unlicense",
		"hash": "f7afd239a4f1"
	},
	"uzu/oh/1": {
		"file": "uzu-oh-1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 19257,
		"license": "Unlicense",
		"hash": "df8b0552e1f5"
	},
	"uzu/oh/2": {
		"file": "uzu-oh-2.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 16502,
		"license": "Unlicense",
		"hash": "198503779d4e"
	},
	"uzu/oh/3": {
		"file": "uzu-oh-3.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 20479,
		"license": "Unlicense",
		"hash": "fb9c19776c55"
	},
	"uzu/rd/0": {
		"file": "uzu-rd-0.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 40957,
		"license": "Unlicense",
		"hash": "90698e8cfcfa"
	},
	"uzu/rim/0": {
		"file": "uzu-rim-0.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 5427,
		"license": "Unlicense",
		"hash": "8dcf1db9c1fc"
	},
	"uzu/rim/1": {
		"file": "uzu-rim-1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 815,
		"license": "Unlicense",
		"hash": "f02f66b7baa2"
	},
	"uzu/sd/0": {
		"file": "uzu-sd-0.flac",
		"channels": 2,
		"sampleRate": 48e3,
		"frames": 20657,
		"license": "Unlicense",
		"hash": "42dd2054ace3"
	},
	"uzu/sd/1": {
		"file": "uzu-sd-1.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 6350,
		"license": "Unlicense",
		"hash": "befe57955db0"
	},
	"uzu/sd/2": {
		"file": "uzu-sd-2.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 3353,
		"license": "Unlicense",
		"hash": "63798f3ff78a"
	},
	"uzu/sd/3": {
		"file": "uzu-sd-3.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 9782,
		"license": "Unlicense",
		"hash": "90c104a23ba0"
	},
	"uzu/sd/4": {
		"file": "uzu-sd-4.flac",
		"channels": 2,
		"sampleRate": 44100,
		"frames": 7305,
		"license": "Unlicense",
		"hash": "212dfa67375d"
	},
	"uzu/sh/0": {
		"file": "uzu-sh-0.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 1408,
		"license": "Unlicense",
		"hash": "329eeb82995f"
	},
	"uzu/tb/0": {
		"file": "uzu-tb-0.flac",
		"channels": 1,
		"sampleRate": 44100,
		"frames": 20280,
		"license": "Unlicense",
		"hash": "2f0ff4bdc5f6"
	}
};
var uzu = {
	"bd": [
		"uzu/bd/0",
		"uzu/bd/1",
		"uzu/bd/2",
		"uzu/bd/3",
		"uzu/bd/4",
		"uzu/bd/5",
		"uzu/bd/6",
		"uzu/bd/7"
	],
	"cb": ["uzu/cb/0"],
	"cp": ["uzu/cp/0", "uzu/cp/1"],
	"cr": ["uzu/cr/0", "uzu/cr/1"],
	"hh": [
		"uzu/hh/0",
		"uzu/hh/1",
		"uzu/hh/2",
		"uzu/hh/3",
		"uzu/hh/4"
	],
	"ht": ["uzu/ht/0"],
	"lt": ["uzu/lt/0"],
	"misc": [
		"uzu/misc/0",
		"uzu/misc/1",
		"uzu/misc/2",
		"uzu/misc/3",
		"uzu/misc/4"
	],
	"mt": ["uzu/mt/0"],
	"oh": [
		"uzu/oh/0",
		"uzu/oh/1",
		"uzu/oh/2",
		"uzu/oh/3"
	],
	"rd": ["uzu/rd/0"],
	"rim": ["uzu/rim/0", "uzu/rim/1"],
	"sd": [
		"uzu/sd/0",
		"uzu/sd/1",
		"uzu/sd/2",
		"uzu/sd/3",
		"uzu/sd/4"
	],
	"sh": ["uzu/sh/0"],
	"tb": ["uzu/tb/0"]
};
var instruments = {
	"grand": [
		{
			"asset": "grand-Fs1",
			"low": 0,
			"high": 31.5,
			"root": 29.88
		},
		{
			"asset": "grand-A1",
			"low": 32.5,
			"high": 34.5,
			"root": 32.94
		},
		{
			"asset": "grand-C2",
			"low": 35.5,
			"high": 37.5,
			"root": 35.83
		},
		{
			"asset": "grand-Ds2",
			"low": 38.5,
			"high": 40.5,
			"root": 38.9
		},
		{
			"asset": "grand-Fs2",
			"low": 41.5,
			"high": 43.5,
			"root": 42
		},
		{
			"asset": "grand-A2",
			"low": 44.5,
			"high": 46.5,
			"root": 45
		},
		{
			"asset": "grand-C3",
			"low": 47.5,
			"high": 48.5,
			"root": 48.09
		},
		{
			"asset": "grand-D3",
			"low": 49.5,
			"high": 50.5,
			"root": 50
		},
		{
			"asset": "grand-E3",
			"low": 51.5,
			"high": 52.5,
			"root": 52
		},
		{
			"asset": "grand-Fs3",
			"low": 53.5,
			"high": 54.5,
			"root": 54.05
		},
		{
			"asset": "grand-Gs3",
			"low": 55.5,
			"high": 56.5,
			"root": 56
		},
		{
			"asset": "grand-As3",
			"low": 57.5,
			"high": 58.5,
			"root": 58
		},
		{
			"asset": "grand-C4",
			"low": 59.5,
			"high": 60.5,
			"root": 60
		},
		{
			"asset": "grand-D4",
			"low": 61.5,
			"high": 62.5,
			"root": 62
		},
		{
			"asset": "grand-E4",
			"low": 63.5,
			"high": 64.5,
			"root": 64
		},
		{
			"asset": "grand-Fs4",
			"low": 65.5,
			"high": 66.5,
			"root": 65.95
		},
		{
			"asset": "grand-Gs4",
			"low": 67.5,
			"high": 68.5,
			"root": 68
		},
		{
			"asset": "grand-As4",
			"low": 69.5,
			"high": 70.5,
			"root": 70
		},
		{
			"asset": "grand-C5",
			"low": 71.5,
			"high": 72.5,
			"root": 72
		},
		{
			"asset": "grand-D5",
			"low": 73.5,
			"high": 74.5,
			"root": 74.05
		},
		{
			"asset": "grand-E5",
			"low": 75.5,
			"high": 76.5,
			"root": 76.04
		},
		{
			"asset": "grand-Fs5",
			"low": 77.5,
			"high": 78.5,
			"root": 78
		},
		{
			"asset": "grand-Gs5",
			"low": 79.5,
			"high": 80.5,
			"root": 80
		},
		{
			"asset": "grand-As5",
			"low": 81.5,
			"high": 82.5,
			"root": 82
		},
		{
			"asset": "grand-C6",
			"low": 83.5,
			"high": 85.5,
			"root": 84
		},
		{
			"asset": "grand-Ds6",
			"low": 86.5,
			"high": 88.5,
			"root": 87
		},
		{
			"asset": "grand-Fs6",
			"low": 89.5,
			"high": 91.5,
			"root": 90
		},
		{
			"asset": "grand-A6",
			"low": 92.5,
			"high": 127,
			"root": 93
		}
	],
	"tubularBells": [
		{
			"asset": "bells-C4",
			"low": 0,
			"high": 60.5,
			"root": 60
		},
		{
			"asset": "bells-D4",
			"low": 61.5,
			"high": 62.5,
			"root": 62
		},
		{
			"asset": "bells-E4",
			"low": 63.5,
			"high": 64.5,
			"root": 64
		},
		{
			"asset": "bells-Fs4",
			"low": 65.5,
			"high": 66.5,
			"root": 66
		},
		{
			"asset": "bells-Gs4",
			"low": 67.5,
			"high": 68.5,
			"root": 68.05
		},
		{
			"asset": "bells-As4",
			"low": 69.5,
			"high": 70.5,
			"root": 70.08
		},
		{
			"asset": "bells-C5",
			"low": 71.5,
			"high": 72.5,
			"root": 72.06
		},
		{
			"asset": "bells-D5",
			"low": 73.5,
			"high": 74.5,
			"root": 74.07
		},
		{
			"asset": "bells-E5",
			"low": 75.5,
			"high": 127,
			"root": 76.11
		}
	],
	"timpani": [
		{
			"asset": "timpani-Fs2",
			"low": 0,
			"high": 43.185,
			"root": 41.53
		},
		{
			"asset": "timpani-B2",
			"low": 44.185,
			"high": 47.19,
			"root": 46.84
		},
		{
			"asset": "timpani-D3",
			"low": 48.19,
			"high": 50.01,
			"root": 49.54
		},
		{
			"asset": "timpani-E3",
			"low": 51.01,
			"high": 52.55,
			"root": 52.48
		},
		{
			"asset": "timpani-G3",
			"low": 53.55,
			"high": 127,
			"root": 54.62
		}
	],
	"timpaniRoll": [{
		"asset": "timpani-roll",
		"low": 0,
		"high": 127,
		"root": 49.54
	}],
	"gong": [{
		"asset": "gong",
		"low": 0,
		"high": 127,
		"root": 60
	}],
	"cymbalSwell": [{
		"asset": "cymbal-swell",
		"low": 0,
		"high": 127,
		"root": 60
	}],
	"bassDrum": [{
		"asset": "bass-drum",
		"low": 0,
		"high": 127,
		"root": 60
	}],
	"vibraphone": [
		{
			"asset": "vibes-F3",
			"low": 0,
			"high": 53.89,
			"root": 52.93
		},
		{
			"asset": "vibes-A3",
			"low": 54.89,
			"high": 57.465,
			"root": 56.85
		},
		{
			"asset": "vibes-C4",
			"low": 58.465,
			"high": 61.04,
			"root": 60.08
		},
		{
			"asset": "vibes-E4",
			"low": 62.04,
			"high": 64.5,
			"root": 64
		},
		{
			"asset": "vibes-G4",
			"low": 65.5,
			"high": 68,
			"root": 67
		},
		{
			"asset": "vibes-B4",
			"low": 69,
			"high": 71.5,
			"root": 71
		},
		{
			"asset": "vibes-D5",
			"low": 72.5,
			"high": 74.5,
			"root": 74
		},
		{
			"asset": "vibes-F5",
			"low": 75.5,
			"high": 78,
			"root": 77
		},
		{
			"asset": "vibes-A5",
			"low": 79,
			"high": 81.5,
			"root": 81
		},
		{
			"asset": "vibes-C6",
			"low": 82.5,
			"high": 85,
			"root": 84
		},
		{
			"asset": "vibes-E6",
			"low": 86,
			"high": 127,
			"root": 88
		}
	],
	"harp": [
		{
			"asset": "harp-G1",
			"low": 0,
			"high": 31.865,
			"root": 30.81
		},
		{
			"asset": "harp-B1",
			"low": 32.865,
			"high": 36.95,
			"root": 34.92
		},
		{
			"asset": "harp-F2",
			"low": 37.95,
			"high": 42,
			"root": 40.98
		},
		{
			"asset": "harp-A2",
			"low": 43,
			"high": 47.515,
			"root": 45.02
		},
		{
			"asset": "harp-E3",
			"low": 48.515,
			"high": 52.49,
			"root": 52.01
		},
		{
			"asset": "harp-G3",
			"low": 53.49,
			"high": 57.425,
			"root": 54.97
		},
		{
			"asset": "harp-D4",
			"low": 58.425,
			"high": 62.44,
			"root": 61.88
		},
		{
			"asset": "harp-F4",
			"low": 63.44,
			"high": 67.46,
			"root": 65
		},
		{
			"asset": "harp-C5",
			"low": 68.46,
			"high": 72.9,
			"root": 71.92
		},
		{
			"asset": "harp-E5",
			"low": 73.9,
			"high": 78.375,
			"root": 75.88
		},
		{
			"asset": "harp-B5",
			"low": 79.375,
			"high": 127,
			"root": 82.87
		}
	],
	"marimba": [
		{
			"asset": "marimba-F2",
			"low": 0,
			"high": 43.5,
			"root": 41
		},
		{
			"asset": "marimba-C3",
			"low": 44.5,
			"high": 50.5,
			"root": 48
		},
		{
			"asset": "marimba-G3",
			"low": 51.5,
			"high": 56,
			"root": 55
		},
		{
			"asset": "marimba-B3",
			"low": 57,
			"high": 61,
			"root": 59
		},
		{
			"asset": "marimba-F4",
			"low": 62,
			"high": 67.5,
			"root": 65
		},
		{
			"asset": "marimba-C5",
			"low": 68.5,
			"high": 74.5,
			"root": 72
		},
		{
			"asset": "marimba-G5",
			"low": 75.5,
			"high": 80,
			"root": 79
		},
		{
			"asset": "marimba-B5",
			"low": 81,
			"high": 85,
			"root": 83
		},
		{
			"asset": "marimba-F6",
			"low": 86,
			"high": 91.5,
			"root": 89
		},
		{
			"asset": "marimba-C7",
			"low": 92.5,
			"high": 127,
			"root": 96
		}
	],
	"kalimba_tanzania": [
		{
			"asset": "kalimba-tz-F3",
			"low": 0,
			"high": 54.985,
			"root": 53.42
		},
		{
			"asset": "kalimba-tz-B3",
			"low": 55.985,
			"high": 58.55,
			"root": 58.55
		},
		{
			"asset": "kalimba-tz-Cs4",
			"low": 59.55,
			"high": 61.995,
			"root": 60.55
		},
		{
			"asset": "kalimba-tz-F4",
			"low": 62.995,
			"high": 66.885,
			"root": 65.44
		},
		{
			"asset": "kalimba-tz-As4",
			"low": 67.885,
			"high": 71.15,
			"root": 70.33
		},
		{
			"asset": "kalimba-tz-D5",
			"low": 72.15,
			"high": 74.66,
			"root": 73.97
		},
		{
			"asset": "kalimba-tz-F5",
			"low": 75.66,
			"high": 78.855,
			"root": 77.35
		},
		{
			"asset": "kalimba-tz-As5",
			"low": 79.855,
			"high": 82.865,
			"root": 82.36
		},
		{
			"asset": "kalimba-tz-Cs6",
			"low": 83.865,
			"high": 86.665,
			"root": 85.37
		},
		{
			"asset": "kalimba-tz-Fs6",
			"low": 87.665,
			"high": 127,
			"root": 89.96
		}
	],
	"warmPad": [{
		"asset": "font-40e8b82b2e013b3f",
		"low": 0,
		"high": 108,
		"root": 84,
		"loop": [.83079, 1.16132]
	}, {
		"asset": "font-2fe6a2f906831c49",
		"low": 0,
		"high": 108,
		"root": 84,
		"loop": [1.56381, 2.15175]
	}],
	"brassChord": [
		{
			"asset": "font-f1aac9fa80ee4391",
			"low": 0,
			"high": 60,
			"root": 60,
			"loop": [1.28172, 2.44564]
		},
		{
			"asset": "font-008e00c12e35c0d8",
			"low": 61,
			"high": 72,
			"root": 72,
			"loop": [1.2414, 2.92788]
		},
		{
			"asset": "font-b504991368e0732c",
			"low": 73,
			"high": 127,
			"root": 84,
			"loop": [1.50604, 2.91992]
		}
	],
	"brassLead": [
		{
			"asset": "font-f1aac9fa80ee4391",
			"low": 0,
			"high": 60,
			"root": 59.97,
			"loop": [1.28172, 2.44564]
		},
		{
			"asset": "font-008e00c12e35c0d8",
			"low": 61,
			"high": 72,
			"root": 71.97,
			"loop": [1.2414, 2.92788]
		},
		{
			"asset": "font-b504991368e0732c",
			"low": 73,
			"high": 127,
			"root": 83.97,
			"loop": [1.50604, 2.91992]
		}
	],
	"piano": [
		{
			"asset": "font-d2c7a34d9ea66c66",
			"low": 0,
			"high": 26,
			"root": 26,
			"loop": [5.34041, 6.85934]
		},
		{
			"asset": "font-ac5d53fcd214658e",
			"low": 27,
			"high": 30,
			"root": 30,
			"loop": [5.00353, 6.10147]
		},
		{
			"asset": "font-adc8e3995e2517ac",
			"low": 31,
			"high": 34,
			"root": 34,
			"loop": [4.04544, 5.15766]
		},
		{
			"asset": "font-cb4091d7587645fd",
			"low": 35,
			"high": 38,
			"root": 38,
			"loop": [4.96709, 6.03472]
		},
		{
			"asset": "font-4022b2ac8ea9362e",
			"low": 39,
			"high": 42,
			"root": 42,
			"loop": [3.76531, 4.86256]
		},
		{
			"asset": "font-248bf879159911fb",
			"low": 43,
			"high": 46,
			"root": 46,
			"loop": [3.411, 4.40947]
		},
		{
			"asset": "font-9450a65a8ee64bbb",
			"low": 47,
			"high": 50,
			"root": 50,
			"loop": [2.41775, 3.42322]
		},
		{
			"asset": "font-2efef329e5d725aa",
			"low": 51,
			"high": 54,
			"root": 54,
			"loop": [1.71934, 2.64]
		},
		{
			"asset": "font-dd8df46e4a8bce8d",
			"low": 55,
			"high": 58,
			"root": 58,
			"loop": [1.64644, 2.73569]
		},
		{
			"asset": "font-894f31c8fe202561",
			"low": 59,
			"high": 62,
			"root": 62,
			"loop": [2.28219, 3.24641]
		},
		{
			"asset": "font-3d371f9db4d2a74c",
			"low": 63,
			"high": 66,
			"root": 66,
			"loop": [1.94941, 2.76331]
		},
		{
			"asset": "font-6107de2bca19fc99",
			"low": 67,
			"high": 70,
			"root": 70,
			"loop": [1.60847, 2.2215]
		},
		{
			"asset": "font-f8e0f7681e94331a",
			"low": 71,
			"high": 74,
			"root": 74,
			"loop": [1.38016, 2.09522]
		},
		{
			"asset": "font-1cb518e7880615e8",
			"low": 75,
			"high": 78,
			"root": 78,
			"loop": [1.48459, 2.36619]
		},
		{
			"asset": "font-b4806802c7f3c8da",
			"low": 79,
			"high": 84,
			"root": 84,
			"loop": [1.37122, 1.45422]
		},
		{
			"asset": "font-8ef40a3a51ddf2d9",
			"low": 85,
			"high": 90,
			"root": 90,
			"loop": [1.25878, 1.88525]
		},
		{
			"asset": "font-dfa4ac9eea51b7de",
			"low": 91,
			"high": 94,
			"root": 94,
			"loop": [1.25719, 1.29728]
		},
		{
			"asset": "font-9b92041d2b6f3b01",
			"low": 95,
			"high": 99,
			"root": 99,
			"loop": [.55688, .56603]
		},
		{
			"asset": "font-bdbebb0af5228c59",
			"low": 100,
			"high": 104,
			"root": 104,
			"loop": [.42797, .44075]
		},
		{
			"asset": "font-c1c0fda79aa3d451",
			"low": 105,
			"high": 108,
			"root": 108,
			"loop": [.3765, .39791]
		}
	]
};
var vox = {
	"vox-ah": {
		"root": 55,
		"loop": [.1302, .24245]
	},
	"vox-oh": {
		"root": 57,
		"loop": [.10401, .35401]
	},
	"vox-eh": { "root": 62 },
	"vox-oo": { "root": 64 }
};
// src/score/opt-in.ts
const GATED_PACKS = ["dirt", "machines"];
const OPT_IN = {
	dirt: {
		title: "Dirt-Samples",
		member: (kind) => `a Dirt-Samples ${kind}`,
		spec: "github:tidalcycles/dirt-samples",
		short: "no overall licence; not for shipping",
		note: "no overall licence (some folders have their own terms): fetched at runtime, do not ship"
	},
	machines: {
		title: "the drum machines pack",
		member: (kind) => `a ${kind} of the drum machines pack`,
		spec: "github:geikha/tidal-drum-machines",
		short: "no licence published; not for shipping",
		note: "no licence published: fetched at runtime, do not ship"
	}
};
/** The `samples()` call that loads an opt-in pack. */
function optInCall(pack, callee = "samples") {
	return `${callee}('${OPT_IN[pack].spec}')`;
}
/** `text` with its first letter in upper case, to start a sentence. */
function capitalized(text) {
	return text.charAt(0).toUpperCase() + text.slice(1);
}
/**
* The warning for a sound or bank that only an opt-in pack holds. `what` is the quoted
* name (`"arpy"`) or a description (`bank "RolandTR909"`).
*/
function gatedMessage(what, pack) {
	const { member, short } = OPT_IN[pack];
	const bank = what.startsWith("bank");
	return `${capitalized(what)} is ${member(bank ? "bank" : "sound")}. Add ${optInCall(pack)} to fetch it at runtime (${short}).`;
}
/** Files of the opt-in packs' repositories (`ritchse/…` is the drum machines pack's earlier home). */
const OPT_IN_URL = /^https?:\/\/raw\.githubusercontent\.com\/(?:tidalcycles\/dirt-samples|(?:geikha|ritchse)\/tidal-drum-machines)\//i;
/**
* True for audio whose licence is not verified: the opt-in packs and whatever `samples()`
* loads. Recognised by the licence string (including `none (fetched at runtime)`, which
* earlier builds wrote into compile results), by the asset id (`dirt/`, `tdm/`, `ext/`,
* `smp…/`) and by the opt-in packs' repository URLs.
*/
function isUnverifiedSource(source, id) {
	return /^(?:mixed\/unverified|none|unknown)/.test(source.license ?? "") || id !== void 0 && /^(?:dirt|tdm|ext|smp\d*)\//.test(id) || source.url !== void 0 && OPT_IN_URL.test(source.url);
}
/** The repositories that hold each opt-in pack (`ritchse/…` is the earlier home). */
const OPT_IN_REPOS = {
	"tidalcycles/dirt-samples": "dirt",
	"geikha/tidal-drum-machines": "machines",
	"ritchse/tidal-drum-machines": "machines"
};
// src/score/samples.ts
const WAVES$1 = {
	sine: "sine",
	sin: "sine",
	triangle: "triangle",
	tri: "triangle",
	sawtooth: "sawtooth",
	saw: "sawtooth",
	square: "square",
	sqr: "square",
	pulse: "pulse",
	supersaw: "supersaw",
	user: "user",
	white: "white",
	pink: "pink",
	brown: "brown",
	crackle: "crackle",
	z_sine: "z_sine",
	z_sawtooth: "z_sawtooth",
	z_square: "z_square",
	z_tan: "z_tan",
	z_noise: "z_noise",
	z_triangle: "z_sine",
	bytebeat: "bytebeat"
};
/**
* Walzer's synth presets, each a wave plus default controls (complete envelopes, so the
* "one envelope control replaces the defaults" rule never applies half-way). The FM preset
* is `sine` with `fmi`/`fmh`; `pad` is a three-voice supersaw.
*/
const SYNTH_PRESETS = {
	keys: {
		wave: "sine",
		params: {
			fmi: 1.2,
			fmh: 2,
			attack: .004,
			decay: .6,
			sustain: .12,
			release: .45,
			lpf: 9e3
		}
	},
	bell: {
		wave: "sine",
		params: {
			fmi: 2.5,
			fmh: 3.5,
			attack: .002,
			decay: 1.4,
			sustain: .03,
			release: 1.2,
			lpf: 9e3
		}
	},
	bass: {
		wave: "sawtooth",
		params: {
			attack: .008,
			decay: .22,
			sustain: .25,
			release: .09,
			lpf: 950
		}
	},
	sub: {
		wave: "sine",
		params: {
			attack: .005,
			decay: .15,
			sustain: .65,
			release: .1,
			lpf: 500
		}
	},
	lead: {
		wave: "square",
		params: {
			attack: .008,
			decay: .14,
			sustain: .3,
			release: .18,
			lpf: 2600
		}
	},
	pluck: {
		wave: "triangle",
		params: {
			attack: .002,
			decay: .22,
			sustain: .06,
			release: .16,
			lpf: 5e3
		}
	},
	pad: {
		wave: "supersaw",
		params: {
			attack: .45,
			decay: .7,
			sustain: .65,
			release: 1.8,
			lpf: 1800,
			unison: 3,
			detune: .14,
			spread: .5
		}
	},
	kickSynth: {
		wave: "kick",
		params: {
			attack: .001,
			decay: .35,
			sustain: 0,
			release: .02
		}
	},
	snareSynth: {
		wave: "snare",
		params: {
			attack: .001,
			decay: .16,
			sustain: 0,
			release: .02
		}
	},
	hatSynth: {
		wave: "hat",
		params: {
			attack: .001,
			decay: .045,
			sustain: 0,
			release: .005
		}
	},
	clap: {
		wave: "clap",
		params: {
			attack: .001,
			decay: .13,
			sustain: 0,
			release: .02
		}
	},
	zzfx: {
		wave: "zzfx",
		params: {
			attack: .001,
			decay: .001,
			sustain: .8,
			release: .1
		}
	}
};
const ASSETS = assets;
const INSTRUMENTS = instruments;
const VOX = vox;
const UZU = uzu;
/** Walzer's one-shot sample names, each one bundled file. */
const WALZER_SAMPLES = {
	kick: "sp-bd-haus",
	kick808: "sp-bd-808",
	kickSoft: "sp-bd-jazz",
	snare: "sp-sn-dolf",
	snareSoft: "sp-drum-snare-soft",
	snareElectronic: "sp-sn-generic",
	hat: "sp-drum-cymbal-closed",
	openhat: "sp-drum-cymbal-open",
	crash: "sp-drum-splash-soft",
	tom: "sp-drum-tom-mid-hard",
	snap: "sp-perc-snap2",
	swoosh: "sp-ambi-swoosh",
	pulseKick: "pulse-kick",
	kalimba: "kalimba",
	glass: "glass",
	shaker: "shaker",
	rimclick: "rim"
};
/** Walzer's recorded instruments with zones, and whether their notes are gated. */
const WALZER_ZONED = {
	grand: {
		zones: "grand",
		gated: false
	},
	piano: {
		zones: "grand",
		gated: false
	},
	tubularBells: {
		zones: "tubularBells",
		gated: false
	},
	tubularbells: {
		zones: "tubularBells",
		gated: false
	},
	timpani: {
		zones: "timpani",
		gated: false
	},
	timpaniRoll: {
		zones: "timpaniRoll",
		gated: true
	},
	gong: {
		zones: "gong",
		gated: false
	},
	cymbalSwell: {
		zones: "cymbalSwell",
		gated: false
	},
	bassDrum: {
		zones: "bassDrum",
		gated: false
	},
	warmPad: {
		zones: "warmPad",
		gated: true
	},
	brassChord: {
		zones: "brassChord",
		gated: true
	},
	brassLead: {
		zones: "brassLead",
		gated: true
	},
	vibraphone: {
		zones: "vibraphone",
		gated: false
	},
	harp: {
		zones: "harp",
		gated: false
	},
	marimba: {
		zones: "marimba",
		gated: false
	},
	kalimba_tanzania: {
		zones: "kalimba_tanzania",
		gated: false
	}
};
const VOX_NAMES = {
	voxAh: "vox-ah",
	voxOh: "vox-oh",
	voxEh: "vox-eh",
	voxOo: "vox-oo"
};
/** FluidR3 files whose zones ship with Walzer (same zones, converted to WAV). */
const BUNDLED_FONTS = {
	"0000_FluidR3_GM_sf2_file.js": "piano",
	"0891_FluidR3_GM_sf2_file.js": "warmPad",
	"0621_FluidR3_GM_sf2_file.js": "brassChord",
	"0631_FluidR3_GM_sf2_file.js": "brassLead"
};
const FONT_ALIASES = {
	piano: "acoustic_grand_piano",
	epiano: "epiano1",
	electric_piano_1: "epiano1",
	electric_piano_2: "epiano2",
	organ: "drawbar_organ",
	guitar: "acoustic_guitar_nylon",
	bass: "acoustic_bass",
	strings: "string_ensemble_1",
	choir: "choir_aahs"
};
/** Case-insensitive bank names and their short forms (`tr909` → `RolandTR909`). */
const bankCache = /* @__PURE__ */ new WeakMap();
function banksOf(pack) {
	let banks = bankCache.get(pack);
	if (banks) return banks;
	banks = /* @__PURE__ */ new Map();
	for (const name of Object.keys(pack.sounds)) {
		const machine = name.slice(0, name.indexOf("_"));
		banks.set(machine.toLowerCase(), machine);
		const short = /^[A-Z][a-z]+([A-Z0-9].*)$/.exec(machine)?.[1];
		if (short && !banks.has(short.toLowerCase())) banks.set(short.toLowerCase(), machine);
	}
	bankCache.set(pack, banks);
	return banks;
}
/** The pack's key for `bank_sound`, with the bank in any case or short form. */
function machineKey(pack, name) {
	if (pack.sounds[name]) return name;
	const cut = name.indexOf("_");
	const bank = cut > 0 ? banksOf(pack).get(name.slice(0, cut).toLowerCase()) : void 0;
	const key = bank && `${bank}${name.slice(cut)}`;
	return key && pack.sounds[key] ? key : void 0;
}
/** `a/b c/d#e` → `a/b%20c/d%23e`. */
const encodePath = (path) => path.split("/").map(encodeURIComponent).join("/");
/** Variant index: wraps, counts from the end when negative, rounds to the nearest. */
function variantIndex(n, count) {
	return (Math.round(Number.isFinite(n) ? n : 0) % count + count) % count;
}
function nearest(items, pitch, note) {
	let best = items[0];
	for (const item of items) if (Math.abs(pitch(item) - note) < Math.abs(pitch(best) - note)) best = item;
	return best;
}
/** The zone that holds `note`: the first whose range includes it, else the nearest. */
function zoneFor(zones, note) {
	const exact = zones.findIndex((z) => note >= z.low && note < z.high + 1);
	if (exact >= 0) return exact;
	let best = 0;
	const distance = (z) => note < z.low ? z.low - note : note - z.high;
	zones.forEach((z, i) => {
		if (distance(z) < distance(zones[best])) best = i;
	});
	return best;
}
/** Soundfonts play at the synth level: 10 dB below a sample at gain 1. */
const SOUNDFONT_LEVEL = .3;
/** Default pitch for choosing a file of a pitched set when the event has no note. */
const DEFAULT_PITCHED_NOTE = 48;
const KNOWN_GITHUB = {
	...OPT_IN_REPOS,
	"tidalcycles/uzu-drumkit": "uzu"
};
var SampleRegistry = class {
	/** Sources with `overwrite`: before Walzer's own sounds, the latest call first. */
	before = [];
	/** Sources without it: after Walzer's own sounds, FluidR3 and VCSL. */
	after = [];
	packs = /* @__PURE__ */ new Set();
	manifests = [];
	soundAliases;
	bankAliases;
	/** Every asset handed out, by id. */
	sources = /* @__PURE__ */ new Map();
	/**
	* Packs a lookup needed that have not loaded (./packs.ts). Names they hold resolved as
	* unknown; load them and compile again.
	*/
	needs = /* @__PURE__ */ new Set();
	/**
	* Sample maps by address (manifest URLs) whose sounds replace Walzer's own but whose list
	* has not arrived (src/score/packs.ts): until then they only fill gaps at runtime.
	*/
	needsMaps = /* @__PURE__ */ new Set();
	constructor(input = { samples: [] }) {
		this.soundAliases = input.soundAliases ?? {};
		this.bankAliases = input.bankAliases ?? {};
		let maps = 0;
		for (const source of input.samples) {
			const known = source.kind === "github" ? KNOWN_GITHUB[`${source.user}/${source.repo}`.toLowerCase()] : void 0;
			if (known === "uzu") continue;
			const layers = source.overwrite ?? !known ? this.before : this.after;
			if (known) {
				this.packs.add(known);
				layers.unshift(known);
			} else if (source.kind === "map" || source.sounds) layers.unshift({
				id: maps++,
				sounds: source.sounds
			});
			else {
				this.manifests.unshift(source.manifest);
				if (layers === this.before) this.needsMaps.add(source.manifest);
			}
		}
	}
	/** A pack's index, or undefined (and noted in `needs`) when it has not loaded. */
	pack(name) {
		const pack = samplePacks()[name];
		if (!pack) this.needs.add(name);
		return pack;
	}
	/** True when `name` is a synth wave or preset. */
	isSynth(name) {
		return name in WAVES$1 || name in SYNTH_PRESETS;
	}
	/** Resolves a sound name (the `s` control) to a source. */
	resolve(rawName, options = {}) {
		const name = this.soundAliases[rawName] ?? rawName;
		if (options.bank) {
			const full = `${this.bankAliases[options.bank] ?? options.bank}_${name}`;
			const found = this.layered([...this.before, ...this.after], full, options);
			if (found) return found;
			const optIn = this.gatedPack(full);
			const runtime = this.runtime(full, options, optIn);
			if (runtime) return runtime;
			return {
				kind: "missing",
				name: full,
				...optIn ? { optIn } : {}
			};
		}
		const wave = WAVES$1[name];
		if (wave) return {
			kind: "synth",
			wave,
			params: {}
		};
		const own = this.layered(this.before, name, options);
		if (own) return own;
		const preset = SYNTH_PRESETS[name];
		if (preset) return {
			kind: "synth",
			wave: preset.wave,
			params: preset.params
		};
		const bundledHit = this.bundledSound(name, options);
		if (bundledHit) return bundledHit;
		if (name.startsWith("gm_") && !this.pack("fluid")) return { kind: "unknown" };
		const found = this.font(name, options) ?? this.vcsl(name, options) ?? this.layered(this.after, name, options);
		if (found) return found;
		const optIn = this.gatedPack(name);
		const runtime = this.runtime(name, options, optIn);
		if (runtime) return runtime;
		return optIn ? {
			kind: "unknown",
			optIn
		} : { kind: "unknown" };
	}
	/** The opt-in pack that holds `name` when the program has not loaded it. */
	gatedPack(name) {
		if (!this.packs.has("dirt") && this.pack("dirt")?.sounds[name]?.length) return "dirt";
		if (!this.packs.has("machines")) {
			const machines = this.pack("machines");
			if (machines && machineKey(machines, name)) return "machines";
		}
	}
	/** The first of `layers` that holds `name`. */
	layered(layers, name, options) {
		for (const layer of layers) {
			const found = layer === "dirt" ? this.dirt(name, options) : layer === "machines" ? this.machine(name, options) : this.fromMap(layer, name, options);
			if (found) return found;
		}
	}
	/** A sample map of the program's (`samples({...})`, or one fetched by address). */
	fromMap({ id, sounds }, name, options) {
		const files = sounds[name];
		if (!files?.length) return void 0;
		const pitched = files.some((f) => f.note !== void 0);
		const index = pitched ? files.indexOf(nearest(files.filter((f) => f.note !== void 0), (f) => f.note, options.note ?? DEFAULT_PITCHED_NOTE)) : variantIndex(options.n, files.length);
		const file = files[index];
		return this.sample(`smp${id}/${name}/${index}`, {
			source: {
				url: file.url,
				format: "audio",
				license: "unknown (loaded by samples())"
			},
			label: pitched ? name : `${name}:${index}`,
			root: file.note,
			pitched
		});
	}
	bundledSound(name, options) {
		const kit = UZU[name];
		if (kit) {
			const index = variantIndex(options.n, kit.length);
			return this.bundledAsset(kit[index], `${name}:${index}`);
		}
		const one = WALZER_SAMPLES[name];
		if (one) return this.bundledAsset(one, name);
		const vox = VOX_NAMES[name];
		if (vox) {
			const chop = VOX[vox];
			return this.bundledAsset(vox, name, {
				root: chop.root,
				loop: chop.loop,
				gated: chop.loop !== void 0
			});
		}
		const zoned = WALZER_ZONED[name];
		if (zoned) {
			const zones = INSTRUMENTS[zoned.zones];
			const zone = zones[zoneFor(zones, options.note ?? DEFAULT_PITCHED_NOTE)];
			return this.bundledAsset(zone.asset, name, {
				root: zone.root,
				loop: zone.loop,
				gated: zoned.gated || zone.loop !== void 0,
				pitched: true
			});
		}
	}
	bundledAsset(id, label, extra = {}) {
		const asset = ASSETS[id];
		if (!asset) throw new Error(`Bundled asset ${id} is missing from the index.`);
		return this.sample(id, {
			source: {
				url: `audio/${asset.file}`,
				format: asset.file.endsWith(".flac") ? "flac" : "wav",
				...asset.hash ? { hash: asset.hash } : {},
				license: asset.license,
				bundled: true,
				sampleRate: asset.sampleRate,
				frames: asset.frames,
				channels: asset.channels
			},
			label,
			...extra,
			seconds: asset.frames / asset.sampleRate
		});
	}
	/** `gm_*` General MIDI soundfonts (FluidR3). `n` picks one of the program's variants. */
	font(name, options) {
		if (!name.startsWith("gm_")) return void 0;
		const fluid = this.pack("fluid");
		if (!fluid) return void 0;
		const key = name.slice(3);
		const variants = fluid.programs[FONT_ALIASES[key] ?? key];
		if (!variants?.length) return void 0;
		const index = variantIndex(options.n, variants.length);
		const variant = variants[index];
		const note = options.note ?? DEFAULT_PITCHED_NOTE;
		const z = zoneFor(variant.zones, note);
		const zone = variant.zones[z];
		const loop = zone.loop;
		const local = BUNDLED_FONTS[variant.file];
		if (local) {
			const bundledZone = INSTRUMENTS[local][z];
			if (bundledZone) return this.bundledAsset(bundledZone.asset, `${name}:${index}`, {
				root: bundledZone.root,
				loop: bundledZone.loop,
				gated: true,
				pitched: true,
				level: SOUNDFONT_LEVEL
			});
		}
		return this.sample(`gm/${key}/${index}/${z}`, {
			source: {
				url: fluid.base + variant.file,
				format: "webaudiofont",
				zone: z,
				license: fluid.license
			},
			label: `${name}:${index}`,
			root: zone.root,
			loop,
			gated: true,
			pitched: true,
			level: SOUNDFONT_LEVEL
		});
	}
	vcsl(name, options) {
		const vcslPack = this.pack("vcsl");
		const entry = vcslPack?.sounds[name];
		if (!vcslPack || !entry) return void 0;
		const base = vcslPack.base + encodePath(entry.dir);
		if (entry.notes) {
			const note = options.note ?? DEFAULT_PITCHED_NOTE;
			const pick = nearest(entry.notes, ([pitch]) => pitch, note);
			const index = entry.notes.indexOf(pick);
			return this.sample(`vcsl/${name}/${index}`, {
				source: {
					url: base + encodePath(pick[1]),
					format: "wav",
					license: vcslPack.license
				},
				label: name,
				root: pick[0],
				pitched: true
			});
		}
		const files = entry.files;
		const index = variantIndex(options.n, files.length);
		return this.sample(`vcsl/${name}/${index}`, {
			source: {
				url: base + encodePath(files[index]),
				format: "wav",
				license: vcslPack.license
			},
			label: `${name}:${index}`
		});
	}
	dirt(name, options) {
		const dirtPack = this.pack("dirt");
		const files = dirtPack?.sounds[name];
		if (!dirtPack || !files?.length) return void 0;
		const index = variantIndex(options.n, files.length);
		return this.sample(`dirt/${name}/${index}`, {
			source: {
				url: dirtPack.base + encodePath(`${name}/${files[index]}`),
				format: "audio",
				license: dirtPack.license
			},
			label: `${name}:${index}`
		});
	}
	machine(name, options) {
		const machinePack = this.pack("machines");
		if (!machinePack) return void 0;
		const key = machineKey(machinePack, name);
		if (!key) return void 0;
		name = key;
		const entry = machinePack.sounds[key];
		const index = variantIndex(options.n, entry.files.length);
		return this.sample(`tdm/${name}/${index}`, {
			source: {
				url: machinePack.base + encodePath(entry.dir + entry.files[index]),
				format: "audio",
				license: machinePack.license
			},
			label: `${name}:${index}`
		});
	}
	/** Names left for the player to find in sample maps it fetches itself. */
	runtime(name, options, optIn) {
		if (!this.manifests.length) return void 0;
		const n = Math.round(options.n ?? 0);
		const found = this.sample(`ext/${name}/${n}`, {
			source: {
				format: "audio",
				manifests: [...this.manifests],
				name,
				n,
				license: "unknown (loaded by samples())"
			},
			label: `${name}:${n}`
		});
		return optIn && found.kind === "sample" ? {
			...found,
			optIn
		} : found;
	}
	sample(id, s) {
		const source = {
			...s.source,
			...s.root === void 0 ? {} : { root: s.root },
			...s.loop ? { loop: s.loop } : {}
		};
		this.sources.set(id, source);
		return {
			kind: "sample",
			asset: id,
			source,
			label: s.label,
			...s.root === void 0 ? {} : { root: s.root },
			...s.loop ? { loop: s.loop } : {},
			gated: s.gated ?? false,
			pitched: s.pitched ?? false,
			...s.level === void 0 ? {} : { level: s.level },
			...s.seconds === void 0 ? {} : { seconds: s.seconds }
		};
	}
};
/** Kick drums: the events that trigger Walzer's `.duck()` (duckedby: "kick"). */
function isKickSound(name) {
	if (!name) return false;
	return /^(bd|kick\w*|pulseKick|808bd|clubkick|hardkick|.+_bd)$/i.test(name);
}
// src/score/compile.ts
/** Error with a message meant for the editor. */
var CompileError = class extends Error {
	constructor(message) {
		super(message);
		this.name = "CompileError";
	}
};
const AMP_ENV = [
	"attack",
	"decay",
	"sustain",
	"release"
];
const FILTER_ENVS = [
	"lp",
	"hp",
	"bp"
];
const SYNTH_NOTE = 36;
const SAMPLE_ROOT = 36;
const ENGINE_ROOT = 48;
function num(value) {
	if (typeof value === "number") return Number.isFinite(value) ? value : void 0;
	if (typeof value === "string" && value.trim() !== "") {
		const n = Number(value);
		return Number.isFinite(n) ? n : void 0;
	}
}
const round = (x, digits = 6) => {
	const f = 10 ** digits;
	return Math.round(x * f) / f;
};
/** A MIDI number from a note value: numbers are MIDI, names as in `note()`. */
function toMidi(value) {
	return typeof value === "number" || typeof value === "string" ? midiOf(value) : void 0;
}
const freqToMidi = (hz) => 69 + 12 * Math.log2(hz / 440);
var Compiler = class {
	program;
	warnings;
	warned = /* @__PURE__ */ new Set();
	registry;
	/** Opt-in packs that hold sounds the program names without loading them. */
	optIns = /* @__PURE__ */ new Set();
	barsPerSecond;
	bars;
	seconds;
	order = 0;
	constructor(program, options) {
		this.program = program;
		this.warnings = [...program.warnings];
		this.registry = new SampleRegistry({ samples: program.samples.map(withFetchedSounds) });
		for (const url of this.registry.needsMaps) if (sampleMaps()[url] === null) this.warnings.push(`The sample map ${url} could not be loaded, so its sounds only fill gaps: Walzer's own sounds of the same names play instead.`);
		this.barsPerSecond = program.bpm / 240;
		if (!(this.barsPerSecond >= .01 && this.barsPerSecond <= 10)) throw new CompileError(`The tempo must be between 2.4 and 2400 bpm.`);
		this.bars = options.bars ?? program.bars;
		if (!(this.bars > 0 && this.bars <= LIMITS.bars)) throw new CompileError(`A song has more than 0 and at most ${LIMITS.bars} bars.`);
		this.seconds = this.bars / this.barsPerSecond;
		if (this.seconds > LIMITS.seconds) throw new CompileError(`The song lasts ${Math.round(this.seconds)} s; at most ${LIMITS.seconds} s are allowed.`);
	}
	warn(key, message) {
		if (this.warned.has(key)) return;
		this.warned.add(key);
		this.warnings.push(message);
	}
	/** The notes of a track over the song. */
	notes(track, name) {
		try {
			return expand(track.part, {
				bars: this.bars,
				seed: this.program.seed >>> 0,
				loop: this.program.loop
			});
		} catch (error) {
			const message = error instanceof Error ? error.message : String(error);
			const offset = error instanceof NotationError ? error.offset : void 0;
			const source = this.program.source;
			throw new CompileError(`${offset === void 0 || source === void 0 ? "" : `Line ${source.slice(0, offset).split("\n").length}: `}Track "${name}": ${message}`);
		}
	}
	resolved = /* @__PURE__ */ new Map();
	/** Sound resolution, cached per name, variant, bank and note. */
	resolve(sound, n, note, bank) {
		const key = `${sound}\u0000${n}\u0000${note}\u0000${bank}`;
		let hit = this.resolved.get(key);
		if (!hit) {
			hit = this.registry.resolve(sound, {
				n,
				note,
				bank
			});
			this.resolved.set(key, hit);
		}
		return hit;
	}
	/** The track whose note is being compiled, for error messages. */
	trackName = "";
	/** A word where a setting takes a number is a mistake: it is said at once. */
	refuse(key, raw) {
		const method = [...SOUND_METHODS].find(([, keys]) => keys.includes(key))?.[0] ?? key;
		const several = raw.includes(":") ? " Write several values as separate arguments: .adsr(0.01, 0.2, 0.5, 0.3)." : "";
		throw new CompileError(`Track "${this.trackName}": .${method}() takes a number for "${key}", not "${raw}".${several}`);
	}
	/** The number of a setting that takes only numbers; nothing when it is not set. */
	number(key, value) {
		const raw = firstOf(value);
		const n = num(raw);
		if (n === void 0 && typeof raw === "string") this.refuse(key, raw);
		return n;
	}
	/** One note → one event draft (or none, for a bank that lacks the sound). */
	event(note_, track, trackName) {
		this.trackName = trackName;
		const value = note_.values;
		const sound = value.sound === void 0 ? void 0 : String(firstOf(value.sound));
		if (sound === "~" || sound === "-" || sound === "_" || sound === "") return void 0;
		let note;
		const freq = num(firstOf(value.freq));
		if (freq !== void 0 && freq > 0) note = freqToMidi(freq);
		else if (value.note !== void 0) note = toMidi(firstOf(value.note));
		const n = this.number("variant", value.variant);
		const bank = value.bank === void 0 ? void 0 : String(firstOf(value.bank));
		const found = sound === void 0 ? {
			kind: "synth",
			wave: "triangle",
			params: {}
		} : this.resolve(sound, n, note, bank);
		if (found.kind === "missing") {
			if (found.optIn) {
				this.optIns.add(found.optIn);
				this.warn(`missing:${found.name}`, `${gatedMessage(`bank "${bank}" (${found.name})`, found.optIn)} Until then its events are dropped.`);
			} else this.warn(`missing:${found.name}`, `The bank has no sound "${found.name}"; its events are dropped.`);
			return;
		}
		if (found.kind === "sample" && found.optIn) {
			this.optIns.add(found.optIn);
			this.warn(`optin:${bank ? `${bank}_${sound}` : sound}`, `${gatedMessage(bank ? `bank "${bank}" (${bank}_${sound})` : `"${sound}"`, found.optIn)} Until then it is looked up only in the sample maps the program loads.`);
		}
		if (found.kind === "unknown") {
			if (found.optIn) {
				this.optIns.add(found.optIn);
				this.warn(`unknown:${sound}`, `${gatedMessage(`"${sound}"`, found.optIn)} Until then it plays as a sine.`);
			} else this.warn(`unknown:${sound}`, `Unknown sound "${sound}"; it plays as a sine.`);
		}
		const resolved = found.kind === "unknown" ? {
			kind: "synth",
			wave: "sine",
			params: {}
		} : found;
		const gate = this.number("gate", value.gate);
		let d = note_.length * (gate ?? 1) / this.barsPerSecond;
		if (!(d > 0)) return void 0;
		d = Math.min(d, LIMITS.gate);
		let t = note_.start / this.barsPerSecond;
		const nudge = num(value.nudge);
		if (nudge) {
			t += nudge;
			if (this.program.loop) t = (t % this.seconds + this.seconds) % this.seconds;
			else if (t < 0) t = 0;
			else if (t >= this.seconds) return void 0;
		}
		const p = {};
		const bus = {};
		if (resolved.kind === "synth") Object.assign(p, resolved.params);
		for (const [key, raw] of Object.entries(value)) {
			if (CONSUMED.has(key)) continue;
			if (!KNOWN_CONTROLS.has(key)) {
				this.warn(`unknown-control:${key}`, `"${key}" is not a parameter of the score; it is ignored.`);
				continue;
			}
			const sync = SYNC_RATES[key];
			if (sync) {
				const rate = this.number(key, raw);
				if (rate !== void 0) p[sync] = rate * this.barsPerSecond;
				continue;
			}
			const v = this.paramValue(key, raw);
			if (v !== void 0) p[key] = v;
		}
		if (resolved.kind === "sample" && resolved.level !== void 0) p.gain = (typeof p.gain === "number" ? p.gain : VOICE_DEFAULTS.gain) * resolved.level;
		for (const key of [...DELAY_STATE, ...REVERB_STATE]) {
			const raw = value[key];
			if (raw === void 0) continue;
			if (key === "ir") {
				const ir = this.impulse(raw, value.irvariant);
				if (ir) bus.ir = ir;
				continue;
			}
			const v = key === "roomtype" && typeof raw === "string" && num(raw) === void 0 ? raw : this.number(key, raw);
			if (v !== void 0) bus[key] = v;
		}
		const delaysync = this.number("delaysync", value.delaysync);
		if (delaysync !== void 0) bus.delaytime = delaysync / this.barsPerSecond;
		if (typeof bus.delayfeedback === "number") bus.delayfeedback = Math.min(.98, bus.delayfeedback);
		const sendsDelay = (num(firstOf(value.delay)) ?? 0) > 0;
		const sendsReverb = (num(firstOf(value.room)) ?? 0) > 0;
		let src;
		let deferred;
		const loopFlag = (num(value.loop) ?? 0) > 0;
		if (resolved.kind === "synth") {
			src = { wave: resolved.wave };
			if (note === void 0) note = SYNTH_NOTE;
		} else {
			const gated = resolved.gated || gate !== void 0 || loopFlag || value.release !== void 0;
			let loop = resolved.loop;
			if (loopFlag) {
				const lb = num(value.loopBegin) ?? 0;
				const le = num(value.loopEnd) ?? 1;
				if (resolved.seconds !== void 0) loop = [round(lb * resolved.seconds), round(le * resolved.seconds)];
				else deferred = {
					asset: resolved.asset,
					loop: [lb, le]
				};
			}
			const root = resolved.root ?? (note === void 0 ? void 0 : SAMPLE_ROOT);
			src = {
				sample: resolved.asset,
				...root !== void 0 && root !== ENGINE_ROOT ? { root: round(root, 4) } : {},
				...gated ? { gated: true } : {},
				...loop ? { loop } : {}
			};
			if (value.unit === "c") {
				const speed = typeof p.speed === "number" ? p.speed : 1;
				if (resolved.seconds !== void 0) p.speed = speed * resolved.seconds;
				else deferred = {
					...deferred,
					asset: resolved.asset,
					speed
				};
			}
			delete p.loop;
			delete p.loopBegin;
			delete p.loopEnd;
		}
		this.completeEnvelopes(p);
		for (const [key, def] of Object.entries(VOICE_DEFAULTS)) if (p[key] === def) delete p[key];
		if (Object.keys(p).length > LIMITS.paramKeys) throw new CompileError(`An event of track "${trackName}" has more than ${LIMITS.paramKeys} controls.`);
		const busLabel = this.number("bus", value.bus) ?? 1;
		return {
			t,
			d,
			track,
			order: this.order++,
			busLabel,
			src,
			...note === void 0 ? {} : { note: round(note, 4) },
			p,
			bus,
			sendsDelay,
			sendsReverb,
			...note_.sites.length ? { locations: note_.sites.map(([start, end]) => ({
				start,
				end
			})) } : {},
			...deferred ? { deferred } : {},
			sound: resolved.kind === "sample" ? bank ? `${bank}_${sound}` : sound : sound,
			...resolved.kind === "sample" ? { label: resolved.label } : {}
		};
	}
	impulse(raw, variant) {
		const name = String(firstOf(raw));
		const resolved = this.registry.resolve(name, { n: num(variant) });
		const optIn = resolved.kind === "sample" || resolved.kind === "unknown" ? resolved.optIn : void 0;
		if (optIn) {
			this.optIns.add(optIn);
			this.warn(`ir:${name}`, `${gatedMessage(`impulse response "${name}"`, optIn)} ${resolved.kind === "sample" ? "Until then it is looked up only in the sample maps the program loads." : "Until then the generated reverb is used."}`);
		}
		if (resolved.kind === "sample") return resolved.asset;
		if (!optIn) this.warn(`ir:${name}`, `Unknown impulse response "${name}"; the generated reverb is used.`);
	}
	/** A control value for `p`: numbers, short strings, number arrays. */
	paramValue(key, raw) {
		if (Array.isArray(raw)) {
			if (ARRAY_CONTROLS.has(key)) {
				const list = raw.map((x) => num(x)).filter((x) => x !== void 0);
				if (list.length > LIMITS.arrayLength) throw new CompileError(`"${key}" holds more than ${LIMITS.arrayLength} values.`);
				return list;
			}
			this.warn(`list:${key}`, `"${key}" takes one value, not a list; the first one is used.`);
			return this.paramValue(key, raw[0]);
		}
		if (typeof raw === "number") return Number.isFinite(raw) ? raw : void 0;
		if (typeof raw === "boolean") return raw ? 1 : 0;
		if (typeof raw === "string") {
			const n = num(raw);
			if (n !== void 0) return n;
			if (!WORD_CONTROLS.has(key)) this.refuse(key, raw);
			if (raw.length > LIMITS.string) return raw.slice(0, LIMITS.string);
			return raw;
		}
	}
	/**
	* Envelopes: when any control of an envelope is set, all of its controls are written,
	* filled in by the engine's default rules, so the
	* engine never has to apply them.
	*/
	completeEnvelopes(p) {
		const has = (k) => typeof p[k] === "number";
		if (AMP_ENV.some(has)) {
			p.attack ??= .001;
			const decaySet = has("decay");
			p.decay ??= .001;
			p.sustain ??= decaySet ? 0 : 1;
			p.release ??= .01;
		}
		for (const f of FILTER_ENVS) {
			const times = [
				"attack",
				"decay",
				"sustain",
				"release"
			].map((k) => `${f}${k}`).some(has);
			if (!times && !has(`${f}env`)) continue;
			p[`${f}env`] ??= 1;
			if (!times) {
				p[`${f}attack`] = .005;
				p[`${f}decay`] = .14;
				p[`${f}sustain`] = 0;
				p[`${f}release`] = .01;
			} else {
				const decaySet = has(`${f}decay`);
				p[`${f}attack`] ??= .001;
				p[`${f}decay`] ??= .001;
				p[`${f}sustain`] ??= decaySet ? 0 : 1;
				p[`${f}release`] ??= .01;
			}
		}
		if (has("penv")) {
			if (![
				"pattack",
				"pdecay",
				"psustain",
				"prelease"
			].some(has)) {
				p.pattack = .2;
				p.pdecay = .001;
				p.psustain = 1;
				p.prelease = 0;
			} else {
				const decaySet = has("pdecay");
				p.pattack ??= .001;
				p.pdecay ??= .001;
				p.psustain ??= decaySet ? 0 : 1;
				p.prelease ??= 0;
			}
			p.panchor ??= p.psustain;
		}
		if ([
			"fmattack",
			"fmdecay",
			"fmsustain",
			"fmrelease"
		].some(has)) {
			const decaySet = has("fmdecay");
			p.fmattack ??= .001;
			p.fmdecay ??= .001;
			p.fmsustain ??= decaySet ? 0 : 1;
			p.fmrelease ??= 0;
		}
	}
	compile() {
		const program = this.program;
		if (program.tracks.length > LIMITS.tracks) throw new CompileError(`A score has at most ${LIMITS.tracks} tracks; this one has ${program.tracks.length}.`);
		const tracks = [];
		const drafts = [];
		const ducked = /* @__PURE__ */ new Map();
		const names = /* @__PURE__ */ new Set();
		program.tracks.forEach((track, index) => {
			let name = track.name.trim().slice(0, 60) || `track${index + 1}`;
			while (names.has(name)) name = `${name}'`.slice(-60);
			names.add(name);
			const intensity = track.intensity;
			for (const note of this.notes(track, name)) {
				const value = note.values;
				if (typeof value.duckedby === "string" && !ducked.has(index)) ducked.set(index, {
					by: value.duckedby,
					depth: num(firstOf(value.duckdepth)) ?? .4,
					attack: num(firstOf(value.duckattack)) ?? .18
				});
				const draft = this.event(note, index, name);
				if (!draft) continue;
				if (ducked.has(index)) {
					delete draft.p.duckdepth;
					delete draft.p.duckattack;
					delete draft.p.duckonset;
				}
				drafts.push(draft);
			}
			tracks.push({
				name,
				...intensity ? { intensity: Math.max(0, Math.min(1, intensity)) } : {}
			});
		});
		if (drafts.length > LIMITS.events) throw new CompileError(`The loop has ${drafts.length} events; at most ${LIMITS.events} are allowed.`);
		const labels = [...new Set(drafts.map((d) => d.busLabel))].sort((a, b) => typeof a === "number" && typeof b === "number" ? a - b : String(a).localeCompare(String(b)));
		if (!labels.length) labels.push(1);
		const busOf = new Map(labels.map((l, i) => [l, i]));
		const busLabels = [...labels];
		const duckBus = /* @__PURE__ */ new Map();
		const byName = [...ducked.keys()].sort((a, b) => tracks[a].name < tracks[b].name ? -1 : 1);
		for (const trackIndex of byName) {
			const base = drafts.find((d) => d.track === trackIndex)?.busLabel ?? labels[0];
			duckBus.set(trackIndex, busLabels.length);
			busLabels.push(`${base}:${tracks[trackIndex].name}`);
		}
		if (busLabels.length > LIMITS.buses) throw new CompileError(`A score has at most ${LIMITS.buses} buses; this one needs ${busLabels.length}.`);
		const dense = (d) => duckBus.get(d.track) ?? busOf.get(d.busLabel);
		const trackNames = tracks.map((t) => t.name);
		for (const [index, duck] of ducked) if (duck.by !== "kick" && !trackNames.includes(duck.by)) this.warn(`duck:${duck.by}`, `.duck() of "${trackNames[index]}" names the track "${duck.by}", which the song does not have; nothing ducks it.`);
		for (const d of drafts) {
			const targets = [];
			const depth = [];
			const attack = [];
			const onset = [];
			const explicit = d.p.duckbus;
			if (explicit !== void 0) {
				const list = Array.isArray(explicit) ? explicit : [explicit];
				const at = (key, i, fallback) => {
					const v = d.p[key];
					if (Array.isArray(v)) return v[i] ?? v[v.length - 1] ?? fallback;
					return typeof v === "number" ? v : fallback;
				};
				list.forEach((label, i) => {
					const target = busOf.get(typeof label === "number" ? label : Number(label));
					if (target === void 0) return;
					targets.push(target);
					depth.push(at("duckdepth", i, 1));
					attack.push(at("duckattack", i, .1));
					onset.push(at("duckonset", i, .003));
				});
			}
			for (const trackIndex of byName) {
				const duck = ducked.get(trackIndex);
				if (trackIndex === d.track) continue;
				if (!(duck.by === "kick" ? isKickSound(d.sound) || trackNames[d.track] === "kick" : trackNames[d.track] === duck.by)) continue;
				targets.push(duckBus.get(trackIndex));
				depth.push(duck.depth);
				attack.push(duck.attack);
				onset.push(.001);
			}
			delete d.p.duckbus;
			delete d.p.duckdepth;
			delete d.p.duckattack;
			delete d.p.duckonset;
			if (targets.length) {
				d.p.duckbus = targets;
				d.p.duckdepth = depth;
				d.p.duckattack = attack;
				d.p.duckonset = onset;
			}
		}
		drafts.sort((a, b) => a.t - b.t || a.track - b.track || a.order - b.order);
		const buses = busLabels.map((label) => ({ label }));
		this.busStates(drafts, buses, dense);
		const sources = {};
		const assets = {};
		for (const d of drafts) {
			const id = "sample" in d.src ? d.src.sample : void 0;
			for (const asset of [id, typeof d.bus.ir === "string" ? d.bus.ir : void 0]) if (asset && !sources[asset]) {
				const source = this.registry.sources.get(asset);
				sources[asset] = source;
				assets[asset] = {
					...source.sampleRate ? { sampleRate: source.sampleRate } : {},
					...source.frames ? { frames: source.frames } : {},
					...source.channels ? { channels: source.channels } : {},
					name: (asset === id ? labelOf(asset) : asset).slice(0, LIMITS.string),
					license: source.license.slice(0, LIMITS.string)
				};
			}
		}
		if (Object.keys(assets).length > LIMITS.assets) throw new CompileError(`The score uses ${Object.keys(assets).length} samples; at most ${LIMITS.assets} are allowed.`);
		const events = [];
		const locations = [];
		const deferred = [];
		for (const d of drafts) {
			const bus = dense(d);
			const event = {
				t: Math.min(round(d.t), round(this.seconds - 1e-6)),
				d: Math.max(round(d.d), 1e-6),
				track: d.track,
				...bus ? { bus } : {},
				src: d.src,
				...d.note === void 0 ? {} : { note: d.note },
				...Object.keys(d.p).length ? { p: d.p } : {}
			};
			if (d.deferred) deferred.push({
				event: events.length,
				...d.deferred
			});
			events.push(event);
			locations.push(d.locations);
		}
		const score = {
			version: 2,
			...program.title ? { title: program.title.slice(0, LIMITS.string) } : {},
			bpm: program.bpm,
			bars: this.bars,
			seconds: this.seconds,
			...program.loop ? {} : {
				loop: false,
				tail: program.tail
			},
			seed: program.seed >>> 0,
			...program.maxPolyphony ? { maxPolyphony: program.maxPolyphony } : {},
			master: program.master ?? { ...DEFAULT_MASTER },
			tracks,
			buses,
			assets,
			events
		};
		const needs = [...this.registry.needs];
		const needsMaps = [...this.registry.needsMaps];
		const needsOptIn = GATED_PACKS.filter((pack) => this.optIns.has(pack));
		return {
			score,
			sources,
			locations,
			deferred,
			warnings: this.warnings,
			...needs.length ? { needs } : {},
			...needsMaps.length ? { needsMaps } : {},
			...needsOptIn.length ? { needsOptIn } : {}
		};
		function labelOf(asset) {
			return drafts.find((x) => "sample" in x.src && x.src.sample === asset)?.label ?? asset;
		}
	}
	/**
	* Bus delay and reverb state: events that send to an effect set its
	* bus settings at their onset; a looping score starts in the state it ends in.
	*/
	busStates(drafts, buses, dense) {
		const reverbs = /* @__PURE__ */ new Set();
		let reverbSeconds = 0;
		const seed = this.program.seed >>> 0;
		buses.forEach((bus, index) => {
			const defaults = {
				...BUS_DEFAULTS,
				roomseed: seed
			};
			const first = {};
			const end = { ...defaults };
			for (const d of drafts) {
				if (dense(d) !== index) continue;
				for (const key of [...d.sendsDelay ? DELAY_STATE : [], ...d.sendsReverb ? REVERB_STATE : []]) {
					const v = d.bus[key];
					if (v === void 0) continue;
					if (!(key in first)) first[key] = v;
					end[key] = v;
				}
			}
			const initial = this.program.loop ? end : {
				...defaults,
				...first
			};
			const state = { ...initial };
			const changes = [];
			for (const d of drafts) {
				if (dense(d) !== index) continue;
				const keys = [...d.sendsDelay ? DELAY_STATE : [], ...d.sendsReverb ? REVERB_STATE : []].filter((k) => d.bus[k] !== void 0);
				if (!keys.length) continue;
				const change = {};
				for (const key of keys) {
					const v = d.bus[key];
					if (state[key] !== v) {
						change[key] = v;
						state[key] = v;
					}
				}
				if (!Object.keys(change).length) continue;
				const last = changes[changes.length - 1];
				if (last && d.t - last.t < .01) Object.assign(last, change);
				else changes.push({
					t: Math.min(round(d.t), round(this.seconds - 1e-6)),
					...change
				});
			}
			for (const [key, v] of Object.entries(initial)) if (v !== void 0 && v !== defaults[key]) bus[key] = v;
			const kept = changes.filter((c) => Object.keys(c).length > 1);
			if (drafts.some((d) => dense(d) === index && d.sendsReverb)) {
				const config = (s) => REVERB_STATE.map((k) => String(s[k] ?? defaults[k] ?? "")).join("|");
				const walk = {
					...defaults,
					...bus
				};
				const configs = [config(walk)];
				for (const c of kept) {
					Object.assign(walk, c);
					configs.push(config(walk));
				}
				for (const c of configs) if (!reverbs.has(c)) {
					reverbs.add(c);
					reverbSeconds += Number(c.split("|")[0]) || 0;
				}
				if (reverbs.size > LIMITS.reverbs || reverbSeconds > LIMITS.reverbSeconds) throw new CompileError(`The score needs ${reverbs.size} different reverbs (${round(reverbSeconds, 1)} s of room size); at most ${LIMITS.reverbs} and ${LIMITS.reverbSeconds} s are allowed.`);
			}
			if (kept.length > LIMITS.busChanges) {
				this.warn(`changes:${index}`, `Bus ${bus.label} changes its effects more than ${LIMITS.busChanges} times; later changes are dropped.`);
				kept.length = LIMITS.busChanges;
			}
			if (kept.length) bus.changes = kept;
		});
	}
};
function firstOf(value) {
	return Array.isArray(value) ? value[0] : value;
}
/** Compiles a program into a Score v2 plus the data the player and editor need. */
function compileProgram(program, options = {}) {
	try {
		return new Compiler(program, options).compile();
	} catch (error) {
		if (error instanceof NotationError && error.offset !== void 0 && program.source !== void 0) throw new CompileError(`Line ${lineColumn(program.source, error.offset).line}: ${error.message}`);
		throw error;
	}
}
// src/score/validate.ts
const WAVES = /* @__PURE__ */ new Set([
	"sine",
	"triangle",
	"sawtooth",
	"square",
	"pulse",
	"supersaw",
	"user",
	"white",
	"pink",
	"brown",
	"crackle",
	"z_sine",
	"z_sawtooth",
	"z_square",
	"z_tan",
	"z_noise",
	"bytebeat",
	"kick",
	"snare",
	"hat",
	"clap",
	"zzfx"
]);
const BUS_FIELDS = {
	delaytime: [.001, 4],
	delayfeedback: [0, .98],
	roomsize: [.1, 10],
	roomfade: [0, 5],
	roomlp: [30, 2e4],
	roomdim: [30, 2e4],
	roompredelay: [0, 1],
	roomseed: "int",
	roomtype: "string",
	ir: "string",
	irbegin: [0, 1],
	irspeed: [-4, 4]
};
function validateScore(score, options = {}) {
	const errors = [];
	const fail = (path, message) => {
		if (errors.length < 50) errors.push(`${path}: ${message}`);
	};
	const isNum = (v) => typeof v === "number" && Number.isFinite(v);
	const range = (path, v, min, max, required = true) => {
		if (v === void 0) {
			if (required) fail(path, "missing");
			return;
		}
		if (!isNum(v)) fail(path, `not a finite number (${JSON.stringify(v)})`);
		else if (v < min || v > max) fail(path, `${v} outside ${min}–${max}`);
	};
	const str = (path, v, required = false) => {
		if (v === void 0) {
			if (required) fail(path, "missing");
			return;
		}
		if (typeof v !== "string") fail(path, "not a string");
		else if (v.length > LIMITS.string) fail(path, `longer than ${LIMITS.string} characters`);
	};
	if (!score || typeof score !== "object" || Array.isArray(score)) return ["score: not an object"];
	const s = score;
	if (s.version !== 2) fail("version", "must be 2");
	str("title", s.title);
	range("bpm", s.bpm, .6, 19200);
	range("bars", s.bars, 1 / 16, LIMITS.bars);
	range("beatsPerBar", s.beatsPerBar, 1, 32, false);
	range("seconds", s.seconds, 0, LIMITS.seconds);
	if (isNum(s.bpm) && isNum(s.bars) && isNum(s.seconds)) {
		const beats = isNum(s.beatsPerBar) ? s.beatsPerBar : 4;
		const bar = barSeconds({
			bpm: s.bpm,
			beatsPerBar: beats
		});
		if (!(bar >= .1 && bar <= 100)) fail("bpm", "a bar must last between 0.1 and 100 s");
		else if (Math.abs(s.bars * bar - s.seconds) > 1e-6) fail("seconds", "must equal the length of `bars` bars");
	}
	if (s.loop !== void 0 && typeof s.loop !== "boolean") fail("loop", "not a boolean");
	range("tail", s.tail, 0, LIMITS.tail, false);
	if (s.seed !== void 0 && !(Number.isInteger(s.seed) && s.seed >= 0 && s.seed < 2 ** 32)) fail("seed", "must be an integer 0–2^32−1");
	if (s.maxPolyphony !== void 0 && !(Number.isInteger(s.maxPolyphony) && s.maxPolyphony >= 1 && s.maxPolyphony <= 256)) fail("maxPolyphony", "must be an integer 1–256");
	if (s.master !== void 0) {
		const m = s.master;
		range("master.gain", m.gain, 0, 4);
		range("master.dc", m.dc, 0, 100);
		range("master.ceiling", m.ceiling, -24, 0);
		if (![
			"soft",
			"hard",
			"none"
		].includes(String(m.limiter))) fail("master.limiter", "unknown");
	}
	const tracks = s.tracks;
	if (!Array.isArray(tracks) || tracks.length < 1 || tracks.length > LIMITS.tracks) fail("tracks", `needs 1–${LIMITS.tracks} entries`);
	const names = /* @__PURE__ */ new Set();
	(Array.isArray(tracks) ? tracks : []).forEach((t, i) => {
		const track = t;
		if (typeof track.name !== "string" || !track.name || track.name.length > 60) fail(`tracks[${i}].name`, "needs 1–60 characters");
		else if (names.has(track.name)) fail(`tracks[${i}].name`, "not unique");
		else names.add(track.name);
		range(`tracks[${i}].intensity`, track.intensity, 0, 1, false);
		range(`tracks[${i}].gain`, track.gain, 0, 2, false);
	});
	const assets = s.assets ?? {};
	if (typeof assets !== "object" || Array.isArray(assets)) fail("assets", "not an object");
	const assetIds = Object.keys(assets);
	if (assetIds.length > LIMITS.assets) fail("assets", `more than ${LIMITS.assets}`);
	for (const id of assetIds) {
		const a = assets[id];
		str(`assets.${id}`, id);
		range(`assets.${id}.sampleRate`, a.sampleRate, 8e3, 192e3, !!options.requirePcm);
		range(`assets.${id}.frames`, a.frames, 2, 144e4, !!options.requirePcm);
		if (a.channels !== void 0 && a.channels !== 1 && a.channels !== 2) fail(`assets.${id}.channels`, "must be 1 or 2");
		str(`assets.${id}.name`, a.name);
		str(`assets.${id}.license`, a.license);
	}
	const buses = s.buses;
	if (!Array.isArray(buses) || buses.length < 1 || buses.length > LIMITS.buses) fail("buses", `needs 1–${LIMITS.buses} entries`);
	const seconds = isNum(s.seconds) ? s.seconds : Infinity;
	const busField = (path, key, v) => {
		const spec = BUS_FIELDS[key];
		if (!spec) return fail(path, `unknown bus field "${key}"`);
		if (spec === "string") {
			str(path, v, true);
			if (key === "ir" && typeof v === "string" && !(v in assets)) fail(path, `unknown asset "${v}"`);
			if (key === "roomtype" && v !== "generated" && v !== "algorithmic") fail(path, "unknown room type");
		} else if (spec === "int") {
			if (!Number.isInteger(v)) fail(path, "not an integer");
		} else range(path, v, spec[0], spec[1]);
	};
	(Array.isArray(buses) ? buses : []).forEach((o, i) => {
		const bus = o;
		for (const [key, v] of Object.entries(bus)) {
			if (key === "label") {
				if (typeof v !== "number" && typeof v !== "string") fail(`buses[${i}].label`, "number or string");
				continue;
			}
			if (key === "changes") continue;
			busField(`buses[${i}].${key}`, key, v);
		}
		const changes = bus.changes;
		if (changes === void 0) return;
		if (!Array.isArray(changes) || changes.length > LIMITS.busChanges) return fail(`buses[${i}].changes`, `needs at most ${LIMITS.busChanges} entries`);
		let last = -Infinity;
		changes.forEach((c, j) => {
			const change = c;
			const path = `buses[${i}].changes[${j}]`;
			if (!isNum(change.t) || change.t < 0 || change.t >= seconds) fail(`${path}.t`, `must be in [0, ${seconds})`);
			if (isNum(change.t)) {
				if (change.t < last) fail(`${path}.t`, "not sorted");
				last = change.t;
			}
			if (Object.keys(change).length < 2) fail(path, "changes nothing");
			for (const [key, v] of Object.entries(change)) if (key !== "t") busField(`${path}.${key}`, key, v);
		});
	});
	const busCount = Array.isArray(buses) ? buses.length : 0;
	const events = s.events;
	if (!Array.isArray(events)) return [...errors, "events: not an array"];
	if (events.length > LIMITS.events) fail("events", `more than ${LIMITS.events}`);
	let lastT = -Infinity;
	events.forEach((e, i) => {
		const event = e;
		const path = `events[${i}]`;
		if (!isNum(event.t) || event.t < 0 || event.t >= seconds) fail(`${path}.t`, `must be in [0, ${seconds})`);
		else {
			if (event.t < lastT) fail(`${path}.t`, "events not sorted by t");
			lastT = event.t;
		}
		if (!isNum(event.d) || event.d <= 0 || event.d > LIMITS.gate) fail(`${path}.d`, "must be > 0 and ≤ 2048");
		if (!Number.isInteger(event.track) || event.track < 0 || event.track >= (Array.isArray(tracks) ? tracks.length : 0)) fail(`${path}.track`, "not a track index");
		if (event.bus !== void 0 && !(Number.isInteger(event.bus) && event.bus >= 0 && event.bus < busCount)) fail(`${path}.bus`, "not a bus index");
		range(`${path}.note`, event.note, 0, 127, false);
		const src = event.src;
		if (!src || typeof src !== "object") fail(`${path}.src`, "missing");
		else if ("wave" in src) {
			if (!WAVES.has(String(src.wave))) fail(`${path}.src.wave`, `unknown wave "${src.wave}"`);
		} else if ("sample" in src) {
			if (typeof src.sample !== "string" || !(src.sample in assets)) fail(`${path}.src.sample`, `unknown asset "${src.sample}"`);
			range(`${path}.src.root`, src.root, -24, 151, false);
			if (src.gated !== void 0 && typeof src.gated !== "boolean") fail(`${path}.src.gated`, "not a boolean");
			if (src.loop !== void 0) {
				const loop = src.loop;
				if (!Array.isArray(loop) || loop.length !== 2 || !loop.every(isNum) || loop[0] > loop[1]) fail(`${path}.src.loop`, "must be [start, end] in seconds");
			}
		} else if ("wavetable" in src) {
			if (typeof src.wavetable !== "string" || !(src.wavetable in assets)) fail(`${path}.src.wavetable`, "unknown asset");
			if (!Number.isInteger(src.frame) || src.frame < 2) fail(`${path}.src.frame`, "must be an integer ≥ 2");
		} else fail(`${path}.src`, "needs wave, sample or wavetable");
		const p = event.p;
		if (p === void 0) return;
		if (typeof p !== "object" || Array.isArray(p)) return fail(`${path}.p`, "not an object");
		const keys = Object.keys(p);
		if (keys.length > LIMITS.paramKeys) fail(`${path}.p`, `more than ${LIMITS.paramKeys} keys`);
		for (const key of keys) {
			const v = p[key];
			if (Array.isArray(v)) {
				if (v.length > LIMITS.arrayLength || !v.every(isNum)) fail(`${path}.p.${key}`, "array of at most 64 numbers");
				if (key === "duckbus" && !v.every((x) => Number.isInteger(x) && x >= 0 && x < busCount)) fail(`${path}.p.duckbus`, "not bus indices");
			} else if (typeof v === "string") {
				if (v.length > LIMITS.string) fail(`${path}.p.${key}`, "string too long");
				if (VOICE_CONTROLS.has(key) && !WORD_CONTROLS.has(key)) fail(`${path}.p.${key}`, `not a number (${JSON.stringify(v)})`);
			} else if (!isNum(v)) fail(`${path}.p.${key}`, `malformed value ${JSON.stringify(v)}`);
		}
	});
	return errors;
}
// src/score/load-packs.ts
const IMPORTS = {
	fluid: () => import("./fluidr3-C1TufSqX.js"),
	vcsl: () => import("./vcsl-B6LOEdVV.js"),
	dirt: () => import("./dirt-samples-Pw2qkD40.js"),
	machines: () => import("./drum-machines-C8KYG1NG.js")
};
const loading = /* @__PURE__ */ new Map();
/** Loads the named packs (all of them by default). Safe to call again. */
function loadSamplePacks(names = PACK_NAMES) {
	return Promise.all([...names].map((name) => {
		let hit = loading.get(name);
		if (!hit) {
			hit = IMPORTS[name]().then((m) => registerSamplePacks({ [name]: m.default }), (error) => {
				loading.delete(name);
				throw error;
			});
			loading.set(name, hit);
		}
		return hit;
	})).then(() => void 0);
}
/** When a sample map failed to load; it is not asked for again for a minute. */
const failed = /* @__PURE__ */ new Map();
const RETRY_MS = 6e4;
/** The sample maps of `urls` still to fetch: not arrived, or failed over a minute ago. */
function missingSampleMaps(urls = []) {
	const now = Date.now();
	return urls.filter((url) => !(url in sampleMaps()) || now - (failed.get(url) ?? now) > RETRY_MS);
}
const MAX_MAP_BYTES = 2097152;
/**
* Fetches sample maps by address (`SampleRegistry.needsMaps`), uncached like the audio of
* such packs. One that cannot be fetched, is too large, or is no sample map is recorded
* as null: the compiler warns and the pack fills gaps at runtime only. Never rejects.
*/
function loadSampleMaps(urls) {
	return Promise.all(missingSampleMaps(urls).map((url) => fetch(url, {
		cache: "no-store",
		credentials: "omit",
		referrerPolicy: "no-referrer"
	}).then(async (response) => {
		if (!response.ok) return void 0;
		if (Number(response.headers.get("content-length") ?? 0) > MAX_MAP_BYTES) throw new Error(`${url} is too large.`);
		const text = await response.text();
		if (text.length > MAX_MAP_BYTES) throw new Error(`${url} is too large.`);
		return JSON.parse(text);
	}).then((map) => {
		if (!map || typeof map !== "object" || Array.isArray(map)) throw new Error(`${url} is not a sample map.`);
		failed.delete(url);
		registerSampleMaps({ [url]: map });
	}).catch(() => {
		failed.set(url, Date.now());
		registerSampleMaps({ [url]: null });
	}))).then(() => void 0);
}
/**
* Compiles, and when the song turns out to need pack indexes or sample maps that have not
* loaded, loads them and compiles again. `compile` must be repeatable (it runs at most
* three times).
*/
async function compileWithPacks(compile) {
	let result = compile();
	for (let tries = 0; tries < 2; tries++) {
		const needs = result.needs ?? [];
		const maps = missingSampleMaps(result.needsMaps);
		if (hasSamplePacks(needs) && !maps.length) break;
		await Promise.all([loadSamplePacks(needs), loadSampleMaps(maps)]);
		result = compile();
	}
	return result;
}
// src/backends/flac.ts
/** True when `bytes` start with the FLAC stream marker. */
function isFlac(bytes) {
	const b = new Uint8Array(bytes, 0, Math.min(4, bytes.byteLength));
	return b[0] === 102 && b[1] === 76 && b[2] === 97 && b[3] === 67;
}
var Bits = class {
	b;
	/** Byte position of the next unread byte; `bit` bits of the byte before it remain. */
	pos;
	cache = 0;
	bit = 0;
	constructor(b, pos) {
		this.b = b;
		this.pos = pos;
	}
	/** Up to 32 bits, unsigned. */
	read(n) {
		let v = 0;
		while (n > 0) {
			if (this.bit === 0) {
				if (this.pos >= this.b.length) throw new Error("FLAC: unexpected end");
				this.cache = this.b[this.pos++];
				this.bit = 8;
			}
			const take = n < this.bit ? n : this.bit;
			const shift = this.bit - take;
			v = v * (1 << take) + (this.cache >>> shift & (1 << take) - 1);
			this.bit -= take;
			n -= take;
		}
		return v;
	}
	signed(n) {
		if (n === 0) return 0;
		const v = this.read(n);
		return v >= 2 ** (n - 1) ? v - 2 ** n : v;
	}
	/** Zeros before the next 1 bit, which is consumed. */
	unary() {
		let count = 0;
		for (;;) {
			if (this.bit === 0) {
				if (this.pos >= this.b.length) throw new Error("FLAC: unexpected end");
				this.cache = this.b[this.pos++];
				this.bit = 8;
				if (this.cache === 0) {
					count += 8;
					this.bit = 0;
					continue;
				}
			}
			const rest = this.cache & (1 << this.bit) - 1;
			if (rest === 0) {
				count += this.bit;
				this.bit = 0;
				continue;
			}
			const lead = Math.clz32(rest) - (32 - this.bit);
			count += lead;
			this.bit -= lead + 1;
			return count;
		}
	}
	align() {
		this.bit = 0;
	}
};
/** STREAMINFO and where the first frame starts. */
function header(b) {
	if (!isFlac(b.buffer.slice(b.byteOffset, b.byteOffset + 4))) throw new Error("FLAC: missing fLaC marker");
	let at = 4;
	let info;
	for (;;) {
		if (at + 4 > b.length) throw new Error("FLAC: truncated metadata");
		const last = (b[at] & 128) !== 0;
		const type = b[at] & 127;
		const size = b[at + 1] << 16 | b[at + 2] << 8 | b[at + 3];
		if (type === 0) {
			const r = new Bits(b, at + 4 + 10);
			info = {
				sampleRate: r.read(20),
				channels: r.read(3) + 1,
				bitsPerSample: r.read(5) + 1,
				frames: r.read(4) * 2 ** 32 + r.read(32)
			};
		}
		at += 4 + size;
		if (last) break;
	}
	if (!info) throw new Error("FLAC: no STREAMINFO");
	return {
		info,
		start: at
	};
}
const BLOCK_SIZES = [
	0,
	192,
	576,
	1152,
	2304,
	4608,
	-1,
	-2,
	256,
	512,
	1024,
	2048,
	4096,
	8192,
	16384,
	32768
];
const SIZES = [
	0,
	8,
	12,
	0,
	16,
	20,
	24,
	32
];
/** Rice-coded residual into `out[order..n)`. */
function residual(r, order, n, out) {
	const method = r.read(2);
	if (method > 1) throw new Error("FLAC: reserved residual coding");
	const paramBits = method === 0 ? 4 : 5;
	const escape = method === 0 ? 15 : 31;
	const partitionOrder = r.read(4);
	const partitions = 1 << partitionOrder;
	const per = n >> partitionOrder;
	let at = order;
	for (let p = 0; p < partitions; p++) {
		const count = p === 0 ? per - order : per;
		const k = r.read(paramBits);
		if (k === escape) {
			const bits = r.read(5);
			for (let i = 0; i < count; i++) out[at++] = r.signed(bits);
			continue;
		}
		const scale = 2 ** k;
		for (let i = 0; i < count; i++) {
			const v = r.unary() * scale + r.read(k);
			out[at++] = v % 2 === 0 ? v / 2 : -(v + 1) / 2;
		}
	}
}
/** One subframe of `n` samples at `bits` bits into `out`. */
function subframe(r, bits, n, out) {
	if (r.read(1)) throw new Error("FLAC: bad subframe padding");
	const type = r.read(6);
	let wasted = 0;
	if (r.read(1)) wasted = r.unary() + 1;
	bits -= wasted;
	if (type === 0) {
		const v = r.signed(bits);
		out.fill(v, 0, n);
	} else if (type === 1) for (let i = 0; i < n; i++) out[i] = r.signed(bits);
	else if (type >= 8 && type <= 12) {
		const order = type - 8;
		for (let i = 0; i < order; i++) out[i] = r.signed(bits);
		residual(r, order, n, out);
		for (let i = order; i < n; i++) {
			const a = out[i - 1], b = out[i - 2], c = out[i - 3], d = out[i - 4];
			out[i] += order === 0 ? 0 : order === 1 ? a : order === 2 ? 2 * a - b : order === 3 ? 3 * a - 3 * b + c : 4 * a - 6 * b + 4 * c - d;
		}
	} else if (type >= 32) {
		const order = type - 31;
		for (let i = 0; i < order; i++) out[i] = r.signed(bits);
		const precision = r.read(4) + 1;
		if (precision === 16) throw new Error("FLAC: bad LPC precision");
		const shift = r.signed(5);
		if (shift < 0) throw new Error("FLAC: negative LPC shift");
		const coefs = [];
		for (let i = 0; i < order; i++) coefs.push(r.signed(precision));
		residual(r, order, n, out);
		const div = 2 ** shift;
		for (let i = order; i < n; i++) {
			let sum = 0;
			for (let j = 0; j < order; j++) sum += coefs[j] * out[i - 1 - j];
			out[i] += Math.floor(sum / div);
		}
	} else throw new Error(`FLAC: reserved subframe type ${type}`);
	if (wasted) for (let i = 0; i < n; i++) out[i] *= 2 ** wasted;
}
/** Decodes a whole FLAC stream to float PCM in [-1, 1). */
function decodeFlac(bytes) {
	const b = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
	const { info, start } = header(b);
	if (info.channels > 2) throw new Error(`FLAC: ${info.channels} channels (Walzer plays mono or stereo)`);
	const scale = 1 / 2 ** (info.bitsPerSample - 1);
	const out = Array.from({ length: info.channels }, () => new Float32Array(info.frames));
	const work = [/* @__PURE__ */ new Float64Array(65536), /* @__PURE__ */ new Float64Array(65536)];
	const r = new Bits(b, start);
	let written = 0;
	while (written < info.frames && r.pos + 2 <= b.length) {
		if (r.read(14) !== 16382) throw new Error("FLAC: lost frame sync");
		r.read(2);
		const sizeCode = r.read(4);
		const rateCode = r.read(4);
		const assignment = r.read(4);
		const sizeBitsCode = r.read(3);
		r.read(1);
		const first = r.read(8);
		let extra = 0;
		for (let mask = 128; first & mask && mask > 1; mask >>= 1) extra++;
		for (let i = 1; i < extra; i++) r.read(8);
		let n = BLOCK_SIZES[sizeCode];
		if (n === -1) n = r.read(8) + 1;
		else if (n === -2) n = r.read(16) + 1;
		if (rateCode === 12) r.read(8);
		else if (rateCode === 13 || rateCode === 14) r.read(16);
		r.read(8);
		const bits = SIZES[sizeBitsCode] || info.bitsPerSample;
		const channels = assignment < 8 ? assignment + 1 : 2;
		if (channels !== info.channels) throw new Error("FLAC: channel count changed");
		for (let c = 0; c < channels; c++) subframe(r, bits + (assignment === 8 && c === 1 || assignment === 9 && c === 0 || assignment === 10 && c === 1 ? 1 : 0), n, work[c]);
		const [a, s] = work;
		const count = Math.min(n, info.frames - written);
		for (let i = 0; i < count; i++) {
			let left = a[i], right = channels > 1 ? s[i] : 0;
			if (assignment === 8) right = left - right;
			else if (assignment === 9) left = left + right;
			else if (assignment === 10) {
				const mid = left * 2 + (right % 2 !== 0 ? 1 : 0);
				left = (mid + right) / 2;
				right = (mid - s[i]) / 2;
			}
			out[0][written + i] = left * scale;
			if (channels > 1) out[1][written + i] = right * scale;
		}
		written += count;
		r.align();
		r.read(16);
	}
	if (written < info.frames) throw new Error("FLAC: stream ends early");
	return {
		sampleRate: info.sampleRate,
		data: out[0],
		...out[1] ? { right: out[1] } : {}
	};
}
// src/backends/assets.ts
let decodeContext;
/** A Decoder for browsers: compressed formats through Web Audio's decodeAudioData. */
const decodeWithWebAudio = async (bytes) => {
	decodeContext ??= new OfflineAudioContext(2, 1, 48e3);
	const buffer = await decodeContext.decodeAudioData(bytes);
	return {
		sampleRate: buffer.sampleRate,
		data: buffer.getChannelData(0),
		...buffer.numberOfChannels > 1 ? { right: buffer.getChannelData(1) } : {}
	};
};
/** Engine limits (matched by native/src/v2/score.rs). */
const MAX_ASSET_FRAMES = 144e4;
const SAMPLE_BUDGET = 1728e4;
/** A key that changes whenever the file behind an asset id changes. */
function sourceKey(source) {
	return [
		source.url ?? "",
		source.zone ?? "",
		(source.manifests ?? []).join(" "),
		source.name ?? "",
		source.n ?? ""
	].join("|");
}
var AssetLoader = class {
	base;
	decode;
	fetcher;
	maxBytes;
	options;
	/** Decoded samples by source key: one fetch and decode per file and session. */
	samples = /* @__PURE__ */ new Map();
	/** Raw files by URL (a WebAudioFont file holds the zones of many assets). */
	files = /* @__PURE__ */ new Map();
	manifests = /* @__PURE__ */ new Map();
	/** Decoded samples that have arrived, by source key. */
	ready = /* @__PURE__ */ new Map();
	/** Why a sample's last attempt failed, by source key, until it is tried again. */
	errors = /* @__PURE__ */ new Map();
	bytes = 0;
	constructor(options = {}) {
		this.options = options;
		this.base = options.base ?? "/";
		this.decode = options.decode;
		this.fetcher = options.fetch ?? ((url, init) => globalThis.fetch(url, init));
		this.maxBytes = options.maxBytes ?? 67108864;
	}
	/** Loads the given assets (default: all of `sources`). Never rejects. */
	async load(sources, ids = Object.keys(sources), onProgress) {
		const list = [...new Set(ids)].filter((id) => sources[id]);
		const samples = {};
		const failed = {};
		const remote = list.filter((id) => !sources[id].bundled).length;
		let done = 0;
		const report = () => onProgress?.({
			done,
			total: list.length,
			bytes: this.bytes,
			remote
		});
		report();
		let next = 0;
		const worker = async () => {
			while (next < list.length) {
				const id = list[next++];
				try {
					samples[id] = await this.sample(sources[id], id);
				} catch (error) {
					failed[id] = error instanceof Error ? error.message : String(error);
				}
				done++;
				report();
			}
		};
		await Promise.all(Array.from({ length: Math.min(6, list.length) }, worker));
		return {
			samples,
			failed
		};
	}
	/**
	* The given assets that have already arrived, and those that failed, without waiting for
	* the others (which `prepareScore` then reports as "not loaded").
	*/
	available(sources, ids = Object.keys(sources)) {
		const samples = {};
		const failed = {};
		for (const id of ids) {
			if (!sources[id]) continue;
			const key = sourceKey(sources[id]);
			const data = this.ready.get(key);
			if (data) samples[id] = data;
			else if (this.errors.has(key)) failed[id] = this.errors.get(key);
		}
		return {
			samples,
			failed
		};
	}
	/** One asset's PCM, cached by its source. `id` is the score's asset id, when known. */
	sample(source, id) {
		const key = sourceKey(source);
		let hit = this.samples.get(key);
		if (!hit) {
			hit = this.fetchSample(source, isUnverifiedSource(source, id));
			this.samples.set(key, hit);
			this.errors.delete(key);
			hit.then((data) => this.ready.set(key, data), (error) => this.errors.set(key, error instanceof Error ? error.message : String(error)));
			hit.catch(() => this.samples.delete(key));
		}
		return hit;
	}
	/** `unverified`: audio without a verified licence, never stored (see `file`). */
	async fetchSample(source, unverified) {
		if (this.options.bundledOnly && !source.bundled) throw new Error("not bundled (on-demand samples load in the browser)");
		if (source.manifests) return this.fromManifests(source, unverified);
		if (!source.url) throw new Error("no usable URL (use http(s) URLs in samples())");
		if (source.format === "webaudiofont") {
			const zone = webAudioFontZones(new TextDecoder().decode(await this.file(source, source.url, unverified)))[source.zone ?? 0];
			if (!zone) throw new Error(`soundfont zone ${source.zone} missing`);
			return this.decodeBytes(base64Bytes(zone));
		}
		return this.decodeBytes(await this.file(source, source.url, unverified));
	}
	/** `samples('github:…')` and sample-map URLs: find the name in their sample map. */
	async fromManifests(source, unverified) {
		const name = source.name ?? "";
		const failed = [];
		for (const url of source.manifests ?? []) {
			let manifest;
			try {
				manifest = await this.manifest(url);
			} catch (error) {
				const why = error instanceof Error ? error.message : String(error);
				failed.push(why.includes(shortUrl(url)) ? why : `${shortUrl(url)}: ${why}`);
				continue;
			}
			const file = manifestFile(manifest, name, source.n ?? 0);
			if (file) return this.decodeBytes(await this.file({
				...source,
				bundled: false
			}, file, unverified));
		}
		throw new Error(`"${name}" is in none of the loaded sample maps${failed.length ? `; not loaded: ${failed.join("; ")}` : ""}`);
	}
	manifest(url) {
		let hit = this.manifests.get(url);
		if (!hit) {
			hit = (async () => {
				const bytes = await this.download(url);
				const json = JSON.parse(new TextDecoder().decode(bytes));
				if (!json || typeof json !== "object" || Array.isArray(json)) throw new Error("not a sample map");
				return {
					base: typeof json._base === "string" ? json._base : url.slice(0, url.lastIndexOf("/") + 1),
					sounds: json
				};
			})();
			this.manifests.set(url, hit);
			hit.catch(() => this.manifests.delete(url));
		}
		return hit;
	}
	file(source, url, unverified) {
		let full = url;
		if (source.bundled) {
			full = this.options.audio ? this.options.audio.replace(/\/?$/, "/") + url.replace(/^audio\//, "") : this.base + url;
			if (source.hash) full += `?v=${source.hash}`;
		}
		let hit = this.files.get(full);
		if (!hit) {
			const unknown = unverified || isUnverifiedSource({ url: full });
			const lasting = (source.bundled && !!source.hash || /\/[0-9a-f]{40}\//.test(full)) && !unknown;
			hit = source.bundled && this.options.readBundled ? this.options.readBundled(url) : lasting && this.options.cache ? this.stored(full, this.options.cache) : this.download(full, unknown);
			if (source.format === "webaudiofont") {
				this.files.set(full, hit);
				hit.catch(() => this.files.delete(full));
			}
		}
		return hit;
	}
	/** Cache first: the stored copy of `url`, else the network's, which is then stored. */
	async stored(url, name) {
		const store = await globalThis.caches?.open(name).catch(() => void 0);
		const hit = await store?.match(url).catch(() => void 0);
		if (hit?.ok) return hit.arrayBuffer();
		const bytes = await this.download(url);
		store?.put(url, new Response(bytes.slice(0))).catch(() => {});
		return bytes;
	}
	async download(url, noStore = false) {
		let response;
		try {
			response = await this.fetcher(url, {
				credentials: "omit",
				referrerPolicy: "no-referrer",
				...noStore ? { cache: "no-store" } : {}
			});
		} catch {
			throw new Error(`could not reach ${shortUrl(url)}`);
		}
		if (!response.ok) throw new Error(`${shortUrl(url)} answered ${response.status}`);
		if (Number(response.headers.get("content-length") ?? 0) > this.maxBytes) throw new Error(`${shortUrl(url)} is too large`);
		const reader = response.body?.getReader();
		if (!reader) {
			const buffer = await response.arrayBuffer();
			this.bytes += buffer.byteLength;
			return buffer;
		}
		const chunks = [];
		let size = 0;
		for (;;) {
			const { done, value } = await reader.read();
			if (done) break;
			size += value.byteLength;
			this.bytes += value.byteLength;
			if (size > this.maxBytes) {
				reader.cancel();
				throw new Error(`${shortUrl(url)} is too large`);
			}
			chunks.push(value);
		}
		const out = new Uint8Array(size);
		let at = 0;
		for (const chunk of chunks) {
			out.set(chunk, at);
			at += chunk.byteLength;
		}
		return out.buffer;
	}
	async decodeBytes(bytes) {
		const head = new Uint8Array(bytes, 0, Math.min(12, bytes.byteLength));
		const riff = String.fromCharCode(...head.slice(0, 4)) === "RIFF" && String.fromCharCode(...head.slice(8, 12)) === "WAVE";
		if (isFlac(bytes)) return decodeFlac(bytes);
		const aiff = isAiff(bytes);
		if (riff || aiff) try {
			return riff ? decodeWav(bytes) : decodeAiff(bytes);
		} catch (error) {
			if (!this.decode) throw error;
		}
		if (!this.decode) throw new Error("compressed audio needs a browser");
		return this.decode(bytes);
	}
};
const shortUrl = (url) => {
	const clean = url.replace(/^https?:\/\//, "");
	return clean.length > 60 ? `…${clean.slice(-57)}` : clean;
};
/** A file of a sample map: a list (variant `n`), a single file, or a note map. */
function manifestFile(manifest, name, n) {
	if (name.startsWith("_")) return void 0;
	const entry = manifest.sounds[name];
	let file;
	if (typeof entry === "string") file = entry;
	else if (Array.isArray(entry) && entry.length) file = entry[(Math.round(n) % entry.length + entry.length) % entry.length];
	else if (entry && typeof entry === "object") file = Object.values(entry).flat()[0];
	if (typeof file !== "string" || !file) return void 0;
	if (/^https?:\/\//i.test(file)) return file;
	return manifest.base + file.replace(/^\.?\//, "");
}
/** The base64 audio of each zone of a WebAudioFont file, in zone order. */
function webAudioFontZones(text) {
	const zones = [];
	const pattern = /\bfile\s*:\s*(['"])([A-Za-z0-9+/=\s]*)\1/g;
	for (let m = pattern.exec(text); m; m = pattern.exec(text)) zones.push(m[2].replace(/\s+/g, ""));
	return zones;
}
function base64Bytes(text) {
	const binary = atob(text);
	const bytes = new Uint8Array(binary.length);
	for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
	return bytes.buffer;
}
/**
* RIFF WAVE decoder: integer PCM (8, 16, 24, 32 bit) and 32/64-bit float, including the
* extensible header. Channels beyond the second are dropped.
*/
function decodeWav(data) {
	const view = new DataView(data);
	const text = (start, len) => String.fromCharCode(...new Uint8Array(data, start, len));
	if (view.byteLength < 12 || text(0, 4) !== "RIFF" || text(8, 4) !== "WAVE") throw new Error("Invalid WAV file.");
	let channels = 0, sr = 0, bits = 0, format = 0, start = 0, length = 0;
	for (let at = 12; at + 8 <= view.byteLength;) {
		const size = view.getUint32(at + 4, true), kind = text(at, 4);
		if (kind === "fmt " && size >= 16) {
			format = view.getUint16(at + 8, true);
			channels = view.getUint16(at + 10, true);
			sr = view.getUint32(at + 12, true);
			bits = view.getUint16(at + 22, true);
			if (format === 65534 && size >= 26) format = view.getUint16(at + 32, true);
		}
		if (kind === "data") {
			start = at + 8;
			length = Math.min(size || Infinity, view.byteLength - start);
			break;
		}
		at += 8 + size + size % 2;
	}
	const bytesPer = bits / 8;
	if (!(format === 1 && [
		8,
		16,
		24,
		32
	].includes(bits) || format === 3 && (bits === 32 || bits === 64)) || channels < 1 || !sr || !start) throw new Error("Unsupported WAV layout.");
	const frames = Math.floor(length / (bytesPer * channels));
	if (frames < 1) throw new Error("Empty WAV file.");
	const read = (offset) => {
		if (format === 3) return bits === 32 ? view.getFloat32(offset, true) : view.getFloat64(offset, true);
		switch (bits) {
			case 8: return (view.getUint8(offset) - 128) / 128;
			case 16: return view.getInt16(offset, true) / 32768;
			case 24: return (view.getUint8(offset) | view.getUint8(offset + 1) << 8 | view.getInt8(offset + 2) << 16) / 8388608;
			default: return view.getInt32(offset, true) / 2147483648;
		}
	};
	const left = new Float32Array(frames);
	const right = channels >= 2 ? new Float32Array(frames) : void 0;
	const stride = bytesPer * channels;
	for (let i = 0; i < frames; i++) {
		const at = start + i * stride;
		left[i] = read(at);
		if (right) right[i] = read(at + bytesPer);
	}
	return {
		sampleRate: sr,
		data: left,
		...right ? { right } : {}
	};
}
function isAiff(data) {
	if (data.byteLength < 12) return false;
	const text = String.fromCharCode(...new Uint8Array(data, 0, 12));
	return text.startsWith("FORM") && /^AIF[FC]$/.test(text.slice(8));
}
/**
* AIFF and AIFF-C decoder: big-endian integer PCM (8, 16, 24, 32 bit), little-endian 16-bit
* (`sowt`) and 32/64-bit float. Channels beyond the second are dropped.
*/
function decodeAiff(data) {
	const view = new DataView(data);
	const text = (start, len) => String.fromCharCode(...new Uint8Array(data, start, len));
	if (!isAiff(data)) throw new Error("Invalid AIFF file.");
	let channels = 0, frames = 0, bits = 0, sr = 0, codec = "NONE", start = 0;
	for (let at = 12; at + 8 <= view.byteLength;) {
		const size = view.getUint32(at + 4), kind = text(at, 4);
		if (kind === "COMM" && size >= 18) {
			channels = view.getUint16(at + 8);
			frames = view.getUint32(at + 10);
			bits = view.getUint16(at + 14);
			const exponent = view.getUint16(at + 16) & 32767;
			const mantissa = view.getUint32(at + 18) * 2 ** 32 + view.getUint32(at + 22);
			sr = Math.round(mantissa * 2 ** (exponent - 16383 - 63));
			if (text(8, 4) === "AIFC" && size >= 22) codec = text(at + 26, 4);
		}
		if (kind === "SSND") start = at + 16 + view.getUint32(at + 8);
		at += 8 + size + size % 2;
	}
	const float = /^fl(32|64)$/i.test(codec);
	if (float) bits = codec.endsWith("32") ? 32 : 64;
	const little = codec === "sowt";
	if (!(codec === "NONE" && [
		8,
		16,
		24,
		32
	].includes(bits) || little && bits === 16 || float) || channels < 1 || !sr || !start) throw new Error("Unsupported AIFF layout.");
	const bytesPer = bits / 8;
	const stride = bytesPer * channels;
	frames = Math.min(frames, Math.floor((view.byteLength - start) / stride));
	if (frames < 1) throw new Error("Empty AIFF file.");
	const read = (offset) => {
		if (float) return bits === 32 ? view.getFloat32(offset) : view.getFloat64(offset);
		switch (bits) {
			case 8: return view.getInt8(offset) / 128;
			case 16: return view.getInt16(offset, little) / 32768;
			case 24: return (view.getInt8(offset) << 16 | view.getUint8(offset + 1) << 8 | view.getUint8(offset + 2)) / 8388608;
			default: return view.getInt32(offset) / 2147483648;
		}
	};
	const left = new Float32Array(frames);
	const right = channels >= 2 ? new Float32Array(frames) : void 0;
	for (let i = 0; i < frames; i++) {
		const at = start + i * stride;
		left[i] = read(at);
		if (right) right[i] = read(at + bytesPer);
	}
	return {
		sampleRate: sr,
		data: left,
		...right ? { right } : {}
	};
}
/**
* Writes the loaded samples' metadata into a copy of the score, applies the deferred
* `unit("c")` speeds and loop points, and drops events (and impulse responses) whose
* sample failed to load or does not fit the engine's limits.
*/
function prepareScore(compiled, loaded) {
	const source = compiled.score;
	const assets = { ...source.assets ?? {} };
	const failed = { ...loaded.failed };
	const samples = {};
	let budget = SAMPLE_BUDGET;
	for (const [id, asset] of Object.entries(assets)) {
		let pcm = loaded.samples[id];
		if (!pcm) {
			failed[id] ??= "not loaded";
			continue;
		}
		if (pcm.sampleRate < 8e3 || pcm.sampleRate > 192e3) {
			failed[id] = `unsupported sample rate ${pcm.sampleRate}`;
			continue;
		}
		if (pcm.data.length > 144e4) pcm = {
			sampleRate: pcm.sampleRate,
			data: pcm.data.subarray(0, MAX_ASSET_FRAMES),
			...pcm.right ? { right: pcm.right.subarray(0, MAX_ASSET_FRAMES) } : {}
		};
		const values = pcm.data.length * (pcm.right ? 2 : 1);
		if (pcm.data.length < 2 || values > budget) {
			failed[id] = pcm.data.length < 2 ? "empty" : "too much sample data in one score";
			continue;
		}
		budget -= values;
		samples[id] = pcm;
		assets[id] = {
			...asset,
			sampleRate: pcm.sampleRate,
			frames: pcm.data.length,
			channels: pcm.right ? 2 : 1
		};
	}
	for (const id of Object.keys(failed)) delete assets[id];
	const events = source.events.slice();
	for (const d of compiled.deferred ?? []) {
		const event = events[d.event];
		const pcm = samples[d.asset];
		if (!event || !pcm) continue;
		const seconds = pcm.data.length / pcm.sampleRate;
		const copy = {
			...event,
			p: { ...event.p }
		};
		if (d.speed !== void 0) copy.p.speed = d.speed * seconds;
		if (d.loop && "sample" in copy.src) copy.src = {
			...copy.src,
			loop: [d.loop[0] * seconds, d.loop[1] * seconds]
		};
		events[d.event] = copy;
	}
	for (let i = 0; i < events.length; i++) {
		const e = events[i];
		if (!("sample" in e.src) || !e.src.loop) continue;
		const pcm = samples[e.src.sample];
		if (!pcm) continue;
		const length = pcm.data.length / pcm.sampleRate;
		const [a, b] = e.src.loop;
		if (a >= 0 && b > a && b <= length) continue;
		const end = Math.min(b, length);
		const start = Math.max(0, Math.min(a, end - .01));
		const { loop: _loop, ...src } = e.src;
		events[i] = {
			...e,
			src: end - start >= .005 ? {
				...src,
				loop: [start, end]
			} : src
		};
	}
	const usable = (e) => "wave" in e.src || ("sample" in e.src ? Object.hasOwn(assets, e.src.sample) : Object.hasOwn(assets, e.src.wavetable));
	const buses = source.buses.map((bus) => {
		const keep = (ir) => ir === void 0 || Object.hasOwn(assets, ir);
		if (keep(bus.ir) && (bus.changes ?? []).every((c) => keep(c.ir))) return bus;
		const copy = { ...bus };
		if (!keep(copy.ir)) delete copy.ir;
		if (copy.changes) copy.changes = copy.changes.map((c) => {
			if (keep(c.ir)) return c;
			const { ir: _ir, ...rest } = c;
			return rest;
		}).filter((c) => Object.keys(c).length > 1);
		return copy;
	});
	const missing = Object.keys(failed).map((id) => source.assets?.[id]?.name ?? id);
	return {
		score: {
			...source,
			assets,
			buses,
			events: events.filter(usable)
		},
		samples,
		failed,
		missing
	};
}
// src/backends/timing.ts
/** Longest look-back before a jump (seconds). */
const TAIL_LOOKBACK = 3;
/**
* Seconds a score's echoes and reverb stay audible, up to `cap`: how far before a jump the
* tail worker starts, and how long a replaced engine rings on. 0 without either.
*/
function ringTime(score, cap = TAIL_LOOKBACK) {
	const reverb = /* @__PURE__ */ new Set(), delay = /* @__PURE__ */ new Set();
	for (const e of score.events) {
		const bus = e.bus ?? 0;
		if (typeof e.p?.room === "number" && e.p.room > 0) reverb.add(bus);
		if (typeof e.p?.delay === "number" && e.p.delay > 0) delay.add(bus);
	}
	let seconds = 0;
	score.buses.forEach((bus, i) => {
		for (const state of [bus, ...bus.changes ?? []]) {
			if (reverb.has(i)) seconds = Math.max(seconds, bus.roomtype === "algorithmic" ? state.roomsize ?? 2 : Math.max(1.25 * (state.roomsize ?? bus.roomsize ?? 1.8), (state.roomfade ?? bus.roomfade ?? .1) + .05));
			if (delay.has(i)) {
				const time = state.delaytime ?? bus.delaytime ?? .25;
				const feedback = state.delayfeedback ?? bus.delayfeedback ?? .5;
				seconds = Math.max(seconds, time * (1 + Math.log(.01) / Math.log(Math.min(.95, Math.max(.01, feedback)))));
			}
		}
	});
	return Math.min(cap, seconds);
}
// src/score/lanes.ts
/**
* The level each track plays at: what its first event plays at (`.gain()` and `.postgain()`
* are event controls; the compiler leaves out the defaults 0.8 and 1), times the track's own
* gain. The timeline's gain sliders show and edit this level.
*/
function laneLevels(score) {
	return score.tracks.map((t, i) => {
		const first = score.events.find((e) => e.track === i);
		const gain = typeof first?.p?.gain === "number" ? first.p.gain : .8;
		const post = typeof first?.p?.postgain === "number" ? first.p.postgain : 1;
		return {
			name: t.name,
			level: gain * post * (t.gain ?? 1)
		};
	});
}
// src/backends/wasm.ts
const TAIL_SECONDS = 4;
/**
* Where the engine's files (`engine/worklet.js`, `engine/music-engine.wasm`) are served:
* the app's base URL in the editor (Vite), the site root elsewhere.
*/
const DEFAULT_BASE = import.meta.env?.BASE_URL ?? "/";
const compiled = /* @__PURE__ */ new Map();
/** The compiled engine, fetched once per base URL. */
function wasmModule(base = DEFAULT_BASE) {
	let module = compiled.get(base);
	if (!module) {
		module = fetch(`${base}engine/music-engine.wasm`).then(async (response) => {
			if (!response.ok) throw new Error(`The Rust engine is missing at ${base}engine/music-engine.wasm.`);
			return WebAssembly.compile(await response.arrayBuffer());
		}).catch((error) => {
			compiled.delete(base);
			throw error;
		});
		compiled.set(base, module);
	}
	return module;
}
const canceled = () => new DOMException("Live update canceled.", "AbortError");
var WasmPlayer = class {
	backend = "Rust / WASM";
	context;
	node;
	analyser;
	current = 0;
	pass = 0;
	finished = false;
	intensity = .7;
	muted = /* @__PURE__ */ new Set();
	cancelLoad;
	active = 0;
	versions = 0;
	start = 0;
	held = false;
	/** Seeks sent to the worklet; positions it reported before the latest one are stale. */
	epoch = 0;
	seeks = /* @__PURE__ */ new Map();
	/** Scores by version, for the tail worker. */
	scores = /* @__PURE__ */ new Map();
	tails;
	/** Samples the tail worker holds. */
	tailSent = /* @__PURE__ */ new Map();
	/** Settled once the tail of the latest jump has started to arrive, or there is none. */
	tailArrived;
	/** Samples held by the worklet's engines; live reloads omit them. */
	sent = /* @__PURE__ */ new Map();
	updates = /* @__PURE__ */ new Map();
	base;
	output;
	/**
	* `base` is where `engine/` is served (default: the app's base URL); `output` is the node
	* the music plays into (default: the context's speakers).
	*/
	constructor(context, options = {}) {
		this.context = context;
		this.base = options.base ?? DEFAULT_BASE;
		this.output = options.output;
	}
	async load(playable) {
		this.releaseNode();
		const context = this.context ?? new AudioContext({ latencyHint: "interactive" });
		this.context = context;
		await context.audioWorklet.addModule(`${this.base}engine/worklet.js`);
		const module = await wasmModule(this.base);
		if (this.context !== context) return;
		const node = new AudioWorkletNode(context, "music-engine", {
			numberOfInputs: 0,
			numberOfOutputs: 1,
			outputChannelCount: [2]
		});
		this.node = node;
		this.analyser = context.createAnalyser();
		this.analyser.fftSize = 2048;
		this.analyser.smoothingTimeConstant = .75;
		node.connect(this.analyser);
		this.analyser.connect(this.output ?? context.destination);
		this.current = 0;
		this.pass = 0;
		this.finished = false;
		const ready = new Promise((resolve, reject) => {
			const timeout = setTimeout(() => reject(/* @__PURE__ */ new Error("Audio engine initialization timed out.")), 2e4);
			this.cancelLoad = () => {
				clearTimeout(timeout);
				reject(new DOMException("Playback canceled.", "AbortError"));
			};
			node.port.onmessage = ({ data }) => {
				if (data.type === "ready") {
					clearTimeout(timeout);
					resolve();
				}
				if (data.type === "error") {
					clearTimeout(timeout);
					reject(new Error(data.message));
				}
				if ((data.type === "position" || data.type === "paused") && data.epoch === this.epoch) {
					this.current = data.position;
					this.pass = data.loop ?? 0;
				}
				if (data.type === "ended") this.finished = true;
				if (data.type === "sought") {
					if (data.epoch === this.epoch) {
						this.active = Math.max(this.active, data.version);
						this.current = this.start = data.position;
						this.pass = data.loop ?? 0;
						this.requestTail(data.epoch, data.version, data.timeline);
					}
					for (const [epoch, done] of this.seeks) if (epoch <= data.epoch) {
						this.seeks.delete(epoch);
						done();
					}
				}
				if (data.type === "scheduled") {
					this.updates.get(data.version)?.resolve(data);
					this.updates.delete(data.version);
				}
				if (data.type === "live-error") {
					this.updates.get(data.version)?.reject(new Error(data.message));
					this.updates.delete(data.version);
				}
				if (data.type === "swapped" && data.version > this.active) {
					this.active = data.version;
					this.current = this.start = data.position;
					this.pass = data.loop ?? this.pass;
					this.held = false;
				}
			};
		});
		const bytes = new TextEncoder().encode(JSON.stringify(playable.score));
		node.port.postMessage({
			type: "load",
			module,
			program: bytes.buffer,
			samples: playable.samples,
			...this.timing(playable.score)
		}, [bytes.buffer]);
		await ready;
		this.scores.set(0, playable);
		for (const [id, pcm] of Object.entries(playable.samples)) this.sent.set(id, pcm);
		this.cancelLoad = void 0;
		this.setControl("intensity", this.intensity);
		if (this.muted.size) this.setMutedTracks(this.muted);
	}
	/** Start the loaded score at `from` seconds within its loop. */
	async play(from = 0) {
		if (!this.context || !this.node) throw new Error("Load a composition first.");
		await this.context.resume();
		if (from > 0) {
			const sought = this.seek(from);
			const tail = new Promise((resolve) => this.tailArrived = resolve);
			await sought;
			await Promise.race([tail, new Promise((resolve) => setTimeout(resolve, 1500))]);
		}
		this.node?.port.postMessage({ type: "play" });
	}
	/** Ask the tail worker for what rings at `timeline` seconds of the given version. */
	async requestTail(epoch, version, timeline) {
		const playable = this.scores.get(version), context = this.context;
		for (const key of this.scores.keys()) if (key < this.active) this.scores.delete(key);
		let requested = false;
		try {
			const lookback = playable ? ringTime(playable.score) : 0;
			if (!playable || !context || timeline < .02 || !lookback) throw new Error("No tail");
			const module = await wasmModule(this.base);
			const node = this.node;
			if (epoch !== this.epoch || !node || context !== this.context) throw new Error("Superseded");
			if (!this.tails) {
				this.tails = new Worker(new URL("./tail.worker.js", import.meta.url), { type: "module" });
				this.tails.onmessage = ({ data }) => {
					if (data.type === "error") this.tailSent.clear();
					else if (data.id === this.epoch) this.node?.port.postMessage({
						type: "tail",
						epoch: data.id,
						offset: data.offset,
						data: data.data
					}, [data.data.buffer]);
					if (data.id === this.epoch) this.tailArrived?.();
				};
			}
			const samples = {};
			for (const [id, pcm] of Object.entries(playable.samples)) if (this.tailSent.get(id) !== pcm) samples[id] = pcm;
			const bytes = new TextEncoder().encode(JSON.stringify(playable.score));
			const muted = playable.score.tracks.flatMap((t, i) => this.muted.has(t.name) ? [i] : []);
			const request = {
				id: epoch,
				module,
				program: bytes.buffer,
				samples,
				sampleRate: context.sampleRate,
				intensity: this.intensity,
				position: timeline,
				lookback,
				length: Math.min(TAIL_SECONDS, lookback + 1),
				...muted.length ? { muted } : {}
			};
			this.tails.postMessage(request, [bytes.buffer]);
			for (const [id, pcm] of Object.entries(samples)) this.tailSent.set(id, pcm);
			requested = true;
		} catch {}
		if (!requested && epoch === this.epoch) this.tailArrived?.();
	}
	async pause() {
		this.node?.port.postMessage({ type: "pause" });
	}
	async resume() {
		if (!this.context || !this.node) throw new Error("Load a composition first.");
		await this.context.resume();
		this.node?.port.postMessage({ type: "play" });
	}
	/**
	* Jump to `position` seconds within the loop while playing or paused. What sounded before
	* fades out, and notes already held there (also those ringing across the wrap) are picked
	* up partway through. A queued replacement takes over at once.
	*/
	seek(position) {
		const node = this.node;
		if (!node) return Promise.reject(/* @__PURE__ */ new Error("Load a composition first."));
		const epoch = ++this.epoch;
		this.current = this.start = Math.max(0, position);
		this.held = true;
		const done = new Promise((resolve) => this.seeks.set(epoch, resolve));
		node.port.postMessage({
			type: "seek",
			epoch,
			position: this.current
		});
		return done;
	}
	/**
	* Replace the playing score at the next bar line without restarting: notes already
	* sounding and effect tails finish on the old score, events from the boundary on come from
	* the new one. A newer call supersedes a replacement that has not taken over yet.
	*/
	async update(playable) {
		const node = this.node;
		if (!node) throw new Error("Load a composition first.");
		const version = ++this.versions;
		const samples = {};
		for (const [id, pcm] of Object.entries(playable.samples)) if (this.sent.get(id) !== pcm) samples[id] = pcm;
		if (node !== this.node || version !== this.versions) throw canceled();
		const bytes = new TextEncoder().encode(JSON.stringify(playable.score));
		const reply = new Promise((resolve, reject) => this.updates.set(version, {
			resolve,
			reject
		}));
		node.port.postMessage({
			type: "live",
			version,
			program: bytes.buffer,
			samples,
			...this.timing(playable.score)
		}, [bytes.buffer]);
		const update = await reply;
		this.scores.set(version, playable);
		for (const [id, pcm] of Object.entries(samples)) this.sent.set(id, pcm);
		return update;
	}
	stop() {
		this.dispose();
	}
	/**
	* Play track `name` at `level` (the lane level of laneLevels) right away, in every score
	* loaded so far, as a fader would; undefined plays it as written again. Scores loaded later
	* play as written: a fader move written into the code arrives with its new level.
	*/
	setTrackLevel(name, level) {
		this.node?.port.postMessage({
			type: "level",
			track: name,
			level
		});
	}
	/**
	* Silence every track in `names` right away (and across live swaps and seeks), leaving
	* all other tracks at their normal level. Used for per-track mute and solo.
	*/
	setMutedTracks(names) {
		this.muted = new Set(names);
		this.node?.port.postMessage({
			type: "muted",
			tracks: [...this.muted]
		});
	}
	setControl(_name, value) {
		this.intensity = Math.max(0, Math.min(1, value));
		this.node?.port.postMessage({
			type: "intensity",
			value: this.intensity
		});
	}
	/** Seconds within the loop of the sounding version. */
	position() {
		return this.current;
	}
	/** Passes through the loop completed so far (0 during the first). */
	loops() {
		return this.pass;
	}
	/** True once a one-shot score has rung out. */
	ended() {
		return this.finished;
	}
	/** Version of the score currently sounding: 0 for the loaded score, then LiveUpdate.version. */
	version() {
		return this.active;
	}
	/** Position from which the sounding version starts notes: its start, hand-over or last seek. */
	since() {
		return this.start;
	}
	/** Whether notes already held at since() sound too: after a jump, not after a hand-over. */
	pickedUp() {
		return this.held;
	}
	getAnalyser() {
		return this.analyser;
	}
	timing(score) {
		const loop = score.loop !== false;
		return {
			seconds: score.seconds + (loop ? 0 : score.tail ?? 0),
			tail: loop ? 0 : score.tail ?? 0,
			ring: Math.max(loop ? 0 : score.tail ?? 0, ringTime(score, 4) + .25),
			bar: barSeconds(score),
			lanes: laneLevels(score)
		};
	}
	releaseNode() {
		this.cancelLoad?.();
		this.cancelLoad = void 0;
		for (const pending of this.updates.values()) pending.reject(canceled());
		this.updates.clear();
		for (const done of this.seeks.values()) done();
		this.seeks.clear();
		this.tailArrived?.();
		this.tailArrived = void 0;
		this.scores.clear();
		this.start = 0;
		this.held = false;
		this.sent.clear();
		this.node?.port.postMessage({ type: "dispose" });
		this.node?.disconnect();
		this.node?.port.close();
		this.node = void 0;
		this.analyser?.disconnect();
		this.analyser = void 0;
		this.current = 0;
		this.pass = 0;
		this.active = 0;
	}
	/** Frees the engine; `closeContext` false keeps an AudioContext the caller still uses. */
	dispose(closeContext = true) {
		this.releaseNode();
		this.tails?.terminate();
		this.tails = void 0;
		this.tailSent.clear();
		if (closeContext && this.context && this.context.state !== "closed") this.context.close();
		this.context = void 0;
	}
};
/** Folder URL of the bundled samples (ends with "/"). */
const AUDIO_URL = `https://raw.githubusercontent.com/DominikScholz/walzer/162f887e0bbdf370018f1b6f6b0d810304b08800/public/audio/`;
// src/player.ts
const PACKAGE_BASE = new URL(
	/* @vite-ignore */
	"../public/",
	import.meta.url
).href;
var Player = class {
	context;
	/** Warnings from compiling the song (unknown sounds, …). */
	warnings = [];
	/** Sounds that could not be loaded; their notes are left out. */
	missing = [];
	engine;
	loader;
	ownsContext;
	progress;
	loaded = false;
	level;
	constructor(options = {}) {
		let base = String(options.base ?? PACKAGE_BASE);
		if (!base.endsWith("/")) base += "/";
		this.context = options.context ?? new AudioContext({ latencyHint: "interactive" });
		this.ownsContext = !options.context;
		this.engine = new WasmPlayer(this.context, {
			base,
			...options.output ? { output: options.output } : {}
		});
		const cache = options.cache ?? "walzer-samples";
		this.loader = new AssetLoader({
			base,
			decode: decodeWithWebAudio,
			...cache ? { cache } : {},
			audio: String(options.audio ?? "https://raw.githubusercontent.com/DominikScholz/walzer/162f887e0bbdf370018f1b6f6b0d810304b08800/public/audio/")
		});
		this.progress = options.onProgress;
		this.level = clamp(options.intensity ?? .7);
		this.engine.setControl("intensity", this.level);
	}
	/** Compiles the song if needed, loads its samples and readies the engine. */
	async load(song) {
		await this.engine.load(await this.prepare(song));
		this.loaded = true;
	}
	/** Starts (or restarts) the loaded song at `from` seconds within its loop. */
	async play(from = 0) {
		if (!this.loaded) throw new Error("Load a song first.");
		this.context.resume();
		await this.engine.play(from);
	}
	pause() {
		return this.engine.pause();
	}
	resume() {
		return this.engine.resume();
	}
	/** Jumps to `seconds` within the loop; echoes and held notes there sound at once. */
	seek(seconds) {
		return this.engine.seek(seconds);
	}
	/**
	* Replaces the song at the next bar without stopping: what sounds rings on, and the new
	* song continues from the same place in the loop.
	*/
	async update(song) {
		if (!this.loaded) throw new Error("Load a song first.");
		return this.engine.update(await this.prepare(song));
	}
	/** Sets the intensity (0 to 1); layers fade in and out smoothly, in time. */
	setIntensity(value) {
		this.level = clamp(value);
		this.engine.setControl("intensity", this.level);
	}
	get intensity() {
		return this.level;
	}
	/** Plays one track at `level` (1 as written, 0 silent); undefined restores it. */
	setTrackLevel(track, level) {
		this.engine.setTrackLevel(track, level);
	}
	/** Seconds within the loop. */
	position() {
		return this.engine.position();
	}
	/** Completed passes through the loop. */
	loops() {
		return this.engine.loops();
	}
	/** True once a song that plays once (`loop: false`) has rung out. */
	ended() {
		return this.engine.ended();
	}
	/** The analyser the music passes through, for visuals. */
	analyser() {
		return this.engine.getAnalyser();
	}
	/** Stops the music and frees the engine; also closes the context the player made. */
	dispose() {
		this.loaded = false;
		this.engine.dispose(this.ownsContext);
	}
	async prepare(song) {
		if (isScore(song)) {
			this.warnings = [];
			this.missing = [];
			return unpack(song);
		}
		let compiled;
		let warnings = [];
		if (typeof song === "string" || isProgram(song)) {
			const { program, result } = await compileWithPacks(() => {
				const program = typeof song === "string" ? evaluate(song) : song;
				const result = compileProgram(program);
				return {
					program,
					result,
					needs: result.needs,
					needsMaps: result.needsMaps
				};
			});
			compiled = result;
			warnings = result.warnings;
		} else compiled = song;
		const loaded = await this.loader.load(compiled.sources ?? {}, void 0, this.progress);
		const prepared = prepareScore(compiled, loaded);
		this.warnings = warnings;
		this.missing = prepared.missing;
		return {
			score: prepared.score,
			samples: prepared.samples
		};
	}
};
/**
* Loads a song and starts it. Call it from a click or key handler: browsers only start
* sound after the user has interacted with the page.
*/
async function play(song, options = {}) {
	const player = new Player(options);
	player.context.resume();
	try {
		await player.load(song);
		await player.play(options.from);
	} catch (error) {
		player.dispose();
		throw error;
	}
	return player;
}
const clamp = (value) => Number.isFinite(value) ? Math.max(0, Math.min(1, value)) : .7;
/** What `song()` returns: its tracks hold parts, and it has no events yet. */
function isProgram(song) {
	return typeof song === "object" && Array.isArray(song.tracks) && !("events" in song);
}
function isScore(song) {
	return typeof song === "object" && Array.isArray(song.events);
}
/** A score with its samples inline (packedScore) → the score and its PCM. */
function unpack(packed) {
	const assets = {};
	const samples = {};
	for (const [id, asset] of Object.entries(packed.assets ?? {})) {
		const { data, right, ...rest } = asset;
		assets[id] = rest;
		if (!data) throw new Error(`Sample "${id}" is not in the score: export the song with its samples (the editor's JSON export) or pass the song itself.`);
		samples[id] = {
			sampleRate: asset.sampleRate ?? 48e3,
			data: Float32Array.from(data),
			...right ? { right: Float32Array.from(right) } : {}
		};
	}
	return {
		score: {
			...packed,
			assets
		},
		samples
	};
}
export { AUDIO_URL, CompileError, EvaluationError, Notation, NotationError, Part, Player, Signal, cat, chord, compileProgram, compileWithPacks, curve, degree, euclid, evaluate, expand, loadSampleMaps, loadSamplePacks, note, perlin, play, rand, rest, samples, saw, seq, sine, song, sound, square, stack, tri, validateScore, weight };

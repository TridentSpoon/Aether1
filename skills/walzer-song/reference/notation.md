<!-- Extracted from Walzer's own language reference (docs/API.md), MIT, Dominik
Scholz, version 0.2.0 at commit 45fb9de. Kept as written upstream so that what it
says is what the compiler does. The notation and the function names are
experimental and change between versions: when the vendored engine is updated,
these files are re-extracted, not edited. -->

## Notation

Experimental and subject to change (see the note at the top).

| Syntax        | Meaning                                                                    | Example                      |
| ------------- | -------------------------------------------------------------------------- | ---------------------------- |
| `a b c`       | steps share the bar (or the group around them) evenly                      | `sound("bd sd bd sd")`       |
| `~`, `-`, `.` | a rest                                                                     | `sound("bd ~ sd ~")`         |
| `[a b]`       | a group that takes one step                                                | `sound("bd [sd sd]")`        |
| `<a b>`       | one item per bar, in turn                                                  | `note("<c3 g2>")`            |
| `[a, b]`      | at the same time                                                           | `note("[c3, e3, g3]")`       |
| `[a\|b]`      | one of them, picked at random each bar                                     | `sound("[bd\|cp] sd")`       |
| `a _ _`       | `_` holds the step before it                                               | `note("c4 _ _ e4")`          |
| `a*2`, `a/2`  | twice inside its step; stretched over two rounds                           | `sound("hh*8")`, `"[a b]/2"` |
| `a@3`         | three times as long as its neighbours                                      | `note("c4@3 e4")`            |
| `a!3`         | the same step three times                                                  | `sound("bd!3 sd")`           |
| `a?`, `a?.2`  | left out at random: half the time, or with this chance                     | `sound("hh*16?.1")`          |
| `0..3`        | the steps 0 1 2 3                                                          | `degree("0..7")`             |
| `a(3,8)`      | 3 hits spread as evenly as possible over 8 steps; `(3,8,2)` starts 2 later | `sound("rim(5,16)")`         |
| `[a b c]%8`   | 8 steps a bar taken from the group, carrying on where the last bar stopped | `degree("[0 2 4]%8")`        |
| `name:2`      | variant 2 of a sound that has several files                                | `sound("bd:2 sd:1")`         |

- Brackets nest. A string holds one sequence; write the same thing with brackets when in
  doubt (`"[a b] [c d]"`).
- The numbers of a rhythm may change by bar: `"bd(<3 5>,8)"`. So may a `*` or `/` factor
  written as a group around the step: `"<hh*4 hh*8>"`.
- Note names are a letter with optional `#` or `b` and an octave: `c4` (middle C), `f#2`,
  `eb3`. Without an octave a note is in octave 3. Numbers are MIDI numbers (`60` is `c4`).
- Random choices (`?`, `|`) are fixed by the song's `seed`: the same song always plays the
  same.
- A mistake is reported with its line and the character it is about:
  `Line 4: "]" is missing.`

Hover a string in the editor to see what each bar plays.

## Notation in code

The builders write notation from JavaScript values, so a part can be computed. Each returns
exactly the string it stands for and is accepted wherever a notation string is:

| Builder                     | Is                                      |
| --------------------------- | --------------------------------------- |
| `seq(a, b, …)`              | `"[a b …]"`: the items share the bar    |
| `cat(a, b, …)`              | `"<a b …>"`: one item per bar           |
| `stack(a, b, …)`            | `"[a, b, …]"`: the items together       |
| `weight(item, n)`           | `"a@n"`; also `.weight(n)` on a builder |
| `rest`                      | `"~"`, written without parentheses      |
| `euclid(hits, steps, turn)` | `"x ~ ~ x ~ ~ x ~"` for `euclid(3, 8)`  |

Items are numbers, strings, arrays (a sequence), `rest` or other builders. A builder has
`.fast(times)`, `.slow(times)` and `.weight(n)`:
`note(cat(...roots.map((root) => seq(root, root + 7).fast(2))))`.

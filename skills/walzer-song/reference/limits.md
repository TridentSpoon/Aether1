<!-- Extracted from Walzer's own language reference (docs/API.md), MIT, Dominik
Scholz, version 0.2.0 at commit 45fb9de. Kept as written upstream so that what it
says is what the compiler does. The notation and the function names are
experimental and change between versions: when the vendored engine is updated,
these files are re-extracted, not edited. -->

## Limits

A loop is at most 1024 bars and 2048 seconds, with up to 32 tracks, 16 buses and 100,000
notes. A score may use 16 different reverbs with at most 40 seconds of room size between
them. A notation string has at most 10,000 characters and 16 levels of brackets, and a song's
code at most 100,000 characters. The numbers after `*` and `/` lie between 1/64 and 64, `!`
and the steps of a rhythm go up to 64, `@` up to 256. Tempo is 20–999 bpm.

Mistakes stop the song with a message: a string that cannot be read, a word where a setting
takes a number (`.lpf("bright")`), a method or a `song()` option that does not exist.

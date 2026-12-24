#!/usr/bin/env bash
# The soundtrack must never reach the network, and that is a property of the scores, not of
# the player.
#
# Each mode's music is a score in frontend/soundtrack/: a list of notes with no code left in
# it. A note can be made two ways. A synthesiser note carries `"src": {"wave": ...}` and the
# engine makes the sound out of nothing. A sampled note carries `"src": {"sample": ...}` and
# the engine has to fetch a recording -- from Walzer's own repository on the internet, by
# default, because that is how the library ships. Six scores of synthesiser notes cost one
# 724 KB engine and no requests at all; one sampled drum in one of them turns the soundtrack
# into something that phones out the first time somebody picks that mode.
#
# The trap this guards against is an ordinary one: `sound("bd")` is the obvious way to write
# a kick drum in this language, it is in every example, and it is a sampled one. The synth
# preset is `kickSynth`. Nothing about the diff would look wrong.
#
# A score carries its own evidence, so this needs no network and no node: the compiler fills
# in `assets` with every recording the score needs, and leaves it `{}` when there are none.
#
# Run from anywhere; paths are resolved from this script's own location.
set -uo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dir="$root/frontend/soundtrack"
status=0

fail() {
    printf '%s\n' "$1" >&2
    status=1
}

if [ ! -d "$dir" ]; then
    fail "frontend/soundtrack/ is missing: the modes have no music to play."
    exit 1
fi

# Every mode in theme.js must have a score, and every score a readable source beside it.
modes="$(grep -oE "const MODES = \[[^]]*\]" "$root/frontend/js/theme.js" \
    | grep -oE "'[a-z]+'" | tr -d "'")"
if [ -z "$modes" ]; then
    fail "could not read the mode list out of frontend/js/theme.js."
fi
for mode in $modes; do
    [ -f "$dir/$mode.score.json" ] || fail "$mode has no score: frontend/soundtrack/$mode.score.json is missing."
    # The source is checked in beside the score on purpose: a song nobody can read and
    # change is a binary blob with a nicer extension.
    [ -f "$dir/$mode.music.js" ] || fail "$mode has a score but no source: frontend/soundtrack/$mode.music.js is missing."
done

for score in "$dir"/*.score.json; do
    [ -e "$score" ] || continue
    python3 - "$score" <<'PY' || status=1
import json, sys

path = sys.argv[1]
name = path.split("/")[-1]
try:
    score = json.load(open(path))
except Exception as error:                                   # noqa: BLE001
    print(f"{name} is not readable JSON: {error}", file=sys.stderr)
    raise SystemExit(1)

problems = []

assets = score.get("assets") or {}
if assets:
    problems.append(
        f"needs {len(assets)} recording(s) -- " + ", ".join(sorted(assets)[:4])
    )

sampled = sorted({
    event["src"]["sample"]
    for event in score.get("events", [])
    if isinstance(event.get("src"), dict) and "sample" in event["src"]
})
if sampled:
    problems.append("has sampled notes: " + ", ".join(sampled[:4]))

if not score.get("events"):
    problems.append("has no notes in it at all")

if problems:
    print(f"{name} would reach the network: " + "; ".join(problems), file=sys.stderr)
    print(
        "    Use a synthesiser or one of Walzer's synth presets instead "
        "(kickSynth, snareSynth, hatSynth, clap, keys, bell, bass, sub, lead, pluck, pad),",
        file=sys.stderr,
    )
    print("    then recompile the score. See frontend/js/soundtrack.js.", file=sys.stderr)
    raise SystemExit(1)
PY
done

# The two scripts that drive the engine must reach nothing either.
#
# The modes' scores are checked in, so the lines above can read them. A song Aurora writes is
# not: it arrives at runtime, and what holds the line there is that both scripts refuse a
# score with recordings in it and that neither can fetch one. The second half is the easy one
# to lose -- `loadSamplePacks` is exported by the vendored library and is one line away in
# every example.
engine="$root/frontend/vendor/walzer"
for script in compile.mjs render.mjs; do
    file="$engine/$script"
    if [ ! -f "$file" ]; then
        fail "frontend/vendor/walzer/$script is missing: a song cannot be $([ "$script" = render.mjs ] && echo rendered || echo compiled)."
        continue
    fi
    grep -q "assets" "$file" \
        || fail "$script does not mention a score's recordings, so it cannot be refusing them."
    # Comments in these files talk about what they do not do, so the check is for a call.
    if grep -nE "(^|[^a-zA-Z_])(fetch|loadSamplePacks|loadSampleMaps)\(" "$file" >/dev/null; then
        fail "$script fetches something. The song path reaches no network: nothing here may."
    fi
done

if [ "$status" -eq 0 ]; then
    echo "Soundtrack: every mode has a score, no score needs a recording, and neither the compiler nor the renderer can fetch one."
fi
exit "$status"

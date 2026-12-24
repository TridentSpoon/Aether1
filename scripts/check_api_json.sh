#!/usr/bin/env bash
# A refusal is not data.
#
# Every request from the page goes through `apiFetch`, which hands back the response whatever
# its status. Reading that response straight as JSON is the bug this guards against: the
# server answers a refusal with a JSON body of its own -- an unpaired device gets
# `{"error": "pairing required", "hint": ...}` -- so the object is truthy, is used as though
# it were data, and the page throws at the first field it has not got, far from the request
# that failed. Driven on a browser whose token is not accepted: 24 x 401 and two uncaught
# TypeErrors (`data.current.provider` in refreshBrainPicker, `codeTasks.find` in
# paintWorkStrip) in place of the pairing screen.
#
# `apiJson` is the one way to read a reply as JSON: it throws on anything but a 2xx, carrying
# what the server said, so a refusal lands in the same catch a network failure already did.
#
# What is still allowed, deliberately: `apiFetch` itself, for a caller that checks
# `response.ok` and wants to read the failure body -- several do, and that is the right shape
# when the failure has something to say to the operator.
#
# Comments and string literals are stripped before the check, so prose about the forbidden
# shape -- including the paragraph above apiJson explaining why it exists -- is not a failure.
set -euo pipefail

cd "$(dirname "$0")/.."

if ! command -v python3 >/dev/null 2>&1; then
  echo "check_api_json: no python3, skipping."
  exit 0
fi

status=0

report=$(python3 -I - <<'PY'
import pathlib
import re
import sys

ROOT = pathlib.Path("frontend")
# The shape: a response from apiFetch read as JSON with nothing having looked at its status.
# Written across several lines as often as not, so the file is matched whole.
SHAPE = re.compile(r"apiFetch\([^;]*?\)\s*\)?\s*\.json\(\)", re.S)


def strip(source: str) -> str:
    """Code only: comments and string bodies become blanks of the same length.

    Blanks rather than deletions so that a line number counted afterwards is still the
    line number in the file.
    """
    out = []
    i, n = 0, len(source)
    while i < n:
        two = source[i:i + 2]
        if two == "//":
            end = source.find("\n", i)
            end = n if end < 0 else end
            out.append(" " * (end - i))
            i = end
        elif two == "/*":
            end = source.find("*/", i + 2)
            end = n if end < 0 else end + 2
            out.append(re.sub(r"[^\n]", " ", source[i:end]))
            i = end
        elif source[i] in "\"'`":
            quote = source[i]
            j = i + 1
            while j < n and source[j] != quote:
                j += 2 if source[j] == "\\" else 1
            j = min(j + 1, n)
            out.append(re.sub(r"[^\n]", " ", source[i:j]))
            i = j
        else:
            out.append(source[i])
            i += 1
    return "".join(out)


bad = False
for path in sorted(ROOT.rglob("*.js")):
    if "vendor" in path.parts:
        continue
    source = path.read_text(encoding="utf8", errors="replace")
    code = strip(source)
    for found in SHAPE.finditer(code):
        line = code.count("\n", 0, found.start()) + 1
        print(f"FAIL: {path}:{line} reads an apiFetch response as JSON without checking its status.")
        print("      Use apiJson(path, options), which throws on a refusal.")
        bad = True

if not pathlib.Path("frontend/js/app.js").read_text(encoding="utf8").count("async function apiJson"):
    print("FAIL: frontend/js/app.js no longer defines apiJson, which is the checked way to read a reply.")
    bad = True

sys.exit(1 if bad else 0)
PY
) || status=1

if [ -n "$report" ]; then
    printf '%s\n' "$report"
fi

if [ "$status" -eq 0 ]; then
    echo "OK: every JSON reply from the backend is read through apiJson."
fi

exit "$status"

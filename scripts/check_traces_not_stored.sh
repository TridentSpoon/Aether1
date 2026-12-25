#!/usr/bin/env bash
# An answer is shown with its trace lines and stored without them.
#
# A trace line is the machine explaining itself beside an answer: `⚙ read_file src/main.rs`,
# `⚙ nothing in this answer was looked up or cited ...`. It belongs on screen, next to the
# answer it explains. It must never be stored, because the stored answer is what the model is
# handed next turn as its own previous words -- and a model shown an envelope it did not write
# imitates it. `protocol::without_trace_lines` exists for exactly that and says so in its own
# doc comment: "On a small local model this starts on the second question of a session and
# never stops."
#
# It has now been got wrong once per storing path. The companion's Chat path has stripped
# since it was written. The AETHER CODE panel stored the shown text verbatim until #395, and
# the operator's log showed the audit's verdict chip two and three times under one answer,
# growing by one each question; driven against a stub model, the third request's history held
# two of them. The project journal (`code_vault`) was fixed separately, which is the tell:
# three paths, three separate discoveries, no guard.
#
# So the rule, stated once: whatever stores a model's answer passes it through
# `without_trace_lines` first. `sources::for_storage` is the funnel every one of them goes
# through, so this guard checks that each of its calls has the strip inside it.
#
# Textual on purpose. It asks what the compiler cannot: not "does this compile" but "did
# whoever added the next storing path remember".

set -uo pipefail

SRC="src-tauri/src"
STRIP="without_trace_lines"

status=0

if [ ! -d "$SRC" ]; then
  echo "check_traces_not_stored: $SRC not found" >&2
  exit 1
fi

# Where the strip itself lives. A rename that left this guard checking a name nothing uses
# would be a guard that passes because it is looking at nothing.
if ! grep -rq "pub fn $STRIP" "$SRC"; then
  echo "check_traces_not_stored: no \`pub fn $STRIP\` in $SRC" >&2
  echo "  It was renamed or removed. Point this guard at its replacement." >&2
  exit 1
fi

# Every call to the storage funnel, as a file:line list. `rg`-free on purpose: the runner has
# grep.
calls=$(grep -rn "sources::for_storage(" "$SRC" --include='*.rs' | grep -v "^$SRC/tools/sources.rs:")

if [ -z "$calls" ]; then
  echo "check_traces_not_stored: nothing calls sources::for_storage" >&2
  echo "  Either the funnel moved or storing stopped going through it. Either way this" >&2
  echo "  guard is now checking nothing -- follow the new path and update it." >&2
  exit 1
fi

while IFS= read -r call; do
  file=${call%%:*}
  rest=${call#*:}
  line=${rest%%:*}
  # The call expression, which is spread over a few lines by rustfmt. Four lines is enough
  # for `for_storage(` plus its two arguments and the closing paren.
  window=$(sed -n "${line},$((line + 4))p" "$file")
  if [[ "$window" != *"$STRIP"* ]]; then
    echo "check_traces_not_stored: $file:$line stores an answer without $STRIP" >&2
    echo "  Shown with trace lines, stored without. A stored \`⚙\` line comes back to the" >&2
    echo "  model next turn as its own words, and it writes the line itself from then on." >&2
    status=1
  fi
done <<< "$calls"

if [ "$status" -eq 0 ]; then
  echo "check_traces_not_stored: ok"
fi
exit "$status"

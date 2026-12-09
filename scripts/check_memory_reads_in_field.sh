#!/usr/bin/env bash
# Every read-only way into the operator's own memory must be in every persona's field.
#
# This guard exists because the same fault has now happened three times to three different
# tools, and each time it was found by driving rather than by reading the code:
#
#   * `search_memory` was outside the two machine-facing personas' fields, which made
#     "have I told you about this box before?" an approval card.
#   * `related_notes` (#316) was in no field at all and nobody noticed.
#   * `find_memory` was in no field at all, found the day it was built by driving the real
#     app: the model asked for memory class 2 and got back "PROPOSED (id 1) ... waiting for
#     the operator to approve it".
#
# A model told it can look something up, which
# then finds that looking returns "proposed, waiting", invents the answer instead. That is
# the documented failure three sessions in a row produced with `search_web`, and it is worse
# for memory, because the invented answer is about the operator's own life.
#
# Reading the operator's notes is not a privilege. These tools only ever return note names
# and one-line descriptions; `read_file` is already in the two file-reading fields, and
# every tool that *writes* a note goes through consent and is deliberately not listed here.

set -uo pipefail

PERSONA="src-tauri/src/llm/persona.rs"
MEMORY_READS=(search_memory find_memory related_notes)

status=0
compared=0

if [ ! -f "$PERSONA" ]; then
  echo "check_memory_reads_in_field: $PERSONA not found" >&2
  exit 1
fi

# The three constants that make up the persona fields. Every one of them must name every
# memory read: a field that names some of them is the half-gated state this guard forbids.
for const in MINIMUM_TOOLS READS_FILES INSPECTS_THE_MACHINE; do
  block=$(awk -v name="$const" '
    index($0, "const " name ":") { inside = 1 }
    inside { print }
    inside && /^        \];$/ { exit }
  ' "$PERSONA")

  if [ -z "$block" ]; then
    echo "check_memory_reads_in_field: could not find const $const in $PERSONA" >&2
    status=1
    continue
  fi

  # Matched with bash's own pattern test rather than `| grep -q`. A `grep -q` closes the
  # pipe as soon as it matches, which kills the producer with SIGPIPE and makes the whole
  # script exit 141 under `pipefail` -- and whether it fires depends on the pipe buffer, so
  # it passes in a container and fails on the runner. See the guard-writing notes.
  for tool in "${MEMORY_READS[@]}"; do
    if [[ "$block" != *"\"$tool\""* ]]; then
      echo "check_memory_reads_in_field: $const does not include \"$tool\"" >&2
      echo "  A read of the operator's own notes must never be an approval card." >&2
      status=1
    else
      compared=$((compared + 1))
    fi
  done
done

# A guard that compared nothing agrees with everything.
if [ "$compared" -eq 0 ]; then
  echo "check_memory_reads_in_field: compared nothing -- the constants moved" >&2
  status=1
fi

# And each one has to be a tool that actually exists, or this guard passes on a typo.
for tool in "${MEMORY_READS[@]}"; do
  if ! grep -rq "\"$tool\"" src-tauri/src/tools src-tauri/src/vault; then
    echo "check_memory_reads_in_field: no tool is named \"$tool\"" >&2
    status=1
  fi
done

if [ "$status" -eq 0 ]; then
  echo "check_memory_reads_in_field: ok"
fi
exit "$status"

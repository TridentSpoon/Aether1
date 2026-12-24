#!/usr/bin/env bash
# Every read-only way into what the operator has installed or written down must be in every
# persona's field.
#
# This guard exists because the same fault has now happened five times to five different
# tools, and every time it was found by driving rather than by reading the code -- including
# once *after* this guard was written, because the guard names its tools one by one and
# nobody added the fifth:
#
#   * `search_memory` was outside the two machine-facing personas' fields, which made
#     "have I told you about this box before?" an approval card.
#   * `related_notes` (#316) was in no field at all and nobody noticed.
#   * `find_memory` was in no field at all, found the day it was built by driving the real
#     app: the model asked for memory class 2 and got back "PROPOSED (id 1) ... waiting for
#     the operator to approve it".
#   * `find_skill` was in no field at all, and had not been since skills shipped in #290 --
#     found by driving the app with the nineteen published skills from
#     github.com/anthropics/skills planted in the skills directory. The model called
#     `find_skill` and got "PROPOSED (id 1) ... find_skill is outside System Diagnosis's
#     field". It is the *only* way to learn a skill exists, because nothing about skills is
#     in the system prompt by design, so a field without it hides every installed skill.
#
#   * `review_memory` had been a proposal since the curator shipped, so the one tool that
#     answers "is my memory in good order" could not answer it. Found while extending that
#     same curator: the reply was "PROPOSED (id 3) ... review_memory is outside System
#     Diagnosis's field". Note what nearly hid it -- the operator's trace showed
#     `⚙ review_memory`, and a trace line is written *before* a call executes, so it is not
#     evidence that anything ran.
#
# That fourth one is why this guard covers the discovery-by-call tools too, not only the
# memory reads. They are the same tool shape and so they are the same fault: a read-only
# lookup that returns names to read, whose entry in the registry says `always_allowable`,
# and which the persona field silently gates anyway. Reading the registry is not enough to
# see it; only driving a turn is.
#
# A model told it can look something up, which
# then finds that looking returns "proposed, waiting", invents the answer instead. That is
# the documented failure three sessions in a row produced with `search_web`, and it is worse
# for memory, because the invented answer is about the operator's own life.
#
#   * `project_notes` is the seventh, and was added with this line rather than after being
#     found: the coding project's own notes and the record of what was said while it was
#     worked on were readable by the coding model alone, so the companion could not read a
#     conversation she was half of. Trident, 2026-12-24: "it should automatically be able to
#     use the folder the project it is working on is in."
#
# And note what this guard still cannot see, which #353 found the hard way: being in a field
# is one gate and `tools::domain::within_roots` is the other. `find_skill` was put in all
# three constants and still pointed at files nothing could open, because no `Root` covered
# the skills directory. The matching assertion for a tool that returns paths lives in
# `tools::domain`'s tests -- `every_persona_can_read_the_skills_it_is_told_to_find` and
# `every_persona_can_read_the_project_notes_it_is_told_to_find`. A name added here that
# returns paths wants one there too.
#
# Reading the operator's notes is not a privilege. These tools only ever return note names
# and one-line descriptions; `read_file` is already in the two file-reading fields, and
# every tool that *writes* a note goes through consent and is deliberately not listed here.

set -uo pipefail

PERSONA="src-tauri/src/llm/persona.rs"
# The operator's own notes, and the three tools that are the only way to find out what they
# have installed. `find_connector` and `find_skill` are here for the reason the memory reads
# are: nothing lists connectors or skills anywhere else, so a field that omits one makes the
# thing it finds invisible rather than merely slower to reach.
# `review_memory` is here because it is a read of the same notes, one level up: it reports
# what is wrong with them rather than what they say.
# `project_notes` is the same shape one level out: a project's notes rather than the
# operator's, and the only way to learn that either the notes or the conversation records
# exist.
MEMORY_READS=(search_memory find_memory related_notes review_memory find_connector find_skill project_notes)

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
      echo "  A read-only lookup of what the operator has written down or installed" >&2
      echo "  must never be an approval card: nothing lists these anywhere else." >&2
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
  if ! grep -rq "\"$tool\"" src-tauri/src/tools src-tauri/src/vault src-tauri/src/connectors; then
    echo "check_memory_reads_in_field: no tool is named \"$tool\"" >&2
    status=1
  fi
done

if [ "$status" -eq 0 ]; then
  echo "check_memory_reads_in_field: ok"
fi
exit "$status"

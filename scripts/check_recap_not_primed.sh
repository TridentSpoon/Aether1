#!/usr/bin/env bash
# A conversation's recap must never be loaded into every prompt.
#
# `llm::recap` writes one note per conversation under `recap/`, holding what the earlier part
# of that conversation said once it stopped fitting the model's context window. It is handed
# to the model deliberately, by the turn that belongs to that conversation, as a user turn at
# the front of the history.
#
# The always-loaded set (`vault::ALWAYS_LOADED`) is the opposite arrangement: those notes go
# into the system prompt of every turn of every conversation. A recap that found its way into
# it would put every conversation's summary into every other conversation's prompt -- which
# is not a small regression but an inversion of the thing the feature exists to fix, and it
# would land on the part of the prompt #311 worked to keep stable, since a recap changes
# every few turns and the primed notes are the cache prefix.
#
# It is an easy mistake to make, because adding a note to the vault and adding a note to the
# prompt are two lines that look alike, and because the fault would not show up as an error:
# it would show up as a companion that knows things it was never told in this conversation,
# which reads as a feature until somebody traces it.
#
# The guard is textual on purpose. It asks a question the compiler cannot: not "does this
# compile" but "has anybody wired these two things together".

set -uo pipefail

VAULT="src-tauri/src/vault/mod.rs"
RECAP="src-tauri/src/llm/recap.rs"

status=0

for file in "$VAULT" "$RECAP"; do
  if [ ! -f "$file" ]; then
    echo "check_recap_not_primed: $file not found" >&2
    exit 1
  fi
done

# The folder's name comes from the recap module, so this guard reads it from there rather
# than hard-coding it: a rename that moved the folder and left this checking the old name
# would be a guard that passes because it is looking at nothing.
dir=$(sed -n 's/^pub const RECAP_DIR: &str = "\(.*\)";$/\1/p' "$RECAP")
if [ -z "$dir" ]; then
  echo "check_recap_not_primed: could not read RECAP_DIR from $RECAP" >&2
  echo "  If it was renamed or its shape changed, update this guard with it." >&2
  exit 1
fi

# The always-loaded list, as its own block. Read with awk rather than grepped line by line,
# so a name added on a continuation line is seen too.
primed=$(awk '
  index($0, "const ALWAYS_LOADED") { inside = 1 }
  inside { print }
  inside && /\];/ { exit }
' "$VAULT")

if [ -z "$primed" ]; then
  echo "check_recap_not_primed: could not find ALWAYS_LOADED in $VAULT" >&2
  echo "  The always-loaded set moved; point this guard at it again." >&2
  exit 1
fi

# bash's own pattern test, not `grep -q`: a `grep -q` in a pipe closes it on the first match
# and kills the producer with SIGPIPE, which under `pipefail` exits 141 -- and whether that
# fires depends on the pipe buffer, so it passes in a container and fails on the runner.
# See the guard-writing notes.
if [[ "$primed" == *"$dir"* ]]; then
  echo "check_recap_not_primed: ALWAYS_LOADED names \"$dir\"" >&2
  echo "  A recap belongs to one conversation. In the always-loaded set it would be read" >&2
  echo "  into every prompt of every conversation, and it changes every few turns, so it" >&2
  echo "  would also move the server's cache prefix to the front (see #311)." >&2
  echo "  Hand it over from the turn that owns it instead -- llm::recap::preamble." >&2
  status=1
fi

# And the reverse wiring: nothing in the vault may prime a recap by reading the folder on
# the priming path. `prime` is the function that builds the always-loaded block.
prime_body=$(awk '
  /^pub fn prime\(/ { inside = 1 }
  inside { print }
  inside && /^}$/ { exit }
' "$VAULT")

if [ -z "$prime_body" ]; then
  echo "check_recap_not_primed: could not find vault::prime in $VAULT" >&2
  status=1
elif [[ "$prime_body" == *"$dir"* ]]; then
  echo "check_recap_not_primed: vault::prime reads \"$dir\"" >&2
  echo "  Same fault by the other route: priming is every turn of every conversation." >&2
  status=1
fi

if [ "$status" -eq 0 ]; then
  echo "check_recap_not_primed: ok"
fi
exit "$status"

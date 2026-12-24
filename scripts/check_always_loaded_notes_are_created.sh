#!/usr/bin/env bash
# Every note the prompt loads on every turn must be a note `ensure` creates.
#
# `vault::prime` walks `ALWAYS_LOADED` and asks `seal::for_prompt` for each name. A note that
# is not on disk comes back `None` and the loop *continues* -- no error, no warning, nothing
# in the trace. So a name added to the always-loaded set and not added to `ensure`'s starter
# list is a feature that silently does nothing: the prompt looks right in the source, the
# tests that read the constant pass, and the model is simply never told.
#
# That is the shape of fault this repository keeps shipping -- a thing correctly registered in
# one place and never wired into the second gate (see `check_memory_reads_in_field.sh`, and
# the four read-only tools that shipped behind an approval card). It costs nothing to check
# and it cannot be caught by reading either list on its own.
#
# Textual on purpose, for the reason the other guards are: the compiler cannot ask whether
# two lists that must agree actually do.

set -uo pipefail

VAULT="src-tauri/src/vault/mod.rs"

if [ ! -f "$VAULT" ]; then
  echo "check_always_loaded_notes_are_created: $VAULT not found" >&2
  exit 1
fi

status=0

# The always-loaded list as a block, so a name on a continuation line is seen too.
primed_block=$(awk '
  index($0, "const ALWAYS_LOADED") { inside = 1 }
  inside { print }
  inside && /\];/ { exit }
' "$VAULT")

if [ -z "$primed_block" ]; then
  echo "check_always_loaded_notes_are_created: could not find ALWAYS_LOADED in $VAULT" >&2
  echo "  The always-loaded set moved; point this guard at it again." >&2
  exit 1
fi

# The starter table inside `ensure`: the `(name, contents)` pairs written on first run.
starter_block=$(awk '
  /^pub fn ensure\(/ { inside = 1 }
  inside { print }
  inside && /^}$/ { exit }
' "$VAULT")

if [ -z "$starter_block" ]; then
  echo "check_always_loaded_notes_are_created: could not find vault::ensure in $VAULT" >&2
  echo "  It was renamed or reshaped; point this guard at it again." >&2
  exit 1
fi

# Quoted names ending in .md, one per line. `grep -o` over a variable, never over a pipe
# that something else is still writing to -- see the guard-writing notes on SIGPIPE.
names=$(printf '%s\n' "$primed_block" | grep -o '"[A-Za-z0-9_./-]*\.md"' | tr -d '"' | sort -u)

if [ -z "$names" ]; then
  echo "check_always_loaded_notes_are_created: ALWAYS_LOADED names no .md files" >&2
  echo "  Either the set is empty or its shape changed; this guard would pass on nothing." >&2
  exit 1
fi

for name in $names; do
  # Either the name itself, or a constant in this file whose value is that name -- the self
  # note is written through `SELF_NOTE`, and a guard that only knew about string literals
  # would fail on correct code, which is worse than not having one.
  constant=$(sed -n "s/^pub const \([A-Z_]*\): &str = \"$name\";\$/\1/p" "$VAULT")
  if [[ "$starter_block" == *"\"$name\""* ]]; then
    continue
  fi
  if [ -n "$constant" ] && [[ "$starter_block" == *"$constant"* ]]; then
    continue
  fi
  if true; then
    echo "check_always_loaded_notes_are_created: $name is primed but never created" >&2
    echo "  vault::prime loads it into every prompt; vault::ensure does not write it." >&2
    echo "  A missing note is skipped in silence -- seal::for_prompt returns None and the" >&2
    echo "  loop continues -- so the model is simply never told, with nothing in the trace." >&2
    echo "  Add it to the starter table in ensure(), with a starter the operator can read." >&2
    status=1
  fi
done

if [ "$status" -eq 0 ]; then
  echo "check_always_loaded_notes_are_created: ok"
fi
exit "$status"

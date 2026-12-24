#!/usr/bin/env bash
# A shared companion's note, written into somebody else's vault, must be sealed as theirs.
#
# `vault::remember_about_self` carries a settled preference into every space that shares the
# household's companion. Each of those writes lands in another space's vault, and the seal's
# ledger is keyed on the vault's own path (`seal::dir`) -- so the write has to happen inside
# a `spaces::Speaking` guard for that space, or `seal::record` books it against whoever was
# speaking and the copy itself is left with no entry at all.
#
# The failure is silent and it is the worst shape this vault has: a note with no ledger entry
# reads as `State::New`, which `seal::for_prompt` treats as planted from outside and
# **withholds** -- so the member whose companion was just updated would find her unable to
# see her own note, with a line in her prompt saying somebody put a file there. Nothing would
# error, and nothing in the trace would say why.
#
# Textual, like the other guards here: the compiler cannot ask whether a write into another
# space opened that space first.

set -uo pipefail

VAULT="src-tauri/src/vault/mod.rs"

if [ ! -f "$VAULT" ]; then
  echo "check_shared_self_is_sealed: $VAULT not found" >&2
  exit 1
fi

status=0

# The body of `remember_about_self`, which is where the fan-out lives.
body=$(awk '
  /^pub fn remember_about_self\(/ { inside = 1 }
  inside { print }
  inside && /^}$/ { exit }
' "$VAULT")

if [ -z "$body" ]; then
  echo "check_shared_self_is_sealed: could not find vault::remember_about_self in $VAULT" >&2
  echo "  It was renamed or reshaped; point this guard at it again." >&2
  exit 1
fi

# It has to fan out at all. A version that quietly stopped would make the Household pane's
# switch a button that does nothing, which is worse than not having one.
if [[ "$body" != *"others_sharing"* ]]; then
  echo "check_shared_self_is_sealed: remember_about_self does not reach the other sharers" >&2
  echo "  Sharing a companion means a preference settled with one person is settled with" >&2
  echo "  all of them. Without this the Household pane's switch changes nothing." >&2
  status=1
fi

# And every write it makes elsewhere has to be inside that space's own guard.
if [[ "$body" != *"Speaking::begin"* ]]; then
  echo "check_shared_self_is_sealed: the fan-out does not open the other space" >&2
  echo "  seal::record books the write against whoever is speaking, so a copy written" >&2
  echo "  without a spaces::Speaking guard gets no ledger entry of its own -- and a note" >&2
  echo "  with no entry is read as planted from outside and withheld from the prompt." >&2
  status=1
fi

if [ "$status" -eq 0 ]; then
  echo "check_shared_self_is_sealed: ok"
fi
exit "$status"

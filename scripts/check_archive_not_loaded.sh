#!/usr/bin/env bash
# An archived conversation is saved and not read unless somebody asks for it.
#
# `vault::archive` writes what the companion set aside, word for word, into a note under
# `archive/`. The operator's condition for the feature existing was that it be
# non-destructive, and the shape he asked for was "archive into the Dewey ledger system saved
# but not accessed unless requested". Two wirings would quietly break that, and neither would
# look like a bug:
#
#   * **Priming it.** The always-loaded set goes into the system prompt of every turn of
#     every conversation, so an archive in it would put back, every single turn, exactly what
#     was set aside -- and on the part of the prompt #311 worked to keep stable. The same
#     fault `check_recap_not_primed` guards, with the same two routes.
#
#   * **Returning it from a search.** `vault::search` scores every note in the vault. An
#     archive that came back with a snippet like any other note would put part of a
#     set-aside conversation back into the window because a keyword happened to match, with
#     nobody having asked for it. The search must name it and read nothing from it.
#
# It does not check `prune_conversation` against the persona fields, and that is deliberate
# rather than an omission. The first version of this guard did, because five read-only tools
# in a row had shipped gated that way (see `check_memory_reads_in_field`) -- and the test
# suite rejected it: `domain::elevation_needed` returns early for a mutating tool, and
# `every_persona_has_a_domain_of_real_tools` forbids a mutating tool from appearing in a
# field at all. A prune's gate is `pre_approved`, which answers per call and is conditional
# on the archive being writable. The field is for reads.

set -uo pipefail

VAULT="src-tauri/src/vault/mod.rs"
ARCHIVE="src-tauri/src/vault/archive.rs"
SEARCH="src-tauri/src/vault/search.rs"

status=0

for file in "$VAULT" "$ARCHIVE" "$SEARCH"; do
  if [ ! -f "$file" ]; then
    echo "check_archive_not_loaded: $file not found" >&2
    exit 1
  fi
done

# Read from the module rather than hard-coded, so a rename cannot leave this guard watching
# a folder that no longer exists.
dir=$(sed -n 's/^pub const ARCHIVE_DIR: &str = "\(.*\)";$/\1/p' "$ARCHIVE")
if [ -z "$dir" ]; then
  echo "check_archive_not_loaded: could not read ARCHIVE_DIR from $ARCHIVE" >&2
  exit 1
fi

primed=$(awk '
  index($0, "const ALWAYS_LOADED") { inside = 1 }
  inside { print }
  inside && /\];/ { exit }
' "$VAULT")

if [ -z "$primed" ]; then
  echo "check_archive_not_loaded: could not find ALWAYS_LOADED in $VAULT" >&2
  exit 1
fi

# bash's own pattern test, not `grep -q`: a `grep -q` in a pipe closes it on the first match
# and kills the producer with SIGPIPE, which under `pipefail` exits 141.
if [[ "$primed" == *"$dir"* ]]; then
  echo "check_archive_not_loaded: ALWAYS_LOADED names \"$dir\"" >&2
  echo "  Priming an archive puts the set-aside conversation back every turn." >&2
  status=1
fi

prime_body=$(awk '
  /^pub fn prime\(/ { inside = 1 }
  inside { print }
  inside && /^}$/ { exit }
' "$VAULT")

if [ -z "$prime_body" ]; then
  echo "check_archive_not_loaded: could not find vault::prime in $VAULT" >&2
  status=1
elif [[ "$prime_body" == *"$dir"* ]]; then
  echo "check_archive_not_loaded: vault::prime reads \"$dir\"" >&2
  status=1
fi

# The search has to ask whether a note is an archive before it builds a hit from it.
search_body=$(awk '
  /^pub fn search\(/ { inside = 1 }
  inside { print }
  inside && /^}$/ { exit }
' "$SEARCH")

if [ -z "$search_body" ]; then
  echo "check_archive_not_loaded: could not find vault::search::search in $SEARCH" >&2
  status=1
elif [[ "$search_body" != *"is_archive"* ]]; then
  echo "check_archive_not_loaded: vault::search::search does not call is_archive" >&2
  echo "  An archive must be named as a match, never quoted from: a snippet puts a" >&2
  echo "  set-aside conversation back into the window with nobody having asked." >&2
  status=1
fi

if [ "$status" -eq 0 ]; then
  echo "check_archive_not_loaded: ok"
fi
exit "$status"

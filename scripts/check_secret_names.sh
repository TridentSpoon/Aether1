#!/usr/bin/env bash
# A secret is only kept out of what Aether1 hands out if something knows it is one.
#
# src/secrets.rs files a secret under whatever name it is given: the system credential
# store where there is one, and a plain settings row where there is not. A reader -- the
# Settings pane's `get_settings`, which answers `--serve` and every paired LAN device as
# well as the page -- then has to know which of those rows must not be sent back.
#
# That knowledge used to live in the reader, as `starts_with("llm_api_key")`. It was a rule
# about one reader rather than about the value, so the next secret stored under a name that
# did not fit the shape was served in the clear and nothing looked wrong in the diff. That
# is what happened to `vault::seal`'s ledger key: stored correctly through `secrets::store`,
# redacted by nothing, and readable over the API on every machine without a credential
# store.
#
# So sensitivity is declared once, in `secrets::is_secret_name`, beside the thing that
# stores it. This checks that the declaration has actually heard of every name the program
# files a secret under:
#
#   1. Every name passed to secrets::store/load/clear/has/storage_of outside secrets.rs is
#      mentioned somewhere in secrets.rs -- as the identifier it is written with, so a new
#      constant has to be named in the declaration's own text to pass.
#   2. The reader does not decide for itself: no `starts_with("llm_api_key")` outside
#      secrets.rs.
#
# A false alarm here is a name spelled a new way; add it to `is_secret_name` (and its
# doc) rather than loosening the check.

set -uo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
src="$root/src-tauri/src"
secrets="$src/secrets.rs"
fail=0

if [ ! -f "$secrets" ]; then
  echo "check_secret_names: $secrets is missing"
  exit 1
fi

if ! grep -q 'pub fn is_secret_name' "$secrets"; then
  echo "check_secret_names: secrets.rs no longer declares is_secret_name -- it is what"
  echo "  every reader asks, so there is nothing keeping a stored secret off the wire."
  fail=1
fi

# 1. Every name a call site stores a secret under is one secrets.rs has heard of.
calls=$(grep -rn --include='*.rs' -E 'secrets::(store|load|clear|has|storage_of)\(' "$src" \
  | grep -v '^[^:]*/secrets\.rs:' || true)

while IFS= read -r line; do
  [ -n "$line" ] || continue
  where=${line%%:*}
  # The second argument: everything between the first comma and the next comma or `)`.
  name=$(printf '%s\n' "$line" | sed -E 's/.*secrets::(store|load|clear|has|storage_of)\([^,]*,[[:space:]]*//; s/[,)].*$//')
  # Reduce it to the identifier it is written with: &crate::llm::GATEWAY_KEY_SETTING and
  # &llm::key_setting_for(provider) both come down to one name to look for.
  ident=$(printf '%s\n' "$name" | sed -E 's/^&//; s/.*:://; s/\(.*$//; s/[^A-Za-z0-9_].*$//')
  [ -n "$ident" ] || continue
  # A literal name rather than a constant is checked as the literal.
  if ! grep -q -- "$ident" "$secrets"; then
    echo "check_secret_names: $where files a secret under \`$ident\`, which secrets.rs"
    echo "  has never heard of. Name it in is_secret_name, or every reader will hand it out."
    fail=1
  fi
done <<< "$calls"

# 2. No reader decides for itself what a secret looks like.
#    Comments are stripped first: this file's own reasoning, and secrets.rs's, name the
#    old rule on purpose, and a check that prose can satisfy -- or break -- is not a check.
stray=$(grep -rn --include='*.rs' 'starts_with("llm_api_key' "$src" \
  | grep -v '^[^:]*/secrets\.rs:' \
  | sed -E 's@//.*@@' \
  | grep 'starts_with' || true)
if [ -n "$stray" ]; then
  echo "check_secret_names: a reader is deciding for itself which settings are secret:"
  printf '%s\n' "$stray"
  echo "  Ask secrets::is_secret_name instead -- that is the one place that knows."
  fail=1
fi

if [ "$fail" -eq 0 ]; then
  echo "check_secret_names: every stored secret's name is declared in secrets.rs"
fi
exit "$fail"

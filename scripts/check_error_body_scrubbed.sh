#!/usr/bin/env bash
# A provider's own words reach the operator unparaphrased. They must not reach them with a
# key in them.
#
# `llm::providers::checked` is the one funnel every non-2xx response passes through, and it
# puts up to MAX_ERROR_BODY characters of the body into the error string on purpose: "http
# status: 400" tells an operator nothing, while the body names the model that does not
# exist or the field that is wrong. The cost of that, driven at `0aa6825` against the real
# binary with a stand-in gateway: a gateway that quotes the request it refused -- an
# `Authorization: Bearer ...` header, or Gemini's `?key=` query -- put the operator's own
# key in the chat reply, on stderr, and in a `messages` row, and every later request
# replayed that row as history to whichever provider was selected by then.
#
# One funnel, so one scrub, in `checked`. Four surfaces downstream read from what it
# returns and none of them can tell a key from any other word.
#
# This checks that the scrub is still on both arms of that funnel:
#
#   1. The body arm -- the response text that becomes the error string.
#   2. The transport arm -- `map_err` on the send itself, because a connection error
#      carries the address it failed to reach and Gemini's address has the key in it.
#
# A false alarm here is the funnel having been rewritten. Put the scrub back in whatever
# shape it now takes rather than loosening the check: `secrets::scrub` replaces values this
# machine actually holds, so it costs nothing to call and takes nothing useful out.

set -uo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
providers="$root/src-tauri/src/llm/providers.rs"
fail=0

if [ ! -f "$providers" ]; then
  echo "check_error_body_scrubbed: $providers is missing"
  exit 1
fi

# The body of `fn checked`, from its signature to the next top-level item.
body=$(awk '/^fn checked\(/ {inside=1} inside {print} inside && /^}/ {exit}' "$providers")

if [ -z "$body" ]; then
  echo "check_error_body_scrubbed: providers.rs no longer has \`fn checked\` -- that was the"
  echo "  one funnel every provider refusal came through. Whatever replaced it has to scrub."
  exit 1
fi

# Comments are stripped: this check's reasoning, and the funnel's own, name the scrub on
# purpose, and a check that prose can satisfy is not a check.
code=$(printf '%s\n' "$body" | sed -E 's@//.*@@')

read_arm=$(printf '%s\n' "$code" | grep -n 'read_to_string' | cut -d: -f1 | head -1)
if [ -n "$read_arm" ]; then
  # The scrub has to be on the body as it is read, before it is trimmed and cut.
  window=$(printf '%s\n' "$code" | sed -n "${read_arm},$((read_arm + 4))p")
  if ! printf '%s\n' "$window" | grep -q 'secrets::scrub'; then
    echo "check_error_body_scrubbed: \`checked\` reads a refusal's body without scrubbing it."
    echo "  A gateway that echoes the request puts the operator's key in the chat, the log,"
    echo "  the messages table and every later request's history. Call secrets::scrub here."
    fail=1
  fi
else
  echo "check_error_body_scrubbed: \`checked\` no longer reads the body with read_to_string;"
  echo "  check by hand that whatever reads it now scrubs it."
  fail=1
fi

if ! printf '%s\n' "$code" | grep -E 'map_err\(.*scrub' >/dev/null; then
  echo "check_error_body_scrubbed: the transport arm of \`checked\` does not scrub. A"
  echo "  connection error carries the address, and Gemini's address is \`?key=<the key>\`."
  fail=1
fi

if [ "$fail" -eq 0 ]; then
  echo "check_error_body_scrubbed: provider refusals are scrubbed at the funnel"
fi
exit "$fail"

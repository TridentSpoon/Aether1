#!/usr/bin/env bash
# The "this was only partly read" marker has to be written in one place and read in one
# place, or the fact stops surviving the turn it was discovered in.
#
# What it is for. A tool that cuts a document short writes `tools::partial_line`, whose text
# `MemoryDb::partial_reads_in` finds again by searching `action_log` for the marker, so a
# later turn can still be told the document was read in part. That round trip is a string
# agreement between two files. A second tool that truncates and writes its own sentence --
# "(first 65536 bytes of ...)", say, which is exactly what read_file wrote before this
# existed -- is invisible to the reader, and nothing throws: the conversation simply goes
# back to characterising documents it read a third of, which is the fault the marker exists
# to close.
#
# So the marker is a constant, and this insists it stays one.

set -euo pipefail
cd "$(dirname "$0")/.."

MARKER='[PARTIAL READ]'
HOME_FILE="src-tauri/src/tools/mod.rs"
status=0

# Where the literal is allowed: the one file that defines it, and tests, which are entitled
# to write out what they are asserting about.
offenders=$(grep -rln --include=*.rs -F "$MARKER" src-tauri/src | grep -v "^${HOME_FILE}$" || true)
for file in $offenders; do
    # A test asserting on the marker is fine; a non-test line writing it is not.
    if grep -nF "$MARKER" "$file" | grep -qv "assert"; then
        echo "error: ${file} writes the \"${MARKER}\" marker as a literal."
        echo "       Call tools::partial_line instead. The marker is read back out of"
        echo "       action_log by MemoryDb::partial_reads_in, which matches on the constant"
        echo "       in ${HOME_FILE} -- a hand-written copy is a partial read no later turn"
        echo "       will ever hear about."
        status=1
    fi
done

# And the two ends of the round trip must both still be there. A refactor that deletes
# either one leaves the other looking like it works.
for needle in "pub const PARTIAL_MARKER:" "pub fn partial_line(" "pub fn partial_line_in(" "pub fn partial_subject("; do
    if ! grep -qF "$needle" "$HOME_FILE"; then
        echo "error: ${HOME_FILE} no longer has \"${needle}\"."
        echo "       partial_line writes the marker and partial_line_in/partial_subject read"
        echo "       it back; without both ends the fact is written and never surfaced."
        status=1
    fi
done

if ! grep -qF "fn partial_reads_in(" src-tauri/src/llm/db.rs; then
    echo "error: MemoryDb::partial_reads_in is gone, so nothing reads the marker back and"
    echo "       the [PARTLY READ] block in the system prompt can never be filled."
    status=1
fi

if ! grep -qF "partly_read_block(&partly_read)" src-tauri/src/llm/mod.rs; then
    echo "error: nothing puts the partly-read block in front of the model, so a document"
    echo "       read in part is indistinguishable from one read in full after one turn."
    status=1
fi

if [ "$status" -eq 0 ]; then
    echo "The partial-read marker is written and read in one place each."
fi
exit "$status"

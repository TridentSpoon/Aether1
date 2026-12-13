#!/usr/bin/env bash
# Every conversation and every note is somebody's, and the server always says whose.
#
# Each household member has their own conversations and their own notes. That holds because
# a handler that reads or writes either opens the caller's space first
# (`spaces::Speaking::for_caller`) -- the space is what turns the conversation id a client
# sends into the key it is stored under, and what points the vault at the member's own
# folder. A handler that forgets does not fail: it quietly answers in the owner's space, so a
# member's phone shows the owner's chats and writes into the owner's notes, and nothing in a
# diff says so because the line that is missing is the line nobody wrote.
#
# That is exactly how the first draft of this change went wrong: the live chat socket is
# opened with a single-use ticket rather than a device token, the ticket remembered nobody,
# and so every socket was the owner's. So the rule is checked rather than remembered.
#
# The check: any `async fn` in server.rs whose body calls a conversation or vault command
# must open the caller's space in that body. If you add one, open the space; if a new
# command reads or writes conversations or notes, add it to TOUCHES below.

set -euo pipefail
cd "$(dirname "$0")/.."

SERVER=src-tauri/src/server.rs
SPACES=src-tauri/src/spaces.rs
test -f "$SERVER" || { echo "check_member_spaces: $SERVER is not there"; exit 1; }
test -f "$SPACES" || { echo "check_member_spaces: $SPACES is not there"; exit 1; }

# Commands that read or write somebody's conversations or notes.
TOUCHES='commands::(generate_response_streamed_with_media|agent_genesis|get_messages|clear_messages|list_sessions|rename_session|delete_session|vault_[a-z_]+|open_vault_folder|approve_action|resume_after_action)[(]|vault::save_note[(]'

fail=0

# Print "name<TAB>touches<TAB>opens" for every async fn in the server.
report=$(awk -v touches="$TOUCHES" '
  /^(pub )?async fn [a-z_0-9]+/ {
    match($0, /async fn [a-z_0-9]+/)
    name = substr($0, RSTART + 9, RLENGTH - 9)
    body = ""
    inside = 1
  }
  inside { body = body "\n" $0 }
  inside && /^}/ {
    t = (body ~ touches) ? 1 : 0
    o = (body ~ /Speaking::for_caller\(/) ? 1 : 0
    print name "\t" t "\t" o
    inside = 0
  }
' "$SERVER")

checked=0
while IFS=$'\t' read -r name touches opens; do
  [ "$touches" = "1" ] || continue
  checked=$((checked + 1))
  if [ "$opens" != "1" ]; then
    echo "check_member_spaces: $name reads or writes conversations or notes without opening the caller's space."
    echo "    Take \`CallerOf(caller): CallerOf\` and open"
    echo "    \`let _speaking = crate::spaces::Speaking::for_caller(&caller, engine.db());\`"
    echo "    on the thread that does the work (inside spawn_blocking, not before it)."
    fail=1
  fi
done <<< "$report"

if [ "$checked" -lt 15 ]; then
  echo "check_member_spaces: only $checked handlers matched; expected the chat, conversation and vault routes."
  echo "    If they were renamed or moved, point TOUCHES at the new names."
  fail=1
fi

# The socket is the one door with no device token, so it has to resolve its caller from the
# ticket. A socket handler that opens no space is the leak this script was written for.
if ! awk '/^async fn chat_socket\(/{i=1} i{print} i&&/^}/{exit}' "$SERVER" | grep -q "Speaking::for_caller("; then
  echo "check_member_spaces: chat_socket does not open the caller's space."
  fail=1
fi
if ! grep -q "Redeemed::Accepted(holder)" "$SERVER"; then
  echo "check_member_spaces: the socket branch of require_lan_token no longer resolves the caller from the ticket."
  echo "    A ticket that remembers nobody makes every socket the owner's."
  fail=1
fi

# The action list and its answers are filtered by space too: a proposal raised in a member's
# conversation names that conversation, and only they, or somebody who may approve, see it.
for handler in get_actions get_pending_actions; do
  if ! awk -v fn="async fn $handler(" 'index($0, fn){i=1} i{print} i&&/^}/{exit}' "$SERVER" | grep -q "visible_actions("; then
    echo "check_member_spaces: $handler does not go through visible_actions."
    fail=1
  fi
done
for handler in undo_action reject_action; do
  if ! awk -v fn="async fn $handler(" 'index($0, fn){i=1} i{print} i&&/^}/{exit}' "$SERVER" | grep -q "may_answer_action("; then
    echo "check_member_spaces: $handler does not go through may_answer_action."
    fail=1
  fi
done

# The one way into somebody else's space: the owner reading a child's. Each of those routes
# is the owner's alone (check_member_authority holds them to the_owner_alone) and goes
# through the commands that open the space with Speaking::for_child, which refuses a teen's
# or an adult's. The child check lives in one place, so it is checked there.
for fn in child_sessions child_messages child_notes child_note; do
  body=$(awk -v fn="pub fn $fn(" 'index($0, fn){i=1} i{print} i&&/^}/{exit}' src-tauri/src/commands.rs)
  if ! printf '%s' "$body" | grep -q "Speaking::for_child("; then
    echo "check_member_spaces: commands::$fn does not open the child's space through Speaking::for_child."
    fail=1
  fi
done
if ! awk '/pub fn for_child\(/{i=1} i{print} i&&/^    }/{exit}' "$SPACES" | grep -q "AgeGroup::Child"; then
  echo "check_member_spaces: Speaking::for_child no longer checks that the member is a child."
  echo "    The owner may read a child's conversations and notes, and nobody else's."
  fail=1
fi

# The owner's conversations keep the ids they always had, and nobody can type a member's.
if ! grep -q "fn storage_key" "$SPACES" || ! grep -q "const SIGIL: char = '@';" "$SPACES"; then
  echo "check_member_spaces: spaces.rs no longer keys member conversations under a prefix no client can send."
  fail=1
fi

if [ "$fail" != "0" ]; then
  exit 1
fi

echo "check_member_spaces: all $checked conversation and note routes open the caller's space."

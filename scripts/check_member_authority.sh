#!/usr/bin/env bash
# Every door into the machine's security boundary asks who is knocking.
#
# A household has members who are not the owner, and a member can talk to the companion but
# must not be able to change what the machine will do. `server.rs` enforces that by taking a
# `CallerOf` and refusing anybody but the owner -- and the first version of that change got
# it wrong in exactly the way this script exists to catch.
#
# That version gated `/api/settings`, because `/api/settings` is the route the security
# review had named. It left `/api/code/level` open, and `Level::Unrestricted` applies
# `code_sandbox::UNCONFINED_SETTING` through `Level::apply` -- so a member could reach the
# same switch by another door and the refusal on the first one was decorative. Two more were
# open beside it: the egress policy, where a member could let the sandbox out to a host, and
# device revocation, where `id: "all"` locks the owner out of their own machine.
#
# None of those looked wrong in a diff. They were three handlers that had simply always been
# there, written when there was one operator and every caller was the owner by definition.
# That is the failure this decays into: the next handler added to this list is the one that
# forgets, and the gap is invisible because the code that is missing is the code nobody
# wrote.
#
# So the list is checked rather than remembered. A route below must name `CallerOf` in its
# handler's argument list. If you are adding a route that changes the boundary, grants
# standing access, or takes access away, add it here *and* gate it.
#
# What is deliberately NOT on this list, so the line is written down rather than rediscovered:
# choosing a model or a coding engine, downloading a model or a voice, naming or deleting a
# conversation, running the doctor's repairs. Those change what the machine *does for you*,
# not what it is *allowed to do*, and a household where a member cannot download a voice is
# a household that will go back to the kitchen whiteboard.

set -euo pipefail
cd "$(dirname "$0")/.."

SERVER=src-tauri/src/server.rs
test -f "$SERVER" || { echo "check_member_authority: $SERVER is not there"; exit 1; }

# route path -> the handler function it is served by.
#
# Both halves are checked: a route whose handler is renamed, or a handler that stops being
# wired to the route, fails here rather than quietly going ungated.
ROUTES=(
  "/api/settings|save_settings"
  "/api/actions/{id}/approve|approve_action"
  "/api/tools/always-allow|set_always_allowed"
  "/api/code/level|code_level"
  "/api/code/policy/pending|code_policy_pending"
  "/api/code/net/allow|code_net_allow"
  "/api/code/net/forget|code_net_forget"
  "/api/code/net/decide|code_net_decide"
  "/api/code/net/clear|code_net_clear"
  "/api/profile/revoke|revoke_device"
  "/api/members|add_member"
  "/api/members/rename|rename_member"
  "/api/members/authority|set_member_authority"
  "/api/members/remove|remove_member"
  "/api/devices/owner|set_device_owner"
  "/api/members/age|set_member_age"
  "/api/household/rules|save_house_rules"
  "/api/household/flags/dismiss|dismiss_household_flag"
)

fail=0

for entry in "${ROUTES[@]}"; do
  route="${entry%%|*}"
  handler="${entry##*|}"

  # The route is still wired to that handler. `grep -F` because a route path contains the
  # braces axum spells a path parameter with, which a regex would read as a repeat count.
  if ! grep -qF "\"$route\"" "$SERVER"; then
    echo "check_member_authority: $SERVER no longer serves $route"
    echo "    If the route was renamed, rename it here too. If it is gone, take it off the list."
    fail=1
    continue
  fi
  if ! grep -qF "post($handler)" "$SERVER" && ! grep -qF ".post($handler)" "$SERVER"; then
    echo "check_member_authority: $route is no longer served by $handler"
    echo "    Point this list at the handler that serves it now, and gate that one."
    fail=1
    continue
  fi

  # The handler asks who is calling. Read from `async fn <handler>(` to the first `)` that
  # closes the argument list, which is the line ending in `{` or `-> ...`; CallerOf must be
  # in there rather than merely somewhere in the function body, where a `CallerOf` in a
  # comment or a nested call would satisfy a plainer grep.
  args=$(awk -v fn="async fn $handler(" '
    index($0, fn) { inside = 1 }
    inside { print }
    inside && /^\) *(->|\{)/ { exit }
  ' "$SERVER")

  if [ -z "$args" ]; then
    echo "check_member_authority: could not find \`async fn $handler(\` in $SERVER"
    fail=1
    continue
  fi
  if ! printf '%s' "$args" | grep -q "CallerOf"; then
    echo "check_member_authority: $route ($handler) does not ask who is calling."
    echo "    It changes the machine's boundary, grants standing access, or takes access away,"
    echo "    so it needs \`CallerOf(caller): CallerOf\` and a refusal for anybody but the owner."
    echo "    See the note at the top of src-tauri/src/members.rs."
    fail=1
  fi
done

# The extractor itself has to keep failing closed. `CallerOf` answers the owner when a
# request carries no resolved caller, because that means loopback -- safe only while every
# `/api` route goes through `require_lan_token`, which is one `route_layer` call. A second
# one would be a second gate to keep in step, so there is exactly one.
layers=$(grep -c "route_layer(middleware::from_fn_with_state" "$SERVER" || true)
if [ "$layers" != "1" ]; then
  echo "check_member_authority: expected exactly one \`route_layer\` on the API router, found $layers."
  echo "    CallerOf reads a missing caller as loopback, and so as the owner. That is only safe"
  echo "    while one layer covers every /api route. If you have added a second router, resolve"
  echo "    the caller there too before changing this number."
  fail=1
fi

# Who lives here stays the owner's.
#
# `Authority` has three rungs, and since Trident chose a full admin the only thing left
# between `Admin` and `Owner` is deciding who lives here: adding somebody, removing
# somebody, making another admin, saying whose a device is, revoking a device. If those
# routes ever drift back onto `owner_only` -- which now admits an admin -- an admin becomes
# able to make more admins and to revoke every device in the house, and nothing in a diff
# would say so, because the call would read exactly like the ones around it.
MEMBERS=src-tauri/src/members.rs
test -f "$MEMBERS" || { echo "check_member_authority: $MEMBERS is not there"; exit 1; }

# `the_owner_alone` is the gate that reads `may_change_the_household`; `owner_only` reads
# `may_write_settings`. The handlers below must call the first one.
# Saying how old somebody is, the house rules and the flags are the owner's too: they decide
# whose messages are checked and who hears about it.
HOUSEHOLD_HANDLERS="add_member rename_member set_member_authority remove_member set_device_owner revoke_device set_member_age set_member_shares save_house_rules household_flags dismiss_household_flag child_sessions child_messages child_notes child_note"

for handler in $HOUSEHOLD_HANDLERS; do
  body=$(awk -v fn="async fn $handler(" '
    index($0, fn) { inside = 1 }
    inside { print }
    inside && /^}/ { exit }
  ' "$SERVER")

  if [ -z "$body" ]; then
    echo "check_member_authority: could not find \`async fn $handler(\` in $SERVER"
    fail=1
    continue
  fi
  if ! printf '%s' "$body" | grep -q "the_owner_alone("; then
    echo "check_member_authority: $handler does not go through \`the_owner_alone\`."
    echo "    It decides who lives here, which is the owner's and not an admin's."
    echo "    \`owner_only\` is not enough: an admin passes that one. See"
    echo "    Authority::may_change_the_household in $MEMBERS."
    fail=1
  fi
done

# And the gate itself reads the household bit rather than the settings bit.
gate=$(awk '
  /^fn the_owner_alone\(/ { inside = 1 }
  inside { print }
  inside && /^}/ { exit }
' "$SERVER")
if [ -z "$gate" ]; then
  echo "check_member_authority: \`fn the_owner_alone\` is gone from $SERVER."
  echo "    If the household gate has another name now, point this check at it."
  fail=1
elif ! printf '%s' "$gate" | grep -q "may_change_the_household()"; then
  echo "check_member_authority: the_owner_alone no longer asks may_change_the_household()."
  echo "    Then it is a second spelling of owner_only, and an admin passes it."
  fail=1
fi

# A shared screen stays the bottom rung whatever rungs exist.
if ! grep -q "Caller::Shared { .. } => Authority::LOWEST" "$MEMBERS"; then
  echo "check_member_authority: Caller::authority no longer answers Authority::LOWEST for a shared device."
  echo "    A screen on a wall must not inherit a rung because the house gained one."
  fail=1
fi

if [ "$fail" != "0" ]; then
  exit 1
fi

echo "check_member_authority: every boundary route asks who is calling, and who lives here is still the owner's."

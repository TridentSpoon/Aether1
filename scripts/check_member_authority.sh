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

# The two permission bits stay apart.
#
# `Authority` has three rungs because somebody had to be able to answer a consent card
# without being able to turn the sandbox off. That distinction is one `matches!` away from
# being undone: add `Authority::Approver` to `may_write_settings` and "let my partner say
# yes to things" quietly becomes "let my partner switch the sandbox off", with no route
# changed and no test obviously failing. So the two bodies are read here and must not be
# the same set.
MEMBERS=src-tauri/src/members.rs
test -f "$MEMBERS" || { echo "check_member_authority: $MEMBERS is not there"; exit 1; }

# The `matches!` line in each of the three bit functions, by name.
bit_arms() {
  awk -v fn="pub fn $1(self) -> bool" '
    index($0, fn) { inside = 1; next }
    inside && /matches!/ { print; exit }
  ' "$MEMBERS"
}

approve=$(bit_arms may_approve)
settings=$(bit_arms may_write_settings)
standing=$(bit_arms may_allow_without_asking)

for pair in "may_approve|$approve" "may_write_settings|$settings" "may_allow_without_asking|$standing"; do
  if [ -z "${pair##*|}" ]; then
    echo "check_member_authority: could not read ${pair%%|*}'s \`matches!\` line in $MEMBERS."
    echo "    If the bit is now written another way, teach this check how to read it."
    fail=1
  fi
done

if [ "$approve" = "$settings" ]; then
  echo "check_member_authority: may_approve and may_write_settings now allow the same authorities."
  echo "    That is the two-value world again: the only way to let a second person answer a"
  echo "    consent card becomes handing them the switch that turns the sandbox off."
  echo "    See Authority::Approver in $MEMBERS."
  fail=1
fi

for bit in settings standing; do
  eval "line=\$$bit"
  case "$line" in
    *Approver*)
      echo "check_member_authority: an approver is allowed through the $bit bit."
      echo "    An approver may answer a card. Writing settings and granting standing"
      echo "    exceptions are the owner's, which is what makes the rung worth having."
      fail=1
      ;;
  esac
done

if [ "$fail" != "0" ]; then
  exit 1
fi

echo "check_member_authority: every boundary route asks who is calling, and the two permission bits are still apart."

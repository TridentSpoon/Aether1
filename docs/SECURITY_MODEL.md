# Aether1's security model

What each boundary in this program actually is, and -- more usefully -- what it is not. The
code states its own invariants next to the code that holds them; this file is for the
boundaries themselves, and for the promises a reader should not read into them.

Written down in this form after a source-level security review of `main` (2026-09-28) found
a real mismatch between one of those promises and the operating system underneath it. The
mismatch and the fix are section 1.

## 1. What AETHER CODE may run, and where

`code_workspace::run` spawns build and test commands for the coding panel. There are three
layers, and only one of them is a boundary.

**Inside the sandbox the allowlist is not consulted, and there is a shell.** That follows
from the paragraph below rather than contradicting it: a list permitting `python3`, `node`,
`make` and `cargo` permits arbitrary code already, so keeping it as a gate while the box
exists would be theatre, and keeping it while refusing a shell would be a distinction with
nothing behind it. It stays for the one case where it is the only thing standing --
`run-unconfined`, where it is enforced exactly as it always was.

**The allowlist is policy, not containment.** `code_run_allowlist` holds program names --
`cargo`, `npm`, `node`, `python3`, `make` and the rest of the starter list. It stops a model
reaching for `curl`, `ssh` or `rm` by name, which is worth having. It is not a sandbox, and
for a while this program's own wording implied it was. Every interpreter on that list is a
general-purpose way to execute code: `python3 -c` will read `~/.ssh/id_ed25519` if it is
asked to, `node -e` will open a socket, `cargo` runs `build.rs`, `make` runs whatever the
Makefile says, and the Makefile is a file the model can write. Spawning without a shell
removes shell metacharacters as an attack; it does nothing about any of that.

**`current_dir` is not containment either.** It says where a process starts, not what it may
touch.

**The boundary is the kernel.** `code_sandbox.rs` puts the command in a namespace:

* the host filesystem mounted read-only;
* `$HOME` replaced with an empty tmpfs, so keys, browser profiles, cloud credentials and
  dotfiles are absent rather than merely unwritten;
* the toolchain caches a build genuinely needs (`~/.cargo`, `~/.npm`, `~/.gradle`, ...) bound
  back over that tmpfs, with the credential files that live inside them masked by
  `/dev/null`;
* the nominated project folder bind-mounted read-write, and it is the only writable place;
* user, IPC, PID, UTS and network namespaces of their own -- the network one always, see
  1b;
* the environment cleared and rebuilt from a short list, so an API key Aether1 holds cannot
  be read by a build script.

This is bubblewrap (`bwrap`), which means Linux with bubblewrap installed -- and *working*,
which is not the same question. `detect()` starts `true` inside the real argument list rather
than trusting that the binary exists, because every failure here is environmental: a kernel
with unprivileged user namespaces disabled, a container, an AppArmor policy. One of those is
worth naming, because it is common and it is partial: unsharing the network makes bubblewrap
bring up a loopback interface, and a host that forbids that (a container, a CI runner) fails
the whole spawn. The filesystem half works perfectly there, so that is what happens -- the
box keeps everything it can hold, drops the network namespace, and the Confinement line says
"this machine will not let it cut the network" instead of implying an isolation that is not
there.

**Where there is no sandbox, `run` refuses.** Windows has no implementation yet -- it wants a
restricted token or an AppContainer with an explicit ACL boundary, and until that is written
the honest answer on Windows is the refusal, not a weaker sandbox described in the same
words as a strong one. The refusal says why, and says what the alternative costs. An operator
can set `code_run_unconfined` and run anyway; with that on, a command runs as them, with
everything their account can reach, and both the CLI and the Settings row say so in those
words.

`aether1 code run-unconfined` and the Confinement line in Settings → AETHER CODE both report
what this machine actually does, from the same function, so the two cannot drift.

**Tested adversarially, not asserted.** `code_workspace.rs`'s tests hand an allowlisted
interpreter a hostile argv and then look at the disk: `python3` reading a planted key out of
the home directory, `python3` writing above the workspace, a `make` recipe writing outside
it, a socket to a public address, and Aether1's own environment. On a machine with no
sandbox those same tests assert the other half of the promise -- that `run` refuses and
explains itself.

Note what the write test asserts, because it is the distinction this whole section turns on:
inside the box the write *succeeds*, against a tmpfs, and the command reports success.
Nothing reaches the operator's disk. Containment, not denial.

## 1b. The way out

The network used to be a switch: off, and `npm install` cannot work; on, and the box could
reach anything, including wherever a fetched page told the model to send a copy of the
source tree. Neither is a mode to work in, so it is now a policy.

The box keeps its network namespace in both states. What changes when the operator turns the
network on is that one unix socket is bind-mounted in -- a file, which crosses a network
namespace, rather than a route, which does not. A relay inside (`aether1 --net-relay`, which
is Aether1 re-entering itself and then running the real command) listens on loopback in front
of each socket the box was given, and
`code_proxy.rs`, running outside where the real network is, decides one question per
connection: is this host one the project agreed to?

Three properties follow:

* **Bypassing is not possible.** A program that ignores `HTTPS_PROXY` does not reach the
  internet by ignoring it. There is no route; it reaches nothing.
* **No interception and no certificate.** The decision is taken on the `CONNECT` line, which
  names the host in the clear before TLS begins. Aether1 never terminates TLS, never sees
  inside the tunnel, and installs no certificate anywhere.
* **The question is about a domain, once.** `.aether/policy.json` in the project holds
  `allow` and `deny` lists over a starter set of package registries and source hosts; `deny`
  wins. A refused host is recorded and shown by `aether1 code net` and in Settings, so "the
  build said it could not reach something" and "what did it want" are one question.
* **An unlisted host is asked about, not just refused.** With a HUD open, the proxy holds the
  connection open and raises a card: allow once, allow for this project, or refuse. *Once*
  writes nothing; *for this project* writes the domain into the policy file; *refuse* records
  it. With no HUD open -- the CLI, `--serve` with nobody logged in, the tests -- nothing is
  held and the host is refused at once, with a message that says there was nobody to ask. An
  unanswered card is a refusal too, after 90 seconds. **No operator means no, never maybe.**

  The card is a security control and not a convenience: without it, the way past a refused
  host was to read a 403 out of a build log and type a command, and that friction is what
  makes an operator switch on `code_run_unconfined` -- answering a boundary by removing it.

What this is not: a content filter. An allowed host is allowed entirely -- which is bounded
by the sandbox, since what the command can read is the project folder and nothing else.

Matching is exact or dot-delimited subdomain, so `crates.io` covers `static.crates.io` and
not `crates.io.evil.example`. Credentials in an authority are stripped before the host is
read, because `http://crates.io@evil.example/` goes to the second one.

The end-to-end test is the claim itself: a real command in a real sandbox tries the host
directly and is blocked, then reaches an allowed host through the proxy, with the domain
added between the two runs.

## 1e. The way to the brain

The network namespace that makes the box honest also means the box's `127.0.0.1` is the
box's own. An Ollama or LM Studio server on the operator's loopback is not in it, so a coding
agent running inside the box cannot reach the model that is meant to be driving it. The proxy
is not the answer: it refuses `127.0.0.1` on purpose, because a proxy that allowed loopback
would open every unauthenticated service on the machine rather than this one.

So the model server gets a door of its own, `code_model.rs`, the same shape as the proxy's
and deliberately narrower. A second unix socket is bind-mounted in, a second relay port
listens on loopback inside, and every byte that arrives goes to **one address**, chosen by
Aether1 from its own settings before the box existed. This socket reads nothing. There is no
request line to parse, no host to compare, and nothing a program inside the box can say that
changes where its connection lands.

Three rules keep that address honest, each failing closed:

1. **An endpoint-addressed provider, or no door at all.** Ollama and LM Studio are addressed
   by `llm_endpoint`. The four cloud providers are not, and a tunnel to one of them would be
   an unaudited way off the machine sitting next to the proxy that exists to audit exactly
   that. With Aether1 on a cloud provider there is no socket.
2. **A local address, by name and then again by number.** `local_only::is_local_endpoint`
   judges the setting, which is the boundary the rest of the program already uses. A name is
   not an address, though: `brain.local` passes that check and could answer with a public one,
   so every address the name resolves to is checked with `local_only::is_local_ip` as well,
   and one that is not local refuses the lot.
3. **Only for a command meant to have it.** The socket is bind-mounted only when the caller
   asks for it. `code_workspace::run` -- every command the operator or the companion starts
   -- does not ask: a test suite has no business querying the brain, and a door that opens
   for one caller is one fewer thing to reason about.

The network switch is not involved, which is the point of keeping them apart: an engine that
cannot think with the network off is not much of an offline engine.

What this is not: an authenticated channel. Whatever is inside the box can talk to the model
server as freely as anything else on the operator's machine can, which is what makes rule 3
the one that matters.

The end-to-end test is again the claim itself: a stand-in model server on the host's
loopback, a real command in a real box, and three answers in one run -- the direct
connection refused, the model reached through the socket, and the proxy's port not open, so a
box given one door has not quietly been given both.

## 1f. What the engine keeps

The tmpfs over `$HOME` is why a command in the box leaves nothing behind, which is right for
`cargo test` and wrong for an agent that is supposed to remember what it was doing. An engine
started in the box writes its configuration, its session database and its logs into `$HOME`,
and every run starts from nothing.

So the engine gets one directory of its own, bound in writable, with the four `XDG_*`
variables pointing at it. Verified against opencode 1.19.0: with those set it writes nothing
at all into `$HOME`.

It does **not** live in the project. `<project>/.aether/engine/` would read naturally next to
`policy.json`, and two things rule it out. At `Level::Assistant` the workspace is mounted
read-only, so an engine that cannot write its session database could not run there at all, and
binding one writable hole into a read-only workspace would put an exception in the simplest
level. And a session database is Aether1's state *about* a project rather than a file *of* it:
in the tree it becomes something to gitignore, review in diffs, and explain to collaborators.
So it sits beside the settings database, one directory per project folder, keyed by the
canonical path -- the folder's own name on the front so it is readable, the hash behind it so
two projects called `api` stay apart.

The directory is bound in only for a caller that asks, the same rule the model socket follows.
`code_workspace::run` does not ask, so no command the operator or the companion starts can see
it or keep anything.

The test is the claim: a command writes into `XDG_DATA_HOME` in one box, a second box is
built, and what the first wrote is still there -- and the same two runs without the directory
find nothing, so the test fails if the bind ever stops mattering rather than passing for the
wrong reason.

## 1a. Putting it back

Confinement settles what the agent can reach and not what it can ruin inside the folder it is
*meant* to reach. The old answer there was a table of refused `git` subcommands -- no
`reset`, no `clean` -- which stopped being enforceable when the sandbox got a shell, because
a shell can run git. So the guarantee changed from "it cannot destroy your work" to "whatever
it does, you can put it back", which is both true and stronger.

`code_checkpoint.rs` commits the entire working tree -- tracked, untracked, staged and
unstaged -- to a ref under `refs/aether1/checkpoints/` before the first change of a session,
built through a temporary index so nothing is staged and neither HEAD nor any branch moves.
`aether1 code revert` restores additively: what the checkpoint held comes back, what has
appeared since is left alone and listed. A workspace that is not a git repository gets no
checkpoint and is told so rather than quietly going unprotected.

The tests take a repository with uncommitted and untracked work, do the worst a shell could
do to it -- overwrite, delete, `git reset --hard` -- and assert every byte comes back.

## 1c. How much of the machine one project gets

Everything above describes a box. This describes how big it is for a given project, and it is
one answer rather than a stream of prompts. `.aether/policy.json` in the workspace records a
level:

| | The project folder | Other folders | Network | Commands |
|---|---|---|---|---|
| Assistant | read | read, where named | through the proxy | in the sandbox |
| Developer | read and write | read, where named | through the proxy | in the sandbox |
| Agent | read and write | as named, read or write | through the proxy | in the sandbox |
| Unrestricted | read and write | everything you can reach | anything | as you |

Developer is what a project gets when its file says nothing. The level is not enforcement of
its own: it writes `code_perm_edit`, `code_perm_run`, `code_run_network` and
`code_run_unconfined`, and it decides the mounts the sandbox is built with — the workspace is
`--ro-bind` at Assistant, and a folder named with `aether1 code share` is bound read-only
unless the level is Agent or above and the entry asked for write. Enforcement is the same
bubblewrap invocation as everything else in section 1.

Two limits worth stating plainly. **Unrestricted is not a level of the sandbox, it is the
absence of one** — it sets `code_run_unconfined`, and a command then runs as the operator with
everything their account can reach. And **a shared folder is genuinely shared**: a read-only
mount is read-only against the kernel, but anything the project can read at Agent level it can
also send anywhere the proxy allows.

## 1d. Reading the answer back

Six things decide what AETHER CODE may do, and they can outrank each other: five grants in
`code_perms`, the four switches a level writes, the project's domain and folder lists,
local-only mode, `AETHER1_LOCAL_ONLY` in the environment, and whether this machine can
confine a command at all. A switch is therefore not an outcome. `aether1 code perms` prints
`internet  ON` on a machine in local-only mode, where every fetch is refused before the URL
is parsed, and it prints `run  ON` on a machine with no usable bubblewrap, where every
command is refused for a reason no switch will move.

`code_effective.rs` answers the question the switches cannot: for each capability, what will
happen and **which of those answers decided it**. It is read-only and it decides nothing —
every verdict is read from the module that owns it, so the report cannot become a second
policy that drifts from the first. Three surfaces: `aether1 code effective`,
`GET /api/code/effective`, and the card above the switches in Settings → Permissions.

Naming the layer is the part that matters. "Commands are refused" sends an operator to a
switch that is already on; "Commands are refused — this machine" tells them to install
bubblewrap or to choose Unrestricted deliberately. The layers the operator cannot change
from Settings (`machine`, `environment`, `no-workspace`) are marked as such.

The report also carries the one contradiction this design can produce: a level is a name for
a set of switches, so an operator who moves one by hand leaves the file claiming a level the
switches no longer mean. `code_policy::effective` has always noticed this; the card is where
it is now said.

## 2. What AETHER CODE may change without a sandbox

`edit_file` and `create_file` do not spawn anything, so they are guarded in-process instead:
one nominated folder, paths canonicalised before they are judged (the parent when the file
does not exist yet, so a symlink out of the project resolves to where it really goes and is
refused), `fs_guard`'s denied names and home-directory rule checked as well rather than
instead, and no delete, rename or move at all. Both grants default off.

What used to be the known limit here -- resolve, check, then hand the same string back to the
operating system to walk again -- is closed on Unix. `code_openat` opens a file by walking
**down from the project folder's own descriptor**: each directory below it is opened with
`openat` from the handle above rather than by name from `/`, so swapping or renaming a
component after it was opened cannot change where the next step happens, and every one of
those opens carries `O_NOFOLLOW`, so a link appearing anywhere on the way is an error naming
the component. `create_file` makes its directories the same way, one `mkdirat` per step,
because `create_dir_all` would have followed a link standing in for one of them. Containment
stops being a judgement about a string and becomes a property of how the file was opened;
there is no second walk left to lose the argument.

A link that stays inside the project still works: `resolve` follows it, checks where it lands,
and hands the walk the real file.

Two things worth stating. `O_NOFOLLOW` with `O_DIRECTORY` reports `ENOTDIR` rather than
`ELOOP` on Linux for a link to a directory, so the code asks the filesystem whether the step
is a link instead of inferring it from the errno -- otherwise the one case this exists to catch
would be reported as "not a directory". And **Windows is not covered**: there is no `openat`,
the equivalent is a different piece of work, and there the path is checked and then resolved
again with the old gap intact. `aether1 code workspace` says which of the two this machine
does, rather than leaving an operator to assume the better one.

## 3. The terminal

Nothing a model can call reaches `terminal.rs`. A command that would change something outside
the workspace is *typed* into the operator's terminal without a newline, and their Return key
is the whole consent model. `scripts/check_terminal_isolation.sh` enforces the isolation in
CI.

## 4. `gh`

Whitelisted by `(command, verb)` pair, on the rule that no argument to a listed pair can
change anything -- so `repo clone`, `run download`, `pr checkout`, `browse` and `auth token`
are all out, read-only or not. `gh api` is judged by its method and by the flags that imply a
body, because its verb is a flag rather than a subcommand. Fail closed: a pair this table has
not heard of is refused.

## 5. The served HUD: loopback and LAN

Loopback by default (`127.0.0.1:8378`); `--lan` is an explicit opt-in that binds `0.0.0.0`,
switches on TLS, and puts the whole router behind authentication. A 12-word BIP-39 pairing
phrase, stored hashed and compared in constant time, is exchanged at `/api/pair` for a
per-device token; devices are revocable individually, failed attempts are rate-limited per
IP, and the certificate fingerprint is printed for the operator to check.

**Loopback has a key too.** It used to have none, on the reasoning that reaching
`127.0.0.1` already meant being on this machine. True, and not enough: every program on the
machine is on it, and a request with no `Origin` header passed the check against other sites'
pages, so any local program could `POST /api/settings` as the owner -- `code_run_unconfined`
included, which switches the coding sandbox off. So loopback now goes through the same
`require_lan_token` middleware as `--lan`, with the same socket tickets, and with one device
behind it: this computer, the owner's (`serve_auth::load_local`). Its key is 32 random bytes
kept as itself in `backend/serve_local_token`, mode 0600, and answered to by
`backend/serve_local_device.json` -- a file of its own, never `serve_devices.json`, so the key
is no way in over `--lan`. A key that does not match its device file is replaced, not
trusted. Nothing pairs with loopback: `/api/pair` is not mounted there.

A browser gets the key from `backend/serve_local_open.html`, which `start.sh` opens: a page
with no script that redirects to `http://localhost:8378/#aether1-key=<key>`. A fragment is
never sent to a server, opening a file keeps the key out of the process list where a command
line with an address in it would be, and `lan-auth.js` stores the key and strips it from the
address before anything else runs. All three files are on `fs_guard`'s denied names, and the
coding sandbox's view of `backend/` is an empty tmpfs.

On loopback, a write (anything but GET, HEAD and OPTIONS) with no `Origin` is also refused
(`server::unsigned_write`). Every browser sends an Origin on a write, so the HUD is untouched;
a script has to send `Origin: http://localhost:8378` as well as the key. That is a speed bump,
not a lock -- a program can set any header it likes -- and the key is what actually stops one.
`--lan` is exempt, because its paired peers are AETHER1 instances that send no Origin.

Two consequences worth stating rather than discovering:

* **The phrase is a standing credential.** Anyone who knows it can pair a new device until it
  is rotated, and revoking a device does not revoke the phrase. `aether1 pair` rotates it and
  clears every device.
* **A WebSocket is opened with a single-use ticket, not with the device token.** A browser's
  `WebSocket` constructor cannot send an `Authorization` header, but its second argument
  becomes `Sec-WebSocket-Protocol`, which is the one handshake header a page can set. So the
  credential in a handshake is whatever rides there, and the question is what it is worth to
  whoever reads it later. `POST /api/ws-ticket`, behind the ordinary token wall, returns 32
  bytes of randomness that open **one** socket within **one minute**; only its SHA-256 is
  held, in memory, and the middleware consumes it before upgrading. A client offers
  `aether1.ticket.<ticket>` alongside a plain `aether1`, and the server selects the plain
  one, so the credential travels in one direction and never comes back.

  This went through three forms, and the reasoning is the useful part. `?token=` was wrong
  because a URL is the part of a request that gets written down -- access logs record the
  request line, so do reverse proxies and their error pages. Moving it to the subprotocol
  header helped but did not settle it, because logging request headers is a checkbox on
  everything that proxies, and what was being written down was the credential for every other
  request that device makes, good until `aether1 revoke`. A ticket settles it by making the
  logged thing worthless rather than by hiding it better: replay the handshake and the answer
  is 401, because the first socket spent it.

  A device token offered in a handshake is now refused outright, with a refusal that says to
  fetch a ticket -- not counted against the attempt limiter, since a stale tab is a client
  version, not a guess. A wrong or replayed ticket **is** counted. `?token=` and `?ticket=`
  are not read at all.

`discovery.rs` announces over DNS-SD, which anyone on the network can impersonate: a machine
that answers in another's name appears in the scan list beside the real thing, and the name
on the row proves nothing. The certificate does, so **a pairing credential is bound to the
certificate of the machine it is for** and the credential itself never travels.

What is sent is `HKDF(ikm = SHA-256 of the credential, salt = the fingerprint of the
certificate on the other end of this TLS connection, info = "aether1 pairing credential
binding v1")`, computed in `serve_auth::bind_to_certificate`. The hash is the input rather
than the credential because it is the one form both ends hold: the pairing machine derives
it from the phrase it was given, and the server has had it on disk since the phrase was
minted. So nothing on disk changed shape for this, and the fingerprint is a salt rather than
a second secret -- a leaked `serve_token.hash` still hands out nothing usable.

The consequence is that an impostor collects a proof salted with *its own* certificate, which
the machine it was impersonating cannot accept. Making a proof the real machine would accept
needs the phrase, which never leaves the machine it was typed on.

Three things follow from that:

* **The standing phrase is no longer accepted in the clear at `/api/pair`.** A correct phrase
  sent that way is refused in words that say where a phrase does work, rather than as
  "wrong".
* **A one-time code still is**, because a browser cannot see which certificate it reached and
  a code is the far smaller prize: single use, ten minutes, and alive only while the operator
  is deliberately pairing. The browser gate (`frontend/js/lan-auth.js`) asks for a code.
* **The fingerprint is put in front of the operator either way.** `GET /api/pair` reports it,
  the pairing box in Network & Remote shows the one read from the handshake and will not pair
  until the operator says it matches, the serving machine shows its own in the same pane and
  prints it at startup, and the fingerprint the operator accepted is re-checked at the moment
  of pairing so a machine that swaps certificates in between is refused rather than pinned.

A PAKE (SPAKE2) is still the stronger answer and is not written yet. What binding does not
do is protect a phrase disclosed some other way -- read off a screen, pasted into a message --
and it is only as good as the certificate's privacy: a machine whose `serve_key.pem` has been
taken can make proofs for its own certificate, which is already true of everything else that
key protects. The HMAC and HKDF are hand-rolled over `sha2` and held to the RFC 4231 and
RFC 5869 test vectors in `serve_auth`'s tests; the end-to-end refusal is
`peers::tests::a_proof_collected_by_an_impostor_is_refused_by_the_real_server`, which needs a
real `--serve --lan` and so is `#[ignore]`d.

## 6. Leaving the machine

Local-only mode is enforced at the network boundary rather than in the UI: the update check,
the cloud providers, cloud speech and model downloads each refuse.

There is one place that decision is made. `net::require_online` (`src/net.rs`) owns it, and
`net::get`/`net::post` are the only way to build an outbound request: a subsystem that wants
the network has to ask for a request, and asking for one is passing the check. There is no
second way, because `scripts/check_egress_gate.sh` fails the build if ureq's request verbs
appear in any file but that one, if a second HTTP client is added to the manifest, if no
entry point loads the policy, or if the gate stops consulting the setting. Previously each
subsystem asked `local_only::enabled()` for itself across nineteen call sites, all of them
correct, and the twentieth was the one that could forget silently.

The gate keeps the local/remote distinction rather than flattening it: a request to loopback
or to a private address is allowed whatever the mode says, because reaching a model server
on this machine or on the LAN is the point of the platform. That judgement is
`local_only::is_local_endpoint`, made on the URL rather than on the provider's name, so an
"Ollama" endpoint pointing at a rented box is still outbound traffic. The gate is handed the
settings database once in `build_llm_engine` -- the one path the native app, `--serve` and
every CLI subcommand share -- and reads the setting fresh at each decision, so switching the
mode in Settings takes effect mid-session. Before that install has run it refuses anything
not provably local, which is the direction worth failing in; `aether1 doctor` reports whether
it has.

## 6a. What a stray string can do

Everything above is about what the agent and the network may reach. This is about the
window itself, and it exists because the answer used to be "anything".

A script running in the HUD reaches every `#[tauri::command]` the program has -- the
consent queue, the domain policy, the device list -- because `withGlobalTauri` puts the
handle in the page. So the question is whether a string can ever become a script, and the
honest answer in September was that nothing stopped it except every rendering path
happening to escape correctly. Two of them did not: a model name from whatever answered a
probe on loopback, and a release tag, both interpolated into `innerHTML`
(`docs/SECURITY_AUDIT_S4.md`).

Escaping is still the defence. The policy is what makes the next slip survivable:
`script-src 'self'` and `style-src 'self'` with **no inline exception at all**, so markup
that gets into a page cannot run, whatever put it there. Everything else in it is a source
something actually needs -- Tauri's asset protocol for images and clips, its IPC protocol
because `invoke` is a `fetch`, and `localhost:8378` because inside the desktop shell the
page's origin is `tauri://localhost` while the API is this server, so every request the HUD
makes is cross-origin.

The part worth stating rather than discovering: **the frontend is served twice**, over
Tauri's asset protocol and over the HTTP server, and only the first applies the configured
policy or hashes inline scripts at build time. A policy on one of them is a policy on
neither, so `server.rs` sets the same header on its own responses, and
`scripts/check_csp.sh` fails the build if the two copies drift, if either grows an
`unsafe-inline`, or if any page gains an inline `<script>`, `<style>` or handler attribute.
That last one is the subtle break: it would keep working in the desktop shell and fail in
the LAN browser, on somebody else's machine rather than the author's.

`withGlobalTauri` stays on. Turning it off was considered and is not worth it: it would
rewrite 56 call sites across the frontend to remove a handle that is only reachable by a
script, and no script runs now without the policy already having failed.

## 7. Updates

A release bundle is verified before it is trusted: the asset is matched, its `.minisig`
fetched, and the download streamed through a verifier against a public key compiled into the
binary. Verification failure deletes the file. An unsigned asset is never offered on the
release path. A development checkout updates itself by `git pull --ff-only` instead, which is
a different trust decision and a deliberate one.

## Still open

Listed here rather than implied by silence:

* Windows confinement for `run` (section 1).
* The same `openat` discipline on Windows, where `edit_file` and `create_file` still
  resolve a path twice (section 2).
* A prominent statement of what the pairing phrase is -- it is a standing credential, and
  the interface does not say so where an operator is reading it (section 5).
* A PAKE for pairing. A spoofed announcement can no longer collect a usable phrase --
  credentials are bound to the certificate they are sent to (section 5) -- but SPAKE2 would
  remove the one-time code's remaining exposure in a browser, where no fingerprint can be
  checked, and the need to compare a fingerprint by eye at all (section 5).
* The companion's reads are still resolve-then-open. `tools/fs_guard.rs` canonicalizes
  before it judges, which is the right order, but the `openat` discipline of section 2 was
  never extended to it, so a read can in principle be raced the way a write once could.
* Finishing the audit of `tools/`, `vault/`, the LLM prompt/tool boundary and the Tauri
  capability set, where prompt injection and tool confusion are the next class of issue.
  The first pass is `docs/SECURITY_AUDIT_S4.md`: it found and fixed two places where text
  from off this machine was rendered as HTML, labelled tool results as data rather than as
  the operator talking, and left the vault, the native tool-call path and `llm/providers.rs`
  unexamined.

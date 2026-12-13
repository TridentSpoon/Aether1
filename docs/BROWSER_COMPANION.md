# The browser companion

Aurora working on the web in a browser window that is visibly hers, on sites behind the
operator's logins, while they watch and can take over or stop her. On 2026-12-12 Trident
said to start building it; the first version is in `src-tauri/src/browser/` and
`src-tauri/src/tools/browser.rs`.

## Decided

**2026-12-12, Trident: a separate browser that Aether1 starts and controls itself.** Not an
extension in his everyday Chrome.

What that choice means for the build:

* **Aether1 owns the browser as a child process**, the way `background_services.rs` owns
  Ollama: started when the companion is needed, stopped when it is done, and never a browser
  someone else started.
* **It is driven over the Chrome DevTools Protocol on a pipe, not a port.** Chromium's
  `--remote-debugging-pipe` gives the controlling channel to the parent process alone.
  `--remote-debugging-port` would put a socket on loopback that any program on the machine
  could attach to and drive the browser with his logins, which is the same kind of hole as the
  open loopback settings write below. The port form is not an option.
* **No `chrome.debugger` permission is involved.** That permission is how an *extension*
  reaches the DevTools Protocol, and Chrome shows it as a large warning on the browser that
  carries it. With Aether1 driving its own browser directly, the protocol comes with no
  extension, no permission and no warning, and the iframe and shadow DOM reach that made the
  permission attractive is there from the start.
* **Its own profile, in Aether1's data directory.** It does not import cookies or passwords
  from his everyday browser. He signs in once, inside her window, to each site he wants her to
  use. `fs_guard` must deny that profile directory to every read tool, as it already denies the
  everyday browsers' profiles.
* **Aurora gets a fixed operation set, not the protocol.** Accessibility snapshot with stable
  refs, click by ref, type, fill, scroll, navigate, tabs, screenshot. Not arbitrary page script
  and not raw protocol calls: those would be the machine with his logins attached, under a
  friendly name.
* **Per-site consent through the existing card path**, remembered and revocable, and page text
  from a logged-in site is treated as untrusted input carrying his authority.

## Before it is built

The plan has always been to close the loopback settings write first: `aether1 --serve` on
`127.0.0.1:8378` took any request that carried no `Origin` header, with no token, and
`/api/settings` can turn the coding sandbox off (`code_run_unconfined`).

Two different exposures, kept apart because they have different fixes:

* **Another program on this machine.** curl, a script, anything that sends no `Origin`.
  **Closed 2026-12-12 (#345), Trident's choice:** loopback now asks for this computer's key
  through the same token gate as `--lan`, and refuses a write with no `Origin` as well. See
  `docs/SECURITY_MODEL.md` §5.
* **Aurora's own browser.** A page on another site cannot do it: a browser sends `Origin` on
  every POST, and `refuse_foreign_pages` turns away any origin that is not this server or the
  desktop shell. But if Aurora is steered (by page text, say) into opening
  `http://localhost:8378` in her own window, that page *is* this server, its requests are
  same-origin, and they pass as the owner. So her browser must not be able to open this
  machine's own addresses at all, whatever fix is chosen for the first exposure.

The second is built into the companion: see "How the first version keeps her off this
machine" below.

## The first version

**Built:**

* `browser::binary` finds a Chromium-family browser that is already installed (Chromium,
  Chrome, Brave, Edge), or the one `AETHER1_BROWSER` names. Nothing is downloaded.
* `browser::spawn` starts it with `--remote-debugging-pipe` on descriptors 3 and 4 and its
  own `--user-data-dir` (`companion-browser-profile` in the data directory, denied to every
  read tool by `fs_guard`). Downloads are turned off. It closes when Aether1 exits.
* One tool, `browser`, with twelve actions: open, go, look, click, type, fill, scroll, tabs,
  switch_tab, new_tab, screenshot, close. `look` is the accessibility tree with a reference
  on each thing she can act on (`e512`, the element's backend node id, so it stays the same
  between looks). Click is a real mouse event at the element's centre, typing is
  `Input.insertText`. No action runs script on a page or sends a protocol command of her
  choosing.
* Per-site consent. The tool is mutating and can never be always-allowed as a whole, so every
  call is a card, except on a site on the operator's list. The band in the HUD has *Let her
  use this site* and *Ask me on this site*; the list is the setting
  `browser_companion_sites`, which nothing Aurora can call writes. Allowing `example.com`
  covers `mail.example.com`. Only the owner's own conversations use the list: the browser
  holds the owner's logins, so a household member's turn gets a card every time.
* The band: shown while her window is open, with the site she is on, *Take over* (she is
  refused until it is handed back), *Stop*, and the site button above. Over `--serve` it is
  only shown to someone who may approve.
* Page text is marked as written by the page, not the operator, at the top of every `look`.
* Local-only mode and the web tools switch both stop it, as they stop `fetch_url`.

**How the first version keeps her off this machine.** Every page, frame and worker the
browser opens is attached with `waitForDebuggerOnStart`, and request interception is turned
on before it is let go, so every request it makes is checked by `browser::guard` first:
http and https only, nothing on loopback, the private or link-local ranges, `localhost`,
`.local` or a bare name, and nothing whose name resolves to one of those. A refused request
fails as blocked; a refused address Aurora asked for is refused with the reason. With
local-only mode on, every request fails.

**Not yet:**

* Windows. The pipe is two inherited file descriptors on Linux and macOS; on Windows it is
  handles passed another way, and the action says so instead of starting.
* Driven for real. The pipe, the guard, the page reader and the tool are unit-tested against
  a fake browser on the other end of the pipe; no real Chromium was available where it was
  built. The first real run is on the operator's machine, on one site behind a login.
* Frames from another site (out-of-process iframes) are guarded but not read by `look`.
* A service worker's own requests may not pass the interception; Chromium's own Private
  Network Access rules are what stand behind that.
* A name that answers with a public address when checked and a local one a moment later can
  slip between the two lookups. Since #345 such a page would still need this computer's key.

## Still open

* Which browser binary: a Chromium the operator already has, or one Aether1 downloads with a
  progress bar the way it installs Graft. Ego Lite, the browser this was modelled on, does not
  run on Linux.
* Whether her browser should also be kept off the rest of the local network (a router's
  page, a NAS) or only off this machine. The first version keeps her off all of it.

# The browser companion

Aurora working on the web in a browser window that is visibly hers, on sites behind the
operator's logins, while he watches and can take over or stop her. Designed; on
2026-12-12 Trident said to start building it.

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

The second still has to be built into the companion itself, and is part of its first version.

## Still open

* Which browser binary: a Chromium the operator already has, or one Aether1 downloads with a
  progress bar the way it installs Graft. Ego Lite, the browser this was modelled on, does not
  run on Linux.
* The first version is meant to be small: the window, the band with *Take over* and *Stop*,
  the operation set, and one site behind a login, driven for real.

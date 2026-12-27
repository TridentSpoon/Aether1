// Where the companion is allowed to look.
//
// Every filesystem tool resolves its argument through here first. The rules are
// deliberately blunt, because a subtle access-control policy is one nobody can hold in
// their head while reading a tool's source:
//
//   1. Resolve the path fully -- symlinks included -- before deciding anything. Judging a
//      path by its spelling is how `~/notes/../.ssh/id_rsa` and a symlink pointing at
//      /etc/shadow get through.
//   2. It must sit under an allowed root.
//   3. Unless it matches a denied pattern, which wins over any allowed root.
//
// Read-only is assumed throughout: nothing here grants write access, because nothing can
// write yet. When mutating tools arrive they get their own, narrower resolver rather than
// widening this one.

use std::path::{Path, PathBuf};

use crate::paths;

/// Roots the companion may read from. Everything else on the disk is invisible to it --
/// no /root, no other users' home directories, no arbitrary system paths.
///
/// The Windows entries are three named directories, not `C:\Windows`. The whole system
/// directory is not the counterpart of `/etc` and `/var/log`; these three are:
/// `System32\winevt\Logs` holds the event logs (which is what "check the event viewer"
/// actually means), `System32\drivers\etc` holds hosts and the services table, and
/// `Windows\Logs` holds setup and servicing logs. The registry hives next door in
/// `System32\config` are not included, and are denied outright below in case a link ever
/// leads there.
///
/// **Not the home directory, for a turn spoken by anybody but the owner.** The home
/// directory is the owner's: their vault, their documents, and the folder the database sits
/// in. A member's or a shared screen's turn (`crate::spaces`) reads its own vault in its
/// place, so "read ~/Aether1Vault/profile.md" asked from a child's phone is outside the
/// paths it may read rather than a tour of the owner's memory. The system roots below are
/// the machine's, not the owner's, and stay readable to everybody: "why is the wifi slow"
/// is a fair question from anyone in the house.
fn allowed_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(theirs) = crate::spaces::fenced_vault() {
        roots.push(theirs);
    } else if let Some(home) = paths::home_dir() {
        roots.push(home);
    }
    if cfg!(unix) {
        roots.push(PathBuf::from("/etc"));
        roots.push(PathBuf::from("/proc"));
        roots.push(PathBuf::from("/var/log"));
        // Where the unit files actually live. /etc/systemd holds only the operator's
        // overrides, so without these three "what services does this machine have" is a
        // question the diagnostic persona cannot answer. All three are service definitions
        // and runtime state -- no credentials, and the deny list still applies inside them.
        roots.push(PathBuf::from("/lib/systemd"));
        roots.push(PathBuf::from("/usr/lib/systemd"));
        roots.push(PathBuf::from("/run/systemd"));
    }
    if let Some(system_root) = paths::system_root() {
        roots.push(system_root.join("System32").join("winevt").join("Logs"));
        roots.push(system_root.join("System32").join("drivers").join("etc"));
        roots.push(system_root.join("Logs"));
    }
    roots
}

/// A root as it will be compared against a canonicalized path.
///
/// Canonicalizing both sides is not cosmetic on Windows: `fs::canonicalize` returns a
/// verbatim path (`\\?\C:\Users\...`), whose prefix component is a different thing from
/// the `C:\Users\...` a root is spelled with, and `Path::starts_with` compares components
/// -- so an uncanonicalized root matches nothing at all over there. A root that cannot be
/// canonicalized (it does not exist on this machine) falls back to itself, which simply
/// fails to match, and never widens anything.
fn comparable_root(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

/// Path fragments that are refused wherever they appear, allowed root or not. Secrets the
/// operator would not expect a chat message to be able to extract, plus Aether1's own
/// database -- the companion reading its own memory file byte by byte is not a feature.
///
/// Matched against a lowercased, forward-slashed rendering of the path (see
/// paths::comparable), so these entries hold on Windows too.
const DENIED_FRAGMENTS: &[&str] = &[
    "/.ssh/",
    "/.gnupg/",
    "/.aws/",
    "/.azure/",
    "/.config/gh/",
    "/.docker/config.json",
    "/.netrc",
    // Where the other command-line tools keep the tokens they log in with, the desktop's
    // own keyring and password store, and browser profiles -- saved logins and live
    // session cookies both.
    "/.kube/",
    "/.config/gcloud/",
    "/.terraform.d/",
    "/.cargo/credentials",
    "/.password-store/",
    "/.local/share/keyrings/",
    "/.mozilla/",
    "/.config/google-chrome/",
    "/.config/chromium/",
    "/.config/bravesoftware/",
    "/.config/microsoft-edge/",
    // The same stores in their Windows and macOS spellings. Home is an allowed read root on
    // all three, and `paths::comparable` lower-cases and forward-slashes the path, so a
    // Linux-only entry matches nothing over there -- "read my Chrome cookies" would have
    // been one sentence away on a machine whose operator believes it is covered.
    "/appdata/local/google/chrome/user data/",
    "/appdata/local/chromium/user data/",
    "/appdata/local/microsoft/edge/user data/",
    "/appdata/local/bravesoftware/",
    "/appdata/roaming/mozilla/",
    "/appdata/roaming/gcloud/",
    "/library/application support/google/chrome/",
    "/library/application support/chromium/",
    "/library/application support/microsoft edge/",
    "/library/application support/bravesoftware/",
    "/library/application support/firefox/",
    "/library/application support/com.apple.sharedfilelist/",
    "/library/keychains/",
    "/library/cookies/",
    // Aurora's own browser profile (src/browser), which holds whatever the operator signs
    // in to inside her window.
    "/companion-browser-profile/",
    "/etc/shadow",
    "/etc/gshadow",
    "/etc/sudoers",
    "/aether1_memory.db",
    // Windows: the DPAPI master keys that protect saved credentials, and the user's
    // registry hive, which holds a great deal more than it looks like it does.
    "/system32/config/",
    "/appdata/roaming/microsoft/protect/",
    "/appdata/roaming/microsoft/credentials/",
    "/appdata/local/microsoft/credentials/",
    "/ntuser.dat",
];

/// File names that are refused outright, anywhere.
///
/// The shell history files are here for a reason worth writing down. A history file is a
/// verbatim record of every command its owner typed, and people type secrets into commands
/// -- an API key on a `curl` line, a password after `mysql -p`, a token exported into the
/// environment. It reads as an ordinary dotfile in the home directory, which is an allowed
/// root, so without this entry "read ~/.bash_history" is a single well-phrased sentence
/// away from the last thousand things the operator did on this machine.
///
/// It became urgent with the built-in terminal (see src/terminal.rs). Before that, a
/// history file was something an operator produced in some other application; now Aether1
/// itself is the thing generating it, and a terminal the companion provably cannot reach
/// would be a hollow promise if it could read the transcript afterwards. The shell is not
/// asked to stop keeping history -- that is the operator's own tool working the way they
/// set it up -- the file is simply not Aether1's to read.
const DENIED_NAMES: &[&str] = &[
    ".env",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    "fish_history",
    // Aether1's own: the pairing token and code, the paired devices and machines (whose
    // tokens are in the clear), the TLS key, and the GitHub token when there is no keychain.
    "serve_token.hash",
    "serve_devices.json",
    "serve_pair_code.json",
    "serve_peers.json",
    "serve_key.pem",
    // This computer's key for the loopback server, stored as itself, the device file that
    // answers to it, and the page that carries it to a browser.
    "serve_local_token",
    "serve_local_device.json",
    "serve_local_open.html",
    "github_token",
    "id_rsa",
    "id_ed25519",
    ".netrc",
    ".pgpass",
    "ntuser.dat",
    ".bash_history",
    ".zsh_history",
    ".sh_history",
    ".history",
    ".zhistory",
    ".python_history",
    ".node_repl_history",
    ".psql_history",
    ".mysql_history",
    ".sqlite_history",
    ".lesshst",
    "consolehost_history.txt",
];

/// Whether `path` is on the list of paths that are never read or written, judged by its
/// spelling alone. For a caller that has already resolved the path and has to check a
/// part of it that does not exist yet.
pub fn off_limits(path: &Path) -> bool {
    denied(path)
}

fn denied(path: &Path) -> bool {
    // A trailing slash so "/.ssh/" matches the directory itself as well as its contents.
    let as_text = format!("{}/", paths::comparable(path));
    if DENIED_FRAGMENTS
        .iter()
        .any(|fragment| as_text.contains(fragment))
    {
        return true;
    }
    path.file_name()
        .map(|name| {
            // Case-insensitively: Windows filesystems are, and "ID_RSA" is the same key.
            let name = name.to_string_lossy().to_lowercase();
            DENIED_NAMES.iter().any(|denied| name == *denied)
                || env_file(&name)
                // A password database is a password database under any name.
                || name.ends_with(".kdbx")
                // The environment a process was started with, which is where its API keys
                // are -- Aether1's own included. The rest of /proc is how the diagnostic
                // persona sees the machine and stays readable.
                || (name == "environ" && as_text.starts_with("/proc/"))
                // And the command line it was started with, for the same reason: a key
                // passed as `--api-key=...` is in it. Only a process's own -- the kernel's
                // boot line at /proc/cmdline holds no secrets and is a fair question.
                || (name == "cmdline"
                    && as_text.starts_with("/proc/")
                    && as_text != "/proc/cmdline/")
        })
        .unwrap_or(false)
}

/// Whether a lower-cased file name is a `.env` in one of its per-environment spellings.
///
/// `.env.local` and `.env.production` hold the same secrets `.env` does. The templates a
/// repository checks in to show which variables exist hold none, and are what someone
/// asking "what does this project need set" wants read.
///
/// Only the names that say "this is not where the values are". `.env.dist` and
/// `.env.defaults` are not among them: both are commonly the file real values are kept
/// in, and the exemption is keyed on the name, not on anything about the contents.
///
/// `.env.schema` is the fourth, and it is the one that is not keyed on the name alone: it
/// is an `@env-spec` schema, which declares for each variable whether it is sensitive, and
/// [`super::env_spec`] withholds the value of every item the file itself marks. See that
/// module for why the schema is worth reading and why the name is not what is trusted.
fn env_file(name: &str) -> bool {
    name.strip_prefix(".env.")
        .is_some_and(|_| !super::env_spec::readable_env_file(name))
}

/// Files that run by themselves later: shell start-up files, things the desktop or systemd
/// starts at login, git hooks and git settings, and a skill's instructions.
///
/// Git settings are here because they are the same act as a hook. An alias starting with
/// `!`, `core.pager`, `core.editor` and a `filter.*.clean` command all run a shell command
/// the next time the operator types `git`, and a coding companion's operator types `git`
/// constantly. `.gitattributes` is what switches such a filter on for a file.
const RUNS_LATER_NAMES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".profile",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".xprofile",
    ".xinitrc",
    ".xsessionrc",
    ".pam_environment",
    ".gitconfig",
    ".gitattributes",
    "skill.md",
];

const RUNS_LATER_FRAGMENTS: &[&str] = &[
    "/.config/autostart/",
    "/.config/systemd/user/",
    "/.config/environment.d/",
    "/.config/fish/",
    "/.git/hooks/",
    "/.git/config/",
    "/.git/info/attributes/",
    "/.config/git/config/",
    "/.config/git/attributes/",
    // A `.desktop` file here is a launcher the desktop runs when it is clicked or opened
    // as a file's handler, with whatever `Exec=` line it says.
    "/.local/share/applications/",
    "/start menu/programs/startup/",
];

/// Why a write to this path is put to the operator every time, or None for an ordinary file.
///
/// "Always allow write_file" is the operator agreeing that files in their home may be
/// written without a card each time. It was not them agreeing that something may be
/// arranged to run at their next login, or to instruct every later conversation -- a write
/// to one of these is a different act from a write to a notes file, even though it is the
/// same tool. So these are shown, whatever the always-allow list says.
pub fn runs_later(path: &Path) -> Option<&'static str> {
    let as_text = format!("{}/", paths::comparable(path));
    let named = path.file_name().is_some_and(|name| {
        let name = name.to_string_lossy().to_lowercase();
        RUNS_LATER_NAMES.contains(&name.as_str())
    });
    (named
        || RUNS_LATER_FRAGMENTS
            .iter()
            .any(|fragment| as_text.contains(fragment)))
    .then_some(
        "This file runs or is obeyed by itself later (a shell start-up file, a login or \
         service entry, a launcher, a git hook or git setting, or a skill), so it is asked \
         about every time, even with always-allow on.",
    )
}

/// Resolves `path` for reading, or explains why it can't be read. The error text reaches
/// the model (and the operator's action log), so it says which rule was hit rather than a
/// bare refusal -- a model told only "denied" tends to try again with a variation.
pub fn resolve_readable(path: &str) -> Result<PathBuf, String> {
    let expanded = paths::expand_home(path);

    // canonicalize resolves symlinks and `..`, and requires the path to exist -- both are
    // what make the containment check below meaningful.
    let resolved = expanded
        .canonicalize()
        .map_err(|e| format!("cannot access {}: {e}", expanded.display()))?;

    if denied(&resolved) {
        return Err(format!(
            "{} is off limits: it matches Aether1's list of paths that are never read (credentials, keys, and Aether1's own database)",
            resolved.display()
        ));
    }

    let roots = allowed_roots();
    if !roots
        .iter()
        .any(|root| resolved.starts_with(comparable_root(root)))
    {
        let readable: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
        return Err(format!(
            "{} is outside the paths Aether1 may read ({})",
            resolved.display(),
            readable.join(", ")
        ));
    }

    Ok(resolved)
}

/// Resolves `path` for writing, or explains why it can't be written.
///
/// Deliberately much narrower than reading. Reading /etc tells the companion how the
/// machine is configured; writing there changes how it boots. So writes are confined to
/// the operator's home directory, and the file's *parent* is what gets canonicalized --
/// the file itself may not exist yet, and a resolver that required it to exist could not
/// create anything.
fn writable_area() -> Result<(PathBuf, PathBuf, &'static str), String> {
    // Fenced, outside the owner's space, to the one folder that turn may change: its own
    // vault. See `allowed_roots` for why the home directory is not that folder.
    match crate::spaces::fenced_vault() {
        Some(theirs) => {
            let root = comparable_root(&theirs);
            Ok((
                theirs,
                root,
                "and a member's companion only writes in their own notes",
            ))
        }
        None => {
            let Some(home) = paths::home_dir() else {
                return Err(
                    "no home directory could be found (neither HOME nor USERPROFILE is set)"
                        .to_string(),
                );
            };
            let root = comparable_root(&home);
            Ok((
                home,
                root,
                "and Aether1 only writes inside the operator's home directory",
            ))
        }
    }
}

fn check_existing_writable_target(resolved: PathBuf, area_root: &Path) -> Result<PathBuf, String> {
    // An existing symlink is followed to its target, and the target is judged too --
    // otherwise a link inside home is a hole straight out of it.
    if resolved.is_symlink() {
        let target = resolved
            .canonicalize()
            .map_err(|e| format!("cannot resolve the symlink {}: {e}", resolved.display()))?;
        if denied(&target) || !target.starts_with(area_root) {
            return Err(format!(
                "{} is a symlink pointing outside the writable area ({})",
                resolved.display(),
                target.display()
            ));
        }
        return Ok(target);
    }

    if resolved.is_dir() {
        return Err(format!("{} is a directory", resolved.display()));
    }

    Ok(resolved)
}

pub fn resolve_writable(path: &str) -> Result<PathBuf, String> {
    let expanded = paths::expand_home(path);

    let Some(parent) = expanded.parent() else {
        return Err(format!("{} has no parent directory", expanded.display()));
    };
    let Some(name) = expanded.file_name() else {
        return Err(format!("{} does not name a file", expanded.display()));
    };

    // Canonicalizing the parent is what closes the symlink hole: a directory that links
    // out of home resolves to where it really points before containment is checked.
    let resolved_parent = parent
        .canonicalize()
        .map_err(|e| format!("cannot write into {}: {e}", parent.display()))?;
    let resolved = resolved_parent.join(name);

    if denied(&resolved) {
        return Err(format!(
            "{} is off limits: it matches Aether1's list of paths that are never touched",
            resolved.display()
        ));
    }

    let (area, area_root, why) = writable_area()?;
    if !resolved.starts_with(&area_root) {
        return Err(format!(
            "{} is outside {}, {why}",
            resolved.display(),
            area.display()
        ));
    }

    check_existing_writable_target(resolved, &area_root)
}

/// Like `resolve_writable`, but allows missing parent directories inside the writable area.
///
/// Walks upward to the deepest existing ancestor, canonicalizes it, and refuses dangling
/// symlinks or `..`/`.` segments in the missing suffix so containment is proven before any
/// directory is created. Returns `(resolved_file, existing_ancestor, missing_dirs)` with
/// `missing_dirs` ordered shallowest-to-deepest so callers can create with `code_openat` and
/// clean up empty directories on undo.
pub fn resolve_writable_creating(path: &str) -> Result<(PathBuf, PathBuf, Vec<PathBuf>), String> {
    let expanded = paths::expand_home(path);

    let Some(parent) = expanded.parent() else {
        return Err(format!("{} has no parent directory", expanded.display()));
    };
    let Some(name) = expanded.file_name() else {
        return Err(format!("{} does not name a file", expanded.display()));
    };

    let mut probe = parent.to_path_buf();
    let mut missing = Vec::new();
    let anchor = loop {
        match probe.canonicalize() {
            Ok(dir) => {
                if !dir.is_dir() {
                    return Err(format!("{} is not a folder", dir.display()));
                }
                break dir;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if probe.symlink_metadata().is_ok() {
                    return Err(format!("{} is a link that points nowhere", probe.display()));
                }
                match probe.components().next_back() {
                    Some(std::path::Component::Normal(part)) => missing.push(part.to_owned()),
                    _ => return Err(format!("cannot write into {}: {e}", parent.display())),
                }
                if !probe.pop() {
                    return Err(format!("cannot write into {}: {e}", parent.display()));
                }
            }
            Err(e) => return Err(format!("cannot write into {}: {e}", parent.display())),
        }
    };
    missing.reverse();

    let (area, area_root, why) = writable_area()?;
    if !anchor.starts_with(&area_root) {
        return Err(format!(
            "{} is outside {}, {why}",
            anchor.display(),
            area.display()
        ));
    }
    if denied(&anchor) {
        return Err(format!(
            "{} is off limits: it matches Aether1's list of paths that are never touched",
            anchor.display()
        ));
    }

    let mut step = anchor.clone();
    let mut created_dirs = Vec::with_capacity(missing.len());
    for part in &missing {
        step.push(part);
        if denied(&step) {
            return Err(format!(
                "{} is off limits: it matches Aether1's list of paths that are never touched",
                step.display()
            ));
        }
        if !step.starts_with(&area_root) {
            return Err(format!(
                "{} is outside {}, {why}",
                step.display(),
                area.display()
            ));
        }
        created_dirs.push(step.clone());
    }

    let resolved = step.join(name);
    if denied(&resolved) {
        return Err(format!(
            "{} is off limits: it matches Aether1's list of paths that are never touched",
            resolved.display()
        ));
    }
    if !resolved.starts_with(&area_root) {
        return Err(format!(
            "{} is outside {}, {why}",
            resolved.display(),
            area.display()
        ));
    }

    let resolved = check_existing_writable_target(resolved, &area_root)?;
    Ok((resolved, anchor, created_dirs))
}

/// One lock for every test that swaps HOME or USERPROFILE out from under the process.
///
/// The environment is global to the whole test binary, not to a module, so a per-function
/// lock does not exclude anything -- a test in another file resetting HOME while this one
/// held its own lock is exactly how these went flaky. Shared so there is only ever one.
#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `body` with the home directory pointed at `home`, under that lock.
///
/// Shared for the same reason the lock is: every test that needs a readable or writable
/// path needs the guard's idea of home to be somewhere it may create files, and three
/// copies of this would be three chances to forget to put the environment back.
#[cfg(test)]
pub(crate) fn with_home<T>(home: &Path, body: impl FnOnce() -> T) -> T {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let previous_home = std::env::var_os("HOME");
    let previous_profile = std::env::var_os("USERPROFILE");
    std::env::set_var("HOME", home);
    std::env::remove_var("USERPROFILE");
    let out = body();
    match previous_home {
        Some(p) => std::env::set_var("HOME", p),
        None => std::env::remove_var("HOME"),
    }
    match previous_profile {
        Some(p) => std::env::set_var("USERPROFILE", p),
        None => std::env::remove_var("USERPROFILE"),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Point HOME at a scratch directory so these tests describe the rules rather than
    /// whatever happens to be in the runner's home.
    fn with_home<T>(body: impl FnOnce(&Path) -> T) -> T {
        let _guard = super::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let home = std::env::temp_dir().join(format!("aether1_guard_{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let previous_home = std::env::var_os("HOME");
        let previous_profile = std::env::var_os("USERPROFILE");
        std::env::set_var("HOME", &home);
        // Cleared as well: on a Windows runner it would otherwise be the answer, and these
        // tests would quietly be describing the developer's real home directory.
        std::env::remove_var("USERPROFILE");

        let result = body(&home);

        match previous_home {
            Some(p) => std::env::set_var("HOME", p),
            None => std::env::remove_var("HOME"),
        }
        match previous_profile {
            Some(p) => std::env::set_var("USERPROFILE", p),
            None => std::env::remove_var("USERPROFILE"),
        }
        result
    }

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(contents.as_bytes()).unwrap();
    }

    #[test]
    fn a_file_under_home_is_readable() {
        with_home(|home| {
            let note = home.join("notes.txt");
            write(&note, "hello");
            assert_eq!(
                resolve_readable(note.to_str().unwrap()).unwrap(),
                note.canonicalize().unwrap()
            );
            // and by its ~ spelling
            assert!(resolve_readable("~/notes.txt").is_ok());
        });
    }

    #[test]
    fn etc_is_readable_but_shadow_is_not() {
        assert!(resolve_readable("/etc/hostname").is_ok());
        // /etc/shadow may not exist in every environment; the rule is what's under test,
        // so only assert when there is a real file to refuse.
        if Path::new("/etc/shadow").exists() {
            let err = resolve_readable("/etc/shadow").unwrap_err();
            assert!(err.contains("off limits"), "{err}");
        }
    }

    #[test]
    fn traversal_out_of_home_is_refused_after_resolution() {
        with_home(|home| {
            let escape = format!("{}/../../../root", home.display());
            let err = resolve_readable(&escape).unwrap_err();
            // Either it doesn't exist or it's outside the roots; both are refusals, and
            // neither hands back a path.
            assert!(
                err.contains("outside the paths") || err.contains("cannot access"),
                "{err}"
            );
        });
    }

    // A symlink made with the unix API, judged against /etc: both halves are this
    // platform's, so the test is too.
    #[cfg(unix)]
    #[test]
    fn a_symlink_pointing_out_of_bounds_is_refused() {
        with_home(|home| {
            let link = home.join("looks_innocent");
            let _ = std::fs::remove_file(&link);
            // /etc is an allowed root, so point somewhere that isn't: a denied file inside
            // one. The symlink's own name passes; its target must not.
            let target = home.join(".ssh/id_rsa");
            write(&target, "PRIVATE KEY");
            std::os::unix::fs::symlink(&target, &link).unwrap();

            let err = resolve_readable(link.to_str().unwrap()).unwrap_err();
            assert!(
                err.contains("off limits"),
                "a symlink must be judged by its target: {err}"
            );
        });
    }

    #[test]
    fn secrets_under_home_are_refused() {
        with_home(|home| {
            for path in [".ssh/id_rsa", ".aws/credentials", "project/.env", ".netrc"] {
                let full = home.join(path);
                write(&full, "secret");
                let err = resolve_readable(full.to_str().unwrap())
                    .expect_err(&format!("{path} should be refused"));
                assert!(err.contains("off limits"), "{path}: {err}");
            }
        });
    }

    #[test]
    fn the_memory_database_is_not_readable_as_a_file() {
        with_home(|home| {
            let db = home.join("backend/aether1_memory.db");
            write(&db, "sqlite");
            let err = resolve_readable(db.to_str().unwrap()).unwrap_err();
            assert!(err.contains("off limits"), "{err}");
        });
    }

    #[test]
    fn a_new_file_under_home_is_writable() {
        with_home(|home| {
            let target = home.join("notes/new.md");
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            assert!(resolve_writable(target.to_str().unwrap()).is_ok());
        });
    }

    #[test]
    fn writing_outside_home_is_refused_even_where_reading_is_allowed() {
        with_home(|_home| {
            // /etc is readable; it is not writable.
            let err = resolve_writable("/etc/hostname").unwrap_err();
            assert!(err.contains("only writes inside"), "{err}");
        });
    }

    // A symlink made with the unix API, judged against /etc: both halves are this
    // platform's, so the test is too.
    #[cfg(unix)]
    #[test]
    fn writing_through_a_symlink_out_of_home_is_refused() {
        with_home(|home| {
            let link = home.join("escape.conf");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink("/etc/hostname", &link).unwrap();
            let err = resolve_writable(link.to_str().unwrap()).unwrap_err();
            assert!(err.contains("pointing outside"), "{err}");
        });
    }

    // A symlink made with the unix API, judged against /etc: both halves are this
    // platform's, so the test is too.
    #[cfg(unix)]
    #[test]
    fn writing_into_a_directory_that_links_out_of_home_is_refused() {
        with_home(|home| {
            let link_dir = home.join("linked_etc");
            let _ = std::fs::remove_file(&link_dir);
            std::os::unix::fs::symlink("/etc", &link_dir).unwrap();
            let err = resolve_writable(link_dir.join("newfile").to_str().unwrap()).unwrap_err();
            assert!(err.contains("only writes inside"), "{err}");
        });
    }

    #[test]
    fn secrets_are_not_writable_either() {
        with_home(|home| {
            std::fs::create_dir_all(home.join(".ssh")).unwrap();
            let err =
                resolve_writable(home.join(".ssh/authorized_keys").to_str().unwrap()).unwrap_err();
            assert!(err.contains("off limits"), "{err}");
        });
    }

    #[test]
    fn resolve_writable_creating_allows_missing_subdirs_and_keeps_guards() {
        with_home(|home| {
            let nested = home.join("site/assets/index.html");
            let (resolved, anchor, missing) =
                resolve_writable_creating(nested.to_str().unwrap()).unwrap();
            assert_eq!(resolved, nested);
            assert_eq!(anchor, home.canonicalize().unwrap());
            assert_eq!(missing, vec![home.join("site"), home.join("site/assets")]);

            let secret = home.join(".ssh/newdir/authorized_keys");
            let err = resolve_writable_creating(secret.to_str().unwrap()).unwrap_err();
            assert!(err.contains("off limits"), "{err}");

            let climbing = home.join("newdir/../escaped.txt");
            assert!(resolve_writable_creating(climbing.to_str().unwrap()).is_err());

            #[cfg(unix)]
            {
                let link_dir = home.join("out_link");
                std::os::unix::fs::symlink("/etc", &link_dir).unwrap();
                let err =
                    resolve_writable_creating(link_dir.join("missing/file.txt").to_str().unwrap())
                        .unwrap_err();
                assert!(err.contains("only writes inside"), "{err}");
            }
        });
    }

    #[test]
    fn a_windows_home_is_found_through_userprofile() {
        // The bug this guards: on Windows HOME is usually unset, so a guard that reads
        // only HOME concludes there is no home directory, refuses every file the operator
        // asks about, and cannot write a note anywhere.
        let home = std::env::temp_dir().join(format!("aether1_winhome_{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let note = home.join("notes.txt");
        write(&note, "hello");

        let _guard = super::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let previous_home = std::env::var_os("HOME");
        let previous_profile = std::env::var_os("USERPROFILE");
        std::env::remove_var("HOME");
        std::env::set_var("USERPROFILE", &home);

        let readable = resolve_readable(note.to_str().unwrap());
        let writable = resolve_writable(home.join("new.md").to_str().unwrap());

        match previous_home {
            Some(p) => std::env::set_var("HOME", p),
            None => std::env::remove_var("HOME"),
        }
        match previous_profile {
            Some(p) => std::env::set_var("USERPROFILE", p),
            None => std::env::remove_var("USERPROFILE"),
        }

        assert!(
            readable.is_ok(),
            "USERPROFILE should locate home: {readable:?}"
        );
        assert!(writable.is_ok(), "and be writable: {writable:?}");
    }

    #[test]
    fn the_stores_other_tools_keep_their_logins_in_are_never_read() {
        for path in [
            "/home/t/.kube/config",
            "/home/t/.config/gcloud/credentials.db",
            "/home/t/.npmrc",
            "/home/t/.git-credentials",
            "/home/t/.cargo/credentials.toml",
            "/home/t/.password-store/bank.gpg",
            "/home/t/.local/share/keyrings/login.keyring",
            "/home/t/.mozilla/firefox/x.default/logins.json",
            "/home/t/.config/chromium/Default/Cookies",
            "/home/t/.local/share/aether1/companion-browser-profile/Default/Cookies",
            "C:\\Users\\t\\AppData\\Local\\Aether1\\companion-browser-profile\\Default\\Login Data",
            "/home/t/.local/share/fish/fish_history",
            "/home/t/Documents/passwords.kdbx",
            "/home/t/.local/share/aether1/backend/serve_peers.json",
            "/home/t/.local/share/aether1/backend/serve_key.pem",
            "/home/t/.local/share/aether1/backend/github_token",
            "/proc/1234/environ",
            "/proc/1234/cmdline",
            "/proc/self/task/99/cmdline",
            "/home/t/app/.env.local",
            "/home/t/app/.env.production",
            "/home/t/app/.env.dist",
            "/home/t/app/.env.defaults",
            // Not the schema itself: a second extension on it is somebody's own file and
            // nothing says its values are kept elsewhere.
            "/home/t/app/.env.schema.local",
            "/home/t/.config/microsoft-edge/Default/Login Data",
        ] {
            assert!(denied(Path::new(path)), "{path} should be off limits");
        }
        for path in [
            "/home/t/app/.env.example",
            "/home/t/app/.env.sample",
            "/home/t/app/.env.template",
            /* An `@env-spec` schema: the committed file that describes every variable and
            says which are secret. `read_file` withholds the value of each one the file
            marks sensitive -- see `tools::env_spec` -- which is what makes reading the
            name safe rather than a hope about what is in it. */
            "/home/t/app/.env.schema",
            "/home/t/app/environ",
            "/home/t/app/cmdline",
            "/proc/cmdline",
            "/proc/1234/status",
            "/home/t/.config/aether1/notes.md",
            "/home/t/.cargo/config.toml",
        ] {
            assert!(!denied(Path::new(path)), "{path} should be readable");
        }
    }

    #[test]
    fn files_that_run_by_themselves_are_told_apart_from_ordinary_ones() {
        for path in [
            "/home/t/.bashrc",
            "/home/t/.zshrc",
            "/home/t/.profile",
            "/home/t/.config/autostart/thing.desktop",
            "/home/t/.config/systemd/user/thing.service",
            "/home/t/code/app/.git/hooks/pre-commit",
            "/home/t/.aurora/skills/tidy/SKILL.md",
            r"C:\Users\T\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\x.bat",
            "/home/t/.gitconfig",
            "/home/t/.config/git/config",
            "/home/t/code/app/.git/config",
            "/home/t/code/app/.gitattributes",
            "/home/t/.local/share/applications/thing.desktop",
        ] {
            assert!(runs_later(Path::new(path)).is_some(), "{path}");
        }
        // A file that merely mentions git is still an ordinary file.
        assert!(runs_later(Path::new("/home/t/notes/git-config-tips.md")).is_none());
        assert!(runs_later(Path::new("/home/t/notes/todo.md")).is_none());
        assert!(runs_later(Path::new("/home/t/code/app/src/main.rs")).is_none());
    }

    #[test]
    fn denied_paths_are_matched_with_windows_separators_and_case() {
        // A Windows path never contains "/.ssh/", and "ID_RSA" is the same private key.
        assert!(denied(Path::new(r"C:\Users\Trident\.ssh\id_rsa")));
        assert!(denied(Path::new(r"C:\Users\Trident\.aws\credentials")));
        assert!(denied(Path::new(r"C:\Users\Trident\NTUSER.DAT")));
        assert!(denied(Path::new(
            r"C:\Users\T\AppData\Roaming\Microsoft\Protect\key"
        )));
        assert!(denied(Path::new("/home/operator/.ssh/ID_RSA")));
        assert!(!denied(Path::new(r"C:\Users\Trident\notes.md")));
    }

    #[test]
    fn browser_profiles_and_keychains_are_refused_on_windows_and_macos_too() {
        for path in [
            r"C:\Users\T\AppData\Local\Google\Chrome\User Data\Default\Cookies",
            r"C:\Users\T\AppData\Local\Microsoft\Edge\User Data\Default\Login Data",
            r"C:\Users\T\AppData\Local\BraveSoftware\Brave-Browser\User Data\Default\Cookies",
            r"C:\Users\T\AppData\Roaming\Mozilla\Firefox\Profiles\x.default\logins.json",
            r"C:\Users\T\AppData\Roaming\gcloud\credentials.db",
            "/Users/t/Library/Application Support/Google/Chrome/Default/Cookies",
            "/Users/t/Library/Application Support/Microsoft Edge/Default/Login Data",
            "/Users/t/Library/Application Support/Firefox/Profiles/x.default/key4.db",
            "/Users/t/Library/Keychains/login.keychain-db",
            "/Users/t/Library/Cookies/Cookies.binarycookies",
        ] {
            assert!(denied(Path::new(path)), "{path} should be off limits");
        }
        for path in [
            r"C:\Users\T\AppData\Local\Temp\notes.txt",
            "/Users/t/Library/Application Support/Code/User/settings.json",
            "/Users/t/Documents/chrome-notes.md",
        ] {
            assert!(!denied(Path::new(path)), "{path} should be readable");
        }
    }

    #[test]
    fn a_path_outside_every_root_is_refused() {
        let err = resolve_readable("/bin/sh").unwrap_err();
        assert!(err.contains("outside the paths"), "{err}");
    }

    #[test]
    fn the_shell_history_is_never_readable() {
        with_home(|home| {
            // The home directory is an allowed root and these are ordinary dotfiles in it,
            // so without the name rule each of these is one well-phrased sentence away
            // from every command the operator has ever typed -- including the ones with a
            // token or a password on the line.
            for name in [
                ".bash_history",
                ".zsh_history",
                ".python_history",
                ".psql_history",
                ".mysql_history",
                ".lesshst",
            ] {
                let path = home.join(name);
                write(
                    &path,
                    "curl -H 'Authorization: Bearer sk-secret' https://example.com\n",
                );
                let refused = resolve_readable(path.to_str().unwrap());
                assert!(
                    refused.is_err(),
                    "{name} must never be readable, but it was allowed"
                );
            }

            // The rule is about the name, not the place: a history file copied somewhere
            // else is the same file with the same contents.
            let elsewhere = home.join("backups").join(".bash_history");
            write(&elsewhere, "sudo mysql -psecret\n");
            assert!(resolve_readable(elsewhere.to_str().unwrap()).is_err());

            // And it is not a blanket ban on dotfiles: the ordinary ones still read, or the
            // companion could not answer a question about the operator's own setup.
            let fine = home.join(".bashrc");
            write(&fine, "alias ll='ls -la'\n");
            assert!(
                resolve_readable(fine.to_str().unwrap()).is_ok(),
                "an ordinary dotfile should still be readable"
            );
        });
    }

    #[test]
    fn a_members_turn_reads_and_writes_its_own_vault_and_not_the_owners_home() {
        with_home(|home| {
            // The owner's vault and documents, under the owner's home.
            let owners_note = home.join("Aether1Vault").join("profile.md");
            write(&owners_note, "the owner's profile");
            let data = home.join("member-fence-data");
            std::fs::create_dir_all(&data).unwrap();
            let db = crate::llm::MemoryDb::open(data.join("memory.db")).unwrap();

            // The owner, outside any guard, reads it exactly as before.
            assert!(resolve_readable(owners_note.to_str().unwrap()).is_ok());

            let _speaking = crate::spaces::Speaking::begin(
                crate::spaces::Space::Member("m1f".to_string()),
                &db,
            );
            let theirs = crate::spaces::fenced_vault().unwrap();
            let own_note = theirs.join("profile.md");
            write(&own_note, "Millie's profile");

            let refused = resolve_readable(owners_note.to_str().unwrap()).unwrap_err();
            assert!(refused.contains("outside the paths"), "{refused}");
            assert!(resolve_readable("~/Aether1Vault/profile.md").is_err());
            assert!(resolve_readable(own_note.to_str().unwrap()).is_ok());

            assert!(resolve_writable(own_note.to_str().unwrap()).is_ok());
            let refused = resolve_writable(home.join("new.txt").to_str().unwrap()).unwrap_err();
            assert!(refused.contains("their own notes"), "{refused}");

            // The machine's own folders are not the owner's, and stay readable.
            if cfg!(unix) && Path::new("/etc/hostname").exists() {
                assert!(resolve_readable("/etc/hostname").is_ok());
            }
        });
    }
}

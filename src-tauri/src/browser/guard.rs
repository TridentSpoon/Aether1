// Where Aurora's browser may go.
//
// The served HUD on this machine treats a page from its own origin as the owner (see
// server.rs, `refuse_foreign_pages`). A page on another site cannot borrow that, because the
// browser sends its own Origin with every write. But a page *on* this machine's own address
// is this server, so a browser steered into opening `http://localhost:8378` -- by text on a
// page it was reading, say -- would be talking to Aether1 as Aether1 does. Since #345 that
// page also has to hold this computer's key, which her profile never has; this is the other
// half, so that a key that leaked some other way is still no use here.
//
// So her browser does not open this machine, or anything else on its network, at all: no
// loopback, no private or link-local range, no `localhost` or `.local` name, and nothing
// that is not http or https (`file:` is the disk, and `file:` of `serve_local_open.html` is
// the key). A name that resolves to such an address is refused too, which is what turns a
// public-looking name pointed at 127.0.0.1 into a refusal rather than a way round.
//
// The check runs twice: once before Aurora's own navigation, so she is told why, and once on
// every request the browser makes (see `mod.rs`, `Fetch.requestPaused`), so a link she
// clicks, a redirect, an iframe or a script on the page is held to the same rule.

use std::collections::HashMap;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::local_only::is_local_ip;

/// How long a name's answer is trusted before it is looked up again. Short, because a name
/// that answered with a public address can answer with 127.0.0.1 a minute later.
const NAME_MEMORY: Duration = Duration::from_secs(30);

/// What is opening the address.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Opening {
    /// Aurora asking for a page: a navigation or a new tab.
    Page,
    /// A request the browser itself makes while showing a page.
    Request,
}

/// Why an address is refused, or None when it may be opened.
pub fn refusal(url: &str, opening: Opening) -> Option<String> {
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return Some(format!("{url:?} is not a web address"));
    };
    match parsed.scheme() {
        "http" | "https" => {}
        // The browser's own blank page, which is where a new tab starts.
        "about" if parsed.path() == "blank" => return None,
        // Pages build these themselves (an image drawn in place, a download made on the
        // page). They name no address, so there is nowhere for them to reach.
        "data" | "blob" if opening == Opening::Request => return None,
        other => {
            return Some(format!(
                "{url} is a {other}: address, and Aurora's browser only opens web pages \
                 (http or https)"
            ))
        }
    }
    let local = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => is_local_ip(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => is_local_ip(IpAddr::V6(ip)),
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            local_name(&name) || resolves_locally(&name, parsed.port_or_known_default())
        }
        None => return Some(format!("{url} names no site")),
    };
    local.then(|| {
        format!(
            "{url} is on this computer or its local network, and Aurora's browser does not \
             open those: a page there could act as Aether1 itself"
        )
    })
}

fn local_name(name: &str) -> bool {
    name == "localhost"
        || name.ends_with(".localhost")
        || name.ends_with(".local")
        || name.ends_with(".internal")
        || name.ends_with(".home.arpa")
        // A bare name with no dot is a machine on the local network or this one.
        || !name.contains('.')
}

/// Whether any address `name` resolves to is local. A name that does not resolve is not
/// refused here: the browser will fail to open it on its own, and refusing it would make a
/// typo read like a security decision.
fn resolves_locally(name: &str, port: Option<u16>) -> bool {
    static ANSWERS: LazyLock<Mutex<HashMap<String, (bool, Instant)>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    if let Some((local, when)) = ANSWERS.lock().unwrap().get(name) {
        if when.elapsed() < NAME_MEMORY {
            return *local;
        }
    }
    let local = (name, port.unwrap_or(443))
        .to_socket_addrs()
        .map(|mut addresses| addresses.any(|address| is_local_ip(address.ip())))
        .unwrap_or(false);
    let mut answers = ANSWERS.lock().unwrap();
    if answers.len() > 4096 {
        answers.clear();
    }
    answers.insert(name.to_string(), (local, Instant::now()));
    local
}

/// The site an address belongs to, as the per-site list names it: the host, lower case,
/// without a leading `www.`.
pub fn site_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    Some(host.strip_prefix("www.").unwrap_or(&host).to_string())
}

/// Whether `site` is covered by an entry on the operator's list: the entry itself, or a
/// name under it, so allowing `example.com` covers `mail.example.com` and its sign-in page.
pub fn covered(site: &str, allowed: &[String]) -> bool {
    allowed.iter().any(|entry| {
        let entry = entry.trim().trim_start_matches("www.").to_ascii_lowercase();
        !entry.is_empty() && (site == entry || site.ends_with(&format!(".{entry}")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machine_is_refused_by_every_spelling() {
        for url in [
            "http://localhost:8378/",
            "http://LOCALHOST./api/settings",
            "http://aether.localhost/",
            "http://127.0.0.1:8378/",
            "http://127.1.2.3/",
            "http://0.0.0.0:8378/",
            "http://[::1]:8378/",
            "http://[::ffff:127.0.0.1]/",
            "http://2130706433/",
            "http://0x7f000001/",
            "http://192.168.1.20:8378/",
            "http://10.0.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://nas.local/",
            "http://router/",
        ] {
            assert!(
                refusal(url, Opening::Page).is_some(),
                "{url} should be refused"
            );
        }
    }

    #[test]
    fn only_web_pages_are_opened() {
        for url in [
            "file:///home/t/.local/share/aether1/backend/serve_local_open.html",
            "chrome://settings",
            "javascript:alert(1)",
            "ftp://example.com/",
            "view-source:https://example.com/",
        ] {
            assert!(
                refusal(url, Opening::Page).is_some(),
                "{url} should be refused"
            );
        }
        assert!(refusal("https://example.com/inbox", Opening::Page).is_none());
        assert!(refusal("about:blank", Opening::Page).is_none());
    }

    #[test]
    fn a_page_made_resource_passes_the_request_check_but_is_never_navigated_to() {
        assert!(refusal("data:image/png;base64,AAAA", Opening::Request).is_none());
        assert!(refusal("data:text/html,<p>hi", Opening::Page).is_some());
    }

    #[test]
    fn a_public_name_that_points_here_is_refused_once_looked_up() {
        // localtest.me style names are not guaranteed to exist; `localhost` resolves on
        // every machine and is checked by name first, so the lookup is exercised through
        // the function directly.
        assert!(resolves_locally("localhost", Some(80)));
        assert!(!resolves_locally(
            "name-that-does-not-exist.invalid",
            Some(80)
        ));
    }

    #[test]
    fn a_site_is_its_host_without_www() {
        assert_eq!(
            site_of("https://www.Example.com/a?b").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            site_of("https://mail.example.com/").as_deref(),
            Some("mail.example.com")
        );
        assert_eq!(site_of("about:blank"), None);
    }

    #[test]
    fn an_allowed_site_covers_its_own_subdomains_and_nothing_else() {
        let allowed = vec!["example.com".to_string()];
        assert!(covered("example.com", &allowed));
        assert!(covered("mail.example.com", &allowed));
        assert!(!covered("badexample.com", &allowed));
        assert!(!covered("example.com.evil.net", &allowed));
        assert!(!covered("example.com", &[String::new()]));
    }
}

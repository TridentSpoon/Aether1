//! Reading an `@env-spec` file by what the file itself says is sensitive.
//!
//! A `.env` holds secrets and is never readable -- see `fs_guard::DENIED_NAMES`. The
//! template a repository checks in to show which variables exist holds none, which is why
//! `.env.example`, `.env.sample` and `.env.template` are read as they stand.
//!
//! `.env.schema` is a third thing, and the exemption keyed on a name could not see it.
//! Varlock's `@env-spec` (<https://varlock.dev>) replaces the example file with a schema
//! that is the committed single source of truth: it carries every variable's name, type,
//! validation and description, and marks which of them are secret with `@sensitive`, whose
//! values live somewhere else -- a git-ignored `.env.local`, the operator's password
//! manager, a cloud secret store. The file is *written to be read by an agent*; refusing it
//! hides exactly the context that was prepared for Aurora, and tells her nothing about why.
//!
//! But a name is not a promise. Nothing stops somebody pasting a live key into a
//! `.env.schema` (or into an example file, which has always been readable), and a name-based
//! exemption cannot tell the difference. So the name is not what is trusted here: the file's
//! own declaration is. Every item the schema marks sensitive has its value withheld before
//! the text reaches a model, and the reply says how many were withheld. A schema written the
//! way the spec intends loses nothing -- its sensitive items are empty or a resolver call --
//! and one with a real key pasted in is read without the key going anywhere.
//!
//! What this is not: a parser for `@env-spec`. It reads the one decorator that decides
//! whether a value may be shown, and treats anything it does not understand as sensitive.

/// Whether a lower-cased file name is one of the `.env` files that is read rather than
/// refused, and therefore passes through [`withhold_sensitive`].
pub fn readable_env_file(name: &str) -> bool {
    matches!(
        name,
        ".env.example" | ".env.sample" | ".env.template" | ".env.schema"
    )
}

/// What the header said about items that do not mark themselves.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Sensitivity {
    Sensitive,
    NotSensitive,
    /// `@defaultSensitive=inferFromPrefix(PUBLIC_)`: sensitive unless the name starts with
    /// the prefix.
    Prefix(String),
}

/// The text with the value of every sensitive item replaced, and how many were replaced.
///
/// `None` when there was nothing to do: a file with no decorators at all is an ordinary
/// example file and is returned untouched, because `@defaultSensitive`'s absent-value is
/// "sensitive" and applying it to a plain template would hide `PORT=8080`.
pub fn withhold_sensitive(text: &str) -> Option<(String, usize)> {
    if !text.lines().any(|line| decorators(line).is_some()) {
        return None;
    }
    let header_default = header_default(text);

    let mut out = String::with_capacity(text.len());
    let mut withheld = 0usize;
    // Decorators attach to the item under them, and a blank line ends the block. Carried
    // across lines rather than looked back for, so a file is read once.
    let mut marked: Option<bool> = None;
    for line in text.lines() {
        if let Some(decorators) = decorators(line) {
            if let Some(found) = sensitive_decorator(decorators) {
                marked = Some(found);
            }
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if line.trim().is_empty() {
            marked = None;
            out.push_str(line);
            out.push('\n');
            continue;
        }
        match item(line) {
            Some((key, value)) => {
                let sensitive = marked.unwrap_or_else(|| by_default(&header_default, key.trim()));
                if sensitive && is_literal(value) {
                    withheld += 1;
                    out.push_str(key);
                    out.push_str("=<withheld: marked sensitive>");
                    out.push('\n');
                } else {
                    out.push_str(line);
                    out.push('\n');
                }
                marked = None;
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    // A file whose last line had no newline does not gain one.
    if !text.ends_with('\n') {
        out.pop();
    }
    (withheld > 0).then_some((out, withheld))
}

/// Every decorator `@env-spec` defines, read off varlock's own `decorators.ts` at
/// `590cf73`.
///
/// A list rather than "any word with an `@` in it", because an ordinary comment in a
/// template -- `# ask dave@example.com` -- would otherwise opt the whole file into schema
/// handling, and with no `@defaultSensitive` header its `PORT=8080` would be withheld with
/// a notice claiming the file had marked it sensitive. Found by Codex on PR #374.
///
/// A decorator this list has not heard of is read as prose, so a file using only some
/// future decorator is read exactly as it is today: as a template, untouched. That is the
/// safe direction -- the unsafe one would be withholding what nobody marked.
const KNOWN: &[&str] = &[
    "auditExtraPatterns",
    "auditIgnore",
    "auditIgnoreKeys",
    "auditIgnorePaths",
    "cache",
    "currentEnv",
    "defaultDynamic",
    "defaultRequired",
    "defaultSensitive",
    "deprecated",
    "disable",
    "disableProcessEnvInjection",
    "docs",
    "docsUrl",
    "dynamic",
    "encryptInjectedEnv",
    "envFlag",
    "example",
    "icon",
    "import",
    "injectUndefinedAsEmpty",
    "internal",
    "optional",
    "placeholder",
    "plugin",
    "preventLeaks",
    "proxy",
    "proxyConfig",
    "public",
    "required",
    "sensitive",
    "setValuesBulk",
    "static",
    "tag",
    "type",
    "warn",
];

/// The decorator text of a comment line, if it is one that carries a decorator this knows.
fn decorators(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?;
    rest.split_whitespace()
        .any(|token| decorator_name(token).is_some_and(|name| KNOWN.contains(&name)))
        .then_some(rest)
}

/// The name of a decorator token: `@type=port` and `@proxy(domain=x)` are both `proxy`-
/// shaped, and `dave@example.com` is not a decorator at all because it does not start
/// with the `@`.
fn decorator_name(token: &str) -> Option<&str> {
    let rest = token.trim_start_matches('#').strip_prefix('@')?;
    let name = rest
        .split(['=', '(', ','])
        .next()
        .unwrap_or(rest)
        .trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    (!name.is_empty()).then_some(name)
}

/// `KEY` and the raw value, for a line that sets one.
fn item(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once('=')?;
    let name = key.trim().trim_start_matches("export ").trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    {
        return None;
    }
    Some((key, value))
}

/// Whether a comment block says sensitive, not sensitive, or nothing.
///
/// `@sensitive` and `@sensitive=true` mark it; `@sensitive=false` unmarks it. `@proxy`
/// marks it too -- the spec says `@proxy` implies `@sensitive`, and an item routed through
/// somebody's credential broker is a secret by construction.
fn sensitive_decorator(text: &str) -> Option<bool> {
    for token in text.split_whitespace() {
        let token = token.trim_start_matches('#');
        if let Some(rest) = token.strip_prefix("@sensitive") {
            return Some(!rest.trim_start_matches('=').eq_ignore_ascii_case("false"));
        }
        if token.starts_with("@proxy(") || token == "@proxy" {
            return Some(true);
        }
    }
    None
}

/// What the file's header says about items that mark nothing.
///
/// Absent, the spec's own answer is "sensitive", which is also the safe one here.
fn header_default(text: &str) -> Sensitivity {
    for line in text.lines() {
        // The header is the comment block before the first item; `# ---` ends it where the
        // file has one.
        if line.trim() == "# ---" {
            break;
        }
        if !line.trim_start().starts_with('#') && item(line).is_some() {
            break;
        }
        let Some(decorators) = decorators(line) else {
            continue;
        };
        for token in decorators.split_whitespace() {
            let Some(value) = token.strip_prefix("@defaultSensitive=") else {
                continue;
            };
            if value.eq_ignore_ascii_case("false") {
                return Sensitivity::NotSensitive;
            }
            if value.eq_ignore_ascii_case("true") {
                return Sensitivity::Sensitive;
            }
            if let Some(prefix) = value
                .strip_prefix("inferFromPrefix(")
                .and_then(|v| v.strip_suffix(')'))
            {
                return Sensitivity::Prefix(prefix.to_string());
            }
        }
    }
    Sensitivity::Sensitive
}

fn by_default(header: &Sensitivity, name: &str) -> bool {
    match header {
        Sensitivity::Sensitive => true,
        Sensitivity::NotSensitive => false,
        Sensitivity::Prefix(prefix) => !name.starts_with(prefix.as_str()),
    }
}

/// Whether a value is a secret rather than a reference to one.
///
/// `DB_PASS=op(op://vault/db/password)` names where the secret is kept and is the whole
/// point of the file; hiding it would hide the useful half. An empty value is nothing.
/// Anything else that is set is treated as the value itself.
fn is_literal(value: &str) -> bool {
    let value = value.split('#').next().unwrap_or(value).trim();
    let value = value
        .trim_matches('"')
        .trim_matches('\'')
        .trim_matches('`')
        .trim();
    if value.is_empty() {
        return false;
    }
    /* `fn(...)`: a resolver call, which names where a secret is kept rather than being
    one -- `op(op://my-vault/database-password/password)` is the whole point of the file
    and hiding it would hide the useful half.

    Only where the call carries no quoted string, though. `fallback(${OTHER}, "prod-secret")`
    is a call with a secret inside it, and exempting the expression because of its shape
    would hand that secret over whole. Found by Codex on PR #374. A legitimate reference
    written in quotes is withheld by this, which costs context and never a secret -- the
    error worth making. */
    if let Some((head, rest)) = value.split_once('(') {
        if rest.ends_with(')')
            && !head.is_empty()
            && !rest.contains('"')
            && !rest.contains('\'')
            && head
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '@' || c == '/')
        {
            return false;
        }
    }
    // `${OTHER}` on its own is expansion, not a secret.
    let expansion = value.starts_with("${") && value.ends_with('}') && !value[2..].contains("${");
    !expansion
}

/// The sentence appended to a reading that had something withheld.
pub fn notice(withheld: usize) -> String {
    if withheld == 1 {
        "[1 value was withheld: the file marks it sensitive. Its name, type and description \
         are above; the value itself is kept outside this file.]"
            .to_string()
    } else {
        format!(
            "[{withheld} values were withheld: the file marks them sensitive. Their names, \
             types and descriptions are above; the values themselves are kept outside this \
             file.]"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &str = "# @defaultSensitive=false @defaultRequired=infer\n\
                          # ---\n\
                          # @type=port\n\
                          API_PORT=8080\n\
                          \n\
                          # the key\n\
                          # @required @sensitive @type=string(startsWith=sk-)\n\
                          OPENAI_API_KEY=sk-live-0123456789\n";

    #[test]
    fn a_sensitive_value_is_withheld_and_the_rest_is_not() {
        let (out, withheld) = withhold_sensitive(SCHEMA).expect("something to withhold");
        assert_eq!(withheld, 1);
        assert!(out.contains("API_PORT=8080"), "{out}");
        assert!(!out.contains("sk-live-0123456789"), "{out}");
        assert!(out.contains("OPENAI_API_KEY=<withheld"), "{out}");
        // Everything that makes the file worth reading survives.
        assert!(out.contains("@type=string(startsWith=sk-)"), "{out}");
        assert!(out.contains("# the key"), "{out}");
    }

    #[test]
    fn an_empty_sensitive_item_is_left_alone() {
        let text = "# @sensitive\nOPENAI_API_KEY=\n";
        assert!(withhold_sensitive(text).is_none());
    }

    #[test]
    fn a_resolver_call_is_a_reference_and_not_a_secret() {
        let text = "# @sensitive\nDB_PASS=op(op://my-vault/database-password/password)\n";
        assert!(withhold_sensitive(text).is_none(), "a reference is kept");
    }

    #[test]
    fn an_item_that_marks_nothing_is_sensitive_when_the_header_says_nothing() {
        // The spec's absent-value for `@defaultSensitive` is `true`, so a schema that sets
        // no default has its values withheld rather than shown.
        let text = "# @type=string\nTOKEN=abc123\n";
        let (out, withheld) = withhold_sensitive(text).expect("withheld");
        assert_eq!(withheld, 1);
        assert!(!out.contains("abc123"), "{out}");
    }

    #[test]
    fn sensitive_false_shows_the_value_even_under_a_sensitive_default() {
        let text = "# @defaultSensitive=true\n# ---\n# @sensitive=false\nAPI_URL=http://x\n";
        assert!(withhold_sensitive(text).is_none());
    }

    #[test]
    fn infer_from_prefix_shows_only_the_public_ones() {
        let text = "# @defaultSensitive=inferFromPrefix(PUBLIC_)\n\
                    # ---\n\
                    PUBLIC_URL=http://example.com\n\
                    SECRET_URL=http://inside\n";
        let (out, withheld) = withhold_sensitive(text).expect("withheld");
        assert_eq!(withheld, 1);
        assert!(out.contains("PUBLIC_URL=http://example.com"), "{out}");
        assert!(!out.contains("http://inside"), "{out}");
    }

    #[test]
    fn an_email_in_a_comment_is_not_a_decorator() {
        // Codex, PR #374: `rest.contains('@')` opted a plain template into schema
        // handling, and with no header default its port vanished behind a notice saying
        // the file had marked it sensitive.
        let text = "# ask dave@example.com which port to use\nAPI_PORT=8080\n";
        assert!(withhold_sensitive(text).is_none(), "{text}");
    }

    #[test]
    fn a_decorator_this_does_not_know_is_read_as_prose() {
        let text = "# @somethingNewInTheSpec\nAPI_PORT=8080\n";
        assert!(withhold_sensitive(text).is_none(), "{text}");
    }

    #[test]
    fn a_call_carrying_a_quoted_literal_is_not_a_reference() {
        // Codex, PR #374: the shape of a call was enough to exempt it, so a secret
        // written as one of its arguments went to the model whole.
        let text = "# @sensitive\nTOKEN=fallback(${OTHER}, \"prod-secret\")\n";
        let (out, withheld) = withhold_sensitive(text).expect("withheld");
        assert_eq!(withheld, 1);
        assert!(!out.contains("prod-secret"), "{out}");
    }

    #[test]
    fn a_plain_template_with_no_decorators_is_untouched() {
        // `.env.example` has always been readable as it stands, and applying the spec's
        // sensitive-by-default to a file that never opted into the spec would hide a port.
        let text = "# the port\nAPI_PORT=8080\nTOKEN=replace-me\n";
        assert!(withhold_sensitive(text).is_none());
    }

    #[test]
    fn proxy_implies_sensitive() {
        let text = "# @defaultSensitive=false\n\
                    # ---\n\
                    # @proxy(domain=\"api.stripe.com\")\n\
                    STRIPE_SECRET_KEY=sk_live_abc\n";
        let (out, withheld) = withhold_sensitive(text).expect("withheld");
        assert_eq!(withheld, 1);
        assert!(!out.contains("sk_live_abc"), "{out}");
    }

    #[test]
    fn which_env_files_are_read_at_all() {
        for name in [
            ".env.example",
            ".env.sample",
            ".env.template",
            ".env.schema",
        ] {
            assert!(readable_env_file(name), "{name}");
        }
        for name in [".env", ".env.local", ".env.production", ".env.schema.local"] {
            assert!(!readable_env_file(name), "{name}");
        }
    }

    #[test]
    fn a_file_without_a_closing_newline_does_not_gain_one() {
        let text = "# @sensitive\nTOKEN=abc";
        let (out, _) = withhold_sensitive(text).expect("withheld");
        assert!(!out.ends_with('\n'), "{out:?}");
    }
}

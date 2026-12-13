// What each provider has left, as the provider itself reports it on every reply.
//
// The problem this exists for: the Auto router decides where a question goes from how hard
// it reads and what the card can hold, and knows nothing at all about whether the key it is
// about to use has any allowance left. So a hard question goes out, comes back as a 429, and
// the operator reads a refusal -- on a machine with a perfectly good local model sitting
// warm in memory, which is the one place the turn could have gone instead.
//
// The data is already arriving and was being thrown away. Every cloud provider here answers
// with its own headroom in the response headers of the reply it just gave, which makes this
// the cheapest possible source: no polling, no extra request, no account API to sign into,
// and the figure is exactly as current as the last thing that happened. `checked` in
// `providers.rs` sees every response, success or refusal, so that is where the reading is
// taken.
//
// **Two headers families are read for every online provider, not one per provider.**
// Anthropic spells it `anthropic-ratelimit-requests-remaining` with an RFC 3339 reset;
// OpenAI and Groq spell it `x-ratelimit-remaining-requests` with a duration like `6m0s`. A
// table mapping provider to spelling would be a table that goes stale the first time one of
// them changes, and a gateway is the case that settles it: a gateway passing an upstream's
// headers through could emit either family, and which one depends on what an administrator
// put behind it. So both are tried, whichever is present is used, and a provider that
// reports nothing -- Gemini reports nothing of this kind -- simply leaves the ledger empty
// and the router behaving exactly as it did before this module existed.
//
// **What this is not.** It is not a plan or subscription meter. AETHER1 signs into no
// consumer plan -- it takes API keys -- so there is no Pro-plan allowance here to show a
// bar for, and inventing one from token counts would be a guess presented as a balance. What
// is here is what a key reports about itself, which is less than a plan meter and true.
//
// **Only one of the three standings changes routing: `Spent`.** A reading that says four
// requests remain is not a reason to send the turn somewhere else -- the window it belongs
// to may reset in two seconds, and a router that flinches at a thin margin would move work
// off the cloud the operator chose and paid for on the strength of a number it cannot
// interpret. So a thin margin is shown and not acted on, and the only thing the router
// treats as a closed door is a door the provider has actually closed.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use super::Provider;

/// How long a bare remaining-count stays meaningful when nothing said when it resets.
///
/// Fifteen minutes. The figure is a judgement rather than a measurement, and the reason it
/// can be a loose one is that it only ever decides whether a count is *shown*: a reading
/// with no reset window cannot produce `Spent` with a time, so nothing routed depends on
/// this number. A count from an hour ago describes a window that has almost certainly rolled
/// over since, and showing it would be stating a balance that is no longer anybody's.
const STALE_AFTER_SECONDS: i64 = 900;

/// What one response said about what is left.
///
/// Durations rather than instants, deliberately, and it is the one decision in this file
/// worth arguing. Anthropic reports an absolute time and OpenAI reports a duration, so one
/// of the two has to be converted either way -- and converting to a duration means every
/// stored row is read as "this long after we saw it", which is arithmetic that survives a
/// machine whose clock is wrong, is adjusted by NTP between the reply and the question, or
/// crosses a daylight-saving boundary. An absolute reset time stored from a skewed clock is
/// wrong forever; a duration stored from one is wrong by the drift over a few minutes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub requests_left: Option<u64>,
    pub requests_limit: Option<u64>,
    /// Seconds from the reply until the *requests* allowance refills.
    pub requests_reset_in: Option<u64>,
    pub tokens_left: Option<u64>,
    pub tokens_limit: Option<u64>,
    /// Seconds from the reply until the *tokens* allowance refills.
    pub tokens_reset_in: Option<u64>,
    /// Seconds from the reply for which the provider refused to be asked again: a
    /// `retry-after` on a 429, and nothing else. This is the one unambiguous fact in the
    /// whole module -- not a count to interpret, but the provider saying "not yet".
    pub refused_for: Option<u64>,
}

/* Each counter keeps its own reset, and that is not a tidiness point. Taking the longest of
the two resets and applying it to both -- which is what this did first -- blocks a provider
for the whole of the longer window when only the shorter one has run out. A reply reporting
zero requests left with a one-second request reset, and a thousand tokens left with a
four-minute token reset, is a provider that is ready again in one second and was being
refused for four minutes. An allowance is spent when its first half runs out, but it is
*back* when that half refills, and the two are not the same window. */

impl Reading {
    /// Whether anything was actually learned. A response with none of these headers must
    /// leave the ledger untouched rather than overwrite a real reading with an empty one.
    pub fn says_anything(&self) -> bool {
        self.requests_left.is_some()
            || self.tokens_left.is_some()
            || self.requests_reset_in.is_some()
            || self.tokens_reset_in.is_some()
            || self.refused_for.is_some()
    }
}

/// A reading as it comes back out of the database, with when it was taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored {
    pub reading: Reading,
    /// Unix seconds at which the reply this came from arrived.
    pub seen_at: i64,
}

/// What the ledger can say about a provider right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Nothing recorded, or nothing that still describes anything. The honest answer for a
    /// provider that reports no such headers, a key that has never been used, and a count
    /// so old that the window it belonged to is gone.
    Unknown,
    /// There is headroom. The figures are what was reported, and any of them may be absent.
    Clear {
        requests_left: Option<u64>,
        tokens_left: Option<u64>,
        /// The thinner of the two margins as a percentage of its own limit, where both a
        /// remaining count and a limit were reported. The thinner one, because an allowance
        /// is spent when its *first* half runs out: plenty of requests left is no comfort
        /// when the tokens are gone.
        left_percent: Option<u64>,
    },
    /// The provider has refused, or has reported nothing left and the window it belongs to
    /// has not yet rolled over.
    Spent {
        /// Seconds until it clears, where that is known. None is a real answer and not a
        /// zero: a provider can report `remaining: 0` without saying when it refills, and
        /// "clears in 0 seconds" would be a promise nothing supports.
        clears_in: Option<u64>,
    },
}

/// Unix seconds now, as the only clock reading in this module.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// What a stored reading means at a given moment.
///
/// A pure function of the row and the time, so every branch below is testable without a
/// database, a clock or a provider -- the same split `auto::decide` is built on, and for the
/// same reason: this is the part that has to be right.
pub fn standing(stored: Option<Stored>, now: i64) -> Standing {
    let Some(stored) = stored else {
        return Standing::Unknown;
    };
    let reading = stored.reading;
    let age = now.saturating_sub(stored.seen_at);
    let remaining = |window: u64| (window as i64).saturating_sub(age).max(0) as u64;

    // The provider's own refusal, first and on its own terms. A `retry-after` outranks every
    // count in the row: the counts are a description of an allowance, and this is an
    // instruction about a connection.
    if let Some(refused) = reading.refused_for {
        let left = remaining(refused);
        if left > 0 {
            return Standing::Spent {
                clears_in: Some(left),
            };
        }
    }

    /* Whether a counter still describes anything, which is one question asked of each
    counter separately rather than of the row as a whole.

    A count is believed while its own window is still running. Once that window has rolled
    over, the count describes an allowance that has since been replaced -- a zero included,
    which is the whole point. A counter that named no window at all is believed only while
    the reading is fresh: there is nothing in the row that can say whether its window has
    turned over, and the one thing that must not happen is a zero with no reset time
    becoming permanent. It would be, left alone: Auto reads it as a closed door, routes the
    next turn to this machine instead, and so never makes the request that would have
    brought back a newer reading. Nothing in the program recovers from that, and the
    operator sees a provider that has quietly stopped being used. */
    let live = |count: Option<u64>, window: Option<u64>| match window {
        Some(window) => count.filter(|_| remaining(window) > 0),
        None => count.filter(|_| age <= STALE_AFTER_SECONDS),
    };
    let requests_left = live(reading.requests_left, reading.requests_reset_in);
    let tokens_left = live(reading.tokens_left, reading.tokens_reset_in);

    /* The wait is the one belonging to the counter that has actually run out, and where
    both have, the longer of the two -- because the allowance is not usable again until the
    last of the exhausted halves refills. An exhausted counter that named no window leaves
    the wait unknown rather than letting the other counter's window speak for it. */
    let wait_of =
        |count: Option<u64>, window: Option<u64>| (count == Some(0)).then(|| window.map(remaining));
    let waits: Vec<Option<u64>> = [
        wait_of(requests_left, reading.requests_reset_in),
        wait_of(tokens_left, reading.tokens_reset_in),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !waits.is_empty() {
        return Standing::Spent {
            clears_in: waits
                .iter()
                .copied()
                .try_fold(0, |longest, wait| wait.map(|wait| longest.max(wait))),
        };
    }

    // Nothing left that still says anything. Not spent -- an allowance whose window has
    // turned over is an allowance that has refilled -- but nothing to show either.
    if requests_left.is_none() && tokens_left.is_none() {
        return Standing::Unknown;
    }

    let share = |left: Option<u64>, limit: Option<u64>| match (left, limit) {
        (Some(left), Some(limit)) if limit > 0 => Some(left.saturating_mul(100) / limit),
        _ => None,
    };
    let left_percent = [
        share(requests_left, reading.requests_limit),
        share(tokens_left, reading.tokens_limit),
    ]
    .into_iter()
    .flatten()
    .min();

    Standing::Clear {
        requests_left,
        tokens_left,
        left_percent,
    }
}

// ------------------------------------------------------------- reading the headers

/// The reading in one response's headers, for a provider whose replies leave this machine.
///
/// `header` is asked for a name in lower case and must be case-insensitive about matching
/// it, which is what the HTTP header map in `providers.rs` already is. Taking a lookup
/// closure rather than the response itself is what lets every case below be a test with a
/// handful of strings in it instead of a live provider.
///
/// Local providers are refused outright rather than simply reporting nothing: Ollama and LM
/// Studio meter nothing because there is nothing to meter, and a row in this table for a
/// model on the operator's own disk would be the one claim the whole design is against.
pub fn reading_from(
    provider: Provider,
    header: impl Fn(&str) -> Option<String>,
    now: i64,
) -> Option<Reading> {
    if !super::auto::is_online(provider) {
        return None;
    }
    let count = |names: [&str; 2]| {
        names
            .into_iter()
            .filter_map(&header)
            .find_map(|value| value.trim().parse::<u64>().ok())
    };
    /* Both spellings of the reset, and both readings of what a reset *is*: Anthropic names
    the moment, OpenAI names the wait. `seconds_until` takes either, so the two spellings
    collapse into one question here rather than into a per-provider branch -- but the two
    *counters* do not collapse into one answer. See the note on `Reading`. */
    let reset = |names: [&str; 2]| {
        names
            .into_iter()
            .filter_map(&header)
            .find_map(|value| seconds_until(&value, now))
    };

    let reading = Reading {
        requests_left: count([
            "anthropic-ratelimit-requests-remaining",
            "x-ratelimit-remaining-requests",
        ]),
        requests_limit: count([
            "anthropic-ratelimit-requests-limit",
            "x-ratelimit-limit-requests",
        ]),
        requests_reset_in: reset([
            "anthropic-ratelimit-requests-reset",
            "x-ratelimit-reset-requests",
        ]),
        tokens_left: count([
            "anthropic-ratelimit-tokens-remaining",
            "x-ratelimit-remaining-tokens",
        ]),
        tokens_limit: count([
            "anthropic-ratelimit-tokens-limit",
            "x-ratelimit-limit-tokens",
        ]),
        tokens_reset_in: reset([
            "anthropic-ratelimit-tokens-reset",
            "x-ratelimit-reset-tokens",
        ]),
        // Read on every response rather than only on a 429, because it is only ever sent
        // when it means something, and a provider that volunteers it on a 200 is telling
        // the truth about the same thing.
        refused_for: header("retry-after").and_then(|value| seconds_until(&value, now)),
    };
    reading.says_anything().then_some(reading)
}

/// Seconds from now until the moment or the wait this header names, whichever it is.
///
/// Four shapes arrive in practice and all four are handled here, because a reset header is
/// one field whose format is a provider's own business and none of them document it as
/// stable:
///
/// * `2026-11-20T13:45:00Z` -- Anthropic, an absolute instant.
/// * `6m0s`, `1.5s`, `120ms`, `1h2m3s` -- OpenAI and Groq, a Go duration.
/// * `30` -- a bare number of seconds, which is what `retry-after` usually is.
/// * `Fri, 20 Nov 2026 13:45:00 GMT` -- an HTTP-date, the other thing RFC 9110 lets
///   `retry-after` be, and what some CDNs in front of a provider send.
/// * anything else -- None, and the field is treated as not having been sent at all.
///
/// The last line is the important one. A reset time that cannot be read is not an
/// emergency and must not become a guess: it leaves the row without a window, which
/// `standing` already knows how to be honest about.
fn seconds_until(text: &str, now: i64) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(at) = epoch_of_rfc3339(text).or_else(|| epoch_of_http_date(text)) {
        return Some(at.saturating_sub(now).max(0) as u64);
    }
    if let Ok(seconds) = text.parse::<f64>() {
        return (seconds.is_finite() && seconds >= 0.0).then_some(seconds.ceil() as u64);
    }
    seconds_of_duration(text)
}

/// A Go-style duration -- `1h2m3s`, `6m0s`, `1.5s`, `120ms` -- as whole seconds, rounded up.
///
/// Rounded up rather than down so that a wait of 1.2 seconds is never reported as one the
/// caller may already have finished. Anything with a unit this does not know, or a number it
/// cannot parse, gives None: a duration read wrongly is worse than one not read.
fn seconds_of_duration(text: &str) -> Option<u64> {
    let mut total = 0.0_f64;
    let mut number = String::new();
    let mut unit = String::new();

    let flush = |number: &mut String, unit: &mut String, total: &mut f64| -> Option<()> {
        if number.is_empty() {
            return None;
        }
        let value: f64 = number.parse().ok()?;
        let multiplier = match unit.as_str() {
            "ms" => 0.001,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            // Microseconds and nanoseconds are in Go's grammar and never in one of these
            // headers; they are taken rather than refused only so that a `500µs` cannot
            // make the whole field unreadable.
            "us" | "µs" | "ns" => 0.0,
            _ => return None,
        };
        *total += value * multiplier;
        number.clear();
        unit.clear();
        Some(())
    };

    for ch in text.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            if !unit.is_empty() {
                flush(&mut number, &mut unit, &mut total)?;
            }
            number.push(ch);
        } else {
            unit.push(ch);
        }
    }
    // The last part has to be read too, and `flush` refuses an empty one, so reaching the
    // line below means at least one number with a known unit was read.
    flush(&mut number, &mut unit, &mut total)?;

    (total.is_finite() && total >= 0.0).then(|| total.ceil() as u64)
}

/// Unix seconds for an RFC 3339 instant in the one shape these headers use: UTC, to the
/// second, with `Z` or a numeric offset.
///
/// Hand-rolled because the alternative is a date-time crate added to the build for one
/// header field, and because the shape is fixed: what arrives is a timestamp a server
/// generated, not a date a person typed. Anything that does not match is None, which is
/// read as "no reset window" rather than as a time -- so the failure mode of this function
/// is the router behaving as it did before the ledger existed.
fn epoch_of_rfc3339(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if bytes[10] != b'T' && bytes[10] != b't' && bytes[10] != b' ' {
        return None;
    }
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let year = number(0..4)?;
    let month = number(5..7)?;
    let day = number(8..10)?;
    let hour = number(11..13)?;
    let minute = number(14..16)?;
    let second = number(17..19)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    // The offset, where there is one. A `+02:00` means the instant named is two hours
    // earlier in UTC than its digits read, so the offset is subtracted.
    // Fractional seconds come first and are dropped -- a reset window is never finer than
    // a second -- so what is left is the offset alone, `Z` or `+02:00`, however many digits
    // the fraction had.
    let tail = &text[19..];
    let tail = tail
        .strip_prefix('.')
        .map(|fraction| fraction.trim_start_matches(|c: char| c.is_ascii_digit()))
        .unwrap_or(tail);
    let offset = if tail == "Z" || tail == "z" || tail.is_empty() {
        0
    } else {
        let sign = match tail.chars().next()? {
            '+' => 1,
            '-' => -1,
            _ => return None,
        };
        let digits = &tail[1..];
        let (hours, minutes) = digits.split_once(':')?;
        sign * (hours.parse::<i64>().ok()? * 3600 + minutes.parse::<i64>().ok()? * 60)
    };

    Some((days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second) - offset)
}

/// Unix seconds for an HTTP-date in its one current form, IMF-fixdate:
/// `Fri, 20 Nov 2026 13:45:00 GMT`.
///
/// RFC 9110 has senders use only this form. The two obsolete ones (RFC 850 and asctime)
/// are not read: a server old enough to send them is not in front of a model provider, and
/// a field read as nothing leaves the row without a refusal window, which is the safe way
/// for this to fail.
fn epoch_of_http_date(text: &str) -> Option<i64> {
    let mut parts = text.split_whitespace();
    let weekday = parts.next()?;
    if weekday.len() != 4 || !weekday.ends_with(',') {
        return None;
    }
    let day = parts.next()?.parse::<i64>().ok()?;
    let month = match parts.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    // Four digits and no more, as the form has it. A longer year would parse, and then
    // overflow the arithmetic below -- a panic in a debug build, a nonsense wait in a
    // release one -- so it is refused here rather than trusted.
    let year = parts.next()?;
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year = year.parse::<i64>().ok()?;
    let mut clock = parts.next()?.split(':').map(|n| n.parse::<i64>().ok());
    let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next()??);
    if clock.next().is_some() || parts.next()? != "GMT" || parts.next().is_some() {
        return None;
    }
    if !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Days from 1970-01-01 to a calendar date, by Howard Hinnant's `days_from_civil`.
///
/// The shifted-era algorithm rather than a loop over years, because it is exact for every
/// date in range including leap years and century rules, and short enough to read.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

// ------------------------------------------------------------- the handover to the database

/// What the last response from each provider said, waiting to be written down.
///
/// A process-wide slot rather than a parameter threaded through every call, for the same
/// reason `LOCAL_FACTS` and `NO_NATIVE_TOOLS` in `providers.rs` are: that module holds no
/// database handle and should not start holding one. One HTTP funnel writes here, and
/// `LlmEngine::absorb_provider_readings` takes what is here and persists it -- so the
/// coupling is a small plain struct rather than a storage layer reaching into a wire format.
///
/// It is keyed on the provider and each note replaces the last, so it holds at most one
/// entry per provider whether or not anything comes to empty it. A static map behind a
/// mutex that something else must drain is the shape of a leak; this one cannot grow.
static PENDING: LazyLock<Mutex<HashMap<&'static str, Stored>>> = LazyLock::new(Default::default);

/// Notes what a response said, replacing anything not yet written for that provider.
///
/// Last one wins, which is right because the newest reading describes the newest state of
/// the allowance, and wrong in no case that matters: two replies from one provider inside a
/// single turn are the same window, read twice.
pub fn note(provider: Provider, reading: Reading, seen_at: i64) {
    if !reading.says_anything() {
        return;
    }
    if let Ok(mut pending) = PENDING.lock() {
        pending.insert(provider.key(), Stored { reading, seen_at });
    }
}

/// Takes everything noted since the last call, leaving the slot empty.
pub fn take_pending() -> Vec<(Provider, Stored)> {
    let Ok(mut pending) = PENDING.lock() else {
        return Vec::new();
    };
    pending
        .drain()
        .map(|(key, stored)| (Provider::from_key(key), stored))
        .collect()
}

/// Forgets what has been noted and not yet written. For tests, which share one process and
/// would otherwise see each other's readings.
#[cfg(test)]
pub fn forget_pending() {
    if let Ok(mut pending) = PENDING.lock() {
        pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_lowercase(), v.to_string()))
            .collect();
        move |name: &str| {
            owned
                .iter()
                .find(|(key, _)| key == &name.to_lowercase())
                .map(|(_, value)| value.clone())
        }
    }

    fn stored(reading: Reading, seen_at: i64) -> Option<Stored> {
        Some(Stored { reading, seen_at })
    }

    #[test]
    fn a_provider_that_reports_nothing_leaves_the_ledger_empty() {
        let reading = reading_from(
            Provider::Gemini,
            headers(&[("content-type", "application/json")]),
            1_000,
        );
        assert_eq!(reading, None);
    }

    #[test]
    fn a_local_provider_is_never_metered_even_if_something_sends_the_headers() {
        let reading = reading_from(
            Provider::Ollama,
            headers(&[("x-ratelimit-remaining-requests", "4")]),
            1_000,
        );
        assert_eq!(reading, None);
    }

    #[test]
    fn anthropics_spelling_is_read_with_its_absolute_reset() {
        let reading = reading_from(
            Provider::Anthropic,
            headers(&[
                ("anthropic-ratelimit-requests-limit", "50"),
                ("anthropic-ratelimit-requests-remaining", "11"),
                ("anthropic-ratelimit-requests-reset", "2026-11-20T13:45:00Z"),
            ]),
            // 2026-11-20T13:43:00Z, two minutes before the reset.
            1_795_182_180,
        )
        .expect("a reading");
        assert_eq!(reading.requests_left, Some(11));
        assert_eq!(reading.requests_limit, Some(50));
        assert_eq!(reading.requests_reset_in, Some(120));
    }

    #[test]
    fn the_openai_spelling_is_read_with_its_duration_reset() {
        let reading = reading_from(
            Provider::OpenAi,
            headers(&[
                ("x-ratelimit-limit-tokens", "30000"),
                ("x-ratelimit-remaining-tokens", "1500"),
                ("x-ratelimit-reset-tokens", "6m0s"),
            ]),
            1_000,
        )
        .expect("a reading");
        assert_eq!(reading.tokens_left, Some(1500));
        assert_eq!(reading.tokens_limit, Some(30000));
        assert_eq!(reading.tokens_reset_in, Some(360));
    }

    #[test]
    fn a_gateway_is_read_in_whichever_family_it_passes_through() {
        let anthropic_shaped = reading_from(
            Provider::Gateway,
            headers(&[("anthropic-ratelimit-tokens-remaining", "9")]),
            1_000,
        )
        .expect("a reading");
        assert_eq!(anthropic_shaped.tokens_left, Some(9));

        let openai_shaped = reading_from(
            Provider::Gateway,
            headers(&[("x-ratelimit-remaining-tokens", "9")]),
            1_000,
        )
        .expect("a reading");
        assert_eq!(openai_shaped.tokens_left, Some(9));
    }

    #[test]
    fn each_counter_keeps_its_own_reset_rather_than_the_longest_of_them() {
        let reading = reading_from(
            Provider::Groq,
            headers(&[
                ("x-ratelimit-reset-requests", "1s"),
                ("x-ratelimit-reset-tokens", "4m"),
            ]),
            1_000,
        )
        .expect("a reading");
        assert_eq!(reading.requests_reset_in, Some(1));
        assert_eq!(reading.tokens_reset_in, Some(240));
    }

    #[test]
    fn a_retry_after_is_read_as_a_refusal_in_seconds() {
        let reading = reading_from(
            Provider::Anthropic,
            headers(&[("retry-after", "30")]),
            1_000,
        )
        .expect("a reading");
        assert_eq!(reading.refused_for, Some(30));
    }

    #[test]
    fn a_reset_header_in_a_shape_nobody_recognises_is_treated_as_not_sent() {
        let reading = reading_from(
            Provider::OpenAi,
            headers(&[
                ("x-ratelimit-remaining-requests", "3"),
                ("x-ratelimit-reset-requests", "next tuesday"),
            ]),
            1_000,
        )
        .expect("a reading");
        assert_eq!(reading.requests_left, Some(3));
        assert_eq!(reading.requests_reset_in, None);
    }

    #[test]
    fn durations_in_every_shape_these_providers_send() {
        assert_eq!(seconds_of_duration("1s"), Some(1));
        assert_eq!(seconds_of_duration("6m0s"), Some(360));
        assert_eq!(seconds_of_duration("1h2m3s"), Some(3723));
        assert_eq!(seconds_of_duration("1.5s"), Some(2));
        assert_eq!(seconds_of_duration("120ms"), Some(1));
        assert_eq!(seconds_of_duration("soon"), None);
    }

    #[test]
    fn an_rfc3339_instant_with_an_offset_is_not_read_as_utc() {
        // The same instant, written two ways. Reading the offset as nothing would put these
        // two hours apart, which on a four-minute window is the whole figure.
        let utc = epoch_of_rfc3339("2026-11-20T11:45:00Z").expect("utc");
        let offset = epoch_of_rfc3339("2026-11-20T13:45:00+02:00").expect("with an offset");
        assert_eq!(utc, offset);
    }

    #[test]
    fn fractional_seconds_do_not_stop_an_instant_being_read() {
        let plain = epoch_of_rfc3339("2026-11-20T13:45:00Z").expect("plain");
        let fractional = epoch_of_rfc3339("2026-11-20T13:45:00.123456Z").expect("fractional");
        assert_eq!(plain, fractional);
    }

    #[test]
    fn fractional_seconds_and_an_offset_together_are_read() {
        let utc = epoch_of_rfc3339("2026-11-20T11:45:00Z").expect("utc");
        let both = epoch_of_rfc3339("2026-11-20T13:45:00.123+02:00").expect("both");
        assert_eq!(utc, both);
        let west = epoch_of_rfc3339("2026-11-20T06:45:00.5-05:00").expect("west");
        assert_eq!(utc, west);
        // Something that only looks like a fraction followed by a zone is still refused.
        assert_eq!(epoch_of_rfc3339("2026-11-20T13:45:00.12xZ"), None);
        assert_eq!(epoch_of_rfc3339("2026-11-20T13:45:00junkZ"), None);
    }

    #[test]
    fn a_retry_after_given_as_a_date_is_read_as_the_wait_until_then() {
        let at = epoch_of_rfc3339("2026-11-20T13:45:00Z").expect("instant");
        assert_eq!(
            epoch_of_http_date("Fri, 20 Nov 2026 13:45:00 GMT"),
            Some(at)
        );
        let reading = reading_from(
            Provider::Anthropic,
            headers(&[("retry-after", "Fri, 20 Nov 2026 13:45:00 GMT")]),
            at - 90,
        )
        .expect("a reading");
        assert_eq!(reading.refused_for, Some(90));
        // The obsolete forms, and a date in someone else's zone, are not guessed at.
        assert_eq!(epoch_of_http_date("Friday, 20-Nov-26 13:45:00 GMT"), None);
        assert_eq!(epoch_of_http_date("Fri Nov 20 13:45:00 2026"), None);
        assert_eq!(epoch_of_http_date("Fri, 20 Nov 2026 13:45:00 PST"), None);
        assert_eq!(epoch_of_http_date("Fri, 20 Nov 2026 13:45 GMT"), None);
        // A year the form does not allow is refused before it can overflow anything.
        assert_eq!(
            epoch_of_http_date("Fri, 20 Nov 999999999999 13:45:00 GMT"),
            None
        );
        assert_eq!(epoch_of_http_date("Fri, 20 Nov -2026 13:45:00 GMT"), None);
    }

    #[test]
    fn a_date_that_is_not_one_is_refused_rather_than_guessed_at() {
        assert_eq!(epoch_of_rfc3339("2026-13-01T00:00:00Z"), None);
        assert_eq!(epoch_of_rfc3339("not a time at all"), None);
        assert_eq!(epoch_of_rfc3339(""), None);
    }

    #[test]
    fn nothing_recorded_is_unknown_rather_than_clear() {
        assert_eq!(standing(None, 1_000), Standing::Unknown);
    }

    #[test]
    fn a_retry_after_that_has_not_elapsed_is_the_one_thing_that_closes_the_door() {
        let row = stored(
            Reading {
                refused_for: Some(60),
                ..Reading::default()
            },
            1_000,
        );
        assert_eq!(
            standing(row, 1_020),
            Standing::Spent {
                clears_in: Some(40)
            }
        );
    }

    #[test]
    fn a_refusal_that_has_elapsed_stops_closing_it() {
        let row = stored(
            Reading {
                refused_for: Some(60),
                requests_left: Some(5),
                ..Reading::default()
            },
            1_000,
        );
        assert!(!matches!(standing(row, 1_100), Standing::Spent { .. }));
    }

    #[test]
    fn nothing_left_is_spent_until_its_own_window_rolls_over() {
        let row = stored(
            Reading {
                requests_left: Some(0),
                requests_reset_in: Some(100),
                ..Reading::default()
            },
            1_000,
        );
        assert_eq!(
            standing(row, 1_040),
            Standing::Spent {
                clears_in: Some(60)
            }
        );
        // Past the reset, the zero describes an allowance that has been replaced, and
        // there is nothing else in the row to show.
        assert_eq!(standing(row, 1_200), Standing::Unknown);
    }

    #[test]
    fn nothing_left_and_no_window_is_spent_without_claiming_when_it_clears() {
        let row = stored(
            Reading {
                tokens_left: Some(0),
                ..Reading::default()
            },
            1_000,
        );
        assert_eq!(standing(row, 1_010), Standing::Spent { clears_in: None });
    }

    #[test]
    fn a_zero_that_named_no_reset_stops_being_believed_rather_than_closing_the_door_forever() {
        /* The deadlock this guards: Auto reads Spent, routes the turn to this machine
        instead, and so never makes the request that would bring back a newer reading. A
        zero with no reset time would otherwise refuse the provider until something else
        happened to use it. */
        let row = stored(
            Reading {
                tokens_left: Some(0),
                ..Reading::default()
            },
            1_000,
        );
        assert_eq!(standing(row, 1_010), Standing::Spent { clears_in: None });
        assert_eq!(
            standing(row, 1_000 + STALE_AFTER_SECONDS + 1),
            Standing::Unknown,
            "an unexplained zero must not be permanent"
        );
    }

    #[test]
    fn a_counter_that_has_run_out_waits_on_its_own_window_and_not_the_other_one() {
        // Requests gone and back in a second; tokens plentiful with four minutes on their
        // window. Reading one wait for the whole row refused this provider for four
        // minutes when it was ready again in one.
        let row = stored(
            Reading {
                requests_left: Some(0),
                requests_reset_in: Some(1),
                tokens_left: Some(1_000),
                tokens_limit: Some(30_000),
                tokens_reset_in: Some(240),
                ..Reading::default()
            },
            1_000,
        );
        assert_eq!(standing(row, 1_000), Standing::Spent { clears_in: Some(1) });
        assert!(
            !matches!(standing(row, 1_002), Standing::Spent { .. }),
            "the requests window has turned over, so the provider is usable again"
        );
    }

    #[test]
    fn both_counters_exhausted_waits_for_the_later_of_the_two() {
        let row = stored(
            Reading {
                requests_left: Some(0),
                requests_reset_in: Some(30),
                tokens_left: Some(0),
                tokens_reset_in: Some(240),
                ..Reading::default()
            },
            1_000,
        );
        assert_eq!(
            standing(row, 1_000),
            Standing::Spent {
                clears_in: Some(240)
            }
        );
        // The requests half has refilled; the tokens half has not, so it is still shut.
        assert_eq!(
            standing(row, 1_100),
            Standing::Spent {
                clears_in: Some(140)
            }
        );
    }

    #[test]
    fn an_exhausted_counter_with_no_window_leaves_the_wait_unknown_even_beside_one_that_has() {
        // The tokens window says nothing about when the requests allowance comes back, and
        // borrowing it would be stating a time on no evidence.
        let row = stored(
            Reading {
                requests_left: Some(0),
                tokens_left: Some(900),
                tokens_reset_in: Some(240),
                ..Reading::default()
            },
            1_000,
        );
        assert_eq!(standing(row, 1_010), Standing::Spent { clears_in: None });
    }

    #[test]
    fn a_counter_whose_window_turned_over_stops_being_shown_while_the_other_still_is() {
        let row = stored(
            Reading {
                requests_left: Some(7),
                requests_limit: Some(50),
                requests_reset_in: Some(10),
                tokens_left: Some(900),
                tokens_limit: Some(30_000),
                tokens_reset_in: Some(600),
                ..Reading::default()
            },
            1_000,
        );
        assert_eq!(
            standing(row, 1_060),
            Standing::Clear {
                requests_left: None,
                tokens_left: Some(900),
                left_percent: Some(3),
            }
        );
    }

    #[test]
    fn the_thinner_of_the_two_margins_is_the_one_reported() {
        let row = stored(
            Reading {
                requests_left: Some(45),
                requests_limit: Some(50),
                requests_reset_in: Some(600),
                tokens_left: Some(300),
                tokens_limit: Some(30_000),
                tokens_reset_in: Some(600),
                ..Reading::default()
            },
            1_000,
        );
        assert_eq!(
            standing(row, 1_010),
            Standing::Clear {
                requests_left: Some(45),
                tokens_left: Some(300),
                // One percent of the tokens, not ninety of the requests.
                left_percent: Some(1),
            }
        );
    }

    #[test]
    fn a_count_with_no_window_goes_unknown_once_it_is_too_old_to_mean_anything() {
        let row = stored(
            Reading {
                requests_left: Some(7),
                requests_limit: Some(50),
                ..Reading::default()
            },
            1_000,
        );
        assert!(matches!(standing(row, 1_060), Standing::Clear { .. }));
        assert_eq!(
            standing(row, 1_000 + STALE_AFTER_SECONDS + 1),
            Standing::Unknown
        );
    }

    #[test]
    fn a_thin_margin_is_shown_and_never_treated_as_a_closed_door() {
        let row = stored(
            Reading {
                requests_left: Some(1),
                requests_limit: Some(50),
                requests_reset_in: Some(60),
                ..Reading::default()
            },
            1_000,
        );
        assert!(!matches!(standing(row, 1_010), Standing::Spent { .. }));
    }

    #[test]
    fn a_reading_that_says_nothing_is_never_noted_over_one_that_said_something() {
        forget_pending();
        note(
            Provider::Anthropic,
            Reading {
                requests_left: Some(4),
                ..Reading::default()
            },
            1_000,
        );
        note(Provider::Anthropic, Reading::default(), 2_000);
        let pending = take_pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].1.reading.requests_left, Some(4));
        assert_eq!(pending[0].1.seen_at, 1_000);
    }
}

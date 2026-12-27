//! Cutting the middle out of a text, around a line that says how much is gone.

use std::borrow::Cow;

use ml_protocol::{Json, Secrets, Style, text};

/// Fewer characters than this say nothing.
pub(crate) const MIN_FRAGMENT: usize = 200;
/// Room for the line about the rest within the allowance of a message.
const NOTE_ROOM: usize = 80;
const BEFORE_COUNT: &str = "\n[... ";
const AFTER_COUNT: &str = " characters omitted by compaction ...]\n";

/// Keeps `keep` characters of a text that has more, half from each end.
pub(crate) fn middle(text: &str, keep: usize) -> String {
    let head = text::head(text, keep / 2);
    let tail = text::tail(text, keep - keep / 2);
    let omitted = text::commas(omitted(&text[head.len()..text.len() - tail.len()]));
    format!("{head}{BEFORE_COUNT}{omitted}{AFTER_COUNT}{tail}")
}

/// How many characters go with `gone`. A line that an earlier cut left there counts for
/// what it stands for, so that a text which is cut twice still says how much is missing.
fn omitted(mut gone: &str) -> u64 {
    let mut omitted = text::len(gone) as u64;
    while let Some((_, rest)) = gone.split_once(BEFORE_COUNT) {
        let digits = rest.find(|character: char| !matches!(character, '0'..='9' | ','));
        let (number, after) = rest.split_at(digits.unwrap_or(rest.len()));
        gone = rest;
        if let (Some(count), Some(after)) = (grouped(number), after.strip_prefix(AFTER_COUNT)) {
            let line = BEFORE_COUNT.len() + number.len() + AFTER_COUNT.len();
            omitted = (omitted - line as u64).saturating_add(count);
            gone = after;
        }
    }
    omitted
}

/// Reads up to fifteen digits that commas divide into groups of three.
fn grouped(number: &str) -> Option<u64> {
    let mut groups = number.split(',').map(str::len);
    let first = matches!(groups.next(), Some(1..=3));
    let regular = first && groups.all(|digits| digits == 3) && number.len() <= 19;
    let digits = number.replace(',', "");
    digits.parse().ok().filter(|_| regular)
}

/// The characters of JSON that a user message with this text takes. Without what goes
/// around the text, a run of messages with one word each would look free.
pub(crate) fn cost(text: &str) -> usize {
    r#"{"role": "user", "content": ""}"#.len() + Json::from(text).write(Style::PYTHON).len()
}

/// `text` if it costs at most `allowance`. Otherwise masked, because a cut can halve a
/// secret, and cut until it does; `None` if too little would be left.
pub(crate) fn fit<'a>(text: &'a str, allowance: usize, secrets: &Secrets) -> Option<Cow<'a, str>> {
    if cost(text) <= allowance {
        return Some(Cow::Borrowed(text));
    }
    let masked = secrets.mask(text).into_inner();
    let mut cost = self::cost(&masked);
    if cost <= allowance {
        return Some(Cow::Owned(masked));
    }
    // Measured after each cut and not computed once: what a character costs varies
    // twelvefold with its script, and the ends that stay need not be typical.
    let mut keep = allowance.saturating_sub(NOTE_ROOM) * text::len(&masked) / cost;
    while keep >= MIN_FRAGMENT {
        let clipped = middle(&masked, keep);
        cost = self::cost(&clipped);
        if cost <= allowance {
            return Some(Cow::Owned(clipped));
        }
        // Less every time, because the cost is above the allowance.
        keep = keep * allowance / cost;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets(value: &str) -> Secrets {
        Secrets::new([("A_TOKEN".to_owned(), value.to_owned())])
    }

    #[test]
    fn both_ends_stay_and_the_line_counts_the_rest() {
        assert_eq!(
            middle("0123456789", 5),
            "01\n[... 5 characters omitted by compaction ...]\n789"
        );
        let text = "界".repeat(1_500) + "🌱";
        let line = "\n[... 1,301 characters omitted by compaction ...]\n";
        let (head, tail) = ("界".repeat(100), "界".repeat(99));
        assert_eq!(middle(&text, 200), format!("{head}{line}{tail}🌱"));
    }

    #[test]
    fn a_second_cut_counts_what_the_first_one_took() {
        let once = middle(&"a".repeat(10_000), 1_000);
        let twice = middle(&once, 401);
        assert!(twice.contains("\n[... 9,599 characters omitted"), "{twice}");
    }

    #[test]
    fn only_the_line_of_a_cut_counts_for_more_than_its_length() {
        let line = |number: &str| format!("{BEFORE_COUNT}{number}{AFTER_COUNT}");
        for (number, count) in [("0", 0), ("999", 999), ("1,234", 1_234)] {
            assert_eq!(omitted(&line(number)), count);
            assert_eq!(omitted(&format!("é{}é", line(number))), count + 2);
        }
        assert_eq!(omitted(&line(&line("7"))), 6 + 7 + 39);
        for number in [
            "",
            ",",
            "1,",
            ",123",
            "1234",
            "1,23",
            "+12",
            "١٢",
            "0,123,456,789,012,345",
            "1 ",
        ] {
            let text = line(number);
            assert_eq!(omitted(&text), text::len(&text) as u64, "{number:?}");
        }
        // Between two lines that share a line break, only the first one has both of its own.
        let two = line("5") + &line("6")[1..];
        assert_eq!(omitted(&two), 5 + line("6").len() as u64 - 1);
    }

    #[test]
    fn lines_that_nobody_cut_do_no_harm() {
        let line = format!("{BEFORE_COUNT}999,999,999,999,999{AFTER_COUNT}");
        assert_eq!(omitted(&line.repeat(20_000)), u64::MAX);
        let starts = BEFORE_COUNT.repeat(300_000);
        assert_eq!(omitted(&starts), starts.len() as u64);
    }

    #[test]
    fn a_text_is_cut_only_if_it_costs_more_than_allowed() {
        let (text, none) = ("a".repeat(1_000), Secrets::default());
        assert_eq!(cost(&text), 1_033);
        assert!(matches!(fit(&text, 1_033, &none), Some(Cow::Borrowed(_))));
        let cut = fit(&text, 1_032, &none).unwrap();
        assert!(cut.contains("characters omitted"), "{cut}");
        // Two hundred characters are the least that is kept.
        assert!(fit(&text, 287, &none).is_some());
        assert_eq!(fit(&text, 286, &none), None);
    }

    #[test]
    fn a_cut_text_costs_no_more_than_allowed_in_any_script() {
        let unlike = "🌱".repeat(150) + &"a".repeat(3_000) + &"\u{1}".repeat(150);
        for text in [&unlike, &"界\"".repeat(900), &"a🌱".repeat(900)] {
            for allowance in (0..2_600).step_by(7) {
                if let Some(cut) = fit(text, allowance, &Secrets::default()) {
                    assert!(cost(&cut) <= allowance, "{allowance}: {}", cost(&cut));
                    assert!(text::len(&cut) > MIN_FRAGMENT);
                }
            }
        }
    }

    #[test]
    fn a_secret_is_masked_before_the_cut_and_only_then() {
        let secret = "XYZXYZXYZ";
        let text = format!("{}{secret}", "a".repeat(1_000));
        let whole = fit(&text, 2_000, &secrets(secret)).unwrap();
        assert_eq!(whole, text, "what fits is not touched");
        for before in 60..260 {
            let text = "a".repeat(before) + secret + &"b".repeat(1_000);
            let cut = fit(&text, 400, &secrets(secret)).unwrap();
            assert!(!cut.contains(['X', 'Y', 'Z']), "{before}: {cut}");
        }
        // Enough of it goes with the secrets for the rest to stay whole.
        let (text, secrets) = (secret.repeat(100) + "end", secrets(&secret.repeat(2)));
        let masked = "<secret-hidden>".repeat(50) + "end";
        assert_eq!(fit(&text, cost(&masked), &secrets).unwrap(), masked);
        let cut = fit(&text, cost(&masked) - 1, &secrets).unwrap();
        assert!(cut.contains("characters omitted"), "{cut}");
    }
}

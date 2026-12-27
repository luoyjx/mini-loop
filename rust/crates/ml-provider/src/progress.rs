//! Showing an answer while it is written.

use std::ops::Range;
use std::time::{Duration, Instant};

use ml_protocol::{Event, Object, Secrets, ids, object, text};

use crate::{Delta, Host};

/// Pieces are held back until this many characters have come …
const CHARACTERS: usize = 200;
/// … or until this much time has passed, so that a fast model does not make an event of
/// every token.
const INTERVAL: Duration = Duration::from_millis(200);

/// The pieces of one reply on their way to clients.
pub(crate) struct Pieces<'a> {
    pub(crate) stream_id: String,
    /// The part of the answer that clients have seen. As it came, not masked.
    pub(crate) shown: String,
    secrets: &'a Secrets,
    /// The values that `secrets` hides.
    hidden: &'a [String],
    /// What was not emitted yet.
    waiting: String,
    /// Which parts of that are the answer, and not the reasoning before it.
    spoken: Vec<Range<usize>>,
    /// How many characters have come since it was last looked at, and when that was. A part
    /// that may be a secret can stay for long, and is not searched again for every token.
    fresh: usize,
    looked_at: Instant,
}

impl<'a> Pieces<'a> {
    /// Tells clients that a reply begins. What they were shown of an earlier attempt no
    /// longer counts, because this one is written anew.
    pub(crate) fn start(
        secrets: &'a Secrets,
        hidden: &'a [String],
        now: Instant,
        host: &mut dyn Host,
    ) -> Pieces<'a> {
        let pieces = Pieces {
            stream_id: format!("stream_{}", ids::random_hex(8)),
            shown: String::new(),
            secrets,
            hidden,
            waiting: String::new(),
            spoken: Vec::new(),
            fresh: 0,
            looked_at: now,
        };
        host.emit(Event::progress("stream_start", pieces.label(Object::new())));
        pieces
    }

    pub(crate) fn add(&mut self, piece: Delta<'_>, now: Instant, host: &mut dyn Host) {
        let (piece, spoken) = match piece {
            Delta::Text(piece) => (piece, true),
            Delta::Thinking(piece) => (piece, false),
        };
        if piece.is_empty() {
            return;
        }
        let start = self.waiting.len();
        self.waiting.push_str(piece);
        if spoken {
            self.spoken.push(start..self.waiting.len());
        }
        self.fresh += text::len(piece);
        if self.fresh >= CHARACTERS || now.duration_since(self.looked_at) >= INTERVAL {
            (self.fresh, self.looked_at) = (0, now);
            self.emit(self.decided(), host);
        }
    }

    /// Emits what is left of a reply that is complete.
    pub(crate) fn finish(mut self, host: &mut dyn Host) {
        self.emit(self.waiting.len(), host);
    }

    /// Emits the first `end` bytes of what is waiting.
    fn emit(&mut self, end: usize, host: &mut dyn Host) {
        if end == 0 {
            return;
        }
        let rest = self.waiting.split_off(end);
        let ready = std::mem::replace(&mut self.waiting, rest);
        for part in std::mem::take(&mut self.spoken) {
            if part.start < end {
                self.shown.push_str(&ready[part.start..part.end.min(end)]);
            }
            if part.end > end {
                self.spoken.push(part.start.max(end) - end..part.end - end);
            }
        }
        let masked = self.secrets.mask(&ready).into_inner();
        let fields = self.label(object! {"text" => masked});
        host.emit(Event::progress("assistant_delta", fields));
    }

    /// The model does not say in advance whether a tool call follows, so everything is a
    /// comment until the whole reply is there.
    fn label(&self, mut fields: Object) -> Object {
        fields.insert("stream_id", &self.stream_id);
        fields.insert("phase", "commentary");
        fields.insert("provisional", true);
        fields
    }

    /// How much of what is waiting can be emitted without showing a part of a secret. The
    /// rest may be the beginning of one whose end has not arrived.
    fn decided(&self) -> usize {
        let starts = self.hidden.iter().map(|value| open(&self.waiting, value));
        let mut end = starts.min().unwrap_or(self.waiting.len());
        // One secret can begin inside another. Between those two is no place to cut
        // either: the first one would no longer be found.
        let whole = self.secrets.mask(&self.waiting);
        loop {
            let (ready, rest) = self.waiting.split_at(end);
            let apart = [self.secrets.mask(ready), self.secrets.mask(rest)];
            if apart.map(|part| part.into_inner()).concat() == *whole {
                return end;
            }
            end = self.waiting.floor_char_boundary(end - 1);
        }
    }
}

/// The values that `secrets` hides.
pub(crate) fn hidden_values(secrets: &Secrets) -> Vec<String> {
    secrets.redaction_values().to_vec()
}

/// Where in `text` a `secret` begins that is not complete at its end, or that end.
fn open(text: &str, secret: &str) -> usize {
    let unfinished = |rest: &str| {
        let same = rest
            .bytes()
            .zip(secret.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        // Masking also finds a secret with terminal control sequences between its
        // characters. Where one of those follows, the question stays open until the reply
        // is complete.
        let interrupted = same > 0 && rest.as_bytes().get(same) == Some(&0x1b);
        same < secret.len() && (same == rest.len() || interrupted)
    };
    text.char_indices()
        .map(|(at, _)| at)
        .find(|at| unfinished(&text[*at..]))
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ml_contracts::{Expect, fixture};
    use ml_protocol::{Json, Message};

    use super::*;

    /// A client that keeps what it is shown.
    #[derive(Default)]
    struct Screen(Vec<Event>);

    impl Host for Screen {
        fn emit(&mut self, event: Event) {
            self.0.push(event);
        }

        fn shorten(&self, messages: &[Arc<Message>], _retain: bool) -> Vec<Arc<Message>> {
            messages.to_vec()
        }

        fn shorten_history(&mut self, _retain: bool) {}

        fn switch_model(&mut self, _model: &str) {}
    }

    impl Screen {
        /// The pieces so far.
        fn pieces(&self) -> Vec<&str> {
            let deltas = self
                .0
                .iter()
                .filter(|event| event.kind == "assistant_delta");
            deltas.map(|event| event.fields.text("text")).collect()
        }
    }

    fn secrets(values: &[&str]) -> Secrets {
        let named = values.iter().enumerate();
        Secrets::new(named.map(|(at, value)| (format!("S{at}_TOKEN"), (*value).to_owned())))
    }

    #[test]
    fn pieces_are_shown_as_recorded() {
        let mut replayed = Vec::new();
        for case in fixture("progress").list("progress") {
            // The other cases are about other limits, which nobody can set here.
            if case.get("chars").or(case.get("duration")).is_some() {
                continue;
            }
            let (secrets, start) = (Secrets::default(), Instant::now());
            let mut screen = Screen::default();
            let mut pieces = Pieces::start(&secrets, &[], start, &mut screen);
            for piece in case.list("pieces") {
                let text = piece.text("text");
                let delta = match piece.text("kind") {
                    "thinking" => Delta::Thinking(text),
                    _ => Delta::Text(text),
                };
                let now = start + Duration::from_secs_f64(piece.at("seconds").as_f64().unwrap());
                pieces.add(delta, now, &mut screen);
            }
            let id = pieces.stream_id.clone();
            pieces.finish(&mut screen);
            let events = screen.0.iter().map(|event| {
                assert_eq!(event.fields.str("stream_id"), Some(&*id));
                let mut fields = event.fields.clone();
                fields.insert("stream_id", "<stream-id>");
                fields.insert("type", event.kind);
                fields.insert("ephemeral", event.ephemeral);
                fields
            });
            assert_eq!(&events.collect::<Json>(), case.at("events"));
            replayed.push(case.text("name").to_owned());
        }
        assert_eq!(replayed, ["defaults"]);
    }

    #[test]
    fn a_piece_waits_for_two_hundred_characters_or_a_fifth_of_a_second() {
        let (secrets, start) = (Secrets::default(), Instant::now());
        let mut screen = Screen::default();
        let mut pieces = Pieces::start(&secrets, &[], start, &mut screen);
        let after = |milliseconds| start + Duration::from_millis(milliseconds);
        let world = "\u{754c}".repeat(199);
        pieces.add(Delta::Text(&world), start, &mut screen);
        assert_eq!(screen.pieces().len(), 0);
        pieces.add(Delta::Text(""), after(900), &mut screen);
        assert_eq!(screen.pieces().len(), 0, "nothing came");
        pieces.add(Delta::Thinking("?"), start, &mut screen);
        assert_eq!(screen.pieces(), [world.clone() + "?"]);
        pieces.add(Delta::Text(&world), after(100), &mut screen);
        pieces.add(Delta::Text("!"), after(100), &mut screen);
        assert_eq!(
            screen.pieces()[1],
            world.clone() + "!",
            "the count begins anew"
        );
        pieces.add(Delta::Text("a"), after(299), &mut screen);
        assert_eq!(screen.pieces().len(), 2);
        pieces.add(Delta::Text("b"), after(300), &mut screen);
        assert_eq!(screen.pieces()[2], "ab");
        pieces.add(Delta::Text("c"), after(300), &mut screen);
        assert_eq!(
            pieces.shown,
            format!("{world}{world}!ab"),
            "what clients saw of the answer"
        );
        pieces.finish(&mut screen);
        assert_eq!(screen.pieces()[3], "c");
    }

    #[test]
    fn wherever_a_secret_is_split_no_part_of_it_is_shown() {
        for (values, text) in [
            (
                &["hunter-22"][..],
                "x hunter-22, hunter-2 hunter-22hunter-22 hunt",
            ),
            (
                &["\u{754c}\u{1f642}\u{754c}\u{1f642}\u{754c}\u{1f642}\u{754c}\u{1f642}"],
                "a\u{754c}\u{1f642}\u{754c}\u{1f642}\u{754c}\u{1f642}\u{754c}\u{1f642}\u{754c}\u{1f642}b",
            ),
            // One begins inside another, and one is a part of another.
            (
                &["abcdefgh", "ghijklmnop"],
                "abcdefghijklmnop abcdefghi ghijklmnop",
            ),
            (
                &["abcdefgh", "abcdefghijkl", "cdefghij"],
                "abcdefghij abcdefghijkl bcdefghijkl",
            ),
            (&["abababab"], "ababababababa babababab abababa"),
            // Terminal control sequences do not hide it.
            (
                &["hunter-22"],
                "hu\u{1b}[31mnter\u{1b}[0m-22 h\u{1b}[1munter hunter-22 \u{1b}[0m",
            ),
            (
                &["hunter-22"],
                "h\u{1b}]0;hunter-22\u{7}unter-22 hunter\u{1b}",
            ),
        ] {
            let secrets = secrets(values);
            let hidden = hidden_values(&secrets);
            assert_eq!(hidden.len(), values.len());
            let whole = secrets.mask(text);
            let cuts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
            for first in &cuts {
                for second in cuts.iter().filter(|second| *second >= first) {
                    let mut screen = Screen::default();
                    let start = Instant::now();
                    let mut pieces = Pieces::start(&secrets, &hidden, start, &mut screen);
                    let parts = [&text[..*first], &text[*first..*second], &text[*second..]];
                    for (at, part) in parts.into_iter().enumerate() {
                        // Each piece would be shown at once if nothing spoke against it.
                        let now = start + INTERVAL * u32::try_from(at + 1).unwrap();
                        pieces.add(Delta::Text(part), now, &mut screen);
                        let shown = secrets.mask(&pieces.shown).into_inner();
                        assert_eq!(shown, screen.pieces().concat());
                        assert!(text.starts_with(&pieces.shown));
                    }
                    pieces.finish(&mut screen);
                    assert_eq!(
                        screen.pieces().concat(),
                        *whole,
                        "{text:?} at {first} and {second}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_secret_may_begin_in_the_reasoning_and_end_in_the_answer() {
        let secrets = secrets(&["hunter-22"]);
        let hidden = hidden_values(&secrets);
        let mut screen = Screen::default();
        let start = Instant::now();
        let mut pieces = Pieces::start(&secrets, &hidden, start, &mut screen);
        pieces.add(Delta::Thinking("so: hunt"), start + INTERVAL, &mut screen);
        assert_eq!(screen.pieces(), ["so: "]);
        pieces.add(
            Delta::Text("er-22 it is"),
            start + INTERVAL * 2,
            &mut screen,
        );
        assert_eq!(screen.pieces(), ["so: ", "<secret-hidden> it is"]);
        assert_eq!(
            pieces.shown, "er-22 it is",
            "only the answer, and as it came"
        );
    }

    #[test]
    fn what_is_held_back_goes_out_with_the_next_piece_that_shows_it_is_no_secret() {
        let secrets = secrets(&["hunter-22"]);
        let hidden = hidden_values(&secrets);
        let mut screen = Screen::default();
        let start = Instant::now();
        let mut pieces = Pieces::start(&secrets, &hidden, start, &mut screen);
        let long = "x".repeat(CHARACTERS - 4);
        pieces.add(Delta::Text(&format!("{long}hunt")), start, &mut screen);
        assert_eq!(screen.pieces(), [&long]);
        assert_eq!(pieces.shown, long, "clients have not seen the rest");
        // It does not count towards the next piece. Otherwise text that is held back for
        // long would be searched again with every token.
        pieces.add(Delta::Text(&long), start, &mut screen);
        pieces.add(Delta::Text("yyy"), start, &mut screen);
        assert_eq!(screen.pieces().len(), 1);
        pieces.add(Delta::Text("z"), start, &mut screen);
        assert_eq!(screen.pieces()[1], format!("hunt{long}yyyz"));
    }

    #[test]
    fn all_values_are_known_that_are_hidden() {
        let named = [
            ("A_TOKEN", "alpha-0123"),
            ("AA_TOKEN", "beta-01234"),
            ("SHORT_TOKEN", "1234567"),
            (
                "LIMIT_TOKEN",
                "\u{754c}\u{754c}\u{754c}\u{754c}\u{754c}\u{754c}\u{754c}\u{754c}",
            ),
        ];
        let secrets = Secrets::new(named.map(|(name, value)| (name.to_owned(), value.to_owned())));
        let mut hidden = hidden_values(&secrets);
        hidden.sort();
        assert_eq!(hidden, [named[0].1, named[1].1, named[3].1]);
        assert!(hidden_values(&Secrets::default()).is_empty());
    }
}

//! How full the context is, going by what the provider counted.

use std::sync::Arc;

use ml_protocol::{Message, Object, Usage, object, text};

use crate::estimated_tokens;

/// The last exact count, and an estimate of what came since.
#[derive(Clone, Debug)]
pub struct Meter {
    last: Option<Reading>,
    /// Tokens for each token that the estimate has grown by.
    rate: f64,
    readings: u64,
    /// What the last summary left in the context, or less.
    left: Option<usize>,
}

/// What the provider counted for one request.
#[derive(Clone, Debug)]
struct Reading {
    tokens: u64,
    /// The estimate for the same messages. All that is needed later is how much another
    /// list is estimated to differ, so the messages themselves are not remembered.
    estimate: usize,
    envelope: String,
}

impl Default for Meter {
    fn default() -> Meter {
        Meter {
            last: None,
            rate: 1.0,
            readings: 0,
            left: None,
        }
    }
}

impl Meter {
    /// Takes note of what the provider counted for a request with these messages.
    /// `envelope` stands for the system prompt and the tools that went with them.
    pub fn observe(&mut self, usage: &Usage, messages: &[Arc<Message>], envelope: &str) {
        let Some(tokens) = usage.prompt_tokens() else {
            return;
        };
        let estimate = estimated_tokens(messages);
        // The rate is learned from what was added between two readings. One reading alone
        // also counts the system prompt and the tools, which the estimate never sees and
        // which do not grow with the conversation.
        if let Some(last) = &self.last
            && last.envelope == envelope
            && estimate > last.estimate
            && tokens > last.tokens
        {
            let rate = (tokens - last.tokens) as f64 / (estimate - last.estimate) as f64;
            // One strange reading must not spoil it.
            self.rate = (0.5 * self.rate + 0.5 * rate).clamp(0.2, 6.0);
        }
        self.last = Some(Reading {
            tokens,
            estimate,
            envelope: envelope.to_owned(),
        });
        self.readings += 1;
    }

    /// How many tokens a request with these messages takes. Fewer than at the last reading
    /// if the transcript has been shortened since. A reading that was taken with another
    /// envelope says nothing, and only the estimate is left until the next one.
    pub fn used(&self, messages: &[Arc<Message>], envelope: &str) -> usize {
        let estimate = estimated_tokens(messages);
        match &self.last {
            Some(last) if last.envelope == envelope => {
                let growth = (estimate as f64 - last.estimate as f64) * self.rate;
                // Drops the fraction, and turns a negative number into zero.
                (last.tokens as f64 + growth) as usize
            }
            _ => estimate,
        }
    }

    /// Takes note that a summary has replaced the conversation and left `used` tokens.
    pub fn summarized(&mut self, used: usize) {
        self.left = Some(used);
    }

    /// How much of `used` was added since the last summary, or all of it.
    ///
    /// A summary shrinks neither the system prompt nor the tools. Where those alone reach
    /// the threshold, the context is still over it afterwards, and whoever looks only at the
    /// size would have another summary written before every request.
    pub fn grown(&mut self, used: usize) -> usize {
        let Some(left) = &mut self.left else {
            return used;
        };
        // Right after a summary the size is an estimate, which can be too high. A smaller
        // one later is closer to what was left.
        *left = (*left).min(used);
        used - *left
    }

    /// What the meter knows, for events.
    pub fn snapshot(&self) -> Object {
        let last = self.last.as_ref();
        object! {
            "calibrated" => last.is_some(),
            "anchor_tokens" => last.map(|last| last.tokens),
            "anchor_envelope" => last.map(|last| &last.envelope),
            "calibration" => text::round3(self.rate),
            "observations" => self.readings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(tokens: u64) -> Usage {
        Usage(object! {"input_tokens" => 0, "cache_read_input_tokens" => tokens})
    }

    /// A list that is estimated to take so many tokens.
    fn estimated(tokens: usize) -> [Arc<Message>; 1] {
        let text = "a".repeat(tokens * 4 - r#"[{"role": "user", "content": ""}]"#.len());
        let messages = [Arc::new(Message::user(text))];
        assert_eq!(estimated_tokens(&messages), tokens);
        messages
    }

    #[test]
    fn a_reading_is_exact_for_its_own_messages() {
        let mut meter = Meter::default();
        assert_eq!(meter.used(&estimated(50), "e"), 50);
        meter.observe(&usage(0), &estimated(50), "e");
        assert_eq!(meter.used(&estimated(50), "e"), 50, "nothing was counted");
        for tokens in [3_000, 3_100, 1, 900_000] {
            meter.observe(&usage(tokens), &estimated(50), "e");
            assert_eq!(meter.used(&estimated(50), "e"), tokens as usize);
        }
    }

    #[test]
    fn growth_and_shrinking_count_from_the_last_reading() {
        let mut meter = Meter::default();
        meter.observe(&usage(3_000), &estimated(1_000), "e");
        assert_eq!(meter.used(&estimated(1_500), "e"), 3_500);
        assert_eq!(meter.used(&estimated(20), "e"), 2_020);
        // Half of the old rate and half of three tokens for each estimated one.
        meter.observe(&usage(4_500), &estimated(1_500), "e");
        assert_eq!(meter.used(&estimated(1_600), "e"), 4_700);
        meter.observe(&usage(100), &estimated(1_500), "e");
        assert_eq!(meter.used(&estimated(1_449), "e"), 0);
        assert_eq!(meter.used(&estimated(1_451), "e"), 2);
    }

    #[test]
    fn growth_counts_from_the_smallest_size_since_the_summary() {
        let mut meter = Meter::default();
        assert_eq!(meter.grown(700), 700, "without a summary everything is new");
        meter.summarized(5_000);
        assert_eq!(meter.grown(5_600), 600);
        assert_eq!(meter.grown(4_000), 0);
        assert_eq!(meter.grown(5_600), 1_600);
        meter.summarized(9_000);
        assert_eq!(meter.grown(9_100), 100);
    }

    #[test]
    fn a_strange_reading_does_not_spoil_the_rate() {
        let rate = |growth: u64| {
            let mut meter = Meter::default();
            meter.observe(&usage(1_000), &estimated(1_000), "e");
            meter.observe(&usage(1_000 + growth), &estimated(2_000), "e");
            meter.used(&estimated(12_000), "e") - 1_000 - growth as usize
        };
        assert_eq!(rate(1_000), 10_000);
        assert_eq!(rate(50_000), 60_000);
        // A prompt that did not grow tells nothing about growth.
        assert_eq!(rate(0), 10_000);
        assert_eq!(rate(500), 7_500);
        let mut meter = Meter::default();
        for step in 0..9 {
            meter.observe(
                &usage(1_000 + step),
                &estimated(1_000 * (step as usize + 1)),
                "e",
            );
        }
        assert_eq!(meter.used(&estimated(19_000), "e"), 1_008 + 2_000);
    }

    #[test]
    fn a_reading_with_another_envelope_is_set_aside() {
        let mut meter = Meter::default();
        meter.observe(&usage(9_000), &estimated(1_000), "a");
        assert_eq!(meter.used(&estimated(1_000), "b"), 1_000);
        meter.observe(&usage(20_000), &estimated(2_000), "b");
        assert_eq!(
            meter.used(&estimated(3_000), "b"),
            21_000,
            "the rate is as before"
        );
        assert_eq!(meter.used(&estimated(3_000), "a"), 3_000);
    }
}

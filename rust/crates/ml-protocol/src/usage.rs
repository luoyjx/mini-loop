//! What a model call used, as the provider counted it.

use crate::json::{Json, Object};

/// The provider's own count for one response. Fields this program does not know are kept
/// for the log.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage(pub Object);

impl Usage {
    /// The size of the prompt, or `None` if the provider did not say.
    ///
    /// Tokens read from the cache are cheaper, not absent: they fill the context window
    /// like any others. Leaving them out would report a full window as nearly empty, the
    /// more so the better the cache works.
    pub fn prompt_tokens(&self) -> Option<u64> {
        let fields = [
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ];
        let total = fields
            .iter()
            .filter_map(|name| self.0.get(name).and_then(Json::as_u64))
            .sum();
        (total > 0).then_some(total)
    }

    /// What the call costs a turn's budget, or `None` if the provider did not say.
    ///
    /// Here cached input is free. Reading a stable prefix again is what the cache is for,
    /// and charging for it would punish a long session for behaving well.
    pub fn billable_tokens(&self) -> Option<u64> {
        let fields = [
            "input_tokens",
            "cache_creation_input_tokens",
            "output_tokens",
        ];
        fields
            .iter()
            .filter_map(|name| self.0.get(name).and_then(Json::as_u64))
            .reduce(|a, b| a.saturating_add(b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object;

    #[test]
    fn the_window_counts_cached_tokens_and_the_budget_does_not() {
        let usage = Usage(object! {
            "input_tokens" => 10, "cache_read_input_tokens" => 1000, "cache_creation_input_tokens" => 200, "output_tokens" => 5,
        });
        assert_eq!(
            (usage.prompt_tokens(), usage.billable_tokens()),
            (Some(1210), Some(215))
        );
    }

    #[test]
    fn silence_is_not_zero() {
        assert_eq!(
            (
                Usage::default().prompt_tokens(),
                Usage::default().billable_tokens()
            ),
            (None, None)
        );
        let odd = Usage(object! {"input_tokens" => true, "output_tokens" => -3});
        assert_eq!(odd.billable_tokens(), None);
        assert_eq!(
            Usage(object! {"output_tokens" => 0}).billable_tokens(),
            Some(0)
        );
    }
}

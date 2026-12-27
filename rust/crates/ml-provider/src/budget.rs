//! What a turn may spend.
//!
//! The limit is on starting work, not on finishing it. What a request costs is known only
//! when its reply is there, so requests that are under way when the limit is reached
//! complete and are charged, and a turn can end above its limit by what they cost.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// The share of the limit, in percent, from which on the model is told.
const REMINDER_PERCENT: u128 = 80;

/// The tokens of one turn, shared with everything that it delegates.
#[derive(Debug)]
pub struct Budget {
    /// Zero for no limit.
    limit: u64,
    used: AtomicU64,
}

/// Proof that the budget was asked before a request.
///
/// ```compile_fail,E0451
/// let permit = ml_provider::ModelPermit { budget: todo!() };
/// ```
#[derive(Debug)]
#[must_use = "settle it with what the request cost"]
pub struct ModelPermit<'a> {
    budget: &'a Budget,
}

/// There is nothing left to spend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exhausted {
    /// Tokens used.
    pub used: u64,
    /// Tokens allowed.
    pub limit: u64,
}

impl fmt::Display for Exhausted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "turn token budget exhausted ({} of {})",
            self.used, self.limit
        )
    }
}

impl std::error::Error for Exhausted {}

impl Budget {
    /// A budget of `limit` tokens; zero means no limit.
    pub fn new(limit: u64) -> Budget {
        Budget {
            limit,
            used: AtomicU64::new(0),
        }
    }

    /// Allows one request, unless everything is spent.
    pub fn permit(&self) -> Result<ModelPermit<'_>, Exhausted> {
        match self.exhausted() {
            Some(exhausted) => Err(exhausted),
            None => Ok(ModelPermit { budget: self }),
        }
    }

    /// Says how much is spent if that is everything.
    pub fn exhausted(&self) -> Option<Exhausted> {
        let (used, limit) = (self.used(), self.limit);
        (limit > 0 && used >= limit).then_some(Exhausted { used, limit })
    }

    /// What to tell the model when most is spent and it can still finish; `None` before
    /// that and after everything is spent.
    pub fn reminder(&self) -> Option<String> {
        let (used, limit) = (self.used(), self.limit);
        let most = u128::from(used) * 100 >= u128::from(limit) * REMINDER_PERCENT;
        (most && used < limit).then(|| {
            format!(
                "<reminder>This turn has used {used} of its {limit} tokens, shared with \
                 everything it delegates. Finish or hand over what you have; no new work \
                 starts once it is spent.</reminder>"
            )
        })
    }

    fn used(&self) -> u64 {
        self.used.load(Ordering::SeqCst)
    }
}

impl ModelPermit<'_> {
    /// Charges what the request cost. A request that failed is not charged: drop the
    /// permit.
    pub fn settle(self, tokens: u64) {
        // A provider may report any number. Going round to zero would lift the limit.
        self.budget
            .used
            .update(Ordering::SeqCst, Ordering::SeqCst, |used| {
                used.saturating_add(tokens)
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spend(budget: &Budget, tokens: u64) {
        budget.permit().unwrap().settle(tokens);
    }

    #[test]
    fn work_starts_until_everything_is_spent() {
        let budget = Budget::new(100);
        assert_eq!(budget.exhausted(), None);
        spend(&budget, 99);
        assert_eq!(budget.exhausted(), None, "one below the limit");
        spend(&budget, 1);
        let spent = Exhausted {
            used: 100,
            limit: 100,
        };
        assert_eq!(budget.exhausted(), Some(spent), "at the limit");
        assert_eq!(budget.permit().unwrap_err(), spent);
        assert_eq!(
            spent.to_string(),
            "turn token budget exhausted (100 of 100)"
        );
    }

    #[test]
    fn what_is_under_way_completes_and_is_charged() {
        let budget = Budget::new(100);
        let (first, second) = (budget.permit().unwrap(), budget.permit().unwrap());
        first.settle(100);
        second.settle(60);
        assert_eq!(budget.permit().unwrap_err().used, 160);
    }

    #[test]
    fn a_permit_that_is_dropped_costs_nothing() {
        let budget = Budget::new(1);
        drop(budget.permit().unwrap());
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn zero_is_no_limit() {
        let budget = Budget::new(0);
        spend(&budget, u64::MAX);
        spend(&budget, 1);
        assert_eq!(budget.exhausted(), None);
        assert_eq!(budget.reminder(), None);
        assert_eq!(budget.used(), u64::MAX, "the count stops at the top");
    }

    #[test]
    fn the_model_is_told_while_it_can_still_finish() {
        let budget = Budget::new(1000);
        spend(&budget, 799);
        assert_eq!(budget.reminder(), None);
        spend(&budget, 1);
        assert_eq!(
            budget.reminder().unwrap(),
            "<reminder>This turn has used 800 of its 1000 tokens, shared with everything it \
             delegates. Finish or hand over what you have; no new work starts once it is \
             spent.</reminder>"
        );
        spend(&budget, 199);
        assert!(budget.reminder().is_some(), "one below the limit");
        spend(&budget, 1);
        assert_eq!(budget.reminder(), None);
    }

    #[test]
    fn the_largest_numbers_do_not_overflow() {
        let budget = Budget::new(u64::MAX);
        spend(&budget, u64::MAX - 1);
        assert!(budget.reminder().is_some());
        spend(&budget, u64::MAX);
        assert_eq!(budget.permit().unwrap_err().used, u64::MAX);
    }

    #[test]
    fn threads_share_it() {
        let budget = Budget::new(1_000_000);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| (0..10_000).for_each(|_| spend(&budget, 3)));
            }
        });
        assert_eq!(budget.used(), 60_000);
    }
}

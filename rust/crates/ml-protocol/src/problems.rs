//! Where a part of the program says that something did not work.
//!
//! What cannot be reported fails in silence. But a report that repeats every minute must
//! not grow without limit, and must not bury the one that nobody has seen yet.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

/// Different problems that are kept. The oldest makes room for a new one.
const LIMIT: usize = 50;

/// A bounded list of problems. Each is kept once, with the number of times it was seen.
#[derive(Debug, Default)]
pub struct Problems(Mutex<VecDeque<(String, u64)>>);

impl Problems {
    /// Reports a problem. Leave out what differs each time, so that a repetition is seen
    /// as one.
    pub fn report(&self, problem: impl Into<String>) {
        let problem = problem.into();
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, count)) = known.iter_mut().find(|(text, _)| *text == problem) {
            *count += 1;
            return;
        }
        if known.len() == LIMIT {
            known.pop_front();
        }
        known.push_back((problem, 1));
    }

    /// The problems in the order in which they were first seen, each with its count if it
    /// was seen more than once.
    pub fn list(&self) -> Vec<String> {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let line = |(text, count): &(String, u64)| {
            if *count > 1 {
                format!("{text} (x{count})")
            } else {
                text.clone()
            }
        };
        known.iter().map(line).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repetition_is_counted_and_the_oldest_makes_room() {
        let problems = Problems::default();
        (0..LIMIT + 1).for_each(|at| problems.report(format!("problem {at}")));
        problems.report("problem 1");
        let list = problems.list();
        assert_eq!((list.len(), list[0].as_str()), (LIMIT, "problem 1 (x2)"));
    }
}

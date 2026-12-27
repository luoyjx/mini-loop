//! A limit on how much happens at once.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::cancel::{CancelToken, Cancelled};

/// A number of places, given out in the order in which they were asked for. Clones share
/// the places.
#[derive(Clone, Debug)]
pub struct Slots(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug)]
struct State {
    free: usize,
    next: u64,
    waiting: VecDeque<u64>,
}

/// One place. It is free again when this is dropped.
#[derive(Debug)]
#[must_use = "the place is free again when this is dropped"]
pub struct Slot(Arc<Shared>);

/// A position in the queue for a place. It is given up when this is dropped.
#[derive(Debug)]
#[must_use = "the position is given up when this is dropped"]
pub struct Ticket {
    shared: Arc<Shared>,
    number: u64,
}

impl Slots {
    /// `count` places, at least one: with none, whoever asks would wait for ever.
    pub fn new(count: usize) -> Slots {
        let state = State {
            free: count.max(1),
            next: 0,
            waiting: VecDeque::new(),
        };
        Slots(Arc::new(Shared {
            state: Mutex::new(state),
            changed: Condvar::new(),
        }))
    }

    /// Waits for a place, or until the work that needs it is told to stop.
    pub fn acquire(&self, cancel: &CancelToken) -> Result<Slot, Cancelled> {
        self.enqueue().wait(cancel)
    }

    /// Joins the queue, for whoever wants to wait on another thread and still be served
    /// in this order.
    pub fn enqueue(&self) -> Ticket {
        let mut state = self.0.lock();
        let number = state.next;
        state.next += 1;
        state.waiting.push_back(number);
        Ticket {
            shared: self.0.clone(),
            number,
        }
    }

    /// Takes a place if one is free and nobody waits for it.
    pub fn try_acquire(&self) -> Option<Slot> {
        let mut state = self.0.lock();
        let available = state.free > 0 && state.waiting.is_empty();
        available.then(|| {
            state.free -= 1;
            Slot(self.0.clone())
        })
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Ticket {
    /// Waits for the turn of this ticket, or until the work is told to stop.
    pub fn wait(self, cancel: &CancelToken) -> Result<Slot, Cancelled> {
        let shared = self.shared.clone();
        // Under the lock, so that it cannot fall between a look at the token and the wait.
        let _wake = cancel.on_cancel(move || {
            let _state = shared.lock();
            shared.changed.notify_all();
        });
        let mut state = self.shared.lock();
        loop {
            if cancel.is_cancelled() {
                return Err(Cancelled);
            }
            if state.free > 0 && state.waiting.front() == Some(&self.number) {
                state.free -= 1;
                return Ok(Slot(self.shared.clone()));
            }
            state = self
                .shared
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.waiting.retain(|waiting| *waiting != self.number);
        // Whoever is first now may have been held up by this one.
        self.shared.changed.notify_all();
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.lock().free += 1;
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn no_more_than_the_limit_at_once() {
        let slots = Slots::new(3);
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        thread::scope(|scope| {
            for _ in 0..12 {
                scope.spawn(|| {
                    let _slot = slots.acquire(&CancelToken::new()).unwrap();
                    most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(3));
                    now.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        assert_eq!(most.into_inner(), 3);
    }

    #[test]
    fn first_come_first_served_and_a_cancelled_one_leaves_the_queue() {
        let slots = Slots::new(1);
        let held = slots.acquire(&CancelToken::new()).unwrap();
        let order = Mutex::new(Vec::new());
        let tokens = [CancelToken::new(), CancelToken::new(), CancelToken::new()];
        thread::scope(|scope| {
            for (at, token) in tokens.iter().enumerate() {
                let (slots, order) = (&slots, &order);
                scope.spawn(move || {
                    let slot = slots.acquire(token);
                    order.lock().unwrap().push((at, slot.is_ok()));
                });
                // Until this one is in the queue, the next must not ask.
                while slots.0.state.lock().unwrap().next < at as u64 + 2 {
                    thread::yield_now();
                }
            }
            tokens[0].cancel();
            while order.lock().unwrap().is_empty() {
                thread::yield_now();
            }
            drop(held);
        });
        assert_eq!(
            order.into_inner().unwrap(),
            [(0, false), (1, true), (2, true)]
        );
    }
    #[test]
    fn the_queue_goes_by_tickets_and_not_by_threads() {
        let slots = Slots::new(1);
        let [first, second, third] = [slots.enqueue(), slots.enqueue(), slots.enqueue()];
        assert!(slots.try_acquire().is_none(), "somebody waits already");
        let waiting = thread::spawn(move || third.wait(&CancelToken::new()).is_ok());
        drop(first);
        let held = second.wait(&CancelToken::new()).unwrap();
        assert!(!waiting.is_finished());
        drop(held);
        assert!(waiting.join().unwrap());
        assert!(slots.try_acquire().is_some());
    }
}

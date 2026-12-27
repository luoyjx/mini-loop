//! Stopping a turn.
//!
//! A turn runs on threads and stops only where it looks at its token: at a
//! [`check`](CancelToken::check), in a [`wait`](CancelToken::wait), or because an
//! [`on_cancel`](CancelToken::on_cancel) hook ends the thing it is blocked on. A record
//! that is being written is therefore never left half made, and a test can stop a turn
//! at every one of these points in turn; see [`CancelToken::cancelling_at`].

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

/// The turn was stopped. Not a failure: whoever sees it cleans up and returns it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// Tells a piece of work, and everything started for it, to stop.
///
/// Clones are the same token. Cancelling a token cancels its [children](Self::child),
/// never its parent.
#[derive(Clone)]
pub struct CancelToken(Arc<Node>);

struct Node {
    state: Mutex<State>,
    changed: Condvar,
    points: Arc<Points>,
}

#[derive(Default)]
struct State {
    cancelled: bool,
    children: Vec<Weak<Node>>,
    hooks: Vec<Weak<Hook>>,
}

type Hook = Mutex<Option<Box<dyn FnOnce() + Send>>>;

/// Counts the points at which the tokens of one tree were looked at.
struct Points {
    seen: AtomicU64,
    /// Which one cancels the whole tree, counting from 1; 0 for none.
    stop_at: u64,
    root: Mutex<Weak<Node>>,
}

/// A panic elsewhere must not keep a turn from being stopped.
fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CancelToken {
    /// A token that nobody has cancelled.
    pub fn new() -> CancelToken {
        CancelToken::cancelling_at(0)
    }

    /// For tests: a token that is cancelled when it, or a descendant, is looked at for
    /// the `point`-th time. Zero never happens.
    pub fn cancelling_at(point: u64) -> CancelToken {
        let points = Points {
            seen: AtomicU64::new(0),
            stop_at: point,
            root: Mutex::new(Weak::new()),
        };
        let points = Arc::new(points);
        let node = Arc::new(Node {
            state: Mutex::default(),
            changed: Condvar::new(),
            points: points.clone(),
        });
        *lock(&points.root) = Arc::downgrade(&node);
        CancelToken(node)
    }

    /// For tests: how often this token and its relatives were looked at.
    pub fn points_seen(&self) -> u64 {
        self.0.points.seen.load(Ordering::SeqCst)
    }

    /// A token that is cancelled together with this one, and can be cancelled alone.
    pub fn child(&self) -> CancelToken {
        let mut state = lock(&self.0.state);
        let child = Arc::new(Node {
            state: Mutex::new(State {
                cancelled: state.cancelled,
                ..State::default()
            }),
            changed: Condvar::new(),
            points: self.0.points.clone(),
        });
        state.children.retain(|child| child.strong_count() > 0);
        state.children.push(Arc::downgrade(&child));
        CancelToken(child)
    }

    /// Stops the work. Runs the hooks on this thread. Repeating it changes nothing.
    pub fn cancel(&self) {
        let (hooks, children) = {
            let mut state = lock(&self.0.state);
            if state.cancelled {
                return;
            }
            state.cancelled = true;
            self.0.changed.notify_all();
            (
                std::mem::take(&mut state.hooks),
                std::mem::take(&mut state.children),
            )
        };
        // Without the lock: a hook may look at the token.
        for hook in hooks.iter().filter_map(Weak::upgrade) {
            run(&hook);
        }
        for child in children.iter().filter_map(Weak::upgrade) {
            CancelToken(child).cancel();
        }
    }

    /// Whether the work was told to stop. Not a point at which it stops.
    pub fn is_cancelled(&self) -> bool {
        lock(&self.0.state).cancelled
    }

    /// Returns an error if the work was told to stop.
    pub fn check(&self) -> Result<(), Cancelled> {
        self.pass_point();
        if self.is_cancelled() {
            Err(Cancelled)
        } else {
            Ok(())
        }
    }

    /// Sleeps for `time`, or until the work is told to stop.
    pub fn wait(&self, time: Duration) -> Result<(), Cancelled> {
        self.pass_point();
        let until = Instant::now().checked_add(time);
        let mut state = lock(&self.0.state);
        while !state.cancelled {
            // A deadline too far away to be written down is no deadline.
            let left = until.map_or(Duration::MAX, |until| {
                until.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return Ok(());
            }
            state = self
                .0
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        Err(Cancelled)
    }

    /// Runs `hook` when the work is told to stop, at once if it already was.
    ///
    /// For ending what a thread is blocked on: a socket, a child process, a condition.
    /// Once the returned guard is dropped the hook is not running and never will, so it
    /// may use something that is closed afterwards. The hook must not drop that guard.
    pub fn on_cancel(&self, hook: impl FnOnce() + Send + 'static) -> OnCancel {
        let hook: Arc<Hook> = Arc::new(Mutex::new(Some(Box::new(hook))));
        let mut state = lock(&self.0.state);
        if state.cancelled {
            drop(state);
            run(&hook);
        } else {
            state.hooks.retain(|hook| hook.strong_count() > 0);
            state.hooks.push(Arc::downgrade(&hook));
        }
        OnCancel(hook)
    }

    fn pass_point(&self) {
        let points = &self.0.points;
        if points.seen.fetch_add(1, Ordering::SeqCst) + 1 == points.stop_at {
            let root = lock(&points.root).upgrade();
            if let Some(root) = root {
                CancelToken(root).cancel();
            }
        }
    }
}

impl Default for CancelToken {
    fn default() -> CancelToken {
        CancelToken::new()
    }
}

impl fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "CancelToken({})",
            if self.is_cancelled() {
                "cancelled"
            } else {
                "live"
            }
        )
    }
}

/// Runs a hook that has not run and was not given up, keeping it locked meanwhile.
fn run(hook: &Hook) {
    let mut hook = lock(hook);
    if let Some(hook) = hook.take() {
        hook();
    }
}

/// Keeps an [`on_cancel`](CancelToken::on_cancel) hook in place.
#[must_use = "the hook is given up when this is dropped"]
pub struct OnCancel(Arc<Hook>);

impl Drop for OnCancel {
    fn drop(&mut self) {
        // Waits for a hook that is running. Without a hook left to drop, or after it ran,
        // this does nothing.
        *lock(&self.0) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;
    use std::thread;

    #[test]
    fn cancelling_reaches_descendants_and_not_ancestors() {
        let session = CancelToken::new();
        let turn = session.child();
        let tool = turn.child();
        let other = session.child();
        turn.cancel();
        assert_eq!(tool.check(), Err(Cancelled));
        assert_eq!((session.check(), other.check()), (Ok(()), Ok(())));
        assert!(
            turn.child().is_cancelled(),
            "work started after the end must not run"
        );
    }

    #[test]
    fn waiting_ends_early_when_cancelled_and_on_time_otherwise() {
        let token = CancelToken::new();
        assert_eq!(token.wait(Duration::from_millis(5)), Ok(()));
        let waiter = token.child();
        let thread = thread::spawn(move || waiter.wait(Duration::MAX));
        token.cancel();
        assert_eq!(thread.join().unwrap(), Err(Cancelled));
        assert_eq!(token.wait(Duration::ZERO), Err(Cancelled));
    }

    #[test]
    fn a_hook_runs_once_and_not_after_its_guard_is_gone() {
        let ran = Arc::new(AtomicU64::new(0));
        let count = |ran: &Arc<AtomicU64>| {
            let ran = ran.clone();
            move || {
                ran.fetch_add(1, Ordering::SeqCst);
            }
        };
        let token = CancelToken::new();
        let kept = token.on_cancel(count(&ran));
        drop(token.on_cancel(count(&ran)));
        token.cancel();
        token.cancel();
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        let late = token.on_cancel(count(&ran));
        assert_eq!(
            ran.load(Ordering::SeqCst),
            2,
            "already cancelled, so at once"
        );
        drop((kept, late));
        assert_eq!(ran.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn dropping_the_guard_waits_for_a_running_hook() {
        let token = CancelToken::new();
        let finished = Arc::new(AtomicBool::new(false));
        let (started, wait_started) = mpsc::channel();
        let done = finished.clone();
        let guard = token.on_cancel(move || {
            started.send(()).unwrap();
            thread::sleep(Duration::from_millis(50));
            done.store(true, Ordering::SeqCst);
        });
        let canceller = thread::spawn(move || token.cancel());
        wait_started.recv().unwrap();
        drop(guard);
        assert!(finished.load(Ordering::SeqCst));
        canceller.join().unwrap();
    }

    #[test]
    fn a_hook_may_look_at_the_token() {
        let token = CancelToken::new();
        let same = token.clone();
        let _guard = token.on_cancel(move || assert!(same.is_cancelled()));
        token.cancel();
    }

    #[test]
    fn every_point_can_be_the_one_that_stops() {
        let work = |token: &CancelToken| -> Result<u32, Cancelled> {
            token.check()?;
            token.child().check()?;
            token.wait(Duration::ZERO)?;
            Ok(1)
        };
        let whole = CancelToken::new();
        assert_eq!((work(&whole), whole.points_seen()), (Ok(1), 3));
        for point in 1..=3 {
            let token = CancelToken::cancelling_at(point);
            assert_eq!(work(&token), Err(Cancelled), "point {point}");
            assert_eq!(token.points_seen(), point);
        }
        assert_eq!(work(&CancelToken::cancelling_at(4)), Ok(1));
    }

    #[test]
    fn finished_work_leaves_nothing_behind() {
        let session = CancelToken::new();
        for _ in 0..100 {
            let turn = session.child();
            drop(session.on_cancel(|| ()));
            drop(turn);
        }
        let state = lock(&session.0.state);
        assert!(state.children.len() <= 1 && state.hooks.len() <= 1);
    }
}

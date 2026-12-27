//! Ending on a signal.

use std::io;
use std::mem::MaybeUninit;
use std::ptr;

/// Ctrl-C, the request of a service manager to stop, and the end of the terminal.
#[derive(Clone, Copy)]
pub struct Signals(libc::sigset_t);

impl Signals {
    /// Keeps these signals from ending the program, so that [`Signals::wait`] gets them.
    /// Threads take this over from the one that starts them, so it has to happen first.
    /// Commands do not: the standard library starts them without blocked signals.
    #[allow(unsafe_code)]
    pub fn block() -> io::Result<Signals> {
        let mut signals = MaybeUninit::uninit();
        // SAFETY: `sigemptyset` initializes the set, which is why nothing reads it before.
        // The other calls get the initialized set, and valid signal numbers.
        let (signals, error) = unsafe {
            libc::sigemptyset(signals.as_mut_ptr());
            for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                libc::sigaddset(signals.as_mut_ptr(), signal);
            }
            let error = libc::pthread_sigmask(libc::SIG_BLOCK, signals.as_ptr(), ptr::null_mut());
            (signals.assume_init(), error)
        };
        if error == 0 {
            Ok(Signals(signals))
        } else {
            Err(io::Error::from_raw_os_error(error))
        }
    }

    /// Waits for one of them.
    #[allow(unsafe_code)]
    pub fn wait(self) {
        let mut signal = 0;
        // SAFETY: the set is initialized and `signal` is a place for the answer. The call
        // fails only for a set with invalid signals.
        unsafe {
            libc::sigwait(&self.0, &mut signal);
        }
    }
}

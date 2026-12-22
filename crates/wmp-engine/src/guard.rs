//! Runs a call into a disc engine where it can't hurt the window.
//!
//! The Go helper ran in a process of its own so a damaged or hostile disc could not take the window down. The disc
//! engines are Rust crates linked into the player now, so each call runs on a worker thread under
//! [`std::panic::catch_unwind`], with a time limit. A panic or a call that never returns is reported as a
//! [`Guarded`] error, and the window carries on. A call that timed out leaves its thread behind, still running:
//! whatever it held (a session) must be dropped by the caller and never used again.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use wmp_core::say;
use wmp_core::words::tr;

/// Why a guarded call gave no answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Guarded {
    /// The call panicked; this is what it said.
    #[error("{}", say!("the disc engine failed: {why}", why = _0))]
    Panicked(String),
    /// The call ran past its limit.
    #[error("the disc engine took too long")]
    TimedOut,
}

impl Guarded {
    /// The words for the viewer.
    pub fn plain(&self) -> &'static str {
        tr(
            "This disc may be damaged. It can't be read safely, so it was stopped. Try another disc, or open it again.",
        )
    }
}

fn panic_text(p: Box<dyn Any + Send>) -> String {
    match p.downcast::<String>() {
        Ok(s) => *s,
        Err(p) => p
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .unwrap_or_else(|| "a panic".to_string()),
    }
}

/// Runs `f` on a worker thread and waits up to `limit` for its answer.
///
/// A panic in `f` comes back as [`Guarded::Panicked`]. When `limit` passes the worker is left to finish on its
/// own (a thread can't be stopped from outside) and the call is [`Guarded::TimedOut`]; whatever `f` was given
/// should be treated as lost.
pub fn call<T: Send + 'static>(
    limit: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Guarded> {
    let (tx, rx) = mpsc::sync_channel(1);
    let spawned = thread::Builder::new()
        .name("wmp-disc".into())
        .spawn(move || {
            let r = catch_unwind(AssertUnwindSafe(f));
            // The caller may have given up: nobody to tell.
            let _ = tx.send(r);
        });
    if let Err(e) = spawned {
        return Err(Guarded::Panicked(say!("no thread to run on: {e}", e)));
    }
    match rx.recv_timeout(limit) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(p)) => Err(Guarded::Panicked(panic_text(p))),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Guarded::TimedOut),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Guarded::Panicked(
            tr("the worker ended without an answer").into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_gives_its_answer() {
        assert_eq!(call(Duration::from_secs(5), || 6 * 7), Ok(42));
    }

    #[test]
    fn a_panic_is_caught_and_named() {
        let r = call(Duration::from_secs(5), || -> u8 {
            panic!("bad sector table")
        });
        assert_eq!(r, Err(Guarded::Panicked("bad sector table".into())));
        let r = call(Duration::from_secs(5), || -> u8 {
            panic!("{}", String::from("formatted"))
        });
        assert_eq!(r, Err(Guarded::Panicked("formatted".into())));
        // The next call still works: one panic doesn't poison the guard.
        assert_eq!(call(Duration::from_secs(5), || 1), Ok(1));
    }

    #[test]
    fn a_call_that_never_returns_times_out() {
        let (stop, wait) = mpsc::channel::<()>();
        let r = call(Duration::from_millis(50), move || {
            let _ = wait.recv(); // parked until the test lets it go
        });
        assert_eq!(r, Err(Guarded::TimedOut));
        drop(stop);
    }

    #[test]
    fn the_viewer_is_told_in_plain_words() {
        assert!(Guarded::TimedOut.plain().contains("may be damaged"));
        assert!(
            Guarded::Panicked(String::new())
                .plain()
                .contains("may be damaged")
        );
    }
}

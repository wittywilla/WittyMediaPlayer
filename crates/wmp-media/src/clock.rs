//! Time, as the player's timing logic sees it: one trait, so the wall clock of a picture without sound, the
//! state ticker (four bumps a second, a stall after a second) and the null sink's real-time pacing can all be
//! driven by a clock a test advances by hand, instead of by waiting.
//!
//! Production uses [`SystemClock`], the system's monotonic clock: reading it is one `Instant::now()`, and waiting
//! is the condition variable's own timed wait, so nothing extra runs when a player is idle or paused. Only a
//! [`ManualClock`] (tests) keeps a list of things to wake.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A source of monotonic time, and of waiting for it to pass.
pub trait Clock: Send + Sync + 'static {
    /// Time since an origin of the clock's own: never goes back.
    fn now(&self) -> Duration;

    /// Waits on `cv` until `d` of this clock's time has passed since `since`, a time read from [`now`](Self::now)
    /// before the caller decided to wait. Like `Condvar::wait_timeout`, a notify (or a spurious wake) ends it
    /// early, and the caller looks at what it was waiting for again. It returns at once when the time is already
    /// up, so a clock that moved between that reading and this call is never missed.
    fn wait<'a>(
        &self,
        cv: &Condvar,
        guard: MutexGuard<'a, ()>,
        since: Duration,
        d: Duration,
    ) -> MutexGuard<'a, ()>;

    /// Asks to be called after the time has been moved by hand. `wake` returns false once whatever it wakes is
    /// gone, and is then dropped. A clock that moves by itself has nothing to say, so it ignores this.
    fn on_advance(&self, wake: Box<dyn Fn() -> bool + Send + Sync>) {
        drop(wake);
    }
}

/// A shared clock, as players and sinks hold it.
pub type SharedClock = Arc<dyn Clock>;

/// The system's monotonic clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        ORIGIN.get_or_init(Instant::now).elapsed()
    }

    fn wait<'a>(
        &self,
        cv: &Condvar,
        guard: MutexGuard<'a, ()>,
        since: Duration,
        d: Duration,
    ) -> MutexGuard<'a, ()> {
        let left = (since + d).saturating_sub(self.now());
        cv.wait_timeout(guard, left)
            .unwrap_or_else(|e| e.into_inner())
            .0
    }
}

/// The clock production code uses.
pub fn system() -> SharedClock {
    Arc::new(SystemClock)
}

/// A clock that only moves when [`advance`](ManualClock::advance) is called: a test says how much time has
/// passed, and everything waiting on it wakes to look.
#[derive(Default)]
pub struct ManualClock {
    now: Mutex<Duration>,
    wakers: Mutex<Vec<Box<dyn Fn() -> bool + Send + Sync>>>,
}

impl ManualClock {
    pub fn new() -> Arc<ManualClock> {
        Arc::new(ManualClock::default())
    }

    /// Moves time on by `d` and wakes everything that waits on it.
    pub fn advance(&self, d: Duration) {
        *lock(&self.now) += d;
        lock(&self.wakers).retain(|w| w());
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Duration {
        *lock(&self.now)
    }

    fn wait<'a>(
        &self,
        cv: &Condvar,
        guard: MutexGuard<'a, ()>,
        since: Duration,
        d: Duration,
    ) -> MutexGuard<'a, ()> {
        // Looked at with the caller's lock held: an advance after this has to take that lock to wake (the
        // `on_advance` hook does), which it can't before the wait has let go of it.
        if self.now() >= since + d {
            return guard;
        }
        cv.wait(guard).unwrap_or_else(|e| e.into_inner())
    }

    fn on_advance(&self, wake: Box<dyn Fn() -> bool + Send + Sync>) {
        lock(&self.wakers).push(wake);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_manual_clock_moves_only_when_told() {
        let c = ManualClock::new();
        assert_eq!(c.now(), Duration::ZERO);
        c.advance(Duration::from_millis(250));
        c.advance(Duration::from_millis(250));
        assert_eq!(c.now(), Duration::from_millis(500));
    }

    #[test]
    fn a_wait_on_a_manual_clock_ends_when_its_time_has_come() {
        let c = ManualClock::new();
        let pair = Arc::new((Mutex::new(()), Condvar::new()));
        let p = pair.clone();
        c.on_advance(Box::new(move || {
            let _g = lock(&p.0);
            p.1.notify_all();
            true
        }));
        let done = Arc::new(AtomicBool::new(false));
        let (c2, p2, d2) = (c.clone(), pair.clone(), done.clone());
        let since = c.now();
        let t = std::thread::spawn(move || {
            let mut g = lock(&p2.0);
            while c2.now() < since + Duration::from_secs(1) {
                g = c2.wait(&p2.1, g, since, Duration::from_secs(1));
            }
            d2.store(true, Ordering::Release);
        });
        // Not yet: 0.9 s of a second.
        for _ in 0..9 {
            c.advance(Duration::from_millis(100));
        }
        assert!(!done.load(Ordering::Acquire));
        c.advance(Duration::from_millis(100));
        t.join().unwrap();
        assert!(done.load(Ordering::Acquire));
    }

    // Was: the wait took its deadline from the time it started, so a clock moved between the caller's look and
    // the wait was lost, and with the clock then left alone the waiter never woke.
    #[test]
    fn a_clock_moved_before_the_wait_began_is_not_missed() {
        let c = ManualClock::new();
        let since = c.now();
        c.advance(Duration::from_millis(250));
        let (m, cv) = (Mutex::new(()), Condvar::new());
        // Nothing will ever notify: it must come back by itself.
        drop(c.wait(&cv, lock(&m), since, Duration::from_millis(50)));
    }
}

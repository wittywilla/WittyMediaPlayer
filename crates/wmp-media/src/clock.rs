//! Time, as the player's timing logic sees it: one trait, so the wall clock of a picture without sound, the
//! state ticker (four bumps a second, a stall after a second) and the null sink's real-time pacing can all be
//! driven by a clock a test advances by hand, instead of by waiting.
//!
//! Production uses [`SystemClock`], the system's monotonic clock: reading it is one `Instant::now()`, and waiting
//! is the condition variable's own timed wait, so nothing extra runs when a player is idle or paused. Only a
//! [`ManualClock`] (tests) keeps a list of things to wake.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A source of monotonic time, and of waiting for it to pass.
pub trait Clock: Send + Sync + 'static {
    /// Time since an origin of the clock's own: never goes back.
    fn now(&self) -> Duration;

    /// Waits on `cv` for up to `d` of this clock's time, like `Condvar::wait_timeout`: a notify (or a spurious
    /// wake) ends it early, and the caller looks at what it was waiting for again.
    fn wait<'a>(&self, cv: &Condvar, guard: MutexGuard<'a, ()>, d: Duration) -> MutexGuard<'a, ()>;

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

    fn wait<'a>(&self, cv: &Condvar, guard: MutexGuard<'a, ()>, d: Duration) -> MutexGuard<'a, ()> {
        cv.wait_timeout(guard, d)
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
    /// Counts advances, so a waiter can tell a move of the clock from a notify.
    epoch: AtomicU64,
    wakers: Mutex<Vec<Box<dyn Fn() -> bool + Send + Sync>>>,
}

impl ManualClock {
    pub fn new() -> Arc<ManualClock> {
        Arc::new(ManualClock::default())
    }

    /// Moves time on by `d` and wakes everything that waits on it.
    pub fn advance(&self, d: Duration) {
        *lock(&self.now) += d;
        self.epoch.fetch_add(1, Ordering::AcqRel);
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
        mut guard: MutexGuard<'a, ()>,
        d: Duration,
    ) -> MutexGuard<'a, ()> {
        let (deadline, epoch) = (self.now() + d, self.epoch.load(Ordering::Acquire));
        loop {
            guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
            // Time's up, or something else woke it (the clock didn't move): the caller looks again.
            if self.now() >= deadline || self.epoch.load(Ordering::Acquire) == epoch {
                return guard;
            }
        }
    }

    fn on_advance(&self, wake: Box<dyn Fn() -> bool + Send + Sync>) {
        lock(&self.wakers).push(wake);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manual_clock_moves_only_when_told() {
        let c = ManualClock::new();
        assert_eq!(c.now(), Duration::ZERO);
        c.advance(Duration::from_millis(250));
        c.advance(Duration::from_millis(250));
        assert_eq!(c.now(), Duration::from_millis(500));
    }

    #[test]
    fn a_wait_on_a_manual_clock_ends_exactly_when_its_time_has_come() {
        let c = ManualClock::new();
        let pair = Arc::new((Mutex::new(()), Condvar::new()));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let p = pair.clone();
        let wake = move || {
            let _g = lock(&p.0);
            p.1.notify_all();
            true
        };
        c.on_advance(Box::new(wake));
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (c2, p2, d2, s2) = (c.clone(), pair.clone(), done.clone(), started.clone());
        let t = std::thread::spawn(move || {
            let g = lock(&p2.0);
            s2.store(true, Ordering::Release);
            drop(c2.wait(&p2.1, g, Duration::from_secs(1)));
            d2.store(true, Ordering::Release);
        });
        // Once the thread holds the lock again, it is inside the wait, which took its deadline before letting go.
        while !started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        drop(lock(&pair.0));
        // Not yet: 0.9 s of a second.
        for _ in 0..9 {
            c.advance(Duration::from_millis(100));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!done.load(Ordering::Acquire));
        c.advance(Duration::from_millis(100));
        t.join().unwrap();
        assert!(done.load(Ordering::Acquire));
    }
}

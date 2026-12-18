//! A Blu-ray's Java menus, as the window follows them: the applications run in a process of the engine's, and ask
//! to be looked at. A thread waits on their changes (blocked in the engine, so it costs nothing while they are
//! still), and leaves what changed for the window, which draws their picture over the video.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use witty_shell::Waker;
use wmp_engine::disc::session::{Bdj, BdjPoll};

/// How long one wait for a change lasts. The thread looks at its stop flag between waits.
const WAIT: Duration = Duration::from_millis(500);

/// What the applications did since the window last looked.
#[derive(Default)]
pub struct Changes {
    pub polls: Vec<BdjPoll>,
    /// Their newest picture, a PNG.
    pub frame: Option<Vec<u8>>,
}

pub struct Feed {
    inbox: Arc<Mutex<Changes>>,
    stop: Arc<AtomicBool>,
}

impl Feed {
    /// Starts following `bdj`, waking the window when something changed.
    pub fn follow(bdj: Arc<dyn Bdj>, waker: Waker) -> Feed {
        let inbox: Arc<Mutex<Changes>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (i, s) = (inbox.clone(), stop.clone());
        let started = std::thread::Builder::new()
            .name("wmp-bdj".into())
            .spawn(move || {
                let mut since = 0;
                while !s.load(Ordering::Acquire) {
                    let poll = bdj.poll(since, WAIT);
                    if poll.change == since && !poll.frame && !poll.gone {
                        continue;
                    }
                    since = poll.change;
                    let gone = poll.gone;
                    let frame = if poll.frame { bdj.frame() } else { None };
                    if let Ok(mut inbox) = i.lock() {
                        if frame.is_some() {
                            inbox.frame = frame;
                        }
                        inbox.polls.push(poll);
                    }
                    waker.wake();
                    if gone {
                        break;
                    }
                }
            });
        if let Err(why) = started {
            log::warn!("the Java menus can't be followed: {why}");
        }
        Feed { inbox, stop }
    }

    /// What came since last time.
    pub fn take(&self) -> Changes {
        self.inbox
            .lock()
            .map(|mut c| std::mem::take(&mut *c))
            .unwrap_or_default()
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

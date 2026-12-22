//! What macOS asks the running player to open: a file opened from Finder, or dropped on the Dock's icon. It doesn't come
//! as an argument, as it does on Windows and Linux, but to the application's delegate, which the window system leaves to
//! the player.

use std::cell::OnceCell;
use std::sync::{Mutex, PoisonError};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSURL};
use witty_shell::Waker;

/// What was asked for and not opened yet, and what wakes the window for it.
static ASKED: Mutex<(Option<String>, Option<Waker>)> = Mutex::new((None, None));

thread_local! {
    /// The application only borrows its delegate.
    static KEPT: OnceCell<Retained<Delegate>> = const { OnceCell::new() };
}

define_class!(
    // SAFETY: NSObject has nothing a subclass must do, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WittyMediaPlayerDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            // One thing plays at a time: the first file.
            let path = urls
                .iter()
                .filter(|url| url.isFileURL())
                .find_map(|url| url.path());
            if let Some(path) = path {
                ask(path.to_string());
            }
        }
    }
);

fn ask(path: String) {
    let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
    asked.0 = Some(path);
    if let Some(waker) = &asked.1 {
        waker.wake();
    }
}

/// Listens, and wakes the window for what comes. For after the event loop is made, which has to make the application,
/// and before it runs, as a file that starts the player is asked for at once.
pub fn listen(waker: Waker) {
    ASKED.lock().unwrap_or_else(PoisonError::into_inner).1 = Some(waker);
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let new = Delegate::alloc(main).set_ivars(());
    // SAFETY: NSObject's init, which returns the object.
    let delegate: Retained<Delegate> = unsafe { msg_send![super(new), init] };
    NSApplication::sharedApplication(main).setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    KEPT.with(|kept| drop(kept.set(delegate)));
}

/// The file to open, once.
pub fn asked() -> Option<String> {
    let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
    asked.0.take()
}

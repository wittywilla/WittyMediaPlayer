//! What the desktop does for a player: its media keys and the card that says what plays, staying awake while a film
//! runs, the window over the others, and the page where programs are chosen for files.
//!
//! All of it begins with [`Desktop::attach`], when there is a window. A player in a test has none, and tells nobody.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wmp_core::later;
use wmp_core::words::tr;

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};
use witty_shell::{RawWindowHandle, Waker};
use wmp_engine::pages::DefaultApps;

use crate::moving::Place;

const NAME: &str = "WittyMediaPlayer";
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
const ID: &str = "com.wittywilla.wittymediaplayer";
/// Playback that is further than this from where it was going is told again.
const DRIFT: f64 = 1.5;

/// What the desktop's media keys and card ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    /// A step back or forward, by this much; `None` is the player's own step.
    Step(bool, Option<f64>),
    Seek(f64),
    Front,
    Quit,
}

/// What plays, for the card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub title: String,
    /// Who plays the music, and what it is from.
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub at: f64,
    pub length: f64,
}

pub struct Desktop {
    waker: Waker,
    window: Option<RawWindowHandle>,
    controls: Option<MediaControls>,
    heard: Arc<Mutex<Vec<Heard>>>,
    said: Option<(Now, Instant)>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    awake: Option<(bool, keepawake::KeepAwake)>,
    /// The connection the window is asked about and moved with, kept from the first time that is wanted.
    #[cfg(target_os = "linux")]
    x: std::cell::OnceCell<Option<x11rb::rust_connection::RustConnection>>,
}

fn heard(event: MediaControlEvent) -> Option<Heard> {
    let forward = |d: SeekDirection| matches!(d, SeekDirection::Forward);
    Some(match event {
        MediaControlEvent::Play => Heard::Play,
        MediaControlEvent::Pause => Heard::Pause,
        MediaControlEvent::Toggle => Heard::PlayPause,
        MediaControlEvent::Next => Heard::Next,
        MediaControlEvent::Previous => Heard::Previous,
        MediaControlEvent::Stop => Heard::Stop,
        MediaControlEvent::Seek(d) => Heard::Step(forward(d), None),
        MediaControlEvent::SeekBy(d, by) => Heard::Step(forward(d), Some(by.as_secs_f64())),
        MediaControlEvent::SetPosition(MediaPosition(at)) => Heard::Seek(at.as_secs_f64()),
        MediaControlEvent::Raise => Heard::Front,
        MediaControlEvent::Quit => Heard::Quit,
        // An address is never opened, whoever sends it.
        _ => return None,
    })
}

fn time(seconds: f64) -> Duration {
    Duration::from_secs_f64(seconds.clamp(0.0, 1e8))
}

impl Desktop {
    pub fn new(waker: Waker) -> Desktop {
        Desktop {
            waker,
            window: None,
            controls: None,
            heard: Arc::default(),
            said: None,
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            awake: None,
            #[cfg(target_os = "linux")]
            x: std::cell::OnceCell::new(),
        }
    }

    pub fn attach(&mut self, window: RawWindowHandle) {
        self.window = Some(window);
        if self.controls.is_some() {
            return;
        }
        let hwnd = match window {
            RawWindowHandle::Win32(w) => Some(w.hwnd.get() as *mut std::ffi::c_void),
            _ => None,
        };
        let (inbox, waker) = (self.heard.clone(), self.waker.clone());
        let made = MediaControls::new(PlatformConfig {
            display_name: NAME,
            dbus_name: "wittymediaplayer",
            hwnd,
        })
        .and_then(|mut controls| {
            controls.attach(move |event| {
                if let Some(heard) = heard(event)
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(heard);
                    drop(inbox);
                    waker.wake();
                }
            })?;
            Ok(controls)
        });
        self.controls = made
            .map_err(|why| log::info!("the desktop's media controls aren't there: {why:?}"))
            .ok();
    }

    /// There are media keys and a card to tell.
    pub fn listens(&self) -> bool {
        self.controls.is_some()
    }

    /// What was asked for since last time.
    pub fn take(&self) -> Vec<Heard> {
        self.heard
            .lock()
            .map(|mut h| std::mem::take(&mut *h))
            .unwrap_or_default()
    }

    /// Says what plays, when that is news: the desktop counts on by itself.
    pub fn now(&mut self, now: Option<Now>) {
        if self.controls.is_none() || !news(self.said.as_ref(), now.as_ref()) {
            return;
        }
        let Some(controls) = &mut self.controls else {
            return;
        };
        let told = match &now {
            None => controls.set_playback(MediaPlayback::Stopped),
            Some(n) => {
                let same = self.said.as_ref().is_some_and(|(s, _)| {
                    (&s.title, &s.artist, s.length) == (&n.title, &n.artist, n.length)
                });
                let named = if same {
                    Ok(())
                } else {
                    controls.set_metadata(MediaMetadata {
                        title: Some(&n.title),
                        artist: Some(&*n.artist).filter(|a| !a.is_empty()),
                        album: Some(&*n.album).filter(|a| !a.is_empty()),
                        duration: (n.length > 0.0).then(|| time(n.length)),
                        ..MediaMetadata::default()
                    })
                };
                let progress = Some(MediaPosition(time(n.at)));
                named.and_then(|()| {
                    controls.set_playback(if n.playing {
                        MediaPlayback::Playing { progress }
                    } else {
                        MediaPlayback::Paused { progress }
                    })
                })
            }
        };
        if let Err(why) = told {
            log::info!("the desktop wasn't told what plays: {why:?}");
        }
        self.said = now.map(|n| (n, Instant::now()));
    }

    /// Keeps the computer from going to sleep, and with `screen` its screen on, until it is told `None`.
    #[cfg_attr(
        not(any(windows, target_os = "macos", target_os = "linux")),
        expect(unused_variables)
    )]
    pub fn awake(&mut self, screen: Option<bool>) {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            if self.window.is_none() || self.awake.as_ref().map(|a| a.0) == screen {
                return;
            }
            self.awake = None;
            let Some(screen) = screen else { return };
            match keepawake::Builder::default()
                .display(screen)
                .idle(true)
                .reason(tr("Playing"))
                .app_name(NAME)
                .app_reverse_domain(ID)
                .create()
            {
                Ok(kept) => self.awake = Some((screen, kept)),
                Err(why) => log::info!("the computer may go to sleep while playing: {why}"),
            }
        }
    }

    /// Keeps the window over the others, or not. Why not, in words, where the desktop won't have it.
    pub fn on_top(&self, on: bool) -> Result<(), String> {
        match self.window {
            None => Ok(()),
            Some(window) => on_top(window, on),
        }
    }
}

/// Where the window is, and moving it. `None`, or nothing done, where a program can't know (Wayland leaves windows to the
/// desktop) and in a test.
#[cfg(windows)]
impl Desktop {
    fn hwnd(&self) -> Option<windows_sys::Win32::Foundation::HWND> {
        match self.window? {
            RawWindowHandle::Win32(w) => Some(w.hwnd.get() as _),
            _ => None,
        }
    }

    pub fn place(&self) -> Option<Place> {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: the player's own window, and a rectangle to write in.
        (unsafe { GetWindowRect(self.hwnd()?, &mut r) } != 0).then(|| Place {
            x: r.left.into(),
            y: r.top.into(),
            w: (r.right - r.left).into(),
            h: (r.bottom - r.top).into(),
        })
    }

    pub fn pointer(&self) -> Option<(f64, f64)> {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: a point to write in.
        (unsafe { GetCursorPos(&mut p) } != 0).then(|| (p.x.into(), p.y.into()))
    }

    pub fn set_place(&self, to: Place) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
        };
        let Some(hwnd) = self.hwnd() else { return };
        // SAFETY: the player's own window.
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                to.x.round() as i32,
                to.y.round() as i32,
                to.w.round() as i32,
                to.h.round() as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

#[cfg(target_os = "macos")]
impl Desktop {
    fn ns_window(&self) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
        let RawWindowHandle::AppKit(w) = self.window? else {
            return None;
        };
        // SAFETY: the shell's own view, on the main thread, which is where the app is called.
        let view: &objc2_app_kit::NSView = unsafe { w.ns_view.cast().as_ref() };
        view.window()
    }

    /// The Mac counts from the foot of the screen; a place is counted down from there.
    pub fn place(&self) -> Option<Place> {
        let f = self.ns_window()?.frame();
        Some(Place {
            x: f.origin.x,
            y: -(f.origin.y + f.size.height),
            w: f.size.width,
            h: f.size.height,
        })
    }

    pub fn pointer(&self) -> Option<(f64, f64)> {
        self.window?;
        let p = objc2_app_kit::NSEvent::mouseLocation();
        Some((p.x, -p.y))
    }

    pub fn set_place(&self, to: Place) {
        use objc2_foundation::{NSPoint, NSRect, NSSize};
        if let Some(window) = self.ns_window() {
            let at = NSPoint::new(to.x, -(to.y + to.h));
            window.setFrame_display(NSRect::new(at, NSSize::new(to.w, to.h)), true);
        }
    }
}

#[cfg(target_os = "linux")]
impl Desktop {
    /// The window's own number and the connection to ask about it.
    fn x(&self) -> Option<(u32, &x11rb::rust_connection::RustConnection)> {
        let id = match self.window? {
            RawWindowHandle::Xlib(w) => u32::try_from(w.window).ok()?,
            RawWindowHandle::Xcb(w) => w.window.get(),
            _ => return None,
        };
        let x = self.x.get_or_init(|| {
            x11rb::connect(None)
                .map_err(|why| log::info!("the window can't be moved: {why}"))
                .ok()
                .map(|(x, _)| x)
        });
        Some((id, x.as_ref()?))
    }

    pub fn place(&self) -> Option<Place> {
        use x11rb::protocol::xproto::ConnectionExt;
        let (id, x) = self.x()?;
        let size = x.get_geometry(id).ok()?.reply().ok()?;
        let at = x.translate_coordinates(id, size.root, 0, 0).ok()?;
        let at = at.reply().ok()?;
        Some(Place {
            x: at.dst_x.into(),
            y: at.dst_y.into(),
            w: size.width.into(),
            h: size.height.into(),
        })
    }

    pub fn pointer(&self) -> Option<(f64, f64)> {
        use x11rb::protocol::xproto::ConnectionExt;
        let (id, x) = self.x()?;
        let p = x.query_pointer(id).ok()?.reply().ok()?;
        Some((p.root_x.into(), p.root_y.into()))
    }

    pub fn set_place(&self, to: Place) {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt};
        let Some((id, x)) = self.x() else { return };
        let whole = |v: f64| v.round() as i32;
        let how = ConfigureWindowAux::new()
            .x(whole(to.x))
            .y(whole(to.y))
            .width(whole(to.w).max(1) as u32)
            .height(whole(to.h).max(1) as u32);
        let sent = x.configure_window(id, &how).map(drop);
        if let Err(why) = sent.and_then(|()| x.flush()) {
            log::info!("the window wasn't moved: {why}");
        }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
impl Desktop {
    pub fn place(&self) -> Option<Place> {
        None
    }

    pub fn pointer(&self) -> Option<(f64, f64)> {
        None
    }

    pub fn set_place(&self, _to: Place) {}
}

fn news(said: Option<&(Now, Instant)>, now: Option<&Now>) -> bool {
    match (said, now) {
        (None, None) => false,
        (Some((s, when)), Some(n)) => {
            let went = if s.playing {
                when.elapsed().as_secs_f64()
            } else {
                0.0
            };
            (&s.title, s.playing, s.length) != (&n.title, n.playing, n.length)
                || (s.at + went - n.at).abs() > DRIFT
        }
        _ => true,
    }
}

#[cfg(windows)]
fn on_top(window: RawWindowHandle, on: bool) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    let RawWindowHandle::Win32(w) = window else {
        return Err(tr(NOT_HERE).into());
    };
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: the player's own window, which is there while the app is. Only its place in the pile changes.
    let done = unsafe {
        SetWindowPos(
            w.hwnd.get() as _,
            after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
    if done == 0 {
        Err(tr(NOT_HERE).into())
    } else {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn on_top(window: RawWindowHandle, on: bool) -> Result<(), String> {
    use objc2_app_kit::{NSFloatingWindowLevel, NSNormalWindowLevel, NSView};
    let RawWindowHandle::AppKit(w) = window else {
        return Err(tr(NOT_HERE).into());
    };
    // SAFETY: the shell's own view, on the main thread, which is where the app is called.
    let view: &NSView = unsafe { w.ns_view.cast().as_ref() };
    let window = view.window().ok_or(tr(NOT_HERE))?;
    window.setLevel(if on {
        NSFloatingWindowLevel
    } else {
        NSNormalWindowLevel
    });
    Ok(())
}

#[cfg(target_os = "linux")]
fn on_top(window: RawWindowHandle, on: bool) -> Result<(), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};
    let id = match window {
        RawWindowHandle::Xlib(w) => u32::try_from(w.window).map_err(|_| tr(NOT_HERE))?,
        RawWindowHandle::Xcb(w) => w.window.get(),
        // Wayland leaves this to the desktop.
        _ => return Err(tr(NOT_HERE).into()),
    };
    let ask = || -> Result<(), Box<dyn std::error::Error>> {
        let (x, screen) = x11rb::connect(None)?;
        let atom = |name: &[u8]| -> Result<u32, Box<dyn std::error::Error>> {
            Ok(x.intern_atom(false, name)?.reply()?.atom)
        };
        let (state, above) = (atom(b"_NET_WM_STATE")?, atom(b"_NET_WM_STATE_ABOVE")?);
        let message = ClientMessageEvent::new(32, id, state, [u32::from(on), above, 0, 1, 0]);
        let root = x.setup().roots.get(screen).ok_or(tr(NOT_HERE))?.root;
        let to = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        x.send_event(false, root, to, message)?.check()?;
        Ok(())
    };
    ask().map_err(|why| {
        log::info!("the window can't be kept over the others: {why}");
        tr(NOT_HERE).into()
    })
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn on_top(_window: RawWindowHandle, _on: bool) -> Result<(), String> {
    Err(tr(NOT_HERE).into())
}

const NOT_HERE: &str = later!(
    "This desktop doesn't let a program keep its window over the others. Its own window menu may. \
                        The small window is another way."
);

/// How the system is told to open files with the player by themselves.
pub fn default_apps() -> DefaultApps {
    let words = if cfg!(windows) {
        tr(
            "Windows asks you to choose this yourself: in its settings, find WittyMediaPlayer and choose the kinds of file.",
        )
    } else if cfg!(target_os = "macos") {
        tr(
            "In the Finder, choose a file of that kind, then File, Get Info. Under Open with choose WittyMediaPlayer and \
         press Change All.",
        )
    } else {
        tr(
            "In your desktop's settings, under Default applications, choose WittyMediaPlayer for video and music. Or \
         choose Open with on a file of that kind.",
        )
    };
    DefaultApps {
        words: words.into(),
        page: cfg!(windows),
    }
}

/// Opens the system's own page for that, where it has one.
pub fn open_default_apps() -> Result<(), String> {
    #[cfg(windows)]
    {
        let folder = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        std::process::Command::new(std::path::Path::new(&folder).join("explorer.exe"))
            .arg("ms-settings:defaultapps")
            .spawn()
            .map(drop)
            .map_err(|why| wmp_core::say!("The system's settings wouldn't open: {why}.", why))
    }
    #[cfg(not(windows))]
    Err(default_apps().words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_is_told_only_news() {
        let now = Now {
            title: "a.mkv".into(),
            artist: String::new(),
            album: String::new(),
            playing: true,
            at: 10.0,
            length: 100.0,
        };
        let said = (now.clone(), Instant::now());
        assert!(!news(None, None));
        assert!(news(None, Some(&now)));
        assert!(news(Some(&said), None));
        assert!(!news(Some(&said), Some(&now)));
        let on = |at, playing| Now {
            at,
            playing,
            ..now.clone()
        };
        assert!(news(Some(&said), Some(&on(60.0, true))), "it was moved");
        assert!(news(Some(&said), Some(&on(10.0, false))), "it was paused");
    }

    #[test]
    fn an_address_from_outside_is_not_opened() {
        let sent = MediaControlEvent::OpenUri("https://example.test/a.mkv".into());
        assert_eq!(heard(sent), None);
    }
}

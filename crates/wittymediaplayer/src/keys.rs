//! From what the shell sends to the player's keys.
//!
//! Everything the window does with the keyboard goes through [`wmp_core::keys::action_for`], which takes a
//! [`Key`] and [`Mods`]. This is the one place shell events become them.
//!
//! NOTE for whoever bumps the shell pin: the shell (afda9c1e) sends only `Back`, `PlayPause`, `Left`, `Right`, `Up`
//! and `Down`, and activation. The letters, digits, Page Up and Down, media next, previous and stop, F, V and the
//! Ctrl shortcuts need the coming `Event::Key { key, ctrl, shift, alt }`: map it in [`from_key_event`] (the marked
//! function below) and call `Player::key` with the result. Nothing else needs to change. Full screen needs the coming
//! `Ask::fullscreen(bool)`: see `Player::apply_fullscreen`.

use witty_shell::Event;
use wmp_core::keys::{Key, Mods};

/// A shell event as a key, when it is one.
pub fn from_event(event: &Event) -> Option<(Key, Mods)> {
    let key = match event {
        Event::Back => Key::Escape,
        Event::PlayPause => Key::MediaPlayPause,
        Event::Left => Key::Left,
        Event::Right => Key::Right,
        Event::Up => Key::Up,
        Event::Down => Key::Down,
        _ => return None,
    };
    Some((key, Mods::NONE))
}

/// THE SPOT FOR `Event::Key { key, ctrl, shift, alt }`: a character the shell typed, or a named key, as a [`Key`].
/// On macOS the shell reports Command as `ctrl`, as `Mods` wants. Not called until the shell sends the event.
#[allow(dead_code)]
pub fn from_key_event(text: &str, ctrl: bool, shift: bool, alt: bool) -> Option<(Key, Mods)> {
    let mut chars = text.chars();
    let key = match (chars.next(), chars.next()) {
        (Some(c), None) => Key::from_char(c),
        _ => match text {
            "Enter" => Key::Enter,
            "Escape" => Key::Escape,
            "Backspace" => Key::Backspace,
            "Home" => Key::Home,
            "End" => Key::End,
            "PageUp" => Key::PageUp,
            "PageDown" => Key::PageDown,
            "MediaPlayPause" => Key::MediaPlayPause,
            "MediaStop" => Key::MediaStop,
            "MediaTrackNext" => Key::MediaNext,
            "MediaTrackPrevious" => Key::MediaPrevious,
            _ => Key::Other,
        },
    };
    Some((key, Mods { ctrl, shift, alt, meta: false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shells_events_are_keys() {
        assert_eq!(from_event(&Event::Back), Some((Key::Escape, Mods::NONE)));
        assert_eq!(from_event(&Event::PlayPause), Some((Key::MediaPlayPause, Mods::NONE)));
        assert_eq!(from_event(&Event::Left), Some((Key::Left, Mods::NONE)));
        assert_eq!(from_event(&Event::Hidden), None);
    }

    #[test]
    fn typed_characters_and_named_keys_become_keys() {
        assert_eq!(from_key_event("K", false, false, false), Some((Key::Char('k'), Mods::NONE)));
        assert_eq!(from_key_event("7", false, false, false), Some((Key::Digit(7), Mods::NONE)));
        assert_eq!(from_key_event(" ", false, false, false), Some((Key::Space, Mods::NONE)));
        assert_eq!(from_key_event("o", true, true, false), Some((Key::Char('o'), Mods::CTRL_SHIFT)));
        assert_eq!(from_key_event("PageDown", false, false, false), Some((Key::PageDown, Mods::NONE)));
    }
}

//! From what the shell sends to the player's keys.
//!
//! Everything the window does with the keyboard goes through [`wmp_core::keys::action_for`], which takes a
//! [`Key`] and [`Mods`]. This is the one place shell events become them.
//!
use witty_shell::{Button, Event, Key as Pressed, NamedKey};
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
        Event::Key {
            key,
            ctrl,
            shift,
            alt,
        } => return from_key_event(*key, *ctrl, *shift, *alt),
        // A game controller's directions, choose and back are keys already. The rest of its buttons stay the shell's.
        Event::Button(Button::LeftBumper) => Key::MediaPrevious,
        Event::Button(Button::RightBumper) => Key::MediaNext,
        Event::Button(Button::Menu) => Key::MediaPlayPause,
        _ => return None,
    };
    Some((key, Mods::NONE))
}

/// A key the shell passed on as it is: a character, or a named key. On macOS the shell reports Command as `ctrl`, as
/// `Mods` wants. Keys the player has no use for are [`Key::Other`], which no action takes.
pub fn from_key_event(pressed: Pressed, ctrl: bool, shift: bool, alt: bool) -> Option<(Key, Mods)> {
    let key = match pressed {
        Pressed::Char(c) => Key::from_char(c),
        Pressed::Named(named) => match named {
            NamedKey::Space => Key::Space,
            NamedKey::Enter => Key::Enter,
            NamedKey::Escape => Key::Escape,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::F1 => Key::F1,
            NamedKey::F2 => Key::F2,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::MediaPlayPause => Key::MediaPlayPause,
            NamedKey::MediaStop => Key::MediaStop,
            NamedKey::MediaNextTrack => Key::MediaNext,
            NamedKey::MediaPreviousTrack => Key::MediaPrevious,
            NamedKey::MediaRewind => Key::Left,
            NamedKey::MediaFastForward => Key::Right,
            _ => Key::Other,
        },
    };
    Some((
        key,
        Mods {
            ctrl,
            shift,
            alt,
            meta: false,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shells_events_are_keys() {
        assert_eq!(from_event(&Event::Back), Some((Key::Escape, Mods::NONE)));
        assert_eq!(
            from_event(&Event::PlayPause),
            Some((Key::MediaPlayPause, Mods::NONE))
        );
        assert_eq!(from_event(&Event::Left), Some((Key::Left, Mods::NONE)));
        assert_eq!(from_event(&Event::Hidden), None);
    }

    fn key(pressed: Pressed, ctrl: bool, shift: bool) -> Option<(Key, Mods)> {
        from_event(&Event::Key {
            key: pressed,
            ctrl,
            shift,
            alt: false,
        })
    }

    #[test]
    fn typed_characters_and_named_keys_become_keys() {
        let char = |c| key(Pressed::Char(c), false, false);
        assert_eq!(char('k'), Some((Key::Char('k'), Mods::NONE)));
        assert_eq!(char('7'), Some((Key::Digit(7), Mods::NONE)));
        assert_eq!(
            key(Pressed::Named(NamedKey::Space), false, false),
            Some((Key::Space, Mods::NONE))
        );
        assert_eq!(
            key(Pressed::Char('o'), true, true),
            Some((Key::Char('o'), Mods::CTRL_SHIFT))
        );
        assert_eq!(
            key(Pressed::Named(NamedKey::PageDown), false, false),
            Some((Key::PageDown, Mods::NONE))
        );
        assert_eq!(
            key(Pressed::Named(NamedKey::F5), false, false),
            Some((Key::Other, Mods::NONE))
        );
        assert_eq!(
            key(Pressed::Named(NamedKey::F2), false, false),
            Some((Key::F2, Mods::NONE))
        );
    }

    #[test]
    fn media_keys_are_the_players_media_keys() {
        let media = |named| key(Pressed::Named(named), false, false).map(|k| k.0);
        assert_eq!(media(NamedKey::MediaPlayPause), Some(Key::MediaPlayPause));
        assert_eq!(media(NamedKey::MediaStop), Some(Key::MediaStop));
        assert_eq!(media(NamedKey::MediaNextTrack), Some(Key::MediaNext));
        assert_eq!(
            media(NamedKey::MediaPreviousTrack),
            Some(Key::MediaPrevious)
        );
    }

    #[test]
    fn a_controllers_buttons_change_chapter_and_pause() {
        let button = |b| from_event(&Event::Button(b)).map(|k| k.0);
        assert_eq!(button(Button::LeftBumper), Some(Key::MediaPrevious));
        assert_eq!(button(Button::RightBumper), Some(Key::MediaNext));
        assert_eq!(button(Button::Menu), Some(Key::MediaPlayPause));
        // The triggers page the screen, which the shell does when nobody takes them.
        assert_eq!(button(Button::RightTrigger), None);
    }

    #[test]
    fn a_remotes_rewind_and_fast_forward_seek() {
        let named = |named| key(Pressed::Named(named), false, false).map(|k| k.0);
        assert_eq!(named(NamedKey::MediaRewind), Some(Key::Left));
        assert_eq!(named(NamedKey::MediaFastForward), Some(Key::Right));
    }
}

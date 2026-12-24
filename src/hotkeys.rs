//! Turning NeoCap's shortcuts (`neo_desktop::capture_keys`) into what the
//! system binds, and key presses into shortcuts, for choosing new ones.

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use neo::{Key, KeyEvent};
use neo_desktop::capture_keys::Combo;

/// The punctuation keys that can be bound: as typed, as typed with Shift
/// on a US keyboard, and what the system calls the key.
const MARKS: [(&str, &str, &str); 11] = [
    ("`", "~", "Backquote"),
    ("-", "_", "Minus"),
    ("=", "+", "Equal"),
    ("[", "{", "BracketLeft"),
    ("]", "}", "BracketRight"),
    ("\\", "|", "Backslash"),
    (";", ":", "Semicolon"),
    ("'", "\"", "Quote"),
    (",", "<", "Comma"),
    (".", ">", "Period"),
    ("/", "?", "Slash"),
];
/// What Shift makes of the digits there.
const OVER_DIGITS: &str = ")!@#$%^&*(";

/// The system's name for a key, from ours.
fn code(key: &str) -> Option<Code> {
    let mut chars = key.chars();
    let name = match (chars.next()?, chars.next()) {
        (c, None) if c.is_ascii_alphabetic() => format!("Key{}", c.to_ascii_uppercase()),
        (c, None) if c.is_ascii_digit() => format!("Digit{c}"),
        (_, None) => MARKS.iter().find(|m| m.0 == key)?.2.to_owned(),
        _ => match key {
            "Up" | "Down" | "Left" | "Right" => format!("Arrow{key}"),
            "Space" | "Enter" | "Tab" | "Home" | "End" | "PageUp" | "PageDown" | "Backspace" | "Delete" | "Insert" | "PrintScreen" | "Pause" => key.to_owned(),
            _ if key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n)) => key.to_owned(),
            _ => return None,
        },
    };
    name.parse().ok()
}

/// What the system is asked to bind for `combo`; `None` if it names a key
/// there is no binding.
pub fn bound(combo: &Combo) -> Option<HotKey> {
    let mut held = Modifiers::empty();
    for (on, modifier) in [(combo.ctrl, Modifiers::CONTROL), (combo.alt, Modifiers::ALT), (combo.shift, Modifiers::SHIFT), (combo.logo, Modifiers::SUPER)] {
        if on {
            held |= modifier;
        }
    }
    Some(HotKey::new((!held.is_empty()).then_some(held), code(&combo.key)?))
}

/// The shortcut a key press asks for; `None` for a modifier on its own,
/// or a key that cannot be bound.
pub fn pressed(k: &KeyEvent) -> Option<Combo> {
    let key = match &k.key {
        Key::Character(c) => {
            let mut chars = c.chars();
            let (one, None) = (chars.next()?, chars.next()) else { return None };
            if one.is_ascii_alphanumeric() {
                one.to_ascii_uppercase().to_string()
            } else if let Some(digit) = OVER_DIGITS.chars().position(|s| s == one) {
                // With Shift held the sign is what arrives; the key is the digit.
                digit.to_string()
            } else {
                MARKS.iter().find(|m| m.0 == c || m.1 == c)?.0.to_owned()
            }
        }
        Key::F(n) => format!("F{n}"),
        Key::Space => "Space".into(),
        Key::Enter => "Enter".into(),
        Key::Tab => "Tab".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::PageUp => "PageUp".into(),
        Key::PageDown => "PageDown".into(),
        Key::Up => "Up".into(),
        Key::Down => "Down".into(),
        Key::Left => "Left".into(),
        Key::Right => "Right".into(),
        Key::Backspace => "Backspace".into(),
        Key::Delete => "Delete".into(),
        Key::Escape | Key::Other => return None,
    };
    let m = k.modifiers;
    Some(Combo { ctrl: m.ctrl, alt: m.alt, shift: m.shift, logo: m.logo, key })
}

/// Whether a shortcut may work from anywhere without taking a key that is
/// typed: it holds Ctrl, Alt or the Windows key, or is a function key.
pub fn fit_for_anywhere(combo: &Combo) -> bool {
    combo.ctrl || combo.alt || combo.logo || (combo.key.len() > 1 && combo.key.starts_with('F'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use neo_desktop::capture_keys::Action;

    fn press(key: Key, ctrl: bool, shift: bool) -> KeyEvent {
        KeyEvent { key, pressed: true, repeat: false, modifiers: neo::Modifiers { ctrl, shift, alt: false, logo: false }, text: None }
    }

    #[test]
    fn every_key_that_can_be_pressed_can_be_bound() {
        for action in Action::ALL {
            assert!(bound(&action.default_keys()).is_some(), "{action:?}");
        }
        let mut keys: Vec<Key> = "abcxyz0123456789`-=[]\\;',./".chars().map(|c| Key::Character(c.to_string())).collect();
        keys.extend([Key::F(1), Key::F(12), Key::Space, Key::Enter, Key::Tab, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Up, Key::Down, Key::Left, Key::Right, Key::Backspace, Key::Delete]);
        for key in keys {
            let combo = pressed(&press(key.clone(), true, false)).unwrap_or_else(|| panic!("{key:?} is not taken"));
            assert!(bound(&combo).is_some(), "{key:?} as {}", combo.written());
        }
    }

    #[test]
    fn a_press_is_read_as_the_key_that_was_pressed() {
        let said = |c: &str| pressed(&press(Key::Character(c.into()), true, true)).map(|k| k.written());
        assert_eq!(said("r"), Some("Ctrl+Shift+R".into()));
        assert_eq!(said("!"), Some("Ctrl+Shift+1".into()), "the digit, not what Shift makes of it");
        assert_eq!(said("?"), Some("Ctrl+Shift+/".into()));
        assert_eq!(said("é"), None);
        assert_eq!(pressed(&press(Key::Other, true, false)), None, "Ctrl on its own");
    }

    #[test]
    fn a_letter_alone_is_not_taken_from_the_keyboard() {
        let fit = |text: &str| fit_for_anywhere(&Combo::parse(text).unwrap());
        assert!(fit("Ctrl+R") && fit("Alt+F9") && fit("F9") && fit("Win+Space"));
        assert!(!fit("R") && !fit("Shift+R") && !fit("F") && !fit("Space"));
    }
}

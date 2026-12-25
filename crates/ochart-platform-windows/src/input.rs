//! Keyboard and wheel translation helpers used by the Win32 window procedure.

use ochart_platform::event::{Key, Modifiers, WHEEL_PIXELS_PER_NOTCH, WHEEL_UNITS_PER_NOTCH};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, GetKeyboardState, ToUnicodeEx, VK_CONTROL, VK_MENU, VK_SHIFT,
};

/// Virtual-key code for F4.
pub(crate) const VK_F4_CODE: u16 = 0x73;

/// Maps named navigation/editing/function virtual keys to logical [`Key`] values.
///
/// Printable keys return `None` and are resolved by [`key_for_vk`] through the active keyboard
/// layout.
pub(crate) fn named_key(vk: u16) -> Option<Key> {
    let key = match vk {
        0x1B => Key::Escape,
        0x0D => Key::Enter,
        0x09 => Key::Tab,
        0x08 => Key::Backspace,
        0x2E => Key::Delete,
        0x2D => Key::Insert,
        0x25 => Key::Left,
        0x27 => Key::Right,
        0x26 => Key::Up,
        0x28 => Key::Down,
        0x24 => Key::Home,
        0x23 => Key::End,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x20 => Key::Space,
        0x70 => Key::F1,
        0x71 => Key::F2,
        0x72 => Key::F3,
        0x73 => Key::F4,
        0x74 => Key::F5,
        0x75 => Key::F6,
        0x76 => Key::F7,
        0x77 => Key::F8,
        0x78 => Key::F9,
        0x79 => Key::F10,
        0x7A => Key::F11,
        0x7B => Key::F12,
        _ => return None,
    };
    Some(key)
}

/// Fallback mapping for ASCII letter and digit virtual keys when the keyboard layout cannot be
/// queried (for example in a session without an input desktop). Letters map to lowercase.
fn ascii_fallback(vk: u16) -> Option<char> {
    match vk {
        0x41..=0x5A => char::from_u32(u32::from(vk - 0x41) + u32::from(b'a')),
        0x30..=0x39 => char::from_u32(u32::from(vk)),
        _ => None,
    }
}

/// Peeks the character produced by `vk` with the current keyboard state without disturbing dead
/// keys or the keyboard state (the `ToUnicodeEx` flag `0x4` keeps key state and buffers intact).
fn peek_character(vk: u16, scan_code: u32) -> Option<char> {
    let mut key_state = [0u8; 256];
    // SAFETY: key_state is a valid 256-byte buffer for GetKeyboardState.
    if unsafe { GetKeyboardState(&mut key_state) }.is_ok() {
        let layout = unsafe { GetKeyboardLayout(0) };
        let mut buffer = [0u16; 8];
        // SAFETY: key_state has 256 entries, buffer holds 8 UTF-16 units and layout is the
        // calling thread's active HKL; flags 0x4 peek without mutating keyboard state.
        let count = unsafe {
            ToUnicodeEx(
                u32::from(vk),
                scan_code,
                &key_state,
                &mut buffer,
                0x4,
                Some(layout),
            )
        };
        if count > 0 {
            let units = &buffer[..count as usize];
            if let Some(character) = char::decode_utf16(units.iter().copied())
                .flatten()
                .find(|character| !character.is_control())
            {
                return Some(character);
            }
        }
        // A negative count means a dead key or an incomplete composition: no key character yet.
        if count < 0 {
            return None;
        }
    }
    ascii_fallback(vk)
}

/// Translates a Win32 virtual-key code and scan code to a logical [`Key`].
///
/// Named keys map directly; printable keys resolve to [`Key::Char`] carrying the produced
/// character lowercased by [`Key::from_char`]. Returns `None` for modifier keys, dead keys, IME
/// process keys and other keys without a printable character.
pub(crate) fn key_for_vk(vk: u16, scan_code: u32) -> Option<Key> {
    if let Some(key) = named_key(vk) {
        return Some(key);
    }
    if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 | 0xE5) {
        // Shift/Control/Alt, Windows keys and VK_PROCESSKEY are reported through modifiers or IME.
        return None;
    }
    peek_character(vk, scan_code).map(Key::from_char)
}

/// Reads the current Shift, Ctrl and Alt key state.
pub(crate) fn modifiers_now() -> Modifiers {
    let pressed = |vk: u16| -> bool {
        // SAFETY: GetKeyState reads the calling thread's key state for a virtual-key index.
        let state = unsafe { GetKeyState(i32::from(vk)) };
        state < 0
    };
    Modifiers {
        shift: pressed(VK_SHIFT.0),
        ctrl: pressed(VK_CONTROL.0),
        alt: pressed(VK_MENU.0),
    }
}

/// Converts a raw wheel delta (120 units per notch) to logical pixels
/// ([`WHEEL_PIXELS_PER_NOTCH`] per notch).
pub(crate) fn wheel_delta_logical(raw_delta: i32) -> f32 {
    (raw_delta as f32) * (WHEEL_PIXELS_PER_NOTCH / WHEEL_UNITS_PER_NOTCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_keys_cover_the_contract_vocabulary() {
        let cases = [
            (0x1B, Key::Escape),
            (0x0D, Key::Enter),
            (0x09, Key::Tab),
            (0x08, Key::Backspace),
            (0x2E, Key::Delete),
            (0x2D, Key::Insert),
            (0x25, Key::Left),
            (0x27, Key::Right),
            (0x26, Key::Up),
            (0x28, Key::Down),
            (0x24, Key::Home),
            (0x23, Key::End),
            (0x21, Key::PageUp),
            (0x22, Key::PageDown),
            (0x20, Key::Space),
        ];
        for (vk, expected) in cases {
            assert_eq!(named_key(vk), Some(expected), "vk {vk:#x}");
        }
        for (index, vk) in (0x70..=0x7B).enumerate() {
            let expected = match index {
                0 => Key::F1,
                1 => Key::F2,
                2 => Key::F3,
                3 => Key::F4,
                4 => Key::F5,
                5 => Key::F6,
                6 => Key::F7,
                7 => Key::F8,
                8 => Key::F9,
                9 => Key::F10,
                10 => Key::F11,
                _ => Key::F12,
            };
            assert_eq!(named_key(vk), Some(expected), "vk {vk:#x}");
        }
        assert_eq!(named_key(0x41), None);
    }

    #[test]
    fn modifier_keys_and_ascii_fallback_are_stable() {
        assert_eq!(key_for_vk(0x10, 0), None); // Shift
        assert_eq!(key_for_vk(0x11, 0), None); // Control
        assert_eq!(key_for_vk(0x12, 0), None); // Alt
        assert_eq!(key_for_vk(0x5B, 0), None); // Left Windows
        assert_eq!(key_for_vk(0xE5, 0), None); // IME process key

        assert_eq!(ascii_fallback(0x41), Some('a'));
        assert_eq!(ascii_fallback(0x5A), Some('z'));
        assert_eq!(ascii_fallback(0x30), Some('0'));
        assert_eq!(ascii_fallback(0x39), Some('9'));
        assert_eq!(ascii_fallback(0xBA), None);

        assert_eq!(wheel_delta_logical(120), 60.0);
        assert_eq!(wheel_delta_logical(-120), -60.0);
        assert_eq!(wheel_delta_logical(240), 120.0);
        assert_eq!(wheel_delta_logical(60), 30.0);
        assert_eq!(wheel_delta_logical(0), 0.0);
    }

    #[test]
    fn letter_virtual_keys_produce_lowercase_chars() {
        // Works both with a live keyboard layout and with the ASCII fallback.
        assert_eq!(key_for_vk(0x41, 0x1E), Some(Key::Char('a')));
        assert_eq!(key_for_vk(0x5A, 0x2C), Some(Key::Char('z')));
        assert_eq!(key_for_vk(0x31, 0x02), Some(Key::Char('1')));
    }
}

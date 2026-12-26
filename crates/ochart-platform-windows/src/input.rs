//! Keyboard and wheel translation helpers used by the Win32 window procedure.

use ochart_platform::event::{Key, Modifiers, WHEEL_PIXELS_PER_NOTCH, WHEEL_UNITS_PER_NOTCH};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, GetKeyboardState, ToUnicodeEx, VK_CONTROL, VK_MENU, VK_SHIFT,
};

/// Virtual-key code for F4.
pub(crate) const VK_F4_CODE: u16 = 0x73;

/// Virtual-key codes whose key-down state must be cleared when re-querying the printable
/// character of a Ctrl/Alt combination: Control, Alt, left/right Control and left/right Alt.
const CTRL_AND_ALT_KEYS: [usize; 6] = [0x11, 0x12, 0xA2, 0xA3, 0xA4, 0xA5];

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

/// Result of asking `ToUnicodeEx` what a key produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PeekOutcome {
    /// A printable character was produced.
    Char(char),
    /// Only control characters were produced (typical while Ctrl is held: Ctrl+'+' yields 0x1D).
    ControlOnly,
    /// A dead key or incomplete composition: no character yet and keyboard state must not change.
    Dead,
    /// Nothing was produced.
    None,
}

/// Queries `ToUnicodeEx` for `vk` using an explicit key state and classifies the result.
///
/// The `0x4` flag peeks without modifying keyboard state or dead-key buffers.
fn to_unicode_character(vk: u16, scan_code: u32, key_state: &[u8; 256]) -> PeekOutcome {
    // SAFETY: GetKeyboardLayout(0) returns the calling thread's active HKL; it takes no pointers.
    let layout = unsafe { GetKeyboardLayout(0) };
    let mut buffer = [0u16; 8];
    // SAFETY: key_state has 256 entries, buffer holds 8 writable UTF-16 units, layout is the
    // current HKL and flags 0x4 peek without mutating keyboard state.
    let count = unsafe {
        ToUnicodeEx(
            u32::from(vk),
            scan_code,
            key_state,
            &mut buffer,
            0x4,
            Some(layout),
        )
    };
    if count < 0 {
        return PeekOutcome::Dead;
    }
    if count == 0 {
        return PeekOutcome::None;
    }
    let mut saw_control = false;
    for character in char::decode_utf16(buffer[..count as usize].iter().copied()).flatten() {
        if character.is_control() {
            saw_control = true;
        } else {
            return PeekOutcome::Char(character);
        }
    }
    if saw_control {
        PeekOutcome::ControlOnly
    } else {
        PeekOutcome::None
    }
}

/// Returns a copy of `key_state` with Ctrl and Alt cleared, keeping Shift and Caps Lock so the
/// printable character of Ctrl+Shift+`+` / Ctrl+`-` style shortcuts matches the unmodified key.
fn without_control_and_alt(key_state: &[u8; 256]) -> [u8; 256] {
    let mut plain = *key_state;
    for index in CTRL_AND_ALT_KEYS {
        plain[index] = 0;
    }
    plain
}

/// Resolves the printable character of `vk` from an explicit keyboard state.
///
/// When Ctrl or Alt is held, `ToUnicodeEx` reports ASCII control characters for printable keys
/// (for example Ctrl+'+' -> 0x1D, Ctrl+'-' -> 0x1F, Ctrl+'[' -> 0x1B). Those control units are
/// never typed text, so the lookup is repeated with Ctrl and Alt cleared to recover the
/// underlying printable key; the real modifiers are still reported on the key event. This keeps
/// shortcuts such as Ctrl+'+' / Ctrl+'-' usable from `KeyDown`.
fn resolve_character(vk: u16, scan_code: u32, key_state: &[u8; 256]) -> Option<char> {
    match to_unicode_character(vk, scan_code, key_state) {
        PeekOutcome::Char(character) => Some(character),
        PeekOutcome::Dead => None,
        PeekOutcome::None if !ctrl_or_alt_held(key_state) => ascii_fallback(vk),
        PeekOutcome::ControlOnly | PeekOutcome::None => {
            // Ctrl/Alt is held. ToUnicodeEx either maps the key to an ASCII control character
            // (Ctrl+'+' -> 0x1D, Ctrl+'-' -> 0x1F) or returns nothing for punctuation without a
            // control mapping (Ctrl+';' on US layouts); re-query with Ctrl and Alt cleared.
            let plain_state = without_control_and_alt(key_state);
            match to_unicode_character(vk, scan_code, &plain_state) {
                PeekOutcome::Char(character) => Some(character),
                PeekOutcome::Dead => None,
                PeekOutcome::ControlOnly | PeekOutcome::None => ascii_fallback(vk),
            }
        }
    }
}

/// Returns `true` when any Control or Alt virtual key is down in `key_state`.
fn ctrl_or_alt_held(key_state: &[u8; 256]) -> bool {
    CTRL_AND_ALT_KEYS
        .iter()
        .any(|index| key_state[*index] & 0x80 != 0)
}

/// Peeks the character produced by `vk` with the current keyboard state without disturbing dead
/// keys or the keyboard state.
fn peek_character(vk: u16, scan_code: u32) -> Option<char> {
    let mut key_state = [0u8; 256];
    // SAFETY: key_state is a valid 256-byte buffer for GetKeyboardState.
    if unsafe { GetKeyboardState(&mut key_state) }.is_err() {
        return ascii_fallback(vk);
    }
    resolve_character(vk, scan_code, &key_state)
}

/// Translates a Win32 virtual-key code and scan code to a logical [`Key`].
///
/// Named keys map directly; printable keys resolve to [`Key::Char`] carrying the produced
/// character lowercased by [`Key::from_char`], including Ctrl/Alt combinations with printable
/// non-alphanumeric keys (Ctrl+'+', Ctrl+'-', ...). Returns `None` for modifier keys, dead keys,
/// IME process keys and other keys without a printable character.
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

/// True when `vk` is a modifier virtual key: Shift, Control or Alt, including their left and
/// right variants (VK_SHIFT/VK_CONTROL/VK_MENU and VK_L*/VK_R*).
pub(crate) fn is_modifier_vk(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0xA0..=0xA5)
}

/// Applies a modifier-key transition to a polled modifier state.
///
/// `vk` is the virtual-key code carried by the key message, `pressed` is `true` for key-down
/// messages, and `polled` is the state read with [`modifiers_now`]. The transitioned modifier
/// flag is forced to the new state so a key-up always reports the released modifier as up even
/// if `GetKeyState` still lags behind the message, and a synthetic key-down reports the pressed
/// modifier as down. Non-modifier virtual keys leave `polled` unchanged.
pub(crate) fn modifiers_after_key(vk: u16, pressed: bool, polled: Modifiers) -> Modifiers {
    let mut modifiers = polled;
    match vk {
        0x10 | 0xA0 | 0xA1 => modifiers.shift = pressed,
        0x11 | 0xA2 | 0xA3 => modifiers.ctrl = pressed,
        0x12 | 0xA4 | 0xA5 => modifiers.alt = pressed,
        _ => {}
    }
    modifiers
}

/// Converts a raw wheel delta (120 units per notch) to logical pixels
/// ([`WHEEL_PIXELS_PER_NOTCH`] per notch).
pub(crate) fn wheel_delta_logical(raw_delta: i32) -> f32 {
    (raw_delta as f32) * (WHEEL_PIXELS_PER_NOTCH / WHEEL_UNITS_PER_NOTCH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC, MapVirtualKeyW};

    fn scan_code(vk: u16) -> u32 {
        // SAFETY: MapVirtualKeyW maps a virtual-key code to its scan code and takes no pointers.
        unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) }
    }

    fn active_layout_language_id() -> u32 {
        // SAFETY: GetKeyboardLayout(0) returns the calling thread's HKL; its low word is the LANGID.
        let layout = unsafe { GetKeyboardLayout(0) };
        (layout.0 as usize & 0xFFFF) as u32
    }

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
    fn key_for_vk_matches_layout_translation() {
        // Locale-independent: compare against the active layout's own translation instead of
        // assuming a US key map (VK 0x41 is 'q' on AZERTY, Cyrillic on Russian layouts, ...).
        let mut key_state = [0u8; 256];
        // SAFETY: key_state is a valid 256-byte buffer for GetKeyboardState.
        let _ = unsafe { GetKeyboardState(&mut key_state) };
        for vk in [0x41u16, 0x5A, 0x51, 0x31, 0x32] {
            let scan = scan_code(vk);
            let expected = resolve_character(vk, scan, &key_state).map(Key::from_char);
            assert_eq!(key_for_vk(vk, scan), expected, "vk {vk:#x}");
        }
        assert_eq!(key_for_vk(0x1B, 0), Some(Key::Escape));
    }

    #[test]
    fn modifier_virtual_keys_emit_expected_transitions() {
        assert!(is_modifier_vk(0x10));
        assert!(is_modifier_vk(0x11));
        assert!(is_modifier_vk(0x12));
        for vk in 0xA0..=0xA5 {
            assert!(is_modifier_vk(vk), "vk {vk:#x}");
        }
        assert!(!is_modifier_vk(0x41));
        assert!(!is_modifier_vk(0x5B));
        assert!(!is_modifier_vk(0xE5));

        let none = Modifiers::NONE;
        let shift = Modifiers::NONE.with_shift();
        let ctrl = Modifiers::NONE.with_ctrl();
        let alt = Modifiers::NONE.with_alt();

        // Ctrl press/release: generic VK_CONTROL and left/right variants. A release clears the
        // flag even when the polled state still reports Ctrl down.
        for vk in [0x11u16, 0xA2, 0xA3] {
            let down = modifiers_after_key(vk, true, none);
            assert!(down.ctrl && !down.shift && !down.alt, "vk {vk:#x} down");
            let up = modifiers_after_key(vk, false, ctrl);
            assert_eq!(up, none, "vk {vk:#x} up clears ctrl");
        }
        for vk in [0x10u16, 0xA0, 0xA1] {
            assert_eq!(modifiers_after_key(vk, true, none), shift, "vk {vk:#x}");
            assert_eq!(modifiers_after_key(vk, false, ctrl), ctrl, "vk {vk:#x}");
        }
        for vk in [0x12u16, 0xA4, 0xA5] {
            assert_eq!(modifiers_after_key(vk, true, none), alt, "vk {vk:#x}");
            assert_eq!(modifiers_after_key(vk, false, none), none, "vk {vk:#x}");
        }
        // Only the transitioned modifier changes; other polled flags are preserved.
        let combo = Modifiers::new(true, true, true);
        assert_eq!(
            modifiers_after_key(0x11, false, combo),
            Modifiers::new(true, false, true)
        );
        assert_eq!(
            modifiers_after_key(0x10, true, Modifiers::NONE.with_ctrl()),
            Modifiers::new(true, true, false)
        );
        // Non-modifier keys leave the polled state untouched.
        assert_eq!(modifiers_after_key(0x41, true, none), none);
        assert_eq!(modifiers_after_key(0x41, false, combo), combo);
    }

    #[test]
    fn clearing_ctrl_and_alt_keeps_shift_and_caps_lock() {
        let mut state = [0u8; 256];
        state[0x10] = 0x80; // Shift
        state[0x11] = 0x80; // Control
        state[0x12] = 0x80; // Alt
        state[0xA0] = 0x80; // LShift
        state[0xA2] = 0x80; // LControl
        state[0xA4] = 0x80; // LAlt
        state[0x14] = 0x01; // Caps Lock toggled on
        state[0x41] = 0x81; // A key held
        let plain = without_control_and_alt(&state);
        for vk in CTRL_AND_ALT_KEYS {
            assert_eq!(plain[vk], 0, "vk {vk:#x} must be cleared");
        }
        assert_eq!(plain[0x10], 0x80);
        assert_eq!(plain[0xA0], 0x80);
        assert_eq!(plain[0x14], 0x01);
        assert_eq!(plain[0x41], 0x81);
        // The original state is left untouched.
        assert_eq!(state[0x11], 0x80);
        assert_eq!(state[0x12], 0x80);
    }

    #[test]
    fn ctrl_punctuation_keeps_its_printable_key() {
        // Synthetic key state without Ctrl/Alt: ToUnicodeEx reads the key state passed in, so
        // this exercises the real translation path without needing physical Ctrl held.
        let plain = [0u8; 256];
        let mut with_ctrl = [0u8; 256];
        with_ctrl[0x11] = 0x80; // VK_CONTROL down
        with_ctrl[0xA2] = 0x80; // VK_LCONTROL down
        let mut with_ctrl_alt = with_ctrl;
        with_ctrl_alt[0x12] = 0x80; // VK_MENU down
        with_ctrl_alt[0xA4] = 0x80; // VK_LMENU down

        // Locale-independent: holding Ctrl or Ctrl+Alt must not change or drop the printable
        // character of punctuation, OEM, letter or digit keys.
        let keys = [
            0x41u16, 0x31, 0xBA, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, 0xC0, 0xDB, 0xDC, 0xDD, 0xDE, 0xDF,
        ];
        for vk in keys {
            let scan = scan_code(vk);
            let expected = resolve_character(vk, scan, &plain);
            assert_eq!(
                resolve_character(vk, scan, &with_ctrl),
                expected,
                "vk {vk:#x} with Ctrl"
            );
            assert_eq!(
                resolve_character(vk, scan, &with_ctrl_alt),
                expected,
                "vk {vk:#x} with Ctrl+Alt"
            );
        }

        // On the US layout (LANGID 0x0409), ToUnicodeEx maps some Ctrl+punctuation combinations to
        // ASCII control characters (Ctrl+'[' -> 0x1B, Ctrl+'\\' -> 0x1C, Ctrl+']' -> 0x1D) and
        // returns nothing for other punctuation (Ctrl+'-' and Ctrl+'=' have no control mapping).
        // Both paths must still resolve to the underlying printable key with Ctrl held.
        if active_layout_language_id() == 0x0409 {
            for (vk, expected_char, control_outcome) in [
                (0xDBu16, '[', Some(PeekOutcome::ControlOnly)),
                (0xDC, '\\', Some(PeekOutcome::ControlOnly)),
                (0xDD, ']', Some(PeekOutcome::ControlOnly)),
                (0xBD, '-', None),
                (0xBB, '=', None),
            ] {
                let scan = scan_code(vk);
                assert_eq!(
                    to_unicode_character(vk, scan, &plain),
                    PeekOutcome::Char(expected_char),
                    "vk {vk:#x} plain"
                );
                let ctrl_outcome = to_unicode_character(vk, scan, &with_ctrl);
                assert_ne!(
                    ctrl_outcome,
                    PeekOutcome::Char(expected_char),
                    "vk {vk:#x}: Ctrl must not report the printable character directly"
                );
                if let Some(expected_outcome) = control_outcome {
                    assert_eq!(ctrl_outcome, expected_outcome, "vk {vk:#x} Ctrl outcome");
                }
                assert_eq!(
                    resolve_character(vk, scan, &with_ctrl),
                    Some(expected_char),
                    "vk {vk:#x} resolves with Ctrl held"
                );
                assert_eq!(
                    resolve_character(vk, scan, &with_ctrl).map(Key::from_char),
                    Some(Key::from_char(expected_char))
                );
            }
            // Ctrl+Shift+'=' is Ctrl+'+' on a US keyboard: the re-query keeps Shift, so the
            // resolved key is '+' while the event still reports Ctrl.
            let mut plain_shift = plain;
            plain_shift[0x10] = 0x80;
            plain_shift[0xA0] = 0x80;
            let mut ctrl_shift = with_ctrl;
            ctrl_shift[0x10] = 0x80;
            ctrl_shift[0xA0] = 0x80;
            let plus = 0xBBu16;
            assert_eq!(
                resolve_character(plus, scan_code(plus), &plain_shift),
                Some('+')
            );
            assert_eq!(
                resolve_character(plus, scan_code(plus), &ctrl_shift),
                Some('+')
            );
            assert_eq!(
                resolve_character(plus, scan_code(plus), &ctrl_shift).map(Key::from_char),
                Some(Key::Char('+'))
            );
            assert_eq!(
                resolve_character(0xBD, scan_code(0xBD), &with_ctrl).map(Key::from_char),
                Some(Key::Char('-'))
            );
        }
    }
}

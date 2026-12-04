// SPDX-License-Identifier: MIT

use rune::{Key as Logical, KeyEvent, Modifier, Mods, PhysicalKeyCode, Tx};
use strata_desktop::keys::{Key, KeyPress, KeyPressParts, Modifiers, Typed};

/// Where a key is and what it types with nothing held, as far as Rune says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Origin {
    pub(crate) physical: Option<PhysicalKeyCode>,
    pub(crate) base: Option<char>,
}

#[cfg(any(test, feature = "qa"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct XKey {
    pub(crate) keycode: u32,
    pub(crate) base: Option<char>,
}

impl Origin {
    /// The origin of the key a handler is seeing.
    pub(super) fn of(tx: &Tx) -> Self {
        Self {
            physical: tx.physical_key(),
            base: tx.key_base(),
        }
    }

    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn from_x(key: XKey) -> Self {
        let physical = MAIN_BLOCK_ROWS.iter().find_map(|(first, keys)| {
            let along = usize::try_from(key.keycode.checked_sub(*first)?).ok()?;
            keys.get(along).copied()
        });
        Self {
            physical,
            base: key.base,
        }
    }
}

const OFF_THE_TABLE: u32 = 8;

const MAIN_BLOCK_ROWS: [(u32, &[PhysicalKeyCode]); 5] = [
    (
        10,
        &[
            PhysicalKeyCode::Digit1,
            PhysicalKeyCode::Digit2,
            PhysicalKeyCode::Digit3,
            PhysicalKeyCode::Digit4,
            PhysicalKeyCode::Digit5,
            PhysicalKeyCode::Digit6,
            PhysicalKeyCode::Digit7,
            PhysicalKeyCode::Digit8,
            PhysicalKeyCode::Digit9,
            PhysicalKeyCode::Digit0,
            PhysicalKeyCode::Minus,
            PhysicalKeyCode::Equal,
        ],
    ),
    (
        24,
        &[
            PhysicalKeyCode::KeyQ,
            PhysicalKeyCode::KeyW,
            PhysicalKeyCode::KeyE,
            PhysicalKeyCode::KeyR,
            PhysicalKeyCode::KeyT,
            PhysicalKeyCode::KeyY,
            PhysicalKeyCode::KeyU,
            PhysicalKeyCode::KeyI,
            PhysicalKeyCode::KeyO,
            PhysicalKeyCode::KeyP,
            PhysicalKeyCode::BracketLeft,
            PhysicalKeyCode::BracketRight,
        ],
    ),
    (
        38,
        &[
            PhysicalKeyCode::KeyA,
            PhysicalKeyCode::KeyS,
            PhysicalKeyCode::KeyD,
            PhysicalKeyCode::KeyF,
            PhysicalKeyCode::KeyG,
            PhysicalKeyCode::KeyH,
            PhysicalKeyCode::KeyJ,
            PhysicalKeyCode::KeyK,
            PhysicalKeyCode::KeyL,
            PhysicalKeyCode::Semicolon,
            PhysicalKeyCode::Quote,
            PhysicalKeyCode::Backquote,
        ],
    ),
    (51, &[PhysicalKeyCode::Backslash]),
    (
        52,
        &[
            PhysicalKeyCode::KeyZ,
            PhysicalKeyCode::KeyX,
            PhysicalKeyCode::KeyC,
            PhysicalKeyCode::KeyV,
            PhysicalKeyCode::KeyB,
            PhysicalKeyCode::KeyN,
            PhysicalKeyCode::KeyM,
            PhysicalKeyCode::Comma,
            PhysicalKeyCode::Period,
            PhysicalKeyCode::Slash,
        ],
    ),
];

fn x_keycode(physical: PhysicalKeyCode) -> Option<u32> {
    MAIN_BLOCK_ROWS.iter().find_map(|(first, keys)| {
        let along = keys.iter().position(|key| *key == physical)?;
        u32::try_from(along).ok().map(|along| first + along)
    })
}

fn keypad(physical: PhysicalKeyCode, typed: char) -> Option<(Key, Option<u8>)> {
    use PhysicalKeyCode::*;
    const DIGITS: [(PhysicalKeyCode, Key); 10] = [
        (Numpad0, Key::KP_0),
        (Numpad1, Key::KP_1),
        (Numpad2, Key::KP_2),
        (Numpad3, Key::KP_3),
        (Numpad4, Key::KP_4),
        (Numpad5, Key::KP_5),
        (Numpad6, Key::KP_6),
        (Numpad7, Key::KP_7),
        (Numpad8, Key::KP_8),
        (Numpad9, Key::KP_9),
    ];
    const OPERATORS: [(PhysicalKeyCode, Key); 5] = [
        (NumpadAdd, Key::KP_Add),
        (NumpadSubtract, Key::KP_Subtract),
        (NumpadMultiply, Key::KP_Multiply),
        (NumpadDivide, Key::KP_Divide),
        (NumpadEqual, Key::KP_Equal),
    ];
    if matches!(physical, NumpadDecimal | NumpadComma) {
        let key = match typed {
            ',' => Key::KP_Separator,
            _ => Key::KP_Decimal,
        };
        return Some((key, None));
    }
    let digit = DIGITS.iter().position(|(code, _)| *code == physical);
    let digit = digit.and_then(|digit| Some((DIGITS[digit].1, Some(u8::try_from(digit).ok()?))));
    let operator = OPERATORS.iter().find(|(code, _)| *code == physical);
    digit.or_else(|| operator.map(|(_, key)| (*key, None)))
}

fn held(mods: Mods) -> Modifiers {
    let mut held = Modifiers::empty();
    held.set(Modifiers::SHIFT_MASK, mods.shift);
    held.set(Modifiers::CONTROL_MASK, mods.ctrl || mods.cmd);
    held.set(Modifiers::ALT_MASK, mods.alt);
    held.set(Modifiers::SUPER_MASK, mods.logo);
    held
}

const FUNCTION_KEYS: [Key; 24] = [
    Key::F1,
    Key::F2,
    Key::F3,
    Key::F4,
    Key::F5,
    Key::F6,
    Key::F7,
    Key::F8,
    Key::F9,
    Key::F10,
    Key::F11,
    Key::F12,
    Key::F13,
    Key::F14,
    Key::F15,
    Key::F16,
    Key::F17,
    Key::F18,
    Key::F19,
    Key::F20,
    Key::F21,
    Key::F22,
    Key::F23,
    Key::F24,
];

/// The key of a logical key that is no character.
fn named(key: &Logical) -> Option<Key> {
    Some(match key {
        Logical::Enter => Key::Return,
        Logical::Backspace => Key::BackSpace,
        Logical::Delete => Key::Delete,
        Logical::Left => Key::Left,
        Logical::Right => Key::Right,
        Logical::Up => Key::Up,
        Logical::Down => Key::Down,
        Logical::Home => Key::Home,
        Logical::End => Key::End,
        Logical::PageUp => Key::Page_Up,
        Logical::PageDown => Key::Page_Down,
        Logical::Insert => Key::Insert,
        Logical::PrintScreen => Key::Print,
        Logical::ScrollLock => Key::Scroll_Lock,
        Logical::Pause => Key::Pause,
        Logical::Escape => Key::Escape,
        Logical::Tab => Key::Tab,
        Logical::ContextMenu => Key::Menu,
        Logical::Function(number) => *FUNCTION_KEYS.get(usize::from(number.checked_sub(1)?))?,
        _ => return None,
    })
}

fn modifier_key(modifier: Modifier) -> Option<Key> {
    Some(match modifier {
        Modifier::ShiftLeft => Key::Shift_L,
        Modifier::ShiftRight => Key::Shift_R,
        Modifier::ControlLeft => Key::Control_L,
        Modifier::ControlRight => Key::Control_R,
        Modifier::AltLeft => Key::Alt_L,
        Modifier::AltRight => Key::Alt_R,
        Modifier::SuperLeft => Key::Super_L,
        Modifier::SuperRight => Key::Super_R,
        _ => return None,
    })
}

/// A press of `key`, which is no character of the main block: it matches as itself.
fn of_key(key: Key, held: Modifiers, digit: Option<u8>) -> KeyPress {
    KeyPress::from_parts(KeyPressParts {
        key,
        modifiers: held,
        held,
        typed: Typed::Key(key),
        digit,
        fallback: false,
    })
}

/// A press that is no key and no character: a key Rune adds later, or an empty text event.
fn of_nothing(held: Modifiers) -> KeyPress {
    KeyPress::from_parts(KeyPressParts {
        key: Key::VoidSymbol,
        modifiers: held,
        held,
        typed: Typed::Nothing,
        digit: None,
        fallback: false,
    })
}

/// Composed multi-character text: no single key or character, but still real typed input.
fn of_composed_text(held: Modifiers) -> KeyPress {
    KeyPress::from_parts(KeyPressParts {
        key: Key::VoidSymbol,
        modifiers: held,
        held,
        typed: Typed::Text,
        digit: None,
        fallback: false,
    })
}

fn of_modifier(modifier: Modifier, pressed: bool, held: Modifiers) -> KeyPress {
    let Some(key) = modifier_key(modifier) else {
        return KeyPress::unmapped_modifier(held);
    };
    let own = of_key(key, Modifiers::empty(), None).modifier_key();
    let before = if pressed { held - own } else { held | own };
    of_key(key, before, None)
}

fn same_letter(typed: char, base: char) -> bool {
    typed == base || typed.to_lowercase().eq(base.to_lowercase())
}

fn as_laid_out(named: char, command: bool, base: Option<char>) -> char {
    match base {
        Some(base) if command && named.is_ascii() && !base.is_ascii() => base,
        _ => named,
    }
}

fn above_shifts_level(typed: char, mods: Mods, base: Option<char>) -> bool {
    !mods.shift && base.is_some_and(|base| !same_letter(typed, base))
}

/// The keycode the shared reading takes the position from.
fn keycode(origin: Origin, above: bool) -> u32 {
    match origin.physical {
        // No physical origin: the US key that types the character.
        None => 0,
        Some(_) if above => OFF_THE_TABLE,
        Some(physical) => x_keycode(physical).unwrap_or(OFF_THE_TABLE),
    }
}

fn of_character(named: char, command: bool, mods: Mods, origin: Origin) -> KeyPress {
    let mut held = held(mods);
    if let Some((key, digit)) = origin.physical.and_then(|physical| keypad(physical, named)) {
        return of_key(key, held, digit);
    }
    let typed = as_laid_out(named, command, origin.base);
    // Caps Lock, which Rune's modifiers do not carry, types the capital with no Shift.
    if typed.is_uppercase() && !mods.shift {
        held |= Modifiers::LOCK_MASK;
    }
    let above = above_shifts_level(typed, mods, origin.base);
    KeyPress::from_signal(Key::from_char(typed), keycode(origin, above), held)
}

/// The press `event` is, before any alias is read (`strata_desktop::keys::rewrite`).
pub(super) fn read(event: &KeyEvent, origin: Origin) -> KeyPress {
    let mods = event.mods;
    match &event.key {
        Logical::Command(character) => of_character(*character, true, mods, origin),
        Logical::Text(text) => {
            let mut characters = text.chars();
            match (characters.next(), characters.next()) {
                (Some(character), None) => of_character(character, false, mods, origin),
                (Some(_), Some(_)) => of_composed_text(held(mods)),
                (None, _) => of_nothing(held(mods)),
            }
        }
        Logical::Modifier { modifier, pressed } => of_modifier(*modifier, *pressed, held(mods)),
        key => named(key).map_or_else(
            || of_nothing(held(mods)),
            |key| of_key(key, held(mods), None),
        ),
    }
}

#[cfg(test)]
mod tests;

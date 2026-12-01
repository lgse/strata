// SPDX-License-Identifier: MIT

use rune::{Key as Logical, KeyEvent, Modifier, Mods, PhysicalKeyCode as At};
use strata_desktop::keys::{
    Binding, Key, KeyPress, Map, Modifiers, SHORTCUT_MODIFIERS,
    bindings::{
        ARROW_SCOPE, CONTEXT_MENU, COPY, FILTER_SLASH, FOCUS_PREVIOUS, HIDDEN_FILES, NEW_FOLDER,
        PROPERTIES, REFRESH, SELECT_ALL, SETTINGS, TAB_NUMBERS, TEXT_LARGER, UNDO, VIEW_COLUMNS,
    },
};

use super::{Origin, read};

const NOWHERE: Origin = Origin {
    physical: None,
    base: None,
};

fn m(ctrl: bool, shift: bool) -> Mods {
    let mut r = Mods::default();
    (r.ctrl, r.cmd, r.shift) = (ctrl, ctrl, shift);
    r
}
fn at(physical: At, base: char) -> Origin {
    Origin {
        physical: Some(physical),
        base: Some(base),
    }
}
fn typed(ch: char, mods: Mods, origin: Origin) -> KeyPress {
    read(
        &KeyEvent {
            key: Logical::Text(ch.to_string()),
            mods,
        },
        origin,
    )
}
fn chord(ch: char, mods: Mods, origin: Origin) -> KeyPress {
    read(
        &KeyEvent {
            key: Logical::Command(ch),
            mods,
        },
        origin,
    )
}
fn named(key: Logical, mods: Mods) -> KeyPress {
    read(&KeyEvent { key, mods }, NOWHERE)
}

#[test]
fn key_press_translation_covers_layouts_fallbacks_keypad_named_and_void_keys() {
    crate::startup::install_key_library().unwrap();
    let (none, shift, ctrl, cs) = (
        Mods::default(),
        m(false, true),
        m(true, false),
        m(true, true),
    );

    // 1. Layouts & physical fallbacks (US, AZERTY, QWERTZ, Dvorak, ru, el, shifted punctuation).
    for (p, b) in [
        (chord('c', ctrl, at(At::KeyC, 'c')), COPY.primary().unwrap()),
        (
            chord('a', ctrl, at(At::KeyQ, 'a')),
            SELECT_ALL.primary().unwrap(),
        ),
        (chord('z', ctrl, at(At::KeyY, 'z')), UNDO.primary().unwrap()),
        (typed('j', none, at(At::KeyC, 'j')), Binding::plain(Key::j)),
        (typed('о', none, at(At::KeyJ, 'о')), Binding::plain(Key::j)),
        (typed('О', shift, at(At::KeyJ, 'о')), Binding::shift(Key::j)),
        (typed('ς', none, at(At::KeyW, 'ς')), Binding::plain(Key::w)),
        (
            chord('.', ctrl, at(At::Slash, '.')),
            Binding::ctrl(Key::period),
        ),
        (
            chord(';', ctrl, at(At::KeyQ, ';')),
            Binding::ctrl(Key::semicolon),
        ),
        (
            chord('>', cs, at(At::Period, '.')),
            Binding::ctrl(Key::greater),
        ),
        (
            chord('.', cs, at(At::Comma, ';')),
            Binding::ctrl(Key::period),
        ),
        (
            typed('/', shift, at(At::Digit7, '7')),
            Binding::plain(Key::slash),
        ),
        (
            chord('c', cs, at(At::KeyC, 'ב')),
            Binding::ctrl_shift(Key::c),
        ),
        (typed('С', shift, at(At::KeyC, 'с')), Binding::shift(Key::c)),
        (
            typed('{', none, at(At::Digit7, '7')),
            Binding::plain(Key::braceleft),
        ),
        (
            typed('1', none, at(At::Digit1, 'ą')),
            Binding::plain(Key::_1),
        ),
    ] {
        assert!(p.is(b), "{p:?} vs {b:?}");
    }
    assert!(typed('/', shift, at(At::Digit7, '7')).is(FILTER_SLASH));
    assert!(chord('\\', cs, at(At::Backslash, '*')).is(ARROW_SCOPE));
    assert!(chord('a', ctrl, at(At::KeyA, 'a')).is(SELECT_ALL));

    // 2. Non-ASCII fallback, beyond-ASCII keysym recording, Caps Lock, digits & level-3 symbols.
    let es = chord('c', ctrl, at(At::KeyC, 'с'));
    assert!(
        es.is(COPY) && es.used_fallback() && !chord('c', ctrl, at(At::KeyC, 'c')).used_fallback()
    );
    assert!(chord('.', ctrl, at(At::Period, 'ю')).is(HIDDEN_FILES.in_map(Map::Default)));
    assert!(chord('c', cs, at(At::KeyC, 'с')).used_fallback());

    for (p, b) in [
        (
            typed('я', none, NOWHERE),
            Binding::plain(Key::from_keysym(0x6d1)),
        ),
        (
            typed('Я', shift, NOWHERE),
            Binding::shift(Key::from_keysym(0x6d1)),
        ),
        (
            typed('É', none, NOWHERE),
            Binding::plain(Key::from_keysym(0xe9)),
        ),
        (
            typed('ą', none, at(At::KeyA, 'a')),
            Binding::plain(Key::from_keysym(0x1b1)),
        ),
    ] {
        assert!(p.binding() == Some(b) && p.is(b));
    }
    for (p, ch) in [
        (typed('C', none, at(At::KeyC, 'c')), 'C'),
        (typed('С', none, at(At::KeyC, 'с')), 'С'),
    ] {
        assert!(
            p.is(Binding::plain(Key::c)) && !p.is(Binding::shift(Key::c)) && p.text() == Some(ch)
        );
    }
    assert!(chord('&', ctrl, at(At::Digit1, '&')).is(VIEW_COLUMNS));
    assert_eq!(
        [
            chord('!', cs, at(At::Digit1, '1')),
            chord('1', cs, at(At::Digit1, '&')),
            chord('"', cs, at(At::Digit2, '2'))
        ]
        .map(|p| p.digit_in(TAB_NUMBERS)),
        [Some(1), Some(1), Some(2)]
    );
    assert!(!chord('!', cs, at(At::Digit1, '1')).is(VIEW_COLUMNS));
    let og = typed('ą', none, at(At::KeyA, 'a'));
    assert!(!og.used_fallback() && !og.is(Binding::plain(Key::a)) && og.text() == Some('ą'));
    assert!(!typed('¹', none, at(At::Digit1, '&')).is(Binding::plain(Key::_1)));

    // 3. Keypad, named keys, originless, composed, void, and own-modifier press/release.
    let five = typed('5', none, at(At::Numpad5, '5'));
    assert!(five.is(Binding::plain(Key::_5)) && five.text() == Some('5'));
    assert!(chord('+', ctrl, at(At::NumpadAdd, '+')).is(TEXT_LARGER));
    assert!(!chord('.', ctrl, at(At::NumpadDecimal, '.')).is(HIDDEN_FILES.in_map(Map::Default)));
    assert!(!chord(',', ctrl, at(At::NumpadDecimal, ',')).is(SETTINGS));
    assert_eq!(
        (
            typed('.', none, at(At::NumpadDecimal, '.')).text(),
            typed(',', none, at(At::NumpadDecimal, ',')).text()
        ),
        (Some('.'), Some(','))
    );

    let mut all_m = cs;
    (all_m.alt, all_m.logo) = (true, true);
    let f5 = named(Logical::Function(5), all_m);
    assert!(f5.is(REFRESH.ignoring(SHORTCUT_MODIFIERS)) && !f5.is(REFRESH));
    assert!(named(Logical::Tab, shift).is(FOCUS_PREVIOUS));
    let (mut alt, mut logo, mut ctrl_only) = (none, none, none);
    (alt.alt, logo.logo, ctrl_only.ctrl) = (true, true, true);
    assert!(named(Logical::Enter, alt).is(PROPERTIES));
    assert!(
        named(Logical::ContextMenu, none).is(CONTEXT_MENU)
            && named(Logical::Function(10), shift).is(CONTEXT_MENU)
    );
    assert!(!named(Logical::ContextMenu, logo).is(CONTEXT_MENU));
    assert!(chord('c', ctrl, NOWHERE).is(COPY) && chord('n', cs, NOWHERE).is(NEW_FOLDER));
    assert_eq!(chord('!', cs, NOWHERE).digit_in(TAB_NUMBERS), Some(1));
    assert!(typed('h', ctrl_only, NOWHERE).is(HIDDEN_FILES.in_map(Map::Default)));
    let cyr = typed('с', none, NOWHERE);
    assert!(!cyr.is(Binding::plain(Key::c)) && cyr.text() == Some('с'));

    let comp = read(
        &KeyEvent {
            key: Logical::Text("ab".into()),
            mods: none,
        },
        NOWHERE,
    );
    assert!(
        (comp.text(), comp.binding()) == (None, None) && !comp.is_modifier() && !comp.is_void()
    );
    let fn_k = named(
        Logical::Modifier {
            modifier: Modifier::Fn,
            pressed: true,
        },
        shift,
    );
    assert!(fn_k.is_modifier() && fn_k.is_void() && fn_k.modifiers() == Modifiers::SHIFT_MASK);
    let sl = named(Logical::ScrollLock, none);
    assert!(sl.is_modifier() && !sl.is_void());
    for ev in [Logical::Function(25), Logical::Text(String::new())] {
        let p = named(ev, none);
        assert!(p.is_void() && !p.is_modifier() && p.text().is_none() && p.binding().is_none());
    }
    let single = typed('é', none, NOWHERE);
    assert!(!single.is_void() && !single.is_modifier() && single.text() == Some('é'));
    let down = named(
        Logical::Modifier {
            modifier: Modifier::ShiftLeft,
            pressed: true,
        },
        shift,
    );
    assert!(
        down.is_modifier()
            && down.modifier_key() == Modifiers::SHIFT_MASK
            && down.modifiers().is_empty()
    );
    assert_eq!(
        named(
            Logical::Modifier {
                modifier: Modifier::ShiftLeft,
                pressed: false
            },
            none
        )
        .modifiers(),
        Modifiers::SHIFT_MASK
    );
}

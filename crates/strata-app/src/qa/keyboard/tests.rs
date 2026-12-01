// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_qa::{Keymap, Modifier};

use super::Keyboard;

fn km(layouts: &str, variants: &str, group: u8) -> Keymap {
    Keymap {
        layouts: layouts.into(),
        variants: variants.into(),
        group,
        caps_lock: false,
    }
}

#[test]
fn chords_held_modifiers_layouts_and_dead_keys() {
    let mut kb = Keyboard::default();

    let down = kb.press("Down", &[Modifier::Shift]).unwrap();
    assert!(down.key == Key::Down && down.mods.shift && !down.mods.ctrl);
    let ctrl_a = kb.press("a", &[Modifier::Ctrl]).unwrap();
    assert!(
        ctrl_a.key == Key::Command('a')
            && ctrl_a.mods.ctrl
            && ctrl_a.mods.cmd
            && !ctrl_a.mods.shift
    );
    let q = kb.press("question", &[]).unwrap();
    assert!(q.key == Key::Text("?".into()) && q.mods.shift);
    assert!(kb.press("NoSuchKey", &[]).is_err());

    kb.hold(Modifier::Ctrl);
    kb.hold(Modifier::Ctrl);
    let held = kb.press("Down", &[Modifier::Shift]).unwrap();
    assert!(held.mods.ctrl && held.mods.shift);
    kb.release(Modifier::Ctrl);
    assert_eq!(kb.mods(), Mods::default());
    assert!(!kb.press("Down", &[]).unwrap().mods.ctrl);

    kb.set_layout(&km("us,ru", "", 1)).unwrap();
    assert_eq!(kb.press("j", &[]).unwrap().key, Key::Text("о".into()));
    assert_eq!(
        kb.press("v", &[Modifier::Ctrl]).unwrap().key,
        Key::Command('v')
    );
    assert_eq!(kb.press("Return", &[]).unwrap().key, Key::Enter);
    assert_eq!(
        kb.typed('j').map(|k| k.key.clone()),
        Some(Key::Text("о".into()))
    );
    assert_eq!(
        kb.typed('é').map(|k| k.key.clone()),
        Some(Key::Text("é".into()))
    );
    assert!(kb.set_layout(&km("no-such-layout", "", 0)).is_err());
    assert_eq!(kb.press("j", &[]).unwrap().key, Key::Text("о".into()));
    kb.set_layout(&km("us", "", 0)).unwrap();
    assert_eq!(kb.press("j", &[]).unwrap().key, Key::Text("j".into()));

    kb.set_layout(&km("cn", "altgr-pinyin", 0)).unwrap();
    let mut strike = |n, m: &[Modifier]| kb.strike(n, m).unwrap().map(|e| e.key.clone());
    assert_eq!(strike("1", &[Modifier::AltGr]), None);
    assert_eq!(strike("a", &[]), Some(Key::Text("ā".into())));
    assert_eq!(strike("3", &[Modifier::AltGr]), None);
    assert_eq!(strike("Escape", &[]), Some(Key::Escape));
    assert_eq!(strike("o", &[]), Some(Key::Text("o".into())));
    assert_eq!(strike("3", &[Modifier::AltGr]), None);
    assert_eq!(strike("m", &[]), None);
    assert_eq!(strike("m", &[]), Some(Key::Text("m".into())));
}

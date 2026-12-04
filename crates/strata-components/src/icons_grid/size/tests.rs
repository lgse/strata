// SPDX-License-Identifier: MIT

use rune::{Chord, ChordKey, ChordMod, GesturePhase, Key, KeyEvent, Mods, WheelEvent};

use super::*;

const CTRL_ALT: Mods = Mods {
    shift: false,
    cmd: true,
    alt: true,
    ctrl: true,
    logo: false,
};

fn listing(keys: &SizeKeys, key: Key, mods: Mods) -> Option<SizeCommand> {
    keys.listing_command(&KeyInput::new(&KeyEvent { key, mods }))
}

#[test]
fn size_keys_default_tenxer_rebind_and_intent() {
    let off = SizeKeys::default_map();
    let shifted = Mods {
        shift: true,
        ..CTRL_ALT
    };
    let ctrl_only = Mods {
        alt: false,
        ..CTRL_ALT
    };
    for (key, mods, expected) in [
        (Key::Command('='), CTRL_ALT, Some(SizeCommand::Step(1))),
        (Key::Text("=".into()), CTRL_ALT, Some(SizeCommand::Step(1))),
        (Key::Text("+".into()), shifted, Some(SizeCommand::Step(1))),
        (Key::Command('-'), CTRL_ALT, Some(SizeCommand::Step(-1))),
        (Key::Command('0'), CTRL_ALT, Some(SizeCommand::Reset)),
        (Key::Command('='), ctrl_only, None),
    ] {
        assert_eq!(listing(&off, key, mods), expected);
    }

    // Plain +/-/= only apply in 10xer mode, while Ctrl+Alt chords continue working.
    let on = SizeKeys::default_map().with_tenxer(true);
    for (key, step) in [("+", 1), ("=", 1), ("-", -1)] {
        let mods = Mods {
            shift: key == "+",
            ..Mods::default()
        };
        assert_eq!(listing(&off, Key::Text(key.into()), mods), None);
        assert_eq!(
            listing(&on, Key::Text(key.into()), mods),
            Some(SizeCommand::Step(step))
        );
    }
    assert_eq!(
        listing(&on, Key::Command('-'), CTRL_ALT),
        Some(SizeCommand::Step(-1))
    );

    // Rebinding a default chord replaces it while preserving 10xer plain keys.
    let mut rebound = on;
    rebound.bind(
        SizeCommand::Step(1),
        vec![
            Chord::new(ChordKey::Up)
                .with(ChordMod::Ctrl)
                .with(ChordMod::Shift),
        ],
    );
    let ctrl_shift = Mods {
        shift: true,
        cmd: true,
        ctrl: true,
        ..Mods::default()
    };
    assert_eq!(
        listing(&rebound, Key::Up, ctrl_shift),
        Some(SizeCommand::Step(1))
    );
    assert_eq!(listing(&rebound, Key::Command('='), CTRL_ALT), None);
    assert_eq!(
        listing(
            &rebound,
            Key::Text("+".into()),
            Mods {
                shift: true,
                ..Mods::default()
            }
        ),
        Some(SizeCommand::Step(1)),
    );

    assert_eq!(
        size_command(&Intent::Other(Rc::new(SizeCommand::Reset))),
        Some(SizeCommand::Reset)
    );
    assert_eq!(
        size_command(&Intent::Edge(crate::contract::Direction::Up)),
        None
    );
}

#[test]
fn wheel_steps_filtering_and_accumulation() {
    let cs_mods = Mods {
        shift: true,
        cmd: true,
        ctrl: true,
        ..Mods::default()
    };
    let wheel = |dy: f32, precise: bool| {
        WheelEvent::new(0.0, dy)
            .precise(precise)
            .phase(GesturePhase::Moved)
            .mods(cs_mods)
    };

    assert!(WheelSteps::claims(&wheel(1.0, false)));
    let mut alt = wheel(1.0, false);
    alt.mods.alt = true;
    assert!(!WheelSteps::claims(&alt));
    let mut ctrl = wheel(1.0, false);
    ctrl.mods.shift = false;
    assert!(!WheelSteps::claims(&ctrl));

    let mut w = WheelSteps::default();
    assert_eq!(w.steps(&wheel(40.0, false)), 1);
    assert_eq!(w.steps(&wheel(-120.0, false)), -1);
    assert_eq!(w.steps(&wheel(4.0, true)), 0);
    assert_eq!(w.steps(&wheel(4.0, true)), 0);
    assert_eq!(w.steps(&wheel(4.0, true)), 1);
    assert_eq!(w.steps(&wheel(-9.0, true)), 0);
    assert_eq!(w.steps(&wheel(-25.0, true)), -3);
    assert_eq!(
        w.steps(&WheelEvent::new(30.0, 0.0).precise(true).mods(cs_mods)),
        3
    );
}

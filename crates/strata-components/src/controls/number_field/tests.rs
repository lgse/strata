// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, Tx, col, el};
use strata_kit::look::Look;

use super::state::NumberFieldState;
use super::view::{NumberField, key_step};
use crate::controls::slider::Range;

fn roundness(v: f64) -> NumberFieldState {
    NumberFieldState::new(v, Range::new(0.0, 200.0, 10.0)).suffix("%")
}

fn workers(v: f64) -> NumberFieldState {
    NumberFieldState::new(v, Range::new(1.0, 16.0, 1.0))
}

fn typed(st: &mut NumberFieldState, text: &str) {
    st.edit_mut().replace_text(text);
    st.edited();
}

#[test]
fn number_field_state_keys_blur_wheel_and_mounted_behavior() {
    // 1. Suffix parsing, clamping, invalid reversion, decimals, and stepping.
    let mut st = roundness(60.0);
    assert_eq!(st.value_text(), "60%");
    for (text, val) in [("80", 80.0), (" 80 % ", 80.0), ("+70", 70.0), ("7", 7.0)] {
        typed(&mut st, text);
        assert!(!st.invalid() && st.commit_text() == Some(val));
        st.set_value(60.0);
    }
    st.set_value(400.0);
    assert_eq!(st.value(), 200.0);
    let mut px = NumberFieldState::new(13.0, Range::new(8.0, 48.0, 1.0)).suffix(" px");
    for text in ["14px", "14 px", "14"] {
        typed(&mut px, text);
        assert_eq!(px.parse(), Some(14.0));
    }

    let mut w = workers(4.0);
    for bad in ["40", "0", "-3", "abc", "", "1e1", "4.5", "inf", "%"] {
        typed(&mut w, bad);
        assert!(w.invalid() && w.commit_text().is_none() && w.edit().text == "4");
    }
    let mut dec = NumberFieldState::new(0.0, Range::new(-5.0, 5.0, 0.5));
    typed(&mut dec, "-2.5");
    assert_eq!(dec.commit_text(), Some(-2.5));
    typed(&mut dec, "1.25");
    assert_eq!(dec.commit_text(), Some(1.3));
    typed(&mut w, "9");
    assert_eq!(w.step(1), Some(10.0));
    typed(&mut w, "junk");
    assert_eq!(w.step(-1), Some(9.0));
    assert!(workers(16.0).step(1).is_none() && workers(1.0).step(-1).is_none());

    // 2. Key routing, blur with hold guard, and wheel accumulation.
    let none = Mods::default();
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..none
    };
    let shift = Mods {
        shift: true,
        ..none
    };
    let mut st = roundness(60.0);
    for (k, m, want) in [
        (Key::Up, none, Some(Some(70.0))),
        (Key::Down, none, Some(Some(60.0))),
        (Key::PageUp, none, Some(Some(160.0))),
        (Key::End, ctrl, Some(Some(200.0))),
        (Key::Home, ctrl, Some(Some(0.0))),
        (Key::Home, none, None),
        (Key::Up, shift, None),
    ] {
        assert_eq!(key_step(&mut st, &KeyEvent { key: k, mods: m }), want);
    }
    typed(&mut st, "90");
    assert_eq!(
        key_step(
            &mut st,
            &KeyEvent {
                key: Key::Enter,
                mods: none
            }
        ),
        Some(Some(90.0))
    );
    typed(&mut st, "900");
    assert_eq!(
        key_step(
            &mut st,
            &KeyEvent {
                key: Key::Enter,
                mods: none
            }
        ),
        Some(None)
    );

    let mut b = workers(4.0);
    b.edit_mut().focused = true;
    typed(&mut b, "6");
    assert_eq!(b.blurred(), None);
    b.hold(true);
    b.edit_mut().focused = false;
    assert_eq!(b.blurred(), None);
    b.hold(false);
    assert_eq!(b.blurred(), Some(Some(6.0)));
    assert_eq!(b.blurred(), None);
    b.edit_mut().focused = true;
    b.blurred();
    typed(&mut b, "99");
    b.edit_mut().focused = false;
    assert!(b.blurred() == Some(None) && b.edit().text == "6");

    let mut r = roundness(60.0);
    assert_eq!(r.wheel(1.0, false), Some(70.0));
    assert_eq!(r.wheel(25.0, true), None);
    assert_eq!(r.wheel(25.0, true), Some(80.0));
    assert_eq!(r.wheel(0.0, false), None);

    // 3. Mounted: on_menu returning false keeps blur commit; steppers(false) supports Enter/Tab/revert.
    struct Host {
        field: NumberFieldState,
        look: Look,
        heard: Vec<f64>,
        steppers: bool,
    }
    fn nf(steppers: bool) -> NumberField<Host> {
        let mut f = NumberField::new("n", |h: &Host| &h.field, |h: &mut Host| &mut h.field)
            .label("Workers")
            .steppers(steppers)
            .on_change(|h: &mut Host, v, _| h.heard.push(v));
        if steppers {
            f = f.on_menu(|_: &mut Host, _, _: &mut Tx| false);
        }
        f
    }
    fn view(h: &Host, _: &mut Cx<Host>) -> El {
        col().child(nf(h.steppers).build(h, &h.look)).child(
            el().key("other")
                .label("Other")
                .size(40.0, 20.0)
                .focusable(true)
                .on_press(|_: &mut Host| {}),
        )
    }
    let frames = |rt: &mut Runtime<Host>| {
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
    };
    let send = |rt: &mut Runtime<Host>, keys: &[Key]| {
        for k in keys {
            rt.key(KeyEvent {
                key: k.clone(),
                mods: Mods::default(),
            });
            frames(rt);
        }
    };
    let mount = |steppers: bool| {
        let h = Host {
            field: workers(4.0),
            look: Look::fallback(false),
            heard: Vec::new(),
            steppers,
        };
        let mut rt = Runtime::new(h, view, (400.0, 200.0), Env::new(false, 1.0));
        rt.poll = Some(|h, _, tx| nf(h.steppers).poll(h, tx));
        rt.frame(0.0);
        frames(&mut rt);
        rt
    };
    let input_xy = |rt: &Runtime<Host>| {
        let r = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("n-input"))
            .unwrap()
            .rect;
        (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
    };

    let mut rt = mount(true);
    let (x, y) = input_xy(&rt);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt);
    send(&mut rt, &[Key::End, Key::Backspace, Key::Text("9".into())]);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    frames(&mut rt);
    send(&mut rt, &[Key::Tab]);
    assert!(!rt.state.field.edit().focused && rt.state.heard == [9.0]);

    let mut rt = mount(false);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| matches!(e.key.as_deref(), Some("n-decrease" | "n-increase")))
    );
    let (x, y) = input_xy(&rt);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt);
    send(
        &mut rt,
        &[
            Key::End,
            Key::Backspace,
            Key::Text("1".into()),
            Key::Text("2".into()),
            Key::Enter,
        ],
    );
    assert_eq!(rt.state.heard, [12.0]);
    send(
        &mut rt,
        &[Key::End, Key::Backspace, Key::Text("4".into()), Key::Tab],
    );
    assert_eq!(rt.state.heard, [12.0, 14.0]);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt);
    send(
        &mut rt,
        &[Key::Text("9".into()), Key::Text("9".into()), Key::Enter],
    );
    assert_eq!(rt.state.field.edit().text, "14");
}

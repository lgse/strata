// SPDX-License-Identifier: MIT

use rune::{Color, Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::Look;

use super::state::Part;
use super::*;

const M: f32 = 8.0;

fn laid_out(c: Srgba, alpha: bool) -> ColorPickerState {
    let mut st = ColorPickerState::new(Srgba::WHITE)
        .alpha(alpha)
        .with_value(c);
    st.set_size(Part::Plane, 232.0, 152.0);
    st.set_size(Part::Hue, 232.0, 24.0);
    st.set_size(Part::Alpha, 232.0, 24.0);
    st
}

#[test]
fn srgba_hsv_picker_state_and_recent_cap() {
    let c = Srgba::rgb(0xaa, 0xbb, 0xcc);
    for s in ["#abc", "#ABC", "abc", "#aabbcc", "  #aabbcc \t"] {
        assert_eq!(Srgba::parse_hex(s), Some(c));
    }
    assert_eq!(
        Srgba::parse_hex("#abcd"),
        Some(Srgba::rgba(0xaa, 0xbb, 0xcc, 0xdd))
    );
    assert_eq!(
        "#12345678".parse::<Srgba>(),
        Ok(Srgba::rgba(0x12, 0x34, 0x56, 0x78))
    );
    for bad in [
        "", "#", "#12", "#12345", "##fff", "#ggg", "#+12", "#éé", "red",
    ] {
        assert_eq!(Srgba::parse_hex(bad), None, "{bad:?}");
    }
    for (css, want) in [
        ("abc", Srgba::rgb(0xaa, 0xbb, 0xcc)),
        ("red", Srgba::rgb(255, 0, 0)),
        ("RebeccaPurple", Srgba::rgb(0x66, 0x33, 0x99)),
        ("rgb(10, 20, 30)", Srgba::rgb(10, 20, 30)),
        ("rgba(10, 20, 30, 0.5)", Srgba::rgba(10, 20, 30, 128)),
        ("hsl(120, 100%, 50%)", Srgba::rgb(0, 255, 0)),
        ("transparent", Srgba::rgba(0, 0, 0, 0)),
    ] {
        assert_eq!(Srgba::parse_css(css), Some(want), "{css:?}");
    }
    assert_eq!(Srgba::parse_css("not-a-color"), None);
    assert_eq!("#12".parse::<Srgba>(), Err(ParseHexError));

    for text in ["#abc", "#1e1e2e", "#4fd6ff80", "#00000000"] {
        let ours: Color = Srgba::parse_hex(text).unwrap().into();
        let rune = rune::color::hex(text).unwrap();
        assert!(
            (ours.r - rune.r).abs() < 1e-6
                && (ours.g - rune.g).abs() < 1e-6
                && (ours.b - rune.b).abs() < 1e-6
                && (ours.a - rune.a).abs() < 1e-6
        );
    }
    assert_eq!(
        (
            Srgba::rgba(0xAB, 0x01, 0xEF, 0x80).hex().as_str(),
            Srgba::rgba(0xAB, 0x01, 0xEF, 0x80).hex_rgb().as_str()
        ),
        ("#ab01ef80", "#ab01ef")
    );
    assert_eq!(
        Srgba::from(Color {
            r: 2.0,
            g: -1.0,
            b: f32::NAN,
            a: 1.5
        }),
        Srgba::rgba(255, 0, 0, 255)
    );
    for v in (0..=255u8).step_by(17) {
        for sample in [Srgba::rgba(v, 0, 0, 255), Srgba::rgba(0, v, v, v)] {
            assert_eq!(Srgba::from(Color::from(sample)), sample);
            assert_eq!(Hsv::of(sample).to_srgba(), sample);
        }
    }
    assert_eq!(
        Hsv {
            h: 360.0,
            s: 1.0,
            v: 1.0,
            a: 1.0
        }
        .to_srgba(),
        Srgba::rgb(255, 0, 0)
    );
    let before = Hsv::of(Srgba::rgb(0x34, 0xd3, 0x99));
    let (grey, black) = (
        Hsv::of_keeping(Srgba::rgb(0x80, 0x80, 0x80), before),
        Hsv::of_keeping(Srgba::BLACK, before),
    );
    assert!(
        (grey.h, grey.s) == (before.h, 0.0)
            && (black.h, black.s, black.v) == (before.h, before.s, 0.0)
    );

    let mut recent = Vec::new();
    for v in 0..10 {
        remember(&mut recent, Srgba::rgb(v, v, v), RECENT_MAX);
    }
    remember(&mut recent, Srgba::rgb(5, 5, 5), RECENT_MAX);
    assert_eq!(
        recent,
        [5, 9, 8, 7, 6, 4, 3, 2].map(|v| Srgba::rgb(v, v, v))
    );

    // Opaque strips alpha; alpha keeps it.
    let mut st = ColorPickerState::new(Srgba::rgba(1, 2, 3, 4));
    assert_eq!(st.value(), Srgba::rgb(1, 2, 3));
    st.edit_mut().replace_text("#11223344");
    st.edited();
    assert!(
        !st.invalid()
            && st.commit_text()
            && st.value() == Srgba::rgb(0x11, 0x22, 0x33)
            && st.edit().text == "#112233"
    );
    let mut glass = ColorPickerState::new(Srgba::WHITE)
        .alpha(true)
        .with_value(Srgba::rgba(1, 2, 3, 4));
    assert_eq!(
        (glass.value(), glass.edit().text.as_str()),
        (Srgba::rgba(1, 2, 3, 4), "#01020304")
    );
    glass.edit_mut().replace_text("rgba(16, 32, 48, 0.5)");
    glass.edited();
    assert!(
        !glass.invalid()
            && glass.commit_text()
            && glass.value() == Srgba::rgba(16, 32, 48, 128)
            && glass.edit().text == "#10203080"
    );

    // Plane corners, hue preservation through black, cancel restore, unmoved noop, and keyboard steps.
    let mut st = laid_out(Srgba::rgb(0x34, 0xd3, 0x99), false);
    let hue = st.hsv().h;
    assert!(
        st.press(Part::Plane, 200.0, 40.0, M)
            && st.drag(200.0, 400.0, M)
            && st.value() == Srgba::BLACK
    );
    assert!(
        st.drag(200.0, 40.0, M)
            && st.hsv().h == hue
            && st.release(false) == Some(ColorChange::Commit)
    );

    let start = Srgba::rgb(0x89, 0xb4, 0xfa);
    let mut st = laid_out(start, false);
    st.press(Part::Hue, 20.0, 12.0, M);
    st.drag(30.0, 12.0, M);
    assert!(
        st.value() != start && st.release(true) == Some(ColorChange::Cancel) && st.value() == start
    );
    let (x, y) = (M + st.hsv().s * 216.0, M + (1.0 - st.hsv().v) * 136.0);
    st.press(Part::Plane, x, y, M);
    assert_eq!(st.release(false), None);

    let mut st = laid_out(Srgba::rgb(255, 0, 0), true);
    st.press(Part::Hue, M + 216.0 / 3.0 + 0.1, 12.0, M);
    assert!(st.hsv().h == 120.0 && st.value() == Srgba::rgb(0, 255, 0));
    st.release(false);
    assert!(
        st.strip_step(Part::Hue, 1)
            && st.hsv().h == 121.0
            && st.strip_end(Part::Hue, true)
            && !st.strip_step(Part::Hue, 1)
    );
    assert!(
        st.strip_end(Part::Alpha, false)
            && st.value().a == 0
            && !st.strip_step(Part::Alpha, -10)
            && st.strip_step(Part::Alpha, 10)
            && st.value().a == 26
    );

    let mut st = laid_out(Srgba::rgb(0, 0, 255), false);
    assert!(
        st.pick(Srgba::rgb(0x80, 0x80, 0x80))
            && st.hsv().h == 240.0
            && !st.pick(Srgba::rgb(0x80, 0x80, 0x80))
    );
    st.set_value(Srgba::WHITE);
    assert!(!st.plane_step(0, 1));

    // Typed hex revert, blur with hold guard, commit_pending, and popover close(cancel) vs close(keep).
    let mut st = laid_out(Srgba::rgb(0x34, 0xd3, 0x99), false);
    st.edit_mut().replace_text("#12");
    st.edited();
    assert!(st.invalid() && st.revert_text() && !st.revert_text() && st.edit().text == "#34d399");
    st.edit_mut().replace_text("abc");
    st.edit.focused = true;
    assert_eq!(st.blurred(), None);
    st.hold(true);
    st.edit.focused = false;
    assert_eq!(st.blurred(), None);
    st.hold(false);
    assert_eq!(st.blurred(), Some(true));
    assert_eq!(st.value(), Srgba::rgb(0xaa, 0xbb, 0xcc));
    assert_eq!(st.blurred(), None);

    st.edit_mut().replace_text("#00f");
    assert!(st.commit_pending() && st.hsv().h == 240.0 && !st.commit_pending());
    st.edit_mut().replace_text("nope");
    assert!(!st.commit_pending() && st.edit().text == "#0000ff");

    let mut st = laid_out(start, false);
    st.open();
    st.pick(Srgba::rgb(1, 2, 3));
    assert!(st.close(true) == (false, true) && st.value() == start && !st.is_open());
    st.open();
    st.pick(Srgba::rgb(1, 2, 3));
    st.edit_mut().replace_text("#456");
    assert!(st.close(false) == (true, true) && st.value() == Srgba::rgb(0x44, 0x55, 0x66));
}

#[test]
fn mounted_popover_keyboard_hex_sliders_done_escape_and_outside_click() {
    struct Host {
        picker: ColorPickerState,
        look: Look,
        changes: Vec<(Srgba, ColorChange)>,
        closed: Vec<bool>,
    }
    fn picker() -> ColorPicker<Host> {
        ColorPicker::new("pick", |h: &Host| &h.picker, |h: &mut Host| &mut h.picker)
            .label("Background")
            .words(PickerWords {
                plane: "SV".into(),
                hue: "Hue".into(),
                alpha: "Alpha".into(),
                hex: "Hex".into(),
                done: "Done".into(),
                ..PickerWords::default()
            })
            .on_change(|h, c, ch, _| h.changes.push((c, ch)))
            .on_close(|h, ch, _| h.closed.push(ch))
    }
    fn view(h: &Host, _: &mut Cx<Host>) -> El {
        let mut layer = Vec::new();
        let trigger = picker().button(h, &h.look, &mut layer);
        rune_kit::root(col().padding(40.0).child(trigger), layer)
    }
    let settle = |rt: &mut Runtime<Host>| {
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
    };
    let press = |rt: &mut Runtime<Host>, key: Key| {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        settle(rt);
    };
    let focus = |rt: &mut Runtime<Host>, key: &'static str| {
        rt.update(move |_, tx| tx.focus(key, true));
        settle(rt);
    };
    let focused = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| e.key)
    };
    let open = |rt: &mut Runtime<Host>| {
        focus(rt, "pick-button");
        press(rt, Key::Enter);
        assert!(rt.state.picker.is_open());
    };
    let type_hex = |rt: &mut Runtime<Host>, txt: &str| {
        focus(rt, "pick-hex");
        rt.key(KeyEvent {
            key: Key::Command('a'),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        });
        settle(rt);
        press(rt, Key::Text(txt.into()));
    };
    let mount = |start: Srgba, alpha: bool| {
        let host = Host {
            picker: ColorPickerState::new(Srgba::WHITE)
                .alpha(alpha)
                .with_value(start),
            look: Look::fallback(false),
            changes: Vec::new(),
            closed: Vec::new(),
        };
        let mut rt = Runtime::new(host, view, (600.0, 560.0), Env::new(false, 1.0));
        rt.poll = Some(|h, _, tx| picker().poll(h, tx));
        rt.frame(0.0);
        settle(&mut rt);
        rt
    };

    // 1. Ctrl+Down ignored; plain Down opens; invalid hex stays open until fixed.
    let start = Srgba::rgb(0x03, 0x11, 0x1e);
    let red = Srgba::rgb(0xff, 0x00, 0x00);
    let mut rt = mount(start, false);
    focus(&mut rt, "pick-button");
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    settle(&mut rt);
    assert!(!rt.state.picker.is_open());
    press(&mut rt, Key::Down);
    assert!(rt.state.picker.is_open());
    type_hex(&mut rt, "#nothex");
    press(&mut rt, Key::Enter);
    assert!(rt.state.picker.is_open() && rt.state.picker.invalid() && rt.state.closed.is_empty());
    type_hex(&mut rt, "#ff0000");
    press(&mut rt, Key::Enter);
    assert!(
        !rt.state.picker.is_open()
            && rt.state.picker.value() == red
            && rt.state.changes == [(red, ColorChange::Commit)]
            && focused(&rt).as_deref() == Some("pick-button")
    );

    // 2. Plane/Hue/Alpha Enter and Done Space confirm & return focus.
    let mut rt = mount(Srgba::rgb(0x34, 0xd3, 0x99), true);
    let mut prev = rt.state.picker.value();
    for (part, step_key) in [
        ("pick-plane", Key::Right),
        ("pick-hue", Key::PageUp),
        ("pick-alpha", Key::PageDown),
    ] {
        open(&mut rt);
        focus(&mut rt, part);
        press(&mut rt, step_key);
        let cur = rt.state.picker.value();
        assert_ne!(cur, prev);
        press(&mut rt, Key::Enter);
        assert!(
            !rt.state.picker.is_open()
                && rt.state.picker.value() == cur
                && focused(&rt).as_deref() == Some("pick-button")
        );
        prev = cur;
    }
    open(&mut rt);
    focus(&mut rt, "pick-hue");
    press(&mut rt, Key::PageUp);
    let cur = rt.state.picker.value();
    focus(&mut rt, "pick-done");
    press(&mut rt, Key::Text(" ".into()));
    assert!(
        !rt.state.picker.is_open()
            && rt.state.picker.value() == cur
            && focused(&rt).as_deref() == Some("pick-button")
    );

    // 3. Escape reverts slider, dirty hex (2-step), and blur-committed hex; outside click commits pending hex.
    let mut rt = mount(start, false);
    open(&mut rt);
    focus(&mut rt, "pick-plane");
    press(&mut rt, Key::Up);
    press(&mut rt, Key::Escape);
    assert!(
        !rt.state.picker.is_open()
            && rt.state.picker.value() == start
            && rt.state.changes.last() == Some(&(start, ColorChange::Cancel))
    );

    open(&mut rt);
    type_hex(&mut rt, "#nothex");
    press(&mut rt, Key::Escape);
    assert!(
        rt.state.picker.is_open()
            && !rt.state.picker.invalid()
            && rt.state.picker.edit().text == "#03111e"
    );
    press(&mut rt, Key::Escape);
    assert!(!rt.state.picker.is_open() && rt.state.picker.value() == start);

    open(&mut rt);
    type_hex(&mut rt, "#ff0000");
    focus(&mut rt, "pick-done");
    assert_eq!(rt.state.picker.value(), red);
    press(&mut rt, Key::Escape);
    assert!(
        !rt.state.picker.is_open()
            && rt.state.picker.value() == start
            && rt.state.closed.last() == Some(&false)
    );

    open(&mut rt);
    type_hex(&mut rt, "#112233");
    rt.pointer_down(5.0, 5.0);
    rt.pointer_up(5.0, 5.0);
    settle(&mut rt);
    assert!(
        !rt.state.picker.is_open()
            && rt.state.picker.value() == Srgba::rgb(0x11, 0x22, 0x33)
            && rt.state.closed.last() == Some(&true)
    );
}

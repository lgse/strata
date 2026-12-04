// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::Look;

use super::super::color_picker::Srgba;
use super::*;

const MINT: Srgba = Srgba::rgb(0x34, 0xd3, 0x99);
const BLUE: Srgba = Srgba::rgb(0x35, 0x84, 0xe4);

struct Host {
    chooser: ColorChooserState,
    look: Look,
}

fn view(h: &Host, _: &mut Cx<Host>) -> El {
    col().child(
        ColorChooser::new("cc", |h: &Host| &h.chooser, |h: &mut Host| &mut h.chooser)
            .build(h, &h.look),
    )
}

fn step(rt: &mut Runtime<Host>) {
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
}

fn mount(initial: Srgba) -> Runtime<Host> {
    let host = Host {
        chooser: ColorChooserState::new(initial),
        look: Look::fallback(true),
    };
    let mut rt = Runtime::new(host, view, (640.0, 520.0), Env::new(true, 1.0));
    rt.frame(0.0);
    step(&mut rt);
    rt
}

fn rect(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
        .unwrap_or_else(|| panic!("{key}"))
        .rect
}

/// Clicks `key` at fractions `(fx, fy)` of its box.
fn click(rt: &mut Runtime<Host>, key: &str, fx: f32, fy: f32) {
    let [x, y, w, h] = rect(rt, key);
    let (px, py) = (x + w * fx, y + h * fy);
    rt.pointer_down(px, py);
    rt.pointer_up(px, py);
    step(rt);
}

#[test]
fn palette_selection_keeps_off_palette_colours_in_the_custom_row() {
    let mut rt = mount(MINT);
    assert_eq!(rt.state.chooser.custom(), &[MINT]);
    assert_eq!(rt.state.chooser.value(), MINT);

    click(&mut rt, "cc-swatch-0-2", 0.5, 0.5);
    assert_eq!(rt.state.chooser.value(), BLUE);
    rt.state.chooser.select(BLUE);
    assert_eq!(
        rt.state.chooser.custom(),
        &[MINT],
        "a palette colour stays off the custom row"
    );

    let off: Vec<Srgba> = (0..10u8).map(|i| Srgba::rgb(i, 1, 2)).collect();
    for c in &off {
        rt.state.chooser.select(*c);
    }
    let custom = rt.state.chooser.custom();
    assert_eq!((custom.len(), custom[0]), (8, off[9]));
}

#[test]
fn editor_opens_on_gtk_red_follows_plane_hue_and_hex_and_back_restores() {
    let mut rt = mount(BLUE);
    click(&mut rt, "cc-add", 0.5, 0.5);
    assert!(rt.state.chooser.editing());
    assert_eq!(rt.state.chooser.value(), Srgba::rgb(0xbf, 0x40, 0x40));
    assert_eq!(rt.state.chooser.edit().text, "#BF4040");

    // Value runs across the plane, saturation down it.
    click(&mut rt, "cc-plane", 1.0 - 1e-3, 0.0);
    assert_eq!(rt.state.chooser.value(), Srgba::rgb(255, 0, 0));
    click(&mut rt, "cc-plane", 0.0, 0.5);
    assert_eq!(rt.state.chooser.value(), Srgba::BLACK);

    click(&mut rt, "cc-plane", 1.0 - 1e-3, 0.0);
    rt.update(|_, tx| tx.focus("cc-plane", true));
    step(&mut rt);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    step(&mut rt);
    assert_eq!(rt.state.chooser.value(), Srgba::rgb(255, 3, 3));

    // The hue scale runs red at the top round to red at the bottom: a third down is green.
    click(&mut rt, "cc-hue", 0.5, 1.0 / 3.0);
    let green = rt.state.chooser.value();
    assert!(green.g == 255 && green.r < 40 && green.b < 40, "{green:?}");

    let hex = rect(&rt, "cc-hex");
    rt.pointer_down(hex[0] + 4.0, hex[1] + 4.0);
    rt.pointer_up(hex[0] + 4.0, hex[1] + 4.0);
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    rt.key(KeyEvent {
        key: Key::Text("#1122cc".into()),
        mods: Mods::default(),
    });
    step(&mut rt);
    assert_eq!(rt.state.chooser.value(), Srgba::rgb(0x11, 0x22, 0xcc));

    rt.state.chooser.close_editor();
    step(&mut rt);
    assert_eq!(rt.state.chooser.value(), BLUE);
}

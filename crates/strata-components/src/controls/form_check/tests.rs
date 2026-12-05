// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::Look;

use super::FormCheck;

struct Host {
    checked: bool,
    disabled: bool,
    toggles: usize,
    look: Look,
}

fn view(h: &Host, _: &mut Cx<Host>) -> El {
    col().child(
        FormCheck::new(h.checked, "Executable")
            .accessible_label("Allow executing file as a program")
            .disabled(h.disabled)
            .on_toggle_tx(|h: &mut Host, _| {
                h.checked = !h.checked;
                h.toggles += 1;
            })
            .build(&h.look)
            .key("check"),
    )
}

fn step(rt: &mut Runtime<Host>) {
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
}

fn mount(disabled: bool) -> Runtime<Host> {
    let host = Host {
        checked: false,
        disabled,
        toggles: 0,
        look: Look::fallback(true),
    };
    let mut rt = Runtime::new(host, view, (320.0, 80.0), Env::new(true, 1.0));
    rt.frame(0.0);
    step(&mut rt);
    rt
}

fn click_label(rt: &mut Runtime<Host>) {
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("label") && e.path.contains("/check/"))
        .unwrap()
        .rect;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    step(rt);
}

#[test]
fn label_and_space_toggle_and_disabled_ignores_both() {
    let mut rt = mount(false);
    let info = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("check"))
        .unwrap();
    assert!(info.role == "checkbox" && info.focusable);
    assert_eq!(
        info.label.as_deref(),
        Some("Allow executing file as a program")
    );
    click_label(&mut rt);
    assert!(rt.state.checked && rt.state.toggles == 1);

    rt.update(|_, tx| tx.focus("check", true));
    step(&mut rt);
    rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    step(&mut rt);
    assert!(!rt.state.checked && rt.state.toggles == 2);

    let mut rt = mount(true);
    click_label(&mut rt);
    assert!(!rt.state.checked && rt.state.toggles == 0);
}

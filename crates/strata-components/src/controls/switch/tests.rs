// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::{Look, LookParams};

use super::{Switch, radii};

#[test]
fn switch_radii_pointer_space_and_disabled_state() {
    let r = |roundness| {
        radii(&Look::fallback(true).with_params(&LookParams {
            roundness,
            ..LookParams::default()
        }))
    };
    assert_eq!(r(0), (0.0, 0.0));
    let (track, knob) = r(20);
    assert!(track > knob && knob > 0.0 && track < 12.0);
    assert_eq!((r(60), r(200)), ((12.0, 10.0), (12.0, 10.0)));

    struct Host {
        checked: bool,
        disabled: bool,
        toggles: usize,
        look: Look,
    }
    fn view(h: &Host, _: &mut Cx<Host>) -> El {
        col().child(
            Switch::new(h.checked)
                .label("Folder peeking")
                .disabled(h.disabled)
                .on_toggle(|h: &mut Host| {
                    h.checked = !h.checked;
                    h.toggles += 1;
                })
                .build(&h.look)
                .key("sw"),
        )
    }
    let step = |rt: &mut Runtime<Host>| {
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
    };
    let mount = |disabled: bool| {
        let h = Host {
            checked: false,
            disabled,
            toggles: 0,
            look: Look::fallback(true),
        };
        let mut rt = Runtime::new(h, view, (200.0, 80.0), Env::new(true, 1.0));
        rt.frame(0.0);
        step(&mut rt);
        rt
    };

    let mut rt = mount(false);
    let info = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("sw"))
        .unwrap();
    assert!(info.role == "switch" && info.focusable && !rt.state.checked);
    let [x, y, w, h] = info.rect;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    step(&mut rt);
    assert!(rt.state.checked && rt.state.toggles == 1);

    rt.update(|_, tx| tx.focus("sw", true));
    step(&mut rt);
    rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    step(&mut rt);
    assert!(!rt.state.checked && rt.state.toggles == 2);

    let mut rt = mount(true);
    let info = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("sw"))
        .unwrap();
    assert!(info.role == "switch" && !info.focusable);
    let [x, y, w, h] = info.rect;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    step(&mut rt);
    assert!(!rt.state.checked && rt.state.toggles == 0);
}
